//! The start of Hey's own chats (notes, tool lists) is the same each time, but a small PC reads it for
//! 17 s or more. After the first read its state goes to disk, and each later load gets it back in under 1 s.
//! For other apps see `rules`.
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

/// The chat starts handled since their model was loaded.
pub type Ready = tokio::sync::Mutex<Vec<Start>>;

pub struct Start {
    pub model: String,
    text: u64,
    /// In the last chat that used it.
    answers: usize,
    /// Where it is now, until a real request has used it.
    slot: Option<u64>,
}

/// A shorter start (about 250 tokens) is read quickly and is not worth a file.
const MIN_CHARS: usize = 1000;
/// Files kept (60-250 MB each): one per model and tool switch, and two or three per agent of other apps.
const KEEP: usize = 12;
/// Rules of another app from this length on (about 1,000 tokens) are worth their own read.
const MIN_RULES: usize = 4000;
/// llama-server's own default number of slots.
const SLOTS: usize = 4;
/// Answers in a chat after which llama-server may have dropped its start: it keeps 16 copies, about one per question.
const LONG_CHAT: usize = 8;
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
    files.retain(|(_, f)| f.extension().is_none_or(|x| x != "txt"));
    files.sort();
    files.reverse();
    for (_, f) in files.into_iter().skip(keep) {
        let _ = std::fs::remove_file(f.with_extension("txt")); // the rules text of this file, if any
        let _ = std::fs::remove_file(f);
    }
}

/// Deletes files last written longer ago than `age`. A text that is still used is written again and again.
/// shortcut: only at engine start; a PC that runs for months without a restart keeps them longer (4 GB at most).
pub fn drop_old(dir: &Path, age: Duration) {
    for f in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let old = f.metadata().and_then(|m| m.modified()).is_ok_and(|t| {
            std::time::SystemTime::now()
                .duration_since(t)
                .is_ok_and(|d| d > age)
        });
        if old {
            let _ = std::fs::remove_file(f.path());
        }
    }
}

/// Deletes the saved rules of other apps; the start of Hey's own chats (no `.txt`) stays.
pub fn drop_rules(dir: &Path) {
    for f in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = f.path();
        if p.extension().is_some_and(|x| x == "txt") {
            let _ = std::fs::remove_file(p.with_extension("bin"));
            let _ = std::fs::remove_file(p);
        }
    }
}

/// Called with a loaded model, before a chat request `v` goes to llama-server.
/// If the caller drops this (the user pressed Stop), nothing is marked and the next message tries again.
/// `ahead`: only a read ahead, the real request comes later. `say` gets llama-server's `prompt_progress` during a read.
pub async fn ready(
    e: &Engine,
    m: &Model,
    v: &mut Value,
    ahead: bool,
    say: &(dyn Fn(Value) + Sync),
) {
    let system = &v["messages"][0];
    if system["role"] != "system" {
        return;
    }
    let text = hash((system.to_string(), v["tools"].to_string()));
    let mut done = e.prefix.lock().await;
    let old = (done.iter()).position(|s| s.model == m.id && s.text == text);
    // A long chat pushes the start out of llama-server, see `rules`.
    let due = match old {
        Some(i) => done[i].answers >= LONG_CHAT && answers(v) == 0 && done[i].slot.is_none(),
        None => done.iter().filter(|s| s.model == m.id).count() < SLOTS,
    };
    // A slot in use would make this wait for that answer.
    let busy = e.gate.state.lock().unwrap().active.get(&m.id) > Some(&1);
    if busy || (old.is_none() && !due) {
        return;
    }
    let i = old.unwrap_or(done.len());
    if due {
        let slot = fill(e, m, v, old.is_none(), say).await;
        if slot.is_none() {
            log(&format!("Prompt cache not used for {}", m.id));
        }
        let start = Start {
            model: m.id.clone(),
            text,
            answers: 0,
            slot: slot.flatten(),
        };
        if old.is_some() {
            done[i] = start;
        } else {
            done.push(start);
        }
    }
    let s = &mut done[i];
    // llama-server itself may take the slot of the long chat, which no longer has the start.
    if let Some(n) = s.slot
        && answers(v) == 0
    {
        v["id_slot"] = n.into();
    }
    if !ahead {
        s.answers = answers(v);
        s.slot = None;
    }
}

