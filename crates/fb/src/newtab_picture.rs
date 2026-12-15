//! The new tab's picture (look pick 10.7A, "Picture you pick"). The person chooses a file; the app never keeps its
//! path. The file is read with a size cap, its kind is told from its first bytes (not its name: only PNG and JPEG),
//! it is decoded with a pixel cap, made no larger than [`SIDE_MAX`] on its longer side and kept as a PNG of a fixed
//! name in the profile's `newtab` folder. The page then draws that copy only, cut to the page area's size
//! ([`cover`]: the window's renderer scales by the nearest pixel, so the picture comes at the exact size).
//!
//! Everything here blocks (file reads, decoding): the glue runs it on a thread.

use std::path::{Path, PathBuf};

use crate::png_image::{self, Rgba};

/// The profile's folder for the picture, and the copy's name in it.
pub const DIR: &str = "newtab";
pub const FILE: &str = "wallpaper.png";
/// The largest file read for a picture (a photograph from a phone is a few MB).
pub const SOURCE_MAX: u64 = 24 * 1024 * 1024;
/// The most pixels a picture may have (a 200 MP panorama would need 800 MB to decode).
pub const PIXELS_MAX: u64 = 40_000_000;
/// The longer side of the kept copy.
pub const SIDE_MAX: u32 = 2560;
/// The largest page area a cut is made for, on a side.
pub const CUT_MAX: u32 = 8192;

/// The kind of a picture file, from its first bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Png,
    Jpeg,
}

/// PNG or JPEG by the file's signature; anything else (a renamed program, a GIF, an empty file) is None.
pub fn sniff(bytes: &[u8]) -> Option<Kind> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        Some(Kind::Png)
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some(Kind::Jpeg)
    } else {
        None
    }
}

/// The picture's pixels. The pixel cap is checked from the header before anything is allocated.
pub fn decode(bytes: &[u8]) -> Result<Rgba, String> {
    match sniff(bytes) {
        Some(Kind::Png) => png_image::decode_png(bytes, PIXELS_MAX)
            .ok_or_else(|| "The picture could not be read, or it is too large.".to_string()),
        Some(Kind::Jpeg) => decode_jpeg(bytes),
        None => Err("Only PNG and JPEG pictures can be used.".to_string()),
    }
}

fn decode_jpeg(bytes: &[u8]) -> Result<Rgba, String> {
    let bad = || "The picture could not be read.".to_string();
    let mut dec = zune_jpeg::JpegDecoder::new(std::io::Cursor::new(bytes));
    dec.decode_headers().map_err(|_| bad())?;
    let (w, h) = dec.dimensions().ok_or_else(bad)?;
    let n = w.checked_mul(h).ok_or_else(bad)?;
    if n == 0 || n as u64 > PIXELS_MAX {
        return Err("The picture is too large.".to_string());
    }
    let px = dec.decode().map_err(|_| bad())?;
    let per = px.len() / n;
    if per == 0 || px.len() != n * per {
        return Err(bad());
    }
    let pixels = px
        .chunks_exact(per)
        .flat_map(|p| {
            if per >= 3 {
                [p[0], p[1], p[2], 255]
            } else {
                [p[0], p[0], p[0], 255]
            }
        })
        .collect();
    Ok(Rgba {
        width: u32::try_from(w).map_err(|_| bad())?,
        height: u32::try_from(h).map_err(|_| bad())?,
        pixels,
    })
}

/// The picture file's bytes, at most [`SOURCE_MAX`]. Only a regular file is opened (not a folder, a pipe or a
/// device).
pub fn read_source(path: &Path) -> Result<Vec<u8>, String> {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| "The file's name could not be read.".to_string())?;
    if fb_guard::is_device_name(name) {
        return Err("That is not a picture file.".to_string());
    }
    let meta = std::fs::metadata(path).map_err(|e| format!("The file could not be opened: {e}")); // sync-ok: on the import's thread
    let meta = meta?;
    if !meta.is_file() {
        return Err("That is not a picture file.".to_string());
    }
    if meta.len() > SOURCE_MAX {
        return Err("The picture is too large (24 MB at most).".to_string());
    }
    let f = std::fs::File::open(path).map_err(|e| format!("The file could not be opened: {e}")); // sync-ok: on the import's thread
    fb_guard::read_capped(f?, SOURCE_MAX).map_err(|e| match e {
        fb_guard::Capped::TooLarge => "The picture is too large (24 MB at most).".to_string(),
        fb_guard::Capped::Io(e) => format!("The file could not be read: {e}"),
    })
}

