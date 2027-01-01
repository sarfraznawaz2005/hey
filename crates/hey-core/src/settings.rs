//! settings.json (PLAN 3.1, 6, 7.3). Missing file = defaults. A broken file is an error, never overwritten.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub api_port: u16,
    pub models_dir: Option<String>,
    /// Also list the models that LM Studio, Ollama and the Hugging Face folder have on this PC. Only read.
    pub other_apps_models: bool,
    /// One more folder with models, for example a moved LM Studio folder. Only read.
    pub more_models_dir: Option<String>,
    pub llama_dir: Option<String>,
    pub cli_default_model: Option<String>,
    pub api_default_model: Option<String>,
    /// 0 = never unload.
    pub idle_unload_minutes: u32,
    pub load_timeout_secs: u32,
    pub default_ctx: u32,
    /// 0 = auto (physical cores).
    pub threads: u32,
    /// Use a dedicated graphics card (built-in graphics are never used). None = only a good one, see `cards`.
    pub gpu: Option<bool>,
    /// The same for pictures, apart from chats: on a weak card pictures gain and chats do not (PLAN 92).
    pub gpu_images: Option<bool>,
    pub lock_model: bool,
    pub load_anyway: bool,
    pub strict_mode: bool,
    pub cli_thinking: bool,
    /// Thinking level a new chat in the app starts with: off, low, medium or high (PLAN 81).
    pub new_chat_thinking: String,
    pub api_key: Option<String>,
    /// Web origins (browser apps) that may call the API. Others get 403.
    pub allowed_origins: Vec<String>,
    pub models: BTreeMap<String, ModelSettings>,
    /// Desktop: the close button hides the window to the tray (PLAN 8.4). Off = close quits Hey.
    pub close_to_tray: bool,
    /// Desktop: no window at start, only the tray icon.
    pub start_in_tray: bool,
    /// Desktop: ask GitHub once a day for a newer Hey (PLAN 43).
    pub update_check: bool,
    /// Desktop: copy the chat file once a day (PLAN 38, 95).
    pub chat_backup: bool,
    /// Where the copies go. None = `backups` next to the chat file.
    pub backup_dir: Option<String>,
    /// Hugging Face repos the user keeps on the Models page to download later (PLAN 95).
    pub saved_models: Vec<String>,
    /// Desktop: a key that opens the quick window from any app, for example "Alt+Space". None = off.
    pub global_hotkey: Option<String>,
    /// Desktop: takes the selected text of any app into the quick window (PLAN 39).
    pub selection_hotkey: Option<String>,
    /// Engine start: continue unfinished model downloads (`*.part`) by itself (PLAN 7.6).
    pub auto_resume_downloads: bool,
    /// CLI: OS tools on by default (`hey -x` turns them on for one run). Off: each tool costs prompt tokens (PLAN 4.2).
    pub cli_tools: bool,
    /// CLI: per-tool trust, "allow" (no question), "ask" or "deny". Missing = read tools allow, others ask (PLAN 4.4).
    pub tool_trust: BTreeMap<String, String>,
    /// Where the user is, for example "Karachi, Pakistan". In the system note of Hey's own chats (desktop and CLI).
    pub location: Option<String>,
    /// Desktop: saved instructions (system prompts) by name, to pick in a new chat.
    pub roles: BTreeMap<String, String>,
    /// Desktop: the Tools switch (PLAN 22). One value for all chats and the quick window.
    pub app_tools: bool,
    /// CLI and desktop: web_search and web_fetch without -x / the wrench (PLAN 23). On by default.
    pub web_tools: bool,
    /// CLI and desktop: one answer stops after this many tool steps, so a model cannot loop without end.
    pub tool_steps: u32,
    /// CLI and desktop: no tool call runs longer than this many minutes; Hey stops it and tells the model.
    pub tool_minutes: u32,
    /// web_search: Exa first, then Tavily, else DuckDuckGo (PLAN 22). Stored as plain text in this file.
    pub exa_api_key: Option<String>,
    pub tavily_api_key: Option<String>,
    /// API: listen on all network cards, not only 127.0.0.1. Requests from other PCs need the API key (PLAN 5.3).
    pub lan_access: bool,
    /// How many models may stay loaded at once (1 or 2). The RAM check counts the loaded ones.
    pub models_max: u32,
    /// Desktop: load the model and read the open chat before the user presses Enter (PLAN 35).
    pub read_ahead: bool,
    /// Hey's own chats: of a long attached file, the model gets only the parts that fit the question (PLAN 48).
    pub quick_read: bool,
    /// llama-server saves what it has read to disk, also texts of other apps (PLAN 44).
    pub prompt_disk: bool,
    /// API: Hey downloads http(s) image URLs (public addresses only). Off: only data URLs and attachments.
    pub allow_image_urls: bool,
    /// Desktop: ask before a chat or message is deleted.
    pub confirm_delete: bool,
    /// Sampler values for all models (temperature, top_p, top_k, min_p, repeat_penalty).
    /// A request's own value wins, then the model's, then these (PLAN 7.3).
    pub params: BTreeMap<String, f64>,
    /// Desktop: the first-run setup is done (PLAN 8.5). Also set when Hey starts with chats already there.
    pub onboarded: bool,
    /// Images (PLAN 15.2): the sd-server folder and the image models folder. None = next to Hey.exe.
    pub sd_dir: Option<String>,
    pub image_models_dir: Option<String>,
    /// File name in the image models folder. None = the first one found.
    pub image_model: Option<String>,
    /// "WIDTHxHEIGHT", each 256-1024 and a multiple of 64.
    pub image_size: String,
    /// 0 = the model's own default (1 for SD-Turbo).
    pub image_steps: u32,
    /// None = a new random seed for each picture.
    pub image_seed: Option<u32>,
    pub image_negative: Option<String>,
    /// Where pictures are saved. None = `%APPDATA%\Hey\images`.
    pub images_dir: Option<String>,
    /// Voice input (PLAN 16): the mic button in the desktop app.
    pub voice: bool,
    /// The whisper.cpp folder and the voice models folder. None = next to Hey.exe.
    pub whisper_dir: Option<String>,
    pub voice_models_dir: Option<String>,
    /// File name in the voice models folder. None = ggml-base.en.bin, else the first one.
    pub voice_model: Option<String>,
    /// Microphone name. None = the Windows default.
    pub voice_device: Option<String>,
    /// Recording stops by itself after this many seconds.
    pub voice_max_secs: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ModelSettings {
    pub display_name: Option<String>,
    pub ctx: Option<u32>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub params: BTreeMap<String, f64>,
}

