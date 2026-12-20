//! Site permissions (look pick 16A): what a page asked for (camera, microphone, location, clipboard), the answers
//! the person gave, and what the drawer and the sidebar's chip say about it. Pure: the shell feeds it the engine's
//! events and hands what it decides to the engine and the store.
//!
//! Rules (spec section 7, section 13): only the origin the engine names is asked about, and it is an http(s)
//! page's own; the answer is per origin and per kind; "Allow once" is never saved, "Allow always" and "Block" are
//! (`permissions` in `browser.db`); a request ends with its tab or with a move to another origin; nothing is
//! allowed before the saved answers are read.

use std::collections::HashMap;

use fb_store::{PermissionRow, Read, Write};
use fb_web::PermissionKind;

use crate::library::StoreOp;

/// The store read's token.
pub const PERMISSIONS_TOKEN: u64 = u64::MAX - 1;

/// What the person picked in the drawer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Once,
    Always,
    Block,
}

impl Choice {
    /// From the drawer's button number (0 once, 1 always, 2 block).
    pub fn from_index(i: i32) -> Option<Self> {
        match i {
            0 => Some(Self::Once),
            1 => Some(Self::Always),
            2 => Some(Self::Block),
            _ => None,
        }
    }
}

/// A question waiting for the person.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub id: u64,
    pub tab: String,
    pub kind: PermissionKind,
    pub origin: String,
}

/// What the drawer shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DrawerView {
    pub open: bool,
    /// The site (the origin without `https://`).
    pub site: String,
    /// Its first letter, for the mark.
    pub letter: String,
    /// "wants to use your camera." and so on.
    pub text: String,
    /// More questions wait behind this one.
    pub more: usize,
}

/// What the chip at the sidebar's foot shows. `tone`: 0 in use, 1 allowed, 2 blocked.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChipView {
    pub text: String,
    pub tone: i32,
    pub stop: bool,
    /// The device is open now (Windows' consent store says so): the dot gets its stepping ring.
    pub in_use: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Held {
    tab: String,
    origin: String,
    kind: PermissionKind,
}

/// The state of every tab's permissions.
#[derive(Default)]
pub struct Permissions {
    /// The saved answers: true always allow, false block.
    saved: HashMap<(String, PermissionKind), bool>,
    loaded: bool,
    pending: Vec<Request>,
    /// Allowed now, until the tab leaves the origin or closes.
    grants: Vec<Held>,
    /// Blocked by the person's pick, shown on the chip until the tab leaves the origin.
    blocks: Vec<Held>,
    /// Stopped by the person's Stop: asked about again only after the tab leaves the origin.
    stopped: Vec<Held>,
    ops: Vec<StoreOp>,
    answers: Vec<(u64, bool)>,
    /// What Windows says is open now (camera, microphone). Per process, not per tab: see `fb_win::capture_use`.
    open_now: (bool, bool),
}

/// The kind as the question's words: "use your camera".
fn verb(kind: PermissionKind) -> &'static str {
    match kind {
        PermissionKind::Camera => "use your camera",
        PermissionKind::Microphone => "use your microphone",
        PermissionKind::Location => "know where you are",
        PermissionKind::Clipboard => "read text you copied",
    }
}

fn name(kind: PermissionKind) -> &'static str {
    match kind {
        PermissionKind::Camera => "Camera",
        PermissionKind::Microphone => "Microphone",
        PermissionKind::Location => "Location",
        PermissionKind::Clipboard => "Clipboard",
    }
}

/// Camera and microphone can stay on: they get the "in use" sign and a Stop.
fn is_live(kind: PermissionKind) -> bool {
    matches!(kind, PermissionKind::Camera | PermissionKind::Microphone)
}

/// "Camera", "Camera and microphone" (the first word capital).
fn names(kinds: &[PermissionKind]) -> String {
    let mut ks = kinds.to_vec();
    ks.sort();
    ks.dedup();
    let words: Vec<&str> = ks.iter().map(|k| name(*k)).collect();
    match words.as_slice() {
        [] => String::new(),
        [a] => (*a).to_string(),
        [rest @ .., last] => format!("{} and {}", rest.join(", "), last.to_lowercase()),
    }
}

