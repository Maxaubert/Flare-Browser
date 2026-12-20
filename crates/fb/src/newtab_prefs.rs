//! What the new tab page shows behind its tiles (look picks 10.3E and 10.7A, `docs/look-spec-and-plan.md`): the
//! settings page's New tab group. Kept in `settings.json` under its own key, `new_tab`: `{"background": "plain"}`.
//! Only a word is saved, never a path: the picture is a file of a fixed name in the profile's `newtab` folder
//! (`newtab_picture.rs`). A missing or broken value keeps the default (Plain).

use std::collections::BTreeMap;

use serde_json::{Value, json};

/// The `settings.json` key.
pub const SETTINGS_KEY: &str = "new_tab";

/// The new tab's background.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Background {
    /// One flat colour, the page's own.
    #[default]
    Plain,
    /// A soft glow in the accent colour over the page's colour.
    Soft,
    /// The picture the person chose, under a dark layer.
    Picture,
    /// The window's colour (the sidebar's), which changes with Light and Dark.
    Theme,
    /// Soft bands of colour that drift (drawn in Rust, `newtab_art.rs`).
    Aurora,
    /// Stars that stream slowly out from the middle.
    Stars,
    /// Thin lines that roll like waves.
    Waves,
    /// A grid of dots under a soft light that moves slowly.
    Dots,
}

impl Background {
    pub const ALL: [Background; 8] = [
        Background::Plain,
        Background::Soft,
        Background::Picture,
        Background::Theme,
        Background::Aurora,
        Background::Stars,
        Background::Waves,
        Background::Dots,
    ];

    pub fn word(self) -> &'static str {
        match self {
            Background::Plain => "plain",
            Background::Soft => "soft",
            Background::Picture => "picture",
            Background::Theme => "theme",
            Background::Aurora => "aurora",
            Background::Stars => "stars",
            Background::Waves => "waves",
            Background::Dots => "dots",
        }
    }

    pub fn from_word(w: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|b| b.word() == w)
    }

    /// The number the settings page's grid and the new tab page take (the order of `ALL`, and of
    /// `SettingsSections.newtab-labels`). The first four never change: they are what older builds wrote.
    pub fn index(self) -> i32 {
        Self::ALL
            .iter()
            .position(|b| *b == self)
            .map_or(0, |i| i as i32)
    }

    pub fn from_index(i: i32) -> Option<Self> {
        usize::try_from(i)
            .ok()
            .and_then(|i| Self::ALL.get(i).copied())
    }

    /// The picture this background is drawn as, when it is one of the drawn ones.
    pub fn art(self) -> Option<crate::newtab_art::Kind> {
        use crate::newtab_art::Kind;
        match self {
            Background::Aurora => Some(Kind::Aurora),
            Background::Stars => Some(Kind::Stars),
            Background::Waves => Some(Kind::Waves),
            Background::Dots => Some(Kind::Dots),
            _ => None,
        }
    }
}

/// How many sites the page may hide, and add, and how long a saved host is. The file is not trusted: a long list
/// or a long text is cut on read.
pub const HIDDEN_MAX: usize = 100;
pub const ADDED_MAX: usize = 12;
/// How many hosts the saved tile order keeps (the file is cut to this on read).
pub const ORDER_MAX: usize = 24;
const HOST_MAX: usize = 253;
/// The choices of "how many tiles", and the default.
pub const COUNTS: [usize; 3] = [4, 8, 12];
pub const COUNT_DEFAULT: usize = 8;

/// The saved choices.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewTabPrefs {
    pub background: Background,
    /// A drawn background stands still (one picture), also what Windows' animation effects off give.
    pub still: bool,
    /// How many of the most visited sites show (4, 8 or 12).
    pub count: usize,
    /// Hosts the person hid with the x (no `www.`, lower case).
    pub hidden: Vec<String>,
    /// Addresses the person added with the plus tile (`http` or `https`).
    pub added: Vec<String>,
    /// Hosts of the tiles the person moved, in the order they want them: those tiles come first, then the rest.
    pub order: Vec<String>,
    /// The names the person gave tiles (the tile menu's Rename), by [`name_key`].
    pub names: BTreeMap<String, String>,
}

/// The most names kept, and the most characters of one.
pub const NAMES_MAX: usize = 64;
pub const NAME_MAX: usize = 80;