/// The bytes of the kept copy for the picture file's `bytes`: decoded, no larger than [`SIDE_MAX`], as a PNG.
pub fn prepare(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let img = png_image::shrink(decode(bytes)?, SIDE_MAX);
    png_image::encode_png(&img).ok_or_else(|| "The picture could not be kept.".to_string())
}

/// Reads the picture at `from` and keeps a copy as `<profile>/newtab/wallpaper.png` (written whole, then moved
/// into place). The path is never saved.
pub fn import(from: &Path, profile: &Path) -> Result<(), String> {
    let kept = prepare(&read_source(from)?)?;
    let dir = profile.join(DIR);
    let kept_err = |e: std::io::Error| format!("The picture could not be kept: {e}");
    std::fs::create_dir_all(&dir).map_err(kept_err)?; // sync-ok: on the import's thread
    let tmp = dir.join(format!("{FILE}.tmp"));
    std::fs::write(&tmp, &kept).map_err(kept_err)?; // sync-ok: on the import's thread
    std::fs::rename(&tmp, dir.join(FILE)).map_err(kept_err) // sync-ok: on the import's thread
}

/// The kept copy, read with a cap and decoded again (a file the person may have changed by hand is not trusted).
/// None when there is none or it is bad.
pub fn load(profile: &Path) -> Option<Rgba> {
    let path: PathBuf = profile.join(DIR).join(FILE);
    let f = std::fs::File::open(path).ok()?; // sync-ok: on a thread of its own
    let bytes = fb_guard::read_capped(f, SOURCE_MAX).ok()?;
    match sniff(&bytes)? {
        Kind::Png => png_image::decode_png(&bytes, PIXELS_MAX),
        Kind::Jpeg => None,
    }
}

