//! The centered address bar's own window (Ctrl+L; docs/omni-window.md). Max, 2026-12-14: opening it took half a second
//! on his 4K screen and its drop-down did not show.
//!
//! - The bar used to be drawn in the main window. The page's view is a child window above everything Slint draws, so
//!   the view had to hide behind a still of the page first: about 370 ms to take the still, then a stall of the UI
//!   thread (about 120 ms) in which the bar's 140 ms entrance ran out unseen. Now the bar is a window of its own
//!   (`OmniWindow`), owned by the main window, over the live page: no still, no cover, no hidden view.
//! - What is seen is the window's Slint snapshot (rounded corners and all) on a layered window of our own, as the quick
//!   bar's (`quick_window.rs`): the software renderer presents through GDI with no alpha and leaves holes in a window
//!   that is faded or resized. The Slint window itself is layered at alpha 1 (not seen), holds the keys and the clicks.
//! - The window is made ahead (a second after the start), borderless, off the taskbar and born off every screen
//!   (like the quick bar's, `quick_window.rs`). It is layered for its whole life: its alpha is the entrance (the app
//!   steps it each 16 ms, so a stall of the thread shows as a longer step, never as a lost motion) and its region is
//!   the bar's rounded box.
//! - The entrance is a fade and a slight rise (10 px, from 0 to 255 alpha over [`IN_FOR`]); the exit is the same
//!   backward over [`OUT_FOR`]. Without Windows' animation effects (`Motion.reduce`) it shows and goes at once.
//! - The page dims behind it with the quick bar's dim window (`fb_win::dim_window`) for Dim, Blur and Both of the
//!   settings page's "Search bar background"; Off dims nothing. (Blur needs the page's still, so it dims as Dim does.)
//! - The keys: the window takes them as it shows (`SetActiveWindow`, unless under a plain `--e2e`, where it is
//!   unfocusable and parked with the main window). Its field losing them to the main window (a click on the page or
//!   its chrome) closes the bar ([`Ctl::omni_blurred`]); to another app, it stays.

use std::time::{Duration, Instant};

use slint::ComponentHandle;
use windows_sys::Win32::Foundation::{HWND, POINT};
use windows_sys::Win32::Graphics::Gdi::{ClientToScreen, CreateRoundRectRgn, SetWindowRgn};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GWL_EXSTYLE, GetWindowLongPtrW, LWA_ALPHA, SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE,
    SWP_NOSIZE, SWP_NOZORDER, SetLayeredWindowAttributes, SetWindowLongPtrW, SetWindowPos,
    ShowWindow, WS_EX_LAYERED, WS_EX_TOOLWINDOW,
};

use crate::term_glue::hwnd_of_window;
use crate::{Ctl, OmniWindow, shell, shell::WinId, with_hwnd, with_win};

/// The entrance and the exit.
pub const IN_FOR: Duration = Duration::from_millis(200);
pub const OUT_FOR: Duration = Duration::from_millis(160);
/// How often the motion is stepped.
const STEP: Duration = Duration::from_millis(16);
/// How long after the start the window is made, out of sight.
pub const MAKE_AFTER: Duration = Duration::from_millis(900);
/// The bar's widest, and the room kept at the window's sides, its foot and its fullest list (logical px; as
/// `OmniLook` in `omni.slint`).
const MAX_W: f32 = 640.0;
const SIDE: f32 = 24.0;
const FOOT_GAP: f32 = 16.0;
const TOP_SHARE: f32 = 0.35;
const BAR_HEIGHT: f32 = 36.0;
const INPUT_H: f32 = 54.0;
pub const ROW_H: f32 = 34.0;
const PAD: f32 = 6.0;
const MAX_ROWS: f32 = 11.0;
const HEAD_H: f32 = 26.0;
const RADIUS: f32 = 14.0;
/// How far the bar rises as it comes in (logical px).
const RISE: f32 = 10.0;

static OMNI_NEXT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether the window being made is the bar's: born off every screen, inactive, off the taskbar.
pub(crate) fn take_omni_next() -> bool {
    OMNI_NEXT.swap(false, std::sync::atomic::Ordering::Relaxed)
}

