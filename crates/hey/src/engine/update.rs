//! Engine updates (PLAN 9): newer llama.cpp and stable-diffusion.cpp Vulkan builds from their GitHub
//! releases. A build must have GitHub's SHA-256, and it must answer with the smallest installed
//! model before Hey switches to it. The bundled build always stays, and the user can choose it again.
use super::downloads::{self, Fail, Part};
use super::validate::ApiError;
use super::{Engine, images, log, supervisor};
use axum::Json;
use axum::body::Bytes;
use axum::extract::State;
use axum::response::{IntoResponse, Response};
use hey_core::builds::{self, Pick};
use hey_core::paths;
use hey_core::settings::Settings;
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicU8;
use std::sync::{Arc, Mutex};
use std::time::Duration;

type E = State<Arc<Engine>>;

struct Kind {
    key: &'static str,
    repo: &'static str,
    exe: &'static str,
    pin: &'static str,
    /// Tags are `<prefix><number>` or `<prefix><number>-<commit>`.
    prefix: &'static str,
    /// The end of the zip name. The Vulkan build is the CPU build plus ggml-vulkan.dll.
    asset: &'static str,
}

const KINDS: [Kind; 2] = [
    Kind {
        key: "llama",
        repo: "ggml-org/llama.cpp",
        exe: "llama-server.exe",
        pin: builds::LLAMA_PIN,
        prefix: "b",
        asset: "-bin-win-vulkan-x64.zip",
    },
    Kind {
        key: "sd",
        repo: "leejet/stable-diffusion.cpp",
        exe: "sd-server.exe",
        pin: builds::SD_PIN,
        prefix: "master-",
        asset: "-bin-win-vulkan-x64.zip",
    },
];
const GATE: &str = "engine update";
/// Downloaded builds on the disk, per engine.
const KEEP: usize = 3;
/// Hey's own code is in the first file of the bundled llama.cpp; the second one is the original (scripts\\common.ps1).
const HASWELL: [&str; 2] = ["ggml-cpu-haswell.dll", "ggml-cpu-haswell.original"];

/// A build on GitHub.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Found {
    pub tag: String,
    #[serde(skip)]
    name: String,
    #[serde(skip)]
    url: String,
    pub size: u64,
    #[serde(skip)]
    sha256: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Progress {
    pub kind: &'static str,
    pub tag: String,
    /// downloading | testing | done | failed
    pub state: &'static str,
    pub done: u64,
    pub size: u64,
    pub error: Option<String>,
}

#[derive(Default)]
pub struct Update {
    /// The build under test, used instead of the chosen one.
    pub testing: Mutex<Option<(&'static str, PathBuf)>>,
    found: Mutex<HashMap<&'static str, Found>>,
    job: Mutex<Option<Progress>>,
}

impl Update {
    pub fn busy(&self) -> bool {
        let j = self.job.lock().unwrap();
        j.as_ref()
            .is_some_and(|j| matches!(j.state, "downloading" | "testing"))
    }

