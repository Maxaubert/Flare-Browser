//! The page's colour under the quick message bar, for its glow (`quick_glow.rs`, docs/quick-message.md 2.2). Max,
//! 2026-12-11: "can it adapt to the bg".
//!
//! How it is measured: the page's own picture of its whole viewport, through DevTools (`Page.captureScreenshot` with
//! no clip, at scale 1, from its surface, as a JPEG), which a worker thread decodes, keeping only the average colour
//! of the stretch under the bar. Why this way:
//! - It never changes what the page shows. With a clip (at any scale) the page is drawn moved and scaled on the
//!   screen for a frame or more: a flash (most likely the engine emulating another viewport for the capture; the
//!   page itself sees no event). Max, 2026-12-12: "the screen flickers in flare browser, when I create a new tab or right
//!   before a search finishes loading it flashes the screen", and "if I open the ctrl space message bar it flashes the
//!   screen repeatedly like once a second, until I close it". e2e `quick-flicker` saw it (green share 0 in 39 of 200
//!   frames over 12 clipped, scaled captures; 28 of 209 at scale 1 too) with no event in the page (no `resize`, no
//!   `visualViewport` change, no new `devicePixelRatio`). A capture of the whole viewport at scale 1, and a page
//!   script, flashed in none.
//! - It is the page's real pixels (photos, gradients, a canvas), which a script reading the computed background
//!   cannot see.
//! - It is the page alone: the bar and its glow are another window, so it never measures the glow.
//! - It is small and nothing heavy runs on the window's thread, so the open's motion does not stutter: a JPEG at
//!   quality 40 (a PNG of a whole 4K page was 157 KB flat and 31 MB for noise, whose read took 1.3 s; the JPEG is
//!   64 KB and 3.3 MB, read in about 85 to 120 and 190 to 230 ms), and the base64, the JPEG and the average are a
//!   worker's. e2e `quick-tone-cost` measures it at about a 4K page area (the open's first frame stays 5 to 15 ms,
//!   and no frame of its motion waits long). A whole page still through WebView2 (`CapturePreview`) took over
//!   250 ms on Max's 4K screen (PR 23), on the window's thread.
//! - Its cost: each read is a capture of the whole viewport (at 4K about 85 to 230 ms of the engine's and a worker's
//!   time, and a decoded picture of about 23 MB for that while). It runs every [`EVERY`] while the bar is open and,
//!   once the bar has been opened in this run, once per loaded page (after [`WARM_AFTER`]); one decode at a time. A cheaper way, if needed: one frame of
//!   `Page.startScreencast` at a small `maxWidth` (screened as flash-free, needs DevTools events in `fb-web`).
//! - It works headless (the e2e's page is parked off the screen), and reads nothing of the profile: only pixels of
//!   the page in front, kept in memory, of which only the average colour is kept.
//!
//! When: as the bar opens with no colour known for its page, in the turn after its first frame (so the bar still
//! shows at once); with one known (read ahead), once the open's 260 ms motion has ended (a read's answer over a 4K
//! page of noise held up a step of the motion by about 50 ms). Then every [`EVERY`] while it is open and the page is on the screen (a scroll, a navigation, a page that changes). Not while the page
//! is hidden behind its still (Blur, Both) or the window is minimised: the colour stays. A new colour comes in over
//! [`EASE`] instead of a jump. A read that fails, or does not come back in [`ASK_TIMEOUT`], waits [`RETRY`] before
//! the next try on the same page, doubled for each failure in a row up to [`RETRY_MAX`]. While the bar is closed a
//! page is given up after [`WARM_TRIES`] failures in a row (an internal page or a PDF viewer may never give a
//! picture): no DevTools calls go on in the background for it. A new page or a navigation starts again at once.
//!
//! Ahead of an open: once the bar has been opened in this run (never for a person who does not use it; audit
//! 2026-12-13, 8), while it is closed, the page in front is read once each time it has loaded and stayed in
//! front for [`WARM_AFTER`] (its tab, its navigation and its load count are the key), so an open usually starts from
//! its page's colour. The bar's window is
//! placed over the page area's foot even while hidden, so the same stretch is read. The first read of a page through
//! DevTools took 0.5 to 1.5 s in the e2e (later ones 40 to 140 ms), so reading only at the open was too late.
//!
//! An open with no colour read for its page yet: the glow waits unseen for the first read and then fades in over
//! [`EASE`] (the open's own motion takes 260 ms). Starting from a guess would show the wrong strength for the read's
//! 100 to 150 ms: on an HDR screen a glow solved for grey looks like the old harsh one over a dark page. With no read
//! by [`FADE_IN_BY`], it fades in for a middle grey, and a read that comes later eases to the page's colour. A read
//! ahead still under way at the open is kept, not asked again.
//!
//! Over a page that shows a video each read makes the video blink (issue 133), so the page is then read once, when the
//! bar opens with no colour known for it, and not again.
//!
//! How the screen blends (`fb_win::advanced_color`) is read on a worker thread after each open: Windows' display
//! queries ask the driver and may take some ms, and the open's motion runs on the window's thread.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use base64::Engine as _;
use slint::ComponentHandle as _;

