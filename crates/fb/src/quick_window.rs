//! The quick message bar's own window (docs/quick-message.md 2.2 and 2.6). Max, 2026-12-09: "ctrl space has a startup
//! time, fix that so its more responsive. it also doesnt show up super cleanly id like it to animate the opposite way
//! of how it closes so expanding out".
//!
//! - The bar used to be drawn in the main window, under which the page's view (a child window) must first be hidden
//!   behind a still of the page: 100 to 230 ms from the key to the first frame. Now it is a window of its own over the
//!   live page, made ahead (a second after the start), owned by the main window (no taskbar button, minimised with
//!   it, always just above it) and borderless.
//! - What is seen is its Slint snapshot with its alpha (`take_snapshot` renders into a premultiplied buffer), handed
//!   to Windows on a layered window of our own (`UpdateLayeredWindow`, `fb_win::layered::put_pixels`) that sits just
//!   above the Slint window (it owns it) and lets the pointer through: the pill's round ends and its glow sit on the
//!   page itself. Windows refuses `UpdateLayeredWindow` on winit's window (error 87, 2026-12-09), and the software
//!   renderer presents through GDI with no alpha, so the Slint window itself is layered at alpha 1: not seen, it
//!   holds the keys, the caret, the IME and the clicks (a click on its glow, outside the pill, closes the bar).
//! - Its motions are stepped here (each step a new snapshot), so a frame reaches the screen exactly when it is made:
//!   it opens by a dot that expands to the pill ([`open_look`], 200 ms, ease-out), a cancel plays that backward
//!   (160 ms), a send pinches to a dot (360 ms, "Queued" under it for 1 s). Without Windows' animation effects
//!   (`Motion.reduce`) it shows and goes at once.
//! - The field takes the keys: the window is activated (its owner, the main window, stays the app in front for the
//!   quick key, `fb_win::front_key::install_companion`). The keys come back to the page when it closes. A click
//!   outside it (the page, the window's chrome) closes it; the keys leaving it with no click (a page's script taking
//!   them) are taken back, three times in a row at most. Another app in front leaves it open; when the main window
//!   comes back, the field takes the keys again.
//! - Dim and Both dim the page with a black layered window of their own (`fb_win::dim_window`) that fades in with the
//!   bar and takes the clicks on the dimmed page (they close the bar). Blur and Both still need the page's still
//!   (the shell hides the view behind it, `Shell::set_quick_still`); the bar shows at once over the live page and the
//!   blurred still comes under it when it is ready.
//! - Under `--e2e` the window is parked with the main window, unfocusable unless `--e2e-focus`: the frames are still
//!   made and handed to Windows (that is what is timed), nothing reaches the person's screen.

use std::time::{Duration, Instant};

use slint::ComponentHandle;
use windows_sys::Win32::Foundation::{HWND, POINT};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GW_HWNDPREV, GW_OWNER, GWL_EXSTYLE, GetForegroundWindow, GetWindow, GetWindowLongPtrW,
    HWND_TOP, IsWindowVisible, LWA_ALPHA, SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_NOZORDER, SetLayeredWindowAttributes, SetWindowLongPtrW,
    SetWindowPos, ShowWindow, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
};

use crate::term_glue::hwnd_of_window;
use crate::{Ctl, QuickWindow, shell, with_ctl};

/// How long the open takes (a dot expanding to the pill), a cancel (the same backward) and a send's pinch (its
/// 360 ms motion; with "Queued" under the dot, the label's 1 s beat).
pub const OPEN_FOR: Duration = Duration::from_millis(200);
pub const CANCEL_FOR: Duration = Duration::from_millis(160);
pub const PINCH_FOR: Duration = Duration::from_millis(360);
pub const SAID_FOR: Duration = Duration::from_millis(1000);
/// How often a motion is stepped.
const STEP: Duration = Duration::from_millis(16);
/// How long after the start the window is made, out of sight.
const MAKE_AFTER: Duration = Duration::from_millis(600);
/// How long after the field lost the keys the window looks where they went, and how many take-backs in a row that
/// do not give the field the keys close the bar.
const BLUR_SETTLE: Duration = Duration::from_millis(80);
const TAKE_BACKS: u32 = 3;
/// The page area's narrowest the bar shows over (logical px).
const MIN_PAGE_W: f32 = 120.0;

/// The picture window's class (NUL-terminated UTF-16).
const PIXELS_CLASS: &[u16] = &[
    b'F' as u16,
    b'b' as u16,
    b'Q' as u16,
    b'u' as u16,
    b'i' as u16,
    b'c' as u16,
    b'k' as u16,
    0,
];

/// The next window made is the bar's (read by the window attributes hook, once).
static QUICK_NEXT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether the window being made is the bar's: it is born hidden from the taskbar, inactive, off every screen.
pub(crate) fn take_quick_next() -> bool {
    let mine = QUICK_NEXT.swap(false, std::sync::atomic::Ordering::Relaxed);
    if mine {
        QUICK_BORN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }
    mine
}

/// How many windows the attributes hook made as the bar's (e2e: its window is born hidden from the taskbar,
/// inactive, off every screen).
static QUICK_BORN: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// How far the open has come, as `QuickBar` draws it: the pill's share of its full width (0: still a dot), the dot's
/// size (a share of the pill's height) and its light, the pill's opacity and its content's.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    pub wide: f32,
    pub dot: f32,
    pub lit: f32,
    pub alpha: f32,
    pub content: f32,
}

fn ease_out(x: f32) -> f32 {
    1.0 - (1.0 - x.clamp(0.0, 1.0)).powi(3)
}

fn share(t: f32, from: f32, span: f32) -> f32 {
    ((t - from) / span).clamp(0.0, 1.0)
}

