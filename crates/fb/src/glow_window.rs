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
    CreateWindowExW, DefWindowProcW, DestroyWindow, GW_HWNDNEXT, GW_OWNER, GWL_EXSTYLE,
    GetForegroundWindow, GetWindow, GetWindowLongPtrW, GetWindowRect, IsWindowVisible,
    RegisterClassW, SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER,
    SWP_NOSIZE, SetWindowPos, ShowWindow, ULW_ALPHA, UpdateLayeredWindow, WNDCLASSW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT, WS_POPUP,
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
    /// The window the surface is kept just under (the detached terminal's), when there is one.
    below: Option<isize>,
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
                below: None,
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
            self.restack();
        }
        ok
    }

    /// Puts the window just under [Surface::below] (no move, no size, no activation). A window made after the
    /// detached terminal's sits above it, so the glow drew over the terminal where they met (audit 2026-12-07,
    /// finding 39).
    fn restack(&self) {
        if let Some(b) = self.below {
            // SAFETY: our own window, placed after another window of this app in the z-order; a gone window fails.
            unsafe {
                SetWindowPos(
                    self.hwnd,
                    b as HWND,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
                );
            }
        }
    }

    /// The window is above other in the z-order (the windows under it are walked, at most 4096: a z-order that
    /// changes during the walk can make it loop; review of PR 31, 9).
    fn above(&self, other: isize) -> bool {
        // SAFETY: plain queries on window handles; the walk ends at the bottom (a null window) or the cap.
        unsafe {
            let mut w = GetWindow(self.hwnd, GW_HWNDNEXT);
            for _ in 0..4096 {
                if w.is_null() {
                    break;
                }
                if w as isize == other {
                    return true;
                }
                w = GetWindow(w, GW_HWNDNEXT);
            }
        }
        false
    }

    fn hide(&mut self) {
        if self.shown {
            // SAFETY: our own window.
            unsafe { ShowWindow(self.hwnd, SW_HIDE) };
            self.shown = false;
        }
    }

    /// The alpha of the pixel `(x, y)` of the DIB last handed to the system (the e2e's probe of the real buffer).
    fn alpha_at(&self, x: i32, y: i32) -> Option<u8> {
        if self.bits.is_null() || x < 0 || y < 0 || x >= self.w || y >= self.h {
            return None;
        }
        let i = usize::try_from((y * self.w + x) * 4 + 3).ok()?;
        // SAFETY: inside the live DIB of `w * h * 4` bytes; only read.
        Some(unsafe { *self.bits.add(i) })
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
                "foreground": GetForegroundWindow() == self.hwnd,
                "above_term": self.below.map(|b| self.above(b)),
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

/// A new size waits this long without a change before its angle maps are made (a window being resized changes size
/// every frame; the rings hide until it settles).
const SETTLE: std::time::Duration = std::time::Duration::from_millis(120);

/// What the rings last drew: the area, the scale's bits, the look, the area's corner on the screen.
type Drawn = ((i32, i32, i32, i32), u32, Look, (i32, i32));

/// The pointer's last picture: the scale's bits and the ripple's step it was drawn for, where its tip is in it, and
/// the picture (the window shows the part of it inside the page area).
type PointerPic = (u32, Option<u32>, (i32, i32), Pic);

/// The glow's windows.
pub struct GlowWindows {
    owner: isize,
    edges: Vec<Surface>,
    pointer: Surface,
    /// The strips and their angle maps, for the area's size and the scale they were made for.
    maps: Option<Maps>,
    /// A size not settled yet, and since when.
    pending: Option<((i32, i32, u32), std::time::Instant)>,
    /// The rings' last frame (an unchanged frame is not painted again).
    drawn: Option<Drawn>,
    /// The pointer's label at a scale (the framed bubble and its margin).
    chip: Option<(u32, (Pic, i32))>,
    /// The pointer's arrow at a scale (its picture and pad), made once per scale.
    arrow: Option<(u32, (Pic, i32))>,
    /// The picture in the pointer's DIB, and the screen point it was last shown at.
    pointer_pic: Option<PointerPic>,
    pointer_at: Option<(i32, i32)>,
    /// The part of the picture in the pointer's DIB (its corner in the picture, its size).
    pointer_crop: Option<(i32, i32, i32, i32)>,
    /// One frame's paint time (ms, the rings and the pointer), smoothed, and its worst.
    pub frame_ms: f64,
    pub worst_ms: f64,
    /// Frames painted, and frames found unchanged (not painted).
    pub frames: u64,
    pub skipped: u64,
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
            pending: None,
            drawn: None,
            chip: None,
            arrow: None,
            pointer_pic: None,
            pointer_at: None,
            pointer_crop: None,
            frame_ms: 0.0,
            worst_ms: 0.0,
            frames: 0,
            skipped: 0,
        })
    }

    /// One frame: the rings for `look` along the page area `area` (client px of the owner: x, y, w, h) at `scale`,
    /// and Claude's pointer with its tip at `pointer`'s point (device px from the area's corner) and the ripple at
    /// its progress, if it shows. Its time goes to [`GlowWindows::frame_ms`].
    pub fn frame(
        &mut self,
        area: (i32, i32, i32, i32),
        scale: f32,
        look: &Look,
        pointer: Option<((f64, f64), Option<f64>)>,
    ) {
        let t0 = std::time::Instant::now();
        let painted = self.draw(area, scale, look);
        let moved = match pointer {
            Some((tip, k)) => self.draw_pointer(area, scale, tip, k),
            None => {
                self.pointer.hide();
                false
            }
        };
        if !painted && !moved {
            self.skipped += 1;
            return;
        }
        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        self.frame_ms = if self.frames == 0 {
            ms
        } else {
            self.frame_ms * 0.9 + ms * 0.1
        };
        self.worst_ms = self.worst_ms.max(ms);
        self.frames += 1;
    }

    /// The rings. False when nothing was painted (the frame was the same as the last, or the size is not settled).
    fn draw(&mut self, area: (i32, i32, i32, i32), scale: f32, look: &Look) -> bool {
        let (_, _, w, h) = area;
        let key = (w, h, scale.to_bits());
        if self.maps.as_ref().is_none_or(|m| m.0 != key) {
            let now = std::time::Instant::now();
            let settled = match self.pending {
                Some((k, since)) if k == key => now.duration_since(since) >= SETTLE,
                _ => {
                    self.pending = Some((key, now));
                    false
                }
            };
            // The first size of a glow is made at once; a change waits until it settles.
            if self.maps.is_some() && !settled {
                for s in &mut self.edges {
                    s.hide();
                }
                self.drawn = None;
                return false;
            }
            self.pending = None;
            let st = glow::strips(w, h, scale);
            let mut maps: Vec<Vec<u16>> = vec![Vec::new(); 4];
            std::thread::scope(|sc| {
                for (s, out) in st.iter().zip(maps.iter_mut()) {
                    let s = *s;
                    sc.spawn(move || *out = glow::angle_map(w, h, s));
                }
            });
            self.maps = Some((key, st, maps));
            self.drawn = None;
        }
        let Some(origin) = area_origin(self.owner, (area.0, area.1)) else {
            self.hide();
            return false;
        };
        let now_drawn = (area, scale.to_bits(), *look, (origin.x, origin.y));
        if self.drawn == Some(now_drawn) && self.edges.iter().all(|s| s.shown) {
            return false;
        }
        let Some((_, st, maps)) = &self.maps else {
            return false;
        };
        let tables = glow::Tables::new(look, scale);
        let mut ready = [false; 4];
        for (i, (surf, s)) in self.edges.iter_mut().zip(st.iter()).enumerate() {
            ready[i] = surf.size(s.w, s.h);
        }
        let [a, b, c, d] = &mut self.edges[..] else {
            return false;
        };
        let outs = [a.pixels(), b.pixels(), c.pixels(), d.pixels()];
        glow::paint_all(&tables, w, h, st, maps, outs, ready);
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
        self.drawn = Some(now_drawn);
        true
    }

    /// Claude's pointer with its tip at `tip` (device px from the page area's corner), the ripple at `k` if one
    /// shows. The picture is drawn again only when the scale or the ripple's step changes, and handed to the system
    /// only when it or its place changed. False when nothing changed.
    fn draw_pointer(
        &mut self,
        area: (i32, i32, i32, i32),
        scale: f32,
        tip: (f64, f64),
        k: Option<f64>,
    ) -> bool {
        let Some(origin) = area_origin(self.owner, (area.0, area.1)) else {
            self.pointer.hide();
            return false;
        };
        // The ripple in 60 steps: as smooth as the frames, and an unchanged step is not drawn again.
        let step = k.map(|k| (k.clamp(0.0, 1.0) * 60.0).round() as u32);
        let bits = scale.to_bits();
        if !matches!(&self.pointer_pic, Some((b, s, _, _)) if *b == bits && *s == step) {
            if self.chip.as_ref().is_none_or(|c| c.0 != bits) {
                self.chip = chip_pic(scale).map(|c| (bits, c));
            }
            if self.arrow.as_ref().is_none_or(|a| a.0 != bits) {
                self.arrow = Some((bits, glow::arrow(scale)));
            }
            let chip = self.chip.as_ref().map(|c| &c.1);
            let Some((_, arrow)) = self.arrow.as_ref() else {
                return false;
            };
            let (pic, at) = glow::pointer_pic(scale, arrow, chip, k);
            self.pointer_pic = Some((bits, step, at, pic));
            self.pointer_crop = None;
        }
        let Some((_, _, at, pic)) = self.pointer_pic.as_ref() else {
            return false;
        };
        // The picture's corner from the page area's corner, and the part of it inside the page (PR 27 review: the 3x
        // label and ripple near an edge would show over the terminal panel or outside the window).
        let rel = (tip.0.round() as i32 - at.0, tip.1.round() as i32 - at.1);
        let Some(crop) = glow::clip_to_area(rel, (pic.w, pic.h), (area.2, area.3)) else {
            let was = self.pointer.shown;
            self.pointer.hide();
            self.pointer_at = None;
            return was;
        };
        if self.pointer_crop != Some(crop) {
            let part = pic.crop(crop.0, crop.1, crop.2, crop.3);
            if !self.pointer.size(part.w, part.h) {
                self.pointer_pic = None;
                self.pointer_crop = None;
                self.pointer.hide();
                return false;
            }
            self.pointer.pixels().copy_from_slice(&part.px);
            self.pointer_crop = Some(crop);
            self.pointer_at = None;
        }
        let place = (origin.x + rel.0 + crop.0, origin.y + rel.1 + crop.1);
        if self.pointer_at == Some(place) && self.pointer.shown {
            return false;
        }
        let ok = self.pointer.present(POINT {
            x: place.0,
            y: place.1,
        });
        self.pointer_at = ok.then_some(place);
        ok
    }

    /// The detached terminal's window (None while it is docked): the glow's windows are kept just under it.
    pub fn keep_below(&mut self, top: Option<isize>) {
        for s in self
            .edges
            .iter_mut()
            .chain(std::iter::once(&mut self.pointer))
        {
            if s.below != top {
                s.below = top;
                if s.shown {
                    s.restack();
                }
            }
        }
    }

    /// Hides every window (they stay made).
    pub fn hide(&mut self) {
        for s in &mut self.edges {
            s.hide();
        }
        self.pointer.hide();
        self.drawn = None;
        self.pointer_at = None;
    }

    /// Some window shows.
    pub fn shown(&self) -> bool {
        self.edges.iter().any(|s| s.shown) || self.pointer.shown
    }

    /// What the e2e reads: each edge's window and the pointer's, the alpha of each edge's outer middle pixel in the
    /// DIB last handed to the system (top, bottom, left, right), the top window's middle column from the edge inward
    /// (the fade, PR 27), the pointer's picture size and its DIB's (the part inside the page), and the paint time.
    pub fn facts(&self) -> serde_json::Value {
        let top = &self.edges[0];
        let fade: Vec<u8> = (0..top.h)
            .filter_map(|y| top.alpha_at(top.w / 2, y))
            .collect();
        let probe = |s: &Surface, i: usize| match i {
            0 => s.alpha_at(s.w / 2, 0),
            1 => s.alpha_at(s.w / 2, s.h - 1),
            2 => s.alpha_at(0, s.h / 2),
            _ => s.alpha_at(s.w - 1, s.h / 2),
        };
        serde_json::json!({
            "edges": self.edges.iter().map(|s| s.facts(self.owner)).collect::<Vec<_>>(),
            "edge_alpha": self.edges.iter().enumerate().map(|(i, s)| probe(s, i)).collect::<Vec<_>>(),
            "fade": fade,
            // The whole picture, and the part of it inside the page that the window shows.
            "pointer_size": self.pointer_pic.as_ref().map(|p| [p.3.w, p.3.h]),
            // The label's bubble with its frame (PR 30: the tooltip's size, not the arrow's 3x).
            "label_size": self.chip.as_ref().map(|c| [c.1.0.w, c.1.0.h]),
            // The bubble's own box inside the picture (its shadow's margin off each side).
            "label_box": self.chip.as_ref().map(|c| [c.1.0.w - 2 * c.1.1, c.1.0.h - 2 * c.1.1]),
            "pointer_shown_size": [self.pointer.w, self.pointer.h],
            "pointer": self.pointer.facts(self.owner),
            "frame_ms": (self.frame_ms * 100.0).round() / 100.0,
            "worst_ms": (self.worst_ms * 100.0).round() / 100.0,
            "frames": self.frames,
            "skipped": self.skipped,
        })
    }
}

