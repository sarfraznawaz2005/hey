//! Search by meaning (PLAN 66), an extra to the words of `quick`: "monthly pay" finds "salary", and an Urdu question
//! finds the part in an English file. An optional download: Granite Embedding turns a text into numbers, in its own
//! llama-server that runs only while a long file needs it. Any problem = words only, as without it.
use super::prefix::hash;
use super::{Engine, log, quick};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::process::{Child, Command};

/// Characters in a file. About 35 s for this much English text on 4 cores, 70 s for Urdu.
/// shortcut: a longer file is found by words only; raise it when the search can show its progress.
const MAX: usize = 300_000;
/// Parts per request, about 2 s: a real question waits at most this long for work done ahead.
const BATCH: usize = 16;
const IDLE: Duration = Duration::from_secs(300);
const MIN_FREE: u64 = 1_000_000_000;

/// Sentences that ask nothing about a place in a file. The plain score is about 0.84 for "Thanks!" and for a real
/// question; but "Thanks!" is nearer to this list than to the file, in any language (measured with 8).
const TALK: [&str; 20] = [
    "Thank you",
    "Hello",
    "Yes",
    "No",
    "OK, good",
    "Continue",
    "Why?",
    "Are you sure?",
    "That is wrong",
    "Explain it in simple words",
    "Give me an example",
    "Make it shorter",
    "Write more details",
    "Translate it",
    "Write it as a table",
    "Summarize the text",
    "What is this text about?",
    "What are the main points?",
    "Make questions for a test from this text",
    "What do you think?",
];

type Vecs = Vec<Vec<f32>>;

struct Running {
    /// None: the test server.
    child: Option<Child>,
    _job: Option<crate::win::Job>,
    url: String,
    talk: Vecs,
    used: Instant,
}

#[derive(Default)]
pub struct Meaning {
    run: tokio::sync::Mutex<Option<Running>>,
    /// Vectors of the last files, by hash; not complete while a file is worked on.
    files: Mutex<Vec<(u64, Vecs)>>,
    /// The scores each question got, also on disk: an old message must give the same parts each time, or the model
    /// reads the chat again. Empty = the search did not work then, so words only.
    fits: Mutex<HashMap<(u64, u64), Vec<f32>>>,
    /// Tests: the address of a fake server.
    #[doc(hidden)]
    pub fake: Mutex<Option<String>>,
}

pub fn dir() -> PathBuf {
    hey_core::paths::runtime_dir().join("meaning")
}

fn load(name: &str) -> Option<Vec<f32>> {
    let path = dir().join(name);
    let b = std::fs::read(&path).ok()?;
    // `drop_old` deletes what was not written for 30 days: a chat still in use keeps its scores.
    let f = std::fs::File::options().write(true).open(&path);
    let _ = f.and_then(|f| f.set_modified(std::time::SystemTime::now()));
    let n = b.chunks_exact(4);
    Some(
        n.map(|c| f32::from_le_bytes(c.try_into().unwrap()))
            .collect(),
    )
}

/// Written under another name first: half a file would give other parts.
fn save(e: &Engine, name: &str, v: &[f32]) {
    if e.prompt_disk().is_none() {
        return;
    }
    let to = dir().join(name);
    let part = to.with_extension("part");
    let b: Vec<u8> = v.iter().flat_map(|x| x.to_le_bytes()).collect();
    let r = std::fs::create_dir_all(dir())
        .and_then(|_| std::fs::write(&part, b))
        .and_then(|_| std::fs::rename(&part, &to));
    if let Err(err) = r {
        log(&format!("{}: {err}", to.display()));
    }
}

