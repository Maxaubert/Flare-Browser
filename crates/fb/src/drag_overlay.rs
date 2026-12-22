//! What a carried tab draws over the page (split view, step 2): the preview of the pane it would take (drop preview
//! 1B: a faint neutral pane with the accent's line, a shadow and a card with the tab's icon and title) and the chip
//! that follows the pointer (2A: a small pill). The page is a native child window, so both are layered click-through
//! windows of our own (`fb_win::layered`), as the popup's frame is. Pixels are premultiplied BGRA.

use windows_sys::Win32::Foundation::{COLORREF, HWND, POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    ANTIALIASED_QUALITY, CLIP_DEFAULT_PRECIS, ClientToScreen, CreateCompatibleDC, CreateFontW,
    DEFAULT_CHARSET, DEFAULT_PITCH, DT_CALCRECT, DT_CENTER, DT_END_ELLIPSIS, DT_NOPREFIX,
    DT_SINGLELINE, DT_VCENTER, DeleteDC, DeleteObject, DrawTextW, FW_NORMAL, FW_SEMIBOLD, GdiFlush,
    HDC, HGDIOBJ, OUT_DEFAULT_PRECIS, SelectObject, SetBkMode, SetTextColor, TRANSPARENT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DestroyWindow, GWL_EXSTYLE, GetWindowLongPtrW, HWND_TOP, IsWindowVisible, SW_HIDE,
    SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowPos, ShowWindow,
    WS_EX_TRANSPARENT,
};

use fb_win::layered;

use crate::png_image::Rgba;

const PANE_CLASS: &[u16] = &[
    b'F' as u16,
    b'b' as u16,
    b'D' as u16,
    b'r' as u16,
    b'o' as u16,
    b'p' as u16,
    0,
];
const CHIP_CLASS: &[u16] = &[
    b'F' as u16,
    b'b' as u16,
    b'C' as u16,
    b'h' as u16,
    b'i' as u16,
    b'p' as u16,
    0,
];

/// The theme's colours as the two windows use them (RGB).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Look {
    pub panel: [u8; 3],
    pub ink: [u8; 3],
    pub accent: [u8; 3],
    /// The screen composes in linear light (HDR): translucent pixels look stronger, so they are drawn fainter.
    pub linear: bool,
}

/// A picture with alpha: premultiplied BGRA, top down.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Art {
    pub w: i32,
    pub h: i32,
    pub px: Vec<u8>,
}

impl Art {
    fn clear(w: i32, h: i32) -> Art {
        let (w, h) = (w.max(1), h.max(1));
        Art {
            w,
            h,
            px: vec![0; w as usize * h as usize * 4],
        }
    }

    /// Lays `rgb` at `alpha` (0 to 1) over the pixel at `(x, y)`.
    fn blend(&mut self, x: i32, y: i32, rgb: [u8; 3], alpha: f32) {
        if x < 0 || y < 0 || x >= self.w || y >= self.h || alpha <= 0.0 {
            return;
        }
        let a = alpha.min(1.0);
        let at = (y * self.w + x) as usize * 4;
        for (i, c) in [rgb[2], rgb[1], rgb[0]].into_iter().enumerate() {
            let under = f32::from(self.px[at + i]);
            self.px[at + i] = (f32::from(c) * a + under * (1.0 - a)).round() as u8;
        }
        let under = f32::from(self.px[at + 3]);
        self.px[at + 3] = (255.0 * a + under * (1.0 - a)).round() as u8;
    }

    /// Lays `top` over this picture with its corner at `(x, y)`.
    fn paste(&mut self, top: &Art, x: i32, y: i32) {
        for ty in 0..top.h {
            for tx in 0..top.w {
                let (dx, dy) = (x + tx, y + ty);
                if dx < 0 || dy < 0 || dx >= self.w || dy >= self.h {
                    continue;
                }
                let from = (ty * top.w + tx) as usize * 4;
                let at = (dy * self.w + dx) as usize * 4;
                let keep = 255 - u32::from(top.px[from + 3]);
                for i in 0..4 {
                    let under = (u32::from(self.px[at + i]) * keep + 127) / 255;
                    self.px[at + i] = (u32::from(top.px[from + i]) + under).min(255) as u8;
                }
            }
        }
    }
}

