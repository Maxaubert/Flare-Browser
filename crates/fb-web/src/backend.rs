//! What the window asks of a web view and what a web view tells the window: the seam between
//! the `fb` app (Slint, tabs) and the WebView2 glue ([`crate::host::WebHost`]). A test world uses
//! [`crate::fake::FakeWeb`] behind the same trait, so the app logic is tested without a browser.
//! The engine is used only through this trait outside `fb-web` (build rule 13), so a switch of
//! engine is one new backend module (spec section 2.3). Copied from Flare's `flare-web`.
//!
//! Everything here runs on the UI thread (WebView2 is single-threaded COM). Nothing blocks: a call
//! that needs the browser starts it and the answer comes back as a [`WebEvent`], posted to the
//! window's message queue (rule 34).

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

pub use crate::slot::{Slot, ViewKind};
use crate::url::{PhysRect, site_of};
#[cfg(doc)]
use crate::url::{permission_word, process_reason_word, process_word, web_error_name};

/// Where events go: the window's `UiMsg` queue. Called on the UI thread, from inside the message
/// loop's dispatch of a WebView2 callback, so it must only queue.
pub type Sink = Arc<dyn Fn(WebEvent) + Send + Sync>;

/// A key the page is about to get, as the accelerator hook sees it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyPress {
    /// The Win32 virtual-key code.
    pub vk: u32,
    /// The key's scan code (0 when a program made the key up) and whether it is an extended key: the physical
    /// key, whatever the layout calls it.
    pub scan: u32,
    pub extended: bool,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    /// Down (a key up is never a chord).
    pub down: bool,
    /// An autorepeat of a key already held (it is not a new press).
    pub repeat: bool,
    /// The key went to an overlay view (an extension popup), not a tab's page.
    pub overlay: bool,
}

/// Decides, at once, whether the app takes this key from the page (the chord table, the second
/// Escape). The hook cannot wait: WebView2 needs the answer before it returns.
pub type KeyFilter = Rc<dyn Fn(&KeyPress) -> bool>;

/// The zoom a tab's page at an address starts with (1 is 100 %). The host asks as a document commits, inside the
/// engine's callback, so it must answer at once.
pub type ZoomRule = Rc<dyn Fn(&str, &str) -> f64>;

/// What kind of thing a page asks the network for, as the request filter sees it. A tab's own page (its main
/// frame's document) is never asked about: only what the page loads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResourceKind {
    /// The document of a frame inside the page.
    SubFrame,
    Script,
    Image,
    Stylesheet,
    Font,
    Media,
    /// `XMLHttpRequest` and `fetch`.
    Xhr,
    WebSocket,
    /// A `navigator.sendBeacon`, a hyperlink ping or a CSP report.
    Ping,
    Other,
}

impl ResourceKind {
    /// The name filter lists use for it (`$script`, `$xmlhttprequest`, ...).
    pub fn word(self) -> &'static str {
        match self {
            ResourceKind::SubFrame => "sub_frame",
            ResourceKind::Script => "script",
            ResourceKind::Image => "image",
            ResourceKind::Stylesheet => "stylesheet",
            ResourceKind::Font => "font",
            ResourceKind::Media => "media",
            ResourceKind::Xhr => "xmlhttprequest",
            ResourceKind::WebSocket => "websocket",
            ResourceKind::Ping => "ping",
            ResourceKind::Other => "other",
        }
    }
}

/// A request a page is about to make.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WebRequest<'a> {
    /// Where it goes.
    pub url: &'a str,
    /// The address of the tab's page that makes it (the top document).
    pub page: &'a str,
    pub kind: ResourceKind,
    /// The HTTP method in lower case (`get`, `post`).
    pub method: &'a str,
}

/// Decides, at once, whether a request of a tab's page is blocked (true) or goes ahead. Called on the UI thread
/// inside the engine's callback for every request (spec section 9): it must answer in microseconds and must not
/// reach into the window's state (the callback may come while the window is busy). A blocked request gets an empty
/// error answer and the tab is told ([`WebEvent::Blocked`]).
pub type RequestFilter = Rc<dyn Fn(&WebRequest<'_>) -> bool>;

/// What the app adds to the pages of tabs (the ad blocker's hide rules and scriptlets). Asked at once, on the UI
/// thread, under the same rules as [`RequestFilter`].
pub trait PageScripter {
    /// The script for the documents of a tab's page at `url`, or None. Asked once per navigation of the page; the
    /// script runs in the page's main world as each document is made, in every frame, so it must check `location`
    /// itself.
    fn script(&self, url: &str) -> Option<String>;
    /// The script that hides what the page at `url` holds, by the class names and ids its document has once it is
    /// parsed (the lists' generic rules), or None. Asked when the main frame's document has loaded; the script is
    /// run in it once.
    fn hides(&self, url: &str, classes: &[String], ids: &[String]) -> Option<String>;
}

/// The window's [`PageScripter`].
pub type PageScripts = Rc<dyn PageScripter>;

/// Why an extension call or a cookie call failed when no view of the person's own profile is live.
pub const NO_NORMAL_VIEW: &str = "no web view yet";

/// The name of the isolated world the bridge's scripts run in (PR 14). The page's own scripts never see it.
pub const BRIDGE_WORLD: &str = "fb-bridge";
/// The function the bridge's world has to talk to the app: `fbBridge(text)` (a CDP binding in that world only, so a
/// page's own scripts cannot call it).
pub const BRIDGE_BINDING: &str = "fbBridge";

/// A script the app puts into the documents of tabs' pages at some addresses, in an isolated world of its own
/// ([`BRIDGE_WORLD`]), with [`BRIDGE_BINDING`] as its way to the app (PR 14: the Chrome Web Store's own button). Its
/// calls come back as `WebEvent::Bridge`; the app answers with `WebBackend::bridge_reply`. Asked on the UI thread.
pub trait PageBridger {
    /// The script for the documents of a tab's page at `url`, or None. Asked at each navigation of the page's main
    /// frame (to turn the binding on or off) and when a main-frame document's DOM is loaded, where it then runs once,
    /// in the main frame only. It should still check `location` and `window.top` itself.
    fn script(&self, url: &str) -> Option<String>;
}

/// The window's [`PageBridger`].
pub type PageBridge = Rc<dyn PageBridger>;

/// The SameSite of a cookie the app puts in the engine (the import, `WebBackend::import_cookies`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CookieSameSite {
    None,
    Lax,
    Strict,
    /// The source had no word for it: the engine's own default (Lax).
    Unspecified,
}

/// A cookie from another browser, for `WebBackend::import_cookies`. `host` is as the cookie jar keeps it: a leading
/// dot makes it a domain cookie, none a cookie of that host only. `expires` is Unix seconds; None: a session cookie.
/// The value is a secret: `Debug` never prints it, and nothing logs it.
#[derive(Clone, PartialEq)]
pub struct ImportCookie {
    pub host: String,
    pub name: String,
    pub value: String,
    pub path: String,
    pub expires: Option<f64>,
    pub secure: bool,
    pub http_only: bool,
    pub same_site: CookieSameSite,
}

impl std::fmt::Debug for ImportCookie {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ImportCookie")
            .field("host", &self.host)
            .field("value", &"<hidden>")
            .finish_non_exhaustive()
    }
}

/// What `WebBackend::clear_data` clears.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ClearWhat {
    /// The engine's own history (the app keeps its own in `browser.db`).
    pub history: bool,
    pub cookies: bool,
    /// The files kept from pages.
    pub cache: bool,
    /// The engine's own list of downloads (the app keeps its own in `browser.db`). The files stay.
    pub downloads: bool,
}

/// A move through the page's history.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Nav {
    Back,
    Forward,
    Reload,
    Stop,
}

