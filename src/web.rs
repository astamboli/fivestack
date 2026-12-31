//! Local web server behind the window. It listens on 127.0.0.1 only.
use crate::{ai, app::*, champs::ROLES, opgg, pro, data::*, engine::*, review, riot, video};
use anyhow::{anyhow, bail};
use axum::{body::Body, extract::{Query, Request, State}, http::{header, HeaderValue, StatusCode}, middleware::{self, Next}, response::{Html, IntoResponse, Response}, routing::{get, post}, Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{collections::HashMap, sync::Arc};
use tower::ServiceExt;

type S = State<Arc<App>>;
pub struct E(anyhow::Error);
impl IntoResponse for E { fn into_response(self) -> Response { (StatusCode::BAD_REQUEST, Json(json!({"error": self.0.to_string()}))).into_response() } }
impl<T: Into<anyhow::Error>> From<T> for E { fn from(e: T) -> Self { E(e.into()) } }
type R = Result<Json<Value>, E>;

pub fn router(app: Arc<App>, port: u16) -> Router {
    Router::new()
        .route("/", get(|| async { Html(include_str!("../ui/index.html")) }))
        .route("/api/state", get(state)).route("/api/live", get(live)).route("/api/live/role", post(live_role))
        .route("/api/draft", post(draft)).route("/api/comps", post(comps)).route("/api/meta", get(meta))
        .route("/api/games", get(games)).route("/api/game", get(game)).route("/api/game/coach", post(coach))
        .route("/api/settings", post(settings)).route("/api/sync", post(sync)).route("/api/scout", post(scout)).route("/api/sample", post(sample))
        .route("/api/opgg", post(|State(a): S| async move { no_demo(&a)?; let b = a.clone(); a.start("opgg", |j| opgg::import(b, j))?; R::Ok(Json(json!({}))) }))
        .route("/api/pro", get(|State(a): S| async move { let b = a.brain(); let d = a.data.read().unwrap(); let mut v = pro::summary(&b, &d.pro); v["at"] = json!(d.pro_at); Json(v) }))
        .route("/api/pro/fetch", post(|State(a): S| async move { no_demo(&a)?; let b = a.clone(); a.start("pro", |j| pro::fetch(b, j))?; R::Ok(Json(json!({}))) }))
        .route("/api/export", get(export)).route("/api/import", post(import).layer(axum::extract::DefaultBodyLimit::max(300 << 20)))
        .route("/api/cancel", post(|State(a): S| async move { a.job.stop(); Json(json!({})) }))
        .route("/api/videos", get(|| async { Json(json!(tokio::task::spawn_blocking(video::recent).await.unwrap_or_default())) }))
        .route("/api/video/open", post(video_open)).route("/api/video/offset", post(video_offset)).route("/api/video/analyze", post(video_analyze))
        .route("/api/video/report", get(|State(a): S| async move { Json(json!(*a.report.read().unwrap())) }))
        .route("/media", get(media))
        .route("/api/quit", post(|| async { tokio::spawn(async { tokio::time::sleep(std::time::Duration::from_millis(300)).await; std::process::exit(0) }); Json(json!({})) }))
        .layer(middleware::from_fn(move |r: Request, n: Next| guard(port, r, n)))
        .with_state(app)
}

/// Stops other websites open in your browser from talking to this server.
async fn guard(port: u16, req: Request, next: Next) -> Response {
    let host = req.headers().get(header::HOST).and_then(|h| h.to_str().ok()).unwrap_or("");
    let ok_host = host == format!("127.0.0.1:{port}") || host == format!("localhost:{port}");
    if !ok_host || (req.method() != "GET" && !req.headers().contains_key("x-fivestack")) { return StatusCode::FORBIDDEN.into_response(); }
    let mut r = next.run(req).await;
    r.headers_mut().insert("x-frame-options", HeaderValue::from_static("DENY"));
    r.headers_mut().insert("cache-control", HeaderValue::from_static("no-store"));
    r
}

async fn state(State(a): S) -> Json<Value> {
    let (b, c, d) = (a.brain(), a.cfg.read().unwrap().clone(), a.data.read().unwrap());
    let mut champs: Vec<_> = b.reg.champs.values().map(|c| json!({"id": c.id, "name": c.name, "roles": c.roles, "guessed": c.guessed})).collect();
    champs.sort_by(|x, y| x["name"].as_str().cmp(&y["name"].as_str()));
    Json(json!({"demo": a.demo, "version": b.reg.version, "patch": b.patch, "champs": champs, "job": *a.job.state.lock().unwrap(), "us": b.us, "them": b.them, "together": b.together,
        "games": d.matches.len(), "meta_games": d.meta.values().map(|m| m.games).sum::<u32>(), "opgg_at": d.opgg.as_ref().map(|o| o.at), "pro_games": d.pro.len(), "video": *a.video.read().unwrap(),
        "cfg": {"has_riot": !c.riot_key.is_empty(), "has_claude": !c.claude_key.is_empty(), "claude_model": c.claude_model, "platform": c.platform, "roster": c.roster,
            "games_per_player": c.games_per_player, "meta_tier": c.meta_tier, "meta_weight": c.meta_weight, "league_path": c.league_path}}))
}
async fn live(State(a): S) -> Json<Value> {
    let l = a.live.read().unwrap().clone();
    let ev = l.draft.as_ref().map(|d| a.brain().eval(d));
    Json(json!({"live": l, "eval": ev, "job": *a.job.state.lock().unwrap()}))
}
#[derive(Deserialize)] struct RoleFix { cell: i64, role: usize, #[serde(default)] other: Option<(i64, usize)> }
async fn live_role(State(a): S, Json(q): Json<RoleFix>) -> R {
    if q.role > 4 || q.other.is_some_and(|o| o.1 > 4) { return Err(anyhow!("Bad role").into()); }
    let mut f = a.role_fix.write().unwrap(); f.insert(q.cell, q.role); if let Some((c, r)) = q.other { f.insert(c, r); }
    Ok(Json(json!({})))
}
async fn draft(State(a): S, Json(mut d): Json<Draft>) -> Json<Value> {
    let b = a.brain();
    d.theirs.truncate(5);
    d.theirs.retain(|e| b.reg.get(&e.champ).is_some());
    for o in d.ours.iter_mut() { if o.as_ref().is_some_and(|c| b.reg.get(c).is_none()) { *o = None; } }
    Json(json!(b.eval(&d)))
}
#[derive(Deserialize)] struct CompQ { #[serde(default)] style: String, #[serde(default)] exclude: Vec<String> }
async fn comps(State(a): S, Json(q): Json<CompQ>) -> R {
    let b = a.brain();
    let r = tokio::task::spawn_blocking(move || b.best_comps(Some(q.style.as_str()).filter(|s| !s.is_empty()), &q.exclude)).await?;
    Ok(Json(json!(r)))
}
async fn meta(State(a): S) -> Json<Value> {
    let b = a.brain();
    let n = b.meta.games.max(1) as f32;
    let roles: Vec<Value> = (0..5).map(|r| {
        let mut v: Vec<(f32, Value)> = b.reg.champs.keys().filter_map(|c| {
            let w = b.meta.champ.get(&format!("{c}:{r}")).filter(|w| w.n >= (n * 0.004).max(10.0))?;
            let p = b.meta_pts(c, r);
            Some((p, json!({"champ": c, "wr": w.w / w.n, "games": w.n, "pick": w.n / n, "ban": b.meta.bans.get(c).copied().unwrap_or(0.0) / n, "pts": p,
                "mine": b.us[r].as_ref().and_then(|u| u.pool.iter().find(|x| &x.champ == c && x.role == r)).map(|x| x.games)})))
        }).collect();
        v.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap()); v.truncate(25);
        json!(v.into_iter().map(|x| x.1).collect::<Vec<_>>())
    }).collect();
    Json(json!({"roles": roles, "games": b.meta.games, "patch": b.patch}))
}

