//! The WebView2 glue (copied from Flare's `flare-web/src/host.rs`, cut to the browser's one kind of view):
//! one controller per slot (a tab's page, or an overlay view above it, see [`crate::slot`]), parented to
//! the app's window. Views, their pending work and their callbacks are keyed by slot, and each slot counts
//! its own generations, so an answer for a view that was closed or replaced is never applied to the slot's
//! next one.
//!
//! Everything runs on the UI thread, which is a COM single-threaded apartment (winit initialises OLE for
//! drag and drop) with the message loop WebView2 needs. Nothing here waits for the browser: the environment
//! and each controller are created asynchronously, their completions arrive through the message loop and
//! are parked in an inbox; the window is told with [`WebEvent::Pump`] and [`WebBackend::pump`] takes them
//! in. A WebView2 callback never touches the host's state, so a callback that fires while a call into the
//! browser is still on the stack cannot re-enter it.
//!
//! There is one environment and one profile for the whole app (spec section 4.2), made when the first view
//! opens and dropped with the last. The profile is the folder the caller gives (`<profile>\WebView2`), never
//! the user's own Edge profile. Permissions are denied unless the window says yes to a camera, microphone, location or clipboard question about the page's own http(s) origin ([`crate::walls::askable`], `WebEvent::Permission`). A page's request for a window of
//! its own after the person's click opens as a new tab ([`WebEvent::NewTab`]); a request no click started opens
//! nothing ([`popup_plan`]). A page's icon is read when it changes ([`WebEvent::Favicon`]). A navigation of the main frame
//! to anything but http, https, `about:blank` or the page's own `blob:` is cancelled; a link to an app
//! (`bankid:`, `mailto:`) is told to the window ([`WebEvent::AppLink`]) and the browser's own launch is always
//! cancelled. A download waits for the window's yes ([`WebEvent::Download`], `answer_download`): a yes names the
//! file, hides the engine's own download UI and reports how it goes ([`WebEvent::DownloadProgress`]); the window
//! pauses, resumes or cancels it (`download_control`). Find in page is the engine's own find
//! (`ICoreWebView2Find`, [`WebEvent::Found`]), its default find dialog suppressed. A process
//! failure that the browser mends itself is only logged; a lost renderer ends that view's page and a lost
//! browser process ends every page and the environment, so the next open starts fresh.
//!
//! For the diagnostics log, each refusal, pop-up, denied permission, process failure, ignored
//! `window.close()`, failed load and certificate error is also told as a [`WebEvent::Note`], made with the
//! sites alone. Noting never changes what the browser does.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::{
    AcceleratorKeyPressedEventHandler, AddScriptToExecuteOnDocumentCreatedCompletedHandler,
    BrowserExtensionEnableCompletedHandler, BrowserExtensionRemoveCompletedHandler,
    BytesReceivedChangedEventHandler, CallDevToolsProtocolMethodCompletedHandler,
    CapturePreviewCompletedHandler, ClearBrowsingDataCompletedHandler,
    ContainsFullScreenElementChangedEventHandler, ContentLoadingEventHandler,
    ContextMenuRequestedEventHandler, CoreWebView2EnvironmentOptions,
    CreateCoreWebView2ControllerCompletedHandler, CreateCoreWebView2EnvironmentCompletedHandler,
    CustomItemSelectedEventHandler, DocumentTitleChangedEventHandler, DownloadStartingEventHandler,
    ExecuteScriptCompletedHandler, FaviconChangedEventHandler,
    FindActiveMatchIndexChangedEventHandler, FindMatchCountChangedEventHandler,
    FindStartCompletedHandler, FocusChangedEventHandler, GetCookiesCompletedHandler,
    GetFaviconCompletedHandler, HistoryChangedEventHandler,
    IsDefaultDownloadDialogOpenChangedEventHandler, IsDocumentPlayingAudioChangedEventHandler,
    LaunchingExternalUriSchemeEventHandler, NavigationCompletedEventHandler,
    NavigationStartingEventHandler, NewWindowRequestedEventHandler,
    PermissionRequestedEventHandler, ProcessFailedEventHandler,
    ProfileAddBrowserExtensionCompletedHandler, ProfileGetBrowserExtensionsCompletedHandler,
    ScreenCaptureStartingEventHandler, ServerCertificateErrorDetectedEventHandler,
    SourceChangedEventHandler, StateChangedEventHandler, TrySuspendCompletedHandler,
    WindowCloseRequestedEventHandler, take_pwstr,
};
use windows::Win32::Foundation::{E_POINTER, HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, CoInitializeEx, IStream, STATFLAG_NONAME, STATSTG, STREAM_SEEK_SET,
};
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, GetClassNameW, GetParent, GetWindowRect, GetWindowThreadProcessId, HWND_TOP,
    SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE, SetWindowPos,
};
use windows::core::{BOOL, Interface, PCWSTR, PWSTR};
use windows_sys::Win32::Graphics::Gdi::{
    CreateRoundRectRgn, DeleteObject, GetWindowRgnBox, HGDIOBJ, SetWindowRgn,
};

use crate::backend::{
    ClearWhat, ColorScheme, ControllerProbe, CookieImport, CookieSameSite, DownloadControl,
    DownloadState, ExtChange, FindAsk, FindMatches, ImportCookie, KeyFilter, KeyPress,
    LoadedExtension, NO_NORMAL_VIEW, Nav, NoteKind, PageBridge, PageLook, PageScripts,
    RequestFilter, Sink, Slot, ViewSink, WebBackend, WebEvent, WebNote, ZoomRule,
};
use crate::bridge::DocBridge;
use crate::filter::{DocScripts, MainDocument, filter_requests, watch_requests};
use crate::lent::{LentClicks, pressed_since};
use crate::page_zoom::PageZoom;
use crate::runtime_use::RuntimeUse;
use crate::url::{
    AppLinkDedupe, ExternalScheme, Failure, PhysRect, PopupPlan, PopupRefusal, external_scheme,
    failure_of_kind, host_label, load_failure_logged, navigation_allowed, own_blob,
    permission_word, popup_plan, process_reason_word, process_word, site_of, web_error_name,
};
use crate::walls;
use fb_win::diag;
use fb_win::private::is_private;

/// The longest still kept (a PNG of a very large page).
const STILL_MAX: usize = 48 * 1024 * 1024;
/// A download's bytes are told at most this often (its changes of state always at once).
const PROGRESS_GAP: Duration = Duration::from_millis(200);

/// Is the Edge WebView2 Runtime installed? The version string, or why not. It reads the registry and the
/// disk, so it runs on a worker thread, once per browser that is made.
pub type RuntimeCheck = Arc<dyn Fn() -> Result<String, String> + Send + Sync>;

/// Environment variables the WebView2 loader reads in place of what the code passes: the data folder,
/// the runtime's folder and extra browser flags. One inherited from the parent would move the engine's
/// data out of `<profile>\WebView2` (spec section 6) or change the browser's flags.
pub const OVERRIDE_ENV_VARS: [&str; 3] = [
    "WEBVIEW2_USER_DATA_FOLDER",
    "WEBVIEW2_BROWSER_EXECUTABLE_FOLDER",
    "WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS",
];

/// Removes [`OVERRIDE_ENV_VARS`] from this process, so the loader uses the values in the code and the
/// browser's processes do not inherit them.
///
/// # Safety
///
/// No other thread may read or write the environment during the call: call it first in `main`,
/// before any thread starts.
pub unsafe fn clear_override_env() {
    for name in OVERRIDE_ENV_VARS {
        if std::env::var_os(name).is_some() {
            // SAFETY: the caller promises no other thread touches the environment now.
            unsafe { std::env::remove_var(name) };
        }
    }
}

/// The real check: `GetAvailableCoreWebView2BrowserVersionString`.
pub fn installed_runtime() -> Result<String, String> {
    let mut version = PWSTR::null();
    // SAFETY: `version` is a valid out pointer; on success the loader allocates the string with
    // CoTaskMemAlloc and `take_pwstr` frees it.
    let r = unsafe { GetAvailableCoreWebView2BrowserVersionString(PCWSTR::null(), &mut version) };
    match r {
        Ok(()) => {
            let v = take_pwstr(version);
            if v.is_empty() {
                Err("no WebView2 Runtime version".to_string())
            } else {
                Ok(v)
            }
        }
        Err(e) => Err(e.message()),
    }
}

/// What the host is told at the start: the window it sits in and where its profile is.
pub struct HostConfig {
    pub parent: isize,
    /// The WebView2 user data folder (`<profile>\WebView2`, spec section 5).
    pub data_dir: PathBuf,
    /// The folder downloads go to, set as the profile's own default as each view is made, so the engine never
    /// writes a file of its own choosing anywhere else (None: the engine's default is left).
    pub download_dir: Option<PathBuf>,
    pub sink: Sink,
    pub runtime: RuntimeCheck,
    /// The engine's extra switches (`AdditionalBrowserArguments`, [`crate::switches`]); empty: none.
    pub browser_args: String,
    /// A page behind the front one gets the memory target Low (`MemoryUsageTargetLevel`, spec section 10.1).
    pub low_memory_hidden: bool,
}

enum Inbound {
    /// The browser process ended: every view is dead.
    BrowserExited,
    /// A download under way ended: a browser kept only for the downloads may go now.
    DownloadEnded,
    Env(Result<ICoreWebView2Environment, String>),
    Controller {
        slot: Slot,
        generation: u64,
        result: Result<ICoreWebView2Controller, String>,
        /// When the engine's answer came: the rest of the wait is the window's own queue.
        answered: Instant,
    },
}

enum Env {
    /// The runtime question is with a worker.
    Checking,
    Creating,
    Ready(ICoreWebView2Environment),
}

#[derive(Clone)]
struct Live {
    controller: ICoreWebView2Controller,
    webview: ICoreWebView2,
}

impl Live {
    /// Closes the controller; the page and its window go with it.
    fn shut(self) {
        // SAFETY: closing a controller we own.
        if let Err(e) = unsafe { self.controller.Close() } {
            log::warn!("a view could not be closed: {}", e.message());
        }
    }
}

/// The first address of a new view, waiting for the view's empty first document. A view sent on before that document
/// is there loses its first page from the history: the page after it takes its place, and Back does not go to it (seen
/// 2026-12-26 with links opened behind, woken tabs and new tabs). Empty: nowhere yet. None: the view was sent.
type FirstAddress = Rc<RefCell<Option<String>>>;

/// Sends a new view to the address that waits, once: the first call takes it.
fn send_first(webview: &ICoreWebView2, first: &FirstAddress) {
    let Some(url) = first.borrow_mut().take().filter(|u| !u.is_empty()) else {
        return;
    };
    let url = wide(&url);
    // SAFETY: a live view; `url` is NUL-terminated and outlives the call.
    if let Err(e) = unsafe { webview.Navigate(PCWSTR(url.as_ptr())) } {
        log::warn!(
            "a view's first address could not be opened: {}",
            e.message()
        );
    }
}

/// How far to the right of its place a hidden page that an agent works in sits: past any window.
const WORK_X: i32 = 20_000;

struct View {
    /// Which of the slot's views this is (`State::generations`): a callback carries it, and one for an
    /// earlier view of the slot is let go.
    generation: u64,
    creating: bool,
    live: Option<Live>,
    url: String,
    /// The address the view goes to once its empty first document is there ([`FirstAddress`]).
    first: Option<FirstAddress>,
    bounds: PhysRect,
    visible: bool,
    /// A page behind the front tab (`set_background`): its memory target is Low.
    background: bool,
    /// An agent works in the page (`set_working`): hidden, it goes on far outside the window ([`View::place`]).
    working: bool,
    /// The page is silenced (`set_muted`), also before the view is live.
    muted: bool,
    /// The zoom the app asked for (`set_view_zoom`), also before the view is live: an overlay takes it before its
    /// first navigation (PR 17).
    zoom: f64,
    /// A tab's page at its site's zoom, once the view is live.
    page_zoom: Option<Rc<PageZoom>>,
    /// The radius of the view's rounded corners, device px (`set_view_corners`); 0: square.
    corners: f64,
    /// The window region last put on the view's window: its width, height and corner diameter.
    region: Option<(i32, i32, i32)>,
    /// An overlay's own child window of the parent, once found ([`Host::own_window`]).
    window: Option<HWND>,
    /// The app's window this view sits in (`move_view` changes it).
    parent: HWND,
    /// When the view was asked for.
    put: Instant,
    /// When its controller was asked for.
    asked: Option<Instant>,
    /// Moved while its controller was still being made: it is put in `parent` when it comes.
    moved: bool,
    /// The page's request this view answers once it is live (`answer_window`).
    ask: Option<WindowAsk>,
    /// The parent's child windows just before the overlay's controller was asked for: its window is not one of them.
    before: Vec<HWND>,
}

impl View {
    /// Where the engine has the view, and whether it shows it. A hidden page that an agent works in shows far outside the
    /// window: the engine stops the frames of a hidden one, a click then takes 5 s, and a wheel or a picture never
    /// answers (measured 2026-12-28, e2e `hidden-page-probe`; focus emulation does not help).
    fn place(&self) -> (PhysRect, bool) {
        if self.visible || !self.working {
            return (self.bounds, self.visible);
        }
        let x = self.bounds.x + WORK_X;
        (PhysRect { x, ..self.bounds }, true)
    }
}

/// A download the browser started and is holding until it is told yes or no.
struct Download {
    slot: Slot,
    args: ICoreWebView2DownloadStartingEventArgs,
    deferral: ICoreWebView2Deferral,
}

type Downloads = Rc<RefCell<HashMap<u64, Download>>>;

/// A permission request the browser is holding until the window answers.
struct Permission {
    slot: Slot,
    args: ICoreWebView2PermissionRequestedEventArgs,
    deferral: ICoreWebView2Deferral,
}

type Permissions = Rc<RefCell<HashMap<u64, Permission>>>;

/// A page's request for a window. The page's script stands still until it is answered, so it is always answered: with
/// a view ([`WindowAsk::give`]), or with nothing when it is dropped.
struct WindowAsk {
    args: ICoreWebView2NewWindowRequestedEventArgs,
    deferral: ICoreWebView2Deferral,
}

impl WindowAsk {
    /// `webview`, a new view that was sent nowhere yet, becomes the window. False: the engine refused it.
    fn give(self, webview: &ICoreWebView2) -> bool {
        // SAFETY: the arguments are held open by the deferral; `webview` is a live COM object.
        match unsafe { self.args.SetNewWindow(webview) } {
            Ok(()) => true,
            Err(e) => {
                log::warn!("a view could not become a page's window: {}", e.message());
                false
            }
        }
    }
}

impl Drop for WindowAsk {
    fn drop(&mut self) {
        // SAFETY: both are live COM objects; the deferral is completed once, here.
        unsafe {
            let _ = self.args.SetHandled(true);
            let _ = self.deferral.Complete();
        }
    }
}

/// The requests the app has not answered yet, by id, and the last id.
#[derive(Clone, Default)]
struct WindowAsks {
    held: Rc<RefCell<HashMap<u64, WindowAsk>>>,
    last: Rc<Cell<u64>>,
}

impl WindowAsks {
    /// Holds the request open. None: the engine gave no deferral, and the address is all there is.
    fn hold(&self, args: &ICoreWebView2NewWindowRequestedEventArgs) -> Option<u64> {
        // SAFETY: `args` is the live argument of the callback that calls this.
        let deferral = unsafe { args.GetDeferral() }.ok()?;
        let id = self.last.get() + 1;
        self.last.set(id);
        let ask = WindowAsk {
            args: args.clone(),
            deferral,
        };
        self.held.borrow_mut().insert(id, ask);
        Some(id)
    }

    fn take(&self, id: u64) -> Option<WindowAsk> {
        self.held.borrow_mut().remove(&id)
    }
}
/// The downloads under way (the window said yes), by id, until they end.
type Running = Rc<RefCell<HashMap<u64, ICoreWebView2DownloadOperation>>>;

/// Takes every download under way out of `running`, each with the word that it ended in `state` (the bytes are
/// not read again: the engine behind them may be gone). The map is empty after.
fn drain_running<T>(
    running: &RefCell<HashMap<u64, T>>,
    state: DownloadState,
) -> Vec<(T, WebEvent)> {
    let mut all: Vec<(u64, T)> = running.borrow_mut().drain().collect();
    all.sort_by_key(|(id, _)| *id);
    all.into_iter()
        .map(|(id, op)| {
            let e = WebEvent::DownloadProgress {
                id,
                received: 0,
                total: None,
                state,
            };
            (op, e)
        })
        .collect()
}

/// A page's find, once it was first asked for, and the number of the find under way: each answer carries the
/// number it belongs to, so the window can drop one for an older text.
struct PageFind {
    find: ICoreWebView2Find,
    seq: Rc<Cell<u64>>,
}

/// The engine's state of a download as the window's [`DownloadState`].
fn download_state(
    state: COREWEBVIEW2_DOWNLOAD_STATE,
    reason: COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON,
) -> DownloadState {
    if state == COREWEBVIEW2_DOWNLOAD_STATE_COMPLETED {
        return DownloadState::Done;
    }
    if state != COREWEBVIEW2_DOWNLOAD_STATE_INTERRUPTED {
        return DownloadState::Running;
    }
    match reason {
        COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_USER_PAUSED => DownloadState::Paused,
        COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_USER_CANCELED => DownloadState::Cancelled,
        r => DownloadState::Failed(interrupt_word(r)),
    }
}

/// Why a download stopped, as a fixed word.
fn interrupt_word(r: COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON) -> &'static str {
    match r {
        COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_FILE_NO_SPACE => "disk-full",
        COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_FILE_MALICIOUS
        | COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_FILE_BLOCKED_BY_POLICY
        | COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_FILE_SECURITY_CHECK_FAILED => "blocked",
        COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_FILE_FAILED
        | COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_FILE_ACCESS_DENIED
        | COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_FILE_NAME_TOO_LONG
        | COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_FILE_TOO_LARGE
        | COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_FILE_TRANSIENT_ERROR
        | COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_FILE_HASH_MISMATCH
        | COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_FILE_TOO_SHORT => "file",
        COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_NETWORK_FAILED
        | COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_NETWORK_TIMEOUT
        | COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_NETWORK_DISCONNECTED
        | COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_NETWORK_SERVER_DOWN
        | COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_NETWORK_INVALID_REQUEST => "network",
        COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_SERVER_FAILED
        | COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_SERVER_NO_RANGE
        | COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_SERVER_BAD_CONTENT
        | COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_SERVER_UNAUTHORIZED
        | COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_SERVER_CERTIFICATE_PROBLEM
        | COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_SERVER_FORBIDDEN
        | COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_SERVER_UNEXPECTED_RESPONSE
        | COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_SERVER_CONTENT_LENGTH_MISMATCH
        | COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_SERVER_CROSS_ORIGIN_REDIRECT => "server",
        COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_USER_SHUTDOWN => "shutdown",
        COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_DOWNLOAD_PROCESS_CRASHED => "crashed",
        _ => "other",
    }
}

/// A download's bytes, size and state as the engine holds them now.
fn progress_of(id: u64, op: &ICoreWebView2DownloadOperation) -> WebEvent {
    let (mut got, mut total) = (0i64, -1i64);
    let mut state = COREWEBVIEW2_DOWNLOAD_STATE::default();
    let mut reason = COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON::default();
    // SAFETY: `op` is a live download operation; every out value is a valid local.
    unsafe {
        let _ = op.BytesReceived(&mut got);
        let _ = op.TotalBytesToReceive(&mut total);
        let _ = op.State(&mut state);
        let _ = op.InterruptReason(&mut reason);
    }
    WebEvent::DownloadProgress {
        id,
        received: u64::try_from(got).unwrap_or(0),
        total: u64::try_from(total).ok().filter(|t| *t > 0),
        state: download_state(state, reason),
    }
}

/// The engine's find of one view, and what it found.
fn found_of(find: &ICoreWebView2Find) -> FindMatches {
    let (mut count, mut active) = (0i32, -1i32);
    // SAFETY: `find` is a live find object; both out values are valid locals.
    unsafe {
        let _ = find.MatchCount(&mut count);
        let _ = find.ActiveMatchIndex(&mut active);
    }
    find_matches(count, active)
}

/// The engine's count and active index as the window's [`FindMatches`]. The index counts from 1 (seen in a run
/// against runtime 158: the first match of a new find is 1 and next makes it 2); 0 or -1 is none.
fn find_matches(count: i32, active: i32) -> FindMatches {
    let count = u32::try_from(count).unwrap_or(0);
    let active = u32::try_from(active).unwrap_or(0).min(count);
    FindMatches { count, active }
}

struct State {
    /// The browser, when it exists or is being made.
    env: Option<Env>,
    views: HashMap<Slot, View>,
    /// The last generation each slot gave a view. Kept when the view closes, so the slot's next view never
    /// has the number of one whose callbacks may still arrive (one small entry per slot ever used).
    generations: HashMap<Slot, u64>,
    /// The browser's start on the gate it shares with a terminal shell's start (`fb_win::job::engine_starting`):
    /// held from the start of the browser until its first view's controller came (or the start ended otherwise).
    engine_gate: Option<fb_win::job::EngineStart>,
}