use crate::quick_glow::{self, Blend, FALLBACK};
use crate::shell::{HELPER_IDS, TONE_IDS};
use crate::{Ctl, with_win};

/// How often the colour is read again while the bar is open, and how long a new colour takes to come in.
pub const EVERY: Duration = Duration::from_millis(400);
pub const EASE: Duration = Duration::from_millis(200);
/// How long a read may take before it is given up. The first DevTools read of a page took up to 1.5 s in the e2e,
/// so this is well over that: a slow read ahead is not dropped just before its answer comes.
pub const ASK_TIMEOUT: Duration = Duration::from_secs(4);
/// An open with no colour yet: by this time the glow fades in for a middle grey (the read may still come later).
pub const FADE_IN_BY: Duration = Duration::from_millis(1500);
/// After a failed read: the wait before the next try on the same page, doubled for each failure in a row, at most
/// `RETRY_MAX`. While the bar is closed, a page is not tried again after `WARM_TRIES` failures in a row.
pub const RETRY: Duration = Duration::from_secs(2);
pub const RETRY_MAX: Duration = Duration::from_secs(32);
pub const WARM_TRIES: u32 = 3;
/// While the bar is closed, a page is read ahead only once it has been loaded and in front this long: a page passed
/// through quickly (a redirect, a few tabs gone through with the keys) costs no capture.
pub const WARM_AFTER: Duration = Duration::from_millis(500);

/// A read under way: its call's id, its step, its tab and page, and when it was asked.
struct Ask {
    id: u64,
    step: Step,
    tab: String,
    page: PageKey,
    at: Instant,
}

/// Which page a colour was read on: its navigation's number and its count of loads.
type PageKey = (u64, u32);

enum Step {
    /// `Page.captureScreenshot` of the whole viewport; the stretch under the bar in fractions of the page area (x, y,
    /// w, h).
    Shot([f64; 4]),
    /// A worker thread is decoding the picture's stretch.
    Decode,
}

/// The bar's page colour.
pub struct Tone {
    /// The colour drawn for, easing from `from` to `to` since `since` (sRGB, 0 to 255), and the glow's strength
    /// (0: not drawn yet, no colour known; 1: drawn), easing with it.
    from: [f32; 3],
    to: [f32; 3],
    from_k: f32,
    to_k: f32,
    since: Option<Instant>,
    /// The bar has been opened in this run: only then are pages read ahead.
    used: bool,
    /// When this open began, and no read before this (after a failed read).
    opened: Option<Instant>,
    retry_at: Option<Instant>,
    /// The page of the failures in a row, and how many (none after a read that worked).
    streak: Option<(String, PageKey, u32)>,
    /// A worker thread is reading how the screen blends, and how long the last such read took (ms).
    checking: bool,
    pub(crate) check_ms: Option<f64>,
    ask: Option<Ask>,
    /// A worker thread is decoding a picture (even one whose read was given up): no new read starts meanwhile, so
    /// two decodes of a whole 4K page never overlap. Cleared by the worker, also when it panics.
    decoding: Arc<AtomicBool>,
    /// The page in front while the bar is closed, and since when (for [`WARM_AFTER`]).
    warm_since: Option<(String, PageKey, Instant)>,
    seq: u64,
    last_read: Option<Instant>,
    /// The last colour read on each tab, with the page's navigation and load count it was read on (an open on the
    /// same page starts from it).
    seen: HashMap<String, (PageKey, [f32; 3])>,
    ease_timer: slint::Timer,
    /// How the screen blends (read from Windows, or set by the e2e), and when it was read.
    blend: Blend,
    forced: Option<Blend>,
    /// Counts and the last read's time (ms), for the e2e.
    pub reads: u64,
    pub fails: u64,
    last_ms: f64,
    /// The last picture's answer, in bytes (the base64 JPEG of the whole viewport).
    last_bytes: usize,
    last_error: Option<String>,
    /// From the open to its first colour (ms), and whether the open's page colour was known at the open (read ahead),
    /// for the e2e.
    first_ms: Option<f64>,
    known_at_open: bool,
}

impl Tone {
    pub fn new() -> Self {
        let mid = FALLBACK.map(f32::from);
        Self {
            from: mid,
            to: mid,
            from_k: 1.0,
            to_k: 1.0,
            since: None,
            used: false,
            opened: None,
            retry_at: None,
            streak: None,
            checking: false,
            check_ms: None,
            ask: None,
            decoding: Arc::new(AtomicBool::new(false)),
            warm_since: None,
            seq: 0,
            last_read: None,
            seen: HashMap::new(),
            ease_timer: slint::Timer::default(),
            blend: Blend::Srgb,
            forced: None,
            reads: 0,
            fails: 0,
            last_ms: 0.0,
            last_bytes: 0,
            last_error: None,
            first_ms: None,
            known_at_open: false,
        }
    }

