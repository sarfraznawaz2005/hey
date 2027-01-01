//! Hey desktop (PLAN 8): tray icon, quick window, full window. The UI talks to the engine over
//! HTTP; chats live in hey.db. Windows hide instead of closing; only Quit exits.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod attach;
mod formula;
mod ocr;
mod pdf;
mod prefs;
mod tools;
mod tray;
mod update;
mod voice;

use hey::cli::client::is_hey;
use hey_core::db::{Chat, ChatPatch, Db, Message};
use hey_core::settings::Settings;
use serde::Serialize;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use tauri::tray::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, RunEvent, WebviewWindow, WindowEvent};
use tauri_plugin_notification::NotificationExt;

struct State(Mutex<Db>);
type Res<T> = Result<T, String>;

fn db<T, E: std::fmt::Display>(
    s: &tauri::State<State>,
    f: impl FnOnce(&Db) -> Result<T, E>,
) -> Res<T> {
    let guard = s.0.lock().map_err(|e| e.to_string())?;
    f(&guard).map_err(|e| format!("Chat storage error: {e}"))
}

#[derive(Serialize)]
struct EngineInfo {
    base: String,
    key: Option<String>,
    /// Hey answers at `base`. False: it is starting, ask again.
    ready: bool,
}

/// `cli\hey.exe` in the portable folder; next to this exe in dev (`target\debug\hey.exe`).
/// Never this exe itself: names ignore case, so `hey.exe` next to `Hey.exe` is `Hey.exe`.
fn engine_exe() -> Option<PathBuf> {
    let me = std::env::current_exe().ok()?;
    let here = me.parent()?.to_path_buf();
    let same = |p: &PathBuf| p.canonicalize().ok() == me.canonicalize().ok();
    [
        hey_core::paths::app_dir().join("cli").join("hey.exe"),
        here.join("hey.exe"),
    ]
    .into_iter()
    .find(|p| p.is_file() && !same(p))
}

/// Where the engine listens. Starts it hidden when it does not run; the UI then asks again until
/// it is ready, because the engine takes another port when api_port is in use.
/// The UI calls this before each send, so an engine that exited on idle comes back.
#[tauri::command(async)]
fn engine_info() -> Res<EngineInfo> {
    let s = Settings::load().map_err(|e| e.to_string())?;
    let key = s.api_key.clone().filter(|k| !k.is_empty());
    let base = |p: u16| format!("http://127.0.0.1:{p}");
    if let Some(f) = hey::engine::read_engine_file()
        && is_hey(f.port)
    {
        return Ok(EngineInfo {
            base: base(f.port),
            key,
            ready: true,
        });
    }
    if is_hey(s.api_port) {
        return Ok(EngineInfo {
            base: base(s.api_port),
            key,
            ready: true,
        });
    }
    // Both windows ask at start-up: only the first starts the engine.
    static SPAWNED: Mutex<Option<Instant>> = Mutex::new(None);
    let mut last = SPAWNED.lock().map_err(|e| e.to_string())?;
    if last.is_some_and(|t| t.elapsed() < Duration::from_secs(30)) {
        return Ok(EngineInfo {
            base: base(s.api_port),
            key,
            ready: false,
        });
    }
    *last = Some(Instant::now());
    spawn_engine()?;
    Ok(EngineInfo {
        base: base(s.api_port),
        key,
        ready: false,
    })
}

/// Starts `hey.exe serve` hidden. The auto flag makes an unused engine exit after the idle time
/// + 1 min (PLAN 3), unless background mode is on.
fn spawn_engine() -> Res<()> {
    let exe = engine_exe()
        .ok_or("The Hey engine (cli\\hey.exe) is missing. Rebuild or re-copy the Hey folder.")?;
    hey::win::spawn_detached(&exe, &["serve", hey::cli::args::AUTO_SERVE_FLAG]).map_err(|e| {
        let msg = format!("Could not start the engine ({}): {e}", exe.display());
        hey::logs::append("desktop.log", &format!("{} {msg}", hey::engine::unix_now()));
        msg
    })
}