/// Both have length 1, so this is the cosine.
fn near(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

fn best(v: &[f32], of: &[Vec<f32>]) -> f32 {
    of.iter().map(|x| near(v, x)).fold(-1.0, f32::max)
}

/// Each part with the short line above it, often a heading: in a file about one topic, a part alone does not say what
/// it is about ("they open at night").
fn with_heading(parts: &[String]) -> Vec<String> {
    let mut head = "";
    let mut out = Vec::new();
    for p in parts {
        out.push(format!("{head}\n{p}").trim_start().to_string());
        if quick::short(p) {
            head = p;
        }
    }
    out
}

impl Meaning {
    fn ready(&self) -> bool {
        self.fake.lock().unwrap().is_some() || super::downloads::search_ready()
    }

    /// None: never searched.
    fn saved(&self, file: u64, question: u64) -> Option<Vec<f32>> {
        let mut fits = self.fits.lock().unwrap();
        if let Some(f) = fits.get(&(file, question)) {
            return Some(f.clone());
        }
        let f = load(&format!("{file:016x}-{question:016x}.fit"))?;
        fits.insert((file, question), f.clone());
        Some(f)
    }

    /// `quick::shorten` with the meaning. Only the last question is searched; older ones keep what they got then.
    /// `ahead`: the user still types, so only the file is prepared.
    pub async fn shorten(
        &self,
        e: &Arc<Engine>,
        messages: &mut Value,
        budget: usize,
        ahead: bool,
    ) -> Option<String> {
        let ready = self.ready();
        let before = ready.then(|| messages.clone());
        let mut want: Vec<(Vec<String>, String)> = Vec::new();
        let note = quick::shorten(messages, budget, &mut |parts, q, last| {
            let q = cut(q);
            let s = (!q.is_empty())
                .then(|| self.saved(hash(parts), hash(q)))
                .flatten();
            let len = || parts.iter().map(|p| p.chars().count()).sum::<usize>();
            if s.is_none() && ready && last && (ahead || !q.is_empty()) && len() <= MAX {
                want.push((parts.to_vec(), q.into()));
            }
            s
        });
        if want.is_empty() {
            return note;
        }
        if ahead {
            // Only the newest file: opening an old chat starts no work.
            let (parts, _) = want.pop().unwrap();
            let new = messages.as_array().and_then(|m| m.last());
            if new.is_some_and(|m| m["content"].to_string().contains("[…]")) {
                let e = e.clone();
                tokio::spawn(async move {
                    let _ = e.meaning.file(&e, &parts, true).await;
                });
            }
            return note;
        }
        for (parts, q) in want {
            let start = Instant::now();
            let fit = match self.fit(e, &parts, &q).await {
                Ok(f) => {
                    let s = start.elapsed().as_secs_f32();
                    log(&format!(
                        "Search by meaning: {} parts, {s:.1} s",
                        parts.len()
                    ));
                    f
                }
                Err(err) => {
                    log(&format!(
                        "Search by meaning did not work, only words: {err}"
                    ));
                    Vec::new()
                }
            };
            let id = (hash(&parts[..]), hash(&q[..]));
            save(e, &format!("{:016x}-{:016x}.fit", id.0, id.1), &fit);
            self.fits.lock().unwrap().insert(id, fit);
        }
        *messages = before?;
        quick::shorten(messages, budget, &mut |parts, q, _| {
            self.saved(hash(parts), hash(cut(q)))
        })
    }

    /// First how much nearer the question is to the file than to small talk, then the score of each part.
    async fn fit(&self, e: &Arc<Engine>, parts: &[String], q: &str) -> Result<Vec<f32>, String> {
        let file = self.file(e, parts, false).await?;
        let mut run = self.run.lock().await;
        let r = self.server(e, &mut run).await?;
        let v = embed(e, &r.url, &[q.to_string()]).await?.remove(0);
        let mut out = vec![best(&v, &file) - best(&v, &r.talk)];
        out.extend(file.iter().map(|p| near(&v, p)));
        Ok(out)
    }

    async fn file(&self, e: &Arc<Engine>, parts: &[String], ahead: bool) -> Result<Vecs, String> {
        let id = hash(parts);
        let name = format!("{id:016x}.vec");
        let texts = with_heading(parts);
        loop {
            // One batch per lock: a real question comes between the batches of the work ahead, and uses what is done.
            let mut run = self.run.lock().await;
            let have = {
                let mut files = self.files.lock().unwrap();
                if !files.iter().any(|f| f.0 == id) {
                    let old = load(&name).filter(|v| !v.is_empty() && v.len() % parts.len() == 0);
                    let old = old.map(|v| {
                        let size = v.len() / parts.len();
                        v.chunks(size).map(<[f32]>::to_vec).collect()
                    });
                    files.push((id, old.unwrap_or_default()));
                    if files.len() > 4 {
                        files.remove(0);
                    }
                }
                let f = files.iter().find(|f| f.0 == id).unwrap();
                if f.1.len() == parts.len() {
                    return Ok(f.1.clone());
                }
                f.1.len()
            };
            if ahead && e.gate.state.lock().unwrap().busy() {
                return Err("a model is working".into());
            }
            let url = self.server(e, &mut run).await?.url.clone();
            let end = (have + BATCH).min(parts.len());
            let new = embed(e, &url, &texts[have..end]).await?;
            let mut files = self.files.lock().unwrap();
            if let Some(f) = files.iter_mut().find(|f| f.0 == id) {
                f.1.extend(new);
                if f.1.len() == parts.len() {
                    save(e, &name, &f.1.concat());
                }
            }
        }
    }

    async fn server<'a>(
        &self,
        e: &Arc<Engine>,
        run: &'a mut Option<Running>,
    ) -> Result<&'a Running, String> {
        let gone = |c: &mut Child| !matches!(c.try_wait(), Ok(None));
        if run
            .as_mut()
            .is_some_and(|r| r.child.as_mut().is_some_and(gone))
        {
            *run = None;
        }
        if run.is_none() {
            let fake = self.fake.lock().unwrap().clone();
            let mut r = match fake {
                Some(url) => Running {
                    child: None,
                    _job: None,
                    url,
                    talk: Vec::new(),
                    used: Instant::now(),
                },
                None => spawn(e).await?,
            };
            r.talk = embed(e, &r.url, &TALK.map(String::from)).await?;
            *run = Some(r);
        }
        let r = run.as_mut().unwrap();
        r.used = Instant::now();
        Ok(r)
    }

    pub async fn stop(&self) {
        if let Some(mut c) = self.run.lock().await.take().and_then(|r| r.child) {
            let _ = c.kill().await;
        }
    }

    /// Called every 2 s. While the helper works, the lock is taken: not idle.
    pub fn stop_idle(&self) {
        if let Ok(mut r) = self.run.try_lock()
            && r.as_ref().is_some_and(|r| r.used.elapsed() > IDLE)
        {
            *r = None; // kill_on_drop
        }
    }
}

