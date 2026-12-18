//! The first-run setup (look rounds H4 and M3): when it shows, and how it ends.
//!
//! The screen is `ui/setup.slint`, a full-window overlay (the sidebar and the top row are under it; M3, Max: "fullscreen,
//! no tabs on the side"). Its page is still an app page in its own tab (`AppPage::Setup`), so the front tab and the
//! way back at the end stay the shell's. Behind the overlay a drawn mesh drifts at 2 fps (`newtab_art::setup_mesh`,
//! drawn on a thread here, still under reduced motion). Its picks go through the same code as Settings > Look (`Ctl::set_appearance`, `set_accent_swatch`,
//! `set_window_look`), so each one is applied at once and saved the same way. This file holds only the
//! flag `setup_done` in `settings.json` and the two ways to end the page (Start browsing, Skip).

use serde_json::json;

use slint::ComponentHandle;

use crate::ambient;
use crate::newtab_art::Palette;
use crate::settings_file::Settings;
use crate::settings_writer;
use crate::{AppWindow, Ctl, Motion, shell::WinId, with_win};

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

/// The widest picture the ground is drawn at (device pixels): a larger window shows it scaled up, which a soft field
/// and a fine grain stand.
const ART_MAX_W: u32 = 1600;
/// How often the gate is looked at while the setup shows (ms): a minimised window, battery saver or an animation
/// setting that changed. It repaints nothing.
const WATCH_MS: u64 = 400;

/// What the drawing thread is asked for.
struct Req {
    w: u32,
    h: u32,
    pal: Palette,
    t_ms: u64,
    /// The still frame (animation is off): the picture is kept as long as size and colours stay.
    still: bool,
    sent: std::time::Instant,
}

/// The setup's drawn ground: the picture on show, the thread that makes the next one and the timers.
pub struct SetupArt {
    frame: Option<(u32, u32, Palette, bool)>,
    making: bool,
    /// The frame timer (runs only while the ambient gate is open).
    timer: slint::Timer,
    /// The slow look at the gate while the setup shows.
    watch: slint::Timer,
    started: Option<std::time::Instant>,
    pacer: ambient::Pacer,
    tx: Option<std::sync::mpsc::Sender<Req>>,
    e2e: bool,
    /// Pictures put on screen since the setup last started animating (for the tests).
    shown: u64,
}

