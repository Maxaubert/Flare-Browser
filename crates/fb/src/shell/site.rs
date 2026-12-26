//! The site card under the address field's lock (`docs/site-card.md`): what the site keeps here, "Clear data and
//! reload" and "Forget this site". And Settings' "Clear browsing data", for every site.

use fb_web::ClearWhat;
use fb_web::site::Site;
use fb_web::walls::origin_of;

use super::*;
use crate::downloads::size_text;

/// The cookie and storage calls of the site card have ids from here up to [`TONE_IDS`].
pub const SITE_IDS: u64 = 1 << 50;
/// The longest a site's clear waits for the engine: its pages load again then, and the card says it failed.
const SITE_LIMIT: Duration = Duration::from_secs(15);
/// The longest "Clear browsing data" waits (a large profile takes a while).
const CLEAR_LIMIT: Duration = Duration::from_secs(120);
/// What a site keeps beside its cookies (all but the HTTP cache, which no engine call clears by site).
const CLEAR_SESSION: &str = "try { sessionStorage.clear() } catch (e) {}";
const STORAGE: &str = "file_systems,indexeddb,local_storage,websql,service_workers,cache_storage";
/// How long after its reload landed a forgotten site's page writes no visits: its script may still send it on (a sign-in
/// page). And the longest the reload itself is waited for. In ms.
const QUIET_MS: i64 = 10_000;
const QUIET_LOAD_MS: i64 = 30_000;
/// The width of a name's row in the card, in letters of the usual width (a wide one counts two), and its most rows.
const NAME_ROW: usize = 28;
const NAME_ROWS: usize = 3;
/// The ranges of "Clear browsing data" in minutes (0: all time), in the order of the page's control.
const RANGES: [i64; 4] = [60, 24 * 60, 7 * 24 * 60, 0];
const RANGE_WORDS: [&str; 4] = ["the last hour", "the last day", "the last week", "all time"];

/// The menu open under the address field: whose, which, and what the card knows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SitePanel {
    pub(super) origin: String,
    pub(super) step: SiteStep,
    facts: Facts,
    /// The site's last clear left something, and this card is the one that says so.
    failed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SiteStep {
    /// A permission icon's menu.
    Permission(fb_web::PermissionKind),
    Card,
    /// "Clear data here?" and "Forget this site?".
    AskClear,
    AskForget,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Facts {
    waiting: BTreeSet<u64>,
    /// None: the engine could not say.
    cookies: Option<usize>,
    bytes: u64,
}

impl SitePanel {
    pub(super) fn new(origin: String, step: SiteStep) -> Self {
        Self {
            origin,
            step,
            facts: Facts::default(),
            failed: false,
        }
    }
}

/// A forgotten site's open page loads again: what it does by itself is no visit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Quiet {
    site: Site,
    /// The navigation before the reload, and the reload's own.
    before: u64,
    reload: Option<u64>,
    /// Since the reload was asked for, or landed, or the person first saw the tab after it (the shell's clock).
    since: i64,
    landed: bool,
}

impl Quiet {
    fn new(site: Site, before: u64, now: i64) -> Self {
        Self {
            site,
            before,
            reload: None,
            since: now,
            landed: false,
        }
    }

    /// The navigation `nav` began towards `url`.
    pub(super) fn began(&mut self, nav: u64, url: &str) {
        if self.reload.is_none() && nav != self.before && self.site.holds(url) {
            self.reload = Some(nav);
        }
    }

    /// The navigation `nav` ended, well or not.
    pub(super) fn ended(&mut self, nav: u64, now: i64) {
        if !self.landed && nav != self.before && self.reload.is_none_or(|r| r == nav) {
            self.landed = true;
            self.since = now;
        }
    }

    /// A page at `url` is no visit: the reload itself, wherever it lands, or the site's own steps soon after. In a tab
    /// the person has not seen since, every step is the page's own.
    pub(super) fn covers(&self, url: &str, nav: Option<u64>, now: i64, seen: bool) -> bool {
        (self.site.holds(url) || (nav.is_some() && nav == self.reload)) && !self.over(now, seen)
    }

    pub(super) fn over(&self, now: i64, seen: bool) -> bool {
        let limit = if self.landed { QUIET_MS } else { QUIET_LOAD_MS };
        seen && !(0..limit).contains(&(now - self.since))
    }

    /// The person sees the tab from now on.
    pub(super) fn seen(&mut self, now: i64) {
        self.since = now;
    }
}

/// The longest a page of a cleared site stays because its tab is on its way to another site.
const LEAVE_LIMIT: Duration = Duration::from_secs(15);

