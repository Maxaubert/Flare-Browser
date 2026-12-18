//! The window's side of a dragged tab and a dragged gap: the Slint rows' and gaps' events, the 16 ms carry timer that
//! reads the real pointer, button and Escape (not under `--e2e`), and the preview and chip over the page.

use std::time::{Duration, Instant};

use fb_tabs::drag_zone::Kind;
use slint::ComponentHandle;
use windows_sys::Win32::Foundation::{HWND, POINT};
use windows_sys::Win32::Graphics::Gdi::ScreenToClient;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VK_ESCAPE, VK_LBUTTON, VK_RBUTTON,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{GetCursorPos, GetSystemMetrics, SM_SWAPBUTTON};

use crate::drag_overlay::{self, Art, Look, Overlay};
use crate::png_image::{self, Rgba};
use crate::shell::{DragShown, Over};
use crate::{AppWindow, Ctl, Theme, with_win};

const STEP: Duration = Duration::from_millis(16);
/// How long the preview takes to move to a new box.
const MOVE_FOR: Duration = Duration::from_millis(100);
/// Where the chip stands from the pointer (logical px).
const CHIP_AT: (f32, f32) = (14.0, 10.0);

type Boxed = (i32, i32, i32, i32);

/// The drag's part of the controller.
pub struct DragUi {
    timer: slint::Timer,
    pane: Overlay,
    chip: Overlay,
    /// The pointer as last heard (client px).
    pointer: (i32, i32),
    /// The screen composes in linear light, asked once per drag.
    linear: Option<bool>,
    /// What the card and the chip were drawn for.
    card_key: Option<(String, String, bool, i32)>,
    card: Option<Art>,
    chip_key: Option<(String, String, bool)>,
    chip_art: Option<Art>,
    /// The preview's way: from, to, since.
    motion: Option<(Boxed, Boxed, Instant)>,
    /// The other button and Escape as last read: a press cancels once.
    was_other: bool,
    was_esc: bool,
}

impl DragUi {
    pub fn new() -> Self {
        Self {
            timer: slint::Timer::default(),
            pane: Overlay::pane(),
            chip: Overlay::chip(),
            pointer: (0, 0),
            linear: None,
            card_key: None,
            card: None,
            chip_key: None,
            chip_art: None,
            motion: None,
            was_other: false,
            was_esc: false,
        }
    }
}

/// The box `t` (0 to 1) of the way from `a` to `b`, eased out.
fn between(a: Boxed, b: Boxed, t: f32) -> Boxed {
    let e = 1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3);
    let at = |a: i32, b: i32| a + ((b - a) as f32 * e).round() as i32;
    (at(a.0, b.0), at(a.1, b.1), at(a.2, b.2), at(a.3, b.3))
}

impl Ctl {
    fn scale_now(&self) -> f32 {
        self.win
            .app
            .upgrade()
            .map_or(1.0, |a| a.window().scale_factor().max(0.1))
    }

    /// A press on the row `i`, the pointer at `(x, y)` (logical px of the window).
    pub(crate) fn tab_press(&mut self, i: usize, x: f32, y: f32) {
        self.hide_tip();
        let Some(app) = self.win.app.upgrade() else {
            return;
        };
        let scale = self.scale_now();
        let size = app.window().size();
        let acts = self
            .shell
            .drag_press(i, f64::from(y), f64::from(app.get_list_top()));
        self.shell.drag_frame(
            f64::from(x),
            f64::from(app.get_sidebar_w() as f32 / scale),
            (
                f64::from(size.width as f32 / scale),
                f64::from(size.height as f32 / scale),
            ),
        );
        self.win.drag_ui.pointer = ((x * scale) as i32, (y * scale) as i32);
        self.apply(acts);
        self.start_carry_timer();
    }