pub struct WebHost {
    parent: HWND,
    data_dir: PathBuf,
    browser_args: String,
    low_memory_hidden: bool,
    download_dir: Option<PathBuf>,
    sink: Sink,
    runtime: RuntimeCheck,
    state: State,
    inbox: Rc<RefCell<VecDeque<Inbound>>>,
    filter: Rc<RefCell<Option<KeyFilter>>>,
    downloads: Downloads,
    download_seq: Rc<Cell<u64>>,
    /// Permission requests waiting for the window, by id (the ids count on in `download_seq`'s own way).
    permissions: Permissions,
    permission_seq: Rc<Cell<u64>>,
    window_asks: WindowAsks,
    /// The extensions' workers, and the page that hears of them ([`crate::ext_workers`]).
    workers: crate::ext_workers::Workers,
    watching: Option<Slot>,
    /// The overlays that are an extension's window ([`WebEvent::ExtensionWindow`]): they stay at its pages.
    extension_windows: Rc<RefCell<HashSet<Slot>>>,
    running: Running,
    /// Each page's find, once it was first asked for (its two change handlers are set then).
    finds: HashMap<Slot, PageFind>,
    /// The ids of the enabled extensions the engine has (added in this run, or listed from the profile): an
    /// overlay view may open their pages.
    extensions: Rc<RefCell<Vec<String>>>,
    /// The address the app last sent each view to (an open or a navigate), taken by the view's next main-frame
    /// navigation: a tab may open an extension's page only when the app sent it there.
    app_sent: Rc<RefCell<HashMap<Slot, String>>>,
    /// The ad blocker's request filter and page scripts (a tab's page only, [`crate::filter`]).
    requests: crate::filter::Cell<RequestFilter>,
    page_scripts: crate::filter::Cell<PageScripts>,
    /// The page bridge (a tab's page only, [`crate::bridge`], PR 14).
    bridge: crate::filter::Cell<PageBridge>,
    /// Tabs' pages at local addresses are watched for errors ([`crate::page_watch`]).
    local_watch: bool,
    /// The app's own site: a virtual host name and the folder it serves (`map_site`), set on each tab's view.
    site: Rc<RefCell<Option<(String, PathBuf)>>>,
    /// The scheme pages are told and the default background of each view (`set_page_look`): kept for views made
    /// later.
    look: Rc<Cell<PageLook>>,
    /// The tabs whose page asks for a popup on a plain click on a link to another site (`set_link_glance`), each with
    /// its script's id once the engine has said it. Kept across a tab's views.
    link_glance: LinkGlance,
    /// The clicks the app lent to a page ([`crate::lent`]).
    lent: LentClicks,
    /// The zoom each page starts with (`set_zoom_rule`).
    zoom_rule: Rc<RefCell<Option<ZoomRule>>>,
}

fn to_rect(r: PhysRect) -> RECT {
    RECT {
        left: r.x,
        top: r.y,
        right: r.right(),
        bottom: r.bottom(),
    }
}

fn from_rect(r: RECT) -> PhysRect {
    PhysRect {
        x: r.left,
        y: r.top,
        w: r.right - r.left,
        h: r.bottom - r.top,
    }
}

/// How far (pixels, per edge) an overlay view's window may be from the view's box and still be its window.
const OVERLAY_SLACK: i32 = 2;