/// The page of a cleared site whose tab was on its way to another one at the end: it loads again if it stays, or it
/// could write everything back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LateReload {
    site: Site,
    forget: bool,
    since: Instant,
}

/// A site's data on its way out.
#[derive(Debug)]
pub(super) struct SiteJob {
    site: Site,
    origin: String,
    forget: bool,
    waiting: BTreeSet<u64>,
    failed: bool,
    since: Instant,
    /// The second clear, after the page of this tab outlived the first ([`Shell::clear_again`]).
    again: Option<String>,
}

/// A row of the card that acts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Act {
    AskClear,
    AskForget,
    Start,
    Cancel,
}

/// "Clear browsing data" as the page shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClearForm {
    /// The place in the range control.
    pub range: usize,
    /// History, cookies, cached files, the downloads list.
    pub picks: [bool; 4],
    /// The person is asked once more.
    pub confirm: bool,
    pub state: ClearState,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ClearState {
    #[default]
    Idle,
    Busy,
    Done,
    Failed,
}

impl Default for ClearForm {
    fn default() -> Self {
        Self {
            range: 0,
            picks: [true, false, true, false],
            confirm: false,
            state: ClearState::Idle,
        }
    }
}

impl ClearForm {
    pub fn any(&self) -> bool {
        self.picks.contains(&true)
    }

    /// The line beside the button. The question names what goes and from when: in a small window neither is in sight.
    pub fn note(&self) -> String {
        match self.state {
            _ if self.confirm => return self.question(),
            ClearState::Busy => "Clearing...",
            _ if !self.any() => "Nothing is picked.",
            ClearState::Done => "Cleared.",
            ClearState::Failed => "Some data could not be cleared.",
            ClearState::Idle => "Ctrl+Shift+Delete opens this.",
        }
        .into()
    }

    fn question(&self) -> String {
        let names = ["history", "cookies", "cached files", "the downloads list"];
        let picked: Vec<&str> = (names.iter().zip(self.picks))
            .filter_map(|(n, on)| on.then_some(*n))
            .collect();
        let what = match picked.as_slice() {
            [] => return String::new(),
            [one] => (*one).to_string(),
            [most @ .., last] => format!("{} and {last}", most.join(", ")),
        };
        let when = RANGE_WORDS[self.range.min(RANGES.len() - 1)];
        format!("Delete {what} from {when}? This cannot be undone.")
    }
}

/// The engine's part of a clear, done through a hidden view of its own: every tab may be asleep or a page tab.
#[derive(Debug)]
pub(super) struct ClearJob {
    view: String,
    /// The window the view is in.
    win: WinId,
    id: u64,
    what: ClearWhat,
    range_s: Option<(f64, f64)>,
    since: Instant,
}

/// The key in `settings.json` of the clears the engine still has to do.
pub const OWED_KEY: &str = "unfinished_clears";
const MOST_OWED: usize = 16;

/// Something the engine still has to clear, also when the browser ends first: the next start does it.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Owed {
    /// The call under way (0: none).
    id: u64,
    what: ClearWhat,
    from_s: f64,
    to_s: f64,
}

impl Owed {
    fn from_value(v: &serde_json::Value) -> Option<Self> {
        let on = |key: &str| v[key].as_bool().unwrap_or(false);
        let at = |key: &str| v[key].as_f64().filter(|t| *t >= 0.0);
        let what = ClearWhat {
            history: on("history"),
            cookies: on("cookies"),
            cache: on("cache"),
            downloads: on("downloads"),
        };
        let (from_s, to_s) = (at("from")?, at("to")?);
        (what != ClearWhat::default() && from_s < to_s).then_some(Self {
            id: 0,
            what,
            from_s,
            to_s,
        })
    }

    fn to_value(&self) -> serde_json::Value {
        let w = self.what;
        serde_json::json!({
            "history": w.history, "cookies": w.cookies, "cache": w.cache, "downloads": w.downloads,
            "from": self.from_s, "to": self.to_s,
        })
    }
}

impl Shell {
    fn site_id(&mut self) -> u64 {
        self.site_seq += 1;
        SITE_IDS + self.site_seq
    }

    // ---- the site card ----

