//! Compare engines (PLAN 68): Hey's llama.cpp against the newest original one on this PC. Each engine runs as
//! a process of its own beside the normal one, so the chosen engine and a loaded model stay as they are.
use super::validate::ApiError;
use super::{Engine, log, supervisor, update};
use axum::Json;
use axum::extract::State;
use axum::response::{IntoResponse, Response};
use hey_core::models::Model;
use hey_core::paths;
use serde::Serialize;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::process::Command;
use tokio::sync::Notify;

type E = State<Arc<Engine>>;

/// Not the gate name of the updater: the gate lets equal names in together.
const GATE: &str = "the engine comparison";
/// The user wants at most 5 minutes; the rest is for the end of the processes.
const LIMIT: Duration = Duration::from_secs(285);
/// Rounds: each one is a run of both engines. A slow PC or a big model gets fewer.
const ROUNDS: (usize, usize) = (2, 6);
/// The last round starts so that it ends before this.
const ROUNDS_END: Duration = Duration::from_secs(240);
/// About this many seconds for each reading and each writing.
const PART_SECS: f64 = 8.0;

#[derive(Debug, Clone, Default, Serialize)]
pub struct Progress {
    /// running | done | stopped | failed
    pub state: &'static str,
    pub model: String,
    pub llama: String,
    /// Finished rounds of `total`.
    pub done: usize,
    pub total: usize,
    /// Tokens per second of each run: `[Hey, llama.cpp]`.
    pub read: [Vec<f64>; 2],
    pub write: [Vec<f64>; 2],
    /// "hey", "llama", or null = no clear difference.
    pub read_faster: Option<&'static str>,
    pub write_faster: Option<&'static str>,
    /// Hey's own code does not run here (another processor, or a graphics card does the work).
    pub equal: bool,
    pub error: Option<String>,
}

#[derive(Default)]
pub struct Compare {
    job: Mutex<Option<Progress>>,
    /// A new one per comparison, so a late Stop cannot end the next one.
    stop: Mutex<Arc<Notify>>,
}

impl Compare {
    fn set(&self, f: impl FnOnce(&mut Progress)) {
        if let Some(j) = self.job.lock().unwrap().as_mut() {
            f(j);
        }
    }

    fn running(&self) -> bool {
        (self.job.lock().unwrap().as_ref()).is_some_and(|j| j.state == "running")
    }
}

/// The middle value: one run that another app slowed down does not change it much.
fn median(v: &[f64]) -> f64 {
    let mut v = v.to_vec();
    v.sort_by(f64::total_cmp);
    match v.len() {
        0 => 0.0,
        n => (v[(n - 1) / 2] + v[n / 2]) / 2.0,
    }
}

/// The first round was up to 5 times too slow in the tests (PLAN 68), so it counts only when there is little else.
fn drop_warm_up(runs: &mut Vec<f64>) {
    if runs.len() > 2 {
        runs.remove(0);
    }
}

/// The faster engine, when the difference is bigger than what other apps can cause: it wins every round and
/// is 5 % faster in the middle, or it wins 3 of 4 rounds and is 15 % faster (one round was disturbed).
fn faster([hey, llama]: &[Vec<f64>; 2]) -> Option<&'static str> {
    let n = hey.len().min(llama.len());
    let wins = |a: &[f64], b: &[f64]| {
        let won = a.iter().zip(b).filter(|(a, b)| a > b).count();
        let need = if n > 1 && won == n { 1.05 } else { 1.15 };
        n > 0 && won * 4 >= n * 3 && median(a) >= median(b) * need
    };
    if wins(hey, llama) {
        Some("hey")
    } else if wins(llama, hey) {
        Some("llama")
    } else {
        None
    }
}

/// Tokens to read and to write in a counted run: about `PART_SECS` each on this PC with this model.
fn sizes((read, write): (f64, f64)) -> (usize, usize) {
    (
        ((read * PART_SECS / 128.0) as usize * 128).clamp(128, 1024),
        ((write * PART_SECS) as usize).clamp(16, 128),
    )
}

