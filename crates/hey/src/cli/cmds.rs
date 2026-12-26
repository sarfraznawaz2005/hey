//! `hey status | stop | unload | models | config` (PLAN 4.3).
use super::client;
use super::run::{CTRL_C, ERROR, NO_ENGINE, NOT_FOUND, OK, USAGE};
use hey_core::settings::{KEYS, Settings};
use serde_json::Value;

fn gb(b: u64) -> String {
    if b < 1_000_000_000 {
        format!("{:.0} MB", b as f64 / 1e6)
    } else {
        format!("{:.1} GB", b as f64 / 1e9)
    }
}

pub async fn status(s: &Settings) -> i32 {
    let Some(c) = client::running(s).await else {
        println!("Engine: not running (it starts by itself when you ask something).");
        println!("Models folder: {}", s.models_dir().display());
        return OK;
    };
    let v: Value = match c.get("/hey/status").send().await {
        Ok(r) => r.json().await.unwrap_or(Value::Null),
        Err(e) => {
            eprintln!("The engine did not answer: {e}");
            return ERROR;
        }
    };
    let list = |k: &str| {
        v[k].as_array()
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .unwrap_or_default()
    };
    let loaded = list("loaded");
    let loading = list("loading");
    println!(
        "Engine: running, version {}, pid {}, API {}/v1",
        v["version"].as_str().unwrap_or("?"),
        v["pid"],
        c.base
    );
    if let Some(who) = v["port_user"].as_str() {
        println!(
            "Port {} is used by {who}. Other apps must call the address above.",
            v["wanted_port"]
        );
    }
    println!(
        "llama-server: {}",
        if v["llama"]["running"] == true {
            "running"
        } else {
            "STOPPED (restart Hey)"
        }
    );
    println!(
        "Loaded model: {}",
        if loaded.is_empty() { "none" } else { &loaded }
    );
    if !loading.is_empty() {
        println!("Loading: {loading}");
    }
    println!(
        "RAM: {} free of {}",
        gb(v["ram"]["free_bytes"].as_u64().unwrap_or(0)),
        gb(v["ram"]["total_bytes"].as_u64().unwrap_or(0))
    );
    let idle = v["idle_unload_minutes"].as_u64().unwrap_or(0);
    println!(
        "Unload after idle: {}",
        if idle == 0 {
            "never".to_string()
        } else {
            format!("{idle} min")
        }
    );
    println!("Models folder: {}", v["models_dir"].as_str().unwrap_or(""));
    OK
}

pub async fn stop(s: &Settings) -> i32 {
    let Some(c) = client::running(s).await else {
        println!("The engine is not running.");
        return OK;
    };
    if let Err(e) = c.post("/hey/shutdown").send().await {
        eprintln!("The engine did not answer: {e}");
        return ERROR;
    }
    let start = std::time::Instant::now();
    let limit = crate::engine::SAVE_SECS + 20; // it may save a long text first
    while start.elapsed().as_secs() < limit {
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
        // It stops answering first, then saves; the file goes last.
        if client::running(s).await.is_none() && !hey_core::paths::engine_file().exists() {
            println!("The engine stopped.");
            return OK;
        }
    }
    eprintln!("The engine did not stop in {limit} s.");
    ERROR
}

