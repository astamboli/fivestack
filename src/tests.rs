use crate::{champs::*, data::*, demo, engine::*, opgg, pro, review, riot, video, web};
use serde_json::json;

fn setup() -> (Registry, Config, Data) { let mut r = Registry::builtin(); let (c, d) = demo::world(&mut r); (r, c, d) }
fn s(x: &str) -> Option<String> { Some(x.into()) }

#[test] fn champion_table_is_sane() {
    let r = Registry::builtin();
    assert_eq!(r.champs.len(), 172);
    assert!(r.champs.values().all(|c| !c.roles.is_empty() && c.roles.len() <= 4));
    assert_eq!(r.canon("FiddleSticks"), Some("Fiddlesticks"));
    for role in 0..5 { assert!(r.champs.values().filter(|c| c.roles[0] == role).count() >= 18); }
}
#[test] fn new_champion_from_ddragon_is_usable() {
    let mut r = Registry::builtin();
    r.merge_ddragon("17.1.1", &json!({"data": {"Locke": {"key": "999", "name": "Locke", "tags": ["Assassin"], "info": {"attack": 8, "magic": 3}}, "Ahri": {"key": "103", "name": "Ahri"}}}));
    assert_eq!(r.by_key(999), Some("Locke")); assert!(r.get("Locke").unwrap().guessed);
    assert_eq!(r.by_key(103), Some("Ahri")); assert!(!r.get("Ahri").unwrap().guessed);
}
#[test] fn picks_never_repeat_taken_champions_and_use_player_pools() {
    let (r, c, d) = setup(); let b = Brain::build(&r, &c, &d);
    let dr = Draft { ours: [None, s("Vi"), None, None, None], theirs: vec![EnemyPick { champ: "Zed".into(), role: None }], our_bans: vec!["Orianna".into()], fearless: vec!["Ahri".into()], ..Default::default() };
    let e = b.eval(&dr);
    assert!(e.picks[1].is_empty()); assert_eq!(e.enemy_roles, vec![2]);
    for r in [0, 2, 3, 4] { assert_eq!(e.picks[r].len(), 8); for p in &e.picks[r] { assert!(!["Vi", "Zed", "Orianna", "Ahri"].contains(&p.champ.as_str())); assert!(p.total.is_finite()); } }
    assert!(e.picks.iter().flatten().filter(|p| p.games >= 3).count() >= 10);
    assert!(e.bans.iter().all(|x| !["Vi", "Zed", "Orianna", "Ahri"].contains(&x.champ.as_str()) && !x.reasons.is_empty()));
}
#[test] fn scouted_mains_get_banned_first() {
    let (r, mut c, d) = setup(); c.meta_weight = 0.3; let b = Brain::build(&r, &c, &d);
    let e = b.eval(&Draft::default());
    assert!(e.bans.iter().take(4).filter(|x| x.reasons.iter().any(|w| w.contains("Rival"))).count() >= 3, "{:?}", e.bans);
}
#[test] fn comps_are_valid_varied_and_filterable() {
    let (r, c, d) = setup(); let b = Brain::build(&r, &c, &d);
    let v = b.best_comps(None, &["Jinx".into()]);
    assert!(v.len() >= 3);
    for x in &v { let mut u = x.champs.clone(); u.sort(); u.dedup(); assert_eq!(u.len(), 5); assert!(!x.champs.contains(&"Jinx".to_string())); }
    assert!(v.windows(2).all(|w| w[0].score >= w[1].score));
    assert!(b.best_comps(Some("Dive"), &[]).iter().all(|x| x.read.style == "Dive"));
}
#[test] fn works_with_no_data_at_all() {
    let r = Registry::builtin(); let b = Brain::build(&r, &Config::default(), &Data::default());
    assert!(b.eval(&Draft::default()).picks.iter().all(|p| p.len() == 8)); assert!(!b.best_comps(None, &[]).is_empty());
}
#[test] fn team_reading_spots_problems() {
    let (r, c, d) = setup(); let b = Brain::build(&r, &c, &d);
    let f = |a: [&str; 5]| b.read(&a.iter().enumerate().map(|(i, x)| (x.to_string(), i)).collect::<Vec<_>>());
    let bad = f(["Quinn", "Khazix", "Zed", "Ezreal", "Senna"]);
    assert!(bad.gaps.iter().any(|g| g.contains("frontline")) && bad.gaps.iter().any(|g| g.contains("start a fight")) && bad.gaps.iter().any(|g| g.contains("armor")), "{:?}", bad.gaps);
    let good = f(["Ornn", "Sejuani", "Orianna", "Jinx", "Lulu"]);
    assert!(good.gaps.is_empty(), "{:?}", good.gaps); assert!(good.score > bad.score + 5.0);
    assert_eq!(f(["Jayce", "Nidalee", "Xerath", "Ezreal", "Karma"]).style, "Poke");
    assert_eq!(f(["Fiora", "Nocturne", "TwistedFate", "Sivir", "Karma"]).style, "Split push");
}
#[test] fn known_matchup_moves_the_score() {
    let (r, c, mut d) = setup();
    let m = d.meta.get_mut("16.24").unwrap(); m.vs.insert("Syndra:2>Zed:2".into(), Wl { w: 20.0, n: 200.0 });
    let b = Brain::build(&r, &c, &d); assert!(b.vs_pts(("Syndra", 2), ("Zed", 2)) <= -3.9);
}
#[test] fn champ_select_is_read_correctly() {
    let (r, c, d) = setup(); let b = Brain::build(&r, &c, &d);
    let l = crate::lcu::parse(&demo::session(&r, 9), &b, &Default::default()); let x = l.draft.unwrap();
    assert_eq!(x.ours[1], s("Sejuani")); assert_eq!(x.theirs.iter().map(|t| t.champ.as_str()).collect::<Vec<_>>(), ["Nidalee", "Lucian"]);
    assert_eq!((x.our_bans.len(), x.their_bans.len(), x.side), (3, 3, 0)); assert_eq!((x.turn.as_str(), x.on_clock.clone()), ("pick", vec![2]));
    // A hover must not count as a pick.
    let mut v = demo::session(&r, 6); v["myTeam"][2]["championId"] = json!(r.get("Azir").unwrap().key);
    let x = crate::lcu::parse(&v, &b, &Default::default()).draft.unwrap(); assert_eq!(x.ours[2], None); assert_eq!(x.hover[2], s("Azir"));
    // Custom lobby: no assigned roles, one recognised name, and a manual fix.
    for i in 0..5 { v["myTeam"][i]["assignedPosition"] = json!(""); v["myTeam"][i]["championId"] = json!(0); }
    v["myTeam"][0]["gameName"] = json!("DemoSupport");
    let l = crate::lcu::parse(&v, &b, &[(3, 0)].into()); assert_eq!(l.cells[4], 0); assert_eq!(l.cells[0], 3);
    // Red side, junk input.
    v["localPlayerCellId"] = json!(7); assert_eq!(crate::lcu::parse(&v, &b, &Default::default()).draft.unwrap().side, 1);
    assert!(crate::lcu::parse(&json!({}), &b, &Default::default()).draft.is_some());
}
#[test] fn review_finds_a_death_before_baron() {
    let (r, c, d) = setup(); let b = Brain::build(&r, &c, &d);
    let ids: Vec<String> = (0..5).map(|i| format!("us{i}")).collect();
    let mut m = d.matches.values().find(|m| m.parts[2].puuid == "us2").unwrap().clone(); m.dur = 1800;
    let fr = |t: i64, ev: serde_json::Value| { let mut p = serde_json::Map::new(); for i in 1..=10 { p.insert(i.to_string(), json!({"totalGold": 500 + t * if i == 3 { 200 } else { 300 }, "minionsKilled": t * 6, "jungleMinionsKilled": 0, "position": {"x": if i == 3 { 12000 } else { 2000 }, "y": if i == 3 { 12000 } else { 2000 }}})); } json!({"timestamp": t * 60000, "participantFrames": p, "events": ev}) };
    let frames: Vec<_> = (0..=30).map(|t| fr(t, if t == 24 { json!([{"type": "CHAMPION_KILL", "timestamp": 1450000, "killerId": 8, "victimId": 3, "assistingParticipantIds": [7], "position": {"x": 12000, "y": 12000}}, {"type": "ELITE_MONSTER_KILL", "timestamp": 1480000, "killerId": 7, "killerTeamId": 200, "monsterType": "BARON_NASHOR"}]) } else { json!([]) })).collect();
    let v = review::review(&m, Some(&json!({"info": {"frames": frames}})), &ids, &b).unwrap();
    let x = v.moments.iter().find(|x| x.kind == "Death").unwrap();
    assert!(x.detail.contains("Baron 30 seconds later") && x.detail.contains("isolated") && x.title.contains("DemoMid"), "{x:?}");
    let p = &v.players[2]; assert!(p.fixes.iter().any(|f| f.contains("objective")) && p.fixes.iter().any(|f| f.contains("1500 gold")), "{:?}", p.fixes);
    assert!(review::review(&m, None, &ids, &b).is_some()); assert!(review::review(&m, None, &["nobody".into()], &b).is_none());
}
#[test] fn every_demo_game_reviews() { let (r, c, d) = setup(); let b = Brain::build(&r, &c, &d); let ids: Vec<String> = (0..5).map(|i| format!("us{i}")).collect();
    for m in d.matches.values().filter(|m| m.parts.iter().any(|p| p.puuid == "us0")) { let v = review::review(m, Some(&demo::timeline(m)), &ids, &b).unwrap(); assert_eq!(v.players.len(), 5); } }