/// Pure: for each shown overlay box, the index of the child window that is its window: the exact box, else the
/// nearest one within [`OVERLAY_SLACK`] per edge. One window per overlay, never one window twice. The answer: the
/// picked indices, and the overlay boxes that have none.
fn overlay_windows(shown: &[PhysRect], children: &[PhysRect]) -> (Vec<usize>, Vec<PhysRect>) {
    let gap = |a: &PhysRect, b: &PhysRect| {
        [
            (a.x - b.x).abs(),
            (a.y - b.y).abs(),
            (a.right() - b.right()).abs(),
            (a.bottom() - b.bottom()).abs(),
        ]
        .into_iter()
        .max()
        .unwrap_or(0)
    };
    let (mut picked, mut missed) = (Vec::new(), Vec::new());
    for s in shown {
        let best = children
            .iter()
            .enumerate()
            .filter(|(i, _)| !picked.contains(i))
            .map(|(i, c)| (gap(s, c), i))
            .filter(|(g, _)| *g <= OVERLAY_SLACK)
            .min();
        match best {
            Some((_, i)) => picked.push(i),
            None => missed.push(*s),
        }
    }
    (picked, missed)
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// A string out of a COM `PWSTR` getter.
pub(crate) fn get_string(f: impl FnOnce(*mut PWSTR) -> windows::core::Result<()>) -> String {
    let mut p = PWSTR::null();
    match f(&mut p) {
        Ok(()) => take_pwstr(p),
        Err(_) => String::new(),
    }
}

fn get_bool(f: impl FnOnce(*mut BOOL) -> windows::core::Result<()>) -> bool {
    let mut b = BOOL(0);
    f(&mut b).is_ok() && b.as_bool()
}

thread_local! {
    /// The last key downs the engine's accelerator hook heard (the e2e reads them: whether a key reached the hook).
    static HEARD: std::cell::RefCell<Vec<(KeyPress, bool)>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn note_heard(key: &KeyPress, taken: bool) {
    HEARD.with(|h| {
        let mut h = h.borrow_mut();
        if h.len() >= 16 {
            h.remove(0);
        }
        h.push((*key, taken));
    });
}

/// The last key downs (up to 16) the page engine's accelerator hook heard on this thread, oldest first, with whether
/// the app took each.
pub fn heard_keys() -> Vec<(KeyPress, bool)> {
    HEARD.with(|h| h.borrow().clone())
}

/// Is this modifier down in the thread's message queue now.
pub(crate) fn modifier_down(vk: i32) -> bool {
    // SAFETY: GetKeyState takes a plain key code and reads the calling thread's key state.
    unsafe { windows_sys::Win32::UI::Input::KeyboardAndMouse::GetKeyState(vk) < 0 }
}

fn read_stream(stream: &IStream) -> Option<Vec<u8>> {
    // SAFETY: `stream` is a live memory stream; `st` and `read` are valid out values and `buf` is as
    // long as the `cb` passed to Read.
    unsafe {
        stream.Seek(0, STREAM_SEEK_SET, None).ok()?;
        let mut st = STATSTG::default();
        stream.Stat(&mut st, STATFLAG_NONAME).ok()?;
        let len = usize::try_from(st.cbSize).ok()?;
        if len == 0 || len > STILL_MAX {
            return None;
        }
        let mut buf = vec![0u8; len];
        let mut read = 0u32;
        let cb = u32::try_from(len).ok()?;
        stream
            .Read(buf.as_mut_ptr().cast(), cb, Some(&mut read))
            .ok()
            .ok()?;
        buf.truncate(read as usize);
        Some(buf)
    }
}

impl WebHost {
    /// [`WebBackend::cdp`], with `then` run as the answer comes.
    fn cdp_then(
        &mut self,
        tab: &str,
        id: u64,
        (method, params): (&str, &str),
        then: impl FnOnce() + 'static,
    ) {
        let (sink, name) = (Arc::clone(&self.sink), tab.to_string());
        let answer = move |result| {
            sink(WebEvent::Cdp {
                tab: name,
                id,
                result,
            });
        };
        let Some(l) = self.awake(&Slot::page(tab)) else {
            return answer(Err("no web view".to_string()));
        };
        let told = answer.clone();
        let asked = devtools(&l.webview, method, params, move |r| {
            then();
            told(r);
        });
        if let Err(e) = asked {
            answer(Err(e.message()));
        }
    }

    /// The live views of the person's own profile, never a private window's.
    fn normal_views(&self) -> impl Iterator<Item = &ICoreWebView2> {
        (self.state.views.iter())
            .filter(|(s, _)| !is_private(&s.owner) && !s.is_panel())
            .filter_map(|(_, v)| v.live.as_ref().map(|l| &l.webview))
    }

    fn normal_view(&self) -> Result<ICoreWebView2, String> {
        (self.normal_views().next().cloned()).ok_or_else(|| NO_NORMAL_VIEW.to_string())
    }

    /// The person's profile, reached through any live view of it, as the extension calls need it.
    fn profile7(&self) -> Result<ICoreWebView2Profile7, String> {
        let webview = self.normal_view()?;
        webview
            .cast::<ICoreWebView2_13>()
            // SAFETY: `webview` is a live COM object.
            .and_then(|w| unsafe { w.Profile() })
            .and_then(|p| p.cast::<ICoreWebView2Profile7>())
            .map_err(|e| format!("the runtime has no extension support: {}", e.message()))
    }

    /// The person's cookie manager, reached through any live view of that profile.
    fn cookie_manager(&self) -> Result<ICoreWebView2CookieManager, String> {
        let webview = self.normal_view()?;
        webview
            .cast::<ICoreWebView2_2>()
            // SAFETY: `webview` is a live COM object.
            .and_then(|w| unsafe { w.CookieManager() })
            .map_err(|e| format!("the runtime has no cookie manager: {}", e.message()))
    }

    /// Puts each cookie in the profile (`AddOrUpdateCookie`, one call each, on this thread). A cookie the engine
    /// refuses is counted by its place; no value or name is logged.
    fn add_cookies(&self, cookies: &[ImportCookie]) -> Result<CookieImport, String> {
        let manager = self.cookie_manager()?;
        let mut done = CookieImport::default();
        for (i, c) in cookies.iter().enumerate() {
            if add_cookie(&manager, c).is_ok() {
                done.added += 1;
            } else {
                done.refused.push(i);
            }
        }
        Ok(done)
    }

    /// Reads the profile's extension list and hands it to `then` (on the UI thread, inside the engine's
    /// callback). An error before the engine was asked is returned; one after goes to `then`.
    fn with_extensions(
        &self,
        then: impl FnOnce(Result<Vec<ICoreWebView2BrowserExtension>, String>) + 'static,
    ) -> Result<(), String> {
        let profile = self.profile7()?;
        let then = RefCell::new(Some(then));
        let h = ProfileGetBrowserExtensionsCompletedHandler::create(Box::new(move |err, list| {
            let Some(then) = then.borrow_mut().take() else {
                return Ok(());
            };
            let r = match (err, list) {
                (Ok(()), Some(list)) => {
                    let mut n = 0u32;
                    // SAFETY: `list` is the live result of this callback; `n` is a valid out value.
                    let _ = unsafe { list.Count(&mut n) };
                    // SAFETY: as above; each index is below the count.
                    Ok((0..n)
                        .filter_map(|i| unsafe { list.GetValueAtIndex(i) }.ok())
                        .collect())
                }
                (Ok(()), None) => Ok(Vec::new()),
                (Err(e), _) => Err(format!("{} ({:#010x})", e.message(), e.code().0)),
            };
            then(r);
            Ok(())
        }));
        // SAFETY: `profile` and the handler are live COM objects.
        unsafe { profile.GetBrowserExtensions(&h) }
            .map_err(|e| format!("{} ({:#010x})", e.message(), e.code().0))
    }

    /// Enables, disables or removes the extension `id`; the engine's answer is a `WebEvent::ExtensionChanged`.
    fn change_extension(&mut self, id: &str, change: ExtChange) {
        let (sink, ids, want) = (
            Arc::clone(&self.sink),
            Rc::clone(&self.extensions),
            id.to_string(),
        );
        let answer = {
            let want = want.clone();
            move |result: Result<(), String>| {
                sink(WebEvent::ExtensionChanged {
                    id: want,
                    change,
                    result,
                })
            }
        };
        let answer = Rc::new(RefCell::new(Some(answer)));
        let fail = Rc::clone(&answer);
        let r = self.with_extensions(move |list| {
            let say = |r: Result<(), String>| {
                if let Some(a) = answer.borrow_mut().take() {
                    a(r);
                }
            };
            let list = match list {
                Ok(l) => l,
                Err(why) => return say(Err(why)),
            };
            // SAFETY: each `e` is a live COM object of the list; the getter takes a valid out value.
            let Some(ext) = list
                .into_iter()
                .find(|e| get_string(|p| unsafe { e.Id(p) }) == want)
            else {
                return say(Err("the engine has no such extension".to_string()));
            };
            let done = {
                let (answer, ids, want) = (Rc::clone(&answer), Rc::clone(&ids), want.clone());
                move |err: windows::core::Result<()>| {
                    let r = err.map_err(|e| format!("{} ({:#010x})", e.message(), e.code().0));
                    if r.is_ok() {
                        let mut ids = ids.borrow_mut();
                        ids.retain(|i| *i != want);
                        if change == ExtChange::Enabled(true) {
                            ids.push(want.clone());
                        }
                    }
                    if let Some(a) = answer.borrow_mut().take() {
                        a(r);
                    }
                    Ok(())
                }
            };
            // SAFETY: `ext` and the handlers are live COM objects.
            let r = unsafe {
                match change {
                    ExtChange::Enabled(on) => {
                        let h = BrowserExtensionEnableCompletedHandler::create(Box::new(done));
                        ext.Enable(on, &h)
                    }
                    ExtChange::Removed => {
                        let h = BrowserExtensionRemoveCompletedHandler::create(Box::new(done));
                        ext.Remove(&h)
                    }
                }
            };
            if let Err(e) = r {
                say(Err(format!("{} ({:#010x})", e.message(), e.code().0)));
            }
        });
        if let Err(why) = r
            && let Some(a) = fail.borrow_mut().take()
        {
            a(Err(why));
        }
    }

    pub fn new(cfg: HostConfig) -> Self {
        // Winit has made this thread a single-threaded apartment already; this only makes sure
        // (S_FALSE, already done, is fine; a thread that is something else fails at the first view).
        // SAFETY: plain COM initialisation of the calling thread.
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        Self {
            parent: HWND(cfg.parent as *mut std::ffi::c_void),
            data_dir: cfg.data_dir,
            browser_args: cfg.browser_args,
            low_memory_hidden: cfg.low_memory_hidden,
            download_dir: cfg.download_dir,
            sink: cfg.sink,
            runtime: cfg.runtime,
            state: State {
                env: None,
                views: HashMap::new(),
                generations: HashMap::new(),
                engine_gate: None,
            },
            inbox: Rc::new(RefCell::new(VecDeque::new())),
            filter: Rc::new(RefCell::new(None)),
            downloads: Rc::new(RefCell::new(HashMap::new())),
            download_seq: Rc::new(Cell::new(0)),
            permissions: Rc::default(),
            permission_seq: Rc::new(Cell::new(0)),
            window_asks: WindowAsks::default(),
            workers: Default::default(),
            watching: None,
            extension_windows: Rc::default(),
            running: Rc::default(),
            finds: HashMap::new(),
            extensions: Rc::default(),
            app_sent: Rc::default(),
            requests: Rc::default(),
            page_scripts: Rc::default(),
            bridge: Rc::default(),
            local_watch: false,
            site: Rc::default(),
            look: Rc::new(Cell::new(PageLook::default())),
            link_glance: LinkGlance::default(),
            lent: LentClicks::default(),
            zoom_rule: Rc::default(),
        }
    }

    /// Ends the downloads still waiting for a yes (all of them, or the slot's): none is saved.
    fn cancel_downloads(&self, slot: Option<&Slot>) {
        let ids: Vec<u64> = self
            .downloads
            .borrow()
            .iter()
            .filter(|(_, d)| slot.is_none_or(|s| d.slot == *s))
            .map(|(id, _)| *id)
            .collect();
        for id in ids {
            self.finish_download(id, None);
        }
    }

    /// Denies the permission requests still waiting for the window (all of them, or the slot's).
    fn cancel_permissions(&self, slot: Option<&Slot>) {
        let ids: Vec<u64> = self
            .permissions
            .borrow()
            .iter()
            .filter(|(_, p)| slot.is_none_or(|s| p.slot == *s))
            .map(|(id, _)| *id)
            .collect();
        for id in ids {
            self.finish_permission(id, false);
        }
    }

    /// Answers a held permission request: allowed (this once: the engine saves nothing) or denied.
    fn finish_permission(&self, id: u64, allow: bool) {
        let Some(p) = self.permissions.borrow_mut().remove(&id) else {
            return;
        };
        let state = if allow {
            COREWEBVIEW2_PERMISSION_STATE_ALLOW
        } else {
            COREWEBVIEW2_PERMISSION_STATE_DENY
        };
        // SAFETY: the event argument and its deferral are live COM objects kept since the callback.
        unsafe {
            let _ = p.args.SetState(state);
            let _ = p.deferral.Complete();
        }
    }

    /// Answers a held download: saved to `save_to` (the engine's own UI hidden, its progress followed), or
    /// refused.
    fn finish_download(&self, id: u64, save_to: Option<PathBuf>) {
        let held = self.downloads.borrow_mut().remove(&id);
        let Some(d) = held else {
            // The download was let go before the answer came (its page closed while the window was asking): a
            // yes has a row that waits for news, so it is told the download ended.
            if save_to.is_some() {
                (self.sink)(WebEvent::DownloadProgress {
                    id,
                    received: 0,
                    total: None,
                    state: DownloadState::Cancelled,
                });
            }
            return;
        };
        let op = match &save_to {
            // SAFETY: the event argument is a live COM object kept since the callback.
            Some(path) => match unsafe { d.args.DownloadOperation() } {
                Ok(op) => {
                    let p = wide(&path.to_string_lossy());
                    // SAFETY: as above; `p` is NUL-terminated and outlives the call.
                    let set = unsafe { d.args.SetResultFilePath(PCWSTR(p.as_ptr())) };
                    match set {
                        Ok(()) => Some(op),
                        Err(e) => {
                            log::warn!("a download's file could not be set: {}", e.message());
                            None
                        }
                    }
                }
                Err(_) => None,
            },
            None => None,
        };
        if let Some(op) = &op {
            self.follow_download(id, op);
        }
        // SAFETY: the event argument and its deferral are live COM objects kept since the callback. A
        // download with no file of the app's choosing is never saved (the engine would use its own path).
        unsafe {
            if op.is_some() {
                let _ = d.args.SetHandled(true);
            } else {
                let _ = d.args.SetCancel(true);
            }
            let _ = d.deferral.Complete();
        }
        if save_to.is_some() && op.is_none() {
            (self.sink)(WebEvent::DownloadProgress {
                id,
                received: 0,
                total: None,
                state: DownloadState::Failed("file"),
            });
        }
    }

    /// Reports a download's bytes (now and then) and each change of its state. The callbacks only send.
    fn follow_download(&self, id: u64, op: &ICoreWebView2DownloadOperation) {
        self.running.borrow_mut().insert(id, op.clone());
        let mut token = 0i64;
        {
            let sink = Arc::clone(&self.sink);
            let last: Cell<Option<Instant>> = Cell::new(None);
            let h = BytesReceivedChangedEventHandler::create(Box::new(move |op, _a| {
                let Some(op) = op else { return Ok(()) };
                let now = Instant::now();
                if last
                    .get()
                    .is_some_and(|t| now.duration_since(t) < PROGRESS_GAP)
                {
                    return Ok(());
                }
                last.set(Some(now));
                sink(progress_of(id, &op));
                Ok(())
            }));
            // SAFETY: `op` and the handler are live COM objects; `token` is a valid out value.
            let _ = unsafe { op.add_BytesReceivedChanged(&h, &mut token) };
        }
        let (sink, running) = (Arc::clone(&self.sink), Rc::clone(&self.running));
        let inbox = Rc::clone(&self.inbox);
        let over = Cell::new(false);
        let h = StateChangedEventHandler::create(Box::new(move |op, _a| {
            let Some(op) = op else { return Ok(()) };
            // Nothing is told after the end (the cancel below may raise a change of its own).
            if over.get() {
                return Ok(());
            }
            let event = progress_of(id, &op);
            let WebEvent::DownloadProgress { state, .. } = event else {
                return Ok(());
            };
            if state.ended() {
                over.set(true);
                if let Ok(mut r) = running.try_borrow_mut() {
                    r.remove(&id);
                }
            }
            sink(event);
            if state.ended() {
                inbox.borrow_mut().push_back(Inbound::DownloadEnded);
                sink(WebEvent::Pump);
            }
            if let DownloadState::Failed(_) = state {
                // The engine keeps a download that stopped on an error, with its partial file, and may go on with it
                // by itself. The list says it failed, so the engine ends it too and the partial file goes.
                // SAFETY: a live download operation, from its own callback.
                let _ = unsafe { op.Cancel() };
            }
            Ok(())
        }));
        // SAFETY: as above.
        let _ = unsafe { op.add_StateChanged(&h, &mut token) };
        // The first word: it runs.
        (self.sink)(progress_of(id, op));
    }

    /// Cancels every download under way (the window is ending): the engine removes their partial files.
    fn cancel_running(&self) {
        let ops: Vec<ICoreWebView2DownloadOperation> = self
            .running
            .borrow_mut()
            .drain()
            .map(|(_, op)| op)
            .collect();
        for op in ops {
            // SAFETY: a live download operation.
            let _ = unsafe { op.Cancel() };
        }
    }

    /// The find of the slot's view, made the first time (with its two change handlers).
    fn find_of(&mut self, slot: &Slot) -> Result<(ICoreWebView2Find, Rc<Cell<u64>>), String> {
        if let Some(f) = self.finds.get(slot) {
            return Ok((f.find.clone(), Rc::clone(&f.seq)));
        }
        let live = self.live(slot).ok_or("no web view")?;
        let w28 = live
            .webview
            .cast::<ICoreWebView2_28>()
            .map_err(|_| "this WebView2 Runtime has no find".to_string())?;
        // SAFETY: a live view of a runtime that has the find.
        let find = unsafe { w28.Find() }.map_err(|e| e.message())?;
        let mut token = 0i64;
        let seq: Rc<Cell<u64>> = Rc::default();
        let sink = ViewSink::new(&self.sink, slot);
        let now = Rc::clone(&seq);
        let h = FindMatchCountChangedEventHandler::create(Box::new(move |f, _a| {
            if let Some(f) = f {
                let (m, seq) = (found_of(&f), now.get());
                sink.send(|tab| WebEvent::Found {
                    tab,
                    seq,
                    result: Ok(m),
                });
            }
            Ok(())
        }));
        // SAFETY: `find` and the handler are live COM objects; `token` is a valid out value.
        let _ = unsafe { find.add_MatchCountChanged(&h, &mut token) };
        let sink = ViewSink::new(&self.sink, slot);
        let now = Rc::clone(&seq);
        let h = FindActiveMatchIndexChangedEventHandler::create(Box::new(move |f, _a| {
            if let Some(f) = f {
                let (m, seq) = (found_of(&f), now.get());
                sink.send(|tab| WebEvent::Found {
                    tab,
                    seq,
                    result: Ok(m),
                });
            }
            Ok(())
        }));
        // SAFETY: as above.
        let _ = unsafe { find.add_ActiveMatchIndexChanged(&h, &mut token) };
        self.finds.insert(
            slot.clone(),
            PageFind {
                find: find.clone(),
                seq: Rc::clone(&seq),
            },
        );
        Ok((find, seq))
    }

    /// Starts find number `seq`, of `text`, in the slot's view.
    fn start_find(&mut self, slot: &Slot, text: &str, seq: u64) -> Result<(), String> {
        let (find, now) = self.find_of(slot)?;
        now.set(seq);
        let Some(Env::Ready(env)) = &self.state.env else {
            return Err("no browser".to_string());
        };
        let env15 = env
            .cast::<ICoreWebView2Environment15>()
            .map_err(|_| "this WebView2 Runtime has no find".to_string())?;
        // SAFETY: a live environment of a runtime that has the find.
        let options = unsafe { env15.CreateFindOptions() }.map_err(|e| e.message())?;
        let term = wide(text);
        // SAFETY: `options` is live; `term` is NUL-terminated and outlives the call.
        unsafe {
            options
                .SetFindTerm(PCWSTR(term.as_ptr()))
                .map_err(|e| e.message())?;
            let _ = options.SetIsCaseSensitive(false);
            let _ = options.SetShouldMatchWord(false);
            let _ = options.SetShouldHighlightAllMatches(true);
            let _ = options.SetSuppressDefaultFindDialog(true);
        }
        let sink = ViewSink::new(&self.sink, slot);
        let held = find.clone();
        let h = FindStartCompletedHandler::create(Box::new(move |r| {
            let result = match r {
                Ok(()) => Ok(found_of(&held)),
                Err(e) => Err(e.message()),
            };
            sink.send(|tab| WebEvent::Found { tab, seq, result });
            Ok(())
        }));
        // SAFETY: `find`, `options` and the handler are live COM objects.
        unsafe { find.Start(&options, &h) }.map_err(|e| e.message())
    }

    /// The slot's view cannot be made: nothing of it is kept (a later open tries again, so a runtime
    /// installed meanwhile is found), and the window is told why.
    fn fail(&mut self, slot: &Slot, why: &str, missing_runtime: bool) {
        self.state.views.remove(slot);
        ViewSink::new(&self.sink, slot).send(|tab| WebEvent::Failed {
            tab,
            why: why.to_string(),
            missing_runtime,
        });
    }

    /// The next generation of the slot's view.
    fn next_generation(&mut self, slot: &Slot) -> u64 {
        let g = self.state.generations.entry(slot.clone()).or_insert(0);
        *g += 1;
        *g
    }

    /// Starts the browser (the first time) and, once it exists, the slot's controller.
    fn ensure(&mut self, slot: &Slot) {
        if !self.state.views.contains_key(slot) {
            return;
        }
        match self.state.env {
            None => {
                let (check, sink) = (Arc::clone(&self.runtime), Arc::clone(&self.sink));
                let job = move || sink(WebEvent::Runtime(check()));
                match std::thread::Builder::new()
                    .name("fb-web-runtime".into())
                    .spawn(job)
                {
                    Ok(_) => self.state.env = Some(Env::Checking),
                    Err(e) => self.fail(
                        slot,
                        &format!("the runtime check could not start: {e}"),
                        false,
                    ),
                }
            }
            Some(Env::Checking | Env::Creating) => {}
            Some(Env::Ready(_)) => self.start_controller(slot),
        }
    }

    /// Makes the browser in the profile's WebView2 folder.
    fn start_env(&self) -> Result<(), String> {
        let inbox = Rc::clone(&self.inbox);
        let sink = Arc::clone(&self.sink);
        let handler =
            CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(move |err, env| {
                let result = match err {
                    Ok(()) => env.ok_or_else(|| "the browser gave no environment".to_string()),
                    Err(e) => Err(e.message()),
                };
                inbox.borrow_mut().push_back(Inbound::Env(result));
                sink(WebEvent::Pump);
                Ok(())
            }));
        let folder = wide(&self.data_dir.to_string_lossy());
        let o = CoreWebView2EnvironmentOptions::default();
        // SAFETY: the options object is ours alone and not yet shared with the loader.
        unsafe {
            // Thin scrollbars over the page that fade when it is still, as Windows 11 draws them.
            o.set_scroll_bar_style(COREWEBVIEW2_SCROLLBAR_STYLE_FLUENT_OVERLAY);
            // Chrome extensions (spec section 12): the profile can then take unpacked ones through
            // `AddBrowserExtension`. Nothing is loaded until the app asks.
            o.set_are_browser_extensions_enabled(true);
            // The RAM and hygiene switches (spec section 4.3).
            if !self.browser_args.is_empty() {
                o.set_additional_browser_arguments(self.browser_args.clone());
            }
        }
        let options: Option<ICoreWebView2EnvironmentOptions> = Some(o.into());
        // SAFETY: `folder` is a NUL-terminated UTF-16 string that outlives the call; the options and
        // the handler are live COM objects the loader keeps alive until it fires.
        unsafe {
            CreateCoreWebView2EnvironmentWithOptions(
                PCWSTR::null(),
                PCWSTR(folder.as_ptr()),
                options.as_ref(),
                &handler,
            )
        }
        .map_err(|e| e.message())
    }

    /// Every slot that has a view.
    fn slots(&self) -> Vec<Slot> {
        self.state.views.keys().cloned().collect()
    }

    /// Drops the browser when no view uses it any more (its processes end with it). A browser with downloads under
    /// way is kept until the last one ends (`Inbound::DownloadEnded`): closing the last awake tab, or a reload that
    /// makes a page's view anew, must not end them.
    fn drop_idle_env(&mut self) {
        if self.state.views.is_empty() && self.running.borrow().is_empty() {
            self.state.env = None;
        }
        self.settle_engine_gate();
    }

    /// Ends the engine's start on the gate shared with the shells' starts once nothing of it is under way: no
    /// browser being made and no view waiting for its controller (whose arrival puts the browser in its own job).
    fn settle_engine_gate(&mut self) {
        if self.state.engine_gate.is_none() {
            return;
        }
        let making = matches!(self.state.env, Some(Env::Creating | Env::Checking))
            || self.state.views.values().any(|v| v.creating);
        if !making {
            self.state.engine_gate = None;
        }
    }

    /// Ends every download under way, each told it ended in `state` (the browser behind them is gone, so nothing is
    /// asked of it).
    fn end_running(&self, state: DownloadState) {
        for (_, e) in drain_running(&self.running, state) {
            (self.sink)(e);
        }
    }

    fn start_controller(&mut self, slot: &Slot) {
        let Some(Env::Ready(env)) = &self.state.env else {
            return;
        };
        let env = env.clone();
        let Some(view) = self.state.views.get_mut(slot) else {
            return;
        };
        if view.creating || view.live.is_some() {
            return;
        }
        view.creating = true;
        view.moved = false;
        // What the view waited for before its controller could be asked for: the engine's own start.
        let waited = view.put.elapsed();
        if slot.is_page() && waited >= Duration::from_millis(2) {
            diag::part(&slot.owner, "engine_start", waited);
            log::info!(target: diag::TARGET, "engine=start ms={}", waited.as_millis());
        }
        let parent = view.parent;
        // A view's own window is one of the parent's child windows that are not there yet (PR 17, an overlay's corners;
        // look plan P4, a page's).
        {
            let before: Vec<HWND> = Self::child_window_handles(parent)
                .into_iter()
                .map(|(h, _, _)| h)
                .collect();
            if let Some(v) = self.state.views.get_mut(slot) {
                v.window = None;
                v.before = before;
            }
        }
        let Some(view) = self.state.views.get_mut(slot) else {
            return;
        };
        let (inbox, sink) = (Rc::clone(&self.inbox), Arc::clone(&self.sink));
        let (held_slot, generation) = (slot.clone(), view.generation);
        let handler = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(
            move |err, controller| {
                let result = match err {
                    Ok(()) => controller.ok_or_else(|| "the browser gave no view".to_string()),
                    Err(e) => Err(e.message()),
                };
                inbox.borrow_mut().push_back(Inbound::Controller {
                    slot: held_slot.clone(),
                    generation,
                    result,
                    answered: Instant::now(),
                });
                sink(WebEvent::Pump);
                Ok(())
            },
        ));
        let asked = Instant::now();
        view.asked = Some(asked);
        let r = if is_private(&slot.owner) {
            ask_private_controller(&env, parent, &handler, None)
        } else if slot.is_panel() {
            ask_private_controller(&env, parent, &handler, Some(crate::panel::PROFILE))
        } else {
            // SAFETY: `parent` is the app's own live window on this thread; the handler is a live COM object.
            unsafe { env.CreateCoreWebView2Controller(parent, &handler) }
        };
        if slot.is_page() {
            diag::part(&slot.owner, "view_ask", asked.elapsed());
        }
        if let Err(e) = r {
            let why = e.message();
            self.fail(slot, &why, false);
        }
    }

    /// A controller arrived: set it up and send it where it was asked to go.
    fn adopt(&mut self, slot: &Slot, generation: u64, controller: ICoreWebView2Controller) {
        let current = self
            .state
            .views
            .get(slot)
            .is_some_and(|v| v.generation == generation);
        if !current {
            // The view closed (or reopened) while the browser was making this one.
            // SAFETY: closing a controller we own.
            let _ = unsafe { controller.Close() };
            return;
        }
        // Before anything loads in it: a private tab never gets a view of the person's profile, nor the other way round.
        let private = in_private(&controller);
        let made = if slot.is_panel() {
            self.configure_panel(slot, &controller, private)
        } else if private.unwrap_or(false) != is_private(&slot.owner) {
            Err("the engine gave no private view".to_string())
        } else {
            self.configure(slot, &controller)
        };
        match made {
            Ok(webview) => {
                // The browser process in its own job, which allows no breakaway: what it starts stays with the app
                // also while a terminal's shell starts (review of PR 19, 1).
                let mut pid = 0u32;
                // SAFETY: `webview` is a live COM object; `pid` is a valid out value.
                if unsafe { webview.BrowserProcessId(&mut pid) }.is_ok() {
                    fb_win::job::keep_engine_in_job(pid);
                }
                self.set_download_folder(&webview);
                let Some(view) = self.state.views.get_mut(slot) else {
                    return;
                };
                let live = Live {
                    controller,
                    webview,
                };
                view.creating = false;
                if std::mem::take(&mut view.moved) {
                    // SAFETY: the controller is a live COM object; `parent` is one of the app's live windows.
                    if let Err(e) = unsafe { live.controller.SetParentWindow(view.parent) } {
                        // Its first window may be gone by now: the view counts as failed, a reload makes it again.
                        log::warn!("a view could not be moved: {}", e.message());
                        // SAFETY: closing a controller we own.
                        let _ = unsafe { live.controller.Close() };
                        self.fail(slot, &e.message(), false);
                        return;
                    }
                }
                if slot.is_page() {
                    view.page_zoom = Some(PageZoom::hear(
                        &live.controller,
                        &live.webview,
                        (&slot.owner, Rc::clone(&self.zoom_rule)),
                        ViewSink::new(&self.sink, slot),
                    ));
                }
                Self::go_live(view, live, self.low_memory_hidden && slot.is_page(), slot);
                self.apply_corners(slot);
                self.raise_overlays();
                self.watch_workers(slot);
                ViewSink::new(&self.sink, slot).send(|tab| WebEvent::Ready { tab });
            }
            Err(why) => {
                // SAFETY: closing a controller we own.
                let _ = unsafe { controller.Close() };
                self.fail(slot, &why, false);
            }
        }
    }

    /// Makes the app's downloads folder the profile's default one (before the view's first page), so a file the
    /// engine starts before the window has named it never lands in a folder the app did not choose.
    fn set_download_folder(&self, webview: &ICoreWebView2) {
        let Some(dir) = &self.download_dir else {
            return;
        };
        let profile = webview
            .cast::<ICoreWebView2_13>()
            // SAFETY: `webview` is a live COM object.
            .and_then(|w| unsafe { w.Profile() });
        let p = wide(&dir.to_string_lossy());
        // SAFETY: a live profile; `p` is NUL-terminated and outlives the call.
        let set =
            profile.and_then(|pr| unsafe { pr.SetDefaultDownloadFolderPath(PCWSTR(p.as_ptr())) });
        if let Err(e) = set {
            log::warn!(
                "the profile's download folder could not be set: {}",
                e.message()
            );
        }
    }

    /// The engine gets the view's place and whether it shows ([`View::place`]): the place first when it shows, so that
    /// a page an agent works in never comes up beside its place, and last when it hides.
    fn put_in_place(&mut self, slot: &Slot) {
        let Some(v) = self.state.views.get(slot) else {
            return;
        };
        let Some(l) = &v.live else { return };
        let (at, shown) = v.place();
        // SAFETY: `controller` is a live COM object.
        unsafe {
            if !shown {
                let _ = l.controller.SetIsVisible(false);
            }
            let mut now = RECT::default();
            let _ = l.controller.Bounds(&mut now);
            if now != to_rect(at) {
                let _ = l.controller.SetBounds(to_rect(at));
            }
            if shown {
                let _ = l.controller.SetIsVisible(true);
            }
        }
    }

    /// [`WebBackend::capture_still`] and [`WebBackend::capture_picture`].
    fn capture(
        &mut self,
        slot: &Slot,
        token: u64,
        format: COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT,
    ) {
        let _span = diag::span("engine-still-ask");
        let sink = ViewSink::new(&self.sink, slot);
        let none = || {
            sink.send(|tab| WebEvent::Still {
                tab,
                token,
                png: None,
            });
        };
        let Some(l) = self.awake(slot).cloned() else {
            none();
            return;
        };
        let asked = Instant::now();
        // SAFETY: a null argument asks for a new stream.
        let Some(stream) = (unsafe { SHCreateMemStream(None) }) else {
            none();
            return;
        };
        let (to, held) = (sink.clone(), stream.clone());
        let h = CapturePreviewCompletedHandler::create(Box::new(move |err| {
            let png = err.ok().and_then(|()| read_stream(&held));
            diag::still_answered(asked, png.as_ref().map_or(0, Vec::len));
            to.send(|tab| WebEvent::Still { tab, token, png });
            Ok(())
        }));
        // SAFETY: `webview`, the stream and the handler are live COM objects.
        let r = unsafe { l.webview.CapturePreview(format, &stream, &h) };
        match r {
            Ok(()) => diag::still_asked(asked),
            Err(e) => {
                log::debug!("a page's still could not be asked for: {}", e.message());
                none();
            }
        }
    }

    /// Puts the view where it was asked to be and sends it to its address (an empty one: nowhere).
    /// A page's own window ([`WindowAsk`]) is sent there by the engine.
    fn go_live(view: &mut View, live: Live, low_memory: bool, slot: &Slot) {
        let overlay = slot.is_overlay();
        // SAFETY: `live` holds live COM objects owned here.
        unsafe {
            let (at, shown) = view.place();
            let _ = live.controller.SetBounds(to_rect(at));
            let _ = live.controller.SetIsVisible(shown);
            // An overlay's zoom asked for before it was live is on before its first document (PR 17): the page's
            // first viewport is then the one the app sized its box for.
            if overlay && (view.zoom - 1.0).abs() > 1e-9 {
                let _ = live.controller.SetZoomFactor(view.zoom);
            }
        }
        if let Some(z) = &view.page_zoom {
            let want = z.rule_of(&view.url);
            if (want - 1.0).abs() > 1e-9 {
                z.put(want);
            }
        }
        let first: FirstAddress = Rc::new(RefCell::new(Some(view.url.clone())));
        // An overlay (a toolbar popup) is readied first: its first document must get the popup's scripts (PR 17).
        if slot.is_panel() {
            crate::panel::show(&live.webview, &view.url);
        } else if overlay && let Some(ask) = view.ask.take() {
            // An extension's window (a page's own pop-up keeps its ask, for below). Never sent to its address by us, also
            // when the engine does not take the view: it would then open for a web page too.
            let webview = live.webview.clone();
            crate::sizer::prepare_window(&live.webview, move || {
                ask.give(&webview);
            });
        } else if overlay {
            let webview = live.webview.clone();
            crate::sizer::prepare(&live.webview, move || send_first(&webview, &first));
        } else if !view.ask.take().is_some_and(|ask| ask.give(&live.webview)) {
            // An answer from the page, not only from the engine: the document is there. With no answer to come it is
            // sent as it is. The view gone, so is the address.
            let (webview, waits) = (live.webview.clone(), Rc::downgrade(&first));
            let asked = evaluate(&live.webview, "0", move |_| {
                if let Some(first) = waits.upgrade() {
                    send_first(&webview, &first);
                }
            });
            if asked.is_err() {
                send_first(&live.webview, &first);
            }
            view.first = Some(first);
        }
        if low_memory {
            set_memory_low(&live.webview, view.background);
        }
        if view.muted {
            set_view_muted(&live.webview, true);
        }
        let b = view.bounds;
        log::debug!(
            target: diag::TARGET,
            "view live visible={} bounds={},{},{}x{}",
            view.visible,
            b.x,
            b.y,
            b.w,
            b.h
        );
        view.live = Some(live);
    }

    /// Settings and every handler of one view. The handlers hold the sink and the view's slot and
    /// nothing of the host.
    fn configure(
        &self,
        slot: &Slot,
        controller: &ICoreWebView2Controller,
    ) -> Result<ICoreWebView2, String> {
        // SAFETY: `controller` is a live COM object.
        let webview = unsafe { controller.CoreWebView2() }
            .map_err(|x| format!("the page: {}", x.message()))?;
        apply_look(self.look.get(), controller, &webview);
        ground_by_page(controller, &webview, Rc::clone(&self.look));
        if slot.is_page()
            && let Some((host, folder)) = self.site.borrow().as_ref()
        {
            map_virtual_host(&webview, host, Some(folder));
        }
        // SAFETY: `webview` is live; settings are plain flags.
        unsafe {
            if let Ok(s) = webview.Settings() {
                // A page cannot talk to the app.
                let _ = s.SetIsWebMessageEnabled(false);
                let _ = s.SetAreHostObjectsAllowed(false);
                // No status bubble at the window's foot (the address of a link under the pointer, or of the page
                // loading): Max, 2026-12-14.
                let _ = s.SetIsStatusBarEnabled(false);
                // The person's browser: it offers to save a password and fills in saved ones and forms.
                // Not in a private window, where nothing is kept.
                let keeps = !is_private(&slot.owner);
                if let Ok(s4) = s.cast::<ICoreWebView2Settings4>() {
                    let _ = s4.SetIsPasswordAutosaveEnabled(keeps);
                    let _ = s4.SetIsGeneralAutofillEnabled(keeps);
                }
            }
        }
        // The navigation that began last (its number, its address and the page it left): a failed load names
        // where it was going and where it came from.
        let started: MainDocument = Rc::default();
        // The view's app links: its navigations, its new-window requests and the browser's launch share one
        // memory, so a link the browser tells twice is asked about once.
        let app_links = AppLinks::new(ViewSink::new(&self.sink, slot));
        // A tab's page gets the app's script for each address it goes to (the ad blocker's hide rules).
        let scripts = slot
            .is_page()
            .then(|| DocScripts::new(Rc::clone(&self.page_scripts)));
        // And the page bridge's script for the addresses it names (PR 14).
        let runtime = Rc::new(RuntimeUse::new(self.local_watch));
        let bridge = (slot.is_page() && self.bridge.borrow().is_some())
            .then(|| DocBridge::new(Rc::clone(&self.bridge), Rc::clone(&runtime)));
        if let Some(b) = &bridge {
            b.hear(&webview, ViewSink::new(&self.sink, slot));
        }
        if slot.is_page() && self.local_watch {
            crate::page_watch::watch(&webview, runtime, ViewSink::new(&self.sink, slot));
        }
        // An overlay (a toolbar popup) tells how big its document wants to be, as Chrome sizes one (PR 17).
        if !slot.is_page() {
            crate::sizer::hear(&webview, ViewSink::new(&self.sink, slot));
        }

        self.hear_nav_starting(
            &webview,
            slot,
            &started,
            scripts.clone(),
            bridge.clone(),
            app_links.clone(),
        );
        hear_nav_completed(
            &webview,
            ViewSink::new(&self.sink, slot),
            Rc::clone(&started),
        );
        hear_source_changed(&webview, ViewSink::new(&self.sink, slot), bridge.clone());
        hear_history(&webview, ViewSink::new(&self.sink, slot));
        hear_title(&webview, ViewSink::new(&self.sink, slot));
        if let Some(scripts) = &scripts {
            scripts.hear_dom_loaded(&webview);
        }
        if slot.is_page()
            && let Some(Env::Ready(env)) = &self.state.env
        {
            filter_requests(
                &webview,
                env,
                Rc::clone(&self.requests),
                Rc::clone(&started),
                ViewSink::new(&self.sink, slot),
            );
            if self.requests.borrow().is_some() {
                watch_requests(&webview, true);
            }
        }
        // Only a tab's page may ask for the link popup.
        let glance = slot
            .is_page()
            .then(|| (Rc::clone(&self.link_glance), slot.owner.clone()));
        take_new_windows(
            &webview,
            ViewSink::new(&self.sink, slot),
            app_links.clone(),
            glance,
            (self.lent.clone(), slot.owner.clone()),
            slot.is_page().then(|| self.window_asks.clone()),
            Rc::clone(&self.extensions),
        );
        if slot.is_page() && !is_private(&slot.owner) {
            self.workers.hear(&webview);
        }
        // A view about to become a page's window ([`WindowAsk`]) takes its scripts another way for its first page.
        let window = (self.state.views.get(slot)).is_some_and(|v| v.ask.is_some());
        if let (true, Some(scripts)) = (window, &scripts) {
            scripts.hear_window(&webview, crate::glance::page_script());
        }
        if slot.is_page() {
            if !window {
                add_document_script(&webview, &crate::glance::page_script(), |_| {});
            }
            // A view made again (a wake, a reload after a crash) starts its pinned script anew.
            if let Some(id) = self.link_glance.borrow_mut().get_mut(&slot.owner) {
                *id = None;
                add_pinned_script(&webview, &slot.owner, &self.link_glance);
            }
            if let Some(Env::Ready(env)) = &self.state.env {
                offer_glance(&webview, env, ViewSink::new(&self.sink, slot));
            }
        }
        read_favicons(&webview, ViewSink::new(&self.sink, slot));
        ask_external_uris(&webview, app_links);
        self.hold_permissions(&webview, slot);
        log_cert_errors(&webview, ViewSink::new(&self.sink, slot));
        hear_process_failed(
            &webview,
            Arc::clone(&self.sink),
            Rc::clone(&self.inbox),
            ViewSink::new(&self.sink, slot),
        );
        note_close_requests(&webview, ViewSink::new(&self.sink, slot));
        hear_full_screen(&webview, ViewSink::new(&self.sink, slot));
        if slot.is_page() {
            hear_audio(&webview, ViewSink::new(&self.sink, slot));
            hear_sharing(&webview, ViewSink::new(&self.sink, slot));
        }
        self.hold_downloads(&webview, slot)?;
        self.hear_keys(controller, slot);
        Ok(webview)
    }

    /// [`WebHost::configure`] of a panel: nothing of a tab's page, only [`crate::panel`]'s walls, and the keys and the end
    /// of its process as any view.
    fn configure_panel(
        &self,
        slot: &Slot,
        controller: &ICoreWebView2Controller,
        private: Option<bool>,
    ) -> Result<ICoreWebView2, String> {
        // SAFETY: `controller` is a live COM object.
        let webview = unsafe { controller.CoreWebView2() }
            .map_err(|x| format!("the panel: {}", x.message()))?;
        if private != Some(true) || crate::panel::profile_of(&webview) != crate::panel::PROFILE {
            return Err("the engine gave the panel no profile of its own".to_string());
        }
        apply_look(self.look.get(), controller, &webview);
        crate::panel::configure(&webview, controller, ViewSink::new(&self.sink, slot))?;
        hear_process_failed(
            &webview,
            Arc::clone(&self.sink),
            Rc::clone(&self.inbox),
            ViewSink::new(&self.sink, slot),
        );
        self.hear_keys(controller, slot);
        Ok(webview)
    }

    /// The start of a navigation: the walls decide, a link to an app is offered to the window, and the page's
    /// scripts and bridge hear where it goes.
    fn hear_nav_starting(
        &self,
        webview: &ICoreWebView2,
        slot: &Slot,
        started: &MainDocument,
        scripts: Option<DocScripts>,
        bridge: Option<DocBridge>,
        links: AppLinks,
    ) {
        let mut token = 0i64;
        let sink = ViewSink::new(&self.sink, slot);
        let started = Rc::clone(started);
        // An overlay may open the pages of the enabled extensions (an extension popup); a tab only when the
        // app sent it there (an options page).
        let (extensions, overlay) = (Rc::clone(&self.extensions), !slot.is_page());
        let (app_sent, own_slot) = (Rc::clone(&self.app_sent), slot.clone());
        let windows = Rc::clone(&self.extension_windows);
        let h = NavigationStartingEventHandler::create(Box::new(move |w, args| {
            let Some(args) = args else { return Ok(()) };
            // SAFETY: `args` is the live event argument of this callback.
            let uri = get_string(|p| unsafe { args.Uri(p) });
            // One shot: the app's mark goes with this navigation, whether or not it is the one the app sent
            // (a redirect after it starts a navigation of its own, with no mark).
            let sent = app_sent.borrow_mut().remove(&own_slot);
            // The page the navigation leaves (the address only changes once the new one commits).
            // SAFETY: `w` is the live sender of this callback.
            let from = w
                .as_ref()
                .map(|w| get_string(|p| unsafe { w.Source(p) }))
                .unwrap_or_default();
            // An extension's window has no address on it, and the page that asked for it may hold on to it: it never
            // shows a page of the web.
            let window = overlay && windows.borrow().contains(&own_slot);
            let allowed = (!window && walls::nav_allowed(&uri, &from, true)) || {
                let ids = extensions.borrow();
                if overlay {
                    walls::extension_page_allowed(&uri, &ids)
                } else {
                    walls::extension_tab_allowed(&uri, &from, sent.as_deref(), &ids)
                        || walls::file_allowed(&uri, &from, sent.as_deref(), in_history(&args))
                }
            };
            // A link to an app is stopped here and the window may ask the person; the browser never
            // launches it.
            if !allowed && links.offer(&uri, &from) {
                // SAFETY: as above.
                let _ = unsafe { args.SetCancel(true) };
                return Ok(());
            }
            if allowed {
                let mut nav = 0u64;
                // SAFETY: as above.
                let _ = unsafe { args.NavigationId(&mut nav) };
                sink.send(|tab| WebEvent::Note {
                    tab,
                    note: WebNote::new(NoteKind::Nav, &uri, &from),
                });
                *started.borrow_mut() = Some((nav, uri.clone(), from));
                if let (Some(scripts), Some(w)) = (&scripts, &w) {
                    scripts.navigating(w, &uri);
                }
                if let (Some(bridge), Some(w)) = (&bridge, &w) {
                    bridge.navigating(w, &uri);
                }
                sink.send(|tab| WebEvent::Loading { tab, url: uri, nav });
            } else {
                // SAFETY: as above.
                let _ = unsafe { args.SetCancel(true) };
                sink.send(|tab| WebEvent::Note {
                    tab,
                    note: WebNote::new(NoteKind::NavRefused, &uri, &from).detail("scheme"),
                });
                sink.send(|tab| WebEvent::Refused { tab, url: uri });
            }
            Ok(())
        }));
        // SAFETY: `webview` and the handler are live COM objects; `token` is a valid out value.
        let _ = unsafe { webview.add_NavigationStarting(&h, &mut token) };
    }

    /// The keys the app takes from the page (a chord) and the page taking or losing the keyboard.
    fn hear_keys(&self, controller: &ICoreWebView2Controller, slot: &Slot) {
        let mut token = 0i64;
        {
            let (sink, filter) = (ViewSink::new(&self.sink, slot), Rc::clone(&self.filter));
            let overlay = slot.is_overlay();
            let h = AcceleratorKeyPressedEventHandler::create(Box::new(move |_c, args| {
                let Some(args) = args else {
                    return Err(E_POINTER.into());
                };
                let mut kind = COREWEBVIEW2_KEY_EVENT_KIND(0);
                let mut vk = 0u32;
                // SAFETY: `args` is the live argument of this callback.
                unsafe {
                    let _ = args.KeyEventKind(&mut kind);
                    let _ = args.VirtualKey(&mut vk);
                }
                let down = kind == COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN
                    || kind == COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN;
                if !down {
                    return Ok(());
                }
                let mut status = COREWEBVIEW2_PHYSICAL_KEY_STATUS::default();
                // SAFETY: as above; `status` is a valid out value.
                let _ = unsafe { args.PhysicalKeyStatus(&mut status) };
                let key = KeyPress {
                    vk,
                    scan: status.ScanCode,
                    extended: status.IsExtendedKey.as_bool(),
                    ctrl: modifier_down(0x11),
                    shift: modifier_down(0x10),
                    alt: modifier_down(0x12),
                    down,
                    repeat: status.WasKeyDown.as_bool(),
                    overlay,
                };
                let taken = filter.borrow().as_ref().is_some_and(|f| f(&key));
                note_heard(&key, taken);
                log::debug!(
                    "page key {:#x} scan {:#x} ctrl {} shift {} alt {}: {}",
                    key.vk,
                    key.scan,
                    key.ctrl,
                    key.shift,
                    key.alt,
                    if taken { "taken" } else { "to the page" }
                );
                if taken {
                    // SAFETY: as above.
                    let _ = unsafe { args.SetHandled(true) };
                    sink.send(|tab| WebEvent::Key { tab, key });
                }
                Ok(())
            }));
            // SAFETY: `controller` and the handler are live COM objects.
            let _ = unsafe { controller.add_AcceleratorKeyPressed(&h, &mut token) };
        }
        for has in [true, false] {
            let sink = ViewSink::new(&self.sink, slot);
            let h = FocusChangedEventHandler::create(Box::new(move |_c, _a| {
                if has {
                    fb_win::keys_home::seen();
                }
                sink.send(|tab| WebEvent::Focus { tab, has });
                Ok(())
            }));
            // SAFETY: as above.
            let _ = unsafe {
                if has {
                    controller.add_GotFocus(&h, &mut token)
                } else {
                    controller.add_LostFocus(&h, &mut token)
                }
            };
        }
    }

    /// A download is held until the window has said yes: the browser would otherwise save it at once.
    /// A runtime too old to hold one back cannot show a page at all.
    fn hold_downloads(&self, webview: &ICoreWebView2, slot: &Slot) -> Result<(), String> {
        let w4 = webview.cast::<ICoreWebView2_4>().map_err(|_| {
            "this WebView2 Runtime cannot hold a download for a question".to_string()
        })?;
        let (sink, held_slot) = (ViewSink::new(&self.sink, slot), slot.clone());
        let (held, seq) = (Rc::clone(&self.downloads), Rc::clone(&self.download_seq));
        let h = DownloadStartingEventHandler::create(Box::new(move |_w, args| {
            let Some(args) = args else { return Ok(()) };
            fb_win::keys_home::download_starts();
            // At once, not with the answer: the engine shows its own (empty) downloads window meanwhile.
            // SAFETY: `args` is the live argument of this callback.
            let _ = unsafe { args.SetHandled(true) };
            // SAFETY: as above.
            let deferral = unsafe { args.GetDeferral() };
            let Ok(deferral) = deferral else {
                // No way to wait for the window: no file.
                // SAFETY: as above.
                let _ = unsafe { args.SetCancel(true) };
                return Ok(());
            };
            // SAFETY: as above.
            let (path, uri) = unsafe {
                let uri = args
                    .DownloadOperation()
                    .map(|op| get_string(|p| op.Uri(p)))
                    .unwrap_or_default();
                (get_string(|p| args.ResultFilePath(p)), uri)
            };
            let file = path
                .rsplit(['\\', '/'])
                .next()
                .filter(|f| !f.is_empty())
                .unwrap_or("a file")
                .to_string();
            seq.set(seq.get() + 1);
            let id = seq.get();
            held.borrow_mut().insert(
                id,
                Download {
                    slot: held_slot.clone(),
                    args: args.clone(),
                    deferral,
                },
            );
            sink.send(|tab| WebEvent::Download {
                tab,
                id,
                file,
                host: host_label(&uri),
                url: uri,
            });
            Ok(())
        }));
        let mut token = 0i64;
        // SAFETY: `w4` and the handler are live COM objects; `token` is a valid out value.
        if unsafe { w4.add_DownloadStarting(&h, &mut token) }.is_err() {
            return Err("the download question could not be registered".to_string());
        }
        // The engine's own downloads window ("When you download files from the web, they'll show up here."): it opens
        // over the page of the link when a tab opened for a file goes again, though that download is `Handled`. Its
        // features `DownloadsHub*` turned off, the answer given later or the tab hidden first did not stop it (measured,
        // 159.0.4402.78), so it is closed at once, before it draws (Max, 2026-12-30).
        if let Ok(w9) = webview.cast::<ICoreWebView2_9>() {
            let h = IsDefaultDownloadDialogOpenChangedEventHandler::create(Box::new(|w, _| {
                let Some(w9) = w.and_then(|w| w.cast::<ICoreWebView2_9>().ok()) else {
                    return Ok(());
                };
                let mut open = BOOL(0);
                // SAFETY: a live COM object on its thread; `open` is a valid out value.
                unsafe {
                    w9.IsDefaultDownloadDialogOpen(&mut open)?;
                    if open.as_bool() {
                        log::info!("the engine's own downloads window opened: closed");
                        w9.CloseDefaultDownloadDialog()?;
                        fb_win::keys_home::engine_window_closed();
                    }
                }
                Ok(())
            }));
            // SAFETY: as above.
            let _ = unsafe { w9.add_IsDefaultDownloadDialogOpenChanged(&h, &mut token) };
        }
        Ok(())
    }

    /// A permission request is denied and noted (the permission's word and the asking site), unless it is one the
    /// window may be asked about ([`walls::askable`]: camera, microphone, location, clipboard read, from the page's
    /// own http(s) origin, in a page view): the browser holds that one until `answer_permission`. The engine is
    /// told not to save the answer in its profile, so the window's own saved answers are the only memory.
    fn hold_permissions(&self, webview: &ICoreWebView2, slot: &Slot) {
        let sink = ViewSink::new(&self.sink, slot);
        let (held, seq, held_slot) = (
            Rc::clone(&self.permissions),
            Rc::clone(&self.permission_seq),
            slot.clone(),
        );
        let h = PermissionRequestedEventHandler::create(Box::new(move |w, args| {
            let Some(args) = args else { return Ok(()) };
            let mut kind = COREWEBVIEW2_PERMISSION_KIND(-1);
            // SAFETY: `args` and `w` are the live arguments of this callback.
            let (uri, from, user) = unsafe {
                let _ = args.PermissionKind(&mut kind);
                let from = w.map(|w| get_string(|p| w.Source(p))).unwrap_or_default();
                (
                    get_string(|p| args.Uri(p)),
                    from,
                    get_bool(|b| args.IsUserInitiated(b)),
                )
            };
            let ask = held_slot
                .is_page()
                .then(|| walls::askable(kind.0, &uri, &from))
                .flatten();
            let deferral = ask.as_ref().and_then(|_| {
                // Not asked about when the answer cannot be kept out of the profile (an old Runtime) or the
                // browser cannot wait for the window.
                // SAFETY: as above.
                unsafe {
                    let a3 = args
                        .cast::<ICoreWebView2PermissionRequestedEventArgs3>()
                        .ok()?;
                    a3.SetSavesInProfile(false).ok()?;
                    args.GetDeferral().ok()
                }
            });
            match (ask, deferral) {
                (Some((kind, origin)), Some(deferral)) => {
                    seq.set(seq.get() + 1);
                    let id = seq.get();
                    held.borrow_mut().insert(
                        id,
                        Permission {
                            slot: held_slot.clone(),
                            args: args.clone(),
                            deferral,
                        },
                    );
                    sink.send(|tab| WebEvent::Permission {
                        tab,
                        id,
                        kind,
                        origin,
                    });
                }
                _ => {
                    // SAFETY: as above.
                    let _ = unsafe { args.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY) };
                    let note = WebNote::new(NoteKind::Permission, &uri, &from)
                        .detail(permission_word(kind.0))
                        .user(user);
                    sink.send(|tab| WebEvent::Note { tab, note });
                }
            }
            Ok(())
        }));
        let mut token = 0i64;
        // SAFETY: `webview` and the handler are live COM objects; `token` is a valid out value.
        let _ = unsafe { webview.add_PermissionRequested(&h, &mut token) };
    }

    fn live(&self, slot: &Slot) -> Option<&Live> {
        self.state.views.get(slot).and_then(|v| v.live.as_ref())
    }

    /// The live view of `slot`, woken first when it is suspended: a call that makes the page do something (a
    /// navigation, a script, a find, a still) must not land in a page whose scripts are stopped. A page it woke
    /// says so with `Resumed`, so the window does not keep it at level 1.
    fn awake(&self, slot: &Slot) -> Option<&Live> {
        let l = self.live(slot)?;
        if resume_if_suspended(&l.webview) && slot.is_page() {
            (self.sink)(WebEvent::Resumed {
                tab: slot.owner.clone(),
            });
        }
        Some(l)
    }

    fn child_windows(&self) -> Vec<(String, PhysRect)> {
        Self::child_window_handles(self.parent)
            .into_iter()
            .map(|(_, class, r)| (class, r))
            .collect()
    }

    /// The parent's own child windows (the views' windows): handle, class name and box in the parent's client pixels.
    fn child_window_handles(parent: HWND) -> Vec<(HWND, String, PhysRect)> {
        struct Acc {
            parent: HWND,
            out: Vec<(HWND, String, PhysRect)>,
        }
        unsafe extern "system" fn each(hwnd: HWND, lparam: LPARAM) -> BOOL {
            // SAFETY: `lparam` is the `&mut Acc` passed below, alive for the whole enumeration on
            // this thread.
            let acc = unsafe { &mut *(lparam.0 as *mut Acc) };
            // SAFETY: plain window queries on a handle the enumeration just gave.
            unsafe {
                if GetParent(hwnd).ok() == Some(acc.parent) {
                    let mut name = [0u16; 128];
                    let n = usize::try_from(GetClassNameW(hwnd, &mut name)).unwrap_or(0);
                    let class = String::from_utf16_lossy(&name[..n]);
                    let mut r = RECT::default();
                    if GetWindowRect(hwnd, &mut r).is_ok() {
                        let mut tl = POINT {
                            x: r.left,
                            y: r.top,
                        };
                        let mut br = POINT {
                            x: r.right,
                            y: r.bottom,
                        };
                        let _ = ScreenToClient(acc.parent, &mut tl);
                        let _ = ScreenToClient(acc.parent, &mut br);
                        acc.out.push((
                            hwnd,
                            class,
                            from_rect(RECT {
                                left: tl.x,
                                top: tl.y,
                                right: br.x,
                                bottom: br.y,
                            }),
                        ));
                    }
                }
            }
            BOOL(1)
        }
        let mut acc = Acc {
            parent,
            out: Vec::new(),
        };
        // SAFETY: `acc` outlives the call and the callback only runs inside it, on this thread.
        let _ = unsafe {
            EnumChildWindows(
                Some(parent),
                Some(each),
                LPARAM(std::ptr::addr_of_mut!(acc) as isize),
            )
        };
        acc.out
    }

    /// Every shown overlay view's window goes to the top of the parent's child windows (PR 16). A view's window
    /// is placed where Windows puts it when it is made or shown, which can be under the page's: the page then
    /// covers the toolbar popup wherever the compositor draws windows in their order (measured on the CI's
    /// software renderer: the popup open, its box 100 % the page). The view's window is the child window with
    /// the view's box, or the nearest within [`OVERLAY_SLACK`] pixels per edge (the controller rounds, and a new
    /// box may not be applied yet). A shown overlay with no such window is logged with the child windows, next to
    /// the app's "toolbar popup" lines, so a miss on the person's PC is seen.
    fn raise_overlays(&self) {
        // By the window they sit in: each window's overlays are raised among its own child windows.
        let mut windows: Vec<(HWND, Vec<PhysRect>)> = Vec::new();
        for (slot, v) in &self.state.views {
            if !slot.is_overlay() || !v.visible || v.live.is_none() {
                continue;
            }
            match windows.iter_mut().find(|(w, _)| *w == v.parent) {
                Some((_, shown)) => shown.push(v.bounds),
                None => windows.push((v.parent, vec![v.bounds])),
            }
        }
        for (parent, shown) in windows {
            Self::raise_in(parent, &shown);
        }
    }

    fn raise_in(parent: HWND, shown: &[PhysRect]) {
        let children = Self::child_window_handles(parent);
        let boxes: Vec<PhysRect> = children.iter().map(|(_, _, r)| *r).collect();
        let (picked, missed) = overlay_windows(shown, &boxes);
        if !missed.is_empty() {
            let list = children
                .iter()
                .map(|(_, class, r)| format!("{class} {},{} {}x{}", r.x, r.y, r.w, r.h))
                .collect::<Vec<_>>()
                .join(", ");
            log::info!(
                "toolbar popup: no child window has the overlay's box {missed:?}, nothing raised for it; \
                 children: {list}"
            );
        }
        // SAFETY: a plain read of this process's id.
        let me = unsafe { windows_sys::Win32::System::Threading::GetCurrentProcessId() };
        for i in picked {
            let hwnd = children[i].0;
            let mut pid = 0u32;
            // SAFETY: a plain read on a child window of our own parent, just enumerated; `pid` is a valid out value.
            let _ = unsafe { GetWindowThreadProcessId(hwnd, Some(&raw mut pid)) };
            let mut flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER;
            // A window of another process (the engine's) is moved without waiting for it: a hung renderer never
            // blocks this thread.
            if pid != me {
                flags |= SWP_ASYNCWINDOWPOS;
            }
            // SAFETY: a child window of our own parent, just enumerated; only its z-order changes.
            let _ = unsafe { SetWindowPos(hwnd, Some(HWND_TOP), 0, 0, 0, 0, flags) };
        }
    }
    /// A live overlay's own child window of the parent (PR 17: its rounded corners go on it). The controller gives
    /// no handle (its window may be the engine process's), so it is the parent's child window that was not there
    /// before the controller was asked for (`View::before`), is no other view's and has the view's box (within
    /// [`OVERLAY_SLACK`]): a page view made at the same time has another box. Asked before each new box is set
    /// (the window then sits at the box it was given before, the waiting box as the popup shows). Kept once found;
    /// None while there is none.
    fn own_window(&mut self, slot: &Slot) -> Option<HWND> {
        let v = self.state.views.get(slot)?;
        // A page view's window is looked for only while it has corners to round (look plan P4): the other looks
        // never ask the system about the windows.
        if v.live.is_none() || (slot.is_page() && v.corners <= 0.0 && v.region.is_none()) {
            return None;
        }
        if v.window.is_some() {
            return v.window;
        }
        let taken: Vec<HWND> = self
            .state
            .views
            .iter()
            .filter(|(s, _)| *s != slot)
            .filter_map(|(_, o)| o.window)
            .collect();
        let fresh: Vec<(HWND, PhysRect)> = Self::child_window_handles(v.parent)
            .into_iter()
            .filter(|(h, _, _)| !v.before.contains(h) && !taken.contains(h))
            .map(|(h, _, r)| (h, r))
            .collect();
        let boxes: Vec<PhysRect> = fresh.iter().map(|(_, r)| *r).collect();
        let (picked, _) = overlay_windows(&[v.place().0], &boxes);
        let found = picked.first().map(|&i| fresh[i].0);
        if let (Some(w), Some(v)) = (found, self.state.views.get_mut(slot)) {
            v.window = Some(w);
        }
        found
    }

    /// Puts the slot's rounded corners (`View::corners`) on its own window as a window region sized to its box,
    /// or takes the region away at 0. Only when the box or the radius changed.
    fn apply_corners(&mut self, slot: &Slot) {
        let wants = self
            .state
            .views
            .get(slot)
            .is_some_and(|v| v.corners > 0.0 || v.region.is_some());
        if !wants {
            return;
        }
        let Some(hwnd) = self.own_window(slot) else {
            log::debug!("a view's own window is not known yet (its corners stay square)");
            return;
        };
        let Some(v) = self.state.views.get_mut(slot) else {
            return;
        };
        let d = (v.corners * 2.0).round();
        let d = if d.is_finite() && d > 0.0 {
            d.min(10_000.0) as i32
        } else {
            0
        };
        let (w, h) = (v.bounds.w.max(0), v.bounds.h.max(0));
        let want = (d > 0).then_some((w, h, d));
        if want == v.region {
            return;
        }
        let raw = hwnd.0;
        // SAFETY: the view's own window (it lives as long as its controller, which is live); a region made here is
        // the system's once `SetWindowRgn` takes it, and is let go here when it does not.
        let ok = unsafe {
            if d == 0 {
                SetWindowRgn(raw, std::ptr::null_mut(), 1) != 0
            } else {
                let rgn = CreateRoundRectRgn(0, 0, w + 1, h + 1, d, d);
                if rgn.is_null() {
                    false
                } else if SetWindowRgn(raw, rgn, 1) == 0 {
                    DeleteObject(rgn as HGDIOBJ);
                    false
                } else {
                    true
                }
            }
        };
        v.region = if ok { want } else { None };
    }

    /// Closes the slot's view and frees its controller; the browser environment stays.
    fn drop_view(&mut self, slot: &Slot) {
        self.cancel_downloads(Some(slot));
        self.cancel_permissions(Some(slot));
        self.finds.remove(slot);
        let gone = self.state.views.remove(slot);
        self.extension_windows.borrow_mut().remove(slot);
        if self.watching.as_ref() == Some(slot) {
            self.watching = None;
            let next = (self.state.views.iter())
                .find(|(s, v)| s.is_page() && !is_private(&s.owner) && v.live.is_some())
                .map(|(s, _)| s.clone());
            if let Some(next) = next {
                self.watch_workers(&next);
            }
        }
        if let Some(View { live: Some(l), .. }) = gone {
            let started = Instant::now();
            l.shut();
            let took = started.elapsed();
            if slot.is_page() {
                diag::part(&slot.owner, "view_close", took);
            }
            if took >= diag::SLOW_SPAN {
                log::info!(
                    target: diag::TARGET,
                    "slow engine=view-close tab={} ms={}",
                    slot.owner,
                    took.as_millis()
                );
            }
        }
    }

    /// The page shown last hears of the extensions' workers ([`crate::ext_workers`]): `slot`, when it shows, or when no
    /// live page hears of them. A page behind the front one may sleep.
    fn watch_workers(&mut self, slot: &Slot) {
        let watched = self.watching.as_ref().filter(|s| self.live(s).is_some());
        let shows = self.state.views.get(slot).is_some_and(|v| v.visible);
        if !slot.is_page()
            || is_private(&slot.owner)
            || watched == Some(slot)
            || (watched.is_some() && !shows)
        {
            return;
        }
        let Some(l) = self.live(slot) else {
            return;
        };
        crate::ext_workers::watch(&l.webview, true);
        if let Some(l) = watched.and_then(|s| self.live(s)) {
            crate::ext_workers::watch(&l.webview, false);
        }
        self.watching = Some(slot.clone());
    }

    /// Opens the slot's view for `url`; a view the slot has already is moved and sent there.
    fn put_view(&mut self, slot: &Slot, url: &str, bounds: PhysRect, visible: bool) {
        self.app_sent
            .borrow_mut()
            .insert(slot.clone(), url.to_string());
        if let Some(v) = self.state.views.get_mut(slot) {
            v.url = url.to_string();
            v.bounds = bounds;
            v.visible = visible;
            if v.live.is_some() {
                self.set_view_bounds(slot, bounds);
                self.set_view_visible(slot, visible);
                self.go_to(slot, url);
            }
            return;
        }
        let generation = self.next_generation(slot);
        self.state.views.insert(
            slot.clone(),
            View {
                generation,
                creating: false,
                live: None,
                url: url.to_string(),
                first: None,
                bounds,
                visible,
                background: slot.is_page() && !visible,
                working: false,
                muted: false,
                zoom: 1.0,
                page_zoom: None,
                asked: None,
                put: Instant::now(),
                corners: 0.0,
                region: None,
                window: None,
                parent: self.parent,
                moved: false,
                ask: None,
                before: Vec::new(),
            },
        );
        self.ensure(slot);
    }

    /// Sends the slot's view to `url`.
    fn go_to(&mut self, slot: &Slot, url: &str) {
        self.app_sent
            .borrow_mut()
            .insert(slot.clone(), url.to_string());
        if let Some(v) = self.state.views.get_mut(slot) {
            v.url = url.to_string();
            // Still waiting for its empty document: it goes here in place of where it was to go.
            if let Some(mut first) = v.first.as_ref().map(|f| f.borrow_mut())
                && first.is_some()
            {
                *first = Some(url.to_string());
                return;
            }
        }
        if let Some(l) = self.awake(slot) {
            let u = wide(url);
            // SAFETY: `webview` is live; `u` is NUL-terminated and outlives the call.
            if let Err(e) = unsafe { l.webview.Navigate(PCWSTR(u.as_ptr())) } {
                log::warn!("a view could not be sent to an address: {}", e.message());
            }
        }
    }
}

