//! The windows that show the glow around the page and Claude's pointer (plan PR 25); what they draw is `glow.rs`.
//!
//! The page is the engine's own child window, and nothing of the glow may go into the page (a page could read it, or
//! break it, or tell it from the person's own clicks). So the glow is drawn in windows of the app above the page's
//! view, built as the tooltip's window (`tip_window.rs`): layered pop-ups owned by the main window (so always just
//! above it and the page), that take no clicks (`WS_EX_TRANSPARENT`), no keys and never the focus
//! (`WS_EX_NOACTIVATE`, shown without activation), off the taskbar (`WS_EX_TOOLWINDOW`). The page and the person's
//! input under them are untouched.
//!
//! The rings are drawn in four windows, one per edge of the page area (top, bottom, left, right), each only as deep
//! as the glow reaches ([`glow::band`]): the middle of the page has no window over it at all, and a frame touches a
//! few percent of the page's pixels. Each window keeps one DIB that the frame is painted straight into, the four in
//! parallel, then handed to the system (`UpdateLayeredWindow`). The pointer is a small fifth window, made last so it
//! sits above the rings.

use windows_sys::Win32::Foundation::{HWND, POINT, RECT, SIZE};
use windows_sys::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, ClientToScreen,
    CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, HBITMAP, HDC,
    HGDIOBJ, SelectObject,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GW_OWNER, GWL_EXSTYLE, GetWindow,
    GetWindowLongPtrW, GetWindowRect, IsWindowVisible, RegisterClassW, SW_HIDE, SW_SHOWNOACTIVATE,
    ShowWindow, ULW_ALPHA, UpdateLayeredWindow, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT, WS_POPUP,
};

use crate::glow::{self, Look, Pic, Strip};

const CLASS: &[u16] = &[
    b'F' as u16,
    b'b' as u16,
    b'G' as u16,
    b'l' as u16,
    b'o' as u16,
    b'w' as u16,
    0,
];

/// One layered window and the DIB its pixels are painted into.
struct Surface {
    hwnd: HWND,
    dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u8,
    w: i32,
    h: i32,
    shown: bool,
}

