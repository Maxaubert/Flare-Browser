//! The last icon seen for each site this session (PR 12), for the history page's and the bookmarks' marks. The
//! bytes are also kept on disk for the next run (`fb_store::IconStore`). Pure and tested; the glue keeps Slint
//! images in it.
//!
//! An icon is filed under its site's host with a hash of its bytes: the same bytes again change nothing (the rows
//! are not rebuilt), and a full cache lets go of the entry that came or was seen last longest ago, one at a time.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};

/// The most sites kept.
pub const MAX: usize = 512;

/// A hash of an icon's bytes (stable within the session).
pub fn bytes_hash(bytes: &[u8]) -> u64 {
    let mut h = std::hash::DefaultHasher::new();
    bytes.hash(&mut h);
    h.finish()
}

struct Entry<I> {
    hash: u64,
    image: I,
    /// When it was put or seen again (the cache's own count).
    seen: u64,
}

/// The icons by host, at most `cap` of them.
pub struct SiteIcons<I> {
    map: HashMap<String, Entry<I>>,
    cap: usize,
    clock: u64,
}

impl<I: Clone> SiteIcons<I> {
    pub fn new(cap: usize) -> Self {
        Self {
            map: HashMap::new(),
            cap: cap.max(1),
            clock: 0,
        }
    }

    /// The icon of `host`, when one was seen.
    pub fn get(&self, host: &str) -> Option<I> {
        self.map.get(host).map(|e| e.image.clone())
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    /// Forgets every site `keep` says no to.
    pub fn retain(&mut self, keep: impl Fn(&str) -> bool) {
        self.map.retain(|h, _| keep(h));
    }

    /// Files the icon with the bytes' `hash` under `host`. `make` turns the bytes into the image; it runs only when
    /// the host has no icon yet or another one. True when what the host shows changed.
    pub fn put(&mut self, host: &str, hash: u64, make: impl FnOnce() -> Option<I>) -> bool {
        if host.is_empty() {
            return false;
        }
        self.clock += 1;
        if let Some(e) = self.map.get_mut(host)
            && e.hash == hash
        {
            e.seen = self.clock;
            return false;
        }
        let Some(image) = make() else {
            return false;
        };
        if !self.map.contains_key(host)
            && self.map.len() >= self.cap
            && let Some(oldest) = self
                .map
                .iter()
                .min_by_key(|(_, e)| e.seen)
                .map(|(k, _)| k.clone())
        {
            self.map.remove(&oldest);
        }
        self.map.insert(
            host.to_string(),
            Entry {
                hash,
                image,
                seen: self.clock,
            },
        );
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_bytes_again_change_nothing_and_are_not_decoded() {
        let mut c = SiteIcons::new(4);
        assert!(c.put("a.com", 1, || Some("A1")));
        assert!(!c.put("a.com", 1, || panic!("decoded again")));
        assert_eq!(c.get("a.com"), Some("A1"));
        // Other bytes for the same site replace its icon.
        assert!(c.put("a.com", 2, || Some("A2")));
        assert_eq!(c.get("a.com"), Some("A2"));
        assert_eq!(c.len(), 1);
    }

    #[test]
    fn bytes_that_do_not_decode_or_no_host_change_nothing() {
        let mut c: SiteIcons<&str> = SiteIcons::new(4);
        assert!(!c.put("a.com", 1, || None));
        assert!(!c.put("", 1, || Some("X")));
        assert_eq!(c.len(), 0);
        assert!(c.put("a.com", 2, || Some("A")));
        // Broken new bytes keep the icon the site had.
        assert!(!c.put("a.com", 3, || None));
        assert_eq!(c.get("a.com"), Some("A"));
    }

    #[test]
    fn a_full_cache_lets_go_of_the_oldest_one_only() {
        let mut c = SiteIcons::new(3);
        c.put("a", 1, || Some(1));
        c.put("b", 2, || Some(2));
        c.put("c", 3, || Some(3));
        // `a` is seen again, so `b` is now the oldest.
        c.put("a", 1, || Some(1));
        assert!(c.put("d", 4, || Some(4)));
        assert_eq!(c.len(), 3);
        assert_eq!(c.get("b"), None);
        assert_eq!(
            (c.get("a"), c.get("c"), c.get("d")),
            (Some(1), Some(3), Some(4))
        );
        // A site already kept takes no one's place.
        assert!(c.put("c", 5, || Some(5)));
        assert_eq!(c.len(), 3);
        assert!(c.get("a").is_some() && c.get("d").is_some());
    }

    #[test]
    fn a_hash_follows_the_bytes() {
        assert_eq!(bytes_hash(&[1, 2, 3]), bytes_hash(&[1, 2, 3]));
        assert_ne!(bytes_hash(&[1, 2, 3]), bytes_hash(&[1, 2, 4]));
    }
}
