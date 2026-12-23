//! The start of Hey's own chats (notes, tool lists) is the same each time, but a small PC reads it for
//! 17 s or more. After the first read its state goes to disk, and each later load gets it back in under 1 s.
//! Only the desktop and the CLI use this: prompts of other apps are never written to disk.
//! Every problem here means "no shortcut": the chat then runs the normal way.
use super::{Engine, log};
use hey_core::models::Model;
use hey_core::paths;
use serde_json::{Value, json};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

/// (model id, chat start) pairs handled since the model was loaded.
pub type Ready = tokio::sync::Mutex<Vec<(String, u64)>>;

/// A shorter start (about 250 tokens) is read quickly and is not worth a file.
const MIN_CHARS: usize = 1000;
/// Files kept (60-190 MB each): one per model and tool switch.
const KEEP: usize = 4;
/// llama-server's own default number of slots.
const SLOTS: usize = 4;
const MIN_FREE: u64 = 5_000_000_000;

pub fn dir() -> PathBuf {
    paths::runtime_dir().join("prompt-cache")
}

pub fn hash(parts: impl Hash) -> u64 {
    let mut h = DefaultHasher::new();
    parts.hash(&mut h);
    h.finish()
}

/// What two texts have in common at the start.
fn common<'a>(a: &'a str, b: &str) -> &'a str {
    let end = a
        .char_indices()
        .zip(b.chars())
        .find(|((_, x), y)| x != y)
        .map_or(a.len().min(b.len()), |((i, _), _)| i);
    &a[..end]
}

/// Deletes all but the newest files.
fn prune(dir: &Path, keep: usize) {
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|f| Some((f.metadata().ok()?.modified().ok()?, f.path())))
        .collect();
    files.sort();
    files.reverse();
    for (_, f) in files.into_iter().skip(keep) {
        let _ = std::fs::remove_file(f);
    }
}

/// Called with a loaded model, before a chat request `v` goes to llama-server.
/// If the caller drops this (the user pressed Stop), nothing is marked and the next message tries again.
pub async fn ready(e: &Engine, m: &Model, v: &Value) {
    let system = &v["messages"][0];
    if system["role"] != "system" {
        return;
    }
    let start = hash((system.to_string(), v["tools"].to_string()));
    let mut done = e.prefix.lock().await;
    let slot = done.iter().filter(|(id, _)| *id == m.id).count();
    if slot >= SLOTS || done.contains(&(m.id.clone(), start)) {
        return;
    }
    // A slot in use would make this wait for that answer.
    if e.gate.state.lock().unwrap().active.get(&m.id) > Some(&1) {
        return;
    }
    if fill(e, m, v, slot).await.is_none() {
        log(&format!("Prompt cache not used for {}", m.id));
    }
    done.push((m.id.clone(), start));
}

async fn fill(e: &Engine, m: &Model, v: &Value, slot: usize) -> Option<()> {
    // The part before the user's text, as the model's own template writes it.
    let render = async |text: &str| {
        let mut b = v.clone();
        b["messages"] = json!([v["messages"][0], {"role": "user", "content": text}]);
        let r = e.up_post("/apply-template", b).await.ok()?;
        r["prompt"].as_str().map(String::from)
    };
    let (a, b) = (render("Alpha").await?, render("Zulu").await?);
    let text = common(&a, &b);
    if text.len() < MIN_CHARS {
        return Some(());
    }
    // Another llama.cpp build may write another file format.
    let build = std::fs::metadata(e.engine_dir("llama").join("llama-server.exe"))
        .ok()
        .map(|f| (f.len(), f.modified().ok()));
    let name = format!("{:016x}.bin", hash((&m.id, m.size_bytes, build, text)));
    let (dir, tmp) = (dir(), format!("{name}.tmp"));
    let act = async |action: &str, file: &str| {
        let path = format!("/slots/{slot}?action={action}");
        let body = json!({"model": m.id, "filename": file});
        e.up_post_for(&path, body, Duration::from_secs(60)).await
    };
    let file = dir.join(&name);
    if file.is_file() {
        let r = act("restore", &name).await.ok()?;
        if r["n_restored"].as_u64() > Some(0) {
            // Newest = last used, for `prune`.
            if let Ok(f) = std::fs::File::options().append(true).open(&file) {
                let _ = f.set_modified(std::time::SystemTime::now());
            }
            return Some(());
        }
        let _ = std::fs::remove_file(&file); // damaged: make it again
    }
    // The chat needs this read anyway; a slow PC with a big model takes minutes.
    let r = e
        .up_post_for(
            "/completion",
            json!({"model": m.id, "prompt": text, "n_predict": 0, "id_slot": slot, "cache_prompt": true}),
            Duration::from_secs(3600),
        )
        .await
        .ok()?;
    r.get("timings")?;
    if crate::win::free_bytes(&dir).is_none_or(|f| f < MIN_FREE) {
        return Some(());
    }
    let r = act("save", &tmp).await.ok()?;
    if r["n_saved"].as_u64() > Some(0) {
        std::fs::rename(dir.join(&tmp), &file).ok()?;
    }
    prune(&dir, KEEP);
    Some(())
}

