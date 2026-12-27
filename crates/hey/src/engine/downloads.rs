//! Model downloads (PLAN 7.6). The engine owns every download, so the desktop app and `hey pull`
//! never write the same file. A download writes `<file>.part` + `<file>.part.json`, resumes with
//! `Range`, checks size and SHA-256, and only then renames the file to `.gguf`.
use super::{Engine, log};
use futures_util::StreamExt;
use reqwest::StatusCode;
use reqwest::header::{CONTENT_RANGE, ETAG, IF_RANGE, RANGE};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::AsyncWriteExt;

/// What `<file>.part.json` holds.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Part {
    pub url: String,
    pub size: Option<u64>,
    pub sha256: Option<String>,
    pub etag: Option<String>,
    /// Paused by the user: an engine start does not resume it.
    pub paused: bool,
}

/// One download as the clients see it.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Job {
    /// The path below the models folder, for example `Qwen3-VL/model.gguf`.
    pub id: String,
    pub url: String,
    pub size: Option<u64>,
    pub done: u64,
    /// Bytes per second.
    pub speed: u64,
    /// running | paused | verifying | done | failed | canceled
    pub state: &'static str,
    pub error: Option<String>,
    pub notice: Option<String>,
    /// After a good download: is the new file MoE?
    pub moe: Option<bool>,
}

pub(super) const RUN: u8 = 0;
const PAUSE: u8 = 1;
const CANCEL: u8 = 2;
const CANCEL_KEEP: u8 = 3;

#[derive(Debug)]
pub enum Fail {
    /// Network trouble: try again.
    Net(String),
    Fatal(String),
    Stopped,
}

pub fn part_path(dest: &Path) -> PathBuf {
    PathBuf::from(format!("{}.part", dest.display()))
}

/// Bytes already in `<dest>.part`.
fn have(dest: &Path) -> u64 {
    std::fs::metadata(part_path(dest)).map_or(0, |m| m.len())
}

pub fn meta_path(dest: &Path) -> PathBuf {
    PathBuf::from(format!("{}.part.json", dest.display()))
}

fn save_part(dest: &Path, p: &Part) -> Result<(), Fail> {
    std::fs::write(meta_path(dest), serde_json::to_string_pretty(p).unwrap())
        .map_err(|e| Fail::Fatal(format!("Cannot write the download state: {e}")))
}

fn content_range_start(h: &reqwest::header::HeaderMap) -> Option<u64> {
    // "bytes 100-199/200"
    let v = h.get(CONTENT_RANGE)?.to_str().ok()?;
    v.strip_prefix("bytes ")?.split('-').next()?.parse().ok()
}

/// Keeps 200 MB free after the download, so Windows and the chat database still have room.
fn space(need: u64, free: u64) -> Result<(), String> {
    if free < need.saturating_add(200_000_000) {
        return Err(format!(
            "Not enough disk space: the download needs {} more, the drive has {} free.",
            gb(need),
            gb(free)
        ));
    }
    Ok(())
}

pub fn gb(b: u64) -> String {
    format!("{:.2} GB", b as f64 / 1e9)
}

/// One try: continue `<dest>.part` from its current length. `on_progress(done, total)` runs about twice a second.
pub async fn fetch(
    http: &reqwest::Client,
    dest: &Path,
    part: &mut Part,
    stop: &AtomicU8,
    mut on_progress: impl FnMut(u64, Option<u64>),
    notice: &mut Option<String>,
) -> Result<(), Fail> {
    let pp = part_path(dest);
    let mut have = std::fs::metadata(&pp).map_or(0, |m| m.len());
    if part.size.is_some_and(|s| have > s) {
        have = 0; // longer than the whole file: it is not ours
    }
    let mut req = hf_auth(http.get(&part.url), &part.url);
    if have > 0 {
        req = req.header(RANGE, format!("bytes={have}-"));
        // A strong etag makes the server send the whole new file if it changed. (Hugging Face URLs are pinned to a commit.)
        if let Some(et) = part.etag.as_deref().filter(|e| !e.starts_with("W/")) {
            req = req.header(IF_RANGE, et);
        }
    }
    let resp = req
        .send()
        .await
        .map_err(|e| Fail::Net(format!("Cannot reach the server: {e}")))?;
    let status = resp.status();
    if status == StatusCode::RANGE_NOT_SATISFIABLE
        && have > 0
        && part.size.is_none_or(|s| s == have)
    {
        return Ok(()); // the .part is already complete
    }
    if !status.is_success() {
        // The error body is never written into the file.
        let has_token = crate::win::cred_read(&hf_token_target()).is_some();
        let msg = refused(status, &part.url, has_token);
        return Err(
            if status.is_server_error() || status == StatusCode::TOO_MANY_REQUESTS {
                Fail::Net(msg)
            } else {
                Fail::Fatal(msg)
            },
        );
    }
    let start = if status == StatusCode::PARTIAL_CONTENT {
        match content_range_start(resp.headers()) {
            Some(s) if s == have => s,
            _ => {
                let _ = std::fs::remove_file(&pp);
                return Err(Fail::Net(
                    "The server sent the wrong part of the file. The download starts again from 0."
                        .into(),
                ));
            }
        }
    } else {
        if have > 0 {
            *notice =
                Some("The server cannot continue a download. Hey starts it again from 0.".into());
            log(&format!(
                "Download {}: server ignored Range, restarting from 0",
                dest.display()
            ));
        }
        0
    };
    let total = resp.content_length().map(|n| n + start);
    match (part.size, total) {
        (Some(want), Some(got)) if want != got => {
            let _ = std::fs::remove_file(&pp);
            return Err(Fail::Fatal(format!(
                "The file on the server is {} bytes, but {} were expected.",
                got, want
            )));
        }
        (None, Some(_)) => part.size = total,
        _ => {}
    }
    if let Some(et) = resp.headers().get(ETAG).and_then(|v| v.to_str().ok()) {
        if start == 0 || part.etag.is_none() {
            part.etag = Some(et.to_string());
        }
    }
    save_part(dest, part)?;
    if let (Some(t), Some(dir)) = (part.size, dest.parent()) {
        let need = t - start;
        if let Some(free) = crate::win::free_bytes(dir) {
            space(need, free).map_err(Fail::Fatal)?;
        }
    }
    if start > 0 {
        log(&format!(
            "Download {}: resuming at byte {start}",
            dest.display()
        ));
    }
    let mut f = tokio::fs::OpenOptions::new()
        .create(true)
        .read(true) // no_compression needs it
        .write(true)
        .append(start > 0)
        .truncate(start == 0)
        .open(&pp)
        .await
        .map_err(|e| Fail::Fatal(format!("Cannot write {}: {e}", pp.display())))?;
    if start == 0 {
        crate::win::no_compression(&f);
    }
    let mut done = start;
    let mut tick = Instant::now();
    let mut body = resp.bytes_stream();
    while let Some(chunk) = body.next().await {
        let chunk = match chunk {
            Ok(c) => c,
            Err(e) => {
                let _ = f.flush().await;
                return Err(Fail::Net(format!("The connection broke: {e}")));
            }
        };
        f.write_all(&chunk)
            .await
            .map_err(|e| Fail::Fatal(format!("Cannot write {}: {e}", pp.display())))?;
        done += chunk.len() as u64;
        if tick.elapsed() >= Duration::from_millis(500) {
            tick = Instant::now();
            on_progress(done, part.size);
        }
        if stop.load(Ordering::SeqCst) != RUN {
            let _ = f.flush().await;
            return Err(Fail::Stopped);
        }
    }
    f.flush().await.map_err(|e| Fail::Fatal(e.to_string()))?;
    on_progress(done, part.size);
    if part.size.is_some_and(|s| s != done) {
        return Err(Fail::Net("The connection closed early.".into()));
    }
    Ok(())
}

