//! The page's colour under the quick message bar, for its glow (`quick_glow.rs`, docs/quick-message.md 2.2). Max,
//! 2026-12-11: "can it adapt to the bg".
//!
//! How it is measured: the page's own picture of the stretch under the bar, through DevTools
//! (`Page.captureScreenshot` with a small clip at a low scale, after `Page.getLayoutMetrics` for the scroll and the
//! viewport's size, since the clip is in the document's CSS px). Why this way:
//! - It is the page's real pixels (photos, gradients, a canvas), which a script reading the computed background
//!   cannot see.
//! - It is the page alone: the bar and its glow are another window, so it never measures the glow.
//! - It is small and runs in the engine: about 160 by 30 px, nothing on the window's thread but a small PNG to
//!   decode, so the open's motion does not stutter. A whole page still (`CapturePreview`) took over 250 ms on Max's
//!   4K screen (PR 23).
//! - It works headless (the e2e's page is parked off the screen), and reads nothing of the profile: only pixels of
//!   the page in front, kept in memory, of which only the average colour is kept.
//!
//! When: as the bar opens, in the turn after its first frame (so the bar still shows at once), then every [`EVERY`]
//! while it is open and the page is on the screen (a scroll, a navigation, a page that changes). Not while the page
//! is hidden behind its still (Blur, Both) or the window is minimised: the colour stays. A new colour comes in over
//! [`EASE`] instead of a jump. A read that does not come back in [`GIVE_UP`] waits [`RETRY`] before the next.
//!
//! Ahead of an open: while the bar is closed, the page in front is read once each time it has loaded (its tab, its
//! navigation and its load count are the key), so an open usually starts from its page's colour. The bar's window is
//! placed over the page area's foot even while hidden, so the same stretch is read. The first read of a page through
//! DevTools took 0.5 to 1.5 s in the e2e (later ones 40 to 140 ms), so reading only at the open was too late.
//!
//! An open with no colour read for its page yet: the glow waits unseen for the first read and then fades in over
//! [`EASE`] (the open's own motion takes 200 ms). Starting from a guess would show the wrong strength for the read's
//! 100 to 150 ms: on an HDR screen a glow solved for grey looks like the old harsh one over a dark page. With no read
//! by [`GIVE_UP`], it fades in for a middle grey.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use base64::Engine as _;
use slint::ComponentHandle as _;

use crate::quick_glow::{self, Blend, FALLBACK};
use crate::shell::{HELPER_IDS, TONE_IDS};
use crate::{Ctl, with_ctl};

/// How often the colour is read again while the bar is open, how long a read may take before it is given up, and
/// how long a new colour takes to come in.
pub const EVERY: Duration = Duration::from_millis(400);
pub const GIVE_UP: Duration = Duration::from_millis(1500);
pub const RETRY: Duration = Duration::from_secs(2);
pub const EASE: Duration = Duration::from_millis(200);
/// The clip's width in picture px at most (it is shrunk to this by the engine).
const CLIP_PX: f64 = 160.0;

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
    /// `Page.getLayoutMetrics`, for the clip in fractions of the page area (x, y, w, h).
    Metrics([f64; 4]),
    /// `Page.captureScreenshot`.
    Shot,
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
    /// When this open began, and no read before this (after a read given up).
    opened: Option<Instant>,
    retry_at: Option<Instant>,
    ask: Option<Ask>,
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
            opened: None,
            retry_at: None,
            ask: None,
            seq: 0,
            last_read: None,
            seen: HashMap::new(),
            ease_timer: slint::Timer::default(),
            blend: Blend::Srgb,
            forced: None,
            reads: 0,
            fails: 0,
            last_ms: 0.0,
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
            "asking": self.ask.is_some(),
            "last_ms": (self.last_ms * 10.0).round() / 10.0,
            "last_error": self.last_error,
            "blend": match self.blend() { Blend::Srgb => "srgb", Blend::Linear => "linear" },
            "blend_forced": self.forced.is_some(),
        })
    }
}

/// The JSON number at `key` of `v`.
fn num(v: &serde_json::Value, key: &str) -> Option<f64> {
    v.get(key)?.as_f64()
}

/// The clip in the document's CSS px for a stretch of the page area given in fractions (x, y, w, h), from
/// `Page.getLayoutMetrics`' answer: its visual viewport's scroll and size (CSS px). None when the answer lacks them.
pub fn clip_of(metrics: &str, f: [f64; 4]) -> Option<serde_json::Value> {
    let v: serde_json::Value = serde_json::from_str(metrics).ok()?;
    let vp = v
        .get("cssVisualViewport")
        .or_else(|| v.get("visualViewport"))?;
    let (px, py) = (num(vp, "pageX")?, num(vp, "pageY")?);
    let (cw, ch) = (num(vp, "clientWidth")?, num(vp, "clientHeight")?);
    if cw <= 0.0 || ch <= 0.0 {
        return None;
    }
    let (w, h) = ((f[2] * cw).max(1.0), (f[3] * ch).max(1.0));
    Some(serde_json::json!({
        "x": px + f[0] * cw,
        "y": py + f[1] * ch,
        "width": w,
        "height": h,
        "scale": (CLIP_PX / w).min(1.0),
    }))
}

