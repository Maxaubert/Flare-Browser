//! The page's still, blurred, for the Blur and Both backgrounds of the centered bars (`docs/quick-message.md` section
//! 2.2, `backdrop_prefs.rs`).
//!
//! The software renderer draws no blur, so the still's own pixels are blurred here: made 4 times smaller (each
//! pixel the mean of its 4 x 4 block), three box blur passes across and down (close to a Gaussian), then made full
//! size again (bilinear). The work runs on a thread of its own ([`spawn`]): a still of a 4K page is 8 M pixels. The
//! window keeps one blurred still (by the still's count) and gives the same pixels to the still's cover and to the
//! window's image, so nothing changes when the cover goes.

use crate::png_image::{self, Rgba};
use crate::split_glue::StillSrc;

/// The factor the still is made smaller by before the blur.
pub const SCALE: usize = 4;
/// The box's reach on each side, in pixels of the small picture.
pub const RADIUS: usize = 2;
/// Box blur passes (three come close to a Gaussian: sigma about 2.4 small pixels, 10 device pixels).
pub const PASSES: usize = 3;

/// `px` (RGBA, rows top down, `w` x `h`) blurred, the same size, every pixel opaque. None when the size does not
/// match the bytes.
pub fn blur_rgba(px: &[u8], w: usize, h: usize) -> Option<Vec<u8>> {
    if w == 0 || h == 0 || px.len() != w.checked_mul(h)?.checked_mul(4)? {
        return None;
    }
    let (sw, sh) = (w.div_ceil(SCALE), h.div_ceil(SCALE));
    let mut small = shrink(px, w, h, sw, sh);
    let mut tmp = vec![0f32; small.len()];
    for _ in 0..PASSES {
        box_pass(&small, &mut tmp, sw, sh, RADIUS, true);
        box_pass(&tmp, &mut small, sw, sh, RADIUS, false);
    }
    Some(grow(&small, sw, sh, w, h))
}

/// The mean colour of each `SCALE` x `SCALE` block (the blocks at the right and bottom edges may be smaller), RGB.
fn shrink(px: &[u8], w: usize, h: usize, sw: usize, sh: usize) -> Vec<f32> {
    let mut sum = vec![0u32; sw * sh * 3];
    let mut count = vec![0u32; sw * sh];
    for y in 0..h {
        let row = &px[y * w * 4..(y + 1) * w * 4];
        let base = (y / SCALE) * sw;
        for (x, p) in row.as_chunks::<4>().0.iter().enumerate() {
            let i = base + x / SCALE;
            sum[i * 3] += u32::from(p[0]);
            sum[i * 3 + 1] += u32::from(p[1]);
            sum[i * 3 + 2] += u32::from(p[2]);
            count[i] += 1;
        }
    }
    sum.iter()
        .enumerate()
        .map(|(j, &s)| s as f32 / count[j / 3].max(1) as f32)
        .collect()
}

/// One box blur pass over the RGB picture `src` into `dst`, along the rows (`across`) or the columns. The edges are
/// held (a pixel past the edge is the edge's).
fn box_pass(src: &[f32], dst: &mut [f32], w: usize, h: usize, r: usize, across: bool) {
    let (lines, len) = if across { (h, w) } else { (w, h) };
    let at = |line: usize, i: usize| {
        if across {
            (line * w + i) * 3
        } else {
            (i * w + line) * 3
        }
    };
    let n = (2 * r + 1) as f32;
    let last = len - 1;
    for line in 0..lines {
        for c in 0..3 {
            let v = |i: isize| src[at(line, i.clamp(0, last as isize) as usize) + c];
            let mut sum: f32 = (-(r as isize)..=r as isize).map(v).sum();
            for i in 0..len {
                dst[at(line, i) + c] = sum / n;
                let i = i as isize;
                sum += v(i + r as isize + 1) - v(i - r as isize);
            }
        }
    }
}

/// The small RGB picture made `w` x `h` again (bilinear, pixel centres lined up), as opaque RGBA bytes.
fn grow(small: &[f32], sw: usize, sh: usize, w: usize, h: usize) -> Vec<u8> {
    // Where each output column and row falls in the small picture: the two neighbours and the weight of the second.
    let taps = |n: usize, sn: usize| -> Vec<(usize, usize, f32)> {
        (0..n)
            .map(|i| {
                let u = ((i as f32 + 0.5) / SCALE as f32 - 0.5).clamp(0.0, (sn - 1) as f32);
                let i0 = u.floor() as usize;
                let i1 = (i0 + 1).min(sn - 1);
                (i0, i1, u - i0 as f32)
            })
            .collect()
    };
    let xs = taps(w, sw);
    let ys = taps(h, sh);
    let mut out = vec![0u8; w * h * 4];
    for (y, &(y0, y1, fy)) in ys.iter().enumerate() {
        let (r0, r1) = (y0 * sw, y1 * sw);
        let row = &mut out[y * w * 4..(y + 1) * w * 4];
        for (p, &(x0, x1, fx)) in row.as_chunks_mut::<4>().0.iter_mut().zip(&xs) {
            for c in 0..3 {
                let top = small[(r0 + x0) * 3 + c] * (1.0 - fx) + small[(r0 + x1) * 3 + c] * fx;
                let bottom = small[(r1 + x0) * 3 + c] * (1.0 - fx) + small[(r1 + x1) * 3 + c] * fx;
                p[c] = (top * (1.0 - fy) + bottom * fy).round().clamp(0.0, 255.0) as u8;
            }
            p[3] = 255;
        }
    }
    out
}

