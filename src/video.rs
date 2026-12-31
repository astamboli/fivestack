//! Local video review: find clips, pull frames with ffmpeg, line the video up with the game clock, get feedback.
use crate::{ai, app::*, review::*};
use anyhow::{anyhow, bail, Result};
use serde::{Deserialize, Serialize};
use std::{path::{Path, PathBuf}, sync::Arc};
use tokio::process::Command;

const EXT: [&str; 6] = ["mp4", "mov", "m4v", "webm", "mkv", "avi"];
#[derive(Clone, Debug, Default, Serialize)]
pub struct Video { pub path: PathBuf, pub name: String, pub dur: f32 }
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Note { pub t: f32, pub title: String, pub text: String }
#[derive(Clone, Debug, Default, Serialize)]
pub struct VideoReport { pub notes: Vec<Note>, pub summary: String }

fn cmd(bin: &str) -> Command {
    // Prefer an ffmpeg placed next to the program, then the one on PATH.
    let exe = format!("{bin}{}", std::env::consts::EXE_SUFFIX);
    let near = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.join(&exe))).filter(|p| p.exists());
    let mut c = Command::new(near.unwrap_or(exe.into()));
    c.stdin(std::process::Stdio::null()).kill_on_drop(true);
    #[cfg(windows)] c.creation_flags(0x0800_0000); // no console flash
    c
}
fn missing(e: std::io::Error) -> anyhow::Error { if e.kind() == std::io::ErrorKind::NotFound { anyhow!("Video review needs ffmpeg. Install it (see the README) and try again.") } else { e.into() } }

/// Newest recordings in the usual capture folders.
pub fn recent() -> Vec<Video> {
    fn walk(d: &Path, depth: u8, out: &mut Vec<(std::time::SystemTime, PathBuf)>) {
        for e in std::fs::read_dir(d).into_iter().flatten().flatten().take(2000) {
            let p = e.path();
            let Ok(t) = e.file_type() else { continue };
            if t.is_dir() { if depth > 0 { walk(&p, depth - 1, out) } }
            else if t.is_file() && ok_ext(&p) { if let Ok(m) = e.metadata().and_then(|m| m.modified()) { out.push((m, p)); } }
        }
    }
    let h = PathBuf::from(std::env::var_os("USERPROFILE").or(std::env::var_os("HOME")).unwrap_or_default());
    let mut v = vec![];
    for d in ["Videos", "Movies", "Desktop"] { walk(&h.join(d), if d == "Desktop" { 0 } else { 3 }, &mut v); }
    v.sort_by(|a, b| b.0.cmp(&a.0));
    v.into_iter().take(20).map(|(_, p)| Video { name: p.file_name().unwrap_or_default().to_string_lossy().into(), path: p, dur: 0.0 }).collect()
}
fn ok_ext(p: &Path) -> bool { p.extension().and_then(|e| e.to_str()).is_some_and(|e| EXT.contains(&e.to_lowercase().as_str())) }

pub async fn open(home: &Path, path: &str) -> Result<Video> {
    let mut p = PathBuf::from(path.trim().trim_matches('"'));
    if !p.is_absolute() || !p.is_file() { bail!("Can't find that file. Paste the full path, for example C:\\Users\\you\\Videos\\scrim.mp4"); }
    if !ok_ext(&p) { bail!("That isn't a video type this can open. Use mp4, mov, webm, mkv or avi."); }
    let name = p.file_name().unwrap_or_default().to_string_lossy().to_string();
    if p.extension().is_some_and(|e| ["mkv", "avi"].contains(&e.to_string_lossy().to_lowercase().as_str())) {
        // Browsers can't play these containers. Rewrapping is quick and keeps the picture as it is.
        let out = home.join("video-copy.mp4");
        std::fs::create_dir_all(home)?;
        let o = cmd("ffmpeg").args(["-y", "-v", "error", "-i"]).arg(&p).args(["-map", "0:v:0", "-map", "0:a:0?", "-c", "copy", "-movflags", "+faststart"]).arg(&out).output().await.map_err(missing)?;
        if !o.status.success() { bail!("Couldn't convert that file. Try exporting it as mp4."); }
        p = out;
    }
    let o = cmd("ffprobe").args(["-v", "error", "-show_entries", "format=duration", "-of", "csv=p=0"]).arg(&p).output().await.map_err(missing)?;
    let dur: f32 = String::from_utf8_lossy(&o.stdout).trim().parse().map_err(|_| anyhow!("Couldn't read that video. It may be damaged or still recording."))?;
    Ok(Video { path: p, name, dur })
}

