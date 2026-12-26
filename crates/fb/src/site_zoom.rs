//! The zoom of each site and the default one, saved as `page_zoom` in `settings.json`:
//! `{"default": 100, "sites": {"https://example.com": 125}}` (percent, the site changed last at the end). A site is an
//! origin ([`origin_of`]); one put at the default zoom has no entry. The pages with no site ([`NO_SITE`]: the new tab
//! page, a blank one, an extension's own) share one zoom, `"other"` in the file: 100 % whatever the default is, until
//! the person zooms one.

use fb_web::walls::origin_of;
use serde_json::{Map, Value, json};

pub const SETTINGS_KEY: &str = "page_zoom";
/// The engine's own steps, in percent.
const STEPS: [u16; 17] = [
    25, 33, 50, 67, 75, 80, 90, 100, 110, 125, 150, 175, 200, 250, 300, 400, 500,
];
const MIN: u16 = STEPS[0];
const MAX: u16 = STEPS[STEPS.len() - 1];
/// The defaults Settings offers.
pub const CHOICES: [u16; 15] = [
    50, 67, 75, 80, 90, 100, 110, 125, 150, 175, 200, 250, 300, 400, 500,
];
/// What the pages with no site go by, in place of a site.
pub const NO_SITE: &str = "";
/// The most sites kept: past it the one changed longest ago goes.
const SITES_MAX: usize = 300;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SiteZoom {
    default: u16,
    /// The zoom of the pages with no site.
    other: u16,
    sites: Vec<(String, u16)>,
}

impl Default for SiteZoom {
    fn default() -> Self {
        Self {
            default: 100,
            other: 100,
            sites: Vec::new(),
        }
    }
}

/// The site of the page at `url`, if its zoom is kept.
pub fn site(url: &str) -> Option<String> {
    origin_of(url).filter(|_| !crate::ntp_page::is_page(url))
}

/// The engine's factor for `percent`: 33 and 67 are its thirds.
pub fn factor(percent: u16) -> f64 {
    match percent {
        33 => 1.0 / 3.0,
        67 => 2.0 / 3.0,
        p => f64::from(p) / 100.0,
    }
}

/// `percent` within the engine's own steps' ends.
pub fn clamped(percent: u16) -> u16 {
    percent.clamp(MIN, MAX)
}

/// The step after `percent`, up or down (the last one stays).
pub fn step(percent: u16, up: bool) -> u16 {
    if up {
        STEPS.into_iter().find(|&s| s > percent).unwrap_or(MAX)
    } else {
        (STEPS.into_iter().rev())
            .find(|&s| s < percent)
            .unwrap_or(MIN)
    }
}

fn percent_from(v: &Value) -> Option<u16> {
    let p = v.as_u64()?.clamp(u64::from(MIN), u64::from(MAX));
    u16::try_from(p).ok()
}

impl SiteZoom {
    /// What the settings file holds; anything that is no site or no number is left out.
    pub fn from_value(v: &Value) -> Self {
        let mut z = Self {
            default: percent_from(&v["default"]).unwrap_or(100),
            other: percent_from(&v["other"]).unwrap_or(100),
            sites: Vec::new(),
        };
        for (key, p) in v["sites"].as_object().into_iter().flatten() {
            if let (Some(p), true) = (percent_from(p), site(key).as_ref() == Some(key)) {
                // Also one that is at the default now: it was zoomed by hand, and keeps its own.
                z.put(key, p);
            }
        }
        z
    }

    pub fn to_value(&self) -> Value {
        let sites: Map<String, Value> =
            (self.sites.iter().map(|(s, p)| (s.clone(), json!(p)))).collect();
        let mut v = json!({ "default": self.default, "sites": sites });
        if self.other != 100 {
            v["other"] = json!(self.other);
        }
        v
    }

    pub fn default_percent(&self) -> u16 {
        self.default
    }

    /// False: it was that already.
    pub fn set_default(&mut self, percent: u16) -> bool {
        let percent = percent.clamp(MIN, MAX);
        std::mem::replace(&mut self.default, percent) != percent
    }

    /// The zoom `site` goes back to.
    pub fn base_of(&self, site: &str) -> u16 {
        if site == NO_SITE { 100 } else { self.default }
    }

    /// The zoom of the page at `url`.
    pub fn of(&self, url: &str) -> u16 {
        self.of_site(site(url).as_deref().unwrap_or(NO_SITE))
    }

    pub fn of_site(&self, site: &str) -> u16 {
        if site == NO_SITE {
            return self.other;
        }
        (self.sites.iter().find(|(s, _)| s == site)).map_or(self.default, |&(_, p)| p)
    }

    /// The person zoomed `site`. False: nothing changed.
    pub fn set(&mut self, site: &str, percent: u16) -> bool {
        let percent = percent.clamp(MIN, MAX);
        if site == NO_SITE {
            return std::mem::replace(&mut self.other, percent) != percent;
        }
        let had = (self.sites.iter().find(|(s, _)| s == site)).map(|&(_, p)| p);
        let kept = (percent != self.default).then_some(percent);
        if had == kept {
            return false;
        }
        self.sites.retain(|(s, _)| s != site);
        if let Some(percent) = kept {
            self.put(site, percent);
        }
        true
    }

    /// Only the sites `keep` says stay. False: all did.
    pub fn retain(&mut self, keep: impl Fn(&str) -> bool) -> bool {
        let had = self.sites.len();
        self.sites.retain(|(s, _)| keep(s));
        self.sites.len() != had
    }

