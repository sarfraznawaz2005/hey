//! NTFS compression off for the models folders and the model files in them (PLAN 61). Models do not get smaller by it,
//! but load about 4 times slower. Never for a whole drive, and never for other files.
use super::{Engine, log};
use crate::win;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

/// Runs at every engine start, so also after the user picked another folder (that restarts the engine).
pub async fn watch(e: Arc<Engine>) {
    let s = e.settings();
    let dirs = [
        s.models_dir(),
        s.image_models_dir(),
        s.voice_models_dir(),
        hey_core::paths::formula_dir(),
        hey_core::paths::search_dir(),
    ];
    let mut todo: Vec<PathBuf> = dirs.iter().flat_map(|d| folder(d)).collect();
    // The first answer comes before this work.
    while !todo.is_empty() {
        tokio::time::sleep(Duration::from_secs(60)).await;
        let used = [
            e.loaded().await,
            e.images.loaded().await.into_iter().collect(),
        ]
        .concat();
        let (busy, free) = todo.into_iter().partition(|f| in_use(f, &used));
        todo = busy;
        for f in free {
            // Its own thread: Windows works on one file for minutes, and a stop of Hey must not wait for it.
            let (tx, rx) = tokio::sync::oneshot::channel();
            std::thread::spawn(move || {
                win::background_thread();
                let _ = tx.send(fix(&f));
            });
            if let Ok(Some(text)) = rx.await {
                log(&text);
            }
        }
    }
}

/// Turns it off for the folder, so new files do not get it, and returns the compressed model files.
fn folder(dir: &Path) -> Vec<PathBuf> {
    let list = |d: &Path| -> Vec<PathBuf> {
        let files = std::fs::read_dir(d).into_iter().flatten().flatten();
        files.map(|f| f.path()).collect()
    };
    // A drive itself ("D:\") stays as it is: all its new files would change.
    let off = |d: &Path| {
        if d.parent().is_some() && win::compressed(d) {
            win::uncompress(d);
        }
    };
    let model = |p: &PathBuf| {
        let ext = p.extension().unwrap_or_default().to_ascii_lowercase();
        ["gguf", "safetensors", "bin", "onnx"]
            .iter()
            .any(|x| ext == *x)
            && win::compressed(p)
    };
    off(dir);
    let top = list(dir);
    let mut out: Vec<PathBuf> = top.iter().filter(|p| model(p)).cloned().collect();
    // Models of more than one file have a folder of their own.
    for d in top.iter().filter(|p| p.is_dir()) {
        let inside: Vec<PathBuf> = list(d).into_iter().filter(|p| model(p)).collect();
        if !inside.is_empty() {
            off(d);
        }
        out.extend(inside);
    }
    out
}

fn in_use(f: &Path, ids: &[String]) -> bool {
    let is = |n: Option<&std::ffi::OsStr>| n.is_some_and(|n| ids.iter().any(|i| n == i.as_str()));
    is(f.file_stem()) || is(f.file_name()) || is(f.parent().and_then(Path::file_name))
}

/// What to write in the log.
fn fix(f: &Path) -> Option<String> {
    let size = f.metadata().ok()?.len();
    let more = size.saturating_sub(win::disk_size(f)?);
    if win::free_bytes(f.parent()?)? < more + 2_000_000_000 {
        return Some(format!(
            "{}: too little free disk space to turn Windows compression off.",
            f.display()
        ));
    }
    let word = if win::uncompress(f) {
        "off"
    } else {
        "still on, Windows refused"
    };
    Some(format!("{}: Windows compression is {word}.", f.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_models_folder_and_its_model_files_change() {
        let d = std::env::temp_dir().join(format!("hey-ntfs-dir-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("big")).unwrap();
        std::fs::create_dir_all(d.join("other")).unwrap();
        let text = vec![7u8; 300_000];
        for f in [
            "a.gguf",
            "notes.txt",
            "big/m-00001-of-00002.gguf",
            "other/x.txt",
        ] {
            let mut o = std::fs::File::create(d.join(f)).unwrap();
            std::io::Write::write_all(&mut o, &text).unwrap();
            o.sync_all().unwrap(); // the size on the disk is right only after this
        }
        let c = std::process::Command::new("compact")
            .args(["/c", "/q"])
            .arg(format!("/s:{}", d.display()))
            .output();
        assert!(c.unwrap().status.success());
        assert!(
            win::compressed(&d.join("a.gguf"))
                && win::disk_size(&d.join("a.gguf")).unwrap() < 300_000
        );
        let mut files = folder(&d);
        files.sort();
        assert_eq!(
            files,
            [
                d.join("a.gguf"),
                d.join("big").join("m-00001-of-00002.gguf")
            ]
        );
        for f in &files {
            assert!(fix(f).unwrap().contains("is off"));
            assert!(!win::compressed(f));
            assert_eq!(std::fs::read(f).unwrap(), text);
        }
        let on = |p: &str| win::compressed(&d.join(p));
        assert_eq!(
            [
                on(""),
                on("big"),
                on("other"),
                on("notes.txt"),
                on("other/x.txt")
            ],
            [false, false, true, true, true]
        );
        assert!(folder(&d).is_empty());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_loaded_model_waits() {
        let ids = ["moe-a".to_string(), "big".to_string()];
        assert!(in_use(Path::new(r"D:\m\moe-a.gguf"), &ids));
        assert!(in_use(Path::new(r"D:\m\big\m-00001-of-00002.gguf"), &ids));
        assert!(!in_use(Path::new(r"D:\m\moe-b.gguf"), &ids));
    }
}
