//! The tab menu, the bookmark menu and the toolbar's and dock's menus, in a window of their own over the live page
//! (Max, 2026-12-18: a right click stopped an animated page, and a right click elsewhere did nothing), made and shown
//! as the downloads card is (`downloads_popup.rs`: the window's Slint snapshot on a layered window of ours).
//!
//! - Which menu shows is what the main window's own properties say (`menu-open`, `bookmark-menu-items`,
//!   `tool-menu-items`, `site-menu-items` and their places); [`Ctl::sync_menu_window`] follows them at each sync.
//! - The window is the panel's size, so a press on the main window beside it is the main window's: it closes the menu
//!   (`Ctl::menu_press_outside`) and then does what it does there, so a right click on another item opens that item's
//!   menu in the same gesture.
//! - A press on the page or in another app, Escape while the page holds the keys, another app in front and a move of
//!   the window close it too (the main tick looks; none of this under `--e2e`, whose clicks are posted).
//! - It never takes the keys.

use std::time::Instant;

use slint::{ComponentHandle, Model};
use windows_sys::Win32::Foundation::{HWND, POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::{ClientToScreen, CreateRoundRectRgn, SetWindowRgn};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VK_ESCAPE, VK_LBUTTON, VK_MBUTTON, VK_RBUTTON,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GWL_EXSTYLE, GetCursorPos, GetWindowLongPtrW, GetWindowRect, LWA_ALPHA, SW_HIDE,
    SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SetLayeredWindowAttributes,
    SetWindowLongPtrW, SetWindowPos, ShowWindow, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
};

use crate::term_glue::hwnd_of_window;
use crate::{AppWindow, Ctl, PopupMenu, shell::WinId, tip_window, with_win};

/// How long after the start the window is made, out of sight.
const MAKE_AFTER: std::time::Duration = std::time::Duration::from_millis(1300);
/// The room kept at the window's sides (logical px), and the panel's corner radius.
const EDGE: f32 = 4.0;
const RADIUS: f32 = 7.0;
/// The picture is taken again this many ticks after it showed (the window's first frame may come later).
const SETTLE: u8 = 2;

static NEXT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether the window being made is the menu's: born off every screen, inactive, off the taskbar.
pub(crate) fn take_next() -> bool {
    NEXT.swap(false, std::sync::atomic::Ordering::Relaxed)
}

/// Which menu shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Tab,
    Bookmark,
    Tool,
    /// An address field permission icon's.
    Site,
}

/// What the menu shows and where it was asked for: a change draws it again.
#[derive(Clone, Debug, PartialEq)]
struct Want {
    kind: Kind,
    at: (f32, f32),
    items: Vec<slint::SharedString>,
    glyphs: Vec<slint::SharedString>,
    /// The tab menu's: pinned, may sleep, kept awake, may split, in a split, may move, a web tab, has a link,
    /// muted, other rooms, a tile, a tile away from its home, may be a tile.
    flags: [bool; 13],
}

/// Where the panel goes: at the point asked for, kept inside the window.
pub fn place(at: (f32, f32), size: (f32, f32), window: (f32, f32)) -> (f32, f32) {
    let one = |at: f32, size: f32, window: f32| at.min(window - size - EDGE).max(EDGE).round();
    (one(at.0, size.0, window.0), one(at.1, size.1, window.1))
}

/// The menu window's part of the controller.
#[derive(Default)]
pub struct MenuWin {
    window: Option<PopupMenu>,
    hwnd: Option<isize>,
    pixels: Option<isize>,
    born: Option<Instant>,
    want: Option<Want>,
    /// The panel's box in the main window (logical px), while it shows.
    rect: Option<(f32, f32, f32, f32)>,
    redraw_due: bool,
    settle: u8,
    was_down: bool,
    was_esc: bool,
}

