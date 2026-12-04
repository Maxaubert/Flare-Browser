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

#[cfg(test)]
mod tests {
    use super::*;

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
