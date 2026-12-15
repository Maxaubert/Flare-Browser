//! What the centered bars draw over the page behind them (the quick message bar, `docs/quick-message.md` section
//! 2.5): the settings page's Backgrounds card, two rows of Off, Dim, Blur and Both.
//!
//! Kept in `settings.json` under its own key, `overlay_backdrop`: `{"search": "dim", "quick": "off"}`. `search` is
//! the centered address bar's (Dim, the look it always had, by default), `quick` the quick message bar's (Off by
//! default). A missing or broken value keeps its default.

use serde_json::{Value, json};

/// The `settings.json` key.
pub const SETTINGS_KEY: &str = "overlay_backdrop";

/// What a bar draws over the page's still behind it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backdrop {
    /// The still as it is.
    Off,
    /// The still under black at 0.32 (the centered bar's look since PR 13).
    Dim,
    /// The still blurred (`still_blur.rs`).
    Blur,
    /// Blurred and dimmed.
    Both,
}

impl Backdrop {
    pub const ALL: [Backdrop; 4] = [Backdrop::Off, Backdrop::Dim, Backdrop::Blur, Backdrop::Both];

    pub fn word(self) -> &'static str {
        match self {
            Backdrop::Off => "off",
            Backdrop::Dim => "dim",
            Backdrop::Blur => "blur",
            Backdrop::Both => "both",
        }
    }

    pub fn from_word(w: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|b| b.word() == w)
    }

    /// The number the settings page's choice and the bars take (0 off, 1 dim, 2 blur, 3 both: the order of
    /// `SettingsSections.backdrop-labels`).
    pub fn index(self) -> i32 {
        match self {
            Backdrop::Off => 0,
            Backdrop::Dim => 1,
            Backdrop::Blur => 2,
            Backdrop::Both => 3,
        }
    }

    pub fn from_index(i: i32) -> Option<Self> {
        Self::ALL.into_iter().find(|b| b.index() == i)
    }

    /// What a bar draws under the Liquid glass look (look plan P7): a glass bar always shows the blurred still, so
    /// Off and Dim become Blur; Blur and Both stay. The saved choice is not changed.
    pub fn for_glass(self, glass: bool) -> Self {
        match self {
            Backdrop::Off | Backdrop::Dim if glass => Backdrop::Blur,
            b => b,
        }
    }

    /// The still is shown blurred.
    pub fn blurs(self) -> bool {
        matches!(self, Backdrop::Blur | Backdrop::Both)
    }

    /// The page is dimmed (the quick bar's own dim window; the centered bar draws its dim over the still).
    pub fn dims(self) -> bool {
        matches!(self, Backdrop::Dim | Backdrop::Both)
    }
}

/// The two rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BackdropPrefs {
    /// The centered address bar's (Ctrl+L).
    pub search: Backdrop,
    /// The quick message bar's (Ctrl+Space).
    pub quick: Backdrop,
}

impl Default for BackdropPrefs {
    fn default() -> Self {
        Self {
            search: Backdrop::Dim,
            quick: Backdrop::Off,
        }
    }
}

impl BackdropPrefs {
    pub fn to_json(self) -> Value {
        json!({ "search": self.search.word(), "quick": self.quick.word() })
    }

    /// The rows `settings.json`'s object holds; anything missing or broken keeps its default.
    pub fn from_json(v: &Value) -> Self {
        let mut p = BackdropPrefs::default();
        if let Some(b) = v["search"].as_str().and_then(Backdrop::from_word) {
            p.search = b;
        }
        if let Some(b) = v["quick"].as_str().and_then(Backdrop::from_word) {
            p.quick = b;
        }
        p
    }
}

/// The rows as `settings.json` at `file` holds them.
pub fn read(file: &std::path::Path) -> BackdropPrefs {
    BackdropPrefs::from_json(&crate::settings_file::read(file).get(SETTINGS_KEY))
}

/// Writes them to `settings.json` at `file`, every other key kept.
pub fn save(file: &std::path::Path, p: &BackdropPrefs) -> Result<(), String> {
    crate::settings_file::update(file, SETTINGS_KEY, p.to_json())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_defaults_are_dim_for_search_and_off_for_quick() {
        let p = BackdropPrefs::default();
        assert_eq!((p.search, p.quick), (Backdrop::Dim, Backdrop::Off));
        assert_eq!(BackdropPrefs::from_json(&Value::Null), p);
        assert_eq!(p.to_json(), json!({"search": "dim", "quick": "off"}));
    }

    #[test]
    fn the_rows_round_trip_and_bad_values_keep_the_defaults() {
        let p = BackdropPrefs {
            search: Backdrop::Both,
            quick: Backdrop::Blur,
        };
        assert_eq!(BackdropPrefs::from_json(&p.to_json()), p);
        let bad = BackdropPrefs::from_json(&json!({"search": "fog", "quick": 2}));
        assert_eq!(bad, BackdropPrefs::default());
        let half = BackdropPrefs::from_json(&json!({"quick": "dim"}));
        assert_eq!((half.search, half.quick), (Backdrop::Dim, Backdrop::Dim));
        assert_eq!(
            BackdropPrefs::from_json(&json!("blur")),
            BackdropPrefs::default()
        );
    }

    #[test]
    fn the_choice_numbers_match_the_page() {
        for b in Backdrop::ALL {
            assert_eq!(Backdrop::from_index(b.index()), Some(b));
            assert_eq!(Backdrop::from_word(b.word()), Some(b));
        }
        assert_eq!(Backdrop::from_index(4), None);
        assert_eq!(Backdrop::from_index(-1), None);
        assert!(Backdrop::Blur.blurs() && Backdrop::Both.blurs());
        assert!(!Backdrop::Off.blurs() && !Backdrop::Dim.blurs());
        let ui = include_str!("../ui/settings.slint");
        let line = ui
            .lines()
            .find(|l| l.contains("backdrop-labels:"))
            .expect("the labels");
        assert!(line.contains(r#"["Off", "Dim", "Blur", "Both"]"#), "{line}");
        // The bars' dim follows the same numbers (1 and 3 dim).
        let omni = include_str!("../ui/omni.slint");
        assert!(omni.contains("root.backdrop == 1 || root.backdrop == 3"));
    }

    #[test]
    fn saving_keeps_the_other_keys() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("settings.json");
        std::fs::write(&f, r#"{"terminal": {"place": "left"}, "helper": {"x": 1}}"#).unwrap();
        let p = BackdropPrefs {
            search: Backdrop::Off,
            quick: Backdrop::Both,
        };
        save(&f, &p).unwrap();
        assert_eq!(read(&f), p);
        let s = crate::settings_file::read(&f);
        assert_eq!(s.get("terminal"), json!({"place": "left"}));
        assert_eq!(
            s.get(SETTINGS_KEY),
            json!({"search": "off", "quick": "both"})
        );
        // A missing file reads as the defaults.
        assert_eq!(
            read(&dir.path().join("none.json")),
            BackdropPrefs::default()
        );
    }

    #[test]
    fn glass_turns_off_and_dim_into_blur_and_keeps_the_rest() {
        assert_eq!(Backdrop::Off.for_glass(true), Backdrop::Blur);
        assert_eq!(Backdrop::Dim.for_glass(true), Backdrop::Blur);
        assert_eq!(Backdrop::Blur.for_glass(true), Backdrop::Blur);
        assert_eq!(Backdrop::Both.for_glass(true), Backdrop::Both);
        for b in Backdrop::ALL {
            assert_eq!(b.for_glass(false), b);
        }
    }
}
