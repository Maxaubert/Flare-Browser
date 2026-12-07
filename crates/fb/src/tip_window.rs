//! The tooltip's own window (PR 23): every tooltip of the main window shows in a small layered window owned by it,
//! above the page's view, instead of in Slint's drawing under it.
//!
//! Before, a tooltip that reached over the page counted as an overlay: the page was hidden behind its still while
//! the tooltip showed. On Max's 4K screen the still came too late for its time-out, and the page area turned flat grey
//! at each hover of a toolbar icon (2026-12-07, his log: "the page's still did not come in time"). A tooltip is small
//! and takes no input, so it needs no still: a window of its own sits above the page's child window, and the page
//! stays live under it.
//!
//! The window is built as the still's cover (`still_cover.rs`) and the popup's frame (`popup_frame.rs`): a layered
//! pop-up owned by the main window (so always just above it), that takes no clicks (`WS_EX_TRANSPARENT`), no keys and
//! never the focus (`WS_EX_NOACTIVATE`), off the taskbar (`WS_EX_TOOLWINDOW`). Its pixels are the bubble of
//! `tip.slint`, drawn with GDI at the window's scale (device pixels, so it is sharp at any DPI): the text with the
//! system's ClearType on the bubble's opaque fill, then the rounded edge, the hairline and the shadow with per-pixel
//! alpha ([`fb_win::tip_look::pixels`]).
//!
//! It does not follow the main window: the app closes it when the window moves, resizes, changes scale or loses the
//! focus, as for the pointer leaving the icon.

use windows_sys::Win32::Foundation::{COLORREF, HWND, POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, ClientToScreen,
    CreateCompatibleDC, CreateDIBSection, CreateFontW, CreateSolidBrush, DEFAULT_CHARSET,
    DEFAULT_PITCH, DIB_RGB_COLORS, DT_CALCRECT, DT_NOPREFIX, DT_WORDBREAK, DeleteDC, DeleteObject,
    DrawTextW, FW_NORMAL, FillRect, GdiFlush, GetDC, HDC, HFONT, HGDIOBJ, OUT_DEFAULT_PRECIS,
    ReleaseDC, SelectObject, SetBkMode, SetTextColor, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GW_OWNER, GWL_EXSTYLE, GetWindow,
    GetWindowLongPtrW, GetWindowRect, IsWindowVisible, RegisterClassW, SW_SHOWNOACTIVATE,
    ShowWindow, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
    WS_POPUP,
};

use fb_win::tip_look::{self, PAD_X, PAD_Y, Rgb, TEXT_MAX_W};

/// The bubble's colours and font, from the theme (`Theme.side-flat`, `Theme.text`, `Theme.font-ui`).
#[derive(Clone, Debug)]
pub struct Look {
    pub fill: Rgb,
    pub ink: Rgb,
    pub font: String,
}

/// The bubble drawn: its size in device pixels and its box's pixels (BGRA, the fill and the text).
pub struct Bubble {
    pub w: i32,
    pub h: i32,
    inner: Vec<u8>,
    fill: Rgb,
    scale: f32,
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn colorref([r, g, b]: Rgb) -> COLORREF {
    u32::from(r) | (u32::from(g) << 8) | (u32::from(b) << 16)
}

/// The font at `scale`: 12 logical pixels of character height, as Slint's `font-size: 12px`.
fn font(look: &Look, scale: f32) -> HFONT {
    let px = (12.0 * scale).round() as i32;
    let face = wide(&look.font);
    // SAFETY: a plain GDI font made from a NUL-ended name; the caller deletes it.
    unsafe {
        CreateFontW(
            -px,
            0,
            0,
            0,
            FW_NORMAL as i32,
            0,
            0,
            0,
            u32::from(DEFAULT_CHARSET),
            u32::from(OUT_DEFAULT_PRECIS),
            u32::from(CLIP_DEFAULT_PRECIS),
            u32::from(CLEARTYPE_QUALITY),
            u32::from(DEFAULT_PITCH),
            face.as_ptr(),
        )
    }
}

impl Bubble {
    /// Draws the bubble for `text` at `scale`: the text wrapped at 312 logical pixels, padded 8 across and 4 down.
    /// None when GDI could not draw it or the text is empty.
    pub fn draw(text: &str, look: &Look, scale: f32) -> Option<Bubble> {
        if text.is_empty() {
            return None;
        }
        let s = if scale.is_finite() && scale > 0.0 {
            scale
        } else {
            1.0
        };
        let mut chars: Vec<u16> = text.encode_utf16().collect();
        let n = i32::try_from(chars.len()).ok()?;
        let flags = DT_WORDBREAK | DT_NOPREFIX;
        // SAFETY: GDI objects made here and let go before the return; the read of the DIB stays inside its
        // `w * h * 4` bytes.
        unsafe {
            let screen = GetDC(std::ptr::null_mut());
            if screen.is_null() {
                return None;
            }
            let dc: HDC = CreateCompatibleDC(screen);
            ReleaseDC(std::ptr::null_mut(), screen);
            if dc.is_null() {
                return None;
            }
            let f = font(look, s);
            let old_font = SelectObject(dc, f as HGDIOBJ);
            let max_w = (TEXT_MAX_W * s).round() as i32;
            let mut r = RECT {
                left: 0,
                top: 0,
                right: max_w,
                bottom: 0,
            };
            DrawTextW(dc, chars.as_mut_ptr(), n, &raw mut r, flags | DT_CALCRECT);
            let (tw, th) = (
                (r.right - r.left).clamp(1, max_w),
                (r.bottom - r.top).max(1),
            );
            let (px, py) = ((PAD_X * s).round() as i32, (PAD_Y * s).round() as i32);
            let (w, h) = (tw + 2 * px, th + 2 * py);
            let mut out = None;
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
                let old_bmp = SelectObject(dc, bmp as HGDIOBJ);
                let brush = CreateSolidBrush(colorref(look.fill));
                let all = RECT {
                    left: 0,
                    top: 0,
                    right: w,
                    bottom: h,
                };
                FillRect(dc, &raw const all, brush);
                DeleteObject(brush as HGDIOBJ);
                SetBkMode(dc, TRANSPARENT as i32);
                SetTextColor(dc, colorref(look.ink));
                let mut at = RECT {
                    left: px,
                    top: py,
                    right: px + tw,
                    bottom: py + th,
                };
                DrawTextW(dc, chars.as_mut_ptr(), n, &raw mut at, flags);
                GdiFlush();
                let len = usize::try_from(w).unwrap_or(0) * usize::try_from(h).unwrap_or(0) * 4;
                let inner = std::slice::from_raw_parts(bits.cast::<u8>(), len).to_vec();
                SelectObject(dc, old_bmp);
                out = Some(Bubble {
                    w,
                    h,
                    inner,
                    fill: look.fill,
                    scale: s,
                });
            }
            if !bmp.is_null() {
                DeleteObject(bmp as HGDIOBJ);
            }
            SelectObject(dc, old_font);
            DeleteObject(f as HGDIOBJ);
            DeleteDC(dc);
            out
        }
    }
}

