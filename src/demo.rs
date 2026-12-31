//! Made-up players and games, so the app can be tried without any keys. Everything goes through the same
//! parsers as real Riot data. Nothing here reflects real win rates.
use crate::{app::App, champs::*, data::*};
use serde_json::{json, Value};
use std::{collections::HashMap, sync::Arc, time::Duration};

pub struct Rng(pub u64);
impl Rng {
    pub fn f(&mut self) -> f32 { self.0 ^= self.0 << 13; self.0 ^= self.0 >> 7; self.0 ^= self.0 << 17; (self.0 % 1_000_003) as f32 / 1_000_003.0 }
    fn n(&mut self, a: f32, b: f32) -> f32 { a + (b - a) * self.f() }
    fn pick(&mut self, w: &[f32]) -> usize { let mut x = self.f() * w.iter().sum::<f32>(); for (i, v) in w.iter().enumerate() { x -= v; if x <= 0.0 { return i; } } w.len() - 1 }
}
const POS: [&str; 5] = ["TOP", "JUNGLE", "MIDDLE", "BOTTOM", "UTILITY"];
const TEAM: [(&str, &[&str]); 5] = [
    ("DemoTop", &["Ornn", "Jax", "Gnar", "Renekton", "KSante", "Aatrox"]), ("DemoJungle", &["Vi", "Sejuani", "Viego", "JarvanIV", "LeeSin"]),
    ("DemoMid", &["Orianna", "Ahri", "Syndra", "Yasuo", "Galio", "Azir"]), ("DemoBot", &["Jinx", "Kaisa", "MissFortune", "Xayah", "Ezreal"]),
    ("DemoSupport", &["Nautilus", "Thresh", "Rakan", "Lulu", "Leona"])];
const ENEMY: [(&str, &[&str]); 5] = [("RivalTop", &["Fiora", "Camille", "Gwen"]), ("RivalJungle", &["Nidalee", "Elise", "Graves"]),
    ("RivalMid", &["Zed", "Leblanc", "Akali"]), ("RivalBot", &["Draven", "Lucian", "Kalista"]), ("RivalSupport", &["Pyke", "Nami", "Bard"])];

pub fn world(reg: &mut Registry) -> (Config, Data) {
    let mut ids: Vec<String> = reg.champs.keys().cloned().collect(); ids.sort();
    let body: serde_json::Map<String, Value> = ids.iter().enumerate().map(|(i, c)| (c.clone(), json!({"key": (i + 1).to_string(), "name": reg.name(c)}))).collect();
    reg.merge_ddragon(DEFAULT_VERSION, &json!({"data": body}));
    let mut r = Rng(0x5EED_1234_ABCD);
    let hidden: HashMap<String, f32> = ids.iter().map(|c| (c.clone(), r.n(-0.045, 0.045))).collect();
    let mut data = Data::default();
    let mut meta = Meta::default();
    for i in 0..6000 { meta.add(&Match::from_riot(&game(reg, &ids, &hidden, &mut r, i, None), reg).expect("demo game")); }
    data.meta.insert("16.24".into(), meta);
    for g in 0..160 { let v = game(reg, &ids, &hidden, &mut r, 100_000 + g, Some((&TEAM, "us"))); let m = Match::from_riot(&v, reg).expect("demo game"); data.matches.insert(m.id.clone(), m); }
    for g in 0..40 { let v = game(reg, &ids, &hidden, &mut r, 200_000 + g, Some((&ENEMY, "them"))); let m = Match::from_riot(&v, reg).expect("demo game"); data.matches.insert(m.id.clone(), m); }
    let mut acc = |t: &[(&str, &[&str]); 5], p: &str| t.iter().enumerate().map(|(i, (n, pool))| Account { name: n.to_string(), tag: "DEMO".into(), puuid: format!("{p}{i}"), rank: ["Emerald II 40 LP", "Platinum I 75 LP", "Emerald IV 12 LP"][i % 3].into(),
        mastery: pool.iter().map(|c| (c.to_string(), r.n(20_000.0, 300_000.0) as u32)).collect(), synced: now_ms() }).collect::<Vec<_>>();
    data.accounts = acc(&TEAM, "us"); data.enemies = acc(&ENEMY, "them");
    for m in data.matches.values_mut() { m.lane = Some((0..10).map(|_| [r.n(4600.0, 6400.0) as i32, r.n(90.0, 135.0) as i32]).collect()); }
    for g in 0..160 { let m = Match::from_riot(&game(reg, &ids, &hidden, &mut r, 300_000 + g, Some((&TEAM, "x"))), reg).expect("demo game");
        let side = |t: usize| (0..5).map(|k| m.parts.iter().find(|p| p.team == t && p.role == k).unwrap().champ.clone()).collect::<Vec<_>>();
        data.pro.push(ProGame { date: "2026-12-01".into(), event: "Demo Cup".into(), patch: "16.24".into(), teams: ["Demo Team A".into(), "Demo Team B".into()], winner: m.winner, picks: [side(0), side(1)], bans: m.bans.clone() }); }
    let cfg = Config { roster: TEAM.iter().enumerate().map(|(i, t)| RosterSlot { name: t.0.into(), tag: "DEMO".into(), role: i, active: true, prefs: if i == 2 { [("Yasuo", "never"), ("Hwei", "learning"), ("Ahri", "great")].map(|(a, b)| (a.to_string(), b.to_string())).into() } else { HashMap::new() } }).collect(), ..Default::default() };
    (cfg, data)
}