impl SetupArt {
    pub fn new(e2e: bool) -> Self {
        Self {
            frame: None,
            making: false,
            timer: slint::Timer::default(),
            watch: slint::Timer::default(),
            started: None,
            pacer: ambient::Pacer::default(),
            tx: None,
            e2e,
            shown: 0,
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

/// The thread that draws: it keeps its buffers, takes the newest request and hands the picture over through the
/// event loop.
fn spawn_worker(win: WinId) -> Option<std::sync::mpsc::Sender<Req>> {
    let (tx, rx) = std::sync::mpsc::channel::<Req>();
    std::thread::Builder::new()
        .name("fb-setup-art".into())
        .spawn(move || {
            let mut mesh = ambient::Mesh::default();
            while let Ok(mut req) = rx.recv() {
                while let Ok(newer) = rx.try_recv() {
                    req = newer;
                }
                let mut buf = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(req.w, req.h);
                let ok = mesh.draw(req.w, req.h, req.t_ms, &req.pal, buf.make_mut_bytes());
                let _ = slint::invoke_from_event_loop(move || {
                    with_win(win, move |c| c.setup_art_made(&req, ok.then_some(buf)));
                });
            }
        })
        .ok()?;
    Some(tx)
}

impl Ctl {
    /// The gate of the ambient motion now.
    fn setup_gate(&self, app: &AppWindow, on: bool) -> ambient::Gate {
        let w = app.window();
        ambient::Gate {
            on,
            reduce: app.global::<Motion>().get_reduce(),
            e2e: self.win.setup_art.e2e,
            saver: on && ambient::battery_saver(),
            hidden: !w.is_visible() || w.is_minimized(),
        }
    }

    /// The ground of the setup. While the gate is open a timer asks for a frame every 33 ms (66 ms when frames are
    /// slow); when it shuts the timer stops and the screen keeps one still frame. A slow watch timer (no repaints)
    /// opens the gate again when a minimised window comes back.
    pub(crate) fn show_setup_art(&mut self, app: &AppWindow, on: bool) {
        let win = self.win_id;
        if !on || self.win.setup_art.e2e {
            self.win.setup_art.timer.stop();
            self.win.setup_art.watch.stop();
            self.win.setup_art.started = None;
            return;
        }
        let gate = self.setup_gate(app, on);
        if !self.win.setup_art.watch.running() {
            self.win.setup_art.watch.start(
                slint::TimerMode::Repeated,
                std::time::Duration::from_millis(WATCH_MS),
                move || with_win(win, Ctl::setup_art_watch),
            );
        }
        if gate.runs() {
            if self.win.setup_art.started.is_none() {
                self.win.setup_art.started = Some(std::time::Instant::now());
            }
            let gap = self.win.setup_art.pacer.interval();
            self.set_art_timer(gap);
            if self.win.setup_art.frame.is_none() {
                self.setup_art_tick();
            }
        } else {
            self.win.setup_art.timer.stop();
            self.win.setup_art.started = None;
            if gate.hidden {
                return;
            }
            self.ask_art(app, true);
        }
    }

    /// (Re)starts the frame timer at `gap` ms when it is not running at that pace.
    fn set_art_timer(&mut self, gap: u64) {
        let win = self.win_id;
        let want = std::time::Duration::from_millis(gap);
        if self.win.setup_art.timer.running() && self.win.setup_art.timer.interval() == want {
            return;
        }
        self.win
            .setup_art
            .timer
            .start(slint::TimerMode::Repeated, want, move || {
                with_win(win, Ctl::setup_art_tick)
            });
    }

    /// Asks the thread for a frame, unless one is being made (or, for a still, the one on show fits).
    fn ask_art(&mut self, app: &AppWindow, still: bool) {
        let size = app.window().size();
        let Some((w, h)) = art_size(size.width, size.height) else {
            return;
        };
        let pal = crate::newtab_glue::palette(app);
        if still && self.win.setup_art.frame == Some((w, h, pal, true)) {
            return;
        }
        if self.win.setup_art.making {
            return;
        }
        if self.win.setup_art.tx.is_none() {
            self.win.setup_art.tx = spawn_worker(self.win_id);
        }
        let t_ms = if still {
            ambient::STILL_T_MS
        } else {
            self.win
                .setup_art
                .started
                .map_or(0, |s| s.elapsed().as_millis() as u64)
        };
        let req = Req {
            w,
            h,
            pal,
            t_ms,
            still,
            sent: std::time::Instant::now(),
        };
        if let Some(tx) = &self.win.setup_art.tx
            && tx.send(req).is_ok()
        {
            self.win.setup_art.making = true;
        }
    }

    /// A frame is ready (None: it could not be made).
    fn setup_art_made(
        &mut self,
        req: &Req,
        buf: Option<slint::SharedPixelBuffer<slint::Rgba8Pixel>>,
    ) {
        self.win.setup_art.making = false;
        let (Some(b), Some(app)) = (buf, self.win.app.upgrade()) else {
            return;
        };
        if !app.get_setup_open() {
            return;
        }
        self.win.setup_art.frame = Some((req.w, req.h, req.pal, req.still));
        app.set_setup_art(slint::Image::from_rgba8(b));
        app.set_setup_has_art(true);
        self.win.setup_art.shown += 1;
        if req.still {
            // The size or colours may have moved on while it was made.
            let on = app.get_setup_open();
            self.show_setup_art(&app, on);
        } else {
            let gap = self
                .win
                .setup_art
                .pacer
                .note(req.sent.elapsed().as_secs_f32() * 1000.0);
            self.set_art_timer(gap);
        }
    }

    /// One frame of the drift.
    fn setup_art_tick(&mut self) {
        let Some(app) = self.win.app.upgrade() else {
            return;
        };
        let on = app.get_setup_open();
        if !self.setup_gate(&app, on).runs() {
            self.show_setup_art(&app, on);
            return;
        }
        self.ask_art(&app, false);
    }

    /// The slow look at the gate.
    fn setup_art_watch(&mut self) {
        let Some(app) = self.win.app.upgrade() else {
            return;
        };
        let on = app.get_setup_open();
        self.show_setup_art(&app, on);
    }

    /// Start browsing, or Skip, or Escape: the flag is written (what was picked stays, it is saved already) and the
    /// setup tab closes.
    pub(crate) fn setup_end(&mut self) {
        let file = self.theme.settings_file().to_path_buf();
        // With no theme picked, the one Windows gave at the start stays the profile's own.
        let theme = self.theme.appearance;
        settings_writer::later(
            "the setup flag",
            move || {
                let saved = crate::settings_file::read(&file).get(crate::theme_glue::SETTINGS_KEY);
                if saved.is_null() {
                    crate::theme_glue::save(&file, theme)?;
                }
                crate::settings_file::update(&file, DONE_KEY, json!(true))
            },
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

    /// Look round W3: a profile whose `settings.json` was written by hand (a theme and done, in any of the encodings
    /// an editor or PowerShell makes, with CRLF line ends) never shows the setup, and its theme is read.
    #[test]
    fn a_hand_written_file_with_a_theme_and_done_skips_the_setup_in_every_encoding() {
        let text = "{\r\n  \"setup_done\": true,\r\n  \"appearance\": \"oled\"\r\n}\r\n";
        let utf16 = |le: bool| {
            let mut b = if le {
                vec![0xFF, 0xFE]
            } else {
                vec![0xFE, 0xFF]
            };
            for u in text.encode_utf16() {
                b.extend(if le { u.to_le_bytes() } else { u.to_be_bytes() });
            }
            b
        };
        let mut bom = vec![0xEF, 0xBB, 0xBF];
        bom.extend(text.as_bytes());
        for (name, bytes) in [
            ("plain", text.as_bytes().to_vec()),
            ("utf-8 with a mark", bom),
            ("utf-16 le", utf16(true)),
            ("utf-16 be", utf16(false)),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let f = file(&dir);
            std::fs::write(&f, bytes).unwrap();
            let saved = crate::settings_file::read(&f);
            assert!(!needed(&saved, false), "{name}: the setup must not open");
            assert_eq!(
                crate::theme_glue::ThemeUi::new_with(dir.path(), Some(true)).appearance,
                fb_theme::look::Appearance::Oled,
                "{name}: the saved theme is used"
            );
        }
        // Only the flag, no look: still done. Only a look, no flag: done too (the look was chosen).
        let dir = tempfile::tempdir().unwrap();
        let f = file(&dir);
        std::fs::write(&f, r#"{"appearance":"oled"}"#).unwrap();
        assert!(!needed(&crate::settings_file::read(&f), false));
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
        let t = crate::theme_glue::ThemeUi::new_with(dir.path(), Some(true));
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
