//! Chat storage in `%APPDATA%\Hey\hey.db` (PLAN 2, 8.3). Shared by the desktop app and, later, the CLI.
use crate::settings::Settings;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// Each entry moves the schema one version up. Never edit a shipped entry; add a new one.
const MIGRATIONS: &[&str] = &[
    // 1: chats, messages, full-text search on message text.
    "CREATE TABLE chats(
        id INTEGER PRIMARY KEY,
        title TEXT NOT NULL,
        model TEXT,
        system_prompt TEXT,
        params TEXT NOT NULL DEFAULT '{}',
        thinking INTEGER,
        pinned INTEGER NOT NULL DEFAULT 0,
        created_at INTEGER NOT NULL,
        updated_at INTEGER NOT NULL);
     CREATE TABLE messages(
        id INTEGER PRIMARY KEY,
        chat_id INTEGER NOT NULL REFERENCES chats(id) ON DELETE CASCADE,
        seq INTEGER NOT NULL,
        role TEXT NOT NULL,
        content TEXT NOT NULL,
        reasoning TEXT,
        stats TEXT,
        versions TEXT NOT NULL DEFAULT '[]',
        active INTEGER NOT NULL DEFAULT 0,
        created_at INTEGER NOT NULL);
     CREATE INDEX messages_chat ON messages(chat_id, seq);
     CREATE VIRTUAL TABLE messages_fts USING fts5(content, content='messages', content_rowid='id');
     CREATE TRIGGER messages_ai AFTER INSERT ON messages BEGIN
        INSERT INTO messages_fts(rowid, content) VALUES (new.id, new.content); END;
     CREATE TRIGGER messages_ad AFTER DELETE ON messages BEGIN
        INSERT INTO messages_fts(messages_fts, rowid, content) VALUES ('delete', old.id, old.content); END;
     CREATE TRIGGER messages_au AFTER UPDATE OF content ON messages BEGIN
        INSERT INTO messages_fts(messages_fts, rowid, content) VALUES ('delete', old.id, old.content);
        INSERT INTO messages_fts(rowid, content) VALUES (new.id, new.content); END;",
    // 2: where a chat was made: 'app' (desktop) or 'cli' (hey). An older Hey ignores the column; its inserts get 'app'.
    "ALTER TABLE chats ADD COLUMN source TEXT NOT NULL DEFAULT 'app';",
];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Chat {
    #[serde(default)]
    pub id: i64,
    pub title: String,
    pub model: Option<String>,
    pub system_prompt: Option<String>,
    #[serde(default = "empty_obj")]
    pub params: Value,
    pub thinking: Option<bool>,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: i64,
    /// "app" or "cli" (PLAN 4.1: CLI chats are listed apart).
    #[serde(default = "app_source")]
    pub source: String,
}

fn app_source() -> String {
    "app".into()
}

/// `content`, `reasoning` and `stats` are the shown version. `versions` keeps every regenerated
/// answer as `[{content, reasoning, stats}]`, and `active` is the index of the shown one.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Message {
    #[serde(default)]
    pub id: i64,
    #[serde(default)]
    pub chat_id: i64,
    #[serde(default)]
    pub seq: i64,
    pub role: String,
    pub content: String,
    pub reasoning: Option<String>,
    #[serde(default)]
    pub stats: Value,
    #[serde(default = "empty_arr")]
    pub versions: Value,
    #[serde(default)]
    pub active: i64,
    #[serde(default)]
    pub created_at: i64,
}

/// Fields to change; `None` keeps the old value. For nullable fields, `Some(None)` clears them.
#[derive(Debug, Default, Deserialize)]
pub struct ChatPatch {
    pub title: Option<String>,
    pub model: Option<Option<String>>,
    pub system_prompt: Option<Option<String>>,
    pub params: Option<Value>,
    pub thinking: Option<Option<bool>>,
    pub pinned: Option<bool>,
}