/// The chip's words while the device is open: short, so the line and Stop fit the narrowest sidebar ("Camera and mic";
/// one device keeps "Camera in use").
fn in_use_text(busy: &[PermissionKind]) -> String {
    let all = names(busy);
    if all.contains(" and ") {
        all.replace("microphone", "mic").replace(", ", " and ")
    } else {
        format!("{all} in use")
    }
}

impl Permissions {
    /// Asks the store for the saved answers.
    pub fn new() -> Self {
        let mut p = Self::default();
        p.ops.push(StoreOp::Read {
            token: PERMISSIONS_TOKEN,
            read: Read::Permissions,
        });
        p
    }

    /// The saved answers were read (or could not be: none are known, and every request asks).
    pub fn on_loaded(&mut self, rows: Option<Vec<PermissionRow>>) {
        self.loaded = true;
        for r in rows.unwrap_or_default() {
            if let Some(kind) = PermissionKind::from_word(&r.kind) {
                self.saved.insert((r.origin, kind), r.allow);
            }
        }
        // What came in the meantime is answered by what was saved.
        let waiting = std::mem::take(&mut self.pending);
        for r in waiting {
            self.request(&r.tab, r.id, r.kind, &r.origin);
        }
    }

    /// The engine holds a request of `tab`'s page for `origin`.
    pub fn request(&mut self, tab: &str, id: u64, kind: PermissionKind, origin: &str) {
        let held = Held {
            tab: tab.to_string(),
            origin: origin.to_string(),
            kind,
        };
        if self.stopped.contains(&held) {
            self.answers.push((id, false));
            return;
        }
        if self.loaded
            && let Some(allow) = self.saved.get(&(origin.to_string(), kind)).copied()
        {
            self.settle(held, id, allow, false);
            return;
        }
        self.pending.push(Request {
            id,
            tab: tab.to_string(),
            kind,
            origin: origin.to_string(),
        });
    }

    fn settle(&mut self, held: Held, id: u64, allow: bool, by_person: bool) {
        self.answers.push((id, allow));
        if allow {
            self.blocks.retain(|b| *b != held);
            if !self.grants.contains(&held) {
                self.grants.push(held);
            }
        } else if by_person && !self.blocks.contains(&held) {
            self.blocks.push(held);
        }
    }

    /// The person picked a button for the question `id`. Questions of the same origin and kind that wait behind it
    /// (another tab) are answered the same way when it is saved.
    pub fn choose(&mut self, id: u64, choice: Choice) {
        let Some(at) = self.pending.iter().position(|r| r.id == id) else {
            return;
        };
        let r = self.pending.remove(at);
        let held = Held {
            tab: r.tab.clone(),
            origin: r.origin.clone(),
            kind: r.kind,
        };
        let allow = choice != Choice::Block;
        self.settle(held, id, allow, true);
        if choice == Choice::Once {
            return;
        }
        self.saved.insert((r.origin.clone(), r.kind), allow);
        self.ops
            .push(StoreOp::Write(Write::PutPermission(PermissionRow {
                origin: r.origin.clone(),
                kind: r.kind.word().to_string(),
                allow,
            })));
        let same: Vec<Request> = self
            .pending
            .iter()
            .filter(|q| q.origin == r.origin && q.kind == r.kind)
            .cloned()
            .collect();
        self.pending
            .retain(|q| !(q.origin == r.origin && q.kind == r.kind));
        for q in same {
            let h = Held {
                tab: q.tab,
                origin: q.origin,
                kind: q.kind,
            };
            self.settle(h, q.id, allow, true);
        }
    }

    /// The question in front of the person for `tab` (the oldest).
    pub fn front_request(&self, tab: &str) -> Option<&Request> {
        self.pending.iter().find(|r| r.tab == tab)
    }

