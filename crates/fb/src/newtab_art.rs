//! The drawn backgrounds of the new tab page (look pick 10.2 and the wallpaper picker 10.7A): aurora, stars, waves and
//! a dot grid. Every one is a function of the page area's size, a step number and a palette, so a frame is the same
//! each time it is made (no clock, no random numbers) and a test can look at it.
//!
//! The window only swaps a finished picture in: the drawing runs on a thread (`newtab_glue.rs`), at the exact
//! device size, because Slint's software renderer scales an image by the nearest pixel. A soft field (aurora) is
//! made small and scaled up here with a smooth blend ([`field`]); lines and dots are drawn at the full size.
//!
//! Motion is a step every [`STEP_MS`] (2 frames a second). That is a slow drift, not an animation: nothing in it
//! moves more than a few pixels in one step. A person who turned Windows' animation effects off, or chose Static,
//! gets the single frame [`STILL_STEP`].
//!
//! Left out from the mockups, because a step at 2 per second cannot follow a pointer: the pointer bending the bands,
//! the grid and the waves, the click that jumps the stars, the rings of the dot grid. The aurora's band colours are
//! fixed (they are the mockup's), the rest come from the palette.

use crate::png_image::Rgba;

/// The time between two steps of a drifting background (ms).
pub const STEP_MS: u64 = 500;
/// The frame a still background shows (the same each time).
pub const STILL_STEP: u32 = 16;
/// The largest size a frame is made for, on a side (the picture cut's limit).
pub const SIDE_MAX: u32 = crate::newtab_picture::CUT_MAX;

/// A drawn background.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Aurora,
    Stars,
    Waves,
    Dots,
}

#[cfg(test)]
impl Kind {
    pub const ALL: [Kind; 4] = [Kind::Aurora, Kind::Stars, Kind::Waves, Kind::Dots];
}

/// The colours a frame is drawn in: the window's own (`Theme` tokens read by the glue), so Light and Dark both work.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Palette {
    /// The page's colour (`Theme.ground`).
    pub ground: [u8; 3],
    /// The text colour (`Theme.text`): the lines, stars and dots.
    pub ink: [u8; 3],
    /// The accent (`Theme.accent`).
    pub accent: [u8; 3],
}

impl Palette {
    /// The ground is dark.
    pub fn dark(&self) -> bool {
        luma(self.ground) < 128.0
    }

    /// The deepest colour of a frame: a dark ground goes darker, a light one stays.
    fn deep(&self) -> [f32; 3] {
        let g = to_f(self.ground);
        if self.dark() { scale(g, 0.55) } else { g }
    }
}

fn luma(c: [u8; 3]) -> f32 {
    0.299 * f32::from(c[0]) + 0.587 * f32::from(c[1]) + 0.114 * f32::from(c[2])
}

fn to_f(c: [u8; 3]) -> [f32; 3] {
    [f32::from(c[0]), f32::from(c[1]), f32::from(c[2])]
}

fn scale(c: [f32; 3], k: f32) -> [f32; 3] {
    [c[0] * k, c[1] * k, c[2] * k]
}

fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

/// The mockup's hash (a sine, no state): the same number for the same two inputs.
fn hsh(x: f32, y: f32) -> f32 {
    let n = (x * 127.1 + y * 311.7).sin() * 43_758.547;
    n - n.floor()
}

/// Smooth value noise.
fn vn(x: f32, y: f32) -> f32 {
    let (xi, yi) = (x.floor(), y.floor());
    let (xf, yf) = (x - xi, y - yi);
    let u = xf * xf * (3.0 - 2.0 * xf);
    let v = yf * yf * (3.0 - 2.0 * yf);
    let (a, b, c, d) = (
        hsh(xi, yi),
        hsh(xi + 1.0, yi),
        hsh(xi, yi + 1.0),
        hsh(xi + 1.0, yi + 1.0),
    );
    a + (b - a) * u + (c - a) * v + (a - b - c + d) * u * v
}

