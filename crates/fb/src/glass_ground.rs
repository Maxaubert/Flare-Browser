//! The picture behind the sidebar and the top row in the Liquid glass theme (look step K3).
//!
//! In the other themes the window's frame is a flat colour. In glass it is a picture we make ourselves, so the glass
//! slabs of [`crate::glass_chrome`] have something real to refract: the person's desktop wallpaper, cut to this
//! window's place on the screen (so the glass looks see-through), or, when no wallpaper can be read, the drifting
//! aurora of the new tab page ([`crate::newtab_art`]).
//!
//! Honest limits: the picture is a copy held in memory. It is never saved and never sent anywhere. Only the one file
//! Windows names for the wallpaper is read, with a size cap, and only PNG and JPEG are understood (the first bytes
//! tell, not the name: Windows keeps the picture as an extension-less `TranscodedWallpaper`). A BMP wallpaper, a
//! plain colour, a slideshow or a failed read gives the aurora. The wallpaper is not live: it is read again when a
//! window opens or the person turns the theme on, not each time the desktop picture changes.
//!
//! [`ground`] is pure (pixels in, pixels out) so a test can look at it. It cuts the wallpaper in "fill" mode (scaled
//! to cover the monitor, centred), samples it at the window's place, blurs a quarter-size copy (a full-size blur
//! of a 4K window would not fit the budget), and dims it so light text stays readable on a bright wallpaper.
#![allow(clippy::chunks_exact_to_as_chunks)]

use crate::newtab_art;
use crate::png_image::Rgba;

/// The side of the low-resolution working copy: one pixel of it is `LOW` pixels of the picture.
const LOW: u32 = 4;
/// Blur sigma on the low-resolution copy (about `LOW` times this in picture pixels).
const SIGMA_LOW: f32 = 0.7;
/// The mean brightness (0..1) the picture is brought down to when it is brighter than that.
const TARGET_LUMA: f32 = 0.27;
/// The most a bright picture is dimmed (a factor).
const MIN_DIM: f32 = 0.34;
/// How much of the theme's ground colour is mixed in, so any wallpaper sits in the theme.
const GROUND_MIX: f32 = 0.14;
/// The largest side a wallpaper copy is kept at.
pub const WALLPAPER_SIDE: u32 = 2560;

/// Where the window sits: all in screen pixels. `mon` is the monitor's box, `win` the window's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    pub mon: (i32, i32, u32, u32),
    pub win: (i32, i32, u32, u32),
}

/// Where the ground's picture comes from, for the e2e state and the notes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Wallpaper,
    Aurora,
}

/// The theme's colours the ground needs (0..255).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Colours {
    pub ground: [u8; 3],
    pub ink: [u8; 3],
    pub accent: [u8; 3],
}

impl Colours {
    /// The Liquid glass palette's.
    pub fn glass() -> Self {
        let p = fb_theme::look::Palette::glass();
        let rgb = |c: [u8; 4]| [c[0], c[1], c[2]];
        Self {
            ground: rgb(p.ground),
            ink: rgb(p.text),
            accent: rgb(p.accent),
        }
    }
}

/// The window-sized, opaque picture (straight RGBA) behind the glass.
pub fn ground(wall: Option<&Rgba>, place: Place, col: Colours) -> Option<(Rgba, Source)> {
    let (ww, wh) = (place.win.2, place.win.3);
    if ww == 0 || wh == 0 || ww > newtab_art::SIDE_MAX || wh > newtab_art::SIDE_MAX {
        return None;
    }
    if let Some(w) = wall
        && let Some(img) = from_wallpaper(w, place, col)
    {
        return Some((img, Source::Wallpaper));
    }
    let pal = newtab_art::Palette {
        ground: col.ground,
        ink: col.ink,
        accent: col.accent,
    };
    let mut img = newtab_art::render(
        newtab_art::Kind::Aurora,
        ww,
        wh,
        newtab_art::STILL_STEP,
        &pal,
    )?;
    img.pixels.chunks_exact_mut(4).for_each(|p| p[3] = 255);
    Some((img, Source::Aurora))
}

