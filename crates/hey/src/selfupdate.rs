//! App updates (PLAN 43): Hey is a portable folder, so it swaps its own files with those of a GitHub
//! release. The desktop app checks and downloads; `helper` (a copy of hey.exe in `<app>\update`) swaps
//! the files while Hey is closed, and puts the old ones back if the new version does not start.
use crate::engine::downloads::{self, Part};
use crate::engine::update::{get_zip, github, unpack};
use crate::engine::{log, read_engine_file};
use hey_core::{db, paths, settings::Settings};
use serde::Serialize;
use serde_json::Value;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

const REPO: &str = "sarfraznawaz2005/hey";
/// The hidden command of the helper.
pub const FLAG: &str = "--apply-update";
pub const UPDATED: &str = "--updated";
pub const FAILED: &str = "--update-failed";
/// The user's folders. A release never holds them; if one does, they are left alone.
const USER: [&str; 7] = [
    "models",
    "image-models",
    "voice-models",
    "formula-models",
    "search-model",
    "workspace",
    "update",
];
/// `update\state` while the files are being swapped, and while the new version is on trial.
const SWAPPING: &str = "swapping";
const TRIAL: &str = "trial";

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Release {
    pub version: String,
    /// What is new, as written on GitHub.
    pub notes: String,
    pub size: u64,
    #[serde(skip)]
    name: String,
    #[serde(skip)]
    url: String,
    #[serde(skip)]
    sha256: String,
}

/// `v0.2.0` or `0.2.0`, as numbers: 0.10.0 is newer than 0.9.0.
fn version(s: &str) -> Option<[u64; 3]> {
    let v: Vec<u64> = s
        .trim_start_matches('v')
        .split('.')
        .map(|n| n.parse().ok())
        .collect::<Option<_>>()?;
    v.try_into().ok()
}

/// The release, if it is newer than `now`. Err = newer, but without a usable zip.
fn newer(r: &Value, web: &str, now: &str) -> Result<Option<Release>, String> {
    let tag = r["tag_name"].as_str().unwrap_or_default();
    if version(tag) <= version(now) || r["draft"] == true || r["prerelease"] == true {
        return Ok(None);
    }
    let ver = tag.trim_start_matches('v');
    let name = format!("Hey-{ver}-windows-x64.zip");
    let base = format!("{web}/{REPO}/releases/download/");
    r["assets"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|a| a["name"] == name.as_str())
        .find_map(|a| {
            Some(Release {
                version: ver.into(),
                notes: r["body"].as_str().unwrap_or_default().trim().into(),
                size: a["size"].as_u64()?,
                name: name.clone(),
                url: a["browser_download_url"]
                    .as_str()
                    .filter(|u| u.starts_with(&base))?
                    .into(),
                sha256: a["digest"]
                    .as_str()?
                    .strip_prefix("sha256:")
                    .filter(|s| s.len() == 64)?
                    .into(),
            })
        })
        .map(Some)
        .ok_or(format!(
            "Version {ver} is on GitHub, but its file {name} is missing or has no checksum."
        ))
}

/// The dev version never replaces its own files. Tests set a local GitHub.
pub fn allowed() -> bool {
    !paths::is_dev() || std::env::var_os("HEY_GITHUB_BASE").is_some()
}

pub fn http() -> reqwest::Client {
    reqwest::Client::builder()
        .user_agent("Hey")
        .connect_timeout(Duration::from_secs(20))
        .read_timeout(Duration::from_secs(60))
        .build()
        .expect("HTTP client")
}

/// Asks GitHub for the latest release (no drafts, no pre-releases). None = this is the newest.
pub async fn look(http: &reqwest::Client) -> Result<Option<Release>, String> {
    let (api, web) = github();
    let r = http
        .get(format!("{api}/repos/{REPO}/releases/latest"))
        .timeout(Duration::from_secs(30))
        .send()
        .await
        .map_err(|e| format!("Cannot reach GitHub: {e}"))?;
    if r.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(None); // no release yet
    }
    if !r.status().is_success() {
        return Err(format!("GitHub answered {}. Try again later.", r.status()));
    }
    let v = r
        .json()
        .await
        .map_err(|e| format!("GitHub sent a bad answer: {e}"))?;
    newer(&v, &web, env!("CARGO_PKG_VERSION"))
}

