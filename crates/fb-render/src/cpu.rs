//! The software painter: paints a [`Scene`] into an RGBA byte buffer on the CPU.

use crate::blend::{blend_mask, blend_premul};
use crate::color::Rgba;
use crate::glyph::{GlyphKind, GlyphSource};
use crate::scene::{GlyphDraw, RectFill, Scene};

/// A row-major RGBA image with no row padding.
#[derive(Clone, Debug, PartialEq)]
pub struct RgbaImage {
    pub width: u32,
    pub height: u32,
    /// `width * height * 4` bytes, RGBA per pixel.
    pub data: Vec<u8>,
}

impl RgbaImage {
    /// A transparent black image of `width` x `height`.
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            data: vec![0; width as usize * height as usize * 4],
        }
    }

    /// The pixel at (`x`, `y`) as RGBA bytes. Panics when outside the image.
    pub fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
        let i = (y as usize * self.width as usize + x as usize) * 4;
        [
            self.data[i],
            self.data[i + 1],
            self.data[i + 2],
            self.data[i + 3],
        ]
    }
}

/// Paints `scene` into `out` (resized to scene.width x scene.height if different). Clips to the image.
pub fn paint_scene(scene: &Scene, glyphs: &mut dyn GlyphSource, out: &mut RgbaImage) {
    if out.width != scene.width || out.height != scene.height {
        *out = RgbaImage::new(scene.width, scene.height);
    }
    paint_rows(scene, glyphs, out, (0, scene.height));
}

/// The height of the strips [`repaint_scene`] compares: much less than a text row, so a changed row paints little
/// more than itself.
const BAND: u32 = 8;

/// What one strip of a scene is made of, each list in painting order.
#[derive(Default, PartialEq)]
struct Band<'a> {
    rects: Vec<&'a RectFill>,
    glyphs: Vec<&'a GlyphDraw>,
    overlays: Vec<&'a RectFill>,
}

/// Paints `next` into `out`, which holds the picture of `prev`: only the rows of pixels where the two differ are
/// painted again (audit 2026-12-13, 14: one changed line cost the whole panel). Returns those rows as (from, to)
/// spans. The result is byte for byte what [`paint_scene`] gives.
///
/// The glyphs of `prev` must still be what `glyphs` gives for their keys: after a change of font or scale, or when
/// a fallback font arrives, use [`paint_scene`].
pub fn repaint_scene(
    prev: &Scene,
    next: &Scene,
    glyphs: &mut dyn GlyphSource,
    out: &mut RgbaImage,
) -> Vec<(u32, u32)> {
    let same_frame = prev.width == next.width
        && prev.height == next.height
        && prev.clear == next.clear
        && out.width == next.width
        && out.height == next.height;
    if !same_frame {
        paint_scene(next, glyphs, out);
        return vec![(0, next.height)];
    }
    let old = bands(prev, glyphs);
    let new = bands(next, glyphs);
    let mut spans: Vec<(u32, u32)> = Vec::new();
    let mut y = 0;
    for (a, b) in old.iter().zip(&new) {
        let to = (y + BAND).min(next.height);
        if a != b {
            match spans.last_mut() {
                Some(last) if last.1 == y => last.1 = to,
                _ => spans.push((y, to)),
            }
        }
        y = to;
    }
    for span in &spans {
        paint_rows(next, glyphs, out, *span);
    }
    spans
}

/// `scene`'s primitives by the strips they reach.
fn bands<'a>(scene: &'a Scene, glyphs: &mut dyn GlyphSource) -> Vec<Band<'a>> {
    let mut out: Vec<Band<'a>> = Vec::new();
    out.resize_with(scene.height.div_ceil(BAND) as usize, Band::default);
    let height = i64::from(scene.height);
    let reach = |top: i64, h: u32| {
        let (from, to) = (top.max(0), (top + i64::from(h)).min(height));
        if from < to {
            (from / i64::from(BAND)) as usize..((to - 1) / i64::from(BAND)) as usize + 1
        } else {
            0..0
        }
    };
    for r in &scene.rects {
        for i in reach(i64::from(r.y), r.h) {
            out[i].rects.push(r);
        }
    }
    for d in &scene.glyphs {
        let Some((top, h)) = glyphs
            .glyph(&d.key)
            .map(|b| (i64::from(d.baseline_y) - i64::from(b.top), b.height))
        else {
            continue;
        };
        for i in reach(top, h) {
            out[i].glyphs.push(d);
        }
    }
    for r in &scene.overlays {
        for i in reach(i64::from(r.y), r.h) {
            out[i].overlays.push(r);
        }
    }
    out
}

