//! The window's arrangement (look plan P4): Classic, Inset (the default: flat window buttons, an inset rounded page
//! card, the address as a centered pill, Back, Forward and Reload at the far left of a row across the window) or Quiet
//! Pro (the same row, the page edge to edge, 1 px lines).
//!
//! Kept in `settings.json` under `window_look` as a word; a missing or broken value is Inset (the picked look). The Slint window takes
//! the choice as `window-look` and lays itself out; the page's view gets round corners from the engine only in the look
//! with a card (`WebBackend::set_page_corners`, device pixels, so a change of scale asks again).
//!
//! Full-window looks of the mockups that are not here: 5A Calm Mica (needs a real Mica spike), 5B Liquid Glass (removed),
//! 5C Warm Paper (keycap buttons, soft shadow pictures, 240 to 450 ms motion), 5D Night Studio (the light beam round
//! the address; the loading sweep of 4.7C is there), 15.5A to 15.5D (an accent border, no border, a lit top edge, a
//! halo: they need a drawn window frame) and 15.7D (a floating card on a tinted ground).

use std::path::{Path, PathBuf};

use fb_theme::look::WindowLook;
use serde_json::{Value, json};
use slint::ComponentHandle;

use crate::{AppWindow, Ctl, settings_writer};

/// The `settings.json` key.
pub const SETTINGS_KEY: &str = "window_look";
/// "Hide Forward when it cannot go" (default off: Forward is always there, dimmed).
pub const HIDE_FORWARD_KEY: &str = "hide_forward";

pub fn read_hide_forward(file: &Path) -> bool {
    crate::settings_file::read(file)
        .get(HIDE_FORWARD_KEY)
        .as_bool()
        .unwrap_or(false)
}

pub fn from_json(v: &Value) -> WindowLook {
    v.as_str()
        .and_then(WindowLook::from_word)
        .unwrap_or_default()
}

pub fn read(file: &Path) -> WindowLook {
    from_json(&crate::settings_file::read(file).get(SETTINGS_KEY))
}

pub fn save(file: &Path, l: WindowLook) -> Result<(), String> {
    crate::settings_file::update(file, SETTINGS_KEY, json!(l.word()))
}

/// The choice, the file and what the engine was last told.
pub struct WindowLookUi {
    pub look: WindowLook,
    /// Hide Forward while it cannot go.
    pub hide_forward: bool,
    settings_file: PathBuf,
    /// The page corners' radius the engine has (device pixels).
    corners_sent: f64,
    /// A failed save, said under the choice in red.
    pub note: Option<String>,
}

impl WindowLookUi {
    pub fn new(profile: &Path) -> Self {
        let settings_file = profile.join(fb_win::names::SETTINGS_FILE);
        Self {
            look: read(&settings_file),
            hide_forward: read_hide_forward(&settings_file),
            settings_file,
            corners_sent: 0.0,
            note: None,
        }
    }
}

impl Ctl {
    /// The settings page's Window look control: the choice at `index`, applied at once and saved.
    pub(crate) fn set_window_look(&mut self, index: i32) {
        let Some(l) = WindowLook::from_index(index) else {
            return;
        };
        self.win.window_look.note = None;
        if l != self.win.window_look.look {
            self.win.window_look.look = l;
            let file = self.win.window_look.settings_file.clone();
            settings_writer::later(
                "the window look",
                move || save(&file, l),
                |c, e| {
                    c.win.window_look.note = Some(format!("Not saved: {e}"));
                    c.sync();
                },
            );
        }
        self.sync();
    }

    /// The settings page's "Hide Forward when it cannot go" switch: flipped, in force at once and saved.
    pub(crate) fn toggle_hide_forward(&mut self) {
        let on = !self.win.window_look.hide_forward;
        self.win.window_look.hide_forward = on;
        self.win.window_look.note = None;
        let file = self.win.window_look.settings_file.clone();
        settings_writer::later(
            "the Forward setting",
            move || crate::settings_file::update(&file, HIDE_FORWARD_KEY, json!(on)),
            |c, e| {
                c.win.window_look.note = Some(format!("Not saved: {e}"));
                c.sync();
            },
        );
        self.sync();
    }

    /// Shows the choice: the window's arrangement, and the page view's corners for the window's scale.
    pub(crate) fn show_window_look(&mut self, app: &AppWindow) {
        let l = self.win.window_look.look;
        app.set_window_look(l.index());
        app.set_hide_forward(self.win.window_look.hide_forward);
        app.set_window_look_note(self.win.window_look.note.clone().unwrap_or_default().into());
        // A page in full screen reaches the monitor's corners.
        let radius = if self.shell.page_full().is_some() {
            0.0
        } else {
            (l.card_radius() * f64::from(app.window().scale_factor())).round()
        };
        if (radius - self.win.window_look.corners_sent).abs() > f64::EPSILON {
            self.win.window_look.corners_sent = radius;
            self.shell.set_page_corners(radius);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_choice_round_trips_through_settings_json() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("settings.json");
        assert_eq!(read(&file), WindowLook::Inset);
        crate::settings_file::update(&file, "other", json!(1)).unwrap();
        for l in WindowLook::ALL {
            save(&file, l).unwrap();
            assert_eq!(read(&file), l);
        }
        assert_eq!(crate::settings_file::read(&file).get("other"), json!(1));
    }

    #[test]
    fn forward_stays_unless_the_setting_hides_it() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("settings.json");
        assert!(!read_hide_forward(&file));
        crate::settings_file::update(&file, HIDE_FORWARD_KEY, json!(true)).unwrap();
        assert!(read_hide_forward(&file));
    }

    #[test]
    fn a_broken_value_is_the_default() {
        assert_eq!(from_json(&json!("pink")), WindowLook::Inset);
        assert_eq!(from_json(&json!(2)), WindowLook::Inset);
        assert_eq!(from_json(&Value::Null), WindowLook::Inset);
        assert_eq!(from_json(&json!("inset")), WindowLook::Inset);
    }
}