/// The distance from the centre of pixel `(x, y)` to the edge of the rounded box `(l, t, w, h)` with `r` corners:
/// under 0 inside.
fn outside(x: i32, y: i32, (l, t, w, h): (f32, f32, f32, f32), r: f32) -> f32 {
    let r = r.min(w / 2.0).min(h / 2.0).max(0.0);
    let dx = (x as f32 + 0.5 - (l + w / 2.0)).abs() - (w / 2.0 - r);
    let dy = (y as f32 + 0.5 - (t + h / 2.0)).abs() - (h / 2.0 - r);
    let corner = (dx.max(0.0).powi(2) + dy.max(0.0).powi(2)).sqrt();
    corner + dx.max(dy).min(0.0) - r
}

/// A rounded box in a picture: its fill, a line inside its edge and a shadow around it.
struct Panel {
    at: (f32, f32, f32, f32),
    radius: f32,
    fill: ([u8; 3], f32),
    /// The line's width, colour and alpha.
    line: (f32, [u8; 3], f32),
    /// The shadow's drop, blur and alpha.
    shadow: (f32, f32, f32),
}

impl Panel {
    fn draw(&self, art: &mut Art) {
        let (l, t, w, h) = self.at;
        let (drop, blur, dark) = self.shadow;
        // Deep inside, every pixel is the fill: written at once, a pane can be millions of pixels.
        let edge = (self.radius.max(self.line.0) + 1.0).ceil();
        let (ix0, ix1) = ((l + edge) as i32, ((l + w - edge) as i32).min(art.w));
        let (iy0, iy1) = ((t + edge) as i32, (t + h - edge) as i32);
        let (rgb, a) = self.fill;
        let flat = [
            (f32::from(rgb[2]) * a).round() as u8,
            (f32::from(rgb[1]) * a).round() as u8,
            (f32::from(rgb[0]) * a).round() as u8,
            (255.0 * a).round() as u8,
        ];
        for y in 0..art.h {
            let mut x = 0;
            while x < art.w {
                if y >= iy0 && y < iy1 && x == ix0 && ix1 > ix0 {
                    let row = (y * art.w) as usize * 4;
                    let inner = &mut art.px[row + x as usize * 4..row + ix1 as usize * 4];
                    for p in inner.as_chunks_mut::<4>().0 {
                        *p = flat;
                    }
                    x = ix1;
                    continue;
                }
                let d = outside(x, y, self.at, self.radius);
                let cover = (0.5 - d).clamp(0.0, 1.0);
                if cover < 1.0 && dark > 0.0 {
                    let s = outside(x, y, (l, t + drop, w, h), self.radius);
                    let fall = (1.0 - (s / blur.max(1.0)).clamp(0.0, 1.0)).powi(2);
                    art.blend(x, y, [0, 0, 0], dark * fall * (1.0 - cover));
                }
                if cover > 0.0 {
                    let (width, line, strength) = self.line;
                    let inner = (0.5 - (d + width)).clamp(0.0, 1.0);
                    art.blend(x, y, rgb, a * inner);
                    art.blend(x, y, line, strength * (cover - inner).max(0.0));
                }
                x += 1;
            }
        }
    }
}

/// The room around a preview for its shadow, device pixels.
pub fn pane_margin(scale: f32) -> i32 {
    (24.0 * scale).round() as i32
}

/// The preview of a pane `w` by `h` (device pixels), with `card` in its middle: the picture is [`pane_margin`]
/// larger on each side.
pub fn pane_art(w: i32, h: i32, scale: f32, look: &Look, card: Option<&Art>) -> Art {
    let m = pane_margin(scale);
    let mut art = Art::clear(w + 2 * m, h + 2 * m);
    let k = if look.linear { 0.6 } else { 1.0 };
    Panel {
        at: (m as f32, m as f32, w as f32, h as f32),
        radius: 8.0 * scale,
        fill: ([0x88, 0x88, 0x88], 0.2 * k),
        line: (2.0 * scale, look.accent, 1.0),
        shadow: (8.0 * scale, 18.0 * scale, 0.45 * k),
    }
    .draw(&mut art);
    if let Some(card) = card {
        art.paste(card, m + (w - card.w) / 2, m + (h - card.h) / 2);
    }
    art
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

fn colorref([r, g, b]: [u8; 3]) -> COLORREF {
    u32::from(r) | (u32::from(g) << 8) | (u32::from(b) << 16)
}

/// One line of text in a box of an opaque picture.
struct Line<'a> {
    text: &'a str,
    size: f32,
    bold: bool,
    ink: [u8; 3],
    at: (i32, i32, i32, i32),
    centred: bool,
}