/// The bar `t` (0 to 1) into its open, the reverse of the pinch: a small lit dot grows to the pill's height in the
/// first 30 % (ease-out), the pill comes in behind it and widens from the dot to its full width from 25 % on
/// (ease-out cubic) as the dot goes out, and the field, its caret and the send button fade in over the last 30 %.
/// The first frame is already seen (the dot at 45 % of its size, lit at 60 %). A cancel steps the same look back
/// (`closing`): there the dot fades out with the last 30 % too, so the last frame shows nothing.
pub fn open_look(t: f32, closing: bool) -> Look {
    let t = t.clamp(0.0, 1.0);
    let dot_in = ease_out(t / 0.3);
    let lit_from = if closing {
        share(t, 0.0, 0.3)
    } else {
        0.6 + 0.4 * dot_in
    };
    Look {
        wide: ease_out(share(t, 0.25, 0.75)),
        dot: 0.45 + 0.55 * dot_in,
        lit: lit_from * (1.0 - share(t, 0.3, 0.25)),
        alpha: share(t, 0.12, 0.2),
        content: share(t, 0.7, 0.3),
    }
}

/// The dim's alpha with the bar `t` into its open (it comes in over the first 60 %), at most `full`.
pub fn dim_at(t: f32, full: u8) -> u8 {
    (f32::from(full) * share(t, 0.0, 0.6)).round() as u8
}

/// How far a motion is `elapsed` into it (0 to 1).
fn progress(elapsed: Duration, span: Duration) -> f32 {
    (elapsed.as_secs_f32() / span.as_secs_f32().max(0.001)).clamp(0.0, 1.0)
}

/// The window's box on the screen (device px: x, y, w, h) for a picture `w` by `h` at the page area `page` (its
/// screen box): centred on the page area, its foot on the page area's foot.
pub fn place(page: (i32, i32, i32, i32), w: i32, h: i32) -> (i32, i32, i32, i32) {
    (page.0 + (page.2 - w) / 2, page.1 + page.3 - h, w, h)
}

/// The window's logical size for a page area `page_w` wide: the pill's full width (at most `max_w`, 24 px in from
/// each side of the page area) plus the glow's room on each side, by `tallest`.
pub fn window_size(page_w: f32, max_w: f32, side: f32, tallest: f32) -> (f32, f32) {
    let pill = (page_w - 48.0).clamp(52.0, max_w);
    ((pill + 2.0 * side).round(), tallest.round())
}

/// Straight RGBA (a snapshot) to the premultiplied BGRA a layered window takes.
pub fn premultiplied_bgra(rgba: &[u8]) -> Vec<u8> {
    let mut out = vec![0u8; rgba.len()];
    for (s, d) in rgba
        .as_chunks::<4>()
        .0
        .iter()
        .zip(out.as_chunks_mut::<4>().0.iter_mut())
    {
        let a = u32::from(s[3]);
        let m = |c: u8| ((u32::from(c) * a + 127) / 255) as u8;
        d[0] = m(s[2]);
        d[1] = m(s[1]);
        d[2] = m(s[0]);
        d[3] = s[3];
    }
    out
}

/// The bar's motion: none, opening since, cancelled from `from` (how far it had opened) since, pinching since.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Motion {
    Still,
    Opening(Instant),
    Cancel { since: Instant, from: f32 },
    Pinch { since: Instant, label: bool },
}

/// The bar window's part of the controller.
pub struct QuickWin {
    window: Option<QuickWindow>,
    /// Its HWND, once winit made it and it was styled, and the window its pictures go to.
    hwnd: Option<isize>,
    pixels: Option<isize>,
    born: Instant,
    made_early: bool,
    /// It is on the screen (from its open to its motion's end).
    pub shown: bool,
    pub motion: Motion,
    motion_timer: slint::Timer,
    /// How far the open is (0 to 1), as last drawn.
    pub t: f32,
    /// The pinch and the label's beat, as last drawn.
    pinch: f32,
    said: f32,
    /// Where its picture was put last (device px: x, y, w, h).
    pub at: Option<(i32, i32, i32, i32)>,
    /// Its logical size as last set.
    size: (f32, f32),
    /// Frames put on the screen in all and since the last open, the last one's cost (ms), and why the last one failed.
    pub presents: u64,
    presents_open: u64,
    present_ms: f64,
    present_error: Option<String>,
    /// A frame is asked for by the window itself (its caret, its text): put on the screen at the next turn.
    redraw_due: bool,
    /// The dim (Dim and Both), its alpha, and whether this open dims.
    dim: Option<isize>,
    dim_alpha: u8,
    dims: bool,
    /// The field lost the keys: a mouse button was down then (a click outside), and the look a moment later.
    clicked: bool,
    blur_timer: slint::Timer,
    pub take_backs: u32,
    pub blurs: u64,
    /// The last time it lost the keys, another app came to the front (the bar stayed open).
    away: bool,
    /// How the bar last left (`cancel` or `pinch`), and how often it was opened again on its way out (e2e).
    last_out: &'static str,
    reopens: u64,
    /// The last picture put on the screen (a hash, e2e).
    last_hash: u64,
    /// After the last raise over the still's cover or the click guard: whether the picture, the bar's window and the
    /// dim are above them, in that order (e2e).
    raised_over: Option<bool>,
    /// The bar opened before its window was styled: it shows once it is.
    open_waits: bool,
}

impl QuickWin {
    pub fn new() -> Self {
        Self {
            window: None,
            hwnd: None,
            pixels: None,
            born: Instant::now(),
            made_early: false,
            shown: false,
            motion: Motion::Still,
            motion_timer: slint::Timer::default(),
            t: 0.0,
            pinch: 0.0,
            said: 0.0,
            at: None,
            size: (0.0, 0.0),
            presents: 0,
            presents_open: 0,
            present_ms: 0.0,
            present_error: None,
            redraw_due: false,
            dim: None,
            dim_alpha: 0,
            dims: false,
            clicked: false,
            blur_timer: slint::Timer::default(),
            take_backs: 0,
            blurs: 0,
            away: false,
            last_out: "",
            reopens: 0,
            last_hash: 0,
            raised_over: None,
            open_waits: false,
        }
    }

    /// The bar's field has the keys (as Slint sees it).
    pub fn focused(&self) -> bool {
        self.window.as_ref().is_some_and(QuickWindow::get_focused)
    }

