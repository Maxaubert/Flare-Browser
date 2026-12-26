//! The send indicator (docs/quick-message.md 2.2, "After the send"). Max's pick of 2026-12-09: variant 5, "Pulsing
//! rainbow dot", of `docs/mockups/2026-12-09-send-indicator.html`.
//!
//! - After Enter the bar pinches into a lit dot as before. At 60 % of the pinch (216 ms, where the bar's own dot would
//!   start to shrink away) this dot takes over at the same place: the white dot fades out (260 ms), a dot in the
//!   work glow's colours fades in over it (200 ms), and the whole shrinks to 46 % (300 ms). Then it turns (one turn in
//!   2.4 s) and breathes (0.86 to 1.12 in 1.5 s, its halo from a small lilac one to a wider pink one).
//! - It stays until Claude starts on the message:
//!   - Claude's first browser action in the turn (the helper's first request that is not quiet, the one that lights
//!     the work glow): it bursts out into the glow (to 5 times its size as it fades, 560 ms). With the glow turned
//!     off it only fades.
//!   - A card comes (`show_card`, the stop hook's fallback, a notice, a question): the dot glides to the card's
//!     bottom-left corner, 28 px in, shrinking to 60 % (340 ms), and fades from 280 ms (200 ms) as the card comes in.
//!   - The turn ends with no card, or nothing comes within [`WAIT_MAX`]: it fades (260 ms).
//!   - The bar opens again (its key): the dot goes at once.
//! - A text queued behind a turn that runs, the dot does not take that turn's requests, card or end for its own: it
//!   is armed only once its own prompt starts a turn (the prompt hook says the bar wrote it). An armed dot's time
//!   starts again then.
//! - It is drawn here, in Rust, into a layered window of its own (owned by the main window, click-through, never
//!   activated: `fb_win::layered::create_overlay`), not by Slint: the software renderer has no conic gradient and no
//!   blur, and the burst and the glide go far outside the bar's window.
//! - Without Windows' animation effects (`Motion.reduce`) it is a still rainbow dot that goes at once.
//!
//! [`Dot`] is the state machine (events in, a [`Look`] out), [`paint`] the picture; the window's part is at the end.

use std::time::{Duration, Instant};

use slint::ComponentHandle;
use windows_sys::Win32::Foundation::{HWND, POINT};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GA_ROOTOWNER, GW_HWNDPREV, GWL_EXSTYLE, GetAncestor, GetForegroundWindow, GetWindow,
    GetWindowLongPtrW, HWND_TOP, IsIconic, SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOOWNERZORDER, SWP_NOSIZE, SetWindowPos, ShowWindow,
};

use crate::{Ctl, with_win};

/// How long the dot waits for Claude to start, from the send or from when its own turn began.
pub const WAIT_MAX: Duration = Duration::from_secs(60);
/// The dot's settle after the hand-off: it shrinks to [`SMALL`], the white dot fades out, the rainbow one in.
pub const SETTLE_FOR: Duration = Duration::from_millis(300);
const WHITE_OUT: Duration = Duration::from_millis(260);
const RAINBOW_IN: Duration = Duration::from_millis(200);
/// The endings: the burst into the glow, the glide to the card (its fade starts at [`CARD_FADE_AT`]), the fade.
pub const BURST_FOR: Duration = Duration::from_millis(560);
pub const CARD_MOVE: Duration = Duration::from_millis(340);
pub const CARD_FADE_AT: Duration = Duration::from_millis(280);
pub const CARD_FADE: Duration = Duration::from_millis(200);
pub const FADE_FOR: Duration = Duration::from_millis(260);
/// One turn of the colours, and one breath.
const SPIN: f32 = 2.4;
const BREATHE: f32 = 1.5;
/// The dot's size (logical px) as the pinch leaves it, its size while it waits, the burst's end and the share it
/// keeps at the card.
pub const SIZE: f32 = 52.0;
pub const SMALL: f32 = 0.46;
pub const BURST_TO: f32 = 5.0;
const AT_CARD: f32 = 0.6;
/// A rainbow dot wider than this (device px of radius) is painted in 2 x 2 blocks.
const BIG: f32 = 120.0;
/// How far in from the card's bottom-left corner the dot ends (logical px).
pub const CARD_IN: f32 = 28.0;
/// How far into the pinch the dot takes over (its 216 ms of 360: the bar's dot is fully lit and starts to shrink).
pub const HAND_OVER_AT: f32 = 0.6;
/// The work glow's colours, in turn around the dot (the first comes again at the end).
pub const COLOURS: [[u8; 3]; 6] = [
    [0xbc, 0x82, 0xf3],
    [0xf5, 0xb9, 0xea],
    [0x8d, 0x9f, 0xff],
    [0xff, 0x67, 0x78],
    [0xff, 0xba, 0x71],
    [0xc6, 0x86, 0xff],
];
/// The pinch's lit dot (`quick/dot.svg`): a radial gradient, its stops and colours.
const WHITE_STOPS: [(f32, [u8; 3]); 4] = [
    (0.0, [0xff, 0xff, 0xff]),
    (0.35, [0xd9, 0xc9, 0xff]),
    (0.75, [0xa3, 0x5c, 0xff]),
    (1.0, [0x7a, 0x6c, 0xff]),
];
/// The halo at the breath's two ends: blur and spread (logical px at the dot's full size), colour and alpha.
const HALO_IN: (f32, f32, [u8; 3], f32) = (10.0, 2.0, [0xbc, 0x82, 0xf3], 0.6);
const HALO_OUT: (f32, f32, [u8; 3], f32) = (22.0, 7.0, [0xff, 0x67, 0x78], 0.4);

/// What the dot is doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Idle,
    Waiting,
    Burst,
    ToCard,
    Fade,
}

impl Phase {
    pub fn word(self) -> &'static str {
        match self {
            Phase::Idle => "idle",
            Phase::Waiting => "waiting",
            Phase::Burst => "burst",
            Phase::ToCard => "to_card",
            Phase::Fade => "fade",
        }
    }
}

/// Why the dot went.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    /// Claude's first browser action.
    Work,
    /// A card came.
    Card,
    /// The turn ended with no card (or was stopped, or the session ended).
    Turn,
    /// Nothing came within the wait.
    Timeout,
    /// The bar opened again.
    Reopen,
}

impl End {
    pub fn word(self) -> &'static str {
        match self {
            End::Work => "work",
            End::Card => "card",
            End::Turn => "turn",
            End::Timeout => "timeout",
            End::Reopen => "reopen",
        }
    }
}

/// An ending that came before the pinch handed over (the dot is not there yet): it is played as soon as it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Early {
    /// Claude's first browser action (`true`: the glow shows).
    Work(bool),
    Card,
    Turn,
}

/// A dot still due from a send's pinch: whether its events are its own, and the first ending that came meanwhile.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pending {
    pub armed: bool,
    pub early: Option<Early>,
}