/// Runs `f` with a memory DC that has the line's font selected.
fn with_font<T>(size: f32, bold: bool, f: impl FnOnce(HDC) -> T) -> Option<T> {
    let face: Vec<u16> = "Segoe UI".encode_utf16().chain(Some(0)).collect();
    let weight = if bold { FW_SEMIBOLD } else { FW_NORMAL };
    // SAFETY: a memory DC and a font made here, both let go before the return.
    unsafe {
        let dc = CreateCompatibleDC(std::ptr::null_mut());
        if dc.is_null() {
            return None;
        }
        let font = CreateFontW(
            -(size.round() as i32),
            0,
            0,
            0,
            weight as i32,
            0,
            0,
            0,
            u32::from(DEFAULT_CHARSET),
            u32::from(OUT_DEFAULT_PRECIS),
            u32::from(CLIP_DEFAULT_PRECIS),
            u32::from(ANTIALIASED_QUALITY),
            u32::from(DEFAULT_PITCH),
            face.as_ptr(),
        );
        let old = SelectObject(dc, font as HGDIOBJ);
        let out = f(dc);
        SelectObject(dc, old);
        DeleteObject(font as HGDIOBJ);
        DeleteDC(dc);
        Some(out)
    }
}

/// The width of `text` on one line, device pixels.
fn text_width(text: &str, size: f32, bold: bool) -> i32 {
    let t = wide(text);
    let len = i32::try_from(t.len()).unwrap_or(0);
    if len == 0 {
        return 0;
    }
    with_font(size, bold, |dc| {
        let mut r = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        // SAFETY: `t` is `len` long and lives for the call; DT_CALCRECT only measures.
        unsafe {
            DrawTextW(
                dc,
                t.as_ptr(),
                len,
                &raw mut r,
                DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX,
            );
        }
        r.right
    })
    .unwrap_or(0)
}

/// Draws the lines into `art`, which is opaque where they go (GDI writes no alpha).
fn draw_lines(art: &mut Art, lines: &[Line]) {
    for line in lines {
        let t = wide(line.text);
        let len = i32::try_from(t.len()).unwrap_or(0);
        if len == 0 {
            continue;
        }
        with_font(line.size, line.bold, |dc| {
            // SAFETY: the DIB is this picture's size; the copies stay inside its `w * h * 4` bytes; it is taken out of
            // the DC and deleted before the return.
            unsafe {
                let Some((bmp, bits)) = layered::dib32(dc, art.w, art.h) else {
                    return;
                };
                std::ptr::copy_nonoverlapping(art.px.as_ptr(), bits, art.px.len());
                let old = SelectObject(dc, bmp as HGDIOBJ);
                SetBkMode(dc, TRANSPARENT as i32);
                SetTextColor(dc, colorref(line.ink));
                let (x, y, w, h) = line.at;
                let mut r = RECT {
                    left: x,
                    top: y,
                    right: x + w,
                    bottom: y + h,
                };
                let centre = if line.centred { DT_CENTER } else { 0 };
                DrawTextW(
                    dc,
                    t.as_ptr(),
                    len,
                    &raw mut r,
                    DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX | centre,
                );
                GdiFlush();
                // GDI leaves the alpha byte at 0 where it wrote: the alpha stays what it was.
                let drawn = std::slice::from_raw_parts(bits, art.px.len());
                let pairs = art
                    .px
                    .as_chunks_mut::<4>()
                    .0
                    .iter_mut()
                    .zip(drawn.as_chunks::<4>().0);
                for (to, from) in pairs {
                    to[..3].copy_from_slice(&from[..3]);
                }
                SelectObject(dc, old);
                DeleteObject(bmp as HGDIOBJ);
            }
        });
    }
}

