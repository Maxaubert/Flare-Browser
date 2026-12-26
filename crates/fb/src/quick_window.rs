//! The quick message bar's own window (docs/quick-message.md 2.2 and 2.6). Max, 2026-12-09: "ctrl space has a startup
//! time, fix that so its more responsive. it also doesnt show up super cleanly id like it to animate the opposite way
//! of how it closes so expanding out".
//!
//! - The bar used to be drawn in the main window, under which the page's view (a child window) must first be hidden
//!   behind a still of the page: 100 to 230 ms from the key to the first frame. Now it is a window of its own over the
//!   live page, made ahead (a second after the start), owned by the main window (no taskbar button, minimised with
//!   it, always just above it) and borderless.
//! - What is seen is its Slint snapshot with its alpha (`take_snapshot` gives straight RGBA, premultiplied here) with
//!   the glow drawn under it (`quick_glow.rs`), handed
//!   to Windows on a layered window of our own (`UpdateLayeredWindow`, `fb_win::layered::put_pixels`) that sits just
//!   above the Slint window (it owns it) and lets the pointer through: the pill's round ends and its glow sit on the
//!   page itself. Windows refuses `UpdateLayeredWindow` on winit's window (error 87, 2026-12-09), and the software
//!   renderer presents through GDI with no alpha, so the Slint window itself is layered at alpha 1: not seen, it
//!   holds the keys, the caret, the IME and the clicks on the pill. Its shape (`SetWindowRgn`) is the pill's full box,
//!   so the page above and around the pill (the room for more lines, the glow) keeps its clicks, wheel and hover; a
//!   click there closes the bar by the click-outside path. Once the bar starts to go, its shape is empty: nothing of
//!   it takes the pointer.
//! - Its hidden window follows the main window (moved with it while hidden), so it has the page area's monitor's
//!   scale before an open; an open whose window has another scale than the main window's waits for its
//!   `ScaleFactorChanged` (at most [`SCALE_WAIT`]). Minimised with the main window, both its windows hide.
//! - Its motions are stepped here (each step a new snapshot), so a frame reaches the screen exactly when it is made:
//!   it opens as "Slit" ([`open_look`], 260 ms: a thin rainbow line draws out to the pill's width, then opens up to
//!   its height), a cancel plays that backward (180 ms), a send pinches to a dot (360 ms, "Queued" under it for 1 s).
//!   Without Windows' animation effects (`Motion.reduce`) it shows and goes at once.
//! - The field takes the keys: the window is activated (its owner, the main window, stays the app in front for the
//!   quick key, `fb_win::front_key::install_companion`). The keys come back to the page when it closes. A click
//!   outside it (the page, the window's chrome) closes it; the keys leaving it with no click (a page's script taking
//!   them) are taken back, three times in a row at most (counted from 0 again once the field kept them for
//!   [`TAKE_BACK_QUIET`]). Another app in front leaves it open; when the main window
//!   comes back, the field takes the keys again.
//! - Dim and Both dim the page with a black layered window of their own (`fb_win::dim_window`) that fades in with the
//!   bar and takes the clicks on the dimmed page (they close the bar). Blur and Both still need the page's still
//!   (the shell hides the view behind it, `Shell::set_quick_still`); the bar shows at once over the live page and the
//!   blurred still comes under it when it is ready.
//! - Under `--e2e` the window is parked with the main window, unfocusable unless `--e2e-focus`: the frames are still
//!   made and handed to Windows (that is what is timed), nothing reaches the person's screen.

use std::time::{Duration, Instant};

use fb_win::window_state::Area;
use slint::ComponentHandle;
use windows_sys::Win32::Foundation::{HWND, POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    ClientToScreen, CreateRectRgn, CreateRoundRectRgn, DeleteObject, GetWindowRgn, GetWindowRgnBox,
    PtInRegion, SetWindowRgn,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GW_HWNDPREV, GW_OWNER, GWL_EXSTYLE, GetForegroundWindow, GetWindow, GetWindowLongPtrW,
    HWND_TOP, IsIconic, IsWindowVisible, LWA_ALPHA, SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_NOZORDER, SetLayeredWindowAttributes,
    SetWindowLongPtrW, SetWindowPos, ShowWindow, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WindowFromPoint,
};

use crate::term_glue::hwnd_of_window;
use crate::{Ctl, QuickWindow, shell, shell::WinId, with_win};

/// How long the open takes ("Slit", Max's pick of 2026-12-12: "4. Slit260 ms open, 180 ms close"), a cancel (the
/// same backward) and a send's pinch (its 360 ms motion; with "Queued" under the dot, the label's 1 s beat).
pub const OPEN_FOR: Duration = Duration::from_millis(260);
pub const CANCEL_FOR: Duration = Duration::from_millis(180);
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
/// How long the field must keep the keys after a take-back for the take-backs to count from 0 again (a page's script
/// that takes the keys now and then over a long message does not close the bar).
pub const TAKE_BACK_QUIET: Duration = Duration::from_secs(3);
/// How long an open waits for its window to take the main window's scale (it was hidden on another monitor) before
/// it shows anyway.
pub const SCALE_WAIT: Duration = Duration::from_millis(150);
/// How far the pill's foot sits above the page area's foot (logical px, `QuickLook.foot`).
pub const FOOT: f32 = 26.0;
/// The page area's narrowest the bar shows over (logical px).
const MIN_PAGE_W: f32 = 120.0;
/// A round box of the window's shape, device px: x, y, width, height and the corners' diameter.
type RoundBox = (i32, i32, i32, i32, i32);

/// The picture window's class (NUL-terminated UTF-16).
pub(crate) const PIXELS_CLASS: &[u16] = &[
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

/// How far the open has come, as `QuickBar` draws it ("Slit", Max's pick of 2026-12-12): the pill's share of its way
/// from a short line (a fifth of its height) to its full width, its share of the way from 3 px to its full height,
/// the fill's opacity, the rainbow ring's, the content's and the glow's.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    pub wide: f32,
    pub tall: f32,
    pub fill: f32,
    pub ring: f32,
    pub content: f32,
    pub glow: f32,
}

fn ease_out(x: f32) -> f32 {
    1.0 - (1.0 - x.clamp(0.0, 1.0)).powi(3)
}

fn ease_in_out(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    if x < 0.5 {
        4.0 * x * x * x
    } else {
        1.0 - (-2.0 * x + 2.0).powi(3) / 2.0
    }
}

fn share(t: f32, from: f32, span: f32) -> f32 {
    ((t - from) / span).clamp(0.0, 1.0)
}

/// The bar `t` (0 to 1) into its open, "Slit" (docs/mockups/2026-12-12-quick-open-motion.html, variant 4): it opens
/// like an eye. A thin rainbow line, the bar's own edge, comes in over the first 12 % and draws out from a fifth of
/// the pill's height to its full width over the first half (ease-out cubic); from 38 % it opens up from 3 px to its
/// full height (ease-in-out cubic) about its middle line. The grey fill comes in from 35 % (over 30 %), the glow from
/// 50 %, and the field, its caret and the send button over the last 30 %. There is no dot. A cancel plays the same
/// look backward, so a reopen during a cancel goes on from where it is.
pub fn open_look(t: f32) -> Look {
    let t = t.clamp(0.0, 1.0);
    Look {
        wide: ease_out(share(t, 0.0, 0.5)),
        tall: ease_in_out(share(t, 0.38, 0.62)),
        fill: share(t, 0.35, 0.3),
        ring: share(t, 0.0, 0.12),
        content: share(t, 0.7, 0.3),
        glow: share(t, 0.5, 0.5),
    }
}

/// The take-backs that count before this one: from 0 again once the last one was [`TAKE_BACK_QUIET`] ago or more.
pub fn take_backs_before(count: u32, since_last: Option<Duration>) -> u32 {
    match since_last {
        Some(d) if d >= TAKE_BACK_QUIET => 0,
        _ => count,
    }
}