fn empty_obj() -> Value {
    Value::Object(Default::default())
}
fn empty_arr() -> Value {
    Value::Array(vec![])
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub type R<T> = rusqlite::Result<T>;

pub struct Db(Connection);

const CHAT_COLS: &str =
    "id, title, model, system_prompt, params, thinking, pinned, created_at, updated_at, source";
const MSG_COLS: &str =
    "id, chat_id, seq, role, content, reasoning, stats, versions, active, created_at";

fn json_col(s: Option<String>, default: Value) -> Value {
    s.and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or(default)
}

fn chat_row(r: &rusqlite::Row) -> R<Chat> {
    Ok(Chat {
        id: r.get(0)?,
        title: r.get(1)?,
        model: r.get(2)?,
        system_prompt: r.get(3)?,
        params: json_col(r.get(4)?, empty_obj()),
        thinking: r.get(5)?,
        pinned: r.get(6)?,
        created_at: r.get(7)?,
        updated_at: r.get(8)?,
        source: r.get(9)?,
    })
}

fn msg_row(r: &rusqlite::Row) -> R<Message> {
    Ok(Message {
        id: r.get(0)?,
        chat_id: r.get(1)?,
        seq: r.get(2)?,
        role: r.get(3)?,
        content: r.get(4)?,
        reasoning: r.get(5)?,
        stats: json_col(r.get(6)?, Value::Null),
        versions: json_col(r.get(7)?, empty_arr()),
        active: r.get(8)?,
        created_at: r.get(9)?,
    })
}

/// FTS5 query from user text: each word quoted (so `"` `*` `-` are plain text), prefix match.
fn fts_query(q: &str) -> Option<String> {
    let words: Vec<String> = q
        .split_whitespace()
        .map(|w| format!("\"{}\"*", w.replace('"', "\"\"")))
        .collect();
    (!words.is_empty()).then(|| words.join(" "))
}

impl Db {
    /// For the CLI: repairs only a file that cannot be read at all, and says so on stderr.
    pub fn open_default() -> R<Db> {
        let folder = Settings::load().ok().and_then(|s| s.backup_dir);
        let (db, note) =
            Db::open_or_restore(&default_path(), false, folder.as_deref().map(Path::new))?;
        if let Some(n) = note {
            eprintln!("{n}");
        }
        Ok(db)
    }

    /// Opens the chat file. If it is damaged or lost, the newest good backup takes its place and the damaged
    /// file stays as `hey-damaged.db` (PLAN 38). The text tells the user what happened. `full` checks every page.
    /// `folder` = the user's own backup folder; the default one counts too.
    pub fn open_or_restore(
        path: &Path,
        full: bool,
        folder: Option<&Path>,
    ) -> R<(Db, Option<String>)> {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let mut saved = backups(&backup_dir(path));
        saved.extend(folder.map(backups).unwrap_or_default());
        // By day. Of the same day the user's folder is last, so it wins: it was chosen later.
        saved.sort_by(|a, b| a.file_name().cmp(&b.file_name()));
        let Err(why) = check(path, full, !saved.is_empty()) else {
            return Ok((Db::open(path)?, None));
        };
        let tmp = path.with_extension("db.tmp");
        let good = saved.iter().rev().find(|b| {
            remove(&tmp);
            std::fs::copy(b, &tmp).is_ok() && check(&tmp, true, true).is_ok()
        });
        let day =
            good.map(|b| b.file_stem().unwrap_or_default().to_string_lossy()[4..].to_string());
        if day.is_some() {
            // Only the chat file was damaged: the settings in use stay.
            let _ = Connection::open(&tmp).and_then(|c| take_settings(&c));
        }
        if day.is_none() {
            remove(&tmp);
            // No backup: a file that still opens shows more than an empty one.
            if let Ok(db) = Db::open(path) {
                return Ok((db, None));
            }
        }
        // Windows refuses the rename while another Hey has the file open. Then nothing changes.
        // An empty file has nothing to keep, so it does not replace an older damaged one.
        let empty = std::fs::metadata(path).map_or(0, |m| m.len()) == 0;
        let bad = path.with_file_name(if empty {
            "hey-empty.db"
        } else {
            "hey-damaged.db"
        });
        remove(&bad);
        if std::fs::rename(path, &bad).is_err() {
            remove(&tmp);
            return Ok((Db::open(path)?, None));
        }
        for ext in ["-wal", "-shm"] {
            let _ = std::fs::rename(side(path, ext), side(&bad, ext));
        }
        if day.is_some() && std::fs::rename(&tmp, path).is_err() {
            let _ = std::fs::rename(&bad, path);
            let _ = std::fs::rename(side(&bad, "-wal"), side(path, "-wal"));
            return Ok((Db::open(path)?, None));
        }
        let note = match day {
            Some(d) => format!(
                "Your chat file had a problem ({why}). Hey put back the backup of {d}. Newer chats are missing."
            ),
            None => format!(
                "Your chat file had a problem ({why}) and there is no backup yet. Hey started a new one."
            ),
        };
        if empty {
            remove(&bad);
            return Ok((Db::open(path)?, Some(note)));
        }
        Ok((
            Db::open(path)?,
            Some(format!("{note} The old file is {}.", bad.display())),
        ))
    }

    pub fn open(path: &Path) -> R<Db> {
        let c = Connection::open(path)?;
        // WAL + busy timeout: the desktop app and the CLI may use the file at the same time.
        c.pragma_update(None, "journal_mode", "WAL")?;
        c.busy_timeout(std::time::Duration::from_secs(5))?;
        c.pragma_update(None, "foreign_keys", true)?;
        let mut db = Db(c);
        db.migrate()?;
        Ok(db)
    }

    pub fn version(&self) -> R<usize> {
        self.0
            .pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
            .map(|v| v as usize)
    }

    fn migrate(&mut self) -> R<()> {
        let have = self.version()?;
        for (i, sql) in MIGRATIONS.iter().enumerate().skip(have) {
            let tx = self.0.transaction()?;
            tx.execute_batch(sql)?;
            tx.pragma_update(None, "user_version", (i + 1) as i64)?;
            tx.commit()?;
        }
        Ok(())
    }

    /// The newest chat made by the CLI (`hey -C`).
    pub fn last_cli_chat(&self) -> R<Option<Chat>> {
        self.0
            .query_row(&format!("SELECT {CHAT_COLS} FROM chats WHERE source = 'cli' ORDER BY updated_at DESC, id DESC LIMIT 1"), [], chat_row)
            .optional()
    }

    /// Pinned first, then newest. `query` searches titles and message text.
    pub fn list_chats(&self, query: Option<&str>) -> R<Vec<Chat>> {
        let order = "ORDER BY pinned DESC, updated_at DESC";
        match query.and_then(fts_query) {
            None => {
                let mut st = self
                    .0
                    .prepare(&format!("SELECT {CHAT_COLS} FROM chats {order}"))?;
                st.query_map([], chat_row)?.collect()
            }
            Some(fts) => {
                let like = format!(
                    "%{}%",
                    query.unwrap_or_default().trim().replace(['%', '_'], "")
                );
                let mut st = self.0.prepare(&format!(
                    "SELECT {CHAT_COLS} FROM chats WHERE title LIKE ?2 OR id IN
                       (SELECT m.chat_id FROM messages_fts f JOIN messages m ON m.id = f.rowid WHERE messages_fts MATCH ?1)
                     {order}"
                ))?;
                st.query_map(params![fts, like], chat_row)?.collect()
            }
        }
    }

    /// The desktop list: chats of the `hey` command stay in the terminal (`hey chats list`).
    pub fn list_app_chats(&self, query: Option<&str>) -> R<Vec<Chat>> {
        let mut list = self.list_chats(query)?;
        list.retain(|c| c.source != "cli");
        Ok(list)
    }

    pub fn get_chat(&self, id: i64) -> R<Option<(Chat, Vec<Message>)>> {
        let chat = self
            .0
            .query_row(
                &format!("SELECT {CHAT_COLS} FROM chats WHERE id = ?1"),
                [id],
                chat_row,
            )
            .optional()?;
        let Some(chat) = chat else { return Ok(None) };
        let mut st = self.0.prepare(&format!(
            "SELECT {MSG_COLS} FROM messages WHERE chat_id = ?1 ORDER BY seq"
        ))?;
        let msgs = st.query_map([id], msg_row)?.collect::<R<Vec<_>>>()?;
        Ok(Some((chat, msgs)))
    }

    pub fn create_chat(&self, c: &Chat) -> R<Chat> {
        let t = now_ms();
        let (created, updated) = if c.created_at > 0 {
            (c.created_at, c.updated_at.max(c.created_at))
        } else {
            (t, t)
        };
        self.0.execute(
            "INSERT INTO chats(title, model, system_prompt, params, thinking, pinned, created_at, updated_at, source)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![c.title, c.model, c.system_prompt, c.params.to_string(), c.thinking, c.pinned, created, updated, c.source],
        )?;
        let id = self.0.last_insert_rowid();
        self.0.query_row(
            &format!("SELECT {CHAT_COLS} FROM chats WHERE id = ?1"),
            [id],
            chat_row,
        )
    }

    pub fn update_chat(&self, id: i64, p: &ChatPatch) -> R<()> {
        let tx = self.0.unchecked_transaction()?;
        if let Some(v) = &p.title {
            tx.execute("UPDATE chats SET title = ?2 WHERE id = ?1", params![id, v])?;
        }
        if let Some(v) = &p.model {
            tx.execute("UPDATE chats SET model = ?2 WHERE id = ?1", params![id, v])?;
        }
        if let Some(v) = &p.system_prompt {
            tx.execute(
                "UPDATE chats SET system_prompt = ?2 WHERE id = ?1",
                params![id, v],
            )?;
        }
        if let Some(v) = &p.params {
            tx.execute(
                "UPDATE chats SET params = ?2 WHERE id = ?1",
                params![id, v.to_string()],
            )?;
        }
        if let Some(v) = &p.thinking {
            tx.execute(
                "UPDATE chats SET thinking = ?2 WHERE id = ?1",
                params![id, v],
            )?;
        }
        if let Some(v) = &p.pinned {
            tx.execute("UPDATE chats SET pinned = ?2 WHERE id = ?1", params![id, v])?;
        }
        tx.commit()
    }

    pub fn delete_chat(&self, id: i64) -> R<()> {
        self.0
            .execute("DELETE FROM chats WHERE id = ?1", [id])
            .map(|_| ())
    }

    /// Deletes CLI chats that nobody used for 30 days, but no starred one (user choice). Returns how many.
    pub fn delete_old_cli_chats(&self, now: i64) -> R<usize> {
        self.0.execute(
            "DELETE FROM chats WHERE source = 'cli' AND pinned = 0 AND updated_at < ?1",
            [now - 30 * 86_400_000],
        )
    }

    /// Deletes these chats, but never a starred one: the star may be newer than the list the user saw.
    pub fn delete_chats(&self, ids: &[i64]) -> R<()> {
        let tx = self.0.unchecked_transaction()?;
        for id in ids {
            tx.execute("DELETE FROM chats WHERE id = ?1 AND pinned = 0", [id])?;
        }
        tx.commit()
    }

    /// File names of all attached pictures that some message links (also in older versions of an answer).
    pub fn attachments(&self) -> R<HashSet<String>> {
        let mut st = self.0.prepare(
            "SELECT content || versions FROM messages
             WHERE content LIKE '%](hey-attachment:%' OR versions LIKE '%](hey-attachment:%'",
        )?;
        let mut out = HashSet::new();
        for t in st.query_map([], |r| r.get::<_, String>(0))? {
            for rest in t?.split("](hey-attachment:").skip(1) {
                let name = rest.split(')').next().unwrap_or("");
                // Only names Hey makes: an imported chat can hold any text here.
                if name.split_once('.').is_some_and(|(a, b)| {
                    [a, b]
                        .iter()
                        .all(|x| !x.is_empty() && x.bytes().all(|c| c.is_ascii_alphanumeric()))
                }) {
                    out.insert(name.to_string());
                }
            }
        }
        Ok(out)
    }

    /// Insert (id 0, appended at the end) or update. Returns the stored message.
    pub fn save_message(&self, m: &Message) -> R<Message> {
        let tx = self.0.unchecked_transaction()?;
        let out = write_message(&tx, m)?;
        tx.commit()?;
        Ok(out)
    }

    pub fn delete_message(&self, id: i64) -> R<()> {
        self.0
            .execute("DELETE FROM messages WHERE id = ?1", [id])
            .map(|_| ())
    }

    /// Deletes the messages after `seq` (edit and resend, regenerate from the middle).
    pub fn delete_messages_after(&self, chat_id: i64, seq: i64) -> R<()> {
        self.0
            .execute(
                "DELETE FROM messages WHERE chat_id = ?1 AND seq > ?2",
                params![chat_id, seq],
            )
            .map(|_| ())
    }
}

pub fn default_path() -> PathBuf {
    crate::paths::data_dir().join("hey.db")
}

/// `hey.db` + `-wal` or `-shm`: SQLite's side files.
fn side(p: &Path, ext: &str) -> PathBuf {
    let mut s = p.as_os_str().to_owned();
    s.push(ext);
    s.into()
}

fn remove(p: &Path) {
    for ext in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(side(p, ext));
    }
}