/// The tab's icon `side` pixels square; a tile with the title's first letter when it has none.
fn icon_art(icon: Option<&Rgba>, title: &str, side: i32, look: &Look) -> Art {
    let mut art = Art::clear(side, side);
    if let Some(img) = icon {
        let (w, h) = (img.width as i32, img.height as i32);
        for y in 0..h {
            for x in 0..w {
                let at = (y * w + x) as usize * 4;
                if let Some(p) = img.pixels.get(at..at + 4) {
                    art.blend(
                        x + (side - w) / 2,
                        y + (side - h) / 2,
                        [p[0], p[1], p[2]],
                        f32::from(p[3]) / 255.0,
                    );
                }
            }
        }
        return art;
    }
    Panel {
        at: (0.0, 0.0, side as f32, side as f32),
        radius: side as f32 / 4.0,
        fill: (look.accent, 1.0),
        line: (0.0, look.accent, 0.0),
        shadow: (0.0, 0.0, 0.0),
    }
    .draw(&mut art);
    let letter: String = title.chars().take(1).flat_map(char::to_uppercase).collect();
    draw_lines(
        &mut art,
        &[Line {
            text: &letter,
            size: side as f32 * 0.6,
            bold: true,
            ink: look.panel,
            at: (0, 0, side, side),
            centred: true,
        }],
    );
    art
}

/// The card in a preview's middle: the icon over the title, "Replace with" above both when the drop replaces. At
/// most `max_w` wide.
pub fn card_art(
    title: &str,
    icon: Option<&Rgba>,
    look: &Look,
    scale: f32,
    replace: bool,
    max_w: i32,
) -> Art {
    let px = |v: f32| (v * scale).round() as i32;
    let size = 12.5 * scale;
    let note = if replace { "Replace with" } else { "" };
    let inner = text_width(title, size, false)
        .max(text_width(note, size, true))
        .max(px(32.0))
        .min(max_w - px(36.0))
        .max(px(32.0));
    let line = px(18.0);
    let top = px(14.0) + if replace { line + px(6.0) } else { 0 };
    let (w, h) = (inner + px(36.0), top + px(42.0) + line + px(14.0));
    let mut art = Art::clear(w, h);
    Panel {
        at: (0.0, 0.0, w as f32, h as f32),
        radius: 8.0 * scale,
        fill: (look.panel, 1.0),
        line: (scale.max(1.0), look.ink, 0.1),
        shadow: (0.0, 0.0, 0.0),
    }
    .draw(&mut art);
    draw_lines(
        &mut art,
        &[
            Line {
                text: note,
                size,
                bold: true,
                ink: look.accent,
                at: (px(18.0), px(14.0), inner, line),
                centred: true,
            },
            Line {
                text: title,
                size,
                bold: false,
                ink: look.ink,
                at: (px(18.0), top + px(42.0), inner, line),
                centred: true,
            },
        ],
    );
    art.paste(
        &icon_art(icon, title, px(32.0), look),
        (w - px(32.0)) / 2,
        top,
    );
    art
}

/// The chip's room for its shadow, device pixels.
pub fn chip_margin(scale: f32) -> i32 {
    (20.0 * scale).round() as i32
}

/// The drag chip: a pill with the icon and the title, at most 180 logical px wide, [`chip_margin`] around it.
pub fn chip_art(title: &str, icon: Option<&Rgba>, look: &Look, scale: f32) -> Art {
    let px = |v: f32| (v * scale).round() as i32;
    let size = 12.5 * scale;
    let text = text_width(title, size, false).min(px(180.0) - px(46.0));
    let (w, h) = (text + px(46.0), px(30.0));
    let m = chip_margin(scale);
    let mut art = Art::clear(w + 2 * m, h + 2 * m);
    Panel {
        at: (m as f32, m as f32, w as f32, h as f32),
        radius: h as f32 / 2.0,
        fill: (look.panel, 1.0),
        line: (scale.max(1.0), look.ink, 0.18),
        shadow: (
            6.0 * scale,
            14.0 * scale,
            if look.linear { 0.3 } else { 0.5 },
        ),
    }
    .draw(&mut art);
    draw_lines(
        &mut art,
        &[Line {
            text: title,
            size,
            bold: false,
            ink: look.ink,
            at: (m + px(32.0), m, text, h),
            centred: false,
        }],
    );
    art.paste(
        &icon_art(icon, title, px(16.0), look),
        m + px(8.0),
        m + (h - px(16.0)) / 2,
    );
    art
}

