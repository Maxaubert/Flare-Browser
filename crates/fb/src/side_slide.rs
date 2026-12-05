//! The sidebar's slide between the rail and the full width (PR 11), copied from Flare's `side_slide.rs` (audit V3,
//! 2026-10-20) and cut to one value. Flare declares 240 ms of `cubic-bezier(0.16, 1, 0.3, 1)`. A Slint `animate`
//! takes its start when the property is set, in the middle of the key's handler, and counts whole milliseconds, so
//! its first frame is already well into the curve. Here the slide starts at the first frame that draws it, as a
//! CSS transition does, and every frame reads the curve at its own time (fractional ms).
//!
//! The one value is the sidebar's width (logical pixels). It eases from what the screen showed last to its new
//! end, so a toggle in the middle of a slide turns back from where it is. The glue calls [`SideSlide::aim`] when
//! the sidebar's mode reaches the window and [`SideSlide::frame`] as each frame begins; the value goes to the
//! window's `side-w-now`. The page's view follows the page area at every frame (`page-moved`), as Flare's web
//! panel follows its slot: no still is taken, since its capture would come after the slide.

/// The declared slide.
pub const SLIDE_MS: f64 = 240.0;
const EASE: (f64, f64, f64, f64) = (0.16, 1.0, 0.3, 1.0);
/// The rail's width and the full width (logical pixels, as `app.slint` had them).
pub const RAIL_W: f64 = 48.0;
pub const FULL_W: f64 = 224.0;

/// CSS `cubic-bezier(x1, y1, x2, y2)`: the progress at time fraction `t`.
pub fn bezier(c: (f64, f64, f64, f64), t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    if t <= 0.0 || t >= 1.0 {
        return t;
    }
    let at = |a: f64, b: f64, s: f64| {
        3.0 * a * (1.0 - s).powi(2) * s + 3.0 * b * (1.0 - s) * s * s + s.powi(3)
    };
    // x(s) is monotonic for x1, x2 in 0..=1: bisection to well under a millionth.
    let (mut lo, mut hi) = (0.0f64, 1.0f64);
    for _ in 0..48 {
        let mid = (lo + hi) / 2.0;
        if at(c.0, c.2, mid) < t {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    at(c.1, c.3, (lo + hi) / 2.0)
}

/// The sidebar's curve at time fraction `t`.
pub fn ease(t: f64) -> f64 {
    bezier(EASE, t)
}

/// One eased value.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Track {
    from: f64,
    to: f64,
    /// Set by the first frame after `aim`; `None` while that frame has not come.
    start: Option<f64>,
    dur: f64,
    /// What the last frame showed.
    shown: f64,
}

impl Track {
    fn at(v: f64) -> Self {
        Self {
            from: v,
            to: v,
            start: None,
            dur: 0.0,
            shown: v,
        }
    }

    fn aim(&mut self, to: f64, dur: f64) {
        if (to - self.to).abs() < 1e-6 {
            return;
        }
        self.from = self.shown;
        self.to = to;
        self.start = None;
        self.dur = dur;
        if dur <= 0.0 {
            self.from = to;
            self.shown = to;
        }
    }

    fn frame(&mut self, now: f64) -> f64 {
        if self.moving() {
            let start = *self.start.get_or_insert(now);
            let k = ((now - start) / self.dur).clamp(0.0, 1.0);
            self.shown = self.from + (self.to - self.from) * ease(k);
            if k >= 1.0 {
                self.from = self.to;
                self.shown = self.to;
                self.start = None;
            }
        }
        self.shown
    }

    fn moving(&self) -> bool {
        (self.from - self.to).abs() > 1e-6
    }
}

/// The sidebar's width at rest.
pub fn rest(collapsed: bool) -> f64 {
    if collapsed { RAIL_W } else { FULL_W }
}

/// The sidebar's width, eased.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SideSlide {
    track: Option<Track>,
}

impl SideSlide {
    /// The sidebar's mode reached the window (or not): the width heads for its rest. The first aim and reduced
    /// motion (Windows' animation effects off) jump. True when a frame is now owed.
    pub fn aim(&mut self, collapsed: bool, reduced: bool) -> bool {
        let to = rest(collapsed);
        match &mut self.track {
            None => self.track = Some(Track::at(to)),
            Some(t) => t.aim(to, if reduced { 0.0 } else { SLIDE_MS }),
        }
        self.running()
    }

    /// A frame begins at `now` (ms): a slide that has not started starts here. The width it shows.
    pub fn frame(&mut self, now: f64) -> f32 {
        self.track.as_mut().map_or(FULL_W, |t| t.frame(now)) as f32
    }

    /// The e2e's picture at an offset: a slide that is moving is put `ms` into its time as of `now` (the frames
    /// that come next go on from there), and the width it shows is returned.
    pub fn place(&mut self, now: f64, ms: f64) -> f32 {
        if let Some(t) = &mut self.track
            && t.moving()
        {
            t.start = Some(now - ms);
        }
        self.frame(now)
    }

    /// What the last frame showed (or the rest a jump went to).
    pub fn shown(&self) -> f32 {
        self.track.as_ref().map_or(FULL_W, |t| t.shown) as f32
    }

