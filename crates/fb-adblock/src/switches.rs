//! The person's switches (spec section 9): blocking on or off everywhere, and the sites it is off for. Kept in
//! `<profile>\adblock\switches.json`, written by the worker (the window never waits on the disk).

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

/// The most sites kept switched off (a file with more is cut, never grown without end).
pub const SITES_MAX: usize = 10_000;
/// The largest switches file read.
pub const SWITCHES_MAX: u64 = 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Switches {
    /// Blocking is on (everywhere but the sites below).
    #[serde(default = "yes")]
    pub on: bool,
    /// The sites blocking is off for ([`crate::engine::site_key`]: the host without `www.`).
    #[serde(default)]
    pub off: BTreeSet<String>,
}

fn yes() -> bool {
    true
}

impl Default for Switches {
    fn default() -> Self {
        Self {
            on: true,
            off: BTreeSet::new(),
        }
    }
}

impl Switches {
    /// Blocking on (`on` true) or off for `site` (its `www.` is dropped).
    pub fn set_site(&mut self, site: &str, on: bool) {
        let site = site.to_ascii_lowercase();
        let site = site.strip_prefix("www.").unwrap_or(&site).to_string();
        if on {
            self.off.remove(&site);
        } else if self.off.len() < SITES_MAX {
            self.off.insert(site);
        }
    }

    pub fn is_off(&self, site: &str) -> bool {
        self.off.contains(site)
    }

    /// The switches as the file keeps them.
    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_else(|_| "{}".into())
    }

    /// The switches a file holds; a file that does not parse gives the defaults (blocking on). Sites past
    /// [`SITES_MAX`] are dropped.
    pub fn from_json(text: &str) -> Self {
        let mut s: Switches = serde_json::from_str(text).unwrap_or_default();
        if s.off.len() > SITES_MAX {
            s.off = s.off.into_iter().take(SITES_MAX).collect();
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_site_switched_off_is_kept_by_its_host_and_round_trips() {
        let mut s = Switches::default();
        assert!(s.on);
        s.set_site("WWW.Example.com", false);
        assert!(s.is_off("example.com"));
        let back = Switches::from_json(&s.to_json());
        assert_eq!(back, s);
        s.set_site("example.com", true);
        assert!(!s.is_off("example.com"));
    }

    #[test]
    fn a_bad_or_partial_file_gives_blocking_on() {
        assert_eq!(Switches::from_json("not json"), Switches::default());
        assert_eq!(Switches::from_json("{}"), Switches::default());
        let s = Switches::from_json(r#"{"on": false}"#);
        assert!(!s.on && s.off.is_empty());
    }
}