impl Surface {
    fn new(owner: isize) -> Option<Surface> {
        // SAFETY: a plain window made here and owned by our own live window; a memory DC made here, let go in `Drop`.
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
            let hwnd = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                CLASS.as_ptr(),
                std::ptr::null(),
                WS_POPUP,
                0,
                0,
                1,
                1,
                owner as HWND,
                std::ptr::null_mut(),
                inst,
                std::ptr::null(),
            );
            if hwnd.is_null() {
                return None;
            }
            let dc = CreateCompatibleDC(std::ptr::null_mut());
            if dc.is_null() {
                DestroyWindow(hwnd);
                return None;
            }
            Some(Surface {
                hwnd,
                dc,
                bmp: std::ptr::null_mut(),
                old: std::ptr::null_mut(),
                bits: std::ptr::null_mut(),
                w: 0,
                h: 0,
                shown: false,
            })
        }
    }

    /// The DIB at `w` by `h` (made again only when the size changes). False when it could not be made.
    fn size(&mut self, w: i32, h: i32) -> bool {
        if w <= 0 || h <= 0 {
            return false;
        }
        if (w, h) == (self.w, self.h) && !self.bits.is_null() {
            return true;
        }
        // SAFETY: the old DIB is let go before a new one is made; the new one is selected into our own DC.
        unsafe {
            self.free_dib();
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
                self.dc,
                &raw const bi,
                DIB_RGB_COLORS,
                &raw mut bits,
                std::ptr::null_mut(),
                0,
            );
            if bmp.is_null() || bits.is_null() {
                if !bmp.is_null() {
                    DeleteObject(bmp as HGDIOBJ);
                }
                return false;
            }
            self.old = SelectObject(self.dc, bmp as HGDIOBJ);
            self.bmp = bmp;
            self.bits = bits.cast::<u8>();
            (self.w, self.h) = (w, h);
            true
        }
    }

    /// SAFETY: only from `size` and `Drop`, with the DC live.
    unsafe fn free_dib(&mut self) {
        if !self.bmp.is_null() {
            // SAFETY: our own DC and DIB; the DC's first bitmap goes back in before the DIB is deleted.
            unsafe {
                SelectObject(self.dc, self.old);
                DeleteObject(self.bmp as HGDIOBJ);
            }
        }
        self.bmp = std::ptr::null_mut();
        self.bits = std::ptr::null_mut();
        (self.w, self.h) = (0, 0);
    }

    /// The DIB's pixels (premultiplied BGRA rows, top down).
    fn pixels(&mut self) -> &mut [u8] {
        if self.bits.is_null() {
            return &mut [];
        }
        let n = usize::try_from(self.w).unwrap_or(0) * usize::try_from(self.h).unwrap_or(0) * 4;
        // SAFETY: the DIB is `w * h * 4` bytes, live while `bmp` is, and only this value writes it.
        unsafe { std::slice::from_raw_parts_mut(self.bits, n) }
    }

    /// Hands the pixels to the system with the window's corner at `at` (screen px), and shows it without the focus.
    fn present(&mut self, at: POINT) -> bool {
        if self.bits.is_null() {
            return false;
        }
        let size = SIZE {
            cx: self.w,
            cy: self.h,
        };
        let src = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION {
            BlendOp: u8::try_from(AC_SRC_OVER).unwrap_or(0),
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: u8::try_from(AC_SRC_ALPHA).unwrap_or(1),
        };
        // SAFETY: our own window and DC; every pointer is to a live local.
        let ok = unsafe {
            UpdateLayeredWindow(
                self.hwnd,
                std::ptr::null_mut(),
                &raw const at,
                &raw const size,
                self.dc,
                &raw const src,
                0,
                &raw const blend,
                ULW_ALPHA,
            )
        } != 0;
        if ok && !self.shown {
            // SAFETY: our own window; shown without activation.
            unsafe { ShowWindow(self.hwnd, SW_SHOWNOACTIVATE) };
            self.shown = true;
        }
        ok
    }

    fn hide(&mut self) {
        if self.shown {
            // SAFETY: our own window.
            unsafe { ShowWindow(self.hwnd, SW_HIDE) };
            self.shown = false;
        }
    }

    /// What the e2e reads: the window's box on the screen, its owner, styles, whether it shows.
    fn facts(&self, owner: isize) -> serde_json::Value {
        // SAFETY: plain queries on our own window.
        unsafe {
            let mut r: RECT = std::mem::zeroed();
            GetWindowRect(self.hwnd, &raw mut r);
            let ex = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE) as u32;
            serde_json::json!({
                "screen_box": [r.left, r.top, r.right - r.left, r.bottom - r.top],
                "owned": GetWindow(self.hwnd, GW_OWNER) as isize == owner,
                "visible": IsWindowVisible(self.hwnd) != 0,
                "layered": ex & WS_EX_LAYERED != 0,
                "click_through": ex & WS_EX_TRANSPARENT != 0,
                "no_activate": ex & WS_EX_NOACTIVATE != 0,
                "tool": ex & WS_EX_TOOLWINDOW != 0,
            })
        }
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        // SAFETY: our own DIB, DC and window, made in `new` and `size`; only here are they let go.
        unsafe {
            self.free_dib();
            DeleteDC(self.dc);
            DestroyWindow(self.hwnd);
        }
    }
}

/// The page area's top left corner on the screen.
fn area_origin(owner: isize, area: (i32, i32)) -> Option<POINT> {
    let mut p = POINT { x: 0, y: 0 };
    // SAFETY: a plain query on our own window.
    (unsafe { ClientToScreen(owner as HWND, &raw mut p) } != 0).then_some(POINT {
        x: p.x + area.0,
        y: p.y + area.1,
    })
}

/// The strips of a page area and each one's angle map, with the area's size and the scale (its bits) they are for.
type Maps = ((i32, i32, u32), [Strip; 4], Vec<Vec<u16>>);

/// The glow's windows.
pub struct GlowWindows {
    owner: isize,
    edges: Vec<Surface>,
    pointer: Surface,
    /// The strips and their angle maps, for the area's size and the scale they were made for.
    maps: Option<Maps>,
    /// The pointer's label at a scale (the framed bubble and its margin).
    chip: Option<(u32, (Pic, i32))>,
    /// The last frame's paint time (ms), smoothed.
    pub frame_ms: f64,
    pub frames: u64,
}