    fn set(&self, f: impl FnOnce(&mut Progress)) {
        if let Some(j) = self.job.lock().unwrap().as_mut() {
            f(j);
        }
    }
}

/// The API and the download site. Dev only: `HEY_GITHUB_BASE` is a local test server. A real Hey
/// never takes programs from another place.
pub(crate) fn github() -> (String, String) {
    match std::env::var("HEY_GITHUB_BASE") {
        Ok(b) if paths::is_dev() => (b.clone(), b),
        _ => ("https://api.github.com".into(), "https://github.com".into()),
    }
}

fn number(k: &Kind, tag: &str) -> Option<u64> {
    let rest = tag.strip_prefix(k.prefix)?;
    let (n, commit) = rest.split_once('-').unwrap_or((rest, "0"));
    commit
        .chars()
        .all(|c| c.is_ascii_hexdigit())
        .then(|| n.parse().ok())?
}

/// The newest build with a Windows zip and a checksum. llama.cpp marks its `b...` builds as
/// pre-releases, and its "latest" release has no Windows files, so the whole list is read.
fn newest(k: &Kind, releases: &Value, web: &str) -> Option<Found> {
    let base = format!("{web}/{}/releases/download/", k.repo);
    let mut all: Vec<(u64, Found)> = vec![];
    for r in releases.as_array()? {
        let tag = r["tag_name"].as_str().unwrap_or_default();
        let Some(n) = number(k, tag) else { continue };
        for a in r["assets"].as_array().into_iter().flatten() {
            let name = a["name"].as_str().unwrap_or_default();
            let url = a["browser_download_url"].as_str().unwrap_or_default();
            let sha = a["digest"].as_str().unwrap_or_default();
            if let (true, true, true, Some(sha256), Some(size)) = (
                name.ends_with(k.asset),
                downloads::safe_name(name),
                url.starts_with(&base),
                sha.strip_prefix("sha256:").filter(|s| s.len() == 64),
                a["size"].as_u64(),
            ) {
                all.push((
                    n,
                    Found {
                        tag: tag.into(),
                        name: name.into(),
                        url: url.into(),
                        size,
                        sha256: sha256.into(),
                    },
                ));
            }
        }
    }
    all.into_iter().max_by_key(|(n, _)| *n).map(|(_, f)| f)
}

async fn look(http: &reqwest::Client, k: &Kind) -> Result<Found, String> {
    let (api, web) = github();
    let r = http
        .get(format!("{api}/repos/{}/releases?per_page=30", k.repo))
        .timeout(Duration::from_secs(30))
        .send()
        .await
        .map_err(|e| format!("Cannot reach GitHub: {e}"))?;
    if !r.status().is_success() {
        return Err(format!(
            "GitHub answered {} for {}. Try again later.",
            r.status(),
            k.repo
        ));
    }
    let v: Value = r
        .json()
        .await
        .map_err(|e| format!("GitHub sent a bad answer: {e}"))?;
    newest(k, &v, &web).ok_or(format!(
        "No Windows build with a checksum in the newest releases of {}.",
        k.repo
    ))
}

/// Downloads, checks and unpacks a build to `<root>\<kind>-<tag>`.
async fn get_build(e: &Engine, k: &Kind, f: &Found, root: &Path) -> Result<PathBuf, String> {
    let dest = builds::dir_of(root, k.key, &f.tag);
    if dest.join(k.exe).is_file() && !processor_only(k, &dest) {
        return Ok(dest); // still here from an earlier choice
    }
    std::fs::create_dir_all(root).map_err(|e| format!("Cannot create {}: {e}", root.display()))?;
    let zip = root.join(&f.name);
    let mut part = Part {
        url: f.url.clone(),
        size: Some(f.size),
        sha256: Some(f.sha256.clone()),
        ..Part::default()
    };
    get_zip(&e.http_out, &zip, &mut part, |done| {
        e.update.set(|j| j.done = done)
    })
    .await?;
    let tmp = root.join(format!("{}-{}.tmp", k.key, f.tag));
    let _ = std::fs::remove_dir_all(&tmp);
    let mut r = unpack(&zip, &tmp).await.and_then(|_| {
        if !tmp.join(k.exe).is_file() {
            return Err(format!("{} is not in {}.", k.exe, f.name));
        }
        // The zips from GitHub do not hold the Visual C++ runtime; the bundled engine does.
        let _ = crate::selfupdate::copy_runtime(&root.join(k.key), &tmp);
        Ok(())
    });
    if r.is_ok() && dest.is_dir() {
        // The processor build of the same release makes room; its sd-server must not hold the files.
        e.images.stop().await;
        let _ = std::fs::remove_dir_all(&dest);
    }
    if r.is_ok() {
        r = std::fs::rename(&tmp, &dest)
            .map_err(|e| format!("Cannot rename {}: {e}", tmp.display()));
    }
    let _ = std::fs::remove_file(&zip);
    if r.is_err() {
        let _ = std::fs::remove_dir_all(&tmp);
    }
    r.map(|_| dest)
}

/// An engine folder from a processor-only zip: it has no card file. Hey gets card (Vulkan) builds now,
/// so the same release is offered again to a user who has the old kind (TASK-218).
fn processor_only(k: &Kind, dir: &Path) -> bool {
    k.asset.contains("vulkan")
        && dir.join(k.exe).is_file()
        && !dir.join("ggml-vulkan.dll").is_file()
}

/// Downloads a file with a few tries, and checks its size and SHA-256.
pub(crate) async fn get_zip(
    http: &reqwest::Client,
    zip: &Path,
    part: &mut Part,
    on: impl Fn(u64),
) -> Result<(), String> {
    let mut tries = 0;
    loop {
        let run = AtomicU8::new(downloads::RUN);
        match downloads::fetch(http, zip, part, &run, |done, _| on(done), &mut None).await {
            Ok(()) => return downloads::finish(zip, part),
            Err(Fail::Net(m)) if tries < 3 => {
                tries += 1;
                log(&format!("Update download: {m} Trying again."));
                tokio::time::sleep(Duration::from_secs(2 * tries)).await;
            }
            Err(Fail::Net(m) | Fail::Fatal(m)) => return Err(m),
            Err(Fail::Stopped) => return Err("The download was stopped.".into()),
        }
    }
}

/// Windows' own tar.exe reads zip files and refuses entries with `..`.
pub(crate) async fn unpack(zip: &Path, to: &Path) -> Result<(), String> {
    std::fs::create_dir_all(to).map_err(|e| format!("Cannot create {}: {e}", to.display()))?;
    let win = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    let out = tokio::process::Command::new(Path::new(&win).join(r"System32\tar.exe"))
        .arg("-xf")
        .arg(zip)
        .arg("-C")
        .arg(to)
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .output()
        .await
        .map_err(|e| format!("Cannot start tar.exe: {e}"))?;
    if out.status.success() {
        return Ok(());
    }
    Err(format!(
        "Cannot unpack {}: {}",
        zip.display(),
        String::from_utf8_lossy(&out.stderr).trim()
    ))
}

/// The test before a switch: the real engine, started the usual way from the new folder, answers
/// with the smallest model.
async fn smoke(e: &Arc<Engine>, k: &Kind) -> Result<(), String> {
    if k.key == "sd" {
        let have = images::installed(&e.settings().image_models_dir());
        let small = have.iter().min_by_key(|m| m.1);
        let (name, _) = small.ok_or("No image model is installed.")?;
        return e.images.try_picture(e, name).await;
    }
    supervisor::restart(e).await?;
    let m = e.models().into_iter().min_by_key(|m| m.size_bytes);
    let m = m.ok_or("No chat model is installed.")?;
    let limit = Duration::from_secs(e.settings().load_timeout_secs as u64);
    e.load_and_wait(&m, limit, |_| {})
        .await
        .map_err(|x| x.message)?;
    let v: Value = e
        .http
        .post(e.url("/v1/chat/completions"))
        .bearer_auth(&e.key)
        .json(&json!({"model": m.id, "messages": [{"role": "user", "content": "Hi"}], "max_tokens": 1}))
        .timeout(Duration::from_secs(120))
        .send()
        .await
        .map_err(|x| format!("No answer from the new engine: {x}"))?
        .json()
        .await
        .map_err(|x| format!("A bad answer from the new engine: {x}"))?;
    if v["usage"]["completion_tokens"].as_u64() == Some(1) {
        Ok(())
    } else {
        Err(format!("The new engine did not answer: {v}"))
    }
}

/// Keeps the newest downloaded builds (`KEEP`) and the one in use; the original of the bundled one does not count.
fn prune(root: &Path, k: &Kind) {
    let now = builds::read(root).remove(k.key).and_then(|p| p.now);
    let mut tags: Vec<String> = (std::fs::read_dir(root).into_iter().flatten().flatten())
        .filter_map(|d| {
            let name = d.file_name().to_string_lossy().into_owned();
            name.strip_prefix(&format!("{}-", k.key)).map(String::from)
        })
        .filter(|t| number(k, t).is_some() && t != k.pin)
        .collect();
    // The one in use first, so it always has a place.
    tags.sort_by_key(|t| std::cmp::Reverse((now.as_ref() == Some(t), number(k, t))));
    let old = |t: &String| now.as_ref() != Some(t) && number(k, t) < number(k, k.pin);
    for (i, t) in tags.iter().enumerate() {
        if i >= KEEP || old(t) {
            let _ = std::fs::remove_dir_all(builds::dir_of(root, k.key, t));
        }
    }
}

/// What runs after a good update. The Hey engine stays in use: a new llama.cpp has no fast reading (user choice).
fn after_update(k: &Kind, now: Option<String>, tag: &str) -> Option<String> {
    if k.key == "llama" && now.is_none() {
        return None;
    }
    Some(tag.into())
}

async fn run(e: &Arc<Engine>, k: &Kind, f: &Found, root: &Path) -> Result<(), String> {
    let dir = get_build(e, k, f, root).await?;
    super::prefix::yield_to(e).await;
    // Wait for the answer that runs now; new requests wait until the test ends.
    let _ticket = e.gate.enter(GATE, Duration::from_secs(1), |_| {}).await;
    e.update.set(|j| j.state = "testing");
    e.images.stop().await;
    e.unload_all().await;
    *e.update.testing.lock().unwrap() = Some((k.key, dir.clone()));
    let mut r = smoke(e, k).await;
    e.images.stop().await;
    e.meaning.stop().await; // it can use the old build
    e.unload_all().await;
    let old = builds::read(root).remove(k.key).unwrap_or_default();
    let new = Pick {
        now: after_update(k, old.now.clone(), &f.tag),
    };
    if r.is_ok() {
        r = builds::save(root, k.key, &new);
    }
    *e.update.testing.lock().unwrap() = None;
    if k.key == "llama" && (r.is_err() || new.now.is_none()) {
        let _ = supervisor::restart(e).await; // the old build again; an error is in the log
    }
    if r.is_err() && old.now.as_ref() != Some(&f.tag) {
        let _ = std::fs::remove_dir_all(&dir);
    }
    prune(root, k);
    r
}

/// After an app update: downloaded builds that are older than the bundled one are dropped.
pub fn drop_old_builds(root: &Path) {
    for k in &KINDS {
        let Some(p) = builds::read(root).remove(k.key) else {
            continue;
        };
        // The same number is the original of the bundled one, see `make_original`.
        let newer = |t: &String| number(k, t) >= number(k, k.pin);
        let mut new = Pick {
            now: p.now.clone().filter(newer),
        };
        // The user chose llama.cpp, so it stays llama.cpp: now the one that came with this Hey.
        if p.now.is_some() && new.now.is_none() {
            let made = make_original(&root.join(k.key), &builds::dir_of(root, k.key, k.pin));
            new.now = made.is_ok().then(|| k.pin.into());
        }
        if new != p && builds::save(root, k.key, &new).is_ok() {
            log(&format!(
                "Engine {}: builds older than the bundled {} are gone.",
                k.key, k.pin
            ));
            prune(root, k);
        }
    }
}

/// At engine start: a downloaded build that does not start must not lock the user out.
/// Returns the old choice, to put back when the bundled build does not start either.
pub fn back_to_bundled(s: &Settings, kind: &str) -> Option<Pick> {
    let root = paths::engines_dir();
    let custom = if kind == "sd" {
        &s.sd_dir
    } else {
        &s.llama_dir
    };
    if custom.is_some() || builds::chosen(&root, kind).is_none() {
        return None;
    }
    let old = builds::read(&root).remove(kind)?;
    builds::save(&root, kind, &Pick::default()).ok()?;
    Some(old)
}

fn kind_of(body: &Bytes) -> Result<&'static Kind, ApiError> {
    let v: Value = serde_json::from_slice(body).unwrap_or_default();
    KINDS.iter().find(|k| v["kind"] == k.key).ok_or_else(|| {
        ApiError::new(
            400,
            "invalid_parameter",
            "kind must be \"llama\" or \"sd\".",
        )
        .param("kind")
    })
}

