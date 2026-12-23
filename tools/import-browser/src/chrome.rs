//! Chrome: History (SQLite), Bookmarks (JSON) and Cookies (SQLite).
//!
//! Cookie values start with a prefix. "v10" and "v11" are AES-256-GCM with a key that Local State holds, wrapped by
//! Windows data protection for this user: opened here with the normal Windows call. "v20" is Chrome 127's app-bound
//! encryption: only Chrome's own elevation service may open it, on purpose. Those are counted and never copied, and
//! nothing here tries to get around it.

use crate::copyset::{changed, open_copy};
use crate::model::{is_web, Bookmark, Cookie, Export, Stats, Visit};
use crate::win::{unprotect, Gcm};
use base64::Engine;
use rusqlite::Connection;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

/// Microseconds between 1601-01-01 and 1970-01-01.
const WEBKIT_US: i64 = 11_644_473_600_000_000;

pub fn default_root() -> PathBuf {
    PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default())
        .join("Google")
        .join("Chrome")
        .join("User Data")
}

fn cookie_file(profile: &Path) -> PathBuf {
    let n = profile.join("Network").join("Cookies");
    if n.is_file() {
        n
    } else {
        profile.join("Cookies")
    }
}

pub struct Listed {
    pub name: String,
    pub cookies: Option<usize>,
    pub changed: i64,
}

/// The profile folders under `root` (the "User Data" folder) that have a History or a cookie file.
pub fn list(root: &Path) -> Vec<Listed> {
    let mut v = Vec::new();
    let Ok(rd) = std::fs::read_dir(root) else {
        return v;
    };
    for e in rd.flatten() {
        let p = e.path();
        let cj = cookie_file(&p);
        if !cj.is_file() && !p.join("History").is_file() {
            continue;
        }
        let cookies = tempfile::tempdir().ok().and_then(|t| {
            // A count without the newest rows would be a wrong one: not readable.
            let (c, None) = open_copy(&cj, t.path()).ok()? else {
                return None;
            };
            c.query_row("SELECT COUNT(*) FROM cookies", [], |r| r.get::<_, i64>(0))
                .ok()
                .map(|n| n as usize)
        });
        v.push(Listed {
            name: e.file_name().to_string_lossy().into_owned(),
            cookies,
            changed: changed(&cj),
        });
    }
    v.sort_by(|a, b| a.name.cmp(&b.name));
    v
}

/// The profile key from Local State (`os_crypt.encrypted_key`: base64 of "DPAPI" + a wrapped key).
fn profile_key(root: &Path) -> Result<Vec<u8>, String> {
    let text = fb_read(&root.join("Local State"))?;
    let j: serde_json::Value =
        serde_json::from_slice(&text).map_err(|_| "Local State is not JSON".to_string())?;
    let b64 = j["os_crypt"]["encrypted_key"]
        .as_str()
        .ok_or("Local State holds no os_crypt key")?;
    let raw = base64::engine::general_purpose::STANDARD
        .decode(b64)
        .map_err(|_| "the key is not base64")?;
    let blob = raw
        .strip_prefix(b"DPAPI")
        .ok_or("the key is not a Windows data-protection key")?;
    unprotect(blob)
        .ok_or_else(|| "Windows would not open the profile key for this user".to_string())
}

fn fb_read(p: &Path) -> Result<Vec<u8>, String> {
    std::fs::read(p).map_err(|e| {
        format!(
            "could not read {}: {}",
            p.file_name().unwrap_or_default().to_string_lossy(),
            e.kind()
        )
    })
}

pub fn read(root: &Path, profile: &Path) -> Result<(Export, Stats), String> {
    let tmp = tempfile::tempdir().map_err(|e| e.to_string())?;
    let mut st = Stats::default();
    let mut ex = Export {
        version: 1,
        source: "chrome",
        cookies: vec![],
        bookmarks: vec![],
        history: vec![],
    };
    let cj = cookie_file(profile);
    if cj.is_file() {
        match open_copy(&cj, tmp.path()) {
            Ok((c, note)) => {
                st.notes.extend(note);
                let key = profile_key(root)
                    .map(|k| Gcm::new(&k))
                    .map_err(|e| st.notes.push(e))
                    .ok()
                    .flatten();
                cookies(&c, key.as_ref(), &mut ex, &mut st);
            }
            Err(e) => st.notes.push(e),
        }
    } else {
        st.notes.push("no Cookies file in this profile".into());
    }
    let h = profile.join("History");
    if h.is_file() {
        match open_copy(&h, tmp.path()) {
            Ok((c, note)) => {
                st.notes.extend(note);
                history(&c, &mut ex);
            }
            Err(e) => st.notes.push(e),
        }
    } else {
        st.notes.push("no History file in this profile".into());
    }
    match fb_read(&profile.join("Bookmarks")) {
        Ok(b) => bookmarks(&b, &mut ex),
        Err(e) => st.notes.push(e),
    }
    Ok((ex, st))
}

