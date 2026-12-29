//! The downloads popup (docs/downloads-popup-and-import.md; Max, 2026-12-14): a small card under the toolbar's downloads
//! button, in a window of its own over the live page, made and shown as the centered bar's is (`omni_window.rs`: the
//! window's Slint snapshot on a layered window of ours, its motion stepped by the app each 16 ms).
//!
//! - The toast: a download starts (or ends well) and the card shows by itself for [`TOAST_FOR`] with the downloads under
//!   way and those that just ended; it stays while the pointer is over it.
//! - The click on the button opens it as a list (the newest [`MAX_ROWS_OPEN`] downloads and a foot row to the full
//!   page). That is a look: the button's check mark goes. A click anywhere else, or Escape, closes it.
//! - It never takes the keys. Its window is layered at alpha 1 (it holds the clicks of its buttons); what is seen is the
//!   picture window above it.

use std::rc::Rc;
use std::time::{Duration, Instant};

use slint::{ComponentHandle, Model};
use windows_sys::Win32::Foundation::{HWND, POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::{ClientToScreen, CreateRoundRectRgn, SetWindowRgn};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VK_ESCAPE, VK_LBUTTON, VK_RBUTTON,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GWL_EXSTYLE, GetCursorPos, GetWindowLongPtrW, GetWindowRect, LWA_ALPHA, SW_HIDE,
    SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SetLayeredWindowAttributes,
    SetWindowLongPtrW, SetWindowPos, ShowWindow, WS_EX_LAYERED, WS_EX_TOOLWINDOW,
};

use crate::downloads::{self, Item, Status};
use crate::omni_window::{fade, progress, scaled};
use crate::term_glue::hwnd_of_window;
use crate::{Ctl, DownloadItem, DownloadsPopup, shell::WinId, with_win};

/// How long the toast stays, and how long it stays after the pointer left it.
pub const TOAST_FOR: Duration = Duration::from_millis(4000);
const HOVER_GRACE: Duration = Duration::from_millis(1500);
/// A download that ended shows in the toast this long (ms).
const ENDED_SHOWN_MS: i64 = 5000;
pub const IN_FOR: Duration = Duration::from_millis(180);
pub const OUT_FOR: Duration = Duration::from_millis(140);
const STEP: Duration = Duration::from_millis(16);
/// How long after the start the window is made, out of sight.
const MAKE_AFTER: Duration = Duration::from_millis(1100);
/// The card's width, a row's height, the padding, the foot row's extra height (logical px; as `PopupLook`).
const WIDTH: f32 = 380.0;
const ROW_H: f32 = 64.0;
const PAD: f32 = 6.0;
const FOOT_H: f32 = 34.0;
const MAX_ROWS_OPEN: usize = 6;
const MAX_ROWS_TOAST: usize = 3;
/// The gap under the button, the button's height, the room kept at the window's sides.
const GAP: f32 = 6.0;
const BUTTON_H: f32 = 26.0;
const EDGE: f32 = 8.0;
const RADIUS: f32 = 14.0;
const GROW_FROM: f32 = 0.97;
const RISE: f32 = 8.0;

static NEXT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether the window being made is the popup's: born off every screen, inactive, off the taskbar.
pub(crate) fn take_next() -> bool {
    NEXT.swap(false, std::sync::atomic::Ordering::Relaxed)
}

/// What the card shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Closed,
    /// By itself, for a few seconds.
    Toast,
    /// Opened by the button.
    Open,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Motion {
    Still,
    In(Instant),
    Out { since: Instant, from: f32 },
}

/// The card's height (logical px) for `rows` rows (an empty list shows one line) and the foot row.
pub fn height_for(rows: usize, foot: bool) -> f32 {
    PAD * 2.0 + rows.max(1) as f32 * ROW_H + if foot { FOOT_H } else { 0.0 }
}

/// The card's left (logical px, in the window): its right end under the button's, kept [`EDGE`] inside the window.
pub fn left_for(btn_x: f32, btn_w: f32, win_w: f32) -> f32 {
    let right = if btn_w > 0.0 {
        btn_x + btn_w
    } else {
        win_w - EDGE
    };
    (right - WIDTH).min(win_w - WIDTH - EDGE).max(EDGE)
}