fn view(e: &Engine, k: &Kind) -> Value {
    let s = e.settings();
    let root = paths::engines_dir();
    let custom = if k.key == "sd" {
        &s.sd_dir
    } else {
        &s.llama_dir
    };
    let now = builds::read(&root)
        .remove(k.key)
        .and_then(|p| p.now)
        .filter(|t| builds::dir_of(&root, k.key, t).is_dir());
    let found = e.update.found.lock().unwrap().get(k.key).cloned();
    let fast = k.key == "llama" && fast_reading() && e.gpu.lock().unwrap().is_none();
    let mut list = on_disk(&root, k);
    let original = paths::default_llama_dir().join(HASWELL[1]);
    if k.key == "llama" && !list.iter().any(|t| t == k.pin) && original.is_file() {
        list.push(k.pin.into()); // `pick` makes it
    }
    json!({
        "now": now,
        "bundled": k.pin,
        "fast": fast,
        "builds": list,
        "custom": custom,
        "newest": found,
        "newer": found.as_ref().is_some_and(|f| {
            let (new, cur) = (number(k, &f.tag), number(k, now.as_deref().unwrap_or(k.pin)));
            new > cur || (new == cur && processor_only(k, &e.engine_dir(k.key)))
        }),
    })
}

/// The processors that load ggml-cpu-haswell.dll, the file with Hey's own reading code (PLAN 49).
pub(super) fn fast_reading() -> bool {
    is_x86_feature_detected!("avx2")
        && is_x86_feature_detected!("fma")
        && !is_x86_feature_detected!("avxvnni")
        && !is_x86_feature_detected!("avx512bw")
}