fn update_dir(app: &Path) -> PathBuf {
    app.join("update")
}

fn state(app: &Path) -> Option<String> {
    std::fs::read_to_string(update_dir(app).join("state")).ok()
}

fn set_state(app: &Path, s: &str) -> std::io::Result<()> {
    use std::io::Write;
    let mut f = std::fs::File::create(update_dir(app).join("state"))?;
    f.write_all(s.as_bytes())?;
    f.sync_all()
}

/// The Visual C++ runtime files that Hey ships, for a program that starts from another folder.
pub(crate) fn copy_runtime(from: &Path, to: &Path) -> std::io::Result<()> {
    for f in std::fs::read_dir(from)?.flatten() {
        let n = f.file_name().to_string_lossy().to_lowercase();
        let ours = ["vcruntime140", "msvcp140", "vcomp140"];
        if ours.iter().any(|p| n.starts_with(p)) && !to.join(&n).exists() {
            std::fs::copy(f.path(), to.join(&n))?;
        }
    }
    Ok(())
}

/// Downloads, checks and unpacks a release to `<app>\update\new`. Nothing of the running Hey changes.
pub async fn prepare(
    http: &reqwest::Client,
    r: &Release,
    app: &Path,
    on: impl Fn(u64),
) -> Result<(), String> {
    let dir = update_dir(app);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|e| {
        format!(
            "Hey cannot write in its own folder {} ({e}). Move the Hey folder to a place that belongs to you.",
            app.display()
        )
    })?;
    let zip = dir.join(&r.name);
    let mut part = Part {
        url: r.url.clone(),
        size: Some(r.size),
        sha256: Some(r.sha256.clone()),
        ..Part::default()
    };
    debug_assert!(downloads::safe_name(&r.name));
    let done = async {
        get_zip(http, &zip, &mut part, on).await?;
        unpack(&zip, &dir).await?;
        let new = dir.join("Hey");
        for f in ["Hey.exe", r"cli\hey.exe", r"engine\llama\llama-server.exe"] {
            if !new.join(f).is_file() {
                return Err(format!("{f} is not in {}.", r.name));
            }
        }
        let out = tokio::process::Command::new(new.join(r"cli\hey.exe"))
            .arg("--version")
            .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
            .output()
            .await
            .map_err(|e| format!("The new version does not start: {e}"))?;
        let says = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if says != format!("hey {}", r.version) {
            return Err(format!("The file for {} holds '{says}'.", r.version));
        }
        std::fs::copy(app.join(r"cli\hey.exe"), dir.join("helper.exe"))
            .and_then(|_| copy_runtime(&app.join("cli"), &dir))
            .map_err(|e| format!("Cannot copy hey.exe: {e}"))?;
        Ok(())
    }
    .await;
    let _ = std::fs::remove_file(&zip);
    if done.is_err() {
        let _ = std::fs::remove_dir_all(&dir);
    }
    done
}

/// Starts the helper. The caller then closes the app.
pub fn hand_over(app: &Path) -> Result<(), String> {
    let pid = std::process::id().to_string();
    crate::win::spawn_detached(&update_dir(app).join("helper.exe"), &[FLAG, &pid])
        .map_err(|e| format!("Cannot start the update: {e}"))
}

/// The PC went off in the middle of the swap: the helper puts the old files back. true = Hey must close now.
pub fn interrupted(app: &Path) -> bool {
    state(app).as_deref() == Some(SWAPPING) && hand_over(app).is_ok()
}

