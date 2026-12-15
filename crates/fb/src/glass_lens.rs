//! The Liquid glass lens (look spec P7 follow-up, step K1): a real refractive slab, worked out per pixel on the CPU.
//!
//! Honest limit: this bends a PICTURE we hold (the frozen still behind a bar or popup, or a backdrop the app draws
//! itself). It cannot bend the live page: that is an opaque WebView2 window. When the page changes behind a surface,
//! the glass shows the picture taken at open.
//!
//! The model (ported from the mockup's `feDisplacementMap` map and the usual "Snell on a convex bezel" lens):
//! - The slab is a rounded rectangle. The distance to its edge (a signed distance field) gives `depth`; the field's
//!   gradient is the outward normal.
//! - Inside the bezel band (`depth < bezel`) the glass surface rises along a convex height profile (a squircle
//!   `(1 - (1 - t)^4)^(1/4)` by default). Its slope gives the angle of incidence of a ray that comes straight down;
//!   Snell's law with an index near 1.5 gives the bent ray; the ray runs on through the glass to the backdrop and
//!   lands `path * tan(delta)` px away, toward the middle of the slab. The middle (depth beyond the bezel) is flat:
//!   no displacement at all, so straight lines stay straight there and bend only in the rim.
//! - Chromatic dispersion: red, green and blue are sampled with displacements that differ by `dispersion`. It is zero
//!   where the displacement is zero, so only the bezel shows colour fringes.
//! - The backdrop is blurred first (three box passes close to a Gaussian), then lifted in saturation and brightness,
//!   then tinted.
//! - Light from `light_angle`: a thin bright rim line and a soft falloff on the two edges that face the light and
//!   its opposite, an inner glow all round, and a soft inner shadow on the side away from the light.
//! - The lens map (displacement, edge coverage, highlight, glow and shade layers) depends only on size, radius and
//!   the shape parameters, so [`LensCache`] keeps a few and a render is one pass over the pixels. The pointer's
//!   highlight is a cached sprite that is moved, never recomputed.
//!
//! Output is premultiplied RGBA, the format of a layered window, with room (`pad`) around the slab for the soft
//! drop shadow.
//!
//! Wired into the surfaces by later steps; the dead-code allowance goes when a surface calls it.
#![allow(dead_code, clippy::needless_range_loop, clippy::too_many_arguments)]

use std::sync::Arc;

/// Largest slab side, in pixels.
pub const MAX_SIDE: u32 = 4096;
/// Largest slab area, in pixels (the map costs 20 bytes a pixel).
pub const MAX_PIXELS: u64 = 2_000_000;
/// Maps the cache keeps.
pub const CACHE_MAPS: usize = 4;
/// The largest blur sigma, in pixels.
pub const MAX_SIGMA: f32 = 40.0;

/// Which of the three mockup styles (look 18, styles 1 to 3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preset {
    /// Style 1, Clear refractive: Apple-like, strong bending at the rim.
    Clear,
    /// Style 2, Frosted: more blur, less bending.
    Frosted,
    /// Style 3, Edge: almost clear, the rim carries the look.
    Edge,
}

/// The backdrop's brightness, which picks the tint and the shadow strength.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Dark,
    Light,
}

/// The convex height profile of the bezel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Profile {
    /// `(1 - (1 - t)^4)^(1/4)`: flat on top, steep at the rim.
    Squircle,
    /// `sqrt(1 - (1 - t)^2)`: a round edge (a quarter circle).
    Circle,
}

/// A soft drop shadow, drawn as pixels outside the slab.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shadow {
    pub blur: f32,
    pub dy: f32,
    pub alpha: f32,
    pub rgb: [f32; 3],
}

