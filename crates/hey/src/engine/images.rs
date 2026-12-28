//! Image generation (PLAN 15.2). Hey starts stable-diffusion.cpp `sd-server` on the first picture,
//! on a random local port with a secret key, and stops it after the idle time. Only the engine talks to it.
//! Each picture is a native sd-server job; one task per job follows it, saves the PNGs and keeps the progress.
use super::validate::ApiError;
use super::{Engine, log, random_key, unix_now};
use crate::win::Job;
use hey_core::settings::{Settings, parse_size};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::process::{Child, Command};

/// The gate name image jobs hold, so a picture waits for a chat answer and the reverse (one CPU).
pub const GATE: &str = "image";
const EXTS: &[&str] = &["gguf", "safetensors"];

/// Image model files in `dir` (name, bytes), sorted by name. Unfinished downloads are skipped.
pub fn installed(dir: &Path) -> Vec<(String, u64)> {
    let mut out: Vec<(String, u64)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|f| {
            let p = f.path();
            let ext = p.extension()?.to_string_lossy().to_ascii_lowercase();
            (p.is_file() && EXTS.contains(&ext.as_str())).then(|| {
                (
                    f.file_name().to_string_lossy().into_owned(),
                    f.metadata().map_or(0, |m| m.len()),
                )
            })
        })
        .collect();
    out.sort();
    out
}

/// RAM sd-server needs for a model file. Measured (TASK-063): SD-Turbo q8 (2.0 GB file) peaks at 2.4 GB with TAESD.
pub fn ram_needed(file_bytes: u64) -> u64 {
    // shortcut: one rule for all SD models, from SD-Turbo q8 at 512x512; measure again for bigger sizes or SDXL.
    file_bytes + 1_000_000_000
}

/// TAESD, the tiny decoder: `<image models>\taesd\*.safetensors`. It made a picture 72 s -> 22 s on this
/// PC with the same look (TASK-063), so Hey uses it whenever it is there.
pub fn taesd(dir: &Path) -> Option<PathBuf> {
    installed(&dir.join("taesd"))
        .first()
        .map(|(n, _)| dir.join("taesd").join(n))
}

/// sd-server's stage name in plain words. With 1 step, the drawing itself shows as "preparing".
pub fn stage_words(stage: &str) -> &'static str {
    match stage {
        "queued" | "waiting" => "waiting",
        "loading" => "loading the image model",
        "vae_decode" | "encoding" | "upscaling" => "finishing",
        _ => "drawing",
    }
}

/// A picture request after the defaults from settings are filled in.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Ask {
    pub prompt: String,
    pub negative: String,
    pub width: u32,
    pub height: u32,
    pub steps: u32,
    pub seed: u32,
    pub n: u32,
    pub model: String,
}

impl Ask {
    /// Checks a request body (`prompt`, `size`, `n`, `steps`, `seed`, `negative_prompt`) against the settings.
    pub fn from_body(
        b: &Value,
        s: &Settings,
        dir_models: &[(String, u64)],
    ) -> Result<Ask, ApiError> {
        let prompt = b["prompt"].as_str().unwrap_or_default().trim().to_string();
        if prompt.is_empty() {
            return Err(ApiError::new(400, "invalid_value", "prompt is required.").param("prompt"));
        }
        let size = b["size"].as_str().unwrap_or(&s.image_size);
        let (width, height) =
            parse_size(size).map_err(|m| ApiError::new(400, "invalid_size", m).param("size"))?;
        let int = |k: &str, min: u64, max: u64| -> Result<Option<u64>, ApiError> {
            match &b[k] {
                Value::Null => Ok(None),
                v => v
                    .as_u64()
                    .filter(|n| (min..=max).contains(n))
                    .map(Some)
                    .ok_or_else(|| {
                        ApiError::new(
                            400,
                            "invalid_value",
                            format!("{k} must be a whole number from {min} to {max}."),
                        )
                        .param(k)
                    }),
            }
        };
        let n = int("n", 1, 4)?.unwrap_or(1) as u32;
        let steps = int("steps", 1, 50)?.map_or(s.image_steps, |v| v as u32);
        let seed = match int("seed", 0, u32::MAX as u64)? {
            Some(v) => v as u32,
            None => s.image_seed.unwrap_or_else(random_seed),
        };
        let want = b["model"]
            .as_str()
            .filter(|m| !m.is_empty() && !m.starts_with("dall-e") && !m.starts_with("gpt-image"));
        let model = pick_model(want.or(s.image_model.as_deref()), dir_models)?;
        Ok(Ask {
            prompt,
            negative: b["negative_prompt"]
                .as_str()
                .map(String::from)
                .or_else(|| s.image_negative.clone())
                .unwrap_or_default(),
            width,
            height,
            steps: if steps == 0 { 1 } else { steps }, // 0 = the model default; SD-Turbo is made for 1 step
            seed,
            n,
            model,
        })
    }

