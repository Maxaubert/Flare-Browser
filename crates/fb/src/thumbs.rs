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

use crate::png_image::{self, Rgba};

/// Stills asked for by the switcher have tokens from here up to `shell::TONE_IDS`.
pub const THUMB_IDS: u64 = 1 << 50;
/// The longer side of a kept picture, in device pixels (the switcher draws one at about 150 logical px).
pub const THUMB_MAX: u32 = 320;
/// The most pictures kept.
pub const KEEP_MAX: usize = 48;
/// The most stills under way at once.
const ASKS_MAX: usize = 4;

type Done = (String, u64, Option<Rgba>);

pub struct Thumbs {
    /// Tab id to its picture and a count that changes each time the picture does.
    kept: BTreeMap<String, (u64, Rgba)>,
    /// Stills asked for and not yet answered: token to tab.
    asked: BTreeMap<u64, String>,
    next: u64,
    gen_counter: u64,
    tx: Sender<Done>,
    rx: Receiver<Done>,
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
            next: THUMB_IDS,
            gen_counter: 0,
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
        Some(self.next)
    }

    /// The engine's answer: decoded and shrunk off this thread.
    pub fn arrived(&mut self, token: u64, png: Option<Vec<u8>>) {
        let Some(tab) = self.asked.remove(&token) else {
            return;
        };
        let Some(png) = png else {
            return;
        };
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let img = png_image::decode_png(&png, png_image::STILL_MAX_PIXELS)
                .map(|i| png_image::shrink(i, THUMB_MAX));
            let _ = tx.send((tab, token, img));
        });
    }

    /// Takes the pictures that were made, forgets those of tabs not in `ids` and keeps at most [`KEEP_MAX`], the
    /// tabs earliest in `used` (most recent first) first. True when something changed.
    pub fn drain(&mut self, ids: &[String], used: &[String]) -> bool {
        let mut changed = false;
        while let Ok((tab, _, img)) = self.rx.try_recv() {
            if let Some(img) = img
                && ids.contains(&tab)
            {
                self.gen_counter += 1;
                self.kept.insert(tab, (self.gen_counter, img));
                changed = true;
            }
        }
        let before = self.kept.len();
        self.kept.retain(|t, _| ids.contains(t));
        self.asked.retain(|_, t| ids.contains(t));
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

    fn png(w: u32, h: u32) -> Vec<u8> {
        png_image::encode_png(&Rgba {
            width: w,
            height: h,
            pixels: vec![200; (w * h * 4) as usize],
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
