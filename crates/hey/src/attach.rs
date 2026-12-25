//! Attachments (PLAN 8.3, 25): text out of files for any model, and images for vision models.
//! An image is saved in `<data>\attachments` and the message holds `![name](hey-attachment:<file>)`.
//! The engine turns that link into image data just before it calls llama (`expand`), so the CLI,
//! the desktop, regenerate and `-C` all send images the same way.
use serde_json::{Value, json};
use std::io::Read;
use std::path::{Path, PathBuf};

/// Larger files are refused: their text would not fit any context on this PC anyway.
pub const MAX_FILE: usize = 20 * 1024 * 1024;
const IMAGES: &[(&str, &str)] = &[
    ("png", "image/png"),
    ("jpg", "image/jpeg"),
    ("jpeg", "image/jpeg"),
    ("webp", "image/webp"),
    ("gif", "image/gif"),
    ("bmp", "image/bmp"),
];
const LINK: &str = "](hey-attachment:";

fn ext(name: &str) -> String {
    name.rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default()
}

fn mime(name: &str) -> Option<&'static str> {
    let e = ext(name);
    IMAGES.iter().find(|(x, _)| *x == e).map(|(_, m)| *m)
}

pub fn is_image(name: &str) -> bool {
    mime(name).is_some()
}

pub fn dir() -> PathBuf {
    hey_core::paths::data_dir().join("attachments")
}

/// The text a model gets for one file, with the file name.
pub fn block(name: &str, text: &str) -> String {
    format!("File {name}:\n```\n{}\n```", text.trim_end())
}

/// Text from a file's bytes: pdf, docx, or plain text (UTF-8 or UTF-16 with a BOM).
pub fn text_of(name: &str, b: &[u8]) -> Result<String, String> {
    if b.len() > MAX_FILE {
        return Err(format!("{name} is larger than 20 MB."));
    }
    match ext(name).as_str() {
        "pdf" => {
            // Some programs fill the file with zeros after its end; pdf-extract looks for the end only in the last bytes.
            let end = b.windows(5).rposition(|w| w == b"%%EOF");
            let b = end.map_or(b, |i| &b[..i + 5]);
            // pdf-extract can panic on broken files; a panic must not end the engine or the app.
            let r = std::panic::catch_unwind(|| pdf_extract::extract_text_from_mem(b));
            match r {
                Ok(Ok(t)) if !t.trim().is_empty() => Ok(t.trim().to_string()),
                Ok(Ok(_)) => Err(format!("{name} has no text (maybe scanned pages).")),
                _ => Err(format!("Cannot read the text of {name}.")),
            }
        }
        "docx" => docx(b).ok_or_else(|| format!("Cannot read the text of {name}.")),
        _ => {
            if let Some(u) = b.strip_prefix(&[0xFF, 0xFE]) {
                let w: Vec<u16> = u
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|c| u16::from_le_bytes(*c))
                    .collect();
                return Ok(String::from_utf16_lossy(&w));
            }
            let b = b.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(b);
            if b[..b.len().min(8000)].contains(&0) {
                return Err(format!("{name} is not a text file."));
            }
            Ok(String::from_utf8_lossy(b).into_owned())
        }
    }
}

/// The text of `word/document.xml` inside a .docx (a zip file).
fn docx(b: &[u8]) -> Option<String> {
    let xml = unzip(b, "word/document.xml")?;
    let xml = String::from_utf8_lossy(&xml);
    let mut out = String::new();
    let mut rest = &xml[..];
    while let Some(a) = rest.find('<') {
        out.push_str(&super::cli::web::entities(&rest[..a]));
        let end = rest[a..].find('>')? + a;
        let tag = &rest[a + 1..end];
        if tag == "/w:p" || tag.starts_with("w:br") {
            out.push('\n');
        } else if tag.starts_with("w:tab") && !tag.starts_with("w:tabs") {
            out.push('\t');
        }
        rest = &rest[end + 1..];
    }
    let t = out.trim().to_string();
    (!t.is_empty()).then_some(t)
}