/// Models page: selects a model file in Explorer. `rel` is the path below the models folder.
#[tauri::command]
fn show_in_folder(rel: String) -> Res<()> {
    use std::os::windows::process::CommandExt;
    use std::path::Component;
    let rel = std::path::Path::new(&rel);
    // Only plain names: the path must stay inside the models folder.
    if rel.components().any(|c| !matches!(c, Component::Normal(_))) {
        return Err("Bad model path.".into());
    }
    let path = rel
        .components()
        .fold(Settings::load()?.models_dir(), |p, c| p.join(c)); // \ separators for Explorer
    if !path.exists() {
        return Err(format!("{} does not exist.", path.display()));
    }
    std::process::Command::new("explorer.exe")
        .raw_arg(format!("/select,\"{}\"", path.display()))
        .spawn()
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// Export: the user picks the file in a Save dialog; the web view never names a path itself.
/// Async, so the blocking dialog runs off the main thread. Returns the saved path, None if cancelled.
#[tauri::command]
async fn export_file(app: tauri::AppHandle, name: String, text: String) -> Res<Option<String>> {
    use tauri_plugin_dialog::DialogExt;
    let ext = name
        .rsplit_once('.')
        .map(|(_, e)| e.to_lowercase())
        .unwrap_or_default();
    let kind = match ext.as_str() {
        "md" => "Markdown",
        _ => "Text",
    };
    // The Save dialog takes the focus; the quick window must not hide under it.
    let ui = app.state::<Ui>();
    ui.hold.store(true, Ordering::SeqCst);
    let picked = app
        .dialog()
        .file()
        .set_file_name(&name)
        .add_filter(kind, &[ext.as_str()])
        .blocking_save_file();
    ui.hold.store(false, Ordering::SeqCst);
    let Some(path) = picked else {
        return Ok(None);
    };
    let path = path.into_path().map_err(|e| e.to_string())?;
    std::fs::write(&path, text).map_err(|e| format!("Could not save {}: {e}", path.display()))?;
    Ok(Some(path.display().to_string()))
}

#[tauri::command]
fn list_chats(s: tauri::State<State>, query: Option<String>) -> Res<Vec<Chat>> {
    db(&s, |d| d.list_app_chats(query.as_deref()))
}

#[tauri::command]
fn get_chat(s: tauri::State<State>, id: i64) -> Res<Option<(Chat, Vec<Message>)>> {
    db(&s, |d| d.get_chat(id))
}

#[tauri::command]
fn create_chat(s: tauri::State<State>, chat: Chat) -> Res<Chat> {
    db(&s, |d| d.create_chat(&chat))
}

#[tauri::command]
fn update_chat(s: tauri::State<State>, id: i64, patch: ChatPatch) -> Res<()> {
    db(&s, |d| d.update_chat(id, &patch))
}

/// Runs a delete, then removes the attached pictures that no message links any more (PLAN 39).
fn deleting(s: &tauri::State<State>, f: impl FnOnce(&Db) -> hey_core::db::R<()>) -> Res<()> {
    db(s, |d| {
        let before = d.attachments()?;
        f(d)?;
        let after = d.attachments()?;
        before
            .difference(&after)
            .for_each(|n| hey::attach::forget(n));
        hey_core::db::R::Ok(())
    })
}

/// The page of the Preview button (PLAN 59). A model wrote it, so it gets an address of its own and may only run its own
/// scripts: no network, no files, no other frames, no Hey commands. The frame in the window has the same `sandbox`.
#[derive(Default)]
struct Preview(Mutex<(u64, String)>);
const PREVIEW_CSP: &str = "sandbox allow-scripts allow-forms; default-src 'none'; script-src 'unsafe-inline' 'unsafe-eval'; style-src 'unsafe-inline'; img-src data: blob:; font-src data:; form-action 'none'; base-uri 'none'";

/// Keeps the page (only the last one) and returns its address.
#[tauri::command]
fn preview_set(p: tauri::State<Preview>, html: String) -> String {
    let mut p = p.0.lock().unwrap();
    *p = (p.0 + 1, html);
    format!("http://heypreview.localhost/{}", p.0)
}

fn preview_page(
    app: &AppHandle,
    req: &tauri::http::Request<Vec<u8>>,
) -> tauri::http::Response<Vec<u8>> {
    let state = app.state::<Preview>();
    let p = state.0.lock().unwrap();
    let found = req.uri().path().trim_start_matches('/') == p.0.to_string();
    let r = tauri::http::Response::builder()
        .status(if found { 200 } else { 404 })
        .header("Content-Type", "text/html; charset=utf-8")
        .header("Content-Security-Policy", PREVIEW_CSP)
        .header("X-Content-Type-Options", "nosniff")
        .header("Cache-Control", "no-store");
    let body = if found {
        p.1.clone().into_bytes()
    } else {
        vec![]
    };
    r.body(body).unwrap()
}

/// A link in an answer: opens in the user's browser.
#[tauri::command]
fn open_link(url: String) -> Res<()> {
    hey::win::open_url(&url)
}

#[tauri::command]
fn delete_chat(s: tauri::State<State>, id: i64) -> Res<()> {
    deleting(&s, |d| d.delete_chat(id))
}

#[tauri::command]
fn delete_chats(s: tauri::State<State>, ids: Vec<i64>) -> Res<()> {
    deleting(&s, |d| d.delete_chats(&ids))
}

#[tauri::command]
fn save_message(s: tauri::State<State>, message: Message) -> Res<Message> {
    db(&s, |d| d.save_message(&message))
}

#[tauri::command]
fn delete_message(s: tauri::State<State>, id: i64) -> Res<()> {
    deleting(&s, |d| d.delete_message(id))
}

#[tauri::command]
fn delete_messages_after(s: tauri::State<State>, chat_id: i64, seq: i64) -> Res<()> {
    deleting(&s, |d| d.delete_messages_after(chat_id, seq))
}

/// Quick window and tray click state (PLAN 8.1, 8.2).
#[derive(Default)]
struct Ui {
    pinned: AtomicBool,
    /// A native dialog (Save, file picker) is open; its focus loss must not hide the quick window.
    hold: AtomicBool,
    quitting: AtomicBool,
    /// When the quick window last hid because it lost focus, and when the last double click came.
    times: Mutex<(Option<Instant>, Option<Instant>)>,
    /// Left button down on the tray icon.
    down: Mutex<Option<Instant>>,
    /// The quick window size the user picked (logical pixels), saved in quick-window.json.
    quick_size: Mutex<Option<(f64, f64)>>,
    save_pending: AtomicBool,
}

fn win(app: &AppHandle, label: &str) -> Option<WebviewWindow> {
    app.get_webview_window(label)
}

/// Hides a window and tells its page, which cannot see it (reading aloud stops).
fn tuck(w: &WebviewWindow) {
    let _ = w.hide();
    let _ = w.emit("hey://hidden", w.label());
}

fn show_main(app: &AppHandle) {
    if let Some(q) = win(app, "quick") {
        tuck(&q);
    }
    if let Some(m) = win(app, "main") {
        let _ = m.show();
        let _ = m.unminimize();
        let _ = m.set_focus();
        let _ = app.emit_to("main", "hey://shown", ());
    }
}

/// The first time Hey goes to the tray, a Windows notification says where it is. Never again after that.
fn tray_tip(app: &AppHandle) {
    let seen = hey_core::paths::data_dir().join("tray-tip-shown");
    if seen.exists() {
        return;
    }
    let r = app
        .notification()
        .builder()
        .title("Hey is still running")
        .body("Hey is in the tray, near the clock. Click its icon to open it. Right-click it to quit.")
        .show();
    tray_log(&format!("tray tip {r:?}"));
    if r.is_ok() {
        let _ = std::fs::write(seen, "");
    }
}

fn chat_file_note(app: &AppHandle, text: &str) {
    hey::engine::log(text);
    let n = app.notification().builder().title("Hey: your chats");
    let _ = n.body(text).show();
}

/// Backups and restores run one at a time: the hourly look and the About page can ask together.
static ONE: Mutex<()> = Mutex::new(());

/// Today's backup, if it is on and not there yet.
fn backup_now(s: &Settings) -> Res<()> {
    if !s.chat_backup {
        return Ok(());
    }
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let folder = s.backup_dir.as_deref().map(std::path::Path::new);
    hey_core::db::backup_daily(&hey_core::db::default_path(), folder).map(|_| ())
}

/// Settings > About: the folder and the last backup. Makes today's backup first if it is missing.
#[tauri::command(async)]
fn chat_backup() -> Res<serde_json::Value> {
    let s = Settings::load()?;
    let error = backup_now(&s).err();
    let dir = prefs::backup_dir(&s);
    Ok(serde_json::json!({"dir": dir, "last": hey_core::db::last_backup(&dir), "error": error}))
}

/// The backups to choose from, newest first.
#[tauri::command(async)]
fn backup_list() -> Res<Vec<hey_core::db::BackupFile>> {
    let s = Settings::load()?;
    Ok(hey_core::db::list_backups(
        &hey_core::db::default_path(),
        s.backup_dir.as_deref().map(std::path::Path::new),
    ))
}

/// Ok(true) = the settings came back too.
fn put_backup(app: &AppHandle, path: &str) -> Res<bool> {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    // Broken settings are no reason to refuse: the backup may be the cure.
    let now = Settings::load().unwrap_or_default();
    let state = app.state::<State>();
    let mut db = state.0.lock().map_err(|e| e.to_string())?;
    let Some(old) = db.restore(&hey_core::db::default_path(), std::path::Path::new(path))? else {
        return Ok(false);
    };
    old.restored(&now)
        .and_then(|s| s.save())
        .map(|_| true)
        .map_err(|e| format!("The chats are restored, but the settings are not: {e}"))
}

/// Chats and settings of a backup take the place of the present ones, which are saved first (PLAN 96).
/// Then the engine starts again and both windows load again.
#[tauri::command]
async fn backup_restore(app: AppHandle, path: String) -> Res<()> {
    let app2 = app.clone();
    let with_settings = tauri::async_runtime::spawn_blocking(move || put_backup(&app2, &path))
        .await
        .map_err(|e| e.to_string())??;
    if let Err(e) = prefs::restart_engine().await {
        hey::engine::log(&format!("Engine start after a restore failed: {e}"));
    }
    for l in ["quick", "main"] {
        if let Some(w) = win(&app, l) {
            let _ = w.eval("location.reload()");
        }
    }
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(2)); // the window loads first
        toast(
            &app,
            if with_settings {
                "Your chats and settings are restored."
            } else {
                "Your chats are restored. This older backup has no settings in it."
            }
            .into(),
        );
    });
    Ok(())
}

