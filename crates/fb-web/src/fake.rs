//! A web backend with no browser, for the app logic's tests (copied from Flare's `flare-web`): it
//! keeps the views it was asked for (by slot), records every call and lets a test play the browser's
//! part by sending events. A tab's page is recorded by its tab (`Call::Open`, `Call::Close`); an
//! overlay view has calls of its own that name the slot.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::Path;
use std::rc::Rc;

use crate::backend::{
    ClearWhat, ControllerProbe, CookieImport, DownloadControl, ExtChange, FindAsk, ImportCookie,
    KeyFilter, LoadedExtension, Nav, PageBridge, PageLook, PageScripts, RequestFilter, Sink, Slot,
    ViewSink, WebBackend, WebEvent, ZoomRule,
};
use crate::url::PhysRect;

/// One call the window made.
#[derive(Clone, Debug, PartialEq)]
pub enum Call {
    Open {
        tab: String,
        url: String,
        bounds: PhysRect,
        visible: bool,
    },
    Navigate(String, String),
    Go(String, Nav),
    Bounds(String, PhysRect),
    Visible(String, bool),
    /// The parent window moved (the browser was told).
    ParentMoved,
    Capture(String, u64),
    Focus(String),
    FocusView(Slot),
    Close(String),
    /// `suspend` and `resume` of the tab's page.
    Suspend(String),
    Resume(String),
    /// `mute` of the tab's page.
    Muted(String, bool),
    /// `set_link_glance` of the tab's page.
    LinkGlance(String, bool),
    /// `set_background` of the tab's page.
    Background(String, bool),
    /// [`WebBackend::set_working`].
    Working(String, bool),
    /// `set_page_look`: the scheme and the background.
    PageLook(PageLook),
    /// `close_all` (the window is ending).
    CloseAll,
    /// The answer to a download: its id and the file it is saved to (None: refused).
    Download(u64, Option<std::path::PathBuf>),
    /// `answer_permission`: the request's id and whether it was allowed.
    Permission(u64, bool),
    /// `answer_window`: the request's id and the tab that became the window.
    Window(u64, Option<String>),
    /// `answer_extension_window`: as [`Call::Window`], the tab whose overlay it is.
    ExtensionWindow(u64, Option<String>),
    /// A pause, resume or cancel of a download under way.
    DownloadControl(u64, DownloadControl),
    /// A find in the tab's page.
    Find(String, FindAsk),
    Script(String, u64, String),
    /// A script in a view that is not a tab's page.
    ViewScript(Slot, u64, String),
    /// `add_extension` with this folder.
    AddExtension(String),
    /// `list_extensions`.
    ListExtensions,
    /// `enable_extension`: the id and the wish.
    EnableExtension(String, bool),
    /// `remove_extension`.
    RemoveExtension(String),
    /// `import_cookies`: the id and the cookies.
    ImportCookies(u64, Vec<ImportCookie>),
    /// `site_cookies`: the id, the hosts and whether they go.
    SiteCookies(u64, Vec<String>, bool),
    /// `clear_data`: the view, the id, what and the range in seconds.
    ClearData(String, u64, ClearWhat, Option<(f64, f64)>),
    Zoom(String, f64),
    /// A DevTools Protocol call: tab, id, method and params.
    Cdp(String, u64, String, String),
    /// An answer to the bridge's script: tab, context and the script.
    BridgeReply(String, i64, String),
    /// `set_local_watch`.
    LocalWatch(bool),
    /// The app's own site was mapped (host, folder) or unmapped.
    MapSite(String, Option<std::path::PathBuf>),
    /// A view was asked for in a slot that is not a tab's page (an overlay).
    OpenView {
        slot: Slot,
        url: String,
        bounds: PhysRect,
        visible: bool,
    },
    ViewBounds(Slot, PhysRect),
    /// `move_view`: the slot and its new parent window.
    MoveView(Slot, isize),
    ViewVisible(Slot, bool),
    CloseView(Slot),
    /// `set_view_zoom` of an overlay (a page's is `Zoom`).
    ViewZoom(Slot, f64),
    /// `set_view_corners`: the slot and the radius.
    ViewCorners(Slot, f64),
}

