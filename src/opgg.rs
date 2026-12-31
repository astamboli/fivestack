//! Imports champion strength, counters and synergies from OP.GG's public data server (an MCP endpoint).
//! OP.GG doesn't publish field names, so we read the server's own tool descriptions and match against those.
use crate::{app::*, champs::*, data::*};
use anyhow::{anyhow, bail, Result};
use serde_json::{json, Map, Value};
use std::{collections::HashMap, sync::Arc, time::Duration};

struct Client<'a> { app: &'a App, session: Option<String>, id: u64 }
impl Client<'_> {
    async fn send(&mut self, method: &str, params: Value, reply: bool) -> Result<Value> {
        self.id += 1;
        let mut body = json!({"jsonrpc": "2.0", "method": method, "params": params});
        if reply { body["id"] = json!(self.id); }
        for attempt in 0..3u64 {
            let mut r = self.app.http.post(format!("{}/mcp", base("https://mcp-api.op.gg"))).timeout(Duration::from_secs(60))
                .header("accept", "application/json, text/event-stream").header("mcp-protocol-version", "2025-03-26").json(&body);
            if let Some(s) = &self.session { r = r.header("mcp-session-id", s); }
            let r = match r.send().await { Ok(r) => r, Err(_) if attempt < 2 => { pause(2).await; continue } Err(_) => bail!("Couldn't reach OP.GG. Check your connection, or use Sample games instead.") };
            let code = r.status().as_u16();
            if (code == 429 || code >= 500) && attempt < 2 { pause(5 << attempt).await; continue; }
            if !(200..300).contains(&code) { bail!("OP.GG refused the request ({code}). Use Sample games instead for now."); }
            if let Some(s) = r.headers().get("mcp-session-id").and_then(|h| h.to_str().ok()) { self.session = Some(s.into()); }
            let t = r.text().await?;
            if !reply { return Ok(Value::Null); }
            let v = rpc(&t, self.id).ok_or_else(|| anyhow!("OP.GG sent a reply this version doesn't understand."))?;
            if let Some(e) = v.get("error") { bail!("OP.GG: {}", e["message"].as_str().unwrap_or("unknown error")); }
            return Ok(v["result"].clone());
        }
        bail!("OP.GG is busy. Try again in a few minutes.")
    }
}
async fn pause(s: u64) { tokio::time::sleep(Duration::from_secs(s)).await }

/// Replies come as plain JSON or as an event stream.
pub fn rpc(t: &str, id: u64) -> Option<Value> {
    let hit = |v: Value| (v["id"].as_u64() == Some(id)).then_some(v);
    if let Some(v) = serde_json::from_str(t).ok().and_then(hit) { return Some(v); }
    t.replace("\r\n", "\n").split("\n\n").find_map(|e| {
        let d: Vec<&str> = e.lines().filter_map(|l| l.strip_prefix("data:")).map(|l| l.strip_prefix(' ').unwrap_or(l)).collect();
        serde_json::from_str(&d.join("\n")).ok().and_then(hit)
    })
}