fn our_ids(b: &Brain) -> Vec<String> { b.us.iter().flatten().map(|p| p.puuid.clone()).filter(|p| !p.is_empty()).collect() }
async fn games(State(a): S) -> Json<Value> {
    let (b, d) = (a.brain(), a.data.read().unwrap()); let us = our_ids(&b);
    let mut v: Vec<(i64, Value)> = d.matches.values().filter_map(|m| {
        let ours: Vec<&Part> = m.parts.iter().filter(|p| us.contains(&p.puuid)).collect();
        let t = ours.first()?.team; let mut mine: Vec<&Part> = m.parts.iter().filter(|p| p.team == t).collect(); mine.sort_by_key(|p| p.role);
        Some((m.start, json!({"id": m.id, "start": m.start, "dur": m.dur, "win": m.winner == t, "queue": match m.queue { 420 => "Solo/Duo", 440 => "Flex", 700 => "Clash", 400 | 430 | 480 | 490 => "Normal", 0 => "Custom", _ => "Other" },
            "together": ours.iter().filter(|p| p.team == t).count(), "champs": mine.iter().map(|p| json!({"c": p.champ, "us": us.contains(&p.puuid)})).collect::<Vec<_>>(),
            "k": mine.iter().map(|p| p.k).sum::<u32>(), "d": mine.iter().map(|p| p.d).sum::<u32>()})))
    }).collect();
    v.sort_by_key(|x| std::cmp::Reverse(x.0)); v.truncate(150);
    Json(json!(v.into_iter().map(|x| x.1).collect::<Vec<_>>()))
}
async fn load_review(a: &Arc<App>, id: &str) -> anyhow::Result<review::Review> {
    let m = a.data.read().unwrap().matches.get(id).cloned().ok_or_else(|| anyhow!("That game isn't saved. Sync first."))?;
    // m.id came from our own store, but keep it to safe characters before using it as a file name.
    let safe: String = m.id.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
    let f = a.home.join("timelines").join(format!("{safe}.json"));
    let tl: Option<Value> = if a.demo { Some(crate::demo::timeline(&m)) } else if let Ok(b) = std::fs::read(&f) { serde_json::from_slice(&b).ok() } else {
        let reg = riot::region(&a.cfg.read().unwrap().platform);
        match riot::get(a, reg, &format!("/lol/match/v5/matches/{id}/timeline")).await {
            Ok(v) => { let _ = save(&f, &v); Some(v) }
            Err(e) if e.to_string().contains("key") => return Err(e),
            Err(_) => None,
        }
    };
    let b = a.brain();
    review::review(&m, tl.as_ref(), &our_ids(&b), &b).ok_or_else(|| anyhow!("None of your roster played in that game."))
}
async fn game(State(a): S, Query(q): Query<HashMap<String, String>>) -> R { Ok(Json(json!(load_review(&a, q.get("id").map_or("", |s| s)).await?))) }
#[derive(Deserialize)] struct Id { id: String }
async fn coach(State(a): S, Json(q): Json<Id>) -> R {
    let r = load_review(&a, &q.id).await?;
    let prompt = format!("Review this game for the team in 300 words or fewer. Cover: what went well, the main reason for the result, one thing for each player ({}), and one team goal for next game. Positions are sampled once a minute, so treat 'isolated' as likely, not certain. Gold is our lead per minute.\n\n{}",
        r.players.iter().map(|p| format!("{} {}", ROLES[p.role.min(4)], p.name)).collect::<Vec<_>>().join(", "), serde_json::to_string(&r)?);
    Ok(Json(json!({"text": ai::ask(&a, vec![ai::text(prompt)], 1500).await?})))
}