/// The bundled llama.cpp without Hey's own code, as one more build: a copy (about 45 MB) with the original file.
fn make_original(bundled: &Path, dest: &Path) -> std::io::Result<()> {
    std::fs::metadata(bundled.join(HASWELL[1]))?; // the picture engine has none
    let tmp = dest.with_extension("tmp");
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp)?;
    for f in std::fs::read_dir(bundled)? {
        let f = f?;
        if f.file_type()?.is_file() {
            std::fs::copy(f.path(), tmp.join(f.file_name()))?;
        }
    }
    std::fs::rename(tmp.join(HASWELL[1]), tmp.join(HASWELL[0]))?;
    std::fs::rename(tmp, dest)
}

/// The newest llama.cpp on this PC without Hey's own code: a downloaded one, else the original of the bundled one.
pub(super) fn newest_original(bundled: &Path) -> Result<(String, PathBuf), String> {
    let (root, k) = (paths::engines_dir(), &KINDS[0]);
    let tag = (on_disk(&root, k).into_iter().next()).unwrap_or_else(|| k.pin.into());
    let dir = builds::dir_of(&root, k.key, &tag);
    if !dir.is_dir() {
        make_original(bundled, &dir)
            .map_err(|x| format!("Cannot make the folder for {tag}: {x}"))?;
    }
    Ok((tag, dir))
}

