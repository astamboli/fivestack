//! Turns one game's timeline into moments worth watching and plain feedback.
use crate::{data::*, engine::*};
use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;

#[derive(Clone, Debug, Default, Serialize)]
pub struct Moment { /** seconds */ pub t: f32, pub kind: String, pub title: String, pub detail: String, pub players: Vec<String>, pub good: bool, pub weight: f32 }
#[derive(Clone, Debug, Default, Serialize)]
pub struct PlayerReview { pub name: String, pub champ: String, pub role: usize, pub kda: String, pub stats: Vec<(String, String, String)>, pub strengths: Vec<String>, pub fixes: Vec<String>, pub focus: String }
#[derive(Clone, Debug, Default, Serialize)]
pub struct Review {
    pub id: String, pub win: bool, pub dur: u32, pub side: usize, pub has_timeline: bool,
    pub players: Vec<PlayerReview>, pub team_good: Vec<String>, pub team_fix: Vec<String>, pub moments: Vec<Moment>,
    pub gold: Vec<i64>, pub draft: CompRead, pub enemy_draft: CompRead, pub champs: [Vec<String>; 2],
}

pub fn clock(s: f32) -> String { format!("{}:{:02}", s as u32 / 60, s as u32 % 60) }

struct Kill { t: f32, killer: usize, victim: usize, assists: Vec<usize>, x: f32, y: f32 }