/// How a test plays the page's DevTools: method and params in, the answer out.
pub type CdpResponder = Box<dyn FnMut(&str, &str) -> Result<String, String>>;

/// A view as the fake holds it.
#[derive(Clone, Debug, PartialEq)]
pub struct FakeView {
    pub url: String,
    pub bounds: PhysRect,
    pub visible: bool,
    /// Suspended by `suspend` (a resume, a show, a navigation or a script wakes it, as the engine's does).
    pub suspended: bool,
    /// Behind the front tab (`set_background`): its memory target is Low.
    pub background: bool,
    pub muted: bool,
    /// The zoom asked for (`set_view_zoom`), kept as the host keeps it, also before the view is live.
    pub zoom: f64,
    /// The radius of its rounded corners (`set_view_corners`); 0: square.
    pub corners: f64,
    /// Made in the InPrivate profile: its tab is a private one.
    pub in_private: bool,
}

/// What a test sees of the fake from outside (the window owns the fake itself).
#[derive(Default)]
pub struct FakeState {
    pub calls: Vec<Call>,
    pub views: BTreeMap<Slot, FakeView>,
    /// The window each moved view sits in (`move_view`); a view not here is in the window it was made in.
    pub parents: BTreeMap<Slot, isize>,
    /// The window new views are made in (`set_parent`; 0: not said).
    pub window: isize,
    /// Views whose window was destroyed while they were still in it ([`FakeWeb::destroy_window`]).
    pub dead: std::collections::BTreeSet<Slot>,
    /// `move_view` answers false, as an engine that refuses.
    pub refuse_moves: bool,
    /// When set, `open` answers `Failed` instead of making a view.
    pub fail: Option<(String, bool)>,
    /// An engine with no InPrivate profile: a private tab's view fails.
    pub fail_private: bool,
    /// When set, a still answers with this PNG (else None: it could not be taken).
    pub still: Option<Vec<u8>>,
    /// When set, a still is never answered (a page that is hung).
    pub still_silent: bool,
    pub filter: Option<KeyFilter>,
    /// The request filter and the page scripts the window handed over (a test asks them as the engine would).
    pub requests: Option<RequestFilter>,
    pub page_scripts: Option<PageScripts>,
    /// The page bridge the window handed over (PR 14).
    pub bridge: Option<PageBridge>,
    /// The `cdp_click` calls, by id (each is in `calls` as a [`Call::Cdp`] too).
    pub clicks: Vec<u64>,
    /// Answers a DevTools call at once with this (else the call stays unanswered, like a hung page).
    pub cdp: Option<CdpResponder>,
    /// Answers `add_extension` at once with this when a view exists (else the call stays unanswered). With no
    /// view the answer is always an error, as the real engine's is.
    pub extension: Option<Result<LoadedExtension, String>>,
    /// The engine's profile: what `list_extensions` answers (when a view exists), kept up to date by an added
    /// extension, `enable_extension` and `remove_extension`.
    pub installed: Vec<LoadedExtension>,
    /// When set, `list_extensions`, `enable_extension` and `remove_extension` are never answered.
    pub ext_silent: bool,
    /// When set, `suspend` is never answered (a test answers with `say`).
    pub suspend_silent: bool,
    /// The places (in a batch) of the cookies `import_cookies` refuses, as the engine refuses a cookie it cannot set.
    pub cookies_refused: Vec<usize>,
    /// When set, `import_cookies` is never answered.
    pub cookies_silent: bool,
    /// What `site_cookies` answers when a view exists (None: a count of 0).
    pub site_cookies: Option<Result<usize, String>>,
    /// Why `clear_data` fails (None: it does not).
    pub clear_error: Option<String>,
    /// When set, `site_cookies` and `clear_data` are never answered.
    pub clear_silent: bool,
    /// The last `set_page_look` (None: never asked), as the host keeps it for views made later.
    pub look: Option<PageLook>,
    /// The zoom rule the window handed over: a page takes it as it opens and as it goes somewhere.
    pub zoom_rule: Option<ZoomRule>,
}

