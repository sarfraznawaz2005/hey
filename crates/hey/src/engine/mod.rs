//! The shared engine (`hey serve`, PLAN 3 and 6). It owns llama-server and is the only thing that talks to it.
pub mod compare;
pub mod downloads;
pub mod fit;
pub mod gateway;
pub mod images;
pub mod meaning;
mod net;
mod ntfs;
pub mod prefix;
pub mod quick;
pub mod sched;
pub mod supervisor;
pub mod think;
pub mod update;
pub mod validate;

use hey_core::models::{self, Model};
use hey_core::paths;
use hey_core::settings::Settings;
use sched::Gate;
use serde_json::{Value, json};
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};
use validate::ApiError;

pub struct Engine {
    pub settings: RwLock<Settings>,
    pub models: RwLock<Vec<Model>>,
    /// llama-server base URL (changes when it restarts) and its secret key.
    pub upstream: RwLock<String>,
    pub key: String,
    pub http: reqwest::Client,
    /// For the internet (Hugging Face, download URLs). `http` is only for llama-server on 127.0.0.1.
    pub http_out: reqwest::Client,
    pub downloads: downloads::Downloads,
    /// sd-server for pictures (PLAN 15.2), started on the first picture.
    pub images: Arc<images::Images>,
    /// Search by meaning in long files (PLAN 66), started only for them.
    pub meaning: meaning::Meaning,
    pub gate: Arc<Gate>,
    pub log_tail: Mutex<VecDeque<String>>,
    /// Context sizes asked for with `hey -c` (until the engine stops).
    pub ctx_override: Mutex<HashMap<String, u32>>,
    /// Models that run on the processor although a graphics card is in use ("Run without GPU", PLAN 90).
    pub no_card: Mutex<std::collections::HashSet<String>>,
    /// Models with a context that Hey raised by itself, until they unload (PLAN 45).
    pub raised: Mutex<HashMap<String, Raised>>,
    pub load_times: Mutex<HashMap<String, f64>>,
    /// Token counts of chat turns (`fit`), by hash of model and text: one count takes about 30 ms.
    pub turn_tokens: Mutex<HashMap<u64, usize>>,
    /// Per model: the last answer time and the tok/s of the last 10 answers (PLAN 7.4).
    pub runs: Mutex<HashMap<String, Runs>>,
    pub preset_path: PathBuf,
    pub port: u16,
    /// The app that has `api_port`, when Hey had to take another port.
    pub port_user: Option<String>,
    pub started: Instant,
    pub shutdown: tokio::sync::Notify,
    pub stopping: AtomicBool,
    pub llama_down: AtomicBool,
    /// The internet answers (`net::watch`). True until two checks failed.
    pub online: AtomicBool,
    pub restarts: AtomicU32,
    /// The supervisor's restart line, set while llama-server is watched.
    pub restart: Mutex<Option<tokio::sync::mpsc::Sender<supervisor::Restart>>>,
    pub update: update::Update,
    pub compare: compare::Compare,
    pub prefix: prefix::Ready,
    pub rules: Mutex<HashMap<(String, u64), prefix::Rules>>,
    pub ahead: prefix::Ahead,
    /// The real graphics cards llama-server uses: names and free memory in bytes.
    pub gpu: Mutex<Option<(String, u64)>>,
    /// The dedicated card of this PC, also when chats do not use it: its name, and "4 GB or more".
    pub card: Mutex<Option<(String, bool)>>,
}

/// How long a model may save its read texts to disk when it unloads. llama-server's own 10 s lost a text of
/// 22,900 tokens, and reading that again takes 11 minutes. Without a text to save, it stops at once.
pub const SAVE_SECS: u64 = 60;

