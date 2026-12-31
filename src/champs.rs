//! Champion knowledge: a hand-written trait table, merged with Riot's Data Dragon.
use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;

pub const ROLES: [&str; 5] = ["Top", "Jungle", "Mid", "Bot", "Support"];
pub const DEFAULT_VERSION: &str = "16.24.1";

/// Trait scores run 0 to 3.
#[derive(Clone, Copy, Debug, Default, Serialize)]
pub struct Traits {
    pub engage: f32, pub peel: f32, pub front: f32, pub poke: f32, pub scale: f32, pub early: f32,
    pub pick: f32, pub burst: f32, pub dps: f32, pub wave: f32, pub split: f32, pub mobility: f32,
    pub airborne: f32, pub sustain: f32,
}

#[derive(Clone, Debug, Serialize)]
pub struct Champ {
    pub id: String,
    pub name: String,
    pub key: i64,
    pub roles: Vec<usize>,
    /// Share of damage that is magic: 0, 0.5 or 1.
    pub magic: f32,
    pub t: Traits,
    /// True when the traits were guessed from Riot's class tags.
    pub guessed: bool,
}

#[derive(Clone, Debug)]
pub struct Registry {
    pub version: String,
    pub champs: HashMap<String, Champ>,
    by_key: HashMap<i64, String>,
    lower: HashMap<String, String>,
    names: HashMap<String, String>,
}
fn plain(s: &str) -> String { s.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect() }

impl Registry {
    pub fn builtin() -> Self {
        let mut champs = HashMap::new();
        for line in include_str!("champs.tsv").lines().filter(|l| !l.trim().is_empty()) {
            let f: Vec<&str> = line.trim().split('|').collect();
            let mut t = Traits::default();
            let cs: Vec<char> = f[4].chars().collect();
            for p in cs.chunks(2) {
                let v = p[1].to_digit(10).unwrap_or(0) as f32;
                *match p[0] {
                    'e' => &mut t.engage, 'p' => &mut t.peel, 'f' => &mut t.front, 'k' => &mut t.poke,
                    's' => &mut t.scale, 'y' => &mut t.early, 'c' => &mut t.pick, 'b' => &mut t.burst,
                    'd' => &mut t.dps, 'w' => &mut t.wave, 'x' => &mut t.split, 'm' => &mut t.mobility,
                    'u' => &mut t.airborne, 'h' => &mut t.sustain, c => panic!("bad trait {c} in {line}"),
                } = v;
            }
            champs.insert(f[0].to_string(), Champ {
                id: f[0].into(),
                name: if f[1].is_empty() { f[0].into() } else { f[1].into() },
                key: 0,
                roles: f[2].chars().map(|c| "TJMBS".find(c).expect("role")).collect(),
                magic: match f[3] { "M" => 1.0, "X" => 0.5, _ => 0.0 },
                t, guessed: false,
            });
        }
        let mut r = Registry { version: DEFAULT_VERSION.into(), champs, by_key: HashMap::new(), lower: HashMap::new(), names: HashMap::new() };
        r.index();
        r
    }

    /// Merge Data Dragon's champion.json: names, numeric keys, and any champion newer than our table.
    pub fn merge_ddragon(&mut self, version: &str, v: &Value) {
        self.version = version.into();
        let Some(data) = v["data"].as_object() else { return };
        for (id, c) in data {
            let id = self.lower.get(&id.to_lowercase()).cloned().unwrap_or_else(|| id.clone());
            let tags: Vec<&str> = c["tags"].as_array().map(|a| a.iter().filter_map(|x| x.as_str()).collect()).unwrap_or_default();
            let e = self.champs.entry(id.clone()).or_insert_with(|| from_tags(&id, &tags, c));
            e.key = c["key"].as_str().and_then(|k| k.parse().ok()).unwrap_or(0);
            if let Some(n) = c["name"].as_str() { e.name = n.into(); }
        }
        self.index();
    }

    fn index(&mut self) {
        self.by_key = self.champs.values().filter(|c| c.key > 0).map(|c| (c.key, c.id.clone())).collect();
        self.names = self.champs.values().flat_map(|c| [(plain(&c.name), c.id.clone()), (plain(&c.id), c.id.clone())]).collect();
        for (a, b) in [("nunu", "Nunu"), ("renata", "Renata"), ("wukong", "MonkeyKing")] { if self.champs.contains_key(b) { self.names.insert(a.into(), b.into()); } }
        self.lower = self.champs.keys().map(|k| (k.to_lowercase(), k.clone())).collect();
    }
    pub fn by_key(&self, k: i64) -> Option<&str> { self.by_key.get(&k).map(|s| s.as_str()) }
    /// Match data sometimes spells ids differently (FiddleSticks), so look up without case.
    pub fn canon(&self, id: &str) -> Option<&str> { self.lower.get(&id.to_lowercase()).map(|s| s.as_str()) }
    /// By display name or id, ignoring case and punctuation ("Kai'Sa", "KAI_SA", "Nunu & Willump").
    pub fn by_name(&self, n: &str) -> Option<&str> { self.names.get(&plain(n)).map(|s| s.as_str()) }
    pub fn get(&self, id: &str) -> Option<&Champ> { self.champs.get(id) }
    pub fn name(&self, id: &str) -> String { self.get(id).map(|c| c.name.clone()).unwrap_or_else(|| id.into()) }
}

fn from_tags(id: &str, tags: &[&str], c: &Value) -> Champ {
    let has = |t: &str| tags.contains(&t);
    let mut t = Traits::default();
    if has("Tank") { t.front = 3.0; t.engage = 2.0; t.peel = 1.0; }
    if has("Fighter") { t.front = t.front.max(1.0); t.split = 2.0; t.early = 1.0; t.dps = 1.0; }
    if has("Assassin") { t.burst = 3.0; t.mobility = 2.0; t.pick = 1.0; }
    if has("Mage") { t.burst = t.burst.max(2.0); t.wave = 2.0; t.poke = 1.0; }
    if has("Marksman") { t.dps = 3.0; t.scale = 2.0; t.wave = 1.0; }
    if has("Support") { t.peel = t.peel.max(2.0); }
    let roles = match tags.first().copied().unwrap_or("") {
        "Tank" => vec![0, 4, 1], "Fighter" => vec![0, 1], "Assassin" => vec![2, 1],
        "Mage" => vec![2, 4], "Marksman" => vec![3], "Support" => vec![4], _ => vec![2],
    };
    let (ad, ap) = (c["info"]["attack"].as_f64().unwrap_or(5.0), c["info"]["magic"].as_f64().unwrap_or(5.0));
    Champ { id: id.into(), name: id.into(), key: 0, roles,
        magic: if ap > ad + 1.0 { 1.0 } else if ad > ap + 1.0 { 0.0 } else { 0.5 }, t, guessed: true }
}
