//! The terminal panel in the window (plan PR 8): Ctrl+` and the panel's buttons, the dock (right, bottom, left, or
//! its own window), the splitter, and the frames. The controller's side; the tabs and the painter are `term.rs`,
//! the maths `dock.rs`.
//!
//! Nothing is made before the first open: no panel, no painter, no shell, no timer. The dock's place and sizes
//! are read from `settings.json` at start (a small capped file) and written back when they change.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use slint::{ComponentHandle, Model};

use crate::dock::{self, Dock, Mode, Place, Side};
use crate::settings_file::{self, Settings};
use crate::term::{Panel, PointerKind};
use crate::{AppWindow, Ctl, TermTabItem, TermWindow, with_ctl};
use fb_term::mouse_report::{MouseButton, MouseMods};

/// How often the panel looks for output while it is open.
const TICK: Duration = Duration::from_millis(16);
/// How often it looks while hidden, with nothing due: only for shells that ended (`exit`), so a hidden panel costs
/// next to nothing.
const IDLE_TICK: Duration = Duration::from_millis(500);
/// A dock change is written this long after the last one (a splitter drag writes once, at its end).
const SETTINGS_DELAY: Duration = Duration::from_millis(400);
/// The longest a quit waits for the shells to end.
pub const TERM_CLOSE_WITHIN: Duration = Duration::from_secs(2);
/// The e2e state is written at most this often for terminal output alone.
const STATE_GAP: Duration = Duration::from_millis(100);

/// What the panel's own window is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WinKind {
    /// The detached terminal: a framed top-level window of its own.
    Detached,
    /// The floating panel of overlay mode (PR 26): borderless, placed over the page area's edge.
    Overlay,
}

/// The terminal's part of the controller.
pub struct TermUi {
    pub panel: Option<Panel>,
    pub dock: Dock,
    pub window: Option<TermWindow>,
    /// What `window` is for (None with no window).
    pub kind: Option<WinKind>,
    /// The floating panel's splitter drag: where it was pressed (screen device px) and the size then.
    overlay_split: Option<(f32, f32, f32)>,
    /// The floating panel's window shows (it steps aside under a menu, PR 26).
    pub overlay_shown: bool,
    /// The floating panel's window box as last placed (screen device px: x, y, w, h).
    overlay_at: Option<(i32, i32, i32, i32)>,
    timer: Option<slint::Timer>,
    /// A splitter drag: where it was pressed (logical, window) and the size then.
    split: Option<(f32, f32, f32)>,
    tabs_model: Rc<slint::VecModel<TermTabItem>>,
    settings_file: PathBuf,
    settings_due: Option<Instant>,
    last_state: Option<Instant>,
    /// A change the e2e state has not been written for yet.
    state_owed: bool,
    /// The detached window got its styles (see `style_term_window`).
    window_styled: bool,
    /// The frame painted last goes to the detached window (true) or the docked panel.
    painted_detached: Option<bool>,
    /// The browsing helper (PR 18): started at the first open.
    pub helper: crate::helper_host::Host,
    /// The floating window could not be made in this run (PR 26 review): the panel fits for now, but the person's
    /// choice (Overlay) is what `settings.json` keeps. Cleared by their next choice of layout.
    float_failed: bool,
}

impl TermUi {
    pub fn new(profile: &Path) -> Self {
        let settings_file = profile.join(fb_win::names::SETTINGS_FILE);
        let dock = read_settings(&settings_file);
        Self {
            panel: None,
            dock,
            window: None,
            kind: None,
            overlay_split: None,
            overlay_shown: false,
            overlay_at: None,
            timer: None,
            split: None,
            tabs_model: Rc::new(slint::VecModel::default()),
            settings_file,
            settings_due: None,
            last_state: None,
            state_owed: false,
            window_styled: false,
            painted_detached: None,
            helper: crate::helper_host::Host::new(profile),
            float_failed: false,
        }
    }

    /// The window the panel needs now: none while hidden or fitted, the detached one, or the floating one.
    fn wanted_window(&self) -> Option<WinKind> {
        if !self.dock.open {
            return None;
        }
        match self.dock.place {
            Place::Detached => Some(WinKind::Detached),
            Place::Docked(_) if self.dock.mode == Mode::Overlay => Some(WinKind::Overlay),
            Place::Docked(_) => None,
        }
    }

    /// The panel's window is the floating one.
    pub fn floating(&self) -> bool {
        self.kind == Some(WinKind::Overlay)
    }
}

/// The dock as `settings.json` keeps it: as it stands, but with Overlay kept as the layout when the floating window
/// only failed in this run (`float_failed`), so a failure does not rewrite the person's choice.
pub fn saved_dock(d: &Dock, float_failed: bool) -> serde_json::Value {
    let mut v = d.to_json();
    if float_failed && d.mode == Mode::Fit {
        v["layout"] = serde_json::Value::from(Mode::Overlay.word());
    }
    v
}

/// The floating panel's box over the page's view `page` (device px in the main window's client area) at `scale`:
/// the dock's overlay box, in device px, kept inside the page. None when nothing floats or nothing is left.
pub fn overlay_client_box(
    d: &Dock,
    page: (i32, i32, i32, i32),
    scale: f32,
) -> Option<(i32, i32, i32, i32)> {
    let s = scale.max(0.1);
    let (px, py, pw, ph) = page;
    let area = dock::Rect::new(
        px as f32 / s,
        py as f32 / s,
        pw.max(0) as f32 / s,
        ph.max(0) as f32 / s,
    );
    let b = d.overlay_box(area)?;
    let x0 = ((b.x * s).round() as i32).max(px);
    let y0 = ((b.y * s).round() as i32).max(py);
    let x1 = (((b.x + b.w) * s).round() as i32).min(px + pw);
    let y1 = (((b.y + b.h) * s).round() as i32).min(py + ph);
    (x1 > x0 && y1 > y0).then_some((x0, y0, x1 - x0, y1 - y0))
}

/// Whether the floating panel steps aside (hides) now: a Slint overlay floats over the page (a menu, the centered
/// bar, a dialog: they are drawn in the main window, under any window it owns), or an extension's popup (a view
/// above the page) reaches into the panel's box (`None`: its box is not known yet, so it may).
pub fn overlay_steps_aside(
    floating_overlay: bool,
    popup: Option<Option<[i32; 4]>>,
    panel: (i32, i32, i32, i32),
) -> bool {
    if floating_overlay {
        return true;
    }
    match popup {
        None => false,
        Some(None) => true,
        Some(Some([x, y, w, h])) => fb_win::window_park::rects_overlap(
            (x, y, x + w, y + h),
            (panel.0, panel.1, panel.0 + panel.2, panel.1 + panel.3),
        ),
    }
}

/// The box an open toolbar popup takes in the main window's client area (device px, `[x, y, w, h]`), from the
/// shell's placed box (`Shell::popup_shown`) and the frame drawn round it (`margin`, from
/// `fb_win::popup_look::geometry`). `None` while the popup is not placed yet.
pub fn popup_cover(shown: Option<fb_web::url::PhysRect>, margin: i32) -> Option<[i32; 4]> {
    let m = margin.max(0);
    shown.map(|r| [r.x - m, r.y - m, r.w + 2 * m, r.h + 2 * m])
}

/// The floating panel's window styles (PR 26): no caption, no frame, square corners, a tool window (never on the
/// taskbar or in Alt+Tab). Asked again at each placement, since the window's toolkit may set its own styles again.
fn style_overlay(hwnd: isize) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GWL_STYLE, GetWindowLongPtrW, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE,
        SWP_NOSIZE, SWP_NOZORDER, SetWindowLongPtrW, SetWindowPos, WS_EX_APPWINDOW,
        WS_EX_TOOLWINDOW,
    };
    let h = hwnd as *mut core::ffi::c_void;
    // SAFETY: plain window-manager calls on our own live window, from its thread; a stale handle just fails.
    unsafe {
        let style = GetWindowLongPtrW(h, GWL_STYLE) as u32;
        let ex = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32;
        let want = overlay_style(style);
        let want_ex = (ex | WS_EX_TOOLWINDOW) & !WS_EX_APPWINDOW;
        if want == style && want_ex == ex {
            return;
        }
        SetWindowLongPtrW(h, GWL_STYLE, want as isize);
        SetWindowLongPtrW(h, GWL_EXSTYLE, want_ex as isize);
        SetWindowPos(
            h,
            std::ptr::null_mut(),
            0,
            0,
            0,
            0,
            SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
    fb_win::dwm::set_corners_rounded(hwnd, false);
}

/// Pure: a floating panel's window style from what the window has: no caption, sizing frame, system menu or
/// minimise and maximise boxes.
pub fn overlay_style(style: u32) -> u32 {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        WS_CAPTION, WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_SYSMENU, WS_THICKFRAME,
    };
    style & !(WS_CAPTION | WS_THICKFRAME | WS_SYSMENU | WS_MINIMIZEBOX | WS_MAXIMIZEBOX)
}