/// A question can have a pasted text in it; the start of it says what it is about.
fn cut(q: &str) -> &str {
    let q = q.trim();
    q.char_indices().nth(1500).map_or(q, |(i, _)| &q[..i])
}

async fn embed(e: &Engine, url: &str, texts: &[String]) -> Result<Vecs, String> {
    let r = (e.http.post(format!("{url}/v1/embeddings")))
        .bearer_auth(&e.key)
        .timeout(Duration::from_secs(60))
        .json(&json!({"input": texts}))
        .send()
        .await
        .map_err(|x| x.to_string())?;
    let status = r.status();
    let v: Value = r.json().await.map_err(|x| x.to_string())?;
    let mut out: Vecs = vec![Vec::new(); texts.len()];
    for d in v["data"].as_array().into_iter().flatten() {
        let (Some(i), Some(x)) = (d["index"].as_u64(), d["embedding"].as_array()) else {
            continue;
        };
        let x: Vec<f32> = x.iter().map(|x| x.as_f64().unwrap_or(0.0) as f32).collect();
        let len = near(&x, &x).sqrt();
        if let Some(o) = out.get_mut(i as usize)
            && len > 0.0
        {
            *o = x.iter().map(|y| y / len).collect();
        }
    }
    if out.iter().any(|v| v.is_empty() || v.len() != out[0].len()) {
        return Err(format!("status {status}, {}", v["error"]["message"]));
    }
    Ok(out)
}

async fn spawn(e: &Arc<Engine>) -> Result<Running, String> {
    let free = crate::win::ram().1;
    if free < MIN_FREE {
        return Err(format!("only {} MB of RAM are free", free / 1_000_000));
    }
    let exe = e.engine_dir("llama").join("llama-server.exe");
    let port = super::supervisor::free_port()?;
    let mut cmd = Command::new(&exe);
    cmd.args(["--host", "127.0.0.1", "--port", &port.to_string()])
        .args(["--embedding", "--no-webui", "-dev", "none", "-np", "4"])
        .args(["-c", "8192", "-b", "4096", "-ub", "4096"])
        .args(["-t", &e.settings().threads().to_string()])
        .arg("-m")
        .arg(hey_core::paths::search_dir().join(super::downloads::SEARCH_FILE.0))
        .env("LLAMA_API_KEY", &e.key)
        .env("GGML_VK_VISIBLE_DEVICES", "")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .kill_on_drop(true);
    let mut child = (cmd.spawn()).map_err(|x| format!("Cannot start {}: {x}", exe.display()))?;
    let job = super::supervisor::watch(&mut child, e, "the search helper", "meaning.log");
    let url = format!("http://127.0.0.1:{port}");
    for _ in 0..120 {
        let r = (e.http.get(format!("{url}/health")))
            .timeout(Duration::from_secs(2))
            .send()
            .await;
        if r.is_ok_and(|r| r.status().is_success()) {
            return Ok(Running {
                child: Some(child),
                _job: job,
                url,
                talk: Vec::new(),
                used: Instant::now(),
            });
        }
        if let Ok(Some(st)) = child.try_wait() {
            return Err(format!("it stopped at start ({st}). {}", e.last_log_line()));
        }
        if e.stopping.load(Ordering::SeqCst) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    Err("it did not start in 30 s".into())
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_part_gets_the_short_line_above_it() {
        let long = "They open at night. ".repeat(8);
        let parts = [&long[..], "Cactus plants", &long, &long].map(String::from);
        let t = super::with_heading(&parts);
        assert_eq!(t[..2], parts[..2]);
        assert!(
            t[2..]
                .iter()
                .all(|x| *x == format!("Cactus plants\n{long}"))
        );
    }
}