/// Everything a lens needs. Colours are 0..1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LensParams {
    /// Corner radius in px (clamped to half the short side).
    pub radius: f32,
    /// Width of the bezel band in px.
    pub bezel: f32,
    pub profile: Profile,
    /// Refraction index (about 1.5 for glass).
    pub index: f32,
    /// Height of the bezel's rise in px (steepness of the slope).
    pub relief: f32,
    /// Glass under the flat top, in px: the ray's run to the backdrop.
    pub base: f32,
    /// Largest displacement, in px.
    pub max_shift: f32,
    /// Red and blue sample `1 -/+ dispersion` times the green displacement.
    pub dispersion: f32,
    /// Blur sigma of the backdrop in px.
    pub blur: f32,
    pub saturation: f32,
    pub brightness: f32,
    /// Added after the brightness, 0..1.
    pub lift: f32,
    /// After the tint, a pixel brighter than this (sRGB luma, 0..1) is darkened to it, so the ink over bright
    /// wallpaper stays readable. 1.0 turns it off.
    pub max_luma: f32,
    /// Tint colour and strength (alpha).
    pub tint: [f32; 4],
    /// Strength of the specular rim.
    pub rim: f32,
    /// Direction the light comes from, in degrees: 0 is the right, 90 is below; 225 is the top left.
    pub light_angle: f32,
    /// How bright the edge facing away from the light is, against the lit one.
    pub back_rim: f32,
    pub light: [f32; 3],
    pub glow: f32,
    pub shade: f32,
    /// Strength of the pointer's spot.
    pub spot: f32,
    pub shadow: Option<Shadow>,
}

impl LensParams {
    /// A preset for a surface of this corner radius.
    pub fn preset(p: Preset, tone: Tone, radius: f32) -> Self {
        let dark = tone == Tone::Dark;
        let base = LensParams {
            radius,
            bezel: 16.0,
            profile: Profile::Squircle,
            index: 1.5,
            relief: 20.0,
            base: 13.0,
            max_shift: 26.0,
            dispersion: 0.14,
            blur: 0.0,
            saturation: 1.35,
            brightness: 1.0,
            lift: 0.0,
            max_luma: 1.0,
            tint: if dark {
                [0.04, 0.05, 0.07, 0.08]
            } else {
                [1.0, 1.0, 1.0, 0.10]
            },
            rim: 1.0,
            light_angle: 225.0,
            back_rim: 0.55,
            light: [1.0, 1.0, 1.0],
            glow: 0.22,
            shade: if dark { 0.30 } else { 0.18 },
            spot: 0.35,
            shadow: Some(Shadow {
                blur: 14.0,
                dy: 6.0,
                alpha: if dark { 0.42 } else { 0.20 },
                rgb: [0.0, 0.0, 0.0],
            }),
        };
        match p {
            Preset::Clear => base,
            Preset::Frosted => LensParams {
                bezel: 12.0,
                relief: 11.0,
                base: 8.0,
                max_shift: 13.0,
                dispersion: 0.06,
                blur: 4.0,
                saturation: 1.5,
                brightness: if dark { 1.05 } else { 1.04 },
                tint: if dark {
                    [0.06, 0.07, 0.10, 0.34]
                } else {
                    [1.0, 1.0, 1.0, 0.38]
                },
                rim: 0.9,
                glow: 0.30,
                ..base
            },
            Preset::Edge => LensParams {
                bezel: 10.0,
                relief: 9.0,
                base: 6.0,
                max_shift: 11.0,
                dispersion: 0.12,
                blur: 0.0,
                saturation: 1.1,
                tint: if dark {
                    [0.0, 0.0, 0.0, 0.05]
                } else {
                    [1.0, 1.0, 1.0, 0.05]
                },
                rim: 1.25,
                back_rim: 0.8,
                glow: 0.12,
                shade: 0.12,
                ..base
            },
        }
    }

    /// The same glass while a person presses it: refraction one step deeper.
    pub fn pressed(&self) -> Self {
        LensParams {
            bezel: self.bezel * 1.15,
            relief: self.relief * 1.35,
            base: self.base * 1.2,
            max_shift: self.max_shift * 1.3,
            rim: self.rim * 1.1,
            ..*self
        }
    }

    /// The same glass for a screen scale `k` (device px per logical px): every length grows with it.
    pub fn at_scale(&self, k: f32) -> Self {
        let k = if k.is_finite() {
            k.clamp(0.25, 8.0)
        } else {
            1.0
        };
        LensParams {
            radius: self.radius * k,
            bezel: self.bezel * k,
            relief: self.relief * k,
            base: self.base * k,
            max_shift: self.max_shift * k,
            blur: self.blur * k,
            shadow: self.shadow.map(|s| Shadow {
                blur: s.blur * k,
                dy: s.dy * k,
                ..s
            }),
            ..*self
        }
    }

