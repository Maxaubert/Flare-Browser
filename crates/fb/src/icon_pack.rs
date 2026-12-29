//! The icons a tile can have (docs/tiles.md): AI marks, other logos and general symbols, packed by `tools/icons/pack.mjs` into one
//! file that the build puts in the exe. Pure: the pack's list, the search, and one picture at a time as SVG text.
//!
//! The list is unpacked while it is in use only; each picture is packed by itself.

use std::cell::RefCell;
use std::collections::HashSet;
use std::io::Read;
use std::rc::Rc;

/// Empty when `tools/fetch-icons.ps1` was not run before the build.
static PACK: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/icons.pack"));

/// The longest list, and the longest picture, that is unpacked.
const LIST_MAX: usize = 4 << 20;
const PICTURE_MAX: usize = 1 << 20;

/// The ones most people look for: the picker's first tab, and first in a search.
pub const AI: &str = "a:openai a:claude a:gemini a:grok a:deepseek a:metaai a:mistral a:perplexity a:copilot a:githubcopilot \
    a:kimi a:qwen a:poe a:ollama a:huggingface a:lmstudio a:openrouter a:midjourney a:suno a:elevenlabs a:runway a:cursor \
    a:notebooklm a:antigravity a:codex a:claudecode a:sora a:manus a:lovable a:v0 a:windsurf a:comfyui";
pub const POPULAR: &str = "s:youtube s:gmail s:github s:google s:googledrive s:googlecalendar s:googlemaps s:googlephotos \
    s:microsoft s:spotify s:netflix s:twitch s:reddit s:discord s:whatsapp s:messenger s:facebook s:instagram s:x s:tiktok \
    s:telegram s:steam s:epicgames s:playstation s:notion s:figma s:trello s:dropbox s:apple s:protonmail s:maildotcom \
    s:paypal s:ebay s:ikea s:strava s:wikipedia s:stackoverflow s:gitlab s:duckduckgo s:hbomax";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Ai,
    Logo,
    Symbol,
}

/// Where a picture is in the pack: its place, and its length packed and unpacked.
type Place = (usize, usize, usize);

#[derive(Debug)]
pub struct Entry {
    pub kind: Kind,
    /// As a tile keeps it: the kind's letter and the name in the set (`s:youtube`).
    pub key: String,
    pub name: String,
    /// What it is found by: its name in small letters, and more words.
    low: String,
    words: String,
    pub colour: Option<[u8; 3]>,
    picture: Place,
    /// The one in its own colours, when the set has it.
    own: Option<Place>,
    /// Among [`AI`] or [`POPULAR`].
    top: bool,
}

impl Entry {
    /// The set has a picture of it in more than one colour.
    pub fn in_colours(&self) -> bool {
        self.own.is_some()
    }
}

pub struct Pack {
    pub entries: Vec<Entry>,
    data: &'static [u8],
}

fn hex(h: &str) -> Option<[u8; 3]> {
    if h.len() != 6 || !h.is_ascii() {
        return None;
    }
    let n = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).ok();
    Some([n(0)?, n(2)?, n(4)?])
}

fn unpack(packed: &[u8], len: usize, most: usize) -> Option<String> {
    if len > most {
        return None;
    }
    let mut text = String::with_capacity(len);
    let read = flate2::read::DeflateDecoder::new(packed)
        .take(len as u64 + 1)
        .read_to_string(&mut text);
    (read.ok()? == len).then_some(text)
}