/// True: `ready` has work to do, and it can take minutes.
pub async fn cold(e: &Engine, m: &Model, v: &Value) -> bool {
    let text = hash((v["messages"][0].to_string(), v["tools"].to_string()));
    let done = e.prefix.lock().await;
    v["messages"][0]["role"] == "system" && !done.iter().any(|s| s.model == m.id && s.text == text)
}

/// A slot whose chat is not lost when a state from the disk goes into it.
async fn free_slot(e: &Engine, m: &Model) -> Option<u64> {
    let slots = e.up_get(&format!("/slots?model={}", m.id)).await.ok()?;
    let free = (slots.as_array()?.iter()).find(|s| s["id_task"].is_null());
    if let Some(n) = free.and_then(|s| s["id"].as_u64()) {
        return Some(n);
    }
    // All slots hold chats. For another text llama-server puts one of them into cache-ram itself.
    let body = json!({"model": m.id, "prompt": "x", "n_predict": 0, "cache_prompt": true});
    read_loud(e, body, &|_| {}).await
}

/// What `rules` knows of one app's rules text, per (model id, text).
#[derive(Clone, Copy, PartialEq)]
pub struct Rules {
    /// The tools and the first message.
    chat: u64,
    /// In the last chat that used the rules.
    answers: usize,
    /// Read on their own since the model was loaded.
    pub alone: bool,
}

/// Agents of other apps change their tool list in the middle of a chat (PLAN 47). Many models can only go back
/// to a place where a read ended, so without this each change reads the long rules in front of the tools again.
/// Here the rules are read on their own first: the same work, but with a stop at the right place.
/// llama-server drops its copy in a long chat, so after that a new chat gets them from the disk (PLAN 55).
pub async fn rules(e: &Engine, m: &Model, v: &mut Value) {
    let Some((key, now, due)) = look(e, m, v) else {
        return;
    };
    if due && read_rules(e, m, v).await.is_none() {
        log(&format!("Rules not read alone for {}", m.id));
    }
    e.rules.lock().unwrap().insert(key, now);
}

/// True: `rules` has work to do, and it can take minutes.
pub fn rules_due(e: &Engine, m: &Model, v: &Value) -> bool {
    look(e, m, v).is_some_and(|(_, _, due)| due)
}

/// The key, what to remember after the request, and if the rules must be read alone now. None: nothing to gain.
fn look(e: &Engine, m: &Model, v: &Value) -> Option<((String, u64), Rules, bool)> {
    let system = &v["messages"][0];
    if system["role"] != "system" || system["content"].to_string().len() < MIN_RULES {
        return None;
    }
    let key = (m.id.clone(), hash(system.to_string()));
    let chat = hash((v["tools"].to_string(), v["messages"][1].to_string()));
    let answers = answers(v);
    let (alone, due) = match e.rules.lock().unwrap().get(&key) {
        Some(r) if r.alone => (
            true,
            r.answers >= LONG_CHAT && answers == 0 && e.prompt_disk().is_some(),
        ),
        // Same chat after a load: llama-server has all of it on disk. A shorter read first would lose it.
        Some(r) if r.chat == chat && e.prompt_disk().is_some() => (false, false),
        _ => (true, true),
    };
    Some((
        key,
        Rules {
            chat,
            answers,
            alone,
        },
        due,
    ))
}

/// 0: a new chat.
fn answers(v: &Value) -> usize {
    let all = v["messages"].as_array().into_iter().flatten();
    all.filter(|m| m["role"] == "assistant").count()
}