    /// The same params with every number made finite and sane (a bad value must never panic a render).
    pub fn cleaned(&self) -> Self {
        let f = |v: f32, lo: f32, hi: f32, d: f32| if v.is_finite() { v.clamp(lo, hi) } else { d };
        let mut p = *self;
        p.radius = f(p.radius, 0.0, 4096.0, 0.0);
        p.bezel = f(p.bezel, 1.0, 200.0, 14.0);
        p.index = f(p.index, 1.0, 3.0, 1.5);
        p.relief = f(p.relief, 0.0, 200.0, 12.0);
        p.base = f(p.base, 0.0, 200.0, 8.0);
        p.max_shift = f(p.max_shift, 0.0, 200.0, 20.0);
        p.dispersion = f(p.dispersion, 0.0, 1.0, 0.0);
        p.blur = f(p.blur, 0.0, MAX_SIGMA, 0.0);
        p.saturation = f(p.saturation, 0.0, 4.0, 1.0);
        p.brightness = f(p.brightness, 0.0, 4.0, 1.0);
        p.lift = f(p.lift, -1.0, 1.0, 0.0);
        p.max_luma = f(p.max_luma, 0.05, 1.0, 1.0);
        for v in p.tint.iter_mut() {
            *v = f(*v, 0.0, 1.0, 0.0);
        }
        p.rim = f(p.rim, 0.0, 4.0, 1.0);
        p.light_angle = f(p.light_angle, -720.0, 720.0, 225.0);
        p.back_rim = f(p.back_rim, 0.0, 2.0, 0.5);
        for v in p.light.iter_mut() {
            *v = f(*v, 0.0, 1.0, 1.0);
        }
        p.glow = f(p.glow, 0.0, 1.0, 0.0);
        p.shade = f(p.shade, 0.0, 1.0, 0.0);
        p.spot = f(p.spot, 0.0, 1.0, 0.0);
        p.shadow = p.shadow.map(|s| Shadow {
            blur: f(s.blur, 0.0, 100.0, 0.0),
            dy: f(s.dy, -100.0, 100.0, 0.0),
            alpha: f(s.alpha, 0.0, 1.0, 0.0),
            rgb: s.rgb.map(|v| f(v, 0.0, 1.0, 0.0)),
        });
        p
    }

    /// Extra room around the slab for the shadow.
    pub fn pad(&self) -> u32 {
        match self.shadow {
            Some(s) if s.alpha > 0.0 => (s.blur.max(0.0) * 1.5 + s.dy.abs()).ceil() as u32 + 1,
            _ => 0,
        }
    }

    /// Fields that shape the map, as bit patterns (the part of the params the map depends on).
    fn map_bits(&self) -> [u32; 10] {
        [
            self.bezel.to_bits(),
            self.profile as u32,
            self.index.to_bits(),
            self.relief.to_bits(),
            self.base.to_bits(),
            self.max_shift.to_bits(),
            self.rim.to_bits(),
            self.light_angle.to_bits(),
            self.back_rim.to_bits(),
            self.glow.to_bits() ^ self.shade.to_bits().rotate_left(7),
        ]
    }
}

#[derive(Clone, Copy, Default)]
struct Px {
    /// Where the green sample comes from, relative to the pixel (toward the middle).
    dx: f32,
    dy: f32,
    cov: u8,
    /// Rim highlight (thin line plus falloff, lit and back sides).
    spec: u8,
    glow: u8,
    shade: u8,
    /// A soft band hugging the edge, for the pointer's spot.
    edge: u8,
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct MapKey {
    w: u32,
    h: u32,
    radius: u32,
    bits: [u32; 10],
}

/// The cached part of a lens: one entry per pixel.
pub struct LensMap {
    pub w: u32,
    pub h: u32,
    px: Vec<Px>,
}

impl LensMap {
    /// Displacement of the pixel (x, y), for tests and tools.
    pub fn shift(&self, x: u32, y: u32) -> (f32, f32) {
        let p = &self.px[(y * self.w + x) as usize];
        (p.dx, p.dy)
    }
    /// Edge coverage 0..255.
    pub fn coverage(&self, x: u32, y: u32) -> u8 {
        self.px[(y * self.w + x) as usize].cov
    }
    /// How close the pixel is to the edge, 0..255 (the band the pointer's spot lights).
    pub fn edge(&self, x: u32, y: u32) -> u8 {
        self.px[(y * self.w + x) as usize].edge
    }
}

/// A few lens maps, newest first, and the pointer sprite.
#[derive(Default)]
pub struct LensCache {
    maps: Vec<(MapKey, Arc<LensMap>)>,
    sprite: Option<(u32, Arc<Vec<u8>>)>,
    pub hits: u32,
    pub misses: u32,
}

impl LensCache {
    pub fn new() -> Self {
        Self::default()
    }

