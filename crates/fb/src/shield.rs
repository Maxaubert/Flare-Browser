//! The ad blocker's side of the shell (PR 7, spec section 9): the [`Blocker`] the engine's callbacks ask, the
//! shield page's state and what the glue hands the ad blocker's thread.
//!
//! The blocker sits in an `Rc<RefCell<..>>` that the request filter and the page scripts share with the shell. The
//! engine asks them inside its own callbacks, which may come while the window is busy, so they only ever
//! `try_borrow` it (a busy cell lets the request go), and the shell never holds it across a call into the engine.
//!
//! The shield page (the shield button, a plain skeleton until the design pass) covers the page with its still, as
//! the downloads list does. It shows how many requests were blocked on the page in front, switches blocking off or
//! on for the page's site or everywhere, and holds the About section: the credits of the list authors and the
//! MPL-2.0 notice of adblock-rust. A switch is saved by the ad blocker's thread and the page in front loads again,
//! so it shows as the switch now says.

use std::cell::RefCell;
use std::rc::Rc;

use fb_adblock::{Blocker, ListSource, Status, Switches, Update, site_key};
use fb_web::{PageScripter, PageScripts, RequestFilter, WebRequest};

/// What the glue is to hand the ad blocker's thread.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AdblockOp {
    /// Write the switches.
    Save(Switches),
    /// Ask every list again now.
    Refresh,
}

/// The credits the About section shows: one line per list (its title and who makes it, under which licence).
pub fn credits(lists: &[ListSource], resources: Option<&ListSource>) -> Vec<String> {
    lists
        .iter()
        .chain(resources)
        .map(|l| format!("{}: {}", l.title, l.credit))
        .collect()
}

/// adblock-rust's notice, as the About section shows it (the full text is in THIRD-PARTY-NOTICES.md).
pub const ENGINE_NOTICE: &str = "Ad blocking uses adblock-rust 0.13.7 by Brave Software, unmodified, under the \
Mozilla Public License 2.0 (https://mozilla.org/MPL/2.0/). Its source code is at \
https://github.com/brave/adblock-rust.";

/// Slint's site, opened in a tab by a press on the About block's badge.
pub const SLINT_URL: &str = "https://slint.dev/";

/// The About block's first line: the app's name and version (audit 2026-12-06, finding 1).
pub fn about_line(version: &str) -> String {
    format!("Flare Browser {version}")
}

/// The lists' state in one line, for the About section (`now`: ms since the epoch).
pub fn lists_line(s: &Status, now: i64) -> String {
    let lists = match s.lists.len() {
        0 => "No filter list yet".to_string(),
        1 => "1 filter list".to_string(),
        n => format!("{n} filter lists"),
    };
    let when = if s.checked_ms <= 0 {
        String::new()
    } else {
        let mins = (now - s.checked_ms).max(0) / 60_000;
        match mins {
            0 => ", checked just now".to_string(),
            m if m < 60 => format!(", checked {m} min ago"),
            m if m < 48 * 60 => format!(", checked {} h ago", m / 60),
            m => format!(", checked {} days ago", m / (24 * 60)),
        }
    };
    let state = if s.ready { "" } else { " (not active yet)" };
    match &s.trouble {
        Some(t) => format!("{lists}{when}{state}. The last check failed: {t}."),
        None => format!("{lists}{when}{state}."),
    }
}

/// What the shield button and page show.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ShieldView {
    pub open: bool,
    /// Requests blocked on the page in front since it began to load.
    pub count: u32,
    /// The page's site (empty: a page with none, such as `about:blank`).
    pub site: String,
    /// Blocking is on for that site, and on everywhere.
    pub site_on: bool,
    pub on: bool,
    pub status: Status,
}

/// The blocker as the engine's [`PageScripter`]: a busy cell gives no script.
struct Scripter(Rc<RefCell<Blocker>>);

