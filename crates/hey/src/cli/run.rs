//! `hey <prompt>`: one question, streamed answer (PLAN 4.2 output rules).
use super::args::Opts;
use super::client::{self, Client};
use super::tools::{Answer, Ask, Asker, Tools};
use futures_util::StreamExt;
use hey_core::db::{Chat, Db, Message};
use hey_core::settings::Settings;
use serde_json::{Map, Value, json};
use std::io::{IsTerminal, Read, Write};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const OK: i32 = 0;
pub const ERROR: i32 = 1;
pub const USAGE: i32 = 2;
pub const NOT_FOUND: i32 = 3;
pub const NO_ENGINE: i32 = 4;
pub const CTRL_C: i32 = 130;

struct Style {
    on: bool,
}

impl Style {
    fn new() -> Style {
        let on = std::io::stderr().is_terminal()
            && std::env::var_os("NO_COLOR").is_none()
            && crate::win::enable_ansi_stderr();
        Style { on }
    }
    fn paint(&self, code: &str, s: &str) -> String {
        if self.on {
            format!("\x1b[{code}m{s}\x1b[0m")
        } else {
            s.to_string()
        }
    }
    fn dim(&self, s: &str) -> String {
        self.paint("2", s)
    }
    fn warn(&self, s: &str) -> String {
        self.paint("33", s)
    }
}

/// A spinner on stderr while we wait for the first word. Only on a terminal.
struct Spinner {
    msg: Arc<Mutex<Option<String>>>,
}

impl Spinner {
    fn start(msg: String, enabled: bool) -> Spinner {
        let shared = Arc::new(Mutex::new(Some(msg.clone())));
        if !enabled {
            return Spinner {
                msg: Arc::new(Mutex::new(None)),
            };
        }
        let m = shared.clone();
        tokio::spawn(async move {
            let frames = ['|', '/', '-', '\\'];
            let mut k = 0;
            loop {
                let text = m.lock().unwrap().clone();
                let Some(text) = text else { break };
                eprint!("\r\x1b[2K{} {text}", frames[k % 4]);
                k += 1;
                tokio::time::sleep(Duration::from_millis(120)).await;
            }
        });
        Spinner { msg: shared }
    }
    fn set(&self, s: String) {
        let mut m = self.msg.lock().unwrap();
        if m.is_some() {
            *m = Some(s);
        }
    }
    fn stop(&self) {
        if self.msg.lock().unwrap().take().is_some() {
            eprint!("\r\x1b[2K");
        }
    }
}

fn api_error(v: &Value, status: u16) -> (String, i32) {
    let msg = v
        .pointer("/error/message")
        .and_then(Value::as_str)
        .unwrap_or("The engine sent an error.")
        .to_string();
    let code = v
        .pointer("/error/code")
        .and_then(Value::as_str)
        .unwrap_or("");
    (
        msg,
        if code == "model_not_found" || status == 404 {
            NOT_FOUND
        } else {
            ERROR
        },
    )
}

/// An answer for the history, with its thought. The engine drops the thought when the model does not need it.
fn answer(text: &str, thought: &str) -> Value {
    let mut m = json!({"role": "assistant", "content": text});
    if !thought.is_empty() {
        m["reasoning_content"] = thought.into();
    }
    m
}

/// The thought of the answer itself: a desktop answer starts with the thoughts of its tool steps (`lastThought` there).
fn last_thought<'a>(all: &'a str, steps: &[Value]) -> &'a str {
    let before: String = steps
        .iter()
        .filter_map(|s| s["reasoning_content"].as_str())
        .collect();
    all.strip_prefix(before.as_str()).unwrap_or(all)
}

/// A tool call message or a tool result (not the question or the final answer).
fn is_step(m: &Value) -> bool {
    m["role"] == "tool" || m.get("tool_calls").is_some()
}

/// Characters of a tool result that stay in the chat. More than a web page has (`PAGE` in web.rs).
const KEEP: usize = 6500;

/// The tool steps of one answer, kept in its stats as `history` (same format in the desktop's tools.ts).
/// The model must see its earlier calls: without them small models copy "done" and call no tool.
/// Long texts are cut, so an old file does not fill the context. Most results stay whole: after a cut
/// the model must read all that follows again. The desktop has the same number (KEEP).
fn short_steps(msgs: &[Value]) -> Vec<Value> {
    let mut out = msgs.to_vec();
    for m in &mut out {
        if m["role"] == "tool" {
            let t = m["content"].as_str().unwrap_or("");
            if t.chars().count() > KEEP {
                m["content"] =
                    format!("{}… (cut)", t.chars().take(KEEP).collect::<String>()).into();
            }
        }
        for c in m
            .get_mut("tool_calls")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            if c.pointer("/function/arguments")
                .and_then(Value::as_str)
                .is_some_and(|a| a.len() > 2000)
            {
                c["function"]["arguments"] = "{}".into();
            }
        }
    }
    out
}

/// Reads piped stdin. Some callers (IDE tasks, scripts) leave stdin open with no data and never
/// close it; with a typed question we stop waiting when nothing arrives in 2 s.
fn read_piped(have_prompt: bool) -> Option<String> {
    let (tx, rx) = std::sync::mpsc::channel::<Vec<u8>>();
    std::thread::spawn(move || {
        let mut buf = [0u8; 64 * 1024];
        let mut stdin = std::io::stdin().lock();
        while let Ok(n) = stdin.read(&mut buf) {
            if n == 0 || tx.send(buf[..n].to_vec()).is_err() {
                break;
            }
        }
    });
    let mut data = match rx.recv_timeout(if have_prompt {
        Duration::from_secs(2)
    } else {
        Duration::MAX
    }) {
        Ok(first) => first,
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return None, // empty input
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
            eprintln!(
                "Note: no piped text arrived in 2 s, so hey asks without it. For a slow command, save its output to a file first."
            );
            return None;
        }
    };
    while let Ok(more) = rx.recv() {
        data.extend(more);
    }
    Some(String::from_utf8_lossy(&data).into_owned())
}