impl Pack {
    fn read(all: &'static [u8]) -> Option<Self> {
        let n = |at: usize| {
            let b = all.get(at..at + 4)?;
            Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize)
        };
        if !all.starts_with(b"FBI1") {
            return None;
        }
        let end = n(4)?.checked_add(12)?;
        let list = unpack(all.get(12..end)?, n(8)?, LIST_MAX)?;
        let top: HashSet<&str> = [AI, POPULAR]
            .iter()
            .flat_map(|t| t.split_whitespace())
            .collect();
        let mut entries: Vec<Entry> = list.lines().filter_map(entry).collect();
        for e in &mut entries {
            e.top = top.contains(e.key.as_str());
        }
        Some(Self {
            entries,
            data: &all[end..],
        })
    }

    pub fn find_key(&self, key: &str) -> Option<usize> {
        self.entries.iter().position(|e| e.key == key)
    }

    /// The picture as SVG text, `px` wide, in `ink`; `own`: in its own colours when it has them.
    pub fn svg(&self, i: usize, px: u32, ink: [u8; 3], own: bool) -> Option<String> {
        let e = self.entries.get(i)?;
        let (at, len, raw) = e.own.filter(|_| own).unwrap_or(e.picture);
        let text = unpack(self.data.get(at..at.checked_add(len)?)?, raw, PICTURE_MAX)?;
        let [r, g, b] = ink;
        let text = text.replace("currentColor", &format!("#{r:02x}{g:02x}{b:02x}"));
        Some(text.replacen("<svg ", &format!("<svg width=\"{px}\" height=\"{px}\" "), 1))
    }

    /// The places of the icons `text` finds, the best first: AI, logos, symbols.
    pub fn search(&self, text: &str) -> [Vec<usize>; 3] {
        let text = text.trim().to_lowercase();
        let mut found: [Vec<(u8, usize)>; 3] = Default::default();
        if text.is_empty() {
            return Default::default();
        }
        for (i, e) in self.entries.iter().enumerate() {
            if let Some(rank) = rank(e, &text) {
                found[e.kind as usize].push((rank * 2 + u8::from(!e.top), i));
            }
        }
        found.map(|mut f| {
            f.sort_unstable();
            f.into_iter().map(|(_, i)| i).collect()
        })
    }

    pub fn of_kind(&self, kind: Kind) -> Vec<usize> {
        (0..self.entries.len())
            .filter(|&i| self.entries[i].kind == kind)
            .collect()
    }
}

/// How well `e` fits `text`: its name, the name's begin, a word's begin, a part, the other words.
fn rank(e: &Entry, text: &str) -> Option<u8> {
    let begins = |s: &str| {
        s.split(|c: char| !c.is_alphanumeric())
            .any(|w| w.starts_with(text))
    };
    let id = &e.key[2..];
    if e.low == text || id == text {
        Some(0)
    } else if e.low.starts_with(text) || id.starts_with(text) {
        Some(1)
    } else if begins(&e.low) || e.words.split(' ').any(|w| w == text) {
        Some(2)
    } else if e.low.contains(text) || id.contains(text) {
        Some(3)
    } else if begins(&e.words) || (text.contains(' ') && e.words.contains(text)) {
        Some(4)
    } else {
        None
    }
}

fn entry(line: &str) -> Option<Entry> {
    let c: Vec<&str> = line.split('\t').collect();
    let n = |i: usize| c.get(i)?.parse::<usize>().ok();
    let kind = match *c.first()? {
        "a" => Kind::Ai,
        "s" => Kind::Logo,
        "l" => Kind::Symbol,
        _ => return None,
    };
    let own = (n(8)?, n(9)?, n(10)?);
    Some(Entry {
        kind,
        key: format!("{}:{}", c[0], c[1]),
        name: c[2].to_string(),
        low: c[2].to_lowercase(),
        words: c[3].to_string(),
        colour: hex(c[4]),
        picture: (n(5)?, n(6)?, n(7)?),
        own: (own.1 > 0).then_some(own),
        top: false,
    })
}

thread_local! {
    static OPEN: RefCell<Option<Rc<Pack>>> = const { RefCell::new(None) };
}

/// The pack, its list unpacked until [`forget`]. `None`: this build has no icons.
pub fn pack() -> Option<Rc<Pack>> {
    OPEN.with(|o| {
        let mut o = o.borrow_mut();
        if o.is_none() {
            *o = Pack::read(PACK).map(Rc::new);
        }
        o.clone()
    })
}

pub fn forget() {
    OPEN.with(|o| o.borrow_mut().take());
}

/// What a tile shows in place of its site's icon: `s:youtube`, or `s:youtube #f04f4f` in a colour of the person's.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Face {
    pub key: String,
    pub colour: Option<[u8; 3]>,
}

impl Face {
    pub fn read(text: &str) -> Option<Self> {
        let (key, colour) = match text.split_once(" #") {
            Some((key, h)) => (key, Some(hex(h)?)),
            None => (text, None),
        };
        let good = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || "-_".contains(c);
        let name = (key.split_once(':')).filter(|(k, _)| ["a", "s", "l"].contains(k))?;
        (!name.1.is_empty() && name.1.chars().all(good)).then(|| Self {
            key: key.to_string(),
            colour,
        })
    }

    pub fn text(&self) -> String {
        match self.colour {
            Some([r, g, b]) => format!("{} #{r:02x}{g:02x}{b:02x}", self.key),
            None => self.key.clone(),
        }
    }
}

/// How light a colour is to the eye, 0 to 1.
fn light([r, g, b]: [u8; 3]) -> f32 {
    let c = |v: u8| (f32::from(v) / 255.0).powf(2.2);
    0.2126 * c(r) + 0.7152 * c(g) + 0.0722 * c(b)
}

