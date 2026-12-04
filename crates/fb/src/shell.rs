//! The app's logic for its one tab, with no Slint and no COM: it holds the engine behind
//! [`WebBackend`] (build rule 13), takes the engine's events in and says what the window shows.
//! The glue in `main.rs` applies its answers to the Slint window. Unit tests drive it with the
//! fake backend.
//!
//! The extension probe (PR 2): with an extension to load, the page first opens `about:blank`, the
//! extension is added once the view exists, and only then does the page go to its address, so the
//! extension's content scripts see the first real page. With `--ext-popup`, the extension's popup then
//! opens in an overlay view above the page, once the page has loaded. When the engine does not answer
//! within [`EXT_TIMEOUT`], the page goes to its address anyway and the state says why.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use fb_web::url::PhysRect;
use fb_web::{LoadedExtension, Slot, WebBackend, WebEvent};

/// The one tab of the skeleton (tabs come with PR 3).
pub const TAB: &str = "t1";

/// What the window is to do after an event.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UiAct {
    /// Show this title in the title bar.
    Title(String),
}

/// What the page has said so far (read by the e2e hook).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PageState {
    /// The view exists.
    pub ready: bool,
    pub url: String,
    pub title: String,
    /// Loads that ended well.
    pub loaded: u32,
    /// Why the view could not be made, when it could not.
    pub failed: Option<String>,
}

/// The extension the probe loads, as the command line and its manifest give it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExtPlan {
    /// The unpacked extension's folder (absolute).
    pub folder: PathBuf,
    /// The popup page inside the extension (`popup.html`), from the manifest.
    pub popup: Option<String>,
    /// Open the popup once the page has loaded.
    pub open_popup: bool,
    /// Why the manifest was refused, when it was (the engine is asked anyway and says its own reason).
    pub manifest_error: Option<String>,
}

/// What became of the extension.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExtState {
    /// The engine was asked.
    pub asked: bool,
    pub loaded: Option<LoadedExtension>,
    pub error: Option<String>,
    /// The popup's address, once it was opened.
    pub popup_url: Option<String>,
    /// Why the popup could not be opened (apart from the engine's answer for the extension).
    pub popup_error: Option<String>,
}

/// How long the page waits on `about:blank` for the engine's answer for the extension.
pub const EXT_TIMEOUT: Duration = Duration::from_secs(10);
/// The error the state shows when the engine did not answer in time.
pub const EXT_TIMEOUT_ERROR: &str = "the engine did not answer within 10 s";
/// How many of the e2e's script answers are kept (the newest ids).
const SCRIPTS_KEPT: usize = 8;

/// The popup view's size in device pixels, and its gap to the page's top right corner.
pub const POPUP_W: i32 = 360;
pub const POPUP_H: i32 = 480;
const POPUP_GAP: i32 = 8;

/// Where the popup view sits: the page's top right corner, kept inside the page.
pub fn popup_rect(page: PhysRect) -> PhysRect {
    let w = POPUP_W.min(page.w.max(0));
    let gap_y = POPUP_GAP.min(page.h.max(0));
    let h = POPUP_H.min(page.h.max(0) - gap_y);
    PhysRect {
        x: (page.right() - w - POPUP_GAP).max(page.x),
        y: page.y + gap_y,
        w,
        h,
    }
}

/// The address of a page inside an extension.
pub fn extension_url(id: &str, page: &str) -> String {
    format!("chrome-extension://{id}/{}", page.trim_start_matches('/'))
}

pub struct Shell {
    web: Box<dyn WebBackend>,
    /// Downloads are refused, not asked (the e2e: tests never write to the Downloads folder).
    refuse_downloads: bool,
    page: PageState,
    bounds: PhysRect,
    ext: Option<ExtPlan>,
    ext_state: ExtState,
    /// The page's address while it waits on `about:blank` for the extension.
    held_url: Option<String>,
    /// When the engine was asked to add the extension (for the time-out).
    asked_at: Option<Instant>,
    popup: PageState,
    /// The engine's version, once checked.
    runtime: Option<String>,
    /// The answers of the e2e's scripts, by id.
    scripts: BTreeMap<u64, Result<String, String>>,
}