fn fbm(x: f32, y: f32) -> f32 {
    vn(x, y) * 0.5
        + vn(x * 2.03 + 5.2, y * 2.03 + 1.3) * 0.25
        + vn(x * 4.1 + 9.7, y * 4.1 + 3.1) * 0.125
}

/// The aurora's band colours (the mockup's).
const AUR: [[f32; 3]; 5] = [
    [43.0, 255.0, 176.0],
    [61.0, 224.0, 255.0],
    [123.0, 139.0, 255.0],
    [192.0, 132.0, 252.0],
    [43.0, 211.0, 160.0],
];

/// One frame of `kind` for a page area of `w` by `h` pixels. None for a size of 0 or over [`SIDE_MAX`].
pub fn render(kind: Kind, w: u32, h: u32, step: u32, pal: &Palette) -> Option<Rgba> {
    if w == 0 || h == 0 || w > SIDE_MAX || h > SIDE_MAX {
        return None;
    }
    Some(match kind {
        Kind::Aurora => aurora(w, h, step, pal),
        Kind::Stars => stars(w, h, step, pal),
        Kind::Waves => waves(w, h, step, pal),
        Kind::Dots => dots(w, h, step, pal),
    })
}

/// A soft field: `f(u, v)` for u and v in 0..1 on a grid `k` times coarser than the picture, scaled up with a smooth
/// blend to `w` by `h`.
fn field(w: u32, h: u32, k: u32, f: impl Fn(f32, f32) -> [f32; 3]) -> Rgba {
    let lw = w.div_ceil(k).max(2) as usize;
    let lh = h.div_ceil(k).max(2) as usize;
    let mut small = Vec::with_capacity(lw * lh);
    for y in 0..lh {
        for x in 0..lw {
            small.push(f(x as f32 / lw as f32, y as f32 / lh as f32));
        }
    }
    // Where each picture column and row falls in the small grid, and how much of the next cell it takes.
    let axis = |n: u32, ln: usize| -> Vec<(usize, usize, f32)> {
        (0..n)
            .map(|i| {
                let s = ((i as f32 + 0.5) * ln as f32 / n as f32 - 0.5).clamp(0.0, (ln - 1) as f32);
                let a = s.floor() as usize;
                (a, (a + 1).min(ln - 1), s - a as f32)
            })
            .collect()
    };
    let xs = axis(w, lw);
    let ys = axis(h, lh);
    let mut pixels = Vec::with_capacity(w as usize * h as usize * 4);
    for &(y0, y1, fy) in &ys {
        for &(x0, x1, fx) in &xs {
            let top = mix(small[y0 * lw + x0], small[y0 * lw + x1], fx);
            let bot = mix(small[y1 * lw + x0], small[y1 * lw + x1], fx);
            let c = mix(top, bot, fy);
            pixels.extend_from_slice(&[byte(c[0]), byte(c[1]), byte(c[2]), 255]);
        }
    }
    Rgba {
        width: w,
        height: h,
        pixels,
    }
}

fn byte(v: f32) -> u8 {
    v.clamp(0.0, 255.0) as u8
}

/// A flat picture.
fn flat(w: u32, h: u32, c: [f32; 3]) -> Rgba {
    let px = [byte(c[0]), byte(c[1]), byte(c[2]), 255];
    Rgba {
        width: w,
        height: h,
        pixels: px
            .iter()
            .copied()
            .cycle()
            .take(w as usize * h as usize * 4)
            .collect(),
    }
}

/// Lays colour `c` over the pixel at (`x`, `y`) with opacity `a` (0..1). Outside the picture nothing happens.
fn put(img: &mut Rgba, x: i32, y: i32, c: [f32; 3], a: f32) {
    if x < 0 || y < 0 || x >= img.width as i32 || y >= img.height as i32 || a <= 0.0 {
        return;
    }
    let i = (y as usize * img.width as usize + x as usize) * 4;
    let a = a.min(1.0);
    for (k, v) in c.iter().enumerate() {
        let old = f32::from(img.pixels[i + k]);
        img.pixels[i + k] = byte(old + (v - old) * a);
    }
}