/// OP.GG answers with "class Name: a,b" lines followed by Name(1,"x",[...]). Turn that into JSON.
pub fn unrepr(t: &str) -> Option<Value> {
    if let Ok(v) = serde_json::from_str(t.trim()) { return Some(v); }
    let mut cls: HashMap<String, Vec<String>> = HashMap::new();
    let mut body = String::new();
    for l in t.lines() {
        match l.trim().strip_prefix("class ").and_then(|r| r.split_once(':')) {
            Some((n, f)) if body.trim().is_empty() => { cls.insert(n.trim().into(), f.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect()); }
            _ => { body.push_str(l); body.push('\n'); }
        }
    }
    let c: Vec<char> = body.chars().collect();
    P { c, i: 0, cls, depth: 0 }.value()
}
struct P { c: Vec<char>, i: usize, cls: HashMap<String, Vec<String>>, depth: u8 }
impl P {
    fn ws(&mut self) { while self.c.get(self.i).is_some_and(|c| c.is_whitespace()) { self.i += 1; } }
    fn eat(&mut self, x: char) -> bool { self.ws(); if self.c.get(self.i) == Some(&x) { self.i += 1; true } else { false } }
    fn word(&mut self) -> String { let s = self.i; while self.c.get(self.i).is_some_and(|c| c.is_alphanumeric() || "_.+-".contains(*c)) { self.i += 1; } self.c[s..self.i].iter().collect() }
    fn value(&mut self) -> Option<Value> {
        if self.depth > 60 { return None; }
        self.depth += 1; let v = self.inner(); self.depth -= 1; v
    }
    fn inner(&mut self) -> Option<Value> {
        self.ws();
        match *self.c.get(self.i)? {
            q @ ('"' | '\'') => {
                self.i += 1; let mut s = String::new();
                loop { let c = *self.c.get(self.i)?; self.i += 1;
                    if c == q { return Some(json!(s)); }
                    if c == '\\' { let n = *self.c.get(self.i)?; self.i += 1; s.push(match n { 'n' => '\n', 't' => '\t', o => o }); } else { s.push(c); } }
            }
            '[' => { self.i += 1; let mut v = vec![]; loop { if self.eat(']') { return Some(json!(v)); } v.push(self.value()?); self.eat(','); } }
            '{' => { self.i += 1; let mut m = Map::new(); loop { if self.eat('}') { return Some(json!(m)); } let k = self.value()?; if !self.eat(':') { return None; } let v = self.value()?; m.insert(k.as_str().map(String::from).unwrap_or(k.to_string()), v); self.eat(','); } }
            _ => {
                let w = self.word(); if w.is_empty() { return None; }
                if !self.eat('(') { return Some(match w.as_str() { "None" | "null" => Value::Null, "True" | "true" => json!(true), "False" | "false" => json!(false), _ => w.parse::<i64>().map(|n| json!(n)).or_else(|_| w.parse::<f64>().map(|n| json!(n))).unwrap_or(json!(w)) }); }
                let f = self.cls.get(&w).cloned().unwrap_or_default(); let mut m = Map::new(); let mut n = 0;
                loop {
                    if self.eat(')') { return Some(json!(m)); }
                    self.ws(); let at = self.i; let k = self.word();
                    let key = if !k.is_empty() && self.eat('=') { k } else { self.i = at; f.get(n).cloned().unwrap_or(format!("_{n}")) };
                    n += 1; let v = self.value()?; m.insert(key, v); self.eat(',');
                }
            }
        }
    }
}

/// Expand "a.{b,c}[].d" style paths into single ones.
pub fn expand(p: &str) -> Vec<String> {
    let Some(a) = p.find('{') else { return vec![p.into()] };
    let mut d = 0; let Some(z) = p[a..].char_indices().find_map(|(i, c)| { if c == '{' { d += 1 } if c == '}' { d -= 1; if d == 0 { return Some(a + i) } } None }) else { return vec![] };
    let (mut parts, mut cur, mut d) = (vec![], String::new(), 0);
    for c in p[a + 1..z].chars() { match c { '{' => { d += 1; cur.push(c) } '}' => { d -= 1; cur.push(c) } ',' if d == 0 => parts.push(std::mem::take(&mut cur)), _ => cur.push(c) } }
    parts.push(cur);
    parts.iter().flat_map(|m| expand(&format!("{}{}{}", &p[..a], m.trim(), &p[z + 1..]))).collect()
}
/// Every field path mentioned in some text (a tool description or an error message).
pub fn paths(t: &str) -> Vec<String> {
    let (mut out, mut cur, mut d) = (vec![], String::new(), 0i32);
    for c in t.chars().chain([' ']) {
        if c == '{' { d += 1 } if c == '}' { d -= 1 }
        if c.is_ascii_alphanumeric() || "_.[]{}".contains(c) || (d > 0 && (c == ',' || c == ' ')) { cur.push(c) } else { d = 0;
            let p = std::mem::take(&mut cur); let p = p.trim_matches(|c| c == '.' || c == ' ');
            if p.contains('.') && p.starts_with(|c: char| c.is_ascii_lowercase()) { out.extend(expand(p)); } }
    }
    out.sort(); out.dedup(); out
}
const LEAF: [&str; 18] = ["champion", "champion_name", "champion_id", "name", "id", "key", "position", "win_rate", "winrate", "pick_rate", "ban_rate", "play", "plays", "games", "win", "wins", "count", "role"];
fn leaf(p: &str) -> &str { p.rsplit('.').next().unwrap_or(p).trim_end_matches("[]") }

