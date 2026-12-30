//! Public OpenAI-compatible API (PLAN 5). Checks requests, then passes them to llama-server.
use super::validate::{self, ApiError};
use super::{Engine, downloads, images, unix_now};
use axum::body::{Body, Bytes};
use axum::extract::{DefaultBodyLimit, Request, State};
use axum::http::{HeaderMap, HeaderValue, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures_util::StreamExt;
use hey_core::gguf::Thinking;
use hey_core::models::{self, Model};
use hey_core::settings::Settings;
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

type E = State<Arc<Engine>>;

pub fn router(e: Arc<Engine>) -> Router {
    Router::new()
        .route(
            "/health",
            get(|| async { Json(json!({"status": "ok", "app": hey_core::paths::health_name()})) }),
        )
        .route("/hey/status", get(status))
        .route("/hey/lease", post(lease))
        .route("/hey/unload", post(unload))
        .route("/hey/shutdown", post(shutdown))
        .route("/hey/read-texts", get(read_texts))
        .route("/hey/read-texts/delete", post(read_texts_delete))
        .route("/hey/downloads", get(downloads_list).post(downloads_start))
        .route("/hey/downloads/action", post(downloads_action))
        .route("/hey/hf/files", get(hf_files))
        .route("/hey/hf/search", get(hf_search))
        .route("/hey/downloads/peek", post(downloads_peek))
        .route("/hey/models/update", post(model_update))
        .route("/hey/models/delete", post(model_delete))
        .route("/hey/settings/reload", post(settings_reload))
        .route("/hey/engine", get(super::update::info))
        .route("/hey/engine/check", post(super::update::check))
        .route("/hey/engine/update", post(super::update::start))
        .route("/hey/engine/pick", post(super::update::pick))
        .route(
            "/hey/engine/compare",
            get(super::compare::info).post(super::compare::start),
        )
        .route("/hey/engine/compare/stop", post(super::compare::stop))
        .route("/v1/models", get(list_models))
        .route("/v1/images/generations", post(images::generations))
        .route("/hey/images", post(images::create))
        .route("/hey/images/{id}", get(images::job))
        .route("/hey/images/{id}/cancel", post(images::cancel))
        .route("/hey/images/file/{name}", get(images::file))
        .route(
            "/v1/chat/completions",
            post(|s: E, h: HeaderMap, b: Bytes| proxy(s, h, b, "/v1/chat/completions", true)),
        )
        .route(
            "/v1/completions",
            post(|s: E, h: HeaderMap, b: Bytes| proxy(s, h, b, "/v1/completions", false)),
        )
        .route(
            "/v1/messages",
            post(|s: E, h: HeaderMap, b: Bytes| proxy(s, h, b, "/v1/messages", true)),
        )
        .route("/v1/embeddings", post(embeddings))
        .fallback(not_found)
        .layer(DefaultBodyLimit::max(64 * 1024 * 1024)) // images arrive as base64
        .layer(middleware::from_fn_with_state(e.clone(), auth))
        .with_state(e)
}

fn same(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0u8, |acc, (x, y)| acc | (x ^ y))
            == 0
}

/// Dev only: the desktop window in `tauri dev` loads from the Vite server.
const DEV_ORIGIN: &str = "http://localhost:5173";

async fn auth(State(e): E, req: Request, next: Next) -> Response {
    // Browsers send Origin. Refuse web pages that are not allowed, so a site cannot drive the
    // local API (PLAN 5.3: CORS off by default). Non-browser clients send no Origin.
    let mut cors_origin = None;
    if let Some(origin) = req
        .headers()
        .get("origin")
        .and_then(|v| v.to_str().ok())
        .map(String::from)
    {
        let allowed = e
            .settings
            .read()
            .unwrap()
            .allowed_origins
            .iter()
            .any(|o| *o == origin)
            || (hey_core::paths::is_dev() && origin == DEV_ORIGIN);
        if !allowed {
            if req.uri().path() == "/health" {
                return next.run(req).await;
            }
            return ApiError::new(403, "origin_not_allowed", format!("Requests from web page '{origin}' are not allowed. Add it to allowed_origins in settings.json."))
                .into_response();
        }
        // CORS preflight: browsers send it before a JSON POST, without the API key.
        if req.method() == axum::http::Method::OPTIONS {
            let mut r = axum::http::StatusCode::NO_CONTENT.into_response();
            let h = r.headers_mut();
            h.insert(
                "access-control-allow-methods",
                HeaderValue::from_static("GET, POST, OPTIONS"),
            );
            h.insert(
                "access-control-allow-headers",
                HeaderValue::from_static("authorization, content-type, x-api-key, x-hey-client"),
            );
            h.insert("access-control-max-age", HeaderValue::from_static("600"));
            return cors(r, &origin);
        }
        cors_origin = Some(origin);
    }
    let r = check_key(&e, req, next).await;
    match &cors_origin {
        Some(o) => cors(r, o),
        None => r,
    }
}

/// Echo only an allowed origin, never `*`.
fn cors(mut r: Response, origin: &str) -> Response {
    if let Ok(v) = HeaderValue::from_str(origin) {
        r.headers_mut().insert("access-control-allow-origin", v);
        r.headers_mut().insert(
            "access-control-expose-headers",
            HeaderValue::from_static("x-hey-warning"),
        );
        r.headers_mut()
            .insert(header::VARY, HeaderValue::from_static("origin"));
    }
    r
}

async fn check_key(e: &Engine, req: Request, next: Next) -> Response {
    let key = e
        .settings
        .read()
        .unwrap()
        .api_key
        .clone()
        .filter(|k| !k.is_empty());
    // LAN access (PLAN 5.3): a request from another PC always needs the key, even when none is set.
    let remote = req
        .extensions()
        .get::<axum::extract::ConnectInfo<std::net::SocketAddr>>()
        .is_some_and(|c| !c.0.ip().is_loopback());
    if remote && key.is_none() {
        return ApiError::new(
            401,
            "invalid_api_key",
            "Requests from other PCs need an API key. Set one in Settings > API.",
        )
        .into_response();
    }
    if let Some(k) = key
        && req.uri().path() != "/health"
    {
        let h = req.headers();
        let get = |n: &str| h.get(n).and_then(|v| v.to_str().ok()).map(String::from);
        let bearer = get("authorization").and_then(|v| v.strip_prefix("Bearer ").map(String::from));
        let ok = bearer
            .or_else(|| get("x-api-key"))
            .is_some_and(|given| same(&given, &k));
        if !ok {
            return ApiError::new(
                401,
                "invalid_api_key",
                "Wrong or missing API key. Send it as: Authorization: Bearer <key>",
            )
            .into_response();
        }
    }
    next.run(req).await
}

async fn not_found(req: Request) -> Response {
    ApiError::new(
        404,
        "not_found",
        format!(
            "Unknown endpoint {} {}. Try GET /v1/models or POST /v1/chat/completions.",
            req.method(),
            req.uri().path()
        ),
    )
    .into_response()
}