/// For the e2e: the system's hit test at the middle of `hwnd`'s box lands in `hwnd` (no window of ours over it).
fn hits_middle(hwnd: isize) -> bool {
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::UI::WindowsAndMessaging::{GA_ROOT, GetAncestor, WindowFromPoint};
    let Some((l, t, r, b)) = window_rect(hwnd) else {
        return false;
    };
    let mid = POINT {
        x: l + (r - l) / 2,
        y: t + (b - t) / 2,
    };
    // SAFETY: plain queries; no handle is kept.
    unsafe {
        let at = WindowFromPoint(mid);
        !at.is_null() && GetAncestor(at, GA_ROOT) as isize == hwnd
    }
}

/// For the e2e: `top` comes before `other` in the z-order (walked down from `top`).
fn is_above(top: isize, other: isize) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GW_HWNDNEXT, GetWindow};
    let mut h = top as *mut core::ffi::c_void;
    for _ in 0..100_000 {
        // SAFETY: a plain z-order walk; no handle is kept.
        h = unsafe { GetWindow(h, GW_HWNDNEXT) };
        if h.is_null() {
            return false;
        }
        if h as isize == other {
            return true;
        }
    }
    false
}

/// A window's box on the screen (device px: left, top, right, bottom).
fn window_rect(hwnd: isize) -> Option<(i32, i32, i32, i32)> {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowRect;
    let mut r = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    // SAFETY: a read of our own window's box into a RECT that lives for the call; a stale handle fails.
    let ok = unsafe { GetWindowRect(hwnd as *mut _, &raw mut r) } != 0;
    ok.then_some((r.left, r.top, r.right, r.bottom))
}

/// The main window's client area's corner on the screen (device px).
fn client_origin(hwnd: isize) -> Option<(i32, i32)> {
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
    let mut p = POINT { x: 0, y: 0 };
    // SAFETY: our own window and a POINT that lives for the call; a stale handle fails.
    (unsafe { ClientToScreen(hwnd as *mut _, &raw mut p) } != 0).then_some((p.x, p.y))
}

/// The dock as `settings.json` holds it (its `terminal` object); the default when the file is missing, too big or
/// broken (such a file is left as it is: never deleted, never written over).
fn read_settings(file: &Path) -> Dock {
    let s = settings_file::read(file);
    if let Settings::Unreadable(why) = &s {
        log::warn!("settings: {why}");
    }
    Dock::from_json(&s.get("terminal"))
}

/// The window's HWND, for a window that has one.
fn hwnd_of_window(w: &slint::Window) -> Option<isize> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use slint::winit_030::WinitWindowAccessor;
    w.with_winit_window(|w| match w.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(h.hwnd.get()),
        _ => None,
    })
    .flatten()
}

impl Ctl {
    /// The settings page's "Let Claude act in pages" switch (PR 24): flipped, saved, and in force at once.
    pub(crate) fn toggle_helper_actions(&mut self) {
        let on = !self.term.helper.actions();
        self.term.helper.set_actions(on);
        self.sync();
    }

    /// The settings page's "Show when Claude works in a page" switch (PR 25): flipped, saved, in force at once (off
    /// takes a glow that shows away now).
    pub(crate) fn toggle_helper_glow(&mut self) {
        let on = !self.term.helper.show_glow;
        self.term.helper.set_show_glow(on);
        self.glow_kick();
        self.sync();
    }

    /// Ctrl+`: the panel opens (made at the first open, with one tab), or hides.
    pub(crate) fn toggle_terminal(&mut self) {
        if self.term.panel.is_some() && self.term.dock.open {
            self.hide_terminal();
        } else {
            self.show_terminal();
        }
    }