pub async fn frame(v: &Video, t: f32, filter: &str) -> Result<Vec<u8>> {
    let t = t.clamp(0.0, (v.dur - 0.2).max(0.0));
    let o = cmd("ffmpeg").args(["-v", "error", "-ss", &format!("{t:.2}"), "-i"]).arg(&v.path)
        .args(["-frames:v", "1", "-vf", filter, "-q:v", "3", "-f", "image2pipe", "-c:v", "mjpeg", "-pix_fmt", "yuvj420p", "-strict", "unofficial", "-"]).output().await.map_err(missing)?;
    if !o.status.success() || o.stdout.is_empty() { bail!("Couldn't read the video at {}.", clock(t)); }
    Ok(o.stdout)
}

/// Reads the on-screen game clock in a few frames. Returns video time minus game time.
pub async fn find_offset(app: Arc<App>, v: Video) -> Result<f32> {
    let ts: Vec<f32> = [0.3, 0.45, 0.6, 0.75].iter().map(|f| f * v.dur).collect();
    let mut c = vec![ai::text("Each image is the top strip of a League of Legends screen recording. Read the game clock (mm:ss) in each, usually at the top right, or top center when spectating. Reply with only a JSON array of strings, one per image in order, using null when you can't read it.")];
    for t in &ts { c.push(ai::image(&frame(&v, *t, "crop=iw:ih*0.09:0:0,scale=2400:-2").await?)); }
    let a = ai::json_in(&ai::ask(&app, c, 400).await?).ok_or_else(|| anyhow!("Couldn't read the game clock. Set the start by hand."))?;
    offset_from(&ts, &a.as_array().into_iter().flatten().map(|x| x.as_str().map(String::from)).collect::<Vec<_>>())
        .ok_or_else(|| anyhow!("The clock readings didn't agree, maybe because of cuts or pauses. Set the start by hand."))
}
/// Needs at least two readings that agree within three seconds.
pub fn offset_from(ts: &[f32], reads: &[Option<String>]) -> Option<f32> {
    let o: Vec<f32> = ts.iter().zip(reads).filter_map(|(t, r)| { let (m, s) = r.as_ref()?.trim().split_once(':')?; Some(t - m.parse::<f32>().ok()? * 60.0 - s.parse::<f32>().ok()?) }).collect();
    let near = |x: f32| o.iter().copied().filter(|y| (y - x).abs() <= 3.0).collect::<Vec<_>>();
    let best = o.iter().map(|&x| near(x)).max_by_key(|g| g.len()).filter(|g| g.len() >= 2)?;
    Some(best.iter().sum::<f32>() / best.len() as f32)
}