    /// The map for this size and these params, built on a miss.
    pub fn map(&mut self, w: u32, h: u32, p: &LensParams) -> Option<Arc<LensMap>> {
        if !size_ok(w, h) {
            return None;
        }
        let p = &p.cleaned();
        let radius = clamp_radius(p.radius, w, h);
        let key = MapKey {
            w,
            h,
            radius: radius.to_bits(),
            bits: p.map_bits(),
        };
        if let Some(i) = self.maps.iter().position(|(k, _)| *k == key) {
            let e = self.maps.remove(i);
            self.maps.insert(0, e);
            self.hits += 1;
            return Some(self.maps[0].1.clone());
        }
        self.misses += 1;
        let m = Arc::new(build_map(w, h, radius, p));
        self.maps.insert(0, (key, m.clone()));
        self.maps.truncate(CACHE_MAPS);
        Some(m)
    }

    /// The pointer's spot: a soft disc of radius `r`, (2r+1) squared bytes.
    pub fn sprite(&mut self, r: u32) -> Arc<Vec<u8>> {
        if let Some((k, s)) = &self.sprite
            && *k == r
        {
            return s.clone();
        }
        let n = (2 * r + 1) as usize;
        let mut v = vec![0u8; n * n];
        for y in 0..n {
            for x in 0..n {
                let d = (((x as f32 - r as f32).powi(2) + (y as f32 - r as f32).powi(2)).sqrt())
                    / r as f32;
                let a = (1.0 - d).clamp(0.0, 1.0);
                v[y * n + x] = (a * a * (3.0 - 2.0 * a) * 255.0).round() as u8;
            }
        }
        let s = Arc::new(v);
        self.sprite = Some((r, s.clone()));
        s
    }
}

/// Whether a slab this size fits the 60 ms release budget (frosted, the dearest preset, costs about 5 ms per 64 000
/// pixels in release, estimated from the debug numbers in the PR). Bigger surfaces use the flat tint instead.
pub fn affordable(w: u32, h: u32) -> bool {
    size_ok(w, h) && (w as u64) * (h as u64) <= 1_200_000
}

pub fn size_ok(w: u32, h: u32) -> bool {
    w > 0 && h > 0 && w <= MAX_SIDE && h <= MAX_SIDE && (w as u64) * (h as u64) <= MAX_PIXELS
}

fn clamp_radius(r: f32, w: u32, h: u32) -> f32 {
    let r = if r.is_finite() { r } else { 0.0 };
    r.clamp(0.0, w.min(h) as f32 / 2.0)
}

/// Height profile and its slope at `t` (0 at the rim, 1 where the bezel ends).
fn profile(p: Profile, t: f32) -> (f32, f32) {
    let t = t.clamp(1e-3, 1.0);
    let u = 1.0 - t;
    match p {
        Profile::Squircle => {
            let u4 = u.powi(4);
            let k = (1.0 - u4).max(1e-6);
            (k.powf(0.25), u.powi(3) * k.powf(-0.75))
        }
        Profile::Circle => {
            let k = (1.0 - u * u).max(1e-6);
            (k.sqrt(), u / k.sqrt())
        }
    }
}

fn build_map(w: u32, h: u32, r: f32, p: &LensParams) -> LensMap {
    let (wf, hf) = (w as f32, h as f32);
    // A small slab gets a thinner bezel and the whole relief scaled with it (the same lens, smaller).
    let bezel = p
        .bezel
        .min(0.42 * w.min(h) as f32)
        .clamp(1.0, (w.min(h) as f32 / 2.0 - 1.0).max(1.0));
    let k = (bezel / p.bezel.max(1.0)).min(1.0);
    let (relief, base, max_shift) = (p.relief * k, p.base * k, p.max_shift * k);
    let (hx, hy) = (wf / 2.0 - r, hf / 2.0 - r);
    let la = p.light_angle.to_radians();
    // Screen y runs down, so 225 degrees is x negative, y negative: the top left.
    let (lx, ly) = (la.cos(), la.sin());
    let mut px = vec![Px::default(); (w * h) as usize];
    let glow_w = 0.6 * bezel + 2.0;
    let shade_w = 0.9 * bezel + 3.0;
    let soft_w = 0.35 * bezel + 1.0;
    for y in 0..h {
        for x in 0..w {
            let (cx, cy) = (x as f32 + 0.5 - wf / 2.0, y as f32 + 0.5 - hf / 2.0);
            let (qx, qy) = (cx.abs() - hx, cy.abs() - hy);
            let (ox, oy) = (qx.max(0.0), qy.max(0.0));
            let len = (ox * ox + oy * oy).sqrt();
            let sdf = len + qx.max(qy).min(0.0) - r;
            let cov = (0.5 - sdf).clamp(0.0, 1.0);
            if cov <= 0.0 {
                continue;
            }
            let (sx, sy) = (cx.signum(), cy.signum());
            let (nx, ny) = if len > 0.0 {
                (ox / len * sx, oy / len * sy)
            } else if qx > qy {
                (sx, 0.0)
            } else {
                (0.0, sy)
            };
            let depth = (-sdf).max(0.0);
            let o = &mut px[(y * w + x) as usize];
            o.cov = (cov * 255.0).round() as u8;
            // Thin line plus soft falloff at the edge, strongest on the faces turned to the light and away from it.
            let line = (1.0 - depth / 1.5).clamp(0.0, 1.0).powf(1.5);
            let soft = (-depth / soft_w).exp();
            let band = 0.6 * line + 0.5 * soft;
            let ndl = nx * lx + ny * ly;
            let face = ndl.abs().powf(1.6) * if ndl >= 0.0 { 1.0 } else { p.back_rim };
            o.spec = ((p.rim * face * band).clamp(0.0, 1.0) * 255.0).round() as u8;
            o.glow = ((p.glow * (1.0 - depth / glow_w).clamp(0.0, 1.0).powi(2)).clamp(0.0, 1.0)
                * 255.0)
                .round() as u8;
            let away = (-ndl).max(0.0);
            o.shade = ((p.shade * away * (1.0 - depth / shade_w).clamp(0.0, 1.0).powi(2))
                .clamp(0.0, 1.0)
                * 255.0)
                .round() as u8;
            o.edge = (((-depth / (bezel * 0.8)).exp()) * 255.0).round() as u8;
            if depth < bezel {
                let t = depth.max(0.0) / bezel;
                let (hh, slope) = profile(p.profile, t);
                let theta1 = (slope * relief / bezel).atan();
                let sin2 = (theta1.sin() / p.index.max(1.0)).clamp(-1.0, 1.0);
                let delta = theta1 - sin2.asin();
                let path = base + relief * hh;
                // A soft limit (tanh), not a hard one: a hard clamp makes a flat plateau at the rim where many pixels
                // sample one spot and the picture smears into a band.
                let raw = (path * delta.tan()).max(0.0);
                let mag = if max_shift > 0.0 {
                    max_shift * (raw / max_shift).tanh()
                } else {
                    0.0
                };
                // The sample comes from nearer the middle: against the outward normal.
                o.dx = -nx * mag;
                o.dy = -ny * mag;
            }
        }
    }
    smooth_shift(
        &mut px,
        w,
        h,
        (0.15 * bezel).round().clamp(2.0, 5.0) as usize,
    );
    LensMap { w, h, px }
}

/// Smooths the displacement field with a masked box blur (only pixels of the slab count). The distance field's
/// gradient turns by 90 degrees along the diagonal of a corner whose radius is smaller than the bezel; unsmoothed,
/// that crease draws a thin spike of smeared picture into the corner.
fn smooth_shift(px: &mut [Px], w: u32, h: u32, r: usize) {
    let (w, h) = (w as usize, h as usize);
    for horizontal in [true, false] {
        let src: Vec<(f32, f32, bool)> = px.iter().map(|p| (p.dx, p.dy, p.cov > 0)).collect();
        for y in 0..h {
            for x in 0..w {
                let i = y * w + x;
                if !src[i].2 {
                    continue;
                }
                let (mut sx, mut sy, mut n) = (0.0f32, 0.0f32, 0.0f32);
                for k in 0..=2 * r {
                    let (xx, yy) = if horizontal {
                        ((x + k).wrapping_sub(r), y)
                    } else {
                        (x, (y + k).wrapping_sub(r))
                    };
                    if xx < w && yy < h {
                        let s = src[yy * w + xx];
                        if s.2 {
                            sx += s.0;
                            sy += s.1;
                            n += 1.0;
                        }
                    }
                }
                px[i].dx = sx / n;
                px[i].dy = sy / n;
            }
        }
    }
}

/// A picture to take the backdrop from: straight RGBA, rows top down.
pub struct Backdrop<'a> {
    pub width: u32,
    pub height: u32,
    pub rgba: &'a [u8],
}