/// A load that ended: a failure noted with where it was going and where from, the title read again, `Loaded`.
/// Asks for a view of the InPrivate profile, which all private windows share, or of the one named `profile`. An engine
/// that has none is an error, never a normal view.
fn ask_private_controller(
    env: &ICoreWebView2Environment,
    parent: HWND,
    handler: &ICoreWebView2CreateCoreWebView2ControllerCompletedHandler,
    profile: Option<&str>,
) -> windows::core::Result<()> {
    let env = env.cast::<ICoreWebView2Environment10>()?;
    // SAFETY: live COM objects of this thread; `parent` is the app's own live window.
    unsafe {
        let options = env.CreateCoreWebView2ControllerOptions()?;
        options.SetIsInPrivateModeEnabled(true)?;
        if let Some(name) = profile {
            options.SetProfileName(PCWSTR(wide(name).as_ptr()))?;
        }
        env.CreateCoreWebView2ControllerWithOptions(parent, &options, handler)
    }
}

/// Whether the engine says the view's profile is an InPrivate one (None: it does not say).
fn in_private(controller: &ICoreWebView2Controller) -> Option<bool> {
    // SAFETY: `controller` is a live COM object; `on` is a valid out value.
    unsafe {
        let webview = controller.CoreWebView2().ok()?;
        let profile = webview.cast::<ICoreWebView2_13>().ok()?.Profile().ok()?;
        let mut on = BOOL(0);
        profile.IsInPrivateModeEnabled(&mut on).ok()?;
        Some(on.as_bool())
    }
}