/// One file out of a zip, by the central directory. Stored and deflated files only.
fn unzip(b: &[u8], want: &str) -> Option<Vec<u8>> {
    let u16_at = |i: usize| Some(u16::from_le_bytes(b.get(i..i + 2)?.try_into().ok()?) as usize);
    let u32_at = |i: usize| Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?) as usize);
    let eocd = (0..b.len().saturating_sub(21))
        .rev()
        .find(|&i| b[i..].starts_with(&[0x50, 0x4b, 5, 6]))?;
    let (count, mut p) = (u16_at(eocd + 10)?, u32_at(eocd + 16)?);
    for _ in 0..count {
        if !b.get(p..)?.starts_with(&[0x50, 0x4b, 1, 2]) {
            return None;
        }
        let (method, size, nlen) = (u16_at(p + 10)?, u32_at(p + 20)?, u16_at(p + 28)?);
        let (elen, clen, local) = (u16_at(p + 30)?, u16_at(p + 32)?, u32_at(p + 42)?);
        if b.get(p + 46..p + 46 + nlen)? == want.as_bytes() {
            let start = local + 30 + u16_at(local + 26)? + u16_at(local + 28)?;
            let data = b.get(start..start + size)?;
            return match method {
                0 => Some(data.to_vec()),
                8 => {
                    let mut out = Vec::new();
                    flate2::read::DeflateDecoder::new(data)
                        .take(MAX_FILE as u64 * 5)
                        .read_to_end(&mut out)
                        .ok()?;
                    Some(out)
                }
                _ => None,
            };
        }
        p += 46 + nlen + elen + clen;
    }
    None
}

/// Saves an image in the attachments folder and returns the link for the message.
pub fn save_image(name: &str, b: &[u8]) -> Result<String, String> {
    save_in(&dir(), name, b)
}

fn save_in(d: &Path, name: &str, b: &[u8]) -> Result<String, String> {
    if b.len() > MAX_FILE {
        return Err(format!("{name} is larger than 20 MB."));
    }
    if !is_image(name) {
        return Err(format!(
            "{name} is not an image (png, jpg, webp, gif, bmp)."
        ));
    }
    let mut id = [0u8; 8];
    getrandom::fill(&mut id).map_err(|e| e.to_string())?;
    let file = format!(
        "{}.{}",
        id.iter().map(|x| format!("{x:02x}")).collect::<String>(),
        ext(name)
    );
    std::fs::create_dir_all(d)
        .and_then(|_| std::fs::write(d.join(&file), b))
        .map_err(|e| format!("Cannot save {name}: {e}"))?;
    let shown: String = name
        .chars()
        .filter(|c| !matches!(c, '[' | ']' | '\n'))
        .collect();
    Ok(format!("![{shown}]({}{file})", &LINK[2..]))
}

/// Deletes a picture whose last message is gone.
pub fn forget(file: &str) {
    let _ = std::fs::remove_file(dir().join(file));
}

/// Deletes pictures that no message links: attached but never sent, or left by an older Hey. A new file stays a
/// day, because its message may not be saved yet.
pub fn sweep(used: &std::collections::HashSet<String>) {
    sweep_in(&dir(), used, std::time::Duration::from_secs(86_400));
}

fn sweep_in(d: &Path, used: &std::collections::HashSet<String>, age: std::time::Duration) {
    for f in std::fs::read_dir(d).into_iter().flatten().flatten() {
        let old = f
            .metadata()
            .and_then(|m| m.modified())
            .is_ok_and(|t| t.elapsed().is_ok_and(|e| e >= age));
        if old && !used.contains(&*f.file_name().to_string_lossy()) {
            let _ = std::fs::remove_file(f.path());
        }
    }
}

/// Turns `![name](hey-attachment:file)` links in user messages into image parts with data URLs.
/// Messages without links are not changed.
pub fn expand(messages: &mut Value) -> Result<(), String> {
    expand_in(&dir(), messages)
}