/// After the last byte: check size and SHA-256, then rename. A bad file is deleted and never becomes `.gguf`.
pub fn finish(dest: &Path, part: &Part) -> Result<(), String> {
    let pp = part_path(dest);
    let len = std::fs::metadata(&pp).map_err(|e| e.to_string())?.len();
    let bad = |why: String| {
        let _ = std::fs::remove_file(&pp);
        let _ = std::fs::remove_file(meta_path(dest));
        Err(format!(
            "{why} Hey deleted the damaged file. Start the download again."
        ))
    };
    if part.size.is_some_and(|s| s != len) {
        return bad(format!(
            "The file has {len} bytes, not {}.",
            part.size.unwrap()
        ));
    }
    if let Some(want) = &part.sha256 {
        let got =
            crate::win::sha256_file(&pp).map_err(|e| format!("Cannot check the file: {e}"))?;
        if !got.eq_ignore_ascii_case(want) {
            return bad(format!(
                "The file is damaged: its SHA-256 is {got}, not {want}."
            ));
        }
    }
    std::fs::rename(&pp, dest).map_err(|e| format!("Cannot rename {}: {e}", pp.display()))?;
    let _ = std::fs::remove_file(meta_path(dest));
    Ok(())
}

/// A name for a file or folder in the models folder: no path parts, no Windows-reserved characters.
pub fn safe_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 200
        && !name.starts_with('.')
        && !name.ends_with(['.', ' '])
        && !name
            .chars()
            .any(|c| c.is_control() || r#"\/:*?"<>|"#.contains(c))
}

pub fn hf_base() -> String {
    std::env::var("HEY_HF_BASE").unwrap_or_else(|_| "https://huggingface.co".into())
    // tests: a local server
}

fn safe_repo(repo: &str) -> bool {
    let parts: Vec<&str> = repo.split('/').collect();
    parts.len() == 2
        && parts.iter().all(|p| {
            !p.is_empty()
                && !p.starts_with('.')
                && p.chars()
                    .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
        })
}

/// A GGUF file in a Hugging Face repo.
#[derive(Debug, Clone, Serialize)]
pub struct HfFile {
    pub file: String,
    pub size: u64,
    pub sha256: Option<String>,
}

/// Where the optional Hugging Face token lives: Windows Credential Manager, never settings.json (PLAN 8.4).
pub fn hf_token_target() -> String {
    format!(
        "{}/huggingface",
        if hey_core::paths::is_dev() {
            "Hey-dev"
        } else {
            "Hey"
        }
    )
}

/// Adds the Hugging Face token, only for Hugging Face addresses (gated models). reqwest drops it
/// on a redirect to another host (the download CDN).
fn hf_auth(req: reqwest::RequestBuilder, url: &str) -> reqwest::RequestBuilder {
    match crate::win::cred_read(&hf_token_target()) {
        Some(t) if is_hf(url) => req.bearer_auth(t),
        _ => req,
    }
}

fn is_hf(url: &str) -> bool {
    url.starts_with(&format!("{}/", hf_base()))
}

/// Plain words for a refused file (a gated or private model).
fn refused(status: StatusCode, url: &str, has_token: bool) -> String {
    if !is_hf(url) || !matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) {
        return format!("The server answered {status} for {url}");
    }
    if has_token {
        "Hugging Face refused your token for this model. Accept the terms on the model page, and check the token in Settings > Downloads."
    } else {
        "This model needs a Hugging Face login. Accept the terms on the model page, then add your token in Settings > Downloads."
    }
    .into()
}

/// The commit of `main` and its `.gguf` files with size and SHA-256 (the LFS oid), live from the Hugging Face API.
/// What the details window shows about a repo. Uploaders fill these fields, so each one can be missing.
pub fn hf_info(v: &Value) -> Value {
    let arch = v["gguf"]["architecture"].as_str();
    let template = v["gguf"]["chat_template"].as_str().unwrap_or("");
    let experts = v["config"].as_object().is_some_and(|c| {
        c.iter()
            .any(|(k, n)| k.contains("expert") && n.as_u64().is_some_and(|n| n > 1))
    });
    let base = &v["cardData"]["base_model"];
    let license = v["tags"]
        .as_array()
        .into_iter()
        .flatten()
        .find_map(|t| t.as_str()?.strip_prefix("license:"));
    json!({
        "params": v["gguf"]["total"].as_u64(),
        "arch": arch,
        "context": v["gguf"]["context_length"].as_u64(),
        "moe": experts || arch.is_some_and(|a| a.contains("moe")),
        "thinking": template.contains("enable_thinking") || template.contains("<think>"),
        "tools": template.contains("tools"),
        "license": license,
        "base_model": base.as_str().or(base[0].as_str()),
        "updated": v["lastModified"].as_str(),
        "created": v["createdAt"].as_str(),
        // false, "auto" or "manual"
        "gated": v["gated"].is_string() || v["gated"] == true,
        "downloads": v["downloads"].as_u64().unwrap_or(0),
        "likes": v["likes"].as_u64().unwrap_or(0),
    })
}