#[derive(Default)]
pub struct Raised {
    /// The `ctx_override` before.
    pub before: Option<u32>,
    /// For the user, until an answer shows it.
    pub note: Option<String>,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct Runs {
    pub last_used: u64,
    pub tps: VecDeque<f64>,
}

impl Runs {
    pub fn median_tps(&self) -> Option<f64> {
        let mut v: Vec<f64> = self.tps.iter().copied().collect();
        v.sort_by(f64::total_cmp);
        let n = v.len();
        match n {
            0 => None,
            _ if n % 2 == 1 => Some(v[n / 2]),
            _ => Some((v[n / 2 - 1] + v[n / 2]) / 2.0),
        }
    }
}

/// The generation speed in a llama-server answer chunk (`"predicted_per_second":12.3`), if the chunk has it.
pub fn tps_in(chunk: &[u8]) -> Option<f64> {
    const KEY: &[u8] = b"\"predicted_per_second\":";
    let at = chunk.windows(KEY.len()).position(|w| w == KEY)? + KEY.len();
    let num: String = chunk[at..]
        .iter()
        .take_while(|c| {
            c.is_ascii_digit() || **c == b'.' || **c == b'e' || **c == b'-' || **c == b'+'
        })
        .map(|c| *c as char)
        .collect();
    num.parse().ok().filter(|t: &f64| t.is_finite() && *t > 0.0)
}

pub fn random_key() -> String {
    let mut b = [0u8; 24];
    getrandom::fill(&mut b).expect("system random source");
    b.iter().map(|x| format!("{x:02x}")).collect()
}

pub fn log(msg: &str) {
    eprintln!("{msg}");
    crate::logs::append("engine.log", &format!("{} {msg}", unix_now()));
}

pub fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

impl Engine {
    pub fn new(settings: Settings, upstream: String, key: String, port: u16) -> Engine {
        let models = models::scan_all(&settings);
        let load_times = std::fs::read_to_string(paths::runtime_dir().join("load_times.json"))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        Engine {
            settings: RwLock::new(settings),
            models: RwLock::new(models),
            upstream: RwLock::new(upstream),
            key,
            http: reqwest::Client::new(),
            http_out: reqwest::Client::builder()
                .user_agent(concat!("Hey/", env!("CARGO_PKG_VERSION")))
                .connect_timeout(Duration::from_secs(20))
                .read_timeout(Duration::from_secs(60))
                .build()
                .expect("HTTP client"),
            downloads: downloads::Downloads::default(),
            images: Arc::new(images::Images::default()),
            meaning: Default::default(),
            gate: Arc::new(Gate::new()),
            log_tail: Mutex::new(VecDeque::new()),
            ctx_override: Mutex::new(HashMap::new()),
            raised: Mutex::new(HashMap::new()),
            load_times: Mutex::new(load_times),
            turn_tokens: Mutex::default(),
            runs: Mutex::new(
                std::fs::read_to_string(paths::runtime_dir().join("model_runs.json"))
                    .ok()
                    .and_then(|t| serde_json::from_str(&t).ok())
                    .unwrap_or_default(),
            ),
            preset_path: paths::runtime_dir().join("models-preset.ini"),
            port,
            port_user: None,
            started: Instant::now(),
            shutdown: tokio::sync::Notify::new(),
            stopping: AtomicBool::new(false),
            llama_down: AtomicBool::new(false),
            online: AtomicBool::new(true),
            restarts: AtomicU32::new(0),
            restart: Mutex::new(None),
            update: update::Update::default(),
            compare: Default::default(),
            prefix: Default::default(),
            rules: Default::default(),
            ahead: Default::default(),
            gpu: Mutex::new(None),
            card: Mutex::new(None),
            no_card: Mutex::new(Default::default()),
        }
    }

    pub fn settings(&self) -> Settings {
        self.settings.read().unwrap().clone()
    }

    pub fn models(&self) -> Vec<Model> {
        self.models.read().unwrap().clone()
    }