/// Sampler values Hey fills in when a request has none: (name, min, max).
pub const PARAMS: &[(&str, f64, f64)] = &[
    ("temperature", 0.0, 2.0),
    ("top_p", 0.0, 1.0),
    ("top_k", 0.0, 200.0),
    ("min_p", 0.0, 1.0),
    ("repeat_penalty", 0.5, 2.0),
];

/// Checks one sampler value; `None` = remove it.
pub fn check_param(name: &str, value: &str) -> Result<Option<f64>, String> {
    let Some(&(_, min, max)) = PARAMS.iter().find(|p| p.0 == name) else {
        let names: Vec<&str> = PARAMS.iter().map(|p| p.0).collect();
        return Err(format!(
            "Unknown parameter '{name}'. Parameters: {}.",
            names.join(", ")
        ));
    };
    let v = value.trim();
    if v.is_empty() || v.eq_ignore_ascii_case("none") {
        return Ok(None);
    }
    match v.parse::<f64>() {
        Ok(n) if (min..=max).contains(&n) => Ok(Some(n)),
        _ => Err(format!(
            "{name} must be a number from {min} to {max}, or none, got '{v}'."
        )),
    }
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            // Dev uses another port, so a running real engine and the dev engine do not clash.
            api_port: if crate::paths::is_dev() { 4748 } else { 4747 },
            models_dir: None,
            other_apps_models: true,
            more_models_dir: None,
            llama_dir: None,
            cli_default_model: None,
            api_default_model: None,
            idle_unload_minutes: 5,
            load_timeout_secs: 300,
            default_ctx: 8192,
            threads: 0,
            gpu: None,
            gpu_images: None,
            lock_model: false,
            load_anyway: false,
            strict_mode: false,
            cli_thinking: false,
            new_chat_thinking: "off".into(),
            api_key: None,
            // The Tauri desktop window (Epic 2).
            allowed_origins: DESKTOP_ORIGINS.iter().map(|o| o.to_string()).collect(),
            models: BTreeMap::new(),
            close_to_tray: true,
            start_in_tray: false,
            update_check: true,
            chat_backup: true,
            backup_dir: None,
            saved_models: Vec::new(),
            global_hotkey: None,
            selection_hotkey: Some("Ctrl+Alt+H".into()),
            auto_resume_downloads: true,
            app_tools: false,
            web_tools: true,
            tool_steps: 20,
            tool_minutes: 5,
            exa_api_key: None,
            tavily_api_key: None,
            lan_access: false,
            models_max: 1,
            read_ahead: true,
            quick_read: true,
            prompt_disk: true,
            allow_image_urls: false,
            confirm_delete: true,
            params: BTreeMap::new(),
            onboarded: false,
            sd_dir: None,
            image_models_dir: None,
            image_model: None,
            image_size: "512x512".into(),
            image_steps: 0,
            image_seed: None,
            image_negative: None,
            images_dir: None,
            voice: true,
            whisper_dir: None,
            voice_models_dir: None,
            voice_model: None,
            voice_device: None,
            voice_max_secs: 120,
            cli_tools: false,
            tool_trust: BTreeMap::new(),
            location: None,
            roles: BTreeMap::new(),
        }
    }
}

impl Settings {
    pub fn load() -> Result<Settings, String> {
        Self::load_from(&crate::paths::settings_file())
    }

    pub fn load_from(path: &Path) -> Result<Settings, String> {
        match std::fs::read_to_string(path) {
            Ok(text) => serde_json::from_str(&text).map_err(|e| {
                format!(
                    "Settings file {} is not valid: {e}. Fix or delete it.",
                    path.display()
                )
            }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Settings::default()),
            Err(e) => Err(format!("Cannot read {}: {e}", path.display())),
        }
    }

    pub fn save(&self) -> Result<(), String> {
        self.save_to(&crate::paths::settings_file())
    }

