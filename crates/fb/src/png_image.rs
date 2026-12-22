//! PNG bytes from the engine (a page's icon, a still of a page) as RGBA pixels the window can draw. Pure and
//! tested; the glue wraps the pixels in a Slint image.

/// An RGBA image: 4 bytes a pixel, rows top to bottom.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rgba {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

/// The most pixels a still may have (a still of a large window on a 4K screen fits well).
pub const STILL_MAX_PIXELS: u64 = 64 * 1024 * 1024 / 4;
/// The most pixels a page's icon may have (256 by 256; a page's icon is drawn at 16 px).
pub const ICON_MAX_PIXELS: u64 = 256 * 256;

/// Decodes a PNG of any colour type to 8-bit RGBA. None for bytes that are not a whole PNG, or one with
/// more than `max_pixels` pixels. The size is read from the header before anything is allocated, so a
/// small file that claims a huge image costs nothing.
pub fn decode_png(bytes: &[u8], max_pixels: u64) -> Option<Rgba> {
    let mut dec = png::Decoder::new_with_limits(
        std::io::Cursor::new(bytes),
        png::Limits {
            bytes: 128 * 1024 * 1024,
        },
    );
    dec.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = dec.read_info().ok()?;
    let fits = |w: u32, h: u32| w > 0 && h > 0 && u64::from(w) * u64::from(h) <= max_pixels;
    if !fits(reader.info().width, reader.info().height) {
        return None;
    }
    let mut buf = vec![0u8; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buf).ok()?;
    let (w, h) = (info.width, info.height);
    if !fits(w, h) {
        return None;
    }
    let n = (w as usize) * (h as usize);
    let src = &buf[..info.buffer_size()];
    let pixels: Vec<u8> = match info.color_type {
        png::ColorType::Rgba => src.get(..n * 4)?.to_vec(),
        png::ColorType::Rgb => src
            .get(..n * 3)?
            .as_chunks::<3>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[1], p[2], 255])
            .collect(),
        png::ColorType::GrayscaleAlpha => src
            .get(..n * 2)?
            .as_chunks::<2>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[0], p[0], p[1]])
            .collect(),
        png::ColorType::Grayscale => src.get(..n)?.iter().flat_map(|&g| [g, g, g, 255]).collect(),
        // EXPAND turns a palette into RGB or RGBA; a palette here would be a decoder change.
        png::ColorType::Indexed => return None,
    };
    Some(Rgba {
        width: w,
        height: h,
        pixels,
    })
}

/// Encodes RGBA pixels (4 bytes a pixel, rows top to bottom) as a PNG. None when the pixels do not fill the size.
pub fn encode_png(img: &Rgba) -> Option<Vec<u8>> {
    encode(img, png::Compression::default())
}

/// [`encode_png`] made for speed both ways: a picture kept in memory and read again in a hurry.
pub fn encode_png_fast(img: &Rgba) -> Option<Vec<u8>> {
    encode(img, png::Compression::Fast)
}

fn encode(img: &Rgba, how: png::Compression) -> Option<Vec<u8>> {
    let n = (img.width as usize).checked_mul(img.height as usize)?;
    if img.width == 0 || img.height == 0 || img.pixels.len() != n.checked_mul(4)? {
        return None;
    }
    let mut out = Vec::new();
    {
        let mut e = png::Encoder::new(&mut out, img.width, img.height);
        e.set_color(png::ColorType::Rgba);
        e.set_depth(png::BitDepth::Eight);
        e.set_compression(how);
        let mut w = e.write_header().ok()?;
        w.write_image_data(&img.pixels).ok()?;
    }
    Some(out)
}