/// A permission the window may be asked to grant (`WebEvent::Permission`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum PermissionKind {
    Camera,
    Microphone,
    Location,
    /// Reading the clipboard's text.
    Clipboard,
}

impl PermissionKind {
    /// The fixed word the kind is saved and logged under.
    pub fn word(self) -> &'static str {
        match self {
            Self::Camera => "camera",
            Self::Microphone => "microphone",
            Self::Location => "location",
            Self::Clipboard => "clipboard",
        }
    }

    /// The kind a saved word names.
    pub fn from_word(w: &str) -> Option<Self> {
        [
            Self::Camera,
            Self::Microphone,
            Self::Location,
            Self::Clipboard,
        ]
        .into_iter()
        .find(|k| k.word() == w)
    }
}

/// What an error of a page is ([`WebEvent::Issue`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IssueKind {
    /// `console.error`, a failed `console.assert`, or an error of the engine's own about the page.
    Console,
    /// An exception nothing caught.
    Exception,
    /// A request that failed.
    Request,
}

/// One error of a local page. The words and the address are the page's: never logged.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PageIssue {
    pub kind: IssueKind,
    pub text: String,
    /// Where it happened (a script, or the address that failed), and the line there; empty and 0: not known.
    pub url: String,
    pub line: u32,
}

/// What happened to the errors of a local page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IssueNews {
    /// A new document: the errors so far were the old one's.
    Cleared,
    Add(PageIssue),
    /// So many more came, too fast to be told one by one.
    More(u32),
}

/// What a web view reports.
#[derive(Clone, PartialEq, Eq)]
pub enum WebEvent {
    /// Something finished in the background (the environment or a controller): ask the backend to
    /// `pump`.
    Pump,
    /// The runtime question was answered on a worker (the version, or why not): hand it to
    /// `runtime_checked`.
    Runtime(Result<String, String>),
    /// The tab's controller exists.
    Ready {
        tab: String,
    },
    /// The tab's web view cannot be made. `missing_runtime`: the Edge WebView2 Runtime is not
    /// installed (the window shows the download link).
    Failed {
        tab: String,
        why: String,
        missing_runtime: bool,
    },
    /// A navigation began (allowed ones only), or one of its HTTP redirects. `nav` is the browser's number for it; a
    /// redirect raises this again with the same number (WebView2's "Navigation events" page).
    Loading {
        tab: String,
        url: String,
        nav: u64,
    },
    /// A navigation ended; `nav` is the number `Loading` gave it.
    Loaded {
        tab: String,
        url: String,
        ok: bool,
        status: String,
        nav: u64,
    },
    /// The address changed (history, a script, a redirect).
    Url {
        tab: String,
        url: String,
    },
    /// The address changed inside the same document (a `#fragment`, `history.pushState`): the
    /// browser raises no navigation for it.
    SameDocument {
        tab: String,
        url: String,
    },
    /// A download is waiting for a yes: nothing is saved until `answer_download`. `file` is the name
    /// the browser proposes (never trusted as it is: the app cleans it), `host` where it comes from, `url`
    /// the whole address it comes from.
    Download {
        tab: String,
        id: u64,
        file: String,
        host: String,
        url: String,
    },
    /// A page asked for a permission the window may grant (`PermissionKind`): nothing is allowed until
    /// `answer_permission`. `origin` is the asking origin (`scheme://host[:port]`, http or https, the page's own).
    /// A request of another kind, from another origin or from an app page is denied by the engine and never gets here.
    Permission {
        tab: String,
        id: u64,
        kind: PermissionKind,
        origin: String,
    },
    /// A download the window said yes to moved on: the bytes so far, the size the server gave (None: it
    /// gave none) and its state. Sent at each change of state and now and then while bytes come. A download
    /// belongs to no tab (it outlives its page), so this event is never wrapped by a slot.
    DownloadProgress {
        id: u64,
        received: u64,
        total: Option<u64>,
        state: DownloadState,
    },
    /// What a find in the tab's page has found: the matches and the active one (1 is the first; 0: none),
    /// or why the find could not run. `seq` is the number of the `FindAsk::Start` it answers, so an answer
    /// for an older text can be dropped.
    Found {
        tab: String,
        seq: u64,
        result: Result<FindMatches, String>,
    },
    Title {
        tab: String,
        title: String,
    },
    History {
        tab: String,
        can_back: bool,
        can_forward: bool,
    },
    /// The page asked for a window of its own after the person's click (`target=_blank`, `window.open`): the
    /// app opens `url` as a new tab beside it (spec section 7). A request no click started never gets here.
    /// `behind`: a link clicked with Ctrl or the middle button ([`crate::glance`]), its tab opens behind the page.
    NewTab {
        tab: String,
        url: String,
        behind: bool,
        /// A plain link or `window.open` with an address and no size, place or blank page to write into: it asks for a
        /// tab, not for a window that works with the page. Never for a frame in the page.
        link: bool,
        /// The engine's own request, waiting for [`WebBackend::answer_window`]: the new tab's view given to it keeps
        /// its link to the page (`window.opener`) and what a form sent. None: `url` is all there is.
        ask: Option<u64>,
    },
    /// A request for a window at a page of an enabled extension: the extension's own (`chrome.windows.create`,
    /// `chrome.tabs.create`) or a web page's, which look the same here. Only the engine can tell them apart, so the
    /// view opened for it must be given to `ask` ([`WebBackend::answer_extension_window`]) and never sent to `url`:
    /// the engine then stops a web page's as Chrome does (measured 2026-12-27), and that view's load fails.
    ExtensionWindow {
        tab: String,
        url: String,
        ask: u64,
    },
    /// The person asked for a link in a popup over the page ([`crate::glance`]): `asked` for Alt+click and the
    /// context menu's item, false for a pinned tab's click on a link to another site. `url` is http or https.
    Glance {
        tab: String,
        url: String,
        asked: bool,
    },
    /// The page's icon changed: its PNG bytes, or None when the page has none or it could not be read. `url` is the
    /// page's address when the engine said the icon changed (the bytes come later, and the tab may have gone on to
    /// another site by then): the icon belongs to that address's site.
    Favicon {
        tab: String,
        url: String,
        png: Option<Vec<u8>>,
    },
    /// A navigation to an address that may not open here was cancelled.
    Refused {
        tab: String,
        url: String,
    },
    /// The page went to a link to an app (`bankid:`, `mailto:`): the browser was stopped, and the window may ask the
    /// person whether the app opens it (Flare's rule 252). `uri` is the link as the page gave it, `scheme` its scheme
    /// in lower case ([`crate::url::external_scheme`]), `site` the asking page's site ([`site_of`]).
    AppLink {
        tab: String,
        uri: String,
        scheme: String,
        site: String,
    },
    /// A still of the page (PNG), or None when it could not be taken. `token` is the caller's.
    Still {
        tab: String,
        token: u64,
        png: Option<Vec<u8>>,
    },
    /// The request filter blocked one request of the tab's page.
    Blocked {
        tab: String,
    },
    /// The errors of the tab's page, one this PC serves itself, changed (`set_local_watch`).
    Issue {
        tab: String,
        news: IssueNews,
    },
    /// The page had a key the app took (a chord, or the second Escape).
    Key {
        tab: String,
        key: KeyPress,
    },
    /// The page took or lost the keyboard.
    Focus {
        tab: String,
        has: bool,
    },
    /// The page put an element in full screen (a video's full-screen button, `requestFullscreen`), or left it
    /// (Escape, `exitFullscreen`). The host is to make the page cover the window while `on` holds.
    FullScreen {
        tab: String,
        on: bool,
    },
    /// The person zoomed the tab's page with the wheel or a key the page let be; `url` is the page's address, `percent` its zoom now.
    Zoom {
        tab: String,
        url: String,
        percent: u16,
    },
    /// The engine answered a `suspend` of the tab's page: `ok` when the page is suspended now (level 1 of tab
    /// sleeping, spec section 10.1).
    Suspended {
        tab: String,
        ok: bool,
    },
    /// A suspended page was woken by a call that makes it do something (a navigation, a script, a find, a still,
    /// `resume`): it is awake again.
    Resumed {
        tab: String,
    },
    /// The page began or stopped playing sound (`IsDocumentPlayingAudio`): a tab that plays never sleeps.
    Audio {
        tab: String,
        playing: bool,
    },
    /// The page (or a frame in it) asked to share the screen (`ScreenCaptureStarting`): the engine's own picker comes
    /// next. The engine never says that sharing ended.
    Shares {
        tab: String,
    },
    /// The browser process of the tab ended or the controller was closed under us.
    Gone {
        tab: String,
        why: String,
    },
    /// A script the e2e started answered (JSON text, or an error).
    Script {
        id: u64,
        result: Result<String, String>,
    },
    /// The bridge's script in the tab's page called the app ([`PageBridger`]): its text, and the script's world
    /// (the DevTools execution context) an answer goes to.
    Bridge {
        tab: String,
        context: i64,
        payload: String,
    },
    /// A DevTools Protocol call answered: the result's JSON, or why not. `id` is the caller's.
    Cdp {
        tab: String,
        id: u64,
        result: Result<String, String>,
    },
    /// What a panel's page posted (always inside `WebEvent::View` of its slot).
    Said(String),
    /// An overlay view's document says how big it wants to be (PR 17, [`crate::sizer`]): its preferred content size
    /// in CSS pixels, as Chrome sizes an action popup, and the device pixels per CSS pixel it lays out at
    /// (`devicePixelRatio`, in thousandths). Measured by the app's own script; the numbers are still the page's
    /// layout, so the app clamps them.
    ContentSize {
        tab: String,
        w: u32,
        h: u32,
        dpr_milli: u32,
    },
    /// Something the diagnostics log keeps about a page or the browser (rule 247): sites and fixed words only,
    /// sanitised here in `fb-web`, so no address leaves it for the log.
    Note {
        tab: String,
        note: WebNote,
    },
    /// The engine answered an `add_extension` call for `folder`: the extension as the engine knows it, or
    /// why it was not added.
    Extension {
        folder: String,
        result: Result<LoadedExtension, String>,
    },
    /// The engine's list of the extensions in the profile (`list_extensions`), or why it could not be read.
    Extensions(Result<Vec<LoadedExtension>, String>),
    /// The engine answered an `enable_extension` or `remove_extension` call for the extension `id`.
    ExtensionChanged {
        id: String,
        change: ExtChange,
        result: Result<(), String>,
    },
    /// The engine answered an `import_cookies` call `id`: how many cookies it took, and the places (in the order
    /// given) of the ones it refused, or why none could be tried (no live view).
    CookiesImported {
        id: u64,
        result: Result<CookieImport, String>,
    },
    /// The engine answered a `site_cookies` call `id`: how many cookies the hosts have (before the removal, when it was
    /// one), or why they could not be read or removed.
    SiteCookies {
        id: u64,
        result: Result<usize, String>,
    },
    /// The engine answered a `clear_data` call `id`.
    DataCleared {
        id: u64,
        result: Result<(), String>,
    },
    /// An event of a view that is not a tab's page (an overlay view): the event as a page would say it (its `tab`
    /// is the slot's owner), with the slot it came from. A page's events are never wrapped. See [`addressed`].
    View {
        slot: Slot,
        event: Box<WebEvent>,
    },
}