async fn embeddings() -> Response {
    ApiError::new(
        400,
        "unsupported_endpoint",
        "Embeddings are not supported. Hey runs MoE chat models, which do not make embeddings.",
    )
    .into_response()
}

fn thinking_name(t: Thinking) -> &'static str {
    match t {
        Thinking::None => "none",
        Thinking::Toggle => "toggle",
        Thinking::Effort => "effort",
        Thinking::AlwaysOn => "always",
    }
}

pub fn model_json(e: &Engine, m: &Model, s: &Settings, state: &str) -> Value {
    let meta = m.meta.as_ref();
    let runs = e.runs.lock().unwrap().get(&m.id).cloned();
    let created = std::fs::metadata(&m.path)
        .and_then(|md| md.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs());
    json!({
        "id": m.id, "object": "model", "created": created, "owned_by": "hey",
        "display_name": m.display_name(s),
        "moe": m.moe(),
        "loaded": state == "loaded",
        "status": state,
        "context_length": e.ctx_for(m),
        "max_context": meta.and_then(|x| x.context_length),
        "size_bytes": m.size_bytes,
        "quant": meta.and_then(|x| x.quant.clone()),
        "arch": meta.map(|x| x.arch.clone()),
        "params": {
            "total": meta.map(|x| x.total_params),
            "active": meta.map(|x| x.active_params),
            "label": meta.and_then(|x| x.size_label.clone()),
        },
        "capabilities": {
            "thinking": thinking_name(meta.map_or(Thinking::None, |x| x.thinking)),
            "tools": meta.is_some_and(|x| x.tools),
            "vision": m.mmproj.is_some(),
        },
        "load_estimate_s": e.load_estimate(m),
        "error": m.error,
        "from": m.from,
        "file": m.path.strip_prefix(s.models_dir()).unwrap_or(&m.path).to_string_lossy().replace('\\', "/"),
        "last_used": runs.as_ref().map(|r| r.last_used),
        "median_tps": runs.as_ref().and_then(|r| r.median_tps()),
        // Models page (PLAN 7.3): the live RAM estimate uses the same formula as the RAM check.
        "kv_bytes_per_token": meta.map(|x| x.kv_values_per_token * 2),
        "own_ctx": s.models.get(&m.id).and_then(|x| x.ctx),
        "own_params": s.models.get(&m.id).map(|x| x.params.clone()).unwrap_or_default(),
    })
}

async fn list_models(State(e): E) -> Response {
    let st = e.status().await.unwrap_or_default();
    let s = e.settings();
    let mut data: Vec<Value> = e
        .models()
        .iter()
        .map(|m| model_json(&e, m, &s, st.get(&m.id).map_or("unloaded", String::as_str)))
        .collect();
    data.extend(images::model_list(&e).await);
    Json(json!({"object": "list", "data": data})).into_response()
}

async fn status(State(e): E) -> Response {
    let st = e.status().await.unwrap_or_default();
    let pick = |want: &str| {
        st.iter()
            .filter(|(_, v)| *v == want)
            .map(|(k, _)| k.clone())
            .collect::<Vec<_>>()
    };
    let (total, free) = crate::win::ram();
    let (leases, active) = {
        let g = e.gate.state.lock().unwrap();
        (
            g.live_leases(Instant::now()),
            // Reading ahead is not an answer: the tray icon stays green.
            g.active
                .values()
                .sum::<usize>()
                .saturating_sub(e.ahead.running.load(Ordering::SeqCst) as usize),
        )
    };
    let s = e.settings();
    Json(json!({
        "version": env!("CARGO_PKG_VERSION"),
        "pid": std::process::id(),
        "port": e.port,
        // Other than `port` when another app has it.
        "wanted_port": s.api_port,
        "port_user": e.port_user,
        "uptime_s": e.started.elapsed().as_secs(),
        "models_dir": s.models_dir(),
        "llama": {"running": !e.llama_down.load(Ordering::SeqCst), "restarts": e.restarts.load(Ordering::SeqCst)},
        "gpu": e.gpu.lock().unwrap().as_ref().map(|g| g.0.clone()),
        "online": e.online.load(Ordering::SeqCst),
        // The dedicated card of this PC, also when no part uses it; `good` = 4 GB or more.
        "card": e.card.lock().unwrap().as_ref().map(|c| json!({"name": c.0, "good": c.1})),
        "loaded": pick("loaded"),
        "loading": pick("loading"),
        // models_bytes: RAM of the engine's child processes (llama-server, sd-server).
        "ram": {"total_bytes": total, "free_bytes": free, "models_bytes": crate::win::children_ram(std::process::id())},
        "models": e.models().iter().map(|m| json!({"id": m.id, "display_name": m.display_name(&s)})).collect::<Vec<_>>(),
        "leases": leases,
        "active_requests": active,
        "idle_unload_minutes": s.idle_unload_minutes,
        "started_at": unix_now() - e.started.elapsed().as_secs(),
    }))
    .into_response()
}

async fn lease(State(e): E, body: Bytes) -> Response {
    let v: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    let Some(client) = v
        .get("client")
        .and_then(Value::as_str)
        .filter(|c| !c.is_empty())
    else {
        return ApiError::new(
            400,
            "invalid_parameter",
            "client is required, for example {\"client\":\"quick\",\"ttl\":60}.",
        )
        .param("client")
        .into_response();
    };
    let ttl = v
        .get("ttl")
        .and_then(Value::as_u64)
        .unwrap_or(60)
        .clamp(1, 600);
    e.gate
        .state
        .lock()
        .unwrap()
        .lease(client, Duration::from_secs(ttl), Instant::now());
    Json(json!({"ok": true, "client": client, "ttl": ttl})).into_response()
}

async fn unload(State(e): E) -> Response {
    let ids = e.unload_all().await;
    let ended = ids.iter().filter(|id| e.end_raise(id)).count();
    if ended > 0
        && let Err(err) = e.reload_preset().await
    {
        return err.into_response();
    }
    Json(json!({"unloaded": ids})).into_response()
}

/// The size of Hey's temporary files: what models have read, and logs.
async fn read_texts(State(e): E) -> Response {
    let files = e.read_texts().into_iter().chain(crate::logs::files());
    let bytes: u64 = files.map(|(_, n)| n).sum();
    Json(json!({"bytes": bytes})).into_response()
}

