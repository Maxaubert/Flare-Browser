//! The theme choice (look plan P2, picks 1.1A, 1.1D, 1.2C, 1.3B; H2 added OLED, Cream, Noctua and the pickers):
//! Dark, OLED, Light, Cream or Noctua, and on top of it the person's accent colour, background
//! tint and window material (`fb_theme::custom`).
//!
//! Kept in `settings.json` under `appearance` as a word (`"light"`, `"dark"`, `"oled"`, `"cream"`,
//! `"noctua"`). The old `"system"`, and a new profile (one the setup still opens for) with none, start Light or Dark
//! as Windows' apps are; anything else is Dark. The pickers keep `accent` (`"#rrggbb"`), `tint`
//! (a word), `tint_strength` (0 to 1) and `material` (`"solid"`, `"mica"`). Every change goes through `look::apply_theme` (all windows and the DWM
//! frames) and `WebBackend::set_page_look` (the scheme pages are told and the engine's background colour).
//! The removed Liquid glass theme and Glass tint material: a saved `"glass"` reads as Dark, as Solid.

use std::path::{Path, PathBuf};

use fb_theme::custom::{self, Custom, Material, Tint};
use fb_theme::look::{Appearance, Look};
use fb_web::{ColorScheme, PageLook};
use serde_json::{Value, json};
use slint::ComponentHandle;

use crate::dock_style::{self, Styles};
use crate::{AppWindow, Ctl, settings_writer};

/// The `settings.json` key.
pub const SETTINGS_KEY: &str = "appearance";

/// The `settings.json` keys of "Switch with the sun" (the switch) and its place (`{"lat": 60, "lon": 10}`).
pub const SUN_KEY: &str = "sun_theme";
pub const SUN_PLACE_KEY: &str = "sun_place";

/// The `settings.json` keys of the pickers.
pub const ACCENT_KEY: &str = "accent";
pub const TINT_KEY: &str = "tint";
pub const TINT_STRENGTH_KEY: &str = "tint_strength";
pub const MATERIAL_KEY: &str = "material";

/// How long after the last move of the strength slider the choice is saved.
const SAVE_AFTER: std::time::Duration = std::time::Duration::from_millis(400);

/// The pickers' choices as `settings.json` holds them; a missing or broken value is "no choice".
pub fn custom_from(saved: &crate::settings_file::Settings) -> Custom {
    let mut c = Custom::new();
    c.accent = saved.get(ACCENT_KEY).as_str().and_then(custom::parse_hex);
    if let Some(t) = saved.get(TINT_KEY).as_str().and_then(Tint::from_word) {
        c.tint = t;
    }
    if let Some(v) = saved.get(TINT_STRENGTH_KEY).as_f64() {
        c.strength = (v as f32).clamp(0.0, 1.0);
    }
    if let Some(m) = saved
        .get(MATERIAL_KEY)
        .as_str()
        .and_then(Material::from_word)
    {
        c.material = m;
    }
    c
}

/// What Settings says under "Window material" while Mica is chosen. Mica is the window's backdrop, which shows only
/// where the window draws see-through pixels; the software renderer here draws every pixel opaque.
pub const MICA_NOTE: &str = "Mica is asked of Windows, but this window draws every pixel itself, so it looks Solid for now.";

/// The value `settings.json`'s key holds. The old "system", and nothing saved in a new profile (`fresh`), is Light or
/// Dark as Windows' apps are (`windows_dark`); anything else missing or broken is the default (Dark).
pub fn from_json(v: &Value, fresh: bool, windows_dark: Option<bool>) -> Appearance {
    if v.as_str() == Some("system") || (fresh && v.is_null()) {
        return Appearance::for_windows(windows_dark);
    }
    v.as_str()
        .and_then(Appearance::from_word)
        .unwrap_or_default()
}

pub fn to_json(a: Appearance) -> Value {
    json!(a.word())
}