    fn show_terminal(&mut self) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        if self.term.panel.is_none() {
            let t0 = Instant::now();
            // The helper first: the first shell gets its environment.
            self.term.helper.start();
            let mut panel = Panel::new(app.window().scale_factor(), self.e2e);
            if let Err(e) = panel.new_tab() {
                log::warn!("the terminal: {e}");
            }
            self.term.panel = Some(panel);
            log::info!("the terminal panel was made in {:?}", t0.elapsed());
            let timer = slint::Timer::default();
            timer.start(slint::TimerMode::Repeated, TICK, || {
                with_ctl(Ctl::term_tick);
            });
            self.term.timer = Some(timer);
            app.set_term_tabs(slint::ModelRc::from(Rc::clone(&self.term.tabs_model)));
        } else if self.term.panel.as_ref().is_some_and(|p| p.tabs.is_empty())
            && let Some(p) = self.term.panel.as_mut()
            && let Err(e) = p.new_tab()
        {
            log::warn!("the terminal: {e}");
        }
        let place = self.term.dock.place;
        self.term.dock.move_to(place);
        self.place_terminal();
        self.focus_terminal();
        self.set_tick_rate();
    }

    /// The timer runs fast while the panel shows or something is due (a settings write, the e2e state, the
    /// detached window's styles), else slowly.
    fn set_tick_rate(&self) {
        let Some(timer) = self.term.timer.as_ref() else {
            return;
        };
        let fast = self.term.dock.open
            || self.term.settings_due.is_some()
            || self.term.state_owed
            || (self.term.window.is_some() && !self.term.window_styled);
        let want = if fast { TICK } else { IDLE_TICK };
        if timer.interval() != want {
            timer.set_interval(want);
            // The e2e sees the rate (`tick_ms`).
            self.write_state();
        }
    }

    fn hide_terminal(&mut self) {
        self.term.dock.open = false;
        self.place_terminal();
        // The page takes the keys back.
        self.apply(vec![crate::shell::UiAct::FocusPage]);
    }

    /// The panel's dock buttons: 0 right, 1 bottom, 2 left, 3 detach (or, when detached, dock again).
    pub(crate) fn term_dock(&mut self, which: i32) {
        let place = match which {
            0 => Place::Docked(Side::Right),
            1 => Place::Docked(Side::Bottom),
            2 => Place::Docked(Side::Left),
            _ if self.term.dock.place == Place::Detached => Place::Docked(self.term.dock.last_side),
            _ => Place::Detached,
        };
        self.term.dock.move_to(place);
        self.settings_changed();
        self.place_terminal();
        self.focus_terminal();
    }

    /// The header's Overlay chip (PR 26): a docked panel floats over the page, or fits beside it again.
    pub(crate) fn term_toggle_overlay(&mut self) {
        let mode = match self.term.dock.mode {
            Mode::Fit => Mode::Overlay,
            Mode::Overlay => Mode::Fit,
        };
        self.term_set_layout(mode);
    }

    /// Sets the docked panel's layout mode: saved, and in force at once. A detached panel keeps its window (the
    /// mode is kept for its next dock).
    pub(crate) fn term_set_layout(&mut self, mode: Mode) {
        if self.term.dock.mode == mode {
            // Fit chosen while the panel only fits for a failed floating window: the choice is saved now.
            if std::mem::take(&mut self.term.float_failed) {
                self.settings_changed();
            }
            return;
        }
        self.term.dock.mode = mode;
        self.term.float_failed = false;
        self.settings_changed();
        self.place_terminal();
        self.focus_terminal();
    }

    /// The panel's own window was closed by the system (its X, Alt+F4): a detached panel docks again, hidden (spec
    /// section 11); a floating one only hides, as Ctrl+` does.
    pub(crate) fn term_window_closed(&mut self) {
        if self.term.floating() {
            self.hide_terminal();
            return;
        }
        self.term.dock.detached_closed();
        self.settings_changed();
        self.place_terminal();
    }

    /// Puts the panel where the dock says: the window's boxes, the detached or floating window made or let go.
    pub(crate) fn place_terminal(&mut self) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let want = self.term.wanted_window();
        if self.term.kind != want {
            if let Some(w) = self.term.window.take() {
                if self.term.kind == Some(WinKind::Detached) {
                    self.save_detached_size(&w);
                }
                let _ = w.hide();
            }
            self.term.kind = None;
            self.term.overlay_shown = false;
            self.term.overlay_at = None;
            self.term.overlay_split = None;
            if let Some(kind) = want {
                // The hidden docked body lets go of the main window's focus: its keys are the browser's again.
                app.invoke_blur_address();
                self.open_term_window(kind);
            }
        }
        let detached = self.term.kind == Some(WinKind::Detached);
        let side = self.term.dock.docked_side();
        app.set_term_open(self.term.dock.open);
        app.set_term_docked(side.is_some());
        app.set_term_overlay(self.term.dock.mode == Mode::Overlay);
        let index = match (self.term.dock.edge_side(), detached) {
            (Some(s), _) => s.index(),
            (None, true) => 3,
            (None, false) => self.term.dock.last_side.index(),
        };
        app.set_term_side(index);
        if self.term.floating()
            && let Some(w) = self.term.window.as_ref()
        {
            w.set_place(index);
        }
        self.layout_terminal();
        if let Some(p) = self.term.panel.as_ref()
            && let Some(t) = p.active_tab()
        {
            t.mark_dirty();
        }
        self.term.painted_detached = None;
        self.write_state();
    }

    /// Shares the content area between the page and a docked panel (`dock::layout`).
    pub(crate) fn layout_terminal(&mut self) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let area = dock::Rect::new(0.0, 0.0, app.get_content_w(), app.get_content_h());
        let l = self.term.dock.layout(area);
        app.set_page_box_x(l.page.x);
        app.set_page_box_y(l.page.y);
        app.set_page_box_w(l.page.w);
        app.set_page_box_h(l.page.h);
        let p = l.panel.unwrap_or_default();
        app.set_panel_box_x(p.x);
        app.set_panel_box_y(p.y);
        app.set_panel_box_w(p.w);
        app.set_panel_box_h(p.h);
        let s = l.splitter.unwrap_or_default();
        app.set_split_box_x(s.x);
        app.set_split_box_y(s.y);
        app.set_split_box_w(s.w);
        app.set_split_box_h(s.h);
        self.place_overlay();
    }

    /// An open toolbar popup as the floating panel steps aside for it: None with no popup open, else its placed box
    /// in the client area with its frame (`popup_cover`; not the view window's own region), None while not placed.
    fn overlay_popup(&self, app: &AppWindow) -> Option<Option<[i32; 4]>> {
        let margin = fb_win::popup_look::geometry(app.window().scale_factor()).1;
        self.shell
            .ext_popup_open()
            .then(|| popup_cover(self.shell.popup_shown(), margin))
    }

    /// The floating panel's window while it floats and shows (the guard and the still's cover go just under it).
    pub(crate) fn overlay_hwnd(&self) -> Option<isize> {
        if !self.term.floating() || !self.term.overlay_shown {
            return None;
        }
        self.term
            .window
            .as_ref()
            .and_then(|w| hwnd_of_window(w.window()))
    }

    /// The floating panel's box in the main window's client area now (device px), and the page's view's box.
    pub(crate) fn overlay_client(&self, app: &AppWindow) -> Option<(i32, i32, i32, i32)> {
        if !self.term.floating() {
            return None;
        }
        let p = crate::page_rect(app);
        overlay_client_box(
            &self.term.dock,
            (p.x, p.y, p.w, p.h),
            app.window().scale_factor(),
        )
    }

    /// The floating panel's window follows the page area (PR 26): placed over its edge on the dock's side, in the
    /// owner's z-order (never moved to the top), never activated. It steps aside (hides) while a Slint overlay
    /// floats over the page or an extension's popup reaches into its box. Called at every layout, page move, window
    /// move, resize and scale change, at each sync and every 50 ms; it changes nothing when nothing moved.
    pub(crate) fn place_overlay(&mut self) {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            IsIconic, SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOOWNERZORDER, SWP_NOZORDER,
            SetWindowPos, ShowWindow,
        };
        if !self.term.floating() || !self.term.window_styled {
            return;
        }
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let Some(hwnd) = self
            .term
            .window
            .as_ref()
            .and_then(|w| hwnd_of_window(w.window()))
        else {
            return;
        };
        // SAFETY: a read of our own main window's state.
        if unsafe { IsIconic(self.hwnd as *mut _) } != 0 {
            // A minimised owner hides the windows it owns itself, and shows them again with it.
            return;
        }
        let client = self.overlay_client(&app);
        let popup = self.overlay_popup(&app);
        let aside = client
            .is_none_or(|c| overlay_steps_aside(self.shell.floating_overlay_open(), popup, c));
        let target = client.and_then(|(x, y, w, h)| {
            let (ox, oy) = client_origin(self.hwnd)?;
            Some((ox + x, oy + y, w, h))
        });
        let (Some(at), false) = (target, aside) else {
            if self.term.overlay_shown {
                // SAFETY: our own window, from its thread.
                unsafe { ShowWindow(hwnd as *mut _, SW_HIDE) };
                self.term.overlay_shown = false;
                self.write_state();
            }
            return;
        };
        style_overlay(hwnd);
        let real = window_rect(hwnd).map(|(l, t, r, b)| (l, t, r - l, b - t));
        if real != Some(at) {
            // SAFETY: our own window, from its thread; no activation and no z-order change.
            unsafe {
                SetWindowPos(
                    hwnd as *mut _,
                    std::ptr::null_mut(),
                    at.0,
                    at.1,
                    at.2,
                    at.3,
                    SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_NOACTIVATE,
                );
            }
        }
        let moved = self.term.overlay_at != Some(at);
        self.term.overlay_at = Some(at);
        if !self.term.overlay_shown {
            // SAFETY: our own window, from its thread; shown without taking the focus.
            unsafe { ShowWindow(hwnd as *mut _, SW_SHOWNOACTIVATE) };
            self.term.overlay_shown = true;
            self.write_state();
        } else if moved && self.hook.is_some() {
            self.term.state_owed = true;
        }
    }

    /// The floating panel's splitter was pressed at (x, y), logical px in its window.
    pub(crate) fn overlay_split_press(&mut self, x: f32, y: f32) {
        if let (Some(side), Some(at)) = (self.term.dock.edge_side(), self.overlay_point(x, y)) {
            self.term.overlay_split = Some((at.0, at.1, self.term.dock.size(side)));
        }
    }

    /// The floating panel's splitter is dragged to (x, y), logical px in its window: the panel's size follows, as
    /// the docked splitter's does. Measured on the screen, since the window moves as the panel grows.
    pub(crate) fn overlay_split_drag(&mut self, x: f32, y: f32) {
        let (Some((x0, y0, start)), Some(side), Some(at), Some(app)) = (
            self.term.overlay_split,
            self.term.dock.overlay_side(),
            self.overlay_point(x, y),
            self.app.upgrade(),
        ) else {
            return;
        };
        let scale = app.window().scale_factor().max(0.1);
        let p = crate::page_rect(&app);
        let area = dock::Rect::new(
            p.x as f32 / scale,
            p.y as f32 / scale,
            p.w.max(0) as f32 / scale,
            p.h.max(0) as f32 / scale,
        );
        let delta = if side.horizontal() {
            (at.0 - x0) / scale
        } else {
            (at.1 - y0) / scale
        };
        let size = dock::dragged_size(side, area, start, delta);
        self.term.dock.set_size(side, size);
        self.settings_changed();
        self.layout_terminal();
    }

    /// A point in the floating panel's window (logical px) on the screen (device px).
    fn overlay_point(&self, x: f32, y: f32) -> Option<(f32, f32)> {
        let w = self.term.window.as_ref().filter(|_| self.term.floating())?;
        let (l, t, _, _) = window_rect(hwnd_of_window(w.window())?)?;
        let s = w.window().scale_factor();
        Some((l as f32 + x * s, t as f32 + y * s))
    }

    /// The splitter was pressed at (x, y) in the window.
    pub(crate) fn split_press(&mut self, x: f32, y: f32) {
        if let Some(side) = self.term.dock.docked_side() {
            self.term.split = Some((x, y, self.term.dock.size(side)));
        }
    }

    /// The splitter is dragged to (x, y): the panel's size follows, inside its limits.
    pub(crate) fn split_drag(&mut self, x: f32, y: f32) {
        let (Some((x0, y0, start)), Some(side), Some(app)) = (
            self.term.split,
            self.term.dock.docked_side(),
            self.app.upgrade(),
        ) else {
            return;
        };
        let area = dock::Rect::new(0.0, 0.0, app.get_content_w(), app.get_content_h());
        let delta = if side.horizontal() { x - x0 } else { y - y0 };
        let size = dock::dragged_size(side, area, start, delta);
        self.term.dock.set_size(side, size);
        self.settings_changed();
        self.layout_terminal();
    }

    fn settings_changed(&mut self) {
        self.term.settings_due = Some(Instant::now() + SETTINGS_DELAY);
        self.set_tick_rate();
    }

    /// Writes `settings.json` now (the dock as it stands), keeping any other key the file holds.
    pub(crate) fn save_settings(&mut self) {
        self.term.settings_due = None;
        if self.term.kind == Some(WinKind::Detached)
            && let Some(w) = self.term.window.as_ref()
        {
            let w = w.clone_strong();
            self.save_detached_size(&w);
        }
        let file = &self.term.settings_file;
        if let Err(e) = settings_file::update(
            file,
            "terminal",
            saved_dock(&self.term.dock, self.term.float_failed),
        ) {
            log::warn!("the dock's settings: {e}");
        }
    }

    fn save_detached_size(&mut self, w: &TermWindow) {
        let s = w.window().size();
        let scale = w.window().scale_factor().max(0.1);
        let (lw, lh) = (s.width as f32 / scale, s.height as f32 / scale);
        if lw >= 200.0 && lh >= 120.0 {
            self.term.dock.detached = (lw, lh);
        }
    }

    /// The panel's window could not be made: a detached panel docks again, hidden; a floating one fits again for
    /// this run, while the saved layout stays Overlay (`float_failed`, PR 26 review).
    fn term_window_failed(&mut self, kind: WinKind) {
        match kind {
            WinKind::Detached => self.term.dock.detached_closed(),
            WinKind::Overlay => {
                log::warn!(
                    "the floating terminal could not show: the panel fits beside the page for now"
                );
                self.term.dock.mode = Mode::Fit;
                self.term.float_failed = true;
            }
        }
    }

    /// The panel's own window, detached or floating: made, wired like the docked panel, shown (under the e2e
    /// unfocusable, like the main window; a detached one parked off-screen, a floating one over the parked main
    /// window's page area).
    fn open_term_window(&mut self, kind: WinKind) {
        // Owned by the main window from birth (the attributes hook): no taskbar button, minimised with it, above it.
        crate::set_window_owner(self.hwnd);
        let w = match TermWindow::new() {
            Ok(w) => w,
            Err(e) => {
                log::warn!("the terminal window: {e}");
                self.term_window_failed(kind);
                return;
            }
        };
        match kind {
            WinKind::Detached => {
                let (lw, lh) = self.term.dock.detached;
                w.window()
                    .set_size(slint::WindowSize::Logical(slint::LogicalSize::new(lw, lh)));
            }
            WinKind::Overlay => {
                w.set_overlay(true);
                w.set_place(self.term.dock.edge_side().map_or(0, Side::index));
                // Born where it goes (no flash at a default place); placed again once its styles are set.
                let at = self.app.upgrade().and_then(|app| {
                    let (x, y, ww, hh) = overlay_client_box(
                        &self.term.dock,
                        {
                            let p = crate::page_rect(&app);
                            (p.x, p.y, p.w, p.h)
                        },
                        app.window().scale_factor(),
                    )?;
                    let (ox, oy) = client_origin(self.hwnd)?;
                    Some((ox + x, oy + y, ww, hh))
                });
                if let Some((x, y, ww, hh)) = at {
                    w.window().set_position(slint::PhysicalPosition::new(x, y));
                    w.window()
                        .set_size(slint::WindowSize::Physical(slint::PhysicalSize::new(
                            u32::try_from(ww).unwrap_or(1),
                            u32::try_from(hh).unwrap_or(1),
                        )));
                }
            }
        }
        w.set_tabs(slint::ModelRc::from(Rc::clone(&self.term.tabs_model)));
        wire_term_window(&w);
        if let Err(e) = w.show() {
            log::warn!("the terminal window could not show: {e}");
            self.term_window_failed(kind);
            return;
        }
        self.term.window = Some(w);
        self.term.kind = Some(kind);
        self.term.overlay_shown = kind == WinKind::Overlay;
        self.term.window_styled = false;
        self.style_term_window();
    }

    /// The detached window's styles, once its native window exists (winit makes it a moment after `show`, so the
    /// tick tries again until it is there): under the e2e parked off-screen and unfocusable, else dark.
    fn style_term_window(&mut self) {
        if self.term.window_styled {
            return;
        }
        let Some(hwnd) = self
            .term
            .window
            .as_ref()
            .and_then(|w| hwnd_of_window(w.window()))
        else {
            return;
        };
        let floating = self.term.floating();
        if self.e2e {
            fb_win::window_park::make_unfocusable(hwnd);
            // A floating panel follows the parked main window's page area instead.
            if !floating {
                fb_win::window_park::park(hwnd);
            }
        } else {
            fb_win::dwm::set_immersive_dark(hwnd, true);
        }
        self.term.window_styled = true;
        self.term.state_owed = self.hook.is_some();
        if floating {
            style_overlay(hwnd);
            self.term.overlay_at = None;
            self.place_overlay();
        }
    }

    /// The terminal takes the keys (the docked panel's body, or the detached window's).
    pub(crate) fn focus_terminal(&mut self) {
        if !self.term.dock.open {
            return;
        }
        if let Some(w) = self.term.window.as_ref() {
            w.invoke_focus_term();
            // The floating panel takes the keys as the docked one does: its window becomes the active one (the
            // page's view had Win32's focus). Never under the e2e (its windows never take the focus).
            if self.term.floating()
                && !self.e2e
                && self.term.overlay_shown
                && let Some(h) = hwnd_of_window(w.window())
            {
                // SAFETY: SetFocus on our own live window, from its own thread.
                unsafe {
                    windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus(h as *mut _);
                }
            }
            return;
        }
        if let Some(app) = self.app.upgrade() {
            if !self.e2e {
                // SAFETY: SetFocus on our own live window, from its own thread.
                unsafe {
                    windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus(self.hwnd as *mut _);
                }
            }
            app.invoke_focus_term();
        }
    }

    /// The panel's timer: ended shells close their tabs, a changed screen is painted, a due settings write runs.
    pub(crate) fn term_tick(&mut self) {
        let now = Instant::now();
        self.style_term_window();
        if self.term.settings_due.is_some_and(|t| now >= t) {
            self.save_settings();
        }
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let Some(panel) = self.term.panel.as_mut() else {
            return;
        };
        let mut changed = panel.drop_ended();
        if panel.tabs.is_empty() && self.term.dock.open {
            // The last shell was ended (`exit`): the panel hides; the next open starts a new one.
            self.term.dock.open = false;
            self.place_terminal();
            self.apply(vec![crate::shell::UiAct::FocusPage]);
            return;
        }
        let detached = self.term.window.is_some();
        let (w, h, scale, focused) = match self.term.window.as_ref() {
            Some(win) => (
                win.get_body_w(),
                win.get_body_h(),
                win.window().scale_factor(),
                win.get_term_focused(),
            ),
            None => (
                app.get_term_body_w(),
                app.get_term_body_h(),
                app.window().scale_factor(),
                app.get_term_focused(),
            ),
        };
        let showing = self.term.dock.open;
        if showing && panel.find_tick(now) {
            changed = true;
        }
        // While the sidebar slides (PR 11) a docked or floating grid keeps its size: it fits once, at the slide's end
        // (Flare's fit hold), not at every frame.
        let hold = self.term.kind != Some(WinKind::Detached) && self.slide.running();
        if showing && w > 0 && h > 0 {
            panel.set_scale(scale);
            if !hold {
                panel.set_body(u32::try_from(w).unwrap_or(0), u32::try_from(h).unwrap_or(0));
            }
            let force = self.term.painted_detached != Some(detached);
            if let Some(img) = panel.frame(focused || self.e2e, force) {
                match self.term.window.as_ref() {
                    Some(win) => win.set_frame(img),
                    None => app.set_term_frame(img),
                }
                self.term.painted_detached = Some(detached);
                changed = true;
            }
        }
        if showing {
            self.term_rows();
        }
        self.term_state_due(changed, now);
        self.set_tick_rate();
    }

    /// The tab row, the status line and the find readout, from the panel.
    fn term_rows(&mut self) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let Some(panel) = self.term.panel.as_ref() else {
            return;
        };
        let items: Vec<TermTabItem> = panel
            .tabs
            .iter()
            .enumerate()
            .map(|(i, t)| TermTabItem {
                title: tab_title(&t.title(), t.id).into(),
                active: i == panel.active,
            })
            .collect();
        let model = &self.term.tabs_model;
        if model.row_count() != items.len()
            || items
                .iter()
                .enumerate()
                .any(|(i, it)| model.row_data(i).as_ref() != Some(it))
        {
            model.set_vec(items);
        }
        let status = match panel.active_tab() {
            Some(t) => match t.error() {
                Some(e) => e,
                None if t.pid() == 0 => "Starting the shell...".to_string(),
                None => String::new(),
            },
            None => String::new(),
        };
        let readout = panel.find_readout();
        let find_open = panel.find_open;
        let owned = panel.mouse_owned();
        match self.term.window.as_ref() {
            Some(win) => {
                win.set_mouse_owned(owned);
                win.set_status(status.into());
                win.set_find_open(find_open);
                win.set_find_readout(readout.into());
            }
            None => {
                app.set_term_mouse_owned(owned);
                app.set_term_status(status.into());
                app.set_term_find_open(find_open);
                app.set_term_find_readout(readout.into());
            }
        }
    }

    /// The e2e state, when output changed the screen: at most every [`STATE_GAP`]. A change inside the gap is not
    /// lost: it is written on a later tick.
    fn term_state_due(&mut self, changed: bool, now: Instant) {
        if changed && self.hook.is_some() {
            self.term.state_owed = true;
        }
        if self.term.state_owed
            && self
                .term
                .last_state
                .is_none_or(|t| t.elapsed() >= STATE_GAP)
        {
            self.term.state_owed = false;
            self.term.last_state = Some(now);
            self.write_state();
        }
    }

    /// A key on the panel's body. True when the panel took it.
    pub(crate) fn term_key(&mut self, text: &str, ctrl: bool, shift: bool, alt: bool) -> bool {
        // Ctrl+` hides the panel from inside it too.
        if ctrl
            && !shift
            && !alt
            && fb_tabs::keymap::vk_of_slint(text) == Some(fb_tabs::keymap::vk::OEM_3)
        {
            self.toggle_terminal();
            return true;
        }
        // Ctrl+, opens the settings page from the terminal too (PR 24): the helper's refusal while actions are off
        // names it, and the person reads that in the terminal.
        if ctrl
            && !shift
            && !alt
            && fb_tabs::keymap::vk_of_slint(text) == Some(fb_tabs::keymap::vk::OEM_COMMA)
        {
            let acts = self.shell.toggle_settings();
            self.apply(acts);
            return true;
        }
        let Some(panel) = self.term.panel.as_mut() else {
            return false;
        };
        let was_find = panel.find_open;
        let taken = panel.key(text, ctrl, shift, alt);
        if panel.find_open && !was_find {
            match self.term.window.as_ref() {
                Some(w) => {
                    w.set_find_open(true);
                    w.invoke_focus_find();
                }
                None => {
                    if let Some(app) = self.app.upgrade() {
                        app.set_term_find_open(true);
                        app.invoke_focus_term_find();
                    }
                }
            }
        }
        taken
    }

    /// A pointer event on the panel's body: `kind` 0 down, 1 move, 2 up, 3 a cancel (the press ended with no
    /// release: Slint lost the pointer during a grab); `button` 0 left, 1 middle, 2 right, -1 none; (x, y) device
    /// pixels from the body's corner; `mods` 1 Shift, 2 Alt, 4 Ctrl, and 8 on a move when the body's TouchArea has
    /// no left press (its `pressed` is false).
    pub(crate) fn term_pointer(&mut self, kind: i32, button: i32, x: f32, y: f32, mods: i32) {
        let kind = match kind {
            0 => PointerKind::Down,
            1 => PointerKind::Move,
            2 => PointerKind::Up,
            _ => PointerKind::Cancel,
        };
        // A move with the left button held for the panel, while Slint says it is up: its release went elsewhere
        // (another button's release ended the grab, then the left one came up outside the body). The press ends.
        if kind == PointerKind::Move
            && mods & 8 != 0
            && let Some(panel) = self.term.panel.as_mut()
            && panel.mouse_holds(MouseButton::Left)
        {
            panel.pointer(
                PointerKind::Cancel,
                None,
                f64::from(x),
                f64::from(y),
                MouseMods::default(),
            );
        }
        let button = match button {
            0 => Some(MouseButton::Left),
            1 => Some(MouseButton::Middle),
            2 => Some(MouseButton::Right),
            _ => None,
        };
        let mods = MouseMods {
            shift: mods & 1 != 0,
            alt: mods & 2 != 0,
            ctrl: mods & 4 != 0,
        };
        if kind == PointerKind::Down {
            // A click on the body takes the keys from the page too: Slint's focus alone leaves Win32's focus in the
            // page's WebView2 child.
            self.focus_terminal();
        }
        let Some(panel) = self.term.panel.as_mut() else {
            return;
        };
        // A Ctrl+click on a web address opens it as a browser tab.
        if let Some(url) = panel.pointer(kind, button, f64::from(x), f64::from(y), mods) {
            let acts = self.shell.open_handed(&url);
            self.apply(acts);
        }
    }

    /// The wheel on the panel's body: `dy` logical pixels (up positive) at (x, y) device pixels, `mods` as above.
    pub(crate) fn term_wheel(&mut self, dy: f32, x: f32, y: f32, mods: i32) {
        if let Some(panel) = self.term.panel.as_mut() {
            panel.wheel(dy, f64::from(x), f64::from(y), mods & 1 != 0);
        }
    }

    pub(crate) fn term_new_tab(&mut self) {
        if let Some(panel) = self.term.panel.as_mut()
            && let Err(e) = panel.new_tab()
        {
            log::warn!("the terminal: {e}");
        }
    }

    pub(crate) fn term_close_tab(&mut self, index: usize) {
        if let Some(panel) = self.term.panel.as_mut() {
            panel.close_tab(index);
        }
    }

    pub(crate) fn term_pick_tab(&mut self, index: usize) {
        if let Some(panel) = self.term.panel.as_mut() {
            panel.pick(index);
        }
        self.focus_terminal();
    }

    pub(crate) fn term_find(&mut self, text: &str, step: Option<bool>) {
        if let Some(panel) = self.term.panel.as_mut() {
            panel.find_open = true;
            panel.find(text, step);
        }
    }

    pub(crate) fn term_find_close(&mut self) {
        if let Some(panel) = self.term.panel.as_mut() {
            panel.find_close();
        }
    }

    /// The quit: every shell ends (within a limit), the detached window goes, the dock is written.
    pub(crate) fn close_terminal(&mut self) {
        if self.term.settings_due.is_some() || self.term.window.is_some() {
            self.save_settings();
        }
        self.term.timer = None;
        if let Some(mut p) = self.term.panel.take() {
            let t = Instant::now();
            let ended = p.close_within(TERM_CLOSE_WITHIN);
            log::info!(
                "quit: the terminal's shells {} in {:?}",
                if ended { "ended" } else { "not ended (left)" },
                t.elapsed()
            );
        }
        if let Some(w) = self.term.window.take() {
            let _ = w.hide();
        }
        self.term.kind = None;
        self.term.overlay_shown = false;
        self.term.helper.stop();
    }

    /// The window that shows the panel now (the detached one, else the main one), and the close button's centre in
    /// its logical pixels.
    fn close_button_at(&self) -> Option<(PanelWindow, slint::LogicalPosition)> {
        if let Some(w) = self.term.window.as_ref() {
            let p = slint::LogicalPosition::new(
                w.get_close_x() + w.get_close_w() / 2.0,
                w.get_close_y() + w.get_close_h() / 2.0,
            );
            return Some((PanelWindow::Detached(w.as_weak()), p));
        }
        let app = self.app.upgrade()?;
        let p = slint::LogicalPosition::new(
            app.get_term_close_x() + app.get_term_close_w() / 2.0,
            app.get_term_close_y() + app.get_term_close_h() / 2.0,
        );
        Some((PanelWindow::Main(app.as_weak()), p))
    }

    /// The window that shows the panel now and the body's corner in its logical pixels.
    fn body_at(&self) -> Option<(PanelWindow, slint::LogicalPosition)> {
        if let Some(w) = self.term.window.as_ref() {
            let p = slint::LogicalPosition::new(w.get_body_x(), w.get_body_y());
            return Some((PanelWindow::Detached(w.as_weak()), p));
        }
        let app = self.app.upgrade()?;
        let p = slint::LogicalPosition::new(app.get_term_body_x(), app.get_term_body_y());
        Some((PanelWindow::Main(app.as_weak()), p))
    }

    /// The e2e: pointer events on the panel's body through the window, as the person's pointer, so the body's
    /// TouchArea and its kind, button and modifier wiring run (`term.slint`). (x, y) are device pixels from the
    /// body's corner.
    pub(crate) fn term_body_events(&mut self, events: Vec<crate::e2e::BodyEv>) {
        use crate::e2e::BodyEv;
        let Some((win, origin)) = self.body_at() else {
            return;
        };
        // The events call back into the controller: they go after this command, on the event loop.
        slint::Timer::single_shot(Duration::ZERO, move || {
            use slint::platform::{PointerEventButton, WindowEvent};
            win.with(|w| {
                let scale = w.scale_factor();
                let at = |x: i32, y: i32| {
                    slint::LogicalPosition::new(
                        origin.x + x as f32 / scale,
                        origin.y + y as f32 / scale,
                    )
                };
                let button = |b: i32| match b {
                    1 => PointerEventButton::Middle,
                    2 => PointerEventButton::Right,
                    _ => PointerEventButton::Left,
                };
                for e in &events {
                    let ev = match *e {
                        BodyEv::Move { x, y } => WindowEvent::PointerMoved { position: at(x, y) },
                        BodyEv::Press { x, y, button: b } => WindowEvent::PointerPressed {
                            position: at(x, y),
                            button: button(b),
                        },
                        BodyEv::Release { x, y, button: b } => WindowEvent::PointerReleased {
                            position: at(x, y),
                            button: button(b),
                        },
                        BodyEv::Wheel { x, y, dy } => WindowEvent::PointerScrolled {
                            position: at(x, y),
                            delta_x: 0.0,
                            delta_y: dy as f32,
                        },
                        BodyEv::Exit => WindowEvent::PointerExited,
                    };
                    w.dispatch_event(ev);
                }
                w.request_redraw();
            });
            // The state shows the reports (nothing else writes it after events that came from no command).
            with_ctl(|c| c.write_state());
        });
    }

    /// The e2e: a real click on the panel's close button, through the window as the person's pointer. The pointer
    /// leaves the window after it unless it `stay`s.
    pub(crate) fn term_close_click(&mut self, stay: bool) {
        let Some((win, position)) = self.close_button_at() else {
            return;
        };
        let button = slint::platform::PointerEventButton::Left;
        // The events run the button's own `clicked`, which calls back into the controller: they go after this
        // command, on the event loop.
        slint::Timer::single_shot(Duration::ZERO, move || {
            use slint::platform::WindowEvent;
            win.with(|w| {
                w.dispatch_event(WindowEvent::PointerMoved { position });
                w.dispatch_event(WindowEvent::PointerPressed { position, button });
                w.dispatch_event(WindowEvent::PointerReleased { position, button });
                if !stay {
                    w.dispatch_event(WindowEvent::PointerExited);
                }
                w.request_redraw();
            });
        });
    }

    /// The e2e: the pointer comes onto the close button (`on`), so its tooltip shows, or leaves the window.
    pub(crate) fn term_close_hover(&mut self, on: bool) {
        let Some((win, position)) = self.close_button_at() else {
            return;
        };
        slint::Timer::single_shot(Duration::ZERO, move || {
            use slint::platform::WindowEvent;
            win.with(|w| {
                w.dispatch_event(WindowEvent::PointerExited);
                if on {
                    w.dispatch_event(WindowEvent::PointerMoved { position });
                }
                w.request_redraw();
            });
            // The state shows the hover (the detached window's bubble changes nothing else that writes it).
            with_ctl(|c| c.write_state());
        });
    }

    /// The close button's box and the header's right end (logical pixels) in the window that shows the panel, and
    /// its tooltip there (the detached window's own bubble, or the main window's).
    fn close_json(&self, app: &AppWindow) -> serde_json::Value {
        match self.term.window.as_ref() {
            Some(w) => serde_json::json!({
                "box": [w.get_close_x(), w.get_close_y(), w.get_close_w(), w.get_close_h()],
                "header_right": w.get_header_right(),
                "tip": w.get_tip_text().to_string(),
            }),
            None => serde_json::json!({
                "box": [
                    app.get_term_close_x(),
                    app.get_term_close_y(),
                    app.get_term_close_w(),
                    app.get_term_close_h()
                ],
                "header_right": app.get_term_header_right(),
                "tip": self.tip_text_shown(app).unwrap_or_default(),
            }),
        }
    }

    /// The e2e's view of the floating panel's window (PR 26), null without one: its box on the screen and in the main
    /// window's client area (device px), the box it should have, its styles, owner, whether it shows, has the keys
    /// and is the foreground window, and its splitter strip (logical px in its window).
    fn overlay_json(&self, app: &AppWindow) -> serde_json::Value {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            GW_OWNER, GWL_EXSTYLE, GWL_STYLE, GetWindow, GetWindowLongPtrW, IsWindowVisible,
            WS_CAPTION, WS_EX_APPWINDOW, WS_EX_TOOLWINDOW, WS_THICKFRAME,
        };
        let Some(w) = self.term.window.as_ref().filter(|_| self.term.floating()) else {
            return serde_json::Value::Null;
        };
        let hwnd = hwnd_of_window(w.window()).unwrap_or(0);
        let h = hwnd as *mut core::ffi::c_void;
        // SAFETY: plain reads of our own window's state; a stale handle gives zeros.
        let (owner, style, ex, visible) = unsafe {
            (
                GetWindow(h, GW_OWNER) as isize,
                GetWindowLongPtrW(h, GWL_STYLE) as u32,
                GetWindowLongPtrW(h, GWL_EXSTYLE) as u32,
                IsWindowVisible(h) != 0,
            )
        };
        let rect = window_rect(hwnd).unwrap_or_default();
        let origin = client_origin(self.hwnd).unwrap_or_default();
        let park = fb_win::window_park::report(hwnd);
        serde_json::json!({
            "hwnd": hwnd,
            "owner": owner,
            "rect": [rect.0, rect.1, rect.2, rect.3],
            // In the main window's client area, as the page's box is: x, y, w, h.
            "box": [rect.0 - origin.0, rect.1 - origin.1, rect.2 - rect.0, rect.3 - rect.1],
            "want": self.overlay_client(app).map(|b| [b.0, b.1, b.2, b.3]),
            // The toolbar popup's box it steps aside for (client px, with the popup's frame), null with none.
            "popup_box": self.overlay_popup(app).flatten(),
            // The pointer at its middle reaches it (the system's own hit test: no click guard over it).
            "hit": hits_middle(hwnd),
            // It is above the page area's click guard and the still's cover (PR 26 review), null with none.
            "above_guard": self.click_guard.as_ref().map(|g| is_above(hwnd, g.hwnd())),
            "above_cover": self.cover.as_ref().map(|c| is_above(hwnd, c.hwnd())),
            "shown": self.term.overlay_shown,
            "visible": visible,
            "caption": style & WS_CAPTION != 0,
            "sizing_frame": style & WS_THICKFRAME != 0,
            "tool_window": ex & WS_EX_TOOLWINDOW != 0,
            "app_window": ex & WS_EX_APPWINDOW != 0,
            "problems": park.problems(),
            "foreground": park.foreground,
            "body": [w.get_body_w(), w.get_body_h()],
            "focused": w.get_term_focused(),
            "styled": self.term.window_styled,
            "side": w.get_place(),
            "strip": [w.get_strip_x(), w.get_strip_y(), w.get_strip_w(), w.get_strip_h()],
            "scale": w.window().scale_factor(),
        })
    }

    /// The e2e: a drag of the floating panel's splitter by (dx, dy) device px, through its window as the person's
    /// pointer (press at the strip's middle, one move, release).
    pub(crate) fn overlay_split_events(&mut self, dx: i32, dy: i32) {
        let Some(w) = self.term.window.as_ref().filter(|_| self.term.floating()) else {
            return;
        };
        let weak = w.as_weak();
        slint::Timer::single_shot(Duration::ZERO, move || {
            use slint::platform::{PointerEventButton, WindowEvent};
            let Some(w) = weak.upgrade() else { return };
            let s = w.window().scale_factor().max(0.1);
            let at = slint::LogicalPosition::new(
                w.get_strip_x() + w.get_strip_w() / 2.0,
                w.get_strip_y() + w.get_strip_h() / 2.0,
            );
            let to = slint::LogicalPosition::new(at.x + dx as f32 / s, at.y + dy as f32 / s);
            let button = PointerEventButton::Left;
            let win = w.window();
            win.dispatch_event(WindowEvent::PointerMoved { position: at });
            win.dispatch_event(WindowEvent::PointerPressed {
                position: at,
                button,
            });
            win.dispatch_event(WindowEvent::PointerMoved { position: to });
            win.dispatch_event(WindowEvent::PointerReleased {
                position: to,
                button,
            });
            win.dispatch_event(WindowEvent::PointerExited);
            with_ctl(|c| c.write_state());
        });
    }

    /// The e2e: the Overlay chip's callback through the window that shows the panel (the floating one, else the
    /// main one), as its click runs it.
    pub(crate) fn overlay_chip(&mut self) {
        match self.term.window.as_ref() {
            Some(w) => {
                let weak = w.as_weak();
                slint::Timer::single_shot(Duration::ZERO, move || {
                    if let Some(w) = weak.upgrade() {
                        w.invoke_toggle_overlay();
                    }
                });
            }
            None => {
                if let Some(app) = self.app.upgrade() {
                    let weak = app.as_weak();
                    slint::Timer::single_shot(Duration::ZERO, move || {
                        if let Some(a) = weak.upgrade() {
                            a.invoke_term_toggle_overlay();
                        }
                    });
                }
            }
        }
    }

    /// The e2e's view of the terminal: the dock, the panel's box, the detached window's park check, the tabs.
    pub(crate) fn term_json(&self, app: &AppWindow) -> serde_json::Value {
        let detached = self.term.kind == Some(WinKind::Detached);
        let window = self.term.window.as_ref().filter(|_| detached).map(|w| {
            let hwnd = hwnd_of_window(w.window()).unwrap_or(0);
            let r = fb_win::window_park::report(hwnd);
            // SAFETY: GetWindow takes a plain handle and only reads; a stale handle gives null.
            let owner = unsafe {
                windows_sys::Win32::UI::WindowsAndMessaging::GetWindow(
                    hwnd as *mut _,
                    windows_sys::Win32::UI::WindowsAndMessaging::GW_OWNER,
                )
            } as isize;
            serde_json::json!({
                "hwnd": hwnd,
                // The window that owns it: the main window's HWND (spec section 11).
                "owner": owner,
                "rect": [r.rect.0, r.rect.1, r.rect.2, r.rect.3],
                "problems": r.problems(),
                "body": [w.get_body_w(), w.get_body_h()],
                "focused": w.get_term_focused(),
                "styled": self.term.window_styled,
            })
        });
        serde_json::json!({
            "made": self.term.panel.is_some(),
            "helper": self.term.helper.json(),
            "open": self.term.dock.open,
            "place": self.term.dock.place.word(),
            "layout": self.term.dock.mode.word(),
            "overlay": self.overlay_json(app),
            "docked": app.get_term_docked(),
            "panel_rect": [app.get_panel_x(), app.get_panel_y(), app.get_panel_w(), app.get_panel_h()],
            "focused": app.get_term_focused(),
            "sizes": {
                "right": self.term.dock.right,
                "bottom": self.term.dock.bottom,
                "left": self.term.dock.left,
            },
            "window": window,
            "close": self.close_json(app),
            // The panel timer's period in ms (16 while it shows, 500 while hidden and idle), none before the first open.
            "tick_ms": self.term.timer.as_ref().map(|t| t.interval().as_millis()),
            // Which ConPTY this process has loaded (none before the first open).
            "conpty": fb_term::conpty::loaded_module_path().map(|p| p.to_string_lossy().into_owned()),
            "panel": self.term.panel.as_ref().map(Panel::state_json),
        })
    }
}

