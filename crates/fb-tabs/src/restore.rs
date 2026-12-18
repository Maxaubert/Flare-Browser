//! The saved session (`session.json`, spec section 6): the open tabs in order with their address, title and
//! pinned flag, the tab in front, the sidebar's mode and the closed-tab list Ctrl+Shift+T reopens from. The
//! idea of Flare's `flare-tabs/src/restore.rs` (parse leniently, write whole), written new for page tabs.
//!
//! The file holds a `version`. Version 1 is this layout:
//!
//! ```json
//! {"version":1,"tabs":[{"url":"https://a/","title":"A","pinned":false}],"active":0,
//!  "sidebar":"expanded","closed":[{"url":"https://b/","title":"B","pinned":false,"index":1}]}
//! ```
//!
//! Version 1 may hold `splits`, the split views, only when there are some:
//!
//! ```json
//! "splits":[{"axis":"row","panes":[{"size":500000,"tab":0},{"size":500000,"tab":1}]}]
//! ```
//!
//! A pane names its tab by the place in `tabs`, or holds its own `axis` and `panes`; `size` is its share of its
//! row or column in millionths. A build from before reads the file and drops the key at its next save. Nothing in
//! `splits` can make the file unusable: a bad part of it is left out (`read_splits`).
//!
//! A file with no `version` is version 0, the first draft: `tabs` was a list of plain addresses (or of
//! objects with a `url` only) and `active` the place of the tab in front. It is read and migrated.
//!
//! Reading is lenient where it can be (rule of the copied code: one bad tab never costs the others): a tab
//! entry that is not shaped right is dropped alone, a title is cut to [`TITLE_MAX`] characters, pinned tabs
//! are put first, the list is cut to [`MAX_TABS`] (never cutting the tab in front). Only a file
//! whose top level is not shaped right is broken ([`parse_session`] says why); the store then keeps it aside.
//! Whether an address may be opened at all is the app's rule (the engine's), checked when it restores.

use std::collections::{BTreeMap, BTreeSet};

use base64::Engine as _;
use serde_json::{Map, Value, json};

use crate::sidebar::SidebarMode;
use crate::split::{Axis, MAX_PANES, Node, Part, WHOLE};

/// The layout this build writes.
pub const SESSION_VERSION: u64 = 1;
/// Most tabs a saved session keeps: a sanity cap on a damaged or hand-edited file.
pub const MAX_TABS: usize = 500;
/// Most closed tabs kept for Ctrl+Shift+T (plan, PR 4).
pub const MAX_CLOSED: usize = 25;
/// The longest address kept (the engine's own limit, `fb_web::url::TARGET_MAX`).
pub const URL_MAX: usize = 2048;
/// The longest title kept, in characters.
pub const TITLE_MAX: usize = 512;
/// The largest page icon (PNG bytes) kept with a saved tab. A larger one is not saved (the tab's colour still is).
pub const ICON_MAX: usize = 12 * 1024;

/// The colour a tab's row takes from its site, as the last run knew it (look round W3). It lives inside the tab's
/// entry in `session.json`, so it goes with the session data and nowhere else.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SavedTint {
    Colour(u8, u8, u8),
    /// An icon of greys, black or white: the row takes the theme's own ink.
    Neutral,
}

impl SavedTint {
    fn to_word(self) -> String {
        match self {
            Self::Colour(r, g, b) => format!("#{r:02x}{g:02x}{b:02x}"),
            Self::Neutral => "neutral".to_string(),
        }
    }

    fn from_word(w: &str) -> Option<Self> {
        if w == "neutral" {
            return Some(Self::Neutral);
        }
        let h = w.strip_prefix('#')?;
        if h.len() != 6 || !h.is_ascii() {
            return None;
        }
        let n = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).ok();
        Some(Self::Colour(n(0)?, n(2)?, n(4)?))
    }
}

/// One saved tab.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SavedTab {
    pub url: String,
    pub title: String,
    pub pinned: bool,
    /// The person said "keep awake" for it: it never sleeps (spec section 10.1). Written only when set, so a file
    /// without it is still version 1.
    pub awake: bool,
    /// The page's icon (PNG, at most [`ICON_MAX`] bytes) and the colour its site gave the row, so a sleeping tab
    /// that comes back with the session has both at once. Only open tabs carry them (never the closed list).
    pub icon: Option<Vec<u8>>,
    /// The address the icon was read on (its own origin; empty in a file from before it was saved, and then the tab's
    /// own address stands in for it).
    pub icon_url: String,
    pub tint: Option<SavedTint>,
}