    /// Write to a temp file, then rename, so a crash never leaves half a file.
    pub fn save_to(&self, path: &Path) -> Result<(), String> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)
                .map_err(|e| format!("Cannot create {}: {e}", dir.display()))?;
        }
        let tmp = path.with_extension("json.tmp");
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        std::fs::write(&tmp, text).map_err(|e| format!("Cannot write {}: {e}", tmp.display()))?;
        std::fs::rename(&tmp, path).map_err(|e| format!("Cannot write {}: {e}", path.display()))
    }

    /// These settings came out of a backup, maybe from another PC; `now` = the ones in use. A folder that is not
    /// on this PC keeps its present value, and the chosen backup folder stays.
    pub fn restored(self, now: &Settings) -> Result<Settings, String> {
        let text = |e: serde_json::Error| e.to_string();
        let mut new = serde_json::to_value(&self).map_err(text)?;
        let old = serde_json::to_value(now).map_err(text)?;
        for (key, _) in KEYS {
            if matches!(find_key(key), Ok(Kind::Dir))
                && new[*key].as_str().is_some_and(|d| !Path::new(d).is_dir())
            {
                new[*key] = old[*key].clone();
            }
        }
        if now.backup_dir.is_some() {
            new["backup_dir"] = old["backup_dir"].clone();
        }
        new["onboarded"] = true.into();
        serde_json::from_value(new).map_err(text)
    }

    pub fn models_dir(&self) -> PathBuf {
        self.models_dir
            .as_ref()
            .map(PathBuf::from)
            .unwrap_or_else(crate::paths::default_models_dir)
    }

    pub fn llama_dir(&self) -> PathBuf {
        self.llama_dir
            .as_ref()
            .map(PathBuf::from)
            .or_else(|| crate::builds::chosen(&crate::paths::engines_dir(), "llama"))
            .unwrap_or_else(crate::paths::default_llama_dir)
    }

    pub fn sd_dir(&self) -> PathBuf {
        self.sd_dir
            .as_ref()
            .map(PathBuf::from)
            .or_else(|| crate::builds::chosen(&crate::paths::engines_dir(), "sd"))
            .unwrap_or_else(crate::paths::default_sd_dir)
    }

    pub fn image_models_dir(&self) -> PathBuf {
        self.image_models_dir
            .as_ref()
            .map(PathBuf::from)
            .unwrap_or_else(crate::paths::default_image_models_dir)
    }

    pub fn whisper_dir(&self) -> PathBuf {
        self.whisper_dir
            .as_ref()
            .map(PathBuf::from)
            .unwrap_or_else(crate::paths::default_whisper_dir)
    }

    pub fn voice_models_dir(&self) -> PathBuf {
        self.voice_models_dir
            .as_ref()
            .map(PathBuf::from)
            .unwrap_or_else(crate::paths::default_voice_models_dir)
    }

    pub fn images_dir(&self) -> PathBuf {
        self.images_dir
            .as_ref()
            .map(PathBuf::from)
            .unwrap_or_else(|| crate::paths::data_dir().join("images"))
    }

    pub fn threads(&self) -> u32 {
        if self.threads > 0 {
            return self.threads;
        }
        // shortcut: logical/2 as the physical core count, exact on Intel/AMD with SMT; read CPUID if a CPU without SMT gets slow.
        let logical = std::thread::available_parallelism()
            .map(|n| n.get() as u32)
            .unwrap_or(4);
        (logical / 2).max(1)
    }

    /// Threads for reading the prompt. Reading gains from some of the second threads per core, writing
    /// does not (i5-8250U, 4 cores: 6 threads read about 10-20 % faster). A number the user set counts for both.
    pub fn threads_read(&self) -> u32 {
        let t = self.threads();
        if self.threads > 0 { t } else { t + t / 2 }
    }

    pub fn display_name(&self, id: &str) -> Option<&str> {
        self.models.get(id).and_then(|m| m.display_name.as_deref())
    }

    pub fn get_key(&self, key: &str) -> Result<String, String> {
        if let Some(p) = key.strip_prefix("param.") {
            check_param(p, "none")?;
            return Ok(self
                .params
                .get(p)
                .map_or("(not set)".into(), |v| v.to_string()));
        }
        if key == "allowed_origins" {
            return Ok(self.allowed_origins.join(", "));
        }
        if let Some(tool) = key.strip_prefix("tool_trust.") {
            trust_tool(tool)?;
            return Ok(self
                .tool_trust
                .get(tool)
                .cloned()
                .unwrap_or_else(|| "(not set)".into()));
        }
        if let Some(name) = key.strip_prefix("role.") {
            let text = self.roles.get(name.trim()).cloned();
            return Ok(text.unwrap_or_else(|| "(not set)".into()));
        }
        find_key(key)?;
        let v = serde_json::to_value(self).map_err(|e| e.to_string())?;
        Ok(match &v[key] {
            serde_json::Value::Null => "(not set)".into(),
            serde_json::Value::String(s) => s.clone(),
            other => other.to_string(),
        })
    }

    /// `hey config set <key> <value>`: checks the key name and the value type and range.
    pub fn set_key(&mut self, key: &str, value: &str) -> Result<(), String> {
        if let Some(p) = key.strip_prefix("param.") {
            match check_param(p, value)? {
                Some(n) => self.params.insert(p.into(), n),
                None => self.params.remove(p),
            };
            return Ok(());
        }
        if let Some(name) = key.strip_prefix("role.") {
            let (name, text) = (name.trim(), value.trim());
            if name.is_empty() || name.chars().count() > 40 {
                return Err("The name of a role must have 1 to 40 characters.".into());
            }
            if text.is_empty() || text.eq_ignore_ascii_case("none") {
                self.roles.remove(name);
            } else {
                self.roles.insert(name.into(), text.into());
            }
            return Ok(());
        }
        if let Some(repo) = key.strip_prefix("saved_model.") {
            self.saved_models.retain(|r| r != repo);
            match value.trim().to_ascii_lowercase().as_str() {
                "none" | "false" => {}
                "true" if is_repo(repo) => self.saved_models.push(repo.into()),
                "true" => return Err(format!("'{repo}' is not a Hugging Face model name.")),
                v => return Err(format!("{key} must be true or none, got '{v}'.")),
            }
            return Ok(());
        }
        if key == "location" && (value.chars().count() > 80 || value.contains(char::is_control)) {
            return Err("location must be one line with up to 80 characters.".into());
        }
        if key == "new_chat_thinking" {
            let v = value.trim().to_ascii_lowercase();
            if !["off", "low", "medium", "high"].contains(&v.as_str()) {
                return Err("new_chat_thinking must be off, low, medium or high.".into());
            }
            self.new_chat_thinking = v;
            return Ok(());
        }
        if key == "image_size" {
            parse_size(value)?;
            self.image_size = value.trim().to_ascii_lowercase();
            return Ok(());
        }
        if key == "image_seed" {
            let v = value.trim();
            self.image_seed = if v.is_empty()
                || v.eq_ignore_ascii_case("random")
                || v.eq_ignore_ascii_case("none")
            {
                None
            } else {
                Some(v.parse().map_err(|_| {
                    format!(
                        "image_seed must be a number from 0 to 4294967295, or random, got '{v}'."
                    )
                })?)
            };
            return Ok(());
        }
        if key == "allowed_origins" {
            let list: Vec<String> = value
                .split([',', ' ', '\n'])
                .map(str::trim)
                .filter(|o| !o.is_empty() && !o.eq_ignore_ascii_case("none"))
                .map(String::from)
                .collect();
            if let Some(bad) = list.iter().find(|o| {
                !(o.starts_with("http://")
                    || o.starts_with("https://")
                    || o.starts_with("tauri://"))
                    || o.ends_with('/')
            }) {
                return Err(format!(
                    "allowed_origins: '{bad}' is not an origin. Use for example http://localhost:3000 (no path, no / at the end)."
                ));
            }
            // The desktop window's own origins always stay, or the app would lock itself out.
            self.allowed_origins = DESKTOP_ORIGINS
                .iter()
                .map(|o| o.to_string())
                .chain(
                    list.into_iter()
                        .filter(|o| !DESKTOP_ORIGINS.contains(&o.as_str())),
                )
                .collect();
            return Ok(());
        }
        if let Some(tool) = key.strip_prefix("tool_trust.") {
            trust_tool(tool)?;
            match value.trim().to_ascii_lowercase().as_str() {
                "none" | "" => self.tool_trust.remove(tool),
                v @ ("allow" | "ask" | "deny") => self.tool_trust.insert(tool.into(), v.into()),
                v => {
                    return Err(format!(
                        "{key} must be allow, ask, deny or none, got '{v}'."
                    ));
                }
            };
            return Ok(());
        }
        let kind = find_key(key)?;
        let v = value.trim();
        let new: serde_json::Value = match kind {
            Kind::Bool => match v.to_ascii_lowercase().as_str() {
                "auto" if key == "gpu" || key == "gpu_images" => serde_json::Value::Null,
                "true" | "on" | "yes" | "1" => true.into(),
                "false" | "off" | "no" | "0" => false.into(),
                _ => return Err(format!("{key} must be true or false, got '{v}'.")),
            },
            Kind::Int {
                min,
                max,
                zero_word,
            } => {
                if zero_word.is_some_and(|w| v.eq_ignore_ascii_case(w)) {
                    0.into()
                } else {
                    let n: u64 = v
                        .parse()
                        .map_err(|_| range_msg(key, min, max, zero_word, v))?;
                    if n < min || n > max {
                        return Err(range_msg(key, min, max, zero_word, v));
                    }
                    n.into()
                }
            }
            Kind::Text => {
                if v.is_empty() || v.eq_ignore_ascii_case("none") {
                    serde_json::Value::Null
                } else {
                    v.into()
                }
            }
            Kind::Hotkey => {
                if v.is_empty() || v.eq_ignore_ascii_case("none") {
                    serde_json::Value::Null
                } else {
                    parse_hotkey(v)?;
                    v.into()
                }
            }
            Kind::Dir => {
                if v.is_empty() || v.eq_ignore_ascii_case("none") {
                    serde_json::Value::Null
                } else if Path::new(v).is_dir() {
                    v.into()
                } else {
                    return Err(format!("{key}: folder '{v}' does not exist."));
                }
            }
        };
        let mut obj = serde_json::to_value(&*self).map_err(|e| e.to_string())?;
        obj[key] = new;
        *self = serde_json::from_value(obj).map_err(|e| format!("{key}: {e}"))?;
        Ok(())
    }
}