fn expand_in(d: &Path, messages: &mut Value) -> Result<(), String> {
    let newest = messages
        .as_array()
        .and_then(|a| a.iter().rposition(|m| m["role"] == "user"));
    for (i, m) in messages.as_array_mut().into_iter().flatten().enumerate() {
        let Some(text) = m
            .get("content")
            .and_then(Value::as_str)
            .filter(|t| t.contains(LINK))
        else {
            continue;
        };
        let mut parts = Vec::new();
        let mut rest = text;
        while let Some(l) = rest.find(LINK) {
            let open = rest[..l]
                .rfind("![")
                .filter(|o| !rest[*o..l].contains('\n'));
            let close = rest[l..].find(')').map(|c| c + l);
            let (Some(o), Some(c)) = (open, close) else {
                break;
            };
            let file = &rest[l + LINK.len()..c];
            let ok = !file.is_empty()
                && file
                    .chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || ch == '.')
                && !file.contains("..");
            let bytes = ok.then(|| std::fs::read(d.join(file)).ok()).flatten();
            let (Some(bytes), Some(mime)) = (bytes, mime(file)) else {
                // An old picture that is gone (a chat from a backup) must not stop the whole chat.
                if ok && Some(i) != newest {
                    parts.push(json!({"type": "text", "text": format!("{}[a picture that is no longer on this PC]", &rest[..o])}));
                    rest = &rest[c + 1..];
                    continue;
                }
                return Err(format!(
                    "The attached image {file} is missing in {}.",
                    d.display()
                ));
            };
            if !rest[..o].trim().is_empty() {
                parts.push(json!({"type": "text", "text": rest[..o].trim()}));
            }
            parts.push(json!({"type": "image_url", "image_url": {"url": format!("data:{mime};base64,{}", base64(&bytes))}}));
            rest = &rest[c + 1..];
        }
        if !rest.trim().is_empty() {
            parts.push(json!({"type": "text", "text": rest.trim()}));
        }
        m["content"] = parts.into();
    }
    Ok(())
}

pub fn base64(b: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::with_capacity(b.len().div_ceil(3) * 4);
    for c in b.chunks(3) {
        let n = (c[0] as u32) << 16
            | (*c.get(1).unwrap_or(&0) as u32) << 8
            | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            s.push(if i <= c.len() {
                A[(n >> (18 - 6 * i) & 63) as usize] as char
            } else {
                '='
            });
        }
    }
    s
}

/// Standard base64 (padding optional, whitespace skipped). None = not base64.
pub fn unbase64(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len() / 4 * 3);
    let (mut acc, mut bits) = (0u32, 0);
    for c in s.bytes().filter(|c| !c.is_ascii_whitespace() && *c != b'=') {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        acc = acc << 6 | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Some(out)
}

/// Small test files, also for the end-to-end tests in `tests\`.
#[doc(hidden)]
pub mod testdata {
    use std::io::Write;

    /// A zip with one deflated file, enough for a .docx test.
    pub fn zip(name: &str, data: &[u8]) -> Vec<u8> {
        let mut e = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
        e.write_all(data).unwrap();
        let c = e.finish().unwrap();
        let n = name.len() as u16;
        let mut z = Vec::new();
        z.extend([0x50, 0x4b, 3, 4, 20, 0, 0, 0, 8, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        z.extend((c.len() as u32).to_le_bytes());
        z.extend((data.len() as u32).to_le_bytes());
        z.extend(n.to_le_bytes());
        z.extend([0, 0]);
        z.extend(name.as_bytes());
        z.extend(&c);
        let cd = z.len() as u32;
        z.extend([
            0x50, 0x4b, 1, 2, 20, 0, 20, 0, 0, 0, 8, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        ]);
        z.extend((c.len() as u32).to_le_bytes());
        z.extend((data.len() as u32).to_le_bytes());
        z.extend(n.to_le_bytes());
        z.extend([0; 12]);
        z.extend(0u32.to_le_bytes());
        z.extend(name.as_bytes());
        let cdlen = z.len() as u32 - cd;
        z.extend([0x50, 0x4b, 5, 6, 0, 0, 0, 0, 1, 0, 1, 0]);
        z.extend(cdlen.to_le_bytes());
        z.extend(cd.to_le_bytes());
        z.extend([0, 0]);
        z
    }

    /// A one-page PDF with the text "Hello PDF world".
    pub fn pdf() -> Vec<u8> {
        let stream = "BT /F1 24 Tf 72 700 Td (Hello PDF world) Tj ET";
        let objs = [
            "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into(),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>".into(),
            format!("<< /Length {} >>\nstream\n{stream}\nendstream", stream.len()),
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".into(),
        ];
        let mut out = String::from("%PDF-1.4\n");
        let mut offs = vec![];
        for (i, o) in objs.iter().enumerate() {
            offs.push(out.len());
            out += &format!("{} 0 obj\n{o}\nendobj\n", i + 1);
        }
        let x = out.len();
        out += &format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1);
        for o in offs {
            out += &format!("{o:010} 00000 n \n");
        }
        out += &format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{x}\n%%EOF\n",
            objs.len() + 1
        );
        out.into_bytes()
    }
}

