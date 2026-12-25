//! The site card under the address field's lock (`docs/site-card.md`): what the site keeps here, "Clear data and
//! reload" and "Forget this site". And Settings' "Clear browsing data", for every site.

use fb_web::ClearWhat;
use fb_web::site::Site;

use super::*;
use crate::downloads::size_text;

/// The cookie and storage calls of the site card have ids from here up to [`TONE_IDS`].
pub const SITE_IDS: u64 = 1 << 50;
/// The longest a site's clear waits for the engine: its pages load again then, and the card says it failed.
const SITE_LIMIT: Duration = Duration::from_secs(15);
/// The longest "Clear browsing data" waits (a large profile takes a while).
const CLEAR_LIMIT: Duration = Duration::from_secs(120);
/// What a site keeps beside its cookies (all but the HTTP cache, which no engine call clears by site).
const STORAGE: &str = "file_systems,indexeddb,local_storage,websql,service_workers,cache_storage";
/// The ranges of "Clear browsing data" in minutes (0: all time), in the order of the page's control.
const RANGES: [i64; 4] = [60, 24 * 60, 7 * 24 * 60, 0];

/// The menu open under the address field: whose, which, and what the card knows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SitePanel {
    pub(super) origin: String,
    pub(super) step: SiteStep,
    facts: Facts,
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
        }
    }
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

    /// The line beside the button.
    pub fn note(&self) -> &'static str {
        match self.state {
            _ if self.confirm => "This cannot be undone.",
            ClearState::Busy => "Clearing...",
            _ if !self.any() => "Nothing is picked.",
            ClearState::Done => "Cleared.",
            ClearState::Failed => "Some data could not be cleared.",
            ClearState::Idle => "",
        }
    }
}