/// `img` made exactly `side` pixels on its longer side (its shape kept), up or down, smoothly: the window's renderer
/// takes the nearest pixel of a scaled image, so an icon is handed to it at the size it is drawn. A new pixel is the
/// average of the old ones under it, by the area of each and its alpha; scaled up, of the old ones around its middle.
pub fn fit(img: Rgba, side: u32) -> Rgba {
    let (w, h) = (img.width, img.height);
    let longer = w.max(h);
    if side == 0
        || longer == side
        || w == 0
        || h == 0
        || img.pixels.len() != w as usize * h as usize * 4
    {
        return img;
    }
    let scaled = |v: u32| {
        u32::try_from((u64::from(v) * u64::from(side) + u64::from(longer) / 2) / u64::from(longer))
            .unwrap_or(side)
            .max(1)
    };
    let (nw, nh) = (scaled(w), scaled(h));
    // For each new pixel of a line: the old pixels it takes, and how much of each.
    let taps = |old: u32, new: u32| -> Vec<Vec<(usize, f32)>> {
        let step = old as f32 / new as f32;
        (0..new)
            .map(|n| {
                if new > old {
                    let at = ((n as f32 + 0.5) * step - 0.5).clamp(0.0, (old - 1) as f32);
                    let i = at as usize;
                    let k = at - i as f32;
                    vec![(i, 1.0 - k), ((i + 1).min(old as usize - 1), k)]
                } else {
                    let (from, to) = (n as f32 * step, (n as f32 + 1.0) * step);
                    (from as usize..(to.ceil() as usize).min(old as usize))
                        .map(|i| (i, to.min(i as f32 + 1.0) - from.max(i as f32)))
                        .collect()
                }
            })
            .collect()
    };
    let (across, down) = (taps(w, nw), taps(h, nh));
    let mut pixels = Vec::with_capacity(nw as usize * nh as usize * 4);
    for ys in &down {
        for xs in &across {
            let (mut c, mut a, mut n) = ([0f32; 3], 0f32, 0f32);
            for &(y, ky) in ys {
                for &(x, kx) in xs {
                    let i = (y * w as usize + x) * 4;
                    let k = kx * ky;
                    let pa = f32::from(img.pixels[i + 3]) * k;
                    for (sum, v) in c.iter_mut().zip(&img.pixels[i..i + 3]) {
                        *sum += f32::from(*v) * pa;
                    }
                    a += pa;
                    n += k;
                }
            }
            if a > 0.0 {
                pixels.extend(c.map(|v| (v / a).round().clamp(0.0, 255.0) as u8));
                pixels.push((a / n).round().clamp(0.0, 255.0) as u8);
            } else {
                // Wholly see-through.
                pixels.extend_from_slice(&[0, 0, 0, 0]);
            }
        }
    }
    Rgba {
        width: nw,
        height: nh,
        pixels,
    }
}

/// `img` made no larger than `max` pixels on its longer side (its shape kept), each new pixel the average of the
/// old pixels it covers, weighted by their alpha. An image that already fits comes back as it is.
pub fn shrink(img: Rgba, max: u32) -> Rgba {
    let (w, h) = (img.width, img.height);
    if max == 0 || (w <= max && h <= max) || img.pixels.len() != w as usize * h as usize * 4 {
        return img;
    }
    let (nw, nh) = if w >= h {
        (
            max,
            (u64::from(h) * u64::from(max) / u64::from(w)).max(1) as u32,
        )
    } else {
        (
            (u64::from(w) * u64::from(max) / u64::from(h)).max(1) as u32,
            max,
        )
    };
    let mut pixels = Vec::with_capacity(nw as usize * nh as usize * 4);
    for ny in 0..nh {
        let (y0, y1) = (ny * h / nh, ((ny + 1) * h / nh).max(ny * h / nh + 1));
        for nx in 0..nw {
            let (x0, x1) = (nx * w / nw, ((nx + 1) * w / nw).max(nx * w / nw + 1));
            let (mut r, mut g, mut b, mut a, mut n) = (0u64, 0u64, 0u64, 0u64, 0u64);
            for y in y0..y1 {
                for x in x0..x1 {
                    let i = (y as usize * w as usize + x as usize) * 4;
                    let pa = u64::from(img.pixels[i + 3]);
                    r += u64::from(img.pixels[i]) * pa;
                    g += u64::from(img.pixels[i + 1]) * pa;
                    b += u64::from(img.pixels[i + 2]) * pa;
                    a += pa;
                    n += 1;
                }
            }
            match (r.checked_div(a), g.checked_div(a), b.checked_div(a)) {
                (Some(r), Some(g), Some(b)) => {
                    pixels.extend_from_slice(&[r as u8, g as u8, b as u8, (a / n.max(1)) as u8])
                }
                // Wholly see-through.
                _ => pixels.extend_from_slice(&[0, 0, 0, 0]),
            }
        }
    }
    Rgba {
        width: nw,
        height: nh,
        pixels,
    }
}

