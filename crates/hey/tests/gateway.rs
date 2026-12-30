//! Gateway tests against a fake llama-server: every endpoint (PLAN 5.1) and error row (PLAN 5.4).
mod common;
use common::*;
use serde_json::json;
use std::time::Duration;

#[tokio::test]
async fn models_list_has_stable_ids_and_hey_fields() {
    let h = start(|s| {
        s.models.entry("moe-a".into()).or_default().display_name = Some("My Model A".into());
    })
    .await;
    h.set_loaded("moe-b");
    let (st, v) = h.get("/v1/models").await;
    assert_eq!(st, 200);
    let a = v["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["id"] == "moe-a")
        .unwrap();
    assert_eq!(
        a["display_name"], "My Model A",
        "rename changes only the display name"
    );
    assert_eq!(a["moe"], true);
    assert_eq!(a["capabilities"]["thinking"], "toggle");
    assert_eq!(a["context_length"], 8192);
    assert_eq!(a["loaded"], false);
    let b = v["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["id"] == "moe-b")
        .unwrap();
    assert_eq!(b["loaded"], true);
    let vis = v["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["id"] == "vis")
        .unwrap();
    assert_eq!(vis["capabilities"]["vision"], true);
    let d = v["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["id"] == "dense")
        .unwrap();
    assert_eq!(d["moe"], false);

    // The display name and a unique start both work as `model`; upstream always gets the stable id.
    h.set_loaded("moe-a");
    for name in ["My Model A", "moe-a", "MOE-A"] {
        let (st, _, _) = h.post("/v1/chat/completions", chat(name, json!({}))).await;
        assert_eq!(st, 200, "{name}");
        assert_eq!(h.fake.last_body.lock().unwrap()["model"], "moe-a");
    }
}

#[tokio::test]
async fn health_status_lease_unload() {
    let h = start(|_| {}).await;
    assert_eq!(h.get("/health").await.0, 200);
    let (st, v) = h.get("/hey/status").await;
    assert_eq!(st, 200);
    assert!(v["ram"]["total_bytes"].as_u64().unwrap() > 0);
    assert!(v["ram"]["models_bytes"].is_u64());
    assert!(
        v["models"]
            .as_array()
            .unwrap()
            .contains(&json!({"id": "moe-a", "display_name": "moe-a"}))
    );
    let (st, _, v) = h
        .post("/hey/lease", json!({"client": "quick", "ttl": 60}))
        .await;
    assert_eq!((st, v["ttl"].as_u64()), (200, Some(60)));
    assert_eq!(h.get("/hey/status").await.1["leases"], 1);
    let (st, _, v) = h.post("/hey/lease", json!({})).await;
    assert_eq!(st, 400);
    assert_err(&v, "invalid_parameter");
    h.set_loaded("moe-b");
    let (st, _, v) = h.post("/hey/unload", json!({})).await;
    assert_eq!((st, v["unloaded"].clone()), (200, json!(["moe-b"])));
    assert!(h.fake.events().contains(&"unload moe-b".to_string()));
}

#[tokio::test]
async fn chat_non_stream_and_passthrough_params() {
    let h = start(|_| {}).await;
    h.set_loaded("moe-b");
    let extra = json!({"parallel_tool_calls": false, "logprobs": true, "top_logprobs": 3, "stop": ["\n\n"], "seed": 42,
        "tools": [{"type":"function","function":{"name":"f","parameters":{"type":"object"}}}], "top_k": 40});
    let (st, h2, v) = h
        .post("/v1/chat/completions", chat("moe-b", extra.clone()))
        .await;
    assert_eq!(st, 200);
    assert_eq!(v["choices"][0]["message"]["content"], "Hello");
    assert!(h2.get("x-hey-warning").is_none());
    let sent = h.fake.last_body.lock().unwrap().clone();
    for (k, val) in extra.as_object().unwrap() {
        assert_eq!(&sent[k], val, "{k} must pass through unchanged");
    }
}

#[tokio::test]
async fn stream_passes_chunks_unchanged_with_usage_and_timings() {
    let h = start(|_| {}).await;
    h.set_loaded("moe-b");
    let (st, hd, text) = h.stream_text(chat("moe-b", json!({"stream": true}))).await;
    assert_eq!(st, 200);
    assert_eq!(hd["content-type"], "text/event-stream");
    assert_eq!(
        text,
        CHUNKS.concat(),
        "bytes must be identical to llama-server's"
    );
    assert!(text.contains("\"usage\"") && text.contains("\"timings\""));
}

#[tokio::test]
async fn other_endpoints() {
    let h = start(|_| {}).await;
    h.set_loaded("moe-b");
    let (st, _, v) = h
        .post(
            "/v1/completions",
            json!({"model": "moe-b", "prompt": "Once"}),
        )
        .await;
    assert_eq!((st, v["echo_model"].clone()), (200, json!("moe-b")));
    let (st, _, v) = h.post("/v1/messages", json!({"model": "moe-b", "max_tokens": 5, "messages": [{"role":"user","content":"hi"}]})).await;
    assert_eq!((st, v["ok"].clone()), (200, json!(true)));
    let (st, _, v) = h
        .post("/v1/embeddings", json!({"model": "moe-b", "input": "x"}))
        .await;
    assert_eq!(st, 400);
    assert_err(&v, "unsupported_endpoint");
    let (st, _, v) = h.post("/v1/nope", json!({})).await;
    assert_eq!(st, 404);
    assert_err(&v, "not_found");
    let (st, _, v) = h.post("/v1/chat/completions", json!("not an object")).await;
    assert_eq!(st, 400);
    assert_err(&v, "invalid_json");
}

// ---- PLAN 5.4 error table, one test per row ----

#[tokio::test]
async fn row_unknown_model_404() {
    let h = start(|_| {}).await;
    let (st, _, v) = h
        .post("/v1/chat/completions", chat("nope", json!({})))
        .await;
    assert_eq!(st, 404);
    assert_err(&v, "model_not_found");
    let m = v["error"]["message"].as_str().unwrap();
    assert!(
        m.starts_with("Model 'nope' is not installed. Installed: ") && m.contains("moe-a"),
        "{m}"
    );
}

#[tokio::test]
async fn row_image_to_text_model_400() {
    let h = start(|_| {}).await;
    h.set_loaded("moe-b");
    let body = json!({"model": "moe-b", "messages": [
        {"role": "user", "content": [{"type": "text", "text": "what is this"}, {"type": "image_url", "image_url": {"url": "data:image/png;base64,AA=="}}]}]});
    let (st, _, v) = h.post("/v1/chat/completions", body.clone()).await;
    assert_eq!(st, 400);
    assert_err(&v, "unsupported_input");
    assert_eq!(v["error"]["param"], "messages[0].content[1]");
    assert_eq!(
        v["error"]["message"],
        "Model 'moe-b' cannot read images. Use a vision model."
    );
    let mut ok = body;
    ok["model"] = json!("vis");
    h.set_loaded("vis");
    assert_eq!(h.post("/v1/chat/completions", ok).await.0, 200);
}

#[tokio::test]
async fn row_thinking_on_model_without_it() {
    let h = start(|_| {}).await;
    h.set_loaded("moe-b");
    let (st, hd, _) = h
        .post(
            "/v1/chat/completions",
            chat("moe-b", json!({"reasoning_effort": "high"})),
        )
        .await;
    assert_eq!(st, 200);
    assert!(
        hd["x-hey-warning"]
            .to_str()
            .unwrap()
            .contains("no thinking mode")
    );
    let h = start(|s| s.strict_mode = true).await;
    h.set_loaded("moe-b");
    let (st, _, v) = h
        .post(
            "/v1/chat/completions",
            chat("moe-b", json!({"reasoning_effort": "high"})),
        )
        .await;
    assert_eq!(st, 400);
    assert_err(&v, "unsupported_parameter");
}

#[tokio::test]
async fn row_out_of_range_400() {
    let h = start(|_| {}).await;
    let (st, _, v) = h
        .post(
            "/v1/chat/completions",
            chat("moe-b", json!({"temperature": 5})),
        )
        .await;
    assert_eq!(st, 400);
    assert_err(&v, "invalid_parameter");
    assert_eq!(v["error"]["message"], "temperature must be 0–2, got 5.");
    assert_eq!(v["error"]["param"], "temperature");
    let (st, _, v) = h
        .post("/v1/chat/completions", chat("moe-b", json!({"n": 2})))
        .await;
    assert_eq!(st, 400);
    assert_err(&v, "invalid_parameter");
}

/// A long chat of Hey itself loses its oldest questions; other apps keep the plain error (PLAN 39).
#[tokio::test]
async fn long_own_chat_leaves_out_the_oldest_messages() {
    // The model itself can take 2048 at most, so the context cannot go up (PLAN 45).
    let h = start(|s| {
        s.default_ctx = 2048;
        let p = std::path::PathBuf::from(s.models_dir.as_ref().unwrap()).join("moe-b.gguf");
        let mut b = std::fs::read(&p).unwrap();
        let key = b"granitehybrid.context_length";
        let at = b.windows(key.len()).position(|w| w == key).unwrap() + key.len() + 4;
        assert_eq!(b[at..at + 4], 32768u32.to_le_bytes());
        b[at..at + 4].copy_from_slice(&2048u32.to_le_bytes());
        std::fs::write(p, b).unwrap();
    })
    .await;
    let long = |n: usize| {
        let mut m = vec![
            json!({"role": "system", "content": "sys"}),
            json!({"role": "user", "content": "What is the date today?"}),
            json!({"role": "assistant", "content": "Today is Monday, 2026-12-21."}),
        ];
        for i in 0..n {
            m.push(json!({"role": "user", "content": format!("question{i} {}", "x".repeat(600))}));
            m.push(
                json!({"role": "assistant", "content": format!("answer{i} {}", "y".repeat(600))}),
            );
        }
        m.push(json!({"role": "user", "content": "last one"}));
        json!({"model": "moe-b", "messages": m, "stream": true})
    };
    let ask = async |own: bool, n: usize| {
        let mut r = h.http.post(format!("{}/v1/chat/completions", h.base));
        if own {
            r = r.header("x-hey-client", "desktop");
        }
        let r = r.json(&long(n)).send().await.unwrap();
        let warn = r
            .headers()
            .get("x-hey-warning")
            .map(|w| w.to_str().unwrap().to_string());
        let text = r.text().await.unwrap();
        let sent = h.fake.last_body.lock().unwrap()["messages"]
            .as_array()
            .unwrap()
            .clone();
        (warn, text, sent)
    };
    // The load runs first here, so the warning is a comment line in the stream.
    let (_, text, sent) = ask(true, 5).await;
    assert!(
        text.contains(": warning: This chat is long. The model does not see the first 2 questions"),
        "{text}"
    );
    assert_eq!(sent[0]["content"], "sys");
    assert_eq!(sent[2]["content"], "Today is Monday, 2026-12-21.");
    let first = sent[3]["content"].as_str().unwrap();
    assert!(first.starts_with("question2 "), "{first}");
    assert_eq!(sent.last().unwrap()["content"], "last one");
    // Loaded: a header. One question more, and the start is still the same.
    h.set_loaded("moe-b");
    let (warn, _, next) = ask(true, 6).await;
    assert!(warn.unwrap().contains("first 2 questions"));
    assert_eq!(next[..sent.len() - 1], sent[..sent.len() - 1]);
    let (warn, _, all) = ask(true, 2).await;
    assert!(warn.is_none() && all.len() == 8);
    let (warn, _, all) = ask(false, 6).await;
    assert!(warn.is_none() && all.len() == 16);
}

#[tokio::test]
async fn row_prompt_too_long_400() {
    let h = start(|_| {}).await;
    h.set_loaded("moe-b");
    let mut b = chat("moe-b", json!({}));
    b["messages"][0]["content"] = json!("TOOLONG");
    let (st, _, v) = h.post("/v1/chat/completions", b).await;
    assert_eq!(st, 400);
    assert_err(&v, "context_length_exceeded");
    assert!(
        v["error"]["message"]
            .as_str()
            .unwrap()
            .starts_with("Prompt is 9120 tokens. Context is 8192.")
    );
}

#[tokio::test]
async fn row_model_loading_stream_sends_comments_and_non_stream_waits() {
    let h = start(|_| {}).await;
    let (st, _, text) = h.stream_text(chat("moe-a", json!({"stream": true}))).await;
    assert_eq!(st, 200);
    assert!(text.starts_with(": loading model moe-a, about "), "{text}");
    assert!(text.ends_with("data: [DONE]\n\n"));
    assert!(h.fake.events().contains(&"load moe-a".to_string()));
    assert!(
        !h.fake.events().iter().any(|e| e.starts_with("autoload")),
        "Hey loads first: {:?}",
        h.fake.events()
    );
    let (st, _, v) = h
        .post("/v1/chat/completions", chat("moe-b", json!({})))
        .await;
    assert_eq!(
        (st, v["choices"][0]["message"]["content"].clone()),
        (200, json!("Hello"))
    );
}

#[tokio::test]
async fn row_model_loading_timeout_is_clear() {
    let h = start(|s| s.load_timeout_secs = 1).await;
    h.fake.stuck.lock().unwrap().push("moe-a".into());
    let (st, _, v) = h
        .post("/v1/chat/completions", chat("moe-a", json!({})))
        .await;
    assert_eq!(st, 504);
    assert_err(&v, "model_load_timeout");
    assert!(
        v["error"]["message"]
            .as_str()
            .unwrap()
            .contains("still loading")
    );
}

#[tokio::test]
async fn row_engine_crash_502_with_last_log_line() {
    let h = start(|_| {}).await;
    *h.engine.upstream.write().unwrap() = "http://127.0.0.1:1".into();
    h.engine.push_log("ggml: out of memory".into());
    let (st, _, v) = h
        .post("/v1/chat/completions", chat("moe-b", json!({})))
        .await;
    assert_eq!(st, 502);
    assert_err(&v, "engine_error");
    assert!(
        v["error"]["message"]
            .as_str()
            .unwrap()
            .contains("ggml: out of memory")
    );
}

#[tokio::test]
async fn row_bad_api_key_401() {
    let h = start(|s| s.api_key = Some("secret123".into())).await;
    h.set_loaded("moe-b");
    let (st, _, v) = h
        .post("/v1/chat/completions", chat("moe-b", json!({})))
        .await;
    assert_eq!(st, 401);
    assert_err(&v, "invalid_api_key");
    let r = h
        .http
        .get(format!("{}/v1/models", h.base))
        .bearer_auth("wrong")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 401);
    let r = h
        .http
        .get(format!("{}/v1/models", h.base))
        .bearer_auth("secret123")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let r = h
        .http
        .get(format!("{}/v1/models", h.base))
        .header("x-api-key", "secret123")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(h.get("/health").await.0, 200, "health needs no key");
}

#[tokio::test]
async fn small_non_moe_model_gets_no_warning_header() {
    let h = start(|_| {}).await;
    h.set_loaded("dense");
    let (st, hd, _) = h
        .post("/v1/chat/completions", chat("dense", json!({})))
        .await;
    assert_eq!(st, 200);
    assert!(hd.get("x-hey-warning").is_none());
}

#[tokio::test]
async fn reasoning_effort_none_turns_thinking_off() {
    let h = start(|_| {}).await;
    h.set_loaded("moe-a");
    h.post(
        "/v1/chat/completions",
        chat("moe-a", json!({"reasoning_effort": "none"})),
    )
    .await;
    let sent = h.fake.last_body.lock().unwrap().clone();
    assert_eq!(sent["chat_template_kwargs"]["enable_thinking"], false);
    assert!(sent.get("reasoning_effort").is_none());
}

// ---- PLAN 6.4 swap and lock ----

#[tokio::test]
async fn swap_waits_for_the_running_answer() {
    let h = start(|_| {}).await;
    h.set_loaded("moe-a");
    let mut slow = chat("moe-a", json!({"stream": true}));
    slow["messages"][0]["content"] = json!("SLOW");
    let a = h.stream_text(slow);
    let b = async {
        tokio::time::sleep(Duration::from_millis(100)).await;
        h.post("/v1/chat/completions", chat("moe-b", json!({})))
            .await
    };
    let ((sa, _, ta), (sb, _, vb)) = tokio::join!(a, b);
    assert_eq!((sa, sb), (200, 200));
    assert_eq!(ta, CHUNKS.concat(), "A's answer is complete");
    assert_eq!(vb["choices"][0]["message"]["content"], "Hello");
    let ev = h.fake.events();
    let end_a = ev.iter().position(|e| e == "gen-end moe-a").unwrap();
    let load_b = ev.iter().position(|e| e == "load moe-b").unwrap();
    assert!(end_a < load_b, "B loads only after A ends: {ev:?}");
}

#[tokio::test]
async fn swap_stream_sends_waiting_comment() {
    let h = start(|_| {}).await;
    h.set_loaded("moe-a");
    let mut slow = chat("moe-a", json!({"stream": true}));
    slow["messages"][0]["content"] = json!("SLOW SLOW");
    let a = h.stream_text(slow);
    let b = async {
        tokio::time::sleep(Duration::from_millis(100)).await;
        h.stream_text(chat("moe-b", json!({"stream": true}))).await
    };
    let (_, (sb, _, tb)) = tokio::join!(a, b);
    assert_eq!(sb, 200);
    assert!(tb.starts_with(": waiting for moe-a to finish\n\n"), "{tb}");
    assert!(tb.ends_with("data: [DONE]\n\n"));
}

#[tokio::test]
async fn lock_model_returns_409() {
    let h = start(|s| s.lock_model = true).await;
    h.set_loaded("moe-a");
    let (st, _, v) = h
        .post("/v1/chat/completions", chat("moe-b", json!({})))
        .await;
    assert_eq!(st, 409);
    assert_err(&v, "model_busy");
    assert_eq!(
        h.post("/v1/chat/completions", chat("moe-a", json!({})))
            .await
            .0,
        200,
        "same model is fine"
    );
    let r = h
        .http
        .post(format!("{}/v1/chat/completions", h.base))
        .header("x-hey-client", "desktop")
        .json(&chat("moe-b", json!({})))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200, "the desktop may switch");
}

#[tokio::test]
async fn bigger_ctx_reloads_and_is_capped() {
    let h = start(|s| s.default_ctx = 8192).await;
    h.set_loaded("moe-b");
    let (st, hd, _) = h
        .post(
            "/v1/chat/completions",
            chat("moe-b", json!({"hey_ctx": 16384})),
        )
        .await;
    assert_eq!(st, 200);
    assert!(
        hd["x-hey-warning"]
            .to_str()
            .unwrap()
            .contains("Reloaded 'moe-b' with context 16384 (was 8192)")
    );
    let ev = h.fake.events();
    assert!(
        ev.starts_with(&["unload moe-b".into(), "reload".into(), "load moe-b".into()]),
        "{ev:?}"
    );
    assert!(
        std::fs::read_to_string(&h.engine.preset_path)
            .unwrap()
            .contains("[moe-b]\nc = 16384")
    );
    // Above the trained max (32768): capped with a warning.
    let (_, hd, _) = h
        .post(
            "/v1/chat/completions",
            chat("moe-b", json!({"hey_ctx": 100000})),
        )
        .await;
    let w = hd["x-hey-warning"].to_str().unwrap();
    assert!(w.contains("above the model maximum. Using 32768"), "{w}");
    // Smaller than loaded: no reload.
    let before = h.fake.events().len();
    h.post(
        "/v1/chat/completions",
        chat("moe-b", json!({"hey_ctx": 1024})),
    )
    .await;
    assert_eq!(
        h.fake.events().len(),
        before + 1,
        "only the generation, no reload"
    );
}

/// PLAN 45: a request that needs more context gets it by itself, until the model unloads.
#[tokio::test]
async fn a_long_request_raises_the_context_for_now() {
    let h = start(|_| {}).await;
    let ask = async |text: &str, stream: bool| {
        let mut b = chat("moe-b", json!({"stream": stream}));
        b["messages"][0]["content"] = text.into();
        let r = h.http.post(format!("{}/v1/chat/completions", h.base));
        let r = r.json(&b).send().await.unwrap();
        assert_eq!(r.status(), 200);
        let w = r.headers().get("x-hey-warning");
        let w = w.map_or(String::new(), |w| w.to_str().unwrap().to_string());
        (w, r.text().await.unwrap())
    };
    let ctx = || {
        let p = std::fs::read_to_string(&h.engine.preset_path).unwrap();
        let p = p.split("[moe-b]\nc = ").nth(1).unwrap().to_string();
        p.lines().next().unwrap().to_string()
    };
    // Known before the load: one load only.
    let long = "word ".repeat(14_000);
    let (w, _) = ask(&long, false).await;
    assert!(w.contains("raised the context of"), "{w}");
    assert!(w.contains("to 32768 tokens for now. Your setting stays 8192."));
    assert_eq!(ctx(), "32768");
    let loads = |ev: Vec<String>| ev.iter().filter(|x| *x == "load moe-b").count();
    assert_eq!(loads(h.fake.events()), 1);
    // The user hears it once. A short request does not load the model again.
    assert_eq!(ask(&long, false).await.0, "");
    assert_eq!(ask("hi", false).await.0, "");
    assert_eq!(loads(h.fake.events()), 1);
    // Another model pushed it out: the next load has the user's own context.
    h.post("/v1/chat/completions", chat("moe-a", json!({})))
        .await;
    assert_eq!(ask("hi", false).await.0, "");
    assert_eq!(ctx(), "8192");
}

/// The guess was too low: llama-server says how long the prompt is, and Hey tries once more.
#[tokio::test]
async fn a_too_long_prompt_is_sent_again_with_more_context() {
    for (loaded, stream) in [(true, false), (true, true), (false, false), (false, true)] {
        let h = start(|_| {}).await;
        if loaded {
            h.set_loaded("moe-b");
        }
        let mut b = chat("moe-b", json!({"stream": stream}));
        b["messages"][0]["content"] = "GROWS".into();
        let r = h.http.post(format!("{}/v1/chat/completions", h.base));
        let r = r.json(&b).send().await.unwrap();
        assert_eq!(r.status(), 200);
        let head = format!("{:?}", r.headers().get("x-hey-warning"));
        let body = r.text().await.unwrap();
        let all = format!("{head}{body}");
        assert!(
            all.contains("to 24576 tokens for now"),
            "{loaded} {stream} {all}"
        );
        assert!(!all.contains("context_length_exceeded"), "{all}");
        assert!(body.contains("content"), "{all}");
    }
}

#[tokio::test]
async fn web_pages_are_refused_unless_allowed() {
    let h = start(|_| {}).await;
    h.set_loaded("moe-b");
    let send = |origin: &'static str| {
        h.http
            .post(format!("{}/hey/shutdown", h.base))
            .header("origin", origin)
            .json(&json!({}))
            .send()
    };
    let r = send("https://evil.example").await.unwrap();
    assert_eq!(r.status(), 403);
    let v: serde_json::Value = r.json().await.unwrap();
    assert_err(&v, "origin_not_allowed");
    assert_eq!(
        send("http://tauri.localhost").await.unwrap().status(),
        200,
        "the desktop window is allowed"
    );
}

#[tokio::test]
async fn ctx_reload_waits_for_running_answer_of_same_model() {
    let h = start(|s| s.default_ctx = 8192).await;
    h.set_loaded("moe-b");
    let mut slow = chat("moe-b", json!({"stream": true}));
    slow["messages"][0]["content"] = json!("SLOW");
    let a = h.stream_text(slow);
    let b = async {
        tokio::time::sleep(Duration::from_millis(100)).await;
        h.post(
            "/v1/chat/completions",
            chat("moe-b", json!({"hey_ctx": 16384})),
        )
        .await
    };
    let ((_, _, ta), (sb, _, _)) = tokio::join!(a, b);
    assert_eq!(sb, 200);
    assert_eq!(ta, CHUNKS.concat(), "the running answer was not cut");
    let ev = h.fake.events();
    let end_a = ev.iter().position(|e| e == "gen-end moe-b").unwrap();
    let unload = ev.iter().position(|e| e == "unload moe-b").unwrap();
    assert!(end_a < unload, "{ev:?}");
}

#[tokio::test]
async fn cors_preflight_and_headers_only_for_allowed_origins() {
    let h = start(|s| s.api_key = Some("k".into())).await;
    h.set_loaded("moe-b");
    let pre = |origin: &'static str| {
        h.http
            .request(
                reqwest::Method::OPTIONS,
                format!("{}/v1/chat/completions", h.base),
            )
            .header("origin", origin)
            .header("access-control-request-method", "POST")
            .header(
                "access-control-request-headers",
                "authorization, content-type, x-hey-client",
            )
            .send()
    };
    // Preflight carries no key; it must pass for the desktop origin.
    let r = pre("http://tauri.localhost").await.unwrap();
    assert_eq!(r.status(), 204);
    assert_eq!(
        r.headers()["access-control-allow-origin"],
        "http://tauri.localhost"
    );
    assert!(
        r.headers()["access-control-allow-headers"]
            .to_str()
            .unwrap()
            .contains("x-hey-client")
    );
    assert_eq!(pre("https://evil.example").await.unwrap().status(), 403);
    // A real request echoes the origin and exposes the warning header.
    let r = h
        .http
        .post(format!("{}/v1/chat/completions", h.base))
        .header("origin", "http://tauri.localhost")
        .bearer_auth("k")
        .json(&chat("moe-b", json!({})))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(
        r.headers()["access-control-allow-origin"],
        "http://tauri.localhost"
    );
    assert!(
        r.headers()["access-control-expose-headers"]
            .to_str()
            .unwrap()
            .contains("x-hey-warning")
    );
    // /health answers any page, but without CORS headers, so the page cannot read it.
    let r = h
        .http
        .get(format!("{}/health", h.base))
        .header("origin", "https://evil.example")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    assert!(r.headers().get("access-control-allow-origin").is_none());
}

