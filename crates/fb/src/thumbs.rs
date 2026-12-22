//! Page pictures for the Ctrl+Tab switcher (look pick 9.15, checklist tabs.b): a small still of each tab, taken when
//! the tab is left, kept in memory only (never written to disk).
//!
//! The engine's still of a page is a full-size PNG. It is decoded and shrunk on a thread of its own (a 4K page must
//! not stall the window), then kept at no more than [`THUMB_MAX`] pixels on its longer side. At most [`KEEP_MAX`]
//! pictures are kept: the ones of the tabs used longest ago go first. A picture of a tab that closed goes at the
//! next [`Thumbs::drain`]. The bytes come from the page's engine, so they are decoded with the pixel cap of
//! `png_image` and anything that is not a whole PNG is dropped.

use std::collections::BTreeMap;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use crate::png_image::{self, Rgba};

/// Stills asked for by the switcher have tokens from here up to `shell::TONE_IDS`.
pub const THUMB_IDS: u64 = 1 << 50;
/// The longer side of a kept picture, in device pixels (the switcher draws one at about 150 logical px).
pub const THUMB_MAX: u32 = 320;
/// The most pictures kept.
pub const KEEP_MAX: usize = 48;
/// The most stills under way at once.
const ASKS_MAX: usize = 4;
/// The longer side of a mid-size picture (the tab switch's slide, 9.14C): big enough to lie under the page for a
/// moment, small enough to keep a few (1280 x 800 is 4 MB).
pub const MID_MAX: u32 = 1280;
/// The most mid-size pictures kept (the tabs seen last), in memory only.
pub const MID_KEEP: usize = 8;
/// Of those, how many of the newest are kept as plain pixels, 4 MB each: the tab in front and the one left last, which
/// most switches go between. The others are kept packed (a fast PNG) and unpacked when they are shown. All eight as
/// pixels held 32 MB, half of the app's own memory (issue 136).
pub const MID_PLAIN: usize = 2;
/// The oldest a mid-size picture may be for the tab switch's slide. It moves for a fifth of a second and fades into
/// the live page, so an older picture of the same page is still far better than a plain colour.
pub const SLIDE_AGE: Duration = Duration::from_secs(30 * 60);

/// How often the front tab's picture is taken again while it stays in front, so a good one is kept for the moment it
/// is left (a picture taken just before a view hides may come out blank).
pub const REFRESH: std::time::Duration = std::time::Duration::from_secs(2);
/// The refresh gap grows with what a still costs: it is `COST_FACTOR` times the time the last one took to arrive, at
/// most [`REFRESH_MAX`]. A page with a moving, grainy picture (a wallpaper) takes the engine most of a second to
/// encode as a full-size PNG; taken every 2 s that kept the engine's browser process at 45 percent of a core (found on
/// screen, look W2). A page that answers in a few milliseconds keeps the plain [`REFRESH`].
pub const COST_FACTOR: u32 = 40;
pub const REFRESH_MAX: std::time::Duration = std::time::Duration::from_secs(60);
/// How long after a page's load ends (or a scroll was read) the front tab's picture is taken, so the page has painted.
pub const SETTLE: std::time::Duration = std::time::Duration::from_millis(350);

/// Whether a picture shows nothing: every pixel the same colour (give or take 2 per channel), or no pixels at all.
/// Such a still is never shown (the switcher falls back to the tab's icon and title).
pub fn is_blank(img: &Rgba) -> bool {
    let px = &img.pixels;
    if img.width == 0 || img.height == 0 || px.len() < 4 {
        return true;
    }
    let first = [px[0], px[1], px[2], px[3]];
    px.as_chunks::<4>()
        .0
        .iter()
        .all(|p| p.iter().zip(first.iter()).all(|(a, b)| a.abs_diff(*b) <= 2))
}