/// What a tile's name is filed under: an added tile's address (two may share a host), else the site's host.
pub fn name_key(url: &str, host: &str, kind: i32) -> String {
    if kind == 1 {
        url.to_string()
    } else {
        host.to_ascii_lowercase()
    }
}

/// A name as it is kept: trimmed, without control characters, at most [`NAME_MAX`] characters.
fn clean_name(n: &str) -> String {
    let n: String = n.chars().filter(|c| !c.is_control()).collect();
    n.trim()
        .chars()
        .take(NAME_MAX)
        .collect::<String>()
        .trim_end()
        .to_string()
}

impl Default for NewTabPrefs {
    fn default() -> Self {
        Self {
            background: Background::default(),
            still: false,
            count: COUNT_DEFAULT,
            hidden: Vec::new(),
            added: Vec::new(),
            order: Vec::new(),
            names: BTreeMap::new(),
        }
    }
}

/// A host as it is kept: lower case, no `www.`, a plain name (no space, slash, control character or quote).
fn clean_host(h: &str) -> Option<String> {
    let h = h.trim().to_ascii_lowercase();
    let h = h.strip_prefix("www.").unwrap_or(&h);
    let ok = !h.is_empty()
        && h.len() <= HOST_MAX
        && h.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '[' | ']'));
    ok.then(|| h.to_string())
}

impl NewTabPrefs {
    pub fn to_json(&self) -> Value {
        json!({
            "background": self.background.word(),
            "still": self.still,
            "tiles": self.count,
            "hidden": self.hidden,
            "added": self.added,
            "order": self.order,
            "names": self.names,
        })
    }

