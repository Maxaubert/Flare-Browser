//! The cards with pictures in the chat's answers (docs/chat-plan.md step 7).
//!
//! The tool writes `![name](address of its page) price` on a line of its own, and the page draws it as a card. Its picture
//! is taken from an open page that shows it (`shell/pics.rs`) and kept ([`chat_store::own`]): the pages may be closed when
//! the chat is read again.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use fb_agents::chat::Item;
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};

use crate::agent_work::Who;
use crate::{Ctl, chat_store};

/// The most cards with pictures in a chat.
const MOST: usize = 60;
const URL_MAX: usize = 2000;
/// The largest file of one that is read back.
const FILE_MAX: u64 = 3 * 1024 * 1024;

/// The pictures of one chat's cards, by their pages' addresses: a `data:` address, or empty while there is none.
pub type Cards = HashMap<String, Arc<str>>;

/// The pages that `text` has cards for, as the page's own `md.js` reads them: `![name](address)` where a line, or an item
/// of a list, begins.
fn pages(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for l in text.lines() {
        let l = l.trim_start();
        let l = l.strip_prefix(['-', '*', '+']).map_or(l, str::trim_start);
        let digits = l.trim_start_matches(|c: char| c.is_ascii_digit());
        let l = if digits.len() < l.len() {
            digits.strip_prefix(['.', ')']).map_or(l, str::trim_start)
        } else {
            l
        };
        let url = l
            .strip_prefix("![")
            .and_then(|l| l.split_once("]("))
            .and_then(|(_, l)| l.find(')').map(|end| (l, end)));
        let Some((rest, mut end)) = url else {
            continue;
        };
        // "(b)" may be in an address.
        if rest[..end].contains('(')
            && let Some(more) = rest[end + 1..].find(')')
        {
            end += more + 1;
        }
        let url = rest[..end].trim();
        let web = url.starts_with("https://") || url.starts_with("http://");
        if web && url.len() <= URL_MAX && !url.contains(char::is_whitespace) {
            let url = url.to_string();
            if !out.contains(&url) {
                out.push(url);
            }
        }
    }
    out
}

/// A picture's `data:` address, by its bytes.
fn address(data: &str) -> Option<String> {
    let start = STANDARD.decode(data.get(..32)?).ok()?;
    let kind = crate::chat_files::picture_kind(&start).or_else(|| {
        (start.get(4..12) == Some(b"ftypavif") || start.get(4..12) == Some(b"ftypavis"))
            .then_some("image/avif")
    })?;
    let plain = |b: u8| b.is_ascii_alphanumeric() || b"+/=".contains(&b);
    data.bytes()
        .all(plain)
        .then(|| format!("data:{kind};base64,{data}"))
}

fn file(own: &Path, url: &str) -> PathBuf {
    let name: String = Sha256::digest(url.as_bytes())
        .iter()
        .take(16)
        .map(|b| format!("{b:02x}"))
        .collect();
    own.join(name)
}

/// The kept pictures of the cards in `items`.
pub fn kept(own: &Path, items: &[Item]) -> Cards {
    let mut out = Cards::new();
    for i in items {
        let Item::Answer { text, .. } = i else {
            continue;
        };
        for url in pages(text) {
            if out.len() >= MOST {
                return out;
            }
            let f = std::fs::File::open(file(own, &url)).ok();
            let data = f.and_then(|f| fb_guard::read_capped(f, FILE_MAX).ok());
            let data = data.and_then(|b| address(&STANDARD.encode(b)));
            // One that is not there is not looked for again: its page is long gone.
            out.insert(url, data.unwrap_or_default().into());
        }
    }
    out
}

/// What the page lacks: all of `cards`, or those that are not in `had`.
pub fn page(cards: &Cards, had: &mut Vec<String>, all: bool) -> Option<Value> {
    if all {
        had.clear();
    }
    let new: Vec<_> = cards
        .iter()
        .filter(|(url, data)| !data.is_empty() && !had.contains(url))
        .collect();
    if new.is_empty() && !all {
        return None;
    }
    had.extend(new.iter().map(|(url, _)| (*url).clone()));
    let set: Vec<Value> = new.iter().map(|(u, d)| json!([u, &***d])).collect();
    Some(json!({"t": "pics", "all": all, "set": set}))
}