pub fn review(m: &Match, tl: Option<&Value>, us: &[String], b: &Brain) -> Option<Review> {
    let side = m.parts.iter().filter(|p| us.contains(&p.puuid)).fold([0, 0], |mut a, p| { a[p.team] += 1; a });
    if side == [0, 0] { return None; }
    let team = (side[1] > side[0]) as usize;
    let mine = |i: usize| m.parts[i].team == team;
    let nm = |i: usize| { let p = &m.parts[i]; if us.contains(&p.puuid) && !p.name.is_empty() { p.name.clone() } else { b.reg.name(&p.champ) } };
    let ch = |i: usize| b.reg.name(&m.parts[i].champ);
    let mins = m.dur as f32 / 60.0;
    let comp = |t: usize| -> Vec<(String, usize)> { m.parts.iter().filter(|p| p.team == t).map(|p| (p.champ.clone(), p.role)).collect() };
    let mut r = Review { id: m.id.clone(), win: m.winner == team, dur: m.dur, side: team, draft: b.read(&comp(team)), enemy_draft: b.read(&comp(1 - team)), ..Default::default() };
    for t in 0..2 { let mut c = comp(if t == 0 { team } else { 1 - team }); c.sort_by_key(|x| x.1); r.champs[t] = c.into_iter().map(|x| x.0).collect(); }

    let empty = vec![];
    let frames = tl.and_then(|t| t["info"]["frames"].as_array()).unwrap_or(&empty);
    r.has_timeline = !frames.is_empty();
    let pf = |f: &Value, i: usize, k: &str| f["participantFrames"][(i + 1).to_string()][k].as_f64().unwrap_or(0.0);
    let ftime = |f: &Value| f["timestamp"].as_f64().unwrap_or(0.0) as f32 / 1000.0;
    r.gold = frames.iter().map(|f| (0..10).map(|i| pf(f, i, "totalGold") as i64 * if mine(i) { 1 } else { -1 }).sum()).collect();
    // Riot records positions once a minute, so anything based on them is an estimate.
    let pos = |i: usize, t: f32| -> Option<(f32, f32)> {
        let k = frames.iter().rposition(|f| ftime(f) <= t)?; let (a, z) = (&frames[k], frames.get(k + 1).unwrap_or(&frames[k]));
        let u = ((t - ftime(a)) / (ftime(z) - ftime(a)).max(1.0)).clamp(0.0, 1.0);
        let g = |f: &Value, c: &str| f["participantFrames"][(i + 1).to_string()]["position"][c].as_f64().map(|v| v as f32);
        Some((g(a, "x")? * (1.0 - u) + g(z, "x")? * u, g(a, "y")? * (1.0 - u) + g(z, "y")? * u))
    };
    let (mut kills, mut objs, mut towers) = (vec![], vec![], vec![]);
    for e in frames.iter().flat_map(|f| f["events"].as_array().into_iter().flatten()) {
        let t = e["timestamp"].as_f64().unwrap_or(0.0) as f32 / 1000.0;
        match e["type"].as_str().unwrap_or("") {
            "CHAMPION_KILL" => { let v = e["victimId"].as_u64().unwrap_or(0) as usize; if (1..=10).contains(&v) { kills.push(Kill { t, killer: e["killerId"].as_u64().unwrap_or(0) as usize, victim: v - 1,
                assists: e["assistingParticipantIds"].as_array().into_iter().flatten().filter_map(|a| a.as_u64()).filter(|a| (1..=10).contains(a)).map(|a| a as usize - 1).collect(),
                x: e["position"]["x"].as_f64().unwrap_or(0.0) as f32, y: e["position"]["y"].as_f64().unwrap_or(0.0) as f32 }); } }
            "ELITE_MONSTER_KILL" => {
                let id = e["killerId"].as_u64().unwrap_or(0) as usize;
                let tm = match e["killerTeamId"].as_i64() { Some(100) => 0, Some(200) => 1, _ if (1..=10).contains(&id) => m.parts[id - 1].team, _ => continue };
                objs.push((t, tm == team, match e["monsterType"].as_str().unwrap_or("") { "DRAGON" if e["monsterSubType"] == "ELDER_DRAGON" => "Elder Dragon".to_string(), "DRAGON" => "Dragon".into(), "BARON_NASHOR" => "Baron".into(), "RIFTHERALD" => "Rift Herald".into(), "HORDE" => "Voidgrubs".into(), o => title(o) }));
            }
            // teamId is the side that lost the building
            "BUILDING_KILL" => towers.push((t, (e["teamId"].as_i64() == Some(200)) as usize != team)),
            _ => {}
        }
    }

    // ---- moments ----
    let mut tags: HashMap<usize, HashMap<&str, u32>> = HashMap::new();
    for (n, k) in kills.iter().enumerate() {
        if !mine(k.victim) { continue; }
        let mut why = vec![]; let mut w = 1.0;
        let traded = kills.iter().any(|o| !mine(o.victim) && (o.t - k.t).abs() <= 12.0);
        let foes = k.assists.iter().filter(|&&a| !mine(a)).count() + (k.killer > 0) as usize;
        let dead = |i: usize| kills[..n].iter().any(|o| o.victim == i && k.t - o.t < 25.0);
        let near = (0..10).filter(|&i| mine(i) && i != k.victim && !dead(i)).filter(|&i| pos(i, k.t).is_some_and(|p| (p.0 - k.x).hypot(p.1 - k.y) < 3500.0)).count();
        let next = objs.iter().find(|o| !o.1 && o.0 > k.t && o.0 - k.t <= 60.0 && o.2 != "Voidgrubs");
        let deep = if team == 0 { k.x + k.y > 17500.0 } else { k.x + k.y < 12200.0 };
        let mut tag = |s: &'static str| *tags.entry(k.victim).or_default().entry(s).or_default() += 1;
        if let Some(o) = next { why.push(format!("They took {} {:.0} seconds later.", o.2, o.0 - k.t)); w += 2.5; tag("objective"); }
        if near == 0 && k.t > 840.0 { why.push(format!("Looks isolated, with no teammate close{}.", if deep { " and deep on their side" } else { "" })); w += 1.5; tag("alone"); }
        if foes >= 2 && !traded { why.push(format!("{foes} enemies involved and nothing back for it.")); w += 0.7; }
        if k.t < 840.0 && foes == 1 && k.killer > 0 && m.parts[k.killer - 1].role == m.parts[k.victim].role { why.push("Solo death in lane.".into()); w += 0.8; tag("lane"); }
        if k.t < 840.0 && k.killer > 0 && (k.assists.iter().chain([&(k.killer - 1)])).any(|&i| !mine(i) && m.parts[i].role == 1) && m.parts[k.victim].role != 1 { why.push("Ganked. Check wave position and river vision beforehand.".into()); w += 0.6; tag("gank"); }
        if !traded { tag("untraded"); }
        if w >= 1.5 { r.moments.push(Moment { t: k.t, kind: "Death".into(), title: format!("{} dies{}", nm(k.victim), if k.killer > 0 { format!(" to {}", ch(k.killer - 1)) } else { String::new() }), detail: why.join(" "), players: vec![nm(k.victim)], good: false, weight: w }); }
    }
    // Fights: kills close together in time and space.
    let mut i = 0;
    let mut fights = [0, 0];
    while i < kills.len() {
        let mut j = i;
        while j + 1 < kills.len() && kills[j + 1].t - kills[j].t <= 15.0 && (kills[j + 1].x - kills[j].x).hypot(kills[j + 1].y - kills[j].y) < 4500.0 { j += 1; }
        if j - i >= 2 {
            let us_k = kills[i..=j].iter().filter(|k| !mine(k.victim)).count(); let th = j - i + 1 - us_k;
            let win = us_k > th;
            if us_k != th { fights[!win as usize] += 1; }
            let first = &kills[i];
            let after = objs.iter().find(|o| o.0 > kills[j].t && o.0 - kills[j].t < 60.0);
            let mut d = format!("{} went down first.", nm(first.victim));
            match after { Some(o) => d += &format!(" {} took {} after.", if o.1 { "You" } else { "They" }, o.2), None if win && us_k - th >= 2 && kills[j].t > 900.0 => {
                if !towers.iter().any(|x| x.1 && x.0 > kills[j].t && x.0 - kills[j].t < 60.0) { d += " You won it but took no objective or tower in the next minute." } }, _ => {} }
            r.moments.push(Moment { t: first.t, kind: "Fight".into(), title: format!("Fight {} {us_k} for {th}", if win { "won" } else if us_k == th { "even" } else { "lost" }), detail: d, players: vec![], good: win, weight: 1.5 + (us_k as f32 - th as f32).abs() * 0.6 });
        }
        i = j + 1;
    }
    for o in objs.iter().filter(|o| ["Baron", "Elder Dragon"].contains(&o.2.as_str())) {
        r.moments.push(Moment { t: o.0, kind: "Objective".into(), title: format!("{} {}", if o.1 { "You took" } else { "They took" }, o.2), detail: "Watch the minute before: who had vision, and who arrived first?".into(), players: vec![], good: o.1, weight: 2.0 });
    }
    // Largest gold swing against us in any four minutes.
    if r.gold.len() > 6 {
        let (a, d) = (0..r.gold.len() - 4).map(|a| (a, r.gold[a + 4] - r.gold[a])).min_by_key(|x| x.1).unwrap();
        if d <= -2000 { r.moments.push(Moment { t: ftime(&frames[a]), kind: "Swing".into(), title: format!("{:.1}k gold swing against you", -d as f32 / 1000.0), detail: format!("From {} to {}. {}", clock(ftime(&frames[a])), clock(ftime(&frames[a + 4])), if r.gold[a] > 1000 { "You were ahead before this." } else { "" }), players: vec![], good: false, weight: 2.4 }); }
    }
    r.moments.sort_by(|a, b| b.weight.partial_cmp(&a.weight).unwrap()); r.moments.truncate(14);
    r.moments.sort_by(|a, b| a.t.partial_cmp(&b.t).unwrap());

    // ---- players ----
    let team_k: u32 = m.parts.iter().filter(|p| p.team == team).map(|p| p.k).sum();
    let team_dmg: u32 = m.parts.iter().filter(|p| p.team == team).map(|p| p.dmg).sum();
    let at15 = frames.iter().find(|f| ftime(f) >= 899.0);
    for (i, p) in m.parts.iter().enumerate().filter(|(_, p)| p.team == team && us.contains(&p.puuid)) {
        let o = m.parts.iter().position(|x| x.team != team && x.role == p.role);
        let hist = b.us.iter().flatten().find(|x| x.puuid == p.puuid).filter(|h| h.games >= 10);
        let mut v = PlayerReview { name: nm(i), champ: p.champ.clone(), role: p.role, kda: format!("{}/{}/{}", p.k, p.d, p.a), ..Default::default() };
        let (cs, vis) = (p.cs as f32 / mins, p.vision as f32 / mins);
        let kp = (p.k + p.a) as f32 / team_k.max(1) as f32 * 100.0;
        let share = p.dmg as f32 / team_dmg.max(1) as f32 * 100.0;
        let op = o.map(|o| &m.parts[o]);
        let mut st = |n: &str, a: String, c: String| v.stats.push((n.into(), a, c));
        st("CS per min", format!("{cs:.1}"), hist.map_or(String::new(), |h| format!("usually {:.1}", h.cs_min)));
        st("Kill participation", format!("{kp:.0}%"), String::new());
        st("Damage share", format!("{share:.0}%"), String::new());
        st("Vision per min", format!("{vis:.1}"), op.map_or(String::new(), |x| format!("opponent {:.1}", x.vision as f32 / mins)));
        let mut fix: Vec<(f32, String, String)> = vec![]; let mut good = vec![];
        if let (Some(f), Some(o)) = (at15, o) {
            let g = pf(f, i, "totalGold") - pf(f, o, "totalGold");
            let c = |i| pf(f, i, "minionsKilled") + pf(f, i, "jungleMinionsKilled");
            v.stats.push(("Gold at 15".into(), format!("{g:+.0}"), format!("vs {}", ch(o))));
            if g >= 700.0 { good.push(format!("Won the early game, {g:.0} gold up on {} at 15.", ch(o))); }
            if g <= -800.0 { fix.push((-g as f32 / 500.0, format!("Down {:.0} gold and {:.0} CS on {} at 15.", -g, (c(o) - c(i)).max(0.0), ch(o)), "Rewatch your first two deaths or recalls in lane and note the wave state at each one.".into())); }
        }
        let tg = tags.get(&i).cloned().unwrap_or_default();
        let n = |k: &str| tg.get(k).copied().unwrap_or(0);
        if n("objective") >= 1 { fix.push((0.4 + 0.9 * n("objective") as f32, format!("{} death{} in the minute before they took a major objective.", n("objective"), if n("objective") == 1 { "" } else { "s" }), "From one minute before each spawn, no solo side lanes and no face-checking. Move with someone.".into())); }
        if n("alone") >= 2 { fix.push((1.0 + n("alone") as f32, format!("{} deaths after laning that look isolated.", n("alone")), "Before crossing the river, count visible enemies. If three or more are missing, stay on your half.".into())); }
        if n("gank") >= 2 { fix.push((1.8, format!("Died to ganks {} times before 14 minutes.", n("gank")), "Ward before you push past the middle of the lane, and hold the wave near your tower without one.".into())); }
        if n("lane") >= 2 { fix.push((1.7, format!("{} solo deaths in lane.", n("lane")), "Practice trading only when their key cooldown is down, and recall at half health with a pushed wave.".into())); }
        if p.d >= 7 && fix.is_empty() { fix.push((1.5, if n("untraded") > 0 { format!("{} deaths is a lot, and {} got nothing back.", p.d, n("untraded")) } else { format!("{} deaths is a lot.", p.d) }, "Aim for five or fewer next game, even if it means giving up a wave.".into())); }
        if let Some(h) = hist {
            if p.role != 4 && cs < h.cs_min - 1.0 { fix.push((1.2, format!("CS was {:.1} a minute below your average.", h.cs_min - cs), "Look for side waves nobody collected between 14 and 25 minutes.".into())); }
            if p.role != 4 && cs > h.cs_min + 0.8 { good.push(format!("Farmed better than usual at {cs:.1} CS a minute.")); }
            if (p.d as f32) < h.deaths - 2.0 { good.push(format!("Stayed alive: {} deaths against your usual {:.1}.", p.d, h.deaths)); }
        }
        if let Some(x) = op {
            let ov = x.vision as f32 / mins;
            if vis > ov * 1.3 && vis >= 0.8 { good.push("Clearly out-visioned your opponent.".into()); }
            if [1, 4].contains(&p.role) && vis < ov * 0.75 { fix.push((1.3, format!("Vision was well behind {} ({vis:.1} against {ov:.1} a minute).", b.reg.name(&x.champ)), "Buy a control ward on every recall and place it before the next objective.".into())); }
        }
        if kp >= 65.0 { good.push(format!("Involved in {kp:.0}% of the team's kills.")); }
        if share >= 28.0 { good.push(format!("Carried {share:.0}% of the team's damage.")); }
        if p.role != 0 && kp < 35.0 && mins > 20.0 { fix.push((1.1, format!("Only in {kp:.0}% of kills."), "After your tower falls, or theirs does, ask where the next fight is and get there first.".into())); }
        fix.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap());
        v.focus = fix.first().map(|f| f.2.clone()).unwrap_or_else(|| "Nothing stood out in the numbers. Pick one fight from the list and check your positioning in it.".into());
        v.fixes = fix.into_iter().map(|f| f.1).take(3).collect();
        good.truncate(3); if good.is_empty() && p.d <= 4 { good.push(format!("Kept deaths low ({}).", p.d)); }
        v.strengths = good;
        r.players.push(v);
    }
    r.players.sort_by_key(|p| p.role);

    // ---- team ----
    let cnt = |n: &str, u: bool| objs.iter().filter(|o| o.1 == u && o.2 == n).count();
    let (du, dt) = (cnt("Dragon", true), cnt("Dragon", false));
    if r.has_timeline {
        if du >= dt + 2 { r.team_good.push(format!("Controlled dragons, {du} to {dt}.")); }
        if dt >= du + 2 { r.team_fix.push(format!("Lost the dragon race {du} to {dt}. Group on that side 60 seconds early.")); }
        if fights[0] > fights[1] && fights[0] >= 2 { r.team_good.push(format!("Won {} of {} decided fights.", fights[0], fights[0] + fights[1])); }
        if fights[1] > fights[0] && fights[1] >= 2 { r.team_fix.push(format!("Lost {} of {} decided fights. Check who went down first in each.", fights[1], fights[0] + fights[1])); }
        let peak = r.gold.iter().copied().max().unwrap_or(0);
        if !r.win && peak >= 2500 { r.team_fix.push(format!("You were up {:.1}k gold at your best and still lost. Work on closing: vision first, then Baron or a siege.", peak as f32 / 1000.0)); }
        let low = r.gold.iter().copied().min().unwrap_or(0);
        if r.win && low <= -2500 { r.team_good.push(format!("Came back from {:.1}k gold down.", -low as f32 / 1000.0)); }
        let ob: u32 = tags.values().map(|t| t.get("objective").copied().unwrap_or(0)).sum();
        if ob >= 3 { r.team_fix.push(format!("{ob} deaths came right before they took an objective. That is the biggest thing to fix as a group.")); }
    }
    let (mv, tv) = m.parts.iter().fold((0, 0), |a, p| if p.team == team { (a.0 + p.vision, a.1) } else { (a.0, a.1 + p.vision) });
    if mv as f32 > tv as f32 * 1.15 { r.team_good.push(format!("Better vision overall, {mv} to {tv}.")); }
    if (mv as f32) < tv as f32 * 0.85 { r.team_fix.push(format!("Behind on vision, {mv} to {tv}.")); }
    if !r.draft.gaps.is_empty() { r.team_fix.push(format!("Draft: {}.", r.draft.gaps[0].to_lowercase())); }
    Some(r)
}
fn title(o: &str) -> String { let s = o.replace('_', " ").to_lowercase(); s.chars().next().map(|c| c.to_uppercase().collect::<String>() + &s[c.len_utf8()..]).unwrap_or_else(|| "Objective".into()) }