fn game(reg: &Registry, ids: &[String], hidden: &HashMap<String, f32>, r: &mut Rng, n: usize, team: Option<(&[(&str, &[&str]); 5], &str)>) -> Value {
    let side = (r.f() < 0.5) as usize;
    let mut used: Vec<String> = vec![]; let mut parts = vec![]; let mut edge = 0.0;
    for t in 0..2 { for role in 0..5 {
        let (champ, name, puuid) = loop {
            let (c, nm, id) = match team { Some((tm, p)) if t == side => { let pool = tm[role].1; let w: Vec<f32> = (0..pool.len()).map(|i| 1.0 / (i as f32 + 1.0)).collect(); (pool[r.pick(&w)].to_string(), tm[role].0.to_string(), format!("{p}{role}")) }
                _ => { let w: Vec<f32> = ids.iter().map(|c| crate::engine::table_prior(reg, c, role).powi(2)).collect(); (ids[r.pick(&w)].clone(), "Player".into(), format!("x{n}{t}{role}")) } };
            if !used.contains(&c) { break (c, nm, id); }
        };
        edge += hidden[&champ] * if t == 0 { 1.0 } else { -1.0 }; used.push(champ.clone()); parts.push((t, role, champ, name, puuid));
    } }
    let blue = r.f() < 0.5 + edge;
    let dur = r.n(1300.0, 2300.0);
    let ps: Vec<Value> = parts.iter().map(|(t, role, c, name, id)| {
        let win = (*t == 0) == blue; let m = dur / 60.0;
        json!({"puuid": id, "riotIdGameName": name, "teamId": 100 + 100 * t, "teamPosition": (POS[*role]), "championName": c, "championId": reg.get(c).unwrap().key,
            "kills": r.n(0.0, if win { 11.0 } else { 7.0 }) as u32, "deaths": r.n(1.0, if win { 7.0 } else { 10.0 }) as u32, "assists": r.n(2.0, if win { 16.0 } else { 10.0 }) as u32,
            "totalMinionsKilled": (m * if *role == 4 { 1.0 } else { r.n(5.4, 8.4) }) as u32, "goldEarned": (m * r.n(330.0, 450.0)) as u32, "totalDamageDealtToChampions": (m * r.n(300.0, 1000.0)) as u32,
            "visionScore": (m * if *role == 4 { r.n(1.6, 3.0) } else { r.n(0.5, 1.2) }) as u32 })
    }).collect();
    let bans = |r: &mut Rng| (0..5).map(|_| json!({"championId": reg.get(&ids[(r.f().powi(3) * ids.len() as f32) as usize]).unwrap().key})).collect::<Vec<_>>();
    let (b1, b2) = (bans(r), bans(r));
    json!({"metadata": {"matchId": format!("DEMO_{n}")}, "info": {"mapId": 11, "gameMode": "CLASSIC", "queueId": 440, "gameDuration": dur as i64, "gameVersion": "16.24.1", "gameStartTimestamp": now_ms() - (r.n(0.0, 90.0) * 86_400_000.0) as i64,
        "participants": ps, "teams": [{"teamId": 100, "win": blue, "bans": b1}, {"teamId": 200, "win": !blue, "bans": b2}]}})
}