/// The part of `img` in the box (`x`, `y`, `w`, `h`), cut to the image. None when nothing of the box is in it.
pub fn crop(img: &Rgba, x: i32, y: i32, w: i32, h: i32) -> Option<Rgba> {
    let clamp = |v: i64, hi: u32| v.clamp(0, i64::from(hi)) as u32;
    let (x0, y0) = (clamp(x.into(), img.width), clamp(y.into(), img.height));
    let x1 = clamp(i64::from(x) + i64::from(w), img.width);
    let y1 = clamp(i64::from(y) + i64::from(h), img.height);
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    let stride = img.width as usize * 4;
    let mut pixels = Vec::with_capacity((x1 - x0) as usize * (y1 - y0) as usize * 4);
    for row in y0..y1 {
        let start = row as usize * stride + x0 as usize * 4;
        pixels.extend_from_slice(img.pixels.get(start..start + (x1 - x0) as usize * 4)?);
    }
    Some(Rgba {
        width: x1 - x0,
        height: y1 - y0,
        pixels,
    })
}

/// How much of the image is drawn on: the pixels that differ from its most common colour (its ground), per
/// thousand.
pub fn ink(img: &Rgba) -> u32 {
    let px = img.pixels.as_chunks::<4>().0;
    if px.is_empty() {
        return 0;
    }
    let mut counts: std::collections::HashMap<[u8; 4], usize> = std::collections::HashMap::new();
    for p in px {
        *counts.entry(*p).or_default() += 1;
    }
    let ground = counts.values().copied().max().unwrap_or(0);
    ((px.len() - ground) * 1000 / px.len()) as u32
}

/// How many different colours the image has, counted up to `cap` (a flat or blank shot has one or two; a drawn
/// page has many).
pub fn colours(img: &Rgba, cap: usize) -> usize {
    let mut seen = std::collections::HashSet::new();
    for p in img.pixels.as_chunks::<4>().0 {
        seen.insert(*p);
        if seen.len() >= cap {
            break;
        }
    }
    seen.len()
}

