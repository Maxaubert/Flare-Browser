//! The link popup's ways in and out (issue 131), moved by Windows and not by the window's own drawing: a half
//! see-through card over a 4K page takes the software renderer 20 to 26 ms a frame, and a layered window none.
//!
//! In: a plain card grows and fades in ([`Fade::grow`]); then the popup's view shows on the card the window has drawn
//! under it. Out: a picture of the card with its page fades ([`Fade::start`]), so the page does not blink away from an
//! empty card first.
//!
//! The popup's page is a window of its own, which cannot fade. So at the close the window is asked for its pixels once
//! ([`shot`]), and they go into a layered pop-up at the card's place: Windows fades that by itself, with nothing drawn
//! again (as the tab switch's slide does, `tab_slide.rs`). No picture: the card fades without its page.

use std::time::Instant;

use windows_sys::Win32::Foundation::{HWND, POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    ClientToScreen, CreateCompatibleDC, CreateRoundRectRgn, DeleteDC, DeleteObject, HGDIOBJ,
    SelectObject, SetWindowRgn,
};
use windows_sys::Win32::Storage::Xps::PrintWindow;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DestroyWindow, GetClientRect, SW_SHOWNOACTIVATE, ShowWindow,
};

use fb_win::layered::{self, Canvas};

/// How long the ways in and out take (ms); `GlanceLayer` in `glance.slint` has the same.
const IN_MS: f32 = 200.0;
const OUT_MS: f32 = 160.0;
/// The card's size at the start of its way in.
const SMALL: f32 = 0.94;
/// How long the grown card stays over the view that shows under it (ms): the view needs a frame or two.
const SETTLE_MS: f32 = 50.0;

/// `PW_CLIENTONLY | PW_RENDERFULLCONTENT`: the client area with the engine's own windows in it.
const WITH_VIEWS: u32 = 1 | 2;

const CLASS: &[u16] = &[b'F' as u16, b'b' as u16, b'G' as u16, b'o' as u16, 0];

/// The box `(x, y, w, h)` of a picture `pw` wide and `ph` high (BGRA, top down). None when it is not inside.
fn cut(px: &[u8], (pw, ph): (i32, i32), (x, y, w, h): (i32, i32, i32, i32)) -> Option<Vec<u8>> {
    if x < 0 || y < 0 || w <= 0 || h <= 0 || x + w > pw || y + h > ph {
        return None;
    }
    let u = |v: i32| usize::try_from(v).ok();
    let (row, from, len) = (u(pw)? * 4, u(x)? * 4, u(w)? * 4);
    let mut out = Vec::with_capacity(len * u(h)?);
    for line in px.chunks_exact(row).skip(u(y)?).take(u(h)?) {
        out.extend_from_slice(&line[from..from + len]);
    }
    Some(out)
}

/// What the window shows in the box `at` of its client area now, its pages included. None when Windows does not say, or
/// gives only black.
pub(crate) fn shot(hwnd: isize, at: (i32, i32, i32, i32)) -> Option<Vec<u8>> {
    let hwnd = hwnd as HWND;
    // SAFETY: a plain query; GDI objects made and let go here; the slice covers the DIB's `w * h * 4` bytes and is read
    // before the bitmap goes.
    unsafe {
        let mut r: RECT = std::mem::zeroed();
        if GetClientRect(hwnd, &raw mut r) == 0 || r.right <= 0 || r.bottom <= 0 {
            return None;
        }
        let dc = CreateCompatibleDC(std::ptr::null_mut());
        if dc.is_null() {
            return None;
        }
        let mut out = None;
        if let Some((bmp, bits)) = layered::dib32(dc, r.right, r.bottom) {
            let old = SelectObject(dc, bmp as HGDIOBJ);
            if PrintWindow(hwnd, dc, WITH_VIEWS) != 0 {
                let len = usize::try_from(r.right).unwrap_or(0)
                    * usize::try_from(r.bottom).unwrap_or(0)
                    * 4;
                out = cut(
                    std::slice::from_raw_parts(bits, len),
                    (r.right, r.bottom),
                    at,
                );
            }
            SelectObject(dc, old);
            DeleteObject(bmp as HGDIOBJ);
        }
        DeleteDC(dc);
        out.filter(|p| p.as_chunks::<4>().0.iter().any(|c| c[..3] != [0, 0, 0]))
    }
}

/// How much of the picture is left `ms` after the start (255: all). None when it is gone.
fn alpha_at(ms: f32) -> Option<u8> {
    let t = ms / OUT_MS;
    (t < 1.0).then(|| (255.0 * (1.0 - t * t)).round() as u8)
}

/// The card's size (of its own) and strength `ms` after its start on the way in.
fn grown_at(ms: f32) -> (f32, u8) {
    let t = (ms / IN_MS).clamp(0.0, 1.0);
    let e = 1.0 - (1.0 - t).powi(4);
    (SMALL + (1.0 - SMALL) * e, (255.0 * e).round() as u8)
}

