//! What we keep on disk: settings, our team's games, scouted enemies, and the aggregated meta sample.
use crate::champs::Registry;
use anyhow::{Context, Result};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::Value;
use std::{collections::{HashMap, HashSet}, path::{Path, PathBuf}};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct RosterSlot { pub name: String, pub tag: String, pub role: usize, #[serde(default = "yes")] pub active: bool,
    /// What the player says about their own champions: "great", "ok", "learning" or "never".
    #[serde(default)] pub prefs: HashMap<String, String> }
fn yes() -> bool { true }

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub riot_key: String,
    pub claude_key: String,
    pub claude_model: String,
    pub platform: String,
    pub roster: Vec<RosterSlot>,
    pub games_per_player: usize,
    /// "APEX" or a tier like "GOLD".
    pub meta_tier: String,
    /// 0 = only comfort, 1 = only meta.
    pub meta_weight: f32,
    pub league_path: String,
}
impl Default for Config {
    fn default() -> Self {
        Config { riot_key: String::new(), claude_key: String::new(), claude_model: "claude-opus-5-6".into(), platform: "na1".into(),
            roster: vec![], games_per_player: 200, meta_tier: "EMERALD".into(), meta_weight: 0.5, league_path: String::new() }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Part {
    pub puuid: String, pub name: String, pub team: usize, pub role: usize, pub champ: String,
    pub k: u32, pub d: u32, pub a: u32, pub cs: u32, pub gold: u32, pub dmg: u32, pub taken: u32,
    pub vision: u32, pub ctrl: u32, pub obj_dmg: u32,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Match {
    pub id: String, pub queue: i64, pub patch: String, pub start: i64, pub dur: u32,
    /// 0 = blue, 1 = red
    pub winner: usize,
    /// Kept in Riot's order, so participantId = index + 1.
    pub parts: Vec<Part>,
    pub bans: Vec<String>,
    /// Gold and CS at 15 minutes for each player. None = not fetched yet, empty = not available.
    pub lane: Option<Vec<[i32; 2]>>,
}
/// Reads gold and CS at 15 minutes from a match timeline.
pub fn lane_at_15(tl: &Value) -> Vec<[i32; 2]> {
    let Some(f) = tl["info"]["frames"].as_array().and_then(|f| f.iter().find(|f| f["timestamp"].as_i64().unwrap_or(0) >= 899_000)) else { return vec![] };
    (1..=10).map(|i| { let p = &f["participantFrames"][i.to_string()]; let g = |k: &str| p[k].as_i64().unwrap_or(0) as i32; [g("totalGold"), g("minionsKilled") + g("jungleMinionsKilled")] }).collect()
}

impl Match {
    /// None for anything that isn't a finished 5v5 on Summoner's Rift.
    pub fn from_riot(v: &Value, reg: &Registry) -> Option<Match> {
        let i = &v["info"];
        let ps = i["participants"].as_array()?;
        if i["mapId"].as_i64() != Some(11) || i["gameMode"].as_str() != Some("CLASSIC") || ps.len() != 10 { return None; }
        let mut dur = i["gameDuration"].as_i64()?;
        if dur > 100_000 { dur /= 1000; }
        if dur < 300 || ps.iter().any(|p| p["gameEndedInEarlySurrender"].as_bool() == Some(true)) { return None; }
        let u = |p: &Value, k: &str| p[k].as_u64().unwrap_or(0) as u32;
        let mut parts = vec![];
        for p in ps {
            let champ = p["championId"].as_i64().and_then(|k| reg.by_key(k))
                .or_else(|| p["championName"].as_str().and_then(|n| reg.canon(n)))?.to_string();
            let role = match p["teamPosition"].as_str().unwrap_or("") {
                "TOP" => 0, "JUNGLE" => 1, "MIDDLE" => 2, "BOTTOM" => 3, "UTILITY" => 4, _ => 9 };
            parts.push(Part {
                puuid: p["puuid"].as_str().unwrap_or("").into(),
                name: p["riotIdGameName"].as_str().unwrap_or("").into(),
                team: (p["teamId"].as_i64() == Some(200)) as usize, role, champ,
                k: u(p, "kills"), d: u(p, "deaths"), a: u(p, "assists"),
                cs: u(p, "totalMinionsKilled") + u(p, "neutralMinionsKilled"),
                gold: u(p, "goldEarned"), dmg: u(p, "totalDamageDealtToChampions"), taken: u(p, "totalDamageTaken"),
                vision: u(p, "visionScore"), ctrl: u(p, "visionWardsBoughtInGame"), obj_dmg: u(p, "damageDealtToObjectives"),
            });
        }
        for team in 0..2 {
            let mut seen = [false; 5];
            let ok = parts.iter().filter(|p| p.team == team).all(|p| p.role < 5 && !std::mem::replace(&mut seen[p.role], true));
            if !ok { // Riot leaves roles blank in some queues; work them out from the champions.
                let idx: Vec<usize> = (0..10).filter(|&i| parts[i].team == team).collect();
                if idx.len() != 5 { return None; }
                let cs: Vec<String> = idx.iter().map(|&i| parts[i].champ.clone()).collect();
                let r = crate::engine::assign_roles(&cs, &[None; 5], &|c, r| crate::engine::table_prior(reg, c, r));
                for (n, &i) in idx.iter().enumerate() { parts[i].role = r[n]; }
            }
        }
        let teams = i["teams"].as_array()?;
        let winner = teams.iter().find(|t| t["win"].as_bool() == Some(true))?["teamId"].as_i64()?;
        let bans = teams.iter().flat_map(|t| t["bans"].as_array().cloned().unwrap_or_default())
            .filter_map(|b| b["championId"].as_i64().and_then(|k| reg.by_key(k)).map(String::from)).collect();
        Some(Match { id: v["metadata"]["matchId"].as_str()?.into(), queue: i["queueId"].as_i64().unwrap_or(0),
            patch: i["gameVersion"].as_str().unwrap_or("").split('.').take(2).collect::<Vec<_>>().join("."),
            start: i["gameStartTimestamp"].as_i64().or(i["gameCreation"].as_i64()).unwrap_or(0), dur: dur as u32,
            winner: (winner == 200) as usize, parts, bans, lane: None })
    }
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
pub struct Wl { pub w: f32, pub n: f32 }
impl Wl { pub fn add(&mut self, win: bool, weight: f32) { self.n += weight; if win { self.w += weight; } } }

/// Counts for one patch. Keys look like "Ahri:2", "Vi:1|Ahri:2" (allies) and "Ahri:2>Zed:2" (against).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Meta {
    pub games: u32,
    pub champ: HashMap<String, Wl>,
    pub with: HashMap<String, Wl>,
    pub vs: HashMap<String, Wl>,
    pub bans: HashMap<String, f32>,
}
impl Meta {
    pub fn add(&mut self, m: &Match) {
        self.games += 1;
        let key = |p: &Part| format!("{}:{}", p.champ, p.role);
        for p in &m.parts {
            let win = p.team == m.winner;
            self.champ.entry(key(p)).or_default().add(win, 1.0);
            for q in &m.parts {
                if q.team == p.team && p.role < q.role {
                    self.with.entry(format!("{}|{}", key(p), key(q))).or_default().add(win, 1.0);
                } else if q.team != p.team && (p.role == q.role || (p.role >= 3 && q.role >= 3)) {
                    self.vs.entry(format!("{}>{}", key(p), key(q))).or_default().add(win, 1.0);
                }
            }
        }
        for b in m.bans.iter().collect::<HashSet<_>>() { *self.bans.entry(b.clone()).or_default() += 1.0; }
    }
    pub fn merge(&mut self, o: &Meta, weight: f32) {
        self.games += (o.games as f32 * weight) as u32;
        for (a, b) in [(&mut self.champ, &o.champ), (&mut self.with, &o.with), (&mut self.vs, &o.vs)] {
            for (k, v) in b { let e = a.entry(k.clone()).or_default(); e.w += v.w * weight; e.n += v.n * weight; }
        }
        for (k, v) in &o.bans { *self.bans.entry(k.clone()).or_default() += v * weight; }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Account {
    pub name: String, pub tag: String, pub puuid: String, pub rank: String,
    /// champion id to mastery points
    pub mastery: HashMap<String, u32>,
    pub synced: i64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Data {
    pub accounts: Vec<Account>,
    pub enemies: Vec<Account>,
    pub matches: HashMap<String, Match>,
    /// patch to counts
    pub meta: HashMap<String, Meta>,
    pub meta_seen: HashSet<String>,
    pub opgg: Option<Import>,
    pub pro: Vec<ProGame>, pub pro_at: i64,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Import { pub meta: Meta, pub at: i64 }
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ProGame { pub date: String, pub event: String, pub patch: String, pub teams: [String; 2], pub winner: usize, /** top to support */ pub picks: [Vec<String>; 2], pub bans: Vec<String> }

/// Everything a teammate needs, and no API keys.
#[derive(Serialize, Deserialize)]
pub struct TeamFile { pub fivestack_team: u32, pub platform: String, pub roster: Vec<RosterSlot>, pub data: Data }
impl Data {
    pub fn account(&self, name: &str, tag: &str) -> Option<&Account> {
        self.accounts.iter().find(|a| a.name.eq_ignore_ascii_case(name) && a.tag.eq_ignore_ascii_case(tag))
    }
    /// Riot gives each API key its own version of a player's id. Keep one id per player across keys.
    pub fn rename_player(&mut self, old: &str, new: &str) {
        if old == new || old.is_empty() { return; }
        for p in self.matches.values_mut().flat_map(|m| m.parts.iter_mut()) { if p.puuid == old { p.puuid = new.into(); } }
    }
    /// Combine with a teammate's data. Games are joined, and the fresher copy of everything else wins.
    pub fn merge(&mut self, mut o: Data) {
        for a in std::mem::take(&mut o.accounts) {
            match self.accounts.iter().position(|x| x.name.eq_ignore_ascii_case(&a.name) && x.tag.eq_ignore_ascii_case(&a.tag)) {
                Some(i) => { let keep = self.accounts[i].puuid.clone(); o.rename_player(&a.puuid, &keep); if a.synced > self.accounts[i].synced { self.accounts[i] = Account { puuid: keep, ..a }; } }
                None => self.accounts.push(a),
            }
        }
        for (k, m) in o.matches { match self.matches.get_mut(&k) {
            Some(x) => { if x.lane.is_none() { x.lane = m.lane; } for (p, q) in x.parts.iter_mut().zip(m.parts) { if self.accounts.iter().any(|a| a.puuid == q.puuid) { p.puuid = q.puuid; } } }
            None => { self.matches.insert(k, m); } } }
        for (k, m) in o.meta { if self.meta.get(&k).is_none_or(|x| x.games < m.games) { self.meta.insert(k, m); } }
        self.meta_seen.extend(o.meta_seen); self.trim_meta();
        if o.opgg.as_ref().map_or(0, |x| x.at) > self.opgg.as_ref().map_or(0, |x| x.at) { self.opgg = o.opgg; }
        if o.pro_at > self.pro_at { self.pro = o.pro; self.pro_at = o.pro_at; }
        if self.enemies.is_empty() { self.enemies = o.enemies; }
    }
    /// Newest patches first.
    pub fn patches(&self) -> Vec<String> {
        let mut p: Vec<String> = self.meta.keys().cloned().collect();
        p.sort_by_key(|s| std::cmp::Reverse(patch_num(s)));
        p
    }
    pub fn trim_meta(&mut self) { for p in self.patches().into_iter().skip(3) { self.meta.remove(&p); } }
}
pub fn patch_num(s: &str) -> (u32, u32) {
    let mut i = s.split('.').map(|x| x.parse().unwrap_or(0));
    (i.next().unwrap_or(0), i.next().unwrap_or(0))
}

pub fn home() -> PathBuf {
    if let Some(h) = std::env::var_os("FIVESTACK_HOME") { return h.into(); }
    let h = PathBuf::from(std::env::var_os("USERPROFILE").or(std::env::var_os("HOME")).unwrap_or(".".into()));
    if cfg!(windows) { std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or(h).join("Fivestack") }
    else if cfg!(target_os = "macos") { h.join("Library/Application Support/Fivestack") }
    else { h.join(".local/share/fivestack") }
}
/// A missing file means "start fresh". A broken one is an error, so we never overwrite it silently.
pub fn load<T: DeserializeOwned + Default>(p: &Path) -> Result<T> {
    match std::fs::read(p) {
        Ok(b) => serde_json::from_slice(&b).with_context(|| format!("{} is damaged. Move it away to start fresh.", p.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(T::default()),
        Err(e) => Err(e.into()),
    }
}
pub fn save<T: Serialize>(p: &Path, v: &T) -> Result<()> {
    if let Some(d) = p.parent() { std::fs::create_dir_all(d)?; }
    let tmp = p.with_extension("tmp");
    std::fs::write(&tmp, serde_json::to_vec(v)?)?;
    #[cfg(unix)] { use std::os::unix::fs::PermissionsExt; std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?; }
    std::fs::rename(&tmp, p)?;
    Ok(())
}
pub fn now_ms() -> i64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as i64 }