/// Hey can run for weeks in the tray, so it looks every hour if today's backup is there (PLAN 38).
fn backups(app: &AppHandle) {
    let mut failures = 0;
    loop {
        let s = Settings::load().unwrap_or_default();
        let mut wait = 3600;
        if let Err(e) = backup_now(&s) {
            hey::engine::log(&format!("Chat backup failed: {e}"));
            failures += 1;
            match (&s.backup_dir, failures) {
                // A cloud or network folder may not be ready right after sign-in.
                (Some(_), 1) => wait = 120,
                (Some(_), 2) => chat_file_note(
                    app,
                    &format!(
                        "Hey could not back up your chats. {e} Hey tries again every hour. See Settings > About."
                    ),
                ),
                (None, 1) => chat_file_note(
                    app,
                    "Hey could not back up your chats. Quit Hey and open it again: it then checks the chat file.",
                ),
                _ => {}
            }
        } else {
            failures = 0;
        }
        std::thread::sleep(Duration::from_secs(wait));
    }
}

/// Shows the quick window next to the tray icon (PLAN 8.2).
fn show_quick(app: &AppHandle) {
    let Some(q) = win(app, "quick") else { return };
    tray_log("show quick");
    if let Some(r) = app.tray_by_id("hey").and_then(|t| t.rect().ok().flatten()) {
        let p = r.position.to_physical::<i32>(1.0);
        let s = r.size.to_physical::<i32>(1.0);
        let (cx, cy) = (p.x + s.width / 2, p.y + s.height / 2);
        let mon = app
            .monitor_from_point(cx as f64, cy as f64)
            .ok()
            .flatten()
            .or_else(|| app.primary_monitor().ok().flatten());
        if let (Some(mon), Ok(outer), Ok(inner)) = (mon, q.outer_position(), q.inner_position()) {
            let wa = mon.work_area();
            let work = tray::R {
                x: wa.position.x,
                y: wa.position.y,
                w: wa.size.width as i32,
                h: wa.size.height as i32,
            };
            let scale = mon.scale_factor();
            let gap = (8.0 * scale).round() as i32;
            // The user's last size (logical), else the default; smaller if this screen has less room.
            let size = app
                .state::<Ui>()
                .quick_size
                .lock()
                .unwrap()
                .unwrap_or(tray::QUICK_SIZE);
            let (w, h) = tray::fit_size(
                (
                    (size.0 * scale).round() as i32,
                    (size.1 * scale).round() as i32,
                ),
                work,
                gap,
            );
            let _ = q.set_size(tauri::PhysicalSize::new(w as u32, h as u32));
            // Positions are for the page; the window starts further out by its invisible frame.
            let (x, y) = tray::quick_pos(
                tray::R {
                    x: p.x,
                    y: p.y,
                    w: s.width,
                    h: s.height,
                },
                work,
                w,
                h,
                gap,
            );
            let _ = q.set_position(PhysicalPosition::new(
                x - (inner.x - outer.x),
                y - (inner.y - outer.y),
            ));
        }
    }
    let _ = q.show();
    let _ = q.set_focus();
    let _ = q.emit("hey://shown", ());
}