/// The slab's place on the backdrop.
#[derive(Clone, Copy, Debug)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
}

/// The finished surface: premultiplied RGBA, `width` x `height`, the slab at (`pad`, `pad`).
pub struct Rendered {
    pub width: u32,
    pub height: u32,
    pub pad: u32,
    pub pixels: Vec<u8>,
}

/// Render one slab. None when the backdrop does not match its size or the slab is empty or too big (the caller
/// falls back to the flat tint). The pointer is in slab pixels.
pub fn render(
    cache: &mut LensCache,
    backdrop: &Backdrop,
    rect: Rect,
    params: &LensParams,
    pointer: Option<(f32, f32)>,
) -> Option<Rendered> {
    let (w, h) = (rect.w, rect.h);
    if !size_ok(w, h) || backdrop.width == 0 || backdrop.height == 0 {
        return None;
    }
    if backdrop.rgba.len() != (backdrop.width as usize) * (backdrop.height as usize) * 4 {
        return None;
    }
    let params = &params.cleaned();
    let map = cache.map(w, h, params)?;
    let sigma = params.blur;
    // The blur reads past the slab's edge: the crop is taken larger (by three sigma) from the real picture, so the
    // rim blurs real content and not a copy of its own edge pixels. The middle is cut out after the blur.
    let margin = if sigma >= 0.4 {
        (3.0 * sigma).ceil() as u32 + 1
    } else {
        0
    };
    let src = if margin == 0 {
        crop(backdrop, rect)
    } else {
        let big = Rect {
            x: rect.x - margin as i32,
            y: rect.y - margin as i32,
            w: w + 2 * margin,
            h: h + 2 * margin,
        };
        let mut b = crop(backdrop, big);
        blur3(&mut b, big.w as usize, big.h as usize, sigma);
        cut(&b, big.w as usize, margin as usize, w as usize, h as usize)
    };
    let pad = params.pad();
    let (ow, oh) = (w + 2 * pad, h + 2 * pad);
    let mut out = vec![0u8; (ow as usize) * (oh as usize) * 4];
    if pad > 0 {
        draw_shadow(
            &mut out,
            ow,
            oh,
            pad,
            w,
            h,
            clamp_radius(params.radius, w, h),
            params,
        );
    }
    let sprite = pointer.map(|(px, py)| {
        let r = ((w.min(h) as f32) * 0.9).clamp(8.0, 90.0) as u32;
        (
            cache.sprite(r),
            r as i32,
            px.round() as i32,
            py.round() as i32,
        )
    });
    let ks = [1.0 - params.dispersion, 1.0, 1.0 + params.dispersion];
    let tint = params.tint;
    let (wi, hi) = (w as usize, h as usize);
    for y in 0..h as usize {
        for x in 0..wi {
            let p = &map.px[y * wi + x];
            if p.cov == 0 {
                continue;
            }
            let mut c = [0f32; 3];
            if p.dx == 0.0 && p.dy == 0.0 {
                let i = (y * wi + x) * 4;
                for k in 0..3 {
                    c[k] = src[i + k] as f32 / 255.0;
                }
            } else {
                for k in 0..3 {
                    let fx = x as f32 + 0.5 + p.dx * ks[k];
                    let fy = y as f32 + 0.5 + p.dy * ks[k];
                    c[k] = bilinear(&src, wi, hi, fx, fy, k) / 255.0;
                }
            }
            // Saturation, brightness, lift, tint.
            let lum = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
            for v in c.iter_mut() {
                let s = lum + (*v - lum) * params.saturation;
                *v = (s * params.brightness + params.lift).clamp(0.0, 1.0);
            }
            for k in 0..3 {
                c[k] = c[k] + (tint[k] - c[k]) * tint[3];
            }
            if params.max_luma < 1.0 {
                let l = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
                if l > params.max_luma {
                    let g = params.max_luma / l;
                    for v in c.iter_mut() {
                        *v *= g;
                    }
                }
            }
            // Inner shadow, then glow and the specular rim (screen with the light colour).
            let sh = p.shade as f32 / 255.0;
            let mut lightv = (p.spec as f32 + p.glow as f32) / 255.0;
            if let Some((sp, r, px0, py0)) = &sprite {
                let (sx, sy) = (x as i32 - px0 + r, y as i32 - py0 + r);
                let n = 2 * r + 1;
                if sx >= 0 && sy >= 0 && sx < n && sy < n {
                    let a = sp[(sy * n + sx) as usize] as f32 / 255.0;
                    lightv += params.spot * a * (0.25 + 0.75 * p.edge as f32 / 255.0);
                }
            }
            let lightv = lightv.clamp(0.0, 1.0);
            for k in 0..3 {
                let v = c[k] * (1.0 - sh);
                c[k] = v + (params.light[k] - v) * lightv;
            }
            // Composite over whatever the shadow left at the edge (premultiplied).
            let cov = p.cov as f32 / 255.0;
            let o = ((y + pad as usize) * ow as usize + x + pad as usize) * 4;
            for k in 0..3 {
                let under = out[o + k] as f32;
                out[o + k] = (c[k] * 255.0 * cov + under * (1.0 - cov))
                    .round()
                    .clamp(0.0, 255.0) as u8;
            }
            let ua = out[o + 3] as f32;
            out[o + 3] = (255.0 * cov + ua * (1.0 - cov)).round().clamp(0.0, 255.0) as u8;
        }
    }
    Some(Rendered {
        width: ow,
        height: oh,
        pad,
        pixels: out,
    })
}