fn button_down() -> bool {
    [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON]
        .into_iter()
        // SAFETY: a plain query of a button's state.
        .any(|k| unsafe { GetAsyncKeyState(i32::from(k)) } < 0)
}

/// What the main window's properties ask for now.
fn wanted(app: &AppWindow) -> Option<Want> {
    let list = |m: slint::ModelRc<slint::SharedString>| m.iter().collect::<Vec<_>>();
    if app.get_menu_open() {
        return Some(Want {
            kind: Kind::Tab,
            at: (app.get_menu_x(), app.get_menu_y()),
            items: Vec::new(),
            glyphs: Vec::new(),
            flags: [
                app.get_menu_pinned(),
                app.get_menu_can_sleep(),
                app.get_menu_keep_awake(),
                app.get_menu_can_split(),
                app.get_menu_in_split(),
                app.get_menu_can_move(),
                app.get_menu_web_tab(),
                app.get_menu_has_link(),
                app.get_menu_muted(),
                app.get_menu_can_room(),
                app.get_menu_tile(),
                app.get_menu_tile_away(),
                app.get_menu_can_tile(),
            ],
        });
    }
    let bookmarks = list(app.get_bookmark_menu_items());
    if !bookmarks.is_empty() {
        return Some(Want {
            kind: Kind::Bookmark,
            at: (app.get_bookmark_menu_x(), app.get_bookmark_menu_y()),
            items: bookmarks,
            glyphs: list(app.get_bookmark_menu_glyphs()),
            flags: [false; 13],
        });
    }
    let site = list(app.get_site_menu_items());
    if !site.is_empty() {
        return Some(Want {
            kind: Kind::Site,
            at: (app.get_site_menu_x(), app.get_site_menu_y()),
            items: site,
            glyphs: list(app.get_site_menu_glyphs()),
            flags: [false; 13],
        });
    }
    let tool = list(app.get_tool_menu_items());
    (!tool.is_empty()).then(|| Want {
        kind: Kind::Tool,
        at: (app.get_tool_menu_x(), app.get_tool_menu_y()),
        items: tool,
        glyphs: list(app.get_tool_menu_glyphs()),
        flags: [false; 13],
    })
}

/// The rows' callbacks go to the main window's own, outside the controller (those take it themselves).
fn wire(w: &PopupMenu, app: &AppWindow, win: WinId) {
    let weak = app.as_weak();
    w.on_tab_picked(move |i| {
        if let Some(app) = weak.upgrade() {
            app.invoke_menu_picked(i);
        }
    });
    let weak = app.as_weak();
    w.on_picked(move |i| {
        let Some(app) = weak.upgrade() else {
            return;
        };
        if app.get_bookmark_menu_items().row_count() > 0 {
            app.invoke_bookmark_menu_picked(i);
        } else if app.get_site_menu_items().row_count() > 0 {
            app.invoke_site_menu_picked(i);
        } else {
            app.invoke_tool_menu_picked(i);
        }
    });
    use slint::winit_030::WinitWindowAccessor;
    use slint::winit_030::winit::event::WindowEvent;
    w.window().on_winit_window_event(move |w, ev| {
        crate::scale_guard::follow(w, ev);
        if let WindowEvent::RedrawRequested = ev {
            with_win(win, Ctl::menu_redraw_asked);
        }
        slint::winit_030::EventResult::Propagate
    });
}

impl Ctl {
    fn make_menu_window(&mut self) {
        let Some(app) = self.win.app.upgrade() else {
            return;
        };
        if self.win.menu_win.window.is_some() || self.win.hwnd == 0 {
            return;
        }
        crate::set_window_owner(self.win.hwnd);
        NEXT.store(true, std::sync::atomic::Ordering::Relaxed);
        let made = PopupMenu::new();
        NEXT.store(false, std::sync::atomic::Ordering::Relaxed);
        let w = match made {
            Ok(w) => w,
            Err(e) => {
                log::warn!("the menu's window: {e}");
                return;
            }
        };
        wire(&w, &app, self.win_id);
        crate::look::join(&w, &app);
        if let Err(e) = w.show() {
            log::warn!("the menu's window could not be made ahead: {e}");
        }
        self.win.menu_win.window = Some(w);
        self.style_menu_window();
    }