#[test] fn skips_remakes_and_other_modes() {
    let r = Registry::builtin(); assert!(Match::from_riot(&json!({"info": {"mapId": 12, "gameMode": "ARAM", "participants": []}}), &r).is_none()); assert!(Match::from_riot(&json!({}), &r).is_none());
}
#[test] fn small_helpers() {
    let mut v: Vec<String> = ["NA1_99", "NA1_1000", "NA1_99", "NA1_500"].map(String::from).into(); riot::newest_first(&mut v); assert_eq!(v, ["NA1_1000", "NA1_500", "NA1_99"]);
    let g = |x: &[Option<&str>]| video::offset_from(&[300.0, 600.0, 900.0], &x.iter().map(|o| o.map(String::from)).collect::<Vec<_>>());
    assert_eq!(g(&[Some("4:00"), None, Some("14:00")]), Some(60.0)); assert_eq!(g(&[Some("4:00"), Some("2:00"), None]), None);
    assert_eq!(web::riot_ids("Hide on bush#KR1, bad, A b#NA1"), vec![("Hide on bush".to_string(), "KR1".to_string()), ("A b".into(), "NA1".into())]);
    assert_eq!(riot::enc("Hide on bush"), "Hide%20on%20bush"); assert_eq!(crate::ai::json_in("Sure! [\"1:02\", null] ok"), Some(json!(["1:02", null])));
}