/// A closed tab: what it was and where it stood when it closed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ClosedTab {
    pub tab: SavedTab,
    pub index: usize,
}

/// The whole saved session.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Session {
    /// In sidebar order, pinned tabs first.
    pub tabs: Vec<SavedTab>,
    /// The place of the tab in front in `tabs` (0 when `tabs` is empty).
    pub active: usize,
    pub sidebar: SidebarMode,
    /// Oldest first: Ctrl+Shift+T takes the last one.
    pub closed: Vec<ClosedTab>,
    /// The split views, each tab named by its place in `tabs`.
    pub splits: Vec<Node<usize>>,
}

/// A session read from a file, and the version the file had.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Loaded {
    pub session: Session,
    pub version: u64,
}

/// An address a saved tab may hold: not empty, at most [`URL_MAX`] characters, no space or control
/// character.
fn saved_url(v: Option<&Value>) -> Option<String> {
    let s = v?.as_str()?.trim();
    let ok = !s.is_empty()
        && s.chars().count() <= URL_MAX
        && !s.chars().any(|c| c.is_control() || c.is_whitespace());
    ok.then(|| s.to_string())
}

/// A title as kept: control characters out, at most [`TITLE_MAX`] characters.
pub fn clean_title(t: &str) -> String {
    t.chars()
        .filter(|c| !c.is_control())
        .take(TITLE_MAX)
        .collect()
}

const PNG_MAGIC: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];

/// One tab entry: a plain address (version 0) or an object with `url`, `title` and `pinned`.
fn parse_tab(v: &Value) -> Option<SavedTab> {
    match v {
        Value::String(_) => Some(SavedTab {
            url: saved_url(Some(v))?,
            ..SavedTab::default()
        }),
        Value::Object(o) => {
            let mut tab = SavedTab {
                url: saved_url(o.get("url"))?,
                title: o
                    .get("title")
                    .and_then(Value::as_str)
                    .map(clean_title)
                    .unwrap_or_default(),
                pinned: o.get("pinned").and_then(Value::as_bool) == Some(true),
                awake: o.get("awake").and_then(Value::as_bool) == Some(true),
                icon: o
                    .get("icon")
                    .and_then(Value::as_str)
                    .filter(|t| t.len() <= ICON_MAX * 4 / 3 + 8)
                    .and_then(|t| base64::engine::general_purpose::STANDARD.decode(t).ok())
                    .filter(|b| !b.is_empty() && b.len() <= ICON_MAX && b.starts_with(&PNG_MAGIC)),
                icon_url: saved_url(o.get("icon_url")).unwrap_or_default(),
                tint: o
                    .get("tint")
                    .and_then(Value::as_str)
                    .and_then(SavedTint::from_word),
            };
            // An icon and its colour (when a file has an icon) are kept only with their own http(s) address (a file from before the
            // address was saved may have misfiled them under another site). The shell checks the site.
            let web = tab.icon_url.starts_with("https://") || tab.icon_url.starts_with("http://");
            if !web {
                tab.icon_url = String::new();
                if o.contains_key("icon") {
                    tab.icon = None;
                    tab.tint = None;
                }
            }
            Some(tab)
        }
        _ => None,
    }
}

fn parse_closed(v: &Value) -> Option<ClosedTab> {
    // The closed list never keeps an icon or a colour (they belong to open tabs only).
    let tab = SavedTab {
        icon: None,
        tint: None,
        ..parse_tab(v)?
    };
    let index = v
        .get("index")
        .and_then(Value::as_u64)
        .and_then(|n| usize::try_from(n).ok())
        .unwrap_or(usize::MAX);
    Some(ClosedTab { tab, index })
}

/// Reads `session.json`'s text. A blank text is an empty session. The error says why a file whose top level
/// is not shaped right cannot be used.
pub fn parse_session(raw: &str) -> Result<Loaded, String> {
    let raw = raw.trim_start_matches('\u{feff}');
    if raw.trim().is_empty() {
        return Ok(Loaded {
            session: Session::default(),
            version: SESSION_VERSION,
        });
    }
    let v: Value = serde_json::from_str(raw).map_err(|e| format!("not JSON: {e}"))?;
    let Value::Object(o) = v else {
        return Err("the top level is not an object".into());
    };
    let version = match o.get("version") {
        None => 0,
        Some(n) => n.as_u64().ok_or("the version is not a number")?,
    };
    let session = match version {
        0 => migrate_v0(&o)?,
        // Version 1, and any newer one: a newer build may add keys, never change these (read what is known).
        _ => read_v1(&o)?,
    };
    Ok(Loaded { session, version })
}