fn role_of(s: &str) -> Option<usize> { match s.to_lowercase().as_str() { "top" => Some(0), "jungle" | "jgl" => Some(1), "mid" | "middle" => Some(2), "adc" | "bottom" | "bot" => Some(3), "support" | "utility" | "sup" => Some(4), _ => None } }
fn num(o: &Value, ks: &[&str]) -> Option<f32> { ks.iter().find_map(|k| o[*k].as_f64()).map(|v| v as f32) }
fn champ(o: &Value, reg: &Registry) -> Option<String> {
    for k in ["champion", "champion_name", "name", "key"] {
        if let Some(c) = o[k].as_str().and_then(|s| reg.by_name(s)) { return Some(c.into()); }
        if o[k].is_object() { if let Some(c) = champ(&o[k], reg) { return Some(c); } }
    }
    ["champion_id", "id", "champion"].iter().find_map(|k| o[*k].as_i64().and_then(|n| reg.by_key(n))).map(String::from)
}
#[derive(Clone, Debug)]
pub struct Row { pub champ: String, pub role: Option<usize>, pub group: String, pub wr: f32, pub n: Option<f32>, pub pick: f32, pub ban: f32 }
/// Collect every record that names a champion and has a win rate, wherever it sits in the reply.
pub fn rows(v: &Value, reg: &Registry, role: Option<usize>, group: &str, out: &mut Vec<Row>) {
    match v {
        Value::Array(a) => for x in a { rows(x, reg, role, group, out) },
        Value::Object(m) => {
            let here = ["position", "role", "position_name"].iter().find_map(|k| m.get(*k)?.as_str().and_then(role_of)).or(role);
            let src = [Some(v), m.get("average_stats"), m.get("stats"), m.get("summary")].into_iter().flatten()
                .find(|o| num(o, &["win_rate", "winrate"]).is_some() || (num(o, &["win", "wins"]).is_some() && num(o, &["play", "plays", "games", "count"]).is_some()));
            if let (Some(c), Some(s)) = (champ(v, reg), src) {
                let n = num(s, &["play", "plays", "games", "count"]);
                let pct = |x: f32| if x > 1.0 { x / 100.0 } else { x };
                let wr = num(s, &["win_rate", "winrate"]).map(pct).or_else(|| Some(num(s, &["win", "wins"])? / n?.max(1.0)));
                if let Some(wr) = wr.filter(|w| (0.2..=0.8).contains(w)) { out.push(Row { champ: c, role: here, group: group.into(), wr, n, pick: num(s, &["pick_rate"]).map_or(0.0, pct), ban: num(s, &["ban_rate"]).map_or(0.0, pct) }); }
            }
            for (k, x) in m { if x.is_object() || x.is_array() { rows(x, reg, role_of(k).or(here), if k.contains("counter") || k.contains("synerg") { k } else { group }, out); } }
        }
        _ => {}
    }
}

/// Fill a tool's inputs from its own schema.
fn args(schema: &Value, champ_name: Option<&str>, role: Option<usize>, fields: &[String]) -> Map<String, Value> {
    let mut m = Map::new();
    let req: Vec<&str> = schema["required"].as_array().into_iter().flatten().filter_map(|x| x.as_str()).collect();
    for (k, p) in schema["properties"].as_object().into_iter().flatten() {
        let en: Vec<&str> = p["enum"].as_array().into_iter().flatten().filter_map(|x| x.as_str()).collect();
        let find = |f: &dyn Fn(&str) -> bool| en.iter().find(|e| f(&e.to_lowercase())).map(|e| e.to_string());
        let v = match k.as_str() {
            "desired_output_fields" => Some(json!(fields)),
            "champion" | "champion_name" => champ_name.map(|c| { let w: String = c.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase();
                json!(en.iter().find(|e| e.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase() == w).map(|e| e.to_string()).unwrap_or_else(|| c.to_uppercase().replace(['\'', '.', '&'], "").split_whitespace().collect::<Vec<_>>().join("_"))) }),
            "position" | "my_position" | "lane" => Some(json!(match role { Some(r) => find(&|e| role_of(e) == Some(r)).unwrap_or(["top", "jungle", "mid", "adc", "support"][r].into()), None => find(&|e| e == "all").unwrap_or("all".into()) })),
            "game_mode" => Some(json!(find(&|e| e == "ranked").or_else(|| find(&|e| e.contains("rank"))).unwrap_or("ranked".into()))),
            "lang" => Some(json!(find(&|e| e == "en_us").unwrap_or("en_US".into()))),
            _ if req.contains(&k.as_str()) => p.get("default").cloned().or_else(|| en.first().map(|e| json!(e))),
            _ => None,
        };
        if let Some(v) = v { m.insert(k.clone(), v); }
    }
    m
}
fn wanted(all: &[String], must: &str) -> Vec<String> { all.iter().filter(|p| LEAF.contains(&leaf(p)) && (must.is_empty() || p.contains(must))).cloned().collect() }