/// The engine's picture: a JPEG (`WebBackend::capture_picture`) or a PNG, at most
/// [`png_image::STILL_MAX_PIXELS`] pixels.
fn decode_picture(bytes: &[u8]) -> Option<Rgba> {
    if !bytes.starts_with(&[0xFF, 0xD8]) {
        return png_image::decode_png(bytes, png_image::STILL_MAX_PIXELS);
    }
    let mut dec = zune_jpeg::JpegDecoder::new(std::io::Cursor::new(bytes));
    dec.decode_headers().ok()?;
    let (w, h) = dec.dimensions()?;
    let n = w.checked_mul(h)?;
    if n == 0 || n as u64 > png_image::STILL_MAX_PIXELS {
        return None;
    }
    let px = dec.decode().ok()?;
    let pixels = match px.len() / n {
        _ if px.len() % n != 0 => return None,
        3 => px
            .as_chunks::<3>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[1], p[2], 255])
            .collect(),
        1 => px.iter().flat_map(|&g| [g, g, g, 255]).collect(),
        _ => return None,
    };
    Some(Rgba {
        width: u32::try_from(w).ok()?,
        height: u32::try_from(h).ok()?,
        pixels,
    })
}

/// A mid-size picture: its size, its pixels while it is among the newest, and the same packed.
struct Mid {
    at: Instant,
    /// What the page was when it was taken.
    tag: String,
    size: (u32, u32),
    plain: Option<Rgba>,
    packed: Option<Vec<u8>>,
}

/// A tab's answer: the tab, the token, the small picture, the mid-size one with its packed form, and the tag asked
/// with.
type Done = (
    String,
    u64,
    Option<Rgba>,
    Option<(Rgba, Option<Vec<u8>>)>,
    String,
);

pub struct Thumbs {
    /// Tab id to its picture and a count that changes each time the picture does.
    kept: BTreeMap<String, (u64, Rgba)>,
    /// Stills asked for and not yet answered: token to tab.
    asked: BTreeMap<u64, String>,
    /// What the page was when each ask was made (its address and navigation), by token.
    tags: BTreeMap<u64, String>,
    /// A few bigger pictures, by tab.
    mids: BTreeMap<String, Mid>,
    next: u64,
    gen_counter: u64,
    last_refresh: Option<std::time::Instant>,
    /// When each ask in `asked` was made (to time the engine's answer).
    asked_at: BTreeMap<u64, Instant>,
    /// The gap between two refreshes of the front tab's picture now (see [`COST_FACTOR`]).
    gap: std::time::Duration,
    /// How many pictures in a row came out the same as the one before: a page that does not change is not asked
    /// for as often (the gap doubles each time, up to [`REFRESH_MAX`]; a load or a poke starts over).
    same_runs: u32,
    /// A picture of the front tab is wanted from this time on, whatever the interval (a load just ended).
    poked: Option<Instant>,
    tx: Sender<Done>,
    rx: Receiver<Done>,
}

/// A tab's mid-size picture, for the slide.
pub struct Slide<'a>(&'a Mid);

impl Slide<'_> {
    pub fn size(&self) -> (u32, u32) {
        self.0.size
    }

    /// Its pixels, unpacked if need be.
    pub fn pixels(&self) -> Option<Rgba> {
        self.0.plain.clone().or_else(|| {
            let (w, h) = self.0.size;
            png_image::decode_png(self.0.packed.as_deref()?, u64::from(w) * u64::from(h))
        })
    }
}

impl Default for Thumbs {
    fn default() -> Self {
        Self::new()
    }
}

impl Thumbs {
    pub fn new() -> Self {
        let (tx, rx) = channel();
        Self {
            kept: BTreeMap::new(),
            asked: BTreeMap::new(),
            tags: BTreeMap::new(),
            mids: BTreeMap::new(),
            next: THUMB_IDS,
            gen_counter: 0,
            last_refresh: None,
            asked_at: BTreeMap::new(),
            gap: REFRESH,
            same_runs: 0,
            poked: None,
            tx,
            rx,
        }
    }

    /// Whether `token` is one of ours.
    pub fn owns(token: u64) -> bool {
        (THUMB_IDS..crate::shell::TONE_IDS).contains(&token)
    }

    /// A token to ask the engine for `tab`'s still with, or None when one is under way for it or too many are.
    pub fn ask(&mut self, tab: &str) -> Option<u64> {
        if self.asked.len() >= ASKS_MAX || self.asked.values().any(|t| t == tab) {
            return None;
        }
        self.next += 1;
        if self.next >= crate::shell::TONE_IDS {
            self.next = THUMB_IDS + 1;
        }
        self.asked.insert(self.next, tab.to_string());
        self.asked_at.insert(self.next, Instant::now());
        Some(self.next)
    }

    /// Notes what the page was when the ask `token` was made: the mid-size picture is shown only while the page is
    /// still that (same address and navigation).
    pub fn tag(&mut self, token: u64, tag: String) {
        if self.asked.contains_key(&token) {
            self.tags.insert(token, tag);
        }
    }

