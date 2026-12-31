//! Recent pro drafts from Leaguepedia (lol.fandom.com, CC BY-SA).
use crate::{app::*, data::*, engine::*, champs::Registry};
use anyhow::{bail, Result};
use serde::Serialize;
use serde_json::Value;
use std::{collections::HashMap, sync::Arc, time::Duration};

/// Days since 1970 to YYYY-MM-DD.
pub fn date(days: i64) -> String {
    let z = days + 719_468; let era = z.div_euclid(146_097); let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365; let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153; let (d, m) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    format!("{:04}-{m:02}-{d:02}", yoe + era * 400 + (m <= 2) as i64)
}
pub fn parse(v: &Value, reg: &Registry) -> Vec<ProGame> {
    v["cargoquery"].as_array().into_iter().flatten().filter_map(|x| {
        let g = &x["title"]; let s = |k: &str| g[k].as_str().unwrap_or("").replace("&amp;", "&").replace("&#39;", "'").replace("&quot;", "\"");
        let list = |k: &str| -> Vec<String> { s(k).split([',', ';']).filter_map(|c| reg.by_name(c).map(String::from)).collect() };
        let side = |k: &str| -> Option<Vec<String>> {
            let p = list(k); if p.len() != 5 { return None; }
            // Listed top to support, but check that against where each champion is played.
            let r = assign_roles(&p, &[None; 5], &|c, r| table_prior(reg, c, r) * if p.iter().position(|x| x == c) == Some(r) { 6.0 } else { 1.0 });
            let mut o = vec![String::new(); 5]; for (c, r) in p.iter().zip(r) { o[r] = c.clone(); } Some(o)
        };
        let win = match s("Winner").as_str() { "1" => 0, "2" => 1, _ => return None };
        let mut bans = list("Team1Bans"); bans.extend(list("Team2Bans"));
        Some(ProGame { date: s("DateTime UTC"), event: s("Name"), patch: s("Patch"), teams: [s("Team1"), s("Team2")], winner: win, picks: [side("Team1Picks")?, side("Team2Picks")?], bans })
    }).collect()
}
pub async fn fetch(app: Arc<App>, job: JobRef) -> Result<String> {
    let since = date(now_ms() / 86_400_000 - 120);
    let mut all = vec![];
    for page in 0..2 {
        let q = [("action", "cargoquery".to_string()), ("format", "json".into()), ("tables", "ScoreboardGames=SG,Tournaments=IT".into()), ("join_on", "SG.OverviewPage=IT.OverviewPage".into()),
            ("fields", "SG.DateTime_UTC,IT.Name,SG.Patch,SG.Team1,SG.Team2,SG.Winner,SG.Team1Picks,SG.Team2Picks,SG.Team1Bans,SG.Team2Bans".into()),
            ("where", format!("SG.DateTime_UTC >= '{since}' AND IT.TournamentLevel = 'Primary'")), ("order_by", "SG.DateTime_UTC DESC".into()), ("limit", "500".into()), ("offset", (page * 500).to_string())];
        let mut tries = 0;
        let v = loop {
            if job.cancelled() { bail!("Stopped."); }
            job.say("Getting pro drafts", page, 2);
            let r = app.http.get(format!("{}/api.php", base("https://lol.fandom.com"))).query(&q).send().await.map_err(|_| anyhow::anyhow!("Couldn't reach Leaguepedia."))?;
            let code = r.status().as_u16();
            let v: Value = r.json().await.unwrap_or(Value::Null);
            if v["cargoquery"].is_array() { break v; }
            if v["error"]["code"] != "ratelimited" && code != 429 { bail!("Leaguepedia didn't return any games ({}).", v["error"]["info"].as_str().unwrap_or("it may be blocking this connection, so try again later")); }
            tries += 1; if tries > 4 { break Value::Null; }
            job.say("Leaguepedia allows about one request a minute, waiting", page, 2);
            for _ in 0..(if cfg!(debug_assertions) { 2 } else { 65 }) { if job.cancelled() { break; } tokio::time::sleep(Duration::from_secs(1)).await; }
        };
        let raw = v["cargoquery"].as_array().map_or(0, |a| a.len());
        all.extend(parse(&v, &app.reg.read().unwrap()));
        if raw < 500 { break; }
    }
    if all.is_empty() { bail!("No recent pro games came back. Leaguepedia may be busy, so try again in a few minutes."); }
    let n = all.len();
    { let mut d = app.data.write().unwrap(); d.pro = all; d.pro_at = now_ms(); }
    app.save_data()?; app.rebuild();
    Ok(format!("Saved {n} pro games from the last four months."))
}

