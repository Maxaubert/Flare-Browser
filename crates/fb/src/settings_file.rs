//! `settings.json` in the profile: read with a size cap, and changed one key at a time with every other key kept.
//!
//! The person may write this file by hand (the `sleep` and `helper` objects have no switch in the app), so the app
//! never deletes it and never writes over a file it could not read (audit 2026-12-06, 12: an oversized file was
//! deleted at the start, and a file that did not parse was replaced by the dock's key alone). A UTF-8 or UTF-16 byte
//! order mark is accepted.

use std::path::Path;

use serde_json::{Map, Value};

/// The largest `settings.json` read. A larger file is left as it is, unread.
pub const SETTINGS_MAX: u64 = 1024 * 1024;

/// What the file holds.
#[derive(Debug, PartialEq)]
pub enum Settings {
    /// No file: every key has its default, and a write makes the file.
    Missing,
    /// The file's object.
    Read(Map<String, Value>),
    /// A file that is there but could not be read as an object (too big, locked, not JSON, not an object): every
    /// key has its default, and the app does not write it.
    Unreadable(String),
}

impl Settings {
    /// The value at `key`, `Null` when it is not there or the file was not read.
    pub fn get(&self, key: &str) -> Value {
        match self {
            Self::Read(m) => m.get(key).cloned().unwrap_or(Value::Null),
            Self::Missing | Self::Unreadable(_) => Value::Null,
        }
    }
}

/// Reads `settings.json` at `file`; its size is looked at before anything is read.
pub fn read(file: &Path) -> Settings {
    let len = match std::fs::metadata(file) {
        Ok(m) => m.len(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Settings::Missing,
        Err(e) => return Settings::Unreadable(format!("{}: {e}", file.display())),
    };
    if len > SETTINGS_MAX {
        return Settings::Unreadable(format!(
            "{}: {len} bytes, over the {SETTINGS_MAX} read",
            file.display()
        ));
    }
    let bytes = match read_capped(file) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Settings::Missing,
        Err(e) => return Settings::Unreadable(format!("{}: {e}", file.display())),
    };
    parse(&bytes).map_or_else(
        |e| Settings::Unreadable(format!("{}: {e}", file.display())),
        Settings::Read,
    )
}

/// The file's bytes, at most [`SETTINGS_MAX`] and one more (so a file that grew after its size was looked at is
/// seen as too big).
fn read_capped(file: &Path) -> std::io::Result<Vec<u8>> {
    let f = std::fs::File::open(file)?; // sync-ok: a small capped settings file, at the start or a debounced save
    fb_guard::read_capped(f, SETTINGS_MAX).map_err(|e| match e {
        fb_guard::Capped::TooLarge => std::io::Error::other("the file grew past the cap"),
        fb_guard::Capped::Io(e) => e,
    })
}

/// The file's text as a JSON object: UTF-8 (with or without its mark) or UTF-16 with its mark.
fn parse(bytes: &[u8]) -> Result<Map<String, Value>, String> {
    let text = if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        String::from_utf8(rest.to_vec()).map_err(|e| e.to_string())?
    } else if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        utf16(rest, u16::from_le_bytes)?
    } else if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        utf16(rest, u16::from_be_bytes)?
    } else {
        String::from_utf8(bytes.to_vec()).map_err(|e| e.to_string())?
    };
    match serde_json::from_str::<Value>(&text).map_err(|e| e.to_string())? {
        Value::Object(m) => Ok(m),
        _ => Err("not a JSON object".to_string()),
    }
}

fn utf16(bytes: &[u8], unit: fn([u8; 2]) -> u16) -> Result<String, String> {
    let (pairs, rest) = bytes.as_chunks::<2>();
    if !rest.is_empty() {
        return Err("an odd number of UTF-16 bytes".to_string());
    }
    String::from_utf16(&pairs.iter().map(|p| unit(*p)).collect::<Vec<_>>())
        .map_err(|e| e.to_string())
}