    /// The held row's pointer moved to `(x, y)` (logical px of the window).
    pub(crate) fn tab_drag(&mut self, x: f32, y: f32) {
        let scale = self.scale_now();
        self.win.drag_ui.pointer = ((x * scale).round() as i32, (y * scale).round() as i32);
        let now = self.slide_now();
        self.win.tab_motion.note_pointer(now, f64::from(y));
        self.shell.drag_to(f64::from(x), f64::from(y));
        self.sync();
    }

    /// [`Ctl::tab_drag`] in client pixels (the timer and the e2e).
    pub(crate) fn tab_drag_at(&mut self, x: i32, y: i32) {
        let scale = self.scale_now();
        self.tab_drag(x as f32 / scale, y as f32 / scale);
    }

    /// The button went up. Safe to hear twice (Slint and the timer both do).
    pub(crate) fn tab_release(&mut self) {
        let mut p = POINT {
            x: self.win.drag_ui.pointer.0,
            y: self.win.drag_ui.pointer.1,
        };
        // SAFETY: a plain query on our own window.
        let on_screen = unsafe {
            windows_sys::Win32::Graphics::Gdi::ClientToScreen(self.win.hwnd as HWND, &raw mut p)
        } != 0;
        self.win.dropped = on_screen.then_some((p.x, p.y));
        let acts = self.shell.drag_release();
        self.apply(acts);
        self.sync();
    }

    pub(crate) fn tab_cancel(&mut self) {
        let acts = self.shell.drag_cancel();
        self.apply(acts);
        self.sync();
    }

    /// Escape or the other button while a tab or a gap is held.
    pub(crate) fn drag_escape(&mut self) {
        self.shell.gap_cancel();
        self.tab_cancel();
    }

    /// A press on the gap `i`, at `(x, y)` (logical px of the window).
    pub(crate) fn gap_pressed(&mut self, i: usize, x: f32, y: f32) {
        let scale = self.scale_now();
        self.shell
            .gap_press(i, (x * scale).round() as i32, (y * scale).round() as i32);
        self.start_carry_timer();
        self.sync();
    }

    pub(crate) fn gap_moved(&mut self, x: f32, y: f32) {
        let scale = self.scale_now();
        self.gap_moved_at((x * scale).round() as i32, (y * scale).round() as i32);
    }

    pub(crate) fn gap_moved_at(&mut self, x: i32, y: i32) {
        self.shell.gap_to(x, y);
        self.sync();
    }

    pub(crate) fn gap_released(&mut self) {
        self.shell.gap_release();
        self.sync();
    }

    pub(crate) fn gap_cancelled(&mut self) {
        self.shell.gap_cancel();
        self.sync();
    }

    pub(crate) fn gap_doubled(&mut self, i: usize) {
        self.shell.gap_equalize(i);
        self.sync();
    }

    /// The timer of a held row or gap. A page may hold the keys and no event may come from outside the window, so it
    /// reads them itself. Never under `--e2e`: that would be the person's own mouse.
    fn start_carry_timer(&mut self) {
        let win = self.win_id;
        self.win.drag_ui.was_other = true;
        self.win.drag_ui.was_esc = true;
        if self.e2e {
            return;
        }
        self.win
            .drag_ui
            .timer
            .start(slint::TimerMode::Repeated, STEP, move || {
                with_win(win, Ctl::carry_tick)
            });
    }