/// One request of `read` tokens and `write` tokens: the speeds of both.
async fn once(e: &Engine, url: &str, read: usize, write: usize) -> Result<(f64, f64), String> {
    // Token numbers, not text: the same length for every model. Every tokenizer has these.
    let prompt: Vec<usize> = (0..read).map(|i| 1000 + i * 37 % 3000).collect();
    let body = json!({"prompt": prompt, "n_predict": write, "ignore_eos": true, "cache_prompt": false,
        "temperature": 0, "stream": false});
    let r = (e.http.post(format!("{url}/completion")))
        .bearer_auth(&e.key)
        .json(&body)
        .timeout(LIMIT)
        .send()
        .await
        .map_err(|x| format!("The engine gave no answer: {x}"))?;
    let v: Value = (r.json().await).map_err(|x| format!("A bad answer: {x}"))?;
    let t = &v["timings"];
    let n = |k: &str| t[k].as_f64().unwrap_or(0.0);
    if !complete(t, read, write) {
        let why = v["error"]["message"].as_str().unwrap_or("a wrong length");
        return Err(format!("The engine could not do the test text: {why}"));
    }
    Ok((n("prompt_per_second"), n("predicted_per_second")))
}

/// A few tokens more are fine: a start token, or the end of a split letter.
fn complete(timings: &Value, read: usize, write: usize) -> bool {
    let n = |k: &str| timings[k].as_u64().unwrap_or(0) as usize;
    n("prompt_n") >= read && n("predicted_n") >= write
}