#[derive(Deserialize)]
pub struct Ask { #[serde(default)] pub match_id: Option<String>, #[serde(default)] pub offset: f32, /** video seconds */ #[serde(default)] pub times: Vec<f32>, #[serde(default)] pub player: String }

const STEPS: [f32; 6] = [-14.0, -9.0, -5.0, -2.0, 0.0, 4.0];

pub async fn analyze(app: Arc<App>, v: Video, q: Ask, rev: Option<Review>, job: JobRef) -> Result<VideoReport> {
    if app.cfg.read().unwrap().claude_key.is_empty() { bail!("Add a Claude API key in Settings to get feedback on video. Without one you can still jump between key moments."); }
    // What to look at: times you marked, else key moments from the match, else a quick scan of the whole video.
    let mut spots: Vec<(f32, String, String)> = q.times.iter().map(|t| (*t, "Moment you marked".into(), String::new())).collect();
    if spots.is_empty() { if let Some(r) = &rev {
        let mut m: Vec<&Moment> = r.moments.iter().filter(|m| q.player.is_empty() || m.players.is_empty() || m.players.contains(&q.player)).collect();
        m.sort_by(|a, b| b.weight.partial_cmp(&a.weight).unwrap());
        spots = m.into_iter().filter(|m| (0.0..v.dur).contains(&(m.t + q.offset))).take(8).map(|m| (m.t + q.offset, format!("{} at {}", m.title, clock(m.t)), m.detail.clone())).collect();
        if spots.is_empty() { bail!("None of this game's key moments fall inside the video. Check the match and the start time."); }
    } }
    if spots.is_empty() {
        let n = ((v.dur / 30.0) as usize).clamp(6, 48);
        let ts: Vec<f32> = (0..n).map(|i| v.dur * (i as f32 + 0.5) / n as f32).collect();
        let mut c = vec![ai::text("These frames are spread across a League of Legends video, each labeled with its time in seconds. Pick up to 6 times that look most worth a coach's closer look: fights, deaths, objective setups, risky positions. Reply with only a JSON array like [{\"t\": 312, \"title\": \"Dragon fight\"}].")];
        for (i, t) in ts.iter().enumerate() { if job.cancelled() { bail!("Stopped."); } job.say("Scanning the video", i, n); c.push(ai::text(format!("t={t:.0}"))); c.push(ai::image(&frame(&v, *t, "scale=960:-2").await?)); }
        job.say("Choosing moments", n, n);
        let a = ai::json_in(&ai::ask(&app, c, 1200).await?).ok_or_else(|| anyhow!("Couldn't pick out moments. Mark a few times yourself and try again."))?;
        spots = a.as_array().into_iter().flatten().filter_map(|x| Some((x["t"].as_f64()? as f32, x["title"].as_str().unwrap_or("Moment").to_string(), String::new()))).filter(|s| s.0 <= v.dur).take(6).collect();
        if spots.is_empty() { bail!("Nothing stood out in the scan. Mark a few times yourself and try again."); }
    }
    spots.truncate(12);
    spots.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
    let ctx = rev.as_ref().map(|r| format!("Our team {} as {} side. Our champions, top to support: {}. Theirs: {}. Our draft style: {}.", if r.win { "won" } else { "lost" }, ["blue", "red"][r.side], r.champs[0].join(", "), r.champs[1].join(", "), r.draft.style)).unwrap_or_else(|| "No match data is linked, so rely on the frames.".into());
    let mut out = VideoReport::default();
    let total = spots.len();
    for (i, (t, title, detail)) in spots.into_iter().enumerate() {
        if job.cancelled() { bail!("Stopped."); }
        job.say("Reviewing moments", i, total);
        let mut c = vec![ai::text(format!("{ctx}\n{}\nMoment: {title}. {detail}\nThe frames run from 14 seconds before to 4 seconds after. In 120 words or fewer: what happened, what was done well, and the one decision that would change it most (positioning, vision, timing or target choice).",
            if q.player.is_empty() { "Coach the whole team.".to_string() } else { format!("Focus on {}.", q.player) }))];
        for d in STEPS { let x = t + d; if x < 0.0 || x > v.dur { continue; } c.push(ai::text(format!("{d:+.0}s"))); c.push(ai::image(&frame(&v, x, "scale='min(1280,iw)':-2").await?)); }
        out.notes.push(Note { t, title, text: ai::ask(&app, c, 700).await? });
    }
    job.say("Writing the summary", total, total);
    let notes: String = out.notes.iter().map(|n| format!("[{}] {}: {}\n", clock(n.t), n.title, n.text)).collect();
    out.summary = ai::ask(&app, vec![ai::text(format!("{ctx}\nNotes from each moment:\n{notes}\nWrite a short review in 170 words or fewer: what the team should keep doing, the pattern that shows up more than once if there is one, and one drill or rule for the next game."))], 900).await?;
    Ok(out)
}