    /// The bar's text.
    pub fn text(&self) -> String {
        self.window
            .as_ref()
            .map(|w| w.get_text().to_string())
            .unwrap_or_default()
    }

    /// The bar's Slint window, for the e2e's keys while it is open.
    pub fn slint_window(&self) -> Option<&slint::Window> {
        self.window.as_ref().map(ComponentHandle::window)
    }

    /// The bar's window is the active one of this app (it has the keys while the app is in front; on the e2e's hidden
    /// desktop no window of ours is ever the one in front, so the thread's active window is what tells).
    fn in_front(&self) -> bool {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow;
        // SAFETY: both only read which window is active or in front.
        let (active, front) =
            unsafe { (GetActiveWindow() as isize, GetForegroundWindow() as isize) };
        self.hwnd.is_some_and(|h| h == active || h == front)
    }
}

/// Makes `h`, one of this thread's windows, the active one and gives it the keys. Only between our own windows, so
/// no `SetForegroundWindow`: with the app in front the active window comes to the front with it, and on the e2e's
/// hidden desktop (never in front) a refused `SetForegroundWindow` flashes the caption, which moves the keys about.
fn take_keys(h: isize) {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{SetActiveWindow, SetFocus};
    // SAFETY: plain window-manager calls on our own window, from its thread.
    unsafe {
        SetActiveWindow(h as HWND);
        SetFocus(h as HWND);
    }
}

/// A hash of a picture's bytes (the e2e compares what is on the screen with what Slint draws now).
fn picture_hash(px: &[u8]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    px.hash(&mut h);
    h.finish()
}

/// A mouse button is down now (the left, the right or the middle one).
fn button_down() -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, VK_LBUTTON, VK_MBUTTON, VK_RBUTTON,
    };
    // SAFETY: GetAsyncKeyState only reads a key's state.
    [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON]
        .into_iter()
        .any(|k| unsafe { GetAsyncKeyState(i32::from(k)) } < 0)
}

/// The theme comes from the main window (a window has its own globals).
fn copy_theme(app: &crate::AppWindow, w: &QuickWindow) {
    let a = app.global::<crate::Theme>();
    let t = w.global::<crate::Theme>();
    t.set_ground(a.get_ground());
    t.set_text(a.get_text());
    t.set_text_soft(a.get_text_soft());
    t.set_icon(a.get_icon());
    t.set_dim(a.get_dim());
    t.set_dim2(a.get_dim2());
    t.set_hover(a.get_hover());
    t.set_hover_hi(a.get_hover_hi());
    t.set_divider(a.get_divider());
    t.set_accent(a.get_accent());
    t.set_accent_hi(a.get_accent_hi());
    t.set_title(a.get_title());
    t.set_ground_solid(a.get_ground_solid());
    t.set_side(a.get_side());
    t.set_side_flat(a.get_side_flat());
    t.set_field(a.get_field());
    w.global::<crate::Motion>()
        .set_reduce(app.global::<crate::Motion>().get_reduce());
}

impl Ctl {
    /// The main tick: the window made ahead, out of sight, and styled once winit made its HWND.
    pub(crate) fn quick_win_tick(&mut self) {
        if !self.qwin.made_early
            && self.hwnd != 0
            && self.qwin.born.elapsed() >= MAKE_AFTER
            && self.app.upgrade().is_some()
        {
            self.qwin.made_early = true;
            self.make_quick_window();
        }
        self.style_quick_window();
    }

    /// Makes the bar's window (owned by the main window from birth, born off every screen) and shows it there, so
    /// winit makes its HWND; it is styled and hidden on the tick. False when Slint could not make it.
    fn make_quick_window(&mut self) -> bool {
        if self.qwin.window.is_some() {
            return true;
        }
        crate::set_window_owner(self.hwnd);
        QUICK_NEXT.store(true, std::sync::atomic::Ordering::Relaxed);
        let made = QuickWindow::new();
        QUICK_NEXT.store(false, std::sync::atomic::Ordering::Relaxed);
        let w = match made {
            Ok(w) => w,
            Err(e) => {
                log::warn!("the quick bar's window: {e}");
                return false;
            }
        };
        wire(&w);
        if let Some(app) = self.app.upgrade() {
            copy_theme(&app, &w);
        }
        if let Err(e) = w.show() {
            log::warn!("the quick bar's window could not be made ahead: {e}");
        }
        self.qwin.window = Some(w);
        self.style_quick_window();
        true
    }

    /// Once winit made its HWND: layered for its whole life at alpha 1 (it holds the keys, the caret and the clicks,
    /// and is not seen), off the taskbar, hidden, listened on for the quick key; with the window its pictures go to
    /// (`pixels`, a layered window of our own owned by it, so always just above it: Windows refuses
    /// `UpdateLayeredWindow` on winit's window, error 87). Its first frame is made once out of sight (its fonts and
    /// pictures are ready at the first open). Under a plain e2e it is unfocusable.
    fn style_quick_window(&mut self) {
        if self.qwin.hwnd.is_some() {
            return;
        }
        let Some(h) = self
            .qwin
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
        if !fb_win::front_key::install_companion(h) {
            log::warn!("the quick message key: the bar window's listener could not be set");
        }
        let (x, y) = fb_win::window_park::parked_origin();
        self.qwin.pixels =
            fb_win::layered::create_overlay(PIXELS_CLASS, h, (x, y, 1, 1)).map(|p| p as isize);
        if self.qwin.pixels.is_none() {
            log::warn!("the quick bar's picture window could not be made");
        }
        self.qwin.hwnd = Some(h);
        self.size_quick_window();
        // A first frame out of sight, fully open: its text, ring and glow are drawn once before the first open.
        if !self.qwin.open_waits {
            self.set_look(1.0);
        }
        self.present_quick();
        self.qwin.presents_open = 0;
        if std::mem::take(&mut self.qwin.open_waits) && self.shell.quick() == shell::Omni::Open {
            self.reveal_quick_window();
            self.quick_window_keys();
        }
        self.write_state();
    }
    /// The window's size for the page area now (logical px; set only on a change). False when the page area is too
    /// small for the bar.
    fn size_quick_window(&mut self) -> bool {
        let (Some(app), Some(w)) = (self.app.upgrade(), self.qwin.window.as_ref()) else {
            return false;
        };
        let scale = app.window().scale_factor().max(0.1);
        let p = crate::page_rect(&app);
        let page_w = p.w as f32 / scale;
        if page_w < MIN_PAGE_W {
            return false;
        }
        let size = window_size(page_w, w.get_max_w(), w.get_side(), w.get_tallest());
        if size != self.qwin.size {
            self.qwin.size = size;
            w.window()
                .set_size(slint::WindowSize::Logical(slint::LogicalSize::new(
                    size.0, size.1,
                )));
        }
        true
    }