    /// The page's colour now (sRGB), part way through its ease.
    pub fn now(&self, at: Instant) -> [f32; 3] {
        match self.since {
            Some(s) => quick_glow::ease_between(
                self.from,
                self.to,
                at.saturating_duration_since(s).as_secs_f32() / EASE.as_secs_f32(),
            ),
            None => self.to,
        }
    }

    /// The page's colour the ease is going to (the one read last).
    pub fn target(&self) -> [f32; 3] {
        self.to
    }

    /// The glow's strength now (0 to 1), part way through its ease.
    pub fn strength(&self, at: Instant) -> f32 {
        match self.since {
            Some(s) => {
                let t = at.saturating_duration_since(s).as_secs_f32() / EASE.as_secs_f32();
                quick_glow::ease_between([self.from_k; 3], [self.to_k; 3], t)[0]
            }
            None => self.to_k,
        }
    }

    /// Sets the page's colour at once (tests).
    #[cfg(test)]
    pub fn set(&mut self, c: [f32; 3]) {
        self.from = c;
        self.to = c;
        self.from_k = 1.0;
        self.to_k = 1.0;
        self.since = None;
    }

    /// The colour is still easing.
    pub fn easing(&self, at: Instant) -> bool {
        self.since
            .is_some_and(|s| at.saturating_duration_since(s) < EASE)
    }

    pub fn blend(&self) -> Blend {
        self.forced.unwrap_or(self.blend)
    }

    /// The e2e sets how the screen blends (None: as Windows says).
    pub fn force_blend(&mut self, b: Option<Blend>) {
        self.forced = b;
    }

    /// A read on `tab`'s page `page` failed (`why`): the next try on that page waits.
    fn failed(&mut self, tab: &str, page: PageKey, why: String, now: Instant) {
        self.fails += 1;
        self.last_error = Some(why);
        let n = match &mut self.streak {
            Some((t, p, n)) if t == tab && *p == page => {
                *n += 1;
                *n
            }
            _ => {
                self.streak = Some((tab.to_string(), page, 1));
                1
            }
        };
        let wait = RETRY.saturating_mul(1 << (n - 1).min(8)).min(RETRY_MAX);
        self.retry_at = Some(now + wait);
    }

    /// No read now on `tab`'s page `page`: it failed lately and its wait is not over, or (bar closed, `open` false)
    /// it failed [`WARM_TRIES`] times in a row. Another page is read at once.
    fn holds_off(&self, tab: &str, page: PageKey, open: bool, now: Instant) -> bool {
        let Some((t, p, n)) = &self.streak else {
            return false;
        };
        if t != tab || *p != page {
            return false;
        }
        (!open && *n >= WARM_TRIES) || self.retry_at.is_some_and(|r| now < r)
    }

    fn next_id(&mut self) -> u64 {
        self.seq = (self.seq + 1) % (HELPER_IDS - TONE_IDS);
        TONE_IDS + self.seq
    }

    /// Starts the ease to `c` at full strength. With no colour known yet (strength 0) the colour is taken at once and
    /// only the strength eases in.
    fn ease_to(&mut self, c: [f32; 3], at: Instant) {
        let k = self.strength(at);
        self.from = if k <= 0.0 { c } else { self.now(at) };
        self.from_k = k;
        self.to = c;
        self.to_k = 1.0;
        self.since = Some(at);
    }

    pub fn json(&self) -> serde_json::Value {
        let r = |c: [f32; 3]| c.map(|v| (v * 10.0).round() / 10.0);
        serde_json::json!({
            "colour": r(self.now(Instant::now())),
            "target": r(self.to),
            "luminance": (quick_glow::luminance(self.to) * 1000.0).round() / 1000.0,
            "edge_alpha": (quick_glow::edge_alpha(quick_glow::luminance(self.to)) * 1000.0).round() / 1000.0,
            "easing": self.easing(Instant::now()),
            "strength": (self.strength(Instant::now()) * 1000.0).round() / 1000.0,
            "first_ms": self.first_ms,
            "known_at_open": self.known_at_open,
            "reads": self.reads,
            "fails": self.fails,
            "fails_in_a_row": self.streak.as_ref().map_or(0, |s| s.2),
            "blend_check_ms": self.check_ms.map(|v| (v * 100.0).round() / 100.0),
            "asking": self.ask.is_some(),
            "decoding": self.decoding.load(Ordering::Acquire),
            "last_ms": (self.last_ms * 10.0).round() / 10.0,
            "last_bytes": self.last_bytes,
            "last_error": self.last_error,
            "blend": match self.blend() { Blend::Srgb => "srgb", Blend::Linear => "linear" },
            "blend_forced": self.forced.is_some(),
        })
    }
}