#[derive(Clone)]
pub struct FakeWeb {
    pub state: Rc<RefCell<FakeState>>,
    sink: Sink,
}

impl FakeWeb {
    pub fn new(sink: Sink) -> Self {
        Self {
            state: Rc::new(RefCell::new(FakeState::default())),
            sink,
        }
    }

    /// Plays the browser: tells the window something.
    pub fn say(&self, e: WebEvent) {
        (self.sink)(e);
    }

    pub fn calls(&self) -> Vec<Call> {
        self.state.borrow().calls.clone()
    }

    /// The page bridge the window handed over (PR 14).
    pub fn bridge(&self) -> Option<PageBridge> {
        self.state.borrow().bridge.clone()
    }

    /// The view of `slot`, as the fake holds it.
    pub fn view(&self, slot: &Slot) -> Option<FakeView> {
        self.state.borrow().views.get(slot).cloned()
    }

    /// A call that makes the page of `slot` do something wakes it when it is suspended, as the engine's does, and
    /// says so with `Resumed`.
    fn wake(&self, slot: &Slot) {
        let woke = {
            let mut s = self.state.borrow_mut();
            s.views
                .get_mut(slot)
                .is_some_and(|v| std::mem::replace(&mut v.suspended, false))
        };
        if woke && slot.is_page() {
            (self.sink)(WebEvent::Resumed {
                tab: slot.owner.clone(),
            });
        }
    }
}

/// The call that closes the view of `slot`: a tab's page is recorded by its tab.
fn close_call(slot: &Slot) -> Call {
    if slot.is_page() {
        Call::Close(slot.owner.clone())
    } else {
        Call::CloseView(slot.clone())
    }
}

impl WebBackend for FakeWeb {
    fn open_view(&mut self, slot: &Slot, url: &str, bounds: PhysRect, visible: bool) {
        let events = ViewSink::new(&self.sink, slot);
        let mut s = self.state.borrow_mut();
        s.calls.push(if slot.is_page() {
            Call::Open {
                tab: slot.owner.clone(),
                url: url.into(),
                bounds,
                visible,
            }
        } else {
            Call::OpenView {
                slot: slot.clone(),
                url: url.into(),
                bounds,
                visible,
            }
        });
        if let Some((why, missing_runtime)) = s.fail.clone() {
            drop(s);
            events.send(|tab| WebEvent::Failed {
                tab,
                why,
                missing_runtime,
            });
            return;
        }
        let in_private = fb_win::private::is_private(&slot.owner);
        if in_private && s.fail_private {
            drop(s);
            events.send(|tab| WebEvent::Failed {
                tab,
                why: "no private view".into(),
                missing_runtime: false,
            });
            return;
        }
        let zoom = match &s.zoom_rule {
            Some(rule) if slot.is_page() => rule(&slot.owner, url),
            _ => 1.0,
        };
        s.dead.remove(slot);
        if s.window != 0 {
            let window = s.window;
            s.parents.insert(slot.clone(), window);
        }
        s.views.insert(
            slot.clone(),
            FakeView {
                url: url.into(),
                bounds,
                visible,
                suspended: false,
                background: slot.is_page() && !visible,
                muted: false,
                zoom,
                corners: 0.0,
                in_private,
            },
        );
        drop(s);
        events.send(|tab| WebEvent::Ready { tab });
    }

    fn navigate(&mut self, tab: &str, url: &str) {
        {
            let mut s = self.state.borrow_mut();
            s.calls.push(Call::Navigate(tab.into(), url.into()));
            let zoom = s.zoom_rule.as_ref().map(|rule| rule(tab, url));
            if let Some(v) = s.views.get_mut(&Slot::page(tab)) {
                v.url = url.into();
                v.zoom = zoom.unwrap_or(v.zoom);
            }
        }
        self.wake(&Slot::page(tab));
    }