/// `hey cleanup` (PLAN 3.1): nothing of Hey stays in Windows after the user deletes the folder.
/// `delete` = also the chats and settings, without a question (the desktop app asked already).
pub async fn cleanup(s: &Settings, delete: bool) -> i32 {
    use hey_core::paths;
    if stop(s).await != OK {
        return ERROR;
    }
    if let Err(e) = crate::setup::remove_all(&crate::setup::Keys::real(), &crate::setup::cli_dir())
    {
        eprintln!("{e}");
        return ERROR;
    }
    println!("Hey is no longer in PATH and does not start at login.");
    let mut dirs = vec![paths::data_dir(), paths::runtime_dir()];
    // The app window's web data. Dev and tests share its name with the real app, so they leave it.
    if !paths::is_dev()
        && std::env::var_os("HEY_DATA_DIR").is_none()
        && let Some(l) = std::env::var_os("LOCALAPPDATA")
    {
        dirs.push(std::path::Path::new(&l).join("app.hey.desktop"));
    }
    println!(
        "Your chats, settings and saved pictures: {}\nLogs: {}",
        dirs[0].display(),
        dirs[1].display()
    );
    if !delete {
        use std::io::{IsTerminal, Write};
        if !std::io::stdin().is_terminal() {
            println!("They stay. To delete them too: hey cleanup --delete-data");
            return OK;
        }
        print!("Delete them for good? [y/N] ");
        let _ = std::io::stdout().flush();
        let mut a = String::new();
        let _ = std::io::stdin().read_line(&mut a);
        if !matches!(a.trim().to_lowercase().as_str(), "y" | "yes") {
            println!("They stay. You can now delete the Hey folder.");
            return OK;
        }
    }
    crate::win::cred_delete(&crate::engine::downloads::hf_token_target());
    for d in dirs.into_iter().filter(|d| d.exists()) {
        // Hey.exe may still close its chat file: try for 15 s.
        let mut last = None;
        for _ in 0..30 {
            // The chat file first: while Hey.exe has it open, nothing is deleted.
            let db = d.join("hey.db");
            last = (if db.exists() {
                std::fs::remove_file(&db)
            } else {
                Ok(())
            })
            .and_then(|_| std::fs::remove_dir_all(&d))
            .err();
            if last.is_none() || !d.exists() {
                last = None;
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        }
        if let Some(e) = last {
            eprintln!(
                "Cannot delete {}: {e}. Quit Hey and try again.",
                d.display()
            );
            return ERROR;
        }
    }
    println!("Deleted. You can now delete the Hey folder.");
    OK
}

pub async fn unload(s: &Settings) -> i32 {
    let Some(c) = client::running(s).await else {
        println!("The engine is not running, so no model is loaded.");
        return OK;
    };
    match c.post("/hey/unload").send().await {
        Ok(r) => {
            let v: Value = r.json().await.unwrap_or(Value::Null);
            let ids: Vec<&str> = v["unloaded"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            println!(
                "{}",
                if ids.is_empty() {
                    "No model was loaded.".to_string()
                } else {
                    format!("Unloaded: {}", ids.join(", "))
                }
            );
            OK
        }
        Err(e) => {
            eprintln!("The engine did not answer: {e}");
            ERROR
        }
    }
}

pub async fn models(s: &Settings) -> i32 {
    let c = match client::ensure(s, false).await {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{e}");
            return NO_ENGINE;
        }
    };
    let v: Value = match c.get("/v1/models").send().await {
        Ok(r) => r.json().await.unwrap_or(Value::Null),
        Err(e) => {
            eprintln!("The engine did not answer: {e}");
            return ERROR;
        }
    };
    // Image models (PLAN 15.2) are listed on their own line below.
    let (images, data): (Vec<Value>, Vec<Value>) = v["data"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .partition(|m| m["type"] == "image");
    if data.is_empty() {
        println!("No models. Put .gguf files in {}", s.models_dir().display());
        return OK;
    }
    println!(
        "{:<42} {:>8}  {:<4} {:<8} {:<9} FEATURES",
        "MODEL", "SIZE", "MOE", "LOADED", "PARAMS"
    );
    for m in data {
        let caps = &m["capabilities"];
        let mut feats = Vec::new();
        match caps["thinking"].as_str() {
            Some("toggle") => feats.push("thinking"),
            Some("effort") => feats.push("thinking (effort)"),
            Some("always") => feats.push("thinking (always)"),
            _ => {}
        }
        if caps["tools"] == true {
            feats.push("tools");
        }
        if caps["vision"] == true {
            feats.push("vision");
        }
        let params = match (
            m["params"]["total"].as_u64(),
            m["params"]["active"].as_u64(),
        ) {
            (Some(t), Some(a)) if a < t => format!("{:.0}B/{:.1}B", t as f64 / 1e9, a as f64 / 1e9),
            (Some(t), _) => format!("{:.1}B", t as f64 / 1e9),
            _ => "?".into(),
        };
        let mut name = m["display_name"].as_str().unwrap_or("").to_string();
        if name != m["id"].as_str().unwrap_or("") {
            name = format!("{name} ({})", m["id"].as_str().unwrap_or(""));
        }
        println!(
            "{:<42} {:>8}  {:<4} {:<8} {:<9} {}{}",
            name,
            gb(m["size_bytes"].as_u64().unwrap_or(0)),
            if m["moe"] == true { "yes" } else { "NO" },
            m["status"].as_str().unwrap_or(""),
            params,
            feats.join(", "),
            m["error"]
                .as_str()
                .map(|e| format!("  (error: {e})"))
                .unwrap_or_default()
        );
    }
    if !images.is_empty() {
        let list: Vec<String> = images
            .iter()
            .map(|m| {
                format!(
                    "{} ({})",
                    m["id"].as_str().unwrap_or(""),
                    gb(m["size_bytes"].as_u64().unwrap_or(0))
                )
            })
            .collect();
        println!("\nImage models (hey image): {}", list.join(", "));
    }
    OK
}

pub fn config_list(s: &Settings) -> i32 {
    for (k, range) in KEYS {
        let v = if k.starts_with("tool_trust.") {
            let set: Vec<String> = s
                .tool_trust
                .iter()
                .map(|(t, v)| format!("{t}={v}"))
                .collect();
            if set.is_empty() {
                "(not set)".into()
            } else {
                set.join(" ")
            }
        } else {
            s.get_key(k).unwrap_or_default()
        };
        let shown = if (*k == "api_key" || hey_core::settings::SECRET_KEYS.contains(k))
            && v != "(not set)"
        {
            "(set, hidden)".to_string()
        } else {
            v
        };
        println!("{k:<22} {shown:<30} {range}");
    }
    println!("\nFile: {}", hey_core::paths::settings_file().display());
    OK
}

pub fn config_get(s: &Settings, key: &str) -> i32 {
    match s.get_key(key) {
        Ok(v) if hey_core::settings::SECRET_KEYS.contains(&key) && v != "(not set)" => {
            println!("(set, hidden)");
            OK
        }
        Ok(v) => {
            println!("{v}");
            OK
        }
        Err(e) => {
            eprintln!("{e}");
            USAGE
        }
    }
}

pub fn config_set(mut s: Settings, key: &str, value: &str) -> i32 {
    if let Err(e) = s.set_key(key, value) {
        eprintln!("{e}");
        return USAGE;
    }
    if let Err(e) = s.save() {
        eprintln!("{e}");
        return ERROR;
    }
    println!("{key} = {}", s.get_key(key).unwrap_or_default());
    println!("A running engine uses the new value after: hey stop");
    OK
}

/// `hey pull <hf-repo|url> [file]` (PLAN 4.3). The engine downloads; this shows the progress.
/// Ctrl+C pauses; the same command continues.
pub async fn pull(s: &Settings, words: &[String]) -> i32 {
    let c = match client::ensure(s, true).await {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{e}");
            return NO_ENGINE;
        }
    };
    let src = words[0].as_str();
    let file = words.get(1).cloned();
    let body = if src.starts_with("http://") || src.starts_with("https://") {
        serde_json::json!({"url": src, "file": file})
    } else if let Some(f) = file {
        serde_json::json!({"repo": src, "file": f})
    } else {
        // No file named: list the repo's GGUF files.
        let v: Value = match c
            .get(&format!("/hey/hf/files?repo={src}")) /* the engine checks the repo name */
            .send()
            .await
        {
            Ok(r) => r.json().await.unwrap_or(Value::Null),
            Err(e) => {
                eprintln!("The engine did not answer: {e}");
                return ERROR;
            }
        };
        let Some(files) = v["files"].as_array() else {
            eprintln!(
                "{}",
                v["error"]["message"]
                    .as_str()
                    .unwrap_or("Hugging Face did not answer.")
            );
            return ERROR;
        };
        if files.is_empty() {
            eprintln!("{src} has no .gguf files.");
            return ERROR;
        }
        println!("{:<64} {:>10}", "FILE", "SIZE");
        for f in files {
            println!(
                "{:<64} {:>10}",
                f["file"].as_str().unwrap_or(""),
                gb(f["size"].as_u64().unwrap_or(0))
            );
        }
        println!("\nPick one: hey pull {src} <FILE>");
        return OK;
    };
    // Not a stop: an engine update may add the type, and the user can press Ctrl+C.
    if let Ok(r) = c.post("/hey/downloads/peek").json(&body).send().await
        && let Ok(p) = r.json::<Value>().await
        && (p["known"] == false || p["unsure"] == true)
    {
        if p["unsure"] == true {
            eprintln!(
                "Warning: this file is a newer form of the model type '{}'. This engine may not load it.",
                p["arch"].as_str().unwrap_or("")
            );
        } else {
            eprintln!(
                "Warning: this engine does not know the model type '{}', so the model will not load. A newer engine may know it.",
                p["arch"].as_str().unwrap_or("")
            );
        }
    }
    let job: Value = match c.post("/hey/downloads").json(&body).send().await {
        Ok(r) => r.json().await.unwrap_or(Value::Null),
        Err(e) => {
            eprintln!("The engine did not answer: {e}");
            return ERROR;
        }
    };
    let Some(id) = job["id"].as_str().map(String::from) else {
        eprintln!(
            "{}",
            job["error"]["message"]
                .as_str()
                .unwrap_or("The download did not start.")
        );
        return ERROR;
    };
    eprintln!(
        "Downloading {id} ({}) from {}",
        job["size"].as_u64().map_or("size unknown".into(), gb),
        job["url"].as_str().unwrap_or("")
    );
    eprintln!("Ctrl+C pauses. Run the same command again to continue.");
    let mut notice = String::new();
    loop {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {
                let _ = c.post("/hey/downloads/action").json(&serde_json::json!({"id": id, "action": "pause"})).send().await;
                eprintln!("\nPaused. The part file stays. Run the same command again to continue.");
                return CTRL_C;
            }
            _ = tokio::time::sleep(std::time::Duration::from_secs(1)) => {}
        }
        let v: Value = match c.get("/hey/downloads").send().await {
            Ok(r) => r.json().await.unwrap_or(Value::Null),
            Err(e) => {
                eprintln!("\nThe engine stopped answering: {e}");
                return ERROR;
            }
        };
        let Some(j) = v["downloads"]
            .as_array()
            .and_then(|a| a.iter().find(|j| j["id"] == id.as_str()))
        else {
            eprintln!("\nThe download is gone from the engine.");
            return ERROR;
        };
        if let Some(n) = j["notice"].as_str().filter(|n| *n != notice) {
            notice = n.to_string();
            eprintln!("\n{n}");
        }
        let done = j["done"].as_u64().unwrap_or(0);
        match j["state"].as_str().unwrap_or("") {
            "running" => {
                let speed = j["speed"].as_u64().unwrap_or(0);
                let (pct, eta) = match j["size"].as_u64() {
                    Some(t) if t > 0 => (
                        format!("{:5.1}%", done as f64 * 100.0 / t as f64),
                        match (t - done.min(t)).checked_div(speed) {
                            Some(left) if left < 60 => format!(", {left} s left"),
                            Some(left) => format!(", {} min left", left / 60),
                            None => String::new(),
                        },
                    ),
                    _ => (String::new(), String::new()),
                };
                eprint!(
                    "\r{pct} {} at {:.1} MB/s{eta}      ",
                    gb(done),
                    speed as f64 / 1e6
                );
            }
            "verifying" => eprint!("\rChecking the file (SHA-256)...                         "),
            "done" => {
                let moe = match j["moe"].as_bool() {
                    Some(true) => "It is a MoE model.",
                    Some(false) if done > crate::engine::validate::SLOW_DENSE => {
                        "Warning: it is NOT a MoE model, so it will be slow."
                    }
                    Some(false) => "It is not a MoE model, but small enough to be fast.",
                    None => "Hey could not read its header.",
                };
                eprintln!(
                    "\rDone and verified: {}. {moe}                    ",
                    s.models_dir().join(&id).display()
                );
                return OK;
            }
            "failed" => {
                eprintln!(
                    "\nThe download failed: {}",
                    j["error"].as_str().unwrap_or("unknown error")
                );
                return ERROR;
            }
            other => {
                eprintln!("\nThe download is {other}.");
                return ERROR;
            }
        }
    }
}