/// What the engine did with a batch of cookies: the count it took and the places of those it refused.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CookieImport {
    pub added: usize,
    pub refused: Vec<usize>,
    /// The cookies with an expiry in the whole jar after it, as the engine counts them.
    pub lasting: usize,
}

impl WebEvent {
    /// The tab the event is of (an overlay view's: the tab that owns it); None for an event of the app's.
    pub fn tab(&self) -> Option<&str> {
        match self {
            WebEvent::Ready { tab, .. }
            | WebEvent::Failed { tab, .. }
            | WebEvent::Loading { tab, .. }
            | WebEvent::Loaded { tab, .. }
            | WebEvent::Url { tab, .. }
            | WebEvent::SameDocument { tab, .. }
            | WebEvent::Download { tab, .. }
            | WebEvent::Permission { tab, .. }
            | WebEvent::Found { tab, .. }
            | WebEvent::Title { tab, .. }
            | WebEvent::History { tab, .. }
            | WebEvent::NewTab { tab, .. }
            | WebEvent::ExtensionWindow { tab, .. }
            | WebEvent::Glance { tab, .. }
            | WebEvent::Favicon { tab, .. }
            | WebEvent::Refused { tab, .. }
            | WebEvent::AppLink { tab, .. }
            | WebEvent::Still { tab, .. }
            | WebEvent::Blocked { tab, .. }
            | WebEvent::Issue { tab, .. }
            | WebEvent::Key { tab, .. }
            | WebEvent::Focus { tab, .. }
            | WebEvent::FullScreen { tab, .. }
            | WebEvent::Zoom { tab, .. }
            | WebEvent::Suspended { tab, .. }
            | WebEvent::Resumed { tab, .. }
            | WebEvent::Audio { tab, .. }
            | WebEvent::Shares { tab }
            | WebEvent::Gone { tab, .. }
            | WebEvent::Bridge { tab, .. }
            | WebEvent::Cdp { tab, .. }
            | WebEvent::ContentSize { tab, .. }
            | WebEvent::Note { tab, .. } => Some(tab),
            WebEvent::View { slot, .. } => Some(&slot.owner),
            WebEvent::Pump
            | WebEvent::Runtime(_)
            | WebEvent::DownloadProgress { .. }
            | WebEvent::Script { .. }
            | WebEvent::Said(_)
            | WebEvent::CookiesImported { .. }
            | WebEvent::SiteCookies { .. }
            | WebEvent::DataCleared { .. }
            | WebEvent::Extension { .. }
            | WebEvent::Extensions(_)
            | WebEvent::ExtensionChanged { .. } => None,
        }
    }
}

/// The event of the view in `slot`: as it is for a tab's page, wrapped in `WebEvent::View` for any other slot.
pub fn addressed(slot: &Slot, event: WebEvent) -> WebEvent {
    if slot.is_page() {
        event
    } else {
        WebEvent::View {
            slot: slot.clone(),
            event: Box::new(event),
        }
    }
}

/// Where one view's events go: the window's sink, every event addressed by the view's slot.
#[derive(Clone)]
pub struct ViewSink {
    sink: Sink,
    slot: Slot,
}

impl ViewSink {
    pub fn new(sink: &Sink, slot: &Slot) -> Self {
        Self {
            sink: Arc::clone(sink),
            slot: slot.clone(),
        }
    }

    /// Sends the event `make` builds from the view's owner (the event's `tab`).
    pub fn send(&self, make: impl FnOnce(String) -> WebEvent) {
        (self.sink)(addressed(&self.slot, make(self.slot.owner.clone())));
    }
}

/// What a [`WebNote`] is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoteKind {
    /// A page asked for a window of its own; the detail says where it went (`page`) or why it opened
    /// nothing (`refused`, `blocked`, `limit`: [`crate::url::PopupRefusal::word`]).
    Popup,
    /// A navigation the view's rules cancelled before it began.
    NavRefused,
    /// A navigation ended with no page; the detail is the error's name ([`web_error_name`]).
    LoadFailed,
    /// A browser process failed; the detail is the process ([`process_word`]), with its reason and exit code when
    /// the browser says them.
    Process,
    /// The page called `window.close()` and the engine lets it (a page opened it). The view stays: the app closes
    /// the tab, or nothing.
    CloseIgnored,
    /// The page asked for a permission and it was denied; the detail is the permission ([`permission_word`]).
    Permission,
    /// The server's certificate was refused (logged only; the browser's own handling is unchanged); the detail is
    /// the error's name.
    Cert,
    /// A navigation began: one step of the chain of sites a page went through (verbose only).
    Nav,
}

