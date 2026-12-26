//! The terminal's setting on the settings page (PR 28): the key that opens and hides the panel. (What a new tab starts
//! with was a setting until 2026-12-26: a tab is a plain shell now, and an AI tool starts with the first message to it.)
//!
//! Kept in `settings.json` under its own key, `terminal_options`, apart from the dock's `terminal` object (which
//! the dock writes whole): `toggle_key` (the key's name, as `Ctrl+Shift+K`). A missing or broken value keeps its
//! default; a key the settings page would refuse is not used.

use fb_tabs::keymap::{self, Chord, DEFAULT_TERMINAL_KEY, Key};
use serde_json::{Value, json};

/// The `settings.json` key.
pub const SETTINGS_KEY: &str = "terminal_options";
/// The terminal's settings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TermPrefs {
    pub key: Key,
}

impl Default for TermPrefs {
    fn default() -> Self {
        Self {
            key: DEFAULT_TERMINAL_KEY,
        }
    }
}

impl TermPrefs {
    /// The key's name as the page shows it.
    pub fn key_label(&self) -> String {
        keymap::key_name(&self.key).unwrap_or_else(|| "Ctrl+`".to_string())
    }

    pub fn to_json(&self) -> Value {
        json!({ "toggle_key": self.key_label() })
    }

    /// The settings `settings.json`'s object holds; anything missing, broken or refused keeps its default (checked
    /// against the quick message bar's key as it is set now).
    pub fn from_json(v: &Value) -> Self {
        Self::from_json_with(v, keymap::quick_key())
    }

    /// As [`TermPrefs::from_json`], with `quick` as the quick message bar's key.
    pub fn from_json_with(v: &Value, quick: Key) -> Self {
        let mut p = TermPrefs::default();
        if let Some(k) = v["toggle_key"].as_str().and_then(keymap::parse_key_name)
            && keymap::check_key(&k, (Chord::QuickMessage, quick)).is_ok()
        {
            p.key = k;
        }
        p
    }
}

/// The line the settings page shows when the saved key is one the browser took since (Ctrl+Space, the quick message
/// bar's key) or one it refuses: why, and that Ctrl+` is the key again. None when the saved key is fine or missing.
pub fn refused_note(v: &Value) -> Option<String> {
    refused_note_with(v, keymap::quick_key())
}

/// As [`refused_note`], with `quick` as the quick message bar's key.
pub fn refused_note_with(v: &Value, quick: Key) -> Option<String> {
    let k = v["toggle_key"].as_str().and_then(keymap::parse_key_name)?;
    let why = keymap::check_key(&k, (Chord::QuickMessage, quick)).err()?;
    Some(format!(
        "{} The terminal's key is Ctrl+` again.",
        why.message(&k)
    ))
}

/// The settings as `settings.json` at `file` holds them, and the [`refused_note`] for the saved key.
pub fn read_noting(file: &std::path::Path) -> (TermPrefs, Option<String>) {
    let v = crate::settings_file::read(file).get(SETTINGS_KEY);
    (TermPrefs::from_json(&v), refused_note(&v))
}

/// Writes them to `settings.json` at `file`, every other key kept.
pub fn save(file: &std::path::Path, p: &TermPrefs) -> Result<(), String> {
    crate::settings_file::update(file, SETTINGS_KEY, p.to_json())
}

#[cfg(test)]
mod tests {
    use super::*;
    use fb_tabs::keymap::vk;

    #[test]
    fn the_default_is_ctrl_backtick() {
        let p = TermPrefs::default();
        assert_eq!(p.key_label(), "Ctrl+`");
        assert_eq!(TermPrefs::from_json(&Value::Null), p);
        assert_eq!(p.to_json(), json!({"toggle_key": "Ctrl+`"}));
    }

    #[test]
    fn the_settings_round_trip_and_bad_values_keep_the_defaults() {
        let p = TermPrefs {
            key: Key::new(0x4B, true, true, false),
        };
        assert_eq!(TermPrefs::from_json(&p.to_json()), p);
        // What an older version saved beside the key (a tool that new tabs start with) counts no more.
        let old = json!({"toggle_key": "Ctrl+T", "start_with": "claude", "custom_command": "x"});
        assert_eq!(
            TermPrefs::from_json(&old),
            TermPrefs::default(),
            "a refused key is not used"
        );
        let bare = TermPrefs::from_json(&json!({"toggle_key": "K"}));
        assert_eq!(bare.key, DEFAULT_TERMINAL_KEY);
        let alt = TermPrefs::from_json(&json!({"toggle_key": "alt+f2"}));
        assert_eq!(alt.key, Key::new(vk::F1 + 1, false, false, true));
    }

    /// Ctrl+Space was a valid terminal key before the quick message bar took it: a saved one falls back to Ctrl+`,
    /// and the settings page says so.
    #[test]
    fn a_saved_ctrl_space_falls_back_to_ctrl_backtick() {
        let v = json!({"toggle_key": "Ctrl+Space"});
        let p = TermPrefs::from_json(&v);
        assert_eq!(p.key, DEFAULT_TERMINAL_KEY);
        assert_eq!(
            refused_note(&v).as_deref(),
            Some(
                "Ctrl+Space is the browser's key for the quick message bar. The terminal's key is Ctrl+` again."
            )
        );
        assert_eq!(refused_note(&json!({"toggle_key": "Ctrl+Shift+K"})), None);
        assert_eq!(refused_note(&json!({"toggle_key": "Banana"})), None);
        assert_eq!(refused_note(&Value::Null), None);
        // Through the file: once saved again (the app does so when it notes it), the note is gone.
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("settings.json");
        std::fs::write(&f, r#"{"terminal_options": {"toggle_key": "Ctrl+Space"}}"#).unwrap();
        let (p, note) = read_noting(&f);
        assert!(note.is_some());
        save(&f, &p).unwrap();
        assert_eq!(read_noting(&f), (TermPrefs::default(), None));
    }

    #[test]
    fn saving_keeps_the_dock_and_other_keys() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("settings.json");
        std::fs::write(&f, r#"{"terminal": {"place": "left"}, "helper": {"x": 1}}"#).unwrap();
        let p = TermPrefs {
            key: Key::new(0x4B, true, true, false),
        };
        save(&f, &p).unwrap();
        assert_eq!(read_noting(&f), (p, None));
        let s = crate::settings_file::read(&f);
        assert_eq!(s.get("terminal"), json!({"place": "left"}));
        assert_eq!(s.get("helper"), json!({"x": 1}));
    }
}