/// The downloaded builds, newest first.
fn on_disk(root: &Path, k: &Kind) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|d| d.path().join(k.exe).is_file())
        .filter_map(|d| {
            let name = d.file_name().to_string_lossy().into_owned();
            name.strip_prefix(&format!("{}-", k.key)).map(String::from)
        })
        .filter(|t| number(k, t).is_some())
        .collect();
    v.sort_by_key(|t| std::cmp::Reverse(number(k, t)));
    v
}

/// `GET /hey/engine`: the builds and a running update.
pub async fn info(State(e): E) -> Response {
    Json(json!({
        "llama": view(&e, &KINDS[0]),
        "sd": view(&e, &KINDS[1]),
        "job": *e.update.job.lock().unwrap(),
    }))
    .into_response()
}

/// `POST /hey/engine/check`: asks GitHub for the newest builds. Only the user starts this.
pub async fn check(State(e): E) -> Response {
    for k in &KINDS {
        match look(&e.http_out, k).await {
            Ok(f) => e.update.found.lock().unwrap().insert(k.key, f),
            Err(m) => return ApiError::new(502, "update_check_failed", m).into_response(),
        };
    }
    info(State(e)).await
}

fn refuse(msg: impl Into<String>) -> Response {
    ApiError::new(409, "update_refused", msg).into_response()
}

/// `POST /hey/engine/update {"kind"}`: installs the build that the last check found.
pub async fn start(State(e): E, body: Bytes) -> Response {
    let k = match kind_of(&body) {
        Ok(k) => k,
        Err(x) => return x.into_response(),
    };
    let v = view(&e, k);
    if !v["custom"].is_null() {
        return refuse(format!(
            "The engine folder is set by hand ({}). Set it to none to use updates: hey config set {}_dir none",
            v["custom"], k.key
        ));
    }
    let found = e.update.found.lock().unwrap().get(k.key).cloned();
    let Some(f) = found.filter(|_| v["newer"] == true) else {
        return refuse("There is no newer build. Check for updates first.");
    };
    let none = if k.key == "sd" {
        images::installed(&e.settings().image_models_dir()).is_empty()
    } else {
        e.models().is_empty()
    };
    if none {
        return refuse(
            "Install a model first. Hey tests a new engine with your smallest model before it switches.",
        );
    }
    {
        let mut j = e.update.job.lock().unwrap();
        if j.as_ref()
            .is_some_and(|j| matches!(j.state, "downloading" | "testing"))
        {
            return refuse("An engine update already runs.");
        }
        *j = Some(Progress {
            kind: k.key,
            tag: f.tag.clone(),
            state: "downloading",
            done: 0,
            size: f.size,
            error: None,
        });
    }
    let e2 = e.clone();
    tokio::spawn(async move {
        let r = run(&e2, k, &f, &paths::engines_dir()).await;
        match &r {
            Ok(()) => log(&format!("Engine {}: {} is installed", k.key, f.tag)),
            Err(m) => log(&format!("Engine {} stays; {} failed: {m}", k.key, f.tag)),
        }
        e2.update.set(|j| {
            j.state = if r.is_ok() { "done" } else { "failed" };
            j.error = r.err();
        });
    });
    info(State(e)).await
}

