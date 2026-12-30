//! Site permissions (look pick 16A): what a page asked for (camera, microphone, location, clipboard), the answers
//! the person gave, and what the drawer and the address field's icons say about it. Pure: the shell feeds it the engine's
//! events and hands what it decides to the engine and the store.
//!
//! Rules (spec section 7, section 13): only the origin the engine names is asked about, and it is an http(s)
//! page's own; the answer is per origin and per kind; "Allow once" is never saved, "Allow always" and "Block" are
//! (`permissions` in `browser.db`); a request ends with its tab or with a move to another origin; nothing is
//! allowed before the saved answers are read.

use std::collections::HashMap;

use fb_store::{PermissionRow, Read, Write};
use fb_web::PermissionKind;
use fb_win::private::is_private;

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
    /// A private page's: no answer of it is saved, so "Allow always" is not offered.
    pub once_only: bool,
}

/// How a kind of permission stands for the site in front (its icon in the address field).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Allowed,
    Blocked,
    /// Allowed, and the camera or microphone is open now (Windows' consent store says so).
    InUse,
}

/// One icon: a kind the site has a saved answer for, or that this tab was allowed or denied.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SiteItem {
    pub kind: PermissionKind,
    pub state: State,
    /// The saved answer (true always allow, false block); None: the site is asked next time.
    pub saved: Option<bool>,
    /// The tab holds a grant now: taking it away loads the page again.
    pub granted: bool,
}

impl SiteItem {
    /// The icon's tooltip and the menu's head: "Location allowed".
    pub fn label(&self) -> String {
        let word = match self.state {
            State::InUse => "in use",
            State::Blocked => "blocked",
            State::Allowed if self.saved.is_none() => "allowed for now",
            State::Allowed => "allowed",
        };
        format!("{} {word}", name(self.kind))
    }
}

/// What the person picked in an icon's menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Setting {
    Allow,
    Block,
    Ask,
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
    /// Blocked by the person's pick, shown in the address field until the tab leaves the origin.
    blocks: Vec<Held>,
    /// What the person set in an icon's menu in a private tab (None: it asks), for that tab until it leaves the origin.
    /// It goes before the saved answer.
    own: Vec<(Held, Option<bool>)>,
    /// Tabs whose page asked to share the screen, with its origin, until the tab leaves it or closes (the engine does not
    /// say when sharing ends).
    sharing: Vec<(String, Option<String>)>,
    ops: Vec<StoreOp>,
    answers: Vec<(u64, bool)>,
    /// How many questions were settled, and how the last one was (the e2e reads it: what a page then gets also
    /// depends on the PC, Windows' location may be off).
    settled: (u32, Option<(PermissionKind, bool)>),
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