/// The window the panel shows in, held weakly (the e2e's pointer events go to it a moment later).
enum PanelWindow {
    Main(slint::Weak<AppWindow>),
    Detached(slint::Weak<TermWindow>),
}

impl PanelWindow {
    fn with(&self, f: impl FnOnce(&slint::Window)) {
        match self {
            Self::Main(w) => {
                if let Some(a) = w.upgrade() {
                    f(a.window());
                }
            }
            Self::Detached(w) => {
                if let Some(t) = w.upgrade() {
                    f(t.window());
                }
            }
        }
    }
}

/// A tab's name: the shell's title, else "Terminal <n>".
fn tab_title(title: &str, id: u64) -> String {
    let t = title.trim();
    if t.is_empty() {
        format!("Terminal {id}")
    } else {
        t.chars().take(60).collect()
    }
}

/// The docked panel's callbacks.
pub fn wire_term(app: &AppWindow) {
    app.on_content_moved(|| with_ctl(Ctl::layout_terminal));
    app.on_terminal_clicked(|| {
        with_ctl(|c| {
            c.hide_tip();
            c.toggle_terminal();
        })
    });
    app.on_split_press(|x, y| with_ctl(move |c| c.split_press(x, y)));
    app.on_split_drag(|x, y| with_ctl(move |c| c.split_drag(x, y)));
    app.on_term_key(|text, ctrl, shift, alt| term_key(text.as_str(), ctrl, shift, alt));
    app.on_term_pick_tab(|i| with_ctl(move |c| c.term_pick_tab(usize::try_from(i).unwrap_or(0))));
    app.on_term_close_tab(|i| {
        with_ctl(move |c| c.term_close_tab(usize::try_from(i).unwrap_or(usize::MAX)))
    });
    app.on_term_new_tab(|| with_ctl(Ctl::term_new_tab));
    app.on_term_dock(|i| with_ctl(move |c| c.term_dock(i)));
    app.on_term_toggle_overlay(|| with_ctl(Ctl::term_toggle_overlay));
    app.on_term_hide(|| with_ctl(Ctl::toggle_terminal));
    app.on_term_pointer(|k, b, x, y, m| with_ctl(move |c| c.term_pointer(k, b, x, y, m)));
    app.on_term_wheel(|d, x, y, m| with_ctl(move |c| c.term_wheel(d, x, y, m)));
    app.on_term_body_resized(|| {});
    app.on_term_find_edited(|t| {
        let t = t.to_string();
        with_ctl(move |c| c.term_find(&t, None))
    });
    app.on_term_find_step({
        let weak = app.as_weak();
        move |fwd| {
            let q = weak
                .upgrade()
                .map(|a| a.get_term_find_query().to_string())
                .unwrap_or_default();
            with_ctl(move |c| c.term_find(&q, Some(fwd)))
        }
    });
    app.on_term_find_close(|| with_ctl(Ctl::term_find_close));
}