/// The wallpaper in "fill" mode, cut at the window, blurred and dimmed.
fn from_wallpaper(w: &Rgba, place: Place, col: Colours) -> Option<Rgba> {
    let (iw, ih) = (w.width as usize, w.height as usize);
    if iw == 0 || ih == 0 || w.pixels.len() != iw * ih * 4 {
        return None;
    }
    let (mx, my, mw, mh) = place.mon;
    let (wx, wy, ww, wh) = place.win;
    if mw == 0 || mh == 0 {
        return None;
    }
    // Fill: scale to cover the monitor, centred.
    let k = (mw as f32 / iw as f32).max(mh as f32 / ih as f32);
    let (ox, oy) = (
        (mw as f32 - iw as f32 * k) / 2.0,
        (mh as f32 - ih as f32 * k) / 2.0,
    );
    let (lw, lh) = (ww.div_ceil(LOW) as usize, wh.div_ceil(LOW) as usize);
    let mut low = vec![0u8; lw * lh * 4];
    // Each low pixel is the mean of a 2 by 2 spread of samples over the LOW by LOW box it covers.
    for y in 0..lh {
        for x in 0..lw {
            let mut acc = [0f32; 3];
            for (sx, sy) in [(0.25, 0.25), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)] {
                let px = wx as f32 - mx as f32 + (x as f32 + sx) * LOW as f32;
                let py = wy as f32 - my as f32 + (y as f32 + sy) * LOW as f32;
                let (u, v) = ((px - ox) / k, (py - oy) / k);
                let c = sample(&w.pixels, iw, ih, u, v);
                for i in 0..3 {
                    acc[i] += c[i] * 0.25;
                }
            }
            let o = (y * lw + x) * 4;
            for i in 0..3 {
                low[o + i] = acc[i].round().clamp(0.0, 255.0) as u8;
            }
            low[o + 3] = 255;
        }
    }
    blur(&mut low, lw, lh, SIGMA_LOW);
    // Dim a bright picture towards the target brightness, then mix in the theme's ground.
    let mean = low
        .chunks_exact(4)
        .map(|p| 0.2126 * f32::from(p[0]) + 0.7152 * f32::from(p[1]) + 0.0722 * f32::from(p[2]))
        .sum::<f32>()
        / (lw * lh) as f32
        / 255.0;
    let dim = (TARGET_LUMA / mean.max(0.01)).clamp(MIN_DIM, 1.0);
    let g = col.ground.map(f32::from);
    for p in low.chunks_exact_mut(4) {
        for i in 0..3 {
            let v = f32::from(p[i]) * dim;
            p[i] = (v + (g[i] - v) * GROUND_MIX).round().clamp(0.0, 255.0) as u8;
        }
    }
    Some(upscale(&low, lw, lh, ww as usize, wh as usize))
}

/// A bilinear sample of the source at (`u`, `v`) in its pixels, edges held.
fn sample(px: &[u8], w: usize, h: usize, u: f32, v: f32) -> [f32; 3] {
    let (gx, gy) = (u - 0.5, v - 0.5);
    let (x0, y0) = (gx.floor(), gy.floor());
    let (tx, ty) = (gx - x0, gy - y0);
    let cl = |a: f32, m: usize| (a as i64).clamp(0, m as i64 - 1) as usize;
    let (xa, xb, ya, yb) = (cl(x0, w), cl(x0 + 1.0, w), cl(y0, h), cl(y0 + 1.0, h));
    let mut out = [0f32; 3];
    for (i, o) in out.iter_mut().enumerate() {
        let g = |x: usize, y: usize| f32::from(px[(y * w + x) * 4 + i]);
        let top = g(xa, ya) + (g(xb, ya) - g(xa, ya)) * tx;
        let bot = g(xa, yb) + (g(xb, yb) - g(xa, yb)) * tx;
        *o = top + (bot - top) * ty;
    }
    out
}

/// Three box passes, across then down: close to a Gaussian.
fn blur(px: &mut [u8], w: usize, h: usize, sigma: f32) {
    let wd = (4.0 * sigma * sigma + 1.0).sqrt();
    let r = (((wd - 1.0) / 2.0).round() as usize).max(1);
    let mut tmp = vec![0u8; px.len()];
    for _ in 0..3 {
        pass(px, &mut tmp, w, h, r, true);
        pass(&tmp, px, w, h, r, false);
    }
}

/// One box pass of radius `r` along a row (`across`) or a column.
fn pass(src: &[u8], dst: &mut [u8], w: usize, h: usize, r: usize, across: bool) {
    let (len, lines) = if across { (w, h) } else { (h, w) };
    let n = (2 * r + 1) as u32;
    let at = |line: usize, i: i64| {
        let i = i.clamp(0, len as i64 - 1) as usize;
        if across {
            (line * w + i) * 4
        } else {
            (i * w + line) * 4
        }
    };
    for line in 0..lines {
        for c in 0..3 {
            let mut sum: u32 = (-(r as i64)..=r as i64)
                .map(|i| u32::from(src[at(line, i) + c]))
                .sum();
            for i in 0..len {
                let o = at(line, i as i64);
                dst[o + c] = ((sum + n / 2) / n) as u8;
                sum += u32::from(src[at(line, i as i64 + r as i64 + 1) + c]);
                sum -= u32::from(src[at(line, i as i64 - r as i64) + c]);
            }
        }
        for i in 0..len {
            dst[at(line, i as i64) + 3] = 255;
        }
    }
}