/// `Page.captureScreenshot`'s parameters: the whole viewport as the page shows it, with no `clip` and so no scale, as
/// a JPEG (small, quick to make; its average colour is the page's). Never add a clip: the page flashes on the screen
/// (Max, 2026-12-12; e2e `quick-flicker`).
pub fn shot_params() -> String {
    serde_json::json!({
        "format": "jpeg",
        "quality": SHOT_QUALITY,
        "fromSurface": true,
        "captureBeyondViewport": false,
        "optimizeForSpeed": true,
    })
    .to_string()
}

/// The capture's JPEG quality: its average colour stays the page's (the blocks' means are kept best).
const SHOT_QUALITY: u32 = 40;

/// The average colour of the stretch `f` (fractions of the viewport: x, y, w, h) of `Page.captureScreenshot`'s answer
/// (a base64 JPEG of the whole viewport). Run on a worker thread: the picture may be a whole 4K page.
pub fn colour_in(shot: &str, f: [f64; 4]) -> Option<[f32; 3]> {
    let v: serde_json::Value = serde_json::from_str(shot).ok()?;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(v.get("data")?.as_str()?)
        .ok()?;
    let mut dec = zune_jpeg::JpegDecoder::new(std::io::Cursor::new(bytes.as_slice()));
    dec.decode_headers().ok()?;
    let (w, h) = dec.dimensions()?;
    let n = w.checked_mul(h)?;
    if n == 0 || n as u64 > crate::png_image::STILL_MAX_PIXELS {
        return None;
    }
    let px = dec.decode().ok()?;
    let per = px.len() / n;
    if per == 0 || px.len() != n * per {
        return None;
    }
    let edge = |v: f64, n: usize| (v * n as f64).clamp(0.0, n as f64);
    let (x0, x1) = (
        edge(f[0], w).floor() as usize,
        edge(f[0] + f[2], w).ceil() as usize,
    );
    let (y0, y1) = (
        edge(f[1], h).floor() as usize,
        edge(f[1] + f[3], h).ceil() as usize,
    );
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    let mut part = Vec::with_capacity((x1 - x0) * (y1 - y0) * 4);
    for y in y0..y1 {
        for p in px
            .get((y * w + x0) * per..(y * w + x1) * per)?
            .chunks_exact(per)
        {
            let rgb = if per >= 3 {
                [p[0], p[1], p[2]]
            } else {
                [p[0]; 3]
            };
            part.extend_from_slice(&[rgb[0], rgb[1], rgb[2], 255]);
        }
    }
    quick_glow::average(&part)
}

/// Clears the "a worker is decoding" flag when the worker is done, also when it panics.
struct Decoding(Arc<AtomicBool>);

impl Drop for Decoding {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

impl Ctl {
    /// The bar opens: its glow starts from the colour last read on this tab, else it waits unseen for the first
    /// read. That read is asked for in the turn after the first frame; with a colour known, the next read waits for
    /// the open's motion to end. How the screen blends is read again in the turn after the first frame.
    pub(crate) fn quick_tone_open(&mut self) {
        let win = self.win_id;
        let tab = self.shell.active().unwrap_or_default().to_string();
        let page = self.tone_page_key(&tab);
        let known = self
            .win
            .qwin
            .tone
            .seen
            .get(&tab)
            .filter(|(k, _)| Some(*k) == page)
            .map(|(_, c)| *c);
        let t = &mut self.win.qwin.tone;
        t.used = true;
        let start = known.unwrap_or(FALLBACK.map(f32::from));
        let k = if known.is_some() { 1.0 } else { 0.0 };
        (t.from, t.to, t.from_k, t.to_k) = (start, start, k, k);
        t.since = None;
        // A read ahead of this page still under way is kept: its answer is this open's first colour.
        t.ask = t
            .ask
            .take()
            .filter(|a| a.tab == tab && Some(a.page) == page);
        t.retry_at = None;
        t.opened = Some(Instant::now());
        t.first_ms = None;
        t.known_at_open = known.is_some();
        // With the colour known, the first read waits for the open's motion to end: a read's answer (a whole 4K page,
        // megabytes over DevTools) held up a step of the motion by about 50 ms over a page of noise (e2e
        // `quick-tone-cost`, 2026-12-12). With none known it is read at once: the glow waits for it.
        let first = if known.is_some() {
            crate::quick_window::OPEN_FOR
        } else {
            Duration::ZERO
        };
        t.last_read = known.map(|_| Instant::now());
        slint::Timer::single_shot(Duration::ZERO, move || {
            with_win(win, Ctl::quick_blend_check)
        });
        // Only for this open: a close and a quick reopen do not get a read in the middle of the new motion.
        let this_open = t.opened;
        slint::Timer::single_shot(first, move || {
            with_win(win, move |c| {
                if c.win.qwin.tone.opened == this_open {
                    c.quick_tone_read();
                }
            })
        });
    }

    /// Reads how the screen the bar is on blends, now, on this thread (when the bar's window is made, before its
    /// first frame).
    pub(crate) fn quick_blend_now(&mut self) {
        if let Some(h) = self.win.qwin.hwnd {
            let t0 = Instant::now();
            let on = fb_win::advanced_color::on_for_window(h);
            self.quick_blend_got(on, t0.elapsed().as_secs_f64() * 1000.0);
        }
    }