fn quick_size_file() -> PathBuf {
    hey_core::paths::data_dir().join("quick-window.json")
}

fn load_quick_size() -> Option<(f64, f64)> {
    let v: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(quick_size_file()).ok()?).ok()?;
    Some((v["width"].as_f64()?, v["height"].as_f64()?))
}

/// The user resized the quick window: remember the size, and write it once the drag settles.
fn on_quick_resized(w: &tauri::Window) {
    let (Ok(size), Ok(scale)) = (w.inner_size(), w.scale_factor()) else {
        return;
    };
    let app = w.app_handle();
    let ui = app.state::<Ui>();
    *ui.quick_size.lock().unwrap() = Some((size.width as f64 / scale, size.height as f64 / scale));
    if ui.save_pending.swap(true, Ordering::SeqCst) {
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(600));
        let ui = app.state::<Ui>();
        ui.save_pending.store(false, Ordering::SeqCst);
        if let Some((w, h)) = *ui.quick_size.lock().unwrap() {
            let _ = std::fs::write(
                quick_size_file(),
                serde_json::json!({"width": w.round(), "height": h.round()}).to_string(),
            );
        }
    });
}

fn tray_log(msg: &str) {
    if std::env::var_os("HEY_TRAY_LOG").is_some() {
        hey::engine::log(&format!("tray: {msg}"));
    }
}

/// A click on the tray icon toggles the quick window at once (user choice: speed over a
/// double-click action). Measured order: down, up, DOUBLE, up.
fn on_tray_up(app: &AppHandle) {
    let ui = app.state::<Ui>();
    let quick = win(app, "quick");
    let visible = quick
        .as_ref()
        .is_some_and(|q| q.is_visible().unwrap_or(false));
    let (hidden, double) = *ui.times.lock().unwrap();
    let down = *ui.down.lock().unwrap();
    let now = Instant::now();
    // The second click of a double click took the focus and hid the window: open it again,
    // so a double click acts like a single click.
    if tray::after_double(now, double) {
        if !visible {
            show_quick(app);
        }
        return;
    }
    if visible {
        if let Some(q) = quick {
            tuck(&q); // a pinned window, still open
        }
        return;
    }
    if tray::up_opens(now, down, hidden) {
        show_quick(app);
    }
}

/// Single click (QA) and the hotkey: toggle the quick window. `double` records a double click.
/// The dev-only `qa_tray` command drives the same code in QA.
fn on_tray_click(app: &AppHandle, double: bool) {
    if double {
        app.state::<Ui>().times.lock().unwrap().1 = Some(Instant::now());
        return;
    }
    match win(app, "quick") {
        Some(q) if q.is_visible().unwrap_or(false) => {
            tuck(&q);
        }
        _ => show_quick(app),
    }
}

/// The user pressed the selection key: the text goes into the quick window (PLAN 39). It is never logged.
fn show_selection(app: &AppHandle, text: Option<String>) {
    show_quick(app);
    let _ = app.emit_to("quick", "hey://selection", text.unwrap_or_default());
}

/// The engine, if it runs. Never starts it.
async fn engine() -> Option<(Settings, hey::cli::client::Client)> {
    let s = Settings::load().ok()?;
    let c = hey::cli::client::running(&s).await?;
    Some((s, c))
}

fn port_of(base: &str) -> u16 {
    base.rsplit(':')
        .next()
        .and_then(|p| p.parse().ok())
        .unwrap_or(0)
}