    fn go(&mut self, tab: &str, nav: Nav) {
        self.state
            .borrow_mut()
            .calls
            .push(Call::Go(tab.into(), nav));
        self.wake(&Slot::page(tab));
    }

    fn set_view_bounds(&mut self, slot: &Slot, bounds: PhysRect) {
        let mut s = self.state.borrow_mut();
        s.calls.push(if slot.is_page() {
            Call::Bounds(slot.owner.clone(), bounds)
        } else {
            Call::ViewBounds(slot.clone(), bounds)
        });
        if let Some(v) = s.views.get_mut(slot) {
            v.bounds = bounds;
        }
    }

    fn parent_moved(&mut self) {
        self.state.borrow_mut().calls.push(Call::ParentMoved);
    }

    fn set_parent(&mut self, parent: isize) {
        self.state.borrow_mut().window = parent;
    }

    fn move_view(&mut self, slot: &Slot, parent: isize) -> bool {
        let mut s = self.state.borrow_mut();
        s.calls.push(Call::MoveView(slot.clone(), parent));
        if s.views.contains_key(slot) {
            if s.refuse_moves || s.dead.contains(slot) {
                return false;
            }
            s.parents.insert(slot.clone(), parent);
        }
        true
    }

    fn set_view_visible(&mut self, slot: &Slot, visible: bool) {
        let mut s = self.state.borrow_mut();
        s.calls.push(if slot.is_page() {
            Call::Visible(slot.owner.clone(), visible)
        } else {
            Call::ViewVisible(slot.clone(), visible)
        });
        if let Some(v) = s.views.get_mut(slot) {
            v.visible = visible;
            v.suspended &= !visible;
        }
    }

    fn capture_still(&mut self, tab: &str, token: u64) {
        let png = {
            let mut s = self.state.borrow_mut();
            s.calls.push(Call::Capture(tab.into(), token));
            if s.still_silent {
                return;
            }
            s.still.clone()
        };
        (self.sink)(WebEvent::Still {
            tab: tab.into(),
            token,
            png,
        });
    }

    fn focus(&mut self, tab: &str) {
        self.state.borrow_mut().calls.push(Call::Focus(tab.into()));
    }

    fn focus_view(&mut self, slot: &Slot) {
        self.state
            .borrow_mut()
            .calls
            .push(Call::FocusView(slot.clone()));
    }

    fn suspend(&mut self, tab: &str) {
        let ok = {
            let mut s = self.state.borrow_mut();
            s.calls.push(Call::Suspend(tab.into()));
            if s.suspend_silent {
                return;
            }
            match s.views.get_mut(&Slot::page(tab)) {
                // The engine suspends only a hidden page.
                Some(v) if !v.visible => {
                    v.suspended = true;
                    true
                }
                _ => false,
            }
        };
        (self.sink)(WebEvent::Suspended {
            tab: tab.into(),
            ok,
        });
    }

    fn resume(&mut self, tab: &str) {
        self.state.borrow_mut().calls.push(Call::Resume(tab.into()));
        self.wake(&Slot::page(tab));
    }

    fn set_page_look(&mut self, look: PageLook) {
        let mut s = self.state.borrow_mut();
        s.calls.push(Call::PageLook(look));
        s.look = Some(look);
    }

    fn set_working(&mut self, tab: &str, on: bool) {
        self.state
            .borrow_mut()
            .calls
            .push(Call::Working(tab.into(), on));
    }

    fn set_background(&mut self, tab: &str, background: bool) {
        let mut s = self.state.borrow_mut();
        s.calls.push(Call::Background(tab.into(), background));
        if let Some(v) = s.views.get_mut(&Slot::page(tab)) {
            v.background = background;
        }
    }

    fn set_muted(&mut self, tab: &str, muted: bool) {
        let mut s = self.state.borrow_mut();
        s.calls.push(Call::Muted(tab.into(), muted));
        if let Some(v) = s.views.get_mut(&Slot::page(tab)) {
            v.muted = muted;
        }
    }

