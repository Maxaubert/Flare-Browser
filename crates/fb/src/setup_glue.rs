//! The first-run setup (look rounds H4 and M3): when it shows, and how it ends.
//!
//! The screen is `ui/setup.slint`, a full-window overlay (the sidebar and the top row are under it; M3, Max: "fullscreen,
//! no tabs on the side"). Its page is still an app page in its own tab (`AppPage::Setup`), so the front tab and the
//! way back at the end stay the shell's. Behind the overlay a drawn mesh drifts at 2 fps (`newtab_art::setup_mesh`,
//! drawn on a thread here, still under reduced motion). Its picks go through the same code as Settings > Look (`Ctl::set_appearance`, `set_accent_swatch`,
//! `set_window_look`, `set_material`), so each one is applied at once and saved the same way. This file holds only the
//! flag `setup_done` in `settings.json` and the two ways to end the page (Start browsing, Skip).

use serde_json::json;

use slint::ComponentHandle;

use crate::newtab_art::{self, Palette};
use crate::settings_file::Settings;
use crate::settings_writer;
use crate::{AppWindow, Ctl, Motion, with_ctl};

/// The `settings.json` key: true once the setup was finished or skipped.
pub const DONE_KEY: &str = "setup_done";

/// The keys that say a person already chose a look in this profile (the Look section's own, saved since H2 and H3).
const LOOK_KEYS: [&str; 7] = [
    crate::theme_glue::SETTINGS_KEY,
    crate::theme_glue::ACCENT_KEY,
    crate::theme_glue::TINT_KEY,
    crate::theme_glue::TINT_STRENGTH_KEY,
    crate::theme_glue::MATERIAL_KEY,
    crate::theme_glue::SUN_KEY,
    crate::window_look::SETTINGS_KEY,
];

/// Whether the setup page opens at the start. Never under `--e2e`; not when the flag is set; not for a profile that
/// already has a saved look (it counts as done); not when the file cannot be read (the flag could not be saved, so
/// the page would come back at every start).
pub fn needed(saved: &Settings, e2e: bool) -> bool {
    if e2e {
        return false;
    }
    match saved {
        Settings::Missing => true,
        Settings::Unreadable(_) => false,
        Settings::Read(m) => {
            let done = m.get(DONE_KEY).and_then(|v| v.as_bool()).unwrap_or(false);
            !done
                && !LOOK_KEYS
                    .iter()
                    .any(|k| m.get(*k).is_some_and(|v| !v.is_null()))
        }
    }
}

/// A drawn frame of the setup's ground: its size, the colours, the step.
type ArtKey = (u32, u32, Palette, u32);

/// The widest picture the ground is drawn at (device pixels): a larger window shows it scaled up, which a soft field
/// and a fine grain stand.
const ART_MAX_W: u32 = 1600;

/// The setup's drawn ground: the frame on show, the one being made, the step and the timer of the drift.
pub struct SetupArt {
    step: u32,
    frame: Option<(ArtKey, slint::Image)>,
    making: Option<ArtKey>,
    timer: slint::Timer,
    e2e: bool,
}

impl SetupArt {
    pub fn new(e2e: bool) -> Self {
        Self {
            step: 0,
            frame: None,
            making: None,
            timer: slint::Timer::default(),
            e2e,
        }
    }
}

/// The size the ground is drawn at for a window of `w` by `h` device pixels.
pub fn art_size(w: u32, h: u32) -> Option<(u32, u32)> {
    if w == 0 || h == 0 {
        return None;
    }
    if w <= ART_MAX_W {
        return Some((w, h));
    }
    let k = f64::from(ART_MAX_W) / f64::from(w);
    Some((ART_MAX_W, ((f64::from(h) * k).round() as u32).max(1)))
}