#[test] fn opgg_replies_are_understood() {
    // The documented shape: class lines, then a Python-style value.
    let t = "class LolListChampionDetails: data\nclass Data: champions\nclass Champion: id,name,spells\n\nLolListChampionDetails(Data([Champion(86,\"Garen\",[None,True,-1.5,'it\\'s'])]))";
    assert_eq!(opgg::unrepr(t).unwrap(), json!({"data": {"champions": [{"id": 86, "name": "Garen", "spells": [null, true, -1.5, "it's"]}]}}));
    assert!(opgg::unrepr("Broken(").is_none());
    assert_eq!(opgg::expand("a.{b,c[].{d,e}}"), ["a.b", "a.c[].d", "a.c[].e"]);
    assert!(opgg::paths("Fields: data.positions.top[].{champion, win_rate}. Done, e.g. this").contains(&"data.positions.top[].win_rate".to_string()));
    assert_eq!(opgg::rpc("event: message\ndata: {\"id\":3,\"result\":1}\n\n", 3).unwrap()["result"], 1);
    let r = Registry::builtin(); let mut o = vec![];
    opgg::rows(&json!({"data": {"positions": {"adc": [{"champion": "KAI_SA", "win_rate": 0.51, "play": 900}], "mid": [{"name": "Vel'Koz", "average_stats": {"win_rate": 52.0, "pick_rate": 0.02}}]}, "strong_counters": [{"champion_name": "Nunu & Willump", "play": 200, "win": 110}]}}), &r, None, "", &mut o);
    assert_eq!(o.len(), 3); let f = |c: &str| o.iter().find(|x| x.champ == c).unwrap();
    assert_eq!((f("Kaisa").role, f("Velkoz").role), (Some(3), Some(2))); assert!((f("Velkoz").wr - 0.52).abs() < 1e-4 && (f("Nunu").wr - 0.55).abs() < 1e-4); assert_eq!(f("Nunu").group, "strong_counters");
}
#[test] fn counter_direction_is_worked_out_or_refused() {
    let own: std::collections::HashMap<_, _> = (0..20).map(|i| ((format!("c{i}"), 2), 0.45 + i as f32 * 0.005)).collect();
    let mut v = vec![]; for a in 0..20 { for b in 0..20 { if a != b { v.push(((format!("c{a}"), 2), format!("c{b}"), 0.5 + (a as f32 - b as f32) * 0.004, 100.0)); } } }
    assert_eq!(opgg::orient(&v, &own), Some(false));
    for x in v.iter_mut() { x.2 = 1.0 - x.2; } assert_eq!(opgg::orient(&v, &own), Some(true));
    for (i, x) in v.iter_mut().enumerate() { x.2 = if i % 2 == 0 { 0.52 } else { 0.48 }; } assert_eq!(opgg::orient(&v, &own), None);
}
#[test] fn ratings_change_suggestions_sensibly() {
    let (r, mut c, d) = setup(); let b = Brain::build(&r, &c, &d);
    assert!(!b.eval(&Draft::default()).picks[2].iter().any(|p| p.champ == "Yasuo")); assert!(b.best_comps(None, &[]).iter().all(|x| x.champs[2] != "Yasuo" && x.backups[2].iter().all(|y| y != "Yasuo")));
    let before = b.comfort(b.us[0].as_ref(), "Kled", 0); let ornn = b.comfort(b.us[0].as_ref(), "Ornn", 0);
    c.roster[0].prefs = [("Kled".to_string(), "great".to_string()), ("Ornn".to_string(), "great".to_string())].into(); let b = Brain::build(&r, &c, &d);
    let (k, o) = (b.comfort(b.us[0].as_ref(), "Kled", 0) - before, b.comfort(b.us[0].as_ref(), "Ornn", 0) - ornn);
    assert!(k > 5.0 && o < k / 2.0, "{k} {o}"); // moves an unplayed pick a lot and a 60-game pick a little
}
#[test] fn lane_leads_raise_comfort() {
    let (r, c, mut d) = setup(); let base = Brain::build(&r, &c, &d).comfort(Brain::build(&r, &c, &d).us[0].as_ref(), "Ornn", 0);
    for m in d.matches.values_mut() { let l = m.parts.iter().map(|p| [if p.puuid == "us0" { 6500 } else { 5000 }, 100]).collect(); m.lane = Some(l); }
    let b = Brain::build(&r, &c, &d); assert!(b.comfort(b.us[0].as_ref(), "Ornn", 0) > base + 1.0); assert!((b.us[0].as_ref().unwrap().gold15 - 1500.0).abs() < 1.0);
    assert!(lane_at_15(&json!({"info": {"frames": [{"timestamp": 0}]}})).is_empty());
}
#[test] fn team_files_merge_across_api_keys() {
    let (_, _, full) = setup(); let mut mine = Data { accounts: full.accounts.clone(), ..Default::default() };
    let mut ids: Vec<_> = full.matches.keys().cloned().collect(); ids.sort();
    for k in &ids[..100] { mine.matches.insert(k.clone(), full.matches[k].clone()); }
    let mut theirs = Data { accounts: full.accounts.clone(), pro: full.pro.clone(), pro_at: 5, ..Default::default() };
    for k in &ids[50..150] { theirs.matches.insert(k.clone(), full.matches[k].clone()); }
    for a in theirs.accounts.iter_mut() { let n = format!("other-{}", a.puuid); a.puuid = n; } // a different key gives different ids
    for i in 0..5 { theirs.rename_player(&format!("us{i}"), &format!("other-us{i}")); }
    mine.merge(theirs); assert_eq!((mine.matches.len(), mine.accounts.len(), mine.pro.len()), (150, 5, 160));
    let n = |d: &Data, f: &dyn Fn(&&String) -> bool| d.matches.iter().filter(|(k, m)| f(k) && m.parts.iter().any(|p| p.puuid == "us0")).count();
    assert_eq!(n(&mine, &|_| true), n(&full, &|k| ids[..150].contains(k)));
}
#[test] fn pro_drafts_parse() {
    assert_eq!((pro::date(0).as_str(), pro::date(20_814).as_str(), pro::date(19_782).as_str()), ("1970-01-01", "2026-12-27", "2024-02-29"));
    let r = Registry::builtin();
    let g = |a: &str| json!({"cargoquery": [{"title": {"DateTime UTC": "2026-11-01 10:00:00", "Name": "Worlds", "Patch": "26.20", "Team1": "A&amp;B", "Team2": "C", "Winner": "2", "Team1Picks": a, "Team2Picks": "Gnar,Vi,Ahri,Kai&#39;Sa,Nautilus", "Team1Bans": "Azir,None", "Team2Bans": ""}}]});
    let v = pro::parse(&g("Ornn,Nunu &amp; Willump,Orianna,Jinx,Renata Glasc"), &r); assert_eq!((v[0].winner, v[0].teams[0].as_str(), v[0].picks[1][3].as_str(), v[0].picks[0][1].as_str(), v[0].bans.len()), (1, "A&B", "Kaisa", "Nunu", 1));
    assert!(pro::parse(&g("Ornn,Orianna"), &r).is_empty());
    let (r, c, d) = setup(); let s = pro::summary(&Brain::build(&r, &c, &d), &d.pro); assert!(!s["comps"].as_array().unwrap().is_empty()); assert!(s["comps"].as_array().unwrap().iter().all(|x| x["champs"][2] != "Yasuo"));
}