/// The average colour of `Page.captureScreenshot`'s answer (a base64 PNG).
pub fn colour_of(shot: &str) -> Option<[f32; 3]> {
    let v: serde_json::Value = serde_json::from_str(shot).ok()?;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(v.get("data")?.as_str()?)
        .ok()?;
    let img = crate::png_image::decode_png(&bytes, 512 * 512)?;
    quick_glow::average(&img.pixels)
}

impl Ctl {
    /// The bar opens: its glow starts from the colour last read on this tab, else it waits unseen for the first
    /// read. The read is asked for in the turn after the first frame, and how the screen blends is read again then.
    pub(crate) fn quick_tone_open(&mut self) {
        let tab = self.shell.active().unwrap_or_default().to_string();
        let page = self.tone_page_key(&tab);
        let known = self
            .qwin
            .tone
            .seen
            .get(&tab)
            .filter(|(k, _)| Some(*k) == page)
            .map(|(_, c)| *c);
        let t = &mut self.qwin.tone;
        let start = known.unwrap_or(FALLBACK.map(f32::from));
        let k = if known.is_some() { 1.0 } else { 0.0 };
        (t.from, t.to, t.from_k, t.to_k) = (start, start, k, k);
        t.since = None;
        t.ask = None;
        t.last_read = None;
        t.retry_at = None;
        t.opened = Some(Instant::now());
        t.first_ms = None;
        t.known_at_open = known.is_some();
        slint::Timer::single_shot(Duration::ZERO, || {
            with_ctl(|c| {
                c.quick_blend_check();
                c.quick_tone_read();
            })
        });
    }

