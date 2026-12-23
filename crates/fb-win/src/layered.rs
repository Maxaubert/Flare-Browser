//! Layered overlay windows and the 32-bit DIBs their pixels go through: one copy of the unsafe Win32 set-up that
//! the tooltip, the popup's frame, the still's cover and the glow windows share, and that the e2e runner uses for
//! its reads (audit 2026-12-07, finding 4: the same code was pasted in five places, so a fix to one missed the rest).
//!
//! An overlay is a layered pop-up owned by the app's main window (so always just above it and the page), that takes
//! no clicks (`WS_EX_TRANSPARENT`), no keys and never the focus (`WS_EX_NOACTIVATE`), and stays off the taskbar
//! (`WS_EX_TOOLWINDOW`). It is made hidden; its owner shows it without activation.

use windows_sys::Win32::Foundation::{ERROR_CLASS_ALREADY_EXISTS, GetLastError, HWND, POINT, SIZE};
use windows_sys::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
    CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, GdiFlush, GetDC,
    HBITMAP, HDC, HGDIOBJ, ReleaseDC, SelectObject,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, RegisterClassW, ULW_ALPHA, UpdateLayeredWindow, WNDCLASSW,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT, WS_POPUP,
};

/// The extended styles of every overlay: layered, click-through, never activated, off the taskbar.
pub const OVERLAY_EX_STYLE: u32 =
    WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW;

/// Makes a hidden overlay window of the class `class` (a NUL-terminated UTF-16 name; registered here at the first
/// call, a second register fails harmlessly), owned by the window `owner` (its handle as a number), at `(x, y)`
/// with the size `(w, h)` in screen px. None when the name is not NUL-terminated or the window could not be made.
/// A register that fails for another reason than "already registered" is logged.
pub fn create_overlay(
    class: &[u16],
    owner: isize,
    (x, y, w, h): (i32, i32, i32, i32),
) -> Option<HWND> {
    if class.last() != Some(&0) {
        return None;
    }
    // SAFETY: `class` is NUL-terminated (checked) and lives for the calls; the window class's procedure is the
    // default one; the window is made by and for this process, owned by the caller's window.
    let hwnd = unsafe {
        let inst = GetModuleHandleW(std::ptr::null());
        let wc = WNDCLASSW {
            lpfnWndProc: Some(DefWindowProcW),
            hInstance: inst,
            lpszClassName: class.as_ptr(),
            ..std::mem::zeroed()
        };
        if RegisterClassW(&raw const wc) == 0 {
            let err = GetLastError();
            if err != ERROR_CLASS_ALREADY_EXISTS {
                log::warn!("could not register an overlay window class (error {err})");
            }
        }
        CreateWindowExW(
            OVERLAY_EX_STYLE,
            class.as_ptr(),
            std::ptr::null(),
            WS_POPUP,
            x,
            y,
            w,
            h,
            owner as HWND,
            std::ptr::null_mut(),
            inst,
            std::ptr::null(),
        )
    };
    (!hwnd.is_null()).then_some(hwnd)
}

/// The header of a 32-bit top-down DIB of `w` by `h` (BGRA rows, the first row at the top).
pub fn dib_info(w: i32, h: i32) -> BITMAPINFO {
    // SAFETY: BITMAPINFO is plain old data; all zeroes is a valid value of it.
    let mut bi: BITMAPINFO = unsafe { std::mem::zeroed() };
    bi.bmiHeader = BITMAPINFOHEADER {
        biSize: u32::try_from(std::mem::size_of::<BITMAPINFOHEADER>()).unwrap_or(40),
        biWidth: w,
        biHeight: -h,
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB,
        // SAFETY: as above.
        ..unsafe { std::mem::zeroed() }
    };
    bi
}

/// A 32-bit top-down DIB of `w` by `h` made for `dc`, and its pixels (`w * h * 4` bytes, live as long as the
/// bitmap). Not selected into `dc`. None (and nothing left behind) when it could not be made or the size is empty.
///
/// # Safety
/// `dc` must be a live device context (a null one is allowed: the DIB is then made for the screen). The caller
/// deletes the bitmap (`DeleteObject`) once, after it is no longer selected into any DC.
pub unsafe fn dib32(dc: HDC, w: i32, h: i32) -> Option<(HBITMAP, *mut u8)> {
    if w <= 0 || h <= 0 {
        return None;
    }
    let bi = dib_info(w, h);
    let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
    // SAFETY: `bi` and `bits` live for the call; the caller vouches for `dc`.
    let bmp = unsafe {
        CreateDIBSection(
            dc,
            &raw const bi,
            DIB_RGB_COLORS,
            &raw mut bits,
            std::ptr::null_mut(),
            0,
        )
    };
    if bmp.is_null() || bits.is_null() {
        if !bmp.is_null() {
            // SAFETY: the bitmap just made, never selected, deleted once.
            unsafe { DeleteObject(bmp as HGDIOBJ) };
        }
        return None;
    }
    Some((bmp, bits.cast::<u8>()))
}