    /// Sets the open's look `t` (0 to 1) into the window (a cancel steps it back).
    fn set_look(&mut self, t: f32) {
        self.qwin.t = t;
        let closing = matches!(self.qwin.motion, Motion::Cancel { .. });
        let l = open_look(t, closing);
        if let Some(w) = self.qwin.window.as_ref() {
            w.set_o_wide(l.wide);
            w.set_o_dot(l.dot);
            w.set_o_lit(l.lit);
            w.set_o_alpha(l.alpha);
            w.set_o_content(l.content);
        }
    }

    /// Puts the window's picture on the screen now: its snapshot, with its alpha, at its place over the page area's
    /// foot. False when there is no window yet or Windows refused it.
    fn present_quick(&mut self) -> bool {
        self.qwin.redraw_due = false;
        let (Some(app), Some(w), Some(h)) = (
            self.app.upgrade(),
            self.qwin.window.as_ref(),
            self.qwin.hwnd,
        ) else {
            return false;
        };
        let t0 = Instant::now();
        let shot = match w.window().take_snapshot() {
            Ok(s) => s,
            Err(e) => {
                self.qwin.present_error = Some(format!("no snapshot: {e}"));
                return false;
            }
        };
        let (pw, ph) = (shot.width() as i32, shot.height() as i32);
        let px = premultiplied_bgra(shot.as_bytes());
        let hash = picture_hash(&px);
        let p = crate::page_rect(&app);
        let mut origin = POINT { x: 0, y: 0 };
        // SAFETY: a plain query on our own window.
        unsafe {
            windows_sys::Win32::Graphics::Gdi::ClientToScreen(self.hwnd as HWND, &raw mut origin)
        };
        let at = place((origin.x + p.x, origin.y + p.y, p.w, p.h), pw, ph);
        let Some(pixels) = self.qwin.pixels else {
            self.qwin.present_error = Some("no picture window".into());
            return false;
        };
        let done = fb_win::layered::put_pixels(pixels, POINT { x: at.0, y: at.1 }, pw, ph, &px);
        if done.is_ok() && self.qwin.at != Some(at) {
            // The window that holds the keys sits under its picture (the caret and the IME's window follow it).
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
        }
        self.qwin.present_ms = t0.elapsed().as_secs_f64() * 1000.0;
        match done {
            Ok(()) => {
                self.qwin.at = Some(at);
                self.qwin.presents += 1;
                self.qwin.last_hash = hash;
                self.qwin.presents_open += 1;
                self.qwin.present_error = None;
                true
            }
            Err(why) => {
                // SAFETY: GetLastError only reads this thread's last error.
                let code = unsafe { windows_sys::Win32::Foundation::GetLastError() };
                self.qwin.present_error = Some(format!("{why} (error {code})"));
                false
            }
        }
    }
    /// The window asked to be drawn (its caret blinks, its text changed): its picture is put on the screen at the
    /// next turn of the loop, once (a motion's step draws it anyway).
    pub(crate) fn quick_redraw_asked(&mut self) {
        if !self.qwin.shown || self.qwin.redraw_due || self.qwin.motion != Motion::Still {
            return;
        }
        self.qwin.redraw_due = true;
        slint::Timer::single_shot(Duration::ZERO, || {
            with_ctl(|c| {
                if c.qwin.redraw_due && c.qwin.shown {
                    c.present_quick();
                }
            })
        });
    }

    /// The bar's first frame goes to the screen: put on its window, the window shown without activation (the keys
    /// are given after), with the dim.
    fn reveal_quick_window(&mut self) {
        let Some(h) = self.qwin.hwnd else {
            return;
        };
        if self.present_quick() {
            self.quick.stamps.mark("drawn", Instant::now());
        }
        self.show_dim(true);
        // SAFETY: our own windows; shown without activation (the picture window is owned by the bar's, so above it).
        unsafe {
            ShowWindow(h as HWND, SW_SHOWNOACTIVATE);
            if let Some(p) = self.qwin.pixels {
                ShowWindow(p as HWND, SW_SHOWNOACTIVATE);
            }
        }
        self.qwin.shown = true;
        self.quick.stamps.mark("shown", Instant::now());
    }