/// A key on a panel: answered at once (Slint asks whether it was taken), so the controller is borrowed here.
/// While it is busy (an e2e command dispatching keys through the window) the key waits in [`PENDING`] behind it,
/// in order, and counts as taken: every key on the terminal's body is the terminal's.
fn term_key(text: &str, ctrl: bool, shift: bool, alt: bool) -> bool {
    // Ctrl+` by its physical key (read now, while it is down): on a layout whose key left of 1 types another
    // character it still hides the panel, as it opens it from the page.
    if ctrl && !shift && !alt && crate::slint_vk(text, ctrl) == Some(fb_tabs::keymap::vk::OEM_3) {
        with_ctl(Ctl::toggle_terminal);
        return true;
    }
    let ctl = crate::CTL.with(|c| c.borrow().clone());
    let Some(ctl) = ctl else { return false };
    match ctl.try_borrow_mut() {
        Ok(mut c) => {
            c.drain_keys();
            c.term_key(text, ctrl, shift, alt)
        }
        Err(_) => {
            let first = PENDING.with(|q| {
                let mut q = q.borrow_mut();
                q.push_back((text.to_string(), ctrl, shift, alt));
                q.len() == 1
            });
            if first {
                with_ctl(Ctl::drain_keys);
            }
            true
        }
    }
}

