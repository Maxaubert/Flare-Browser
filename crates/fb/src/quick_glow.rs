//! The quick message bar's glow, drawn here in Rust under the bar's picture (docs/quick-message.md 2.2).
//!
//! Max picked "Rainbow echo" on 2026-12-11 (docs/mockups/2026-12-11-quick-glow-adaptive.html, row 5; his words:
//! "5Rainbow echo"). Before that he said "the glow ... is too harsh on dark bgs though it's fine on lighter bgs ...
//! i'd like the gradient or fade glow to be more gradual", and "can it adapt to the bg".
//!
//! - The glow repeats the pill's ring along the bar: the top edge's own colours, orange on the left, through green
//!   and blue, to violet on the right ([`ring_colour`], the same stops as `Ring` in quick.slint).
//! - Its strength follows the page under the bar: at the pill's edge its alpha is `0.16 + 0.22 * min(1, 1.6 * L)`,
//!   with L the relative luminance of the page's average colour there ([`edge_alpha`]). Faint on dark pages,
//!   stronger on light ones.
//! - It fades out over [`REACH`] px on a curve with no slope at either end ([`fade`]), from a box a little smaller
//!   than the pill and moved down ([`INSET`], [`DROP`]): it starts right at the pill's foot, is fainter at the sides
//!   and fainter still above.
//!
//! Why here and not in Slint: the software renderer draws no blur and rounds each blend, so the glow was one picture
//! (glow.png, 9 pieces). A colour per column and a strength per page would need a picture per page. Drawn here, every
//! pixel is exact, and a small fixed dither keeps the faint tail free of bands.
//!
//! Why the screen looked stronger than the design (the bug found on 2026-12-11): Max's screen has Windows' advanced
//! colour (HDR) on. Then the desktop's compositor (DWM) blends a layered window over what is under it in linear
//! light, not in sRGB as a web page or the design does. A 20 % violet over a near black page then looks like about
//! 45 % (Max's screenshot: (74, 68, 122) over (18, 18, 18); the design is (42, 40, 60)). On light pages linear light
//! makes it weaker instead. So the alpha cannot be fixed once: on a linear screen each pixel's alpha and colour are
//! solved ([`Blend::Linear`]) so that the linear blend over the page's colour gives what the sRGB blend of the design
//! gives. [`dwm_over`] models both blends, and the tests check the bytes against it.
//!
//! What the tests prove, and what they do not: they check the bytes against [`dwm_over`], and [`solve`] is that
//! model's exact inverse, so they pass by construction once the model is right. They cannot show that the model is
//! what DWM really does. The model fits Max's old screenshot well in shape (one alpha for all three channels), but
//! that fit needs 1.2 times the alpha the bytes carried (0.24, not 0.20, in linear light), and the cause is not
//! known. Only a screenshot from Max's HDR screen after this change can settle it (docs/quick-message.md 2.2).
//!
//! The solve is exact only over the page's average colour under the bar. DWM blends against the real pixel under
//! each glow pixel, so on an HDR screen the glow looks a little weaker than designed over parts lighter than the
//! average (white text on a dark page) and a little stronger over darker parts. The ring's soft edge pixels, which
//! sit on the glow, are blended in linear light too. On a plain screen (sRGB) none of this applies.

/// How far the glow reaches out from its box (logical px). Its box's foot is the pill's foot, so 22 px under the
/// pill it is gone: less than the window's foot (26 px, `QuickLook.foot`), so the window's edge never cuts it.
pub const REACH: f32 = 22.0;
/// The glow's box: the pill, smaller by `INSET` on each side and moved down by `DROP` (logical px). With the two
/// equal the box's foot is the pill's foot, so the glow starts at full strength right under the pill.
pub const INSET: f32 = 6.0;
pub const DROP: f32 = 6.0;
/// The pill's round ends' radius at most (logical px; `QuickLook.h / 2`).
pub const ROUND: f32 = 26.0;
/// The page colour used when none could be measured: a middle grey (L about 0.22, so the glow's alpha about 0.24,
/// between the dark page's 0.16 and the light page's 0.38).
pub const FALLBACK: [u8; 3] = [0x80, 0x80, 0x80];