/// Builds the user message from piped text, files and the prompt.
fn build_content(o: &Opts, piped: Option<String>) -> Result<String, String> {
    let mut blocks = Vec::new();
    if let Some(t) = piped.filter(|t| !t.trim().is_empty()) {
        blocks.push(format!("```\n{}\n```", t.trim_end()));
    }
    for f in &o.files {
        let b = std::fs::read(f).map_err(|e| format!("Cannot read file {f}: {e}"))?;
        // shortcut: CLI images are sent at full size (llama scales them); the desktop scales first.
        blocks.push(if crate::attach::is_image(f) {
            crate::attach::save_image(f, &b)?
        } else {
            crate::attach::block(f, &crate::attach::text_of(f, &b)?)
        });
    }
    if !o.prompt.is_empty() {
        blocks.push(o.prompt.clone());
    }
    Ok(blocks.join("\n\n"))
}

pub async fn run(o: Opts, s: Settings) -> i32 {
    let piped = if std::io::stdin().is_terminal() {
        None
    } else {
        read_piped(!o.prompt.is_empty())
    };
    let content = match build_content(&o, piped) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{e}");
            return ERROR;
        }
    };
    // `hey` alone in a terminal: chat (REPL). With a pipe and no question: an error.
    let repl = content.trim().is_empty();
    if repl && !std::io::stdin().is_terminal() {
        eprintln!("Ask a question: hey how does rain form    (hey --help shows more)");
        return USAGE;
    }
    let st = Style::new();
    let c = match client::ensure(&s, o.quiet).await {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{e}");
            return NO_ENGINE;
        }
    };
    let mut sess = match Session::open(c, o, s, st).await {
        Ok(x) => x,
        Err((msg, code)) => {
            eprintln!("{msg}");
            return code;
        }
    };
    let mut stop = match tokio::signal::windows::ctrl_c() {
        Ok(x) => x,
        Err(e) => {
            eprintln!("{e}");
            return ERROR;
        }
    };
    // Ctrl+Break too: Windows cannot send Ctrl+C to one child process, so tests use Ctrl+Break.
    let mut brk = tokio::signal::windows::ctrl_break().ok();
    if repl {
        return sess.repl(&mut stop).await;
    }
    tokio::select! {
        code = sess.turn(content) => code,
        _ = stop.recv() => sess.stopped(),
        _ = async { match brk.as_mut() { Some(b) => b.recv().await, None => std::future::pending().await } } => sess.stopped(),
    }
}

/// One assistant reply from one request.
#[derive(Default, Debug)]
struct Round {
    text: String,
    reasoning: String,
    calls: Vec<Call>,
    usage: Value,
    timings: Value,
    finish: String,
    /// The model says that it cannot search (PLAN 69; not printed), or asks if it shall search.
    denied: bool,
}

#[derive(Default, Debug, Clone)]
struct Call {
    id: String,
    name: String,
    args: String,
}

/// Adds one streamed `delta.tool_calls` piece. The arguments arrive in parts, keyed by index.
fn add_call_delta(calls: &mut Vec<Call>, d: &Value) {
    let i = d["index"]
        .as_u64()
        .unwrap_or(calls.len().saturating_sub(1) as u64) as usize;
    while calls.len() <= i {
        calls.push(Call::default());
    }
    let c = &mut calls[i];
    if let Some(x) = d["id"].as_str() {
        c.id = x.into();
    }
    if let Some(x) = d.pointer("/function/name").and_then(Value::as_str) {
        c.name.push_str(x);
    }
    if let Some(x) = d.pointer("/function/arguments").and_then(Value::as_str) {
        c.args.push_str(x);
    }
}

/// A CLI chat: the model, the messages so far, the saved chat, and the tools.
struct Session {
    c: Client,
    o: Opts,
    s: Settings,
    st: Style,
    models: Vec<Value>,
    m: Value,
    messages: Vec<Value>,
    db: Option<Db>,
    chat: Option<Chat>,
    tools: Option<Tools>,
    /// From the engine status, read before each question.
    online: bool,
}

fn pick(models: &[Value], s: &Settings, wanted: Option<&str>) -> Result<Value, (String, i32)> {
    let names: Vec<[String; 2]> = models
        .iter()
        .map(|m| {
            [
                m["id"].as_str().unwrap_or("").into(),
                m["display_name"].as_str().unwrap_or("").into(),
            ]
        })
        .collect();
    let wanted = wanted
        .map(String::from)
        .or_else(|| s.cli_default_model.clone());
    let idx = match &wanted {
        Some(n) => hey_core::models::resolve_index(&names, n),
        None => models
            .iter()
            .position(|m| m["loaded"] == true)
            .or(if models.is_empty() { None } else { Some(0) }),
    };
    idx.map(|i| models[i].clone()).ok_or_else(|| {
        let installed: Vec<&str> = names.iter().map(|n| n[0].as_str()).collect();
        let msg = match wanted {
            Some(n) => format!(
                "Model '{n}' is not installed (or the name matches more than one). Installed: {}.",
                installed.join(", ")
            ),
            None => {
                "No models installed. Put .gguf files in the models folder (hey status shows it)."
                    .into()
            }
        };
        (msg, NOT_FOUND)
    })
}

fn chat_title(text: &str) -> String {
    let line = text
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("CLI chat")
        .trim();
    let t: String = line.chars().take(60).collect();
    if line.chars().count() > 60 {
        format!("{t}…")
    } else {
        t
    }
}

/// The same layout as the desktop "Export → Markdown".
pub fn to_markdown(chat: &Chat, msgs: &[Message]) -> String {
    let mut out = vec![format!("# {}", chat.title), String::new()];
    if let Some(m) = &chat.model {
        out.extend([format!("Model: {m}"), String::new()]);
    }
    if let Some(sp) = &chat.system_prompt {
        out.extend(["## System".into(), String::new(), sp.clone(), String::new()]);
    }
    for m in msgs {
        let who = match m.role.as_str() {
            "user" => "You",
            "assistant" => "Assistant",
            _ => "System",
        };
        out.extend([
            format!("## {who}"),
            String::new(),
            m.content.clone(),
            String::new(),
        ]);
    }
    out.join("\n")
}

