//! Records what the app's window really shows (PR 15): `PrintWindow` with full content, as DWM composes it (the
//! page's own child window included), every few ms on a thread of its own, while the test drives the app. The Slint
//! snapshot hook draws only Slint's scene, never the page's view, so it cannot see a page area left bare between
//! the view's hide and the still's first frame. Works on the parked window (it is never on screen).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::Duration;

use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS,
    DeleteDC, DeleteObject, GetDC, HGDIOBJ, ReleaseDC, SelectObject,
};
use windows_sys::Win32::Storage::Xps::PrintWindow;
use windows_sys::Win32::UI::WindowsAndMessaging::GetClientRect;

/// `PW_CLIENTONLY | PW_RENDERFULLCONTENT`: the client area, as DWM composes it.
const PW_FLAGS: u32 = 1 | 2;

/// One frame's page area, sampled on a grid outside the bar's column.
#[derive(Clone, Copy, Debug)]
pub struct Frame {
    /// Wall clock, ms since 1970 (the app's hide log uses the same clock).
    pub ms: u64,
    /// Of the samples, the share that has the page's colour (its hue, at any brightness: the dim keeps the hue).
    pub page_share: f64,
    /// The samples' mean colour.
    pub mean: [u8; 3],
}

/// Is `px` (r, g, b) the page's colour `want` in hue, at any brightness: its strongest channel is the same one and it
/// stands out from the others.
pub fn same_hue(px: [u8; 3], want: [u8; 3]) -> bool {
    let rank = |c: [u8; 3]| {
        let mut i = [0usize, 1, 2];
        i.sort_by_key(|&k| std::cmp::Reverse(c[k]));
        i
    };
    let (a, b) = (rank(px), rank(want));
    let (hi, mid) = (i32::from(px[a[0]]), i32::from(px[a[1]]));
    a[0] == b[0] && hi - mid >= 20
}

pub struct Recorder {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<Result<Vec<Frame>, String>>>,
}

/// The page area in the client area, physical pixels, and the bar's column (x from, x to) left out of the samples.
#[derive(Clone, Copy, Debug)]
pub struct Area {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub skip: (i32, i32),
}

impl Recorder {
    /// Starts recording the window `hwnd`; `want` is the page's colour.
    pub fn start(hwnd: isize, area: Area, want: [u8; 3]) -> Recorder {
        let stop = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&stop);
        let thread = std::thread::spawn(move || record(hwnd, area, want, &flag));
        Recorder {
            stop,
            thread: Some(thread),
        }
    }

    /// Stops and gives the frames.
    pub fn finish(mut self) -> Result<Vec<Frame>, String> {
        self.stop.store(true, Ordering::SeqCst);
        self.thread
            .take()
            .ok_or("no recorder")?
            .join()
            .map_err(|_| "the recorder panicked".to_string())?
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn record(hwnd: isize, a: Area, want: [u8; 3], stop: &AtomicBool) -> Result<Vec<Frame>, String> {
    let hwnd = hwnd as HWND;
    let mut rc = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    // SAFETY: a window handle (a stale one fails the call) and a RECT that lives for the call.
    if unsafe { GetClientRect(hwnd, &raw mut rc) } == 0 {
        return Err("the window's client area".into());
    }
    let (cw, ch) = (rc.right - rc.left, rc.bottom - rc.top);
    if cw <= 0 || ch <= 0 {
        return Err(format!("an empty client area {cw}x{ch}"));
    }
    // SAFETY: plain GDI calls on objects made here and let go of below; the DIB's bits live as long as the bitmap.
    unsafe {
        let screen = GetDC(std::ptr::null_mut());
        let dc = CreateCompatibleDC(screen);
        let mut bi: BITMAPINFO = std::mem::zeroed();
        bi.bmiHeader = BITMAPINFOHEADER {
            biSize: u32::try_from(std::mem::size_of::<BITMAPINFOHEADER>()).unwrap_or(40),
            biWidth: cw,
            biHeight: -ch,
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
            return Err("no bitmap for the recorder".into());
        }
        let old = SelectObject(dc, bmp as HGDIOBJ);
        let len = usize::try_from(cw * ch).unwrap_or(0) * 4;
        let px = std::slice::from_raw_parts(bits.cast::<u8>(), len);
        let mut frames = Vec::new();
        while !stop.load(Ordering::SeqCst) {
            if PrintWindow(hwnd, dc, PW_FLAGS) != 0 {
                frames.push(sample(px, cw, ch, a, want));
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        SelectObject(dc, old);
        DeleteObject(bmp as HGDIOBJ);
        DeleteDC(dc);
        ReleaseDC(std::ptr::null_mut(), screen);
        Ok(frames)
    }
}

/// Wall clock, ms since 1970.
pub fn wall_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

fn sample(px: &[u8], cw: i32, ch: i32, a: Area, want: [u8; 3]) -> Frame {
    let (mut n, mut hits, mut sum) = (0u64, 0u64, [0u64; 3]);
    let x1 = (a.x + a.w).min(cw);
    let y1 = (a.y + a.h).min(ch);
    let mut y = a.y.max(0) + 6;
    while y < y1 - 6 {
        let mut x = a.x.max(0) + 6;
        while x < x1 - 6 {
            if x < a.skip.0 || x >= a.skip.1 {
                let i = usize::try_from((y * cw + x) * 4).unwrap_or(0);
                if let Some(p) = px.get(i..i + 3) {
                    // BGRA.
                    let c = [p[2], p[1], p[0]];
                    n += 1;
                    hits += u64::from(same_hue(c, want));
                    for k in 0..3 {
                        sum[k] += u64::from(c[k]);
                    }
                }
            }
            x += 12;
        }
        y += 12;
    }
    let n1 = n.max(1);
    let mean = sum.map(|s| u8::try_from(s / n1).unwrap_or(255));
    Frame {
        ms: wall_ms(),
        page_share: if n == 0 { 0.0 } else { hits as f64 / n as f64 },
        mean,
    }
}

#[cfg(test)]
mod tests {
    use super::same_hue;

    #[test]
    fn the_page_colour_is_known_at_any_brightness() {
        let green = [0x1f, 0xa0, 0x40];
        assert!(same_hue(green, green));
        // The dim (black at 32 %) keeps the hue.
        assert!(same_hue([0x15, 0x6d, 0x2b], green));
        // The window's ground (a near grey) and another page are not it.
        assert!(!same_hue([0x1e, 0x1f, 0x22], green));
        assert!(!same_hue([0xc0, 0x20, 0x8c], green));
        assert!(!same_hue([255, 255, 255], green));
    }
}
