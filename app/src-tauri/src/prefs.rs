//! Settings pages (PLAN 8.4, 25). Values are checked by `Settings::set_key`, the same check as
//! `hey config set`. After a save the running engine reads the file again.
use hey::setup::{self, Keys};
use hey_core::settings::{SECRET_KEYS, Settings};
use serde_json::{Value, json};

type Res<T> = Result<T, String>;

/// The engine reads settings.json again. Returns the keys that need an engine restart.
async fn reload() -> Vec<String> {
    let Some((_, c)) = super::engine().await else {
        return vec![];
    };
    let Ok(r) = c.post("/hey/settings/reload").send().await else {
        return vec![];
    };
    let v: Value = r.json().await.unwrap_or_default();
    v["restart"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|k| k.as_str().map(String::from))
        .collect()
}

fn system() -> Value {
    let k = Keys::real();
    json!({
        "path": setup::path_on(&k, &setup::cli_dir()),
        "cli_dir": setup::cli_dir(),
        "login": setup::run_state(&k, setup::LOGIN),
        "background": setup::run_state(&k, setup::BACKGROUND),
        "stale": setup::stale(&k, &setup::cli_dir()),
    })
}

#[tauri::command]
pub fn settings_get() -> Res<Value> {
    let s = Settings::load()?;
    let mut v = serde_json::to_value(&s).map_err(|e| e.to_string())?;
    // Exa and Tavily keys never go back to the window: only whether they are set.
    for k in SECRET_KEYS {
        v[*k] = v[*k].is_string().into();
    }
    v["system"] = system();
    v["hf_token"] = hey::win::cred_read(&hey::engine::downloads::hf_token_target())
        .is_some()
        .into();
    v["paths"] = json!({"data": hey_core::paths::data_dir(), "logs": hey_core::paths::logs_dir(), "app": hey_core::paths::app_dir(), "images": s.images_dir(), "image_models": s.image_models_dir(), "taesd": hey::engine::images::taesd(&s.image_models_dir())});
    v["version"] = env!("CARGO_PKG_VERSION").into();
    Ok(v)
}

/// One setting, as text (the same words as `hey config set`). Returns the keys that need a restart.
#[tauri::command]
pub async fn settings_set(key: String, value: String) -> Res<Vec<String>> {
    let mut s = Settings::load()?;
    s.set_key(&key, &value)?;
    s.save()?;
    Ok(reload().await)
}

/// The PATH entry, start at login (tray app) and background mode (engine only, API always on).
#[tauri::command]
pub fn system_set(what: String, on: bool) -> Res<Value> {
    let k = Keys::real();
    match what.as_str() {
        "path" => setup::set_path(&k, &setup::cli_dir(), on)?,
        "login" => setup::set_run(&k, setup::LOGIN, on)?,
        "background" => setup::set_run(&k, setup::BACKGROUND, on)?,
        _ => return Err(format!("Unknown switch '{what}'.")),
    }
    Ok(system())
}

/// The Hey folder moved: PATH and start at login point at this folder again.
#[tauri::command]
pub fn system_fix() -> Res<()> {
    setup::fix_stale(&Keys::real(), &setup::cli_dir())
}

/// Before the user deletes Hey (`hey cleanup`). With `delete` the CLI also deletes the chats and
/// settings after this app closed its files. Hey quits in both cases.
#[tauri::command]
pub async fn cleanup(app: tauri::AppHandle, delete: bool) -> Res<()> {
    if delete {
        let exe = super::engine_exe().ok_or("cli\\hey.exe is missing.")?;
        hey::win::spawn_detached(&exe, &["cleanup", "--delete-data"]).map_err(|e| e.to_string())?;
    } else {
        hey::cli::cmds::stop(&Settings::load()?).await;
        setup::remove_all(&Keys::real(), &setup::cli_dir())?;
    }
    app.exit(0);
    Ok(())
}

/// A new random API key (old clients stop working). Returns the key for Copy.
#[tauri::command]
pub async fn api_key_new() -> Res<String> {
    let key = format!("hey-{}", hey::engine::random_key());
    let mut s = Settings::load()?;
    s.api_key = Some(key.clone());
    s.save()?;
    reload().await;
    Ok(key)
}

/// The Hugging Face token goes to Windows Credential Manager, never to settings.json. None = remove.
#[tauri::command]
pub fn hf_token_set(token: Option<String>) -> Res<()> {
    let target = hey::engine::downloads::hf_token_target();
    match token
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
    {
        Some(t) => hey::win::cred_write(&target, &t),
        None => {
            hey::win::cred_delete(&target);
            Ok(())
        }
    }
}