/// Deletes what models have read from the disk. A loaded model writes its texts when it unloads, so that comes first.
async fn read_texts_delete(State(e): E) -> Response {
    super::prefix::yield_to(&e).await;
    // While this ticket lives, no request starts a model.
    let Ok(_ticket) = e.gate.try_enter("#read-texts") else {
        let text = "A model is working. Wait for the answer or stop it, then try again.";
        return ApiError::new(409, "busy", text).into_response();
    };
    unload(State(e.clone())).await;
    e.rules.lock().unwrap().clear();
    let mut failed = String::new();
    for (f, _) in e.read_texts() {
        if let Err(err) = std::fs::remove_file(&f) {
            failed = format!("Cannot delete {}: {err}", f.display());
        }
    }
    for (f, _) in crate::logs::files() {
        let _ = std::fs::remove_file(f); // a log in use stays
    }
    if !failed.is_empty() {
        return ApiError::new(500, "delete_failed", failed).into_response();
    }
    read_texts(State(e.clone())).await
}

async fn shutdown(State(e): E) -> Response {
    e.shutdown.notify_one();
    Json(json!({"ok": true})).into_response()
}

async fn downloads_list(State(e): E) -> Response {
    Json(json!({"downloads": e.downloads.list()})).into_response()
}

/// Body: {"repo","file"} or {"url","file"?}, plus "folder"? (PLAN 7.6). Returns the job.
async fn downloads_start(State(e): E, body: Bytes) -> Response {
    let start: downloads::Start = match serde_json::from_slice(&body) {
        Ok(s) => s,
        Err(err) => {
            return ApiError::new(
                400,
                "invalid_request",
                format!("Bad download request: {err}"),
            )
            .into_response();
        }
    };
    let (id, part) = match downloads::resolve(&e.http_out, &start).await {
        Ok(x) => x,
        Err(msg) => return ApiError::new(400, "invalid_request", msg).into_response(),
    };
    match e.downloads.start(&e, id, part) {
        Ok(job) => Json(json!(job)).into_response(),
        Err((409, msg)) => ApiError::new(409, "already_installed", msg).into_response(),
        Err((code, msg)) => ApiError::new(code, "download_error", msg).into_response(),
    }
}

/// `?q=text`: GGUF repos on Hugging Face, most downloaded first.
async fn hf_search(
    State(e): E,
    q: axum::extract::Query<std::collections::HashMap<String, String>>,
) -> Response {
    match downloads::hf_search(
        &e.http_out,
        q.get("q").map(String::as_str).unwrap_or(""),
        &e.engine_dir("llama"),
    )
    .await
    {
        Ok(repos) => Json(json!({"repos": repos})).into_response(),
        Err(msg) => ApiError::new(400, "invalid_request", msg).into_response(),
    }
}

/// Same body as a start. Returns what the user confirms: {id, url, size, moe} (PLAN 7.6). Downloads nothing to disk.
async fn downloads_peek(State(e): E, body: Bytes) -> Response {
    let start: downloads::Start = match serde_json::from_slice(&body) {
        Ok(s) => s,
        Err(err) => {
            return ApiError::new(
                400,
                "invalid_request",
                format!("Bad download request: {err}"),
            )
            .into_response();
        }
    };
    let (id, part) = match downloads::resolve(&e.http_out, &start).await {
        Ok(x) => x,
        Err(msg) => return ApiError::new(400, "invalid_request", msg).into_response(),
    };
    let downloads::Head {
        size,
        moe,
        arch,
        too_new,
    } = downloads::peek(&e.http_out, &part).await;
    // An mmproj file is the image reader of a model, not a model: no MoE status.
    let moe = moe.filter(|_| {
        !id.rsplit('/')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase()
            .starts_with("mmproj")
    });
    let installed = downloads::dest_of(&e.settings(), &id).exists();
    let moe = moe.filter(|_| !downloads::side_model(&id));
    // Not for an image reader or a helper: other programs load them.
    let known = match arch
        .as_deref()
        .filter(|a| *a != "clip" && !downloads::side_model(&id))
    {
        Some(a) => downloads::engine_texts(&e.engine_dir("llama")).map(|t| downloads::knows(&t, a)),
        None => None,
    };
    let unsure = too_new && known == Some(true);
    let known = known.filter(|_| !unsure);
    Json(json!({"id": id, "url": part.url, "size": size, "moe": moe, "installed": installed, "arch": arch, "known": known, "unsure": unsure}))
        .into_response()
}

/// Body: {"id","action": pause|resume|cancel, "keep_part"?}.
async fn downloads_action(State(e): E, body: Bytes) -> Response {
    let v: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    let (Some(id), Some(action)) = (v["id"].as_str(), v["action"].as_str()) else {
        return ApiError::new(
            400,
            "invalid_request",
            "Send {\"id\": ..., \"action\": \"pause|resume|cancel\"}.",
        )
        .into_response();
    };
    match e.downloads.control(&e, id, action, v["keep_part"] == true) {
        Ok(job) => Json(json!(job)).into_response(),
        Err(msg) => ApiError::new(400, "invalid_request", msg).into_response(),
    }
}

/// `?repo=owner/name`: the .gguf files of a Hugging Face repo with size and SHA-256.
async fn hf_files(
    State(e): E,
    q: axum::extract::Query<std::collections::HashMap<String, String>>,
) -> Response {
    let repo = q.get("repo").map(String::as_str).unwrap_or("");
    match downloads::hf_files(&e.http_out, repo).await {
        Ok((sha, mut files, info)) => {
            // The Models page browses chat models: .gguf only.
            files.retain(|f| f.file.to_ascii_lowercase().ends_with(".gguf"));
            Json(json!({"repo": repo, "commit": sha, "files": files, "info": info})).into_response()
        }
        Err(msg) => ApiError::new(400, "invalid_request", msg).into_response(),
    }
}

fn find_model(e: &Engine, id: &str) -> Result<Model, ApiError> {
    e.models().into_iter().find(|m| m.id == id).ok_or_else(|| {
        ApiError::new(
            404,
            "model_not_found",
            format!("Model '{id}' is not installed."),
        )
        .param("id")
    })
}