    /// The folder of an engine ("llama" or "sd"): the build under test, else the chosen one.
    pub fn engine_dir(&self, kind: &str) -> PathBuf {
        if let Some((k, dir)) = &*self.update.testing.lock().unwrap()
            && *k == kind
        {
            return dir.clone();
        }
        let s = self.settings.read().unwrap();
        if kind == "sd" {
            s.sd_dir()
        } else {
            s.llama_dir()
        }
    }

    pub fn url(&self, path: &str) -> String {
        format!("{}{path}", self.upstream.read().unwrap())
    }

    pub fn ctx_for(&self, m: &Model) -> u32 {
        let s = self.settings.read().unwrap();
        self.ctx_override
            .lock()
            .unwrap()
            .get(&m.id)
            .copied()
            .map_or_else(|| m.ctx(&s), |c| m.cap_ctx(c))
    }

    /// The model is not loaded any more: a context that Hey raised goes back. True: the preset is old now.
    pub fn end_raise(&self, id: &str) -> bool {
        let Some(r) = self.raised.lock().unwrap().remove(id) else {
            return false;
        };
        let mut o = self.ctx_override.lock().unwrap();
        match r.before {
            Some(c) => o.insert(id.into(), c),
            None => o.remove(id),
        };
        true
    }

    pub fn last_log_line(&self) -> String {
        let tail = self.log_tail.lock().unwrap();
        tail.iter()
            .rev()
            .find(|l| !l.trim().is_empty())
            .cloned()
            .unwrap_or_default()
    }

    pub fn push_log(&self, line: String) {
        let mut t = self.log_tail.lock().unwrap();
        if t.len() >= 50 {
            t.pop_front();
        }
        t.push_back(line);
    }

    /// The per-model load settings for llama-server (PLAN 7.3). Always sets `c`: without it the
    /// router uses the trained maximum (1M tokens for Nemotron), which does not fit in RAM.
    pub fn preset_text(&self) -> String {
        let (threads, read) = {
            let s = self.settings.read().unwrap();
            (s.threads(), s.threads_read())
        };
        // cache-ram: llama-server keeps up to 8 GB of old prompts in RAM by default (TASK-077); 1 GB is enough here.
        // mmap without repack: llama.cpp uses the file's own pages, so Windows can take that RAM back. With
        // repack it keeps a second copy in RAM. The same for every model (user choice, PLAN 32).
        // ctx-checkpoints: copies of the state of a model like Granite (55 MB each) or Nemotron. cache-ram does not
        // count them, and by default there are 3 per question, up to 32. min-step 32 leaves about one per question.
        // The oldest goes first, and it holds the rules a new chat needs: fewer than 16 reads them again (PLAN 53).
        // spec-type ngram-mod: guesses text that was already in the chat, so code edits write faster.
        // Without a graphics card short copies (12, 6, 24) beat its defaults (24, 48, 64), PLAN 53.
        // batch-size: llama-server sees a Stop only between two steps of this many tokens. Its 2048 is about 45 s on a
        // small processor. A graphics card reads that in a moment and is faster with big steps, so it keeps 2048.
        const CPU_STEPS: &str = "batch-size = 256\nspec-ngram-mod-n-match = 12\nspec-ngram-mod-n-min = 6\nspec-ngram-mod-n-max = 24\n";
        let card = self.gpu.lock().unwrap().is_some();
        let batch = if card { "" } else { CPU_STEPS };
        // cache-disk (PLAN 44): a text bigger than cache-ram is not saved at all, and 24,000 tokens can be 1 GB.
        // So a PC with more than 8 GB of RAM gives it an eighth, 4 GB at most; only read texts use it.
        let (ram, disk) = match self.prompt_disk() {
            Some(dir) => (
                (crate::win::ram().0 / 8 / 1024 / 1024).clamp(1024, 4096),
                format!(
                    "cache-disk = {}/\ncache-disk-max-size = 4096\nstop-timeout = {SAVE_SECS}\n",
                    dir.display()
                ),
            ),
            None => (1024, String::new()),
        };
        let mut out = format!(
            "version = 1\n\n[*]\nthreads = {threads}\nthreads-batch = {read}\n{batch}spec-type = ngram-mod\njinja = true\ncache-ram = {ram}\nctx-checkpoints = 16\ncheckpoint-min-step = 32\n{disk}load-mode = mmap\nrepack = false\nslot-save-path = {}/\n",
            prefix::dir().display()
        );
        for m in self.models() {
            out += &format!("\n[{}]\nc = {}\n", m.id, self.ctx_for(&m));
            // "Run without GPU": this model alone stays off the card (measured: 0 MiB on it, TASK-214).
            if card && !self.on_card(&m.id) {
                out += &format!("device = none\n{CPU_STEPS}");
            }
            // A file of another app is not in --models-dir, so the router gets its path here.
            if m.from.is_some() {
                out += &format!("model = {}\n", m.path.display());
                if let Some(p) = &m.mmproj {
                    out += &format!("mmproj = {}\n", p.display());
                }
            }
            if m.meta.as_ref().is_some_and(|x| x.no_tool_format) {
                out += &format!("chat-template-file = {}\n", granite3().display());
            }
        }
        out
    }