/// One diagnostics note of a view. Its sites are made by [`site_of`] inside [`WebNote::new`], so a note can never
/// carry an address, a path, a query or a page's text, and every other field is a fixed word, a bool or a number.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebNote {
    kind: NoteKind,
    site: String,
    from: String,
    detail: &'static str,
    user: Option<bool>,
    reason: Option<&'static str>,
    exit: Option<i32>,
}

impl WebNote {
    /// A note about the address `url`, reached from the page at `from`. Only the two sites are kept; an empty
    /// address (no page yet, or the browser did not say) keeps an empty site.
    pub fn new(kind: NoteKind, url: &str, from: &str) -> Self {
        let site = |u: &str| {
            if u.is_empty() {
                String::new()
            } else {
                site_of(u)
            }
        };
        Self {
            kind,
            site: site(url),
            from: site(from),
            detail: "",
            user: None,
            reason: None,
            exit: None,
        }
    }

    /// The note's fixed word (an error's or a permission's name, where a pop-up went).
    pub fn detail(mut self, word: &'static str) -> Self {
        self.detail = word;
        self
    }

    /// Whether the person's own click or key started it.
    pub fn user(mut self, user: bool) -> Self {
        self.user = Some(user);
        self
    }

    /// A failed process's reason ([`process_reason_word`]) and exit code.
    pub fn failure(mut self, reason: &'static str, exit: i32) -> Self {
        self.reason = Some(reason);
        self.exit = Some(exit);
        self
    }

    pub fn kind(&self) -> NoteKind {
        self.kind
    }

    pub fn site(&self) -> &str {
        &self.site
    }

    pub fn from(&self) -> &str {
        &self.from
    }

    pub fn word(&self) -> &'static str {
        self.detail
    }

    pub fn reason(&self) -> Option<&'static str> {
        self.reason
    }

    pub fn exit(&self) -> Option<i32> {
        self.exit
    }
}

impl WebEvent {
    /// The variant's name: what a log or a `Debug` prints (never an address or a title).
    pub fn kind(&self) -> &'static str {
        match self {
            WebEvent::Pump => "Pump",
            WebEvent::Runtime(_) => "Runtime",
            WebEvent::Ready { .. } => "Ready",
            WebEvent::Failed { .. } => "Failed",
            WebEvent::Loading { .. } => "Loading",
            WebEvent::Loaded { .. } => "Loaded",
            WebEvent::Url { .. } => "Url",
            WebEvent::SameDocument { .. } => "SameDocument",
            WebEvent::Download { .. } => "Download",
            WebEvent::Permission { .. } => "Permission",
            WebEvent::DownloadProgress { .. } => "DownloadProgress",
            WebEvent::Found { .. } => "Found",
            WebEvent::Title { .. } => "Title",
            WebEvent::History { .. } => "History",
            WebEvent::NewTab { .. } => "NewTab",
            WebEvent::ExtensionWindow { .. } => "ExtensionWindow",
            WebEvent::Glance { .. } => "Glance",
            WebEvent::Favicon { .. } => "Favicon",
            WebEvent::Refused { .. } => "Refused",
            WebEvent::AppLink { .. } => "AppLink",
            WebEvent::Still { .. } => "Still",
            WebEvent::Blocked { .. } => "Blocked",
            WebEvent::Issue { .. } => "Issue",
            WebEvent::Key { .. } => "Key",
            WebEvent::Focus { .. } => "Focus",
            WebEvent::FullScreen { .. } => "FullScreen",
            WebEvent::Zoom { .. } => "Zoom",
            WebEvent::Suspended { .. } => "Suspended",
            WebEvent::Resumed { .. } => "Resumed",
            WebEvent::Audio { .. } => "Audio",
            WebEvent::Shares { .. } => "Shares",
            WebEvent::Gone { .. } => "Gone",
            WebEvent::Script { .. } => "Script",
            WebEvent::Cdp { .. } => "Cdp",
            WebEvent::Bridge { .. } => "Bridge",
            WebEvent::ContentSize { .. } => "ContentSize",
            WebEvent::Said(_) => "Said",
            WebEvent::Note { .. } => "Note",
            WebEvent::Extension { .. } => "Extension",
            WebEvent::Extensions(_) => "Extensions",
            WebEvent::ExtensionChanged { .. } => "ExtensionChanged",
            WebEvent::CookiesImported { .. } => "CookiesImported",
            WebEvent::SiteCookies { .. } => "SiteCookies",
            WebEvent::DataCleared { .. } => "DataCleared",
            WebEvent::View { .. } => "View",
        }
    }
}

impl std::fmt::Debug for WebEvent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "WebEvent::{}", self.kind())
    }
}

/// The state of a download the window said yes to, as the engine says it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DownloadState {
    Running,
    /// Paused by the window ([`DownloadControl::Pause`]); `Resume` goes on.
    Paused,
    Done,
    Cancelled,
    /// It stopped and will not go on by itself; the word says why (`network`, `server`, `file`,
    /// `disk-full`, `blocked`, `shutdown`, `crashed`, `other`).
    Failed(&'static str),
}

impl DownloadState {
    /// It is over: nothing more comes for it.
    pub fn ended(self) -> bool {
        matches!(
            self,
            DownloadState::Done | DownloadState::Cancelled | DownloadState::Failed(_)
        )
    }
}

/// What the window asks of a download that is under way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DownloadControl {
    Pause,
    Resume,
    /// The engine stops it and removes its partial file.
    Cancel,
}

/// A find in the page (Ctrl+F).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FindAsk {
    /// Finds `text` (case ignored), all matches marked, the first active. A new text starts over. `seq` is
    /// the window's number for this find: every answer to it carries it.
    Start {
        text: String,
        seq: u64,
    },
    Next,
    Previous,
    /// Ends the find: the marks go.
    Stop,
}

/// What a find found.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FindMatches {
    pub count: u32,
    /// The active match, 1 for the first; 0 when there is none.
    pub active: u32,
}

/// An extension the engine has added to the profile (spec section 12).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoadedExtension {
    /// The engine's id: the hash of the manifest's `key`, or else of the folder's path. Its pages live at
    /// `chrome-extension://<id>/`.
    pub id: String,
    /// The name as the engine shows it (a `__MSG_` placeholder filled in).
    pub name: String,
    pub enabled: bool,
}

/// What an `enable_extension` or `remove_extension` call asked of the engine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExtChange {
    Enabled(bool),
    Removed,
}

/// What the e2e reads back of a live controller: the facts the browser itself holds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ControllerProbe {
    /// `Controller.Bounds` in the parent's client pixels.
    pub bounds: PhysRect,
    pub visible: bool,
    /// The parent's child windows that belong to a web view: class name and rectangle, in the
    /// parent's client pixels.
    pub child_windows: Vec<(String, PhysRect)>,
    pub url: String,
    pub title: String,
    pub browser_pid: u32,
    /// The browser offers to save passwords and fills them in, and fills in forms.
    pub autofill: bool,
    /// The engine says the page is suspended (`IsSuspended`).
    pub suspended: bool,
    /// The memory target the app set for the page is Low (a page behind the front one, `set_background`).
    pub memory_low: bool,
    /// The engine says the page is silenced (`IsMuted`).
    pub muted: bool,
    /// The page's zoom as the engine has it, in thousandths (1000 is 100 %).
    pub zoom_milli: u32,
    /// The engine says the view's profile is an InPrivate one.
    pub in_private: bool,
}