/// "owner/name", as Hugging Face writes it.
fn is_repo(repo: &str) -> bool {
    repo.len() <= 200
        && repo.split('/').count() == 2
        && repo.split('/').all(|p| {
            p.contains(|c: char| c.is_ascii_alphanumeric())
                && p.chars()
                    .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
        })
}

#[derive(Clone, Copy)]
enum Kind {
    Bool,
    Int {
        min: u64,
        max: u64,
        zero_word: Option<&'static str>,
    },
    Text,
    Dir,
    Hotkey,
}

pub const KEYS: &[(&str, &str)] = &[
    ("api_port", "1024-65535"),
    ("models_dir", "folder path, or none"),
    ("other_apps_models", "true/false"),
    ("more_models_dir", "folder path, or none"),
    ("llama_dir", "folder path, or none"),
    ("cli_default_model", "model id or name, or none"),
    ("api_default_model", "model id or name, or none"),
    ("idle_unload_minutes", "1-120, or never"),
    ("load_timeout_secs", "10-3600"),
    ("default_ctx", "512-1048576"),
    ("threads", "1-64, or auto"),
    (
        "gpu",
        "chats: true/false, or auto (a dedicated graphics card with 4 GB or more)",
    ),
    (
        "gpu_images",
        "pictures: true/false, or auto (a dedicated graphics card with 4 GB or more)",
    ),
    ("lock_model", "true/false"),
    ("load_anyway", "true/false"),
    ("strict_mode", "true/false"),
    ("cli_thinking", "true/false"),
    ("new_chat_thinking", "off, low, medium or high"),
    ("api_key", "text, or none"),
    (
        "location",
        "a place, for example Karachi, Pakistan, or none",
    ),
    ("close_to_tray", "true/false"),
    ("start_in_tray", "true/false"),
    ("update_check", "true/false"),
    (
        "chat_backup",
        "true/false (the app copies the chats once a day)",
    ),
    ("backup_dir", "folder for the chat backups, or none"),
    ("auto_resume_downloads", "true/false"),
    (
        "global_hotkey",
        "for example Alt+Space or Ctrl+Shift+H, or none",
    ),
    (
        "selection_hotkey",
        "for the selected text of any app, for example Ctrl+Alt+H, or none",
    ),
    ("cli_tools", "true/false"),
    ("tool_trust.<tool>", "allow, ask, deny, or none"),
    ("app_tools", "true/false"),
    ("web_tools", "true/false"),
    ("tool_steps", "5-100 (tool steps in one answer)"),
    ("tool_minutes", "1-60 (longest time for one tool, minutes)"),
    ("exa_api_key", "text, or none"),
    ("tavily_api_key", "text, or none"),
    ("lan_access", "true/false (other PCs need the api_key)"),
    ("models_max", "1-2"),
    ("read_ahead", "true/false"),
    (
        "quick_read",
        "true/false (of a long file, read only the parts that fit the question)",
    ),
    (
        "prompt_disk",
        "true/false (keep read texts on disk, up to 4 GB and 30 days)",
    ),
    ("allow_image_urls", "true/false"),
    ("confirm_delete", "true/false"),
    (
        "onboarded",
        "true/false (the app's first-run setup is done)",
    ),
    ("allowed_origins", "web origins, comma separated, or none"),
    ("sd_dir", "folder with sd-server.exe, or none"),
    ("image_models_dir", "folder path, or none"),
    ("images_dir", "folder for saved pictures, or none"),
    (
        "image_model",
        "file name in image_models_dir, or none (the first one)",
    ),
    (
        "image_size",
        "WIDTHxHEIGHT, 256-1024, multiples of 64, for example 512x512",
    ),
    ("image_steps", "1-50, or default"),
    ("image_seed", "0-4294967295, or random"),
    (
        "image_negative",
        "text the picture should not show, or none",
    ),
    ("voice", "true/false (the mic button in the app)"),
    ("whisper_dir", "folder with whisper-cli.exe, or none"),
    ("voice_models_dir", "folder path, or none"),
    (
        "voice_model",
        "file name in voice_models_dir, or none (ggml-base.en.bin)",
    ),
    (
        "voice_device",
        "microphone name, or none (the Windows default)",
    ),
    ("voice_max_secs", "10-600 (recording stops by itself)"),
    (
        "param.<name>",
        "temperature, top_p, top_k, min_p, repeat_penalty: a number, or none",
    ),
];

