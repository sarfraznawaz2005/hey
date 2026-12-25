//! Log files in `%LOCALAPPDATA%\\Hey\\logs`: engine.log, llama.log, sd.log, desktop.log.
//! At 10 MB a file becomes `<name>.1` (the old `.1` goes away) and a new one starts.
use std::io::Write;
use std::path::Path;
use std::sync::Mutex;

const MAX: u64 = 10 * 1024 * 1024;

/// Appends one line. Errors are ignored: a full disk must not stop an answer.
pub fn append(name: &str, line: &str) {
    append_to(&hey_core::paths::logs_dir(), name, line, MAX);
}

fn append_to(dir: &Path, name: &str, line: &str, max: u64) {
    static ONE: Mutex<()> = Mutex::new(());
    let _g = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let path = dir.join(name);
    if std::fs::metadata(&path).is_ok_and(|m| m.len() + line.len() as u64 >= max) {
        let _ = std::fs::rename(&path, path.with_extension("log.1"));
    }
    let _ = std::fs::create_dir_all(dir);
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    {
        let _ = f.write_all(format!("{line}\n").as_bytes());
    }
}

/// The log files with their sizes.
pub fn files() -> Vec<(std::path::PathBuf, u64)> {
    std::fs::read_dir(hey_core::paths::logs_dir())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|f| Some((f.path(), f.metadata().ok()?.len())))
        .filter(|(p, _)| p.extension().is_some_and(|x| x == "log" || x == "1"))
        .collect()
}

/// A panic goes into `name` too: a hidden process has no console to show it.
pub fn panic_to(name: &'static str) {
    let old = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |p| {
        append(name, &format!("{} PANIC {p}", crate::engine::unix_now()));
        old(p);
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotates_at_the_limit_and_keeps_one_old_file() {
        let d = std::env::temp_dir().join(format!("hey-logs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        for i in 0..100 {
            append_to(&d, "x.log", &format!("line {i:03}"), 100); // 9 bytes a line
        }
        let read = |n: &str| std::fs::read_to_string(d.join(n)).unwrap();
        assert!(read("x.log").ends_with("line 099\n"));
        assert!(read("x.log").len() <= 100 && read("x.log.1").len() <= 100);
        let both = read("x.log.1") + &read("x.log");
        let first: usize = both[5..8].parse().unwrap();
        assert_eq!(
            both.lines().count(),
            100 - first,
            "no line lost between the files"
        );
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 2);
        std::fs::remove_dir_all(&d).unwrap();
    }
}
