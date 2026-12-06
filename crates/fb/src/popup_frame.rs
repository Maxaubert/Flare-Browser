//! The toolbar popup's frame (PR 17): rounded corners, a 1 px border and a soft shadow around the popup's view, as
//! Zen, Firefox and Chrome draw their extension popups (Max on 2026-12-06: in Flare Browser it was "a flat rectangle").
//!
//! The popup's view is a child window of the main window (spec section 3), and Windows gives rounded corners and a
//! shadow (the DWM corner preference) to top-level windows only. Slint cannot draw the shadow either: the page's view
//! covers that area. So the frame is two parts:
//! - The view's own window gets a rounded window region ([`round_view`]): its corners are cut.
//! - A layered window owned by the main window (so always just above it, as the still's cover in `still_cover.rs`),
//!   the popup's box plus a margin for the shadow, draws the border and the shadow with per-pixel alpha
//!   ([`pixels`]). Inside the border it is fully clear, and it takes no clicks (`WS_EX_TRANSPARENT`), no keys and
//!   never the focus (`WS_EX_NOACTIVATE`), so the popup under it is used as before.
//!
//! The frame follows the popup's box (its size follows the page, PR 17) and goes when the popup closes or hides.

use windows_sys::Win32::Foundation::{HWND, LPARAM, POINT, RECT, SIZE};
use windows_sys::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, ClientToScreen,
    CreateCompatibleDC, CreateDIBSection, CreateRoundRectRgn, DIB_RGB_COLORS, DeleteDC,
    DeleteObject, GetDC, GetWindowRgnBox, HGDIOBJ, ReleaseDC, ScreenToClient, SelectObject,
    SetWindowRgn,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, EnumChildWindows, GW_OWNER, GWL_EXSTYLE,
    GetParent, GetWindow, GetWindowLongPtrW, GetWindowRect, IsWindowVisible, RegisterClassW,
    SW_SHOWNOACTIVATE, ShowWindow, ULW_ALPHA, UpdateLayeredWindow, WNDCLASSW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT, WS_POPUP,
};

use fb_win::popup_look::{geometry, pixels};

const CLASS: &[u16] = &[
    b'F' as u16,
    b'b' as u16,
    b'P' as u16,
    b'o' as u16,
    b'p' as u16,
    b'u' as u16,
    b'p' as u16,
    b'F' as u16,
    b'r' as u16,
    b'a' as u16,
    b'm' as u16,
    b'e' as u16,
    0,
];

/// A shown frame.
pub struct Frame {
    hwnd: HWND,
    /// The popup's box it was drawn for (client px of the owner) and the scale.
    pub rect: (i32, i32, i32, i32),
    pub scale: f32,
    /// The popup view's window got its rounded region.
    pub rounded: bool,
}

