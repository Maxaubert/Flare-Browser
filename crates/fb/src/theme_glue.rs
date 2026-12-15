//! The theme choice (look plan P2, picks 1.1A, 1.1D, 1.2C, 1.3B): Light, Dark, System or Liquid glass.
//!
//! Kept in `settings.json` under `appearance` as a word (`"light"`, `"dark"`, `"system"`, `"glass"`); a missing or
//! broken value is Dark. System follows Windows' app mode: read at the start (`fb_win::system_theme`), then each
//! `ThemeChanged` event of the main window. Every change goes through `look::apply_theme` (all windows and the DWM
//! frames) and `WebBackend::set_page_look` (the scheme pages are told and the engine's background colour).
//! Liquid glass (P7) is the dark side with `Palette::glass()`, and its bars take the blurred still (`backdrop_glue`).

use std::path::{Path, PathBuf};

use fb_theme::look::{Appearance, Look};
use fb_web::{ColorScheme, PageLook};
use serde_json::{Value, json};
use slint::ComponentHandle;

use crate::{AppWindow, Ctl, settings_writer};

/// The `settings.json` key.
pub const SETTINGS_KEY: &str = "appearance";

/// The value `settings.json`'s key holds; anything missing or broken is the default (Dark).
pub fn from_json(v: &Value) -> Appearance {
    v.as_str()
        .and_then(Appearance::from_word)
        .unwrap_or_default()
}

pub fn to_json(a: Appearance) -> Value {
    json!(a.word())
}

/// The choice as `settings.json` at `file` holds it.
pub fn read(file: &Path) -> Appearance {
    from_json(&crate::settings_file::read(file).get(SETTINGS_KEY))
}

/// Writes it to `settings.json` at `file`, every other key kept.
pub fn save(file: &Path, a: Appearance) -> Result<(), String> {
    crate::settings_file::update(file, SETTINGS_KEY, to_json(a))
}

/// What the engine is told for a look: the scheme and the ground the page area shows before a page has painted.
pub fn page_look(l: &Look) -> PageLook {
    let [r, g, b, _] = l.palette.ground_solid;
    PageLook {
        scheme: if l.dark {
            ColorScheme::Dark
        } else {
            ColorScheme::Light
        },
        background: [r, g, b],
    }
}

/// The choice, Windows' mode and the file.
pub struct ThemeUi {
    pub appearance: Appearance,
    /// Windows' app mode is dark (read at the start, kept up to date by `ThemeChanged`).
    pub system_dark: bool,
    settings_file: PathBuf,
    /// A failed save, said under the card in red.
    pub note: Option<String>,
}

impl ThemeUi {
    pub fn new(profile: &Path) -> Self {
        let settings_file = profile.join(fb_win::names::SETTINGS_FILE);
        Self {
            appearance: read(&settings_file),
            system_dark: fb_win::system_theme::apps_use_dark().unwrap_or(true),
            settings_file,
            note: None,
        }
    }

    /// The palette and side the choice comes to now.
    pub fn look(&self) -> Look {
        self.appearance.resolve(self.system_dark)
    }
}

impl Ctl {
    /// The settings page's Appearance card: the choice at `index`, applied at once (a cross-fade) and saved.
    pub(crate) fn set_appearance(&mut self, index: i32) {
        let Some(a) = Appearance::from_index(index) else {
            return;
        };
        self.theme.note = None;
        if a != self.theme.appearance {
            self.theme.appearance = a;
            self.apply_look(true);
            let file = self.theme.settings_file.clone();
            settings_writer::later(
                "the theme",
                move || save(&file, a),
                |c, e| {
                    c.theme.note = Some(format!("Not saved: {e}"));
                    c.sync();
                },
            );
        }
        self.sync();
    }

    /// Windows' app mode changed (`ThemeChanged`): a window in System follows it.
    pub(crate) fn system_theme_changed(&mut self, dark: bool) {
        if self.theme.system_dark == dark {
            return;
        }
        self.theme.system_dark = dark;
        if self.theme.appearance == Appearance::System {
            self.apply_look(true);
            self.sync();
        }
    }

    /// Puts the look the choice comes to on every window, every frame and the engine. `fade`: cross-fade (a change
    /// made while the window is shown).
    fn apply_look(&mut self, fade: bool) {
        let l = self.theme.look();
        // Windows' "Animation effects" off: the colours jump.
        let jump = self
            .app
            .upgrade()
            .is_none_or(|a| a.global::<crate::Motion>().get_reduce());
        crate::look::apply_theme(&l.palette, l.dark, fade && !jump);
        // Glass bars show the blurred still whatever their saved row says.
        self.backdrop.glass = l.glass;
        self.shell.set_page_look(page_look(&l));
    }

    /// Shows the Appearance card's choice.
    pub(crate) fn show_appearance(&self, app: &AppWindow) {
        app.set_appearance(self.theme.appearance.index());
        app.set_appearance_note(self.theme.note.clone().unwrap_or_default().into());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_choice_round_trips_through_settings_json() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("settings.json");
        assert_eq!(read(&file), Appearance::Dark);
        crate::settings_file::update(&file, "other", json!(1)).unwrap();
        for a in Appearance::ALL {
            save(&file, a).unwrap();
            assert_eq!(read(&file), a);
        }
        // Every other key stays.
        assert_eq!(crate::settings_file::read(&file).get("other"), json!(1));
    }

    #[test]
    fn a_broken_value_is_dark() {
        assert_eq!(from_json(&json!("pink")), Appearance::Dark);
        assert_eq!(from_json(&json!(3)), Appearance::Dark);
        assert_eq!(from_json(&Value::Null), Appearance::Dark);
        assert_eq!(from_json(&json!("glass")), Appearance::Glass);
    }

    #[test]
    fn the_engine_is_told_the_scheme_and_the_ground() {
        let dark = page_look(&Appearance::Dark.resolve(false));
        assert_eq!(dark.scheme, ColorScheme::Dark);
        assert_eq!(dark.background, [0x17, 0x17, 0x17]);
        let light = page_look(&Appearance::System.resolve(false));
        assert_eq!(light.scheme, ColorScheme::Light);
        assert_eq!(light.background, [0xf5, 0xf2, 0xeb]);
        let glass = page_look(&Appearance::Glass.resolve(false));
        assert_eq!(glass.scheme, ColorScheme::Dark);
        // The engine's ground is opaque, glass or not.
        assert_eq!(glass.background, [0x16, 0x18, 0x1f]);
    }
}