    /// The mid-size picture of `tab` for the tab switch's slide: when it was taken under `tag`, no longer ago than
    /// [`SLIDE_AGE`] at `now`. Its size and a way to its pixels: a packed one is unpacked only when it is used.
    pub fn slide(&self, tab: &str, tag: &str, now: Instant) -> Option<Slide<'_>> {
        self.mids
            .get(tab)
            .filter(|m| m.tag == tag && now.saturating_duration_since(m.at) <= SLIDE_AGE)
            .map(Slide)
    }

    /// Wants a picture of the front tab [`SETTLE`] after `now` (a load ended): it comes with the next tick that is
    /// late enough, even inside the [`REFRESH`] interval.
    pub fn poke(&mut self, now: Instant) {
        self.same_runs = 0;
        self.poked = Some(now + SETTLE);
    }

    /// A due picture was not taken because the page shows a video: the next try comes after the plain [`REFRESH`].
    pub fn still_wanted(&mut self) {
        self.same_runs = 0;
        self.gap = REFRESH;
    }

    /// The gap now: the cost-based one, doubled for each picture in a row that did not change, at most [`REFRESH_MAX`].
    fn current_gap(&self) -> std::time::Duration {
        (self.gap * 2u32.pow(self.same_runs.min(4))).min(REFRESH_MAX)
    }

    /// True (once per [`REFRESH`], or once after a [`poke`](Self::poke) has settled) when the front tab's picture is
    /// due again.
    pub fn refresh_due(&mut self, now: std::time::Instant) -> bool {
        let poked = self.poked.is_some_and(|t| now >= t);
        if !poked
            && self
                .last_refresh
                .is_some_and(|t| now.saturating_duration_since(t) < self.current_gap())
        {
            return false;
        }
        if poked {
            self.poked = None;
        }
        self.last_refresh = Some(now);
        true
    }

    /// The engine's answer: decoded and shrunk off this thread.
    pub fn arrived(&mut self, token: u64, png: Option<Vec<u8>>) {
        self.arrived_at(token, png, Instant::now());
    }

    /// [`arrived`](Self::arrived) with the time of the answer given: it sets the refresh gap from what this still cost.
    fn arrived_at(&mut self, token: u64, png: Option<Vec<u8>>, now: Instant) {
        let Some(tab) = self.asked.remove(&token) else {
            return;
        };
        if let Some(at) = self.asked_at.remove(&token) {
            let cost = now.saturating_duration_since(at);
            self.gap = (cost * COST_FACTOR).clamp(REFRESH, REFRESH_MAX);
        }
        let tag = self.tags.remove(&token).unwrap_or_default();
        let Some(png) = png else {
            return;
        };
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let full = decode_picture(&png).filter(|i| !is_blank(i));
            // The mid-size one only for a page that has a tag (the shell tags its asks).
            let mid = full
                .as_ref()
                .filter(|_| !tag.is_empty())
                .map(|i| png_image::shrink(i.clone(), MID_MAX))
                .map(|m| {
                    let packed = png_image::encode_png_fast(&m);
                    (m, packed)
                });
            let img = full.map(|i| png_image::shrink(i, THUMB_MAX));
            let _ = tx.send((tab, token, img, mid, tag));
        });
    }

    /// Takes the pictures that were made, forgets those of tabs not in `ids` and keeps at most [`KEEP_MAX`], the
    /// tabs earliest in `used` (most recent first) first. True when something changed.
    pub fn drain(&mut self, ids: &[String], used: &[String]) -> bool {
        let mut changed = false;
        while let Ok((tab, _, img, mid, tag)) = self.rx.try_recv() {
            if let Some(img) = img
                && ids.contains(&tab)
            {
                self.gen_counter += 1;
                if let Some((mid, packed)) = mid {
                    self.mids.insert(
                        tab.clone(),
                        Mid {
                            at: Instant::now(),
                            tag,
                            size: (mid.width, mid.height),
                            plain: Some(mid),
                            packed,
                        },
                    );
                    self.pack_old();
                }
                if self
                    .kept
                    .get(&tab)
                    .is_some_and(|(_, old)| old.width == img.width && old.pixels == img.pixels)
                {
                    self.same_runs = (self.same_runs + 1).min(4);
                } else {
                    self.same_runs = 0;
                }
                self.kept.insert(tab, (self.gen_counter, img));
                changed = true;
            }
        }
        let before = self.kept.len();
        self.kept.retain(|t, _| ids.contains(t));
        self.asked.retain(|_, t| ids.contains(t));
        self.tags.retain(|k, _| self.asked.contains_key(k));
        self.asked_at.retain(|k, _| self.asked.contains_key(k));
        self.mids.retain(|t, _| ids.contains(t));
        while self.mids.len() > MID_KEEP {
            let oldest = self
                .mids
                .iter()
                .min_by_key(|(_, m)| m.at)
                .map(|(t, _)| t.clone());
            match oldest {
                Some(t) => self.mids.remove(&t),
                None => break,
            };
        }
        if self.kept.len() > KEEP_MAX {
            let rank = |t: &String| used.iter().position(|u| u == t).unwrap_or(usize::MAX);
            let mut order: Vec<String> = self.kept.keys().cloned().collect();
            order.sort_by_key(rank);
            for t in order.into_iter().skip(KEEP_MAX) {
                self.kept.remove(&t);
            }
        }
        changed || self.kept.len() != before
    }

    /// Only the [`MID_PLAIN`] newest mid-size pictures keep their pixels.
    fn pack_old(&mut self) {
        let mut newest: Vec<Instant> = self.mids.values().map(|m| m.at).collect();
        newest.sort_unstable_by(|a, b| b.cmp(a));
        let Some(limit) = newest.get(MID_PLAIN - 1).copied() else {
            return;
        };
        for m in self.mids.values_mut() {
            if m.at < limit && m.packed.is_some() {
                m.plain = None;
            }
        }
    }

    /// The picture of a tab and its count.
    pub fn get(&self, tab: &str) -> Option<(u64, &Rgba)> {
        self.kept.get(tab).map(|(g, i)| (*g, i))
    }

    /// Whether a still for `tab` is under way.
    #[cfg(test)]
    pub fn pending(&self, tab: &str) -> bool {
        self.asked.values().any(|t| t == tab)
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.kept.len()
    }

    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.kept.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn ids(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_picture_that_is_neither_a_png_nor_a_jpeg_is_dropped() {
        assert!(decode_picture(&[0xFF, 0xD8, 0, 1, 2]).is_none());
        assert!(decode_picture(b"nothing").is_none());
        assert_eq!(
            decode_picture(&png(4, 3)).map(|i| (i.width, i.height)),
            Some((4, 3))
        );
    }

    #[test]
    fn the_small_pictures_jpeg_is_read() {
        let red = decode_picture(include_bytes!("testdata/red-4x3.jpg")).expect("a JPEG");
        assert_eq!((red.width, red.height, red.pixels.len()), (4, 3, 48));
        assert!(red.pixels[0] > 240 && red.pixels[1] < 16 && red.pixels[3] == 255);
    }

    fn png(w: u32, h: u32) -> Vec<u8> {
        png_image::encode_png(&Rgba {
            width: w,
            height: h,
            pixels: (0..w * h * 4).map(|i| (i % 251) as u8).collect(),
        })
        .unwrap()
    }

    fn wait(t: &mut Thumbs, ids: &[String], used: &[String]) {
        let end = Instant::now() + Duration::from_secs(5);
        while t.is_empty() && Instant::now() < end {
            t.drain(ids, used);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn a_still_is_shrunk_and_kept() {
        let mut t = Thumbs::new();
        let all = ids(&["a"]);
        let token = t.ask("a").unwrap();
        assert!(Thumbs::owns(token));
        assert!(t.pending("a"));
        t.arrived(token, Some(png(1000, 500)));
        wait(&mut t, &all, &all);
        let (_, img) = t.get("a").unwrap();
        assert_eq!((img.width, img.height), (THUMB_MAX, THUMB_MAX / 2));
        assert!(!t.pending("a"));
    }

    #[test]
    fn blank_pictures_are_found() {
        let img = |w, h, px: Vec<u8>| Rgba {
            width: w,
            height: h,
            pixels: px,
        };
        assert!(is_blank(&img(0, 0, vec![])));
        assert!(is_blank(&img(2, 2, vec![0; 16])));
        assert!(is_blank(&img(2, 2, vec![255; 16])));
        assert!(is_blank(&img(2, 1, vec![10, 20, 30, 255, 11, 21, 29, 255])));
        let mut px = vec![255; 16];
        px[8] = 0;
        assert!(!is_blank(&img(2, 2, px)));
    }

    #[test]
    fn a_blank_still_keeps_the_good_one() {
        let mut t = Thumbs::new();
        let all = ids(&["a"]);
        let token = t.ask("a").unwrap();
        let mut good = png_image::Rgba {
            width: 8,
            height: 8,
            pixels: vec![255; 256],
        };
        good.pixels[0] = 0;
        t.arrived(token, Some(png_image::encode_png(&good).unwrap()));
        wait(&mut t, &all, &all);
        let (g, _) = t.get("a").unwrap();
        let token = t.ask("a").unwrap();
        let flat = png_image::Rgba {
            width: 8,
            height: 8,
            pixels: vec![255; 256],
        };
        t.arrived(token, Some(png_image::encode_png(&flat).unwrap()));
        std::thread::sleep(Duration::from_millis(150));
        t.drain(&all, &all);
        assert_eq!(t.get("a").unwrap().0, g);
    }

    #[test]
    fn a_mid_size_picture_is_kept_for_its_tag_and_a_short_while() {
        let mut t = Thumbs::new();
        let names: Vec<String> = (0..=MID_KEEP).map(|n| format!("m{n}")).collect();
        let all = names.clone();
        let last = names[MID_KEEP].clone();
        for tab in names.iter().map(String::as_str) {
            let token = t.ask(tab).unwrap();
            t.tag(token, format!("{tab}#1"));
            t.arrived(token, Some(png(2000, 1000)));
            let end = Instant::now() + Duration::from_secs(5);
            while t.get(tab).is_none() && Instant::now() < end {
                t.drain(&all, &all);
                std::thread::sleep(Duration::from_millis(5));
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let now = Instant::now();
        // Only the MID_KEEP taken last stay; the picture is cut to MID_MAX on its longer side.
        assert!(t.slide("m0", "m0#1", now).is_none());
        let img = t.slide(&last, &format!("{last}#1"), now).expect("kept");
        assert_eq!(img.size(), (MID_MAX, MID_MAX / 2));
        // The newest are plain pixels, the others packed; both give the same picture.
        let plain = t.mids.values().filter(|m| m.plain.is_some()).count();
        assert_eq!((t.mids.len(), plain), (MID_KEEP, MID_PLAIN));
        let (new, old) = (
            img.pixels().expect("plain"),
            t.slide("m1", "m1#1", now)
                .and_then(|s| s.pixels())
                .expect("packed"),
        );
        assert!(new == old, "packing changed the picture");
        // The same page only, and not older than the slide's limit.
        let tag = format!("{last}#1");
        assert!(t.slide(&last, &tag, now + SLIDE_AGE / 2).is_some());
        assert!(
            t.slide(&last, &tag, now + SLIDE_AGE + Duration::from_secs(1))
                .is_none()
        );
        assert!(t.slide(&last, &format!("{last}#2"), now).is_none());
        // A tab that closed loses it.
        let rest = names[..MID_KEEP].to_vec();
        t.drain(&rest, &rest);
        assert!(t.slide(&last, &format!("{last}#1"), now).is_none());
    }

    #[test]
    fn an_ask_without_a_tag_keeps_no_mid_size_picture() {
        let mut t = Thumbs::new();
        let all = ids(&["a"]);
        let token = t.ask("a").unwrap();
        t.arrived(token, Some(png(64, 64)));
        wait(&mut t, &all, &all);
        assert!(t.get("a").is_some());
        assert!(t.slide("a", "", Instant::now()).is_none());
    }

    #[test]
    fn the_refresh_comes_once_per_interval() {
        let mut t = Thumbs::new();
        let now = Instant::now();
        assert!(t.refresh_due(now));
        assert!(!t.refresh_due(now + Duration::from_secs(1)));
        assert!(t.refresh_due(now + REFRESH));
    }

    #[test]
    fn a_costly_still_slows_the_refresh_and_a_cheap_one_brings_it_back() {
        let mut t = Thumbs::new();
        let now = Instant::now();
        assert!(t.refresh_due(now));
        let token = t.ask("a").unwrap();
        t.arrived_at(token, None, Instant::now() + Duration::from_millis(500));
        // 500 ms of cost: 20 s between pictures.
        assert!(!t.refresh_due(now + Duration::from_secs(19)));
        assert!(t.refresh_due(now + Duration::from_secs(21)));
        // A still that takes 10 s is not asked for more than every 60 s.
        let token = t.ask("a").unwrap();
        t.arrived_at(token, None, Instant::now() + Duration::from_secs(10));
        assert!(!t.refresh_due(now + Duration::from_secs(80)));
        assert!(t.refresh_due(now + Duration::from_secs(82)));
        // A quick one: back to the plain gap.
        let token = t.ask("a").unwrap();
        t.arrived_at(token, None, Instant::now() + Duration::from_millis(20));
        assert!(t.refresh_due(now + Duration::from_secs(85)));
    }

    #[test]
    fn a_page_that_does_not_change_is_asked_for_less_and_less() {
        let mut t = Thumbs::new();
        let all = ids(&["a"]);
        let now = Instant::now();
        for _ in 0..3 {
            let before = t.get("a").map_or(0, |(g, _)| g);
            let token = t.ask("a").unwrap();
            t.arrived(token, Some(png(64, 64)));
            let end = Instant::now() + Duration::from_secs(5);
            while t.get("a").map_or(0, |(g, _)| g) == before && Instant::now() < end {
                t.drain(&all, &all);
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        // The first picture was new, the next two the same: two doublings, 8 s.
        assert!(t.refresh_due(now));
        assert!(!t.refresh_due(now + Duration::from_secs(7)));
        assert!(t.refresh_due(now + Duration::from_secs(8)));
        // A load starts the count again.
        t.poke(now);
        assert!(t.refresh_due(now + SETTLE));
        assert!(t.refresh_due(now + SETTLE + REFRESH));
    }

    #[test]
    fn a_load_end_asks_for_a_picture_inside_the_interval_once_it_has_settled() {
        let mut t = Thumbs::new();
        let now = Instant::now();
        assert!(t.refresh_due(now));
        t.poke(now + Duration::from_millis(100));
        // Too early (the page is still painting), then due, then back to the interval.
        assert!(!t.refresh_due(now + Duration::from_millis(200)));
        assert!(t.refresh_due(now + Duration::from_millis(100) + SETTLE));
        assert!(!t.refresh_due(now + Duration::from_millis(600)));
        const { assert!(REFRESH.as_secs() == 2) };
    }

    #[test]
    fn one_ask_per_tab_and_a_cap_of_asks() {
        let mut t = Thumbs::new();
        assert!(t.ask("a").is_some());
        assert!(t.ask("a").is_none());
        for n in ["b", "c", "d"] {
            assert!(t.ask(n).is_some());
        }
        assert!(t.ask("e").is_none());
    }

    #[test]
    fn bad_bytes_and_unknown_tokens_keep_nothing() {
        let mut t = Thumbs::new();
        let all = ids(&["a"]);
        t.arrived(THUMB_IDS + 77, Some(png(4, 4)));
        let token = t.ask("a").unwrap();
        t.arrived(token, Some(b"not a png".to_vec()));
        std::thread::sleep(Duration::from_millis(100));
        t.drain(&all, &all);
        assert!(t.is_empty());
        let token = t.ask("a").unwrap();
        t.arrived(token, None);
        assert!(t.is_empty());
    }

    #[test]
    fn a_closed_tab_s_picture_goes() {
        let mut t = Thumbs::new();
        let token = t.ask("a").unwrap();
        t.arrived(token, Some(png(8, 8)));
        wait(&mut t, &ids(&["a"]), &ids(&["a"]));
        assert_eq!(t.len(), 1);
        assert!(t.drain(&ids(&["b"]), &ids(&["b"])));
        assert!(t.is_empty());
    }

    #[test]
    fn only_the_most_recent_tabs_stay_past_the_cap() {
        let mut t = Thumbs::new();
        let all: Vec<String> = (0..KEEP_MAX + 3).map(|n| format!("t{n}")).collect();
        for tab in &all {
            t.gen_counter += 1;
            t.kept.insert(
                tab.clone(),
                (
                    t.gen_counter,
                    Rgba {
                        width: 1,
                        height: 1,
                        pixels: vec![0; 4],
                    },
                ),
            );
        }
        // Used order is the reverse of the ids: t50 is most recent, t0 the oldest.
        let used: Vec<String> = all.iter().rev().cloned().collect();
        t.drain(&all, &used);
        assert_eq!(t.len(), KEEP_MAX);
        assert!(t.get("t50").is_some());
        assert!(t.get("t0").is_none());
    }
}