    /// The bar opens (`fresh`: it was closed or going; its field empty) or its field takes the keys back (`fresh`
    /// false: the take-back). Its first frame goes to the screen here, in the key's own turn.
    pub(crate) fn open_quick_window(&mut self, fresh: bool) {
        if fresh {
            // From the key: a window still to be made counts.
            self.quick.stamps.start(Instant::now());
        }
        let Some(app) = self.app.upgrade() else {
            return;
        };
        if self.qwin.window.is_none() {
            // A key before the window was made ahead: made now (its HWND comes a moment later, so this first open is
            // drawn once it is styled).
            self.make_quick_window();
        }
        self.style_quick_window();
        if fresh {
            self.qwin.take_backs = 0;
            self.qwin.presents_open = 0;
            self.qwin.dims = self.backdrop.prefs.quick.dims();
            if let Some(w) = self.qwin.window.as_ref() {
                copy_theme(&app, w);
                w.set_sent(false);
                w.set_label("".into());
                w.set_pinch(0.0);
                w.set_said(0.0);
                w.set_open(true);
                w.invoke_show_bar();
            }
            self.size_quick_window();
            let moves = !app.global::<crate::Motion>().get_reduce();
            // A bar still going comes back from how far it is.
            let from = match self.qwin.motion {
                Motion::Cancel { .. } if self.qwin.shown => {
                    self.qwin.reopens += 1;
                    self.qwin.t
                }
                _ => 0.0,
            };
            if moves {
                let now = Instant::now();
                let back = OPEN_FOR.mul_f32(from);
                self.qwin.motion = Motion::Opening(now.checked_sub(back).unwrap_or(now));
                self.set_look(from);
            } else {
                self.qwin.motion = Motion::Still;
                self.set_look(1.0);
            }
            // Before its HWND is styled (a key in the first second), it shows once it is.
            self.qwin.open_waits = self.qwin.hwnd.is_none();
            self.reveal_quick_window();
            if moves {
                self.start_quick_motion();
            } else {
                self.quick.stamps.end("open", Instant::now());
            }
        } else if let Some(w) = self.qwin.window.as_ref() {
            w.invoke_refocus();
        }
        self.quick_window_keys();
    }

    /// The bar's window takes the keys for real (not under a plain e2e: Slint's focus is in its field already). When
    /// Windows already counted it as having the keys (it had them as it hid), no focus message comes: Slint is told.
    fn quick_window_keys(&mut self) {
        if !self.real_focus {
            return;
        }
        let Some(h) = self.qwin.hwnd else {
            return;
        };
        take_keys(h);
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetFocus;
        // SAFETY: GetFocus only reads which of this thread's windows has the keys.
        let has_keys = unsafe { GetFocus() } as isize == h;
        let Some(w) = self.qwin.window.as_ref() else {
            return;
        };
        if has_keys && !w.get_focused() {
            w.window()
                .dispatch_event(slint::platform::WindowEvent::WindowActiveChanged(true));
            w.invoke_refocus();
        }
        if w.get_focused() {
            self.quick.stamps.mark("focused", Instant::now());
        }
    }

    /// Shows or hides the dim for this open (Dim and Both), at its alpha; made at its first use.
    fn show_dim(&mut self, on: bool) {
        let on = on && self.qwin.dims;
        if !on {
            if let Some(d) = self.qwin.dim {
                fb_win::dim_window::show(d, None);
            }
            self.qwin.dim_alpha = 0;
            return;
        }
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let p = crate::page_rect(&app);
        let mut origin = POINT { x: 0, y: 0 };
        // SAFETY: a plain query on our own window.
        unsafe {
            windows_sys::Win32::Graphics::Gdi::ClientToScreen(self.hwnd as HWND, &raw mut origin)
        };
        let rect = (origin.x + p.x, origin.y + p.y, p.w, p.h);
        if self.qwin.dim.is_none() {
            self.qwin.dim = fb_win::dim_window::create(self.hwnd, rect, dim_clicked);
            if self.qwin.dim.is_none() {
                log::warn!("the quick bar's dim could not be made");
            }
        }
        let (Some(d), Some(h)) = (self.qwin.dim, self.qwin.hwnd) else {
            return;
        };
        self.set_dim_alpha(dim_at(self.qwin.t, fb_win::dim_window::DIM_ALPHA));
        fb_win::dim_window::show(d, Some((rect, h)));
    }

    fn set_dim_alpha(&mut self, a: u8) {
        if let Some(d) = self.qwin.dim
            && a != self.qwin.dim_alpha
        {
            fb_win::dim_window::set_alpha(d, a);
        }
        self.qwin.dim_alpha = a;
    }

    /// Steps the bar's motion every 16 ms until it ends.
    fn start_quick_motion(&mut self) {
        self.qwin
            .motion_timer
            .start(slint::TimerMode::Repeated, STEP, || {
                with_ctl(Ctl::quick_motion_step)
            });
    }

    /// One step of the motion: its look, the dim's alpha and a new frame on the screen; at its end the bar is open, or
    /// its window hides and the page is live again.
    fn quick_motion_step(&mut self) {
        let now = Instant::now();
        match self.qwin.motion {
            Motion::Still => self.qwin.motion_timer.stop(),
            Motion::Opening(since) => {
                let t = progress(now.saturating_duration_since(since), OPEN_FOR);
                self.set_look(t);
                if self.qwin.dims {
                    self.set_dim_alpha(dim_at(t, fb_win::dim_window::DIM_ALPHA));
                }
                self.present_quick();
                if t >= 1.0 {
                    self.qwin.motion = Motion::Still;
                    self.qwin.motion_timer.stop();
                    self.quick.stamps.mark("open", now);
                    self.stamp_bar();
                    self.write_state();
                }
            }
            Motion::Cancel { since, from } => {
                let p = progress(
                    now.saturating_duration_since(since),
                    CANCEL_FOR.mul_f32(from.max(0.05)),
                );
                let t = from * (1.0 - p);
                self.set_look(t);
                if self.qwin.dims {
                    self.set_dim_alpha(dim_at(t, fb_win::dim_window::DIM_ALPHA));
                }
                self.present_quick();
                if p >= 1.0 {
                    self.quick_window_gone();
                }
            }
            Motion::Pinch { since, label } => {
                let e = now.saturating_duration_since(since);
                self.qwin.pinch = progress(e, PINCH_FOR);
                self.qwin.said = if label { progress(e, SAID_FOR) } else { 0.0 };
                if let Some(w) = self.qwin.window.as_ref() {
                    w.set_pinch(self.qwin.pinch);
                    w.set_said(self.qwin.said);
                }
                if self.qwin.dims {
                    let content_out = (self.qwin.pinch / 0.3).min(1.0);
                    self.set_dim_alpha(
                        (f32::from(fb_win::dim_window::DIM_ALPHA) * (1.0 - content_out)).round()
                            as u8,
                    );
                }
                self.present_quick();
                let end = if label { SAID_FOR } else { PINCH_FOR };
                if e >= end {
                    self.quick_window_gone();
                }
            }
        }
    }

