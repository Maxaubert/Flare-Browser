//! What a new blank tab opens: the blank new tab page, or the person's own address (the settings page's "New tab
//! page" row). Kept in `settings.json` under its own key, `new_tab_address`:
//! `{"custom": true, "address": "example.com", "links_same_tab": true}`. The text is kept as typed; it counts only while it reads as a web
//! address, by the address field's own rule, else new tabs are as by default. `icon` in the same object is the icon a
//! new tab's row has, whichever page it opens ([`StartIcon`]).

use std::path::Path;

use fb_web::url::{SEARCH_URL, address_or_search, normalize_url};
use serde_json::{Value, json};

/// The `settings.json` key.
pub const SETTINGS_KEY: &str = "new_tab_address";

/// The line under the field for text that is no web address.
pub const BAD_ADDRESS: &str =
    "That is not a web address. New tabs open the default page until it is one.";

/// A new tab's icon, until the person goes somewhere in it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StartIcon {
    /// The icon of the site at the person's address (the default page has none: the house).
    #[default]
    Site,
    Home,
    Spark,
    Flame,
    Compass,
    Grid,
    Window,
    Coffee,
}

impl StartIcon {
    /// In the order of the settings page's choices. A word no longer here (`globe`, `star`) reads as the default.
    const ALL: [(StartIcon, &'static str); 8] = [
        (StartIcon::Site, "site"),
        (StartIcon::Home, "home"),
        (StartIcon::Spark, "spark"),
        (StartIcon::Flame, "flame"),
        (StartIcon::Compass, "compass"),
        (StartIcon::Grid, "grid"),
        (StartIcon::Window, "window"),
        (StartIcon::Coffee, "coffee"),
    ];

    pub fn from_index(i: i32) -> StartIcon {
        usize::try_from(i)
            .ok()
            .and_then(|i| Self::ALL.get(i))
            .map_or(StartIcon::default(), |(icon, _)| *icon)
    }

    pub fn index(self) -> i32 {
        self as i32
    }

    fn word(self) -> &'static str {
        Self::ALL[self as usize].1
    }

    fn from_word(w: &str) -> StartIcon {
        Self::ALL
            .iter()
            .find(|(_, word)| *word == w)
            .map_or(StartIcon::default(), |(icon, _)| *icon)
    }

