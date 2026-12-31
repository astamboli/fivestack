//! The draft brain. Every score is in "points", roughly percentage points of win chance, and is
//! built from parts we can show the player. It is a guide for discussion, not a prediction.
use crate::{champs::*, data::*};
use serde::{Deserialize, Serialize};
use std::{cmp::Ordering, collections::{HashMap, HashSet}};

#[derive(Clone, Debug, Default, Serialize)]
pub struct Pool { pub champ: String, pub role: usize, pub games: u32, pub wins: u32, pub wr: f32, pub kda: f32, pub cs_min: f32, pub comfort: f32, pub mastery: u32, /** average gold and CS lead at 15 */ pub gold15: f32, pub cs15: f32, pub lanes: u32, pub says: String }

#[derive(Clone, Debug, Default, Serialize)]
pub struct Profile {
    pub name: String, pub tag: String, pub puuid: String, pub role: usize, pub rank: String,
    pub games: u32, pub wins: u32, pub kda: f32, pub cs_min: f32, pub vision_min: f32, pub deaths: f32,
    pub pool: Vec<Pool>,
    #[serde(skip)] pub mastery: HashMap<String, u32>,
    #[serde(skip)] pub prefs: HashMap<String, String>,
    pub gold15: f32, pub lanes: u32,
    /// (enemy champion, role) to record when facing it in lane
    #[serde(skip)] pub versus: HashMap<String, Wl>,
}

