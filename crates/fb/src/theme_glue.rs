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

/// The `settings.json` keys of "Switch with the sun" (the switch) and its place (`{"lat": 60, "lon": 10}`).
pub const SUN_KEY: &str = "sun_theme";
pub const SUN_PLACE_KEY: &str = "sun_place";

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
    /// "Switch with the sun": in System, light by day and dark by night at `place`, not Windows' mode.
    pub sun: bool,
    pub place: crate::sun::Place,
    /// The place choice: a city's index in `sun::CITIES`, or `sun::CUSTOM`.
    pub place_pick: usize,
    /// The sun is down now (looked at each minute, see `Ctl::sun_tick`).
    pub sun_dark: bool,
    settings_file: PathBuf,
    /// A failed save, said under the card in red.
    pub note: Option<String>,
}

/// The place and its choice at the start. A saved place wins; with none saved the Windows time zone may give a
/// city (a guess, kept in memory only: nothing is written until the person picks).
fn initial_place(saved: &serde_json::Value, zone: Option<String>) -> (crate::sun::Place, usize) {
    use crate::sun;
    if let Some(p) = sun::Place::saved(saved) {
        return (p, sun::saved_city(saved));
    }
    if let Some((i, p)) = zone
        .as_deref()
        .and_then(sun::city_for_zone)
        .and_then(|i| sun::city_place(i).map(|p| (i, p)))
    {
        return (p, i);
    }
    (sun::Place::default(), sun::CUSTOM)
}

impl ThemeUi {
    pub fn new(profile: &Path) -> Self {
        let settings_file = profile.join(fb_win::names::SETTINGS_FILE);
        let saved = crate::settings_file::read(&settings_file);
        let (place, place_pick) =
            initial_place(&saved.get(SUN_PLACE_KEY), fb_win::time_zone::name());
        Self {
            appearance: read(&settings_file),
            system_dark: fb_win::system_theme::apps_use_dark().unwrap_or(true),
            sun: saved.get(SUN_KEY).as_bool().unwrap_or(false),
            place,
            place_pick,
            sun_dark: crate::sun::is_dark(crate::sun::now_unix(), place),
            settings_file,
            note: None,
        }
    }

    /// The side System follows: Windows' app mode, or the sun when the switch is on.
    pub fn follows_dark(&self) -> bool {
        if self.sun {
            self.sun_dark
        } else {
            self.system_dark
        }
    }

    /// The palette and side the choice comes to now.
    pub fn look(&self) -> Look {
        self.appearance.resolve(self.follows_dark())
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
        if self.theme.appearance == Appearance::System && !self.theme.sun {
            self.apply_look(true);
            self.sync();
        }
    }

    /// The settings page's "Switch with the sun" switch: flipped, in force at once and saved.
    pub(crate) fn toggle_sun_theme(&mut self) {
        let on = !self.theme.sun;
        self.theme.note = None;
        self.theme.sun = on;
        self.theme.sun_dark = crate::sun::is_dark(crate::sun::now_unix(), self.theme.place);
        if self.theme.appearance == Appearance::System {
            self.apply_look(true);
        }
        let file = self.theme.settings_file.clone();
        settings_writer::later(
            "the sun switch",
            move || crate::settings_file::update(&file, SUN_KEY, json!(on)),
            |c, e| {
                c.theme.note = Some(format!("Not saved: {e}"));
                c.sync();
            },
        );
        self.sync();
    }