/// The chip outside the window (the user's pick 2A): a small window with the tab's icon and title in its title
/// bar.
pub fn window_art(title: &str, icon: Option<&Rgba>, look: &Look, scale: f32) -> Art {
    let px = |v: f32| (v * scale).round() as i32;
    let (w, h, bar) = (px(190.0), px(122.0), px(28.0));
    let m = chip_margin(scale);
    let mut art = Art::clear(w + 2 * m, h + 2 * m);
    Panel {
        at: (m as f32, m as f32, w as f32, h as f32),
        radius: 8.0 * scale,
        fill: (look.panel, 1.0),
        line: (scale.max(1.0), look.ink, 0.25),
        shadow: (
            6.0 * scale,
            14.0 * scale,
            if look.linear { 0.3 } else { 0.5 },
        ),
    }
    .draw(&mut art);
    // The sidebar strip and the page of the window to be.
    for (x, y, bw, bh, a) in [
        (8.0, 36.0, 40.0, 78.0, 0.08),
        (54.0, 36.0, 128.0, 78.0, 0.14),
    ] {
        Panel {
            at: (
                (m + px(x)) as f32,
                (m + px(y)) as f32,
                px(bw) as f32,
                px(bh) as f32,
            ),
            radius: 4.0 * scale,
            fill: (look.ink, a),
            line: (0.0, look.ink, 0.0),
            shadow: (0.0, 0.0, 0.0),
        }
        .draw(&mut art);
    }
    draw_lines(
        &mut art,
        &[Line {
            text: title,
            size: 12.0 * scale,
            bold: false,
            ink: look.ink,
            at: (m + px(32.0), m, w - px(40.0), bar),
            centred: false,
        }],
    );
    art.paste(
        &icon_art(icon, title, px(16.0), look),
        m + px(8.0),
        m + (bar - px(16.0)) / 2,
    );
    art
}

/// One layered window of ours: made hidden at its first picture.
pub struct Overlay {
    class: &'static [u16],
    hwnd: Option<HWND>,
    /// Where its box stands in the main window's client area (without the shadow's room).
    pub shown: Option<(i32, i32, i32, i32)>,
}

impl Overlay {
    pub fn pane() -> Self {
        Self {
            class: PANE_CLASS,
            hwnd: None,
            shown: None,
        }
    }

    pub fn chip() -> Self {
        Self {
            class: CHIP_CLASS,
            hwnd: None,
            shown: None,
        }
    }

    /// Shows `art` with its corner `margin` up and left of the box `at` (client pixels of `owner`).
    pub fn show(&mut self, owner: isize, at: (i32, i32, i32, i32), margin: i32, art: &Art) {
        let mut p = POINT {
            x: at.0 - margin,
            y: at.1 - margin,
        };
        // SAFETY: a plain query on our own main window.
        if unsafe { ClientToScreen(owner as HWND, &raw mut p) } == 0 {
            return;
        }
        let hwnd = match self.hwnd {
            Some(h) => h,
            None => {
                let Some(h) = layered::create_overlay(self.class, owner, (p.x, p.y, 1, 1)) else {
                    return;
                };
                self.hwnd = Some(h);
                h
            }
        };
        if let Err(why) = layered::put_pixels(hwnd as isize, p, art.w, art.h, &art.px) {
            log::warn!("the drag's picture: {why}");
            return;
        }
        if self.shown.is_none() {
            // SAFETY: our own window, shown without activation.
            unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
        }
        self.shown = Some(at);
    }

