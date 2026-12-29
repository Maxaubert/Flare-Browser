//! The tab switch (look pick 9.14C, "Slide by tab order"): when another tab comes to the front, the picture of the
//! new page rises from 40 % of the page area's height (from below for a tab lower in the list, from above for a
//! higher one) and fades in, while the picture of the tab left moves 25 % the other way and fades out. 220 ms
//! ([`SLIDE_MS`], its own time: the mockup the pick was made from, not `Motion.d`'s cap) on the mockup's curve.
//!
//! What is made. The engine's view is a child window that cannot be moved or faded, so three layered pop-ups owned
//! by the main window lie over the page area: an opaque ground that hides the live view, the old page's picture and
//! the new page's picture above it. Each step only moves and fades them ([`fb_win::layered::Canvas`]); a pop-up
//! never leaves the page area ([`crop`]), so nothing is painted over the bars. From [`REVEAL_AT`] of the time (the
//! curve has the new picture within a few pixels of its place by then) the ground and the old picture are gone and
//! the new picture, at rest, fades out over the live page, so a soft or slightly old picture turns into the page
//! with no jump. A page not there yet (a tab that was asleep: its view shows and its load has ended) keeps the new
//! picture up until it is, at most [`SEE_MAX_MS`]; then it fades all the same.
//!
//! A picture is a mid-size still (`thumbs.rs`, the same address and navigation, not older than
//! [`crate::thumbs::SLIDE_AGE`]). With none (a restored tab, one not seen lately, a page area of another shape)
//! it is a stand-in made here, [`sweep_pixels`]: the ground with a wash of the tab's own colour.
//!
//! [`Timeline::step`] is called each 16 ms tick with the clock, so the tests run without a window.

use fb_win::layered::{self, Canvas};
use serde_json::Value;
use windows_sys::Win32::Foundation::{HWND, POINT};
use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DestroyWindow, SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SetWindowPos, ShowWindow,
};

use crate::still_cover::StillPixels;

/// The `settings.json` key ("Tab switch effect", Settings > General). A missing or broken value is off (Max, 2026-12-29: a switch
/// is instant).
pub const SETTINGS_KEY: &str = "tab_switch_effect";

/// The slide (ms), as the picked mockup has it.
pub const SLIDE_MS: f64 = 220.0;
/// From this part of the time on only the new picture is left, fading out over the live page.
pub const REVEAL_AT: f64 = 0.7;
/// The longest wait (ms, from the first step) for the new page to show before the picture fades anyway.
pub const SEE_MAX_MS: f64 = 600.0;
/// How far the old picture goes, as a part of the page area's height (the mockup's 25 %).
pub const SHIFT: f64 = 0.25;
/// Where the new picture comes from, as a part of the page area's height (the mockup's 40 %).
pub const RISE: f64 = 0.40;
/// How much the shape (width over height) of the picture may differ from the page area's.
pub const ASPECT_TOL: f64 = 0.03;
/// The rows of the stand-in's pixels (one column, stretched over the page area).
pub const SWEEP_ROWS: u32 = 256;

/// The saved choice: off unless the file says true.
pub fn enabled_from(v: &Value) -> bool {
    v.as_bool().unwrap_or(false)
}

/// Which way the pictures go: 1 (up) when the new tab is lower in the list, -1 (down) when higher. None when
/// the tabs are not both in the list or are the same.
pub fn direction(from: Option<usize>, to: Option<usize>) -> Option<i32> {
    match (from, to) {
        (Some(f), Some(t)) if t > f => Some(1),
        (Some(f), Some(t)) if t < f => Some(-1),
        _ => None,
    }
}

/// Is the picture's shape the page area's (a picture of a window of another size would be stretched)?
pub fn shape_fits(pic: (u32, u32), area: (i32, i32)) -> bool {
    if pic.0 == 0 || pic.1 == 0 || area.0 <= 0 || area.1 <= 0 {
        return false;
    }
    let p = f64::from(pic.0) / f64::from(pic.1);
    let a = f64::from(area.0) / f64::from(area.1);
    (p - a).abs() / a <= ASPECT_TOL
}

/// What the window knows when a switch could be a slide.
#[derive(Clone, Copy, Debug, Default)]
pub struct Guards {
    /// "Tab switch effect" is on in Settings.
    pub enabled: bool,
    /// The e2e runs (it never moves).
    pub e2e: bool,
    /// Windows' animation effects are off.
    pub reduced: bool,
    /// Both tabs are in the list and differ ([`direction`] gave one).
    pub placed: bool,
    /// Another cover, the sidebar's slide or a Ctrl walk is under way, or the page area is gone.
    pub busy: bool,
}

/// Why the switch is instant, or None when it may slide.
pub fn skip(g: &Guards) -> Option<&'static str> {
    if !g.enabled {
        Some("off")
    } else if g.e2e {
        Some("e2e")
    } else if g.reduced {
        Some("reduced")
    } else if g.busy {
        Some("busy")
    } else if !g.placed {
        Some("no-place")
    } else {
        None
    }
}

/// What a picture that moves is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CoverKind {
    /// A still of the page.
    Picture,
    /// The stand-in: ground and the tab's own colour ([`sweep_pixels`]).
    Sweep,
}

impl CoverKind {
    pub fn word(self) -> &'static str {
        match self {
            CoverKind::Picture => "picture",
            CoverKind::Sweep => "stand-in",
        }
    }
}

/// The real picture when there is one (its size) of the page area's shape, else the stand-in.
pub fn cover_kind(pic: Option<(u32, u32)>, area: (i32, i32)) -> CoverKind {
    if pic.is_some_and(|p| shape_fits(p, area)) {
        CoverKind::Picture
    } else {
        CoverKind::Sweep
    }
}

/// The word the colours are keyed by: the page's host, else its title (as the site's letter mark does).
pub fn colour_key(url: &str, title: &str) -> String {
    let host = crate::page_look::host_of(url);
    if host.is_empty() {
        title.to_string()
    } else {
        host
    }
}

