//! The Liquid glass slabs of the window's own chrome (look step K3): the sidebar, the top row, the nav buttons and the
//! address pill, each a real lens ([`crate::glass_lens`]) over the picture [`crate::glass_ground`] made.
//!
//! The window cannot bend its live page, but the sidebar and the top row sit beside the page card, not over it, so
//! there is nothing live behind them to bend. The ground is a picture we hold; the lenses refract THAT picture.
//! The result is one window-sized opaque picture that the window draws as its bottom layer. Slint draws its own text
//! and icons on top, so they stay crisp (a lens never bends them).
//!
//! The picture is made on a thread (`glass_chrome_glue.rs`) and only when the window's size, scale, place, the
//! boxes of the slabs or the ground change. It is never made per frame, and an idle window repaints nothing.
//!
//! This file is pure: boxes in, pixels out, so a test can look at it.

use std::time::Instant;

use crate::glass_lens::{
    self, Backdrop, LensCache, LensParams, Preset, Rect, Rendered, Shadow, Tone,
};
use crate::png_image::Rgba;

/// The longest one slab may take in a release build before it falls back to its flat tint (ms). The chrome is made on
/// a thread of its own, once per settled size, so a big sidebar may take longer than a popup's lens (look V3).
pub const BUDGET_MS: f64 = 450.0;
/// A slow render is judged only in release builds (debug is 8 to 15 times slower).
pub const JUDGE: bool = !cfg!(debug_assertions);

/// Which slab.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    /// The sidebar's panel.
    Side,
    /// The top row.
    Row,
    /// The nav buttons' group.
    Nav,
    /// The address pill.
    Pill,
}

impl Kind {
    /// From the number the window's `glass-boxes` carries.
    pub fn from_index(i: i32) -> Option<Self> {
        Some(match i {
            0 => Kind::Side,
            1 => Kind::Row,
            2 => Kind::Nav,
            3 => Kind::Pill,
            _ => return None,
        })
    }
}

/// One slab: its box in the window's DEVICE pixels, and its corner radius in device pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slab {
    pub kind: Kind,
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
    pub radius: f32,
}

/// Tests that measure bright lines switch the luma cap off (each test is its own process under nextest).
#[cfg(test)]
pub(crate) static CAP_OFF: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

fn cap_off() -> bool {
    #[cfg(test)]
    {
        CAP_OFF.load(std::sync::atomic::Ordering::Relaxed)
    }
    #[cfg(not(test))]
    {
        false
    }
}

/// The lens of a kind, for a window of this scale. Lengths are logical px grown by `scale`.
///
/// The sidebar and the row are wide, calm panels: a shallow bezel so the text over them is not bent much, a few px of
/// blur. The nav group and the pill are small and bend more at the rim. All of them take the cool dark tint, the
/// white rim lit from the top left, and a soft shadow on the ground.
pub fn params(kind: Kind, radius: f32, scale: f32) -> LensParams {
    let mut p = LensParams::preset(Preset::Frosted, Tone::Dark, radius / scale.max(0.1));
    p.blur = 2.0;
    p.saturation = 1.35;
    p.brightness = 1.0;
    // Bright wallpaper must not wash out the icons and text over the bars.
    p.max_luma = if cap_off() { 1.0 } else { 0.18 };
    p.tint = [0.06, 0.07, 0.10, 0.30];
    p.rim = 1.55;
    p.back_rim = 0.75;
    p.glow = 0.26;
    p.shade = 0.26;
    p.spot = 0.0;
    match kind {
        Kind::Side | Kind::Row => {
            // A round (circle) bezel spreads the bend over the whole band, so lines near the rim visibly curve.
            p.profile = glass_lens::Profile::Circle;
            p.bezel = 20.0;
            p.relief = 22.0;
            p.base = 13.0;
            p.max_shift = 30.0;
            p.dispersion = 0.17;
            p.blur = 1.2;
            p.shadow = Some(Shadow {
                blur: 14.0,
                dy: 5.0,
                alpha: 0.38,
                rgb: [0.0, 0.0, 0.0],
            });
            if kind == Kind::Side {
                // The sidebar holds the tab list: it is kept calm (look W3). A wallpaper's bright ribbon or a vivid
                // fold under it (the desktop picture's own shapes, not a drawing fault) is blurred wider, less
                // saturated and dimmed, and bent less at the rim, so no hard bright shape is cut at its edge.
                p.blur = 5.0;
                p.saturation = 1.08;
                p.relief = 16.0;
                p.max_shift = 20.0;
                p.dispersion = 0.10;
                p.tint = [0.06, 0.07, 0.10, 0.38];
            }
        }
        Kind::Nav | Kind::Pill => {
            p.profile = glass_lens::Profile::Circle;
            p.bezel = 14.0;
            p.relief = 24.0;
            p.base = 12.0;
            p.max_shift = 28.0;
            p.dispersion = 0.16;
            p.blur = 0.8;
            p.tint = [0.06, 0.07, 0.10, 0.20];
            p.shadow = Some(Shadow {
                blur: 6.0,
                dy: 2.0,
                alpha: 0.30,
                rgb: [0.0, 0.0, 0.0],
            });
        }
    }
    crate::glass_style::apply(&mut p);
    p.at_scale(scale)
}