/// A pending key: its text and Ctrl, Shift, Alt.
type PendingKey = (String, bool, bool, bool);

thread_local! {
    /// Keys that came while the controller was busy, in the order they came.
    static PENDING: std::cell::RefCell<std::collections::VecDeque<PendingKey>> =
        const { std::cell::RefCell::new(std::collections::VecDeque::new()) };
}

impl Ctl {
    /// The keys that waited, in order.
    fn drain_keys(&mut self) {
        while let Some((text, ctrl, shift, alt)) = PENDING.with(|q| q.borrow_mut().pop_front()) {
            self.term_key(&text, ctrl, shift, alt);
        }
    }
}

/// The detached or floating window's callbacks: the same as the docked panel's, its own close, and (floating) its
/// splitter.
fn wire_term_window(w: &TermWindow) {
    w.on_key(|text, ctrl, shift, alt| term_key(text.as_str(), ctrl, shift, alt));
    w.on_pick_tab(|i| with_ctl(move |c| c.term_pick_tab(usize::try_from(i).unwrap_or(0))));
    w.on_close_tab(|i| {
        with_ctl(move |c| c.term_close_tab(usize::try_from(i).unwrap_or(usize::MAX)))
    });
    w.on_new_tab(|| with_ctl(Ctl::term_new_tab));
    w.on_dock(|i| with_ctl(move |c| c.term_dock(i)));
    w.on_toggle_overlay(|| with_ctl(Ctl::term_toggle_overlay));
    w.on_split_press(|x, y| with_ctl(move |c| c.overlay_split_press(x, y)));
    w.on_split_drag(|x, y| with_ctl(move |c| c.overlay_split_drag(x, y)));
    w.on_hide_panel(|| with_ctl(Ctl::toggle_terminal));
    w.on_pointer(|k, b, x, y, m| with_ctl(move |c| c.term_pointer(k, b, x, y, m)));
    w.on_wheel(|d, x, y, m| with_ctl(move |c| c.term_wheel(d, x, y, m)));
    w.on_body_resized(|| {});
    w.on_find_edited(|t| {
        let t = t.to_string();
        with_ctl(move |c| c.term_find(&t, None))
    });
    w.on_find_step({
        let weak = w.as_weak();
        move |fwd| {
            let q = weak
                .upgrade()
                .map(|w| w.get_find_query().to_string())
                .unwrap_or_default();
            with_ctl(move |c| c.term_find(&q, Some(fwd)))
        }
    });
    w.on_find_close(|| with_ctl(Ctl::term_find_close));
    w.window().on_close_requested(|| {
        with_ctl(Ctl::term_window_closed);
        slint::CloseRequestResponse::HideWindow
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn floating(side: Side, size: f32) -> Dock {
        let mut d = Dock::default();
        d.move_to(Place::Docked(side));
        d.set_size(side, size);
        d.mode = Mode::Overlay;
        d
    }

    #[test]
    fn the_floating_box_sits_on_the_page_edge_in_device_pixels() {
        // The page's view at (300, 80), 1600 x 1000 device px, at 2x: 800 x 500 logical.
        let page = (300, 80, 1600, 1000);
        let b = overlay_client_box(&floating(Side::Right, 300.0), page, 2.0).unwrap();
        assert_eq!(
            b,
            (300 + 1600 - 610, 80, 610, 1000),
            "300 + 5 logical, at the right edge"
        );
        let b = overlay_client_box(&floating(Side::Left, 300.0), page, 2.0).unwrap();
        assert_eq!(b, (300, 80, 610, 1000));
        let b = overlay_client_box(&floating(Side::Bottom, 200.0), page, 2.0).unwrap();
        assert_eq!(b, (300, 80 + 1000 - 410, 1600, 410));
        // Fitted, detached or hidden: nothing floats.
        let mut d = floating(Side::Right, 300.0);
        d.mode = Mode::Fit;
        assert_eq!(overlay_client_box(&d, page, 2.0), None);
        d.mode = Mode::Overlay;
        d.open = false;
        assert_eq!(overlay_client_box(&d, page, 2.0), None);
        // An empty page area has no box.
        assert_eq!(
            overlay_client_box(&floating(Side::Right, 300.0), (0, 0, 0, 0), 1.0),
            None
        );
    }

    #[test]
    fn the_floating_box_stays_inside_the_page_at_any_scale() {
        for scale in [1.0, 1.25, 1.5, 1.75, 2.0, 3.0] {
            for side in Side::ALL {
                let page = (123, 77, 1501, 933);
                let b = overlay_client_box(&floating(side, 377.0), page, scale).unwrap();
                assert!(b.0 >= page.0 && b.1 >= page.1, "{scale} {side:?} {b:?}");
                assert!(b.0 + b.2 <= page.0 + page.2, "{scale} {side:?} {b:?}");
                assert!(b.1 + b.3 <= page.1 + page.3, "{scale} {side:?} {b:?}");
                match side {
                    Side::Right => assert_eq!(b.0 + b.2, page.0 + page.2),
                    Side::Left => assert_eq!(b.0, page.0),
                    Side::Bottom => assert_eq!(b.1 + b.3, page.1 + page.3),
                }
            }
        }
    }

    #[test]
    fn the_floating_panel_steps_aside_for_overlays_and_a_popup_over_it() {
        let panel = (1000, 100, 400, 800);
        assert!(!overlay_steps_aside(false, None, panel));
        assert!(overlay_steps_aside(true, None, panel), "a menu");
        assert!(
            overlay_steps_aside(false, Some(None), panel),
            "a popup not placed yet"
        );
        assert!(
            overlay_steps_aside(false, Some(Some([1200, 90, 300, 400])), panel),
            "a popup over it"
        );
        assert!(
            !overlay_steps_aside(false, Some(Some([200, 90, 300, 400])), panel),
            "a popup elsewhere"
        );
    }

    #[test]
    fn a_failed_floating_window_keeps_the_saved_overlay_choice() {
        let mut d = floating(Side::Right, 400.0);
        assert_eq!(saved_dock(&d, false)["layout"], "overlay");
        // The window failed: the panel fits for this run, the file keeps Overlay.
        d.mode = Mode::Fit;
        assert_eq!(saved_dock(&d, true)["layout"], "overlay");
        assert_eq!(Dock::from_json(&saved_dock(&d, true)).mode, Mode::Overlay);
        // A plain Fit (no failure) is saved as Fit.
        assert_eq!(saved_dock(&d, false)["layout"], "fit");
    }

    #[test]
    fn a_toolbar_popup_counts_with_its_placed_box_and_frame() {
        use fb_web::url::PhysRect;
        // The panel floats at the client's right edge; the popup opens under a toolbar button at the right.
        let panel = (1000, 100, 400, 800);
        let placed = PhysRect {
            x: 1100,
            y: 90,
            w: 300,
            h: 400,
        };
        let m = fb_win::popup_look::geometry(1.0).1;
        assert_eq!(popup_cover(None, m), None, "not placed yet");
        assert_eq!(
            popup_cover(Some(placed), m),
            Some([1100 - m, 90 - m, 300 + 2 * m, 400 + 2 * m])
        );
        assert!(overlay_steps_aside(
            false,
            Some(popup_cover(Some(placed), m)),
            panel
        ));
        // A popup just left of the panel: only its frame's margin reaches in, which still counts.
        let near = PhysRect {
            x: 1000 - 300 - m / 2,
            y: 90,
            w: 300,
            h: 400,
        };
        assert!(overlay_steps_aside(
            false,
            Some(popup_cover(Some(near), m)),
            panel
        ));
        let far = PhysRect {
            x: 100,
            y: 90,
            w: 300,
            h: 400,
        };
        assert!(!overlay_steps_aside(
            false,
            Some(popup_cover(Some(far), m)),
            panel
        ));
    }

    #[test]
    fn the_floating_window_has_no_caption_or_frame() {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            WS_CAPTION, WS_CLIPCHILDREN, WS_OVERLAPPEDWINDOW, WS_THICKFRAME, WS_VISIBLE,
        };
        let s = overlay_style(WS_OVERLAPPEDWINDOW | WS_VISIBLE | WS_CLIPCHILDREN);
        assert_eq!(s & WS_CAPTION, 0);
        assert_eq!(s & WS_THICKFRAME, 0);
        assert_ne!(s & WS_VISIBLE, 0, "what else it has stays");
        assert_ne!(s & WS_CLIPCHILDREN, 0);
        assert_eq!(overlay_style(s), s);
    }

    #[test]
    fn the_wanted_window_follows_the_dock() {
        let mut t = TermUi::new(std::path::Path::new("no-such-profile-dir"));
        assert_eq!(t.wanted_window(), None, "closed");
        t.dock.move_to(Place::Docked(Side::Right));
        assert_eq!(t.wanted_window(), None, "fitted");
        t.dock.mode = Mode::Overlay;
        assert_eq!(t.wanted_window(), Some(WinKind::Overlay));
        t.dock.move_to(Place::Detached);
        assert_eq!(
            t.wanted_window(),
            Some(WinKind::Detached),
            "detached ignores the mode"
        );
        t.dock.open = false;
        assert_eq!(t.wanted_window(), None);
    }
}
