//! The restore card's window (look pick window.p; PR 83 follow-up): the card after a crash is a window of its own over
//! the page area, made and shown as the centered bar's (`omni_window.rs`) and the downloads popup's
//! (`downloads_popup.rs`) are: its Slint snapshot on a layered window of ours, faded in by the app each 16 ms.
//!
//! - Only the fade moves: in within [`IN_FOR`] (under the 150 ms cap), out within [`OUT_FOR`]. With Windows' animation
//!   effects off (`Motion.reduce`) it comes and goes at once.
//! - It never takes the keys. Its window is layered at alpha 1 (it holds the clicks of its two buttons); what is seen
//!   is the picture window above it.
//! - It is never made under `--e2e` (the marker is not used there, so the card is never asked for).
//! - The card sits in the middle of the page area and follows the main window when it moves or resizes.

use std::time::{Duration, Instant};

use slint::ComponentHandle;
use windows_sys::Win32::Foundation::{HWND, POINT};
use windows_sys::Win32::Graphics::Gdi::{ClientToScreen, CreateRoundRectRgn, SetWindowRgn};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GWL_EXSTYLE, GetWindowLongPtrW, LWA_ALPHA, SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE,
    SWP_NOSIZE, SWP_NOZORDER, SetLayeredWindowAttributes, SetWindowLongPtrW, SetWindowPos,
    ShowWindow, WS_EX_LAYERED, WS_EX_TOOLWINDOW,
};

use crate::crash;
use crate::omni_window::{fade, progress};
use crate::term_glue::hwnd_of_window;
use crate::{CrashDot, CrashWindow, Ctl, shell::WinId, with_win};

/// The fade in and the fade out (both under `Motion.d`'s 150 ms cap).
pub const IN_FOR: Duration = Duration::from_millis(120);
pub const OUT_FOR: Duration = Duration::from_millis(100);
const STEP: Duration = Duration::from_millis(16);
/// The card's width and height (logical px), and the room it keeps from the page area's sides and top.
const WIDTH: f32 = 320.0;
const HEIGHT: f32 = 164.0;
const MARGIN: f32 = 16.0;
const RADIUS: f32 = 12.0;

static NEXT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether the window being made is the card's: born off every screen, inactive, off the taskbar.
pub(crate) fn take_next() -> bool {
    NEXT.swap(false, std::sync::atomic::Ordering::Relaxed)
}

/// The card's width (logical px) in a page area `area_w` wide: [`WIDTH`], less in a narrow window.
pub fn card_width(area_w: f32) -> f32 {
    WIDTH.min(area_w - MARGIN * 2.0).max(200.0)
}

