//! The sidebar's key (Ctrl+S unless the person set another; Max, 2026-12-30): its row on the settings page. Kept in
//! `settings.json` as `sidebar_key`, the key's name. Pages and the window read it from `fb_tabs::keymap`.

use std::path::{Path, PathBuf};

use fb_tabs::keymap::{self, Key};

use crate::{AppWindow, Ctl, with_win};

const SETTINGS_KEY: &str = "sidebar_key";

/// The settings page's part for the key.
pub struct SideKeyUi {
    settings_file: PathBuf,
    /// The page waits for a new key, and its line under the key (an error in red when true).
    pub recording: bool,
    pub note: Option<(String, bool)>,
}

/// The saved key: the default for a missing or broken one, and for one the page would refuse.
fn read(file: &Path) -> Key {
    let v = crate::settings_file::read(file).get(SETTINGS_KEY);
    v.as_str()
        .and_then(keymap::parse_key_name)
        .filter(|k| keymap::check_sidebar_key(k).is_ok())
        .unwrap_or(keymap::DEFAULT_SIDEBAR_KEY)
}

fn label(k: &Key) -> String {
    keymap::key_name(k).unwrap_or_else(|| "Ctrl+S".to_string())
}

/// The key's name now, for a tooltip or a line ("" while the terminal or the quick message bar has it).
pub fn key_label() -> String {
    let k = keymap::sidebar_key();
    if k == keymap::terminal_key() || k == keymap::quick_key() {
        return String::new();
    }
    label(&k)
}

impl SideKeyUi {
    /// Made after the other two keys are in force: this one is checked against them.
    pub fn new(profile: &Path) -> Self {
        let settings_file = profile.join(fb_win::names::SETTINGS_FILE);
        keymap::set_sidebar_key(read(&settings_file));
        Self {
            settings_file,
            recording: false,
            note: None,
        }
    }
}

impl Ctl {
    /// "Change": the next key pressed is the new key; Cancel stops waiting. One wait at a time.
    pub(crate) fn side_key_record(&mut self, on: bool) {
        self.win.side_key.recording = on;
        self.win.side_key.note =
            on.then(|| ("Press the new keys. Esc cancels.".to_string(), false));
        if on {
            self.win.term.recording = false;
            self.win.term.key_note = None;
            self.win.quick_keys.recording = false;
            self.win.quick_keys.key_note = None;
        }
        self.sync();
    }

    /// Another key's row waits now: this one stops.
    pub(crate) fn side_key_stop(&mut self) {
        self.win.side_key.recording = false;
        self.win.side_key.note = None;
    }

    pub(crate) fn side_key_recorded(&mut self, text: &str, ctrl: bool, shift: bool, alt: bool) {
        if !self.win.side_key.recording || keymap::is_lone_modifier(text) {
            return;
        }
        let vk = crate::slint_vk(text, ctrl);
        if vk == Some(keymap::vk::ESCAPE) && !(ctrl || shift || alt) {
            self.side_key_stop();
            self.sync();
            return;
        }
        let key = Key::new(vk.unwrap_or(0), ctrl, shift, alt);
        match keymap::check_sidebar_key(&key) {
            Ok(()) => self.set_side_key(key),
            Err(why) => self.win.side_key.note = Some((why.message(&key), true)),
        }
        self.sync();
    }

    pub(crate) fn side_key_reset(&mut self) {
        // The other two may hold it by now.
        let key = keymap::DEFAULT_SIDEBAR_KEY;
        match keymap::check_sidebar_key(&key) {
            Ok(()) => self.set_side_key(key),
            Err(why) => self.win.side_key.note = Some((why.message(&key), true)),
        }
        self.sync();
    }

    fn set_side_key(&mut self, key: Key) {
        keymap::set_sidebar_key(key);
        self.win.side_key.recording = false;
        let words = format!("{} opens and closes the sidebar.", label(&key));
        self.win.side_key.note = Some((words, false));
        let file = self.win.side_key.settings_file.clone();
        crate::settings_writer::later(
            "the sidebar's key",
            move || crate::settings_file::update(&file, SETTINGS_KEY, label(&key).into()),
            |c, e| {
                c.win.side_key.note = Some((format!("Not saved: {e}"), true));
                c.sync();
            },
        );
    }

    /// The key on the settings page and in the Collapse button's tooltip. The wait and the line go with the page.
    pub(crate) fn show_side_key(&mut self, app: &AppWindow, settings_open: bool) {
        if !crate::settings_nav::keys_shown(settings_open, app.get_settings_sub()) {
            self.side_key_stop();
        }
        let k = keymap::sidebar_key();
        app.set_side_key_label(label(&k).into());
        app.set_side_key_tip(key_label().into());
        app.set_side_key_default(k == keymap::DEFAULT_SIDEBAR_KEY);
        app.set_side_key_recording(self.win.side_key.recording);
        let taken = key_label().is_empty();
        let (note, error) = self.win.side_key.note.clone().unwrap_or_else(|| {
            let words = if taken {
                "Another key above has it. Pick a new one."
            } else {
                ""
            };
            (words.to_string(), taken)
        });
        app.set_side_key_note(note.into());
        app.set_side_key_note_error(error);
    }
}

pub fn wire(app: &AppWindow, win: crate::shell::WinId) {
    app.on_side_key_record(move |on| with_win(win, move |c| c.side_key_record(on)));
    app.on_side_key_reset(move || with_win(win, Ctl::side_key_reset));
}

#[cfg(test)]
mod tests {
    use super::*;
    use keymap::vk;

    #[test]
    fn a_saved_key_is_read_and_a_bad_one_is_the_default() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("settings.json");
        let with = |v: &str| {
            crate::settings_file::update(&f, SETTINGS_KEY, v.into()).unwrap();
            read(&f)
        };
        assert_eq!(read(&f), keymap::DEFAULT_SIDEBAR_KEY);
        assert_eq!(with("Ctrl+Shift+S"), Key::new(vk::S, true, true, false));
        // A letter alone, a key of the browser's, and nonsense.
        for bad in ["S", "Ctrl+T", "Banana"] {
            assert_eq!(with(bad), keymap::DEFAULT_SIDEBAR_KEY, "{bad}");
        }
    }
}