/// Keys that `config list` and `config get` never print.
pub const SECRET_KEYS: &[&str] = &["exa_api_key", "tavily_api_key"];

/// The Tauri desktop window's origins (Epic 2). `allowed_origins` always keeps them.
pub const DESKTOP_ORIGINS: &[&str] = &["http://tauri.localhost", "tauri://localhost"];

/// Keys the running engine reads only at start: a change needs an engine restart.
pub const RESTART_KEYS: &[&str] = &[
    "api_port",
    "models_dir",
    "other_apps_models",
    "more_models_dir",
    "llama_dir",
    "lan_access",
    "threads",
    "gpu",
    "models_max",
    "prompt_disk",
    "sd_dir",
    "image_models_dir",
];

/// The CLI OS tools (PLAN 4.4). The CLI defines them; settings only need the names.
pub const TOOL_NAMES: &[&str] = &[
    "run_shell",
    "read_file",
    "write_file",
    "edit_file",
    "list_dir",
    "find_files",
    "search_text",
    "make_dir",
    "move_path",
    "delete_path",
    "get_system_info",
    "web_search",
    "web_fetch",
];

fn trust_tool(tool: &str) -> Result<(), String> {
    if TOOL_NAMES.contains(&tool) {
        Ok(())
    } else {
        Err(format!(
            "Unknown tool '{tool}'. Tools: {}.",
            TOOL_NAMES.join(", ")
        ))
    }
}

