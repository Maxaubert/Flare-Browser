//! The terminal's text cursor for screen magnifiers (plan PR 27). Max, 2026-12-07, verbatim: "when you type to claude
//! theres no caret for magnifiers to follow, normal people wont notice the issue, but magnifiers cant follow as you
//! type, we had this issue in flare before as well but weve fixed it there".
//!
//! Flare's fix, copied: the window with the keys keeps a hidden Win32 caret (`fb_win::system_caret`) at the cell the
//! cursor is in, so Windows Magnifier, Narrator and the rest follow typing (`GetGUIThreadInfo`'s `rcCaret` and the
//! `OBJID_CARET` location events). Flare places it where it puts the IME (`flare/src/ime.rs`): the cursor's cell, read
//! whether the cursor is shown or not (Claude Code hides it and draws its own), held on the input line by the caret
//! hold (`fb_term::caret_hold`, Prism's termCaretHold): after a key, output that parks the cursor higher up (a
//! streaming answer, a status line redrawn) does not pull the caret off the line being typed. The cursor's stops
//! while output is parsed are kept per tab ([`CursorStop`]), so a key's echo that no frame showed still holds it
//! (Flare's rule 1206).
//!
//! This file is the pure part (the hold, the cell's place); `term_glue.rs` drives it each tick of the panel.

use std::sync::OnceLock;
use std::time::Instant;

use fb_render::metrics::{CellMetrics, cell_origin};
use fb_term::caret_hold::{
    CaretHoldState, CaretPos, initial_caret_hold, on_caret_key, on_caret_move, release_caret_hold,
};

/// Where the cursor stood when one read of output was parsed (screen line, column, and when). A frame may show only
/// the last of several stops; the hold needs each.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CursorStop {
    pub line: i32,
    pub col: usize,
    pub at: Instant,
}

/// The most stops a tab keeps between two ticks.
pub const STOPS_KEPT: usize = 64;

/// The clock the hold runs on: milliseconds since the first use (an `Instant` before it reads 0).
fn base() -> Instant {
    static BASE: OnceLock<Instant> = OnceLock::new();
    *BASE.get_or_init(Instant::now)
}

/// `t` on the hold's clock.
pub fn ms_at(t: Instant) -> i64 {
    i64::try_from(t.saturating_duration_since(base()).as_millis()).unwrap_or(i64::MAX)
}

/// Now on the hold's clock.
pub fn now_ms() -> i64 {
    ms_at(Instant::now())
}

/// A tab's stops as the hold reads them.
pub fn hold_stops(stops: &[CursorStop]) -> Vec<(CaretPos, i64)> {
    stops
        .iter()
        .map(|s| {
            (
                CaretPos {
                    line: i64::from(s.line),
                    x: s.col as i64,
                },
                ms_at(s.at),
            )
        })
        .collect()
}

/// The caret hold as the panel drives it: a key opens the window, each tick reports the cursor (Flare's
/// `CaretFollower`).
#[derive(Clone, Copy, Debug)]
pub struct CaretFollower {
    state: CaretHoldState,
    key_ms: i64,
}

impl CaretFollower {
    pub fn new() -> Self {
        Self {
            state: initial_caret_hold(),
            key_ms: i64::MIN,
        }
    }

    /// A key was typed at `now_ms`: the 250 ms hold window opens.
    pub fn on_key(&mut self, now_ms: i64) {
        self.state = on_caret_key(&self.state, now_ms);
        self.key_ms = now_ms;
    }

    /// The cursor's stops since the last tick. Each stop made after the last key is taken as a write's end, in order.
    pub fn on_stops(&mut self, stops: &[(CaretPos, i64)]) {
        for &(pos, at_ms) in stops {
            if at_ms >= self.key_ms {
                let (next, _) = on_caret_move(&self.state, pos, at_ms);
                self.state = next;
            }
        }
    }