/// Stops the engine and starts it again, for settings it reads only at start.
#[tauri::command]
pub async fn restart_engine() -> Res<()> {
    let s = Settings::load()?;
    hey::cli::cmds::stop(&s).await;
    super::spawn_engine()
}

/// Where the chat backups go.
pub fn backup_dir(s: &Settings) -> std::path::PathBuf {
    s.backup_dir.as_ref().map_or_else(
        || hey_core::db::backup_dir(&hey_core::db::default_path()),
        std::path::PathBuf::from,
    )
}

/// Opens the logs or data folder in Explorer.
#[tauri::command]
pub fn open_dir(which: String) -> Res<()> {
    let p = match which.as_str() {
        "logs" => hey_core::paths::logs_dir(),
        "data" => hey_core::paths::data_dir(),
        "images" => Settings::load()?.images_dir(),
        "image_models" => Settings::load()?.image_models_dir(),
        "voice_models" => Settings::load()?.voice_models_dir(),
        "backups" => {
            let s = Settings::load()?;
            let dir = backup_dir(&s);
            // The user's own folder is never created: its drive may be missing.
            if s.backup_dir.is_some() && !dir.is_dir() {
                return Err(format!("The folder {} was not found.", dir.display()));
            }
            dir
        }
        _ => return Err(format!("Unknown folder '{which}'.")),
    };
    let _ = std::fs::create_dir_all(&p);
    std::process::Command::new("explorer")
        .arg(&p)
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// Save as for a picture (PLAN 15.2): `file` is a name in the pictures folder. None = cancelled.
#[tauri::command]
pub async fn save_picture(app: tauri::AppHandle, file: String) -> Res<Option<String>> {
    use tauri_plugin_dialog::DialogExt;
    if file.contains(['/', '\\', ':']) || file.contains("..") || !file.ends_with(".png") {
        return Err(format!("'{file}' is not a picture name."));
    }
    let src = Settings::load()?.images_dir().join(&file);
    use tauri::Manager;
    let ui = app.state::<super::Ui>();
    ui.hold.store(true, std::sync::atomic::Ordering::SeqCst); // the quick window stays open under the dialog
    let picked = app
        .dialog()
        .file()
        .set_file_name(&file)
        .add_filter("PNG picture", &["png"])
        .blocking_save_file();
    ui.hold.store(false, std::sync::atomic::Ordering::SeqCst);
    let Some(path) = picked else { return Ok(None) };
    let path = path.into_path().map_err(|e| e.to_string())?;
    std::fs::copy(&src, &path).map_err(|e| format!("Could not save {}: {e}", path.display()))?;
    Ok(Some(path.display().to_string()))
}

/// A folder picker (models folder, onboarding). None = cancelled.
#[tauri::command]
pub async fn pick_folder(app: tauri::AppHandle) -> Res<Option<String>> {
    use tauri_plugin_dialog::DialogExt;
    Ok(app
        .dialog()
        .file()
        .blocking_pick_folder()
        .and_then(|p| p.into_path().ok())
        .map(|p| p.to_string_lossy().into_owned()))
}

/// A backup file from any folder, for example from another PC. None = cancelled.
#[tauri::command]
pub async fn pick_backup(app: tauri::AppHandle) -> Res<Option<String>> {
    use tauri_plugin_dialog::DialogExt;
    Ok(app
        .dialog()
        .file()
        .add_filter("Hey backup", &["db"])
        .blocking_pick_file()
        .and_then(|p| p.into_path().ok())
        .map(|p| p.to_string_lossy().into_owned()))
}

/// First-run setup (PLAN 8.5): what this PC has.
#[tauri::command]
pub fn pc_info() -> Res<Value> {
    let s = Settings::load()?;
    let (total, free) = hey::win::ram();
    let cpu = hey::win::reg_text(
        true,
        r"HARDWARE\DESCRIPTION\System\CentralProcessor\0",
        "ProcessorNameString",
    )
    .unwrap_or_default();
    let dir = s.models_dir();
    let _ = std::fs::create_dir_all(&dir);
    Ok(json!({
        "cpu": cpu.trim(),
        "threads": std::thread::available_parallelism().map(|n| n.get()).unwrap_or(0),
        "ram_total": total,
        "ram_free": free,
        "disk_free": hey::win::free_bytes(&dir),
        "models_dir": dir,
    }))
}