impl Frame {
    /// Shows a frame around the popup box `(x, y, w, h)` (client px of `owner`), or Err with why not.
    pub fn show(
        owner: isize,
        rect: (i32, i32, i32, i32),
        scale: f32,
    ) -> Result<Frame, &'static str> {
        let owner_h = owner as HWND;
        // SAFETY: a plain window made here and owned by our own live window; class registered once (a second
        // register fails harmlessly).
        let hwnd = unsafe {
            let inst = GetModuleHandleW(std::ptr::null());
            let class = WNDCLASSW {
                lpfnWndProc: Some(DefWindowProcW),
                hInstance: inst,
                lpszClassName: CLASS.as_ptr(),
                ..std::mem::zeroed()
            };
            RegisterClassW(&raw const class);
            CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                CLASS.as_ptr(),
                std::ptr::null(),
                WS_POPUP,
                0,
                0,
                1,
                1,
                owner_h,
                std::ptr::null_mut(),
                inst,
                std::ptr::null(),
            )
        };
        if hwnd.is_null() {
            return Err("no-window");
        }
        let mut f = Frame {
            hwnd,
            rect: (0, 0, 0, 0),
            scale: 0.0,
            rounded: false,
        };
        if let Err(e) = f.update(owner, rect, scale) {
            f.close();
            return Err(e);
        }
        // SAFETY: our own window.
        unsafe {
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
        Ok(f)
    }

    /// Follows the popup box `rect` (client px of `owner`): drawn again when the box or the scale changed. The view's
    /// window gets its rounded corners again (also when nothing changed: the view's window may take its new box
    /// a moment after it was asked to).
    pub fn update(
        &mut self,
        owner: isize,
        rect: (i32, i32, i32, i32),
        scale: f32,
    ) -> Result<(), &'static str> {
        if rect == self.rect && (scale - self.scale).abs() <= f32::EPSILON {
            self.rounded = round_view(owner, rect, scale);
            return Ok(());
        }
        let (x, y, w, h) = rect;
        let (_, m) = geometry(scale);
        let mut at = POINT { x: x - m, y: y - m };
        // SAFETY: our own live owner window.
        if unsafe { ClientToScreen(owner as HWND, &raw mut at) } == 0 {
            return Err("no-place");
        }
        let (fw, fh, px) = pixels(w, h, scale);
        layered(self.hwnd, at, fw, fh, &px)?;
        self.rect = rect;
        self.scale = scale;
        self.rounded = round_view(owner, rect, scale);
        Ok(())
    }

    /// What the e2e reads: the frame window's box (screen px), its owner, its extended style, and the view's
    /// rounded region's box (window px of the view), when it has one.
    pub fn facts(&self, owner: isize) -> serde_json::Value {
        // SAFETY: plain queries on our own window and the owner's children.
        unsafe {
            let mut r: RECT = std::mem::zeroed();
            GetWindowRect(self.hwnd, &raw mut r);
            let ex = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE) as u32;
            let owned = GetWindow(self.hwnd, GW_OWNER) as isize == owner;
            let mut tl = POINT {
                x: r.left,
                y: r.top,
            };
            ScreenToClient(owner as HWND, &raw mut tl);
            let region = view_window(owner, self.rect).and_then(|v| {
                let mut b: RECT = std::mem::zeroed();
                // COMPLEXREGION is 3: a rounded region is never a plain box.
                let kind = GetWindowRgnBox(v, &raw mut b);
                (kind > 1).then(
                    || serde_json::json!({"kind": kind, "box": [b.left, b.top, b.right, b.bottom]}),
                )
            });
            let (radius, margin) = geometry(self.scale);
            serde_json::json!({
                "hwnd": self.hwnd as isize,
                "client_box": [tl.x, tl.y, r.right - r.left, r.bottom - r.top],
                "popup_box": [self.rect.0, self.rect.1, self.rect.2, self.rect.3],
                "margin": margin,
                "radius": radius,
                "owned": owned,
                "visible": IsWindowVisible(self.hwnd) != 0,
                "layered": ex & WS_EX_LAYERED != 0,
                "click_through": ex & WS_EX_TRANSPARENT != 0,
                "no_activate": ex & WS_EX_NOACTIVATE != 0,
                "rounded": self.rounded,
                "view_region": region,
            })
        }
    }

    pub fn close(self) {
        // SAFETY: our own window, made in `show`.
        unsafe {
            DestroyWindow(self.hwnd);
        }
    }
}

/// Puts `px` (premultiplied BGRA, `w` by `h`) on the layered window at `at` (screen px).
fn layered(hwnd: HWND, at: POINT, w: i32, h: i32, px: &[u8]) -> Result<(), &'static str> {
    // SAFETY: GDI objects made here and let go before the return; the copy stays inside the DIB's `w * h * 4`
    // (`px` is exactly that long, checked).
    unsafe {
        if px.len() != usize::try_from(w).unwrap_or(0) * usize::try_from(h).unwrap_or(0) * 4 {
            return Err("no-picture");
        }
        let screen = GetDC(std::ptr::null_mut());
        if screen.is_null() {
            return Err("no-dc");
        }
        let dc = CreateCompatibleDC(screen);
        let mut ok = false;
        if !dc.is_null() {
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
            if !bmp.is_null() && !bits.is_null() {
                std::ptr::copy_nonoverlapping(px.as_ptr(), bits.cast::<u8>(), px.len());
                let old = SelectObject(dc, bmp as HGDIOBJ);
                let size = SIZE { cx: w, cy: h };
                let src = POINT { x: 0, y: 0 };
                let blend = BLENDFUNCTION {
                    BlendOp: u8::try_from(AC_SRC_OVER).unwrap_or(0),
                    BlendFlags: 0,
                    SourceConstantAlpha: 255,
                    AlphaFormat: u8::try_from(AC_SRC_ALPHA).unwrap_or(1),
                };
                ok = UpdateLayeredWindow(
                    hwnd,
                    screen,
                    &raw const at,
                    &raw const size,
                    dc,
                    &raw const src,
                    0,
                    &raw const blend,
                    ULW_ALPHA,
                ) != 0;
                SelectObject(dc, old);
            }
            if !bmp.is_null() {
                DeleteObject(bmp as HGDIOBJ);
            }
            DeleteDC(dc);
        }
        ReleaseDC(std::ptr::null_mut(), screen);
        if ok { Ok(()) } else { Err("no-picture") }
    }
}