/// `hey chats list | show <id> | export <id> [--md] | delete <id>` (PLAN 4.3). Reads hey.db directly; no engine needed.
pub fn chats(words: &[String]) -> i32 {
    let db = match hey_core::db::Db::open_default() {
        Ok(d) => d,
        Err(e) => {
            eprintln!("Cannot open the chat database: {e}");
            return ERROR;
        }
    };
    let w: Vec<&str> = words.iter().map(String::as_str).collect();
    let get = |id: &str| -> Result<(hey_core::db::Chat, Vec<hey_core::db::Message>), i32> {
        match id
            .parse::<i64>()
            .ok()
            .and_then(|id| db.get_chat(id).ok().flatten())
        {
            Some(x) => Ok(x),
            None => {
                eprintln!("There is no chat {id}. hey chats list shows them.");
                Err(NOT_FOUND)
            }
        }
    };
    match w.as_slice() {
        ["list"] => {
            let list = match db.list_chats(None) {
                Ok(l) => l,
                Err(e) => {
                    eprintln!("{e}");
                    return ERROR;
                }
            };
            if list.is_empty() {
                println!("No chats yet.");
            }
            for c in list {
                println!(
                    "{:>5}  {}  {:<3}  {}",
                    c.id,
                    day(c.updated_at),
                    c.source,
                    c.title
                );
            }
            OK
        }
        ["show", id] => match get(id) {
            Ok((c, msgs)) => {
                print!("{}", super::run::to_markdown(&c, &msgs));
                OK
            }
            Err(code) => code,
        },
        ["export", id, rest @ ..] => match get(id) {
            Ok((c, msgs)) if rest == ["--md"] => {
                print!("{}", super::run::to_markdown(&c, &msgs));
                OK
            }
            Ok((c, msgs)) => {
                println!(
                    "{}",
                    serde_json::to_string_pretty(
                        &serde_json::json!({"hey_export": 1, "chat": c, "messages": msgs})
                    )
                    .unwrap()
                );
                OK
            }
            Err(code) => code,
        },
        ["delete", id] => match get(id) {
            Ok((c, _)) => {
                print!("Delete \"{}\" for good? [y/N] ", c.title);
                let _ = std::io::Write::flush(&mut std::io::stdout());
                let mut a = String::new();
                let _ = std::io::stdin().read_line(&mut a);
                if !matches!(a.trim().to_lowercase().as_str(), "y" | "yes") {
                    println!("It stays.");
                    return OK;
                }
                if let Err(e) = db.delete_chat(c.id) {
                    eprintln!("{e}");
                    return ERROR;
                }
                println!("Deleted.");
                OK
            }
            Err(code) => code,
        },
        _ => {
            eprintln!(
                "Use: hey chats list | hey chats show <id> | hey chats export <id> [--md] | hey chats delete <id>"
            );
            USAGE
        }
    }
}