impl Session {
    async fn open(c: Client, o: Opts, s: Settings, st: Style) -> Result<Session, (String, i32)> {
        let list: Value = match c.get("/v1/models").send().await {
            Ok(r) => r.json().await.unwrap_or(Value::Null),
            Err(e) => return Err((format!("The engine did not answer: {e}"), ERROR)),
        };
        let models: Vec<Value> = list["data"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|m| m["type"] != "image")
            .cloned()
            .collect();
        let db = match Db::open_default() {
            Ok(d) => Some(d),
            Err(e) => {
                if !o.quiet {
                    eprintln!(
                        "{}",
                        st.warn(&format!("Warning: chats are not saved ({e})."))
                    );
                }
                None
            }
        };
        // -C / --chat: the old messages come back as context, and new ones are added to that chat.
        let (mut chat, mut messages, mut old) = (None, vec![], 0);
        if o.continue_last || o.chat.is_some() {
            let Some(db) = &db else {
                return Err(("Cannot open the chat database.".into(), ERROR));
            };
            let found = match &o.chat {
                Some(id) => id
                    .parse::<i64>()
                    .ok()
                    .and_then(|id| db.get_chat(id).ok().flatten())
                    .map(|(c, _)| c),
                None => db.last_cli_chat().ok().flatten(),
            };
            let Some(ch) = found else {
                return Err((
                    match &o.chat {
                        Some(id) => format!("There is no chat {id}. hey chats list shows them."),
                        None => {
                            "There is no CLI chat to continue yet. Ask a question first.".into()
                        }
                    },
                    NOT_FOUND,
                ));
            };
            let (_, msgs) = db
                .get_chat(ch.id)
                .ok()
                .flatten()
                .unwrap_or((ch.clone(), vec![]));
            old = msgs.len();
            for m in &msgs {
                if m.role == "user" {
                    let day = crate::win::day_of(m.created_at);
                    super::tools::add_date(&mut messages, &day);
                    messages.push(json!({"role": "user", "content": m.content}));
                } else if m.role == "assistant"
                    && (m.stats["error"].is_null() || !m.content.is_empty())
                {
                    // Not a failed answer of the app: it holds only the error.
                    let steps = m.stats["history"].as_array().cloned().unwrap_or_default();
                    let thought = last_thought(m.reasoning.as_deref().unwrap_or(""), &steps);
                    messages.push(answer(&m.content, thought));
                    let at = messages.len() - 1;
                    messages.splice(at..at, steps);
                }
            }
            chat = Some(ch);
        }
        let wanted = o.model.clone().or_else(|| {
            chat.as_ref()
                .and_then(|c| c.model.clone())
                .filter(|_| o.model.is_none())
        });
        let m = match pick(&models, &s, wanted.as_deref()) {
            Ok(m) => m,
            // A continued chat whose model is gone falls back to the default model.
            Err(_) if o.model.is_none() && chat.is_some() => pick(&models, &s, None)?,
            Err(e) => return Err(e),
        };
        if !o.quiet {
            if let Some(ch) = &chat {
                eprintln!(
                    "{}",
                    st.dim(&format!(
                        "Continuing chat {} \"{}\" ({} messages).",
                        ch.id, ch.title, old
                    ))
                );
            }
        }
        let mut sess = Session {
            c,
            o,
            s,
            st,
            models,
            m,
            messages,
            db,
            chat,
            tools: None,
            online: true,
        };
        sess.setup_tools();
        Ok(sess)
    }

    fn display(&self) -> String {
        self.m["display_name"]
            .as_str()
            .or(self.m["id"].as_str())
            .unwrap_or("")
            .to_string()
    }

    fn warn(&self, msg: &str) {
        if !self.o.quiet {
            eprintln!("{}", self.st.warn(&format!("Warning: {msg}")));
        }
    }

    /// A warning of the engine. A raised context is only information.
    fn engine_says(&self, w: &str) {
        if w.starts_with("Quick read:") {
            if !self.o.quiet {
                eprintln!("{}", self.st.dim(&format!("{w} --full reads all.")));
            }
        } else if !w.contains("raised the context") {
            self.warn(w);
        } else if !self.o.quiet {
            eprintln!("{}", self.st.dim(w));
        }
    }

    fn setup_tools(&mut self) {
        let want = self.o.tools.unwrap_or(self.s.cli_tools);
        // web_search and web_fetch are on without -x (setting web_tools, PLAN 23); --no-tools turns all off.
        let web = !want && self.o.tools != Some(false) && self.s.web_tools && self.online;
        if self.o.yes && !want {
            self.warn("--yes only matters with tools (-x).");
        }
        if !want && !web {
            self.tools = None;
            return;
        }
        let can = self.m.pointer("/capabilities/tools") == Some(&Value::Bool(true));
        if !can && web {
            self.tools = None; // no warning: the user did not ask for tools
            return;
        }
        if !can {
            self.warn(&format!(
                "{} has no tool support in its chat template. Tools are off; the chat still works.",
                self.display()
            ));
            self.tools = None;
            return;
        }
        if self.tools.is_none() {
            let root = std::env::current_dir().unwrap_or_else(|_| ".".into());
            let mut t = Tools::new(
                root,
                self.o.yes,
                self.s.tool_trust.clone(),
                terminal_asker(),
            );
            t.limit = std::time::Duration::from_secs(60 * self.s.tool_minutes as u64);
            t.web.exa_key = self.s.exa_api_key.clone().filter(|k| !k.is_empty());
            t.web.place = self.s.location.clone();
            t.web.tavily_key = self.s.tavily_api_key.clone().filter(|k| !k.is_empty());
            self.tools = Some(t);
        }
        if let Some(t) = &mut self.tools {
            t.web_only = web;
            t.no_web = !self.online;
        }
    }