    /// A click on the address field's lock: the card, over the live page.
    pub fn open_site_card(&mut self) {
        let (Some(origin), Some(tab)) = (
            self.front_origin(),
            self.shown_tab()
                .map(String::from)
                .filter(|t| self.has_view(t)),
        ) else {
            return;
        };
        let Some(site) = Site::of(&origin) else {
            return;
        };
        self.close_menu();
        self.close_bookmark_menu();
        self.end_suggest();
        self.menu_opens();
        let mut panel = SitePanel::new(origin, SiteStep::Card);
        // A failure nobody was told of (the card was closed) is said once, where the data was cleared.
        if !self.win.private {
            let told = self.site_failed.len();
            self.site_failed.retain(|o| !site.holds(o));
            panel.failed = self.site_failed.len() < told;
        }
        self.win.site_menu = Some(panel);
        // What the site keeps in the person's profile is not this page's.
        if !self.win.private {
            self.count_site(&site, &tab);
        }
        self.follow_overlay(Instant::now());
    }

    /// Asks the engine, through `tab`, what `site` keeps, for the open card.
    fn count_site(&mut self, site: &Site, tab: &str) {
        let id = self.site_id();
        let sizes: Vec<(u64, &String)> =
            site.origins().iter().map(|o| (self.site_id(), o)).collect();
        let Some(panel) = &mut self.win.site_menu else {
            return;
        };
        panel.facts = Facts {
            waiting: sizes.iter().map(|(i, _)| *i).chain([id]).collect(),
            ..Facts::default()
        };
        self.web.site_cookies(id, site.hosts(), false);
        for (id, origin) in sizes {
            let params = serde_json::json!({ "origin": origin }).to_string();
            self.web.cdp(tab, id, "Storage.getUsageAndQuota", &params);
        }
    }

    /// The data of the site at `origin` is on its way out.
    fn site_busy(&self, origin: &str) -> bool {
        self.site_jobs.iter().any(|j| j.site.holds(origin))
    }

    /// The card's rows: the words, the mark, and what a pick does. The question's own two rows are always above the row
    /// that led to it, and the question is never shorter than the card: a double click's second press lands on a row
    /// that does nothing, not on an answer and not on the page behind.
    fn card_rows(&self, panel: &SitePanel) -> Vec<(String, &'static str, Option<Act>)> {
        let site = Site::of(&panel.origin);
        let label = site
            .as_ref()
            .map_or(String::new(), |s| s.label().to_string());
        let names: Vec<_> = (name_rows(&label).into_iter())
            .map(|t| (t, "head", None))
            .collect();
        let note = |t: &str| (t.to_string(), "note", None);
        let warn = |t: &str| (t.to_string(), "warn", None);
        match panel.step {
            SiteStep::Permission(_) => Vec::new(),
            SiteStep::AskClear | SiteStep::AskForget => {
                // The pages that load again may be out of sight, with something typed in them.
                let tabs = site.as_ref().map_or(0, |s| self.site_tabs(s).0.len());
                let signs_out = if tabs > 1 {
                    format!("Signs you out, reloads {tabs} tabs")
                } else {
                    "Signs you out, then reloads".to_string()
                };
                let (ask, yes, notes) = if panel.step == SiteStep::AskClear {
                    let notes = [
                        signs_out.as_str(),
                        "Keeps history and zoom",
                        "Keeps permission answers",
                    ];
                    ("Clear data of", "Clear data", notes)
                } else {
                    let notes = [
                        "Data, history, zoom, permissions",
                        signs_out.as_str(),
                        "Keeps bookmarks and downloads",
                    ];
                    ("Forget", "Forget", notes)
                };
                let whole = format!("{ask} {label}?");
                let mut rows = if letters(&whole) <= NAME_ROW {
                    vec![(whole, "head", None)]
                } else {
                    let mut rows = vec![(format!("{ask}:"), "head", None)];
                    rows.extend(names);
                    rows
                };
                rows.push((yes.into(), "danger", Some(Act::Start)));
                rows.push(("Cancel".into(), "close", Some(Act::Cancel)));
                rows.extend(notes.map(note));
                if site.is_some_and(|s| s.has_port_neighbours()) {
                    rows.push(note("Cookies of all ports go"));
                }
                let card = SitePanel::new(panel.origin.clone(), SiteStep::Card);
                while rows.len() < self.card_rows(&card).len() + usize::from(panel.failed) {
                    rows.push(note(""));
                }
                rows
            }
            SiteStep::Card => {
                let busy = self.site_busy(&panel.origin);
                let facts = if self.win.private {
                    "Kept until private windows close".to_string()
                } else if busy {
                    "Clearing...".to_string()
                } else {
                    facts_line(&panel.facts)
                };
                let blocked =
                    (self.shown_tab().and_then(|t| self.pages.get(t))).map_or(0, |p| p.blocked);
                let shield = self.shield.view(&panel.origin, blocked);
                let mut rows = names;
                rows.push(match Security::of_page(&panel.origin, self.bad_certs()) {
                    Security::Secure => note("Connection is secure"),
                    Security::Broken => warn("Not secure: bad certificate"),
                    _ => warn("Not secure: not encrypted"),
                });
                rows.push(note(&facts));
                if panel.failed && !busy {
                    rows.push(note("Some data could not be cleared"));
                }
                rows.push(note(&match (shield.on && shield.site_on, blocked) {
                    (false, _) => "Ad blocking is off here".to_string(),
                    (true, 1) => "1 request blocked".to_string(),
                    (true, n) => format!("{n} requests blocked"),
                }));
                rows.extend(self.site_permissions().iter().map(|i| note(&i.label())));
                if !busy && !self.win.private {
                    rows.push((
                        "Clear data and reload".into(),
                        "reload",
                        Some(Act::AskClear),
                    ));
                    rows.push(("Forget this site".into(), "trash", Some(Act::AskForget)));
                }
                rows
            }
        }
    }

