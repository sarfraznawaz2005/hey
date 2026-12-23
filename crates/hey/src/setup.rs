//! The PATH entry and start at login (PLAN 6.6, 6.7, 25). Only the current user's registry
//! (HKCU), so no admin. Start at login uses the `Run` key, not Task Scheduler (user decision).
//! Dev (`HEY_DEV=1`) and tests use their own keys, never the real PATH or Run key.
use hey_core::paths::{app_dir, is_dev, runtime_dir};
use std::path::{Path, PathBuf};

pub struct Keys {
    pub env: String,
    pub run: String,
    /// The old PATH value is saved here before each change.
    pub backup: PathBuf,
    /// The PATH entry Hey added, so Hey finds it again after its folder moved.
    pub entry: PathBuf,
    /// Name and icon for Windows notifications.
    pub toast: String,
}

impl Keys {
    pub fn real() -> Keys {
        if is_dev() {
            Keys {
                env: r"Software\Hey-dev\Environment".into(),
                run: r"Software\Hey-dev\Run".into(),
                backup: runtime_dir().join("path-backup.txt"),
                entry: runtime_dir().join("path-entry.txt"),
                toast: TOAST.into(),
            }
        } else {
            Keys {
                env: "Environment".into(),
                run: r"Software\Microsoft\Windows\CurrentVersion\Run".into(),
                backup: runtime_dir().join("path-backup.txt"),
                entry: runtime_dir().join("path-entry.txt"),
                toast: TOAST.into(),
            }
        }
    }
}

/// The identifier in tauri.conf.json. Windows drops notifications of an app it does not know, without an
/// error. An installer would register it; Hey has none, so it does this itself at each start.
const TOAST: &str = r"Software\Classes\AppUserModelId\app.hey.desktop";

pub fn register_toasts(k: &Keys, icon: &Path) -> Result<(), String> {
    crate::win::reg_set(&k.toast, "DisplayName", "Hey", 1)?;
    crate::win::reg_set(&k.toast, "IconUri", &icon.to_string_lossy(), 1)
}

/// Run value names: the tray app, and the engine alone (background mode: API always on).
pub const LOGIN: &str = "Hey";
pub const BACKGROUND: &str = "Hey Engine";

pub fn cli_dir() -> PathBuf {
    app_dir().join("cli")
}

fn same(a: &str, b: &Path) -> bool {
    let t = |s: &str| s.trim().trim_end_matches('\\').to_ascii_lowercase();
    t(a) == t(&b.to_string_lossy())
}

/// The PATH text with `dir` added at the end or removed. Every other entry stays as it was.
pub fn path_edit(old: &str, dir: &Path, on: bool) -> String {
    let mut parts: Vec<&str> = old
        .split(';')
        .filter(|p| !p.is_empty() && !same(p, dir))
        .collect();
    let d = dir.to_string_lossy();
    if on {
        parts.push(&d);
    }
    parts.join(";")
}

pub fn path_on(k: &Keys, dir: &Path) -> bool {
    crate::win::reg_get(&k.env, "Path").is_some_and(|(p, _)| p.split(';').any(|e| same(e, dir)))
}

/// Adds or removes `dir` in the user PATH. Keeps the value type (REG_EXPAND_SZ keeps `%VARS%`),
/// saves the old value in `<runtime>\path-backup.txt` first, and tells Windows.
pub fn set_path(k: &Keys, dir: &Path, on: bool) -> Result<(), String> {
    let (old, ty) = crate::win::reg_get(&k.env, "Path").unwrap_or((String::new(), 2));
    let mut new = path_edit(&old, dir, on);
    // The entry of the folder Hey was in before goes too.
    if let Some(gone) = recorded(k).filter(|g| !same(&dir.to_string_lossy(), g)) {
        new = path_edit(&new, &gone, false);
    }
    if on {
        if let Some(d) = k.entry.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let _ = std::fs::write(&k.entry, dir.to_string_lossy().as_bytes());
    } else {
        let _ = std::fs::remove_file(&k.entry);
    }
    if new == old {
        return Ok(());
    }
    if let Some(d) = k.backup.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    std::fs::write(&k.backup, &old).map_err(|e| format!("Cannot save the PATH backup: {e}"))?;
    crate::win::reg_set(&k.env, "Path", &new, ty)?;
    crate::win::broadcast_env();
    Ok(())
}