    /// Reads again how the screen the bar is on blends (never in the first frame's path); an open bar is drawn again
    /// when it changed.
    pub(crate) fn quick_blend_check(&mut self) {
        if let Some(h) = self.qwin.hwnd
            && let Some(linear) = fb_win::advanced_color::on_for_window(h)
        {
            let b = if linear { Blend::Linear } else { Blend::Srgb };
            if b != self.qwin.tone.blend {
                self.qwin.tone.blend = b;
                if self.qwin.shown && self.qwin.motion == crate::quick_window::Motion::Still {
                    self.present_quick();
                }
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
        let t = &mut self.qwin.tone;
        if let Some(a) = &t.ask
            && now.saturating_duration_since(a.at) > GIVE_UP
        {
            t.ask = None;
            t.fails += 1;
            t.last_error = Some("no answer in time".into());
            t.retry_at = Some(now + RETRY);
        }
        // No colour by now: the glow comes in for a middle grey.
        let late = t.to_k <= 0.0
            && t.opened
                .is_some_and(|o| now.saturating_duration_since(o) >= GIVE_UP);
        if self.qwin.shown && late {
            self.qwin.tone.ease_to(FALLBACK.map(f32::from), now);
            self.quick_tone_ease();
        }
        let t = &self.qwin.tone;
        if t.ask.is_none()
            && t.retry_at.is_none_or(|r| now >= r)
            && t.last_read
                .is_none_or(|r| now.saturating_duration_since(r) >= EVERY)
        {
            if self.qwin.shown {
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
                .qwin
                .tone
                .seen
                .get(tab)
                .is_some_and(|(k, _)| Some(*k) == page)
    }

    /// While the bar is closed: the page in front, once it has loaded, is read if its colour is not known yet.
    fn quick_tone_warm(&mut self) {
        let Some(tab) = self.shell.active().map(str::to_string) else {
            return;
        };
        let Some(page) = self.tone_page_key(&tab) else {
            return;
        };
        if self
            .qwin
            .tone
            .seen
            .get(&tab)
            .is_some_and(|(k, _)| *k == page)
        {
            return;
        }
        self.quick_tone_ask(false);
    }

    /// Asks for the page's colour under the open bar (its first step: the page's scroll and viewport).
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
        if self.qwin.shown != open
            || self.qwin.tucked
            || !live
            || self.qwin.hwnd.is_none()
            || self.qwin.tone.ask.is_some()
        {
            return;
        }
        let Some(f) = self.quick_tone_area() else {
            return;
        };
        let id = self.qwin.tone.next_id();
        let now = Instant::now();
        self.qwin.tone.last_read = Some(now);
        let Some(tab) = self.shell.active().map(str::to_string) else {
            return;
        };
        let page = self.tone_page_key(&tab).unwrap_or_default();
        if let Some(tab) = self.shell.tone_cdp(id, "Page.getLayoutMetrics", "{}") {
            self.qwin.tone.ask = Some(Ask {
                id,
                step: Step::Metrics(f),
                tab,
                page,
                at: now,
            });
        }
    }

    /// The stretch of the page area under the bar and its glow, in fractions of the page area (x, y, w, h).
    fn quick_tone_area(&self) -> Option<[f64; 4]> {
        let app = self.app.upgrade()?;
        let w = self.qwin.window.as_ref()?;
        let page = self.page_on_screen(&app);
        if page.2 <= 0 || page.3 <= 0 {
            return None;
        }
        let s = f64::from(w.window().scale_factor());
        // Where the window is (or goes, while hidden): on the page area's foot, in its middle.
        let at = crate::quick_window::place(
            page,
            (f64::from(self.qwin.size.0) * s).round() as i32,
            (f64::from(self.qwin.size.1) * s).round() as i32,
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
        let Some(ask) = self.qwin.tone.ask.take_if(|a| a.id == id) else {
            // An old read's answer (given up, or the bar closed): dropped.
            return;
        };
        let json = match result {
            Ok(j) => j,
            Err(e) => {
                self.qwin.tone.fails += 1;
                self.qwin.tone.last_error = Some(e);
                return;
            }
        };
        match ask.step {
            Step::Metrics(f) => {
                let Some(clip) = clip_of(&json, f) else {
                    self.qwin.tone.fails += 1;
                    self.qwin.tone.last_error = Some("no viewport in the page's metrics".into());
                    return;
                };
                let params = serde_json::json!({
                    "format": "png",
                    "clip": clip,
                    "fromSurface": true,
                    "captureBeyondViewport": false,
                })
                .to_string();
                let id = self.qwin.tone.next_id();
                if self.shell.active() == Some(ask.tab.as_str())
                    && self
                        .shell
                        .tone_cdp(id, "Page.captureScreenshot", &params)
                        .is_some()
                {
                    self.qwin.tone.ask = Some(Ask {
                        id,
                        step: Step::Shot,
                        tab: ask.tab,
                        page: ask.page,
                        at: ask.at,
                    });
                }
            }
            Step::Shot => {
                let Some(c) = colour_of(&json) else {
                    self.qwin.tone.fails += 1;
                    self.qwin.tone.last_error = Some("the page's picture did not decode".into());
                    return;
                };
                let t = &mut self.qwin.tone;
                t.reads += 1;
                t.last_ms = now.saturating_duration_since(ask.at).as_secs_f64() * 1000.0;
                t.last_error = None;
                t.seen.insert(ask.tab, (ask.page, c));
                if !self.qwin.shown {
                    // Read ahead of an open: kept for it.
                    return;
                }
                let t = &mut self.qwin.tone;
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
        }
    }

    /// Draws the bar again every 16 ms while the colour eases (a motion's steps draw it anyway).
    fn quick_tone_ease(&mut self) {
        self.qwin.tone.ease_timer.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(16),
            || {
                with_ctl(|c| {
                    let now = Instant::now();
                    if !c.qwin.shown {
                        c.qwin.tone.ease_timer.stop();
                        return;
                    }
                    if c.qwin.motion == crate::quick_window::Motion::Still {
                        c.present_quick();
                    }
                    if !c.qwin.tone.easing(now) {
                        c.qwin.tone.since = None;
                        c.qwin.tone.ease_timer.stop();
                        if c.qwin.motion == crate::quick_window::Motion::Still {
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

    #[test]
    fn the_clip_is_in_the_documents_css_px() {
        let m = r#"{"cssVisualViewport":{"pageX":0,"pageY":1200,"clientWidth":1000,"clientHeight":800,"zoom":1}}"#;
        let c = clip_of(m, [0.2, 0.75, 0.6, 0.25]).expect("a clip");
        assert_eq!(c["x"], 200.0);
        assert_eq!(c["y"], 1800.0);
        assert_eq!(c["width"], 600.0);
        assert_eq!(c["height"], 200.0);
        // Shrunk to 160 px wide.
        assert!((c["scale"].as_f64().unwrap() - 160.0 / 600.0).abs() < 1e-9);
        // The older name of the viewport, and answers without one.
        let old =
            r#"{"visualViewport":{"pageX":5,"pageY":0,"clientWidth":100,"clientHeight":100}}"#;
        assert_eq!(
            clip_of(old, [0.0, 0.0, 1.0, 1.0]).expect("a clip")["scale"],
            1.0
        );
        assert!(clip_of("{}", [0.0, 0.0, 1.0, 1.0]).is_none());
        assert!(clip_of("not json", [0.0, 0.0, 1.0, 1.0]).is_none());
    }

    #[test]
    fn a_shots_colour_is_its_average() {
        let img = crate::png_image::Rgba {
            width: 2,
            height: 1,
            pixels: vec![20, 133, 122, 255, 20, 133, 122, 255],
        };
        let png = crate::png_image::encode_png(&img).expect("a png");
        let json =
            serde_json::json!({ "data": base64::engine::general_purpose::STANDARD.encode(png) });
        let c = colour_of(&json.to_string()).expect("a colour");
        assert!(
            (c[0] - 20.0).abs() < 0.01
                && (c[1] - 133.0).abs() < 0.01
                && (c[2] - 122.0).abs() < 0.01
        );
        assert!(colour_of(r#"{"data":"!!"}"#).is_none());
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
}
