//! Test harness: a fake llama-server (router API) + the real Hey gateway in front of it.
#![allow(dead_code)]
use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::{Query, State};
use axum::response::Response;
use axum::routing::{get, post};
use hey::engine::{Engine, gateway};
use hey_core::gguf::testutil::model;
use hey_core::settings::Settings;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const KEY: &str = "internal-test-key";

#[derive(Default)]
pub struct Fake {
    pub status: Mutex<HashMap<String, String>>,
    pub events: Mutex<Vec<String>>,
    pub last_body: Mutex<Value>,
    /// Models that never finish loading.
    pub stuck: Mutex<Vec<String>>,
}

impl Fake {
    pub fn ev(&self, s: String) {
        self.events.lock().unwrap().push(s);
    }
    pub fn events(&self) -> Vec<String> {
        self.events.lock().unwrap().clone()
    }
}

pub const CHUNKS: &[&str] = &[
    "data: {\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\",\"content\":\"Hel\"}}],\"object\":\"chat.completion.chunk\"}\n\n",
    "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"lo\"}}],\"object\":\"chat.completion.chunk\"}\n\n",
    "data: {\"choices\":[],\"usage\":{\"completion_tokens\":2,\"prompt_tokens\":5,\"total_tokens\":7},\"timings\":{\"predicted_n\":2,\"predicted_per_second\":12.5}}\n\n",
    "data: [DONE]\n\n",
];

fn auth_ok(h: &axum::http::HeaderMap) -> bool {
    h.get("authorization").and_then(|v| v.to_str().ok()) == Some(&format!("Bearer {KEY}"))
}

async fn fake_models(State(f): State<Arc<Fake>>) -> Response {
    let st = f.status.lock().unwrap().clone();
    let data: Vec<Value> = st
        .iter()
        .map(|(id, s)| json!({"id": id, "status": {"value": s}}))
        .collect();
    Response::new(Body::from(json!({"data": data}).to_string()))
}

