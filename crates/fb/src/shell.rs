//! The app's logic for its one tab, with no Slint and no COM: it holds the engine behind
//! [`WebBackend`] (build rule 13), takes the engine's events in and says what the window shows.
//! The glue in `main.rs` applies its answers to the Slint window. Unit tests drive it with the
//! fake backend.

use fb_web::url::PhysRect;
use fb_web::{WebBackend, WebEvent};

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

pub struct Shell {
    web: Box<dyn WebBackend>,
    /// Downloads are refused, not asked (the e2e: tests never write to the Downloads folder).
    refuse_downloads: bool,
    page: PageState,
    bounds: PhysRect,
}

impl Shell {
    pub fn new(web: Box<dyn WebBackend>, refuse_downloads: bool) -> Self {
        Self {
            web,
            refuse_downloads,
            page: PageState::default(),
            bounds: PhysRect::default(),
        }
    }

    /// Opens the tab's page at `url`, in the page area `bounds`.
    pub fn open(&mut self, url: &str, bounds: PhysRect) {
        self.bounds = bounds;
        self.page.url = url.to_string();
        self.web.open(TAB, url, bounds, true);
    }

    /// Sends the tab to `url` (a second launch's address).
    pub fn navigate(&mut self, url: &str) {
        self.web.navigate(TAB, url);
    }

    /// The page area moved or changed size.
    pub fn place(&mut self, bounds: PhysRect) {
        if bounds != self.bounds {
            self.bounds = bounds;
            self.web.set_bounds(TAB, bounds);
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
            WebEvent::Runtime(r) => self.web.runtime_checked(r),
            WebEvent::Ready { .. } => {
                self.page.ready = true;
                self.page.failed = None;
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
            WebEvent::Loaded { ok, .. } => {
                if ok {
                    self.page.loaded += 1;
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
            | WebEvent::Script { .. }
            | WebEvent::Cdp { .. }
            | WebEvent::View { .. } => {}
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

    #[test]
    fn close_all_lets_every_view_go() {
        let (mut s, fake, _) = shell(false);
        s.open("about:blank", rect(100));
        s.close_all();
        assert_eq!(fake.controllers(), 0);
        assert_eq!(fake.calls().last(), Some(&Call::CloseAll));
    }
}