#[cfg(test)]
mod tests {
    use super::testdata::{pdf, zip};
    use super::*;

    #[test]
    fn sweep_keeps_linked_and_new_pictures_and_a_lost_old_one_does_not_stop_the_chat() {
        let d = std::env::temp_dir().join(format!("hey-sweep-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        for f in ["aa.png", "bb.png"] {
            std::fs::write(d.join(f), "x").unwrap();
        }
        let used = ["aa.png".to_string()].into();
        sweep_in(&d, &used, std::time::Duration::from_secs(60));
        assert!(d.join("bb.png").exists());
        sweep_in(&d, &used, std::time::Duration::ZERO);
        assert!(d.join("aa.png").exists() && !d.join("bb.png").exists());
        let lost = json!({"role": "user", "content": "look ![b](hey-attachment:bb.png) here"});
        let mut m = json!([lost, {"role": "assistant", "content": "ok"}, {"role": "user", "content": "more"}]);
        expand_in(&d, &mut m).unwrap();
        assert!(m[0].to_string().contains("no longer on this PC"));
        assert!(expand_in(&d, &mut json!([lost])).is_err()); // the new message: tell the user
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn base64_round_trip() {
        for b in [&b""[..], b"a", b"ab", b"abc", b"\x89PNG\r\n\x1a\n\x00\xff"] {
            assert_eq!(unbase64(&base64(b)).unwrap(), b);
        }
        assert_eq!(unbase64("aGk").unwrap(), b"hi"); // no padding
        assert!(unbase64("a$b").is_none());
    }

    #[test]
    fn pdf_docx_and_text_files_give_their_text() {
        assert!(
            text_of("a.pdf", &pdf())
                .unwrap()
                .contains("Hello PDF world")
        );
        let xml = r#"<?xml version="1.0"?><w:document><w:body><w:p><w:r><w:t>Rain &amp; snow</w:t></w:r></w:p><w:p><w:r><w:t xml:space="preserve">Line </w:t><w:tab/><w:t>two</w:t></w:r></w:p></w:body></w:document>"#;
        assert_eq!(
            text_of("a.DOCX", &zip("word/document.xml", xml.as_bytes())).unwrap(),
            "Rain & snow\nLine \ttwo"
        );
        assert!(text_of("a.docx", &zip("other.xml", b"x")).is_err());
        let filled = [pdf(), vec![0; 20_000]].concat();
        assert!(
            text_of("a.pdf", &filled)
                .unwrap()
                .contains("Hello PDF world"),
            "zeros after the end of the file"
        );
        assert!(
            text_of("a.pdf", b"%PDF-1.4 broken").is_err(),
            "a broken pdf is an error, not a panic"
        );
        assert_eq!(
            text_of("a.csv", b"\xEF\xBB\xBFa,b\n1,2").unwrap(),
            "a,b\n1,2"
        );
        assert_eq!(
            text_of("a.txt", &[0xFF, 0xFE, b'h', 0, b'i', 0]).unwrap(),
            "hi"
        );
        assert!(
            text_of("a.exe", b"MZ\0\0")
                .unwrap_err()
                .contains("not a text file")
        );
        assert_eq!(base64(b"Man"), "TWFu");
        assert_eq!(base64(b"Ma"), "TWE=");
        assert_eq!(base64(b"M"), "TQ==");
    }

    #[test]
    fn image_links_become_image_parts() {
        let tmp = std::env::temp_dir().join(format!("hey-attach-{}", std::process::id()));
        let link = save_in(&tmp, "cat [1].PNG", b"PNGDATA").unwrap();
        assert!(
            link.starts_with("![cat 1.PNG](hey-attachment:") && link.ends_with(".png)"),
            "{link}"
        );
        assert!(save_in(&tmp, "a.txt", b"x").is_err());
        let mut m = json!([
            {"role": "system", "content": "sys"},
            {"role": "user", "content": format!("{link}\nWhat is this?")},
            {"role": "user", "content": "plain"},
        ]);
        expand_in(&tmp, &mut m).unwrap();
        assert_eq!(
            m[1]["content"],
            json!([
                {"type": "image_url", "image_url": {"url": format!("data:image/png;base64,{}", base64(b"PNGDATA"))}},
                {"type": "text", "text": "What is this?"},
            ])
        );
        assert_eq!(m[2]["content"], "plain");
        for bad in [
            "![x](hey-attachment:..\\secret.png)",
            "![x](hey-attachment:nothere.png)",
        ] {
            assert!(
                expand_in(&tmp, &mut json!([{"role": "user", "content": bad}])).is_err(),
                "{bad}"
            );
        }
        std::fs::remove_dir_all(tmp).ok();
    }
}

/// http(s) image URLs in request parts (API clients): with `allow` off they are refused; on,
/// Hey downloads them (public addresses only, at most 20 MB) and sends them as data URLs.
pub async fn fetch_urls(
    messages: &mut Value,
    allow: bool,
    web: &crate::cli::web::Web,
) -> Result<(), String> {
    for m in messages.as_array_mut().into_iter().flatten() {
        for part in m
            .get_mut("content")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            let Some(url) = part
                .pointer("/image_url/url")
                .and_then(Value::as_str)
                .filter(|u| u.starts_with("http://") || u.starts_with("https://"))
            else {
                continue;
            };
            if !allow {
                return Err("Image URLs are off. Send the image as a data URL, or turn on Settings > API > Allow image URLs (hey config set allow_image_urls true).".into());
            }
            let (_, kind, body, cut) = web
                .get(url, MAX_FILE, "an image", |k| k.starts_with("image/"))
                .await?;
            if cut {
                return Err(format!("The image at {url} is larger than 20 MB."));
            }
            let kind = kind
                .split(';')
                .next()
                .unwrap_or("image/png")
                .trim()
                .to_string();
            part["image_url"]["url"] = format!("data:{kind};base64,{}", base64(&body)).into();
        }
    }
    Ok(())
}

#[cfg(test)]
mod url_tests {
    use super::*;