/// Camera and microphone can stay on: they get the "in use" sign.
fn is_live(kind: PermissionKind) -> bool {
    matches!(kind, PermissionKind::Camera | PermissionKind::Microphone)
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
        if self.loaded
            && let Some(allow) = self.answer_of(&held)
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

    /// What a request of `held` gets with no question (None: the person is asked). A private page is let in by the person
    /// alone: a saved Allow asks again. A saved Block holds, and what was said in the tab holds for the tab.
    fn answer_of(&self, held: &Held) -> Option<bool> {
        let saved = (self.saved).get(&(held.origin.clone(), held.kind)).copied();
        if !is_private(&held.tab) {
            return saved;
        }
        if let Some((_, own)) = self.own.iter().find(|(h, _)| h == held) {
            return *own;
        }
        if self.blocks.contains(held) {
            return Some(false);
        }
        saved.filter(|allow| !allow)
    }

    fn settle(&mut self, held: Held, id: u64, allow: bool, by_person: bool) {
        self.answers.push((id, allow));
        self.settled = (self.settled.0.wrapping_add(1), Some((held.kind, allow)));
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
        self.own.retain(|(h, _)| *h != held);
        self.settle(held, id, allow, true);
        // Nothing said in a private window is saved, nor answers for another tab.
        if choice == Choice::Once || is_private(&r.tab) {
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
            .filter(|q| q.origin == r.origin && q.kind == r.kind && !is_private(&q.tab))
            .cloned()
            .collect();
        self.pending
            .retain(|q| !(q.origin == r.origin && q.kind == r.kind) || is_private(&q.tab));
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
        self.own.retain(|(g, _)| g.tab != tab);
        self.sharing.retain(|(t, _)| t != tab);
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
        self.own.retain(|(g, _)| g.tab != tab || same(&g.origin));
        self.sharing
            .retain(|(t, o)| t != tab || (origin.is_some() && o.as_deref() == origin));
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
            once_only: is_private(tab),
            site,
        }
    }

    /// The icons for `tab`'s page at `origin`, in the kinds' order.
    pub fn site(&self, tab: &str, origin: &str) -> Vec<SiteItem> {
        use PermissionKind::*;
        let has = |v: &[Held], kind| {
            v.iter()
                .any(|h| h.tab == tab && h.origin == origin && h.kind == kind)
        };
        [Camera, Microphone, Location, Clipboard]
            .into_iter()
            .filter_map(|kind| {
                let saved = self.answer_of(&Held {
                    tab: tab.to_string(),
                    origin: origin.to_string(),
                    kind,
                });
                let granted = has(&self.grants, kind);
                let state = if granted && self.is_open_now(kind) {
                    State::InUse
                } else if granted {
                    State::Allowed
                } else if has(&self.blocks, kind) {
                    State::Blocked
                } else if saved? {
                    State::Allowed
                } else {
                    State::Blocked
                };
                Some(SiteItem {
                    kind,
                    state,
                    saved,
                    granted,
                })
            })
            .collect()
    }

    /// The person's pick in an icon's menu, for `origin` in every tab: saved (or forgotten), and the questions of it
    /// that wait are answered. Gives the tabs whose page holds a grant that was taken away: they are to be loaded
    /// again (the engine keeps what it gave until then, and a camera's stream goes on).
    pub fn set(&mut self, origin: &str, kind: PermissionKind, setting: Setting) -> Vec<String> {
        let of = |h: &Held| h.origin == origin && h.kind == kind && !is_private(&h.tab);
        let key = (origin.to_string(), kind);
        let allow = match setting {
            Setting::Allow => Some(true),
            Setting::Block => Some(false),
            Setting::Ask => None,
        };
        match allow {
            Some(allow) => {
                self.saved.insert(key, allow);
                self.ops
                    .push(StoreOp::Write(Write::PutPermission(PermissionRow {
                        origin: origin.to_string(),
                        kind: kind.word().to_string(),
                        allow,
                    })));
            }
            None => {
                self.saved.remove(&key);
                self.ops.push(StoreOp::Write(Write::RemovePermission {
                    origin: origin.to_string(),
                    kind: kind.word().to_string(),
                }));
            }
        }
        let mut reload = Vec::new();
        if allow != Some(true) {
            for g in self.grants.iter().filter(|g| of(g)) {
                if !reload.contains(&g.tab) {
                    reload.push(g.tab.clone());
                }
            }
            self.grants.retain(|g| !of(g));
        }
        self.blocks.retain(|g| !of(g));
        if let Some(allow) = allow {
            let (waiting, rest): (Vec<Request>, Vec<Request>) = std::mem::take(&mut self.pending)
                .into_iter()
                .partition(|q| q.origin == origin && q.kind == kind && !is_private(&q.tab));
            self.pending = rest;
            for q in waiting {
                let held = Held {
                    tab: q.tab,
                    origin: q.origin,
                    kind: q.kind,
                };
                self.settle(held, q.id, allow, false);
            }
        }
        reload
    }

    /// The person's pick in an icon's menu of a private tab: for that tab alone, and nothing is saved. True: it held a
    /// grant that was taken away, so its page is to be loaded again.
    pub fn set_in_tab(
        &mut self,
        tab: &str,
        origin: &str,
        kind: PermissionKind,
        setting: Setting,
    ) -> bool {
        let held = Held {
            tab: tab.to_string(),
            origin: origin.to_string(),
            kind,
        };
        let allow = match setting {
            Setting::Allow => Some(true),
            Setting::Block => Some(false),
            Setting::Ask => None,
        };
        self.own.retain(|(h, _)| *h != held);
        self.own.push((held.clone(), allow));
        self.blocks.retain(|b| *b != held);
        let lost = allow != Some(true) && self.grants.contains(&held);
        if lost {
            self.grants.retain(|g| *g != held);
        }
        if let Some(allow) = allow {
            let of = |q: &Request| q.tab == tab && q.origin == origin && q.kind == kind;
            let ids: Vec<u64> = (self.pending.iter())
                .filter(|q| of(q))
                .map(|q| q.id)
                .collect();
            self.pending.retain(|q| !of(q));
            for id in ids {
                self.settle(held.clone(), id, allow, false);
            }
        }
        lost
    }

    /// The site with these origins is forgotten: its saved answers and grants go, and a question of it is denied. What
    /// private tabs hold is theirs. The page of a tab in `later` is still there, and what it holds goes with it.
    pub fn forget(&mut self, origins: &[String], later: &[String]) {
        let of = |o: &String| origins.contains(o);
        let gone_from =
            |tab: &String, o: &String| of(o) && !is_private(tab) && !later.contains(tab);
        let gone: Vec<(String, PermissionKind)> =
            (self.saved.keys().filter(|(o, _)| of(o)).cloned()).collect();
        for key in gone {
            self.saved.remove(&key);
            self.ops.push(StoreOp::Write(Write::RemovePermission {
                origin: key.0,
                kind: key.1.word().to_string(),
            }));
        }
        let answers = &mut self.answers;
        self.pending.retain(|q| {
            let goes = gone_from(&q.tab, &q.origin);
            if goes {
                answers.push((q.id, false));
            }
            !goes
        });
        self.grants.retain(|g| !gone_from(&g.tab, &g.origin));
        self.blocks.retain(|g| !gone_from(&g.tab, &g.origin));
    }

    /// Does any tab hold a camera or microphone grant? Only then is the consent store read (once a second).
    pub fn holds_live(&self) -> bool {
        self.grants.iter().any(|g| is_live(g.kind))
    }

    /// The page of `tab`, at `origin`, asked to share the screen.
    pub fn shares(&mut self, tab: &str, origin: Option<String>) {
        self.sharing.retain(|(t, _)| t != tab);
        self.sharing.push((tab.to_string(), origin));
    }

    /// The page of `tab` is in a call, as far as can be known: it asked to share the screen, or it may use the camera or
    /// microphone and that one is open now.
    pub fn in_call(&self, tab: &str) -> bool {
        self.sharing.iter().any(|(t, _)| t == tab)
            || self
                .grants
                .iter()
                .any(|g| g.tab == tab && self.is_open_now(g.kind))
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

    /// How many questions were settled, and the last one's kind and answer.
    pub fn last_answer(&self) -> (u32, Option<(PermissionKind, bool)>) {
        self.settled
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

    /// The icon says what a request there would get: a saved Allow is not one in a private tab, a saved Block is.
    #[test]
    fn a_saved_answer_shows_in_a_private_tab_as_it_counts_there() {
        let mut p = ready();
        p.set(A, Camera, Setting::Allow);
        p.set(A, Microphone, Setting::Block);
        assert_eq!(
            labels(&p, "t1", A),
            ["Camera allowed", "Microphone blocked"]
        );
        assert_eq!(labels(&p, "p2", A), ["Microphone blocked"]);
        p.request("p2", 1, Camera, A);
        assert!(p.take_answers().is_empty() && p.drawer("p2").once_only);
        p.choose(1, Choice::Once);
        assert_eq!(
            labels(&p, "p2", A),
            ["Camera allowed for now", "Microphone blocked"]
        );
    }

    /// The icon's menu in a private tab: for that tab until it leaves the site, over a saved Block, and never saved.
    #[test]
    fn a_pick_in_a_private_tab_counts_there_alone() {
        let mut p = ready();
        p.set(A, Location, Setting::Block);
        p.take_ops();
        p.request("p2", 1, Camera, A);
        p.choose(1, Choice::Block);
        p.request("p2", 2, Camera, A);
        assert_eq!(p.take_answers(), [(1, false), (2, false)]);
        // A wrong Block: it asks again.
        assert!(!p.set_in_tab("p2", A, Camera, Setting::Ask));
        p.request("p2", 3, Camera, A);
        assert!(p.take_answers().is_empty());
        // Allowed from the menu: the question that waits is answered, and so is the next.
        assert!(!p.set_in_tab("p2", A, Camera, Setting::Allow));
        p.request("p2", 4, Camera, A);
        assert_eq!(p.take_answers(), [(3, true), (4, true)]);
        // Taken back: its page is to load again.
        assert!(p.set_in_tab("p2", A, Camera, Setting::Block));
        assert_eq!(labels(&p, "p2", A), ["Camera blocked", "Location blocked"]);
        // Over the saved Block, here only.
        assert!(!p.set_in_tab("p2", A, Location, Setting::Allow));
        p.request("p2", 5, Location, A);
        p.request("p4", 6, Location, A);
        p.request("t1", 7, Location, A);
        assert_eq!(p.take_answers(), [(5, true), (6, false), (7, false)]);
        assert!(p.take_ops().is_empty(), "nothing is saved");
        assert_eq!(p.saved(A, Location), Some(false));
        // It leaves the site: nothing of it holds any more.
        p.tab_moved("p2", None);
        p.request("p2", 8, Location, A);
        assert_eq!(p.take_answers(), [(8, false)]);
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
        assert_eq!(
            labels(&p, "t1", A),
            ["Camera allowed", "Microphone blocked"]
        );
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
        assert!(!p.site("t3", A).is_empty() && p.holds("t3"));
        p.tab_moved("t3", None);
        assert!(p.site("t3", A).is_empty() && !p.holds("t3"));
    }

    fn labels(p: &Permissions, tab: &str, origin: &str) -> Vec<String> {
        p.site(tab, origin).iter().map(SiteItem::label).collect()
    }

    #[test]
    fn the_icons_say_allowed_blocked_or_in_use() {
        let mut p = ready();
        assert!(p.site("t1", A).is_empty());
        p.request("t1", 1, Camera, A);
        p.request("t1", 2, Microphone, A);
        p.request("t1", 3, Location, A);
        p.choose(1, Choice::Once);
        p.choose(2, Choice::Always);
        p.choose(3, Choice::Block);
        assert_eq!(
            labels(&p, "t1", A),
            [
                "Camera allowed for now",
                "Microphone allowed",
                "Location blocked"
            ]
        );
        // Another tab of the site shows what is saved, not this tab's allow-once; another site shows nothing.
        assert_eq!(
            labels(&p, "t2", A),
            ["Microphone allowed", "Location blocked"]
        );
        assert!(p.site("t1", "https://other.example").is_empty());
        assert!(p.holds_live());
        assert!(p.set_open_now(true, false));
        assert!(!p.set_open_now(true, false));
        assert_eq!(labels(&p, "t1", A)[0], "Camera in use");
        // Open on this PC, but this tab holds no grant: nothing is claimed.
        assert_eq!(labels(&p, "t2", A)[0], "Microphone allowed");
    }

    #[test]
    fn a_pick_in_the_menu_is_saved_and_takes_grants_away() {
        let mut p = ready();
        p.request("t1", 1, Camera, A);
        p.request("t2", 2, Camera, A);
        p.choose(1, Choice::Once);
        p.choose(2, Choice::Once);
        p.take_answers();
        p.take_ops();
        // Block: saved, and both tabs that hold it are to load again.
        assert_eq!(p.set(A, Camera, Setting::Block), ["t1", "t2"]);
        assert_eq!(labels(&p, "t1", A), ["Camera blocked"]);
        assert!(!p.holds("t1"));
        p.request("t1", 3, Camera, A);
        assert_eq!(p.take_answers(), [(3, false)]);
        // Allow again: nothing to load again, and the next request is allowed.
        assert!(p.set(A, Camera, Setting::Allow).is_empty());
        p.request("t1", 4, Camera, A);
        assert_eq!(p.take_answers(), [(4, true)]);
        p.take_ops();
        // Ask next time: forgotten, the icon goes, and the next request asks.
        assert_eq!(p.set(A, Camera, Setting::Ask), ["t1"]);
        assert_eq!(
            p.take_ops(),
            [StoreOp::Write(Write::RemovePermission {
                origin: A.into(),
                kind: "camera".into()
            })]
        );
        assert!(p.site("t1", A).is_empty());
        p.request("t1", 5, Camera, A);
        assert!(p.take_answers().is_empty() && p.drawer("t1").open);
        // A pick answers a question that waits.
        p.set(A, Camera, Setting::Block);
        assert_eq!(p.take_answers(), [(5, false)]);
        assert!(!p.drawer("t1").open);
    }

    #[test]
    fn a_forgotten_site_leaves_private_tabs_and_pages_still_there_alone() {
        let mut p = ready();
        for (tab, id) in [("t1", 1), ("t2", 2), ("p3", 3)] {
            p.request(tab, id, Camera, A);
            p.choose(id, Choice::Once);
            p.request(tab, id + 10, Microphone, A);
        }
        p.take_answers();
        p.forget(&[A.to_string()], &["t2".to_string()]);
        assert_eq!(p.take_answers(), [(11, false)]);
        assert!(!p.holds("t1") && p.site("t1", A).is_empty());
        for tab in ["t2", "p3"] {
            assert_eq!(labels(&p, tab, A), ["Camera allowed for now"]);
            assert!(p.drawer(tab).open);
        }
        // The page of t2 is gone now.
        p.tab_moved("t2", None);
        assert_eq!(p.take_answers(), [(12, false)]);
        assert!(!p.holds("t2") && p.holds("p3"));
    }
}