fn hear_nav_completed(webview: &ICoreWebView2, sink: ViewSink, started: MainDocument) {
    let mut token = 0i64;
    let h = NavigationCompletedEventHandler::create(Box::new(move |w, args| {
        let (Some(w), Some(args)) = (w, args) else {
            return Ok(());
        };
        let mut st = COREWEBVIEW2_WEB_ERROR_STATUS(0);
        let mut nav = 0u64;
        // SAFETY: both are the live arguments of this callback.
        let (url, ok) = unsafe {
            let _ = args.WebErrorStatus(&mut st);
            let _ = args.NavigationId(&mut nav);
            (get_string(|p| w.Source(p)), get_bool(|b| args.IsSuccess(b)))
        };
        if load_failure_logged(ok, st.0) {
            let (to, from) = match started.borrow().as_ref() {
                Some((n, to, from)) if *n == nav => (to.clone(), from.clone()),
                _ => (url.clone(), String::new()),
            };
            let note = WebNote::new(NoteKind::LoadFailed, &to, &from).detail(web_error_name(st.0));
            sink.send(|tab| WebEvent::Note { tab, note });
        }
        // A new document clears the title (`WebEvent::Url`); one whose title is the same as the last page's
        // raises no change, so the title is read again once a load has succeeded.
        if ok {
            // SAFETY: `w` is the live sender of this callback.
            let title = get_string(|p| unsafe { w.DocumentTitle(p) });
            sink.send(|tab| WebEvent::Title { tab, title });
        }
        sink.send(|tab| WebEvent::Loaded {
            tab,
            url,
            ok,
            status: st.0.to_string(),
            nav,
        });
        Ok(())
    }));
    // SAFETY: the view and the handler are live COM objects; `token` is a valid out value.
    let _ = unsafe { webview.add_NavigationCompleted(&h, &mut token) };
}

/// The address changed: a new document (`Url`, the bridge told) or a step inside the same one (`SameDocument`).
fn hear_source_changed(webview: &ICoreWebView2, sink: ViewSink, bridge: Option<DocBridge>) {
    let mut token = 0i64;
    let h = SourceChangedEventHandler::create(Box::new(move |w, args| {
        let Some(w) = w else { return Ok(()) };
        // SAFETY: `w` and `args` are the live arguments of this callback.
        let url = get_string(|p| unsafe { w.Source(p) });
        // A change inside the same document raises no navigation: a waiting call hears of it here.
        // SAFETY: as above, `args` is live for the whole callback.
        let new_document = args
            .as_ref()
            .is_none_or(|a| get_bool(|b| unsafe { a.IsNewDocument(b) }));
        if new_document {
            // The bridge's Runtime goes off only now that another document is in place (PR 14).
            if let Some(bridge) = &bridge {
                bridge.committed(&w, &url);
            }
            sink.send(|tab| WebEvent::Url { tab, url });
        } else {
            sink.send(|tab| WebEvent::SameDocument { tab, url });
        }
        Ok(())
    }));
    // SAFETY: the view and the handler are live COM objects; `token` is a valid out value.
    let _ = unsafe { webview.add_SourceChanged(&h, &mut token) };
}

/// Back and forward became possible or not.
fn hear_history(webview: &ICoreWebView2, sink: ViewSink) {
    let mut token = 0i64;
    let h = HistoryChangedEventHandler::create(Box::new(move |w, _args| {
        let Some(w) = w else { return Ok(()) };
        // SAFETY: `w` is the live sender of this callback.
        let (can_back, can_forward) = unsafe {
            (
                get_bool(|b| w.CanGoBack(b)),
                get_bool(|b| w.CanGoForward(b)),
            )
        };
        sink.send(|tab| WebEvent::History {
            tab,
            can_back,
            can_forward,
        });
        Ok(())
    }));
    // SAFETY: the view and the handler are live COM objects; `token` is a valid out value.
    let _ = unsafe { webview.add_HistoryChanged(&h, &mut token) };
}

/// The page's title changed.
fn hear_title(webview: &ICoreWebView2, sink: ViewSink) {
    let mut token = 0i64;
    let h = DocumentTitleChangedEventHandler::create(Box::new(move |w, _args| {
        let Some(w) = w else { return Ok(()) };
        // SAFETY: `w` is the live sender of this callback.
        let title = get_string(|p| unsafe { w.DocumentTitle(p) });
        sink.send(|tab| WebEvent::Title { tab, title });
        Ok(())
    }));
    // SAFETY: the view and the handler are live COM objects; `token` is a valid out value.
    let _ = unsafe { webview.add_DocumentTitleChanged(&h, &mut token) };
}

/// A browser process ended: it is noted, then the page is gone, the whole browser is (told through the
/// host's inbox), or it recovers.
fn hear_process_failed(
    webview: &ICoreWebView2,
    sink: Sink,
    inbox: Rc<RefCell<VecDeque<Inbound>>>,
    events: ViewSink,
) {
    let mut token = 0i64;
    let h = ProcessFailedEventHandler::create(Box::new(move |w, args| {
        let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND(-1);
        let mut failure = None;
        if let Some(args) = &args {
            // SAFETY: `args` is the live argument of this callback.
            let _ = unsafe { args.ProcessFailedKind(&mut kind) };
            // The reason and exit code are a newer interface's: an older Runtime says the kind only.
            if let Ok(a2) = args.cast::<ICoreWebView2ProcessFailedEventArgs2>() {
                let mut reason = COREWEBVIEW2_PROCESS_FAILED_REASON(-1);
                let mut exit = 0i32;
                // SAFETY: as above.
                unsafe {
                    let _ = a2.Reason(&mut reason);
                    let _ = a2.ExitCode(&mut exit);
                }
                failure = Some((process_reason_word(reason.0), exit));
            }
        }
        // SAFETY: `w` is the live sender of this callback.
        let site = w
            .map(|w| get_string(|p| unsafe { w.Source(p) }))
            .unwrap_or_default();
        let mut note = WebNote::new(NoteKind::Process, &site, "").detail(process_word(kind.0));
        if let Some((reason, exit)) = failure {
            note = note.failure(reason, exit);
        }
        events.send(|tab| WebEvent::Note { tab, note });
        log::warn!(
            "an engine process failed or hangs: {} ({:?})",
            process_word(kind.0),
            failure
        );
        match failure_of_kind(kind.0) {
            // The browser restarts it and the page keeps working.
            Failure::Recovers => {
                log::info!("a browser process restarted (kind {})", kind.0)
            }
            Failure::Page => events.send(|tab| WebEvent::Gone {
                tab,
                why: "the page's process ended".to_string(),
            }),
            Failure::Browser => {
                inbox.borrow_mut().push_back(Inbound::BrowserExited);
                sink(WebEvent::Pump);
            }
        }
        Ok(())
    }));
    // SAFETY: the view and the handler are live COM objects; `token` is a valid out value.
    let _ = unsafe { webview.add_ProcessFailed(&h, &mut token) };
}

/// A page's `window.close()` that the engine lets through: the app closes the tab a page opened, nothing else.
fn note_close_requests(webview: &ICoreWebView2, sink: ViewSink) {
    let mut token = 0i64;
    let h = WindowCloseRequestedEventHandler::create(Box::new(move |w, _a| {
        // SAFETY: `w` is the live sender of this callback.
        let site = w
            .map(|w| get_string(|p| unsafe { w.Source(p) }))
            .unwrap_or_default();
        sink.send(|tab| WebEvent::Note {
            tab,
            note: WebNote::new(NoteKind::CloseIgnored, &site, ""),
        });
        Ok(())
    }));
    // SAFETY: the view and the handler are live COM objects; `token` is a valid out value.
    let _ = unsafe { webview.add_WindowCloseRequested(&h, &mut token) };
}

/// A page that puts an element in full screen (a video's button) is told to the app, which makes the
/// page cover the window until the page leaves it.
fn hear_full_screen(webview: &ICoreWebView2, sink: ViewSink) {
    let mut token = 0i64;
    let h = ContainsFullScreenElementChangedEventHandler::create(Box::new(move |w, _a| {
        let Some(w) = w else { return Ok(()) };
        // SAFETY: `w` is the live sender of this callback.
        let on = unsafe { get_bool(|b| w.ContainsFullScreenElement(b)) };
        sink.send(|tab| WebEvent::FullScreen { tab, on });
        Ok(())
    }));
    // SAFETY: the view and the handler are live COM objects; `token` is a valid out value.
    let _ = unsafe { webview.add_ContainsFullScreenElementChanged(&h, &mut token) };
}

/// A page that plays sound is told, so its tab never sleeps (spec section 10.1). An older Runtime
/// without `ICoreWebView2_8` tells nothing.
fn hear_audio(webview: &ICoreWebView2, sink: ViewSink) {
    let Ok(w8) = webview.cast::<ICoreWebView2_8>() else {
        return;
    };
    let mut token = 0i64;
    let h = IsDocumentPlayingAudioChangedEventHandler::create(Box::new(move |w, _a| {
        let Some(w8) = w.and_then(|w| w.cast::<ICoreWebView2_8>().ok()) else {
            return Ok(());
        };
        // SAFETY: `w8` is the live sender of this callback.
        let playing = get_bool(|b| unsafe { w8.IsDocumentPlayingAudio(b) });
        sink.send(|tab| WebEvent::Audio { tab, playing });
        Ok(())
    }));
    // SAFETY: the view and the handler are live COM objects; `token` is a valid out value.
    let _ = unsafe { w8.add_IsDocumentPlayingAudioChanged(&h, &mut token) };
}

/// A page that asks to share the screen is told, so its tab never sleeps. Only heard: the engine shows its picker as
/// always. An older Runtime without `ICoreWebView2_27` tells nothing.
fn hear_sharing(webview: &ICoreWebView2, sink: ViewSink) {
    let Ok(w27) = webview.cast::<ICoreWebView2_27>() else {
        return;
    };
    let mut token = 0i64;
    let h = ScreenCaptureStartingEventHandler::create(Box::new(move |_w, _a| {
        sink.send(|tab| WebEvent::Shares { tab });
        Ok(())
    }));
    // SAFETY: the view and the handler are live COM objects; `token` is a valid out value.
    let _ = unsafe { w27.add_ScreenCaptureStarting(&h, &mut token) };
}

/// The page itself asked for the window, not a frame in it (an ad, a widget of another site). False when the Runtime
/// cannot say.
fn from_main_frame(args: &ICoreWebView2NewWindowRequestedEventArgs) -> bool {
    let mut kind = COREWEBVIEW2_FRAME_KIND::default();
    // SAFETY: `args` are the live arguments of the callback; `kind` is a valid out value.
    let told = unsafe {
        args.cast::<ICoreWebView2NewWindowRequestedEventArgs3>()
            .and_then(|a3| a3.OriginalSourceFrameInfo())
            .and_then(|f| f.cast::<ICoreWebView2FrameInfo2>())
            .and_then(|f| f.FrameKind(&mut kind))
    };
    told.is_ok() && kind == COREWEBVIEW2_FRAME_KIND_MAIN_FRAME
}

/// A page's answer to a request for a window ([`popup_plan`]): one after the person's click opens as a new
/// tab beside the page ([`WebEvent::NewTab`]); a request no click started, or an address that may not open,
/// opens nothing. The new tab keeps its link to the page (`window.opener`, a sign-in needs it) through `asks`; without
/// them, and behind the page, it is a page of its own. Every request is noted for the log by site.
fn take_new_windows(
    webview: &ICoreWebView2,
    events: ViewSink,
    links: AppLinks,
    glance: Option<(LinkGlance, String)>,
    (lent, owner): (LentClicks, String),
    asks: Option<WindowAsks>,
    extensions: Rc<RefCell<Vec<String>>>,
) {
    let h = NewWindowRequestedEventHandler::create(Box::new(move |w, args| {
        let (Some(w), Some(args)) = (w, args) else {
            return Ok(());
        };
        // SAFETY: both are the live arguments of this callback.
        let (uri, from, user, features, name) = unsafe {
            let features = args
                .WindowFeatures()
                .is_ok_and(|f| get_bool(|b| f.HasSize(b)) || get_bool(|b| f.HasPosition(b)));
            let name = args
                .cast::<ICoreWebView2NewWindowRequestedEventArgs2>()
                .ok()
                .map(|a2| get_string(|p| a2.Name(p)));
            (
                get_string(|p| args.Uri(p)),
                get_string(|p| w.Source(p)),
                get_bool(|b| args.IsUserInitiated(b)),
                features,
                name,
            )
        };
        // The click the app lent for a float opens no window.
        let user = user && !lent.is_lent(&owner, Instant::now(), pressed_since);
        // The link popup's own request ([`crate::glance`]): no window, no tab.
        // The pinned rule's name counts only while the tab is pinned: a frame that names it elsewhere gets what any
        // other request for a window gets.
        let popup = crate::glance::request(name.as_deref(), &uri, user).filter(|asked| {
            glance
                .as_ref()
                .is_some_and(|(linked, tab)| *asked || linked.borrow().contains_key(tab))
        });
        if let Some(asked) = popup {
            // SAFETY: `args` is live.
            let _ = unsafe { args.SetHandled(true) };
            events.send(|tab| WebEvent::Glance {
                tab,
                url: uri,
                asked,
            });
            return Ok(());
        }
        // A link to an app in a new window (`target=_blank` to `bankid:`) opens no window: it is asked about.
        if !navigation_allowed(&uri) && links.offer(&uri, &from) {
            // SAFETY: `args` is live.
            let _ = unsafe { args.SetHandled(true) };
            return Ok(());
        }
        // An extension's own page: a window over the page, or nothing.
        if let Some(asks) = asks.as_ref().filter(|_| user)
            && walls::extension_page_allowed(&uri, &extensions.borrow())
        {
            // SAFETY: `args` is live.
            let _ = unsafe { args.SetHandled(true) };
            if let Some(ask) = asks.hold(&args) {
                events.send(|tab| WebEvent::ExtensionWindow { tab, url: uri, ask });
            }
            return Ok(());
        }
        let behind = crate::glance::behind(name.as_deref(), &uri, user);
        let mut plan = popup_plan(&uri, name.as_deref(), features, user, (0, 0));
        let blob = plan == PopupPlan::Refuse(PopupRefusal::Scheme) && own_blob(&uri, &from);
        // A file's page may open another file of this PC after the person's click, as its plain link does.
        if plan == PopupPlan::Refuse(PopupRefusal::Scheme)
            && walls::file_allowed(&uri, &from, None, false)
        {
            plan = if user {
                PopupPlan::InPlace
            } else {
                PopupPlan::Refuse(PopupRefusal::Blocked)
            };
        }
        // A blob the page made itself opens after the person's click; another site's stays refused.
        if blob {
            plan = if user {
                PopupPlan::InPlace
            } else {
                PopupPlan::Refuse(PopupRefusal::Blocked)
            };
        }
        let word = match plan {
            PopupPlan::InPlace | PopupPlan::Popup => "page",
            PopupPlan::Refuse(r) => r.word(),
        };
        let note = WebNote::new(NoteKind::Popup, &uri, &from)
            .detail(word)
            .user(user);
        events.send(|tab| WebEvent::Note { tab, note });
        // SAFETY: `args` is live for the whole callback.
        let _ = unsafe { args.SetHandled(true) };
        let route = window_route(plan, blob);
        // A tab opened behind is a link's own page: the page that asked does not wait for its view.
        let ask = asks
            .as_ref()
            .filter(|_| route == WindowRoute::NewTab && !behind)
            .and_then(|a| a.hold(&args));
        let blank = uri.trim().is_empty() || uri.trim().eq_ignore_ascii_case("about:blank");
        let link = !(features || blank || blob) && from_main_frame(&args);
        match route {
            // A blank window is for the page that asked to write into or to send somewhere: without its link to
            // the page it shows nothing, ever.
            WindowRoute::NewTab if blank && ask.is_none() => {}
            WindowRoute::NewTab => events.send(|tab| WebEvent::NewTab {
                tab,
                url: if blank { "about:blank".into() } else { uri },
                behind,
                link,
                ask,
            }),
            WindowRoute::InPlace => {
                let u = wide(&uri);
                // SAFETY: `w` is live; `u` is NUL-terminated and outlives the call.
                let _ = unsafe { w.Navigate(PCWSTR(u.as_ptr())) };
            }
            WindowRoute::Refused => events.send(|tab| WebEvent::Refused { tab, url: uri }),
            WindowRoute::Nothing => {}
        }
        Ok(())
    }));
    let mut token = 0i64;
    // SAFETY: `webview` and the handler are live COM objects; `token` is a valid out value.
    let _ = unsafe { webview.add_NewWindowRequested(&h, &mut token) };
}

