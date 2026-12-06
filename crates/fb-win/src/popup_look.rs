//! The look of the toolbar popup's frame (PR 17): its corner radius, margin, border and shadow, and the pixels the
//! app puts on the frame's layered window (`crates/fb/src/popup_frame.rs`). Here, not in the app, so the e2e's shots
//! draw the very same frame over the window they read (a layered window's pixels cannot be read back).

/// The corner radius, in logical pixels (Windows 11's for a window).
pub const RADIUS: f32 = 8.0;
/// How far the shadow reaches past the popup's box, in logical pixels.
pub const MARGIN: f32 = 20.0;
/// The shadow's drop, its softness (logical pixels) and its darkest alpha (the install dialog's shadow, lighter).
const SHADOW_DROP: f32 = 4.0;
const SHADOW_SOFT: f32 = 9.0;
const SHADOW_ALPHA: f32 = 0.30;
/// The border: the theme's divider over its menu fill (`Theme.divider` over `Theme.side-flat`), opaque, so it reads
/// over a light popup and a dark page alike.
pub const BORDER: [u8; 3] = [0x38, 0x38, 0x37];

/// The frame's geometry in device pixels for a popup box `w` by `h` at `scale`: the corner radius and the margin.
pub fn geometry(scale: f32) -> (f32, i32) {
    let s = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    (RADIUS * s, (MARGIN * s).ceil() as i32)
}

/// Signed distance from `(px, py)` to a rounded box `(0, 0, w, h)` of radius `r`: below 0 inside.
pub fn rounded_distance(px: f32, py: f32, w: f32, h: f32, r: f32) -> f32 {
    let (hw, hh) = (w / 2.0, h / 2.0);
    let r = r.min(hw).min(hh).max(0.0);
    let qx = (px - hw).abs() - (hw - r);
    let qy = (py - hh).abs() - (hh - r);
    let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
    outside + qx.max(qy).min(0.0) - r
}

/// The frame's pixels: premultiplied BGRA rows top down, `(w + 2m)` by `(h + 2m)`, for a popup box `w` by `h` at
/// `scale` (`m` from [`geometry`]). Clear over the popup's box, the border along its rounded edge (just outside it,
/// one device pixel, smoothed), the shadow below and around it.
pub fn pixels(w: i32, h: i32, scale: f32) -> (i32, i32, Vec<u8>) {
    let (r, m) = geometry(scale);
    let s = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    let (fw, fh) = ((w.max(0) + 2 * m).max(1), (h.max(0) + 2 * m).max(1));
    let mut out =
        vec![0u8; usize::try_from(fw).unwrap_or(0) * usize::try_from(fh).unwrap_or(0) * 4];
    let (bw, bh) = (w.max(0) as f32, h.max(0) as f32);
    let (drop, soft) = (SHADOW_DROP * s, SHADOW_SOFT * s);
    for y in 0..fh {
        for x in 0..fw {
            // The pixel's centre, in the popup box's coordinates.
            let (px, py) = (x as f32 + 0.5 - m as f32, y as f32 + 0.5 - m as f32);
            let d = rounded_distance(px, py, bw, bh, r);
            if d < -1.0 {
                continue;
            }
            // The border: one device pixel just outside the edge, smoothed by its distance.
            let border = (1.0 - (d - 0.5).abs()).clamp(0.0, 1.0);
            // The shadow: outside the box only, from a box dropped a little, fading with the distance.
            let shadow = if d > 0.0 {
                let ds = rounded_distance(px, py - drop, bw, bh, r).max(0.0);
                SHADOW_ALPHA * (-(ds / soft).powi(2)).exp()
            } else {
                0.0
            };
            // The border over the shadow, premultiplied.
            let a = border + shadow * (1.0 - border);
            if a <= 0.0 {
                continue;
            }
            let i = usize::try_from((y * fw + x) * 4).unwrap_or(0);
            let ink = |c: u8| (f32::from(c) * border).round() as u8;
            out[i] = ink(BORDER[2]);
            out[i + 1] = ink(BORDER[1]);
            out[i + 2] = ink(BORDER[0]);
            out[i + 3] = (a * 255.0).round().clamp(0.0, 255.0) as u8;
        }
    }
    (fw, fh, out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alpha(px: &[u8], fw: i32, x: i32, y: i32) -> u8 {
        px[usize::try_from((y * fw + x) * 4 + 3).unwrap()]
    }

    #[test]
    fn the_frame_is_clear_over_the_popup_with_a_border_at_its_edge_and_a_shadow_outside() {
        let (w, h, scale) = (200, 100, 1.0);
        let (fw, fh, px) = pixels(w, h, scale);
        let (_, m) = geometry(scale);
        assert_eq!((fw, fh), (w + 2 * m, h + 2 * m));
        // Clear inside the popup's box, away from its corners.
        for (x, y) in [(m + 100, m + 50), (m + 2, m + 50), (m + 100, m + 2)] {
            assert_eq!(alpha(&px, fw, x, y), 0, "inside at {x},{y}");
        }
        // The border: the first pixel outside each edge is (nearly) opaque.
        for (x, y) in [
            (m - 1, m + 50),
            (m + w, m + 50),
            (m + 100, m - 1),
            (m + 100, m + h),
        ] {
            assert!(alpha(&px, fw, x, y) >= 250, "border at {x},{y}");
        }
        // The shadow: soft, more below than above, gone at the frame's edge.
        let below = alpha(&px, fw, m + 100, m + h + 4);
        let above = alpha(&px, fw, m + 100, m - 4);
        assert!(below > above && below > 0 && below < 128, "{below} {above}");
        assert!(alpha(&px, fw, m + 100, fh - 1) < 8);
        assert!(alpha(&px, fw, 0, 0) < 4);
        // A rounded corner: the box's own corner pixel lies outside the rounded edge, so it is not clear.
        assert!(alpha(&px, fw, m, m) > 0);
    }

    #[test]
    fn the_geometry_follows_the_scale() {
        assert_eq!(geometry(1.0), (8.0, 20));
        assert_eq!(geometry(2.25), (18.0, 45));
        assert_eq!(geometry(f32::NAN), (8.0, 20));
    }
}