    /// The choices `settings.json`'s object holds; anything missing or broken keeps its default.
    pub fn from_json(v: &Value) -> Self {
        let mut hidden: Vec<String> = Vec::new();
        for h in v["hidden"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default()
        {
            if hidden.len() == HIDDEN_MAX {
                break;
            }
            if let Some(h) = h.as_str().and_then(clean_host)
                && !hidden.contains(&h)
            {
                hidden.push(h);
            }
        }
        let mut added: Vec<String> = Vec::new();
        for u in v["added"].as_array().map(Vec::as_slice).unwrap_or_default() {
            if added.len() == ADDED_MAX {
                break;
            }
            // Only an address the address field would take, in its parsed form.
            if let Some(u) = u.as_str().and_then(|u| fb_web::url::normalize_url(u).ok())
                && !added.contains(&u)
            {
                added.push(u);
            }
        }
        let mut order: Vec<String> = Vec::new();
        for h in v["order"].as_array().map(Vec::as_slice).unwrap_or_default() {
            if order.len() == ORDER_MAX {
                break;
            }
            if let Some(h) = h.as_str().and_then(clean_host)
                && !order.contains(&h)
            {
                order.push(h);
            }
        }
        let mut names = BTreeMap::new();
        for (k, n) in v["names"].as_object().into_iter().flatten() {
            let n = n.as_str().map(clean_name).unwrap_or_default();
            if names.len() < NAMES_MAX && !n.is_empty() && k.len() <= 2000 {
                names.insert(k.clone(), n);
            }
        }
        Self {
            background: v["background"]
                .as_str()
                .and_then(Background::from_word)
                .unwrap_or_default(),
            still: v["still"].as_bool().unwrap_or(false),
            count: v["tiles"]
                .as_u64()
                .and_then(|n| usize::try_from(n).ok())
                .filter(|n| COUNTS.contains(n))
                .unwrap_or(COUNT_DEFAULT),
            hidden,
            added,
            order,
            names,
        }
    }

    /// Names the tile filed under `key`; an empty name gives the site's own back. True when something changed.
    pub fn rename(&mut self, key: &str, name: &str) -> bool {
        let name = clean_name(name);
        if name.is_empty() {
            return self.names.remove(key).is_some();
        }
        if key.is_empty() || (self.names.len() >= NAMES_MAX && !self.names.contains_key(key)) {
            return false;
        }
        self.names.insert(key.to_string(), name.clone()) != Some(name)
    }

    /// Hides the site with this host (a repeat changes nothing; over the cap the oldest is let go).
    /// True when the list changed.
    pub fn hide(&mut self, host: &str) -> bool {
        let Some(h) = clean_host(host) else {
            return false;
        };
        if self.hidden.contains(&h) {
            return false;
        }
        if self.hidden.len() >= HIDDEN_MAX {
            self.hidden.remove(0);
        }
        self.hidden.push(h);
        true
    }

    /// A tile taken off the page for good: an added address leaves the added list, and its site is hidden either way
    /// (else the history would bring an added one straight back). True when something changed.
    pub fn remove_tile(&mut self, url: &str, kind: i32) -> bool {
        let unadded = match kind {
            0 => false,
            1 => self.unadd(url),
            _ => return false,
        };
        // A kind 1 that is not in the list is a stale or made-up one: nothing is hidden for it.
        if kind == 1 && !unadded {
            return false;
        }
        let host = crate::page_look::host_of(url);
        let unnamed = self.names.remove(&name_key(url, &host, kind)).is_some();
        self.hide(&host) || unadded || unnamed
    }

    /// Adds an address typed in the plus tile. Err says why not, in words for the person.
    pub fn add(&mut self, text: &str) -> Result<String, String> {
        use fb_web::url::UrlError;
        let url = fb_web::url::normalize_url(text).map_err(|e| match e {
            UrlError::Empty => "Type an address.".to_string(),
            UrlError::Scheme => "Only http and https addresses can be added.".to_string(),
            _ => "That is not an address.".to_string(),
        })?;
        if url == "about:blank" {
            return Err("That is not an address.".to_string());
        }
        if self.added.contains(&url) {
            return Err("It is there already.".to_string());
        }
        if self.added.len() >= ADDED_MAX {
            return Err(format!("{ADDED_MAX} added sites at most."));
        }
        // An added site is shown again even if its host was hidden.
        if let Some(h) = clean_host(&crate::page_look::host_of(&url)) {
            self.hidden.retain(|x| *x != h);
        }
        self.added.push(url.clone());
        Ok(url)
    }

    /// A tile moved from place `from` to place `to` among the `shown` ones (their hosts, in the order shown, with no
    /// plus tile). The saved order becomes the shown order after the move, then the saved hosts that are not shown now
    /// (so a hidden site keeps its place), cut to `ORDER_MAX`. True when the saved order changed.
    pub fn reorder(&mut self, shown: &[String], from: usize, to: usize) -> bool {
        if from == to || from >= shown.len() || to >= shown.len() {
            return false;
        }
        let mut list: Vec<Option<String>> = shown.iter().map(|h| clean_host(h)).collect();
        let moved = list.remove(from);
        list.insert(to, moved);
        let mut order: Vec<String> = Vec::new();
        for h in list.into_iter().flatten() {
            if !order.contains(&h) {
                order.push(h);
            }
        }
        for h in &self.order {
            if !order.contains(h) {
                order.push(h.clone());
            }
        }
        order.truncate(ORDER_MAX);
        if order == self.order {
            return false;
        }
        self.order = order;
        true
    }

    /// Removes an added address. True when it was there.
    pub fn unadd(&mut self, url: &str) -> bool {
        let n = self.added.len();
        self.added.retain(|u| u != url);
        self.added.len() != n
    }
}

/// The tiles in the person's saved order: those whose host is in `order` first, in that order, then the others as
/// they were (the most visited first). A host is compared as `clean_host` keeps it; the order is stable.
pub fn apply_order<T>(items: Vec<T>, order: &[String], host: impl Fn(&T) -> String) -> Vec<T> {
    if order.is_empty() {
        return items;
    }
    let rank = |t: &T| clean_host(&host(t)).and_then(|h| order.iter().position(|o| *o == h));
    let mut keyed: Vec<(usize, usize, T)> = items
        .into_iter()
        .enumerate()
        .map(|(i, t)| (rank(&t).unwrap_or(usize::MAX), i, t))
        .collect();
    keyed.sort_by_key(|(r, i, _)| (*r, *i));
    keyed.into_iter().map(|(_, _, t)| t).collect()
}

/// The choice as `settings.json` at `file` holds it.
pub fn read(file: &std::path::Path) -> NewTabPrefs {
    NewTabPrefs::from_json(&crate::settings_file::read(file).get(SETTINGS_KEY))
}

/// Writes it to `settings.json` at `file`, every other key kept.
pub fn save(file: &std::path::Path, p: &NewTabPrefs) -> Result<(), String> {
    crate::settings_file::update(file, SETTINGS_KEY, p.to_json())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_removed_tile_stays_off_the_page() {
        let mut p = NewTabPrefs::default();
        p.add("https://www.added.example/x").unwrap();
        let url = p.added[0].clone();
        assert!(p.remove_tile(&url, 1));
        assert!(p.added.is_empty());
        assert_eq!(p.hidden, vec!["added.example".to_string()]);
        assert!(p.remove_tile("https://seen.example/a", 0));
        assert!(
            !p.remove_tile("https://seen.example/b", 0),
            "hidden already"
        );
        assert!(
            !p.remove_tile("https://never.example/", 1),
            "not an added one"
        );
        assert!(!p.remove_tile("https://plus.example/", 2));
        assert_eq!(p.hidden.len(), 2);
    }

    #[test]
    fn the_default_is_plain_and_a_broken_value_keeps_it() {
        assert_eq!(NewTabPrefs::default().background, Background::Plain);
        for v in [
            json!(null),
            json!({"background": 7}),
            json!({"background": "hologram"}),
            json!("x"),
        ] {
            assert_eq!(NewTabPrefs::from_json(&v), NewTabPrefs::default());
        }
    }

    #[test]
    fn the_words_and_numbers_round_trip_and_the_old_four_keep_their_numbers() {
        for b in Background::ALL {
            assert_eq!(Background::from_word(b.word()), Some(b));
            assert_eq!(Background::from_index(b.index()), Some(b));
            let p = NewTabPrefs {
                background: b,
                ..NewTabPrefs::default()
            };
            assert_eq!(NewTabPrefs::from_json(&p.to_json()), p);
        }
        // What the first build wrote and showed.
        assert_eq!(Background::Plain.index(), 0);
        assert_eq!(Background::Soft.index(), 1);
        assert_eq!(Background::Picture.index(), 2);
        assert_eq!(Background::Theme.index(), 3);
        assert_eq!(
            Background::Aurora.art(),
            Some(crate::newtab_art::Kind::Aurora)
        );
        assert_eq!(Background::Picture.art(), None);
        assert_eq!(Background::from_index(8), None);
        assert_eq!(Background::from_index(-1), None);
    }

    #[test]
    fn the_file_is_not_trusted() {
        let many: Vec<String> = (0..500).map(|i| format!("h{i}.example")).collect();
        let v = json!({
            "tiles": 5,
            "hidden": many,
            "added": ["javascript:alert(1)", "file:///C:/x", "https://u:p@a.example/", "https://ok.example/", 7],
        });
        let p = NewTabPrefs::from_json(&v);
        assert_eq!(p.count, COUNT_DEFAULT);
        assert_eq!(p.hidden.len(), HIDDEN_MAX);
        assert_eq!(p.added, vec!["https://ok.example/".to_string()]);
        let v = json!({"tiles": 12, "hidden": ["WWW.A.example", "a.example", "b c", "", "x/y"]});
        let p = NewTabPrefs::from_json(&v);
        assert_eq!(p.count, 12);
        assert_eq!(p.hidden, vec!["a.example".to_string()]);
    }

    #[test]
    fn hiding_adding_and_taking_back() {
        let mut p = NewTabPrefs::default();
        assert!(p.hide("www.Site.example"));
        assert!(!p.hide("site.example"), "a repeat changes nothing");
        assert!(!p.hide("bad host"));
        for i in 0..HIDDEN_MAX + 5 {
            p.hide(&format!("h{i}.example"));
        }
        assert_eq!(p.hidden.len(), HIDDEN_MAX);
        assert!(
            !p.hidden.contains(&"site.example".to_string()),
            "the oldest went"
        );
        let url = p.add("example.org/news").unwrap();
        assert_eq!(url, "https://example.org/news");
        assert!(p.add("example.org/news").is_err());
        assert!(p.add("ftp://x.example").is_err());
        assert!(p.add("javascript:alert(1)").is_err());
        assert!(p.add("about:blank").is_err());
        assert!(p.add("").is_err());
        assert!(p.add("a b").is_err());
        // An added site comes back from the hidden ones.
        p.hide("back.example");
        p.add("https://back.example/").unwrap();
        assert!(!p.hidden.contains(&"back.example".to_string()));
        for i in 0..ADDED_MAX {
            let _ = p.add(&format!("https://n{i}.example/"));
        }
        assert_eq!(p.added.len(), ADDED_MAX);
        assert!(p.add("https://more.example/").is_err());
        assert!(p.unadd("https://example.org/news"));
        assert!(!p.unadd("https://example.org/news"));
    }

    #[test]
    fn the_choices_are_saved_with_the_other_keys_kept() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("settings.json");
        std::fs::write(&file, r#"{"appearance":"dark"}"#).unwrap();
        let mut p = NewTabPrefs {
            background: Background::Waves,
            still: true,
            count: 12,
            ..NewTabPrefs::default()
        };
        p.hide("a.example");
        p.add("https://b.example/").unwrap();
        save(&file, &p).unwrap();
        assert_eq!(read(&file), p);
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains("appearance"), "{text}");
    }