/// The pointer's label: "Claude" in a bubble of the tooltip's kind, dark with a hairline of the glow's first colour,
/// drawn at the label's size ([`glow::label_scale`]: the tooltip's own since PR 30, sharp at every DPI; the arrow
/// stays three times bigger).
pub fn chip_pic(scale: f32) -> Option<(Pic, i32)> {
    let look = crate::tip_window::Look {
        fill: [0x24, 0x1d, 0x33],
        ink: [0xf7, 0xf0, 0xff],
        divider: [0xbc, 0x82, 0xf3, 0xff],
        font: "Segoe UI".into(),
    };
    let b = crate::tip_window::Bubble::draw("Claude", &look, glow::label_scale(scale))?;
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
    compose_with(page, scale, look, pointer, glow::Sizes::LOOK);
}

/// [`compose`] at other sizes (Max's CSS as it is, for the check against a browser's render).
pub fn compose_with(
    page: &mut crate::png_image::Rgba,
    scale: f32,
    look: &Look,
    pointer: Option<(f64, f64)>,
    sizes: glow::Sizes,
) {
    let (w, h) = (
        i32::try_from(page.width).unwrap_or(0),
        i32::try_from(page.height).unwrap_or(0),
    );
    let tables = glow::Tables::with(look, scale, sizes);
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
        let (pic, at) = glow::pointer_pic(scale, &glow::arrow(scale), chip.as_ref(), Some(0.35));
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
        // The tooltip's own bubble (PR 30; PR 27 drew it three times bigger, and Max found it too big).
        let (iw, ih) = (pic.w - 2 * m, pic.h - 2 * m);
        assert!(iw > 30 && iw < 80, "width {iw}");
        assert!(ih > 14 && ih < 30, "height {ih}");
        // Inside its box, left of the text (padded 8 px): the fill, opaque.
        let i = (((pic.h / 2) * pic.w + m + 3) * 4) as usize;
        assert_eq!(pic.px[i + 3], 255);
        // Scaled for the DPI: at 2 it is twice as big (within the rounding), and so much smaller than the 3x arrow.
        let (pic2, m2) = chip_pic(2.0).expect("drawn");
        let ih2 = pic2.h - 2 * m2;
        assert!((ih2 - 2 * ih).abs() <= 3, "{ih} then {ih2}");
        let (a, pad) = glow::arrow(1.0);
        assert!(
            ih * 2 < a.h - 2 * pad,
            "the label is far smaller than the arrow"
        );
    }

    /// By hand: pictures of the glow at rest and grown, with the pointer, on a light and a dark page, into the folder
    /// `FB_GLOW_SHOTS` names (`cargo test -p fb glow_pictures -- --ignored`).
    #[test]
    #[ignore = "writes pictures for a person to look at"]
    fn glow_pictures() {
        let Some(dir) = std::env::var_os("FB_GLOW_SHOTS") else {
            return;
        };
        let dir = std::path::PathBuf::from(dir);
        // Optional page stills (`FB_GLOW_PAGES`: a folder of PNGs, each drawn at scale 1.5 as is) beside the plain
        // pages, for side-by-side checks against a browser's render of Max's CSS.
        let pages = std::env::var_os("FB_GLOW_PAGES").map(std::path::PathBuf::from);
        let (w, h) = (1428u32, 660u32);
        let mut backs: Vec<(String, Option<crate::png_image::Rgba>, [u8; 4])> = vec![
            ("light".into(), None, [250, 250, 252, 255]),
            ("dark".into(), None, [24, 24, 28, 255]),
            ("white".into(), None, [255, 255, 255, 255]),
            ("black".into(), None, [0, 0, 0, 255]),
        ];
        if let Some(p) = &pages {
            for e in std::fs::read_dir(p).expect("the pages' folder").flatten() {
                let path = e.path();
                if path.extension().is_some_and(|x| x == "png") {
                    let bytes = std::fs::read(&path).expect("read");
                    let img = crate::png_image::decode_png(&bytes, 1 << 26).expect("a PNG");
                    let name = path.file_stem().unwrap().to_string_lossy().into_owned();
                    backs.push((name, Some(img), [0; 4]));
                }
            }
        }
        for (bg, still, page) in &backs {
            for (name, level, pointer) in [
                ("rest", 0.0, None),
                ("grown", 1.0, Some((420.0, 260.0))),
                ("grown-bare", 1.0, None),
            ] {
                for scale in [1.0f32, 1.5] {
                    if still.is_some() && scale != 1.5 {
                        continue;
                    }
                    let (sw, sh) = ((w as f32 * scale) as u32, (h as f32 * scale) as u32);
                    let img = still.clone().unwrap_or_else(|| crate::png_image::Rgba {
                        width: sw,
                        height: sh,
                        pixels: page.repeat((sw * sh) as usize),
                    });
                    let look = Look {
                        opacity: 1.0,
                        r: glow::R_OPEN,
                        level,
                        angles: [40.0, 200.0],
                    };
                    let p = pointer
                        .map(|(x, y): (f64, f64)| (x * f64::from(scale), y * f64::from(scale)));
                    // The app's look, and Max's CSS at its own size (as a browser draws it).
                    for (tag, sizes) in [("", glow::Sizes::LOOK), ("css-", glow::Sizes::CSS)] {
                        let mut img = img.clone();
                        compose_with(&mut img, scale, &look, p, sizes);
                        let png = crate::png_image::encode_png(&img).expect("encoded");
                        let file = format!("glow-{tag}{name}-{bg}-{scale}x.png");
                        std::fs::write(dir.join(file), png).expect("written");
                    }
                }
            }
        }
    }

    #[test]
    fn a_picture_of_the_glow_lights_the_edges_only() {
        let (w, h) = (700u32, 500u32);
        let mut page = crate::png_image::Rgba {
            width: w,
            height: h,
            pixels: [255u8, 255, 255, 255].repeat((w * h) as usize),
        };
        let look = Look {
            opacity: 1.0,
            r: glow::R_OPEN,
            level: 1.0,
            angles: [0.0; 2],
        };
        compose(&mut page, 1.0, &look, Some((350.0, 250.0)));
        let at = |x: u32, y: u32| {
            let i = ((y * w + x) * 4) as usize;
            [page.pixels[i], page.pixels[i + 1], page.pixels[i + 2]]
        };
        // The top edge's middle: the gradient's start, a purple tint over the white page (a haze, not a bar).
        let top = at(350, 0);
        assert!(
            top[1] < 225 && top[1] < top[0] && top[1] < top[2],
            "{top:?}"
        );
        assert!(top[0] > 180, "see-through: {top:?}");
        // The page's middle beside the pointer stays white.
        assert_eq!(at(300, 250), [255, 255, 255]);
        // The pointer's arrow below its tip is drawn (its fill, past the white edge).
        assert_ne!(at(356, 274), [255, 255, 255]);
    }
}