    /// Once winit made its HWND: layered, never active, off the taskbar, hidden.
    fn style_menu_window(&mut self) {
        if self.win.menu_win.hwnd.is_some() {
            return;
        }
        let Some(h) = self
            .win
            .menu_win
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
                (ex | WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE) as isize,
            );
            // Alpha 1, not 0: a fully clear layered window lets the pointer through.
            SetLayeredWindowAttributes(h as HWND, 0, 1, LWA_ALPHA);
            ShowWindow(h as HWND, SW_HIDE);
        }
        if self.e2e && !self.real_focus {
            fb_win::window_park::make_unfocusable(h);
        }
        let (x, y) = fb_win::window_park::parked_origin();
        self.win.menu_win.pixels =
            fb_win::layered::create_overlay(crate::quick_window::PIXELS_CLASS, h, (x, y, 1, 1))
                .map(|p| p as isize);
        if self.win.menu_win.pixels.is_none() {
            log::warn!("the menu's picture window could not be made");
        }
        self.win.menu_win.hwnd = Some(h);
    }

    /// Shows, redraws or hides the menu's window as the main window's properties say.
    pub(crate) fn sync_menu_window(&mut self) {
        let Some(app) = self.win.app.upgrade() else {
            return;
        };
        let want = wanted(&app);
        if want == self.win.menu_win.want {
            return;
        }
        let Some(want) = want else {
            self.hide_menu_window();
            return;
        };
        self.make_menu_window();
        self.style_menu_window();
        let (Some(w), Some(h)) = (self.win.menu_win.window.as_ref(), self.win.menu_win.hwnd) else {
            // Not ready yet (a click in the first moment): the next sync or tick tries again.
            return;
        };
        crate::look::join(w, &app);
        let main_scale = app.window().scale_factor().max(0.1);
        let size = app.window().size();
        let window = (
            size.width as f32 / main_scale,
            size.height as f32 / main_scale,
        );
        w.set_max_w(window.0);
        w.set_max_h(window.1);
        w.set_tab(want.kind == Kind::Tab);
        w.set_wide(want.kind == Kind::Site && app.get_site_menu_wide());
        // A room's row has its colour.
        let tool = (self.shell.tool_menu()).filter(|_| want.kind == Kind::Tool);
        let rooms = tool.map_or(&[][..], crate::toolbar::rooms_of);
        let dots = rooms.iter().map(|(_, l)| self.win.rooms.colour(l.colour));
        w.set_rooms_w(crate::toolbar::rooms_width(rooms));
        w.set_dots(slint::ModelRc::new(slint::VecModel::from(
            dots.collect::<Vec<_>>(),
        )));
        let [
            pinned,
            sleep,
            awake,
            split,
            in_split,
            moves,
            web,
            link,
            muted,
            room,
            tile,
            tile_away,
            can_tile,
        ] = want.flags;
        w.set_pinned(pinned);
        w.set_can_sleep(sleep);
        w.set_keep_awake(awake);
        w.set_can_split(split);
        w.set_in_split(in_split);
        w.set_can_move(moves);
        w.set_web_tab(web);
        w.set_has_link(link);
        w.set_muted(muted);
        w.set_can_room(room);
        w.set_tile(tile);
        w.set_tile_away(tile_away);
        w.set_can_tile(can_tile);
        w.set_glyphs(slint::ModelRc::new(slint::VecModel::from(
            want.glyphs.clone(),
        )));
        // The same rows (a check mark flipped) stay, with the pointer on them.
        if self.win.menu_win.want.as_ref().map(|w| &w.items) != Some(&want.items) {
            w.set_items(slint::ModelRc::new(slint::VecModel::from(
                want.items.clone(),
            )));
        }
        let (width, height) = (w.get_want_w(), w.get_want_h());
        let (left, top) = place(want.at, (width, height), window);
        w.window()
            .set_size(slint::WindowSize::Logical(slint::LogicalSize::new(
                width, height,
            )));
        let scale = w.window().scale_factor().max(0.1);
        let (px_w, px_h) = (
            (width * scale).round() as i32,
            (height * scale).round() as i32,
        );
        let mut origin = POINT { x: 0, y: 0 };
        // SAFETY: a plain query on our own window, then our own windows moved and shaped without activation; the
        // region is handed to the window, which owns it from then on.
        unsafe {
            ClientToScreen(self.win.hwnd as HWND, &raw mut origin);
            SetWindowPos(
                h as HWND,
                std::ptr::null_mut(),
                origin.x + (left * main_scale) as i32,
                origin.y + (top * main_scale) as i32,
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
            let r = (RADIUS * scale).round() as i32 * 2;
            SetWindowRgn(
                h as HWND,
                CreateRoundRectRgn(0, 0, px_w + 1, px_h + 1, r, r),
                1,
            );
        }
        // The bookmark menu's real box and rows, for the layout facts.
        if want.kind == Kind::Bookmark {
            app.set_bmenu_fact_y(top);
            app.set_bmenu_fact_h(height);
            app.set_bmenu_fact_rows_h(w.get_rows_content_h());
            app.set_bmenu_fact_view_h(w.get_rows_view_h());
        }
        self.win.menu_win.rect = Some((left, top, width, height));
        self.win.menu_win.want = Some(want);
        self.win.menu_win.settle = SETTLE;
        // The press that asked for it may still be held: it is not a press outside.
        self.win.menu_win.was_down = true;
        self.win.menu_win.was_esc = true;
        self.present_menu();
        // SAFETY: our own windows, shown without activation (the picture window is owned by the menu's: above it).
        unsafe {
            ShowWindow(h as HWND, SW_SHOWNOACTIVATE);
            if let Some(p) = self.win.menu_win.pixels {
                ShowWindow(p as HWND, SW_SHOWNOACTIVATE);
            }
        }
    }

    /// The window's snapshot on the picture window.
    fn present_menu(&mut self) {
        self.win.menu_win.redraw_due = false;
        let (Some(w), Some(h), Some(pixels)) = (
            self.win.menu_win.window.as_ref(),
            self.win.menu_win.hwnd,
            self.win.menu_win.pixels,
        ) else {
            return;
        };
        let Ok(shot) = w.window().take_snapshot() else {
            return;
        };
        let px = crate::quick_window::premultiplied_bgra(shot.as_bytes());
        let mut r = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        // SAFETY: a plain query on our own window.
        unsafe { GetWindowRect(h as HWND, &raw mut r) };
        let _ = fb_win::layered::put_pixels(
            pixels,
            POINT {
                x: r.left,
                y: r.top,
            },
            shot.width() as i32,
            shot.height() as i32,
            &px,
        );
    }

    fn menu_redraw_asked(&mut self) {
        let win = self.win_id;
        if self.win.menu_win.want.is_none() || self.win.menu_win.redraw_due {
            return;
        }
        self.win.menu_win.redraw_due = true;
        slint::Timer::single_shot(std::time::Duration::ZERO, move || {
            with_win(win, |c| {
                if c.win.menu_win.want.is_some() {
                    c.present_menu();
                }
            })
        });
    }

    fn hide_menu_window(&mut self) {
        if let Some(h) = self.win.menu_win.hwnd {
            // SAFETY: our own windows.
            unsafe {
                if let Some(p) = self.win.menu_win.pixels {
                    ShowWindow(p as HWND, SW_HIDE);
                }
                ShowWindow(h as HWND, SW_HIDE);
            }
        }
        self.win.menu_win.want = None;
        self.win.menu_win.rect = None;
    }

    /// The e2e's state of the permission icon's menu: its rows, their marks and its box; and a picture of it.
    pub(crate) fn site_menu_json(&self) -> serde_json::Value {
        let m = &self.win.menu_win;
        match (&m.want, m.rect) {
            (Some(w), Some((x, y, width, height))) if w.kind == Kind::Site => serde_json::json!({
                "items": w.items.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
                "glyphs": w.glyphs.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
                "rect": [x, y, width, height],
            }),
            _ => serde_json::Value::Null,
        }
    }

    pub(crate) fn menu_window(&self) -> Option<&PopupMenu> {
        self.win
            .menu_win
            .window
            .as_ref()
            .filter(|_| self.menu_is_up())
    }

    /// A menu shows now.
    pub(crate) fn menu_is_up(&self) -> bool {
        self.win.menu_win.want.is_some()
    }

    /// Every menu closes with no pick.
    pub(crate) fn close_menus(&mut self) {
        if !self.menu_is_up() {
            return;
        }
        self.shell.close_menu();
        self.shell.close_bookmark_menu();
        self.sync();
    }

    /// The main tick: the window made ahead; an open menu closes on a press or Escape elsewhere and when another app
    /// comes to the front.
    pub(crate) fn menu_window_tick(&mut self) {
        let born = *self.win.menu_win.born.get_or_insert_with(Instant::now);
        if self.win.menu_win.window.is_none() && born.elapsed() >= MAKE_AFTER {
            self.make_menu_window();
        }
        self.style_menu_window();
        if !self.menu_is_up() {
            // One asked for before the window was ready.
            if self.win.menu_win.hwnd.is_some() {
                self.sync_menu_window();
                if self.menu_is_up() {
                    self.write_state();
                }
            }
            return;
        }
        if self.win.menu_win.settle > 0 {
            self.win.menu_win.settle -= 1;
            self.present_menu();
        }
        if self.e2e {
            return;
        }
        let down = button_down();
        // SAFETY: a plain query of a key's state.
        let esc = unsafe { GetAsyncKeyState(i32::from(VK_ESCAPE)) } < 0;
        let pressed = down && !self.win.menu_win.was_down;
        let esc_pressed = esc && !self.win.menu_win.was_esc;
        self.win.menu_win.was_down = down;
        self.win.menu_win.was_esc = esc;
        let gone = !tip_window::may_show(false, self.win.hwnd, tip_window::foreground_root());
        if esc_pressed || gone || (pressed && !self.cursor_on_menu()) {
            self.close_menus();
        }
    }

    fn cursor_on_menu(&self) -> bool {
        let Some(h) = self.win.menu_win.hwnd else {
            return false;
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
        p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom
    }

    /// The e2e's click at (`x`, `y`) of the main window: on an open menu, the menu's window and the point in it;
    /// beside it, the menu closes as for the person's press and none is answered (the click goes on).
    pub(crate) fn menu_click_e2e(&mut self, x: f32, y: f32) -> Option<(PopupMenu, f32, f32)> {
        let (left, top, w, h) = self.win.menu_win.rect?;
        if x >= left && x < left + w && y >= top && y < top + h {
            let menu = self.win.menu_win.window.as_ref()?.clone_strong();
            return Some((menu, x - left, y - top));
        }
        self.close_menus();
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_panel_stands_where_asked_and_stays_in_the_window() {
        let size = (188.0, 157.0);
        let window = (1000.0, 700.0);
        assert_eq!(place((60.0, 70.0), size, window), (60.0, 70.0));
        assert_eq!(place((990.0, 690.0), size, window), (808.0, 539.0));
        assert_eq!(place((-20.0, 0.0), size, window), (EDGE, EDGE));
        // A window smaller than the panel: held at the near edge.
        assert_eq!(place((50.0, 50.0), size, (150.0, 100.0)), (EDGE, EDGE));
    }
}
