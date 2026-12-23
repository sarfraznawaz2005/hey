//! RAM check (PLAN 6.5). Own test binary: it sets a process-wide fake free-RAM value.
mod common;
use common::*;
use serde_json::json;

#[tokio::test]
async fn not_enough_ram_returns_507_with_numbers() {
    // SAFETY: only test in this binary.
    unsafe { std::env::set_var("HEY_FAKE_FREE_RAM_MB", "1") };
    let h = start(|_| {}).await;
    let (st, _, v) = h
        .post("/v1/chat/completions", chat("moe-a", json!({})))
        .await;
    assert_eq!(st, 507);
    assert_err(&v, "insufficient_memory");
    let m = v["error"]["message"].as_str().unwrap();
    assert!(
        m.contains("needs about 0.5 GB free RAM, 0.0 GB free"),
        "{m}"
    );
    assert!(h.fake.events().is_empty(), "nothing was loaded");

    // The desktop "Load anyway" button: one request skips the check, and the field is not sent on.
    let (st, _, _) = h
        .post(
            "/v1/chat/completions",
            chat("moe-a", json!({"hey_load_anyway": true})),
        )
        .await;
    assert_eq!(st, 200);
    assert!(
        h.fake
            .last_body
            .lock()
            .unwrap()
            .get("hey_load_anyway")
            .is_none()
    );

    // Pictures: the image model needs its file size + 1 GB; with 0 GB free the answer says so.
    let (st, _, v) = h
        .post("/v1/images/generations", json!({"prompt": "a red fox"}))
        .await;
    assert_eq!(st, 507);
    assert_err(&v, "insufficient_memory");
    let m = v["error"]["message"].as_str().unwrap();
    assert!(
        m.contains("Image model 'sd_turbo-q8.gguf' needs about 1.0 GB free RAM, 0.0 GB free"),
        "{m}"
    );
    // A chat model that needs the RAM stops a loaded image model first (PLAN 15.2).
    let (st, _, _) = h
        .post(
            "/v1/images/generations",
            json!({"prompt": "a red fox", "hey_load_anyway": true}),
        )
        .await;
    assert_eq!(st, 200);
    assert!(h.engine.images.loaded().await.is_some());
    let (st, _, _) = h
        .post("/v1/chat/completions", chat("moe-b", json!({})))
        .await;
    assert_eq!(st, 507);
    assert!(
        h.engine.images.loaded().await.is_none(),
        "the image model was stopped to make room"
    );

    let h = start(|s| s.load_anyway = true).await;
    assert_eq!(
        h.post("/v1/chat/completions", chat("moe-a", json!({})))
            .await
            .0,
        200
    );
}