fn find_key(key: &str) -> Result<Kind, String> {
    Ok(match key {
        "api_port" => Kind::Int {
            min: 1024,
            max: 65535,
            zero_word: None,
        },
        "models_dir" | "more_models_dir" | "llama_dir" | "sd_dir" | "image_models_dir"
        | "images_dir" | "whisper_dir" | "voice_models_dir" | "backup_dir" => Kind::Dir,
        "voice_model" | "voice_device" | "location" => Kind::Text,
        "voice_max_secs" => Kind::Int {
            min: 10,
            max: 600,
            zero_word: None,
        },
        "tool_steps" => Kind::Int {
            min: 5,
            max: 100,
            zero_word: None,
        },
        "tool_minutes" => Kind::Int {
            min: 1,
            max: 60,
            zero_word: None,
        },
        "cli_default_model" | "api_default_model" | "api_key" | "exa_api_key"
        | "tavily_api_key" | "image_model" | "image_negative" => Kind::Text,
        // Checked in set_key; listed here so get_key knows them.
        "image_size" | "image_seed" | "new_chat_thinking" => Kind::Text,
        "image_steps" => Kind::Int {
            min: 1,
            max: 50,
            zero_word: Some("default"),
        },
        "idle_unload_minutes" => Kind::Int {
            min: 1,
            max: 120,
            zero_word: Some("never"),
        },
        "load_timeout_secs" => Kind::Int {
            min: 10,
            max: 3600,
            zero_word: None,
        },
        "default_ctx" => Kind::Int {
            min: 512,
            max: 1_048_576,
            zero_word: None,
        },
        "threads" => Kind::Int {
            min: 1,
            max: 64,
            zero_word: Some("auto"),
        },
        "gpu"
        | "gpu_images"
        | "lock_model"
        | "load_anyway"
        | "strict_mode"
        | "cli_thinking"
        | "close_to_tray"
        | "start_in_tray"
        | "update_check"
        | "chat_backup"
        | "auto_resume_downloads"
        | "cli_tools"
        | "app_tools"
        | "web_tools"
        | "other_apps_models"
        | "lan_access"
        | "read_ahead"
        | "quick_read"
        | "prompt_disk"
        | "allow_image_urls"
        | "confirm_delete"
        | "voice"
        | "onboarded" => Kind::Bool,
        "models_max" => Kind::Int {
            min: 1,
            max: 2,
            zero_word: None,
        },
        "global_hotkey" | "selection_hotkey" => Kind::Hotkey,
        _ => {
            let names: Vec<&str> = KEYS.iter().map(|k| k.0).collect();
            return Err(format!(
                "Unknown setting '{key}'. Settings: {}.",
                names.join(", ")
            ));
        }
    })
}

/// "512x768" -> (512, 768). Each side 256-1024 and a multiple of 64 (what SD models take).
pub fn parse_size(text: &str) -> Result<(u32, u32), String> {
    let bad = || {
        format!(
            "Size '{}' is not valid. Use WIDTHxHEIGHT, each 256-1024 and a multiple of 64, for example 512x512.",
            text.trim()
        )
    };
    let (w, h) = text
        .trim()
        .to_ascii_lowercase()
        .split_once('x')
        .ok_or_else(bad)
        .and_then(|(w, h)| {
            Ok((
                w.trim().parse::<u32>().map_err(|_| bad())?,
                h.trim().parse::<u32>().map_err(|_| bad())?,
            ))
        })?;
    if [w, h]
        .iter()
        .all(|v| (256..=1024).contains(v) && v % 64 == 0)
    {
        Ok((w, h))
    } else {
        Err(bad())
    }
}

/// Windows RegisterHotKey modifier bits.
pub const MOD_ALT: u32 = 0x1;
pub const MOD_CONTROL: u32 = 0x2;
pub const MOD_SHIFT: u32 = 0x4;
pub const MOD_WIN: u32 = 0x8;

/// "Ctrl+Shift+H" -> (modifier bits, Windows virtual-key code). Needs at least one modifier,
/// so a plain key never gets stolen from every app.
pub fn parse_hotkey(text: &str) -> Result<(u32, u32), String> {
    let bad = || {
        format!("'{text}' is not a key. Use for example Alt+Space, Ctrl+Shift+H or Ctrl+Alt+F2.")
    };
    let parts: Vec<String> = text
        .split('+')
        .map(|p| p.trim().to_ascii_lowercase())
        .collect();
    let (key, mods) = parts.split_last().ok_or_else(bad)?;
    let mut bits = 0;
    for m in mods {
        bits |= match m.as_str() {
            "alt" => MOD_ALT,
            "ctrl" | "control" => MOD_CONTROL,
            "shift" => MOD_SHIFT,
            "win" => MOD_WIN,
            _ => return Err(bad()),
        };
    }
    if bits == 0 {
        return Err(format!(
            "'{text}' needs Ctrl, Alt, Shift or Win, so it does not block that key in other apps."
        ));
    }
    let vk = match key.as_str() {
        "space" => 0x20,
        k if k.len() == 1 && k.as_bytes()[0].is_ascii_alphanumeric() => {
            k.to_ascii_uppercase().as_bytes()[0] as u32
        }
        k if k.starts_with('f') => match k[1..].parse::<u32>() {
            Ok(n @ 1..=24) => 0x6F + n, // VK_F1 = 0x70
            _ => return Err(bad()),
        },
        _ => return Err(bad()),
    };
    Ok((bits, vk))
}