    /// The bar leaves by its motion: a pinch to a dot after a send (`pinch`; "Queued" under the dot when `queued`),
    /// else the open played backward. With no motion (Windows' animation effects off) it is gone at once.
    pub(crate) fn quick_window_out(&mut self, pinch: bool, queued: bool) {
        if let Some(w) = self.qwin.window.as_ref() {
            w.set_open(false);
            w.set_label(if queued { "Queued" } else { "" }.into());
            w.set_sent(pinch);
            w.set_pinch(0.0);
            w.set_said(0.0);
        }
        let moves = self
            .app
            .upgrade()
            .is_some_and(|app| !app.global::<crate::Motion>().get_reduce());
        if !moves || !self.qwin.shown {
            self.quick_window_gone();
            return;
        }
        self.qwin.last_out = if pinch { "pinch" } else { "cancel" };
        let now = Instant::now();
        self.qwin.motion = if pinch {
            Motion::Pinch {
                since: now,
                label: queued,
            }
        } else {
            Motion::Cancel {
                since: now,
                from: self.qwin.t,
            }
        };
        self.start_quick_motion();
        self.quick_motion_step();
    }

    /// The motion out is over (or there is none): the window and the dim hide, and the shell's bar is closed.
    fn quick_window_gone(&mut self) {
        self.qwin.motion = Motion::Still;
        self.qwin.motion_timer.stop();
        self.hide_quick_window();
        self.quick_faded();
    }

    /// Hides the window and the dim at once.
    fn hide_quick_window(&mut self) {
        self.qwin.blur_timer.stop();
        if let Some(h) = self.qwin.hwnd
            && self.qwin.shown
        {
            // SAFETY: our own windows.
            unsafe {
                if let Some(p) = self.qwin.pixels {
                    ShowWindow(p as HWND, SW_HIDE);
                }
                ShowWindow(h as HWND, SW_HIDE);
            }
        }
        self.qwin.shown = false;
        self.show_dim(false);
        if let Some(w) = self.qwin.window.as_ref() {
            w.set_open(false);
        }
    }

    /// At each sync: the shell closed the bar another way (another chord, another tab in front) while it showed and
    /// was not on its way out: it goes at once, and the keys go back to the main window. A cover of the page's still
    /// (Blur, Both) came over it: the bar and its dim go back on top.
    pub(crate) fn sync_quick_window(&mut self) {
        if self.shell.quick() == shell::Omni::Closed
            && self.qwin.shown
            && !matches!(
                self.qwin.motion,
                Motion::Cancel { .. } | Motion::Pinch { .. }
            )
        {
            let had_keys = self.real_focus && self.qwin.in_front();
            self.qwin.motion = Motion::Still;
            self.qwin.motion_timer.stop();
            self.hide_quick_window();
            if had_keys {
                take_keys(self.hwnd);
            }
        }
    }

    /// The still's cover or the click guard went over the page area (Blur, Both): the dim, the bar's window and its
    /// picture go above it, in that order, each raised to the top of this app's windows without activation.
    pub(crate) fn raise_quick_window(&mut self) {
        let Some(h) = self.qwin.hwnd.filter(|_| self.qwin.shown) else {
            return;
        };
        let dim = self.qwin.dim.filter(|_| self.qwin.dims);
        for w in [dim, Some(h), self.qwin.pixels].into_iter().flatten() {
            // SAFETY: our own window, raised without activation.
            unsafe {
                SetWindowPos(
                    w as HWND,
                    HWND_TOP,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
                );
            }
        }
        let z = self.quick_z_order();
        let at = |k: &str| z[k].as_u64();
        let above = |a: Option<u64>, b: Option<u64>| {
            b.is_none() || matches!((a, b), (Some(a), Some(b)) if a < b)
        };
        let under = [at("cover"), at("guard")];
        self.qwin.raised_over = Some(
            above(at("picture"), at("bar"))
                && under
                    .iter()
                    .all(|&u| above(at("bar"), u) && (dim.is_none() || above(at("dim"), u)))
                && (dim.is_none() || above(at("bar"), at("dim"))),
        );
    }
    /// The main window moved or changed its size: the open bar follows the page area.
    pub(crate) fn place_quick_window(&mut self) {
        if !self.qwin.shown {
            return;
        }
        self.size_quick_window();
        self.present_quick();
        self.show_dim(true);
    }

    /// The bar is closing: whether its window has the keys now (they go back to the page at once, not after the
    /// motion, so typing goes there).
    pub(crate) fn quick_had_keys(&self) -> bool {
        self.real_focus && self.qwin.in_front()
    }

    /// The bar's window gave the keys back: the main window is the active one again.
    pub(crate) fn quick_keys_back(&mut self) {
        take_keys(self.hwnd);
    }

    /// The bar's window took or lost the keys (winit's focus). Lost while the bar is open: a mouse button down then
    /// (`clicked`) is a click outside it; what happened is read a moment later ([`Ctl::quick_blur_settled`]).
    pub(crate) fn quick_window_focus(&mut self, has: bool, clicked: bool) {
        if has {
            self.quick.stamps.mark("focused", Instant::now());
            return;
        }
        if self.shell.quick() != shell::Omni::Open || !self.real_focus {
            return;
        }
        self.qwin.blurs += 1;
        self.qwin.clicked = clicked;
        self.qwin
            .blur_timer
            .start(slint::TimerMode::SingleShot, BLUR_SETTLE, || {
                with_ctl(Ctl::quick_blur_settled)
            });
    }

