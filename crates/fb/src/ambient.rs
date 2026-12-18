//! Smooth ambient motion (look T2): the first-run setup's drifting ground at 30 frames a second.
//!
//! Max saw about 1 frame a second: the old ground was drawn per pixel with a sine hash on a thread and stepped at
//! 2 fps. Now one frame is cheap:
//! - the colour field is computed on a coarse grid ([`CELL`] pixels a cell). Each pool's falloff is a product of one
//!   factor per column and one per row, so a frame costs a few hundred `exp` calls, not a few hundred thousand;
//! - the grid is scaled up with a bilinear pass in 8-bit fixed point, one pass per output row, with the still grain
//!   (made once per size) added in the same loop, into one buffer that is reused;
//! - motion is a function of the time in milliseconds, so a late frame jumps nothing.
//!
//! The pace ([`Pacer`]) follows what a frame costs: 30 fps normally, 15 fps when frames are slow. The gate
//! ([`Gate`]) says when nothing runs at all: the setup is not showing, Windows' animation effects are off, battery
//! saver is on, or the window is hidden or minimised. Then no timer ticks and nothing repaints.

use crate::newtab_art::Palette;

/// Pixels per grid cell, each way. The field is a few big soft pools, so 8 loses nothing the eye can see.
const CELL: u32 = 8;
/// The motion's speed against the old 2 fps drift (it was a slow crawl; at 30 fps it can be a little livelier).
const SPEED: f32 = 1.5;
/// The still frame's time (ms): the ground a still screen shows.
pub const STILL_T_MS: u64 = 8_000;
/// Frame gap at the normal pace (ms): about 35 fps once the timer is late by a few ms (measured 28 fps at 33).
pub const FAST_MS: u64 = 25;
/// Frame gap at the slow pace (ms): 15 fps.
pub const SLOW_MS: u64 = 66;
/// A frame that took longer than this (ms, request to picture on screen) counts as slow.
const SLOW_COST_MS: f32 = 22.0;
/// A frame that took less than this counts as fast.
const FAST_COST_MS: f32 = 12.0;

/// Whether the ambient motion may run. All the reasons it stops.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Gate {
    /// The setup shows.
    pub on: bool,
    /// Windows' animation effects are off.
    pub reduce: bool,
    /// An e2e run (nothing animates there).
    pub e2e: bool,
    /// Windows' battery saver is on.
    pub saver: bool,
    /// The window is hidden or minimised.
    pub hidden: bool,
}

impl Gate {
    /// The timer may run.
    pub fn runs(&self) -> bool {
        self.on && !self.reduce && !self.e2e && !self.saver && !self.hidden
    }
}

