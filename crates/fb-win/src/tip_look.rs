//! The look of a tooltip in its own window (PR 23): the pixels the app puts on the tooltip's layered window
//! (`crates/fb/src/tip_window.rs`). The bubble is the one `tip.slint` draws (radius 8, a hairline border, a small
//! arrow toward what it belongs to, a drop shadow 8 px down, 22 px soft, `#00000073`; Max's pick of 2026-12-13), so
//! a tooltip looks the same whether Slint or the window draws it.
//!
//! Why a window: the page is a child window above everything the main window draws. A tooltip drawn by Slint over the
//! page area is under the page, so the page had to be hidden behind its still while a tooltip showed. On Max's 4K
//! screen the still came too late and the page area went flat grey at every hover (2026-12-07). A layered window owned
//! by the main window sits above the page's view, so the page stays live.

use crate::popup_look::rounded_distance;

/// The bubble's corner radius, in logical pixels (`tip.slint`).
pub const RADIUS: f32 = 8.0;
/// How far the arrow reaches out of the bubble (its base is twice that), logical pixels.
pub const ARROW: f32 = 7.0;
/// The shadow's drop and softness (`drop-shadow-offset-y`, `drop-shadow-blur`), logical pixels, and its alpha.
const SHADOW_DROP: f32 = 8.0;
const SHADOW_BLUR: f32 = 22.0;
const SHADOW_ALPHA: f32 = 115.0 / 255.0;
/// How far the window reaches past the bubble for its shadow, in logical pixels (the blur's reach below the drop).
pub const MARGIN: f32 = 30.0;
/// The text's padding inside the bubble (`tip.slint`: 11 across, 6 down) and its widest line, logical pixels.
pub const PAD_X: f32 = 11.0;
pub const PAD_Y: f32 = 6.0;
pub const TEXT_MAX_W: f32 = 312.0;

/// A colour, RGB.
pub type Rgb = [u8; 3];
/// A colour with its alpha, RGBA (not premultiplied).
pub type Rgba = [u8; 4];

/// The bubble's edge that carries the arrow (the one facing what the tooltip belongs to).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Top,
    Bottom,
    Left,
}

/// Where the arrow sits along an edge `len` device pixels long, asked for at `want`: clear of the corners.
pub fn arrow_at(want: f32, len: f32, scale: f32) -> f32 {
    let keep = (RADIUS + ARROW) * scale_of(scale);
    want.clamp(keep.min(len / 2.0), (len - keep).max(len / 2.0))
}

/// The signed distance (about; negative inside) from a point to the arrow on `edge`, centred `at` along it.
fn arrow_distance(
    (px, py): (f32, f32),
    (bw, bh): (f32, f32),
    (edge, at): (Edge, f32),
    reach: f32,
) -> f32 {
    // `along` the edge from the arrow's middle, `out` from the edge.
    let (along, out) = match edge {
        Edge::Top => (px - at, -py),
        Edge::Bottom => (px - at, py - bh),
        Edge::Left => (py - at, -px),
    };
    let _ = bw;
    // A right-angled point, reaching a little into the box so no seam shows at its base.
    ((along.abs() + out - reach) * std::f32::consts::FRAC_1_SQRT_2).max(-out - reach / 2.0)
}

/// The hairline border: `divider` (`Theme.divider`, `#ffffff12` in the dark theme) over the bubble's fill.
pub fn border_over(fill: Rgb, divider: Rgba) -> Rgb {
    let a = u32::from(divider[3]);
    let mut out = fill;
    for (k, c) in out.iter_mut().enumerate() {
        let (f, d) = (u32::from(fill[k]), u32::from(divider[k]));
        *c = u8::try_from((f * (255 - a) + d * a + 127) / 255).unwrap_or(255);
    }
    out
}

fn scale_of(scale: f32) -> f32 {
    if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    }
}

/// The margin around the bubble in device pixels at `scale`.
pub fn margin(scale: f32) -> i32 {
    (MARGIN * scale_of(scale)).ceil() as i32
}

/// The hairline's width in device pixels (`Px.hair()`: max(1, floor(scale))).
fn hair(scale: f32) -> f32 {
    scale_of(scale).floor().max(1.0)
}