/// A square mark `t` pixels wide at (`x`, `y`).
fn mark(img: &mut Rgba, x: i32, y: i32, t: i32, c: [f32; 3], a: f32) {
    let lo = -(t / 2);
    for dy in lo..lo + t {
        for dx in lo..lo + t {
            put(img, x + dx, y + dy, c, a);
        }
    }
}

/// A line from (`x0`, `y0`) to (`x1`, `y1`), `t` pixels thick, one step of at most a pixel at a time.
fn line(img: &mut Rgba, p0: (f32, f32), p1: (f32, f32), t: i32, c: [f32; 3], a: f32) {
    let (dx, dy) = (p1.0 - p0.0, p1.1 - p0.1);
    let n = dx.abs().max(dy.abs()).ceil().clamp(1.0, 20_000.0) as i32;
    for i in 0..=n {
        let f = i as f32 / n as f32;
        mark(
            img,
            (p0.0 + dx * f).round() as i32,
            (p0.1 + dy * f).round() as i32,
            t,
            c,
            a,
        );
    }
}

/// Line thickness for a page this tall (a 4K page gets 3 px lines, a small one 1 px).
fn thick(h: u32) -> i32 {
    (h as f32 / 450.0).round().clamp(1.0, 3.0) as i32
}

/// Soft bands of colour that drift.
fn aurora(w: u32, h: u32, step: u32, pal: &Palette) -> Rgba {
    let t = step as f32 * 1500.0;
    let tt = t * 0.00004;
    let base = pal.deep();
    let a = if pal.dark() { 0.85 } else { 0.5 };
    field(w, h, 4, |u, v| {
        let n = fbm(u * 2.2 + tt * 3.0, v * 1.6 - tt);
        let cy = 0.3 + 0.13 * (u * 3.1 + tt * 4.0 + n * 2.0).sin();
        let s = (v - cy) / (0.09 + 0.09 * n);
        let mut i = (-(s * s)).exp() * (0.6 + 0.4 * (u * 14.0 + tt * 9.0 + n * 6.0).sin());
        i = if i < 0.0 { 0.0 } else { i * (1.0 - v * 0.5) };
        let ci = ((u * 1.3 + n * 0.7 + tt * 0.5).rem_euclid(1.0)) * 4.0;
        let i0 = ci as usize;
        let band = mix(AUR[i0 % 5], AUR[(i0 + 1) % 5], ci - i0 as f32);
        mix(base, band, i * a)
    })
}

/// The colour `c` with its hue turned by `deg` degrees (a rotation in RGB, the usual matrix).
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