    /// The engine checks the internet (`engine/net.rs`). Without it the web tools are left out.
    async fn check_internet(&mut self) {
        let status = match self.c.get("/hey/status").send().await {
            Ok(r) => r.json::<Value>().await.unwrap_or(Value::Null),
            Err(_) => Value::Null,
        };
        let online = status["online"] != Value::Bool(false);
        if online == self.online {
            return;
        }
        self.online = online;
        let had = self.tools.is_some();
        self.setup_tools();
        if (had || self.tools.is_some()) && !self.o.quiet && !self.o.json {
            let text = if online {
                "The internet is back: web search is on again."
            } else {
                "No internet connection: web search is off until it is back."
            };
            eprintln!("{}", self.st.dim(text));
        }
    }

    fn stopped(&self) -> i32 {
        eprintln!("\n{}", self.st.dim("Stopped."));
        CTRL_C
    }

    /// The request body for the current messages.
    fn body(&self, stream: bool) -> Map<String, Value> {
        let o = &self.o;
        let id = self.m["id"].as_str().unwrap_or("").to_string();
        let thinking = self
            .m
            .pointer("/capabilities/thinking")
            .and_then(Value::as_str)
            .unwrap_or("none");
        let mut msgs = vec![];
        let sys = o
            .system
            .clone()
            .or_else(|| self.chat.as_ref().and_then(|c| c.system_prompt.clone()));
        let note = self.tools.as_ref().map(|t| t.system_note());
        // Always Hey's own note first (PLAN 24), then the user's prompt, then the tools note.
        let base = super::tools::base_note(note.is_some(), self.s.location.as_deref());
        let sys: Vec<String> = [Some(base), sys, note].into_iter().flatten().collect();
        msgs.push(json!({"role": "system", "content": sys.join("\n\n")}));
        let steps = self.tools.is_some();
        msgs.extend(
            self.messages
                .iter()
                .filter(|m| steps || !is_step(m))
                .cloned(),
        );
        let mut body: Map<String, Value> = o.params.clone();
        body.insert("model".into(), id.into());
        body.insert("messages".into(), msgs.into());
        body.insert("stream".into(), stream.into());
        if stream {
            body.insert("stream_options".into(), json!({"include_usage": true}));
        }
        if let Some(n) = o.max_tokens {
            body.insert("max_tokens".into(), n.into());
        }
        // --effort alone turns the thinking on.
        let on = o.think.unwrap_or(o.effort.is_some() || self.s.cli_thinking);
        if thinking == "toggle" && !on {
            body.insert(
                "chat_template_kwargs".into(),
                json!({"enable_thinking": false}),
            );
        } else if thinking != "none" {
            let level = o.effort.as_deref().unwrap_or("medium");
            body.insert("reasoning_effort".into(), level.into());
        }
        if let Some(n) = o.ctx {
            body.insert("hey_ctx".into(), n.into());
        }
        if o.no_gpu {
            body.insert("hey_gpu".into(), "off".into());
        }
        // Scripts do not see the note about a quick read, so they get the complete text.
        if o.full || o.quiet || o.json {
            body.insert("hey_read_all".into(), true.into());
        }
        if let Some(t) = &self.tools {
            body.insert("tools".into(), t.schemas());
        }
        body
    }

    /// Warnings about options the model cannot use. Once per question.
    fn option_warnings(&self) {
        let (o, display) = (&self.o, self.display());
        match (
            o.think,
            self.m
                .pointer("/capabilities/thinking")
                .and_then(Value::as_str)
                .unwrap_or("none"),
        ) {
            (Some(true), "none") => self.warn(&format!(
                "{display} has no thinking mode. --think is ignored."
            )),
            (Some(false), "always") => {
                self.warn(&format!("{display} always thinks. --no-think is ignored."))
            }
            _ => {}
        }
        if o.effort.is_some()
            && self
                .m
                .pointer("/capabilities/thinking")
                .and_then(Value::as_str)
                .is_none_or(|t| t == "none")
        {
            self.warn(&format!(
                "{display} has no thinking mode. --effort is ignored."
            ));
        }
        if let Some(n) = o.ctx {
            let max = self.m["max_context"].as_u64().unwrap_or(u64::MAX);
            let cur = self.m["context_length"].as_u64().unwrap_or(0);
            let eff = (n as u64).min(max);
            if eff > cur && !o.quiet {
                eprintln!(
                    "{}",
                    self.st.dim(&format!(
                        "Reloading {display} with context {eff} (was {cur})."
                    ))
                );
            }
        }
    }