/// The choice as `settings.json` at `file` holds it.
pub fn read(file: &Path, windows_dark: Option<bool>) -> Appearance {
    let saved = crate::settings_file::read(file);
    let fresh = crate::setup_glue::needed(&saved, false);
    from_json(&saved.get(SETTINGS_KEY), fresh, windows_dark)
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
    /// The theme above stands for an old "system" and should be saved.
    pub unsaved: bool,
    /// "Switch with the sun": was part of the System theme. Its rows are hidden (`SettingsSections.sun-offered`) and
    /// it changes nothing until Max says where it belongs.
    pub sun: bool,
    pub place: crate::sun::Place,
    /// The place choice: a city's index in `sun::CITIES`, or `sun::CUSTOM`.
    pub place_pick: usize,
    /// The sun is down now (looked at each minute, see `Ctl::sun_tick`).
    pub sun_dark: bool,
    /// The accent, tint and material the person picked.
    pub custom: Custom,
    /// The dock's colour style of each theme (`dock_style`).
    pub dock_styles: Styles,
    /// The accent field's text (what is typed, or the swatch's hex) and what is wrong with it.
    pub accent_text: String,
    pub accent_note: String,
    /// Saves the tint's strength a moment after the slider stops.
    save_timer: slint::Timer,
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
    /// Under `--e2e` Windows' app mode is not asked (the runs do not depend on the machine's).
    pub fn new(profile: &Path, e2e: bool) -> Self {
        let windows_dark = if e2e {
            None
        } else {
            fb_win::system_theme::apps_use_dark()
        };
        Self::new_with(profile, windows_dark)
    }

    /// [`new`](Self::new) with Windows' app mode given.
    pub fn new_with(profile: &Path, windows_dark: Option<bool>) -> Self {
        let settings_file = profile.join(fb_win::names::SETTINGS_FILE);
        let saved = crate::settings_file::read(&settings_file);
        let (place, place_pick) =
            initial_place(&saved.get(SUN_PLACE_KEY), fb_win::time_zone::name());
        let custom = custom_from(&saved);
        Self {
            appearance: read(&settings_file, windows_dark),
            unsaved: saved.get(SETTINGS_KEY).as_str() == Some("system"),
            accent_text: custom.accent.map(custom::to_hex).unwrap_or_default(),
            accent_note: String::new(),
            custom,
            dock_styles: Styles::from_json(&saved.get(dock_style::KEY)),
            save_timer: slint::Timer::default(),
            system_dark: windows_dark.unwrap_or(true),
            sun: saved.get(SUN_KEY).as_bool().unwrap_or(false),
            place,
            place_pick,
            sun_dark: crate::sun::is_dark(crate::sun::now_unix(), place),
            settings_file,
            note: None,
        }
    }

    /// The side the sun switch would give: Windows' app mode, or the sun when the switch is on.
    #[allow(dead_code)] // parked with "Switch with the sun"
    pub fn follows_dark(&self) -> bool {
        if self.sun {
            self.sun_dark
        } else {
            self.system_dark
        }
    }

    /// The palette and side the choice comes to now.
    pub fn look(&self) -> Look {
        let mut l = self.appearance.resolve();
        l.palette = custom::apply(l.palette, l.dark, &self.custom);
        l
    }
}