/// Deletes what the last update left. A version on trial still needs its old files.
pub fn tidy(app: &Path) {
    let dir = update_dir(app);
    let old = std::fs::metadata(dir.join("state"))
        .and_then(|m| m.modified())
        .is_ok_and(|t| t.elapsed().is_ok_and(|e| e > TRIAL_TIME * 2));
    // "broken" stays: its old files are the only good ones.
    let end = match state(app).as_deref() {
        None => true,
        Some(TRIAL) => old,
        Some(_) => false,
    };
    if dir.exists() && end {
        let _ = std::fs::remove_dir_all(dir);
    }
}

const TRIAL_TIME: Duration = Duration::from_secs(180);

/// What is swapped as one piece: each entry at the top, and each entry in `cli` and `engine` (Windows
/// does not rename the `cli` folder while a terminal runs hey.exe). Hey.exe is last.
fn pieces(root: &Path) -> Vec<PathBuf> {
    let names = |d: &Path| -> Vec<String> {
        let all = std::fs::read_dir(d).into_iter().flatten().flatten();
        all.map(|e| e.file_name().to_string_lossy().into_owned())
            .collect()
    };
    let mut v = vec![];
    for n in names(root) {
        let low = n.to_lowercase();
        if low == "cli" || low == "engine" {
            let inside = names(&root.join(&n));
            let own = inside.into_iter().filter(|x| x != "builds.json");
            v.extend(own.map(|x| Path::new(&n).join(x)));
        } else if !USER.contains(&low.as_str()) {
            v.push(n.into());
        }
    }
    v.sort_by_key(|p| (p == Path::new("Hey.exe"), p.clone()));
    v
}