/// Err = the file is damaged, or it is empty although a backup exists. A busy file is not damage.
fn check(path: &Path, full: bool, has_backup: bool) -> Result<(), String> {
    let run = || -> R<Option<String>> {
        let c = Connection::open(path)?;
        let version: i64 = c.pragma_query_value(None, "user_version", |r| r.get(0))?;
        if version == 0 && has_backup {
            return Ok(Some("it was missing or empty".into()));
        }
        let _: i64 = c.query_row("SELECT count(*) FROM sqlite_master", [], |r| r.get(0))?;
        if !full {
            return Ok(None);
        }
        let quick = || c.pragma_query_value(None, "quick_check", |r| r.get::<_, String>(0));
        let mut s = quick()?;
        // Only the search index is wrong: build it again from the messages, nothing is lost.
        if s.contains("messages_fts")
            && c.execute(
                "INSERT INTO messages_fts(messages_fts) VALUES('rebuild')",
                [],
            )
            .is_ok()
        {
            s = quick()?;
        }
        Ok((s != "ok").then_some(s))
    };
    use rusqlite::ErrorCode::{DatabaseCorrupt, NotADatabase};
    match run() {
        Ok(None) => Ok(()),
        Ok(Some(s)) => Err(s),
        Err(e) if matches!(e.sqlite_error_code(), Some(DatabaseCorrupt | NotADatabase)) => {
            Err(e.to_string())
        }
        Err(_) => Ok(()),
    }
}