/// The tabs as kept, the place of the tab in front, and where in the file each kept tab stood.
type ReadTabs = (Vec<SavedTab>, usize, Vec<usize>);

/// The tab list and the place of the tab in front: bad entries dropped, pinned tabs first, at most
/// [`MAX_TABS`] (the tab in front is kept through the cut). The tab in front follows its tab through the
/// moves; when it was dropped, the first tab is.
fn read_tabs(o: &Map<String, Value>) -> Result<ReadTabs, String> {
    let list = match o.get("tabs") {
        None | Some(Value::Null) => return Ok((Vec::new(), 0, Vec::new())),
        Some(Value::Array(a)) => a,
        Some(_) => return Err("`tabs` is not a list".into()),
    };
    let want = o
        .get("active")
        .and_then(Value::as_u64)
        .and_then(|n| usize::try_from(n).ok());
    // (place in the file, tab), kept in file order inside each group.
    let good: Vec<(usize, SavedTab)> = list
        .iter()
        .enumerate()
        .filter_map(|(i, v)| parse_tab(v).map(|t| (i, t)))
        .collect();
    let (pinned, rest): (Vec<_>, Vec<_>) = good.into_iter().partition(|(_, t)| t.pinned);
    let mut ordered: Vec<(usize, SavedTab)> = pinned.into_iter().chain(rest).collect();
    // The tab in front past the cut takes the last kept place, so the cut never costs it (the tabs before
    // it are all kept, so pinned tabs stay first).
    if let Some(at) = want.and_then(|w| ordered.iter().position(|(i, _)| *i == w))
        && at >= MAX_TABS
    {
        let front = ordered.remove(at);
        ordered.insert(MAX_TABS - 1, front);
    }
    ordered.truncate(MAX_TABS);
    let active = want
        .and_then(|w| ordered.iter().position(|(i, _)| *i == w))
        .unwrap_or(0);
    let (places, tabs): (Vec<usize>, Vec<SavedTab>) = ordered.into_iter().unzip();
    Ok((tabs, active, places))
}

/// One node of a saved split, its leaves still the file's places. None: not shaped right (or nested deeper than
/// a split can be); the node is left out alone.
fn split_node(v: &Value, depth: usize) -> Option<Node<usize>> {
    let o = v.as_object()?;
    if let Some(tab) = o.get("tab") {
        return usize::try_from(tab.as_u64()?).ok().map(Node::Pane);
    }
    let axis = match o.get("axis")?.as_str()? {
        "row" => Axis::Row,
        "column" => Axis::Column,
        _ => return None,
    };
    let panes = o.get("panes")?.as_array()?;
    if depth >= MAX_PANES || panes.len() > MAX_PANES {
        return None;
    }
    let equal = WHOLE / (panes.len() as u32).max(1);
    let parts = panes
        .iter()
        .filter_map(|p| {
            let size = p
                .get("size")
                .and_then(Value::as_u64)
                .filter(|&n| n > 0)
                .map_or(equal, |n| n.min(u64::from(WHOLE)) as u32);
            split_node(p, depth + 1).map(|node| Part { size, node })
        })
        .collect();
    Some(Node::Branch { axis, parts })
}

/// The saved splits over the tabs as kept (`places[i]` is where tab `i` stood in the file). A pane whose tab was
/// dropped, is pinned, or is in an earlier pane is left out and its neighbours fill the space; a split left with
/// one tab, or with more than [`MAX_PANES`], is dropped. Tabs that do not stand next to each other are kept: the
/// app brings them together ([`crate::model::TabModel::adopt_split`]).
fn read_splits(o: &Map<String, Value>, tabs: &[SavedTab], places: &[usize]) -> Vec<Node<usize>> {
    let Some(list) = o.get("splits").and_then(Value::as_array) else {
        return Vec::new();
    };
    let at: BTreeMap<usize, usize> = places.iter().enumerate().map(|(i, &p)| (p, i)).collect();
    let mut used: BTreeSet<usize> = BTreeSet::new();
    let mut splits = Vec::new();
    for raw in list.iter().filter_map(|v| split_node(v, 0)) {
        if raw.leaves().len() > MAX_PANES {
            continue;
        }
        let mut here = BTreeSet::new();
        let kept = raw.filter_map(&mut |place: &usize| {
            let i = *at.get(place)?;
            (!tabs[i].pinned && !used.contains(&i) && here.insert(i)).then_some(i)
        });
        if let Some(tree @ Node::Branch { .. }) = kept {
            used.append(&mut here);
            splits.push(tree);
        }
    }
    splits
}