/// erf, to 1.5e-7 (Abramowitz and Stegun 7.1.26).
fn erf(x: f32) -> f32 {
    let s = x.signum();
    let x = f64::from(x.abs());
    let t = 1.0 / (1.0 + 0.327_591_1 * x);
    let y = 1.0
        - (((((1.061_405_429 * t - 1.453_152_027) * t) + 1.421_413_741) * t - 0.284_496_736) * t
            + 0.254_829_592)
            * t
            * (-x * x).exp();
    s * y as f32
}

/// The shadow's alpha at a signed distance `d` from its (dropped) box: a box blurred by a Gaussian of `sigma`.
fn shadow_at(d: f32, sigma: f32) -> f32 {
    SHADOW_ALPHA * 0.5 * (1.0 - erf(d / (sigma * std::f32::consts::SQRT_2)))
}

/// The tooltip window's pixels: premultiplied BGRA rows top down, `(w + 2m)` by `(h + 2m)` (`m` from [`margin`]).
/// `inner` is the bubble's box `w` by `h` as drawn (BGRA, its fill and its text; its alpha is ignored), `border` the
/// hairline's colour ([`border_over`]). The rounded bubble is opaque, its border a hairline inside its edge, the
/// shadow below and around it. None when `inner` is not `w * h * 4` long or the box is empty.
pub fn pixels(
    w: i32,
    h: i32,
    scale: f32,
    inner: &[u8],
    border: Rgb,
    arrow: Option<(Edge, f32)>,
) -> Option<(i32, i32, Vec<u8>)> {
    let (uw, uh) = (usize::try_from(w).ok()?, usize::try_from(h).ok()?);
    if uw == 0 || uh == 0 || inner.len() != uw * uh * 4 {
        return None;
    }
    let s = scale_of(scale);
    let m = margin(scale);
    let (fw, fh) = (w + 2 * m, h + 2 * m);
    let mut out = vec![0u8; usize::try_from(fw).ok()? * usize::try_from(fh).ok()? * 4];
    let (bw, bh, r) = (w as f32, h as f32, RADIUS * s);
    let (drop, sigma, line) = (SHADOW_DROP * s, SHADOW_BLUR * s / 2.0, hair(scale));
    for y in 0..fh {
        for x in 0..fw {
            let (px, py) = (x as f32 + 0.5 - m as f32, y as f32 + 0.5 - m as f32);
            let mut d = rounded_distance(px, py, bw, bh, r);
            if let Some(a) = arrow {
                d = d.min(arrow_distance((px, py), (bw, bh), a, ARROW * s));
            }
            // The bubble's cover of this pixel, smoothed over one device pixel at its edge.
            let c = (0.5 - d).clamp(0.0, 1.0);
            let shadow = if c < 1.0 {
                shadow_at(rounded_distance(px, py - drop, bw, bh, r), sigma)
            } else {
                0.0
            };
            let a = c + shadow * (1.0 - c);
            if a <= 0.0 {
                continue;
            }
            let o = usize::try_from((y * fw + x) * 4).ok()?;
            if c > 0.0 {
                let (ix, iy) = (
                    (x - m).clamp(0, w - 1) as usize,
                    (y - m).clamp(0, h - 1) as usize,
                );
                let i = (iy * uw + ix) * 4;
                // The border: `line` device pixels just inside the edge.
                let b = (line + 0.5 + d).clamp(0.0, 1.0);
                for k in 0..3 {
                    let ink = f32::from(inner[i + k]) * (1.0 - b) + f32::from(border[2 - k]) * b;
                    out[o + k] = (ink * c).round().clamp(0.0, 255.0) as u8;
                }
            }
            out[o + 3] = (a * 255.0).round().clamp(0.0, 255.0) as u8;
        }
    }
    Some((fw, fh, out))
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILL: Rgb = [0x1f, 0x1f, 0x1e];
    const DIVIDER: Rgba = [0xff, 0xff, 0xff, 0x12];
    const DIVIDER_RGB: Rgb = [0x2f, 0x2f, 0x2e];

    fn at(px: &[u8], fw: i32, x: i32, y: i32) -> [u8; 4] {
        let i = usize::try_from((y * fw + x) * 4).unwrap();
        [px[i], px[i + 1], px[i + 2], px[i + 3]]
    }

    fn inner(w: i32, h: i32) -> Vec<u8> {
        let mut v = Vec::new();
        for _ in 0..w * h {
            v.extend_from_slice(&[FILL[2], FILL[1], FILL[0], 0]);
        }
        v
    }

    #[test]
    fn the_bubble_is_opaque_with_a_border_and_a_shadow_below() {
        let (w, h) = (80, 24);
        let b = border_over(FILL, DIVIDER);
        let (fw, fh, px) = pixels(w, h, 1.0, &inner(w, h), b, None).expect("pixels");
        let m = margin(1.0);
        assert_eq!((fw, fh), (w + 2 * m, h + 2 * m));
        // Inside: the fill, opaque (GDI's zero alpha is not kept).
        assert_eq!(
            at(&px, fw, m + 40, m + 12),
            [FILL[2], FILL[1], FILL[0], 255]
        );
        // The border: the first row inside the top edge is the hairline's colour.
        assert_eq!(at(&px, fw, m + 40, m), [b[2], b[1], b[0], 255]);
        // The shadow: darker below than above, nothing at the window's edge.
        let below = at(&px, fw, m + 40, m + h + 6)[3];
        let above = at(&px, fw, m + 40, m - 6)[3];
        assert!(below > above && below > 40, "{below} {above}");
        assert!(at(&px, fw, m + 40, fh - 1)[3] < 6);
        assert!(at(&px, fw, 0, 0)[3] < 4);
        // Premultiplied: no colour above the alpha anywhere.
        for p in px.as_chunks::<4>().0 {
            assert!(p[0] <= p[3] && p[1] <= p[3] && p[2] <= p[3]);
        }
        // The rounded corner: the box's own corner pixel is not fully covered.
        assert!(at(&px, fw, m, m)[3] < 255);
    }

    #[test]
    fn the_arrow_points_out_of_its_edge_and_keeps_off_the_corners() {
        let (w, h) = (80, 24);
        let m = margin(1.0);
        let draw = |a| pixels(w, h, 1.0, &inner(w, h), DIVIDER_RGB, a).expect("pixels");
        let (fw, _, plain) = draw(None);
        let (_, _, left) = draw(Some((Edge::Left, 12.0)));
        let (_, _, top) = draw(Some((Edge::Top, 40.0)));
        let (_, _, foot) = draw(Some((Edge::Bottom, 40.0)));
        // Two pixels out from the edge, in the arrow's middle: opaque with it, only shadow without.
        for (px, x, y) in [(&left, -3, 11), (&top, 40, -3), (&foot, 40, h + 2)] {
            assert_eq!(at(px, fw, m + x, m + y)[3], 255, "{x} {y}");
            assert!(at(&plain, fw, m + x, m + y)[3] < 200);
        }
        // No seam: the hairline does not run across the arrow's base.
        assert_eq!(at(&left, fw, m, m + 11), [FILL[2], FILL[1], FILL[0], 255]);
        assert!((arrow_at(0.0, 80.0, 1.0) - 15.0).abs() < f32::EPSILON);
        assert!((arrow_at(99.0, 80.0, 1.0) - 65.0).abs() < f32::EPSILON);
        assert!((arrow_at(40.0, 20.0, 1.0) - 10.0).abs() < f32::EPSILON);
    }

    #[test]
    fn a_wrong_inner_size_or_an_empty_box_gives_nothing() {
        assert!(pixels(10, 10, 1.0, &[0; 12], FILL, None).is_none());
        assert!(pixels(0, 10, 1.0, &[], FILL, None).is_none());
    }

    #[test]
    fn the_border_is_the_themes_divider_over_the_fill() {
        assert_eq!(border_over([0, 0, 0], DIVIDER), [18, 18, 18]);
        // A light theme's dark divider darkens the fill; no alpha leaves the fill.
        assert_eq!(
            border_over([255, 255, 255], [0, 0, 0, 0x12]),
            [237, 237, 237]
        );
        assert_eq!(border_over(FILL, [255, 0, 0, 0]), FILL);
        assert_eq!(border_over(FILL, [9, 8, 7, 255]), [9, 8, 7]);
    }

    #[test]
    fn the_margin_and_the_hairline_follow_the_scale() {
        assert_eq!(margin(1.0), 30);
        assert_eq!(margin(2.25), 68);
        assert_eq!(margin(f32::NAN), 30);
        assert!((hair(2.25) - 2.0).abs() < f32::EPSILON);
        assert!((hair(1.5) - 1.0).abs() < f32::EPSILON);
    }

    #[test]
    fn erf_is_close() {
        assert!(erf(0.0).abs() < 1e-6);
        assert!((erf(1.0) - 0.842_700_8).abs() < 1e-5);
        assert!((erf(-1.0) + 0.842_700_8).abs() < 1e-5);
    }
}
