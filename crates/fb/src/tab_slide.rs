//! The tab switch (look pick 9.14C, "Slide by tab order"): when another tab comes to the front, the picture of the
//! tab left lies over the page area for a moment, then slides away and fades, so the new page is revealed under it.
//! A tab lower in the list than the one left pushes the old picture up, a higher one pushes it down (the mockup's
//! direction: a lower tab comes up from below). The mockup's 220 ms are 150 ms here (`Motion.d`).
//!
//! What is made and what is not. The old picture moves and fades; the new page does not move (a view is a child
//! window of the engine and cannot be moved or faded in steps), it is simply there under the old picture. The
//! picture is a layered pop-up owned by the main window, like the still's cover (`still_cover.rs`), but its own
//! thing: the cover has a state machine tied to the overlays, this one to a switch. The pop-up never leaves the page
//! area: each step shows the rows of the picture that are still inside it ([`crop`]) at a faded constant alpha
//! ([`fb_win::layered::Canvas`]), so nothing is painted over the bars.
//!
//! The cover is a mid-size still of the old tab (`thumbs.rs`, kept for the same address and navigation, not older
//! than [`crate::thumbs::MID_AGE`]). When there is none (a tab not yet seen for two seconds, a blank still, a page
//! area of another shape) the cover is a stand-in made here, [`sweep_pixels`]: the ground with a wash of the tab's own
//! colour that is strongest at the edge the move uncovers. So every ordinary switch moves; only an overlay, the
//! e2e, reduced motion, a busy window or the switch turned off make it instant.
//!
//! A thin accent line in the new tab's colour draws along the top edge of the page area while the cover moves
//! ([`line_frame`], a pop-up of its own above the cover).
//!
//! The steps are stepped frames: [`Timeline::step`] is called each 16 ms tick with the clock and gives the offset
//! and the fade, so the tests run without a window.

use fb_win::layered::{self, Canvas};
use serde_json::Value;
use windows_sys::Win32::Foundation::{HWND, POINT};
use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DestroyWindow, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowPos,
    ShowWindow,
};

use crate::still_cover::StillPixels;

/// The `settings.json` key ("Tab switch effect", Settings > General). A missing or broken value is on.
pub const SETTINGS_KEY: &str = "tab_switch_effect";

/// The slide (ms): `Motion.d`'s cap.
pub const SLIDE_MS: f64 = 150.0;
/// The picture lies still at least this long (two ticks) so the new view has been shown under it before it moves.
pub const HOLD_MIN_MS: f64 = 32.0;
/// A picture that cannot be let go because no view shows under it goes without a move after this long.
pub const HOLD_MAX_MS: f64 = 150.0;
/// How far the old picture goes, as a part of the page area's height (the mockup's 25 %).
pub const SHIFT: f64 = 0.25;
/// How much the shape (width over height) of the picture may differ from the page area's.
pub const ASPECT_TOL: f64 = 0.03;
/// The accent line's thickness (device px) and how far it keeps from the page area's sides (the card's round corners).
pub const LINE_PX: i32 = 3;
pub const LINE_INSET: i32 = 10;
/// The rows of the stand-in's pixels (one column, stretched over the page area).
pub const SWEEP_ROWS: u32 = 256;

/// The saved choice: on unless the file says false.
pub fn enabled_from(v: &Value) -> bool {
    v.as_bool().unwrap_or(true)
}

/// Which way the old picture goes: 1 (up) when the new tab is lower in the list, -1 (down) when higher. None when
/// the tabs are not both in the list or are the same.
pub fn direction(from: Option<usize>, to: Option<usize>) -> Option<i32> {
    match (from, to) {
        (Some(f), Some(t)) if t > f => Some(1),
        (Some(f), Some(t)) if t < f => Some(-1),
        _ => None,
    }
}

/// Is the picture's shape the page area's (a picture of a window of another size would be stretched)?
pub fn shape_fits(pic: (u32, u32), area: (i32, i32)) -> bool {
    if pic.0 == 0 || pic.1 == 0 || area.0 <= 0 || area.1 <= 0 {
        return false;
    }
    let p = f64::from(pic.0) / f64::from(pic.1);
    let a = f64::from(area.0) / f64::from(area.1);
    (p - a).abs() / a <= ASPECT_TOL
}

