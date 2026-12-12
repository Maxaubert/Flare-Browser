//! The quick bar's ring corners while the pill is less tall than one line (docs/quick-message.md 2.2, "Motion").
//!
//! The ring's round ends are four corner arcs (`quick/ring-*.svg`, 26 px, a 1.5 px stroke) joined by straight
//! gradient strips (`Ring` in quick.slint). The open ("Slit", Max's pick of 2026-12-12) starts as a line 3 px tall
//! and opens up to the pill's height, so the round ends' radius goes from 1.5 px to 26 px. An SVG drawn smaller thins
//! its stroke with it (1.5 px would be 0.09 px at a 3 px pill), so below the full height the corners are drawn here
//! instead: the same arc, the same 1.5 px stroke at every radius, the same gradient as each SVG, at the window's
//! device px. A 3 px pill is then a clean line with round ends. At the full height the SVGs draw as before.

use slint::{Image, Rgba8Pixel, SharedPixelBuffer};

/// The ring's stroke (logical px; `Ring.t` in quick.slint, the SVGs' `stroke-width`).
pub const STROKE: f32 = 1.5;
/// The round ends' full radius (logical px; `QuickLook.h / 2`).
pub const FULL: f32 = 26.0;

/// One of the four corners, as `quick/ring-tl.svg` and the others.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Corner {
    Tl,
    Tr,
    Br,
    Bl,
}

impl Corner {
    pub const ALL: [Corner; 4] = [Corner::Tl, Corner::Tr, Corner::Br, Corner::Bl];

    /// The arc's middle (as a share of the corner's box: x, y) and its gradient's two ends (sRGB), as in the SVG.
    fn spec(self) -> ((f32, f32), [u8; 3], [u8; 3]) {
        match self {
            Corner::Tl => ((1.0, 1.0), [0xff, 0xa6, 0x4a], [0xff, 0xb0, 0x3a]),
            Corner::Tr => ((0.0, 1.0), [0x7a, 0x6c, 0xff], [0xa9, 0x64, 0xff]),
            Corner::Br => ((0.0, 0.0), [0xa9, 0x64, 0xff], [0xe4, 0x5c, 0xff]),
            Corner::Bl => ((1.0, 0.0), [0xff, 0x8f, 0x62], [0xff, 0xa6, 0x4a]),
        }
    }

    /// How far along the SVG's diagonal gradient a point is (`u`, `v`: a share of the box, 0 to 1).
    fn along(self, u: f32, v: f32) -> f32 {
        let t = match self {
            Corner::Tl => (u + 1.0 - v) / 2.0,
            Corner::Tr => (u + v) / 2.0,
            Corner::Br => (1.0 - u + v) / 2.0,
            Corner::Bl => (2.0 - u - v) / 2.0,
        };
        t.clamp(0.0, 1.0)
    }
}

/// The corner `which` for round ends of radius `r` (logical px) at `scale`: premultiplied RGBA, `ceil(r * scale)` px
/// square, drawn to fill the `r` by `r` box it is shown in. 4 by 4 samples a pixel for its coverage.
pub fn corner(r: f32, scale: f32, which: Corner) -> SharedPixelBuffer<Rgba8Pixel> {
    let d = (r * scale).max(0.01);
    let n = d.ceil().max(1.0) as u32;
    let px = d / n as f32;
    let outer = d;
    let inner = (d - STROKE * scale).max(0.0);
    let ((cu, cv), a, b) = which.spec();
    let (cx, cy) = (cu * d, cv * d);
    let mut buf = SharedPixelBuffer::<Rgba8Pixel>::new(n, n);
    let out = buf.make_mut_slice();
    for j in 0..n {
        for i in 0..n {
            let mut hit = 0u32;
            for sy in 0..4 {
                for sx in 0..4 {
                    let x = (i as f32 + (sx as f32 + 0.5) / 4.0) * px;
                    let y = (j as f32 + (sy as f32 + 0.5) / 4.0) * px;
                    let dist = ((x - cx).powi(2) + (y - cy).powi(2)).sqrt();
                    if dist >= inner && dist <= outer {
                        hit += 1;
                    }
                }
            }
            let alpha = hit as f32 / 16.0;
            let (u, v) = ((i as f32 + 0.5) * px / d, (j as f32 + 0.5) * px / d);
            let t = which.along(u, v);
            let c = |k: usize| f32::from(a[k]) + (f32::from(b[k]) - f32::from(a[k])) * t;
            let pre = |k: usize| (c(k) * alpha).round() as u8;
            out[(j * n + i) as usize] = Rgba8Pixel {
                r: pre(0),
                g: pre(1),
                b: pre(2),
                a: (255.0 * alpha).round() as u8,
            };
        }
    }
    buf
}