    fn carry_tick(&mut self) {
        if !self.shell.holding() {
            // The carry may have ended where nothing drew since: the sync takes the windows down and stops us.
            self.win.drag_ui.timer.stop();
            self.sync();
            return;
        }
        let mut p = POINT { x: 0, y: 0 };
        // SAFETY: plain input queries, and our own window.
        let (at, primary, other, esc) = unsafe {
            let swapped = GetSystemMetrics(SM_SWAPBUTTON) != 0;
            let (first, second) = if swapped {
                (VK_RBUTTON, VK_LBUTTON)
            } else {
                (VK_LBUTTON, VK_RBUTTON)
            };
            let down = |k: u16| GetAsyncKeyState(i32::from(k)) < 0;
            let at = (GetCursorPos(&raw mut p) != 0
                && ScreenToClient(self.win.hwnd as HWND, &raw mut p) != 0)
                .then_some((p.x, p.y));
            (at, down(first), down(second), down(VK_ESCAPE))
        };
        let cancel = (other && !self.win.drag_ui.was_other) || (esc && !self.win.drag_ui.was_esc);
        self.win.drag_ui.was_other = other;
        self.win.drag_ui.was_esc = esc;
        if cancel {
            self.drag_escape();
            return;
        }
        let gap = self.shell.gap_held();
        match at {
            Some((x, y)) if gap => self.gap_moved_at(x, y),
            Some((x, y)) if (x, y) != self.win.drag_ui.pointer => self.tab_drag_at(x, y),
            _ => {}
        }
        if !primary {
            self.shell.gap_release();
            self.tab_release();
        } else if self.win.drag_ui.motion.is_some()
            && let Some(app) = self.win.app.upgrade()
        {
            self.sync_drag(&app);
        }
    }

    fn drag_look(&mut self, app: &AppWindow) -> Look {
        let hwnd = self.win.hwnd;
        let linear = *self
            .win
            .drag_ui
            .linear
            .get_or_insert_with(|| fb_win::advanced_color::on_for_window(hwnd) == Some(true));
        let theme = app.global::<Theme>();
        let rgb = |c: slint::Color| [c.red(), c.green(), c.blue()];
        Look {
            panel: rgb(theme.get_side_flat()),
            ink: rgb(theme.get_text()),
            // As `Theme.accent-line()`: a light ground takes the darker accent.
            accent: rgb(if self.tint_ground.dark {
                theme.get_accent()
            } else {
                theme.get_accent_ink()
            }),
            linear,
        }
    }

    /// The tab's icon at `side` pixels.
    fn drag_icon(&self, id: &str, side: u32) -> Option<Rgba> {
        let bytes = self.shell.page_of(id)?.favicon.as_deref()?;
        let img = png_image::decode_png(bytes, png_image::ICON_MAX_PIXELS)?;
        Some(png_image::fit(img, side))
    }

    /// Brings the preview and the chip in step with the carry.
    pub(crate) fn sync_drag(&mut self, app: &AppWindow) {
        app.set_drag_held(self.shell.holding());
        let shown = self.shell.drag_shown().filter(|d| d.over != Over::Sidebar);
        let Some(d) = shown else {
            self.win.drag_ui.pane.hide();
            self.win.drag_ui.chip.hide();
            self.win.drag_ui.motion = None;
            if !self.shell.holding() {
                self.win.drag_ui.timer.stop();
                self.win.drag_ui.card_key = None;
                self.win.drag_ui.chip_key = None;
                self.win.drag_ui.linear = None;
            }
            return;
        };
        let scale = self.scale_now();
        let look = self.drag_look(app);
        self.sync_preview(app, &d, &look, scale);
        self.sync_chip(&d, &look, scale);
    }