impl GlowWindows {
    /// Makes the windows (hidden). Err when the system made none.
    pub fn new(owner: isize) -> Result<GlowWindows, &'static str> {
        let mut edges = Vec::with_capacity(4);
        for _ in 0..4 {
            edges.push(Surface::new(owner).ok_or("no-window")?);
        }
        let pointer = Surface::new(owner).ok_or("no-window")?;
        Ok(GlowWindows {
            owner,
            edges,
            pointer,
            maps: None,
            chip: None,
            frame_ms: 0.0,
            frames: 0,
        })
    }

    /// Draws the rings for `look` along the page area `area` (client px of the owner: x, y, w, h) at `scale`.
    pub fn draw(&mut self, area: (i32, i32, i32, i32), scale: f32, look: &Look) {
        let t0 = std::time::Instant::now();
        let (_, _, w, h) = area;
        let key = (w, h, scale.to_bits());
        if self.maps.as_ref().is_none_or(|m| m.0 != key) {
            let st = glow::strips(w, h, scale);
            let maps = st.iter().map(|s| glow::angle_map(w, h, *s)).collect();
            self.maps = Some((key, st, maps));
        }
        let Some(origin) = area_origin(self.owner, (area.0, area.1)) else {
            self.hide();
            return;
        };
        let Some((_, st, maps)) = &self.maps else {
            return;
        };
        let tables = glow::Tables::new(look, scale);
        let mut ready = [false; 4];
        for (i, (surf, s)) in self.edges.iter_mut().zip(st.iter()).enumerate() {
            ready[i] = surf.size(s.w, s.h);
        }
        std::thread::scope(|sc| {
            for (i, (surf, (s, map))) in self
                .edges
                .iter_mut()
                .zip(st.iter().zip(maps.iter()))
                .enumerate()
            {
                if !ready[i] {
                    continue;
                }
                let px = surf.pixels();
                let tables = &tables;
                let s = *s;
                sc.spawn(move || glow::paint(tables, w, h, s, map, px));
            }
        });
        for (i, (surf, s)) in self.edges.iter_mut().zip(st.iter()).enumerate() {
            if ready[i] {
                surf.present(POINT {
                    x: origin.x + s.x,
                    y: origin.y + s.y,
                });
            } else {
                surf.hide();
            }
        }
        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        self.frame_ms = if self.frames == 0 {
            ms
        } else {
            self.frame_ms * 0.9 + ms * 0.1
        };
        self.frames += 1;
    }

    /// The pointer's label at `scale`, drawn once per scale.
    fn chip(&mut self, scale: f32) -> Option<&(Pic, i32)> {
        if self.chip.as_ref().is_none_or(|c| c.0 != scale.to_bits()) {
            self.chip = chip_pic(scale).map(|c| (scale.to_bits(), c));
        }
        self.chip.as_ref().map(|c| &c.1)
    }

    /// Draws Claude's pointer with its tip at `tip` (device px from the page area's corner), the ripple at `k` if one
    /// shows. `area` and `scale` as for [`GlowWindows::draw`].
    pub fn draw_pointer(
        &mut self,
        area: (i32, i32, i32, i32),
        scale: f32,
        tip: (f64, f64),
        k: Option<f64>,
    ) {
        let Some(origin) = area_origin(self.owner, (area.0, area.1)) else {
            self.pointer.hide();
            return;
        };
        let chip = self.chip(scale).cloned();
        let (pic, at) = glow::pointer_pic(scale, chip.as_ref(), k);
        if !self.pointer.size(pic.w, pic.h) {
            self.pointer.hide();
            return;
        }
        self.pointer.pixels().copy_from_slice(&pic.px);
        self.pointer.present(POINT {
            x: origin.x + tip.0.round() as i32 - at.0,
            y: origin.y + tip.1.round() as i32 - at.1,
        });
    }

    pub fn hide_pointer(&mut self) {
        self.pointer.hide();
    }

    /// Hides every window (they stay made).
    pub fn hide(&mut self) {
        for s in &mut self.edges {
            s.hide();
        }
        self.pointer.hide();
    }

    /// Some window shows.
    pub fn shown(&self) -> bool {
        self.edges.iter().any(|s| s.shown) || self.pointer.shown
    }

    /// What the e2e reads: each edge's window and the pointer's.
    pub fn facts(&self) -> serde_json::Value {
        serde_json::json!({
            "edges": self.edges.iter().map(|s| s.facts(self.owner)).collect::<Vec<_>>(),
            "pointer": self.pointer.facts(self.owner),
            "frame_ms": (self.frame_ms * 100.0).round() / 100.0,
            "frames": self.frames,
        })
    }
}

/// The pointer's label: "Claude" in a small bubble of the tooltip's kind, dark with a hairline of the glow's first
/// colour.
pub fn chip_pic(scale: f32) -> Option<(Pic, i32)> {
    let look = crate::tip_window::Look {
        fill: [0x24, 0x1d, 0x33],
        ink: [0xf7, 0xf0, 0xff],
        divider: [0xbc, 0x82, 0xf3, 0xff],
        font: "Segoe UI".into(),
    };
    let b = crate::tip_window::Bubble::draw("Claude", &look, scale)?;
    let (w, h, px, m) = b.framed()?;
    Some((Pic { w, h, px }, m))
}

