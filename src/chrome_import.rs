// Import of user data from a Chromium-based browser profile
// (Google Chrome, Chromium, Edge, Brave, Vivaldi, Opera).
use crate::store::Store;
use aes::cipher::{block_padding::Pkcs7, BlockDecryptMut, KeyIvInit};
use rusqlite::{Connection, OpenFlags};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;

type Aes128CbcDec = cbc::Decryptor<aes::Aes128>;
type Aes256CbcDec = cbc::Decryptor<aes::Aes256>;

const CHROME_EPOCH_OFFSET: i64 = 11_644_473_600;

pub struct Profile {
    pub label: String,
    pub dir: PathBuf,
}

#[derive(Default)]
pub struct ImportSummary {
    pub bookmarks: usize,
    pub history: usize,
    pub cookies: usize,
    pub notes: Vec<String>,
}

pub struct ImportedCookie {
    pub name: String,
    pub value: String,
    pub domain: String,
    pub path: String,
    pub max_age: i64,
    pub secure: bool,
    pub http_only: bool,
}

fn home() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
}

/// All Chrome-like profiles found on this machine.
pub fn find_profiles() -> Vec<Profile> {
    let browsers: [(&str, &str); 6] = [
        ("Google Chrome", ".config/google-chrome"),
        ("Chromium", ".config/chromium"),
        ("Microsoft Edge", ".config/microsoft-edge"),
        ("Brave", ".config/BraveSoftware/Brave-Browser"),
        ("Vivaldi", ".config/vivaldi"),
        ("Opera", ".config/opera"),
    ];
    let mut out = Vec::new();
    for (name, rel) in browsers {
        let root = home().join(rel);
        if !root.is_dir() {
            continue;
        }
        let mut dirs: Vec<PathBuf> = Vec::new();
        if is_profile(&root) {
            dirs.push(root.clone());
        }
        if let Ok(rd) = std::fs::read_dir(&root) {
            for e in rd.flatten() {
                let p = e.path();
                if p.is_dir() && is_profile(&p) {
                    dirs.push(p);
                }
            }
        }
        for d in dirs {
            let label = match d.file_name().and_then(|s| s.to_str()) {
                Some("Default") => format!("{} (predefinito)", name),
                Some(p) => format!("{} — {}", name, p),
                None => name.to_string(),
            };
            out.push(Profile { label, dir: d });
        }
    }
    out
}

fn is_profile(dir: &Path) -> bool {
    ["Bookmarks", "History", "Cookies", "Login Data"]
        .iter()
        .any(|f| dir.join(f).is_file())
}

fn open_readonly(path: &Path) -> Option<Connection> {
    if !path.is_file() {
        return None;
    }
    // Copy first: Chrome may hold a lock on the live database.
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

// ---------------------------------------------------------------- bookmarks

pub fn import_bookmarks(dir: &Path, db: &Store) -> usize {
    let path = dir.join("Bookmarks");
    let Ok(text) = std::fs::read_to_string(&path) else {
        return 0;
    };
    let Ok(json) = serde_json::from_str::<Value>(&text) else {
        return 0;
    };
    let mut count = 0;
    let walk = |node: &Value, folder: &str, count: &mut usize| {
        collect_bookmark_node(node, folder, db, count);
    };
    if let Some(roots) = json.get("roots") {
        for key in ["bookmark_bar", "other", "synced"] {
            if let Some(root) = roots.get(key) {
                walk(root, "", &mut count);
            }
        }
    }
    count
}

fn collect_bookmark_node(node: &Value, folder: &str, db: &Store, count: &mut usize) {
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
                    collect_bookmark_node(child, &sub, db, count);
                }
            }
        }
        _ => {}
    }
}

// ---------------------------------------------------------------- history

