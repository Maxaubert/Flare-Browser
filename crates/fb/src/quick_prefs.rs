//! The quick message bar's key on the settings page (Max, 2026-12-09: "let it be remappable"; docs/quick-message.md
//! 2.5). Ctrl+Space unless the person set another.
//!
//! Kept in `settings.json` under its own key, `quick_message`: `{"key": "Ctrl+Space"}` (the key's name, as the
//! terminal's `toggle_key`). A missing or broken value keeps the default; a key the settings page would refuse is not
//! used, and the page says why once. A save sets its own field and keeps any other (an older build's
//! `card_close_s`, the card's time that is gone since 2026-12-09, is left in the file and never read).
//!
//! The two keys the person sets (this one and the terminal's) are read together, in one order, so a file that holds
//! the same key for both gives exactly one of them its default: the bar's key is read first; the terminal's is checked
//! against it (a match falls back to Ctrl+`, as before); a bar key that then equals the terminal's Ctrl+` falls back
//! to Ctrl+Space.

use fb_tabs::keymap::{self, Chord, DEFAULT_QUICK_KEY, Key};
use serde_json::{Value, json};

use crate::term_prefs::{self, TermPrefs};

/// The `settings.json` key.
pub const SETTINGS_KEY: &str = "quick_message";

/// A key no key press is: the "other" key when the bar's key is checked on its own.
const NO_KEY: Key = Key {
    vk: 0,
    ctrl: false,
    shift: false,
    alt: false,
};

/// The key's name as the page shows it.
pub fn label(k: &Key) -> String {
    keymap::key_name(k).unwrap_or_else(|| "Ctrl+Space".to_string())
}

/// The object `settings.json` keeps for the key alone.
#[cfg(test)]
pub fn to_json(k: &Key) -> Value {
    json!({ "key": label(k) })
}

/// The two settable keys as `settings.json` holds them, and a line for each saved key that is not used.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Keys {
    pub term: TermPrefs,
    pub term_note: Option<String>,
    pub quick: Key,
    pub quick_note: Option<String>,
}

/// The keys from `settings.json`'s `terminal_options` (`term`) and `quick_message` (`quick`) objects.
pub fn resolve(term: &Value, quick: &Value) -> Keys {
    let again = "The quick message key is Ctrl+Space again.";
    let mut key = DEFAULT_QUICK_KEY;
    let mut quick_note = None;
    if let Some(k) = quick["key"].as_str().and_then(keymap::parse_key_name) {
        match keymap::check_key(&k, (Chord::Terminal, NO_KEY)) {
            Ok(()) => key = k,
            Err(why) => quick_note = Some(format!("{} {again}", why.message(&k))),
        }
    }
    if key == TermPrefs::from_json_with(term, key).key {
        // Only when the bar's saved key is Ctrl+` and the terminal keeps Ctrl+` (its default, or saved).
        let why = keymap::KeyRefusal::Browser(Chord::Terminal).message(&key);
        quick_note = Some(format!("{why} {again}"));
        key = DEFAULT_QUICK_KEY;
    }
    let term_prefs = TermPrefs::from_json_with(term, key);
    let term_note = term_prefs::refused_note_with(term, key);
    Keys {
        term: term_prefs,
        term_note,
        quick: key,
        quick_note,
    }
}

/// The keys as `settings.json` at `file` holds them.
pub fn read(file: &std::path::Path) -> Keys {
    let s = crate::settings_file::read(file);
    resolve(&s.get(term_prefs::SETTINGS_KEY), &s.get(SETTINGS_KEY))
}

/// Writes the bar's key to `settings.json` at `file`, every other key and field kept.
pub fn save(file: &std::path::Path, k: &Key) -> Result<(), String> {
    save_field(file, "key", json!(label(k)))
}

/// Sets one field of the `quick_message` object, its other fields kept (a broken object starts over). The pickers
/// keep theirs here too (`agent`, `model`, `custom`: `quick_picker.rs`).
pub(crate) fn save_field(file: &std::path::Path, field: &str, value: Value) -> Result<(), String> {
    let mut obj = match crate::settings_file::read(file).get(SETTINGS_KEY) {
        Value::Object(m) => m,
        _ => serde_json::Map::new(),
    };
    obj.insert(field.to_string(), value);
    crate::settings_file::update(file, SETTINGS_KEY, Value::Object(obj))
}

#[cfg(test)]
mod tests {
    use super::*;
    use fb_tabs::keymap::{DEFAULT_TERMINAL_KEY, vk};

    #[test]
    fn the_default_is_ctrl_space() {
        let k = resolve(&Value::Null, &Value::Null);
        assert_eq!(k.quick, DEFAULT_QUICK_KEY);
        assert_eq!(k.term, TermPrefs::default());
        assert_eq!((k.term_note, k.quick_note), (None, None));
        assert_eq!(to_json(&DEFAULT_QUICK_KEY), json!({"key": "Ctrl+Space"}));
    }

    #[test]
    fn a_saved_key_is_used_and_round_trips() {
        let f2 = Key::new(vk::F1 + 1, false, false, false);
        let k = resolve(&Value::Null, &to_json(&f2));
        assert_eq!((k.quick, k.quick_note), (f2, None));
        let k = resolve(&Value::Null, &json!({"key": "ctrl+shift+k"}));
        assert_eq!(k.quick, Key::new(vk::H + 3, true, true, false));
        // Missing or unreadable: the default, with no note.
        for v in [
            json!({}),
            json!({"key": 5}),
            json!({"key": "Banana"}),
            json!("x"),
        ] {
            let k = resolve(&Value::Null, &v);
            assert_eq!((k.quick, k.quick_note), (DEFAULT_QUICK_KEY, None), "{v}");
        }
    }

