//! Real end-to-end suite: real `hey serve`, real llama-server, Granite on this PC (TASK-012).
//! Slow, so ignored by default. Run:
//!   cargo test -p hey --test real_granite -- --ignored --nocapture
//! Needs HEY_TEST_MODELS (default D:\LLMTest\models, with granite-4.0-h-tiny) and HEY_TEST_LLAMA (default D:\LLMTest\llama-bin).
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const PORT: u16 = 4799;
const GRANITE: &str = "granite-4.0-h-tiny-Q4_K_M";

fn env_or(k: &str, d: &str) -> String {
    std::env::var(k).unwrap_or(d.into())
}

fn setup(name: &str, settings: Value) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("hey-real-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("data")).unwrap();
    std::fs::write(dir.join("data").join("settings.json"), settings.to_string()).unwrap();
    dir
}

fn hey(dir: &Path) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_hey"));
    c.env("HEY_DATA_DIR", dir.join("data"))
        .env("HEY_RUNTIME_DIR", dir.join("run"))
        .env("HEY_IDLE_SECS", "8")
        .env_remove("HEY_DEV")
        .stdin(Stdio::null());
    c
}

fn run(dir: &Path, args: &[&str]) -> (i32, String, String) {
    let out = hey(dir).args(args).output().unwrap();
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into(),
        String::from_utf8_lossy(&out.stderr).into(),
    )
}

async fn post(path: &str, body: Value) -> (u16, reqwest::header::HeaderMap, Value) {
    let r = reqwest::Client::new()
        .post(format!("http://127.0.0.1:{PORT}{path}"))
        .json(&body)
        .send()
        .await
        .unwrap();
    let (s, h) = (r.status().as_u16(), r.headers().clone());
    (s, h, r.json().await.unwrap_or(Value::Null))
}

async fn get(path: &str) -> Value {
    reqwest::get(format!("http://127.0.0.1:{PORT}{path}"))
        .await
        .unwrap()
        .json()
        .await
        .unwrap()
}

fn step(name: &str) {
    println!("PASS {name}");
}