impl Shell {
    pub fn new(web: Box<dyn WebBackend>, refuse_downloads: bool) -> Self {
        Self {
            web,
            refuse_downloads,
            page: PageState::default(),
            bounds: PhysRect::default(),
            ext: None,
            ext_state: ExtState::default(),
            held_url: None,
            asked_at: None,
            popup: PageState::default(),
            runtime: None,
            scripts: BTreeMap::new(),
        }
    }

    /// The extension to add before the first page loads.
    pub fn with_extension(mut self, plan: ExtPlan) -> Self {
        self.ext = Some(plan);
        self
    }

    /// Opens the tab's page at `url`, in the page area `bounds`. With an extension to add, the page waits
    /// on `about:blank` until the engine has answered.
    pub fn open(&mut self, url: &str, bounds: PhysRect) {
        self.bounds = bounds;
        if self.ext.is_some() {
            self.held_url = Some(url.to_string());
            self.page.url = "about:blank".to_string();
            self.web.open(TAB, "about:blank", bounds, true);
        } else {
            self.page.url = url.to_string();
            self.web.open(TAB, url, bounds, true);
        }
    }

    pub fn ext_plan(&self) -> Option<&ExtPlan> {
        self.ext.as_ref()
    }

    pub fn ext_state(&self) -> &ExtState {
        &self.ext_state
    }

    pub fn popup(&self) -> &PageState {
        &self.popup
    }

    pub fn runtime(&self) -> Option<&str> {
        self.runtime.as_deref()
    }

    pub fn scripts(&self) -> &BTreeMap<u64, Result<String, String>> {
        &self.scripts
    }

    /// Runs one of the e2e's scripts in the page (`overlay` false) or the popup; its answer is kept by id.
    pub fn run_script(&mut self, overlay: bool, id: u64, js: &str) {
        let slot = if overlay {
            Slot::overlay(TAB)
        } else {
            Slot::page(TAB)
        };
        self.web.run_view_script(&slot, id, js);
    }

    /// The page view exists: the extension is added now, if there is one.
    fn ask_extension(&mut self) {
        if let Some(plan) = &self.ext
            && !self.ext_state.asked
        {
            self.ext_state.asked = true;
            self.asked_at = Some(Instant::now());
            let folder = plan.folder.clone();
            self.web.add_extension(&folder);
        }
    }

    /// The held page goes to its address now.
    fn release_held(&mut self) {
        if let Some(url) = self.held_url.take() {
            self.page.url = url.clone();
            self.web.navigate(TAB, &url);
        }
    }

    /// The engine answered for the extension: the page goes to its address. A late answer (after the
    /// time-out) still says what became of the extension.
    fn extension_answered(&mut self, result: Result<LoadedExtension, String>) {
        self.asked_at = None;
        match result {
            Ok(ext) => {
                log::info!("extension added: {} ({})", ext.name, ext.id);
                self.ext_state.loaded = Some(ext);
                self.ext_state.error = None;
            }
            Err(why) => {
                log::error!("the extension was not added: {why}");
                self.ext_state.error = Some(why);
            }
        }
        self.release_held();
    }

    /// Called now and then by the window's timer: when the engine has not answered for the extension within
    /// [`EXT_TIMEOUT`], the page goes to its address and the state says why. True when something changed.
    pub fn tick(&mut self, now: Instant) -> bool {
        let Some(at) = self.asked_at else {
            return false;
        };
        if now.saturating_duration_since(at) < EXT_TIMEOUT {
            return false;
        }
        self.asked_at = None;
        log::error!("the extension: {EXT_TIMEOUT_ERROR}");
        self.ext_state.error = Some(EXT_TIMEOUT_ERROR.to_string());
        self.release_held();
        true
    }