    fn sync_preview(&mut self, app: &AppWindow, d: &DragShown, look: &Look, scale: f32) {
        let Some((r, kind)) = d.preview else {
            self.win.drag_ui.pane.hide();
            self.win.drag_ui.motion = None;
            return;
        };
        let want = (r.x, r.y, r.w, r.h);
        let replace = kind == Kind::Replace;
        let card_key = (d.id.clone(), d.title.clone(), replace, r.w);
        let new_card = self.win.drag_ui.card_key.as_ref() != Some(&card_key);
        if new_card {
            let side = (32.0 * scale).round() as u32;
            let icon = self.drag_icon(&d.id, side);
            self.win.drag_ui.card = Some(drag_overlay::card_art(
                &d.title,
                icon.as_ref(),
                look,
                scale,
                replace,
                (r.w as f32 * 0.86) as i32,
            ));
            self.win.drag_ui.card_key = Some(card_key);
        }
        let now = Instant::now();
        // Without the timer (`--e2e`) or without Windows' animations it is at its box at once.
        let moves = !self.e2e && !app.global::<crate::Motion>().get_reduce();
        let from = self.win.drag_ui.pane.shown;
        if self.win.drag_ui.motion.map_or(from, |m| Some(m.1)) != Some(want) {
            self.win.drag_ui.motion = from.filter(|_| moves).map(|f| (f, want, now));
        }
        let at = match self.win.drag_ui.motion {
            Some((a, b, since)) => {
                let t = now.duration_since(since).as_secs_f32() / MOVE_FOR.as_secs_f32();
                if t >= 1.0 {
                    self.win.drag_ui.motion = None;
                }
                between(a, b, t)
            }
            None => want,
        };
        // Drawn again only when it moved or says something new.
        if from == Some(at) && !new_card {
            return;
        }
        let art = drag_overlay::pane_art(at.2, at.3, scale, look, self.win.drag_ui.card.as_ref());
        self.win
            .drag_ui
            .pane
            .show(self.win.hwnd, at, drag_overlay::pane_margin(scale), &art);
        self.win.drag_ui.chip.raise();
    }

    fn sync_chip(&mut self, d: &DragShown, look: &Look, scale: f32) {
        // Outside the window the chip is a small window: that is what a release makes.
        let window = d.over == Over::Outside;
        let key = (d.id.clone(), d.title.clone(), window);
        if self.win.drag_ui.chip_key.as_ref() != Some(&key) {
            let icon = self.drag_icon(&d.id, (16.0 * scale).round() as u32);
            let art = if window {
                drag_overlay::window_art
            } else {
                drag_overlay::chip_art
            };
            self.win.drag_ui.chip_art = Some(art(&d.title, icon.as_ref(), look, scale));
            self.win.drag_ui.chip_key = Some(key);
            self.win.drag_ui.chip.hide();
        }
        let Some(art) = &self.win.drag_ui.chip_art else {
            return;
        };
        let m = drag_overlay::chip_margin(scale);
        let at = (
            self.win.drag_ui.pointer.0 + (CHIP_AT.0 * scale) as i32,
            self.win.drag_ui.pointer.1 + (CHIP_AT.1 * scale) as i32,
            art.w - 2 * m,
            art.h - 2 * m,
        );
        if self.win.drag_ui.chip.shown != Some(at) {
            self.win.drag_ui.chip.show(self.win.hwnd, at, m, art);
        }
    }

    /// The drag as the e2e reads it.
    pub(crate) fn drag_json(&self) -> serde_json::Value {
        let shown = self.shell.drag_shown();
        serde_json::json!({
            "held": self.shell.holding(),
            "over": shown.as_ref().map(|d| match d.over {
                Over::Sidebar => "sidebar",
                Over::Page => "page",
                Over::Elsewhere => "elsewhere",
                Over::Outside => "outside",
            }),
            "kind": shown.as_ref().and_then(|d| d.preview).map(|(_, k)| format!("{k:?}")),
            "box": shown.as_ref().and_then(|d| d.preview).map(|(r, _)| [r.x, r.y, r.w, r.h]),
            "preview": self.win.drag_ui.pane.facts(),
            "chip": self.win.drag_ui.chip.facts(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_preview_moves_from_one_box_to_the_other() {
        let (a, b) = ((0, 0, 100, 100), (100, 50, 200, 300));
        assert_eq!(between(a, b, 0.0), a);
        assert_eq!(between(a, b, 1.0), b);
        assert_eq!(between(a, b, 2.0), b);
        let mid = between(a, b, 0.5);
        assert!(mid.0 > 50 && mid.0 < 100, "eased out: {mid:?}");
    }
}