    /// A saved key the page would refuse falls back to Ctrl+Space, and the page says why.
    #[test]
    fn a_refused_key_falls_back_with_a_note() {
        let k = resolve(&Value::Null, &json!({"key": "Ctrl+T"}));
        assert_eq!(k.quick, DEFAULT_QUICK_KEY);
        assert_eq!(
            k.quick_note.as_deref(),
            Some(
                "Ctrl+T is the browser's key for a new tab. The quick message key is Ctrl+Space again."
            )
        );
        let k = resolve(&Value::Null, &json!({"key": "K"}));
        assert_eq!(k.quick, DEFAULT_QUICK_KEY);
        assert!(k.quick_note.is_some_and(|n| n.contains("Ctrl or Alt")));
    }

    /// The bar moved off Ctrl+Space: the terminal may have it; the same key for both gives exactly one its default.
    #[test]
    fn the_two_keys_never_match() {
        // The bar on F2, the terminal on Ctrl+Space: both kept.
        let k = resolve(&json!({"toggle_key": "Ctrl+Space"}), &json!({"key": "F2"}));
        assert_eq!(k.term.key, Key::new(vk::SPACE, true, false, false));
        assert_eq!(k.quick, Key::new(vk::F1 + 1, false, false, false));
        assert_eq!((k.term_note, k.quick_note), (None, None));
        // Both on Ctrl+Shift+K: the bar's is read first, the terminal's falls back to Ctrl+` with its note.
        let k = resolve(
            &json!({"toggle_key": "Ctrl+Shift+K"}),
            &json!({"key": "Ctrl+Shift+K"}),
        );
        assert_eq!(k.quick, Key::new(vk::H + 3, true, true, false));
        assert_eq!(k.term.key, DEFAULT_TERMINAL_KEY);
        assert_eq!(
            k.term_note.as_deref(),
            Some(
                "Ctrl+Shift+K is the browser's key for the quick message bar. The terminal's key is Ctrl+` again."
            )
        );
        assert_eq!(k.quick_note, None);
        // The bar on Ctrl+` (the terminal's default): the bar's falls back, the terminal keeps Ctrl+`.
        let k = resolve(&Value::Null, &json!({"key": "Ctrl+`"}));
        assert_eq!(k.term.key, DEFAULT_TERMINAL_KEY);
        assert_eq!(k.quick, DEFAULT_QUICK_KEY);
        assert_eq!(
            k.quick_note.as_deref(),
            Some(
                "Ctrl+` is the browser's key for the terminal. The quick message key is Ctrl+Space again."
            )
        );
        // A terminal on Ctrl+Space with the bar on its default: the terminal falls back (as before the remap).
        let k = resolve(&json!({"toggle_key": "Ctrl+Space"}), &Value::Null);
        assert_eq!(
            (k.term.key, k.quick),
            (DEFAULT_TERMINAL_KEY, DEFAULT_QUICK_KEY)
        );
        assert!(k.term_note.is_some());
    }

    /// The card's time is gone (Max, 2026-12-09: "not time based"): a `card_close_s` left in the file by an older
    /// build is ignored, and saving the key keeps it as it is.
    #[test]
    fn an_old_card_time_in_the_file_is_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("settings.json");
        std::fs::write(
            &f,
            r#"{"quick_message": {"key": "F2", "card_close_s": 30}}"#,
        )
        .unwrap();
        let f2 = Key::new(vk::F1 + 1, false, false, false);
        let k = read(&f);
        assert_eq!((k.quick, k.quick_note), (f2, None));
        save(&f, &DEFAULT_QUICK_KEY).unwrap();
        assert_eq!(read(&f).quick, DEFAULT_QUICK_KEY);
        assert_eq!(
            crate::settings_file::read(&f).get(SETTINGS_KEY),
            json!({"key": "Ctrl+Space", "card_close_s": 30})
        );
        // A broken object starts over with the key.
        std::fs::write(&f, r#"{"quick_message": "x"}"#).unwrap();
        save(&f, &f2).unwrap();
        assert_eq!(
            crate::settings_file::read(&f).get(SETTINGS_KEY),
            json!({"key": "F2"})
        );
    }

    #[test]
    fn saving_keeps_the_other_keys() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("settings.json");
        std::fs::write(
            &f,
            r#"{"terminal_options": {"toggle_key": "Ctrl+Shift+T"}, "overlay_backdrop": {"search": "dim", "quick": "off"}}"#,
        )
        .unwrap();
        let f2 = Key::new(vk::F1 + 1, false, false, false);
        save(&f, &f2).unwrap();
        let k = read(&f);
        assert_eq!(k.quick, f2);
        let s = crate::settings_file::read(&f);
        assert_eq!(s.get(SETTINGS_KEY), json!({"key": "F2"}));
        assert_eq!(
            s.get("overlay_backdrop"),
            json!({"search": "dim", "quick": "off"})
        );
        assert_eq!(
            s.get("terminal_options"),
            json!({"toggle_key": "Ctrl+Shift+T"})
        );
    }
}