impl Pending {
    pub fn new(armed: bool) -> Self {
        Self { armed, early: None }
    }

    /// An ending came before the dot: kept when the dot takes events (it is armed) and none came before it.
    pub fn keep(&mut self, e: Early) -> bool {
        if !self.armed || self.early.is_some() {
            return false;
        }
        self.early = Some(e);
        true
    }
}

/// While the dot only waits (settled, turning and breathing), a frame at most this often: every second step of the
/// 16 ms timer (a little under 32 ms, so the second step is never just short), about 30 a second.
pub const WAIT_STEP: Duration = Duration::from_millis(30);

/// Whether a frame is worth putting on the screen: never one like the last (a still dot, no motion); while the dot
/// is `calm` (it only waits) no more often than [`WAIT_STEP`].
pub fn paint_due(calm: bool, same: bool, since: Duration) -> bool {
    !same && (!calm || since >= WAIT_STEP)
}

/// The halo under the rainbow dot: its blur and spread (logical px, before the dot's scale), colour and alpha.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Halo {
    pub blur: f32,
    pub spread: f32,
    pub rgb: [f32; 3],
    pub alpha: f32,
}

/// One frame of the dot: its middle (device px on the screen), the white dot's alpha, the rainbow dot's alpha, the
/// scale of the whole (`sc`, of [`SIZE`]) and the rainbow dot's breath on top of it, the colours' turn (degrees), its
/// halo and the scale the halo is drawn at, and the opacity of it all.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    pub x: f32,
    pub y: f32,
    pub white: f32,
    pub rainbow: f32,
    pub sc: f32,
    pub breath: f32,
    pub angle: f32,
    pub halo: Halo,
    pub halo_scale: f32,
    pub opacity: f32,
}