    /// The settings page's place choice: city `index`, or Custom (the saved numbers stay). In force at once, saved.
    pub(crate) fn set_sun_place(&mut self, index: i32) {
        let Ok(i) = usize::try_from(index) else {
            return;
        };
        if i > crate::sun::CUSTOM {
            return;
        }
        self.theme.note = None;
        let value = if let Some(p) = crate::sun::city_place(i) {
            self.theme.place = p;
            json!({"lat": p.lat, "lon": p.lon, "name": crate::sun::CITIES[i].0})
        } else {
            let p = self.theme.place;
            json!({"lat": p.lat, "lon": p.lon})
        };
        self.theme.place_pick = i;
        self.theme.sun_dark = crate::sun::is_dark(crate::sun::now_unix(), self.theme.place);
        if self.theme.sun && self.theme.appearance == Appearance::System {
            self.apply_look(true);
        }
        let file = self.theme.settings_file.clone();
        settings_writer::later(
            "the sun place",
            move || crate::settings_file::update(&file, SUN_PLACE_KEY, value),
            |c, e| {
                c.theme.note = Some(format!("Not saved: {e}"));
                c.sync();
            },
        );
        self.sync();
    }

    /// Each minute: the sun may have set or risen. Only a window in System with the switch on cares.
    pub(crate) fn sun_tick(&mut self) {
        if !self.theme.sun {
            return;
        }
        let dark = crate::sun::is_dark(crate::sun::now_unix(), self.theme.place);
        if dark == self.theme.sun_dark {
            return;
        }
        self.theme.sun_dark = dark;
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
        app.set_sun_theme(self.theme.sun);
        app.set_sun_place(i32::try_from(self.theme.place_pick).unwrap_or(0));
        app.set_sun_custom(
            format!(
                "Custom ({:.2}, {:.2})",
                self.theme.place.lat, self.theme.place.lon
            )
            .into(),
        );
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
    fn the_sun_switch_and_place_are_read_and_system_follows_the_sun() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(fb_win::names::SETTINGS_FILE);
        crate::settings_file::update(&file, SUN_KEY, json!(true)).unwrap();
        crate::settings_file::update(&file, SUN_PLACE_KEY, json!({"lat": 1000, "lon": 5})).unwrap();
        let mut t = ThemeUi::new(dir.path());
        assert!(t.sun);
        // A place out of range is Norway.
        // A bad saved place is "nothing saved": the default, or the time zone's city (see `initial_place`).
        assert!(
            t.place.lat.abs() <= 90.0
                && t.place
                    != crate::sun::Place {
                        lat: 1000.0,
                        lon: 5.0
                    }
        );
        t.appearance = Appearance::System;
        t.system_dark = true;
        t.sun_dark = false;
        assert!(!t.look().dark);
        t.sun_dark = true;
        t.system_dark = false;
        assert!(t.look().dark);
        t.sun = false;
        assert!(!t.look().dark);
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

    #[test]
    fn a_saved_place_wins_over_the_time_zone_and_the_zone_only_fills_a_gap() {
        use crate::sun;
        let zone = || Some("Tokyo Standard Time".to_string());
        // Nothing saved: the zone's city (in memory).
        let (p, i) = initial_place(&serde_json::Value::Null, zone());
        assert_eq!(sun::CITIES[i].0, "Tokyo");
        assert_eq!(Some(p), sun::city_place(i));
        // Bad numbers count as nothing saved.
        let (_, i) = initial_place(&json!({"lat": 1000, "lon": 5}), zone());
        assert_eq!(sun::CITIES[i].0, "Tokyo");
        // A saved city and saved custom numbers are never overridden.
        let (p, i) = initial_place(
            &json!({"lat": 51.51, "lon": -0.13, "name": "London"}),
            zone(),
        );
        assert_eq!((sun::CITIES[i].0, p.lat), ("London", 51.51));
        let (p, i) = initial_place(&json!({"lat": 12.0, "lon": 34.0}), zone());
        assert_eq!((i, p.lat, p.lon), (sun::CUSTOM, 12.0, 34.0));
        // No saved place and an unknown zone: the default, shown as Custom.
        let (p, i) = initial_place(&serde_json::Value::Null, Some("Mars".into()));
        assert_eq!((p, i), (sun::Place::default(), sun::CUSTOM));
        let (p, i) = initial_place(&serde_json::Value::Null, None);
        assert_eq!((p, i), (sun::Place::default(), sun::CUSTOM));
    }
}