impl ThemeUi {
    /// The profile's `settings.json`.
    pub fn settings_file(&self) -> &Path {
        &self.settings_file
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

    /// The dock style picker: style `i` + 1 for the theme in force, on the dock at once and saved.
    pub(crate) fn set_dock_style(&mut self, i: i32) {
        let style = u8::try_from(i.saturating_add(1)).unwrap_or(0);
        if self.theme.dock_styles.set(self.theme.appearance, style) {
            let file = self.theme.settings_file.clone();
            let styles = self.theme.dock_styles;
            settings_writer::later(
                "the dock style",
                move || crate::settings_file::update(&file, dock_style::KEY, styles.to_json()),
                |c, e| {
                    c.theme.note = Some(format!("Not saved: {e}"));
                    c.sync();
                },
            );
        }
        self.sync();
    }

    /// Puts the pickers' choices in force (`fade`: a cross-fade, else a jump) and saves `key` (later).
    fn custom_changed(&mut self, fade: bool, key: &'static str, value: Value) {
        self.apply_look(fade);
        let file = self.theme.settings_file.clone();
        settings_writer::later(
            "the colours",
            move || crate::settings_file::update(&file, key, value),
            |c, e| {
                c.theme.note = Some(format!("Not saved: {e}"));
                c.sync();
            },
        );
    }

    /// The accent swatch `i`.
    pub(crate) fn set_accent_swatch(&mut self, i: i32) {
        let Some((_, c)) = usize::try_from(i).ok().and_then(|i| custom::ACCENTS.get(i)) else {
            return;
        };
        self.set_accent(Some(*c));
    }

    /// An accent colour (None: the theme's own), applied, shown in the field and saved.
    pub(crate) fn set_accent(&mut self, c: Option<custom::Rgb>) {
        self.theme.note = None;
        self.theme.accent_note.clear();
        self.theme.accent_text = c.map(custom::to_hex).unwrap_or_default();
        if self.theme.custom.accent != c {
            self.theme.custom.accent = c;
            self.custom_changed(
                true,
                ACCENT_KEY,
                c.map_or(Value::Null, |c| json!(custom::to_hex(c))),
            );
        }
        self.sync();
    }

    /// The accent field's text changed: a complete colour is applied at once; one that is plainly wrong says so.
    pub(crate) fn accent_text_edited(&mut self, text: &str) {
        let t = text.trim();
        self.theme.accent_text = t.to_string();
        let digits = t.trim_start_matches('#').chars().count();
        match custom::parse_hex(t) {
            Some(c) if digits == 6 || digits == 3 => {
                self.theme.accent_note.clear();
                if self.theme.custom.accent != Some(c) {
                    self.theme.custom.accent = Some(c);
                    self.custom_changed(false, ACCENT_KEY, json!(custom::to_hex(c)));
                }
            }
            _ if digits >= 6 || t.contains(|ch: char| !(ch == '#' || ch.is_ascii_hexdigit())) => {
                self.theme.accent_note = "Not a colour. Write it like #3d8bfd.".into();
            }
            _ => self.theme.accent_note.clear(),
        }
        self.sync();
    }

    /// The tint swatch `i` (0 is none).
    pub(crate) fn set_tint(&mut self, i: i32) {
        let Some(t) = Tint::from_index(i) else { return };
        if self.theme.custom.tint != t {
            self.theme.custom.tint = t;
            self.custom_changed(true, TINT_KEY, json!(t.word()));
        }
        self.sync();
    }

    /// The strength slider moved: in force at once, saved a moment after it stops.
    pub(crate) fn set_tint_strength(&mut self, v: f32) {
        let v = v.clamp(0.0, 1.0);
        if (self.theme.custom.strength - v).abs() < 0.004 {
            return;
        }
        self.theme.custom.strength = v;
        self.apply_look(false);
        self.theme
            .save_timer
            .start(slint::TimerMode::SingleShot, SAVE_AFTER, || {
                crate::with_ctl(|c| {
                    let file = c.theme.settings_file.clone();
                    let v = f64::from(c.theme.custom.strength);
                    settings_writer::later(
                        "the tint strength",
                        move || crate::settings_file::update(&file, TINT_STRENGTH_KEY, json!(v)),
                        |c, e| {
                            c.theme.note = Some(format!("Not saved: {e}"));
                            c.sync();
                        },
                    );
                });
            });
    }

    /// The window material choice. Mica is asked of Windows; see [`MICA_NOTE`].
    pub(crate) fn set_material(&mut self, i: i32) {
        let Some(m) = Material::from_index(i) else {
            return;
        };
        let was = self.theme.custom.material;
        if was == m {
            return;
        }
        self.theme.custom.material = m;
        if (was == Material::Mica) != (m == Material::Mica)
            && let Some(h) = self.win.app.upgrade().and_then(|a| crate::hwnd_of(&a))
        {
            fb_win::dwm::set_mica(h, m == Material::Mica);
        }
        self.custom_changed(true, MATERIAL_KEY, json!(m.word()));
        self.sync();
    }

    /// Windows' app mode changed (`ThemeChanged`): noted only, no theme follows it.
    pub(crate) fn system_theme_changed(&mut self, dark: bool) {
        if self.theme.system_dark == dark {
            return;
        }
        self.theme.system_dark = dark;
    }

    /// The settings page's "Switch with the sun" switch: flipped, in force at once and saved.
    pub(crate) fn toggle_sun_theme(&mut self) {
        let on = !self.theme.sun;
        self.theme.note = None;
        self.theme.sun = on;
        self.theme.sun_dark = crate::sun::is_dark(crate::sun::now_unix(), self.theme.place);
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

    /// Each minute, with the switch on: whether the sun has set or risen (parked: nothing is drawn from it).
    pub(crate) fn sun_tick(&mut self) {
        if !self.theme.sun {
            return;
        }
        let dark = crate::sun::is_dark(crate::sun::now_unix(), self.theme.place);
        if dark == self.theme.sun_dark {
            return;
        }
        self.theme.sun_dark = dark;
    }

    /// The theme Windows gave at the start is made the profile's own ([`ThemeUi::unsaved`]).
    pub(crate) fn save_mapped_theme(&mut self) {
        if !std::mem::take(&mut self.theme.unsaved) {
            return;
        }
        let (file, a) = (self.theme.settings_file.clone(), self.theme.appearance);
        settings_writer::later(
            "the theme",
            move || save(&file, a),
            |c, e| {
                c.theme.note = Some(format!("Not saved: {e}"));
                c.sync();
            },
        );
    }

    /// Puts the look the choice comes to on every window, every frame and the engine. `fade`: cross-fade (a change
    /// made while the window is shown).
    fn apply_look(&mut self, fade: bool) {
        let l = self.theme.look();
        // Windows' "Animation effects" off: the colours jump.
        let jump = self
            .win
            .app
            .upgrade()
            .is_none_or(|a| a.global::<crate::Motion>().get_reduce());
        crate::look::apply_theme(&l.palette, l.dark, fade && !jump);
        self.shell.set_page_look(page_look(&l));
        // Coloured tabs: the washes are made for the theme's text, so a new theme makes them again.
        let ground = crate::tab_colour::Ground::of(&l.palette, l.dark);
        if ground != self.tint_ground {
            self.tint_ground = ground;
            self.sync();
        }
    }

    /// Shows the Appearance card's choice and the pickers.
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
        show_pickers(&app.global::<crate::Appear>(), &self.theme);
    }
}

/// The `Appear` global's inputs from the theme state.
pub fn show_pickers(g: &crate::Appear<'_>, t: &ThemeUi) {
    use slint::{Model, ModelRc, VecModel};
    let colour = |c: [u8; 4]| slint::Color::from_argb_u8(c[3], c[0], c[1], c[2]);
    let rgb = |c: custom::Rgb| slint::Color::from_rgb_u8(c[0], c[1], c[2]);
    if g.get_themes().row_count() != Appearance::ALL.len() {
        let list: Vec<crate::ThemeSwatch> = Appearance::ALL
            .iter()
            .map(|a| {
                let p = a.resolve().palette;
                crate::ThemeSwatch {
                    label: a.label().into(),
                    ground: colour(p.ground),
                    side: colour(p.side),
                    text: colour(p.text),
                    accent: colour(p.accent),
                }
            })
            .collect();
        g.set_themes(ModelRc::new(VecModel::from(list)));
        g.set_accents(ModelRc::new(VecModel::from(
            custom::ACCENTS
                .iter()
                .map(|(_, c)| rgb(*c))
                .collect::<Vec<_>>(),
        )));
        g.set_accent_names(ModelRc::new(VecModel::from(
            custom::ACCENTS
                .iter()
                .map(|(n, _)| slint::SharedString::from(*n))
                .collect::<Vec<_>>(),
        )));
        g.set_tints(ModelRc::new(VecModel::from(
            Tint::ALL
                .iter()
                .map(|k| rgb(k.colour()))
                .collect::<Vec<_>>(),
        )));
        g.set_tint_names(ModelRc::new(VecModel::from(
            Tint::ALL
                .iter()
                .map(|k| slint::SharedString::from(k.label()))
                .collect::<Vec<_>>(),
        )));
        g.set_material_labels(ModelRc::new(VecModel::from(
            Material::ALL
                .iter()
                .map(|m| slint::SharedString::from(m.label()))
                .collect::<Vec<_>>(),
        )));
    }
    // The previews depend on the theme alone: made again only when it changes.
    if g.get_dock_styles_for() != t.appearance.index() {
        g.set_dock_styles_for(t.appearance.index());
        g.set_dock_styles(ModelRc::new(VecModel::from(dock_style::swatches(
            t.appearance,
        ))));
    }
    g.set_dock_style(i32::from(t.dock_styles.get(t.appearance)) - 1);
    let c = t.custom;
    g.set_accent_pick(
        c.accent
            .and_then(|a| custom::ACCENTS.iter().position(|(_, s)| *s == a))
            .map_or(-1, |i| i as i32),
    );
    g.set_accent_set(c.accent.is_some());
    if g.get_accent_hex().as_str() != t.accent_text {
        g.set_accent_hex(t.accent_text.as_str().into());
    }
    g.set_accent_note(t.accent_note.as_str().into());
    g.set_tint(c.tint.index());
    g.set_tint_strength(c.strength);
    g.set_material(c.material.index());
    g.set_material_note(if c.material == Material::Mica {
        MICA_NOTE.into()
    } else {
        "".into()
    });
    g.set_theme_line(theme_line(t.appearance).into());
}

/// The line under the theme picker for the theme in force.
fn theme_line(a: Appearance) -> &'static str {
    match a {
        Appearance::Dark => "The default: warm dark greys and orange.",
        Appearance::Oled => "Pure black, for OLED screens. Cards stay near black.",
        Appearance::Light => "Warm paper and dark ink.",
        Appearance::Cream => "Cream paper, brown ink and a deeper orange.",
        Appearance::Noctua => "Warm browns and beige, like the Noctua fans.",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_choice_round_trips_through_settings_json() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("settings.json");
        assert_eq!(read(&file, Some(true)), Appearance::Dark);
        assert_eq!(read(&file, Some(false)), Appearance::Light);
        crate::settings_file::update(&file, "other", json!(1)).unwrap();
        for a in Appearance::ALL {
            save(&file, a).unwrap();
            assert_eq!(read(&file, Some(false)), a);
        }
        // Every other key stays.
        assert_eq!(crate::settings_file::read(&file).get("other"), json!(1));
    }