/// The script ids of the pinned tabs' link scripts, by tab.
type LinkGlance = Rc<RefCell<HashMap<String, Option<String>>>>;

/// Has the engine run `js` at the start of every document of the view; `then` gets the script's id.
pub(crate) fn add_document_script(
    webview: &ICoreWebView2,
    js: &str,
    then: impl FnOnce(String) + 'static,
) {
    let h =
        AddScriptToExecuteOnDocumentCreatedCompletedHandler::create(Box::new(move |err, id| {
            match err {
                Ok(()) => then(id),
                Err(e) => log::warn!("a page script could not be added: {}", e.message()),
            }
            Ok(())
        }));
    let js = wide(js);
    // SAFETY: a live view and handler; `js` is NUL-terminated and outlives the call.
    if let Err(e) = unsafe { webview.AddScriptToExecuteOnDocumentCreated(PCWSTR(js.as_ptr()), &h) }
    {
        log::warn!("a page script could not be added: {}", e.message());
    }
}

fn remove_document_script(webview: &ICoreWebView2, id: &str) {
    let id = wide(id);
    // SAFETY: a live view; `id` is NUL-terminated and outlives the call.
    let _ = unsafe { webview.RemoveScriptToExecuteOnDocumentCreated(PCWSTR(id.as_ptr())) };
}

/// Runs `js` in the document on show; nothing waits for it.
fn run_in_page(webview: &ICoreWebView2, js: &str) {
    let _ = evaluate(webview, js, |_| ());
}

/// Runs `js` in the page's main frame without a user gesture (`ExecuteScript` counts as a click of the person). The
/// answer is the value as JSON, as `ExecuteScript` gives it.
fn evaluate(
    webview: &ICoreWebView2,
    js: &str,
    done: impl FnOnce(Result<String, String>) + 'static,
) -> windows::core::Result<()> {
    let params = crate::scripts::evaluate_params(js);
    devtools(webview, "Runtime.evaluate", &params, |r| {
        done(r.map(|json| crate::scripts::evaluated(&json)));
    })
}

/// Calls a DevTools method of the view; `done` gets the answer.
fn devtools(
    webview: &ICoreWebView2,
    method: &str,
    params: &str,
    done: impl FnOnce(Result<String, String>) + 'static,
) -> windows::core::Result<()> {
    let h = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |err, json| {
        done(match err {
            Ok(()) => Ok(json),
            Err(e) if json.is_empty() => Err(e.message()),
            Err(e) => Err(format!("{} {json}", e.message())),
        });
        Ok(())
    }));
    let (m, p) = (wide(method), wide(params));
    // SAFETY: a live view and handler; both strings are NUL-terminated and outlive the call.
    unsafe { webview.CallDevToolsProtocolMethod(PCWSTR(m.as_ptr()), PCWSTR(p.as_ptr()), &h) }
}

fn add_pinned_script(webview: &ICoreWebView2, tab: &str, wanted: &LinkGlance) {
    let (view, tab, wanted) = (webview.clone(), tab.to_string(), Rc::clone(wanted));
    add_document_script(webview, &crate::glance::pinned_script(), move |id| {
        match wanted.borrow_mut().get_mut(&tab) {
            Some(slot) => *slot = Some(id),
            // Unpinned while the engine was at it.
            None => remove_document_script(&view, &id),
        }
    });
}

/// The context menu of a web link gets "Open link in popup".
fn offer_glance(webview: &ICoreWebView2, env: &ICoreWebView2Environment, events: ViewSink) {
    let (Ok(w11), Ok(env9)) = (
        webview.cast::<ICoreWebView2_11>(),
        env.cast::<ICoreWebView2Environment9>(),
    ) else {
        return;
    };
    let h = ContextMenuRequestedEventHandler::create(Box::new(move |_w, args| {
        let Some(args) = args else { return Ok(()) };
        // SAFETY: `args` is the live argument of this callback, and what it hands out is live with it.
        unsafe {
            let target = args.ContextMenuTarget()?;
            if !get_bool(|b| target.HasLinkUri(b)) {
                return Ok(());
            }
            let uri = get_string(|p| target.LinkUri(p));
            if !crate::glance::is_web(&uri) {
                return Ok(());
            }
            let label = wide("Open link in popup");
            let item = env9.CreateContextMenuItem(
                PCWSTR(label.as_ptr()),
                None,
                COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_COMMAND,
            )?;
            let events = events.clone();
            let picked = CustomItemSelectedEventHandler::create(Box::new(move |_item, _a| {
                let url = uri.clone();
                events.send(|tab| WebEvent::Glance {
                    tab,
                    url,
                    asked: true,
                });
                Ok(())
            }));
            let mut token = 0i64;
            item.add_CustomItemSelected(&picked, &mut token)?;
            let items = args.MenuItems()?;
            let mut count = 0u32;
            items.Count(&mut count)?;
            items.InsertValueAtIndex(count.min(1), &item)?;
        }
        Ok(())
    }));
    let mut token = 0i64;
    // SAFETY: `w11` and the handler are live COM objects; `token` is a valid out value.
    let _ = unsafe { w11.add_ContextMenuRequested(&h, &mut token) };
}

/// Where a page's request for a window goes, once [`popup_plan`] decided it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WindowRoute {
    /// A tab of its own beside the page.
    NewTab,
    /// The page that asked goes there itself: a `blob:` it made. A new tab could not open it (a new view's
    /// first navigation has no page to own the blob, so the navigation wall would cancel it).
    InPlace,
    /// A navigation that may not open here: said to the window.
    Refused,
    Nothing,
}

/// The navigation goes back or forward in the tab's own history. False on a Runtime that cannot say it.
fn in_history(args: &ICoreWebView2NavigationStartingEventArgs) -> bool {
    let mut kind = COREWEBVIEW2_NAVIGATION_KIND_NEW_DOCUMENT;
    args.cast::<ICoreWebView2NavigationStartingEventArgs3>()
        // SAFETY: `a3` is the live event argument; `kind` is a valid out value.
        .and_then(|a3| unsafe { a3.NavigationKind(&mut kind) })
        .is_ok()
        && kind == COREWEBVIEW2_NAVIGATION_KIND_BACK_OR_FORWARD
}

/// The route of a request: `own_blob` is a `blob:` of the asking page's own origin.
fn window_route(plan: PopupPlan, own_blob: bool) -> WindowRoute {
    match plan {
        PopupPlan::InPlace | PopupPlan::Popup => {
            if own_blob {
                WindowRoute::InPlace
            } else {
                WindowRoute::NewTab
            }
        }
        PopupPlan::Refuse(PopupRefusal::Scheme) => WindowRoute::Refused,
        PopupPlan::Refuse(_) => WindowRoute::Nothing,
    }
}

/// The page's icon, read as PNG each time it changes: first the engine's own 16 px one, then the icon's file drawn
/// large ([`crate::favicon`]). A runtime too old to say it (no `ICoreWebView2_15`) leaves every tab with the app's
/// own icon.
fn read_favicons(webview: &ICoreWebView2, events: ViewSink) {
    let Ok(w15) = webview.cast::<ICoreWebView2_15>() else {
        return;
    };
    // Which change of the icon is the newest: a read of an older one says nothing.
    let newest = Rc::new(std::cell::Cell::new(0u64));
    let drawn = Rc::new(std::cell::RefCell::new(crate::favicon::Drawn::default()));
    let h = FaviconChangedEventHandler::create(Box::new(move |w, _args| {
        let Some(webview) = w else {
            return Ok(());
        };
        let Ok(w15) = webview.cast::<ICoreWebView2_15>() else {
            return Ok(());
        };
        // The address now, before the icon is read: the read ends later, maybe after the next navigation.
        // SAFETY: `w15` is the live sender of this callback.
        let url = get_string(|p| unsafe { w15.Source(p) });
        // SAFETY: as above.
        let icon_url = get_string(|p| unsafe { w15.FaviconUri(p) });
        let turn = newest.get() + 1;
        newest.set(turn);
        // The same icon as the last one drawn (the next page of a site): its sharp one at once, no small one between.
        if let Some(png) = drawn.borrow().kept(&icon_url) {
            let png = Some(png);
            events.send(|tab| WebEvent::Favicon { tab, url, png });
            return Ok(());
        }
        let done_drawn = Rc::clone(&drawn);
        let done_events = events.clone();
        let done_url = url.clone();
        let done_newest = Rc::clone(&newest);
        let view = webview.clone();
        let done = GetFaviconCompletedHandler::create(Box::new(move |err, stream| {
            if done_newest.get() != turn {
                return Ok(());
            }
            let png = err
                .ok()
                .and(stream)
                .and_then(|s| read_stream(&s))
                .filter(|b| b.len() <= FAVICON_MAX);
            let found = png.is_some();
            let url = done_url.clone();
            done_events.send(|tab| WebEvent::Favicon { tab, url, png });
            if found && done_drawn.borrow_mut().may_draw(&done_url) {
                let (events, url) = (done_events.clone(), done_url.clone());
                let newest = Rc::clone(&done_newest);
                let drawn = Rc::clone(&done_drawn);
                let of = icon_url.clone();
                crate::favicon::sharp(&view, icon_url.clone(), move |png| {
                    drawn.borrow_mut().keep(of, &png);
                    if newest.get() == turn {
                        let png = Some(png);
                        events.send(|tab| WebEvent::Favicon { tab, url, png });
                    }
                });
            }
            Ok(())
        }));
        // SAFETY: `w15` and the handler are live COM objects.
        let r = unsafe { w15.GetFavicon(COREWEBVIEW2_FAVICON_IMAGE_FORMAT_PNG, &done) };
        if r.is_err() {
            events.send(|tab| WebEvent::Favicon {
                tab,
                url,
                png: None,
            });
        }
        Ok(())
    }));
    let mut token = 0i64;
    // SAFETY: `w15` and the handler are live COM objects; `token` is a valid out value.
    let _ = unsafe { w15.add_FaviconChanged(&h, &mut token) };
}

/// The largest page icon taken in (a page icon is a few kilobytes; a huge one is dropped).
const FAVICON_MAX: usize = 512 * 1024;

/// A server certificate error is noted for the diagnostics log: the error's name and the site only. The handler
/// reads `ErrorStatus` and `RequestUri` and never calls `SetAction`, so the browser does what it always did (its
/// own error page). An older Runtime without `ICoreWebView2_14` notes nothing.
fn log_cert_errors(webview: &ICoreWebView2, sink: ViewSink) {
    let Ok(w14) = webview.cast::<ICoreWebView2_14>() else {
        return;
    };
    let h = ServerCertificateErrorDetectedEventHandler::create(Box::new(move |w, args| {
        let Some(args) = args else { return Ok(()) };
        let mut st = COREWEBVIEW2_WEB_ERROR_STATUS(-1);
        // SAFETY: `args` and `w` are the live arguments of this callback.
        let (uri, from) = unsafe {
            let _ = args.ErrorStatus(&mut st);
            let from = w.map(|w| get_string(|p| w.Source(p))).unwrap_or_default();
            (get_string(|p| args.RequestUri(p)), from)
        };
        let note = WebNote::new(NoteKind::Cert, &uri, &from).detail(web_error_name(st.0));
        sink.send(|tab| WebEvent::Note { tab, note });
        Ok(())
    }));
    let mut token = 0i64;
    // SAFETY: `w14` and the handler are live COM objects; `token` is a valid out value.
    let _ = unsafe { w14.add_ServerCertificateErrorDetected(&h, &mut token) };
}

/// The note of an app link (a mailto: or custom scheme) the browser was stopped from opening: `why: app-link`,
/// sites only.
fn app_link_refused(uri: &str, from: &str) -> WebNote {
    WebNote::new(NoteKind::NavRefused, uri, from).detail("app-link")
}

/// One view's app links: where they are told and the last one told, so a link the browser says twice within a
/// second (its navigation, then its launch) is asked about once.
#[derive(Clone)]
struct AppLinks {
    sink: ViewSink,
    seen: Rc<RefCell<AppLinkDedupe>>,
    start: std::time::Instant,
}

impl AppLinks {
    fn new(sink: ViewSink) -> Self {
        Self {
            sink,
            seen: Rc::default(),
            start: std::time::Instant::now(),
        }
    }

    /// The page at `from` went to `uri`, which the browser was stopped from opening. True when it is a link to an app
    /// (`external_scheme` offers it): the window is told once (`WebEvent::AppLink`) and the log notes `why: app-link`;
    /// the caller says nothing more. False for anything else, which the caller refuses as before.
    fn offer(&self, uri: &str, from: &str) -> bool {
        let ExternalScheme::Offer(scheme) = external_scheme(uri) else {
            return false;
        };
        let now = u64::try_from(self.start.elapsed().as_millis()).unwrap_or(u64::MAX);
        let fresh = self
            .seen
            .try_borrow_mut()
            .is_ok_and(|mut d| d.fresh(uri, now));
        if fresh {
            let note = app_link_refused(uri, from);
            self.sink.send(|tab| WebEvent::Note { tab, note });
            let site = if from.is_empty() {
                String::new()
            } else {
                site_of(from)
            };
            self.sink.send(|tab| WebEvent::AppLink {
                tab,
                uri: uri.to_string(),
                scheme,
                site,
            });
        }
        true
    }
}

/// The backstop for app links: the browser never launches a program itself. `LaunchingExternalUriScheme` fires
/// for a scheme Windows has a handler for after the person's click, when no navigation was there to stop first (a
/// link in a frame); it is always cancelled, and an app link is asked about as the navigation's is (the same
/// memory, so one link is one question). Anything else is refused and noted. A Runtime without
/// `ICoreWebView2_18` has no launch event: the navigation handler is then the only path.
fn ask_external_uris(webview: &ICoreWebView2, links: AppLinks) {
    let Ok(w18) = webview.cast::<ICoreWebView2_18>() else {
        log::info!(
            "this WebView2 Runtime has no launch event; app links are asked about from navigations only"
        );
        return;
    };
    let h = LaunchingExternalUriSchemeEventHandler::create(Box::new(move |w, args| {
        if let Some(args) = args {
            // SAFETY: `args` and `w` are the live arguments of this callback.
            let (uri, from) = unsafe {
                let _ = args.SetCancel(true);
                (
                    get_string(|p| args.Uri(p)),
                    w.map(|w| get_string(|p| w.Source(p))).unwrap_or_default(),
                )
            };
            if !links.offer(&uri, &from) {
                let note = WebNote::new(NoteKind::NavRefused, &uri, &from).detail("scheme");
                links.sink.send(|tab| WebEvent::Note { tab, note });
                links.sink.send(|tab| WebEvent::Refused { tab, url: uri });
            }
        }
        Ok(())
    }));
    let mut t = 0i64;
    // SAFETY: the view and the handler are live COM objects; `t` is a valid out value.
    if let Err(e) = unsafe { w18.add_LaunchingExternalUriScheme(&h, &mut t) } {
        log::warn!("the launch backstop: {}", e.message());
    }
}

impl Drop for WebHost {
    fn drop(&mut self) {
        // A download still waiting for a yes is never saved by the host going away, and one under way ends.
        self.cancel_downloads(None);
        self.cancel_permissions(None);
        self.cancel_running();
    }
}

impl WebBackend for WebHost {
    fn open_view(&mut self, slot: &Slot, url: &str, bounds: PhysRect, visible: bool) {
        let _span = diag::span("engine-open");
        self.put_view(slot, url, bounds, visible);
    }

    fn navigate(&mut self, tab: &str, url: &str) {
        self.go_to(&Slot::page(tab), url);
    }

    fn go(&mut self, tab: &str, nav: Nav) {
        let _span = diag::span("engine-go");
        // A view still waiting to go to its first address goes there now, so a stop or a reload has a load to act on.
        if let Some(v) = self.state.views.get(&Slot::page(tab))
            && let (Some(l), Some(first)) = (&v.live, &v.first)
        {
            send_first(&l.webview, first);
        }
        if let Some(l) = self.awake(&Slot::page(tab)) {
            // SAFETY: `webview` is a live COM object.
            let _ = unsafe {
                match nav {
                    Nav::Back => l.webview.GoBack(),
                    Nav::Forward => l.webview.GoForward(),
                    Nav::Reload => l.webview.Reload(),
                    Nav::Stop => l.webview.Stop(),
                }
            };
        }
    }

    fn set_view_bounds(&mut self, slot: &Slot, bounds: PhysRect) {
        let _span = diag::span("engine-bounds");
        // A view's own window is looked for while it is still at its old box.
        let _ = self.own_window(slot);
        if let Some(v) = self.state.views.get_mut(slot) {
            v.bounds = bounds;
        }
        let at = self.state.views.get(slot).map_or(bounds, |v| v.place().0);
        if let Some(l) = self.live(slot) {
            // SAFETY: `controller` is a live COM object.
            let _ = unsafe { l.controller.SetBounds(to_rect(at)) };
        }
        self.apply_corners(slot);
        self.raise_overlays();
    }

    fn parent_moved(&mut self) {
        for v in self.state.views.values() {
            if let Some(l) = &v.live {
                // SAFETY: `controller` is a live COM object.
                let _ = unsafe { l.controller.NotifyParentWindowPositionChanged() };
            }
        }
    }

    fn set_parent(&mut self, parent: isize) {
        self.parent = HWND(parent as *mut std::ffi::c_void);
    }

    fn move_view(&mut self, slot: &Slot, parent: isize) -> bool {
        let parent = HWND(parent as *mut std::ffi::c_void);
        let Some(v) = self.state.views.get_mut(slot) else {
            return true;
        };
        if v.parent == parent {
            return true;
        }
        let Some(live) = v.live.clone() else {
            v.parent = parent;
            v.moved = v.creating;
            if v.creating {
                v.before = Self::child_window_handles(parent)
                    .into_iter()
                    .map(|(h, _, _)| h)
                    .collect();
            }
            return true;
        };
        // A window not found yet is told apart from the new parent's children as they are before the move.
        if v.window.is_none() {
            v.before = Self::child_window_handles(parent)
                .into_iter()
                .map(|(h, _, _)| h)
                .collect();
        }
        // SAFETY: `controller` is a live COM object; `parent` is one of the app's live windows.
        let moved = match unsafe { live.controller.SetParentWindow(parent) } {
            Ok(()) => {
                v.parent = parent;
                true
            }
            Err(e) => {
                log::warn!("a view could not be moved: {}", e.message());
                false
            }
        };
        self.raise_overlays();
        moved
    }

    fn set_view_visible(&mut self, slot: &Slot, visible: bool) {
        let _span = diag::span("engine-visible");
        log::debug!(
            target: diag::TARGET,
            "view tab={} {} visible={visible} live={}",
            slot.owner,
            slot.kind.name(),
            self.live(slot).is_some()
        );
        if let Some(v) = self.state.views.get_mut(slot) {
            v.visible = visible;
        }
        self.put_in_place(slot);
        // One that an agent opened behind went live beside the window: its own window may not be known yet.
        if visible
            && self
                .state
                .views
                .get(slot)
                .is_some_and(|v| v.window.is_none())
        {
            self.apply_corners(slot);
        }
        self.raise_overlays();
        self.watch_workers(slot);
    }

    fn set_page_look(&mut self, look: PageLook) {
        self.look.set(look);
        for l in self.state.views.values().filter_map(|v| v.live.as_ref()) {
            apply_look(look, &l.controller, &l.webview);
        }
    }

    fn set_working(&mut self, tab: &str, on: bool) {
        let slot = Slot::page(tab);
        let Some(v) = self.state.views.get_mut(&slot) else {
            return;
        };
        if std::mem::replace(&mut v.working, on) != on {
            self.put_in_place(&slot);
        }
    }

    fn set_background(&mut self, tab: &str, background: bool) {
        let _span = diag::span("engine-memory");
        let slot = Slot::page(tab);
        if let Some(v) = self.state.views.get_mut(&slot) {
            v.background = background;
        }
        // A page behind the front one may give memory back; the front one gets the normal target again. A view
        // still being made takes it as it goes live.
        if self.low_memory_hidden
            && let Some(l) = self.live(&slot)
        {
            set_memory_low(&l.webview, background);
        }
    }

    fn set_link_glance(&mut self, tab: &str, on: bool) {
        let slot = Slot::page(tab);
        if on {
            if self.link_glance.borrow().contains_key(tab) {
                return;
            }
            self.link_glance.borrow_mut().insert(tab.to_string(), None);
            if let Some(l) = self.live(&slot) {
                add_pinned_script(&l.webview, tab, &self.link_glance);
                // The document on show gets it too.
                run_in_page(&l.webview, &crate::glance::pinned_script());
            }
        } else {
            let had = self.link_glance.borrow_mut().remove(tab);
            if let (Some(id), Some(l)) = (had, self.live(&slot)) {
                if let Some(id) = id {
                    remove_document_script(&l.webview, &id);
                }
                // The document on show has the script still: its clicks are the page's again.
                run_in_page(&l.webview, crate::glance::PINNED_OFF);
            }
        }
    }