/// Copies text with Windows' clip.exe (no clipboard plugin needed for one menu item).
fn copy_text(text: &str) {
    use std::io::Write;
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    if let Ok(mut c) = std::process::Command::new("clip")
        .stdin(std::process::Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
    {
        if let Some(mut i) = c.stdin.take() {
            let _ = i.write_all(text.as_bytes());
        }
        let _ = c.wait();
    }
}

fn toast(app: &AppHandle, text: String) {
    show_main(app);
    let _ = app.emit_to("main", "hey://toast", text);
}

fn on_menu(app: &AppHandle, id: &str) {
    match id {
        "open" => show_main(app),
        "new" => {
            show_main(app);
            let _ = app.emit_to("main", "hey://new-chat", ());
        }
        "settings" => {
            show_main(app);
            let _ = app.emit_to("main", "hey://settings", ());
        }
        "quit" => quit(app.clone()),
        "copy_api" => {
            let app = app.clone();
            tauri::async_runtime::spawn(async move {
                match engine().await {
                    Some((_, c)) => copy_text(&format!("{}/v1", c.base)),
                    None => toast(
                        &app,
                        "The engine is not running. It starts with your next message.".into(),
                    ),
                }
            });
        }
        "unload" => {
            tauri::async_runtime::spawn(async move {
                if let Some((s, _)) = engine().await {
                    hey::cli::cmds::unload(&s).await;
                }
            });
        }
        _ if id.starts_with("load:") => {
            // Loads the model with a 1-token answer: the same RAM check and model swap rules as a chat.
            let (app, model) = (app.clone(), id["load:".len()..].to_string());
            tauri::async_runtime::spawn(async move {
                let Some((_, c)) = engine().await else { return };
                let body = serde_json::json!({"model": model, "messages": [{"role": "user", "content": "hi"}], "max_tokens": 1});
                let r = c
                    .post("/v1/chat/completions")
                    .header("x-hey-client", "desktop")
                    .json(&body)
                    .send()
                    .await;
                let err = match r {
                    Ok(r) if r.status().is_success() => return,
                    Ok(r) => r
                        .json::<serde_json::Value>()
                        .await
                        .ok()
                        .and_then(|v| v["error"]["message"].as_str().map(String::from)),
                    Err(e) => Some(e.to_string()),
                };
                let name = match c.get("/hey/status").send().await {
                    Ok(r) => r.json().await.map_or(model.clone(), |st| {
                        tray::MenuState::from(0, &st).name(&model).to_string()
                    }),
                    Err(_) => model,
                };
                toast(
                    &app,
                    format!("Could not load {name}: {}", err.unwrap_or_default()),
                );
            });
        }
        _ => {}
    }
}

/// Quit (PLAN 6.3): unload the model and stop the engine, then exit.
/// In background mode the engine keeps running (API always on): Quit only unloads.
fn quit(app: AppHandle) {
    let ui = app.state::<Ui>();
    if ui.quitting.swap(true, Ordering::SeqCst) {
        return;
    }
    for l in ["quick", "main"] {
        if let Some(w) = win(&app, l) {
            tuck(&w);
        }
    }
    tauri::async_runtime::spawn(async move {
        if let Ok(s) = Settings::load() {
            if hey::setup::run_state(&hey::setup::Keys::real(), hey::setup::BACKGROUND) == "off" {
                // Shutdown unloads all models and stops llama-server, then waits until the port closes.
                hey::cli::cmds::stop(&s).await;
            } else {
                hey::cli::cmds::unload(&s).await;
            }
        }
        app.exit(0);
    });
}

/// Every 0.5 s: tray icon state; leases for the visible windows (PLAN 6.3).
async fn watch(app: AppHandle, tray: TrayIcon) {
    let mut client: Option<hey::cli::client::Client> = None;
    let mut menu_state: Option<tray::MenuState> = None;
    let mut tooltip = String::new();
    let mut shown: Vec<&str> = vec![];
    let mut last_lease = Instant::now() - Duration::from_secs(60);
    // What the icon shows now, and the state the engine reports.
    let mut look = tray::Look::NoModel;
    let mut target = tray::Look::NoModel;
    let mut badged = false;
    let mut n: u64 = 0;
    loop {
        tokio::time::sleep(Duration::from_millis(500)).await;
        n += 1;
        let blink = n % 2 == 0;
        // The status poll runs every second; the blink every half second.
        if blink {
            if client.is_none() {
                client = engine().await.map(|e| e.1);
            }
            let mut state = tray::MenuState::default();
            let mut want = tray::Look::NoModel;
            let mut ram = 0;
            if let Some(c) = &client {
                let status = async {
                    c.get("/hey/status")
                        .send()
                        .await
                        .ok()?
                        .json::<serde_json::Value>()
                        .await
                        .ok()
                }
                .await;
                match status {
                    None => client = None,
                    Some(st) => {
                        let busy = st["active_requests"].as_u64().unwrap_or(0) > 0;
                        let loading = st["loading"].as_array().is_some_and(|a| !a.is_empty());
                        // Loading first: the question that waits for the load already counts as a running request.
                        // Then blue while writing, else green or red by what is in RAM (yellow while it loads).
                        want = if loading {
                            tray::Look::Loading
                        } else if busy {
                            tray::Look::Generating
                        } else if tray::loaded(&st).is_empty() {
                            tray::Look::NoModel
                        } else {
                            tray::Look::Loaded
                        };
                        state = tray::MenuState::from(port_of(&c.base), &st);
                        ram = st["ram"]["models_bytes"].as_u64().unwrap_or(0);
                    }
                }
            }
            if menu_state.as_ref() != Some(&state) {
                if let Ok(m) = tray::menu(&app, &state) {
                    let _ = tray.set_menu(Some(m));
                }
            }
            // The RAM number changes often: only the tooltip follows it, the menu is not built again.
            let text = state.tooltip(ram);
            if text != tooltip {
                let _ = tray.set_tooltip(Some(&text));
                tooltip = text;
            }
            menu_state = Some(state);
            target = want;
        }
        if target != look {
            tray_log(&format!("icon {target:?}"));
            let _ = tray.set_icon(Some(tray::icon(target)));
            look = target;
            badged = false;
        }
        // The same picture on the taskbar button of the main window; set again when the window shows.
        let main = win(&app, "main").filter(|w| w.is_visible().unwrap_or(false));
        match main {
            Some(w) if !badged => {
                let _ = w.set_icon(tray::icon(look));
                badged = true;
            }
            None => badged = false,
            _ => {}
        }
        // Leases: a visible quick window, or a visible, not minimized full window.
        let now: Vec<&str> = ["quick", "main"]
            .into_iter()
            .filter(|l| {
                win(&app, l).is_some_and(|w| {
                    w.is_visible().unwrap_or(false) && !w.is_minimized().unwrap_or(false)
                })
            })
            .collect();
        let Some(c) = &client else {
            shown = now;
            continue;
        };
        let opened = now.iter().any(|l| !shown.contains(l));
        let closed: Vec<&str> = shown.iter().filter(|l| !now.contains(l)).copied().collect();
        if opened || last_lease.elapsed() >= Duration::from_secs(30) {
            for l in &now {
                let _ = c
                    .post("/hey/lease")
                    .json(&serde_json::json!({"client": format!("desktop-{l}"), "ttl": 60}))
                    .send()
                    .await;
            }
            last_lease = Instant::now();
        }
        // A hidden window ends its lease now, so the idle time starts at once (not 60 s later).
        for l in closed {
            let _ = c
                .post("/hey/lease")
                .json(&serde_json::json!({"client": format!("desktop-{l}"), "ttl": 1}))
                .send()
                .await;
        }
        shown = now;
    }
}

#[tauri::command]
fn quick_hide(app: AppHandle) {
    if let Some(q) = win(&app, "quick") {
        tuck(&q);
    }
}

#[tauri::command]
fn quick_pin(ui: tauri::State<Ui>, on: bool) {
    ui.pinned.store(on, Ordering::SeqCst);
}

/// A native dialog opens from the quick window: keep it open while the dialog has focus.
#[tauri::command]
fn quick_hold(ui: tauri::State<Ui>, on: bool) {
    ui.hold.store(on, Ordering::SeqCst);
}

/// "Open in full window": the full window shows this chat, the quick window hides.
#[tauri::command]
fn open_full(app: AppHandle, chat_id: i64) {
    show_main(&app);
    let _ = app.emit_to("main", "hey://open-chat", chat_id);
}

/// Dev only (HEY_DEV=1): QA drives the tray without real mouse input.
/// `action`: "click", "double", "close:<window>", or a menu item id ("open", "unload", "quit", ...).
#[tauri::command]
fn qa_tray(app: AppHandle, action: String) -> Res<()> {
    if !hey_core::paths::is_dev() {
        return Err("qa_tray is only for dev QA".into());
    }
    match action.as_str() {
        "click" => on_tray_up(&app),
        "double" => on_tray_click(&app, true),
        // The window's close button (a real close request, so the hide-to-tray rule runs).
        id if id.starts_with("close:") => {
            if let Some(w) = win(&app, &id[6..]) {
                let _ = w.close();
            }
        }
        id if id.starts_with("select:") => show_selection(&app, Some(id[7..].to_string())),
        id => on_menu(&app, id),
    }
    Ok(())
}

/// Dev only (HEY_DEV=1): real window state for QA (the web page cannot see if its window is hidden).
#[tauri::command]
fn qa_windows(app: AppHandle, focus: Option<String>) -> Res<serde_json::Value> {
    if !hey_core::paths::is_dev() {
        return Err("qa_windows is only for dev QA".into());
    }
    let mut out = serde_json::Map::new();
    for l in ["quick", "main"] {
        if let Some(w) = win(&app, l) {
            let p = w.outer_position().map_err(|e| e.to_string())?;
            let s = w.outer_size().map_err(|e| e.to_string())?;
            let (ip, is) = (
                w.inner_position().map_err(|e| e.to_string())?,
                w.inner_size().map_err(|e| e.to_string())?,
            );
            let work = w.current_monitor().ok().flatten().map(|m| {
                let a = m.work_area();
                [
                    a.position.x,
                    a.position.y,
                    a.size.width as i32,
                    a.size.height as i32,
                ]
            });
            let tray = app
                .tray_by_id("hey")
                .and_then(|t| t.rect().ok().flatten())
                .map(|r| {
                    let (p, s) = (
                        r.position.to_physical::<i32>(1.0),
                        r.size.to_physical::<i32>(1.0),
                    );
                    [p.x, p.y, s.width, s.height]
                });
            out.insert(l.into(), serde_json::json!({
                "visible": w.is_visible().unwrap_or(false), "minimized": w.is_minimized().unwrap_or(false),
                "focused": w.is_focused().unwrap_or(false), "x": p.x, "y": p.y, "w": s.width, "h": s.height, "page": [ip.x, ip.y, is.width, is.height],
                "work": work, "tray": tray,
            }));
        }
    }
    out.insert(
        "pinned".into(),
        app.state::<Ui>().pinned.load(Ordering::SeqCst).into(),
    );
    if let Some(l) = focus {
        // A real OS focus change, so the quick window gets a real focus-loss event.
        if let Some(w) = win(&app, &l) {
            let _ = w.set_focus();
        }
    }
    Ok(out.into())
}

/// The folders of WebView2 that only hold copies. Not "Local Storage": the window's own choices are in it.
const CACHES: [&str; 8] = [
    "Default/Cache",
    "Default/Code Cache",
    "Default/GPUCache",
    "Default/DawnGraphiteCache",
    "Default/DawnWebGPUCache",
    "GrShaderCache",
    "GraphiteDawnCache",
    "ShaderCache",
];

fn webview_dir() -> PathBuf {
    let local = std::env::var_os("LOCALAPPDATA").unwrap_or_default();
    // The same name as `identifier` in tauri.conf.json.
    PathBuf::from(local)
        .join("app.hey.desktop")
        .join("EBWebView")
}

/// A mark: delete the cache at the next start. While the window is open, Windows locks these files.
fn cache_mark() -> PathBuf {
    hey_core::paths::runtime_dir().join("clear-window-cache")
}

fn folder_size(dir: &std::path::Path) -> u64 {
    let files = std::fs::read_dir(dir).into_iter().flatten().flatten();
    files
        .map(|f| match f.metadata() {
            Ok(m) if m.is_dir() => folder_size(&f.path()),
            Ok(m) => m.len(),
            Err(_) => 0,
        })
        .sum()
}

/// The size of the window's cache (0 when it goes at the next start). `clear` asks for that.
#[tauri::command]
fn window_cache(clear: bool) -> Res<u64> {
    if clear {
        std::fs::write(cache_mark(), "").map_err(|e| e.to_string())?;
    }
    if cache_mark().exists() {
        return Ok(0);
    }
    let root = webview_dir();
    Ok(CACHES.iter().map(|c| folder_size(&root.join(c))).sum())
}

/// Before the first window. If another start still locks a file, the mark stays for the next time.
fn clear_marked_cache(root: &std::path::Path, mark: &std::path::Path) {
    if !mark.exists() {
        return;
    }
    let dirs = CACHES.map(|c| root.join(c));
    dirs.iter().for_each(|d| drop(std::fs::remove_dir_all(d)));
    if !dirs.iter().any(|d| d.exists()) {
        let _ = std::fs::remove_file(mark);
    }
}

fn main() {
    // Background mode's Run value (PLAN 6.6): start the hidden engine and exit, no window.
    if std::env::args().any(|a| a == "--engine-only") {
        if let Err(e) = engine_info() {
            hey::engine::log(&format!("Start at login: {e}"));
        }
        return;
    }
    hey::logs::panic_to("desktop.log");
    // The PC went off during an app update: the helper repairs the folder and starts Hey again.
    if hey::selfupdate::interrupted(&hey_core::paths::app_dir()) {
        return;
    }
    // Some Windows 10 PCs do not have it. Without this message Hey would end without a word.
    if tauri::webview_version().is_err() {
        if hey::win::ask(
            "Hey needs \"WebView2 Runtime\" from Microsoft to show its window, and this PC does not have it.\n\n\
             1. Click OK. Your browser gets the small setup file from Microsoft.\n\
             2. Open that file and wait until it is ready.\n\
             3. Start Hey again.",
        ) {
            let _ = hey::win::open_url("https://go.microsoft.com/fwlink/p/?LinkId=2124703");
        }
        return;
    }
    hey::setup::remember(&hey::setup::Keys::real(), &hey::setup::cli_dir());
    let folder = Settings::load().ok().and_then(|s| s.backup_dir);
    let (db, db_note) = match Db::open_or_restore(
        &hey_core::db::default_path(),
        true,
        folder.as_deref().map(std::path::Path::new),
    ) {
        Ok(d) => d,
        Err(e) => {
            let msg = format!(
                "Hey cannot open its chat file in {}: {e}",
                hey_core::paths::data_dir().display()
            );
            panic!("{msg}"); // goes to desktop.log
        }
    };
    let _ = db.delete_old_cli_chats(hey_core::db::now_ms());
    // No sweep after a repair: the damaged file can still link pictures.
    if db_note.is_none()
        && !hey_core::paths::data_dir().join("hey-damaged.db").exists()
        && let Ok(mut used) = db.attachments()
        && let Ok(undo) = hey_core::db::undo_attachments(&hey_core::db::default_path())
    {
        used.extend(undo);
        hey::attach::sweep(&used);
    }
    clear_marked_cache(&webview_dir(), &cache_mark());
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .manage(tools::ToolState::default())
        .manage(voice::VoiceState::default())
        .manage(update::UpdateState::default())
        .manage(State(Mutex::new(db)))
        .manage(Preview::default())
        // Hey's window itself never opens the preview (a link dropped on it): in place of Hey's own page it could call
        // Hey's commands, because Tauri counts this address as its own (tested, `desktop_qa.mjs preview_safe`).
        .plugin(
            tauri::plugin::Builder::<tauri::Wry>::new("stay")
                .on_navigation(|_, url| {
                    !url.host_str().is_some_and(|h| h.starts_with("heypreview."))
                })
                .build(),
        )
        .register_uri_scheme_protocol("heypreview", |ctx, req| {
            preview_page(ctx.app_handle(), &req)
        })
        .manage(Ui {
            quick_size: Mutex::new(load_quick_size()),
            ..Ui::default()
        })
        .invoke_handler(tauri::generate_handler![
            attach::attach,
            attach::attach_stop,
            attach::formulas_ready,
            attach::search_ready,
            prefs::settings_get,
            prefs::settings_set,
            prefs::system_set,
            prefs::system_fix,
            prefs::cleanup,
            prefs::api_key_new,
            prefs::hf_token_set,
            prefs::restart_engine,
            prefs::open_dir,
            prefs::pick_folder,
            prefs::save_picture,
            prefs::pc_info,
            engine_info,
            export_file,
            list_chats,
            get_chat,
            create_chat,
            update_chat,
            delete_chat,
            delete_chats,
            preview_set,
            window_cache,
            chat_backup,
            backup_list,
            backup_restore,
            prefs::pick_backup,
            open_link,
            save_message,
            delete_message,
            delete_messages_after,
            quick_hide,
            quick_pin,
            quick_hold,
            open_full,
            qa_tray,
            qa_windows,
            show_in_folder,
            tools::tools_info,
            tools::tools_set,
            tools::web_set,
            tools::tool_call,
            tools::tool_answer,
            tools::tool_stop,
            tools::open_workspace,
            voice::voice_info,
            voice::voice_start,
            voice::voice_stop,
            voice::voice_cancel,
            update::update_info,
            update::update_check,
            update::update_install
        ])
        .setup(move |app| {
            let h = app.handle().clone();
            // A second Hey.exe shows this one and exits (PLAN 8.1).
            let h2 = h.clone();
            let first = hey::win::desktop_instance(
                &format!("{}-desktop", hey_core::paths::mutex_name()),
                move || {
                    let h3 = h2.clone();
                    let _ = h2.run_on_main_thread(move || show_main(&h3));
                },
            );
            if first.is_none() {
                std::process::exit(0);
            }
            let icon = hey_core::paths::runtime_dir().join("icon.png");
            let _ = std::fs::create_dir_all(hey_core::paths::runtime_dir());
            if let Err(e) = std::fs::write(&icon, include_bytes!("../icons/128x128.png"))
                .map_err(|e| e.to_string())
                .and_then(|_| hey::setup::register_toasts(&hey::setup::Keys::real(), &icon))
            {
                hey::engine::log(&format!("Windows notifications may not show: {e}"));
            }
            let tray = TrayIconBuilder::with_id("hey")
                .icon(tray::icon(tray::Look::NoModel))
                .tooltip("Hey")
                .menu(&tray::menu(&h, &tray::MenuState::default())?)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, e| on_menu(app, e.id().as_ref()))
                .on_tray_icon_event(|t, e| {
                    let app = t.app_handle();
                    match e {
                        TrayIconEvent::Click {
                            button: MouseButton::Left,
                            button_state,
                            ..
                        } => {
                            tray_log(&format!("click {button_state:?}"));
                            if button_state == MouseButtonState::Down {
                                *app.state::<Ui>().down.lock().unwrap() = Some(Instant::now());
                            } else {
                                on_tray_up(app);
                            }
                        }
                        TrayIconEvent::DoubleClick {
                            button: MouseButton::Left,
                            ..
                        } => {
                            tray_log("double click");
                            on_tray_click(app, true);
                        }
                        _ => {}
                    }
                })
                .build(app)?;
            tauri::async_runtime::spawn(watch(h.clone(), tray));
            if let Some(n) = &db_note {
                chat_file_note(&h, n);
            }
            let h6 = h.clone();
            std::thread::spawn(move || backups(&h6));
            update::after_start(&h);
            tauri::async_runtime::spawn(update::daily(h.clone()));
            // Logon start (Epic 6) passes --tray. A start by the user shows the window, unless the setting says no;
            // the first-run setup always shows.
            let quiet = Settings::load().is_ok_and(|s| s.start_in_tray && s.onboarded);
            if quiet || std::env::args().any(|a| a == "--tray") {
                tray_tip(&h);
            } else {
                show_main(&h);
            }
            if let Some(key) = Settings::load().ok().and_then(|s| s.selection_hotkey) {
                let h4 = h.clone();
                let r = hey_core::settings::parse_hotkey(&key).and_then(|(m, vk)| {
                    hey::win::global_hotkey(m, vk, move || {
                        let text = hey::win::selected_text();
                        let h5 = h4.clone();
                        let _ = h4.run_on_main_thread(move || show_selection(&h5, text));
                    })
                });
                if let Err(e) = r {
                    hey::engine::log(&format!("Selection hotkey {key} is off: {e}"));
                }
            }
            if let Some(key) = Settings::load().ok().and_then(|s| s.global_hotkey) {
                let h4 = h.clone();
                let r = hey_core::settings::parse_hotkey(&key).and_then(|(m, vk)| {
                    hey::win::global_hotkey(m, vk, move || {
                        let h5 = h4.clone();
                        let _ = h4.run_on_main_thread(move || on_tray_click(&h5, false));
                    })
                });
                if let Err(e) = r {
                    hey::engine::log(&format!("Global hotkey {key} is off: {e}"));
                }
            }
            Ok(())
        })
        .on_window_event(|w, e| {
            let app = w.app_handle();
            let ui = app.state::<Ui>();
            if let WindowEvent::Focused(f) = e {
                tray_log(&format!("{} focused {f}", w.label()));
            }
            match e {
                WindowEvent::CloseRequested { api, .. } => {
                    if ui.quitting.load(Ordering::SeqCst) {
                        return;
                    }
                    api.prevent_close();
                    if w.label() == "main"
                        && !Settings::load().map(|s| s.close_to_tray).unwrap_or(true)
                    {
                        quit(app.clone());
                    } else {
                        win(app, w.label()).iter().for_each(tuck);
                        if w.label() == "main" {
                            tray_tip(app);
                        }
                    }
                }
                // Only a resize by the user: Hey sets the size while the window is hidden.
                WindowEvent::Resized(_)
                    if w.label() == "quick" && w.is_visible().unwrap_or(false) =>
                {
                    on_quick_resized(w)
                }
                WindowEvent::Focused(false) if w.label() == "quick" => {
                    if !ui.pinned.load(Ordering::SeqCst)
                        && !ui.hold.load(Ordering::SeqCst)
                        && w.is_visible().unwrap_or(false)
                    {
                        win(app, w.label()).iter().for_each(tuck);
                        ui.times.lock().unwrap().0 = Some(Instant::now());
                    }
                }
                _ => {}
            }
        })
        .build(tauri::generate_context!())
        .expect("Hey desktop failed to start");
    app.run(|app, e| {
        // Hidden windows must not end the app; only Quit does.
        if let RunEvent::ExitRequested {
            api, code: None, ..
        } = e
            && !app.state::<Ui>().quitting.load(Ordering::SeqCst)
        {
            api.prevent_exit();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_cache_goes_at_the_next_start_and_the_choices_stay() {
        let d = std::env::temp_dir().join(format!("hey-webview-{}", std::process::id()));
        let mark = d.join("mark");
        for f in [
            "Default/Cache/Data/a",
            "ShaderCache/b",
            "Default/Local Storage/c",
        ] {
            std::fs::create_dir_all(d.join(f).parent().unwrap()).unwrap();
            std::fs::write(d.join(f), "12345").unwrap();
        }
        assert_eq!(folder_size(&d), 15);
        clear_marked_cache(&d, &mark);
        assert_eq!(folder_size(&d), 15, "no mark, nothing goes");
        std::fs::write(&mark, "").unwrap();
        clear_marked_cache(&d, &mark);
        assert_eq!((folder_size(&d), mark.exists()), (5, false));
        assert!(d.join("Default/Local Storage/c").exists());
        std::fs::remove_dir_all(&d).unwrap();
    }
}