    /// This model runs on the graphics card (all of it or a part).
    pub fn on_card(&self, id: &str) -> bool {
        self.gpu.lock().unwrap().is_some() && !self.no_card.lock().unwrap().contains(id)
    }

    /// The folder for `prompt_disk`. None: the setting is off, or the disk is almost full.
    fn prompt_disk(&self) -> Option<PathBuf> {
        let on = self.settings.read().unwrap().prompt_disk;
        let free = || crate::win::free_bytes(&paths::runtime_dir()).unwrap_or(0);
        (on && free() > 10_000_000_000).then(prompt_disk_dir)
    }

    /// Before llama-server starts: makes the folder and drops files not used for 30 days, or deletes what was saved when the setting is off.
    pub fn prepare_prompt_disk(&self) {
        let dir = prompt_disk_dir();
        let r = if self.settings.read().unwrap().prompt_disk {
            if self.prompt_disk().is_none() {
                log("Less than 10 GB free: read texts are not kept on disk.");
            }
            for d in [&dir, &prefix::dir(), &meaning::dir()] {
                prefix::drop_old(d, Duration::from_secs(30 * 24 * 3600));
            }
            std::fs::create_dir_all(&dir)
        } else {
            prefix::drop_rules(&prefix::dir());
            let _ = std::fs::remove_dir_all(meaning::dir());
            if dir.exists() {
                std::fs::remove_dir_all(&dir)
            } else {
                Ok(())
            }
        };
        if let Err(e) = r {
            log(&format!("{}: {e}", dir.display()));
        }
    }

    /// Everything models have read that is on the disk: (file, bytes). Not llama-server's empty lock file.
    pub fn read_texts(&self) -> Vec<(PathBuf, u64)> {
        [prompt_disk_dir(), prefix::dir(), meaning::dir()]
            .iter()
            .flat_map(|d| std::fs::read_dir(d).into_iter().flatten().flatten())
            .filter_map(|f| Some((f.path(), f.metadata().ok()?.len())))
            .filter(|(_, n)| *n > 0)
            .collect()
    }

    pub fn write_preset(&self) -> Result<(), String> {
        std::fs::write(granite3(), include_str!("granite3.jinja"))
            .map_err(|e| format!("Cannot write {}: {e}", granite3().display()))?;
        // llama-server refuses a slot-save-path that does not exist.
        std::fs::create_dir_all(prefix::dir())
            .map_err(|e| format!("Cannot create {}: {e}", prefix::dir().display()))?;
        std::fs::write(&self.preset_path, self.preset_text())
            .map_err(|e| format!("Cannot write {}: {e}", self.preset_path.display()))
    }