/// How a layered window's pixels are put on the screen: per-pixel alpha (premultiplied), source over.
pub fn alpha_blend() -> BLENDFUNCTION {
    BLENDFUNCTION {
        BlendOp: u8::try_from(AC_SRC_OVER).unwrap_or(0),
        BlendFlags: 0,
        SourceConstantAlpha: 255,
        AlphaFormat: u8::try_from(AC_SRC_ALPHA).unwrap_or(1),
    }
}

/// Puts `px` (premultiplied BGRA, `w` by `h`, top down) on the layered window `hwnd` with its corner at `at`
/// (screen px), through a DIB made and let go here. Err with why not: "no-picture" (the pixels are not `w * h * 4`
/// bytes, or the system refused them) or "no-dc".
pub fn put_pixels(hwnd: isize, at: POINT, w: i32, h: i32, px: &[u8]) -> Result<(), &'static str> {
    if w <= 0
        || h <= 0
        || px.len() != usize::try_from(w).unwrap_or(0) * usize::try_from(h).unwrap_or(0) * 4
    {
        return Err("no-picture");
    }
    // SAFETY: GDI objects made here and let go before the return; the copy stays inside the DIB's `w * h * 4`
    // (`px` is exactly that long, checked); `hwnd` is the caller's window (a stale one fails the call).
    unsafe {
        let screen = GetDC(std::ptr::null_mut());
        if screen.is_null() {
            return Err("no-dc");
        }
        let dc = CreateCompatibleDC(screen);
        let mut ok = false;
        if !dc.is_null() {
            if let Some((bmp, bits)) = dib32(dc, w, h) {
                std::ptr::copy_nonoverlapping(px.as_ptr(), bits, px.len());
                let old = SelectObject(dc, bmp as HGDIOBJ);
                let size = SIZE { cx: w, cy: h };
                let src = POINT { x: 0, y: 0 };
                let blend = alpha_blend();
                ok = UpdateLayeredWindow(
                    hwnd as HWND,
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
                DeleteObject(bmp as HGDIOBJ);
            }
            DeleteDC(dc);
        }
        ReleaseDC(std::ptr::null_mut(), screen);
        if ok { Ok(()) } else { Err("no-picture") }
    }
}

/// A picture kept in a DIB for a layered window that shows part of it, again and again (the tab switch's slide):
/// the DIB is made once, and each [`Canvas::show`] only tells the window which rows to show, where and how faint.
/// The pixels must be opaque (the fade is the whole window's constant alpha).
pub struct Canvas {
    dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u8,
    len: usize,
    pub w: i32,
    pub h: i32,
}

/// The bytes of a picture of `w` by `h`; None when it is empty or too large.
fn byte_len(w: i32, h: i32) -> Option<usize> {
    if w <= 0 || h <= 0 {
        return None;
    }
    (usize::try_from(w).ok()?)
        .checked_mul(usize::try_from(h).ok()?)?
        .checked_mul(4)
}

impl Canvas {
    /// Makes the DIB from `px` (BGRA, `w * h * 4` bytes, top down). None when the size or the bytes are wrong or GDI
    /// refuses.
    pub fn new(w: i32, h: i32, px: &[u8]) -> Option<Canvas> {
        if px.len() != byte_len(w, h)? {
            return None;
        }
        let mut c = Canvas::blank(w, h)?;
        c.pixels().copy_from_slice(px);
        Some(c)
    }

    /// Makes a black DIB, to be drawn through [`Canvas::pixels`]: a large picture is then written once, not made
    /// beside it and copied. None when the size is empty or GDI refuses.
    pub fn blank(w: i32, h: i32) -> Option<Canvas> {
        let len = byte_len(w, h)?;
        // SAFETY: GDI objects made here; the bitmap is selected into the DC once and both are let go in `drop`.
        unsafe {
            let dc = CreateCompatibleDC(std::ptr::null_mut());
            if dc.is_null() {
                return None;
            }
            let Some((bmp, bits)) = dib32(dc, w, h) else {
                DeleteDC(dc);
                return None;
            };
            let old = SelectObject(dc, bmp as HGDIOBJ);
            Some(Canvas {
                dc,
                bmp,
                old,
                bits,
                len,
                w,
                h,
            })
        }
    }

