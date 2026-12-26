//! Stay ready after closing (Settings > Advanced, off by default; Max's pick, 2026-12-26). The last window closes as
//! always: everything is saved and the program ends. Then a new copy starts with `--standby`: its window is hidden, the
//! engine runs with one empty page, and no page, terminal or other window of the person's is opened. The next start
//! hands over to it as to any running browser, and it shows its window and goes on where a normal start would.
//!
//! Until then it saves nothing, and it does not count as running for the crash card or the setup program. When its engine
//! ends, or the setup program asks (`--end-standby`), it ends too, and starts no other.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use fb_win::names;
use fb_win::single_instance::{self, Acquired, Handoff, InstanceNames};
use slint::ComponentHandle;

use crate::{AppWindow, Ctl, DefaultBrowser, settings_file, settings_writer, wiring, with_win};
use fb_tabs::restore::SavedWindow;

/// The `settings.json` key.
pub(crate) const SETTINGS_KEY: &str = "stay_ready";
pub(crate) const FLAG: &str = "--standby";
pub(crate) const END_FLAG: &str = "--end-standby";
/// How long [`end`] waits for the waiting copy to be gone: its engine may take 5 s.
const END_WITHIN: Duration = Duration::from_secs(10);

/// The run ends because its last window closed with the setting on.
static WANTED: AtomicBool = AtomicBool::new(false);
/// Windows signs out or shuts down: no copy starts any more.
static SESSION_ENDS: AtomicBool = AtomicBool::new(false);
/// The next window is the waiting copy's: born out of sight.
static NEXT: AtomicBool = AtomicBool::new(false);

/// What the waiting copy does once it is wanted.
pub(crate) struct Standby {
    /// The windows beside the first one.
    pub(crate) others: Vec<SavedWindow>,
}

pub(crate) fn enabled(profile: &Path) -> bool {
    let file = settings_file::read(&profile.join(names::SETTINGS_FILE));
    file.get(SETTINGS_KEY).as_bool().unwrap_or(false)
}

pub(crate) fn session_ends() {
    SESSION_ENDS.store(true, Ordering::Relaxed);
}

pub(crate) fn hide_next() {
    NEXT.store(true, Ordering::Relaxed);
}

pub(crate) fn take_next() -> bool {
    NEXT.swap(false, Ordering::Relaxed)
}

/// At the very end of a run, its lock let go: the waiting copy starts, when the last window was closed with the setting
/// on. Outside this run's job, which ends with it.
pub(crate) fn start_if_wanted(user_data_dir: Option<&Path>) {
    if !WANTED.load(Ordering::Relaxed) || SESSION_ENDS.load(Ordering::Relaxed) {
        return;
    }
    let dir = user_data_dir.map(|d| d.to_string_lossy().into_owned());
    let mut args = vec![FLAG];
    if let Some(d) = &dir {
        args.extend(["--user-data-dir", d]);
    }
    let started = std::env::current_exe()
        .and_then(|exe| fb_win::detached::spawn_outside_job(&exe, &args).map(|_| ()));
    match started {
        Ok(()) => log::info!("stay ready: the waiting copy starts"),
        Err(e) => log::warn!("stay ready: the waiting copy could not start: {e}"),
    }
}

/// `--end-standby` (the setup program, before it touches a file): a waiting copy ends, and is waited for. False when a
/// browser still runs after that: one with a window never ends for this.
pub(crate) fn end(instance: &InstanceNames) -> bool {
    let free = || matches!(single_instance::acquire(instance), Ok(Acquired::First(_)));
    if free() {
        return true;
    }
    let ask = [Handoff {
        cwd: String::new(),
        args: vec![String::new(), END_FLAG.into()],
    }];
    let t0 = Instant::now();
    if let Err(e) = single_instance::send_parts(instance, &ask, &mut 0, Duration::from_secs(2)) {
        // It may be ending just now.
        log::info!("end standby: not asked: {e:?}");
    }
    while !free() {
        if t0.elapsed() >= END_WITHIN {
            return false;
        }
        std::thread::sleep(Duration::from_millis(100)); // sync-ok: a program of its own with no window
    }
    true
}

