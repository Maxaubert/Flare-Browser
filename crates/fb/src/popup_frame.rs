//! The toolbar popup's frame (PR 17): rounded corners, a 1 px border and a soft shadow around the popup's view, as
//! Zen, Firefox and Chrome draw their extension popups (Max on 2026-12-06: in Flare Browser it was "a flat rectangle").
//!
//! The popup's view is a child window of the main window (spec section 3), and Windows gives rounded corners and a
//! shadow (the DWM corner preference) to top-level windows only. Slint cannot draw the shadow either: the page's view
//! covers that area. So the frame is two parts:
//! - The view's own window gets a rounded window region: its corners are cut. That is the engine's window, so
//!   `fb-web` puts it on (`WebBackend::set_view_corners`, asked by the shell as the popup shows).
//! - A layered window owned by the main window (so always just above it, as the still's cover in `still_cover.rs`),
//!   the popup's box plus a margin for the shadow, draws the border and the shadow with per-pixel alpha
//!   ([`pixels`]). Inside the border it is fully clear, and it takes no clicks (`WS_EX_TRANSPARENT`), no keys and
//!   never the focus (`WS_EX_NOACTIVATE`), so the popup under it is used as before.
//!
//! The frame follows the popup's box (its size follows the page, PR 17) and goes when the popup closes or hides. A
//! moved main window hides it at once (a subclass of the main window sees the move): the popup's view moves with
//! the window, the frame would not, and the popup closes on the window's next position check.

use std::cell::Cell;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, ClientToScreen,
    CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, HGDIOBJ,
    ReleaseDC, ScreenToClient, SelectObject,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GW_OWNER, GWL_EXSTYLE, GetWindow,
    GetWindowLongPtrW, GetWindowRect, IsWindowVisible, RegisterClassW, SW_HIDE, SW_SHOWNOACTIVATE,
    ShowWindow, ULW_ALPHA, UpdateLayeredWindow, WM_NCDESTROY, WM_WINDOWPOSCHANGED, WNDCLASSW,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT, WS_POPUP,
};

use fb_win::popup_look::{geometry, pixels};

/// The id of the main window's subclass that hides the frame on a move.
const MOVE_ID: usize = 0x4642_5046;

thread_local! {
    /// The client area's top left corner on the screen the shown frame was placed for.
    static PLACED_AT: Cell<(i32, i32)> = const { Cell::new((i32::MIN, i32::MIN)) };
}

/// The top left corner of `owner`'s client area on the screen.
fn client_origin(owner: HWND) -> Option<(i32, i32)> {
    let mut p = POINT { x: 0, y: 0 };
    // SAFETY: a plain query on a window of this process; `p` is a valid in-out value.
    (unsafe { ClientToScreen(owner, &raw mut p) } != 0).then_some((p.x, p.y))
}

/// The main window's subclass while a frame shows: a move of its client area hides the frame at once. Only the
/// frame window is touched (no app state), since the message comes inside the app's own calls too.
unsafe extern "system" fn move_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    data: usize,
) -> LRESULT {
    if msg == WM_WINDOWPOSCHANGED
        && client_origin(hwnd).is_some_and(|at| at != PLACED_AT.with(Cell::get))
    {
        // SAFETY: `data` is the frame window this subclass was put on for; it is removed before that window goes.
        unsafe { ShowWindow(data as HWND, SW_HIDE) };
    }
    if msg == WM_NCDESTROY {
        // SAFETY: removes this subclass before the window goes, as comctl32 asks.
        unsafe { RemoveWindowSubclass(hwnd, Some(move_proc), MOVE_ID) };
    }
    // SAFETY: the next procedure in the chain, with the message as it came.
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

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
    owner: HWND,
    /// The popup's box it was drawn for (client px of the owner) and the scale.
    pub rect: (i32, i32, i32, i32),
    pub scale: f32,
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
            owner: owner_h,
            rect: (0, 0, 0, 0),
            scale: 0.0,
        };
        if let Err(e) = f.update(owner, rect, scale) {
            f.close();
            return Err(e);
        }
        // SAFETY: our own window; the subclass on our own main window, from its thread, its data that window.
        unsafe {
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            SetWindowSubclass(owner_h, Some(move_proc), MOVE_ID, hwnd as usize);
        }
        Ok(f)
    }

    /// Follows the popup box `rect` (client px of `owner`): drawn again when the box or the scale changed.
    pub fn update(
        &mut self,
        owner: isize,
        rect: (i32, i32, i32, i32),
        scale: f32,
    ) -> Result<(), &'static str> {
        if rect == self.rect && (scale - self.scale).abs() <= f32::EPSILON {
            return Ok(());
        }
        let (x, y, w, h) = rect;
        let (_, m) = geometry(scale);
        let Some(origin) = client_origin(owner as HWND) else {
            return Err("no-place");
        };
        let at = POINT {
            x: origin.0 + x - m,
            y: origin.1 + y - m,
        };
        let (fw, fh, px) = pixels(w, h, scale);
        layered(self.hwnd, at, fw, fh, &px)?;
        PLACED_AT.with(|p| p.set(origin));
        self.rect = rect;
        self.scale = scale;
        Ok(())
    }

    /// What the e2e reads: the frame window's box (screen px), its owner, its extended style, and the view's
    /// rounded region's box (`region`, window px of the view, from the web backend), when it has one.
    pub fn facts(&self, owner: isize, region: Option<[i32; 4]>) -> serde_json::Value {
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
            let rounded = region.is_some();
            let region = region.map(|b| serde_json::json!({"box": b}));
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
                "rounded": rounded,
                "view_region": region,
            })
        }
    }

    pub fn close(self) {
        // SAFETY: the subclass put on our own main window in `show` (removing one that is not there does nothing);
        // our own window, made in `show`.
        unsafe {
            RemoveWindowSubclass(self.owner, Some(move_proc), MOVE_ID);
            DestroyWindow(self.hwnd);
        }
    }
}

/// Puts `px` (premultiplied BGRA, `w` by `h`) on the layered window at `at` (screen px).
pub(crate) fn layered(
    hwnd: HWND,
    at: POINT,
    w: i32,
    h: i32,
    px: &[u8],
) -> Result<(), &'static str> {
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