    fn set_muted(&mut self, tab: &str, muted: bool) {
        let slot = Slot::page(tab);
        if let Some(v) = self.state.views.get_mut(&slot) {
            v.muted = muted;
        }
        if let Some(l) = self.live(&slot) {
            set_view_muted(&l.webview, muted);
        }
    }

    fn suspend(&mut self, tab: &str) {
        let _span = diag::span("engine-suspend");
        let answer = |sink: &Sink, ok: bool| {
            sink(WebEvent::Suspended {
                tab: tab.to_string(),
                ok,
            })
        };
        let slot = Slot::page(tab);
        let hidden = self.state.views.get(&slot).is_some_and(|v| !v.visible);
        let w3 = self
            .live(&slot)
            .and_then(|l| l.webview.cast::<ICoreWebView2_3>().ok());
        let (Some(w3), true) = (w3, hidden) else {
            answer(&self.sink, false);
            return;
        };
        let (sink, name) = (Arc::clone(&self.sink), tab.to_string());
        let h = TrySuspendCompletedHandler::create(Box::new(move |err, done| {
            sink(WebEvent::Suspended {
                tab: name.clone(),
                ok: err.is_ok() && done,
            });
            Ok(())
        }));
        // SAFETY: `w3` and the handler are live COM objects.
        if unsafe { w3.TrySuspend(&h) }.is_err() {
            answer(&self.sink, false);
        }
    }

    fn resume(&mut self, tab: &str) {
        let _ = self.awake(&Slot::page(tab));
    }

    fn capture_still(&mut self, tab: &str, token: u64) {
        self.capture(
            &Slot::page(tab),
            token,
            COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG,
        );
    }

    fn capture_picture(&mut self, tab: &str, token: u64) {
        self.capture(
            &Slot::page(tab),
            token,
            COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_JPEG,
        );
    }

    fn open_panel(&mut self, slot: &Slot, html: &str, bounds: PhysRect, visible: bool) {
        if self.state.views.contains_key(slot) {
            self.set_view_bounds(slot, bounds);
            self.set_view_visible(slot, visible);
        } else {
            // Kept as the view's address until it is live: `go_live` shows it.
            self.put_view(slot, html, bounds, visible);
        }
    }

    fn tell_panel(&mut self, slot: &Slot, json: &str) {
        if let Some(l) = self.live(slot) {
            crate::panel::tell(&l.webview, json);
        }
    }

    fn capture_panel(&mut self, slot: &Slot, token: u64) {
        self.capture(slot, token, COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG);
    }

    fn focus(&mut self, tab: &str) {
        self.focus_view(&Slot::page(tab));
    }

    fn focus_view(&mut self, slot: &Slot) {
        let _span = diag::span("engine-focus");
        if let Some(l) = self.live(slot) {
            // SAFETY: `controller` is a live COM object.
            let _ = unsafe {
                l.controller
                    .MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC)
            };
        }
    }

    fn close_view(&mut self, slot: &Slot) {
        let _span = diag::span("engine-close");
        self.drop_view(slot);
        // The browser goes with its last view (a later open makes it again).
        self.drop_idle_env();
    }

    fn close_all(&mut self) {
        self.cancel_downloads(None);
        self.cancel_permissions(None);
        self.cancel_running();
        self.finds.clear();
        for (_, view) in self.state.views.drain() {
            if let Some(l) = view.live {
                l.shut();
            }
        }
        self.inbox.borrow_mut().clear();
        self.state.env = None;
    }

    fn answer_permission(&mut self, id: u64, allow: bool) {
        self.finish_permission(id, allow);
    }

    fn answer_window(&mut self, ask: u64, tab: Option<&str>) {
        // One that is not taken over by a view is dropped, which answers the page.
        let ask = self.window_asks.take(ask);
        if let Some(v) = tab.and_then(|t| self.state.views.get_mut(&Slot::page(t)))
            && v.live.is_none()
        {
            v.ask = ask;
        }
    }

    fn answer_extension_window(&mut self, ask: u64, tab: Option<&str>) {
        let ask = self.window_asks.take(ask);
        if let Some(v) = tab.and_then(|t| self.state.views.get_mut(&Slot::overlay(t)))
            && v.live.is_none()
        {
            v.ask = ask;
            if let Some(t) = tab {
                self.extension_windows.borrow_mut().insert(Slot::overlay(t));
            }
        }
    }

    fn answer_download(&mut self, id: u64, save_to: Option<PathBuf>) {
        self.finish_download(id, save_to);
    }

    fn download_control(&mut self, id: u64, control: DownloadControl) {
        // Out of the map first: a call into the engine may run a state callback that looks at it.
        let Some(op) = self.running.borrow().get(&id).cloned() else {
            return;
        };
        // SAFETY: a live download operation.
        let r = unsafe {
            match control {
                DownloadControl::Pause => op.Pause(),
                DownloadControl::Resume => op.Resume(),
                DownloadControl::Cancel => op.Cancel(),
            }
        };
        if let Err(e) = r {
            log::warn!("a download's {control:?}: {}", e.message());
        }
        // The engine may not raise a change for a pause or a resume: the state is told again now. One that ended
        // leaves the downloads under way, whether its change came or not.
        let event = progress_of(id, &op);
        let ended = matches!(&event, WebEvent::DownloadProgress { state, .. } if state.ended());
        if ended {
            self.running.borrow_mut().remove(&id);
        }
        (self.sink)(event);
        if ended {
            self.drop_idle_env();
        }
    }

    fn find(&mut self, tab: &str, ask: FindAsk) {
        let slot = Slot::page(tab);
        let _ = self.awake(&slot);
        // An error belongs to the find it was asked for: a new one's number, or the one under way.
        let seq = match &ask {
            FindAsk::Start { seq, .. } => *seq,
            _ => self.finds.get(&slot).map_or(0, |f| f.seq.get()),
        };
        let r = match ask {
            FindAsk::Start { text, seq } => self.start_find(&slot, &text, seq),
            FindAsk::Next | FindAsk::Previous => self.find_of(&slot).and_then(|(f, _)| {
                // SAFETY: a live find object.
                unsafe {
                    if ask == FindAsk::Next {
                        f.FindNext()
                    } else {
                        f.FindPrevious()
                    }
                }
                .map_err(|e| e.message())
            }),
            FindAsk::Stop => {
                if let Some(f) = self.finds.get(&slot) {
                    // SAFETY: a live find object.
                    let _ = unsafe { f.find.Stop() };
                }
                Ok(())
            }
        };
        if let Err(why) = r {
            (self.sink)(WebEvent::Found {
                tab: tab.to_string(),
                seq,
                result: Err(why),
            });
        }
    }

    fn runtime_checked(&mut self, result: Result<String, String>) {
        if !matches!(self.state.env, Some(Env::Checking)) {
            return;
        }
        self.state.env = None;
        let slots = self.slots();
        if slots.is_empty() {
            // Everyone left while the question was out.
            return;
        }
        match result {
            Err(why) => {
                for s in slots {
                    self.fail(&s, &why, true);
                }
            }
            Ok(version) => {
                log::info!("WebView2 runtime {version}");
                // No shell's start may let the browser process out of the app's job (review of PR 19, 1).
                self.state.engine_gate = Some(fb_win::job::engine_starting());
                match self.start_env() {
                    Ok(()) => self.state.env = Some(Env::Creating),
                    Err(why) => {
                        self.state.engine_gate = None;
                        for s in slots {
                            self.fail(&s, &why, false);
                        }
                    }
                }
            }
        }
    }

    fn pump(&mut self) {
        loop {
            let next = self.inbox.borrow_mut().pop_front();
            let Some(item) = next else { break };
            match item {
                Inbound::BrowserExited => {
                    // Every page is gone and the environment with them: close what is left, drop it (the next
                    // open makes a fresh one) and tell each view's owner.
                    let slots = self.slots();
                    for s in &slots {
                        self.drop_view(s);
                    }
                    // The downloads under way died with the browser: they are told so, never asked again.
                    self.end_running(DownloadState::Failed("crashed"));
                    self.state.env = None;
                    for s in slots {
                        ViewSink::new(&self.sink, &s).send(|tab| WebEvent::Gone {
                            tab,
                            why: "the browser's process ended".to_string(),
                        });
                    }
                }
                Inbound::DownloadEnded => self.drop_idle_env(),
                Inbound::Env(Ok(env)) => {
                    let slots = self.slots();
                    if slots.is_empty() {
                        // Everyone left while it was being made.
                        self.state.env = None;
                        continue;
                    }
                    self.state.env = Some(Env::Ready(env));
                    for s in slots {
                        self.start_controller(&s);
                    }
                }
                Inbound::Env(Err(why)) => {
                    self.state.env = None;
                    for s in self.slots() {
                        self.fail(&s, &why, false);
                    }
                }
                Inbound::Controller {
                    slot,
                    generation,
                    result,
                    answered,
                } => match result {
                    Ok(c) => {
                        let asked = (self.state.views.get(&slot))
                            .filter(|v| v.generation == generation)
                            .and_then(|v| v.asked);
                        if let Some(asked) = asked
                            && slot.is_page()
                        {
                            diag::part(&slot.owner, "view_engine", answered - asked);
                            diag::part(&slot.owner, "view_queued", answered.elapsed());
                        }
                        let started = Instant::now();
                        self.adopt(&slot, generation, c);
                        if slot.is_page() {
                            diag::part(&slot.owner, "view_setup", started.elapsed());
                        }
                    }
                    Err(why) => {
                        let mine = self
                            .state
                            .views
                            .get(&slot)
                            .is_some_and(|v| v.generation == generation);
                        if mine {
                            self.fail(&slot, &why, false);
                        }
                    }
                },
            }
        }
        self.settle_engine_gate();
    }

    fn controllers(&self) -> usize {
        self.state.views.len()
    }

    fn set_key_filter(&mut self, filter: KeyFilter) {
        *self.filter.borrow_mut() = Some(filter);
    }

    fn set_request_filter(&mut self, filter: Option<RequestFilter>) {
        let on = filter.is_some();
        let was = std::mem::replace(&mut *self.requests.borrow_mut(), filter).is_some();
        if was == on {
            return;
        }
        // The live page views too; one still being made reads the cell when it comes.
        for (slot, view) in &self.state.views {
            if slot.is_page()
                && let Some(l) = &view.live
            {
                watch_requests(&l.webview, on);
            }
        }
    }

    fn set_page_scripts(&mut self, scripts: Option<PageScripts>) {
        *self.page_scripts.borrow_mut() = scripts;
    }

    fn set_page_bridge(&mut self, bridge: Option<PageBridge>) {
        *self.bridge.borrow_mut() = bridge;
    }

    fn set_local_watch(&mut self, on: bool) {
        self.local_watch = on;
    }

    fn map_site(&mut self, host: &str, folder: Option<&Path>) {
        let old = self.site.borrow().clone();
        // Views that are open now: the old mapping goes, the new one comes.
        let slots: Vec<Slot> = self
            .state
            .views
            .keys()
            .filter(|s| s.is_page())
            .cloned()
            .collect();
        for slot in slots {
            if let Some(l) = self.live(&slot) {
                if let Some((h, _)) = &old {
                    map_virtual_host(&l.webview, h, None);
                }
                if let Some(f) = folder {
                    map_virtual_host(&l.webview, host, Some(f));
                }
            }
        }
        *self.site.borrow_mut() = folder.map(|f| (host.to_string(), f.to_path_buf()));
    }

    fn bridge_reply(&mut self, tab: &str, context: i64, js: &str) {
        if let Some(l) = self.awake(&Slot::page(tab)) {
            crate::bridge::reply(&l.webview, context, js);
        }
    }

    fn cdp(&mut self, tab: &str, id: u64, method: &str, params: &str) {
        self.cdp_then(tab, id, (method, params), || ());
    }

    fn cdp_click(&mut self, tab: &str, id: u64, method: &str, params: &str) {
        // Presses from before do not count.
        pressed_since();
        self.lent.lend(tab);
        let (lent, name) = (self.lent.clone(), tab.to_string());
        self.cdp_then(tab, id, (method, params), move || {
            lent.answered(&name, Instant::now());
        });
    }

    fn set_view_zoom(&mut self, slot: &Slot, factor: f64) {
        // Kept for a view not live yet: it takes it as it goes live (an overlay before its first navigation).
        if let Some(v) = self.state.views.get_mut(slot) {
            v.zoom = factor;
            if let Some(z) = &v.page_zoom {
                z.put(factor);
                return;
            }
        }
        if let Some(l) = self.live(slot) {
            // SAFETY: `controller` is a live COM object.
            let _ = unsafe { l.controller.SetZoomFactor(factor) };
        }
    }

    fn set_zoom_rule(&mut self, rule: ZoomRule) {
        *self.zoom_rule.borrow_mut() = Some(rule);
    }

    fn set_view_corners(&mut self, slot: &Slot, radius: f64) {
        if let Some(v) = self.state.views.get_mut(slot) {
            v.corners = radius;
        }
        self.apply_corners(slot);
    }

    fn view_region(&self, slot: &Slot) -> Option<[i32; 4]> {
        let v = self.state.views.get(slot)?;
        v.live.as_ref()?;
        let hwnd = v.window?;
        let mut b = windows_sys::Win32::Foundation::RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        // 0 is ERROR (no region) and 1 NULLREGION.
        // SAFETY: a plain query on the view's own window, live with its controller; `b` is a valid out value.
        let kind = unsafe { GetWindowRgnBox(hwnd.0, &raw mut b) };
        (kind > 1).then_some([b.left, b.top, b.right, b.bottom])
    }

    fn run_quiet_script(&mut self, tab: &str, id: u64, js: &str) {
        let Some(l) = self.awake(&Slot::page(tab)) else {
            (self.sink)(WebEvent::Script {
                id,
                result: Err("no web view".to_string()),
            });
            return;
        };
        let sink = Arc::clone(&self.sink);
        let r = evaluate(&l.webview, js, move |result| {
            sink(WebEvent::Script { id, result });
        });
        if let Err(e) = r {
            (self.sink)(WebEvent::Script {
                id,
                result: Err(e.message()),
            });
        }
    }

    fn run_view_script(&mut self, slot: &Slot, id: u64, js: &str) {
        let Some(l) = self.awake(slot) else {
            (self.sink)(WebEvent::Script {
                id,
                result: Err("no web view".to_string()),
            });
            return;
        };
        let sink = Arc::clone(&self.sink);
        let h = ExecuteScriptCompletedHandler::create(Box::new(move |err, json| {
            sink(WebEvent::Script {
                id,
                result: err.map(|()| json).map_err(|e| e.message()),
            });
            Ok(())
        }));
        let script = wide(js);
        // SAFETY: `webview` and the handler are live; `script` is NUL-terminated and outlives the call.
        let r = unsafe { l.webview.ExecuteScript(PCWSTR(script.as_ptr()), &h) };
        if let Err(e) = r {
            (self.sink)(WebEvent::Script {
                id,
                result: Err(e.message()),
            });
        }
    }

    fn add_extension(&mut self, folder: &std::path::Path) {
        let name = folder.to_string_lossy().into_owned();
        let fail = |sink: &Sink, why: String| {
            sink(WebEvent::Extension {
                folder: name.clone(),
                result: Err(why),
            })
        };
        let profile = match self.profile7() {
            Ok(p) => p,
            Err(why) => {
                fail(&self.sink, why);
                return;
            }
        };
        let (sink, held, ids) = (
            Arc::clone(&self.sink),
            name.clone(),
            Rc::clone(&self.extensions),
        );
        let h = ProfileAddBrowserExtensionCompletedHandler::create(Box::new(move |err, ext| {
            let result = match (err, ext) {
                (Ok(()), Some(ext)) => {
                    let ext = loaded_of(&ext);
                    if ext.enabled && !ext.id.is_empty() {
                        let mut ids = ids.borrow_mut();
                        if !ids.contains(&ext.id) {
                            ids.push(ext.id.clone());
                        }
                    }
                    Ok(ext)
                }
                (Ok(()), None) => Err("the engine gave no extension".to_string()),
                (Err(e), _) => Err(format!("{} ({:#010x})", e.message(), e.code().0)),
            };
            sink(WebEvent::Extension {
                folder: held.clone(),
                result,
            });
            Ok(())
        }));
        let path = wide(&name);
        // SAFETY: `profile` and the handler are live COM objects; `path` is NUL-terminated and outlives the
        // call.
        let r = unsafe { profile.AddBrowserExtension(PCWSTR(path.as_ptr()), &h) };
        if let Err(e) = r {
            fail(
                &self.sink,
                format!("{} ({:#010x})", e.message(), e.code().0),
            );
        }
    }

    fn list_extensions(&mut self) {
        let (sink, ids) = (Arc::clone(&self.sink), Rc::clone(&self.extensions));
        let r = self.with_extensions(move |list| {
            let list = list.map(|l| l.iter().map(loaded_of).collect::<Vec<_>>());
            if let Ok(l) = &list {
                *ids.borrow_mut() = l
                    .iter()
                    .filter(|e| e.enabled && !e.id.is_empty())
                    .map(|e| e.id.clone())
                    .collect();
            }
            sink(WebEvent::Extensions(list));
        });
        if let Err(why) = r {
            self.sink.as_ref()(WebEvent::Extensions(Err(why)));
        }
    }

    fn enable_extension(&mut self, id: &str, enabled: bool) {
        self.change_extension(id, ExtChange::Enabled(enabled));
    }

    fn remove_extension(&mut self, id: &str) {
        self.change_extension(id, ExtChange::Removed);
    }

    fn import_cookies(&mut self, id: u64, cookies: Vec<ImportCookie>) {
        // `AddOrUpdateCookie` only sends a cookie on its way. The jar is read after it, so the answer comes once they
        // are in: an engine closed before that lost them all.
        let sink = self.sink.clone();
        let asked = self.add_cookies(&cookies).and_then(|mut done| {
            let manager = self.cookie_manager()?;
            let h = GetCookiesCompletedHandler::create(Box::new(move |err, list| {
                let result = err
                    .and_then(|()| lasting_cookies(list))
                    .map(|n| {
                        done.lasting = n;
                        std::mem::take(&mut done)
                    })
                    .map_err(|e| format!("the cookies could not be read back: {}", e.message()));
                sink(WebEvent::CookiesImported { id, result });
                Ok(())
            }));
            // SAFETY: a live COM object; a null address asks for every cookie.
            unsafe { manager.GetCookies(PCWSTR::null(), &h) }
                .map_err(|e| format!("the cookies could not be read back: {}", e.message()))
        });
        if let Err(why) = asked {
            (self.sink)(WebEvent::CookiesImported {
                id,
                result: Err(why),
            });
        }
    }

    fn site_cookies(&mut self, id: u64, hosts: &[String], remove: bool) {
        let sink = self.sink.clone();
        let hosts = hosts.to_vec();
        let fail = |e: windows::core::Error| format!("the site's cookies: {}", e.message());
        // One that is awake: a paused page may leave a DevTools call without an answer.
        let view = self.normal_views().find(|w| !is_suspended(w)).cloned();
        let asked = self.cookie_manager().and_then(|manager| {
            let held = manager.clone();
            read_cookies(&manager, move |list| {
                let found = list.and_then(|l| cookies_of(l, &hosts));
                let answer = |result: windows::core::Result<usize>| {
                    sink(WebEvent::SiteCookies {
                        id,
                        result: result.map_err(fail),
                    });
                };
                let cookies = match found {
                    Ok(c) if remove && !c.is_empty() => c,
                    other => return answer(other.map(|c| c.len())),
                };
                let had = cookies.len();
                for c in &cookies {
                    // SAFETY: live COM objects of this thread.
                    if let Err(e) = unsafe { held.DeleteCookie(c) } {
                        return answer(Err(e));
                    }
                }
                let again = Arc::clone(&sink);
                let reach = hosts.clone();
                let check = move || {
                    wait_gone(held, hosts, GONE_READS, move |left| {
                        let result = match left {
                            Ok(0) => Ok(had),
                            Ok(left) => Err(format!("{left} cookies stayed")),
                            Err(e) => Err(fail(e)),
                        };
                        again(WebEvent::SiteCookies { id, result });
                    });
                };
                match view {
                    Some(view) => delete_partitioned(&view, reach, check),
                    None => check(),
                }
            })
            .map_err(fail)
        });
        if let Err(why) = asked {
            (self.sink)(WebEvent::SiteCookies {
                id,
                result: Err(why),
            });
        }
    }

    fn clear_data(&mut self, tab: &str, id: u64, what: ClearWhat, range: Option<(f64, f64)>) {
        let kinds = [
            (
                what.history,
                COREWEBVIEW2_BROWSING_DATA_KINDS_BROWSING_HISTORY,
            ),
            (what.cookies, COREWEBVIEW2_BROWSING_DATA_KINDS_COOKIES),
            (what.cache, COREWEBVIEW2_BROWSING_DATA_KINDS_DISK_CACHE),
            (
                what.downloads,
                COREWEBVIEW2_BROWSING_DATA_KINDS_DOWNLOAD_HISTORY,
            ),
        ]
        .into_iter()
        .filter(|(on, _)| *on)
        .fold(0, |all, (_, k)| all | k.0);
        let sink = Arc::clone(&self.sink);
        let asked = self
            .live(&Slot::page(tab))
            .ok_or_else(|| "no web view yet".to_string())
            .and_then(|l| {
                l.webview
                    .cast::<ICoreWebView2_13>()
                    // SAFETY: `webview` is a live COM object.
                    .and_then(|w| unsafe { w.Profile() })
                    .and_then(|p| p.cast::<ICoreWebView2Profile2>())
                    .and_then(|p| {
                        let h = ClearBrowsingDataCompletedHandler::create(Box::new(move |r| {
                            let result = r.map_err(|e| format!("the engine: {}", e.message()));
                            sink(WebEvent::DataCleared { id, result });
                            Ok(())
                        }));
                        let kinds = COREWEBVIEW2_BROWSING_DATA_KINDS(kinds);
                        // SAFETY: `p` and the handler are live COM objects.
                        unsafe {
                            match range {
                                Some((from, to)) => {
                                    p.ClearBrowsingDataInTimeRange(kinds, from, to, &h)
                                }
                                None => p.ClearBrowsingData(kinds, &h),
                            }
                        }
                    })
                    .map_err(|e| format!("the engine cannot clear data: {}", e.message()))
            });
        if let Err(why) = asked {
            (self.sink)(WebEvent::DataCleared {
                id,
                result: Err(why),
            });
        }
    }

    fn probe_view(&self, slot: &Slot) -> Option<ControllerProbe> {
        let l = self.live(slot)?;
        let mut r = RECT::default();
        let mut pid = 0u32;
        // SAFETY: `controller` and `webview` are live COM objects; the out values are valid.
        let (visible, url, title, autofill) = unsafe {
            let _ = l.controller.Bounds(&mut r);
            let _ = l.webview.BrowserProcessId(&mut pid);
            (
                get_bool(|b| l.controller.IsVisible(b)),
                get_string(|p| l.webview.Source(p)),
                get_string(|p| l.webview.DocumentTitle(p)),
                autofill_on(&l.webview),
            )
        };
        let mut zoom = 1.0f64;
        // SAFETY: `controller` is live; `zoom` is a valid out value.
        let _ = unsafe { l.controller.ZoomFactor(&mut zoom) };
        let suspended = is_suspended(&l.webview);
        let muted = l.webview.cast::<ICoreWebView2_8>().ok().is_some_and(|w| {
            let mut on = BOOL(0);
            // SAFETY: `w` is live; `on` is a valid out value.
            unsafe { w.IsMuted(&mut on) }.is_ok() && on.as_bool()
        });
        let memory_low = l.webview.cast::<ICoreWebView2_19>().ok().is_some_and(|w| {
            let mut level = COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL;
            // SAFETY: `w` is live; `level` is a valid out value.
            unsafe { w.MemoryUsageTargetLevel(&mut level) }.is_ok()
                && level == COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW
        });
        Some(ControllerProbe {
            muted,
            bounds: from_rect(r),
            visible,
            child_windows: self.child_windows(),
            url,
            title,
            browser_pid: pid,
            autofill,
            suspended,
            memory_low,
            zoom_milli: (zoom * 1000.0).round().max(0.0) as u32,
            in_private: in_private(&l.controller).unwrap_or(false),
        })
    }
}