    /// One request: streams the text to stdout and returns the reply.
    /// `net`: the safety net is on (`web_denied` in tools.rs), so the first sentence waits until it is checked.
    /// `force`: the model must search now. If its reply does not start with the search, this stops at once with `denied`.
    async fn round(&self, first: bool, net: bool, force: bool) -> Result<Round, (String, i32)> {
        let (o, st) = (&self.o, &self.st);
        let stream = force || (!o.no_stream && !o.json); // a forced round prints nothing
        let mut body = self.body(stream);
        if force {
            body.insert(
                "tool_choice".into(),
                json!({"type": "function", "function": {"name": "web_search"}}),
            );
        }
        let display = self.display();
        let spin_on = !o.quiet && std::io::stderr().is_terminal();
        let msg = if self.m["loaded"] == true || !first {
            format!("Thinking with {display}...")
        } else {
            let est = self.m["load_estimate_s"].as_u64().unwrap_or(0);
            let text = format!(
                "Loading {display} (about {})...",
                if est >= 90 {
                    format!("{} min", (est + 30) / 60)
                } else {
                    format!("{est} s")
                }
            );
            if !spin_on && !o.quiet {
                eprintln!("{text}");
            }
            text
        };
        let spinner = Spinner::start(msg, spin_on);
        let resp = match self
            .c
            .post("/v1/chat/completions")
            .header("x-hey-client", "cli")
            .json(&body)
            .send()
            .await
        {
            Ok(r) => r,
            Err(e) => {
                spinner.stop();
                return Err((format!("The engine did not answer: {e}"), ERROR));
            }
        };
        let status = resp.status().as_u16();
        let warnings = resp
            .headers()
            .get("x-hey-warning")
            .and_then(|v| v.to_str().ok())
            .map(String::from);
        if status >= 400 {
            spinner.stop();
            let v: Value = resp.json().await.unwrap_or(Value::Null);
            return Err(api_error(&v, status));
        }
        let print_warnings = || {
            for w in warnings
                .iter()
                .flat_map(|w| w.split(" | "))
                .filter(|w| !w.starts_with("Reloaded"))
                // Once per question, not for each tool step.
                .filter(|w| (first && !force) || !w.contains("is not a MoE"))
            {
                self.engine_says(w);
            }
        };
        let mut r = Round::default();
        if !stream {
            let v: Value = resp.json().await.unwrap_or(Value::Null);
            spinner.stop();
            print_warnings();
            let msg = &v["choices"][0]["message"];
            r.text = msg["content"].as_str().unwrap_or("").to_string();
            r.reasoning = msg["reasoning_content"].as_str().unwrap_or("").to_string();
            for (i, tc) in msg["tool_calls"]
                .as_array()
                .into_iter()
                .flatten()
                .enumerate()
            {
                let mut d = tc.clone();
                d["index"] = i.into();
                add_call_delta(&mut r.calls, &d);
            }
            r.usage = v["usage"].clone();
            r.timings = v["timings"].clone();
            r.finish = v["choices"][0]["finish_reason"]
                .as_str()
                .unwrap_or("")
                .to_string();
            if net
                && r.calls.is_empty()
                && (super::tools::web_denied(&r.text, true) == Some(true)
                    || super::tools::offers_search(&r.text))
            {
                r.denied = true;
                return Ok(r);
            }
            if !o.json {
                if o.show_thinking && !r.reasoning.is_empty() {
                    eprintln!("{}", st.dim(&r.reasoning));
                }
                if !r.text.trim().is_empty() {
                    println!("{}", r.text.trim_end());
                }
            }
            return Ok(r);
        }
        let mut out = std::io::stdout().lock();
        let mut buf = Vec::<u8>::new();
        let mut started = false;
        let mut held = net; // the text is not printed yet
        let mut bytes = resp.bytes_stream();
        'read: while let Some(chunk) = bytes.next().await {
            let Ok(chunk) = chunk else {
                spinner.stop();
                return Err((
                    "\nThe engine stopped in the middle of the answer.".into(),
                    ERROR,
                ));
            };
            buf.extend_from_slice(&chunk);
            while let Some(pos) = buf.iter().position(|&b| b == b'\n') {
                let line: Vec<u8> = buf.drain(..=pos).collect();
                let line = String::from_utf8_lossy(&line).trim_end().to_string();
                if let Some(w) = line.strip_prefix(": warning: ") {
                    spinner.stop();
                    self.engine_says(w);
                    continue;
                }
                if let Some(comment) = line.strip_prefix(':') {
                    spinner.set(comment.trim().to_string());
                    continue;
                }
                let Some(data) = line.strip_prefix("data:").map(str::trim) else {
                    continue;
                };
                if data == "[DONE]" {
                    break 'read;
                }
                let Ok(v) = serde_json::from_str::<Value>(data) else {
                    continue;
                };
                if v.get("error").is_some() {
                    spinner.stop();
                    return Err(api_error(&v, 500));
                }
                if !v["usage"].is_null() {
                    r.usage = v["usage"].clone();
                }
                if !v["timings"].is_null() {
                    r.timings = v["timings"].clone();
                }
                if let Some(f) = v["choices"][0]["finish_reason"].as_str() {
                    r.finish = f.into();
                }
                let delta = &v["choices"][0]["delta"];
                let has = |k: &str| {
                    delta[k].as_str().is_some_and(|x| !x.is_empty())
                        || (k == "tool_calls" && delta[k].is_array())
                };
                if !started && (has("content") || has("reasoning_content") || has("tool_calls")) {
                    spinner.stop();
                    print_warnings();
                    started = true;
                }
                let words = |k: &str| delta[k].as_str().is_some_and(|x| !x.trim().is_empty());
                if force && r.calls.is_empty() && (words("content") || words("reasoning_content")) {
                    r.denied = true;
                    break 'read;
                }
                if let Some(x) = delta["reasoning_content"].as_str() {
                    r.reasoning.push_str(x);
                    if o.show_thinking {
                        eprint!("{}", st.dim(x));
                    }
                }
                if let Some(t) = delta["content"].as_str() {
                    if r.text.is_empty() && o.show_thinking && !r.reasoning.is_empty() {
                        eprintln!();
                    }
                    r.text.push_str(t);
                    let show = match held.then(|| super::tools::web_denied(&r.text, false)) {
                        None => t,
                        Some(None) => "",
                        Some(Some(false)) => {
                            held = false;
                            r.text.as_str()
                        }
                        Some(Some(true)) => {
                            r.denied = true;
                            break 'read; // leaving closes the request, so the model stops
                        }
                    };
                    // The reader of the pipe is gone (hey ... | head): stop, do not generate for nobody.
                    if out
                        .write_all(show.as_bytes())
                        .and_then(|_| out.flush())
                        .is_err()
                    {
                        return Err(("The output was closed, so hey stopped.".into(), ERROR));
                    }
                }
                for d in delta["tool_calls"].as_array().into_iter().flatten() {
                    add_call_delta(&mut r.calls, d);
                }
            }
        }
        spinner.stop();
        if !started {
            print_warnings();
        }
        if held && !r.denied {
            // The answer ended inside its first sentence.
            r.denied = r.calls.is_empty() && super::tools::web_denied(&r.text, true) == Some(true);
            if !r.denied {
                let _ = out.write_all(r.text.as_bytes());
            }
        }
        if r.denied {
            return Ok(r);
        }
        if !r.text.is_empty() && !r.text.ends_with('\n') {
            let _ = writeln!(out);
        }
        // "Would you like me to search?" is on the screen already; the searched answer comes below it.
        if net && r.calls.is_empty() && super::tools::offers_search(&r.text) {
            let _ = writeln!(out);
            r.denied = true;
        }
        Ok(r)
    }

    /// One question: the answer, with tool steps when tools are on. Saves the chat.
    async fn turn(&mut self, content: String) -> i32 {
        self.check_internet().await;
        self.option_warnings();
        let started = Instant::now();
        super::tools::add_date(&mut self.messages, &crate::win::today());
        let before = self.messages.len();
        self.messages
            .push(json!({"role": "user", "content": content}));
        let (mut steps, mut force) = (0, false);
        let (mut failed_call, mut repeated) = (String::new(), 0);
        let mut tokens = 0u64;
        let (code, last) = loop {
            // Safety net (PLAN 69): only in the first round, and only with words to search for. A model that says it
            // cannot search must search (`force`); if it still does not, hey searches itself.
            let query = (steps == 0 && self.tools.is_some() && self.online)
                .then(|| self.net_query(&content))
                .flatten();
            let mut r = match self
                .round(steps == 0, query.is_some() && !force, force)
                .await
            {
                Ok(r) => r,
                Err((msg, code)) => {
                    eprintln!("{msg}");
                    break (code, None);
                }
            };
            tokens += r.usage["completion_tokens"]
                .as_u64()
                .or(r.timings["predicted_n"].as_u64())
                .unwrap_or(0);
            let mut calls: Vec<Call> = r
                .calls
                .iter()
                .filter(|c| !c.name.is_empty())
                .cloned()
                .collect();
            if r.denied && !force {
                force = true;
                continue;
            }
            if let (true, true, Some(q)) = (force, calls.is_empty(), query) {
                r.text.clear();
                calls = vec![Call {
                    id: String::new(),
                    name: "web_search".into(),
                    args: json!({"query": q}).to_string(),
                }];
            }
            force = false;
            if calls.is_empty() || self.tools.is_none() {
                self.messages.push(answer(&r.text, &r.reasoning));
                break (OK, Some(r));
            }
            let tool_calls: Vec<Value> = calls
                .iter()
                .enumerate()
                .map(|(i, c)| {
                    let id = if c.id.is_empty() { format!("call_{steps}_{i}") } else { c.id.clone() };
                    json!({"id": id, "type": "function", "function": {"name": c.name, "arguments": c.args}})
                })
                .collect();
            let mut m = answer(&r.text, &r.reasoning);
            m["tool_calls"] = tool_calls.clone().into();
            self.messages.push(m);
            steps += 1;
            let mut stop_err = None;
            for tc in &tool_calls {
                let (name, args) = (
                    tc["function"]["name"].as_str().unwrap_or(""),
                    tc["function"]["arguments"].as_str().unwrap_or(""),
                );
                if self.o.verbose {
                    eprintln!("{}", self.st.dim(&format!("  {name} arguments: {args}")));
                }
                // The same step right after it failed: small models do this again and again.
                let key = format!("{name}{args}");
                if key == failed_call {
                    repeated += 1;
                    if repeated > 1 {
                        stop_err = Some("The model tried the same failed step again and again, so hey stopped. Ask in other words, or ask for less.".to_string());
                    }
                    self.messages.push(json!({"role": "tool", "tool_call_id": tc["id"], "content": super::tools::AGAIN}));
                    continue;
                }
                let (quiet, st) = (self.o.quiet, &self.st);
                let tools = self.tools.as_mut().unwrap();
                let out = tools
                    .call(name, args, &mut |line| {
                        if !quiet {
                            eprintln!("{}", st.dim(&format!("· {line}")));
                        }
                    })
                    .await;
                if !quiet {
                    let t = super::tools::took(out.took);
                    eprintln!("{}", st.dim(&format!("  took {t}")));
                }
                failed_call = if super::tools::is_failure(&out.text) {
                    key
                } else {
                    String::new()
                };
                if out.bad_args {
                    tools.bad_args += 1;
                    if tools.bad_args > 1 {
                        stop_err = Some(format!(
                            "The model sent bad tool arguments again, so hey stopped. Last error: {}",
                            out.text
                        ));
                    }
                }
                if self.o.verbose {
                    eprintln!(
                        "{}",
                        self.st
                            .dim(&out.text.lines().take(10).collect::<Vec<_>>().join("\n"))
                    );
                }
                self.messages
                    .push(json!({"role": "tool", "tool_call_id": tc["id"], "content": out.text}));
            }
            if let Some(e) = stop_err {
                eprintln!("{e}");
                break (ERROR, None);
            }
            if steps >= self.s.tool_steps as usize {
                eprintln!(
                    "Stopped after {} tool steps without a final answer. Ask again with a smaller task, or continue with: hey -C -x continue. More steps: hey config set tool_steps 50",
                    self.s.tool_steps
                );
                break (ERROR, None);
            }
        };
        let Some(r) = last else {
            // Keep the question in the context only when it was answered.
            self.messages.truncate(before);
            return code;
        };
        let secs = started.elapsed().as_secs_f64();
        let tps = r.timings["predicted_per_second"].as_f64().unwrap_or(0.0);
        if self.o.json {
            let out = json!({"model": self.m["id"], "text": r.text, "reasoning": r.reasoning, "usage": r.usage, "timings": r.timings, "tool_steps": steps});
            println!("{}", serde_json::to_string_pretty(&out).unwrap());
        } else if !self.o.quiet {
            let tools = if steps > 0 {
                format!(" · {steps} tool step{}", if steps == 1 { "" } else { "s" })
            } else {
                String::new()
            };
            eprintln!(
                "{}",
                self.st.dim(&format!(
                    "{} · {tps:.1} tok/s · {tokens} tokens · {secs:.1} s{tools}",
                    self.display()
                ))
            );
        }
        let mut stats = json!({"tps": tps, "tokens": tokens, "seconds": secs, "finish": r.finish});
        if let Some(n) = r.usage["total_tokens"].as_u64() {
            stats["ctx_used"] = n.into();
        }
        if steps > 0 {
            stats["tool_steps"] = steps.into();
            // Between the question and the final answer.
            let end = self.messages.len() - 1;
            stats["history"] = short_steps(&self.messages[before + 1..end]).into();
        }
        self.save(&content, &r, stats);
        code
    }

    /// What Hey searches for when the model wrongly says that it cannot: the typed words, never file or piped text.
    fn net_query(&self, content: &str) -> Option<String> {
        let typed = match self.o.prompt.as_str() {
            p if !p.is_empty() && content.ends_with(p) => p,
            _ => content,
        };
        let plain = |t: &&str| !t.contains("```") && *t != super::tools::DATE_Q;
        // The last message is this question.
        let before = (self.messages.iter().rev().skip(1))
            .filter(|m| m["role"] == "user")
            .filter_map(|m| m["content"].as_str())
            .find(plain);
        Some(typed)
            .filter(plain)
            .and_then(|t| super::tools::net_query(before.unwrap_or(""), t))
    }

    /// Saves the question and the final answer (the tool steps are in its stats).
    fn save(&mut self, question: &str, r: &Round, stats: Value) {
        let Some(db) = &self.db else { return };
        let res = (|| -> Result<(), String> {
            if self.chat.is_none() {
                let c = Chat {
                    id: 0,
                    title: chat_title(question),
                    model: self.m["id"].as_str().map(String::from),
                    system_prompt: self.o.system.clone(),
                    params: Value::Object(self.o.params.clone()),
                    thinking: self.o.think,
                    pinned: false,
                    created_at: 0,
                    updated_at: 0,
                    source: "cli".into(),
                };
                self.chat = Some(db.create_chat(&c).map_err(|e| e.to_string())?);
                let _ = db.delete_old_cli_chats(hey_core::db::now_ms());
            }
            let id = self.chat.as_ref().unwrap().id;
            let msg =
                |role: &str, content: &str, reasoning: Option<String>, stats: Value| Message {
                    id: 0,
                    chat_id: id,
                    seq: 0,
                    role: role.into(),
                    content: content.into(),
                    reasoning,
                    stats,
                    versions: json!([]),
                    active: 0,
                    created_at: 0,
                };
            db.save_message(&msg("user", question, None, Value::Null))
                .map_err(|e| e.to_string())?;
            db.save_message(&msg(
                "assistant",
                &r.text,
                (!r.reasoning.is_empty()).then(|| r.reasoning.clone()),
                stats,
            ))
            .map_err(|e| e.to_string())?;
            Ok(())
        })();
        if let Err(e) = res {
            self.warn(&format!("the chat was not saved ({e})."));
        }
    }

    /// `hey` with no question: a chat in the terminal (PLAN 4.1).
    async fn repl(&mut self, stop: &mut tokio::signal::windows::CtrlC) -> i32 {
        let st = &self.st;
        eprintln!(
            "{}",
            st.dim(&format!(
                "Chat with {}{}. /help lists commands. /exit or Ctrl+C at the prompt leaves.",
                self.display(),
                if self.tools.is_some() {
                    ", tools on"
                } else {
                    ""
                }
            ))
        );
        // A lease keeps the model loaded while the REPL is open (PLAN 6.3).
        let (c2, http) = (self.c.base.clone(), self.c.http.clone());
        let lease = tokio::spawn(async move {
            loop {
                let _ = http
                    .post(format!("{c2}/hey/lease"))
                    .json(&json!({"client": "cli-repl", "ttl": 120}))
                    .send()
                    .await;
                tokio::time::sleep(Duration::from_secs(60)).await;
            }
        });
        loop {
            eprint!("{}", self.st.paint("1;36", "you> "));
            let line = tokio::task::spawn_blocking(|| {
                let mut l = String::new();
                std::io::stdin().read_line(&mut l).map(|n| (n, l))
            });
            let line = tokio::select! {
                r = line => r.ok().and_then(Result::ok),
                _ = stop.recv() => None,
            };
            let Some((n, line)) = line else { break };
            if n == 0 {
                break; // Ctrl+Z or the end of the input
            }
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            if line.starts_with('/') {
                if !self.command(line) {
                    break;
                }
                continue;
            }
            tokio::select! {
                _ = self.turn(line.to_string()) => {}
                _ = stop.recv() => { eprintln!("\n{}", self.st.dim("Stopped. The question was not saved.")); }
            }
        }
        lease.abort();
        eprintln!();
        OK
    }

    /// A REPL command. Returns false for /exit.
    fn command(&mut self, line: &str) -> bool {
        let (cmd, arg) = line
            .split_once(' ')
            .map(|(a, b)| (a, b.trim()))
            .unwrap_or((line, ""));
        let on = self.st.on;
        let say = move |s: &str| eprintln!("{}", Style { on }.dim(s));
        match cmd {
            "/exit" | "/quit" => return false,
            "/help" => say(
                "/model <name>  switch model\n/think on|off  thinking on or off\n/clear         start a new chat (forgets the context)\n/save          save this chat as a markdown file here\n/exit          leave",
            ),
            "/model" if arg.is_empty() => {
                let names: Vec<String> = self
                    .models
                    .iter()
                    .map(|m| m["display_name"].as_str().unwrap_or("").to_string())
                    .collect();
                say(&format!(
                    "Model: {}. Installed: {}.",
                    self.display(),
                    names.join(", ")
                ));
            }
            "/model" => match pick(&self.models, &self.s, Some(arg)) {
                Ok(m) => {
                    self.m = m;
                    self.setup_tools();
                    say(&format!("Model: {}.", self.display()));
                }
                Err((msg, _)) => say(&msg),
            },
            "/think" => match arg {
                "on" | "off" => {
                    self.o.think = Some(arg == "on");
                    say(&format!("Thinking {arg}."));
                }
                _ => say("Use /think on or /think off."),
            },
            "/clear" => {
                self.messages.clear();
                self.chat = None;
                say("New chat. The old one stays in hey chats list.");
            }
            "/save" => match (&self.db, &self.chat) {
                (Some(db), Some(ch)) => match db.get_chat(ch.id) {
                    Ok(Some((c, msgs))) => {
                        let file = format!("hey-chat-{}.md", c.id);
                        match std::fs::write(&file, to_markdown(&c, &msgs)) {
                            Ok(_) => say(&format!(
                                "Saved {}.",
                                std::path::absolute(&file).unwrap_or(file.into()).display()
                            )),
                            Err(e) => say(&format!("Cannot save: {e}")),
                        }
                    }
                    _ => say("Cannot read this chat."),
                },
                _ => say("Nothing to save yet."),
            },
            _ => say(&format!("Unknown command {cmd}. /help lists the commands.")),
        }
        true
    }
}