    /// `site` has no entry yet.
    fn put(&mut self, site: &str, percent: u16) {
        if self.sites.len() >= SITES_MAX {
            self.sites.remove(0);
        }
        self.sites.push((site.to_string(), percent));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The backups' copies of the settings lose a site's zoom by this name.
    #[test]
    fn the_backups_know_the_zooms_by_their_key() {
        assert_eq!(fb_store::forget::ZOOM_KEY, SETTINGS_KEY);
        let mut z = SiteZoom::default();
        z.set("https://a.example", 125);
        assert_eq!(z.to_value()["sites"]["https://a.example"], 125);
    }

    #[test]
    fn a_site_keeps_its_zoom_and_the_others_have_the_default() {
        let mut z = SiteZoom::default();
        z.set("https://a.example", 125);
        assert_eq!(z.of("https://a.example/x?y=1"), 125);
        assert_eq!(z.of("https://b.example/"), 100);
        // Another scheme, name or port is another site.
        for url in [
            "http://a.example/",
            "https://www.a.example/",
            "https://a.example:8443/",
        ] {
            assert_eq!(z.of(url), 100, "{url}");
        }
        z.set_default(150);
        assert_eq!(z.of("https://a.example/"), 125);
        assert_eq!(z.of("https://b.example/"), 150);
        // No site: not the default zoom, but one of their own.
        for url in ["about:blank", "fb:settings", "", crate::ntp_page::URL] {
            assert_eq!(z.of(url), 100, "{url}");
        }
        assert!(z.set(NO_SITE, 110));
        assert_eq!(z.of(crate::ntp_page::URL), 110);
        assert_eq!(z.to_value()["other"], 110);
        assert_eq!(SiteZoom::from_value(&z.to_value()), z);
        assert!(z.set(NO_SITE, z.base_of(NO_SITE)));
        // Back at the default: nothing is kept.
        z.set("https://a.example", 150);
        assert_eq!(z.to_value(), json!({"default": 150, "sites": {}}));
    }

    /// "Sites you zoomed yourself keep their own", a restart between or not.
    #[test]
    fn a_site_the_default_caught_up_with_keeps_its_own_over_a_restart() {
        let mut z = SiteZoom::default();
        z.set("https://a.example", 150);
        z.set_default(150);
        let mut back = SiteZoom::from_value(&z.to_value());
        assert_eq!(back, z);
        back.set_default(100);
        assert_eq!(back.of("https://a.example/"), 150);
        // Reset by hand while they are the same: it follows the default from then on.
        assert!(z.set("https://a.example", 150));
        z.set_default(100);
        assert_eq!(z.of("https://a.example/"), 100);
    }

    #[test]
    fn a_change_to_the_same_is_none() {
        let mut z = SiteZoom::default();
        assert!(!z.set("https://a.example", 100) && !z.set_default(100));
        assert!(z.set("https://a.example", 500));
        assert!(!z.set("https://a.example", step(500, true)));
        assert!(!z.retain(|_| true));
        assert!(z.retain(|s| s != "https://a.example"));
        assert_eq!(z, SiteZoom::default());
    }

    #[test]
    fn the_steps_go_up_and_down_and_stop_at_the_ends() {
        assert_eq!(step(100, true), 110);
        assert_eq!(step(100, false), 90);
        assert_eq!(step(130, true), 150);
        assert_eq!(step(130, false), 125);
        assert_eq!(step(500, true), 500);
        assert_eq!(step(25, false), 25);
        assert!((factor(33) - 1.0 / 3.0).abs() < 1e-9);
        assert!((factor(110) - 1.1).abs() < 1e-9);
        for s in STEPS {
            assert_eq!((factor(s) * 100.0).round() as u16, s);
        }
        assert!(CHOICES.iter().all(|c| STEPS.contains(c)));
    }

    #[test]
    fn the_settings_row_lists_the_same_choices() {
        let ui = include_str!("../ui/settings.slint");
        let list = CHOICES.map(|c| format!("\"{c}%\"")).join(", ");
        assert!(ui.contains(&format!("zoom-choices: [{list}]")));
    }

    #[test]
    fn the_file_comes_back_and_bad_entries_do_not() {
        let mut z = SiteZoom::default();
        z.set_default(110);
        z.set("https://b.example", 90);
        z.set("http://localhost:3000", 200);
        assert_eq!(SiteZoom::from_value(&z.to_value()), z);
        let v = json!({"default": 9000, "sites": {
            "https://a.example": 5, "https://a.example/path": 120, "HTTPS://C.example": 120,
            "about:blank": 120, "https://d.example": "120", "https://e.example": 120,
        }});
        let z = SiteZoom::from_value(&v);
        assert_eq!(z.default_percent(), 500);
        assert_eq!(
            z.sites,
            [
                ("https://a.example".to_string(), 25),
                ("https://e.example".to_string(), 120)
            ]
        );
        assert_eq!(SiteZoom::from_value(&Value::Null), SiteZoom::default());
    }

    #[test]
    fn the_site_changed_longest_ago_goes_first() {
        let mut z = SiteZoom::default();
        for i in 0..SITES_MAX {
            z.set(&format!("https://s{i}.example"), 125);
        }
        z.set("https://s0.example", 150);
        z.set("https://new.example", 125);
        assert_eq!(z.sites.len(), SITES_MAX);
        assert_eq!(z.of("https://s0.example/"), 150);
        assert_eq!(z.of("https://s1.example/"), 100);
        assert_eq!(z.of("https://new.example/"), 125);
    }
}