fn range_msg(key: &str, min: u64, max: u64, zero_word: Option<&str>, got: &str) -> String {
    match zero_word {
        Some(w) => format!("{key} must be {min}-{max} or {w}, got '{got}'."),
        None => format!("{key} must be {min}-{max}, got '{got}'."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("hey-core-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d.join("settings.json")
    }

    #[test]
    fn missing_file_gives_defaults_and_round_trips() {
        let p = tmp("rt");
        let s = Settings::load_from(&p).unwrap();
        assert_eq!(s, Settings::default());
        let mut s2 = s.clone();
        s2.idle_unload_minutes = 7;
        s2.models.insert(
            "m".into(),
            ModelSettings {
                display_name: Some("My model".into()),
                ctx: Some(4096),
                ..Default::default()
            },
        );
        s2.save_to(&p).unwrap();
        assert_eq!(Settings::load_from(&p).unwrap(), s2);
    }

    #[test]
    fn hotkeys_parse_and_need_a_modifier() {
        assert_eq!(parse_hotkey("Alt+Space").unwrap(), (MOD_ALT, 0x20));
        assert_eq!(
            parse_hotkey("ctrl + shift + h").unwrap(),
            (MOD_CONTROL | MOD_SHIFT, 0x48)
        );
        assert_eq!(
            parse_hotkey("Ctrl+Alt+F2").unwrap(),
            (MOD_CONTROL | MOD_ALT, 0x71)
        );
        assert_eq!(parse_hotkey("Win+7").unwrap(), (MOD_WIN, 0x37));
        assert!(parse_hotkey("Space").unwrap_err().contains("needs Ctrl"));
        assert!(parse_hotkey("Alt+F25").is_err());
        assert!(parse_hotkey("Hyper+A").is_err());
        assert!(parse_hotkey("Alt+Tab").is_err());
        let mut s = Settings::default();
        assert!(s.set_key("global_hotkey", "Q").is_err());
        s.set_key("global_hotkey", "Alt+Space").unwrap();
        assert_eq!(s.global_hotkey.as_deref(), Some("Alt+Space"));
        assert_eq!(s.gpu_images, None);
        s.set_key("gpu_images", "on").unwrap();
        assert_eq!(s.gpu_images, Some(true));
        s.set_key("gpu_images", "auto").unwrap();
        assert_eq!(s.gpu_images, None);
        assert_eq!(s.gpu, None);
        s.set_key("gpu", "off").unwrap();
        assert_eq!(s.gpu, Some(false));
        s.set_key("gpu", "auto").unwrap();
        assert_eq!(s.gpu, None);
        s.set_key("global_hotkey", "none").unwrap();
        assert_eq!(s.global_hotkey, None);
    }

    #[test]
    fn broken_file_is_an_error_not_defaults() {
        let p = tmp("broken");
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, "{ not json").unwrap();
        assert!(Settings::load_from(&p).unwrap_err().contains("not valid"));
    }

    #[test]
    fn voice_keys_check_values() {
        let mut s = Settings::default();
        assert!(s.voice && s.voice_max_secs == 120);
        s.set_key("voice", "false").unwrap();
        s.set_key("voice_max_secs", "30").unwrap();
        assert_eq!(s.tool_steps, 20);
        s.set_key("tool_steps", "50").unwrap();
        assert_eq!(s.tool_steps, 50);
        assert!(s.set_key("tool_steps", "1000").is_err());
        assert_eq!(s.tool_minutes, 5);
        s.set_key("tool_minutes", "10").unwrap();
        assert_eq!(s.tool_minutes, 10);
        assert!(
            s.set_key("tool_minutes", "0").is_err() && s.set_key("tool_minutes", "61").is_err()
        );
        s.set_key("voice_model", "ggml-tiny.en.bin").unwrap();
        s.set_key("voice_device", "Microphone (Realtek)").unwrap();
        assert_eq!(
            (
                s.voice,
                s.voice_max_secs,
                s.voice_model.as_deref(),
                s.voice_device.as_deref()
            ),
            (
                false,
                30,
                Some("ggml-tiny.en.bin"),
                Some("Microphone (Realtek)")
            )
        );
        assert!(
            s.set_key("voice_max_secs", "5")
                .unwrap_err()
                .contains("10-600")
        );
        s.set_key("voice_device", "none").unwrap();
        assert_eq!(s.voice_device, None);
        assert!(s.set_key("whisper_dir", "Z:\\no\\such").is_err());
    }

    #[test]
    fn new_chat_thinking_takes_only_the_levels() {
        let mut s = Settings::default();
        assert_eq!(s.new_chat_thinking, "off");
        assert!(s.set_key("new_chat_thinking", "max").is_err());
        s.set_key("new_chat_thinking", " High ").unwrap();
        assert_eq!(s.new_chat_thinking, "high");
    }

    #[test]
    fn image_keys_check_size_steps_and_seed() {
        let mut s = Settings::default();
        assert_eq!(parse_size("512x768"), Ok((512, 768)));
        for bad in ["500x512", "128x128", "2048x512", "512", "axb"] {
            assert!(s.set_key("image_size", bad).is_err(), "{bad}");
        }
        s.set_key("image_size", " 768X512 ").unwrap();
        assert_eq!(s.image_size, "768x512");
        s.set_key("image_steps", "4").unwrap();
        assert!(s.set_key("image_steps", "51").is_err());
        s.set_key("image_steps", "default").unwrap();
        assert_eq!(s.image_steps, 0);
        s.set_key("image_seed", "42").unwrap();
        assert_eq!(s.get_key("image_seed").unwrap(), "42");
        s.set_key("image_seed", "random").unwrap();
        assert_eq!(s.image_seed, None);
        assert!(s.set_key("image_seed", "-1").is_err());
        s.set_key("image_negative", "blurry, text").unwrap();
        assert_eq!(s.image_negative.as_deref(), Some("blurry, text"));
    }

    #[test]
    fn reading_gets_more_threads_unless_the_user_set_a_number() {
        let mut s = Settings::default();
        assert!(s.threads_read() >= s.threads());
        s.threads = 5;
        assert_eq!((s.threads(), s.threads_read()), (5, 5));
    }

    #[test]
    fn params_origins_and_new_keys() {
        let mut s = Settings::default();
        assert!(
            s.confirm_delete
                && !s.lan_access
                && s.models_max == 1
                && !s.allow_image_urls
                && s.read_ahead
                && s.quick_read
                && s.prompt_disk
        );
        s.set_key("param.temperature", "0.6").unwrap();
        s.set_key("param.top_k", "20").unwrap();
        assert_eq!(s.get_key("param.temperature").unwrap(), "0.6");
        assert!(
            s.set_key("param.temperature", "3")
                .unwrap_err()
                .contains("from 0 to 2")
        );
        assert!(
            s.set_key("param.seed", "1")
                .unwrap_err()
                .contains("Unknown parameter")
        );
        s.set_key("param.top_k", "none").unwrap();
        assert_eq!(s.params.len(), 1);
        s.set_key("allowed_origins", "http://localhost:3000, https://my.app")
            .unwrap();
        assert_eq!(
            s.get_key("allowed_origins").unwrap(),
            "http://tauri.localhost, tauri://localhost, http://localhost:3000, https://my.app"
        );
        s.set_key("allowed_origins", "none").unwrap();
        assert_eq!(
            s.allowed_origins, DESKTOP_ORIGINS,
            "the app's own origins cannot be removed"
        );
        assert!(s.set_key("allowed_origins", "localhost:3000").is_err());
        assert!(s.set_key("models_max", "3").is_err());
        s.set_key("models_max", "2").unwrap();
        s.set_key("lan_access", "on").unwrap();
        let back: Settings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(back, s);
    }

    #[test]
    fn set_key_checks_names_types_and_ranges() {
        let mut s = Settings::default();
        assert!(
            s.set_key("nope", "1")
                .unwrap_err()
                .contains("Unknown setting")
        );
        assert!(s.set_key("lock_model", "maybe").is_err());
        s.set_key("lock_model", "on").unwrap();
        assert!(s.lock_model);
        assert!(
            s.set_key("idle_unload_minutes", "500")
                .unwrap_err()
                .contains("1-120")
        );
        s.set_key("idle_unload_minutes", "never").unwrap();
        assert_eq!(s.idle_unload_minutes, 0);
        assert!(s.set_key("api_port", "80").is_err());
        assert!(s.set_key("api_port", "abc").is_err());
        s.set_key("api_port", "5000").unwrap();
        assert_eq!(s.get_key("api_port").unwrap(), "5000");
        s.set_key("location", "Karachi, Pakistan").unwrap();
        assert_eq!(s.location.as_deref(), Some("Karachi, Pakistan"));
        assert!(s.set_key("location", "a\nb").is_err());
        assert!(s.set_key("location", &"x".repeat(81)).is_err());
        s.set_key("location", "none").unwrap();
        assert_eq!(s.location, None);
        s.set_key("cli_default_model", "granite").unwrap();
        assert_eq!(s.get_key("cli_default_model").unwrap(), "granite");
        s.set_key("cli_default_model", "none").unwrap();
        assert_eq!(s.cli_default_model, None);
        assert!(s.set_key("models_dir", r"Z:\does\not\exist").is_err());
    }

    #[test]
    fn restored_settings_keep_folders_that_exist_here() {
        let here = std::env::temp_dir().to_string_lossy().into_owned();
        let gone = Some("Q:\\not\\here".to_string());
        let old = Settings {
            models_dir: gone.clone(),
            images_dir: Some(here.clone()),
            backup_dir: gone.clone(),
            location: Some("Karachi".into()),
            ..Settings::default()
        };
        let now = Settings {
            models_dir: Some("C:\\mine".into()),
            ..Settings::default()
        };
        let s = old.clone().restored(&now).unwrap();
        assert_eq!(s.models_dir.as_deref(), Some("C:\\mine"));
        assert_eq!(s.images_dir, Some(here.clone()));
        assert_eq!(s.backup_dir, None);
        assert_eq!(s.location.as_deref(), Some("Karachi"));
        assert!(s.onboarded);
        let now = Settings {
            backup_dir: Some(here.clone()),
            ..Settings::default()
        };
        assert_eq!(old.restored(&now).unwrap().backup_dir, Some(here));
    }

    #[test]
    fn saved_models_are_added_once_and_removed() {
        let mut s = Settings::default();
        s.set_key("saved_model.org/a-GGUF", "true").unwrap();
        s.set_key("saved_model.org/b.v2_GGUF", "true").unwrap();
        s.set_key("saved_model.org/a-GGUF", "true").unwrap();
        assert_eq!(s.saved_models, ["org/b.v2_GGUF", "org/a-GGUF"]);
        for bad in ["", "a", "a/b/c", "../x", "a/b?c", "a/"] {
            assert!(
                s.set_key(&format!("saved_model.{bad}"), "true").is_err(),
                "{bad}"
            );
        }
        s.set_key("saved_model.org/b.v2_GGUF", "none").unwrap();
        assert_eq!(s.saved_models, ["org/a-GGUF"]);
    }

    #[test]
    fn roles_are_kept_by_name() {
        let mut s = Settings::default();
        s.set_key(
            "role.My translator",
            "Translate to English.\nOnly the text.",
        )
        .unwrap();
        assert_eq!(
            s.get_key("role.My translator").unwrap(),
            "Translate to English.\nOnly the text."
        );
        let back: Settings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(back.roles, s.roles);
        assert!(s.set_key("role. ", "x").is_err());
        assert!(s.set_key(&format!("role.{}", "n".repeat(41)), "x").is_err());
        s.set_key("role.My translator", "none").unwrap();
        assert!(s.roles.is_empty());
    }
}