/// A split's node as written.
fn split_json(n: &Node<usize>) -> Value {
    match n {
        Node::Pane(tab) => json!({"tab": tab}),
        Node::Branch { axis, parts } => {
            let panes: Vec<Value> = parts
                .iter()
                .map(|p| {
                    let mut v = split_json(&p.node);
                    v["size"] = json!(p.size);
                    v
                })
                .collect();
            let axis = match axis {
                Axis::Row => "row",
                Axis::Column => "column",
            };
            json!({"axis": axis, "panes": panes})
        }
    }
}

/// Version 0: the tabs and the tab in front only.
fn migrate_v0(o: &Map<String, Value>) -> Result<Session, String> {
    let (tabs, active, _) = read_tabs(o)?;
    Ok(Session {
        tabs,
        active,
        ..Session::default()
    })
}

fn read_v1(o: &Map<String, Value>) -> Result<Session, String> {
    let (tabs, active, places) = read_tabs(o)?;
    let splits = read_splits(o, &tabs, &places);
    let sidebar = match o.get("sidebar").and_then(Value::as_str) {
        Some("collapsed") => SidebarMode::Collapsed,
        _ => SidebarMode::Expanded,
    };
    let mut closed: Vec<ClosedTab> = o
        .get("closed")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(parse_closed).collect())
        .unwrap_or_default();
    if closed.len() > MAX_CLOSED {
        closed.drain(..closed.len() - MAX_CLOSED);
    }
    Ok(Session {
        tabs,
        active,
        sidebar,
        closed,
        splits,
    })
}

fn tab_json(t: &SavedTab) -> Value {
    let mut v = json!({"url": t.url, "title": t.title, "pinned": t.pinned});
    if t.awake {
        v["awake"] = json!(true);
    }
    v
}

/// An open tab's entry: the same, with its icon and colour when it has them.
fn open_tab_json(t: &SavedTab) -> Value {
    let mut v = tab_json(t);
    if let Some(icon) = t.icon.as_ref().filter(|b| b.len() <= ICON_MAX) {
        v["icon"] = json!(base64::engine::general_purpose::STANDARD.encode(icon));
        if !t.icon_url.is_empty() {
            v["icon_url"] = json!(t.icon_url);
        }
    }
    if let Some(tint) = t.tint {
        v["tint"] = json!(tint.to_word());
    }
    v
}

/// The text of `session.json` for `s` (always the newest layout).
pub fn session_json(s: &Session) -> String {
    let closed: Vec<Value> = s
        .closed
        .iter()
        .map(|c| {
            let mut v = tab_json(&c.tab);
            v["index"] = json!(c.index);
            v
        })
        .collect();
    let mut v = json!({
        "version": SESSION_VERSION,
        "tabs": s.tabs.iter().map(open_tab_json).collect::<Vec<_>>(),
        "active": s.active,
        "sidebar": s.sidebar.word(),
        "closed": closed,
    });
    if !s.splits.is_empty() {
        v["splits"] = s.splits.iter().map(split_json).collect();
    }
    v.to_string()
}