pub fn import_history(dir: &Path, db: &Store) -> Option<usize> {
    let conn = open_readonly(&dir.join("History"))?;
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

// ---------------------------------------------------------------- cookies

fn derive_key(password: &str) -> Vec<u8> {
    let mut key = [0u8; 16];
    pbkdf2::pbkdf2_hmac::<sha1::Sha1>(password.as_bytes(), b"saltysalt", 1, &mut key);
    key.to_vec()
}

/// Password Chrome uses to protect the cookie database on Linux.
fn safe_storage_key() -> (Vec<u8>, String) {
    for args in [
        vec!["lookup", "application", "chrome"],
        vec!["lookup", "application", "chromium"],
        vec!["lookup", "xdg:schema", "chrome_libsecret_os_crypt_password_v2"],
        vec!["lookup", "xdg:schema", "chrome_libsecret_os_crypt_password_v1"],
    ] {
        if let Ok(out) = Command::new("secret-tool").args(&args).output() {
            if out.status.success() {
                let pw = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if !pw.is_empty() {
                    return (derive_key(&pw), "portachiavi di sistema".to_string());
                }
            }
        }
    }
    (derive_key("peanuts"), "chiave di base (peanuts)".to_string())
}

fn decrypt(enc: &[u8], key: &[u8]) -> Option<Vec<u8>> {
    if enc.len() < 4 {
        return None;
    }
    let prefix = &enc[..3];
    if prefix != b"v10" && prefix != b"v11" {
        // v20 = app-bound encryption (Windows); not portable.
        return None;
    }
    let ct = &enc[3..];
    if ct.is_empty() || ct.len() % 16 != 0 {
        return None;
    }
    let iv = [0x20u8; 16];
    if key.len() == 32 {
        Aes256CbcDec::new_from_slices(key, &iv)
            .ok()?
            .decrypt_padded_vec_mut::<Pkcs7>(ct)
            .ok()
    } else {
        Aes128CbcDec::new_from_slices(key, &iv)
            .ok()?
            .decrypt_padded_vec_mut::<Pkcs7>(ct)
            .ok()
    }
}

fn decode_plain(raw: Vec<u8>) -> Option<String> {
    if let Ok(s) = String::from_utf8(raw.clone()) {
        if !s.chars().any(|c| c.is_control() && c != '\t') {
            return Some(s);
        }
    }
    // Chrome >= v24 prefixes the value with a 32 byte SHA256(host_key).
    if raw.len() > 32 {
        if let Ok(s) = String::from_utf8(raw[32..].to_vec()) {
            return Some(s);
        }
    }
    None
}

pub fn cookies(dir: &Path) -> (Vec<ImportedCookie>, Vec<String>) {
    let mut notes = Vec::new();
    let Some(conn) = open_readonly(&dir.join("Cookies")) else {
        return (Vec::new(), vec!["Nessun database Cookies trovato.".to_string()]);
    };
    let (key, origin) = safe_storage_key();
    notes.push(format!("Chiave cookie letta dal {}", origin));
    let mut st = match conn.prepare(
        "SELECT host_key, name, path, expires_utc, is_secure, is_httponly, value, encrypted_value
         FROM cookies",
    ) {
        Ok(s) => s,
        Err(e) => {
            notes.push(format!("Tabella cookies non leggibile: {}", e));
            return (Vec::new(), notes);
        }
    };
    let rows = st
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2).unwrap_or_else(|_| "/".to_string()),
                r.get::<_, i64>(3).unwrap_or(0),
                r.get::<_, i64>(4).unwrap_or(0),
                r.get::<_, i64>(5).unwrap_or(0),
                r.get::<_, Vec<u8>>(6).unwrap_or_default(),
                r.get::<_, Vec<u8>>(7).unwrap_or_default(),
            ))
        })
        .ok();

    let mut out = Vec::new();
    let mut undecryptable = 0;
    let now = crate::store::now();
    if let Some(rows) = rows {
        for row in rows.flatten() {
            let (domain, name, path, expires, secure, http_only, plain, enc) = row;
            let value = if !plain.is_empty() {
                Some(String::from_utf8_lossy(&plain).to_string())
            } else {
                decrypt(&enc, &key).and_then(decode_plain)
            };
            let Some(value) = value else {
                undecryptable += 1;
                continue;
            };
            let expires_unix = if expires > 0 {
                expires / 1_000_000 - CHROME_EPOCH_OFFSET
            } else {
                0
            };
            let max_age = if expires_unix > now {
                expires_unix - now
            } else {
                0
            };
            if expires_unix != 0 && expires_unix <= now {
                continue; // expired
            }
            out.push(ImportedCookie {
                name,
                value,
                domain,
                path: if path.is_empty() { "/".to_string() } else { path },
                max_age,
                secure: secure != 0,
                http_only: http_only != 0,
            });
        }
    }
    if undecryptable > 0 {
        notes.push(format!(
            "{} cookie non decifrabili (chiave diversa o cifratura non supportata).",
            undecryptable
        ));
    }
    (out, notes)
}

