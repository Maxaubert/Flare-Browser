//! The Ctrl+Tab switcher (look pick 9.15, checklist tabs.b; `ui/switcher.slint`): once Ctrl has been held for
//! [`SHOW_AFTER`] after a Ctrl+Tab or Ctrl+Shift+Tab (a quick tap switches with no bar), a bar of the tabs in the order of the used list (most recent first), each with the small picture of
//! its page taken when it was left (`thumbs.rs`; a tab with none shows its icon and colour), the tab the walk is on
//! marked. The page in front stays meanwhile. Letting go of Ctrl brings the marked tab ([`Ctl::end_walk`], looked for each
//! [`RELEASE_EVERY`]), and the bar goes with it, after it has been up for at least 150 ms. The wait is counted
//! from the walk's first press; later Tab presses redraw the bar at once (`sync` calls `switcher_tick`).
//!
//! The walk itself is `fb-tabs`'; this is only the picture of it. The bar is
//! shown as the downloads card is: the Slint window's snapshot on a layered window of ours over the live page. It
//! takes no clicks, no keys and never the focus, and it has no motion (so nothing to clamp to `Motion.d`). Under
//! `--e2e` it never shows (the e2e's windows stay parked).

use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;
use std::time::{Duration, Instant};

use slint::{ComponentHandle, Model};
use windows_sys::Win32::Foundation::{HWND, POINT};
use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GWL_EXSTYLE, GetWindowLongPtrW, LWA_ALPHA, SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE,
    SWP_NOSIZE, SWP_NOZORDER, SetLayeredWindowAttributes, SetWindowLongPtrW, SetWindowPos,
    ShowWindow, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
};

use crate::png_image;
use crate::term_glue::hwnd_of_window;
use crate::{Ctl, SwitchItem, TabSwitcher};

/// How long after the start the window is made, out of sight.
const MAKE_AFTER: Duration = Duration::from_millis(1200);
/// A tab's box, the gap, the padding, the picture's width (logical px; as `SwitchLook` in `switcher.slint`).
const ITEM_W: f32 = 168.0;
const ITEM_H: f32 = 132.0;
const GAP: f32 = 6.0;
const PAD: f32 = 8.0;
const PIC_W: f32 = 152.0;
/// The room kept at the window's sides, and the most tabs the bar shows.
const EDGE: f32 = 24.0;
const MAX_ITEMS: usize = 8;
/// Ctrl is held this long after the walk's first Tab before the bar shows (Max, 2026-12-18).
pub const SHOW_AFTER: Duration = Duration::from_millis(200);
/// How often Ctrl's release is looked for during a walk (a page in front has the keys, so no event tells it).
const RELEASE_EVERY: Duration = Duration::from_millis(10);
/// The bar stays up at least this long, so it never only flashes.
const MIN_UP: Duration = Duration::from_millis(150);
/// The bar is drawn again this many ticks after a change (the window's first frame may come after the snapshot).
const SETTLE: u8 = 2;

static NEXT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether the window being made is the switcher's: born off every screen, inactive, off the taskbar.
pub(crate) fn take_next() -> bool {
    NEXT.swap(false, std::sync::atomic::Ordering::Relaxed)
}

/// How many tabs fit in a window `win_w` wide (logical px): at least 1, at most [`MAX_ITEMS`].
pub fn fit_count(win_w: f32) -> usize {
    let room = win_w - 2.0 * EDGE - 2.0 * PAD + GAP;
    ((room / (ITEM_W + GAP)).floor().max(1.0) as usize).min(MAX_ITEMS)
}

/// The part of a list of `len` tabs the bar shows, `max` at most, the one at `at` inside it and as near the middle as
/// the ends allow.
pub fn visible(len: usize, at: usize, max: usize) -> Range<usize> {
    let max = max.max(1);
    if len <= max {
        return 0..len;
    }
    let start = at.saturating_sub(max / 2).min(len - max);
    start..start + max
}

/// The bar's size (logical px) for `n` tabs.
pub fn size_for(n: usize) -> (f32, f32) {
    let n = n.max(1) as f32;
    (2.0 * PAD + n * ITEM_W + (n - 1.0) * GAP, 2.0 * PAD + ITEM_H)
}

/// The longer side a picture is fitted to, so its width is `target_w` (the picture's box is covered, never stretched).
pub fn side_for(w: u32, h: u32, target_w: u32) -> u32 {
    if w == 0 || h <= w {
        return target_w;
    }
    u32::try_from(u64::from(target_w) * u64::from(h) / u64::from(w)).unwrap_or(target_w)
}

/// Whether a walk that began at `since` has lasted long enough for the bar to show.
pub fn due(since: Instant, now: Instant) -> bool {
    now.saturating_duration_since(since) >= SHOW_AFTER
}