    /// The number the window draws it by (`Glyphs.page`, after the browser's own pages'); 0: the site's icon.
    pub fn number(self) -> i32 {
        match self {
            StartIcon::Site => 0,
            icon => 10 + icon.index(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StartPage {
    /// "Custom address" is chosen.
    pub custom: bool,
    /// The field's text.
    pub address: String,
    pub icon: StartIcon,
    /// Links on that page that ask for a new tab get one (off: they open in the page's own tab).
    pub links_apart: bool,
}

/// The web address `text` names, as the address field would open it. None for anything it would search for or
/// refuse, and for `about:blank`.
pub fn parse(text: &str) -> Option<String> {
    let url = address_or_search(text).ok()?;
    // Words are searched for by the address field: here they are no address.
    if url.starts_with(SEARCH_URL) && normalize_url(text).ok().as_ref() != Some(&url) {
        return None;
    }
    crate::shell::recordable(&url).then_some(url)
}

impl StartPage {
    /// The address a new blank tab opens (None: the default page).
    pub fn url(&self) -> Option<String> {
        self.custom.then(|| parse(&self.address)).flatten()
    }

    /// The number of the icon a new tab's row has ([`StartIcon::number`]). `at_address`: the tab was opened at the
    /// person's address, whatever is set now; the default page has no site of its own.
    pub fn icon_number(&self, at_address: bool) -> i32 {
        match self.icon {
            StartIcon::Site if !at_address => StartIcon::Home.number(),
            icon => icon.number(),
        }
    }

    /// The first letter of the site at the person's address ("S", for the site, while there is none).
    pub fn letter(&self) -> String {
        let host = self.url().map(|u| crate::page_look::host_of(&u));
        let first = host.and_then(|h| h.trim_start_matches("www.").chars().next());
        first.unwrap_or('S').to_uppercase().collect()
    }

    /// The error to show under the field ("" for none; an empty field is no error).
    pub fn error(&self) -> &'static str {
        if self.custom && !self.address.trim().is_empty() && parse(&self.address).is_none() {
            BAD_ADDRESS
        } else {
            ""
        }
    }

    pub fn from_json(v: &Value) -> Self {
        Self {
            custom: v["custom"].as_bool().unwrap_or(false),
            address: v["address"].as_str().unwrap_or_default().to_string(),
            icon: StartIcon::from_word(v["icon"].as_str().unwrap_or_default()),
            links_apart: v["links_same_tab"] == false,
        }
    }

    pub fn to_json(&self) -> Value {
        json!({
            "custom": self.custom,
            "address": self.address,
            "icon": self.icon.word(),
            "links_same_tab": !self.links_apart,
        })
    }
}

/// The choice as `settings.json` at `file` holds it.
pub fn read(file: &Path) -> StartPage {
    StartPage::from_json(&crate::settings_file::read(file).get(SETTINGS_KEY))
}

/// Writes it to `settings.json` at `file`, every other key kept.
pub fn save(file: &Path, p: &StartPage) -> Result<(), String> {
    crate::settings_file::update(file, SETTINGS_KEY, p.to_json())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_web_address_counts() {
        assert_eq!(
            parse("example.com").as_deref(),
            Some("https://example.com/")
        );
        assert_eq!(
            parse(" localhost:3000/a ").as_deref(),
            Some("http://localhost:3000/a")
        );
        assert_eq!(
            parse("https://www.google.com/search?q=a").as_deref(),
            Some("https://www.google.com/search?q=a")
        );
        for bad in [
            "",
            "hello",
            "cat videos",
            "about:blank",
            "javascript:alert(1)",
            "file:///c:/x",
            "ftp://a.b/",
        ] {
            assert_eq!(parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_bad_or_empty_address_keeps_the_default() {
        let mut p = StartPage {
            custom: true,
            address: "cat videos".into(),
            icon: StartIcon::Coffee,
            links_apart: false,
        };
        assert_eq!((p.url(), p.error()), (None, BAD_ADDRESS));
        p.address.clear();
        assert_eq!((p.url(), p.error()), (None, ""));
        p.address = "example.com".into();
        assert_eq!(p.url().as_deref(), Some("https://example.com/"));
        assert_eq!(p.letter(), "E");
        assert_eq!(StartPage::from_json(&p.to_json()), p);
        p.custom = false;
        assert_eq!((p.url(), p.letter().as_str()), (None, "S"));
    }

    #[test]
    fn every_icon_is_kept_and_an_unknown_one_is_the_default() {
        for (i, (icon, _)) in StartIcon::ALL.iter().enumerate() {
            let i = i32::try_from(i).unwrap();
            assert_eq!((icon.index(), StartIcon::from_index(i)), (i, *icon));
            let p = StartPage {
                icon: *icon,
                links_apart: i % 2 == 0,
                ..StartPage::default()
            };
            assert_eq!(StartPage::from_json(&p.to_json()), p);
        }
        assert_eq!(StartIcon::from_index(-1), StartIcon::Site);
        assert_eq!(StartIcon::from_index(8), StartIcon::Site);
        // The two that went (issue 146).
        for gone in ["globe", "star"] {
            let p = StartPage::from_json(&json!({"icon": gone}));
            assert_eq!(p.icon, StartIcon::Site, "{gone}");
        }
        let old = StartPage::from_json(&json!({"custom": true, "address": "a.b", "icon": 7}));
        assert_eq!(old.icon, StartIcon::Site);
    }

    #[test]
    fn the_sites_own_icon_is_the_default_and_the_house_where_there_is_no_site() {
        let mut p = StartPage::default();
        assert_eq!(p.icon_number(false), StartIcon::Home.number());
        assert_eq!(p.icon_number(true), 0);
        p.icon = StartIcon::Spark;
        assert_eq!((p.icon_number(false), p.icon_number(true)), (12, 12));
    }
}