/// CSS's `cubic-bezier(x1, y1, x2, y2)` at `t` (0 to 1).
pub fn cubic_bezier(x1: f32, y1: f32, x2: f32, y2: f32, t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    let b = |a: f32, c: f32, s: f32| {
        let u = 1.0 - s;
        3.0 * u * u * s * a + 3.0 * u * s * s * c + s * s * s
    };
    // The curve's x is monotonic: a bisection finds the s whose x is t.
    let (mut lo, mut hi) = (0.0_f32, 1.0_f32);
    for _ in 0..30 {
        let mid = (lo + hi) / 2.0;
        if b(x1, x2, mid) < t {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    b(y1, y2, (lo + hi) / 2.0)
}

/// The mockup's ease-out (`cubic-bezier(0.16, 1, 0.3, 1)`).
pub fn ease(t: f32) -> f32 {
    cubic_bezier(0.16, 1.0, 0.3, 1.0, t)
}

/// CSS's `ease-in-out`.
fn ease_in_out(t: f32) -> f32 {
    cubic_bezier(0.42, 0.0, 0.58, 1.0, t)
}

fn share(d: Duration, span: Duration) -> f32 {
    (d.as_secs_f32() / span.as_secs_f32().max(0.001)).clamp(0.0, 1.0)
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// How far into its breath the dot is `secs` after the send (0: in, 1: out): ease-in-out out and back in.
pub fn breath_at(secs: f32) -> f32 {
    let u = (secs / BREATHE).rem_euclid(1.0);
    if u < 0.5 {
        ease_in_out(u / 0.5)
    } else {
        1.0 - ease_in_out((u - 0.5) / 0.5)
    }
}

/// The halo `k` into the breath.
fn halo_at(k: f32) -> Halo {
    let c = |i: usize| lerp(f32::from(HALO_IN.2[i]), f32::from(HALO_OUT.2[i]), k) / 255.0;
    Halo {
        blur: lerp(HALO_IN.0, HALO_OUT.0, k),
        spread: lerp(HALO_IN.1, HALO_OUT.1, k),
        rgb: [c(0), c(1), c(2)],
        alpha: lerp(HALO_IN.3, HALO_OUT.3, k),
    }
}

/// The send indicator's state: what it does, since when, where, and why it went last.
#[derive(Clone, Debug)]
pub struct Dot {
    pub phase: Phase,
    /// When the phase began, and when the dot came (its turn and breath count from there).
    since: Instant,
    born: Instant,
    /// When it gives up waiting.
    deadline: Instant,
    /// How long it waits (from its arming).
    pub wait: Duration,
    /// It takes the turn's events for its own (its text was not queued behind another turn, or its turn began).
    pub armed: bool,
    /// Windows' animation effects are off: a still dot that goes at once.
    pub reduce: bool,
    /// Where it is (device px), where it goes (the card's corner), and its size when the ending began.
    pub at: (f32, f32),
    pub to: Option<(f32, f32)>,
    from_sc: f32,
    from_breath: f32,
    pub ended: Option<End>,
}

impl Dot {
    pub fn new(now: Instant) -> Self {
        Self {
            phase: Phase::Idle,
            since: now,
            born: now,
            deadline: now,
            wait: WAIT_MAX,
            armed: false,
            reduce: false,
            at: (0.0, 0.0),
            to: None,
            from_sc: SMALL,
            from_breath: 1.0,
            ended: None,
        }
    }

    /// The dot comes at `at` (device px), as the pinch hands over. `armed`: no other turn runs, so the next events
    /// are its own.
    pub fn start(&mut self, now: Instant, at: (f32, f32), armed: bool, reduce: bool) {
        self.phase = Phase::Waiting;
        self.since = now;
        self.born = now;
        self.deadline = now + self.wait;
        self.armed = armed;
        self.reduce = reduce;
        self.at = at;
        self.to = None;
        self.ended = None;
    }

    /// Its own turn began (the prompt hook said the bar wrote the prompt): the events are its own now, and its wait
    /// starts again. True when that changed something.
    pub fn arm(&mut self, now: Instant) -> bool {
        if self.phase != Phase::Waiting || self.armed {
            return false;
        }
        self.armed = true;
        self.deadline = now + self.wait;
        true
    }

    /// Claude's first browser action: the dot bursts into the glow (`glow`: it shows), else it fades.
    pub fn work(&mut self, now: Instant, glow: bool) -> bool {
        if !self.takes_events() {
            return false;
        }
        let phase = if glow { Phase::Burst } else { Phase::Fade };
        self.end(now, phase, End::Work);
        true
    }

    /// A card came, its corner at `corner` (device px; none when its box is not known): the dot goes to it.
    pub fn card(&mut self, now: Instant, corner: Option<(f32, f32)>) -> bool {
        if !self.takes_events() {
            return false;
        }
        match corner {
            Some(c) => {
                self.to = Some(c);
                self.end(now, Phase::ToCard, End::Card);
            }
            None => self.end(now, Phase::Fade, End::Card),
        }
        true
    }

    /// The turn ended with no card, was stopped, or its session ended: the dot fades.
    pub fn turn_over(&mut self, now: Instant) -> bool {
        if !self.takes_events() {
            return false;
        }
        self.end(now, Phase::Fade, End::Turn);
        true
    }

    /// Its home moved (the window moved, or the page area changed): the dot goes with it, except on its way to a card
    /// (that glide starts from where it was).
    pub fn follow(&mut self, at: (f32, f32)) {
        if self.phase != Phase::ToCard {
            self.at = at;
        }
    }

    /// The bar opens again: the dot goes at once, whatever it was doing.
    pub fn reopen(&mut self) -> bool {
        if self.phase == Phase::Idle {
            return false;
        }
        self.phase = Phase::Idle;
        self.ended = Some(End::Reopen);
        true
    }

    fn takes_events(&self) -> bool {
        self.phase == Phase::Waiting && self.armed
    }

    /// It only waits, settled: it turns and breathes, nothing else moves (fewer frames do).
    pub fn calm(&self, now: Instant) -> bool {
        self.phase == Phase::Waiting && now.saturating_duration_since(self.born) >= SETTLE_FOR
    }

    /// An ending begins (with no motion the dot is gone at once).
    fn end(&mut self, now: Instant, phase: Phase, why: End) {
        let l = self.base(now);
        self.from_sc = l.sc;
        self.from_breath = l.breath;
        self.ended = Some(why);
        self.since = now;
        self.phase = if self.reduce { Phase::Idle } else { phase };
    }

    /// The waiting dot's look at `now`, at its place.
    fn base(&self, now: Instant) -> Look {
        let e = now.saturating_duration_since(self.born);
        if self.reduce {
            return Look {
                x: self.at.0,
                y: self.at.1,
                white: 0.0,
                rainbow: 1.0,
                sc: SMALL,
                breath: 1.0,
                angle: 0.0,
                halo: halo_at(0.0),
                halo_scale: SMALL,
                opacity: 1.0,
            };
        }
        let secs = e.as_secs_f32();
        let sc = lerp(1.0, SMALL, ease(share(e, SETTLE_FOR)));
        let k = breath_at(secs);
        let breath = lerp(0.86, 1.12, k);
        Look {
            x: self.at.0,
            y: self.at.1,
            white: 1.0 - share(e, WHITE_OUT),
            rainbow: share(e, RAINBOW_IN),
            sc,
            breath,
            angle: 360.0 * (secs / SPIN).rem_euclid(1.0),
            halo: halo_at(k),
            halo_scale: sc * breath,
            opacity: 1.0,
        }
    }

    /// Moves time on: the wait runs out, an ending ends. The look to draw now, or none when the dot is gone.
    pub fn step(&mut self, now: Instant) -> Option<Look> {
        if self.phase == Phase::Waiting && now >= self.deadline {
            self.end(now, Phase::Fade, End::Timeout);
        }
        let t = now.saturating_duration_since(self.since);
        let mut l = self.base(now);
        match self.phase {
            Phase::Idle => return None,
            Phase::Waiting => {}
            Phase::Burst => {
                if t >= BURST_FOR {
                    self.phase = Phase::Idle;
                    return None;
                }
                let p = ease(share(t, BURST_FOR));
                l.sc = lerp(self.from_sc, BURST_TO, p);
                l.opacity = 1.0 - p;
                // The halo stays the size it had and goes with the dot's light: the glow takes over.
                l.halo_scale = self.from_sc * self.from_breath;
                l.halo.alpha *= 1.0 - p;
            }
            Phase::ToCard => {
                if t >= CARD_FADE_AT + CARD_FADE {
                    self.phase = Phase::Idle;
                    return None;
                }
                let p = ease(share(t, CARD_MOVE));
                if let Some(to) = self.to {
                    l.x = lerp(self.at.0, to.0, p);
                    l.y = lerp(self.at.1, to.1, p);
                }
                l.sc = self.from_sc * lerp(1.0, AT_CARD, p);
                l.halo_scale = l.sc * l.breath;
                l.opacity = 1.0 - share(t.saturating_sub(CARD_FADE_AT), CARD_FADE);
            }
            Phase::Fade => {
                if t >= FADE_FOR {
                    self.phase = Phase::Idle;
                    return None;
                }
                l.opacity = 1.0 - share(t, FADE_FOR);
            }
        }
        Some(l)
    }
}

/// The dot's home (device px) over the page area `page` (its screen box, device px) at `scale`: where the pinch ends,
/// the page area's middle, the pill's foot above the page area's foot, one dot's half above that.
pub fn home(page: (i32, i32, i32, i32), scale: f32) -> (f32, f32) {
    let up = (crate::quick_window::FOOT + SIZE / 2.0) * scale;
    (
        page.0 as f32 + page.2 as f32 / 2.0,
        (page.1 + page.3) as f32 - up,
    )
}

/// A picture of the dot: its box on the screen (device px) and its pixels (premultiplied BGRA, top down).
#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub px: Vec<u8>,
}

/// `y.atan2(x)` to about 0.1 degree, several times cheaper (the burst paints some 300 000 pixels a frame).
pub fn fast_atan2(y: f32, x: f32) -> f32 {
    use std::f32::consts::{FRAC_PI_2, PI};
    let (ax, ay) = (x.abs(), y.abs());
    let a = ax.min(ay) / ax.max(ay).max(1e-20);
    let s = a * a;
    let mut r = ((-0.046_496_475 * s + 0.159_314_22) * s - 0.327_622_76) * s * a + a;
    if ay > ax {
        r = FRAC_PI_2 - r;
    }
    if x < 0.0 {
        r = PI - r;
    }
    if y < 0.0 {
        r = -r;
    }
    r
}

/// The colour of the turning colours at `deg` (0 at the top, clockwise), the turn `angle` taken off.
fn conic(deg: f32, angle: f32) -> [f32; 3] {
    let pos = (deg - angle).rem_euclid(360.0) / 60.0;
    let i = (pos.floor() as usize).min(5);
    let f = pos - i as f32;
    let (a, b) = (COLOURS[i], COLOURS[(i + 1) % 6]);
    let c = |k: usize| lerp(f32::from(a[k]), f32::from(b[k]), f) / 255.0;
    [c(0), c(1), c(2)]
}

/// The white dot's colour `r` (0 to 1) out from its middle.
fn radial(r: f32) -> [f32; 3] {
    let r = r.clamp(0.0, 1.0);
    let mut i = 0;
    while i + 2 < WHITE_STOPS.len() && r > WHITE_STOPS[i + 1].0 {
        i += 1;
    }
    let (p0, c0) = WHITE_STOPS[i];
    let (p1, c1) = WHITE_STOPS[i + 1];
    let f = ((r - p0) / (p1 - p0)).clamp(0.0, 1.0);
    let c = |k: usize| lerp(f32::from(c0[k]), f32::from(c1[k]), f) / 255.0;
    [c(0), c(1), c(2)]
}

/// Paints `l` at `scale` (device px per logical px) inside `clip` (device px: x, y, w, h; the page area): the white
/// dot, the halo over it, the rainbow dot on top, all at the look's opacity. None when nothing of it is in `clip`.
pub fn paint(l: &Look, scale: f32, clip: (i32, i32, i32, i32)) -> Option<Picture> {
    let scale = scale.max(0.1);
    let half = SIZE / 2.0;
    let wr = half * l.sc;
    let rr = half * l.sc * l.breath;
    let hs = l.halo_scale;
    let halo_on = l.halo.alpha > 0.0 && l.rainbow > 0.0;
    let halo_r = half * hs + l.halo.spread * hs;
    let sigma = (l.halo.blur * hs / 2.0).max(0.3);
    let mut reach = rr;
    if l.white > 0.0 {
        reach = reach.max(wr);
    }
    if halo_on {
        reach = reach.max(halo_r + 3.0 * sigma);
    }
    let reach = (reach + 1.0) * scale;
    let x0 = ((l.x - reach).floor() as i32).max(clip.0);
    let y0 = ((l.y - reach).floor() as i32).max(clip.1);
    let x1 = ((l.x + reach).ceil() as i32).min(clip.0 + clip.2);
    let y1 = ((l.y + reach).ceil() as i32).min(clip.1 + clip.3);
    if x1 <= x0 || y1 <= y0 || l.opacity <= 0.0 {
        return None;
    }
    let (w, h) = (x1 - x0, y1 - y0);
    let mut px = vec![0u8; (w * h * 4) as usize];
    // A big dot (the burst, up to some 650 device px across) is worked out once per 2 x 2 block: it grows fast and
    // fades, so its edge two px soft is not seen, and a frame stays well inside the 16 ms step.
    let block: i32 = if rr * scale > BIG { 2 } else { 1 };
    for yy in (0..h).step_by(block as usize) {
        for xx in (0..w).step_by(block as usize) {
            let mid = block as f32 / 2.0;
            let dx = (x0 + xx) as f32 + mid - l.x;
            let dy = (y0 + yy) as f32 + mid - l.y;
            let d_dev = (dx * dx + dy * dy).sqrt();
            let d = d_dev / scale;
            // Premultiplied colour, painted from the bottom up ("over").
            let mut out = [0.0_f32; 4];
            let mut over = |rgb: [f32; 3], a: f32| {
                if a <= 0.0 {
                    return;
                }
                for k in 0..3 {
                    out[k] = rgb[k] * a + out[k] * (1.0 - a);
                }
                out[3] = a + out[3] * (1.0 - a);
            };
            if l.white > 0.0 {
                let cov = (wr * scale - d_dev + 0.5).clamp(0.0, 1.0);
                if cov > 0.0 {
                    over(radial(d / wr.max(0.01)), cov * l.white);
                }
            }
            let rcov = (rr * scale - d_dev + 0.5).clamp(0.0, 1.0);
            if halo_on && rcov < 1.0 && d < halo_r + 4.0 * sigma {
                let a = 1.0 / (1.0 + ((d - halo_r) * 1.6 / sigma).exp());
                over(l.halo.rgb, a * l.halo.alpha * l.rainbow * (1.0 - rcov));
            }
            if rcov > 0.0 && l.rainbow > 0.0 {
                let deg = fast_atan2(dx, -dy).to_degrees();
                over(conic(deg, l.angle), rcov * l.rainbow);
            }
            let o = l.opacity.clamp(0.0, 1.0);
            let q = |v: f32| (v * o * 255.0).round().clamp(0.0, 255.0) as u8;
            let bgra = [q(out[2]), q(out[1]), q(out[0]), q(out[3])];
            for by in yy..(yy + block).min(h) {
                for bx in xx..(xx + block).min(w) {
                    let i = ((by * w + bx) * 4) as usize;
                    px[i..i + 4].copy_from_slice(&bgra);
                }
            }
        }
    }
    Some(Picture {
        x: x0,
        y: y0,
        w,
        h,
        px,
    })
}

/// The dot window's class (NUL-terminated UTF-16).
const DOT_CLASS: &[u16] = &[
    b'F' as u16,
    b'b' as u16,
    b'Q' as u16,
    b'u' as u16,
    b'i' as u16,
    b'c' as u16,
    b'k' as u16,
    b'D' as u16,
    b'o' as u16,
    b't' as u16,
    0,
];

/// How often the dot is drawn while it moves.
const STEP: Duration = Duration::from_millis(16);

/// A frame put on the screen: its look, the page area it was clipped to (device px) and the scale.
type Drawn = (Look, (i32, i32, i32, i32), f32);

/// The dot's part of the controller.
pub struct DotUi {
    pub dot: Dot,
    /// Its window (made at the first send) and whether it shows.
    hwnd: Option<isize>,
    shown: bool,
    timer: slint::Timer,
    /// A send's pinch hands over to the dot at [`HAND_OVER_AT`] (`Some` until then).
    pub pending: Option<Pending>,
    /// The last frame put on the screen (its look, the page area it was clipped to, the scale) and when.
    drawn: Option<Drawn>,
    drawn_at: Instant,
    /// Frames put on the screen, the last box, its cost (ms) and why the last one failed (e2e).
    frames: u64,
    last_box: Option<(i32, i32, i32, i32)>,
    frame_ms: f64,
    frame_ms_max: f64,
    error: Option<String>,
    /// How many dots came, and the phases each went through (e2e: the last few).
    pub dots: u64,
    seen: Vec<&'static str>,
}

impl DotUi {
    pub fn new() -> Self {
        Self {
            dot: Dot::new(Instant::now()),
            hwnd: None,
            shown: false,
            timer: slint::Timer::default(),
            pending: None,
            drawn: None,
            drawn_at: Instant::now(),
            frames: 0,
            last_box: None,
            frame_ms: 0.0,
            frame_ms_max: 0.0,
            error: None,
            dots: 0,
            seen: Vec::new(),
        }
    }

    /// The dot's window, once made (the card's raise leaves it out: the dot goes into the card from above).
    pub fn hwnd(&self) -> Option<isize> {
        self.hwnd
    }

    fn note(&mut self) {
        let w = self.dot.phase.word();
        if self.seen.last() != Some(&w) {
            self.seen.push(w);
            if self.seen.len() > 8 {
                self.seen.remove(0);
            }
        }
    }
}

/// The window in front of all is `hwnd`, or one it owns (the bar, a card, the detached terminal).
pub(crate) fn in_front(hwnd: isize) -> bool {
    // SAFETY: plain queries of the window in front and its owner.
    unsafe {
        let front = GetForegroundWindow();
        !front.is_null() && GetAncestor(front, GA_ROOTOWNER) as isize == hwnd
    }
}

impl Ctl {
    fn dot_reduce(&self) -> bool {
        self.win
            .app
            .upgrade()
            .is_none_or(|app| app.global::<crate::Motion>().get_reduce())
    }

    /// A send went (or is held): the dot follows the pinch. With the pinch on the screen it takes over at
    /// [`HAND_OVER_AT`]; without it (no motion, or the bar was not shown) it comes now. `armed`: no turn of Claude's
    /// runs, so the next events are this text's.
    pub(crate) fn quick_dot_sent(&mut self, armed: bool) {
        // Its window is made first: with no window or no place for it, no dot comes and the bar's pinch keeps its
        // own dot to the end (it is not told to hand over), so a send always shows one.
        if !self.quick_dot_ready() {
            return;
        }
        let pinching = matches!(
            self.win.qwin.motion,
            crate::quick_window::Motion::Pinch { .. }
        );
        if pinching {
            self.win.qdot.pending = Some(Pending::new(armed));
            self.quick_hand_off(true);
        } else {
            self.quick_dot_start(Pending::new(armed));
        }
    }

    /// The dot's window (made at the first send) and its place are there.
    fn quick_dot_ready(&mut self) -> bool {
        if self.win.qdot.hwnd.is_none() {
            self.win.qdot.hwnd =
                fb_win::layered::create_overlay(DOT_CLASS, self.win.hwnd, (0, 0, 1, 1))
                    .map(|h| h as isize);
            if self.win.qdot.hwnd.is_none() {
                log::warn!("the quick message's send dot: its window could not be made");
            }
        }
        self.win.qdot.hwnd.is_some() && self.quick_dot_home().is_some()
    }

    /// The pinch moved on to `pinch` (0 to 1): the dot takes over once it is at [`HAND_OVER_AT`] (or the pinch ended).
    pub(crate) fn quick_dot_pinch(&mut self, pinch: f32) {
        if pinch >= HAND_OVER_AT
            && let Some(p) = self.win.qdot.pending.take()
        {
            self.quick_dot_start(p);
        }
    }

    /// The dot comes where the pinch ends: the middle of the bar's window, one dot's height above its foot. An ending
    /// that came before it is played at once.
    fn quick_dot_start(&mut self, p: Pending) {
        self.win.qdot.pending = None;
        let Some(at) = self.quick_dot_home() else {
            return;
        };
        let reduce = self.dot_reduce();
        self.win.qdot.dot.start(Instant::now(), at, p.armed, reduce);
        self.win.qdot.dots += 1;
        self.win.qdot.frame_ms_max = 0.0;
        self.win.qdot.seen.clear();
        self.quick_dot_frame();
        self.quick_dot_raise();
        self.quick_dot_run();
        self.write_state();
        match p.early {
            Some(Early::Work(glow)) => self.quick_dot_work(glow),
            Some(Early::Card) => self.quick_dot_card(),
            Some(Early::Turn) => self.quick_dot_turn_over(),
            None => {}
        }
    }

    /// An ending came while the pinch still hands over: kept for the dot (true: it is not for a dot there now).
    fn quick_dot_early(&mut self, e: Early) -> bool {
        match self.win.qdot.pending.as_mut() {
            Some(p) => {
                p.keep(e);
                true
            }
            None => false,
        }
    }

    /// Where the dot sits (device px on the screen): where the pinch ends over the page area as it is now.
    fn quick_dot_home(&self) -> Option<(f32, f32)> {
        let app = self.win.app.upgrade()?;
        Some(home(self.page_on_screen(&app), app.window().scale_factor()))
    }

    /// The dot's step timer runs while it moves (not for a still dot: its wait is looked at on the main tick).
    fn quick_dot_run(&mut self) {
        let win = self.win_id;
        let moving = self.win.qdot.dot.phase != Phase::Idle && !self.win.qdot.dot.reduce;
        if moving && !self.win.qdot.timer.running() {
            self.win
                .qdot
                .timer
                .start(slint::TimerMode::Repeated, STEP, move || {
                    with_win(win, Ctl::quick_dot_step)
                });
        } else if !moving {
            self.win.qdot.timer.stop();
        }
    }

    fn quick_dot_step(&mut self) {
        let was = self.win.qdot.dot.phase;
        self.quick_dot_frame();
        self.quick_dot_run();
        if self.win.qdot.dot.phase != was {
            self.write_state();
        }
    }

    /// The main tick: a still dot's wait (no motion) runs out here.
    pub(crate) fn quick_dot_tick(&mut self) {
        if self.win.qdot.dot.phase == Phase::Waiting && self.win.qdot.dot.reduce {
            self.quick_dot_step();
        }
    }

    /// Draws the dot now (or hides its window once it is gone).
    fn quick_dot_frame(&mut self) {
        // SAFETY: a plain query on the main window.
        let iconic = unsafe { IsIconic(self.win.hwnd as HWND) } != 0;
        // The page area's box and the scale, once a frame. Minimised, there is none (Windows hides the owned dot):
        // the wait still runs, nothing is drawn.
        let geo = if iconic {
            None
        } else {
            self.win
                .app
                .upgrade()
                .map(|app| (self.page_on_screen(&app), app.window().scale_factor()))
        };
        // It stays over the page area as the window moves or the page area changes (the sidebar, the terminal).
        if let Some((page, scale)) = geo {
            self.win.qdot.dot.follow(home(page, scale));
        }
        let t0 = Instant::now();
        let look = self.win.qdot.dot.step(t0);
        self.win.qdot.note();
        let Some(h) = self.win.qdot.hwnd else {
            return;
        };
        let Some(l) = look else {
            self.quick_dot_hide();
            return;
        };
        let Some((page, scale)) = geo else {
            if !iconic {
                self.quick_dot_hide();
            }
            return;
        };
        // A frame like the last is not drawn again (a still dot); a dot that only waits is drawn some 30 times a second.
        let same = self.win.qdot.shown && self.win.qdot.drawn == Some((l, page, scale));
        let since = t0.saturating_duration_since(self.win.qdot.drawn_at);
        if !paint_due(self.win.qdot.dot.calm(t0), same, since) {
            return;
        }
        let Some(pic) = paint(&l, scale, page) else {
            self.quick_dot_hide();
            return;
        };
        let done =
            fb_win::layered::put_pixels(h, POINT { x: pic.x, y: pic.y }, pic.w, pic.h, &pic.px);
        self.win.qdot.frame_ms = t0.elapsed().as_secs_f64() * 1000.0;
        self.win.qdot.frame_ms_max = self.win.qdot.frame_ms_max.max(self.win.qdot.frame_ms);
        match done {
            Ok(()) => {
                self.win.qdot.drawn = Some((l, page, scale));
                self.win.qdot.drawn_at = t0;
                self.win.qdot.frames += 1;
                self.win.qdot.last_box = Some((pic.x, pic.y, pic.w, pic.h));
                self.win.qdot.error = None;
                if !self.win.qdot.shown {
                    self.win.qdot.shown = true;
                    // SAFETY: our own overlay, shown without activation.
                    unsafe { ShowWindow(h as HWND, SW_SHOWNOACTIVATE) };
                }
            }
            Err(why) => self.win.qdot.error = Some(why.to_string()),
        }
    }

    fn quick_dot_hide(&mut self) {
        if self.win.qdot.shown
            && let Some(h) = self.win.qdot.hwnd
        {
            // SAFETY: our own overlay.
            unsafe { ShowWindow(h as HWND, SW_HIDE) };
        }
        self.win.qdot.shown = false;
        self.win.qdot.drawn = None;
    }

    /// The dot stays above the corner card (it goes into it) and the main window's other windows. Only while one of
    /// our windows is in front: raised with another app in front, it could come over that app.
    fn quick_dot_raise(&self) {
        let Some(h) = self.win.qdot.hwnd else {
            return;
        };
        if !in_front(self.win.hwnd) {
            return;
        }
        // SAFETY: our own overlay, moved in the order only, without activation.
        unsafe {
            SetWindowPos(
                h as HWND,
                HWND_TOP,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
            );
        }
    }

    /// After an event: draw now, run or stop the timer, tell the e2e.
    fn quick_dot_changed(&mut self) {
        self.quick_dot_frame();
        self.quick_dot_run();
        self.write_state();
    }

    /// Claude's first browser action in the turn (a helper request that is not quiet): the dot bursts into the glow.
    pub(crate) fn quick_dot_work(&mut self, glow: bool) {
        if self.quick_dot_early(Early::Work(glow)) {
            return;
        }
        if self.win.qdot.dot.work(Instant::now(), glow) {
            // Above the glow's windows, which the same request may just have shown.
            if self.win.qdot.dot.phase == Phase::Burst {
                self.quick_dot_raise();
            }
            self.quick_dot_changed();
        }
    }

    /// A card came (its box is placed already): the dot goes to its corner.
    pub(crate) fn quick_dot_card(&mut self) {
        if self.quick_dot_early(Early::Card) || self.win.qdot.dot.phase != Phase::Waiting {
            return;
        }
        let corner = self.card_corner(CARD_IN);
        if self.win.qdot.dot.card(Instant::now(), corner) {
            self.quick_dot_raise();
            self.quick_dot_changed();
        }
    }

    /// The card was raised (over the glow's windows): a dot on its way into it stays above it.
    pub(crate) fn quick_dot_over_card(&self) {
        if self.win.qdot.dot.phase == Phase::ToCard {
            self.quick_dot_raise();
        }
    }

    /// The bar's own turn began (its prompt hook): the dot takes this turn's events from now on.
    pub(crate) fn quick_dot_arm(&mut self) {
        if let Some(p) = self.win.qdot.pending.as_mut() {
            p.armed = true;
        }
        if self.win.qdot.dot.arm(Instant::now()) {
            self.write_state();
        }
    }

    /// The turn ended with no card, was stopped, or its session ended: the dot fades.
    pub(crate) fn quick_dot_turn_over(&mut self) {
        if self.quick_dot_early(Early::Turn) {
            return;
        }
        if self.win.qdot.dot.turn_over(Instant::now()) {
            self.quick_dot_changed();
        }
    }

    /// The bar opens again: the dot goes at once (and a pinch's hand-over that was still due does not come).
    pub(crate) fn quick_dot_reopen(&mut self) {
        self.win.qdot.pending = None;
        if self.win.qdot.dot.reopen() {
            self.win.qdot.note();
            self.quick_dot_hide();
            self.quick_dot_run();
        }
    }

    /// Whether the dot's window is above the card's in the windows' order (none unless both show).
    fn quick_dot_above_card(&self) -> Option<bool> {
        let (Some(dot), Some(card)) = (self.win.qdot.hwnd, self.win.card.hwnd) else {
            return None;
        };
        if !self.win.qdot.shown || !self.win.card.shown {
            return None;
        }
        // SAFETY: plain queries on window handles; the walk ends at the top (a null window) or the cap.
        unsafe {
            let mut w = GetWindow(card as HWND, GW_HWNDPREV);
            for _ in 0..512 {
                if w.is_null() {
                    return Some(false);
                }
                if w as isize == dot {
                    return Some(true);
                }
                w = GetWindow(w, GW_HWNDPREV);
            }
        }
        Some(false)
    }

    /// The e2e state's part: the phase, why it went last, its window (click-through, never activated) and frames.
    pub(crate) fn quick_dot_json(&self) -> serde_json::Value {
        let d = &self.win.qdot.dot;
        let ex = self.win.qdot.hwnd.map(|h| {
            // SAFETY: a plain query on our own window.
            unsafe { GetWindowLongPtrW(h as HWND, GWL_EXSTYLE) as u32 }
        });
        let through = ex.is_some_and(|e| {
            let want = fb_win::layered::OVERLAY_EX_STYLE;
            e & want == want
        });
        serde_json::json!({
            "phase": d.phase.word(),
            "ended": d.ended.map(End::word),
            "armed": d.armed,
            "pending": self.win.qdot.pending.is_some(),
            "above_card": self.quick_dot_above_card(),
            "at": [d.at.0, d.at.1],
            "to": d.to.map(|t| [t.0, t.1]),
            "wait_ms": d.wait.as_millis() as u64,
            "shown": self.win.qdot.shown,
            "frames": self.win.qdot.frames,
            "box": self.win.qdot.last_box.map(|b| [b.0, b.1, b.2, b.3]),
            "frame_ms": self.win.qdot.frame_ms,
            "frame_ms_max": self.win.qdot.frame_ms_max,
            "error": self.win.qdot.error,
            "pointer_through": through,
            "dots": self.win.qdot.dots,
            "seen": self.win.qdot.seen,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    fn waiting(t0: Instant, armed: bool) -> Dot {
        let mut d = Dot::new(t0);
        d.start(t0, (500.0, 400.0), armed, false);
        d
    }

    #[test]
    fn an_ending_before_the_hand_over_is_kept_for_the_dot() {
        // Its own text: the first ending that comes while the pinch still hands over is kept, later ones are not.
        let mut p = Pending::new(true);
        assert!(p.keep(Early::Card));
        assert!(!p.keep(Early::Work(true)));
        assert_eq!(p.early, Some(Early::Card));
        // A queued text: the turn before it is not its own, until its prompt hook arms it.
        let mut q = Pending::new(false);
        assert!(!q.keep(Early::Turn));
        assert_eq!(q.early, None);
        q.armed = true;
        assert!(q.keep(Early::Work(false)));
        // Played as soon as the dot comes: it does not wait for its whole wait next to a card already shown.
        let t0 = Instant::now();
        let mut d = waiting(t0, p.armed);
        assert!(d.card(t0, Some((900.0, 700.0))));
        assert_eq!(d.phase, Phase::ToCard);
        let mut d = waiting(t0, true);
        assert!(d.turn_over(t0));
        assert!(d.step(t0 + FADE_FOR).is_none(), "gone long before WAIT_MAX");
    }

    #[test]
    fn a_waiting_dot_is_drawn_less_often_and_a_still_one_once() {
        let t0 = Instant::now();
        let d = waiting(t0, true);
        // Settling: every frame. Settled: about 30 a second.
        assert!(!d.calm(t0 + ms(100)));
        assert!(d.calm(t0 + SETTLE_FOR));
        assert!(paint_due(false, false, ms(16)));
        assert!(!paint_due(true, false, ms(16)));
        assert!(paint_due(true, false, WAIT_STEP));
        // The same look again (a still dot with no motion, nothing moved): not drawn.
        assert!(!paint_due(false, true, ms(500)));
        // Its endings are drawn at every step.
        let mut d = waiting(t0, true);
        d.work(t0 + ms(1000), true);
        assert!(!d.calm(t0 + ms(1010)));
    }

    #[test]
    fn the_curves_start_and_end_where_css_s_do() {
        assert!(ease(0.0).abs() < 1e-3 && (ease(1.0) - 1.0).abs() < 1e-3);
        // The mockup's ease-out is fast at first.
        assert!(ease(0.2) > 0.6, "{}", ease(0.2));
        assert!((ease_in_out(0.5) - 0.5).abs() < 1e-3);
        assert!(ease_in_out(0.1) < 0.1);
    }

    #[test]
    fn the_pinch_s_dot_turns_into_the_small_rainbow_dot() {
        let t0 = Instant::now();
        let mut d = waiting(t0, true);
        let first = d.step(t0).expect("shown");
        assert_eq!((first.white, first.rainbow, first.sc), (1.0, 0.0, 1.0));
        assert_eq!((first.x, first.y), (500.0, 400.0));
        let settled = d.step(t0 + ms(300)).expect("shown");
        assert!(settled.white <= 0.0 && settled.rainbow >= 1.0);
        assert!((settled.sc - SMALL).abs() < 1e-3, "{}", settled.sc);
        assert_eq!(d.phase, Phase::Waiting);
    }

    #[test]
    fn it_turns_and_breathes_while_it_waits() {
        let t0 = Instant::now();
        let mut d = waiting(t0, true);
        let half_turn = d.step(t0 + ms(1200)).expect("shown");
        assert!((half_turn.angle - 180.0).abs() < 0.5, "{}", half_turn.angle);
        let (mut lo, mut hi) = (f32::MAX, f32::MIN);
        for i in 0..150 {
            let l = d.step(t0 + ms(i * 10)).expect("shown");
            lo = lo.min(l.breath);
            hi = hi.max(l.breath);
        }
        assert!(
            (lo - 0.86).abs() < 0.01 && (hi - 1.12).abs() < 0.01,
            "{lo} {hi}"
        );
        // Its halo is wider and pinker out than in.
        let (a, b) = (halo_at(0.0), halo_at(1.0));
        assert!(b.blur > a.blur && b.spread > a.spread && b.rgb[0] > a.rgb[0]);
    }

    #[test]
    fn the_first_action_bursts_it_into_the_glow() {
        let t0 = Instant::now();
        let mut d = waiting(t0, true);
        let t1 = t0 + ms(2000);
        assert!(d.work(t1, true));
        assert_eq!((d.phase, d.ended), (Phase::Burst, Some(End::Work)));
        let mid = d.step(t1 + ms(280)).expect("still seen");
        assert!(
            mid.sc > 3.0 && mid.opacity < 0.3,
            "{} {}",
            mid.sc,
            mid.opacity
        );
        assert!(d.step(t1 + BURST_FOR).is_none());
        assert_eq!(d.phase, Phase::Idle);
        // A second action finds no dot.
        assert!(!d.work(t1 + ms(700), true));
    }

    #[test]
    fn with_the_glow_off_the_first_action_only_fades_it() {
        let t0 = Instant::now();
        let mut d = waiting(t0, true);
        assert!(d.work(t0 + ms(500), false));
        assert_eq!(d.phase, Phase::Fade);
        let l = d.step(t0 + ms(500) + ms(130)).expect("fading");
        assert!((l.opacity - 0.5).abs() < 0.01 && (l.sc - SMALL).abs() < 0.01);
    }

    #[test]
    fn a_card_takes_the_dot_to_its_corner() {
        let t0 = Instant::now();
        let mut d = waiting(t0, true);
        let t1 = t0 + ms(1000);
        assert!(d.card(t1, Some((900.0, 700.0))));
        assert_eq!((d.phase, d.ended), (Phase::ToCard, Some(End::Card)));
        let there = d.step(t1 + CARD_MOVE).expect("at the card");
        assert!((there.x - 900.0).abs() < 0.5 && (there.y - 700.0).abs() < 0.5);
        assert!((there.sc - SMALL * AT_CARD).abs() < 0.01);
        assert!(there.opacity < 1.0 && there.opacity > 0.0);
        let before = d.step(t1 + CARD_FADE_AT).expect("seen");
        assert!((before.opacity - 1.0).abs() < 1e-3);
        assert!(d.step(t1 + CARD_FADE_AT + CARD_FADE).is_none());
        // A card whose box is not known: the dot fades where it is.
        let mut d = waiting(t0, true);
        assert!(d.card(t1, None));
        assert_eq!(d.phase, Phase::Fade);
    }

    #[test]
    fn it_fades_when_nothing_comes_or_the_turn_ends() {
        let t0 = Instant::now();
        let mut d = waiting(t0, true);
        assert!(d.step(t0 + WAIT_MAX - ms(1)).is_some());
        assert_eq!(d.phase, Phase::Waiting);
        let l = d.step(t0 + WAIT_MAX).expect("fading");
        assert_eq!((d.phase, d.ended), (Phase::Fade, Some(End::Timeout)));
        assert!((l.opacity - 1.0).abs() < 1e-3);
        assert!(d.step(t0 + WAIT_MAX + FADE_FOR).is_none());
        let mut d = waiting(t0, true);
        assert!(d.turn_over(t0 + ms(800)));
        assert_eq!((d.phase, d.ended), (Phase::Fade, Some(End::Turn)));
    }

    #[test]
    fn its_home_is_where_the_pinch_ends_and_it_follows_the_page_area() {
        // The bar's window: centred on the page area, its foot on the page area's foot; the pinch's dot is 26 px
        // above the foot plus half a dot.
        let page = (100, 50, 1200, 900);
        let bar = crate::quick_window::place(page, 1368, 365);
        let at = home(page, 2.25);
        assert!((at.0 - (bar.0 as f32 + 1368.0 / 2.0)).abs() <= 1.0);
        assert!((at.1 - (950.0 - 52.0 * 2.25)).abs() < 1e-3);
        let t0 = Instant::now();
        let mut d = waiting(t0, true);
        d.follow((10.0, 20.0));
        assert_eq!(d.step(t0).map(|l| (l.x, l.y)), Some((10.0, 20.0)));
        // On its way to a card it keeps its own path.
        d.card(t0, Some((900.0, 700.0)));
        d.follow((0.0, 0.0));
        assert_eq!(d.at, (10.0, 20.0));
    }

    #[test]
    fn a_short_wait_runs_out_sooner() {
        let t0 = Instant::now();
        let mut d = Dot::new(t0);
        d.wait = ms(1500);
        d.start(t0, (0.0, 0.0), true, false);
        d.step(t0 + ms(1500));
        assert_eq!(d.ended, Some(End::Timeout));
    }

    #[test]
    fn a_queued_text_s_dot_waits_for_its_own_turn() {
        let t0 = Instant::now();
        let mut d = waiting(t0, false);
        // The turn it was queued behind acts, shows its card and ends: not this dot's.
        assert!(!d.work(t0 + ms(100), true));
        assert!(!d.card(t0 + ms(200), Some((1.0, 1.0))));
        assert!(!d.turn_over(t0 + ms(300)));
        assert_eq!(d.phase, Phase::Waiting);
        // Its own turn begins 50 s in: the wait starts again from there.
        let t1 = t0 + Duration::from_secs(50);
        assert!(d.arm(t1));
        assert!(!d.arm(t1), "once");
        d.step(t0 + WAIT_MAX + ms(1));
        assert_eq!(d.phase, Phase::Waiting, "the wait counts from the arming");
        assert!(d.work(t1 + ms(500), true));
        assert_eq!(d.phase, Phase::Burst);
    }

    #[test]
    fn the_bar_opening_again_takes_the_dot_at_once() {
        let t0 = Instant::now();
        let mut d = waiting(t0, false);
        assert!(d.reopen());
        assert_eq!((d.phase, d.ended), (Phase::Idle, Some(End::Reopen)));
        assert!(d.step(t0 + ms(10)).is_none());
        assert!(!d.reopen());
        // Also while it goes.
        let mut d = waiting(t0, true);
        d.work(t0, true);
        assert!(d.reopen());
        assert_eq!(d.phase, Phase::Idle);
    }

    #[test]
    fn without_animation_effects_it_is_still_and_goes_at_once() {
        let t0 = Instant::now();
        let mut d = Dot::new(t0);
        d.start(t0, (10.0, 10.0), true, true);
        let a = d.step(t0).expect("shown");
        let b = d.step(t0 + ms(700)).expect("shown");
        assert_eq!(a, b, "no turn, no breath, no settle");
        assert_eq!((a.white, a.rainbow, a.sc), (0.0, 1.0, SMALL));
        assert!(d.work(t0 + ms(800), true));
        assert_eq!((d.phase, d.ended), (Phase::Idle, Some(End::Work)));
        d.start(t0, (10.0, 10.0), true, true);
        d.card(t0, Some((1.0, 1.0)));
        assert_eq!(d.phase, Phase::Idle);
        d.start(t0, (10.0, 10.0), true, true);
        d.step(t0 + WAIT_MAX);
        assert_eq!((d.phase, d.ended), (Phase::Idle, Some(End::Timeout)));
    }

    fn pixel(p: &Picture, x: i32, y: i32) -> [u8; 4] {
        let i = (((y - p.y) * p.w + (x - p.x)) * 4) as usize;
        [p.px[i], p.px[i + 1], p.px[i + 2], p.px[i + 3]]
    }

    #[test]
    fn the_picture_is_a_rainbow_dot_with_a_soft_halo() {
        let t0 = Instant::now();
        let mut d = waiting(t0, true);
        let l = d.step(t0 + ms(375)).expect("shown");
        let p = paint(&l, 2.0, (0, 0, 2000, 2000)).expect("painted");
        assert_eq!(p.px.len(), (p.w * p.h * 4) as usize);
        // Its middle is opaque; just above the middle the colours start with the first one (the turn is 56 deg in).
        assert_eq!(pixel(&p, 500, 400)[3], 255);
        // Premultiplied: no channel above its alpha.
        assert!(
            p.px.as_chunks::<4>()
                .0
                .iter()
                .all(|c| c[0] <= c[3] && c[1] <= c[3] && c[2] <= c[3])
        );
        // The halo is seen just outside the dot and fades out further away; the box's corner is clear.
        let r = (SIZE / 2.0 * l.sc * l.breath * 2.0) as i32;
        let near = pixel(&p, 500 + r + 4, 400)[3];
        let far = pixel(&p, 500 + r + 40, 400)[3];
        assert!(near > far && near > 10, "{near} {far}");
        assert_eq!(pixel(&p, p.x, p.y)[3], 0);
        // Its colours turn: the top of the dot is another colour half a turn later.
        let later = d.step(t0 + ms(375 + 1200)).expect("shown");
        let q = paint(&later, 2.0, (0, 0, 2000, 2000)).expect("painted");
        assert_ne!(pixel(&p, 500, 392), pixel(&q, 500, 392));
    }

    #[test]
    fn the_picture_stays_in_the_page_area() {
        let t0 = Instant::now();
        let mut d = waiting(t0, true);
        d.work(t0 + ms(400), true);
        let l = d.step(t0 + ms(400) + ms(300)).expect("bursting");
        let p = paint(&l, 2.0, (0, 0, 2000, 430)).expect("painted");
        assert!(p.y + p.h <= 430 && p.y >= 0);
        assert!(paint(&l, 2.0, (3000, 3000, 10, 10)).is_none());
        // Gone fully: nothing to paint.
        let mut gone = l;
        gone.opacity = 0.0;
        assert!(paint(&gone, 2.0, (0, 0, 2000, 2000)).is_none());
    }

    #[test]
    fn the_cheap_angle_is_close_to_the_real_one() {
        for i in 0..720 {
            let a = (i as f32 * 0.5).to_radians();
            let (y, x) = (a.sin() * 3.0, a.cos() * 3.0);
            assert!((fast_atan2(y, x) - y.atan2(x)).abs() < 0.002, "{i}");
        }
        assert!((fast_atan2(0.0, 0.0)).abs() < 1e-6);
    }

    #[test]
    fn the_white_dot_is_the_pinch_s_lit_dot() {
        assert_eq!(radial(0.0), [1.0, 1.0, 1.0]);
        let edge = radial(1.0);
        assert!((edge[0] - 0x7a as f32 / 255.0).abs() < 1e-3);
        // The colours come round again after a full turn.
        assert_eq!(conic(0.0, 0.0), conic(360.0, 0.0));
        let c = conic(30.0, 0.0);
        assert!(c[0] > 0xbc as f32 / 255.0, "between the first two colours");
    }
}