pub async fn import(app: Arc<App>, job: JobRef) -> Result<String> {
    if app.reg.read().unwrap().by_key(1).is_none() { crate::riot::load_champions(&app).await?; }
    let reg = app.reg.read().unwrap().clone();
    job.say("Connecting to OP.GG", 0, 0);
    let mut c = Client { app: &app, session: None, id: 0 };
    c.send("initialize", json!({"protocolVersion": "2025-03-26", "capabilities": {}, "clientInfo": {"name": "Fivestack", "version": "0.2"}}), true).await?;
    c.send("notifications/initialized", json!({}), false).await?;
    let mut tools: Vec<Value> = vec![]; let mut cur: Option<String> = None;
    for _ in 0..10 { let r = c.send("tools/list", cur.as_ref().map_or(json!({}), |x| json!({"cursor": x})), true).await?; tools.extend(r["tools"].as_array().cloned().unwrap_or_default()); cur = r["nextCursor"].as_str().map(String::from); if cur.is_none() { break; } }
    let tool = |n: &str| tools.iter().find(|t| t["name"] == n).cloned();
    let lane = tool("lol_list_lane_meta_champions").ok_or_else(|| anyhow!("OP.GG has changed its data server. Use Sample games instead, and tell whoever maintains Fivestack."))?;
    let mut log = format!("{lane:#}\n");

    // 1. Champion strength by role.
    let mut got = vec![];
    let mut known = wanted(&paths(&lane.to_string()), "");
    if known.is_empty() { known = expand("data.positions.{top,jungle,mid,adc,support}[].{champion,win_rate,pick_rate,ban_rate,play,win}"); }
    let whole = lane["inputSchema"]["properties"]["position"]["enum"].as_array().is_none_or(|e| e.iter().any(|x| x.as_str().is_some_and(|s| s.eq_ignore_ascii_case("all"))));
    for r in if whole { vec![None] } else { (0..5).map(Some).collect() } {
        job.say("Getting champion win rates", r.unwrap_or(0), if whole { 0 } else { 5 });
        let v = call(&mut c, &lane, None, r, &mut known, &mut log).await?;
        rows(&v, &reg, r, "", &mut got);
    }
    got.retain(|r| r.role.is_some());
    if got.len() < 50 { return Err(unreadable(&app, &log)); }
    let mut est: Vec<f32> = got.iter().filter_map(|r| Some(r.n? / (r.pick > 0.002).then_some(r.pick)?)).collect();
    est.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let total = est.get(est.len() / 2).copied().unwrap_or(20_000.0);
    let mut meta = Meta { games: total as u32, ..Default::default() };
    let mut own: HashMap<(String, usize), f32> = HashMap::new();
    for r in &got { let n = r.n.unwrap_or((r.pick * total).max(50.0)); let role = r.role.unwrap();
        meta.champ.insert(format!("{}:{role}", r.champ), Wl { w: r.wr * n, n }); own.insert((r.champ.clone(), role), r.wr);
        if r.ban > 0.0 { meta.bans.insert(r.champ.clone(), r.ban * total); } }

    // 2. Counters and synergies for each champion and common role. Slower, and optional.
    let mut extra = String::new();
    if let Some(an) = tool("lol_get_champion_analysis") {
        let all = paths(&an.to_string());
        let mut f = wanted(&all, "counter"); f.extend(wanted(&all, "synerg"));
        if f.is_empty() { f = expand("data.{strong_counters,weak_counters,synergies}[].{champion_name,win_rate,play,win,position}"); }
        let mut todo: Vec<&Row> = got.iter().filter(|r| r.n.unwrap_or(r.pick * total) >= total * 0.004).collect();
        todo.sort_by(|a, b| b.pick.partial_cmp(&a.pick).unwrap());
        let (mut vs, mut fails) = (vec![], 0);
        for (i, r) in todo.iter().enumerate() {
            if job.cancelled() || fails >= 4 { break; }
            job.say("Getting counters and synergies", i, todo.len());
            let mut sub = vec![];
            match call(&mut c, &an, Some(&reg.name(&r.champ)), r.role, &mut f, &mut log).await { Ok(v) => rows(&v, &reg, None, "", &mut sub), Err(_) => { fails += 1; continue } }
            if sub.is_empty() { fails += 1; continue; }
            fails = 0;
            let me = (r.champ.clone(), r.role.unwrap());
            for x in sub.into_iter().filter(|x| x.champ != me.0) {
                let n = x.n.unwrap_or(100.0);
                if x.group.contains("counter") { vs.push((me.clone(), x.champ, x.wr, n)); }
                else if x.group.contains("synerg") { if let Some(q) = x.role.filter(|q| *q != me.1) {
                    let (a, b) = if me.1 < q { (me.clone(), (x.champ, q)) } else { ((x.champ, q), me.clone()) };
                    meta.with.insert(format!("{}:{}|{}:{}", a.0, a.1, b.0, b.1), Wl { w: x.wr * n, n });
                } }
            }
            tokio::time::sleep(Duration::from_millis(250)).await; // be polite
        }
        match orient(&vs, &own) {
            Some(flip) => for ((a, r), b, wr, n) in &vs { let w = if flip { 1.0 - wr } else { *wr };
                meta.vs.insert(format!("{a}:{r}>{b}:{r}"), Wl { w: w * n, n: *n });
                meta.vs.entry(format!("{b}:{r}>{a}:{r}")).or_insert(Wl { w: (1.0 - w) * n, n: *n }); },
            None if !vs.is_empty() => extra = " Counters were left out because it wasn't clear which side the numbers belong to.".into(),
            None => extra = " Counters couldn't be read this time.".into(),
        }
    }
    let msg = format!("Imported {} champion and role win rates, {} matchups and {} pairs from OP.GG.{extra}", meta.champ.len(), meta.vs.len() / 2, meta.with.len());
    if !extra.is_empty() { let _ = std::fs::write(app.home.join("opgg-sample.txt"), &log); }
    app.data.write().unwrap().opgg = Some(Import { meta, at: now_ms() });
    app.save_data()?; app.rebuild();
    Ok(msg)
}

