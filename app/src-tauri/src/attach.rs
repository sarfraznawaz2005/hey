//! Attachments (PLAN 8.3, 25): the window sends the file bytes raw, with the file name in a header.
use hey::attach;
use serde_json::{Value, json};

/// Returns `{kind: "text"|"image", content}`: the text block or the image link for the message.
/// With the header `ocr`, an image gives the text in it (the chat model cannot see).
/// Async, so a big PDF does not block the window's main thread.
#[tauri::command]
pub async fn attach(request: tauri::ipc::Request<'_>) -> Result<Value, String> {
    let tauri::ipc::InvokeBody::Raw(b) = request.body() else {
        return Err("The file did not arrive as bytes.".into());
    };
    let name = request
        .headers()
        .get("name")
        .and_then(|v| v.to_str().ok())
        .map(hey::cli::web::percent_decode)
        .unwrap_or_default();
    // The name is shown to the model; only its last part, never a folder path.
    let name = name
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or("file")
        .to_string();
    if attach::is_image(&name) && request.headers().contains_key("ocr") {
        if b.len() > attach::MAX_FILE {
            return Err(format!("{name} is larger than 20 MB."));
        }
        let b = b.clone();
        let text =
            tokio::task::spawn_blocking(move || crate::ocr::read(&hey_core::paths::ocr_dir(), &b))
                .await
                .map_err(|_| "Cannot read the text of the image.".to_string())?
                .map_err(|e| format!("{name}: {e}"))?;
        return Ok(
            json!({"kind": "text", "content": attach::block(&format!("{name} (text read from this image)"), &text), "ocr": text}),
        );
    }
    Ok(if attach::is_image(&name) {
        json!({"kind": "image", "content": attach::save_image(&name, b)?})
    } else {
        json!({"kind": "text", "content": attach::block(&name, &attach::text_of(&name, b)?)})
    })
}
