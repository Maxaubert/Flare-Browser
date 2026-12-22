//! The quick message bar's key (docs/quick-message.md 2.1 and 2.5): its row on the settings page (Max, 2026-12-09:
//! "let it be remappable"), and the key taken from Windows itself while the window is in front, so no page can keep it
//! (Max: "make sure it works on every page overriding whatever keybind it has by default"; `fb_win::front_key`).

use std::path::{Path, PathBuf};

use fb_tabs::keymap::{self, Key};
use fb_win::front_key::{self, Combo, Op, Plan};

use crate::{AppWindow, Ctl, quick_prefs, with_hwnd};

/// The settings page's part for the key, and the key registered with Windows.
pub struct QuickKeyUi {
    settings_file: PathBuf,
    /// The settings page waits for a new key, and its line under the key (an error in red when true).
    pub recording: bool,
    pub key_note: Option<(String, bool)>,
    /// The saved key was not used at the start: the line the page shows the first time it is opened.
    refused_note: Option<String>,
    /// What is registered with Windows, and the key wanted at the last sync (None: none; e2e).
    plan: Plan,
    want: Option<Combo>,
    /// How often the key came from Windows and opened the bar, how often it was handed to the terminal instead, and
    /// how often the terminal's focus change synced the key (e2e).
    presses: u64,
    handed: u64,
    term_syncs: u64,
}

impl QuickKeyUi {
    /// Reads both settable keys from `settings.json` in one order (`quick_prefs::resolve`) and puts them in force, so
    /// the terminal's settings (read after this) see the bar's key. A saved key not used is saved as the default it
    /// fell back to, so the page says so once.
    pub fn new(profile: &Path) -> Self {
        let settings_file = profile.join(fb_win::names::SETTINGS_FILE);
        let keys = quick_prefs::read(&settings_file);
        keymap::set_quick_key(keys.quick);
        keymap::set_terminal_key(keys.term.key);
        if keys.quick_note.is_some()
            && let Err(e) = quick_prefs::save(&settings_file, &keys.quick)
        {
            log::warn!("the quick message key: {e}");
        }
        Self {
            settings_file,
            recording: false,
            key_note: None,
            refused_note: keys.quick_note,
            plan: Plan::default(),
            want: None,
            presses: 0,
            handed: 0,
            term_syncs: 0,
        }
    }
}

/// The key as Windows registers it. The terminal's default key is the key left of 1 on every layout
/// (`keymap::layout_free_vk`); a key named so is registered as the code the layout in use gives that key.
fn combo_of(k: &Key) -> Combo {
    let mut vk = k.vk;
    #[cfg(windows)]
    if vk == keymap::vk::OEM_3 {
        let here = front_key::vk_of_scan(keymap::BACKQUOTE_SCAN);
        if here != 0 {
            vk = here;
        }
    }
    Combo::new(vk, k.ctrl, k.shift, k.alt)
}

/// The window procedure's events, on the UI thread a moment later (the procedure can run inside a call of the
/// controller's, which then holds it).
fn on_front_event(window: isize, e: front_key::Event) {
    let _ = slint::invoke_from_event_loop(move || {
        with_hwnd(window, move |c| match e {
            front_key::Event::Pressed => c.quick_key_pressed(),
            front_key::Event::Active(active) => {
                if !active {
                    // The procedure unregistered the key already.
                    c.win.quick_keys.plan.dropped();
                }
                c.sync_quick_key();
                if active {
                    // Back from another app with the quick bar open: its field takes the keys again.
                    c.quick_main_active();
                }
            }
        })
    });
}

/// Listens on a main window for the key and the window's activation (every run: the e2e posts the key's message).
pub fn install(hwnd: isize) {
    #[cfg(windows)]
    if !front_key::install(hwnd, on_front_event) {
        log::warn!("the quick message key: the window's listener could not be set");
    }
    #[cfg(not(windows))]
    let _ = (hwnd, on_front_event);
}

impl Ctl {
    /// The key Windows should hand the window now: the bar's key, unless the terminal has the keys (it keeps the key,
    /// Ctrl+Space types NUL there) or the settings page waits for a key (the key is what it waits for).
    fn quick_key_wanted(&self, app: &AppWindow) -> Option<Combo> {
        let blocked =
            app.get_term_focused() || app.get_key_recording() || self.win.quick_keys.recording;
        (!blocked).then(|| combo_of(&keymap::quick_key()))
    }