/// The wash colour of a page's stand-in: the page's own colour, but for the blank page (the new tab page, whose
/// real look is its wallpaper) it is the ground itself, so no random accent tints it.
pub fn stand_in_accent(url: &str, title: &str, ground: [u8; 3]) -> (u8, u8, u8) {
    if url.is_empty() || url.eq_ignore_ascii_case(crate::shell::START_PAGE) {
        return (ground[0], ground[1], ground[2]);
    }
    crate::page_look::accent_colour(&colour_key(url, title))
}

/// The stand-in cover: one column of [`SWEEP_ROWS`] opaque pixels (BGRA), stretched over the page area. The ground
/// is washed with `accent`, faint at one side and strongest in a band at the other (the bottom when `dir` is 1, the
/// top when it is -1).
pub fn sweep_pixels(
    accent: (u8, u8, u8),
    ground: [u8; 3],
    dir: i32,
) -> crate::still_cover::StillPixels {
    let n = SWEEP_ROWS as usize;
    let mut bgra = Vec::with_capacity(n * 4);
    for y in 0..n {
        let t = y as f64 / (n - 1) as f64;
        let e = if dir >= 0 { t } else { 1.0 - t };
        let band = ((e - 0.93) / 0.07).clamp(0.0, 1.0);
        let a = 0.04 + 0.30 * e * e + 0.30 * band;
        let mix = |g: u8, c: u8| {
            (f64::from(g) * (1.0 - a) + f64::from(c) * a)
                .round()
                .clamp(0.0, 255.0) as u8
        };
        bgra.extend_from_slice(&[
            mix(ground[2], accent.2),
            mix(ground[1], accent.1),
            mix(ground[0], accent.0),
            255,
        ]);
    }
    crate::still_cover::StillPixels {
        w: 1,
        h: i32::try_from(SWEEP_ROWS).unwrap_or(256),
        bgra,
    }
}

/// The mockup's curve (`cubic-bezier(.16, 1, .3, 1)`, the sidebar slide's too).
pub fn ease_out(k: f64) -> f64 {
    crate::side_slide::ease(k)
}

/// What one tick shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Step {
    /// Both pictures on their way, the curve at `e` (0 to 1), over the opaque ground.
    Move { e: f64 },
    /// Only the new picture, at rest, `alpha` strong over the live page.
    Reveal { alpha: f64 },
    /// It is over: why.
    Done(&'static str),
}

/// Where one picture is: `dy` of the page area's height from its place (up is negative), `alpha` strong.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layer {
    pub dy: f64,
    pub alpha: f64,
}

/// What a step shows of each pop-up.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    /// The opaque ground that hides the live view.
    pub ground: bool,
    pub old: Option<Layer>,
    pub new: Option<Layer>,
}

/// The pop-ups at `step`, for a move in the direction `dir` ([`direction`]'s).
pub fn frame(step: Step, dir: i32) -> Frame {
    let d = f64::from(dir.signum());
    match step {
        Step::Move { e } => Frame {
            ground: true,
            old: Some(Layer {
                dy: -d * SHIFT * e,
                alpha: 1.0 - e,
            }),
            new: Some(Layer {
                dy: d * RISE * (1.0 - e),
                alpha: e,
            }),
        },
        Step::Reveal { alpha } => Frame {
            ground: false,
            old: None,
            new: Some(Layer { dy: 0.0, alpha }),
        },
        Step::Done(_) => Frame {
            ground: false,
            old: None,
            new: None,
        },
    }
}

/// The clock of one slide, started by its first step (making the pictures ready does not eat the move).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Timeline {
    start: Option<f64>,
    reveal_from: Option<f64>,
}

impl Timeline {
    /// One tick at `now_ms`. `view_seen`: the new page is up (its view shows; a woken one has loaded too).
    pub fn step(&mut self, now_ms: f64, view_seen: bool) -> Step {
        let t = now_ms - *self.start.get_or_insert(now_ms);
        if let Some(from) = self.reveal_from {
            let f = (now_ms - from) / (SLIDE_MS * (1.0 - REVEAL_AT));
            return if f >= 1.0 {
                Step::Done("done")
            } else {
                Step::Reveal { alpha: 1.0 - f }
            };
        }
        if t >= SLIDE_MS * REVEAL_AT && (view_seen || t >= SEE_MAX_MS) {
            self.reveal_from = Some(now_ms);
            return Step::Reveal { alpha: 1.0 };
        }
        Step::Move {
            e: ease_out(t / SLIDE_MS),
        }
    }
}

/// The rows of a picture `h` rows high that are inside the page area when it is `dy` (of `h`) from its place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Crop {
    /// Where the first shown row goes, from the area's top.
    pub top: i32,
    /// The first row of the picture shown.
    pub src_y: i32,
    pub rows: i32,
}

/// The part of the picture that stays in the area (None when none does).
pub fn crop(h: i32, dy: f64) -> Option<Crop> {
    let shift = (dy * f64::from(h)).round() as i32;
    let rows = h - shift.abs();
    if h <= 0 || rows <= 0 {
        return None;
    }
    Some(if shift < 0 {
        Crop {
            top: 0,
            src_y: -shift,
            rows,
        }
    } else {
        Crop {
            top: shift,
            src_y: 0,
            rows,
        }
    })
}