    /// The page loaded after the extension's answer: the popup opens, once, when it was asked for.
    fn maybe_open_popup(&mut self) {
        let (Some(plan), Some(ext)) = (&self.ext, &self.ext_state.loaded) else {
            return;
        };
        if !plan.open_popup
            || self.ext_state.popup_url.is_some()
            || self.ext_state.popup_error.is_some()
            || self.held_url.is_some()
        {
            return;
        }
        let Some(page) = plan.popup.as_deref() else {
            self.ext_state.popup_error = Some("the extension has no popup page".to_string());
            return;
        };
        let url = extension_url(&ext.id, page);
        self.ext_state.popup_url = Some(url.clone());
        self.popup.url = url.clone();
        self.web
            .open_view(&Slot::overlay(TAB), &url, popup_rect(self.bounds), true);
    }

    /// An event of the popup view.
    fn on_popup_event(&mut self, e: WebEvent) {
        match e {
            WebEvent::Ready { .. } => {
                self.popup.ready = true;
                self.popup.failed = None;
            }
            WebEvent::Failed { why, .. } | WebEvent::Gone { why, .. } => {
                log::warn!("the extension popup: {why}");
                self.popup.ready = false;
                self.popup.failed = Some(why);
            }
            WebEvent::Url { url, .. } | WebEvent::SameDocument { url, .. } => self.popup.url = url,
            WebEvent::Title { title, .. } => self.popup.title = title,
            WebEvent::Loaded { ok, .. } => {
                if ok {
                    self.popup.loaded += 1;
                }
            }
            WebEvent::Refused { url, .. } => {
                log::warn!("the popup's navigation was refused");
                self.popup.failed = Some(format!("refused: {url}"));
            }
            // The host holds a download until it is answered: one from the popup is answered as the page's is.
            WebEvent::Download { id, .. } => self.web.answer_download(id, !self.refuse_downloads),
            _ => {}
        }
    }

    /// Sends the tab to `url` (a second launch's address). While the page waits for the extension, the
    /// new address replaces the held one, so the engine's answer does not overwrite it.
    pub fn navigate(&mut self, url: &str) {
        if let Some(held) = &mut self.held_url {
            *held = url.to_string();
        } else {
            self.web.navigate(TAB, url);
        }
    }

    /// The page area moved or changed size: the page view follows, and the popup with it.
    pub fn place(&mut self, bounds: PhysRect) {
        if bounds != self.bounds {
            self.bounds = bounds;
            self.web.set_bounds(TAB, bounds);
            if self.ext_state.popup_url.is_some() {
                self.web
                    .set_view_bounds(&Slot::overlay(TAB), popup_rect(bounds));
            }
        }
    }

    /// The window moved: the engine places its own popups (a select's list) again.
    pub fn parent_moved(&mut self) {
        self.web.parent_moved();
    }

    pub fn page(&self) -> &PageState {
        &self.page
    }

    pub fn web(&self) -> &dyn WebBackend {
        self.web.as_ref()
    }

    /// The window is ending: every view and the browser go now.
    pub fn close_all(&mut self) {
        self.web.close_all();
    }