/// Runs its closure once the last holder let it go.
struct AtEnd<F: FnOnce()>(Option<F>);

impl<F: FnOnce()> Drop for AtEnd<F> {
    fn drop(&mut self) {
        if let Some(f) = self.0.take() {
            f();
        }
    }
}

/// Removes the partitioned cookies sent to `hosts` through DevTools: `DeleteCookie` does not match them, its cookie
/// has no partition. `then` runs once every removal was answered, or none could be asked for.
fn delete_partitioned(view: &ICoreWebView2, hosts: Vec<String>, then: impl FnOnce() + 'static) {
    let (page, end) = (view.clone(), Rc::new(AtEnd(Some(then))));
    let asked = devtools(view, "Storage.getCookies", "{}", move |r| {
        let answer = r.unwrap_or_else(|e| {
            log::warn!("the partitioned cookies could not be read: {e}");
            String::new()
        });
        for params in crate::site::partitioned_deletes(&answer, &hosts) {
            let end = Rc::clone(&end);
            let asked = devtools(&page, "Network.deleteCookies", &params, move |r| {
                if let Err(e) = r {
                    log::warn!("a partitioned cookie: {e}");
                }
                drop(end);
            });
            if let Err(e) = asked {
                log::warn!("a partitioned cookie: {}", e.message());
            }
        }
    });
    if let Err(e) = asked {
        log::warn!("the partitioned cookies: {}", e.message());
    }
}

/// How often the cookies are read again after a removal. `DeleteCookie` only sends it on its way, and the next read or
/// two may still see the cookie (seen on runtime 159); each read is a trip to the browser's process and back.
const GONE_READS: u32 = 40;

/// Reads until no cookie is sent to `hosts`, at most `reads` times: how many are left.
fn wait_gone(
    manager: ICoreWebView2CookieManager,
    hosts: Vec<String>,
    reads: u32,
    done: impl FnOnce(windows::core::Result<usize>) + 'static,
) {
    // The callback goes with the read when that fails at once, so it is kept here too.
    let done = Rc::new(Cell::new(Some(Box::new(done) as Box<dyn FnOnce(_)>)));
    let held = (manager.clone(), Rc::clone(&done));
    let asked = read_cookies(&manager, move |list| {
        let (manager, done) = held;
        let Some(done) = done.take() else { return };
        match list.and_then(|l| cookies_of(l, &hosts)) {
            Ok(left) if !left.is_empty() && reads > 1 => wait_gone(manager, hosts, reads - 1, done),
            other => done(other.map(|l| l.len())),
        }
    });
    if let Err(e) = asked
        && let Some(done) = done.take()
    {
        done(Err(e));
    }
}

/// Asks for every cookie of the profile. With an address instead of none the engine would leave out the cookies of
/// other paths.
fn read_cookies(
    manager: &ICoreWebView2CookieManager,
    done: impl FnOnce(windows::core::Result<Option<ICoreWebView2CookieList>>) + 'static,
) -> windows::core::Result<()> {
    let h = GetCookiesCompletedHandler::create(Box::new(move |err, list| {
        done(err.map(|()| list));
        Ok(())
    }));
    // SAFETY: live COM objects; a null address asks for every cookie.
    unsafe { manager.GetCookies(PCWSTR::null(), &h) }
}

/// The cookies of the list that are sent to one of `hosts`. Only their domains are read.
fn cookies_of(
    list: Option<ICoreWebView2CookieList>,
    hosts: &[String],
) -> windows::core::Result<Vec<ICoreWebView2Cookie>> {
    let Some(list) = list else {
        return Ok(Vec::new());
    };
    let (mut count, mut found) = (0u32, Vec::new());
    // SAFETY: live COM objects; `count` is a local that outlives the call.
    unsafe {
        list.Count(&mut count)?;
        for i in 0..count {
            let cookie = list.GetValueAtIndex(i)?;
            if crate::site::cookie_reaches(&get_string(|p| cookie.Domain(p)), hosts) {
                found.push(cookie);
            }
        }
    }
    Ok(found)
}

/// How many cookies of the list have an expiry.
fn lasting_cookies(list: Option<ICoreWebView2CookieList>) -> windows::core::Result<usize> {
    let Some(list) = list else {
        return Ok(0);
    };
    let (mut count, mut lasting) = (0u32, 0);
    // SAFETY: live COM objects; the out values are locals that outlive the calls.
    unsafe {
        list.Count(&mut count)?;
        for i in 0..count {
            let mut session = BOOL::default();
            list.GetValueAtIndex(i)?.IsSession(&mut session)?;
            lasting += usize::from(!session.as_bool());
        }
    }
    Ok(lasting)
}

/// One cookie into the profile: created with its name, value, host and path, then its flags and expiry. No expiry
/// is a session cookie (the cookie object's own default).
fn add_cookie(manager: &ICoreWebView2CookieManager, c: &ImportCookie) -> windows::core::Result<()> {
    let (name, value, host, path) = (wide(&c.name), wide(&c.value), wide(&c.host), wide(&c.path));
    // SAFETY: `manager` is live; the four strings are NUL-terminated and outlive the call.
    let cookie = unsafe {
        manager.CreateCookie(
            PCWSTR(name.as_ptr()),
            PCWSTR(value.as_ptr()),
            PCWSTR(host.as_ptr()),
            PCWSTR(path.as_ptr()),
        )?
    };
    let same_site = match c.same_site {
        CookieSameSite::None => COREWEBVIEW2_COOKIE_SAME_SITE_KIND_NONE,
        CookieSameSite::Strict => COREWEBVIEW2_COOKIE_SAME_SITE_KIND_STRICT,
        CookieSameSite::Lax | CookieSameSite::Unspecified => COREWEBVIEW2_COOKIE_SAME_SITE_KIND_LAX,
    };
    // SAFETY: `cookie` and `manager` are live COM objects owned here.
    unsafe {
        cookie.SetIsSecure(c.secure)?;
        cookie.SetIsHttpOnly(c.http_only)?;
        cookie.SetSameSite(same_site)?;
        if let Some(expires) = c.expires {
            cookie.SetExpires(expires)?;
        }
        manager.AddOrUpdateCookie(&cookie)
    }
}

/// Maps `host` to `folder` for the page (None: the mapping goes). Reads from another origin are denied. An older
/// Runtime without `ICoreWebView2_3` has no virtual hosts: the page then does not load and the window falls back.
fn map_virtual_host(webview: &ICoreWebView2, host: &str, folder: Option<&Path>) {
    let Ok(w3) = webview.cast::<ICoreWebView2_3>() else {
        return;
    };
    let name = wide(host);
    // SAFETY: a live COM object; the strings are NUL-terminated and outlive the call.
    let r = unsafe {
        match folder {
            Some(f) => {
                let path = wide(&f.to_string_lossy());
                w3.SetVirtualHostNameToFolderMapping(
                    PCWSTR(name.as_ptr()),
                    PCWSTR(path.as_ptr()),
                    COREWEBVIEW2_HOST_RESOURCE_ACCESS_KIND_DENY_CORS,
                )
            }
            None => w3.ClearVirtualHostNameToFolderMapping(PCWSTR(name.as_ptr())),
        }
    };
    if let Err(e) = r {
        log::warn!("the app's site: {}", e.message());
    }
}

/// The engine says the page is suspended (an older Runtime without `ICoreWebView2_3` never suspends).
fn is_suspended(webview: &ICoreWebView2) -> bool {
    webview
        .cast::<ICoreWebView2_3>()
        .ok()
        // SAFETY: a live COM object.
        .is_some_and(|w| get_bool(|b| unsafe { w.IsSuspended(b) }))
}

/// Wakes a suspended page (`Resume`); a page that is not suspended is left alone. True when it was suspended.
fn resume_if_suspended(webview: &ICoreWebView2) -> bool {
    if let Ok(w3) = webview.cast::<ICoreWebView2_3>()
        // SAFETY: a live COM object.
        && get_bool(|b| unsafe { w3.IsSuspended(b) })
    {
        // SAFETY: as above.
        let _ = unsafe { w3.Resume() };
        true
    } else {
        false
    }
}

/// Tells one view the preferred colour scheme (the profile's, so every view of it follows) and its default
/// background. An older Runtime without `ICoreWebView2Controller2` keeps the white one; a failure leaves the view as
/// it was (cosmetic).
fn apply_look(look: PageLook, controller: &ICoreWebView2Controller, webview: &ICoreWebView2) {
    let scheme = match look.scheme {
        ColorScheme::Light => COREWEBVIEW2_PREFERRED_COLOR_SCHEME_LIGHT,
        ColorScheme::Dark => COREWEBVIEW2_PREFERRED_COLOR_SCHEME_DARK,
    };
    // SAFETY: live COM objects.
    unsafe {
        if let Ok(p) = webview.cast::<ICoreWebView2_13>().and_then(|w| w.Profile()) {
            let _ = p.SetPreferredColorScheme(scheme);
        }
    }
    set_ground(look, controller, webview);
}

/// A page of the web with no background of its own lies on white, as in every browser: its text is black then too. The
/// look's ground is for views that show no such page yet, and for the app's own pages. The colour changes as a new
/// document comes, so a page that was not there before is never seen on the other one.
fn ground_by_page(
    controller: &ICoreWebView2Controller,
    webview: &ICoreWebView2,
    look: Rc<Cell<PageLook>>,
) {
    let mut token = 0i64;
    let controller = controller.clone();
    let h = ContentLoadingEventHandler::create(Box::new(move |w, _args| {
        if let Some(w) = w {
            set_ground(look.get(), &controller, &w);
        }
        Ok(())
    }));
    // SAFETY: the view and the handler are live COM objects; `token` is a valid out value.
    let _ = unsafe { webview.add_ContentLoading(&h, &mut token) };
}

fn set_ground(look: PageLook, controller: &ICoreWebView2Controller, webview: &ICoreWebView2) {
    // SAFETY: a live COM object.
    let at = get_string(|p| unsafe { webview.Source(p) });
    let [r, g, b] = look.ground_of(&at);
    if let Ok(c2) = controller.cast::<ICoreWebView2Controller2>() {
        // SAFETY: a live COM object; the colour is a plain value.
        let _ = unsafe {
            c2.SetDefaultBackgroundColor(COREWEBVIEW2_COLOR {
                A: 255,
                R: r,
                G: g,
                B: b,
            })
        };
    }
}

fn set_view_muted(webview: &ICoreWebView2, muted: bool) {
    if let Ok(w8) = webview.cast::<ICoreWebView2_8>()
        // SAFETY: a live view's own interface, on the UI thread that made it.
        && let Err(e) = unsafe { w8.SetIsMuted(muted) }
    {
        log::warn!("mute: {e}");
    }
}

/// Sets the page's memory target: Low for a page behind the front one, Normal for the front one. An older
/// Runtime without `ICoreWebView2_19` keeps its default.
fn set_memory_low(webview: &ICoreWebView2, low: bool) {
    if let Ok(w) = webview.cast::<ICoreWebView2_19>() {
        let level = if low {
            COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW
        } else {
            COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL
        };
        // SAFETY: a live COM object.
        let _ = unsafe { w.SetMemoryUsageTargetLevel(level) };
    }
}

/// The page offers to save passwords and fills them in, and fills in forms.
fn autofill_on(webview: &ICoreWebView2) -> bool {
    // SAFETY: `webview` is a live COM object; the getters take valid out values.
    unsafe {
        webview
            .Settings()
            .and_then(|s| s.cast::<ICoreWebView2Settings4>())
            .is_ok_and(|s4| {
                get_bool(|b| s4.IsPasswordAutosaveEnabled(b))
                    && get_bool(|b| s4.IsGeneralAutofillEnabled(b))
            })
    }
}

/// An extension as the engine describes it.
fn loaded_of(ext: &ICoreWebView2BrowserExtension) -> LoadedExtension {
    // SAFETY: `ext` is a live COM object; the getters take valid out values.
    unsafe {
        LoadedExtension {
            id: get_string(|p| ext.Id(p)),
            name: get_string(|p| ext.Name(p)),
            enabled: get_bool(|b| ext.IsEnabled(b)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// A host with no window and no browser, and what it tells the window.
    fn bare_host() -> (WebHost, Arc<Mutex<Vec<WebEvent>>>) {
        let told: Arc<Mutex<Vec<WebEvent>>> = Arc::default();
        let into = Arc::clone(&told);
        let host = WebHost::new(HostConfig {
            parent: 0,
            data_dir: PathBuf::from("unused"),
            download_dir: None,
            sink: Arc::new(move |e| into.lock().unwrap().push(e)),
            runtime: Arc::new(|| Err("no runtime in a unit test".to_string())),
            browser_args: String::new(),
            low_memory_hidden: true,
        });
        (host, told)
    }

    fn progress(e: &WebEvent) -> Option<(u64, DownloadState)> {
        match e {
            WebEvent::DownloadProgress { id, state, .. } => Some((*id, *state)),
            _ => None,
        }
    }

    fn pr(x: i32, y: i32, w: i32, h: i32) -> PhysRect {
        PhysRect { x, y, w, h }
    }

    #[test]
    fn an_overlay_finds_its_window_by_box_within_two_pixels() {
        let page = pr(0, 36, 800, 500);
        let popup = pr(600, 40, 300, 400);
        // Exact.
        assert_eq!(
            overlay_windows(&[popup], &[page, popup]),
            (vec![1], Vec::new())
        );
        // One pixel off (rounding): still its window; the nearest wins over a farther one.
        assert_eq!(
            overlay_windows(
                &[popup],
                &[page, pr(601, 40, 300, 401), pr(602, 40, 300, 400)]
            ),
            (vec![1], Vec::new())
        );
        // Too far, or none: missed, nothing raised.
        assert_eq!(
            overlay_windows(&[popup], &[page, pr(610, 40, 300, 400)]),
            (Vec::new(), vec![popup])
        );
        assert_eq!(overlay_windows(&[popup], &[]), (Vec::new(), vec![popup]));
        // Two overlays with the same box take two windows, never one twice.
        assert_eq!(
            overlay_windows(&[popup, popup], &[popup, popup]),
            (vec![0, 1], Vec::new())
        );
    }

    #[test]
    fn a_yes_to_a_download_let_go_before_it_came_ends_its_row() {
        let (mut host, told) = bare_host();
        host.answer_download(7, Some(PathBuf::from(r"C:\dl\a.bin")));
        // A no needs no word: the window made no row for it.
        host.answer_download(8, None);
        let told = told.lock().unwrap();
        let said: Vec<_> = told.iter().filter_map(progress).collect();
        assert_eq!(said, [(7, DownloadState::Cancelled)]);
    }

    #[test]
    fn the_downloads_under_way_are_all_told_they_ended_and_let_go() {
        let running: RefCell<HashMap<u64, ()>> =
            RefCell::new([(3, ()), (1, ()), (2, ())].into_iter().collect());
        let ended = drain_running(&running, DownloadState::Failed("crashed"));
        assert!(running.borrow().is_empty());
        let said: Vec<_> = ended.iter().filter_map(|(_, e)| progress(e)).collect();
        assert_eq!(
            said,
            [1, 2, 3].map(|id| (id, DownloadState::Failed("crashed")))
        );
        assert!(drain_running(&running, DownloadState::Cancelled).is_empty());
    }

    #[test]
    fn a_lost_browser_with_no_download_under_way_tells_no_download() {
        let (mut host, told) = bare_host();
        host.inbox.borrow_mut().push_back(Inbound::BrowserExited);
        host.pump();
        assert!(told.lock().unwrap().iter().all(|e| progress(e).is_none()));
    }

    #[test]
    fn the_engines_download_states_are_the_windows() {
        let none = COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_NONE;
        assert_eq!(
            download_state(COREWEBVIEW2_DOWNLOAD_STATE_IN_PROGRESS, none),
            DownloadState::Running
        );
        assert_eq!(
            download_state(COREWEBVIEW2_DOWNLOAD_STATE_COMPLETED, none),
            DownloadState::Done
        );
        let stopped = |r| download_state(COREWEBVIEW2_DOWNLOAD_STATE_INTERRUPTED, r);
        assert_eq!(
            stopped(COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_USER_PAUSED),
            DownloadState::Paused
        );
        assert_eq!(
            stopped(COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_USER_CANCELED),
            DownloadState::Cancelled
        );
        assert_eq!(
            stopped(COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_NETWORK_TIMEOUT),
            DownloadState::Failed("network")
        );
        assert_eq!(
            stopped(COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_FILE_NO_SPACE),
            DownloadState::Failed("disk-full")
        );
        assert_eq!(
            stopped(COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_SERVER_FORBIDDEN),
            DownloadState::Failed("server")
        );
        assert_eq!(
            stopped(COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_FILE_MALICIOUS),
            DownloadState::Failed("blocked")
        );
        assert_eq!(stopped(none), DownloadState::Failed("other"));
        assert!(stopped(none).ended() && !DownloadState::Paused.ended());
    }

    #[test]
    fn the_engines_find_counts_are_read_from_one() {
        let m = |count, active| FindMatches { count, active };
        assert_eq!(find_matches(3, 1), m(3, 1));
        assert_eq!(find_matches(3, 3), m(3, 3));
        assert_eq!(find_matches(0, -1), FindMatches::default());
        assert_eq!(find_matches(0, 0), FindMatches::default());
        // A count the engine got wrong never gives an active match past the last.
        assert_eq!(find_matches(2, 9), m(2, 2));
        assert_eq!(find_matches(-4, 1), FindMatches::default());
    }

    #[test]
    fn a_pages_own_blob_opens_in_place_and_other_pop_ups_as_tabs() {
        let blob = "blob:https://shop.example/5f2c";
        let from = "https://shop.example/receipt";
        // As take_new_windows decides it: the plan refuses the scheme, the own-blob rule lets a click open it.
        assert_eq!(
            popup_plan(blob, None, false, true, (0, 0)),
            PopupPlan::Refuse(PopupRefusal::Scheme)
        );
        assert!(own_blob(blob, from));
        assert_eq!(window_route(PopupPlan::InPlace, true), WindowRoute::InPlace);
        // Another site's blob stays refused.
        assert!(!own_blob(blob, "https://other.example/"));
        assert_eq!(
            window_route(PopupPlan::Refuse(PopupRefusal::Scheme), false),
            WindowRoute::Refused
        );
        assert_eq!(window_route(PopupPlan::InPlace, false), WindowRoute::NewTab);
        assert_eq!(window_route(PopupPlan::Popup, false), WindowRoute::NewTab);
        assert_eq!(
            window_route(PopupPlan::Refuse(PopupRefusal::Blocked), false),
            WindowRoute::Nothing
        );
    }

    #[test]
    fn a_rect_goes_to_win32_and_back_unchanged() {
        let r = PhysRect {
            x: -3,
            y: 4,
            w: 50,
            h: 60,
        };
        let w = to_rect(r);
        assert_eq!((w.left, w.top, w.right, w.bottom), (-3, 4, 47, 64));
        assert_eq!(from_rect(w), r);
    }

    #[test]
    fn an_app_link_note_keeps_the_sites_only() {
        let n = app_link_refused(
            "mailto:a@b.example?subject=secret",
            "https://shop.example/cart",
        );
        assert_eq!(n.word(), "app-link");
        assert_eq!(n.from(), "shop.example");
        assert!(!format!("{n:?}").contains("secret"));
    }

    #[test]
    fn wide_text_ends_with_one_nul() {
        assert_eq!(wide("ab"), vec![0x61, 0x62, 0]);
    }
}
