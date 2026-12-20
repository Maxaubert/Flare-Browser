//! What a new blank tab opens: the blank new tab page, or the person's own address (the settings page's "New tab
//! page" row). Kept in `settings.json` under its own key, `new_tab_address`:
//! `{"custom": true, "address": "example.com"}`. The text is kept as typed; it counts only while it reads as a web
//! address, by the address field's own rule, else new tabs are as by default.

use std::path::Path;

use fb_web::url::{SEARCH_URL, address_or_search, normalize_url};
use serde_json::{Value, json};

/// The `settings.json` key.
pub const SETTINGS_KEY: &str = "new_tab_address";

/// The line under the field for text that is no web address.
pub const BAD_ADDRESS: &str =
    "That is not a web address. New tabs open the default page until it is one.";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StartPage {
    /// "Custom address" is chosen.
    pub custom: bool,
    /// The field's text.
    pub address: String,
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
        }
    }

    pub fn to_json(&self) -> Value {
        json!({ "custom": self.custom, "address": self.address })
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
        };
        assert_eq!((p.url(), p.error()), (None, BAD_ADDRESS));
        p.address.clear();
        assert_eq!((p.url(), p.error()), (None, ""));
        p.address = "example.com".into();
        assert_eq!(p.url().as_deref(), Some("https://example.com/"));
        assert_eq!(StartPage::from_json(&p.to_json()), p);
        p.custom = false;
        assert_eq!(p.url(), None);
    }
}