/// The engine's part of a clear, done through a hidden view of its own: every tab may be asleep or a page tab.
#[derive(Debug)]
pub(super) struct ClearJob {
    view: String,
    id: u64,
    what: ClearWhat,
    range_s: Option<(f64, f64)>,
    since: Instant,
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
        let id = self.site_id();
        let sizes: Vec<(u64, &String)> =
            site.origins().iter().map(|o| (self.site_id(), o)).collect();
        let mut panel = SitePanel::new(origin, SiteStep::Card);
        panel.facts.waiting = sizes.iter().map(|(i, _)| *i).chain([id]).collect();
        self.win.site_menu = Some(panel);
        self.web.site_cookies(id, site.hosts(), false);
        for (id, origin) in sizes {
            let params = serde_json::json!({ "origin": origin }).to_string();
            self.web.cdp(&tab, id, "Storage.getUsageAndQuota", &params);
        }
        self.follow_overlay(Instant::now());
    }

    /// The card's rows: the words, the mark, and what a pick does. A row that confirms is always above the row that
    /// led to it, so a double click never confirms.
    fn card_rows(&self, panel: &SitePanel) -> Vec<(String, &'static str, Option<Act>)> {
        let label = Site::of(&panel.origin).map_or(String::new(), |s| s.label().to_string());
        let note = |t: &str| (t.to_string(), "note", None);
        match panel.step {
            SiteStep::Permission(_) => Vec::new(),
            SiteStep::AskClear => vec![
                (format!("Clear data of {label}?"), "head", None),
                note("Signs you out, then reloads"),
                ("Clear data".into(), "check", Some(Act::Start)),
                ("Cancel".into(), "close", Some(Act::Cancel)),
            ],
            SiteStep::AskForget => vec![
                (format!("Forget {label}?"), "head", None),
                note("Data, history, zoom, permissions"),
                note("Signs you out, then reloads"),
                ("Forget".into(), "check", Some(Act::Start)),
                ("Cancel".into(), "close", Some(Act::Cancel)),
            ],
            SiteStep::Card => {
                let busy = self.site_job.is_some();
                let facts = if busy {
                    "Clearing...".to_string()
                } else if self.site_failed.as_ref() == Some(&panel.origin) {
                    "Some data could not be cleared".to_string()
                } else {
                    facts_line(&panel.facts)
                };
                let blocked =
                    (self.shown_tab().and_then(|t| self.pages.get(t))).map_or(0, |p| p.blocked);
                let shield = self.shield.view(&panel.origin, blocked);
                let mut rows = vec![
                    (label, "head", None),
                    note(&facts),
                    note(&match (shield.on && shield.site_on, blocked) {
                        (false, _) => "Ad blocking is off here".to_string(),
                        (true, 1) => "1 request blocked".to_string(),
                        (true, n) => format!("{n} requests blocked"),
                    }),
                ];
                rows.extend(self.site_permissions().iter().map(|i| note(&i.label())));
                if !busy {
                    rows.push((
                        "Clear data and reload".into(),
                        "reload",
                        Some(Act::AskClear),
                    ));
                    rows.push(("Forget this site".into(), "close", Some(Act::AskForget)));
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
        let (Some(site), Some(tab), None) = (
            Site::of(origin),
            self.shown_tab().map(String::from),
            &self.site_job,
        ) else {
            return;
        };
        self.site_failed = None;
        // A tab's own storage goes with a script in it: no engine call reaches it.
        let open: Vec<String> = (self.pages.iter())
            .filter(|(id, p)| site.holds(&p.committed) && self.has_view(id))
            .map(|(id, _)| id.clone())
            .collect();
        for id in open {
            self.own_seq += 1;
            self.web.run_quiet_script(
                &id,
                self.own_seq,
                "try { sessionStorage.clear() } catch (e) {}",
            );
        }
        let id = self.site_id();
        let stores: Vec<(u64, String)> = site
            .origins()
            .iter()
            .map(|o| (self.site_id(), o.clone()))
            .collect();
        // The job is there before the first answer.
        self.site_job = Some(SiteJob {
            waiting: stores.iter().map(|(i, _)| *i).chain([id]).collect(),
            site: site.clone(),
            origin: origin.to_string(),
            forget,
            failed: false,
            since: Instant::now(),
        });
        self.web.site_cookies(id, site.hosts(), true);
        for (id, origin) in stores {
            let params = serde_json::json!({ "origin": origin, "storageTypes": STORAGE });
            self.web
                .cdp(&tab, id, "Storage.clearDataForOrigin", &params.to_string());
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
        let Some(job) = &mut self.site_job else {
            return false;
        };
        if !job.waiting.remove(&id) {
            return false;
        }
        if let Err(why) = result {
            log::warn!("a site's data could not all be cleared: {why}");
            job.failed = true;
        }
        if job.waiting.is_empty() {
            self.finish_site_job();
        }
        true
    }

    /// The engine is done with the site, or did not answer in time: the app's own records of it go, and its open pages
    /// load again.
    fn finish_site_job(&mut self) {
        let Some(job) = self.site_job.take() else {
            return;
        };
        let site = &job.site;
        if job.forget {
            self.lib.forget_site(site);
            self.perms.forget(site.origins());
            self.flush_perms();
            self.closed.retain(|c| !site.holds(&c.tab.url));
            self.drop_zooms(|s| !site.origins().iter().any(|o| o == s));
        }
        let open: Vec<String> = (self.pages.iter())
            .filter(|(id, p)| site.holds(&p.committed) && self.has_view(id))
            // On its way to another site: it is left alone.
            .filter(|(_, p)| !p.loading || site.holds(&p.url))
            .map(|(id, _)| id.clone())
            .collect();
        for id in open {
            if job.forget
                && let Some(p) = self.pages.get_mut(&id)
            {
                p.quiet_load = Some(p.nav);
            }
            self.web.go(&id, Nav::Reload);
        }
        if job.failed {
            self.site_failed = Some(job.origin);
            return;
        }
        let back = self.win_id;
        for id in self.windows() {
            if self.select(id)
                && (self.win.site_menu.as_ref())
                    .is_some_and(|p| p.step == SiteStep::Card && site.holds(&p.origin))
            {
                self.close_site_menu();
            }
        }
        self.select(back);
    }

    // ---- clear browsing data ----

    /// Ctrl+Shift+Delete: the settings tab at "Clear browsing data".
    pub(super) fn open_clear(&mut self) -> Vec<UiAct> {
        self.clear.confirm = false;
        let mut acts = self.open_page(InternalPage::Shield);
        acts.push(UiAct::ShowClear);
        acts
    }

    /// The page came up: as new, unless a clear runs.
    pub(super) fn reset_clear(&mut self) {
        if self.clear.state != ClearState::Busy {
            self.clear = ClearForm::default();
        }
    }

    /// The page's controls: "range" and "pick" (with a place), "ask", "yes" and "cancel".
    pub fn clear_act(&mut self, op: &str, index: usize) {
        if self.clear.state == ClearState::Busy {
            return;
        }
        let asked = std::mem::take(&mut self.clear.confirm);
        match op {
            "range" if index < RANGES.len() => self.clear.range = index,
            "pick" if index < self.clear.picks.len() => {
                self.clear.picks[index] = !self.clear.picks[index];
            }
            "ask" => self.clear.confirm = self.clear.any(),
            "yes" if asked => return self.clear_now(),
            _ => {}
        }
        self.clear.state = ClearState::Idle;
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
        };
        if what == ClearWhat::default() {
            self.clear.state = ClearState::Done;
            return;
        }
        self.clear.state = ClearState::Busy;
        let view = self.win.tabs.reserve_id();
        self.clear_job = Some(ClearJob {
            view: view.clone(),
            id: self.site_id(),
            what,
            range_s: from.map(|f| (f as f64 / 1000.0, to as f64 / 1000.0)),
            since: Instant::now(),
        });
        // No address: the view is sent nowhere.
        self.web.open(&view, "", self.win.bounds, false);
    }

    /// The events of the clear's own view, and its answer. True: `e` was one.
    pub(super) fn clear_event(&mut self, e: &WebEvent) -> bool {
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
        }
        self.clear.state = if ok {
            ClearState::Done
        } else {
            ClearState::Failed
        };
    }

    /// An engine that does not answer is given up on. True when something changed.
    pub(super) fn site_tick(&mut self, now: Instant) -> bool {
        let late = |since: Instant, limit| now.saturating_duration_since(since) >= limit;
        let mut changed = false;
        if let Some(job) = &mut self.site_job
            && late(job.since, SITE_LIMIT)
        {
            log::warn!("a site's data: the engine did not answer in time");
            job.failed = true;
            self.finish_site_job();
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