    /// Whether `tab` has a question waiting or a grant in use (it does not sleep).
    pub fn holds(&self, tab: &str) -> bool {
        self.pending.iter().any(|r| r.tab == tab) || self.grants.iter().any(|g| g.tab == tab)
    }

    /// The tab closed: its questions are gone (the engine denies what it held), and so are its grants.
    pub fn tab_closed(&mut self, tab: &str) {
        self.pending.retain(|r| r.tab != tab);
        self.grants.retain(|g| g.tab != tab);
        self.blocks.retain(|g| g.tab != tab);
        self.stopped.retain(|g| g.tab != tab);
    }

    /// The tab's page is now at `url` (a navigation began or ended). What belonged to another origin ends: a
    /// question about it is denied (never left on screen for a site the person left), a grant is dropped.
    /// `origin_of` is the address's origin (None: not an http(s) page).
    pub fn tab_moved(&mut self, tab: &str, origin: Option<&str>) {
        let same = |o: &str| origin == Some(o);
        let gone: Vec<u64> = self
            .pending
            .iter()
            .filter(|r| r.tab == tab && !same(&r.origin))
            .map(|r| r.id)
            .collect();
        for id in gone {
            self.pending.retain(|r| r.id != id);
            self.answers.push((id, false));
        }
        self.grants.retain(|g| g.tab != tab || same(&g.origin));
        self.blocks.retain(|g| g.tab != tab || same(&g.origin));
        self.stopped.retain(|g| g.tab != tab || same(&g.origin));
    }

    /// The person pressed Stop on the chip of `tab`: its camera and microphone grants end. The page is to be
    /// reloaded (the streams end with it) and is denied these kinds until it leaves the origin.
    pub fn stop(&mut self, tab: &str) -> bool {
        let (live, rest): (Vec<Held>, Vec<Held>) = std::mem::take(&mut self.grants)
            .into_iter()
            .partition(|g| g.tab == tab && is_live(g.kind));
        self.grants = rest;
        let any = !live.is_empty();
        self.stopped.extend(live);
        any
    }

    /// The drawer for `tab`.
    pub fn drawer(&self, tab: &str) -> DrawerView {
        let Some(r) = self.front_request(tab) else {
            return DrawerView::default();
        };
        let site = r
            .origin
            .strip_prefix("https://")
            .unwrap_or(&r.origin)
            .to_string();
        DrawerView {
            open: true,
            letter: site
                .chars()
                .next()
                .map(|c| c.to_uppercase().collect())
                .unwrap_or_default(),
            text: format!("wants to {}.", verb(r.kind)),
            more: self.pending.iter().filter(|q| q.tab == tab).count() - 1,
            site,
        }
    }

    /// The chip for `tab`.
    pub fn chip(&self, tab: &str) -> Option<ChipView> {
        let mine = |v: &[Held]| -> Vec<PermissionKind> {
            v.iter().filter(|h| h.tab == tab).map(|h| h.kind).collect()
        };
        let grants = mine(&self.grants);
        let live: Vec<PermissionKind> = grants.iter().copied().filter(|k| is_live(*k)).collect();
        let busy: Vec<PermissionKind> = live
            .iter()
            .copied()
            .filter(|k| self.is_open_now(*k))
            .collect();
        if !busy.is_empty() {
            return Some(ChipView {
                text: in_use_text(&busy),
                tone: 0,
                stop: true,
                in_use: true,
            });
        }
        if !live.is_empty() {
            return Some(ChipView {
                text: format!("{} allowed", names(&live)),
                tone: 1,
                stop: true,
                in_use: false,
            });
        }
        if !grants.is_empty() {
            return Some(ChipView {
                text: format!("{} allowed", names(&grants)),
                tone: 1,
                stop: false,
                in_use: false,
            });
        }
        let blocks = mine(&self.blocks);
        (!blocks.is_empty()).then(|| ChipView {
            text: format!("{} blocked", names(&blocks)),
            tone: 2,
            stop: false,
            in_use: false,
        })
    }

    /// Does any tab hold a camera or microphone grant? Only then is the consent store read (once a second).
    pub fn holds_live(&self) -> bool {
        self.grants.iter().any(|g| is_live(g.kind))
    }

