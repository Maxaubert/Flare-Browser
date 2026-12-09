//! The quick message bar's key on the settings page (Max, 2026-12-09: "let it be remappable"; docs/quick-message.md
//! 2.5). Ctrl+Space unless the person set another.
//!
//! Kept in `settings.json` under its own key, `quick_message`: `{"key": "Ctrl+Space", "card_close_s": 15}` (the key's
//! name, as the terminal's `toggle_key`, and how many seconds a reply's corner card stays, 0 for until clicked). A
//! missing or broken value keeps the default; a key the settings page would refuse is not used, and the page says why
//! once. Each save sets its own field and keeps the other.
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

/// Writes the bar's key to `settings.json` at `file`, every other key kept (the card's time too).
pub fn save(file: &std::path::Path, k: &Key) -> Result<(), String> {
    save_field(file, "key", json!(label(k)))
}

/// Sets one field of the `quick_message` object, its other fields kept (a broken object starts over).
fn save_field(file: &std::path::Path, field: &str, value: Value) -> Result<(), String> {
    let mut obj = match crate::settings_file::read(file).get(SETTINGS_KEY) {
        Value::Object(m) => m,
        _ => serde_json::Map::new(),
    };
    obj.insert(field.to_string(), value);
    crate::settings_file::update(file, SETTINGS_KEY, Value::Object(obj))
}

// ---- the corner card's time (Max, 2026-12-09: "disappear automatically after 15 seconds ... make that length
// adjustable or turn it off all together, so it only closes when you click it") ----

/// The `quick_message` field: whole seconds a reply's card stays with the pointer away, 0 for never.
pub const CARD_CLOSE_FIELD: &str = "card_close_s";
/// The default: 15 s.
pub const CARD_CLOSE_DEFAULT: u64 = 15;
/// The longest the file may set (10 minutes); more keeps the default.
pub const CARD_CLOSE_MAX: u64 = 600;
/// The settings page's choices, in the order of `SettingsSections.card-close-labels` (0: Off).
pub const CARD_CLOSE_CHOICES: [u64; 6] = [0, 5, 10, 15, 30, 60];

/// The card's time as the `quick_message` object holds it: a whole number of seconds from 0 (Off) to
/// [`CARD_CLOSE_MAX`]. Anything else (missing, negative, a fraction, a string, too long) keeps the default.
pub fn card_close_secs(quick: &Value) -> u64 {
    quick[CARD_CLOSE_FIELD]
        .as_u64()
        .filter(|s| *s <= CARD_CLOSE_MAX)
        .unwrap_or(CARD_CLOSE_DEFAULT)
}

/// How long a reply's card stays with the pointer away (None: until it is clicked).
pub fn card_life(secs: u64) -> Option<std::time::Duration> {
    (secs > 0).then(|| std::time::Duration::from_secs(secs))
}

/// The settings page's choice for `secs` (-1: a time set by hand in the file that is none of the choices).
pub fn card_close_index(secs: u64) -> i32 {
    CARD_CLOSE_CHOICES
        .iter()
        .position(|c| *c == secs)
        .and_then(|i| i32::try_from(i).ok())
        .unwrap_or(-1)
}

/// The seconds of the settings page's choice `i`.
pub fn card_close_choice(i: i32) -> Option<u64> {
    usize::try_from(i)
        .ok()
        .and_then(|i| CARD_CLOSE_CHOICES.get(i).copied())
}

/// The card's time as `settings.json` at `file` holds it.
pub fn read_card_close(file: &std::path::Path) -> u64 {
    card_close_secs(&crate::settings_file::read(file).get(SETTINGS_KEY))
}

/// Writes the card's time, every other key and field kept.
pub fn save_card_close(file: &std::path::Path, secs: u64) -> Result<(), String> {
    save_field(file, CARD_CLOSE_FIELD, json!(secs))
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

    #[test]
    fn the_card_s_time_is_15_s_unless_set_and_bad_values_keep_it() {
        assert_eq!(card_close_secs(&Value::Null), 15);
        assert_eq!(card_close_secs(&json!({"key": "F2"})), 15);
        assert_eq!(card_close_secs(&json!({"card_close_s": 30})), 30);
        // 0 is Off: only a click closes the card.
        assert_eq!(card_close_secs(&json!({"card_close_s": 0})), 0);
        assert_eq!(card_life(0), None);
        assert_eq!(card_life(15), Some(std::time::Duration::from_secs(15)));
        // A time set by hand that is no choice of the page is kept, up to 10 minutes.
        assert_eq!(card_close_secs(&json!({"card_close_s": 2})), 2);
        assert_eq!(card_close_secs(&json!({"card_close_s": 600})), 600);
        for bad in [
            json!({"card_close_s": 601}),
            json!({"card_close_s": -5}),
            json!({"card_close_s": 7.5}),
            json!({"card_close_s": "10"}),
            json!({"card_close_s": null}),
            json!({"card_close_s": true}),
            json!("x"),
        ] {
            assert_eq!(card_close_secs(&bad), CARD_CLOSE_DEFAULT, "{bad}");
        }
    }

    #[test]
    fn the_card_s_choices_match_the_page() {
        for (i, s) in CARD_CLOSE_CHOICES.iter().enumerate() {
            let i = i32::try_from(i).unwrap();
            assert_eq!(card_close_index(*s), i);
            assert_eq!(card_close_choice(i), Some(*s));
        }
        assert_eq!(card_close_index(2), -1);
        assert_eq!(card_close_choice(6), None);
        assert_eq!(card_close_choice(-1), None);
        assert_eq!(card_close_index(CARD_CLOSE_DEFAULT), 3);
        let ui = include_str!("../ui/settings.slint");
        let line = ui
            .lines()
            .find(|l| l.contains("card-close-labels:"))
            .expect("the labels");
        assert!(
            line.contains(r#"["Off", "5 s", "10 s", "15 s", "30 s", "60 s"]"#),
            "{line}"
        );
    }

    /// The key and the card's time share the `quick_message` object: saving one keeps the other.
    #[test]
    fn the_key_and_the_card_s_time_keep_each_other() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("settings.json");
        std::fs::write(
            &f,
            r#"{"quick_message": {"key": "F2", "card_close_s": 30}}"#,
        )
        .unwrap();
        save(&f, &DEFAULT_QUICK_KEY).unwrap();
        assert_eq!(read_card_close(&f), 30);
        save_card_close(&f, 0).unwrap();
        assert_eq!(read(&f).quick, DEFAULT_QUICK_KEY);
        assert_eq!(read_card_close(&f), 0);
        let s = crate::settings_file::read(&f);
        assert_eq!(
            s.get(SETTINGS_KEY),
            json!({"key": "Ctrl+Space", "card_close_s": 0})
        );
        // A broken object starts over with the one field.
        std::fs::write(&f, r#"{"quick_message": "x"}"#).unwrap();
        save_card_close(&f, 5).unwrap();
        assert_eq!(
            crate::settings_file::read(&f).get(SETTINGS_KEY),
            json!({"card_close_s": 5})
        );
        // No file yet: the default.
        assert_eq!(read_card_close(&dir.path().join("none.json")), 15);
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