    /// Reads again how the screen the bar is on blends, on a worker thread (the display queries ask the driver and
    /// must not hold up the open's motion); an open bar is drawn again when it changed.
    pub(crate) fn quick_blend_check(&mut self) {
        let win = self.win_id;
        let Some(h) = self.win.qwin.hwnd else {
            return;
        };
        if self.win.qwin.tone.checking {
            return;
        }
        self.win.qwin.tone.checking = true;
        let spawned = std::thread::Builder::new()
            .name("quick-blend".into())
            .spawn(move || {
                let t0 = Instant::now();
                let on = fb_win::advanced_color::on_for_window(h);
                let ms = t0.elapsed().as_secs_f64() * 1000.0;
                let _ = slint::invoke_from_event_loop(move || {
                    with_win(win, move |c| {
                        c.win.qwin.tone.checking = false;
                        c.quick_blend_got(on, ms);
                    });
                });
            });
        if spawned.is_err() {
            self.win.qwin.tone.checking = false;
        }
    }

    /// How the screen blends, as read (None: Windows could not say, the blend stays), and how long it took (ms).
    fn quick_blend_got(&mut self, on: Option<bool>, ms: f64) {
        self.win.qwin.tone.check_ms = Some(ms);
        let Some(linear) = on else {
            return;
        };
        let b = if linear { Blend::Linear } else { Blend::Srgb };
        if b != self.win.qwin.tone.blend {
            self.win.qwin.tone.blend = b;
            if self.win.qwin.shown && self.win.qwin.motion == crate::quick_window::Motion::Still {
                self.present_quick();
            }
        }
    }

    /// The answers that came (as they come, from the engine's event, and on the tick).
    pub(crate) fn quick_tone_drain(&mut self) {
        let now = Instant::now();
        for (id, result) in self.shell.take_tone() {
            self.quick_tone_answer(id, result, now);
        }
    }

    /// Every 50 ms (the main tick): the answers that came, a read given up, the next read while the bar is open.
    pub(crate) fn quick_tone_tick(&mut self) {
        self.quick_tone_drain();
        let now = Instant::now();
        let t = &mut self.win.qwin.tone;
        if let Some(a) = t
            .ask
            .take_if(|a| now.saturating_duration_since(a.at) > ASK_TIMEOUT)
        {
            t.failed(&a.tab, a.page, "no answer in time".into(), now);
        }
        // No colour by now: the glow comes in for a middle grey.
        let late = t.to_k <= 0.0
            && t.opened
                .is_some_and(|o| now.saturating_duration_since(o) >= FADE_IN_BY);
        if self.win.qwin.shown && late {
            self.win.qwin.tone.ease_to(FALLBACK.map(f32::from), now);
            self.quick_tone_ease();
        }
        let t = &self.win.qwin.tone;
        if t.ask.is_none()
            && t.last_read
                .is_none_or(|r| now.saturating_duration_since(r) >= EVERY)
        {
            if self.win.qwin.shown {
                self.quick_tone_read();
            } else {
                self.quick_tone_warm();
            }
        }
    }

    /// The page in front as a key for its colour: its navigation and load count. None with no page, or one still
    /// loading.
    fn tone_page_key(&self, tab: &str) -> Option<PageKey> {
        let p = self.shell.page_of(tab)?;
        (p.ready && !p.loading && p.loaded > 0).then_some((p.nav, p.loaded))
    }

    /// The colour of the page in front is known (read ahead, e2e).
    pub(crate) fn quick_tone_ahead(&self) -> bool {
        let Some(tab) = self.shell.active() else {
            return false;
        };
        let page = self.tone_page_key(tab);
        page.is_some()
            && self
                .win
                .qwin
                .tone
                .seen
                .get(tab)
                .is_some_and(|(k, _)| Some(*k) == page)
    }

    /// While the bar is closed: the page in front, once it has loaded, is read if its colour is not known yet.
    /// Nothing before the bar's first open of the run.
    fn quick_tone_warm(&mut self) {
        if !self.win.qwin.tone.used {
            return;
        }
        let Some(tab) = self.shell.active().map(str::to_string) else {
            return;
        };
        let Some(page) = self.tone_page_key(&tab) else {
            return;
        };
        if self
            .win
            .qwin
            .tone
            .seen
            .get(&tab)
            .is_some_and(|(k, _)| *k == page)
        {
            return;
        }
        let now = Instant::now();
        let t = &mut self.win.qwin.tone;
        match &t.warm_since {
            Some((wt, wp, since)) if *wt == tab && *wp == page => {
                if now.saturating_duration_since(*since) < WARM_AFTER {
                    return;
                }
            }
            _ => {
                t.warm_since = Some((tab, page, now));
                return;
            }
        }
        self.quick_tone_ask(false);
    }

    /// Asks for the page's colour under the open bar.
    pub(crate) fn quick_tone_read(&mut self) {
        self.quick_tone_ask(true);
    }

