use crate::{champs::*, data::*, engine::*, lcu::Live, riot::Limiter, video::*};
use anyhow::{bail, Result};
use serde::Serialize;
use std::{collections::HashMap, path::PathBuf, sync::{atomic::{AtomicBool, Ordering}, Arc, Mutex, RwLock}, time::Duration};

#[derive(Clone, Debug, Default, Serialize)]
pub struct JobState { pub running: bool, pub kind: String, pub label: String, pub done: usize, pub total: usize, pub message: String, pub error: String, pub seq: u64 }
#[derive(Default)]
pub struct Job { pub state: Mutex<JobState>, cancel: AtomicBool }
pub type JobRef = Arc<Job>;
impl Job {
    pub fn say(&self, label: &str, done: usize, total: usize) { let mut s = self.state.lock().unwrap(); s.label = label.into(); s.done = done; s.total = total; }
    pub fn cancelled(&self) -> bool { self.cancel.load(Ordering::Relaxed) }
    pub fn stop(&self) { self.cancel.store(true, Ordering::Relaxed); }
}

pub struct App {
    pub home: PathBuf, pub demo: bool,
    pub cfg: RwLock<Config>, pub reg: RwLock<Registry>, pub data: RwLock<Data>, brain: RwLock<Arc<Brain>>,
    pub live: RwLock<Live>, pub role_fix: RwLock<HashMap<i64, usize>>,
    pub video: RwLock<Option<Video>>, pub report: RwLock<Option<VideoReport>>,
    pub http: reqwest::Client, pub limiter: Limiter, pub job: JobRef,
}
impl App {
    pub fn new(home: PathBuf, demo: bool) -> Result<Arc<App>> {
        let mut reg = Registry::builtin();
        let (mut cfg, data) = if demo { crate::demo::world(&mut reg) } else {
            if let Ok(c) = load::<serde_json::Value>(&home.join("champions.json")) { if let Some(v) = c["version"].as_str() { reg.merge_ddragon(v, &c["body"]); } }
            (load(&home.join("settings.json"))?, load(&home.join("data.json"))?)
        };
        if !demo {
            if let Ok(k) = std::env::var("RIOT_API_KEY") { cfg.riot_key = k; }
            if let Ok(k) = std::env::var("ANTHROPIC_API_KEY") { if cfg.claude_key.is_empty() { cfg.claude_key = k; } }
        }
        let brain = Arc::new(Brain::build(&reg, &cfg, &data));
        Ok(Arc::new(App { home, demo, cfg: RwLock::new(cfg), reg: RwLock::new(reg), data: RwLock::new(data), brain: RwLock::new(brain),
            live: Default::default(), role_fix: Default::default(), video: Default::default(), report: Default::default(),
            http: reqwest::Client::builder().user_agent("Fivestack/0.1").connect_timeout(Duration::from_secs(10)).timeout(Duration::from_secs(30)).build()?,
            limiter: Default::default(), job: Default::default() }))
    }
    pub fn brain(&self) -> Arc<Brain> { self.brain.read().unwrap().clone() }
    pub fn rebuild(&self) {
        let b = Brain::build(&self.reg.read().unwrap(), &self.cfg.read().unwrap(), &self.data.read().unwrap());
        *self.brain.write().unwrap() = Arc::new(b);
    }
    pub fn save_data(&self) -> Result<()> { if self.demo { return Ok(()); } save(&self.home.join("data.json"), &*self.data.read().unwrap()) }
    pub fn save_cfg(&self) -> Result<()> { if self.demo { return Ok(()); } save(&self.home.join("settings.json"), &*self.cfg.read().unwrap()) }
    /// After a failed request, tells apart "one bad call" from "the key stopped working".
    pub async fn key_ok(&self) -> Result<()> {
        let p = self.cfg.read().unwrap().platform.clone();
        crate::riot::get(self, &p, "/lol/status/v4/platform-data").await.map(|_| ())
    }
    /// Runs one background job at a time.
    pub fn start<F>(self: &Arc<Self>, kind: &str, f: impl FnOnce(JobRef) -> F) -> Result<()> where F: std::future::Future<Output = Result<String>> + Send + 'static {
        {
            let mut s = self.job.state.lock().unwrap();
            if s.running { bail!("Something is already running. Wait for it or stop it first."); }
            *s = JobState { running: true, kind: kind.into(), label: "Starting".into(), seq: s.seq + 1, ..Default::default() };
            self.job.cancel.store(false, Ordering::Relaxed);
        }
        let (job, fut) = (self.job.clone(), f(self.job.clone()));
        tokio::spawn(async move {
            // Run in its own task, so a crash still clears the "running" flag.
            let r = tokio::spawn(fut).await.unwrap_or_else(|_| Err(anyhow::anyhow!("That task crashed. Please try again.")));
            let mut s = job.state.lock().unwrap(); s.running = false;
            match r { Ok(m) => s.message = m, Err(e) => s.error = e.to_string() }
        });
        Ok(())
    }
}

/// Debug builds can point every outside address at a local stand-in for testing. Release builds never do.
pub fn base(url: &str) -> String {
    if cfg!(debug_assertions) { if let Ok(t) = std::env::var("FIVESTACK_TEST_API") { return format!("{t}/{}", url.trim_start_matches("https://")); } }
    url.into()
}