/// Body: {"id", "display_name"?: text or null (null = Hey's own name again), "default_for"?: "cli" | "api",
/// "ctx"?: number or null, "params"?: {name: number} or null}. A ctx change reloads the model.
/// Changes only Hey's settings, never the file (PLAN 7.4).
async fn model_update(State(e): E, body: Bytes) -> Response {
    let v: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    let id = v["id"].as_str().unwrap_or("");
    if let Err(err) = find_model(&e, id) {
        return err.into_response();
    }
    // Read the file again, so a change made with `hey config set` is not lost.
    let mut s = match Settings::load() {
        Ok(s) => s,
        Err(msg) => return ApiError::new(500, "settings_error", msg).into_response(),
    };
    if let Some(name) = v.get("display_name") {
        let name = name
            .as_str()
            .map(str::trim)
            .filter(|n| !n.is_empty() && *n != id);
        if name.is_some_and(|n| n.chars().count() > 80) {
            return ApiError::new(
                400,
                "invalid_parameter",
                "A name can have 80 characters at most.",
            )
            .param("display_name")
            .into_response();
        }
        let ms = s.models.entry(id.to_string()).or_default();
        ms.display_name = name.map(String::from);
    }
    let old_ctx = s.models.get(id).and_then(|m| m.ctx);
    if let Some(c) = v.get("ctx") {
        if !c.is_null() && c.as_u64().is_none() {
            return ApiError::new(
                400,
                "invalid_parameter",
                "ctx must be a whole number or null.",
            )
            .param("ctx")
            .into_response();
        }
        let m = find_model(&e, id).unwrap();
        let ctx = c
            .as_u64()
            .map(|n| m.cap_ctx(n.clamp(512, u32::MAX as u64) as u32));
        s.models.entry(id.to_string()).or_default().ctx = ctx;
    }
    if let Some(p) = v.get("params") {
        let mut out = std::collections::BTreeMap::new();
        for (k, x) in p.as_object().into_iter().flatten() {
            match hey_core::settings::check_param(k, &x.to_string()) {
                Ok(Some(n)) => {
                    out.insert(k.clone(), n);
                }
                Ok(None) => {}
                Err(msg) => {
                    return ApiError::new(400, "invalid_parameter", msg)
                        .param("params")
                        .into_response();
                }
            }
        }
        s.models.entry(id.to_string()).or_default().params = out;
    }
    if s.models.get(id).is_some_and(|m| *m == Default::default()) {
        s.models.remove(id);
    }
    let ctx_changed = s.models.get(id).and_then(|m| m.ctx) != old_ctx;
    match v["default_for"].as_str() {
        Some("cli") => s.cli_default_model = Some(id.to_string()),
        Some("api") => s.api_default_model = Some(id.to_string()),
        None => {}
        Some(other) => {
            return ApiError::new(
                400,
                "invalid_parameter",
                format!("default_for must be cli or api, not '{other}'."),
            )
            .param("default_for")
            .into_response();
        }
    }
    if let Err(msg) = s.save() {
        return ApiError::new(500, "settings_error", msg).into_response();
    }
    // Only these fields go live: a models_dir changed on disk needs an engine restart (the model list has the old paths).
    {
        let mut live = e.settings.write().unwrap();
        live.models = s.models;
        live.cli_default_model = s.cli_default_model;
        live.api_default_model = s.api_default_model;
    }
    // A new context goes into the preset; llama-server unloads the model if it runs with the old one.
    if ctx_changed {
        e.end_raise(id); // the user's new number counts now
        if let Err(err) = e.reload_preset().await {
            return err.into_response();
        }
    }
    Json(json!({"ok": true, "reloaded": ctx_changed})).into_response()
}

/// Reads settings.json again (after the desktop settings pages or `hey config set` saved it).
/// Keys read only at start keep their running value; the answer says if a restart is needed.
async fn settings_reload(State(e): E) -> Response {
    let new = match Settings::load() {
        Ok(s) => s,
        Err(msg) => return ApiError::new(500, "settings_error", msg).into_response(),
    };
    let (restart, ctx_changed) = {
        let mut live = e.settings.write().unwrap();
        let old_ctx = live.default_ctx;
        let restart;
        (*live, restart) = reload_merge(&live, new);
        (restart, live.default_ctx != old_ctx)
    };
    if ctx_changed {
        for m in e.models() {
            e.end_raise(&m.id);
        }
        if let Err(err) = e.reload_preset().await {
            return err.into_response();
        }
    }
    Json(json!({"ok": true, "restart": restart})).into_response()
}

/// RAM the other loaded models free when a new one loads. With `models_max` 2, one other model
/// stays loaded: only the smallest others count (llama-server drops the least recently used one,
/// and the smallest is the safe guess for the RAM check).
pub fn freed_by_swap(mut others: Vec<u64>, models_max: u32) -> u64 {
    others.sort();
    let keep = (models_max.max(1) as usize - 1).min(others.len());
    others.iter().take(others.len() - keep).sum()
}

/// The new settings with the start-only keys kept at their running value, and the names of those that differ.
pub fn reload_merge(live: &Settings, new: Settings) -> (Settings, Vec<&'static str>) {
    let (old, mut next) = (
        serde_json::to_value(live).unwrap(),
        serde_json::to_value(&new).unwrap(),
    );
    let restart: Vec<&str> = hey_core::settings::RESTART_KEYS
        .iter()
        .copied()
        .filter(|k| old[*k] != next[*k])
        .collect();
    for k in hey_core::settings::RESTART_KEYS {
        next[*k] = old[*k].clone();
    }
    (serde_json::from_value(next).unwrap(), restart)
}

/// Body: {"id", "permanent"?}. Unloads the model, then moves its file (or its folder) to the Recycle Bin.
/// A model bigger than the drive's Recycle Bin gets 409 `too_big_for_recycle_bin`, unless "permanent": true.
async fn model_delete(State(e): E, body: Bytes) -> Response {
    let v: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    let m = match find_model(&e, v["id"].as_str().unwrap_or("")) {
        Ok(m) => m,
        Err(err) => return err.into_response(),
    };
    let root = e.settings().models_dir();
    // Only a file right in the models folder, or a model folder right below it. Anything else
    // (for example after the models folder changed) is refused, so Delete never takes a wrong folder.
    let target = match m.path.parent() {
        Some(dir) if dir == root => m.path.clone(),
        Some(dir) if dir.parent() == Some(root.as_path()) => dir.to_path_buf(),
        _ => {
            return ApiError::new(
                409,
                "delete_refused",
                format!(
                    "{} is not in the models folder {}. Delete it in Explorer.",
                    m.path.display(),
                    root.display()
                ),
            )
            .into_response();
        }
    };
    let permanent = v["permanent"] == true;
    if !permanent && crate::win::recycle_capacity(&target).is_some_and(|cap| m.size_bytes > cap) {
        let cap = crate::win::recycle_capacity(&target).unwrap_or(0);
        return ApiError::new(
            409,
            "too_big_for_recycle_bin",
            format!("{} is {:.1} GB. The Recycle Bin of this drive keeps at most {:.1} GB, so Windows would delete it for good.", m.id, m.size_bytes as f64 / 1e9, cap as f64 / 1e9),
        )
        .into_response();
    }
    // Windows cannot delete a file that llama-server has open.
    if let Err(err) = e.unload_and_wait(&m.id).await {
        return err.into_response();
    }
    let r = tokio::task::spawn_blocking(move || {
        if !permanent {
            crate::win::recycle(&target)
        } else if target.is_dir() {
            std::fs::remove_dir_all(&target)
                .map_err(|err| format!("Cannot delete {}: {err}", target.display()))
        } else {
            std::fs::remove_file(&target)
                .map_err(|err| format!("Cannot delete {}: {err}", target.display()))
        }
    })
    .await
    .unwrap_or_else(|err| Err(err.to_string()));
    if let Err(msg) = r {
        return ApiError::new(500, "delete_failed", msg).into_response();
    }
    super::log(&format!(
        "Deleted model {} ({})",
        m.id,
        if permanent {
            "for good"
        } else {
            "to the Recycle Bin"
        }
    ));
    let rel = m
        .path
        .strip_prefix(&root)
        .unwrap_or(&m.path)
        .to_string_lossy()
        .replace('\\', "/");
    e.downloads.forget_done(&rel);
    e.rescan().await;
    Json(json!({"ok": true, "deleted": m.id})).into_response()
}