/// The picture cut to fill `w` by `h` pixels (its middle, its shape kept), each new pixel the average of the old
/// ones under it; made see-through pixels lie on black. None for a size of 0 or over [`CUT_MAX`].
pub fn cover(img: &Rgba, w: u32, h: u32) -> Option<Rgba> {
    let (sw, sh) = (u64::from(img.width), u64::from(img.height));
    if w == 0 || h == 0 || w > CUT_MAX || h > CUT_MAX || sw == 0 || sh == 0 {
        return None;
    }
    if img.pixels.len() as u64 != sw * sh * 4 {
        return None;
    }
    // The part of the picture that has the page's shape: width cw, height ch, in 1/1024 of a source pixel.
    let (tw, th) = (u64::from(w), u64::from(h));
    let (cw, ch) = if sw * th >= sh * tw {
        (sh * tw * 1024 / th, sh * 1024)
    } else {
        (sw * 1024, sw * th * 1024 / tw)
    };
    let ox = (sw * 1024).saturating_sub(cw) / 2;
    let oy = (sh * 1024).saturating_sub(ch) / 2;
    let mut pixels = Vec::with_capacity((tw * th * 4) as usize);
    for y in 0..th {
        let y0 = (oy + y * ch / th) / 1024;
        let y1 = ((oy + (y + 1) * ch / th) / 1024).clamp(y0 + 1, sh);
        for x in 0..tw {
            let x0 = (ox + x * cw / tw) / 1024;
            let x1 = ((ox + (x + 1) * cw / tw) / 1024).clamp(x0 + 1, sw);
            let (mut r, mut g, mut b, mut n) = (0u64, 0u64, 0u64, 0u64);
            for sy in y0.min(sh - 1)..y1 {
                for sx in x0.min(sw - 1)..x1 {
                    let i = ((sy * sw + sx) * 4) as usize;
                    let a = u64::from(img.pixels[i + 3]);
                    r += u64::from(img.pixels[i]) * a / 255;
                    g += u64::from(img.pixels[i + 1]) * a / 255;
                    b += u64::from(img.pixels[i + 2]) * a / 255;
                    n += 1;
                }
            }
            let n = n.max(1);
            pixels.extend_from_slice(&[(r / n) as u8, (g / n) as u8, (b / n) as u8, 255]);
        }
    }
    Some(Rgba {
        width: w,
        height: h,
        pixels,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(w: u32, h: u32, rgba: [u8; 4]) -> Rgba {
        Rgba {
            width: w,
            height: h,
            pixels: rgba
                .iter()
                .copied()
                .cycle()
                .take((w * h * 4) as usize)
                .collect(),
        }
    }

    #[test]
    fn the_kind_comes_from_the_first_bytes_not_the_name() {
        let png = png_image::encode_png(&solid(2, 2, [1, 2, 3, 255])).unwrap();
        assert_eq!(sniff(&png), Some(Kind::Png));
        assert_eq!(sniff(&[0xFF, 0xD8, 0xFF, 0xE0, 0, 0]), Some(Kind::Jpeg));
        assert_eq!(sniff(b"GIF89a"), None);
        assert_eq!(sniff(b"MZ\x90\x00"), None);
        assert_eq!(sniff(b""), None);
        assert!(decode(b"MZ\x90\x00").is_err());
    }

    #[test]
    fn a_big_picture_is_kept_smaller_as_a_png() {
        let big = png_image::encode_png(&solid(3000, 1000, [10, 20, 30, 255])).unwrap();
        let kept = prepare(&big).unwrap();
        let img = decode(&kept).unwrap();
        assert_eq!((img.width, img.height), (SIDE_MAX, 853));
        assert_eq!(&img.pixels[..4], &[10, 20, 30, 255]);
    }

    #[test]
    fn a_picture_over_the_pixel_cap_is_refused() {
        // A header that claims 20000 x 20000 pixels: refused before any pixel is made.
        let mut out = Vec::new();
        {
            let mut e = png::Encoder::new(&mut out, 20_000, 20_000);
            e.set_color(png::ColorType::Grayscale);
            e.set_depth(png::BitDepth::One);
            let mut w = e.write_header().unwrap();
            let _ = w.write_image_data(&vec![0u8; 20_000 / 8 * 20_000]);
        }
        assert!(decode(&out).is_err());
    }

    #[test]
    fn the_cut_fills_the_page_from_the_middle() {
        // Left half red, right half blue, on a wide picture; a square page takes the middle.
        let mut img = solid(40, 20, [255, 0, 0, 255]);
        for y in 0..20usize {
            for x in 20..40usize {
                let i = (y * 40 + x) * 4;
                img.pixels[i..i + 4].copy_from_slice(&[0, 0, 255, 255]);
            }
        }
        let cut = cover(&img, 10, 10).unwrap();
        assert_eq!((cut.width, cut.height), (10, 10));
        assert_eq!(&cut.pixels[..4], &[255, 0, 0, 255]);
        assert_eq!(&cut.pixels[9 * 4..9 * 4 + 4], &[0, 0, 255, 255]);
        assert!(cover(&img, 0, 10).is_none());
        assert!(cover(&img, CUT_MAX + 1, 10).is_none());
        // A smaller picture on a larger page: each page pixel takes its nearest.
        let up = cover(&solid(2, 2, [9, 9, 9, 255]), 5, 3).unwrap();
        assert!(up.pixels.chunks(4).all(|p| p == [9, 9, 9, 255]));
    }

    #[test]
    fn an_import_keeps_a_copy_and_never_a_path() {
        let dir = tempfile::tempdir().unwrap();
        let from = dir.path().join("photo.png");
        std::fs::write(
            &from,
            png_image::encode_png(&solid(8, 4, [5, 6, 7, 255])).unwrap(),
        )
        .unwrap();
        let profile = dir.path().join("profile");
        import(&from, &profile).unwrap();
        let kept = load(&profile).unwrap();
        assert_eq!((kept.width, kept.height), (8, 4));
        assert!(profile.join(DIR).join(FILE).is_file());
        // A text file named .png is refused; a folder too; nothing changes.
        let fake = dir.path().join("fake.png");
        std::fs::write(&fake, b"hello").unwrap();
        assert!(import(&fake, &profile).is_err());
        assert!(import(dir.path(), &profile).is_err());
        assert!(import(&dir.path().join("none.png"), &profile).is_err());
        assert_eq!(load(&profile).unwrap().width, 8);
    }

    #[test]
    fn a_bad_kept_copy_loads_as_none() {
        let dir = tempfile::tempdir().unwrap();
        assert!(load(dir.path()).is_none());
        std::fs::create_dir_all(dir.path().join(DIR)).unwrap();
        std::fs::write(dir.path().join(DIR).join(FILE), b"not a picture").unwrap();
        assert!(load(dir.path()).is_none());
    }
}