    fn hosts(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn saved_hosts_come_first_in_their_order_and_the_rest_stay() {
        let items = hosts(&["a.test", "b.test", "c.test", "d.test"]);
        let key = |s: &String| s.clone();
        // No order: nothing changes.
        assert_eq!(apply_order(items.clone(), &[], key), items);
        // Two saved: they lead, in the saved order; the others keep theirs.
        let got = apply_order(items.clone(), &hosts(&["c.test", "a.test"]), key);
        assert_eq!(got, hosts(&["c.test", "a.test", "b.test", "d.test"]));
        // A saved host that is not there is skipped; `www.` and case do not matter.
        let got = apply_order(
            items.clone(),
            &hosts(&["gone.test", "d.test"]),
            |s: &String| format!("WWW.{s}"),
        );
        assert_eq!(
            got,
            items
                .iter()
                .rev()
                .take(1)
                .chain(items.iter().take(3))
                .cloned()
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn moving_a_tile_saves_the_new_order_and_keeps_the_unseen() {
        let mut p = NewTabPrefs::default();
        let shown = hosts(&["a.test", "b.test", "c.test"]);
        assert!(!p.reorder(&shown, 1, 1), "no move, no change");
        assert!(!p.reorder(&shown, 0, 3), "out of range");
        assert!(!p.reorder(&shown, 5, 0), "out of range");
        assert!(p.reorder(&shown, 0, 2));
        assert_eq!(p.order, hosts(&["b.test", "c.test", "a.test"]));
        // Another move among a different set: the unseen saved host stays after the shown ones.
        let shown = hosts(&["x.test", "a.test"]);
        assert!(p.reorder(&shown, 1, 0));
        assert_eq!(p.order, hosts(&["a.test", "x.test", "b.test", "c.test"]));
        // A cap.
        let many: Vec<String> = (0..40).map(|i| format!("h{i}.test")).collect();
        let mut q = NewTabPrefs::default();
        assert!(q.reorder(&many, 39, 0));
        assert_eq!(q.order.len(), ORDER_MAX);
        assert_eq!(q.order[0], "h39.test");
    }

    #[test]
    fn the_saved_order_round_trips_and_a_bad_one_is_cleaned() {
        let p = NewTabPrefs {
            order: hosts(&["a.test", "b.test"]),
            ..NewTabPrefs::default()
        };
        assert_eq!(NewTabPrefs::from_json(&p.to_json()).order, p.order);
        let long: Vec<String> = (0..60).map(|i| format!("h{i}.test")).collect();
        let v = json!({"order": long});
        assert_eq!(NewTabPrefs::from_json(&v).order.len(), ORDER_MAX);
        let v = json!({"order": ["A.test", "www.a.test", "bad host", 7, null, "b.test"]});
        assert_eq!(
            NewTabPrefs::from_json(&v).order,
            hosts(&["a.test", "b.test"])
        );
        assert!(
            NewTabPrefs::from_json(&json!({"order": "x"}))
                .order
                .is_empty()
        );
    }

    #[test]
    fn a_tile_s_name_is_kept_cleaned_bounded_and_goes_with_the_tile() {
        let mut p = NewTabPrefs::default();
        let key = name_key("https://a.example/page", "A.example", 0);
        assert_eq!(key, "a.example");
        assert!(p.rename(&key, "  My\u{7} site  "));
        assert_eq!(p.names[&key], "My site");
        assert!(!p.rename(&key, "My site"), "the same name again");
        assert_eq!(NewTabPrefs::from_json(&p.to_json()), p);
        assert!(p.rename(&key, &"x".repeat(200)));
        assert_eq!(p.names[&key].chars().count(), NAME_MAX);
        assert!(p.rename(&key, "   "), "empty gives the site's own back");
        assert!(p.names.is_empty());
        for n in 0..NAMES_MAX {
            assert!(p.rename(&format!("h{n}"), "n"));
        }
        assert!(!p.rename("one-more", "n"));
        assert!(p.rename("h0", "other"));
        p.names.clear();
        p.rename(&key, "Mine");
        assert!(p.remove_tile("https://a.example/page", 0));
        assert!(p.names.is_empty());
    }
}