/// Sets `key` to `value` in `settings.json` at `file`, keeping every other key and their order. No file: one is
/// made. A file that could not be read is left as it is (the change is not saved, and the reason is given).
pub fn update(file: &Path, key: &str, value: Value) -> Result<(), String> {
    let mut map = match read(file) {
        Settings::Missing => Map::new(),
        Settings::Read(m) => m,
        Settings::Unreadable(why) => {
            return Err(format!("not written, it could not be read: {why}"));
        }
    };
    map.insert(key.to_string(), value);
    let text = serde_json::to_string_pretty(&Value::Object(map)).map_err(|e| e.to_string())?;
    fb_win::atomic::write_atomic(file, &text).map_err(|e| format!("{}: {e}", file.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// The string literals of a Slint file, its `//` comments left out.
    fn slint_strings(src: &str) -> Vec<String> {
        let mut out = Vec::new();
        for line in src.lines() {
            let mut chars = line.chars().peekable();
            let mut cur: Option<String> = None;
            while let Some(c) = chars.next() {
                match (&mut cur, c) {
                    (None, '/') if chars.peek() == Some(&'/') => break,
                    (None, '"') => cur = Some(String::new()),
                    (Some(s), '\\') => {
                        if let Some(n) = chars.next() {
                            s.push(n);
                        }
                    }
                    (Some(_), '"') => out.extend(cur.take()),
                    (Some(s), c) => s.push(c),
                    (None, _) => {}
                }
            }
        }
        out
    }

    /// PR 30 (Max, 2026-12-07: "never refer to claude in settings, dont say let claude act in tabs, instead let ai
    /// act in tabs"): no text the settings page and its sections show names Claude. The one exception is the
    /// "New terminal tabs start with" choice that starts Claude Code, whose label must name the tool.
    #[test]
    fn the_settings_page_names_no_claude() {
        let files = [
            ("settings.slint", include_str!("../ui/settings.slint")),
            ("extensions.slint", include_str!("../ui/extensions.slint")),
            ("shield.slint", include_str!("../ui/shield.slint")),
        ];
        let mut seen = 0;
        for (name, src) in files {
            for s in slint_strings(src) {
                seen += 1;
                if s.to_lowercase().contains("claude") {
                    assert_eq!(s, "Claude", "{name}: {s:?}");
                }
            }
        }
        assert!(seen > 50, "the strings were read ({seen})");
        let settings = slint_strings(files[0].1);
        assert_eq!(
            settings.iter().filter(|s| *s == "Claude").count(),
            1,
            "only the start choice's label"
        );
        assert!(settings.iter().any(|s| s == "Let AI act in tabs"));
        assert!(settings.iter().any(|s| s == "Show when AI works in a page"));
    }

    /// Audit 2026-12-07, finding 28: the added bubble names no extensions button (gone since PR 28) and no button
    /// in the toolbar (it may be unpinned or left out); it points at the settings page.
    #[test]
    fn the_added_bubble_points_at_the_settings_page() {
        let words = slint_strings(include_str!("../ui/ext_dialog.slint"));
        assert!(
            words
                .iter()
                .any(|s| s == "Manage it in Settings, under Extensions."),
            "{words:?}"
        );
        for s in &words {
            assert!(!s.contains("extensions button"), "{s:?}");
            assert!(!s.contains("is in the toolbar"), "{s:?}");
        }
    }

    fn file_with(bytes: &[u8]) -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("settings.json");
        std::fs::write(&file, bytes).unwrap();
        (dir, file)
    }

    #[test]
    fn a_missing_file_is_made_with_the_key() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("settings.json");
        assert_eq!(read(&file), Settings::Missing);
        update(&file, "terminal", json!({"side": "right"})).unwrap();
        assert_eq!(read(&file).get("terminal"), json!({"side": "right"}));
    }

    #[test]
    fn a_change_keeps_every_other_key_in_its_order() {
        let (_d, file) = file_with(
            br#"{"sleep": {"on": false}, "terminal": {"side": "left"}, "zzz": [1, 2], "helper": {"allow_navigation": true}}"#,
        );
        update(&file, "terminal", json!({"side": "bottom"})).unwrap();
        let Settings::Read(m) = read(&file) else {
            panic!("read back")
        };
        let keys: Vec<&str> = m.keys().map(String::as_str).collect();
        assert_eq!(keys, ["sleep", "terminal", "zzz", "helper"]);
        assert_eq!(m["sleep"], json!({"on": false}));
        assert_eq!(m["zzz"], json!([1, 2]));
        assert_eq!(m["terminal"], json!({"side": "bottom"}));
    }

    /// Audit 2026-12-06, 12: a file over the cap was deleted when it was read, and one that did not parse was
    /// replaced by the dock's key alone.
    #[test]
    fn a_file_it_cannot_read_is_never_deleted_or_written() {
        let big = format!(
            r#"{{"sleep": {{"on": false}}, "pad": "{}"}}"#,
            "x".repeat(SETTINGS_MAX as usize)
        );
        for bytes in [
            big.as_bytes(),
            br#"{"sleep": {"on": false},"#.as_slice(),
            b"[1, 2, 3]".as_slice(),
            b"\xFF\xFE{\x00".as_slice(),
        ] {
            let (_d, file) = file_with(bytes);
            assert!(matches!(read(&file), Settings::Unreadable(_)));
            assert_eq!(read(&file).get("sleep"), Value::Null);
            let e = update(&file, "terminal", json!({})).unwrap_err();
            assert!(e.contains("not written"), "{e}");
            assert_eq!(
                std::fs::read(&file).unwrap(),
                bytes,
                "the file is as it was"
            );
        }
    }

    #[test]
    fn a_byte_order_mark_is_read() {
        let (_d, file) = file_with(b"\xEF\xBB\xBF{\"terminal\": {\"open\": true}}");
        assert_eq!(read(&file).get("terminal"), json!({"open": true}));
        let mut le = vec![0xFF, 0xFE];
        le.extend("{\"a\": 1}".encode_utf16().flat_map(u16::to_le_bytes));
        let (_d, file) = file_with(&le);
        assert_eq!(read(&file).get("a"), json!(1));
        let mut be = vec![0xFE, 0xFF];
        be.extend("{\"a\": 2}".encode_utf16().flat_map(u16::to_be_bytes));
        let (_d, file) = file_with(&be);
        assert_eq!(read(&file).get("a"), json!(2));
        // A file written back after a mark was read is plain UTF-8 with the keys kept.
        update(&file, "b", json!(3)).unwrap();
        assert_eq!(read(&file).get("a"), json!(2));
        assert_eq!(read(&file).get("b"), json!(3));
    }
}