/// Milliseconds since 1970 -> "2026-12-22" (UTC).
fn day(ms: i64) -> String {
    let days = ms.div_euclid(86_400_000);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    format!("{:04}-{m:02}-{d:02}", yoe + era * 400 + i64::from(m <= 2))
}

/// `hey image [-o file.png] [--size WxH] [--steps n] [--seed n] [-n count] <prompt>` (PLAN 15.2).
/// Options and the prompt are split by `image_args`; the picture is saved in the current folder.
pub async fn image(s: &Settings, words: &[String]) -> i32 {
    let (body, out) = match image_args(words) {
        Ok(x) => x,
        Err(m) => {
            eprintln!("{m}");
            return USAGE;
        }
    };
    let c = match client::ensure(s, true).await {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{e}");
            return NO_ENGINE;
        }
    };
    let r: Value = match c.post("/hey/images").json(&body).send().await {
        Ok(r) => r.json().await.unwrap_or(Value::Null),
        Err(e) => {
            eprintln!("The engine did not answer: {e}");
            return ERROR;
        }
    };
    let Some(id) = r["id"].as_str().map(String::from) else {
        eprintln!(
            "{}",
            r["error"]["message"]
                .as_str()
                .unwrap_or("The picture did not start.")
        );
        return if r["error"]["code"] == "image_model_not_installed" {
            NOT_FOUND
        } else {
            ERROR
        };
    };
    loop {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {
                let _ = c.post(&format!("/hey/images/{id}/cancel")).send().await;
                eprintln!("\nCancelled.");
                return CTRL_C;
            }
            _ = tokio::time::sleep(std::time::Duration::from_millis(400)) => {}
        }
        let j: Value = match c.get(&format!("/hey/images/{id}")).send().await {
            Ok(r) => r.json().await.unwrap_or(Value::Null),
            Err(e) => {
                eprintln!("\nThe engine stopped answering: {e}");
                return ERROR;
            }
        };
        match j["status"].as_str().unwrap_or("") {
            "completed" => {
                eprint!("\r{:60}\r", "");
                let files: Vec<&str> = j["files"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .collect();
                for (i, f) in files.iter().enumerate() {
                    let src = std::path::Path::new(f);
                    let name = match &out {
                        Some(o) if files.len() == 1 => o.clone(),
                        Some(o) => {
                            o.trim_end_matches(".png").to_string() + &format!("-{}.png", i + 1)
                        }
                        None => src
                            .file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .into_owned(),
                    };
                    if let Err(e) = std::fs::copy(src, &name) {
                        eprintln!("Cannot write {name}: {e}");
                        return ERROR;
                    }
                    println!(
                        "{}",
                        std::fs::canonicalize(&name).map_or(name.clone(), |p| p
                            .display()
                            .to_string()
                            .trim_start_matches(r"\\?\")
                            .to_string())
                    );
                }
                eprintln!("{} s, seed {}", j["seconds"], j["ask"]["seed"]);
                return OK;
            }
            "failed" | "cancelled" => {
                eprintln!(
                    "\nThe picture failed: {}",
                    j["error"].as_str().unwrap_or("unknown error")
                );
                return ERROR;
            }
            _ => {
                let p = &j["progress"];
                let stage =
                    crate::engine::images::stage_words(p["stage"].as_str().unwrap_or("queued"));
                let steps = match (
                    p["completed"].as_u64(),
                    p["total"].as_u64(),
                    p["unit"].as_str(),
                ) {
                    (Some(d), Some(t), Some("steps")) => format!(" step {d} of {t}"),
                    _ => String::new(),
                };
                let secs = p["elapsed_ms"].as_u64().unwrap_or(0) / 1000;
                eprint!("\rMaking the picture: {stage}{steps} ({secs} s)   ");
            }
        }
    }
}