    /// Asks for the page's colour under the bar, open (`open`) or not.
    fn quick_tone_ask(&mut self, open: bool) {
        // Only while the bar and the live page are on the screen: not behind the still (Blur, Both: a hidden view
        // draws no new frames), not while minimised.
        let live = matches!(
            self.shell.phase(),
            fb_web::url::Phase::Live
                | fb_web::url::Phase::Capturing(_)
                | fb_web::url::Phase::Covering(_)
        );
        if self.win.qwin.shown != open
            || self.win.qwin.tucked
            || !live
            || self.win.qwin.hwnd.is_none()
            || self.win.qwin.tone.ask.is_some()
            || self.win.qwin.tone.decoding.load(Ordering::Acquire)
        {
            return;
        }
        let Some(tab) = self.shell.active().map(str::to_string) else {
            return;
        };
        let page = self.tone_page_key(&tab).unwrap_or_default();
        let now = Instant::now();
        if self.win.qwin.tone.holds_off(&tab, page, open, now) {
            return;
        }
        // Each read makes a video on show blink (issue 133): over one, only the first read of an open with no colour.
        if self.shell.video_on_show(&tab)
            && (!open
                || self
                    .win
                    .qwin
                    .tone
                    .seen
                    .get(&tab)
                    .is_some_and(|(k, _)| *k == page))
        {
            return;
        }
        let Some(f) = self.quick_tone_area() else {
            return;
        };
        let id = self.win.qwin.tone.next_id();
        self.win.qwin.tone.last_read = Some(now);
        if let Some(tab) = self
            .shell
            .tone_cdp(id, "Page.captureScreenshot", &shot_params())
        {
            self.win.qwin.tone.ask = Some(Ask {
                id,
                step: Step::Shot(f),
                tab,
                page,
                at: now,
            });
        }
    }

    /// The stretch of the page area under the bar and its glow, in fractions of the page area (x, y, w, h).
    fn quick_tone_area(&self) -> Option<[f64; 4]> {
        let app = self.win.app.upgrade()?;
        let w = self.win.qwin.window.as_ref()?;
        let page = self.page_on_screen(&app);
        if page.2 <= 0 || page.3 <= 0 {
            return None;
        }
        let s = f64::from(w.window().scale_factor());
        // Where the window is (or goes, while hidden): on the page area's foot, in its middle.
        let at = crate::quick_window::place(
            page,
            (f64::from(self.win.qwin.size.0) * s).round() as i32,
            (f64::from(self.win.qwin.size.1) * s).round() as i32,
        );
        let reach = f64::from(quick_glow::REACH) * s;
        let (bx, by, bw) = (
            f64::from(w.get_full_x()) * s,
            f64::from(w.get_full_y()) * s,
            f64::from(w.get_full_w()) * s,
        );
        let x0 = f64::from(at.0 - page.0) + bx - reach;
        let y0 = f64::from(at.1 - page.1) + by - reach;
        let x1 = x0 + bw + 2.0 * reach;
        let y1 = f64::from(page.3);
        let (pw, ph) = (f64::from(page.2), f64::from(page.3));
        let (x0, y0) = (x0.clamp(0.0, pw), y0.clamp(0.0, ph));
        let (x1, y1) = (x1.clamp(0.0, pw), y1.clamp(0.0, ph));
        (x1 > x0 && y1 > y0).then(|| [x0 / pw, y0 / ph, (x1 - x0) / pw, (y1 - y0) / ph])
    }

    fn quick_tone_answer(&mut self, id: u64, result: Result<String, String>, now: Instant) {
        let win = self.win_id;
        let Some(ask) = self.win.qwin.tone.ask.take_if(|a| a.id == id) else {
            // An old read's answer (given up, or the bar closed): dropped.
            return;
        };
        let json = match result {
            Ok(j) => j,
            Err(e) => {
                self.win.qwin.tone.failed(&ask.tab, ask.page, e, now);
                return;
            }
        };
        match ask.step {
            Step::Shot(f) => {
                // Decoded on a worker: the base64 and the JPEG of a whole 4K page take some ms. The read stays under
                // way (no other read starts) until its colour comes back.
                let id = ask.id;
                self.win.qwin.tone.last_bytes = json.len();
                self.win.qwin.tone.ask = Some(Ask {
                    step: Step::Decode,
                    ..ask
                });
                let busy = Arc::clone(&self.win.qwin.tone.decoding);
                busy.store(true, Ordering::Release);
                let guard = Decoding(Arc::clone(&busy));
                let spawned =
                    std::thread::Builder::new()
                        .name("quick-tone".into())
                        .spawn(move || {
                            let c = colour_in(&json, f);
                            // Free before the answer is handled, so the tick after it may read again.
                            drop(guard);
                            let _ = slint::invoke_from_event_loop(move || {
                                with_win(win, move |ctl| {
                                    ctl.quick_tone_decoded(id, c, Instant::now());
                                    // The e2e's state (as an engine event's answer writes it).
                                    ctl.write_state();
                                });
                            });
                        });
                if spawned.is_err() {
                    busy.store(false, Ordering::Release);
                    self.quick_tone_decoded(id, None, now);
                }
            }
            // A decode's answer comes through `quick_tone_decoded`, never here.
            Step::Decode => self.win.qwin.tone.ask = Some(ask),
        }
    }