/// (commit, files, the repo's facts).
pub async fn hf_files(
    http: &reqwest::Client,
    repo: &str,
) -> Result<(String, Vec<HfFile>, Value), String> {
    if !safe_repo(repo) {
        return Err(format!(
            "'{repo}' is not a Hugging Face repo name like owner/name."
        ));
    }
    let get = |url: String| async move {
        let r = hf_auth(http.get(&url), &url)
            .send()
            .await
            .map_err(|e| format!("Cannot reach Hugging Face: {e}"))?;
        match r.status() {
            s if s.is_success() => r
                .json::<Value>()
                .await
                .map_err(|e| format!("Hugging Face sent a bad answer: {e}")),
            StatusCode::NOT_FOUND | StatusCode::UNAUTHORIZED => Err(format!(
                "Hugging Face has no public repo '{repo}'. A private repo needs a token with access: Settings > Downloads."
            )),
            s => Err(format!("Hugging Face answered {s}.")),
        }
    };
    let info = get(format!("{}/api/models/{repo}", hf_base())).await?;
    let sha = info["sha"]
        .as_str()
        .ok_or("Hugging Face did not send the repo commit.")?
        .to_string();
    let tree = get(format!(
        "{}/api/models/{repo}/tree/{sha}?recursive=true",
        hf_base()
    ))
    .await?;
    let files = tree
        .as_array()
        .into_iter()
        .flatten()
        .filter(|f| {
            f["type"] == "file"
                && f["path"]
                    .as_str()
                    // .safetensors (TAESD) and .bin (whisper): `resolve` allows them only for kind image/voice.
                    .is_some_and(|p| {
                        let p = p.to_ascii_lowercase();
                        p.ends_with(".gguf") || p.ends_with(".safetensors") || p.ends_with(".bin")
                    })
        })
        .map(|f| HfFile {
            file: f["path"].as_str().unwrap_or_default().to_string(),
            size: f["lfs"]["size"]
                .as_u64()
                .or(f["size"].as_u64())
                .unwrap_or(0),
            sha256: f["lfs"]["oid"].as_str().map(String::from),
        })
        .collect();
    Ok((sha, files, hf_info(&info)))
}

/// Percent-encodes a search text for a URL query.
fn enc(q: &str) -> String {
    q.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

/// A GGUF repo found by Hugging Face search.
#[derive(Debug, Clone, Serialize)]
pub struct HfRepo {
    pub id: String,
    pub downloads: u64,
    pub likes: u64,
    /// Can the chosen engine load this type of model? None = Hey cannot say.
    pub known: Option<bool>,
    /// The number of parameters.
    pub params: Option<u64>,
    /// The day the repo was made, like "2026-04-01T…".
    pub created: Option<String>,
}

pub async fn hf_search(
    http: &reqwest::Client,
    q: &str,
    llama_dir: &Path,
) -> Result<Vec<HfRepo>, String> {
    let q = q.trim();
    if q.len() > 100 {
        return Err("Type 1 to 100 characters to search.".into());
    }
    // No words: the models that are popular now (the "Popular" button).
    let sort = if q.is_empty() {
        "trendingScore"
    } else {
        "downloads"
    };
    let url = format!(
        "{}/api/models?search={}&filter=gguf&sort={sort}&limit=30&expand[]=gguf&expand[]=downloads&expand[]=likes&expand[]=createdAt",
        hf_base(),
        enc(q)
    );
    let r = hf_auth(http.get(&url), &url)
        .send()
        .await
        .map_err(|e| format!("Cannot reach Hugging Face: {e}"))?;
    if !r.status().is_success() {
        return Err(format!("Hugging Face answered {}.", r.status()));
    }
    let v: Value = r
        .json()
        .await
        .map_err(|e| format!("Hugging Face sent a bad answer: {e}"))?;
    let texts = engine_texts(llama_dir);
    Ok(v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| {
            // "clip" is an image reader file, not the model.
            let arch = m["gguf"]["architecture"]
                .as_str()
                .filter(|a| !a.is_empty() && *a != "clip");
            Some(HfRepo {
                id: m["id"].as_str()?.to_string(),
                downloads: m["downloads"].as_u64().unwrap_or(0),
                likes: m["likes"].as_u64().unwrap_or(0),
                known: arch.and_then(|a| Some(knows(texts.as_ref()?, a))),
                params: m["gguf"]["total"].as_u64(),
                created: m["createdAt"].as_str().map(String::from),
            })
        })
        .collect())
}

/// The short texts in the engine's `llama.dll`. The model types that llama.cpp knows are among them, so this is right
/// for each build the user picks. None = no such file, or a build that looks different.
pub fn engine_texts(llama_dir: &Path) -> Option<Vec<String>> {
    let dll = std::fs::read(llama_dir.join("llama.dll")).ok()?;
    let texts: Vec<String> = dll
        .split(|b| *b == 0)
        .filter(|s| !s.is_empty() && s.len() <= 64 && s.is_ascii())
        .map(|s| String::from_utf8_lossy(s).into_owned())
        .collect();
    // Two old types that every build has.
    (knows(&texts, "falcon") && knows(&texts, "starcoder2")).then_some(texts)
}

/// The end of a text, not all of it: the linker stores "qwen2" only as the end of "rwkv6qwen2".
pub fn knows(texts: &[String], arch: &str) -> bool {
    texts.iter().any(|t| t.ends_with(arch))
}

/// Model types whose sparse attention ("indexer") llama.cpp b13526 has. Ling 3.3 has it too, under the type name of
/// the older Ling models, and the engine refuses that file.
/// shortcut: a list, because the DLL does not tell it; a newer engine may do more, so Hey only says "may not load".
const SPARSE: &[&str] = &[
    "deepseek32",
    "deepseek4",
    "deepseek41",
    "dots3note",
    "glm-dsa",
    "glm5-next",
    "hy_v4",
    "hy_v4_flash",
    "kimi-k31",
    "minimax-m3",
    "mistral-large4",
    "nemochonk",
    "qwen4exp",
];

/// The engine knows the type name, but maybe not this newer form of it.
fn too_new(head: &[u8], arch: &str) -> bool {
    let key = format!("{arch}.attention.indexer.");
    !SPARSE.contains(&arch) && head.windows(key.len()).any(|w| w == key.as_bytes())
}

/// What the start of a model file says.
#[derive(Default)]
pub struct Head {
    pub size: Option<u64>,
    pub moe: Option<bool>,
    pub arch: Option<String>,
    pub too_new: bool,
}

/// Before a download, from the first 2 MB of the file (PLAN 7.6): the size, the MoE status and the model type.
pub async fn peek(http: &reqwest::Client, part: &Part) -> Head {
    let none = Head {
        size: part.size,
        ..Head::default()
    };
    const HEAD: u64 = 2 << 20;
    let Ok(r) = hf_auth(http.get(&part.url), &part.url)
        .header(RANGE, format!("bytes=0-{}", HEAD - 1))
        .send()
        .await
    else {
        return none;
    };
    let total = match r.status() {
        // "bytes 0-2097151/18556685824"
        StatusCode::PARTIAL_CONTENT => r
            .headers()
            .get(CONTENT_RANGE)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.rsplit('/').next()?.parse().ok()),
        s if s.is_success() => r.content_length(),
        _ => return none,
    };
    // Read at most HEAD bytes, also from a server that ignores Range.
    let mut buf = Vec::new();
    let mut body = r.bytes_stream();
    while let Some(Ok(c)) = body.next().await {
        buf.extend_from_slice(&c);
        if buf.len() as u64 >= HEAD {
            break;
        }
    }
    let arch = hey_core::gguf::arch_from_prefix(&buf);
    Head {
        size: part.size.or(total),
        moe: hey_core::gguf::moe_from_prefix(&buf),
        too_new: arch.as_deref().is_some_and(|a| too_new(&buf, a)),
        arch,
    }
}