    #[tokio::test]
    async fn image_urls_are_off_by_default_and_downloaded_when_on() {
        use axum::routing::get;
        let app = axum::Router::new()
            .route(
                "/cat.png",
                get(|| async { ([("content-type", "image/png")], b"PNGDATA".to_vec()) }),
            )
            .route(
                "/page",
                get(|| async { ([("content-type", "text/html")], "<p>hi</p>") }),
            );
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        let msg = |u: &str| json!([{"role": "user", "content": [{"type": "image_url", "image_url": {"url": u}}]}]);
        let public_only = crate::cli::web::Web::default();
        let local_ok = crate::cli::web::Web {
            allow: |_| true,
            ..Default::default()
        };
        assert!(
            fetch_urls(&mut msg(&format!("{base}/cat.png")), false, &local_ok)
                .await
                .unwrap_err()
                .contains("Image URLs are off")
        );
        assert!(
            fetch_urls(&mut msg(&format!("{base}/cat.png")), true, &public_only)
                .await
                .unwrap_err()
                .contains("local network")
        );
        let mut m = msg(&format!("{base}/cat.png"));
        fetch_urls(&mut m, true, &local_ok).await.unwrap();
        assert_eq!(
            m[0]["content"][0]["image_url"]["url"],
            format!("data:image/png;base64,{}", base64(b"PNGDATA"))
        );
        assert!(
            fetch_urls(&mut msg(&format!("{base}/page")), true, &local_ok)
                .await
                .unwrap_err()
                .contains("not an image")
        );
        // data URLs and plain text are not touched.
        let mut d = msg("data:image/png;base64,AAAA");
        fetch_urls(&mut d, false, &public_only).await.unwrap();
        assert_eq!(d, msg("data:image/png;base64,AAAA"));
    }
}