impl Ctl {
    /// Chat `id` says more: the pictures of its new cards are looked for while their pages are open. `again`: also those
    /// that were not there before.
    pub(crate) fn chat_cards_look(&mut self, id: &str, again: bool) {
        let Some(c) = self.chat.chats.get(id) else {
            return;
        };
        let Some(Item::Answer { text, .. }) =
            (c.chat.items.iter().rev()).find(|i| matches!(i, Item::Answer { .. }))
        else {
            return;
        };
        if !text.contains("![") {
            return;
        }
        let mut want = pages(text);
        want.retain(|u| c.cards.get(u).is_none_or(|d| again && d.is_empty()));
        want.truncate(MOST.saturating_sub(c.cards.len()));
        if want.is_empty() {
            return;
        }
        for u in &want {
            c.cards.insert(u.clone(), "".into());
        }
        let who = Who::Term(c.key.0);
        let tab = self.helper.work.tab(who).map(String::from);
        self.shell.pics_ask(id, &want, tab.as_deref());
    }

    /// The pictures that pages gave.
    pub(crate) fn chat_cards_came(&mut self) {
        let all = self.shell.take_pics();
        if all.is_empty() {
            return;
        }
        for f in all {
            let Some(c) = self.chat.chats.get(&f.chat) else {
                continue;
            };
            let Some(at) = c.cards.get_mut(&f.url).filter(|d| d.is_empty()) else {
                continue;
            };
            let Some(data) = address(&f.data) else {
                continue;
            };
            *at = data.into();
            self.chat.chats.store.then(move |p| {
                let Some(dir) = chat_store::own(p, &f.chat) else {
                    return;
                };
                let to = file(&dir, &f.url);
                let put = |b: Vec<u8>| {
                    std::fs::create_dir_all(to.parent()?).ok()?;
                    std::fs::write(&to, b).ok()
                };
                if STANDARD.decode(&f.data).ok().and_then(put).is_none() {
                    log::warn!("a card's picture was not kept");
                }
            });
        }
        self.chat_push(false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\nand twenty more bytes of it";

    #[test]
    fn a_card_is_a_line_that_begins_with_one() {
        let t = "Two fit:\n\n![One](https://a.no/1) 100,-\n- ![Two](https://a.no/2_(b)) x (y)\n 3. ![Three](http://a.no/3)\n\
See ![no](https://a.no/4)\n![x](javascript:alert(1))\n![x](/5)\n![half](https://a.no/6";
        assert_eq!(
            pages(t),
            ["https://a.no/1", "https://a.no/2_(b)", "http://a.no/3"]
        );
        assert!(pages("2026 was a year\n![").is_empty());
    }

    #[test]
    fn only_a_picture_becomes_one_and_it_is_there_again_later() {
        let d = tempfile::tempdir().unwrap();
        let of = |b: &[u8]| address(&STANDARD.encode(b));
        assert_eq!(
            of(b"<svg onload=alert(1)>and some more of the text here"),
            None
        );
        assert_eq!(address("short"), None);
        let png = of(PNG).expect("a picture");
        assert!(png.starts_with("data:image/png;base64,"));
        let to = file(d.path(), "https://a.no/1");
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::write(&to, PNG).unwrap();
        let items = [Item::Answer {
            text: "![One](https://a.no/1)\n![Two](https://a.no/2)".into(),
            steps: Vec::new(),
            end: None,
        }];
        let c = kept(d.path(), &items);
        assert_eq!(&*c["https://a.no/1"], png);
        assert_eq!(&*c["https://a.no/2"], "");
        // The page gets each once.
        let mut had = Vec::new();
        let m = page(&c, &mut had, true).expect("all");
        assert_eq!(m["set"].as_array().map(Vec::len), Some(1));
        assert_eq!(page(&c, &mut had, false), None);
    }
}