/// The colour scheme pages are told the person prefers (`prefers-color-scheme`). The app turns "System" into one of
/// these before it asks (look plan P2).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ColorScheme {
    Light,
    #[default]
    Dark,
}

/// How the engine looks to pages: the scheme they are told, and the colour a view shows before its page has painted
/// (and behind the app's own pages). A page of the web with no background of its own is on white ([`PageLook::ground_of`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PageLook {
    pub scheme: ColorScheme,
    /// Red, green, blue. Always opaque: the engine takes no other alpha on Windows.
    pub background: [u8; 3],
}

impl PageLook {
    /// What a page at `url` lies on.
    pub fn ground_of(&self, url: &str) -> [u8; 3] {
        let scheme = url.split(':').next().unwrap_or_default();
        let web = ["http", "https", "file", "chrome-extension", "blob"]
            .iter()
            .any(|s| scheme.eq_ignore_ascii_case(s));
        // The app's own site (`map_site`).
        let own = url.starts_with("https://newtab.fbapp.localhost/");
        if web && !own {
            [0xff; 3]
        } else {
            self.background
        }
    }
}

impl Default for PageLook {
    /// The dark look, the ground of `fb_theme::look::Palette::dark()`.
    fn default() -> Self {
        Self {
            scheme: ColorScheme::Dark,
            background: [0x17, 0x17, 0x17],
        }
    }
}

/// One web view per slot: the page of each tab that has one, and an overlay view above a tab's page
/// (see [`Slot`]). The methods that take a tab act on its page.
pub trait WebBackend {
    /// Makes the tab's page view (asynchronously, the first time also the browser environment) and
    /// opens `url` in it at `bounds`. A view the tab already has is only moved and sent to `url`. A new view with an
    /// empty `url` is sent nowhere until [`WebBackend::navigate`].
    fn open(&mut self, tab: &str, url: &str, bounds: PhysRect, visible: bool) {
        self.open_view(&Slot::page(tab), url, bounds, visible);
    }
    /// Makes the view of `slot` and opens `url` in it, as `open` does a tab's page.
    fn open_view(&mut self, slot: &Slot, url: &str, bounds: PhysRect, visible: bool);
    fn navigate(&mut self, tab: &str, url: &str);
    fn go(&mut self, tab: &str, nav: Nav);
    fn set_bounds(&mut self, tab: &str, bounds: PhysRect) {
        self.set_view_bounds(&Slot::page(tab), bounds);
    }
    fn set_visible(&mut self, tab: &str, visible: bool) {
        self.set_view_visible(&Slot::page(tab), visible);
    }
    fn set_view_bounds(&mut self, slot: &Slot, bounds: PhysRect);
    /// The tab's page asks for a popup on a plain click on a link to another site (a pinned tab), or no longer.
    /// Alt+click needs no call: every page has it.
    fn set_link_glance(&mut self, _tab: &str, _on: bool) {}
    fn set_view_visible(&mut self, slot: &Slot, visible: bool);
    /// The window the pages sit in moved (or changed monitor or size): the browser must be told, or the
    /// popups it draws (a select's list, the IME's candidates, its menus) keep the old screen position.
    fn parent_moved(&mut self) {}
    /// Puts the view of `slot` in another of the app's windows (`parent`, its HWND). The page is not reloaded.
    /// The window it leaves must still exist: a view whose parent went first is dead. The move gives no focus
    /// event, and the caller sets the new bounds. A slot with no view does nothing. False: the engine refused, and
    /// the view stays where it was.
    fn move_view(&mut self, slot: &Slot, parent: isize) -> bool;
    /// The window (its HWND) the views opened from now on are made in.
    fn set_parent(&mut self, _parent: isize) {}
    /// Takes a still of the page; answered by `WebEvent::Still` with the same token.
    fn capture_still(&mut self, tab: &str, token: u64);
    /// Makes the panel view of `slot` ([`Slot::panel`]) and shows `html` in it, a page of the app's own that goes nowhere
    /// else. What it posts comes as `WebEvent::Said`. A panel that is there already is only moved and shown.
    fn open_panel(&mut self, _slot: &Slot, _html: &str, _bounds: PhysRect, _visible: bool) {}
    /// Gives the panel's page a message (JSON). With no page there yet it is lost: the page says when it is ready.
    fn tell_panel(&mut self, _slot: &Slot, _json: &str) {}
    /// [`WebBackend::capture_still`] of a panel; the answer comes as that view's event.
    fn capture_panel(&mut self, _slot: &Slot, _token: u64) {}
    /// A still that is only kept small (the Ctrl+Tab switcher, the tab slide), answered the same way. It may be a
    /// JPEG: the engine encodes one many times faster than the PNG, and while it encodes, calls into it (closing
    /// a view) wait.
    fn capture_picture(&mut self, tab: &str, token: u64) {
        self.capture_still(tab, token);
    }
    /// Gives the page the keyboard.
    fn focus(&mut self, tab: &str);
    /// Gives the view of `slot` (an extension popup) the keyboard.
    fn focus_view(&mut self, slot: &Slot);
    /// Level 1 of tab sleeping (spec section 10.1): asks the engine to suspend the tab's hidden page
    /// (`TrySuspend`): its scripts and timers stop and it may give memory back, the view is kept. Answered by
    /// `WebEvent::Suspended`. A visible page, or a tab with no view, answers `ok: false`.
    fn suspend(&mut self, tab: &str);
    /// Wakes a suspended page (`Resume`). Showing it, navigating it, or running a script in it wakes it too.
    /// Each of these that woke a suspended page sends `WebEvent::Resumed`.
    fn resume(&mut self, tab: &str);
    /// The tab's page is behind the front one (`true`) or is the front one: a page behind gets the memory target
    /// Low (`MemoryUsageTargetLevel`, spec section 10.1). Hiding a page (an overlay over the front one) does not
    /// change it. A new view starts behind when it opens hidden.
    fn set_background(&mut self, tab: &str, background: bool);
    /// An agent works in the tab's page: while it is hidden, its frames, input and pictures go on as if it was shown.
    fn set_working(&mut self, tab: &str, on: bool);
    /// Sets the preferred colour scheme pages are told and the default background colour of every view, now and for
    /// the views made later (look plan P2). The profile has one scheme, so it is the same for all views.
    fn set_page_look(&mut self, look: PageLook);
    /// Silences the tab's page or gives it its sound back (the tab menu; a closed tab's view that stays on the
    /// screen for a moment). The view keeps it: one not live yet takes it as it goes live.
    fn set_muted(&mut self, tab: &str, muted: bool);
    /// Closes and frees the tab's page view. The browser environment goes with the last view.
    fn close(&mut self, tab: &str) {
        self.close_view(&Slot::page(tab));
    }
    /// Closes and frees the view of `slot`, as `close` does a tab's page.
    fn close_view(&mut self, slot: &Slot);
    /// Closes every view and lets the browser environment go, now (the window is ending). Nothing is
    /// reported after it. Downloads still waiting for a yes are cancelled, and so are those under way.
    fn close_all(&mut self);
    /// The answer a `WebEvent::Download` asked for: `Some(path)` saves it to that file (the engine's own
    /// download UI stays hidden; `WebEvent::DownloadProgress` tells how it goes), None refuses it. Unknown ids
    /// are ignored.
    fn answer_download(&mut self, id: u64, save_to: Option<PathBuf>);
    /// The answer a `WebEvent::Permission` asked for: true allows it (for this once: the engine saves nothing),
    /// false denies it. Unknown ids are ignored. A request whose page closed or went to another site is denied by
    /// the engine itself.
    fn answer_permission(&mut self, id: u64, allow: bool);
    /// The answer to a page's request for a window ([`WebEvent::NewTab`]'s `ask`). `tab`: its view, just opened and
    /// not live yet, becomes that window. None, or a view that cannot: the page gets no window (`url` still opens in
    /// the tab, as a page of its own). The page that asked waits, so every request must be answered at once.
    fn answer_window(&mut self, _ask: u64, _tab: Option<&str>) {}
    /// The answer to [`WebEvent::ExtensionWindow`]: the overlay of `tab`, just opened, becomes the window. None: it gets
    /// none. Unlike a page's, a request the engine does not take opens nothing.
    fn answer_extension_window(&mut self, _ask: u64, _tab: Option<&str>) {}
    /// Pauses, resumes or cancels a download under way. Unknown or ended ones are ignored.
    fn download_control(&mut self, id: u64, control: DownloadControl);
    /// A find in the tab's page; answered by `WebEvent::Found` (also later, as the page changes). A tab
    /// with no view, or an engine with no find, answers with an error.
    fn find(&mut self, tab: &str, ask: FindAsk);
    /// Takes in what finished in the background (answers `WebEvent::Pump`).
    fn pump(&mut self);
    /// The runtime check the first open asked for has answered (`WebEvent::Runtime`).
    fn runtime_checked(&mut self, result: Result<String, String>);
    /// How many controllers exist, including ones still being made.
    fn controllers(&self) -> usize;
    /// Where the hook asks whether the app takes a key.
    fn set_key_filter(&mut self, filter: KeyFilter);
    /// Where every request of a tab's page is asked about (set before the first view: views made before it are
    /// not filtered). None: nothing is filtered.
    fn set_request_filter(&mut self, filter: Option<RequestFilter>);
    /// Where a tab's page asks for the script of each address it goes to (set before the first view).
    fn set_page_scripts(&mut self, scripts: Option<PageScripts>);
    /// Where a tab's page asks for the bridge's script of each address it goes to (set before the first view).
    fn set_page_bridge(&mut self, bridge: Option<PageBridge>);
    /// Tabs' pages this PC serves itself are watched for errors ([`WebEvent::Issue`]; set before the first view).
    fn set_local_watch(&mut self, _on: bool) {}