    /// The width the sidebar heads for (or rests at); `None` before the first aim.
    pub fn target(&self) -> Option<f64> {
        self.track.as_ref().map(|t| t.to)
    }

    /// A slide is waiting for its first frame or still moving.
    pub fn running(&self) -> bool {
        self.track.as_ref().is_some_and(Track::moving)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_curve_is_the_css_one() {
        assert_eq!(ease(0.0), 0.0);
        assert_eq!(ease(1.0), 1.0);
        // Its ends: y'(0) / x'(0) = 1 / 0.16, flat at the end.
        assert!((ease(0.001) - 0.001 / 0.16).abs() < 0.001);
        assert!(ease(0.5) > 0.96 && ease(0.5) < 0.98, "{}", ease(0.5));
        let mut last = 0.0;
        for i in 0..=100 {
            let v = ease(f64::from(i) / 100.0);
            assert!(v >= last, "monotonic at {i}");
            last = v;
        }
    }

    #[test]
    fn the_first_aim_takes_the_rest_without_a_slide() {
        let mut s = SideSlide::default();
        assert!(!s.aim(true, false));
        assert_eq!(s.shown(), RAIL_W as f32);
        assert!(!s.aim(true, false), "the same mode owes nothing");
    }

    #[test]
    fn a_collapse_starts_at_its_first_frame_however_late_it_comes() {
        let mut s = SideSlide::default();
        s.aim(false, false);
        assert!(s.aim(true, false), "a frame is owed");
        assert_eq!(s.shown(), FULL_W as f32, "nothing moves before the frame");
        // The first frame comes 70 ms after the key: it still shows the start.
        assert_eq!(s.frame(1070.0), FULL_W as f32);
        let w = f64::from(s.frame(1070.0 + 120.0));
        let want = FULL_W - (FULL_W - RAIL_W) * ease(0.5);
        assert!((w - want).abs() < 1e-3, "{w} vs {want}");
        assert!(s.running());
        // A fraction of a millisecond counts.
        let a = s.frame(1070.0 + 7.25);
        let b = s.frame(1070.0 + 7.75);
        assert!(a > b, "{a} then {b}");
        assert_eq!(s.frame(1070.0 + 240.0), RAIL_W as f32);
        assert!(!s.running());
    }

    #[test]
    fn an_expand_slides_the_other_way() {
        let mut s = SideSlide::default();
        s.aim(true, false);
        assert!(s.aim(false, false));
        s.frame(0.0);
        let mid = s.frame(60.0);
        assert!(mid > RAIL_W as f32 && mid < FULL_W as f32, "{mid}");
        assert_eq!(s.frame(240.0), FULL_W as f32);
        assert!(!s.running());
    }

    #[test]
    fn a_toggle_mid_slide_turns_back_from_what_the_screen_shows() {
        let mut s = SideSlide::default();
        s.aim(false, false);
        s.aim(true, false);
        s.frame(0.0);
        let mid = s.frame(30.0);
        assert!(mid > RAIL_W as f32 && mid < FULL_W as f32);
        s.aim(false, false);
        assert_eq!(s.shown(), mid, "it starts from the shown width");
        assert_eq!(s.frame(500.0), mid, "its own first frame starts it");
        let back = s.frame(560.0);
        assert!(back > mid && back < FULL_W as f32, "{back}");
        assert_eq!(s.frame(740.0), FULL_W as f32);
    }

    #[test]
    fn a_slide_can_be_placed_at_an_offset_before_any_frame_came() {
        let mut s = SideSlide::default();
        s.aim(false, false);
        assert!(s.aim(true, false));
        let w = f64::from(s.place(5000.0, 60.0));
        let k = ease(60.0 / SLIDE_MS);
        assert!((w - (FULL_W - (FULL_W - RAIL_W) * k)).abs() < 1e-3, "{w}");
        assert!(s.running());
        // The slide goes on from there with the clock.
        assert!(f64::from(s.frame(5000.0 + 120.0)) < w);
        // Past its end it has arrived.
        assert_eq!(s.place(9000.0, 260.0), RAIL_W as f32);
        assert!(!s.running());
    }

    #[test]
    fn toggled_back_before_the_first_frame_owes_nothing() {
        let mut s = SideSlide::default();
        s.aim(false, false);
        assert!(s.aim(true, false), "the first toggle owes a frame");
        // A second toggle (a key repeat, a double click) before any frame: back at the rest it never left. The
        // glue stops its fallback step on this `false`.
        assert!(!s.aim(false, false));
        assert!(!s.running());
        assert_eq!(s.target(), Some(FULL_W));
        assert_eq!(s.shown(), FULL_W as f32);
        assert_eq!(s.frame(100.0), FULL_W as f32, "a late frame moves nothing");
        // Animation effects turned off mid-slide: the jump owes nothing either.
        assert!(s.aim(true, false));
        s.frame(0.0);
        s.frame(60.0);
        assert!(!s.aim(false, true));
        assert!(!s.running());
        assert_eq!(s.shown(), FULL_W as f32);
    }

    #[test]
    fn reduced_motion_jumps() {
        let mut s = SideSlide::default();
        s.aim(false, false);
        assert!(!s.aim(true, true));
        assert_eq!(s.shown(), RAIL_W as f32);
    }
}