    /// The native sd-server job body (examples/server/api.md, POST /sdcpp/v1/img_gen).
    /// SD-Turbo recipe: euler, discrete, CFG off (scale 1).
    pub fn job_body(&self) -> Value {
        json!({
            "prompt": self.prompt,
            "negative_prompt": self.negative,
            "width": self.width,
            "height": self.height,
            "seed": self.seed,
            "batch_count": self.n,
            "sample_params": {
                "sample_method": "euler",
                "scheduler": "discrete",
                "sample_steps": self.steps,
                "guidance": {"txt_cfg": 1.0}
            },
            "output_format": "png"
        })
    }
}

fn random_seed() -> u32 {
    let mut b = [0u8; 4];
    getrandom::fill(&mut b).expect("system random source");
    u32::from_le_bytes(b)
}

fn pick_model(want: Option<&str>, have: &[(String, u64)]) -> Result<String, ApiError> {
    let names: Vec<&str> = have.iter().map(|(n, _)| n.as_str()).collect();
    match want {
        // The file name, the name without its extension, or one file whose name contains it ("sd-turbo").
        Some(w) => {
            let key = |s: &str| s.to_lowercase().chars().filter(char::is_ascii_alphanumeric).collect::<String>();
            let stem = |n: &str| n.rsplit_once('.').map_or(n, |x| x.0).to_string();
            let exact = names.iter().find(|n| n.eq_ignore_ascii_case(w) || stem(n).eq_ignore_ascii_case(w));
            let part: Vec<&&str> = names.iter().filter(|n| !key(w).is_empty() && key(n).contains(&key(w))).collect();
            exact.or((part.len() == 1).then(|| part[0])).map(|n| n.to_string())
        }
        .ok_or_else(|| {
            ApiError::new(404, "image_model_not_installed", format!("Image model '{w}' is not installed. Installed: {}.", if names.is_empty() { "none".into() } else { names.join(", ") })).param("model")
        }),
        None => names.first().map(|n| n.to_string()).ok_or_else(|| {
            ApiError::new(404, "image_model_not_installed", "No image model is installed. Get one on the Models page (Image models), or put a .gguf in the image models folder.")
        }),
    }
}

/// A picture job as clients see it (`GET /hey/images/{id}`).
#[derive(Debug, Clone, Serialize)]
pub struct JobView {
    pub id: String,
    /// queued, generating, completed, failed, cancelled
    pub status: String,
    pub ask: Ask,
    /// sd-server's progress object (stage, completed, total, unit, elapsed_ms).
    pub progress: Value,
    /// Saved PNG paths, when completed.
    pub files: Vec<String>,
    pub error: Option<String>,
    pub created: u64,
    pub seconds: Option<f64>,
}

impl JobView {
    pub fn done(&self) -> bool {
        matches!(self.status.as_str(), "completed" | "failed" | "cancelled")
    }
}

struct Running {
    /// None = a test's fake sd-server (`Images::fake`).
    child: Option<Child>,
    _job: Option<Job>,
    url: String,
    model: String,
    /// It was started for the graphics card.
    card: bool,
}

pub struct Images {
    run: tokio::sync::Mutex<Option<Running>>,
    key: String,
    pub jobs: Mutex<HashMap<String, JobView>>,
    fake: Option<String>,
    /// A picture failed on the graphics card: the processor makes the pictures until Hey starts again.
    no_card: AtomicBool,
    /// Tests: the fake sd-server counts as running on a card.
    #[doc(hidden)]
    pub fake_card: AtomicBool,
}

impl Default for Images {
    fn default() -> Self {
        Images {
            run: tokio::sync::Mutex::new(None),
            key: random_key(),
            jobs: Mutex::new(HashMap::new()),
            fake: None,
            no_card: AtomicBool::new(false),
            fake_card: AtomicBool::new(false),
        }
    }
}

impl Images {
    /// Tests: "start" means using the fake sd-server at `url` with `key`.
    #[doc(hidden)]
    pub fn fake(url: &str, key: &str) -> Images {
        Images {
            key: key.into(),
            fake: Some(url.into()),
            ..Images::default()
        }
    }
}

/// The first dedicated card in `sd-server -v --list-devices`, as a `--backend` name ("vulkan1").
/// Built-in graphics (`uma: 1`) never: the chat engine has the same rule (supervisor.rs).
fn card_device(out: &str) -> Option<String> {
    // "ggml_vulkan: 1 = Quadro M1200 (NVIDIA) | uma: 0 | rebar: 0 | ..."
    out.lines()
        .filter(|l| l.contains("| uma: 0 |"))
        .find_map(|l| {
            l.split_once("ggml_vulkan: ")?
                .1
                .split_once(" = ")?
                .0
                .parse::<u32>()
                .ok()
        })
        .map(|n| format!("vulkan{n}"))
}