#[derive(Deserialize)]
struct SetQ { riot_key: Option<String>, claude_key: Option<String>, claude_model: Option<String>, platform: Option<String>, roster: Option<Vec<RosterSlot>>, games_per_player: Option<usize>, meta_tier: Option<String>, meta_weight: Option<f32>, league_path: Option<String> }
const PLATFORMS: [&str; 17] = ["na1", "euw1", "eun1", "kr", "br1", "la1", "la2", "jp1", "oc1", "tr1", "ru", "me1", "sg2", "tw2", "vn2", "ph2", "th2"];
const TIERS: [&str; 8] = ["APEX", "DIAMOND", "EMERALD", "PLATINUM", "GOLD", "SILVER", "BRONZE", "IRON"];
async fn settings(State(a): S, Json(q): Json<SetQ>) -> R {
    {
        let mut c = a.cfg.write().unwrap();
        if let Some(p) = q.platform { if !PLATFORMS.contains(&p.as_str()) { return Err(anyhow!("Unknown server.").into()); } c.platform = p; }
        if let Some(t) = q.meta_tier { if !TIERS.contains(&t.as_str()) { return Err(anyhow!("Unknown rank.").into()); } c.meta_tier = t; }
        if let Some(k) = q.riot_key.map(|k| k.trim().to_string()).filter(|k| !k.is_empty()) { c.riot_key = k; }
        if let Some(k) = q.claude_key.map(|k| k.trim().to_string()).filter(|k| !k.is_empty()) { c.claude_key = k; }
        if let Some(m) = q.claude_model.filter(|m| !m.trim().is_empty()) { c.claude_model = m.trim().into(); }
        if let Some(n) = q.games_per_player { c.games_per_player = n.clamp(10, 1000); }
        if let Some(w) = q.meta_weight { c.meta_weight = w.clamp(0.0, 1.0); }
        if let Some(p) = q.league_path { c.league_path = p.trim().trim_matches('"').into(); }
        if let Some(mut r) = q.roster { for s in r.iter_mut() { s.name = s.name.trim().into(); s.tag = s.tag.trim().trim_start_matches('#').into(); s.role = s.role.min(4); } r.retain(|s| !s.name.is_empty() && !s.tag.is_empty()); c.roster = r; }
    }
    a.save_cfg()?; a.rebuild();
    Ok(Json(json!({})))
}
fn no_demo(a: &App) -> anyhow::Result<()> { if a.demo { bail!("This is the demo, so it doesn't contact Riot. Start the app without --demo to use your own team.") } Ok(()) }
async fn sync(State(a): S) -> R {
    no_demo(&a)?;
    let who: Vec<_> = a.cfg.read().unwrap().roster.iter().map(|s| (s.name.clone(), s.tag.clone())).collect();
    if who.is_empty() { return Err(anyhow!("Add your players first.").into()); }
    let b = a.clone(); a.start("sync", |j| riot::sync(b, who, false, j))?; Ok(Json(json!({})))
}
#[derive(Deserialize)] struct Txt { text: String }
/// Accepts Riot IDs separated by commas or new lines.
pub fn riot_ids(s: &str) -> Vec<(String, String)> {
    s.split([',', '\n', ';']).filter_map(|p| { let (n, t) = p.trim().rsplit_once('#')?; let (n, t) = (n.trim(), t.trim()); (!n.is_empty() && !t.is_empty()).then(|| (n.to_string(), t.to_string())) }).take(5).collect()
}
async fn scout(State(a): S, Json(q): Json<Txt>) -> R {
    no_demo(&a)?;
    if q.text.trim().is_empty() { a.data.write().unwrap().enemies.clear(); a.save_data()?; a.rebuild(); return Ok(Json(json!({}))); }
    let who = riot_ids(&q.text);
    if who.is_empty() { return Err(anyhow!("Write Riot IDs as Name#TAG, separated by commas.").into()); }
    let b = a.clone(); a.start("scout", |j| riot::sync(b, who, true, j))?; Ok(Json(json!({})))
}
#[derive(Deserialize)] struct Num { n: usize }
async fn sample(State(a): S, Json(q): Json<Num>) -> R { no_demo(&a)?; let b = a.clone(); a.start("sample", |j| riot::sample_meta(b, q.n.clamp(50, 20_000), j))?; Ok(Json(json!({}))) }