/// The bar's top (logical px, from the window's top): 35 % down the window, raised on a short window so the fullest
/// list still ends inside it, never under the title row.
pub fn rest_y(window_h: f32) -> f32 {
    let full_h = INPUT_H + 1.0 + PAD * 2.0 + MAX_ROWS * ROW_H;
    (BAR_HEIGHT + 32.0)
        .max((window_h * TOP_SHARE).min(window_h - FOOT_GAP - full_h))
        .round()
}

/// The bar's width (logical px) in a window `window_w` wide.
pub fn width_for(window_w: f32) -> f32 {
    MAX_W.min(window_w - SIDE * 2.0).max(120.0)
}

/// The room for the list (logical px) when the bar's top is `top`: it ends [`FOOT_GAP`] above the window's foot.
pub fn list_room(window_h: f32, top: f32) -> f32 {
    (window_h - FOOT_GAP - top - INPUT_H - 1.0 - PAD * 2.0).max(ROW_H)
}

/// How far the entrance has come (0 to 1) after `elapsed` of `span`: ease out.
pub fn progress(elapsed: Duration, span: Duration) -> f32 {
    let x = (elapsed.as_secs_f32() / span.as_secs_f32()).clamp(0.0, 1.0);
    1.0 - (1.0 - x).powi(3)
}

/// How much of its width the bar has as it starts to come in.
const GROW_FROM: f32 = 0.96;

/// `px` (premultiplied BGRA, `from` size) as `to` size, nearest pixel.
pub fn scaled(px: &[u8], from: (i32, i32), to: (i32, i32)) -> Vec<u8> {
    let (fw, fh, tw, th) = (from.0 as i64, from.1 as i64, to.0 as i64, to.1 as i64);
    let mut out = Vec::with_capacity((tw * th * 4) as usize);
    for y in 0..th {
        let sy = (y * fh / th).min(fh - 1);
        for x in 0..tw {
            let sx = (x * fw / tw).min(fw - 1);
            let i = ((sy * fw + sx) * 4) as usize;
            out.extend_from_slice(&px[i..i + 4]);
        }
    }
    out
}

