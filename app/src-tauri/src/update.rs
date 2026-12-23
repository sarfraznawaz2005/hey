//! App updates in the desktop app (PLAN 43): the daily check with a Windows notification, and the
//! Update button in Settings > About. The work is in `hey::selfupdate`.
use hey::engine::log;
use hey::selfupdate::{self, Release};
use hey_core::{paths, settings::Settings};
use serde::Serialize;
use std::sync::Mutex;
use std::time::Duration;
use tauri::{AppHandle, Manager};
use tauri_plugin_notification::NotificationExt;

type Res<T> = Result<T, String>;

#[derive(Clone, Default, Serialize)]
pub struct Info {
    found: Option<Release>,
    /// "" | downloading | waiting (an answer still runs) | closing
    state: &'static str,
    done: u64,
    error: Option<String>,
}

#[derive(Default)]
pub struct UpdateState(Mutex<Info>);

fn set(app: &AppHandle, f: impl FnOnce(&mut Info)) -> Info {
    let s = app.state::<UpdateState>();
    let mut i = s.0.lock().unwrap();
    f(&mut i);
    i.clone()
}

#[tauri::command]
pub fn update_info(app: AppHandle) -> Info {
    set(&app, |_| {})
}

#[tauri::command]
pub async fn update_check(app: AppHandle) -> Res<Info> {
    if !selfupdate::allowed() {
        return Err("The dev version does not update itself.".into());
    }
    let found = selfupdate::look(&selfupdate::http()).await?;
    Ok(set(&app, |i| {
        if i.state.is_empty() {
            i.found = found;
            i.error = None;
        }
    }))
}

/// Downloads the found version, waits for running answers, then hands over to the helper and closes Hey.
#[tauri::command]
pub fn update_install(app: AppHandle) -> Res<Info> {
    let mut go = None;
    let info = set(&app, |i| {
        if i.state.is_empty() && i.found.is_some() {
            *i = Info {
                found: i.found.take(),
                state: "downloading",
                ..Info::default()
            };
            go = i.found.clone();
        }
    });
    let r = go.ok_or("There is no newer version, or an update already runs.")?;
    tauri::async_runtime::spawn(async move {
        if let Err(e) = install(&app, &r).await {
            log(&format!("Update to {}: {e}", r.version));
            set(&app, |i| {
                i.state = "";
                i.error = Some(e);
            });
        }
    });
    Ok(info)
}

async fn install(app: &AppHandle, r: &Release) -> Res<()> {
    let dir = paths::app_dir();
    let on = |done| {
        set(app, |i| i.done = done);
    };
    selfupdate::prepare(&selfupdate::http(), r, &dir, on).await?;
    set(app, |i| i.state = "waiting");
    while busy().await {
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    set(app, |i| i.state = "closing");
    selfupdate::hand_over(&dir)?;
    app.exit(0);
    Ok(())
}

async fn busy() -> bool {
    let Some((_, c)) = super::engine().await else {
        return false;
    };
    let Ok(r) = c.get("/hey/status").send().await else {
        return false;
    };
    let v: serde_json::Value = r.json().await.unwrap_or_default();
    v["active_requests"].as_u64().unwrap_or(0) > 0
}

fn note(app: &AppHandle, title: &str, text: &str) -> bool {
    let r = app.notification().builder().title(title).body(text).show();
    super::tray_log(&format!("update note '{title}' {r:?}"));
    r.is_ok()
}

/// After an update: says if it worked.
pub fn after_start(app: &AppHandle) {
    let has = |f: &str| std::env::args().any(|a| a == f);
    let now = env!("CARGO_PKG_VERSION");
    if has(selfupdate::UPDATED) {
        note(
            app,
            "Hey is updated",
            &format!("You now have version {now}."),
        );
    } else if has(selfupdate::FAILED) {
        note(
            app,
            "The update did not work",
            &format!("Hey still has version {now}. Your chats and models are fine."),
        );
    }
}

/// One minute after the start and then once a day. One notification per version.
pub async fn daily(app: AppHandle) {
    let wait = if paths::is_dev() { 5 } else { 60 };
    tokio::time::sleep(Duration::from_secs(wait)).await;
    if set(&app, |_| {}).state.is_empty() {
        selfupdate::tidy(&paths::app_dir());
    }
    let told = paths::data_dir().join("update-told");
    loop {
        if selfupdate::allowed() && Settings::load().is_ok_and(|s| s.update_check) {
            match update_check(app.clone()).await {
                Ok(Info { found: Some(r), .. }) => {
                    let new = std::fs::read_to_string(&told).unwrap_or_default() != r.version;
                    let text = "Open Hey > Settings > About, and click Update.";
                    if new && note(&app, &format!("Hey {} is ready", r.version), text) {
                        let _ = std::fs::write(&told, &r.version);
                    }
                }
                Ok(_) => {}
                Err(e) => log(&format!("Update check: {e}")),
            }
        }
        tokio::time::sleep(Duration::from_secs(24 * 3600)).await;
    }
}
