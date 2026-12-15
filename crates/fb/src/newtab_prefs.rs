//! What the new tab page shows behind its tiles (look picks 10.3E and 10.7A, `docs/look-spec-and-plan.md`): the
//! settings page's New tab group. Kept in `settings.json` under its own key, `new_tab`: `{"background": "plain"}`.
//! Only a word is saved, never a path: the picture is a file of a fixed name in the profile's `newtab` folder
//! (`newtab_picture.rs`). A missing or broken value keeps the default (Plain).

use serde_json::{Value, json};

/// The `settings.json` key.
pub const SETTINGS_KEY: &str = "new_tab";

/// The new tab's background.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Background {
    /// One flat colour, the page's own.
    #[default]
    Plain,
    /// A soft glow in the accent colour over the page's colour.
    Soft,
    /// The picture the person chose, under a dark layer.
    Picture,
    /// The window's colour (the sidebar's), which changes with Light and Dark.
    Theme,
}

impl Background {
    pub const ALL: [Background; 4] = [
        Background::Plain,
        Background::Soft,
        Background::Picture,
        Background::Theme,
    ];

    pub fn word(self) -> &'static str {
        match self {
            Background::Plain => "plain",
            Background::Soft => "soft",
            Background::Picture => "picture",
            Background::Theme => "theme",
        }
    }

    pub fn from_word(w: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|b| b.word() == w)
    }

    /// The number the settings page's choice and the new tab page take (the order of
    /// `SettingsSections.newtab-labels`).
    pub fn index(self) -> i32 {
        match self {
            Background::Plain => 0,
            Background::Soft => 1,
            Background::Picture => 2,
            Background::Theme => 3,
        }
    }

    pub fn from_index(i: i32) -> Option<Self> {
        Self::ALL.into_iter().find(|b| b.index() == i)
    }
}

/// The saved choice.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NewTabPrefs {
    pub background: Background,
}

impl NewTabPrefs {
    pub fn to_json(self) -> Value {
        json!({ "background": self.background.word() })
    }

    /// The choice `settings.json`'s object holds; anything missing or broken keeps its default.
    pub fn from_json(v: &Value) -> Self {
        Self {
            background: v["background"]
                .as_str()
                .and_then(Background::from_word)
                .unwrap_or_default(),
        }
    }
}

/// The choice as `settings.json` at `file` holds it.
pub fn read(file: &std::path::Path) -> NewTabPrefs {
    NewTabPrefs::from_json(&crate::settings_file::read(file).get(SETTINGS_KEY))
}

/// Writes it to `settings.json` at `file`, every other key kept.
pub fn save(file: &std::path::Path, p: &NewTabPrefs) -> Result<(), String> {
    crate::settings_file::update(file, SETTINGS_KEY, p.to_json())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_is_plain_and_a_broken_value_keeps_it() {
        assert_eq!(NewTabPrefs::default().background, Background::Plain);
        for v in [
            json!(null),
            json!({"background": 7}),
            json!({"background": "aurora"}),
            json!("x"),
        ] {
            assert_eq!(NewTabPrefs::from_json(&v).background, Background::Plain);
        }
    }

    #[test]
    fn the_words_and_numbers_round_trip() {
        for b in Background::ALL {
            assert_eq!(Background::from_word(b.word()), Some(b));
            assert_eq!(Background::from_index(b.index()), Some(b));
            let p = NewTabPrefs { background: b };
            assert_eq!(NewTabPrefs::from_json(&p.to_json()), p);
        }
        assert_eq!(Background::from_index(4), None);
        assert_eq!(Background::from_index(-1), None);
    }

    #[test]
    fn the_choice_is_saved_with_the_other_keys_kept() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("settings.json");
        std::fs::write(&file, r#"{"appearance":"dark"}"#).unwrap();
        save(
            &file,
            &NewTabPrefs {
                background: Background::Soft,
            },
        )
        .unwrap();
        assert_eq!(read(&file).background, Background::Soft);
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains("appearance"), "{text}");
    }
}
