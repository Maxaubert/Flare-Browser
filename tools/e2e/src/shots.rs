//! Shots of what the app's windows really show (PR 17): the main window's client area as DWM composes it (the views
//! included, `PrintWindow` with full content, as `frames.rs` reads it), with the toolbar popup's frame drawn over it
//! where it sits. Written as PNG with no crate: stored (not compressed) deflate.
//! The parked window is never on screen; its pixels can be read only while `PrintWindow` is called again and again,
//! so a shot is the last of a short run of reads.

use std::path::Path;
use std::time::Duration;

use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS,
    DeleteDC, DeleteObject, GetDC, HGDIOBJ, ReleaseDC, SelectObject,
};
use windows_sys::Win32::Storage::Xps::PrintWindow;
use windows_sys::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{GetClientRect, GetWindowRect};

/// A picture: BGRA rows top down.
pub struct Picture {
    pub w: i32,
    pub h: i32,
    pub bgra: Vec<u8>,
}

/// Reads `hwnd`'s client area (`client`) or its whole window, in device pixels (the thread is made DPI aware for
/// the read, so a scaled screen gives its real pixels).
fn read(hwnd: isize, client: bool) -> Result<Picture, String> {
    let hwnd = hwnd as HWND;
    // SAFETY: a thread setting, put back below.
    let old = unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let out = (|| {
        let mut rc: RECT = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        // SAFETY: a window handle (a stale one fails the call) and a RECT that lives for the call.
        let ok = unsafe {
            if client {
                GetClientRect(hwnd, &raw mut rc)
            } else {
                GetWindowRect(hwnd, &raw mut rc)
            }
        };
        if ok == 0 {
            return Err("the window's box".to_string());
        }
        let (w, h) = (rc.right - rc.left, rc.bottom - rc.top);
        if w <= 0 || h <= 0 {
            return Err(format!("an empty window {w}x{h}"));
        }
        let flags = if client { 1 | 2 } else { 2 };
        // SAFETY: GDI objects made here and let go of below; the DIB's bits live as long as the bitmap.
        unsafe {
            let screen = GetDC(std::ptr::null_mut());
            let dc = CreateCompatibleDC(screen);
            let mut bi: BITMAPINFO = std::mem::zeroed();
            bi.bmiHeader = BITMAPINFOHEADER {
                biSize: u32::try_from(std::mem::size_of::<BITMAPINFOHEADER>()).unwrap_or(40),
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..std::mem::zeroed()
            };
            let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
            let bmp = CreateDIBSection(
                dc,
                &raw const bi,
                DIB_RGB_COLORS,
                &raw mut bits,
                std::ptr::null_mut(),
                0,
            );
            if bmp.is_null() || bits.is_null() {
                DeleteDC(dc);
                ReleaseDC(std::ptr::null_mut(), screen);
                return Err("no bitmap for the shot".into());
            }
            let old = SelectObject(dc, bmp as HGDIOBJ);
            let len = usize::try_from(w * h).unwrap_or(0) * 4;
            let mut got = 0;
            for _ in 0..20 {
                if PrintWindow(hwnd, dc, flags) != 0 {
                    got += 1;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            let bgra = std::slice::from_raw_parts(bits.cast::<u8>(), len).to_vec();
            SelectObject(dc, old);
            DeleteObject(bmp as HGDIOBJ);
            DeleteDC(dc);
            ReleaseDC(std::ptr::null_mut(), screen);
            if got == 0 {
                return Err("PrintWindow failed".into());
            }
            Ok(Picture { w, h, bgra })
        }
    })();
    // SAFETY: the thread's own setting from above.
    unsafe {
        SetThreadDpiAwarenessContext(old);
    }
    out
}

/// The toolbar popup's frame as the app draws it: its window's top left (client px), the popup's box size and
/// the scale. A layered window's own pixels cannot be read back (`PrintWindow` gives it black), so the shot draws
/// the same pixels the app put on it (`fb_win::popup_look::pixels`).
pub struct FrameAt {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub scale: f32,
}

/// The main window `main`'s client area, with the popup's frame put over it where it sits (`None`: the client area
/// only).
pub fn window_with(main: isize, over: Option<&FrameAt>) -> Result<Picture, String> {
    let mut pic = read(main, true)?;
    let Some(fr) = over else {
        return Ok(pic);
    };
    let (tw, th, px) = fb_win::popup_look::pixels(fr.w, fr.h, fr.scale);
    let top = Picture {
        w: tw,
        h: th,
        bgra: px,
    };
    let (dx, dy) = (fr.x, fr.y);
    for y in 0..top.h {
        let ty = y + dy;
        if ty < 0 || ty >= pic.h {
            continue;
        }
        for x in 0..top.w {
            let tx = x + dx;
            if tx < 0 || tx >= pic.w {
                continue;
            }
            let s = usize::try_from((y * top.w + x) * 4).unwrap_or(0);
            let d = usize::try_from((ty * pic.w + tx) * 4).unwrap_or(0);
            let a = u32::from(top.bgra[s + 3]);
            for k in 0..3 {
                let v = u32::from(top.bgra[s + k]) + u32::from(pic.bgra[d + k]) * (255 - a) / 255;
                pic.bgra[d + k] = u8::try_from(v.min(255)).unwrap_or(255);
            }
        }
    }
    Ok(pic)
}

fn crc32(data: &[u8]) -> u32 {
    let mut c = 0xffff_ffffu32;
    for &b in data {
        c ^= u32::from(b);
        for _ in 0..8 {
            c = if c & 1 != 0 {
                0xedb8_8320 ^ (c >> 1)
            } else {
                c >> 1
            };
        }
    }
    !c
}

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&u32::try_from(data.len()).unwrap_or(0).to_be_bytes());
    let mut body = kind.to_vec();
    body.extend_from_slice(data);
    out.extend_from_slice(&body);
    out.extend_from_slice(&crc32(&body).to_be_bytes());
}