/// The page's still `page` (straight RGBA, as decoded) with the glow for `look` and, if `pointer` is given (device px
/// of the page area), Claude's pointer there: the same pixels the windows show, put over the page (for the e2e's
/// pictures).
pub fn compose(
    page: &mut crate::png_image::Rgba,
    scale: f32,
    look: &Look,
    pointer: Option<(f64, f64)>,
) {
    let (w, h) = (
        i32::try_from(page.width).unwrap_or(0),
        i32::try_from(page.height).unwrap_or(0),
    );
    let tables = glow::Tables::new(look, scale);
    for s in glow::strips(w, h, scale) {
        if s.w <= 0 || s.h <= 0 {
            continue;
        }
        let map = glow::angle_map(w, h, s);
        let mut px = vec![0u8; usize::try_from(s.w * s.h * 4).unwrap_or(0)];
        glow::paint(&tables, w, h, s, &map, &mut px);
        let pic = Pic { w: s.w, h: s.h, px };
        over_rgba(page, &pic, s.x, s.y);
    }
    if let Some((x, y)) = pointer {
        let chip = chip_pic(scale);
        let (pic, at) = glow::pointer_pic(scale, chip.as_ref(), Some(0.35));
        over_rgba(page, &pic, x.round() as i32 - at.0, y.round() as i32 - at.1);
    }
}

/// `src` (premultiplied BGRA) over `dst` (straight RGBA, opaque) with its corner at `(x, y)`.
fn over_rgba(dst: &mut crate::png_image::Rgba, src: &Pic, x: i32, y: i32) {
    let (dw, dh) = (
        i32::try_from(dst.width).unwrap_or(0),
        i32::try_from(dst.height).unwrap_or(0),
    );
    for sy in 0..src.h {
        let ty = y + sy;
        if ty < 0 || ty >= dh {
            continue;
        }
        for sx in 0..src.w {
            let tx = x + sx;
            if tx < 0 || tx >= dw {
                continue;
            }
            let si = ((sy * src.w + sx) * 4) as usize;
            let ti = ((ty * dw + tx) * 4) as usize;
            let a = u32::from(src.px[si + 3]);
            if a == 0 {
                continue;
            }
            // BGRA source onto RGBA target.
            for (t, s) in [(0, 2), (1, 1), (2, 0)] {
                let d = u32::from(dst.pixels[ti + t]);
                let v = u32::from(src.px[si + s]) + (d * (255 - a) + 127) / 255;
                dst.pixels[ti + t] = v.min(255) as u8;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The label is drawn by the system's text (headless: a memory DC) on its dark fill, inside its frame.
    #[test]
    fn the_label_is_a_small_dark_bubble() {
        let (pic, m) = chip_pic(1.0).expect("drawn");
        assert!(m > 0);
        assert!(pic.w > 2 * m + 30 && pic.w < 2 * m + 80, "width {}", pic.w);
        assert!(pic.h > 2 * m + 14 && pic.h < 2 * m + 30, "height {}", pic.h);
        // Its box's first inner pixel row: the fill, opaque.
        let i = (((m + 3) * pic.w + m + 3) * 4) as usize;
        assert_eq!(pic.px[i + 3], 255);
    }

    #[test]
    fn a_picture_of_the_glow_lights_the_edges_only() {
        let (w, h) = (300u32, 200u32);
        let mut page = crate::png_image::Rgba {
            width: w,
            height: h,
            pixels: [255u8, 255, 255, 255].repeat((w * h) as usize),
        };
        let look = Look {
            opacity: 1.0,
            r: glow::R_OPEN,
            level: 1.0,
            angles: [0.0; 3],
        };
        compose(&mut page, 1.0, &look, Some((150.0, 100.0)));
        let at = |x: u32, y: u32| {
            let i = ((y * w + x) * 4) as usize;
            [page.pixels[i], page.pixels[i + 1], page.pixels[i + 2]]
        };
        // The top edge's middle: the gradient's start, purple.
        let top = at(150, 0);
        assert!(top[0] < 230 && top[1] < 180, "{top:?}");
        // The page's middle beside the pointer stays white.
        assert_eq!(at(100, 100), [255, 255, 255]);
        // The pointer's arrow just below its tip is drawn.
        assert_ne!(at(152, 108), [255, 255, 255]);
    }
}