/// The ring's top edge, left to right (quick.slint, `Ring`): where each colour sits on the straight part (0 to 1).
pub const TOP_STOPS: [(f32, [u8; 3]); 4] = [
    (0.0, [0xff, 0xb0, 0x3a]),
    (0.36, [0x4f, 0xe0, 0x8a]),
    (0.7, [0x4f, 0x8b, 0xff]),
    (1.0, [0x7a, 0x6c, 0xff]),
];
/// The ring's colours at its far left and far right (`QuickLook.left`, `QuickLook.right`; the corner arcs run from
/// these to the straight part's ends).
pub const LEFT_END: [u8; 3] = [0xff, 0xa6, 0x4a];
pub const RIGHT_END: [u8; 3] = [0xa9, 0x64, 0xff];

/// WCAG relative luminance of an sRGB colour (0 black, 1 white).
pub fn luminance(c: [f32; 3]) -> f32 {
    0.2126 * to_linear(c[0]) + 0.7152 * to_linear(c[1]) + 0.0722 * to_linear(c[2])
}

/// The glow's alpha at the pill's edge over a page of luminance `l` (Max's pick, 2026-12-11).
pub fn edge_alpha(l: f32) -> f32 {
    0.16 + 0.22 * (1.6 * l).clamp(0.0, 1.0)
}

/// 1 at the glow box's edge (t = 0), 0 at its reach (t = 1). Flat at both ends, close to a Gaussian's fall
/// (a soft glow), with no flat plateau and no visible end.
pub fn fade(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    let u = 1.0 - t;
    u * u * u * (1.0 + 3.0 * t)
}

/// sRGB (0 to 255) to linear light (0 to 1).
pub fn to_linear(c: f32) -> f32 {
    let c = (c / 255.0).clamp(0.0, 1.0);
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// Linear light (0 to 1) to sRGB (0 to 255).
pub fn to_srgb(v: f32) -> f32 {
    let v = v.clamp(0.0, 1.0);
    255.0
        * if v <= 0.003_130_8 {
            12.92 * v
        } else {
            1.055 * v.powf(1.0 / 2.4) - 0.055
        }
}

fn mix(a: [u8; 3], b: [u8; 3], t: f32) -> [f32; 3] {
    let m = |i: usize| f32::from(a[i]) + (f32::from(b[i]) - f32::from(a[i])) * t;
    [m(0), m(1), m(2)]
}

/// The ring's colour (sRGB, 0 to 255) at `x` logical px from the pill's left, on a pill `w` wide with round ends of
/// radius `r`: the corner arcs' gradient on the ends, the top edge's stops between them. Outside the pill, its end
/// colour.
pub fn ring_colour(x: f32, w: f32, r: f32) -> [f32; 3] {
    let mid = (w - 2.0 * r).max(0.0);
    if x <= r || (mid <= 0.0 && x < w / 2.0) {
        return mix(LEFT_END, TOP_STOPS[0].1, (x / r.max(1e-3)).clamp(0.0, 1.0));
    }
    if x >= w - r {
        let into = ((x - (w - r)) / r.max(1e-3)).clamp(0.0, 1.0);
        return mix(TOP_STOPS[3].1, RIGHT_END, into);
    }
    let u = (x - r) / mid;
    for p in TOP_STOPS.windows(2) {
        let ((a, ca), (b, cb)) = (p[0], p[1]);
        if u <= b {
            return mix(ca, cb, ((u - a) / (b - a)).clamp(0.0, 1.0));
        }
    }
    mix(TOP_STOPS[3].1, TOP_STOPS[3].1, 0.0)
}

/// How the desktop's compositor blends our layered window over what is under it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Blend {
    /// In sRGB, as the design (a plain screen).
    Srgb,
    /// In linear light (Windows' advanced colour or HDR is on for the screen).
    Linear,
}