impl Ctl {
    /// The ground of the setup: the timer runs only while the setup shows, Windows' animation effects are on and it is
    /// not an e2e run; the thread draws the frame the screen wants when it is not the one on show.
    pub(crate) fn show_setup_art(&mut self, app: &AppWindow, on: bool) {
        let reduce = app.global::<Motion>().get_reduce();
        let animating = on && !reduce && !self.setup_art.e2e;
        if animating {
            if !self.setup_art.timer.running() {
                self.setup_art.timer.start(
                    slint::TimerMode::Repeated,
                    std::time::Duration::from_millis(newtab_art::STEP_MS),
                    || with_ctl(Ctl::setup_art_tick),
                );
            }
        } else if self.setup_art.timer.running() {
            self.setup_art.timer.stop();
        }
        if !on || self.setup_art.e2e {
            return;
        }
        let size = app.window().size();
        let Some((w, h)) = art_size(size.width, size.height) else {
            return;
        };
        let step = if animating {
            self.setup_art.step
        } else {
            newtab_art::STILL_STEP
        };
        let key: ArtKey = (w, h, crate::newtab_glue::palette(app), step);
        if self.setup_art.frame.as_ref().map(|f| f.0) != Some(key)
            && self.setup_art.making.is_none()
        {
            self.setup_art.making = Some(key);
            let started = std::thread::Builder::new()
                .name("fb-setup-art".into())
                .spawn(move || {
                    let buf = newtab_art::setup_mesh(key.0, key.1, key.3, &key.2).map(|f| {
                        slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
                            &f.pixels, f.width, f.height,
                        )
                    });
                    let _ = slint::invoke_from_event_loop(move || {
                        with_ctl(move |c| c.setup_art_made(key, buf));
                    });
                });
            if started.is_err() {
                self.setup_art.making = None;
            }
        }
        if let Some((_, img)) = &self.setup_art.frame {
            app.set_setup_art(img.clone());
            app.set_setup_has_art(true);
        }
    }

    /// A frame is ready (None: it could not be made).
    fn setup_art_made(
        &mut self,
        key: ArtKey,
        buf: Option<slint::SharedPixelBuffer<slint::Rgba8Pixel>>,
    ) {
        self.setup_art.making = None;
        if let Some(b) = buf {
            self.setup_art.frame = Some((key, slint::Image::from_rgba8(b)));
        }
        if let Some(app) = self.app.upgrade() {
            let on = app.get_setup_open();
            self.show_setup_art(&app, on);
        }
    }

    /// One step of the drift.
    fn setup_art_tick(&mut self) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        self.setup_art.step = self.setup_art.step.wrapping_add(1);
        let on = app.get_setup_open();
        self.show_setup_art(&app, on);
    }

    /// Start browsing, or Skip, or Escape: the flag is written (what was picked stays, it is saved already) and the
    /// setup tab closes.
    pub(crate) fn setup_end(&mut self) {
        let file = self.theme.settings_file().to_path_buf();
        settings_writer::later(
            "the setup flag",
            move || crate::settings_file::update(&file, DONE_KEY, json!(true)),
            |c, e| {
                c.theme.note = Some(format!("Not saved: {e}"));
                c.sync();
            },
        );
        let acts = self.shell.close_setup();
        self.apply(acts);
    }

    /// Settings > Look > Run setup again: the setup tab opens (or comes to the front). The flag stays set.
    pub(crate) fn run_setup(&mut self) {
        let acts = self.shell.open_setup();
        self.apply(acts);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ground_is_drawn_at_the_window_size_up_to_a_cap() {
        assert_eq!(art_size(1280, 800), Some((1280, 800)));
        assert_eq!(art_size(3200, 1800), Some((1600, 900)));
        assert_eq!(art_size(0, 800), None);
    }

    fn file(dir: &tempfile::TempDir) -> std::path::PathBuf {
        dir.path().join(fb_win::names::SETTINGS_FILE)
    }

    #[test]
    fn a_new_profile_gets_the_setup_and_the_flag_ends_it() {
        let dir = tempfile::tempdir().unwrap();
        let f = file(&dir);
        assert!(needed(&crate::settings_file::read(&f), false));
        // Other settings alone do not count as a chosen look.
        crate::settings_file::update(&f, "sleep", json!({"on": true})).unwrap();
        assert!(needed(&crate::settings_file::read(&f), false));
        crate::settings_file::update(&f, DONE_KEY, json!(true)).unwrap();
        assert!(!needed(&crate::settings_file::read(&f), false));
        // A false flag is not done.
        crate::settings_file::update(&f, DONE_KEY, json!(false)).unwrap();
        assert!(needed(&crate::settings_file::read(&f), false));
    }

    #[test]
    fn never_under_e2e_and_never_for_a_saved_look() {
        let dir = tempfile::tempdir().unwrap();
        let f = file(&dir);
        assert!(!needed(&crate::settings_file::read(&f), true), "e2e");
        for key in LOOK_KEYS {
            let dir = tempfile::tempdir().unwrap();
            let f = file(&dir);
            crate::settings_file::update(&f, key, json!("x")).unwrap();
            assert!(!needed(&crate::settings_file::read(&f), false), "{key}");
        }
        // A key set to null is nothing saved.
        crate::settings_file::update(&f, crate::theme_glue::ACCENT_KEY, serde_json::Value::Null)
            .unwrap();
        assert!(needed(&crate::settings_file::read(&f), false));
    }

    #[test]
    fn a_file_that_cannot_be_read_does_not_ask() {
        assert!(!needed(&Settings::Unreadable("locked".into()), false));
    }

    #[test]
    fn the_picks_the_setup_makes_are_the_looks_own_settings() {
        // The setup saves nothing of its own but the flag: a pick is read back as the Look section reads it, and
        // then the profile counts as done even without the flag.
        let dir = tempfile::tempdir().unwrap();
        let f = file(&dir);
        crate::theme_glue::save(&f, fb_theme::look::Appearance::Cream).unwrap();
        crate::settings_file::update(&f, crate::theme_glue::ACCENT_KEY, json!("#3d8bfd")).unwrap();
        crate::window_look::save(&f, fb_theme::look::WindowLook::Quiet).unwrap();
        crate::settings_file::update(&f, crate::theme_glue::MATERIAL_KEY, json!("mica")).unwrap();
        let t = crate::theme_glue::ThemeUi::new(dir.path());
        assert_eq!(t.appearance, fb_theme::look::Appearance::Cream);
        assert_eq!(t.custom.accent, Some([0x3d, 0x8b, 0xfd]));
        assert_eq!(t.custom.material, fb_theme::custom::Material::Mica);
        assert_eq!(
            crate::window_look::read(&f),
            fb_theme::look::WindowLook::Quiet
        );
        assert!(!needed(&crate::settings_file::read(&f), false));
    }
}