/// Battery saver, read now.
pub fn battery_saver() -> bool {
    #[cfg(windows)]
    {
        fb_win::power::battery_saver()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// The adaptive pace: three slow frames in a row go to 15 fps; thirty fast ones go back to 30.
#[derive(Debug)]
pub struct Pacer {
    interval: u64,
    slow: u32,
    fast: u32,
}

impl Default for Pacer {
    fn default() -> Self {
        Self {
            interval: FAST_MS,
            slow: 0,
            fast: 0,
        }
    }
}

impl Pacer {
    /// The gap between frames now (ms).
    pub fn interval(&self) -> u64 {
        self.interval
    }

    /// A frame took `cost_ms`; returns the gap to use next.
    pub fn note(&mut self, cost_ms: f32) -> u64 {
        if cost_ms > SLOW_COST_MS {
            self.slow += 1;
            self.fast = 0;
            if self.slow >= 3 {
                self.interval = SLOW_MS;
            }
        } else if cost_ms < FAST_COST_MS {
            self.fast += 1;
            self.slow = 0;
            if self.fast >= 30 {
                self.interval = FAST_MS;
            }
        } else {
            self.slow = 0;
            self.fast = 0;
        }
        self.interval
    }
}

fn to_f(c: [u8; 3]) -> [f32; 3] {
    [f32::from(c[0]), f32::from(c[1]), f32::from(c[2])]
}

fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

/// A colour turned round the hue circle (the same matrix as the new tab's aurora).
fn hue_turn(c: [f32; 3], deg: f32) -> [f32; 3] {
    let (s, k) = deg.to_radians().sin_cos();
    let m = [
        [
            0.213 + k * 0.787 - s * 0.213,
            0.715 - k * 0.715 - s * 0.715,
            0.072 - k * 0.072 + s * 0.928,
        ],
        [
            0.213 - k * 0.213 + s * 0.143,
            0.715 + k * 0.285 + s * 0.140,
            0.072 - k * 0.072 - s * 0.283,
        ],
        [
            0.213 - k * 0.213 - s * 0.787,
            0.715 - k * 0.715 + s * 0.715,
            0.072 + k * 0.928 + s * 0.072,
        ],
    ];
    let mut out = [0.0; 3];
    for (o, row) in out.iter_mut().zip(m) {
        *o = (row[0] * c[0] + row[1] * c[1] + row[2] * c[2]).clamp(0.0, 255.0);
    }
    out
}

/// The page's deepest colour: a dark ground goes darker, a light one stays.
fn deep(pal: &Palette) -> [f32; 3] {
    let g = to_f(pal.ground);
    if pal.dark() { g.map(|v| v * 0.55) } else { g }
}

/// One pool: colour, centre, radius, phase, speed.
struct Pool {
    col: [f32; 3],
    cx: f32,
    cy: f32,
    r: f32,
    ph: f32,
    sp: f32,
}

fn pools(pal: &Palette) -> [Pool; 4] {
    let acc = to_f(pal.accent);
    let p = |col, cx, cy, r, ph, sp| Pool {
        col,
        cx,
        cy,
        r,
        ph,
        sp,
    };
    [
        p(acc, 0.22, 0.18, 0.55, 0.0, 0.11),
        p(hue_turn(acc, 48.0), 0.82, 0.30, 0.50, 1.7, 0.09),
        p(hue_turn(acc, -52.0), 0.62, 0.92, 0.60, 3.1, 0.07),
        p(to_f(pal.ink), 0.08, 0.86, 0.40, 4.4, 0.13),
    ]
}

/// A cheap hash of a pixel, for the still grain.
fn grain_at(x: u32, y: u32) -> i8 {
    let mut h = x.wrapping_mul(0x9E37_79B1) ^ y.wrapping_mul(0x85EB_CA6B);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 13;
    // -2..=2
    (h % 5) as i8 - 2
}

/// Where an output index falls on the coarse grid: the cell, the next cell, and the share of the next (0..256).
type Tap = (u32, u32, u32);

fn taps(n: u32, ln: u32) -> Vec<Tap> {
    (0..n)
        .map(|i| {
            // Fixed point, 8 fractional bits: s = (i + 0.5) * ln / n - 0.5, so cell `a` is centred on `(a + 0.5) * n / ln`.
            let s = (((2 * i + 1) * ln) as i64 * 128 / n as i64 - 128).max(0);
            let s = s.min(i64::from(ln - 1) * 256);
            let a = (s >> 8) as u32;
            (a, (a + 1).min(ln - 1), (s & 255) as u32)
        })
        .collect()
}

/// The drawing state: what depends on the size and palette only is made once, and every buffer is reused.
#[derive(Default)]
pub struct Mesh {
    size: (u32, u32),
    pal: Option<Palette>,
    grain: Vec<i8>,
    xs: Vec<Tap>,
    ys: Vec<Tap>,
    lw: usize,
    lh: usize,
    /// The coarse field, 3 values a cell, 8 bits and 8 fractions (0..=65280).
    small: Vec<u16>,
    /// One output row's vertical blend, same layout as a coarse row.
    line: Vec<u32>,
    gx: Vec<f32>,
    gy: Vec<f32>,
    pools: Vec<Pool>,
}

impl Mesh {
    /// Draws the ground at time `t_ms` into `out` (`w * h * 4` bytes, RGBA). False for a size of 0 or a wrong buffer.
    pub fn draw(&mut self, w: u32, h: u32, t_ms: u64, pal: &Palette, out: &mut [u8]) -> bool {
        if w == 0 || h == 0 || out.len() != w as usize * h as usize * 4 {
            return false;
        }
        if self.size != (w, h) {
            self.size = (w, h);
            self.lw = w.div_ceil(CELL).max(2) as usize;
            self.lh = h.div_ceil(CELL).max(2) as usize;
            self.xs = taps(w, self.lw as u32);
            self.ys = taps(h, self.lh as u32);
            self.grain = (0..h)
                .flat_map(|y| (0..w).map(move |x| grain_at(x, y)))
                .collect();
            self.small = vec![0; self.lw * self.lh * 3];
            self.line = vec![0; self.lw * 3];
            self.gx = vec![0.0; self.lw * 4];
            self.gy = vec![0.0; self.lh * 4];
        }
        if self.pal != Some(*pal) {
            self.pal = Some(*pal);
            self.pools = pools(pal).into();
        }
        self.field(t_ms, pal);
        self.scale_up(w, out);
        true
    }

    /// The coarse field at `t_ms`.
    fn field(&mut self, t_ms: u64, pal: &Palette) {
        let t = t_ms as f32 / 1000.0 * SPEED;
        let base = deep(pal);
        let strength = if pal.dark() { 0.46 } else { 0.30 };
        let aspect = self.size.0 as f32 / self.size.1 as f32;
        let (lw, lh) = (self.lw, self.lh);
        // exp(-2.2 d^2) with d^2 = (du * aspect / r)^2 + (dv / r)^2 is a product of a column factor and a row factor.
        for (n, p) in self.pools.iter().enumerate() {
            let x = p.cx + 0.10 * (t * p.sp * 2.0 + p.ph).sin();
            let y = p.cy + 0.09 * (t * p.sp * 1.7 + p.ph * 1.3).cos();
            for i in 0..lw {
                let u = (i as f32 + 0.5) / lw as f32;
                let d = (u - x) * aspect / p.r;
                self.gx[n * lw + i] = (-2.2 * d * d).exp();
            }
            for j in 0..lh {
                let v = (j as f32 + 0.5) / lh as f32;
                let d = (v - y) / p.r;
                self.gy[n * lh + j] = (-2.2 * d * d).exp();
            }
        }
        let alpha: [f32; 4] = [strength, strength, strength, strength * 0.28];
        for j in 0..lh {
            for i in 0..lw {
                let mut c = base;
                for (n, p) in self.pools.iter().enumerate() {
                    let k = self.gx[n * lw + i] * self.gy[n * lh + j] * alpha[n];
                    c = mix(c, p.col, k);
                }
                let o = (j * lw + i) * 3;
                for (s, v) in self.small[o..o + 3].iter_mut().zip(c) {
                    *s = (v.clamp(0.0, 255.0) * 256.0) as u16;
                }
            }
        }
    }

    /// The bilinear scale-up with the grain, 8-bit fixed point.
    fn scale_up(&mut self, w: u32, out: &mut [u8]) {
        let lw3 = self.lw * 3;
        for (y, row) in out.chunks_exact_mut(w as usize * 4).enumerate() {
            let (y0, y1, fy) = self.ys[y];
            let a = &self.small[y0 as usize * lw3..y0 as usize * lw3 + lw3];
            let b = &self.small[y1 as usize * lw3..y1 as usize * lw3 + lw3];
            for ((l, &p), &q) in self.line.iter_mut().zip(a).zip(b) {
                *l = u32::from(p) * (256 - fy) + u32::from(q) * fy;
            }
            let grain = &self.grain[y * w as usize..(y + 1) * w as usize];
            for ((px, &(x0, x1, fx)), &g) in row
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(&self.xs)
                .zip(grain)
            {
                let (i0, i1) = (x0 as usize * 3, x1 as usize * 3);
                let g = i32::from(g);
                for (c, out) in px.iter_mut().take(3).enumerate() {
                    // line holds value * 256 * 256 at most 0xFF00 * 256; the two lerps leave 16 extra bits.
                    let v = (u64::from(self.line[i0 + c]) * u64::from(256 - fx)
                        + u64::from(self.line[i1 + c]) * u64::from(fx))
                        >> 24;
                    *out = (v as i32 + g).clamp(0, 255) as u8;
                }
                px[3] = 255;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pal(dark: bool) -> Palette {
        if dark {
            Palette {
                ground: [30, 30, 33],
                ink: [235, 235, 238],
                accent: [217, 119, 87],
            }
        } else {
            Palette {
                ground: [247, 246, 243],
                ink: [30, 30, 33],
                accent: [48, 110, 220],
            }
        }
    }

    fn frame(m: &mut Mesh, w: u32, h: u32, t: u64, p: &Palette) -> Vec<u8> {
        let mut v = vec![0u8; w as usize * h as usize * 4];
        assert!(m.draw(w, h, t, p, &mut v));
        v
    }

    #[test]
    fn gate_stops_for_each_reason() {
        let on = Gate {
            on: true,
            ..Gate::default()
        };
        assert!(on.runs());
        assert!(!Gate { on: false, ..on }.runs());
        assert!(!Gate { reduce: true, ..on }.runs());
        assert!(!Gate { e2e: true, ..on }.runs());
        assert!(!Gate { saver: true, ..on }.runs());
        assert!(!Gate { hidden: true, ..on }.runs());
    }

    #[test]
    fn pacer_goes_slow_and_back() {
        let mut p = Pacer::default();
        assert_eq!(p.interval(), FAST_MS);
        p.note(40.0);
        p.note(40.0);
        assert_eq!(p.interval(), FAST_MS, "two slow frames are not enough");
        assert_eq!(p.note(40.0), SLOW_MS);
        for _ in 0..29 {
            p.note(3.0);
        }
        assert_eq!(p.interval(), SLOW_MS);
        assert_eq!(p.note(3.0), FAST_MS);
        // A middling frame resets the runs.
        p.note(40.0);
        p.note(15.0);
        p.note(40.0);
        p.note(40.0);
        assert_eq!(p.interval(), FAST_MS);
    }

    #[test]
    fn frame_is_opaque_and_follows_the_time() {
        let mut m = Mesh::default();
        let p = pal(true);
        let a = frame(&mut m, 320, 180, 0, &p);
        let b = frame(&mut m, 320, 180, 1000, &p);
        let again = frame(&mut m, 320, 180, 0, &p);
        assert_eq!(a, again, "the same time gives the same frame");
        assert_ne!(a, b, "a second later it moved");
        assert!(a.as_chunks::<4>().0.iter().all(|px| px[3] == 255));
        // Consecutive frames at 30 fps change a little, not a lot.
        let c = frame(&mut m, 320, 180, 33, &p);
        let diff: u64 = a
            .iter()
            .zip(&c)
            .map(|(x, y)| u64::from(x.abs_diff(*y)))
            .sum();
        let mean = diff as f64 / a.len() as f64;
        assert!(mean < 3.0, "one 33 ms step moved the mean by {mean}");
    }

    #[test]
    fn accent_changes_the_picture_and_a_light_page_stays_light() {
        let mut m = Mesh::default();
        let d = pal(true);
        let a = frame(&mut m, 160, 100, 0, &d);
        let blue = Palette {
            accent: [40, 90, 255],
            ..d
        };
        let b = frame(&mut m, 160, 100, 0, &blue);
        assert_ne!(a, b, "another accent is another picture");
        let l = frame(&mut m, 160, 100, 0, &pal(false));
        let mean = l.iter().step_by(4).map(|&v| u32::from(v)).sum::<u32>() / (160 * 100);
        assert!(mean > 130, "light page mean {mean}");
    }

    #[test]
    fn rejects_bad_buffers() {
        let mut m = Mesh::default();
        let mut v = vec![0u8; 10];
        assert!(!m.draw(320, 180, 0, &pal(true), &mut v));
        assert!(!m.draw(0, 180, 0, &pal(true), &mut []));
    }

    /// Debug-build cost of one 1600x900 frame (a release build is about 8 to 15 times faster). The budget at 30 fps is
    /// 33 ms, so the release estimate has to be well under it.
    #[test]
    fn frame_cost_at_1600_by_900() {
        let (w, h) = (1600u32, 900u32);
        let mut m = Mesh::default();
        let p = pal(true);
        let mut out = vec![0u8; w as usize * h as usize * 4];
        let first = std::time::Instant::now();
        m.draw(w, h, 0, &p, &mut out);
        let first_ms = first.elapsed().as_secs_f64() * 1000.0;
        let n = 10;
        let start = std::time::Instant::now();
        for i in 0..n {
            m.draw(w, h, i * 33, &p, &mut out);
        }
        let per = start.elapsed().as_secs_f64() * 1000.0 / n as f64;
        eprintln!(
            "ambient: 1600x900 first frame (size tables) {first_ms:.1} ms, then {per:.1} ms a frame (debug build)"
        );
        // Generous, so a loaded CI box passes: the real gate is the printed number.
        assert!(per < 400.0, "{per} ms a frame in debug");
    }
}
