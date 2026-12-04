//! PNG bytes from the engine (a page's icon, a still of a page) as RGBA pixels the window can draw. Pure and
//! tested; the glue wraps the pixels in a Slint image.

/// An RGBA image: 4 bytes a pixel, rows top to bottom.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rgba {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

/// The most pixels a decoded image may have (a still of a large window on a 4K screen fits well).
const MAX_PIXELS: u64 = 64 * 1024 * 1024 / 4;

/// Decodes a PNG of any colour type to 8-bit RGBA. None for bytes that are not a whole PNG, or one too
/// large.
pub fn decode_png(bytes: &[u8]) -> Option<Rgba> {
    let mut dec = png::Decoder::new_with_limits(
        std::io::Cursor::new(bytes),
        png::Limits {
            bytes: 128 * 1024 * 1024,
        },
    );
    dec.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = dec.read_info().ok()?;
    let mut buf = vec![0u8; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buf).ok()?;
    let (w, h) = (info.width, info.height);
    if w == 0 || h == 0 || u64::from(w) * u64::from(h) > MAX_PIXELS {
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
            decode_png(&rgba),
            Some(Rgba {
                width: 2,
                height: 1,
                pixels: vec![1, 2, 3, 4, 5, 6, 7, 8]
            })
        );
        let rgb = encode(1, 2, png::ColorType::Rgb, &[9, 8, 7, 6, 5, 4]);
        assert_eq!(
            decode_png(&rgb).unwrap().pixels,
            vec![9, 8, 7, 255, 6, 5, 4, 255]
        );
        let grey = encode(1, 1, png::ColorType::Grayscale, &[42]);
        assert_eq!(decode_png(&grey).unwrap().pixels, vec![42, 42, 42, 255]);
        let ga = encode(1, 1, png::ColorType::GrayscaleAlpha, &[42, 7]);
        assert_eq!(decode_png(&ga).unwrap().pixels, vec![42, 42, 42, 7]);
    }

    #[test]
    fn broken_bytes_give_nothing() {
        assert_eq!(decode_png(&[]), None);
        assert_eq!(decode_png(b"not a png"), None);
        let good = encode(2, 2, png::ColorType::Rgb, &[0; 12]);
        assert_eq!(decode_png(&good[..good.len() / 2]), None);
    }
}