fn show_native(hwnd: isize, how: i32) {
    use windows_sys::Win32::UI::WindowsAndMessaging::ShowWindow;
    // SAFETY: a plain call on our own live window, from its own thread.
    unsafe { ShowWindow(hwnd as *mut _, how) };
}

/// The window goes, as Windows sees it: Slint's own `hide` would destroy it.
pub(crate) fn hide(hwnd: isize) {
    show_native(hwnd, windows_sys::Win32::UI::WindowsAndMessaging::SW_HIDE);
}

impl Ctl {
    /// The last window closes: the run ends, and with the setting on a waiting copy comes after it. Under the e2e none
    /// starts (it could not leave the test's job): the state says so.
    pub(crate) fn shut_down_last(&mut self) {
        if self.stay_ready && !self.quit_wanted && self.standby.is_none() {
            log::info!("stay ready: this run ends, a copy waits after it");
            WANTED.store(!self.e2e, Ordering::Relaxed);
        }
        self.shut_down();
    }

    /// Settings > Advanced > Quit: every window closes, and nothing stays.
    pub(crate) fn quit_for_real(&mut self) {
        self.quit_wanted = true;
        let mut windows = self.shell.windows();
        // A private one first: it may ask about its downloads, and then the others stay too.
        windows.sort_by_key(|id| !self.shell.private_window(*id));
        for id in windows {
            self.ask_close(id);
            if self.ending || self.shell.close_asked() {
                break;
            }
        }
        // The answer may be to stay: the next close is a normal one again.
        self.quit_wanted = self.ending || !self.closing.is_empty();
    }

    pub(crate) fn toggle_stay_ready(&mut self) {
        let on = !self.stay_ready;
        self.stay_ready = on;
        self.sync();
        self.sync_others_soon();
        let file = self.profile.join(names::SETTINGS_FILE);
        settings_writer::later(
            "stay ready after closing",
            move || settings_file::update(&file, SETTINGS_KEY, on.into()),
            |c, _| {
                c.stay_ready = !c.stay_ready;
                c.sync();
            },
        );
    }

    pub(crate) fn show_stay_ready(&self, app: &AppWindow) {
        app.global::<DefaultBrowser>().set_stay(self.stay_ready);
    }

    /// The waiting copy is wanted: its window shows at the saved place, and what a start does goes on.
    pub(crate) fn leave_standby(&mut self) {
        let Some(waited) = self.standby.take() else {
            return;
        };
        let t0 = Instant::now();
        let Some(app) = self.win.app.upgrade() else {
            return;
        };
        let hwnd = self.win.hwnd;
        // The screens may be others than at the close: the place is read and checked now.
        let placed = wiring::place_window(&app, &self.profile, self.e2e);
        if self.e2e {
            use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNOACTIVATE;
            show_native(hwnd, SW_SHOWNOACTIVATE);
        } else {
            use slint::winit_030::WinitWindowAccessor;
            use slint::winit_030::winit::platform::windows::WindowExtWindows;
            app.window()
                .with_winit_window(|w| w.set_skip_taskbar(false));
            // The size again: the move may have changed the scale.
            if let Some(p) = &placed {
                let size = slint::LogicalSize::new(p.width as f32, p.height as f32);
                app.window().set_size(size);
            }
            // Shown once it is drawn: what an unseen window holds is blank.
            fb_win::dwm::cloak(hwnd, true);
            slint::Timer::single_shot(Duration::from_millis(crate::REVEAL_AFTER_MS), move || {
                fb_win::dwm::cloak(hwnd, false);
            });
            show_native(hwnd, windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOW);
            if placed.is_some_and(|p| p.maximised) {
                app.window().set_maximized(true);
            }
            self.marker.arm();
            single_instance::hold_running_mutex();
        }
        crate::ask_frame(&app);
        self.shell.leave_standby();
        self.restore_windows(&waited.others);
        slint::Timer::single_shot(crate::startup::PRESTART_AFTER, || {
            with_win(crate::MAIN_WINDOW, Ctl::prestart_terminal)
        });
        self.sync();
        log::info!("stay ready: the window shows ({:?})", t0.elapsed());
    }
}