/// The first-run setup's ground (look M3): a mesh of four big soft colour pools (the accent and two turns of it, and a
/// pool of the ink) that slide slowly over the page's colour, with a fine grain on top. One step is one 2 fps frame,
/// and nothing moves more than a few pixels between two of them. Made at the exact window size.
pub fn setup_mesh(w: u32, h: u32, step: u32, pal: &Palette) -> Option<Rgba> {
    if w == 0 || h == 0 || w > SIDE_MAX || h > SIDE_MAX {
        return None;
    }
    let t = step as f32 * STEP_MS as f32 / 1000.0;
    let base = pal.deep();
    let acc = to_f(pal.accent);
    let pools: [([f32; 3], f32, f32, f32, f32, f32); 4] = [
        // colour, centre x, centre y, radius, phase, speed
        (acc, 0.22, 0.18, 0.55, 0.0, 0.11),
        (hue_turn(acc, 48.0), 0.82, 0.30, 0.50, 1.7, 0.09),
        (hue_turn(acc, -52.0), 0.62, 0.92, 0.60, 3.1, 0.07),
        (to_f(pal.ink), 0.08, 0.86, 0.40, 4.4, 0.13),
    ];
    let strength = if pal.dark() { 0.46 } else { 0.30 };
    let aspect = w as f32 / h as f32;
    let mut img = field(w, h, 8, |u, v| {
        let mut c = base;
        for (n, (col, cx, cy, r, ph, sp)) in pools.into_iter().enumerate() {
            let x = cx + 0.10 * (t * sp * 2.0 + ph).sin();
            let y = cy + 0.09 * (t * sp * 1.7 + ph * 1.3).cos();
            let d = (((u - x) * aspect).powi(2) + (v - y).powi(2)).sqrt() / r;
            let k = (-(d * d) * 2.2).exp();
            let a = if n == 3 { strength * 0.28 } else { strength };
            c = mix(c, col, k * a);
        }
        c
    });
    // The grain: still, a hash of the pixel, a couple of levels either way.
    let amp = if pal.dark() { 5.0 } else { 4.0 };
    for (i, px) in img.pixels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let (x, y) = ((i as u32 % w) as f32, (i as u32 / w) as f32);
        let n = (hsh(x, y) - 0.5) * amp;
        for c in &mut px[..3] {
            *c = byte(f32::from(*c) + n);
        }
    }
    Some(img)
}

/// Stars that stream out from the middle, the nearer ones brighter and longer.
fn stars(w: u32, h: u32, step: u32, pal: &Palette) -> Rgba {
    let mut img = flat(
        w,
        h,
        if pal.dark() {
            scale(pal.deep(), 0.6)
        } else {
            pal.deep()
        },
    );
    let n = ((u64::from(w) * u64::from(h) / 4500).clamp(120, 450)) as u32;
    let k = w as f32 * 0.3;
    let (cx, cy) = (w as f32 / 2.0, h as f32 / 2.0);
    let t = thick(h);
    let ink = to_f(pal.ink);
    // One step moves a star 1/50 of its way in; a streak is the path of one step.
    let speed = 0.02;
    for i in 0..n {
        let fi = i as f32;
        let (sx, sy, sz) = (
            hsh(fi, 1.0) * 2.0 - 1.0,
            hsh(fi, 2.0) * 2.0 - 1.0,
            hsh(fi, 3.0) * 0.9 + 0.1,
        );
        let z = (sz - step as f32 * speed).rem_euclid(1.0).max(0.03);
        let z0 = (z + speed).min(1.0);
        let a = (1.2 - z).clamp(0.0, 1.0);
        line(
            &mut img,
            (cx + sx / z0 * k, cy + sy / z0 * k),
            (cx + sx / z * k + 0.6, cy + sy / z * k),
            if z < 0.4 { t } else { 1 },
            ink,
            a * if pal.dark() { 0.9 } else { 0.6 },
        );
    }
    img
}

/// Eight thin lines that roll, from the accent to the text colour.
fn waves(w: u32, h: u32, step: u32, pal: &Palette) -> Rgba {
    let mut img = flat(w, h, pal.deep());
    let tt = step as f32 * STEP_MS as f32 / 1000.0;
    let sc = (h as f32 / 700.0).max(0.5);
    let (acc, ink) = (to_f(pal.accent), to_f(pal.ink));
    let t = thick(h);
    for i in 0..8 {
        let fi = i as f32;
        let f = fi / 7.0;
        let y0 = h as f32 * (0.3 + fi * 0.075);
        let col = mix(acc, ink, f);
        let amp = (8.0 + fi * 1.5) * sc;
        let mut prev: Option<(f32, f32)> = None;
        let mut x = 0.0f32;
        while x <= w as f32 + 6.0 {
            let xs = x / sc;
            let y = y0
                + amp
                    * (xs * 0.012 + tt * (0.7 + fi * 0.08) + fi * 0.6).sin()
                    * (xs * 0.004 - tt * 0.3 + 1.0).sin();
            if let Some(p) = prev {
                line(
                    &mut img,
                    p,
                    (x, y),
                    if i < 4 { t } else { 1 },
                    col,
                    0.75 - f * 0.4,
                );
            }
            prev = Some((x, y));
            x += 4.0;
        }
    }
    img
}