    pub fn engine_err(&self, what: &str) -> ApiError {
        let last = self.last_log_line();
        let tail = if last.is_empty() {
            String::new()
        } else {
            format!(" Last llama-server log line: {last}")
        };
        ApiError::new(502, "engine_error", format!("{what}.{tail}"))
    }

    pub async fn up_get(&self, path: &str) -> Result<Value, ApiError> {
        let r = self
            .http
            .get(self.url(path))
            .bearer_auth(&self.key)
            .timeout(Duration::from_secs(10))
            .send()
            .await;
        let r = r.map_err(|_| self.engine_err("The engine (llama-server) is not reachable"))?;
        r.json()
            .await
            .map_err(|_| self.engine_err("The engine sent a bad answer"))
    }

    pub async fn up_post(&self, path: &str, body: Value) -> Result<Value, ApiError> {
        self.up_post_for(path, body, Duration::from_secs(30)).await
    }

    pub async fn up_post_for(
        &self,
        path: &str,
        body: Value,
        timeout: Duration,
    ) -> Result<Value, ApiError> {
        let r = self
            .http
            .post(self.url(path))
            .bearer_auth(&self.key)
            .json(&body)
            .timeout(timeout)
            .send()
            .await;
        let r = r.map_err(|_| self.engine_err("The engine (llama-server) is not reachable"))?;
        r.json()
            .await
            .map_err(|_| self.engine_err("The engine sent a bad answer"))
    }

    /// model id -> "loaded" | "loading" | "unloaded"
    pub async fn status(&self) -> Result<HashMap<String, String>, ApiError> {
        let v = self.up_get("/v1/models").await?;
        let mut out = HashMap::new();
        for m in v["data"].as_array().into_iter().flatten() {
            let id = m["id"].as_str().unwrap_or_default().to_string();
            let st = m
                .pointer("/status/value")
                .and_then(Value::as_str)
                .unwrap_or("unloaded")
                .to_string();
            out.insert(id, st);
        }
        Ok(out)
    }

    pub async fn loaded(&self) -> Vec<String> {
        let st = self.status().await.unwrap_or_default();
        st.into_iter()
            .filter(|(_, s)| s == "loaded" || s == "loading")
            .map(|(id, _)| id)
            .collect()
    }

    /// Seconds a load usually takes: the last measured time, else about 7 s per GB (measured on this PC).
    pub fn load_estimate(&self, m: &Model) -> u64 {
        let measured = self.load_times.lock().unwrap().get(&m.id).copied();
        measured
            .unwrap_or(m.size_bytes as f64 / 1e9 * 7.0)
            .round()
            .max(1.0) as u64
    }