/// The default backup folder: `backups` next to the chat file.
pub fn backup_dir(path: &Path) -> PathBuf {
    path.with_file_name("backups")
}

/// When the newest backup in a folder was made (Unix ms).
pub fn last_backup(dir: &Path) -> Option<i64> {
    let made = std::fs::metadata(backups(dir).last()?)
        .ok()?
        .modified()
        .ok()?;
    let ms = made.duration_since(std::time::UNIX_EPOCH).ok()?.as_millis();
    Some(ms as i64)
}

/// The files `hey-2026-12-23.db` in a backup folder, oldest first.
fn backups(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            let n = p.file_name().unwrap_or_default().to_string_lossy();
            n.len() == 17 && n.is_ascii() && n.starts_with("hey-") && n.ends_with(".db")
        })
        .collect();
    v.sort();
    v
}

/// How many daily backups stay in a folder, and how many copies from before a restore (user choice, PLAN 96).
pub const KEEP: usize = 5;
/// Files `before-restore-<date>-<time>.db`, always in the default folder: the way back after a restore.
const UNDO: &str = "before-restore-";

/// A full, compact copy of the chats with the settings in it (table `hey_backup`). The app can read and write
/// chats meanwhile.
fn write_backup(c: &Connection, path: &Path, to: &Path) -> Result<(), String> {
    let text = |e: rusqlite::Error| e.to_string();
    let tmp = to.with_file_name("new.tmp");
    remove(&tmp);
    c.execute("VACUUM INTO ?1", [tmp.to_string_lossy()])
        .map_err(text)?;
    // Broken settings must not stop the backup of the chats.
    if let Ok(s) = Settings::load_from(&path.with_file_name("settings.json")) {
        let json = serde_json::to_string(&s).map_err(|e| e.to_string())?;
        let b = Connection::open(&tmp).map_err(text)?;
        b.execute_batch(
            "DROP TABLE IF EXISTS hey_backup; CREATE TABLE hey_backup(settings TEXT NOT NULL);",
        )
        .map_err(text)?;
        b.execute("INSERT INTO hey_backup VALUES (?1)", [json])
            .map_err(text)?;
    }
    std::fs::OpenOptions::new()
        .write(true)
        .open(&tmp)
        .and_then(|f| f.sync_all())
        .and_then(|_| std::fs::rename(&tmp, to))
        .map_err(|e| e.to_string())
}

fn has_settings(c: &Connection) -> R<bool> {
    c.query_row(
        "SELECT count(*) FROM sqlite_master WHERE name = 'hey_backup'",
        [],
        |r| r.get(0),
    )
}

/// Takes the settings out of a copy of a backup. None = a backup from before Hey saved them.
fn take_settings(c: &Connection) -> R<Option<String>> {
    if !has_settings(c)? {
        return Ok(None);
    }
    let s = c
        .query_row("SELECT settings FROM hey_backup", [], |r| r.get(0))
        .optional()?;
    c.execute_batch("DROP TABLE hey_backup")?;
    Ok(s)
}

/// The copies from before a restore, oldest first.
fn undo_files(path: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(backup_dir(path))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            let n = p.file_name().unwrap_or_default().to_string_lossy();
            n.starts_with(UNDO) && n.ends_with(".db")
        })
        .collect();
    v.sort();
    v
}

