//! Own test binary: it deletes files that the tests in gateway.rs use.
mod common;
use common::*;
use serde_json::json;

/// The button in Settings: shows the size, deletes the files, and waits for nothing that runs.
#[tokio::test]
async fn read_texts_can_be_deleted() {
    let h = start(|_| {}).await;
    h.set_loaded("moe-a");
    let f = hey::engine::prefix::dir().join("own-test.bin");
    std::fs::create_dir_all(f.parent().unwrap()).unwrap();
    std::fs::write(&f, vec![1; 5000]).unwrap();
    let log = hey_core::paths::logs_dir().join("own-test.log");
    std::fs::create_dir_all(log.parent().unwrap()).unwrap();
    std::fs::write(&log, "x").unwrap();
    let url = format!("{}/hey/read-texts", h.base);
    let v: serde_json::Value = h.http.get(&url).send().await.unwrap().json().await.unwrap();
    assert!(v["bytes"].as_u64() >= Some(5000), "{v}");

    let ticket = h.engine.gate.try_enter("moe-a").unwrap();
    let (code, _, v) = h.post("/hey/read-texts/delete", json!({})).await;
    assert_eq!((code, &v["error"]["code"]), (409, &json!("busy")));
    assert!(f.exists());
    drop(ticket);

    let (code, _, _) = h.post("/hey/read-texts/delete", json!({})).await;
    assert_eq!((code, f.exists()), (200, false));
    assert!(!log.exists());
    assert!(h.engine.loaded().await.is_empty());
}