async fn read_rules(e: &Engine, m: &Model, v: &mut Value) -> Option<()> {
    // Two stops, where the model's own template puts them: before the tools (another first tool) and before the
    // chat (another first message). New tools go on from the first one, a new chat from the second one.
    let render = async |extra: Option<Value>, user: &str| {
        let mut b = v.clone();
        b["messages"] = json!([v["messages"][0], {"role": "user", "content": user}]);
        if let Some(t) = extra {
            b["tools"].as_array_mut()?.insert(0, t);
        }
        let r = e.up_post("/apply-template", b).await.ok()?;
        r["prompt"].as_str().map(String::from)
    };
    let other = json!({"type": "function", "function": {"name": "0", "description": "0",
        "parameters": {"type": "object", "properties": {}}}});
    let a = render(None, "Alpha").await?;
    let text = common(&a, &render(None, "Zulu").await?);
    // Without tools the only stop is before the chat.
    let rules = match v["tools"].as_array() {
        Some(t) if !t.is_empty() => common(&a, &render(Some(other), "Alpha").await?).len(),
        _ => text.len(),
    };
    let keep = e.prompt_disk().is_some();
    let model = file_name(e, m, "");
    let model = model.trim_end_matches(".bin");
    let seen = if keep { seen(model) } else { vec![] };
    let (mut at, mut slot) = (0, None);
    let start = seen.iter().filter(|s| text.starts_with(*s));
    if let Some(start) = start.max_by_key(|s| s.len()) {
        let n = free_slot(e, m).await?;
        if restore(e, m, n, &rules_file(model, start)).await? {
            (at, slot) = (start.len(), Some(n));
            v["id_slot"] = n.into();
        }
    }
    // Many apps write a code, a date or a folder into their rules, new for each chat. A stop at the first
    // difference to rules seen before: the next chat gets everything up to there from the disk.
    let same = seen.iter().map(|s| whole_words(common(text, s)).len());
    let same = same.filter(|n| *n < rules).max().unwrap_or(0);
    for end in [same, rules, text.len()] {
        if end <= at || end < MIN_RULES {
            continue;
        }
        let part = &text[..end];
        let mut body = json!({"model": m.id, "prompt": part, "n_predict": 0, "cache_prompt": true});
        if let Some(n) = slot {
            body["id_slot"] = n.into();
        }
        let n = read_loud(e, body, &|_| {}).await?;
        slot = Some(n);
        at = end;
        if keep {
            let name = rules_file(model, part);
            if dir().join(&name).is_file() {
                continue;
            }
            std::fs::write(dir().join(&name).with_extension("txt"), part).ok()?;
            save(e, m, n, &name).await?;
        }
    }
    Some(())
}

fn rules_file(model: &str, text: &str) -> String {
    format!("{model}-{:016x}.bin", hash(text))
}

/// The rules texts whose read state is on the disk for this model.
fn seen(model: &str) -> Vec<String> {
    (std::fs::read_dir(dir()).into_iter().flatten().flatten())
        .map(|f| f.path())
        .filter(|p| p.extension().is_some_and(|x| x == "txt") && p.with_extension("bin").is_file())
        .filter(|p| {
            p.file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with(model))
        })
        .filter_map(|p| std::fs::read_to_string(p).ok())
        .collect()
}

/// `/completion` that only reads, with its progress. Returns the slot that has the text now.
async fn read_loud(e: &Engine, mut body: Value, say: &(dyn Fn(Value) + Sync)) -> Option<u64> {
    body["stream"] = true.into();
    body["return_progress"] = true.into();
    let r = e.http.post(e.url("/completion")).bearer_auth(&e.key);
    let r = r
        .json(&body)
        .timeout(Duration::from_secs(3600))
        .send()
        .await;
    let mut r = r.ok()?.error_for_status().ok()?;
    let mut buf = vec![];
    while let Some(c) = r.chunk().await.ok()? {
        buf.extend_from_slice(&c);
        while let Some(end) = buf.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = buf.drain(..=end).collect();
            let Some(data) = line.strip_prefix(b"data: ") else {
                continue;
            };
            let mut v: Value = serde_json::from_slice(data).ok()?;
            if v["prompt_progress"].is_object() {
                say(v["prompt_progress"].take());
            }
            if v["stop"] == true {
                return Some(v["id_slot"].as_u64().unwrap_or(0));
            }
        }
    }
    None
}

fn file_name(e: &Engine, m: &Model, text: &str) -> String {
    // Another llama.cpp build may write another file format.
    let build = std::fs::metadata(e.engine_dir("llama").join("llama-server.exe"))
        .ok()
        .map(|f| (f.len(), f.modified().ok()));
    format!("{:016x}.bin", hash((&m.id, m.size_bytes, build, text)))
}

async fn act(e: &Engine, m: &Model, slot: u64, action: &str, file: &str) -> Option<Value> {
    let path = format!("/slots/{slot}?action={action}");
    let body = json!({"model": m.id, "filename": file});
    let r = e.up_post_for(&path, body, Duration::from_secs(60)).await;
    r.ok()
}