/// A start request: a Hugging Face repo + file, or any http(s) URL.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Start {
    pub repo: Option<String>,
    pub url: Option<String>,
    pub file: Option<String>,
    /// Optional sub-folder, for a model with an `mmproj` file (PLAN 7.1).
    pub folder: Option<String>,
    /// "image": an image model file (.gguf or .safetensors) for the image models folder (PLAN 15.2).
    /// "voice": a whisper model (.bin) for the voice models folder (PLAN 16).
    /// "formula": one of `FORMULA_FILES`, by `file` (PLAN 64).
    /// "search": `SEARCH_FILE` (PLAN 66).
    pub kind: Option<String>,
}

/// Download ids that start with this go to the image models folder, not the chat models folder.
pub const IMAGE_PREFIX: &str = "image-models/";
/// The same for voice models.
pub const VOICE_PREFIX: &str = "voice-models/";

/// And for the formula reader.
pub const FORMULA_PREFIX: &str = "formula-models/";

/// Pix2Text 1.5 (PLAN 64): name, repo and commit, size, SHA-256. A fixed list: the desktop app loads these files.
const FORMULA_FILES: [(&str, &str, u64, &str); 3] = [
    (
        "pix2text-mfd-1.5.onnx",
        "breezedeus/pix2text-mfd-1.5/resolve/f470a885e0fca1d3d2bfa2a54991db7ae01f1861",
        80311115,
        "40d4fc852d99bcbf25a9478897d2f49fbbb8f7fdd6569c088cd1c31386293bd7",
    ),
    (
        "encoder_model.onnx",
        "breezedeus/pix2text-mfr-1.5/resolve/1cef9f0bdcd6a4c63df7de1311fb0894593340cc",
        87510770,
        "080a3f660f08bc9ebcacdd96e34be6b6400f8c7e62d7cd0dd8251badc37f610b",
    ),
    (
        "decoder_model.onnx",
        "breezedeus/pix2text-mfr-1.5/resolve/1cef9f0bdcd6a4c63df7de1311fb0894593340cc",
        32026253,
        "917deb98e91a0453c5f234f58a0f32f9fb037de8527c7eb4ed394daf9e692f2a",
    ),
];

/// The folder of the formula reader, when all its files are there. A file gets its name only after its checksum passed.
pub fn formulas_ready() -> Option<std::path::PathBuf> {
    let dir = hey_core::paths::formula_dir();
    let all = FORMULA_FILES.iter().all(|f| dir.join(f.0).is_file());
    all.then_some(dir)
}

/// And for the search by meaning.
pub const SEARCH_PREFIX: &str = "search-model/";

/// Granite Embedding 97M Multilingual R2 (Apache 2.0, PLAN 66), fixed like the formula files.
pub const SEARCH_FILE: (&str, &str, u64, &str) = (
    "granite-embedding-97M-multilingual-r2-Q8_0.gguf",
    "mykor/granite-embedding-97m-multilingual-r2-GGUF/resolve/45ce642d3fab2033d167ec09641a159010f7d9d9",
    115061088,
    "25155b89638e501ac33495fa278d551d7545e1e2f62722a499bba1f064c080f2",
);

pub fn search_ready() -> bool {
    hey_core::paths::search_dir().join(SEARCH_FILE.0).is_file()
}

/// Image and voice files are not chat models: no MoE status.
pub fn side_model(id: &str) -> bool {
    [IMAGE_PREFIX, VOICE_PREFIX, FORMULA_PREFIX, SEARCH_PREFIX]
        .iter()
        .any(|p| id.starts_with(p))
}

/// Where the download `id` is saved.
pub fn dest_of(s: &hey_core::settings::Settings, id: &str) -> std::path::PathBuf {
    if let Some(rest) = id.strip_prefix(IMAGE_PREFIX) {
        s.image_models_dir().join(rest)
    } else if let Some(rest) = id.strip_prefix(VOICE_PREFIX) {
        s.voice_models_dir().join(rest)
    } else if let Some(rest) = id.strip_prefix(FORMULA_PREFIX) {
        hey_core::paths::formula_dir().join(rest)
    } else if let Some(rest) = id.strip_prefix(SEARCH_PREFIX) {
        hey_core::paths::search_dir().join(rest)
    } else {
        s.models_dir().join(id)
    }
}

/// Turns a start request into (id, url, size, sha256).
pub async fn resolve(http: &reqwest::Client, s: &Start) -> Result<(String, Part), String> {
    let fixed = match s.kind.as_deref() {
        Some("formula") => {
            let f = (FORMULA_FILES.iter()).find(|f| s.file.as_deref() == Some(f.0));
            let f = f.ok_or("This is not a file of the formula reader.")?;
            Some((FORMULA_PREFIX, f))
        }
        Some("search") => Some((SEARCH_PREFIX, &SEARCH_FILE)),
        _ => None,
    };
    if let Some((prefix, f)) = fixed {
        let part = Part {
            url: format!("{}/{}/{}", hf_base(), f.1, f.0),
            size: Some(f.2),
            sha256: Some(f.3.into()),
            ..Part::default()
        };
        return Ok((format!("{prefix}{}", f.0), part));
    }
    let (name, part) = if let Some(repo) = &s.repo {
        let file = s.file.as_deref().ok_or("Name the file in the repo.")?;
        let (sha, files, _) = hf_files(http, repo).await?;
        let f = files
            .iter()
            .find(|f| f.file == file)
            .ok_or_else(|| format!("The repo {repo} has no file '{file}'."))?;
        let url = format!("{}/{repo}/resolve/{sha}/{}", hf_base(), f.file);
        (
            file.rsplit('/').next().unwrap_or(file).to_string(),
            Part {
                url,
                size: Some(f.size),
                sha256: f.sha256.clone(),
                ..Part::default()
            },
        )
    } else {
        let url = s
            .url
            .as_deref()
            .ok_or("Give a Hugging Face repo or a URL.")?;
        if !(url.starts_with("https://") || url.starts_with("http://")) {
            return Err("Only http and https URLs can be downloaded.".into());
        }
        let from_url = url
            .split(['?', '#'])
            .next()
            .unwrap_or("")
            .rsplit('/')
            .next()
            .unwrap_or("");
        (
            s.file.clone().unwrap_or_else(|| from_url.to_string()),
            Part {
                url: url.to_string(),
                ..Part::default()
            },
        )
    };
    let image = s.kind.as_deref() == Some("image");
    let voice = s.kind.as_deref() == Some("voice");
    let lower = name.to_ascii_lowercase();
    let ok = if voice {
        lower.ends_with(".bin")
    } else {
        lower.ends_with(".gguf") || image && lower.ends_with(".safetensors")
    };
    if !safe_name(&name) || !ok {
        let want = if voice { ".bin" } else { ".gguf" };
        return Err(format!("'{name}' is not a {want} file name Hey can save."));
    }
    let id = match &s.folder {
        Some(d) if !safe_name(d) => return Err(format!("'{d}' is not a folder name Hey can use.")),
        Some(d) => format!("{d}/{name}"),
        None => name,
    };
    Ok((
        if image {
            format!("{IMAGE_PREFIX}{id}")
        } else if voice {
            format!("{VOICE_PREFIX}{id}")
        } else {
            id
        },
        part,
    ))
}

