// SQLite storage for the Windows build: bookmarks, history, downloads, settings.
use rusqlite::{params, Connection, OptionalExtension};
use std::env;
use std::fs;
use std::path::PathBuf;

pub fn data_dir() -> PathBuf {
    if let Some(local) = env::var_os("LOCALAPPDATA") {
        return PathBuf::from(local).join("RustBrowser");
    }
    let home = env::var_os("USERPROFILE")
        .or_else(|| env::var_os("HOME"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    home.join(".rust-browser")
}

pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[derive(Clone, Debug)]
pub struct Bookmark {
    pub url: String,
    pub title: String,
    pub folder: String,
}

#[derive(Clone, Debug)]
#[allow(dead_code)]
pub struct HistoryEntry {
    pub url: String,
    pub title: String,
    pub visited: i64,
    pub count: i64,
}

#[derive(Clone, Debug)]
#[allow(dead_code)]
pub struct DownloadEntry {
    pub url: String,
    pub path: String,
    pub ts: i64,
}

pub struct Store {
    conn: Connection,
}

impl Store {
    pub fn open() -> Store {
        let dir = data_dir();
        let _ = fs::create_dir_all(&dir);
        let conn = Connection::open(dir.join("browser.db")).expect("browser.db");
        conn.execute_batch(
            "PRAGMA journal_mode=WAL;
             CREATE TABLE IF NOT EXISTS bookmarks (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                url TEXT NOT NULL UNIQUE,
                title TEXT NOT NULL DEFAULT '',
                folder TEXT NOT NULL DEFAULT '',
                added INTEGER NOT NULL DEFAULT 0
             );
             CREATE TABLE IF NOT EXISTS history (
                url TEXT PRIMARY KEY,
                title TEXT NOT NULL DEFAULT '',
                visited INTEGER NOT NULL DEFAULT 0,
                count INTEGER NOT NULL DEFAULT 1
             );
             CREATE TABLE IF NOT EXISTS downloads (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                url TEXT NOT NULL DEFAULT '',
                path TEXT NOT NULL DEFAULT '',
                ts INTEGER NOT NULL DEFAULT 0
             );
             CREATE TABLE IF NOT EXISTS meta (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL DEFAULT ''
             );",
        )
        .expect("schema");
        Store { conn }
    }

    pub fn bookmarks(&self) -> Vec<Bookmark> {
        let mut st = self
            .conn
            .prepare("SELECT url, title, folder FROM bookmarks ORDER BY added DESC")
            .unwrap();
        let rows = st
            .query_map([], |r| {
                Ok(Bookmark {
                    url: r.get(0)?,
                    title: r.get(1)?,
                    folder: r.get(2)?,
                })
            })
            .unwrap();
        rows.filter_map(|r| r.ok()).collect()
    }

    pub fn bookmark_add(&self, url: &str, title: &str, folder: &str) {
        let _ = self.conn.execute(
            "INSERT OR IGNORE INTO bookmarks (url, title, folder, added) VALUES (?1, ?2, ?3, ?4)",
            params![url, title, folder, now()],
        );
    }

    pub fn bookmark_remove(&self, url: &str) {
        let _ = self
            .conn
            .execute("DELETE FROM bookmarks WHERE url = ?1", params![url]);
    }

    pub fn bookmark_has(&self, url: &str) -> bool {
        self.conn
            .query_row("SELECT 1 FROM bookmarks WHERE url = ?1", params![url], |_| Ok(()))
            .optional()
            .unwrap_or(None)
            .is_some()
    }

    pub fn history_add(&self, url: &str, title: &str) {
        if !(url.starts_with("http://") || url.starts_with("https://")) {
            return;
        }
        let _ = self.conn.execute(
            "INSERT INTO history (url, title, visited, count) VALUES (?1, ?2, ?3, 1)
             ON CONFLICT(url) DO UPDATE SET
                visited = excluded.visited,
                count = history.count + 1,
                title = CASE WHEN excluded.title <> '' THEN excluded.title ELSE history.title END",
            params![url, title, now()],
        );
    }

    pub fn history_import(&self, url: &str, title: &str, count: i64, visited: i64) {
        let _ = self.conn.execute(
            "INSERT INTO history (url, title, visited, count) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(url) DO UPDATE SET
                visited = MAX(history.visited, excluded.visited),
                count = MAX(history.count, excluded.count)",
            params![url, title, visited, count],
        );
    }

    pub fn history_search(&self, query: &str, limit: usize) -> Vec<HistoryEntry> {
        let like = format!("%{}%", query.trim());
        let mut st = self
            .conn
            .prepare(
                "SELECT url, title, visited, count FROM history
                 WHERE (?1 = '%%' OR url LIKE ?1 OR title LIKE ?1)
                 ORDER BY visited DESC LIMIT ?2",
            )
            .unwrap();
        let rows = st
            .query_map(params![like, limit as i64], |r| {
                Ok(HistoryEntry {
                    url: r.get(0)?,
                    title: r.get(1)?,
                    visited: r.get(2)?,
                    count: r.get(3)?,
                })
            })
            .unwrap();
        rows.filter_map(|r| r.ok()).collect()
    }

    pub fn history_clear(&self) {
        let _ = self.conn.execute("DELETE FROM history", []);
    }

    pub fn history_delete(&self, url: &str) {
        let _ = self
            .conn
            .execute("DELETE FROM history WHERE url = ?1", params![url]);
    }

    pub fn download_add(&self, url: &str, path: &str) {
        let _ = self.conn.execute(
            "INSERT INTO downloads (url, path, ts) VALUES (?1, ?2, ?3)",
            params![url, path, now()],
        );
    }

    pub fn downloads(&self) -> Vec<DownloadEntry> {
        let mut st = self
            .conn
            .prepare("SELECT url, path, ts FROM downloads ORDER BY ts DESC LIMIT 500")
            .unwrap();
        let rows = st
            .query_map([], |r| {
                Ok(DownloadEntry {
                    url: r.get(0)?,
                    path: r.get(1)?,
                    ts: r.get(2)?,
                })
            })
            .unwrap();
        rows.filter_map(|r| r.ok()).collect()
    }

    pub fn meta_get(&self, key: &str) -> Option<String> {
        self.conn
            .query_row("SELECT value FROM meta WHERE key = ?1", params![key], |r| r.get(0))
            .optional()
            .unwrap_or(None)
    }

    pub fn meta_set(&self, key: &str, value: &str) {
        let _ = self.conn.execute(
            "INSERT INTO meta (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        );
    }

    pub fn setting(&self, key: &str, default: &str) -> String {
        self.meta_get(key).unwrap_or_else(|| default.to_string())
    }
}
