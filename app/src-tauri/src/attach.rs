//! Attachments (PLAN 8.3, 25): the window sends the file bytes raw, with the file name in a header.
use hey::attach;
use serde_json::{Value, json};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use tauri::{Emitter, WebviewWindow};

/// The user stopped the reading of a scanned PDF. shortcut: one for both windows, both can read at the same time but one Stop ends both.
static STOP: AtomicBool = AtomicBool::new(false);

/// Returns `{kind: "text"|"image", content}`: the text block or the image link for the message.
/// With the header `ocr`, an image gives the text in it (the chat model cannot see).
/// Async, so a big PDF does not block the window's main thread.
#[tauri::command]
pub async fn attach(win: WebviewWindow, request: tauri::ipc::Request<'_>) -> Result<Value, String> {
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
        let text = tokio::task::spawn_blocking(move || {
            let maths = hey::engine::downloads::formulas_ready();
            crate::ocr::read(&hey_core::paths::ocr_dir(), maths.as_deref(), &b)
        })
        .await
        .map_err(|_| "Cannot read the text of the image.".to_string())?
        .map_err(|e| format!("{name}: {e}"))?;
        return Ok(
            json!({"kind": "text", "content": attach::block(&format!("{name} (text read from this image)"), &text), "ocr": text}),
        );
    }
    if name.to_ascii_lowercase().ends_with(".pdf") {
        let b = b.clone();
        return tokio::task::spawn_blocking(move || pdf(&win, &name, &b))
            .await
            .map_err(|_| "Cannot read the text of the PDF.".to_string())?;
    }
    Ok(if attach::is_image(&name) {
        json!({"kind": "image", "content": attach::save_image(&name, b)?})
    } else {
        json!({"kind": "text", "content": attach::block(&name, &attach::text_of(&name, b)?)})
    })
}

/// The text of a PDF; for a scan the text on its pages (PLAN 65). The window gets `hey://attach-page` {page, pages}.
fn pdf(win: &WebviewWindow, name: &str, b: &[u8]) -> Result<Value, String> {
    let own = attach::text_of(name, b);
    let text = own.as_deref().unwrap_or("");
    let scan = (b.len() <= attach::MAX_FILE)
        .then(|| crate::pdf::open(b).ok())
        .flatten()
        .filter(|d| d.PageCount().is_ok_and(|n| crate::pdf::is_scan(text, n, b)));
    let plain = |t: &str| json!({"kind": "text", "content": attach::block(name, t)});
    let Some(doc) = scan else {
        return own.map(|t| plain(&t));
    };
    STOP.store(false, Relaxed);
    let maths = hey::engine::downloads::formulas_ready();
    let dir = hey_core::paths::ocr_dir();
    let r = crate::pdf::read(&doc, &dir, maths.as_deref(), |page, pages| {
        let _ = win.emit_to(
            win.label(),
            "hey://attach-page",
            json!({"page": page, "pages": pages}),
        );
        !STOP.load(Relaxed)
    });
    match r {
        Ok(mut p) => {
            // The little text of the file itself never gets lost: it can be from a page that was not read.
            if !text.trim().is_empty() {
                p.text += &format!("Text in the file:\n{}\n", text.trim());
            }
            let part = p.read < p.total;
            let which = if part {
                format!(
                    "text read from the scanned pages 1 to {} of {}",
                    p.read, p.total
                )
            } else {
                "text read from the scanned pages".into()
            };
            let note = part.then(|| {
                format!(
                    "{name}: only the first {} of {} pages were read.",
                    p.read, p.total
                )
            });
            Ok(
                json!({"kind": "text", "content": attach::block(&format!("{name} ({which})"), &p.text), "ocr": p.text.trim_end(), "note": note}),
            )
        }
        // The little text the file has is better than nothing.
        Err(_) if !text.is_empty() => Ok(plain(text)),
        Err(e) => Err(format!("{name}: {e}")),
    }
}

/// Stops the reading of a scanned PDF after the page it is on. The pages so far are attached.
#[tauri::command]
pub fn attach_stop() {
    STOP.store(true, Relaxed);
}

/// Is the formula reader downloaded (PLAN 64)?
#[tauri::command]
pub fn formulas_ready() -> bool {
    hey::engine::downloads::formulas_ready().is_some()
}

/// Is the search by meaning downloaded (PLAN 66)?
#[tauri::command]
pub fn search_ready() -> bool {
    hey::engine::downloads::search_ready()
}