/// The window's shape (device px in its own box: x, y, w, h, and the round ends' size) for the pill's full box
/// `full` (logical px: x, y, w, h) with round ends `round` tall, at `scale`.
pub fn shape_of(full: (f32, f32, f32, f32), round: f32, scale: f32) -> (i32, i32, i32, i32, i32) {
    let px = |v: f32| (v * scale).round() as i32;
    (px(full.0), px(full.1), px(full.2), px(full.3), px(round))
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

/// The height (device px) from the foot of the page area `page` (its screen box) up to the top of the work area above
/// it in `areas`: the room a picker's menu has. None when no work area is there (a window parked off every screen).
pub fn room_above(page: (i32, i32, i32, i32), areas: &[Area]) -> Option<i32> {
    let (mid, foot) = (page.0 + page.2 / 2, page.1 + page.3);
    areas
        .iter()
        .filter(|a| mid >= a.x && mid < a.x + a.width && foot > a.y)
        .map(|a| foot - a.y)
        .min()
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

/// The most alpha on a picture's bottom row and its left and right columns (straight RGBA, `w` wide): 0 when the glow
/// fades out inside the window, more when the window's edge cuts it.
pub fn edge_alpha(rgba: &[u8], w: usize) -> u8 {
    let px = rgba.as_chunks::<4>().0;
    if w == 0 || px.len() < w {
        return 0;
    }
    let bottom = px[px.len() - w..].iter().map(|p| p[3]);
    let sides = px.chunks(w).flat_map(|r| [r[0][3], r[r.len() - 1][3]]);
    bottom.chain(sides).max().unwrap_or(0)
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
    pub(crate) window: Option<QuickWindow>,
    /// Its HWND, once winit made it and it was styled, and the window its pictures go to.
    pub(crate) hwnd: Option<isize>,
    pixels: Option<isize>,
    born: Instant,
    made_early: bool,
    /// It is on the screen (from its open to its motion's end).
    pub shown: bool,
    pub motion: Motion,
    motion_timer: slint::Timer,
    /// The open's last motion step, and the longest wait between two of its steps (ms), for the e2e: a read's answer
    /// handled on this thread must not hold up a frame of the motion.
    step_at: Option<Instant>,
    step_gap_ms: f64,
    /// How far the open is (0 to 1), as last drawn.
    pub t: f32,
    /// The pinch and the label's beat, as last drawn.
    pinch: f32,
    said: f32,
    /// Where its picture was put last (device px: x, y, w, h).
    pub at: Option<(i32, i32, i32, i32)>,
    /// Its logical size as last set.
    pub(crate) size: (f32, f32),
    /// Frames put on the screen in all and since the last open, the last one's cost (ms), and why the last one failed.
    pub presents: u64,
    /// How often it was sized and drawn again for a menu, a line or the chip (e2e).
    reshapes: u64,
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
    /// The bar opened before its window was styled, or while its window had another scale than the main window's:
    /// it shows once it is ready (`scale_wait`: since when it waits for the scale).
    open_waits: bool,
    scale_wait: Option<Instant>,
    /// The window's shape as last set (device px in its box: its round boxes, none when it takes no pointer).
    shape: Option<Vec<RoundBox>>,
    /// The page area on the screen at the last frame (device px): a change places the bar again.
    page_seen: Option<(i32, i32, i32, i32)>,
    /// The main window is minimised: the bar's windows are hidden until it comes back (the bar stays open).
    pub(crate) tucked: bool,
    /// When the field last took the keys back.
    last_take: Option<Instant>,
    /// The ring's corners while the pill is less tall than one line (`quick_ring.rs`).
    corners: crate::quick_ring::Corners,
    /// The page's colour under the bar (`quick_tone.rs`) and the glow's table of colours (`quick_glow.rs`).
    pub(crate) tone: crate::quick_tone::Tone,
    glow_table: crate::quick_glow::Table,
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
            step_at: None,
            step_gap_ms: 0.0,
            t: 0.0,
            pinch: 0.0,
            said: 0.0,
            at: None,
            size: (0.0, 0.0),
            presents: 0,
            reshapes: 0,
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
            scale_wait: None,
            shape: None,
            page_seen: None,
            tucked: false,
            last_take: None,
            corners: crate::quick_ring::Corners::default(),
            tone: crate::quick_tone::Tone::new(),
            glow_table: crate::quick_glow::Table::default(),
        }
    }

    /// The bytes that go to the screen for Slint's snapshot `rgba` (straight RGBA, `w` by `h`): premultiplied BGRA
    /// with the glow drawn under the picture (`quick_glow.rs`), for the page's colour now and the screen's blend.
    pub fn screen_bytes(&mut self, rgba: &[u8], w: usize, h: usize) -> Vec<u8> {
        let mut px = premultiplied_bgra(rgba);
        let now = Instant::now();
        let (to, eased) = (self.tone.target(), self.tone.now(now));
        if let Some(g) = self.glow(to, eased, self.dims, self.tone.strength(now)) {
            crate::quick_glow::paint_under(&mut px, w, h, &g, &mut self.glow_table);
        }
        px
    }

    /// The glow for this frame: solved over the page colour `to`, as strong as for `eased` (part way through the
    /// ease), with the dim over the page or not. None with no window.
    fn glow(
        &self,
        to: [f32; 3],
        eased: [f32; 3],
        dims: bool,
        strength: f32,
    ) -> Option<crate::quick_glow::Glow> {
        let win = self.window.as_ref()?;
        let s = win.window().scale_factor();
        let blend = self.tone.blend();
        let under = |c| {
            if dims {
                crate::quick_glow::dimmed(c, fb_win::dim_window::DIM_ALPHA, blend)
            } else {
                c
            }
        };
        Some(crate::quick_glow::Glow {
            pill: [
                win.get_box_x() * s,
                win.get_box_y() * s,
                win.get_box_w() * s,
                win.get_box_h() * s,
            ],
            ring_w: win.get_full_w() * s,
            scale: s,
            opacity: win.get_glow_o() * strength,
            page: under(to),
            edge_page: under(eased),
            blend,
        })
    }

    /// Makes the glow's colour table for the page colour `c` ahead of an open (a read ahead came), so the open's
    /// first frame does not spend its 2.5 ms on it.
    pub fn prepare_glow(&mut self, c: [f32; 3], dims: bool) {
        if let Some(g) = self.glow(c, c, dims, 1.0) {
            self.glow_table.make(&g);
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

    /// The bar's window component (the pickers set their part of it).
    pub fn component(&self) -> Option<&QuickWindow> {
        self.window.as_ref()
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
pub(crate) fn take_keys(h: isize) {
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

/// The e2e's click outside the bar holds a button for a moment (a posted click sets no button state, and real input
/// would go to the person's own desktop).
static E2E_HELD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// A mouse button is down now (the left, the right or the middle one).
fn button_down() -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, VK_LBUTTON, VK_MBUTTON, VK_RBUTTON,
    };
    if E2E_HELD.load(std::sync::atomic::Ordering::Relaxed) {
        return true;
    }
    // SAFETY: GetAsyncKeyState only reads a key's state.
    [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON]
        .into_iter()
        .any(|k| unsafe { GetAsyncKeyState(i32::from(k)) } < 0)
}

impl Ctl {
    /// The main tick: the window made ahead, out of sight, and styled once winit made its HWND.
    pub(crate) fn quick_win_tick(&mut self) {
        if !self.win.qwin.made_early
            && self.win.hwnd != 0
            && self.win.qwin.born.elapsed() >= MAKE_AFTER
            && self.win.app.upgrade().is_some()
        {
            self.win.qwin.made_early = true;
            self.make_quick_window();
        }
        self.style_quick_window();
        self.quick_follow_iconic();
        self.open_waiting();
        self.quick_tone_tick();
        self.attach_tick();
        // The page area changed with no move or resize of the main window (the sidebar's slide, the terminal panel or
        // the find bar, a page gone fullscreen): the open bar follows it. A motion's steps place it anyway.
        if self.win.qwin.shown
            && !self.win.qwin.tucked
            && self.win.qwin.motion == Motion::Still
            && let Some(app) = self.win.app.upgrade()
            && self
                .win
                .qwin
                .page_seen
                .is_some_and(|p| p != self.page_on_screen(&app))
        {
            self.place_quick_window();
        }
    }

    /// The page area's box on the screen (device px: x, y, w, h).
    pub(crate) fn page_on_screen(&self, app: &crate::AppWindow) -> (i32, i32, i32, i32) {
        let p = crate::page_rect(app);
        let mut origin = POINT { x: 0, y: 0 };
        // SAFETY: a plain query on our own window.
        unsafe { ClientToScreen(self.win.hwnd as HWND, &raw mut origin) };
        (origin.x + p.x, origin.y + p.y, p.w, p.h)
    }

    /// The bar's window has the main window's scale (it is on the page area's monitor), or there is no window.
    fn quick_scales_match(&self) -> bool {
        match (self.win.app.upgrade(), self.win.qwin.window.as_ref()) {
            (Some(app), Some(w)) => {
                (app.window().scale_factor() - w.window().scale_factor()).abs() < 0.01
            }
            _ => true,
        }
    }

    /// An open waits (its window was not styled yet, or not on the page area's monitor's scale): it shows once its
    /// window is ready, or after [`SCALE_WAIT`] with the scale it has.
    fn open_waiting(&mut self) {
        if !self.win.qwin.open_waits || self.win.qwin.hwnd.is_none() {
            return;
        }
        if self.shell.quick() != shell::Omni::Open {
            self.win.qwin.open_waits = false;
            return;
        }
        if !self.quick_scales_match() {
            let waited = self
                .win
                .qwin
                .scale_wait
                .get_or_insert_with(Instant::now)
                .elapsed();
            if waited < SCALE_WAIT {
                return;
            }
            log::warn!("the quick bar shows with another scale than the main window's");
        }
        self.win.qwin.open_waits = false;
        self.win.qwin.scale_wait = None;
        self.size_quick_window();
        self.begin_open(0.0);
        self.quick_window_keys();
        self.write_state();
    }

    /// The bar's window took a new scale (it moved to another monitor while hidden, or the monitor's scale changed):
    /// its shape is set again, a waiting open shows, an open bar is placed again.
    pub(crate) fn quick_scale_changed(&mut self) {
        self.win.qwin.shape = None;
        if self.win.qwin.open_waits {
            self.open_waiting();
        } else if self.win.qwin.shown {
            self.place_quick_window();
        }
    }

    /// The main window was minimised: the open bar's windows hide (its picture is owned by the bar's window, which
    /// Windows does not hide with the main window's own). Back: they show again where the page area is.
    fn quick_follow_iconic(&mut self) {
        if self.win.hwnd == 0 {
            return;
        }
        // SAFETY: a plain query on our own window.
        let iconic = unsafe { IsIconic(self.win.hwnd as HWND) } != 0;
        if iconic && self.win.qwin.shown && !self.win.qwin.tucked {
            self.win.qwin.tucked = true;
            // SAFETY: our own windows.
            unsafe {
                if let Some(p) = self.win.qwin.pixels {
                    ShowWindow(p as HWND, SW_HIDE);
                }
                if let Some(h) = self.win.qwin.hwnd {
                    ShowWindow(h as HWND, SW_HIDE);
                }
            }
            if let Some(d) = self.win.qwin.dim {
                fb_win::dim_window::show(d, None);
            }
            self.win.qwin.dim_alpha = 0;
        } else if !iconic && self.win.qwin.tucked {
            self.win.qwin.tucked = false;
            if !self.win.qwin.shown {
                return;
            }
            // SAFETY: our own windows, shown without activation.
            unsafe {
                if let Some(h) = self.win.qwin.hwnd {
                    ShowWindow(h as HWND, SW_SHOWNOACTIVATE);
                }
                if let Some(p) = self.win.qwin.pixels {
                    ShowWindow(p as HWND, SW_SHOWNOACTIVATE);
                }
            }
            self.place_quick_window();
            self.raise_quick_window();
        }
    }

    /// The hidden window follows the page area (moved there, its size for it), so it has that monitor's scale before
    /// the next open.
    fn home_quick_window(&mut self) {
        let Some(h) = self.win.qwin.hwnd else {
            return;
        };
        if !self.size_quick_window() {
            return;
        }
        let Some(app) = self.win.app.upgrade() else {
            return;
        };
        let scale = app.window().scale_factor();
        let (w, hh) = (
            (self.win.qwin.size.0 * scale).round() as i32,
            (self.win.qwin.size.1 * scale).round() as i32,
        );
        let at = place(self.page_on_screen(&app), w, hh);
        if self.win.qwin.at == Some(at) {
            return;
        }
        // SAFETY: our own hidden window, moved without activation or a change of order.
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
        self.win.qwin.at = Some(at);
    }

    /// The window's shape: the pill's full box, with the open picker menu and the restart line under the pill (`on`),
    /// or nothing (it takes no pointer while it goes). While it opens, the pill's box as drawn in this step (from a
    /// 3 px line), so a click beside the line reaches the page. Set only on a change; the system owns the region once
    /// set.
    fn shape_quick_window(&mut self, on: bool) {
        let (Some(h), Some(w)) = (self.win.qwin.hwnd, self.win.qwin.window.as_ref()) else {
            return;
        };
        let scale = w.window().scale_factor();
        let want: Vec<RoundBox> = if on {
            let pill = if matches!(self.win.qwin.motion, Motion::Opening(_)) {
                (
                    (w.get_box_x(), w.get_box_y(), w.get_box_w(), w.get_box_h()),
                    w.get_round().min(w.get_box_h()),
                )
            } else {
                (
                    (
                        w.get_full_x(),
                        w.get_full_y(),
                        w.get_full_w(),
                        w.get_full_h(),
                    ),
                    w.get_round(),
                )
            };
            let mut parts = vec![shape_of(pill.0, pill.1, scale)];
            for (b, round) in [
                (
                    (
                        w.get_menu_x(),
                        w.get_menu_y(),
                        w.get_menu_w(),
                        w.get_menu_h(),
                    ),
                    20.0,
                ),
                (
                    (
                        w.get_note_x(),
                        w.get_note_y(),
                        w.get_note_w(),
                        w.get_note_h(),
                    ),
                    22.0,
                ),
                (
                    (w.get_att_x(), w.get_att_y(), w.get_att_w(), w.get_att_h()),
                    26.0,
                ),
            ] {
                if b.2 > 0.0 && b.3 > 0.0 {
                    parts.push(shape_of(b, round, scale));
                }
            }
            parts
        } else {
            Vec::new()
        };
        if self.win.qwin.shape.as_ref() == Some(&want) {
            return;
        }
        // SAFETY: new regions combined into one handed to our own window; on success the system owns it, the parts
        // are deleted here, and a failed one is deleted too.
        unsafe {
            use windows_sys::Win32::Graphics::Gdi::{CombineRgn, RGN_OR};
            let rgn = CreateRectRgn(0, 0, 0, 0);
            if rgn.is_null() {
                return;
            }
            for &(x, y, sw, sh, d) in &want {
                let part = CreateRoundRectRgn(x, y, x + sw + 1, y + sh + 1, d, d);
                if !part.is_null() {
                    CombineRgn(rgn, rgn, part, RGN_OR);
                    DeleteObject(part);
                }
            }
            // No redraw: the window is not seen (alpha 1), its picture is the other window's.
            if SetWindowRgn(h as HWND, rgn, 0) != 0 {
                self.win.qwin.shape = Some(want);
            } else {
                DeleteObject(rgn);
            }
        }
    }

    /// The picker's menu opened or closed, or the restart line came or went: the window takes the height they need
    /// (it grows upward: its foot stays on the page area's foot) and its shape takes them in; the picture follows.
    pub(crate) fn quick_window_reshape(&mut self) {
        let win = self.win_id;
        if !self.win.qwin.shown {
            return;
        }
        self.win.qwin.reshapes += 1;
        self.size_quick_window();
        self.present_quick();
        // The size is taken by the window at the loop's next turn: placed and drawn again then.
        slint::Timer::single_shot(Duration::from_millis(16), move || {
            with_win(win, |c| {
                if c.win.qwin.shown && c.win.qwin.motion == Motion::Still {
                    c.present_quick();
                }
            })
        });
    }

    /// Makes the bar's window (owned by the main window from birth, born off every screen) and shows it there, so
    /// winit makes its HWND; it is styled and hidden on the tick. False when Slint could not make it.
    fn make_quick_window(&mut self) -> bool {
        if self.win.qwin.window.is_some() {
            return true;
        }
        crate::set_window_owner(self.win.hwnd);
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
        wire(&w, self.win_id);
        if let Some(app) = self.win.app.upgrade() {
            crate::look::join(&w, &app);
        }
        if let Err(e) = w.show() {
            log::warn!("the quick bar's window could not be made ahead: {e}");
        }
        self.win.qwin.window = Some(w);
        self.sync_picker();
        self.style_quick_window();
        true
    }

    /// Once winit made its HWND: layered for its whole life at alpha 1 (it holds the keys, the caret and the clicks,
    /// and is not seen), off the taskbar, hidden, listened on for the quick key; with the window its pictures go to
    /// (`pixels`, a layered window of our own owned by it, so always just above it: Windows refuses
    /// `UpdateLayeredWindow` on winit's window, error 87). Its first frame is made once out of sight (its fonts and
    /// pictures are ready at the first open). Under a plain e2e it is unfocusable.
    fn style_quick_window(&mut self) {
        if self.win.qwin.hwnd.is_some() {
            return;
        }
        let Some(h) = self
            .win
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
        if !fb_win::front_key::install_companion(self.win.hwnd, h) {
            log::warn!("the quick message key: the bar window's listener could not be set");
        }
        if !listen_focus(h, self.win_id) {
            log::warn!("the quick bar's window: its focus listener could not be set");
        }
        let (x, y) = fb_win::window_park::parked_origin();
        self.win.qwin.pixels =
            fb_win::layered::create_overlay(PIXELS_CLASS, h, (x, y, 1, 1)).map(|p| p as isize);
        if self.win.qwin.pixels.is_none() {
            log::warn!("the quick bar's picture window could not be made");
        }
        self.win.qwin.hwnd = Some(h);
        // How its screen blends, for the glow, before its first frame (read again after each open, on a worker).
        self.quick_blend_now();
        self.size_quick_window();
        // A first frame out of sight, fully open: its text, ring and glow are drawn once before the first open (and
        // its window goes to the page area's foot, so it takes that monitor's scale).
        self.set_look(1.0);
        self.present_quick();
        self.win.qwin.presents_open = 0;
        // An open that came first shows now, with its whole motion (or once the scale is the main window's).
        self.open_waiting();
        self.write_state();
    }
    /// The window's size for the page area now (logical px; set only on a change). False when the page area is too
    /// small for the bar.
    fn size_quick_window(&mut self) -> bool {
        let (Some(app), Some(w)) = (self.win.app.upgrade(), self.win.qwin.window.as_ref()) else {
            return false;
        };
        let scale = app.window().scale_factor().max(0.1);
        // The page area this size is for. Only here: a present (a redraw) can see a new page area before the bar
        // was sized for it, and marking it seen there left the old width, since the tick then saw no change.
        let seen = self.page_on_screen(&app);
        let p = crate::page_rect(&app);
        let page_w = p.w as f32 / scale;
        if page_w < MIN_PAGE_W {
            self.win.qwin.page_seen = Some(seen);
            return false;
        }
        // An open menu is no taller than the screen above the page's foot (set before its height is read).
        let areas = fb_win::monitors::work_areas();
        let room = room_above(self.page_on_screen(&app), &areas);
        w.set_menu_room(room.map_or(10_000.0, |r| r as f32 / scale));
        // Taller while a picker's menu is open or the restart line shows (it grows upward).
        let size = window_size(
            page_w,
            w.get_max_w(),
            w.get_side(),
            w.get_tallest() + w.get_extra_h(),
        );
        self.win.qwin.page_seen = Some(seen);
        if size != self.win.qwin.size {
            self.win.qwin.size = size;
            w.window()
                .set_size(slint::WindowSize::Logical(slint::LogicalSize::new(
                    size.0, size.1,
                )));
        }
        true
    }

    /// Sets the open's look `t` (0 to 1) into the window (a cancel steps it back).
    fn set_look(&mut self, t: f32) {
        self.win.qwin.t = t;
        let l = open_look(t);
        let Some(w) = self.win.qwin.window.as_ref() else {
            return;
        };
        w.set_o_wide(l.wide);
        w.set_o_tall(l.tall);
        w.set_o_fill(l.fill);
        w.set_o_ring(l.ring);
        w.set_o_content(l.content);
        w.set_o_glow(l.glow);
        // Less tall than one line: the ring's corners at this radius, with their 1.5 px stroke (`quick_ring.rs`).
        let r = (w.get_box_h() / 2.0).min(crate::quick_ring::FULL);
        let (corners, made) = self.win.qwin.corners.at(r, w.window().scale_factor());
        if let (Some([tl, tr, br, bl]), true) = (corners, made) {
            w.set_ring_tl(tl);
            w.set_ring_tr(tr);
            w.set_ring_br(br);
            w.set_ring_bl(bl);
        }
    }

    /// Puts the window's picture on the screen now: its snapshot, with its alpha, at its place over the page area's
    /// foot. False when there is no window yet or Windows refused it.
    pub(crate) fn present_quick(&mut self) -> bool {
        self.win.qwin.redraw_due = false;
        let (Some(app), Some(w), Some(h)) = (
            self.win.app.upgrade(),
            self.win.qwin.window.as_ref(),
            self.win.qwin.hwnd,
        ) else {
            return false;
        };
        let t0 = Instant::now();
        let shot = match w.window().take_snapshot() {
            Ok(s) => s,
            Err(e) => {
                self.win.qwin.present_error = Some(format!("no snapshot: {e}"));
                return false;
            }
        };
        let (pw, ph) = (shot.width() as i32, shot.height() as i32);
        let px = self
            .win
            .qwin
            .screen_bytes(shot.as_bytes(), pw as usize, ph as usize);
        let hash = picture_hash(&px);
        let page = self.page_on_screen(&app);
        let at = place(page, pw, ph);
        // Only the pill takes the pointer, and nothing once the bar goes.
        let goes = matches!(
            self.win.qwin.motion,
            Motion::Cancel { .. } | Motion::Pinch { .. }
        );
        self.shape_quick_window(!goes);
        let Some(pixels) = self.win.qwin.pixels else {
            self.win.qwin.present_error = Some("no picture window".into());
            return false;
        };
        let done = fb_win::layered::put_pixels(pixels, POINT { x: at.0, y: at.1 }, pw, ph, &px);
        if done.is_ok() && self.win.qwin.at != Some(at) {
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
        self.win.qwin.present_ms = t0.elapsed().as_secs_f64() * 1000.0;
        match done {
            Ok(()) => {
                self.win.qwin.at = Some(at);
                self.win.qwin.presents += 1;
                self.win.qwin.last_hash = hash;
                self.win.qwin.presents_open += 1;
                self.win.qwin.present_error = None;
                true
            }
            Err(why) => {
                // SAFETY: GetLastError only reads this thread's last error.
                let code = unsafe { windows_sys::Win32::Foundation::GetLastError() };
                self.win.qwin.present_error = Some(format!("{why} (error {code})"));
                false
            }
        }
    }
    /// The window asked to be drawn (its caret blinks, its text changed): its picture is put on the screen at the
    /// next turn of the loop, once (a motion's step draws it anyway).
    pub(crate) fn quick_redraw_asked(&mut self) {
        let win = self.win_id;
        if !self.win.qwin.shown || self.win.qwin.redraw_due || self.win.qwin.motion != Motion::Still
        {
            return;
        }
        self.win.qwin.redraw_due = true;
        slint::Timer::single_shot(Duration::ZERO, move || {
            with_win(win, |c| {
                if c.win.qwin.redraw_due && c.win.qwin.shown {
                    c.present_quick();
                }
            })
        });
    }

    /// The bar's first frame goes to the screen: put on its window, the window shown without activation (the keys
    /// are given after), with the dim.
    fn reveal_quick_window(&mut self) {
        let Some(h) = self.win.qwin.hwnd else {
            return;
        };
        if self.present_quick() {
            self.win.quick.stamps.mark("drawn", Instant::now());
        }
        self.show_dim(true);
        // SAFETY: our own windows; shown without activation (the picture window is owned by the bar's, so above it).
        unsafe {
            ShowWindow(h as HWND, SW_SHOWNOACTIVATE);
            if let Some(p) = self.win.qwin.pixels {
                ShowWindow(p as HWND, SW_SHOWNOACTIVATE);
            }
        }
        self.win.qwin.shown = true;
        self.win.quick.stamps.mark("shown", Instant::now());
        // A corner card on the screen stays under the bar.
        let card_seen = self.win.card.hwnd.is_some_and(|c| {
            // SAFETY: a plain query on our own window.
            unsafe { IsWindowVisible(c as HWND) != 0 }
        });
        if card_seen {
            self.raise_quick_window();
        }
    }

    /// The bar opens (`fresh`: it was closed or going; its field empty) or its field takes the keys back (`fresh`
    /// false: the take-back). Its first frame goes to the screen here, in the key's own turn.
    pub(crate) fn open_quick_window(&mut self, fresh: bool) {
        if fresh {
            // From the key: a window still to be made counts.
            self.win.quick.stamps.start(Instant::now());
        }
        let Some(app) = self.win.app.upgrade() else {
            return;
        };
        if self.win.qwin.window.is_none() {
            // A key before the window was made ahead: made now (its HWND comes a moment later, so this first open is
            // drawn once it is styled).
            self.make_quick_window();
        }
        self.style_quick_window();
        if fresh {
            // The send dot of a message before goes at once (docs/quick-message.md 2.2, "After the send").
            self.quick_dot_reopen();
            self.win.qwin.take_backs = 0;
            self.win.qwin.last_take = None;
            self.win.qwin.away = false;
            self.win.qwin.presents_open = 0;
            self.win.qwin.dims = self.win.backdrop.quick().dims();
            // The glow's page colour: the last one read on this tab, read again after the first frame.
            self.quick_tone_open();
            // The main window's own focus leaves its controls (the address field, find, a page of ours): the bar's
            // field is in another window, and at the close the page takes the keys unless a control took them since.
            app.invoke_blur_address();
            // Back from an element of the page: the text, the agent and the menus are as they were left.
            let back = self.shell.take_pick_back();
            // The pick for this open (the last one, else what runs) and its menus' rows.
            if !back {
                self.picker_open();
            }
            if let Some(w) = self.win.qwin.window.as_ref() {
                crate::look::join(w, &app);
                w.set_sent(false);
                w.set_hand_off(false);
                w.set_label("".into());
                w.set_pinch(0.0);
                w.set_said(0.0);
                w.set_open(true);
                if back {
                    // The pointer left with the click on the page, out of this hidden window's sight.
                    w.window()
                        .dispatch_event(slint::platform::WindowEvent::PointerExited);
                    w.invoke_refocus();
                } else {
                    w.set_text(self.win.quick.open_text(&w.get_text()).into());
                    w.invoke_show_bar();
                }
            }
            self.quick_typed();
            if !back {
                self.attach_opened();
            }
            self.size_quick_window();
            // A bar still going comes back from how far it is.
            let from = match self.win.qwin.motion {
                Motion::Cancel { .. } if self.win.qwin.shown => {
                    self.win.qwin.reopens += 1;
                    self.win.qwin.t
                }
                _ => 0.0,
            };
            // Not shown yet and not ready (its HWND still to be styled: a key in the first second; or another scale
            // than the main window's): it shows once it is, with its whole motion.
            if !self.win.qwin.shown && (self.win.qwin.hwnd.is_none() || !self.quick_scales_match())
            {
                self.win.qwin.motion = Motion::Still;
                self.win.qwin.motion_timer.stop();
                self.win.qwin.open_waits = true;
                self.win.qwin.scale_wait = Some(Instant::now());
                self.home_quick_window();
                self.open_waiting();
                return;
            }
            self.win.qwin.open_waits = false;
            self.begin_open(from);
        } else if let Some(w) = self.win.qwin.window.as_ref() {
            w.invoke_refocus();
        }
        self.quick_window_keys();
    }

    /// The open's motion starts `from` (0: a line; more: a reopen from how far a cancel had come, the same look) and its first frame
    /// goes to the screen now. Without Windows' animation effects it shows fully open at once.
    fn begin_open(&mut self, from: f32) {
        let moves = self
            .win
            .app
            .upgrade()
            .is_some_and(|app| !app.global::<crate::Motion>().get_reduce());
        if moves {
            let now = Instant::now();
            let back = OPEN_FOR.mul_f32(from);
            self.win.qwin.motion = Motion::Opening(now.checked_sub(back).unwrap_or(now));
            (self.win.qwin.step_at, self.win.qwin.step_gap_ms) = (Some(now), 0.0);
            self.set_look(from);
        } else {
            self.win.qwin.motion = Motion::Still;
            self.set_look(1.0);
        }
        self.reveal_quick_window();
        if moves {
            self.start_quick_motion();
        } else if self.win.qwin.shown {
            self.win.quick.stamps.end("open", Instant::now());
        }
    }

    /// The bar's window takes the keys for real (not under a plain e2e: Slint's focus is in its field already). When
    /// Windows already counted it as having the keys (it had them as it hid), no focus message comes: Slint is told.
    fn quick_window_keys(&mut self) {
        if !self.real_focus {
            return;
        }
        let Some(h) = self.win.qwin.hwnd else {
            return;
        };
        take_keys(h);
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetFocus;
        // SAFETY: GetFocus only reads which of this thread's windows has the keys.
        let has_keys = unsafe { GetFocus() } as isize == h;
        let Some(w) = self.win.qwin.window.as_ref() else {
            return;
        };
        if has_keys && !w.get_focused() {
            w.window()
                .dispatch_event(slint::platform::WindowEvent::WindowActiveChanged(true));
            w.invoke_refocus();
        }
        if w.get_focused() {
            self.win.quick.stamps.mark("focused", Instant::now());
        }
    }

    /// Shows or hides the dim for this open (Dim and Both), at its alpha; made at its first use.
    fn show_dim(&mut self, on: bool) {
        let on = on && self.win.qwin.dims;
        if !on {
            if let Some(d) = self.win.qwin.dim {
                fb_win::dim_window::show(d, None);
            }
            self.win.qwin.dim_alpha = 0;
            return;
        }
        let Some(app) = self.win.app.upgrade() else {
            return;
        };
        let rect = self.page_on_screen(&app);
        if self.win.qwin.dim.is_none() {
            self.win.qwin.dim = fb_win::dim_window::create(self.win.hwnd, rect, dim_clicked);
            if self.win.qwin.dim.is_none() {
                log::warn!("the quick bar's dim could not be made");
            }
        }
        let (Some(d), Some(h)) = (self.win.qwin.dim, self.win.qwin.hwnd) else {
            return;
        };
        self.set_dim_alpha(dim_at(self.win.qwin.t, fb_win::dim_window::DIM_ALPHA));
        fb_win::dim_window::show(d, Some((rect, h)));
    }

    fn set_dim_alpha(&mut self, a: u8) {
        if let Some(d) = self.win.qwin.dim
            && a != self.win.qwin.dim_alpha
        {
            fb_win::dim_window::set_alpha(d, a);
        }
        self.win.qwin.dim_alpha = a;
    }

    /// Steps the bar's motion every 16 ms until it ends.
    fn start_quick_motion(&mut self) {
        let win = self.win_id;
        self.win
            .qwin
            .motion_timer
            .start(slint::TimerMode::Repeated, STEP, move || {
                with_win(win, Ctl::quick_motion_step)
            });
    }

    /// One step of the motion: its look, the dim's alpha and a new frame on the screen; at its end the bar is open, or
    /// its window hides and the page is live again.
    fn quick_motion_step(&mut self) {
        let now = Instant::now();
        match self.win.qwin.motion {
            Motion::Still => self.win.qwin.motion_timer.stop(),
            Motion::Opening(since) => {
                let t = progress(now.saturating_duration_since(since), OPEN_FOR);
                self.set_look(t);
                if self.win.qwin.dims {
                    self.set_dim_alpha(dim_at(t, fb_win::dim_window::DIM_ALPHA));
                }
                self.present_quick();
                if let Some(last) = self.win.qwin.step_at.replace(now) {
                    let gap = now.saturating_duration_since(last).as_secs_f64() * 1000.0;
                    self.win.qwin.step_gap_ms = self.win.qwin.step_gap_ms.max(gap);
                }
                if t >= 1.0 {
                    self.win.qwin.motion = Motion::Still;
                    self.win.qwin.motion_timer.stop();
                    // The whole pill's box takes the pointer now (it followed the drawn box while it opened).
                    self.shape_quick_window(true);
                    // Only an open that was seen counts as one.
                    if self.win.qwin.shown {
                        self.win.quick.stamps.mark("open", now);
                    }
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
                if self.win.qwin.dims {
                    self.set_dim_alpha(dim_at(t, fb_win::dim_window::DIM_ALPHA));
                }
                self.present_quick();
                if p >= 1.0 {
                    self.quick_window_gone();
                }
            }
            Motion::Pinch { since, label } => {
                let e = now.saturating_duration_since(since);
                self.win.qwin.pinch = progress(e, PINCH_FOR);
                self.win.qwin.said = if label { progress(e, SAID_FOR) } else { 0.0 };
                if let Some(w) = self.win.qwin.window.as_ref() {
                    w.set_pinch(self.win.qwin.pinch);
                    w.set_said(self.win.qwin.said);
                }
                if self.win.qwin.dims {
                    let content_out = (self.win.qwin.pinch / 0.3).min(1.0);
                    self.set_dim_alpha(
                        (f32::from(fb_win::dim_window::DIM_ALPHA) * (1.0 - content_out)).round()
                            as u8,
                    );
                }
                self.present_quick();
                // The send dot takes over from the bar's own dot part way (`quick_dot.rs`).
                self.quick_dot_pinch(self.win.qwin.pinch);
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
        if let Some(w) = self.win.qwin.window.as_ref() {
            w.set_open(false);
            w.set_hand_off(false);
            w.set_label(if queued { "Queued" } else { "" }.into());
            w.set_sent(pinch);
            w.set_pinch(0.0);
            w.set_said(0.0);
        }
        // From now on nothing of it takes the pointer: a click during the pinch or the fold reaches the page.
        self.shape_quick_window(false);
        let moves = self
            .win
            .app
            .upgrade()
            .is_some_and(|app| !app.global::<crate::Motion>().get_reduce());
        if !moves || !self.win.qwin.shown {
            self.quick_window_gone();
            return;
        }
        self.win.qwin.last_out = if pinch { "pinch" } else { "cancel" };
        let now = Instant::now();
        self.win.qwin.motion = if pinch {
            Motion::Pinch {
                since: now,
                label: queued,
            }
        } else {
            Motion::Cancel {
                since: now,
                from: self.win.qwin.t,
            }
        };
        self.start_quick_motion();
        self.quick_motion_step();
    }

    /// The send dot takes over from the pinch (`on`): the bar's own dot is not drawn past the hand-over.
    pub(crate) fn quick_hand_off(&self, on: bool) {
        if let Some(w) = self.win.qwin.window.as_ref() {
            w.set_hand_off(on);
        }
    }

    /// The motion out is over (or there is none): the window and the dim hide, and the shell's bar is closed.
    fn quick_window_gone(&mut self) {
        self.win.qwin.motion = Motion::Still;
        self.win.qwin.motion_timer.stop();
        self.hide_quick_window();
        // A pinch that ended before its step reached the hand-over still hands over.
        self.quick_dot_pinch(1.0);
        self.quick_faded();
    }

    /// Hides the window and the dim at once.
    fn hide_quick_window(&mut self) {
        self.win.qwin.blur_timer.stop();
        if let Some(h) = self.win.qwin.hwnd
            && self.win.qwin.shown
        {
            // SAFETY: our own windows.
            unsafe {
                if let Some(p) = self.win.qwin.pixels {
                    ShowWindow(p as HWND, SW_HIDE);
                }
                ShowWindow(h as HWND, SW_HIDE);
            }
        }
        self.win.qwin.shown = false;
        self.win.qwin.tucked = false;
        self.show_dim(false);
        if let Some(w) = self.win.qwin.window.as_ref() {
            w.set_open(false);
        }
    }

    /// At each sync: the shell closed the bar another way (another chord, another tab in front) while it showed and
    /// was not on its way out: it goes at once, and the keys go back to the main window. A cover of the page's still
    /// (Blur, Both) came over it: the bar and its dim go back on top.
    pub(crate) fn sync_quick_window(&mut self) {
        if self.shell.quick() == shell::Omni::Closed
            && self.win.qwin.shown
            && !matches!(
                self.win.qwin.motion,
                Motion::Cancel { .. } | Motion::Pinch { .. }
            )
        {
            let had_keys = self.real_focus && self.win.qwin.in_front();
            self.win.qwin.motion = Motion::Still;
            self.win.qwin.motion_timer.stop();
            self.hide_quick_window();
            if had_keys {
                take_keys(self.win.hwnd);
            }
        }
    }

    /// The still's cover or the click guard went over the page area (Blur, Both), or the corner card showed: the dim,
    /// the bar's window and its
    /// picture go above it, in that order, each raised to the top of this app's windows without activation.
    pub(crate) fn raise_quick_window(&mut self) {
        let Some(h) = self.win.qwin.hwnd.filter(|_| self.win.qwin.shown) else {
            return;
        };
        let dim = self.win.qwin.dim.filter(|_| self.win.qwin.dims);
        for w in [dim, Some(h), self.win.qwin.pixels].into_iter().flatten() {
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
        let under = [at("cover"), at("guard"), at("card")];
        self.win.qwin.raised_over = Some(
            above(at("picture"), at("bar"))
                && under
                    .iter()
                    .all(|&u| above(at("bar"), u) && (dim.is_none() || above(at("dim"), u)))
                && (dim.is_none() || above(at("bar"), at("dim"))),
        );
    }
    /// The main window moved, changed its size or its scale, or was minimised: the open bar follows the page area (or
    /// hides with the window), and the hidden one goes there too, so it has that monitor's scale at the next open.
    pub(crate) fn place_quick_window(&mut self) {
        self.quick_follow_iconic();
        if self.win.qwin.tucked {
            return;
        }
        if !self.win.qwin.shown {
            self.home_quick_window();
            return;
        }
        let was = (self.win.qwin.at, self.win.qwin.size);
        self.size_quick_window();
        self.present_quick();
        self.show_dim(true);
        if (self.win.qwin.at, self.win.qwin.size) != was {
            self.write_state();
        }
    }

    /// The bar is closing: whether its window has the keys now (they go back to the page at once, not after the
    /// motion, so typing goes there).
    pub(crate) fn quick_had_keys(&self) -> bool {
        self.real_focus && self.win.qwin.in_front()
    }

    /// The bar's window gave the keys back: the main window is the active one again.
    pub(crate) fn quick_keys_back(&mut self) {
        take_keys(self.win.hwnd);
    }

    /// The bar's window took or lost the keys (winit's focus). Lost while the bar is open: a mouse button down then
    /// (`clicked`) is a click outside it; what happened is read a moment later ([`Ctl::quick_blur_settled`]).
    pub(crate) fn quick_window_focus(&mut self, has: bool, clicked: bool) {
        let win = self.win_id;
        if has {
            // Back in front (Windows may give the bar's window the keys straight away on a return from another
            // app): a later activation of the main window is a click on it, not a return.
            self.win.qwin.away = false;
            self.win.quick.stamps.mark("focused", Instant::now());
            return;
        }
        if self.shell.quick() != shell::Omni::Open || !self.real_focus {
            return;
        }
        self.win.qwin.blurs += 1;
        self.win.qwin.clicked = clicked;
        self.win
            .qwin
            .blur_timer
            .start(slint::TimerMode::SingleShot, BLUR_SETTLE, move || {
                with_win(win, Ctl::quick_blur_settled)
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
        if self.win.qwin.in_front() {
            self.win.qwin.take_backs = 0;
            return;
        }
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow;
        // SAFETY: both only read which window is in front or active.
        let (front, active) =
            unsafe { (GetForegroundWindow() as isize, GetActiveWindow() as isize) };
        // A click made the main window this app's active one (on the e2e's hidden desktop no window of ours is ever
        // the one in front, so the thread's active window tells there).
        let main_took =
            front == self.win.hwnd || (self.win.qwin.clicked && active == self.win.hwnd);
        if !main_took {
            self.win.qwin.away = true;
            return;
        }
        self.win.qwin.take_backs = take_backs_before(
            self.win.qwin.take_backs,
            self.win.qwin.last_take.map(|t| t.elapsed()),
        );
        let keys_at = fb_win::page_key::focused_class();
        if self.win.qwin.clicked || self.win.qwin.take_backs >= TAKE_BACKS {
            log::info!(
                "the quick bar closes: its window lost the keys (a click: {}, the keys at {keys_at:?})",
                self.win.qwin.clicked
            );
            self.quick_close_outside();
            return;
        }
        self.win.qwin.take_backs += 1;
        self.win.qwin.last_take = Some(Instant::now());
        log::info!(
            "the quick bar's window lost the keys to nobody (the keys at {keys_at:?}): taken back"
        );
        self.open_quick_window(false);
    }

    /// The main window became the active one again while the bar is open and its window is not in front (the person
    /// came back from another app): a click (on the page, the chrome) closes the bar; else its field takes the keys.
    pub(crate) fn quick_main_active(&mut self) {
        if !std::mem::take(&mut self.win.qwin.away)
            || self.shell.quick() != shell::Omni::Open
            || !self.real_focus
            || self.win.qwin.in_front()
        {
            return;
        }
        if button_down() {
            self.quick_close_outside();
        } else {
            self.open_quick_window(false);
        }
    }

    /// The e2e's click outside the bar, by Windows' own path as far as a hidden desktop allows (real focus only): a
    /// button is held for a moment and the main window becomes the active one, as a click on the page or the chrome
    /// does; the bar's window loses the keys and the blur check closes it. Real input is never used (it would go to
    /// the person's desktop), so whether the click also reaches the page is not shown.
    pub(crate) fn quick_click_outside_e2e(&mut self) {
        if !self.real_focus {
            return;
        }
        // The bar's window has the keys first (on the hidden desktop a caption flash can have moved them to the main
        // window already), then the click takes them.
        if let Some(h) = self.win.qwin.hwnd {
            take_keys(h);
        }
        E2E_HELD.store(true, std::sync::atomic::Ordering::Relaxed);
        slint::Timer::single_shot(BLUR_SETTLE * 3, || {
            E2E_HELD.store(false, std::sync::atomic::Ordering::Relaxed);
        });
        take_keys(self.win.hwnd);
    }

    /// The window the e2e's keys go to while the bar is open (its own window has them then).
    pub(crate) fn quick_keys_window(&self) -> Option<&slint::Window> {
        if self.shell.quick() == shell::Omni::Open && self.win.qwin.shown {
            self.win.qwin.slint_window()
        } else {
            None
        }
    }

    /// What shows under the dot as it goes ("Queued", or nothing).
    pub(crate) fn quick_label(&self) -> String {
        self.win
            .qwin
            .window
            .as_ref()
            .map(|w| w.get_label().to_string())
            .unwrap_or_default()
    }

    /// The pill's box in its window (logical px: x, y, w, h).
    pub(crate) fn quick_box(&self) -> serde_json::Value {
        match self.win.qwin.window.as_ref() {
            Some(w) => {
                serde_json::json!([w.get_box_x(), w.get_box_y(), w.get_box_w(), w.get_box_h()])
            }
            None => serde_json::Value::Null,
        }
    }

    /// The order of the windows over the page (e2e): the bar's picture, its window, the dim, the still's cover, the
    /// click guard and the corner card, each its place among the screen's windows (0: the top; null: none or hidden).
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
            "picture": place(self.win.qwin.pixels),
            "bar": place(self.win.qwin.hwnd),
            "dim": place(self.win.qwin.dim),
            "cover": place(self.win.cover.as_ref().map(crate::still_cover::Cover::hwnd)),
            "guard": place(self.win.click_guard.as_ref().map(crate::click_guard::ClickGuard::hwnd)),
            "card": place(self.win.card.hwnd),
        })
    }

    /// The e2e state's part of the bar's window.
    pub(crate) fn quick_window_json(&self) -> serde_json::Value {
        let window = self.win.qwin.hwnd.map(|h| {
            let r = fb_win::window_park::report(h);
            // SAFETY: plain queries on our own window.
            let (visible, owned) = unsafe {
                (
                    IsWindowVisible(h as HWND) != 0,
                    GetWindow(h as HWND, GW_OWNER) as isize == self.win.hwnd,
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
            "made": self.win.qwin.window.is_some(),
            "styled": self.win.qwin.hwnd.is_some(),
            "shown": self.win.qwin.shown,
            "motion": match self.win.qwin.motion {
                Motion::Still => "still",
                Motion::Opening(_) => "open",
                Motion::Cancel { .. } => "cancel",
                Motion::Pinch { .. } => "pinch",
            },
            "t": self.win.qwin.t,
            "at": self.win.qwin.at.map(|r| [r.0, r.1, r.2, r.3]),
            "size": [self.win.qwin.size.0, self.win.qwin.size.1],
            "presents": self.win.qwin.presents,
            "reshapes": self.win.qwin.reshapes,
            "raised_over": self.win.qwin.raised_over,
            "born_hooked": QUICK_BORN.load(std::sync::atomic::Ordering::Relaxed),
            "z": self.quick_z_order(),
            "last_out": self.win.qwin.last_out,
            "reopens": self.win.qwin.reopens,
            "presents_open": self.win.qwin.presents_open,
            "present_ms": (self.win.qwin.present_ms * 100.0).round() / 100.0,
            "open_step_gap_ms": (self.win.qwin.step_gap_ms * 10.0).round() / 10.0,
            "present_error": self.win.qwin.present_error,
            "dims": self.win.qwin.dims,
            "dim_alpha": self.win.qwin.dim_alpha,
            "dim_visible": self.win.qwin.dim.is_some_and(|d| unsafe {
                // SAFETY: a plain query on our own window.
                IsWindowVisible(d as HWND) != 0
            }),
            "window": window,
            "scale": self.win.qwin.window.as_ref().map(|w| w.window().scale_factor()),
            "main_scale": self.win.app.upgrade().map(|a| a.window().scale_factor()),
            "scale_match": self.quick_scales_match(),
            "shape_on": self.win.qwin.shape.as_ref().is_some_and(|s| !s.is_empty()),
            "shape_parts": self.win.qwin.shape.as_ref().map_or(0, Vec::len),
            "hit": self.quick_hit_json(),
            "tucked": self.win.qwin.tucked,
            "open_waits": self.win.qwin.open_waits,
            "glow": self.win.qwin.tone.json(),
            "glow_ahead": self.quick_tone_ahead(),
            "glow_builds": self.win.qwin.glow_table.builds,
            "glow_o": self.win.qwin.window.as_ref().map(QuickWindow::get_glow_o),
        })
    }

    /// What of the bar's window takes the pointer (e2e): its shape's box (device px in the window), whether a point
    /// 20 logical px above the pill's top and the pill's middle are in its shape, and which window Windows finds at
    /// the point above the pill and at its middle on the screen (whether it is the bar's: Windows' own hit test,
    /// which looks at parked windows too).
    fn quick_hit_json(&self) -> serde_json::Value {
        let (Some(h), Some(w)) = (self.win.qwin.hwnd, self.win.qwin.window.as_ref()) else {
            return serde_json::Value::Null;
        };
        let scale = w.window().scale_factor();
        let px = |v: f32| (v * scale).round() as i32;
        let cx = px(w.get_box_x() + w.get_box_w() / 2.0);
        let above = px(w.get_box_y() - 20.0);
        let mid = px(w.get_box_y() + w.get_box_h() / 2.0);
        // The open menu's first row and the restart line's Undo (null when not shown).
        let row0 = (w.get_menu_h() > 0.0).then(|| (px(w.get_row0_cx()), px(w.get_row0_cy())));
        let undo = (w.get_note_h() > 0.0).then(|| (px(w.get_undo_cx()), px(w.get_undo_cy())));
        // The attachment chip's middle.
        let att = (w.get_att_h() > 0.0).then(|| {
            (
                px(w.get_att_x() + w.get_att_w() / 2.0),
                px(w.get_att_y() + w.get_att_h() / 2.0),
            )
        });
        // SAFETY: a region made here and deleted here; plain queries on our own window.
        let (has, in_above, in_mid, in_row0, in_undo, in_att, rbox) = unsafe {
            let rgn = CreateRectRgn(0, 0, 0, 0);
            // ERROR (0): no shape set, the whole window takes the pointer.
            let has = !rgn.is_null() && GetWindowRgn(h as HWND, rgn) != 0;
            let test = |x: i32, y: i32| {
                if has {
                    PtInRegion(rgn, x, y) != 0
                } else {
                    true
                }
            };
            let r = (
                test(cx, above),
                test(cx, mid),
                row0.map(|p| test(p.0, p.1)),
                undo.map(|p| test(p.0, p.1)),
                att.map(|p| test(p.0, p.1)),
            );
            if !rgn.is_null() {
                DeleteObject(rgn);
            }
            let mut b: RECT = std::mem::zeroed();
            GetWindowRgnBox(h as HWND, &raw mut b);
            (
                has,
                r.0,
                r.1,
                r.2,
                r.3,
                r.4,
                [b.left, b.top, b.right, b.bottom],
            )
        };
        let is_bar_at = |y: i32| {
            self.win.qwin.at.map(|at| {
                // SAFETY: a plain query of the window at a point of the screen.
                let found = unsafe {
                    WindowFromPoint(POINT {
                        x: at.0 + cx,
                        y: at.1 + y,
                    })
                } as isize;
                found == h
            })
        };
        let (from_point, from_point_mid) = (is_bar_at(above), is_bar_at(mid));
        serde_json::json!({
            "shaped": has,
            "box": rbox,
            "above_pill": in_above,
            "in_pill": in_mid,
            "in_menu_row": in_row0,
            "in_undo": in_undo,
            "in_att": in_att,
            "from_point_above_is_bar": from_point,
            "from_point_mid_is_bar": from_point_mid,
        })
    }

    /// [`Self::quick_snapshot`], with the open's look `at` this far into it (the bar open and still) for this shot
    /// only: the frames of the open as e2e pictures (docs/screenshots/quick). The pill's box is in the answer.
    pub(crate) fn quick_snapshot_at(
        &mut self,
        path: &std::path::Path,
        seen: Option<&std::path::Path>,
        at: Option<f32>,
    ) -> serde_json::Value {
        let held = at.filter(|_| self.win.qwin.shown && self.win.qwin.motion == Motion::Still);
        if let Some(t) = held {
            self.set_look(t);
        }
        let mut v = self.quick_snapshot(path, seen);
        if let Some(w) = self.win.qwin.window.as_ref() {
            v["box"] =
                serde_json::json!([w.get_box_x(), w.get_box_y(), w.get_box_w(), w.get_box_h()]);
            v["glow_o"] = serde_json::json!(w.get_glow_o());
        }
        v["at"] = serde_json::json!(held);
        if held.is_some() {
            self.set_look(1.0);
        }
        v
    }

    /// The bar's window as it goes to the screen (Slint's picture with the glow under it), written as a PNG with its
    /// alpha (e2e), with what its alpha says: the window's corner is see-through and the pill's middle is not. With
    /// `seen`, also the picture as the screen shows it over the page's colour (blended as the screen blends), and how
    /// strong the glow looks just under the pill's middle against the design's alpha.
    pub(crate) fn quick_snapshot(
        &mut self,
        path: &std::path::Path,
        seen: Option<&std::path::Path>,
    ) -> serde_json::Value {
        let Some(shot) = self
            .win
            .qwin
            .window
            .as_ref()
            .map(|w| w.window().take_snapshot())
        else {
            return serde_json::json!({ "error": "no quick bar window" });
        };
        let shot = match shot {
            Ok(s) => s,
            Err(e) => return serde_json::json!({ "error": format!("no snapshot: {e}") }),
        };
        let (sw, sh) = (shot.width() as usize, shot.height() as usize);
        let bytes = self.win.qwin.screen_bytes(shot.as_bytes(), sw, sh);
        let img = crate::png_image::Rgba {
            width: shot.width(),
            height: shot.height(),
            pixels: straight_rgba(&bytes),
        };
        let mut v = match write_png(&img, path) {
            Ok(()) => serde_json::json!({
                "path": path.to_string_lossy(),
                "w": img.width,
                "h": img.height,
                "colours": crate::png_image::colours(&img, 4096),
            }),
            Err(e) => return e,
        };
        let Some(w) = self.win.qwin.window.as_ref() else {
            return v;
        };
        let scale = w.window().scale_factor();
        let at = |x: f32, y: f32| -> Option<usize> {
            let (x, y) = ((x * scale) as usize, (y * scale) as usize);
            (x < sw && y < sh).then_some((y * sw + x) * 4)
        };
        let mid = (
            w.get_box_x() + w.get_box_w() / 2.0,
            w.get_box_y() + w.get_box_h() / 2.0,
        );
        v["corner_alpha"] = serde_json::json!(at(1.0, 1.0).map(|i| img.pixels[i + 3]));
        v["pill_alpha"] = serde_json::json!(at(mid.0, mid.1).map(|i| img.pixels[i + 3]));
        v["edge_alpha"] = serde_json::json!(edge_alpha(&img.pixels, sw));
        // What is drawn now is what was last put on the screen (its text, its caret, its glow).
        v["on_screen"] = serde_json::json!(picture_hash(&bytes) == self.win.qwin.last_hash);
        if let Some(seen) = seen {
            use crate::quick_glow as g;
            let blend = self.win.qwin.tone.blend();
            let dim = |c| {
                if self.win.qwin.dims {
                    g::dimmed(c, fb_win::dim_window::DIM_ALPHA, blend)
                } else {
                    c
                }
            };
            // The page is where the ease goes (it has already changed); the strength is part way through the ease.
            let under = dim(self.win.qwin.tone.target());
            let eased = dim(self.win.qwin.tone.now(Instant::now()));
            let mut out = Vec::with_capacity(sw * sh * 4);
            for p in bytes.as_chunks::<4>().0 {
                let c = g::dwm_over(*p, under, blend);
                out.extend([
                    c[0].round() as u8,
                    c[1].round() as u8,
                    c[2].round() as u8,
                    255,
                ]);
            }
            let seen_img = crate::png_image::Rgba {
                width: img.width,
                height: img.height,
                pixels: out,
            };
            if let Err(e) = write_png(&seen_img, seen) {
                v["seen_error"] = e;
            }
            // Just under the pill's middle (1 logical px down): how strong the glow looks there against the
            // design's alpha at the pill's edge, and the ring's colour it should echo.
            let (bx, bw) = (w.get_box_x(), w.get_box_w());
            let foot = w.get_box_y() + w.get_box_h() + 1.0;
            let x = bx + bw / 2.0;
            let r = g::ROUND.min(bw / 2.0).min(w.get_box_h() / 2.0);
            let tint = g::ring_colour(x - bx, bw, r);
            let design = g::edge_alpha(g::luminance(eased))
                * w.get_glow_o()
                * self.win.qwin.tone.strength(Instant::now());
            let looks = at(x, foot).map(|i| {
                let p = [bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]];
                g::seen_alpha(g::dwm_over(p, under, blend), under, tint)
            });
            v["seen"] = serde_json::json!({
                "path": seen.to_string_lossy(),
                "page": under.map(|c| c.round()),
                "tint": tint.map(|c| c.round()),
                "design_alpha": design,
                "looks_alpha": looks,
                "blend": match blend { g::Blend::Srgb => "srgb", g::Blend::Linear => "linear" },
            });
        }
        v
    }
}

/// Premultiplied BGRA (what goes to the screen) back to straight RGBA (a PNG).
pub fn straight_rgba(bgra: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bgra.len());
    for p in bgra.as_chunks::<4>().0 {
        let a = u32::from(p[3]);
        let un = |c: u8| {
            (u32::from(c) * 255 + a / 2)
                .checked_div(a)
                .map_or(0, |v| v.min(255) as u8)
        };
        out.extend([un(p[2]), un(p[1]), un(p[0]), p[3]]);
    }
    out
}

/// Writes `img` as a PNG to `path`, or the e2e's error answer.
fn write_png(
    img: &crate::png_image::Rgba,
    path: &std::path::Path,
) -> Result<(), serde_json::Value> {
    let bytes = crate::png_image::encode_png(img)
        .ok_or_else(|| serde_json::json!({ "error": "the picture did not encode" }))?;
    std::fs::write(path, bytes)
        .map_err(|e| serde_json::json!({ "error": format!("{}: {e}", path.display()) }))
}

/// The bar window's own focus messages (`WM_SETFOCUS`, `WM_KILLFOCUS`), read in its window procedure. winit's
/// `Focused` never came for this window (seen 2026-12-09 on the hidden desktop: its `Moved` and `Resized` came, no
/// `Focused`), so the blur guard listens here. The button is read at once: a quick click is over by the time the
/// controller looks.
fn listen_focus(h: isize, win: WinId) -> bool {
    use windows_sys::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
    use windows_sys::Win32::UI::WindowsAndMessaging::{WM_KILLFOCUS, WM_SETFOCUS};
    const ID: usize = 0x4642_5146;
    unsafe extern "system" fn proc_(
        h: HWND,
        msg: u32,
        w: WPARAM,
        l: LPARAM,
        _id: usize,
        data: usize,
    ) -> LRESULT {
        if msg == WM_SETFOCUS || msg == WM_KILLFOCUS {
            let has = msg == WM_SETFOCUS;
            let clicked = !has && button_down();
            // Never into the controller from inside a window procedure: at the loop's next turn.
            let win = WinId(u32::try_from(data).unwrap_or(0));
            slint::Timer::single_shot(Duration::ZERO, move || {
                with_win(win, move |c| c.quick_window_focus(has, clicked));
            });
        }
        // SAFETY: the next procedure in the chain, with the same arguments.
        unsafe { DefSubclassProc(h, msg, w, l) }
    }
    // SAFETY: subclasses our own window from its own thread; the procedure is a plain function.
    unsafe { SetWindowSubclass(h as HWND, Some(proc_), ID, win.0 as usize) != 0 }
}

/// A click on the dim (from its window procedure): the bar closes, on the UI thread a moment later.
fn dim_clicked(owner: isize) {
    // The dim window's one click handler is shared with the centered bar's (`omni_window.rs`).
    crate::omni_window::dim_clicked(owner);
}

/// The bar window's callbacks, and its frames and scale from winit.
fn wire(w: &QuickWindow, win: WinId) {
    w.on_submit(move |text| {
        let text = text.to_string();
        with_win(win, move |c| c.quick_submit(&text))
    });
    w.on_escape(move || with_win(win, Ctl::quick_close));
    w.on_dismissed(move || with_win(win, Ctl::quick_close_outside));
    w.on_key(move |text, ctrl, shift, alt, repeat| {
        crate::window_chord(&text, ctrl, shift, alt, repeat, win)
    });
    // The pickers (`quick_picker.rs`).
    w.on_agent_picked(move |i| with_win(win, move |c| c.picker_agent(i)));
    w.on_model_picked(move |i| with_win(win, move |c| c.picker_model(i)));
    w.on_undo(move || with_win(win, Ctl::picker_undo));
    w.on_menu_changed(move |m| with_win(win, move |c| c.picker_menu(m)));
    // The saved prompts and what goes with the message (`quick_prompts.rs`, `quick_attach.rs`).
    w.on_typed(move |_| with_win(win, Ctl::quick_typed));
    w.on_prompt_picked(move |i| with_win(win, move |c| c.prompt_picked(i)));
    w.on_prompts_closed(move || with_win(win, Ctl::prompts_shut));
    w.on_attach_remove(move || with_win(win, Ctl::attach_remove));
    w.on_pick(move || with_win(win, Ctl::quick_pick_start));
    use slint::winit_030::WinitWindowAccessor;
    use slint::winit_030::winit::event::WindowEvent;
    w.window().on_winit_window_event(move |_, ev| {
        match ev {
            WindowEvent::RedrawRequested => with_win(win, Ctl::quick_redraw_asked),
            WindowEvent::ScaleFactorChanged { .. } => {
                // After Slint took the new scale (this runs again at the loop's next turn).
                slint::Timer::single_shot(Duration::ZERO, move || {
                    with_win(win, Ctl::quick_scale_changed)
                });
            }
            // Its focus comes from its own window procedure ([`listen_focus`]).
            _ => {}
        }
        slint::winit_030::EventResult::Propagate
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_menu_s_room_ends_at_the_work_area_s_top() {
        let screen = |y| Area {
            x: 0,
            y,
            width: 1920,
            height: 1040,
        };
        assert_eq!(room_above((100, 50, 800, 300), &[screen(0)]), Some(350));
        // Screens one above the other: the nearest top counts.
        let two = [screen(-1080), screen(0)];
        assert_eq!(room_above((100, 50, 800, 300), &two), Some(350));
        // Parked off every screen (the e2e): no limit.
        assert_eq!(room_above((-32000, -32000, 800, 300), &two), None);
    }

    #[test]
    fn the_open_is_a_slit_that_draws_out_then_opens_up() {
        // The first frame: a line at its shortest, 3 px tall, nothing seen yet (the ring comes in over 12 %).
        let first = open_look(0.0);
        assert_eq!(
            first,
            Look {
                wide: 0.0,
                tall: 0.0,
                fill: 0.0,
                ring: 0.0,
                content: 0.0,
                glow: 0.0
            }
        );
        // At 10 %: a thin rainbow line (the bar's own edge) drawing out, no fill, no glow.
        let line = open_look(0.1);
        assert!(line.ring > 0.8 && line.wide > 0.4 && line.tall == 0.0 && line.fill == 0.0);
        assert_eq!((line.content, line.glow), (0.0, 0.0));
        // At 38 % it is full width (nearly) and only starts to open up; the grey fill is coming in.
        let wide = open_look(0.38);
        assert!(wide.wide > 0.97 && wide.tall == 0.0 && wide.fill > 0.0 && wide.ring == 1.0);
        // At half way: full width, the height opening, still no glow or text.
        let half = open_look(0.5);
        assert!(half.wide == 1.0 && half.tall > 0.0 && half.tall < 0.1);
        assert_eq!((half.content, half.glow), (0.0, 0.0));
        assert_eq!(
            open_look(1.0),
            Look {
                wide: 1.0,
                tall: 1.0,
                fill: 1.0,
                ring: 1.0,
                content: 1.0,
                glow: 1.0
            }
        );
        // Each part only grows as the open goes on; the width moves most early (ease-out).
        let mut last = first;
        for i in 1..=100 {
            let l = open_look(i as f32 / 100.0);
            assert!(l.wide >= last.wide && l.tall >= last.tall && l.fill >= last.fill);
            assert!(l.ring >= last.ring && l.content >= last.content && l.glow >= last.glow);
            last = l;
        }
        assert!(open_look(0.25).wide > 0.85);
    }

    #[test]
    fn a_cancel_plays_the_open_backward_and_a_reopen_goes_on_from_there() {
        // One look for both ways (`open_look` takes no direction): a reopen during a cancel at 0.3 draws the frame
        // the cancel drew there and goes on from it, so there is no jump either way.
        // Backward, the last frame shows nothing.
        let gone = open_look(0.0);
        assert_eq!(
            (gone.ring, gone.fill, gone.content, gone.glow),
            (0.0, 0.0, 0.0, 0.0)
        );
        // Small steps move the look a little: no frame jumps (the 16 ms step is 6 % of the open, 9 % of the cancel).
        // The bounds are the curves' steepest parts: the ring's fade in (12 %), the width's ease-out start and the
        // height's ease-in-out middle.
        let step = 16.0 / 180.0;
        let mut t = 0.0;
        while t < 1.0 {
            let (a, b) = (open_look(t), open_look((t + step).min(1.0)));
            assert!(b.ring - a.ring <= 0.8 && b.wide - a.wide <= 0.6 && b.tall - a.tall <= 0.45);
            t += step;
        }
    }

    #[test]
    fn take_backs_count_again_after_a_quiet_while() {
        assert_eq!(take_backs_before(2, None), 2);
        assert_eq!(take_backs_before(2, Some(Duration::from_millis(500))), 2);
        assert_eq!(take_backs_before(3, Some(TAKE_BACK_QUIET)), 0);
        assert_eq!(take_backs_before(3, Some(Duration::from_secs(60))), 0);
    }

    #[test]
    fn the_window_s_shape_is_the_pill_s_box_in_device_px() {
        // A one-line pill 560 wide in a 608 by 162 window at 225 %: the room above it takes no pointer.
        let s = shape_of((24.0, 84.0, 560.0, 52.0), 52.0, 2.25);
        assert_eq!(s, (54, 189, 1260, 117, 117));
        assert_eq!(
            shape_of((24.0, 4.0, 560.0, 132.0), 52.0, 1.0),
            (24, 4, 560, 132, 52)
        );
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
    fn the_edge_alpha_is_the_most_on_the_foot_and_the_sides() {
        // 3 by 2: a see-through edge all round but the middle.
        let mut px = vec![0u8; 3 * 2 * 4];
        px[4 + 3] = 200;
        assert_eq!(edge_alpha(&px, 3), 0);
        // The bottom row's middle (a glow cut by the window's foot).
        px[(3 + 1) * 4 + 3] = 14;
        assert_eq!(edge_alpha(&px, 3), 14);
        // The right column's top.
        px[2 * 4 + 3] = 30;
        assert_eq!(edge_alpha(&px, 3), 30);
        assert_eq!(edge_alpha(&[], 0), 0);
    }

    #[test]
    fn a_motion_s_progress_is_clamped() {
        assert_eq!(progress(Duration::ZERO, OPEN_FOR), 0.0);
        assert_eq!(progress(Duration::from_millis(130), OPEN_FOR), 0.5);
        assert_eq!(progress(Duration::from_secs(1), OPEN_FOR), 1.0);
    }

    /// Slint's software renderer in a window of its own, with no screen (the headless tests of the bar's picture).
    struct Headless;
    impl slint::platform::Platform for Headless {
        fn create_window_adapter(
            &self,
        ) -> Result<std::rc::Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError> {
            use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
            Ok(MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer))
        }
    }

    /// The bar fully open, 600 logical px wide, drawn at `scale` with no screen.
    fn headless_bar(scale: f32) -> QuickWin {
        headless_bar_at(scale, 1.0)
    }

    /// The bar `t` into its open, 600 logical px wide, drawn at `scale` with no screen.
    fn headless_bar_at(scale: f32, t: f32) -> QuickWin {
        // Once per test thread; a second call on the same thread fails harmlessly and keeps the first.
        let _ = slint::platform::set_platform(Box::new(Headless));
        let w = QuickWindow::new().expect("the bar's window");
        w.window()
            .dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged {
                scale_factor: scale,
            });
        w.set_open(true);
        let size = (600.0 * scale, w.get_tallest() * scale);
        w.window()
            .set_size(slint::PhysicalSize::new(size.0 as u32, size.1 as u32));
        w.show().expect("shown");
        let mut q = QuickWin::new();
        let l = open_look(t);
        w.set_o_wide(l.wide);
        w.set_o_tall(l.tall);
        w.set_o_fill(l.fill);
        w.set_o_ring(l.ring);
        w.set_o_content(l.content);
        w.set_o_glow(l.glow);
        let r = (w.get_box_h() / 2.0).min(crate::quick_ring::FULL);
        if let (Some([tl, tr, br, bl]), _) = q.corners.at(r, scale) {
            w.set_ring_tl(tl);
            w.set_ring_tr(tr);
            w.set_ring_br(br);
            w.set_ring_bl(bl);
        }
        q.window = Some(w);
        q
    }

    /// Straight RGBA of the bar's snapshot, its width and the pill's box in device px (x, y, w, h).
    fn shot_of(q: &QuickWin, scale: f32) -> (Vec<u8>, usize, [usize; 4]) {
        let w = q.window.as_ref().expect("a window");
        let shot = w.window().take_snapshot().expect("a snapshot");
        let b = [w.get_box_x(), w.get_box_y(), w.get_box_w(), w.get_box_h()]
            .map(|v| (v * scale).round() as usize);
        (shot.as_bytes().to_vec(), shot.width() as usize, b)
    }

    /// Slint drops a key, and takes the focus, when the field with the focus is cut away whole. A key or a turn of the
    /// pointer while the bar is still a line loses neither: what is typed then is in the field.
    #[test]
    fn a_key_in_the_first_moment_of_the_open_is_kept() {
        use slint::platform::WindowEvent;
        for t in [0.0, 0.02, 0.05, 0.2] {
            let q = headless_bar_at(1.0, t);
            let w = q.window.as_ref().expect("a window");
            w.set_text("".into());
            w.invoke_show_bar();
            let key = |k: &str| {
                w.window()
                    .dispatch_event(WindowEvent::KeyPressed { text: k.into() });
                w.window()
                    .dispatch_event(WindowEvent::KeyReleased { text: k.into() });
            };
            key("x");
            w.window().dispatch_event(WindowEvent::PointerMoved {
                position: slint::LogicalPosition::new(300.0, 100.0),
            });
            key("y");
            assert_eq!(w.get_text(), "xy", "{t}");
        }
    }

    /// Max, 2026-12-12: "the blue dot appears super quick then disappears and doesn't flow well with the bar". The
    /// open's early frames are a clean thin rainbow line: every device row of the pill's box is drawn along its middle
    /// (no see-through row between the ring's two 1.5 px strips), its round ends are drawn, nothing is drawn beside
    /// it, and no frame has the old blue dot (a light violet-white middle).
    #[test]
    fn the_open_starts_as_a_clean_thin_line_with_no_dot() {
        for scale in [1.0, 1.5, 2.25] {
            for t in [0.05, 0.1, 0.2, 0.3] {
                let q = headless_bar_at(scale, t);
                let (px, sw, [bx, by, bw, bh]) = shot_of(&q, scale);
                let a = |x: usize, y: usize| px[(y * sw + x) * 4 + 3];
                assert!(bh <= (3.0 * scale).ceil() as usize + 1, "{scale} {t}: {bh}");
                // As strong as the ring's fade in allows (it comes in over the first 12 %).
                let full = 255.0 * open_look(t).ring;
                for y in by..by + bh {
                    for x in [bx + bw / 4, bx + bw / 2, bx + bw * 3 / 4] {
                        let seen = f32::from(a(x, y));
                        assert!(
                            seen >= 0.85 * full,
                            "{scale} {t}: row {y} at {x}: alpha {seen} of {full}"
                        );
                    }
                }
                // The round ends: drawn at the box's middle row, at its first and last device px but one; and no
                // see-through column anywhere along the line between them (where the corners and the straight runs
                // meet).
                let mid = by + bh / 2;
                for x in bx + 2..bx + bw - 2 {
                    let seen = f32::from(a(x, mid));
                    assert!(
                        seen >= 0.85 * full,
                        "{scale} {t}: column {x}: alpha {seen} of {full}"
                    );
                }
                let end = 0.25 * full;
                assert!(
                    f32::from(a(bx + 1, mid)) > end && f32::from(a(bx + bw - 2, mid)) > end,
                    "{scale} {t}: the ends"
                );
                // Nothing beside the line (the glow comes from half way).
                for (x, y) in [
                    (bx + bw / 2, by.saturating_sub(3)),
                    (bx + bw / 2, by + bh + 3),
                ] {
                    assert_eq!(a(x, y), 0, "{scale} {t}: at {x}, {y}");
                }
                // No light dot in the middle: its colour is the ring's top edge (green to blue there), not white.
                let i = (mid * sw + bx + bw / 2) * 4;
                let (r, g, b) = (px[i], px[i + 1], px[i + 2]);
                assert!(
                    !(r > 200 && g > 190 && b > 220),
                    "{scale} {t}: ({r}, {g}, {b})"
                );
            }
        }
    }

    /// Part way up (from 38 % on) the pill is drawn as a whole at every height: its middle filled, its ring's ends
    /// round, nothing outside its box.
    #[test]
    fn the_slit_opens_up_cleanly() {
        for scale in [1.0, 2.25] {
            for t in [0.5, 0.6, 0.75, 0.9] {
                let q = headless_bar_at(scale, t);
                let (px, sw, [bx, by, bw, bh]) = shot_of(&q, scale);
                let a = |x: usize, y: usize| px[(y * sw + x) * 4 + 3];
                let mid = by + bh / 2;
                assert!(a(bx + bw / 2, mid) > 100, "{scale} {t}: the middle");
                assert!(a(bx + bw / 2, by) > 120, "{scale} {t}: the top edge");
                // The box's top-left corner is outside the round end once it is more than a few px tall.
                if bh > (8.0 * scale) as usize {
                    assert!(a(bx, by) < 80, "{scale} {t}: the corner {}", a(bx, by));
                }
            }
        }
    }

    /// Task A of 2026-12-11, in numbers: the exact bytes that go to `UpdateLayeredWindow`, blended over a page as the
    /// compositor blends them, look as strong as the design says under the pill, on a plain screen and on one with
    /// advanced colour (HDR, Max's). Before the fix the 20 % glow looked 43 % strong on the HDR screen over #121212
    /// (bytes [46, 26, 28, 51] seen as (68, 63, 112); Max's screenshot: (74, 68, 122)).
    #[test]
    fn the_glow_on_the_screen_is_as_strong_as_designed() {
        use crate::quick_glow::{
            Blend, REACH, ROUND, dwm_over, edge_alpha as design_edge, fade, luminance, ring_colour,
            seen_alpha,
        };
        // The old bytes under the pill (a 20 % #8c84e6, before this fix): right in sRGB, 43 % strong in linear light.
        let (old, dark, violet) = ([46, 26, 28, 51], [18.0; 3], [140.0, 132.0, 230.0]);
        let srgb = seen_alpha(dwm_over(old, dark, Blend::Srgb), dark, violet);
        let linear = seen_alpha(dwm_over(old, dark, Blend::Linear), dark, violet);
        assert!(
            (srgb - 0.2).abs() < 0.005 && (linear - 0.43).abs() < 0.01,
            "{srgb} {linear}"
        );
        let scale = 2.25;
        let mut q = headless_bar(scale);
        let w = q.window.as_ref().expect("a window");
        let shot = w.window().take_snapshot().expect("a snapshot");
        let (sw, sh) = (shot.width() as usize, shot.height() as usize);
        let (bx, by, bw, bh) = (w.get_box_x(), w.get_box_y(), w.get_box_w(), w.get_box_h());
        assert!(
            bw > 400.0 && (bh - 52.0).abs() < 0.5,
            "the pill: {bw} by {bh}"
        );
        for page in [
            [18.0, 18.0, 18.0],
            [244.0, 244.0, 244.0],
            [20.0, 133.0, 122.0],
        ] {
            for blend in [Blend::Srgb, Blend::Linear] {
                q.tone.set(page);
                q.tone.force_blend(Some(blend));
                let bytes = q.screen_bytes(shot.as_bytes(), sw, sh);
                // Nothing of the glow reaches the window's edges.
                assert_eq!(
                    edge_alpha(&straight_rgba(&bytes), sw),
                    0,
                    "{page:?} {blend:?}"
                );
                let edge = design_edge(luminance(page));
                for x in [bx + 40.0, bx + bw * 0.5, bx + bw - 40.0] {
                    let tint = ring_colour(x - bx, bw, ROUND);
                    for down in [1.0, 6.0, 11.0, 16.0] {
                        let (px, py) = ((x * scale) as usize, ((by + bh + down) * scale) as usize);
                        let i = (py * sw + px) * 4;
                        let p = [bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]];
                        let looks = seen_alpha(dwm_over(p, page, blend), page, tint);
                        let d = (py as f32 + 0.5) / scale - (by + bh);
                        let want = edge * fade(d / REACH);
                        assert!(
                            (looks - want).abs() <= 0.015,
                            "{page:?} {blend:?} at {x} and {down} px under the pill: looks {looks}, the design {want}"
                        );
                    }
                }
            }
        }
    }
}