async fn pick_model(e: &Engine, s: &Settings, name: Option<&str>) -> Result<Model, ApiError> {
    let models = e.models();
    let installed = || {
        models
            .iter()
            .map(|m| m.id.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    };
    if let Some(n) = name {
        return models::resolve(&models, s, n).cloned().ok_or_else(|| {
            ApiError::new(
                404,
                "model_not_found",
                format!("Model '{n}' is not installed. Installed: {}.", installed()),
            )
            .param("model")
        });
    }
    if let Some(m) = s
        .api_default_model
        .as_deref()
        .and_then(|d| models::resolve(&models, s, d))
    {
        return Ok(m.clone());
    }
    let loaded = e.loaded().await;
    if let Some(m) = models
        .iter()
        .find(|m| loaded.contains(&m.id))
        .or(models.first())
    {
        return Ok(m.clone());
    }
    Err(ApiError::new(
        404,
        "model_not_found",
        format!(
            "No models installed. Put .gguf files in {}.",
            s.models_dir().display()
        ),
    ))
}

fn warning_header(warnings: &[String]) -> Option<HeaderValue> {
    if warnings.is_empty() {
        return None;
    }
    let text: String = warnings
        .join(" | ")
        .chars()
        .map(|c| {
            if c.is_ascii_graphic() || c == ' ' {
                c
            } else {
                '-'
            }
        })
        .collect();
    HeaderValue::from_str(&text).ok()
}

/// Sends the checked body to llama-server. Error replies become PLAN 5.4 errors.
async fn send_upstream(
    e: &Engine,
    path: &str,
    v: &Value,
    ctx: u32,
) -> Result<reqwest::Response, ApiError> {
    let r = e
        .http
        .post(e.url(path))
        .bearer_auth(&e.key)
        .json(v)
        .send()
        .await
        .map_err(|_| e.engine_err("The engine (llama-server) is not reachable"))?;
    let status = r.status().as_u16();
    if status >= 400 {
        let b = r.bytes().await.unwrap_or_default();
        return Err(validate::map_upstream_error(status, &b, ctx));
    }
    Ok(r)
}

/// Gets the model ready: reload with a bigger context if asked, else load if needed.
async fn prepare(
    e: &Arc<Engine>,
    m: &Model,
    reload_ctx: Option<u32>,
    raised: bool,
    timeout: Duration,
    on_tick: impl FnMut(u64),
) -> Result<(), ApiError> {
    if let Some(c) = reload_ctx {
        set_ctx(e, m, c, raised, None).await?;
    }
    e.load_and_wait(m, timeout, on_tick).await
}

/// `raised`: Hey does it by itself, so it ends when the model unloads. `note`: the next answer tells it.
async fn set_ctx(
    e: &Arc<Engine>,
    m: &Model,
    c: u32,
    raised: bool,
    note: Option<String>,
) -> Result<(), ApiError> {
    let (e, id) = (e.clone(), m.id.clone());
    if e.ctx_for(m) >= c {
        return Ok(()); // another request did it while this one waited
    }
    // Its own task: an app that leaves in the middle must not leave half a change.
    let work = async move {
        if e.loaded().await.contains(&id) {
            e.unload_and_wait(&id).await?;
        }
        let before = e.ctx_override.lock().unwrap().insert(id.clone(), c);
        if raised {
            let mut all = e.raised.lock().unwrap();
            all.entry(id)
                .or_insert(super::Raised { before, note: None })
                .note = note;
        }
        e.reload_preset().await
    };
    tokio::spawn(work)
        .await
        .unwrap_or_else(|err| Err(ApiError::new(500, "engine_error", err.to_string())))
}

/// llama.cpp keeps about 1 GB of the card free, so a model fits when the rest holds all of it.
/// shortcut: `free` is the value from the engine start, upgrade to a fresh read when other apps use the card.
fn fits_card(need: u64, free: u64) -> bool {
    need <= free.saturating_sub(1 << 30)
}

/// Moves a model to the processor or back to the card: unload, new preset. The next step loads it.
async fn set_card(e: &Arc<Engine>, m: &Model, off: bool) -> Result<(), ApiError> {
    let (e, id) = (e.clone(), m.id.clone());
    // Like a context reload: wait for running answers of the same model.
    let ticket = e
        .gate
        .enter(&format!("{id}#reload"), Duration::from_secs(5), |_| {})
        .await;
    // Its own task: an app that leaves in the middle must not leave half a change.
    let work = async move {
        let _ticket = ticket;
        if e.loaded().await.contains(&id) {
            e.unload_and_wait(&id).await?;
        }
        super::log(&format!(
            "Model {id}: {}",
            if off {
                "runs without the graphics card"
            } else {
                "uses the graphics card again"
            }
        ));
        {
            let mut all = e.no_card.lock().unwrap();
            if off {
                all.insert(id)
            } else {
                all.remove(&id)
            };
        }
        e.reload_preset().await
    };
    tokio::spawn(work)
        .await
        .unwrap_or_else(|err| Err(ApiError::new(500, "engine_error", err.to_string())))
}

/// `proxy_inner` once more, now with the exact size of the prompt. Its own function, because it is called
/// from inside `proxy_inner`.
fn again(
    e: Arc<Engine>,
    headers: HeaderMap,
    body: Bytes,
    path: &'static str,
    chat: bool,
    tokens: u64,
) -> futures_util::future::BoxFuture<'static, Result<Response, ApiError>> {
    Box::pin(proxy_inner(e, headers, body, path, chat, Some(tokens)))
}

/// llama-server itself says something every 30 s too.
const PING: Duration = Duration::from_secs(15);

fn sse(text: String) -> Result<Bytes, std::io::Error> {
    Ok(Bytes::from(text))
}

async fn proxy(
    State(e): E,
    headers: HeaderMap,
    body: Bytes,
    path: &'static str,
    chat: bool,
) -> Response {
    let first = proxy_inner(e.clone(), headers.clone(), body.clone(), path, chat, None).await;
    let r = match first {
        Err(ApiError {
            tokens: Some(n), ..
        }) => again(e, headers, body, path, chat, n).await,
        r => r,
    };
    r.unwrap_or_else(IntoResponse::into_response)
}

