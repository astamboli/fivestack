//! Riot Web API client with rate limiting, plus the sync and meta sampling jobs.
use crate::{app::*, data::*};
use anyhow::{anyhow, bail, Result};
use serde_json::Value;
use std::{collections::{HashMap, VecDeque}, sync::{Arc, Mutex}, time::{Duration, Instant}};

#[derive(Default)]
pub struct Limiter { hosts: Mutex<HashMap<String, (Vec<(usize, u64)>, VecDeque<Instant>)>> }
impl Limiter {
    async fn wait(&self, host: &str) {
        loop {
            let pause = {
                let mut h = self.hosts.lock().unwrap();
                let (limits, log) = h.entry(host.into()).or_insert_with(|| (vec![(20, 1), (100, 120)], VecDeque::new()));
                let now = Instant::now();
                let longest = limits.iter().map(|l| l.1).max().unwrap_or(120) + 1;
                while log.front().is_some_and(|t| now - *t > Duration::from_secs(longest)) { log.pop_front(); }
                let mut p = Duration::ZERO;
                for &(n, secs) in limits.iter() {
                    let win = Duration::from_millis(secs * 1000 + 300);
                    let used = log.iter().rev().take_while(|t| now - **t < win).count();
                    if used >= n { p = p.max(win.saturating_sub(now - log[log.len() - n])); }
                }
                if p.is_zero() { log.push_back(now); return; }
                p
            };
            tokio::time::sleep(pause + Duration::from_millis(20)).await;
        }
    }
    /// Production keys have higher limits. Riot tells us in a header such as "20:1,100:120".
    fn learn(&self, host: &str, header: &str) {
        let l: Vec<(usize, u64)> = header.split(',').filter_map(|p| { let (a, b) = p.split_once(':')?; Some((a.trim().parse().ok()?, b.trim().parse().ok()?)) }).collect();
        if !l.is_empty() { if let Some(h) = self.hosts.lock().unwrap().get_mut(host) { h.0 = l; } }
    }
}