    /// Each tick: the position the caret goes to. `release` is true on the alternate screen, after a resize, or on a
    /// scrolled-back view: the hold is let go and the real cursor wins.
    pub fn on_frame(&mut self, cursor: CaretPos, release: bool, now_ms: i64) -> CaretPos {
        if release {
            self.state = release_caret_hold();
            return cursor;
        }
        let (next, hold) = on_caret_move(&self.state, cursor, now_ms);
        self.state = next;
        hold.unwrap_or(cursor)
    }
}

impl Default for CaretFollower {
    fn default() -> Self {
        Self::new()
    }
}

/// The body's corner in the window's client area, device px, from its logical place and the window's scale.
pub fn body_origin(x: f32, y: f32, scale: f32) -> (i32, i32) {
    let s = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    ((x * s).round() as i32, (y * s).round() as i32)
}

/// The row of the view a screen `line` shows on, the view scrolled back `offset` lines, in a view of `rows`.
pub fn view_row(line: i64, offset: usize, rows: usize) -> usize {
    let r = line.saturating_add(i64::try_from(offset).unwrap_or(i64::MAX));
    let last = i64::try_from(rows.max(1) - 1).unwrap_or(0);
    usize::try_from(r.clamp(0, last)).unwrap_or(0)
}

/// The caret's place for the cell at view `row`, `col`: its top left in the window's client area and its height,
/// device px (the cell's origin as the painter draws it, padding included, plus the body's corner).
pub fn caret_rect(row: usize, col: usize, m: &CellMetrics, origin: (i32, i32)) -> (i32, i32, i32) {
    let (x, y) = cell_origin(col, row, m);
    (
        x + origin.0,
        y + origin.1,
        i32::try_from(m.cell_h).unwrap_or(i32::MAX),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use fb_render::metrics::{FontUnits, cell_metrics};

    const SCALES: [f32; 8] = [1.0, 1.25, 1.5, 1.75, 2.0, 2.25, 2.5, 3.0];

    fn cascadia() -> FontUnits {
        FontUnits {
            units_per_em: 2048.0,
            ascent: 1900.0,
            descent: -480.0,
            leading: 0.0,
            advance: 1200.0,
        }
    }

    fn pos(line: i64, x: i64) -> CaretPos {
        CaretPos { line, x }
    }

    /// The caret is the cell the painter draws at every scale: its origin, padding included, plus the body's corner;
    /// one column on is one cell's advance on, one row down one cell's height down.
    #[test]
    fn the_caret_is_the_cell_at_every_scale() {
        for scale in SCALES {
            let m = cell_metrics(&cascadia(), scale);
            let origin = body_origin(612.5, 88.0, scale);
            let (x, y, h) = caret_rect(2, 3, &m, origin);
            let (cx, cy) = cell_origin(3, 2, &m);
            assert_eq!((x, y), (cx + origin.0, cy + origin.1), "scale {scale}");
            assert_eq!(h, m.cell_h as i32, "scale {scale}");
            assert_eq!(y, m.padding as i32 + 2 * m.cell_h as i32 + origin.1);
            let (x4, _, _) = caret_rect(2, 4, &m, origin);
            assert!(
                (x4 - x - m.cell_w as i32).abs() <= 1,
                "scale {scale}: {x} -> {x4}, cell {}",
                m.cell_w
            );
            let (_, y3, _) = caret_rect(3, 3, &m, origin);
            assert_eq!(y3 - y, m.cell_h as i32);
        }
    }

    #[test]
    fn the_body_corner_is_its_logical_place_times_the_scale() {
        assert_eq!(body_origin(100.0, 40.0, 1.0), (100, 40));
        assert_eq!(body_origin(100.0, 40.0, 1.5), (150, 60));
        assert_eq!(body_origin(100.3, 40.3, 2.0), (201, 81));
        assert_eq!(body_origin(10.0, 10.0, f32::NAN), (10, 10));
    }

    /// The cursor's screen line shows lower on a view scrolled back, and a cursor scrolled out of the view keeps the
    /// caret on the view's last row.
    #[test]
    fn the_view_row_follows_the_scrollback() {
        assert_eq!(view_row(5, 0, 30), 5);
        assert_eq!(view_row(5, 10, 30), 15);
        assert_eq!(view_row(25, 10, 30), 29);
        assert_eq!(view_row(-3, 0, 30), 0);
        assert_eq!(view_row(0, 0, 0), 0);
    }

    #[test]
    fn streaming_above_the_input_line_keeps_the_caret_on_it() {
        let mut f = CaretFollower::new();
        f.on_key(1000);
        assert_eq!(f.on_frame(pos(24, 4), false, 1010), pos(24, 4));
        // Output parks the cursor higher up while the window is open.
        assert_eq!(f.on_frame(pos(10, 3), false, 1050), pos(24, 4));
        // And after the window closes, a cursor still above the held line is held back.
        assert_eq!(f.on_frame(pos(10, 3), false, 1400), pos(24, 4));
    }

    #[test]
    fn an_echo_stop_no_frame_saw_still_holds_the_caret() {
        let mut f = CaretFollower::new();
        f.on_key(1000);
        // The echo ended on the input line, then the stream parked the cursor above it, and only the second position
        // ever reached a tick.
        f.on_stops(&[(pos(24, 4), 1010), (pos(10, 3), 1020)]);
        assert_eq!(f.on_frame(pos(10, 3), false, 1030), pos(24, 4));
    }

    /// Flare's rule 1206: the stops a tab records and the key the panel notes are on one clock.
    #[test]
    fn a_tabs_real_stops_hold_the_caret_after_a_real_key() {
        let mut f = CaretFollower::new();
        f.on_key(now_ms());
        let now = Instant::now();
        let stops = [
            CursorStop {
                line: 11,
                col: 12,
                at: now,
            },
            CursorStop {
                line: 3,
                col: 8,
                at: now + std::time::Duration::from_millis(5),
            },
        ];
        f.on_stops(&hold_stops(&stops));
        let frame = now_ms() + 5;
        assert_eq!(f.on_frame(pos(3, 8), false, frame), pos(11, 12));
        assert_eq!(f.on_frame(pos(3, 8), false, frame + 600), pos(11, 12));
    }

    #[test]
    fn a_stop_from_before_the_key_is_not_its_echo() {
        let mut f = CaretFollower::new();
        f.on_key(1000);
        f.on_stops(&[(pos(24, 4), 990)]);
        assert_eq!(f.on_frame(pos(10, 3), false, 1010), pos(10, 3));
    }

    #[test]
    fn a_cursor_at_or_below_the_held_one_re_anchors() {
        let mut f = CaretFollower::new();
        f.on_key(1000);
        assert_eq!(f.on_frame(pos(24, 4), false, 1010), pos(24, 4));
        assert_eq!(f.on_frame(pos(25, 0), false, 1100), pos(25, 0));
        assert_eq!(f.on_frame(pos(26, 0), false, 2000), pos(26, 0));
    }

    #[test]
    fn the_hold_is_released_on_the_alternate_screen_a_resize_and_scrollback() {
        let mut f = CaretFollower::new();
        f.on_key(1000);
        assert_eq!(f.on_frame(pos(24, 4), false, 1010), pos(24, 4));
        assert_eq!(f.on_frame(pos(10, 3), true, 1020), pos(10, 3));
        assert_eq!(f.on_frame(pos(5, 0), false, 1030), pos(5, 0));
    }

    #[test]
    fn without_a_key_there_is_no_hold() {
        let mut f = CaretFollower::new();
        assert_eq!(f.on_frame(pos(24, 4), false, 1000), pos(24, 4));
        assert_eq!(f.on_frame(pos(10, 3), false, 1100), pos(10, 3));
    }
}