    pub(super) fn site_card_menu(&self, panel: &SitePanel) -> SiteMenu {
        let rows = self.card_rows(panel);
        SiteMenu {
            items: rows.iter().map(|(t, ..)| t.clone()).collect(),
            glyphs: rows.iter().map(|(_, g, _)| *g).collect(),
            wide: true,
        }
    }

    pub(super) fn site_card_pick(&mut self, row: usize) {
        let Some(panel) = self.win.site_menu.clone() else {
            return;
        };
        // The page went to another site under the card.
        if self.front_origin().as_ref() != Some(&panel.origin) {
            return self.close_site_menu();
        }
        let act = self.card_rows(&panel).get(row).and_then(|(.., a)| *a);
        let step = match act {
            Some(Act::AskClear) => SiteStep::AskClear,
            Some(Act::AskForget) => SiteStep::AskForget,
            // The card stays and says how it goes.
            Some(Act::Start) => {
                self.start_site_job(&panel.origin, panel.step == SiteStep::AskForget);
                SiteStep::Card
            }
            Some(Act::Cancel) => return self.close_site_menu(),
            None => return,
        };
        if let Some(p) = &mut self.win.site_menu {
            p.step = step;
        }
    }

    fn start_site_job(&mut self, origin: &str, forget: bool) {
        let (Some(site), Some(tab), false) = (
            Site::of(origin),
            self.shown_tab().map(String::from),
            self.site_busy(origin),
        ) else {
            return;
        };
        self.site_failed.retain(|o| !site.holds(o));
        if let Some(p) = &mut self.win.site_menu {
            p.failed = false;
        }
        // A tab's own storage goes with a script in it: no engine call reaches it.
        let open: Vec<String> = (self.pages.iter())
            .filter(|(id, p)| site.holds(&p.committed) && self.has_view(id) && !is_private(id))
            .map(|(id, _)| id.clone())
            .collect();
        for id in open {
            self.own_seq += 1;
            self.web.run_quiet_script(&id, self.own_seq, CLEAR_SESSION);
        }
        if forget {
            self.owe_history();
        }
        self.clear_engine(&site, origin, &tab, forget, None);
    }

    /// The engine clears `site`, its storage through the view of `tab`.
    fn clear_engine(
        &mut self,
        site: &Site,
        origin: &str,
        tab: &str,
        forget: bool,
        again: Option<String>,
    ) {
        let id = self.site_id();
        let stores: Vec<(u64, String)> = site
            .origins()
            .iter()
            .map(|o| (self.site_id(), o.clone()))
            .collect();
        // The job is there before the first answer.
        self.site_jobs.push(SiteJob {
            waiting: stores.iter().map(|(i, _)| *i).chain([id]).collect(),
            site: site.clone(),
            origin: origin.to_string(),
            forget,
            failed: false,
            since: Instant::now(),
            again,
        });
        self.web.site_cookies(id, site.hosts(), true);
        for (id, origin) in stores {
            let params = serde_json::json!({ "origin": origin, "storageTypes": STORAGE });
            self.web
                .cdp(tab, id, "Storage.clearDataForOrigin", &params.to_string());
        }
    }

    pub(super) fn site_cookies_came(&mut self, id: u64, result: Result<usize, String>) {
        if !self.job_answered(id, &result)
            && let Some(f) = self.facts_waiting(id)
        {
            f.cookies = result.ok();
        }
    }

    /// The answer to a DevTools call of [`SITE_IDS`].
    pub(super) fn site_storage_came(&mut self, id: u64, result: Result<String, String>) {
        if !self.job_answered(id, &result)
            && let Some(f) = self.facts_waiting(id)
            && let Ok(v) = serde_json::from_str::<serde_json::Value>(&result.unwrap_or_default())
        {
            f.bytes += v["usage"].as_f64().unwrap_or(0.0).max(0.0) as u64;
        }
    }