fn same_site(n: i64) -> &'static str {
    match n {
        0 => "none",
        1 => "lax",
        2 => "strict",
        _ => "unspecified",
    }
}

fn cookies(c: &Connection, key: Option<&Gcm>, ex: &mut Export, st: &mut Stats) {
    // A cookie partitioned by its top site (CHIPS) belongs to that one site: it is never copied as a plain cookie.
    let partition = if c
        .prepare("SELECT top_frame_site_key FROM cookies LIMIT 0")
        .is_ok()
    {
        "COALESCE(top_frame_site_key, '')"
    } else {
        "''"
    };
    let sql = format!(
        "SELECT host_key, name, value, encrypted_value, path, expires_utc, is_secure, is_httponly, samesite, has_expires, {partition} \
         FROM cookies"
    );
    let Ok(mut q) = c.prepare(&sql) else {
        st.notes.push("the cookie file has no cookies table".into());
        return;
    };
    let Ok(rows) = q.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, Vec<u8>>(3)?,
            r.get::<_, String>(4)?,
            r.get::<_, i64>(5)?,
            r.get::<_, i64>(6)? != 0,
            r.get::<_, i64>(7)? != 0,
            r.get::<_, i64>(8)?,
            r.get::<_, i64>(9)? != 0,
            r.get::<_, String>(10)?,
        ))
    }) else {
        return;
    };
    for (host, name, plain, enc, path, exp, secure, http_only, ss, has_exp, top) in rows.flatten() {
        st.cookie_rows += 1;
        if !top.is_empty() {
            st.partitioned += 1;
            continue;
        }
        let value = if enc.is_empty() {
            Some(plain)
        } else if enc.starts_with(b"v20") {
            st.app_bound += 1;
            continue;
        } else if enc.starts_with(b"v10") || enc.starts_with(b"v11") {
            key.and_then(|k| k.open(&enc[3..]))
                .and_then(|p| text_of(p, &host))
        } else {
            None
        };
        let Some(value) = value else {
            st.unreadable += 1;
            continue;
        };
        let expires = if has_exp && exp > 0 {
            Some((exp - WEBKIT_US) / 1_000_000)
        } else {
            None
        };
        ex.cookies.push(Cookie {
            host,
            name,
            value,
            path,
            expires,
            secure,
            http_only,
            same_site: same_site(ss),
        });
    }
}

/// Chrome's database version 24 and later puts SHA-256(host_key) in front of the value before sealing it.
fn text_of(mut p: Vec<u8>, host: &str) -> Option<String> {
    if p.len() >= 32 && p[..32] == Sha256::digest(host.as_bytes())[..] {
        p.drain(..32);
    }
    String::from_utf8(p).ok()
}

fn history(c: &Connection, ex: &mut Export) {
    let Ok(mut q) = c.prepare("SELECT url, COALESCE(title, ''), visit_count, last_visit_time FROM urls WHERE visit_count > 0")
    else {
        return;
    };
    let Ok(rows) = q.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, i64>(2)?,
            r.get::<_, i64>(3)?,
        ))
    }) else {
        return;
    };
    for (url, title, n, t) in rows.flatten() {
        if is_web(&url) && n > 0 && t > WEBKIT_US {
            ex.history.push(Visit {
                url,
                title,
                visits: n as u64,
                last_visit: (t - WEBKIT_US) / 1000,
            });
        }
    }
}

fn bookmarks(json: &[u8], ex: &mut Export) {
    let Ok(j) = serde_json::from_slice::<serde_json::Value>(json) else {
        return;
    };
    let Some(roots) = j["roots"].as_object() else {
        return;
    };
    let mut seen = std::collections::HashSet::new();
    for (_, root) in roots {
        // A root's own children have no folder; a folder one level down names its bookmarks; deeper ones keep
        // the name of the folder that holds them.
        walk(root["children"].as_array(), "", ex, &mut seen);
    }
}