    /// The colour of a read's picture came back from its worker (None: it did not decode).
    fn quick_tone_decoded(&mut self, id: u64, c: Option<[f32; 3]>, now: Instant) {
        let Some(ask) = self
            .win
            .qwin
            .tone
            .ask
            .take_if(|a| a.id == id && matches!(a.step, Step::Decode))
        else {
            // Given up meanwhile (no answer in time, or the bar opened on another page): dropped.
            return;
        };
        let Some(c) = c else {
            let why = "the page's picture did not decode".into();
            self.win.qwin.tone.failed(&ask.tab, ask.page, why, now);
            return;
        };
        let t = &mut self.win.qwin.tone;
        t.reads += 1;
        t.last_ms = now.saturating_duration_since(ask.at).as_secs_f64() * 1000.0;
        t.last_error = None;
        t.streak = None;
        t.retry_at = None;
        t.seen.insert(ask.tab, (ask.page, c));
        if !self.win.qwin.shown {
            // Read ahead of an open: kept for it, and the glow's colour table is made for it now, so the
            // open's first frame finds it ready.
            let dims = self.win.backdrop.quick().dims();
            self.win.qwin.prepare_glow(c, dims);
            return;
        }
        let t = &mut self.win.qwin.tone;
        if t.first_ms.is_none() {
            t.first_ms = t
                .opened
                .map(|o| now.saturating_duration_since(o).as_secs_f64() * 1000.0);
        }
        if t.to_k < 1.0 || t.to.iter().zip(c).any(|(a, b)| (a - b).abs() >= 0.5) {
            t.ease_to(c, now);
            self.quick_tone_ease();
        }
    }