/// Pictures that only the copies from before a restore link. They must stay, or going back would lose them.
pub fn undo_attachments(path: &Path) -> R<HashSet<String>> {
    let mut out = HashSet::new();
    for f in undo_files(path) {
        let c = Connection::open_with_flags(f, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        out.extend(Db(c).attachments()?);
    }
    Ok(out)
}

/// One line of the Restore window.
#[derive(Debug, Serialize)]
pub struct BackupFile {
    pub path: PathBuf,
    /// Unix ms.
    pub made: i64,
    pub bytes: u64,
    /// The settings are in it too.
    pub settings: bool,
    /// Made just before a restore.
    pub undo: bool,
}

/// All backups, newest first: the default folder, the user's own one, and the copies from before a restore.
pub fn list_backups(path: &Path, folder: Option<&Path>) -> Vec<BackupFile> {
    let default = backup_dir(path);
    let mut files = backups(&default);
    if let Some(f) = folder.filter(|f| *f != default) {
        files.extend(backups(f));
    }
    let daily = files.len();
    files.extend(undo_files(path));
    let mut v: Vec<BackupFile> = files
        .into_iter()
        .enumerate()
        .filter_map(|(i, p)| {
            let m = std::fs::metadata(&p).ok()?;
            let made = m.modified().ok()?;
            let made = made.duration_since(std::time::UNIX_EPOCH).ok()?;
            let settings =
                Connection::open_with_flags(&p, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
                    .and_then(|c| has_settings(&c))
                    .unwrap_or(false);
            Some(BackupFile {
                made: made.as_millis() as i64,
                bytes: m.len(),
                settings,
                undo: i >= daily,
                path: p,
            })
        })
        .collect();
    v.sort_by_key(|b| std::cmp::Reverse(b.made));
    v
}

impl Db {
    /// Puts the chats of a backup in place of the ones in this open file at `path`. The backup is checked first and
    /// the present state is saved, so a bad file changes nothing. Returns the settings in the backup; the caller
    /// saves them.
    pub fn restore(&mut self, path: &Path, from: &Path) -> Result<Option<Settings>, String> {
        let tmp = path.with_file_name("restore.tmp");
        remove(&tmp);
        let out = self.restore_from(path, from, &tmp);
        remove(&tmp);
        out
    }

    fn restore_from(
        &mut self,
        path: &Path,
        from: &Path,
        tmp: &Path,
    ) -> Result<Option<Settings>, String> {
        let text = |e: rusqlite::Error| e.to_string();
        let bad = |why: &str| format!("This backup cannot be used: {why}.");
        std::fs::copy(from, tmp).map_err(|e| format!("Cannot read {}: {e}", from.display()))?;
        let _ = std::fs::copy(side(from, "-wal"), side(tmp, "-wal"));
        check(tmp, true, true).map_err(|_| bad("it is damaged or not a Hey backup"))?;
        // Before Db::open, which would make a chat file out of any database.
        let c = Connection::open(tmp).map_err(text)?;
        let version: usize = c
            .pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
            .map_err(text)? as usize;
        c.prepare("SELECT c.title, m.content FROM chats c, messages m, messages_fts LIMIT 1")
            .map_err(|_| bad("it is not a Hey backup"))?;
        if version > MIGRATIONS.len() {
            return Err(bad("a newer Hey made it. Update Hey first"));
        }
        let settings = take_settings(&c)
            .map_err(text)?
            .map(|s| serde_json::from_str::<Settings>(&s))
            .transpose()
            .map_err(|_| bad("the settings in it are damaged"))?;
        drop(c);
        let new = Db::open(tmp).map_err(text)?;

        let dir = backup_dir(path);
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let now: String = self
            .0
            .query_row(
                "SELECT strftime('%Y-%m-%d-%H%M%f', 'now', 'localtime')",
                [],
                |r| r.get(0),
            )
            .map_err(text)?;
        write_backup(
            &self.0,
            path,
            &dir.join(format!("{UNDO}{}.db", now.replace('.', ""))),
        )
        .map_err(|e| {
            format!("Hey could not save your present chats first, so nothing changed: {e}")
        })?;
        prune(&undo_files(path));

        // SQLite's own copy: one step, all or nothing, also while the CLI has the file open.
        let copy = rusqlite::backup::Backup::new(&new.0, &mut self.0).map_err(text)?;
        for _ in 0..50 {
            if copy.step(-1).map_err(text)? == rusqlite::backup::StepResult::Done {
                return Ok(settings);
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        Err("Another program uses the chat file. Nothing changed. Try again.".into())
    }
}

/// `files` oldest first: only the newest stay.
fn prune(files: &[PathBuf]) {
    for old in &files[..files.len().saturating_sub(KEEP)] {
        let _ = std::fs::remove_file(old);
    }
}

/// One backup per day, the 5 newest stay (`KEEP`), with the settings in it. A damaged file is never backed up, so it
/// cannot push out a good backup. Ok(true) = made one now. `folder` = the user's own folder. It is never
/// created: a drive that is not there must be an error, not a new folder somewhere else.
pub fn backup_daily(path: &Path, folder: Option<&Path>) -> Result<bool, String> {
    if let Some(f) = folder.filter(|f| !f.is_dir()) {
        return Err(format!("The folder {} was not found.", f.display()));
    }
    let c = Connection::open(path).map_err(|e| e.to_string())?;
    let day: String = c
        .query_row("SELECT date('now', 'localtime')", [], |r| r.get(0))
        .map_err(|e| e.to_string())?;
    let dir = folder.map_or_else(|| backup_dir(path), PathBuf::from);
    let to = dir.join(format!("hey-{day}.db"));
    if to.exists() {
        return Ok(false);
    }
    check(path, true, true)?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    write_backup(&c, path, &to)?;
    prune(&backups(&dir));
    Ok(true)
}

fn layout(p: &Path) -> Option<i64> {
    let c = Connection::open(p).ok()?;
    c.pragma_query_value(None, "user_version", |r| r.get(0))
        .ok()
}

/// A compact copy of the chat file, before an app update (PLAN 43).
pub fn copy_to(path: &Path, to: &Path) -> Result<(), String> {
    remove(to);
    let c = Connection::open(path).map_err(|e| e.to_string())?;
    c.execute("VACUUM INTO ?1", [to.to_string_lossy()])
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// After a failed app update: the copy goes back only if the new version changed the layout, because the
/// old version cannot read that. Else the file stays, with chats from the last minutes.
pub fn put_back(copy: &Path, path: &Path) -> Result<bool, String> {
    if !copy.exists() || layout(copy) == layout(path) {
        return Ok(false);
    }
    let tmp = path.with_extension("db.tmp");
    std::fs::copy(copy, &tmp).map_err(|e| e.to_string())?;
    remove(path);
    std::fs::rename(&tmp, path).map_err(|e| e.to_string())?;
    Ok(true)
}

fn write_message(tx: &Connection, m: &Message) -> R<Message> {
    let stats = (!m.stats.is_null()).then(|| m.stats.to_string());
    let id = if m.id == 0 {
        let created = if m.created_at > 0 {
            m.created_at
        } else {
            now_ms()
        };
        tx.execute(
            "INSERT INTO messages(chat_id, seq, role, content, reasoning, stats, versions, active, created_at)
             VALUES (?1, (SELECT COALESCE(MAX(seq), 0) + 1 FROM messages WHERE chat_id = ?1), ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![m.chat_id, m.role, m.content, m.reasoning, stats, m.versions.to_string(), m.active, created],
        )?;
        tx.last_insert_rowid()
    } else {
        tx.execute(
            "UPDATE messages SET content = ?2, reasoning = ?3, stats = ?4, versions = ?5, active = ?6 WHERE id = ?1",
            params![m.id, m.content, m.reasoning, stats, m.versions.to_string(), m.active],
        )?;
        m.id
    };
    tx.execute(
        "UPDATE chats SET updated_at = ?2 WHERE id = (SELECT chat_id FROM messages WHERE id = ?1)",
        params![id, now_ms()],
    )?;
    tx.query_row(
        &format!("SELECT {MSG_COLS} FROM messages WHERE id = ?1"),
        [id],
        msg_row,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> std::path::PathBuf {
        let p = std::env::temp_dir().join(format!("hey-db-{}-{name}.db", std::process::id()));
        for ext in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{ext}", p.display()));
        }
        p
    }

    /// A folder with a chat file that has one chat with 300 messages.
    fn folder(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("hey-bak-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("hey.db");
        let db = Db::open(&p).unwrap();
        let c = db.create_chat(&chat("old")).unwrap();
        for i in 0..300 {
            db.save_message(&msg(c.id, "user", &format!("word{i} {}", "x".repeat(200))))
                .unwrap();
        }
        p
    }

    fn titles(db: &Db) -> Vec<String> {
        db.list_chats(None)
            .unwrap()
            .into_iter()
            .map(|c| c.title)
            .collect()
    }

    #[test]
    fn attachments_lists_only_names_hey_makes() {
        let p = folder("att");
        let db = Db::open(&p).unwrap();
        for t in [
            "![a b.png](hey-attachment:00ff.png)\n\n![c](hey-attachment:ab12.jpg) text",
            "![x](hey-attachment:..\\\\hey.db) ![y](hey-attachment:../a.png) ![z](hey-attachment:C:a.png)",
        ] {
            db.save_message(&msg(1, "user", t)).unwrap();
        }
        let mut v: Vec<String> = db.attachments().unwrap().into_iter().collect();
        v.sort();
        assert_eq!(v, ["00ff.png", "ab12.jpg"]);
        drop(db);
        std::fs::remove_dir_all(p.parent().unwrap()).unwrap();
    }

    #[test]
    fn the_copy_goes_back_only_after_a_layout_change() {
        let p = folder("copyback");
        let copy = p.with_file_name("copy.db");
        copy_to(&p, &copy).unwrap();
        assert!(!put_back(&copy, &p).unwrap(), "same layout: nothing to do");
        let old = layout(&p);
        let c = Connection::open(&p).unwrap();
        c.pragma_update(None, "user_version", 999).unwrap();
        drop(c);
        assert!(put_back(&copy, &p).unwrap());
        assert_eq!(layout(&p), old);
    }

    #[test]
    fn one_backup_per_day_and_five_stay() {
        let p = folder("daily");
        let dir = p.with_file_name("backups");
        std::fs::create_dir_all(&dir).unwrap();
        for d in 1..=6 {
            let d = format!("2020-01-0{d}");
            std::fs::write(dir.join(format!("hey-{d}.db")), "x").unwrap();
        }
        let open = Db::open(&p).unwrap(); // the app keeps its file open
        assert!(backup_daily(&p, None).unwrap());
        assert!(!backup_daily(&p, None).unwrap());
        let left = backups(&backup_dir(&p));
        assert_eq!(left.len(), 5);
        assert!(left[0].ends_with("hey-2020-01-03.db"));
        let b = Db::open(&left[4]).unwrap();
        assert_eq!(titles(&b), ["old"]);
        assert_eq!(b.list_chats(Some("word299")).unwrap().len(), 1);
        drop((open, b));
        std::fs::remove_dir_all(p.parent().unwrap()).unwrap();
    }

    #[test]
    fn restore_brings_back_chats_and_settings_and_can_be_undone() {
        let p = folder("manual");
        let file = p.with_file_name("settings.json");
        let mut s = Settings {
            location: Some("Karachi".into()),
            ..Settings::default()
        };
        s.save_to(&file).unwrap();
        backup_daily(&p, None).unwrap();
        let daily = backups(&backup_dir(&p)).remove(0);
        let mut db = Db::open(&p).unwrap();
        let c = db.create_chat(&chat("newer")).unwrap();
        db.save_message(&msg(c.id, "user", "![a](hey-attachment:ab12.png)"))
            .unwrap();
        s.location = Some("Lahore".into());
        s.save_to(&file).unwrap();
        // Another program (the CLI) has the file open.
        let cli = Db::open(&p).unwrap();

        // Bad files change nothing and leave no copy.
        let bad = p.with_file_name("bad.db");
        std::fs::write(&bad, vec![b'z'; 9000]).unwrap();
        assert!(db.restore(&p, &bad).is_err());
        std::fs::remove_file(&bad).unwrap();
        let other = Connection::open(&bad).unwrap();
        other.execute_batch("CREATE TABLE x(y)").unwrap();
        drop(other);
        assert!(db.restore(&p, &bad).unwrap_err().contains("not a Hey"));
        std::fs::copy(&daily, &bad).unwrap();
        let newer = Connection::open(&bad).unwrap();
        newer.pragma_update(None, "user_version", 999).unwrap();
        drop(newer);
        assert!(db.restore(&p, &bad).unwrap_err().contains("newer Hey"));
        assert_eq!(titles(&db).len(), 2);
        assert!(undo_files(&p).is_empty());

        let got = db.restore(&p, &daily).unwrap().unwrap();
        assert_eq!(got.location.as_deref(), Some("Karachi"));
        assert_eq!(titles(&db), ["old"]);
        assert_eq!(titles(&cli), ["old"]);
        assert_eq!(db.list_chats(Some("word299")).unwrap().len(), 1);
        assert!(!has_settings(&db.0).unwrap(), "only backups hold settings");
        assert!(undo_attachments(&p).unwrap().contains("ab12.png"));
        let list = list_backups(&p, None);
        assert_eq!(list.len(), 2);
        assert!(list.iter().all(|b| b.settings));
        let undo = list.iter().find(|b| b.undo).unwrap().path.clone();

        let got = db.restore(&p, &undo).unwrap().unwrap();
        assert_eq!(got.location.as_deref(), Some("Lahore"));
        assert_eq!(titles(&db).len(), 2);

        // A backup of an older Hey: chats only.
        let old = p.with_file_name("old.db");
        copy_to(&p, &old).unwrap();
        for _ in 0..KEEP {
            assert_eq!(db.restore(&p, &old).unwrap(), None);
        }
        assert_eq!(undo_files(&p).len(), KEEP);
        drop((db, cli));
        assert!(Db::open_or_restore(&p, true, None).unwrap().1.is_none());
        std::fs::remove_dir_all(p.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_chosen_folder_gets_the_backup_and_repairs_the_chat_file() {
        let p = folder("chosen");
        let own = p.with_file_name("cloud");
        assert!(
            backup_daily(&p, Some(&own))
                .unwrap_err()
                .contains("not found")
        );
        assert!(!own.exists(), "a missing folder is never created");
        std::fs::create_dir(&own).unwrap();
        std::fs::write(own.join("mine.db"), "x").unwrap();
        for d in ["2020-01-01", "2020-01-02"] {
            std::fs::write(own.join(format!("hey-{d}.db")), "x").unwrap();
        }
        assert_eq!(last_backup(&backup_dir(&p)), None);
        assert!(backup_daily(&p, Some(&own)).unwrap());
        assert!(!backup_daily(&p, Some(&own)).unwrap());
        assert_eq!(backups(&own).len(), 3);
        assert!(own.join("mine.db").exists(), "other files stay");
        assert!(!backup_dir(&p).exists());
        assert!((now_ms() - last_backup(&own).unwrap()).abs() < 60_000);
        remove(&p);
        let (db, note) = Db::open_or_restore(&p, true, Some(&own)).unwrap();
        assert!(note.unwrap().contains("put back the backup"));
        assert_eq!(titles(&db), ["old"]);
        drop(db);
        std::fs::remove_dir_all(p.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_damaged_or_lost_file_comes_back_from_the_newest_good_backup() {
        let p = folder("restore");
        backup_daily(&p, None).unwrap();
        // The newest backup is itself damaged: the one before it is used.
        let b = backups(&backup_dir(&p)).remove(0);
        std::fs::rename(&b, b.with_file_name("hey-2020-01-02.db")).unwrap();
        std::fs::write(
            b.with_file_name("hey-2020-01-03.db"),
            "not a database, only text",
        )
        .unwrap();
        let len = std::fs::metadata(&p).unwrap().len() as usize;
        let mut holes = std::fs::read(&p).unwrap();
        holes[len / 4..len / 2].fill(0xAB);
        for (what, bytes, full) in [
            ("text", Some(vec![b'z'; 9000]), false),
            ("holes", Some(holes), true),
            ("empty", Some(vec![]), false),
            ("missing", None, false),
        ] {
            remove(&p);
            if let Some(b) = &bytes {
                std::fs::write(&p, b).unwrap();
            }
            let (db, note) = Db::open_or_restore(&p, full, None).unwrap();
            assert!(note.expect(what).contains("backup of 2020-01-02"), "{what}");
            assert_eq!(titles(&db), ["old"], "{what}");
            // Empty and missing files leave the older damaged copy ("holes") alone.
            let kept = std::fs::read(p.with_file_name("hey-damaged.db")).unwrap();
            assert_eq!(
                kept.len(),
                if what == "text" { 9000 } else { len },
                "{what}"
            );
            assert!(!p.with_file_name("hey-empty.db").exists());
        }
        // A good file is left alone, and a damaged one is never backed up.
        assert!(Db::open_or_restore(&p, true, None).unwrap().1.is_none());
        remove(&p);
        std::fs::write(&p, vec![b'z'; 9000]).unwrap();
        assert!(backup_daily(&p, None).is_err());
        assert_eq!(backups(&backup_dir(&p)).len(), 2);
        std::fs::remove_dir_all(p.parent().unwrap()).unwrap();
    }

    #[test]
    fn damage_without_a_backup_starts_a_new_file_and_a_new_user_sees_no_note() {
        let p = folder("nobackup");
        remove(&p);
        assert!(Db::open_or_restore(&p, true, None).unwrap().1.is_none());
        remove(&p);
        std::fs::write(&p, vec![b'z'; 9000]).unwrap();
        let (db, note) = Db::open_or_restore(&p, true, None).unwrap();
        assert!(note.unwrap().contains("no backup yet"));
        assert!(titles(&db).is_empty());
        drop(db);
        std::fs::remove_dir_all(p.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_wrong_search_index_is_built_again_without_the_backup() {
        let p = folder("fts");
        backup_daily(&p, None).unwrap();
        let db = Db::open(&p).unwrap();
        db.create_chat(&chat("newer than the backup")).unwrap();
        db.0.execute("DELETE FROM messages_fts_data WHERE id > 10", [])
            .unwrap();
        drop(db);
        let (db, note) = Db::open_or_restore(&p, true, None).unwrap();
        assert_eq!(note, None);
        assert_eq!(titles(&db).len(), 2);
        assert_eq!(db.list_chats(Some("word299")).unwrap().len(), 1);
        drop(db);
        std::fs::remove_dir_all(p.parent().unwrap()).unwrap();
    }

    /// `cargo test -p hey-core --release -- --ignored big_file --nocapture`
    #[test]
    #[ignore]
    fn big_file_times() {
        let p = folder("big");
        let db = Db::open(&p).unwrap();
        db.0.execute_batch(
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i < 20000)
             INSERT INTO messages(chat_id, seq, role, content, created_at)
             SELECT 1, i+300, 'user', hex(randomblob(20)) || replace(hex(zeroblob(1000)), '00', ' some words'), 1 FROM n;",
        )
        .unwrap();
        drop(db);
        let mb = std::fs::metadata(&p).unwrap().len() / 1_000_000;
        let t = std::time::Instant::now();
        check(&p, true, false).unwrap();
        let a = t.elapsed();
        backup_daily(&p, None).unwrap();
        println!("{mb} MB: check {a:?}, check + backup {:?}", t.elapsed() - a);
        std::fs::remove_dir_all(p.parent().unwrap()).unwrap();
    }

    fn chat(title: &str) -> Chat {
        Chat {
            id: 0,
            title: title.into(),
            model: Some("granite".into()),
            system_prompt: None,
            params: empty_obj(),
            thinking: None,
            pinned: false,
            created_at: 0,
            updated_at: 0,
            source: "app".into(),
        }
    }

    fn msg(chat_id: i64, role: &str, text: &str) -> Message {
        Message {
            id: 0,
            chat_id,
            seq: 0,
            role: role.into(),
            content: text.into(),
            reasoning: None,
            stats: Value::Null,
            versions: empty_arr(),
            active: 0,
            created_at: 0,
        }
    }

    #[test]
    fn migrates_fresh_and_existing_db() {
        let p = tmp("mig");
        let db = Db::open(&p).unwrap();
        assert_eq!(db.version().unwrap(), MIGRATIONS.len());
        let c = db.create_chat(&chat("kept")).unwrap();
        db.save_message(&msg(c.id, "user", "hello")).unwrap();
        drop(db);
        // Reopen: no migration runs again, the data stays.
        let db = Db::open(&p).unwrap();
        assert_eq!(db.version().unwrap(), MIGRATIONS.len());
        assert_eq!(db.get_chat(c.id).unwrap().unwrap().1.len(), 1);
        // A DB from an older version (user_version 0 with no tables) gets the full schema.
        let p0 = tmp("mig0");
        Connection::open(&p0)
            .unwrap()
            .execute_batch("CREATE TABLE unrelated(x)")
            .unwrap();
        assert_eq!(Db::open(&p0).unwrap().version().unwrap(), MIGRATIONS.len());
        // CLI chats: saved with their source, the newest one is found for `hey -C`.
        let db = Db::open(&p).unwrap();
        assert_eq!(db.last_cli_chat().unwrap(), None);
        let a = db
            .create_chat(&Chat {
                source: "cli".into(),
                ..chat("first")
            })
            .unwrap();
        let b = db
            .create_chat(&Chat {
                source: "cli".into(),
                ..chat("second")
            })
            .unwrap();
        assert_eq!(db.last_cli_chat().unwrap().unwrap().id, b.id);
        db.save_message(&msg(a.id, "user", "again")).unwrap(); // a message moves a chat to the top
        assert_eq!(db.last_cli_chat().unwrap().unwrap().id, a.id);
        assert_eq!(db.get_chat(c.id).unwrap().unwrap().0.source, "app");
        // The desktop list and its search leave them out; `hey chats list` has them.
        let all = db.list_chats(None).unwrap();
        let app = db.list_app_chats(None).unwrap();
        assert!(app.iter().any(|x| x.id == c.id) && app.iter().all(|x| x.source == "app"));
        assert_eq!(all.len(), app.len() + 2);
        assert_eq!(db.list_chats(Some("again")).unwrap().len(), 1);
        assert!(db.list_app_chats(Some("again")).unwrap().is_empty());
    }

    #[test]
    fn only_old_cli_chats_without_a_star_go_away() {
        let db = Db::open(&tmp("old")).unwrap();
        let day = 86_400_000;
        let now = now_ms();
        for (title, source, pinned, age) in [
            ("old cli", "cli", false, 31),
            ("new cli", "cli", false, 29),
            ("star cli", "cli", true, 90),
            ("old app", "app", false, 90),
        ] {
            let c = Chat {
                source: source.into(),
                pinned,
                ..chat(title)
            };
            let id = db.create_chat(&c).unwrap().id;
            db.0.execute(
                "UPDATE chats SET updated_at = ?2 WHERE id = ?1",
                [id, now - age * day],
            )
            .unwrap();
        }
        assert_eq!(db.delete_old_cli_chats(now).unwrap(), 1);
        let left = db.list_chats(None).unwrap();
        assert_eq!(left.len(), 3);
        assert!(left.iter().all(|c| c.title != "old cli"));
    }

    #[test]
    fn search_finds_chat_by_message_text() {
        let db = Db::open(&tmp("fts")).unwrap();
        let a = db.create_chat(&chat("Weather")).unwrap();
        let b = db.create_chat(&chat("Cooking")).unwrap();
        db.save_message(&msg(a.id, "user", "how does rain form"))
            .unwrap();
        let m = db
            .save_message(&msg(b.id, "assistant", "Boil the pasta for 9 minutes"))
            .unwrap();
        let ids = |q: &str| {
            db.list_chats(Some(q))
                .unwrap()
                .into_iter()
                .map(|c| c.id)
                .collect::<Vec<_>>()
        };
        assert_eq!(ids("rain"), vec![a.id]);
        assert_eq!(ids("PAST"), vec![b.id], "prefix and case-insensitive");
        assert_eq!(ids("cook"), vec![b.id], "title match");
        assert!(
            ids("\"-*(").is_empty(),
            "odd characters are plain text, not an error"
        );
        // Edited text is searchable; old text is gone.
        db.save_message(&Message {
            content: "Fry the rice".into(),
            ..m
        })
        .unwrap();
        assert!(ids("pasta").is_empty());
        assert_eq!(ids("rice"), vec![b.id]);
        // Deleting a chat removes its messages and its search hits.
        db.delete_chat(b.id).unwrap();
        assert!(ids("rice").is_empty());
    }

    #[test]
    fn delete_chats_keeps_starred_and_unlisted_ones() {
        let db = Db::open(&tmp("bulk")).unwrap();
        let [a, star, new] = ["a", "star", "new"].map(|t| db.create_chat(&chat(t)).unwrap().id);
        let patch = ChatPatch {
            pinned: Some(true),
            ..Default::default()
        };
        db.update_chat(star, &patch).unwrap();
        db.delete_chats(&[a, star]).unwrap();
        let mut left: Vec<i64> = db.list_chats(None).unwrap().iter().map(|c| c.id).collect();
        left.sort();
        assert_eq!(left, [star, new]);
    }

    #[test]
    fn order_patch_versions_and_import() {
        let db = Db::open(&tmp("ops")).unwrap();
        let a = db.create_chat(&chat("a")).unwrap();
        let b = db.create_chat(&chat("b")).unwrap();
        db.update_chat(
            a.id,
            &ChatPatch {
                pinned: Some(true),
                system_prompt: Some(Some("Be short".into())),
                ..Default::default()
            },
        )
        .unwrap();
        let list = db.list_chats(None).unwrap();
        assert_eq!(list[0].id, a.id, "pinned first");
        assert_eq!(list[0].system_prompt.as_deref(), Some("Be short"));
        let u = db.save_message(&msg(b.id, "user", "q1")).unwrap();
        let mut ans = msg(b.id, "assistant", "v2");
        ans.versions = serde_json::json!([{"content": "v1"}, {"content": "v2"}]);
        ans.active = 1;
        let ans = db.save_message(&ans).unwrap();
        assert_eq!((u.seq, ans.seq), (1, 2));
        let (_, msgs) = db.get_chat(b.id).unwrap().unwrap();
        assert_eq!(msgs[1].versions[0]["content"], "v1");
        assert_eq!(msgs[1].active, 1);
        db.delete_messages_after(b.id, 1).unwrap();
        assert_eq!(db.get_chat(b.id).unwrap().unwrap().1.len(), 1);
    }
}