    /// The card that waits for `id` (one closed or opened anew does not).
    fn facts_waiting(&mut self, id: u64) -> Option<&mut Facts> {
        std::iter::once(&mut self.win)
            .chain(self.parked.values_mut())
            .filter_map(|w| w.site_menu.as_mut())
            .find_map(|p| p.facts.waiting.remove(&id).then_some(&mut p.facts))
    }

    fn job_answered<T>(&mut self, id: u64, result: &Result<T, String>) -> bool {
        let Some(at) = (self.site_jobs.iter_mut()).position(|j| j.waiting.remove(&id)) else {
            return false;
        };
        let job = &mut self.site_jobs[at];
        if let Err(why) = result {
            log::warn!("a site's data could not all be cleared: {why}");
            job.failed = true;
        }
        if job.waiting.is_empty() {
            let job = self.site_jobs.remove(at);
            self.finish_site_job(&job);
        }
        true
    }

    /// The engine is done with the site, or did not answer in time: the app's own records of it go, and its open pages
    /// load again.
    fn finish_site_job(&mut self, job: &SiteJob) {
        let site = &job.site;
        if let Some(tab) = &job.again {
            return self.cleared_again(job, tab);
        }
        let (open, later) = self.site_tabs(site);
        if job.forget {
            self.lib.forget_site(site);
            self.perms.forget(site.origins(), &later);
            self.flush_perms();
            self.closed.retain(|c| !site.holds(&c.tab.url));
            self.drop_zooms(|s| !site.origins().iter().any(|o| o == s));
        }
        for id in &later {
            self.quiet_page(id, job.forget, site);
            if let Some(p) = self.pages.get_mut(id) {
                p.late_reload = Some(LateReload {
                    site: site.clone(),
                    forget: job.forget,
                    since: Instant::now(),
                });
            }
        }
        for id in &open {
            self.quiet_page(id, job.forget, site);
            self.web.go(id, Nav::Reload);
        }
        let back = self.win_id;
        let mut told = false;
        for id in self.windows() {
            // A card in a private window is about what that window has.
            if !self.select(id)
                || self.win.private
                || !(self.win.site_menu.as_ref())
                    .is_some_and(|p| p.step == SiteStep::Card && site.holds(&p.origin))
            {
                continue;
            }
            if !job.failed {
                self.close_site_menu();
                continue;
            }
            told = true;
            if let Some(p) = &mut self.win.site_menu {
                p.failed = true;
            }
            if let Some(tab) = self.shown_tab().map(String::from) {
                self.count_site(site, &tab);
            }
        }
        self.select(back);
        if job.failed && !told {
            self.site_failed.insert(job.origin.clone());
        }
    }

    /// The open tabs at `site`, private ones aside: those its clear loads again, and those on their way to another site.
    fn site_tabs(&self, site: &Site) -> (Vec<String>, Vec<String>) {
        (self.pages.iter())
            .filter(|(id, p)| site.holds(&p.committed) && self.has_view(id) && !is_private(id))
            .map(|(id, _)| id.clone())
            .partition(|id| {
                (self.pages.get(id)).is_some_and(|p| {
                    site.holds(&p.url)
                        && (!p.loading || p.heading.is_empty() || site.holds(&p.heading))
                })
            })
    }

    /// After a Forget what the page of `id` does by itself is no visit.
    fn quiet_page(&mut self, id: &str, forget: bool, site: &Site) {
        let now = (self.clock)();
        if forget && let Some(p) = self.pages.get_mut(id) {
            p.quiet = Some(Quiet::new(site.clone(), p.nav, now));
        }
    }

    /// The page of the tab `id` outlived the clear of its site and could write data in that time, so the site is cleared
    /// once more. Not when another tab is at the site, nor long after: the person may have signed in there again.
    /// `at` is an address of the site. False: no second clear.
    fn clear_again(&mut self, id: &str, late: &LateReload, at: &str) -> bool {
        let site = &late.site;
        let elsewhere = (self.pages.iter()).any(|(t, p)| {
            t != id
                && !is_private(t)
                && self.has_view(t)
                && (site.holds(&p.committed) || site.holds(&p.url))
        });
        let Some(origin) = origin_of(at) else {
            return false;
        };
        if elsewhere
            || late.since.elapsed() > 2 * LEAVE_LIMIT
            || !self.has_view(id)
            || self.site_busy(&origin)
        {
            return false;
        }
        self.clear_engine(site, &origin, id, late.forget, Some(id.to_string()));
        true
    }