struct Entry {
    job: Job,
    stop: Arc<AtomicU8>,
}

/// All downloads of this engine.
#[derive(Default)]
pub struct Downloads {
    jobs: Mutex<BTreeMap<String, Entry>>,
}

impl Downloads {
    pub fn list(&self) -> Vec<Job> {
        self.jobs
            .lock()
            .unwrap()
            .values()
            .map(|e| e.job.clone())
            .collect()
    }

    pub fn get(&self, id: &str) -> Option<Job> {
        self.jobs.lock().unwrap().get(id).map(|e| e.job.clone())
    }

    /// The model was deleted: its finished download leaves the list too.
    pub fn forget_done(&self, id: &str) {
        self.jobs
            .lock()
            .unwrap()
            .retain(|k, e| !(k == id && e.job.state == "done"));
    }

    /// A download is running or checking its file: the CLI engine must not exit.
    pub fn busy(&self) -> bool {
        self.jobs
            .lock()
            .unwrap()
            .values()
            .any(|e| matches!(e.job.state, "running" | "verifying"))
    }

    fn update(&self, id: &str, f: impl FnOnce(&mut Job)) {
        if let Some(e) = self.jobs.lock().unwrap().get_mut(id) {
            f(&mut e.job);
        }
    }

    /// pause | resume | cancel. `keep_part` only matters for cancel.
    pub fn control(
        &self,
        e: &Arc<Engine>,
        id: &str,
        action: &str,
        keep_part: bool,
    ) -> Result<Job, String> {
        let (job, stop) = {
            let jobs = self.jobs.lock().unwrap();
            let en = jobs.get(id).ok_or_else(|| format!("No download '{id}'."))?;
            (en.job.clone(), en.stop.clone())
        };
        let dest = dest_of(&e.settings(), id);
        match (action, job.state) {
            ("pause", "running") => stop.store(PAUSE, Ordering::SeqCst),
            ("cancel", "running") => stop.store(
                if keep_part { CANCEL_KEEP } else { CANCEL },
                Ordering::SeqCst,
            ),
            ("cancel", "paused" | "failed") => {
                if !keep_part {
                    let _ = std::fs::remove_file(part_path(&dest));
                    let _ = std::fs::remove_file(meta_path(&dest));
                }
                self.update(id, |j| j.state = "canceled");
            }
            ("resume", "paused" | "failed" | "canceled")
                if part_path(&dest).exists() || meta_path(&dest).exists() =>
            {
                let part: Part = std::fs::read_to_string(meta_path(&dest))
                    .ok()
                    .and_then(|t| serde_json::from_str(&t).ok())
                    .ok_or("The download state file is missing. Start the download again.")?;
                self.run(e, id.to_string(), part);
            }
            (a, s) => return Err(format!("Cannot {a} a download that is {s}.")),
        }
        Ok(self.get(id).unwrap_or(job))
    }