    /// Serves `folder` to every tab's page at `https://<host>/` (a virtual host, no network, cross-origin reads
    /// denied; the engine answers Range requests, so a video seeks). None turns it off. Kept for the views made
    /// later. The new tab page's own files (`ntp_page.rs`) are served this way; no other site can reach the folder.
    fn map_site(&mut self, _host: &str, _folder: Option<&Path>) {}
    /// Runs `js` in the bridge's world of the tab's page, in the context a `WebEvent::Bridge` named (never the
    /// person's gesture). A context that has gone (the page moved on) is let go quietly.
    fn bridge_reply(&mut self, tab: &str, context: i64, js: &str);
    /// Calls a DevTools Protocol method of the tab's page (no debugging port is opened: the call goes
    /// through the controller). `params` is a JSON object; the answer is a `WebEvent::Cdp` with the
    /// caller's `id`, posted from the browser's completion and never waited for. A tab with no view
    /// answers at once with an error.
    fn cdp(&mut self, tab: &str, id: u64, method: &str, params: &str);
    /// [`WebBackend::cdp`] for a call that counts as the person's click in the page (`userGesture`). A window that the
    /// page asks for with that click is refused, as one asked for with no click.
    fn cdp_click(&mut self, tab: &str, id: u64, method: &str, params: &str);
    /// Sets the browser's own zoom of the tab's page.
    fn set_zoom(&mut self, tab: &str, factor: f64) {
        self.set_view_zoom(&Slot::page(tab), factor);
    }
    /// Sets the browser's own zoom of the view in `slot` (PR 17: a toolbar popup taller than the page area is
    /// zoomed out to fit, so nothing of it is cut).
    fn set_view_zoom(&mut self, slot: &Slot, factor: f64);
    /// The zoom each page starts with, for the views made later. Before the first view.
    fn set_zoom_rule(&mut self, rule: ZoomRule);
    /// Rounds the corners of the view in `slot` to `radius` device pixels (a window region on the view's own window, that
    /// follows its box; 0: square again), also of a view that is still being made. PR 17: the toolbar popup's frame; look
    /// plan P4: the inset page card.
    fn set_view_corners(&mut self, _slot: &Slot, _radius: f64) {}
    /// The rounded region the view in `slot` has now, `[left, top, right, bottom]` in its window's pixels (the e2e
    /// reads it). None: no region, or no window known.
    fn view_region(&self, _slot: &Slot) -> Option<[i32; 4]> {
        None
    }
    /// Runs a script in the page; answered by `WebEvent::Script`. The app's own scripts only, never
    /// text from a page or a caller (the e2e hook reads facts of the page with it).
    fn run_script(&mut self, tab: &str, id: u64, js: &str) {
        self.run_view_script(&Slot::page(tab), id, js);
    }
    /// [`WebBackend::run_script`] that is not a click: `run_script` gives the page a user gesture, so a page that
    /// waits for one could open a window. What the app asks a page by itself goes through this.
    fn run_quiet_script(&mut self, tab: &str, id: u64, js: &str) {
        self.run_script(tab, id, js);
    }
    /// Runs a script in the view of `slot`, as `run_script` does in a tab's page. A slot with no view
    /// answers at once with an error.
    fn run_view_script(&mut self, slot: &Slot, id: u64, js: &str);
    /// Adds the unpacked extension in `folder` to the engine's profile (`AddBrowserExtension`); answered by
    /// `WebEvent::Extension`. The profile is reached through a live view, so a call before the first view
    /// is ready answers at once with an error. Pages that loaded before the answer do not get its content
    /// scripts until they load again.
    fn add_extension(&mut self, folder: &Path);
    /// Asks the engine for the extensions in its profile (`GetBrowserExtensions`); answered by
    /// `WebEvent::Extensions`. The engine keeps what was added in earlier runs. The pages of the enabled ones
    /// may then open in an overlay view. Before the first view is ready the answer is an error.
    fn list_extensions(&mut self);
    /// Enables or disables the extension `id` (`Enable`); answered by `WebEvent::ExtensionChanged`. A disabled
    /// extension's pages may no longer open in an overlay view.
    fn enable_extension(&mut self, id: &str, enabled: bool);
    /// Removes the extension `id` from the profile (`Remove`); answered by `WebEvent::ExtensionChanged`. The
    /// engine does not delete its folder: the app does.
    fn remove_extension(&mut self, id: &str);
    /// Puts cookies from another browser in the engine's profile (`AddOrUpdateCookie`, one call each, through a live
    /// view); answered by `WebEvent::CookiesImported` with the same `id`. A session cookie stays a session cookie.
    /// The caller has dropped the expired ones. Before the first view is ready the answer is an error.
    fn import_cookies(&mut self, id: u64, cookies: Vec<ImportCookie>);
    /// Counts the cookies that are sent to one of `hosts` ([`crate::site::cookie_reaches`]), whatever their path or
    /// port, and with `remove` removes them; answered by `WebEvent::SiteCookies`. A cookie still there after the removal
    /// is an error. Names and values are never read. Before the first view is ready the answer is an error.
    fn site_cookies(&mut self, id: u64, hosts: &[String], remove: bool);
    /// Clears the engine's own data of every site, through the live page view of `tab`: what was kept in `range` (from
    /// and to, in seconds since 1970), or all of it. Answered by `WebEvent::DataCleared`; the view must stay until then.
    /// Saved passwords, site storage and settings are never cleared.
    fn clear_data(&mut self, tab: &str, id: u64, what: ClearWhat, range: Option<(f64, f64)>);
    /// The e2e only: the controller's own numbers.
    fn probe(&self, tab: &str) -> Option<ControllerProbe> {
        self.probe_view(&Slot::page(tab))
    }
    fn probe_view(&self, slot: &Slot) -> Option<ControllerProbe>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_of_the_web_is_on_white_and_ours_on_the_look() {
        let l = PageLook::default();
        for web in ["https://a.no/", "HTTP://a.no/", "file:///C:/a.html"] {
            assert_eq!(l.ground_of(web), [255; 3], "{web}");
        }
        for ours in [
            "",
            "about:blank",
            "https://newtab.fbapp.localhost/",
            "data:text/html,x",
        ] {
            assert_eq!(l.ground_of(ours), l.background, "{ours}");
        }
    }
    use crate::fake::{Call, FakeWeb};
    use std::sync::Mutex;