/// What the window knows when a switch could be a slide.
#[derive(Clone, Copy, Debug, Default)]
pub struct Guards {
    /// "Tab switch effect" is on in Settings.
    pub enabled: bool,
    /// The e2e runs (it never moves).
    pub e2e: bool,
    /// Windows' animation effects are off.
    pub reduced: bool,
    /// A good picture of the tab left exists (same page, not old, not blank).
    pub picture: bool,
    /// Its shape is the page area's.
    pub shape_ok: bool,
    /// Both tabs are in the list and differ ([`direction`] gave one).
    pub placed: bool,
    /// Another cover, the sidebar's slide or a Ctrl walk is under way, or the page area is gone.
    pub busy: bool,
}

/// Why the switch is instant, or None when it may slide.
pub fn skip(g: &Guards) -> Option<&'static str> {
    if !g.enabled {
        Some("off")
    } else if g.e2e {
        Some("e2e")
    } else if g.reduced {
        Some("reduced")
    } else if g.busy {
        Some("busy")
    } else if !g.placed {
        Some("no-place")
    } else {
        None
    }
}

/// What lies over the page area while it moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CoverKind {
    /// The still of the old page.
    Picture,
    /// The stand-in: ground and the tab's own colour ([`sweep_pixels`]).
    Sweep,
}

/// The real picture when there is a good one of the right shape, else the stand-in.
pub fn cover_kind(g: &Guards) -> CoverKind {
    if g.picture && g.shape_ok {
        CoverKind::Picture
    } else {
        CoverKind::Sweep
    }
}

/// The word the colours are keyed by: the page's host, else its title (as the site's letter mark does).
pub fn colour_key(url: &str, title: &str) -> String {
    let host = crate::page_look::host_of(url);
    if host.is_empty() {
        title.to_string()
    } else {
        host
    }
}

/// The stand-in cover: one column of [`SWEEP_ROWS`] opaque pixels (BGRA), stretched over the page area. The ground
/// is washed with `accent`, faint at the far side and strongest in a band at the edge the move uncovers (the bottom
/// when the cover goes up, `dir` 1; the top when it goes down).
pub fn sweep_pixels(
    accent: (u8, u8, u8),
    ground: [u8; 3],
    dir: i32,
) -> crate::still_cover::StillPixels {
    let n = SWEEP_ROWS as usize;
    let mut bgra = Vec::with_capacity(n * 4);
    for y in 0..n {
        let t = y as f64 / (n - 1) as f64;
        let e = if dir >= 0 { t } else { 1.0 - t };
        let band = ((e - 0.93) / 0.07).clamp(0.0, 1.0);
        let a = 0.04 + 0.30 * e * e + 0.30 * band;
        let mix = |g: u8, c: u8| {
            (f64::from(g) * (1.0 - a) + f64::from(c) * a)
                .round()
                .clamp(0.0, 255.0) as u8
        };
        bgra.extend_from_slice(&[
            mix(ground[2], accent.2),
            mix(ground[1], accent.1),
            mix(ground[0], accent.0),
            255,
        ]);
    }
    crate::still_cover::StillPixels {
        w: 1,
        h: i32::try_from(SWEEP_ROWS).unwrap_or(256),
        bgra,
    }
}

/// The accent line at progress `k` (0 to 1) of the move, over a page area `area_w` wide: it draws from the left
/// edge, fast at first, and fades out in the last 40 %. None when there is nothing to show.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LineFrame {
    /// Where it starts, from the area's left.
    pub x: i32,
    pub w: i32,
    pub alpha: f64,
}

pub fn line_frame(k: f64, area_w: i32) -> Option<LineFrame> {
    let inner = area_w - 2 * LINE_INSET;
    if inner <= 0 {
        return None;
    }
    let w = (f64::from(inner) * ease_out(k)).round() as i32;
    let fade = ((k - 0.6) / 0.4).clamp(0.0, 1.0);
    let alpha = 1.0 - fade * fade;
    (w > 0 && alpha > 0.01).then_some(LineFrame {
        x: LINE_INSET,
        w,
        alpha,
    })
}

/// The line's pixels: `w` by [`LINE_PX`], premultiplied BGRA of `accent` at `alpha`.
pub fn line_pixels(accent: (u8, u8, u8), w: i32, alpha: f64) -> Vec<u8> {
    let a = alpha.clamp(0.0, 1.0);
    let pm = |c: u8| (f64::from(c) * a).round() as u8;
    let px = [pm(accent.2), pm(accent.1), pm(accent.0), alpha8(a)];
    let n = usize::try_from(w.max(0) * LINE_PX).unwrap_or(0);
    px.iter().copied().cycle().take(n * 4).collect()
}

/// The ease of the slide: fast at first, slow at the end.
pub fn ease_out(k: f64) -> f64 {
    let u = 1.0 - k.clamp(0.0, 1.0);
    1.0 - u * u * u
}