async fn export(State(a): S) -> Result<Response, E> {
    let (c, d) = (a.cfg.read().unwrap(), a.data.read().unwrap());
    let f = serde_json::to_vec(&json!({"fivestack_team": 1, "platform": c.platform, "roster": c.roster, "data": *d}))?;
    Ok(([(header::CONTENT_TYPE, "application/json"), (header::CONTENT_DISPOSITION, "attachment; filename=\"fivestack-team.json\"")], f).into_response())
}
async fn import(State(a): S, body: axum::body::Bytes) -> R {
    no_demo(&a)?;
    if a.job.state.lock().unwrap().running { return Err(anyhow!("Wait for the current download to finish first.").into()); }
    let f: TeamFile = serde_json::from_slice(&body).map_err(|_| anyhow!("That isn't a Fivestack team file."))?;
    if !PLATFORMS.contains(&f.platform.as_str()) || f.roster.iter().any(|r| r.role > 4) || f.data.matches.values().any(|m| m.parts.len() != 10 || m.winner > 1 || m.parts.iter().any(|p| p.role > 4 || p.team > 1))
        || f.data.pro.iter().any(|g| g.winner > 1 || g.picks.iter().any(|p| p.len() != 5)) { return Err(anyhow!("That team file is damaged or from a different version.").into()); }
    let before = a.data.read().unwrap().matches.len();
    {
        let (mut c, mut d) = (a.cfg.write().unwrap(), a.data.write().unwrap());
        d.merge(f.data);
        if c.roster.is_empty() { c.platform = f.platform; }
        for mut s in f.roster {
            match c.roster.iter_mut().find(|x| x.name.eq_ignore_ascii_case(&s.name) && x.tag.eq_ignore_ascii_case(&s.tag)) {
                Some(x) => x.prefs.extend(s.prefs), // the imported file wins where both rated a champion
                None => { if c.roster.iter().any(|x| x.active && x.role == s.role) { s.active = false; } c.roster.push(s) }
            }
        }
    }
    a.save_data()?; a.save_cfg()?; a.rebuild();
    Ok(Json(json!({"games": a.data.read().unwrap().matches.len() - before})))
}
#[derive(Deserialize)] struct PathQ { path: String }
async fn video_open(State(a): S, Json(q): Json<PathQ>) -> R {
    let v = video::open(&a.home, &q.path).await?;
    *a.video.write().unwrap() = Some(v.clone()); *a.report.write().unwrap() = None;
    Ok(Json(json!(v)))
}
fn cur(a: &App) -> anyhow::Result<video::Video> { a.video.read().unwrap().clone().ok_or_else(|| anyhow!("Open a video first.")) }
async fn video_offset(State(a): S) -> R { let v = cur(&a)?; Ok(Json(json!({"offset": video::find_offset(a, v).await?}))) }
async fn video_analyze(State(a): S, Json(q): Json<video::Ask>) -> R {
    let v = cur(&a)?;
    let rev = match q.match_id.as_deref().filter(|s| !s.is_empty()) { Some(id) => Some(load_review(&a, id).await?), None => None };
    let b = a.clone();
    a.start("video", |j| async move { let r = video::analyze(b.clone(), v, q, rev, j).await?; *b.report.write().unwrap() = Some(r); Ok("Video feedback is ready.".into()) })?;
    Ok(Json(json!({})))
}
/// Only ever serves the one video you opened.
async fn media(State(a): S, req: Request<Body>) -> Response {
    let Ok(v) = cur(&a) else { return StatusCode::NOT_FOUND.into_response() };
    tower_http::services::ServeFile::new(v.path).oneshot(req).await.map(|r| r.into_response()).unwrap_or_else(|e| match e {})
}