/// The low-resolution copy scaled up to `w` by `h` with a bilinear blend.
fn upscale(low: &[u8], lw: usize, lh: usize, w: usize, h: usize) -> Rgba {
    let mut pixels = vec![255u8; w * h * 4];
    let (kx, ky) = (lw as f32 / w as f32, lh as f32 / h as f32);
    for y in 0..h {
        let fy = ((y as f32 + 0.5) * ky - 0.5).max(0.0);
        let y0 = (fy as usize).min(lh - 1);
        let y1 = (y0 + 1).min(lh - 1);
        let ty = fy - y0 as f32;
        for x in 0..w {
            let fx = ((x as f32 + 0.5) * kx - 0.5).max(0.0);
            let x0 = (fx as usize).min(lw - 1);
            let x1 = (x0 + 1).min(lw - 1);
            let tx = fx - x0 as f32;
            let o = (y * w + x) * 4;
            for c in 0..3 {
                let g = |xx: usize, yy: usize| f32::from(low[(yy * lw + xx) * 4 + c]);
                let top = g(x0, y0) + (g(x1, y0) - g(x0, y0)) * tx;
                let bot = g(x0, y1) + (g(x1, y1) - g(x0, y1)) * tx;
                pixels[o + c] = (top + (bot - top) * ty).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    Rgba {
        width: w as u32,
        height: h as u32,
        pixels,
    }
}

/// The desktop wallpaper, read from the one file Windows names for it (None: no wallpaper, a kind of file we do not
/// read, or a read that failed). Blocks (file read, decode): call it from a thread.
#[cfg(windows)]
pub fn read_desktop_wallpaper() -> Option<Rgba> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SPI_GETDESKWALLPAPER, SystemParametersInfoW,
    };
    let mut buf = [0u16; 520];
    // SAFETY: the buffer is the size the call is told.
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETDESKWALLPAPER,
            buf.len() as u32,
            buf.as_mut_ptr().cast(),
            0,
        )
    };
    if ok == 0 {
        return None;
    }
    let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    if n == 0 {
        return None;
    }
    let path = std::path::PathBuf::from(
        <std::ffi::OsString as std::os::windows::ffi::OsStringExt>::from_wide(&buf[..n]),
    );
    read_picture(&path)
}

#[cfg(not(windows))]
pub fn read_desktop_wallpaper() -> Option<Rgba> {
    None
}

/// A PNG or JPEG file as a picture of at most [`WALLPAPER_SIDE`] on its longer side.
pub fn read_picture(path: &std::path::Path) -> Option<Rgba> {
    let file = std::fs::File::open(path).ok()?;
    let bytes = fb_guard::read_capped(file, crate::newtab_picture::SOURCE_MAX).ok()?;
    let img = crate::newtab_picture::decode(&bytes).ok()?;
    Some(crate::png_image::shrink(img, WALLPAPER_SIDE))
}

/// The monitor's box and the window's, in screen pixels, for a window handle.
#[cfg(windows)]
pub fn place_of(hwnd: isize) -> Option<Place> {
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::Foundation::{HWND, RECT};
    use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
    use windows_sys::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::GetClientRect;
    let h = hwnd as HWND;
    // SAFETY: plain queries on our own window.
    unsafe {
        let mon = MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST);
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(mon, &raw mut mi) == 0 {
            return None;
        }
        let mut rc: RECT = std::mem::zeroed();
        if GetClientRect(h, &raw mut rc) == 0 {
            return None;
        }
        let mut o = POINT { x: 0, y: 0 };
        if ClientToScreen(h, &raw mut o) == 0 {
            return None;
        }
        let m = mi.rcMonitor;
        Some(Place {
            mon: (
                m.left,
                m.top,
                (m.right - m.left).max(0) as u32,
                (m.bottom - m.top).max(0) as u32,
            ),
            win: (
                o.x,
                o.y,
                (rc.right - rc.left).max(0) as u32,
                (rc.bottom - rc.top).max(0) as u32,
            ),
        })
    }
}

#[cfg(not(windows))]
pub fn place_of(_hwnd: isize) -> Option<Place> {
    None
}