    /// The second clear is done: the page that was still there loads again, unless the person sent its tab away since.
    fn cleared_again(&mut self, job: &SiteJob, id: &str) {
        if job.failed {
            self.site_failed.insert(job.origin.clone());
        }
        if !self.has_view(id) {
            return;
        }
        let Some(p) = self.pages.get_mut(id) else {
            return;
        };
        if !job.site.holds(&p.committed) {
            return;
        }
        let late = LateReload {
            site: job.site.clone(),
            forget: job.forget,
            since: Instant::now(),
        };
        if job.site.holds(&p.url) {
            self.load_cleared(id, &late);
        } else {
            p.late_reload = Some(late);
        }
    }

    /// The cleared page of the tab `id` is still there: it loads again, after what it wrote is cleared too.
    pub(super) fn reload_late(&mut self, id: &str) {
        let Some(late) = (self.pages.get_mut(id)).and_then(|p| p.late_reload.take()) else {
            return;
        };
        let at = (self.pages.get(id)).map_or(String::new(), |p| p.committed.clone());
        self.own_seq += 1;
        self.web.run_quiet_script(id, self.own_seq, CLEAR_SESSION);
        if !self.clear_again(id, &late, &at) {
            self.load_cleared(id, &late);
        }
    }

    fn load_cleared(&mut self, id: &str, late: &LateReload) {
        if late.forget {
            self.perms.tab_moved(id, None);
            self.flush_perms();
        }
        self.quiet_page(id, late.forget, &late.site);
        self.web.go(id, Nav::Reload);
    }

    /// A new page came in the tab `id`, at `url`: a cleared one that was still there is gone.
    pub(super) fn cleared_page_left(&mut self, id: &str, url: &str) {
        let Some(p) = self.pages.get_mut(id) else {
            return;
        };
        let Some(late) = p.late_reload.take() else {
            return;
        };
        // At another site what follows is the person's again.
        let gone = !late.site.holds(url);
        if gone {
            p.quiet = None;
        }
        if late.forget {
            self.perms.tab_moved(id, None);
        }
        if gone && let Some(at) = late.site.origins().first().cloned() {
            self.clear_again(id, &late, &at);
        }
    }

    /// The tab `id` shows in some window: the person can act in it.
    pub(super) fn on_screen(&self, id: &str) -> bool {
        self.win.shown.contains(id) || self.parked.values().any(|w| w.shown.contains(id))
    }

    // ---- clear browsing data ----

    /// Ctrl+Shift+Delete: the settings tab at "Clear browsing data".
    pub fn open_clear(&mut self) -> Vec<UiAct> {
        if !self.win.private {
            self.clear.confirm = false;
        }
        let mut acts = self.open_page(InternalPage::Shield);
        acts.push(UiAct::ShowClear);
        acts
    }

    /// The settings tab opens anew: so does the form, unless a clear runs or ended with no settings tab to say so.
    pub(super) fn reset_clear(&mut self) {
        let unseen = std::mem::take(&mut self.clear_unseen);
        if self.clear.state != ClearState::Busy && !unseen {
            self.clear = ClearForm::default();
        }
    }

    /// A settings tab is open in some normal window (a private one says nothing of a clear).
    pub(super) fn settings_tab_open(&self) -> bool {
        let has = |w: &WinState| !w.private && w.app_tabs.id_of(AppPage::Settings).is_some();
        has(&self.win) || self.parked.values().any(has)
    }

    /// The window `id` closes, and with it the view of the clear under way: another view goes on from the start in the
    /// window that stays ([`Shell::clear_goes_on`]).
    pub(super) fn clear_leaves(&mut self, id: WinId) {
        if let Some(job) = self.clear_job.as_ref().filter(|j| j.win == id) {
            self.web.close(&job.view);
        }
    }

    pub(super) fn clear_goes_on(&mut self, closed: WinId) {
        if (self.clear_job.as_ref()).is_some_and(|j| j.win == closed)
            && let Some(job) = self.clear_job.take()
        {
            self.run_clear(job.what, job.range_s);
            let id = self.clear_job.as_ref().map_or(0, |j| j.id);
            if let Some(o) = self.owed.iter_mut().find(|o| o.id == job.id) {
                o.id = id;
            }
        }
    }