/// What the screen shows for one pixel of our premultiplied BGRA bytes over a page pixel `bg` (sRGB), as the
/// compositor blends it: premultiplied source over. In linear light the colour is taken out of its premultiplied
/// form, made linear, and blended with the alpha (this fits Max's HDR screenshot of 2026-12-11 across its whole fade,
/// see the module's comment). Returns sRGB, 0 to 255, unrounded.
pub fn dwm_over(px: [u8; 4], bg: [f32; 3], blend: Blend) -> [f32; 3] {
    let a = f32::from(px[3]) / 255.0;
    let src = [f32::from(px[2]), f32::from(px[1]), f32::from(px[0])];
    let mut out = [0.0; 3];
    for i in 0..3 {
        out[i] = match blend {
            Blend::Srgb => src[i] + bg[i] * (1.0 - a),
            Blend::Linear => {
                let straight = if a > 0.0 { src[i] / a } else { 0.0 };
                to_srgb(a * to_linear(straight) + (1.0 - a) * to_linear(bg[i]))
            }
        };
    }
    out
}

/// The alpha a colour `tint` would need, blended in sRGB over `bg`, to give `seen` (least squares over the three
/// channels): what the eye takes as the glow's strength.
pub fn seen_alpha(seen: [f32; 3], bg: [f32; 3], tint: [f32; 3]) -> f32 {
    let (mut num, mut den) = (0.0, 0.0);
    for i in 0..3 {
        let d = tint[i] - bg[i];
        num += (seen[i] - bg[i]) * d;
        den += d * d;
    }
    if den > 1e-6 { num / den } else { 0.0 }
}

/// The straight colour (sRGB, 0 to 255) and alpha to hand the compositor so that it shows what `tint` at alpha `a`
/// gives in sRGB over `bg`. A plain screen: as they are. A linear one: any alpha A works as long as the colour it
/// needs, `(want - (1 - A) * bg) / A` in linear light, is between black and white in each channel. The design's own
/// alpha is kept when it can be (more of the 8 bits are used than with the least alpha, so the faint glow over a
/// dark page keeps its colour), else the least alpha that works; then each channel is exact.
pub fn solve(tint: [f32; 3], a: f32, bg: [f32; 3], blend: Blend) -> ([f32; 3], f32) {
    if blend == Blend::Srgb || a <= 0.0 {
        return (tint, a);
    }
    let want: [f32; 3] = std::array::from_fn(|i| to_linear(bg[i] + a * (tint[i] - bg[i])));
    let lb: [f32; 3] = std::array::from_fn(|i| to_linear(bg[i]));
    let mut alpha = a;
    for i in 0..3 {
        // Not brighter than white: A >= (want - bg) / (1 - bg). Not darker than black: A >= 1 - want / bg.
        if lb[i] < 1.0 {
            alpha = alpha.max((want[i] - lb[i]) / (1.0 - lb[i]));
        }
        if lb[i] > 0.0 {
            alpha = alpha.max(1.0 - want[i] / lb[i]);
        }
    }
    let alpha = alpha.clamp(0.0, 1.0);
    if alpha <= 0.0 {
        return (tint, 0.0);
    }
    let colour = std::array::from_fn(|i| to_srgb((want[i] - (1.0 - alpha) * lb[i]) / alpha));
    (colour, alpha)
}