/// A made-up timeline in Riot's format that matches the game's result and kill counts closely enough to review.
pub fn timeline(m: &Match) -> Value {
    let mut r = Rng(m.id.bytes().fold(77, |a, b| a * 31 + b as u64) | 1);
    let mins = m.dur as usize / 60; let lead = if m.winner == 0 { 1.0 } else { -1.0 };
    let turn = r.n(0.3, 0.7) * mins as f32;
    let mut frames = vec![];
    let mut evs: Vec<Value> = vec![];
    let spots = [[2000., 12500.], [5500., 9000.], [7400., 7400.], [12500., 2500.], [12200., 2400.]];
    for _ in 0..(mins as f32 / 4.5) as usize { // clusters of kills
        let t0 = r.n(240.0, m.dur as f32 - 60.0); let late = t0 > turn * 60.0;
        let (x, y) = (r.n(3500.0, 11500.0), r.n(3500.0, 11500.0)); let n = 1 + r.pick(&[3.0, 2.0, 2.0, 1.5, 1.0]);
        let mut dead = vec![];
        for k in 0..n {
            let red_dies = r.f() < if late { 0.5 + 0.22 * lead } else { 0.5 };
            let (v, o) = if red_dies { (5, 0) } else { (0, 5) };
            let vi = v + r.pick(&[1.0; 5]); if dead.contains(&vi) { continue; } dead.push(vi);
            let ki = o + r.pick(&[1.0; 5]); let a: Vec<usize> = (o..o + 5).filter(|&i| i != ki && r.f() < 0.45).map(|i| i + 1).collect();
            evs.push(json!({"type":"CHAMPION_KILL","timestamp":((t0 + k as f32 * r.n(3.0, 9.0)) * 1000.0) as i64,"killerId":ki+1,"victimId":vi+1,"assistingParticipantIds":a,"position":{"x":x as i64,"y":y as i64}}));
        }
        if n >= 2 && t0 > 360.0 { let red = dead.iter().filter(|d| **d >= 5).count() * 2 < dead.len();
            evs.push(json!({"type":"ELITE_MONSTER_KILL","timestamp":((t0 + r.n(30.0, 55.0)) * 1000.0) as i64,"killerId":1,"killerTeamId":if red {200} else {100},"monsterType":if t0 > 1500.0 && r.f() < 0.5 {"BARON_NASHOR"} else {"DRAGON"}})); }
    }
    evs.sort_by_key(|e| e["timestamp"].as_i64());
    let bias: Vec<f32> = (0..10).map(|_| r.n(0.86, 1.14)).collect();
    for f in 0..=mins {
        let mut pf = serde_json::Map::new();
        for i in 0..10 {
            let s = if i < 5 { 1.0 } else { -1.0 }; let late = (f as f32 - turn).max(0.0);
            let p = spots[i % 5]; let j = if f > 14 { 3500.0 } else { 700.0 };
            pf.insert((i + 1).to_string(), json!({"totalGold": (500.0 + f as f32 * 380.0 * bias[i] + s * lead * late * 45.0) as i64, "minionsKilled": (f as f32 * if i % 5 == 4 { 1.0 } else { 6.8 * bias[i] }) as i64, "jungleMinionsKilled": 0,
                "position": {"x": (p[0] + r.n(-j, j)) as i64, "y": (p[1] + r.n(-j, j)) as i64}}));
        }
        let e: Vec<Value> = evs.iter().filter(|e| e["timestamp"].as_i64().unwrap() / 60_000 == f as i64).cloned().collect();
        frames.push(json!({"timestamp": f * 60_000, "participantFrames": pf, "events": e}));
    }
    json!({"info": {"frames": frames}})
}

/// Plays a tournament draft on a loop, as the League client would report it.
pub async fn live_loop(app: Arc<App>) {
    let step = std::env::var("FIVESTACK_DEMO_STEP").ok().and_then(|s| s.parse().ok()).unwrap_or(6);
    loop { for n in 0..=22 {
        let v = session(&app.reg.read().unwrap(), n);
        let fix = app.role_fix.read().unwrap().clone();
        let mut l = crate::lcu::parse(&v, &app.brain(), &fix);
        l.status = "Demo draft".into();
        *app.live.write().unwrap() = l;
        tokio::time::sleep(Duration::from_secs(if n >= 20 { step * 3 } else { step })).await;
    } }
}
pub fn session(reg: &Registry, n: usize) -> Value {
    // (action, cell, champion). We are cells 0 to 4, on blue side.
    const S: [(&str, i64, &str); 20] = [("ban", 0, "Zed"), ("ban", 5, "Vi"), ("ban", 1, "Draven"), ("ban", 6, "Orianna"), ("ban", 2, "Fiora"), ("ban", 7, "Yunara"),
        ("pick", 1, "Sejuani"), ("pick", 6, "Nidalee"), ("pick", 8, "Lucian"), ("pick", 2, "Ahri"), ("pick", 4, "Rakan"), ("pick", 9, "Nami"),
        ("ban", 8, "Xayah"), ("ban", 3, "Camille"), ("ban", 9, "Ornn"), ("ban", 4, "Gwen"), ("pick", 7, "Leblanc"), ("pick", 3, "Jinx"), ("pick", 0, "Gnar"), ("pick", 5, "Aatrox")];
    let k = |c: &str| reg.get(c).map_or(0, |c| c.key);
    let acts: Vec<Value> = S.iter().enumerate().map(|(i, s)| json!([{"actorCellId": s.1, "championId": if i < n { k(s.2) } else { 0 }, "completed": i < n, "isInProgress": i == n, "type": s.0}])).collect();
    let pick = |cell: i64| S.iter().take(n).find(|s| s.1 == cell && s.0 == "pick").map_or(0, |s| k(s.2));
    let mem = |cell: i64, pos: &str| json!({"cellId": cell, "championId": pick(cell), "championPickIntent": 0, "assignedPosition": pos, "gameName": ""});
    let ban = |ours: bool| S.iter().take(n).filter(|s| s.0 == "ban" && (s.1 < 5) == ours).map(|s| k(s.2)).collect::<Vec<_>>();
    json!({"localPlayerCellId": 0, "timer": {"phase": if n >= 20 { "FINALIZATION" } else { "BAN_PICK" }, "adjustedTimeLeftInPhase": 27000}, "actions": acts, "bans": {"myTeamBans": ban(true), "theirTeamBans": ban(false)},
        "myTeam": [mem(0, "top"), mem(1, "jungle"), mem(2, "middle"), mem(3, "bottom"), mem(4, "utility")], "theirTeam": (5..10).map(|c| mem(c, "")).collect::<Vec<_>>()})
}
