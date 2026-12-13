//! The glow around the page while Claude works in it (plan PR 25), and Claude's pointer: the pure parts (no window).
//! The windows that show them are `glow_window.rs`.
//!
//! Max's glow (2026-12-07, from UI Lexicon, "Feedback and status / Badges and alerts"):
//! - Two stacked hazes of one conic gradient (`#bc82f3, #f5b9ea, #8d9fff, #ff6778, #ffba71, #c686ff, #bc82f3`) along
//!   the page area's edge, each spinning: `l2` blurred 5 px and turning backwards (7 px + 5 px by the level, 3.6 s),
//!   `l3` a wide haze blurred 16 px (16 px + 12 px, 6.5 s).
//! - PR 27 (Max, 2026-12-07, verbatim: "theres a very obvious opaque purple bar around the window, i just want the
//!   gradients fade"): the CSS's `l1` (a thin sharp ring, 3 px + 2 px, fully opaque) is gone.
//! - PR 29 (Max, 2026-12-07, verbatim: "make the gradient effect when claude is working bigger and more noticeable
//!   its not very noticeable right now, and make sure it really matches the look from the reference"): each haze is
//!   again the CSS's own ring, a band inside the page's edge blurred on both sides and cut at the edge (checked against
//!   Chromium's render of the CSS: the same alpha to 0.03 along each edge), at full strength, not PR 27's pale tint.
//!   Then made bigger: [`SIZE`] times the CSS's widths and blurs, [`GROW_SIZE`] times what the level adds, and
//!   the stacked hazes eased under [`PEAK`] past [`KNEE`] (the CSS reaches 0.9 grown), so no near-solid bar shows.
//! - It comes in from the right edge: a conic mask from 270 deg opens `--r` from 0 to 400 deg in 0.62 s
//!   (`cubic-bezier(.25, .8, .3, 1)`), with a 22 deg soft edge, while its opacity fades in over 0.18 s. It leaves by
//!   fading out over 0.38 s; `--r` drops back to 0 after 0.4 s.
//! - `--v`, the level from 0 to 1, follows its target with a fast attack and a slow release, each frame:
//!   `level += (target - level) * (1 - exp(-dt * (target > level ? 22 : 9)))`.
//!
//! Max on how it moves (verbatim): "i want the thing to go out when its working and shrink when its in between
//! working". While a browser action runs the target is 1 and the rings grow outward; between actions it is 0 and
//! they shrink back to the thin band at rest, still shown.
//!
//! When it shows (Max, 2026-12-09, verbatim: "on each message it dosent highlight the browser unitl it does one
//! action on it, the glow stps when teh message repsoene is odne, and it resets on each turn, so every time it has to
//! proove that it still sues the browser"): each turn starts dark at the person's prompt (the prompt hook,
//! [`Glow::turn_reset`]; a glow left on from the last turn leaves). The glow comes in at the turn's first browser
//! action ([`Glow::request`]) and stays until the turn ends (the stop hook, or [`IDLE_END_S`] without any request).
//! A turn that never uses the browser never glows.
//!
//! Not done: the "wake squeeze" (`.content` scaled to 0.975 for 0.11 s at the start). The content is the page's own
//! view, a window of the engine: scaling it would mean resizing the page (it would lay itself out again) or hiding it
//! behind a still. Both are worse than no squeeze.

/// The conic gradient's stops, evenly spaced from 0 to 360 deg (the last is the first again).
pub const COLORS: [[u8; 3]; 7] = [
    [0xbc, 0x82, 0xf3],
    [0xf5, 0xb9, 0xea],
    [0x8d, 0x9f, 0xff],
    [0xff, 0x67, 0x78],
    [0xff, 0xba, 0x71],
    [0xc6, 0x86, 0xff],
    [0xbc, 0x82, 0xf3],
];

/// One haze as Max's CSS has it: its width at rest and how much the level adds (logical px), its blur (the CSS
/// `blur()`, a Gaussian's standard deviation, logical px), the time of one turn, and whether it turns backwards. Drawn
/// at [`SIZE`] and [`GROW_SIZE`] times these.
#[derive(Clone, Copy, Debug)]
pub struct Layer {
    pub width: f32,
    pub grow: f32,
    pub blur: f32,
    pub turn_s: f64,
    pub reverse: bool,
}

/// `l2`, `l3`, drawn in this order (each over the one before, as the CSS stacks them).
pub const LAYERS: [Layer; 2] = [
    Layer {
        width: 7.0,
        grow: 5.0,
        blur: 5.0,
        turn_s: 3.6,
        reverse: true,
    },
    Layer {
        width: 16.0,
        grow: 12.0,
        blur: 16.0,
        turn_s: 6.5,
        reverse: false,
    },
];

/// How big the glow is at rest against Max's CSS: its widths and blurs times this (PR 29: "bigger and more
/// noticeable"), then halved (Max, 2026-12-08: "make it 50% smaller but keep the opacity"; widths and blurs shrink
/// together, so the alpha stays). 1 is the CSS's own size: the haze reaches about 34 logical px in at rest (10 % alpha).
pub const SIZE: f32 = 1.0;
/// How much the level (an action running) widens the hazes against the CSS's `--v` term: times this. At 0.5 the wide
/// haze (`l3`) is 22 logical px wide grown (16 at rest): working looks like the rest a little wider and stronger
/// (Max, 2026-12-08: the 3x grow was too big; working should look like the in-between "but slightly more").
pub const GROW_SIZE: f32 = 0.5;
/// The stacked hazes' alpha is kept as is up to [`KNEE`] and eased toward [`PEAK`] above it, so the glow grown is
/// never a near-solid bar (the CSS's two hazes reach 0.9 grown; at rest they peak at 0.7, under the knee).
/// Tuning these four: the e2e's `glow_band` (`tools/e2e/src/term.rs`) repeats [`SIZE`] and [`GROW_SIZE`], and the unit
/// tests `the_strips_cover_the_edges_once` (70 px) and `the_glow_is_bigger_than_the_css` (8 to 25 px past the rest) hold their sizes.
pub const KNEE: f32 = 0.70;
pub const PEAK: f32 = 0.85;

/// The glow's size knobs together: what the app draws ([`Sizes::LOOK`]) and Max's CSS as it is ([`Sizes::CSS`],
/// for the check against a browser's render).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sizes {
    pub size: f32,
    pub grow: f32,
    pub knee: f32,
    pub peak: f32,
}

impl Sizes {
    pub const LOOK: Sizes = Sizes {
        size: SIZE,
        grow: GROW_SIZE,
        knee: KNEE,
        peak: PEAK,
    };
    /// The CSS's own sizes and no easing (a knee of 1 is never passed).
    #[cfg(test)]
    pub const CSS: Sizes = Sizes {
        size: 1.0,
        grow: 1.0,
        knee: 1.0,
        peak: 1.0,
    };

    /// A haze's width at `level` and its blur, logical px (before the window's scale).
    pub fn layer(&self, l: &Layer, level: f64) -> (f32, f32) {
        (
            l.width * self.size + l.grow * self.grow * level.clamp(0.0, 1.0) as f32,
            l.blur * self.size,
        )
    }

    /// The stacked hazes' alpha `a` as drawn: unchanged up to the knee, then eased toward the peak (rising, smooth
    /// at the knee, never reaching it).
    pub fn soften(&self, a: f32) -> f32 {
        if a <= self.knee || self.peak <= self.knee {
            a
        } else {
            let room = self.peak - self.knee;
            self.knee + room * ((a - self.knee) / room).tanh()
        }
    }
}

/// The level's attack and release rates (per second).
pub const ATTACK: f64 = 22.0;
pub const RELEASE: f64 = 9.0;
/// The opacity's fade in and out (s).
pub const FADE_IN_S: f64 = 0.18;
pub const FADE_OUT_S: f64 = 0.38;
/// The mask's opening (s) and where it ends (deg); after a leave `--r` drops back to 0 at [`RESET_S`].
pub const OPEN_S: f64 = 0.62;
pub const R_OPEN: f64 = 400.0;
pub const RESET_S: f64 = 0.40;
/// The mask's soft edge (deg).
pub const FEATHER: f64 = 22.0;
/// A turn with no request for this long ends by itself (a turn the stop hook never told of: an interrupt, a crash).
pub const IDLE_END_S: f64 = 60.0;
/// After an action ends the target stays 1 this much longer, so a quick action still shows the rings grow.
pub const HOLD_S: f64 = 0.35;
/// A request answered at once (navigate, open or switch a tab, list tabs) grows the rings this long.
pub const PULSE_S: f64 = 0.7;