    /// The page's controls: "range" and "pick" (with a place), "ask", "yes" and "cancel".
    ///
    /// True when what pages left behind is cleared now (more than the downloads list). A private window's page has none
    /// of them: what they clear is the normal windows'.
    pub fn clear_act(&mut self, op: &str, index: usize) -> bool {
        if self.win.private || self.clear.state == ClearState::Busy {
            return false;
        }
        let asked = std::mem::take(&mut self.clear.confirm);
        match op {
            "range" if index < RANGES.len() => self.clear.range = index,
            "pick" if index < self.clear.picks.len() => {
                self.clear.picks[index] = !self.clear.picks[index];
            }
            "ask" => self.clear.confirm = self.clear.any(),
            "yes" if asked => {
                self.clear_now();
                return self.clear.picks[..3].contains(&true);
            }
            _ => {}
        }
        self.clear.state = ClearState::Idle;
        false
    }

    fn clear_now(&mut self) {
        let [history, cookies, cache, downloads] = self.clear.picks;
        let now = (self.clock)();
        // To a minute ahead, as the history page's deletes.
        let to = now + 60_000;
        let from = match RANGES[self.clear.range] {
            0 => None,
            minutes => Some(now - minutes * 60_000),
        };
        if history {
            match from {
                Some(from) => self.lib.delete_range(from, to),
                None => {
                    self.lib.clear_history();
                    // Closed tabs have no time, so only "All time" takes them.
                    self.closed.clear();
                }
            }
        }
        if downloads {
            self.downloads.clear_range(from.unwrap_or(i64::MIN), to);
        }
        let what = ClearWhat {
            history,
            cookies,
            cache,
            downloads,
        };
        if what == ClearWhat::default() {
            self.clear.state = ClearState::Done;
            return;
        }
        self.clear.state = ClearState::Busy;
        let range_s = from.map(|f| (f as f64 / 1000.0, to as f64 / 1000.0));
        self.run_clear(what, range_s);
        self.owed.push(Owed {
            id: self.clear_job.as_ref().map_or(0, |j| j.id),
            what,
            from_s: range_s.map_or(0.0, |r| r.0),
            to_s: now as f64 / 1000.0,
        });
        self.owed_changed = true;
    }

    fn run_clear(&mut self, what: ClearWhat, range_s: Option<(f64, f64)>) {
        // The person's own profile, also when only a private window is left to go on in.
        let view = self.ids.next_id();
        self.clear_job = Some(ClearJob {
            view: view.clone(),
            win: self.win_id,
            id: self.site_id(),
            what,
            range_s,
            since: Instant::now(),
        });
        // No address: the view is sent nowhere.
        self.web.open(&view, "", self.win.bounds, false);
    }

    /// The events of the clear's own view, and its answer. True: `e` was one.
    pub(super) fn clear_event(&mut self, e: &WebEvent) -> bool {
        match e {
            WebEvent::Ready { tab } if !is_private(tab) && std::mem::take(&mut self.owed_due) => {
                self.pay_owed(tab)
            }
            WebEvent::DataCleared { id, result } if self.owed_came(*id, result) => return true,
            _ => {}
        }
        let Some(job) = &self.clear_job else {
            return false;
        };
        match e {
            WebEvent::DataCleared { id, result } if *id == job.id => {
                if let Err(why) = result {
                    log::warn!("the browsing data could not all be cleared: {why}");
                }
                self.end_clear(result.is_ok());
            }
            e if e.tab() != Some(job.view.as_str()) => return false,
            WebEvent::Ready { .. } => {
                self.web
                    .clear_data(&job.view, job.id, job.what, job.range_s);
            }
            WebEvent::Failed { .. } | WebEvent::Gone { .. } => self.end_clear(false),
            _ => {}
        }
        true
    }

    fn end_clear(&mut self, ok: bool) {
        if let Some(job) = self.clear_job.take() {
            self.web.close(&job.view);
            // The person is told how it went, so it is not tried again.
            self.owed.retain(|o| o.id != job.id);
            self.owed_changed = true;
        }
        self.clear.state = if ok {
            ClearState::Done
        } else {
            ClearState::Failed
        };
        self.clear_unseen = !self.settings_tab_open();
    }

    // ---- what the engine still has to clear ----

    /// The clears a run before this one left, as saved. Before the first view.
    pub fn with_owed(mut self, saved: &serde_json::Value) -> Self {
        let list = saved.as_array().map_or(&[][..], Vec::as_slice);
        self.owed = list
            .iter()
            .take(MOST_OWED)
            .filter_map(Owed::from_value)
            .collect();
        self.owed_due = !self.owed.is_empty();
        self
    }

    /// The list to save, when it changed.
    pub fn take_owed_save(&mut self) -> Option<serde_json::Value> {
        std::mem::take(&mut self.owed_changed)
            .then(|| self.owed.iter().map(Owed::to_value).collect())
    }