/// Paints the rows `from..to` of `scene` into `out`, which has the scene's size.
fn paint_rows(
    scene: &Scene,
    glyphs: &mut dyn GlyphSource,
    out: &mut RgbaImage,
    (from, to): (u32, u32),
) {
    fill_all(out, scene.clear, (from, to));
    for rect in &scene.rects {
        fill_rect(out, rect, (from, to));
    }
    for draw in &scene.glyphs {
        let Some(bitmap) = glyphs.glyph(&draw.key) else {
            continue;
        };
        let origin_x = i64::from(draw.pen_x) + i64::from(bitmap.left);
        let origin_y = i64::from(draw.baseline_y) - i64::from(bitmap.top);
        let w = bitmap.width as usize;
        // Only the bitmap's rows inside `from..to`.
        let first = (i64::from(from) - origin_y).clamp(0, i64::from(bitmap.height)) as usize;
        let last = (i64::from(to) - origin_y).clamp(0, i64::from(bitmap.height)) as usize;
        for j in first..last {
            for i in 0..w {
                let x = origin_x + i as i64;
                let y = origin_y + j as i64;
                if !in_bounds(out, x, y) {
                    continue;
                }
                let idx = pixel_index(out, x, y);
                let dst = [
                    out.data[idx],
                    out.data[idx + 1],
                    out.data[idx + 2],
                    out.data[idx + 3],
                ];
                let px = match bitmap.kind {
                    GlyphKind::Mask => {
                        let cov = bitmap.data[j * w + i];
                        blend_mask(dst, draw.color, cov)
                    }
                    GlyphKind::Color => {
                        let s = (j * w + i) * 4;
                        let src = [
                            bitmap.data[s],
                            bitmap.data[s + 1],
                            bitmap.data[s + 2],
                            bitmap.data[s + 3],
                        ];
                        blend_premul(dst, src)
                    }
                };
                out.data[idx..idx + 4].copy_from_slice(&px);
            }
        }
    }
    for overlay in &scene.overlays {
        fill_rect(out, overlay, (from, to));
    }
}

/// Fills the rows `from..to`.
fn fill_all(out: &mut RgbaImage, color: Rgba, (from, to): (u32, u32)) {
    let px = [color.r, color.g, color.b, color.a];
    let row = out.width as usize * 4;
    let part = &mut out.data[from as usize * row..to as usize * row];
    for chunk in part.as_chunks_mut::<4>().0 {
        *chunk = px;
    }
}

/// Writes a solid rectangle, clipped to the image and to the rows `from..to`.
fn fill_rect(out: &mut RgbaImage, rect: &RectFill, (from, to): (u32, u32)) {
    let px = [rect.color.r, rect.color.g, rect.color.b, rect.color.a];
    let x0 = i64::from(rect.x).max(0);
    let y0 = i64::from(rect.y).max(i64::from(from));
    let x1 = (i64::from(rect.x) + i64::from(rect.w)).min(i64::from(out.width));
    let y1 = (i64::from(rect.y) + i64::from(rect.h)).min(i64::from(to));
    for y in y0..y1 {
        for x in x0..x1 {
            let idx = pixel_index(out, x, y);
            out.data[idx..idx + 4].copy_from_slice(&px);
        }
    }
}

fn in_bounds(out: &RgbaImage, x: i64, y: i64) -> bool {
    x >= 0 && y >= 0 && x < i64::from(out.width) && y < i64::from(out.height)
}