// ---------------------------------------------------------------- everything

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_profile() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rustbrowser-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn cookie_crypto_roundtrip() {
        use aes::cipher::BlockEncryptMut;
        let key = derive_key("peanuts");
        let iv = [0x20u8; 16];
        let plain = b"session-token-123";
        let enc = cbc::Encryptor::<aes::Aes128>::new_from_slices(&key, &iv)
            .unwrap()
            .encrypt_padded_vec_mut::<Pkcs7>(plain);
        let mut blob = b"v10".to_vec();
        blob.extend_from_slice(&enc);
        assert_eq!(
            decrypt(&blob, &key).and_then(decode_plain).as_deref(),
            Some("session-token-123")
        );
        // App-bound encryption (v20) must be refused, not guessed.
        assert!(decrypt(b"v20xxxxxxxxxxxxxxxxx", &key).is_none());
    }

    #[test]
    fn imports_bookmarks_and_history() {
        let dir = temp_profile();
        std::fs::write(
            dir.join("Bookmarks"),
            r#"{"roots":{"bookmark_bar":{"type":"folder","name":"Barra","children":[
                {"type":"url","name":"Rust","url":"https://www.rust-lang.org/"},
                {"type":"folder","name":"Sub","children":[
                    {"type":"url","name":"Docs","url":"https://doc.rust-lang.org/"}]}]}}}"#,
        )
        .unwrap();
        {
            let conn = Connection::open(dir.join("History")).unwrap();
            conn.execute_batch(
                "CREATE TABLE urls (url TEXT, title TEXT, visit_count INTEGER, last_visit_time INTEGER);\
                 INSERT INTO urls VALUES ('https://example.com/','Esempio',7,13400000000000000);",
            )
            .unwrap();
        }
        std::env::set_var("XDG_DATA_HOME", dir.join("data"));
        let db = Store::open();
        assert_eq!(import_bookmarks(&dir, &db), 2);
        assert_eq!(import_history(&dir, &db), Some(1));
        let bms = db.bookmarks();
        assert_eq!(bms.len(), 2);
        assert!(bms.iter().any(|b| b.folder == "Barra/Sub"));
        let h = db.history_search("example", 10);
        assert_eq!(h.len(), 1);
        assert_eq!(h[0].count, 7);
        assert!(h[0].visited > 1_600_000_000);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

pub fn import_profile(dir: &Path, db: &Store, bm: bool, hist: bool, ck: bool) -> (ImportSummary, Vec<ImportedCookie>) {
    let mut summary = ImportSummary::default();
    if bm {
        summary.bookmarks = import_bookmarks(dir, db);
        if summary.bookmarks == 0 {
            summary.notes.push("Nessun segnalibro importato.".to_string());
        }
    }
    if hist {
        match import_history(dir, db) {
            Some(n) => summary.history = n,
            None => summary
                .notes
                .push("Cronologia non leggibile (profilo aperto in Chrome?).".to_string()),
        }
    }
    let mut cookie_list = Vec::new();
    if ck {
        let (list, notes) = cookies(dir);
        summary.cookies = list.len();
        summary.notes.extend(notes);
        cookie_list = list;
    }
    summary
        .notes
        .push("Le password di Chrome non vengono importate automaticamente.".to_string());
    (summary, cookie_list)
}