/// The point on a CSS `cubic-bezier(x1, y1, x2, y2)` curve at time `t` (0 to 1).
pub fn bezier(x1: f64, y1: f64, x2: f64, y2: f64, t: f64) -> f64 {
    if t.is_nan() || t <= 0.0 {
        return 0.0;
    }
    if t >= 1.0 {
        return 1.0;
    }
    let at = |a: f64, b: f64, s: f64| {
        let u = 1.0 - s;
        3.0 * u * u * s * a + 3.0 * u * s * s * b + s * s * s
    };
    // Solve x(s) = t by bisection (x is monotonic for x1, x2 in 0..1), then read y there.
    let (mut lo, mut hi) = (0.0f64, 1.0f64);
    for _ in 0..40 {
        let mid = 0.5 * (lo + hi);
        if at(x1, x2, mid) < t {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    at(y1, y2, 0.5 * (lo + hi))
}

/// CSS `ease`, the opacity's transition.
pub fn ease(t: f64) -> f64 {
    bezier(0.25, 0.1, 0.25, 1.0, t)
}

/// The mask's opening curve, `cubic-bezier(.25, .8, .3, 1)` (also the pointer's glide).
pub fn open_ease(t: f64) -> f64 {
    bezier(0.25, 0.8, 0.3, 1.0, t)
}

/// One frame of the level toward `target`, `dt` seconds on: Max's fast attack and slow release.
pub fn approach(level: f64, target: f64, dt: f64) -> f64 {
    let rate = if target > level { ATTACK } else { RELEASE };
    level + (target - level) * (1.0 - (-dt.max(0.0) * rate).exp())
}

/// The conic gradient's colour at `deg` from its start (any angle; it wraps), RGB 0 to 255.
pub fn conic(deg: f64) -> [f32; 3] {
    let t = deg.rem_euclid(360.0) / 60.0;
    let i = (t.floor() as usize).min(5);
    let f = (t - i as f64) as f32;
    let (a, b) = (COLORS[i], COLORS[i + 1]);
    [0, 1, 2].map(|k| f32::from(a[k]) + (f32::from(b[k]) - f32::from(a[k])) * f)
}

/// The entrance mask at the angle `m` deg from the mask's start (`from 270deg`, so 180 is the right edge's middle),
/// opened to `r` deg: clear up to `180 - r/2 - 22`, full from `180 - r/2` to `180 + r/2`, clear from `+ 22` on.
pub fn mask(m: f64, r: f64) -> f64 {
    let (a1, b1) = (180.0 - r / 2.0, 180.0 + r / 2.0);
    let (a0, b0) = (a1 - FEATHER, b1 + FEATHER);
    if m <= a0 || m >= b0 {
        0.0
    } else if m < a1 {
        (m - a0) / FEATHER
    } else if m <= b1 {
        1.0
    } else {
        (b0 - m) / FEATHER
    }
}

/// What one frame draws.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    /// The whole glow's opacity, 0 to 1.
    pub opacity: f64,
    /// The mask's opening, deg.
    pub r: f64,
    /// `--v`, 0 to 1.
    pub level: f64,
    /// Each haze's `--a`, deg.
    pub angles: [f64; 2],
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Phase {
    Off,
    /// On since `since`, coming from the opacity and opening it had then (a turn may start while one leaves).
    On {
        since: f64,
        op: f64,
        r: f64,
    },
    /// Leaving since `since`, from the opacity and opening it had then.
    Leaving {
        since: f64,
        op: f64,
        r: f64,
    },
}

/// The glow's state through a turn. Times are seconds on the caller's clock.
#[derive(Debug)]
pub struct Glow {
    phase: Phase,
    level: f64,
    /// An action is under way (as of the last frame).
    busy: bool,
    /// The target stays 1 until then.
    grown_until: f64,
    last_request: f64,
    last_frame: Option<f64>,
    /// Windows' "animation effects" off (`prefers-reduced-motion`): no spin, no opening sweep, a plain fade.
    reduced: bool,
    /// The highest level since the turn began (for the e2e).
    peak: f64,
    /// Turns the glow came in for (a turn with no browser action stays dark and is not counted).
    turns: u64,
    /// Why the last turn ended: "stop", "idle", "off", "prompt".
    ended: &'static str,
}

impl Glow {
    pub fn new(reduced: bool) -> Self {
        Self {
            phase: Phase::Off,
            level: 0.0,
            busy: false,
            grown_until: f64::NEG_INFINITY,
            last_request: 0.0,
            last_frame: None,
            reduced,
            peak: 0.0,
            turns: 0,
            ended: "",
        }
    }

    pub fn set_reduced(&mut self, reduced: bool) {
        self.reduced = reduced;
    }

    pub fn reduced(&self) -> bool {
        self.reduced
    }

    /// The glow is drawn (on, or still leaving).
    pub fn visible(&self) -> bool {
        self.phase != Phase::Off
    }

    /// A turn is on (not leaving).
    pub fn on(&self) -> bool {
        matches!(self.phase, Phase::On { .. })
    }

    pub fn level(&self) -> f64 {
        self.level
    }

    pub fn peak(&self) -> f64 {
        self.peak
    }

    pub fn turns(&self) -> u64 {
        self.turns
    }

    pub fn ended(&self) -> &'static str {
        self.ended
    }

    /// The entrance is over at `now`: the mask is all the way open and the fade in is done, for the e2e's fade check.
    /// With reduced motion the mask is open at once but the opacity still fades in for [`FADE_IN_S`] (review of PR 37:
    /// the glow now comes in with the turn's first action, so the e2e's grown check fell inside that fade).
    pub fn opened(&self, now: f64) -> bool {
        let (opacity, r) = self.fade(now);
        r >= R_OPEN - 1e-6 && opacity >= 1.0 - 1e-6
    }

    /// The opacity and the opening at `now`, without moving anything.
    fn fade(&self, now: f64) -> (f64, f64) {
        match self.phase {
            Phase::Off => (0.0, 0.0),
            Phase::On { since, op, r } => {
                let t = now - since;
                if self.reduced {
                    (op + (1.0 - op) * (t / FADE_IN_S).clamp(0.0, 1.0), R_OPEN)
                } else {
                    (
                        op + (1.0 - op) * ease(t / FADE_IN_S),
                        r + (R_OPEN - r) * open_ease(t / OPEN_S),
                    )
                }
            }
            Phase::Leaving { since, op, r } => {
                let t = now - since;
                let k = if self.reduced {
                    (t / FADE_OUT_S).clamp(0.0, 1.0)
                } else {
                    ease(t / FADE_OUT_S)
                };
                (op * (1.0 - k), if t >= RESET_S { 0.0 } else { r })
            }
        }
    }

    /// The person sent a prompt (the prompt hook, Max's rule of 2026-12-09): a new turn starts dark. Nothing comes in
    /// until the turn's first browser action ([`Glow::request`]). A glow still on from the last turn (its stop hook
    /// never came) leaves now, one that is leaving goes on leaving, and nothing grown or busy is carried over.
    pub fn turn_reset(&mut self, now: f64) {
        self.turn_stop(now, "prompt");
        self.busy = false;
        self.grown_until = f64::NEG_INFINITY;
    }

    /// The glow comes in (a browser action of the turn, through [`Glow::request`]). A turn already on goes on.
    pub fn turn_start(&mut self, now: f64) {
        self.last_request = now;
        if self.on() {
            return;
        }
        if self.phase == Phase::Off {
            self.level = 0.0;
            self.peak = 0.0;
            self.last_frame = None;
        }
        let (op, r) = self.fade(now);
        self.phase = Phase::On { since: now, op, r };
        self.turns += 1;
        self.ended = "";
    }

    /// The turn ended (`why`: "stop" for the stop hook, "idle", "off" for the switch, "prompt" for a new prompt while
    /// it was still on): the glow leaves.
    pub fn turn_stop(&mut self, now: f64, why: &'static str) {
        if !self.on() {
            return;
        }
        let (op, r) = self.fade(now);
        self.phase = Phase::Leaving { since: now, op, r };
        self.grown_until = f64::NEG_INFINITY;
        // An action still running when the turn ended is not carried into the next turn (it would swell at once).
        self.busy = false;
        self.ended = why;
    }

    /// Off at once, no fade (the switch turned off, the app quits).
    pub fn clear(&mut self, why: &'static str) {
        if self.phase != Phase::Off {
            self.ended = why;
        }
        self.phase = Phase::Off;
        self.level = 0.0;
        self.busy = false;
        self.grown_until = f64::NEG_INFINITY;
        self.last_frame = None;
    }

    /// A request of the helper came (anything but `hello`, `page`, `turn`, and `tabs` while the glow is off; see
    /// `Host::glow_request`): a browser action, so the glow comes in if
    /// this is the turn's first (Max, 2026-12-09: the turn has to show it uses the browser), and the rings grow for
    /// at least [`HOLD_S`] (an action that starts and ends between two frames is still seen), a request answered at
    /// once for [`PULSE_S`].
    pub fn request(&mut self, now: f64, instant: bool) {
        self.turn_start(now);
        let hold = if instant { PULSE_S } else { HOLD_S };
        self.grown_until = self.grown_until.max(now + hold);
    }

    /// The target of the level at `now`: 1 while an action runs or just ran, else 0.
    pub fn target(&self, now: f64) -> f64 {
        if self.on() && (self.busy || now < self.grown_until) {
            1.0
        } else {
            0.0
        }
    }

    /// One frame at `now`. `busy`: an action is under way. None once the glow is gone (it left, or was never on).
    pub fn frame(&mut self, now: f64, busy: bool) -> Option<Look> {
        if self.on() {
            if busy {
                self.last_request = now;
            }
            if self.busy && !busy {
                self.grown_until = self.grown_until.max(now + HOLD_S);
            }
            self.busy = busy;
            if !busy && now - self.last_request > IDLE_END_S {
                self.turn_stop(now, "idle");
            }
        }
        if let Phase::Leaving { since, .. } = self.phase
            && now - since >= FADE_OUT_S.max(RESET_S)
        {
            self.clear(self.ended);
            return None;
        }
        if self.phase == Phase::Off {
            return None;
        }
        let dt = self.last_frame.map_or(0.0, |t| (now - t).clamp(0.0, 0.25));
        self.last_frame = Some(now);
        self.level = approach(self.level, self.target(now), dt);
        self.peak = self.peak.max(self.level);
        let (opacity, r) = self.fade(now);
        let angles = if self.reduced {
            [0.0; 2]
        } else {
            LAYERS.map(|l| {
                let a = (now / l.turn_s * 360.0).rem_euclid(360.0);
                if l.reverse { 360.0 - a } else { a }
            })
        };
        Some(Look {
            opacity,
            r,
            level: self.level,
            angles,
        })
    }
}

// ---- the paint's rate ----

/// At rest the rings are painted this often at most: every other frame of the 16 ms timer, about 30 a second.
pub const REST_PAINT: std::time::Duration = std::time::Duration::from_millis(25);
/// A level change since the last paint below this counts as rest: the level nears its target and never lands.
const REST_LEVEL_STEP: f64 = 0.002;

/// Are the rings due for a paint, `since` after the one that showed `drawn`? A grow, a fade or the mask's opening is
/// painted on every frame. At rest only the slow gradient turns, and half the frames show that as well.
pub fn paint_due(drawn: &Look, look: &Look, since: std::time::Duration) -> bool {
    drawn.opacity != look.opacity
        || drawn.r != look.r
        || (drawn.level - look.level).abs() >= REST_LEVEL_STEP
        || since >= REST_PAINT
}

// ---- the rings' pixels ----

/// How far in from the page area's edge the glow can reach, device px: the widest haze grown, plus three of its
/// blur's standard deviations (70 logical px at [`SIZE`] 1 and [`GROW_SIZE`] 0.5).
pub fn band(scale: f32) -> i32 {
    let (width, blur) = Sizes::LOOK.layer(&LAYERS[1], 1.0);
    ((width + 3.0 * blur) * scale_of(scale)).ceil() as i32
}

fn scale_of(scale: f32) -> f32 {
    if scale.is_finite() && scale > 0.0 {
        scale.min(4.0)
    } else {
        1.0
    }
}

/// A part of the page area the glow is drawn in (device px from the area's corner).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Strip {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

/// The four strips along the edges of a `w` by `h` area: top and bottom the whole width, left and right between them.
/// An empty strip (a small area) has no size.
pub fn strips(w: i32, h: i32, scale: f32) -> [Strip; 4] {
    let b = band(scale).min(w / 2).min(h / 2).max(0);
    let side = (h - 2 * b).max(0);
    [
        Strip {
            x: 0,
            y: 0,
            w,
            h: b,
        },
        Strip {
            x: 0,
            y: h - b,
            w,
            h: b,
        },
        Strip {
            x: 0,
            y: b,
            w: b,
            h: side,
        },
        Strip {
            x: w - b,
            y: b,
            w: b,
            h: side,
        },
    ]
}

/// The angle buckets of the conic gradient and the mask: a quarter degree each.
pub const BUCKETS: usize = 1440;

/// Each pixel's angle bucket in `s` of a `w` by `h` area: the CSS conic angle (0 up, clockwise) of the pixel's middle
/// around the area's middle. Made once per size.
pub fn angle_map(w: i32, h: i32, s: Strip) -> Vec<u16> {
    let (cx, cy) = (w as f64 / 2.0, h as f64 / 2.0);
    let mut out = Vec::with_capacity(usize::try_from(s.w * s.h).unwrap_or(0));
    for y in s.y..s.y + s.h {
        for x in s.x..s.x + s.w {
            let (dx, dy) = (x as f64 + 0.5 - cx, y as f64 + 0.5 - cy);
            let deg = dx.atan2(-dy).to_degrees().rem_euclid(360.0);
            let k = ((deg / 360.0 * BUCKETS as f64) as usize).min(BUCKETS - 1);
            out.push(k as u16);
        }
    }
    out
}

/// The standard normal's distribution function.
fn phi(x: f64) -> f64 {
    // erf by Abramowitz and Stegun 7.1.26 (to 1.5e-7).
    let z = x / std::f64::consts::SQRT_2;
    let s = z.signum();
    let a = z.abs();
    let t = 1.0 / (1.0 + 0.327_591_1 * a);
    let y = 1.0
        - (((((1.061_405_429 * t - 1.453_152_027) * t) + 1.421_413_741) * t - 0.284_496_736) * t
            + 0.254_829_592)
            * t
            * (-a * a).exp();
    0.5 * (1.0 + s * y)
}

/// The part of a pixel `d` device px in from an edge that lies inside a box inset `inset` px, blurred by `sigma`
/// (none: the pixel's cover). The CSS ring is the page's box less the box inset by its width, blurred, and cut at the
/// page's edge (the mask clips the blur to the box): `box_part(d, 0) - box_part(d, width)` along one edge. Boxes are
/// separable, so a pixel `dx` and `dy` in from two edges has the ring's cover
/// `box_part(dx, 0) * box_part(dy, 0) - box_part(dx, w) * box_part(dy, w)`: exact at a corner too, rounded, with no mitre.
pub fn box_part(d: f64, inset: f64, sigma: f64) -> f64 {
    if sigma <= 0.0 {
        (d + 1.0 - inset).clamp(0.0, 1.0)
    } else {
        phi((d + 0.5 - inset) / sigma)
    }
}

/// A haze's cover at `d` device px in from one edge, far from a corner.
#[cfg(test)]
pub fn ring_alpha(d: f64, width: f64, sigma: f64) -> f64 {
    (box_part(d, 0.0, sigma) - box_part(d, width, sigma)).clamp(0.0, 1.0)
}

/// One frame's tables: each haze's [`box_part`] parts by the distance from an edge (the page's box and the inset box),
/// its colour by the angle bucket (RGB 0 to 1, at full alpha), and the mask times the opacity by the angle bucket. The
/// hazes are stacked and eased at full strength and only then multiplied by the mask and the opacity, so a fade or the
/// mask's soft edge scales the same look evenly instead of changing where the easing bites.
pub struct Tables {
    outer: [Vec<f32>; 2],
    inner: [Vec<f32>; 2],
    color: [Vec<[f32; 3]>; 2],
    mask: Vec<f32>,
    /// How far in (device px) any haze is still visible at this level: pixels deeper than this are clear.
    reach: usize,
    sizes: Sizes,
}

impl Tables {
    pub fn new(look: &Look, scale: f32) -> Self {
        Self::with(look, scale, Sizes::LOOK)
    }

    /// The tables at other sizes (no bigger than [`Sizes::LOOK`]: the tables end at [`band`]).
    pub fn with(look: &Look, scale: f32, sizes: Sizes) -> Self {
        let s = scale_of(scale);
        let b = usize::try_from(band(scale)).unwrap_or(0);
        let table = |inset: bool| {
            [0, 1].map(|i| {
                let (width, blur) = sizes.layer(&LAYERS[i], look.level);
                let inset = if inset { f64::from(width * s) } else { 0.0 };
                let sigma = f64::from(blur * s);
                (0..b)
                    .map(|d| box_part(d as f64, inset, sigma) as f32)
                    .collect::<Vec<f32>>()
            })
        };
        let (outer, inner) = (table(false), table(true));
        let reach = (0..b)
            .rev()
            .find(|&d| (0..2).any(|i| outer[i][d] - inner[i][d] >= 0.5 / 255.0))
            .map_or(0, |d| d + 1);
        let opacity = look.opacity.clamp(0.0, 1.0);
        let masks: Vec<f32> = (0..BUCKETS)
            .map(|k| {
                let deg = (k as f64 + 0.5) * 360.0 / BUCKETS as f64;
                (mask((deg - 270.0).rem_euclid(360.0), look.r) * opacity) as f32
            })
            .collect();
        let color = [0, 1].map(|i| {
            (0..BUCKETS)
                .map(|k| {
                    let deg = (k as f64 + 0.5) * 360.0 / BUCKETS as f64;
                    let c = conic(deg - look.angles[i]);
                    [c[0] / 255.0, c[1] / 255.0, c[2] / 255.0]
                })
                .collect()
        });
        Tables {
            outer,
            inner,
            color,
            mask: masks,
            reach,
            sizes,
        }
    }

    /// How far in any ring is still visible, device px.
    #[cfg(test)]
    pub fn reach(&self) -> usize {
        self.reach
    }
}

/// Paints the strip `s` of a `w` by `h` area into `out` (premultiplied BGRA rows, `s.w * s.h * 4` bytes), with
/// `angles` from [`angle_map`] for the same strip.
pub fn paint(t: &Tables, w: i32, h: i32, s: Strip, angles: &[u16], out: &mut [u8]) {
    let n = usize::try_from(s.w * s.h).unwrap_or(0);
    if out.len() < n * 4 || angles.len() < n {
        return;
    }
    // Past the tables' end a pixel is inside both boxes: the haze is gone.
    let part = |v: &[f32], d: i32| {
        usize::try_from(d)
            .ok()
            .and_then(|d| v.get(d).copied())
            .unwrap_or(1.0)
    };
    // A blurred box along one axis, `a` px in from one side and `b` px in from the other: `phi(a) + phi(b) - 1`, exact
    // for a box of any size (the far side counts too, so the two sides of a small area add up as the CSS's blur does,
    // with no crease in the middle). An inset box narrower than nothing is empty: 0.
    let span = |v: &[f32], a: i32, b: i32| (part(v, a) + part(v, b) - 1.0).max(0.0);
    let mut i = 0;
    for y in s.y..s.y + s.h {
        let dy = usize::try_from(y.min(h - 1 - y)).unwrap_or(0);
        let ys = [0, 1].map(|l| {
            (
                span(&t.outer[l], y, h - 1 - y),
                span(&t.inner[l], y, h - 1 - y),
            )
        });
        // The cover where both sides along x are past the reach: their parts are within half a step of 1 and the cover
        // is the rows' alone (most of each strip, so most pixels skip the products).
        let row = ys.map(|(o, n)| (o - n).max(0.0));
        for x in s.x..s.x + s.w {
            let dx = usize::try_from(x.min(w - 1 - x)).unwrap_or(0);
            let px = &mut out[i * 4..i * 4 + 4];
            let k = usize::from(angles[i]);
            let m = t.mask.get(k).copied().unwrap_or(0.0);
            if dx.min(dy) >= t.reach || m <= 0.0 {
                px.copy_from_slice(&[0, 0, 0, 0]);
            } else {
                // Stacked at full strength (premultiplied RGBA), eased, then times the mask and the opacity.
                let mut acc = [0f32; 4];
                for (l, &far) in row.iter().enumerate() {
                    let a = if dx >= t.reach {
                        far
                    } else {
                        let xo = span(&t.outer[l], x, w - 1 - x);
                        let xi = span(&t.inner[l], x, w - 1 - x);
                        if dy >= t.reach {
                            (xo - xi).max(0.0)
                        } else {
                            (xo * ys[l].0 - xi * ys[l].1).min(1.0)
                        }
                    };
                    if a <= 0.0 {
                        continue;
                    }
                    let c = t.color[l][k];
                    let keep = 1.0 - a;
                    for (j, v) in acc.iter_mut().take(3).enumerate() {
                        *v = c[j] * a + *v * keep;
                    }
                    acc[3] = a + acc[3] * keep;
                }
                let mut f = m;
                if acc[3] > t.sizes.knee {
                    f *= t.sizes.soften(acc[3]) / acc[3];
                }
                for v in &mut acc {
                    *v *= f;
                }
                let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
                px.copy_from_slice(&[q(acc[2]), q(acc[1]), q(acc[0]), q(acc[3])]);
            }
            i += 1;
        }
    }
}

/// Paints the four strips of a `w` by `h` area into `outs` (each strip's buffer, as [`paint`] takes it) on at most
/// [`PAINT_THREADS`] threads, this one included: each strip is cut into runs of rows, and the runs are dealt into
/// groups of about the same number of pixels (the top and bottom strips are much bigger than the sides). `ready[i]`
/// false skips strip `i`.
pub fn paint_all(
    t: &Tables,
    w: i32,
    h: i32,
    strips: &[Strip; 4],
    maps: &[Vec<u16>],
    outs: [&mut [u8]; 4],
    ready: [bool; 4],
) {
    let threads =
        std::thread::available_parallelism().map_or(4, |n| n.get().clamp(1, PAINT_THREADS));
    let total: i64 = strips.iter().map(|s| i64::from(s.w) * i64::from(s.h)).sum();
    let per = (total / threads as i64).max(1);
    // The runs of rows, then dealt into `threads` groups of about the same number of pixels.
    let mut groups: Vec<Vec<Run<'_>>> = (0..threads).map(|_| Vec::new()).collect();
    let mut sums = vec![0i64; threads];
    for (i, ((s, map), out)) in strips.iter().zip(maps).zip(outs).enumerate() {
        if !ready[i] || s.w <= 0 || s.h <= 0 {
            continue;
        }
        let row = usize::try_from(s.w).unwrap_or(0);
        if map.len() < row * usize::try_from(s.h).unwrap_or(0) || out.len() < map.len() * 4 {
            continue;
        }
        let parts = (i64::from(s.w) * i64::from(s.h) / per).clamp(1, i64::from(s.h));
        let rows = (i64::from(s.h) + parts - 1) / parts;
        let rows = i32::try_from(rows).unwrap_or(s.h).max(1);
        let mut rest_out = out;
        let mut rest_map = &map[..];
        let mut y = s.y;
        while y < s.y + s.h {
            let n = rows.min(s.y + s.h - y);
            let len = row * usize::try_from(n).unwrap_or(0);
            let (o, more_out) = rest_out.split_at_mut(len * 4);
            let (m, more_map) = rest_map.split_at(len);
            rest_out = more_out;
            rest_map = more_map;
            // To the group with the fewest pixels so far.
            let g = (0..threads).min_by_key(|&g| sums[g]).unwrap_or(0);
            sums[g] += i64::from(s.w) * i64::from(n);
            groups[g].push((Strip { y, h: n, ..*s }, m, o));
            y += n;
        }
    }
    let run = |group: Vec<Run>| {
        for (part, m, o) in group {
            paint(t, w, h, part, m, o);
        }
    };
    let mut groups = groups.into_iter().filter(|g| !g.is_empty());
    let first = groups.next();
    std::thread::scope(|sc| {
        let mut left = Vec::new();
        for group in groups {
            // A thread the system refuses is no panic: its group is painted here instead. The group is handed over
            // through a slot, so it is still here when the spawn fails.
            let slot = std::sync::Arc::new(std::sync::Mutex::new(Some(group)));
            let theirs = std::sync::Arc::clone(&slot);
            let spawned = std::thread::Builder::new().spawn_scoped(sc, move || {
                if let Some(g) = theirs.lock().ok().and_then(|mut g| g.take()) {
                    run(g);
                }
            });
            if spawned.is_err() {
                left.push(slot);
            }
        }
        if let Some(g) = first {
            run(g);
        }
        for slot in left {
            if let Some(g) = slot.lock().ok().and_then(|mut g| g.take()) {
                run(g);
            }
        }
    });
}

/// One run of rows to paint: its part of a strip, its angle buckets and its pixels.
type Run<'a> = (Strip, &'a [u16], &'a mut [u8]);

/// The most threads one frame's paint uses (the calling thread included): a few, so the glow, repainted every frame
/// for a whole turn, never takes every core of the machine.
pub const PAINT_THREADS: usize = 6;

// ---- Claude's pointer ----

/// The pointer's glide to a new point (s), on [`open_ease`].
pub const GLIDE_S: f64 = 0.32;
/// The press ripple's time (s) and its widest radius (logical px at [`POINTER_SIZE`] 1).
pub const RIPPLE_S: f64 = 0.45;
pub const RIPPLE_R: f32 = 18.0;
/// How big Claude's pointer is drawn: the arrow, its label and the ripple, together (Max, 2026-12-07, verbatim: "give
/// claude a bigger cursor the current one is too small, make it at least 3x bigger"). Applied on top of the window's
/// scale, after its clamp, so it is 3 times at every DPI.
pub const POINTER_SIZE: f32 = 2.0;
/// How big the pointer's "Claude" label is drawn, apart from the arrow (PR 30; Max, 2026-12-07, verbatim: "the label
/// on the claude cursor is too big the cursor size is fine though"): the tooltip's own size, as before PR 27's 3x.
pub const LABEL_SIZE: f32 = 1.0;

/// The pointer's drawing scale: the window's scale (clamped as the rings' is) times [`POINTER_SIZE`].
pub fn pointer_scale(scale: f32) -> f32 {
    scale_of(scale) * POINTER_SIZE
}

/// The label's drawing scale: the window's scale (clamped as the rings' is) times [`LABEL_SIZE`]. Its place stays
/// at [`CHIP_AT`] times [`pointer_scale`], below right of the big arrow.
pub fn label_scale(scale: f32) -> f32 {
    scale_of(scale) * LABEL_SIZE
}

/// Claude's pointer: where it is, where it glides to, and a press to show when it gets there. Points are device px
/// from the page area's corner.
#[derive(Clone, Debug, Default)]
pub struct Pointer {
    shown: bool,
    from: (f64, f64),
    to: (f64, f64),
    since: f64,
    /// A press waits for the glide's end.
    press: bool,
    /// The ripple's start.
    ripple: Option<f64>,
    /// Points gone to and presses shown (for the e2e).
    pub moves: u64,
    pub presses: u64,
    /// The last press's point.
    pub pressed_at: (f64, f64),
}

impl Pointer {
    /// Glides to `(x, y)` (from where it is; a first point comes in from `enter`), with a ripple there if `press`.
    /// With `reduced` motion it jumps and shows no ripple.
    pub fn go(&mut self, now: f64, to: (f64, f64), press: bool, enter: (f64, f64), reduced: bool) {
        let here = if self.shown { self.at(now) } else { enter };
        self.shown = true;
        self.from = if reduced { to } else { here };
        self.to = to;
        self.since = now;
        self.press = press && !reduced;
        self.moves += 1;
        if press {
            self.presses += 1;
            self.pressed_at = to;
        }
    }

    pub fn hide(&mut self) {
        self.shown = false;
        self.press = false;
        self.ripple = None;
    }

    pub fn shown(&self) -> bool {
        self.shown
    }

    /// Where it is at `now`.
    pub fn at(&self, now: f64) -> (f64, f64) {
        let k = open_ease((now - self.since) / GLIDE_S);
        (
            self.from.0 + (self.to.0 - self.from.0) * k,
            self.from.1 + (self.to.1 - self.from.1) * k,
        )
    }

    /// Where it goes.
    pub fn target(&self) -> (f64, f64) {
        self.to
    }

    /// The ripple's progress at `now` (0 to 1), if one shows: a press starts it when the glide ends.
    pub fn ripple(&mut self, now: f64) -> Option<f64> {
        if self.press && now - self.since >= GLIDE_S {
            self.press = false;
            self.ripple = Some(now);
        }
        let k = (now - self.ripple?) / RIPPLE_S;
        if k >= 1.0 {
            self.ripple = None;
            return None;
        }
        Some(k.max(0.0))
    }
}

/// The arrow's outline, logical px, its tip at (0, 0).
pub const ARROW: [(f32, f32); 7] = [
    (0.0, 0.0),
    (0.0, 17.0),
    (4.2, 13.2),
    (7.0, 19.6),
    (9.8, 18.4),
    (7.0, 12.0),
    (12.2, 12.0),
];

/// Where the label's box sits from the tip, logical px.
pub const CHIP_AT: (f32, f32) = (12.0, 17.0);

fn inside(poly: &[(f32, f32)], x: f32, y: f32) -> bool {
    let mut c = false;
    let n = poly.len();
    for i in 0..n {
        let (a, b) = (poly[i], poly[(i + 1) % n]);
        if (a.1 > y) != (b.1 > y) && x < (b.0 - a.0) * (y - a.1) / (b.1 - a.1) + a.0 {
            c = !c;
        }
    }
    c
}

fn edge_distance(poly: &[(f32, f32)], x: f32, y: f32) -> f32 {
    let n = poly.len();
    let mut best = f32::MAX;
    for i in 0..n {
        let (a, b) = (poly[i], poly[(i + 1) % n]);
        let (vx, vy) = (b.0 - a.0, b.1 - a.1);
        let len = vx * vx + vy * vy;
        let t = if len > 0.0 {
            (((x - a.0) * vx + (y - a.1) * vy) / len).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let (px, py) = (a.0 + t * vx - x, a.1 + t * vy - y);
        best = best.min((px * px + py * py).sqrt());
    }
    best
}

/// A picture: premultiplied BGRA rows, `w` by `h`.
#[derive(Clone, Debug, Default)]
pub struct Pic {
    pub w: i32,
    pub h: i32,
    pub px: Vec<u8>,
}

impl Pic {
    pub fn new(w: i32, h: i32) -> Self {
        let n = usize::try_from(w.max(0)).unwrap_or(0) * usize::try_from(h.max(0)).unwrap_or(0);
        Pic {
            w: w.max(0),
            h: h.max(0),
            px: vec![0; n * 4],
        }
    }

    /// `src` over this picture with its corner at `(x, y)`.
    pub fn over(&mut self, src: &Pic, x: i32, y: i32) {
        for sy in 0..src.h {
            let ty = y + sy;
            if ty < 0 || ty >= self.h {
                continue;
            }
            for sx in 0..src.w {
                let tx = x + sx;
                if tx < 0 || tx >= self.w {
                    continue;
                }
                let si = ((sy * src.w + sx) * 4) as usize;
                let ti = ((ty * self.w + tx) * 4) as usize;
                let sa = u32::from(src.px[si + 3]);
                if sa == 0 {
                    continue;
                }
                for j in 0..4 {
                    let d = u32::from(self.px[ti + j]);
                    let s = u32::from(src.px[si + j]);
                    self.px[ti + j] = (s + (d * (255 - sa) + 127) / 255).min(255) as u8;
                }
            }
        }
    }

    /// The part `w` by `h` with its corner at (`x`, `y`), which lies inside the picture (as [`clip_to_area`] gives).
    pub fn crop(&self, x: i32, y: i32, w: i32, h: i32) -> Pic {
        let mut out = Pic::new(w, h);
        let row = usize::try_from(w.max(0)).unwrap_or(0) * 4;
        for r in 0..h.max(0) {
            let from = (((y + r) * self.w + x) * 4) as usize;
            let to = (r * w * 4) as usize;
            out.px[to..to + row].copy_from_slice(&self.px[from..from + row]);
        }
        out
    }
}

/// The arrow at the window's `scale` (drawn at [`pointer_scale`]), its tip at `(pad, pad)` of the picture: filled with
/// the glow's first and third colours from top to bottom, a white edge, a soft dark shadow. 4 by 4 samples a pixel.
/// Made once per scale (the caller keeps it).
pub fn arrow(scale: f32) -> (Pic, i32) {
    let s = pointer_scale(scale);
    let pad = (3.0 * s).ceil() as i32;
    let poly: Vec<(f32, f32)> = ARROW.iter().map(|&(x, y)| (x * s, y * s)).collect();
    let (mw, mh) = (13.0 * s, 20.5 * s);
    let w = (mw.ceil() as i32) + 2 * pad;
    let h = (mh.ceil() as i32) + 2 * pad;
    let mut pic = Pic::new(w, h);
    let edge = 1.3 * s;
    let (top, bottom) = (COLORS[0], COLORS[2]);
    for py in 0..h {
        for px in 0..w {
            let mut acc = [0f32; 4];
            for sy in 0..4 {
                for sx in 0..4 {
                    let x = px as f32 - pad as f32 + (sx as f32 + 0.5) / 4.0;
                    let y = py as f32 - pad as f32 + (sy as f32 + 0.5) / 4.0;
                    let inner = inside(&poly, x, y);
                    let d = edge_distance(&poly, x, y);
                    let c: Option<[f32; 4]> = if inner && d > edge {
                        let k = (y / mh).clamp(0.0, 1.0);
                        let mix = |i: usize| {
                            (f32::from(top[i]) + (f32::from(bottom[i]) - f32::from(top[i])) * k)
                                / 255.0
                        };
                        Some([mix(0), mix(1), mix(2), 1.0])
                    } else if inner || d <= edge * 0.6 {
                        Some([1.0, 1.0, 1.0, 1.0])
                    } else if d <= edge * 0.6 + 1.6 * s {
                        // The shadow just outside the white edge.
                        let a = 0.28 * (1.0 - (d - edge * 0.6) / (1.6 * s));
                        Some([0.0, 0.0, 0.0, a])
                    } else {
                        None
                    };
                    if let Some(c) = c {
                        for j in 0..3 {
                            acc[j] += c[j] * c[3];
                        }
                        acc[3] += c[3];
                    }
                }
            }
            let i = ((py * w + px) * 4) as usize;
            let q = |v: f32| ((v / 16.0).clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
            pic.px[i] = q(acc[2]);
            pic.px[i + 1] = q(acc[1]);
            pic.px[i + 2] = q(acc[0]);
            pic.px[i + 3] = q(acc[3]);
        }
    }
    (pic, pad)
}

/// The press ripple at progress `k` (0 to 1): a ring of the glow's first colour, widening and fading, its middle at
/// `(cx, cy)` of a picture `w` by `h`, at the window's `scale` (drawn at [`pointer_scale`]).
pub fn ripple(pic: &mut Pic, cx: f32, cy: f32, k: f64, scale: f32) {
    let s = pointer_scale(scale);
    let k = k.clamp(0.0, 1.0) as f32;
    let e = 1.0 - (1.0 - k) * (1.0 - k);
    let r = (4.0 + (RIPPLE_R - 4.0) * e) * s;
    let line = 2.0 * s;
    let fade = 0.85 * (1.0 - k);
    let c = COLORS[0];
    // Only the ring's box is drawn and blended (the picture is mostly the label and empty space).
    let reach = r + line + 1.0;
    let span = |c: f32, n: i32| {
        (
            ((c - reach).floor() as i32).clamp(0, n),
            ((c + reach).ceil() as i32).clamp(0, n),
        )
    };
    let ((x0, x1), (y0, y1)) = (span(cx, pic.w), span(cy, pic.h));
    let mut ring = Pic::new(x1 - x0, y1 - y0);
    for y in y0..y1 {
        for x in x0..x1 {
            let d = ((x as f32 + 0.5 - cx).powi(2) + (y as f32 + 0.5 - cy).powi(2)).sqrt();
            let a = (line / 2.0 + 0.5 - (d - r).abs()).clamp(0.0, 1.0) * fade;
            if a <= 0.0 {
                continue;
            }
            let i = (((y - y0) * ring.w + (x - x0)) * 4) as usize;
            let q = |v: f32| (v * 255.0 + 0.5) as u8;
            ring.px[i] = q(f32::from(c[2]) / 255.0 * a);
            ring.px[i + 1] = q(f32::from(c[1]) / 255.0 * a);
            ring.px[i + 2] = q(f32::from(c[0]) / 255.0 * a);
            ring.px[i + 3] = q(a);
        }
    }
    pic.over(&ring, x0, y0);
}

/// The part of a picture `size` big, its corner at `at` (device px from the page area's corner), that lies inside the
/// page area `area` (its width and height): the part's corner in the picture and its size. None when nothing of it
/// is inside. Claude's pointer is cut to the page this way, so a click near an edge does not draw over the terminal
/// panel or outside the window.
pub fn clip_to_area(
    at: (i32, i32),
    size: (i32, i32),
    area: (i32, i32),
) -> Option<(i32, i32, i32, i32)> {
    let x0 = at.0.max(0);
    let y0 = at.1.max(0);
    let x1 = (at.0 + size.0).min(area.0);
    let y1 = (at.1 + size.1).min(area.1);
    (x1 > x0 && y1 > y0).then(|| (x0 - at.0, y0 - at.1, x1 - x0, y1 - y0))
}

/// The pointer's whole picture at the window's `scale`: the ripple (at `k`, if one shows), the label `chip` (framed,
/// with its margin `m`, drawn at [`pointer_scale`]), the `arrow` from [`arrow`]. Gives the picture and where the tip
/// is in it.
pub fn pointer_pic(
    scale: f32,
    arrow: &(Pic, i32),
    chip: Option<&(Pic, i32)>,
    k: Option<f64>,
) -> (Pic, (i32, i32)) {
    let s = pointer_scale(scale);
    let (arrow, apad) = (&arrow.0, arrow.1);
    let rr = ((RIPPLE_R + 2.0) * s).ceil() as i32;
    // Boxes relative to the tip.
    let mut lo = (-rr, -rr);
    let mut hi = (rr, rr);
    let mut grow = |x0: i32, y0: i32, x1: i32, y1: i32| {
        lo = (lo.0.min(x0), lo.1.min(y0));
        hi = (hi.0.max(x1), hi.1.max(y1));
    };
    grow(-apad, -apad, arrow.w - apad, arrow.h - apad);
    let chip_at = (
        (CHIP_AT.0 * s).round() as i32,
        (CHIP_AT.1 * s).round() as i32,
    );
    if let Some((c, m)) = chip {
        grow(
            chip_at.0 - m,
            chip_at.1 - m,
            chip_at.0 - m + c.w,
            chip_at.1 - m + c.h,
        );
    }
    let mut pic = Pic::new(hi.0 - lo.0, hi.1 - lo.1);
    let tip = (-lo.0, -lo.1);
    if let Some(k) = k {
        ripple(&mut pic, tip.0 as f32, tip.1 as f32, k, scale);
    }
    if let Some((c, m)) = chip {
        pic.over(c, tip.0 + chip_at.0 - m, tip.1 + chip_at.1 - m);
    }
    pic.over(arrow, tip.0 - apad, tip.1 - apad);
    (pic, tip)
}

/// Whether Windows' "animation effects" are off (Settings, Accessibility, Visual effects): the system's own reduced
/// motion, which Chromium reads as `prefers-reduced-motion`.
pub fn reduced_motion() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW,
    };
    let mut on: i32 = 1;
    // SAFETY: a plain query into a live BOOL.
    let ok =
        unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, (&raw mut on).cast(), 0) }
            != 0;
    ok && on == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: f64, b: f64, e: f64) -> bool {
        (a - b).abs() <= e
    }

    #[test]
    fn the_curves_are_css_curves() {
        assert!(near(ease(0.0), 0.0, 1e-9) && near(ease(1.0), 1.0, 1e-9));
        // CSS `ease` at half time is about 0.8024.
        assert!(near(ease(0.5), 0.8024, 0.002), "{}", ease(0.5));
        // The opening curve rushes out: most of the way by a third of the time.
        assert!(open_ease(0.33) > 0.75, "{}", open_ease(0.33));
        assert!(near(open_ease(1.0), 1.0, 1e-9));
        let mut last = 0.0;
        for i in 0..=100 {
            let v = open_ease(f64::from(i) / 100.0);
            assert!(v + 1e-9 >= last);
            last = v;
        }
    }

    /// Max's formula: fast attack (22), slow release (9).
    #[test]
    fn the_level_attacks_fast_and_releases_slow() {
        let up = approach(0.0, 1.0, 0.1);
        assert!(near(up, 1.0 - (-2.2f64).exp(), 1e-12));
        let down = approach(1.0, 0.0, 0.1);
        assert!(near(down, (-0.9f64).exp(), 1e-12));
        assert!(up > 1.0 - down, "the attack is faster than the release");
        assert_eq!(approach(0.3, 0.3, 1.0), 0.3);
    }

    #[test]
    fn the_gradient_and_the_mask() {
        assert_eq!(conic(0.0), [188.0, 130.0, 243.0]);
        assert_eq!(conic(60.0), [245.0, 185.0, 234.0]);
        assert_eq!(conic(360.0), conic(0.0));
        assert_eq!(conic(-60.0), conic(300.0));
        let mid = conic(30.0);
        assert!(near(f64::from(mid[0]), (188.0 + 245.0) / 2.0, 0.01));
        // Closed: only a sliver at the right edge's middle.
        assert_eq!(mask(180.0, 0.0), 1.0);
        assert_eq!(mask(150.0, 0.0), 0.0);
        assert!(near(mask(169.0, 0.0), 0.5, 1e-9));
        // Open (400 deg): everything.
        for m in [0.0, 45.0, 90.0, 180.0, 270.0, 359.9] {
            assert_eq!(mask(m, R_OPEN), 1.0, "{m}");
        }
        // Half open: the right half and its soft edge.
        assert_eq!(mask(100.0, 180.0), 1.0);
        assert_eq!(mask(60.0, 180.0), 0.0);
    }

    /// A turn: the glow comes in from the right as it fades in, grows while an action runs, shrinks back between
    /// actions but stays, and leaves on the stop.
    #[test]
    fn a_turn_grows_during_actions_and_rests_between() {
        let mut g = Glow::new(false);
        assert!(g.frame(0.0, false).is_none(), "off before a turn");
        g.turn_start(1.0);
        let l = g.frame(1.0, false).unwrap();
        assert_eq!(l.opacity, 0.0);
        assert_eq!(l.r, 0.0);
        let mut t = 1.0;
        let mut look = l;
        while t < 2.0 {
            t += 1.0 / 60.0;
            look = g.frame(t, false).unwrap();
        }
        assert!(near(look.opacity, 1.0, 1e-9) && near(look.r, R_OPEN, 1e-6));
        assert!(look.level < 1e-9, "at rest before any action");
        // An action: the level climbs fast.
        let mut grown = 0.0;
        for _ in 0..30 {
            t += 1.0 / 60.0;
            grown = g.frame(t, true).unwrap().level;
        }
        assert!(grown > 0.99, "{grown}");
        assert_eq!(g.target(t), 1.0);
        // It ends: held a moment, then released slowly, still shown.
        t += 1.0 / 60.0;
        g.frame(t, false);
        assert_eq!(g.target(t + HOLD_S / 2.0), 1.0);
        let mut rest = 1.0;
        for _ in 0..120 {
            t += 1.0 / 60.0;
            rest = g.frame(t, false).unwrap().level;
        }
        assert!(rest < 0.05, "{rest}");
        assert!(g.on() && g.visible());
        assert!(g.peak() > 0.99);
        // The stop: it fades out and is gone after the reset.
        g.turn_stop(t, "stop");
        assert!(!g.on() && g.visible());
        let half = g.frame(t + 0.19, false).unwrap();
        assert!(half.opacity > 0.0 && half.opacity < 0.5, "{}", half.opacity);
        assert!(g.frame(t + 0.41, false).is_none());
        assert!(!g.visible());
        assert_eq!(g.ended(), "stop");
    }

    #[test]
    fn a_quiet_turn_ends_by_itself_and_a_request_starts_one() {
        let mut g = Glow::new(false);
        g.request(5.0, true);
        assert!(g.on());
        assert_eq!(g.turns(), 1);
        assert_eq!(g.target(5.1), 1.0, "a quick request grows the rings");
        assert_eq!(g.target(5.0 + PULSE_S + 0.01), 0.0);
        g.frame(5.0, false);
        g.frame(5.0 + IDLE_END_S - 1.0, false);
        assert!(g.on());
        g.frame(5.0 + IDLE_END_S + 0.5, false);
        assert!(!g.on());
        assert_eq!(g.ended(), "idle");
        // A long action is not idle.
        let mut g = Glow::new(false);
        g.turn_start(0.0);
        g.frame(0.0, true);
        g.frame(IDLE_END_S + 5.0, true);
        assert!(g.on());
        // A start while it leaves turns it back without a jump.
        let mut g = Glow::new(false);
        g.turn_start(0.0);
        g.frame(1.0, false);
        g.turn_stop(1.0, "stop");
        let o = g.frame(1.1, false).unwrap().opacity;
        g.turn_start(1.1);
        assert_eq!(g.turns(), 2);
        let o2 = g.frame(1.1, false).unwrap().opacity;
        assert!(near(o, o2, 1e-9));
        assert!(near(g.frame(1.5, false).unwrap().opacity, 1.0, 1e-9));
    }

    /// Review of PR 25: a turn that ends while an action runs does not carry `busy` into the next turn (no swell
    /// with no action), and every request grows the rings at least a moment (a click between two frames).
    #[test]
    fn a_new_turn_starts_at_rest_and_every_request_shows() {
        let mut g = Glow::new(false);
        g.turn_start(0.0);
        g.frame(0.5, true);
        g.turn_stop(1.0, "stop");
        g.frame(2.0, false);
        assert!(!g.visible());
        g.turn_start(3.0);
        g.frame(3.0, false);
        assert_eq!(g.target(3.01), 0.0, "no swell at a new turn's start");
        // The same through `clear`.
        let mut g = Glow::new(false);
        g.turn_start(0.0);
        g.frame(0.5, true);
        g.clear("off");
        g.turn_start(1.0);
        g.frame(1.0, false);
        assert_eq!(g.target(1.01), 0.0);
        // A request that is not answered at once still grows the rings for the hold.
        let mut g = Glow::new(false);
        g.request(10.0, false);
        assert_eq!(g.target(10.1), 1.0);
        assert_eq!(g.target(10.0 + HOLD_S + 0.01), 0.0);
    }

    /// Max's rule of 2026-12-09: a turn starts dark at the prompt and the glow comes in only at its first browser
    /// action; it stays between actions until the stop, and the next turn is dark again until it acts.
    #[test]
    fn the_glow_starts_at_the_first_browser_action_of_a_turn() {
        let mut g = Glow::new(false);
        // A prompt alone: dark for the whole turn, however long it runs.
        g.turn_reset(0.0);
        let mut t = 0.0;
        while t < 5.0 {
            t += 1.0 / 60.0;
            assert!(
                g.frame(t, false).is_none(),
                "no glow before an action at {t}"
            );
        }
        assert!(!g.on() && !g.visible());
        assert_eq!(g.turns(), 0, "a turn with no action is not counted");
        assert_eq!(g.target(t), 0.0);
        g.turn_stop(t, "stop");
        assert!(
            !g.visible() && g.ended() == "",
            "a dark turn's stop leaves nothing"
        );
        // The next turn's first action brings it in, grown.
        g.turn_reset(10.0);
        assert!(g.frame(10.5, false).is_none());
        g.request(11.0, false);
        assert!(g.on() && g.visible());
        assert_eq!(g.turns(), 1);
        assert_eq!(g.target(11.1), 1.0);
        // Between actions it stays (at rest), until the stop.
        let mut t = 11.0;
        while t < 14.0 {
            t += 1.0 / 60.0;
            assert!(g.frame(t, false).is_some());
        }
        assert!(g.on());
        assert_eq!(g.target(t), 0.0);
        g.request(t, true);
        assert_eq!(g.turns(), 1, "one turn, however many actions");
        g.turn_stop(t + 1.0, "stop");
        assert_eq!(g.ended(), "stop");
        assert!(g.frame(t + 1.01 + FADE_OUT_S.max(RESET_S), false).is_none());
        // The next prompt: dark again until a new action.
        g.turn_reset(20.0);
        assert!(g.frame(20.5, false).is_none());
        assert_eq!(g.turns(), 1);
        g.request(21.0, true);
        assert!(g.on());
        assert_eq!(g.turns(), 2);
    }

    /// A prompt while the last turn's glow is still on (its stop hook never came) sends it out; one that is
    /// leaving goes on leaving, and nothing grown or busy is carried into the new turn.
    #[test]
    fn a_prompt_ends_a_glow_left_on_and_does_not_relight_one_leaving() {
        let mut g = Glow::new(false);
        g.request(0.0, false);
        g.frame(0.0, false);
        g.frame(0.2, true);
        assert!(g.on());
        g.turn_reset(0.3);
        assert!(!g.on() && g.visible(), "it leaves with a fade");
        assert_eq!(g.ended(), "prompt");
        assert_eq!(g.target(0.31), 0.0, "nothing grown carried over");
        assert!(g.frame(0.31 + FADE_OUT_S.max(RESET_S), false).is_none());
        assert!(!g.visible());
        // Leaving when the prompt comes: it is not turned back on.
        let mut g = Glow::new(false);
        g.request(0.0, true);
        g.frame(1.0, false);
        g.turn_stop(1.0, "stop");
        g.turn_reset(1.1);
        assert!(!g.on());
        assert_eq!(g.ended(), "stop");
        assert!(g.frame(1.1, false).is_some(), "still fading");
        assert!(g.frame(1.01 + FADE_OUT_S.max(RESET_S), false).is_none());
        // Reset with an action under way at the last frame: the next action starts from rest, not swollen.
        let mut g = Glow::new(false);
        g.request(0.0, false);
        g.frame(0.5, true);
        g.turn_reset(1.0);
        g.frame(2.0, false);
        g.request(3.0, true);
        g.frame(3.0, false);
        assert!(g.level() < 1e-9, "the new turn starts at rest");
    }

    #[test]
    fn a_glow_at_rest_is_painted_every_other_frame() {
        let tick = std::time::Duration::from_millis(16);
        let mut g = Glow::new(false);
        g.request(0.0, false);
        let mut drawn = g.frame(0.0, true).expect("on");
        // Coming in and growing: every frame.
        for i in 1..=10 {
            let look = g.frame(f64::from(i) / 60.0, true).expect("on");
            assert!(paint_due(&drawn, &look, tick), "frame {i}");
            drawn = look;
        }
        // Long at rest: only the gradient turns, so one frame is skipped and the next is painted.
        let mut t = 10.0 / 60.0;
        while t < 6.0 {
            t += 1.0 / 60.0;
            drawn = g.frame(t, false).expect("on");
        }
        let next = g.frame(t + 1.0 / 60.0, false).expect("on");
        assert_ne!(next.angles, drawn.angles);
        assert!(!paint_due(&drawn, &next, tick));
        assert!(paint_due(&drawn, &next, tick * 2));
        // Leaving: every frame again.
        g.turn_stop(t + 2.0 / 60.0, "stop");
        let leaving = g.frame(t + 4.0 / 60.0, false).expect("still fading");
        assert!(paint_due(&drawn, &leaving, tick));
    }

    /// Review of PR 25: the corner is the exact blur of the inset frame. Far from a corner it is the one-edge
    /// value; at a corner it is symmetric and rounded (brighter on the diagonal than one edge alone), so there is
    /// no diagonal crease.
    #[test]
    fn the_corners_are_rounded_without_a_crease() {
        let at = |dx: f64, dy: f64, width: f64, sigma: f64| {
            box_part(dx, 0.0, sigma) * box_part(dy, 0.0, sigma)
                - box_part(dx, width, sigma) * box_part(dy, width, sigma)
        };
        for (width, sigma) in [(16.0, 16.0), (28.0, 16.0), (7.0, 5.0), (12.0, 5.0)] {
            for d in [0.0, 2.0, 10.0, 30.0, 60.0] {
                let far = at(d, 500.0, width, sigma);
                assert!((far - ring_alpha(d, width, sigma)).abs() < 1e-6, "{d}");
                assert!((at(d, 20.0, width, sigma) - at(20.0, d, width, sigma)).abs() < 1e-12);
            }
        }
        // On the diagonal inside the haze, more of the frame is near: brighter than along one edge.
        assert!(at(30.0, 30.0, 16.0, 16.0) > at(30.0, 500.0, 16.0, 16.0) + 0.01);
        // Smooth along a line across the diagonal: no step where dx and dy swap.
        let row: Vec<f64> = (20..=40)
            .map(|x| at(f64::from(x), 30.0, 16.0, 16.0))
            .collect();
        for w in row.windows(2) {
            assert!((w[0] - w[1]).abs() < 0.04, "{row:?}");
        }
    }

    /// The alpha of every pixel of a `w` by `h` area with the glow at `look`, as the four strips paint it.
    fn full_alpha(w: i32, h: i32, scale: f32, look: &Look, sizes: Sizes) -> Vec<u8> {
        let t = Tables::with(look, scale, sizes);
        let mut full = vec![0u8; (w * h) as usize];
        for s in strips(w, h, scale) {
            let angles = angle_map(w, h, s);
            let mut px = vec![0u8; (s.w * s.h * 4).max(0) as usize];
            paint(&t, w, h, s, &angles, &mut px);
            for y in 0..s.h {
                for x in 0..s.w {
                    let a = px[((y * s.w + x) * 4 + 3) as usize];
                    full[((s.y + y) * w + s.x + x) as usize] = a;
                }
            }
        }
        full
    }

    /// PR 27 and 29 (Max: "theres a very obvious opaque purple bar around the window, i just want the gradients
    /// fade"): no pixel of the glow is near opaque (over [`PEAK`]), at rest or grown, at the corners too, so no row
    /// along the edge is a solid line; the edge is lit; and inward from the brightest point (a few px in, as in the
    /// CSS) it only fades, along each edge and across a corner, to nothing in the page's middle.
    #[test]
    fn the_glow_is_a_fade_with_no_bar() {
        let cap = (f64::from(PEAK) * 255.0).ceil() as u8;
        for scale in [1.0f32, 1.5, 2.0] {
            for level in [0.0, 0.5, 1.0] {
                let (w, h) = (1500, 900);
                let full = full_alpha(w, h, scale, &opaque_look(level), Sizes::LOOK);
                let max = *full.iter().max().unwrap();
                assert!(max <= cap, "scale {scale} level {level}: max alpha {max}");
                let a = |x: i32, y: i32| full[(y * w + x) as usize];
                // The edge itself is lit, not faint.
                assert!(
                    a(w / 2, 0) >= 140,
                    "scale {scale} level {level}: {}",
                    a(w / 2, 0)
                );
                let lines: [Vec<u8>; 5] = [
                    (0..h / 2).map(|y| a(w / 2, y)).collect(),
                    (0..h / 2).map(|y| a(w / 2, h - 1 - y)).collect(),
                    (0..w / 2).map(|x| a(x, h / 2)).collect(),
                    (0..w / 2).map(|x| a(w - 1 - x, h / 2)).collect(),
                    (0..h / 2).map(|d| a(d, d)).collect(),
                ];
                for line in &lines {
                    let top = line.iter().max().unwrap();
                    let k = line.iter().position(|v| v == top).unwrap();
                    // The brightest point is near the edge (the CSS's band, blurred), not deep in.
                    assert!(
                        (k as f32) < 24.0 * scale,
                        "scale {scale} level {level}: peak at {k}"
                    );
                    for p in line[k..].windows(2) {
                        assert!(p[1] <= p[0], "scale {scale} level {level}: {line:?}");
                    }
                    assert_eq!(*line.last().unwrap(), 0, "the page's middle is untouched");
                }
            }
        }
    }

    /// PR 29 (Max: "make sure it really matches the look from the reference"): at the CSS's own size the hazes are
    /// what Chromium draws for Max's CSS (without `l1`), read from its render over black and over white at 1.5 times
    /// (2142 by 990 device px, the alpha down the top edge's middle; `docs/plan.md` PR 29). The CSS, the page, the
    /// render script and the measure script are in `tools/glow-ref/` to make these numbers again.
    #[test]
    fn at_the_css_size_it_is_the_browser_s_render() {
        let chromium: [(f64, [(usize, f64); 8]); 2] = [
            (
                0.0,
                [
                    (0, 0.64),
                    (2, 0.68),
                    (5, 0.71),
                    (10, 0.66),
                    (15, 0.55),
                    (20, 0.43),
                    (40, 0.20),
                    (60, 0.05),
                ],
            ),
            (
                1.0,
                [
                    (0, 0.75),
                    (2, 0.81),
                    (5, 0.87),
                    (10, 0.90),
                    (15, 0.85),
                    (20, 0.77),
                    (40, 0.49),
                    (60, 0.22),
                ],
            ),
        ];
        let (w, h) = (2142, 990);
        let s = strips(w, h, 1.5)[0];
        let angles = angle_map(w, h, s);
        for (level, want) in chromium {
            let t = Tables::with(&opaque_look(level), 1.5, Sizes::CSS);
            let mut px = vec![0u8; (s.w * s.h * 4) as usize];
            paint(&t, w, h, s, &angles, &mut px);
            for (d, a) in want {
                let got = f64::from(px[(d * s.w as usize + (w / 2) as usize) * 4 + 3]) / 255.0;
                assert!(
                    (got - a).abs() <= 0.03,
                    "level {level}, {d} px in: {got:.3}, Chromium {a}"
                );
            }
        }
    }

    /// PR 29 ("bigger and more noticeable"): the app's glow reaches about twice as far in as the CSS's at rest, and
    /// further still grown, as strong at the peak as the CSS at rest.
    #[test]
    fn the_glow_is_bigger_than_the_css() {
        let (w, h) = (1600, 1000);
        let depth = |level: f64, sizes: Sizes| {
            let full = full_alpha(w, h, 1.0, &opaque_look(level), sizes);
            let col: Vec<u8> = (0..h / 2).map(|y| full[(y * w + w / 2) as usize]).collect();
            let peak = *col.iter().max().unwrap();
            // The last row still at 10 % alpha.
            let d10 = col.iter().rposition(|&a| a >= 26).unwrap_or(0);
            (d10, peak)
        };
        let (css_rest, css_peak) = depth(0.0, Sizes::CSS);
        let (rest, rest_peak) = depth(0.0, Sizes::LOOK);
        let (grown, grown_peak) = depth(1.0, Sizes::LOOK);
        // At rest the CSS's own size (Max, 2026-12-08: "50% smaller but keep the opacity").
        assert!(rest.abs_diff(css_rest) <= 2, "rest {rest}, CSS {css_rest}");
        // Working is the rest a little more.
        assert!(
            (rest + 3..=rest + 15).contains(&grown),
            "grown {grown}, rest {rest}"
        );
        assert!(
            rest_peak + 3 >= css_peak && grown_peak >= rest_peak + 10,
            "{css_peak} {rest_peak} {grown_peak}"
        );
    }

    /// The exact cover of the two blurred rings, stacked and eased, at pixel (`x`, `y`) of a `w` by `h` area: each
    /// axis's blurred box with both of its sides (`phi(near) + phi(far) - 1`), in f64, with no short cut.
    fn exact_alpha(w: i32, h: i32, x: i32, y: i32, scale: f64, level: f64) -> f64 {
        let span = |a: i32, b: i32, inset: f64, sg: f64| {
            (box_part(f64::from(a), inset, sg) + box_part(f64::from(b), inset, sg) - 1.0).max(0.0)
        };
        let mut acc = 0.0f64;
        for l in &LAYERS {
            let (width, blur) = Sizes::LOOK.layer(l, level);
            let (wd, sg) = (f64::from(width) * scale, f64::from(blur) * scale);
            let a = (span(x, w - 1 - x, 0.0, sg) * span(y, h - 1 - y, 0.0, sg)
                - span(x, w - 1 - x, wd, sg) * span(y, h - 1 - y, wd, sg))
            .clamp(0.0, 1.0);
            acc = a + acc * (1.0 - a);
        }
        f64::from(Sizes::LOOK.soften(acc as f32)) * 255.0
    }

    /// The paint's short cut away from the corners gives the exact cover of the blurred frame within 1.5 of 255,
    /// everywhere, at scales 1 and 1.5.
    #[test]
    fn the_paint_is_the_exact_cover() {
        let (w, h) = (900, 700);
        for scale in [1.0f32, 1.5] {
            for level in [0.0, 1.0] {
                let full = full_alpha(w, h, scale, &opaque_look(level), Sizes::LOOK);
                for y in (0..h).step_by(3) {
                    for x in (0..w).step_by(3) {
                        let want = exact_alpha(w, h, x, y, f64::from(scale), level);
                        let got = f64::from(full[(y * w + x) as usize]);
                        assert!(
                            (got - want).abs() <= 1.5,
                            "scale {scale} level {level} ({x}, {y}): {got} not {want:.1}"
                        );
                    }
                }
            }
        }
    }

    /// A page area smaller than twice the glow's reach (a small window, a big docked terminal): the two sides add up
    /// as the CSS's blurred box does, so the middle has no crease (no V where the nearest edge swaps), the area is
    /// symmetric, the paint is the exact cover, and no pixel passes the peak.
    #[test]
    fn a_small_area_has_no_crease() {
        let cap = (f64::from(PEAK) * 255.0).ceil() as u8;
        for (w, h) in [(400, 200), (200, 400), (300, 120)] {
            for level in [0.0, 1.0] {
                let full = full_alpha(w, h, 1.0, &opaque_look(level), Sizes::LOOK);
                let a = |x: i32, y: i32| full[(y * w + x) as usize];
                assert!(*full.iter().max().unwrap() <= cap, "{w}x{h} level {level}");
                for y in 0..h {
                    for x in (0..w).step_by(7) {
                        let want = exact_alpha(w, h, x, y, 1.0, level);
                        let got = f64::from(a(x, y));
                        assert!(
                            (got - want).abs() <= 1.5,
                            "{w}x{h} level {level} ({x}, {y}): {got} not {want:.1}"
                        );
                        assert!(
                            a(x, y).abs_diff(a(w - 1 - x, h - 1 - y)) <= 1,
                            "{w}x{h}: not symmetric at ({x}, {y})"
                        );
                    }
                }
                // Across the middle the column is flat at its lowest point: the slope there is no bigger than a step
                // or two, not the steep V the nearest edge alone gives.
                let col: Vec<u8> = (0..h).map(|y| a(w / 2, y)).collect();
                let mid = (h / 2) as usize;
                assert!(
                    col[mid - 1].abs_diff(col[mid - 4]) <= 2,
                    "{w}x{h} level {level}: a crease in the middle {:?}",
                    &col[mid - 6..mid + 6]
                );
                let row: Vec<u8> = (0..w).map(|x| a(x, h / 2)).collect();
                let mid = (w / 2) as usize;
                assert!(
                    row[mid - 1].abs_diff(row[mid - 4]) <= 2,
                    "{w}x{h} level {level}: a crease in the middle {:?}",
                    &row[mid - 6..mid + 6]
                );
            }
        }
    }

    /// A fade and the mask's soft edge scale the same look: at half the opacity every pixel is half as strong (within
    /// a byte), the eased top included, so the profile keeps its shape while it fades in and out.
    #[test]
    fn a_fade_scales_the_same_look() {
        let (w, h) = (900, 700);
        for level in [0.0, 1.0] {
            let full = full_alpha(w, h, 1.0, &opaque_look(level), Sizes::LOOK);
            let half = full_alpha(
                w,
                h,
                1.0,
                &Look {
                    opacity: 0.5,
                    ..opaque_look(level)
                },
                Sizes::LOOK,
            );
            for (i, (&f, &g)) in full.iter().zip(&half).enumerate() {
                assert!(
                    (f64::from(f) / 2.0 - f64::from(g)).abs() <= 1.0,
                    "level {level} pixel {i}: {g} at half, {f} at full"
                );
            }
        }
    }

    /// By hand, in an optimised build: one grown frame's paint at 4K, the four strips in parallel as the windows paint
    /// them (`cargo test -p fb --profile relcheck paint_cost_4k -- --ignored --nocapture`).
    #[test]
    #[ignore = "a timing for a person to read"]
    fn paint_cost_4k() {
        let (w, h) = (3840, 2160);
        for scale in [1.0f32, 1.5, 2.0] {
            let st = strips(w, h, scale);
            let maps: Vec<Vec<u16>> = st.iter().map(|&s| angle_map(w, h, s)).collect();
            let mut bufs: Vec<Vec<u8>> = st
                .iter()
                .map(|s| vec![0u8; (s.w * s.h * 4) as usize])
                .collect();
            let mut best = f64::MAX;
            for _ in 0..40 {
                let t0 = std::time::Instant::now();
                let t = Tables::new(&opaque_look(1.0), scale);
                let [a, b, c, d] = &mut bufs[..] else {
                    unreachable!()
                };
                paint_all(&t, w, h, &st, &maps, [a, b, c, d], [true; 4]);
                best = best.min(t0.elapsed().as_secs_f64() * 1000.0);
            }
            println!(
                "4K grown at scale {scale}: band {} px, best of 40 {best:.2} ms",
                band(scale)
            );
        }
    }

    #[test]
    fn the_easing_keeps_low_alpha_and_stays_under_the_peak() {
        let s = Sizes::LOOK;
        assert_eq!(s.soften(0.3), 0.3);
        assert_eq!(s.soften(KNEE), KNEE);
        let mut last = 0.0;
        for i in 0..=100 {
            let v = s.soften(i as f32 / 100.0);
            assert!(v >= last && v < PEAK, "{i}: {v}");
            last = v;
        }
        assert_eq!(Sizes::CSS.soften(0.95), 0.95, "the CSS is not eased");
    }

    /// The tables stop where no ring shows any more: less deep at rest than grown.
    #[test]
    fn the_reach_follows_the_level() {
        let rest = Tables::new(&opaque_look(0.0), 1.0).reach();
        let grown = Tables::new(&opaque_look(1.0), 1.0).reach();
        assert!(rest < grown, "{rest} {grown}");
        assert!(grown <= usize::try_from(band(1.0)).unwrap());
    }

    #[test]
    fn reduced_motion_fades_without_spin_or_sweep() {
        let mut g = Glow::new(true);
        g.turn_start(0.0);
        let a = g.frame(0.09, false).unwrap();
        assert!(near(a.opacity, 0.5, 1e-9));
        assert_eq!(a.r, R_OPEN);
        // Review of PR 37: the mask is open at once, but the entrance is over only when the fade in is.
        assert!(!g.opened(0.09) && !g.opened(0.128));
        assert!(g.opened(FADE_IN_S + 1e-9));
        let b = g.frame(3.0, false).unwrap();
        assert_eq!(b.angles, [0.0; 2]);
        // With motion the hazes turn, the first one backwards.
        let mut g = Glow::new(false);
        g.turn_start(0.0);
        let l = g.frame(1.0, false).unwrap();
        assert!(near(l.angles[0], 360.0 - 100.0, 1e-9));
        assert!(near(l.angles[1], 360.0 / 6.5, 1e-9));
    }

    fn opaque_look(level: f64) -> Look {
        Look {
            opacity: 1.0,
            r: R_OPEN,
            level,
            angles: [0.0; 2],
        }
    }

    /// The rings' reach into the page: wider and brighter when grown.
    #[test]
    fn grown_rings_reach_further_in() {
        let (w, h) = (400, 300);
        let s = strips(w, h, 1.0)[0];
        let angles = angle_map(w, h, s);
        let reach = |level: f64| {
            let t = Tables::new(&opaque_look(level), 1.0);
            let mut px = vec![0u8; (s.w * s.h * 4) as usize];
            paint(&t, w, h, s, &angles, &mut px);
            // Down the middle column of the top strip: the last row with alpha over 8.
            let x = (w / 2) as usize;
            let col: Vec<u8> = (0..s.h as usize)
                .map(|y| px[(y * s.w as usize + x) * 4 + 3])
                .collect();
            (col.iter().rposition(|&a| a > 8).unwrap_or(0), col)
        };
        let (rest, rc) = reach(0.0);
        let (grown, gc) = reach(1.0);
        assert!(grown > rest + 3, "rest {rest}, grown {grown}");
        // The edge itself is lit both ways (a haze, not a bar), the inside of the page untouched.
        assert!(rc[0] > 80 && gc[0] >= rc[0], "{} {}", rc[0], gc[0]);
        assert!(gc[20] > rc[20]);
        assert_eq!(*rc.last().unwrap(), 0);
    }

    #[test]
    fn the_strips_cover_the_edges_once() {
        let (w, h) = (300, 200);
        let st = strips(w, h, 1.0);
        let b = band(1.0);
        assert_eq!(b, 70, "l3 grown (16 + 6 px) and three of its blurs (16 px)");
        let mut hit = vec![0u8; (w * h) as usize];
        for s in st {
            for y in s.y..s.y + s.h {
                for x in s.x..s.x + s.w {
                    hit[(y * w + x) as usize] += 1;
                }
            }
        }
        for y in 0..h {
            for x in 0..w {
                let d = x.min(y).min(w - 1 - x).min(h - 1 - y);
                let want = u8::from(d < b);
                assert_eq!(hit[(y * w + x) as usize], want, "({x}, {y})");
            }
        }
        // A small area: the band is cut to half of it, nothing overlaps.
        let small = strips(40, 30, 2.0);
        assert_eq!(small[0].h, 15);
        assert_eq!(small[2].h, 0);
    }

    #[test]
    fn the_colour_follows_the_angle_and_the_mask_hides_the_left_while_it_opens() {
        let (w, h) = (400, 400);
        let st = strips(w, h, 1.0);
        let px_at = |look: &Look, s: Strip, x: i32, y: i32| {
            let angles = angle_map(w, h, s);
            let t = Tables::new(look, 1.0);
            let mut px = vec![0u8; (s.w * s.h * 4) as usize];
            paint(&t, w, h, s, &angles, &mut px);
            let i = (((y - s.y) * s.w + (x - s.x)) * 4) as usize;
            [px[i], px[i + 1], px[i + 2], px[i + 3]]
        };
        // The top edge's middle is the gradient's start (#bc82f3), the haze there lit but see-through.
        let top = px_at(&opaque_look(0.0), st[0], 200, 0);
        assert!(top[3] > 120 && top[3] < 218, "{top:?}");
        assert!(top[0] > top[1] && top[2] > top[1], "purple: {top:?}");
        // Half open from the right: the right edge lit, the left edge dark.
        let half = Look {
            r: 180.0,
            ..opaque_look(0.0)
        };
        assert!(px_at(&half, st[3], 399, 200)[3] > 80);
        assert_eq!(px_at(&half, st[2], 0, 200)[3], 0);
    }

    #[test]
    fn the_pointer_glides_and_ripples_on_arrival() {
        let mut p = Pointer::default();
        p.go(0.0, (100.0, 50.0), true, (300.0, 50.0), false);
        assert_eq!(p.at(0.0), (300.0, 50.0));
        let mid = p.at(GLIDE_S / 2.0).0;
        assert!(mid < 200.0 && mid > 100.0, "{mid}");
        assert_eq!(p.at(GLIDE_S + 0.01), (100.0, 50.0));
        assert!(p.ripple(0.1).is_none(), "no ripple before it arrives");
        assert!(p.ripple(GLIDE_S).is_some());
        assert!(p.ripple(GLIDE_S + RIPPLE_S + 0.01).is_none());
        assert_eq!((p.moves, p.presses), (1, 1));
        // Reduced motion: it jumps, no ripple.
        let mut p = Pointer::default();
        p.go(0.0, (10.0, 10.0), true, (300.0, 50.0), true);
        assert_eq!(p.at(0.0), (10.0, 10.0));
        assert!(p.ripple(1.0).is_none());
    }

    #[test]
    fn the_pointer_picture_has_its_arrow_at_the_tip() {
        let chip = Pic {
            w: 40,
            h: 20,
            px: [40u8, 30, 20, 255].repeat(800),
        };
        let k = POINTER_SIZE;
        let (pic, tip) = pointer_pic(1.0, &arrow(1.0), Some(&(chip, 4)), Some(0.5));
        assert!(pic.w > 40 && pic.h > 30);
        let at = |x: f32, y: f32| {
            (((tip.1 + (y * k) as i32) * pic.w + tip.0 + (x * k) as i32) * 4) as usize
        };
        // Just inside the tip: the arrow's white edge or fill, opaque.
        let i = at(0.4, 3.0);
        assert!(pic.px[i + 3] > 200, "{:?}", &pic.px[i..i + 4]);
        // Inside the arrow lower down: the fill, purple to blue.
        let i = at(3.0, 10.0);
        assert!(
            pic.px[i] > pic.px[i + 1],
            "blue over green: {:?}",
            &pic.px[i..i + 4]
        );
        // The label: below right of the tip.
        let cx = tip.0 + (CHIP_AT.0 * k).round() as i32 + 10;
        let cy = tip.1 + (CHIP_AT.1 * k).round() as i32 + 8;
        let i = ((cy * pic.w + cx) * 4) as usize;
        assert_eq!(&pic.px[i..i + 4], &[40, 30, 20, 255]);
    }

    /// PR 27 made the arrow 3x; 2026-12-08 (Max: "a bit too big make it 33 % smaller") it is [`POINTER_SIZE`] (2x) its
    /// old size at every scale, and past the rings' DPI clamp (4) it stays the clamp's size; the ripple grows with it.
    #[test]
    fn the_pointer_is_its_size_at_every_scale() {
        for scale in [1.0f32, 1.25, 1.5, 2.0, 3.0, 4.0] {
            let (a, pad) = arrow(scale);
            // The arrow's outline is 13 by 20.5 logical px at size 1.
            let body_w = a.w - 2 * pad;
            let body_h = a.h - 2 * pad;
            assert!(
                body_w as f32 >= 13.0 * POINTER_SIZE * scale - 1.0
                    && body_h as f32 >= 20.5 * POINTER_SIZE * scale - 1.0,
                "scale {scale}: {body_w} x {body_h}"
            );
        }
        let (at4, at5) = (arrow(4.0).0, arrow(5.0).0);
        assert_eq!((at5.w, at5.h), (at4.w, at4.h), "clamped at 4");
        // The ripple's widest ring grows with it.
        let mut big = Pic::new(400, 400);
        ripple(&mut big, 200.0, 200.0, 0.9, 1.0);
        let lit = (0..400)
            .filter(|&x| big.px[((200 * 400 + x) * 4 + 3) as usize] > 0)
            .min();
        let r = 200 - lit.expect("a ring");
        assert!(
            r as f32 >= 0.9 * RIPPLE_R * POINTER_SIZE - 2.0,
            "ripple radius {r}"
        );
    }

    /// PR 27 review: the 3x pointer near the page's bottom right corner is cut to the page, so its label and ripple
    /// do not show over the terminal panel or outside the window.
    #[test]
    fn the_pointer_is_cut_to_the_page_area() {
        let scale = 1.5;
        let (pic, tip) = pointer_pic(scale, &arrow(scale), None, Some(0.5));
        let area = (1200, 800);
        // The tip 3 px inside the bottom right corner.
        let at = (area.0 - 3 - tip.0, area.1 - 3 - tip.1);
        let (x, y, w, h) = clip_to_area(at, (pic.w, pic.h), area).expect("a part shows");
        assert_eq!((x, y), (0, 0), "cut on the right and the bottom only");
        assert_eq!((at.0 + x + w, at.1 + y + h), area, "it ends at the corner");
        assert!(w < pic.w && h < pic.h);
        let part = pic.crop(x, y, w, h);
        assert_eq!((part.w, part.h), (w, h));
        // The tip's pixel is the same in the part.
        let i = |p: &Pic, px: i32, py: i32| ((py * p.w + px) * 4) as usize;
        let (tx, ty) = (tip.0 + 1, tip.1 + 2);
        assert_eq!(
            &part.px[i(&part, tx - x, ty - y)..i(&part, tx - x, ty - y) + 4],
            &pic.px[i(&pic, tx, ty)..i(&pic, tx, ty) + 4]
        );
        // The top left corner cuts the other two sides; all inside is not cut; all outside is nothing.
        let (x, y, w, h) = clip_to_area((-10, -20), (pic.w, pic.h), area).expect("a part");
        assert_eq!((x, y, w, h), (10, 20, pic.w - 10, pic.h - 20));
        assert_eq!(
            clip_to_area((5, 5), (pic.w, pic.h), area),
            Some((0, 0, pic.w, pic.h))
        );
        assert_eq!(clip_to_area((area.0, 0), (pic.w, pic.h), area), None);
        assert_eq!(clip_to_area((0, -pic.h), (pic.w, pic.h), area), None);
    }

    /// The ripple drawn only in its box gives the same pixels as one drawn over the whole picture.
    #[test]
    fn the_ripple_lands_where_its_middle_is() {
        let mut pic = Pic::new(300, 200);
        ripple(&mut pic, 120.0, 90.0, 0.5, 1.0);
        let lit: Vec<(i32, i32)> = (0..200)
            .flat_map(|y| (0..300).map(move |x| (x, y)))
            .filter(|&(x, y)| pic.px[((y * 300 + x) * 4 + 3) as usize] > 0)
            .collect();
        assert!(!lit.is_empty());
        let (sx, sy) = lit.iter().fold((0i64, 0i64), |a, &(x, y)| {
            (a.0 + i64::from(x), a.1 + i64::from(y))
        });
        let n = lit.len() as i64;
        assert!(
            (sx / n - 120).abs() <= 1 && (sy / n - 90).abs() <= 1,
            "{} {}",
            sx / n,
            sy / n
        );
    }
}