    /// Draws the bar again every 16 ms while the colour eases (a motion's steps draw it anyway).
    fn quick_tone_ease(&mut self) {
        let win = self.win_id;
        self.win.qwin.tone.ease_timer.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(16),
            move || {
                with_win(win, |c| {
                    let now = Instant::now();
                    if !c.win.qwin.shown {
                        c.win.qwin.tone.ease_timer.stop();
                        return;
                    }
                    if c.win.qwin.motion == crate::quick_window::Motion::Still {
                        c.present_quick();
                    }
                    if !c.win.qwin.tone.easing(now) {
                        c.win.qwin.tone.since = None;
                        c.win.qwin.tone.ease_timer.stop();
                        if c.win.qwin.motion == crate::quick_window::Motion::Still {
                            c.present_quick();
                        }
                    }
                })
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The capture never asks for a clip or a scale: either makes the engine emulate another viewport, and the page
    /// flashes (Max, 2026-12-12).
    #[test]
    fn the_capture_asks_for_no_clip_and_no_scale() {
        let p: serde_json::Value = serde_json::from_str(&shot_params()).expect("json");
        assert!(p.get("clip").is_none() && p.get("scale").is_none());
        assert_eq!(p["fromSurface"], true);
        assert_eq!(p["captureBeyondViewport"], false);
    }

    /// A 32 by 32 JPEG (quality 40): green (#1fa040) on its top half, #14857a below.
    const TWO_BANDS: &str = "/9j/4AAQSkZJRgABAQAAAQABAAD/2wBDABQODxIPDRQSEBIXFRQYHjIhHhwcHj0sLiQySUBMS0dARkVQWnNiUFVtVkVGZIhlbXd7gYKBTmCNl4x9lnN+gXz/2wBDARUXFx4aHjshITt8U0ZTfHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHx8fHz/wAARCAAgACADASIAAhEBAxEB/8QAHwAAAQUBAQEBAQEAAAAAAAAAAAECAwQFBgcICQoL/8QAtRAAAgEDAwIEAwUFBAQAAAF9AQIDAAQRBRIhMUEGE1FhByJxFDKBkaEII0KxwRVS0fAkM2JyggkKFhcYGRolJicoKSo0NTY3ODk6Q0RFRkdISUpTVFVWV1hZWmNkZWZnaGlqc3R1dnd4eXqDhIWGh4iJipKTlJWWl5iZmqKjpKWmp6ipqrKztLW2t7i5usLDxMXGx8jJytLT1NXW19jZ2uHi4+Tl5ufo6erx8vP09fb3+Pn6/8QAHwEAAwEBAQEBAQEBAQAAAAAAAAECAwQFBgcICQoL/8QAtREAAgECBAQDBAcFBAQAAQJ3AAECAxEEBSExBhJBUQdhcRMiMoEIFEKRobHBCSMzUvAVYnLRChYkNOEl8RcYGRomJygpKjU2Nzg5OkNERUZHSElKU1RVVldYWVpjZGVmZ2hpanN0dXZ3eHl6goOEhYaHiImKkpOUlZaXmJmaoqOkpaanqKmqsrO0tba3uLm6wsPExcbHyMnK0tPU1dbX2Nna4uPk5ebn6Onq8vP09fb3+Pn6/9oADAMBAAIRAxEAPwCCiiiuU8kKKKKAIqKKK7xhRRRQB//Z";

    /// The colour is the stretch's average, not the whole picture's.
    #[test]
    fn a_shots_colour_is_its_stretchs_average() {
        let json = serde_json::json!({ "data": TWO_BANDS }).to_string();
        let near = |c: [f32; 3], want: [f32; 3]| (0..3).all(|i| (c[i] - want[i]).abs() < 4.0);
        let foot = colour_in(&json, [0.25, 0.5, 0.5, 0.5]).expect("a colour");
        assert!(near(foot, [20.0, 133.0, 122.0]), "{foot:?}");
        let top = colour_in(&json, [0.0, 0.0, 1.0, 0.5]).expect("a colour");
        assert!(near(top, [31.0, 160.0, 64.0]), "{top:?}");
        // A box past the edge is cut to the picture; nothing in it, broken bytes: no colour.
        assert!(colour_in(&json, [-1.0, 0.5, 3.0, 2.0]).is_some_and(|c| near(c, foot)));
        assert!(colour_in(&json, [0.5, 1.0, 0.5, 0.5]).is_none());
        assert!(colour_in(r#"{"data":"!!"}"#, [0.0, 0.0, 1.0, 1.0]).is_none());
        assert!(colour_in(r#"{"data":"aGVsbG8="}"#, [0.0, 0.0, 1.0, 1.0]).is_none());
        assert!(colour_in("not json", [0.0, 0.0, 1.0, 1.0]).is_none());
    }

    #[test]
    fn a_new_colour_eases_in_over_200_ms() {
        let mut t = Tone::new();
        let at = Instant::now();
        assert_eq!(t.now(at), FALLBACK.map(f32::from));
        t.ease_to([0.0; 3], at);
        assert!(t.easing(at));
        assert_eq!(t.strength(at), 1.0);
        assert_eq!(t.now(at), FALLBACK.map(f32::from));
        let mid = t.now(at + EASE / 2)[0];
        assert!(mid > 0.0 && mid < 128.0);
        assert_eq!(t.now(at + EASE), [0.0; 3]);
        assert!(!t.easing(at + EASE));
        // No colour known: the colour is taken at once and only the strength eases in.
        t.from_k = 0.0;
        t.to_k = 0.0;
        t.since = None;
        t.ease_to([244.0; 3], at);
        assert_eq!(t.now(at), [244.0; 3]);
        assert_eq!(t.strength(at), 0.0);
        let half = t.strength(at + EASE / 2);
        assert!(half > 0.0 && half < 1.0);
        assert_eq!(t.strength(at + EASE), 1.0);
        assert_eq!(t.blend(), Blend::Srgb);
        t.force_blend(Some(Blend::Linear));
        assert_eq!(t.blend(), Blend::Linear);
    }

    /// A page whose read keeps failing is tried again later and later, and given up while the bar is closed; another
    /// page is read at once, and a read that works starts over.
    #[test]
    fn failed_reads_wait_longer_each_time_and_stop_in_the_background() {
        let mut t = Tone::new();
        let at = Instant::now();
        let page = (7, 1);
        assert!(!t.holds_off("a", page, false, at));
        t.failed("a", page, "no".into(), at);
        assert_eq!(t.fails, 1);
        assert!(t.holds_off("a", page, true, at + RETRY - Duration::from_millis(1)));
        assert!(!t.holds_off("a", page, true, at + RETRY));
        // Another page, another tab: at once.
        assert!(!t.holds_off("a", (8, 1), false, at));
        assert!(!t.holds_off("b", page, false, at));
        // The waits double up to RETRY_MAX.
        let mut now = at;
        let mut waits = Vec::new();
        for _ in 0..7 {
            now += Duration::from_secs(100);
            t.failed("a", page, "no".into(), now);
            waits.push(t.retry_at.expect("a wait").saturating_duration_since(now));
        }
        assert_eq!(waits[0], RETRY * 2);
        assert_eq!(waits[1], RETRY * 4);
        assert!(waits.iter().all(|w| *w <= RETRY_MAX));
        assert_eq!(*waits.last().unwrap(), RETRY_MAX);
        // After WARM_TRIES in a row, no more reads ahead of an open; an open still tries once its wait is over.
        let later = now + RETRY_MAX;
        assert!(t.holds_off("a", page, false, later));
        assert!(!t.holds_off("a", page, true, later));
        // A new failure on another page starts its own count.
        t.failed("a", (8, 1), "no".into(), later);
        assert_eq!(t.streak.as_ref().map(|s| s.2), Some(1));
        assert!(!t.holds_off("a", page, false, later));
    }
}
