//! The still's cover (PR 15): a window of its own that shows the page's still over the page area while the page's
//! view hides, until the main window's own drawing of the still is on screen there.
//!
//! Why: the page's view is a child window. The main window draws nothing under it while it shows, so the moment
//! the view hides, the page area shows what the main window last painted there: nothing (black) on the first
//! overlay after the start, the page of the overlay before later. That lasted until the still's first frame (Max on
//! 2026-12-06: "the first time i open the search it flashes the screen"). Drawn too soon after the hide, the frame
//! can even be lost for a while. The cover is a layered pop-up owned by the main window (so always above it), filled
//! with the still before the view hides; it takes no clicks, no keys and never the focus. It goes once the main
//! window's page area holds the still (read back from the window's own pixels at a few points), or after
//! [`COVER_MAX`].

use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{HWND, POINT, SIZE};
use windows_sys::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, ClientToScreen,
    CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, GetPixel,
    HGDIOBJ, ReleaseDC, SelectObject,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassW, SW_SHOWNOACTIVATE, ShowWindow,
    ULW_ALPHA, UpdateLayeredWindow, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TRANSPARENT, WS_POPUP,
};

/// The longest a cover stays (it goes earlier once the main window shows the still).
pub const COVER_MAX: Duration = Duration::from_millis(1000);

/// The still's pixels, 32-bit BGRA rows top down, as GDI takes them.
pub struct StillPixels {
    pub w: i32,
    pub h: i32,
    pub bgra: Vec<u8>,
}

impl StillPixels {
    pub fn of(img: &slint::Image) -> Option<StillPixels> {
        let px = img.to_rgba8()?;
        let w = i32::try_from(px.width()).ok()?;
        let h = i32::try_from(px.height()).ok()?;
        let mut bgra = Vec::with_capacity(px.as_slice().len() * 4);
        for p in px.as_slice() {
            bgra.extend_from_slice(&[p.b, p.g, p.r, 255]);
        }
        (w > 0 && h > 0).then_some(StillPixels { w, h, bgra })
    }

    /// The pixel at (x, y) as (r, g, b).
    fn at(&self, x: i32, y: i32) -> Option<[u8; 3]> {
        let i = usize::try_from((y * self.w + x) * 4).ok()?;
        let p = self.bgra.get(i..i + 3)?;
        Some([p[2], p[1], p[0]])
    }
}

/// A shown cover.
pub struct Cover {
    hwnd: HWND,
    pub shown_at: Instant,
    /// Points of the main window's client area (physical px) and the still's colour there.
    checks: Vec<(i32, i32, [u8; 3])>,
}

/// The points read back to see that the main window shows the still: near the page area's left and right edges (the
/// centered bar's column is left alone), at a fifth, half and four fifths of its height.
pub fn check_points(x: i32, y: i32, w: i32, h: i32) -> Vec<(i32, i32)> {
    let mut v = Vec::new();
    for fx in [0.03, 0.97] {
        for fy in [0.2, 0.5, 0.8] {
            v.push((
                x + (f64::from(w) * fx) as i32,
                y + (f64::from(h) * fy) as i32,
            ));
        }
    }
    v
}

/// Is `got` the still's `want` there, maybe under the overlay's dim (black at up to 32 %, a little more allowed)?
pub fn shows(got: [u8; 3], want: [u8; 3]) -> bool {
    got.iter().zip(want).all(|(&g, w)| {
        let (g, w) = (f64::from(g), f64::from(w));
        g <= w + 6.0 && g >= w * 0.6 - 6.0
    })
}

const CLASS: &[u16] = &[
    b'F' as u16,
    b'b' as u16,
    b'S' as u16,
    b't' as u16,
    b'i' as u16,
    b'l' as u16,
    b'l' as u16,
    b'C' as u16,
    b'o' as u16,
    b'v' as u16,
    b'e' as u16,
    b'r' as u16,
    0,
];