#[tokio::test]
#[ignore]
async fn granite_suite() {
    let models = env_or("HEY_TEST_MODELS", r"D:\LLMTest\models");
    let llama = env_or("HEY_TEST_LLAMA", r"D:\LLMTest\llama-bin");
    let dir = setup(
        "main",
        json!({"api_port": PORT, "models_dir": models, "llama_dir": llama, "cli_default_model": "granite"}),
    );

    // CLI auto-starts the engine; stdout has only the answer, stderr has the stats line.
    let (code, out, err) = run(&dir, &["-n", "30", "how", "does", "rain", "form"]);
    assert_eq!(code, 0, "stderr: {err}");
    assert!(
        !out.trim().is_empty() && !out.contains("tok/s"),
        "stdout: {out}"
    );
    assert!(err.contains("Starting the Hey engine"), "{err}");
    let stats = err.lines().last().unwrap();
    assert!(
        stats.starts_with(&format!("{GRANITE} · "))
            && stats.contains(" tok/s · ")
            && stats.contains(" tokens · ")
            && stats.ends_with(" s"),
        "{stats}"
    );
    step("CLI auto-start, stdout = answer only, stats line");

    let (st, _, v) = post("/v1/chat/completions", json!({"model": "granite", "max_tokens": 8, "messages": [{"role": "user", "content": "Say hi"}]})).await;
    assert_eq!(st, 200);
    assert_eq!(v["model"], GRANITE);
    assert!(v["timings"]["predicted_per_second"].as_f64().unwrap() > 0.0);
    step("non-stream chat");

    let r = reqwest::Client::new()
        .post(format!("http://127.0.0.1:{PORT}/v1/chat/completions"))
        .json(&json!({"model": GRANITE, "stream": true, "stream_options": {"include_usage": true}, "max_tokens": 8, "messages": [{"role": "user", "content": "Count to 3"}]}))
        .send()
        .await
        .unwrap();
    let text = r.text().await.unwrap();
    let datas: Vec<&str> = text
        .lines()
        .filter_map(|l| l.strip_prefix("data: "))
        .collect();
    assert_eq!(*datas.last().unwrap(), "[DONE]");
    let fin: Value = serde_json::from_str(datas[datas.len() - 2]).unwrap();
    assert!(
        fin["usage"]["completion_tokens"].is_u64()
            && fin["timings"]["predicted_per_second"].is_f64(),
        "{fin}"
    );
    step("stream: final chunk has usage + timings");

    let tools = json!([{"type": "function", "function": {"name": "get_weather", "description": "Weather for a city",
        "parameters": {"type": "object", "properties": {"city": {"type": "string"}}, "required": ["city"]}}}]);
    let (st, _, v) = post(
        "/v1/chat/completions",
        json!({"model": GRANITE, "tools": tools, "tool_choice": "required", "max_tokens": 60,
        "messages": [{"role": "user", "content": "What is the weather in Paris?"}]}),
    )
    .await;
    assert_eq!(st, 200);
    assert_eq!(
        v["choices"][0]["message"]["tool_calls"][0]["function"]["name"], "get_weather",
        "{v}"
    );
    step("tool call pass-through");

    let (st, h, _) = post("/v1/chat/completions", json!({"model": GRANITE, "reasoning_effort": "high", "max_tokens": 4, "messages": [{"role": "user", "content": "hi"}]})).await;
    assert_eq!(st, 200);
    assert!(
        h["x-hey-warning"]
            .to_str()
            .unwrap()
            .contains("no thinking mode")
    );
    step("thinking on a model without it -> X-Hey-Warning");

    let schema = json!({"type": "json_schema", "json_schema": {"name": "p", "schema": {"type": "object", "properties": {"name": {"type": "string"}, "age": {"type": "integer"}}, "required": ["name", "age"]}}});
    let (st, _, v) = post(
        "/v1/chat/completions",
        json!({"model": GRANITE, "response_format": schema, "max_tokens": 40,
        "messages": [{"role": "user", "content": "Make up a person."}]}),
    )
    .await;
    assert_eq!(st, 200);
    let p: Value =
        serde_json::from_str(v["choices"][0]["message"]["content"].as_str().unwrap()).unwrap();
    assert!(p["name"].is_string() && p["age"].is_i64(), "{p}");
    step("response_format json_schema");

    let (st, _, v) = post(
        "/v1/messages",
        json!({"model": GRANITE, "max_tokens": 8, "messages": [{"role": "user", "content": "hi"}]}),
    )
    .await;
    assert_eq!(st, 200);
    assert_eq!(v["type"], "message", "{v}");
    assert!(v["content"][0]["text"].is_string());
    step("/v1/messages (Anthropic format)");

    let (st, _, v) = post(
        "/v1/chat/completions",
        json!({"model": "nope", "messages": [{"role": "user", "content": "hi"}]}),
    )
    .await;
    assert_eq!(
        (st, v["error"]["code"].as_str()),
        (404, Some("model_not_found"))
    );
    let (st, _, v) = post("/v1/chat/completions", json!({"model": GRANITE, "messages": [{"role": "user", "content": [
        {"type": "text", "text": "what"}, {"type": "image_url", "image_url": {"url": "data:image/png;base64,iVBORw0KGgo="}}]}]})).await;
    assert_eq!(
        (
            st,
            v["error"]["code"].as_str(),
            v["error"]["param"].as_str()
        ),
        (
            400,
            Some("unsupported_input"),
            Some("messages[0].content[1]")
        )
    );
    let (st, _, v) = post("/v1/chat/completions", json!({"model": GRANITE, "temperature": 5, "messages": [{"role": "user", "content": "hi"}]})).await;
    assert_eq!(
        (st, v["error"]["code"].as_str()),
        (400, Some("invalid_parameter"))
    );
    let long = "rain cloud water ".repeat(4000);
    let (st, _, v) = post(
        "/v1/chat/completions",
        json!({"model": GRANITE, "max_tokens": 4, "messages": [{"role": "user", "content": long}]}),
    )
    .await;
    assert_eq!(
        (st, v["error"]["code"].as_str()),
        (400, Some("context_length_exceeded")),
        "{v}"
    );
    let (st, _, v) = post("/v1/embeddings", json!({"model": GRANITE, "input": "x"})).await;
    assert_eq!(
        (st, v["error"]["code"].as_str()),
        (400, Some("unsupported_endpoint"))
    );
    step(
        "error rows: 404 model_not_found, 400 unsupported_input (image to Granite), 400 invalid_parameter, 400 context_length_exceeded, 400 unsupported_endpoint",
    );

    // CLI exit codes.
    assert_eq!(run(&dir, &["-m", "nothing-like-this", "hi"]).0, 3);
    assert_eq!(run(&dir, &["-t", "9", "hi"]).0, 2);
    assert_eq!(run(&dir, &["-f", r"Z:\missing.txt", "hi"]).0, 1);
    assert_eq!(run(&dir, &["--json", "-n", "5", "hi"]).0, 0);
    step("CLI exit codes 3, 2, 1, 0");

    // Ctrl+Break during an answer -> 130.
    let mut child = hey(&dir)
        .args(["-n", "400", "write", "a", "long", "story"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(0x0000_0200) // CREATE_NEW_PROCESS_GROUP, so the break goes only to this child
        .spawn()
        .unwrap();
    tokio::time::sleep(Duration::from_secs(4)).await;
    unsafe extern "system" {
        fn GenerateConsoleCtrlEvent(ev: u32, group: u32) -> i32;
    }
    unsafe { GenerateConsoleCtrlEvent(1, child.id()) };
    let code = child.wait().unwrap().code();
    assert_eq!(code, Some(130));
    step("Ctrl+Break stops the answer, exit 130");

    // Idle unload (HEY_IDLE_SECS=8, no leases).
    let start = Instant::now();
    loop {
        let st = get("/hey/status").await;
        if st["loaded"].as_array().unwrap().is_empty() {
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(40),
            "still loaded: {st}"
        );
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    println!(
        "     (unloaded {:.0} s after the last request)",
        start.elapsed().as_secs_f64()
    );
    step("idle unload with no leases");

    // Exit 4: the engine cannot start (no llama-server in llama_dir).
    let bad = setup(
        "bad",
        json!({"api_port": PORT - 1, "models_dir": models, "llama_dir": std::env::temp_dir()}),
    );
    assert_eq!(run(&bad, &["hi"]).0, 4);
    step("CLI exit code 4 when the engine cannot start");

    let (code, out, _) = run(&dir, &["stop"]);
    assert_eq!(code, 0, "{out}");
    step("hey stop");
}

use std::os::windows::process::CommandExt;