/// Adds a closed tab to the list, keeping the newest [`MAX_CLOSED`].
pub fn push_closed(list: &mut Vec<ClosedTab>, c: ClosedTab) {
    list.push(c);
    if list.len() > MAX_CLOSED {
        list.drain(..list.len() - MAX_CLOSED);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tab(url: &str, title: &str, pinned: bool) -> SavedTab {
        SavedTab {
            url: url.into(),
            title: title.into(),
            pinned,
            ..SavedTab::default()
        }
    }

    fn sample() -> Session {
        Session {
            tabs: vec![
                tab("https://p.example/", "Pinned", true),
                tab("http://127.0.0.1:9/a", "A \"quoted\" title", false),
                tab("about:blank", "", false),
            ],
            active: 1,
            sidebar: SidebarMode::Collapsed,
            closed: vec![ClosedTab {
                tab: tab("https://c.example/", "C", false),
                index: 2,
            }],
            splits: Vec::new(),
        }
    }

    #[test]
    fn a_session_round_trips() {
        let s = sample();
        let text = session_json(&s);
        let back = parse_session(&text).unwrap();
        assert_eq!(back.version, SESSION_VERSION);
        assert_eq!(back.session, s);
        // The empty session too.
        let empty = Session::default();
        assert_eq!(parse_session(&session_json(&empty)).unwrap().session, empty);
    }

    fn png(n: usize) -> Vec<u8> {
        let mut b = PNG_MAGIC.to_vec();
        b.resize(n, 7);
        b
    }

    #[test]
    fn an_open_tab_keeps_its_icon_and_colour_and_a_closed_one_does_not() {
        let mut s = sample();
        s.tabs[1].icon = Some(png(300));
        s.tabs[1].icon_url = "https://b.example/fav.png".into();
        s.tabs[1].tint = Some(SavedTint::Colour(0xe5, 0x39, 0x35));
        s.tabs[0].icon = Some(png(20));
        s.tabs[0].icon_url = "https://a.example/fav.png".into();
        s.tabs[0].tint = Some(SavedTint::Neutral);
        s.closed[0].tab.icon = Some(png(40));
        s.closed[0].tab.tint = Some(SavedTint::Neutral);
        let back = parse_session(&session_json(&s)).unwrap().session;
        assert_eq!(back.tabs, s.tabs);
        assert_eq!(back.closed[0].tab.icon, None);
        assert_eq!(back.closed[0].tab.tint, None);
    }

    #[test]
    fn an_icon_keeps_its_own_address_and_an_old_file_loads_without_it() {
        let mut s = sample();
        s.tabs[1].icon = Some(png(300));
        s.tabs[1].icon_url = "https://cdn.example/fav.png".into();
        let back = parse_session(&session_json(&s)).unwrap().session;
        assert_eq!(back.tabs[1].icon_url, "https://cdn.example/fav.png");
        assert_eq!(back.tabs[1].icon, Some(png(300)));
        // a file from before the field: the icon loads, the address is empty
        let old = r#"{"version":1,"tabs":[{"url":"https://a.example/","icon":"iVBORw0KGgoAAAA=","tint":"neutral"}]}"#;
        let back = parse_session(old).unwrap().session;
        assert_eq!(back.tabs[0].icon, None);
        assert_eq!(back.tabs[0].tint, None);
        assert_eq!(back.tabs[0].icon_url, "");
        // an icon address that is not http(s) is no address either
        let odd = r#"{"version":1,"tabs":[{"url":"https://a.example/","icon":"iVBORw0KGgoAAAA=","icon_url":"file:///c:/x.png","tint":"neutral"}]}"#;
        let back = parse_session(odd).unwrap().session;
        assert_eq!((back.tabs[0].icon.clone(), back.tabs[0].tint), (None, None));
    }

    #[test]
    fn an_icon_over_the_cap_or_not_a_png_is_not_kept() {
        let mut s = sample();
        s.tabs[1].icon = Some(png(ICON_MAX + 1));
        s.tabs[1].tint = Some(SavedTint::Neutral);
        let text = session_json(&s);
        assert!(!text.contains("\"icon\""));
        let back = parse_session(&text).unwrap().session;
        assert_eq!(back.tabs[1].icon, None);
        assert_eq!(back.tabs[1].tint, Some(SavedTint::Neutral));
        // A hand-made file: bad base64, not a PNG, a bad colour word.
        let raw = r##"{"version":1,"tabs":[{"url":"https://a/","icon":"!!","tint":"#12"},
            {"url":"https://b/","icon":"AAAA","tint":"#zzzzzz"}]}"##;
        let t = parse_session(raw).unwrap().session.tabs;
        assert_eq!((t[0].icon.clone(), t[0].tint), (None, None));
        assert_eq!((t[1].icon.clone(), t[1].tint), (None, None));
    }

    #[test]
    fn blank_text_is_an_empty_session() {
        for raw in ["", "  \n", "\u{feff}"] {
            assert_eq!(parse_session(raw).unwrap().session, Session::default());
        }
    }

    #[test]
    fn a_broken_top_level_says_why() {
        for raw in [
            "not json",
            "[1,2]",
            "null",
            "\"text\"",
            r#"{"version":"one"}"#,
            r#"{"version":1,"tabs":{"url":"x"}}"#,
        ] {
            assert!(parse_session(raw).is_err(), "raw: {raw}");
        }
    }

    #[test]
    fn version_zero_is_migrated() {
        let raw = r#"{"tabs":["https://a.example/",{"url":"https://b.example/"},"  "],"active":1}"#;
        let l = parse_session(raw).unwrap();
        assert_eq!(l.version, 0);
        assert_eq!(
            l.session,
            Session {
                tabs: vec![
                    tab("https://a.example/", "", false),
                    tab("https://b.example/", "", false)
                ],
                active: 1,
                sidebar: SidebarMode::Expanded,
                closed: Vec::new(),
                splits: Vec::new(),
            }
        );
        // Written again, it is the newest layout.
        assert!(session_json(&l.session).starts_with("{\"version\":1,"));
    }

    #[test]
    fn a_newer_version_is_read_for_what_is_known() {
        let raw =
            r#"{"version":7,"tabs":[{"url":"https://a/","title":"A","extra":1}],"future":true}"#;
        let l = parse_session(raw).unwrap();
        assert_eq!(l.version, 7);
        assert_eq!(l.session.tabs, vec![tab("https://a/", "A", false)]);
    }

    #[test]
    fn bad_tabs_are_dropped_alone_and_the_front_follows_its_tab() {
        let long = "x".repeat(URL_MAX + 1);
        let raw = format!(
            r#"{{"version":1,"tabs":[{{"url":"{long}"}},7,{{"title":"no url"}},{{"url":"https://a/"}},{{"url":"https://b/ c"}},{{"url":"https://c/"}}],"active":5}}"#
        );
        let s = parse_session(&raw).unwrap().session;
        assert_eq!(
            s.tabs,
            vec![tab("https://a/", "", false), tab("https://c/", "", false)]
        );
        assert_eq!(s.active, 1);
        // A front tab that was dropped, or a place past the end: the first tab.
        let s = parse_session(r#"{"version":1,"tabs":["https://a/",5],"active":1}"#)
            .unwrap()
            .session;
        assert_eq!(s.active, 0);
        let s = parse_session(r#"{"version":1,"tabs":["https://a/"],"active":99}"#)
            .unwrap()
            .session;
        assert_eq!(s.active, 0);
    }

    #[test]
    fn pinned_tabs_come_first_and_the_front_follows() {
        let raw = r#"{"version":1,"tabs":[{"url":"https://a/"},{"url":"https://p/","pinned":true},{"url":"https://b/"}],"active":2}"#;
        let s = parse_session(raw).unwrap().session;
        let urls: Vec<&str> = s.tabs.iter().map(|t| t.url.as_str()).collect();
        assert_eq!(urls, ["https://p/", "https://a/", "https://b/"]);
        assert_eq!(s.active, 2);
    }

    #[test]
    fn titles_are_cleaned_and_cut() {
        let t = format!("a\u{7}b{}", "y".repeat(TITLE_MAX * 2));
        let raw = json!({"version": 1, "tabs": [{"url": "https://a/", "title": t}]}).to_string();
        let s = parse_session(&raw).unwrap().session;
        assert_eq!(s.tabs[0].title.chars().count(), TITLE_MAX);
        assert!(s.tabs[0].title.starts_with("ab"));
    }

    #[test]
    fn the_lists_are_capped() {
        let tabs: Vec<Value> = (0..MAX_TABS + 20)
            .map(|i| json!(format!("https://t{i}/")))
            .collect();
        let closed: Vec<Value> = (0..MAX_CLOSED + 5)
            .map(|i| json!({"url": format!("https://c{i}/"), "index": i}))
            .collect();
        let raw = json!({"version": 1, "tabs": tabs, "active": MAX_TABS + 3, "closed": closed})
            .to_string();
        let s = parse_session(&raw).unwrap().session;
        assert_eq!(s.tabs.len(), MAX_TABS);
        // The tab in front survives the cut, in the last kept place.
        assert_eq!(s.active, MAX_TABS - 1);
        assert_eq!(
            s.tabs[MAX_TABS - 1].url,
            format!("https://t{}/", MAX_TABS + 3)
        );
        assert_eq!(
            s.tabs[MAX_TABS - 2].url,
            format!("https://t{}/", MAX_TABS - 2)
        );
        assert_eq!(s.closed.len(), MAX_CLOSED);
        // The newest closed tabs are the ones kept.
        assert_eq!(
            s.closed.last().unwrap().tab.url,
            format!("https://c{}/", MAX_CLOSED + 4)
        );
        assert_eq!(s.closed[0].tab.url, "https://c5/");
    }

    #[test]
    fn a_closed_tab_without_an_index_goes_to_the_end() {
        let raw = r#"{"version":1,"closed":[{"url":"https://c/"},{"nope":1}]}"#;
        let s = parse_session(raw).unwrap().session;
        assert_eq!(s.closed.len(), 1);
        assert_eq!(s.closed[0].index, usize::MAX);
    }

    #[test]
    fn push_closed_keeps_the_newest() {
        let mut list = Vec::new();
        for i in 0..MAX_CLOSED + 3 {
            push_closed(
                &mut list,
                ClosedTab {
                    tab: tab(&format!("https://{i}/"), "", false),
                    index: i,
                },
            );
        }
        assert_eq!(list.len(), MAX_CLOSED);
        assert_eq!(list[0].index, 3);
        assert_eq!(list.last().unwrap().index, MAX_CLOSED + 2);
    }

    #[test]
    fn keep_awake_is_saved_only_when_set_and_read_back() {
        let mut s = sample();
        s.tabs[1].awake = true;
        let text = session_json(&s);
        assert_eq!(text.matches("\"awake\"").count(), 1);
        assert_eq!(parse_session(&text).unwrap().session, s);
        // A file from before (no `awake`) reads as awake off.
        let old =
            r#"{"version":1,"tabs":[{"url":"https://a/","title":"A","pinned":true}],"active":0}"#;
        assert!(!parse_session(old).unwrap().session.tabs[0].awake);
    }

    // ---- splits ----

    fn pane(tab: usize) -> Node<usize> {
        Node::Pane(tab)
    }

    fn branch(axis: Axis, parts: Vec<(u32, Node<usize>)>) -> Node<usize> {
        Node::Branch {
            axis,
            parts: parts
                .into_iter()
                .map(|(size, node)| Part { size, node })
                .collect(),
        }
    }

    fn half(a: usize, b: usize) -> Node<usize> {
        branch(Axis::Row, vec![(500_000, pane(a)), (500_000, pane(b))])
    }

    /// The splits read from a file of `n` plain tabs with `splits` as given.
    fn splits_of(n: usize, splits: &str) -> Vec<Node<usize>> {
        let tabs: Vec<Value> = (0..n).map(|i| json!(format!("https://t{i}/"))).collect();
        let tabs = Value::from(tabs);
        let raw = format!(r#"{{"version":1,"tabs":{tabs},"splits":{splits}}}"#);
        let l = parse_session(&raw).unwrap();
        assert_eq!(l.session.tabs.len(), n, "a bad split costs no tab");
        for s in &l.session.splits {
            crate::split::assert_in_form(s);
        }
        l.session.splits
    }

    /// A row of panes naming these places.
    fn row(tabs: &[u64]) -> Value {
        let panes: Vec<Value> = tabs.iter().map(|t| json!({"tab": t})).collect();
        json!({"axis": "row", "panes": panes})
    }

    #[test]
    fn splits_round_trip_and_without_them_the_key_is_left_out() {
        let mut s = sample();
        assert!(!session_json(&s).contains("splits"));
        s.tabs.push(tab("https://d.example/", "D", false));
        s.splits = vec![branch(
            Axis::Row,
            vec![
                (300_000, pane(1)),
                (
                    700_000,
                    branch(Axis::Column, vec![(1, pane(2)), (999_999, pane(3))]),
                ),
            ],
        )];
        let text = session_json(&s);
        assert!(text.contains("\"version\":1"));
        assert_eq!(parse_session(&text).unwrap().session, s);
    }

    #[test]
    fn a_split_follows_its_tabs_when_the_list_is_reordered_or_cut() {
        // The bad entry goes and the pinned tab moves to the front: places 0 and 3 are now 1 and 2.
        let raw = r#"{"version":1,"tabs":["https://a/",5,{"url":"https://p/","pinned":true},"https://b/"],
            "splits":[{"axis":"row","panes":[{"tab":0},{"tab":3}]}]}"#;
        assert_eq!(parse_session(raw).unwrap().session.splits, [half(1, 2)]);
        // A dropped or pinned tab leaves the split; its neighbours fill the space.
        let raw = r#"{"version":1,"tabs":["https://a/",5,{"url":"https://p/","pinned":true},"https://b/"],
            "splits":[{"axis":"row","panes":[{"tab":0},{"tab":1},{"tab":2},{"tab":3}]}]}"#;
        assert_eq!(parse_session(raw).unwrap().session.splits, [half(1, 2)]);
        // Past the cap: the tab is not kept, so its split is down to one and goes.
        let tabs: Vec<Value> = (0..MAX_TABS + 5)
            .map(|i| json!(format!("https://t{i}/")))
            .collect();
        let raw = json!({"version": 1, "tabs": tabs, "splits": [row(&[0, MAX_TABS as u64 + 1])]});
        let s = parse_session(&raw.to_string()).unwrap().session;
        assert!(s.splits.is_empty());
    }

    #[test]
    fn a_bad_split_is_left_out_and_never_costs_the_file() {
        for bad in [
            "7",
            "\"row\"",
            "null",
            "{}",
            "[]",
            "[7,null,{}]",
            r#"[{"tab":0}]"#,
            r#"[{"axis":"diagonal","panes":[{"tab":0},{"tab":1}]}]"#,
            r#"[{"axis":"row","panes":{"tab":0}}]"#,
            r#"[{"axis":"row","panes":[]}]"#,
            r#"[{"axis":"row","panes":[{"tab":0}]}]"#,
            r#"[{"axis":"row","panes":[{"tab":0},{"tab":0}]}]"#,
            r#"[{"axis":"row","panes":[{"tab":0},{"tab":99}]}]"#,
            r#"[{"axis":"row","panes":[{"tab":0},{"tab":-1}]}]"#,
            r#"[{"axis":"row","panes":[{"tab":0},{"tab":"1"}]}]"#,
        ] {
            assert!(splits_of(3, bad).is_empty(), "{bad}");
        }
        // More than four panes, flat or nested.
        assert!(splits_of(6, &json!([row(&[0, 1, 2, 3, 4])]).to_string()).is_empty());
        let nested = json!([{"axis": "column", "panes": [row(&[0, 1, 2]), row(&[3, 4])]}]);
        assert!(splits_of(6, &nested.to_string()).is_empty());
        // Far too deep.
        let mut deep = json!({"tab": 1});
        for _ in 0..50 {
            deep = json!({"axis": "row", "panes": [{"tab": 0}, deep]});
        }
        assert!(splits_of(3, &json!([deep]).to_string()).is_empty());
        // A tab is in one split only; a dropped split takes no tab with it.
        let many = json!([row(&[0, 9]), row(&[0, 1]), row(&[1, 2]), row(&[2, 3])]);
        assert_eq!(splits_of(4, &many.to_string()), [half(0, 1), half(2, 3)]);
        // A size that is missing, zero or not a number is an equal share; the sizes are scaled to the whole.
        for sizes in [
            r#"[{"axis":"row","panes":[{"tab":0},{"tab":1}]}]"#,
            r#"[{"axis":"row","panes":[{"tab":0,"size":0},{"tab":1,"size":"big"}]}]"#,
            r#"[{"axis":"row","panes":[{"tab":0,"size":7},{"tab":1,"size":7}]}]"#,
        ] {
            assert_eq!(splits_of(2, sizes), [half(0, 1)], "{sizes}");
        }
        let huge = r#"[{"axis":"row","panes":[{"tab":0,"size":18446744073709551615},{"tab":1,"size":1}]}]"#;
        assert_eq!(splits_of(2, huge).len(), 1);
        // A row inside a row is flattened.
        let same = json!([{"axis": "row", "panes": [row(&[0, 1]), {"tab": 2}]}]);
        assert_eq!(splits_of(3, &same.to_string())[0].leaves(), [&0, &1, &2]);
    }

    #[test]
    fn an_old_layout_has_no_splits() {
        let raw = r#"{"tabs":["https://a/","https://b/"],"splits":[{"axis":"row","panes":[{"tab":0},{"tab":1}]}]}"#;
        assert!(parse_session(raw).unwrap().session.splits.is_empty());
    }
}