#[derive(Serialize)]
pub struct ProComp { champs: Vec<String>, team: String, against: String, event: String, date: String, fit: f32, style: String, plan: String, hard: Vec<String> }
/// What pros draft, and which of their winning comps this team could actually play.
pub fn summary(b: &Brain, games: &[ProGame]) -> Value {
    let n = games.len().max(1) as f32;
    let mut seen: HashMap<(usize, &str), (f32, f32)> = HashMap::new(); let mut duo: HashMap<(&str, &str), (f32, f32)> = HashMap::new();
    for g in games { for t in 0..2 { let w = (g.winner == t) as u8 as f32;
        for r in 0..5 { let e = seen.entry((r, &g.picks[t][r])).or_default(); e.0 += 1.0; e.1 += w; }
        for (x, y) in [(3, 4), (1, 2)] { let e = duo.entry((&g.picks[t][x], &g.picks[t][y])).or_default(); e.0 += 1.0; e.1 += w; }
    } }
    let ban = |c: &str| games.iter().filter(|g| g.bans.iter().any(|b| b == c)).count() as f32 / n;
    let roles: Vec<Value> = (0..5).map(|r| {
        let mut v: Vec<_> = seen.iter().filter(|(k, _)| k.0 == r).map(|(k, s)| (k.1, s.0, s.1)).collect();
        v.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap().then(a.0.cmp(b.0)));
        serde_json::json!(v.iter().take(12).map(|x| serde_json::json!({"champ": x.0, "pick": x.1 / n, "ban": ban(x.0), "games": x.1, "wr": x.2 / x.1, "comfort": b.us[r].as_ref().filter(|p| p.games > 0).map(|_| b.comfort(b.us[r].as_ref(), x.0, r))})).collect::<Vec<_>>())
    }).collect();
    let mut duos: Vec<_> = duo.into_iter().filter(|d| d.1.0 >= 4.0).collect(); duos.sort_by(|a, b| b.1.0.partial_cmp(&a.1.0).unwrap().then(a.0.cmp(&b.0)));
    let mut comps: Vec<ProComp> = games.iter().filter_map(|g| {
        let c = &g.picks[g.winner];
        if (0..5).any(|r| b.refuses(r, &c[r])) { return None; }
        let cf: Vec<f32> = (0..5).map(|r| b.comfort(b.us[r].as_ref(), &c[r], r)).collect();
        let rd = b.read(&c.iter().cloned().enumerate().map(|(i, x)| (x, i)).collect::<Vec<_>>());
        Some(ProComp { champs: c.clone(), team: g.teams[g.winner].clone(), against: g.teams[1 - g.winner].clone(), event: g.event.clone(), date: g.date.chars().take(10).collect(), fit: cf.iter().sum::<f32>() / 5.0, style: rd.style, plan: rd.plan,
            hard: (0..5).filter(|&r| cf[r] <= -2.5).map(|r| c[r].clone()).collect() })
    }).collect();
    comps.sort_by(|a, b| b.fit.partial_cmp(&a.fit).unwrap());
    let mut out: Vec<ProComp> = vec![];
    for c in comps { if out.len() == 8 { break; } if out.iter().any(|o| o.champs.iter().filter(|x| c.champs.contains(x)).count() > 3) { continue; } out.push(c); }
    serde_json::json!({"games": games.len(), "roles": roles, "duos": duos.into_iter().take(12).map(|d| serde_json::json!({"a": d.0.0, "b": d.0.1, "games": d.1.0, "wr": d.1.1 / d.1.0})).collect::<Vec<_>>(), "comps": out})
}