/// A colour that can be told from the theme's ground.
fn seen(c: [u8; 3], dark: bool) -> bool {
    if dark {
        light(c) >= 0.065
    } else {
        light(c) <= 0.7
    }
}

/// A picture in its own colours is lost on the ground, or there is nothing in it: hardly a pixel of it (RGBA) can be seen.
pub fn lost(pixels: &[[u8; 4]], dark: bool) -> bool {
    let solid = pixels.iter().filter(|p| p[3] > 127);
    let (all, good) = solid.fold((0usize, 0usize), |(all, good), p| {
        (all + 1, good + usize::from(seen([p[0], p[1], p[2]], dark)))
    });
    good * 5 <= all
}

/// The ink an icon is drawn in: the person's colour, the logo's own, or the theme's text when that one is lost on the ground.
pub fn ink(own: Option<[u8; 3]>, picked: Option<[u8; 3]>, text: [u8; 3], dark: bool) -> [u8; 3] {
    picked.or(own.filter(|c| seen(*c, dark))).unwrap_or(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_face_is_read_back_and_nothing_else_is_one() {
        for t in ["s:youtube", "l:graduation-cap #f04f4f", "a:openai"] {
            assert_eq!(Face::read(t).unwrap().text(), t);
        }
        for t in [
            "",
            "youtube",
            "x:youtube",
            "s:",
            "s:../a",
            "s:a #12",
            "s:a #zzzzzz",
            "s:a #ééé",
            "s:a b",
        ] {
            assert!(Face::read(t).is_none(), "{t}");
        }
    }

    #[test]
    fn a_logo_that_is_lost_on_the_ground_is_drawn_in_the_texts_colour() {
        let (white, black, red) = ([233, 231, 224], [24, 23, 23], [255, 0, 0]);
        assert_eq!(ink(Some(black), None, white, true), white);
        assert_eq!(ink(Some(black), None, black, false), black);
        assert_eq!(ink(Some([255, 252, 0]), None, black, false), black);
        assert_eq!(ink(Some(red), None, white, true), red);
        assert!(lost(&[[0, 0, 0, 255]; 9], true) && !lost(&[[0, 0, 0, 255]; 9], false));
        // What the person picks is kept.
        assert_eq!(ink(Some(red), Some(black), white, true), black);
    }

    #[test]
    fn a_broken_pack_is_no_pack() {
        assert!(Pack::read(b"").is_none());
        assert!(Pack::read(b"FBI1").is_none());
        assert!(Pack::read(b"FBI1\xff\xff\xff\xff\xff\xff\xff\xffabc").is_none());
        assert!(Pack::read(b"FBI1\x03\0\0\0\xff\0\0\0abc").is_none());
    }

    #[test]
    fn the_search_finds_what_people_type() {
        let Some(p) = pack() else {
            eprintln!("no icons in this build: run tools/fetch-icons.ps1");
            return;
        };
        let first = |t: &str| {
            let f = p.search(t);
            f.map(|v| {
                v.first()
                    .map(|&i| p.entries[i].key.clone())
                    .unwrap_or_default()
            })
        };
        assert_eq!(first("youtube")[1], "s:youtube");
        assert_eq!(first("GitHub")[1], "s:github");
        assert_eq!(first("google")[1], "s:google");
        assert_eq!(first("mail")[2], "l:mail");
        for (t, key) in [
            ("chatgpt", "a:openai"),
            ("chat", "a:openai"),
            ("claude", "a:claude"),
            ("grok", "a:grok"),
            ("deepseek", "a:deepseek"),
            ("gemini", "a:gemini"),
        ] {
            assert_eq!(first(t)[0], key, "{t}");
        }
        assert!(p.search("meta")[0].len() >= 2);
        assert!(p.search("qqqqzzzz").iter().all(Vec::is_empty) && p.search(" ")[1].is_empty());
    }

    #[test]
    fn every_picture_unpacks_and_is_one_the_app_can_draw() {
        let Some(p) = pack() else {
            return;
        };
        assert!(p.entries.len() > 6000);
        for (i, e) in p.entries.iter().enumerate() {
            assert!(Face::read(&e.key).is_some(), "{}", e.key);
            for own in [false, true] {
                let svg = p.svg(i, 24, [1, 2, 3], own).expect(&e.key);
                assert!(svg.starts_with("<svg width=\"24\"") && svg.ends_with("</svg>"));
                assert!(!svg.contains("currentColor"), "{}", e.key);
            }
        }
    }
}