    fn collecting() -> (Sink, Arc<Mutex<Vec<WebEvent>>>) {
        let seen: Arc<Mutex<Vec<WebEvent>>> = Arc::default();
        let keep = Arc::clone(&seen);
        (Arc::new(move |e| keep.lock().unwrap().push(e)), seen)
    }

    #[test]
    fn an_event_prints_its_kind_and_never_its_data() {
        let e = WebEvent::Loaded {
            tab: "t1".into(),
            url: "https://private.example/?token=abc".into(),
            ok: true,
            status: "0".into(),
            nav: 3,
        };
        assert_eq!(format!("{e:?}"), "WebEvent::Loaded");
        let t = WebEvent::Title {
            tab: "t1".into(),
            title: "My bank".into(),
        };
        assert_eq!(format!("{t:?}"), "WebEvent::Title");
        let i = WebEvent::Issue {
            tab: "t1".into(),
            news: IssueNews::Add(PageIssue {
                kind: IssueKind::Console,
                text: "a secret".into(),
                url: "http://localhost:1/?token=abc".into(),
                line: 1,
            }),
        };
        assert_eq!(format!("{i:?}"), "WebEvent::Issue");
        assert_eq!(i.tab(), Some("t1"));
        let s = WebEvent::Still {
            tab: "t1".into(),
            token: 1,
            png: Some(vec![0; 10]),
        };
        assert_eq!(format!("{s:?}"), "WebEvent::Still");
        let r = WebEvent::Runtime(Err("no".into()));
        assert_eq!(format!("{r:?}"), "WebEvent::Runtime");
        let n = WebEvent::Note {
            tab: "t1".into(),
            note: WebNote::new(
                NoteKind::Popup,
                "https://bank.example/login?token=abc",
                "https://shop.example/pay",
            ),
        };
        assert_eq!(format!("{n:?}"), "WebEvent::Note");
        assert_eq!(n.kind(), "Note");
        let a = WebEvent::AppLink {
            tab: "t1".into(),
            uri: "bankid:///?autostarttoken=secret".into(),
            scheme: "bankid".into(),
            site: "bank.example".into(),
        };
        assert_eq!(format!("{a:?}"), "WebEvent::AppLink");
        let n = WebEvent::NewTab {
            tab: "t1".into(),
            url: "https://private.example/?token=abc".into(),
            behind: false,
            link: false,
            ask: None,
        };
        assert_eq!(format!("{n:?}"), "WebEvent::NewTab");
        let f = WebEvent::Favicon {
            tab: "t1".into(),
            url: "https://private.example/?token=abc".into(),
            png: Some(vec![1, 2]),
        };
        assert_eq!(format!("{f:?}"), "WebEvent::Favicon");
        let d = WebEvent::Download {
            tab: "t1".into(),
            id: 1,
            file: "secret-report.pdf".into(),
            host: "bank.example".into(),
            url: "https://bank.example/report?token=abc".into(),
        };
        assert_eq!(format!("{d:?}"), "WebEvent::Download");
        let p = WebEvent::DownloadProgress {
            id: 1,
            received: 5,
            total: None,
            state: DownloadState::Failed("network"),
        };
        assert_eq!(format!("{p:?}"), "WebEvent::DownloadProgress");
        let found = WebEvent::Found {
            tab: "t1".into(),
            seq: 1,
            result: Err("private words".into()),
        };
        assert_eq!(format!("{found:?}"), "WebEvent::Found");
        let z = WebEvent::Zoom {
            tab: "t1".into(),
            url: "https://private.example/?token=abc".into(),
            percent: 125,
        };
        assert_eq!(format!("{z:?}"), "WebEvent::Zoom");
        let c = WebEvent::SiteCookies {
            id: 1,
            result: Err("private words".into()),
        };
        assert_eq!(
            (format!("{c:?}").as_str(), c.tab()),
            ("WebEvent::SiteCookies", None)
        );
        assert_eq!(z.tab(), Some("t1"));
    }

    #[test]
    fn a_note_keeps_the_sites_and_never_the_addresses() {
        let n = WebNote::new(
            NoteKind::LoadFailed,
            "https://alice:pw@Bank.Example:444/acct/42?token=abc#x",
            "https://shop.example/cart?item=7",
        )
        .detail("cert-expired")
        .user(true);
        assert_eq!(n.site(), "bank.example");
        assert_eq!(n.from(), "shop.example");
        assert_eq!(n.word(), "cert-expired");
        let all = format!("{n:?}");
        for secret in ["token", "abc", "acct", "alice", "pw", "cart", "item", "444"] {
            assert!(!all.contains(secret), "{secret} in {all}");
        }
        // No page before it: no `from`. Text that is not an address is never kept as it was.
        let first = WebNote::new(NoteKind::Nav, "my secret words", "");
        assert_eq!(first.site(), "unparsed");
        assert_eq!(first.from(), "");
        let p = WebNote::new(NoteKind::Process, "about:blank", "").failure("crashed", -1);
        assert_eq!((p.reason(), p.exit()), (Some("crashed"), Some(-1)));
    }

    #[test]
    fn the_fake_keeps_one_view_per_tab_and_frees_it_on_close() {
        let (sink, seen) = collecting();
        let mut f = FakeWeb::new(sink);
        let r = PhysRect {
            x: 1,
            y: 2,
            w: 30,
            h: 40,
        };
        f.open("a", "https://a.example/", r, false);
        f.open("b", "https://b.example/", r, true);
        assert_eq!(f.controllers(), 2);
        f.set_bounds("a", PhysRect { w: 99, ..r });
        f.set_visible("a", true);
        let p = f.probe("a").unwrap();
        assert_eq!((p.bounds.w, p.visible), (99, true));
        f.close("a");
        assert_eq!(f.controllers(), 1);
        assert!(f.probe("a").is_none());
        assert_eq!(
            seen.lock()
                .unwrap()
                .iter()
                .map(WebEvent::kind)
                .collect::<Vec<_>>(),
            ["Ready", "Ready"]
        );
        assert!(f.calls().contains(&Call::Close("a".into())));
    }