    /// Takes in one event of the engine.
    pub fn on_event(&mut self, e: WebEvent) -> Vec<UiAct> {
        match e {
            WebEvent::Pump => self.web.pump(),
            WebEvent::Runtime(r) => {
                if let Ok(v) = &r {
                    self.runtime = Some(v.clone());
                }
                self.web.runtime_checked(r);
            }
            WebEvent::Ready { .. } => {
                self.page.ready = true;
                self.page.failed = None;
                self.ask_extension();
            }
            WebEvent::Extension { result, .. } => self.extension_answered(result),
            WebEvent::View { event, .. } => self.on_popup_event(*event),
            WebEvent::Script { id, result } => {
                self.scripts.insert(id, result);
                // Only the newest answers are kept: the state is written on every event.
                while self.scripts.len() > SCRIPTS_KEPT {
                    self.scripts.pop_first();
                }
            }
            WebEvent::Failed {
                why,
                missing_runtime,
                ..
            } => {
                log::error!(
                    "the page could not be made (missing runtime: {missing_runtime}): {why}"
                );
                self.page.ready = false;
                self.page.failed = Some(why);
                let title = if missing_runtime {
                    "The Microsoft Edge WebView2 Runtime is not installed"
                } else {
                    "The page could not be opened"
                };
                return vec![UiAct::Title(title.to_string())];
            }
            WebEvent::Url { url, .. } | WebEvent::SameDocument { url, .. } => {
                self.page.url = url;
            }
            WebEvent::Title { title, .. } => {
                if title != self.page.title {
                    self.page.title = title.clone();
                    return vec![UiAct::Title(title)];
                }
            }
            WebEvent::Loaded { ok, url, .. } => {
                if ok {
                    self.page.loaded += 1;
                    // The blank page the extension's wait shows never opens the popup.
                    if url != "about:blank" {
                        self.maybe_open_popup();
                    }
                }
            }
            WebEvent::Download { id, .. } => {
                // The skeleton has no downloads list yet (PR 6): the engine saves to the Downloads folder with its
                // own UI. The e2e never saves.
                self.web.answer_download(id, !self.refuse_downloads);
            }
            WebEvent::Gone { why, .. } => {
                // The page's process or the whole browser ended: the page no longer works. Opening it
                // again comes with the tab model (PR 3); the state says it now.
                log::warn!("the page is gone: {why}");
                self.page.ready = false;
                self.page.failed = Some(why);
                // The page's title is no longer shown, so a later page with the same title shows it again.
                self.page.title.clear();
                return vec![UiAct::Title("The page stopped working".to_string())];
            }
            WebEvent::AppLink { scheme, site, .. } => {
                log::info!("an app link ({scheme}) from {site} was not opened");
            }
            WebEvent::Note { note, .. } => {
                log::debug!(
                    "web {:?} {} from {} {}",
                    note.kind(),
                    note.site(),
                    note.from(),
                    note.word()
                );
            }
            WebEvent::Refused { .. } => log::info!("a navigation was refused"),
            WebEvent::Loading { .. }
            | WebEvent::History { .. }
            | WebEvent::Still { .. }
            | WebEvent::Key { .. }
            | WebEvent::Focus { .. }
            | WebEvent::FullScreen { .. }
            | WebEvent::Cdp { .. } => {}
        }
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fb_web::fake::{Call, FakeWeb};
    use std::sync::{Arc, Mutex};

    fn shell(refuse_downloads: bool) -> (Shell, FakeWeb, Arc<Mutex<Vec<WebEvent>>>) {
        let seen: Arc<Mutex<Vec<WebEvent>>> = Arc::default();
        let keep = Arc::clone(&seen);
        let fake = FakeWeb::new(Arc::new(move |e| keep.lock().unwrap().push(e)));
        (
            Shell::new(Box::new(fake.clone()), refuse_downloads),
            fake,
            seen,
        )
    }

    fn rect(w: i32) -> PhysRect {
        PhysRect {
            x: 0,
            y: 36,
            w,
            h: 500,
        }
    }

    #[test]
    fn open_makes_one_visible_view_at_the_page_area() {
        let (mut s, fake, seen) = shell(false);
        s.open("http://127.0.0.1:1/", rect(800));
        assert_eq!(fake.controllers(), 1);
        let p = fake.probe(TAB).expect("a view");
        assert_eq!((p.bounds, p.visible), (rect(800), true));
        let ready = seen.lock().unwrap().remove(0);
        assert!(s.on_event(ready).is_empty());
        assert!(s.page().ready);
    }

    #[test]
    fn the_view_follows_the_page_area_and_only_on_a_change() {
        let (mut s, fake, _) = shell(false);
        s.open("about:blank", rect(800));
        s.place(rect(800));
        s.place(rect(640));
        let bounds: Vec<_> = fake
            .calls()
            .into_iter()
            .filter(|c| matches!(c, Call::Bounds(..)))
            .collect();
        assert_eq!(bounds, [Call::Bounds(TAB.into(), rect(640))]);
        assert_eq!(fake.probe(TAB).unwrap().bounds, rect(640));
    }

    #[test]
    fn a_title_is_shown_once_and_the_url_and_loads_are_kept() {
        let (mut s, _, _) = shell(false);
        let title = || WebEvent::Title {
            tab: TAB.into(),
            title: "fb-e2e boot".into(),
        };
        assert_eq!(
            s.on_event(title()),
            vec![UiAct::Title("fb-e2e boot".into())]
        );
        assert!(s.on_event(title()).is_empty());
        s.on_event(WebEvent::Url {
            tab: TAB.into(),
            url: "http://127.0.0.1:1/b".into(),
        });
        s.on_event(WebEvent::Loaded {
            tab: TAB.into(),
            url: "http://127.0.0.1:1/b".into(),
            ok: true,
            status: "0".into(),
            nav: 1,
        });
        s.on_event(WebEvent::Loaded {
            tab: TAB.into(),
            url: "x".into(),
            ok: false,
            status: "7".into(),
            nav: 2,
        });
        assert_eq!(s.page().url, "http://127.0.0.1:1/b");
        assert_eq!(s.page().title, "fb-e2e boot");
        assert_eq!(s.page().loaded, 1);
    }

    #[test]
    fn a_missing_runtime_is_said_in_the_title() {
        let (mut s, _, _) = shell(false);
        let acts = s.on_event(WebEvent::Failed {
            tab: TAB.into(),
            why: "no runtime".into(),
            missing_runtime: true,
        });
        assert!(matches!(&acts[..], [UiAct::Title(t)] if t.contains("WebView2 Runtime")));
        assert_eq!(s.page().failed.as_deref(), Some("no runtime"));
        assert!(!s.page().ready);
    }

    #[test]
    fn a_lost_page_is_no_longer_ready_and_says_so_in_the_title() {
        let (mut s, _, seen) = shell(false);
        s.open("about:blank", rect(100));
        let ready = seen.lock().unwrap().remove(0);
        s.on_event(ready);
        assert!(s.page().ready);
        let acts = s.on_event(WebEvent::Gone {
            tab: TAB.into(),
            why: "the browser's process ended".into(),
        });
        assert_eq!(acts, vec![UiAct::Title("The page stopped working".into())]);
        assert!(!s.page().ready);
        assert_eq!(
            s.page().failed.as_deref(),
            Some("the browser's process ended")
        );
    }

    #[test]
    fn a_download_is_saved_normally_and_refused_in_the_e2e() {
        for (refuse, want) in [(false, true), (true, false)] {
            let (mut s, fake, _) = shell(refuse);
            s.on_event(WebEvent::Download {
                tab: TAB.into(),
                id: 4,
                file: "a.zip".into(),
                host: "example.com".into(),
            });
            assert!(fake.calls().contains(&Call::Download(4, want)));
        }
    }

    fn plan(open_popup: bool) -> ExtPlan {
        ExtPlan {
            folder: PathBuf::from(r"C:\t\ext"),
            popup: Some("popup.html".into()),
            open_popup,
            manifest_error: None,
        }
    }

    fn ext_shell(open_popup: bool) -> (Shell, FakeWeb, Arc<Mutex<Vec<WebEvent>>>) {
        let (s, fake, seen) = shell(true);
        fake.state.borrow_mut().extension = Some(Ok(LoadedExtension {
            id: "abcdefghijklmnopabcdefghijklmnop".into(),
            name: "probe".into(),
            enabled: true,
        }));
        (s.with_extension(plan(open_popup)), fake, seen)
    }

    /// Feeds every event the fake has said so far into the shell, until it says nothing new.
    fn drain(s: &mut Shell, seen: &Arc<Mutex<Vec<WebEvent>>>) {
        loop {
            let next: Vec<WebEvent> = seen.lock().unwrap().drain(..).collect();
            if next.is_empty() {
                return;
            }
            for e in next {
                s.on_event(e);
            }
        }
    }

    fn loaded(url: &str) -> WebEvent {
        WebEvent::Loaded {
            tab: TAB.into(),
            url: url.into(),
            ok: true,
            status: "0".into(),
            nav: 9,
        }
    }

    #[test]
    fn with_an_extension_the_page_waits_on_blank_until_the_engine_answers() {
        let (mut s, fake, seen) = ext_shell(false);
        s.open("http://127.0.0.1:1/page", rect(800));
        let calls = fake.calls();
        assert!(matches!(&calls[0], Call::Open { url, .. } if url == "about:blank"));
        assert_eq!(s.page().url, "about:blank");
        drain(&mut s, &seen);
        let calls = fake.calls();
        let add = calls
            .iter()
            .position(|c| matches!(c, Call::AddExtension(f) if f == r"C:\t\ext"))
            .expect("the extension is added");
        let nav = calls
            .iter()
            .position(|c| matches!(c, Call::Navigate(_, u) if u == "http://127.0.0.1:1/page"))
            .expect("then the page goes to its address");
        assert!(add < nav);
        assert_eq!(s.ext_state().loaded.as_ref().unwrap().name, "probe");
        assert!(s.ext_state().error.is_none());
        // The popup was not asked for.
        s.on_event(loaded("http://127.0.0.1:1/page"));
        assert!(fake.view(&Slot::overlay(TAB)).is_none());
    }

    #[test]
    fn a_refused_extension_is_said_and_the_page_still_loads() {
        let (s, fake, seen) = shell(true);
        fake.state.borrow_mut().extension = Some(Err("bad manifest".into()));
        let mut s = s.with_extension(plan(true));
        s.open("http://127.0.0.1:1/page", rect(800));
        drain(&mut s, &seen);
        assert_eq!(s.ext_state().error.as_deref(), Some("bad manifest"));
        assert!(fake.calls().contains(&Call::Navigate(
            TAB.into(),
            "http://127.0.0.1:1/page".into()
        )));
        s.on_event(loaded("http://127.0.0.1:1/page"));
        assert!(fake.view(&Slot::overlay(TAB)).is_none());
    }

    #[test]
    fn the_popup_opens_once_after_the_page_loads_in_the_corner() {
        let (mut s, fake, seen) = ext_shell(true);
        s.open("http://127.0.0.1:1/page", rect(800));
        drain(&mut s, &seen);
        assert!(fake.view(&Slot::overlay(TAB)).is_none());
        s.on_event(loaded("http://127.0.0.1:1/page"));
        let v = fake.view(&Slot::overlay(TAB)).expect("the popup view");
        assert_eq!(
            v.url,
            "chrome-extension://abcdefghijklmnopabcdefghijklmnop/popup.html"
        );
        assert_eq!(v.bounds, popup_rect(rect(800)));
        assert!(v.visible);
        drain(&mut s, &seen);
        assert!(s.popup().ready);
        s.on_event(loaded("http://127.0.0.1:1/other"));
        let opens = fake
            .calls()
            .iter()
            .filter(|c| matches!(c, Call::OpenView { .. }))
            .count();
        assert_eq!(opens, 1);
    }

    #[test]
    fn the_popups_events_are_kept_apart_from_the_pages() {
        let (mut s, _, _) = shell(true);
        let wrap = |event: WebEvent| WebEvent::View {
            slot: Slot::overlay(TAB),
            event: Box::new(event),
        };
        s.on_event(wrap(WebEvent::Title {
            tab: TAB.into(),
            title: "popup".into(),
        }));
        s.on_event(wrap(loaded("chrome-extension://x/popup.html")));
        assert_eq!(s.popup().title, "popup");
        assert_eq!(s.popup().loaded, 1);
        assert_eq!(s.page().title, "");
        assert_eq!(s.page().loaded, 0);
        s.on_event(wrap(WebEvent::Refused {
            tab: TAB.into(),
            url: "chrome-extension://x/popup.html".into(),
        }));
        assert!(s.popup().failed.as_deref().unwrap().starts_with("refused"));
    }

    #[test]
    fn scripts_go_to_the_page_or_the_popup_and_their_answers_are_kept() {
        let (mut s, fake, _) = shell(true);
        s.run_script(false, 1, "1+1");
        s.run_script(true, 2, "document.title");
        let calls = fake.calls();
        assert!(calls.contains(&Call::Script(TAB.into(), 1, "1+1".into())));
        assert!(calls.contains(&Call::ViewScript(
            Slot::overlay(TAB),
            2,
            "document.title".into()
        )));
        s.on_event(WebEvent::Script {
            id: 1,
            result: Ok("2".into()),
        });
        assert_eq!(s.scripts().get(&1), Some(&Ok("2".to_string())));
    }

    #[test]
    fn the_runtime_version_is_kept() {
        let (mut s, _, _) = shell(true);
        s.on_event(WebEvent::Runtime(Ok("143.0.1.2".into())));
        assert_eq!(s.runtime(), Some("143.0.1.2"));
    }

    #[test]
    fn the_popup_rect_stays_inside_the_page() {
        let r = popup_rect(rect(800));
        assert_eq!((r.w, r.h), (POPUP_W, POPUP_H));
        assert_eq!(r.right(), 800 - POPUP_GAP);
        assert_eq!(r.y, 36 + POPUP_GAP);
        let tiny = popup_rect(PhysRect {
            x: 10,
            y: 10,
            w: 100,
            h: 50,
        });
        assert!(tiny.x >= 10 && tiny.w <= 100 && tiny.h <= 50);
        // A short page: the popup still ends inside it.
        for h in [0, 5, 50, 300, POPUP_H, POPUP_H + POPUP_GAP - 1] {
            let page = PhysRect {
                x: 0,
                y: 36,
                w: 800,
                h,
            };
            let r = popup_rect(page);
            assert!(r.y >= page.y && r.y + r.h <= page.y + page.h, "{h}: {r:?}");
            assert!(r.x >= page.x && r.right() <= page.right(), "{h}: {r:?}");
        }
        assert_eq!(
            extension_url("abc", "/ui/p.html"),
            "chrome-extension://abc/ui/p.html"
        );
    }

    fn navigations(fake: &FakeWeb) -> Vec<String> {
        fake.calls()
            .into_iter()
            .filter_map(|c| match c {
                Call::Navigate(_, u) => Some(u),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn an_unanswered_extension_times_out_and_the_page_still_loads() {
        // The fake never answers `add_extension` (its `extension` is None), like a hung engine.
        let (s, fake, seen) = shell(true);
        let mut s = s.with_extension(plan(true));
        s.open("http://127.0.0.1:1/page", rect(800));
        drain(&mut s, &seen);
        assert!(s.ext_state().asked);
        assert!(navigations(&fake).is_empty());
        assert!(!s.tick(Instant::now()));
        assert!(navigations(&fake).is_empty());
        assert!(s.tick(Instant::now() + EXT_TIMEOUT + Duration::from_secs(1)));
        assert_eq!(navigations(&fake), ["http://127.0.0.1:1/page"]);
        assert_eq!(s.ext_state().error.as_deref(), Some(EXT_TIMEOUT_ERROR));
        assert_eq!(s.page().url, "http://127.0.0.1:1/page");
        // Only once.
        assert!(!s.tick(Instant::now() + EXT_TIMEOUT * 3));
        // A late answer still says the extension was added, and the page is not sent again.
        s.on_event(WebEvent::Extension {
            folder: r"C:\t\ext".into(),
            result: Ok(LoadedExtension {
                id: "abcdefghijklmnopabcdefghijklmnop".into(),
                name: "probe".into(),
                enabled: true,
            }),
        });
        assert!(s.ext_state().error.is_none());
        assert!(s.ext_state().loaded.is_some());
        assert_eq!(navigations(&fake).len(), 1);
    }

    #[test]
    fn without_an_extension_the_tick_does_nothing() {
        let (mut s, fake, seen) = shell(true);
        s.open("http://127.0.0.1:1/page", rect(800));
        drain(&mut s, &seen);
        assert!(!s.tick(Instant::now() + EXT_TIMEOUT * 2));
        assert!(navigations(&fake).is_empty());
    }

    #[test]
    fn a_second_launchs_address_replaces_the_held_one() {
        let (s, fake, seen) = shell(true);
        let mut s = s.with_extension(plan(false));
        s.open("http://127.0.0.1:1/first", rect(800));
        // The engine has not answered yet: the address is held, not sent.
        s.navigate("http://127.0.0.1:1/second");
        assert!(navigations(&fake).is_empty());
        fake.state.borrow_mut().extension = Some(Ok(LoadedExtension {
            id: "abcdefghijklmnopabcdefghijklmnop".into(),
            name: "probe".into(),
            enabled: true,
        }));
        drain(&mut s, &seen);
        assert_eq!(navigations(&fake), ["http://127.0.0.1:1/second"]);
        // After the wait, an address goes straight to the page.
        s.navigate("http://127.0.0.1:1/third");
        assert_eq!(
            navigations(&fake).last().unwrap(),
            "http://127.0.0.1:1/third"
        );
    }

    #[test]
    fn a_download_from_the_popup_is_answered() {
        for (refuse, want) in [(false, true), (true, false)] {
            let (mut s, fake, _) = shell(refuse);
            s.on_event(WebEvent::View {
                slot: Slot::overlay(TAB),
                event: Box::new(WebEvent::Download {
                    tab: TAB.into(),
                    id: 5,
                    file: "a.zip".into(),
                    host: "example.com".into(),
                }),
            });
            assert!(fake.calls().contains(&Call::Download(5, want)));
        }
    }

    #[test]
    fn the_popup_follows_the_page_area() {
        let (mut s, fake, seen) = ext_shell(true);
        s.open("http://127.0.0.1:1/page", rect(800));
        drain(&mut s, &seen);
        // No popup yet: only the page moves.
        s.place(rect(700));
        assert!(
            !fake
                .calls()
                .iter()
                .any(|c| matches!(c, Call::ViewBounds(..)))
        );
        s.on_event(loaded("http://127.0.0.1:1/page"));
        s.place(rect(640));
        assert!(
            fake.calls()
                .contains(&Call::ViewBounds(Slot::overlay(TAB), popup_rect(rect(640))))
        );
        assert_eq!(
            fake.view(&Slot::overlay(TAB)).unwrap().bounds,
            popup_rect(rect(640))
        );
    }

    #[test]
    fn a_missing_popup_page_is_its_own_error_and_said_once() {
        let (s, fake, seen) = shell(true);
        fake.state.borrow_mut().extension = Some(Ok(LoadedExtension {
            id: "abcdefghijklmnopabcdefghijklmnop".into(),
            name: "probe".into(),
            enabled: true,
        }));
        let mut s = s.with_extension(ExtPlan {
            popup: None,
            ..plan(true)
        });
        s.open("http://127.0.0.1:1/page", rect(800));
        drain(&mut s, &seen);
        s.on_event(loaded("http://127.0.0.1:1/page"));
        assert!(s.ext_state().error.is_none());
        assert_eq!(
            s.ext_state().popup_error.as_deref(),
            Some("the extension has no popup page")
        );
        s.on_event(loaded("http://127.0.0.1:1/other"));
        assert!(fake.view(&Slot::overlay(TAB)).is_none());
    }

    #[test]
    fn only_the_newest_script_answers_are_kept() {
        let (mut s, _, _) = shell(true);
        for id in 1..=20 {
            s.on_event(WebEvent::Script {
                id,
                result: Ok(id.to_string()),
            });
        }
        let ids: Vec<u64> = s.scripts().keys().copied().collect();
        assert_eq!(ids, (13..=20).collect::<Vec<_>>());
    }

    #[test]
    fn close_all_lets_every_view_go() {
        let (mut s, fake, _) = shell(false);
        s.open("about:blank", rect(100));
        s.close_all();
        assert_eq!(fake.controllers(), 0);
        assert_eq!(fake.calls().last(), Some(&Call::CloseAll));
    }
}