/// The glow for one frame: the pill's box in the picture (device px: x, y, w, h), the pill's full width, the scale
/// (device px per logical px), the glow's opacity (it fades with the pill), the page's colour under it (sRGB) and how
/// the screen blends.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Glow {
    pub pill: [f32; 4],
    /// The pill's full width (device px): the ring's colours are laid along it, so they need not be worked out again
    /// for each step of the open as the pill widens.
    pub ring_w: f32,
    pub scale: f32,
    pub opacity: f32,
    /// The page's colour the pixels are solved over (on a linear screen): the colour read last, where an ease is
    /// going. The page has already changed when the ease starts, so this is right at once, and the colour table is
    /// made once per new colour, not in each frame of the ease.
    pub page: [f32; 3],
    /// The page's colour for the glow's strength ([`edge_alpha`]), part way through the 200 ms ease.
    pub edge_page: [f32; 3],
    pub blend: Blend,
}

/// Columns of the colour table (along the pill) and rows (alpha levels, 0 to [`A_MAX`]).
const COLS: usize = 256;
const ROWS: usize = 64;
const A_MAX: f32 = 0.5;

/// What each pixel takes from: for a place along the pill and an alpha, the premultiplied colour and alpha to write
/// (0 to 255). Made again only when what it depends on changes (the blend, the pill's full width, the scale, and on
/// a linear screen the page's colour; on a plain one the solve does not use the page). It takes about 2.5 ms.
#[derive(Default)]
pub struct Table {
    key: Option<([u32; 3], Blend, u32, u32)>,
    cells: Vec<[f32; 4]>,
    /// How many times it was made (the e2e checks that the first frame after a read ahead finds it ready).
    pub builds: u64,
}

impl Table {
    /// Makes the table for `g` unless it is already made for it.
    pub fn make(&mut self, g: &Glow) {
        let ring_w = g.ring_w.max(g.pill[2]);
        let page = match g.blend {
            Blend::Linear => g.page,
            Blend::Srgb => [0.0; 3],
        };
        let key = (
            page.map(f32::to_bits),
            g.blend,
            ring_w.to_bits(),
            g.scale.to_bits(),
        );
        if self.key == Some(key) {
            return;
        }
        let s = g.scale.max(0.1);
        let (w, r) = (ring_w / s, ROUND.min(ring_w / s / 2.0));
        self.cells.clear();
        self.cells.reserve(COLS * (ROWS + 1));
        for c in 0..COLS {
            let x = (c as f32 + 0.5) / COLS as f32 * w;
            let tint = ring_colour(x, w, r);
            for k in 0..=ROWS {
                let a = k as f32 / ROWS as f32 * A_MAX;
                let (col, alpha) = solve(tint, a, g.page, g.blend);
                self.cells.push([
                    col[2] * alpha,
                    col[1] * alpha,
                    col[0] * alpha,
                    255.0 * alpha,
                ]);
            }
        }
        self.key = Some(key);
        self.builds += 1;
    }

    /// The premultiplied BGRA (0 to 255, unrounded) for column `c` at alpha `a`.
    fn at(&self, c: usize, a: f32) -> [f32; 4] {
        let f = (a / A_MAX).clamp(0.0, 1.0) * ROWS as f32;
        let k = (f as usize).min(ROWS - 1);
        let t = f - k as f32;
        let row = &self.cells[c * (ROWS + 1)..];
        let (p, q) = (row[k], row[k + 1]);
        std::array::from_fn(|i| p[i] + (q[i] - p[i]) * t)
    }
}

/// A 4 by 4 ordered dither (0 to 1): added before a value is cut to a whole number, so the faint tail has no bands.
const BAYER: [f32; 16] = [
    0.0, 8.0, 2.0, 10.0, 12.0, 4.0, 14.0, 6.0, 3.0, 11.0, 1.0, 9.0, 15.0, 7.0, 13.0, 5.0,
];