impl PageScripter for Scripter {
    fn script(&self, url: &str) -> Option<String> {
        self.0.try_borrow().ok().and_then(|b| b.page_script(url))
    }

    fn hides(&self, url: &str, classes: &[String], ids: &[String]) -> Option<String> {
        self.0
            .try_borrow()
            .ok()
            .and_then(|b| b.generic_hides(url, classes, ids))
    }
}

pub struct Shield {
    blocker: Rc<RefCell<Blocker>>,
    open: bool,
    ops: Vec<AdblockOp>,
    /// The About section's credit lines.
    credits: Vec<String>,
}

impl Default for Shield {
    fn default() -> Self {
        Self::new(Switches::default(), Vec::new())
    }
}

impl Shield {
    pub fn new(switches: Switches, credits: Vec<String>) -> Self {
        Self {
            blocker: Rc::new(RefCell::new(Blocker::new(switches))),
            open: false,
            ops: Vec::new(),
            credits,
        }
    }

    /// Blocking is on (some sites may still have it off).
    pub fn on(&self) -> bool {
        self.blocker.borrow().switches().on
    }

    /// The filter the engine asks for each request of a tab's page.
    pub fn request_filter(&self) -> RequestFilter {
        let b = Rc::clone(&self.blocker);
        Rc::new(move |r: &WebRequest<'_>| {
            b.try_borrow()
                .is_ok_and(|b| b.should_block(r.url, r.page, r.kind.word(), r.method))
        })
    }

    /// The scripts the engine asks for at each navigation of a tab's page, and once its document is parsed.
    pub fn page_scripts(&self) -> PageScripts {
        Rc::new(Scripter(Rc::clone(&self.blocker)))
    }

    /// What the ad blocker's thread handed over.
    pub fn update(&mut self, u: Update) {
        let mut b = self.blocker.borrow_mut();
        match u {
            Update::Engine {
                engine,
                resources,
                status,
            } => b.set_engine(*engine, resources, status),
            Update::Status(s) => b.set_status(s),
        }
    }

    #[cfg(test)]
    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn set_open(&mut self, open: bool) {
        self.open = open;
    }

    pub fn credits(&self) -> &[String] {
        &self.credits
    }

    /// What the shield shows for the page in front at `url`, with `count` blocked on it.
    pub fn view(&self, url: &str, count: u32) -> ShieldView {
        let b = self.blocker.borrow();
        let site = if url.starts_with("http://") || url.starts_with("https://") {
            site_key(url).unwrap_or_default()
        } else {
            String::new()
        };
        ShieldView {
            open: self.open,
            count,
            site_on: !site.is_empty() && !b.switches().is_off(&site),
            site,
            on: b.switches().on,
            status: b.status().clone(),
        }
    }

    /// Blocking off or on for the site of the page at `url`. False when the page has no site.
    pub fn toggle_site(&mut self, url: &str) -> bool {
        let Some(site) = site_key(url).filter(|_| url.starts_with("http")) else {
            return false;
        };
        let saved = {
            let mut b = self.blocker.borrow_mut();
            let off = b.switches().is_off(&site);
            b.switches_mut().set_site(&site, off);
            b.switches().clone()
        };
        self.ops.push(AdblockOp::Save(saved));
        true
    }

    /// Blocking off or on everywhere.
    pub fn toggle_all(&mut self) {
        let saved = {
            let mut b = self.blocker.borrow_mut();
            let on = b.switches().on;
            b.switches_mut().on = !on;
            b.switches().clone()
        };
        self.ops.push(AdblockOp::Save(saved));
    }

    pub fn refresh(&mut self) {
        self.ops.push(AdblockOp::Refresh);
    }

    pub fn take_ops(&mut self) -> Vec<AdblockOp> {
        std::mem::take(&mut self.ops)
    }

    /// The blocker (tests).
    #[cfg(test)]
    pub fn blocker(&self) -> std::cell::Ref<'_, Blocker> {
        self.blocker.borrow()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fb_web::ResourceKind;

    fn ready(s: &mut Shield) {
        s.update(Update::Engine {
            engine: Box::new(fb_adblock::engine::compile([
                "||ads.example^\nshop.example##.ad",
            ])),
            resources: Vec::new(),
            status: Status {
                lists: vec!["list-0".into()],
                ..Status::default()
            },
        });
    }

    fn ask(f: &RequestFilter, url: &str, page: &str) -> bool {
        f(&WebRequest {
            url,
            page,
            kind: ResourceKind::Script,
            method: "get",
        })
    }

    #[test]
    fn the_filter_blocks_once_the_engine_came_and_never_while_the_cell_is_busy() {
        let mut s = Shield::default();
        let f = s.request_filter();
        let page = "https://shop.example/cart";
        assert!(!ask(&f, "https://ads.example/a.js", page));
        ready(&mut s);
        assert!(ask(&f, "https://ads.example/a.js", page));
        let held = s.blocker.borrow_mut();
        assert!(!ask(&f, "https://ads.example/a.js", page));
        assert!(s.page_scripts().script(page).is_none());
        drop(held);
        assert!(s.page_scripts().script(page).unwrap().contains(".ad{"));
    }

    #[test]
    fn a_sites_switch_is_saved_and_lets_its_requests_go() {
        let mut s = Shield::default();
        ready(&mut s);
        let f = s.request_filter();
        let page = "https://www.shop.example/cart";
        assert!(s.view(page, 2).site_on);
        assert!(s.toggle_site(page));
        let v = s.view(page, 2);
        assert_eq!(
            (v.site.as_str(), v.site_on, v.on, v.count),
            ("shop.example", false, true, 2)
        );
        assert!(!ask(&f, "https://ads.example/a.js", page));
        assert!(ask(
            &f,
            "https://ads.example/a.js",
            "https://other.example/"
        ));
        let ops = s.take_ops();
        assert!(matches!(&ops[..], [AdblockOp::Save(sw)] if sw.is_off("shop.example")));
        // No site: nothing changes.
        assert!(!s.toggle_site("about:blank"));
        assert!(s.view("about:blank", 0).site.is_empty());
        s.toggle_all();
        assert!(!s.view(page, 0).on);
        assert!(!ask(
            &f,
            "https://ads.example/a.js",
            "https://other.example/"
        ));
        s.refresh();
        assert_eq!(s.take_ops().last(), Some(&AdblockOp::Refresh));
        assert!(s.blocker().status().ready);
    }

    #[test]
    fn the_lists_line_says_how_many_when_and_what_went_wrong() {
        let mut s = Status::default();
        assert_eq!(lists_line(&s, 0), "No filter list yet (not active yet).");
        s.ready = true;
        s.lists = vec!["a".into(), "b".into()];
        s.checked_ms = 1_000;
        assert_eq!(
            lists_line(&s, 1_000 + 5 * 60_000),
            "2 filter lists, checked 5 min ago."
        );
        s.trouble = Some("EasyList: timed out".into());
        assert!(
            lists_line(&s, 1_000 + 3 * 3_600_000)
                .ends_with("3 h ago. The last check failed: EasyList: timed out.")
        );
    }

    #[test]
    fn the_credits_name_every_list_and_the_notice_names_the_licence() {
        let lists = fb_adblock::lists::default_lists();
        let res = fb_adblock::lists::default_resources();
        let c = credits(&lists, Some(&res));
        assert_eq!(c.len(), lists.len() + 1);
        assert!(c[0].starts_with("EasyList: "));
        assert!(ENGINE_NOTICE.contains("Mozilla Public License 2.0"));
    }

    #[test]
    fn the_about_line_names_the_app_and_its_version() {
        assert_eq!(about_line("1.2.3"), "Flare Browser 1.2.3");
        assert_eq!(SLINT_URL, "https://slint.dev/");
    }
}
