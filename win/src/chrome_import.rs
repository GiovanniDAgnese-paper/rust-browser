// Import of bookmarks and history from Chromium-based browsers on Windows.
use crate::store::Store;
use rusqlite::{Connection, OpenFlags};
use serde_json::Value;
use std::path::{Path, PathBuf};

const CHROME_EPOCH_OFFSET: i64 = 11_644_473_600;

pub struct Profile {
    pub label: String,
    pub dir: PathBuf,
}

#[derive(Default)]
pub struct Summary {
    pub bookmarks: usize,
    pub history: usize,
    pub notes: Vec<String>,
}

/// Finds the profiles of the Chromium browsers installed for this user.
pub fn find_profiles() -> Vec<Profile> {
    let mut roots: Vec<(&str, PathBuf)> = Vec::new();
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let base = PathBuf::from(local);
        roots.push(("Google Chrome", base.join("Google").join("Chrome").join("User Data")));
        roots.push(("Microsoft Edge", base.join("Microsoft").join("Edge").join("User Data")));
        roots.push(("Brave", base.join("BraveSoftware").join("Brave-Browser").join("User Data")));
        roots.push(("Chromium", base.join("Chromium").join("User Data")));
        roots.push(("Vivaldi", base.join("Vivaldi").join("User Data")));
    }
    if let Some(roaming) = std::env::var_os("APPDATA") {
        roots.push((
            "Opera",
            PathBuf::from(roaming)
                .join("Opera Software")
                .join("Opera Stable"),
        ));
    }

    let mut out = Vec::new();
    for (name, root) in roots {
        if !root.is_dir() {
            continue;
        }
        let mut dirs: Vec<PathBuf> = Vec::new();
        if is_profile(&root) {
            dirs.push(root.clone());
        }
        if let Ok(entries) = std::fs::read_dir(&root) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() && is_profile(&path) {
                    dirs.push(path);
                }
            }
        }
        for dir in dirs {
            let folder = dir
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("profilo")
                .to_string();
            let label = if folder == "Default" {
                format!("{} (predefinito)", name)
            } else {
                format!("{} — {}", name, folder)
            };
            out.push(Profile { label, dir });
        }
    }
    out
}

fn is_profile(dir: &Path) -> bool {
    ["Bookmarks", "History", "Preferences"]
        .iter()
        .any(|f| dir.join(f).is_file())
}

fn open_copy(path: &Path) -> Option<Connection> {
    if !path.is_file() {
        return None;
    }
    let tmp = std::env::temp_dir().join(format!(
        "rustbrowser-import-{}-{}",
        std::process::id(),
        path.file_name()?.to_string_lossy()
    ));
    let _ = std::fs::copy(path, &tmp);
    for suffix in ["-wal", "-shm"] {
        let src = PathBuf::from(format!("{}{}", path.to_string_lossy(), suffix));
        if src.is_file() {
            let _ = std::fs::copy(&src, format!("{}{}", tmp.to_string_lossy(), suffix));
        }
    }
    Connection::open_with_flags(&tmp, OpenFlags::SQLITE_OPEN_READ_ONLY).ok()
}

pub fn import_bookmarks(dir: &Path, db: &Store) -> usize {
    let Ok(text) = std::fs::read_to_string(dir.join("Bookmarks")) else {
        return 0;
    };
    let Ok(json) = serde_json::from_str::<Value>(&text) else {
        return 0;
    };
    let mut count = 0;
    if let Some(roots) = json.get("roots") {
        for key in ["bookmark_bar", "other", "synced"] {
            if let Some(root) = roots.get(key) {
                collect(root, "", db, &mut count);
            }
        }
    }
    count
}

fn collect(node: &Value, folder: &str, db: &Store, count: &mut usize) {
    let name = node.get("name").and_then(|v| v.as_str()).unwrap_or("");
    match node.get("type").and_then(|v| v.as_str()) {
        Some("url") => {
            if let Some(url) = node.get("url").and_then(|v| v.as_str()) {
                if url.starts_with("http://") || url.starts_with("https://") {
                    db.bookmark_add(url, name, folder);
                    *count += 1;
                }
            }
        }
        Some("folder") => {
            let sub = if folder.is_empty() {
                name.to_string()
            } else {
                format!("{}/{}", folder, name)
            };
            if let Some(children) = node.get("children").and_then(|v| v.as_array()) {
                for child in children {
                    collect(child, &sub, db, count);
                }
            }
        }
        _ => {}
    }
}

pub fn import_history(dir: &Path, db: &Store) -> Option<usize> {
    let conn = open_copy(&dir.join("History"))?;
    let mut st = conn
        .prepare("SELECT url, title, visit_count, last_visit_time FROM urls")
        .ok()?;
    let rows = st
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1).unwrap_or_default(),
                r.get::<_, i64>(2).unwrap_or(1),
                r.get::<_, i64>(3).unwrap_or(0),
            ))
        })
        .ok()?;
    let mut count = 0;
    for row in rows.flatten() {
        let (url, title, visits, last) = row;
        if !(url.starts_with("http://") || url.starts_with("https://")) {
            continue;
        }
        let when = if last > 0 {
            last / 1_000_000 - CHROME_EPOCH_OFFSET
        } else {
            crate::store::now()
        };
        db.history_import(&url, &title, visits.max(1), when);
        count += 1;
    }
    Some(count)
}

pub fn import_profile(dir: &Path, db: &Store) -> Summary {
    let mut summary = Summary::default();
    summary.bookmarks = import_bookmarks(dir, db);
    match import_history(dir, db) {
        Some(n) => summary.history = n,
        None => summary
            .notes
            .push("Cronologia non leggibile (profilo aperto nel browser?).".to_string()),
    }
    summary
        .notes
        .push(
            "Cookie e password non vengono importati: su Windows Chrome li cifra con DPAPI, \
             una chiave legata all'account Windows. Fai di nuovo l'accesso ai siti."
                .to_string(),
        );
    summary
}