    /// The engine keeps a history of its own, which nothing of the app reads. It clears that for all sites only, and
    /// every open tab then loses its Back. So a forgotten site's goes at the next start, when no tab has one.
    fn owe_history(&mut self) {
        let what = ClearWhat {
            history: true,
            ..ClearWhat::default()
        };
        self.owed
            .retain(|o| o.id != 0 || o.what != what || o.from_s != 0.0);
        self.owed.push(Owed {
            id: 0,
            what,
            from_s: 0.0,
            to_s: (self.clock)() as f64 / 1000.0,
        });
        self.owed_changed = true;
    }

    /// The first view of the run, `tab`, is there.
    fn pay_owed(&mut self, tab: &str) {
        for i in 0..self.owed.len() {
            let id = self.site_id();
            let o = &mut self.owed[i];
            o.id = id;
            self.web
                .clear_data(tab, id, o.what, Some((o.from_s, o.to_s)));
        }
    }

    /// The answer to one of [`Shell::pay_owed`]. One that failed is tried again at the next start.
    fn owed_came(&mut self, id: u64, result: &Result<(), String>) -> bool {
        if (self.clear_job.as_ref()).is_some_and(|j| j.id == id) {
            return false;
        }
        let Some(at) = self.owed.iter().position(|o| o.id == id) else {
            return false;
        };
        match result {
            Ok(()) => {
                self.owed.remove(at);
                self.owed_changed = true;
            }
            Err(why) => {
                log::warn!("a clear left by the run before failed: {why}");
                self.owed[at].id = 0;
            }
        }
        true
    }

    /// An engine that does not answer is given up on. True when something changed.
    pub(super) fn site_tick(&mut self, now: Instant) -> bool {
        let late = |since: Instant, limit| now.saturating_duration_since(since) >= limit;
        let mut changed = false;
        while let Some(at) = (self.site_jobs.iter()).position(|j| late(j.since, SITE_LIMIT)) {
            log::warn!("a site's data: the engine did not answer in time");
            let mut job = self.site_jobs.remove(at);
            job.failed = true;
            self.finish_site_job(&job);
            changed = true;
        }
        // A page can keep a load going that never ends. An address the person typed gets all the time it needs.
        let stays: Vec<String> = (self.pages.iter())
            .filter(|(_, p)| {
                (p.late_reload.as_ref())
                    .is_some_and(|l| late(l.since, LEAVE_LIMIT) && l.site.holds(&p.url))
            })
            .map(|(id, _)| id.clone())
            .collect();
        for id in stays {
            self.reload_late(&id);
            changed = true;
        }
        if (self.clear_job.as_ref()).is_some_and(|j| late(j.since, CLEAR_LIMIT)) {
            log::warn!("the browsing data: the engine did not answer in time");
            self.end_clear(false);
            changed = true;
        }
        changed
    }
}

/// The width of `text` in letters of the usual width.
fn letters(text: &str) -> usize {
    text.chars()
        .map(|c| {
            if matches!(c, 'm' | 'w' | 'M' | 'W') {
                2
            } else {
                1
            }
        })
        .sum()
}

/// A site's name in rows of the card, whole: which site it is stands at the end, and a row is cut there. Broken after a
/// dot where it can be. A name of more rows than [`NAME_ROWS`] loses its beginning.
fn name_rows(label: &str) -> Vec<String> {
    let mut rows = Vec::new();
    let mut rest: Vec<char> = label.chars().collect();
    // From the end, so that the rows kept are the ones that say which site it is.
    while letters(&rest.iter().collect::<String>()) > NAME_ROW {
        if rows.len() + 1 == NAME_ROWS {
            while letters(&rest.iter().collect::<String>()) >= NAME_ROW {
                rest.remove(0);
            }
            rest.insert(0, '\u{2026}');
            break;
        }
        let mut from = rest.len();
        while from > 0 && letters(&rest[from - 1..].iter().collect::<String>()) <= NAME_ROW {
            from -= 1;
        }
        let at = (from..rest.len())
            .find(|i| *i > 0 && rest[i - 1] == '.')
            .unwrap_or(from);
        rows.insert(0, rest.split_off(at).into_iter().collect());
    }
    rows.insert(0, rest.into_iter().collect());
    rows
}

fn facts_line(f: &Facts) -> String {
    if !f.waiting.is_empty() {
        return "Counting...".into();
    }
    let cookies = match f.cookies {
        None => "Cookies unknown".to_string(),
        Some(0) => "No cookies".to_string(),
        Some(1) => "1 cookie".to_string(),
        Some(n) => format!("{n} cookies"),
    };
    if f.bytes == 0 {
        return cookies;
    }
    format!("{cookies}, {} stored", size_text(f.bytes))
}