/// `POST /hey/engine/pick {"kind", "build"}`: a build from the list, or null for the bundled one.
pub async fn pick(State(e): E, body: Bytes) -> Response {
    let k = match kind_of(&body) {
        Ok(k) => k,
        Err(x) => return x.into_response(),
    };
    let v: Value = serde_json::from_slice(&body).unwrap_or_default();
    let root = paths::engines_dir();
    let now = v["build"].as_str().map(String::from);
    let view = view(&e, k);
    let listed = |b: &String| {
        view["builds"]
            .as_array()
            .is_some_and(|l| l.iter().any(|x| x == b))
    };
    if !view["custom"].is_null() || now.as_ref().is_some_and(|b| !listed(b)) {
        return refuse("This engine is not on the disk, or the engine folder is set by hand.");
    }
    if e.update.busy() {
        return refuse("An engine update runs now.");
    }
    let Ok(_ticket) = e.gate.try_enter(GATE) else {
        return refuse("A model writes an answer now. Try again when it is done.");
    };
    let old = builds::read(&root).remove(k.key).unwrap_or_default();
    if old.now == now {
        return info(State(e)).await;
    }
    if let Some(tag) = &now
        && !on_disk(&root, k).contains(tag)
        && let Err(x) = make_original(
            &paths::default_llama_dir(),
            &builds::dir_of(&root, k.key, tag),
        )
    {
        let m = format!("Cannot make the folder for {tag}: {x}");
        return ApiError::new(500, "engine_choice_failed", m).into_response();
    }
    let new = Pick { now };
    e.images.stop().await;
    e.meaning.stop().await;
    e.unload_all().await;
    let mut r = builds::save(&root, k.key, &new);
    if r.is_ok() && k.key == "llama" {
        r = supervisor::restart(&e).await;
        if r.is_err() {
            let _ = builds::save(&root, k.key, &old);
            let _ = supervisor::restart(&e).await;
        }
    }
    if let Err(m) = r {
        return ApiError::new(500, "engine_choice_failed", m).into_response();
    }
    log(&format!(
        "Engine {}: now {}",
        k.key,
        new.now.as_deref().unwrap_or(k.pin)
    ));
    info(State(e)).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(tag: &str, asset: &str, digest: Value, url: &str) -> Value {
        json!({"tag_name": tag, "prerelease": true, "assets": [
            {"name": "cudart-llama-bin-win-cuda-13.5-x64.zip", "size": 9, "digest": format!("sha256:{}", "c".repeat(64)), "browser_download_url": url},
            {"name": asset, "size": 7, "digest": digest, "browser_download_url": url},
        ]})
    }

    #[test]
    fn picks_the_newest_cpu_build_with_a_checksum_from_the_right_repo() {
        let ok = format!("sha256:{}", "a".repeat(64));
        let dl = "https://github.com/ggml-org/llama.cpp/releases/download/x.zip";
        let list = json!([
            {"tag_name": "v1.2.0", "prerelease": false, "assets": []},
            release("b13605", "llama-b13605-bin-win-vulkan-x64.zip", Value::Null, dl),
            release("b13606", "llama-b13606-bin-win-vulkan-x64.zip", json!(ok), "https://evil.example/x.zip"),
            release("b13607", "llama-b13607-bin-win-cpu-arm64.zip", json!(ok), dl),
            release("b9999", "llama-b9999-bin-win-vulkan-x64.zip", json!(ok), dl),
            release("b13604", "llama-b13604-bin-win-vulkan-x64.zip", json!(ok), dl),
        ]);
        let f = newest(&KINDS[0], &list, "https://github.com").unwrap();
        assert_eq!((f.tag.as_str(), f.size), ("b13604", 7));
        assert_eq!(f.sha256, "a".repeat(64));
        assert_eq!(number(&KINDS[1], "master-1283-9c4cbc6"), Some(1283));
        assert_eq!(number(&KINDS[1], r"master-1-..\x"), None);
        assert_eq!(number(&KINDS[0], "v1.2.0"), None);
    }

    /// A release server with one zip; returns what `newest` would find there.
    async fn zip_server(exe: Option<&str>) -> (Found, PathBuf) {
        let root = std::env::temp_dir().join(format!("hey-upd-{}", super::super::random_key()));
        let src = root.join("src");
        std::fs::create_dir_all(&src).unwrap();
        // Not a real llama-server: it stops at once.
        std::fs::copy(
            r"C:\Windows\System32\whoami.exe",
            src.join(exe.unwrap_or("other.exe")),
        )
        .unwrap();
        let zip = root.join("made.zip");
        let ok = std::process::Command::new(r"C:\Windows\System32\tar.exe")
            .args(["-a", "-cf"])
            .arg(&zip)
            .arg("-C")
            .arg(&src)
            .arg(".")
            .status()
            .unwrap();
        assert!(ok.success());
        let bytes = std::fs::read(&zip).unwrap();
        let f = Found {
            tag: "b20000".into(),
            name: "llama-b20000-bin-win-vulkan-x64.zip".into(),
            url: String::new(),
            size: bytes.len() as u64,
            sha256: crate::win::sha256_file(&zip).unwrap(),
        };
        let app = axum::Router::new().fallback(move || async move { bytes });
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/x.zip", l.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(l, app).await });
        (Found { url, ..f }, root.join("engine"))
    }

    fn engine() -> Arc<Engine> {
        Arc::new(Engine::new(
            Settings::default(),
            "http://127.0.0.1:9".into(),
            "k".into(),
            0,
        ))
    }

    #[tokio::test]
    async fn a_failed_test_keeps_the_old_build_and_deletes_the_new_one() {
        let (f, root) = zip_server(Some("llama-server.exe")).await;
        let old = Pick {
            now: Some("b19000".into()),
        };
        std::fs::create_dir_all(root.join("llama-b19000")).unwrap();
        std::fs::create_dir_all(root.join("llama")).unwrap(); // the bundled one
        builds::save(&root, "llama", &old).unwrap();
        let e = engine();
        run(&e, &KINDS[0], &f, &root).await.unwrap_err();
        assert_eq!(builds::read(&root)["llama"], old);
        assert!(!root.join("llama-b20000").exists());
        assert!(root.join("llama-b19000").exists() && root.join("llama").exists());
        assert!(e.update.testing.lock().unwrap().is_none());
        assert!(
            !e.gate.state.lock().unwrap().busy(),
            "requests may run again"
        );
        let _ = std::fs::remove_dir_all(root.parent().unwrap());
    }

    #[tokio::test]
    async fn a_processor_build_of_the_same_release_is_replaced_by_the_card_build() {
        let (f, root) = zip_server(Some("llama-server.exe")).await;
        let (k, e) = (&KINDS[0], engine());
        let dest = root.join("llama-b20000");
        std::fs::create_dir_all(&dest).unwrap();
        std::fs::write(dest.join("llama-server.exe"), "old").unwrap();
        std::fs::write(dest.join("old.txt"), "x").unwrap();
        assert!(processor_only(k, &dest));
        // With the card file it is kept as it is: no download.
        std::fs::write(dest.join("ggml-vulkan.dll"), "x").unwrap();
        assert!(!processor_only(k, &dest));
        get_build(&e, k, &f, &root).await.unwrap();
        assert!(dest.join("old.txt").is_file());
        // Without it the new zip takes its place.
        std::fs::remove_file(dest.join("ggml-vulkan.dll")).unwrap();
        get_build(&e, k, &f, &root).await.unwrap();
        assert!(dest.join("llama-server.exe").is_file() && !dest.join("old.txt").exists());
        let _ = std::fs::remove_dir_all(root.parent().unwrap());
    }

    #[tokio::test]
    async fn a_bad_checksum_or_a_zip_without_the_engine_is_never_unpacked_to_a_build() {
        let (f, root) = zip_server(Some("llama-server.exe")).await;
        let bad = Found {
            sha256: "0".repeat(64),
            ..f.clone()
        };
        let msg = get_build(&engine(), &KINDS[0], &bad, &root)
            .await
            .unwrap_err();
        assert!(msg.contains("SHA-256"), "{msg}");
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 0, "nothing left");
        let good = get_build(&engine(), &KINDS[0], &f, &root).await.unwrap();
        assert!(good.ends_with("llama-b20000") && good.join("llama-server.exe").is_file());
        let _ = std::fs::remove_dir_all(root.parent().unwrap());

        let (f, root) = zip_server(None).await;
        let msg = get_build(&engine(), &KINDS[0], &f, &root)
            .await
            .unwrap_err();
        assert!(msg.contains("llama-server.exe is not in"), "{msg}");
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 0, "nothing left");
        let _ = std::fs::remove_dir_all(root.parent().unwrap());
    }

    /// Two updates later, the bundled engine can still be chosen and the downloads stay (TASK-149).
    #[test]
    fn the_list_has_the_downloaded_builds_and_an_app_update_drops_old_ones() {
        let root = std::env::temp_dir().join(format!("hey-list-{}", std::process::id()));
        for d in [
            "llama",
            "llama-b9",
            "llama-b99998",
            "llama-b99999",
            "llama-b99999.tmp",
            "llama-mine",
        ] {
            std::fs::create_dir_all(root.join(d)).unwrap();
            std::fs::write(root.join(d).join("llama-server.exe"), "x").unwrap();
        }
        assert_eq!(on_disk(&root, &KINDS[0]), ["b99999", "b99998", "b9"]);
        let p = Pick {
            now: Some("b99999".into()),
        };
        builds::save(&root, "llama", &p).unwrap();
        drop_old_builds(&root);
        assert_eq!(builds::read(&root)["llama"], p, "a newer build stays");
        let old = Pick {
            now: Some("b9".into()),
        };
        builds::save(&root, "llama", &old).unwrap();
        drop_old_builds(&root);
        assert_eq!(
            builds::read(&root)["llama"].now,
            None,
            "the bundled one runs"
        );
        assert_eq!(on_disk(&root, &KINDS[0]), ["b99999", "b99998"]);
        assert!(root.join("llama").exists());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_original_is_a_copy_with_the_original_file_and_stays_chosen() {
        let root = std::env::temp_dir().join(format!("hey-original-{}", std::process::id()));
        let (from, k) = (root.join("llama"), &KINDS[0]);
        std::fs::create_dir_all(&from).unwrap();
        for (f, text) in [
            (k.exe, "exe"),
            (HASWELL[0], "hey"),
            (HASWELL[1], "original"),
        ] {
            std::fs::write(from.join(f), text).unwrap();
        }
        let dest = builds::dir_of(&root, k.key, k.pin);
        make_original(&from, &dest).unwrap();
        let read = |d: &Path| std::fs::read_to_string(d.join(HASWELL[0])).unwrap();
        assert_eq!(
            (read(&from), read(&dest)),
            ("hey".into(), "original".into())
        );
        assert_eq!(on_disk(&root, k), [k.pin]);
        let p = Pick {
            now: Some(k.pin.into()),
        };
        builds::save(&root, k.key, &p).unwrap();
        drop_old_builds(&root); // each start of Hey
        assert_eq!(builds::chosen(&root, k.key), Some(dest.clone()));
        // An app update with a newer engine: still llama.cpp, the new one.
        std::fs::rename(&dest, root.join("llama-b9")).unwrap();
        let p = Pick {
            now: Some("b9".into()),
        };
        builds::save(&root, k.key, &p).unwrap();
        drop_old_builds(&root);
        assert_eq!(builds::chosen(&root, k.key), Some(dest));
        assert_eq!(on_disk(&root, k), [k.pin]);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn three_downloads_stay_and_the_one_in_use_and_the_original() {
        let root = std::env::temp_dir().join(format!("hey-prune-{}", std::process::id()));
        let k = &KINDS[0];
        let left = |now: Option<&str>| {
            let _ = std::fs::remove_dir_all(&root);
            for t in ["b1", k.pin, "b20001", "b20002", "b20003", "b20004"] {
                let d = builds::dir_of(&root, k.key, t);
                std::fs::create_dir_all(&d).unwrap();
                std::fs::write(d.join(k.exe), "x").unwrap();
            }
            for d in ["llama", "llama-mine", "sd-master-1-ab"] {
                std::fs::create_dir_all(root.join(d)).unwrap();
            }
            let now = now.map(String::from);
            builds::save(&root, k.key, &Pick { now }).unwrap();
            prune(&root, k);
            assert!(root.join("llama").exists() && root.join("llama-mine").exists());
            assert!(root.join("sd-master-1-ab").exists());
            on_disk(&root, k)
        };
        assert_eq!(left(None), ["b20004", "b20003", "b20002", k.pin]);
        assert_eq!(left(Some(k.pin)), ["b20004", "b20003", "b20002", k.pin]);
        assert_eq!(left(Some("b20001")), ["b20004", "b20003", "b20001", k.pin]);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn an_update_leaves_the_hey_engine_in_use() {
        let after =
            |i: usize, now: Option<&str>| after_update(&KINDS[i], now.map(String::from), "new");
        assert_eq!(after(0, None), None);
        assert_eq!(after(0, Some("b1")).as_deref(), Some("new"));
        assert_eq!(after(1, None).as_deref(), Some("new"));
    }
}