/// The constant alpha of a fade, 0 to 255.
pub fn alpha8(alpha: f64) -> u8 {
    (alpha.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// The most threads one picture is stretched by.
const BANDS_MAX: usize = 6;
/// A smaller part of a picture than this many pixels is not worth a thread.
const BAND_MIN_PX: usize = 200_000;

/// Runs `draw` on `out` cut in bands of whole rows (`row` bytes each), each on a thread of its own but the last; it
/// gets the band's first row and its bytes. False when a thread could not start (the picture is then not whole).
fn in_bands(out: &mut [u8], row: usize, draw: impl Fn(usize, &mut [u8]) + Sync) -> bool {
    if row == 0 || out.is_empty() {
        return false;
    }
    let rows = out.len() / row;
    let threads = std::thread::available_parallelism().map_or(1, usize::from);
    let bands = (out.len() / 4 / BAND_MIN_PX).clamp(1, threads.min(BANDS_MAX));
    let each = rows.div_ceil(bands).max(1);
    let draw = &draw;
    std::thread::scope(|s| {
        let mut ok = true;
        let mut parts = out.chunks_mut(each * row).enumerate().peekable();
        while let Some((i, part)) = parts.next() {
            if parts.peek().is_none() {
                draw(i * each, part);
            } else {
                ok &= std::thread::Builder::new()
                    .name("fb-stretch".into())
                    .spawn_scoped(s, move || draw(i * each, part))
                    .is_ok();
            }
        }
        ok
    })
}

/// [`smooth_into`] a buffer of its own.
#[cfg(test)]
pub fn smooth(p: &StillPixels, w: i32, h: i32) -> Option<Vec<u8>> {
    let n = usize::try_from(w).ok()? * usize::try_from(h).ok()? * 4;
    let mut out = vec![0u8; n];
    smooth_into(p, w, h, &mut out).then_some(out)
}

/// The picture stretched to `w` by `h` with a bilinear filter (a mid-size picture is smaller than a large page
/// area: stretched by nearest pixel it moves and comes to rest in blocks), into `out` (`w * h * 4` bytes). The same
/// bytes when the size is the same. False when a size or the bytes are wrong, or no thread could start.
pub fn smooth_into(p: &StillPixels, w: i32, h: i32, out: &mut [u8]) -> bool {
    let size = |v: i32| usize::try_from(v).unwrap_or(0);
    let (sw, sh, dw, dh) = (size(p.w), size(p.h), size(w), size(h));
    if sw * sh * dw * dh == 0 || p.bgra.len() != sw * sh * 4 || out.len() != dw * dh * 4 {
        return false;
    }
    if (dw, dh) == (sw, sh) {
        out.copy_from_slice(&p.bgra);
        return true;
    }
    // For each destination place: the two source places and the weight of the second (of 256).
    let places = |d: usize, s: usize| -> Vec<(usize, usize, u32)> {
        (0..d)
            .map(|i| {
                let at = ((i as f64 + 0.5) * s as f64 / d as f64 - 0.5).clamp(0.0, (s - 1) as f64);
                let a = at as usize;
                (a, (a + 1).min(s - 1), ((at - a as f64) * 256.0) as u32)
            })
            .collect()
    };
    let (xs, ys) = (places(dw, sw), places(dh, sh));
    // A source row stretched sideways, kept while the rows below still need it: a stretched picture uses each one
    // for several of its rows, and this runs on the UI thread at every switch.
    let stretch = |y: usize, into: &mut [u32]| {
        let src = &p.bgra[y * sw * 4..(y + 1) * sw * 4];
        for (px, &(x0, x1, fx)) in into.as_chunks_mut::<4>().0.iter_mut().zip(&xs) {
            for (c, v) in px.iter_mut().enumerate() {
                *v = u32::from(src[x0 * 4 + c]) * (256 - fx) + u32::from(src[x1 * 4 + c]) * fx;
            }
        }
    };
    in_bands(out, dw * 4, |first, band| {
        let (mut top, mut bottom) = (vec![0u32; dw * 4], vec![0u32; dw * 4]);
        let (mut top_of, mut bottom_of) = (usize::MAX, usize::MAX);
        for (row, &(y0, y1, fy)) in band.chunks_exact_mut(dw * 4).zip(&ys[first..]) {
            if top_of != y0 && bottom_of == y0 {
                std::mem::swap(&mut top, &mut bottom);
                std::mem::swap(&mut top_of, &mut bottom_of);
            }
            if top_of != y0 {
                stretch(y0, &mut top);
                top_of = y0;
            }
            if bottom_of != y1 {
                stretch(y1, &mut bottom);
                bottom_of = y1;
            }
            for ((v, &t), &b) in row.iter_mut().zip(&top).zip(&bottom) {
                *v = ((t * (256 - fy) + b * fy + 0x8000) >> 16) as u8;
            }
        }
    })
}

/// `out` filled with one opaque colour (r, g, b).
fn flat_into(ground: [u8; 3], out: &mut [u8]) {
    let px = [ground[2], ground[1], ground[0], 255];
    for p in out.as_chunks_mut::<4>().0 {
        *p = px;
    }
}

const GROUND_CLASS: &[u16] = &[
    b'F' as u16,
    b'b' as u16,
    b'T' as u16,
    b'a' as u16,
    b'b' as u16,
    b'G' as u16,
    b'r' as u16,
    b'o' as u16,
    b'u' as u16,
    b'n' as u16,
    b'd' as u16,
    0,
];
const OLD_CLASS: &[u16] = &[
    b'F' as u16,
    b'b' as u16,
    b'T' as u16,
    b'a' as u16,
    b'b' as u16,
    b'S' as u16,
    b'l' as u16,
    b'i' as u16,
    b'd' as u16,
    b'e' as u16,
    0,
];
const NEW_CLASS: &[u16] = &[
    b'F' as u16,
    b'b' as u16,
    b'T' as u16,
    b'a' as u16,
    b'b' as u16,
    b'R' as u16,
    b'i' as u16,
    b's' as u16,
    b'e' as u16,
    0,
];

/// One pop-up and its picture.
struct Pane {
    hwnd: HWND,
    canvas: Canvas,
    /// What it shows now: the rows and how strong. None: it is hidden.
    shown: Option<(Crop, u8)>,
}

impl Pane {
    /// A hidden pop-up over the page area, holding `canvas`.
    fn new(
        class: &[u16],
        owner: isize,
        at: POINT,
        (w, h): (i32, i32),
        canvas: Canvas,
    ) -> Result<Pane, &'static str> {
        let hwnd = layered::create_overlay(class, owner, (at.x, at.y, w, h)).ok_or("no-window")?;
        Ok(Pane {
            hwnd,
            canvas,
            shown: None,
        })
    }

    /// Shows the rows of the picture that `layer` leaves inside the area, or hides the pop-up. Nothing
    /// when it is shown so already: each show of a picture copies all of it.
    fn put(&mut self, at: POINT, layer: Option<Layer>) -> Result<(), &'static str> {
        let c = layer.and_then(|l| Some((crop(self.canvas.h, l.dy)?, alpha8(l.alpha))));
        match c {
            Some(now) if self.shown == Some(now) => {}
            // The same rows at another strength: only that is told.
            Some((c, alpha)) if alpha > 0 && self.shown.is_some_and(|(was, _)| was == c) => {
                Canvas::fade(self.hwnd as isize, alpha)?;
                self.shown = Some((c, alpha));
            }
            Some((c, alpha)) if alpha > 0 => {
                let at = POINT {
                    x: at.x,
                    y: at.y + c.top,
                };
                self.canvas
                    .show(self.hwnd as isize, at, c.src_y, c.rows, alpha)?;
                if self.shown.is_none() {
                    // SAFETY: our own window, shown without activation.
                    unsafe { ShowWindow(self.hwnd, SW_SHOWNOACTIVATE) };
                }
                self.shown = Some((c, alpha));
            }
            _ => {
                if self.shown.take().is_some() {
                    // SAFETY: our own window, hidden.
                    unsafe { ShowWindow(self.hwnd, SW_HIDE) };
                }
            }
        }
        Ok(())
    }
}

