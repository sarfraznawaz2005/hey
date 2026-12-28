//! Pictures (PLAN 15.2, TASK-064/066/070): the engine in front of a fake sd-server.
mod common;
use common::*;
use serde_json::{Value, json};
use std::time::Duration;

async fn wait_done(h: &Harness, id: &str) -> Value {
    for _ in 0..100 {
        let (_, v) = h.get(&format!("/hey/images/{id}")).await;
        if ["completed", "failed", "cancelled"].contains(&v["status"].as_str().unwrap_or("")) {
            return v;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("the picture job did not end");
}

#[tokio::test]
async fn openai_generations_give_png_and_save_the_file() {
    let h = start(|s| s.image_seed = Some(42)).await;
    let (st, _, v) = h
        .post(
            "/v1/images/generations",
            json!({"model": "dall-e-3", "prompt": "a red fox", "size": "512x768", "n": 2}),
        )
        .await;
    assert_eq!(st, 200, "{v}");
    let data = v["data"].as_array().unwrap();
    assert_eq!(data.len(), 2);
    let png = hey::attach::unbase64(data[0]["b64_json"].as_str().unwrap()).unwrap();
    assert_eq!(&png[..4], b"\x89PNG");
    assert_eq!(v["hey"]["seed"], 42);
    // What sd-server got: the SD-Turbo recipe values and the size.
    let body = h.sd.bodies.lock().unwrap()[0].clone();
    assert_eq!(
        (
            body["width"].as_u64(),
            body["height"].as_u64(),
            body["batch_count"].as_u64()
        ),
        (Some(512), Some(768), Some(2))
    );
    assert_eq!(body["sample_params"]["sample_steps"], 1);
    assert_eq!(body["seed"], 42);
    let saved: Vec<_> = std::fs::read_dir(h.dir.join("pictures"))
        .unwrap()
        .flatten()
        .map(|f| f.file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(saved.len(), 2, "{saved:?}");
    assert!(
        saved.iter().all(|f| f.contains("-a-red-fox-42-")),
        "{saved:?}"
    );

    // response_format url: a link the engine serves.
    let (_, _, v) = h
        .post(
            "/v1/images/generations",
            json!({"prompt": "a red fox", "response_format": "url"}),
        )
        .await;
    let url = v["data"][0]["url"].as_str().unwrap();
    let r = reqwest::get(url).await.unwrap();
    assert_eq!(r.headers()["content-type"], "image/png");
    assert_eq!(&r.bytes().await.unwrap()[..4], b"\x89PNG");
    assert_eq!(
        h.get("/hey/images/file/..%5Csettings.json").await.0,
        404,
        "no paths outside the pictures folder"
    );

    // GET /v1/models lists the image model with type image.
    let (_, m) = h.get("/v1/models").await;
    let img: Vec<&Value> = m["data"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|x| x["type"] == "image")
        .collect();
    assert_eq!(img.len(), 1);
    assert_eq!(img[0]["id"], "sd_turbo-q8.gguf");
}

#[tokio::test]
async fn each_image_error_has_its_code() {
    let h = start(|_| {}).await;
    let cases = [
        (
            json!({"prompt": "x", "size": "500x500"}),
            400,
            "invalid_size",
        ),
        (
            json!({"prompt": "x", "size": "2048x2048"}),
            400,
            "invalid_size",
        ),
        (json!({"prompt": ""}), 400, "invalid_value"),
        (json!({"prompt": "x", "n": 5}), 400, "invalid_value"),
        (json!({"prompt": "x", "steps": 0}), 400, "invalid_value"),
        (
            json!({"prompt": "x", "response_format": "png"}),
            400,
            "invalid_value",
        ),
        (
            json!({"prompt": "x", "model": "sdxl-lightning"}),
            404,
            "image_model_not_installed",
        ),
    ];
    for (body, st, code) in cases {
        let (got, _, v) = h.post("/v1/images/generations", body.clone()).await;
        assert_eq!(
            (got, v["error"]["code"].as_str()),
            (st, Some(code)),
            "{body}"
        );
    }
    // No image model at all.
    std::fs::remove_file(h.dir.join("img").join("sd_turbo-q8.gguf")).unwrap();
    let (st, _, v) = h
        .post("/v1/images/generations", json!({"prompt": "x"}))
        .await;
    assert_eq!(
        (st, v["error"]["code"].as_str()),
        (404, Some("image_model_not_installed"))
    );
    assert!(
        v["error"]["message"]
            .as_str()
            .unwrap()
            .contains("Models page")
    );
}

#[tokio::test]
async fn a_job_shows_progress_and_cancel_stops_it() {
    let h = start(|_| {}).await;
    h.sd.slow.store(true, std::sync::atomic::Ordering::SeqCst);
    let (st, _, v) = h
        .post("/hey/images", json!({"prompt": "a castle", "seed": 3}))
        .await;
    assert_eq!(st, 202);
    let id = v["id"].as_str().unwrap().to_string();
    tokio::time::sleep(Duration::from_millis(800)).await;
    let (_, j) = h.get(&format!("/hey/images/{id}")).await;
    assert_eq!(j["status"], "generating");
    assert_eq!(j["progress"]["unit"], "steps");
    assert_eq!(j["ask"]["seed"], 3);
    assert!(
        h.engine.gate.state.lock().unwrap().busy(),
        "a picture counts as busy, so idle unload waits"
    );
    assert_eq!(
        h.post(&format!("/hey/images/{id}/cancel"), json!({}))
            .await
            .0,
        200
    );
    let j = wait_done(&h, &id).await;
    assert_eq!(j["status"], "cancelled");
    assert!(!h.engine.gate.state.lock().unwrap().busy());
    assert_eq!(h.get("/hey/images/nope").await.0, 404);
}

#[tokio::test]
async fn the_image_model_stops_when_idle() {
    let h = start(|_| {}).await;
    let (_, _, v) = h.post("/hey/images", json!({"prompt": "a cat"})).await;
    let j = wait_done(&h, v["id"].as_str().unwrap()).await;
    assert_eq!(j["status"], "completed");
    assert_eq!(j["files"].as_array().unwrap().len(), 1);
    assert_eq!(
        h.engine.images.loaded().await.as_deref(),
        Some("sd_turbo-q8.gguf")
    );
    // The idle rule (PLAN 6.3) with a 1 s idle time: the same loop `hey serve` runs.
    unsafe { std::env::set_var("HEY_IDLE_SECS", "1") };
    tokio::spawn(hey::engine::idle_loop(h.engine.clone(), false));
    for _ in 0..50 {
        if h.engine.images.loaded().await.is_none() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    panic!("the image model did not stop after the idle time");
}

#[tokio::test]
async fn a_picture_that_fails_on_the_card_is_made_again_on_the_processor() {
    use std::sync::atomic::Ordering::SeqCst;
    let h = start(|_| {}).await;
    h.engine.images.fake_card.store(true, SeqCst);
    h.sd.fail_first.store(true, SeqCst);
    let (st, _, v) = h.post("/hey/images", json!({"prompt": "a cat"})).await;
    assert_eq!(st, 202, "{v}");
    // A dead sd-server is forgotten at once (status and idle checks do that); the retry must still come.
    h.engine.images.stop().await;
    // The client keeps the first job id; the second sd-server job gives the picture.
    let j = wait_done(&h, v["id"].as_str().unwrap()).await;
    assert_eq!(j["status"], "completed", "{j}");
    assert_eq!(j["files"].as_array().unwrap().len(), 1);
    assert_eq!(h.sd.bodies.lock().unwrap().len(), 2);

    // The card stays off after that: the next failure is a failure, with no third try.
    h.sd.jobs.lock().unwrap().clear();
    h.sd.bodies.lock().unwrap().clear();
    let (_, _, v) = h.post("/hey/images", json!({"prompt": "a dog"})).await;
    let j = wait_done(&h, v["id"].as_str().unwrap()).await;
    assert_eq!(j["status"], "failed", "{j}");
    assert_eq!(h.sd.bodies.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn the_image_model_leaves_the_card_before_a_chat_model_loads() {
    use std::sync::atomic::Ordering::SeqCst;
    let h = start(|_| {}).await;
    let chat = || {
        h.post(
            "/v1/chat/completions",
            json!({"model": "moe-b", "messages": [{"role": "user", "content": "hi"}]}),
        )
    };
    let picture = || async {
        let (_, _, v) = h.post("/hey/images", json!({"prompt": "a cat"})).await;
        wait_done(&h, v["id"].as_str().unwrap()).await;
    };
    // On the processor it stays loaded.
    picture().await;
    assert_eq!(chat().await.0, 200);
    assert!(h.engine.images.loaded().await.is_some());
    // On the card it goes, so the chat model gets the whole card.
    h.engine.images.stop().await;
    h.engine.images.fake_card.store(true, SeqCst);
    picture().await;
    assert!(h.engine.images.on_card().await);
    // The chat model runs on the processor (chat switch off): the picture model keeps the card.
    assert_eq!(chat().await.0, 200);
    assert!(h.engine.images.loaded().await.is_some());
    // The chat model goes on the card too: the picture model leaves first.
    *h.engine.gpu.lock().unwrap() = Some(("Card".into(), 64 << 30));
    let (st, _, v) = h
        .post(
            "/v1/chat/completions",
            json!({"model": "moe-a", "messages": [{"role": "user", "content": "hi"}]}),
        )
        .await;
    assert_eq!(st, 200, "{v}");
    assert!(h.engine.images.loaded().await.is_none());
}