/// A grid of dots under a soft light that drifts from side to side.
fn dots(w: u32, h: u32, step: u32, pal: &Palette) -> Rgba {
    let mut img = flat(w, h, pal.deep());
    let sc = (h as f32 / 700.0).clamp(1.0, 2.5);
    let t = step as f32 * 250.0;
    let (px, py) = (
        w as f32 * 0.5 + (t * 0.0005).sin() * w as f32 * 0.25,
        h as f32 * 0.45,
    );
    let (acc, ink) = (to_f(pal.accent), to_f(pal.ink));
    // The light: the accent, strongest at its middle, nothing 220 sc pixels out.
    let r = 220.0 * sc;
    let ga = if pal.dark() { 0.16 } else { 0.14 };
    let (x0, x1) = (
        ((px - r).floor() as i32).max(0),
        ((px + r).ceil() as i32).min(w as i32),
    );
    let (y0, y1) = (
        ((py - r).floor() as i32).max(0),
        ((py + r).ceil() as i32).min(h as i32),
    );
    for y in y0..y1 {
        for x in x0..x1 {
            let (dx, dy) = (x as f32 - px, y as f32 - py);
            let d = (dx * dx + dy * dy).sqrt() / r;
            if d < 1.0 {
                put(&mut img, x, y, acc, ga * (1.0 - d) * (1.0 - d) * 1.6);
            }
        }
    }
    let g = 20.0 * sc;
    let dot = (sc.round() as i32).max(1) * 2;
    let sigma2 = 2.0 * (90.0 * sc) * (90.0 * sc);
    let mut y = g / 2.0;
    while y < h as f32 {
        let mut x = g / 2.0;
        while x < w as f32 {
            let (dx, dy) = (x - px, y - py);
            let a = 0.05 + 0.5 * (-(dx * dx + dy * dy) / sigma2).exp();
            mark(&mut img, x.round() as i32, y.round() as i32, dot, ink, a);
            x += g;
        }
        y += g;
    }
    img
}

#[cfg(test)]
mod tests {
    use super::*;

    const DARK: Palette = Palette {
        ground: [23, 23, 23],
        ink: [222, 218, 207],
        accent: [254, 143, 52],
    };
    const LIGHT: Palette = Palette {
        ground: [250, 249, 246],
        ink: [40, 38, 34],
        accent: [214, 100, 20],
    };

    fn differs(a: &Rgba, b: &Rgba) -> usize {
        a.pixels
            .chunks(4)
            .zip(b.pixels.chunks(4))
            .filter(|(x, y)| x != y)
            .count()
    }

    #[test]
    fn a_frame_has_the_size_asked_and_is_opaque() {
        for kind in Kind::ALL {
            let f = render(kind, 321, 187, 3, &DARK).unwrap();
            assert_eq!((f.width, f.height), (321, 187), "{kind:?}");
            assert_eq!(f.pixels.len(), 321 * 187 * 4);
            assert!(f.pixels.chunks(4).all(|p| p[3] == 255), "{kind:?}");
        }
    }

    #[test]
    fn a_bad_size_gives_nothing_and_a_tiny_one_does_not_panic() {
        for kind in Kind::ALL {
            assert!(render(kind, 0, 10, 0, &DARK).is_none());
            assert!(render(kind, 10, 0, 0, &DARK).is_none());
            assert!(render(kind, SIDE_MAX + 1, 10, 0, &DARK).is_none());
            for (w, h) in [(1, 1), (2, 3), (5, 1), (1, 40)] {
                let f = render(kind, w, h, 7, &LIGHT).unwrap();
                assert_eq!(f.pixels.len(), (w * h * 4) as usize);
            }
        }
    }

