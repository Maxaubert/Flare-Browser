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
//! When: as the bar opens (at the next tick after its first frame, so it still shows at once, with the last colour read for that tab
//! or a middle grey), then every [`EVERY`] while it is open (a scroll, a navigation, a page that changes). A new colour
//! comes in over [`EASE`] instead of a jump. No answer: the colour stays as it is.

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
pub const EASE: Duration = Duration::from_millis(200);
/// The clip's width in picture px at most (it is shrunk to this by the engine).
const CLIP_PX: f64 = 160.0;

/// A read under way: its call's id, its step, its tab and when it was asked.
struct Ask {
    id: u64,
    step: Step,
    tab: String,
    at: Instant,
}

enum Step {
    /// `Page.getLayoutMetrics`, for the clip in fractions of the page area (x, y, w, h).
    Metrics([f64; 4]),
    /// `Page.captureScreenshot`.
    Shot,
}

/// The bar's page colour.
pub struct Tone {
    /// The colour drawn for, easing from `from` to `to` since `since` (sRGB, 0 to 255).
    from: [f32; 3],
    to: [f32; 3],
    since: Option<Instant>,
    ask: Option<Ask>,
    seq: u64,
    last_read: Option<Instant>,
    /// The last colour read on each tab (a reopen starts from it).
    seen: HashMap<String, [f32; 3]>,
    ease_timer: slint::Timer,
    /// How the screen blends (read from Windows, or set by the e2e), and when it was read.
    blend: Blend,
    forced: Option<Blend>,
    /// Counts and the last read's time (ms), for the e2e.
    pub reads: u64,
    pub fails: u64,
    last_ms: f64,
    last_error: Option<String>,
}

impl Tone {
    pub fn new() -> Self {
        let mid = FALLBACK.map(f32::from);
        Self {
            from: mid,
            to: mid,
            since: None,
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

    /// Sets the page's colour at once (tests).
    #[cfg(test)]
    pub fn set(&mut self, c: [f32; 3]) {
        self.from = c;
        self.to = c;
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

    /// Starts the ease to `c`.
    fn ease_to(&mut self, c: [f32; 3], at: Instant) {
        self.from = self.now(at);
        self.to = c;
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
    /// The bar opens: its glow starts from the colour last read on this tab (else a middle grey), and a read is asked
    /// for once the first frame is on the screen. How the screen blends is read again then too.
    pub(crate) fn quick_tone_open(&mut self) {
        let tab = self.shell.active().unwrap_or_default().to_string();
        let start = self
            .qwin
            .tone
            .seen
            .get(&tab)
            .copied()
            .unwrap_or(FALLBACK.map(f32::from));
        let t = &mut self.qwin.tone;
        t.from = start;
        t.to = start;
        t.since = None;
        t.ask = None;
        // The first read goes at the next tick (within 50 ms), after the first frame.
        t.last_read = None;
        slint::Timer::single_shot(Duration::ZERO, || with_ctl(Ctl::quick_blend_check));
    }

    /// Reads again how the screen the bar is on blends (never in the first frame's path).
    pub(crate) fn quick_blend_check(&mut self) {
        if let Some(h) = self.qwin.hwnd
            && let Some(linear) = fb_win::advanced_color::on_for_window(h)
        {
            self.qwin.tone.blend = if linear { Blend::Linear } else { Blend::Srgb };
        }
    }

    /// Every 50 ms (the main tick): the answers that came, a read given up, the next read while the bar is open.
    pub(crate) fn quick_tone_tick(&mut self) {
        let now = Instant::now();
        for (id, result) in self.shell.take_tone() {
            self.quick_tone_answer(id, result, now);
        }
        if let Some(a) = &self.qwin.tone.ask
            && now.saturating_duration_since(a.at) > GIVE_UP
        {
            self.qwin.tone.ask = None;
            self.qwin.tone.fails += 1;
            self.qwin.tone.last_error = Some("no answer in time".into());
        }
        if self.qwin.shown
            && self.qwin.tone.ask.is_none()
            && self
                .qwin
                .tone
                .last_read
                .is_none_or(|t| now.saturating_duration_since(t) >= EVERY)
        {
            self.quick_tone_read();
        }
    }

    /// Asks for the page's colour under the bar (its first step: the page's scroll and viewport).
    pub(crate) fn quick_tone_read(&mut self) {
        if !self.qwin.shown || self.qwin.tone.ask.is_some() {
            return;
        }
        let Some(f) = self.quick_tone_area() else {
            return;
        };
        let id = self.qwin.tone.next_id();
        let now = Instant::now();
        self.qwin.tone.last_read = Some(now);
        if let Some(tab) = self.shell.tone_cdp(id, "Page.getLayoutMetrics", "{}") {
            self.qwin.tone.ask = Some(Ask {
                id,
                step: Step::Metrics(f),
                tab,
                at: now,
            });
        }
    }

    /// The stretch of the page area under the bar and its glow, in fractions of the page area (x, y, w, h).
    fn quick_tone_area(&self) -> Option<[f64; 4]> {
        let app = self.app.upgrade()?;
        let w = self.qwin.window.as_ref()?;
        let page = self.page_on_screen(&app);
        let at = self.qwin.at?;
        if page.2 <= 0 || page.3 <= 0 {
            return None;
        }
        let s = f64::from(w.window().scale_factor());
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
                t.seen.insert(ask.tab, c);
                if t.to.iter().zip(c).any(|(a, b)| (a - b).abs() >= 0.5) {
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
        assert_eq!(t.now(at), FALLBACK.map(f32::from));
        let mid = t.now(at + EASE / 2)[0];
        assert!(mid > 0.0 && mid < 128.0);
        assert_eq!(t.now(at + EASE), [0.0; 3]);
        assert!(!t.easing(at + EASE));
        assert_eq!(t.blend(), Blend::Srgb);
        t.force_blend(Some(Blend::Linear));
        assert_eq!(t.blend(), Blend::Linear);
    }
}