async fn fake_load(State(f): State<Arc<Fake>>, b: Bytes) -> Response {
    let v: Value = serde_json::from_slice(&b).unwrap();
    let id = v["model"].as_str().unwrap().to_string();
    f.ev(format!("load {id}"));
    {
        let mut st = f.status.lock().unwrap();
        for s in st.values_mut() {
            *s = "unloaded".into(); // --models-max 1
        }
        st.insert(id.clone(), "loading".into());
    }
    if !f.stuck.lock().unwrap().contains(&id) {
        let f2 = f.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(300)).await;
            f2.status.lock().unwrap().insert(id, "loaded".into());
        });
    }
    Response::new(Body::from(r#"{"success":true}"#))
}

async fn fake_unload(State(f): State<Arc<Fake>>, b: Bytes) -> Response {
    let v: Value = serde_json::from_slice(&b).unwrap();
    let id = v["model"].as_str().unwrap().to_string();
    f.ev(format!("unload {id}"));
    f.status.lock().unwrap().insert(id, "unloaded".into());
    Response::new(Body::from(r#"{"success":true}"#))
}

async fn fake_reload(
    State(f): State<Arc<Fake>>,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    if q.contains_key("reload") {
        f.ev("reload".into());
    }
    Response::new(Body::from("{}"))
}

async fn fake_chat(State(f): State<Arc<Fake>>, h: axum::http::HeaderMap, b: Bytes) -> Response {
    if !auth_ok(&h) {
        return Response::builder()
            .status(401)
            .body(Body::from("{}"))
            .unwrap();
    }
    let v: Value = serde_json::from_slice(&b).unwrap();
    *f.last_body.lock().unwrap() = v.clone();
    let id = v["model"].as_str().unwrap_or("").to_string();
    let text = v.to_string();
    // GROWS fits after the context went up.
    let grown = f.events().iter().any(|x| x == "reload");
    if text.contains("TOOLONG") || text.contains("GROWS") && !grown {
        return Response::builder()
            .status(400)
            .body(Body::from(
                r#"{"error":{"code":400,"message":"request (9120 tokens) exceeds the available context size (8192 tokens)","type":"exceed_context_size_error","n_prompt_tokens":9120,"n_ctx":8192}}"#,
            ))
            .unwrap();
    }
    if f.status.lock().unwrap().get(&id).map(String::as_str) != Some("loaded") {
        f.ev(format!("autoload {id}"));
    }
    let slow = text.contains("SLOW");
    if text.contains("THINKTAG") {
        let c = |t: &str| {
            format!(
                "data: {}\n\n",
                json!({"choices": [{"index": 0, "delta": {"content": t}}]})
            )
        };
        let body = if v["stream"] == true {
            c("<think>") + &c("\n\n</think>") + &c("\n\nHi") + "data: [DONE]\n\n"
        } else {
            json!({"choices": [{"message": {"content": "<think>\n\n</think>\n\nHi"}}]}).to_string()
        };
        return Response::new(Body::from(body));
    }
    if v["stream"] == true {
        let f2 = f.clone();
        f.ev(format!("gen-start {id}"));
        let s = async_stream(f2, id, slow);
        return Response::builder()
            .header("content-type", "text/event-stream")
            .body(Body::from_stream(s))
            .unwrap();
    }
    f.ev(format!("gen {id}"));
    let reply = json!({"model": id, "object": "chat.completion", "choices": [{"index": 0, "message": {"role": "assistant", "content": "Hello"}, "finish_reason": "stop"}],
        "usage": {"completion_tokens": 1}, "timings": {"predicted_per_second": 10.0}});
    Response::builder()
        .header("content-type", "application/json")
        .body(Body::from(reply.to_string()))
        .unwrap()
}

fn async_stream(
    f: Arc<Fake>,
    id: String,
    slow: bool,
) -> impl futures_util::Stream<Item = Result<Bytes, std::io::Error>> {
    futures_util::stream::unfold(0usize, move |i| {
        let (f, id) = (f.clone(), id.clone());
        async move {
            if i >= CHUNKS.len() {
                f.ev(format!("gen-end {id}"));
                return None;
            }
            if slow {
                tokio::time::sleep(Duration::from_millis(150)).await;
            }
            Some((Ok(Bytes::from(CHUNKS[i])), i + 1))
        }
    })
}

/// Like a chat template: the system text, then the user's text.
async fn fake_template(b: Bytes) -> Response {
    let v: Value = serde_json::from_slice(&b).unwrap();
    let m = &v["messages"];
    let text: String = (m.as_array().unwrap().iter())
        .map(|x| {
            // The tools stand after the rules, as in most templates.
            let tools = if x["role"] == "system" && v["tools"].is_array() {
                v["tools"].to_string()
            } else {
                String::new()
            };
            format!(
                "<{}>{}{tools}",
                x["role"].as_str().unwrap(),
                x["content"].as_str().unwrap()
            )
        })
        .collect();
    Response::new(Body::from(json!({"prompt": text}).to_string()))
}

/// One token per 4 characters.
async fn fake_tokenize(b: Bytes) -> Response {
    let v: Value = serde_json::from_slice(&b).unwrap();
    let n = v["content"].as_str().unwrap().len() / 4;
    Response::new(Body::from(json!({"tokens": vec![1; n]}).to_string()))
}

async fn fake_read(State(f): State<Arc<Fake>>, b: Bytes) -> Response {
    let v: Value = serde_json::from_slice(&b).unwrap();
    let p = v["prompt"].as_str().unwrap();
    if !p.contains("<user>") {
        f.ev("read rules".into());
        return Response::new(Body::from("data: {\"stop\":true,\"id_slot\":2}\n\n"));
    }
    if p.matches("<user>").count() == 1 {
        assert!(p.ends_with("<user>"));
        f.ev("read start".into());
        assert_eq!(v["return_progress"], true);
        return Response::new(Body::from(
            "data: {\"prompt_progress\":{\"total\":600,\"cache\":0,\"processed\":256,\"time_ms\":9000}}\n\ndata: {\"stop\":true}\n\n",
        ));
    } else {
        f.ev(format!("read ahead {}", &p[p.len() - 12..]));
        if p.contains("slow") {
            tokio::time::sleep(std::time::Duration::from_secs(20)).await;
        }
    }
    Response::new(Body::from(r#"{"timings":{"prompt_n":600}}"#))
}

/// Slot 0 holds a chat, slot 1 was never used.
async fn fake_slots() -> Response {
    Response::new(Body::from(r#"[{"id":0,"id_task":7},{"id":1}]"#))
}

async fn fake_slot(
    State(f): State<Arc<Fake>>,
    Query(q): Query<HashMap<String, String>>,
    b: Bytes,
) -> Response {
    let v: Value = serde_json::from_slice(&b).unwrap();
    let file = hey::engine::prefix::dir().join(v["filename"].as_str().unwrap());
    f.ev(format!("slot {}", q["action"]));
    let reply = if q["action"] == "save" {
        std::fs::write(file, "state").unwrap();
        json!({"n_saved": 600})
    } else if std::fs::read_to_string(file).unwrap() == "state" {
        json!({"n_restored": 600})
    } else {
        json!({"error": {"code": 400, "message": "Unable to restore slot"}})
    };
    Response::new(Body::from(reply.to_string()))
}

/// "Katze" and "cat" mean the same; no other word means anything, and small talk is something else.
async fn fake_embed(State(f): State<Arc<Fake>>, b: Bytes) -> Response {
    let v: Value = serde_json::from_slice(&b).unwrap();
    let texts = v["input"].as_array().unwrap();
    f.ev(format!("embed {}", texts.len()));
    let one = |(i, t): (usize, &Value)| {
        let t = t.as_str().unwrap();
        let x = if t.contains("Katze") || t.contains("The cat") {
            [1, 0, 0]
        } else if t.contains("Line") {
            [1, 1, 0]
        } else {
            [0, 0, 1]
        };
        json!({"index": i, "embedding": x})
    };
    let data: Vec<Value> = texts.iter().enumerate().map(one).collect();
    Response::new(Body::from(json!({"data": data}).to_string()))
}

async fn fake_simple(b: Bytes) -> Response {
    let v: Value = serde_json::from_slice(&b).unwrap_or(Value::Null);
    Response::new(Body::from(
        json!({"echo_model": v["model"], "ok": true}).to_string(),
    ))
}

/// An 8x8 red PNG, what the fake sd-server "draws".
pub const PNG_B64: &str = "iVBORw0KGgoAAAANSUhEUgAAAAgAAAAICAIAAABLbSncAAAAFElEQVR4nGM8oSHHgA0wYRUdtBIA2IYBHhyFJMoAAAAASUVORK5CYII=";

/// A fake sd-server native job API, shaped like the answers captured in tests/fixtures/sd (TASK-063).
#[derive(Default)]
pub struct FakeSd {
    /// job id -> polls so far; a job completes on the 2nd poll unless `slow`.
    pub jobs: Mutex<HashMap<String, (u32, bool)>>,
    pub bodies: Mutex<Vec<Value>>,
    pub slow: std::sync::atomic::AtomicBool,
    /// The first job fails, like a picture on a faulty graphics card.
    pub fail_first: std::sync::atomic::AtomicBool,
}

fn fixture(name: &str) -> Value {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/sd")
        .join(format!("{name}.json"));
    serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()
}

async fn sd_submit(State(f): State<Arc<FakeSd>>, h: axum::http::HeaderMap, b: Bytes) -> Response {
    if !auth_ok(&h) {
        return Response::builder()
            .status(401)
            .body(Body::from(fixture("no_key").to_string()))
            .unwrap();
    }
    let v: Value = serde_json::from_slice(&b).unwrap();
    let id = format!("job_{}", f.bodies.lock().unwrap().len());
    f.bodies.lock().unwrap().push(v);
    f.jobs.lock().unwrap().insert(id.clone(), (0, false));
    let mut r = fixture("submit_202");
    r["id"] = id.clone().into();
    Response::builder()
        .status(202)
        .body(Body::from(r.to_string()))
        .unwrap()
}

async fn sd_job(
    State(f): State<Arc<FakeSd>>,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Response {
    let mut jobs = f.jobs.lock().unwrap();
    let Some((n, cancelled)) = jobs.get_mut(&id) else {
        return Response::builder().status(404).body(Body::empty()).unwrap();
    };
    *n += 1;
    let slow = f.slow.load(std::sync::atomic::Ordering::SeqCst);
    let mut v = if id == "job_0" && f.fail_first.load(std::sync::atomic::Ordering::SeqCst) {
        json!({"id": id, "status": "failed", "error": {"message": "device lost"}})
    } else if *cancelled {
        fixture("job_cancelled")
    } else if *n >= 2 && !slow {
        let mut c = fixture("job_completed");
        let count = f
            .bodies
            .lock()
            .unwrap()
            .last()
            .and_then(|b| b["batch_count"].as_u64())
            .unwrap_or(1);
        c["result"]["images"] = (0..count)
            .map(|i| json!({"index": i, "b64_json": PNG_B64}))
            .collect();
        c
    } else {
        fixture("job_sampling")
    };
    v["id"] = id.into();
    Response::new(Body::from(v.to_string()))
}

async fn sd_cancel(
    State(f): State<Arc<FakeSd>>,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Response {
    if let Some(j) = f.jobs.lock().unwrap().get_mut(&id) {
        j.1 = true;
    }
    Response::new(Body::from(fixture("cancel_200").to_string()))
}

pub struct Harness {
    pub base: String,
    pub fake: Arc<Fake>,
    pub engine: Arc<Engine>,
    pub http: reqwest::Client,
    pub dir: PathBuf,
    pub sd: Arc<FakeSd>,
}

/// Models: `moe-a` (MoE, thinking toggle), `moe-b` (MoE, no thinking), `dense` (not MoE), `vis` (MoE + mmproj).
pub async fn start(tweak: impl FnOnce(&mut Settings)) -> Harness {
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("hey-gw-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("vis")).unwrap();
    std::fs::write(
        dir.join("moe-a.gguf"),
        model("qwen3moe", 8, "enable_thinking tools"),
    )
    .unwrap();
    std::fs::write(dir.join("moe-b.gguf"), model("granitehybrid", 8, "tools")).unwrap();
    std::fs::write(dir.join("dense.gguf"), model("llama", 0, "")).unwrap();
    std::fs::write(dir.join("vis").join("vis.gguf"), model("qwen3vlmoe", 8, "")).unwrap();
    std::fs::write(dir.join("vis").join("mmproj-F16.gguf"), b"x").unwrap();
    // Image models live in their own folder (PLAN 15.2).
    std::fs::create_dir_all(dir.join("img")).unwrap();
    std::fs::write(dir.join("img").join("sd_turbo-q8.gguf"), b"fake sd model").unwrap();
    // SAFETY: set before any engine reads it; all tests in this binary use the same value.
    unsafe {
        std::env::set_var(
            "HEY_RUNTIME_DIR",
            std::env::temp_dir().join(format!("hey-gw-rt-{}", std::process::id())),
        )
    };
    // Never the real %APPDATA%\Hey: a test that saves settings writes here.
    unsafe {
        std::env::set_var(
            "HEY_DATA_DIR",
            std::env::temp_dir().join(format!("hey-gw-data-{}", std::process::id())),
        )
    };
    let _ = std::fs::create_dir_all(hey::engine::prefix::dir());

    let fake = Arc::new(Fake::default());
    for id in ["moe-a", "moe-b", "dense", "vis"] {
        fake.status
            .lock()
            .unwrap()
            .insert(id.into(), "unloaded".into());
    }
    let up = Router::new()
        .route("/v1/models", get(fake_models))
        .route("/models", get(fake_reload))
        .route("/models/load", post(fake_load))
        .route("/models/unload", post(fake_unload))
        .route("/v1/chat/completions", post(fake_chat))
        .route("/apply-template", post(fake_template))
        .route("/tokenize", post(fake_tokenize))
        .route("/completion", post(fake_read))
        .route("/slots", get(fake_slots))
        .route("/slots/{id}", post(fake_slot))
        .route("/v1/completions", post(fake_simple))
        .route("/v1/embeddings", post(fake_embed))
        .route("/v1/messages", post(fake_simple))
        .with_state(fake.clone());
    let ul = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let upstream = format!("http://{}", ul.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(ul, up).await.unwrap() });

    let sd = Arc::new(FakeSd::default());
    let sd_app = Router::new()
        .route("/sdcpp/v1/img_gen", post(sd_submit))
        .route("/sdcpp/v1/jobs/{id}", get(sd_job))
        .route("/sdcpp/v1/jobs/{id}/cancel", post(sd_cancel))
        .with_state(sd.clone());
    let sl = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let sd_url = format!("http://{}", sl.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(sl, sd_app).await.unwrap() });

    let mut s = Settings {
        models_dir: Some(dir.to_string_lossy().into()),
        image_models_dir: Some(dir.join("img").to_string_lossy().into()),
        images_dir: Some(dir.join("pictures").to_string_lossy().into()),
        // Never the models that LM Studio or Ollama have on the PC that runs the tests.
        other_apps_models: false,
        ..Settings::default()
    };
    tweak(&mut s);
    let gl = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = gl.local_addr().unwrap().port();
    let mut engine = Engine::new(s, upstream, KEY.into(), port);
    // Each test engine its own preset file: tests run at the same time.
    engine.preset_path = dir.join("models-preset.ini");
    engine.images = Arc::new(hey::engine::images::Images::fake(&sd_url, KEY));
    let engine = Arc::new(engine);
    let app = gateway::router(engine.clone());
    tokio::spawn(async move { axum::serve(gl, app).await.unwrap() });
    Harness {
        base: format!("http://127.0.0.1:{port}"),
        fake,
        engine,
        http: reqwest::Client::new(),
        dir,
        sd,
    }
}

impl Harness {
    pub fn set_loaded(&self, id: &str) {
        self.fake
            .status
            .lock()
            .unwrap()
            .insert(id.into(), "loaded".into());
    }
    pub async fn post(&self, path: &str, body: Value) -> (u16, reqwest::header::HeaderMap, Value) {
        let r = self
            .http
            .post(format!("{}{path}", self.base))
            .json(&body)
            .send()
            .await
            .unwrap();
        let (st, h) = (r.status().as_u16(), r.headers().clone());
        let text = r.text().await.unwrap();
        (
            st,
            h,
            serde_json::from_str(&text).unwrap_or(Value::String(text)),
        )
    }
    pub async fn get(&self, path: &str) -> (u16, Value) {
        let r = self
            .http
            .get(format!("{}{path}", self.base))
            .send()
            .await
            .unwrap();
        (r.status().as_u16(), r.json().await.unwrap_or(Value::Null))
    }
    pub async fn stream_text(&self, body: Value) -> (u16, reqwest::header::HeaderMap, String) {
        let r = self
            .http
            .post(format!("{}/v1/chat/completions", self.base))
            .json(&body)
            .send()
            .await
            .unwrap();
        (
            r.status().as_u16(),
            r.headers().clone(),
            r.text().await.unwrap(),
        )
    }
}

pub fn chat(model: &str, extra: Value) -> Value {
    let mut b = json!({"model": model, "messages": [{"role": "user", "content": "hi"}]});
    for (k, v) in extra.as_object().unwrap() {
        b[k] = v.clone();
    }
    b
}

pub fn assert_err(v: &Value, code: &str) {
    assert_eq!(v["error"]["code"], code, "body: {v}");
    assert!(
        v["error"]["message"]
            .as_str()
            .is_some_and(|m| !m.is_empty()),
        "body: {v}"
    );
    assert!(v["error"]["type"].is_string(), "body: {v}");
    assert!(v["error"].get("param").is_some(), "body: {v}");
}