/// Read ahead (PLAN 35): the desktop sends the open chat, and a long text in the message box, before the user
/// presses Enter. Real work always goes first; what was read until then stays in llama-server's memory.
#[derive(Default)]
pub struct Ahead {
    turn: AtomicU64,
    stop: tokio::sync::Notify,
    /// Held while llama-server reads ahead: (model id, the text it read last).
    last: tokio::sync::Mutex<(String, String)>,
    pub running: AtomicBool,
}

/// Every real request calls this first: ends a running read ahead and waits until llama-server is free.
/// (A request that comes earlier would get another slot and read everything again.)
pub async fn yield_to(e: &Engine) {
    e.ahead.turn.fetch_add(1, Ordering::SeqCst);
    e.ahead.stop.notify_waiters();
    *e.ahead.last.lock().await = Default::default();
}

/// The text up to the last place where a word ends: what the user types next cannot change its tokens.
fn whole_words(s: &str) -> &str {
    let mut end = 0;
    let mut word = false;
    for (i, c) in s.char_indices() {
        if word && c.is_whitespace() {
            end = i;
        }
        word = c.is_alphanumeric();
    }
    &s[..end]
}

/// Starts in the background. `v` is a checked chat request whose last message is what the user typed so far ("" = nothing).
pub fn read_ahead(e: Arc<Engine>, m: Model, mut v: Value, wait: Duration) {
    let turn = e.ahead.turn.fetch_add(1, Ordering::SeqCst) + 1;
    e.ahead.stop.notify_waiters(); // the read before this one is old
    tokio::spawn(async move {
        let mut last = e.ahead.last.lock().await;
        let stopped = e.ahead.stop.notified();
        if e.ahead.turn.load(Ordering::SeqCst) != turn || e.gate.state.lock().unwrap().busy() {
            return;
        }
        let Ok(st) = e.status().await else { return };
        let on = |id: &str| st.get(id).is_some_and(|x| x == "loaded" || x == "loading");
        // Never push out a model that another app may use.
        if !on(&m.id) && st.keys().any(|id| on(id)) {
            return;
        }
        let Ok(_ticket) = e.gate.try_enter(&m.id) else {
            return;
        };
        e.ahead.running.store(true, Ordering::SeqCst);
        if st.get(&m.id).is_none_or(|x| x != "loaded") {
            *last = Default::default();
        }
        let done = tokio::select! {
            r = read(&e, &m, &mut v, &last, wait) => Some(r),
            _ = stopped => None,
        };
        match done {
            Some(Some(text)) => *last = (m.id.clone(), text),
            Some(None) => {}
            None => {
                *last = Default::default();
                idle(&e, &m).await;
            }
        }
        e.ahead.running.store(false, Ordering::SeqCst);
    });
}

/// Waits until llama-server has seen that the read was dropped (it looks between two batches).
async fn idle(e: &Engine, m: &Model) {
    let path = format!("/slots?model={}", m.id);
    for _ in 0..300 {
        match e.up_get(&path).await {
            Ok(Value::Array(slots)) if slots.iter().any(|s| s["is_processing"] == true) => {}
            _ => return,
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// Returns the text that is now in llama-server's memory.
async fn read(
    e: &Engine,
    m: &Model,
    v: &mut Value,
    last: &(String, String),
    wait: Duration,
) -> Option<String> {
    e.load_and_wait(m, wait, |_| {}).await.ok()?;
    super::fit::fit(e, m, v, e.ctx_for(m)).await; // the same cut as the real message
    ready(e, m, v).await;
    let v = &*v;
    let n = v["messages"].as_array()?.len();
    let typed = v["messages"][n - 1]["content"].as_str()?;
    if n < 3 && typed.is_empty() {
        return None; // a new chat: `ready` read it all
    }
    let render = async |end: &str| {
        let mut b = v.clone();
        b["messages"][n - 1]["content"] = format!("{typed}{end}").into();
        let r = e.up_post("/apply-template", b).await.ok()?;
        r["prompt"].as_str().map(String::from)
    };
    let (a, b) = (render("Alpha").await?, render("Zulu").await?);
    let mut text = common(&a, &b);
    if !typed.is_empty() {
        text = whole_words(text);
    }
    // Some models cannot go back: a text that is already read, or a shorter one, would be read again from the start.
    if last.0 == m.id && last.1.starts_with(text) {
        return Some(last.1.clone());
    }
    let body = json!({"model": m.id, "prompt": text, "n_predict": 0, "cache_prompt": true});
    let r = e
        .up_post_for("/completion", body, Duration::from_secs(3600))
        .await
        .ok()?;
    r.get("timings")?;
    Some(text.into())
}

#[cfg(test)]
mod tests {
    #[test]
    fn whole_words_ends_before_a_word_that_can_still_grow() {
        let f = super::whole_words;
        assert_eq!(f("one two thr"), "one two");
        assert_eq!(f("end.\n```\n\nnext"), "");
        assert_eq!(f("let x\n```\n\n"), "let x");
        assert_eq!(f("\u{0627}\u{0628} \u{062c}"), "\u{0627}\u{0628}");
    }

    use super::*;

    #[test]
    fn common_start_ends_on_a_character() {
        assert_eq!(common("<user>Alpha", "<user>Zulu"), "<user>");
        assert_eq!(common("é1", "è1"), "");
        assert_eq!(common("same", "same"), "same");
        assert_eq!(common("ab", "abc"), "ab");
    }
}