/// Is the window box `got` the popup's box `want` (both `(x, y, w, h)`, client px), within 2 px per edge (the
/// controller rounds)?
pub fn same_box(want: (i32, i32, i32, i32), got: (i32, i32, i32, i32)) -> bool {
    let near = |a: i32, b: i32| (a - b).abs() <= 2;
    near(want.0, got.0)
        && near(want.1, got.1)
        && near(want.0 + want.2, got.0 + got.2)
        && near(want.1 + want.3, got.1 + got.3)
}

/// The popup view's window: the owner's shown child window with the popup's box.
fn view_window(owner: isize, rect: (i32, i32, i32, i32)) -> Option<HWND> {
    struct Acc {
        parent: HWND,
        want: (i32, i32, i32, i32),
        found: Option<HWND>,
    }
    unsafe extern "system" fn each(hwnd: HWND, lparam: LPARAM) -> i32 {
        // SAFETY: `lparam` is the `&mut Acc` passed below, alive for the whole enumeration on this thread.
        let acc = unsafe { &mut *(lparam as *mut Acc) };
        // SAFETY: plain window queries on a handle the enumeration just gave.
        unsafe {
            if GetParent(hwnd) != acc.parent || IsWindowVisible(hwnd) == 0 {
                return 1;
            }
            let mut r: RECT = std::mem::zeroed();
            if GetWindowRect(hwnd, &raw mut r) == 0 {
                return 1;
            }
            let mut tl = POINT {
                x: r.left,
                y: r.top,
            };
            ScreenToClient(acc.parent, &raw mut tl);
            if same_box(acc.want, (tl.x, tl.y, r.right - r.left, r.bottom - r.top)) {
                acc.found = Some(hwnd);
                return 0;
            }
        }
        1
    }
    let mut acc = Acc {
        parent: owner as HWND,
        want: rect,
        found: None,
    };
    // SAFETY: `acc` outlives the call and the callback only runs inside it, on this thread.
    unsafe {
        EnumChildWindows(
            owner as HWND,
            Some(each),
            std::ptr::addr_of_mut!(acc) as LPARAM,
        );
    }
    acc.found
}

/// Gives the popup view's window rounded corners (a window region). False when its window is not found or the
/// region was refused.
fn round_view(owner: isize, rect: (i32, i32, i32, i32), scale: f32) -> bool {
    let Some(view) = view_window(owner, rect) else {
        return false;
    };
    let (r, _) = geometry(scale);
    let d = (r * 2.0).round() as i32;
    // SAFETY: a region made here; on success the system owns it, on failure it is let go here.
    unsafe {
        let mut wr: RECT = std::mem::zeroed();
        GetWindowRect(view, &raw mut wr);
        let rgn = CreateRoundRectRgn(0, 0, wr.right - wr.left + 1, wr.bottom - wr.top + 1, d, d);
        if rgn.is_null() {
            return false;
        }
        if SetWindowRgn(view, rgn, 1) == 0 {
            DeleteObject(rgn as HGDIOBJ);
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_view_window_is_found_within_two_pixels() {
        assert!(same_box((10, 20, 300, 400), (10, 20, 300, 400)));
        assert!(same_box((10, 20, 300, 400), (11, 19, 301, 400)));
        assert!(!same_box((10, 20, 300, 400), (10, 20, 360, 480)));
    }
}