/// The `w` x `h` middle of `b` (`bw` wide), `m` in from each side.
fn cut(b: &[u8], bw: usize, m: usize, w: usize, h: usize) -> Vec<u8> {
    let mut v = vec![0u8; w * h * 4];
    for y in 0..h {
        let s = ((y + m) * bw + m) * 4;
        v[y * w * 4..(y + 1) * w * 4].copy_from_slice(&b[s..s + w * 4]);
    }
    v
}

fn crop(b: &Backdrop, r: Rect) -> Vec<u8> {
    let (w, h) = (r.w as usize, r.h as usize);
    let mut v = vec![0u8; w * h * 4];
    for y in 0..h {
        let sy = (r.y as i64 + y as i64).clamp(0, b.height as i64 - 1) as usize;
        for x in 0..w {
            let sx = (r.x as i64 + x as i64).clamp(0, b.width as i64 - 1) as usize;
            let s = (sy * b.width as usize + sx) * 4;
            let d = (y * w + x) * 4;
            v[d..d + 3].copy_from_slice(&b.rgba[s..s + 3]);
            v[d + 3] = 255;
        }
    }
    v
}

fn bilinear(src: &[u8], w: usize, h: usize, fx: f32, fy: f32, ch: usize) -> f32 {
    let (gx, gy) = (fx - 0.5, fy - 0.5);
    let (x0, y0) = (gx.floor(), gy.floor());
    let (tx, ty) = (gx - x0, gy - y0);
    let cl = |v: f32, m: usize| (v as i64).clamp(0, m as i64 - 1) as usize;
    let (xa, xb, ya, yb) = (cl(x0, w), cl(x0 + 1.0, w), cl(y0, h), cl(y0 + 1.0, h));
    let g = |x: usize, y: usize| src[(y * w + x) * 4 + ch] as f32;
    let top = g(xa, ya) + (g(xb, ya) - g(xa, ya)) * tx;
    let bot = g(xa, yb) + (g(xb, yb) - g(xa, yb)) * tx;
    top + (bot - top) * ty
}