/// False: the file was damaged and is gone now.
async fn restore(e: &Engine, m: &Model, slot: u64, name: &str) -> Option<bool> {
    let file = dir().join(name);
    let r = act(e, m, slot, "restore", name).await?;
    if r["n_restored"].as_u64() > Some(0) {
        // Newest = last used, for `prune`.
        if let Ok(f) = std::fs::File::options().append(true).open(&file) {
            let _ = f.set_modified(std::time::SystemTime::now());
        }
        return Some(true);
    }
    let _ = std::fs::remove_file(&file);
    Some(false)
}

async fn save(e: &Engine, m: &Model, slot: u64, name: &str) -> Option<()> {
    let (dir, tmp) = (dir(), format!("{name}.tmp"));
    if crate::win::free_bytes(&dir).is_none_or(|f| f < MIN_FREE) {
        return Some(());
    }
    let r = act(e, m, slot, "save", &tmp).await?;
    if r["n_saved"].as_u64() > Some(0) {
        std::fs::rename(dir.join(&tmp), dir.join(name)).ok()?;
    }
    prune(&dir, KEEP);
    Some(())
}

/// Returns the slot that has the start now; None inside: not worth it. `first`: not read since the load.
async fn fill(
    e: &Engine,
    m: &Model,
    v: &Value,
    first: bool,
    say: &(dyn Fn(Value) + Sync),
) -> Option<Option<u64>> {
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
        return Some(None);
    }
    let name = file_name(e, m, text);
    let saved = dir().join(&name).is_file();
    if !saved && !first {
        return Some(None); // llama-server may still have it
    }
    let slot = free_slot(e, m).await?;
    if saved && restore(e, m, slot, &name).await? {
        return Some(Some(slot));
    }
    // The chat needs this read anyway; a slow PC with a big model takes minutes.
    let body = json!({"model": m.id, "prompt": text, "n_predict": 0, "id_slot": slot, "cache_prompt": true});
    read_loud(e, body, say).await?;
    save(e, m, slot, &name).await?;
    Some(Some(slot))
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

/// Waits until llama-server has seen that a request was dropped (it looks between two batches, and a batch of a
/// big model can take 30 s; until then `/slots` does not answer either).
async fn idle(e: &Engine, m: &Model) {
    let path = format!("/slots?model={}", m.id);
    let start = std::time::Instant::now();
    while start.elapsed() < Duration::from_secs(120) {
        let asked = std::time::Instant::now();
        match e.up_get(&path).await {
            Ok(Value::Array(slots)) if slots.iter().any(|s| s["is_processing"] == true) => {}
            Err(_) if asked.elapsed() > Duration::from_secs(5) => {} // busy, not broken
            _ => return,
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// An app gave up and sends the chat again: while llama-server still ends the old work, the new request would get
/// an empty slot and read everything from the start. Alone here = whatever still runs is old work.
pub async fn settle(e: &Engine, m: &Model) {
    if e.gate.state.lock().unwrap().active.get(&m.id) == Some(&1) {
        idle(e, m).await;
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
    ready(e, m, v, true, &|_| {}).await;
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
    let mut body = json!({"model": m.id, "prompt": text, "n_predict": 0, "cache_prompt": true});
    if v["id_slot"].is_u64() {
        body["id_slot"] = v["id_slot"].clone();
    }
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

#[cfg(test)]
mod old_tests {
    #[test]
    fn only_files_older_than_the_limit_go() {
        let day = |n: u64| std::time::Duration::from_secs(n * 24 * 3600);
        let dir = std::env::temp_dir().join(format!("hey-old-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (name, n) in [("new", 0), ("29", 29), ("31", 31)] {
            let f = std::fs::File::create(dir.join(name)).unwrap();
            f.set_modified(std::time::SystemTime::now() - day(n))
                .unwrap();
        }
        super::drop_old(&dir, day(30));
        let left = ["new", "29", "31"].map(|n| dir.join(n).exists());
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(left, [true, true, false]);
    }

    #[test]
    fn only_the_rules_of_other_apps_go() {
        let dir = std::env::temp_dir().join(format!("hey-rules-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let all = ["own.bin", "app.bin", "app.txt"];
        for name in all {
            std::fs::write(dir.join(name), "x").unwrap();
        }
        super::drop_rules(&dir);
        let left = all.map(|n| dir.join(n).exists());
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(left, [true, false, false]);
    }
}