/// A virus scanner can hold a new file for a moment, so a rename gets a few tries.
fn mv(from: &Path, to: &Path) -> Result<(), String> {
    if let Some(d) = to.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let mut n = 0;
    loop {
        match std::fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(e) if n == 20 => return Err(format!("Cannot move {}: {e}", from.display())),
            Err(_) => n += 1,
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

fn swap(app: &Path) -> Result<(), String> {
    let (new, old) = (update_dir(app).join("Hey"), update_dir(app).join("old"));
    for p in pieces(&new) {
        if app.join(&p).exists() {
            mv(&app.join(&p), &old.join(&p))?;
        }
        mv(&new.join(&p), &app.join(&p))?;
    }
    Ok(())
}

/// Puts the old files back, from any point of `swap`.
fn back(app: &Path) -> Result<(), String> {
    let (bad, old) = (update_dir(app).join("bad"), update_dir(app).join("old"));
    let _ = std::fs::remove_dir_all(&bad);
    for p in pieces(&old) {
        if app.join(&p).exists() {
            mv(&app.join(&p), &bad.join(&p))?;
        }
        mv(&old.join(&p), &app.join(&p))?;
    }
    Ok(())
}

fn start(app: &Path, arg: &str) -> Result<std::process::Child, String> {
    use std::process::{Command, Stdio};
    Command::new(app.join("Hey.exe"))
        .arg(arg)
        .current_dir(app)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("Hey.exe does not start: {e}"))
}

/// The new Hey is good when its window program runs and its engine answers with the new version.
async fn trial(app: &Path, s: &Settings, want: &str) -> Result<(), String> {
    let mut hey = start(app, UPDATED)?;
    let end = std::time::Instant::now() + TRIAL_TIME;
    while std::time::Instant::now() < end {
        tokio::time::sleep(Duration::from_millis(500)).await;
        if let Ok(Some(code)) = hey.try_wait() {
            return Err(format!("The new Hey closed ({code})."));
        }
        if read_engine_file().is_some_and(|f| f.version == want)
            && crate::cli::client::running(s).await.is_some()
        {
            return Ok(());
        }
    }
    let _ = hey.kill();
    let _ = hey.wait();
    Err("The engine of the new version did not answer.".into())
}

/// `update\helper.exe --apply-update <pid of Hey>`.
pub async fn helper(pid: Option<u32>) -> i32 {
    let exe = std::env::current_exe().unwrap_or_default();
    let dir = exe.parent().unwrap_or(Path::new(""));
    let (Some(app), Some(pid), true) = (dir.parent(), pid, dir.ends_with("update")) else {
        eprintln!("This command is only for Hey itself.");
        return 2;
    };
    // A second helper (Hey was started again during the swap) leaves the work to the first one.
    if !crate::win::single_instance(&format!("{}-update", paths::mutex_name())) {
        return 0;
    }
    let s = Settings::load().unwrap_or_default();
    let recover = state(app).as_deref() == Some(SWAPPING);
    let gone = crate::win::wait_exit(pid, 60_000);
    let copy = dir.join("hey.db");
    let r = async {
        if recover {
            return Err("The PC or Hey stopped during the update.".to_string());
        }
        if !gone {
            return Err("Hey did not close.".into());
        }
        crate::cli::cmds::stop(&s).await;
        if db::default_path().exists() {
            db::copy_to(&db::default_path(), &copy)?;
        }
        let out = std::process::Command::new(dir.join(r"Hey\cli\hey.exe"))
            .arg("--version")
            .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
            .output()
            .map_err(|e| e.to_string())?;
        let want = String::from_utf8_lossy(&out.stdout)
            .trim()
            .replace("hey ", "");
        set_state(app, SWAPPING).map_err(|e| format!("Cannot write in {}: {e}", dir.display()))?;
        swap(app)?;
        set_state(app, TRIAL).map_err(|e| e.to_string())?;
        trial(app, &s, &want).await?;
        Ok(want)
    }
    .await;
    let why = match r {
        Ok(v) => {
            log(&format!("Hey is now version {v}."));
            let _ = std::fs::remove_file(dir.join("state"));
            for d in ["old", "Hey"] {
                let _ = std::fs::remove_dir_all(dir.join(d));
            }
            let _ = std::fs::remove_file(copy);
            return 0;
        }
        Err(e) => e,
    };
    log(&format!(
        "The update failed, the old version comes back: {why}"
    ));
    if !gone && !recover {
        return 1; // nothing changed, and the old Hey still runs
    }
    if state(app).is_some() {
        let _ = set_state(app, SWAPPING);
        crate::cli::cmds::stop(&s).await;
        if let Err(e) = back(app).and_then(|_| db::put_back(&copy, &db::default_path()).map(|_| ()))
        {
            log(&format!(
                "The way back failed: {e} The old files are in {}.",
                dir.join("old").display()
            ));
            // Not "swapping": Hey must not start the helper again and again.
            let _ = set_state(app, "broken");
        } else {
            let _ = std::fs::remove_file(dir.join("state"));
        }
    }
    if let Err(e) = start(app, FAILED) {
        log(&e);
    }
    1
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn release(tag: &str, asset: &str) -> Value {
        json!({"tag_name": tag, "body": "New things\n", "assets": [{"name": asset, "size": 5, "digest": format!("sha256:{}", "a".repeat(64)),
            "browser_download_url": format!("https://github.com/{REPO}/releases/download/{tag}/{asset}")}]})
    }

    #[test]
    fn only_a_newer_full_release_with_a_checked_zip_counts() {
        let web = "https://github.com";
        let z = "Hey-0.10.0-windows-x64.zip";
        let r = newer(&release("v0.10.0", z), web, "0.9.0")
            .unwrap()
            .unwrap();
        assert_eq!(
            (r.version.as_str(), r.notes.as_str()),
            ("0.10.0", "New things")
        );
        assert_eq!(newer(&release("v0.10.0", z), web, "0.10.0"), Ok(None));
        assert_eq!(newer(&release("v0.9.0", z), web, "0.10.0"), Ok(None));
        assert_eq!(newer(&release("nightly", z), web, "0.1.0"), Ok(None));
        let mut pre = release("v0.10.0", z);
        pre["prerelease"] = true.into();
        assert_eq!(newer(&pre, web, "0.9.0"), Ok(None));
        let mut no_sum = release("v0.10.0", z);
        no_sum["assets"][0]["digest"] = Value::Null;
        assert!(newer(&no_sum, web, "0.9.0").is_err());
        let mut other = release("v0.10.0", z);
        other["assets"][0]["browser_download_url"] = "https://evil.example/x.zip".into();
        assert!(newer(&other, web, "0.9.0").is_err());
        assert!(newer(&release("v0.10.0", "source.zip"), web, "0.9.0").is_err());
    }

    fn put(root: &Path, files: &[(&str, &str)]) {
        for (f, text) in files {
            let p = root.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
    }

    fn folder(name: &str) -> PathBuf {
        let app = std::env::temp_dir().join(format!("hey-self-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&app);
        put(
            &app,
            &[
                ("Hey.exe", "1"),
                (r"cli\hey.exe", "1"),
                (r"engine\llama\a.dll", "1"),
                (r"engine\llama\gone.dll", "1"),
                (r"engine\builds.json", "mine"),
                (r"engine\llama-b99999\a.dll", "mine"),
                (r"models\m.gguf", "mine"),
                (r"workspace\w.txt", "mine"),
            ],
        );
        put(
            &app.join(r"update\Hey"),
            &[
                ("Hey.exe", "2"),
                (r"cli\hey.exe", "2"),
                (r"engine\llama\a.dll", "2"),
                (r"engine\builds.json", "bad"),
                (r"models\m.gguf", "bad"),
                ("NEW.txt", "2"),
            ],
        );
        app
    }

    fn read(app: &Path, f: &str) -> String {
        std::fs::read_to_string(app.join(f)).unwrap_or_default()
    }

    fn user_files_are_untouched(app: &Path) {
        for f in [
            r"engine\builds.json",
            r"engine\llama-b99999\a.dll",
            r"models\m.gguf",
            r"workspace\w.txt",
        ] {
            assert_eq!(read(app, f), "mine", "{f}");
        }
    }

    #[test]
    fn swap_changes_the_program_and_back_undoes_it() {
        let app = folder("swap");
        assert_eq!(
            pieces(&app.join(r"update\Hey")).last().unwrap(),
            Path::new("Hey.exe")
        );
        swap(&app).unwrap();
        for f in ["Hey.exe", r"cli\hey.exe", r"engine\llama\a.dll", "NEW.txt"] {
            assert_eq!(read(&app, f), "2", "{f}");
        }
        assert!(!app.join(r"engine\llama\gone.dll").exists());
        user_files_are_untouched(&app);
        back(&app).unwrap();
        for f in [
            "Hey.exe",
            r"cli\hey.exe",
            r"engine\llama\a.dll",
            r"engine\llama\gone.dll",
        ] {
            assert_eq!(read(&app, f), "1", "{f}");
        }
        user_files_are_untouched(&app);
        std::fs::remove_dir_all(&app).unwrap();
    }

    #[test]
    fn the_runtime_files_go_along_and_nothing_else() {
        let app = folder("runtime");
        put(
            &app,
            &[(r"cli\VCRUNTIME140.dll", "1"), (r"cli\msvcp140_1.dll", "1")],
        );
        put(&app, &[(r"update\msvcp140_1.dll", "own")]);
        copy_runtime(&app.join("cli"), &app.join("update")).unwrap();
        assert_eq!(read(&app, r"update\vcruntime140.dll"), "1");
        assert_eq!(read(&app, r"update\msvcp140_1.dll"), "own");
        assert!(!app.join(r"update\hey.exe").exists());
        std::fs::remove_dir_all(&app).unwrap();
    }

    #[test]
    fn back_works_from_the_middle_of_a_swap() {
        let app = folder("middle");
        // cli is done; the engine folder is moved away, and its new one is not there yet.
        for (a, b) in [
            (r"cli\hey.exe", r"update\old\cli\hey.exe"),
            (r"update\Hey\cli\hey.exe", r"cli\hey.exe"),
            (r"engine\llama", r"update\old\engine\llama"),
        ] {
            mv(&app.join(a), &app.join(b)).unwrap();
        }
        back(&app).unwrap();
        for f in ["Hey.exe", r"cli\hey.exe", r"engine\llama\a.dll"] {
            assert_eq!(read(&app, f), "1", "{f}");
        }
        user_files_are_untouched(&app);
        std::fs::remove_dir_all(&app).unwrap();
    }
}