/// OP.GG doesn't say whose win rate a counter entry holds. Strong champions should win more of their matchups,
/// so the direction that agrees with overall win rates is the right one. None means the data can't settle it.
pub fn orient(vs: &[((String, usize), String, f32, f32)], own: &HashMap<(String, usize), f32>) -> Option<bool> {
    let (mut xy, mut xx, mut yy) = (0.0, 0.0, 0.0);
    for ((a, r), b, wr, _) in vs {
        let (Some(x), Some(y)) = (own.get(&(a.clone(), *r)), own.get(&(b.clone(), *r))) else { continue };
        let (d, w) = (x - y, wr - 0.5); xy += d * w; xx += d * d; yy += w * w;
    }
    let corr = xy / (xx * yy).sqrt().max(1e-9);
    (vs.len() >= 100 && corr.abs() >= 0.12).then_some(corr < 0.0)
}

async fn call(c: &mut Client<'_>, tool: &Value, champ: Option<&str>, role: Option<usize>, fields: &mut Vec<String>, log: &mut String) -> Result<Value> {
    for attempt in 0..2 {
        let a = args(&tool["inputSchema"], champ, role, fields);
        let r = c.send("tools/call", json!({"name": tool["name"], "arguments": a}), true).await?;
        let t: String = r["content"].as_array().into_iter().flatten().filter_map(|x| x["text"].as_str()).collect::<Vec<_>>().join("\n");
        if log.len() < 60_000 { log.push_str(&format!("\n> {}\n{}\n", json!(a), t.chars().take(6000).collect::<String>())); }
        if r["isError"] != true {
            if r["structuredContent"].is_object() { return Ok(r["structuredContent"].clone()); }
            if let Some(v) = unrepr(&t) { if v.is_object() || v.is_array() { return Ok(v); } }
        }
        // An error usually lists the valid fields, so learn from it and try once more.
        let better = wanted(&paths(&t), "");
        if attempt == 0 && !better.is_empty() && better != *fields { *fields = better; continue; }
        break;
    }
    Err(unreadable(c.app, log))
}
fn unreadable(app: &App, log: &str) -> anyhow::Error {
    let p = app.home.join("opgg-sample.txt"); let _ = std::fs::create_dir_all(&app.home); let _ = std::fs::write(&p, log);
    anyhow!("OP.GG's reply wasn't in a form this version can read. A sample was saved to {}. Send me that file and I can fix it. Sample games still works.", p.display())
}