/// Immutable snapshot the whole app reads from. Rebuilt when data changes.
pub struct Brain {
    pub reg: Registry, pub meta: Meta, pub patch: String, pub meta_weight: f32,
    pub us: [Option<Profile>; 5], pub them: [Option<Profile>; 5],
    pub together: Wl,
    /// Share of recent pro games where a champion was picked or banned.
    pub pro: HashMap<String, f32>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Draft {
    /// 0 = we are blue
    pub side: usize,
    /// By role.
    pub ours: [Option<String>; 5],
    /// Hovered but not locked, by role.
    pub hover: [Option<String>; 5],
    pub theirs: Vec<EnemyPick>,
    pub our_bans: Vec<String>, pub their_bans: Vec<String>,
    /// Champions already used in a Fearless series.
    pub fearless: Vec<String>,
    /// "ban", "pick" or "" when it isn't our turn.
    pub turn: String,
    /// Roles whose turn it is.
    pub on_clock: Vec<usize>,
    pub phase: String,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct EnemyPick { pub champ: String, pub role: Option<usize> }

#[derive(Clone, Debug, Default, Serialize)]
pub struct Parts { pub comfort: f32, pub meta: f32, pub synergy: f32, pub counter: f32, pub comp: f32 }
#[derive(Clone, Debug, Default, Serialize)]
pub struct Sug { pub champ: String, pub role: usize, pub player: String, pub total: f32, pub parts: Parts, pub reasons: Vec<String>, pub warnings: Vec<String>, pub games: u32, pub wr: f32 }
#[derive(Clone, Debug, Default, Serialize)]
pub struct BanSug { pub champ: String, pub total: f32, pub reasons: Vec<String> }
#[derive(Clone, Debug, Default, Serialize)]
pub struct CompRead { pub score: f32, pub style: String, pub plan: String, pub gaps: Vec<String>, pub good: Vec<String>, pub physical: u32, pub magic: u32, pub dims: Vec<(String, f32)> }
#[derive(Clone, Debug, Default, Serialize)]
pub struct Eval {
    pub picks: Vec<Vec<Sug>>, pub bans: Vec<BanSug>, pub ours: CompRead, pub theirs: CompRead,
    pub enemy_roles: Vec<usize>, pub edge: f32, pub edge_parts: Vec<(String, f32)>, pub matchup: Vec<String>, pub meta_games: u32,
}
#[derive(Clone, Debug, Default, Serialize)]
pub struct Comp { pub champs: Vec<String>, pub score: f32, pub read: CompRead, pub synergies: Vec<String>, pub backups: Vec<Vec<String>>, pub parts: Vec<(String, f32)>, pub played: Vec<u32> }

pub fn table_prior(reg: &Registry, c: &str, r: usize) -> f32 {
    match reg.get(c).and_then(|c| c.roles.iter().position(|&x| x == r)) { Some(0) => 1.0, Some(1) => 0.45, Some(2) => 0.2, Some(_) => 0.1, None => 0.01 }
}

/// Best one-to-one assignment of champions to roles. `fixed` pins known roles.
pub fn assign_roles(cs: &[String], fixed: &[Option<usize>], prior: &dyn Fn(&str, usize) -> f32) -> Vec<usize> {
    fn go(i: usize, cs: &[String], fixed: &[Option<usize>], w: &Vec<[f32; 5]>, used: &mut [bool; 5], cur: &mut Vec<usize>, s: f32, best: &mut (f32, Vec<usize>)) {
        if i == cs.len() { if s > best.0 { *best = (s, cur.clone()); } return; }
        for r in 0..5 {
            if used[r] || fixed.get(i).copied().flatten().is_some_and(|f| f != r) { continue; }
            used[r] = true; cur.push(r);
            go(i + 1, cs, fixed, w, used, cur, s + w[i][r], best);
            cur.pop(); used[r] = false;
        }
    }
    let cs = &cs[..cs.len().min(5)];
    let w: Vec<[f32; 5]> = cs.iter().map(|c| std::array::from_fn(|r| prior(c, r).max(0.001).ln())).collect();
    let mut best = (f32::MIN, vec![]);
    go(0, cs, fixed, &w, &mut [false; 5], &mut vec![], 0.0, &mut best);
    if best.1.is_empty() && !cs.is_empty() { go(0, cs, &[], &w, &mut [false; 5], &mut vec![], 0.0, &mut best); } // two picks pinned to one role
    best.1
}

const DUOS: &[(&str, &str, &str)] = &[
    ("Xayah", "Rakan", "Xayah and Rakan share recalls and layered crowd control"),
    ("Lucian", "Nami", "Nami's E procs Lucian's double shots"),
    ("Yasuo", "Malphite", "Malphite R sets up Yasuo R"), ("Yasuo", "Diana", "Diana R groups targets for Yasuo R"),
    ("Yasuo", "Gragas", "Gragas gives Yasuo easy knock-ups"),
    ("Orianna", "JarvanIV", "Jarvan carries the ball in"), ("Orianna", "Nocturne", "Nocturne carries the ball in"),
    ("Orianna", "Malphite", "Malphite carries the ball in"), ("Orianna", "Vi", "Vi carries the ball in"),
    ("MissFortune", "Amumu", "Amumu R holds them in Bullet Time"), ("MissFortune", "Leona", "Leona R sets up Bullet Time"),
    ("MissFortune", "JarvanIV", "Cataclysm traps them in Bullet Time"),
    ("Samira", "Nautilus", "Nautilus gives Samira constant knock-ups"), ("Samira", "Rell", "Rell groups targets for Samira"),
    ("KogMaw", "Lulu", "Lulu keeps Kog'Maw alive to melt"), ("Twitch", "Lulu", "Lulu makes Twitch's ult window safe"),
    ("Jinx", "Lulu", "Lulu protects a scaling Jinx"), ("Zeri", "Lulu", "Lulu speeds up and protects Zeri"),
    ("Twitch", "Yuumi", "Yuumi rides a stealthed Twitch"), ("Zeri", "Yuumi", "Yuumi keeps up with Zeri"),
    ("Caitlyn", "Morgana", "Morgana binds chain into traps"), ("Caitlyn", "Lux", "Long range and roots into traps"),
    ("Jhin", "Zyra", "Roots on roots, easy follow-up"), ("Aphelios", "Thresh", "Thresh covers Aphelios' lack of mobility"),
    ("Jinx", "Thresh", "Hooks and a lantern for an immobile carry"),
    ("Kaisa", "Nautilus", "Nautilus crowd control stacks Kai'Sa's passive"), ("Kaisa", "Leona", "Leona crowd control stacks Kai'Sa's passive"),
    ("Draven", "Nautilus", "Strong all-in lane"), ("Draven", "Leona", "Strong all-in lane"), ("Tristana", "Leona", "Strong level 2 and 3 all-in"),
    ("Galio", "Camille", "Galio R follows Camille in"), ("Galio", "JarvanIV", "Galio R on top of Cataclysm"), ("Galio", "Nocturne", "Two long-range engages at once"),
    ("Shen", "Nocturne", "Shen R follows Nocturne in"), ("Taric", "MasterYi", "Taric makes Yi's dive safe"),
    ("Kindred", "Kayle", "Two invulnerability ultimates"), ("Rengar", "Ivern", "Ivern brushes give Rengar leaps"),
    ("Ashe", "Seraphine", "Slows turn into chain roots"), ("Kennen", "Rumble", "Huge overlapping area damage"),
    ("Sivir", "Karma", "Team-wide speed for engages"), ("Hecarim", "Karma", "Speed makes Hecarim hit harder"),
    ("Kalista", "Taric", "Fate's Call into a double stun"), ("Ezreal", "Karma", "Safe, constant lane poke"), ("Varus", "Karma", "Heavy lane poke"),
];

fn clamp(x: f32, m: f32) -> f32 { x.clamp(-m, m) }
fn desc(a: f32, b: f32) -> Ordering { b.partial_cmp(&a).unwrap_or(Ordering::Equal) }

impl Brain {
    pub fn build(reg: &Registry, cfg: &Config, data: &Data) -> Brain {
        let mut meta = Meta::default();
        let patches = data.patches();
        for (i, p) in patches.iter().enumerate() { meta.merge(&data.meta[p], [1.0, 0.5, 0.25][i.min(2)]); }
        if let Some(o) = &data.opgg { meta.merge(&o.meta, 1.0); }
        let mut pro: HashMap<String, f32> = HashMap::new();
        for g in &data.pro { for c in g.picks.iter().flatten().chain(&g.bans).collect::<HashSet<_>>() { *pro.entry(c.clone()).or_default() += 1.0 / data.pro.len() as f32; } }
        let mut us: [Option<Profile>; 5] = Default::default();
        for s in cfg.roster.iter().filter(|s| s.active && s.role < 5) {
            if us[s.role].is_some() { continue; }
            let acc = data.account(&s.name, &s.tag).cloned().unwrap_or(Account { name: s.name.clone(), tag: s.tag.clone(), ..Default::default() });
            us[s.role] = Some(profile(&acc, s.role, data, &s.prefs));
        }
        let mut them: [Option<Profile>; 5] = Default::default();
        if !data.enemies.is_empty() {
            // Give each scouted enemy the role they play most, without doubling up.
            let ids: Vec<String> = data.enemies.iter().take(5).map(|a| a.puuid.clone()).collect();
            let r = assign_roles(&ids, &[], &|id, r| 0.02 + data.matches.values().filter(|m| m.parts.iter().any(|p| p.puuid == id && p.role == r)).count() as f32);
            for (a, &r) in data.enemies.iter().zip(&r) { them[r] = Some(profile(a, r, data, &HashMap::new())); }
        }
        let ids: HashSet<&str> = us.iter().flatten().map(|p| p.puuid.as_str()).filter(|p| !p.is_empty()).collect();
        let mut together = Wl::default();
        if ids.len() == 5 {
            for m in data.matches.values() {
                for t in 0..2 { if m.parts.iter().filter(|p| p.team == t && ids.contains(p.puuid.as_str())).count() == 5 { together.add(m.winner == t, 1.0); } }
            }
        }
        Brain { reg: reg.clone(), meta, patch: patches.first().cloned().unwrap_or_default(), meta_weight: cfg.meta_weight.clamp(0.0, 1.0), us, them, together, pro }
    }

    // ---- statistics ----
    pub fn role_prior(&self, c: &str, r: usize) -> f32 {
        let n = |r: usize| self.meta.champ.get(&format!("{c}:{r}")).map_or(0.0, |w| w.n);
        let total: f32 = (0..5).map(n).sum();
        let base = table_prior(&self.reg, c, r);
        (n(r) + 10.0 * base) / (total + 10.0)
    }
    /// How strong a champion is in the meta sample, in points, pulled towards 0 when the sample is small.
    pub fn meta_pts(&self, c: &str, r: usize) -> f32 {
        self.meta.champ.get(&format!("{c}:{r}")).map_or(0.0, |w| clamp((w.w - 0.5 * w.n) / (w.n + 100.0) * 100.0, 6.0))
    }
    fn pair(&self, map: &HashMap<String, Wl>, key: String, expect: f32, k: f32) -> f32 {
        map.get(&key).map_or(0.0, |w| clamp((w.w - w.n * (0.5 + expect / 100.0)) / (w.n + k) * 100.0, 4.0))
    }
    fn with_pts(&self, a: (&str, usize), b: (&str, usize)) -> f32 {
        let (a, b) = if a.1 < b.1 { (a, b) } else { (b, a) };
        self.pair(&self.meta.with, format!("{}:{}|{}:{}", a.0, a.1, b.0, b.1), self.meta_pts(a.0, a.1) + self.meta_pts(b.0, b.1), 150.0)
    }
    pub fn vs_pts(&self, a: (&str, usize), b: (&str, usize)) -> f32 {
        self.pair(&self.meta.vs, format!("{}:{}>{}:{}", a.0, a.1, b.0, b.1), self.meta_pts(a.0, a.1) - self.meta_pts(b.0, b.1), 80.0)
    }
    fn t(&self, c: &str) -> Traits { self.reg.get(c).map(|c| c.t).unwrap_or_default() }

    pub fn comfort(&self, p: Option<&Profile>, c: &str, r: usize) -> f32 {
        let Some(p) = p else { return 0.0 };
        if p.games == 0 && p.mastery.is_empty() && p.prefs.is_empty() { return 0.0; }
        if let Some(x) = p.pool.iter().find(|x| x.champ == c && x.role == r) { return x.comfort; }
        // Knows the champion from another role: most of the comfort carries over.
        if let Some(x) = p.pool.iter().filter(|x| x.champ == c).max_by(|a, b| desc(b.comfort, a.comfort)) { return x.comfort.min(2.0) - 2.0; }
        said(unplayed(p.mastery.get(c).copied().unwrap_or(0)), 0.0, p.prefs.get(c))
    }
    /// The player marked this champion "won't play".
    pub fn refuses(&self, r: usize, c: &str) -> bool { self.us[r].as_ref().is_some_and(|p| p.prefs.get(c).is_some_and(|s| s == "never")) }

    fn synergy(&self, a: (&str, usize), b: (&str, usize)) -> (f32, Option<String>) {
        let mut s = self.with_pts(a, b);
        let mut why = if s >= 1.0 { Some(format!("Wins more than expected with {} in the meta sample", self.reg.name(b.0))) } else { None };
        if let Some(d) = DUOS.iter().find(|d| (d.0 == a.0 && d.1 == b.0) || (d.0 == b.0 && d.1 == a.0)) { s += 1.5; why = Some(d.2.into()); return (s.min(4.0), why); }
        let (x, y) = (self.t(a.0), self.t(b.0));
        for (p, q, first) in [(x, y, true), (y, x, false)] {
            let (pn, qn) = if first { (a.0, b.0) } else { (b.0, a.0) };
            let other = self.reg.name(b.0);
            if pn == "Yasuo" { if q.airborne >= 2.0 { s += 1.0; why.get_or_insert(format!("{} knock-ups let Yasuo ult", self.reg.name(qn))); } }
            if p.dps >= 3.0 && p.mobility <= 1.0 && q.peel >= 3.0 { s += 0.8; why.get_or_insert(if first { format!("{other} can keep this carry safe") } else { format!("Protects {other}") }); }
            if p.engage >= 3.0 && q.burst >= 2.0 { s += 0.5; why.get_or_insert(if first { format!("Engage that sets up {other}") } else { format!("Follows up on {other}'s engage") }); }
            if p.engage >= 3.0 && q.engage >= 2.0 && first { s += 0.2; }
        }
        (s.min(4.0), why)
    }

    fn counter(&self, a: (&str, usize), b: (&str, usize)) -> (f32, Option<String>) {
        let mut s = self.vs_pts(a, b);
        let en = self.reg.name(b.0);
        let mut why = if s >= 1.0 { Some(format!("Good into {en} in the meta sample")) } else if s <= -1.0 { Some(format!("Struggles into {en} in the meta sample")) } else { None };
        let (x, y) = (self.t(a.0), self.t(b.0));
        let mut rule = |hit: bool, pts: f32, msg: String| if hit { s += pts; if why.is_none() { why = Some(msg); } };
        rule(x.dps >= 3.0 && y.front >= 3.0, 0.5, format!("Shreds {en}"));
        rule(x.burst >= 3.0 && x.mobility >= 2.0 && y.dps >= 2.0 && y.mobility <= 1.0, 0.7, format!("Can reach and burst {en}"));
        rule(y.burst >= 3.0 && y.mobility >= 2.0 && x.dps >= 2.0 && x.mobility <= 1.0, -0.7, format!("Immobile target for {en}"));
        rule(x.peel >= 3.0 && y.engage >= 3.0, 0.5, format!("Peels {en}'s engage"));
        rule(y.peel >= 3.0 && x.engage >= 3.0, -0.4, format!("{en} can shut down the engage"));
        rule(a.1 == b.1 && x.early >= 3.0 && y.scale >= 3.0, 0.4, format!("Can punish {en} early"));
        rule(x.engage >= 3.0 && y.poke >= 3.0 && y.mobility <= 1.0, 0.5, format!("Closes the gap on {en}"));
        (clamp(s, 4.0), why)
    }

    // ---- team reading ----
    pub fn read(&self, cs: &[(String, usize)]) -> CompRead {
        let n = cs.len() as f32;
        if cs.is_empty() { return CompRead::default(); }
        let ts: Vec<Traits> = cs.iter().map(|c| self.t(&c.0)).collect();
        let sum = |f: fn(&Traits) -> f32| ts.iter().map(f).sum::<f32>();
        let max = |f: fn(&Traits) -> f32| ts.iter().map(f).fold(0.0, f32::max);
        // Supports and tanks deal less damage, so weight the split by who actually carries.
        let (mut ap, mut ad) = (0.0, 0.0);
        for (c, t) in cs.iter().zip(&ts) {
            let w = (0.4 + 0.2 * (t.dps + t.burst + t.poke)).min(1.4) * if c.1 == 4 { 0.6 } else { 1.0 };
            let m = self.reg.get(&c.0).map_or(0.5, |c| c.magic);
            ap += w * m; ad += w * (1.0 - m);
        }
        let magic = ap / (ap + ad).max(0.01);
        let (mut score, mut gaps, mut good) = (0.0, vec![], vec![]);
        let full = n >= 5.0;
        let w = n / 5.0; // half-finished drafts only get part of the penalty
        let mut bad = |hit: bool, pts: f32, m: &str| if hit { score -= pts * w; if n >= 3.0 { gaps.push(m.to_string()); } };
        bad(magic < 0.2, 3.0, "Almost all physical damage, so they can stack armor");
        bad(magic > 0.82, 2.5, "Almost all magic damage, so they can stack magic resist");
        bad(max(|t| t.engage) < 2.0, 2.0, "No reliable way to start a fight");
        bad(sum(|t| t.front) < 3.0, 2.5, "No real frontline");
        bad(max(|t| t.dps) < 2.0, 1.5, "Little sustained damage for tanks and objectives");
        bad(sum(|t| t.wave) < 4.0, 1.0, "Weak waveclear, so sieges will be hard to hold");
        let hyper = cs.iter().zip(&ts).find(|(_, t)| t.dps >= 3.0 && t.scale >= 3.0 && t.mobility <= 1.0);
        if let Some((c, _)) = hyper { bad(sum(|t| t.peel) < 3.0, 1.5, &format!("Not much protection for {}", self.reg.name(&c.0))); }
        bad(sum(|t| t.early) < 3.0 && sum(|t| t.scale) >= 8.0, 0.8, "Weak early game. Play safe until two or three items");
        let mut plus = |hit: bool, pts: f32, m: &str| if hit { score += pts; good.push(m.to_string()); };
        plus((0.3..=0.7).contains(&magic) && n >= 3.0, 1.0, "Mixed damage, hard to itemize against");
        plus(max(|t| t.engage) >= 3.0 && sum(|t| t.engage) >= 5.0, 1.0, "More than one way to start fights");
        plus(sum(|t| t.front) >= 5.0, 0.8, "Solid frontline");
        plus(max(|t| t.dps) >= 3.0, 0.8, "Strong sustained damage");
        plus(sum(|t| t.pick) >= 6.0, 0.6, "Good at catching people out");
        plus(hyper.is_some() && sum(|t| t.peel) >= 5.0, 0.8, "Carry is well protected");
        let c = cs.len().max(3) as f32 / 5.0;
        // "Dive" needs mobility behind the engage; "Teamfight" needs a front line and damage behind it.
        let st = [
            ("Teamfight", (sum(|t| t.front) * 1.0 + sum(|t| t.engage) * 0.6 + sum(|t| t.dps) * 0.7 + sum(|t| t.peel) * 0.3) / 14.5),
            ("Dive", (sum(|t| t.engage) * 0.9 + sum(|t| t.mobility) * 0.9 + sum(|t| t.burst) * 0.7) / 15.5),
            ("Poke", (sum(|t| t.poke) * 1.4 + sum(|t| t.wave) * 0.5) / 11.0),
            ("Pick", (sum(|t| t.pick) * 1.5 + sum(|t| t.burst) * 0.5) / 12.5),
            ("Split push", (sum(|t| t.split) * 1.6 + sum(|t| t.wave) * 0.4 + sum(|t| t.mobility) * 0.2) / 12.5),
            ("Protect the carry", if hyper.is_some() { (sum(|t| t.peel) * 1.4 + max(|t| t.dps) + max(|t| t.scale)) / 14.0 } else { 0.0 }),
        ];
        let style = st.iter().max_by(|a, b| desc(b.1, a.1)).unwrap().0;
        let scale = sum(|t| t.scale) - sum(|t| t.early);
        let when = if scale >= 4.0 { "You outscale most teams, so a slow game is fine." } else if scale <= -2.0 { "You are strongest early. Force fights and take the lead before 25 minutes." } else { "Look to fight around your second item spikes." };
        let plan = match style {
            "Teamfight" => "Group for dragons and Baron, get there first, and fight front to back.",
            "Dive" => "Set up flanks with vision, then go in together on their carries. Split engages lose this comp's fights.",
            "Poke" => "Arrive early at objectives and wear them down before committing. Don't take even all-ins.",
            "Pick" => "Control vision, catch someone alone, then take the objective. Avoid clean 5v5s.",
            "Split push" => "Keep one strong duelist in a side lane and play four-man elsewhere. Only fight when someone has to answer the split.",
            _ => "Play around your carry. Hold cooldowns to stop divers, and let them come to you.",
        };
        CompRead { score, style: if n < 3.0 { String::new() } else { style.into() }, plan: if full { format!("{plan} {when}") } else { String::new() }, gaps, good,
            physical: ((1.0 - magic) * 100.0).round() as u32, magic: (magic * 100.0).round() as u32,
            dims: vec![("Engage", sum(|t| t.engage) / 11.0), ("Peel", sum(|t| t.peel) / 9.0), ("Frontline", sum(|t| t.front) / 9.0), ("Poke", sum(|t| t.poke) / 9.0),
                ("Early", sum(|t| t.early) / 10.0), ("Scaling", sum(|t| t.scale) / 11.0), ("Pick", sum(|t| t.pick) / 10.0), ("Split", sum(|t| t.split) / 8.0)]
                .into_iter().map(|(k, v)| (k.to_string(), (v / c).min(1.0))).collect() }
    }
    fn style_vs(a: &str, b: &str) -> (f32, &'static str) {
        match (a, b) {
            ("Dive", "Poke") => (1.5, "Your dive gets on top of their poke"), ("Poke", "Dive") => (-1.5, "Their dive punishes your poke. Save disengage for it"),
            ("Poke", "Teamfight") => (0.8, "You can wear their front line down before fights"), ("Teamfight", "Poke") => (-0.8, "Don't stand and get poked. Force the fight or back off"),
            ("Protect the carry", "Dive") => (0.6, "You have the peel to stop their dive"), ("Dive", "Protect the carry") => (-0.6, "They have peel for their carry. Bait it out before going in"),
            ("Pick", "Split push") => (0.8, "You can catch their split pusher"), ("Split push", "Pick") => (-0.8, "Splitting alone into their pick tools is risky"),
            ("Split push", "Teamfight") => (0.6, "Side lane pressure stops them grouping"), ("Teamfight", "Split push") => (-0.3, "Force 5v5s before their side laner gets strong"),
            ("Teamfight", "Pick") => (0.5, "Stay grouped and their picks dry up"), ("Pick", "Teamfight") => (-0.5, "Don't take a straight 5v5. Catch someone first"),
            _ => (0.0, ""),
        }
    }

    // ---- live draft ----
    pub fn enemy_roles(&self, d: &Draft) -> Vec<usize> {
        let cs: Vec<String> = d.theirs.iter().map(|e| e.champ.clone()).collect();
        let fx: Vec<Option<usize>> = d.theirs.iter().map(|e| e.role).collect();
        assign_roles(&cs, &fx, &|c, r| self.role_prior(c, r))
    }
    fn weights(&self) -> (f32, f32) { (2.0 * (1.0 - self.meta_weight), 2.0 * self.meta_weight) }

    pub fn eval(&self, d: &Draft) -> Eval {
        let er = self.enemy_roles(d);
        let theirs: Vec<(String, usize)> = d.theirs.iter().zip(&er).map(|(e, &r)| (e.champ.clone(), r)).collect();
        let ours: Vec<(String, usize)> = d.ours.iter().enumerate().filter_map(|(r, c)| c.clone().map(|c| (c, r))).collect();
        let gone: HashSet<&str> = ours.iter().chain(&theirs).map(|c| c.0.as_str())
            .chain(d.our_bans.iter().chain(&d.their_bans).chain(&d.fearless).map(|s| s.as_str())).collect();
        let base = self.read(&ours);
        let mut picks = vec![vec![]; 5];
        for r in 0..5 {
            if d.ours[r].is_some() { continue; }
            let mut v: Vec<Sug> = self.reg.champs.keys().filter(|c| !gone.contains(c.as_str())).filter_map(|c| self.suggest(c, r, &ours, &theirs, base.score)).collect();
            v.sort_by(|a, b| desc(a.total, b.total).then_with(|| a.champ.cmp(&b.champ)));
            v.truncate(8);
            picks[r] = v;
        }
        let (or, tr) = (base, self.read(&theirs));
        let (wc, wm) = self.weights();
        let mut parts = [0.0f32; 5];
        for (c, r) in &ours { parts[0] += wc * self.comfort(self.us[*r].as_ref(), c, *r); parts[1] += wm * self.meta_pts(c, *r); }
        for (c, r) in &theirs { if self.them[*r].is_some() { parts[0] -= wc * self.comfort(self.them[*r].as_ref(), c, *r); } parts[1] -= wm * self.meta_pts(c, *r); }
        for (team, sg) in [(&ours, 1.0), (&theirs, -1.0)] {
            for i in 0..team.len() { for j in i + 1..team.len() { parts[2] += sg * 0.5 * self.synergy((&team[i].0, team[i].1), (&team[j].0, team[j].1)).0; } }
        }
        let mut matchup = vec![];
        for (a, r) in &ours { for (b, q) in &theirs {
            let (s, why) = self.counter((a, *r), (b, *q));
            parts[3] += s * if r == q { 1.0 } else { 0.35 };
            if r == q && s.abs() >= 0.8 { matchup.push((s.abs(), format!("{} {}: {} vs {}. {}", ROLES[*r], if s > 0.0 { "favored" } else { "is hard" }, self.reg.name(a), self.reg.name(b), why.unwrap_or_default()))); }
        } }
        matchup.sort_by(|a, b| desc(a.0, b.0));
        parts[4] = or.score - tr.score;
        let mut matchup: Vec<String> = matchup.into_iter().map(|m| m.1).collect();
        if !or.style.is_empty() && !tr.style.is_empty() {
            let (s, m) = Self::style_vs(&or.style, &tr.style);
            parts[4] += s; if !m.is_empty() { matchup.insert(0, m.into()); }
        }
        Eval { bans: self.bans(d, &ours, &theirs, &gone), picks, ours: or, theirs: tr, enemy_roles: er, edge: parts.iter().sum(),
            edge_parts: ["Comfort", "Meta", "Synergy", "Matchups", "Team shape"].iter().map(|s| s.to_string()).zip(parts).collect(), matchup, meta_games: self.meta.games }
    }

    fn suggest(&self, c: &str, r: usize, ours: &[(String, usize)], theirs: &[(String, usize)], base: f32) -> Option<Sug> {
        if self.refuses(r, c) { return None; }
        let me = self.us[r].as_ref();
        let pool = me.and_then(|p| p.pool.iter().find(|x| x.champ == c && x.role == r));
        // Ignore champions nobody plays in this role, unless our player does.
        if self.role_prior(c, r) < 0.08 && pool.is_none_or(|p| p.games < 3 && p.says.is_empty()) { return None; }
        let (wc, wm) = self.weights();
        let (mut reasons, mut warnings) = (vec![], vec![]);
        let mut p = Parts { comfort: wc * self.comfort(me, c, r), meta: wm * self.meta_pts(c, r), ..Default::default() };
        if let Some(x) = pool.filter(|x| x.games > 0) {
            if x.games >= 3 { reasons.push(format!("{} games, {:.0}% wins, {:.1} KDA", x.games, x.wr * 100.0, x.kda)); }
            if x.lanes >= 4 && x.gold15 >= 250.0 { reasons.push(format!("Usually ahead in lane ({:+.0} gold at 15)", x.gold15)); }
            if x.lanes >= 4 && x.gold15 <= -350.0 { warnings.push(format!("Usually behind in lane ({:+.0} gold at 15)", x.gold15)); }
            if x.games < 3 { warnings.push(format!("Only {} recent game{}", x.games, if x.games == 1 { "" } else { "s" })); }
        } else if me.is_some_and(|p| p.games > 0) {
            let m = me.unwrap().mastery.get(c).copied().unwrap_or(0);
            warnings.push(if m >= 30_000 { format!("No recent games, but {}k mastery", m / 1000) } else { "Hasn't played this recently".into() });
        }
        match me.and_then(|m| m.prefs.get(c)).map(|s| s.as_str()) { Some("great") => reasons.push(format!("{} rates this as one of their best", me.unwrap().name)), Some("learning") => warnings.push(format!("{} is still learning this", me.unwrap().name)), _ => {} }
        if let Some(w) = self.meta.champ.get(&format!("{c}:{r}")).filter(|w| w.n >= 30.0) {
            let wr = w.w / w.n * 100.0;
            if self.meta_pts(c, r) >= 1.0 { reasons.push(format!("Strong right now ({wr:.0}% over {:.0} games)", w.n)); }
            if self.meta_pts(c, r) <= -1.0 { warnings.push(format!("Weak right now ({wr:.0}% over {:.0} games)", w.n)); }
        }
        if let Some(p) = self.pro.get(c).filter(|p| **p >= 0.35) { reasons.push(format!("Picked or banned in {:.0}% of recent pro games", p * 100.0)); }
        let mut s: Vec<_> = ours.iter().map(|(b, q)| self.synergy((c, r), (b, *q))).collect();
        p.synergy = clamp(s.iter().map(|x| x.0).sum::<f32>() * 0.7, 5.0);
        s.sort_by(|a, b| desc(a.0, b.0));
        reasons.extend(s.into_iter().filter(|x| x.0 >= 0.5).filter_map(|x| x.1).take(2));
        for (b, q) in theirs {
            let (v, why) = self.counter((c, r), (b, *q));
            p.counter += v * if *q == r { 1.0 } else { 0.35 };
            if let Some(w) = why { if v >= 0.5 && reasons.len() < 5 { reasons.push(w) } else if v <= -0.5 { warnings.push(w) } }
        }
        if let Some(e) = theirs.iter().find(|e| e.1 == r) {
            if let Some(w) = me.and_then(|m| m.versus.get(&e.0)).filter(|w| w.n >= 4.0) {
                let l = w.w / w.n; if l <= 0.35 { warnings.push(format!("{} is {:.0}-{:.0} into {}", me.unwrap().name, w.w, w.n - w.w, self.reg.name(&e.0))); }
            }
        } else { // Their laner is unknown, so picks with awful matchups are risky.
            let key = format!("{c}:{r}>");
            let mut worst: Vec<f32> = self.meta.vs.iter().filter(|(k, w)| w.n >= 15.0 && k.starts_with(&key) && k.ends_with(&format!(":{r}")))
                .map(|(k, _)| self.vs_pts((c, r), (k[key.len()..].split(':').next().unwrap(), r))).collect();
            worst.sort_by(|a, b| desc(*b, *a));
            let w: f32 = worst.iter().take(3).sum::<f32>() / 3.0;
            p.counter += w * 0.3;
            if w <= -2.0 { warnings.push("Risky blind pick, has hard counters open".into()); }
        }
        let mut next = ours.to_vec(); next.push((c.into(), r));
        let nr = self.read(&next);
        p.comp = clamp(nr.score - base, 4.0) * if ours.is_empty() { 0.3 } else { 1.0 };
        if ours.len() >= 2 {
            let t = self.t(c); let old: Vec<Traits> = ours.iter().map(|o| self.t(&o.0)).collect();
            if t.engage >= 2.0 && old.iter().all(|o| o.engage < 2.0) { reasons.push("Gives you engage you don't have yet".into()); }
            if t.front >= 2.0 && old.iter().map(|o| o.front).sum::<f32>() < 3.0 { reasons.push("Adds the frontline you're missing".into()); }
            let before = self.read(ours).magic;
            if before < 25 && nr.magic >= before + 10 { reasons.push("Adds magic damage".into()); }
            if before > 75 && nr.magic + 10 <= before { reasons.push("Adds physical damage".into()); }
        }
        if ours.len() + 1 >= 4 { for g in &nr.gaps { if !self.read(ours).gaps.contains(g) { warnings.push(g.clone()); } } }
        reasons.truncate(6);
        warnings.truncate(3);
        let total = p.comfort + p.meta + p.synergy + p.counter + p.comp;
        Some(Sug { champ: c.into(), role: r, player: me.map(|m| m.name.clone()).unwrap_or_default(), total, parts: p, reasons, warnings, games: pool.map_or(0, |x| x.games), wr: pool.map_or(0.0, |x| x.wr) })
    }

    fn bans(&self, d: &Draft, ours: &[(String, usize)], theirs: &[(String, usize)], gone: &HashSet<&str>) -> Vec<BanSug> {
        let open: Vec<usize> = (0..5).filter(|r| !theirs.iter().any(|t| t.1 == *r)).collect();
        // Before we lock anything, protect each player's most comfortable picks.
        let mut protect: Vec<(String, usize, f32)> = ours.iter().map(|(c, r)| (c.clone(), *r, 1.0)).collect();
        for r in 0..5 {
            if d.ours[r].is_some() { continue; }
            if let Some(h) = &d.hover[r] { protect.push((h.clone(), r, 0.8)); }
            else if let Some(p) = &self.us[r] { for x in p.pool.iter().filter(|x| x.role == r && !gone.contains(x.champ.as_str()) && !self.refuses(r, &x.champ)).take(2) { protect.push((x.champ.clone(), r, 0.4)); } }
        }
        let mut out: Vec<BanSug> = vec![];
        for c in self.reg.champs.keys().filter(|c| !gone.contains(c.as_str())) {
            if d.hover.iter().flatten().any(|h| h == c) { continue; }
            let mut best: Option<BanSug> = None;
            for &r in &open {
                if self.role_prior(c, r) < 0.15 && !self.them[r].as_ref().is_some_and(|p| p.pool.iter().any(|x| &x.champ == c && x.games >= 3)) { continue; }
                let mut why = vec![];
                let mut s = self.meta_pts(c, r) * 0.8;
                if s >= 1.0 { why.push((s, format!("Strong {} right now", ROLES[r].to_lowercase()))); }
                let br = self.meta.bans.get(c).copied().unwrap_or(0.0) / self.meta.games.max(1) as f32;
                if self.meta.games >= 100 { s += br * 2.0; if br >= 0.25 { why.push((br * 2.0, format!("Banned in {:.0}% of sampled games", br * 100.0))); } }
                if let Some(p) = &self.them[r] {
                    if let Some(x) = p.pool.iter().find(|x| &x.champ == c && x.role == r && x.games >= 3) {
                        let share = x.games as f32 / p.games.max(1) as f32;
                        let v = x.comfort.max(0.0) * 1.2 + share * 5.0; s += v;
                        why.push((v, format!("{} plays it: {} of {} games, {:.0}% wins", p.name, x.games, p.games, x.wr * 100.0)));
                    } else { s -= 1.0; }
                }
                if let Some(me) = &self.us[r] { if let Some(w) = me.versus.get(c).filter(|w| w.n >= 4.0) {
                    let v = clamp((w.n * 0.5 - w.w) / (w.n + 14.0) * 16.0, 4.0); s += v;
                    if v >= 1.0 { why.push((v, format!("{} is {:.0}-{:.0} against it", me.name, w.w, w.n - w.w))); }
                } }
                for (o, q, w) in &protect {
                    let (v, m) = self.counter((o, *q), (c, r));
                    let v = -v * w * if *q == r { 1.0 } else { 0.35 }; s += v;
                    if v >= 0.7 { if m.is_some() { why.push((v, format!("Hard for {}", self.reg.name(o)))); } }
                }
                // Don't ban what our own open players are good at.
                let own = (0..5).filter(|q| d.ours[*q].is_none()).filter_map(|q| self.us[q].as_ref()).flat_map(|p| p.pool.iter()).filter(|x| &x.champ == c).map(|x| x.comfort).fold(0.0, f32::max);
                s -= own * 0.8;
                why.sort_by(|a, b| desc(a.0, b.0));
                if best.as_ref().is_none_or(|b| s > b.total) { best = Some(BanSug { champ: c.clone(), total: s, reasons: why.into_iter().map(|w| w.1).take(3).collect() }); }
            }
            if let Some(b) = best.filter(|b| !b.reasons.is_empty()) { out.push(b); }
        }
        out.sort_by(|a, b| desc(a.total, b.total).then_with(|| a.champ.cmp(&b.champ)));
        out.truncate(8);
        out
    }

    // ---- best comps ----
    /// Beam search over what each player actually plays. `style` optionally limits the result to one archetype.
    pub fn best_comps(&self, style: Option<&str>, exclude: &[String]) -> Vec<Comp> {
        let (wc, wm) = self.weights();
        let ex: HashSet<&str> = exclude.iter().map(|s| s.as_str()).collect();
        let solo = |c: &str, r: usize| wc * self.comfort(self.us[r].as_ref(), c, r) + wm * self.meta_pts(c, r);
        let cand: Vec<Vec<(String, f32)>> = (0..5).map(|r| {
            let known: HashSet<&str> = self.us[r].iter().flat_map(|p| p.pool.iter()).filter(|x| x.role == r && (x.games >= 2 || !x.says.is_empty())).map(|x| x.champ.as_str()).collect();
            let mut v: Vec<(String, f32)> = self.reg.champs.keys().filter(|c| !ex.contains(c.as_str()) && !self.refuses(r, c))
                .filter(|c| known.contains(c.as_str()) || (known.len() < 4 && self.role_prior(c, r) >= 0.2)).map(|c| (c.clone(), solo(c, r))).collect();
            v.sort_by(|a, b| desc(a.1, b.1).then_with(|| a.0.cmp(&b.0)));
            v.truncate(14); v
        }).collect();
        let mut beam: Vec<(Vec<(String, usize)>, f32, f32)> = vec![(vec![], 0.0, 0.0)]; // champs, solo, synergy
        for r in [1, 2, 4, 3, 0] {
            let mut next = vec![];
            for (cs, a, s) in &beam { for (c, v) in &cand[r] {
                if cs.iter().any(|x| &x.0 == c) { continue; }
                let syn: f32 = cs.iter().map(|x| self.synergy((c, r), (&x.0, x.1)).0).sum::<f32>() * 0.7;
                let mut n = cs.clone(); n.push((c.clone(), r));
                next.push((n, a + v, s + syn));
            } }
            let mut sc: Vec<(f32, _)> = next.into_iter().map(|n| (n.1 + n.2 + if n.0.len() > 2 { self.read(&n.0).score * 1.5 } else { 0.0 }, n)).collect();
            sc.sort_by(|a, b| desc(a.0, b.0).then_with(|| a.1.0.cmp(&b.1.0)));
            sc.truncate(if r == 0 { usize::MAX } else { 500 });
            beam = sc.into_iter().map(|x| x.1).collect();
        }
        let mut all: Vec<(f32, CompRead, Vec<(String, usize)>, f32, f32)> = beam.into_iter().map(|(mut cs, a, s)| {
            cs.sort_by_key(|c| c.1); let rd = self.read(&cs); (a + s + rd.score * 1.5, rd, cs, a, s)
        }).filter(|x| x.2.len() == 5 && style.is_none_or(|s| s == x.1.style)).collect();
        all.sort_by(|a, b| desc(a.0, b.0));
        let mut out: Vec<Comp> = vec![];
        for (score, read, cs, a, s) in all {
            // Keep the list varied: no two comps share more than two champions.
            if out.iter().any(|o| o.champs.iter().filter(|c| cs.iter().any(|x| &x.0 == *c)).count() > 2) { continue; }
            let mut syn: Vec<(f32, String)> = vec![];
            for i in 0..5 { for j in i + 1..5 {
                let (v, w) = self.synergy((&cs[i].0, cs[i].1), (&cs[j].0, cs[j].1));
                if let Some(w) = w.filter(|_| v >= 0.5) { syn.push((v, format!("{} + {}: {}", self.reg.name(&cs[i].0), self.reg.name(&cs[j].0), if w.starts_with("Wins more") { "win more together than expected in the meta sample".into() } else { w }))); }
            } }
            syn.sort_by(|a, b| desc(a.0, b.0));
            let backups = (0..5).map(|r| {
                let rest: Vec<_> = cs.iter().filter(|c| c.1 != r).cloned().collect();
                let mut b: Vec<(f32, String)> = cand[r].iter().filter(|c| !cs.iter().any(|x| x.0 == c.0)).map(|(c, v)| {
                    let mut t = rest.clone(); t.push((c.clone(), r));
                    (v + self.read(&t).score * 1.5 + rest.iter().map(|x| self.synergy((c, r), (&x.0, x.1)).0).sum::<f32>() * 0.7, c.clone())
                }).collect();
                b.sort_by(|a, b| desc(a.0, b.0)); b.into_iter().take(2).map(|x| x.1).collect()
            }).collect();
            let played = cs.iter().map(|(c, r)| self.us[*r].as_ref().and_then(|p| p.pool.iter().find(|x| &x.champ == c && x.role == *r)).map_or(0, |x| x.games)).collect();
            out.push(Comp { champs: cs.iter().map(|c| c.0.clone()).collect(), score, parts: vec![("Players and meta".into(), a), ("Synergy".into(), s), ("Team shape".into(), read.score * 1.5)], read, synergies: syn.into_iter().take(3).map(|x| x.1).collect(), backups, played });
            if out.len() == 6 { break; }
        }
        out
    }
}

fn unplayed(mastery: u32) -> f32 { match mastery { 0..=9_999 => -6.0, 10_000..=49_999 => -4.0, 50_000..=149_999 => -2.5, _ => -1.5 } }

/// Blend in what the player says about themselves. It counts a lot with few games and little with many.
fn said(comfort: f32, games: f32, s: Option<&String>) -> f32 {
    let to = match s.map(|s| s.as_str()) { Some("great") => 4.5, Some("ok") => 1.5, Some("learning") => -1.5, _ => return comfort };
    comfort + (to - comfort) * 10.0 / (10.0 + games)
}

pub fn profile(a: &Account, role: usize, data: &Data, prefs: &HashMap<String, String>) -> Profile {
    let mut p = Profile { name: a.name.clone(), tag: a.tag.clone(), puuid: a.puuid.clone(), role, rank: a.rank.clone(), mastery: a.mastery.clone(), prefs: prefs.clone(), ..Default::default() };
    let now = now_ms();
    #[derive(Default)] struct Acc { n: u32, w: u32, wl: Wl, k: u32, d: u32, cs: f32, min: f32, g15: f32, c15: f32, lanes: u32 }
    let mut per: HashMap<(String, usize), Acc> = HashMap::new();
    let (mut ka, mut d, mut cs, mut vis, mut min, mut all) = (0, 0, 0, 0, 0.0, Wl::default());
    for m in data.matches.values().filter(|_| !a.puuid.is_empty()) {
        let Some(me) = m.parts.iter().find(|x| x.puuid == a.puuid) else { continue };
        let win = me.team == m.winner;
        let w = 0.5f32.powf(((now - m.start).max(0) as f32 / 86_400_000.0) / 60.0).max(0.1); // a game counts half after 60 days
        let mins = m.dur as f32 / 60.0;
        p.games += 1; p.wins += win as u32; all.add(win, w);
        ka += me.k + me.a; d += me.d; cs += me.cs; vis += me.vision; min += mins;
        let e = per.entry((me.champ.clone(), me.role)).or_default();
        e.n += 1; e.w += win as u32; e.wl.add(win, w); e.k += me.k + me.a; e.d += me.d; e.cs += me.cs as f32; e.min += mins;
        if let Some(o) = m.parts.iter().find(|x| x.team != me.team && x.role == me.role) { p.versus.entry(o.champ.clone()).or_default().add(win, 1.0); }
        let at = |t: usize| m.parts.iter().position(|x| x.role == me.role && (x.team == me.team) == (t == 0));
        if let (Some(l), Some(i), Some(j)) = (m.lane.as_ref().filter(|l| l.len() == 10), at(0), at(1)) { let g = (l[i][0] - l[j][0]) as f32; e.g15 += g; e.c15 += (l[i][1] - l[j][1]) as f32; e.lanes += 1; p.gold15 += g; p.lanes += 1; }
    }
    if p.lanes > 0 { p.gold15 /= p.lanes as f32; }
    if p.games > 0 {
        p.kda = ka as f32 / d.max(1) as f32; p.cs_min = cs as f32 / min; p.vision_min = vis as f32 / min; p.deaths = d as f32 / p.games as f32;
    }
    let base = ((all.w + 10.0) / (all.n + 20.0)).clamp(0.44, 0.56);
    for ((champ, role), e) in per {
        let post = (e.wl.w + base * 12.0) / (e.wl.n + 12.0);
        let ma = a.mastery.get(&champ).copied().unwrap_or(0);
        // Practice matters on its own: from about -4 at one game to +3 at thirty.
        let practice = (unplayed(ma) + 2.2 * (1.0 + e.wl.n).ln()).min(3.0);
        // Lane leads show skill sooner than wins do. Gold means less for junglers and supports.
        let lane = clamp(e.g15 / (e.lanes as f32 + 8.0) / 250.0, 2.0) * if role == 4 { 0.3 } else if role == 1 { 0.6 } else { 1.0 };
        let says = prefs.get(&champ).cloned().unwrap_or_default(); let ln = e.lanes.max(1) as f32;
        let comfort = said(clamp((post - 0.5) * 60.0, 6.0) + practice + lane, e.wl.n, prefs.get(&champ));
        p.pool.push(Pool { champ, role, says, gold15: e.g15 / ln, cs15: e.c15 / ln, lanes: e.lanes, games: e.n, wins: e.w, wr: e.w as f32 / e.n as f32, kda: e.k as f32 / e.d.max(1) as f32, cs_min: e.cs / e.min, comfort, mastery: ma });
    }
    // Champions the player told us about but hasn't played lately.
    for (c, s) in prefs { if s != "never" && !p.pool.iter().any(|x| &x.champ == c && x.role == role) {
        let ma = a.mastery.get(c).copied().unwrap_or(0);
        p.pool.push(Pool { champ: c.clone(), role, says: s.clone(), mastery: ma, comfort: said(unplayed(ma), 0.0, Some(s)), ..Default::default() }); } }
    p.pool.sort_by(|a, b| desc(a.comfort, b.comfort).then_with(|| a.champ.cmp(&b.champ)));
    p
}