fn recorded(k: &Keys) -> Option<PathBuf> {
    let t = std::fs::read_to_string(&k.entry).ok()?;
    Some(PathBuf::from(t.trim())).filter(|p| !p.as_os_str().is_empty())
}

/// At start: notes a PATH entry from before Hey kept this record, so a later move is seen.
pub fn remember(k: &Keys, dir: &Path) {
    if recorded(k).is_none() && path_on(k, dir) {
        let _ = std::fs::write(&k.entry, dir.to_string_lossy().as_bytes());
    }
}

/// What still points at a Hey folder that no longer exists: "path", "login", "background".
/// A second copy of Hey is not a move: its folder is still there.
pub fn stale(k: &Keys, dir: &Path) -> Vec<&'static str> {
    let mut out = vec![];
    if recorded(k)
        .is_some_and(|g| !same(&dir.to_string_lossy(), &g) && path_on(k, &g) && !g.exists())
    {
        out.push("path");
    }
    for (name, what) in [(LOGIN, "login"), (BACKGROUND, "background")] {
        let exe = crate::win::reg_get(&k.run, name)
            .and_then(|(v, _)| Some(PathBuf::from(v.strip_prefix('"')?.split_once('"')?.0)));
        if exe.is_some_and(|x| !x.exists()) {
            out.push(what);
        }
    }
    out
}

/// The one-click fix: each stale entry now points at this folder.
pub fn fix_stale(k: &Keys, dir: &Path) -> Result<(), String> {
    for what in stale(k, dir) {
        match what {
            "path" => set_path(k, dir, true)?,
            "login" => set_run(k, LOGIN, true)?,
            _ => set_run(k, BACKGROUND, true)?,
        }
    }
    Ok(())
}

/// Before the user deletes Hey: no PATH entry, Run value or notification name stays behind.
pub fn remove_all(k: &Keys, dir: &Path) -> Result<(), String> {
    set_path(k, dir, false)?;
    set_run(k, LOGIN, false)?;
    set_run(k, BACKGROUND, false)?;
    crate::win::reg_delete_tree(&k.toast);
    Ok(())
}

/// The command a Run value starts. `Hey.exe --engine-only` starts the hidden engine and exits:
/// `hey.exe` is a console program and would show a black window at login.
pub fn run_cmd(name: &str) -> String {
    let exe = app_dir().join("Hey.exe");
    format!(
        "\"{}\" {}",
        exe.display(),
        if name == BACKGROUND {
            "--engine-only"
        } else {
            "--tray"
        }
    )
}

/// "on", "off", or "moved" (the value points at another Hey folder; turning it on again fixes it).
pub fn run_state(k: &Keys, name: &str) -> &'static str {
    match crate::win::reg_get(&k.run, name) {
        None => "off",
        Some((v, _)) if v == run_cmd(name) => "on",
        Some(_) => "moved",
    }
}