    /// The picture's bytes (BGRA, `w * h * 4`, top down).
    pub fn pixels(&mut self) -> &mut [u8] {
        // SAFETY: GDI may still hold calls that read the bitmap: they are done after the flush. The DIB's bits are
        // `len` bytes and live as long as the bitmap, which `self` owns and lends here to one user at a time.
        unsafe {
            GdiFlush();
            std::slice::from_raw_parts_mut(self.bits, self.len)
        }
    }

    /// Shows the picture's top left `w` by `h` part on the window `hwnd`, its corner at `at` (screen px), at `alpha`: a
    /// picture of one colour is a box of any size up to its own this way. Err with why not.
    pub fn show_part(
        &self,
        hwnd: isize,
        at: POINT,
        (w, h): (i32, i32),
        alpha: u8,
    ) -> Result<(), &'static str> {
        if w <= 0 || h <= 0 || w > self.w || h > self.h {
            return Err("no-part");
        }
        self.put(hwnd, at, SIZE { cx: w, cy: h }, 0, alpha)
    }

    /// Shows `rows` rows of the picture from row `src_y` on the window `hwnd`, its top left corner at `at` (screen
    /// px), at `alpha` (0 to 255) over what is under it. The window takes the size `w` by `rows` here, so it never
    /// leaves the box the caller put `at` in. Err with why not.
    pub fn show(
        &self,
        hwnd: isize,
        at: POINT,
        src_y: i32,
        rows: i32,
        alpha: u8,
    ) -> Result<(), &'static str> {
        if rows <= 0 || src_y < 0 || src_y + rows > self.h {
            return Err("no-rows");
        }
        let size = SIZE {
            cx: self.w,
            cy: rows,
        };
        self.put(hwnd, at, size, src_y, alpha)
    }

    /// Makes the window `hwnd` as strong as `alpha` (0 to 255) with the picture it shows already: nothing is copied.
    /// Err with why not.
    pub fn fade(hwnd: isize, alpha: u8) -> Result<(), &'static str> {
        let blend = BLENDFUNCTION {
            BlendOp: u8::try_from(AC_SRC_OVER).unwrap_or(0),
            BlendFlags: 0,
            SourceConstantAlpha: alpha,
            AlphaFormat: 0,
        };
        // SAFETY: `blend` lives for the call; with no picture, place or size given the window keeps its own; a stale
        // window handle fails the call.
        let ok = unsafe {
            UpdateLayeredWindow(
                hwnd as HWND,
                std::ptr::null_mut(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null(),
                0,
                &raw const blend,
                ULW_ALPHA,
            ) != 0
        };
        if ok { Ok(()) } else { Err("no-fade") }
    }

    fn put(
        &self,
        hwnd: isize,
        at: POINT,
        size: SIZE,
        src_y: i32,
        alpha: u8,
    ) -> Result<(), &'static str> {
        let src = POINT { x: 0, y: src_y };
        let blend = BLENDFUNCTION {
            BlendOp: u8::try_from(AC_SRC_OVER).unwrap_or(0),
            BlendFlags: 0,
            SourceConstantAlpha: alpha,
            AlphaFormat: 0,
        };
        // SAFETY: the DC is ours and holds the bitmap; `at`, `size`, `src` and `blend` live for the call; a stale
        // window handle fails the call.
        let ok = unsafe {
            UpdateLayeredWindow(
                hwnd as HWND,
                std::ptr::null_mut(),
                &raw const at,
                &raw const size,
                self.dc,
                &raw const src,
                0,
                &raw const blend,
                ULW_ALPHA,
            ) != 0
        };
        if ok { Ok(()) } else { Err("no-picture") }
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        // SAFETY: the objects made in `new`, let go once: the bitmap is unselected before it is deleted.
        unsafe {
            SelectObject(self.dc, self.old);
            DeleteObject(self.bmp as HGDIOBJ);
            DeleteDC(self.dc);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::Graphics::Gdi::{BITMAP, GetObjectW};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        DestroyWindow, GW_OWNER, GWL_EXSTYLE, GetWindow, GetWindowLongPtrW, GetWindowRect,
        IsWindowVisible,
    };

    const CLASS: &[u16] = &[
        b'F' as u16,
        b'b' as u16,
        b'T' as u16,
        b'e' as u16,
        b's' as u16,
        b't' as u16,
        0,
    ];

    #[test]
    fn the_dib_header_is_32_bit_top_down() {
        let bi = dib_info(30, 20);
        let h = bi.bmiHeader;
        assert_eq!(h.biSize, 40);
        assert_eq!((h.biWidth, h.biHeight), (30, -20));
        assert_eq!((h.biPlanes, h.biBitCount, h.biCompression), (1, 32, BI_RGB));
        let b = alpha_blend();
        assert_eq!(
            (b.BlendOp, b.SourceConstantAlpha, b.AlphaFormat),
            (0, 255, 1)
        );
    }

    #[test]
    fn a_dib_is_the_size_and_depth_asked_for_and_an_empty_size_makes_none() {
        // SAFETY: a memory DC made and let go here; the DIB is deleted once, never selected.
        unsafe {
            let dc = CreateCompatibleDC(std::ptr::null_mut());
            assert!(!dc.is_null());
            let (bmp, bits) = dib32(dc, 7, 5).expect("a DIB");
            // The bitmap GDI made is 7 x 5 at 32 bits, and its pixels are the ones handed back.
            let mut info: BITMAP = std::mem::zeroed();
            let len = i32::try_from(std::mem::size_of::<BITMAP>()).expect("a small struct");
            let got = GetObjectW(bmp as HGDIOBJ, len, (&raw mut info).cast());
            assert_eq!(got, len);
            assert_eq!((info.bmWidth, info.bmHeight), (7, 5));
            assert_eq!((info.bmBitsPixel, info.bmWidthBytes), (32, 7 * 4));
            assert_eq!(info.bmBits.cast::<u8>(), bits);
            DeleteObject(bmp as HGDIOBJ);
            assert!(dib32(dc, 0, 5).is_none());
            assert!(dib32(dc, 5, -1).is_none());
            DeleteDC(dc);
        }
    }

    /// The overlay is made hidden with every style that keeps it out of the person's way, at the box asked for;
    /// pixels of the wrong length are refused before any GDI call; the right ones are taken.
    #[test]
    fn an_overlay_is_hidden_click_through_and_takes_its_pixels() {
        assert!(create_overlay(&[b'x' as u16], 0, (0, 0, 1, 1)).is_none());
        // Far off any screen, never shown.
        let hwnd = create_overlay(CLASS, 0, (-32000, -32000, 4, 3)).expect("a window");
        // A second window of the same class: the class is registered once, the second register fails harmlessly.
        let other =
            create_overlay(CLASS, hwnd as isize, (-32000, -32000, 1, 1)).expect("a second window");
        // SAFETY: plain queries on windows made here, destroyed below.
        unsafe {
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
            assert_eq!(ex & OVERLAY_EX_STYLE, OVERLAY_EX_STYLE);
            assert_eq!(IsWindowVisible(hwnd), 0);
            assert_eq!(GetWindow(other, GW_OWNER), hwnd);
            let mut r = std::mem::zeroed();
            GetWindowRect(hwnd, &raw mut r);
            assert_eq!((r.right - r.left, r.bottom - r.top), (4, 3));
        }
        let at = POINT {
            x: -32000,
            y: -32000,
        };
        assert_eq!(
            put_pixels(hwnd as isize, at, 4, 3, &[0; 4 * 3 * 4 - 1]),
            Err("no-picture")
        );
        assert_eq!(put_pixels(hwnd as isize, at, 0, 3, &[]), Err("no-picture"));
        assert_eq!(
            put_pixels(hwnd as isize, at, 4, 3, &[0x40; 4 * 3 * 4]),
            Ok(())
        );
        // SAFETY: the windows made above, destroyed once (the owned one first).
        unsafe {
            DestroyWindow(other);
            DestroyWindow(hwnd);
        }
    }

    /// The canvas takes only a picture of the right length, shows a part of it on a window, and the window takes
    /// the size of that part.
    #[test]
    fn a_canvas_shows_rows_of_its_picture_on_a_window() {
        assert!(Canvas::new(4, 3, &[0; 4 * 3 * 4 - 1]).is_none());
        assert!(Canvas::new(0, 3, &[]).is_none());
        let c = Canvas::new(4, 3, &[0x80; 4 * 3 * 4]).expect("a canvas");
        let hwnd = create_overlay(CLASS, 0, (-32000, -32000, 4, 3)).expect("a window");
        let at = POINT {
            x: -32000,
            y: -32000,
        };
        assert_eq!(c.show(hwnd as isize, at, 1, 2, 128), Ok(()));
        // SAFETY: a plain query on the window made above, destroyed below.
        unsafe {
            let mut r = std::mem::zeroed();
            GetWindowRect(hwnd, &raw mut r);
            assert_eq!((r.right - r.left, r.bottom - r.top), (4, 2));
        }
        // Rows outside the picture are refused before any call.
        assert_eq!(c.show(hwnd as isize, at, 2, 2, 255), Err("no-rows"));
        assert_eq!(c.show(hwnd as isize, at, 0, 0, 255), Err("no-rows"));
        // SAFETY: the window made above, destroyed once.
        unsafe { DestroyWindow(hwnd) };
    }
}