    /// Windows' answer for the camera and the microphone; true when it changed.
    pub fn set_open_now(&mut self, camera: bool, microphone: bool) -> bool {
        let changed = self.open_now != (camera, microphone);
        self.open_now = (camera, microphone);
        changed
    }

    fn is_open_now(&self, kind: PermissionKind) -> bool {
        match kind {
            PermissionKind::Camera => self.open_now.0,
            PermissionKind::Microphone => self.open_now.1,
            _ => false,
        }
    }

    /// The answers to give the engine (taken).
    pub fn take_answers(&mut self) -> Vec<(u64, bool)> {
        std::mem::take(&mut self.answers)
    }

    /// What the store is to do (taken).
    pub fn take_ops(&mut self) -> Vec<StoreOp> {
        std::mem::take(&mut self.ops)
    }

    /// The saved answer for an origin and kind (the tests').
    #[cfg(test)]
    fn saved(&self, origin: &str, kind: PermissionKind) -> Option<bool> {
        self.saved.get(&(origin.to_string(), kind)).copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use PermissionKind::*;

    const A: &str = "https://meet.example";

    fn ready() -> Permissions {
        let mut p = Permissions::new();
        p.take_ops();
        p.on_loaded(Some(Vec::new()));
        p
    }

    #[test]
    fn it_asks_the_store_for_the_saved_answers_first() {
        let mut p = Permissions::new();
        assert_eq!(
            p.take_ops(),
            [StoreOp::Read {
                token: PERMISSIONS_TOKEN,
                read: Read::Permissions
            }]
        );
    }

    #[test]
    fn a_request_waits_for_the_person_and_nothing_is_allowed_before_the_answers_are_read() {
        let mut p = Permissions::new();
        p.request("t1", 1, Camera, A);
        assert!(p.take_answers().is_empty());
        assert!(p.drawer("t1").open);
        // The saved answer comes: it answers the waiting request.
        p.on_loaded(Some(vec![PermissionRow {
            origin: A.into(),
            kind: "camera".into(),
            allow: true,
        }]));
        assert_eq!(p.take_answers(), [(1, true)]);
        assert!(!p.drawer("t1").open);
        // A read that failed leaves every request to ask.
        let mut q = Permissions::new();
        q.on_loaded(None);
        q.request("t1", 2, Location, A);
        assert!(q.take_answers().is_empty() && q.drawer("t1").open);
    }

    #[test]
    fn allow_once_is_not_saved_and_asks_again() {
        let mut p = ready();
        p.request("t1", 1, Camera, A);
        p.choose(1, Choice::Once);
        assert_eq!(p.take_answers(), [(1, true)]);
        assert!(p.take_ops().is_empty());
        assert_eq!(p.saved(A, Camera), None);
        // Another visit asks again.
        p.tab_closed("t1");
        p.request("t2", 2, Camera, A);
        assert!(p.drawer("t2").open);
    }

    #[test]
    fn always_and_block_are_saved_per_origin_and_per_kind() {
        let mut p = ready();
        p.request("t1", 1, Camera, A);
        p.choose(1, Choice::Always);
        assert_eq!(
            p.take_ops(),
            [StoreOp::Write(Write::PutPermission(PermissionRow {
                origin: A.into(),
                kind: "camera".into(),
                allow: true
            }))]
        );
        p.take_answers();
        // The same origin and kind: answered at once, no drawer. Another kind and another origin: asked.
        p.request("t1", 2, Camera, A);
        assert_eq!(p.take_answers(), [(2, true)]);
        p.request("t1", 3, Microphone, A);
        p.request("t2", 4, Camera, "https://other.example");
        assert!(p.drawer("t1").open && p.drawer("t2").open);
        p.choose(3, Choice::Block);
        assert_eq!(p.take_answers(), [(3, false)]);
        p.request("t1", 5, Microphone, A);
        assert_eq!(p.take_answers(), [(5, false)]);
        assert_eq!(p.chip("t1").unwrap().tone, 1);
    }

    #[test]
    fn a_saved_choice_also_answers_the_same_question_in_another_tab() {
        let mut p = ready();
        p.request("t1", 1, Location, A);
        p.request("t2", 2, Location, A);
        p.choose(1, Choice::Block);
        assert_eq!(p.take_answers(), [(1, false), (2, false)]);
        assert!(!p.drawer("t2").open);
    }

    #[test]
    fn the_drawer_shows_the_tabs_own_oldest_question() {
        let mut p = ready();
        p.request("t1", 1, Camera, A);
        p.request("t1", 2, Microphone, A);
        p.request("t2", 3, Location, "http://b.example:8080");
        let d = p.drawer("t1");
        assert_eq!(d.site, "meet.example");
        assert_eq!(d.letter, "M");
        assert_eq!(d.text, "wants to use your camera.");
        assert_eq!(d.more, 1);
        assert_eq!(p.drawer("t2").site, "http://b.example:8080");
        assert!(!p.drawer("t3").open);
        p.choose(1, Choice::Once);
        assert_eq!(p.drawer("t1").text, "wants to use your microphone.");
    }

    #[test]
    fn a_closed_tab_or_a_move_to_another_origin_ends_its_questions_and_grants() {
        let mut p = ready();
        p.request("t1", 1, Camera, A);
        p.request("t2", 2, Camera, A);
        p.tab_closed("t1");
        assert!(!p.drawer("t1").open);
        // The page went to another site: its question is denied, never left for the old name.
        p.tab_moved("t2", Some("https://elsewhere.example"));
        assert_eq!(p.take_answers(), [(2, false)]);
        assert!(!p.drawer("t2").open);
        // The same origin keeps its grant; another drops it.
        p.request("t3", 3, Camera, A);
        p.choose(3, Choice::Once);
        p.tab_moved("t3", Some(A));
        assert!(p.chip("t3").is_some() && p.holds("t3"));
        p.tab_moved("t3", None);
        assert!(p.chip("t3").is_none() && !p.holds("t3"));
    }

    #[test]
    fn the_chip_says_in_use_allowed_or_blocked() {
        let mut p = ready();
        p.request("t1", 1, Camera, A);
        p.request("t1", 2, Microphone, A);
        p.request("t1", 3, Location, A);
        p.choose(1, Choice::Once);
        p.choose(2, Choice::Once);
        p.choose(3, Choice::Block);
        let c = p.chip("t1").unwrap();
        assert_eq!(
            (c.text.as_str(), c.tone, c.stop),
            ("Camera and microphone allowed", 1, true)
        );
        // Windows says the camera is open: the chip says in use, with the ring.
        assert!(p.holds_live());
        assert!(p.set_open_now(true, false));
        assert!(!p.set_open_now(true, false));
        let c = p.chip("t1").unwrap();
        assert_eq!(
            (c.text.as_str(), c.tone, c.in_use),
            ("Camera in use", 0, true)
        );
        // Both open: the words are short so the line and Stop fit the narrowest sidebar.
        assert!(p.set_open_now(true, true));
        let c = p.chip("t1").unwrap();
        assert_eq!((c.text.as_str(), c.tone), ("Camera and mic", 0));
        assert!(p.set_open_now(true, false));
        // The device is open but this tab holds no grant for it: nothing is claimed.
        assert!(p.set_open_now(false, false));
        assert!(p.chip("t2").is_none());
        // Stop ends the camera and microphone, and the page is denied them until it leaves.
        assert!(p.stop("t1"));
        assert_eq!(p.chip("t1").unwrap().text, "Location blocked");
        p.take_answers();
        p.request("t1", 4, Camera, A);
        assert_eq!(p.take_answers(), [(4, false)]);
        assert!(!p.stop("t1"));
        let mut q = ready();
        q.request("t1", 1, Clipboard, A);
        q.choose(1, Choice::Once);
        let c = q.chip("t1").unwrap();
        assert_eq!(
            (c.text.as_str(), c.tone, c.stop),
            ("Clipboard allowed", 1, false)
        );
    }
}