/// Fades premultiplied BGRA pixels to the look `t` (0 to 1).
pub fn fade(px: &mut [u8], t: f32) {
    if t >= 1.0 {
        return;
    }
    let k = (t.clamp(0.0, 1.0) * 256.0) as u32;
    for b in px.iter_mut() {
        *b = ((u32::from(*b) * k) >> 8) as u8;
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Motion {
    Still,
    In(Instant),
    Out { since: Instant, from: f32 },
}

/// The bar window's part of the controller.
pub struct OmniWin {
    pub(crate) window: Option<OmniWindow>,
    pub(crate) hwnd: Option<isize>,
    born: Instant,
    /// On the screen (from its open to the end of its exit).
    pub shown: bool,
    motion: Motion,
    timer: slint::Timer,
    /// How far in it is (0 to 1), as last drawn.
    pub t: f32,
    dim: Option<isize>,
    dims: bool,
    /// Where (device px) and how big (logical px) it was put last.
    at: Option<(i32, i32)>,
    size: (f32, f32),
    /// Its list as last given to the window.
    rows: Vec<crate::SuggestRow>,
    /// The longest wait between two steps of its motion (ms), and the steps, for the e2e.
    step_at: Option<Instant>,
    pub step_gap_ms: f64,
    pub steps: u64,
    /// Open to the first frame shown (ms), for the e2e.
    opened_at: Option<Instant>,
    pub open_ms: Option<f64>,
    /// The window's frames since it showed, and the region's size as last set (device px).
    /// The bar's box in the main window (logical: x, y, w, h), for the e2e.
    pub box_in_window: [f32; 4],
    redraw_due: bool,
    rgn: Option<(i32, i32)>,
    /// The window our pictures go to (layered, owned by the bar's window).
    pixels: Option<isize>,
    /// An open came before the window had its handle (a key in the first second): it begins once it has.
    pending: bool,
    last_seen: Option<(f32, String)>,
}

impl OmniWin {
    pub fn new() -> Self {
        Self {
            window: None,
            hwnd: None,
            born: Instant::now(),
            shown: false,
            motion: Motion::Still,
            timer: slint::Timer::default(),
            t: 0.0,
            dim: None,
            dims: false,
            at: None,
            size: (0.0, 0.0),
            rows: Vec::new(),
            step_at: None,
            step_gap_ms: 0.0,
            steps: 0,
            opened_at: None,
            open_ms: None,
            box_in_window: [0.0; 4],
            redraw_due: false,
            rgn: None,
            pixels: None,
            pending: false,
            last_seen: None,
        }
    }

    /// Whether it has the keys (Slint's focus in its field).
    pub fn focused(&self) -> bool {
        self.window.as_ref().is_some_and(OmniWindow::get_focused)
    }

    /// How far its list is scrolled.
    pub fn scrolled(&self) -> f32 {
        self.window
            .as_ref()
            .map_or(0.0, OmniWindow::get_view_scrolled)
    }

    /// The bar's text.
    pub fn text(&self) -> String {
        self.window
            .as_ref()
            .map(|w| w.get_text().to_string())
            .unwrap_or_default()
    }

    /// Its Slint window (the e2e's keys while it is open).
    pub fn slint_window(&self) -> Option<&slint::Window> {
        self.window.as_ref().map(ComponentHandle::window)
    }

    /// The window is up (shown, or on its way out): the e2e and the sync look at this.
    pub fn going_out(&self) -> bool {
        matches!(self.motion, Motion::Out { .. })
    }
}

/// A click on the dim (from its window procedure; the quick bar's dim has the same one): the bar open closes, on the
/// UI thread a moment later. `owner` is the window the dim is over: it is that window's bar, also when another
/// window was used last.
pub fn dim_clicked(owner: isize) {
    let _ = slint::invoke_from_event_loop(move || {
        with_hwnd(owner, |c| {
            if c.shell.omni() == shell::Omni::Open {
                c.omni_close_outside();
            } else {
                c.quick_close_outside();
            }
        })
    });
}

fn wire(w: &OmniWindow, win: WinId) {
    w.on_submit(move |text| {
        let text = text.to_string();
        with_win(win, move |c| c.omni_submit(&text))
    });
    w.on_escape(move || with_win(win, Ctl::omni_close_outside));
    w.on_typed(move |t| {
        let t = t.to_string();
        with_win(win, move |c| {
            if let Some(app) = c.win.app.upgrade() {
                app.invoke_typed(t.as_str().into());
            }
        })
    });
    w.on_move(move |d| {
        with_win(win, move |c| {
            if let Some(app) = c.win.app.upgrade() {
                app.invoke_suggest_move(d);
            }
        })
    });
    w.on_picked(move |i| {
        with_win(win, move |c| {
            if let Some(app) = c.win.app.upgrade() {
                app.invoke_omni_picked(i);
            }
        })
    });
    w.on_blurred(move || with_win(win, Ctl::omni_blurred));
    w.on_chord(move |text, ctrl, shift, alt, repeat| {
        crate::window_chord(&text, ctrl, shift, alt, repeat, win)
    });
    w.on_box_changed(move |_| with_win(win, Ctl::place_omni_window));
    use slint::winit_030::WinitWindowAccessor;
    use slint::winit_030::winit::event::WindowEvent;
    w.window().on_winit_window_event(move |w, ev| {
        crate::scale_guard::follow(w, ev);
        match ev {
            WindowEvent::RedrawRequested => with_win(win, Ctl::omni_redraw_asked),
            WindowEvent::ScaleFactorChanged { .. } => {
                // After Slint took the new scale (this runs again at the loop's next turn).
                slint::Timer::single_shot(Duration::ZERO, move || {
                    with_win(win, |c| {
                        c.win.owin.size = (0.0, 0.0);
                        c.win.owin.at = None;
                        c.win.owin.rgn = None;
                        c.place_omni_window();
                    })
                });
            }
            _ => {}
        }
        slint::winit_030::EventResult::Propagate
    });
}

impl Ctl {
    /// The window, made ahead out of sight once the app has run a while (`MAKE_AFTER`).
    pub(crate) fn omni_window_tick(&mut self) {
        if self.win.owin.window.is_none()
            && self.win.hwnd != 0
            && self.win.owin.born.elapsed() >= MAKE_AFTER
        {
            self.make_omni_window();
        }
        self.style_omni_window();
        if self.win.owin.pending
            && self.win.owin.hwnd.is_some()
            && self.shell.omni() == shell::Omni::Open
        {
            self.begin_omni_open();
        }
        // Under the e2e the state follows what only the window knows (its list's scroll, its text).
        if self.e2e && self.win.owin.shown {
            let seen = (self.win.owin.scrolled(), self.win.owin.text());
            if self.win.owin.last_seen.as_ref() != Some(&seen) {
                self.win.owin.last_seen = Some(seen);
                self.write_state();
            }
        }
        // The list the shell shows may change with no sync (a reply from the store): the window gets it at the tick.
        if self.shell.omni() == shell::Omni::Open && self.win.owin.shown {
            self.sync_omni_rows();
        }
        // Hidden, it follows the main window (so it has the page area's monitor's scale before an open); shown and
        // still, it follows the main window's moves and size.
        if !self.win.owin.shown || self.win.owin.motion == Motion::Still {
            self.place_omni_window();
        }
    }

    fn make_omni_window(&mut self) -> bool {
        if self.win.owin.window.is_some() {
            return true;
        }
        crate::set_window_owner(self.win.hwnd);
        OMNI_NEXT.store(true, std::sync::atomic::Ordering::Relaxed);
        let made = OmniWindow::new();
        OMNI_NEXT.store(false, std::sync::atomic::Ordering::Relaxed);
        let w = match made {
            Ok(w) => w,
            Err(e) => {
                log::warn!("the search bar's window: {e}");
                return false;
            }
        };
        wire(&w, self.win_id);
        if let Some(app) = self.win.app.upgrade() {
            crate::look::join(&w, &app);
        }
        if let Err(e) = w.show() {
            log::warn!("the search bar's window could not be made ahead: {e}");
        }
        self.win.owin.window = Some(w);
        self.style_omni_window();
        true
    }

    /// Once winit made its HWND: layered (its alpha is the motion), off the taskbar, hidden.
    fn style_omni_window(&mut self) {
        if self.win.owin.hwnd.is_some() {
            return;
        }
        let Some(h) = self
            .win
            .owin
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
        if self.e2e && !self.real_focus {
            fb_win::window_park::make_unfocusable(h);
        }
        let (x, y) = fb_win::window_park::parked_origin();
        self.win.owin.pixels =
            fb_win::layered::create_overlay(crate::quick_window::PIXELS_CLASS, h, (x, y, 1, 1))
                .map(|p| p as isize);
        if self.win.owin.pixels.is_none() {
            log::warn!("the search bar's picture window could not be made");
        }
        self.win.owin.hwnd = Some(h);
    }

    /// Ctrl+L: the bar opens (`fresh`: it was closed; else its keys come back to its field and its text is selected).
    pub(crate) fn open_omni_window(&mut self, fresh: bool) {
        let Some(app) = self.win.app.upgrade() else {
            return;
        };
        if self.win.owin.window.is_none() {
            self.make_omni_window();
        }
        self.style_omni_window();
        let Some(w) = self.win.owin.window.as_ref() else {
            return;
        };
        if !fresh {
            w.invoke_reselect();
            self.omni_window_keys();
            return;
        }
        self.win.owin.opened_at = Some(Instant::now());
        self.win.owin.open_ms = None;
        crate::look::join(w, &app);
        w.set_open(true);
        // A tile's home is changed in it (docs/tiles.md): it shows that, not the page's address.
        let home = self.shell.home_edited().map(slint::SharedString::from);
        w.set_hint(match home {
            Some(_) => "Home address of this tile".into(),
            None => "Search or type an address".into(),
        });
        w.invoke_show(home.unwrap_or_else(|| app.get_url()));
        self.win.owin.dims = self.win.backdrop.search().index() != 0;
        self.win.owin.rows.clear();
        self.sync_omni_rows();
        if self.win.owin.hwnd.is_none() {
            self.win.owin.pending = true;
            return;
        }
        self.begin_omni_open();
    }

    /// The open's motion and first frame, once the window has its handle.
    fn begin_omni_open(&mut self) {
        let win = self.win_id;
        self.win.owin.pending = false;
        let Some(app) = self.win.app.upgrade() else {
            return;
        };
        let moves = !app.global::<crate::Motion>().get_reduce();
        self.win.owin.motion = Motion::Still;
        self.win.owin.t = if moves { 0.0 } else { 1.0 };
        self.place_omni_window();
        self.show_omni_window();
        // The first frame (made once, out of sight at alpha 0) is drawn before the clock starts, so a slow first
        // frame on a big screen does not eat the entrance.
        self.present_omni();
        if moves {
            let now = Instant::now();
            self.win.owin.motion = Motion::In(now);
            self.win.owin.step_at = Some(now);
            self.win.owin.step_gap_ms = 0.0;
            self.win.owin.steps = 0;
            self.win
                .owin
                .timer
                .start(slint::TimerMode::Repeated, STEP, move || {
                    with_win(win, Ctl::omni_step)
                });
        }
        self.omni_window_keys();
    }

    /// The window takes the keys for real (not under a plain e2e: Slint's focus is in its field already).
    pub(crate) fn omni_window_keys(&mut self) {
        if !self.real_focus {
            return;
        }
        let Some(h) = self.win.owin.hwnd else {
            return;
        };
        crate::quick_window::take_keys(h);
    }

    /// Sizes and places the window for the bar's list and the main window now (set only on a change). Sizes are in
    /// the window's own scale (it may still have another monitor's scale than the main window's).
    pub(crate) fn place_omni_window(&mut self) {
        let (Some(app), Some(h)) = (self.win.app.upgrade(), self.win.owin.hwnd) else {
            return;
        };
        let Some(w) = self.win.owin.window.as_ref() else {
            return;
        };
        let main_scale = app.window().scale_factor().max(0.1);
        let scale = w.window().scale_factor().max(0.1);
        let win = app.window().size();
        let (win_w, win_h) = (
            win.width as f32 / main_scale,
            win.height as f32 / main_scale,
        );
        let top = rest_y(win_h);
        let bar_w = width_for(win_w);
        let room = list_room(win_h, top);
        w.set_room(room);
        // The bar's height from its rows (not read back from Slint, which lays out at its next frame).
        let heads = self.win.owin.rows.last().map_or(0, |r| r.lead);
        let rows_h = self.win.owin.rows.len() as f32 * ROW_H + heads as f32 * HEAD_H;
        let bar_h = if self.win.owin.rows.is_empty() {
            INPUT_H
        } else {
            INPUT_H + 1.0 + PAD * 2.0 + rows_h.min(room)
        };
        let size = (bar_w, bar_h);
        self.win.owin.box_in_window = [((win_w - bar_w) / 2.0).round(), top, bar_w, bar_h];
        if size != self.win.owin.size {
            self.win.owin.size = size;
            w.window()
                .set_size(slint::WindowSize::Logical(slint::LogicalSize::new(
                    bar_w, bar_h,
                )));
        }
        let (px_w, px_h) = (
            (bar_w * scale).round() as i32,
            (bar_h * scale).round() as i32,
        );
        let mut origin = POINT { x: 0, y: 0 };
        // SAFETY: a plain query on our own window.
        unsafe { ClientToScreen(self.win.hwnd as HWND, &raw mut origin) };
        let at = (
            origin.x + (((win_w - bar_w) / 2.0).round() * main_scale) as i32,
            origin.y + (top * main_scale).round() as i32,
        );
        if self.win.owin.at != Some(at) {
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
            self.win.owin.at = Some(at);
        }
        // Its rounded box, only when its size changed (the system owns the region once set).
        if self.win.owin.rgn != Some((px_w, px_h)) {
            self.win.owin.rgn = Some((px_w, px_h));
            // SAFETY: the region is handed to the window, which owns it from then on.
            unsafe {
                let r = (RADIUS * scale).round() as i32 * 2;
                SetWindowRgn(
                    h as HWND,
                    CreateRoundRectRgn(0, 0, px_w + 1, px_h + 1, r, r),
                    1,
                );
            }
        }
        if let Some(d) = self
            .win
            .owin
            .dim
            .filter(|_| self.win.owin.dims && self.win.owin.shown)
        {
            let rect = self.page_on_screen(&app);
            fb_win::dim_window::show(d, Some((rect, h)));
        }
    }

    /// Sets how far in the bar is and puts its picture on the screen (with the dim's alpha).
    fn set_omni_look(&mut self, t: f32) {
        self.win.owin.t = t;
        self.place_omni_window();
        if let (true, Some(d)) = (self.win.owin.dims, self.win.owin.dim) {
            let full = f32::from(fb_win::dim_window::DIM_ALPHA);
            fb_win::dim_window::set_alpha(d, (full * t).round() as u8);
        }
        self.present_omni();
    }

    /// The window's snapshot, faded to the look and risen as it comes in, on the picture window.
    pub(crate) fn present_omni(&mut self) -> bool {
        self.win.owin.redraw_due = false;
        let (Some(app), Some(w), Some(pixels), Some(at)) = (
            self.win.app.upgrade(),
            self.win.owin.window.as_ref(),
            self.win.owin.pixels,
            self.win.owin.at,
        ) else {
            return false;
        };
        let Ok(shot) = w.window().take_snapshot() else {
            return false;
        };
        let px = crate::quick_window::premultiplied_bgra(shot.as_bytes());
        let (pw, ph) = (shot.width() as i32, shot.height() as i32);
        let scale = app.window().scale_factor().max(0.1);
        // The entrance: from 96 % of its width and 10 px higher, fading in (the look the bar had in the main window).
        let k = GROW_FROM + (1.0 - GROW_FROM) * self.win.owin.t;
        let (nw, nh) = (
            ((pw as f32) * k).round() as i32,
            ((ph as f32) * k).round() as i32,
        );
        let mut px = if nw == pw {
            px
        } else {
            scaled(&px, (pw, ph), (nw, nh))
        };
        fade(&mut px, self.win.owin.t);
        let rise = (RISE * scale * (1.0 - self.win.owin.t)).round() as i32;
        let x = at.0 + (pw - nw) / 2;
        fb_win::layered::put_pixels(pixels, POINT { x, y: at.1 - rise }, nw, nh, &px).is_ok()
    }

    /// The window asked to be drawn (its caret, its text, a new list): its picture goes on the screen at the next turn.
    pub(crate) fn omni_redraw_asked(&mut self) {
        let win = self.win_id;
        if !self.win.owin.shown || self.win.owin.redraw_due || self.win.owin.motion != Motion::Still
        {
            return;
        }
        self.win.owin.redraw_due = true;
        slint::Timer::single_shot(Duration::ZERO, move || {
            with_win(win, |c| {
                if c.win.owin.shown {
                    c.present_omni();
                }
            })
        });
    }

    fn show_omni_window(&mut self) {
        let Some(h) = self.win.owin.hwnd else {
            return;
        };
        self.show_omni_dim();
        // SAFETY: our own windows, shown without activation (the picture window is owned by the bar's: above it).
        unsafe {
            ShowWindow(h as HWND, SW_SHOWNOACTIVATE);
            if let Some(p) = self.win.owin.pixels {
                ShowWindow(p as HWND, SW_SHOWNOACTIVATE);
            }
        }
        self.win.owin.shown = true;
        if let Some(at) = self.win.owin.opened_at {
            self.win.owin.open_ms = Some(at.elapsed().as_secs_f64() * 1000.0);
        }
    }

    /// The dim behind the bar (made at its first use), over the page area, under the bar's window.
    fn show_omni_dim(&mut self) {
        if !self.win.owin.dims {
            return;
        }
        let (Some(app), Some(h)) = (self.win.app.upgrade(), self.win.owin.hwnd) else {
            return;
        };
        let rect = self.page_on_screen(&app);
        if self.win.owin.dim.is_none() {
            self.win.owin.dim = fb_win::dim_window::create(self.win.hwnd, rect, dim_clicked);
            if self.win.owin.dim.is_none() {
                log::warn!("the search bar's dim could not be made");
            }
        }
        if let Some(d) = self.win.owin.dim {
            fb_win::dim_window::set_alpha(
                d,
                (f32::from(fb_win::dim_window::DIM_ALPHA) * self.win.owin.t).round() as u8,
            );
            fb_win::dim_window::show(d, Some((rect, h)));
        }
    }

    /// One step of the motion: its look, its alpha and rise, the dim; at its end the bar is open, or it hides.
    fn omni_step(&mut self) {
        let now = Instant::now();
        if let Some(last) = self.win.owin.step_at.replace(now) {
            let gap = now.saturating_duration_since(last).as_secs_f64() * 1000.0;
            self.win.owin.step_gap_ms = self.win.owin.step_gap_ms.max(gap);
        }
        self.win.owin.steps += 1;
        match self.win.owin.motion {
            Motion::Still => self.win.owin.timer.stop(),
            Motion::In(since) => {
                let t = progress(now.saturating_duration_since(since), IN_FOR);
                self.set_omni_look(t);
                if t >= 1.0 {
                    self.win.owin.motion = Motion::Still;
                    self.win.owin.timer.stop();
                    self.write_state();
                }
            }
            Motion::Out { since, from } => {
                let p = progress(now.saturating_duration_since(since), OUT_FOR);
                self.set_omni_look(from * (1.0 - p));
                if p >= 1.0 {
                    self.omni_window_gone();
                }
            }
        }
    }

    /// The bar was closed (`Shell::close_omni`): it leaves by its motion, then the page takes the keys
    /// ([`Ctl::omni_window_gone`]); with no motion (or not shown) at once.
    fn omni_window_out(&mut self) {
        let win = self.win_id;
        if self.win.owin.going_out() {
            return;
        }
        let moves = self
            .win
            .app
            .upgrade()
            .is_some_and(|app| !app.global::<crate::Motion>().get_reduce());
        if !moves || !self.win.owin.shown {
            self.omni_window_gone();
            return;
        }
        if let Some(w) = self.win.owin.window.as_ref() {
            w.set_open(false);
        }
        self.win.owin.motion = Motion::Out {
            since: Instant::now(),
            from: self.win.owin.t,
        };
        self.win
            .owin
            .timer
            .start(slint::TimerMode::Repeated, STEP, move || {
                with_win(win, Ctl::omni_step)
            });
        self.omni_step();
    }

    /// The exit is over (or there is none): the window and the dim hide, and the shell's bar is finished (the keys go
    /// to what is in front).
    fn omni_window_gone(&mut self) {
        self.win.owin.motion = Motion::Still;
        self.win.owin.timer.stop();
        self.hide_omni_window();
        self.omni_faded();
    }

    fn hide_omni_window(&mut self) {
        if let Some(h) = self.win.owin.hwnd
            && self.win.owin.shown
        {
            // SAFETY: our own windows.
            unsafe {
                if let Some(p) = self.win.owin.pixels {
                    ShowWindow(p as HWND, SW_HIDE);
                }
                ShowWindow(h as HWND, SW_HIDE);
            }
        }
        if let Some(d) = self.win.owin.dim {
            fb_win::dim_window::show(d, None);
        }
        self.win.owin.shown = false;
        self.win.owin.t = 0.0;
        if let Some(w) = self.win.owin.window.as_ref() {
            w.set_open(false);
        }
    }

    /// At each sync: the shell's bar closed another way while the window shows (another chord, a tab picked from it):
    /// the window leaves too; and the list the shell has goes into the window.
    pub(crate) fn sync_omni_window(&mut self) {
        match self.shell.omni() {
            shell::Omni::Open => self.sync_omni_rows(),
            shell::Omni::Closing if self.win.owin.shown => self.omni_window_out(),
            shell::Omni::Closed if self.win.owin.shown => {
                self.win.owin.motion = Motion::Still;
                self.win.owin.timer.stop();
                self.hide_omni_window();
            }
            _ => {}
        }
    }

    /// Gives the window the list the shell shows now, when it changed.
    fn sync_omni_rows(&mut self) {
        // The same inline autofill as the toolbar's field (one rule, `Library::autofill`).
        if let (Some(w), Some((typed, full))) =
            (self.win.owin.window.as_ref(), self.win.shown.fill.as_ref())
            && w.get_fill_gen() != self.win.shown.fill_gen
        {
            w.set_fill_typed(typed.as_str().into());
            w.set_fill_text(full.as_str().into());
            w.set_fill_from(i32::try_from(typed.len()).unwrap_or(0));
            w.set_fill_to(i32::try_from(full.len()).unwrap_or(0));
            w.set_fill_gen(self.win.shown.fill_gen);
        }
        let rows = self.win.shown.suggestions.clone();
        if rows == self.win.owin.rows {
            return;
        }
        if let Some(w) = self.win.owin.window.as_ref() {
            w.set_rows(slint::ModelRc::new(slint::VecModel::from(rows.clone())));
            // New rows with none picked start at the list's top (a row picked scrolls itself into view).
            if rows.iter().all(|r| !r.selected) {
                w.invoke_to_top();
            }
        }
        self.win.owin.rows = rows;
        self.place_omni_window();
        if self.win.owin.shown && self.win.owin.motion == Motion::Still {
            self.present_omni();
        }
    }

    /// Escape or a click outside: the bar closes.
    pub(crate) fn omni_close_outside(&mut self) {
        let acts = self.shell.close_omni(self.omni_fade());
        self.omni_closed(acts);
    }

    /// The window the e2e's keys go to: the centered bar's while it shows, else the quick bar's while it is open.
    pub(crate) fn keys_window(&self) -> Option<&slint::Window> {
        if self.win.owin.shown && self.shell.omni() == shell::Omni::Open {
            self.win.owin.slint_window()
        } else {
            self.quick_keys_window()
        }
    }

    /// The e2e's facts about the bar's window.
    pub(crate) fn omni_window_json(&self) -> serde_json::Value {
        let w = self.win.owin.window.as_ref();
        serde_json::json!({
            "made": w.is_some(),
            "shown": self.win.owin.shown,
            "t": self.win.owin.t,
            "focused": self.win.owin.focused(),
            "text": self.win.owin.text(),
            "selection": w.map(|w| [w.get_sel_anchor(), w.get_sel_cursor()]),
            "at": self.win.owin.at,
            "size": [self.win.owin.size.0, self.win.owin.size.1],
            "rows_y": w.map(OmniWindow::get_rows_y),
            "head_h": w.map(OmniWindow::get_head_h),
            "list_bottom": w.map(OmniWindow::get_list_bottom),
            "list_scrolls": w.map(OmniWindow::get_list_scrolls),
            "view_top": w.map(OmniWindow::get_view_top),
            "view_h": w.map(OmniWindow::get_view_h),
            "scrolled": w.map(OmniWindow::get_view_scrolled),
            "box": self.win.owin.box_in_window,
            "dims": self.win.owin.dims,
            "steps": self.win.owin.steps,
            "step_gap_ms": self.win.owin.step_gap_ms,
            "open_ms": self.win.owin.open_ms,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bar_sits_35_percent_down_and_rises_on_a_short_window() {
        assert_eq!(rest_y(1000.0), 350.0);
        // A short window: raised so the fullest list ends inside it, never above the title row's end.
        let short = rest_y(600.0);
        assert!(short < 600.0 * TOP_SHARE);
        assert!(short >= BAR_HEIGHT + 32.0);
    }

    #[test]
    fn the_bar_is_640_wide_at_most_and_keeps_its_sides() {
        assert_eq!(width_for(2000.0), 640.0);
        assert_eq!(width_for(500.0), 452.0);
    }

    #[test]
    fn the_entrance_eases_out_and_is_clamped() {
        let span = Duration::from_millis(100);
        assert_eq!(progress(Duration::ZERO, span), 0.0);
        assert_eq!(progress(Duration::from_millis(100), span), 1.0);
        assert_eq!(progress(Duration::from_secs(5), span), 1.0);
        assert!(progress(Duration::from_millis(50), span) > 0.5);
    }

    #[test]
    fn a_fade_scales_every_channel_and_leaves_a_full_look_alone() {
        let mut px = vec![200u8, 100, 50, 255];
        fade(&mut px, 1.0);
        assert_eq!(px, [200, 100, 50, 255]);
        fade(&mut px, 0.5);
        assert_eq!(px, [100, 50, 25, 127]);
        fade(&mut px, 0.0);
        assert_eq!(px, [0, 0, 0, 0]);
    }

    #[test]
    fn a_picture_scales_to_the_size_asked() {
        // 2 x 2 to 4 x 4: each pixel becomes a 2 x 2 block.
        let px: Vec<u8> = (0u8..4).flat_map(|i| [i, i, i, 255]).collect();
        let out = scaled(&px, (2, 2), (4, 4));
        assert_eq!(out.len(), 4 * 4 * 4);
        assert_eq!(out[0], 0);
        assert_eq!(out[(3 * 4 + 3) * 4], 3);
    }
}