/// Splits `hey image` words into the request body and the `-o` file. Options come first (PLAN 4.1).
pub fn image_args(words: &[String]) -> Result<(Value, Option<String>), String> {
    let mut body = serde_json::json!({});
    let mut out = None;
    let mut i = 0;
    let usage =
        "Use: hey image [-o file.png] [--size 512x512] [--steps n] [--seed n] [-n count] <prompt>";
    while i < words.len() {
        let w = words[i].as_str();
        let val = || {
            words
                .get(i + 1)
                .cloned()
                .ok_or_else(|| format!("{w} needs a value. {usage}"))
        };
        let int = |v: String| {
            v.parse::<u64>()
                .map_err(|_| format!("{w} needs a whole number, got '{v}'."))
        };
        match w {
            "-o" | "--out" => out = Some(val()?),
            "--size" => {
                hey_core::settings::parse_size(&val()?)?;
                body["size"] = val()?.into();
            }
            "--steps" => body["steps"] = int(val()?)?.into(),
            "--seed" => body["seed"] = int(val()?)?.into(),
            "-n" => body["n"] = int(val()?)?.into(),
            "--" => {
                i += 1;
                break;
            }
            _ => break,
        }
        i += 2;
    }
    let prompt = words[i.min(words.len())..].join(" ");
    if prompt.trim().is_empty() {
        return Err(format!("What should the picture show? {usage}"));
    }
    if let Some(o) = &out
        && !o.to_ascii_lowercase().ends_with(".png")
    {
        return Err(format!("-o must end in .png, got '{o}'."));
    }
    body["prompt"] = prompt.into();
    Ok((body, out))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(s: &str) -> Vec<String> {
        s.split(' ').map(String::from).collect()
    }

    #[test]
    fn image_options_come_before_the_prompt() {
        let (b, o) = image_args(&w(
            "-o fox.png --size 768x512 --steps 2 --seed 7 -n 2 a red fox -o x",
        ))
        .unwrap();
        assert_eq!(
            b,
            serde_json::json!({"prompt": "a red fox -o x", "size": "768x512", "steps": 2, "seed": 7, "n": 2})
        );
        assert_eq!(o.as_deref(), Some("fox.png"));
        assert_eq!(
            image_args(&w("-- --size is big")).unwrap().0["prompt"],
            "--size is big"
        );
        assert!(
            image_args(&w("--size 500x500 cat"))
                .unwrap_err()
                .contains("multiple of 64")
        );
        assert!(image_args(&w("-o fox.jpg cat")).is_err());
        assert!(image_args(&w("--steps")).is_err());
        assert!(
            image_args(&w("-n 2"))
                .unwrap_err()
                .contains("What should the picture show")
        );
    }
}