    #[test]
    fn the_fake_engine_lists_enables_and_removes_what_was_added() {
        let (sink, seen) = collecting();
        let mut f = FakeWeb::new(sink);
        // Before any view the profile cannot be reached.
        f.list_extensions();
        f.open("t1", "about:blank", PhysRect::default(), true);
        let ext = LoadedExtension {
            id: "abcdefghijklmnopabcdefghijklmnop".into(),
            name: "x".into(),
            enabled: true,
        };
        f.state.borrow_mut().extension = Some(Ok(ext.clone()));
        f.add_extension(Path::new(r"C:\e"));
        f.enable_extension(&ext.id, false);
        f.list_extensions();
        f.remove_extension(&ext.id);
        f.remove_extension(&ext.id);
        let seen = seen.lock().unwrap();
        let ext_events: Vec<String> = seen
            .iter()
            .filter_map(|e| match e {
                WebEvent::Extensions(r) => Some(format!(
                    "list {:?}",
                    r.as_ref()
                        .map(|l| l.iter().map(|e| e.enabled).collect::<Vec<_>>())
                )),
                WebEvent::ExtensionChanged { change, result, .. } => {
                    Some(format!("{change:?} {}", result.is_ok()))
                }
                WebEvent::Extension { result, .. } => Some(format!("add {}", result.is_ok())),
                _ => None,
            })
            .collect();
        assert_eq!(
            ext_events,
            [
                "list Err(\"no web view\")",
                "add true",
                "Enabled(false) true",
                "list Ok([false])",
                "Removed true",
                "Removed false",
            ]
        );
    }

    /// A page's events are what they always were; an overlay's name their slot, so nothing that
    /// knows only pages mistakes them for a tab's.
    #[test]
    fn a_pages_events_name_its_tab_and_an_overlays_events_come_wrapped() {
        let (sink, seen) = collecting();
        let mut f = FakeWeb::new(sink);
        let r = PhysRect::default();
        f.open("t1", "https://a.example/", r, true);
        f.open_view(
            &Slot::overlay("t1"),
            "https://a.example/popup.html",
            r,
            true,
        );
        {
            let seen = seen.lock().unwrap();
            assert_eq!(seen[0], WebEvent::Ready { tab: "t1".into() });
            assert_eq!(
                seen[1],
                WebEvent::View {
                    slot: Slot::overlay("t1"),
                    event: Box::new(WebEvent::Ready { tab: "t1".into() }),
                }
            );
            assert_eq!(seen[1].kind(), "View");
        }
        // Closing the tab's page leaves its overlay; each closes on its own.
        f.close("t1");
        assert_eq!(f.controllers(), 1);
        assert!(f.probe("t1").is_none() && f.probe_view(&Slot::overlay("t1")).is_some());
        f.close_all();
        assert_eq!(f.controllers(), 0);
        let closes: Vec<_> = f
            .calls()
            .into_iter()
            .filter(|c| matches!(c, Call::Close(_) | Call::CloseView(_)))
            .collect();
        assert_eq!(
            closes,
            [
                Call::Close("t1".into()),
                Call::CloseView(Slot::overlay("t1")),
            ]
        );
    }

    #[test]
    fn a_failing_fake_makes_no_view() {
        let (sink, seen) = collecting();
        let mut f = FakeWeb::new(sink);
        f.state.borrow_mut().fail = Some(("nope".into(), true));
        f.open("a", "https://a.example/", PhysRect::default(), true);
        assert_eq!(f.controllers(), 0);
        assert!(matches!(
            seen.lock().unwrap().first(),
            Some(WebEvent::Failed {
                missing_runtime: true,
                ..
            })
        ));
    }

    #[test]
    fn a_still_answers_with_the_callers_token() {
        let (sink, seen) = collecting();
        let mut f = FakeWeb::new(sink);
        f.capture_still("a", 42);
        assert!(matches!(
            seen.lock().unwrap().first(),
            Some(WebEvent::Still {
                token: 42,
                png: None,
                ..
            })
        ));
    }

    #[test]
    fn the_fake_records_the_page_look() {
        let (sink, _seen) = collecting();
        let mut fake = FakeWeb::new(sink);
        assert_eq!(PageLook::default().scheme, ColorScheme::Dark);
        let light = PageLook {
            scheme: ColorScheme::Light,
            background: [0xf5, 0xf2, 0xeb],
        };
        fake.set_page_look(light);
        fake.set_page_look(PageLook::default());
        let calls = fake.calls();
        assert_eq!(calls[0], Call::PageLook(light));
        assert_eq!(calls[1], Call::PageLook(PageLook::default()));
    }

    #[test]
    fn the_fake_suspends_only_a_hidden_page_and_any_use_wakes_it() {
        let (sink, seen) = collecting();
        let mut web = FakeWeb::new(sink);
        let r = PhysRect {
            x: 0,
            y: 0,
            w: 10,
            h: 10,
        };
        web.open("t1", "https://a.example/", r, true);
        web.suspend("t1");
        web.suspend("nobody");
        web.set_visible("t1", false);
        web.suspend("t1");
        let answers: Vec<bool> = seen
            .lock()
            .unwrap()
            .iter()
            .filter_map(|e| match e {
                WebEvent::Suspended { ok, .. } => Some(*ok),
                _ => None,
            })
            .collect();
        assert_eq!(answers, [false, false, true]);
        // Hidden is not behind: the memory target follows `set_background` only.
        let p = web.probe("t1").unwrap();
        assert!(p.suspended && !p.memory_low);
        web.set_background("t1", true);
        assert!(web.probe("t1").unwrap().memory_low);
        web.run_script("t1", 1, "1");
        assert!(!web.probe("t1").unwrap().suspended);
        web.suspend("t1");
        web.resume("t1");
        assert!(!web.probe("t1").unwrap().suspended);
        // A resume of a page that is awake says nothing.
        web.resume("t1");
        let resumed = seen
            .lock()
            .unwrap()
            .iter()
            .filter(|e| matches!(e, WebEvent::Resumed { .. }))
            .count();
        assert_eq!(resumed, 2);
        web.suspend("t1");
        web.set_visible("t1", true);
        let p = web.probe("t1").unwrap();
        assert!(!p.suspended && p.memory_low);
        web.set_background("t1", false);
        assert!(!web.probe("t1").unwrap().memory_low);
        assert_eq!(
            format!(
                "{:?}",
                WebEvent::Audio {
                    tab: "t1".into(),
                    playing: true
                }
            ),
            "WebEvent::Audio"
        );
    }

    fn a_cookie(name: &str) -> ImportCookie {
        ImportCookie {
            host: ".example.com".into(),
            name: name.into(),
            value: "SECRET-VALUE".into(),
            path: "/".into(),
            expires: None,
            secure: true,
            http_only: true,
            same_site: CookieSameSite::Lax,
        }
    }

    #[test]
    fn the_fake_records_cookies_and_answers_by_place() {
        let (sink, seen) = collecting();
        let mut f = FakeWeb::new(sink);
        // Before any view the profile cannot be reached.
        f.import_cookies(1, vec![a_cookie("a")]);
        f.open("t1", "about:blank", PhysRect::default(), true);
        f.state.borrow_mut().cookies_refused = vec![1, 9];
        f.import_cookies(2, vec![a_cookie("a"), a_cookie("b"), a_cookie("c")]);
        let answers: Vec<_> = seen
            .lock()
            .unwrap()
            .iter()
            .filter_map(|e| match e {
                WebEvent::CookiesImported { id, result } => Some((*id, result.clone())),
                _ => None,
            })
            .collect();
        assert_eq!(answers[0].0, 1);
        assert!(answers[0].1.is_err());
        assert_eq!(
            answers[1],
            (
                2,
                Ok(CookieImport {
                    added: 2,
                    refused: vec![1],
                    lasting: 2,
                })
            )
        );
        let calls = f.calls();
        assert!(matches!(calls.last(), Some(Call::ImportCookies(2, c)) if c.len() == 3));
    }

    #[test]
    fn a_cookie_never_prints_its_value() {
        let c = a_cookie("sid");
        let text = format!("{c:?} {:?}", Call::ImportCookies(1, vec![c.clone()]));
        assert!(!text.contains("SECRET-VALUE"), "{text}");
        let e = WebEvent::CookiesImported {
            id: 1,
            result: Ok(CookieImport::default()),
        };
        assert_eq!(format!("{e:?}"), "WebEvent::CookiesImported");
    }
}