/// Draws the glow under the picture `px` (premultiplied BGRA, `w` by `h`): each pixel becomes the picture over the
/// glow (premultiplied source over), so the pill and its ring stay as Slint drew them.
pub fn paint_under(px: &mut [u8], w: usize, h: usize, g: &Glow, table: &mut Table) {
    if g.opacity <= 0.0 || g.pill[2] <= 0.0 || g.pill[3] <= 0.0 || px.len() < w * h * 4 {
        return;
    }
    table.make(g);
    let s = g.scale.max(0.1);
    let [x, y, pw, ph] = g.pill;
    let r = (ROUND * s).min(pw / 2.0).min(ph / 2.0);
    let (inset, drop, reach) = (INSET * s, DROP * s, REACH * s);
    // The glow's box: its middle, its half size and its round ends' radius.
    let (cx, cy) = (x + pw / 2.0, y + ph / 2.0 + drop);
    let (hx, hy) = ((pw / 2.0 - inset).max(0.0), (ph / 2.0 - inset).max(0.0));
    let rr = (r - inset).max(0.0).min(hx).min(hy);
    let edge = edge_alpha(luminance(g.edge_page)) * g.opacity.clamp(0.0, 1.0);
    let x0 = ((cx - hx - reach).floor().max(0.0)) as usize;
    let x1 = ((cx + hx + reach).ceil().max(0.0) as usize).min(w);
    let y0 = ((cy - hy - reach).floor().max(0.0)) as usize;
    let y1 = ((cy + hy + reach).ceil().max(0.0) as usize).min(h);
    // Each column's distance across from the box's straight part and its place in the colour table, worked out once.
    let cols: Vec<(f32, usize)> = (x0..x1)
        .map(|i| {
            let f = i as f32 + 0.5;
            let u = ((f - x) / pw).clamp(0.0, 0.999_999);
            ((f - cx).abs() - (hx - rr), (u * COLS as f32) as usize)
        })
        .collect();
    let inv_reach = 1.0 / reach;
    for j in y0..y1 {
        let dy = ((j as f32 + 0.5) - cy).abs() - (hy - rr);
        let row = &mut px[(j * w + x0) * 4..(j * w + x1) * 4];
        for (k, (p, &(dx, ci))) in row.as_chunks_mut::<4>().0.iter_mut().zip(&cols).enumerate() {
            if p[3] == 255 {
                continue;
            }
            let (ox, oy) = (dx.max(0.0), dy.max(0.0));
            let out = (ox * ox + oy * oy).sqrt() + dx.max(dy).min(0.0) - rr;
            let a = edge * fade(out * inv_reach);
            if a <= 0.0 {
                continue;
            }
            let cell = table.at(ci, a);
            let d = (BAYER[(j & 3) * 4 + ((x0 + k) & 3)] + 0.5) / 16.0;
            let ga = (cell[3] + d).min(255.0) as u32;
            let under = 255 - u32::from(p[3]);
            for c in 0..4 {
                let gv = if c == 3 {
                    ga
                } else {
                    ((cell[c] + d).max(0.0) as u32).min(ga)
                };
                p[c] = (u32::from(p[c]) + (gv * under + 127) / 255).min(255) as u8;
            }
        }
    }
}

/// The average colour (sRGB) of straight RGBA pixels, averaged in linear light (what the eye takes in from a
/// stretch of page); None when there are none.
pub fn average(rgba: &[u8]) -> Option<[f32; 3]> {
    let px = rgba.as_chunks::<4>().0;
    if px.is_empty() {
        return None;
    }
    let mut sum = [0.0f64; 3];
    for p in px {
        for i in 0..3 {
            sum[i] += f64::from(LINEAR[usize::from(p[i])]);
        }
    }
    let n = px.len() as f64;
    Some(sum.map(|v| to_srgb((v / n) as f32)))
}

/// sRGB bytes to linear light, made once.
static LINEAR: std::sync::LazyLock<[f32; 256]> =
    std::sync::LazyLock::new(|| std::array::from_fn(|i| to_linear(i as f32)));