/// What a compose did.
pub struct Done {
    /// The window-sized picture: opaque RGBA (straight and premultiplied are the same).
    pub px: Vec<u8>,
    pub w: u32,
    pub h: u32,
    /// Per slab: its kind, the milliseconds its lens took, whether it fell back to the flat tint.
    pub slabs: Vec<(Kind, f64, bool)>,
    /// Kinds that took longer than the budget (judged in release only), with the area they took it at.
    pub slow: Vec<(Kind, u64)>,
}

/// Draws the slabs over `ground` (`ground` is the window's size). A slab whose kind is in `slow` at its area or
/// bigger, or that is too big to be worth it, gets the flat tint instead. `flat` is that tint (straight RGBA).
pub fn compose(
    ground: &Rgba,
    slabs: &[Slab],
    scale: f32,
    flat: [u8; 4],
    slow: &[(Kind, u64)],
    cache: &mut LensCache,
) -> Done {
    let (w, h) = (ground.width, ground.height);
    let mut acc = ground.pixels.clone();
    let mut report = Vec::new();
    let mut newly_slow = Vec::new();
    for s in slabs {
        if s.w == 0 || s.h == 0 {
            continue;
        }
        let area = u64::from(s.w) * u64::from(s.h);
        let p = params(s.kind, s.radius, scale);
        let known_slow = slow.iter().any(|&(k, a)| k == s.kind && area >= a);
        let t0 = Instant::now();
        let rendered = if known_slow || !glass_lens::size_ok(s.w, s.h) {
            None
        } else {
            let back = Backdrop {
                width: w,
                height: h,
                rgba: &acc,
            };
            let rect = Rect {
                x: s.x,
                y: s.y,
                w: s.w,
                h: s.h,
            };
            glass_lens::render(cache, &back, rect, &p, None)
        };
        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        match rendered {
            Some(r) => {
                over(&mut acc, w, h, &r, s.x, s.y);
                if JUDGE && ms > BUDGET_MS {
                    newly_slow.push((s.kind, area));
                }
                report.push((s.kind, ms, false));
            }
            None => {
                fill_flat(&mut acc, w, h, s, &p, flat, cache);
                report.push((s.kind, ms, true));
            }
        }
    }
    Done {
        px: acc,
        w,
        h,
        slabs: report,
        slow: newly_slow,
    }
}

/// A premultiplied lens (with its shadow room) laid over the picture, the slab's top left at (`x`, `y`).
fn over(acc: &mut [u8], w: u32, h: u32, r: &Rendered, x: i32, y: i32) {
    let pad = r.pad as i32;
    for ry in 0..r.height as i32 {
        let dy = y - pad + ry;
        if dy < 0 || dy >= h as i32 {
            continue;
        }
        for rx in 0..r.width as i32 {
            let dx = x - pad + rx;
            if dx < 0 || dx >= w as i32 {
                continue;
            }
            let s = ((ry as u32 * r.width + rx as u32) * 4) as usize;
            let a = u32::from(r.pixels[s + 3]);
            if a == 0 {
                continue;
            }
            let d = ((dy as u32 * w + dx as u32) * 4) as usize;
            let keep = 255 - a;
            for k in 0..3 {
                let v = u32::from(r.pixels[s + k]) + (u32::from(acc[d + k]) * keep + 127) / 255;
                acc[d + k] = v.min(255) as u8;
            }
            acc[d + 3] = 255;
        }
    }
}

/// The flat fallback: the tint over the picture, inside the slab's rounded outline.
fn fill_flat(
    acc: &mut [u8],
    w: u32,
    h: u32,
    s: &Slab,
    p: &LensParams,
    flat: [u8; 4],
    cache: &mut LensCache,
) {
    let Some(map) = cache.map(s.w, s.h, p) else {
        return;
    };
    let a0 = f32::from(flat[3]) / 255.0;
    for y in 0..s.h {
        let dy = s.y + y as i32;
        if dy < 0 || dy >= h as i32 {
            continue;
        }
        for x in 0..s.w {
            let dx = s.x + x as i32;
            if dx < 0 || dx >= w as i32 {
                continue;
            }
            let cov = f32::from(map.coverage(x, y)) / 255.0 * a0;
            if cov <= 0.0 {
                continue;
            }
            let d = ((dy as u32 * w + dx as u32) * 4) as usize;
            for k in 0..3 {
                let u = f32::from(acc[d + k]);
                acc[d + k] = (u + (f32::from(flat[k]) - u) * cov).round() as u8;
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod tests;
