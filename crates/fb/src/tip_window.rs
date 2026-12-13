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
//! focus, or another app comes to the front ([`may_show`]), as for the pointer leaving the icon. It is destroyed
//! with its value ([`TipWindow`]'s `Drop`).

use windows_sys::Win32::Foundation::{COLORREF, HWND, POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, ClientToScreen, CreateCompatibleDC, CreateFontW,
    CreateSolidBrush, DEFAULT_CHARSET, DEFAULT_PITCH, DT_CALCRECT, DT_EDITCONTROL, DT_NOPREFIX,
    DT_WORDBREAK, DeleteDC, DeleteObject, DrawTextW, FW_NORMAL, FillRect, GdiFlush, GetDC,
    GetTextMetricsW, HDC, HFONT, HGDIOBJ, OUT_DEFAULT_PRECIS, ReleaseDC, SelectObject, SetBkMode,
    SetTextColor, TEXTMETRICW, TRANSPARENT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DestroyWindow, GA_ROOTOWNER, GW_OWNER, GWL_EXSTYLE, GetAncestor, GetForegroundWindow,
    GetWindow, GetWindowLongPtrW, GetWindowRect, IsWindowVisible, SW_SHOWNOACTIVATE, ShowWindow,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
};

use fb_win::layered;
use fb_win::tip_look::{self, PAD_X, PAD_Y, Rgb, Rgba, TEXT_MAX_W};

/// A tooltip may show (or stay): the app is in front, its window `main` or one it owns (a popup's frame, a dialog)
/// is the foreground window. `fg_root` is the foreground window's root owner. The e2e's window never takes the
/// foreground (it is unfocusable), so there it always may.
pub fn may_show(e2e: bool, main: isize, fg_root: isize) -> bool {
    e2e || (fg_root != 0 && fg_root == main)
}

/// The foreground window's root owner (0 when there is none).
pub fn foreground_root() -> isize {
    // SAFETY: plain queries; a null window gives null.
    unsafe {
        let fg = GetForegroundWindow();
        if fg.is_null() {
            return 0;
        }
        GetAncestor(fg, GA_ROOTOWNER) as isize
    }
}

/// The bubble's colours and font, from the theme (`Theme.side-flat`, `Theme.text`, `Theme.divider`,
/// `Theme.font-ui`).
#[derive(Clone, Debug)]
pub struct Look {
    pub fill: Rgb,
    pub ink: Rgb,
    /// A shortcut's colour, at the text's end.
    pub dim: Rgb,
    pub divider: Rgba,
    pub font: String,
}

/// The longest text a bubble draws, in characters, and its most lines: a tab's or a bookmark's title is the page's
/// own and can be any length (a long address with no space in it is the common case). The rest is cut, with an
/// ellipsis.
pub const MAX_CHARS: usize = 280;
pub const MAX_LINES: i32 = 6;

/// The bubble drawn: its size in device pixels and its box's pixels (BGRA, the fill and the text).
pub struct Bubble {
    pub w: i32,
    pub h: i32,
    inner: Vec<u8>,
    border: Rgb,
    scale: f32,
    /// The text as drawn (cut, with its ellipsis), for the tests.
    #[cfg(test)]
    shown: String,
}

/// `text` cut to [`MAX_CHARS`] characters, an ellipsis in place of the rest.
fn cut(text: &str) -> std::borrow::Cow<'_, str> {
    match text.char_indices().nth(MAX_CHARS) {
        Some((i, _)) => format!("{}\u{2026}", &text[..i]).into(),
        None => text.into(),
    }
}

/// A label's shortcut, written "Name (Ctrl+K)": the name and the key, drawn apart with the key dim. A title of a
/// page that only ends in brackets is left whole.
fn split_key(text: &str) -> (&str, Option<&str>) {
    let Some((name, key)) = text.strip_suffix(')').and_then(|t| t.rsplit_once(" (")) else {
        return (text, None);
    };
    let is_key = ["Ctrl+", "Alt+", "Shift+"]
        .iter()
        .any(|m| key.starts_with(m))
        || key
            .strip_prefix('F')
            .is_some_and(|n| n.parse::<u8>().is_ok_and(|n| (1..=12).contains(&n)));
    if is_key && !name.is_empty() {
        (name, Some(key))
    } else {
        (text, None)
    }
}