    /// Registers the key while the window is the one in front and it is wanted, and drops it otherwise. Never under
    /// the e2e: a registered key belongs to the whole session, and the e2e's window is in front only on its own desktop
    /// (it posts the key's message instead, and reads what would be registered).
    pub(crate) fn sync_quick_key(&mut self) {
        let Some(app) = self.win.app.upgrade() else {
            return;
        };
        let want = self.quick_key_wanted(&app);
        self.win.quick_keys.want = want;
        if self.e2e {
            return;
        }
        #[cfg(windows)]
        {
            // SAFETY: GetForegroundWindow takes nothing and only reads which window is in front.
            let front =
                unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow() };
            // The main window, or the quick bar's own window (it holds the keys while it is open).
            let in_front = front_key::is_ours(self.win.hwnd, front as isize);
            for op in self.win.quick_keys.plan.step(want.filter(|_| in_front)) {
                match op {
                    Op::Register(c) => {
                        let ok = front_key::register(self.win.hwnd, c);
                        if !ok {
                            log::warn!(
                                "the quick message key: Windows refused {c:?} (another program holds it); pages may keep it"
                            );
                        }
                        self.win.quick_keys.plan.registered(c, ok);
                    }
                    Op::Unregister => front_key::unregister(self.win.hwnd),
                }
            }
        }
    }

    /// The key came from Windows: the bar opens (or closes, when it is open), as the key does from a page.
    fn quick_key_pressed(&mut self) {
        let Some(app) = self.win.app.upgrade() else {
            return;
        };
        // The key is registered only while the window is in front, but it stays registered until this thread handles
        // the window's deactivation: a press that comes after another window came to the front does nothing here (and
        // the sync drops the key). Not under the e2e: its window is never the one in front, and it posts the message.
        #[cfg(windows)]
        if !self.e2e {
            // SAFETY: GetForegroundWindow takes nothing and only reads which window is in front.
            let front =
                unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow() };
            if !front_key::is_ours(self.win.hwnd, front as isize) {
                self.sync_quick_key();
                return;
            }
        }
        let k = keymap::quick_key();
        if self.quick_key_wanted(&app).is_none() {
            // Pressed just as the terminal took the keys or a key started being recorded, before the sync dropped the
            // key: it goes where Slint would have sent it, then the sync drops it.
            self.quick_key_hand_on(&app, &k);
            self.sync_quick_key();
            return;
        }
        self.win.quick_keys.presses += 1;
        log::info!("the quick message key came from Windows");
        self.slint_key(k.vk, (k.ctrl, k.shift, k.alt), false);
    }

    /// The key that came from Windows while something in the window wants it as a key: the settings page waiting for a
    /// key gets it as the key pressed, the terminal's body as typing (Ctrl+Space is NUL to the shell). The terminal's
    /// find field gets nothing (a NUL is not text).
    fn quick_key_hand_on(&mut self, app: &AppWindow, k: &Key) {
        let Some(text) = keymap::slint_text_of_vk(k.vk, k.shift) else {
            return;
        };
        if app.get_key_recording() {
            self.term_key_recorded(&text, k.ctrl, k.shift, k.alt);
        } else if self.win.quick_keys.recording {
            self.quick_key_recorded(&text, k.ctrl, k.shift, k.alt);
        } else if app.get_term_body_focused() {
            self.win.quick_keys.handed += 1;
            self.term_key(&text, k.ctrl, k.shift, k.alt);
        }
    }

    /// The terminal took the keys or gave them up (`changed term-focused` in `app.slint`): the key Windows hands the
    /// window follows at once, so the first press in the terminal is the terminal's.
    pub(crate) fn quick_key_term_focus(&mut self) {
        self.win.quick_keys.term_syncs += 1;
        self.sync_quick_key();
    }

    /// The settings page's "Change" on the quick message key: the next key pressed in the window is the new key
    /// (Escape cancels); Cancel (`on` false) stops waiting. The terminal's key stops waiting (one wait at a time).
    pub(crate) fn quick_key_record(&mut self, on: bool) {
        self.win.quick_keys.recording = on;
        self.win.quick_keys.key_note =
            on.then(|| ("Press the new keys. Esc cancels.".to_string(), false));
        if on {
            self.win.term.recording = false;
            self.win.term.key_note = None;
        }
        self.sync();
    }

    /// A key pressed while the page waits for the quick message key: as the terminal's (`term_key_recorded`), with
    /// the quick message key's rules.
    pub(crate) fn quick_key_recorded(&mut self, text: &str, ctrl: bool, shift: bool, alt: bool) {
        if !self.win.quick_keys.recording {
            return;
        }
        // Slint's own modifier keys (Shift U+0010 to MetaR U+0018) come as keys of their own.
        if text
            .chars()
            .next()
            .is_some_and(|c| ('\u{10}'..='\u{18}').contains(&c))
        {
            return;
        }
        let vk = crate::slint_vk(text, ctrl);
        if vk == Some(keymap::vk::ESCAPE) && !(ctrl || shift || alt) {
            self.win.quick_keys.recording = false;
            self.win.quick_keys.key_note = None;
            self.sync();
            return;
        }
        let key = Key::new(vk.unwrap_or(0), ctrl, shift, alt);
        match keymap::check_quick_key(&key) {
            Ok(()) => {
                self.win.quick_keys.recording = false;
                self.set_quick_key(key);
            }
            Err(why) => self.win.quick_keys.key_note = Some((why.message(&key), true)),
        }
        self.sync();
    }

    /// The settings page's "Reset": Ctrl+Space again.
    pub(crate) fn quick_key_reset(&mut self) {
        self.win.quick_keys.recording = false;
        self.set_quick_key(keymap::DEFAULT_QUICK_KEY);
        self.sync();
    }

    /// The new key is in force at once (the window, the page's key hook and the key from Windows all read it) and
    /// saved.
    fn set_quick_key(&mut self, key: Key) {
        keymap::set_quick_key(key);
        self.win.quick_keys.key_note = Some((
            format!("{} opens the quick message bar.", quick_prefs::label(&key)),
            false,
        ));
        let file = self.win.quick_keys.settings_file.clone();
        crate::settings_writer::later(
            "the quick message key",
            move || quick_prefs::save(&file, &key),
            |c, e| {
                c.win.quick_keys.key_note = Some((format!("Not saved: {e}"), true));
                c.sync();
            },
        );
    }

    /// Shows the key on the settings page (and in the Backgrounds card's line). The wait and the line go when the
    /// page or its Terminal section goes, as the terminal key's do.
    pub(crate) fn show_quick_key(&mut self, app: &AppWindow, settings_open: bool) {
        if !crate::settings_nav::keys_shown(settings_open, app.get_settings_sub()) {
            self.win.quick_keys.recording = false;
            self.win.quick_keys.key_note = None;
        } else if let Some(note) = self.win.quick_keys.refused_note.take() {
            self.win.quick_keys.key_note = Some((note, true));
        }
        let k = keymap::quick_key();
        app.set_quick_key_label(quick_prefs::label(&k).into());
        app.set_quick_key_default(k == keymap::DEFAULT_QUICK_KEY);
        app.set_quick_key_recording(self.win.quick_keys.recording);
        let (note, error) = self.win.quick_keys.key_note.clone().unwrap_or_default();
        app.set_quick_key_note(note.into());
        app.set_quick_key_note_error(error);
        self.sync_quick_key();
    }

    /// The e2e state's part: the page's row, and the key Windows would hand the window.
    pub(crate) fn quick_key_json(&self, app: &AppWindow) -> serde_json::Value {
        serde_json::json!({
            "key": app.get_quick_key_label().to_string(),
            "default": app.get_quick_key_default(),
            "recording": app.get_quick_key_recording(),
            "note": app.get_quick_key_note().to_string(),
            "note_error": app.get_quick_key_note_error(),
            "change": [
                app.get_quick_change_x(),
                app.get_quick_change_y(),
                app.get_quick_change_w(),
                app.get_quick_change_h()
            ],
            "front_key": self.win.quick_keys.want.map(|c| serde_json::json!({"mods": c.mods, "vk": c.vk})),
            "front_presses": self.win.quick_keys.presses,
            "front_handed": self.win.quick_keys.handed,
            "term_syncs": self.win.quick_keys.term_syncs,
        })
    }

    /// The e2e's way to press the key Windows hands the window: its message, posted to the window.
    pub(crate) fn post_quick_key(&self) -> bool {
        #[cfg(windows)]
        {
            front_key::post_pressed(self.win.hwnd)
        }
        #[cfg(not(windows))]
        {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fb_win::front_key::{MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT};

    #[test]
    fn the_keys_register_as_windows_names_them() {
        let c = combo_of(&keymap::DEFAULT_QUICK_KEY);
        assert_eq!((c.mods, c.vk), (MOD_CONTROL | MOD_NOREPEAT, 0x20));
        let c = combo_of(&Key::new(0x4B, true, true, false));
        assert_eq!(
            (c.mods, c.vk),
            (MOD_CONTROL | MOD_SHIFT | MOD_NOREPEAT, 0x4B)
        );
        // The key left of 1 by its place: the layout's own code for it (0xC0 on US, 0xDC on Norwegian).
        let c = combo_of(&Key::new(keymap::vk::OEM_3, true, false, false));
        assert_ne!(c.vk, 0);
        #[cfg(windows)]
        {
            let here = front_key::vk_of_scan(keymap::BACKQUOTE_SCAN);
            assert_eq!(c.vk, if here != 0 { here } else { keymap::vk::OEM_3 });
        }
    }
}