impl Cover {
    /// Shows the still over the page area `(x, y, w, h)` (client px of `owner`), now. None when the window could not
    /// be made (the view then hides as before).
    pub fn show(
        owner: isize,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        still: &StillPixels,
    ) -> Option<Cover> {
        if w <= 0 || h <= 0 || still.w != w || still.h != h {
            return None;
        }
        let owner = owner as HWND;
        // SAFETY: plain Win32 calls on a window and GDI objects made here; every object made is let go before the
        // return, the window by `close` (or here on failure). The pixel copy stays inside the DIB's `w * h * 4`.
        unsafe {
            let inst = GetModuleHandleW(std::ptr::null());
            let class = WNDCLASSW {
                lpfnWndProc: Some(DefWindowProcW),
                hInstance: inst,
                lpszClassName: CLASS.as_ptr(),
                ..std::mem::zeroed()
            };
            // A second register fails harmlessly (the class exists).
            RegisterClassW(&raw const class);
            let mut at = POINT { x, y };
            ClientToScreen(owner, &raw mut at);
            let hwnd = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                CLASS.as_ptr(),
                std::ptr::null(),
                WS_POPUP,
                at.x,
                at.y,
                w,
                h,
                owner,
                std::ptr::null_mut(),
                inst,
                std::ptr::null(),
            );
            if hwnd.is_null() {
                return None;
            }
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
            let ok = !bmp.is_null() && !bits.is_null();
            if ok {
                std::ptr::copy_nonoverlapping(
                    still.bgra.as_ptr(),
                    bits.cast::<u8>(),
                    still.bgra.len(),
                );
                let old = SelectObject(dc, bmp as HGDIOBJ);
                let size = SIZE { cx: w, cy: h };
                let src = POINT { x: 0, y: 0 };
                let blend = BLENDFUNCTION {
                    BlendOp: u8::try_from(AC_SRC_OVER).unwrap_or(0),
                    BlendFlags: 0,
                    SourceConstantAlpha: 255,
                    AlphaFormat: u8::try_from(AC_SRC_ALPHA).unwrap_or(1),
                };
                UpdateLayeredWindow(
                    hwnd,
                    screen,
                    &raw const at,
                    &raw const size,
                    dc,
                    &raw const src,
                    0,
                    &raw const blend,
                    ULW_ALPHA,
                );
                SelectObject(dc, old);
                DeleteObject(bmp as HGDIOBJ);
            }
            DeleteDC(dc);
            ReleaseDC(std::ptr::null_mut(), screen);
            if !ok {
                DestroyWindow(hwnd);
                return None;
            }
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            let checks = check_points(0, 0, w, h)
                .into_iter()
                .filter_map(|(px, py)| still.at(px, py).map(|c| (x + px, y + py, c)))
                .collect();
            Some(Cover {
                hwnd,
                shown_at: Instant::now(),
                checks,
            })
        }
    }

    /// The main window `owner` shows the still in its page area now (read back from its own pixels).
    pub fn landed(&self, owner: isize) -> bool {
        let owner = owner as HWND;
        // SAFETY: a DC of our own live window, let go below; GetPixel reads one pixel.
        unsafe {
            let dc = GetDC(owner);
            if dc.is_null() {
                return false;
            }
            let all = self.checks.iter().all(|&(x, y, want)| {
                let c = GetPixel(dc, x, y);
                let got = [
                    (c & 0xff) as u8,
                    ((c >> 8) & 0xff) as u8,
                    ((c >> 16) & 0xff) as u8,
                ];
                c != u32::MAX && shows(got, want)
            });
            ReleaseDC(owner, dc);
            all
        }
    }

    pub fn close(self) {
        // SAFETY: our own window, made in `show`.
        unsafe {
            DestroyWindow(self.hwnd);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{check_points, shows};

    #[test]
    fn the_still_is_known_under_the_dim_and_black_is_not_it() {
        let green = [0x1f, 0xa0, 0x40];
        assert!(shows(green, green));
        // Under the overlay's dim (black at 32 %).
        assert!(shows([0x15, 0x6d, 0x2b], green));
        // The bare area, or the page of the overlay before.
        assert!(!shows([0, 0, 0], green));
        assert!(!shows([0xc0, 0x20, 0x8c], green));
        // A black page's still is black.
        assert!(shows([0, 0, 0], [0, 0, 0]));
    }

    #[test]
    fn the_points_stay_near_the_edges_of_the_page_area() {
        let p = check_points(100, 50, 1000, 800);
        assert_eq!(p.len(), 6);
        for (x, y) in p {
            assert!((100..1100).contains(&x) && (50..850).contains(&y));
            assert!(!(400..800).contains(&x), "outside the bar's column: {x}");
        }
    }
}