/// The four corners last made, kept for the next step while the radius stays the same (in whole device px).
#[derive(Default)]
pub struct Corners {
    key: Option<(u32, u32)>,
    pub images: Option<[Image; 4]>,
    /// How many times they were made (the unit test checks a same radius is not made again).
    pub builds: u64,
}

impl Corners {
    /// The corners for round ends of radius `r` at `scale`, rounded to whole device px as `Ring` rounds its radius
    /// below the full one (`Px.snap`), so each corner lands on whole pixels next to the straight edges; None at the
    /// full radius (the SVGs draw then). True in the second place when they were made again.
    pub fn at(&mut self, r: f32, scale: f32) -> (Option<[Image; 4]>, bool) {
        // Within a device px of the full height (the snapped one-line pill at any scale) counts as full, as in `Ring`.
        if r >= FULL - 0.5 / scale {
            return (None, false);
        }
        let d = (r * scale).round().max(1.0);
        let r = d / scale;
        let key = (d as u32, scale.to_bits());
        if self.key == Some(key)
            && let Some(i) = &self.images
        {
            return (Some(i.clone()), false);
        }
        let images = Corner::ALL.map(|c| Image::from_rgba8_premultiplied(corner(r, scale, c)));
        self.key = Some(key);
        self.images = Some(images.clone());
        self.builds += 1;
        (Some(images), true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn px(buf: &SharedPixelBuffer<Rgba8Pixel>, x: u32, y: u32) -> Rgba8Pixel {
        buf.as_slice()[(y * buf.width() + x) as usize]
    }

    #[test]
    fn a_full_corner_has_the_svg_s_colours_and_stroke() {
        // At 26 px and scale 1: the top-left arc runs from the left end's orange (its foot) to the top strip's
        // (its top), 1.5 px thick on the box's edge, and the box's inside is clear.
        let tl = corner(26.0, 1.0, Corner::Tl);
        assert_eq!((tl.width(), tl.height()), (26, 26));
        let foot = px(&tl, 0, 25);
        assert!(foot.a > 200, "{foot:?}");
        assert!((i32::from(foot.r) - 0xff).abs() <= 2 && (i32::from(foot.g) - 0xa6).abs() <= 6);
        let top = px(&tl, 25, 0);
        assert!(
            top.a > 200 && (i32::from(top.g) - 0xb0).abs() <= 6,
            "{top:?}"
        );
        assert_eq!(px(&tl, 20, 20).a, 0);
        assert_eq!(px(&tl, 0, 0).a, 0);
    }

    #[test]
    fn a_small_corner_keeps_its_stroke() {
        // At 1.5 px the stroke fills the whole quarter disc: a 3 px pill is a solid line with round ends.
        for scale in [1.0, 1.5, 2.25] {
            let br = corner(1.5, scale, Corner::Br);
            // The pixel at the disc's middle (the box's top-left for the bottom-right corner) is covered.
            assert!(px(&br, 0, 0).a > 200, "{scale}: {:?}", px(&br, 0, 0));
            // At 10 px the stroke is still 1.5 logical px: the pixels just inside the box's edge are covered, the
            // middle of the arc's inside is clear.
            let tr = corner(10.0, scale, Corner::Tr);
            let n = tr.width();
            let edge = (1.5 * scale * 0.5) as u32;
            assert!(px(&tr, 0, edge).a > 200, "{scale}");
            assert_eq!(px(&tr, 0, n / 2).a, 0, "{scale}");
        }
    }

    #[test]
    fn the_corners_are_made_once_per_radius_and_none_at_the_full_one() {
        let mut c = Corners::default();
        assert!(c.at(FULL, 2.0).0.is_none());
        let (first, made) = c.at(10.0, 2.0);
        assert!(first.is_some() && made);
        assert!(!c.at(10.0, 2.0).1);
        // The same whole device px: not made again.
        assert!(!c.at(10.1, 2.0).1);
        assert!(c.at(11.0, 2.0).1);
        assert_eq!(c.builds, 2);
        // The one-line pill snapped to device px a little under 52 (57 px at 110 %) counts as full.
        assert!(c.at(57.0 / 1.1 / 2.0, 1.1).0.is_none());
    }
}
