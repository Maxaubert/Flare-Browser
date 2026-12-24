//! The zoom of each site and the default one, saved as `page_zoom` in `settings.json`:
//! `{"default": 100, "sites": {"https://example.com": 125}}` (percent, the site changed last at the end). A site is an
//! origin ([`origin_of`]); one at the default zoom has no entry. A page with no site (the new tab page, a blank one)
//! is always at 100 %.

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
pub const CHOICES: [u16; 11] = [50, 67, 75, 80, 90, 100, 110, 125, 150, 175, 200];
/// The most sites kept: past it the one changed longest ago goes.
const SITES_MAX: usize = 300;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SiteZoom {
    default: u16,
    sites: Vec<(String, u16)>,
}

impl Default for SiteZoom {
    fn default() -> Self {
        Self {
            default: 100,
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
            sites: Vec::new(),
        };
        for (key, p) in v["sites"].as_object().into_iter().flatten() {
            if let (Some(p), true) = (percent_from(p), site(key).as_ref() == Some(key)) {
                z.set(key, p);
            }
        }
        z
    }

    pub fn to_value(&self) -> Value {
        let sites: Map<String, Value> =
            (self.sites.iter().map(|(s, p)| (s.clone(), json!(p)))).collect();
        json!({ "default": self.default, "sites": sites })
    }

    pub fn default_percent(&self) -> u16 {
        self.default
    }

    pub fn set_default(&mut self, percent: u16) {
        self.default = percent.clamp(MIN, MAX);
    }

    /// The zoom of the page at `url`.
    pub fn of(&self, url: &str) -> u16 {
        site(url).map_or(100, |s| self.of_site(&s))
    }

    pub fn of_site(&self, site: &str) -> u16 {
        (self.sites.iter().find(|(s, _)| s == site)).map_or(self.default, |&(_, p)| p)
    }

    pub fn set(&mut self, site: &str, percent: u16) {
        self.sites.retain(|(s, _)| s != site);
        let percent = percent.clamp(MIN, MAX);
        if percent == self.default {
            return;
        }
        if self.sites.len() >= SITES_MAX {
            self.sites.remove(0);
        }
        self.sites.push((site.to_string(), percent));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        // No site: always 100 %.
        for url in ["about:blank", "fb:settings", "", crate::ntp_page::URL] {
            assert_eq!(z.of(url), 100, "{url}");
        }
        // Back at the default: nothing is kept.
        z.set("https://a.example", 150);
        assert_eq!(z.to_value(), json!({"default": 150, "sites": {}}));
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
