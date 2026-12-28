//! Starts llama-server in router mode, watches it, restarts it once after a crash (PLAN 3, 6.1).
use super::{Engine, log};
use crate::win::Job;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::{Notify, mpsc, oneshot};

pub struct Supervisor {
    stop: Arc<Notify>,
    done: tokio::task::JoinHandle<()>,
}

pub(super) fn free_port() -> Result<u16, String> {
    let l = std::net::TcpListener::bind("127.0.0.1:0")
        .map_err(|e| format!("No free local port: {e}"))?;
    Ok(l.local_addr().map_err(|e| e.to_string())?.port())
}

/// Puts a started engine process in a job object (it dies with hey) and copies its output to
/// `logs\<log_name>` and the engine's log tail.
pub(super) fn watch(
    child: &mut Child,
    e: &Arc<Engine>,
    what: &str,
    log_name: &'static str,
) -> Option<Job> {
    let job = Job::new();
    let assigned = match (&job, child.raw_handle()) {
        // SAFETY: the handle comes from the child we just spawned and still own.
        (Some(j), Some(h)) => unsafe { j.assign(h as _) },
        _ => false,
    };
    if !assigned {
        log(&format!(
            "Warning: could not put {what} in a job object; it may outlive a crash of hey."
        ));
    }
    for pipe in [
        child
            .stdout
            .take()
            .map(|p| Box::new(p) as Box<dyn tokio::io::AsyncRead + Unpin + Send>),
        child
            .stderr
            .take()
            .map(|p| Box::new(p) as Box<dyn tokio::io::AsyncRead + Unpin + Send>),
    ]
    .into_iter()
    .flatten()
    {
        let e = e.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(pipe).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                crate::logs::append(log_name, &line);
                e.push_log(line);
            }
        });
    }
    job
}

/// MiB. A "4 GB" card can report a little less. Smaller cards hold too little of a model to help.
const GOOD_CARD: u64 = 3800;

/// Names and free memory (bytes) of the dedicated cards in `llama-server -v --list-devices`.
/// Built-in graphics (`uma: 1`) do not count: an Intel UHD 620 was 3 times slower than its CPU (PLAN 32).
/// `any`: the user turned the card on, so a small one counts too.
fn cards(out: &str, any: bool) -> Option<(String, u64)> {
    let (mut names, mut free, mut good) = (vec![], 0, any);
    for l in out.lines().filter(|l| l.contains("| uma: 0 |")) {
        // "... ggml_vulkan: 0 = NVIDIA GeForce RTX 3070 (NVIDIA) | uma: 0 | ..."
        let Some((n, rest)) = l
            .split_once("ggml_vulkan: ")
            .and_then(|(_, r)| r.split_once(" = "))
        else {
            continue;
        };
        // "  Vulkan0: NVIDIA GeForce RTX 3070 (8192 MiB, 7500 MiB free)"
        let start = format!("Vulkan{n}: ");
        let (total, left) = out
            .lines()
            .find_map(|d| d.trim().strip_prefix(&start))
            .and_then(|d| {
                let (d, left) = d.strip_suffix(" MiB free)")?.rsplit_once(" MiB, ")?;
                let total = d.rsplit('(').next()?;
                Some((total.parse::<u64>().ok()?, left.parse::<u64>().ok()?))
            })
            .unwrap_or((0, 0));
        free += left;
        good |= total >= GOOD_CARD;
        let name = rest.split(" | ").next().unwrap_or(rest);
        names.push(name.rsplit_once(" (").map_or(name, |(a, _)| a));
    }
    (good && !names.is_empty()).then(|| (names.join(" + "), free << 20))
}

/// Runs in its own process with a time limit, so a bad graphics driver cannot stop Hey.
/// The text of `--list-devices`, for `cards`.
async fn list_devices(exe: &std::path::Path) -> Option<String> {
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
    Some(
        [o.stdout, o.stderr]
            .map(|b| String::from_utf8_lossy(&b).into_owned())
            .join("\n"),
    )
}