fn pixel_index(out: &RgbaImage, x: i64, y: i64) -> usize {
    (y as usize * out.width as usize + x as usize) * 4
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::Palette;
    use crate::glyph::{FakeGlyphs, GlyphKey};

    const WHITE: Rgba = Rgba::rgb(255, 255, 255);
    const RED: Rgba = Rgba::rgb(255, 0, 0);

    fn empty_scene(w: u32, h: u32, clear: Rgba) -> Scene {
        Scene {
            width: w,
            height: h,
            clear,
            rects: vec![],
            glyphs: vec![],
            overlays: vec![],
        }
    }

    fn glyph(text: &str, pen_x: i32, baseline_y: i32, color: Rgba) -> GlyphDraw {
        GlyphDraw {
            key: GlyphKey {
                text: text.to_string(),
                bold: false,
                italic: false,
            },
            pen_x,
            baseline_y,
            color,
        }
    }

    fn rect(x: i32, y: i32, w: u32, h: u32, color: Rgba) -> RectFill {
        RectFill { x, y, w, h, color }
    }

    #[test]
    fn clear_fills_everything() {
        let p = Palette::pt_default();
        let scene = empty_scene(10, 10, p.bg);
        let mut out = RgbaImage::new(0, 0);
        paint_scene(&scene, &mut FakeGlyphs::new(4, 6), &mut out);
        assert_eq!(out.width, 10);
        assert_eq!(out.height, 10);
        for y in 0..10 {
            for x in 0..10 {
                assert_eq!(out.pixel(x, y), [0x17, 0x17, 0x17, 255]);
            }
        }
    }

    #[test]
    fn rect_is_exact() {
        let p = Palette::pt_default();
        let mut scene = empty_scene(10, 10, p.bg);
        scene.rects.push(rect(2, 3, 4, 5, RED));
        let mut out = RgbaImage::new(10, 10);
        paint_scene(&scene, &mut FakeGlyphs::new(4, 6), &mut out);
        assert_eq!(out.pixel(2, 3), [255, 0, 0, 255]);
        assert_eq!(out.pixel(5, 7), [255, 0, 0, 255]);
        assert_eq!(out.pixel(6, 7), [0x17, 0x17, 0x17, 255]);
        assert_eq!(out.pixel(1, 3), [0x17, 0x17, 0x17, 255]);
    }

    #[test]
    fn mask_glyph_lands_at_pen_minus_top() {
        let p = Palette::pt_default();
        let mut scene = empty_scene(20, 20, p.bg);
        scene.glyphs.push(glyph("A", 4, 16, WHITE));
        let mut out = RgbaImage::new(20, 20);
        paint_scene(&scene, &mut FakeGlyphs::new(4, 6), &mut out);
        assert_eq!(out.pixel(4, 10), [255, 255, 255, 255]);
        assert_eq!(out.pixel(4, 9), [0x17, 0x17, 0x17, 255]);
        assert_eq!(out.pixel(8, 10), [0x17, 0x17, 0x17, 255]);
    }

    #[test]
    fn color_glyph_blends_premultiplied() {
        let p = Palette::pt_default();
        let mut scene = empty_scene(10, 10, p.bg);
        scene.glyphs.push(glyph("😀", 0, 2, WHITE));
        let mut out = RgbaImage::new(10, 10);
        paint_scene(&scene, &mut FakeGlyphs::new(4, 6), &mut out);
        let expected = crate::blend::blend_premul([0x17, 0x17, 0x17, 255], [128, 0, 0, 128]);
        assert_eq!(out.pixel(0, 0), expected);
    }

    #[test]
    fn clips_negative_and_overflow() {
        let p = Palette::pt_default();
        let mut scene = empty_scene(10, 10, p.bg);
        scene.glyphs.push(glyph("A", -2, -2, WHITE));
        scene.glyphs.push(glyph("A", 9, 9, WHITE));
        scene.rects.push(rect(8, 8, 10, 10, RED));
        scene.rects.push(rect(-5, -5, 7, 7, RED));
        let mut out = RgbaImage::new(10, 10);
        paint_scene(&scene, &mut FakeGlyphs::new(4, 6), &mut out);
        assert_eq!(out.pixel(9, 9), [255, 0, 0, 255]);
        assert_eq!(out.pixel(1, 1), [255, 0, 0, 255]);
    }

    #[test]
    fn overlay_after_glyph() {
        let p = Palette::pt_default();
        let mut scene = empty_scene(10, 10, p.bg);
        scene.glyphs.push(glyph("A", 0, 6, WHITE));
        scene.overlays.push(rect(0, 0, 4, 6, RED));
        let mut out = RgbaImage::new(10, 10);
        paint_scene(&scene, &mut FakeGlyphs::new(4, 6), &mut out);
        assert_eq!(out.pixel(0, 0), [255, 0, 0, 255]);
    }

    /// Half-coverage mask glyphs, to see how text lands on a transparent ground.
    struct HalfGlyphs {
        inner: FakeGlyphs,
        last: Option<crate::glyph::GlyphBitmap>,
    }

    impl GlyphSource for HalfGlyphs {
        fn glyph(&mut self, key: &GlyphKey) -> Option<&crate::glyph::GlyphBitmap> {
            let mut g = self.inner.glyph(key)?.clone();
            g.data.iter_mut().for_each(|c| *c = 128);
            self.last = Some(g);
            self.last.as_ref()
        }
        fn font_units(&self) -> crate::metrics::FontUnits {
            self.inner.font_units()
        }
        fn set_scale(&mut self, scale: f32) {
            self.inner.set_scale(scale);
        }
    }

    fn transparent_scene(w: u32, h: u32) -> Scene {
        let clear = Rgba {
            r: 0,
            g: 0,
            b: 0,
            a: 0,
        };
        empty_scene(w, h, clear)
    }

    #[test]
    fn text_over_a_transparent_ground_is_premultiplied() {
        let mut scene = transparent_scene(20, 20);
        scene.glyphs.push(glyph("A", 4, 16, WHITE));
        let mut half = HalfGlyphs {
            inner: FakeGlyphs::new(4, 6),
            last: None,
        };
        let mut out = RgbaImage::new(20, 20);
        paint_scene(&scene, &mut half, &mut out);
        let expected = blend_mask([0, 0, 0, 0], WHITE, 128);
        assert_eq!(expected, [128, 128, 128, 128]);
        assert_eq!(out.pixel(4, 10), expected);

        // Coloured text: the colour is fg scaled by coverage, the alpha is the coverage.
        let mut scene = transparent_scene(20, 20);
        scene.glyphs.push(glyph("A", 4, 16, RED));
        paint_scene(&scene, &mut half, &mut out);
        assert_eq!(out.pixel(4, 10), blend_mask([0, 0, 0, 0], RED, 128));
        assert_eq!(out.pixel(4, 10)[3], 128);
    }

    #[test]
    fn a_default_cell_stays_alpha_zero() {
        let mut scene = transparent_scene(10, 10);
        scene.glyphs.push(glyph("A", 0, 6, WHITE));
        let mut out = RgbaImage::new(10, 10);
        paint_scene(&scene, &mut FakeGlyphs::new(4, 6), &mut out);
        assert_eq!(out.pixel(9, 9), [0, 0, 0, 0]);
        assert_eq!(out.pixel(0, 9), [0, 0, 0, 0]);
    }

    /// Audit 2026-12-13, 14: a repaint of what changed gives byte for byte the full paint, over random edits:
    /// rects and glyphs that come, go and move, reach into a neighbour row or off the image, overlap each other,
    /// colour glyphs and overlays.
    #[test]
    fn a_damaged_repaint_equals_a_full_paint() {
        let mut seed = 0x2026_1213_u64;
        let mut rand = move |n: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % n
        };
        let colour = |n: u64| Rgba::rgb((n * 40) as u8, (n * 17) as u8, (255 - n * 30) as u8);
        let (w, h) = (60_u32, 101_u32);
        let mut glyphs = HalfGlyphs {
            inner: FakeGlyphs::new(5, 13),
            last: None,
        };
        let mut prev = empty_scene(w, h, Palette::pt_default().bg);
        let mut out = RgbaImage::new(0, 0);
        paint_scene(&prev, &mut glyphs, &mut out);
        let mut partial = 0;
        for step in 0..600 {
            let mut next = prev.clone();
            for _ in 0..1 + rand(3) {
                let at = (rand(70) as i32 - 5, rand(120) as i32 - 10);
                let ink = colour(rand(6));
                match rand(9) {
                    0 => next
                        .rects
                        .push(rect(at.0, at.1, rand(20) as u32, rand(20) as u32, ink)),
                    1 => next.glyphs.push(glyph("A", at.0, at.1, ink)),
                    2 => next.glyphs.push(glyph("\u{1F600}", at.0, at.1, ink)),
                    3 => next
                        .overlays
                        .push(rect(at.0, at.1, rand(20) as u32, rand(4) as u32, ink)),
                    4 if !next.rects.is_empty() => {
                        let i = rand(next.rects.len() as u64) as usize;
                        next.rects.remove(i);
                    }
                    5 if !next.glyphs.is_empty() => {
                        let i = rand(next.glyphs.len() as u64) as usize;
                        next.glyphs.remove(i);
                    }
                    6 if !next.glyphs.is_empty() => {
                        let i = rand(next.glyphs.len() as u64) as usize;
                        next.glyphs[i].color = ink;
                    }
                    7 if next.glyphs.len() > 1 => {
                        let i = rand(next.glyphs.len() as u64 - 1) as usize;
                        next.glyphs.swap(i, i + 1);
                    }
                    8 if !next.overlays.is_empty() => {
                        next.overlays.remove(0);
                    }
                    _ => {}
                }
            }
            if step % 97 == 96 {
                next.rects.clear();
                next.glyphs.clear();
                next.overlays.clear();
            }
            let spans = repaint_scene(&prev, &next, &mut glyphs, &mut out);
            let painted: u32 = spans.iter().map(|s| s.1 - s.0).sum();
            partial += usize::from(painted < h);
            let mut full = RgbaImage::new(0, 0);
            paint_scene(&next, &mut glyphs, &mut full);
            assert!(out == full, "step {step}: {spans:?}");
            prev = next;
        }
        assert!(partial > 500, "most repaints are partial ({partial})");
        assert!(repaint_scene(&prev, &prev.clone(), &mut glyphs, &mut out).is_empty());
        let other = empty_scene(w + 1, h, prev.clear);
        assert_eq!(
            repaint_scene(&prev, &other, &mut glyphs, &mut out),
            [(0, h)],
            "another size paints it all"
        );
    }
}