/// The card on its way in, or its picture on the way out.
pub(crate) struct Fade {
    grows: bool,
    /// The corners' radius on the way in, device px.
    radius: i32,
    hwnd: HWND,
    canvas: Canvas,
    at: POINT,
    since: Instant,
}

impl Fade {
    /// Lays `px` (BGRA) over the box `(x, y, w, h)` of `owner`'s client area, whole.
    pub(crate) fn start(
        owner: isize,
        (x, y, w, h): (i32, i32, i32, i32),
        px: &[u8],
    ) -> Option<Fade> {
        Self::over(owner, (x, y, w, h), px, None)
    }

    /// The card's way in at the box of `owner`'s client area: `ground` (RGB), its corners `radius` round.
    pub(crate) fn grow(
        owner: isize,
        at: (i32, i32, i32, i32),
        ground: [u8; 3],
        radius: i32,
    ) -> Option<Fade> {
        let n = usize::try_from(at.2).ok()? * usize::try_from(at.3).ok()?;
        let px = [ground[2], ground[1], ground[0], 255].repeat(n);
        Self::over(owner, at, &px, Some(radius))
    }

    fn over(
        owner: isize,
        (x, y, w, h): (i32, i32, i32, i32),
        px: &[u8],
        grows: Option<i32>,
    ) -> Option<Fade> {
        let canvas = Canvas::new(w, h, px)?;
        let mut at = POINT { x, y };
        // SAFETY: a plain query on our own window; `at` is a valid in-out value.
        if unsafe { ClientToScreen(owner as HWND, &raw mut at) } == 0 {
            return None;
        }
        let hwnd = layered::create_overlay(CLASS, owner, (at.x, at.y, w, h))?;
        let fade = Fade {
            grows: grows.is_some(),
            radius: grows.unwrap_or(0),
            hwnd,
            canvas,
            at,
            since: Instant::now(),
        };
        if !fade.step() {
            return None;
        }
        // SAFETY: our own window, shown without activation.
        unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
        Some(fade)
    }

    /// One step. False when it is over.
    pub(crate) fn step(&self) -> bool {
        let ms = self.since.elapsed().as_secs_f32() * 1000.0;
        if self.grows {
            return ms < IN_MS + SETTLE_MS && self.step_in(ms);
        }
        alpha_at(ms).is_some_and(|a| {
            self.canvas
                .show(self.hwnd as isize, self.at, 0, self.canvas.h, a)
                .is_ok()
        })
    }

    fn step_in(&self, ms: f32) -> bool {
        let (size, alpha) = grown_at(ms);
        let part = |v: i32| ((v as f32 * size).round() as i32).clamp(1, v);
        let (w, h) = (part(self.canvas.w), part(self.canvas.h));
        let at = POINT {
            x: self.at.x + (self.canvas.w - w) / 2,
            y: self.at.y + (self.canvas.h - h) / 2,
        };
        // SAFETY: our own window; the region is the window's once it is set.
        unsafe {
            let round = CreateRoundRectRgn(0, 0, w + 1, h + 1, self.radius * 2, self.radius * 2);
            SetWindowRgn(self.hwnd, round, 0);
        }
        self.canvas
            .show_part(self.hwnd as isize, at, (w, h), alpha)
            .is_ok()
    }
}

impl Drop for Fade {
    fn drop(&mut self) {
        // SAFETY: our own window, made in `start`, destroyed once.
        unsafe { DestroyWindow(self.hwnd) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cards_box_is_cut_out_of_the_windows_picture() {
        // 3 x 2 pixels, each its own number.
        let px: Vec<u8> = (0..6u8).flat_map(|i| [i, i, i, 255]).collect();
        let c = cut(&px, (3, 2), (1, 0, 2, 2)).unwrap();
        let firsts: Vec<u8> = c.as_chunks::<4>().0.iter().map(|p| p[0]).collect();
        assert_eq!(firsts, [1, 2, 4, 5]);
        for outside in [(2, 0, 2, 1), (0, 1, 1, 2), (-1, 0, 1, 1), (0, 0, 0, 1)] {
            assert!(cut(&px, (3, 2), outside).is_none(), "{outside:?}");
        }
    }

    #[test]
    fn the_card_grows_to_its_own_size_and_stays_there() {
        assert_eq!(grown_at(0.0), (SMALL, 0));
        assert_eq!(grown_at(IN_MS), (1.0, 255));
        assert_eq!(grown_at(IN_MS + SETTLE_MS), (1.0, 255));
        let all: Vec<_> = (0..=(IN_MS as i32)).map(|ms| grown_at(ms as f32)).collect();
        assert!(all.windows(2).all(|w| w[1].0 >= w[0].0 && w[1].1 >= w[0].1));
    }

    #[test]
    fn it_only_ever_fades() {
        let all: Vec<u8> = (0..=(OUT_MS as i32))
            .map_while(|ms| alpha_at(ms as f32))
            .collect();
        assert_eq!(all[0], 255);
        assert!(all.windows(2).all(|w| w[1] <= w[0]));
        assert_eq!(alpha_at(OUT_MS), None);
    }
}
