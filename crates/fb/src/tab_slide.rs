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
//! The picture is a mid-size still of the old tab (`thumbs.rs`, kept for the same address and navigation, not
//! older than [`crate::thumbs::MID_AGE`]). No good picture, a different shape of the page area, a loading new page,
//! an overlay, the e2e, reduced motion or the switch turned off: the tab switches at once, as before.
//!
//! The steps are stepped frames: [`Timeline::step`] is called each 16 ms tick with the clock and gives the offset
//! and the fade, so the tests run without a window.

use fb_win::layered::{self, Canvas};
use serde_json::Value;
use windows_sys::Win32::Foundation::{HWND, POINT};
use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
use windows_sys::Win32::UI::WindowsAndMessaging::{DestroyWindow, SW_SHOWNOACTIVATE, ShowWindow};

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
    } else if !g.picture {
        Some("no-picture")
    } else if !g.shape_ok {
        Some("shape")
    } else {
        None
    }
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
    /// The picture is `dy` of the page area's height from where it was (up is negative) and `alpha` strong.
    Frame { dy: f64, alpha: f64 },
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
        Ok(Running {
            hwnd,
            canvas,
            at,
            area,
            to: to.to_string(),
            dir,
            timeline: Timeline::new(now_ms),
        })
    }

    /// One tick: the picture takes its place. Some(why) when it is over (the caller closes it).
    pub fn step(&mut self, now_ms: f64, view_seen: bool) -> Option<&'static str> {
        match self.timeline.step(now_ms, view_seen, self.dir) {
            Step::Hold => None,
            Step::Done(why) => Some(why),
            Step::Frame { dy, alpha } => {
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

    pub fn close(self) {
        // SAFETY: our own window, made in `start`, destroyed once (the canvas drops with `self`).
        unsafe { DestroyWindow(self.hwnd) };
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
    fn every_guard_makes_the_switch_instant_and_all_good_slides() {
        assert_eq!(skip(&all_good()), None);
        let cases: [(Guards, &str); 7] = [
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
            (
                Guards {
                    picture: false,
                    ..all_good()
                },
                "no-picture",
            ),
            (
                Guards {
                    shape_ok: false,
                    ..all_good()
                },
                "shape",
            ),
        ];
        for (g, why) in cases {
            assert_eq!(skip(&g), Some(why));
        }
        // The default (nothing known) never slides.
        assert!(skip(&Guards::default()).is_some());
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
                alpha: 1.0
            }
        );
        // Then the frames: the picture goes further and fades as time passes, never past its end.
        let mut last = (0.0f64, 1.0f64);
        for ms in (16..SLIDE_MS as i32).step_by(16) {
            let Step::Frame { dy, alpha } = t.step(1140.0 + f64::from(ms), true, 1) else {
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
}