async fn proxy_inner(
    e: Arc<Engine>,
    headers: HeaderMap,
    body: Bytes,
    path: &'static str,
    chat: bool,
    exact: Option<u64>,
) -> Result<Response, ApiError> {
    if e.llama_down.load(Ordering::SeqCst) {
        return Err(e.engine_err(
            "The engine (llama-server) stopped twice and is not running. Restart Hey",
        ));
    }
    let mut v: Value = serde_json::from_slice(&body).map_err(|err| {
        ApiError::new(
            400,
            "invalid_json",
            format!("The request body is not valid JSON: {err}"),
        )
    })?;
    if !v.is_object() {
        return Err(ApiError::new(
            400,
            "invalid_json",
            "The request body must be a JSON object.",
        ));
    }
    let s = e.settings();
    let name = v
        .get("model")
        .and_then(Value::as_str)
        .filter(|n| !n.trim().is_empty())
        .map(String::from);
    let model = pick_model(&e, &s, name.as_deref()).await?;
    // Image links from the CLI and the desktop become image data (PLAN 25), before the vision check.
    if chat && let Some(m) = v.get_mut("messages") {
        crate::attach::expand(m)
            .map_err(|err| ApiError::new(400, "attachment_missing", err).param("messages"))?;
        crate::attach::fetch_urls(m, s.allow_image_urls, &crate::cli::web::Web::default())
            .await
            .map_err(|err| ApiError::new(400, "image_url_refused", err).param("messages"))?;
    }
    let mut warnings = validate::check(&v, &model, s.strict_mode, chat)?;
    let tps = (e.runs.lock().unwrap().get(&model.id)).and_then(|r| r.median_tps());
    warnings.extend(validate::slow_note(&model, tps));
    let want_ctx = v
        .as_object_mut()
        .unwrap()
        .remove("hey_ctx")
        .and_then(|c| c.as_u64());
    // The desktop "Load anyway" button (PLAN 6.5) skips the RAM check for one request.
    let load_anyway =
        v.as_object_mut().unwrap().remove("hey_load_anyway") == Some(Value::Bool(true));
    let own_chat = chat && headers.contains_key("x-hey-client");
    let ahead = v.as_object_mut().unwrap().remove("hey_read_ahead") == Some(Value::Bool(true));
    let read_all = v.as_object_mut().unwrap().remove("hey_read_all") == Some(Value::Bool(true));
    // The card choice of a chat (PLAN 90): "on" = Run anyway, "off" = Run without GPU, "ask" = no choice yet.
    // No field (other apps, the CLI without --no-gpu): no question. Such a request leaves a loaded model
    // where it is, and a model that is not loaded goes back to the card.
    let gpu_choice = v.as_object_mut().unwrap().remove("hey_gpu");
    let gpu_choice = gpu_choice.as_ref().and_then(Value::as_str);
    let card = e.gpu.lock().unwrap().as_ref().map(|g| g.1);
    if let Some(free) = card {
        let off = e.no_card.lock().unwrap().contains(&model.id);
        let need = model.card_needed(e.ctx_for(&model));
        let fits = fits_card(need, free);
        let want_off = match gpu_choice {
            Some("off") => true,
            Some("on") => false,
            Some(_) => !fits && off, // "ask": a model that fits needs no choice
            None => off && e.loaded().await.contains(&model.id),
        };
        if gpu_choice == Some("ask") && !fits {
            if ahead {
                return Ok(Json(json!({"ok": true})).into_response()); // nothing loads before the user chose
            }
            let gb = |b: u64| format!("{:.1}", b as f64 / 1e9);
            return Err(ApiError::new(
                409,
                "card_too_small",
                format!(
                    "Model '{}' needs about {} GB on the graphics card, and {} GB are free. Run anyway: a part of it runs on the card. Run without GPU: the processor does all the work.",
                    model.display_name(&s),
                    gb(need),
                    gb(free)
                ),
            )
            .param("model"));
        }
        if want_off != off {
            if ahead {
                return Ok(Json(json!({"ok": true})).into_response()); // a reload is for a real message
            }
            set_card(&e, &model, want_off).await?;
        }
    }
    // A graphics card reads a long file in seconds.
    if own_chat && s.quick_read && !read_all && !e.on_card(&model.id) {
        let budget = super::quick::budget(&model);
        let note = e
            .meaning
            .shorten(&e, &mut v["messages"], budget, ahead)
            .await;
        if ahead && note.is_some() {
            // The parts depend on the whole question, and that is not typed yet.
            let last = v["messages"].as_array_mut().and_then(|m| m.last_mut());
            last.map(|m| m["content"] = "".into());
        }
        warnings.extend(note);
    }
    if !ahead {
        super::prefix::yield_to(&e).await;
    }
    validate::map_thinking(&mut v, &model);
    validate::fix_tool_args(&mut v);
    if own_chat {
        // Other apps decide about thinking themselves.
        validate::short_thinking(&mut v, &model);
        validate::drop_thoughts(&mut v, &model);
    }
    validate::old_thoughts(&mut v, &model);
    validate::keep_empty_think(&mut v, &model);
    // Sampler values the request does not set: the model's, then the global ones (PLAN 7.3).
    let mine = s
        .models
        .get(&model.id)
        .map(|m| m.params.clone())
        .unwrap_or_default();
    for (name, ..) in hey_core::settings::PARAMS {
        if v.get(*name).is_none_or(Value::is_null)
            && let Some(x) = mine.get(*name).or(s.params.get(*name))
        {
            v[*name] = (*x).into();
        }
    }
    v["model"] = model.id.clone().into();
    let stream = v.get("stream") == Some(&Value::Bool(true));

    // After a crash the supervisor starts llama-server again: a Retry in that time waits for it.
    let start = Instant::now();
    let st = loop {
        match e.status().await {
            Err(_)
                if start.elapsed() < Duration::from_secs(15)
                    && e.restart.lock().unwrap().is_some()
                    && !e.llama_down.load(Ordering::SeqCst) =>
            {
                tokio::time::sleep(Duration::from_millis(300)).await
            }
            r => break r?,
        }
    };
    let loaded = st.get(&model.id).is_some_and(|x| x == "loaded");
    let others: Vec<&String> = st
        .iter()
        .filter(|(id, x)| **id != model.id && (*x == "loaded" || *x == "loading"))
        .map(|(id, _)| id)
        .collect();
    let from_desktop = headers.get("x-hey-client").is_some_and(|c| c == "desktop");
    if from_desktop && stream {
        v["return_progress"] = true.into(); // the app shows how long a slow read takes
    }
    if s.lock_model && !from_desktop {
        let busy = e.gate.state.lock().unwrap().other_active(&model.id);
        if let Some(other) = busy.or_else(|| others.first().map(|o| o.to_string())) {
            return Err(ApiError::new(
                409,
                "model_busy",
                format!("Model '{other}' is in use and Lock model is on, so Hey does not switch to '{}'. Ask for '{other}', or turn off Lock model.", model.id),
            )
            .param("model"));
        }
    }

    // A raise ends when the model unloads, also when another model pushed it out.
    let on = loaded || st.get(&model.id).is_some_and(|x| x == "loading");
    // Not while the gate is busy: then another request may just now load it with more.
    let idle = !e.gate.state.lock().unwrap().busy();
    if !on && idle && e.end_raise(&model.id) {
        e.reload_preset().await?;
    }
    let cur_ctx = e.ctx_for(&model);
    let mut reload_ctx = None;
    if let Some(n) = want_ctx {
        let capped = model.cap_ctx(n.min(u32::MAX as u64) as u32);
        if (capped as u64) < n {
            warnings.push(format!(
                "Context {n} is above the model maximum. Using {capped}."
            ));
        }
        if capped > cur_ctx {
            reload_ctx = Some(capped);
            warnings.push(format!(
                "Reloaded '{}' with context {capped} (was {cur_ctx}).",
                model.id
            ));
        }
    }
    // A request that needs more gets it by itself (PLAN 45). Hey's own chats leave out old questions instead when
    // they are longer than 32768 (`fit`); only one very long message goes higher.
    let mut raised = false;
    let asked = reload_ctx;
    if let Some(c) = super::fit::raise(&v, exact, reload_ctx.unwrap_or(cur_ctx)) {
        let c = if own_chat && exact.is_none() {
            c.min(32768)
        } else {
            c
        };
        let c = model.cap_ctx(c);
        if exact.is_some_and(|n| n >= c as u64) {
            return Err(ApiError::new(
                400,
                "context_length_exceeded",
                format!("Prompt is {} tokens. This model can take {c} at most. Shorten the chat or use another model.", exact.unwrap_or(0)),
            )
            .param("messages"));
        }
        if c > reload_ctx.unwrap_or(cur_ctx) {
            reload_ctx = Some(c);
            raised = true;
        }
    }
    let mut ctx = reload_ctx.unwrap_or(cur_ctx);

    while !loaded || reload_ctx.is_some() {
        // RAM check before a load (PLAN 6.5). Models that unload for this one free their RAM.
        // With models_max 2, one other model may stay: then only the smallest other one counts as freed
        // (llama-server drops the least recently used; the smallest is the safe guess).
        let all = e.models();
        let sizes: Vec<u64> = all
            .iter()
            .filter(|m| others.contains(&&m.id))
            .map(|m| m.size_bytes)
            .collect();
        let freed: u64 = freed_by_swap(sizes, s.models_max)
            + all
                .iter()
                .filter(|m| loaded && m.id == model.id)
                .map(|m| m.size_bytes)
                .sum::<u64>();
        // A graphics card takes a part of the model; llama.cpp leaves about 1 GB of it free.
        let card = card.filter(|_| e.on_card(&model.id)).unwrap_or(0);
        let need = model
            .ram_needed(ctx)
            .saturating_sub(card.saturating_sub(1 << 30));
        let (_, mut free) = crate::win::ram();
        // The image model goes first when a chat model needs the RAM (PLAN 15.2).
        if need > free + freed && !e.images.busy() && e.images.running().await {
            e.images.stop().await;
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
            free = crate::win::ram().1;
        }
        if need > free + freed {
            e.meaning.stop().await;
            free = crate::win::ram().1;
        }
        if !s.load_anyway && !load_anyway && need > free + freed {
            // Less room, as long as the request fits. Only a guess: the normal context may do.
            if raised {
                let less = (ctx - 1) / 8192 * 8192;
                let least = exact.unwrap_or(0) + 1024;
                if less > asked.unwrap_or(cur_ctx) && less as u64 > least {
                    (reload_ctx, ctx) = (Some(less), less);
                    continue;
                }
                if exact.is_none() {
                    (raised, reload_ctx, ctx) = (false, asked, asked.unwrap_or(cur_ctx));
                    if loaded && asked.is_none() {
                        break; // nothing to load
                    }
                    continue;
                }
            }
            let gb = |b: u64| format!("{:.1}", b as f64 / 1e9);
            return Err(ApiError::new(
                507,
                "insufficient_memory",
                format!(
                    "Model '{}' needs about {} GB free RAM, {} GB free. Close apps, pick a smaller model or context, or turn on load_anyway.",
                    model.display_name(&s),
                    gb(need),
                    gb(free + freed)
                ),
            ));
        }
        break;
    }
    let mut note = raised.then(|| {
        let text = format!(
            "This chat needs more room, so Hey raised the context of {} to {ctx} tokens for now. Your setting stays {}.",
            model.display_name(&s),
            model.ctx(&s)
        );
        super::log(&text);
        text
    });

    if ahead {
        // A picture in the chat is not text: llama-server reads that chat when the message comes.
        let text_only = v["messages"]
            .as_array()
            .is_some_and(|m| m.iter().all(|x| !x["content"].is_array()));
        if own_chat && text_only {
            let wait = Duration::from_secs(s.load_timeout_secs as u64);
            if raised {
                let Ok(_ticket) = e.gate.try_enter(&format!("{}#reload", model.id)) else {
                    return Ok(Json(json!({"ok": true})).into_response());
                };
                set_ctx(&e, &model, ctx, true, note.take()).await?;
            }
            super::prefix::read_ahead(e, model, v, wait);
        }
        return Ok(Json(json!({"ok": true})).into_response());
    }

    // A raise by the read-ahead is told with the real message.
    let note = note.take().or_else(|| {
        let mut all = e.raised.lock().unwrap();
        all.get_mut(&model.id).and_then(|r| r.note.take())
    });
    warnings.extend(note);

    let with_headers = |mut r: Response, ct: Option<HeaderValue>, warnings: &[String]| {
        if let Some(ct) = ct {
            r.headers_mut().insert(header::CONTENT_TYPE, ct);
        }
        if let Some(w) = warning_header(warnings) {
            r.headers_mut().insert("x-hey-warning", w);
        }
        r
    };

    // An app that wants the tags in the text (`reasoning_format` none) gets them.
    let thinks =
        (model.meta.as_ref()).is_some_and(|m| m.thinking != hey_core::gguf::Thinking::None);
    let clean = chat && thinks && v["reasoning_format"] != "none";

    // Fast path: the model is ready and no other model is generating. A stream for the app goes the other way when
    // the rules and tools are not read yet: only that way can say how long it takes.
    let ready = loaded && reload_ctx.is_none();
    if ready
        && !(from_desktop && stream && super::prefix::cold(&e, &model, &v).await)
        && !(stream && chat && !own_chat && super::prefix::rules_due(&e, &model, &v))
        && let Ok(ticket) = e.gate.try_enter(&model.id)
    {
        if own_chat {
            warnings.extend(super::fit::fit(&e, &model, &mut v, ctx).await);
            super::prefix::ready(&e, &model, &mut v, false, &|_| {}).await;
        } else if chat {
            super::prefix::settle(&e, &model).await;
            super::prefix::rules(&e, &model, &mut v).await;
        }
        let r = send_upstream(&e, path, &v, ctx).await?;
        let ct = r.headers().get(header::CONTENT_TYPE).cloned();
        let body = if stream {
            // The ticket lives until the last byte, so no swap happens in the middle of the answer.
            let (e2, id) = (e.clone(), model.id.clone());
            let mut think = super::think::Stream::default();
            // One more round at the end (None): what the filter still holds.
            let up = r.bytes_stream().map(Some);
            let up = up.chain(futures_util::stream::iter([None]));
            Body::from_stream(up.map(move |c| {
                let _keep = &ticket;
                let Some(c) = c else {
                    return Ok(think.end());
                };
                if let Ok(b) = &c {
                    e2.note_run(&id, b);
                }
                c.map(|b| if clean { think.push(&b) } else { b })
            }))
        } else {
            let b = r
                .bytes()
                .await
                .map_err(|_| e.engine_err("The engine stopped in the middle of the answer"))?;
            drop(ticket);
            e.note_run(&model.id, &b);
            Body::from(if clean { super::think::whole(b) } else { b })
        };
        return Ok(with_headers(Response::new(body), ct, &warnings));
    }

    let timeout = Duration::from_secs(s.load_timeout_secs as u64);
    let est = e.load_estimate(&model);
    // A reload unloads the model, so it must also wait for running answers of the same model:
    // a different gate key makes the gate treat it like another model.
    let gate_key = if reload_ctx.is_some() {
        format!("{}#reload", model.id)
    } else {
        model.id.clone()
    };
    if !stream {
        let ticket = e
            .gate
            .enter(&gate_key, Duration::from_secs(5), |_| {})
            .await;
        prepare(&e, &model, reload_ctx, raised, timeout, |_| {}).await?;
        if own_chat {
            warnings.extend(super::fit::fit(&e, &model, &mut v, ctx).await);
            super::prefix::ready(&e, &model, &mut v, false, &|_| {}).await;
        } else if chat {
            super::prefix::settle(&e, &model).await;
            super::prefix::rules(&e, &model, &mut v).await;
        }
        let r = send_upstream(&e, path, &v, ctx).await?;
        let ct = r.headers().get(header::CONTENT_TYPE).cloned();
        let b = r
            .bytes()
            .await
            .map_err(|_| e.engine_err("The engine stopped in the middle of the answer"))?;
        drop(ticket);
        e.note_run(&model.id, &b);
        let b = if clean { super::think::whole(b) } else { b };
        return Ok(with_headers(Response::new(Body::from(b)), ct, &warnings));
    }

    // Slow stream: answer at once with SSE comments while we wait for the other model and the load (PLAN 5.4, 6.4).
    let (tx, mut rx) = tokio::sync::mpsc::channel::<Result<Bytes, std::io::Error>>(64);
    tokio::spawn(async move {
        let ticket = e
            .gate
            .enter(&gate_key, Duration::from_secs(5), |other| {
                let _ = tx.try_send(sse(format!(": waiting for {other} to finish\n\n")));
            })
            .await;
        if tx.is_closed() {
            return;
        }
        if !ready {
            let _ = tx
                .send(sse(format!(
                    ": loading model {}, about {est} s\n\n",
                    model.id
                )))
                .await;
        }
        let ticked = prepare(&e, &model, reload_ctx, raised, timeout, |waited| {
            let _ = tx.try_send(sse(format!(
                ": loading model {}, {waited} s of about {est} s\n\n",
                model.id
            )));
        });
        let result = match ticked.await {
            Ok(()) => {
                let _ = tx.send(sse(": reading your message\n\n".into())).await;
                if own_chat {
                    // The headers are gone already, so this warning is a comment line.
                    if let Some(w) = super::fit::fit(&e, &model, &mut v, ctx).await {
                        let _ = tx.send(sse(format!(": warning: {w}\n\n"))).await;
                    }
                    // `ready` reads only the start. The chat after it comes next, so it counts too.
                    let mut rest = json!({"messages": v["messages"]});
                    rest["messages"].as_array_mut().map(|m| m.remove(0));
                    let rest = super::fit::guess(&rest);
                    let say = |mut p: Value| {
                        p["total"] = (p["total"].as_u64().unwrap_or(0) + rest).into();
                        if from_desktop {
                            let _ = tx.try_send(sse(format!(": progress {p}\n\n")));
                        }
                    };
                    tokio::select! {
                        _ = super::prefix::ready(&e, &model, &mut v, false, &say) => {}
                        _ = tx.closed() => return, // the client left
                    }
                } else if chat {
                    // Apps give up after some minutes of silence (AgentDesk: 5).
                    let ping = async {
                        loop {
                            tokio::time::sleep(PING).await;
                            let _ = tx.try_send(sse(": reading your message\n\n".into()));
                        }
                    };
                    let read = async {
                        super::prefix::settle(&e, &model).await;
                        super::prefix::rules(&e, &model, &mut v).await;
                    };
                    tokio::select! {
                        _ = read => {}
                        _ = ping => {}
                        _ = tx.closed() => return,
                    }
                }
                send_upstream(&e, path, &v, ctx).await
            }
            Err(err) => Err(err),
        };
        match result {
            Ok(r) => {
                let mut up = r.bytes_stream();
                let mut think = super::think::Stream::default();
                while let Some(c) = up.next().await {
                    if let Ok(b) = &c {
                        e.note_run(&model.id, b);
                    }
                    let c = c.map(|b| if clean { think.push(&b) } else { b });
                    if tx.send(c.map_err(std::io::Error::other)).await.is_err() {
                        break; // the client left; dropping `up` cancels the generation
                    }
                }
                let _ = tx.send(Ok(think.end())).await;
            }
            Err(err) => {
                let mut err = err;
                if let (Some(n), None) = (err.tokens, exact) {
                    drop(ticket);
                    match again(e, headers, body, path, chat, n).await {
                        Ok(r) => {
                            if let Some(w) = r.headers().get("x-hey-warning") {
                                let w = w.to_str().unwrap_or_default();
                                let _ = tx.send(sse(format!(": warning: {w}\n\n"))).await;
                            }
                            let mut up = r.into_body().into_data_stream();
                            while let Some(c) = up.next().await {
                                if tx.send(c.map_err(std::io::Error::other)).await.is_err() {
                                    break;
                                }
                            }
                            return;
                        }
                        Err(e) => err = e,
                    }
                }
                let _ = tx
                    .send(sse(format!("data: {}\n\ndata: [DONE]\n\n", err.body())))
                    .await;
                return;
            }
        }
        drop(ticket);
    });
    let stream = futures_util::stream::poll_fn(move |cx| rx.poll_recv(cx));
    let r = Response::new(Body::from_stream(stream));
    let mut r = with_headers(
        r,
        Some(HeaderValue::from_static("text/event-stream")),
        &warnings,
    );
    r.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    Ok(r)
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_model_fits_when_one_gb_of_the_card_stays_free() {
        let gb = 1u64 << 30;
        assert!(super::fits_card(3 * gb, 4 * gb));
        assert!(!super::fits_card(3 * gb + 1, 4 * gb));
        assert!(!super::fits_card(1, gb / 2)); // a card smaller than the reserve
    }
}