impl Drop for Pane {
    fn drop(&mut self) {
        // SAFETY: our own window, made in `new`, destroyed once.
        unsafe { DestroyWindow(self.hwnd) };
    }
}

/// Puts the pop-up `lower` just under `upper`.
fn under(lower: &Pane, upper: &Pane) {
    // SAFETY: our own two windows.
    unsafe {
        SetWindowPos(
            lower.hwnd,
            upper.hwnd,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}

/// A slide on the screen.
pub struct Running {
    ground: Pane,
    old: Pane,
    new: Pane,
    at: POINT,
    /// The page area (client px of the owner) it covers.
    pub area: (i32, i32, i32, i32),
    /// The tab now in front: another one ends the slide.
    pub to: String,
    /// Its view had to be made (a sleeping tab): the reveal waits for its load too.
    pub woke: bool,
    dir: i32,
    timeline: Timeline,
}

impl Running {
    /// Lays the old picture over the page area `(x, y, w, h)` (client px of `owner`), whole, now, with the ground
    /// under it; the new one waits unseen. Err with why not (the tab then switches at once).
    pub fn start(
        owner: isize,
        area: (i32, i32, i32, i32),
        to: &str,
        dir: i32,
        (old, new): (&StillPixels, &StillPixels),
        ground: [u8; 3],
    ) -> Result<Running, &'static str> {
        let (x, y, w, h) = area;
        let mut at = POINT { x, y };
        // SAFETY: a plain query on our own window; `at` is a valid in-out value.
        if unsafe { ClientToScreen(owner as HWND, &raw mut at) } == 0 {
            return Err("no-place");
        }
        let full = Layer {
            dy: 0.0,
            alpha: 1.0,
        };
        // The three pictures are as large as the page area: they are drawn at the same time, straight into their
        // bitmaps, since the window waits for them.
        let blank = || Canvas::blank(w, h).ok_or("no-picture");
        let (mut old_px, mut new_px, mut flat) = (blank()?, blank()?, blank()?);
        let drawn = {
            let (o, n, g) = (old_px.pixels(), new_px.pixels(), flat.pixels());
            std::thread::scope(|s| {
                let spawn = |name: &str| std::thread::Builder::new().name(name.into());
                let g = spawn("fb-ground").spawn_scoped(s, move || flat_into(ground, g));
                let n = spawn("fb-new").spawn_scoped(s, move || smooth_into(new, w, h, n));
                let o = smooth_into(old, w, h, o);
                let g = g.is_ok_and(|t| t.join().is_ok()); // sync-ok: a few ms of drawing, shared by threads
                let n = n.is_ok_and(|t| t.join().unwrap_or(false)); // sync-ok: as above
                o && n && g
            })
        };
        if !drawn {
            return Err("no-area");
        }
        let mut old = Pane::new(OLD_CLASS, owner, at, (w, h), old_px)?;
        old.put(at, Some(full))?;
        let mut back = Pane::new(GROUND_CLASS, owner, at, (w, h), flat)?;
        back.put(at, Some(full))?;
        under(&back, &old);
        let new = Pane::new(NEW_CLASS, owner, at, (w, h), new_px)?;
        under(&old, &new);
        Ok(Running {
            ground: back,
            old,
            new,
            at,
            area,
            to: to.to_string(),
            woke: false,
            dir,
            timeline: Timeline::default(),
        })
    }

    /// One tick: the pictures take their places. Some(why) when it is over (the caller drops it).
    pub fn step(&mut self, now_ms: f64, view_seen: bool) -> Option<&'static str> {
        let step = self.timeline.step(now_ms, view_seen);
        if let Step::Done(why) = step {
            return Some(why);
        }
        let f = frame(step, self.dir);
        let full = Layer {
            dy: 0.0,
            alpha: 1.0,
        };
        let put = self
            .new
            .put(self.at, f.new)
            .and_then(|()| self.old.put(self.at, f.old))
            .and_then(|()| self.ground.put(self.at, f.ground.then_some(full)));
        put.err()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn all_good() -> Guards {
        Guards {
            enabled: true,
            e2e: false,
            reduced: false,
            placed: true,
            busy: false,
        }
    }

    #[test]
    fn every_guard_makes_the_switch_instant_and_all_good_moves() {
        assert_eq!(skip(&all_good()), None);
        let cases: [(Guards, &str); 5] = [
            (
                Guards {
                    enabled: false,
                    ..all_good()
                },
                "off",
            ),
            (
                Guards {
                    e2e: true,
                    ..all_good()
                },
                "e2e",
            ),
            (
                Guards {
                    reduced: true,
                    ..all_good()
                },
                "reduced",
            ),
            (
                Guards {
                    busy: true,
                    ..all_good()
                },
                "busy",
            ),
            (
                Guards {
                    placed: false,
                    ..all_good()
                },
                "no-place",
            ),
        ];
        for (g, why) in cases {
            assert_eq!(skip(&g), Some(why));
        }
        // The default (nothing known) never moves.
        assert!(skip(&Guards::default()).is_some());
    }

    #[test]
    fn no_picture_or_a_wrong_shape_takes_the_stand_in() {
        assert_eq!(
            cover_kind(Some((1280, 800)), (1000, 625)),
            CoverKind::Picture
        );
        assert_eq!(cover_kind(Some((1280, 800)), (1000, 800)), CoverKind::Sweep);
        assert_eq!(cover_kind(None, (1000, 625)), CoverKind::Sweep);
    }

    #[test]
    fn the_setting_is_off_unless_it_says_true() {
        assert!(!enabled_from(&Value::Null));
        assert!(!enabled_from(&json!("no")));
        assert!(enabled_from(&json!(true)));
        assert!(!enabled_from(&json!(false)));
    }

    #[test]
    fn a_lower_tab_brings_the_new_picture_up_and_a_higher_one_down() {
        assert_eq!(direction(Some(1), Some(3)), Some(1));
        assert_eq!(direction(Some(3), Some(1)), Some(-1));
        assert_eq!(direction(Some(2), Some(2)), None);
        assert_eq!(direction(None, Some(2)), None);
        assert_eq!(direction(Some(2), None), None);
        // The mockup's keyframes: the new one from 40 % to 0 fading in, the old one to 25 % the other way, out.
        let is = |l: Option<Layer>, dy: f64, alpha: f64| {
            let l = l.expect("shown");
            assert!(
                (l.dy - dy).abs() < 1e-9 && (l.alpha - alpha).abs() < 1e-9,
                "{l:?}"
            );
        };
        for dir in [1, -1] {
            let d = f64::from(dir);
            let start = frame(Step::Move { e: 0.0 }, dir);
            assert!(start.ground);
            is(start.old, 0.0, 1.0);
            is(start.new, d * RISE, 0.0);
            let end = frame(Step::Move { e: 1.0 }, dir);
            is(end.old, -d * SHIFT, 0.0);
            is(end.new, 0.0, 1.0);
        }
        let r = frame(Step::Reveal { alpha: 0.5 }, 1);
        assert!(!r.ground && r.old.is_none());
        is(r.new, 0.0, 0.5);
    }

    #[test]
    fn the_shape_must_be_the_areas() {
        assert!(shape_fits((1280, 800), (1000, 625)));
        assert!(shape_fits((1280, 800), (1000, 630)));
        assert!(!shape_fits((1280, 800), (1000, 800)));
        assert!(!shape_fits((0, 800), (1000, 800)));
        assert!(!shape_fits((1280, 800), (0, 0)));
    }

    #[test]
    fn the_slide_takes_220_ms_on_the_mockups_curve_and_ends_with_a_reveal() {
        let mut t = Timeline::default();
        // The clock starts at the first step, whenever it comes.
        assert_eq!(t.step(1000.0, true), Step::Move { e: 0.0 });
        let mut last = 0.0;
        let mut ms = 16.0;
        while ms < SLIDE_MS * REVEAL_AT {
            let Step::Move { e } = t.step(1000.0 + ms, true) else {
                panic!("a move at {ms}");
            };
            assert!(e > last && e <= 1.0, "monotonic at {ms}");
            last = e;
            ms += 16.0;
        }
        // At the reveal the new picture is as good as in place: the last few rows are no visible jump.
        assert!(
            RISE * (1.0 - ease_out(REVEAL_AT)) < 0.006,
            "{}",
            ease_out(REVEAL_AT)
        );
        assert_eq!(t.step(1160.0, true), Step::Reveal { alpha: 1.0 });
        let Step::Reveal { alpha } = t.step(1192.0, true) else {
            panic!("fading");
        };
        assert!(alpha > 0.0 && alpha < 1.0);
        assert_eq!(t.step(1000.0 + SLIDE_MS + 8.0, true), Step::Done("done"));
        const { assert!(SLIDE_MS == 220.0) };
    }

    #[test]
    fn a_view_not_shown_yet_keeps_the_new_picture_up_for_a_while() {
        let mut t = Timeline::default();
        t.step(0.0, false);
        assert_eq!(t.step(400.0, false), Step::Move { e: 1.0 });
        assert_eq!(t.step(416.0, true), Step::Reveal { alpha: 1.0 });
        let mut t = Timeline::default();
        t.step(0.0, false);
        // Never seen: it fades at the cap, it does not cut.
        assert_eq!(t.step(SEE_MAX_MS, false), Step::Reveal { alpha: 1.0 });
        assert_eq!(t.step(SEE_MAX_MS + SLIDE_MS, false), Step::Done("done"));
    }

    #[test]
    fn the_crop_keeps_the_rows_inside_the_area() {
        assert_eq!(
            crop(800, 0.0),
            Some(Crop {
                top: 0,
                src_y: 0,
                rows: 800
            })
        );
        // Up by a quarter: the top quarter of the picture is gone, the rest sits at the top.
        assert_eq!(
            crop(800, -0.25),
            Some(Crop {
                top: 0,
                src_y: 200,
                rows: 600
            })
        );
        // Down by a quarter: the bottom quarter is gone, the rest sits a quarter lower.
        assert_eq!(
            crop(800, 0.25),
            Some(Crop {
                top: 200,
                src_y: 0,
                rows: 600
            })
        );
        // Out of the area altogether, or nothing to cut.
        assert_eq!(crop(800, 1.0), None);
        assert_eq!(crop(0, 0.1), None);
        // The window never leaves the area: top + rows <= h.
        for k in -10..=10 {
            let c = crop(333, f64::from(k) * 0.025).expect("inside");
            assert!(c.top >= 0 && c.top + c.rows <= 333 && c.src_y + c.rows <= 333);
        }
    }

    #[test]
    fn the_fade_is_a_constant_alpha() {
        assert_eq!(alpha8(1.0), 255);
        assert_eq!(alpha8(0.0), 0);
        assert_eq!(alpha8(2.0), 255);
        assert_eq!(alpha8(-1.0), 0);
        assert!(ease_out(0.5) > 0.9 && ease_out(1.0) == 1.0 && ease_out(0.0) == 0.0);
    }

    #[test]
    fn a_stretched_picture_is_each_pixel_mixed_from_its_four_neighbours() {
        let (sw, sh) = (7_i32, 5_i32);
        let p = StillPixels {
            w: sw,
            h: sh,
            bgra: (0..sw * sh * 4).map(|i| (i * 89 % 251) as u8).collect(),
        };
        // Up, down, one way each, and a single row.
        for (w, h) in [(23, 17), (3, 2), (19, 3), (2, 11), (9, 1)] {
            let out = smooth(&p, w, h).expect("sized");
            let place = |i: i32, d: i32, s: i32| {
                let at = (f64::from(i) + 0.5) * f64::from(s) / f64::from(d) - 0.5;
                let at = at.clamp(0.0, f64::from(s - 1));
                let a = at as i32;
                (a, (a + 1).min(s - 1), ((at - f64::from(a)) * 256.0) as u32)
            };
            let px = |x: i32, y: i32, c: i32| u32::from(p.bgra[((y * sw + x) * 4 + c) as usize]);
            for y in 0..h {
                for x in 0..w {
                    let ((x0, x1, fx), (y0, y1, fy)) = (place(x, w, sw), place(y, h, sh));
                    for c in 0..4 {
                        let mix = |y| px(x0, y, c) * (256 - fx) + px(x1, y, c) * fx;
                        let want = (mix(y0) * (256 - fy) + mix(y1) * fy + 0x8000) >> 16;
                        let got = out[((y * w + x) * 4 + c) as usize];
                        assert_eq!(u32::from(got), want, "{w}x{h} at {x},{y},{c}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_large_picture_stretched_in_bands_is_the_same_as_in_one() {
        let (sw, sh) = (90_i32, 61_i32);
        let p = StillPixels {
            w: sw,
            h: sh,
            bgra: (0..sw * sh * 4).map(|i| (i * 89 % 251) as u8).collect(),
        };
        // Large enough for several bands, its height no multiple of them.
        let (w, h) = (1501, 1003);
        assert!((w * h) as usize / BAND_MIN_PX > 4);
        let out = smooth(&p, w, h).expect("sized");
        let row = w as usize * 4;
        let mut rows = vec![0u8; out.len()];
        assert!(in_bands(&mut rows, row, |first, band| {
            for (i, r) in band.chunks_exact_mut(row).enumerate() {
                r.copy_from_slice(&out[(first + i) * row..][..row]);
            }
        }));
        assert_eq!(rows, out, "every row once, in its place");
        // The mix of each row by hand, over the seams between bands too.
        for y in 0..h {
            let at = ((f64::from(y) + 0.5) * f64::from(sh) / f64::from(h) - 0.5)
                .clamp(0.0, f64::from(sh - 1));
            let (y0, fy) = (at as i32, ((at - f64::from(at as i32)) * 256.0) as u32);
            let px = |y: i32| u32::from(p.bgra[(y.min(sh - 1) * sw * 4) as usize]) * 256;
            let want = (px(y0) * (256 - fy) + px(y0 + 1) * fy + 0x8000) >> 16;
            assert_eq!(u32::from(out[y as usize * row]), want, "row {y}");
        }
    }

    #[test]
    fn a_stretched_picture_is_smooth_between_its_pixels() {
        let p = StillPixels {
            w: 2,
            h: 1,
            bgra: vec![0, 0, 0, 255, 200, 100, 40, 255],
        };
        let out = smooth(&p, 8, 1).expect("stretched");
        let blue: Vec<u8> = out.chunks(4).map(|c| c[0]).collect();
        assert!(blue.windows(2).all(|w| w[0] <= w[1]), "{blue:?}");
        assert!(
            blue[0] == 0 && blue[7] == 200 && blue[3] > 50 && blue[3] < 150,
            "{blue:?}"
        );
        assert!(out.chunks(4).all(|c| c[3] == 255));
        assert_eq!(smooth(&p, 2, 1).expect("same"), p.bgra);
        assert!(smooth(&p, 0, 1).is_none());
    }

    /// What a switch holds the window for before the pictures move, and one step of the move, at a 4K page area. Not
    /// asserted (the PC decides it): `cargo test --release -p fb --bin FlareBrowser slide_cost -- --nocapture`.
    #[test]
    fn slide_cost_at_4k() {
        const OWNER: &[u16] = &[b'F' as u16, b'b' as u16, b'Y' as u16, 0];
        let owner =
            layered::create_overlay(OWNER, 0, (-32000, -32000, 3840, 2160)).expect("an owner");
        let (w, h) = (3336, 2076);
        let (pw, ph) = (1280, 797);
        let pic = |k: i32| StillPixels {
            w: pw,
            h: ph,
            bgra: (0..pw * ph * 4).map(|i| (i * k % 251) as u8).collect(),
        };
        let (old, new) = (pic(89), pic(53));
        let (mut start, mut steps) = (Vec::new(), Vec::new());
        for _ in 0..if cfg!(debug_assertions) { 1 } else { 40 } {
            let t = std::time::Instant::now();
            let mut run = Running::start(
                owner as isize,
                (0, 0, w, h),
                "t2",
                1,
                (&old, &new),
                [1, 2, 3],
            )
            .expect("a slide");
            start.push(t.elapsed().as_secs_f64() * 1000.0);
            for i in 0..9 {
                let t = std::time::Instant::now();
                assert_eq!(run.step(f64::from(i) * 16.0, true), None);
                steps.push(t.elapsed().as_secs_f64() * 1000.0);
            }
        }
        for (what, ms) in [("start", &mut start), ("one step", &mut steps)] {
            ms.sort_by(f64::total_cmp);
            println!(
                "SLIDE {what}: median {:.1} ms, p95 {:.1} ms of {}",
                ms[ms.len() / 2],
                ms[ms.len() * 95 / 100],
                ms.len()
            );
        }
        // SAFETY: our own window, destroyed once.
        unsafe { DestroyWindow(owner) };
    }

    /// The real pop-ups, far off the screen (they take no focus and no pointer): their order, and which show.
    #[test]
    fn the_pop_ups_lie_ground_old_new_and_go_at_the_reveal() {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            GW_HWNDNEXT, GetWindow, IsWindowVisible,
        };
        const OWNER: &[u16] = &[b'F' as u16, b'b' as u16, b'Z' as u16, 0];
        let owner =
            layered::create_overlay(OWNER, 0, (-32000, -32000, 400, 300)).expect("an owner");
        let pic = sweep_pixels((10, 200, 30), [0, 0, 0], 1);
        let area = (0, 0, 320, 200);
        let mut run = Running::start(owner as isize, area, "t2", 1, (&pic, &pic), [1, 2, 3])
            .expect("a slide");
        // Is `b` further down the z-order than `a`?
        let below = |a: HWND, b: HWND| {
            // SAFETY: plain window queries.
            let mut h = unsafe { GetWindow(a, GW_HWNDNEXT) };
            while !h.is_null() && h != b {
                // SAFETY: as above.
                h = unsafe { GetWindow(h, GW_HWNDNEXT) };
            }
            h == b
        };
        // SAFETY: a plain query.
        let shows = |p: &Pane| unsafe { IsWindowVisible(p.hwnd) != 0 };
        assert!(shows(&run.old) && shows(&run.ground) && !shows(&run.new));
        assert_eq!(run.step(0.0, true), None);
        assert_eq!(run.step(64.0, true), None);
        assert!(shows(&run.old) && shows(&run.ground) && shows(&run.new));
        assert!(
            below(run.new.hwnd, run.old.hwnd),
            "the new one over the old"
        );
        assert!(
            below(run.old.hwnd, run.ground.hwnd),
            "the ground under both"
        );
        assert_eq!(run.step(160.0, true), None);
        assert!(!shows(&run.old) && !shows(&run.ground) && shows(&run.new));
        assert_eq!(run.step(400.0, true), Some("done"));
        drop(run);
        // SAFETY: our own window, destroyed once.
        unsafe { DestroyWindow(owner) };
    }

    // ---- the stand-in and the pictures of the frames ----

    #[test]
    fn the_sweep_is_ground_washed_most_at_the_uncovered_edge() {
        let ground = [0x17, 0x17, 0x17];
        let accent = (0x30, 0x90, 0xf0);
        let up = sweep_pixels(accent, ground, 1);
        assert_eq!((up.w, up.h), (1, SWEEP_ROWS as i32));
        assert_eq!(up.bgra.len(), SWEEP_ROWS as usize * 4);
        let px = |s: &crate::still_cover::StillPixels, y: usize| {
            let i = y * 4;
            [s.bgra[i + 2], s.bgra[i + 1], s.bgra[i], s.bgra[i + 3]]
        };
        // Going up the bottom is uncovered: it is the strongest and bluest, the top is the ground.
        let (top, bottom) = (px(&up, 0), px(&up, SWEEP_ROWS as usize - 1));
        assert_eq!(top[3], 255);
        assert!(
            top[2] < 0x30 && bottom[2] > top[2] + 60,
            "{top:?} {bottom:?}"
        );
        // Going down it is the other way round.
        let down = sweep_pixels(accent, ground, -1);
        assert_eq!(px(&down, 0), bottom);
        assert_eq!(px(&down, SWEEP_ROWS as usize - 1), top);
        // On a light ground the wash darkens towards the colour, never leaves the byte range.
        let light = sweep_pixels(accent, [0xf5, 0xf2, 0xeb], 1);
        assert!(px(&light, 255)[0] < 0xf5);
        assert!(light.sized(900, 600).is_some());
    }

    #[test]
    fn the_blank_pages_stand_in_is_the_plain_ground_with_no_accent() {
        let ground = [0x1a, 0x1c, 0x22];
        assert_eq!(
            stand_in_accent("about:blank", "New tab", ground),
            (0x1a, 0x1c, 0x22)
        );
        let sw = sweep_pixels(stand_in_accent("about:blank", "New tab", ground), ground, 1);
        for row in 0..SWEEP_ROWS as usize {
            assert_eq!(&sw.bgra[row * 4..row * 4 + 3], &[0x22, 0x1c, 0x1a]);
        }
        // A site keeps its own colour.
        assert_eq!(
            stand_in_accent("https://www.example.com/a", "Example", ground),
            crate::page_look::accent_colour("example.com")
        );
    }

    #[test]
    fn a_pages_accent_is_its_own_bright_colour() {
        let key = colour_key("https://www.example.com/a", "Example");
        assert_eq!(key, "example.com");
        assert_eq!(colour_key("about:blank", "Blank"), "Blank");
        let (m, a) = (
            crate::page_look::mark_colour(&key),
            crate::page_look::accent_colour(&key),
        );
        assert_ne!(m, a);
        assert!(
            u32::from(a.0) + u32::from(a.1) + u32::from(a.2) > 300,
            "bright: {a:?}"
        );
    }

    /// A page made of blocks, as a test picture: `look` 0 is a pale article, 1 a dark dashboard.
    fn fake_page(w: i32, h: i32, look: u8) -> Vec<u8> {
        let (bg, bar, ink, hero) = if look == 0 {
            (
                [0xf6, 0xf3, 0xec],
                [0x2a, 0x4b, 0x7c],
                [0x6b, 0x69, 0x64],
                [0xe3, 0xb5, 0x5a],
            )
        } else {
            (
                [0x12, 0x14, 0x1a],
                [0x1d, 0x23, 0x30],
                [0x58, 0x62, 0x78],
                [0x2f, 0xa8, 0x7e],
            )
        };
        let mut px = vec![0u8; (w * h * 4) as usize];
        let mut rect = |x0: i32, y0: i32, x1: i32, y1: i32, c: [u8; 3]| {
            for y in y0.max(0)..y1.min(h) {
                for x in x0.max(0)..x1.min(w) {
                    let i = ((y * w + x) * 4) as usize;
                    px[i..i + 4].copy_from_slice(&[c[2], c[1], c[0], 255]);
                }
            }
        };
        rect(0, 0, w, h, bg);
        rect(0, 0, w, h / 9, bar);
        if look == 0 {
            rect(w / 10, h / 6, w * 9 / 10, h * 2 / 5, hero);
            for n in 0..7 {
                let y = h * 9 / 20 + n * h / 14;
                rect(
                    w / 10,
                    y,
                    w / 10 + (w * 8 / 10) * (9 - n % 3) / 10,
                    y + h / 40,
                    ink,
                );
            }
        } else {
            for c in 0..3 {
                let x = w / 14 + c * w * 3 / 10;
                rect(x, h / 6, x + w / 4, h / 2, bar);
                rect(x + w / 40, h / 4, x + w / 4 - w / 40, h / 4 + h / 14, hero);
                rect(x + w / 40, h * 2 / 5, x + w / 6, h * 2 / 5 + h / 40, ink);
            }
            for n in 0..4 {
                let y = h * 11 / 20 + n * h / 11;
                rect(w / 14, y, w * 13 / 14, y + h / 16, bar);
                rect(w / 12, y + h / 40, w / 3, y + h / 40 + h / 70, ink);
            }
        }
        px
    }

    /// What the three pop-ups put on the screen at one step over the live page, composed with their own maths.
    fn compose(
        live: &[u8],
        (old, new): (&[u8], &[u8]),
        (w, h): (i32, i32),
        ground: [u8; 3],
        step: Step,
        dir: i32,
    ) -> Vec<u8> {
        let f = frame(step, dir);
        let mut out = live.to_vec();
        if f.ground {
            for p in out.as_chunks_mut::<4>().0 {
                *p = [ground[2], ground[1], ground[0], 255];
            }
        }
        for (pic, layer) in [(old, f.old), (new, f.new)] {
            let Some(l) = layer else { continue };
            let Some(c) = crop(h, l.dy) else { continue };
            let a = f64::from(alpha8(l.alpha)) / 255.0;
            for r in 0..c.rows {
                for x in 0..w {
                    for ch in 0..3 {
                        let s = f64::from(pic[(((c.src_y + r) * w + x) * 4 + ch) as usize]);
                        let i = (((c.top + r) * w + x) * 4 + ch) as usize;
                        out[i] = (s * a + f64::from(out[i]) * (1.0 - a)).round() as u8;
                    }
                }
            }
        }
        out
    }

    /// The old page, then the frames of one switch on the 16 ms clock, the last being the live page alone.
    fn run_frames(
        live: &[u8],
        pics: (&[u8], &[u8]),
        size: (i32, i32),
        ground: [u8; 3],
        dir: i32,
    ) -> Vec<Vec<u8>> {
        let mut t = Timeline::default();
        let mut shots = vec![pics.0.to_vec()];
        for tick in 0..=30 {
            let step = t.step(f64::from(tick) * 16.0, true);
            shots.push(compose(live, pics, size, ground, step, dir));
            if matches!(step, Step::Done(_)) {
                break;
            }
        }
        shots
    }

    /// Frames side by side, 4 to a row, with a gap.
    fn sheet(frames: &[Vec<u8>], (w, h): (i32, i32)) -> (u32, u32, Vec<u8>) {
        let (cols, gap) = (4, 8);
        let rows = (frames.len() as i32 + cols - 1) / cols;
        let (sw, sh) = (cols * w + (cols + 1) * gap, rows * h + (rows + 1) * gap);
        let mut out = vec![0u8; (sw * sh * 4) as usize];
        for p in out.as_chunks_mut::<4>().0.iter_mut() {
            p.copy_from_slice(&[0x50, 0x50, 0x50, 255]);
        }
        for (n, f) in frames.iter().enumerate() {
            let (cx, cy) = (n as i32 % cols, n as i32 / cols);
            for y in 0..h {
                for x in 0..w {
                    let s = ((y * w + x) * 4) as usize;
                    let d =
                        (((cy * (h + gap) + gap + y) * sw + cx * (w + gap) + gap + x) * 4) as usize;
                    // BGRA to RGBA for the PNG.
                    out[d] = f[s + 2];
                    out[d + 1] = f[s + 1];
                    out[d + 2] = f[s];
                    out[d + 3] = 255;
                }
            }
        }
        (sw as u32, sh as u32, out)
    }

    fn save_sheet(name: &str, frames: &[Vec<u8>], size: (i32, i32)) {
        let (w, h, px) = sheet(frames, size);
        assert!(px.chunks(4).any(|p| p[0] != 0x50));
        if let Ok(dir) = std::env::var("FB_LOOK_SHOT_DIR") {
            let path = std::path::Path::new(&dir).join(format!("{name}.png"));
            let file = std::fs::File::create(path).expect("png file");
            let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w, h);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            enc.write_header()
                .expect("png header")
                .write_image_data(&px)
                .expect("png data");
        }
    }

    /// A mid-size picture of a page: smaller, then stretched back as the pop-up gets it.
    fn mid_of(page: &[u8], (w, h): (i32, i32)) -> Vec<u8> {
        let img = crate::png_image::shrink(
            crate::png_image::Rgba {
                width: w as u32,
                height: h as u32,
                pixels: page.to_vec(),
            },
            w as u32 * 2 / 3,
        );
        // (The bytes stay in the test page's own order: they were never swapped.)
        let p = StillPixels {
            w: img.width as i32,
            h: img.height as i32,
            bgra: img.pixels,
        };
        smooth(&p, w, h).expect("sized")
    }

    /// Picture sheets of a switch between two different test pages (set `FB_LOOK_SHOT_DIR` to keep them).
    #[test]
    fn the_frames_of_a_switch_between_two_pages_are_a_rise_and_a_fade() {
        let size = (360, 225);
        let page_a = fake_page(size.0, size.1, 0);
        let page_b = fake_page(size.0, size.1, 1);
        let ground = [0x17, 0x17, 0x17];
        // Both pictures real, the tab moved to is lower: up.
        let (old, new) = (mid_of(&page_a, size), mid_of(&page_b, size));
        let shots = run_frames(&page_b, (&old, &new), size, ground, 1);
        assert!(shots.len() >= 14, "{} frames", shots.len());
        assert_eq!(shots.last(), Some(&page_b), "the end: the live page alone");
        let diff = |a: &[u8], b: &[u8]| a.iter().zip(b).filter(|(x, y)| x != y).count();
        assert!(
            diff(&shots[1], &old) < 100,
            "the first step is the old page still"
        );
        let mid = &shots[3];
        assert!(
            diff(mid, &page_a) > 5_000 && diff(mid, &page_b) > 5_000,
            "a blend"
        );
        save_sheet("914c-picture-up", &shots, size);

        // No picture of the new page: its stand-in comes, going down, on light pages.
        let ground = [0xf6, 0xf3, 0xec];
        let sw = sweep_pixels(crate::page_look::accent_colour("a.example"), ground, -1);
        let cover = smooth(&sw, size.0, size.1).expect("sized");
        let shots = run_frames(&page_a, (&page_b, &cover), size, ground, -1);
        assert_eq!(shots.last(), Some(&page_a));
        save_sheet("914c-stand-in-down", &shots, size);
    }
}