/// Asks on the terminal. With no terminal (a pipe or a script) the answer is always no:
/// a pipe must never approve an action.
fn terminal_asker() -> Asker {
    Box::new(|ask: &Ask| {
        let q = ask.line();
        if !std::io::stdin().is_terminal() {
            eprintln!(
                "{q}\nNo terminal to answer this, so: no. (-y allows shell commands and deletes inside the current folder.)"
            );
            return Answer::No;
        }
        eprint!("{q}");
        let _ = std::io::stderr().flush();
        let mut l = String::new();
        if std::io::stdin().read_line(&mut l).is_err() {
            return Answer::No;
        }
        match l.trim().to_ascii_lowercase().as_str() {
            "y" | "yes" => Answer::Yes,
            "a" | "always" => Answer::Always,
            _ => Answer::No,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn content_puts_pipe_and_files_above_prompt() {
        let f = std::env::temp_dir().join(format!("hey-run-test-{}.txt", std::process::id()));
        std::fs::write(&f, "file text\n").unwrap();
        let o = Opts {
            prompt: "summarize".into(),
            files: vec![f.to_string_lossy().into()],
            ..Default::default()
        };
        let c = build_content(&o, Some("piped\n".into())).unwrap();
        assert!(c.starts_with("```\npiped\n```\n\nFile "));
        assert!(c.contains("file text"));
        assert!(c.ends_with("\n\nsummarize"));
        let bad = Opts {
            files: vec!["Z:/nope.txt".into()],
            ..Default::default()
        };
        assert!(build_content(&bad, None).is_err());
        let _ = std::fs::remove_file(f);
    }

    #[test]
    fn repl_commands() {
        let dir = std::env::temp_dir().join(format!("hey-repl-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db = Db::open(&dir.join("t.db")).unwrap();
        let models = vec![
            json!({"id": "a", "display_name": "Alpha", "capabilities": {"tools": true, "thinking": "toggle"}}),
            json!({"id": "b", "display_name": "Beta", "capabilities": {"tools": false, "thinking": "none"}}),
        ];
        let mut s = Session {
            c: Client::for_test("http://127.0.0.1:9"),
            o: Opts {
                tools: Some(true),
                ..Default::default()
            },
            s: Settings::default(),
            st: Style { on: false },
            m: models[0].clone(),
            models,
            messages: vec![json!({"role": "user", "content": "hi"})],
            db: Some(db),
            chat: None,
            tools: None,
            online: true,
        };
        s.setup_tools();
        assert!(s.tools.is_some());
        assert!(s.command("/think on") && s.o.think == Some(true));
        assert!(s.body(true)["reasoning_effort"] == "medium");
        assert!(s.command("/model beta") && s.m["id"] == "b");
        assert!(
            s.tools.is_none(),
            "Beta has no tool support, so tools turn off"
        );
        assert!(
            s.command("/model nothing") && s.m["id"] == "b",
            "an unknown name keeps the model"
        );
        assert!(s.command("/model alpha") && s.tools.is_some());
        // /save writes the saved chat as markdown in the current folder.
        let r = Round {
            text: "hello".into(),
            ..Default::default()
        };
        s.save("hi", &r, json!({}));
        let id = s.chat.as_ref().unwrap().id;
        let cwd = std::env::current_dir().unwrap();
        std::env::set_current_dir(&dir).unwrap();
        assert!(s.command("/save"));
        std::env::set_current_dir(cwd).unwrap();
        let md = std::fs::read_to_string(dir.join(format!("hey-chat-{id}.md"))).unwrap();
        assert!(md.contains("## You\n\nhi\n\n## Assistant\n\nhello"), "{md}");
        assert!(s.command("/clear") && s.messages.is_empty() && s.chat.is_none());
        assert!(s.command("/nope"));
        assert!(!s.command("/exit"));
        assert_eq!(
            chat_title("line one\nthe real question"),
            "the real question"
        );
        assert_eq!(chat_title(&"x".repeat(70)).chars().count(), 61);
    }

    #[test]
    fn streamed_tool_call_pieces_join_by_index() {
        let mut c = vec![];
        add_call_delta(
            &mut c,
            &json!({"index": 0, "id": "a", "function": {"name": "list_dir", "arguments": "{\"pa"}}),
        );
        add_call_delta(
            &mut c,
            &json!({"index": 1, "id": "b", "function": {"name": "make_dir", "arguments": "{}"}}),
        );
        add_call_delta(
            &mut c,
            &json!({"index": 0, "function": {"arguments": "th\": \".\"}"}}),
        );
        assert_eq!(
            (c[0].name.as_str(), c[0].args.as_str(), c[1].name.as_str()),
            ("list_dir", "{\"path\": \".\"}", "make_dir")
        );
    }

    #[test]
    fn error_codes() {
        assert_eq!(
            api_error(
                &json!({"error":{"code":"model_not_found","message":"x"}}),
                404
            )
            .1,
            NOT_FOUND
        );
        assert_eq!(
            api_error(
                &json!({"error":{"code":"invalid_parameter","message":"x"}}),
                400
            )
            .1,
            ERROR
        );
    }
}