fn walk(
    list: Option<&Vec<serde_json::Value>>,
    folder: &str,
    ex: &mut Export,
    seen: &mut std::collections::HashSet<(String, String)>,
) {
    for n in list.into_iter().flatten() {
        match n["type"].as_str() {
            Some("url") => {
                let url = n["url"].as_str().unwrap_or_default();
                if is_web(url) && seen.insert((url.to_string(), folder.to_string())) {
                    ex.bookmarks.push(Bookmark {
                        url: url.to_string(),
                        title: n["name"].as_str().unwrap_or_default().to_string(),
                        folder: folder.to_string(),
                    });
                }
            }
            Some("folder") => walk(
                n["children"].as_array(),
                n["name"].as_str().unwrap_or_default(),
                ex,
                seen,
            ),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::Security::Cryptography::{CryptProtectData, CRYPT_INTEGER_BLOB};

    fn protect(b: &[u8]) -> Vec<u8> {
        let input = CRYPT_INTEGER_BLOB {
            cbData: b.len() as u32,
            pbData: b.as_ptr().cast_mut(),
        };
        let mut out = CRYPT_INTEGER_BLOB {
            cbData: 0,
            pbData: std::ptr::null_mut(),
        };
        // SAFETY: valid blobs; the output is copied and freed.
        unsafe {
            CryptProtectData(
                &input,
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                0,
                &mut out,
            );
            let v = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
            windows_sys::Win32::Foundation::LocalFree(out.pbData.cast());
            v
        }
    }

    // Seals a value with the test's own key, through the same CNG calls (encrypt side, test only).
    fn seal(key: &[u8; 32], plain: &[u8]) -> Vec<u8> {
        use windows_sys::Win32::Security::Cryptography::*;
        let nonce = [7u8; 12];
        let mut tag = [0u8; 16];
        let mut out = vec![0u8; plain.len()];
        // SAFETY: valid handles and buffers for the length of each call; handles are released.
        unsafe {
            let mut alg: BCRYPT_ALG_HANDLE = std::ptr::null_mut();
            BCryptOpenAlgorithmProvider(&mut alg, BCRYPT_AES_ALGORITHM, std::ptr::null(), 0);
            let mode: Vec<u8> = "ChainingModeGCM\0"
                .encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect();
            BCryptSetProperty(
                alg,
                BCRYPT_CHAINING_MODE,
                mode.as_ptr(),
                mode.len() as u32,
                0,
            );
            let mut k: BCRYPT_KEY_HANDLE = std::ptr::null_mut();
            BCryptGenerateSymmetricKey(alg, &mut k, std::ptr::null_mut(), 0, key.as_ptr(), 32, 0);
            let mut info: BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO = std::mem::zeroed();
            info.cbSize = size_of::<BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO>() as u32;
            info.dwInfoVersion = 1;
            info.pbNonce = nonce.as_ptr().cast_mut();
            info.cbNonce = 12;
            info.pbTag = tag.as_mut_ptr();
            info.cbTag = 16;
            let mut n = 0u32;
            BCryptEncrypt(
                k,
                plain.as_ptr(),
                plain.len() as u32,
                (&raw mut info).cast(),
                std::ptr::null_mut(),
                0,
                out.as_mut_ptr(),
                out.len() as u32,
                &mut n,
                0,
            );
            BCryptDestroyKey(k);
            BCryptCloseAlgorithmProvider(alg, 0);
        }
        let mut v = nonce.to_vec();
        v.extend(out);
        v.extend(tag);
        v
    }

    fn fixture(root: &Path) -> PathBuf {
        let key = [9u8; 32];
        let mut wrapped = b"DPAPI".to_vec();
        wrapped.extend(protect(&key));
        let ls = serde_json::json!({"os_crypt": {"encrypted_key": base64::engine::general_purpose::STANDARD.encode(wrapped)}});
        std::fs::write(root.join("Local State"), ls.to_string()).unwrap();
        let p = root.join("Default");
        std::fs::create_dir_all(p.join("Network")).unwrap();
        let c = Connection::open(p.join("Network").join("Cookies")).unwrap();
        c.execute_batch(
            "CREATE TABLE cookies (host_key TEXT, name TEXT, value TEXT, encrypted_value BLOB, path TEXT, expires_utc INTEGER, \
             is_secure INTEGER, is_httponly INTEGER, samesite INTEGER, has_expires INTEGER);",
        )
        .unwrap();
        let mut host_hashed = Sha256::digest(b".new.com").to_vec();
        host_hashed.extend(b"hashed-value");
        let rows: Vec<(&str, Vec<u8>, i64, i64)> = vec![
            (
                ".old.com",
                [b"v10".to_vec(), seal(&key, b"old-value")].concat(),
                13_700_000_000_000_000,
                1,
            ),
            (
                ".new.com",
                [b"v11".to_vec(), seal(&key, &host_hashed)].concat(),
                0,
                0,
            ),
            (
                ".gone.com",
                [b"v20".to_vec(), vec![1; 40]].concat(),
                13_700_000_000_000_000,
                1,
            ),
            (
                ".bad.com",
                [b"v10".to_vec(), vec![2; 40]].concat(),
                13_700_000_000_000_000,
                1,
            ),
        ];
        for (h, enc, exp, has) in rows {
            c.execute(
                "INSERT INTO cookies VALUES (?1, 'n', '', ?2, '/', ?3, 1, 1, 0, ?4)",
                rusqlite::params![h, enc, exp, has],
            )
            .unwrap();
        }
        c.execute(
            "INSERT INTO cookies VALUES ('plain.com','n','pv',x'','/',0,0,0,-1,0)",
            [],
        )
        .unwrap();
        let h = Connection::open(p.join("History")).unwrap();
        h.execute_batch(
            "CREATE TABLE urls (id INTEGER PRIMARY KEY, url TEXT, title TEXT, visit_count INTEGER, last_visit_time INTEGER);
             INSERT INTO urls VALUES (1,'https://a.com/','A',4,13340000000000000);
             INSERT INTO urls VALUES (2,'chrome://settings/','S',9,13340000000000000);
             INSERT INTO urls VALUES (3,'https://b.com/','B',0,13340000000000000);",
        )
        .unwrap();
        let bm = serde_json::json!({"roots": {
            "bookmark_bar": {"children": [
                {"type":"url","name":"Top","url":"https://top.com/"},
                {"type":"folder","name":"Dev","children":[
                    {"type":"url","name":"In","url":"https://in.com/"},
                    {"type":"url","name":"JS","url":"javascript:alert(1)"}]}]},
            "other": {"children": []}}});
        std::fs::write(p.join("Bookmarks"), bm.to_string()).unwrap();
        p
    }

    #[test]
    fn reads_v10_v11_counts_v20_and_never_copies_it() {
        let root = tempfile::tempdir().unwrap();
        let p = fixture(root.path());
        let (ex, st) = read(root.path(), &p).unwrap();
        assert_eq!(st.cookie_rows, 5);
        assert_eq!(st.app_bound, 1, "the v20 value is counted");
        assert_eq!(st.unreadable, 1, "a value with a bad tag is counted");
        assert_eq!(ex.cookies.len(), 3);
        assert!(ex
            .cookies
            .iter()
            .all(|c| c.host != ".gone.com" && c.host != ".bad.com"));
        let by = |h: &str| ex.cookies.iter().find(|c| c.host == h).unwrap();
        assert_eq!(by(".old.com").value, "old-value");
        assert_eq!(
            by(".old.com").expires,
            Some(13_700_000_000 - 11_644_473_600)
        );
        assert!(by(".old.com").http_only && by(".old.com").secure);
        assert_eq!(
            by(".new.com").value,
            "hashed-value",
            "the host hash in front is removed"
        );
        assert_eq!(by(".new.com").expires, None);
        assert_eq!(by("plain.com").value, "pv");
        assert_eq!(by("plain.com").same_site, "unspecified");
        assert_eq!(ex.history.len(), 1);
        assert_eq!(
            ex.history[0].last_visit,
            (13_340_000_000_000_000 - WEBKIT_US) / 1000
        );
        let b: Vec<_> = ex
            .bookmarks
            .iter()
            .map(|b| (b.url.as_str(), b.folder.as_str()))
            .collect();
        assert_eq!(b, [("https://top.com/", ""), ("https://in.com/", "Dev")]);
    }

    #[test]
    fn a_cookie_partitioned_by_its_top_site_is_not_copied() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(
            "CREATE TABLE cookies (host_key TEXT, name TEXT, value TEXT, encrypted_value BLOB, path TEXT, expires_utc INTEGER, \
             is_secure INTEGER, is_httponly INTEGER, samesite INTEGER, has_expires INTEGER, top_frame_site_key TEXT);
             INSERT INTO cookies VALUES ('a.com','n','v1',x'','/',0,0,0,-1,0,'');
             INSERT INTO cookies VALUES ('b.com','n','v2',x'','/',0,0,0,-1,0,'https://top.com');",
        )
        .unwrap();
        let mut ex = Export {
            version: 1,
            source: "chrome",
            cookies: vec![],
            bookmarks: vec![],
            history: vec![],
        };
        let mut st = Stats::default();
        cookies(&c, None, &mut ex, &mut st);
        assert_eq!(
            (ex.cookies.len(), st.partitioned, st.cookie_rows),
            (1, 1, 2)
        );
        assert_eq!(ex.cookies[0].host, "a.com");
    }

    #[test]
    fn without_a_usable_key_values_are_unreadable_not_guessed() {
        let root = tempfile::tempdir().unwrap();
        let p = fixture(root.path());
        std::fs::write(root.path().join("Local State"), "{}").unwrap();
        let (ex, st) = read(root.path(), &p).unwrap();
        assert_eq!(ex.cookies.len(), 1, "only the plain-text cookie");
        assert_eq!(st.unreadable, 3);
        assert!(st.notes.iter().any(|n| n.contains("os_crypt")));
    }

    #[test]
    fn list_counts_profiles() {
        let root = tempfile::tempdir().unwrap();
        fixture(root.path());
        std::fs::create_dir(root.path().join("Crashpad")).unwrap();
        let l = list(root.path());
        assert_eq!(l.len(), 1);
        assert_eq!((l[0].name.as_str(), l[0].cookies), ("Default", Some(5)));
    }
}