    /// Above the main window's other owned windows.
    pub fn raise(&self) {
        if let Some(h) = self.hwnd {
            // SAFETY: our own window, its place in the order only.
            unsafe {
                SetWindowPos(
                    h,
                    HWND_TOP,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
        }
    }

    pub fn hide(&mut self) {
        if let (Some(h), true) = (self.hwnd, self.shown.take().is_some()) {
            // SAFETY: our own window.
            unsafe { ShowWindow(h, SW_HIDE) };
        }
    }

    /// What the e2e reads.
    pub fn facts(&self) -> serde_json::Value {
        let Some(h) = self.hwnd else {
            return serde_json::Value::Null;
        };
        // SAFETY: plain queries on our own window.
        let (visible, ex) = unsafe {
            (
                IsWindowVisible(h) != 0,
                GetWindowLongPtrW(h, GWL_EXSTYLE) as u32,
            )
        };
        serde_json::json!({
            "box": self.shown.map(|(x, y, w, h)| [x, y, w, h]),
            "visible": visible,
            "click_through": ex & WS_EX_TRANSPARENT != 0,
        })
    }
}

impl Drop for Overlay {
    fn drop(&mut self) {
        if let Some(h) = self.hwnd.take() {
            // SAFETY: our own window, made in `show`, destroyed once.
            unsafe { DestroyWindow(h) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOOK: Look = Look {
        panel: [31, 31, 30],
        ink: [222, 218, 207],
        accent: [254, 143, 52],
        linear: false,
    };

    fn at(a: &Art, x: i32, y: i32) -> [u8; 4] {
        let i = (y * a.w + x) as usize * 4;
        [a.px[i], a.px[i + 1], a.px[i + 2], a.px[i + 3]]
    }

    #[test]
    fn a_preview_is_a_faint_pane_with_the_accent_line_and_a_shadow() {
        let a = pane_art(300, 200, 1.0, &LOOK, None);
        let m = pane_margin(1.0);
        assert_eq!((a.w, a.h), (300 + 2 * m, 200 + 2 * m));
        // Inside: a fifth of a neutral grey.
        assert_eq!(at(&a, m + 150, m + 100), [27, 27, 27, 51]);
        // The line on its left edge: the accent, opaque, as BGRA.
        assert_eq!(at(&a, m, m + 100), [52, 143, 254, 255]);
        // Under it the shadow, and nothing far out.
        let under = at(&a, m + 150, m + 200 + 3);
        assert!(under[3] > 0 && under[..3] == [0, 0, 0], "{under:?}");
        assert_eq!(at(&a, 0, 0), [0, 0, 0, 0]);
    }

    #[test]
    fn a_card_and_a_chip_hold_their_text_and_keep_their_width() {
        let card = card_art("A page", None, &LOOK, 1.0, false, 400);
        let replace = card_art("A page", None, &LOOK, 1.0, true, 400);
        assert!(replace.h > card.h);
        let long = card_art(&"word ".repeat(80), None, &LOOK, 1.0, false, 200);
        assert!(long.w <= 200);
        let chip = chip_art(&"word ".repeat(80), None, &LOOK, 1.0);
        assert_eq!(chip.w, 180 + 2 * chip_margin(1.0));
        // The text is drawn and the pill stays opaque under it.
        let m = chip_margin(1.0);
        let row: Vec<[u8; 4]> = (m + 32..m + 160).map(|x| at(&chip, x, m + 15)).collect();
        assert!(row.iter().all(|p| p[3] == 255));
        assert!(row.iter().any(|p| p[..3] != [30, 31, 31]));
    }

    #[test]
    fn a_window_is_hidden_until_shown_and_takes_no_pointer() {
        let mut o = Overlay::chip();
        assert_eq!(o.facts(), serde_json::Value::Null);
        // Far off any screen.
        let owner =
            layered::create_overlay(CHIP_CLASS, 0, (-32000, -32000, 4, 4)).expect("an owner");
        let art = chip_art("x", None, &LOOK, 1.0);
        o.show(owner as isize, (10, 10, 20, 20), chip_margin(1.0), &art);
        let f = o.facts();
        assert_eq!(
            (&f["visible"], &f["click_through"]),
            (&serde_json::json!(true), &serde_json::json!(true))
        );
        o.hide();
        assert_eq!(o.facts()["visible"], false);
        drop(o);
        // SAFETY: the window made above.
        unsafe { DestroyWindow(owner) };
    }
}
