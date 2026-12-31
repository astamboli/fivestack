//! Reads champ select from the League client's local API. It only reads: it never picks, bans or hovers for you.
use crate::{app::*, engine::*};
use base64::Engine as _;
use serde::Serialize;
use serde_json::Value;
use std::{collections::HashMap, path::PathBuf, sync::Arc, time::Duration};

#[derive(Clone, Debug, Default, Serialize)]
pub struct Live { pub status: String, pub draft: Option<Draft>, pub time_left: i64, /** our cell ids by role */ pub cells: [i64; 5] }

fn lockfiles(custom: &str) -> Vec<PathBuf> {
    let mut v = vec![];
    if !custom.is_empty() { let p = PathBuf::from(custom); v.push(if p.is_dir() { p.join("lockfile") } else { p }); }
    if cfg!(windows) {
        // Riot's own install record covers games on another drive.
        if let Ok(s) = std::fs::read_to_string(r"C:\ProgramData\Riot Games\Metadata\league_of_legends.live\league_of_legends.live.product_settings.yaml") {
            for l in s.lines() { if let Some(p) = l.trim().strip_prefix("product_install_full_path:") { v.push(PathBuf::from(p.trim().trim_matches('"')).join("lockfile")); } }
        }
        for d in ["C", "D", "E", "F"] { v.push(format!(r"{d}:\Riot Games\League of Legends\lockfile").into()); }
    } else { v.push("/Applications/League of Legends.app/Contents/LoL/lockfile".into()); }
    v
}

pub async fn watch(app: Arc<App>) {
    // The client uses a self-signed certificate. This client is only ever pointed at 127.0.0.1.
    let http = reqwest::Client::builder().danger_accept_invalid_certs(true).no_proxy().timeout(Duration::from_secs(3)).build().expect("http client");
    loop {
        let live = poll(&app, &http).await;
        let wait = if live.draft.is_some() { 700 } else { 2000 };
        *app.live.write().unwrap() = live;
        tokio::time::sleep(Duration::from_millis(wait)).await;
    }
}

async fn poll(app: &App, http: &reqwest::Client) -> Live {
    let say = |s: &str| Live { status: s.into(), ..Default::default() };
    let custom = app.cfg.read().unwrap().league_path.clone();
    let Some(lock) = lockfiles(&custom).into_iter().find_map(|p| std::fs::read_to_string(p).ok()) else { return say("League client not found. Open League, or set its folder in Settings.") };
    let f: Vec<&str> = lock.trim().split(':').collect(); // LeagueClient:pid:port:password:https
    if f.len() < 5 || f[2].parse::<u16>().is_err() { return say("Waiting for the League client to finish starting."); }
    let auth = base64::engine::general_purpose::STANDARD.encode(format!("riot:{}", f[3]));
    match http.get(format!("https://127.0.0.1:{}/lol-champ-select/v1/session", f[2])).header("Authorization", format!("Basic {auth}")).send().await {
        Ok(r) if r.status().is_success() => match r.json::<Value>().await {
            Ok(v) => { let fix = app.role_fix.read().unwrap().clone(); parse(&v, &app.brain(), &fix) }
            Err(_) => say("Couldn't read champ select."),
        },
        Ok(_) => { app.role_fix.write().unwrap().clear(); say("Connected. Waiting for champ select.") }
        Err(_) => say("League client isn't running."),
    }
}

pub fn parse(v: &Value, b: &Brain, fix: &HashMap<i64, usize>) -> Live {
    let reg = &b.reg;
    let champ = |x: &Value| x.as_i64().filter(|k| *k > 0).and_then(|k| reg.by_key(k)).map(String::from);
    let list = |x: &Value| x.as_array().cloned().unwrap_or_default();
    let mine = list(&v["myTeam"]);
    let me = v["localPlayerCellId"].as_i64().unwrap_or(-1);
    // Work out who plays what: a manual fix wins, then the assigned role, then a roster name we recognise, then a guess.
    let role_of = |p: &Value| -> Option<usize> {
        let cell = p["cellId"].as_i64().unwrap_or(-1);
        if let Some(r) = fix.get(&cell) { return Some(*r); }
        match p["assignedPosition"].as_str().unwrap_or("").to_lowercase().as_str() {
            "top" => return Some(0), "jungle" => return Some(1), "middle" => return Some(2), "bottom" => return Some(3), "utility" => return Some(4), _ => {} }
        let n = p["gameName"].as_str().filter(|n| !n.is_empty())?; // blank whenever Riot hides names
        b.us.iter().position(|u| u.as_ref().is_some_and(|u| u.name.eq_ignore_ascii_case(n)))
    };
    let mut fixed: Vec<Option<usize>> = mine.iter().map(role_of).collect();
    let mut seen = [false; 5];
    for f in fixed.iter_mut() { if let Some(r) = *f { if seen[r] { *f = None } else { seen[r] = true } } }
    let picks: Vec<String> = mine.iter().map(|p| champ(&p["championId"]).or_else(|| champ(&p["championPickIntent"])).unwrap_or_default()).collect();
    let roles = assign_roles(&picks, &fixed, &|c, r| if c.is_empty() { 0.2 } else { b.role_prior(c, r) });

    let mut d = Draft { side: (me >= 5) as usize, phase: v["timer"]["phase"].as_str().unwrap_or("").into(), ..Default::default() };
    let acts: Vec<Value> = list(&v["actions"]).iter().flat_map(&list).collect();
    let locked: Vec<i64> = acts.iter().filter(|a| a["type"] == "pick" && a["completed"] == true).filter_map(|a| a["actorCellId"].as_i64()).collect();
    let has_picks = acts.iter().any(|a| a["type"] == "pick");
    let mut cells = [-1; 5];
    for (p, &r) in mine.iter().zip(&roles) {
        let cell = p["cellId"].as_i64().unwrap_or(-1);
        cells[r] = cell;
        match champ(&p["championId"]) {
            Some(c) if !has_picks || locked.contains(&cell) => d.ours[r] = Some(c),
            c => d.hover[r] = c.or_else(|| champ(&p["championPickIntent"])),
        }
        for a in acts.iter().filter(|a| a["isInProgress"] == true && a["completed"] != true && a["actorCellId"].as_i64() == Some(cell)) {
            if let Some(t @ ("pick" | "ban")) = a["type"].as_str() { d.turn = t.into(); d.on_clock.push(r); }
        }
    }
    for p in list(&v["theirTeam"]) {
        let cell = p["cellId"].as_i64().unwrap_or(-1);
        if let Some(c) = champ(&p["championId"]).filter(|_| !has_picks || locked.contains(&cell)) { d.theirs.push(EnemyPick { champ: c, role: None }); }
    }
    d.our_bans = list(&v["bans"]["myTeamBans"]).iter().filter_map(champ).collect();
    d.their_bans = list(&v["bans"]["theirTeamBans"]).iter().filter_map(champ).collect();
    // Some queues only list bans as actions.
    let ours = |cell: i64| mine.iter().any(|p| p["cellId"].as_i64() == Some(cell));
    for a in acts.iter().filter(|a| a["type"] == "ban" && a["completed"] == true) {
        if let Some(c) = champ(&a["championId"]) { if !d.our_bans.contains(&c) && !d.their_bans.contains(&c) {
            if ours(a["actorCellId"].as_i64().unwrap_or(-1)) { d.our_bans.push(c) } else { d.their_bans.push(c) } } }
    }
    Live { status: "In champ select".into(), draft: Some(d), time_left: v["timer"]["adjustedTimeLeftInPhase"].as_i64().unwrap_or(0) / 1000, cells }
}