    fn set_link_glance(&mut self, tab: &str, on: bool) {
        self.state
            .borrow_mut()
            .calls
            .push(Call::LinkGlance(tab.into(), on));
    }

    fn close_view(&mut self, slot: &Slot) {
        let mut s = self.state.borrow_mut();
        s.calls.push(close_call(slot));
        s.views.remove(slot);
        s.parents.remove(slot);
        s.dead.remove(slot);
    }

    fn close_all(&mut self) {
        let mut s = self.state.borrow_mut();
        let slots: Vec<Slot> = s.views.keys().cloned().collect();
        for slot in slots {
            s.calls.push(close_call(&slot));
        }
        s.calls.push(Call::CloseAll);
        s.views.clear();
    }

    fn answer_permission(&mut self, id: u64, allow: bool) {
        self.state
            .borrow_mut()
            .calls
            .push(Call::Permission(id, allow));
    }

    fn answer_window(&mut self, ask: u64, tab: Option<&str>) {
        self.state
            .borrow_mut()
            .calls
            .push(Call::Window(ask, tab.map(str::to_string)));
    }

    fn answer_extension_window(&mut self, ask: u64, tab: Option<&str>) {
        self.state
            .borrow_mut()
            .calls
            .push(Call::ExtensionWindow(ask, tab.map(str::to_string)));
    }

    fn answer_download(&mut self, id: u64, save_to: Option<std::path::PathBuf>) {
        self.state
            .borrow_mut()
            .calls
            .push(Call::Download(id, save_to));
    }

    fn download_control(&mut self, id: u64, control: DownloadControl) {
        self.state
            .borrow_mut()
            .calls
            .push(Call::DownloadControl(id, control));
    }

    fn find(&mut self, tab: &str, ask: FindAsk) {
        let seq = match &ask {
            FindAsk::Start { seq, .. } => *seq,
            _ => 0,
        };
        let none = {
            let mut s = self.state.borrow_mut();
            s.calls.push(Call::Find(tab.into(), ask));
            !s.views.contains_key(&Slot::page(tab))
        };
        // A test plays the engine's counts with `say`; a tab with no view answers at once, as the real one does.
        if none {
            (self.sink)(WebEvent::Found {
                tab: tab.into(),
                seq,
                result: Err("no web view".to_string()),
            });
        }
    }

    fn pump(&mut self) {}

    fn runtime_checked(&mut self, _result: Result<String, String>) {}

    fn controllers(&self) -> usize {
        self.state.borrow().views.len()
    }

    fn set_key_filter(&mut self, filter: KeyFilter) {
        self.state.borrow_mut().filter = Some(filter);
    }

    fn set_request_filter(&mut self, filter: Option<RequestFilter>) {
        self.state.borrow_mut().requests = filter;
    }

    fn set_page_scripts(&mut self, scripts: Option<PageScripts>) {
        self.state.borrow_mut().page_scripts = scripts;
    }

    fn set_page_bridge(&mut self, bridge: Option<PageBridge>) {
        self.state.borrow_mut().bridge = bridge;
    }

    fn set_local_watch(&mut self, on: bool) {
        self.state.borrow_mut().calls.push(Call::LocalWatch(on));
    }

    fn map_site(&mut self, host: &str, folder: Option<&Path>) {
        self.state
            .borrow_mut()
            .calls
            .push(Call::MapSite(host.into(), folder.map(Path::to_path_buf)));
    }

    fn bridge_reply(&mut self, tab: &str, context: i64, js: &str) {
        self.state
            .borrow_mut()
            .calls
            .push(Call::BridgeReply(tab.into(), context, js.into()));
    }