/// The page's colour `c` with the dim (black at alpha `dim` of 255) over it, blended as the screen blends: what the
/// eye sees under the glow in Dim and Both (the dim is a window under the bar's).
pub fn dimmed(c: [f32; 3], dim: u8, blend: Blend) -> [f32; 3] {
    let k = 1.0 - f32::from(dim) / 255.0;
    match blend {
        Blend::Srgb => c.map(|v| v * k),
        Blend::Linear => c.map(|v| to_srgb(to_linear(v) * k)),
    }
}

/// The colour `t` (0 to 1) of the way from `a` to `b`, eased (a smooth step), for the 200 ms change of the page's
/// colour.
pub fn ease_between(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    let t = t.clamp(0.0, 1.0);
    let e = t * t * (3.0 - 2.0 * t);
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * e)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_glow_is_faint_on_dark_pages_and_stronger_on_light_ones() {
        assert!((luminance([0.0; 3])).abs() < 1e-6);
        assert!((luminance([255.0; 3]) - 1.0).abs() < 1e-5);
        // WCAG's own numbers: #777 is about 0.184.
        assert!((luminance([119.0; 3]) - 0.184).abs() < 0.002);
        assert!((edge_alpha(0.0) - 0.16).abs() < 1e-6);
        assert!((edge_alpha(0.25) - (0.16 + 0.22 * 0.4)).abs() < 1e-6);
        // From L = 0.625 on, the most: 0.38.
        assert!((edge_alpha(0.625) - 0.38).abs() < 1e-6);
        assert!((edge_alpha(1.0) - 0.38).abs() < 1e-6);
        // A page of #121212 (Max's dark page) and one of #f4f4f4.
        assert!((edge_alpha(luminance([18.0; 3])) - 0.161).abs() < 0.002);
        assert!((edge_alpha(luminance([244.0; 3])) - 0.38).abs() < 1e-6);
        // Never weaker on a lighter page.
        let mut last = 0.0;
        for v in 0..=255 {
            let a = edge_alpha(luminance([v as f32; 3]));
            assert!(a >= last);
            last = a;
        }
    }

    #[test]
    fn the_fade_is_flat_at_both_ends_and_falls_all_the_way() {
        assert_eq!(fade(0.0), 1.0);
        assert_eq!(fade(1.0), 0.0);
        assert_eq!(fade(-1.0), 1.0);
        assert!((fade(0.01) - 1.0).abs() < 1e-3);
        assert!(fade(0.99) < 1e-5);
        let mut last = 1.0;
        for i in 1..=100 {
            let f = fade(i as f32 / 100.0);
            assert!(f < last);
            last = f;
        }
    }

    /// The stops here are the ring's own: read out of quick.slint, so a change there fails here.
    #[test]
    fn the_colours_are_the_rings_top_edge() {
        let slint = include_str!("../ui/quick.slint");
        let hex = |c: [u8; 3]| format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2]);
        let tops: Vec<&str> = slint.lines().filter(|l| l.contains("top: true")).collect();
        assert_eq!(tops.len(), 3, "the ring's top edge is three runs");
        for (i, l) in tops.iter().enumerate() {
            let (from, a) = TOP_STOPS[i];
            let (to, b) = TOP_STOPS[i + 1];
            let want = format!(
                "from: {from}, to: {to}, a: {}, b: {}, top: true",
                hex(a),
                hex(b)
            );
            assert!(l.contains(&want), "{l} is not {want}");
        }
        assert!(slint.contains(&format!("out property <color> left: {};", hex(LEFT_END))));
        assert!(slint.contains(&format!("out property <color> right: {};", hex(RIGHT_END))));
        // Along a pill 560 wide: orange at the left, green, blue, violet at the right.
        let at = |x: f32| ring_colour(x, 560.0, 26.0).map(|v| v.round() as u8);
        assert_eq!(at(0.0), LEFT_END);
        assert_eq!(at(26.0), TOP_STOPS[0].1);
        assert_eq!(at(26.0 + 508.0 * 0.36), TOP_STOPS[1].1);
        assert_eq!(at(26.0 + 508.0 * 0.7), TOP_STOPS[2].1);
        assert_eq!(at(534.0), TOP_STOPS[3].1);
        assert_eq!(at(560.0), RIGHT_END);
        assert_eq!(at(-10.0), LEFT_END);
        assert_eq!(at(600.0), RIGHT_END);
    }

    /// On a linear screen the solved pixel, blended as the compositor does, is what the design's sRGB blend gives.
    #[test]
    fn a_solved_pixel_looks_as_designed_on_both_kinds_of_screen() {
        for bg in [
            [18.0; 3],
            [244.0; 3],
            [20.0, 133.0, 122.0],
            [138.0, 69.0, 96.0],
        ] {
            for (i, &(_, tint)) in TOP_STOPS.iter().enumerate() {
                let tint = tint.map(f32::from);
                let a = edge_alpha(luminance(bg)) * (1.0 - i as f32 * 0.2);
                let design: [f32; 3] = std::array::from_fn(|c| bg[c] + a * (tint[c] - bg[c]));
                for blend in [Blend::Srgb, Blend::Linear] {
                    let (col, alpha) = solve(tint, a, bg, blend);
                    let px = [
                        (col[2] * alpha).round() as u8,
                        (col[1] * alpha).round() as u8,
                        (col[0] * alpha).round() as u8,
                        (255.0 * alpha).round() as u8,
                    ];
                    let seen = dwm_over(px, bg, blend);
                    for c in 0..3 {
                        assert!(
                            (seen[c] - design[c]).abs() <= 2.5,
                            "{blend:?} over {bg:?}: {seen:?}, the design {design:?}"
                        );
                    }
                }
            }
        }
    }

    /// The colour table is made again only when it must: on a plain screen never for a new page colour (the solve
    /// does not use it), on a linear one once per new colour.
    #[test]
    fn the_colour_table_is_made_only_when_it_must() {
        let mut g = Glow {
            pill: [10.0, 10.0, 400.0, 60.0],
            ring_w: 400.0,
            scale: 1.0,
            opacity: 1.0,
            page: [18.0; 3],
            edge_page: [18.0; 3],
            blend: Blend::Srgb,
        };
        let mut t = Table::default();
        t.make(&g);
        g.page = [244.0; 3];
        t.make(&g);
        assert_eq!(t.builds, 1);
        g.blend = Blend::Linear;
        t.make(&g);
        t.make(&g);
        assert_eq!(t.builds, 2);
        // An ease moves only the strength's colour: no new table.
        g.edge_page = [100.0; 3];
        t.make(&g);
        assert_eq!(t.builds, 2);
        g.page = [18.0; 3];
        t.make(&g);
        assert_eq!(t.builds, 3);
    }

    #[test]
    fn the_average_is_taken_in_linear_light() {
        assert_eq!(average(&[]), None);
        let black_white = [0, 0, 0, 255, 255, 255, 255, 255];
        let a = average(&black_white).expect("two pixels");
        // Half the light of white: about 188 in sRGB, not 128.
        assert!((a[0] - 187.5).abs() < 1.0, "{a:?}");
        let one = average(&[20, 133, 122, 255]).expect("one pixel");
        assert!((one[1] - 133.0).abs() < 0.01);
        assert_eq!(dimmed([200.0; 3], 0, Blend::Srgb), [200.0; 3]);
        assert!((dimmed([200.0; 3], 102, Blend::Srgb)[0] - 120.0).abs() < 1e-3);
        // In linear light a 40 % black takes less off.
        assert!(dimmed([200.0; 3], 102, Blend::Linear)[0] > 150.0);
        assert_eq!(ease_between([0.0; 3], [100.0; 3], 0.0), [0.0; 3]);
        assert_eq!(ease_between([0.0; 3], [100.0; 3], 1.0), [100.0; 3]);
        assert!((ease_between([0.0; 3], [100.0; 3], 0.5)[0] - 50.0).abs() < 1e-4);
    }
}