#[tokio::test]
async fn rename_and_defaults_change_only_settings() {
    let h = start(|_| {}).await;
    // The engine reads settings.json again before it saves, so the test file must hold this models folder.
    let s = hey_core::settings::Settings {
        models_dir: Some(h.dir.to_string_lossy().into()),
        ..Default::default()
    };
    s.save().unwrap();
    assert!(
        hey_core::paths::settings_file().starts_with(std::env::temp_dir()),
        "tests never touch the real settings"
    );
    let (st, _, _) = h
        .post(
            "/hey/models/update",
            json!({"id": "moe-b", "display_name": "  Fast one ", "default_for": "cli"}),
        )
        .await;
    assert_eq!(st, 200);
    let (_, v) = h.get("/v1/models").await;
    let b = v["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["id"] == "moe-b")
        .unwrap()
        .clone();
    assert_eq!(
        (b["display_name"].as_str(), b["file"].as_str()),
        (Some("Fast one"), Some("moe-b.gguf"))
    );
    assert!(h.dir.join("moe-b.gguf").exists(), "the file keeps its name");
    let saved = hey_core::settings::Settings::load().unwrap();
    assert_eq!(saved.cli_default_model.as_deref(), Some("moe-b"));
    // null = back to Hey's own name; the entry goes away.
    h.post(
        "/hey/models/update",
        json!({"id": "moe-b", "display_name": null}),
    )
    .await;
    assert!(
        !hey_core::settings::Settings::load()
            .unwrap()
            .models
            .contains_key("moe-b")
    );
    let (st, _, v) = h
        .post(
            "/hey/models/update",
            json!({"id": "nope", "display_name": "x"}),
        )
        .await;
    assert_eq!(st, 404);
    assert_err(&v, "model_not_found");
    let (st, _, _) = h
        .post(
            "/hey/models/update",
            json!({"id": "moe-b", "default_for": "gui"}),
        )
        .await;
    assert_eq!(st, 400);
}

#[tokio::test]
async fn answers_record_speed_and_last_use() {
    let h = start(|_| {}).await;
    h.set_loaded("moe-a");
    h.stream_text(chat("moe-a", json!({"stream": true}))).await;
    let (_, v) = h.get("/v1/models").await;
    let a = v["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["id"] == "moe-a")
        .unwrap()
        .clone();
    assert!(a["last_used"].as_u64().unwrap() > 0);
    assert!(a["median_tps"].as_f64().unwrap() > 0.0);
    assert_eq!(
        hey::engine::tps_in(br#"{"timings":{"predicted_per_second":12.5}}"#),
        Some(12.5)
    );
    assert_eq!(hey::engine::tps_in(b"data: {\"choices\":[]}"), None);
    let r = hey::engine::Runs {
        last_used: 1,
        tps: [3.0, 9.0, 4.0, 1.0].into(),
    };
    assert_eq!(r.median_tps(), Some(3.5));
}

#[tokio::test]
async fn engine_start_keeps_paused_downloads_paused() {
    let part = |paused: bool| {
        json!({"url": "http://127.0.0.1:9/never.gguf", "size": 100, "paused": paused}).to_string()
    };
    // A paused download stays paused; a running one continues.
    let h = start(|_| {}).await;
    std::fs::write(h.dir.join("a.gguf.part.json"), part(true)).unwrap();
    std::fs::write(h.dir.join("a.gguf.part"), b"1234").unwrap();
    h.engine.downloads.resume_all(&h.engine);
    let a = h.engine.downloads.get("a.gguf").unwrap();
    assert_eq!((a.state, a.done), ("paused", 4));
    // auto_resume_downloads off: nothing continues by itself, it is listed as paused.
    let h = start(|s| s.auto_resume_downloads = false).await;
    std::fs::write(h.dir.join("b.gguf.part.json"), part(false)).unwrap();
    h.engine.downloads.resume_all(&h.engine);
    assert_eq!(h.engine.downloads.get("b.gguf").unwrap().state, "paused");
    let (_, v) = h.get("/hey/downloads").await;
    assert_eq!(v["downloads"][0]["id"], "b.gguf");
}

/// TASK-084: a client with its own agents and many tools (for example AgentDesk) uses Hey's API.
/// Hey never runs tools: the tool list, tool_choice, the assistant tool_calls and the tool results
/// reach llama-server unchanged, and the streamed answer comes back byte for byte.
#[tokio::test]
async fn many_tools_and_tool_messages_pass_through_unchanged() {
    let h = start(|_| {}).await;
    h.set_loaded("moe-b");
    let tools: Vec<serde_json::Value> = (0..30)
        .map(|i| json!({"type": "function", "function": {"name": format!("tool_{i}"), "description": "x",
            "parameters": {"type": "object", "properties": {"a": {"type": "string"}}, "required": ["a"]}}}))
        .collect();
    let messages = json!([
        {"role": "system", "content": "You are an agent."},
        {"role": "user", "content": "do it"},
        {"role": "assistant", "content": null, "tool_calls": [{"id": "call_1", "type": "function", "function": {"name": "tool_3", "arguments": "{\"a\":\"b\"}"}}]},
        {"role": "tool", "tool_call_id": "call_1", "content": "result text"}
    ]);
    let body = json!({"model": "moe-b", "messages": messages, "tools": tools, "tool_choice": "auto", "stream": true});
    let (st, _, text) = h.stream_text(body.clone()).await;
    assert_eq!(st, 200);
    assert_eq!(text, CHUNKS.concat(), "the stream comes back unchanged");
    let sent = h.fake.last_body.lock().unwrap().clone();
    for k in ["messages", "tools", "tool_choice"] {
        assert_eq!(sent[k], body[k], "{k} must pass through unchanged");
    }
}

#[tokio::test]
async fn image_links_become_image_data_for_vision_models_only() {
    let h = start(|_| {}).await;
    h.set_loaded("vis");
    let link = hey::attach::save_image("cat.png", b"PNGDATA").unwrap();
    let (st, _, v) = h
        .post(
            "/v1/chat/completions",
            chat(
                "vis",
                json!({"messages": [{"role": "user", "content": format!("{link}\nWhat is it?")}]}),
            ),
        )
        .await;
    assert_eq!(st, 200, "{v}");
    let sent = h.fake.last_body.lock().unwrap().clone();
    assert_eq!(
        sent["messages"][0]["content"][0]["image_url"]["url"],
        format!("data:image/png;base64,{}", hey::attach::base64(b"PNGDATA"))
    );
    assert_eq!(
        sent["messages"][0]["content"][1],
        json!({"type": "text", "text": "What is it?"})
    );
    // A model without an image reader gets the clear error, and a missing file is named.
    let (st, _, v) = h
        .post(
            "/v1/chat/completions",
            chat(
                "moe-a",
                json!({"messages": [{"role": "user", "content": link}]}),
            ),
        )
        .await;
    assert_eq!(st, 400);
    assert_err(&v, "unsupported_input");
    let (st, _, v) = h
        .post(
            "/v1/chat/completions",
            chat(
                "vis",
                json!({"messages": [{"role": "user", "content": "![x](hey-attachment:0000.png)"}]}),
            ),
        )
        .await;
    assert_eq!(st, 400);
    assert_err(&v, "attachment_missing");
}

#[tokio::test]
async fn lan_requests_need_the_key_and_local_ones_do_not() {
    use tower::ServiceExt;
    let h = start(|_| {}).await;
    let call = |ip: [u8; 4], key: Option<&str>| {
        let mut req = axum::http::Request::get("/v1/models");
        if let Some(k) = key {
            req = req.header("authorization", format!("Bearer {k}"));
        }
        let mut req = req.body(axum::body::Body::empty()).unwrap();
        req.extensions_mut()
            .insert(axum::extract::ConnectInfo(std::net::SocketAddr::from((
                ip, 5000,
            ))));
        hey::engine::gateway::router(h.engine.clone()).oneshot(req)
    };
    assert_eq!(call([127, 0, 0, 1], None).await.unwrap().status(), 200);
    assert_eq!(
        call([192, 168, 1, 20], None).await.unwrap().status(),
        401,
        "no key set: other PCs are refused"
    );
    h.engine.settings.write().unwrap().api_key = Some("k123".into());
    assert_eq!(call([192, 168, 1, 20], None).await.unwrap().status(), 401);
    assert_eq!(
        call([192, 168, 1, 20], Some("wrong"))
            .await
            .unwrap()
            .status(),
        401
    );
    assert_eq!(
        call([192, 168, 1, 20], Some("k123"))
            .await
            .unwrap()
            .status(),
        200
    );
}

#[tokio::test]
async fn sampler_values_fill_in_request_then_model_then_global() {
    let h = start(|s| {
        s.params.insert("temperature".into(), 0.9);
        s.params.insert("top_k".into(), 40.0);
        s.models
            .entry("moe-b".into())
            .or_default()
            .params
            .insert("temperature".into(), 0.6);
    })
    .await;
    h.set_loaded("moe-b");
    let (st, _, _) = h
        .post("/v1/chat/completions", chat("moe-b", json!({"top_k": 5})))
        .await;
    assert_eq!(st, 200);
    let sent = h.fake.last_body.lock().unwrap().clone();
    assert_eq!(
        (sent["temperature"].as_f64(), sent["top_k"].as_f64()),
        (Some(0.6), Some(5.0))
    );
    h.set_loaded("moe-a");
    h.post("/v1/chat/completions", chat("moe-a", json!({})))
        .await;
    let sent = h.fake.last_body.lock().unwrap().clone();
    assert_eq!(
        (sent["temperature"].as_f64(), sent["top_k"].as_f64()),
        (Some(0.9), Some(40.0))
    );
}

#[tokio::test]
async fn model_ctx_and_params_save_and_a_ctx_change_reloads() {
    let h = start(|_| {}).await;
    let (st, _, v) = h
        .post(
            "/hey/models/update",
            json!({"id": "moe-a", "ctx": 4096, "params": {"temperature": 0.7}}),
        )
        .await;
    assert_eq!((st, v["reloaded"].clone()), (200, json!(true)), "{v}");
    assert!(h.engine.preset_text().contains("[moe-a]\nc = 4096"));
    // Small steps only without a graphics card, so Stop works while the model reads.
    assert!(h.engine.preset_text().contains("\nbatch-size = 256\n"));
    *h.engine.gpu.lock().unwrap() = Some(("Card".into(), 8_000_000_000));
    assert!(!h.engine.preset_text().contains("batch-size"));
    *h.engine.gpu.lock().unwrap() = None;
    assert_eq!(
        h.engine.settings().models["moe-a"].params["temperature"],
        0.7
    );
    let (_, _, v) = h
        .post(
            "/hey/models/update",
            json!({"id": "moe-a", "params": {"temperature": 0.5}}),
        )
        .await;
    assert_eq!(v["reloaded"], json!(false));
    let (st, _, v) = h
        .post(
            "/hey/models/update",
            json!({"id": "moe-a", "params": {"temperature": 9}}),
        )
        .await;
    assert_eq!(st, 400, "{v}");
    // Settings reload: live keys apply, start-only keys wait for a restart.
    let live = h.engine.settings();
    let new = hey_core::settings::Settings {
        strict_mode: true,
        api_port: 4999,
        ..live.clone()
    };
    let (merged, restart) = hey::engine::gateway::reload_merge(&live, new);
    assert_eq!(restart, ["api_port"]);
    assert!(merged.strict_mode);
    assert_eq!(merged.api_port, live.api_port);
    let (st, _, v) = h.post("/hey/settings/reload", json!({})).await;
    assert!(st == 200 && v["restart"].is_array(), "{v}");
}

#[tokio::test]
async fn a_new_default_context_reaches_the_model_without_a_restart() {
    let h = start(|s| s.default_ctx = 4096).await;
    let preset = || std::fs::read_to_string(&h.engine.preset_path).unwrap();
    // The settings file has the normal default (8192).
    let (st, _, v) = h.post("/hey/settings/reload", json!({})).await;
    assert_eq!(st, 200, "{v}");
    assert!(preset().contains("[moe-b]\nc = 8192"), "{}", preset());
    assert!(h.fake.events().contains(&"reload".to_string()));
    let (st, _, v) = h
        .post("/hey/models/update", json!({"id": "moe-b", "ctx": "abc"}))
        .await;
    assert_eq!(st, 400, "{v}");
}

#[test]
fn ram_check_with_two_models_counts_only_what_unloads() {
    use hey::engine::gateway::freed_by_swap;
    // One model at a time: every other loaded model unloads, so all their RAM counts.
    assert_eq!(freed_by_swap(vec![4, 18], 1), 22);
    // Two at once: one other stays loaded; only the smaller one counts as freed.
    assert_eq!(freed_by_swap(vec![18], 2), 0);
    assert_eq!(freed_by_swap(vec![18, 4], 2), 4);
    assert_eq!(freed_by_swap(vec![], 2), 0);
}

/// The desktop sends the open chat before the user presses Enter (PLAN 35).
#[tokio::test]
async fn read_ahead_loads_and_reads_but_never_gets_in_the_way() {
    let h = start(|_| {}).await;
    let say = async |model: &str, ahead: bool, typed: &str| {
        let mut b = json!({"model": model, "stream": false, "messages": [{"role": "system", "content": "s"},
            {"role": "user", "content": "one"}, {"role": "assistant", "content": "first answer"}, {"role": "user", "content": typed}]});
        if ahead {
            b["hey_read_ahead"] = true.into();
        }
        let r = h.http.post(format!("{}/v1/chat/completions", h.base));
        let r = r.header("x-hey-client", "desktop").json(&b).send().await;
        assert_eq!(r.unwrap().status(), 200);
    };
    let reads = || {
        let ev = h.fake.events();
        ev.into_iter()
            .filter(|x| x.starts_with("read"))
            .collect::<Vec<_>>()
    };
    let wait = async |n: usize| {
        for _ in 0..100 {
            if reads().len() >= n && !h.engine.gate.state.lock().unwrap().busy() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        assert_eq!(reads().len(), n, "{:?}", reads());
    };
    say("moe-a", true, "").await; // loads the model too
    wait(1).await;
    assert_eq!(reads()[0], "read ahead answer<user>");
    say("moe-a", true, "").await; // the same text: nothing to do
    say("moe-a", true, "a long pasted tex").await; // the last word can still grow
    wait(2).await;
    assert_eq!(reads()[1], "read ahead  long pasted");
    // Another model is loaded: it is not pushed out.
    say("moe-b", true, "").await;
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert_eq!(h.engine.loaded().await, ["moe-a"]);
    // A real message ends a long read at once.
    say("moe-a", true, "slow text here").await;
    for _ in 0..60 {
        if reads().len() == 3 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    let t = std::time::Instant::now();
    say("moe-a", false, "slow text here now").await;
    assert!(t.elapsed().as_secs() < 5, "{:?}", t.elapsed());
}

/// The app gets the progress of the read before the chat itself; other clients do not (TASK-142).
#[tokio::test]
async fn the_app_hears_how_far_a_slow_read_is() {
    for client in ["desktop", "cli"] {
        let h = start(|_| {}).await;
        h.set_loaded("moe-a");
        let ask = async || {
            let b = json!({"model": "moe-a", "stream": true, "messages": [
                {"role": "system", "content": format!("{client} {}", "rule ".repeat(400))}, {"role": "user", "content": "hi"}]});
            let r = h.http.post(format!("{}/v1/chat/completions", h.base));
            let r = r.header("x-hey-client", client).json(&b).send().await;
            r.unwrap().text().await.unwrap()
        };
        let text = ask().await;
        assert!(h.fake.events().contains(&"read start".to_string()));
        assert_eq!(text.contains(": progress {"), client == "desktop", "{text}");
        assert!(
            !text.contains("loading model") && text.contains("[DONE]"),
            "{text}"
        );
        let sent = h.fake.last_body.lock().unwrap().clone();
        assert_eq!(sent["return_progress"] == true, client == "desktop");
        assert!(!ask().await.contains(": progress {"), "read already");
    }
}

/// Granite 3.x gets a template that knows tool calls (PLAN 36); other models keep their own.
#[tokio::test]
async fn granite3_gets_a_template_with_tool_calls() {
    let h = start(|s| {
        let dir = std::path::PathBuf::from(s.models_dir.as_ref().unwrap());
        let old = "<|start_of_role|>tools<|end_of_role|> respond with <|tool_call|>";
        let new = format!("{old} message.tool_calls");
        for (name, t) in [("g3", old), ("g4", new.as_str())] {
            let b = hey_core::gguf::testutil::model("granitemoe", 8, t);
            std::fs::write(dir.join(format!("{name}.gguf")), b).unwrap();
        }
    })
    .await;
    let p = h.engine.preset_text();
    assert_eq!(p.matches("chat-template-file = ").count(), 1, "{p}");
    assert!(p.contains("\nstop-timeout = 60\n"), "{p}"); // time to save them
    // The user can keep read texts off the disk.
    h.engine.settings.write().unwrap().prompt_disk = false;
    let off = h.engine.preset_text();
    assert!(off.contains("\ncache-ram = 1024\n") && !off.contains("cache-disk"));
    assert!(
        p.contains("\ncache-disk = ") && p.contains("\ncache-disk-max-size = 4096\n"),
        "{p}"
    );
    let g3 = p.split("[g3]").nth(1).unwrap().split("\n[").next().unwrap();
    let file = g3.split("chat-template-file = ").nth(1).unwrap().trim();
    h.engine.write_preset().unwrap();
    assert!(
        std::fs::read_to_string(file)
            .unwrap()
            .contains("message['tool_calls']")
    );
}

/// A chat with 8 answers that began with "hi".
fn long_chat(system: &str) -> serde_json::Value {
    let mut all = vec![json!({"role": "system", "content": system})];
    for _ in 0..8 {
        all.push(json!({"role": "user", "content": "hi"}));
        all.push(json!({"role": "assistant", "content": "hello"}));
    }
    all.push(json!({"role": "user", "content": "more"}));
    all.into()
}

/// The first message after a load gets the start of Hey's chats from disk (PLAN 30).
#[tokio::test]
async fn chat_start_is_read_once_and_then_comes_from_disk() {
    let h = start(|_| {}).await;
    let ask = async |system: String, own: bool, stream: bool| {
        let mut r = h.http.post(format!("{}/v1/chat/completions", h.base));
        if own {
            r = r.header("x-hey-client", "desktop");
        }
        let body = json!({"model": "moe-a", "stream": stream, "messages": [
            {"role": "system", "content": system}, {"role": "user", "content": "hi"}]});
        let r = r.json(&body).send().await.unwrap();
        assert_eq!(r.status(), 200);
        r.text().await.unwrap()
    };
    let long = "rules ".repeat(300);
    let steps = || {
        let mut ev = h.fake.events.lock().unwrap();
        let out: Vec<String> = ev
            .iter()
            .filter(|x| x.starts_with("slot") || x.starts_with("read"))
            .cloned()
            .collect();
        ev.clear();
        out
    };
    ask(long.clone(), false, false).await;
    assert!(steps().is_empty(), "prompts of other apps are not saved");
    ask("short".into(), true, false).await;
    assert!(steps().is_empty(), "a short start is not saved");
    ask(long.clone(), true, false).await;
    assert_eq!(steps(), ["read start", "slot save"]);
    ask(long.clone(), true, false).await;
    assert!(steps().is_empty(), "once per load");

    // PLAN 55: a long chat pushes the start out. The next new chat gets it back, in its own slot.
    let slot = || h.fake.last_body.lock().unwrap()["id_slot"].clone();
    let chat = json!({"model": "moe-a", "messages": long_chat(&long)});
    for _ in 0..2 {
        let r = h.http.post(format!("{}/v1/chat/completions", h.base));
        let r = r.header("x-hey-client", "desktop").json(&chat).send().await;
        assert_eq!(r.unwrap().status(), 200);
        assert!(
            steps().is_empty() && slot().is_null(),
            "a chat stays where it is"
        );
        ask(long.clone(), true, false).await;
        assert_eq!((steps(), slot()), (vec!["slot restore".into()], json!(1)));
        ask(long.clone(), true, false).await;
        assert!(steps().is_empty() && slot().is_null());
    }

    h.engine.unload_and_wait("moe-a").await.unwrap();
    let text = ask(long.clone(), true, true).await;
    assert!(text.contains(": reading your message"), "{text}");
    assert_eq!(steps(), ["slot restore"]);

    // A damaged file: read again and saved again; the chat works.
    for f in std::fs::read_dir(hey::engine::prefix::dir()).unwrap() {
        std::fs::write(f.unwrap().path(), "bad").unwrap();
    }
    h.engine.unload_and_wait("moe-a").await.unwrap();
    ask(long, true, false).await;
    assert_eq!(steps(), ["slot restore", "read start", "slot save"]);
}

/// PLAN 66: the search by meaning is an extra. It runs only for the last question about a long file, and old messages
/// stay the same.
#[tokio::test]
async fn a_long_file_is_searched_by_meaning() {
    let h = start(|_| {}).await;
    let file = |cat: &str| {
        let t: String = (0..300)
            .map(|i| format!("Line {i} says nothing new today.\n\n"))
            .collect();
        let t = t.replace("Line 212 says", &format!("{cat} Line 212 says"));
        hey::attach::block("a.txt", &t)
    };
    let ask = async |msgs: serde_json::Value| {
        h.fake.events.lock().unwrap().clear();
        let r = h
            .http
            .post(format!("{}/v1/chat/completions", h.base))
            .header("x-hey-client", "desktop")
            .json(&json!({"model": "moe-a", "messages": msgs}))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 200);
        let sent = h.fake.last_body.lock().unwrap().clone();
        let embeds = h
            .fake
            .events
            .lock()
            .unwrap()
            .iter()
            .filter(|e| e.starts_with("embed"))
            .count();
        (sent["messages"].clone(), embeds)
    };
    let user = |t: String| json!({"role": "user", "content": t});
    let katze = |cat: &str| user(format!("{}\n\nWo ist die Katze?", file(cat)));
    let has = |m: &serde_json::Value| m["content"].to_string().contains("on the roof");

    // Not downloaded: words only. A question asked then keeps its parts later.
    let old = katze("The cat is on the roof!");
    let (words, n) = ask(json!([old])).await;
    assert!(n == 0 && !has(&words[0]));

    // The helper does not answer: the same as without it, also when it is back.
    let set = |url: String| *h.engine.meaning.fake.lock().unwrap() = Some(url);
    set("http://127.0.0.1:9".into());
    let (m, _) = ask(json!([old])).await;
    assert_eq!(m, words);
    set(h.engine.upstream.read().unwrap().clone());
    let (m, n) = ask(json!([old])).await;
    assert_eq!((m, n), (words, 0));

    // No long file: no work.
    assert_eq!(ask(json!([user("Wo ist die Katze?".into())])).await.1, 0);

    let new = katze("The cat sits on the roof.");
    let (first, n) = ask(json!([new])).await;
    assert!(n > 2 && has(&first[0]), "{n}");
    assert_eq!(ask(json!([new])).await, (first.clone(), 0));
    // The next question: one text to work on, and the first message is the same.
    let (m, n) =
        ask(json!([new, {"role": "assistant", "content": "x"}, user("Danke".into())])).await;
    assert_eq!(
        (&m[0], &m[2]["content"], n),
        (&first[0], &json!("Danke"), 1)
    );
}

/// PLAN 48: Hey's own chats send only the parts of a long file that fit. Other apps get what they send.
#[tokio::test]
async fn a_long_file_is_read_in_parts() {
    let h = start(|_| {}).await;
    let mut text: String = (0..300)
        .map(|i| format!("Line {i} says nothing new today.\n\n"))
        .collect();
    text += "The invoice is number 7731.";
    let content = format!("{}\n\nWhich invoice?", hey::attach::block("a.txt", &text));
    let ask = async |own: bool, all: bool| {
        let mut b = json!({"model": "moe-a", "messages": [{"role": "user", "content": content}]});
        if all {
            b["hey_read_all"] = true.into();
        }
        let mut r = h
            .http
            .post(format!("{}/v1/chat/completions", h.base))
            .json(&b);
        if own {
            r = r.header("x-hey-client", "desktop");
        }
        let r = r.send().await.unwrap();
        assert_eq!(r.status(), 200);
        let note = r.headers().contains_key("x-hey-warning");
        let sent = h.fake.last_body.lock().unwrap().clone();
        assert!(sent.get("hey_read_all").is_none());
        (note, sent["messages"].to_string())
    };
    let (note, sent) = ask(true, false).await;
    assert!(note && sent.contains("7731") && sent.len() < 4000, "{sent}");
    let whole = |x: &(bool, String)| !x.0 && x.1.len() > 9000;
    assert!(whole(&ask(true, true).await));
    assert!(whole(&ask(false, false).await));
    h.engine.settings.write().unwrap().quick_read = false;
    assert!(whole(&ask(true, false).await));
}

/// PLAN 47: agents of other apps change their tools and open new chats; their long rules are read once.
#[tokio::test]
async fn rules_of_other_apps_are_read_alone() {
    let h = start(|_| {}).await;
    // What the fake llama-server did, and the slot the chat asked for.
    let ask = async |tools: &[&str], rules: &str, user: &str, stream: bool| {
        let tool = |n: &&str| json!({"type": "function", "function": {"name": n, "parameters": {"type": "object", "properties": {}}}});
        let tools: Vec<_> = tools.iter().map(tool).collect();
        let mut body = json!({"model": "moe-a", "stream": stream, "tools": tools, "messages": [
            {"role": "system", "content": rules}, {"role": "user", "content": user}]});
        if user == "later" {
            body["messages"] = long_chat(rules);
        }
        let r = (h
            .http
            .post(format!("{}/v1/chat/completions", h.base))
            .json(&body))
        .send();
        let r = r.await.unwrap();
        assert_eq!(r.status(), 200);
        r.text().await.unwrap();
        let mut ev = h.fake.events.lock().unwrap();
        let steps: Vec<String> = (ev.drain(..))
            .filter(|x| x.starts_with("slot") || x.starts_with("read"))
            .collect();
        let slot = h.fake.last_body.lock().unwrap()["id_slot"].clone();
        (steps.join(", "), slot)
    };
    let none = (String::new(), json!(null));
    let long = "agent rules ".repeat(500);
    assert_eq!(ask(&["a"], "short", "hi", false).await, none);
    // One stop before the tools, one before the chat.
    let all = "read rules, slot save, read start, slot save";
    let first = ask(&["a"], &long, "hi", true).await;
    assert_eq!(first, (all.into(), json!(null)));
    assert_eq!(
        ask(&["b", "a"], &long, "hi", false).await,
        none,
        "once per load"
    );

    // The same chat after a load: llama-server has all of it in its own file.
    h.engine.unload_and_wait("moe-a").await.unwrap();
    assert_eq!(ask(&["b", "a"], &long, "hi", false).await, none);
    // A new chat, or other tools: the start comes back, in a slot that holds no chat.
    assert_eq!(
        ask(&["a"], &long, "new", true).await,
        ("slot restore".into(), json!(1))
    );
    h.engine.unload_and_wait("moe-a").await.unwrap();
    assert_eq!(
        ask(&["c", "a"], &long, "new", true).await,
        ("slot restore, read start, slot save".into(), json!(1))
    );

    // A code in the rules, new for each chat: the second chat finds the place, the third gets the start back.
    let rules = |code: &str| {
        format!(
            "{}<code {code}>{}",
            "same ".repeat(1000),
            "rest ".repeat(1000)
        )
    };
    let steps = async |code: &str| ask(&["a"], &rules(code), "hi", true).await.0;
    assert_eq!(steps("x1").await, all);
    assert_eq!(steps("y2").await, format!("read rules, slot save, {all}"));
    assert_eq!(steps("z3").await, format!("slot restore, {all}"));

    // PLAN 55: after a long chat a new one gets the rules from the disk, also without tools.
    let plain = "plain rules ".repeat(500);
    let first = ask(&[], &plain, "hi", true).await.0;
    assert_eq!(first, "read start, slot save");
    let new = ask(&[], &plain, "new", true).await;
    assert_eq!(new, none, "llama-server still has them");
    let back = ("slot restore".into(), json!(1));
    // Each time the long chat was used again, llama-server may have dropped them again.
    for _ in 0..2 {
        assert_eq!(ask(&[], &plain, "later", true).await, none);
        assert_eq!(ask(&[], &plain, "hi", true).await, back);
        assert_eq!(ask(&[], &plain, "hi", true).await, none, "a retry");
    }

    // Nothing of other apps on the disk: no file, and a read of its own after each load.
    h.engine.settings.write().unwrap().prompt_disk = false;
    h.engine.unload_and_wait("moe-a").await.unwrap();
    let read = ("read rules, read start".into(), json!(null));
    assert_eq!(ask(&["b", "a"], &long, "hi", false).await, read);
}

/// A model in the folder of another app: Hey lists it, gives the engine its path, and never deletes it.
#[tokio::test]
async fn model_of_another_app_is_listed_and_never_deleted() {
    let out = std::env::temp_dir().join(format!("hey-gw-out-{}", std::process::id()));
    let file = out.join("pub").join("repo").join("other-Q4.gguf");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(
        &file,
        hey_core::gguf::testutil::model("qwen3moe", 8, "tools"),
    )
    .unwrap();
    let h = start(|s| s.more_models_dir = Some(out.to_string_lossy().into())).await;
    let (_, v) = h.get("/v1/models").await;
    let list = v["data"].as_array().unwrap();
    let m = list.iter().find(|m| m["id"] == "other-Q4").unwrap();
    assert_eq!(m["from"], "Other folder");
    assert!(list.iter().find(|m| m["id"] == "moe-a").unwrap()["from"].is_null());
    let preset = h.engine.preset_text();
    assert!(
        preset.contains(&format!("model = {}\n", file.display())),
        "{preset}"
    );
    let (st, _, v) = h
        .post(
            "/hey/models/delete",
            json!({"id": "other-Q4", "permanent": true}),
        )
        .await;
    assert_eq!(st, 409);
    assert_err(&v, "delete_refused");
    assert!(file.exists());
    let _ = std::fs::remove_dir_all(out);
}

#[tokio::test]
async fn a_model_too_big_for_the_card_asks_and_each_answer_is_applied() {
    let h = start(|_| {}).await;
    let body = |gpu: Option<&str>| {
        let mut b = json!({"model": "moe-a", "messages": [{"role": "user", "content": "hi"}]});
        if let Some(g) = gpu {
            b["hey_gpu"] = g.into();
        }
        b
    };
    let off = || h.engine.no_card.lock().unwrap().contains("moe-a");
    let preset = || std::fs::read_to_string(&h.engine.preset_path).unwrap();

    // No card: the field does nothing.
    assert_eq!(
        h.post("/v1/chat/completions", body(Some("ask"))).await.0,
        200
    );
    assert_eq!(
        h.post("/v1/chat/completions", body(Some("off"))).await.0,
        200
    );
    assert!(!off());

    // A card with much room: no question.
    *h.engine.gpu.lock().unwrap() = Some(("Big card".into(), 64 << 30));
    assert_eq!(
        h.post("/v1/chat/completions", body(Some("ask"))).await.0,
        200
    );

    // A card with no room: the app's chat gets the question; a request with no field does not.
    *h.engine.gpu.lock().unwrap() = Some(("Small card".into(), 1 << 30));
    let (st, _, v) = h.post("/v1/chat/completions", body(Some("ask"))).await;
    assert_eq!(
        (st, v["error"]["code"].as_str()),
        (409, Some("card_too_small")),
        "{v}"
    );
    assert_eq!(h.post("/v1/chat/completions", body(None)).await.0, 200);
    assert!(!off());

    // Run without GPU: this model alone leaves the card, with a reload.
    assert_eq!(
        h.post("/v1/chat/completions", body(Some("off"))).await.0,
        200
    );
    assert!(off());
    let p = preset();
    let part = &p[p.find("[moe-a]").unwrap()..];
    let part = &part[..part[1..].find("\n[").map_or(part.len(), |i| i + 1)];
    assert!(part.contains("device = none"), "{part}");
    assert_eq!(p.matches("device = none").count(), 1, "{p}");
    assert!(
        h.fake.events().iter().any(|x| x == "unload moe-a"),
        "{:?}",
        h.fake.events()
    );

    // A request with no field does not move a loaded model back. A new chat asks again.
    assert_eq!(h.post("/v1/chat/completions", body(None)).await.0, 200);
    assert!(off());
    let st = h.post("/v1/chat/completions", body(Some("ask"))).await.0;
    assert_eq!(st, 409);
    assert!(off());

    // Run anyway (another chat): back on the card.
    assert_eq!(
        h.post("/v1/chat/completions", body(Some("on"))).await.0,
        200
    );
    assert!(!off());
    assert!(!preset().contains("device = none"));

    // A model that fits needs no choice: "ask" brings it back to the card.
    let st = h.post("/v1/chat/completions", body(Some("off"))).await.0;
    assert_eq!(st, 200);
    *h.engine.gpu.lock().unwrap() = Some(("Big card".into(), 64 << 30));
    let st = h.post("/v1/chat/completions", body(Some("ask"))).await.0;
    assert_eq!(st, 200);
    assert!(!off());

    // A model that is not loaded goes back to the card for a request with no field.
    let st = h.post("/v1/chat/completions", body(Some("off"))).await.0;
    assert_eq!(st, 200);
    assert_eq!(h.post("/hey/unload", json!({})).await.0, 200);
    assert_eq!(h.post("/v1/chat/completions", body(None)).await.0, 200);
    assert!(!off());
    // The field never reaches llama-server.
    assert!(h.fake.last_body.lock().unwrap().get("hey_gpu").is_none());
}

/// An empty think block at the start of an answer never reaches an app: stream or not, model loaded or not.
#[tokio::test]
async fn no_think_tags_at_the_start_of_an_answer() {
    let h = start(|s| {
        let dir = std::path::PathBuf::from(s.models_dir.as_ref().unwrap());
        let b = hey_core::gguf::testutil::model("qwen35moe", 8, "enable_thinking");
        std::fs::write(dir.join("thinker.gguf"), b).unwrap();
    })
    .await;
    let ask = async |stream: bool, format: &str| {
        let b = json!({"model": "thinker", "stream": stream, "reasoning_format": format,
            "messages": [{"role": "user", "content": "THINKTAG"}]});
        let r = h.http.post(format!("{}/v1/chat/completions", h.base));
        r.json(&b).send().await.unwrap().text().await.unwrap()
    };
    for stream in [true, false] {
        h.set_loaded("moe-a"); // the first request loads the model
        for _ in 0..2 {
            let t = ask(stream, "auto").await;
            assert!(t.contains("Hi") && !t.contains("think>"), "{t}");
            assert_eq!(t.contains("[DONE]"), stream, "{t}");
        }
        // An app that asks for the tags gets them.
        assert!(ask(stream, "none").await.contains("</think>"));
    }
}