    fn cdp(&mut self, tab: &str, id: u64, method: &str, params: &str) {
        let answer = {
            let mut s = self.state.borrow_mut();
            s.calls
                .push(Call::Cdp(tab.into(), id, method.into(), params.into()));
            if !s.views.contains_key(&Slot::page(tab)) {
                Some(Err("no web view".to_string()))
            } else {
                s.cdp.as_mut().map(|f| f(method, params))
            }
        };
        if let Some(result) = answer {
            (self.sink)(WebEvent::Cdp {
                tab: tab.into(),
                id,
                result,
            });
        }
    }

    fn cdp_click(&mut self, tab: &str, id: u64, method: &str, params: &str) {
        self.state.borrow_mut().clicks.push(id);
        self.cdp(tab, id, method, params);
    }

    fn set_view_zoom(&mut self, slot: &Slot, factor: f64) {
        let mut s = self.state.borrow_mut();
        if let Some(v) = s.views.get_mut(slot) {
            v.zoom = factor;
        }
        s.calls.push(if slot.is_page() {
            Call::Zoom(slot.owner.clone(), factor)
        } else {
            Call::ViewZoom(slot.clone(), factor)
        });
    }

    fn set_zoom_rule(&mut self, rule: ZoomRule) {
        self.state.borrow_mut().zoom_rule = Some(rule);
    }

    fn set_view_corners(&mut self, slot: &Slot, radius: f64) {
        let mut s = self.state.borrow_mut();
        if let Some(v) = s.views.get_mut(slot) {
            v.corners = radius;
        }
        s.calls.push(Call::ViewCorners(slot.clone(), radius));
    }

    fn run_view_script(&mut self, slot: &Slot, id: u64, js: &str) {
        self.state.borrow_mut().calls.push(if slot.is_page() {
            Call::Script(slot.owner.clone(), id, js.into())
        } else {
            Call::ViewScript(slot.clone(), id, js.into())
        });
        self.wake(slot);
    }

    fn add_extension(&mut self, folder: &std::path::Path) {
        let folder = folder.to_string_lossy().into_owned();
        let answer = {
            let mut s = self.state.borrow_mut();
            s.calls.push(Call::AddExtension(folder.clone()));
            if s.views.is_empty() {
                Some(Err("no web view".to_string()))
            } else {
                s.extension.clone()
            }
        };
        if let Some(result) = answer {
            if let Ok(ext) = &result {
                let mut s = self.state.borrow_mut();
                s.installed.retain(|e| e.id != ext.id);
                s.installed.push(ext.clone());
            }
            (self.sink)(WebEvent::Extension { folder, result });
        }
    }

    fn list_extensions(&mut self) {
        let answer = {
            let mut s = self.state.borrow_mut();
            s.calls.push(Call::ListExtensions);
            if s.ext_silent {
                None
            } else if s.views.is_empty() {
                Some(Err("no web view".to_string()))
            } else {
                Some(Ok(s.installed.clone()))
            }
        };
        if let Some(r) = answer {
            (self.sink)(WebEvent::Extensions(r));
        }
    }

    fn enable_extension(&mut self, id: &str, enabled: bool) {
        let answer = {
            let mut s = self.state.borrow_mut();
            s.calls.push(Call::EnableExtension(id.into(), enabled));
            if s.ext_silent {
                None
            } else {
                match s.installed.iter_mut().find(|e| e.id == id) {
                    Some(e) => {
                        e.enabled = enabled;
                        Some(Ok(()))
                    }
                    None => Some(Err("no such extension".to_string())),
                }
            }
        };
        if let Some(result) = answer {
            (self.sink)(WebEvent::ExtensionChanged {
                id: id.into(),
                change: ExtChange::Enabled(enabled),
                result,
            });
        }
    }

    fn remove_extension(&mut self, id: &str) {
        let answer = {
            let mut s = self.state.borrow_mut();
            s.calls.push(Call::RemoveExtension(id.into()));
            if s.ext_silent {
                None
            } else {
                let before = s.installed.len();
                s.installed.retain(|e| e.id != id);
                Some(if s.installed.len() < before {
                    Ok(())
                } else {
                    Err("no such extension".to_string())
                })
            }
        };
        if let Some(result) = answer {
            (self.sink)(WebEvent::ExtensionChanged {
                id: id.into(),
                change: ExtChange::Removed,
                result,
            });
        }
    }