/// What one tick shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Step {
    /// The picture lies as it was shown.
    Hold,
    /// The picture is `dy` of the page area's height from where it was (up is negative) and `alpha` strong; the
    /// move is `k` (0 to 1) through.
    Frame { dy: f64, alpha: f64, k: f64 },
    /// It is over: why.
    Done(&'static str),
}

/// The clock of one slide: a hold, then the move.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Timeline {
    start: f64,
    moved_at: Option<f64>,
}

impl Timeline {
    pub fn new(now_ms: f64) -> Self {
        Self {
            start: now_ms,
            moved_at: None,
        }
    }

    /// One tick at `now_ms`. `view_seen`: a page's view shows over the page area (the new one is up). `dir` is
    /// [`direction`]'s. The move starts at the first tick after [`HOLD_MIN_MS`] that sees the view; a view that is
    /// not seen by [`HOLD_MAX_MS`] ends the picture with no move.
    pub fn step(&mut self, now_ms: f64, view_seen: bool, dir: i32) -> Step {
        let held = now_ms - self.start;
        let from = match self.moved_at {
            Some(t) => t,
            None if held >= HOLD_MIN_MS && view_seen => {
                self.moved_at = Some(now_ms);
                now_ms
            }
            None if held >= HOLD_MAX_MS => return Step::Done("no-view"),
            None => return Step::Hold,
        };
        let k = (now_ms - from) / SLIDE_MS;
        if k >= 1.0 {
            return Step::Done("done");
        }
        let e = ease_out(k);
        Step::Frame {
            dy: -f64::from(dir.signum()) * SHIFT * e,
            alpha: 1.0 - e,
            k,
        }
    }
}

/// The rows of a picture `h` rows high that are inside the page area when it is `dy` (of `h`) from its place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Crop {
    /// Where the first shown row goes, from the area's top.
    pub top: i32,
    /// The first row of the picture shown.
    pub src_y: i32,
    pub rows: i32,
}

/// The part of the picture that stays in the area (None when none does).
pub fn crop(h: i32, dy: f64) -> Option<Crop> {
    let shift = (dy * f64::from(h)).round() as i32;
    let rows = h - shift.abs();
    if h <= 0 || rows <= 0 {
        return None;
    }
    Some(if shift < 0 {
        Crop {
            top: 0,
            src_y: -shift,
            rows,
        }
    } else {
        Crop {
            top: shift,
            src_y: 0,
            rows,
        }
    })
}

/// The constant alpha of a fade, 0 to 255.
pub fn alpha8(alpha: f64) -> u8 {
    (alpha.clamp(0.0, 1.0) * 255.0).round() as u8
}

const CLASS: &[u16] = &[
    b'F' as u16,
    b'b' as u16,
    b'T' as u16,
    b'a' as u16,
    b'b' as u16,
    b'S' as u16,
    b'l' as u16,
    b'i' as u16,
    b'd' as u16,
    b'e' as u16,
    0,
];

const LINE_CLASS: &[u16] = &[
    b'F' as u16,
    b'b' as u16,
    b'T' as u16,
    b'a' as u16,
    b'b' as u16,
    b'L' as u16,
    b'i' as u16,
    b'n' as u16,
    b'e' as u16,
    0,
];

/// A slide on the screen.
pub struct Running {
    hwnd: HWND,
    canvas: Canvas,
    at: POINT,
    /// The page area (client px of the owner) it covers.
    pub area: (i32, i32, i32, i32),
    /// The tab now in front: another one ends the slide.
    pub to: String,
    dir: i32,
    timeline: Timeline,
    /// The accent line's pop-up, made hidden, shown at its first frame, and the colour it draws in.
    line: Option<HWND>,
    line_shown: bool,
    accent: (u8, u8, u8),
}