    #[test]
    fn the_setup_mesh_is_a_still_grained_field_that_drifts_and_follows_the_accent() {
        let a = setup_mesh(320, 200, 4, &DARK).unwrap();
        assert_eq!((a.width, a.height), (320, 200));
        assert_eq!(
            a,
            setup_mesh(320, 200, 4, &DARK).unwrap(),
            "the same each time"
        );
        let b = setup_mesh(320, 200, 5, &DARK).unwrap();
        let moved = differs(&a, &b);
        assert!(moved > 1000, "the next step moves the pools ({moved})");
        let blue = Palette {
            accent: [40, 90, 255],
            ..DARK
        };
        let c = setup_mesh(320, 200, 4, &blue).unwrap();
        assert!(
            differs(&a, &c) > 20_000,
            "another accent is another picture"
        );
        assert!(setup_mesh(0, 5, 0, &DARK).is_none());
        assert!(setup_mesh(SIDE_MAX + 1, 5, 0, &DARK).is_none());
        let l = setup_mesh(64, 40, 0, &LIGHT).unwrap();
        assert!(
            l.pixels
                .iter()
                .step_by(4)
                .map(|&v| u32::from(v))
                .sum::<u32>()
                / (64 * 40)
                > 130,
            "a light page stays light"
        );
    }

    #[test]
    fn a_frame_is_the_same_each_time_and_the_next_step_is_a_little_different() {
        for kind in Kind::ALL {
            let a = render(kind, 400, 240, 5, &DARK).unwrap();
            let b = render(kind, 400, 240, 5, &DARK).unwrap();
            assert_eq!(a.pixels, b.pixels, "{kind:?} is not deterministic");
            let c = render(kind, 400, 240, 6, &DARK).unwrap();
            assert!(differs(&a, &c) > 0, "{kind:?} did not move");
            // A drift, not a flash: on average a pixel moves by a few levels of 255 at most.
            let sum: u64 = a
                .pixels
                .iter()
                .zip(&c.pixels)
                .map(|(x, y)| u64::from(x.abs_diff(*y)))
                .sum();
            let mean = sum as f64 / a.pixels.len() as f64;
            assert!(mean < 6.0, "{kind:?} changed by {mean} a pixel in one step");
        }
    }

    #[test]
    fn a_frame_is_not_flat_and_follows_the_palette() {
        for kind in Kind::ALL {
            let d = render(kind, 300, 180, STILL_STEP, &DARK).unwrap();
            let l = render(kind, 300, 180, STILL_STEP, &LIGHT).unwrap();
            let first = &d.pixels[..4];
            assert!(d.pixels.chunks(4).any(|p| p != first), "{kind:?} is flat");
            let mean = |i: &Rgba| {
                i.pixels
                    .chunks(4)
                    .map(|p| u64::from(p[0]) + u64::from(p[1]) + u64::from(p[2]))
                    .sum::<u64>()
                    / (i.pixels.len() as u64 / 4)
            };
            assert!(
                mean(&l) > mean(&d),
                "{kind:?}: light is not lighter than dark"
            );
        }
    }

    #[test]
    fn the_aurora_has_colour_in_a_dark_page() {
        let f = render(Kind::Aurora, 400, 240, STILL_STEP, &DARK).unwrap();
        // Some pixel is clearly green or blue over the grey page.
        assert!(
            f.pixels
                .chunks(4)
                .any(|p| i32::from(p[1]) - i32::from(p[0]) > 40)
        );
    }

    #[test]
    fn a_big_frame_is_made_for_each_kind() {
        for kind in Kind::ALL {
            let f = render(kind, 1920, 1080, STILL_STEP, &DARK).unwrap();
            assert_eq!(f.pixels.len(), 1920 * 1080 * 4);
        }
    }
}