    /// Loads `id` and waits until it is loaded. `on_tick` gets the seconds waited, about every 5 s.
    pub async fn load_and_wait(
        &self,
        m: &Model,
        timeout: Duration,
        mut on_tick: impl FnMut(u64),
    ) -> Result<(), ApiError> {
        let start = Instant::now();
        let now = self.status().await?.get(&m.id).cloned().unwrap_or_default();
        if now == "loaded" {
            return Ok(());
        }
        if now != "loading" {
            // The image model leaves the graphics card first: llama.cpp gives a chat model only the card
            // memory that is free, and Ling wrote 40 % slower next to SD-Turbo on a 4 GB card (TASK-212).
            // It loads again with the next picture (about 3 s).
            if self.on_card(&m.id) && !self.images.busy() && self.images.on_card().await {
                self.images.stop().await;
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
            let r = self.up_post("/models/load", json!({"model": m.id})).await?;
            if r.get("success") != Some(&Value::Bool(true)) && r.get("error").is_some() {
                return Err(self.engine_err(&format!(
                    "Model '{}' could not start: {}",
                    m.id, r["error"]["message"]
                )));
            }
        }
        let mut last_tick = Instant::now();
        loop {
            tokio::time::sleep(Duration::from_millis(500)).await;
            match self.status().await?.get(&m.id).map(String::as_str) {
                Some("loaded") => break,
                Some("loading") => {}
                _ if start.elapsed() > Duration::from_secs(3) => {
                    return Err(self.engine_err(&format!("Model '{}' failed to load", m.id)));
                }
                _ => {}
            }
            if start.elapsed() > timeout {
                return Err(ApiError::new(
                    504,
                    "model_load_timeout",
                    format!(
                        "Model '{}' is still loading after {} s. Try again soon, or raise load_timeout_secs.",
                        m.id,
                        timeout.as_secs()
                    ),
                ));
            }
            if last_tick.elapsed() >= Duration::from_secs(5) {
                last_tick = Instant::now();
                on_tick(start.elapsed().as_secs());
            }
        }
        self.prefix.lock().await.retain(|s| s.model != m.id); // a new process has read nothing yet
        for ((id, _), r) in self.rules.lock().unwrap().iter_mut() {
            r.alone &= *id != m.id;
        }
        let secs = start.elapsed().as_secs_f64();
        let mut lt = self.load_times.lock().unwrap();
        lt.insert(m.id.clone(), (secs * 10.0).round() / 10.0);
        let _ = std::fs::write(
            paths::runtime_dir().join("load_times.json"),
            serde_json::to_string(&*lt).unwrap_or_default(),
        );
        Ok(())
    }

    /// Saves the speed of a finished answer. Called with each answer chunk; only the last one has timings.
    // shortcut: timings split across two chunks are missed; one missed run of 10 does not move the median.
    pub fn note_run(&self, model: &str, chunk: &[u8]) {
        let Some(tps) = tps_in(chunk) else { return };
        let mut runs = self.runs.lock().unwrap();
        let r = runs.entry(model.to_string()).or_default();
        r.last_used = unix_now();
        r.tps.push_back((tps * 10.0).round() / 10.0);
        while r.tps.len() > 10 {
            r.tps.pop_front();
        }
        let _ = std::fs::write(
            paths::runtime_dir().join("model_runs.json"),
            serde_json::to_string(&*runs).unwrap_or_default(),
        );
    }

    /// Unloads `id` and waits until llama-server reports it unloaded (about 2 s, PLAN 1).
    /// A little longer than llama-server itself gives the model.
    pub async fn unload_and_wait(&self, id: &str) -> Result<(), ApiError> {
        self.up_post("/models/unload", json!({"model": id})).await?;
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(SAVE_SECS + 10) {
            if !matches!(
                self.status().await?.get(id).map(String::as_str),
                Some("loaded" | "loading")
            ) {
                return Ok(());
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        Err(self.engine_err(&format!("Model '{id}' did not unload in time")))
    }

    pub async fn unload_all(&self) -> Vec<String> {
        let ids = self.loaded().await;
        for id in &ids {
            if let Err(e) = self.unload_and_wait(id).await {
                log(&e.message);
            }
        }
        ids
    }

    /// Writes the preset again and tells llama-server to re-read it (a running model with a changed preset is unloaded).
    pub async fn reload_preset(&self) -> Result<(), ApiError> {
        self.write_preset()
            .map_err(|e| ApiError::new(500, "engine_error", e))?;
        self.up_get("/models?reload=1").await.map(|_| ())
    }

    /// A new model file: scan the folder again and tell llama-server (PLAN 7.6).
    pub async fn rescan(&self) {
        *self.models.write().unwrap() = models::scan_all(&self.settings());
        if let Err(err) = self.reload_preset().await {
            log(&format!("Rescan: {}", err.message));
        }
    }

    pub fn idle_limit(&self) -> Option<Duration> {
        if let Some(s) = std::env::var("HEY_IDLE_SECS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
        {
            return Some(Duration::from_secs(s)); // tests: a short idle time
        }
        match self.settings.read().unwrap().idle_unload_minutes {
            0 => None,
            m => Some(Duration::from_secs(m as u64 * 60)),
        }
    }
}

/// The chat template Hey gives Granite 3.x models, so their tools work.
fn granite3() -> PathBuf {
    paths::runtime_dir().join("granite3.jinja")
}

/// Unloads after the idle time; an engine started by the CLI also exits (PLAN 3, 6.3).
pub async fn idle_loop(e: Arc<Engine>, auto_exit: bool) {
    loop {
        tokio::time::sleep(Duration::from_secs(2)).await;
        e.meaning.stop_idle();
        let idle = e.idle_limit();
        let (unload, exit) = {
            let s = e.gate.state.lock().unwrap();
            (
                s.unload_due(Instant::now(), idle),
                auto_exit
                    && s.exit_due(Instant::now(), idle)
                    && !e.downloads.busy()
                    && !e.update.busy()
                    && !e.images.busy(),
            )
        };
        // Background mode (PLAN 6.6): the API stays on, so the engine never exits on idle.
        let exit = exit
            && crate::setup::run_state(&crate::setup::Keys::real(), crate::setup::BACKGROUND)
                == "off";
        if unload {
            e.images.stop().await;
            for id in e.loaded().await {
                // A request may have started since the check: never unload under it.
                if e.gate.state.lock().unwrap().busy() {
                    break;
                }
                log(&format!("Idle: unloading {id}"));
                if let Err(err) = e.unload_and_wait(&id).await {
                    log(&err.message);
                } else if e.end_raise(&id) {
                    let _ = e.reload_preset().await;
                }
            }
        }
        if exit {
            log("Idle with no clients: the engine stops (started by the CLI).");
            e.shutdown.notify_one();
            return;
        }
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
pub struct EngineFile {
    pub port: u16,
    pub pid: u32,
    pub started_at: u64,
    pub version: String,
}

pub fn read_engine_file() -> Option<EngineFile> {
    serde_json::from_str(&std::fs::read_to_string(paths::engine_file()).ok()?).ok()
}

/// Tried in this order when another app has `api_port`: always the same order, so the address
/// mostly stays the same. Rarely used, and below the range (49152 and up) that Windows gives to apps.
const SPARE_PORTS: [u16; 10] = [
    14747, 17474, 18747, 21747, 24747, 27474, 31747, 34747, 37474, 41747,
];

/// The first free port: `want`, the spare ones, then any that Windows gives. One try takes well
/// below 1 ms. Every error counts as taken: Windows also reserves ports for itself.
async fn listen(want: u16, lan: bool, spare: &[u16]) -> std::io::Result<tokio::net::TcpListener> {
    let mut last = None;
    for p in [want].iter().chain(spare).chain(&[0]) {
        // For 0.0.0.0 Windows gives no error when another app has the port on 127.0.0.1 only,
        // and that app would get our calls. So this address must be free in both cases.
        let r = match tokio::net::TcpListener::bind(("127.0.0.1", *p)).await {
            Ok(l) if lan => {
                let port = l.local_addr()?.port();
                drop(l);
                tokio::net::TcpListener::bind(("0.0.0.0", port)).await
            }
            r => r,
        };
        match r {
            Ok(l) => return Ok(l),
            Err(e) => last = Some(e),
        }
    }
    Err(last.unwrap())
}

fn prompt_disk_dir() -> PathBuf {
    paths::runtime_dir().join("read-texts")
}

/// `hey serve`. Returns the exit code.
pub async fn serve(auto_exit: bool) -> i32 {
    let settings = match Settings::load() {
        Ok(s) => s,
        Err(e) => {
            log(&e);
            return 1;
        }
    };
    if !crate::win::single_instance(&paths::mutex_name()) {
        let detail = read_engine_file().map_or(String::new(), |f| {
            format!(" (pid {}, port {})", f.pid, f.port)
        });
        log(&format!(
            "The Hey engine is already running{detail}. Stop it with: hey stop"
        ));
        return 1;
    }
    // First start: also makes the runtime folder for the preset and engine.json.
    let _ = std::fs::create_dir_all(paths::logs_dir());
    crate::logs::panic_to("engine.log");
    let want = settings.api_port;
    let bound = listen(want, settings.lan_access, &SPARE_PORTS).await;
    let (listener, port) = match bound.and_then(|l| l.local_addr().map(|a| (l, a.port()))) {
        Ok(x) => x,
        Err(e) => {
            log(&format!("Windows gives Hey no port for the API: {e}"));
            return 1;
        }
    };
    let mut port_user = None;
    if port != want {
        let who = crate::win::port_user(want).unwrap_or_else(|| "another app".into());
        log(&format!(
            "Port {want} is used by {who}. Hey uses port {port} now."
        ));
        port_user = Some(who);
    }
    update::drop_old_builds(&paths::engines_dir());
    let mut e = Engine::new(settings, String::new(), random_key(), port);
    e.port_user = port_user;
    let e = Arc::new(e);
    let mut started = supervisor::Supervisor::start(e.clone()).await;
    if let Err(msg) = &started
        && let Some(old) = update::back_to_bundled(&e.settings(), "llama")
    {
        log(&format!(
            "The downloaded engine did not start: {msg} Hey goes back to the bundled engine."
        ));
        started = supervisor::Supervisor::start(e.clone()).await;
        if started.is_err() {
            // The build was not the problem.
            let _ = hey_core::builds::save(&paths::engines_dir(), "llama", &old);
        }
    }
    let sup = match started {
        Ok(s) => s,
        Err(msg) => {
            log(&msg);
            return 4;
        }
    };
    let info = EngineFile {
        port,
        pid: std::process::id(),
        started_at: unix_now(),
        version: env!("CARGO_PKG_VERSION").into(),
    };
    let _ = std::fs::write(paths::engine_file(), serde_json::to_string(&info).unwrap());
    log(&format!(
        "Hey engine {} listening on http://127.0.0.1:{port}/v1 (models: {})",
        info.version,
        e.settings().models_dir().display()
    ));
    tokio::spawn(idle_loop(e.clone(), auto_exit));
    tokio::spawn(ntfs::watch(e.clone()));
    tokio::spawn(net::watch(e.clone()));
    e.downloads.resume_all(&e);
    let app = gateway::router(e.clone());
    let e2 = e.clone();
    let stop = async move {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = e2.shutdown.notified() => {}
        }
    };
    // Connect info lets the key check tell other PCs from this one (LAN access).
    let served = axum::serve(
        listener,
        app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .with_graceful_shutdown(stop)
    .await;
    e.stopping.store(true, Ordering::SeqCst);
    log("Stopping: unloading models");
    let _ = tokio::time::timeout(Duration::from_secs(SAVE_SECS + 10), e.unload_all()).await;
    e.images.stop().await;
    e.meaning.stop().await;
    sup.stop().await;
    let _ = std::fs::remove_file(paths::engine_file());
    log("Engine stopped");
    if served.is_err() { 1 } else { 0 }
}

#[cfg(test)]
mod port_tests {
    use super::listen;

    #[tokio::test]
    async fn a_taken_port_gives_the_next_free_one() {
        let hold = || std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = |l: &std::net::TcpListener| l.local_addr().unwrap().port();
        let (a, b, c) = (hold(), hold(), hold());
        let (pa, pb, pc) = (port(&a), port(&b), port(&c));
        assert!(crate::win::port_user(pa).is_some_and(|n| n.starts_with("hey")));
        drop(c);
        assert_eq!(crate::win::port_user(pc), None);
        // The wanted and the first spare port are taken, the second spare one is free.
        let got = listen(pa, false, &[pb, pc]).await.unwrap();
        assert_eq!(got.local_addr().unwrap().port(), pc);
        // All are taken: any port of Windows.
        let any = listen(pa, false, &[pb, pc]).await.unwrap();
        let any = any.local_addr().unwrap().port();
        assert!(any != 0 && ![pa, pb, pc].contains(&any));
    }
}