/// A new job per start: a terminated job did not accept the next process in tests.
async fn spawn(e: &Arc<Engine>) -> Result<(Child, Option<Job>), String> {
    let exe = e.engine_dir("llama").join("llama-server.exe");
    if !exe.is_file() {
        return Err(format!(
            "llama-server.exe was not found at {}. Set the folder: hey config set llama_dir <folder>",
            exe.display()
        ));
    }
    let port = free_port()?;
    let models_dir = e.settings().models_dir();
    // The release zip has no models folder, and llama-server does not start without it.
    let _ = std::fs::create_dir_all(&models_dir);
    let want = e.settings().gpu;
    // Also with the chat switch off: pictures have their own switch and need to know the card.
    let devices = list_devices(&exe).await.unwrap_or_default();
    let gpu = cards(&devices, want == Some(true)).filter(|_| want != Some(false));
    *e.card.lock().unwrap() =
        cards(&devices, true).map(|c| (c.0, cards(&devices, false).is_some()));
    log(&match &gpu {
        Some((name, free)) => format!("Graphics card: {name}, {:.1} GB free", *free as f64 / 1e9),
        None => "Graphics card: none used, the processor does the work".into(),
    });
    let mut cmd = Command::new(&exe);
    if gpu.is_none() {
        cmd.env("GGML_VK_VISIBLE_DEVICES", ""); // no Vulkan device at all
    }
    *e.gpu.lock().unwrap() = gpu;
    e.prepare_prompt_disk();
    e.write_preset()?; // needs to know the card
    cmd.args([
        "--host",
        "127.0.0.1",
        "--port",
        &port.to_string(),
        "--models-max",
        &e.settings().models_max.clamp(1, 2).to_string(),
        "--no-webui",
    ])
    .arg("--models-dir")
    .arg(&models_dir)
    .arg("--models-preset")
    .arg(&e.preset_path)
    // The key goes in the environment, not on the command line, so other users' tools cannot read it.
    .env("LLAMA_API_KEY", &e.key)
    .stdin(std::process::Stdio::null())
    .stdout(std::process::Stdio::piped())
    .stderr(std::process::Stdio::piped())
    .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
    .kill_on_drop(true);
    let mut child = cmd
        .spawn()
        .map_err(|err| format!("Cannot start {}: {err}", exe.display()))?;
    let job = watch(&mut child, e, "llama-server", "llama.log");
    *e.upstream.write().unwrap() = format!("http://127.0.0.1:{port}");
    // Wait for its /health (the router starts in about 1 s; models load later, on demand).
    for _ in 0..120 {
        if let Ok(r) = e
            .http
            .get(e.url("/health"))
            .timeout(Duration::from_secs(2))
            .send()
            .await
            && r.status().is_success()
        {
            return Ok((child, job));
        }
        if let Ok(Some(st)) = child.try_wait() {
            return Err(format!(
                "llama-server stopped at start ({st}). Last log line: {}",
                e.last_log_line()
            ));
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    Err(format!(
        "llama-server did not answer /health in 30 s. Last log line: {}",
        e.last_log_line()
    ))
}

/// Asks the supervisor to start llama-server again (after the updater changed the build).
pub type Restart = oneshot::Sender<Result<(), String>>;

/// A crash this long after the last one gets its own restart; two crashes close together do not.
const CRASH_WINDOW: Duration = Duration::from_secs(600);

fn end(running: Option<(Child, Option<Job>)>) {
    if let Some((mut c, job)) = running {
        let _ = c.start_kill();
        if let Some(j) = job {
            j.terminate(); // also a model process left behind by the old router
        }
    }
}

impl Supervisor {
    pub async fn start(e: Arc<Engine>) -> Result<Supervisor, String> {
        let mut running = Some(spawn(&e).await?);
        let stop = Arc::new(Notify::new());
        let stop2 = stop.clone();
        let (tx, mut rx) = mpsc::channel::<Restart>(1);
        *e.restart.lock().unwrap() = Some(tx);
        let done = tokio::spawn(async move {
            let mut last_crash: Option<Instant> = None;
            loop {
                // With no process (it crashed twice) only a restart or a stop can come.
                let exited = async {
                    match running.as_mut() {
                        Some((c, _)) => c.wait().await,
                        None => std::future::pending().await,
                    }
                };
                tokio::select! {
                    st = exited => {
                        if e.stopping.load(Ordering::SeqCst) {
                            return;
                        }
                        let code = st.map(|s| s.to_string()).unwrap_or_default();
                        end(running.take());
                        if last_crash.is_some_and(|t| t.elapsed() < CRASH_WINDOW) {
                            log(&format!("llama-server stopped again ({code}). Not restarting. Last log line: {}", e.last_log_line()));
                            e.llama_down.store(true, Ordering::SeqCst);
                            continue;
                        }
                        last_crash = Some(Instant::now());
                        e.restarts.fetch_add(1, Ordering::SeqCst);
                        log(&format!("llama-server stopped ({code}). Restarting it once. Last log line: {}", e.last_log_line()));
                        match spawn(&e).await {
                            Ok(r) => { running = Some(r); log("llama-server restarted"); }
                            Err(msg) => { log(&msg); e.llama_down.store(true, Ordering::SeqCst); }
                        }
                    }
                    Some(reply) = rx.recv() => {
                        end(running.take());
                        last_crash = None;
                        let r = spawn(&e).await;
                        e.llama_down.store(r.is_err(), Ordering::SeqCst);
                        let _ = reply.send(match r {
                            Ok(r) => { running = Some(r); Ok(()) }
                            Err(msg) => { log(&msg); Err(msg) }
                        });
                    }
                    _ = stop2.notified() => {
                        end(running.take());
                        return;
                    }
                }
            }
        });
        Ok(Supervisor { stop, done })
    }

    pub async fn stop(self) {
        self.stop.notify_one();
        let _ = tokio::time::timeout(Duration::from_secs(10), self.done).await;
    }
}

/// Stops llama-server and starts it again from `Engine::engine_dir`.
pub async fn restart(e: &Engine) -> Result<(), String> {
    let tx = e.restart.lock().unwrap().clone();
    let (reply, got) = oneshot::channel();
    match tx {
        Some(tx) if tx.send(reply).await.is_ok() => got
            .await
            .unwrap_or_else(|_| Err("The engine is stopping.".into())),
        _ => Err("The engine is not running.".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::cards;

    #[test]
    fn only_dedicated_cards_count() {
        let intel = "0.00 D ggml_vulkan: 0 = Intel(R) UHD Graphics 620 (Intel Corporation) | uma: 1 | fp16: 1\nAvailable devices:\n  Vulkan0: Intel(R) UHD Graphics 620 (16305 MiB, 15537 MiB free)\n";
        assert_eq!(cards(intel, true), None);
        assert_eq!(cards("Available devices:\n  (none)\n", true), None);
        let both = "0.00 D ggml_vulkan: 0 = Intel(R) UHD Graphics 620 (Intel Corporation) | uma: 1 | fp16: 1\r\n0.00 D ggml_vulkan: 1 = NVIDIA GeForce RTX 3070 Laptop GPU (NVIDIA) | uma: 0 | fp16: 1\r\nAvailable devices:\r\n  Vulkan0: Intel(R) UHD Graphics 620 (16305 MiB, 15537 MiB free)\r\n  Vulkan1: NVIDIA GeForce RTX 3070 Laptop GPU (8192 MiB, 7500 MiB free)\r\n";
        assert_eq!(
            cards(both, false),
            Some(("NVIDIA GeForce RTX 3070 Laptop GPU".into(), 7500 << 20))
        );
        // A small card only when the user turned it on.
        let small = both.replace("8192 MiB, 7500", "2048 MiB, 1900");
        assert_eq!(cards(&small, false), None);
        assert_eq!(cards(&small, true).unwrap().1, 1900 << 20);
    }
}