pub fn region(platform: &str) -> &'static str {
    match platform { "na1" | "br1" | "la1" | "la2" => "americas", "kr" | "jp1" => "asia", "oc1" | "sg2" | "tw2" | "vn2" | "ph2" | "th2" => "sea", _ => "europe" }
}
/// Percent-encode one path segment (Riot IDs contain spaces and any script).
pub fn enc(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

pub async fn get(app: &App, host: &str, path: &str) -> Result<Value> {
    let key = app.cfg.read().unwrap().riot_key.clone();
    if key.is_empty() { bail!("Add your Riot API key in Settings first."); }
    for attempt in 0..5u64 {
        app.limiter.wait(host).await;
        let r = match app.http.get(format!("{}{path}", crate::app::base(&format!("https://{host}.api.riotgames.com")))).header("X-Riot-Token", &key).send().await {
            Ok(r) => r,
            Err(_) if attempt < 2 => { tokio::time::sleep(Duration::from_secs(1 + attempt)).await; continue; }
            Err(e) => bail!("Couldn't reach Riot: {}", e.without_url()),
        };
        if let Some(h) = r.headers().get("x-app-rate-limit").and_then(|h| h.to_str().ok()) { app.limiter.learn(host, h); }
        match r.status().as_u16() {
            200 => return Ok(r.json().await?),
            401 | 403 => bail!("Riot refused the API key. Development keys expire every 24 hours, so get a new one at developer.riotgames.com and paste it in Settings."),
            404 => bail!("Riot found nothing for that request."),
            429 => { let s = r.headers().get("retry-after").and_then(|h| h.to_str().ok()?.parse().ok()).unwrap_or(5 << attempt); tokio::time::sleep(Duration::from_secs(s + 1)).await }
            500..=599 => tokio::time::sleep(Duration::from_secs(1 << attempt)).await,
            s => bail!("Riot returned an unexpected error ({s})."),
        }
    }
    bail!("Riot's API is busy or down right now. Try again in a few minutes.")
}

/// Names, ids and any new champions. Safe to fail: the built-in table still works.
pub async fn load_champions(app: &App) -> Result<()> {
    let base = crate::app::base("https://ddragon.leagueoflegends.com");
    let v: Value = app.http.get(format!("{base}/api/versions.json")).send().await?.error_for_status()?.json().await?;
    let ver = v[0].as_str().ok_or_else(|| anyhow!("no version"))?.to_string();
    let c: Value = app.http.get(format!("{base}/cdn/{ver}/data/en_US/champion.json")).send().await?.error_for_status()?.json().await?;
    app.reg.write().unwrap().merge_ddragon(&ver, &c);
    let _ = save(&app.home.join("champions.json"), &serde_json::json!({"version": ver, "body": c}));
    app.rebuild();
    Ok(())
}

async fn account(app: &App, name: &str, tag: &str) -> Result<Account> {
    let (plat, reg) = { let c = app.cfg.read().unwrap(); (c.platform.clone(), region(&c.platform)) };
    let host = if reg == "sea" { "asia" } else { reg }; // account lookups have no SEA host
    let a = get(app, host, &format!("/riot/account/v1/accounts/by-riot-id/{}/{}", enc(name), enc(tag))).await
        .map_err(|e| if e.to_string().contains("found nothing") { anyhow!("No account called {name}#{tag}. Check the spelling and tag.") } else { e })?;
    let puuid = a["puuid"].as_str().unwrap_or("").to_string();
    let mut acc = Account { name: name.into(), tag: tag.into(), puuid: puuid.clone(), ..Default::default() };
    if let Ok(m) = get(app, &plat, &format!("/lol/champion-mastery/v4/champion-masteries/by-puuid/{puuid}")).await {
        let r = app.reg.read().unwrap();
        for x in m.as_array().into_iter().flatten() {
            if let (Some(c), Some(p)) = (x["championId"].as_i64().and_then(|k| r.by_key(k)), x["championPoints"].as_u64()) { acc.mastery.insert(c.into(), p as u32); }
        }
    }
    if let Ok(l) = get(app, &plat, &format!("/lol/league/v4/entries/by-puuid/{puuid}")).await {
        let find = |q: &str| l.as_array().into_iter().flatten().find(|e| e["queueType"] == q).map(|e| format!("{} {} {} LP", title(e["tier"].as_str().unwrap_or("")), e["rank"].as_str().unwrap_or(""), e["leaguePoints"]));
        acc.rank = find("RANKED_SOLO_5x5").or_else(|| find("RANKED_FLEX_SR").map(|r| format!("{r} (flex)"))).unwrap_or_else(|| "Unranked".into());
    }
    Ok(acc)
}
fn title(s: &str) -> String { let s = s.to_lowercase(); s[..1.min(s.len())].to_uppercase() + &s[1.min(s.len())..] }

/// Match ids count up over time ("NA1_5123456789"), so the number gives the order.
pub fn newest_first(ids: &mut Vec<String>) {
    ids.sort_by_key(|i| std::cmp::Reverse((i.rsplit('_').next().and_then(|n| n.parse::<u64>().ok()).unwrap_or(0), i.clone())));
    ids.dedup();
}

/// Pull match history for our roster, or for scouted enemies.
pub async fn sync(app: Arc<App>, who: Vec<(String, String)>, enemies: bool, job: JobRef) -> Result<String> {
    if app.reg.read().unwrap().by_key(1).is_none() {
        load_champions(&app).await.map_err(|e| anyhow!("Couldn't load Riot's champion list ({e}). Check your connection."))?;
    }
    let reg = region(&app.cfg.read().unwrap().platform);
    let want = if enemies { 30 } else { app.cfg.read().unwrap().games_per_player.clamp(10, 1000) };
    let mut accs = vec![];
    for (n, t) in &who { job.say(&format!("Looking up {n}#{t}"), 0, 0); accs.push(account(&app, n, t).await?); }
    let mut ids: Vec<String> = vec![];
    for a in &accs {
        // Ask for each Summoner's Rift queue on its own, so ARAM and other modes don't use up the limit.
        // 420 solo, 440 flex, 700 Clash, 400 draft, 430 blind, 490 quickplay, 0 custom (when Riot lists them).
        let mut mine: Vec<String> = vec![];
        for q in [420, 440, 700, 400, 430, 490, 0] {
            job.say(&format!("Finding games for {}", a.name), 0, 0);
            let mut start = 0;
            while start < want && !job.cancelled() {
                let n = (want - start).min(100);
                let v = get(&app, reg, &format!("/lol/match/v5/matches/by-puuid/{}/ids?queue={q}&start={start}&count={n}", a.puuid)).await?;
                let got: Vec<String> = v.as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect();
                let len = got.len(); mine.extend(got); start += n;
                if len < n { break; }
            }
        }
        newest_first(&mut mine); mine.truncate(want);
        ids.extend(mine);
    }
    newest_first(&mut ids);
    { let d = app.data.read().unwrap(); ids.retain(|i| !d.matches.contains_key(i)); }
    let (total, mut kept, mut failed) = (ids.len(), 0, 0);
    for (i, id) in ids.iter().enumerate() {
        if job.cancelled() { break; }
        job.say("Downloading games", i, total);
        match get(&app, reg, &format!("/lol/match/v5/matches/{id}")).await {
            Ok(v) => { let m = Match::from_riot(&v, &app.reg.read().unwrap()); if let Some(m) = m { app.data.write().unwrap().matches.insert(m.id.clone(), m); kept += 1; } }
            Err(e) if e.to_string().contains("API key") => { app.save_data()?; app.rebuild(); return Err(e) }
            Err(_) => failed += 1,
        }
        if i % 25 == 24 { app.save_data()?; app.rebuild(); }
    }
    if !enemies && !job.cancelled() {
        // Second pass: gold and CS at 15 minutes, newest games first. Stopping here is safe; the next sync carries on.
        let us: Vec<String> = accs.iter().map(|a| a.puuid.clone()).collect();
        let mut todo: Vec<String> = app.data.read().unwrap().matches.values().filter(|m| m.lane.is_none() && m.parts.iter().any(|p| us.contains(&p.puuid))).map(|m| m.id.clone()).collect();
        newest_first(&mut todo);
        for (i, id) in todo.iter().enumerate() {
            if job.cancelled() { break; }
            job.say("Adding lane stats", i, todo.len());
            let lane = match get(&app, reg, &format!("/lol/match/v5/matches/{id}/timeline")).await { Ok(v) => lane_at_15(&v), Err(e) if e.to_string().contains("found nothing") => vec![], Err(e) if e.to_string().contains("API key") => { app.save_data()?; app.rebuild(); return Err(e) } Err(_) => continue };
            if let Some(m) = app.data.write().unwrap().matches.get_mut(id) { m.lane = Some(lane); }
            if i % 50 == 49 { app.save_data()?; app.rebuild(); }
        }
    }
    {
        let mut d = app.data.write().unwrap(); let now = now_ms();
        for a in accs.iter_mut() { a.synced = now; }
        if enemies { d.enemies = accs; } else {
            for a in accs { if let Some(old) = d.account(&a.name, &a.tag).map(|x| x.puuid.clone()) { d.rename_player(&old, &a.puuid); }
                d.accounts.retain(|x| x.puuid != a.puuid && !(x.name.eq_ignore_ascii_case(&a.name) && x.tag.eq_ignore_ascii_case(&a.tag))); d.accounts.push(a); }
        }
    }
    app.save_data()?; app.rebuild();
    Ok(format!("Added {kept} new games.{}", if failed > 0 { format!(" {failed} couldn't be downloaded; sync again to retry.") } else { String::new() }))
}

/// Riot publishes no champion win rates, so we sample recent ranked games and count them ourselves.
pub async fn sample_meta(app: Arc<App>, target: usize, job: JobRef) -> Result<String> {
    if app.reg.read().unwrap().by_key(1).is_none() { load_champions(&app).await?; }
    let (plat, tier) = { let c = app.cfg.read().unwrap(); (c.platform.clone(), c.meta_tier.clone()) };
    let reg = region(&plat);
    let q = "RANKED_SOLO_5x5";
    job.say("Finding players", 0, target);
    let mut players: Vec<String> = vec![];
    let mut take = |v: &Value| for e in v.as_array().or(v["entries"].as_array()).into_iter().flatten() { if let Some(p) = e["puuid"].as_str() { players.push(p.into()); } };
    if tier == "APEX" { for t in ["challengerleagues", "grandmasterleagues", "masterleagues"] { take(&get(&app, &plat, &format!("/lol/league/v4/{t}/by-queue/{q}")).await?); } }
    else { for d in ["I", "II", "III", "IV"] { take(&get(&app, &plat, &format!("/lol/league/v4/entries/{q}/{tier}/{d}?page={}", 1 + now_ms() / 60_000 % 5)).await?); } }
    if players.is_empty() { bail!("Riot returned no players for that rank."); }
    // Cheap shuffle, so repeat runs reach different players.
    let mut seed = now_ms() as u64 | 1;
    for i in (1..players.len()).rev() { seed ^= seed << 13; seed ^= seed >> 7; seed ^= seed << 17; players.swap(i, (seed % (i as u64 + 1)) as usize); }
    let since = now_ms() / 1000 - 14 * 86_400;
    let newest = { let v = app.reg.read().unwrap().version.clone(); v.split('.').take(2).collect::<Vec<_>>().join(".") };
    let mut added = 0;
    'outer: for p in players {
        let Ok(v) = get(&app, reg, &format!("/lol/match/v5/matches/by-puuid/{p}/ids?queue=420&startTime={since}&count=8")).await else { app.key_ok().await?; continue };
        for id in v.as_array().into_iter().flatten().filter_map(|x| x.as_str()) {
            if job.cancelled() || added >= target { break 'outer; }
            if app.data.read().unwrap().meta_seen.contains(id) { continue; }
            let Ok(v) = get(&app, reg, &format!("/lol/match/v5/matches/{id}")).await else { continue };
            let m = Match::from_riot(&v, &app.reg.read().unwrap());
            let mut d = app.data.write().unwrap();
            d.meta_seen.insert(id.into());
            if let Some(m) = m {
                let (a, b) = (patch_num(&newest), patch_num(&m.patch));
                if a.0 == b.0 && a.1 > b.1 + 1 { break; } // older than last patch, and so is the rest of this list
                d.meta.entry(m.patch.clone()).or_default().add(&m); added += 1;
            }
            drop(d);
            job.say("Sampling ranked games", added, target);
            if added % 50 == 49 { app.save_data()?; app.rebuild(); }
        }
    }
    app.data.write().unwrap().trim_meta();
    app.save_data()?; app.rebuild();
    Ok(format!("Added {added} ranked games to the meta sample."))
}