/// Three box passes across and down: close to a Gaussian of this sigma.
fn blur3(buf: &mut [u8], w: usize, h: usize, sigma: f32) {
    let wd = (4.0 * sigma * sigma + 1.0).sqrt();
    let r = (((wd - 1.0) / 2.0).round() as usize).max(1);
    let mut tmp = vec![0u8; buf.len()];
    for _ in 0..3 {
        box_h(buf, &mut tmp, w, h, r);
        box_v(&tmp, buf, w, h, r);
    }
}

fn box_h(src: &[u8], dst: &mut [u8], w: usize, h: usize, r: usize) {
    let n = (2 * r + 1) as u32;
    let cl = |i: i64| i.clamp(0, w as i64 - 1) as usize;
    for y in 0..h {
        let row = &src[y * w * 4..(y + 1) * w * 4];
        let out = &mut dst[y * w * 4..(y + 1) * w * 4];
        for k in 0..3 {
            let mut sum: u32 = (-(r as i64)..=r as i64)
                .map(|i| row[cl(i) * 4 + k] as u32)
                .sum();
            for x in 0..w {
                out[x * 4 + k] = ((sum + n / 2) / n) as u8;
                sum += row[cl(x as i64 + r as i64 + 1) * 4 + k] as u32;
                sum -= row[cl(x as i64 - r as i64) * 4 + k] as u32;
            }
        }
        for x in 0..w {
            out[x * 4 + 3] = 255;
        }
    }
}