/// The places (in `items`, newest first) the toast shows: the downloads under way and those that ended in the last
/// seconds, at most [`MAX_ROWS_TOAST`].
pub fn toast_rows<T: std::borrow::Borrow<Item>>(items: &[T], now_ms: i64) -> Vec<usize> {
    items
        .iter()
        .map(T::borrow)
        .enumerate()
        .filter(|(_, i)| i.status.active() || (i.ended > 0 && now_ms - i.ended <= ENDED_SHOWN_MS))
        .map(|(at, _)| at)
        .take(MAX_ROWS_TOAST)
        .collect()
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

/// The popup's part of the controller.
pub struct DlPop {
    pub(crate) window: Option<DownloadsPopup>,
    pub(crate) hwnd: Option<isize>,
    pixels: Option<isize>,
    born: Instant,
    pub mode: Mode,
    /// On the screen (from its open to the end of its exit).
    pub shown: bool,
    motion: Motion,
    timer: slint::Timer,
    /// How far in it is (0 to 1), as last drawn.
    pub t: f32,
    model: Rc<slint::VecModel<DownloadItem>>,
    /// The toast leaves when this passes (and the pointer is not over it).
    deadline: Option<Instant>,
    /// The counters of `Downloads` as last seen (a change is a toast).
    seen: u64,
    at: Option<(i32, i32)>,
    size: (f32, f32),
    rgn: Option<(i32, i32)>,
    redraw_due: bool,
    /// The button's rectangle on the screen, and whether the left button was down at the last look.
    button: (i32, i32, i32, i32),
    was_down: bool,
    was_esc: bool,
    /// The front tab when the list opened: another front tab closes it.
    front: Option<String>,
    pub steps: u64,
    pub opened: u64,
}

impl DlPop {
    pub fn new() -> Self {
        Self {
            window: None,
            hwnd: None,
            pixels: None,
            born: Instant::now(),
            mode: Mode::Closed,
            shown: false,
            motion: Motion::Still,
            timer: slint::Timer::default(),
            t: 0.0,
            model: Rc::new(slint::VecModel::default()),
            deadline: None,
            seen: 0,
            at: None,
            size: (0.0, 0.0),
            rgn: None,
            redraw_due: false,
            button: (0, 0, 0, 0),
            was_down: false,
            was_esc: false,
            front: None,
            steps: 0,
            opened: 0,
        }
    }

    fn going_out(&self) -> bool {
        matches!(self.motion, Motion::Out { .. })
    }
}

fn wire(w: &DownloadsPopup, win: WinId) {
    let control = |control: fb_web::DownloadControl| {
        move |id: slint::SharedString| {
            with_win(win, move |c| {
                if let Some(id) = crate::row_id(&id) {
                    c.shell.download_control(id, control);
                }
                c.sync();
            })
        }
    };
    w.on_pause(control(fb_web::DownloadControl::Pause));
    w.on_resume(control(fb_web::DownloadControl::Resume));
    w.on_cancel(control(fb_web::DownloadControl::Cancel));
    w.on_open(move |id| {
        with_win(win, move |c| {
            let acts = crate::row_id(&id).map_or(Vec::new(), |id| c.shell.download_open(id));
            c.apply(acts);
        })
    });
    w.on_show(move |id| {
        with_win(win, move |c| {
            let acts = crate::row_id(&id).map_or(Vec::new(), |id| c.shell.download_show(id));
            c.apply(acts);
        })
    });
    w.on_all(move || with_win(win, Ctl::dl_popup_all));
    use slint::winit_030::WinitWindowAccessor;
    use slint::winit_030::winit::event::WindowEvent;
    w.window().on_winit_window_event(move |w, ev| {
        crate::scale_guard::follow(w, ev);
        match ev {
            WindowEvent::RedrawRequested => with_win(win, Ctl::dl_popup_redraw_asked),
            WindowEvent::ScaleFactorChanged { .. } => {
                slint::Timer::single_shot(Duration::ZERO, move || {
                    with_win(win, |c| {
                        c.win.dpop.size = (0.0, 0.0);
                        c.win.dpop.at = None;
                        c.win.dpop.rgn = None;
                        c.place_dl_popup();
                    })
                });
            }
            _ => {}
        }
        slint::winit_030::EventResult::Propagate
    });
}

impl Ctl {
    /// Each turn of the main tick: the window made ahead; a download that began or ended shows the toast; the rows;
    /// the toast's end; a click elsewhere closes the list.
    pub(crate) fn dl_popup_tick(&mut self) {
        if self.win.dpop.window.is_none()
            && self.win.hwnd != 0
            && self.win.dpop.born.elapsed() >= MAKE_AFTER
        {
            self.make_dl_popup();
        }
        self.style_dl_popup();
        // This window's own downloads that started or ended well.
        let toasts = self.shell.toasts();
        if toasts != self.win.dpop.seen {
            self.win.dpop.seen = toasts;
            if self.win.dpop.mode != Mode::Open {
                // Not over a page in full screen: the button's mark tells it later. In F11's it is the only sign.
                if !self.win.full.on {
                    self.dl_popup_toast();
                }
            }
        }
        if self.win.dpop.mode == Mode::Open {
            // The list open is a look: no check mark stays.
            self.shell.downloads_seen();
        }
        if self.win.dpop.mode == Mode::Closed || !self.win.dpop.shown || self.win.dpop.going_out() {
            return;
        }
        self.sync_dl_popup_rows();
        if self.win.dpop.mode == Mode::Toast {
            let over = self
                .win
                .dpop
                .window
                .as_ref()
                .is_some_and(DownloadsPopup::get_hover);
            if over {
                self.win.dpop.deadline = Some(Instant::now() + HOVER_GRACE);
            } else if self.win.dpop.deadline.is_some_and(|d| Instant::now() >= d) {
                self.dl_popup_out();
                return;
            }
        }
        if self.win.dpop.mode == Mode::Open && !self.e2e {
            self.dl_popup_watch_outside();
            // Another front tab (a click in the sidebar, a key) is a click elsewhere too.
            if self.win.dpop.front.as_deref() != self.shell.active() {
                self.dl_popup_out();
                return;
            }
        }
        if self.win.dpop.motion == Motion::Still {
            self.place_dl_popup();
        }
    }

    /// A press of the left button outside the card and its button, or Escape, closes the list.
    fn dl_popup_watch_outside(&mut self) {
        // SAFETY: plain input queries.
        let (down, esc) = unsafe {
            (
                GetAsyncKeyState(i32::from(VK_LBUTTON)) < 0
                    || GetAsyncKeyState(i32::from(VK_RBUTTON)) < 0,
                GetAsyncKeyState(i32::from(VK_ESCAPE)) < 0,
            )
        };
        let pressed = down && !self.win.dpop.was_down;
        let esc_pressed = esc && !self.win.dpop.was_esc;
        self.win.dpop.was_down = down;
        self.win.dpop.was_esc = esc;
        if esc_pressed {
            self.dl_popup_out();
            return;
        }
        if !pressed {
            return;
        }
        self.dl_popup_press_outside();
    }

    /// A press of a mouse button now: it closes the list unless it is on the card or on the button (the button's own
    /// click opens and closes it). Also called for a press the main window itself gets (its sidebar and rows), which
    /// does not depend on polling the mouse.
    pub(crate) fn dl_popup_press_outside(&mut self) {
        if self.win.dpop.mode != Mode::Open || self.e2e {
            return;
        }
        let Some(h) = self.win.dpop.hwnd else {
            return;
        };
        let mut p = POINT { x: 0, y: 0 };
        let mut r = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        // SAFETY: plain queries on the cursor and our own window.
        unsafe {
            GetCursorPos(&raw mut p);
            GetWindowRect(h as HWND, &raw mut r);
        }
        let inside = |l: i32, t: i32, rr: i32, b: i32| p.x >= l && p.x < rr && p.y >= t && p.y < b;
        let (bx, by, bw, bh) = self.win.dpop.button;
        if !inside(r.left, r.top, r.right, r.bottom) && !inside(bx, by, bx + bw, by + bh) {
            self.dl_popup_out();
        }
    }

    fn make_dl_popup(&mut self) -> bool {
        if self.win.dpop.window.is_some() {
            return true;
        }
        crate::set_window_owner(self.win.hwnd);
        NEXT.store(true, std::sync::atomic::Ordering::Relaxed);
        let made = DownloadsPopup::new();
        NEXT.store(false, std::sync::atomic::Ordering::Relaxed);
        let w = match made {
            Ok(w) => w,
            Err(e) => {
                log::warn!("the downloads popup's window: {e}");
                return false;
            }
        };
        wire(&w, self.win_id);
        w.set_rows(slint::ModelRc::from(self.win.dpop.model.clone()));
        if let Some(app) = self.win.app.upgrade() {
            crate::look::join(&w, &app);
        }
        if let Err(e) = w.show() {
            log::warn!("the downloads popup could not be made ahead: {e}");
        }
        self.win.dpop.window = Some(w);
        self.style_dl_popup();
        true
    }

    /// Once winit made its HWND: layered, off the taskbar, hidden.
    fn style_dl_popup(&mut self) {
        if self.win.dpop.hwnd.is_some() {
            return;
        }
        let Some(h) = self
            .win
            .dpop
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
        self.win.dpop.pixels =
            fb_win::layered::create_overlay(crate::quick_window::PIXELS_CLASS, h, (x, y, 1, 1))
                .map(|p| p as isize);
        if self.win.dpop.pixels.is_none() {
            log::warn!("the downloads popup's picture window could not be made");
        }
        self.win.dpop.hwnd = Some(h);
    }

    /// A download began or ended and the list is not open: the toast shows (or its time starts again).
    fn dl_popup_toast(&mut self) {
        self.win.dpop.deadline = Some(Instant::now() + TOAST_FOR);
        if self.win.dpop.mode == Mode::Toast && self.win.dpop.shown && !self.win.dpop.going_out() {
            return;
        }
        self.begin_dl_popup(Mode::Toast);
    }

    /// The button's click: the list opens, or closes when it is open.
    pub(crate) fn dl_popup_click(&mut self) {
        if self.win.dpop.mode == Mode::Open && !self.win.dpop.going_out() {
            self.dl_popup_out();
            return;
        }
        self.shell.downloads_seen();
        if self.win.dpop.mode == Mode::Toast && self.win.dpop.shown && !self.win.dpop.going_out() {
            // The toast grows into the list.
            self.win.dpop.mode = Mode::Open;
            self.win.dpop.deadline = None;
            self.win.dpop.was_down = true;
            self.win.dpop.front = self.shell.active().map(str::to_owned);
            self.sync_dl_popup_rows();
            self.place_dl_popup();
            self.present_dl_popup();
            return;
        }
        self.begin_dl_popup(Mode::Open);
    }

    /// The foot row: the full list opens as a tab and the card goes.
    pub(crate) fn dl_popup_all(&mut self) {
        self.dl_popup_gone();
        let acts = self.shell.toggle_downloads();
        self.apply(acts);
    }

    /// Opens the card in `mode`: its rows, its place, its first frame, then its entrance.
    fn begin_dl_popup(&mut self, mode: Mode) {
        let win = self.win_id;
        let Some(app) = self.win.app.upgrade() else {
            return;
        };
        if self.win.dpop.window.is_none() {
            self.make_dl_popup();
        }
        self.style_dl_popup();
        if self.win.dpop.hwnd.is_none() {
            // The window is not ready (a download in the first second): the next tick tries again.
            self.win.dpop.seen = 0;
            return;
        }
        let moves = !app.global::<crate::Motion>().get_reduce();
        if let Some(w) = self.win.dpop.window.as_ref() {
            crate::look::join(w, &app);
        }
        self.win.dpop.timer.stop();
        self.win.dpop.mode = mode;
        self.win.dpop.opened += 1;
        self.win.dpop.was_down = true;
        self.win.dpop.was_esc = true;
        self.win.dpop.front = self.shell.active().map(str::to_owned);
        self.win.dpop.motion = Motion::Still;
        self.win.dpop.t = if moves { 0.0 } else { 1.0 };
        self.win.dpop.size = (0.0, 0.0);
        self.sync_dl_popup_rows();
        if mode == Mode::Toast && self.win.dpop.model.row_count() == 0 {
            self.win.dpop.mode = Mode::Closed;
            return;
        }
        self.place_dl_popup();
        self.show_dl_popup();
        self.present_dl_popup();
        if moves {
            let now = Instant::now();
            self.win.dpop.motion = Motion::In(now);
            self.win.dpop.steps = 0;
            self.win
                .dpop
                .timer
                .start(slint::TimerMode::Repeated, STEP, move || {
                    with_win(win, Ctl::dl_popup_step)
                });
        }
    }

    /// The rows the mode shows, given to the window (a row set in place keeps its bar gliding).
    fn sync_dl_popup_rows(&mut self) {
        let d = self.shell.downloads();
        let items: Vec<&downloads::Item> = d.items_for(self.shell.downloads_here()).collect();
        let now = now_ms();
        let picked: Vec<usize> = match self.win.dpop.mode {
            Mode::Toast => toast_rows(&items, now),
            _ => (0..items.len().min(MAX_ROWS_OPEN)).collect(),
        };
        let rows: Vec<DownloadItem> = picked
            .iter()
            .map(|&at| {
                let i = items[at];
                DownloadItem {
                    id: i.id.to_string().as_str().into(),
                    file: i.file().as_str().into(),
                    kind: crate::page_look::file_kind(&i.file()).into(),
                    status: if d.is_gone(i.id) {
                        downloads::GONE_TEXT.into()
                    } else {
                        downloads::popup_text(i).as_str().into()
                    },
                    fraction: i.fraction().unwrap_or(-1.0),
                    state: match i.status {
                        Status::Running => "running",
                        Status::Paused => "paused",
                        Status::Done if !d.is_gone(i.id) => "done",
                        _ => "ended",
                    }
                    .into(),
                    failed: matches!(i.status, Status::Failed(_)),
                }
            })
            .collect();
        let n = rows.len();
        crate::set_rows(&self.win.dpop.model, rows, |a, b| a.id == b.id);
        if let Some(w) = self.win.dpop.window.as_ref() {
            w.set_show_foot(self.win.dpop.mode == Mode::Open);
        }
        if self.win.dpop.mode == Mode::Toast
            && n == 0
            && self.win.dpop.shown
            && !self.win.dpop.going_out()
        {
            self.dl_popup_out();
        }
    }

    /// Sizes and places the window under the button, set only on a change. Sizes are in the window's own scale.
    pub(crate) fn place_dl_popup(&mut self) {
        let (Some(app), Some(h)) = (self.win.app.upgrade(), self.win.dpop.hwnd) else {
            return;
        };
        let Some(w) = self.win.dpop.window.as_ref() else {
            return;
        };
        let main_scale = app.window().scale_factor().max(0.1);
        let scale = w.window().scale_factor().max(0.1);
        let win_w = app.window().size().width as f32 / main_scale;
        let (bx, by, bw) = (
            app.get_dl_anchor_x(),
            app.get_dl_anchor_y(),
            app.get_dl_anchor_w(),
        );
        let height = height_for(
            self.win.dpop.model.row_count(),
            self.win.dpop.mode == Mode::Open,
        );
        // The foot dock holds Downloads (2026-12-17): its tile is at the window's foot, so the card stands above it (in
        // the rail, beside it, its foot at the tile's).
        let in_dock = app.get_dl_in_dock();
        let rail = app.get_collapsed();
        let (left, top, button_h) = if self.win.full.wide {
            // Its button is hidden: the window's top right corner.
            (left_for(win_w, 0.0, win_w), EDGE, 0.0)
        } else if in_dock && rail {
            (bx + bw + GAP, (by + bw - height).max(EDGE), bw)
        } else if in_dock {
            let l = (bx + bw / 2.0 - WIDTH / 2.0).clamp(EDGE, (win_w - WIDTH - EDGE).max(EDGE));
            (l, (by - height - GAP).max(EDGE), bw)
        } else {
            (
                left_for(bx, bw, win_w),
                if bw > 0.0 { by + BUTTON_H + GAP } else { 40.0 },
                BUTTON_H,
            )
        };
        let (left, top) = (left.round(), top.round());
        let size = (WIDTH, height);
        if size != self.win.dpop.size {
            self.win.dpop.size = size;
            w.window()
                .set_size(slint::WindowSize::Logical(slint::LogicalSize::new(
                    WIDTH, height,
                )));
        }
        let (px_w, px_h) = (
            (WIDTH * scale).round() as i32,
            (height * scale).round() as i32,
        );
        let mut origin = POINT { x: 0, y: 0 };
        // SAFETY: a plain query on our own window.
        unsafe { ClientToScreen(self.win.hwnd as HWND, &raw mut origin) };
        let at = (
            origin.x + (left * main_scale) as i32,
            origin.y + (top * main_scale) as i32,
        );
        self.win.dpop.button = (
            origin.x + (bx * main_scale) as i32,
            origin.y + (by * main_scale) as i32,
            (bw * main_scale) as i32,
            (button_h * main_scale) as i32,
        );
        if self.win.dpop.at != Some(at) {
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
            self.win.dpop.at = Some(at);
        }
        if self.win.dpop.rgn != Some((px_w, px_h)) {
            self.win.dpop.rgn = Some((px_w, px_h));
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
    }

    /// The window's snapshot, faded to the look and let down as it comes in, on the picture window.
    pub(crate) fn present_dl_popup(&mut self) -> bool {
        self.win.dpop.redraw_due = false;
        let (Some(app), Some(w), Some(pixels), Some(at)) = (
            self.win.app.upgrade(),
            self.win.dpop.window.as_ref(),
            self.win.dpop.pixels,
            self.win.dpop.at,
        ) else {
            return false;
        };
        let Ok(shot) = w.window().take_snapshot() else {
            return false;
        };
        let px = crate::quick_window::premultiplied_bgra(shot.as_bytes());
        let (pw, ph) = (shot.width() as i32, shot.height() as i32);
        let scale = app.window().scale_factor().max(0.1);
        let k = GROW_FROM + (1.0 - GROW_FROM) * self.win.dpop.t;
        let (nw, nh) = (
            ((pw as f32) * k).round() as i32,
            ((ph as f32) * k).round() as i32,
        );
        let mut px = if nw == pw {
            px
        } else {
            scaled(&px, (pw, ph), (nw, nh))
        };
        fade(&mut px, self.win.dpop.t);
        let rise = (RISE * scale * (1.0 - self.win.dpop.t)).round() as i32;
        // Right ends stay under the button: it grows from its right edge.
        let x = at.0 + (pw - nw);
        fb_win::layered::put_pixels(pixels, POINT { x, y: at.1 - rise }, nw, nh, &px).is_ok()
    }

    fn dl_popup_redraw_asked(&mut self) {
        let win = self.win_id;
        if !self.win.dpop.shown || self.win.dpop.redraw_due || self.win.dpop.motion != Motion::Still
        {
            return;
        }
        self.win.dpop.redraw_due = true;
        slint::Timer::single_shot(Duration::ZERO, move || {
            with_win(win, |c| {
                if c.win.dpop.shown {
                    c.present_dl_popup();
                }
            })
        });
    }

    fn show_dl_popup(&mut self) {
        let Some(h) = self.win.dpop.hwnd else {
            return;
        };
        // SAFETY: our own windows, shown without activation (the picture window is owned by the card's: above it).
        unsafe {
            ShowWindow(h as HWND, SW_SHOWNOACTIVATE);
            if let Some(p) = self.win.dpop.pixels {
                ShowWindow(p as HWND, SW_SHOWNOACTIVATE);
            }
        }
        self.win.dpop.shown = true;
    }

    fn dl_popup_step(&mut self) {
        let now = Instant::now();
        self.win.dpop.steps += 1;
        match self.win.dpop.motion {
            Motion::Still => self.win.dpop.timer.stop(),
            Motion::In(since) => {
                let t = progress(now.saturating_duration_since(since), IN_FOR);
                self.win.dpop.t = t;
                self.place_dl_popup();
                self.present_dl_popup();
                if t >= 1.0 {
                    self.win.dpop.motion = Motion::Still;
                    self.win.dpop.timer.stop();
                    self.write_state();
                }
            }
            Motion::Out { since, from } => {
                let p = progress(now.saturating_duration_since(since), OUT_FOR);
                self.win.dpop.t = from * (1.0 - p);
                self.place_dl_popup();
                self.present_dl_popup();
                if p >= 1.0 {
                    self.dl_popup_gone();
                }
            }
        }
    }

    /// The card leaves by its motion (at once without one).
    pub(crate) fn dl_popup_out(&mut self) {
        let win = self.win_id;
        if self.win.dpop.going_out() || !self.win.dpop.shown {
            return;
        }
        let moves = self
            .win
            .app
            .upgrade()
            .is_some_and(|app| !app.global::<crate::Motion>().get_reduce());
        if !moves {
            self.dl_popup_gone();
            return;
        }
        self.win.dpop.motion = Motion::Out {
            since: Instant::now(),
            from: self.win.dpop.t,
        };
        self.win
            .dpop
            .timer
            .start(slint::TimerMode::Repeated, STEP, move || {
                with_win(win, Ctl::dl_popup_step)
            });
        self.dl_popup_step();
    }

    /// The exit is over (or there is none): the card hides.
    pub(crate) fn dl_popup_gone(&mut self) {
        self.win.dpop.motion = Motion::Still;
        self.win.dpop.timer.stop();
        if let Some(h) = self.win.dpop.hwnd
            && self.win.dpop.shown
        {
            // SAFETY: our own windows.
            unsafe {
                if let Some(p) = self.win.dpop.pixels {
                    ShowWindow(p as HWND, SW_HIDE);
                }
                ShowWindow(h as HWND, SW_HIDE);
            }
        }
        self.win.dpop.shown = false;
        self.win.dpop.t = 0.0;
        self.win.dpop.mode = Mode::Closed;
        self.win.dpop.deadline = None;
        self.write_state();
    }

    /// The e2e's facts about the card.
    pub(crate) fn dl_popup_json(&self) -> serde_json::Value {
        let rows: Vec<serde_json::Value> = self
            .win
            .dpop
            .model
            .iter()
            .map(|r| {
                serde_json::json!({
                    "id": r.id.as_str(),
                    "file": r.file.as_str(),
                    "status": r.status.as_str(),
                    "state": r.state.as_str(),
                    "fraction": r.fraction,
                })
            })
            .collect();
        serde_json::json!({
            "made": self.win.dpop.window.is_some(),
            "mode": format!("{:?}", self.win.dpop.mode).to_lowercase(),
            "shown": self.win.dpop.shown,
            "t": self.win.dpop.t,
            "foot": self.win.dpop.window.as_ref().map(DownloadsPopup::get_show_foot),
            "size": [self.win.dpop.size.0, self.win.dpop.size.1],
            "at": self.win.dpop.at,
            "rows": rows,
            "hover": self.win.dpop.window.as_ref().map(DownloadsPopup::get_hover),
            "deadline_ms": self.win.dpop.deadline.map(|d| d.saturating_duration_since(Instant::now()).as_millis() as u64),
            "seen": self.win.dpop.seen,
            "steps": self.win.dpop.steps,
            "opened": self.win.dpop.opened,
            "done_mark": self.shell.downloads().mark(self.shell.downloads_here()).done,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_card_grows_with_its_rows_and_the_foot() {
        assert_eq!(height_for(0, false), PAD * 2.0 + ROW_H);
        assert_eq!(height_for(1, false), 12.0 + 64.0);
        assert_eq!(height_for(3, true), 12.0 + 192.0 + FOOT_H);
    }

    #[test]
    fn the_card_hangs_from_the_buttons_right_end_and_stays_in_the_window() {
        // Button 100 px wide ending at 1000: the card's right end is the button's.
        assert_eq!(left_for(900.0, 100.0, 1400.0), 1000.0 - WIDTH);
        // Near the window's right edge: kept EDGE inside.
        assert_eq!(left_for(1390.0, 40.0, 1400.0), 1400.0 - WIDTH - EDGE);
        // A narrow window: kept at the left edge.
        assert_eq!(left_for(100.0, 30.0, 300.0), EDGE);
        // No button (unpinned): the window's right end.
        assert_eq!(left_for(0.0, 0.0, 1400.0), 1400.0 - EDGE - WIDTH);
    }

    #[test]
    fn the_toast_shows_what_runs_and_what_just_ended() {
        fn item(status: Status, ended: i64) -> Item {
            let mut d = downloads::Downloads::new(Some(std::path::PathBuf::from(r"C:\dl")));
            d.begin(1, ("u", "a"), false, 1, |_| false);
            let mut i = d.items()[0].clone();
            i.status = status;
            i.ended = ended;
            i
        }
        let now = 100_000;
        let items = [
            item(Status::Running, 0),
            item(Status::Done, now - 1000),
            item(Status::Done, now - 60_000),
            item(Status::Paused, 0),
            item(Status::Running, 0),
            item(Status::Running, 0),
        ];
        // The old one is out; at most three.
        assert_eq!(toast_rows(&items, now), vec![0, 1, 3]);
        assert_eq!(toast_rows(&items[2..3], now), Vec::<usize>::new());
    }
}