/// Runs in its own process with a time limit, so a bad graphics driver cannot stop a picture.
/// None also for a processor-only build of sd-server (an older engine download).
async fn find_card(exe: &Path) -> Option<String> {
    let run = Command::new(exe)
        .args(["-v", "--list-devices"])
        .stdin(std::process::Stdio::null())
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .kill_on_drop(true)
        .output();
    let o = tokio::time::timeout(Duration::from_secs(15), run)
        .await
        .ok()?
        .ok()?;
    card_device(&format!(
        "{}\n{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    ))
}

/// "a red fox in snow" -> "a-red-fox-in-snow" (at most 6 words), for file names.
pub fn slug(prompt: &str) -> String {
    let s: Vec<String> = prompt
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .take(6)
        .map(|w| w.to_lowercase())
        .collect();
    if s.is_empty() {
        "image".into()
    } else {
        s.join("-")
    }
}

impl Images {
    pub async fn running(&self) -> bool {
        let mut r = self.run.lock().await;
        // A crashed sd-server counts as stopped; the next picture starts it again.
        if let Some(x) = r.as_mut()
            && x.child
                .as_mut()
                .is_some_and(|c| !matches!(c.try_wait(), Ok(None)))
        {
            log("sd-server had stopped; it starts again with the next picture.");
            *r = None;
        }
        r.is_some()
    }

    pub async fn stop(&self) {
        if let Some(mut x) = self.run.lock().await.take() {
            if let Some(c) = x.child.as_mut() {
                let _ = c.kill().await;
            }
            log(&format!(
                "Image model {} unloaded (sd-server stopped)",
                x.model
            ));
        }
    }

    /// The running model file name, if any.
    pub async fn loaded(&self) -> Option<String> {
        if !self.running().await {
            return None;
        }
        self.run.lock().await.as_ref().map(|x| x.model.clone())
    }

    /// sd-server is running on the graphics card.
    pub async fn on_card(&self) -> bool {
        self.running().await && self.run.lock().await.as_ref().is_some_and(|x| x.card)
    }

    pub fn busy(&self) -> bool {
        self.jobs.lock().unwrap().values().any(|j| !j.done())
    }

    /// The updater's test (PLAN 9): one small picture, not saved.
    pub async fn try_picture(&self, e: &Arc<Engine>, model: &str) -> Result<(), String> {
        let ask = Ask::from_body(
            &json!({"prompt": "a red ball", "size": "256x256", "steps": 1, "n": 1, "model": model}),
            &e.settings(),
            &installed(&e.settings().image_models_dir()),
        )
        .map_err(|x| x.message)?;
        let url = self.url(e, model).await.map_err(|x| x.message)?;
        let call = |r: reqwest::RequestBuilder| async {
            let r = r.bearer_auth(&self.key).timeout(Duration::from_secs(30));
            let r = r.send().await.map_err(|_| "sd-server is not reachable")?;
            r.json::<Value>()
                .await
                .map_err(|_| "sd-server sent a bad answer")
        };
        let v = call(
            e.http
                .post(format!("{url}/sdcpp/v1/img_gen"))
                .json(&ask.job_body()),
        )
        .await?;
        let id = v["id"]
            .as_str()
            .ok_or("sd-server refused the test picture")?;
        for _ in 0..600 {
            tokio::time::sleep(Duration::from_millis(500)).await;
            let v = call(e.http.get(format!("{url}/sdcpp/v1/jobs/{id}"))).await?;
            match v["status"].as_str() {
                Some("completed")
                    if v["result"]["images"]
                        .as_array()
                        .is_some_and(|a| !a.is_empty()) =>
                {
                    return Ok(());
                }
                Some("queued" | "generating") => {}
                _ => {
                    return Err(format!(
                        "the test picture failed: {}",
                        v["error"]["message"]
                    ));
                }
            }
        }
        Err("the test picture took more than 5 minutes".into())
    }

    /// Pictures have their own switch (`gpu_images`). Automatic: a dedicated card with 4 GB or more.
    fn want_card(&self, e: &Engine) -> bool {
        let on = match self.fake {
            Some(_) => self.fake_card.load(Ordering::SeqCst),
            None => match (e.settings().gpu_images, &*e.card.lock().unwrap()) {
                (Some(false), _) | (_, None) => false,
                (Some(true), Some(_)) => true,
                (None, Some((_, good))) => *good,
            },
        };
        on && !self.no_card.load(Ordering::SeqCst)
    }

    async fn url(&self, e: &Arc<Engine>, model: &str) -> Result<String, ApiError> {
        let mut r = self.run.lock().await;
        let card = self.want_card(e);
        if let Some(x) = r.as_mut() {
            let alive = x
                .child
                .as_mut()
                .is_none_or(|c| matches!(c.try_wait(), Ok(None)));
            if alive && x.model == model && x.card == card {
                return Ok(x.url.clone());
            }
            if let Some(c) = x.child.as_mut() {
                let _ = c.kill().await;
            }
            *r = None;
        }
        if let Some(url) = &self.fake {
            *r = Some(Running {
                child: None,
                _job: None,
                url: url.clone(),
                model: model.to_string(),
                card,
            });
            return Ok(url.clone());
        }
        let x = match self.spawn(e, model, card).await {
            Err(m) if card => {
                self.card_failed(&m);
                self.spawn(e, model, false).await
            }
            x => x,
        }
        .map_err(|m| ApiError::new(502, "engine_error", m))?;
        let url = x.url.clone();
        *r = Some(x);
        Ok(url)
    }

    fn card_failed(&self, why: &str) {
        self.no_card.store(true, Ordering::SeqCst);
        log(&format!(
            "Pictures: the graphics card failed ({why}). The processor makes the pictures until Hey starts again."
        ));
    }

    async fn spawn(&self, e: &Arc<Engine>, model: &str, card: bool) -> Result<Running, String> {
        let s = e.settings();
        let exe = e.engine_dir("sd").join("sd-server.exe");
        if !exe.is_file() {
            return Err(format!(
                "sd-server.exe was not found at {}. Set the folder: hey config set sd_dir <folder>",
                exe.display()
            ));
        }
        let port = super::supervisor::free_port()?;
        let rt = hey_core::paths::runtime_dir();
        // The key goes in a file (sd-server has no environment variable for it), never on the command line.
        let key_file = rt.join("sd-key.txt");
        std::fs::write(&key_file, &self.key)
            .map_err(|err| format!("Cannot write {}: {err}", key_file.display()))?;
        let dir = s.image_models_dir();
        // All logical CPUs: 8 threads made a picture 88 s -> 72 s here, unlike llama-server (TASK-063).
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
        let device = if card { find_card(&exe).await } else { None };
        if card && device.is_none() {
            self.no_card.store(true, Ordering::SeqCst); // do not look again for each picture
            log(
                "Pictures: this sd-server build found no graphics card; the processor does the work.",
            );
        }
        let mut cmd = Command::new(&exe);
        if device.is_none() {
            // Without both, the card build picks a card by itself (measured, TASK-212).
            cmd.env("GGML_VK_VISIBLE_DEVICES", "");
        }
        cmd.args(["--backend", device.as_deref().unwrap_or("cpu")]);
        cmd.args([
            "--listen-ip",
            "127.0.0.1",
            "--listen-port",
            &port.to_string(),
            "--no-media-view",
            "-t",
            &threads.to_string(),
        ])
        .arg("--model-dir")
        .arg(&dir)
        .arg("-m")
        .arg(dir.join(model))
        .arg("--api-key-file")
        .arg(&key_file)
        .arg("--output-dir")
        .arg(rt.join("sd-output"))
        .args(
            taesd(&dir)
                .map(|t| vec![std::ffi::OsString::from("--taesd"), t.into_os_string()])
                .unwrap_or_default(),
        )
        .current_dir(&rt)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .kill_on_drop(true);
        let mut child = cmd
            .spawn()
            .map_err(|err| format!("Cannot start {}: {err}", exe.display()))?;
        let job = super::supervisor::watch(&mut child, e, "sd-server", "sd.log");
        let url = format!("http://127.0.0.1:{port}");
        let result = async {
            for _ in 0..240 {
                if let Ok(r) = e
                    .http
                    .get(format!("{url}/sdcpp/v1/capabilities"))
                    .bearer_auth(&self.key)
                    .timeout(Duration::from_secs(2))
                    .send()
                    .await
                    && r.status().is_success()
                {
                    return Ok(());
                }
                if let Ok(Some(st)) = child.try_wait() {
                    return Err(format!(
                        "sd-server stopped at start ({st}). Last log line: {}",
                        e.last_log_line()
                    ));
                }
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
            Err(format!(
                "sd-server did not answer in 60 s. Last log line: {}",
                e.last_log_line()
            ))
        }
        .await;
        let _ = std::fs::remove_file(&key_file);
        result?;
        log(&format!(
            "Image model {model} ready (sd-server on port {port}, {})",
            device.as_deref().unwrap_or("processor")
        ));
        Ok(Running {
            child: Some(child),
            _job: job,
            url,
            model: model.to_string(),
            card: device.is_some(),
        })
    }

    /// Starts a picture job and returns its id. The RAM check runs when sd-server is not running yet.
    pub async fn submit(
        self: &Arc<Self>,
        e: &Arc<Engine>,
        ask: Ask,
        load_anyway: bool,
    ) -> Result<String, ApiError> {
        let s = e.settings();
        if self.loaded().await.as_deref() != Some(ask.model.as_str())
            && !(load_anyway || s.load_anyway)
        {
            let bytes = installed(&s.image_models_dir())
                .into_iter()
                .find(|(n, _)| *n == ask.model)
                .map_or(0, |m| m.1);
            let need = ram_needed(bytes);
            let (_, free) = crate::win::ram();
            if need > free {
                let gb = |b: u64| format!("{:.1}", b as f64 / 1e9);
                return Err(ApiError::new(
                    507,
                    "insufficient_memory",
                    format!(
                        "Image model '{}' needs about {} GB free RAM, {} GB free. Unload the chat model, close apps, or turn on load_anyway.",
                        ask.model,
                        gb(need),
                        gb(free)
                    ),
                ));
            }
        }
        let (url, id, card) = self.post_job(e, &ask).await?;
        self.jobs.lock().unwrap().insert(
            id.clone(),
            JobView {
                id: id.clone(),
                status: "queued".into(),
                ask,
                progress: Value::Null,
                files: vec![],
                error: None,
                created: unix_now(),
                seconds: None,
            },
        );
        tokio::spawn(follow(self.clone(), e.clone(), url, id.clone(), card));
        Ok(id)
    }

    /// Starts sd-server when needed and gives it the job: (server address, sd-server's job id, on the card).
    async fn post_job(
        &self,
        e: &Arc<Engine>,
        ask: &Ask,
    ) -> Result<(String, String, bool), ApiError> {
        let url = self.url(e, &ask.model).await?;
        let card = self
            .run
            .lock()
            .await
            .as_ref()
            .is_some_and(|x| x.card && x.url == url);
        let r = e
            .http
            .post(format!("{url}/sdcpp/v1/img_gen"))
            .bearer_auth(&self.key)
            .json(&ask.job_body())
            .timeout(Duration::from_secs(30))
            .send()
            .await
            .map_err(|_| ApiError::new(502, "engine_error", "sd-server is not reachable"))?;
        let status = r.status().as_u16();
        let v: Value = r.json().await.unwrap_or_default();
        if status != 202 {
            let msg = v["error"]["message"]
                .as_str()
                .or(v["error"].as_str())
                .unwrap_or("no message")
                .to_string();
            return Err(ApiError::new(
                if status == 400 { 400 } else { 502 },
                "image_failed",
                format!("sd-server refused the picture ({status}): {msg}"),
            ));
        }
        Ok((url, v["id"].as_str().unwrap_or_default().to_string(), card))
    }

    pub fn view(&self, id: &str) -> Option<JobView> {
        self.jobs.lock().unwrap().get(id).cloned()
    }

    /// Asks sd-server to cancel. It only stops at its next checkpoint (18 s later once, TASK-063),
    /// so after 3 s Hey stops sd-server itself; it starts again in about 1 s for the next picture.
    pub async fn cancel(self: &Arc<Self>, e: &Engine, id: &str) -> Result<(), ApiError> {
        if self.view(id).is_none() {
            return Err(ApiError::new(
                404,
                "not_found",
                format!("No picture job '{id}'."),
            ));
        }
        let url = self.run.lock().await.as_ref().map(|x| x.url.clone());
        if let Some(url) = url {
            let _ = e
                .http
                .post(format!("{url}/sdcpp/v1/jobs/{id}/cancel"))
                .bearer_auth(&self.key)
                .timeout(Duration::from_secs(5))
                .send()
                .await;
        }
        let (im, id) = (self.clone(), id.to_string());
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(3)).await;
            if im.view(&id).is_some_and(|j| !j.done()) {
                im.stop().await;
                if let Some(j) = im.jobs.lock().unwrap().get_mut(&id) {
                    j.status = "cancelled".into();
                    j.error = Some("Cancelled.".into());
                }
            }
        });
        Ok(())
    }

    /// Waits until the job ends (the OpenAI route). Dropping the future (client gone) cancels the job.
    pub async fn wait(self: &Arc<Self>, e: &Arc<Engine>, id: &str) -> JobView {
        struct CancelOnDrop(Arc<Images>, Arc<Engine>, String, bool);
        impl Drop for CancelOnDrop {
            fn drop(&mut self) {
                if !self.3 {
                    let (im, e, id) = (self.0.clone(), self.1.clone(), self.2.clone());
                    tokio::spawn(async move {
                        let _ = im.cancel(&e, &id).await;
                    });
                }
            }
        }
        let mut guard = CancelOnDrop(self.clone(), e.clone(), id.to_string(), false);
        loop {
            if let Some(v) = self.view(id).filter(JobView::done) {
                guard.3 = true;
                return v;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }
}

/// Follows one sd-server job until it ends: keeps the progress, saves the PNGs, holds the gate.
/// `id` stays the job's name for the client; `sid` is sd-server's id, new after a retry on the processor.
/// `card`: the job went to an sd-server on the graphics card. Known from the start, because a dead
/// sd-server is forgotten by `running()` before this task sees the failure.
async fn follow(im: Arc<Images>, e: Arc<Engine>, mut url: String, id: String, mut card: bool) {
    let _ticket = e.gate.enter(GATE, Duration::from_secs(1), |_| {}).await;
    let started = std::time::Instant::now();
    let mut misses = 0;
    let mut sid = id.clone();
    loop {
        tokio::time::sleep(Duration::from_millis(300)).await;
        let got = e
            .http
            .get(format!("{url}/sdcpp/v1/jobs/{sid}"))
            .bearer_auth(&im.key)
            .timeout(Duration::from_secs(10))
            .send()
            .await;
        let v: Value = match got {
            Ok(r) if r.status().is_success() => r.json().await.unwrap_or_default(),
            _ => {
                misses += 1;
                if misses < 10 {
                    continue;
                }
                Value::Null
            }
        };
        if im.view(&id).is_none_or(|j| j.done()) {
            return; // cancelled by stopping sd-server
        }
        let status = v["status"].as_str().unwrap_or("failed").to_string();
        // A failed picture on the graphics card (driver fault, card memory full): once more on the processor.
        // shortcut: any failure on the card counts as a card fault, upgrade when sd-server names the cause.
        if status == "failed" && card {
            im.card_failed(
                v["error"]["message"]
                    .as_str()
                    .unwrap_or("sd-server stopped answering"),
            );
            // Only this job's server: another job's retry may already run on a new one.
            if im.run.lock().await.as_ref().is_some_and(|x| x.url == url) {
                im.stop().await;
            }
            let ask = im.view(&id).map(|j| j.ask).unwrap();
            if let Ok((u, s, c)) = im.post_job(&e, &ask).await {
                (url, sid, card, misses) = (u, s, c, 0);
                continue;
            }
        }
        let mut files = vec![];
        let mut error = (status == "failed" || status == "cancelled").then(|| {
            v["error"]["message"]
                .as_str()
                .unwrap_or("sd-server stopped answering")
                .to_string()
        });
        if status == "completed" {
            let ask = im.view(&id).map(|j| j.ask).unwrap();
            match save(&e.settings().images_dir(), &ask, &v["result"]["images"]) {
                Ok(f) => files = f,
                Err(m) => error = Some(m),
            }
        }
        let mut jobs = im.jobs.lock().unwrap();
        let Some(j) = jobs.get_mut(&id) else { return };
        j.progress = v["progress"].clone();
        j.status = if error.is_some() && status == "completed" {
            "failed".into()
        } else {
            status
        };
        j.files = files;
        j.error = error;
        if j.done() {
            j.seconds = Some((started.elapsed().as_secs_f64() * 10.0).round() / 10.0);
            if let Some(m) = &j.error {
                log(&format!("Picture {id}: {}: {m}", j.status));
            }
            // Keep the last 50 jobs; the files stay on disk.
            if jobs.len() > 50 {
                let mut old: Vec<(u64, String)> = jobs
                    .values()
                    .filter(|j| j.done())
                    .map(|j| (j.created, j.id.clone()))
                    .collect();
                old.sort();
                for (_, k) in old.into_iter().take(jobs.len() - 50) {
                    jobs.remove(&k);
                }
            }
            return;
        }
    }
}

/// Writes the base64 PNGs as `<time>-<slug>-<seed>[-<i>].png` in `dir`.
fn save(dir: &Path, ask: &Ask, images: &Value) -> Result<Vec<String>, String> {
    std::fs::create_dir_all(dir)
        .map_err(|err| format!("Cannot create {}: {err}", dir.display()))?;
    let stamp = crate::win::stamp();
    let list = images.as_array().cloned().unwrap_or_default();
    if list.is_empty() {
        return Err("sd-server sent no image".into());
    }
    let mut out = vec![];
    for (i, img) in list.iter().enumerate() {
        let b64 = img["b64_json"].as_str().unwrap_or_default();
        let bytes = crate::attach::unbase64(b64)
            .filter(|b| !b.is_empty())
            .ok_or("sd-server sent a broken image")?;
        let tail = if list.len() > 1 {
            format!("-{}", i + 1)
        } else {
            String::new()
        };
        let p: PathBuf = dir.join(format!(
            "{stamp}-{}-{}{tail}.png",
            slug(&ask.prompt),
            ask.seed
        ));
        std::fs::write(&p, bytes).map_err(|err| format!("Cannot write {}: {err}", p.display()))?;
        out.push(p.to_string_lossy().into_owned());
    }
    Ok(out)
}

// ---- HTTP routes (registered in gateway::router) ----

use axum::extract::{Path as UrlPath, State};
use axum::response::{IntoResponse, Response};
use axum::{Json, body::Bytes, http::HeaderMap};

type E = State<Arc<Engine>>;

fn body_json(b: &Bytes) -> Result<Value, ApiError> {
    serde_json::from_slice(b)
        .map_err(|_| ApiError::new(400, "invalid_json", "The body is not valid JSON."))
}

async fn start(e: &Arc<Engine>, v: &Value) -> Result<String, ApiError> {
    let s = e.settings();
    let ask = Ask::from_body(v, &s, &installed(&s.image_models_dir()))?;
    if e.update.testing.lock().unwrap().is_some() {
        return Err(ApiError::new(
            409,
            "engine_busy",
            "Hey tests a new engine build now. Try again in a minute.",
        ));
    }
    super::prefix::yield_to(e).await;
    e.gate.touch();
    e.images
        .submit(e, ask, v["hey_load_anyway"] == Value::Bool(true))
        .await
}

/// `POST /hey/images`: starts a picture, returns `{id}`. Poll `GET /hey/images/{id}`.
pub async fn create(State(e): E, b: Bytes) -> Response {
    let r = async { start(&e, &body_json(&b)?).await }.await;
    match r {
        Ok(id) => (axum::http::StatusCode::ACCEPTED, Json(json!({"id": id}))).into_response(),
        Err(err) => err.into_response(),
    }
}

pub async fn job(State(e): E, UrlPath(id): UrlPath<String>) -> Response {
    match e.images.view(&id) {
        Some(v) => Json(v).into_response(),
        None => ApiError::new(404, "not_found", format!("No picture job '{id}'.")).into_response(),
    }
}

pub async fn cancel(State(e): E, UrlPath(id): UrlPath<String>) -> Response {
    match e.images.cancel(&e, &id).await {
        Ok(()) => Json(json!({"cancel_requested": true})).into_response(),
        Err(err) => err.into_response(),
    }
}

/// `GET /hey/images/file/{name}`: a saved picture (the OpenAI `url` answer points here).
pub async fn file(State(e): E, UrlPath(name): UrlPath<String>) -> Response {
    let ok = name.ends_with(".png") && !name.contains(['/', '\\', ':']) && !name.contains("..");
    match std::fs::read(e.settings().images_dir().join(&name))
        .ok()
        .filter(|_| ok)
    {
        Some(bytes) => ([(axum::http::header::CONTENT_TYPE, "image/png")], bytes).into_response(),
        None => ApiError::new(404, "not_found", format!("No picture '{name}'.")).into_response(),
    }
}

/// `POST /v1/images/generations` (OpenAI shape). Waits for the picture; a closed connection cancels it.
pub async fn generations(State(e): E, h: HeaderMap, b: Bytes) -> Response {
    let r = async {
        let v = body_json(&b)?;
        let format = v["response_format"].as_str().unwrap_or("b64_json");
        if format != "b64_json" && format != "url" {
            return Err(ApiError::new(400, "invalid_value", "response_format must be b64_json or url.").param("response_format"));
        }
        let id = start(&e, &v).await?;
        let done = e.images.wait(&e, &id).await;
        if done.status != "completed" {
            let code = if done.status == "cancelled" { "cancelled" } else { "image_failed" };
            return Err(ApiError::new(500, code, done.error.unwrap_or_else(|| "The picture failed.".into())));
        }
        let host = h.get("host").and_then(|x| x.to_str().ok()).map_or_else(|| format!("127.0.0.1:{}", e.port), String::from);
        let data: Vec<Value> = done
            .files
            .iter()
            .map(|f| {
                let p = std::path::Path::new(f);
                if format == "url" {
                    json!({"url": format!("http://{host}/hey/images/file/{}", p.file_name().unwrap_or_default().to_string_lossy()), "revised_prompt": done.ask.prompt})
                } else {
                    json!({"b64_json": crate::attach::base64(&std::fs::read(p).unwrap_or_default()), "revised_prompt": done.ask.prompt})
                }
            })
            .collect();
        Ok(json!({"created": done.created, "data": data, "output_format": "png", "hey": {"seed": done.ask.seed, "steps": done.ask.steps, "model": done.ask.model, "seconds": done.seconds}}))
    }
    .await;
    match r {
        Ok(v) => Json(v).into_response(),
        Err(err) => err.into_response(),
    }
}

/// Image models for `GET /v1/models` (`type: "image"`).
pub async fn model_list(e: &Engine) -> Vec<Value> {
    let s = e.settings();
    let loaded = e.images.loaded().await;
    let first = installed(&s.image_models_dir())
        .first()
        .map(|m| m.0.clone());
    let default = s.image_model.clone().or(first);
    installed(&s.image_models_dir())
        .into_iter()
        .map(|(name, size)| json!({
            "id": name, "object": "model", "owned_by": "local", "type": "image",
            "size_bytes": size,
            "status": {"value": if loaded.as_deref() == Some(name.as_str()) { "loaded" } else { "unloaded" }},
            "default": default.as_deref() == Some(name.as_str()),
        }))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn have() -> Vec<(String, u64)> {
        vec![("sd_turbo.gguf".into(), 2_000_000_000)]
    }

    #[test]
    fn only_a_dedicated_card_is_picked_for_pictures() {
        // Lines of `sd-server -v --list-devices` (Lenovo P51, 2026-12-28).
        let intel = "ggml_vulkan: 0 = Intel(R) HD Graphics 630 (Intel Corporation) | uma: 1 | rebar: 1 | fp16: 1\n";
        let quadro = "ggml_vulkan: 1 = Quadro M1200 (NVIDIA) | uma: 0 | rebar: 0 | fp16: 0\r\n";
        let list = "Vulkan0\tIntel(R) HD Graphics 630\nVulkan1\tQuadro M1200\nCPU\tIntel(R) Core(TM) i7-7700HQ\n";
        assert_eq!(
            card_device(&format!("{intel}{quadro}{list}")).as_deref(),
            Some("vulkan1")
        );
        assert_eq!(card_device(&format!("{intel}{list}")), None);
        // The processor-only build.
        assert_eq!(
            card_device("CPU\tIntel(R) Core(TM) i7-7700HQ CPU @ 2.80GHz\n"),
            None
        );
    }

    #[test]
    fn a_request_gets_the_settings_defaults_and_clear_errors() {
        let s = Settings {
            image_seed: Some(7),
            ..Default::default()
        };
        let a = Ask::from_body(&json!({"prompt": " a red fox "}), &s, &have()).unwrap();
        assert_eq!(
            (a.prompt.as_str(), a.width, a.height, a.steps, a.seed, a.n),
            ("a red fox", 512, 512, 1, 7, 1)
        );
        assert_eq!(a.model, "sd_turbo.gguf");
        let b = a.job_body();
        assert_eq!(b["sample_params"]["sample_steps"], 1);
        assert_eq!(b["sample_params"]["guidance"]["txt_cfg"], 1.0);
        assert_eq!(b["batch_count"], 1);

        let a = Ask::from_body(&json!({"prompt": "x", "size": "768x512", "n": 2, "steps": 4, "seed": 9, "model": "dall-e-3"}), &s, &have()).unwrap();
        assert_eq!(
            (a.width, a.height, a.n, a.steps, a.seed),
            (768, 512, 2, 4, 9)
        );

        let err = |b: Value, h: &[(String, u64)]| Ask::from_body(&b, &s, h).unwrap_err();
        assert_eq!(
            err(json!({"prompt": "x", "size": "1000x1000"}), &have()).code,
            "invalid_size"
        );
        assert_eq!(err(json!({"prompt": ""}), &have()).code, "invalid_value");
        assert_eq!(
            err(json!({"prompt": "x", "n": 9}), &have())
                .param
                .as_deref(),
            Some("n")
        );
        assert_eq!(
            err(json!({"prompt": "x"}), &[]).code,
            "image_model_not_installed"
        );
        assert_eq!(
            err(json!({"prompt": "x", "model": "sdxl.gguf"}), &have()).status,
            404
        );
        for name in ["sd_turbo.gguf", "SD_TURBO", "sd-turbo", "turbo"] {
            assert_eq!(
                Ask::from_body(&json!({"prompt": "x", "model": name}), &s, &have())
                    .unwrap()
                    .model,
                "sd_turbo.gguf",
                "{name}"
            );
        }
        let two = [
            ("sd_turbo.gguf".to_string(), 1),
            ("sdxl_turbo.gguf".to_string(), 1),
        ];
        assert_eq!(
            err(json!({"prompt": "x", "model": "turbo"}), &two).code,
            "image_model_not_installed",
            "two match: ask for the exact name"
        );
    }

    #[test]
    fn file_names_and_model_listing() {
        assert_eq!(slug("A red fox, in snow!"), "a-red-fox-in-snow");
        assert_eq!(slug("?!"), "image");
        let dir = std::env::temp_dir().join(format!("hey-img-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for f in ["b.gguf", "a.safetensors", "c.gguf.part", "notes.txt"] {
            std::fs::write(dir.join(f), b"x").unwrap();
        }
        let names: Vec<String> = installed(&dir).into_iter().map(|x| x.0).collect();
        assert_eq!(names, ["a.safetensors", "b.gguf"]);
        let saved = save(
            &dir,
            &Ask {
                prompt: "red fox".into(),
                negative: String::new(),
                width: 64,
                height: 64,
                steps: 1,
                seed: 5,
                n: 1,
                model: "b.gguf".into(),
            },
            &json!([{"b64_json": "iVBORw0K"}]),
        )
        .unwrap();
        assert!(saved[0].ends_with("-red-fox-5.png"), "{saved:?}");
        assert_eq!(std::fs::read(&saved[0]).unwrap(), b"\x89PNG\r\n");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
