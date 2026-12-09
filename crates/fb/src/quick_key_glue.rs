//! The quick message bar's key (docs/quick-message.md 2.1 and 2.5): its row on the settings page (Max, 2026-12-09:
//! "let it be remappable"), and the key taken from Windows itself while the window is in front, so no page can keep it
//! (Max: "make sure it works on every page overriding whatever keybind it has by default"; `fb_win::front_key`).

use std::path::{Path, PathBuf};

use fb_tabs::keymap::{self, Key};
use fb_win::front_key::{self, Combo, Op, Plan};

use crate::{AppWindow, Ctl, quick_prefs, with_ctl};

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
    /// How often the key came from Windows (e2e).
    presses: u64,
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
fn on_front_event(e: front_key::Event) {
    let _ = slint::invoke_from_event_loop(move || {
        with_ctl(move |c| match e {
            front_key::Event::Pressed => c.quick_key_pressed(),
            front_key::Event::Active(active) => {
                if !active {
                    // The procedure unregistered the key already.
                    c.quick_keys.plan.dropped();
                }
                c.sync_quick_key();
            }
        })
    });
}

/// Listens on the main window for the key and the window's activation (every run: the e2e posts the key's message).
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
            app.get_term_focused() || app.get_key_recording() || self.quick_keys.recording;
        (!blocked).then(|| combo_of(&keymap::quick_key()))
    }

    /// Registers the key while the window is the one in front and it is wanted, and drops it otherwise. Never under
    /// the e2e: a registered key belongs to the whole session, and the e2e's window is in front only on its own desktop
    /// (it posts the key's message instead, and reads what would be registered).
    pub(crate) fn sync_quick_key(&mut self) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let want = self.quick_key_wanted(&app);
        self.quick_keys.want = want;
        if self.e2e {
            return;
        }
        #[cfg(windows)]
        {
            // SAFETY: GetForegroundWindow takes nothing and only reads which window is in front.
            let front =
                unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow() };
            let in_front = front as isize == self.hwnd;
            for op in self.quick_keys.plan.step(want.filter(|_| in_front)) {
                match op {
                    Op::Register(c) => {
                        let ok = front_key::register(self.hwnd, c);
                        if !ok {
                            log::warn!(
                                "the quick message key: Windows refused {c:?} (another program holds it); pages may keep it"
                            );
                        }
                        self.quick_keys.plan.registered(c, ok);
                    }
                    Op::Unregister => front_key::unregister(self.hwnd),
                }
            }
        }
    }

    /// The key came from Windows: the bar opens (or its field takes the keys back), as the key does from a page.
    fn quick_key_pressed(&mut self) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        if self.quick_key_wanted(&app).is_none() {
            // Pressed as the terminal took the keys or a key started being recorded: the next sync drops the key.
            self.sync_quick_key();
            return;
        }
        self.quick_keys.presses += 1;
        let k = keymap::quick_key();
        log::info!("the quick message key came from Windows");
        self.slint_key(k.vk, (k.ctrl, k.shift, k.alt), false);
    }

    /// The settings page's "Change" on the quick message key: the next key pressed in the window is the new key
    /// (Escape cancels); Cancel (`on` false) stops waiting. The terminal's key stops waiting (one wait at a time).
    pub(crate) fn quick_key_record(&mut self, on: bool) {
        self.quick_keys.recording = on;
        self.quick_keys.key_note =
            on.then(|| ("Press the new keys. Esc cancels.".to_string(), false));
        if on {
            self.term.recording = false;
            self.term.key_note = None;
        }
        self.sync();
    }

    /// A key pressed while the page waits for the quick message key: as the terminal's (`term_key_recorded`), with
    /// the quick message key's rules.
    pub(crate) fn quick_key_recorded(&mut self, text: &str, ctrl: bool, shift: bool, alt: bool) {
        if !self.quick_keys.recording {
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
            self.quick_keys.recording = false;
            self.quick_keys.key_note = None;
            self.sync();
            return;
        }
        let key = Key::new(vk.unwrap_or(0), ctrl, shift, alt);
        match keymap::check_quick_key(&key) {
            Ok(()) => {
                self.quick_keys.recording = false;
                self.set_quick_key(key);
            }
            Err(why) => self.quick_keys.key_note = Some((why.message(&key), true)),
        }
        self.sync();
    }

    /// The settings page's "Reset": Ctrl+Space again.
    pub(crate) fn quick_key_reset(&mut self) {
        self.quick_keys.recording = false;
        self.set_quick_key(keymap::DEFAULT_QUICK_KEY);
        self.sync();
    }

    /// The new key is in force at once (the window, the page's key hook and the key from Windows all read it) and
    /// saved.
    fn set_quick_key(&mut self, key: Key) {
        keymap::set_quick_key(key);
        self.quick_keys.key_note = Some((
            format!("{} opens the quick message bar.", quick_prefs::label(&key)),
            false,
        ));
        if let Err(e) = quick_prefs::save(&self.quick_keys.settings_file, &key) {
            self.quick_keys.key_note = Some((format!("Not saved: {e}"), true));
        }
    }

    /// Shows the key on the settings page (and in the Backgrounds card's line). The wait and the line go when the
    /// page or its Terminal section goes, as the terminal key's do.
    pub(crate) fn show_quick_key(&mut self, app: &AppWindow, settings_open: bool) {
        if !(settings_open && app.get_settings_sub() == 1) {
            self.quick_keys.recording = false;
            self.quick_keys.key_note = None;
        } else if let Some(note) = self.quick_keys.refused_note.take() {
            self.quick_keys.key_note = Some((note, true));
        }
        let k = keymap::quick_key();
        app.set_quick_key_label(quick_prefs::label(&k).into());
        app.set_quick_key_default(k == keymap::DEFAULT_QUICK_KEY);
        app.set_quick_key_recording(self.quick_keys.recording);
        let (note, error) = self.quick_keys.key_note.clone().unwrap_or_default();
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
            "front_key": self.quick_keys.want.map(|c| serde_json::json!({"mods": c.mods, "vk": c.vk})),
            "front_presses": self.quick_keys.presses,
        })
    }

    /// The e2e's way to press the key Windows hands the window: its message, posted to the window.
    pub(crate) fn post_quick_key(&self) -> bool {
        #[cfg(windows)]
        {
            front_key::post_pressed(self.hwnd)
        }
        #[cfg(not(windows))]
        {
            false
        }
    }
}