    #[test]
    fn the_sun_switch_and_place_are_still_read() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(fb_win::names::SETTINGS_FILE);
        crate::settings_file::update(&file, SUN_KEY, json!(true)).unwrap();
        crate::settings_file::update(&file, SUN_PLACE_KEY, json!({"lat": 1000, "lon": 5})).unwrap();
        let t = ThemeUi::new_with(dir.path(), Some(true));
        assert!(t.sun);
        // A bad saved place is "nothing saved": the default, or the time zone's city (see `initial_place`).
        assert!(
            t.place.lat.abs() <= 90.0
                && t.place
                    != crate::sun::Place {
                        lat: 1000.0,
                        lon: 5.0
                    }
        );
    }

    #[test]
    fn a_new_profile_and_the_old_system_start_as_windows_is_and_the_rest_is_dark() {
        for (dark, want) in [
            (Some(false), Appearance::Light),
            (Some(true), Appearance::Dark),
            (None, Appearance::Dark),
        ] {
            assert_eq!(from_json(&Value::Null, true, dark), want);
            for fresh in [false, true] {
                assert_eq!(from_json(&json!("system"), fresh, dark), want);
                assert_eq!(from_json(&json!("pink"), fresh, dark), Appearance::Dark);
                assert_eq!(from_json(&json!(3), fresh, dark), Appearance::Dark);
                assert_eq!(from_json(&json!("glass"), fresh, dark), Appearance::Dark);
            }
            // A profile with no theme that has been used before keeps the Dark it had.
            assert_eq!(from_json(&Value::Null, false, dark), Appearance::Dark);
        }
        // Through the profile, with both of Windows' modes.
        for dark in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let file = dir.path().join(fb_win::names::SETTINGS_FILE);
            let fresh = ThemeUi::new_with(dir.path(), Some(dark));
            assert_eq!(fresh.look().dark, dark);
            assert!(!fresh.unsaved, "the setup must still open");
            crate::settings_file::update(&file, crate::setup_glue::DONE_KEY, json!(true)).unwrap();
            let used = ThemeUi::new_with(dir.path(), Some(dark));
            assert_eq!(used.appearance, Appearance::Dark);
            assert!(!used.unsaved);
            crate::settings_file::update(&file, SETTINGS_KEY, json!("system")).unwrap();
            let t = ThemeUi::new_with(dir.path(), Some(dark));
            assert_eq!(t.appearance, Appearance::for_windows(Some(dark)));
            assert!(t.unsaved);
        }
    }

    #[test]
    fn the_engine_is_told_the_scheme_and_the_ground() {
        let dark = page_look(&Appearance::Dark.resolve());
        assert_eq!(dark.scheme, ColorScheme::Dark);
        assert_eq!(dark.background, [0x17, 0x17, 0x17]);
        let light = page_look(&Appearance::Light.resolve());
        assert_eq!(light.scheme, ColorScheme::Light);
        assert_eq!(light.background, [0xf4, 0xf5, 0xf6]);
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

    #[test]
    fn old_saved_words_keep_their_meaning_and_new_ones_read() {
        for (w, a) in [
            ("dark", Appearance::Dark),
            ("light", Appearance::Light),
            ("oled", Appearance::Oled),
            ("cream", Appearance::Cream),
            ("noctua", Appearance::Noctua),
        ] {
            assert_eq!(from_json(&json!(w), false, Some(true)), a, "{w}");
        }
    }

    #[test]
    fn a_saved_glass_look_loads_as_dark_and_its_old_keys_are_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(fb_win::names::SETTINGS_FILE);
        std::fs::write(
            &file,
            r##"{"setup_done":true,"appearance":"glass","material":"glass",
                "glass":{"style":"frosted","strength":130},"accent":"#3d8bfd"}"##,
        )
        .unwrap();
        for windows_dark in [Some(false), Some(true), None] {
            let t = ThemeUi::new_with(dir.path(), windows_dark);
            assert_eq!(t.appearance, Appearance::Dark);
            assert_eq!(t.custom.material, Material::Solid);
            assert_eq!(t.custom.accent, Some([0x3d, 0x8b, 0xfd]), "the rest stays");
        }
    }

    #[test]
    fn the_pickers_are_read_saved_and_reach_the_palette_and_the_engine() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(fb_win::names::SETTINGS_FILE);
        // Nothing saved: no change to the theme.
        let t = ThemeUi::new_with(dir.path(), Some(true));
        assert_eq!(t.look().palette, Appearance::Dark.resolve().palette);
        crate::settings_file::update(&file, ACCENT_KEY, json!("#3d8bfd")).unwrap();
        crate::settings_file::update(&file, TINT_KEY, json!("green")).unwrap();
        crate::settings_file::update(&file, TINT_STRENGTH_KEY, json!(2.0)).unwrap();
        crate::settings_file::update(&file, MATERIAL_KEY, json!("glass")).unwrap();
        let mut t = ThemeUi::new_with(dir.path(), Some(true));
        t.appearance = Appearance::Oled;
        t.system_dark = true;
        assert_eq!(t.custom.accent, Some([0x3d, 0x8b, 0xfd]));
        assert_eq!(t.custom.tint, Tint::Green);
        assert_eq!(t.custom.strength, 1.0, "a strength over 1 is 1");
        let l = t.look();
        assert_eq!(&l.palette.accent[..3], &[0x3d, 0x8b, 0xfd]);
        // The engine's page background is the tinted ground, not the theme's black.
        let pl = page_look(&l);
        assert_eq!(pl.scheme, ColorScheme::Dark);
        assert_ne!(pl.background, [0, 0, 0]);
        assert_eq!(pl.background[..], l.palette.ground_solid[..3]);
        // A broken value is "no choice".
        crate::settings_file::update(&file, ACCENT_KEY, json!("orange")).unwrap();
        crate::settings_file::update(&file, TINT_KEY, json!(7)).unwrap();
        let t = ThemeUi::new_with(dir.path(), Some(true));
        assert_eq!(t.custom.accent, None);
        assert_eq!(t.custom.tint, Tint::None);
    }
}