/// How many pixels are within `tol` of the colour `rgb` in each channel (the e2e's look checks: a face's colour is
/// drawn).
pub fn count_near(img: &Rgba, rgb: [u8; 3], tol: u8) -> usize {
    img.pixels
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|p| (0..3).all(|c| p[c].abs_diff(rgb[c]) <= tol))
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_icon_is_scaled_to_exactly_its_size_and_smoothly() {
        let two = |a: u8, b: u8| Rgba {
            width: 2,
            height: 1,
            pixels: vec![a, a, a, 255, b, b, b, 255],
        };
        // Up: the ends keep their colours, the middle blends (the nearest pixel would give 0, 0, 200, 200).
        let up = fit(two(0, 200), 4);
        assert_eq!((up.width, up.height), (4, 2));
        let reds: Vec<u8> = up.pixels[..16].iter().step_by(4).copied().collect();
        assert_eq!(reds, [0, 50, 150, 200]);
        // Down by 3 to 2: each new pixel takes the old ones by their area.
        let three = Rgba {
            width: 3,
            height: 1,
            pixels: vec![0, 0, 0, 255, 90, 90, 90, 255, 180, 180, 180, 255],
        };
        let down = fit(three, 2);
        assert_eq!(down.pixels, [30, 30, 30, 255, 150, 150, 150, 255]);
        // See-through pixels give no colour, and an image of the size already stays as it is.
        let half = Rgba {
            width: 2,
            height: 1,
            pixels: vec![255, 0, 0, 255, 0, 255, 0, 0],
        };
        assert_eq!(fit(half, 1).pixels, [255, 0, 0, 128]);
        assert_eq!(fit(two(1, 2), 2), two(1, 2));
    }

    #[test]
    fn colours_near_one_are_counted() {
        let img = Rgba {
            width: 3,
            height: 1,
            pixels: vec![111, 211, 145, 255, 115, 208, 147, 255, 0, 0, 0, 255],
        };
        assert_eq!(count_near(&img, [111, 211, 145], 0), 1);
        assert_eq!(count_near(&img, [111, 211, 145], 4), 2);
        assert_eq!(count_near(&img, [255, 255, 255], 10), 0);
    }

    #[test]
    fn an_encoded_image_decodes_to_the_same_pixels() {
        let img = Rgba {
            width: 2,
            height: 2,
            pixels: vec![1, 2, 3, 255, 4, 5, 6, 255, 7, 8, 9, 128, 0, 0, 0, 0],
        };
        let bytes = encode_png(&img).expect("it encodes");
        assert_eq!(decode_png(&bytes, ICON_MAX_PIXELS), Some(img));
        // Pixels that do not fill the size, or no size, give nothing.
        let short = Rgba {
            width: 3,
            height: 3,
            pixels: vec![0; 8],
        };
        assert_eq!(encode_png(&short), None);
        let empty = Rgba {
            width: 0,
            height: 0,
            pixels: Vec::new(),
        };
        assert_eq!(encode_png(&empty), None);
    }

    #[test]
    fn a_crop_keeps_the_box_inside_the_image() {
        // 3 by 2, each pixel's red its place.
        let img = Rgba {
            width: 3,
            height: 2,
            pixels: (0..6u8).flat_map(|i| [i, 0, 0, 255]).collect(),
        };
        let c = crop(&img, 1, 0, 2, 2).unwrap();
        assert_eq!((c.width, c.height), (2, 2));
        let reds: Vec<u8> = c.pixels.as_chunks::<4>().0.iter().map(|p| p[0]).collect();
        assert_eq!(reds, vec![1, 2, 4, 5]);
        // A box past the edges is cut; one wholly outside gives nothing.
        let c = crop(&img, -5, 1, 100, 100).unwrap();
        assert_eq!((c.width, c.height), (3, 1));
        assert_eq!(crop(&img, 3, 0, 2, 2), None);
        assert_eq!(crop(&img, 0, 0, 0, 2), None);
    }

    #[test]
    fn a_shrunk_image_fits_and_keeps_its_colour() {
        // 256 by 128, all one opaque colour: 32 by 16 of the same colour.
        let big = Rgba {
            width: 256,
            height: 128,
            pixels: [10, 200, 30, 255].repeat(256 * 128),
        };
        let s = shrink(big, 32);
        assert_eq!((s.width, s.height), (32, 16));
        assert!(
            s.pixels
                .as_chunks::<4>()
                .0
                .iter()
                .all(|p| *p == [10, 200, 30, 255])
        );
        // A see-through pixel does not darken its opaque neighbour; its alpha halves the new pixel's.
        let half = Rgba {
            width: 2,
            height: 1,
            pixels: vec![200, 100, 50, 255, 0, 0, 0, 0],
        };
        assert_eq!(shrink(half, 1).pixels, vec![200, 100, 50, 127]);
        // A tall image keeps its shape; a small one is left alone.
        let tall = Rgba {
            width: 10,
            height: 100,
            pixels: vec![0; 10 * 100 * 4],
        };
        let t = shrink(tall, 20);
        assert_eq!((t.width, t.height), (2, 20));
        let small = Rgba {
            width: 3,
            height: 3,
            pixels: vec![1; 36],
        };
        assert_eq!(shrink(small.clone(), 32), small);
    }

    #[test]
    fn ink_is_the_share_off_the_ground() {
        let mut pixels = [9, 9, 9, 255].repeat(10);
        assert_eq!(
            ink(&Rgba {
                width: 10,
                height: 1,
                pixels: pixels.clone()
            }),
            0
        );
        pixels[..8].copy_from_slice(&[200, 0, 0, 255, 0, 200, 0, 255]);
        let img = Rgba {
            width: 10,
            height: 1,
            pixels,
        };
        assert_eq!(ink(&img), 200);
        let none = Rgba {
            width: 0,
            height: 0,
            pixels: Vec::new(),
        };
        assert_eq!(ink(&none), 0);
    }

    #[test]
    fn colours_are_counted_up_to_the_cap() {
        let flat = Rgba {
            width: 3,
            height: 1,
            pixels: [9, 9, 9, 255].repeat(3),
        };
        assert_eq!(colours(&flat, 100), 1);
        let mixed = Rgba {
            width: 4,
            height: 1,
            pixels: vec![1, 0, 0, 255, 2, 0, 0, 255, 3, 0, 0, 255, 1, 0, 0, 255],
        };
        assert_eq!(colours(&mixed, 100), 3);
        assert_eq!(colours(&mixed, 2), 2);
    }

    fn encode(w: u32, h: u32, color: png::ColorType, data: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        {
            let mut e = png::Encoder::new(&mut out, w, h);
            e.set_color(color);
            e.set_depth(png::BitDepth::Eight);
            let mut wr = e.write_header().unwrap();
            wr.write_image_data(data).unwrap();
        }
        out
    }

    #[test]
    fn rgba_and_rgb_and_grey_come_out_as_rgba() {
        let rgba = encode(2, 1, png::ColorType::Rgba, &[1, 2, 3, 4, 5, 6, 7, 8]);
        assert_eq!(
            decode_png(&rgba, ICON_MAX_PIXELS),
            Some(Rgba {
                width: 2,
                height: 1,
                pixels: vec![1, 2, 3, 4, 5, 6, 7, 8]
            })
        );
        let rgb = encode(1, 2, png::ColorType::Rgb, &[9, 8, 7, 6, 5, 4]);
        assert_eq!(
            decode_png(&rgb, ICON_MAX_PIXELS).unwrap().pixels,
            vec![9, 8, 7, 255, 6, 5, 4, 255]
        );
        let grey = encode(1, 1, png::ColorType::Grayscale, &[42]);
        assert_eq!(
            decode_png(&grey, ICON_MAX_PIXELS).unwrap().pixels,
            vec![42, 42, 42, 255]
        );
        let ga = encode(1, 1, png::ColorType::GrayscaleAlpha, &[42, 7]);
        assert_eq!(
            decode_png(&ga, ICON_MAX_PIXELS).unwrap().pixels,
            vec![42, 42, 42, 7]
        );
    }

    #[test]
    fn broken_bytes_give_nothing() {
        assert_eq!(decode_png(&[], ICON_MAX_PIXELS), None);
        assert_eq!(decode_png(b"not a png", ICON_MAX_PIXELS), None);
        let good = encode(2, 2, png::ColorType::Rgb, &[0; 12]);
        assert_eq!(decode_png(&good[..good.len() / 2], ICON_MAX_PIXELS), None);
    }

    /// A PNG whose header claims `w` by `h` pixels, with almost no image data.
    fn claims(w: u32, h: u32) -> Vec<u8> {
        let crc = |chunk: &[u8]| {
            let mut c = 0xFFFF_FFFFu32;
            for &b in chunk {
                c ^= u32::from(b);
                for _ in 0..8 {
                    c = if c & 1 != 0 {
                        0xEDB8_8320 ^ (c >> 1)
                    } else {
                        c >> 1
                    };
                }
            }
            !c
        };
        let mut out = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        let mut body = b"IHDR".to_vec();
        body.extend_from_slice(&w.to_be_bytes());
        body.extend_from_slice(&h.to_be_bytes());
        body.extend_from_slice(&[8, 6, 0, 0, 0]);
        out.extend_from_slice(&13u32.to_be_bytes());
        out.extend_from_slice(&body);
        out.extend_from_slice(&crc(&body).to_be_bytes());
        // A short IDAT (the start of a zlib stream), so the header is read through to the image data.
        let idat: &[u8] = &[b'I', b'D', b'A', b'T', 0x78, 0x9C];
        out.extend_from_slice(&2u32.to_be_bytes());
        out.extend_from_slice(idat);
        out.extend_from_slice(&crc(idat).to_be_bytes());
        let end = b"IEND";
        out.extend_from_slice(&0u32.to_be_bytes());
        out.extend_from_slice(end);
        out.extend_from_slice(&crc(end).to_be_bytes());
        out
    }

    #[test]
    fn a_huge_size_in_the_header_is_refused_before_any_decoding() {
        // 60000 by 60000 RGBA would want about 14 GB: refused from the header alone.
        let mut dec = png::Decoder::new(std::io::Cursor::new(claims(60_000, 60_000)));
        dec.set_transformations(png::Transformations::normalize_to_color8());
        let reader = dec.read_info().expect("the header reads");
        assert_eq!(reader.info().width, 60_000);
        assert_eq!(decode_png(&claims(60_000, 60_000), STILL_MAX_PIXELS), None);
        // An icon has a much smaller cap than a still.
        let big = encode(300, 300, png::ColorType::Rgba, &vec![0; 300 * 300 * 4]);
        assert_eq!(decode_png(&big, ICON_MAX_PIXELS), None);
        assert!(decode_png(&big, STILL_MAX_PIXELS).is_some());
    }
}