/// Whether the bar, shown at `at`, has been up for [`MIN_UP`] (no time known counts as long enough).
pub fn up_long_enough(at: Option<Instant>, now: Instant) -> bool {
    at.is_none_or(|t| now.saturating_duration_since(t) >= MIN_UP)
}

/// What decides whether the bar must be built again.
#[derive(Clone, Debug, PartialEq)]
struct Key {
    ids: Vec<String>,
    marked: usize,
    gens: Vec<u64>,
    scale: u32,
}

/// The switcher's part of the controller.
pub struct Switcher {
    window: Option<TabSwitcher>,
    hwnd: Option<isize>,
    pixels: Option<isize>,
    born: Instant,
    pub shown: bool,
    shown_at: Option<Instant>,
    /// When the walk now under way began (None: no walk).
    walk_since: Option<Instant>,
    /// Fires when the wait is over, so the bar does not wait for the next tick.
    due_timer: slint::Timer,
    release_timer: slint::Timer,
    model: Rc<slint::VecModel<SwitchItem>>,
    key: Option<Key>,
    /// The pictures at the size they are drawn: tab, (picture's count, side, image).
    images: HashMap<String, (u64, u32, slint::Image)>,
    at: Option<(i32, i32)>,
    size: (f32, f32),
    settle: u8,
}

impl Switcher {
    pub fn new() -> Self {
        Self {
            window: None,
            hwnd: None,
            pixels: None,
            born: Instant::now(),
            shown: false,
            shown_at: None,
            walk_since: None,
            due_timer: slint::Timer::default(),
            release_timer: slint::Timer::default(),
            model: Rc::new(slint::VecModel::default()),
            key: None,
            images: HashMap::new(),
            at: None,
            size: (0.0, 0.0),
            settle: 0,
        }
    }
}

impl Ctl {
    /// Each turn of the main tick: the window made ahead; the bar shows while a walk is under way and goes with it.
    pub(crate) fn switcher_tick(&mut self) {
        let win = self.win_id;
        if self.e2e {
            return;
        }
        if self.win.sw.window.is_none()
            && self.win.hwnd != 0
            && self.win.sw.born.elapsed() >= MAKE_AFTER
        {
            self.make_switcher();
        }
        self.style_switcher();
        let walk = self.shell.walk_view();
        if walk.is_none() {
            self.win.sw.walk_since = None;
            self.win.sw.due_timer.stop();
            self.win.sw.release_timer.stop();
        } else if self.win.sw.walk_since.is_none() {
            self.win.sw.walk_since = Some(Instant::now());
            self.win
                .sw
                .due_timer
                .start(slint::TimerMode::SingleShot, SHOW_AFTER, move || {
                    crate::with_win(win, Ctl::switcher_tick)
                });
            self.win
                .sw
                .release_timer
                .start(slint::TimerMode::Repeated, RELEASE_EVERY, move || {
                    crate::with_win(win, |c| {
                        if c.shell.walking() && !crate::ctrl_held() {
                            c.end_walk();
                        }
                    })
                });
        }
        let due = self
            .win.sw
            .walk_since
            .is_some_and(|t| due(t, Instant::now()))
            // Let go just now, the walk not ended yet (that is the next tick's): no bar for a tap.
            && crate::ctrl_held();
        match walk {
            Some((list, at)) if self.win.sw.hwnd.is_some() && list.len() >= 2 => {
                if due || self.win.sw.shown {
                    self.show_switcher(&list, at);
                }
            }
            _ => {
                if self.win.sw.shown && up_long_enough(self.win.sw.shown_at, Instant::now()) {
                    self.hide_switcher();
                }
            }
        }
    }

    /// Ctrl was let go: the marked tab comes to the front.
    pub(crate) fn end_walk(&mut self) {
        let acts = self.shell.ctrl_released();
        self.apply(acts);
        self.sync();
    }

    fn make_switcher(&mut self) {
        crate::set_window_owner(self.win.hwnd);
        NEXT.store(true, std::sync::atomic::Ordering::Relaxed);
        let made = TabSwitcher::new();
        NEXT.store(false, std::sync::atomic::Ordering::Relaxed);
        let w = match made {
            Ok(w) => w,
            Err(e) => {
                log::warn!("the tab switcher's window: {e}");
                return;
            }
        };
        crate::scale_guard::watch(w.window());
        w.set_items(slint::ModelRc::from(self.win.sw.model.clone()));
        if let Some(app) = self.win.app.upgrade() {
            crate::look::join(&w, &app);
        }
        if let Err(e) = w.show() {
            log::warn!("the tab switcher could not be made ahead: {e}");
        }
        self.win.sw.window = Some(w);
        self.style_switcher();
    }