impl Running {
    /// Lays the picture over the page area `(x, y, w, h)` (client px of `owner`), whole, now. Err with why not (the
    /// tab then switches at once).
    pub fn start(
        owner: isize,
        area: (i32, i32, i32, i32),
        (_from, to): (&str, &str),
        dir: i32,
        still: &StillPixels,
        accent: (u8, u8, u8),
        now_ms: f64,
    ) -> Result<Running, &'static str> {
        let (x, y, w, h) = area;
        let px = still.sized(w, h).ok_or("no-area")?;
        let canvas = Canvas::new(w, h, &px).ok_or("no-picture")?;
        let mut at = POINT { x, y };
        // SAFETY: a plain query on our own window; `at` is a valid in-out value.
        if unsafe { ClientToScreen(owner as HWND, &raw mut at) } == 0 {
            return Err("no-place");
        }
        let hwnd = layered::create_overlay(CLASS, owner, (at.x, at.y, w, h)).ok_or("no-window")?;
        if canvas.show(hwnd as isize, at, 0, h, 255).is_err() {
            // SAFETY: the window made above, destroyed once.
            unsafe { DestroyWindow(hwnd) };
            return Err("no-picture");
        }
        // SAFETY: our own window, shown without activation; it is let go by `close`.
        unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
        // The line's window: made hidden; a failure only means no line.
        let line = layered::create_overlay(
            LINE_CLASS,
            owner,
            (
                at.x + LINE_INSET,
                at.y,
                (w - 2 * LINE_INSET).max(1),
                LINE_PX,
            ),
        );
        Ok(Running {
            hwnd,
            canvas,
            at,
            area,
            to: to.to_string(),
            dir,
            timeline: Timeline::new(now_ms),
            line,
            line_shown: false,
            accent,
        })
    }

    /// One tick: the picture takes its place. Some(why) when it is over (the caller closes it).
    pub fn step(&mut self, now_ms: f64, view_seen: bool) -> Option<&'static str> {
        match self.timeline.step(now_ms, view_seen, self.dir) {
            Step::Hold => None,
            Step::Done(why) => Some(why),
            Step::Frame { dy, alpha, k } => {
                self.draw_line(k);
                let c = crop(self.area.3, dy)?;
                let at = POINT {
                    x: self.at.x,
                    y: self.at.y + c.top,
                };
                match self
                    .canvas
                    .show(self.hwnd as isize, at, c.src_y, c.rows, alpha8(alpha))
                {
                    Ok(()) => None,
                    Err(_) => Some("no-picture"),
                }
            }
        }
    }

    /// The accent line at the move's progress `k`. It is shown above the cover at its first frame.
    fn draw_line(&mut self, k: f64) {
        let Some(line) = self.line else {
            return;
        };
        let Some(f) = line_frame(k, self.area.2) else {
            if self.line_shown {
                // SAFETY: our own window, hidden.
                unsafe { ShowWindow(line, 0) };
                self.line_shown = false;
            }
            return;
        };
        let at = POINT {
            x: self.at.x + f.x,
            y: self.at.y,
        };
        let px = line_pixels(self.accent, f.w, f.alpha);
        if layered::put_pixels(line as isize, at, f.w, LINE_PX, &px).is_err() {
            return;
        }
        if !self.line_shown {
            // SAFETY: our own two windows. The cover is put just under the line, so the line is seen over the
            // cover's top rows (a plain show leaves the order to the system).
            unsafe {
                ShowWindow(line, SW_SHOWNOACTIVATE);
                SetWindowPos(
                    self.hwnd,
                    line,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
            self.line_shown = true;
        }
    }

    pub fn close(self) {
        // SAFETY: our own windows, made in `start`, destroyed once (the canvas drops with `self`).
        unsafe {
            if let Some(line) = self.line {
                DestroyWindow(line);
            }
            DestroyWindow(self.hwnd);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn all_good() -> Guards {
        Guards {
            enabled: true,
            e2e: false,
            reduced: false,
            picture: true,
            shape_ok: true,
            placed: true,
            busy: false,
        }
    }

    #[test]
    fn every_guard_makes_the_switch_instant_and_all_good_moves() {
        assert_eq!(skip(&all_good()), None);
        let cases: [(Guards, &str); 5] = [
            (
                Guards {
                    enabled: false,
                    ..all_good()
                },
                "off",
            ),
            (
                Guards {
                    e2e: true,
                    ..all_good()
                },
                "e2e",
            ),
            (
                Guards {
                    reduced: true,
                    ..all_good()
                },
                "reduced",
            ),
            (
                Guards {
                    busy: true,
                    ..all_good()
                },
                "busy",
            ),
            (
                Guards {
                    placed: false,
                    ..all_good()
                },
                "no-place",
            ),
        ];
        for (g, why) in cases {
            assert_eq!(skip(&g), Some(why));
        }
        // The default (nothing known) never moves.
        assert!(skip(&Guards::default()).is_some());
    }

    #[test]
    fn no_picture_or_a_wrong_shape_still_moves_with_the_stand_in() {
        // The old rule: no good picture meant an instant switch, which is what Max saw on every ordinary switch.
        assert_eq!(cover_kind(&all_good()), CoverKind::Picture);
        for g in [
            Guards {
                picture: false,
                ..all_good()
            },
            Guards {
                shape_ok: false,
                ..all_good()
            },
            Guards {
                picture: false,
                shape_ok: false,
                ..all_good()
            },
        ] {
            assert_eq!(skip(&g), None, "still moves");
            assert_eq!(cover_kind(&g), CoverKind::Sweep);
        }
    }

    #[test]
    fn the_setting_is_on_unless_it_says_false() {
        assert!(enabled_from(&Value::Null));
        assert!(enabled_from(&json!("no")));
        assert!(enabled_from(&json!(true)));
        assert!(!enabled_from(&json!(false)));
    }

    #[test]
    fn a_lower_tab_pushes_the_picture_up_and_a_higher_one_down() {
        assert_eq!(direction(Some(1), Some(3)), Some(1));
        assert_eq!(direction(Some(3), Some(1)), Some(-1));
        assert_eq!(direction(Some(2), Some(2)), None);
        assert_eq!(direction(None, Some(2)), None);
        assert_eq!(direction(Some(2), None), None);
        let mut up = Timeline::new(0.0);
        up.step(HOLD_MIN_MS, true, 1);
        let Step::Frame { dy, .. } = up.step(HOLD_MIN_MS + 100.0, true, 1) else {
            panic!("a frame");
        };
        assert!(dy < 0.0, "up is negative");
        let mut down = Timeline::new(0.0);
        down.step(HOLD_MIN_MS, true, -1);
        let Step::Frame { dy, .. } = down.step(HOLD_MIN_MS + 100.0, true, -1) else {
            panic!("a frame");
        };
        assert!(dy > 0.0);
    }

    #[test]
    fn the_shape_must_be_the_areas() {
        assert!(shape_fits((1280, 800), (1000, 625)));
        assert!(shape_fits((1280, 800), (1000, 630)));
        assert!(!shape_fits((1280, 800), (1000, 800)));
        assert!(!shape_fits((0, 800), (1000, 800)));
        assert!(!shape_fits((1280, 800), (0, 0)));
    }

    #[test]
    fn the_picture_holds_then_moves_in_steps_of_at_most_the_cap_and_ends() {
        let mut t = Timeline::new(1000.0);
        // Held while the time is short, even when a view shows.
        assert_eq!(t.step(1000.0, true, 1), Step::Hold);
        assert_eq!(t.step(1016.0, true, 1), Step::Hold);
        // Held while no view shows, until the hold's cap.
        assert_eq!(t.step(1100.0, false, 1), Step::Hold);
        // The first tick that sees a view and is late enough starts the move at its own time.
        let first = t.step(1040.0 + 100.0, true, 1);
        assert_eq!(
            first,
            Step::Frame {
                dy: 0.0,
                alpha: 1.0,
                k: 0.0
            }
        );
        // Then the frames: the picture goes further and fades as time passes, never past its end.
        let mut last = (0.0f64, 1.0f64);
        for ms in (16..SLIDE_MS as i32).step_by(16) {
            let Step::Frame { dy, alpha, .. } = t.step(1140.0 + f64::from(ms), true, 1) else {
                panic!("a frame at {ms}");
            };
            assert!(dy <= last.0 && alpha <= last.1, "monotonic at {ms}");
            assert!(dy >= -SHIFT && (0.0..=1.0).contains(&alpha));
            last = (dy, alpha);
        }
        assert!(last.1 < 0.1, "nearly gone by the end");
        // The whole move is the cap or less.
        assert_eq!(t.step(1140.0 + SLIDE_MS, true, 1), Step::Done("done"));
        const { assert!(SLIDE_MS <= 150.0 && HOLD_MAX_MS <= 150.0) };
    }

    #[test]
    fn a_view_never_seen_ends_the_picture_with_no_move() {
        let mut t = Timeline::new(0.0);
        assert_eq!(t.step(HOLD_MAX_MS - 1.0, false, 1), Step::Hold);
        assert_eq!(t.step(HOLD_MAX_MS, false, 1), Step::Done("no-view"));
    }

    #[test]
    fn the_crop_keeps_the_rows_inside_the_area() {
        assert_eq!(
            crop(800, 0.0),
            Some(Crop {
                top: 0,
                src_y: 0,
                rows: 800
            })
        );
        // Up by a quarter: the top quarter of the picture is gone, the rest sits at the top.
        assert_eq!(
            crop(800, -0.25),
            Some(Crop {
                top: 0,
                src_y: 200,
                rows: 600
            })
        );
        // Down by a quarter: the bottom quarter is gone, the rest sits a quarter lower.
        assert_eq!(
            crop(800, 0.25),
            Some(Crop {
                top: 200,
                src_y: 0,
                rows: 600
            })
        );
        // Out of the area altogether, or nothing to cut.
        assert_eq!(crop(800, 1.0), None);
        assert_eq!(crop(0, 0.1), None);
        // The window never leaves the area: top + rows <= h.
        for k in -10..=10 {
            let c = crop(333, f64::from(k) * 0.025).expect("inside");
            assert!(c.top >= 0 && c.top + c.rows <= 333 && c.src_y + c.rows <= 333);
        }
    }

    #[test]
    fn the_fade_is_a_constant_alpha() {
        assert_eq!(alpha8(1.0), 255);
        assert_eq!(alpha8(0.0), 0);
        assert_eq!(alpha8(2.0), 255);
        assert_eq!(alpha8(-1.0), 0);
        assert!(ease_out(0.5) > 0.5 && ease_out(1.0) == 1.0 && ease_out(0.0) == 0.0);
    }

    // ---- the stand-in, the accent line and the pictures of the frames ----

    #[test]
    fn the_sweep_is_ground_washed_most_at_the_uncovered_edge() {
        let ground = [0x17, 0x17, 0x17];
        let accent = (0x30, 0x90, 0xf0);
        let up = sweep_pixels(accent, ground, 1);
        assert_eq!((up.w, up.h), (1, SWEEP_ROWS as i32));
        assert_eq!(up.bgra.len(), SWEEP_ROWS as usize * 4);
        let px = |s: &crate::still_cover::StillPixels, y: usize| {
            let i = y * 4;
            [s.bgra[i + 2], s.bgra[i + 1], s.bgra[i], s.bgra[i + 3]]
        };
        // Going up the bottom is uncovered: it is the strongest and bluest, the top is the ground.
        let (top, bottom) = (px(&up, 0), px(&up, SWEEP_ROWS as usize - 1));
        assert_eq!(top[3], 255);
        assert!(
            top[2] < 0x30 && bottom[2] > top[2] + 60,
            "{top:?} {bottom:?}"
        );
        // Going down it is the other way round.
        let down = sweep_pixels(accent, ground, -1);
        assert_eq!(px(&down, 0), bottom);
        assert_eq!(px(&down, SWEEP_ROWS as usize - 1), top);
        // On a light ground the wash darkens towards the colour, never leaves the byte range.
        let light = sweep_pixels(accent, [0xf5, 0xf2, 0xeb], 1);
        assert!(px(&light, 255)[0] < 0xf5);
        assert!(light.sized(900, 600).is_some());
    }

    #[test]
    fn the_accent_line_draws_across_then_fades_inside_the_move() {
        assert_eq!(line_frame(0.0, 1000), None, "nothing at the start");
        let mut last = 0;
        for i in 1..=9 {
            let f = line_frame(f64::from(i) / 10.0, 1000).expect("line");
            assert!(f.w >= last && f.x == LINE_INSET && f.x + f.w <= 1000 - LINE_INSET);
            last = f.w;
        }
        // Fully drawn, full strength, by the time the fade starts; gone at the end.
        let near = line_frame(0.6, 1000).expect("line");
        assert!(near.alpha > 0.99 && near.w > 700);
        assert_eq!(line_frame(1.0, 1000), None);
        assert_eq!(line_frame(0.5, 15), None, "no room");
        let px = line_pixels((200, 100, 50), 4, 0.5);
        assert_eq!(px.len(), 4 * LINE_PX as usize * 4);
        assert_eq!(&px[..4], &[25, 50, 100, 128], "premultiplied BGRA");
    }

    #[test]
    fn a_pages_accent_is_its_own_bright_colour() {
        let key = colour_key("https://www.example.com/a", "Example");
        assert_eq!(key, "example.com");
        assert_eq!(colour_key("about:blank", "Blank"), "Blank");
        let (m, a) = (
            crate::page_look::mark_colour(&key),
            crate::page_look::accent_colour(&key),
        );
        assert_ne!(m, a);
        assert!(
            u32::from(a.0) + u32::from(a.1) + u32::from(a.2) > 300,
            "bright: {a:?}"
        );
    }

    /// A page made of blocks, as a test picture: `look` 0 is a pale article, 1 a dark dashboard.
    fn fake_page(w: i32, h: i32, look: u8) -> Vec<u8> {
        let (bg, bar, ink, hero) = if look == 0 {
            (
                [0xf6, 0xf3, 0xec],
                [0x2a, 0x4b, 0x7c],
                [0x6b, 0x69, 0x64],
                [0xe3, 0xb5, 0x5a],
            )
        } else {
            (
                [0x12, 0x14, 0x1a],
                [0x1d, 0x23, 0x30],
                [0x58, 0x62, 0x78],
                [0x2f, 0xa8, 0x7e],
            )
        };
        let mut px = vec![0u8; (w * h * 4) as usize];
        let mut rect = |x0: i32, y0: i32, x1: i32, y1: i32, c: [u8; 3]| {
            for y in y0.max(0)..y1.min(h) {
                for x in x0.max(0)..x1.min(w) {
                    let i = ((y * w + x) * 4) as usize;
                    px[i..i + 4].copy_from_slice(&[c[2], c[1], c[0], 255]);
                }
            }
        };
        rect(0, 0, w, h, bg);
        rect(0, 0, w, h / 9, bar);
        if look == 0 {
            rect(w / 10, h / 6, w * 9 / 10, h * 2 / 5, hero);
            for n in 0..7 {
                let y = h * 9 / 20 + n * h / 14;
                rect(
                    w / 10,
                    y,
                    w / 10 + (w * 8 / 10) * (9 - n % 3) / 10,
                    y + h / 40,
                    ink,
                );
            }
        } else {
            for c in 0..3 {
                let x = w / 14 + c * w * 3 / 10;
                rect(x, h / 6, x + w / 4, h / 2, bar);
                rect(x + w / 40, h / 4, x + w / 4 - w / 40, h / 4 + h / 14, hero);
                rect(x + w / 40, h * 2 / 5, x + w / 6, h * 2 / 5 + h / 40, ink);
            }
            for n in 0..4 {
                let y = h * 11 / 20 + n * h / 11;
                rect(w / 14, y, w * 13 / 14, y + h / 16, bar);
                rect(w / 12, y + h / 40, w / 3, y + h / 40 + h / 70, ink);
            }
        }
        px
    }

    /// What the layered windows put on the screen at one step, composed by hand with the same maths: the new page
    /// under, the cover cropped by [`crop`] at the constant alpha, the accent line above it.
    fn compose(
        under: &[u8],
        cover: &[u8],
        (w, h): (i32, i32),
        step: Step,
        line: Option<(LineFrame, (u8, u8, u8))>,
    ) -> Vec<u8> {
        let mut out = under.to_vec();
        if let Step::Hold = step {
            out.copy_from_slice(cover);
        }
        if let Step::Frame { dy, alpha, .. } = step
            && let Some(c) = crop(h, dy)
        {
            let a = f64::from(alpha8(alpha)) / 255.0;
            for r in 0..c.rows {
                for x in 0..w {
                    for ch in 0..3 {
                        let s = f64::from(cover[(((c.src_y + r) * w + x) * 4 + ch) as usize]);
                        let i = (((c.top + r) * w + x) * 4 + ch) as usize;
                        out[i] = (s * a + f64::from(out[i]) * (1.0 - a)).round() as u8;
                    }
                }
            }
        }
        if let Some((f, acc)) = line {
            let a = f.alpha;
            for r in 0..LINE_PX {
                for x in f.x..f.x + f.w {
                    let i = ((r * w + x) * 4) as usize;
                    for (ch, c) in [acc.2, acc.1, acc.0].into_iter().enumerate() {
                        out[i + ch] =
                            (f64::from(c) * a + f64::from(out[i + ch]) * (1.0 - a)).round() as u8;
                    }
                }
            }
        }
        out
    }

    /// The frames of one switch on the 16 ms clock: the cover held, the first move step, three moving, the last one,
    /// then the end (the new page alone). Returns the composed pictures.
    fn run_frames(
        under: &[u8],
        cover: &[u8],
        size: (i32, i32),
        dir: i32,
        accent: (u8, u8, u8),
    ) -> Vec<Vec<u8>> {
        let mut t = Timeline::new(0.0);
        let mut shots = Vec::new();
        for tick in 0..=14 {
            let now = f64::from(tick) * 16.0;
            let step = t.step(now, true, dir);
            let line = match step {
                Step::Frame { k, .. } => line_frame(k, size.0).map(|f| (f, accent)),
                _ => None,
            };
            if [0, 2, 3, 4, 6, 8, 10].contains(&tick) || matches!(step, Step::Done(_)) {
                shots.push(compose(under, cover, size, step, line));
            }
            if matches!(step, Step::Done(_)) {
                break;
            }
        }
        shots
    }

    /// Frames side by side, 4 to a row, with a gap.
    fn sheet(frames: &[Vec<u8>], (w, h): (i32, i32)) -> (u32, u32, Vec<u8>) {
        let (cols, gap) = (4, 8);
        let rows = (frames.len() as i32 + cols - 1) / cols;
        let (sw, sh) = (cols * w + (cols + 1) * gap, rows * h + (rows + 1) * gap);
        let mut out = vec![0u8; (sw * sh * 4) as usize];
        for p in out.as_chunks_mut::<4>().0.iter_mut() {
            p.copy_from_slice(&[0x50, 0x50, 0x50, 255]);
        }
        for (n, f) in frames.iter().enumerate() {
            let (cx, cy) = (n as i32 % cols, n as i32 / cols);
            for y in 0..h {
                for x in 0..w {
                    let s = ((y * w + x) * 4) as usize;
                    let d =
                        (((cy * (h + gap) + gap + y) * sw + cx * (w + gap) + gap + x) * 4) as usize;
                    // BGRA to RGBA for the PNG.
                    out[d] = f[s + 2];
                    out[d + 1] = f[s + 1];
                    out[d + 2] = f[s];
                    out[d + 3] = 255;
                }
            }
        }
        (sw as u32, sh as u32, out)
    }

    fn save_sheet(name: &str, frames: &[Vec<u8>], size: (i32, i32)) {
        let (w, h, px) = sheet(frames, size);
        assert!(px.chunks(4).any(|p| p[0] != 0x50));
        if let Ok(dir) = std::env::var("FB_LOOK_SHOT_DIR") {
            let path = std::path::Path::new(&dir).join(format!("{name}.png"));
            let file = std::fs::File::create(path).expect("png file");
            let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w, h);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            enc.write_header()
                .expect("png header")
                .write_image_data(&px)
                .expect("png data");
        }
    }

    /// Picture sheets of a switch between two different test pages (set `FB_LOOK_SHOT_DIR` to keep them).
    #[test]
    fn the_frames_of_a_switch_between_two_pages_are_a_slide_a_fade_and_a_line() {
        let size = (360, 225);
        let page_a = fake_page(size.0, size.1, 0);
        let page_b = fake_page(size.0, size.1, 1);
        let accent = crate::page_look::accent_colour("b.example");
        // A real picture of page A is the cover, page B lies under it (the tab moved to is lower: up).
        let shots = run_frames(&page_b, &page_a, size, 1, accent);
        assert!(shots.len() >= 7, "{} frames", shots.len());
        assert_eq!(shots[0], page_a, "held: the old page, whole");
        assert_eq!(shots.last(), Some(&page_b), "the end: the new page alone");
        let diff = |a: &[u8], b: &[u8]| a.iter().zip(b).filter(|(x, y)| x != y).count();
        // The first move step is the old page still (dy 0, full) but for the line; the middle is neither page.
        let mid = &shots[3];
        assert!(
            diff(mid, &page_a) > 5_000 && diff(mid, &page_b) > 5_000,
            "a blend"
        );
        // The line is in the top rows in the accent colour while it is drawn.
        let top = &mid[..(size.0 * 4) as usize];
        let (ar, ag, ab) = accent;
        let near =
            |p: &[u8]| p[2].abs_diff(ar) < 40 && p[1].abs_diff(ag) < 40 && p[0].abs_diff(ab) < 40;
        assert!(top.chunks(4).any(near), "an accent pixel on the top row");
        save_sheet("m2-picture-up", &shots, size);

        // The stand-in over page A (no picture of the old page): washed ground, going down, on a light page.
        let ground = [0xf6, 0xf3, 0xec];
        let sw = sweep_pixels(crate::page_look::accent_colour("a.example"), ground, -1);
        let cover = sw.sized(size.0, size.1).expect("sized").into_owned();
        let shots = run_frames(
            &page_a,
            &cover,
            size,
            -1,
            crate::page_look::accent_colour("b.example"),
        );
        assert_eq!(shots[0], cover);
        assert_eq!(shots.last(), Some(&page_a));
        save_sheet("m2-sweep-down-light", &shots, size);

        // Over a dark page, going up.
        let sw = sweep_pixels(
            crate::page_look::accent_colour("c.example"),
            [0x12, 0x14, 0x1a],
            1,
        );
        let cover = sw.sized(size.0, size.1).expect("sized").into_owned();
        let shots = run_frames(
            &page_b,
            &cover,
            size,
            1,
            crate::page_look::accent_colour("d.example"),
        );
        save_sheet("m2-sweep-up-dark", &shots, size);
    }
}