const CLASS: &[u16] = &[
    b'F' as u16,
    b'b' as u16,
    b'T' as u16,
    b'i' as u16,
    b'p' as u16,
    0,
];

/// A shown tooltip window.
pub struct TipWindow {
    hwnd: HWND,
    /// The bubble's box, client px of the owner (the window reaches past it by the shadow's margin).
    pub rect: (i32, i32, i32, i32),
    /// The owner's client origin on the screen when it showed: a move of the owner ends it.
    pub origin: (i32, i32),
    pub text: String,
}

impl TipWindow {
    /// Shows `bubble` with its top left corner at `(x, y)` (client px of `owner`), now, without the focus. Err with
    /// a reason when no window could be shown.
    pub fn show(
        owner: isize,
        text: &str,
        bubble: &Bubble,
        (x, y): (i32, i32),
    ) -> Result<TipWindow, &'static str> {
        let (fw, fh, px) =
            tip_look::pixels(bubble.w, bubble.h, bubble.scale, &bubble.inner, bubble.fill)
                .ok_or("no-picture")?;
        let m = tip_look::margin(bubble.scale);
        let owner_h = owner as HWND;
        // SAFETY: a plain window made here and owned by our own live window; GDI objects made and let go here; the
        // copy stays inside the DIB's `fw * fh * 4` (`px` is exactly that long).
        unsafe {
            let mut origin = POINT { x: 0, y: 0 };
            if ClientToScreen(owner_h, &raw mut origin) == 0 {
                return Err("no-place");
            }
            let at = POINT {
                x: origin.x + x - m,
                y: origin.y + y - m,
            };
            let inst = GetModuleHandleW(std::ptr::null());
            let class = WNDCLASSW {
                lpfnWndProc: Some(DefWindowProcW),
                hInstance: inst,
                lpszClassName: CLASS.as_ptr(),
                ..std::mem::zeroed()
            };
            // A second register fails harmlessly (the class exists).
            RegisterClassW(&raw const class);
            let hwnd = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                CLASS.as_ptr(),
                std::ptr::null(),
                WS_POPUP,
                at.x,
                at.y,
                fw,
                fh,
                owner_h,
                std::ptr::null_mut(),
                inst,
                std::ptr::null(),
            );
            if hwnd.is_null() {
                return Err("no-window");
            }
            if let Err(e) = crate::popup_frame::layered(hwnd, at, fw, fh, &px) {
                DestroyWindow(hwnd);
                return Err(e);
            }
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            Ok(TipWindow {
                hwnd,
                rect: (x, y, bubble.w, bubble.h),
                origin: (origin.x, origin.y),
                text: text.to_string(),
            })
        }
    }

    /// The owner's client area moved since the tooltip showed.
    pub fn owner_moved(&self, owner: isize) -> bool {
        let mut p = POINT { x: 0, y: 0 };
        // SAFETY: a plain query on our own window.
        let ok = unsafe { ClientToScreen(owner as HWND, &raw mut p) } != 0;
        !ok || (p.x, p.y) != self.origin
    }

    /// What the e2e reads: the bubble's box (client px), the window's box, its owner, its styles, whether it shows.
    pub fn facts(&self, owner: isize) -> serde_json::Value {
        // SAFETY: plain queries on our own window.
        unsafe {
            let mut r: RECT = std::mem::zeroed();
            GetWindowRect(self.hwnd, &raw mut r);
            let ex = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE) as u32;
            let owned = GetWindow(self.hwnd, GW_OWNER) as isize == owner;
            serde_json::json!({
                "text": self.text,
                "box": [self.rect.0, self.rect.1, self.rect.2, self.rect.3],
                "screen_box": [r.left, r.top, r.right - r.left, r.bottom - r.top],
                "owned": owned,
                "visible": IsWindowVisible(self.hwnd) != 0,
                "layered": ex & WS_EX_LAYERED != 0,
                "click_through": ex & WS_EX_TRANSPARENT != 0,
                "no_activate": ex & WS_EX_NOACTIVATE != 0,
                "tool": ex & WS_EX_TOOLWINDOW != 0,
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