    /// Once winit made its HWND: layered, click-through, never active, off the taskbar, hidden.
    fn style_switcher(&mut self) {
        if self.win.sw.hwnd.is_some() {
            return;
        }
        let Some(h) = self
            .win
            .sw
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
                (ex | WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE)
                    as isize,
            );
            SetLayeredWindowAttributes(h as HWND, 0, 1, LWA_ALPHA);
            ShowWindow(h as HWND, SW_HIDE);
        }
        let (x, y) = fb_win::window_park::parked_origin();
        self.win.sw.pixels =
            fb_win::layered::create_overlay(crate::quick_window::PIXELS_CLASS, h, (x, y, 1, 1))
                .map(|p| p as isize);
        if self.win.sw.pixels.is_none() {
            log::warn!("the tab switcher's picture window could not be made");
        }
        self.win.sw.hwnd = Some(h);
    }

    /// The bar for the walk `list` (used order) at `at`: built when something changed, placed, drawn, shown.
    fn show_switcher(&mut self, list: &[String], at: usize) {
        let Some(app) = self.win.app.upgrade() else {
            return;
        };
        let main_scale = app.window().scale_factor().max(0.1);
        let win_w = app.window().size().width as f32 / main_scale;
        let win_h = app.window().size().height as f32 / main_scale;
        let range = visible(list.len(), at, fit_count(win_w));
        let ids = list[range.clone()].to_vec();
        let marked = at - range.start;
        let Some(w) = self.win.sw.window.as_ref() else {
            return;
        };
        let scale = w.window().scale_factor().max(0.1);
        let target_w = (PIC_W * scale).round() as u32;
        let gens: Vec<u64> = ids
            .iter()
            .map(|id| self.shell.thumb_of(id).map_or(0, |(g, _)| g))
            .collect();
        let key = Key {
            ids: ids.clone(),
            marked,
            gens,
            scale: target_w,
        };
        let changed = self.win.sw.key.as_ref() != Some(&key);
        if changed {
            let rows = self.shell.view().rows;
            let items: Vec<SwitchItem> = ids
                .iter()
                .enumerate()
                .filter_map(|(i, id)| {
                    let r = rows.iter().find(|r| r.id == *id)?;
                    Some(self.switch_item(r, i == marked, target_w))
                })
                .collect();
            let alive: Vec<&String> = ids.iter().collect();
            self.win.sw.images.retain(|t, _| alive.contains(&t));
            self.win.sw.model.set_vec(items);
            self.win.sw.key = Some(key);
            self.win.sw.settle = SETTLE;
        }
        let Some(w) = self.win.sw.window.as_ref() else {
            return;
        };
        let (bw, bh) = size_for(self.win.sw.model.row_count());
        if (bw, bh) != self.win.sw.size {
            self.win.sw.size = (bw, bh);
            w.window()
                .set_size(slint::WindowSize::Logical(slint::LogicalSize::new(bw, bh)));
            self.win.sw.at = None;
            self.win.sw.settle = SETTLE;
        }
        if !self.win.sw.shown || self.win.sw.at.is_none() {
            self.place_switcher(win_w, win_h, main_scale);
        }
        if self.win.sw.settle > 0 || !self.win.sw.shown {
            self.win.sw.settle = self.win.sw.settle.saturating_sub(1);
            self.present_switcher();
        }
        if !self.win.sw.shown {
            if let Some(h) = self.win.sw.hwnd {
                // SAFETY: our own windows, shown without activation (the picture window is owned by the bar's).
                unsafe {
                    ShowWindow(h as HWND, SW_SHOWNOACTIVATE);
                    if let Some(p) = self.win.sw.pixels {
                        ShowWindow(p as HWND, SW_SHOWNOACTIVATE);
                    }
                }
            }
            self.win.sw.shown = true;
            self.win.sw.shown_at = Some(Instant::now());
        }
    }

    /// One tab's box: its title, icon and colour from the sidebar row's, its picture fitted to the size it is drawn.
    fn switch_item(
        &mut self,
        r: &crate::shell::RowView,
        marked: bool,
        target_w: u32,
    ) -> SwitchItem {
        let row = self.row(r);
        let title = if r.title.trim().is_empty() {
            "New tab".to_string()
        } else {
            r.title.clone()
        };
        let thumb = self.shell.thumb_of(&r.id).map(|(g, img)| {
            let side = side_for(img.width, img.height, target_w);
            if let Some((cg, cs, im)) = self.win.sw.images.get(&r.id)
                && *cg == g
                && *cs == side
            {
                return im.clone();
            }
            let fitted = png_image::fit(img.clone(), side);
            let buf = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
                &fitted.pixels,
                fitted.width,
                fitted.height,
            );
            let im = slint::Image::from_rgba8(buf);
            self.win
                .sw
                .images
                .insert(r.id.clone(), (g, side, im.clone()));
            im
        });
        SwitchItem {
            letter: title
                .chars()
                .next()
                .map_or(String::new(), |c| c.to_uppercase().collect())
                .into(),
            title: title.as_str().into(),
            has_icon: row.has_icon && r.app_page.is_none() && r.start_icon == 0,
            page: r.start_icon,
            icon: row.icon,
            has_thumb: thumb.is_some(),
            thumb: thumb.unwrap_or_default(),
            tint: row.tint,
            marked,
        }
    }

    /// The bar's place: the middle of the main window.
    fn place_switcher(&mut self, win_w: f32, win_h: f32, main_scale: f32) {
        let Some(h) = self.win.sw.hwnd else {
            return;
        };
        let (bw, bh) = self.win.sw.size;
        let mut origin = POINT { x: 0, y: 0 };
        // SAFETY: a plain query on our own window.
        unsafe { ClientToScreen(self.win.hwnd as HWND, &raw mut origin) };
        let at = (
            origin.x + (((win_w - bw) / 2.0).max(0.0) * main_scale) as i32,
            origin.y + (((win_h - bh) / 2.0).max(0.0) * main_scale) as i32,
        );
        if self.win.sw.at != Some(at) {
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
            self.win.sw.at = Some(at);
        }
    }

    /// The window's snapshot on the picture window.
    pub(crate) fn present_switcher(&mut self) {
        let (Some(w), Some(pixels), Some(at)) = (
            self.win.sw.window.as_ref(),
            self.win.sw.pixels,
            self.win.sw.at,
        ) else {
            return;
        };
        let Ok(shot) = w.window().take_snapshot() else {
            return;
        };
        let px = crate::quick_window::premultiplied_bgra(shot.as_bytes());
        let (pw, ph) = (shot.width() as i32, shot.height() as i32);
        let _ = fb_win::layered::put_pixels(pixels, POINT { x: at.0, y: at.1 }, pw, ph, &px);
    }

    fn hide_switcher(&mut self) {
        // SAFETY: our own windows.
        unsafe {
            if let Some(p) = self.win.sw.pixels {
                ShowWindow(p as HWND, SW_HIDE);
            }
            if let Some(h) = self.win.sw.hwnd {
                ShowWindow(h as HWND, SW_HIDE);
            }
        }
        self.win.sw.shown = false;
        self.win.sw.shown_at = None;
        self.win.sw.key = None;
        self.win.sw.at = None;
        self.win.sw.size = (0.0, 0.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bar_waits_for_ctrl_to_be_held() {
        let t = Instant::now();
        assert!(!due(t, t));
        assert!(!due(t, t + Duration::from_millis(199)));
        assert!(due(t, t + SHOW_AFTER));
        assert_eq!(SHOW_AFTER, Duration::from_millis(200));
    }

    #[test]
    fn a_short_list_shows_whole() {
        assert_eq!(visible(3, 1, 8), 0..3);
        assert_eq!(visible(8, 7, 8), 0..8);
    }

    #[test]
    fn a_long_list_keeps_the_marked_tab_in_view() {
        for len in 9..30 {
            for at in 0..len {
                let r = visible(len, at, 6);
                assert_eq!(r.len(), 6);
                assert!(r.contains(&at), "{len} {at} {r:?}");
                assert!(r.end <= len);
            }
        }
        assert_eq!(visible(20, 0, 6), 0..6);
        assert_eq!(visible(20, 19, 6), 14..20);
        assert_eq!(visible(20, 10, 6), 7..13);
        assert_eq!(visible(5, 4, 0), 4..5);
    }

    #[test]
    fn the_count_follows_the_window() {
        assert_eq!(fit_count(100.0), 1);
        assert_eq!(fit_count(800.0), 4);
        assert_eq!(fit_count(4000.0), MAX_ITEMS);
        let (w, h) = size_for(4);
        assert!(w <= 800.0 - 2.0 * EDGE);
        assert_eq!(h, 2.0 * PAD + ITEM_H);
    }

    #[test]
    fn the_bar_stays_up_a_short_while() {
        let t0 = Instant::now();
        assert!(!up_long_enough(Some(t0), t0));
        assert!(!up_long_enough(Some(t0), t0 + Duration::from_millis(100)));
        assert!(up_long_enough(Some(t0), t0 + MIN_UP));
        assert!(up_long_enough(None, t0));
    }

    #[test]
    fn a_picture_covers_its_box() {
        assert_eq!(side_for(320, 200, 300), 300);
        assert_eq!(side_for(200, 320, 300), 480);
        assert_eq!(side_for(0, 0, 300), 300);
    }
}
