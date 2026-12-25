//! Where Hey keeps its files (PLAN 3.1). Env overrides exist for dev (run.ps1) and tests.
use std::path::PathBuf;

pub fn is_dev() -> bool {
    std::env::var("HEY_DEV").is_ok_and(|v| v == "1")
}

fn env_dir(var: &str) -> Option<PathBuf> {
    std::env::var_os(var)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

/// What /health answers as `app`. The dev version has its own name: both may use the same port setting,
/// and one must never take the other's engine for its own.
pub fn health_name() -> &'static str {
    if is_dev() { "hey-dev" } else { "hey" }
}

fn app_name() -> &'static str {
    if is_dev() { "Hey-dev" } else { "Hey" }
}

/// `%APPDATA%\Hey`: settings.json, hey.db.
pub fn data_dir() -> PathBuf {
    env_dir("HEY_DATA_DIR").unwrap_or_else(|| {
        env_dir("APPDATA")
            .unwrap_or_else(std::env::temp_dir)
            .join(app_name())
    })
}

/// `%LOCALAPPDATA%\Hey`: engine.json, logs.
pub fn runtime_dir() -> PathBuf {
    env_dir("HEY_RUNTIME_DIR").unwrap_or_else(|| {
        env_dir("LOCALAPPDATA")
            .unwrap_or_else(std::env::temp_dir)
            .join(app_name())
    })
}

pub fn settings_file() -> PathBuf {
    data_dir().join("settings.json")
}

pub fn engine_file() -> PathBuf {
    runtime_dir().join("engine.json")
}

pub fn logs_dir() -> PathBuf {
    runtime_dir().join("logs")
}

/// The portable app folder. `hey.exe` lives in `<app>\cli\`, so its parent is the app folder.
pub fn app_dir() -> PathBuf {
    let exe = std::env::current_exe().unwrap_or_default();
    let dir = exe.parent().map(PathBuf::from).unwrap_or_default();
    if dir
        .file_name()
        .is_some_and(|n| n.eq_ignore_ascii_case("cli"))
    {
        dir.parent().map(PathBuf::from).unwrap_or(dir)
    } else {
        dir
    }
}

pub fn default_models_dir() -> PathBuf {
    env_dir("HEY_MODELS_DIR").unwrap_or_else(|| app_dir().join("models"))
}

/// The bundled engines, and the builds the updater downloads (PLAN 9).
pub fn engines_dir() -> PathBuf {
    env_dir("HEY_ENGINES_DIR").unwrap_or_else(|| app_dir().join("engine"))
}

pub fn default_llama_dir() -> PathBuf {
    env_dir("HEY_LLAMA_DIR").unwrap_or_else(|| app_dir().join("engine").join("llama"))
}

/// stable-diffusion.cpp `sd-server` (PLAN 15.2).
pub fn default_sd_dir() -> PathBuf {
    env_dir("HEY_SD_DIR").unwrap_or_else(|| app_dir().join("engine").join("sd"))
}

/// Image models live apart from chat models: the chat model scan and llama-server would list them.
pub fn default_image_models_dir() -> PathBuf {
    env_dir("HEY_IMAGE_MODELS_DIR").unwrap_or_else(|| app_dir().join("image-models"))
}

/// whisper.cpp `whisper-cli` (PLAN 16).
pub fn default_whisper_dir() -> PathBuf {
    env_dir("HEY_WHISPER_DIR").unwrap_or_else(|| app_dir().join("engine").join("whisper"))
}

/// ONNX Runtime and the PP-OCRv6 files: text from images (PLAN 33).
pub fn ocr_dir() -> PathBuf {
    env_dir("HEY_OCR_DIR").unwrap_or_else(|| app_dir().join("engine").join("ocr"))
}

/// Pix2Text: formulas from images, an extra download (PLAN 64).
pub fn formula_dir() -> PathBuf {
    env_dir("HEY_FORMULA_DIR").unwrap_or_else(|| app_dir().join("formula-models"))
}

/// Granite Embedding: search by meaning, an extra download (PLAN 66).
pub fn search_dir() -> PathBuf {
    env_dir("HEY_SEARCH_DIR").unwrap_or_else(|| app_dir().join("search-model"))
}

pub fn default_voice_models_dir() -> PathBuf {
    env_dir("HEY_VOICE_MODELS_DIR").unwrap_or_else(|| app_dir().join("voice-models"))
}

/// One engine per data set. The real app uses `Local\HeyEngine`; dev and tests get their own name,
/// so they never block each other.
pub fn mutex_name() -> String {
    if env_dir("HEY_RUNTIME_DIR").is_none() && !is_dev() {
        return r"Local\HeyEngine".into();
    }
    let key = runtime_dir().to_string_lossy().to_lowercase();
    let hash = key.bytes().fold(0xcbf29ce484222325u64, |h, b| {
        (h ^ b as u64).wrapping_mul(0x100000001b3)
    });
    format!(r"Local\HeyEngine-{hash:016x}")
}