    /// Starts (or returns) the download `id`.
    pub fn start(&self, e: &Arc<Engine>, id: String, part: Part) -> Result<Job, (u16, String)> {
        let dest = dest_of(&e.settings(), &id);
        if dest.exists() {
            return Err((409, format!("{id} is already in the models folder.")));
        }
        if let Some(j) = self
            .get(&id)
            .filter(|j| matches!(j.state, "running" | "verifying"))
        {
            return Ok(j);
        }
        // An old .part from another URL (another commit or file) is not ours to continue.
        let old: Option<Part> = std::fs::read_to_string(meta_path(&dest))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok());
        if old.as_ref().is_some_and(|o| o.url != part.url) {
            let _ = std::fs::remove_file(part_path(&dest));
        }
        let part = old
            .filter(|o| o.url == part.url)
            .map(|o| Part { paused: false, ..o })
            .unwrap_or(part);
        if let Some(dir) = dest.parent() {
            std::fs::create_dir_all(dir)
                .map_err(|err| (500, format!("Cannot create {}: {err}", dir.display())))?;
        }
        self.run(e, id.clone(), part);
        Ok(self.get(&id).unwrap_or_default())
    }

    fn run(&self, e: &Arc<Engine>, id: String, mut part: Part) {
        let stop = Arc::new(AtomicU8::new(RUN));
        let job = Job {
            id: id.clone(),
            url: part.url.clone(),
            size: part.size,
            done: have(&dest_of(&e.settings(), &id)),
            state: "running",
            ..Job::default()
        };
        self.jobs.lock().unwrap().insert(
            id.clone(),
            Entry {
                job,
                stop: stop.clone(),
            },
        );
        let e = e.clone();
        tokio::spawn(async move {
            let dest = dest_of(&e.settings(), &id);
            let dl = &e.downloads;
            part.paused = false;
            log(&format!("Download {id}: start from {}", part.url));
            let mut notice = None;
            let mut last = (Instant::now(), 0u64);
            let mut tries = 0;
            let result = loop {
                let r = fetch(
                    &e.http_out,
                    &dest,
                    &mut part,
                    &stop,
                    |done, size| {
                        let secs = last.0.elapsed().as_secs_f64();
                        let speed = if secs > 0.0 && done >= last.1 {
                            ((done - last.1) as f64 / secs) as u64
                        } else {
                            0
                        };
                        last = (Instant::now(), done);
                        dl.update(&id, |j| (j.done, j.size, j.speed) = (done, size, speed));
                    },
                    &mut notice,
                )
                .await;
                dl.update(&id, |j| j.notice = notice.clone());
                match r {
                    Err(Fail::Net(msg)) if tries < 5 => {
                        tries += 1;
                        log(&format!(
                            "Download {id}: {msg} Try {tries} of 5 again in {} s.",
                            tries * 5
                        ));
                        dl.update(&id, |j| {
                            j.notice = Some(format!("{msg} Trying again ({tries} of 5)."))
                        });
                        tokio::time::sleep(Duration::from_secs(tries * 5)).await;
                    }
                    other => break other,
                }
            };
            match result {
                Ok(()) => {
                    dl.update(&id, |j| (j.state, j.speed) = ("verifying", 0));
                    let (d, p) = (dest.clone(), part.clone());
                    match tokio::task::spawn_blocking(move || finish(&d, &p))
                        .await
                        .unwrap_or_else(|e| Err(e.to_string()))
                    {
                        Ok(()) => {
                            // An mmproj file is the image reader, not a model: no MoE status.
                            // Image models are not MoE either (PLAN 15.2).
                            let mmproj = side_model(&id)
                                || dest.file_name().is_some_and(|n| {
                                    n.to_string_lossy()
                                        .to_ascii_lowercase()
                                        .starts_with("mmproj")
                                });
                            let moe = if mmproj {
                                None
                            } else {
                                hey_core::gguf::Gguf::read(&dest).ok().map(|g| g.meta().moe)
                            };
                            log(&format!("Download {id}: done, verified (MoE: {moe:?})"));
                            // Rescan first: a client that sees "done" must also find the model in /v1/models.
                            e.rescan().await;
                            dl.update(&id, |j| {
                                (j.state, j.moe, j.done) = ("done", moe, j.size.unwrap_or(j.done))
                            });
                        }
                        Err(msg) => {
                            log(&format!("Download {id}: {msg}"));
                            dl.update(&id, |j| (j.state, j.error) = ("failed", Some(msg)));
                        }
                    }
                }
                Err(Fail::Stopped) => match stop.load(Ordering::SeqCst) {
                    PAUSE | CANCEL_KEEP => {
                        part.paused = true;
                        let _ = save_part(&dest, &part);
                        let state = if stop.load(Ordering::SeqCst) == PAUSE {
                            "paused"
                        } else {
                            "canceled"
                        };
                        log(&format!("Download {id}: {state}"));
                        dl.update(&id, |j| {
                            (j.state, j.speed, j.done) = (state, 0, have(&dest))
                        });
                    }
                    _ => {
                        let _ = std::fs::remove_file(part_path(&dest));
                        let _ = std::fs::remove_file(meta_path(&dest));
                        log(&format!("Download {id}: canceled, file deleted"));
                        dl.update(&id, |j| (j.state, j.speed) = ("canceled", 0));
                    }
                },
                Err(Fail::Net(msg) | Fail::Fatal(msg)) => {
                    let _ = save_part(&dest, &part);
                    log(&format!("Download {id}: failed: {msg}"));
                    dl.update(&id, |j| {
                        (j.state, j.error, j.speed) = ("failed", Some(msg), 0)
                    });
                }
            }
        });
    }

    /// Engine start: list unfinished downloads, and continue them unless paused or the setting is off.
    pub fn resume_all(&self, e: &Arc<Engine>) {
        let s = e.settings();
        self.resume_in(e, &s.models_dir(), "");
        self.resume_in(e, &s.image_models_dir(), IMAGE_PREFIX);
        self.resume_in(e, &s.voice_models_dir(), VOICE_PREFIX);
        self.resume_in(e, &hey_core::paths::formula_dir(), FORMULA_PREFIX);
        self.resume_in(e, &hey_core::paths::search_dir(), SEARCH_PREFIX);
    }

    fn resume_in(&self, e: &Arc<Engine>, root: &std::path::Path, prefix: &str) {
        let auto = e.settings().auto_resume_downloads;
        let root = root.to_path_buf();
        let dirs = std::iter::once(root.clone()).chain(
            std::fs::read_dir(&root)
                .into_iter()
                .flatten()
                .flatten()
                .map(|d| d.path())
                .filter(|p| p.is_dir()),
        );
        for dir in dirs {
            for f in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
                let name = f.file_name().to_string_lossy().to_string();
                let Some(model) = name.strip_suffix(".part.json") else {
                    continue;
                };
                let Some(part) = std::fs::read_to_string(f.path())
                    .ok()
                    .and_then(|t| serde_json::from_str::<Part>(&t).ok())
                else {
                    continue;
                };
                let id = if dir == root {
                    format!("{prefix}{model}")
                } else {
                    format!(
                        "{prefix}{}/{model}",
                        dir.file_name().unwrap_or_default().to_string_lossy()
                    )
                };
                if auto && !part.paused {
                    self.run(e, id, part);
                } else {
                    let done =
                        std::fs::metadata(part_path(&dir.join(model))).map_or(0, |m| m.len());
                    let job = Job {
                        id: id.clone(),
                        url: part.url,
                        size: part.size,
                        done,
                        state: "paused",
                        ..Job::default()
                    };
                    self.jobs.lock().unwrap().insert(
                        id,
                        Entry {
                            job,
                            stop: Arc::new(AtomicU8::new(PAUSE)),
                        },
                    );
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::extract::{Path as UrlPath, State};
    use axum::http::{HeaderMap, Response};
    use axum::routing::get;

    fn data() -> Vec<u8> {
        (0..300_000u32).map(|i| (i * 7 % 251) as u8).collect()
    }

    /// A bad file server: /ok follows Range, /norange ignores it, /drop breaks after half, /err answers 500.
    async fn server() -> (String, Arc<Mutex<Vec<String>>>) {
        let seen = Arc::new(Mutex::new(Vec::<String>::new()));
        let app = axum::Router::new()
            .route(
                "/{mode}/{name}",
                get(
                    |State(seen): State<Arc<Mutex<Vec<String>>>>,
                     UrlPath((mode, _)): UrlPath<(String, String)>,
                     h: HeaderMap| async move {
                        let d = data();
                        let range = h
                            .get("range")
                            .and_then(|v| v.to_str().ok())
                            .map(String::from);
                        seen.lock()
                            .unwrap()
                            .push(format!("{mode} {}", range.clone().unwrap_or_default()));
                        let start: usize = range
                            .as_deref()
                            .and_then(|r| r.strip_prefix("bytes=")?.strip_suffix('-')?.parse().ok())
                            .unwrap_or(0);
                        match mode.as_str() {
                            "err" => Response::builder()
                                .status(500)
                                .body(Body::from("oops, server error"))
                                .unwrap(),
                            "ok" if start > 0 => Response::builder()
                                .status(206)
                                .header(
                                    "content-range",
                                    format!("bytes {start}-{}/{}", d.len() - 1, d.len()),
                                )
                                .header("etag", "\"v1\"")
                                .body(Body::from(d[start..].to_vec()))
                                .unwrap(),
                            "drop" => {
                                // Says the full length, sends half, then breaks the connection.
                                let half = d[..d.len() / 2].to_vec();
                                // The break comes a bit later, so the headers and the first half go out first.
                                let cut = futures_util::stream::once(async {
                                    tokio::time::sleep(Duration::from_millis(300)).await;
                                    Err(std::io::Error::other("cut"))
                                });
                                let s =
                                    futures_util::stream::iter(vec![Ok::<_, std::io::Error>(half)])
                                        .chain(cut);
                                Response::builder()
                                    .header("content-length", d.len())
                                    .body(Body::from_stream(s))
                                    .unwrap()
                            }
                            _ => Response::builder()
                                .header("etag", "\"v1\"")
                                .body(Body::from(d))
                                .unwrap(),
                        }
                    },
                ),
            )
            .with_state(seen.clone());
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        (base, seen)
    }

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("hey-dl-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn sha(d: &[u8]) -> String {
        let p = tmp("hash-helper").join("x"); // own folder: tests run at the same time
        std::fs::write(&p, d).unwrap();
        crate::win::sha256_file(&p).unwrap()
    }

    async fn pull(
        url: String,
        dest: &Path,
        sha256: Option<String>,
    ) -> (Result<(), Fail>, Part, Option<String>) {
        let mut part = Part {
            url,
            size: Some(data().len() as u64),
            sha256,
            ..Part::default()
        };
        let mut notice = None;
        let r = fetch(
            &reqwest::Client::new(),
            dest,
            &mut part,
            &AtomicU8::new(RUN),
            |_, _| {},
            &mut notice,
        )
        .await;
        (r, part, notice)
    }

    #[tokio::test]
    async fn resumes_from_the_part_length_and_verifies() {
        let (base, seen) = server().await;
        let dir = tmp("resume");
        let dest = dir.join("m.gguf");
        std::fs::write(part_path(&dest), &data()[..1000]).unwrap(); // as if the app was killed after 1000 bytes
        let (r, part, notice) = pull(format!("{base}/ok/m.gguf"), &dest, Some(sha(&data()))).await;
        assert!(r.is_ok(), "{r:?}");
        assert!(notice.is_none());
        assert_eq!(seen.lock().unwrap().last().unwrap(), "ok bytes=1000-");
        finish(&dest, &part).unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), data());
        assert!(!part_path(&dest).exists() && !meta_path(&dest).exists());
    }

    #[tokio::test]
    async fn server_that_ignores_range_restarts_from_zero() {
        let (base, _) = server().await;
        let dest = tmp("norange").join("m.gguf");
        std::fs::write(part_path(&dest), b"garbage that must go").unwrap();
        let (r, part, notice) = pull(format!("{base}/norange/m.gguf"), &dest, None).await;
        assert!(r.is_ok());
        assert!(notice.unwrap().contains("from 0"));
        finish(&dest, &part).unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), data());
    }

    #[test]
    fn the_token_goes_only_to_hugging_face_and_a_locked_model_is_explained() {
        let v = hf_info(
            &json!({"tags": ["gguf", "license:mit"], "gated": "manual", "config": {"num_experts": 64}, "cardData": {"base_model": ["a/b"]}, "gguf": {"total": 7, "chat_template": "{% if tools %}"}}),
        );
        assert_eq!(
            (&v["moe"], &v["tools"], &v["thinking"], &v["gated"]),
            (&json!(true), &json!(true), &json!(false), &json!(true))
        );
        assert_eq!(
            (&v["license"], &v["base_model"]),
            (&json!("mit"), &json!("a/b"))
        );
        let v = hf_info(&json!({}));
        assert_eq!(
            (&v["moe"], &v["params"], &v["gated"]),
            (&json!(false), &Value::Null, &json!(false))
        );
        assert!(is_hf("https://huggingface.co/a/b/resolve/main/m.gguf"));
        for u in [
            "https://huggingface.co.evil.com/m.gguf",
            "https://evil.com/https://huggingface.co/m.gguf",
            "http://huggingface.co/m.gguf",
        ] {
            assert!(!is_hf(u), "{u}");
        }
        let hf = "https://huggingface.co/a/b/resolve/main/m.gguf";
        assert!(refused(StatusCode::UNAUTHORIZED, hf, false).contains("add your token"));
        assert!(refused(StatusCode::FORBIDDEN, hf, true).contains("refused your token"));
        assert!(refused(StatusCode::NOT_FOUND, hf, true).contains("404"));
        assert!(refused(StatusCode::UNAUTHORIZED, "https://x.org/m", false).contains("401"));
    }

    #[tokio::test]
    async fn error_body_is_never_written() {
        let (base, _) = server().await;
        let dest = tmp("err").join("m.gguf");
        std::fs::write(part_path(&dest), b"12345").unwrap();
        let (r, _, _) = pull(format!("{base}/err/m.gguf"), &dest, None).await;
        assert!(matches!(r, Err(Fail::Net(_))), "a 500 is retried");
        assert_eq!(std::fs::read(part_path(&dest)).unwrap(), b"12345");
    }

    #[tokio::test]
    async fn broken_connection_keeps_the_part_and_the_next_try_resumes() {
        let (base, seen) = server().await;
        let dest = tmp("drop").join("m.gguf");
        let (r, _, _) = pull(format!("{base}/drop/m.gguf"), &dest, None).await;
        assert!(matches!(r, Err(Fail::Net(_))), "{r:?}");
        let have = std::fs::metadata(part_path(&dest)).unwrap().len();
        assert_eq!(have, data().len() as u64 / 2);
        let (r, part, _) = pull(format!("{base}/ok/m.gguf"), &dest, None).await;
        assert!(r.is_ok());
        assert_eq!(
            seen.lock().unwrap().last().unwrap(),
            &format!("ok bytes={have}-")
        );
        finish(&dest, &part).unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), data());
    }

    #[tokio::test]
    async fn complete_part_gets_416_and_is_kept() {
        let (base, _) = server().await;
        let dest = tmp("full").join("m.gguf");
        std::fs::write(part_path(&dest), data()).unwrap();
        // The test server sends 206 with an empty body for a full file; a real server sends 416. Both must end OK.
        let (r, part, _) = pull(format!("{base}/ok/m.gguf"), &dest, None).await;
        assert!(r.is_ok(), "{r:?}");
        finish(&dest, &part).unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), data());
    }

    #[tokio::test]
    async fn wrong_sha256_deletes_the_file_and_makes_no_gguf() {
        let (base, _) = server().await;
        let dest = tmp("sha").join("m.gguf");
        let (r, part, _) = pull(format!("{base}/ok/m.gguf"), &dest, Some("00".repeat(32))).await;
        assert!(r.is_ok());
        let err = finish(&dest, &part).unwrap_err();
        assert!(err.contains("damaged"), "{err}");
        assert!(!dest.exists() && !part_path(&dest).exists());
    }

    #[test]
    fn disk_space_check_keeps_200_mb() {
        assert!(space(1_000, 300_000_000).is_ok());
        assert!(
            space(150_000_000, 300_000_000)
                .unwrap_err()
                .contains("Not enough disk space")
        );
        assert!(space(u64::MAX, 1 << 40).is_err());
    }

    #[tokio::test]
    async fn size_change_on_the_server_stops_before_writing() {
        let (base, _) = server().await;
        let dest = tmp("size").join("m.gguf");
        let mut part = Part {
            url: format!("{base}/norange/m.gguf"),
            size: Some(123),
            ..Part::default()
        };
        let r = fetch(
            &reqwest::Client::new(),
            &dest,
            &mut part,
            &AtomicU8::new(RUN),
            |_, _| {},
            &mut None,
        )
        .await;
        assert!(matches!(r, Err(Fail::Fatal(_))), "{r:?}");
        assert!(!part_path(&dest).exists());
    }

    #[test]
    fn search_text_is_encoded() {
        assert_eq!(enc("qwen3 30b&x=1"), "qwen3%2030b%26x%3D1");
    }

    #[tokio::test]
    async fn peek_reads_size_and_moe_from_the_start() {
        let app = axum::Router::new().route(
            "/m.gguf",
            get(|| async { Body::from(hey_core::gguf::testutil::model("qwen3moe", 8, "t")) }),
        );
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        let Head {
            size, moe, arch, ..
        } = peek(
            &reqwest::Client::new(),
            &Part {
                url: format!("{base}/m.gguf"),
                ..Part::default()
            },
        )
        .await;
        assert!(size.unwrap() > 0);
        assert_eq!(moe, Some(true));
        assert_eq!(arch.as_deref(), Some("qwen3moe"));
    }

    #[test]
    fn a_newer_form_of_a_known_type_is_seen() {
        let ling33 = b"GGUF..bailingmoe3.attention.indexer.top_k..";
        assert!(too_new(ling33, "bailingmoe3"));
        assert!(!too_new(
            b"GGUF..bailingmoe3.attention.head_count..",
            "bailingmoe3"
        ));
        assert!(!too_new(
            b"GGUF..qwen4exp.attention.indexer.top_k..",
            "qwen4exp"
        ));
    }

    #[test]
    fn the_engine_file_says_which_types_it_knows() {
        let d = std::env::temp_dir().join(format!("hey-arch-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let ask = |a: &str| engine_texts(&d).map(|t| knows(&t, a));
        assert_eq!(ask("gemma4"), None); // no engine
        std::fs::write(d.join("llama.dll"), b"MZ\0something else\0").unwrap();
        assert_eq!(ask("gemma4"), None); // not readable: never a false "no"
        std::fs::write(
            d.join("llama.dll"),
            b"MZ\0falcon\0starcoder2\0gemma4\0rwkv6qwen2\0x",
        )
        .unwrap();
        assert_eq!(ask("gemma4"), Some(true));
        assert_eq!(ask("qwen2"), Some(true));
        assert_eq!(ask("gemma"), Some(false));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn names_and_repos_are_checked() {
        assert!(safe_name("Qwen3-30B-A3B-Q4_K_M.gguf"));
        for bad in [
            "",
            "..",
            "../x.gguf",
            "a/b.gguf",
            "a\\b.gguf",
            "c:x.gguf",
            ".hidden.gguf",
            "x.gguf.",
            "a|b.gguf",
        ] {
            assert!(!safe_name(bad), "{bad}");
        }
        assert!(safe_repo("unsloth/Qwen3-30B-A3B-GGUF"));
        for bad in ["a", "a/b/c", "../b", "a/..", "a b/c"] {
            assert!(!safe_repo(bad), "{bad}");
        }
    }

    #[tokio::test]
    async fn resolve_checks_urls_and_names() {
        let http = reqwest::Client::new();
        let s = |url: &str, file: Option<&str>, folder: Option<&str>| Start {
            url: Some(url.into()),
            file: file.map(Into::into),
            folder: folder.map(Into::into),
            repo: None,
            kind: None,
        };
        let img = |url: &str, folder: Option<&str>| Start {
            kind: Some("image".into()),
            ..s(url, None, folder)
        };
        assert_eq!(
            resolve(&http, &img("https://x.org/a/sd.gguf", None))
                .await
                .unwrap()
                .0,
            "image-models/sd.gguf"
        );
        assert_eq!(
            resolve(
                &http,
                &img("https://x.org/a/taesd.safetensors", Some("taesd"))
            )
            .await
            .unwrap()
            .0,
            "image-models/taesd/taesd.safetensors"
        );
        let voice = Start {
            kind: Some("voice".into()),
            ..s("https://x.org/w/ggml-base.en.bin", None, None)
        };
        assert_eq!(
            resolve(&http, &voice).await.unwrap().0,
            "voice-models/ggml-base.en.bin"
        );
        assert!(
            resolve(&http, &s("https://x.org/w/ggml-base.en.bin", None, None))
                .await
                .is_err(),
            ".bin only for voice"
        );
        let formula = |file: &str| Start {
            kind: Some("formula".into()),
            ..s("https://x.org/bad.onnx", Some(file), None)
        };
        let (id, part) = resolve(&http, &formula("encoder_model.onnx"))
            .await
            .unwrap();
        assert_eq!(id, "formula-models/encoder_model.onnx");
        assert!(part.url.contains("/breezedeus/") && part.sha256.is_some());
        assert!(
            resolve(&http, &formula("bad.onnx")).await.is_err(),
            "only the files in the list"
        );
        let search = Start {
            kind: Some("search".into()),
            ..s("https://x.org/bad.gguf", Some("bad.gguf"), None)
        };
        let (id, part) = resolve(&http, &search).await.unwrap();
        assert_eq!(id, format!("search-model/{}", SEARCH_FILE.0));
        assert!(part.url.contains("/mykor/") && part.sha256.is_some() && side_model(&id));
        assert!(
            resolve(&http, &s("https://x.org/a/taesd.safetensors", None, None))
                .await
                .is_err(),
            "safetensors only for image models"
        );
        assert_eq!(
            resolve(&http, &s("https://x.org/a/m.gguf?download=1", None, None))
                .await
                .unwrap()
                .0,
            "m.gguf"
        );
        assert_eq!(
            resolve(&http, &s("https://x.org/a/m.gguf", None, Some("VL")))
                .await
                .unwrap()
                .0,
            "VL/m.gguf"
        );
        assert!(
            resolve(&http, &s("file:///c:/x.gguf", None, None))
                .await
                .is_err()
        );
        assert!(
            resolve(&http, &s("https://x.org/a/m.bin", None, None))
                .await
                .is_err()
        );
        assert!(
            resolve(&http, &s("https://x.org/a/m.gguf", Some("../m.gguf"), None))
                .await
                .is_err()
        );
        assert!(
            resolve(&http, &s("https://x.org/a/m.gguf", None, Some("..")))
                .await
                .is_err()
        );
    }
}