/// The card's top left (physical px, on the screen) for a page area `area` (x, y, w, h) and the card's size
/// (physical px): in the middle, never nearer the area's top than `margin`.
pub fn center_in(area: (i32, i32, i32, i32), size: (i32, i32), margin: i32) -> (i32, i32) {
    let x = area.0 + (area.2 - size.0) / 2;
    let y = area.1 + ((area.3 - size.1) / 2).max(margin);
    (x, y)
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Motion {
    Still,
    In(Instant),
    Out { since: Instant, from: f32 },
}

/// The card window's part of the controller.
pub struct CrashWin {
    window: Option<CrashWindow>,
    hwnd: Option<isize>,
    pixels: Option<isize>,
    motion: Motion,
    timer: slint::Timer,
    /// How far in it is (0 to 1), as last drawn.
    pub t: f32,
    /// On the screen (from its open to the end of its exit).
    pub shown: bool,
    /// The card is owed (set by `show_crash` each sync).
    want: bool,
    at: Option<(i32, i32)>,
    size: Option<(i32, i32)>,
    rgn: Option<(i32, i32)>,
    redraw_due: bool,
    pub steps: u64,
    pub opened: u64,
}

impl CrashWin {
    pub fn new() -> Self {
        Self {
            window: None,
            hwnd: None,
            pixels: None,
            motion: Motion::Still,
            timer: slint::Timer::default(),
            t: 0.0,
            shown: false,
            want: false,
            at: None,
            size: None,
            rgn: None,
            redraw_due: false,
            steps: 0,
            opened: 0,
        }
    }

    fn going_out(&self) -> bool {
        matches!(self.motion, Motion::Out { .. })
    }
}

fn wire(w: &CrashWindow, win: WinId) {
    w.on_restore(move || with_win(win, Ctl::crash_restore));
    w.on_fresh(move || with_win(win, Ctl::crash_fresh));
    use slint::winit_030::WinitWindowAccessor;
    use slint::winit_030::winit::event::WindowEvent;
    w.window().on_winit_window_event(move |w, ev| {
        crate::scale_guard::follow(w, ev);
        match ev {
            WindowEvent::RedrawRequested => with_win(win, Ctl::crash_win_redraw_asked),
            WindowEvent::ScaleFactorChanged { .. } => {
                slint::Timer::single_shot(Duration::ZERO, move || {
                    with_win(win, |c| {
                        c.win.cwin.size = None;
                        c.win.cwin.at = None;
                        c.win.cwin.rgn = None;
                        c.place_crash_win();
                    })
                });
            }
            _ => {}
        }
        slint::winit_030::EventResult::Propagate
    });
}

impl Ctl {
    /// `show_crash`'s word each sync: the card is owed (with its words and dots) or it is not.
    pub(crate) fn crash_win_want(&mut self, owed: bool) {
        if self.e2e {
            return;
        }
        self.win.cwin.want = owed;
        if !owed {
            self.crash_win_out();
            return;
        }
        if self.win.cwin.window.is_none() {
            self.make_crash_win();
        }
        if self.win.cwin.window.is_some() && (!self.win.cwin.shown || self.win.cwin.going_out()) {
            self.fill_crash_win();
            self.begin_crash_win();
        }
    }

    /// Each turn of the main tick: while the card is up it follows the page area.
    pub(crate) fn crash_win_tick(&mut self) {
        if self.win.cwin.window.is_none()
            || !self.win.cwin.shown
            || self.win.cwin.motion != Motion::Still
        {
            return;
        }
        let before = (self.win.cwin.at, self.win.cwin.size);
        self.place_crash_win();
        if (self.win.cwin.at, self.win.cwin.size) != before {
            self.present_crash_win();
        }
    }

    fn make_crash_win(&mut self) -> bool {
        if self.win.cwin.window.is_some() {
            return true;
        }
        if self.win.hwnd == 0 {
            return false;
        }
        crate::set_window_owner(self.win.hwnd);
        NEXT.store(true, std::sync::atomic::Ordering::Relaxed);
        let made = CrashWindow::new();
        NEXT.store(false, std::sync::atomic::Ordering::Relaxed);
        let w = match made {
            Ok(w) => w,
            Err(e) => {
                log::warn!("the restore card's window: {e}");
                return false;
            }
        };
        wire(&w, self.win_id);
        if let Some(app) = self.win.app.upgrade() {
            crate::look::join(&w, &app);
        }
        if let Err(e) = w.show() {
            log::warn!("the restore card's window could not be made: {e}");
        }
        self.win.cwin.window = Some(w);
        self.style_crash_win();
        true
    }

    /// Once winit made its HWND: layered, off the taskbar, hidden.
    fn style_crash_win(&mut self) {
        if self.win.cwin.hwnd.is_some() {
            return;
        }
        let Some(h) = self
            .win
            .cwin
            .window
            .as_ref()
            .and_then(|w| hwnd_of_window(w.window()))
        else {
            return;
        };
        // SAFETY: plain window-manager calls on our own window, from its thread.
        unsafe {
            let ex = GetWindowLongPtrW(h as HWND, GWL_EXSTYLE) as u32;
            SetWindowLongPtrW(
                h as HWND,
                GWL_EXSTYLE,
                (ex | WS_EX_LAYERED | WS_EX_TOOLWINDOW) as isize,
            );
            // Alpha 1, not 0: a fully clear layered window lets the pointer through.
            SetLayeredWindowAttributes(h as HWND, 0, 1, LWA_ALPHA);
            ShowWindow(h as HWND, SW_HIDE);
        }
        let (x, y) = fb_win::window_park::parked_origin();
        self.win.cwin.pixels =
            fb_win::layered::create_overlay(crate::quick_window::PIXELS_CLASS, h, (x, y, 1, 1))
                .map(|p| p as isize);
        if self.win.cwin.pixels.is_none() {
            log::warn!("the restore card's picture window could not be made");
        }
        self.win.cwin.hwnd = Some(h);
    }

    /// The card's words and dots.
    fn fill_crash_win(&mut self) {
        let (Some(w), Some(ask)) = (self.win.cwin.window.as_ref(), self.crash.as_ref()) else {
            return;
        };
        let (colours, more) = crash::dots(&ask.saved);
        let dots: Vec<CrashDot> = colours
            .into_iter()
            .map(|(r, g, b)| CrashDot {
                colour: slint::Color::from_rgb_u8(r, g, b),
            })
            .collect();
        w.set_line(crash::count_line(ask.count).into());
        w.set_dots(slint::ModelRc::new(slint::VecModel::from(dots)));
        w.set_more(crash::more_text(more).into());
    }

    /// Opens the card: its place, its first frame, then its fade in.
    fn begin_crash_win(&mut self) {
        let win = self.win_id;
        let Some(app) = self.win.app.upgrade() else {
            return;
        };
        self.style_crash_win();
        if self.win.cwin.hwnd.is_none() {
            // Not ready yet: the next sync asks again.
            return;
        }
        let moves = !app.global::<crate::Motion>().get_reduce();
        if let Some(w) = self.win.cwin.window.as_ref() {
            crate::look::join(w, &app);
        }
        self.win.cwin.timer.stop();
        self.win.cwin.opened += 1;
        self.win.cwin.motion = Motion::Still;
        self.win.cwin.t = if moves { 0.0 } else { 1.0 };
        self.win.cwin.size = None;
        self.place_crash_win();
        self.show_crash_win();
        self.present_crash_win();
        if moves {
            self.win.cwin.motion = Motion::In(Instant::now());
            self.win.cwin.steps = 0;
            self.win
                .cwin
                .timer
                .start(slint::TimerMode::Repeated, STEP, move || {
                    with_win(win, Ctl::crash_win_step)
                });
        }
    }

    /// Sizes and places the window in the middle of the page area; set only on a change.
    fn place_crash_win(&mut self) {
        let (Some(app), Some(h)) = (self.win.app.upgrade(), self.win.cwin.hwnd) else {
            return;
        };
        let Some(w) = self.win.cwin.window.as_ref() else {
            return;
        };
        let main_scale = app.window().scale_factor().max(0.1);
        let scale = w.window().scale_factor().max(0.1);
        let page = crate::page_rect(&app);
        let width = card_width(page.w as f32 / main_scale).round();
        let logical = (width, HEIGHT);
        let px = (
            (logical.0 * scale).round() as i32,
            (logical.1 * scale).round() as i32,
        );
        if self.win.cwin.size != Some(px) {
            self.win.cwin.size = Some(px);
            w.window()
                .set_size(slint::WindowSize::Logical(slint::LogicalSize::new(
                    logical.0, logical.1,
                )));
        }
        let mut origin = POINT { x: 0, y: 0 };
        // SAFETY: a plain query on our own window.
        unsafe { ClientToScreen(self.win.hwnd as HWND, &raw mut origin) };
        let at = center_in(
            (origin.x + page.x, origin.y + page.y, page.w, page.h),
            px,
            (MARGIN * main_scale).round() as i32,
        );
        if self.win.cwin.at != Some(at) {
            // SAFETY: our own window, moved without activation or a change of order.
            unsafe {
                SetWindowPos(
                    h as HWND,
                    std::ptr::null_mut(),
                    at.0,
                    at.1,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
            self.win.cwin.at = Some(at);
        }
        if self.win.cwin.rgn != Some(px) {
            self.win.cwin.rgn = Some(px);
            // SAFETY: the region is handed to the window, which owns it from then on.
            unsafe {
                let r = (RADIUS * scale).round() as i32 * 2;
                SetWindowRgn(
                    h as HWND,
                    CreateRoundRectRgn(0, 0, px.0 + 1, px.1 + 1, r, r),
                    1,
                );
            }
        }
    }

    /// The window's snapshot, faded to the look, on the picture window.
    fn present_crash_win(&mut self) -> bool {
        self.win.cwin.redraw_due = false;
        let (Some(w), Some(pixels), Some(at)) = (
            self.win.cwin.window.as_ref(),
            self.win.cwin.pixels,
            self.win.cwin.at,
        ) else {
            return false;
        };
        let Ok(shot) = w.window().take_snapshot() else {
            return false;
        };
        let (pw, ph) = (shot.width() as i32, shot.height() as i32);
        let mut px = crate::quick_window::premultiplied_bgra(shot.as_bytes());
        fade(&mut px, self.win.cwin.t);
        fb_win::layered::put_pixels(pixels, POINT { x: at.0, y: at.1 }, pw, ph, &px).is_ok()
    }

    fn crash_win_redraw_asked(&mut self) {
        let win = self.win_id;
        if !self.win.cwin.shown || self.win.cwin.redraw_due || self.win.cwin.motion != Motion::Still
        {
            return;
        }
        self.win.cwin.redraw_due = true;
        slint::Timer::single_shot(Duration::ZERO, move || {
            with_win(win, |c| {
                if c.win.cwin.shown {
                    c.present_crash_win();
                }
            })
        });
    }

    fn show_crash_win(&mut self) {
        let Some(h) = self.win.cwin.hwnd else {
            return;
        };
        // SAFETY: our own windows, shown without activation (the picture window is owned by the card's: above it).
        unsafe {
            ShowWindow(h as HWND, SW_SHOWNOACTIVATE);
            if let Some(p) = self.win.cwin.pixels {
                ShowWindow(p as HWND, SW_SHOWNOACTIVATE);
            }
        }
        self.win.cwin.shown = true;
    }

    fn crash_win_step(&mut self) {
        let now = Instant::now();
        self.win.cwin.steps += 1;
        match self.win.cwin.motion {
            Motion::Still => self.win.cwin.timer.stop(),
            Motion::In(since) => {
                let t = progress(now.saturating_duration_since(since), IN_FOR);
                self.win.cwin.t = t;
                self.present_crash_win();
                if t >= 1.0 {
                    self.win.cwin.motion = Motion::Still;
                    self.win.cwin.timer.stop();
                    self.write_state();
                }
            }
            Motion::Out { since, from } => {
                let p = progress(now.saturating_duration_since(since), OUT_FOR);
                self.win.cwin.t = from * (1.0 - p);
                self.present_crash_win();
                if p >= 1.0 {
                    self.crash_win_gone();
                }
            }
        }
    }

    /// The card leaves by its fade (at once without motion).
    fn crash_win_out(&mut self) {
        let win = self.win_id;
        if self.win.cwin.going_out() || !self.win.cwin.shown {
            return;
        }
        let moves = self
            .win
            .app
            .upgrade()
            .is_some_and(|app| !app.global::<crate::Motion>().get_reduce());
        if !moves {
            self.crash_win_gone();
            return;
        }
        self.win.cwin.motion = Motion::Out {
            since: Instant::now(),
            from: self.win.cwin.t,
        };
        self.win
            .cwin
            .timer
            .start(slint::TimerMode::Repeated, STEP, move || {
                with_win(win, Ctl::crash_win_step)
            });
        self.crash_win_step();
    }

    /// The exit is over (or there is none): the card hides.
    fn crash_win_gone(&mut self) {
        self.win.cwin.motion = Motion::Still;
        self.win.cwin.timer.stop();
        if let Some(h) = self.win.cwin.hwnd
            && self.win.cwin.shown
        {
            // SAFETY: our own windows.
            unsafe {
                if let Some(p) = self.win.cwin.pixels {
                    ShowWindow(p as HWND, SW_HIDE);
                }
                ShowWindow(h as HWND, SW_HIDE);
            }
        }
        self.win.cwin.shown = false;
        self.win.cwin.t = 0.0;
        self.write_state();
    }

    /// The e2e's facts about the card's window.
    pub(crate) fn crash_win_json(&self) -> serde_json::Value {
        serde_json::json!({
            "made": self.win.cwin.window.is_some(),
            "shown": self.win.cwin.shown,
            "want": self.win.cwin.want,
            "t": self.win.cwin.t,
            "at": self.win.cwin.at,
            "size": self.win.cwin.size,
            "steps": self.win.cwin.steps,
            "opened": self.win.cwin.opened,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fades_stay_under_the_motion_cap() {
        assert!(IN_FOR <= Duration::from_millis(150));
        assert!(OUT_FOR <= Duration::from_millis(150));
    }

    #[test]
    fn the_fade_runs_from_clear_to_full_and_never_past() {
        assert_eq!(progress(Duration::ZERO, IN_FOR), 0.0);
        assert_eq!(progress(IN_FOR, IN_FOR), 1.0);
        assert_eq!(progress(IN_FOR * 3, IN_FOR), 1.0);
        let mid = progress(IN_FOR / 2, IN_FOR);
        assert!(mid > 0.5 && mid < 1.0, "ease-out is past half at half time");
    }

    #[test]
    fn the_card_is_narrower_in_a_narrow_window_but_never_tiny() {
        assert_eq!(card_width(1200.0), WIDTH);
        assert_eq!(card_width(WIDTH + MARGIN * 2.0), WIDTH);
        assert_eq!(card_width(300.0), 268.0);
        assert_eq!(card_width(100.0), 200.0);
    }

    #[test]
    fn the_card_sits_in_the_middle_of_the_page_area_and_keeps_off_its_top() {
        // Area at (100, 50), 1000 x 600; card 320 x 164 (physical).
        assert_eq!(
            center_in((100, 50, 1000, 600), (320, 164), 16),
            (100 + 340, 50 + 218)
        );
        // An area shorter than the card: the margin holds it off the top.
        assert_eq!(center_in((0, 0, 400, 100), (320, 164), 16), (40, 16));
    }
}
