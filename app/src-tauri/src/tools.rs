//! Tools in the desktop app (PLAN 22). The UI runs the tool loop; each tool runs here with the
//! same `Tools` gate as the CLI. A question goes to the window as a card ("tool-ask") and waits
//! for `tool_answer`. When the window is hidden or not in front, Windows shows a notification.
use hey::cli::tools::{Answer, Ask, Tools};
use hey_core::settings::Settings;
use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use tauri::{Emitter, Manager, UserAttentionType, WebviewWindow};
use tauri_plugin_notification::NotificationExt;

type Res<T> = Result<T, String>;

/// One `Tools` per window and chat while the app runs, so "Always" lasts for that chat's session
/// and a question goes to the window that asked.
#[derive(Default)]
pub struct ToolState {
    per_chat: Mutex<HashMap<(String, i64), Arc<ChatTools>>>,
    waiting: Arc<Mutex<HashMap<u64, mpsc::Sender<Answer>>>>,
}

struct ChatTools {
    tools: tokio::sync::Mutex<Tools>,
    /// The user pressed Stop: ends the tool that runs now, never a later one.
    stop: tokio::sync::Notify,
}

static NEXT: AtomicU64 = AtomicU64::new(1);

/// `<app folder>\workspace`. Made on the first tool that needs a folder (in `Tools::call`).
pub fn work_dir() -> PathBuf {
    hey_core::paths::app_dir().join("workspace")
}

#[derive(Serialize, Clone)]
struct AskEvent {
    id: u64,
    chat_id: i64,
    text: String,
    question: String,
    always: Option<String>,
}

fn asker(
    win: WebviewWindow,
    chat_id: i64,
    waiting: Arc<Mutex<HashMap<u64, mpsc::Sender<Answer>>>>,
) -> hey::cli::tools::Asker {
    Box::new(move |ask: &Ask| {
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = mpsc::channel();
        waiting.lock().unwrap().insert(id, tx);
        let ev = AskEvent {
            id,
            chat_id,
            text: ask.text.clone(),
            question: ask.question.into(),
            always: ask.always.map(String::from),
        };
        if win.emit_to(win.label(), "hey://tool-ask", ev).is_err() {
            waiting.lock().unwrap().remove(&id);
            return Answer::No;
        }
        let away = !win.is_visible().unwrap_or(false) || !win.is_focused().unwrap_or(false);
        if away {
            let first = ask
                .text
                .lines()
                .next()
                .unwrap_or("")
                .chars()
                .take(120)
                .collect::<String>();
            let _ = win
                .app_handle()
                .notification()
                .builder()
                .title("Hey is waiting for your OK")
                .body(first)
                .show();
            let _ = win.request_user_attention(Some(UserAttentionType::Informational));
        }
        // The answer can take minutes: give this runtime thread's other work to other threads while waiting.
        let a = tokio::task::block_in_place(|| rx.recv().unwrap_or(Answer::No));
        waiting.lock().unwrap().remove(&id);
        a
    })
}

#[derive(Serialize)]
pub struct ToolsInfo {
    on: bool,
    web: bool,
    schemas: Value,
    note: String,
    web_schemas: Value,
    web_note: String,
}

/// The switch states, the tool lists and the system notes (all tools, or web only).
#[tauri::command]
pub fn tools_info() -> Res<ToolsInfo> {
    let s = Settings::load()?;
    let mut t = Tools::new(
        work_dir(),
        false,
        Default::default(),
        Box::new(|_| Answer::No),
    );
    let note = t.system_note();
    t.web_only = true;
    Ok(ToolsInfo {
        on: s.app_tools,
        web: s.web_tools,
        schemas: hey::cli::tools::schemas(),
        note,
        web_schemas: hey::cli::tools::schemas_for(true),
        web_note: t.system_note(),
    })
}

/// The globe button: web_search and web_fetch without the wrench (PLAN 23).
#[tauri::command]
pub fn web_set(on: bool) -> Res<()> {
    let mut s = Settings::load()?;
    s.web_tools = on;
    s.save()
}

#[tauri::command]
pub fn tools_set(on: bool) -> Res<()> {
    let mut s = Settings::load()?;
    s.app_tools = on;
    s.save()
}

#[derive(Serialize)]
pub struct ToolResult {
    text: String,
    bad_args: bool,
    summary: String,
    /// The time the tool ran, without the wait for the user's answer.
    ms: u64,
}

#[tauri::command]
pub async fn tool_call(
    win: WebviewWindow,
    st: tauri::State<'_, ToolState>,
    chat_id: i64,
    name: String,
    args: String,
    web_only: bool,
) -> Res<ToolResult> {
    let chat = {
        let mut map = st.per_chat.lock().unwrap();
        map.entry((win.label().to_string(), chat_id))
            .or_insert_with(|| {
                let s = Settings::load().unwrap_or_default();
                let mut t = Tools::new(
                    work_dir(),
                    false,
                    s.tool_trust.clone(),
                    asker(win.clone(), chat_id, st.waiting.clone()),
                );
                t.web.exa_key = s.exa_api_key.filter(|k| !k.is_empty());
                t.web.place = s.location;
                t.web.tavily_key = s.tavily_api_key.filter(|k| !k.is_empty());
                Arc::new(ChatTools {
                    tools: tokio::sync::Mutex::new(t),
                    stop: Default::default(),
                })
            })
            .clone()
    };
    let stopped = chat.stop.notified();
    let mut t = chat.tools.lock().await;
    t.web_only = web_only; // the wrench may change between calls
    let minutes = Settings::load().map_or(5, |s| s.tool_minutes); // read each time: no restart needed
    t.limit = std::time::Duration::from_secs(60 * minutes as u64);
    let mut summary = String::new();
    let mut on_start = |s: &str| summary = s.to_string();
    // Dropping the call ends its work: a command and everything it started, or a web request.
    let o = tokio::select! {
        o = t.call(&name, &args, &mut on_start) => o,
        _ = stopped => return Err("Stopped.".into()),
    };
    Ok(ToolResult {
        text: o.text,
        bad_args: o.bad_args,
        ms: o.took.as_millis() as u64,
        summary,
    })
}

/// The Stop button while a tool runs.
#[tauri::command]
pub fn tool_stop(win: WebviewWindow, st: tauri::State<'_, ToolState>, chat_id: i64) {
    let key = (win.label().to_string(), chat_id);
    if let Some(c) = st.per_chat.lock().unwrap().get(&key) {
        c.stop.notify_waiters();
    }
}

/// The card's answer: "yes", "always" or anything else (no).
#[tauri::command]
pub fn tool_answer(st: tauri::State<'_, ToolState>, id: u64, answer: String) {
    if let Some(tx) = st.waiting.lock().unwrap().remove(&id) {
        let _ = tx.send(match answer.as_str() {
            "yes" => Answer::Yes,
            "always" => Answer::Always,
            _ => Answer::No,
        });
    }
}

/// Opens the work folder in Explorer (made first, so Explorer does not fail).
#[tauri::command]
pub fn open_workspace() -> Res<()> {
    let d = work_dir();
    std::fs::create_dir_all(&d).map_err(|e| e.to_string())?;
    std::process::Command::new("explorer.exe")
        .arg(&d)
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}