/// The room between a label and its shortcut, logical pixels.
const KEY_GAP: f32 = 10.0;

/// The largest `k` in `0..=n` for which `fits(k)` holds, `fits` being true up to some point and false after it.
fn longest_fit(n: usize, mut fits: impl FnMut(usize) -> bool) -> usize {
    let (mut lo, mut hi) = (0, n);
    while lo < hi {
        let mid = lo + (hi - lo).div_ceil(2);
        if fits(mid) {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    lo
}

/// The first `k` characters of `chars` and an ellipsis, as UTF-16.
fn shortened(chars: &[char], k: usize) -> Vec<u16> {
    let mut s: String = chars[..k.min(chars.len())].iter().collect();
    s.push('\u{2026}');
    s.encode_utf16().collect()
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
    /// Draws the bubble for `text` at `scale`: the text wrapped at 312 logical pixels (a word longer than that is
    /// broken), at most [`MAX_CHARS`] characters on [`MAX_LINES`] lines, padded 8 across and 4 down. None when GDI
    /// could not draw it or the text is empty.
    pub fn draw(text: &str, look: &Look, scale: f32) -> Option<Bubble> {
        if text.is_empty() {
            return None;
        }
        let s = if scale.is_finite() && scale > 0.0 {
            scale
        } else {
            1.0
        };
        let (name, key) = split_key(text);
        let mut chars: Vec<u16> = cut(name).encode_utf16().collect();
        let mut key: Vec<u16> = key.unwrap_or("").encode_utf16().collect();
        let mut n = i32::try_from(chars.len()).ok()?;
        // `DT_EDITCONTROL`: a word wider than the line breaks inside it (as an edit control does), and a last line
        // that does not fit whole is left out.
        let flags = DT_WORDBREAK | DT_EDITCONTROL | DT_NOPREFIX;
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
            let mut tm: TEXTMETRICW = std::mem::zeroed();
            GetTextMetricsW(dc, &raw mut tm);
            let max_h = (tm.tmHeight.max(1)) * MAX_LINES;
            if r.bottom - r.top > max_h {
                // Wide glyphs (CJK, emoji, wide capitals) need more than MAX_LINES lines before MAX_CHARS: the text is
                // shortened until it fits, with an ellipsis (audit 2026-12-07, finding 36: the lines past the box were
                // dropped with no sign).
                let all: Vec<char> = cut(name).trim_end_matches('\u{2026}').chars().collect();
                let calc = |k: usize| {
                    let mut c = shortened(&all, k);
                    let mut rr = RECT {
                        left: 0,
                        top: 0,
                        right: max_w,
                        bottom: 0,
                    };
                    let len = i32::try_from(c.len()).unwrap_or(0);
                    DrawTextW(dc, c.as_mut_ptr(), len, &raw mut rr, flags | DT_CALCRECT);
                    rr
                };
                let k = longest_fit(all.len(), |k| {
                    let rr = calc(k);
                    rr.bottom - rr.top <= max_h
                });
                chars = shortened(&all, k);
                n = i32::try_from(chars.len()).unwrap_or(0);
                r = calc(k);
            }
            let (tw, th) = (
                (r.right - r.left).clamp(1, max_w),
                (r.bottom - r.top).clamp(1, max_h),
            );
            let (px, py) = ((PAD_X * s).round() as i32, (PAD_Y * s).round() as i32);
            // The shortcut's room, after the name.
            let mut kr = RECT {
                left: 0,
                top: 0,
                right: max_w,
                bottom: 0,
            };
            let kn = i32::try_from(key.len()).unwrap_or(0);
            if kn > 0 {
                DrawTextW(dc, key.as_mut_ptr(), kn, &raw mut kr, flags | DT_CALCRECT);
            }
            let gap = (KEY_GAP * s).round() as i32;
            let extra = if kn > 0 { gap + kr.right - kr.left } else { 0 };
            let (w, h) = (tw + extra + 2 * px, th + 2 * py);
            let mut out = None;
            if let Some((bmp, bits)) = layered::dib32(dc, w, h) {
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
                if kn > 0 {
                    SetTextColor(dc, colorref(look.dim));
                    let mut at = RECT {
                        left: px + tw + gap,
                        top: py,
                        right: w - px,
                        bottom: py + th,
                    };
                    DrawTextW(dc, key.as_mut_ptr(), kn, &raw mut at, flags);
                }
                GdiFlush();
                let len = usize::try_from(w).unwrap_or(0) * usize::try_from(h).unwrap_or(0) * 4;
                let inner = std::slice::from_raw_parts(bits, len).to_vec();
                SelectObject(dc, old_bmp);
                DeleteObject(bmp as HGDIOBJ);
                out = Some(Bubble {
                    w,
                    h,
                    inner,
                    border: tip_look::border_over(look.fill, look.divider),
                    scale: s,
                    #[cfg(test)]
                    shown: String::from_utf16_lossy(&chars),
                });
            }
            SelectObject(dc, old_font);
            DeleteObject(f as HGDIOBJ);
            DeleteDC(dc);
            out
        }
    }

    /// The bubble framed as its window shows it: the rounded box, the hairline and the shadow, premultiplied BGRA,
    /// with the margin around the box (PR 25: Claude's pointer label is such a bubble).
    pub fn framed(&self) -> Option<(i32, i32, Vec<u8>, i32)> {
        let (w, h, px) =
            tip_look::pixels(self.w, self.h, self.scale, &self.inner, self.border, None)?;
        Some((w, h, px, tip_look::margin(self.scale)))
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
        arrow: Option<(tip_look::Edge, f32)>,
    ) -> Result<TipWindow, &'static str> {
        let (fw, fh, px) = tip_look::pixels(
            bubble.w,
            bubble.h,
            bubble.scale,
            &bubble.inner,
            bubble.border,
            arrow,
        )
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
            let hwnd =
                layered::create_overlay(CLASS, owner, (at.x, at.y, fw, fh)).ok_or("no-window")?;
            if let Err(e) = layered::put_pixels(hwnd as isize, at, fw, fh, &px) {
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

    /// Closes the window now (the same as dropping it).
    pub fn close(self) {
        drop(self);
    }
}

impl Drop for TipWindow {
    /// The window goes with its value, so no path that lets a tooltip go leaves its window on the screen.
    fn drop(&mut self) {
        // SAFETY: our own window, made in `show`; only here is it destroyed.
        unsafe {
            DestroyWindow(self.hwnd);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn look() -> Look {
        Look {
            fill: [0x1f, 0x1f, 0x1e],
            ink: [0xf0, 0xf0, 0xf0],
            dim: [0x92, 0x90, 0x89],
            divider: [0xff, 0xff, 0xff, 0x12],
            font: "Segoe UI".into(),
        }
    }

    /// The bubble's box as GDI drew it: its fill, and the text's ink inside (headless: a memory DC, no window).
    #[test]
    fn the_bubble_draws_its_text_on_its_fill() {
        let l = look();
        let b = Bubble::draw("Ad blocking", &l, 1.0).expect("drawn");
        assert!(b.w > 2 * 11 + 20 && b.w < 200, "width {}", b.w);
        assert!(b.h > 2 * 6 + 8 && b.h < 44, "height {}", b.h);
        assert_eq!(b.inner.len(), usize::try_from(b.w * b.h * 4).unwrap());
        let fill = [l.fill[2], l.fill[1], l.fill[0]];
        let px: Vec<[u8; 3]> = b
            .inner
            .as_chunks::<4>()
            .0
            .iter()
            .map(|p| [p[0], p[1], p[2]])
            .collect();
        // The padding is the fill; some pixels inside are ink.
        assert_eq!(px[0], fill);
        let inked = px.iter().filter(|p| **p != fill).count();
        assert!(inked > 20, "{inked} pixels of text");
        // Bigger at a bigger scale.
        let b2 = Bubble::draw("Ad blocking", &l, 2.0).expect("drawn");
        assert!(b2.w > b.w * 3 / 2 && b2.h > b.h * 3 / 2);
        assert!(Bubble::draw("", &l, 1.0).is_none());
    }

    /// A page's title with no space in it, of any length: the bubble stays inside its widest line and its most
    /// lines.
    #[test]
    fn a_long_word_breaks_and_a_long_text_is_cut() {
        let l = look();
        let long = "x".repeat(5000);
        let b = Bubble::draw(&long, &l, 1.0).expect("drawn");
        let one = Bubble::draw("x", &l, 1.0).expect("drawn");
        assert!(
            b.w <= (TEXT_MAX_W + 2.0 * PAD_X).round() as i32,
            "width {}",
            b.w
        );
        let line = one.h - 2 * 6;
        assert!(b.h <= line * MAX_LINES + 2 * 6 + 2, "height {}", b.h);
        assert!(b.h >= line * 2, "broken over lines: height {}", b.h);
        assert_eq!(cut(&long).chars().count(), MAX_CHARS + 1);
        assert_eq!(cut("short"), "short");
        assert!(cut(&"\u{e9}".repeat(400)).ends_with('\u{2026}'));
    }

    /// Audit 2026-12-07, finding 36: a title of wide glyphs that needs more than six lines before 280 characters is
    /// shortened to six lines with an ellipsis, not cut silently mid-title.
    #[test]
    fn wide_text_past_six_lines_ends_in_an_ellipsis() {
        let l = look();
        let one = Bubble::draw("x", &l, 1.0).expect("drawn");
        let line = one.h - 2 * 6;
        for text in ["\u{6f22}".repeat(270), "W".repeat(270)] {
            let b = Bubble::draw(&text, &l, 1.0).expect("drawn");
            assert!(b.shown.ends_with('\u{2026}'), "{:?}", b.shown);
            assert!(b.shown.chars().count() < text.chars().count(), "shortened");
            assert!(b.h <= line * MAX_LINES + 2 * 6 + 2, "height {}", b.h);
            // As much as fits: at least five lines' worth stayed.
            assert!(b.h >= line * 5, "height {} for six lines of {line}", b.h);
        }
        // A short title is drawn whole.
        assert_eq!(one.shown, "x");
        assert_eq!(longest_fit(10, |k| k <= 4), 4);
        assert_eq!(longest_fit(10, |_| true), 10);
        assert_eq!(longest_fit(10, |_| false), 0);
    }

    #[test]
    fn a_shortcut_is_drawn_apart_and_a_title_s_brackets_are_not_one() {
        assert_eq!(split_key("Settings (Ctrl+,)"), ("Settings", Some("Ctrl+,")));
        assert_eq!(split_key("Reload (F5)"), ("Reload", Some("F5")));
        assert_eq!(split_key("Back (Alt+Left)"), ("Back", Some("Alt+Left")));
        for t in ["GitHub (beta)", "Rust (F1 2026)", "(Ctrl+K)", "New tab"] {
            assert_eq!(split_key(t), (t, None));
        }
        let l = look();
        let plain = Bubble::draw("Settings", &l, 1.0).expect("drawn");
        let keyed = Bubble::draw("Settings (Ctrl+,)", &l, 1.0).expect("drawn");
        assert!(keyed.w > plain.w + 30 && keyed.h == plain.h);
    }

    #[test]
    fn a_tooltip_shows_only_while_the_app_is_in_front() {
        assert!(may_show(false, 10, 10));
        assert!(!may_show(false, 10, 11));
        assert!(!may_show(false, 10, 0));
        assert!(may_show(true, 10, 0));
        assert!(may_show(true, 10, 11));
    }
}