fn box_v(src: &[u8], dst: &mut [u8], w: usize, h: usize, r: usize) {
    let n = (2 * r + 1) as u32;
    let cl = |i: i64| i.clamp(0, h as i64 - 1) as usize;
    let mut sums = vec![0u32; w * 3];
    for i in -(r as i64)..=r as i64 {
        let row = &src[cl(i) * w * 4..(cl(i) + 1) * w * 4];
        for x in 0..w {
            for k in 0..3 {
                sums[x * 3 + k] += row[x * 4 + k] as u32;
            }
        }
    }
    for y in 0..h {
        let out = &mut dst[y * w * 4..(y + 1) * w * 4];
        for x in 0..w {
            for k in 0..3 {
                out[x * 4 + k] = ((sums[x * 3 + k] + n / 2) / n) as u8;
            }
            out[x * 4 + 3] = 255;
        }
        let add = &src[cl(y as i64 + r as i64 + 1) * w * 4..][..w * 4];
        let sub = &src[cl(y as i64 - r as i64) * w * 4..][..w * 4];
        for x in 0..w {
            for k in 0..3 {
                sums[x * 3 + k] = sums[x * 3 + k] + add[x * 4 + k] as u32 - sub[x * 4 + k] as u32;
            }
        }
    }
}

/// The shadow: the slab's outline moved down by `dy`, softened over `blur`, in the shadow colour, premultiplied.
fn draw_shadow(out: &mut [u8], ow: u32, oh: u32, pad: u32, w: u32, h: u32, r: f32, p: &LensParams) {
    let Some(s) = p.shadow else { return };
    let (wf, hf) = (w as f32, h as f32);
    let (hx, hy) = (wf / 2.0 - r, hf / 2.0 - r);
    let blur = s.blur.max(0.5);
    for y in 0..oh {
        for x in 0..ow {
            let cx = x as f32 + 0.5 - pad as f32 - wf / 2.0;
            let cy = y as f32 + 0.5 - pad as f32 - hf / 2.0 - s.dy;
            let (qx, qy) = (cx.abs() - hx, cy.abs() - hy);
            let (ox, oy) = (qx.max(0.0), qy.max(0.0));
            let sdf = (ox * ox + oy * oy).sqrt() + qx.max(qy).min(0.0) - r;
            // A smooth step from full at the outline's inner side to nothing one blur beyond it.
            let t = ((sdf + blur * 0.35) / (blur * 1.35)).clamp(0.0, 1.0);
            let a = s.alpha * (1.0 - t * t * (3.0 - 2.0 * t));
            if a <= 0.0 {
                continue;
            }
            let o = ((y * ow + x) * 4) as usize;
            for k in 0..3 {
                out[o + k] = (s.rgb[k] * a * 255.0).round() as u8;
            }
            out[o + 3] = (a * 255.0).round() as u8;
        }
    }
}

/// Pictures and timings, only when `FB_GLASS_SHOTS` names a folder: `cargo nextest run -p fb glass_lens_pictures`.
#[cfg(test)]
mod pics;
#[cfg(test)]
mod tests;