/// The picture as PNG bytes (RGB, stored deflate).
pub fn png(p: &Picture) -> Vec<u8> {
    let (w, h) = (
        usize::try_from(p.w).unwrap_or(0),
        usize::try_from(p.h).unwrap_or(0),
    );
    let mut raw = Vec::with_capacity(h * (1 + w * 3));
    for y in 0..h {
        raw.push(0);
        for x in 0..w {
            let i = (y * w + x) * 4;
            raw.extend_from_slice(&[p.bgra[i + 2], p.bgra[i + 1], p.bgra[i]]);
        }
    }
    let mut z = vec![0x78, 0x01];
    let mut blocks = raw.chunks(65_535).peekable();
    if blocks.peek().is_none() {
        z.extend_from_slice(&[1, 0, 0, 0xff, 0xff]);
    }
    while let Some(b) = blocks.next() {
        z.push(u8::from(blocks.peek().is_none()));
        let n = u16::try_from(b.len()).unwrap_or(0);
        z.extend_from_slice(&n.to_le_bytes());
        z.extend_from_slice(&(!n).to_le_bytes());
        z.extend_from_slice(b);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for &x in &raw {
        a = (a + u32::from(x)) % 65_521;
        b = (b + a) % 65_521;
    }
    z.extend_from_slice(&((b << 16) | a).to_be_bytes());
    let mut out = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&u32::try_from(w).unwrap_or(0).to_be_bytes());
    ihdr.extend_from_slice(&u32::try_from(h).unwrap_or(0).to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"IDAT", &z);
    chunk(&mut out, b"IEND", &[]);
    out
}

/// A shot of what the person sees with the terminal (PR 26): the app's own Slint picture (`raw`: width and height as
/// u32 LE, then RGBA; the chrome, the docked panel and the floating terminal put over it) with the page's view from
/// `PrintWindow` of `main` under it: inside `page` (device px in the client area) less `cover` (the floating
/// terminal's box, which stays the app's picture).
pub fn save_composed(
    main: isize,
    raw: &[u8],
    page: (i32, i32, i32, i32),
    cover: Option<(i32, i32, i32, i32)>,
    path: &Path,
) -> Result<(), String> {
    let n = |i: usize| {
        raw.get(i..i + 4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    };
    let (w, h) = (
        n(0).ok_or("a short picture")? as i32,
        n(4).ok_or("a short picture")? as i32,
    );
    let px = raw.get(8..).ok_or("a short picture")?;
    if px.len() < usize::try_from(w * h * 4).unwrap_or(usize::MAX) {
        return Err(format!("the picture has {} bytes for {w} x {h}", px.len()));
    }
    let view = read(main, true)?;
    let inside = |r: (i32, i32, i32, i32), x: i32, y: i32| {
        x >= r.0 && y >= r.1 && x < r.0 + r.2 && y < r.1 + r.3
    };
    let mut bgra = vec![0u8; usize::try_from(w * h * 4).unwrap_or(0)];
    for y in 0..h {
        for x in 0..w {
            let i = usize::try_from((y * w + x) * 4).unwrap_or(0);
            let from_view = inside(page, x, y)
                && !cover.is_some_and(|c| inside(c, x, y))
                && x < view.w
                && y < view.h;
            if from_view {
                let j = usize::try_from((y * view.w + x) * 4).unwrap_or(0);
                bgra[i..i + 4].copy_from_slice(&view.bgra[j..j + 4]);
            } else {
                bgra[i..i + 4].copy_from_slice(&[px[i + 2], px[i + 1], px[i], 255]);
            }
        }
    }
    let pic = Picture { w, h, bgra };
    std::fs::write(path, png(&pic)).map_err(|e| format!("{}: {e}", path.display()))
}

/// Writes the shot of `main` (with `over`) to `path`.
pub fn save(main: isize, over: Option<&FrameAt>, path: &Path) -> Result<(), String> {
    let pic = window_with(main, over)?;
    std::fs::write(path, png(&pic)).map_err(|e| format!("{}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_png_has_its_signature_its_size_and_a_valid_crc() {
        let p = Picture {
            w: 2,
            h: 1,
            bgra: vec![0, 0, 255, 255, 255, 0, 0, 255],
        };
        let b = png(&p);
        assert_eq!(&b[..8], &[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]);
        assert_eq!(&b[12..16], b"IHDR");
        assert_eq!(u32::from_be_bytes([b[16], b[17], b[18], b[19]]), 2);
        assert_eq!(crc32(b"IEND"), 0xae42_6082);
    }
}