/// Starts one engine with the settings that a chat has (`Engine::preset_text`), without its caches.
async fn start_engine(
    e: &Arc<Engine>,
    dir: &Path,
    m: &Model,
) -> Result<(tokio::process::Child, Option<crate::win::Job>, String), String> {
    let exe = dir.join("llama-server.exe");
    let port = supervisor::free_port()?;
    let s = e.settings();
    let mut cmd = Command::new(&exe);
    cmd.args(["--host", "127.0.0.1", "--port", &port.to_string()])
        .args(["--no-webui", "--no-repack", "--load-mode", "mmap"])
        .args(["-np", "1", "-c", "2048", "--ctx-checkpoints", "0"])
        .args(["-t", &s.threads().to_string()])
        .args(["-tb", &s.threads_read().to_string()])
        .arg("-m")
        .arg(&m.path)
        .env("LLAMA_API_KEY", &e.key)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .kill_on_drop(true);
    if e.gpu.lock().unwrap().is_none() {
        cmd.args(["-b", "256"]).env("GGML_VK_VISIBLE_DEVICES", "");
    }
    let mut child = (cmd.spawn()).map_err(|x| format!("Cannot start {}: {x}", exe.display()))?;
    let job = supervisor::watch(&mut child, e, "the engine comparison", "compare.log");
    let url = format!("http://127.0.0.1:{port}");
    loop {
        let r = (e.http.get(format!("{url}/health")))
            .timeout(Duration::from_secs(2))
            .send()
            .await;
        if r.is_ok_and(|r| r.status().is_success()) {
            return Ok((child, job, url));
        }
        if let Ok(Some(st)) = child.try_wait() {
            return Err(format!(
                "{} stopped at start ({st}). See {}",
                exe.display(),
                paths::logs_dir().join("compare.log").display()
            ));
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

async fn measure(e: &Arc<Engine>, dirs: &[PathBuf; 2], m: &Model) -> Result<(), String> {
    let begin = Instant::now();
    let on_card = e.gpu.lock().unwrap().is_some();
    let mut size = None;
    // Both stay open: with mmap they use the same copy of the model in RAM. A graphics card has no room for two.
    let mut open = [None, None];
    let mut round = 0;
    let mut total = ROUNDS.1;
    while round < total {
        let start = Instant::now();
        // Taking turns also in who is first, so that a warm processor is no advantage.
        for who in [round % 2, 1 - round % 2] {
            if on_card {
                open[1 - who] = None;
            }
            if open[who].is_none() {
                let engine = start_engine(e, &dirs[who], m).await?;
                // This run touches the model's pages for the first time: it only gives the sizes.
                let first = once(e, &engine.2, 128, 16).await?;
                size.get_or_insert_with(|| sizes(first));
                open[who] = Some(engine);
            }
            let (Some(engine), Some((read, write))) = (&open[who], size) else {
                continue;
            };
            let (r, w) = once(e, &engine.2, read, write).await?;
            e.compare.set(|j| {
                j.read[who].push((r * 10.0).round() / 10.0);
                j.write[who].push((w * 10.0).round() / 10.0);
            });
        }
        round += 1;
        if round > 1 || on_card {
            // The first round also has the start of both engines, so the second one tells the time.
            let left = ROUNDS_END.saturating_sub(begin.elapsed()).as_secs_f64();
            let more = (left / start.elapsed().as_secs_f64()) as usize;
            total = (round + more).clamp(ROUNDS.0, ROUNDS.1);
        }
        e.compare.set(|j| (j.done, j.total) = (round, total));
    }
    Ok(())
}

/// The folders of both engines and the build number of the second one.
fn engines(e: &Engine) -> Result<([PathBuf; 2], String), String> {
    if e.settings().llama_dir.is_some() {
        return Err("The engine folder is set by hand. Set it to none to compare: hey config set llama_dir none".into());
    }
    let hey = paths::default_llama_dir();
    let (tag, dir) = update::newest_original(&hey)?;
    Ok(([hey, dir], tag))
}

/// `GET /hey/engine/compare`: the comparison that runs, or the last one, or null.
pub async fn info(State(e): E) -> Response {
    Json(json!(*e.compare.job.lock().unwrap())).into_response()
}

/// `POST /hey/engine/compare/stop`
pub async fn stop(State(e): E) -> Response {
    if e.compare.running() {
        e.compare.stop.lock().unwrap().notify_one();
    }
    info(State(e)).await
}

/// `POST /hey/engine/compare`: starts it, with the loaded model, else the smallest one.
pub async fn start(State(e): E) -> Response {
    let refuse = |m: String| ApiError::new(409, "compare_refused", m).into_response();
    if e.update.busy() {
        return refuse("An engine update runs now.".into());
    }
    super::prefix::yield_to(&e).await;
    let loaded = e.loaded().await;
    let mut models = e.models();
    models.sort_by_key(|m| (!loaded.contains(&m.id), m.size_bytes));
    let Some(m) = models.into_iter().next() else {
        return refuse("Install a model first. The comparison needs one.".into());
    };
    let stop = Arc::new(Notify::new());
    let Ok(ticket) = e.gate.try_enter(GATE) else {
        return refuse("A model writes an answer now. Try again when it is done.".into());
    };
    {
        let mut j = e.compare.job.lock().unwrap();
        if j.as_ref().is_some_and(|j| j.state == "running") {
            return refuse("A comparison already runs.".into());
        }
        let name = e
            .settings()
            .display_name(&m.id)
            .unwrap_or(&m.id)
            .to_string();
        *e.compare.stop.lock().unwrap() = stop.clone();
        *j = Some(Progress {
            state: "running",
            model: name,
            total: ROUNDS.1,
            equal: !update::fast_reading() || e.gpu.lock().unwrap().is_some(),
            ..Default::default()
        });
    }
    let e2 = e.clone();
    tokio::spawn(async move {
        let _ticket = ticket; // new answers wait until the end
        let begin = Instant::now();
        let e = e2;
        e.images.stop().await;
        e.meaning.stop().await;
        // On a graphics card the model of the chats takes the memory that the test needs.
        let on_card = e.gpu.lock().unwrap().is_some();
        let back = if on_card {
            e.unload_all().await
        } else {
            vec![]
        };
        let work = async {
            let (dirs, tag) = engines(&e)?;
            e.compare.set(|j| j.llama = tag);
            measure(&e, &dirs, &m).await
        };
        let r = tokio::select! {
            r = work => r.map(|_| "done"),
            _ = stop.notified() => Ok("stopped"),
            _ = tokio::time::sleep(LIMIT) => Ok("done"),
        };
        for id in back {
            if let Some(m) = e.models().iter().find(|m| m.id == id) {
                let limit = Duration::from_secs(e.settings().load_timeout_secs as u64);
                let _ = e.load_and_wait(m, limit, |_| {}).await;
            }
        }
        e.compare.set(|j| {
            j.read.iter_mut().for_each(drop_warm_up);
            j.write.iter_mut().for_each(drop_warm_up);
            j.read_faster = faster(&j.read);
            j.write_faster = faster(&j.write);
            match r {
                Ok("done") if j.read.iter().any(Vec::is_empty) => {
                    j.state = "failed";
                    j.error = Some("This model is too big for a test of 5 minutes on this PC. Load a smaller model and try again.".into());
                }
                Ok(s) => j.state = s,
                Err(m) => {
                    j.state = "failed";
                    j.error = Some(m);
                }
            }
            log(&format!(
                "Engine comparison: {} after {} s, {} with {}: reading {:?}, writing {:?} (Hey, llama.cpp){}",
                j.state, begin.elapsed().as_secs(), j.llama, j.model, j.read, j.write,
                j.error.as_deref().map(|m| format!(": {m}")).unwrap_or_default()
            ));
        });
    });
    info(State(e)).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_difference_counts_only_when_most_rounds_agree() {
        // Real runs of 2026-12-25 (PLAN 62, 68): reading differs, writing does not.
        let v = |a: &[f64], b: &[f64]| faster(&[a.to_vec(), b.to_vec()]);
        let (hey, llama) = ([82.3, 83.0, 51.8, 83.0], [64.1, 63.8, 62.7, 64.4]); // one disturbed run
        assert_eq!(v(&hey, &llama), Some("hey"));
        assert_eq!(v(&llama, &hey), Some("llama"));
        assert_eq!(v(&[17.7; 6], &[17.7, 16.8, 18.1, 18.0, 16.9, 13.4]), None);
        assert_eq!(v(&[72.0, 51.8], &[59.7, 59.0]), None); // one win each
        let (hey, llama) = (
            [8.2, 7.6, 6.2, 6.9, 7.4, 8.6],
            [7.6, 8.0, 6.8, 8.6, 8.7, 8.7],
        );
        assert_eq!(v(&hey, &llama), None); // 5 of 6 rounds, but only 11 %
        assert_eq!(v(&[80.0, 81.0], &[75.0, 76.0]), Some("hey")); // small, but in every round
        assert_eq!(v(&[17.7], &[15.6]), None); // one round needs more
        assert_eq!(v(&[34.9], &[27.7]), Some("hey"));
        assert_eq!(v(&[34.9], &[]), None);
    }

    #[test]
    fn a_short_run_does_not_count_and_a_few_tokens_more_do() {
        let t = |p: u32, w: u32| json!({"prompt_n": p, "predicted_n": w});
        assert!(complete(&t(128, 16), 128, 16) && complete(&t(129, 17), 128, 16));
        assert!(!complete(&t(127, 16), 128, 16) && !complete(&t(128, 3), 128, 16));
        assert!(!complete(&Value::Null, 128, 16));
    }

    #[test]
    fn the_first_round_is_only_a_warm_up() {
        let mut both = [
            vec![14.2, 83.9, 88.9, 76.4, 75.7, 80.2],
            vec![65.6, 66.4, 57.0, 93.0, 59.8, 55.5],
        ];
        assert_eq!(faster(&both), None);
        both.iter_mut().for_each(drop_warm_up);
        assert_eq!(faster(&both), Some("hey"));
        let mut few = vec![14.2, 83.9];
        drop_warm_up(&mut few);
        assert_eq!(few.len(), 2);
    }

    #[test]
    fn a_slow_pc_gets_a_short_text_and_a_fast_one_a_long_text() {
        assert_eq!(sizes((83.0, 17.7)), (640, 128));
        assert_eq!(sizes((34.9, 7.9)), (256, 63));
        assert_eq!(sizes((2.0, 0.5)), (128, 16));
        assert_eq!(sizes((5000.0, 200.0)), (1024, 128));
    }
}