pub fn set_run(k: &Keys, name: &str, on: bool) -> Result<(), String> {
    if on {
        crate::win::reg_set(&k.run, name, &run_cmd(name), 1)
    } else {
        crate::win::reg_delete(&k.run, name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_edit_touches_only_our_entry() {
        let d = Path::new(r"D:\Apps\Hey\cli");
        let old = r"%USERPROFILE%\bin;C:\Tools;;d:\apps\hey\cli\;C:\Last";
        assert_eq!(
            path_edit(old, d, false),
            r"%USERPROFILE%\bin;C:\Tools;C:\Last"
        );
        assert_eq!(
            path_edit(old, d, true),
            r"%USERPROFILE%\bin;C:\Tools;C:\Last;D:\Apps\Hey\cli"
        );
        assert_eq!(path_edit("", d, true), r"D:\Apps\Hey\cli");
    }

    #[test]
    fn notifications_use_the_identifier_of_the_app() {
        let conf = include_str!("../../../app/src-tauri/tauri.conf.json");
        let id = TOAST.rsplit('\\').next().unwrap();
        assert!(conf.contains(&format!("\"identifier\": \"{id}\"")));
    }

    #[test]
    fn path_and_run_on_a_test_key_keep_the_type_and_undo_cleanly() {
        let root = format!(r"Software\Hey-test-{}", std::process::id());
        let backup = std::env::temp_dir().join(format!("hey-test-path-{}.txt", std::process::id()));
        let k = Keys {
            env: format!(r"{root}\Environment"),
            run: format!(r"{root}\Run"),
            backup: backup.clone(),
            entry: backup.with_extension("entry"),
            toast: format!(r"{root}\Toast"),
        };
        let before = r"%USERPROFILE%\bin;C:\Tools";
        crate::win::reg_set(&k.env, "Path", before, 2).unwrap();
        let d = Path::new(r"D:\Apps\Hey\cli");
        assert!(!path_on(&k, d));
        set_path(&k, d, true).unwrap();
        assert!(path_on(&k, d));
        assert_eq!(
            crate::win::reg_get(&k.env, "Path").unwrap(),
            (format!(r"{before};D:\Apps\Hey\cli"), 2),
            "%VARS% kept, still REG_EXPAND_SZ"
        );
        assert_eq!(
            std::fs::read_to_string(&backup).unwrap(),
            before,
            "the old value is saved first"
        );
        set_path(&k, d, false).unwrap();
        assert_eq!(
            crate::win::reg_get(&k.env, "Path").unwrap(),
            (before.to_string(), 2),
            "undo gives the same value back"
        );

        // PATH turned on by an older Hey, without the record.
        set_path(&k, d, true).unwrap();
        std::fs::remove_file(&k.entry).unwrap();
        remember(&k, d);
        assert_eq!(recorded(&k).as_deref(), Some(d));
        set_path(&k, d, false).unwrap();
        // Moved folder: the old entry is found and replaced, others stay. A second copy is no move.
        let temp = std::env::temp_dir();
        assert!(stale(&k, d).is_empty());
        set_path(&k, &temp, true).unwrap();
        assert!(stale(&k, d).is_empty(), "the other folder still exists");
        let gone = Path::new(r"Z:\Old Place\Hey\cli");
        set_path(&k, gone, true).unwrap();
        crate::win::reg_set(&k.run, LOGIN, r#""Z:\Old Place\Hey\Hey.exe" --tray"#, 1).unwrap();
        assert_eq!(stale(&k, d), ["path", "login"]);
        fix_stale(&k, d).unwrap();
        assert_eq!(
            crate::win::reg_get(&k.env, "Path").unwrap(),
            (format!(r"{before};D:\Apps\Hey\cli"), 2)
        );
        assert_eq!(run_state(&k, LOGIN), "on");
        assert_eq!(
            run_state(&k, BACKGROUND),
            "off",
            "never turned on by the fix"
        );
        // Clean-up removes everything, also an entry of an older folder.
        set_path(&k, gone, true).unwrap();
        register_toasts(&k, Path::new(r"C:\x\icon.png")).unwrap();
        assert_eq!(
            crate::win::reg_get(&k.toast, "DisplayName").unwrap().0,
            "Hey"
        );
        remove_all(&k, d).unwrap();
        assert!(crate::win::reg_get(&k.toast, "DisplayName").is_none());
        assert_eq!(
            crate::win::reg_get(&k.env, "Path").unwrap(),
            (before.to_string(), 2)
        );
        assert!(!k.entry.exists());

        assert_eq!(run_state(&k, LOGIN), "off");
        set_run(&k, LOGIN, true).unwrap();
        set_run(&k, BACKGROUND, true).unwrap();
        assert_eq!(run_state(&k, LOGIN), "on");
        assert!(
            crate::win::reg_get(&k.run, BACKGROUND)
                .unwrap()
                .0
                .ends_with(r#"Hey.exe" --engine-only"#)
        );
        crate::win::reg_set(&k.run, LOGIN, r#""C:\Old\Hey.exe" --tray"#, 1).unwrap();
        assert_eq!(run_state(&k, LOGIN), "moved");
        set_run(&k, LOGIN, false).unwrap();
        set_run(&k, LOGIN, false).unwrap();
        assert_eq!(run_state(&k, LOGIN), "off");
        crate::win::reg_delete_tree(&root);
        let _ = std::fs::remove_file(backup);
        assert!(crate::win::reg_get(&k.run, BACKGROUND).is_none());
    }
}