/// The still's PNG decoded (at most `max_pixels`) and blurred, as the window shows it.
pub fn blur(img: Rgba) -> Option<Rgba> {
    let (w, h) = (
        usize::try_from(img.width).ok()?,
        usize::try_from(img.height).ok()?,
    );
    let pixels = blur_rgba(&img.pixels, w, h)?;
    Some(Rgba {
        width: img.width,
        height: img.height,
        pixels,
    })
}

/// Blurs the still `generation` on a thread of its own; `done` gets the generation and the picture (None
/// when it could not be decoded) on that thread. False when the thread could not start (`done` is not called).
pub fn spawn(
    generation: u64,
    src: StillSrc,
    done: impl FnOnce(u64, Option<Rgba>) + Send + 'static,
) -> bool {
    std::thread::Builder::new()
        .name("fb-still-blur".into())
        .spawn(move || {
            let t0 = std::time::Instant::now();
            let img = src.decode(png_image::STILL_MAX_PIXELS).and_then(blur);
            log::debug!("the still blurred in {} ms", t0.elapsed().as_millis());
            done(generation, img);
        })
        .inspect_err(|e| log::warn!("the still's blur: no thread: {e}"))
        .is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(w: usize, h: usize, rgb: [u8; 3]) -> Vec<u8> {
        (0..w * h)
            .flat_map(|_| [rgb[0], rgb[1], rgb[2], 200])
            .collect()
    }

    #[test]
    fn a_flat_picture_stays_flat_and_opaque() {
        let out = blur_rgba(&solid(37, 21, [10, 120, 250]), 37, 21).unwrap();
        assert_eq!(out.len(), 37 * 21 * 4);
        for p in out.as_chunks::<4>().0.iter() {
            assert_eq!(*p, [10, 120, 250, 255]);
        }
    }

    #[test]
    fn a_sharp_edge_becomes_a_soft_one() {
        // Black on the left half, white on the right.
        let (w, h) = (64, 8);
        let px: Vec<u8> = (0..w * h)
            .flat_map(|i| {
                let v = if i % w < w / 2 { 0 } else { 255 };
                [v, v, v, 255]
            })
            .collect();
        let out = blur_rgba(&px, w, h).unwrap();
        let row: Vec<u8> = out[..w * 4]
            .as_chunks::<4>()
            .0
            .iter()
            .map(|p| p[0])
            .collect();
        // The far ends keep their colour, the middle is grey, and the ramp only climbs.
        assert!(row[0] < 8, "{row:?}");
        assert!(row[w - 1] > 247, "{row:?}");
        let mid = row[w / 2];
        assert!((64..=192).contains(&mid), "{row:?}");
        assert!(row.windows(2).all(|p| p[0] <= p[1]), "{row:?}");
        // Wider than one pixel: several greys between black and white.
        let greys = row.iter().filter(|&&v| (16..240).contains(&v)).count();
        assert!(greys >= 8, "{row:?}");
        // Every row the same (the picture is the same down the rows).
        for y in 1..h {
            assert_eq!(&out[y * w * 4..(y + 1) * w * 4], &out[..w * 4]);
        }
    }

    #[test]
    fn a_bright_spot_spreads_and_keeps_its_light() {
        // A white 4 x 4 square on black, in the middle.
        let (w, h) = (48, 48);
        let mut px = solid(w, h, [0, 0, 0]);
        for y in 24..28 {
            for x in 24..28 {
                let at = (y * w + x) * 4;
                px[at..at + 3].copy_from_slice(&[255, 255, 255]);
            }
        }
        let out = blur_rgba(&px, w, h).unwrap();
        let lit = out.as_chunks::<4>().0.iter().filter(|p| p[0] > 0).count();
        assert!(lit > 100, "spread over {lit} pixels");
        let peak = out.as_chunks::<4>().0.iter().map(|p| p[0]).max().unwrap();
        assert!(peak < 128, "the peak is lower: {peak}");
        // About the same light in all (16 pixels of 255; rounding loses a little).
        let total: u32 = out.as_chunks::<4>().0.iter().map(|p| u32::from(p[0])).sum();
        assert!((3200..=4800).contains(&total), "{total}");
    }

    #[test]
    fn small_and_odd_sizes_work_and_bad_sizes_do_not() {
        for (w, h) in [(1, 1), (3, 5), (4, 4), (5, 1), (9, 13)] {
            let out = blur_rgba(&solid(w, h, [1, 2, 3]), w, h).unwrap();
            assert_eq!(out.len(), w * h * 4, "{w} x {h}");
            assert!(out.as_chunks::<4>().0.iter().all(|p| *p == [1, 2, 3, 255]));
        }
        assert_eq!(blur_rgba(&[], 0, 0), None);
        assert_eq!(blur_rgba(&[0; 12], 2, 2), None);
    }

    #[test]
    fn a_png_round_trips_through_the_blur() {
        let img = Rgba {
            width: 12,
            height: 6,
            pixels: solid(12, 6, [40, 50, 60]),
        };
        let png = png_image::encode_png(&img).unwrap();
        let out = blur(png_image::decode_png(&png, png_image::STILL_MAX_PIXELS).unwrap()).unwrap();
        assert_eq!((out.width, out.height), (12, 6));
        assert_eq!(&out.pixels[..4], &[40, 50, 60, 255]);
        assert!(StillSrc::One(b"not a png".to_vec()).decode(1000).is_none());
    }

    #[test]
    fn the_worker_hands_back_its_generation() {
        let img = Rgba {
            width: 8,
            height: 8,
            pixels: solid(8, 8, [9, 9, 9]),
        };
        let png = png_image::encode_png(&img).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        assert!(spawn(7, StillSrc::One(png), move |g, img| {
            let _ = tx.send((g, img.map(|i| i.pixels[0])));
        }));
        let got = rx.recv_timeout(std::time::Duration::from_secs(10)).unwrap();
        assert_eq!(got, (7, Some(9)));
    }
}