    fn import_cookies(&mut self, id: u64, cookies: Vec<ImportCookie>) {
        let answer = {
            let mut s = self.state.borrow_mut();
            let n = cookies.len();
            s.calls.push(Call::ImportCookies(id, cookies));
            if s.cookies_silent {
                None
            } else if s.views.is_empty() {
                Some(Err("no web view yet".to_string()))
            } else {
                let refused: Vec<usize> = s
                    .cookies_refused
                    .iter()
                    .copied()
                    .filter(|i| *i < n)
                    .collect();
                Some(Ok(CookieImport {
                    added: n - refused.len(),
                    lasting: n - refused.len(),
                    refused,
                }))
            }
        };
        if let Some(result) = answer {
            (self.sink)(WebEvent::CookiesImported { id, result });
        }
    }

    fn site_cookies(&mut self, id: u64, hosts: &[String], remove: bool) {
        let answer = {
            let mut s = self.state.borrow_mut();
            s.calls.push(Call::SiteCookies(id, hosts.to_vec(), remove));
            if s.clear_silent {
                None
            } else if s.views.is_empty() {
                Some(Err("no web view yet".to_string()))
            } else {
                Some(s.site_cookies.clone().unwrap_or(Ok(0)))
            }
        };
        if let Some(result) = answer {
            (self.sink)(WebEvent::SiteCookies { id, result });
        }
    }

    fn clear_data(&mut self, tab: &str, id: u64, what: ClearWhat, range: Option<(f64, f64)>) {
        let answer = {
            let mut s = self.state.borrow_mut();
            s.calls.push(Call::ClearData(tab.into(), id, what, range));
            if s.clear_silent {
                None
            } else if !s.views.contains_key(&Slot::page(tab)) {
                Some(Err("no web view yet".to_string()))
            } else {
                Some(s.clear_error.clone().map_or(Ok(()), Err))
            }
        };
        if let Some(result) = answer {
            (self.sink)(WebEvent::DataCleared { id, result });
        }
    }

    fn probe_view(&self, slot: &Slot) -> Option<ControllerProbe> {
        let s = self.state.borrow();
        s.views.get(slot).map(|v| ControllerProbe {
            bounds: v.bounds,
            visible: v.visible,
            url: v.url.clone(),
            autofill: true,
            suspended: v.suspended,
            memory_low: slot.is_page() && v.background,
            muted: v.muted,
            in_private: v.in_private,
            zoom_milli: (v.zoom * 1000.0).round() as u32,
            ..ControllerProbe::default()
        })
    }
}

impl FakeWeb {
    /// The app destroyed the window `window`: a view still in it is dead, as the engine's is.
    pub fn destroy_window(&self, window: isize) {
        let mut s = self.state.borrow_mut();
        let dead: Vec<Slot> = s
            .parents
            .iter()
            .filter(|(_, w)| **w == window)
            .map(|(slot, _)| slot.clone())
            .collect();
        s.dead.extend(dead);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn move_view_keeps_the_view_and_records_its_new_parent() {
        let mut web = FakeWeb::new(Arc::new(|_| {}));
        let slot = Slot::page("t1");
        web.open("t1", "https://a.example/", PhysRect::default(), true);
        let before = web.view(&slot);
        web.move_view(&slot, 7);
        assert_eq!(web.view(&slot), before, "not made again");
        assert_eq!(web.state.borrow().parents.get(&slot), Some(&7));
        assert!(web.calls().contains(&Call::MoveView(slot.clone(), 7)));
    }

    #[test]
    fn move_view_of_a_slot_with_no_view_does_nothing() {
        let mut web = FakeWeb::new(Arc::new(|_| {}));
        web.move_view(&Slot::page("t9"), 7);
        assert!(web.state.borrow().parents.is_empty());
        assert!(web.view(&Slot::page("t9")).is_none());
    }
}