    /// Where the bar's keys went. Its window has them again: nothing to do. The main window has them by a click (on
    /// the page, its chrome): the bar closes. Another app is in front: the bar stays (its field takes the keys again
    /// when the main window comes back). Else nobody chose to take them (a page's script focusing its own field, the
    /// engine's window): the bar's window takes them back; [`TAKE_BACKS`] in a row close it.
    pub(crate) fn quick_blur_settled(&mut self) {
        if self.shell.quick() != shell::Omni::Open {
            return;
        }
        if self.qwin.in_front() {
            self.qwin.take_backs = 0;
            return;
        }
        // SAFETY: GetForegroundWindow takes nothing and only reads which window is in front.
        let front = unsafe { GetForegroundWindow() } as isize;
        if front != self.hwnd {
            self.qwin.away = true;
            return;
        }
        let keys_at = fb_win::page_key::focused_class();
        if self.qwin.clicked || self.qwin.take_backs >= TAKE_BACKS {
            log::info!(
                "the quick bar closes: its window lost the keys (a click: {}, the keys at {keys_at:?})",
                self.qwin.clicked
            );
            self.quick_close_outside();
            return;
        }
        self.qwin.take_backs += 1;
        log::info!(
            "the quick bar's window lost the keys to nobody (the keys at {keys_at:?}): taken back"
        );
        self.open_quick_window(false);
    }

    /// The main window became the active one again while the bar is open and its window is not in front (the person
    /// came back from another app): a click (on the page, the chrome) closes the bar; else its field takes the keys.
    pub(crate) fn quick_main_active(&mut self) {
        if !std::mem::take(&mut self.qwin.away)
            || self.shell.quick() != shell::Omni::Open
            || !self.real_focus
            || self.qwin.in_front()
        {
            return;
        }
        if button_down() {
            self.quick_close_outside();
        } else {
            self.open_quick_window(false);
        }
    }

    /// The window the e2e's keys go to while the bar is open (its own window has them then).
    pub(crate) fn quick_keys_window(&self) -> Option<&slint::Window> {
        if self.shell.quick() == shell::Omni::Open && self.qwin.shown {
            self.qwin.slint_window()
        } else {
            None
        }
    }

    /// What shows under the dot as it goes ("Queued", or nothing).
    pub(crate) fn quick_label(&self) -> String {
        self.qwin
            .window
            .as_ref()
            .map(|w| w.get_label().to_string())
            .unwrap_or_default()
    }

    /// The pill's box in its window (logical px: x, y, w, h).
    pub(crate) fn quick_box(&self) -> serde_json::Value {
        match self.qwin.window.as_ref() {
            Some(w) => {
                serde_json::json!([w.get_box_x(), w.get_box_y(), w.get_box_w(), w.get_box_h()])
            }
            None => serde_json::Value::Null,
        }
    }

    /// The order of the windows over the page (e2e): the bar's picture, its window, the dim, the still's cover and the
    /// click guard, each its place among the screen's windows (0: the top; null: none or hidden).
    fn quick_z_order(&self) -> serde_json::Value {
        let place = |h: Option<isize>| -> Option<u32> {
            let h = h?;
            // SAFETY: plain queries on window handles; the walk ends at the top (a null window) or the cap.
            unsafe {
                if IsWindowVisible(h as HWND) == 0 {
                    return None;
                }
                let mut w = GetWindow(h as HWND, GW_HWNDPREV);
                let mut n = 0u32;
                while !w.is_null() && n < 4096 {
                    n += 1;
                    w = GetWindow(w, GW_HWNDPREV);
                }
                Some(n)
            }
        };
        serde_json::json!({
            "picture": place(self.qwin.pixels),
            "bar": place(self.qwin.hwnd),
            "dim": place(self.qwin.dim),
            "cover": place(self.cover.as_ref().map(crate::still_cover::Cover::hwnd)),
            "guard": place(self.click_guard.as_ref().map(crate::click_guard::ClickGuard::hwnd)),
        })
    }

    /// The e2e state's part of the bar's window.
    pub(crate) fn quick_window_json(&self) -> serde_json::Value {
        let window = self.qwin.hwnd.map(|h| {
            let r = fb_win::window_park::report(h);
            // SAFETY: plain queries on our own window.
            let (visible, owned) = unsafe {
                (
                    IsWindowVisible(h as HWND) != 0,
                    GetWindow(h as HWND, GW_OWNER) as isize == self.hwnd,
                )
            };
            serde_json::json!({
                "visible": visible,
                "owned": owned,
                "layered": r.ex_style & WS_EX_LAYERED != 0,
                "ex_style": format!("{:#x}", r.ex_style),
                "no_activate": r.ex_style & WS_EX_NOACTIVATE != 0,
                "foreground": r.foreground,
                "rect": [r.rect.0, r.rect.1, r.rect.2, r.rect.3],
                "problems": r.problems(),
            })
        });
        serde_json::json!({
            "made": self.qwin.window.is_some(),
            "styled": self.qwin.hwnd.is_some(),
            "shown": self.qwin.shown,
            "motion": match self.qwin.motion {
                Motion::Still => "still",
                Motion::Opening(_) => "open",
                Motion::Cancel { .. } => "cancel",
                Motion::Pinch { .. } => "pinch",
            },
            "t": self.qwin.t,
            "at": self.qwin.at.map(|r| [r.0, r.1, r.2, r.3]),
            "size": [self.qwin.size.0, self.qwin.size.1],
            "presents": self.qwin.presents,
            "raised_over": self.qwin.raised_over,
            "born_hooked": QUICK_BORN.load(std::sync::atomic::Ordering::Relaxed),
            "z": self.quick_z_order(),
            "last_out": self.qwin.last_out,
            "reopens": self.qwin.reopens,
            "presents_open": self.qwin.presents_open,
            "present_ms": (self.qwin.present_ms * 100.0).round() / 100.0,
            "present_error": self.qwin.present_error,
            "dims": self.qwin.dims,
            "dim_alpha": self.qwin.dim_alpha,
            "dim_visible": self.qwin.dim.is_some_and(|d| unsafe {
                // SAFETY: a plain query on our own window.
                IsWindowVisible(d as HWND) != 0
            }),
            "window": window,
        })
    }

    /// The bar's window as Slint draws it, written as a PNG (e2e), with what its alpha says: the window's corner is
    /// see-through and the pill's middle is not.
    pub(crate) fn quick_snapshot(&self, path: &std::path::Path) -> serde_json::Value {
        let Some(w) = self.qwin.window.as_ref() else {
            return serde_json::json!({ "error": "no quick bar window" });
        };
        let mut v = crate::window_snapshot(w.window(), path);
        if let Ok(shot) = w.window().take_snapshot() {
            let scale = w.window().scale_factor();
            let alpha_at = |x: f32, y: f32| -> Option<u8> {
                let (x, y) = ((x * scale) as u32, (y * scale) as u32);
                (x < shot.width() && y < shot.height()).then(|| {
                    let i = ((y * shot.width() + x) * 4 + 3) as usize;
                    shot.as_bytes()[i]
                })
            };
            let mid = (
                w.get_box_x() + w.get_box_w() / 2.0,
                w.get_box_y() + w.get_box_h() / 2.0,
            );
            v["corner_alpha"] = serde_json::json!(alpha_at(1.0, 1.0));
            v["pill_alpha"] = serde_json::json!(alpha_at(mid.0, mid.1));
            // What Slint draws now is what was last put on the screen (its text, its caret).
            v["on_screen"] = serde_json::json!(
                picture_hash(&premultiplied_bgra(shot.as_bytes())) == self.qwin.last_hash
            );
        }
        v
    }
}

/// A click on the dim (from its window procedure): the bar closes, on the UI thread a moment later.
fn dim_clicked() {
    let _ = slint::invoke_from_event_loop(|| with_ctl(Ctl::quick_close_outside));
}

/// The bar window's callbacks and its frames and focus from winit.
fn wire(w: &QuickWindow) {
    w.on_submit(|text| {
        let text = text.to_string();
        with_ctl(move |c| c.quick_submit(&text))
    });
    w.on_escape(|| with_ctl(Ctl::quick_close));
    w.on_dismissed(|| with_ctl(Ctl::quick_close_outside));
    w.on_key(|text, ctrl, shift, alt, repeat| crate::window_chord(&text, ctrl, shift, alt, repeat));
    use slint::winit_030::WinitWindowAccessor;
    use slint::winit_030::winit::event::WindowEvent;
    w.window().on_winit_window_event(|_, ev| {
        match ev {
            WindowEvent::RedrawRequested => with_ctl(Ctl::quick_redraw_asked),
            WindowEvent::Focused(has) => {
                let has = *has;
                // Read now: a quick click is over by the time the controller looks.
                let clicked = !has && button_down();
                with_ctl(move |c| c.quick_window_focus(has, clicked));
            }
            _ => {}
        }
        slint::winit_030::EventResult::Propagate
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_open_expands_a_dot_into_the_pill() {
        let first = open_look(0.0, false);
        // The first frame is already seen: a small lit dot, no pill yet.
        assert!(first.lit >= 0.6 && first.dot < 0.5 && first.alpha == 0.0);
        assert_eq!((first.wide, first.content), (0.0, 0.0));
        // The dot grows first, then the pill widens from it as the dot goes out; the text comes last.
        let early = open_look(0.3, false);
        assert!((early.dot - 1.0).abs() < 1e-4 && early.alpha > 0.9 && early.wide < 0.2);
        let mid = open_look(0.6, false);
        assert!(mid.lit == 0.0 && mid.wide > 0.6 && mid.content == 0.0);
        let end = open_look(1.0, false);
        assert_eq!(
            end,
            Look {
                wide: 1.0,
                dot: 1.0,
                lit: 0.0,
                alpha: 1.0,
                content: 1.0
            }
        );
        // Each part only grows as the open goes on (ease-out: most of the widening early).
        let mut last = open_look(0.0, false);
        for i in 1..=50 {
            let l = open_look(i as f32 / 50.0, false);
            assert!(l.wide >= last.wide && l.dot >= last.dot && l.alpha >= last.alpha);
            assert!(l.content >= last.content);
            last = l;
        }
        assert!(open_look(0.25 + 0.75 / 2.0, false).wide > 0.8);
    }

    #[test]
    fn a_cancel_plays_the_open_backward_to_nothing() {
        // Backward, the last frame shows nothing (no dot left over).
        let gone = open_look(0.0, true);
        assert_eq!((gone.lit, gone.alpha, gone.content), (0.0, 0.0, 0.0));
        // Most of the way back it looks as the open did.
        assert_eq!(open_look(0.8, true), open_look(0.8, false));
        assert!(open_look(0.15, true).lit < open_look(0.15, false).lit);
    }

    #[test]
    fn the_dim_comes_in_with_the_bar() {
        assert_eq!(dim_at(0.0, 82), 0);
        assert_eq!(dim_at(0.3, 82), 41);
        assert_eq!(dim_at(0.6, 82), 82);
        assert_eq!(dim_at(1.0, 82), 82);
    }

    #[test]
    fn the_window_sits_on_the_page_area_s_foot_in_its_middle() {
        assert_eq!(place((100, 50, 1000, 800), 400, 162), (400, 688, 400, 162));
        // The pill's full width is at most 560, 24 px in from each side, plus the glow's room on each side.
        assert_eq!(window_size(1200.0, 560.0, 24.0, 162.0), (608.0, 162.0));
        assert_eq!(window_size(400.0, 560.0, 24.0, 162.0), (400.0, 162.0));
        assert_eq!(window_size(60.0, 560.0, 24.0, 162.0), (100.0, 162.0));
    }

    #[test]
    fn a_snapshot_becomes_premultiplied_bgra() {
        let rgba = [255, 128, 0, 255, 200, 100, 50, 128, 9, 9, 9, 0];
        assert_eq!(
            premultiplied_bgra(&rgba),
            vec![0, 128, 255, 255, 25, 50, 100, 128, 0, 0, 0, 0]
        );
    }

    #[test]
    fn a_motion_s_progress_is_clamped() {
        assert_eq!(progress(Duration::ZERO, OPEN_FOR), 0.0);
        assert_eq!(progress(Duration::from_millis(100), OPEN_FOR), 0.5);
        assert_eq!(progress(Duration::from_secs(1), OPEN_FOR), 1.0);
    }
}
