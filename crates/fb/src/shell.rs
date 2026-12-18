//! The app's logic, with no Slint and no COM: the page tabs (one engine view per tab), the address bar,
//! the keys, the tab menu over the page and the extension probe. It holds the engine behind [`WebBackend`]
//! (build rule 13), takes the engine's events in and keeps what the window shows; the glue in `main.rs`
//! reads it back ([`Shell::view`]) after each call. Unit tests drive it with the fake backend.
//!
//! - Tabs: [`fb_tabs::model::TabModel`] keeps the order, the pinned group and the used list. Each tab has
//!   its own view; only the tab in front is visible, and only it follows the page area (a tab brought to the
//!   front is placed first). Closing the last tab opens a fresh one, so the window always has a page.
//! - Page tabs (Max, 2026-12-12): Settings, History and Downloads open as tabs of their own, one per page
//!   ([`AppPage`], `fb_tabs::app_tabs`). A page tab has no view: its Slint page is drawn in the page area while it is
//!   in front, with nothing to cover. Its close fronts the tab it was opened from.
//! - Airspace (spec section 3): a view is a child window above everything Slint draws. While the tab menu
//!   is open, a still of the page is taken, the view is hidden and the still is drawn in its place
//!   ([`fb_web::url::step`]). A still later than [`CAPTURE_LATE_MS`] is logged, and the view stays shown until it
//!   comes (PR 23: a 4K page area takes longer); one that does not come within [`CAPTURE_TIMEOUT_MS`] (a hung
//!   page) is given up on. The view hides only once the window has decoded the still and covered the page area
//!   with it ([`Shell::hide_behind_still`], at most [`COVER_TIMEOUT_MS`] later), so the page area never shows what
//!   was painted there before (PR 15). A tooltip is no overlay: it shows in a window of its own above the view
//!   (PR 23, `tip_window.rs`), so the shell never hears of it.
//! - Pop-ups: a page's request for a window after the person's click opens as a tab beside it.
//! - Session (PR 4): [`Shell::restore`] brings back the saved tabs. Only the tab in front gets a view; the
//!   others sleep (a page state with the saved address and title, and no view) until they first come to the
//!   front. [`Shell::session`] is what is saved. Closed tabs are kept (the last 25) for Ctrl+Shift+T.
//! - The extension probe (PR 2): with an extension to load, the first tab first opens `about:blank`, the
//!   extension is added once its view exists, and only then does the page go to its address, so the
//!   extension's content scripts see the first real page. With `--ext-popup`, the extension's popup then
//!   opens in an overlay view above the page, once the page has loaded. When the engine does not answer
//!   within [`EXT_TIMEOUT`], the page goes to its address anyway and the state says why.
//! - Records (PR 5): [`crate::library::Library`] holds the bookmarks, the address bar's suggestions and the
//!   history page. A page that loads well at an `http` or `https` address is a visit, once per address it
//!   comes to: a reload, a restored tab's first load and a woken tab's are not. The suggestion list, the
//!   history page and the bookmark menu reach over the page, so they cover it with its still, as the tab menu
//!   does. Nothing here waits on the store: what it is to do is taken by the glue ([`Shell::take_store_ops`]).
//! - Downloads (PR 6): a download the engine starts is saved to the downloads folder under a clean, unique name
//!   ([`crate::downloads`]); the engine's own download UI stays hidden. The list (Ctrl+J) reaches over the page,
//!   as the history page does. With no folder (the e2e's could not be made) every download is refused.
//! - Find (PR 6): the find bar (Ctrl+F) is a layout row above the page, not an overlay: the page area shrinks
//!   and the page stays live while the person types. The engine's own find marks the matches and counts them.
//!   A new front tab gets the same search; a page that loads again is searched again.
//! - Ad blocking (PR 7): [`crate::shield::Shield`] holds the blocker the engine asks for each request of a tab's
//!   page and for each page's hide rules. Each tab counts the requests blocked since its page began to load. The
//!   shield page reaches over the page, as the downloads list does; a switch loads the page in front again.
//! - Extensions (PR 9): [`crate::extensions::Extensions`] holds the installed list, the extensions page and the
//!   install prompt; the shell hands the engine its calls. While the start brings the engine in step with the list,
//!   the first tab waits on `about:blank` (the same hold as the probe's). Only that first view is held: a tab the
//!   person opens or switches to during the settle (at most 10 s) loads at once, possibly before a turned-off
//!   extension is off in the engine. A toolbar button's popup opens in the front tab's overlay view, under the
//!   button, and takes the keys once ready; Escape in it, the button again, another tab, the page taking the keys,
//!   a window resize, a Slint overlay or the popup's `window.close()` close it.
//! - Tab sleeping (PR 10, spec section 10.1): [`fb_tabs::sleep::Sleeper`] keeps an idle clock per tab behind the
//!   front one, looked at in [`Shell::tick`]. Level 1 asks the engine to suspend the page; level 2 closes its view
//!   and the tab joins the restored ones that sleep with no view (the same wake path). The scroll position is read
//!   by a script of the shell's own before each step and put back after the woken page's first good load. The front
//!   tab, a tab that plays sound, one with a download under way, one kept awake (the tab menu, saved in the
//!   session), a pinned one (unless the setting says otherwise) and a busy one never sleep. The tab menu's "Sleep
//!   now" takes a tab behind straight to level 2.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use fb_tabs::app_tabs::AppTabs;
use fb_tabs::keymap::{Chord, Key, chord_of, repeats};
use fb_tabs::model::TabModel;
use fb_tabs::restore::{
    ClosedTab, ICON_MAX, SavedTab, SavedTint, Session, URL_MAX, clean_title, push_closed,
};
use fb_tabs::sidebar::{SidebarMode, row_lanes, row_span};
use fb_tabs::sleep::{Level, SleepConfig, Sleeper, Step, TabFacts};
use fb_tabs::tab_drag::{Axis, Release, TabDrag};
use fb_tabs::tabs::Place;
use fb_web::backend::PageBridger;
use fb_web::url::{
    CAPTURE_LATE_MS, CAPTURE_TIMEOUT_MS, COVER_TIMEOUT_MS, Phase, PhysRect, WebShow,
    address_or_search, normalize_url, site_of, step,
};
use fb_web::{
    DownloadControl, FindAsk, FindMatches, LoadedExtension, Nav, Slot, WebBackend, WebEvent,
};

use crate::downloads::{DOWNLOADS_TOKEN, Downloads, Mark};
use crate::extensions::{DialogView, EngineOp, ExtDone, ExtJob, Extensions, Settle};
use crate::library::{
    BookmarkAct, BookmarkRow, HistoryPage, Library, Picked, StoreOp, TabHit, match_tabs, now_ms,
};
use crate::permissions::{ChipView, Choice, DrawerView, PERMISSIONS_TOKEN, Permissions};
use crate::shield::{AdblockOp, Shield, ShieldView};

/// The page a new tab opens.
pub const START_PAGE: &str = "about:blank";

/// An answer for the browsing helper: a script's result, a still or a DevTools Protocol call's answer, by its id.
#[derive(Debug)]
pub enum HelperDone {
    Script(u64, Result<String, String>),
    Still(u64, Option<Vec<u8>>),
    Cdp(u64, Result<String, String>),
}

/// The shell's own scripts (the scroll reads of tab sleeping) have ids from here up: the e2e's count from 1.
pub const OWN_SCRIPTS: u64 = 1 << 48;
/// A view waiting for the window to draw before it shows ([`Shell::reveal`]).
struct Reveal {
    tab: String,
    /// The view takes the keys as it shows.
    focus: bool,
    /// The window was told ([`Shell::take_reveal_request`]).
    asked: bool,
}

/// The browsing helper's scripts and stills (PR 18) have ids and tokens from here up: their answers are kept for the
/// window to hand on ([`Shell::take_helper`]), never seen by the e2e's answers or the still's phases.
pub const HELPER_IDS: u64 = 1 << 56;
/// The quick bar's reads of the page's colour under it (`quick_tone.rs`) have ids from here up to [`HELPER_IDS`]:
/// their answers go to the bar only ([`Shell::take_tone`]), never to the e2e's answers.
pub const TONE_IDS: u64 = 1 << 52;
/// The longest text the quick message bar sends (characters; the rest is cut).
pub const QUICK_TEXT_MAX: usize = 20_000;
/// A scroll read that does not come back within this goes on without it (a hung page still sleeps).
pub const SCROLL_READ_TIMEOUT: Duration = Duration::from_secs(2);
/// The script that reads a page's scroll position (its answer: `[x, y]`).
const SCROLL_READ: &str = "[window.scrollX, window.scrollY]";

/// A scroll read under way before a step of a tab's sleep.
#[derive(Clone, Debug)]
struct ScrollRead {
    tab: String,
    step: Step,
    at: Instant,
    /// The person asked ("Sleep now"): the rules that keep a tab awake do not apply, only front and download.
    manual: bool,
}

/// What the window is to do now, beyond showing [`Shell::view`]. Each says who takes the keys.
#[allow(clippy::enum_variant_names)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UiAct {
    /// The address field takes the keys, its text selected (a new tab, a click on it).
    FocusAddress,
    /// The centered address bar opens and takes the keys, the page's address selected (Ctrl+L, PR 13).
    FocusOmni,
    /// Ctrl+L with the centered bar open: the keys come back to its field and its text is selected again; the
    /// text typed and the list stay.
    SelectOmni,
    /// The page in front takes the keys.
    FocusPage,
    /// The history page's search field takes the keys.
    FocusHistory,
    /// The find bar's field takes the keys, its text selected.
    FocusFind,
    /// The downloads list takes the keys (Escape closes it).
    FocusDownloads,
    /// The shield page takes the keys (Escape closes it).
    FocusShield,
    /// The extensions page takes the keys (Escape closes it).
    FocusExtensions,
    /// The settings page takes the keys (Escape closes it; PR 24).
    FocusSettings,
    /// The first-run setup page takes the keys (Escape skips it).
    FocusSetup,
    /// Opens the list row's downloaded file with its app (never under the e2e). The launch worker checks that the
    /// file is there, and marks the row gone when it is not ([`Shell::download_gone`]).
    OpenFile(i64, PathBuf),
    /// Shows the list row's downloaded file in its folder (never under the e2e); checked as for `OpenFile`.
    ShowInFolder(i64, PathBuf),
    /// Ctrl+`: the terminal panel opens, or hides (PR 8; the panel lives in the window's glue).
    ToggleTerminal,
    /// The toolbar popup takes the keys (it is ready): Escape and typing go to it, not to the page under it.
    FocusPopup,
    /// The extensions' dialog takes the keys (Escape cancels it; Enter does not confirm, PR 14).
    FocusDialog,
    /// The quick message bar opens (Ctrl+Space) and takes the keys, its field empty.
    FocusQuick,
    /// Ctrl+Space with the quick message bar open: it closes (the key toggles it), as by Escape.
    CloseQuick,
    /// Enter in the quick message bar: the text goes to the AI session in the terminal panel, which stays closed
    /// (`quick_glue.rs`).
    QuickSend(String),
}

/// The find bar.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FindBar {
    pub open: bool,
    /// The text searched for.
    pub query: String,
    /// What the engine found for it (None: not answered yet, or nothing searched).
    pub matches: Option<FindMatches>,
    /// Why the find could not run.
    pub error: Option<String>,
}

impl FindBar {
    /// What the bar says beside the field: "2 of 7", "No matches", or nothing.
    pub fn readout(&self) -> String {
        if self.query.is_empty() {
            return String::new();
        }
        if self.error.is_some() {
            return "Find is not available".to_string();
        }
        match self.matches {
            Some(m) if m.count == 0 => "No matches".to_string(),
            Some(m) => format!("{} of {}", m.active.max(1), m.count),
            None => String::new(),
        }
    }

    /// Next and previous may act.
    pub fn can_step(&self) -> bool {
        self.matches.is_some_and(|m| m.count > 0)
    }
}

/// What a tab's page has said so far.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PageState {
    /// The view exists.
    pub ready: bool,
    pub url: String,
    pub title: String,
    /// Loads that ended well.
    pub loaded: u32,
    /// Why the view could not be made or stopped working, when it did.
    pub failed: Option<String>,
    /// A navigation is under way.
    pub loading: bool,
    pub can_back: bool,
    pub can_forward: bool,
    /// The page's icon (PNG), when it has one.
    pub favicon: Option<Vec<u8>>,
    /// The address the icon was seen on (its site's icon; the tab may be on another site by now).
    pub favicon_url: String,
    /// Counts the icon's changes, so the window decodes each icon once.
    pub favicon_gen: u64,
    /// The colour the site gave the tab's row, as the window last worked it out (saved in the tab's session entry).
    pub tint: Option<SavedTint>,
    /// Pop-ups the page opened as tabs.
    pub opened: u32,
    /// The address the engine last said it shows (`url` runs ahead of it while a typed address loads).
    pub committed: String,
    /// The number of the navigation that began last.
    pub nav: u64,
    /// The address last recorded as a visit (or the saved one of a restored tab), so a reload is not one.
    pub visited: String,
    /// Requests the ad blocker blocked since the page began to load.
    pub blocked: u32,
    /// The count of the document in front while a navigation is under way (None: none is). A navigation that
    /// leaves that document in place (a download, a failure) gives it back its count.
    pub blocked_kept: Option<u32>,
    /// Changes when a navigation begins, a new document commits or the page's process ends (unique across the
    /// window): the browsing helper's refs and load waits are tied to it (review of PR 24, 1 and 2).
    pub doc_gen: u64,
}

impl PageState {
    /// A navigation left the document in front in place (a download, a failure, a step inside the page): it
    /// gets its count back, with what was blocked for it since.
    fn restore_blocked(&mut self) {
        if let Some(kept) = self.blocked_kept.take() {
            self.blocked = self.blocked.saturating_add(kept);
        }
    }

    /// A navigation that did not happen (refused, failed, a download), or a tab put to sleep: the bar shows the
    /// address the page is really at again, not the one typed.
    fn back_to_committed(&mut self) {
        if !self.committed.is_empty() {
            self.url.clone_from(&self.committed);
        }
    }
}

/// How safe the page's connection is, as the address bar shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Security {
    /// `https:`.
    Secure,
    /// `http:`.
    Plain,
    /// `https:` from a site whose certificate the engine refused (the person went on past its warning).
    Broken,
    /// Anything else (`about:blank`, an extension page).
    None,
}

impl Security {
    pub fn of(url: &str) -> Self {
        let lower = url.trim_start().to_ascii_lowercase();
        if lower.starts_with("https://") {
            Security::Secure
        } else if lower.starts_with("http://") {
            Security::Plain
        } else {
            Security::None
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            Security::Secure => "secure",
            Security::Plain => "plain",
            Security::Broken => "broken",
            Security::None => "none",
        }
    }

    /// The security of the page at `url`: as its scheme says, unless its site's certificate was refused
    /// (`cert_errors`, the sites of every tab: the engine's exception for a site holds for the whole profile).
    pub fn of_page(url: &str, cert_errors: &BTreeSet<String>) -> Self {
        match Self::of(url) {
            Security::Secure if cert_errors.contains(&site_of(url)) => Security::Broken,
            s => s,
        }
    }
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

/// The popup's size before its page says its own: CSS pixels for a toolbar popup, device pixels for the probe's
/// popup ([`popup_rect`]); and the probe popup's gap to the page's top right corner.
pub const POPUP_W: i32 = 360;
pub const POPUP_H: i32 = 480;
const POPUP_GAP: i32 = 8;
/// How many shows and hides of the tabs' views the log keeps.
const SHOWN_LOG: usize = 64;
/// How many stills' times the e2e can read.
const STILL_TIMES_KEPT: usize = 16;

/// How many hides of the front view behind its still the log keeps.
const HIDE_LOG: usize = 16;
/// How many opens and closes of the toolbar popup the log keeps.
const POPUP_LOG: usize = 32;
/// How long the bubble for an extension just added stays (PR 14).
pub const BUBBLE_TIME: Duration = Duration::from_secs(5);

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

/// The smallest zoom a toolbar popup is given to fit the page area (WebView2's own lower limit).
pub const MIN_POPUP_ZOOM: f64 = 0.25;
/// How long a popup's size must stay the same after its page loaded before the popup shows (PR 17).
pub const POPUP_SETTLE: Duration = Duration::from_millis(120);
/// The longest a popup whose page said a size waits for its load before it shows anyway.
pub const POPUP_SIZED_WAIT: Duration = Duration::from_millis(1000);
/// The longest a popup waits for its page to say any size: then it shows at the default size.
pub const POPUP_WAIT: Duration = Duration::from_millis(2500);

/// Where a toolbar popup sits and the zoom its page gets (PR 17).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PopupPlace {
    /// Device pixels, in the window's client area.
    pub rect: PhysRect,
    /// 1 unless the page area is too small for the page's size: then the page is zoomed out to fit, so nothing of
    /// it is cut (Bitwarden's dialogs and menus sit at its right and bottom edges).
    pub zoom: f64,
}

/// Where the popup of the toolbar button `anchor` sits for a page that wants `css` (CSS pixels, already in Chrome's
/// limits), in a window at `scale` device pixels per CSS pixel: under the button, its left edge at the button's when
/// it fits in the page area that way, else its right edge at the button's, kept inside the page area `page`. Its
/// box is the page's size in device pixels (rounded up, so the page's viewport is never smaller than its wish);
/// when that does not fit in the page area below the button, the page is zoomed out until it does.
pub fn popup_place(anchor: PhysRect, page: PhysRect, css: (u32, u32), scale: f32) -> PopupPlace {
    let scale = if scale.is_finite() && scale > 0.0 {
        f64::from(scale.clamp(0.5, 4.0))
    } else {
        1.0
    };
    let want_w = f64::from(css.0.max(1)) * scale;
    let want_h = f64::from(css.1.max(1)) * scale;
    let top = anchor.bottom().max(page.y);
    let (room_w, room_h) = (page.w.max(0), (page.bottom() - top).max(0));
    let zoom = (f64::from(room_w) / want_w)
        .min(f64::from(room_h) / want_h)
        .clamp(MIN_POPUP_ZOOM, 1.0);
    let px = |v: f64| {
        let v = (v * zoom - 1e-6).ceil();
        if v.is_finite() { v as i32 } else { 0 }
    };
    let (w, h) = (px(want_w).min(room_w), px(want_h).min(room_h));
    let x = if anchor.x.saturating_add(w) <= page.right() {
        anchor.x
    } else {
        anchor.right() - w
    };
    let x = x.min(page.right() - w).max(page.x);
    PopupPlace {
        rect: PhysRect { x, y: top, w, h },
        zoom,
    }
}

/// The box a toolbar popup waits in until its size is known (see [`Shell::ext_action`]): as big as the biggest popup
/// (Chrome's 800 x 600 CSS px at `scale` and the place's `zoom`), so a page that reads its viewport at the start sees a
/// popup's room, as in Chrome, where the popup's viewport grows with its page (Bitwarden picks a shorter layout below
/// 600 px). It sits just past the client area's top left corner: shown (a hidden page's timers are slowed to about
/// once a second) but out of sight. Checked 2026-12-06: the probe's 60 ms timer still runs there.
pub fn waiting_box(scale: f32, zoom: f64) -> PhysRect {
    let scale = if scale.is_finite() && scale > 0.0 {
        f64::from(scale.clamp(0.5, 4.0))
    } else {
        1.0
    };
    let px = |css: u32| {
        let v = (f64::from(css) * scale * zoom.clamp(MIN_POPUP_ZOOM, 1.0)).ceil();
        if v.is_finite() { v as i32 } else { 1 }
    };
    let (w, h) = (px(MAX_POPUP_CSS.0), px(MAX_POPUP_CSS.1));
    PhysRect { x: -w, y: -h, w, h }
}

/// Chrome's largest action popup, CSS px.
pub const MAX_POPUP_CSS: (u32, u32) = (800, 600);

/// How the open toolbar popup is sized and when it shows (PR 17): it opens out of sight (not hidden), follows the
/// size its page says ([`WebEvent::ContentSize`]), and shows once that size has settled after the page's load (or
/// after [`POPUP_SIZED_WAIT`], or [`POPUP_WAIT`] with no size at all).
#[derive(Clone, Debug)]
pub struct PopupFit {
    /// The page's wish: CSS pixels and its device pixels per CSS pixel (thousandths). None: not said yet.
    pub wish: Option<(u32, u32, u32)>,
    pub place: PopupPlace,
    pub shown: bool,
    pub loaded: bool,
    opened: Instant,
    changed: Instant,
}

/// The address of a page inside an extension.
pub fn extension_url(id: &str, page: &str) -> String {
    format!("chrome-extension://{id}/{}", page.trim_start_matches('/'))
}

/// The address field's text for a page: empty for the blank start page.
pub fn shown_address(url: &str) -> &str {
    if url.eq_ignore_ascii_case(START_PAGE) {
        ""
    } else {
        url
    }
}

/// The app's own pages that open over the page area (PR 16: they act as pages of the tab). One is open at most.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InternalPage {
    History,
    Downloads,
    Shield,
    Extensions,
    Settings,
    /// The first-run setup (look H4).
    Setup,
}

impl InternalPage {
    /// What the address field shows while the page is up (and what an Enter on that text keeps).
    pub fn label(self) -> &'static str {
        match self {
            InternalPage::History => "History",
            InternalPage::Downloads => "Downloads",
            InternalPage::Shield => "Shield",
            InternalPage::Extensions => "Extensions",
            InternalPage::Settings => "Settings",
            InternalPage::Setup => "Setup",
        }
    }

    /// The keys' place on the page, as its button or key opens it.
    fn focus(self) -> UiAct {
        match self {
            InternalPage::History => UiAct::FocusHistory,
            InternalPage::Downloads => UiAct::FocusDownloads,
            InternalPage::Shield => UiAct::FocusShield,
            InternalPage::Extensions => UiAct::FocusExtensions,
            InternalPage::Settings => UiAct::FocusSettings,
            InternalPage::Setup => UiAct::FocusSetup,
        }
    }
}

/// The browser's own pages that open as tabs (Max, 2026-12-12: "also settings and other different things should
/// open as tabs when you click them"). One tab per page; the extensions and the ad blocking pages are sections of
/// the settings page (PR 28), so they share its tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppPage {
    Settings,
    History,
    Downloads,
    /// The first-run setup (look H4): its own tab, opened at the first start and by Settings > Look.
    Setup,
}

impl AppPage {
    /// The tab that shows the internal page `page`.
    pub fn of(page: InternalPage) -> Self {
        match page {
            InternalPage::History => AppPage::History,
            InternalPage::Downloads => AppPage::Downloads,
            InternalPage::Settings | InternalPage::Extensions | InternalPage::Shield => {
                AppPage::Settings
            }
            InternalPage::Setup => AppPage::Setup,
        }
    }

    /// The tab's title in the sidebar.
    pub fn title(self) -> &'static str {
        match self {
            AppPage::Settings => "Settings",
            AppPage::History => "History",
            AppPage::Downloads => "Downloads",
            AppPage::Setup => "Setup",
        }
    }

    /// The address the tab is saved with in `session.json`. No `://`: an older build's restore drops it, and it
    /// never reaches the engine.
    pub fn saved_url(self) -> &'static str {
        match self {
            AppPage::Settings => "fb:settings",
            AppPage::History => "fb:history",
            AppPage::Downloads => "fb:downloads",
            AppPage::Setup => "fb:setup",
        }
    }

    /// The page a saved address names, if it is one of ours.
    pub fn from_saved(url: &str) -> Option<Self> {
        [
            AppPage::Settings,
            AppPage::History,
            AppPage::Downloads,
            AppPage::Setup,
        ]
        .into_iter()
        .find(|p| url.eq_ignore_ascii_case(p.saved_url()))
    }

    /// The sidebar row's icon (`TabRow.page`): 1 the cog, 2 the clock, 3 the download arrow.
    pub fn number(self) -> i32 {
        match self {
            AppPage::Settings => 1,
            AppPage::History => 2,
            AppPage::Downloads => 3,
            AppPage::Setup => 4,
        }
    }
}

/// One row of the sidebar, as the window draws it.
#[derive(Clone, Debug, PartialEq)]
pub struct RowView {
    pub id: String,
    pub title: String,
    pub active: bool,
    pub pinned: bool,
    pub loading: bool,
    /// The carry's offset of this row along the sidebar (logical pixels).
    pub offset: f32,
    pub favicon_gen: u64,
    pub has_favicon: bool,
    /// How deep it sleeps ([`Level::number`]).
    pub sleep: i32,
    /// The person keeps it awake.
    pub keep_awake: bool,
    /// The tab menu's "Sleep now" can act on it: a tab behind with a view, not loading or held, and no download under
    /// way.
    pub can_sleep: bool,
    /// The browser's own page the tab shows (a page tab), for its icon; None for a web tab.
    pub app_page: Option<AppPage>,
    /// The page's address and the ads blocked in it, for the row's hover card (pick 9.8A).
    pub url: String,
    pub blocked: u32,
}

/// The chord table's key code for a key the page saw: by its physical key where the layout matters (Ctrl+`).
fn page_vk(k: &fb_web::KeyPress) -> u32 {
    fb_tabs::keymap::layout_free_vk(k.vk, k.scan, k.extended)
}

/// What the window shows, read after each call.
#[derive(Clone, Debug, PartialEq)]
pub struct ShellView {
    pub rows: Vec<RowView>,
    /// The tab in front's place in `rows`.
    pub active: Option<usize>,
    /// The address field's text (the tab in front's address).
    pub address: String,
    pub security: Security,
    pub loading: bool,
    pub can_back: bool,
    pub can_forward: bool,
    pub window_title: String,
    pub sidebar: SidebarMode,
    /// The tab menu is open, for the tab at this place.
    pub menu: Option<usize>,
    /// The still is drawn in the page area (the view is hidden under an overlay).
    pub show_still: bool,
    /// The new tab page (wallpaper and tiles) is drawn in the page area: the tab in front is a blank one, with its
    /// view hidden (look pick 10.3E, 2026-12-15).
    pub newtab: bool,
    /// The page in front may be bookmarked (an `http` or `https` page), and is.
    pub can_star: bool,
    pub starred: bool,
    pub find: FindBar,
    /// The downloads list is open.
    pub downloads_open: bool,
    /// The downloads button's mark.
    pub downloads_mark: Mark,
    /// The permission drawer (16A): the question of the tab in front.
    pub perm_drawer: DrawerView,
    /// The permission chip at the sidebar's foot: what the tab in front was allowed or denied.
    pub perm_chip: Option<ChipView>,
    /// The shield button and page.
    pub shield: ShieldView,
    /// The extensions page is open.
    pub extensions_open: bool,
    /// The settings page is open (PR 24).
    pub settings_open: bool,
    pub setup_open: bool,
    /// The toolbar button whose popup is open (its entry id).
    pub ext_popup: Option<String>,
    /// The extensions' dialog over the page: an install's prompt, or a remove's question (PR 14).
    pub ext_dialog: Option<DialogView>,
    /// The name of the extension just added: the bubble under the toolbar's extensions says so (PR 14).
    pub ext_bubble: Option<String>,
    /// The centered address bar is open (Ctrl+L, PR 13); false while it fades out.
    pub omni: bool,
    /// The quick message bar is open (Ctrl+Space); false while it fades out or pinches to a dot.
    pub quick: bool,
}

/// The centered address bar (Ctrl+L, PR 13). It covers the page with its still while it is open, and while it fades
/// out: the page comes back live only once the fade is over, so the fade is seen. The quick message bar (Ctrl+Space)
/// has the same three states.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Omni {
    #[default]
    Closed,
    Open,
    /// Fading out over the still; [`Shell::finish_omni`] ends it.
    Closing,
}

/// The Chrome Web Store as the shell uses it (PR 11): its home page, and which pages count as its detail pages.
/// Install by store id is on whenever there is one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoreSite {
    /// What "Get extensions" opens; None: no such button (an e2e run with no fake site).
    pub home: Option<String>,
    /// The e2e's fake store site (no trailing `/`), whose `/detail/<name>/<id>` pages count as store pages.
    pub test_site: Option<String>,
    /// The real store's pages count (a normal run only: the e2e stays off the network).
    real: bool,
}

impl StoreSite {
    /// The real store (a normal run).
    pub fn real() -> Self {
        Self {
            home: Some(fb_ext::store::STORE_HOME.to_string()),
            test_site: None,
            real: true,
        }
    }

    /// An e2e run: only the fake site `test_site`, if any. With none there is no home and no detail page.
    pub fn test(test_site: Option<String>) -> Self {
        Self {
            home: test_site.as_ref().map(|s| format!("{s}/")),
            test_site,
            real: false,
        }
    }

    /// The extension id of the store detail page at `url`.
    pub fn detail_id(&self, url: &str) -> Option<String> {
        if self.real {
            return fb_ext::store::detail_page_id(url, None);
        }
        self.test_site
            .as_deref()
            .and_then(|site| fb_ext::store::site_detail_id(url, site))
    }
}

/// The records the window shows: read only when [`Shell::records_key`] changed, so a sync does not copy the
/// history and rebuild the bookmark rows on every event.
#[derive(Clone, Debug, PartialEq)]
pub struct RecordsView {
    /// The address bar's suggestions (none: the list is closed), and the one the arrows picked (counted over the
    /// whole list: the open tabs' rows, then these).
    pub suggestions: Vec<fb_store::Suggestion>,
    pub suggest_selected: Option<usize>,
    /// The text the rows answer ("" for the empty field's recent list): the rows mark where it matches (pick 7.2B).
    pub query: String,
    /// The open tabs that match the text in the centered bar ("Switch to tab"), first in its list (PR 13).
    pub tab_hits: Vec<TabHit>,
    /// The centered bar's field is empty: its list is the recent pages (this many rows), then the bookmarks.
    pub recent_rows: Option<usize>,
    /// The history page, while it is open.
    pub history: Option<HistoryPage>,
    /// The sidebar's bookmark rows.
    pub bookmarks: Vec<BookmarkRow>,
    /// The bookmark menu's rows, while it is open.
    pub bookmark_menu: Vec<String>,
}

/// The tab menu's rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuItem {
    NewTab,
    Reload,
    /// Pins the tab, or unpins a pinned one.
    Pin,
    Close,
    /// Puts a tab behind the front one to sleep now (level 2).
    Sleep,
    /// Keeps the tab awake, or lets it sleep again.
    KeepAwake,
}

impl MenuItem {
    pub fn of_index(i: i32) -> Option<Self> {
        match i {
            0 => Some(MenuItem::NewTab),
            1 => Some(MenuItem::Reload),
            2 => Some(MenuItem::Pin),
            3 => Some(MenuItem::Close),
            4 => Some(MenuItem::Sleep),
            5 => Some(MenuItem::KeepAwake),
            _ => None,
        }
    }
}

/// The front tab's life with the overlays (spec section 3).
#[derive(Clone, Debug)]
struct Airspace {
    phase: Phase,
    token: u64,
    /// When the still was asked for (for the time-out).
    asked: Option<Instant>,
    /// The last still asked for and when, kept after a give-up, so the log can say how late a still came (PR 23).
    last_ask: Option<(u64, Instant)>,
    /// The ask is past [`CAPTURE_LATE_MS`] and the log said so.
    late: bool,
    /// The last stills' times (see [`Shell::still_times`]).
    times: Vec<(u64, Option<usize>)>,
    /// The e2e holds each still back this long ([`Shell::hold_stills`]), and the stills held: when each goes on.
    hold: Option<Duration>,
    held: Vec<(Instant, String, u64, Option<Vec<u8>>)>,
    /// When the still was given to the window to draw under the view (for its time-out, PR 15).
    drawn: Option<Instant>,
    /// The window needs longer than [`COVER_TIMEOUT_MS`] to take this still (it blurs it first,
    /// [`Shell::cover_wait`]).
    cover_wait: Option<Duration>,
    still: Option<Vec<u8>>,
    /// Counts the stills, so the window decodes each once.
    still_gen: u64,
}

pub struct Shell {
    web: Box<dyn WebBackend>,
    /// Pictures of the tabs for the Ctrl+Tab switcher (pick 9.15).
    thumbs: crate::thumbs::Thumbs,
    /// A switch of the front tab that the window may show as a slide (look 9.14C): from, to. Set when the new tab's
    /// view was shown at once on a live page; taken by the window ([`Shell::take_switch`]).
    switch: Option<(String, String)>,
    /// The tab the walk started from was left (and its picture asked for); the tabs a walk only passes through
    /// are not (their view had no time to draw).
    walk_left: bool,
    /// The downloads and their list.
    downloads: Downloads,
    /// Site permission questions, answers and grants (look pick 16A).
    perms: Permissions,
    /// The question the drawer showed last and since when (an answer is taken only after `perm_guard`, so a click
    /// aimed at the page below cannot answer it).
    perm_shown: std::cell::Cell<Option<(u64, Instant)>>,
    perm_guard: Duration,
    find: FindBar,
    /// The number of the last find started: an answer for an older one is dropped.
    find_seq: u64,
    tabs: TabModel,
    pages: BTreeMap<String, PageState>,
    /// The page area (device pixels).
    bounds: PhysRect,
    /// Where each tab's view was last placed.
    placed: BTreeMap<String, PhysRect>,
    sidebar: SidebarMode,
    drag: TabDrag,
    /// The tab ids in order when the carry was pressed: the carry's lanes and slot are in terms of that list.
    drag_ids: Vec<String>,
    /// The tab the menu is open for.
    menu: Option<String>,
    /// The tab whose page takes the keys once its view exists (the first tab, a pop-up's tab).
    focus_when_ready: Option<String>,
    /// A web tab that took the front from a page tab: its view shows once the window has drawn the page area
    /// without that page ([`Shell::reveal`]).
    reveal: Option<Reveal>,
    /// The last [`PageState::doc_gen`] handed out.
    doc_seq: u64,
    /// Sites whose server certificate the engine refused in this run.
    cert_errors: BTreeSet<String>,
    air: Airspace,
    ext: Option<ExtPlan>,
    ext_state: ExtState,
    /// The tab the extension probe runs in (the first tab).
    ext_tab: Option<String>,
    /// The probe tab's address while it waits on `about:blank` for the extension.
    held_url: Option<String>,
    /// When the engine was asked to add the extension (for the time-out).
    asked_at: Option<Instant>,
    popup: PageState,
    /// The engine's version, once checked.
    runtime: Option<String>,
    /// The answers of the e2e's scripts and DevTools calls, by id.
    scripts: BTreeMap<u64, Result<String, String>>,
    /// Tabs that have no view yet (restored ones not yet in front): their page state holds the saved
    /// address and title.
    asleep: BTreeSet<String>,
    /// Closed tabs, oldest first (the last [`fb_tabs::restore::MAX_CLOSED`]).
    closed: Vec<ClosedTab>,
    /// History, bookmarks and the suggestions.
    lib: Library,
    /// The time now, in ms since the Unix epoch (a test sets its own).
    clock: fn() -> i64,
    /// Where "camera or microphone in use" comes from (look G4); nothing until `main` sets the registry one.
    capture: Box<dyn fb_win::capture_use::CaptureSource>,
    /// When the consent store was read last (once a second, and only while a tab holds a grant).
    capture_at: Option<Instant>,
    /// The bookmark the menu is open for.
    bookmark_menu: Option<i64>,
    /// The toolbar tool whose right-click menu is open (PR 30).
    tool_menu: Option<crate::toolbar::Tool>,
    /// The ad blocker and the shield page.
    shield: Shield,
    /// The engine was handed the ad blocker's requests (`take_requests`; not under `--no-request-filter`).
    filtering: bool,
    /// The installed extensions, their page and their buttons.
    exts: Extensions,
    /// The settings page is open over the page area (PR 24).
    settings_open: bool,
    /// The first-run setup page is open over the page area (look H4).
    setup_open: bool,
    /// The settings section shown last (PR 28: Settings, Extensions or Shield), where the cog and Ctrl+, open it.
    last_section: InternalPage,
    /// The Chrome Web Store, when install by store id is on (PR 11).
    store: Option<StoreSite>,
    /// The tab that waits on `about:blank` (the probe's, or the first tab while the extensions settle).
    hold_tab: Option<String>,
    /// The next view made is held (the start's extensions are to settle first).
    hold_next: bool,
    /// When the start began to bring the engine in step (for the time-out).
    settle_at: Option<Instant>,
    /// The toolbar popup: its tab, its entry and the button it hangs under.
    ext_popup: Option<(String, String, PhysRect)>,
    /// The open toolbar popup's size, zoom and whether it shows yet (PR 17).
    popup_fit: Option<PopupFit>,
    /// The popup just showed and is to take the keys (the window hands them over, [`Shell::take_popup_focus`]).
    popup_focus_due: bool,
    /// Tab sleeping: the idle clocks.
    sleeper: Sleeper,
    /// Tabs the engine says are suspended (level 1).
    suspended: BTreeSet<String>,
    /// Tabs the person keeps awake (the tab menu).
    keep_awake: BTreeSet<String>,
    /// Tabs whose page plays sound.
    audio: BTreeSet<String>,
    /// The tab each download came from, by the engine's id, until it ends.
    download_tabs: BTreeMap<u64, String>,
    /// The scroll position read before a tab went to level 1, kept only while it stays there (a level-2 step of a
    /// suspended tab takes it instead of waking the page to read it again).
    scroll: BTreeMap<String, (f64, f64)>,
    /// The address and scroll position of a tab at level 2, put back after its first good load if that is at
    /// the same address.
    restore: BTreeMap<String, (String, f64, f64)>,
    /// The shell's scroll reads under way, by script id.
    scroll_reads: BTreeMap<u64, ScrollRead>,
    /// The last own script id used.
    own_seq: u64,
    /// The browsing helper's answers not yet taken ([`Shell::take_helper`]).
    helper_done: Vec<HelperDone>,
    /// The quick bar's page colour reads that came back (id, the DevTools answer).
    tone_done: Vec<(u64, Result<String, String>)>,
    /// The centered address bar (PR 13).
    omni: Omni,
    /// The quick message bar (Ctrl+Space, docs/quick-message.md): open, closed, or fading out (or pinching to a dot
    /// after a send), as the centered bar. It is drawn in a window of its own over the live page
    /// (`quick_window.rs`): only a background set to Blur or Both needs the page's still (`quick_still`).
    quick: Omni,
    quick_still: bool,
    /// The last shows and hides of the tabs' views (see [Shell::shown_log]), and their count in the run.
    shown_log: Vec<(u64, String, bool)>,
    shown_seq: u64,
    /// The last hides of the front view behind its still (see [Shell::hide_log]).
    hide_log: Vec<(u64, &'static str)>,
    /// The view hid with no cover since the window last asked ([`Shell::take_uncovered_hide`]).
    uncovered_hide: bool,
    /// The bubble for an extension just added, and when it showed (PR 14).
    bubble: Option<(String, Instant)>,
    /// The store pages whose bridge has spoken: the tab and the bridge's world there (PR 14).
    store_tabs: BTreeMap<String, i64>,
    /// The window's scale (device pixels per logical pixel), for the popup's size.
    ui_scale: f32,
    /// The last opens and closes of the toolbar popup, each with its reason (see [Shell::popup_log]).
    popup_log: Vec<String>,
    /// The browser's own pages open as tabs, one tab per page (Max, 2026-12-12).
    app_tabs: AppTabs<AppPage>,
    /// The person typed in the address field while an internal page was up: Enter on the page's name is then a
    /// search, not the page's own name (cleared when a page closes or opens, and on Escape).
    typed_over_page: bool,
    /// The blank tab whose view is hidden under the new tab page, or that was kept from showing by it (the view
    /// shows again, through [`Shell::reveal`], once the tab leaves the blank page).
    newtab_hidden: Option<String>,
    /// Tabs a page opened (`window.open`): a blank one of them is live, its opener writes into it, so it never shows
    /// the new tab page.
    page_opened: BTreeSet<String>,
    /// A tab a page opens is being made: its view is not hidden at birth.
    opening_by_page: bool,
    /// The new tab page is a web page in the tab's own view (look N1): served from the app, with the page bridge.
    /// The tab's address stays `about:blank` for everything else in the shell (the engine's events for the page's
    /// address are renamed, [`Shell::alias_ntp`]).
    web_ntp: bool,
    /// The web page did not load or did not answer in time: the Slint page (and the hidden view) is used.
    ntp_failed: bool,
    /// The tabs whose document is the page now, with the bridge's context once it spoke (never from a payload).
    ntp_on: BTreeMap<String, Option<i64>>,
    /// A navigation to the page began at this time (its load has not ended yet).
    ntp_nav: BTreeMap<String, Instant>,
    /// The page loaded at this time and has not said it is ready yet.
    ntp_loaded: BTreeMap<String, Instant>,
    /// Messages of the page not yet handled by the window (tab, text).
    ntp_inbox: Vec<(String, String)>,
}

/// The pages' bridges together: the new tab page's and the Chrome Web Store's.
struct Bridges {
    store: Option<crate::store_page::StoreBridge>,
    ntp: bool,
}

impl PageBridger for Bridges {
    fn script(&self, url: &str) -> Option<String> {
        if self.ntp && crate::ntp_page::is_page(url) {
            return crate::ntp_page::NtpBridge.script(url);
        }
        self.store.as_ref().and_then(|s| s.script(url))
    }
}

/// How long the page may take after its load to say it is ready, and in all to load, before the Slint page is used.
const NTP_READY_MS: u64 = 2000;
const NTP_LOAD_MS: u64 = 10_000;

impl Shell {
    /// The shell over `web`. Downloads are saved in `downloads_folder` (None: they are refused).
    pub fn new(web: Box<dyn WebBackend>, downloads_folder: Option<PathBuf>) -> Self {
        Self {
            web,
            downloads: Downloads::new(downloads_folder),
            perms: Permissions::new(),
            perm_shown: std::cell::Cell::new(None),
            // Unit tests answer at once; a person's click waits half a second after the drawer shows a question.
            perm_guard: if cfg!(test) {
                Duration::ZERO
            } else {
                Duration::from_millis(500)
            },
            find: FindBar::default(),
            find_seq: 0,
            tabs: TabModel::new(),
            pages: BTreeMap::new(),
            bounds: PhysRect::default(),
            placed: BTreeMap::new(),
            sidebar: SidebarMode::default(),
            drag: TabDrag::new(Axis::Y),
            drag_ids: Vec::new(),
            menu: None,
            focus_when_ready: None,
            reveal: None,
            doc_seq: 0,
            cert_errors: BTreeSet::new(),
            air: Airspace {
                phase: Phase::Live,
                token: 0,
                asked: None,
                last_ask: None,
                late: false,
                times: Vec::new(),
                hold: None,
                held: Vec::new(),
                drawn: None,
                cover_wait: None,
                still: None,
                still_gen: 0,
            },
            ext: None,
            ext_state: ExtState::default(),
            ext_tab: None,
            held_url: None,
            asked_at: None,
            popup: PageState::default(),
            runtime: None,
            scripts: BTreeMap::new(),
            asleep: BTreeSet::new(),
            closed: Vec::new(),
            lib: {
                let mut l = Library::default();
                l.start();
                l
            },
            clock: now_ms,
            capture: Box::new(fb_win::capture_use::NoCapture),
            capture_at: None,
            bookmark_menu: None,
            tool_menu: None,
            shield: Shield::default(),
            filtering: false,
            exts: Extensions::none(),
            settings_open: false,
            setup_open: false,
            last_section: InternalPage::Settings,
            store: None,
            hold_tab: None,
            hold_next: false,
            settle_at: None,
            ext_popup: None,
            popup_fit: None,
            popup_focus_due: false,
            sleeper: Sleeper::new(SleepConfig::default()),
            thumbs: crate::thumbs::Thumbs::new(),
            switch: None,
            walk_left: false,
            suspended: BTreeSet::new(),
            keep_awake: BTreeSet::new(),
            audio: BTreeSet::new(),
            download_tabs: BTreeMap::new(),
            scroll: BTreeMap::new(),
            restore: BTreeMap::new(),
            scroll_reads: BTreeMap::new(),
            own_seq: OWN_SCRIPTS,
            helper_done: Vec::new(),
            tone_done: Vec::new(),
            omni: Omni::Closed,
            quick: Omni::Closed,
            quick_still: false,
            shown_log: Vec::new(),
            hide_log: Vec::new(),
            uncovered_hide: false,
            shown_seq: 0,
            bubble: None,
            store_tabs: BTreeMap::new(),
            ui_scale: 1.0,
            popup_log: Vec::new(),
            app_tabs: AppTabs::new(),
            typed_over_page: false,
            newtab_hidden: None,
            page_opened: BTreeSet::new(),
            opening_by_page: false,
            web_ntp: false,
            ntp_failed: false,
            ntp_on: BTreeMap::new(),
            ntp_nav: BTreeMap::new(),
            ntp_loaded: BTreeMap::new(),
            ntp_inbox: Vec::new(),
        }
    }

    /// When tabs sleep.
    pub fn with_sleep(mut self, cfg: SleepConfig) -> Self {
        self.sleeper = Sleeper::new(cfg);
        self
    }

    /// The installed extensions the shell starts with.
    pub fn with_extensions(mut self, exts: Extensions) -> Self {
        self.exts = exts;
        self
    }

    /// Install by store id is on (PR 11): "Get extensions" opens the store, and its detail pages offer "Add to
    /// Flare Browser".
    pub fn with_store(mut self, store: Option<StoreSite>) -> Self {
        // The store's pages get the bridge to their own Add button (PR 14).
        self.store = store;
        self.refresh_bridge();
        self
    }

    /// The new tab is a web page: its files are served from `folder` at its own address, and its bridge is on (look
    /// N1). Without this call the Slint page is used, as before.
    pub fn serve_ntp(&mut self, folder: &Path) {
        self.web.map_site(crate::ntp_page::HOST, Some(folder));
        self.web_ntp = true;
        self.refresh_bridge();
    }

    /// The page bridges the engine runs: the store's, the new tab page's, or both.
    fn refresh_bridge(&mut self) {
        let any = self.store.is_some() || self.web_ntp;
        let bridge = any.then(|| {
            Rc::new(Bridges {
                store: self.store.clone().map(crate::store_page::StoreBridge::new),
                ntp: self.web_ntp,
            }) as fb_web::PageBridge
        });
        self.web.set_page_bridge(bridge);
    }

    /// The ad blocker the shell starts with (its saved switches and the About section's credits).
    pub fn with_shield(mut self, shield: Shield) -> Self {
        self.shield = shield;
        self
    }

    /// The clock the visits are stamped with (tests).
    #[cfg(test)]
    pub fn set_clock(&mut self, clock: fn() -> i64) {
        self.clock = clock;
    }

    /// The extension to add before the first page loads.
    pub fn with_extension(mut self, plan: ExtPlan) -> Self {
        self.ext = Some(plan);
        self
    }

    /// Opens the first tab at `url`, in the page area `bounds`. With an extension to add, the page waits on
    /// `about:blank` until the engine has answered.
    pub fn open(&mut self, url: &str, bounds: PhysRect) {
        self.bounds = bounds;
        let id = self.tabs.open(&Place::End, true);
        let first = if self.ext.is_some() {
            self.held_url = Some(url.to_string());
            self.ext_tab = Some(id.clone());
            self.hold_tab = Some(id.clone());
            START_PAGE
        } else {
            self.hold_next = self.exts.must_hold();
            url
        };
        self.make_view(&id, first, true);
        self.focus_when_ready = Some(id);
    }

    /// The start with a saved session: its tabs come back in order with their pinned flags, the sidebar's
    /// mode and the closed-tab list too. Only the tab in front gets a view; the others sleep until they are
    /// first fronted. An address given at the start (`url`) opens as a new tab in front, after them.
    /// Addresses the engine may not open are dropped. With nothing to restore, or with the extension probe
    /// (its tab must be the first), this is [`Shell::open`].
    pub fn restore(&mut self, saved: &Session, url: Option<&str>, bounds: PhysRect) {
        self.sidebar = saved.sidebar;
        self.closed = saved
            .closed
            .iter()
            .filter(|c| restorable(&c.tab.url).is_some())
            .cloned()
            .collect();
        // The browser's own pages come back as their tabs too (`fb:settings`), one tab per page.
        let tabs: Vec<(usize, SavedTab)> = saved
            .tabs
            .iter()
            .enumerate()
            .filter_map(|(i, t)| match AppPage::from_saved(&t.url) {
                Some(p) => Some((
                    i,
                    SavedTab {
                        url: p.saved_url().to_string(),
                        ..t.clone()
                    },
                )),
                None => restorable(&t.url).map(|url| (i, SavedTab { url, ..t.clone() })),
            })
            .collect();
        if tabs.is_empty() || self.ext.is_some() {
            self.open(url.unwrap_or(START_PAGE), bounds);
            return;
        }
        self.bounds = bounds;
        self.hold_next = self.exts.must_hold();
        let mut front = None;
        for (i, t) in &tabs {
            if let Some(p) = AppPage::from_saved(&t.url)
                && self.app_tabs.id_of(p).is_some()
            {
                continue;
            }
            let id = self.tabs.open(&Place::End, false);
            if t.pinned {
                self.tabs.set_pinned(&id, true);
            }
            if let Some(p) = AppPage::from_saved(&t.url) {
                self.app_tabs.adopt(&id, p);
                if *i == saved.active || front.is_none() {
                    front = Some(id);
                }
                continue;
            }
            if t.awake {
                self.keep_awake.insert(id.clone());
            }
            // A saved icon is taken back only with its own http(s) address on the tab's own site; else it and
            // its colour are dropped (the page loads its own icon when it wakes).
            let icon_ok = t.icon.is_some() && saved_icon_ok(&t.icon_url, &t.url);
            self.pages.insert(
                id.clone(),
                PageState {
                    url: t.url.clone(),
                    title: t.title.clone(),
                    // Its first load comes back to a page already in the history: not a visit.
                    visited: t.url.clone(),
                    // The saved icon shows at once (its colour is read from it, as for a live page).
                    favicon_gen: u64::from(icon_ok),
                    favicon: t.icon.clone().filter(|_| icon_ok),
                    favicon_url: if icon_ok {
                        t.icon_url.clone()
                    } else {
                        String::new()
                    },
                    tint: t.tint.filter(|_| icon_ok || t.icon.is_none()),
                    ..PageState::default()
                },
            );
            self.asleep.insert(id.clone());
            if *i == saved.active || front.is_none() {
                front = Some(id);
            }
        }
        if let Some(f) = &front {
            self.tabs.pick(f);
        }
        let id = match url {
            Some(u) => {
                let id = self.tabs.open(&Place::End, true);
                self.make_view(&id, u, true);
                id
            }
            None => {
                let Some(f) = front else { return };
                if let Some(p) = self.app_page_of(&f) {
                    self.show_page(self.section_of(p));
                    return;
                }
                self.wake(&f, true);
                f
            }
        };
        self.focus_when_ready = Some(id);
    }

    /// The restore card's Restore (look pick window.p): the saved session comes back as at a normal start, and the
    /// blank tabs that were open under the card go. Tabs the person made another page of stay.
    pub fn restore_over_blank(&mut self, saved: &Session, bounds: PhysRect) {
        let before = self.tabs.ids();
        self.restore(saved, None, bounds);
        for id in before {
            let blank = self.app_page_of(&id).is_none()
                && self
                    .pages
                    .get(&id)
                    .is_none_or(|p| p.url.eq_ignore_ascii_case(START_PAGE));
            if blank {
                self.close_tab_quiet(&id);
            }
        }
    }

    /// Makes the view of a sleeping tab at its saved address, at the page area; `visible` shows it. The
    /// saved title stays until the page says its own. False when the tab was not asleep.
    fn wake(&mut self, id: &str, visible: bool) -> bool {
        if !self.asleep.remove(id) {
            return false;
        }
        self.sleeper.woke(id);
        let Some(p) = self.pages.get_mut(id) else {
            return false;
        };
        p.loading = true;
        p.ready = false;
        p.failed = None;
        let url = p.url.clone();
        self.placed.insert(id.to_string(), self.bounds);
        let first = self.first_address(id, &url);
        let first = self.ntp_first(id, first);
        let visible = visible && !self.newtab_blocks(id, first, true);
        self.web.open(id, first, self.bounds, visible);
        if visible {
            self.log_shown(id, true);
        }
        let behind = self.active() != Some(id);
        self.web.set_background(id, behind);
        true
    }

    /// The address the tab `id`'s first view opens: `url`, or `about:blank` when it is to wait for the start's
    /// extensions (the address is held until they settle).
    fn first_address<'a>(&mut self, id: &str, url: &'a str) -> &'a str {
        if !std::mem::take(&mut self.hold_next) || !self.exts.must_hold() {
            return url;
        }
        self.hold_tab = Some(id.to_string());
        self.held_url = Some(url.to_string());
        self.settle_at = Some(Instant::now());
        START_PAGE
    }

    /// Makes the tab's view at `url`; `front` shows it.
    fn make_view(&mut self, id: &str, url: &str, front: bool) {
        self.pages.insert(
            id.to_string(),
            PageState {
                url: url.to_string(),
                loading: true,
                ..PageState::default()
            },
        );
        let visible = front && self.air.phase == Phase::Live;
        self.placed.insert(id.to_string(), self.bounds);
        let first = self.first_address(id, url);
        let first = self.ntp_first(id, first);
        let visible = visible && !self.newtab_blocks(id, first, front);
        self.web.open(id, first, self.bounds, visible);
        if visible {
            self.log_shown(id, true);
        }
        // Behind the front tab or not, whether an overlay hides it now or not.
        self.web.set_background(id, !front);
    }

    // ---- reading ----

    pub fn tabs(&self) -> &TabModel {
        &self.tabs
    }

    pub fn active(&self) -> Option<&str> {
        self.tabs.active()
    }

    /// Notes the colour the site gave tab `id`'s row, so the session keeps it with the tab's entry. Returns true when
    /// the saved session changed.
    pub fn set_tint(&mut self, id: &str, tint: SavedTint) -> bool {
        match self.pages.get_mut(id) {
            Some(p) if p.tint != Some(tint) => {
                p.tint = Some(tint);
                true
            }
            _ => false,
        }
    }

    /// The page of the tab `id`.
    pub fn page_of(&self, id: &str) -> Option<&PageState> {
        self.pages.get(id)
    }

    /// The page of the tab in front (an empty one when there is none).
    pub fn page(&self) -> &PageState {
        static NONE: PageState = PageState {
            ready: false,
            url: String::new(),
            title: String::new(),
            loaded: 0,
            failed: None,
            loading: false,
            can_back: false,
            can_forward: false,
            favicon: None,
            favicon_url: String::new(),
            favicon_gen: 0,
            tint: None,
            opened: 0,
            committed: String::new(),
            nav: 0,
            visited: String::new(),
            blocked: 0,
            blocked_kept: None,
            doc_gen: 0,
        };
        self.active()
            .and_then(|a| self.pages.get(a))
            .unwrap_or(&NONE)
    }

    pub fn bounds(&self) -> PhysRect {
        self.bounds
    }

    pub fn sidebar(&self) -> SidebarMode {
        self.sidebar
    }

    pub fn menu_tab(&self) -> Option<&str> {
        self.menu.as_deref()
    }

    /// The front tab's phase with the overlays.
    pub fn phase(&self) -> Phase {
        self.air.phase
    }

    /// The still under the overlay, and its count.
    pub fn still(&self) -> (Option<&[u8]>, u64) {
        (self.air.still.as_deref(), self.air.still_gen)
    }

    pub fn ext_plan(&self) -> Option<&ExtPlan> {
        self.ext.as_ref()
    }

    pub fn ext_state(&self) -> &ExtState {
        &self.ext_state
    }

    /// The tab the extension probe runs in.
    pub fn ext_tab(&self) -> Option<&str> {
        self.ext_tab.as_deref()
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

    pub fn web(&self) -> &dyn WebBackend {
        self.web.as_ref()
    }

    /// The picture of a tab being left is asked for, before its view hides. Not for a page that is not drawn live
    /// (an overlay has it hidden behind its still, a suspended page would wake), and in a Ctrl walk only for the tab
    /// the walk started from.
    fn ask_thumb(&mut self, tab: &str) {
        if !self.tabs.walking() {
            self.walk_left = false;
        } else if std::mem::replace(&mut self.walk_left, true) {
            return;
        }
        if self.air.phase != Phase::Live || self.suspended.contains(tab) {
            return;
        }
        if let Some(token) = self.thumbs.ask(tab) {
            let tag = self.thumb_tag(tab);
            self.thumbs.tag(token, tag);
            self.web.capture_still(tab, token);
        }
    }

    /// What a tab's page is, for a picture of it: its address and the number of its navigation. A picture is shown
    /// again only for the same tag.
    fn thumb_tag(&self, tab: &str) -> String {
        self.pages
            .get(tab)
            .map(|p| format!("{}#{}", p.committed, p.nav))
            .unwrap_or_default()
    }

    /// While a tab stays in front its picture is taken again now and then, so a good one is kept for when it is
    /// left (the picture taken just before the view hides may come out blank; a blank one is dropped).
    fn refresh_front_thumb(&mut self, now: Instant) {
        if self.tabs.walking() || self.air.phase != Phase::Live {
            return;
        }
        let Some(tab) = self.active().map(str::to_string) else {
            return;
        };
        if !self.has_view(&tab) || self.suspended.contains(&tab) || !self.thumbs.refresh_due(now) {
            return;
        }
        if let Some(token) = self.thumbs.ask(&tab) {
            let tag = self.thumb_tag(&tab);
            self.thumbs.tag(token, tag);
            self.web.capture_still(&tab, token);
        }
    }

    /// The mid-size picture of the tab `id` for the tab switch's slide: taken when its page had the address and
    /// navigation it has now, up to [`crate::thumbs::SLIDE_AGE`] old.
    pub fn slide_picture(&self, id: &str, now: Instant) -> Option<&crate::png_image::Rgba> {
        self.thumbs.slide(id, &self.thumb_tag(id), now)
    }

    /// The switch to the front tab that may be shown as a slide, once (look 9.14C): the tab left and the tab now in
    /// front. Only a switch between two web pages with views (the new one may have just woken).
    pub fn take_switch(&mut self) -> Option<(String, String)> {
        self.switch.take()
    }

    /// The Ctrl walk as the switcher shows it: the used list at the first press and the place the walk is at.
    pub fn walk_view(&self) -> Option<(Vec<String>, usize)> {
        self.tabs.walk_view().map(|(l, at)| (l.to_vec(), at))
    }

    /// The small picture of a tab taken when it was left, and a count that changes with it.
    pub fn thumb_of(&self, id: &str) -> Option<(u64, &crate::png_image::Rgba)> {
        self.thumbs.get(id)
    }

    /// A Ctrl walk is under way: the window looks for Ctrl's release.
    pub fn walking(&self) -> bool {
        self.tabs.walking()
    }

    /// What the window shows now.
    pub fn view(&self) -> ShellView {
        let active = self.active();
        let drag_stale = self.drag_stale();
        let rows = self
            .tabs
            .tabs()
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let page = self.pages.get(&t.id);
                let app_page = self.app_page_of(&t.id);
                let title = match app_page {
                    Some(a) => a.title().to_string(),
                    None => page.map_or(String::new(), tab_title),
                };
                RowView {
                    id: t.id.clone(),
                    title,
                    active: Some(t.id.as_str()) == active,
                    pinned: t.pinned,
                    loading: page.is_some_and(|p| p.loading),
                    offset: if drag_stale {
                        0.0
                    } else {
                        self.drag.offset(&t.id, i) as f32
                    },
                    favicon_gen: page.map_or(0, |p| p.favicon_gen),
                    has_favicon: page.is_some_and(|p| p.favicon.is_some()),
                    sleep: self.sleep_level(&t.id).number(),
                    keep_awake: self.keep_awake.contains(&t.id),
                    can_sleep: self.can_sleep_now(&t.id),
                    app_page,
                    url: page.map_or(String::new(), |p| p.url.clone()),
                    blocked: page.map_or(0, |p| p.blocked),
                }
            })
            .collect();
        let page = self.page();
        // An internal page is the tab's page while it is up (PR 16): the field and the title name it, Back leaves
        // it, and it has no lock and no star.
        let internal = self.internal_page();
        let star = self.star_url().filter(|_| internal.is_none());
        let window_title = match (&page.failed, internal) {
            (_, Some(p)) => p.label().to_string(),
            (Some(_), _) if !page.ready => "The page could not be opened".to_string(),
            _ if page.title.is_empty() => fb_win::names::PRODUCT_TITLE.to_string(),
            _ => page.title.clone(),
        };
        // A page tab has no history of its own (its page is the browser's): no Back, no Forward.
        let can_back = page.can_back;
        let newtab = internal.is_none() && active.is_some_and(|a| self.newtab_covers(a));
        ShellView {
            rows,
            active: active.and_then(|a| self.tabs.index_of(a)),
            address: match internal {
                Some(p) => p.label().to_string(),
                None => shown_address(&page.url).to_string(),
            },
            security: match internal {
                Some(_) => Security::None,
                None => Security::of_page(&page.url, &self.cert_errors),
            },
            loading: page.loading && internal.is_none(),
            can_back,
            can_forward: page.can_forward,
            window_title,
            sidebar: self.sidebar,
            menu: self.menu.as_deref().and_then(|m| self.tabs.index_of(m)),
            // A page tab has no view to hide: an overlay over it counts as covered at once (the centered bar shows
            // once the page is covered), with no still drawn.
            show_still: matches!(self.air.phase, Phase::Still)
                || ((internal.is_some() || newtab) && self.overlay_open()),
            newtab,
            can_star: star.is_some() && self.lib.bookmarks().is_some(),
            starred: star.is_some_and(|u| self.lib.is_bookmarked(&u)),
            // A page tab has no find: the bar left open on a web tab hides while it is in front (review, 2026-12-12).
            find: FindBar {
                open: self.find.open && self.internal_page().is_none(),
                ..self.find.clone()
            },
            downloads_open: self.downloads.is_open(),
            downloads_mark: self.downloads.mark(),
            perm_drawer: {
                let d = self
                    .active()
                    .map(|t| self.perms.drawer(t))
                    .unwrap_or_default();
                self.note_perm_shown(d.open);
                d
            },
            perm_chip: self.active().and_then(|t| self.perms.chip(t)),
            // The site the ad blocking is about: the tab in front, or the web tab used last under a page tab.
            shield: {
                let site = self.site_page();
                self.shield.view(&site.url, site.blocked)
            },
            extensions_open: self.exts.is_open(),
            settings_open: self.settings_open,
            setup_open: self.setup_open,
            ext_popup: self.ext_popup.as_ref().map(|(_, id, _)| id.clone()),
            ext_dialog: self.exts.dialog(),
            ext_bubble: self.bubble.as_ref().map(|(name, _)| name.clone()),
            omni: self.omni == Omni::Open,
            quick: self.quick == Omni::Open,
        }
    }

    /// The downloads and their list.
    pub fn downloads(&self) -> &Downloads {
        &self.downloads
    }

    /// The person looked at the downloads (the popup is open): the button's check mark goes.
    pub fn downloads_seen(&mut self) {
        self.downloads.note_seen();
    }

    /// Changes whenever what [`Shell::records`] gives changes.
    pub fn records_key(&self) -> (u64, Option<i64>) {
        (self.lib.generation(), self.bookmark_menu)
    }

    /// The records the window shows (see [`RecordsView`]).
    pub fn records(&self) -> RecordsView {
        RecordsView {
            suggestions: self.lib.suggestions().to_vec(),
            suggest_selected: self.lib.selected(),
            query: self.lib.suggest_text().to_string(),
            tab_hits: self.lib.tab_hits().to_vec(),
            recent_rows: self.lib.recent_rows(),
            history: self.lib.history().cloned(),
            bookmarks: self.lib.bookmark_rows(),
            bookmark_menu: self
                .bookmark_menu
                .map(|id| {
                    self.lib
                        .bookmark_menu(id)
                        .into_iter()
                        .map(|(_, label)| label)
                        .collect()
                })
                .unwrap_or_default(),
        }
    }

    // ---- tabs ----

    /// Opens a new tab at `url`; `front` brings it to the front. The answer is its id.
    pub fn new_tab(&mut self, url: &str, place: Place, front: bool) -> String {
        let before = self.active().map(str::to_string);
        let id = self.tabs.open(&place, front);
        self.make_view(&id, url, front);
        if front {
            self.front_changed(before.as_deref());
        }
        id
    }

    /// A tab a page opened (a link, `window.open`) beside `tab`, in front: its blank page is live, never the new tab
    /// page. The answer is its id.
    fn new_tab_by_page(&mut self, url: &str, tab: String) -> String {
        self.opening_by_page = true;
        let id = self.new_tab(url, Place::After(tab), true);
        self.opening_by_page = false;
        self.page_opened.insert(id.clone());
        id
    }

    /// The new tab button and Ctrl+T: a blank tab at the end, in front, the address field taking the keys.
    pub fn new_blank_tab(&mut self) -> Vec<UiAct> {
        self.close_menu();
        self.new_tab(START_PAGE, Place::End, true);
        vec![UiAct::FocusAddress]
    }

    /// Fronts the tab `id` (a click on its row).
    pub fn pick(&mut self, id: &str) -> Vec<UiAct> {
        let before = self.active().map(str::to_string);
        if self.tabs.pick(id) {
            self.front_changed(before.as_deref());
            return vec![self.keys_to_front()];
        }
        Vec::new()
    }

    /// Who takes the keys once another tab is in front: a page tab's page, else the page.
    fn keys_to_front(&self) -> UiAct {
        self.internal_page()
            .map_or(UiAct::FocusPage, InternalPage::focus)
    }

    /// Runs `f` for the browsing helper: what it does never hands the keys to the page (a sleeping tab it fronts
    /// would take them once its view is ready). The terminal keeps them (PR 24).
    fn quietly<T>(&mut self, f: impl FnOnce(&mut Self) -> T) -> T {
        let before = self.focus_when_ready.clone();
        let r = f(self);
        if self.focus_when_ready != before {
            self.focus_when_ready = before;
        }
        r
    }

    /// Fronts the tab `id` for the browsing helper; the keys stay where they are. False when it was not fronted.
    pub fn pick_quiet(&mut self, id: &str) -> bool {
        self.quietly(|s| !s.pick(id).is_empty())
    }

    /// A new tab in front at `url` for the browsing helper; the keys stay where they are.
    pub fn new_tab_quiet(&mut self, url: &str) -> String {
        self.quietly(|s| s.new_tab(url, Place::End, true))
    }

    /// Back, forward or reload for the browsing helper; the keys stay where they are.
    pub fn go_quiet(&mut self, nav: Nav) {
        self.quietly(|s| {
            let _ = s.go(nav);
        });
    }

    /// Closes the tab `id` for the browsing helper; the keys stay where they are (Ctrl+Shift+T brings it back).
    pub fn close_tab_quiet(&mut self, id: &str) {
        self.quietly(|s| {
            let _ = s.close_tab(id);
        });
    }

    /// Closes the tab `id` and its view. The last tab is replaced by a fresh one first, so the window
    /// keeps a page.
    pub fn close_tab(&mut self, id: &str) -> Vec<UiAct> {
        if self.tabs.index_of(id).is_none() {
            return Vec::new();
        }
        if self.menu.as_deref() == Some(id) {
            self.close_menu();
        }
        let mut acts = Vec::new();
        if self.tabs.len() == 1 {
            self.new_tab(START_PAGE, Place::End, true);
            acts.push(UiAct::FocusAddress);
        }
        let before = self.active().map(str::to_string);
        let index = self.tabs.index_of(id);
        let pinned = self.tabs.get(id).is_some_and(|t| t.pinned);
        // A page tab in front hands the front back to the tab it was opened from (Max, 2026-12-12).
        let back_to = (before.as_deref() == Some(id))
            .then(|| self.app_tabs.return_to(&self.tabs, id))
            .flatten();
        let Some(mut closed) = self.tabs.close(id) else {
            return acts;
        };
        self.app_tabs.forget(id);
        if let Some(b) = back_to
            && closed.front.as_deref() != Some(b.as_str())
        {
            self.tabs.pick(&b);
            closed.front = Some(b);
        }
        // Closed at the end, once the next front tab has its view: the engine lets the browser go with its
        // last view, and waking a sleeping tab after that would start a whole new one (audit 2026-12-13, 1).
        let had_view = self.has_view(id);
        self.asleep.remove(id);
        if let (Some(index), Some(page)) = (index, self.pages.remove(id)) {
            // A blank tab is not worth bringing back, nor one the engine may not open again (the list
            // holds only what Ctrl+Shift+T can reopen, in this run and the next).
            if let Some(url) = savable(&self.saved_url(id, &page))
                && !url.eq_ignore_ascii_case(START_PAGE)
            {
                push_closed(
                    &mut self.closed,
                    ClosedTab {
                        tab: SavedTab {
                            url,
                            title: saved_title(&page),
                            pinned,
                            awake: self.keep_awake.contains(id),
                            ..SavedTab::default()
                        },
                        index,
                    },
                );
            }
        }
        self.placed.remove(id);
        self.forget_sleep(id);
        if self.ext_tab.as_deref() == Some(id) {
            if self.ext_state.popup_url.is_some() {
                self.web.close_view(&Slot::overlay(id));
            }
            self.ext_tab = None;
        }
        if self.hold_tab.as_deref() == Some(id) {
            self.hold_tab = None;
            self.held_url = None;
        }
        if self.ext_popup.as_ref().is_some_and(|(t, _, _)| t == id) {
            self.close_ext_popup("its tab closed");
        }
        if closed.front_changed {
            self.front_changed(before.as_deref().filter(|b| *b != id));
            if acts.is_empty() {
                acts.push(self.keys_to_front());
            }
        }
        self.perms.tab_closed(id);
        if had_view {
            self.web.close(id);
        }
        acts
    }

    /// Closes the tab at `index`.
    pub fn close_index(&mut self, index: usize) -> Vec<UiAct> {
        match self.tabs.tabs().get(index).map(|t| t.id.clone()) {
            Some(id) => self.close_tab(&id),
            None => Vec::new(),
        }
    }

    /// Pins or unpins the tab `id`.
    pub fn toggle_pin(&mut self, id: &str) {
        if let Some(t) = self.tabs.get(id) {
            let pinned = !t.pinned;
            self.tabs.set_pinned(id, pinned);
            // Pinned tabs never sleep (when the setting says so): a suspended one wakes.
            if pinned && self.sleeper.config().pinned_awake && self.woke_from_level_1(id) {
                self.web.resume(id);
            }
        }
    }

    /// The sidebar's collapse button.
    pub fn toggle_sidebar(&mut self) {
        self.sidebar = self.sidebar.toggled();
    }

    /// The tab in front changed from `before`: the old view hides, the new one is placed and shown (or
    /// stays hidden under an open overlay).
    fn front_changed(&mut self, before: Option<&str>) {
        self.switch = None;
        // A page is drawn in the window now, or a view still waits for the window to draw over one.
        // A tab that showed the new tab page leaves it behind too: its pixels stay under a view shown at once.
        let from_newtab = self.newtab_hidden.take().is_some();
        let over_page =
            self.internal_page().is_some() || self.reveal.take().is_some() || from_newtab;
        // The history page, the bookmark menu and the suggestions belonged to the page before: they close, so
        // the new front page is not left hidden under them.
        self.lib.close_history();
        self.lib.end_suggest();
        // The centered bar belonged to the page before too (a tab it switched to, Ctrl+T from it), and so did the
        // quick message bar.
        self.omni = Omni::Closed;
        self.quick = Omni::Closed;
        // The internal pages are pages of the tab before (PR 16): another tab shows its own page.
        self.close_pages_quiet();
        // The dialog belonged to the page before (its store page): it is cancelled. The added bubble goes too: it
        // covers the page with its still, and the new front page (often the extension's welcome page) must show.
        self.exts.dialog_cancel();
        self.bubble = None;
        self.bookmark_menu = None;
        self.tool_menu = None;
        self.close_ext_popup("another tab in front");
        if let Some(b) = before
            && self.has_view(b)
        {
            self.ask_thumb(b);
            self.set_shown(b, false);
            self.web.set_background(b, true);
            // The find's marks stay with nobody: the old page's go, and the new front page is searched below.
            if self.find.open && !self.find.query.is_empty() {
                self.web.find(b, FindAsk::Stop);
            }
        }
        let Some(now) = self.active().map(str::to_string) else {
            return;
        };
        // A page tab has no view: its page shows in the page area, live (nothing to cover), and the find bar has
        // nothing to search in it.
        if let Some(page) = self.app_page_of(&now) {
            // Its close goes back to the tab it came from, however it came to the front (review, 2026-12-12).
            if let Some(b) = before {
                self.app_tabs.came_from(&now, b);
            }
            self.show_page(self.section_of(page));
            self.air.asked = None;
            self.air.drawn = None;
            self.air.still = None;
            self.air.phase = Phase::Live;
            self.find.matches = None;
            self.find.error = None;
            return;
        }
        // A suspended tab is woken (showing it would too); its idle clock starts again.
        if self.woke_from_level_1(&now) {
            self.web.resume(&now);
        }
        // A sleeping tab gets its view now, at the page area (shown unless an overlay covers the page); its
        // page takes the keys once the view exists.
        let woke = self.wake(&now, !self.overlay_open());
        if woke {
            self.focus_when_ready = Some(now.clone());
        } else {
            // The front page gets the normal memory target, even while an overlay hides it.
            self.web.set_background(&now, false);
            if self.placed.get(&now) != Some(&self.bounds) {
                self.placed.insert(now.clone(), self.bounds);
                self.web.set_bounds(&now, self.bounds);
            }
        }
        // A new front tab starts its own life with the overlays: no still of it exists yet.
        self.air.asked = None;
        self.air.drawn = None;
        self.air.still = None;
        if self.overlay_open() {
            self.air.phase = Phase::Still;
        } else {
            self.air.phase = Phase::Live;
            if !woke {
                // The window draws nothing under a view that shows: shown now, the page tab's pixels would stay
                // under it, and the next tab to open would flash them (Max, 2026-12-12).
                if over_page {
                    self.reveal = Some(Reveal {
                        tab: now.clone(),
                        focus: false,
                        asked: false,
                    });
                } else {
                    self.set_shown(&now, true);
                    self.note_switch(before, &now, false);
                }
            } else if !over_page {
                // A sleeping or restored tab: its view was just made. The slide holds its picture until it shows.
                self.note_switch(before, &now, true);
            }
        }
        // The find bar stays open and searches the new front page (a woken one once its page has loaded).
        self.find.matches = None;
        self.find.error = None;
        if self.find.open && !self.find.query.is_empty() && !woke {
            self.start_find(&now);
        }
    }

    /// A switch from `before` to `now` whose new view was just shown (or made, `woke`): noted for the window's slide
    /// when both are web pages with views, the new one not failed, and no Ctrl walk is under way.
    fn note_switch(&mut self, before: Option<&str>, now: &str, woke: bool) {
        self.switch = None;
        let Some(b) = before else {
            return;
        };
        // A page still loading moves too: the cover goes over whatever its view shows (the old rule waited for a
        // quiet page, which most pages in use are not).
        let quiet = self
            .pages
            .get(now)
            .is_some_and(|p| (p.ready || woke || self.ntp_waiting(now)) && p.failed.is_none());
        if quiet
            && b != now
            && self.has_view(b)
            && self.has_view(now)
            && !self.suspended.contains(b)
            && !self.newtab_covers(now)
            && self.app_page_of(b).is_none()
            && !self.tabs.walking()
        {
            self.switch = Some((b.to_string(), now.to_string()));
        }
    }

    /// Shows or hides the view of the tab `id`, and keeps it in the log of what was shown.
    fn set_shown(&mut self, id: &str, on: bool) {
        let on = self.newtab_gate(id, on);
        self.web.set_visible(id, on);
        self.log_shown(id, on);
    }

    /// Keeps the last [`SHOWN_LOG`] shows and hides of the tabs' views, in order (the e2e reads it: "Get
    /// extensions" never shows another tab on its way to the store's, PR 14).
    fn log_shown(&mut self, id: &str, on: bool) {
        if self.shown_log.len() >= SHOWN_LOG {
            self.shown_log.remove(0);
        }
        self.shown_seq += 1;
        self.shown_log.push((self.shown_seq, id.to_string(), on));
    }

    /// The log of shows and hides: (its number in the run, the tab, shown).
    pub fn shown_log(&self) -> &[(u64, String, bool)] {
        &self.shown_log
    }

    /// The tab `id` has a view (it is open and not asleep).
    /// The new tab page is the web page (and it has not failed): Settings shows its own rows then.
    pub fn web_ntp_active(&self) -> bool {
        self.web_ntp_on()
    }

    /// The new tab page is the web page (and it has not failed).
    fn web_ntp_on(&self) -> bool {
        self.web_ntp && !self.ntp_failed
    }

    /// A blank tab shows the new tab page when it is not held for the start's extensions and no page opened it.
    fn ntp_eligible(&self, id: &str) -> bool {
        self.hold_tab.as_deref() != Some(id)
            && !self.opening_by_page
            && !self.page_opened.contains(id)
            && self.app_page_of(id).is_none()
    }

    /// The address a view is first opened at: the page itself for a blank tab that shows the new tab page.
    fn ntp_first<'a>(&mut self, id: &str, first: &'a str) -> &'a str {
        if self.web_ntp_on() && first.eq_ignore_ascii_case(START_PAGE) && self.ntp_eligible(id) {
            self.ntp_nav.insert(id.to_string(), Instant::now());
            return crate::ntp_page::URL;
        }
        first
    }

    /// Renames the engine's events for the new tab page's address to the blank page (the rest of the shell knows
    /// one blank page, as before), and keeps which tabs are on the page now.
    fn alias_ntp(&mut self, e: WebEvent) -> WebEvent {
        use crate::ntp_page::is_page;
        if !self.web_ntp {
            return e;
        }
        match e {
            WebEvent::Loading { tab, url, nav } if is_page(&url) => WebEvent::Loading {
                tab,
                url: START_PAGE.into(),
                nav,
            },
            WebEvent::Url { tab, url } => {
                if is_page(&url) {
                    // A new document: the bridge's context of an old one is not used.
                    self.ntp_on.insert(tab.clone(), None);
                    WebEvent::Url {
                        tab,
                        url: START_PAGE.into(),
                    }
                } else {
                    self.ntp_on.remove(&tab);
                    self.ntp_nav.remove(&tab);
                    self.ntp_loaded.remove(&tab);
                    WebEvent::Url { tab, url }
                }
            }
            WebEvent::SameDocument { tab, url } if is_page(&url) => WebEvent::SameDocument {
                tab,
                url: START_PAGE.into(),
            },
            WebEvent::Loaded {
                tab,
                url,
                ok,
                status,
                nav,
            } if is_page(&url) => {
                if ok {
                    self.ntp_loaded.insert(tab.clone(), Instant::now());
                } else if !self.ntp_failed {
                    log::warn!(
                        "the new tab page did not load ({status}, {url}): the Slint page is used"
                    );
                    self.ntp_failed = true;
                }
                WebEvent::Loaded {
                    tab,
                    url: START_PAGE.into(),
                    ok,
                    status,
                    nav,
                }
            }
            other => other,
        }
    }

    /// The new tab page's keeping: a blank tab in front that is not on the page yet goes there, and a page that does
    /// not become ready makes the Slint page the fallback. True when something changed.
    fn ntp_sync(&mut self, now: Instant) -> bool {
        if self.ntp_failed && !self.ntp_on.is_empty() {
            for tab in std::mem::take(&mut self.ntp_on).into_keys() {
                if self.has_view(&tab) {
                    self.web.navigate(&tab, START_PAGE);
                }
            }
        }
        if !self.web_ntp_on() {
            return false;
        }
        let mut changed = false;
        if let Some(a) = self.active().map(str::to_string)
            && self
                .pages
                .get(&a)
                .is_some_and(|p| p.url.eq_ignore_ascii_case(START_PAGE))
            && self.ntp_eligible(&a)
            && self.has_view(&a)
            && !self.ntp_on.contains_key(&a)
            && !self.ntp_nav.contains_key(&a)
        {
            self.ntp_nav.insert(a.clone(), now);
            self.web.navigate(&a, crate::ntp_page::URL);
            changed = true;
        }
        let late =
            |at: &Instant, ms: u64| now.saturating_duration_since(*at) >= Duration::from_millis(ms);
        let ready_late = self.ntp_loaded.values().any(|at| late(at, NTP_READY_MS));
        let load_late = self
            .ntp_nav
            .iter()
            .any(|(t, at)| !self.ntp_on.contains_key(t) && late(at, NTP_LOAD_MS));
        if ready_late || load_late {
            log::warn!(
                "the new tab page did not answer in time (loaded: {}): the Slint page is used",
                !ready_late
            );
            self.ntp_failed = true;
            self.ntp_nav.clear();
            self.ntp_loaded.clear();
            // The views on the page go back to the blank page: the Slint page covers them now.
            for tab in std::mem::take(&mut self.ntp_on).into_keys() {
                if self.has_view(&tab) {
                    self.web.navigate(&tab, START_PAGE);
                }
            }
            changed = true;
        }
        changed
    }

    /// The page said it is ready.
    pub fn ntp_ready(&mut self, tab: &str) {
        self.ntp_loaded.remove(tab);
        self.ntp_nav.remove(tab);
        // The page has painted: its picture is taken soon, so a switch away from it (or to it) has a real one.
        if self.active() == Some(tab) {
            self.thumbs.poke(Instant::now());
        }
    }

    /// The tab `id` shows the web new tab page and the page has not said it is ready yet (a view just made, or still
    /// loading). Its slide waits for the page like a woken tab's.
    pub fn ntp_waiting(&self, id: &str) -> bool {
        self.web_ntp_on() && (self.ntp_nav.contains_key(id) || self.ntp_loaded.contains_key(id))
    }

    /// The messages the page sent that the window has not handled yet (tab, text).
    pub fn take_ntp_inbox(&mut self) -> Vec<(String, String)> {
        std::mem::take(&mut self.ntp_inbox)
    }

    /// The tabs on the page whose bridge has spoken.
    pub fn ntp_tabs(&self) -> Vec<String> {
        self.ntp_on
            .iter()
            .filter(|(_, c)| c.is_some())
            .map(|(t, _)| t.clone())
            .collect()
    }

    /// The web page is in use (served, and it has not failed).
    pub fn ntp_in_use(&self) -> bool {
        self.web_ntp_on()
    }

    /// Gives the page `js` to run in the bridge's world: only a tab that is on the page, with the context it spoke
    /// from.
    pub fn ntp_reply(&mut self, tab: &str, js: &str) {
        if let Some(Some(context)) = self.ntp_on.get(tab).copied() {
            self.web.bridge_reply(tab, context, js);
        }
    }

    /// The page's search box or a typed address: the address bar's rule (a search for text, `http` and `https`
    /// only) in the tab that asked. Nothing else opens.
    pub fn ntp_open_text(&mut self, tab: &str, text: &str) -> Vec<UiAct> {
        if !self.ntp_on.contains_key(tab) {
            return Vec::new();
        }
        match address_or_search(text).ok().and_then(|u| from_records(&u)) {
            Some(url) => {
                self.go_to(tab, &url);
                vec![UiAct::FocusPage]
            }
            None => Vec::new(),
        }
    }

    /// A click on one of the page's tiles: an address from the records (`http` and `https` only).
    pub fn ntp_open_url(&mut self, tab: &str, url: &str) -> Vec<UiAct> {
        if !self.ntp_on.contains_key(tab) {
            return Vec::new();
        }
        match from_records(url) {
            Some(url) => {
                self.go_to(tab, &url);
                vec![UiAct::FocusPage]
            }
            None => Vec::new(),
        }
    }

    /// The page shows: the most visited sites are asked for again.
    pub fn ntp_refresh_tiles(&mut self) {
        self.lib.ask_tiles();
    }

    /// The tab `id` shows the new tab page: it is in front, a web tab at the blank page, not held for the start's
    /// extensions and not opened by a page. Its view stays hidden; the Slint page is drawn instead.
    fn newtab_covers(&self, id: &str) -> bool {
        !self.web_ntp_on()
            && self.active() == Some(id)
            && self.app_page_of(id).is_none()
            && self
                .pages
                .get(id)
                .is_some_and(|p| p.url.eq_ignore_ascii_case(START_PAGE))
            && self.hold_tab.as_deref() != Some(id)
            && !self.page_opened.contains(id)
            && !self.opening_by_page
    }

    /// A view made for `id` at `first` (the address its first load opens) is kept from showing: `first` is the
    /// blank page of a tab not held and not opened by a page, and it is to be in front (`front`).
    fn newtab_blocks(&mut self, id: &str, first: &str, front: bool) -> bool {
        let blocks = front
            && !self.web_ntp_on()
            && first.eq_ignore_ascii_case(START_PAGE)
            && self.hold_tab.as_deref() != Some(id)
            && !self.opening_by_page
            && !self.page_opened.contains(id);
        if blocks {
            self.set_newtab_hidden(id);
        }
        blocks
    }

    /// The new tab page is up for `id`: the tiles are asked for again (a fresh list each time it shows).
    fn set_newtab_hidden(&mut self, id: &str) {
        if self.newtab_hidden.as_deref() != Some(id) {
            self.lib.ask_tiles();
            self.newtab_hidden = Some(id.to_string());
        }
    }

    /// A click on a tile of the new tab page: the tab in front goes to the site's address (from the records: a web
    /// page only).
    pub fn open_tile(&mut self, url: &str) -> Vec<UiAct> {
        let (Some(url), Some(id)) = (from_records(url), self.active().map(str::to_string)) else {
            return Vec::new();
        };
        if !self.newtab_covers(&id) {
            return Vec::new();
        }
        self.go_to(&id, &url);
        vec![UiAct::FocusPage]
    }

    /// A show of the view of `id` is turned into a hide while the new tab page covers it (the page is Slint's).
    fn newtab_gate(&mut self, id: &str, on: bool) -> bool {
        if on && self.newtab_covers(id) {
            self.set_newtab_hidden(id);
            return false;
        }
        on
    }

    /// Keeps the front blank tab's view hidden under the new tab page, and gives the view back (through the reveal,
    /// once the window has drawn the page area without the new tab page) when the tab left the blank page.
    fn newtab_sync(&mut self) -> bool {
        self.page_opened.retain(|id| self.pages.contains_key(id));
        let want = self
            .active()
            .filter(|a| self.newtab_covers(a))
            .map(str::to_string);
        match want {
            Some(a) => {
                if self.newtab_hidden.as_deref() != Some(a.as_str()) {
                    if self.has_view(&a) {
                        self.web.set_visible(&a, false);
                        self.log_shown(&a, false);
                    }
                    self.set_newtab_hidden(&a);
                    return true;
                }
            }
            None => {
                // An overlay open over the page waits: the show comes after it.
                if self.newtab_hidden.is_some() && !self.overlay_open() {
                    let h = self.newtab_hidden.take().unwrap_or_default();
                    if self.active() == Some(h.as_str())
                        && self.has_view(&h)
                        && self.app_page_of(&h).is_none()
                        && self.reveal.is_none()
                    {
                        self.reveal = Some(Reveal {
                            tab: h,
                            focus: false,
                            asked: false,
                        });
                    }
                    return true;
                }
            }
        }
        false
    }

    fn has_view(&self, id: &str) -> bool {
        self.pages.contains_key(id) && !self.asleep.contains(id)
    }

    // ---- the drag in the sidebar ----

    /// A press on the row at `index`, the pointer at `y` along the sidebar; `top` is where the first row
    /// starts. The tab comes to the front at once; a move past the slop carries it.
    pub fn drag_press(&mut self, index: usize, y: f64, top: f64) -> Vec<UiAct> {
        let Some(tab) = self.tabs.tabs().get(index).cloned() else {
            return Vec::new();
        };
        let pinned = self.tabs.pinned_count();
        let (first, count) = if tab.pinned {
            (0, pinned)
        } else {
            (pinned, self.tabs.len() - pinned)
        };
        let lanes = row_lanes(self.tabs.len(), top);
        self.drag
            .press(&tab.id, index, y, lanes, row_span(first, count, top), false);
        self.drag_ids = self.tab_ids();
        self.pick(&tab.id)
    }

    pub fn drag_move(&mut self, y: f64) {
        if self.drag_stale() {
            self.drag.cancel();
            return;
        }
        self.drag.moved(y);
    }

    /// The press ended: a carried tab lands at its slot.
    pub fn drag_release(&mut self) {
        if self.drag_stale() {
            self.drag.cancel();
            return;
        }
        if let Release::Drop { id, slot } = self.drag.release() {
            self.tabs.reorder(&id, slot);
        }
    }

    /// The press ended with no release (the grab was lost, audit 2026-12-07, finding 20): nothing moves and the
    /// carry ends.
    pub fn drag_cancel(&mut self) {
        self.drag.cancel();
    }

    /// The tab ids in the sidebar's order.
    fn tab_ids(&self) -> Vec<String> {
        self.tabs.tabs().iter().map(|t| t.id.clone()).collect()
    }

    /// A tab opened, closed or moved while a tab was pressed (a page's `window.open`, a script's `window.close`, an
    /// extension's `tabs.create`): the carry's lanes and slot are in terms of the old list, so it is cancelled
    /// rather than dropping the tab one slot off (audit 2026-12-06, 46).
    fn drag_stale(&self) -> bool {
        self.drag.carry().is_some()
            && (self.drag_ids.len() != self.tabs.len()
                || self
                    .tabs
                    .tabs()
                    .iter()
                    .zip(&self.drag_ids)
                    .any(|(t, id)| t.id != *id))
    }

    /// The id of the tab being carried (a live carry), for the rows' motion.
    pub fn carry_id(&self) -> Option<&str> {
        self.drag.carry().filter(|c| c.live).map(|c| c.id.as_str())
    }

    /// A tab is being carried.
    pub fn dragging(&self) -> bool {
        self.drag.carry().is_some_and(|c| c.live)
    }

    // ---- the menu over the page ----

    /// Opens the tab menu for the tab `id`, over the live page.
    pub fn open_menu(&mut self, id: &str, now: Instant) {
        if self.tabs.index_of(id).is_none() {
            return;
        }
        self.menu_opens();
        self.menu = Some(id.to_string());
        self.tool_menu = None;
        self.follow_overlay(now);
    }

    /// Closes the menu: the page comes back live.
    pub fn close_menu(&mut self) {
        if self.menu.take().is_some() {
            self.follow_overlay(Instant::now());
        }
    }

    /// A row of the menu was picked: the menu closes, then the row acts on its tab.
    pub fn menu_pick(&mut self, item: MenuItem) -> Vec<UiAct> {
        let Some(id) = self.menu.clone() else {
            return Vec::new();
        };
        self.close_menu();
        match item {
            MenuItem::NewTab => self.new_blank_tab(),
            MenuItem::Reload => {
                self.reload(&id);
                Vec::new()
            }
            MenuItem::Pin => {
                self.toggle_pin(&id);
                Vec::new()
            }
            MenuItem::Close => self.close_tab(&id),
            MenuItem::Sleep => {
                self.sleep_now(&id, Instant::now());
                Vec::new()
            }
            MenuItem::KeepAwake => {
                self.toggle_keep_awake(&id);
                Vec::new()
            }
        }
    }

    /// Who takes the keys when the tab in front changed: the address field for a blank page, else the page.
    /// A probe tab waiting on `about:blank` counts as the address it waits to open.
    fn focus_front(&self) -> UiAct {
        if let Some(page) = self.internal_page() {
            return page.focus();
        }
        let held = self
            .held_url
            .as_deref()
            .filter(|_| self.hold_tab.as_deref() == self.active());
        let url = held.unwrap_or(&self.page().url);
        if url.eq_ignore_ascii_case(START_PAGE) {
            UiAct::FocusAddress
        } else {
            UiAct::FocusPage
        }
    }

    /// An overlay is open over the page: the menu, the suggestions, the history page or the bookmark menu. A
    /// tooltip is not one (PR 23): it shows in a small window of its own above the page's view
    /// (`tip_window.rs`), so the page stays live under it.
    fn overlay_open(&self) -> bool {
        self.other_overlay_open() || self.bubble.is_some()
    }

    /// The overlays open now, by name (the popup log says which one closed a popup).
    fn overlay_names(&self) -> Vec<&'static str> {
        [
            (self.omni != Omni::Closed, "centered bar"),
            (self.quick_covers(), "quick message bar"),
            (self.lib.suggesting(), "suggestions"),
            (self.exts.dialog_open(), "dialog"),
            (self.bubble.is_some(), "bubble"),
        ]
        .into_iter()
        .filter_map(|(on, name)| on.then_some(name))
        .collect()
    }

    /// An overlay other than the added bubble is open.
    fn other_overlay_open(&self) -> bool {
        // The centered bar is a window of its own over the live page (`omni_window.rs`): it covers nothing, and the list
        // it shows is its own, not the toolbar field's. The menus are too (`menu_window.rs`): the page stays live
        // and keeps moving under them.
        self.quick_covers()
            || (self.lib.suggesting() && self.omni == Omni::Closed)
            || self.exts.dialog_open()
    }

    /// A menu opened: a toolbar popup gives way to it (one thing over the page at a time).
    fn menu_opens(&mut self) {
        // The added bubble gives way too (it covers the page with its still).
        self.bubble = None;
        if self.ext_popup.is_some() {
            self.close_ext_popup("a menu opened");
        }
    }

    /// Moves the front tab's view toward what the overlays want (spec section 3).
    fn follow_overlay(&mut self, now: Instant) {
        // Another overlay ends the added bubble: the bubble's catch of clicks on the page area must never sit over
        // the extensions page, a menu or the dialog.
        if self.bubble.is_some() && self.other_overlay_open() {
            self.bubble = None;
        }
        let Some(active) = self.active().map(str::to_string) else {
            return;
        };
        // A page tab has no view to cover: the Slint overlays draw over its Slint page as they are.
        if self.app_page_of(&active).is_some() {
            self.air.phase = Phase::Live;
            self.air.still = None;
            self.air.asked = None;
            self.air.drawn = None;
            return;
        }
        // The new tab page has no view to cover either: the overlays draw over it as they are.
        if self.newtab_covers(&active) {
            self.air.phase = Phase::Live;
            self.air.still = None;
            self.air.asked = None;
            self.air.drawn = None;
            return;
        }
        let want = if self.overlay_open() {
            // A popup is a view of its own above the page: it would stay over the Slint overlay.
            if self.ext_popup.is_some() {
                let why = format!("an overlay opened ({})", self.overlay_names().join(", "));
                self.close_ext_popup(&why);
            }
            WebShow::Still
        } else {
            WebShow::Live
        };
        self.air.token += 1;
        let (phase, acts) = step(self.air.phase, want, self.air.token);
        self.air.phase = phase;
        self.apply_air(&active, &acts, now);
    }

    fn apply_air(&mut self, tab: &str, acts: &[fb_web::url::Act], now: Instant) {
        use fb_web::url::Act;
        for a in acts {
            match a {
                Act::Show => self.set_shown(tab, true),
                Act::Hide => self.set_shown(tab, false),
                Act::Capture(t) => {
                    self.air.asked = Some(now);
                    self.air.last_ask = Some((*t, now));
                    self.air.late = false;
                    self.web.capture_still(tab, *t);
                }
                Act::DropStill => {
                    self.air.still = None;
                    self.air.asked = None;
                    self.air.drawn = None;
                }
            }
        }
    }

    /// The still arrived (or could not be taken). A picture is decoded in the window first, the view still shown;
    /// the window then covers the page area with it and hides the view ([`Shell::hide_behind_still`]). With none
    /// the view hides now.
    fn still_arrived(&mut self, tab: &str, token: u64, png: Option<Vec<u8>>) {
        self.log_still_time(token, png.as_ref().map(Vec::len));
        self.take_still(tab, token, png);
    }

    /// How long the still `token` took (ms since its ask), for the log and the e2e (PR 23): Max's 4K screen gave up
    /// on every still at the old 250 ms time-out, and nothing said how long they took.
    fn log_still_time(&mut self, token: u64, bytes: Option<usize>) {
        let Some((t, at)) = self.air.last_ask else {
            return;
        };
        if t != token {
            return;
        }
        let ms = u64::try_from(at.elapsed().as_millis()).unwrap_or(u64::MAX);
        let b = self.bounds;
        match bytes {
            Some(n) if ms >= CAPTURE_LATE_MS => log::info!(
                "the page's still came after {ms} ms ({} x {} px, {} KiB)",
                b.w,
                b.h,
                n / 1024
            ),
            Some(n) => log::debug!("the page's still came after {ms} ms ({} KiB)", n / 1024),
            None => log::info!("the engine gave no still after {ms} ms"),
        }
        if self.air.times.len() >= STILL_TIMES_KEPT {
            self.air.times.remove(0);
        }
        self.air.times.push((ms, bytes));
    }

    /// The token of the last still asked for (None before the first): the e2e checks that a tooltip asks for none.
    pub fn last_still_ask(&self) -> Option<u64> {
        self.air.last_ask.map(|a| a.0)
    }

    /// The e2e's late still (PR 23): each still the engine gives is held back `ms` before the shell takes it, as on
    /// a screen where the capture is slow (0: as it comes).
    pub fn hold_stills(&mut self, ms: u64) {
        self.air.hold = (ms > 0).then(|| Duration::from_millis(ms));
    }

    /// The held stills whose time came go on (see [`Shell::hold_stills`]). True when one did.
    fn release_stills(&mut self, now: Instant) -> bool {
        let (due, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut self.air.held)
            .into_iter()
            .partition(|h| h.0 <= now);
        self.air.held = kept;
        let any = !due.is_empty();
        for (_, tab, token, png) in due {
            self.still_arrived(&tab, token, png);
        }
        any
    }

    /// The last stills' times: (ms from the ask, bytes or None when the engine gave none), oldest first.
    pub fn still_times(&self) -> &[(u64, Option<usize>)] {
        &self.air.times
    }

    fn take_still(&mut self, tab: &str, token: u64, png: Option<Vec<u8>>) {
        if self.active() != Some(tab) {
            return;
        }
        if let Some((phase, acts)) = fb_web::url::captured(self.air.phase, token, png.is_some()) {
            let now = Instant::now();
            self.air.phase = phase;
            self.air.asked = None;
            self.air.drawn = matches!(phase, Phase::Covering(_)).then_some(now);
            self.air.cover_wait = None;
            self.air.still = png;
            self.air.still_gen += 1;
            if phase == Phase::Still {
                self.log_hide("no-picture");
                self.uncovered_hide = true;
            }
            let tab = tab.to_string();
            self.apply_air(&tab, &acts, now);
        }
    }

    /// The still decoded and waiting under the view, by its token: the window covers the page area with it and
    /// hides the view ([`Shell::hide_behind_still`]).
    pub fn covering(&self) -> Option<u64> {
        match self.air.phase {
            Phase::Covering(t) => Some(t),
            _ => None,
        }
    }

    /// The window is still making the still `token`'s picture (a blurred background, `still_blur.rs`): the view waits
    /// up to `wait` from the still's arrival, not [`COVER_TIMEOUT_MS`], before it hides anyway. An older still, or
    /// none in wait, changes nothing.
    pub fn cover_wait(&mut self, token: u64, wait: Duration) {
        if self.air.phase == Phase::Covering(token) {
            self.air.cover_wait = Some(wait);
        }
    }

    /// The window has the still `token` decoded and (when `covered`) shown in its cover over the page area: the
    /// view is told to hide now, and the window draws the still in its place in the frames that follow. True when
    /// the view hid (an older still, or one after the overlay closed, is ignored).
    pub fn hide_behind_still(&mut self, token: u64, covered: bool) -> bool {
        self.hide_over_still(token, if covered { "covered" } else { "uncovered" })
    }

    fn hide_over_still(&mut self, token: u64, how: &'static str) -> bool {
        let Some((phase, acts)) = fb_web::url::painted(self.air.phase, token) else {
            return false;
        };
        let Some(tab) = self.active().map(str::to_string) else {
            return false;
        };
        self.air.phase = phase;
        self.air.drawn = None;
        self.log_hide(how);
        self.apply_air(&tab, &acts, Instant::now());
        true
    }

    /// The view hid with no cover and no window pass that draws the page area again (the time-out in
    /// [`Shell::tick`], or no picture) since the last ask: the window draws it again now. Cleared by the ask.
    pub fn take_uncovered_hide(&mut self) -> bool {
        std::mem::take(&mut self.uncovered_hide)
    }

    /// Notes when (wall clock, ms) and how the front view hid behind its still, for the e2e (PR 15): "covered"
    /// (the still decoded and its cover shown first), "uncovered" (decoded, but no cover could be shown),
    /// "timeout" (the window did not take the still in time) or "no-picture".
    fn log_hide(&mut self, how: &'static str) {
        let ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));
        if self.hide_log.len() >= HIDE_LOG {
            self.hide_log.remove(0);
        }
        self.hide_log.push((ms, how));
    }

    /// The last hides of the front view behind its still: (wall clock ms, how), see [`Shell::log_hide`].
    pub fn hide_log(&self) -> &[(u64, &'static str)] {
        &self.hide_log
    }

    // ---- the browsing helper (PR 18) ----

    /// Runs the helper's fixed script `js` in the page of the tab `tab`; the answer comes back by `id` (from
    /// [`HELPER_IDS`] up) through [`Shell::take_helper`].
    pub fn helper_script(&mut self, tab: &str, id: u64, js: &str) {
        self.web.run_view_script(&Slot::page(tab), id, js);
    }

    /// Asks for a picture of the page of the tab `tab`; it comes back by `token` (from [`HELPER_IDS`] up). The
    /// view and the still's phases are not touched.
    pub fn helper_still(&mut self, tab: &str, token: u64) {
        self.web.capture_still(tab, token);
    }

    /// Calls a DevTools Protocol method of the page of the tab `tab` for the helper's actions (PR 24); the answer comes
    /// back by `id` (from [`HELPER_IDS`] up) through [`Shell::take_helper`].
    pub fn helper_cdp(&mut self, tab: &str, id: u64, method: &str, params: &str) {
        self.web.cdp(tab, id, method, params);
    }

    /// Calls a DevTools Protocol method of the front tab's page for the quick bar's page colour (`quick_tone.rs`); the
    /// answer comes back by `id` (from [`TONE_IDS`] up) through [`Shell::take_tone`]. The tab asked, or None with no
    /// tab.
    pub fn tone_cdp(&mut self, id: u64, method: &str, params: &str) -> Option<String> {
        let tab = self.active()?.to_string();
        self.web.cdp(&tab, id, method, params);
        Some(tab)
    }

    /// The quick bar's page colour answers that came since the last call.
    pub fn take_tone(&mut self) -> Vec<(u64, Result<String, String>)> {
        std::mem::take(&mut self.tone_done)
    }

    /// The helper's answers that came since the last call.
    pub fn take_helper(&mut self) -> Vec<HelperDone> {
        std::mem::take(&mut self.helper_done)
    }

    /// Sends the tab in front to `url` (an address the caller checked). False with no tab.
    pub fn helper_navigate(&mut self, url: &str) -> bool {
        let Some(id) = self.active().map(str::to_string) else {
            return false;
        };
        self.go_to(&id, url);
        true
    }

    // ---- the address bar and navigation ----

    /// The address field's Enter: an address or a search, in the tab in front. Text that may not open
    /// (`javascript:`, `file:`) is refused and changes nothing. True when the page goes somewhere.
    pub fn submit_address(&mut self, text: &str) -> bool {
        let picked = self.lib.selected().and_then(|i| self.lib.pick(i));
        self.end_suggest();
        let picked = match picked {
            Some(Picked::Tab(id)) => return !self.pick(&id).is_empty(),
            Some(Picked::Url(u)) => Some(u),
            None => None,
        };
        // Enter on the internal page's own name, untouched (the field shows it while the page is up), keeps the page.
        // Typed text is a search even when it is the name ("history" on the History page).
        if picked.is_none()
            && !self.typed_over_page
            && self
                .internal_page()
                .is_some_and(|p| text.trim() == p.label())
        {
            return true;
        }
        // A picked suggestion is an address from the records, as a click on it takes it (`from_records`): never the
        // typed text's rule, whose length cap refused a visited address over 2048 characters (audit 2026-12-06, 39).
        let url = match picked {
            Some(u) => match from_records(&u) {
                Some(u) => u,
                None => return false,
            },
            None => match address_or_search(text) {
                Ok(u) => u,
                Err(e) => {
                    log::info!("the address was refused: {e:?}");
                    return false;
                }
            },
        };
        let Some(id) = self.active().map(str::to_string) else {
            return false;
        };
        self.go_to(&id, &url);
        true
    }

    /// Sends the tab `id` to `url`. While the probe tab waits for the extension, the new address replaces
    /// the held one, so the engine's answer does not overwrite it.
    fn go_to(&mut self, id: &str, url: &str) {
        // A page tab that goes somewhere (its address field, a bookmark, a history row) becomes a web tab in its
        // place: the browser's page has no view to send.
        if self.app_page_of(id).is_some() {
            self.page_tab_goes(id, url);
            return;
        }
        if self.hold_tab.as_deref() == Some(id)
            && let Some(held) = &mut self.held_url
        {
            *held = url.to_string();
            return;
        }
        if let Some(p) = self.pages.get_mut(id) {
            p.url = url.to_string();
        }
        self.web.navigate(id, url);
    }

    /// The page tab `id` becomes a web tab at `url`: a new tab takes its place (pinned as it was, in front when it
    /// was), and the page tab goes. It is not kept for Ctrl+Shift+T (it was the browser's page, not a site).
    fn page_tab_goes(&mut self, id: &str, url: &str) {
        let front = self.active() == Some(id);
        let pinned = self.tabs.get(id).is_some_and(|t| t.pinned);
        let at = self.tabs.index_of(id);
        let new = self.new_tab(url, Place::After(id.to_string()), front);
        self.app_tabs.forget(id);
        self.tabs.close(id);
        if pinned {
            // Pinning puts it at the end of the pinned group: it goes back to the page tab's place among them.
            self.tabs.set_pinned(&new, true);
            if let Some(at) = at {
                self.tabs.reorder(&new, at);
            }
        }
        if self.menu.as_deref() == Some(id) {
            self.close_menu();
        }
        if front {
            self.focus_when_ready = Some(new);
        }
    }

    /// A second launch's address: a new tab at the end, in front, its page taking the keys once it exists.
    pub fn open_handed(&mut self, url: &str) -> Vec<UiAct> {
        self.close_menu();
        let id = self.new_tab(url, Place::End, true);
        self.focus_when_ready = Some(id);
        vec![UiAct::FocusPage]
    }

    // ---- the session ----

    /// The address a tab is saved with: the one its page is at (not one still loading), else the one asked
    /// for; the probe tab's held address while it waits.
    fn saved_url(&self, id: &str, p: &PageState) -> String {
        if self.hold_tab.as_deref() == Some(id)
            && let Some(held) = &self.held_url
        {
            return held.clone();
        }
        if p.committed.is_empty() {
            p.url.clone()
        } else {
            p.committed.clone()
        }
    }

    /// What is saved now: the tabs in order, the tab in front, the sidebar and the closed tabs.
    pub fn session(&self) -> Session {
        let tabs = self
            .tabs
            .tabs()
            .iter()
            .filter_map(|t| {
                if let Some(page) = self.app_page_of(&t.id) {
                    return Some(SavedTab {
                        url: page.saved_url().to_string(),
                        title: page.title().to_string(),
                        pinned: t.pinned,
                        ..SavedTab::default()
                    });
                }
                let p = self.pages.get(&t.id)?;
                // An address over the reader's cap is saved as its origin when that can open, so the tab
                // comes back. Any other address is saved as it is (the restore parses and checks it), so
                // this runs on every change without a parse per tab.
                let url = self.saved_url(&t.id, p);
                let url = if url.chars().count() > URL_MAX {
                    savable(&url).unwrap_or(url)
                } else {
                    url
                };
                // Kept with the tab so a sleeping one comes back with its icon and colour, but only when the
                // icon was read on the site the tab is saved at (a late icon of the site it came from stays out).
                let icon_ok = p.favicon.is_some() && icon_site_matches(&p.favicon_url, &url);
                Some(SavedTab {
                    awake: self.keep_awake.contains(&t.id),
                    icon: p
                        .favicon
                        .as_ref()
                        .filter(|b| icon_ok && b.len() <= ICON_MAX)
                        .cloned(),
                    icon_url: if icon_ok {
                        p.favicon_url.clone()
                    } else {
                        String::new()
                    },
                    tint: if p.favicon.is_some() && !icon_ok {
                        None
                    } else {
                        p.tint
                    },
                    url,
                    title: saved_title(p),
                    pinned: t.pinned,
                })
            })
            .collect();
        Session {
            tabs,
            active: self
                .active()
                .and_then(|a| self.tabs.index_of(a))
                .unwrap_or(0),
            sidebar: self.sidebar,
            closed: self.closed.clone(),
        }
    }

    /// The closed tabs, oldest first.
    pub fn closed(&self) -> &[ClosedTab] {
        &self.closed
    }

    /// The tab `id` sleeps (no view yet).
    pub fn is_asleep(&self, id: &str) -> bool {
        self.asleep.contains(id)
    }

    /// How deep the tab `id` sleeps.
    pub fn sleep_level(&self, id: &str) -> Level {
        if self.asleep.contains(id) {
            Level::Discarded
        } else if self.suspended.contains(id) {
            Level::Suspended
        } else {
            Level::Awake
        }
    }

    /// The person keeps the tab `id` awake.
    pub fn kept_awake(&self, id: &str) -> bool {
        self.keep_awake.contains(id)
    }

    /// The tab `id`'s page plays sound.
    pub fn playing(&self, id: &str) -> bool {
        self.audio.contains(id)
    }

    /// When tabs sleep.
    pub fn sleep_config(&self) -> &SleepConfig {
        self.sleeper.config()
    }

    /// Why the tab `id` does not sleep now (None: it may).
    pub fn sleep_guard(&self, id: &str) -> Option<fb_tabs::sleep::Guard> {
        let f = self.sleep_facts(id)?;
        fb_tabs::sleep::guard(self.sleeper.config(), &f)
    }

    /// Ctrl+Shift+T: the tab closed last opens again where it stood, in front, with its pinned flag. Its old
    /// title shows until the page says its own.
    pub fn reopen_closed(&mut self) -> Vec<UiAct> {
        let Some(c) = self.closed.pop() else {
            return Vec::new();
        };
        self.close_menu();
        let id = self.new_tab(&c.tab.url, Place::End, true);
        if c.tab.pinned {
            self.tabs.set_pinned(&id, true);
        }
        if c.tab.awake {
            self.keep_awake.insert(id.clone());
        }
        self.tabs.reorder(&id, c.index);
        if let Some(p) = self.pages.get_mut(&id) {
            p.title = c.tab.title;
        }
        self.focus_when_ready = Some(id);
        vec![UiAct::FocusPage]
    }

    /// Back, forward, reload and stop of the tab in front. A page tab (Settings, History, Downloads) has none of
    /// them: its page is the browser's own. The answer says who takes the keys.
    pub fn go(&mut self, nav: Nav) -> Vec<UiAct> {
        let Some(id) = self.active().map(str::to_string) else {
            return Vec::new();
        };
        if self.app_page_of(&id).is_some() {
            return Vec::new();
        }
        match nav {
            Nav::Reload => self.reload(&id),
            _ => self.web.go(&id, nav),
        }
        Vec::new()
    }

    /// The internal page open over the page area, if any.
    pub fn internal_page(&self) -> Option<InternalPage> {
        if self.lib.history_open() {
            Some(InternalPage::History)
        } else if self.downloads.is_open() {
            Some(InternalPage::Downloads)
        } else if self.shield.is_open() {
            Some(InternalPage::Shield)
        } else if self.exts.is_open() {
            Some(InternalPage::Extensions)
        } else if self.settings_open {
            Some(InternalPage::Settings)
        } else if self.setup_open {
            Some(InternalPage::Setup)
        } else {
            None
        }
    }

    /// Every internal page flag goes down (the front tab changed, or another page shows in its tab). The answer is
    /// the one that was up.
    fn close_pages_quiet(&mut self) -> Option<InternalPage> {
        let was = self.internal_page();
        self.typed_over_page = false;
        self.lib.close_history();
        self.downloads.set_open(false);
        self.shield.set_open(false);
        self.exts.set_open(false);
        self.settings_open = false;
        self.setup_open = false;
        was
    }

    /// The internal page `page` shows in the page area (its tab is in front): its flag goes up, the others down.
    fn show_page(&mut self, page: InternalPage) {
        if self.internal_page() == Some(page) {
            return;
        }
        self.close_pages_quiet();
        match page {
            InternalPage::History => self.lib.open_history(),
            InternalPage::Downloads => self.downloads.set_open(true),
            InternalPage::Shield => self.shield.set_open(true),
            InternalPage::Extensions => self.exts.set_open(true),
            InternalPage::Settings => self.settings_open = true,
            InternalPage::Setup => self.setup_open = true,
        }
        if AppPage::of(page) == AppPage::Settings {
            self.last_section = page;
        }
    }

    /// The browser's own page the tab `id` shows (a page tab); None for a web tab.
    pub fn app_page_of(&self, id: &str) -> Option<AppPage> {
        self.app_tabs.kind_of(id)
    }

    /// The tab of the browser's page `page`, when it is open.
    pub fn app_tab(&self, page: AppPage) -> Option<&str> {
        self.app_tabs.id_of(page)
    }

    /// The internal page a page tab shows when it comes to the front: the settings tab its section shown last.
    fn section_of(&self, page: AppPage) -> InternalPage {
        match page {
            AppPage::History => InternalPage::History,
            AppPage::Downloads => InternalPage::Downloads,
            AppPage::Settings => self.last_section,
            AppPage::Setup => InternalPage::Setup,
        }
    }

    /// Opens the internal page `page` in its tab (Max, 2026-12-12): the tab is made after the tab in front, or
    /// switched to when it is open (one tab per page). The settings tab shows the section asked for. Its button, its
    /// key and the settings page's list all come here.
    fn open_page(&mut self, page: InternalPage) -> Vec<UiAct> {
        self.close_menu();
        self.close_bookmark_menu();
        self.end_suggest();
        if AppPage::of(page) == AppPage::Settings {
            self.last_section = page;
        }
        let before = self.active().map(str::to_string);
        let opened = self
            .app_tabs
            .open_or_switch(&mut self.tabs, AppPage::of(page));
        if opened.front_changed {
            self.front_changed(before.as_deref());
        } else {
            self.show_page(page);
        }
        vec![page.focus()]
    }

    /// The page's own close (its X, Escape on it): its tab closes, and the front goes back to the tab it was opened
    /// from.
    fn close_page(&mut self, page: AppPage) -> Vec<UiAct> {
        match self.app_tab(page).map(str::to_string) {
            Some(id) => self.close_tab(&id),
            None => Vec::new(),
        }
    }

    /// The tab whose site the ad blocking is about: the tab in front, or under a page tab the web tab used last.
    fn site_tab(&self) -> Option<String> {
        let active = self.active()?;
        if self.app_page_of(active).is_none() {
            return Some(active.to_string());
        }
        self.tabs
            .mru()
            .iter()
            .find(|id| self.app_page_of(id).is_none() && self.tabs.index_of(id).is_some())
            .cloned()
    }

    /// The page of [`Shell::site_tab`] (an empty one when there is none).
    fn site_page(&self) -> &PageState {
        match self.site_tab().and_then(|id| self.pages.get(&id)) {
            Some(p) => p,
            None => self.page(),
        }
    }

    /// Reloads the tab `id`. A tab whose page stopped working gets a new view at the same address.
    fn reload(&mut self, id: &str) {
        // A sleeping tab (the menu's Reload on a tab behind) loads its saved address, still behind.
        if self.wake(id, false) {
            return;
        }
        let Some(p) = self.pages.get(id) else { return };
        if p.failed.is_some() && !p.ready {
            let url = p.url.clone();
            let front = self.active() == Some(id);
            self.perms.tab_closed(id);
            self.web.close(id);
            // The new view starts awake and silent: the old one's sleep and sound go with it.
            self.audio.remove(id);
            self.woke_from_level_1(id);
            self.make_view(id, &url, front);
        } else {
            self.web.go(id, Nav::Reload);
        }
    }

    // ---- ad blocking ----

    /// Hands the engine the ad blocker's request filter and page scripts (before the first view).
    pub fn take_requests(&mut self) {
        self.filtering = true;
        self.hand_request_filter();
        self.web.set_page_scripts(Some(self.shield.page_scripts()));
    }

    /// The engine has the request filter only while blocking is on somewhere: with it, every request waits for
    /// the app (audit 2026-12-13, 19).
    fn hand_request_filter(&mut self) {
        let filter = self.shield.on().then(|| self.shield.request_filter());
        self.web.set_request_filter(filter);
    }

    /// What the ad blocker's thread handed over (a new engine, or its status).
    pub fn adblock_update(&mut self, u: fb_adblock::Update) {
        self.shield.update(u);
    }

    /// What the glue is to hand the ad blocker's thread.
    pub fn take_adblock_ops(&mut self) -> Vec<AdblockOp> {
        self.shield.take_ops()
    }

    pub fn shield(&self) -> &Shield {
        &self.shield
    }

    /// The shield button: the settings tab opens (or comes to the front) at its Ad blocking section.
    pub fn toggle_shield(&mut self) -> Vec<UiAct> {
        self.open_page(InternalPage::Shield)
    }

    /// The Ad blocking section's close: the settings tab closes.
    pub fn close_shield(&mut self) -> Vec<UiAct> {
        self.close_page(AppPage::Settings)
    }

    /// A section picked in the settings page's list (PR 28): it shows in the settings tab. The one shown already:
    /// the keys go to it.
    pub fn open_section(&mut self, page: InternalPage) -> Vec<UiAct> {
        self.open_page(page)
    }

    /// Ctrl+, (PR 24) and the title bar's cog (PR 28): the settings tab opens at the section shown last (the
    /// extensions and ad blocking sections included), or comes to the front when it is open (Max, 2026-12-12).
    pub fn toggle_settings(&mut self) -> Vec<UiAct> {
        let page = match self.app_tab(AppPage::Settings) {
            Some(id) if self.active() == Some(id) => {
                self.internal_page().unwrap_or(self.last_section)
            }
            _ => self.last_section,
        };
        self.open_page(page)
    }

    /// The first-run setup opens in its tab (the first start, and Settings > Look's "Run setup again").
    pub fn open_setup(&mut self) -> Vec<UiAct> {
        self.open_page(InternalPage::Setup)
    }

    /// The setup's end (Start browsing, Skip, Escape): its tab closes and the front goes back to the tab before.
    pub fn close_setup(&mut self) -> Vec<UiAct> {
        self.close_page(AppPage::Setup)
    }

    /// The settings page's close: its tab closes.
    pub fn close_settings(&mut self) -> Vec<UiAct> {
        self.close_page(AppPage::Settings)
    }

    /// A press on the About block's Slint badge: Slint's site opens in a new tab in front, which closes the shield
    /// page (`front_changed`), as "Get extensions" does.
    pub fn open_slint_site(&mut self) -> Vec<UiAct> {
        let id = self.new_tab(crate::shield::SLINT_URL, Place::End, true);
        self.focus_when_ready = Some(id);
        vec![UiAct::FocusPage]
    }

    /// Blocking off or on for the site (`all`: everywhere). The site's tab loads again, under the switch as it is
    /// now; the settings tab stays in front and shows the new state.
    pub fn shield_switch(&mut self, all: bool) -> Vec<UiAct> {
        let site = self.site_tab();
        let url = self.site_page().url.clone();
        let changed = if all {
            self.shield.toggle_all();
            if self.filtering {
                self.hand_request_filter();
            }
            true
        } else {
            self.shield.toggle_site(&url)
        };
        if changed
            && (url.starts_with("http://") || url.starts_with("https://"))
            && let Some(id) = site
        {
            self.reload(&id);
        }
        vec![self.focus_front()]
    }

    /// The About section's "check the lists now".
    pub fn shield_refresh(&mut self) {
        self.shield.refresh();
    }

    // ---- extensions ----

    pub fn exts(&self) -> &Extensions {
        &self.exts
    }

    /// Hands the engine what the extensions asked of it.
    fn flush_ext(&mut self) {
        for op in self.exts.take_engine_ops() {
            match op {
                EngineOp::List => self.web.list_extensions(),
                EngineOp::Add(folder) => self.web.add_extension(&folder),
                EngineOp::Enable(id, on) => self.web.enable_extension(&id, on),
                EngineOp::Remove(id) => self.web.remove_extension(&id),
            }
        }
    }

    /// The start's extensions are in step with the engine (or it gave up): a held first tab loads now.
    fn settled(&mut self) {
        self.settle_at = None;
        if self.ext.is_none() {
            self.release_held();
        }
    }

    /// What the extensions' thread is to do now (taken, so each is done once).
    pub fn take_ext_jobs(&mut self) -> Vec<ExtJob> {
        self.exts.take_jobs()
    }

    /// The extensions' thread answered.
    pub fn ext_done(&mut self, done: ExtDone) -> Vec<UiAct> {
        let before = self.exts.dialog();
        self.exts.on_done(done);
        self.flush_ext();
        // The dialog may have closed (the same version was there already).
        self.follow_overlay(Instant::now());
        // A dialog that changed (getting ready to the prompt, or to why it failed) keeps the keys: Escape cancels.
        let after = self.exts.dialog();
        if after.is_some() && after != before {
            vec![UiAct::FocusDialog]
        } else {
            Vec::new()
        }
    }

    /// An install or a remove ended in the engine: the bubble shows for a new extension, and the store's pages
    /// read Add or Remove again.
    fn exts_changed(&mut self) {
        if let Some(added) = self.exts.take_added() {
            self.bubble = Some((added.name, Instant::now()));
        }
        // The bubble may have come, or a remove question may have closed (its extension went another way): the
        // page follows.
        self.follow_overlay(Instant::now());
        self.tell_store_pages();
    }

    /// The added bubble ends before its time: a click on it or on the page's still, a key, a toolbar button. The
    /// page it covered comes back live.
    pub fn dismiss_bubble(&mut self) {
        if self.bubble.take().is_some() {
            self.follow_overlay(Instant::now());
        }
    }

    /// The extensions button: the settings tab opens (or comes to the front) at its Extensions section.
    pub fn toggle_extensions(&mut self) -> Vec<UiAct> {
        self.open_page(InternalPage::Extensions)
    }

    /// The Extensions section's close: the settings tab closes.
    pub fn close_extensions(&mut self) -> Vec<UiAct> {
        self.close_page(AppPage::Settings)
    }

    /// The page's install field. The dialog it opens takes the keys, as for the store's button (Escape cancels).
    pub fn ext_install(&mut self, text: &str) -> Vec<UiAct> {
        self.exts.install(text);
        self.flush_ext();
        self.follow_overlay(Instant::now());
        if self.exts.dialog_open() {
            vec![UiAct::FocusDialog]
        } else {
            Vec::new()
        }
    }

    /// The store, when install by store id is on.
    pub fn store(&self) -> Option<&StoreSite> {
        self.store.as_ref()
    }

    /// The extension id of the page in front, when it is a store detail page (and the store is on).
    pub fn store_page(&self) -> Option<String> {
        let store = self.store.as_ref()?;
        let page = self.page();
        // The address it is at; while a new one loads, the one asked for.
        let url = if page.committed.is_empty() {
            &page.url
        } else {
            &page.committed
        };
        store.detail_id(url).or_else(|| store.detail_id(&page.url))
    }

    /// The extensions page's "Get extensions": the store's home opens in a new tab in front.
    pub fn ext_get(&mut self) -> Vec<UiAct> {
        let Some(home) = self.store.as_ref().and_then(|s| s.home.clone()) else {
            return Vec::new();
        };
        // The page is not closed first: that would show the tab under it live for a moment before the new one
        // comes (Max's flash, PR 14). The new tab in front closes it (`front_changed`), straight to the store.
        let id = self.new_tab(&home, Place::End, true);
        self.focus_when_ready = Some(id);
        vec![UiAct::FocusPage]
    }

    /// The store's extension id of the page in the tab `tab`, when it is a store detail page.
    fn store_id_of(&self, tab: &str) -> Option<String> {
        let store = self.store.as_ref()?;
        let page = self.pages.get(tab)?;
        let url = if page.committed.is_empty() {
            &page.url
        } else {
            &page.committed
        };
        store.detail_id(url).or_else(|| store.detail_id(&page.url))
    }

    /// The store page's bridge spoke (PR 14): `{"kind":"page"}` when it starts or its address changed (it is told
    /// what is installed), `{"kind":"click"}` when the person pressed the store's own Add or Remove button. The id
    /// is the one of the tab's address as the shell knows it, never one the page names.
    fn on_store_bridge(&mut self, tab: &str, context: i64, payload: &str) -> Vec<UiAct> {
        let kind = serde_json::from_str::<serde_json::Value>(payload)
            .ok()
            .and_then(|v| v.get("kind")?.as_str().map(str::to_string))
            .unwrap_or_default();
        // Only a tab at a store page has the bridge (a word from a page it left is dropped; a store page that is
        // not answered asks again).
        if !self.tab_on_store(tab) {
            return Vec::new();
        }
        self.store_tabs.insert(tab.to_string(), context);
        match kind.as_str() {
            "page" => self.tell_store_page(tab),
            "click" => {
                // Only the page in front, with no dialog open already: repeated clicks open one dialog.
                if self.active() != Some(tab) || self.exts.dialog_open() {
                    return Vec::new();
                }
                let Some(id) = self.store_id_of(tab) else {
                    return Vec::new();
                };
                self.close_ext_popup("the store's button");
                if self.exts.has(&id) {
                    self.exts.ask_remove(&id);
                } else {
                    self.exts.install_store(&id);
                }
                self.flush_ext();
                self.follow_overlay(Instant::now());
                return vec![UiAct::FocusDialog];
            }
            _ => {}
        }
        Vec::new()
    }

    /// Whether `url` is a store page with the bridge (the store is on).
    fn is_store_url(&self, url: &str) -> bool {
        self.store
            .as_ref()
            .is_some_and(|s| crate::store_page::is_store_page(s, url))
    }

    /// Whether the tab `tab` is at a store page now (its committed address; before its first commit, the address
    /// asked for, as for `store_id_of`).
    fn tab_on_store(&self, tab: &str) -> bool {
        self.pages.get(tab).is_some_and(|p| {
            let url = if p.committed.is_empty() {
                &p.url
            } else {
                &p.committed
            };
            self.is_store_url(url)
        })
    }

    /// Tells the store page in `tab` which extensions are installed: its button reads Add or Remove. Only while
    /// the tab is at a store page: a context id of a page it left is never used.
    fn tell_store_page(&mut self, tab: &str) {
        if !self.tab_on_store(tab) {
            self.store_tabs.remove(tab);
            return;
        }
        let Some(&context) = self.store_tabs.get(tab) else {
            return;
        };
        let ids: Vec<&str> = self
            .exts
            .registry()
            .entries
            .iter()
            .map(|e| e.id.as_str())
            .collect();
        let js = format!(
            "globalThis.__fbStore && globalThis.__fbStore({})",
            serde_json::to_string(&ids).unwrap_or_else(|_| "[]".into())
        );
        self.web.bridge_reply(tab, context, &js);
    }

    /// Every store page is told what is installed now (an install or a remove ended).
    fn tell_store_pages(&mut self) {
        let tabs: Vec<String> = self.store_tabs.keys().cloned().collect();
        for tab in tabs {
            if self.tabs.index_of(&tab).is_some() {
                self.tell_store_page(&tab);
            } else {
                self.store_tabs.remove(&tab);
            }
        }
    }

    /// The dialog's yes ("Add extension", "Remove"), or its Cancel (Escape too).
    pub fn ext_dialog(&mut self, yes: bool) -> Vec<UiAct> {
        if !self.exts.dialog_open() {
            return Vec::new();
        }
        if yes {
            self.exts.dialog_confirm();
        } else {
            self.exts.dialog_cancel();
        }
        self.flush_ext();
        self.follow_overlay(Instant::now());
        if self.exts.dialog_open() {
            return vec![UiAct::FocusDialog];
        }
        if self.exts.is_open() {
            vec![UiAct::FocusExtensions]
        } else {
            vec![UiAct::FocusPage]
        }
    }

    /// The tabs whose store page's bridge has spoken (the e2e waits for it).
    pub fn store_bridged(&self) -> Vec<String> {
        self.store_tabs.keys().cloned().collect()
    }

    /// The window's scale (device pixels per logical pixel).
    pub fn set_ui_scale(&mut self, scale: f32) {
        self.ui_scale = scale;
    }

    /// A toolbar popup is open.
    pub fn ext_popup_open(&self) -> bool {
        self.ext_popup.is_some()
    }

    /// The id of the page's row at `index`.
    fn ext_row(&self, index: usize) -> Option<String> {
        self.exts
            .registry()
            .entries
            .get(index)
            .map(|e| e.id.clone())
    }

    pub fn ext_toggle(&mut self, index: usize) {
        if let Some(id) = self.ext_row(index) {
            self.exts.toggle(&id);
            self.flush_ext();
        }
    }

    pub fn ext_pin(&mut self, index: usize) {
        if let Some(id) = self.ext_row(index) {
            self.exts.toggle_pin(&id);
        }
    }

    pub fn ext_remove(&mut self, index: usize) {
        if let Some(id) = self.ext_row(index) {
            if self.ext_popup.as_ref().is_some_and(|(_, e, _)| *e == id) {
                self.close_ext_popup("its extension was removed");
            }
            self.exts.remove(&id);
            self.flush_ext();
        }
    }

    /// A row's Options: its options page opens in a new tab in front.
    pub fn ext_options(&mut self, index: usize) -> Vec<UiAct> {
        let Some(url) = self
            .ext_row(index)
            .and_then(|id| self.exts.options_url(&id))
        else {
            return Vec::new();
        };
        // As for "Get extensions": the new tab closes the page, with no other tab shown on the way.
        let id = self.new_tab(&url, Place::End, true);
        self.focus_when_ready = Some(id);
        vec![UiAct::FocusPage]
    }

    /// A toolbar button (its place among the buttons), at `anchor` (device pixels): its popup opens under it in
    /// the front tab's overlay view, or closes when it is the open one.
    pub fn ext_action(&mut self, index: usize, anchor: PhysRect) -> Vec<UiAct> {
        let Some(button) = self.exts.buttons().into_iter().nth(index) else {
            self.note_popup(format!("no-button {index}"));
            return Vec::new();
        };
        // The dialog asks first: no popup opens over it (its still would close the popup at once).
        if self.exts.dialog_open() {
            self.note_popup("no-popup: the dialog is open".to_string());
            return vec![UiAct::FocusDialog];
        }
        let reopen = self
            .ext_popup
            .as_ref()
            .is_some_and(|(_, id, _)| *id == button.id);
        self.close_ext_popup(if reopen {
            "its button"
        } else {
            "another button"
        });
        if reopen {
            return vec![UiAct::FocusPage];
        }
        // A page tab (Settings, History, Downloads) has no page for the popup to act on, nor a view to hang it from
        // (2026-12-12: the pages are tabs now).
        if let Some(page) = self.active().and_then(|a| self.app_page_of(a)) {
            self.note_popup(format!("no-popup: the {} tab is in front", page.title()));
            return Vec::new();
        }
        // The Slint overlays close first: the popup is a view above the page.
        self.close_menu();
        self.close_bookmark_menu();
        self.end_suggest();
        // The added bubble points at this button: it ends as the popup opens.
        self.dismiss_bubble();
        let Some(url) = self.exts.popup_url(&button.id) else {
            log::info!("extensions: the button has no popup (its click event is not reachable)");
            self.note_popup(format!("no-popup: {} has no popup page", button.id));
            return Vec::new();
        };
        let Some(tab) = self.active().map(str::to_string) else {
            self.note_popup("no-popup: no tab".to_string());
            return Vec::new();
        };
        self.popup = PageState {
            url: url.clone(),
            ..PageState::default()
        };
        // It opens at the default size; it shows once its page has said its own size (PR 17).
        let place = popup_place(
            anchor,
            self.bounds,
            (POPUP_W as u32, POPUP_H as u32),
            self.ui_scale,
        );
        let rect = place.rect;
        self.note_popup(format!(
            "open {url} at {},{} {}x{} (out of sight until its size is known; button at {},{} {}x{}, page area {},{} {}x{}, \
             scale {})",
            rect.x,
            rect.y,
            rect.w,
            rect.h,
            anchor.x,
            anchor.y,
            anchor.w,
            anchor.h,
            self.bounds.x,
            self.bounds.y,
            self.bounds.w,
            self.bounds.h,
            self.ui_scale
        ));
        self.ext_popup = Some((tab.clone(), button.id, anchor));
        let now = Instant::now();
        self.popup_fit = Some(PopupFit {
            wish: None,
            place,
            shown: false,
            loaded: false,
            opened: now,
            changed: now,
        });
        // Shown but out of sight until then, not hidden: a hidden page's timers are slowed to about once a second,
        // so a page that sets its size from a timer (the e2e's probe) would say it late.
        self.web.open_view(
            &Slot::overlay(&tab),
            &url,
            waiting_box(self.ui_scale, place.zoom),
            true,
        );
        if place.zoom < 1.0 {
            self.web.set_view_zoom(&Slot::overlay(&tab), place.zoom);
        }
        Vec::new()
    }

    /// The toolbar popup closes (its view goes), for the reason `why` (logged, and kept for the e2e).
    pub fn close_ext_popup(&mut self, why: &str) {
        if let Some((tab, _, _)) = self.ext_popup.take() {
            self.note_popup(format!("close: {why}"));
            self.web.close_view(&Slot::overlay(&tab));
            self.popup = PageState::default();
        }
        self.popup_fit = None;
        self.popup_focus_due = false;
    }

    /// The open toolbar popup's size and place (PR 17), for the window's frame around it and the e2e.
    pub fn popup_fit(&self) -> Option<&PopupFit> {
        self.popup_fit.as_ref()
    }

    /// The open toolbar popup shows on screen now (its size is known): the window draws its frame.
    pub fn popup_shown(&self) -> Option<PhysRect> {
        self.popup_fit
            .as_ref()
            .filter(|f| f.shown && self.ext_popup.is_some())
            .map(|f| f.place.rect)
    }

    /// The rounded region on the open toolbar popup's view (its window's pixels), for the e2e.
    pub fn popup_view_region(&self) -> Option<[i32; 4]> {
        let (tab, _, _) = self.ext_popup.as_ref()?;
        self.web.view_region(&Slot::overlay(tab))
    }

    /// True once after the popup showed: the window gives it the keys then.
    pub fn take_popup_focus(&mut self) -> bool {
        std::mem::take(&mut self.popup_focus_due)
    }

    /// The popup's page said its size (CSS pixels, in Chrome's limits): the popup takes it, under its button.
    fn popup_sized(&mut self, w: u32, h: u32, dpr_milli: u32) {
        let (Some((tab, _, anchor)), Some(fit)) = (self.ext_popup.clone(), self.popup_fit.as_mut())
        else {
            return;
        };
        if fit.wish == Some((w, h, dpr_milli)) {
            return;
        }
        let place = popup_place(anchor, self.bounds, (w, h), self.ui_scale);
        fit.wish = Some((w, h, dpr_milli));
        fit.changed = Instant::now();
        let old = std::mem::replace(&mut fit.place, place);
        let slot = Slot::overlay(&tab);
        if place.rect != old.rect && fit.shown {
            self.web.set_view_bounds(&slot, place.rect);
        }
        if (place.zoom - old.zoom).abs() > 1e-9 {
            self.web.set_view_zoom(&slot, place.zoom);
            // Still waiting out of sight: the waiting box follows the zoom, so the page's viewport stays Chrome's
            // largest popup (800 x 600 CSS px) at the new zoom.
            if !fit.shown {
                self.web
                    .set_view_bounds(&slot, waiting_box(self.ui_scale, place.zoom));
            }
        }
        // The page lays out at its own scale: one unlike the window's (and the zoom) is worth a line.
        let raster = f64::from(dpr_milli) / 1000.0 / old.zoom.max(MIN_POPUP_ZOOM);
        let odd = (raster - f64::from(self.ui_scale)).abs() > 0.02;
        self.note_popup(format!(
            "size {w}x{h} css at {:.3} device px per css px{}: {},{} {}x{}, zoom {:.3}",
            f64::from(dpr_milli) / 1000.0,
            if odd {
                format!(" (window scale {})", self.ui_scale)
            } else {
                String::new()
            },
            place.rect.x,
            place.rect.y,
            place.rect.w,
            place.rect.h,
            place.zoom
        ));
    }

    /// Shows the popup once its size has settled (or it waited long enough). True when it showed now.
    fn popup_tick(&mut self, now: Instant) -> bool {
        let (Some((tab, _, _)), Some(fit)) = (self.ext_popup.clone(), self.popup_fit.as_mut())
        else {
            return false;
        };
        if fit.shown {
            return false;
        }
        let waited = now.saturating_duration_since(fit.opened);
        let why = match fit.wish {
            Some(_) if fit.loaded && now.saturating_duration_since(fit.changed) >= POPUP_SETTLE => {
                "its size settled"
            }
            Some(_) if waited >= POPUP_SIZED_WAIT => "its page is slow to load",
            None if waited >= POPUP_WAIT => "its page said no size: the default",
            _ => return false,
        };
        fit.shown = true;
        let r = fit.place.rect;
        self.web.set_view_bounds(&Slot::overlay(&tab), r);
        // The view's corners are rounded as its frame's (the window draws the frame's border and shadow around it).
        let radius = f64::from(fb_win::popup_look::geometry(self.ui_scale).0);
        self.web.set_view_corners(&Slot::overlay(&tab), radius);
        self.popup_focus_due = self.popup.ready;
        self.note_popup(format!(
            "shown at {},{} {}x{} after {} ms ({why})",
            r.x,
            r.y,
            r.w,
            r.h,
            waited.as_millis()
        ));
        true
    }

    /// Notes an open, a close or a refusal of the toolbar popup: in the log, and in [Shell::popup_log].
    fn note_popup(&mut self, what: String) {
        log::info!("extensions: the toolbar popup: {what}");
        if self.popup_log.len() >= POPUP_LOG {
            self.popup_log.remove(0);
        }
        self.popup_log.push(what);
    }

    /// The last opens and closes of the toolbar popup with their reasons, oldest first (the e2e reads it).
    pub fn popup_log(&self) -> &[String] {
        &self.popup_log
    }

    /// Escape while the window holds the keys (after a click on the button, the keys stay in the window): an open
    /// toolbar popup closes and the page takes the keys. Nothing when no popup is open.
    pub fn escape_popup(&mut self) -> Vec<UiAct> {
        if self.ext_popup.is_none() {
            return Vec::new();
        }
        self.close_ext_popup("Escape in the window");
        vec![UiAct::FocusPage]
    }

    /// Gives the open toolbar popup the keys.
    pub fn focus_popup(&mut self) {
        if let Some((tab, _, _)) = &self.ext_popup {
            let slot = Slot::overlay(tab);
            self.web.focus_view(&slot);
        }
    }

    /// The toolbar popup: its tab, entry and anchor.
    pub fn ext_popup(&self) -> Option<&(String, String, PhysRect)> {
        self.ext_popup.as_ref()
    }

    /// The tab held on `about:blank`, and the address it waits to open.
    pub fn held(&self) -> Option<(&str, &str)> {
        Some((self.hold_tab.as_deref()?, self.held_url.as_deref()?))
    }

    // ---- keys ----

    /// Hands the page's key hook the chord table: a chord never reaches the page.
    pub fn take_keys(&mut self) {
        self.web
            .set_key_filter(std::rc::Rc::new(|k: &fb_web::KeyPress| {
                Shell::takes_key(&Key::new(page_vk(k), k.ctrl, k.shift, k.alt))
                    || Shell::popup_takes(k)
            }));
    }

    /// Whether the app takes this key from an extension popup beyond the chords: Escape, which closes it.
    pub fn popup_takes(k: &fb_web::KeyPress) -> bool {
        k.overlay && k.vk == fb_tabs::keymap::vk::ESCAPE
    }

    /// Whether the app takes this key from the page (the page's key hook asks, and must be answered at
    /// once).
    pub fn takes_key(k: &Key) -> bool {
        chord_of(k).is_some()
    }

    /// A key the app took, from the page's hook or the window's own handler. `repeat`: an autorepeat of a
    /// key already held.
    pub fn on_key(&mut self, k: &Key, repeat: bool) -> Vec<UiAct> {
        let Some(chord) = chord_of(k) else {
            return Vec::new();
        };
        if repeat && !repeats(chord) {
            return Vec::new();
        }
        // A key ends the added bubble, so the page it covers comes back.
        self.dismiss_bubble();
        // Another chord from the centered bar or the quick message bar closes it at once (no fade: the chord's own
        // result shows), and the page takes the keys unless the chord gives them to something else. A bar's own key
        // gives it the keys again.
        let own = (chord == Chord::Address && self.omni != Omni::Closed)
            || (chord == Chord::QuickMessage && self.quick != Omni::Closed);
        if own || (self.omni == Omni::Closed && self.quick == Omni::Closed) {
            return self.on_chord(chord);
        }
        self.omni = Omni::Closed;
        self.quick = Omni::Closed;
        self.lib.end_suggest();
        let mut acts = self.on_chord(chord);
        self.follow_overlay(Instant::now());
        if acts.is_empty() {
            acts.push(self.focus_under_omni());
        }
        acts
    }

    fn on_chord(&mut self, chord: Chord) -> Vec<UiAct> {
        self.close_menu();
        self.close_bookmark_menu();
        let before = self.active().map(str::to_string);
        match chord {
            Chord::NewTab => return self.new_blank_tab(),
            Chord::ReopenTab => return self.reopen_closed(),
            Chord::CloseTab => {
                return match before {
                    Some(id) => self.close_tab(&id),
                    None => Vec::new(),
                };
            }
            Chord::Address => return self.open_omni(),
            Chord::Reload => {
                self.go(Nav::Reload);
            }
            Chord::Back => return self.go(Nav::Back),
            Chord::Forward => return self.go(Nav::Forward),
            Chord::Bookmark => {
                self.toggle_star();
            }
            Chord::History => return self.toggle_history(),
            Chord::Downloads => return self.toggle_downloads(),
            Chord::Terminal => return vec![UiAct::ToggleTerminal],
            Chord::Settings => return self.toggle_settings(),
            Chord::QuickMessage => return self.open_quick(),
            Chord::Find => return self.open_find(),
            Chord::FindNext | Chord::FindPrevious => {
                if !self.find.open || self.find.query.is_empty() {
                    return self.open_find();
                }
                self.find_step(chord == Chord::FindNext);
            }
            Chord::NextTab | Chord::PrevTab => {
                let dir = if chord == Chord::NextTab { 1 } else { -1 };
                if self.tabs.step(dir) {
                    return self.fronted_by_key(before.as_deref());
                }
            }
            Chord::NextInOrder | Chord::PrevInOrder => {
                let dir = if chord == Chord::NextInOrder { 1 } else { -1 };
                if self.tabs.step_in_order(dir) {
                    return self.fronted_by_key(before.as_deref());
                }
            }
            Chord::Jump(n) => {
                let changed = self.tabs.jump(usize::from(n)) && self.active() != before.as_deref();
                if changed {
                    return self.fronted_by_key(before.as_deref());
                }
            }
        }
        Vec::new()
    }

    /// A key brought another tab to the front: its page (or the address field, for a blank page) takes the
    /// keys, so they never go on to the hidden page.
    fn fronted_by_key(&mut self, before: Option<&str>) -> Vec<UiAct> {
        if self.active() == before {
            return Vec::new();
        }
        self.front_changed(before);
        vec![self.focus_front()]
    }

    /// Ctrl was let go: a Ctrl+Tab walk ends where it landed.
    pub fn ctrl_released(&mut self) {
        self.tabs.commit_walk();
    }

    // ---- the window ----

    /// The page area moved or changed size: the view in front follows, and the probe's popup with it.
    /// Hidden tabs are placed when they come to the front.
    pub fn place(&mut self, bounds: PhysRect) {
        if bounds == self.bounds {
            return;
        }
        self.bounds = bounds;
        // A page tab has no view to place; the web tab in front next is placed when it comes.
        if let Some(id) = self.active().map(str::to_string)
            && self.has_view(&id)
        {
            self.placed.insert(id.clone(), bounds);
            self.web.set_bounds(&id, bounds);
        }
        if let Some(tab) = self.ext_tab.clone()
            && self.ext_state.popup_url.is_some()
        {
            self.web
                .set_view_bounds(&Slot::overlay(&tab), popup_rect(bounds));
        }
        // The buttons move with the window's width, so the popup's anchor is stale: it closes, as Chrome's does.
        self.close_ext_popup("the page area moved");
    }

    /// The window moved: the engine places its own popups (a select's list) again.
    pub fn parent_moved(&mut self) {
        self.web.parent_moved();
        // The popup's frame is a window of its own that does not move with the window: the popup closes, as it
        // does when the page area moves (PR 17).
        self.close_ext_popup("the window moved");
    }

    /// Gives the page in front the keys.
    pub fn focus_page(&mut self) {
        // A view that does not show yet takes the keys when it does.
        if let Some(r) = &mut self.reveal
            && self.tabs.active() == Some(r.tab.as_str())
        {
            r.focus = true;
            return;
        }
        if let Some(id) = self.active().map(str::to_string)
            && self.has_view(&id)
        {
            self.web.focus(&id);
        }
    }

    /// True once for each view waiting to show: the window draws, then calls [`Shell::reveal`].
    pub fn take_reveal_request(&mut self) -> bool {
        self.reveal
            .as_mut()
            .is_some_and(|r| !std::mem::replace(&mut r.asked, true))
    }

    /// The window has drawn the page area without the page tab's page: the front tab's view shows.
    pub fn reveal(&mut self) {
        let Some(r) = self.reveal.take() else {
            return;
        };
        if self.tabs.active() != Some(r.tab.as_str())
            || self.overlay_open()
            || !self.has_view(&r.tab)
        {
            return;
        }
        self.set_shown(&r.tab, true);
        if r.focus {
            self.web.focus(&r.tab);
        }
    }

    /// The window is ending: every view and the browser go now.
    pub fn close_all(&mut self) {
        self.web.close_all();
    }

    /// Called now and then by the window's timer: a still that did not come in time is given up on, and an
    /// extension the engine has not answered for within [`EXT_TIMEOUT`] lets the page go to its address.
    /// True when something changed.
    pub fn tick(&mut self, now: Instant) -> bool {
        let ids = self.tabs.ids();
        // Pictures made since the last look come in; those of closed tabs go.
        self.thumbs.drain(&ids, self.tabs.mru());
        self.refresh_front_thumb(now);
        let mut changed = self.sleep_tick(now);
        if self.capture_tick(now) {
            changed = true;
        }
        if self.ntp_sync(now) {
            changed = true;
        }
        if self.newtab_sync() {
            changed = true;
        }
        if self.popup_tick(now) {
            changed = true;
        }
        if let (Phase::Capturing(t), Some(at)) = (self.air.phase, self.air.asked) {
            let waited = now.saturating_duration_since(at);
            if waited >= Duration::from_millis(CAPTURE_TIMEOUT_MS)
                && let Some(tab) = self.active().map(str::to_string)
            {
                log::info!(
                    "the page's still did not come in {} ms: hidden without one",
                    waited.as_millis()
                );
                self.take_still(&tab, t, None);
                changed = true;
            } else if waited >= Duration::from_millis(CAPTURE_LATE_MS) && !self.air.late {
                // Late, not lost (PR 23): the page stays shown until it comes, never the bare page area.
                self.air.late = true;
                log::info!(
                    "the page's still is late ({} ms, {} x {} px): the page stays shown until it comes",
                    waited.as_millis(),
                    self.bounds.w,
                    self.bounds.h
                );
            }
        }
        let cover_wait = (self.air.cover_wait).unwrap_or(Duration::from_millis(COVER_TIMEOUT_MS));
        if let (Phase::Covering(t), Some(at)) = (self.air.phase, self.air.drawn)
            && now.saturating_duration_since(at) >= cover_wait
        {
            log::info!("the window did not take the still in time: the page hidden anyway");
            if self.hide_over_still(t, "timeout") {
                self.uncovered_hide = true;
                changed = true;
            }
        }
        if let Some(at) = self.asked_at
            && now.saturating_duration_since(at) >= EXT_TIMEOUT
        {
            self.asked_at = None;
            log::error!("the extension: {EXT_TIMEOUT_ERROR}");
            self.ext_state.error = Some(EXT_TIMEOUT_ERROR.to_string());
            self.release_held();
            changed = true;
        }
        if let Some((_, at)) = &self.bubble
            && now.saturating_duration_since(*at) >= BUBBLE_TIME
        {
            self.bubble = None;
            self.follow_overlay(now);
            changed = true;
        }
        if let Some(at) = self.settle_at
            && now.saturating_duration_since(at) >= EXT_TIMEOUT
        {
            self.settle_at = None;
            self.exts.give_up();
            self.settled();
            changed = true;
        }
        // Last: a still held back by the e2e that goes on now is taken by the window before its own time-out runs.
        if self.release_stills(now) {
            changed = true;
        }
        changed
    }

    // ---- tab sleeping ----

    /// What the shell knows of the tab `id` for its sleep (None: no such tab).
    fn sleep_facts(&self, id: &str) -> Option<TabFacts> {
        let t = self.tabs.get(id)?;
        let page = self.pages.get(id)?;
        Some(TabFacts {
            front: self.active() == Some(id),
            audio: self.audio.contains(id),
            downloading: self.downloading(id),
            keep_awake: self.keep_awake.contains(id),
            pinned: t.pinned,
            busy: self.busy(id, page, true),
            viewless: !self.has_view(id),
        })
    }

    /// A download from the tab `id` is under way (or paused).
    fn downloading(&self, id: &str) -> bool {
        self.download_tabs.iter().any(|(engine, tab)| {
            tab == id
                && self
                    .downloads
                    .items()
                    .iter()
                    .any(|i| i.engine == Some(*engine) && i.status.active())
        })
    }

    /// Nothing to put to sleep now: no ready view yet (a page whose process ended is not waited for: level 2
    /// frees its dead view), loading, or held for the extensions or (`menu`) by the tab menu open on it.
    fn busy(&self, id: &str, page: &PageState, menu: bool) -> bool {
        let held = self.hold_tab.as_deref() == Some(id)
            || self.ext_tab.as_deref() == Some(id)
            || self.ext_popup.as_ref().is_some_and(|(t, _, _)| t == id)
            || (menu && self.menu.as_deref() == Some(id))
            // A question or a camera, microphone, location or clipboard grant: the page stays as it is.
            || self.perms.holds(id);
        (!page.ready && page.failed.is_none()) || page.loading || held
    }

    /// The tab menu's "Sleep now" can act on the tab `id` now (see [`Shell::sleep_now`]).
    fn can_sleep_now(&self, id: &str) -> bool {
        self.active() != Some(id)
            && self.has_view(id)
            && !self.downloading(id)
            && self.pages.get(id).is_some_and(|p| !self.busy(id, p, false))
    }

    /// Looks at the idle clocks: tabs that are due go a level deeper. Reads that did not come back in time go
    /// on without the scroll position. True when what the window shows changed.
    fn sleep_tick(&mut self, now: Instant) -> bool {
        let mut changed = false;
        let late: Vec<u64> = self
            .scroll_reads
            .iter()
            .filter(|(_, r)| now.saturating_duration_since(r.at) >= SCROLL_READ_TIMEOUT)
            .map(|(id, _)| *id)
            .collect();
        for id in late {
            if let Some(r) = self.scroll_reads.remove(&id) {
                log::info!("a sleeping tab's scroll position did not come: it sleeps without it");
                changed |= self.sleep_step(&r, None);
            }
        }
        let ids: Vec<String> = self.tabs.tabs().iter().map(|t| t.id.clone()).collect();
        let facts: Vec<(String, TabFacts)> = ids
            .into_iter()
            .filter_map(|id| self.sleep_facts(&id).map(|f| (id, f)))
            .collect();
        let steps = self
            .sleeper
            .tick(now, facts.iter().map(|(id, f)| (id.as_str(), *f)));
        for (id, step) in steps {
            changed |= self.begin_sleep(&id, step, now, false);
        }
        changed
    }

    /// Starts a step of the tab `id`'s sleep: its scroll position is read first, then [`Shell::sleep_step`]. A
    /// suspended tab is not read (the read would wake it): it already has the position read before level 1. A
    /// manual ask takes over a read under way for the tab. True when what the window shows changed.
    fn begin_sleep(&mut self, id: &str, step: Step, now: Instant, manual: bool) -> bool {
        if let Some(r) = self.scroll_reads.values_mut().find(|r| r.tab == id) {
            if manual {
                r.step = Step::Discard;
                r.manual = true;
            }
            return false;
        }
        let r = ScrollRead {
            tab: id.to_string(),
            step,
            at: now,
            manual,
        };
        if self.suspended.contains(id) {
            return match step {
                // Already at level 1 (asked again after a menu held it, say): nothing to do.
                Step::Suspend => {
                    self.sleeper.suspend_asked(id);
                    false
                }
                Step::Discard => {
                    let xy = self.scroll.get(id).copied();
                    self.sleep_step(&r, xy)
                }
            };
        }
        self.own_seq += 1;
        let script = self.own_seq;
        self.scroll_reads.insert(script, r);
        self.web.run_script(id, script, SCROLL_READ);
        false
    }

    /// The answer of one of the shell's own scripts: a scroll read goes on to its step.
    fn own_answer(&mut self, id: u64, result: &Result<String, String>) {
        let Some(r) = self.scroll_reads.remove(&id) else {
            // A scroll put back answers too: nothing to do.
            return;
        };
        let xy = result.as_ref().ok().and_then(|j| scroll_of(j));
        self.sleep_step(&r, xy);
    }

    /// Takes the tab a level deeper now, with the scroll position `xy` just read (None: at the top, or not known),
    /// unless something keeps it awake since the step was decided. True when what the window shows changed.
    fn sleep_step(&mut self, r: &ScrollRead, xy: Option<(f64, f64)>) -> bool {
        let id = r.tab.as_str();
        let (Some(f), Some(page)) = (self.sleep_facts(id), self.pages.get(id)) else {
            return false;
        };
        if f.viewless || f.front || f.downloading {
            return false;
        }
        if r.manual {
            // The person asked: only a page that is not there yet, loads, or is held for the extensions stays
            // (the menu they asked from may still be open on it).
            if self.busy(id, page, false) {
                return false;
            }
        } else if fb_tabs::sleep::guard(self.sleeper.config(), &f).is_some() {
            // Busy counts too: a page that began to load during the read keeps its navigation.
            return false;
        }
        match r.step {
            Step::Suspend => {
                // The position counts only while the page stays at level 1.
                match xy {
                    Some(xy) => self.scroll.insert(id.to_string(), xy),
                    None => self.scroll.remove(id),
                };
                self.sleeper.suspend_asked(id);
                self.web.suspend(id);
                false
            }
            Step::Discard => self.discard(id, xy),
        }
    }

    /// Level 2: the tab's view is closed; its address, title, icon and scroll position `xy` stay, and it wakes as a
    /// restored tab does (on its first click). True when it had a view.
    fn discard(&mut self, id: &str, xy: Option<(f64, f64)>) -> bool {
        if !self.has_view(id) || self.active() == Some(id) {
            return false;
        }
        self.web.close(id);
        self.placed.remove(id);
        self.asleep.insert(id.to_string());
        self.suspended.remove(id);
        self.scroll.remove(id);
        self.audio.remove(id);
        if let Some(p) = self.pages.get_mut(id) {
            p.back_to_committed();
            // Its next load comes back to a page already in the history: not a visit.
            p.visited = p.url.clone();
            p.ready = false;
            p.loading = false;
            match xy {
                Some((x, y)) => self.restore.insert(id.to_string(), (p.url.clone(), x, y)),
                None => self.restore.remove(id),
            };
        }
        log::info!("a tab behind sleeps (level 2): its view is closed");
        true
    }

    /// The tab `id` is awake now (fronted, kept awake, loading, its page woken by a call, gone or made again): it
    /// leaves level 1, the position read for it goes, and its idle clock starts again. True when it was at level 1
    /// (the caller wakes the page when that is still to do).
    fn woke_from_level_1(&mut self, id: &str) -> bool {
        self.scroll.remove(id);
        self.sleeper.woke(id);
        self.suspended.remove(id)
    }

    /// The tab menu's "Sleep now": a tab behind goes to level 2 at once, even one a rule keeps awake (the person
    /// asked). The front tab, or one with a download under way, stays (the menu does not offer it).
    pub fn sleep_now(&mut self, id: &str, now: Instant) {
        if !self.can_sleep_now(id) {
            return;
        }
        self.begin_sleep(id, Step::Discard, now, true);
    }

    /// The tab menu's "Keep awake": the tab never sleeps (a suspended one wakes), or may sleep again.
    pub fn toggle_keep_awake(&mut self, id: &str) {
        // A page tab never sleeps: no mark on its row (review, 2026-12-12).
        if self.tabs.get(id).is_none() || self.app_page_of(id).is_some() {
            return;
        }
        if self.keep_awake.remove(id) {
            return;
        }
        self.keep_awake.insert(id.to_string());
        if self.woke_from_level_1(id) {
            self.web.resume(id);
        }
    }

    /// A closed tab's sleep state goes.
    fn forget_sleep(&mut self, id: &str) {
        self.suspended.remove(id);
        self.keep_awake.remove(id);
        self.audio.remove(id);
        self.scroll.remove(id);
        self.restore.remove(id);
        self.scroll_reads.retain(|_, r| r.tab != id);
        self.download_tabs.retain(|_, t| t != id);
    }

    // ---- the extension probe ----

    /// Runs one of the e2e's scripts in the tab in front (`overlay` false) or the probe's popup; its answer
    /// is kept by id.
    pub fn run_script(&mut self, overlay: bool, id: u64, js: &str) {
        if overlay {
            let tab = match &self.ext_popup {
                Some((t, _, _)) => t.clone(),
                None => self.ext_tab.clone().unwrap_or_default(),
            };
            self.web.run_view_script(&Slot::overlay(&tab), id, js);
        } else {
            let tab = self.active().unwrap_or_default().to_string();
            self.web.run_view_script(&Slot::page(&tab), id, js);
        }
    }

    /// Calls a DevTools Protocol method of the tab in front for the e2e (a click the page sees as the
    /// person's); the answer is kept by id with the scripts'.
    pub fn run_cdp(&mut self, id: u64, method: &str, params: &str) {
        let tab = self.active().unwrap_or_default().to_string();
        self.web.cdp(&tab, id, method, params);
    }

    fn keep_answer(&mut self, id: u64, result: Result<String, String>) {
        self.scripts.insert(id, result);
        // Only the newest answers are kept: the state is written on every event.
        while self.scripts.len() > SCRIPTS_KEPT {
            self.scripts.pop_first();
        }
    }

    /// The probe tab's view exists: the extension is added now, if there is one.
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

    /// The held page goes to its address now, and the tab is held no more (audit 2026-12-07, finding 5: a
    /// `hold_tab` left set kept the start tab from ever sleeping).
    fn release_held(&mut self) {
        if let (Some(url), Some(tab)) = (self.held_url.take(), self.hold_tab.take()) {
            if let Some(p) = self.pages.get_mut(&tab) {
                p.url = url.clone();
            }
            self.web.navigate(&tab, &url);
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

    /// The probe tab loaded after the extension's answer: the popup opens, once, when it was asked for.
    fn maybe_open_popup(&mut self) {
        let (Some(plan), Some(ext), Some(tab)) = (&self.ext, &self.ext_state.loaded, &self.ext_tab)
        else {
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
        let slot = Slot::overlay(tab);
        self.ext_state.popup_url = Some(url.clone());
        self.popup.url = url.clone();
        self.web
            .open_view(&slot, &url, popup_rect(self.bounds), true);
    }

    /// An event of the popup view. A key or a close may ask the window for something.
    fn on_popup_event(&mut self, e: WebEvent) -> Vec<UiAct> {
        match e {
            WebEvent::Ready { .. } => {
                self.popup.ready = true;
                self.popup.failed = None;
                // A click on the button leaves the keys where they were (often the page): the popup takes them,
                // so Escape reaches its key hook and it can be typed in at once. A popup that does not show yet (its
                // size is not known) takes them when it shows.
                if self.ext_popup.is_some() && self.popup_fit.as_ref().is_none_or(|f| f.shown) {
                    return vec![UiAct::FocusPopup];
                }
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
                // A failed load shows too (the page says why): the wait ends either way.
                if let Some(fit) = self.popup_fit.as_mut() {
                    fit.loaded = true;
                }
            }
            WebEvent::ContentSize {
                w, h, dpr_milli, ..
            } => self.popup_sized(w, h, dpr_milli),
            WebEvent::Refused { url, .. } => {
                log::warn!("the popup's navigation was refused");
                self.popup.failed = Some(format!("refused: {url}"));
            }
            // Escape in a toolbar popup closes it; a chord acts as from the page.
            WebEvent::Key { key, .. } => {
                if key.vk == fb_tabs::keymap::vk::ESCAPE && self.ext_popup.is_some() {
                    self.close_ext_popup("Escape in the popup");
                    return vec![UiAct::FocusPage];
                }
                return self.on_key(
                    &Key::new(page_vk(&key), key.ctrl, key.shift, key.alt),
                    key.repeat,
                );
            }
            // The popup's own `window.close()`.
            WebEvent::Note { note, .. } if note.kind() == fb_web::NoteKind::CloseIgnored => {
                if self.ext_popup.is_some() {
                    self.close_ext_popup("the popup's window.close()");
                    return vec![UiAct::FocusPage];
                }
            }
            // A link the popup opens in a new window becomes a tab beside its page.
            WebEvent::NewTab { tab, url } => {
                self.new_tab_by_page(&url, tab);
            }
            // The host holds a download until it is answered: one from the popup is answered as the page's is.
            WebEvent::Download { id, file, url, .. } => self.begin_download(id, &file, &url),
            _ => {}
        }
        Vec::new()
    }

    // ---- site permissions (look pick 16A) ----

    /// The permission answers decided so far go to the engine.
    fn flush_perms(&mut self) {
        for (id, allow) in self.perms.take_answers() {
            self.web.answer_permission(id, allow);
        }
    }

    /// The drawer's button (0 Allow once, 1 Allow always, 2 Block) for the question of the tab in front.
    pub fn permission_choose(&mut self, button: i32) {
        let (Some(choice), Some(tab)) =
            (Choice::from_index(button), self.active().map(String::from))
        else {
            return;
        };
        if let Some(id) = self.perms.front_request(&tab).map(|r| r.id) {
            // Clickjacking guard: the drawer must have shown this very question for `perm_guard`.
            if !self.perm_guard.is_zero() {
                match self.perm_shown.get() {
                    Some((shown, since)) if shown == id && since.elapsed() >= self.perm_guard => {}
                    _ => return,
                }
            }
            self.perms.choose(id, choice);
            self.flush_perms();
        }
    }

    /// Notes which question the drawer shows now (called as the view is built): a new question starts the clock.
    fn note_perm_shown(&self, open: bool) {
        let front = if open {
            self.active()
                .and_then(|t| self.perms.front_request(t))
                .map(|r| r.id)
        } else {
            None
        };
        match (front, self.perm_shown.get()) {
            (None, _) => self.perm_shown.set(None),
            (Some(id), Some((seen, _))) if seen == id => {}
            (Some(id), _) => self.perm_shown.set(Some((id, Instant::now()))),
        }
    }

    /// Sets where "in use" comes from (the registry one in normal runs).
    pub fn set_capture_source(&mut self, source: Box<dyn fb_win::capture_use::CaptureSource>) {
        self.capture = source;
        self.capture_at = None;
    }

    /// Reads Windows' answer once a second, only while a tab holds a camera or microphone grant; with none held
    /// nothing is read and the sign is off. True when the chip changed.
    fn capture_tick(&mut self, now: Instant) -> bool {
        use fb_win::capture_use::Device;
        if !self.perms.holds_live() {
            self.capture_at = None;
            return self.perms.set_open_now(false, false);
        }
        if self
            .capture_at
            .is_some_and(|at| now.saturating_duration_since(at) < Duration::from_secs(1))
        {
            return false;
        }
        self.capture_at = Some(now);
        let camera = self.capture.in_use(Device::Camera);
        let mic = self.capture.in_use(Device::Microphone);
        self.perms.set_open_now(camera, mic)
    }

    /// The chip's Stop: the tab in front lets go of its camera and microphone (its page is loaded again, and denied
    /// them until it leaves the site).
    pub fn permission_stop(&mut self) {
        let Some(tab) = self.active().map(String::from) else {
            return;
        };
        if self.perms.stop(&tab) {
            self.web.go(&tab, Nav::Reload);
        }
    }

    // ---- history, bookmarks and the suggestions ----

    /// What the store is to do now (taken, so each is sent once).
    pub fn take_store_ops(&mut self) -> Vec<StoreOp> {
        let now = (self.clock)();
        // The downloads' ops first: they touch their own table only, so the order between the two is free.
        let mut ops = self.downloads.take_ops();
        ops.extend(self.perms.take_ops());
        ops.extend(self.lib.take_ops(now));
        ops
    }

    /// The app is ending: the titles still waiting for their gap go with the next ops, and the downloads under
    /// way (the engine ends them with the app) are written as interrupted.
    pub fn flush_records(&mut self) {
        self.lib.flush_titles();
        let now = (self.clock)();
        self.downloads.ending(now);
    }

    /// The store's answer to the question `token`. True when what the window shows changed.
    pub fn on_store(&mut self, token: u64, answer: fb_store::Answer) -> bool {
        if token == PERMISSIONS_TOKEN {
            match answer {
                fb_store::Answer::Permissions(rows) => self.perms.on_loaded(Some(rows)),
                other => {
                    log::warn!("the saved permissions could not be read: {other:?}");
                    self.perms.on_loaded(None);
                }
            }
            self.flush_perms();
            return true;
        }
        if token == DOWNLOADS_TOKEN {
            match answer {
                fb_store::Answer::Downloads(rows) => self.downloads.on_loaded(rows),
                other => {
                    log::warn!("the downloads list could not be read: {other:?}");
                    self.downloads.load_failed();
                }
            }
            return true;
        }
        let changed = self.lib.on_answer(token, answer);
        if changed {
            // The suggestions may have come (or gone): the page is covered, or comes back.
            self.follow_overlay(Instant::now());
        }
        changed
    }

    pub fn library(&self) -> &Library {
        &self.lib
    }

    /// The new tab page's Remove: the site's bookmarks go with its tile (`Library::remove_site_bookmarks`).
    pub fn remove_site_bookmarks(&mut self, url: &str) -> bool {
        self.lib.remove_site_bookmarks(url)
    }

    /// A Shopping searches widget looks at the history: the store is asked for the newest visits.
    pub fn ntp_ask_shop(&mut self) {
        self.lib.ask_shop();
    }

    /// The address the star is for: the page in front's, when it is an `http` or `https` page.
    fn star_url(&self) -> Option<String> {
        let p = self.page();
        let url = if p.committed.is_empty() {
            &p.url
        } else {
            &p.committed
        };
        recordable(url).then(|| url.clone())
    }

    /// The star and Ctrl+D: the page in front is bookmarked, or its bookmark removed. The answer: it is
    /// bookmarked now (None: it cannot be, or the bookmarks are not read yet).
    pub fn toggle_star(&mut self) -> Option<bool> {
        let url = self.star_url()?;
        let title = self.page().title.clone();
        self.lib.toggle_star(&url, &title)
    }

    /// The address field's text changed while it holds the keys (typed, not set by the app).
    pub fn address_typed(&mut self, text: &str) {
        let now = (self.clock)();
        if self.internal_page().is_some() {
            self.typed_over_page = true;
        }
        // The centered bar's field emptied: the recent pages and the bookmarks again.
        if self.omni == Omni::Open && text.trim().is_empty() {
            let front = self.front_address();
            self.lib.recent(&front);
            self.follow_overlay(Instant::now());
            return;
        }
        self.lib.typed(text, now);
        // The centered bar offers the open tabs that match too ("Switch to tab").
        if self.omni == Omni::Open {
            let front = self.active();
            let tabs: Vec<(&str, &str, &str)> = self
                .tabs
                .tabs()
                .iter()
                .filter_map(|t| {
                    self.pages
                        .get(&t.id)
                        .map(|p| (t.id.as_str(), p.url.as_str(), p.title.as_str()))
                })
                .collect();
            let hits = match_tabs(text, tabs, front, START_PAGE);
            self.lib.set_tab_hits(hits);
        }
        self.follow_overlay(Instant::now());
    }

    // ---- the centered address bar (Ctrl+L, PR 13) ----

    /// The centered bar now.
    pub fn omni(&self) -> Omni {
        self.omni
    }

    /// Ctrl+L: the centered bar opens over the page (its still), the page's address selected in it. Open already,
    /// it stays and its text is selected again: the text typed, the list and the row the arrows picked stay.
    pub fn open_omni(&mut self) -> Vec<UiAct> {
        if self.active().is_none() {
            return Vec::new();
        }
        if self.omni == Omni::Open {
            return vec![UiAct::SelectOmni];
        }
        // The inline field's list and the menus close; the pages over the page area stay under the bar.
        self.lib.end_suggest();
        self.close_menu();
        self.close_bookmark_menu();
        self.quick = Omni::Closed;
        self.omni = Omni::Open;
        // Its list starts with the recent pages and the bookmarks (the field holds the page's address, selected, not
        // typed text).
        let front = self.front_address();
        self.lib.recent(&front);
        self.follow_overlay(Instant::now());
        vec![UiAct::FocusOmni]
    }

    /// The address of the page in front (its committed one when there is one), left out of the recent pages.
    fn front_address(&self) -> String {
        let p = self.page();
        if p.committed.is_empty() {
            p.url.clone()
        } else {
            p.committed.clone()
        }
    }

    /// Who takes the keys for what is in front now (see `focus_under_omni`).
    pub fn focus_in_front(&self) -> UiAct {
        self.focus_under_omni()
    }

    /// Where the keys go once the centered bar is gone: the page open over the page area (history, shield,
    /// extensions, downloads), else the tab in front's page, or the toolbar field for a blank tab.
    fn focus_under_omni(&self) -> UiAct {
        self.focus_front()
    }

    /// Escape, a click outside it, or Enter: the centered bar closes. `fade`: it fades out over the still first
    /// (the window calls [`Shell::finish_omni`] when the fade is over); else the page comes back live now.
    pub fn close_omni(&mut self, fade: bool) -> Vec<UiAct> {
        if self.omni != Omni::Open {
            return Vec::new();
        }
        self.lib.end_suggest();
        // What was typed in the bar goes with it: the toolbar field shows the page's name, untouched.
        self.typed_over_page = false;
        self.omni = Omni::Closing;
        if fade {
            return Vec::new();
        }
        self.finish_omni()
    }

    /// The centered bar's fade is over: the page comes back live, and what is in front takes the keys (an open
    /// history, shield, extensions or downloads page, else the page, or the toolbar field for a blank tab; see
    /// `focus_under_omni`). Nothing when it was opened
    /// again (or closed another way) in the meantime.
    pub fn finish_omni(&mut self) -> Vec<UiAct> {
        if self.omni != Omni::Closing {
            return Vec::new();
        }
        self.omni = Omni::Closed;
        self.follow_overlay(Instant::now());
        vec![self.focus_under_omni()]
    }

    /// Enter in the centered bar: the row the arrows picked (an open tab comes to the front), else the text, as
    /// the inline field's Enter. A refused text keeps the bar open.
    pub fn submit_omni(&mut self, text: &str, fade: bool) -> Vec<UiAct> {
        if self.omni != Omni::Open {
            return Vec::new();
        }
        let picked = self.lib.selected().and_then(|i| self.lib.pick(i));
        if let Some(Picked::Tab(id)) = picked {
            return self.switch_from_omni(&id);
        }
        if !self.submit_address(text) {
            return Vec::new();
        }
        // A page tab that went somewhere is a new tab in front: the bar closed with the front change.
        if self.omni == Omni::Closed {
            return vec![self.focus_front()];
        }
        self.close_omni(fade)
    }

    /// A click on the row at `index` of the centered bar's list.
    pub fn pick_omni(&mut self, index: usize, fade: bool) -> Vec<UiAct> {
        match self.lib.pick(index) {
            Some(Picked::Tab(id)) => self.switch_from_omni(&id),
            Some(Picked::Url(url)) => {
                self.lib.end_suggest();
                if let (Some(url), Some(id)) =
                    (from_records(&url), self.active().map(str::to_string))
                {
                    self.go_to(&id, &url);
                }
                self.close_omni(fade)
            }
            None => Vec::new(),
        }
    }

    /// "Switch to tab": the bar closes at once and the tab comes to the front (its page, live, takes the keys).
    fn switch_from_omni(&mut self, id: &str) -> Vec<UiAct> {
        self.lib.end_suggest();
        self.omni = Omni::Closed;
        let acts = self.pick(id);
        // `pick` brought it to the front (which ends the bar's still); a tab gone since gives nothing.
        self.follow_overlay(Instant::now());
        if acts.is_empty() {
            vec![self.focus_under_omni()]
        } else {
            acts
        }
    }

    // ---- the quick message bar (Ctrl+Space, docs/quick-message.md) ----

    /// The quick message bar now.
    pub fn quick(&self) -> Omni {
        self.quick
    }

    /// Tells the engine the colour scheme pages see and the colour its views show before a page has painted (the
    /// theme, look plan P2).
    pub fn set_page_look(&mut self, look: fb_web::PageLook) {
        self.web.set_page_look(look);
    }

    /// Rounds the corners of the pages' views to `radius` device pixels (the window look with a page card, P4).
    pub fn set_page_corners(&mut self, radius: f64) {
        self.web.set_page_corners(radius);
    }

    /// The quick message bar's background wants the page's still (Blur or Both): only then is the bar an overlay that
    /// hides the page's view. Off and Dim draw over the live page (the bar's own window, a dim window).
    pub fn set_quick_still(&mut self, on: bool) {
        if self.quick_still == on {
            return;
        }
        self.quick_still = on;
        if self.quick != Omni::Closed {
            self.follow_overlay(Instant::now());
        }
    }

    /// The quick message bar is open (or on its way out) with a background that needs the page's still.
    fn quick_covers(&self) -> bool {
        self.quick != Omni::Closed && self.quick_still
    }

    /// Ctrl+Space: the quick message bar opens, its field empty and holding the keys; over the live page, or over the
    /// page's still when its background is Blur or Both. Open already, the same key closes it (Max, 2026-12-09: "make
    /// sure ctrl space closes the bar as well as opening it"); while it goes, the key opens it again. The centered
    /// bar, the inline list and the menus close; the pages over the page area stay under it.
    pub fn open_quick(&mut self) -> Vec<UiAct> {
        if self.active().is_none() {
            return Vec::new();
        }
        if self.quick == Omni::Open {
            return vec![UiAct::CloseQuick];
        }
        self.lib.end_suggest();
        self.close_menu();
        self.close_bookmark_menu();
        self.omni = Omni::Closed;
        self.quick = Omni::Open;
        self.follow_overlay(Instant::now());
        vec![UiAct::FocusQuick]
    }

    /// Escape or a click outside it: the quick message bar closes. `fade`: it fades out over the still first (the
    /// window calls [`Shell::finish_quick`] when the motion is over); else the page comes back live now.
    pub fn close_quick(&mut self, fade: bool) -> Vec<UiAct> {
        if self.quick != Omni::Open {
            return Vec::new();
        }
        self.quick = Omni::Closing;
        if fade {
            return Vec::new();
        }
        self.finish_quick()
    }

    /// The quick message bar's motion out is over: the page comes back live and takes the keys (see
    /// `focus_behind_quick`). Nothing when it was opened again (or closed another way) in the meantime.
    pub fn finish_quick(&mut self) -> Vec<UiAct> {
        if self.quick != Omni::Closing {
            return Vec::new();
        }
        self.quick = Omni::Closed;
        self.follow_overlay(Instant::now());
        vec![self.focus_behind_quick()]
    }

    /// Where the keys go after the quick message bar: the front tab's page, or the browser's own page open over it.
    /// Never the address field, not even on a blank tab or the new tab page (Max, 2026-12-18: closing the bar with
    /// Ctrl+Space opened the URL bar there).
    fn focus_behind_quick(&self) -> UiAct {
        self.keys_to_front()
    }

    /// Enter in the quick message bar: a text with more than blanks in it goes to the terminal's AI session
    /// ([`UiAct::QuickSend`], at most [`QUICK_TEXT_MAX`] characters) and the bar closes (`fade`: it pinches to a dot
    /// over the still first). A blank text does nothing.
    pub fn submit_quick(&mut self, text: &str, fade: bool) -> Vec<UiAct> {
        if self.quick != Omni::Open || text.trim().is_empty() {
            return Vec::new();
        }
        let text: String = text.trim().chars().take(QUICK_TEXT_MAX).collect();
        let mut acts = vec![UiAct::QuickSend(text)];
        acts.extend(self.close_quick(fade));
        acts
    }

    /// The address field let the keys go (or Enter, or Escape): the suggestions close.
    pub fn end_suggest(&mut self) {
        if self.lib.suggesting() {
            self.lib.end_suggest();
            self.follow_overlay(Instant::now());
        } else {
            self.lib.end_suggest();
        }
    }

    /// The toolbar field shows the page again (Escape in it, or it lost the keys with the centered bar closed): what
    /// was typed is dropped, so Enter on an internal page's name is its name once more.
    pub fn address_reset(&mut self) {
        self.typed_over_page = false;
    }

    /// The arrow keys in the address field: the suggestion picked moves.
    pub fn suggest_move(&mut self, delta: i32) {
        self.lib.move_selection(delta);
    }

    /// A click on the suggestion at `index`: the page in front goes there.
    pub fn pick_suggestion(&mut self, index: usize) -> Vec<UiAct> {
        let url = match self.lib.pick(index) {
            Some(Picked::Url(url)) => url,
            Some(Picked::Tab(id)) => {
                self.end_suggest();
                let acts = self.pick(&id);
                return if acts.is_empty() {
                    vec![UiAct::FocusPage]
                } else {
                    acts
                };
            }
            None => return Vec::new(),
        };
        self.end_suggest();
        let Some(url) = from_records(&url) else {
            return vec![UiAct::FocusPage];
        };
        match self.active().map(str::to_string) {
            Some(id) => {
                self.go_to(&id, &url);
                vec![UiAct::FocusPage]
            }
            None => Vec::new(),
        }
    }

    /// Ctrl+H: the history tab opens, or comes to the front (Max, 2026-12-12).
    pub fn toggle_history(&mut self) -> Vec<UiAct> {
        self.open_page(InternalPage::History)
    }

    /// The history page's close: its tab closes.
    pub fn close_history(&mut self) -> Vec<UiAct> {
        self.close_page(AppPage::History)
    }

    pub fn history_search(&mut self, text: &str) {
        self.lib.search_history(text);
    }

    /// The history page's delete button on the row at `index`.
    pub fn history_delete(&mut self, index: usize) {
        self.lib.delete_history_row(index);
    }

    /// Deletes the last `minutes` of history.
    pub fn history_delete_last(&mut self, minutes: i64) {
        let now = (self.clock)();
        // To a minute ahead: a visit stamped a moment after the click is in the range too.
        self.lib.delete_range(
            now.saturating_sub(minutes.saturating_mul(60_000)),
            now + 60_000,
        );
    }

    pub fn history_clear(&mut self) {
        self.lib.clear_history();
    }

    /// A click on the history page's row at `index`: the history tab goes there, as a web tab in its place
    /// (`go_to`).
    pub fn history_open_row(&mut self, index: usize) -> Vec<UiAct> {
        let Some(url) = self.lib.history_url(index) else {
            return Vec::new();
        };
        let Some(url) = from_records(&url) else {
            return Vec::new();
        };
        match self.active().map(str::to_string) {
            Some(id) => {
                self.go_to(&id, &url);
                vec![UiAct::FocusPage]
            }
            None => Vec::new(),
        }
    }

    /// A click on the sidebar's bookmark row at `index`: a folder opens or closes, a page opens in the tab in
    /// front.
    pub fn bookmark_click(&mut self, index: usize) -> Vec<UiAct> {
        let Some(row) = self.lib.bookmark_rows().into_iter().nth(index) else {
            return Vec::new();
        };
        if row.folder {
            self.lib.toggle_folder(row.id);
            return Vec::new();
        }
        // The tab in front goes there; a page tab becomes a web tab in its place (`go_to`).
        let Some(url) = from_records(&row.url) else {
            return Vec::new();
        };
        match self.active().map(str::to_string) {
            Some(id) => {
                self.go_to(&id, &url);
                vec![UiAct::FocusPage]
            }
            None => Vec::new(),
        }
    }

    /// The bookmarks section's new folder button.
    pub fn add_bookmark_folder(&mut self) {
        self.lib.add_folder();
    }

    /// A right click on the bookmark row at `index`: its menu, over the live page.
    pub fn open_bookmark_menu(&mut self, index: usize) {
        let Some(row) = self.lib.bookmark_rows().into_iter().nth(index) else {
            return;
        };
        self.close_menu();
        self.menu_opens();
        self.bookmark_menu = Some(row.id);
        self.follow_overlay(Instant::now());
    }

    /// The bookmark menu closes, and the toolbar's menu with it (PR 30): every place that ends the one (a page, a
    /// menu or the centered bar opening) ends the other too.
    pub fn close_bookmark_menu(&mut self) {
        let bookmark = self.bookmark_menu.take().is_some();
        let tool = self.tool_menu.take().is_some();
        if bookmark || tool {
            self.follow_overlay(Instant::now());
        }
    }

    /// A right click on a toolbar tool (PR 30): its menu, over the live page.
    pub fn open_tool_menu(&mut self, tool: crate::toolbar::Tool) {
        self.close_menu();
        self.bookmark_menu = None;
        self.end_suggest();
        self.menu_opens();
        self.tool_menu = Some(tool);
        self.follow_overlay(Instant::now());
    }

    /// The toolbar's menu closes (a press outside it or a pick).
    pub fn close_tool_menu(&mut self) {
        if self.tool_menu.take().is_some() {
            self.follow_overlay(Instant::now());
        }
    }

    /// The tool whose menu is open.
    pub fn tool_menu(&self) -> Option<&crate::toolbar::Tool> {
        self.tool_menu.as_ref()
    }

    /// A row of the toolbar's menu: the menu closes, and the tool and what to do are handed back (the pins are the
    /// window's to keep).
    pub fn tool_menu_pick(
        &mut self,
        item: usize,
    ) -> Option<(crate::toolbar::Tool, crate::toolbar::MenuAct)> {
        let tool = self.tool_menu.clone()?;
        let act = crate::toolbar::menu(&tool).get(item).map(|(a, _)| *a);
        self.close_tool_menu();
        act.map(|a| (tool, a))
    }

    /// The extension of the toolbar's button at `index` (in the buttons' order).
    pub fn ext_button_tool(&self, index: usize) -> Option<crate::toolbar::Tool> {
        self.exts
            .buttons()
            .into_iter()
            .nth(index)
            .map(|b| crate::toolbar::Tool::Ext(b.id))
    }

    /// Pins or unpins an extension's button (the toolbar's menu, the Toolbar section's box).
    pub fn set_ext_pinned(&mut self, id: &str, on: bool) {
        self.exts.set_pin(id, on);
    }

    /// A row of the bookmark menu: the menu closes, then the row acts.
    pub fn bookmark_menu_pick(&mut self, item: usize) -> Vec<UiAct> {
        let Some(id) = self.bookmark_menu else {
            return Vec::new();
        };
        let act = self
            .lib
            .bookmark_menu(id)
            .into_iter()
            .nth(item)
            .map(|(a, _)| a);
        self.close_bookmark_menu();
        let Some(act) = act else {
            return Vec::new();
        };
        match self.lib.bookmark_act(id, &act) {
            Ok(Some(url)) if act == BookmarkAct::OpenNewTab => {
                let Some(url) = from_records(&url) else {
                    return Vec::new();
                };
                let tab = self.new_tab(&url, Place::End, true);
                self.focus_when_ready = Some(tab);
                vec![UiAct::FocusPage]
            }
            Ok(_) => Vec::new(),
            Err(e) => {
                log::info!("the bookmark menu: {e}");
                Vec::new()
            }
        }
    }

    // ---- downloads ----

    /// The engine asks about a download (`file` is the name it proposes): it is saved under a clean, unique
    /// name in the downloads folder, or refused when there is none.
    fn begin_download(&mut self, id: u64, file: &str, url: &str) {
        let now = (self.clock)();
        // The folder was made at the start, on a worker; it is made here only when it is gone (a download in the
        // first moment, or the folder was deleted), and a folder that cannot be made refuses the download. The free
        // name is looked up here, on the window's thread: at most `COPIES_MAX` + 2 checks, as few as the copies of
        // the name the folder holds.
        // sync-ok: one folder check and a bounded name check, once per download
        let ready = self.downloads.folder().is_some_and(|f| {
            f.is_dir()
                || std::fs::create_dir_all(f)
                    .inspect_err(|e| log::warn!("the downloads folder could not be made: {e}"))
                    .is_ok()
        });
        let path = if ready {
            self.downloads.begin(id, url, file, now, Path::exists)
        } else {
            None
        };
        if path.is_none() {
            log::info!("a download was refused (no folder, or no free name)");
        }
        self.web.answer_download(id, path);
    }

    /// Ctrl+J and the downloads button: the downloads tab opens, or comes to the front (Max, 2026-12-12).
    pub fn toggle_downloads(&mut self) -> Vec<UiAct> {
        self.open_page(InternalPage::Downloads)
    }

    /// The list's close: its tab closes.
    pub fn close_downloads(&mut self) -> Vec<UiAct> {
        self.close_page(AppPage::Downloads)
    }

    /// Pause, resume or cancel on the list's row `id`.
    pub fn download_control(&mut self, id: i64, control: DownloadControl) {
        if let Some(engine) = self.downloads.control(id, control) {
            self.web.download_control(engine, control);
        }
    }

    /// Open on the list's row `id`: a finished download's file opens with its app. The disk is not looked at here
    /// (a network share or a removed drive could hold the UI): the launch worker does, and a file moved or deleted
    /// since comes back as [`Shell::download_gone`] (audit 2026-12-07, finding 19; review of PR 31, 6).
    pub fn download_open(&mut self, id: i64) -> Vec<UiAct> {
        self.downloads
            .open_target(id)
            .map(|p| vec![UiAct::OpenFile(id, p)])
            .unwrap_or_default()
    }

    /// Show in folder on the list's row `id`, checked by the worker as for Open.
    pub fn download_show(&mut self, id: i64) -> Vec<UiAct> {
        self.downloads
            .folder_target(id)
            .map(|p| vec![UiAct::ShowInFolder(id, p)])
            .unwrap_or_default()
    }

    /// The launch worker found no file for the row `id`: the row says so and offers only Remove.
    pub fn download_gone(&mut self, id: i64) {
        self.downloads.mark_gone(id);
    }

    /// Remove from the list on the row `id` (the file stays).
    pub fn download_remove(&mut self, id: i64) {
        self.downloads.remove(id);
    }

    // ---- find in page ----

    /// Ctrl+F: the bar opens (or its field takes the keys again, its text selected). A text it holds is
    /// searched again.
    pub fn open_find(&mut self) -> Vec<UiAct> {
        // A page tab's Slint page has no find (its settings page has its own search field).
        if self.internal_page().is_some() {
            return Vec::new();
        }
        self.close_menu();
        self.close_bookmark_menu();
        if !self.find.open {
            self.find.open = true;
            if !self.find.query.is_empty()
                && let Some(id) = self.active().map(str::to_string)
            {
                self.find.matches = None;
                self.start_find(&id);
            }
        }
        vec![UiAct::FocusFind]
    }

    /// The find field's text changed: it is searched for (an empty one ends the search).
    pub fn find_typed(&mut self, text: &str) {
        if !self.find.open || self.find.query == text {
            return;
        }
        self.find.query = text.to_string();
        self.find.matches = None;
        self.find.error = None;
        let Some(id) = self
            .active()
            .map(str::to_string)
            .filter(|id| self.has_view(id))
        else {
            return;
        };
        if text.is_empty() {
            self.web.find(&id, FindAsk::Stop);
        } else {
            self.start_find(&id);
        }
    }

    /// Searches the tab's page for the bar's text, as a new find with a number of its own. A tab whose page is not
    /// made yet is searched once its page has loaded (`WebEvent::Nav`'s arm), not now.
    fn start_find(&mut self, id: &str) {
        self.find_seq += 1;
        if !self.has_view(id) || !self.pages.get(id).is_some_and(|p| p.ready) {
            return;
        }
        let ask = FindAsk::Start {
            text: self.find.query.clone(),
            seq: self.find_seq,
        };
        self.web.find(id, ask);
    }

    /// Enter, Shift+Enter, the arrows, F3: the next match (`forward`) or the one before.
    pub fn find_step(&mut self, forward: bool) {
        if !self.find.open || self.find.query.is_empty() {
            return;
        }
        if let Some(id) = self.active().map(str::to_string)
            && self.has_view(&id)
        {
            let ask = if forward {
                FindAsk::Next
            } else {
                FindAsk::Previous
            };
            self.web.find(&id, ask);
        }
    }

    /// Escape or the close button: the marks go and the page takes the keys. The text is kept for the next
    /// Ctrl+F.
    pub fn close_find(&mut self) -> Vec<UiAct> {
        if !self.find.open {
            return Vec::new();
        }
        self.find.open = false;
        self.find.matches = None;
        self.find.error = None;
        if !self.find.query.is_empty()
            && let Some(id) = self.active().map(str::to_string)
            && self.has_view(&id)
        {
            self.web.find(&id, FindAsk::Stop);
        }
        vec![UiAct::FocusPage]
    }

    pub fn find_bar(&self) -> &FindBar {
        &self.find
    }

    // ---- the engine's events ----

    /// Takes in one event of the engine. A key the page handed over may ask the window for something.
    pub fn on_event(&mut self, e: WebEvent) -> Vec<UiAct> {
        match e {
            WebEvent::Pump => self.web.pump(),
            WebEvent::Runtime(r) => {
                if let Ok(v) = &r {
                    self.runtime = Some(v.clone());
                }
                self.web.runtime_checked(r);
            }
            WebEvent::Extension { folder, result } => match self.exts.on_added(&folder, &result) {
                Some(done) => {
                    if done {
                        self.settled();
                    }
                    self.flush_ext();
                    self.exts_changed();
                }
                None => self.extension_answered(result),
            },
            WebEvent::Extensions(list) => {
                if self.exts.on_list(list) {
                    self.settled();
                }
                self.flush_ext();
            }
            WebEvent::ExtensionChanged { id, change, result } => {
                // A popup of an extension that is off or gone closes.
                if result.is_ok()
                    && change != fb_web::ExtChange::Enabled(true)
                    && let Some((_, entry, _)) = &self.ext_popup
                    && self
                        .exts
                        .registry()
                        .get(entry)
                        .and_then(|e| e.engine_id.as_deref())
                        == Some(id.as_str())
                {
                    self.close_ext_popup("its extension was turned off or removed");
                }
                if self.exts.on_changed(&id, change, result) {
                    self.settled();
                }
                self.flush_ext();
                self.exts_changed();
            }
            WebEvent::View { event, .. } => return self.on_popup_event(*event),
            WebEvent::Bridge {
                tab,
                context,
                payload,
            } => {
                // The tab's own document decides who the bridge speaks for: the new tab page, or a store page.
                if self.ntp_on.contains_key(&tab) {
                    self.ntp_on.insert(tab.clone(), Some(context));
                    if self.ntp_inbox.len() >= 256 {
                        self.ntp_inbox.remove(0);
                    }
                    self.ntp_inbox.push((tab, payload));
                    return Vec::new();
                }
                return self.on_store_bridge(&tab, context, &payload);
            }
            WebEvent::Script { id, result } if id >= HELPER_IDS => {
                self.helper_done.push(HelperDone::Script(id, result));
            }
            WebEvent::Cdp { id, result, .. } if id >= HELPER_IDS => {
                self.helper_done.push(HelperDone::Cdp(id, result));
            }
            WebEvent::Cdp { id, result, .. } if (TONE_IDS..HELPER_IDS).contains(&id) => {
                self.tone_done.push((id, result));
            }
            WebEvent::Script { id, result } if id >= OWN_SCRIPTS => self.own_answer(id, &result),
            WebEvent::Script { id, result } | WebEvent::Cdp { id, result, .. } => {
                self.keep_answer(id, result)
            }
            WebEvent::Suspended { tab, ok } => {
                // Still behind the front tab with its view, and not woken since it was asked (an answer that comes
                // after the tab was fronted and left again is old): the engine's answer counts.
                if ok
                    && self.has_view(&tab)
                    && self.active() != Some(tab.as_str())
                    && self.sleeper.suspend_was_asked(&tab)
                {
                    self.suspended.insert(tab);
                } else {
                    if !ok {
                        log::info!("a tab behind could not be suspended: it waits for level 2");
                    }
                    if !self.suspended.contains(&tab) {
                        self.scroll.remove(&tab);
                    }
                }
            }
            WebEvent::Resumed { tab } => {
                // A call woke the page (a script, a navigation, a find): it is awake again.
                self.woke_from_level_1(&tab);
            }
            WebEvent::Audio { tab, playing } => {
                if playing && self.pages.contains_key(&tab) {
                    self.audio.insert(tab);
                } else {
                    self.audio.remove(&tab);
                }
            }
            WebEvent::Still { token, png, .. } if crate::thumbs::Thumbs::owns(token) => {
                self.thumbs.arrived(token, png);
            }
            WebEvent::Still { token, png, .. } if token >= HELPER_IDS => {
                self.helper_done.push(HelperDone::Still(token, png));
            }
            WebEvent::Still { tab, token, png } => match self.air.hold {
                // The e2e's late still (PR 23): kept back as a slow engine would.
                // Due `d` after its ask, on the clock the shell was given (the tick's `now`, a test's too).
                Some(d) => {
                    let asked = self
                        .air
                        .last_ask
                        .filter(|a| a.0 == token)
                        .map_or_else(Instant::now, |a| a.1);
                    self.air.held.push((asked + d, tab, token, png));
                }
                None => self.still_arrived(&tab, token, png),
            },
            WebEvent::Key { key, .. } => {
                return self.on_key(
                    &Key::new(page_vk(&key), key.ctrl, key.shift, key.alt),
                    key.repeat,
                );
            }
            WebEvent::NewTab { tab, url } => {
                if let Some(p) = self.pages.get_mut(&tab) {
                    p.opened += 1;
                }
                // The tab opens beside its page, in front, as Chrome does for a click on a `target=_blank` link.
                // Its page takes the keys once its view exists; the address field lets them go now.
                let id = self.new_tab_by_page(&url, tab);
                self.focus_when_ready = Some(id);
                return vec![UiAct::FocusPage];
            }
            WebEvent::Permission {
                tab,
                id,
                kind,
                origin,
            } => {
                // A request of a tab that is gone is denied, never asked.
                if self.pages.contains_key(&tab) {
                    self.perms.request(&tab, id, kind, &origin);
                } else {
                    self.web.answer_permission(id, false);
                }
                self.flush_perms();
            }
            WebEvent::Download {
                tab, id, file, url, ..
            } => {
                self.download_tabs.insert(id, tab.clone());
                self.begin_download(id, &file, &url);
                // The page stays where it was, so the bar shows its address again, and its count.
                self.back_to_committed(&tab);
                self.keep_blocked_count(&tab);
            }
            WebEvent::DownloadProgress {
                id,
                received,
                total,
                state,
            } => {
                let now = (self.clock)();
                self.downloads.progress(id, received, total, state, now);
                if state.ended() {
                    self.download_tabs.remove(&id);
                }
            }
            WebEvent::Found { tab, seq, result } => {
                // Only the front page's find is shown; an answer that comes after the bar closed, or for an older
                // text, is dropped.
                if self.find.open
                    && seq == self.find_seq
                    && self.active() == Some(tab.as_str())
                    && !self.find.query.is_empty()
                {
                    match result {
                        Ok(m) => {
                            self.find.matches = Some(m);
                            self.find.error = None;
                        }
                        Err(why) => {
                            log::info!("find: {why}");
                            self.find.matches = None;
                            self.find.error = Some(why);
                        }
                    }
                }
            }
            WebEvent::AppLink { scheme, site, .. } => {
                log::info!("an app link ({scheme}) from {site} was not opened");
            }
            WebEvent::Note { note, .. } => {
                // A refused certificate marks its site: the person may go on past the engine's warning, and
                // no page of that site, in any tab, may then show as secure.
                if note.kind() == fb_web::NoteKind::Cert && !note.site().is_empty() {
                    self.cert_errors.insert(note.site().to_string());
                }
                log::debug!(
                    "web {:?} {} from {} {}",
                    note.kind(),
                    note.site(),
                    note.from(),
                    note.word()
                );
            }
            WebEvent::Refused { tab, .. } => {
                log::info!("a navigation was refused");
                self.back_to_committed(&tab);
            }
            WebEvent::Blocked { tab } => {
                if let Some(p) = self.pages.get_mut(&tab) {
                    p.blocked = p.blocked.saturating_add(1);
                }
            }
            // The page in front took the keys (a click on it): a popup over it closes, as in Chrome.
            WebEvent::Focus { tab, has: true } if self.active() == Some(tab.as_str()) => {
                self.close_ext_popup("the page took the keys");
            }
            WebEvent::Focus { .. } | WebEvent::FullScreen { .. } => {}
            e => return self.on_page_event(e),
        }
        Vec::new()
    }

    /// A navigation left the document in front in place (a download, a failure): it gets its count back, with
    /// what was blocked for it since.
    fn keep_blocked_count(&mut self, tab: &str) {
        if let Some(p) = self.pages.get_mut(tab) {
            p.restore_blocked();
        }
    }

    /// A navigation that did not happen (refused, failed, a download): the bar shows the address the page
    /// is really at again, not the one typed.
    fn back_to_committed(&mut self, tab: &str) {
        if let Some(p) = self.pages.get_mut(tab) {
            p.back_to_committed();
        }
    }

    /// An event of one tab's page. The answer: who takes the keys, when the page in front became ready to.
    fn on_page_event(&mut self, e: WebEvent) -> Vec<UiAct> {
        let e = self.alias_ntp(e);
        let tab = match &e {
            WebEvent::Ready { tab }
            | WebEvent::Failed { tab, .. }
            | WebEvent::Loading { tab, .. }
            | WebEvent::Loaded { tab, .. }
            | WebEvent::Url { tab, .. }
            | WebEvent::SameDocument { tab, .. }
            | WebEvent::Title { tab, .. }
            | WebEvent::History { tab, .. }
            | WebEvent::Favicon { tab, .. }
            | WebEvent::Gone { tab, .. } => tab.clone(),
            _ => return Vec::new(),
        };
        // The page went to another origin, or its process ended: what was asked of it, or allowed it, ends.
        match &e {
            WebEvent::Url { url, .. } => self
                .perms
                .tab_moved(&tab, fb_web::walls::origin_of(url).as_deref()),
            WebEvent::Gone { .. } => self.perms.tab_moved(&tab, None),
            _ => {}
        }
        self.flush_perms();
        let probe_tab = self.ext_tab.as_deref() == Some(tab.as_str());
        if self.pages.contains_key(&tab) {
            match &e {
                // A page that loads again is awake (the menu's Reload woke a suspended one).
                WebEvent::Loading { .. } => {
                    self.woke_from_level_1(&tab);
                }
                // A page whose process ended neither sleeps nor plays: a new view says its own sound.
                WebEvent::Gone { .. } => {
                    self.woke_from_level_1(&tab);
                    self.audio.remove(&tab);
                }
                _ => {}
            }
        }
        // A new document off the store: the store bridge's context of the old one is let go. Its id may name a world
        // of the new page once the renderer changes (a cross-site move). A new store page's bridge speaks again
        // with its own context.
        if let WebEvent::Url { url, .. } = &e
            && !self.is_store_url(url)
        {
            self.store_tabs.remove(&tab);
        }
        // A closed tab's last words are dropped.
        let Some(p) = self.pages.get_mut(&tab) else {
            return Vec::new();
        };
        // The document may change (a reload raises no `Url`, and a new renderer numbers its nodes from low again).
        if matches!(
            e,
            WebEvent::Loading { .. } | WebEvent::Url { .. } | WebEvent::Gone { .. }
        ) {
            self.doc_seq += 1;
            p.doc_gen = self.doc_seq;
        }
        match e {
            WebEvent::Ready { .. } => {
                p.ready = true;
                p.failed = None;
                if probe_tab {
                    self.ask_extension();
                }
                // The profile can be reached now: the start's extensions are brought in step.
                if self.exts.settle() == Settle::Waiting {
                    self.exts.engine_ready();
                    self.settle_at.get_or_insert_with(Instant::now);
                    self.flush_ext();
                }
                if self.focus_when_ready.as_deref() == Some(tab.as_str()) {
                    self.focus_when_ready = None;
                    if self.active() == Some(tab.as_str()) {
                        return vec![self.focus_front()];
                    }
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
                p.ready = false;
                p.loading = false;
                p.failed = Some(why);
                if missing_runtime {
                    p.title = "The Microsoft Edge WebView2 Runtime is not installed".to_string();
                }
            }
            WebEvent::Loading { nav, .. } => {
                p.loading = true;
                p.nav = nav;
                // A new page (or a redirect on the way to it): its own count starts. The count of the document
                // in front is kept until the navigation commits, for a navigation that leaves it in place.
                p.blocked_kept = Some(p.blocked_kept.unwrap_or(0).saturating_add(p.blocked));
                p.blocked = 0;
            }
            WebEvent::Url { url, .. } => {
                // A new document: the count since the navigation began is its own.
                p.blocked_kept = None;
                p.committed.clone_from(&url);
                p.url = url;
            }
            WebEvent::SameDocument { url, .. } => {
                // The same document stays (a `#fragment`, `history.pushState`): should a navigation have begun for
                // it, the document keeps its count.
                p.restore_blocked();
                p.committed.clone_from(&url);
                // A step inside the page is a visit: the engine says no `Loaded` for `history.pushState` (single-page
                // sites such as YouTube or GitHub), and the page's next title is then the new address's (audit
                // 2026-12-06, 3). A step that only changes the `#fragment` is not (an anchor, a scroll-spy), and a
                // tab's steps count at most once a second, the newest after (review of PR 19, 4): a page that moves
                // its address as you pan or scroll must not flood the history.
                if recordable(&url) && without_fragment(&p.visited) != without_fragment(&url) {
                    p.visited.clone_from(&url);
                    let title = p.title.clone();
                    let now = (self.clock)();
                    self.lib.step_visit(&tab, &url, &title, now);
                }
                p.url = url;
            }
            WebEvent::Title { title, .. } => {
                p.title = title;
                // The page already recorded changed its title: the history gets the new one.
                if !p.visited.is_empty()
                    && without_fragment(&p.visited) == without_fragment(&p.committed)
                {
                    let (url, title) = (p.visited.clone(), p.title.clone());
                    let now = (self.clock)();
                    self.lib.title(&url, &title, now);
                }
            }
            WebEvent::History {
                can_back,
                can_forward,
                ..
            } => {
                p.can_back = can_back;
                p.can_forward = can_forward;
            }
            WebEvent::Favicon { png, url, .. } => {
                // Another site with the same bytes is a change too (that site gets the icon); another page of the
                // same site is not.
                let other_site =
                    fb_web::url::host_label(&p.favicon_url) != fb_web::url::host_label(&url);
                if p.favicon != png || other_site {
                    p.favicon = png;
                    p.favicon_gen += 1;
                }
                p.favicon_url = url;
            }
            WebEvent::Loaded { ok, url, nav, .. } => {
                p.loading = false;
                if ok {
                    // A document committed (a reload changes no address, so it raises no `Url`).
                    p.blocked_kept = None;
                } else if nav == p.nav {
                    // The navigation failed (or became a download): the document in front stays, with its count,
                    // and the bar shows where the page is again.
                    p.restore_blocked();
                    p.back_to_committed();
                }
                if ok {
                    p.loaded += 1;
                    // A page that loaded well at a new address is a visit (not a reload, nor the first load
                    // of a restored or woken tab: their address was recorded when it was visited).
                    let at = if p.committed.is_empty() {
                        url.clone()
                    } else {
                        p.committed.clone()
                    };
                    // A `#fragment` step's `Loaded` is no new page (review of PR 19, 4).
                    if recordable(&at) && without_fragment(&p.visited) != without_fragment(&at) {
                        p.visited.clone_from(&at);
                        let title = p.title.clone();
                        let now = (self.clock)();
                        self.lib.visit(&at, &title, now);
                    }
                    // A tab woken from level 2 gets its scroll position back on its first good load (not on the
                    // blank page a held tab waits on), only if that load is of the address it slept at.
                    if url != START_PAGE
                        && let Some((at, x, y)) = self.restore.remove(&tab)
                        && at == url
                    {
                        self.own_seq += 1;
                        self.web.run_script(
                            &tab,
                            self.own_seq,
                            &format!("window.scrollTo({x}, {y})"),
                        );
                    }
                    // The blank page the extension's wait shows never opens the popup.
                    if probe_tab && url != START_PAGE {
                        self.maybe_open_popup();
                    }
                    // A front page that finished loading gets its picture taken once it has painted (the tab
                    // switch's slide wants a fresh one of the page left).
                    if self.active() == Some(tab.as_str()) {
                        self.thumbs.poke(Instant::now());
                    }
                    // A front page that loaded (anew, or a woken one) is searched for the open bar's text.
                    if self.find.open
                        && !self.find.query.is_empty()
                        && self.active() == Some(tab.as_str())
                    {
                        self.find.matches = None;
                        self.start_find(&tab);
                    }
                }
            }
            WebEvent::Gone { why, .. } => {
                // The page's process or the whole browser ended: the page no longer works. A reload makes a
                // new view at the same address.
                log::warn!("a page is gone: {why}");
                p.ready = false;
                p.loading = false;
                p.failed = Some(why);
                // The page's title is no longer shown, so a later page with the same title shows it again.
                p.title.clear();
            }
            _ => {}
        }
        Vec::new()
    }
}

/// A scroll read's answer (`[x, y]`, the engine's JSON) as two finite numbers that are not both 0.
fn scroll_of(json: &str) -> Option<(f64, f64)> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    let (x, y) = (v.get(0)?.as_f64()?, v.get(1)?.as_f64()?);
    (x.is_finite() && y.is_finite() && (x != 0.0 || y != 0.0)).then_some((x, y))
}

/// The address without its `#fragment`: two that differ only there are the same page.
fn without_fragment(url: &str) -> &str {
    url.split_once('#').map_or(url, |(page, _)| page)
}

/// An address the history and the bookmarks keep: an `http` or `https` page.
pub fn recordable(url: &str) -> bool {
    let lower = url.get(..8).unwrap_or(url).to_ascii_lowercase();
    lower.starts_with("https://") || lower.starts_with("http://")
}

/// An address read from `browser.db` that the engine may open: an `http` or `https` page. The app writes no
/// other, but the file may have been changed or damaged: a `javascript:` or `file:` address from it is never
/// opened. (Not the address field's stricter rule: a visited address may be longer than the field takes.)
pub fn from_records(url: &str) -> Option<String> {
    if recordable(url) {
        Some(url.to_string())
    } else {
        log::warn!("an address from the records was not opened: it is not a web page");
        None
    }
}

/// A saved address the engine may open (the address field's rule: `http`, `https`, `about:blank`), in its
/// parsed form. Anything else (an extension page, a `file:` address) is not restored.
pub fn restorable(url: &str) -> Option<String> {
    // A saved address is a full one: text with no scheme is not guessed at.
    if !(url.eq_ignore_ascii_case(START_PAGE) || url.contains("://")) {
        return None;
    }
    normalize_url(url).ok()
}

/// The address a tab is saved with, so the restore opens it again: the address itself when it may be
/// restored, else its origin (an address over the length cap, from a link or a redirect), else none.
pub fn savable(url: &str) -> Option<String> {
    if let Some(u) = restorable(url) {
        return Some(u);
    }
    let rest = url.find("://").map(|at| at + 3)?;
    let end = url[rest..]
        .find(['/', '?', '#'])
        .map_or(url.len(), |n| rest + n);
    restorable(&format!("{}/", &url[..end]))
}

/// The title a tab is saved with: none for a page that failed (its title is then the error, not the
/// page's).
/// Does an icon read at `icon_url` belong to the site a tab is saved at? Same host name, else it is dropped.
fn icon_site_matches(icon_url: &str, tab_url: &str) -> bool {
    let site = |u: &str| {
        let h = fb_web::url::host_label(u).to_ascii_lowercase();
        h.strip_prefix("www.").map(str::to_string).unwrap_or(h)
    };
    !icon_url.is_empty() && site(icon_url) == site(tab_url)
}

/// May a saved icon be taken back for a tab at `tab_url`? Its address is http(s), and on the tab's own site.
fn saved_icon_ok(icon_url: &str, tab_url: &str) -> bool {
    (icon_url.starts_with("https://") || icon_url.starts_with("http://"))
        && icon_site_matches(icon_url, tab_url)
}

fn saved_title(p: &PageState) -> String {
    if p.failed.is_some() {
        String::new()
    } else {
        clean_title(&p.title)
    }
}

/// A row's title: the page's title, else its address, else "New tab".
pub fn tab_title(p: &PageState) -> String {
    if !p.title.trim().is_empty() {
        p.title.clone()
    } else if !shown_address(&p.url).is_empty() {
        p.url.clone()
    } else {
        "New tab".to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fb_tabs::keymap::vk;
    use fb_web::fake::{Call, FakeWeb};
    use std::sync::{Arc, Mutex};

    #[test]
    fn a_page_gets_its_kept_count_back_once() {
        let mut p = PageState {
            blocked: 2,
            blocked_kept: Some(5),
            ..PageState::default()
        };
        p.restore_blocked();
        assert_eq!((p.blocked, p.blocked_kept), (7, None));
        p.restore_blocked();
        assert_eq!((p.blocked, p.blocked_kept), (7, None));
        let mut full = PageState {
            blocked: u32::MAX,
            blocked_kept: Some(1),
            ..PageState::default()
        };
        full.restore_blocked();
        assert_eq!(full.blocked, u32::MAX);
    }

    #[test]
    fn the_bar_goes_back_to_the_committed_address_only_when_there_is_one() {
        let mut p = PageState {
            url: "https://typed.example/".into(),
            committed: "https://a.example/".into(),
            ..PageState::default()
        };
        p.back_to_committed();
        assert_eq!(p.url, "https://a.example/");
        let mut fresh = PageState {
            url: "https://typed.example/".into(),
            ..PageState::default()
        };
        fresh.back_to_committed();
        assert_eq!(fresh.url, "https://typed.example/");
    }

    type Seen = Arc<Mutex<Vec<WebEvent>>>;

    /// A shell with no downloads folder (every download refused).
    fn shell() -> (Shell, FakeWeb, Seen) {
        shell_with(None)
    }

    /// A shell whose downloads go to `folder`.
    fn shell_with(folder: Option<PathBuf>) -> (Shell, FakeWeb, Seen) {
        let seen: Seen = Arc::default();
        let keep = Arc::clone(&seen);
        let fake = FakeWeb::new(Arc::new(move |e| keep.lock().unwrap().push(e)));
        (Shell::new(Box::new(fake.clone()), folder), fake, seen)
    }

    /// The theme reaches the engine through the shell (look plan P2).
    #[test]
    fn the_theme_is_handed_to_the_engine() {
        let (mut s, fake, _seen) = shell();
        let look = fb_web::PageLook {
            scheme: fb_web::ColorScheme::Light,
            background: [0xf5, 0xf2, 0xeb],
        };
        s.set_page_look(look);
        assert!(fake.calls().contains(&fb_web::fake::Call::PageLook(look)));
    }

    fn rect(w: i32) -> PhysRect {
        PhysRect {
            x: 0,
            y: 36,
            w,
            h: 500,
        }
    }

    /// Feeds every event the fake has said so far into the shell, until it says nothing new.
    /// The engine's events, then the window's frame with a still drawn (as the real window does after each).
    fn drain(s: &mut Shell, seen: &Seen) {
        loop {
            let next: Vec<WebEvent> = seen.lock().unwrap().drain(..).collect();
            if next.is_empty() {
                return;
            }
            for e in next {
                s.on_event(e);
            }
            if let Some(t) = s.covering() {
                s.hide_behind_still(t, true);
            }
        }
    }

    /// The engine's events only: a still that arrives stays under the view (the window has not taken it yet).
    fn drain_events(s: &mut Shell, seen: &Seen) {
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

    fn loaded_in(tab: &str, url: &str) -> WebEvent {
        WebEvent::Loaded {
            tab: tab.into(),
            url: url.into(),
            ok: true,
            status: "0".into(),
            nav: 9,
        }
    }

    fn loaded(url: &str) -> WebEvent {
        loaded_in("t1", url)
    }

    fn ctrl(v: u32) -> Key {
        Key::new(v, true, false, false)
    }

    /// The downloads list's id of the row at `i` (-1: no row there).
    fn row(s: &Shell, i: usize) -> i64 {
        s.downloads().items().get(i).map_or(-1, |x| x.id)
    }

    /// The tabs' ids in order.
    fn order(s: &Shell) -> Vec<String> {
        s.tabs().ids()
    }

    /// A shell whose ad blocker has an engine with one network rule and one hide rule.
    fn blocking() -> (Shell, FakeWeb, Seen) {
        let (s, fake, seen) = shell();
        let mut s = s.with_shield(Shield::new(
            fb_adblock::Switches::default(),
            vec!["a".into()],
        ));
        s.take_requests();
        s.adblock_update(fb_adblock::Update::Engine {
            engine: Box::new(fb_adblock::engine::compile([
                "||ads.example^\nshop.example##.ad",
            ])),
            resources: Vec::new(),
            status: fb_adblock::Status::default(),
        });
        (s, fake, seen)
    }

    /// Audit 2026-12-13, 19: with blocking off everywhere every request still waited for the app.
    #[test]
    fn the_engine_has_no_request_filter_while_blocking_is_off_everywhere() {
        let (mut s, fake, seen) = blocking();
        s.open("https://shop.example/", rect(800));
        drain(&mut s, &seen);
        assert!(fake.state.borrow().requests.is_some());
        s.shield_switch(true);
        assert!(fake.state.borrow().requests.is_none());
        s.shield_switch(true);
        assert!(fake.state.borrow().requests.is_some());
    }

    #[test]
    fn the_engine_asks_the_shells_blocker_and_each_tab_counts_its_blocked_requests() {
        let (mut s, fake, seen) = blocking();
        s.open("https://shop.example/", rect(800));
        drain(&mut s, &seen);
        let filter = fake.state.borrow().requests.clone().unwrap();
        let scripts = fake.state.borrow().page_scripts.clone().unwrap();
        let ask = |url: &str| {
            filter(&fb_web::WebRequest {
                url,
                page: "https://shop.example/",
                kind: fb_web::ResourceKind::Script,
                method: "get",
            })
        };
        assert!(ask("https://ads.example/a.js"));
        assert!(!ask("https://shop.example/app.js"));
        assert!(
            scripts
                .script("https://shop.example/")
                .unwrap()
                .contains(".ad{")
        );
        for _ in 0..2 {
            s.on_event(WebEvent::Blocked { tab: "t1".into() });
        }
        // A closed tab's word is dropped.
        s.on_event(WebEvent::Blocked { tab: "t9".into() });
        s.on_event(WebEvent::Url {
            tab: "t1".into(),
            url: "https://shop.example/".into(),
        });
        let v = s.view().shield;
        assert_eq!(
            (v.count, v.site.as_str(), v.site_on, v.on),
            (2, "shop.example", true, true)
        );
        // A new navigation starts the page's count again.
        s.on_event(WebEvent::Loading {
            tab: "t1".into(),
            url: "https://shop.example/next".into(),
            nav: 2,
        });
        assert_eq!(s.view().shield.count, 0);
        // It became a download: the document in front stays, and so does its count (with one blocked since).
        s.on_event(WebEvent::Blocked { tab: "t1".into() });
        s.on_event(WebEvent::Download {
            tab: "t1".into(),
            id: 1,
            file: "a.zip".into(),
            host: "shop.example".into(),
            url: "https://shop.example/a.zip".into(),
        });
        s.on_event(WebEvent::Loaded {
            tab: "t1".into(),
            url: "https://shop.example/".into(),
            ok: false,
            status: "0".into(),
            nav: 2,
        });
        assert_eq!(s.view().shield.count, 3);
        // A navigation that commits a new document: its own count only.
        s.on_event(WebEvent::Loading {
            tab: "t1".into(),
            url: "https://shop.example/next".into(),
            nav: 3,
        });
        s.on_event(WebEvent::Url {
            tab: "t1".into(),
            url: "https://shop.example/next".into(),
        });
        s.on_event(WebEvent::Blocked { tab: "t1".into() });
        s.on_event(WebEvent::Loaded {
            tab: "t1".into(),
            url: "https://shop.example/next".into(),
            ok: true,
            status: "0".into(),
            nav: 3,
        });
        assert_eq!(s.view().shield.count, 1);
        // A reload (no new address, so no `Url`): its count starts again.
        s.on_event(WebEvent::Loading {
            tab: "t1".into(),
            url: "https://shop.example/next".into(),
            nav: 4,
        });
        s.on_event(WebEvent::Loaded {
            tab: "t1".into(),
            url: "https://shop.example/next".into(),
            ok: true,
            status: "0".into(),
            nav: 4,
        });
        assert_eq!(s.view().shield.count, 0);
        // A navigation inside the same document (a `#fragment`): the document keeps its count.
        s.on_event(WebEvent::Blocked { tab: "t1".into() });
        s.on_event(WebEvent::Loading {
            tab: "t1".into(),
            url: "https://shop.example/next#part".into(),
            nav: 5,
        });
        s.on_event(WebEvent::SameDocument {
            tab: "t1".into(),
            url: "https://shop.example/next#part".into(),
        });
        s.on_event(WebEvent::Loaded {
            tab: "t1".into(),
            url: "https://shop.example/next#part".into(),
            ok: true,
            status: "0".into(),
            nav: 5,
        });
        assert_eq!(s.view().shield.count, 1);
    }

    #[test]
    fn the_shield_section_is_about_the_site_and_a_switch_reloads_its_tab() {
        let (mut s, fake, seen) = blocking();
        s.open("https://shop.example/", rect(800));
        drain(&mut s, &seen);
        s.on_event(WebEvent::Url {
            tab: "t1".into(),
            url: "https://shop.example/".into(),
        });
        // The shield button: the settings tab at its Ad blocking section, about the site it was pressed on.
        assert_eq!(s.toggle_shield(), vec![UiAct::FocusShield]);
        let v = s.view().shield;
        assert!(v.open && v.site == "shop.example" && v.site_on);
        let tab = s.app_tab(AppPage::Settings).unwrap().to_string();
        assert_eq!(s.active(), Some(tab.as_str()));
        // No still of the page for the overlays (only the switcher's small picture of the tab left): the page tab is
        // in front, and the page's view is only hidden.
        assert!(
            !fake.calls().iter().any(
                |c| matches!(c, Call::Capture(_, token) if !crate::thumbs::Thumbs::owns(*token))
            )
        );
        // The downloads tab, then the shield's again: its own tab each.
        s.toggle_downloads();
        assert!(!s.view().shield.open && s.view().downloads_open);
        s.toggle_shield();
        assert!(s.view().shield.open && !s.view().downloads_open);
        assert_eq!(s.active(), Some(tab.as_str()));
        let before = fake.calls().len();
        assert_eq!(s.shield_switch(false), vec![UiAct::FocusShield]);
        let v = s.view().shield;
        assert!(
            v.open && !v.site_on && v.on,
            "the section stays and shows the switch"
        );
        assert!(fake.calls()[before..].contains(&Call::Go("t1".into(), Nav::Reload)));
        let ops = s.take_adblock_ops();
        assert!(matches!(&ops[..], [AdblockOp::Save(sw)] if sw.is_off("shop.example")));
        // Everywhere off, then the lists asked again.
        s.shield_switch(true);
        assert!(!s.view().shield.on);
        s.shield_refresh();
        assert_eq!(s.take_adblock_ops().last(), Some(&AdblockOp::Refresh));
        // Its close (Escape on it) closes the tab: the front goes back to the tab it came from (the downloads
        // tab), whose close brings the page back.
        assert_eq!(s.close_shield(), vec![UiAct::FocusDownloads]);
        assert!(!s.view().shield.open);
        assert_eq!(s.close_downloads(), vec![UiAct::FocusPage]);
        assert_eq!(s.active(), Some("t1"));
        s.reveal();
        assert!(visible(&fake, "t1"));
    }

    #[test]
    fn the_settings_sections_share_one_tab_and_the_cog_switches_to_it() {
        let (mut s, _fake, seen) = shell();
        s.open("http://127.0.0.1:1/a", rect(800));
        drain(&mut s, &seen);
        // The cog (or Ctrl+,): the settings page in a tab of its own, in front, after the page's tab.
        assert_eq!(s.toggle_settings(), vec![UiAct::FocusSettings]);
        let tab = s.app_tab(AppPage::Settings).unwrap().to_string();
        assert_eq!(s.active(), Some(tab.as_str()));
        assert_eq!(order(&s), ["t1", tab.as_str()]);
        assert_eq!(s.internal_page(), Some(InternalPage::Settings));
        // A section picked: it shows in the same tab; the one shown again keeps it.
        assert_eq!(
            s.open_section(InternalPage::Shield),
            vec![UiAct::FocusShield]
        );
        assert_eq!(s.internal_page(), Some(InternalPage::Shield));
        assert!(!s.view().settings_open);
        assert_eq!(
            s.open_section(InternalPage::Extensions),
            vec![UiAct::FocusExtensions]
        );
        assert_eq!(s.internal_page(), Some(InternalPage::Extensions));
        assert_eq!(s.tabs().len(), 2, "one tab for every section");
        // The cog with the settings tab in front: it stays, at the section it shows.
        assert_eq!(s.toggle_settings(), vec![UiAct::FocusExtensions]);
        assert_eq!(s.tabs().len(), 2);
        // Back on the page: the cog switches to the settings tab, on its last section.
        s.pick("t1");
        assert_eq!(s.internal_page(), None);
        assert_eq!(s.toggle_settings(), vec![UiAct::FocusExtensions]);
        assert_eq!(s.active(), Some(tab.as_str()));
        assert_eq!(s.tabs().len(), 2);
        // The shield button from the page: the same tab, its Ad blocking section.
        s.pick("t1");
        assert_eq!(s.toggle_shield(), vec![UiAct::FocusShield]);
        assert_eq!(s.active(), Some(tab.as_str()));
        assert_eq!(s.internal_page(), Some(InternalPage::Shield));
        // History is not a section: a tab of its own.
        assert_eq!(s.toggle_history(), vec![UiAct::FocusHistory]);
        assert_ne!(s.active(), Some(tab.as_str()));
        assert_eq!(s.tabs().len(), 3);
        assert_eq!(s.app_page_of(s.active().unwrap()), Some(AppPage::History));
    }

    /// Max, 2026-12-12: "opening a new tab flashes the settings tab". The window draws nothing under a view that
    /// shows, so the web tab after a page tab shows only once the window has drawn without the page.
    #[test]
    fn a_web_view_waits_for_a_draw_after_a_page_tab() {
        let (mut s, fake, seen) = shell();
        s.open("http://127.0.0.1:1/a", rect(800));
        drain(&mut s, &seen);
        s.toggle_settings();
        s.pick("t1");
        assert!(!visible(&fake, "t1"), "shown before the window drew");
        s.focus_page();
        assert!(s.take_reveal_request());
        assert!(!s.take_reveal_request(), "asked once");
        s.reveal();
        assert!(visible(&fake, "t1"));
        // Closing the page tab in front goes the same way.
        s.toggle_settings();
        let tab = s.app_tab(AppPage::Settings).unwrap().to_string();
        s.close_tab(&tab);
        assert!(!visible(&fake, "t1"));
        s.reveal();
        assert!(visible(&fake, "t1"));
        // Another tab in front before the draw: the waiting view stays hidden.
        s.toggle_settings();
        s.pick("t1");
        s.toggle_settings();
        s.reveal();
        assert!(!visible(&fake, "t1"));
    }

    /// Max, 2026-12-12: "also settings and other different things should open as tabs when you click them". Each
    /// page tab has its title and icon in the sidebar, no view, no Back and its name in the address field.
    #[test]
    fn page_tabs_are_rows_with_the_pages_title_and_no_view() {
        let (mut s, fake, seen) = shell();
        s.open("http://127.0.0.1:1/a", rect(800));
        drain(&mut s, &seen);
        s.on_event(loaded("http://127.0.0.1:1/b"));
        let views = fake.state.borrow().views.len();
        s.toggle_downloads();
        s.toggle_history();
        s.toggle_settings();
        assert_eq!(
            fake.state.borrow().views.len(),
            views,
            "a page tab makes no view"
        );
        let v = s.view();
        let titles: Vec<_> = v.rows.iter().map(|r| r.title.as_str()).collect();
        // Each opened from the tab in front, right after it.
        assert_eq!(titles[1..], ["Downloads", "History", "Settings"]);
        let pages: Vec<_> = v.rows.iter().map(|r| r.app_page).collect();
        assert_eq!(
            pages,
            [
                None,
                Some(AppPage::Downloads),
                Some(AppPage::History),
                Some(AppPage::Settings)
            ]
        );
        assert_eq!(v.address, "Settings");
        assert_eq!(v.window_title, "Settings");
        assert!(!v.can_back && !v.can_forward && !v.loading && !v.can_star);
        assert!(!v.show_still, "nothing to cover: the page tab has no view");
        s.open_omni();
        assert!(
            !s.view().show_still,
            "the centered bar is a window of its own: no still"
        );
        assert_eq!(s.phase(), Phase::Live);
        s.close_omni(false);
        assert_eq!(s.phase(), Phase::Live);
        // Back, Forward and Reload do nothing on a page tab.
        assert!(s.go(Nav::Back).is_empty());
        s.go(Nav::Reload);
        assert_eq!(s.active(), s.app_tab(AppPage::Settings));
        // The web tab's view stays hidden behind the page tab.
        assert!(!visible(&fake, "t1"));
    }

    #[test]
    fn switching_away_and_back_keeps_the_page_and_its_section() {
        let (mut s, fake, seen) = shell();
        s.open("http://127.0.0.1:1/a", rect(800));
        drain(&mut s, &seen);
        s.toggle_extensions();
        let tab = s.app_tab(AppPage::Settings).unwrap().to_string();
        assert_eq!(s.pick("t1"), vec![UiAct::FocusPage]);
        assert_eq!(s.internal_page(), None);
        s.reveal();
        assert!(visible(&fake, "t1"), "the page is live again");
        assert!(!s.view().extensions_open);
        assert_eq!(s.pick(&tab), vec![UiAct::FocusExtensions]);
        assert_eq!(s.internal_page(), Some(InternalPage::Extensions));
        assert!(!visible(&fake, "t1"));
        // Ctrl+Tab walks to it like any tab.
        s.pick("t1");
        s.on_key(&ctrl(vk::TAB), false);
        s.ctrl_released();
        assert_eq!(s.active(), Some(tab.as_str()));
        assert_eq!(s.internal_page(), Some(InternalPage::Extensions));
    }

    #[test]
    fn closing_a_page_tab_goes_back_to_the_tab_it_came_from() {
        let (mut s, _fake, seen) = three();
        drain(&mut s, &seen);
        s.pick("t1");
        s.toggle_settings();
        let tab = s.app_tab(AppPage::Settings).unwrap().to_string();
        assert_eq!(order(&s), ["t1", tab.as_str(), "t2", "t3"]);
        // Its close (the page's X, Escape on it): the tab goes, the front back to t1 (not the right neighbour).
        assert_eq!(s.close_settings(), vec![UiAct::FocusPage]);
        assert_eq!(s.active(), Some("t1"));
        assert_eq!(s.tabs().len(), 3);
        assert!(s.app_tab(AppPage::Settings).is_none());
        assert_eq!(s.internal_page(), None);
        // Not kept for Ctrl+Shift+T: it was the browser's page.
        assert!(s.closed().is_empty());
        // The tab's own close button works the same; a new open makes a new tab.
        s.toggle_downloads();
        let dl = s.app_tab(AppPage::Downloads).unwrap().to_string();
        s.close_tab(&dl);
        assert_eq!(s.active(), Some("t1"));
        s.toggle_downloads();
        assert_ne!(s.app_tab(AppPage::Downloads), Some(dl.as_str()));
        // The opener closed in between: the tab used last before it (pick 9.4E-mru), here t3, not the right neighbour.
        let dl = s.app_tab(AppPage::Downloads).unwrap().to_string();
        s.close_tab("t1");
        s.pick(&dl);
        s.close_downloads();
        assert_eq!(s.active(), Some("t3"));
        // A close of a page that is not open does nothing.
        assert!(s.close_history().is_empty());
    }

    /// Review, 2026-12-12: a page tab fronted by a click on its row (not by its button) closes back to the tab the
    /// click came from, not to the tab it was first opened from.
    #[test]
    fn a_page_tab_closes_back_to_the_tab_it_was_last_fronted_from() {
        let (mut s, _fake, seen) = three();
        drain(&mut s, &seen);
        s.pick("t1");
        s.toggle_settings();
        let tab = s.app_tab(AppPage::Settings).unwrap().to_string();
        s.pick("t3");
        s.pick(&tab);
        assert_eq!(s.close_settings(), vec![UiAct::FocusPage]);
        assert_eq!(s.active(), Some("t3"));
    }

    /// Review, 2026-12-12: the tab menu's Keep awake on a page tab sets no mark (a page tab never sleeps), and the
    /// find bar left open on a web tab hides while a page tab is in front.
    #[test]
    fn a_page_tab_has_no_keep_awake_mark_and_no_find_bar() {
        let (mut s, _fake, seen) = shell();
        s.open("http://127.0.0.1:1/a", rect(800));
        drain(&mut s, &seen);
        s.open_find();
        assert!(s.view().find.open);
        s.toggle_history();
        let tab = s.app_tab(AppPage::History).unwrap().to_string();
        assert!(!s.view().find.open, "no find bar on a page tab");
        s.toggle_keep_awake(&tab);
        assert!(!s.view().rows[1].keep_awake);
        s.pick("t1");
        assert!(s.view().find.open, "the web tab's find bar is back");
    }

    #[test]
    fn the_last_tab_being_a_page_tab_closes_to_a_fresh_one() {
        let (mut s, _fake, seen) = shell();
        s.open("http://127.0.0.1:1/a", rect(800));
        drain(&mut s, &seen);
        s.toggle_history();
        s.close_tab("t1");
        assert_eq!(s.tabs().len(), 1);
        assert_eq!(s.close_history(), vec![UiAct::FocusAddress]);
        assert_eq!(s.tabs().len(), 1);
        assert_eq!(s.page().url, START_PAGE);
        assert_eq!(s.internal_page(), None);
    }

    #[test]
    fn a_page_tab_that_goes_somewhere_becomes_a_web_tab_in_its_place() {
        let (mut s, fake, seen) = shell();
        s.open("http://127.0.0.1:1/a", rect(800));
        drain(&mut s, &seen);
        s.toggle_settings();
        let tab = s.app_tab(AppPage::Settings).unwrap().to_string();
        s.toggle_pin(&tab);
        // Enter on the page's own name keeps it.
        assert!(s.submit_address("Settings"));
        assert_eq!(s.active(), Some(tab.as_str()));
        assert!(s.submit_address("http://127.0.0.1:1/b"));
        let now = s.active().unwrap().to_string();
        assert_ne!(now, tab);
        assert!(s.app_page_of(&now).is_none());
        assert!(s.app_tab(AppPage::Settings).is_none());
        assert_eq!(
            order(&s),
            [now.as_str(), "t1"],
            "in its place, pinned as it was"
        );
        assert!(s.tabs().get(&now).unwrap().pinned);
        assert_eq!(s.internal_page(), None);
        assert!(visible(&fake, &now));
        assert_eq!(s.page().url, "http://127.0.0.1:1/b");
    }

    /// Review, 2026-12-12: a pinned page tab before another pinned tab keeps its place when it becomes a web tab.
    #[test]
    fn a_pinned_page_tab_becomes_a_web_tab_in_its_own_place() {
        let (mut s, _fake, seen) = shell();
        s.open("http://127.0.0.1:1/a", rect(800));
        drain(&mut s, &seen);
        s.toggle_settings();
        let tab = s.app_tab(AppPage::Settings).unwrap().to_string();
        s.toggle_pin(&tab);
        s.toggle_pin("t1");
        assert_eq!(order(&s), [tab.as_str(), "t1"]);
        s.pick(&tab);
        assert!(s.submit_address("http://127.0.0.1:1/b"));
        let now = s.active().unwrap().to_string();
        assert_eq!(order(&s), [now.as_str(), "t1"]);
        assert!(s.tabs().get(&now).unwrap().pinned);
    }

    #[test]
    fn page_tabs_are_saved_and_come_back_one_per_page() {
        let (mut s, _fake, seen) = shell();
        s.open("http://127.0.0.1:1/a", rect(800));
        drain(&mut s, &seen);
        s.on_event(loaded("http://127.0.0.1:1/a"));
        s.toggle_downloads();
        s.toggle_settings();
        let saved = s.session();
        let urls: Vec<_> = saved.tabs.iter().map(|t| t.url.as_str()).collect();
        assert_eq!(
            urls,
            ["http://127.0.0.1:1/a", "fb:downloads", "fb:settings"]
        );
        assert_eq!(saved.active, 2);
        // A second settings tab in the file (changed by hand) is dropped: one tab per page.
        let mut file = saved.clone();
        file.tabs.push(file.tabs[2].clone());
        let (mut r, fake, _seen) = shell();
        r.restore(&file, None, rect(800));
        assert_eq!(r.tabs().len(), 3);
        let front = r.active().unwrap().to_string();
        assert_eq!(r.app_page_of(&front), Some(AppPage::Settings));
        assert_eq!(r.internal_page(), Some(InternalPage::Settings));
        assert_eq!(
            fake.state.borrow().views.len(),
            0,
            "the web tab sleeps; the page tab needs no view"
        );
        let pages: Vec<_> = r.view().rows.iter().map(|x| x.app_page).collect();
        assert_eq!(
            pages,
            [None, Some(AppPage::Downloads), Some(AppPage::Settings)]
        );
        // The web tab wakes when picked; the downloads tab opens its page.
        r.pick("t1");
        assert_eq!(fake.state.borrow().views.len(), 1);
        let dl = r.app_tab(AppPage::Downloads).unwrap().to_string();
        assert_eq!(r.pick(&dl), vec![UiAct::FocusDownloads]);
        assert!(r.view().downloads_open);
    }

    /// PR 30: a right click on a toolbar tool opens its menu over the live page; a pick closes
    /// it and hands back the tool and what to do; the settings page or another menu closes it too.
    #[test]
    fn the_toolbar_menu_leaves_the_page_live_and_hands_back_its_pick() {
        use crate::toolbar::{MenuAct, Tool};
        let (mut s, _fake, seen) = shell();
        s.open("http://127.0.0.1:1/a", rect(800));
        drain(&mut s, &seen);
        assert_eq!(s.phase(), Phase::Live);
        s.open_tool_menu(Tool::Downloads);
        assert_eq!(s.tool_menu(), Some(&Tool::Downloads));
        assert_eq!(s.phase(), Phase::Live);
        assert_eq!(s.tool_menu_pick(0), Some((Tool::Downloads, MenuAct::Unpin)));
        assert_eq!(s.tool_menu(), None);
        // The cog's menu has no Unpin: its one row leads to the Toolbar section.
        s.open_tool_menu(Tool::Settings);
        assert_eq!(
            s.tool_menu_pick(0),
            Some((Tool::Settings, MenuAct::ToolbarSettings))
        );
        assert_eq!(s.tool_menu_pick(0), None, "closed");
        // A row past the end closes the menu and does nothing.
        s.open_tool_menu(Tool::Terminal);
        assert_eq!(s.tool_menu_pick(7), None);
        assert_eq!(s.tool_menu(), None);
        // The settings page and the tab menu end it.
        s.open_tool_menu(Tool::Terminal);
        s.toggle_settings();
        assert_eq!(s.tool_menu(), None);
        s.toggle_settings();
        s.open_tool_menu(Tool::Terminal);
        s.close_tool_menu();
        assert_eq!(s.tool_menu(), None);
        // No extension button: no tool.
        assert_eq!(s.ext_button_tool(0), None);
    }

    /// A shell with three tabs open, the third in front.
    /// A consent store that says the camera is open.
    struct OpenNow;
    impl fb_win::capture_use::CaptureSource for OpenNow {
        fn in_use(&self, d: fb_win::capture_use::Device) -> bool {
            d == fb_win::capture_use::Device::Camera
        }
    }

    fn three() -> (Shell, FakeWeb, Seen) {
        let (mut s, fake, seen) = shell();
        s.open("http://127.0.0.1:1/a", rect(800));
        s.new_tab("http://127.0.0.1:1/b", Place::End, true);
        s.new_tab("http://127.0.0.1:1/c", Place::End, true);
        drain(&mut s, &seen);
        (s, fake, seen)
    }

    fn visible(fake: &FakeWeb, tab: &str) -> bool {
        fake.probe(tab).is_some_and(|p| p.visible)
    }

    // ---- the centered address bar (PR 13) ----

    #[test]
    fn ctrl_l_opens_the_centered_bar_over_the_live_page_and_its_fade_ends_with_the_keys_back() {
        let (mut s, fake, seen) = three();
        assert_eq!(s.on_key(&ctrl(vk::L), false), [UiAct::FocusOmni]);
        assert!(s.view().omni);
        assert_eq!(s.omni(), Omni::Open);
        // The bar is a window of its own over the page (`omni_window.rs`): no still, the view stays shown.
        assert_eq!(s.phase(), Phase::Live);
        drain(&mut s, &seen);
        assert_eq!(s.phase(), Phase::Live);
        assert!(!s.view().show_still && visible(&fake, "t3"));
        // Ctrl+L again: it stays open, its text selected again.
        assert_eq!(s.on_key(&ctrl(vk::L), false), [UiAct::SelectOmni]);
        assert_eq!(s.omni(), Omni::Open);
        // Escape: it fades out (its window's motion), the page live all the while...
        assert!(s.close_omni(true).is_empty());
        assert_eq!(s.omni(), Omni::Closing);
        assert!(!s.view().omni);
        assert_eq!(s.phase(), Phase::Live);
        assert!(visible(&fake, "t3"));
        // ...and at the fade's end the page takes the keys.
        assert_eq!(s.finish_omni(), [UiAct::FocusPage]);
        assert_eq!(s.omni(), Omni::Closed);
        assert_eq!(s.phase(), Phase::Live);
        assert!(visible(&fake, "t3") && !s.view().show_still);
        assert!(s.finish_omni().is_empty());
        // With no fade (Windows' animations off) the keys come back at once.
        s.open_omni();
        drain(&mut s, &seen);
        assert_eq!(s.close_omni(false), [UiAct::FocusPage]);
        assert_eq!((s.omni(), s.phase()), (Omni::Closed, Phase::Live));
        assert!(visible(&fake, "t3"));
        // Closed already: nothing.
        assert!(s.close_omni(true).is_empty());
    }

    // ---- the quick message bar (docs/quick-message.md) ----

    #[test]
    fn ctrl_space_opens_the_quick_bar_over_the_still_and_its_fade_ends_live() {
        let (mut s, fake, seen) = three();
        // A background set to Blur or Both: the bar needs the page's still.
        s.set_quick_still(true);
        assert_eq!(s.on_key(&ctrl(vk::SPACE), false), [UiAct::FocusQuick]);
        assert!(s.view().quick && !s.view().omni);
        assert_eq!(s.quick(), Omni::Open);
        assert!(matches!(s.phase(), Phase::Capturing(_)));
        drain(&mut s, &seen);
        assert_eq!(s.phase(), Phase::Still);
        assert!(s.view().show_still && !visible(&fake, "t3"));
        // A held Ctrl+Space does not act again; pressed again, it closes the bar (the key toggles it).
        assert!(s.on_key(&ctrl(vk::SPACE), true).is_empty());
        assert_eq!(s.on_key(&ctrl(vk::SPACE), false), [UiAct::CloseQuick]);
        assert_eq!(s.quick(), Omni::Open);
        // Escape: it fades out over the still, the page still hidden, then the page is live and takes the keys.
        assert!(s.close_quick(true).is_empty());
        assert_eq!(s.quick(), Omni::Closing);
        assert!(!s.view().quick);
        assert_eq!(s.phase(), Phase::Still);
        assert_eq!(s.finish_quick(), [UiAct::FocusPage]);
        assert_eq!((s.quick(), s.phase()), (Omni::Closed, Phase::Live));
        assert!(visible(&fake, "t3") && !s.view().show_still);
        assert!(s.finish_quick().is_empty());
        // No fade (Windows' animations off): the page comes back at once. Closed already: nothing.
        s.open_quick();
        drain(&mut s, &seen);
        assert_eq!(s.close_quick(false), [UiAct::FocusPage]);
        assert_eq!((s.quick(), s.phase()), (Omni::Closed, Phase::Live));
        assert!(s.close_quick(true).is_empty());
    }

    #[test]
    fn with_no_blur_the_quick_bar_opens_over_the_live_page_and_its_key_closes_it() {
        let (mut s, fake, seen) = three();
        // Off or Dim (the default): no still is asked for, the page's view stays shown.
        assert_eq!(s.on_key(&ctrl(vk::SPACE), false), [UiAct::FocusQuick]);
        drain(&mut s, &seen);
        assert_eq!((s.quick(), s.phase()), (Omni::Open, Phase::Live));
        assert!(visible(&fake, "t3") && !s.view().show_still);
        assert!(!s.overlay_names().contains(&"quick message bar"));
        // Its key again: the glue closes it with its motion, and the page was never hidden.
        assert_eq!(s.on_key(&ctrl(vk::SPACE), false), [UiAct::CloseQuick]);
        assert!(s.close_quick(true).is_empty());
        assert_eq!((s.quick(), s.phase()), (Omni::Closing, Phase::Live));
        // Pressed while it goes: it opens again.
        assert_eq!(s.on_key(&ctrl(vk::SPACE), false), [UiAct::FocusQuick]);
        assert_eq!(s.quick(), Omni::Open);
        // Blur picked while it is open: the still is asked for now.
        s.set_quick_still(true);
        assert!(matches!(s.phase(), Phase::Capturing(_)));
        drain(&mut s, &seen);
        assert_eq!(s.phase(), Phase::Still);
        s.set_quick_still(false);
        drain(&mut s, &seen);
        assert_eq!(s.phase(), Phase::Live);
        assert!(visible(&fake, "t3"));
        assert_eq!(s.close_quick(false), [UiAct::FocusPage]);
    }

    #[test]
    fn enter_in_the_quick_bar_sends_its_text_and_pinches_over_the_still() {
        let (mut s, fake, seen) = three();
        s.set_quick_still(true);
        s.open_quick();
        drain(&mut s, &seen);
        // Blanks only: nothing is sent and the bar stays.
        assert!(s.submit_quick("  \n ", true).is_empty());
        assert_eq!(s.quick(), Omni::Open);
        // A text: it goes, trimmed, and the bar pinches out over the still.
        assert_eq!(
            s.submit_quick("  find this cheaper\nplease ", true),
            [UiAct::QuickSend("find this cheaper\nplease".into())]
        );
        assert_eq!((s.quick(), s.phase()), (Omni::Closing, Phase::Still));
        assert!(!visible(&fake, "t3"));
        // Closing already: a second Enter sends nothing.
        assert!(s.submit_quick("again", true).is_empty());
        assert_eq!(s.finish_quick(), [UiAct::FocusPage]);
        assert_eq!(s.phase(), Phase::Live);
        // Without the motion the page is back at once, after the send.
        s.open_quick();
        drain(&mut s, &seen);
        assert_eq!(
            s.submit_quick("hi", false),
            [UiAct::QuickSend("hi".into()), UiAct::FocusPage]
        );
        assert_eq!((s.quick(), s.phase()), (Omni::Closed, Phase::Live));
        // A long text is cut.
        s.open_quick();
        let long = "x".repeat(QUICK_TEXT_MAX + 50);
        match s.submit_quick(&long, false).first() {
            Some(UiAct::QuickSend(t)) => assert_eq!(t.chars().count(), QUICK_TEXT_MAX),
            other => panic!("no send: {other:?}"),
        }
    }

    #[test]
    fn the_quick_bar_and_the_centered_bar_never_show_together() {
        let (mut s, _fake, seen) = three();
        s.set_quick_still(true);
        s.open_quick();
        drain(&mut s, &seen);
        // Ctrl+L from the quick bar: it closes at once and the centered bar opens.
        assert_eq!(s.on_key(&ctrl(vk::L), false), [UiAct::FocusOmni]);
        assert_eq!((s.quick(), s.omni()), (Omni::Closed, Omni::Open));
        // Ctrl+Space from the centered bar: the same the other way.
        assert_eq!(s.on_key(&ctrl(vk::SPACE), false), [UiAct::FocusQuick]);
        assert_eq!((s.quick(), s.omni()), (Omni::Open, Omni::Closed));
        drain(&mut s, &seen);
        assert_eq!(s.phase(), Phase::Still);
        // Another chord closes the quick bar at once; the chord's own result shows.
        assert_eq!(s.on_key(&ctrl(vk::T), false), [UiAct::FocusAddress]);
        assert_eq!(s.quick(), Omni::Closed);
    }

    #[test]
    fn the_quick_bar_reopens_while_it_fades_and_goes_with_its_tab() {
        let (mut s, _fake, seen) = three();
        s.set_quick_still(true);
        s.open_quick();
        drain(&mut s, &seen);
        s.close_quick(true);
        // Opened again in its fade: open, and the fade's end does nothing.
        assert_eq!(s.open_quick(), [UiAct::FocusQuick]);
        assert!(s.finish_quick().is_empty());
        assert_eq!((s.quick(), s.phase()), (Omni::Open, Phase::Still));
        assert!(s.overlay_names().contains(&"quick message bar"));
        // Another tab in front: the bar belonged to the page before.
        s.pick("t1");
        drain(&mut s, &seen);
        assert_eq!((s.quick(), s.phase()), (Omni::Closed, Phase::Live));
        // No tab: nothing opens.
        let (mut empty, _f, _seen) = shell();
        assert!(empty.open_quick().is_empty());
        assert_eq!(empty.quick(), Omni::Closed);
    }

    // ---- the tab switch's slide (look G2, 9.14C) ----

    /// Every page has loaded once (the fake engine says nothing of loads).
    fn loaded_all(s: &mut Shell) {
        for p in s.pages.values_mut() {
            p.ready = true;
            p.loaded = 1;
            p.loading = false;
        }
    }

    #[test]
    fn a_switch_between_two_loaded_live_tabs_is_noted_once_for_the_slide() {
        let (mut s, _fake, seen) = three();
        loaded_all(&mut s);
        assert!(s.take_switch().is_none());
        s.pick("t2");
        drain(&mut s, &seen);
        assert_eq!(s.take_switch(), Some(("t3".to_string(), "t2".to_string())));
        // Taken once.
        assert!(s.take_switch().is_none());
        // Picking the tab already in front is no switch.
        s.pick("t2");
        assert!(s.take_switch().is_none());
    }

    #[test]
    fn a_switch_is_noted_into_a_tab_still_loading_but_not_into_a_failed_one() {
        let (mut s, _fake, seen) = three();
        loaded_all(&mut s);
        // A tab still loading its page moves too (it used to be instant: most pages in use are loading).
        s.pages.get_mut("t2").expect("page").loading = true;
        s.pick("t2");
        drain(&mut s, &seen);
        assert!(s.take_switch().is_some());
        // A page that failed shows its error at once.
        s.pages.get_mut("t1").expect("page").failed = Some("gone".into());
        s.pick("t1");
        drain(&mut s, &seen);
        assert!(s.take_switch().is_none());
    }

    #[test]
    fn a_new_blank_tab_on_the_web_page_slides_in_though_its_view_is_not_ready_yet() {
        let (mut s, fake, seen) = web_ntp_shell();
        loaded_all(&mut s);
        let front = s.active().unwrap().to_string();
        let blank = on_ntp_page(&mut s, &seen, &fake);
        // Ctrl+T: the view was just made (no Ready yet), yet the switch is noted and waits for the page.
        assert_eq!(s.take_switch(), Some((front.clone(), blank.clone())));
        assert!(s.ntp_waiting(&blank));
        // The page says ready: it no longer waits, and a picture of it is wanted soon.
        s.ntp_ready(&blank);
        assert!(!s.ntp_waiting(&blank));
        // And back to the web page, and again to the page (it is ready now): both are noted.
        s.pick(&front);
        drain(&mut s, &seen);
        assert_eq!(s.take_switch(), Some((blank.clone(), front.clone())));
        s.pick(&blank);
        drain(&mut s, &seen);
        assert_eq!(s.take_switch(), Some((front, blank)));
    }

    #[test]
    fn a_new_ordinary_tab_is_still_instant() {
        let (mut s, _fake, seen) = three();
        loaded_all(&mut s);
        s.new_tab("http://127.0.0.1:1/z", Place::End, true);
        drain(&mut s, &seen);
        assert!(s.take_switch().is_none());
    }

    #[test]
    fn a_switch_into_a_sleeping_tab_is_noted_too() {
        let (mut s, _fake, seen) = three();
        loaded_all(&mut s);
        // As a restored tab is: no view until first picked.
        s.asleep.insert("t1".to_string());
        s.pages.get_mut("t1").expect("page").ready = false;
        s.pick("t1");
        drain(&mut s, &seen);
        assert_eq!(s.take_switch(), Some(("t3".to_string(), "t1".to_string())));
    }

    #[test]
    fn an_ordinary_switch_has_no_picture_of_the_page_left_so_the_stand_in_must_carry_it() {
        // Why Max never saw the slide: the picture of the tab left is made only while the tab is in front (every
        // few seconds) or as it is left (it arrives after the switch). Two tabs that were just opened and are
        // switched between at once have none: the old rule then made the switch instant.
        let (mut s, _fake, seen) = three();
        loaded_all(&mut s);
        s.pick("t2");
        drain(&mut s, &seen);
        assert_eq!(s.take_switch(), Some(("t3".to_string(), "t2".to_string())));
        assert!(
            s.slide_picture("t3", Instant::now()).is_none(),
            "no picture yet: the slide must not depend on one"
        );
    }

    #[test]
    fn a_page_that_finished_loading_gets_its_picture_taken_soon_in_front_of_the_interval() {
        let (mut s, fake, _seen) = three();
        let front = s.active().expect("front").to_string();
        let t0 = Instant::now();
        // The first tick takes one (the interval had not started); the next, a second later, does not.
        s.tick(t0);
        let n = |f: &FakeWeb| {
            f.calls()
                .iter()
                .filter(|c| matches!(c, Call::Capture(..)))
                .count()
        };
        let first = n(&fake);
        s.tick(t0 + Duration::from_secs(1));
        assert_eq!(n(&fake), first);
        // A load that ends pokes it: a tick a settle later asks again (the first ask must be answered or it waits).
        assert!(first > 0, "the first tick took one");
        // Its answer comes (nothing in it), so a new ask may go.
        let token = fake
            .calls()
            .iter()
            .rev()
            .find_map(|c| match c {
                Call::Capture(t, token) if *t == front => Some(*token),
                _ => None,
            })
            .expect("a capture of the front tab");
        s.on_event(WebEvent::Still {
            tab: front.clone(),
            token,
            png: None,
        });
        let asked = n(&fake);
        s.on_event(loaded_in(&front, "https://example.com/"));
        s.tick(t0 + Duration::from_secs(1) + crate::thumbs::SETTLE + Duration::from_millis(10));
        assert!(
            n(&fake) > asked,
            "a load end took a picture inside the interval"
        );
    }

    // ---- the still drawn before the view hides (PR 15) ----

    #[test]
    fn the_view_hides_only_once_the_window_has_the_still_covered() {
        let (mut s, fake, seen) = three();
        fake.state.borrow_mut().still = Some(vec![9, 9]);
        s.set_quick_still(true);
        s.open_quick();
        drain_events(&mut s, &seen);
        // The still arrived: the window has it ready, the view still on top (hidden at once, the first open showed
        // the bare area until the still's first frame).
        let t = s.covering().expect("the still is made ready first");
        assert!(!s.view().show_still && s.still().0.is_some());
        assert!(visible(&fake, "t3"));
        // An older still changes nothing.
        assert!(!s.hide_behind_still(t - 1, true));
        assert!(visible(&fake, "t3"));
        // The window has it decoded and covered: the view hides.
        assert!(s.hide_behind_still(t, true));
        assert_eq!(s.phase(), Phase::Still);
        assert!(s.view().show_still && !visible(&fake, "t3"));
        assert_eq!(s.hide_log().last().map(|h| h.1), Some("covered"));
        // A second time changes nothing.
        assert!(!s.hide_behind_still(t, true));
        assert_eq!(s.hide_log().len(), 1);
    }

    #[test]
    fn the_bar_closed_before_the_stills_frame_leaves_the_page_live() {
        let (mut s, fake, seen) = three();
        fake.state.borrow_mut().still = Some(vec![9, 9]);
        s.set_quick_still(true);
        s.open_quick();
        drain_events(&mut s, &seen);
        let t = s.covering().expect("covering");
        s.close_quick(false);
        assert_eq!(s.phase(), Phase::Live);
        assert!(visible(&fake, "t3") && !s.view().show_still);
        // The window's late turn hides nothing.
        assert!(!s.hide_behind_still(t, true));
        assert!(visible(&fake, "t3"));
    }

    #[test]
    fn a_stills_frame_that_never_comes_hides_the_view_after_its_time_out() {
        let (mut s, fake, seen) = three();
        fake.state.borrow_mut().still = Some(vec![9, 9]);
        s.set_quick_still(true);
        s.open_quick();
        drain_events(&mut s, &seen);
        assert!(s.covering().is_some());
        let now = Instant::now();
        s.tick(now);
        assert!(s.covering().is_some() && visible(&fake, "t3"));
        assert!(s.tick(now + Duration::from_millis(COVER_TIMEOUT_MS)));
        assert_eq!(s.phase(), Phase::Still);
        assert!(!visible(&fake, "t3"));
        assert_eq!(s.hide_log().last().map(|h| h.1), Some("timeout"));
        // The window draws the page area again after this hide too, once.
        assert!(s.take_uncovered_hide());
        assert!(!s.take_uncovered_hide());
    }

    /// A blurred background takes the window longer: the view waits the time it asked for, then hides anyway.
    #[test]
    fn a_still_being_blurred_keeps_the_view_up_for_the_wait_asked() {
        let (mut s, fake, seen) = three();
        fake.state.borrow_mut().still = Some(vec![9, 9]);
        s.set_quick_still(true);
        s.open_quick();
        drain_events(&mut s, &seen);
        let t = s.covering().expect("covering");
        // An older token asks for nothing.
        s.cover_wait(t + 1, Duration::from_secs(5));
        let now = Instant::now();
        s.cover_wait(t, Duration::from_millis(900));
        s.tick(now + Duration::from_millis(COVER_TIMEOUT_MS));
        assert!(s.covering().is_some() && visible(&fake, "t3"));
        // The blur came: the window covers and hides as always.
        assert!(s.hide_behind_still(t, true));
        assert!(!visible(&fake, "t3"));
        // The next still waits the usual time again.
        s.close_quick(false);
        s.set_quick_still(true);
        s.open_quick();
        drain_events(&mut s, &seen);
        assert!(s.covering().is_some());
        assert!(s.tick(Instant::now() + Duration::from_millis(COVER_TIMEOUT_MS)));
        assert_eq!(s.hide_log().last().map(|h| h.1), Some("timeout"));
    }

    #[test]
    fn a_still_being_blurred_hides_the_view_when_its_wait_ends() {
        let (mut s, fake, seen) = three();
        fake.state.borrow_mut().still = Some(vec![9, 9]);
        s.set_quick_still(true);
        s.open_quick();
        drain_events(&mut s, &seen);
        let t = s.covering().expect("covering");
        s.cover_wait(t, Duration::from_millis(900));
        assert!(s.tick(Instant::now() + Duration::from_millis(900)));
        assert!(!visible(&fake, "t3"));
        assert_eq!(s.hide_log().last().map(|h| h.1), Some("timeout"));
    }

    #[test]
    fn another_tab_in_front_while_the_still_is_drawn_starts_over() {
        let (mut s, fake, seen) = three();
        fake.state.borrow_mut().still = Some(vec![9, 9]);
        s.set_quick_still(true);
        s.open_quick();
        drain_events(&mut s, &seen);
        let t = s.covering().expect("covering");
        s.close_quick(false);
        s.pick("t1");
        drain(&mut s, &seen);
        assert!(!s.hide_behind_still(t, true));
        assert_eq!(s.phase(), Phase::Live);
        assert!(visible(&fake, "t1"));
    }

    #[test]
    fn ctrl_l_again_keeps_the_text_typed_its_list_and_the_row_picked() {
        let (mut s, _, seen) = three();
        s.set_clock(clock);
        s.open_omni();
        drain(&mut s, &seen);
        s.address_typed("127.0.0.1 /a");
        let (token, _) = last_read(&mut s);
        s.on_store(
            token,
            fb_store::Answer::Suggest(vec![fb_store::Suggestion {
                url: "http://127.0.0.1:1/a/more".into(),
                title: "A".into(),
                visits: 3,
                bookmarked: false,
                score: 1.0,
            }]),
        );
        s.suggest_move(1);
        s.suggest_move(1);
        let before = s.records();
        assert_eq!(before.suggest_selected, Some(1));
        // Only selects the field's text again: no reset to the page's address, so the list and the row stay.
        assert_eq!(s.on_key(&ctrl(vk::L), false), [UiAct::SelectOmni]);
        assert_eq!(s.omni(), Omni::Open);
        let after = s.records();
        assert_eq!(after.tab_hits, before.tab_hits);
        assert_eq!(after.suggestions, before.suggestions);
        assert_eq!(after.suggest_selected, Some(1));
    }

    #[test]
    fn the_keys_go_to_what_is_in_front_once_the_bar_is_gone() {
        let (mut s, _, seen) = three();
        // Over the history page: its search field takes them, not the hidden page.
        assert_eq!(s.on_key(&ctrl(vk::H), false), [UiAct::FocusHistory]);
        assert_eq!(s.on_key(&ctrl(vk::L), false), [UiAct::FocusOmni]);
        drain(&mut s, &seen);
        assert_eq!(s.close_omni(false), [UiAct::FocusHistory]);
        assert!(s.library().history_open());
        // At the end of a fade too.
        s.open_omni();
        drain(&mut s, &seen);
        s.close_omni(true);
        assert_eq!(s.finish_omni(), [UiAct::FocusHistory]);
        // A blank tab: the toolbar field takes them.
        assert_eq!(s.on_key(&ctrl(vk::T), false), [UiAct::FocusAddress]);
        drain(&mut s, &seen);
        s.open_omni();
        drain(&mut s, &seen);
        assert_eq!(s.close_omni(false), [UiAct::FocusAddress]);
    }

    #[test]
    fn a_reopen_during_the_fade_keeps_the_bar_and_the_stale_fade_end_does_nothing() {
        let (mut s, fake, seen) = three();
        s.open_omni();
        drain(&mut s, &seen);
        s.close_omni(true);
        assert_eq!(s.open_omni(), [UiAct::FocusOmni]);
        assert!(s.finish_omni().is_empty());
        assert_eq!(s.omni(), Omni::Open);
        assert_eq!(s.phase(), Phase::Live);
        assert!(visible(&fake, "t3"));
    }

    #[test]
    fn enter_in_the_centered_bar_goes_there_and_a_refused_text_keeps_it_open() {
        let (mut s, fake, seen) = three();
        s.open_omni();
        drain(&mut s, &seen);
        assert!(s.submit_omni("javascript:alert(1)", true).is_empty());
        assert_eq!(s.omni(), Omni::Open);
        assert!(s.submit_omni("127.0.0.1:1/x", true).is_empty());
        assert_eq!(
            navigations(&fake).last().map(String::as_str),
            Some("http://127.0.0.1:1/x")
        );
        assert_eq!(s.omni(), Omni::Closing);
        assert_eq!(s.finish_omni(), [UiAct::FocusPage]);
        assert_eq!(s.phase(), Phase::Live);
        // Not open: Enter does nothing there.
        assert!(s.submit_omni("127.0.0.1:1/y", true).is_empty());
    }

    #[test]
    fn the_centered_bar_opens_on_the_recent_pages_and_goes_back_to_them_when_emptied() {
        let (mut s, fake, seen) = three();
        s.set_clock(clock);
        s.take_store_ops();
        let front = s.page().url.clone();
        s.open_omni();
        drain(&mut s, &seen);
        let (token, read) = last_read(&mut s);
        assert_eq!(
            read,
            Read::History {
                text: String::new(),
                limit: crate::library::RECENT_ASK
            }
        );
        let entry = |u: &str| fb_store::HistoryEntry {
            url: u.into(),
            title: u.into(),
            visits: 1,
            last_visit: 1,
        };
        s.on_store(
            token,
            fb_store::Answer::History(vec![entry(&front), entry("http://127.0.0.1:1/old")]),
        );
        // The page in front is left out; the row is offered under "Recent".
        let r = s.records();
        assert_eq!(r.recent_rows, Some(1));
        assert_eq!(r.suggestions.len(), 1);
        assert_eq!(r.suggestions[0].url, "http://127.0.0.1:1/old");
        // Down and Enter open it.
        s.suggest_move(1);
        s.submit_omni(&front, false);
        assert_eq!(
            navigations(&fake).last().map(String::as_str),
            Some("http://127.0.0.1:1/old")
        );
        // Typed text then an emptied field: the recent pages are asked for again.
        s.open_omni();
        s.address_typed("x");
        assert!(matches!(last_read(&mut s).1, Read::Suggest { .. }));
        s.address_typed("");
        assert!(matches!(last_read(&mut s).1, Read::History { .. }));
        // The toolbar's own field (no centered bar) gets no recent pages.
        s.close_omni(false);
        s.address_typed("");
        assert!(s.take_store_ops().is_empty());
        assert_eq!(s.records().recent_rows, None);
    }

    #[test]
    fn the_centered_bar_offers_the_open_tabs_first_and_switches_to_one() {
        let (mut s, fake, seen) = three();
        s.set_clock(clock);
        s.open_omni();
        drain(&mut s, &seen);
        // Every tab but the one in front whose address holds the words.
        s.address_typed("127.0.0.1 /a");
        let r = s.records();
        assert_eq!(
            r.tab_hits.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(),
            ["t1"]
        );
        // The list shows before the store answers; the store's rows come after the tab's.
        assert!(s.library().suggesting());
        let (token, _) = last_read(&mut s);
        s.on_store(
            token,
            fb_store::Answer::Suggest(vec![fb_store::Suggestion {
                url: "http://127.0.0.1:1/a/more".into(),
                title: "A".into(),
                visits: 3,
                bookmarked: false,
                score: 1.0,
            }]),
        );
        assert_eq!(s.records().tab_hits.len(), 1);
        assert_eq!(s.records().suggestions.len(), 1);
        // Down picks the tab's row; Enter brings that tab to the front (no new load, no new tab).
        s.suggest_move(1);
        assert_eq!(s.records().suggest_selected, Some(0));
        let loads = navigations(&fake).len();
        assert_eq!(s.submit_omni("127.0.0.1 /a", true), [UiAct::FocusPage]);
        assert_eq!(s.active(), Some("t1"));
        assert_eq!(s.tabs().len(), 3);
        assert_eq!(navigations(&fake).len(), loads);
        // The bar is gone at once and the tab's page is live.
        assert_eq!((s.omni(), s.phase()), (Omni::Closed, Phase::Live));
        assert!(visible(&fake, "t1") && !visible(&fake, "t3"));
        // A click on a record's row (after the tabs') opens its address in the tab in front.
        s.open_omni();
        drain(&mut s, &seen);
        s.address_typed("127.0.0.1 /b");
        let (token, _) = last_read(&mut s);
        s.on_store(
            token,
            fb_store::Answer::Suggest(vec![fb_store::Suggestion {
                url: "http://127.0.0.1:1/z".into(),
                title: "Z".into(),
                visits: 1,
                bookmarked: false,
                score: 1.0,
            }]),
        );
        assert_eq!(s.records().tab_hits.len(), 1);
        assert!(s.pick_omni(1, false).contains(&UiAct::FocusPage));
        assert_eq!(s.active(), Some("t1"));
        assert_eq!(
            navigations(&fake).last().map(String::as_str),
            Some("http://127.0.0.1:1/z")
        );
        assert_eq!((s.omni(), s.phase()), (Omni::Closed, Phase::Live));
    }

    #[test]
    fn the_toolbar_fields_list_has_no_open_tabs() {
        let (mut s, _, seen) = three();
        drain(&mut s, &seen);
        s.address_typed("127.0.0.1 /a");
        assert!(s.records().tab_hits.is_empty());
        assert_eq!(s.omni(), Omni::Closed);
    }

    #[test]
    fn another_chord_from_the_centered_bar_closes_it_at_once() {
        let (mut s, fake, seen) = three();
        s.open_omni();
        drain(&mut s, &seen);
        // A reload: the bar goes, the page is live and takes the keys.
        assert_eq!(s.on_key(&ctrl(vk::R), false), [UiAct::FocusPage]);
        assert_eq!((s.omni(), s.phase()), (Omni::Closed, Phase::Live));
        assert!(visible(&fake, "t3"));
        // Ctrl+T: the new tab's field takes the keys (inline, not the centered bar).
        s.open_omni();
        drain(&mut s, &seen);
        assert_eq!(s.on_key(&ctrl(vk::T), false), [UiAct::FocusAddress]);
        assert_eq!(s.omni(), Omni::Closed);
        assert_eq!(s.tabs().len(), 4);
        // Ctrl+H: the history tab comes to the front (2026-12-12), its page live: nothing to cover.
        s.open_omni();
        drain(&mut s, &seen);
        assert_eq!(s.on_key(&ctrl(vk::H), false), [UiAct::FocusHistory]);
        assert_eq!(s.omni(), Omni::Closed);
        assert!(s.library().history_open());
        assert_eq!(s.phase(), Phase::Live);
        assert_eq!(s.app_page_of(s.active().unwrap()), Some(AppPage::History));
    }

    /// Max, 2026-12-18: no list of pages or bookmarks may show on Ctrl+T, not even when the store answers late.
    #[test]
    fn ctrl_t_shows_no_list_from_any_tab_and_a_late_answer_opens_none() {
        for web_ntp in [false, true] {
            let (mut s, _fake, seen) = records();
            if web_ntp {
                s.serve_ntp(Path::new("C:/profile/ntp"));
            }
            s.open("http://127.0.0.1:1/a", rect(800));
            drain(&mut s, &seen);
            let old = |s: &mut Shell, token| {
                s.on_store(
                    token,
                    fb_store::Answer::History(vec![fb_store::HistoryEntry {
                        url: "http://127.0.0.1:1/old".into(),
                        title: "old".into(),
                        visits: 1,
                        last_visit: 1,
                    }]),
                );
            };
            // From a web page, then from the new tab it made, then from Settings.
            for from in ["web page", "new tab", "settings"] {
                if from == "settings" {
                    s.toggle_settings();
                    drain(&mut s, &seen);
                }
                assert_eq!(s.on_key(&ctrl(vk::T), false), [UiAct::FocusAddress]);
                assert!(s.records().suggestions.is_empty(), "{from}");
                drain(&mut s, &seen);
                assert!(s.records().suggestions.is_empty(), "{from}, drained");
            }
            // The centered bar's recent pages are still on their way when Ctrl+T comes: they open nothing.
            s.take_store_ops();
            s.open_omni();
            let (token, _) = last_read(&mut s);
            s.on_key(&ctrl(vk::T), false);
            old(&mut s, token);
            drain(&mut s, &seen);
            assert!(s.records().suggestions.is_empty(), "late answer");
            // The same with the list already up.
            s.open_omni();
            let (token, _) = last_read(&mut s);
            old(&mut s, token);
            assert!(!s.records().suggestions.is_empty());
            s.on_key(&ctrl(vk::T), false);
            assert!(s.records().suggestions.is_empty(), "list up");
        }
    }

    #[test]
    fn open_makes_one_visible_view_at_the_page_area() {
        let (mut s, fake, seen) = shell();
        s.open("http://127.0.0.1:1/", rect(800));
        assert_eq!(fake.controllers(), 1);
        let p = fake.probe("t1").expect("a view");
        assert_eq!((p.bounds, p.visible), (rect(800), true));
        drain(&mut s, &seen);
        assert!(s.page().ready);
        assert_eq!(s.active(), Some("t1"));
    }

    #[test]
    fn only_the_front_tab_is_visible() {
        let (mut s, fake, _) = three();
        assert_eq!(fake.controllers(), 3);
        assert!(!visible(&fake, "t1") && !visible(&fake, "t2") && visible(&fake, "t3"));
        s.pick("t1");
        assert!(visible(&fake, "t1") && !visible(&fake, "t2") && !visible(&fake, "t3"));
        // A tab opened in the background stays hidden.
        let bg = s.new_tab("http://127.0.0.1:1/d", Place::End, false);
        assert!(!visible(&fake, &bg));
        assert_eq!(s.active(), Some("t1"));
    }

    #[test]
    fn open_switch_close_keeps_the_order_and_the_front() {
        let (mut s, fake, _) = three();
        assert_eq!(order(&s), ["t1", "t2", "t3"]);
        s.pick("t2");
        assert_eq!(s.active(), Some("t2"));
        s.close_index(1);
        assert_eq!(order(&s), ["t1", "t3"]);
        // The right neighbour takes the front.
        assert_eq!(s.active(), Some("t3"));
        assert!(visible(&fake, "t3"));
        assert!(fake.probe("t2").is_none());
        assert_eq!(fake.controllers(), 2);
        // Closing a tab behind changes nothing in front.
        s.close_tab("t1");
        assert_eq!(s.active(), Some("t3"));
        assert_eq!(s.view().rows.len(), 1);
    }

    #[test]
    fn a_blank_tab_shows_the_new_tab_page_and_its_view_comes_when_it_goes_to_an_address() {
        let (mut s, fake, seen) = shell();
        s.open("http://127.0.0.1:1/a", rect(800));
        drain(&mut s, &seen);
        s.new_blank_tab();
        drain(&mut s, &seen);
        let blank = s.active().unwrap().to_string();
        s.tick(Instant::now());
        assert!(s.view().newtab);
        assert!(!visible(&fake, &blank));
        // An overlay over it has no still to draw: the Slint overlays draw over the Slint page.
        cover(&mut s, Instant::now());
        assert_eq!(s.phase(), Phase::Live);
        assert!(s.view().show_still);
        uncover(&mut s);
        // Enter in the address field: the page leaves the new tab page, the view shows once the window drew.
        assert!(s.submit_address("http://127.0.0.1:1/x"));
        assert!(!s.view().newtab);
        s.tick(Instant::now());
        assert!(!visible(&fake, &blank), "not before the window drew");
        assert!(s.take_reveal_request());
        s.reveal();
        assert!(visible(&fake, &blank));
        // Back to the blank page: the new tab page again, the view hidden.
        s.on_event(WebEvent::Url {
            tab: blank.clone(),
            url: START_PAGE.to_string(),
        });
        s.tick(Instant::now());
        assert!(s.view().newtab);
        assert!(!visible(&fake, &blank));
        // Another tab in front: its view shows (after the window drew), the blank one stays hidden.
        s.on_key(&ctrl(vk::KEY_1), false);
        assert!(!s.view().newtab);
        assert!(s.take_reveal_request());
        s.reveal();
        assert!(visible(&fake, "t1"));
        assert!(!visible(&fake, &blank));
    }

    #[test]
    fn the_new_tab_page_asks_for_its_tiles_and_a_tile_opens_a_web_page_only() {
        let (mut s, _fake, seen) = shell();
        s.open("http://127.0.0.1:1/a", rect(800));
        drain(&mut s, &seen);
        s.take_store_ops();
        s.new_blank_tab();
        drain(&mut s, &seen);
        s.tick(Instant::now());
        let (token, read) = last_read(&mut s);
        assert!(matches!(read, Read::Visited { .. }));
        s.on_store(
            token,
            fb_store::Answer::Visited(vec![fb_store::HistoryEntry {
                url: "https://a.example/".into(),
                title: "A".into(),
                visits: 3,
                last_visit: 1,
            }]),
        );
        assert_eq!(s.library().tiles(8, &[]).len(), 1);
        // Only a web page opens from a tile.
        assert!(s.open_tile("javascript:alert(1)").is_empty());
        assert!(s.view().newtab);
        assert_eq!(s.open_tile("https://a.example/"), [UiAct::FocusPage]);
        assert!(!s.view().newtab);
        assert_eq!(s.page().url, "https://a.example/");
    }

    #[test]
    fn a_blank_tab_a_page_opened_stays_a_live_view() {
        let (mut s, fake, seen) = shell();
        s.open("http://127.0.0.1:1/a", rect(800));
        drain(&mut s, &seen);
        s.on_event(WebEvent::NewTab {
            tab: "t1".to_string(),
            url: START_PAGE.to_string(),
        });
        drain(&mut s, &seen);
        let opened = s.active().unwrap().to_string();
        assert_ne!(opened, "t1");
        s.tick(Instant::now());
        assert!(!s.view().newtab);
        assert!(visible(&fake, &opened));
    }

    #[test]
    fn closing_the_quick_bar_never_opens_the_address_field() {
        // A blank tab with no web new tab page, and one with it (Ctrl+T): Ctrl+Space twice, at once and faded.
        for web_ntp in [false, true] {
            let (mut s, _fake, _seen) = if web_ntp { web_ntp_shell() } else { shell() };
            s.new_blank_tab();
            assert_eq!(s.on_key(&ctrl(vk::SPACE), false), [UiAct::FocusQuick]);
            assert_eq!(s.on_key(&ctrl(vk::SPACE), false), [UiAct::CloseQuick]);
            assert_eq!(s.close_quick(false), [UiAct::FocusPage], "{web_ntp}");
            assert!(!s.lib.suggesting());
            s.open_quick();
            assert!(s.close_quick(true).is_empty());
            assert_eq!(s.finish_quick(), [UiAct::FocusPage], "{web_ntp}");
        }
    }

    /// A shell that serves the new tab as a web page (look N1), with one web tab open.
    fn web_ntp_shell() -> (Shell, FakeWeb, Seen) {
        let (mut s, fake, seen) = shell();
        s.serve_ntp(Path::new("C:/profile/ntp"));
        s.open("http://127.0.0.1:1/a", rect(800));
        drain(&mut s, &seen);
        (s, fake, seen)
    }

    fn on_ntp_page(s: &mut Shell, seen: &Seen, fake: &FakeWeb) -> String {
        s.new_blank_tab();
        drain(s, seen);
        let blank = s.active().unwrap().to_string();
        s.on_event(WebEvent::Url {
            tab: blank.clone(),
            url: crate::ntp_page::URL.to_string(),
        });
        let _ = fake;
        blank
    }

    #[test]
    fn the_web_new_tab_page_opens_in_the_tabs_own_view_and_the_tab_stays_blank_to_the_shell() {
        let (mut s, fake, seen) = web_ntp_shell();
        assert!(fake.calls().contains(&fb_web::fake::Call::MapSite(
            crate::ntp_page::HOST.to_string(),
            Some(PathBuf::from("C:/profile/ntp"))
        )));
        let blank = on_ntp_page(&mut s, &seen, &fake);
        // The view opened at the page and shows at once: the Slint page is not drawn and nothing is hidden.
        assert!(fake.calls().iter().any(|c| matches!(c,
            fb_web::fake::Call::Open { tab, url, visible, .. }
                if *tab == blank && url == crate::ntp_page::URL && *visible)));
        s.tick(Instant::now());
        assert!(!s.view().newtab);
        assert!(visible(&fake, &blank));
        // The address bar shows nothing for it, and a restore or a history never sees its address.
        assert_eq!(s.page().url, START_PAGE);
        assert_eq!(shown_address(&s.page().url), "");
        // The address field takes the keys, as on every blank page.
        assert_eq!(s.focus_front(), UiAct::FocusAddress);
    }

    #[test]
    fn a_blank_tab_a_page_opened_never_gets_the_web_page() {
        let (mut s, fake, seen) = web_ntp_shell();
        s.on_event(WebEvent::NewTab {
            tab: "t1".to_string(),
            url: START_PAGE.to_string(),
        });
        drain(&mut s, &seen);
        let opened = s.active().unwrap().to_string();
        assert!(fake.calls().iter().any(|c| matches!(c,
            fb_web::fake::Call::Open { tab, url, .. } if *tab == opened && url == START_PAGE)));
        s.tick(Instant::now());
        assert!(s.ntp_tabs().is_empty());
        assert!(s.ntp_open_text(&opened, "x").is_empty());
    }

    #[test]
    fn only_the_tab_on_the_page_has_its_bridge_heard() {
        let (mut s, fake, seen) = web_ntp_shell();
        let blank = on_ntp_page(&mut s, &seen, &fake);
        let msg = r#"{"id":1,"t":"get_state"}"#.to_string();
        s.on_event(WebEvent::Bridge {
            tab: blank.clone(),
            context: 7,
            payload: msg.clone(),
        });
        assert_eq!(s.take_ntp_inbox(), vec![(blank.clone(), msg.clone())]);
        assert_eq!(s.ntp_tabs(), vec![blank.clone()]);
        // A web page's tab speaks to nobody: its bridge call is for the store, which is off here.
        s.on_event(WebEvent::Bridge {
            tab: "t1".to_string(),
            context: 9,
            payload: msg.clone(),
        });
        assert!(s.take_ntp_inbox().is_empty());
        // Answers go to the context the page spoke from.
        s.ntp_reply(&blank, "js");
        assert!(fake.calls().contains(&fb_web::fake::Call::BridgeReply(
            blank.clone(),
            7,
            "js".to_string()
        )));
        s.ntp_reply("t1", "js");
        assert!(!fake.calls().iter().any(|c| matches!(c,
            fb_web::fake::Call::BridgeReply(t, _, _) if t == "t1")));
        // The tab goes to a site: the page's bridge is not heard any more, and no answer goes.
        s.on_event(WebEvent::Url {
            tab: blank.clone(),
            url: "https://example.com/".to_string(),
        });
        s.on_event(WebEvent::Bridge {
            tab: blank.clone(),
            context: 8,
            payload: msg,
        });
        assert!(s.take_ntp_inbox().is_empty());
        assert!(s.ntp_tabs().is_empty());
    }

    #[test]
    fn the_page_opens_http_and_https_only_and_only_in_its_own_tab() {
        let (mut s, fake, seen) = web_ntp_shell();
        let blank = on_ntp_page(&mut s, &seen, &fake);
        assert!(s.ntp_open_url(&blank, "javascript:alert(1)").is_empty());
        assert!(
            s.ntp_open_url(&blank, "file:///c:/windows/system.ini")
                .is_empty()
        );
        assert!(
            s.ntp_open_url(&blank, "chrome-extension://abc/p.html")
                .is_empty()
        );
        assert!(s.ntp_open_url(&blank, "about:blank").is_empty());
        assert!(s.ntp_open_url("t1", "https://example.com/").is_empty());
        assert_eq!(s.page().url, START_PAGE);
        // Search text goes through the address bar's rule: a web search, or an address.
        assert_eq!(s.ntp_open_text(&blank, "rust lang"), [UiAct::FocusPage]);
        let at = s.page().url.clone();
        assert!(
            at.starts_with("https://") || at.starts_with("http://"),
            "{at}"
        );
        s.on_event(WebEvent::Url {
            tab: blank.clone(),
            url: crate::ntp_page::URL.to_string(),
        });
        let acts = s.ntp_open_text(&blank, "javascript:alert(1)");
        assert!(
            acts.is_empty() || !s.page().url.starts_with("javascript:"),
            "never a script address"
        );
    }

    #[test]
    fn a_page_that_does_not_load_or_answer_falls_back_to_the_slint_page() {
        // It fails to load.
        let (mut s, fake, seen) = web_ntp_shell();
        let blank = on_ntp_page(&mut s, &seen, &fake);
        s.on_event(WebEvent::Loaded {
            tab: blank.clone(),
            url: crate::ntp_page::URL.to_string(),
            ok: false,
            status: String::new(),
            nav: 1,
        });
        s.tick(Instant::now());
        assert!(s.view().newtab, "the Slint page covers the blank tab");
        assert!(!visible(&fake, &blank));
        // It loads but never says ready.
        let (mut s, fake, seen) = web_ntp_shell();
        let blank = on_ntp_page(&mut s, &seen, &fake);
        s.on_event(WebEvent::Loaded {
            tab: blank.clone(),
            url: crate::ntp_page::URL.to_string(),
            ok: true,
            status: String::new(),
            nav: 1,
        });
        s.tick(Instant::now());
        assert!(!s.view().newtab);
        s.tick(Instant::now() + Duration::from_millis(NTP_READY_MS + 100));
        assert!(s.view().newtab);
        assert!(!visible(&fake, &blank));
        // It says ready in time: it stays.
        let (mut s, fake, seen) = web_ntp_shell();
        let blank = on_ntp_page(&mut s, &seen, &fake);
        s.on_event(WebEvent::Loaded {
            tab: blank.clone(),
            url: crate::ntp_page::URL.to_string(),
            ok: true,
            status: String::new(),
            nav: 1,
        });
        s.ntp_ready(&blank);
        s.tick(Instant::now() + Duration::from_millis(NTP_READY_MS + 100));
        assert!(!s.view().newtab);
        assert!(visible(&fake, &blank));
    }

    #[test]
    fn without_the_web_page_nothing_changes() {
        let (mut s, fake, seen) = shell();
        s.open("http://127.0.0.1:1/a", rect(800));
        drain(&mut s, &seen);
        s.new_blank_tab();
        drain(&mut s, &seen);
        assert!(
            !fake
                .calls()
                .iter()
                .any(|c| matches!(c, fb_web::fake::Call::MapSite(..)))
        );
        assert!(!fake.calls().iter().any(|c| matches!(c,
            fb_web::fake::Call::Open { url, .. } if url == crate::ntp_page::URL)));
        assert!(!s.ntp_in_use());
    }

    #[test]
    fn closing_the_last_tab_opens_a_fresh_one() {
        let (mut s, fake, _) = shell();
        s.open("http://127.0.0.1:1/a", rect(800));
        let acts = s.close_tab("t1");
        assert_eq!(acts, vec![UiAct::FocusAddress]);
        assert_eq!(order(&s), ["t2"]);
        assert_eq!(s.active(), Some("t2"));
        assert_eq!(fake.controllers(), 1);
        // The blank tab shows the new tab page: its view stays hidden.
        assert!(!visible(&fake, "t2"));
        assert!(s.view().newtab);
        assert_eq!(s.page().url, START_PAGE);
        assert_eq!(s.view().address, "");
    }

    #[test]
    fn a_hidden_tab_is_placed_when_it_comes_to_the_front() {
        let (mut s, fake, _) = three();
        s.place(rect(640));
        assert_eq!(fake.probe("t3").unwrap().bounds, rect(640));
        // Hidden tabs are not moved until they show.
        assert_eq!(fake.probe("t1").unwrap().bounds, rect(800));
        s.pick("t1");
        assert_eq!(fake.probe("t1").unwrap().bounds, rect(640));
        // The same place again is not sent twice.
        let before = fake.calls().len();
        s.place(rect(640));
        assert_eq!(fake.calls().len(), before);
    }

    /// Pick 9.15: a tab's picture is asked for when it is left, once per Ctrl walk (a tab only passed through has
    /// not drawn), and the walk's list and place are there for the switcher to show.
    #[test]
    fn a_tab_is_pictured_when_left_and_the_walk_is_shown() {
        let (mut s, fake, seen) = three();
        let png = crate::png_image::encode_png(&crate::png_image::Rgba {
            width: 8,
            height: 4,
            pixels: (0..8 * 4 * 4).map(|i| (i * 7 % 251) as u8).collect(),
        })
        .unwrap();
        fake.state.borrow_mut().still = Some(png);
        let asks = |fake: &FakeWeb| -> Vec<(String, u64)> {
            fake.calls()
                .iter()
                .filter_map(|c| match c {
                    Call::Capture(t, token) if crate::thumbs::Thumbs::owns(*token) => {
                        Some((t.clone(), *token))
                    }
                    _ => None,
                })
                .collect()
        };
        assert_eq!(s.walk_view(), None);
        // The first tick takes the front tab's picture (the refresh); the next one comes seconds later.
        s.tick(Instant::now());
        drain(&mut s, &seen);
        // Opening the tabs left t1 and t2 (their pictures were asked for before the still was set).
        let base = asks(&fake).len();
        s.on_key(&ctrl(vk::TAB), false);
        assert_eq!(
            s.walk_view(),
            Some((order(&s).iter().rev().cloned().collect(), 1))
        );
        // t3 was left; a second step passes through t2 and asks for nothing more.
        s.on_key(&ctrl(vk::TAB), true);
        assert_eq!(s.walk_view().unwrap().1, 2);
        assert_eq!(asks(&fake).len(), base + 1);
        assert_eq!(asks(&fake)[base].0, "t3");
        s.ctrl_released();
        assert_eq!(s.walk_view(), None);
        drain(&mut s, &seen);
        let end = Instant::now() + Duration::from_secs(5);
        while s.thumb_of("t3").is_none() && Instant::now() < end {
            s.tick(Instant::now());
            std::thread::sleep(Duration::from_millis(5));
        }
        let (_, img) = s.thumb_of("t3").expect("t3 has a picture");
        assert_eq!((img.width, img.height), (8, 4));
        assert!(s.thumb_of("t2").is_none());
        // A click on another tab leaves t1 (in front after the walk) with a new ask; a closed tab's picture goes.
        s.pick("t3");
        assert_eq!(asks(&fake).len(), base + 2);
        s.close_tab("t3");
        s.tick(Instant::now());
        assert!(s.thumb_of("t3").is_none());
    }

    #[test]
    fn the_keys_open_close_and_walk_the_tabs() {
        let (mut s, fake, _) = three();
        assert_eq!(s.on_key(&ctrl(vk::T), false), vec![UiAct::FocusAddress]);
        assert_eq!(order(&s), ["t1", "t2", "t3", "t4"]);
        assert_eq!(s.active(), Some("t4"));
        // A held Ctrl+T opens one tab only.
        s.on_key(&ctrl(vk::T), true);
        assert_eq!(s.tabs().len(), 4);
        // Ctrl+Tab goes to the tab used before, and on while Ctrl is held.
        s.on_key(&ctrl(vk::TAB), false);
        assert_eq!(s.active(), Some("t3"));
        assert!(s.walking());
        s.on_key(&ctrl(vk::TAB), true);
        assert_eq!(s.active(), Some("t2"));
        s.ctrl_released();
        assert!(!s.walking());
        // Used now: t2, t4, t3, t1. A fresh Ctrl+Tab flips back to t4.
        s.on_key(&ctrl(vk::TAB), false);
        s.ctrl_released();
        assert_eq!(s.active(), Some("t4"));
        // Ctrl+1 and Ctrl+9.
        s.on_key(&ctrl(vk::KEY_1), false);
        assert_eq!(s.active(), Some("t1"));
        s.on_key(&ctrl(vk::KEY_9), false);
        assert_eq!(s.active(), Some("t4"));
        // Ctrl+PageUp goes left in order.
        s.on_key(&ctrl(vk::PRIOR), false);
        assert_eq!(s.active(), Some("t3"));
        // Ctrl+W closes the tab in front.
        s.on_key(&ctrl(vk::W), false);
        assert_eq!(order(&s), ["t1", "t2", "t4"]);
        // t4 is a blank tab: the new tab page shows, not its view.
        assert!(!visible(&fake, "t4"));
        assert!(s.view().newtab);
        // Ctrl+L opens the centered bar (PR 13).
        assert_eq!(s.on_key(&ctrl(vk::L), false), vec![UiAct::FocusOmni]);
        // A key that is no chord does nothing.
        assert!(
            s.on_key(&Key::new(vk::T, false, false, false), false)
                .is_empty()
        );
        assert!(Shell::takes_key(&ctrl(vk::T)));
        assert!(!Shell::takes_key(&Key::new(vk::T, false, false, false)));
    }

    #[test]
    fn the_address_bar_and_the_history_keys_drive_the_front_tab() {
        let (mut s, fake, _) = three();
        assert!(s.submit_address("127.0.0.1:1/x"));
        assert!(
            fake.calls()
                .contains(&Call::Navigate("t3".into(), "http://127.0.0.1:1/x".into()))
        );
        assert_eq!(s.page().url, "http://127.0.0.1:1/x");
        assert!(s.submit_address("two words"));
        assert!(s.page().url.contains("search?q=two+words"));
        assert!(!s.submit_address("javascript:alert(1)"));
        s.on_key(&Key::new(vk::LEFT, false, false, true), false);
        s.on_key(&Key::new(vk::RIGHT, false, false, true), false);
        s.on_key(&ctrl(vk::R), false);
        s.go(Nav::Stop);
        let gos: Vec<_> = fake
            .calls()
            .into_iter()
            .filter_map(|c| match c {
                Call::Go(t, n) => Some((t, n)),
                _ => None,
            })
            .collect();
        assert_eq!(
            gos,
            [
                ("t3".to_string(), Nav::Back),
                ("t3".to_string(), Nav::Forward),
                ("t3".to_string(), Nav::Reload),
                ("t3".to_string(), Nav::Stop),
            ]
        );
    }

    #[test]
    fn the_bar_shows_the_front_tabs_state() {
        let (mut s, _, _) = three();
        s.on_event(WebEvent::Loading {
            tab: "t3".into(),
            url: "https://a.example/".into(),
            nav: 1,
        });
        s.on_event(WebEvent::Url {
            tab: "t3".into(),
            url: "https://a.example/".into(),
        });
        s.on_event(WebEvent::History {
            tab: "t3".into(),
            can_back: true,
            can_forward: false,
        });
        s.on_event(WebEvent::Title {
            tab: "t3".into(),
            title: "A".into(),
        });
        let v = s.view();
        assert!(v.loading && v.can_back && !v.can_forward);
        assert_eq!(v.security, Security::Secure);
        assert_eq!(v.address, "https://a.example/");
        assert_eq!(v.window_title, "A");
        assert_eq!(v.rows[2].title, "A");
        assert!(v.rows[2].loading && v.rows[2].active);
        s.on_event(loaded_in("t3", "https://a.example/"));
        assert!(!s.view().loading);
        // Another tab's events never show in the bar.
        s.on_event(WebEvent::Title {
            tab: "t1".into(),
            title: "Other".into(),
        });
        assert_eq!(s.view().window_title, "A");
        assert_eq!(s.view().rows[0].title, "Other");
        assert_eq!(Security::of("http://x/"), Security::Plain);
        assert_eq!(Security::of("about:blank"), Security::None);
    }

    #[test]
    fn a_row_without_a_title_shows_its_address_or_new_tab() {
        let mut p = PageState {
            url: START_PAGE.into(),
            ..PageState::default()
        };
        assert_eq!(tab_title(&p), "New tab");
        p.url = "http://a/".into();
        assert_eq!(tab_title(&p), "http://a/");
        p.title = "T".into();
        assert_eq!(tab_title(&p), "T");
    }

    #[test]
    fn a_pages_popup_opens_as_a_tab_beside_it() {
        let (mut s, fake, _) = three();
        s.pick("t1");
        s.on_event(WebEvent::NewTab {
            tab: "t1".into(),
            url: "http://127.0.0.1:1/popup".into(),
        });
        assert_eq!(order(&s), ["t1", "t4", "t2", "t3"]);
        assert_eq!(s.active(), Some("t4"));
        assert!(visible(&fake, "t4") && !visible(&fake, "t1"));
        assert_eq!(
            fake.view(&Slot::page("t4")).unwrap().url,
            "http://127.0.0.1:1/popup"
        );
        assert_eq!(s.page_of("t1").unwrap().opened, 1);
    }

    #[test]
    fn a_favicon_is_kept_per_tab_and_counted() {
        let (mut s, _, _) = three();
        s.on_event(WebEvent::Favicon {
            tab: "t2".into(),
            url: "https://a.example/".into(),
            png: Some(vec![1, 2, 3]),
        });
        s.on_event(WebEvent::Favicon {
            tab: "t2".into(),
            url: "https://a.example/".into(),
            png: Some(vec![1, 2, 3]),
        });
        let v = s.view();
        assert!(v.rows[1].has_favicon && !v.rows[0].has_favicon);
        assert_eq!(v.rows[1].favicon_gen, 1);
        // A closed tab's late event is dropped.
        s.close_tab("t2");
        s.on_event(WebEvent::Favicon {
            tab: "t2".into(),
            url: String::new(),
            png: None,
        });
        assert!(s.page_of("t2").is_none());
    }

    #[test]
    fn a_late_favicon_keeps_the_site_it_was_seen_on() {
        let (mut s, _, _) = three();
        // The tab went on to site B; the icon read on site A arrives only now.
        s.on_event(WebEvent::Url {
            tab: "t2".into(),
            url: "https://b.example/".into(),
        });
        s.on_event(WebEvent::Favicon {
            tab: "t2".into(),
            url: "https://a.example/".into(),
            png: Some(vec![1, 2, 3]),
        });
        let p = s.page_of("t2").unwrap();
        assert_eq!(p.url, "https://b.example/");
        assert_eq!(p.favicon_url, "https://a.example/");
        // The same bytes seen on another site are a change: that site gets them.
        let before = p.favicon_gen;
        s.on_event(WebEvent::Favicon {
            tab: "t2".into(),
            url: "https://b.example/".into(),
            png: Some(vec![1, 2, 3]),
        });
        assert_eq!(s.page_of("t2").unwrap().favicon_gen, before + 1);
        // Another page of the same site with the same bytes changes nothing.
        s.on_event(WebEvent::Favicon {
            tab: "t2".into(),
            url: "https://b.example/other".into(),
            png: Some(vec![1, 2, 3]),
        });
        assert_eq!(s.page_of("t2").unwrap().favicon_gen, before + 1);
    }

    #[test]
    fn a_saved_icon_is_kept_only_for_its_own_site_and_keeps_its_address() {
        let (mut s, _, _) = three();
        // The tab moved to site B; the icon read on site A arrives late.
        s.on_event(WebEvent::Url {
            tab: "t2".into(),
            url: "https://b.example/".into(),
        });
        s.on_event(WebEvent::Favicon {
            tab: "t2".into(),
            url: "https://a.example/".into(),
            png: Some(vec![1, 2, 3]),
        });
        let t = s.session().tabs[1].clone();
        assert_eq!(t.url, "https://b.example/");
        assert_eq!((t.icon, t.icon_url.as_str()), (None, ""));
        assert_eq!(t.tint, None);
        // An icon read on the tab's own site is saved with its own address, and restored with it.
        s.on_event(WebEvent::Favicon {
            tab: "t2".into(),
            url: "https://b.example/page".into(),
            png: Some(vec![1, 2, 3]),
        });
        let saved = s.session();
        assert_eq!(saved.tabs[1].icon, Some(vec![1, 2, 3]));
        assert_eq!(saved.tabs[1].icon_url, "https://b.example/page");
        let (mut r, _, _) = shell();
        r.restore(&saved, None, rect(800));
        let id = r.tabs().tabs()[1].id.clone();
        assert_eq!(
            r.page_of(&id).unwrap().favicon_url,
            "https://b.example/page"
        );
        // A file from before the field, or an address on another site or not http(s): icon and colour dropped.
        let tint = Some(SavedTint::Neutral);
        for bad in ["", "https://evil.example/fav.png", "file:///c:/x.png"] {
            let mut old = saved.clone();
            old.tabs[1].icon_url = bad.into();
            old.tabs[1].tint = tint;
            let (mut r, _, _) = shell();
            r.restore(&old, None, rect(800));
            let id = r.tabs().tabs()[1].id.clone();
            let p = r.page_of(&id).unwrap();
            assert_eq!((p.favicon.is_none(), p.tint), (true, None), "{bad}");
            assert_eq!(p.favicon_url, "", "{bad}");
        }
        // www. on either side is the same site
        assert!(icon_site_matches(
            "https://www.a.com/i.png",
            "https://a.com/"
        ));
        assert!(icon_site_matches(
            "https://a.com/i.png",
            "https://www.a.com/x"
        ));
        assert!(!icon_site_matches("https://b.com/i.png", "https://a.com/"));
    }

    #[test]
    fn a_drag_in_the_sidebar_reorders_inside_the_group() {
        let (mut s, _, _) = three();
        let pitch = f64::from(fb_tabs::sidebar::ROW_PITCH);
        let top = 50.0;
        // Press t1 (row 0), carry it below t3's middle, let go.
        s.drag_press(0, top + 5.0, top);
        assert_eq!(s.active(), Some("t1"));
        s.drag_move(top + 5.0 + 2.0 * pitch + 2.0);
        assert!(s.dragging());
        assert!(s.view().rows[0].offset > 0.0);
        s.drag_release();
        assert_eq!(order(&s), ["t2", "t3", "t1"]);
        assert!(!s.dragging());
        // A press without a move is a pick only.
        s.drag_press(0, top + 5.0, top);
        s.drag_release();
        assert_eq!(order(&s), ["t2", "t3", "t1"]);
        assert_eq!(s.active(), Some("t2"));
        // A pinned tab stays among the pinned ones.
        s.toggle_pin("t1");
        assert_eq!(order(&s), ["t1", "t2", "t3"]);
        s.drag_press(2, top + 2.0 * pitch + 5.0, top);
        s.drag_move(top - 100.0);
        s.drag_release();
        assert_eq!(order(&s), ["t1", "t3", "t2"]);
    }

    /// Audit 2026-12-07, finding 20: a carry whose press is cancelled (the grab lost mid-drag) ends with nothing moved,
    /// so the sidebar is not left carrying; a later release does nothing.
    #[test]
    fn a_cancelled_press_ends_the_carry_where_it_began() {
        let (mut s, _, _) = three();
        let pitch = f64::from(fb_tabs::sidebar::ROW_PITCH);
        let top = 50.0;
        s.drag_press(0, top + 5.0, top);
        s.drag_move(top + 5.0 + 2.0 * pitch + 2.0);
        assert!(s.dragging());
        s.drag_cancel();
        assert!(!s.dragging(), "the carry ended");
        assert!(
            s.view().rows.iter().all(|r| r.offset.abs() < 1e-6),
            "no row is moved"
        );
        s.drag_release();
        assert_eq!(order(&s), ["t1", "t2", "t3"]);
    }

    /// Audit 2026-12-06, 46: a tab that opens or closes while another is carried cancels the carry: its slot was
    /// counted in the old list, so it landed one place off, and the wrong rows slid.
    #[test]
    fn a_tab_that_opens_or_closes_during_a_carry_cancels_it() {
        let (mut s, _, _) = three();
        let pitch = f64::from(fb_tabs::sidebar::ROW_PITCH);
        let top = 50.0;
        // Carry t1 below t3; a page opens a tab meanwhile.
        s.drag_press(0, top + 5.0, top);
        s.drag_move(top + 5.0 + 2.0 * pitch + 2.0);
        assert!(s.dragging());
        s.open_handed("http://127.0.0.1:1/new");
        assert!(
            s.view().rows.iter().all(|r| r.offset == 0.0),
            "no row slides"
        );
        s.drag_release();
        assert_eq!(order(&s), ["t1", "t2", "t3", "t4"], "nothing moved");
        assert!(!s.dragging());
        // A tab closes during a carry: the same.
        s.drag_press(0, top + 5.0, top);
        s.drag_move(top + 5.0 + 2.0 * pitch + 2.0);
        assert!(s.dragging());
        s.close_tab("t4");
        s.drag_move(top + 5.0 + 2.0 * pitch + 4.0);
        assert!(!s.dragging(), "a move after the change ends the carry");
        s.drag_release();
        assert_eq!(order(&s), ["t1", "t2", "t3"]);
        // With the list unchanged a carry still lands.
        s.drag_press(0, top + 5.0, top);
        s.drag_move(top + 5.0 + 2.0 * pitch + 2.0);
        s.drag_release();
        assert_eq!(order(&s), ["t2", "t3", "t1"]);
    }

    /// An overlay that hides the page behind its still (the quick message bar with a blurred background), asked for
    /// at `now`. The menus are windows of their own and cover nothing.
    fn cover(s: &mut Shell, now: Instant) {
        s.quick_still = true;
        s.quick = Omni::Open;
        s.follow_overlay(now);
    }

    fn uncover(s: &mut Shell) {
        s.quick = Omni::Closed;
        s.follow_overlay(Instant::now());
    }

    /// Max, 2026-12-18: a right click on a tab stopped the page's animation. No menu hides the page or takes a
    /// still, and another menu takes the place of the open one.
    #[test]
    fn a_menu_leaves_the_page_live() {
        let (mut s, fake, seen) = three();
        fake.state.borrow_mut().still = Some(vec![9, 9]);
        s.open_menu("t3", Instant::now());
        assert_eq!(s.view().menu, Some(2));
        drain(&mut s, &seen);
        assert_eq!(s.phase(), Phase::Live);
        assert!(visible(&fake, "t3") && !s.view().show_still);
        // A right click on another row in the same gesture.
        s.open_menu("t1", Instant::now());
        assert_eq!(s.view().menu, Some(0));
        s.open_tool_menu(crate::toolbar::Tool::Downloads);
        assert_eq!(s.view().menu, None, "one menu at a time");
        assert_eq!(s.phase(), Phase::Live);
        assert!(visible(&fake, "t3") && s.still().0.is_none());
    }

    #[test]
    fn an_overlay_covers_the_page_with_its_still_and_gives_it_back() {
        let (mut s, fake, seen) = three();
        fake.state.borrow_mut().still = Some(vec![9, 9]);
        let now = Instant::now();
        cover(&mut s, now);
        // The still is asked for while the page still shows.
        assert!(matches!(s.phase(), Phase::Capturing(_)));
        assert!(visible(&fake, "t3"));
        drain(&mut s, &seen);
        assert_eq!(s.phase(), Phase::Still);
        assert!(!visible(&fake, "t3"));
        assert_eq!(s.still().0, Some(&[9u8, 9][..]));
        assert!(s.view().show_still);
        uncover(&mut s);
        assert_eq!(s.phase(), Phase::Live);
        assert!(visible(&fake, "t3"));
        assert!(s.still().0.is_none());
        assert!(!s.view().show_still);
    }

    #[test]
    fn a_new_front_tab_shows_its_page_live() {
        // PR 23: a tooltip is no overlay (it has a window of its own), so nothing a tooltip does reaches the shell.
        // Closing the tab in front, a new tab and a key that switches leave the page in front live and shown.
        let (mut s, fake, seen) = three();
        s.close_tab("t3");
        assert_eq!(s.phase(), Phase::Live);
        assert!(visible(&fake, "t2"));
        assert!(!s.view().show_still);
        s.new_blank_tab();
        drain(&mut s, &seen);
        assert_eq!(s.phase(), Phase::Live);
        let front = s.active().unwrap().to_string();
        assert!(!visible(&fake, &front));
        assert!(s.view().newtab);
        s.on_key(&ctrl(vk::KEY_1), false);
        assert_eq!(s.phase(), Phase::Live);
        // Coming from the new tab page, the view shows once the window drew the page area without it.
        assert!(s.take_reveal_request());
        s.reveal();
        assert!(visible(&fake, "t1"));
        assert!(s.hide_log().is_empty(), "no view hid behind a still");
    }

    #[test]
    fn the_page_brought_to_the_front_by_a_key_or_a_pop_up_takes_the_keys() {
        let (mut s, _, seen) = three();
        // A page tab by key: the page takes the keys; a blank one by key: the address field.
        assert_eq!(s.on_key(&ctrl(vk::KEY_1), false), vec![UiAct::FocusPage]);
        s.on_key(&ctrl(vk::T), false);
        drain(&mut s, &seen);
        assert_eq!(s.on_key(&ctrl(vk::KEY_1), false), vec![UiAct::FocusPage]);
        assert_eq!(s.on_key(&ctrl(vk::KEY_9), false), vec![UiAct::FocusAddress]);
        assert_eq!(s.on_key(&ctrl(vk::PRIOR), false), vec![UiAct::FocusPage]);
        assert_eq!(s.on_key(&ctrl(vk::TAB), false), vec![UiAct::FocusAddress]);
        s.ctrl_released();
        // A jump to the tab already in front changes nothing.
        assert!(s.on_key(&ctrl(vk::KEY_9), false).is_empty());
        // A pop-up's tab: the address field lets the keys go now, the page takes them once its view exists.
        s.pick("t1");
        let acts = s.on_event(WebEvent::NewTab {
            tab: "t1".into(),
            url: "http://127.0.0.1:1/popup".into(),
        });
        assert_eq!(acts, vec![UiAct::FocusPage]);
        let tab = s.active().unwrap().to_string();
        let ready = seen.lock().unwrap().drain(..).collect::<Vec<_>>();
        let acts: Vec<UiAct> = ready.into_iter().flat_map(|e| s.on_event(e)).collect();
        assert_eq!(acts, vec![UiAct::FocusPage]);
        // Only once: a second Ready (a view made again) does not take the keys.
        assert!(s.on_event(WebEvent::Ready { tab }).is_empty());
    }

    #[test]
    fn the_first_page_takes_the_keys_once_its_view_exists() {
        let (mut s, _, seen) = shell();
        s.open("http://127.0.0.1:1/a", rect(800));
        let acts: Vec<UiAct> = seen
            .lock()
            .unwrap()
            .drain(..)
            .collect::<Vec<_>>()
            .into_iter()
            .flat_map(|e| s.on_event(e))
            .collect();
        assert_eq!(acts, vec![UiAct::FocusPage]);
        // A blank start page gives the address field the keys.
        let (mut s, _, seen) = shell();
        s.open(START_PAGE, rect(800));
        let acts: Vec<UiAct> = seen
            .lock()
            .unwrap()
            .drain(..)
            .collect::<Vec<_>>()
            .into_iter()
            .flat_map(|e| s.on_event(e))
            .collect();
        assert_eq!(acts, vec![UiAct::FocusAddress]);
    }

    #[test]
    fn a_refused_certificate_is_never_shown_as_secure() {
        let (mut s, _, seen) = shell();
        s.open("https://bad.example/", rect(800));
        drain(&mut s, &seen);
        s.on_event(WebEvent::Url {
            tab: "t1".into(),
            url: "https://bad.example/".into(),
        });
        assert_eq!(s.view().security, Security::Secure);
        s.on_event(WebEvent::Note {
            tab: "t1".into(),
            note: fb_web::WebNote::new(fb_web::NoteKind::Cert, "https://bad.example/x", ""),
        });
        assert_eq!(s.view().security, Security::Broken);
        assert_eq!(Security::Broken.word(), "broken");
        // Another tab on the same site: the engine's exception holds there too, so no lock either.
        let t2 = s.new_tab("https://bad.example/other", Place::End, true);
        drain(&mut s, &seen);
        assert_eq!(s.active(), Some(t2.as_str()));
        assert_eq!(s.view().security, Security::Broken);
        s.pick("t1");
        // Another site in the same tab is not marked.
        s.on_event(WebEvent::Url {
            tab: "t1".into(),
            url: "https://good.example/".into(),
        });
        assert_eq!(s.view().security, Security::Secure);
    }

    #[test]
    fn a_navigation_that_did_not_happen_puts_the_pages_address_back() {
        let (mut s, _, seen) = shell();
        let page = "http://127.0.0.1:1/a";
        s.open(page, rect(800));
        drain(&mut s, &seen);
        s.on_event(WebEvent::Url {
            tab: "t1".into(),
            url: page.into(),
        });
        let failed = |nav| WebEvent::Loaded {
            tab: "t1".into(),
            url: page.into(),
            ok: false,
            status: "cannot-connect".into(),
            nav,
        };
        // A typed https address that fails to load: the bar shows the page again, with no lock.
        assert!(s.submit_address("https://unreachable.example/"));
        assert_eq!(s.view().security, Security::Secure);
        s.on_event(WebEvent::Loading {
            tab: "t1".into(),
            url: "https://unreachable.example/".into(),
            nav: 5,
        });
        s.on_event(failed(5));
        assert_eq!(s.view().address, page);
        assert_eq!(s.view().security, Security::Plain);
        // An older navigation's failure does not undo a newer one under way.
        s.submit_address("https://next.example/");
        s.on_event(WebEvent::Loading {
            tab: "t1".into(),
            url: "https://next.example/".into(),
            nav: 6,
        });
        s.on_event(failed(5));
        assert_eq!(s.view().address, "https://next.example/");
        // A refused navigation and a download put the address back too.
        s.on_event(WebEvent::Refused {
            tab: "t1".into(),
            url: "https://next.example/".into(),
        });
        assert_eq!(s.view().address, page);
        s.submit_address("https://files.example/a.zip");
        s.on_event(WebEvent::Download {
            tab: "t1".into(),
            id: 1,
            file: "a.zip".into(),
            host: "files.example".into(),
            url: "https://files.example/a.zip".into(),
        });
        assert_eq!(s.view().address, page);
    }

    #[test]
    fn a_still_that_never_comes_is_given_up_on() {
        let (mut s, fake, _) = three();
        fake.state.borrow_mut().still_silent = true;
        let now = Instant::now();
        cover(&mut s, now);
        assert!(!s.tick(now));
        assert!(visible(&fake, "t3"));
        assert!(s.tick(now + Duration::from_millis(CAPTURE_TIMEOUT_MS)));
        assert_eq!(s.phase(), Phase::Still);
        assert!(!visible(&fake, "t3"));
        assert!(s.still().0.is_none());
        uncover(&mut s);
        assert!(visible(&fake, "t3"));
    }

    /// PR 23, Max's 4K screen: a still that takes longer than the old 250 ms time-out is late, not lost. The page
    /// stays shown until it comes (never the bare page area), then hides behind it as usual.
    #[test]
    fn a_late_still_keeps_the_page_shown_until_it_comes() {
        let (mut s, fake, seen) = three();
        fake.state.borrow_mut().still = Some(vec![9, 9]);
        s.hold_stills(400);
        let now = Instant::now();
        cover(&mut s, now);
        drain(&mut s, &seen);
        assert!(matches!(s.phase(), Phase::Capturing(_)), "held back");
        s.tick(now + Duration::from_millis(CAPTURE_LATE_MS + 50));
        assert!(
            matches!(s.phase(), Phase::Capturing(_)),
            "late, still waited for"
        );
        assert!(
            visible(&fake, "t3"),
            "the page stays shown while it is late"
        );
        assert!(s.hide_log().is_empty());
        // It comes: decoded under the shown view, then the view hides behind it.
        assert!(s.tick(now + Duration::from_millis(1000)));
        let t = s.covering().expect("the late still is taken");
        assert!(s.hide_behind_still(t, true));
        assert!(!visible(&fake, "t3"));
        let hides: Vec<&str> = s.hide_log().iter().map(|h| h.1).collect();
        assert_eq!(hides, vec!["covered"]);
        assert_eq!(s.still_times().len(), 1);
        assert!(s.still_times()[0].1.is_some());
        uncover(&mut s);
        assert!(visible(&fake, "t3"));
        const {
            assert!(
                CAPTURE_TIMEOUT_MS >= 1000 && CAPTURE_LATE_MS < CAPTURE_TIMEOUT_MS,
                "a slow still is waited for"
            )
        };
    }

    #[test]
    fn a_menu_row_closes_the_menu_then_acts() {
        let (mut s, fake, seen) = three();
        s.open_menu("t1", Instant::now());
        drain(&mut s, &seen);
        s.menu_pick(MenuItem::Pin);
        assert!(s.menu_tab().is_none());
        assert!(visible(&fake, "t3"));
        assert!(s.tabs().get("t1").unwrap().pinned);
        s.open_menu("t2", Instant::now());
        s.menu_pick(MenuItem::Close);
        assert_eq!(order(&s), ["t1", "t3"]);
        s.open_menu("t3", Instant::now());
        s.menu_pick(MenuItem::Reload);
        assert!(fake.calls().contains(&Call::Go("t3".into(), Nav::Reload)));
        s.open_menu("t3", Instant::now());
        assert_eq!(s.menu_pick(MenuItem::NewTab), vec![UiAct::FocusAddress]);
        assert_eq!(s.tabs().len(), 3);
        assert_eq!(MenuItem::of_index(3), Some(MenuItem::Close));
        assert_eq!(MenuItem::of_index(6), None);
    }

    // ---- site permissions (look pick 16A) ----

    const ORIGIN: &str = "http://127.0.0.1:1";

    fn ask(s: &mut Shell, tab: &str, id: u64, kind: fb_web::PermissionKind) {
        s.on_event(WebEvent::Permission {
            tab: tab.into(),
            id,
            kind,
            origin: ORIGIN.into(),
        });
    }

    fn answered(fake: &FakeWeb) -> Vec<(u64, bool)> {
        fake.calls()
            .iter()
            .filter_map(|c| match c {
                Call::Permission(id, allow) => Some((*id, *allow)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_click_right_after_the_drawer_shows_a_question_does_not_answer_it() {
        use fb_web::PermissionKind::Camera;
        let (mut s, fake, _) = three();
        s.on_store(PERMISSIONS_TOKEN, fb_store::Answer::Permissions(Vec::new()));
        s.perm_guard = Duration::from_millis(500);
        ask(&mut s, "t3", 1, Camera);
        // Never shown yet: no answer.
        s.permission_choose(1);
        assert!(answered(&fake).is_empty());
        // Shown just now: still no answer.
        let _ = s.view();
        s.permission_choose(1);
        assert!(answered(&fake).is_empty());
        // Shown long enough: the answer goes.
        s.perm_shown
            .set(Some((1, Instant::now() - Duration::from_secs(1))));
        s.permission_choose(1);
        assert_eq!(answered(&fake), [(1, true)]);
    }

    #[test]
    fn a_permission_question_opens_the_drawer_and_the_answer_goes_to_the_engine() {
        use fb_web::PermissionKind::Camera;
        let (mut s, fake, _) = three();
        s.on_store(PERMISSIONS_TOKEN, fb_store::Answer::Permissions(Vec::new()));
        ask(&mut s, "t3", 1, Camera);
        // Nothing is allowed while the person has not picked.
        assert!(answered(&fake).is_empty());
        let v = s.view();
        assert!(v.perm_drawer.open);
        assert_eq!(v.perm_drawer.site, "http://127.0.0.1:1");
        assert_eq!(v.perm_drawer.text, "wants to use your camera.");
        // Allow always: the engine is told, the answer is saved, the chip says it is on.
        s.permission_choose(1);
        assert_eq!(answered(&fake), [(1, true)]);
        assert!(s.take_store_ops().iter().any(|o| matches!(
            o,
            StoreOp::Write(fb_store::Write::PutPermission(r)) if r.allow && r.kind == "camera"
        )));
        let v = s.view();
        assert!(!v.perm_drawer.open);
        let chip = v.perm_chip.unwrap();
        assert_eq!((chip.text.as_str(), chip.stop), ("Camera allowed", true));
        // The consent store says the camera is open (the poll's answer): in use.
        s.set_capture_source(Box::new(OpenNow));
        s.tick(Instant::now() + Duration::from_secs(2));
        let chip = s.view().perm_chip.unwrap();
        assert_eq!((chip.text.as_str(), chip.in_use), ("Camera in use", true));
    }

    #[test]
    fn a_saved_answer_is_used_with_no_drawer_and_nothing_before_it_is_read() {
        use fb_web::PermissionKind::Microphone;
        let (mut s, fake, _) = three();
        ask(&mut s, "t3", 1, Microphone);
        assert!(answered(&fake).is_empty());
        s.on_store(
            PERMISSIONS_TOKEN,
            fb_store::Answer::Permissions(vec![fb_store::PermissionRow {
                origin: ORIGIN.into(),
                kind: "microphone".into(),
                allow: false,
            }]),
        );
        assert_eq!(answered(&fake), [(1, false)]);
        ask(&mut s, "t3", 2, Microphone);
        assert_eq!(answered(&fake), [(1, false), (2, false)]);
        assert!(!s.view().perm_drawer.open);
    }

    #[test]
    fn a_question_ends_with_its_tab_and_with_a_move_to_another_site() {
        use fb_web::PermissionKind::Location;
        let (mut s, fake, _) = three();
        s.on_store(PERMISSIONS_TOKEN, fb_store::Answer::Permissions(Vec::new()));
        ask(&mut s, "t2", 1, Location);
        ask(&mut s, "t3", 2, Location);
        // Only the tab in front shows its question.
        assert!(s.view().perm_drawer.open);
        s.close_tab("t3");
        // The closed tab's question is gone; the tab that came to the front shows its own.
        assert_eq!(s.active(), Some("t2"));
        assert!(s.view().perm_drawer.open);
        s.permission_choose(0);
        assert_eq!(answered(&fake), [(1, true)]);
        ask(&mut s, "t2", 3, Location);
        assert!(s.view().perm_drawer.open);
        // The page went to another site: the question is denied and gone, never left under the old name.
        s.on_event(WebEvent::Url {
            tab: "t2".into(),
            url: "https://elsewhere.example/".into(),
        });
        assert!(answered(&fake).contains(&(3, false)));
        assert!(!s.view().perm_drawer.open);
        // A request from a tab that is gone is denied at once.
        ask(&mut s, "t9", 7, Location);
        assert!(answered(&fake).contains(&(7, false)));
    }

    #[test]
    fn stop_reloads_the_page_and_a_tab_with_a_question_or_a_grant_does_not_sleep() {
        use fb_web::PermissionKind::{Camera, Clipboard};
        let (mut s, fake, _) = three();
        s.on_store(PERMISSIONS_TOKEN, fb_store::Answer::Permissions(Vec::new()));
        ask(&mut s, "t2", 1, Clipboard);
        assert!(!s.can_sleep_now("t2"));
        s.pick("t3");
        ask(&mut s, "t3", 2, Camera);
        s.permission_choose(0);
        assert_eq!(answered(&fake), [(2, true)]);
        // Allow once is not saved.
        assert!(
            !s.take_store_ops()
                .iter()
                .any(|o| matches!(o, StoreOp::Write(fb_store::Write::PutPermission(_))))
        );
        s.permission_stop();
        assert!(fake.calls().contains(&Call::Go("t3".into(), Nav::Reload)));
        assert!(s.view().perm_chip.is_none());
        // It is denied what it was stopped from, until it leaves.
        ask(&mut s, "t3", 3, Camera);
        assert!(answered(&fake).contains(&(3, false)));
    }

    #[test]
    fn the_sidebar_collapses_and_expands() {
        let (mut s, _, _) = shell();
        assert_eq!(s.view().sidebar, SidebarMode::Expanded);
        s.toggle_sidebar();
        assert_eq!(s.sidebar(), SidebarMode::Collapsed);
        s.toggle_sidebar();
        assert_eq!(s.sidebar(), SidebarMode::Expanded);
    }

    #[test]
    fn a_missing_runtime_is_said_in_the_title() {
        let (mut s, _, _) = shell();
        s.open("about:blank", rect(100));
        s.on_event(WebEvent::Failed {
            tab: "t1".into(),
            why: "no runtime".into(),
            missing_runtime: true,
        });
        assert!(s.view().window_title.contains("could not be opened"));
        assert!(s.view().rows[0].title.contains("WebView2 Runtime"));
        assert_eq!(s.page().failed.as_deref(), Some("no runtime"));
        assert!(!s.page().ready);
    }

    #[test]
    fn a_lost_page_is_made_again_by_a_reload() {
        let (mut s, fake, seen) = shell();
        s.open("http://127.0.0.1:1/a", rect(100));
        drain(&mut s, &seen);
        s.on_event(WebEvent::Gone {
            tab: "t1".into(),
            why: "the browser's process ended".into(),
        });
        assert!(!s.page().ready);
        assert_eq!(
            s.page().failed.as_deref(),
            Some("the browser's process ended")
        );
        s.go(Nav::Reload);
        let opens = fake
            .calls()
            .iter()
            .filter(|c| matches!(c, Call::Open { .. }))
            .count();
        assert_eq!(opens, 2);
        drain(&mut s, &seen);
        assert!(s.page().ready);
    }

    #[test]
    fn a_download_is_saved_in_the_folder_and_refused_with_none() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("dl");
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join("a.zip"), b"older").unwrap();
        let (mut s, fake, _) = shell_with(Some(folder.clone()));
        s.on_event(WebEvent::Download {
            tab: "t1".into(),
            id: 4,
            file: r"..\a.zip".into(),
            host: "example.com".into(),
            url: "https://example.com/a.zip".into(),
        });
        // The proposed name is cleaned and a file already there is never written over.
        let want = folder.join("a (1).zip");
        assert!(
            fake.calls()
                .contains(&Call::Download(4, Some(want.clone())))
        );
        let item = &s.downloads().items()[0];
        assert_eq!((item.path.clone(), item.engine), (want, Some(4)));
        // With no folder, nothing is saved.
        let (mut s, fake, _) = shell();
        s.on_event(WebEvent::Download {
            tab: "t1".into(),
            id: 5,
            file: "a.zip".into(),
            host: "example.com".into(),
            url: "https://example.com/a.zip".into(),
        });
        assert!(fake.calls().contains(&Call::Download(5, None)));
        assert!(s.downloads().items().is_empty());
    }

    #[test]
    fn a_missing_folder_is_made_and_one_that_cannot_be_refuses() {
        // The folder is made at the start, on a worker; a download makes it only when it is gone.
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("new").join("dl");
        let (mut s, fake, _) = shell_with(Some(folder.clone()));
        s.on_event(WebEvent::Download {
            tab: "t1".into(),
            id: 1,
            file: "x.bin".into(),
            host: String::new(),
            url: "http://a/x.bin".into(),
        });
        assert!(folder.is_dir());
        assert!(
            fake.calls()
                .contains(&Call::Download(1, Some(folder.join("x.bin"))))
        );
        // A file where the folder should be: refused.
        let blocked = dir.path().join("file");
        std::fs::write(&blocked, b"").unwrap();
        let (mut s, fake, _) = shell_with(Some(blocked));
        s.on_event(WebEvent::Download {
            tab: "t1".into(),
            id: 2,
            file: "x.bin".into(),
            host: String::new(),
            url: "http://a/x.bin".into(),
        });
        assert!(fake.calls().contains(&Call::Download(2, None)));
    }

    #[test]
    fn a_download_the_lost_browser_took_ends_its_row() {
        let dir = tempfile::tempdir().unwrap();
        let (mut s, fake, _) = shell_with(Some(dir.path().to_path_buf()));
        s.on_event(WebEvent::Download {
            tab: "t1".into(),
            id: 6,
            file: "big.iso".into(),
            host: String::new(),
            url: "http://a/big.iso".into(),
        });
        s.on_event(WebEvent::DownloadProgress {
            id: 6,
            received: 10,
            total: Some(100),
            state: fb_web::DownloadState::Running,
        });
        assert_eq!(s.view().downloads_mark.active, 1);
        // The host tells each download under way that it ended with the browser.
        s.on_event(WebEvent::DownloadProgress {
            id: 6,
            received: 0,
            total: None,
            state: fb_web::DownloadState::Failed("crashed"),
        });
        assert_eq!(s.view().downloads_mark.active, 0);
        let item = &s.downloads().items()[0];
        assert_eq!(
            (item.status.clone(), item.engine, item.received),
            (crate::downloads::Status::Failed("crashed".into()), None, 10)
        );
        // Cancel asks nothing of the engine, and the row can be removed.
        s.download_control(row(&s, 0), DownloadControl::Cancel);
        assert!(
            !fake
                .calls()
                .iter()
                .any(|c| matches!(c, Call::DownloadControl(..)))
        );
        s.download_remove(row(&s, 0));
        assert!(s.downloads().items().is_empty());
    }

    #[test]
    fn a_rows_buttons_name_their_row_even_after_a_new_download_comes_first() {
        let dir = tempfile::tempdir().unwrap();
        let (mut s, fake, _) = shell_with(Some(dir.path().to_path_buf()));
        let clocks: [fn() -> i64; 2] = [|| 2_000, || 3_000];
        for ((id, file), clock) in [(1, "first.bin"), (2, "second.bin")]
            .into_iter()
            .zip(clocks)
        {
            s.set_clock(clock);
            s.on_event(WebEvent::Download {
                tab: "t1".into(),
                id,
                file: file.into(),
                host: String::new(),
                url: format!("http://a/{file}"),
            });
            if id == 1 {
                s.on_event(WebEvent::DownloadProgress {
                    id: 1,
                    received: 5,
                    total: Some(5),
                    state: fb_web::DownloadState::Done,
                });
            }
        }
        // The click was meant for "first.bin" at the top; "second.bin" came in above it first.
        let first = s.downloads().items()[1].id;
        std::fs::write(dir.path().join("first.bin"), b"12345").unwrap();
        assert_eq!(
            s.download_open(first),
            [UiAct::OpenFile(first, dir.path().join("first.bin"))]
        );
        s.download_control(first, DownloadControl::Cancel);
        assert!(
            !fake
                .calls()
                .iter()
                .any(|c| matches!(c, Call::DownloadControl(..)))
        );
        s.download_remove(first);
        let left: Vec<String> = s.downloads().items().iter().map(|i| i.file()).collect();
        assert_eq!(left, ["second.bin"]);
    }

    /// Audit 2026-12-07, finding 19: Open or Show in folder on a finished download whose file was moved or deleted
    /// opens nothing and the row says so (the press used to look dead, the error only in the log).
    #[test]
    fn open_on_a_file_that_is_gone_says_so() {
        let dir = tempfile::tempdir().unwrap();
        let (mut s, _, _) = shell_with(Some(dir.path().to_path_buf()));
        s.on_event(WebEvent::Download {
            tab: "t1".into(),
            id: 4,
            file: "a.zip".into(),
            host: String::new(),
            url: "http://a/a.zip".into(),
        });
        s.on_event(WebEvent::DownloadProgress {
            id: 4,
            received: 3,
            total: Some(3),
            state: fb_web::DownloadState::Done,
        });
        let id = row(&s, 0);
        let before = s.downloads().generation();
        // Never written: the file is not there. The press does not look at the disk (review of PR 31, 6); the
        // launch worker does, and says so.
        assert_eq!(
            s.download_open(id),
            [UiAct::OpenFile(id, dir.path().join("a.zip"))]
        );
        assert!(!s.downloads().is_gone(id));
        s.download_gone(id);
        assert!(s.downloads().is_gone(id));
        assert!(
            s.downloads().generation() > before,
            "the list is shown again"
        );
        let item = s.downloads().items()[0].clone();
        assert_eq!(s.downloads().text_of(&item), crate::downloads::GONE_TEXT);
        // The row can still be removed, and its mark goes with it.
        s.download_remove(id);
        assert!(s.downloads().items().is_empty());
        assert!(!s.downloads().is_gone(id));
    }

    #[test]
    fn the_downloads_list_drives_the_engine_and_writes_its_rows() {
        let dir = tempfile::tempdir().unwrap();
        let (mut s, fake, _) = shell_with(Some(dir.path().to_path_buf()));
        s.set_clock(|| 5_000);
        s.take_store_ops();
        s.on_event(WebEvent::Download {
            tab: "t1".into(),
            id: 9,
            file: "big.iso".into(),
            host: String::new(),
            url: "http://a/big.iso".into(),
        });
        let progress = |state| WebEvent::DownloadProgress {
            id: 9,
            received: 10,
            total: Some(100),
            state,
        };
        s.on_event(progress(fb_web::DownloadState::Running));
        assert_eq!(s.view().downloads_mark.active, 1);
        s.download_control(row(&s, 0), DownloadControl::Pause);
        // Resume does nothing while it runs.
        s.download_control(row(&s, 0), DownloadControl::Resume);
        s.on_event(progress(fb_web::DownloadState::Paused));
        s.download_control(row(&s, 0), DownloadControl::Resume);
        s.download_control(row(&s, 0), DownloadControl::Cancel);
        let controls: Vec<Call> = fake
            .calls()
            .into_iter()
            .filter(|c| matches!(c, Call::DownloadControl(..)))
            .collect();
        assert_eq!(
            controls,
            [
                Call::DownloadControl(9, DownloadControl::Pause),
                Call::DownloadControl(9, DownloadControl::Resume),
                Call::DownloadControl(9, DownloadControl::Cancel),
            ]
        );
        // A download under way is not opened, and a removal leaves it.
        assert!(s.download_open(row(&s, 0)).is_empty());
        s.download_remove(row(&s, 0));
        assert_eq!(s.downloads().items().len(), 1);
        s.on_event(progress(fb_web::DownloadState::Done));
        std::fs::write(dir.path().join("big.iso"), b"iso").unwrap();
        assert_eq!(
            s.download_open(row(&s, 0)),
            [UiAct::OpenFile(row(&s, 0), dir.path().join("big.iso"))]
        );
        assert_eq!(
            s.download_show(row(&s, 0)),
            [UiAct::ShowInFolder(row(&s, 0), dir.path().join("big.iso"))]
        );
        let states: Vec<String> = s
            .take_store_ops()
            .into_iter()
            .filter_map(|o| match o {
                StoreOp::Write(fb_store::Write::PutDownload(r)) => Some(r.state),
                _ => None,
            })
            .collect();
        assert_eq!(states, ["running", "paused", "done"]);
        s.download_remove(row(&s, 0));
        assert!(s.downloads().items().is_empty());
    }

    #[test]
    fn ctrl_j_opens_the_downloads_tab_and_the_quit_writes_downloads_under_way() {
        let dir = tempfile::tempdir().unwrap();
        let (mut s, fake, seen) = shell_with(Some(dir.path().to_path_buf()));
        s.open("http://127.0.0.1:1/page", rect(800));
        drain(&mut s, &seen);
        // The list's tab comes to the front and the list takes the keys (Escape closes the tab).
        assert_eq!(s.on_key(&ctrl(vk::J), false), [UiAct::FocusDownloads]);
        drain(&mut s, &seen);
        assert!(s.view().downloads_open);
        assert_eq!(s.phase(), Phase::Live);
        assert!(!fake.view(&Slot::page("t1")).unwrap().visible);
        // Ctrl+H opens the history in a tab of its own, and Ctrl+J switches back to the list's.
        s.on_key(&ctrl(vk::H), false);
        assert!(!s.view().downloads_open && s.library().history_open());
        assert_eq!(s.on_key(&ctrl(vk::J), false), [UiAct::FocusDownloads]);
        assert!(s.view().downloads_open && !s.library().history_open());
        assert_eq!(s.tabs().len(), 3);
        // Its close goes back to the tab it was switched to from (History), whose close goes back to the page.
        assert_eq!(s.close_downloads(), [UiAct::FocusHistory]);
        assert_eq!(s.close_history(), [UiAct::FocusPage]);
        drain(&mut s, &seen);
        assert_eq!(s.phase(), Phase::Live);
        s.reveal();
        assert!(fake.view(&Slot::page("t1")).unwrap().visible);
        s.on_event(WebEvent::Download {
            tab: "t1".into(),
            id: 3,
            file: "a".into(),
            host: String::new(),
            url: "http://a/a".into(),
        });
        s.take_store_ops();
        s.flush_records();
        let ops = s.take_store_ops();
        assert!(ops.iter().any(|o| matches!(
            o,
            StoreOp::Write(fb_store::Write::PutDownload(r)) if r.state == "interrupted"
        )));
    }

    #[test]
    fn the_stored_list_is_answered_by_its_own_token() {
        let (mut s, _, _) = shell();
        let ops = s.take_store_ops();
        assert!(ops.contains(&StoreOp::Read {
            token: DOWNLOADS_TOKEN,
            read: fb_store::Read::Downloads {
                limit: crate::downloads::LIST_MAX
            },
        }));
        assert!(!s.downloads().loaded());
        assert!(s.on_store(DOWNLOADS_TOKEN, fb_store::Answer::Downloads(Vec::new())));
        assert!(s.downloads().loaded());
    }

    /// The engine's answer for the find under way.
    fn found(s: &Shell, tab: &str, count: u32, active: u32) -> WebEvent {
        WebEvent::Found {
            tab: tab.into(),
            seq: s.find_seq,
            result: Ok(FindMatches { count, active }),
        }
    }

    fn start(text: &str, seq: u64) -> FindAsk {
        FindAsk::Start {
            text: text.into(),
            seq,
        }
    }

    fn finds(fake: &FakeWeb) -> Vec<(String, FindAsk)> {
        fake.calls()
            .into_iter()
            .filter_map(|c| match c {
                Call::Find(t, a) => Some((t, a)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn the_find_bar_searches_steps_and_closes_with_the_page_live() {
        let (mut s, fake, seen) = shell();
        s.open("http://127.0.0.1:1/page", rect(800));
        drain(&mut s, &seen);
        assert_eq!(s.on_key(&ctrl(vk::F), false), [UiAct::FocusFind]);
        assert!(s.view().find.open);
        // The bar is a row of its own: nothing covers the page.
        assert_eq!(s.phase(), Phase::Live);
        assert!(fake.view(&Slot::page("t1")).unwrap().visible);
        s.find_typed("kiwi");
        assert_eq!(s.view().find.readout(), "");
        s.on_event(found(&s, "t1", 3, 1));
        assert_eq!(s.view().find.readout(), "1 of 3");
        assert!(s.view().find.can_step());
        s.find_step(true);
        s.on_key(&Key::new(vk::F3, false, true, false), false);
        s.on_event(found(&s, "t1", 3, 2));
        assert_eq!(s.view().find.readout(), "2 of 3");
        // Another tab's answer is not this bar's.
        s.on_event(found(&s, "t9", 7, 7));
        assert_eq!(s.view().find.readout(), "2 of 3");
        s.find_typed("");
        s.find_typed("zzz");
        s.on_event(found(&s, "t1", 0, 0));
        assert_eq!(s.view().find.readout(), "No matches");
        assert!(!s.view().find.can_step());
        assert_eq!(s.close_find(), [UiAct::FocusPage]);
        assert!(!s.view().find.open);
        // An answer after the close is dropped.
        s.on_event(found(&s, "t1", 4, 1));
        assert_eq!(s.view().find.matches, None);
        assert_eq!(
            finds(&fake),
            [
                ("t1".to_string(), start("kiwi", 1)),
                ("t1".to_string(), FindAsk::Next),
                ("t1".to_string(), FindAsk::Previous),
                ("t1".to_string(), FindAsk::Stop),
                ("t1".to_string(), start("zzz", 2)),
                ("t1".to_string(), FindAsk::Stop),
            ]
        );
        // Ctrl+F again searches the kept text at once.
        s.on_key(&ctrl(vk::F), false);
        assert_eq!(
            finds(&fake).last(),
            Some(&("t1".to_string(), start("zzz", 3)))
        );
        // A late answer for an older text is not this text's count.
        s.on_event(WebEvent::Found {
            tab: "t1".into(),
            seq: 2,
            result: Ok(FindMatches {
                count: 9,
                active: 1,
            }),
        });
        assert_eq!(s.view().find.readout(), "");
        s.on_event(found(&s, "t1", 1, 1));
        assert_eq!(s.view().find.readout(), "1 of 1");
    }

    #[test]
    fn f3_with_no_text_opens_the_bar_and_an_engine_with_no_find_says_so() {
        let (mut s, fake, seen) = shell();
        s.open("http://127.0.0.1:1/page", rect(800));
        drain(&mut s, &seen);
        assert_eq!(
            s.on_key(&Key::new(vk::F3, false, false, false), false),
            [UiAct::FocusFind]
        );
        assert!(finds(&fake).is_empty());
        s.find_typed("a");
        s.on_event(WebEvent::Found {
            tab: "t1".into(),
            seq: s.find_seq,
            result: Err("this WebView2 Runtime has no find".into()),
        });
        assert_eq!(s.view().find.readout(), "Find is not available");
    }

    #[test]
    fn a_new_front_tab_and_a_new_page_are_searched_again() {
        let (mut s, fake, seen) = three();
        s.on_key(&ctrl(vk::F), false);
        s.find_typed("kiwi");
        s.on_event(found(&s, "t3", 2, 1));
        // Another tab in front: the old page's marks go and the new one is searched.
        s.pick("t1");
        drain(&mut s, &seen);
        assert_eq!(s.view().find.matches, None);
        let f = finds(&fake);
        assert_eq!(
            f[f.len() - 2..],
            [
                ("t3".to_string(), FindAsk::Stop),
                ("t1".to_string(), start("kiwi", 2)),
            ]
        );
        // The front page loads anew: searched again.
        s.on_event(loaded_in("t1", "http://127.0.0.1:1/next"));
        assert_eq!(
            finds(&fake).last(),
            Some(&("t1".to_string(), start("kiwi", 3)))
        );
        // A page behind that loads is left alone.
        let n = finds(&fake).len();
        s.on_event(loaded_in("t2", "http://127.0.0.1:1/other"));
        assert_eq!(finds(&fake).len(), n);
    }

    #[test]
    fn a_page_not_made_yet_is_searched_once_it_has_loaded() {
        let (mut s, fake, seen) = shell();
        s.open("http://127.0.0.1:1/page", rect(800));
        // The view is still being made: no find is asked, so the bar never says find is not there.
        s.on_key(&ctrl(vk::F), false);
        s.find_typed("kiwi");
        assert!(finds(&fake).is_empty());
        assert_eq!(s.view().find.readout(), "");
        drain(&mut s, &seen);
        s.on_event(loaded("http://127.0.0.1:1/page"));
        assert_eq!(finds(&fake), [("t1".to_string(), start("kiwi", 2))]);
        drain(&mut s, &seen);
        assert_eq!(s.view().find.error, None);
    }

    fn plan(open_popup: bool) -> ExtPlan {
        ExtPlan {
            folder: PathBuf::from(r"C:\t\ext"),
            popup: Some("popup.html".into()),
            open_popup,
            manifest_error: None,
        }
    }

    fn probe_ext() -> LoadedExtension {
        LoadedExtension {
            id: "abcdefghijklmnopabcdefghijklmnop".into(),
            name: "probe".into(),
            enabled: true,
        }
    }

    fn ext_shell(open_popup: bool) -> (Shell, FakeWeb, Seen) {
        let (s, fake, seen) = shell();
        fake.state.borrow_mut().extension = Some(Ok(probe_ext()));
        (s.with_extension(plan(open_popup)), fake, seen)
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
    fn with_an_extension_the_page_waits_on_blank_until_the_engine_answers() {
        let (mut s, fake, seen) = ext_shell(false);
        s.open("http://127.0.0.1:1/page", rect(800));
        let calls = fake.calls();
        assert!(matches!(&calls[0], Call::Open { url, .. } if url == START_PAGE));
        assert_eq!(s.page().url, START_PAGE);
        // The held tab waits on `about:blank` in a live view: it is not the new tab page.
        assert!(visible(&fake, "t1"));
        assert!(!s.view().newtab);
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
        s.on_event(loaded("http://127.0.0.1:1/page"));
        assert!(fake.view(&Slot::overlay("t1")).is_none());
    }

    #[test]
    fn a_refused_extension_is_said_and_the_page_still_loads() {
        let (s, fake, seen) = shell();
        fake.state.borrow_mut().extension = Some(Err("bad manifest".into()));
        let mut s = s.with_extension(plan(true));
        s.open("http://127.0.0.1:1/page", rect(800));
        drain(&mut s, &seen);
        assert_eq!(s.ext_state().error.as_deref(), Some("bad manifest"));
        assert_eq!(navigations(&fake), ["http://127.0.0.1:1/page"]);
        s.on_event(loaded("http://127.0.0.1:1/page"));
        assert!(fake.view(&Slot::overlay("t1")).is_none());
    }

    #[test]
    fn the_popup_opens_once_after_the_page_loads_in_the_corner() {
        let (mut s, fake, seen) = ext_shell(true);
        s.open("http://127.0.0.1:1/page", rect(800));
        drain(&mut s, &seen);
        assert!(fake.view(&Slot::overlay("t1")).is_none());
        s.on_event(loaded("http://127.0.0.1:1/page"));
        let v = fake.view(&Slot::overlay("t1")).expect("the popup view");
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
        let (mut s, _, _) = shell();
        s.open("about:blank", rect(100));
        let wrap = |event: WebEvent| WebEvent::View {
            slot: Slot::overlay("t1"),
            event: Box::new(event),
        };
        s.on_event(wrap(WebEvent::Title {
            tab: "t1".into(),
            title: "popup".into(),
        }));
        s.on_event(wrap(loaded("chrome-extension://x/popup.html")));
        assert_eq!(s.popup().title, "popup");
        assert_eq!(s.popup().loaded, 1);
        assert_eq!(s.page().title, "");
        assert_eq!(s.page().loaded, 0);
        s.on_event(wrap(WebEvent::Refused {
            tab: "t1".into(),
            url: "chrome-extension://x/popup.html".into(),
        }));
        assert!(s.popup().failed.as_deref().unwrap().starts_with("refused"));
    }

    #[test]
    fn scripts_and_devtools_calls_go_to_the_front_tab_or_the_popup() {
        let (s, fake, _) = shell();
        let mut s = s.with_extension(plan(true));
        s.open("about:blank", rect(100));
        s.new_tab("about:blank", Place::End, true);
        s.run_script(false, 1, "1+1");
        s.run_script(true, 2, "document.title");
        s.run_cdp(3, "Runtime.evaluate", "{}");
        let calls = fake.calls();
        assert!(calls.contains(&Call::Script("t2".into(), 1, "1+1".into())));
        assert!(calls.contains(&Call::ViewScript(
            Slot::overlay("t1"),
            2,
            "document.title".into()
        )));
        assert!(calls.contains(&Call::Cdp(
            "t2".into(),
            3,
            "Runtime.evaluate".into(),
            "{}".into()
        )));
        s.on_event(WebEvent::Script {
            id: 1,
            result: Ok("2".into()),
        });
        s.on_event(WebEvent::Cdp {
            tab: "t2".into(),
            id: 3,
            result: Ok("{}".into()),
        });
        assert_eq!(s.scripts().get(&1), Some(&Ok("2".to_string())));
        assert_eq!(s.scripts().get(&3), Some(&Ok("{}".to_string())));
    }

    #[test]
    fn the_runtime_version_is_kept() {
        let (mut s, _, _) = shell();
        s.on_event(WebEvent::Runtime(Ok("143.0.1.2".into())));
        assert_eq!(s.runtime(), Some("143.0.1.2"));
    }

    #[test]
    fn a_toolbar_popup_is_its_pages_size_in_device_pixels_under_its_button() {
        // Max's screen (PR 17): 225 %, a tall page area. Bitwarden asks 480 x 600 CSS pixels.
        let page = PhysRect {
            x: 0,
            y: 80,
            w: 3000,
            h: 2000,
        };
        let anchor = PhysRect {
            x: 2900,
            y: 10,
            w: 60,
            h: 60,
        };
        let p = popup_place(anchor, page, (480, 600), 2.25);
        assert_eq!((p.rect.w, p.rect.h, p.zoom), (1080, 1350, 1.0));
        // Near the window's right edge: its right edge at the button's, right under the toolbar.
        assert_eq!((p.rect.right(), p.rect.y), (2960, 80));
        // Room to the right: its left edge at the button's.
        let left = popup_place(
            PhysRect {
                x: 400,
                y: 10,
                w: 60,
                h: 60,
            },
            page,
            (480, 600),
            2.25,
        );
        assert_eq!(left.rect.x, 400);
        // A size that is not a whole device pixel is rounded up: the viewport is never below the wish.
        let odd = popup_place(anchor, page, (361, 333), 1.25);
        assert_eq!((odd.rect.w, odd.rect.h), (452, 417));
        // At 100 % the CSS size is the device size.
        let one = popup_place(anchor, page, (480, 600), 1.0);
        assert_eq!((one.rect.w, one.rect.h), (480, 600));
    }

    #[test]
    fn a_popup_taller_than_the_page_area_is_zoomed_out_to_fit_never_cut() {
        let anchor = PhysRect {
            x: 400,
            y: 10,
            w: 60,
            h: 60,
        };
        // 600 CSS pixels at 225 % is 1350 device pixels; the page area under the button has 900.
        let page = PhysRect {
            x: 0,
            y: 80,
            w: 1600,
            h: 900,
        };
        let p = popup_place(anchor, page, (480, 600), 2.25);
        assert!(p.zoom < 1.0, "{p:?}");
        assert!(p.rect.bottom() <= page.bottom() && p.rect.h >= 899, "{p:?}");
        // The page's viewport (CSS pixels) is still its whole wish: box / (scale x zoom).
        let css_h = f64::from(p.rect.h) / (2.25 * p.zoom);
        let css_w = f64::from(p.rect.w) / (2.25 * p.zoom);
        assert!(css_h >= 599.9 && css_w >= 479.9, "{css_w} x {css_h}");
        // Too narrow too: the smaller of the two fits.
        let narrow = popup_place(
            anchor,
            PhysRect {
                x: 0,
                y: 80,
                w: 500,
                h: 300,
            },
            (480, 600),
            2.0,
        );
        assert!(
            narrow.rect.w <= 500 && narrow.rect.bottom() <= 380,
            "{narrow:?}"
        );
        assert!(narrow.zoom >= MIN_POPUP_ZOOM);
        // Never below WebView2's lower limit.
        let tiny = popup_place(
            anchor,
            PhysRect {
                x: 0,
                y: 80,
                w: 20,
                h: 20,
            },
            (800, 600),
            2.0,
        );
        assert_eq!(tiny.zoom, MIN_POPUP_ZOOM);
        assert!(tiny.rect.w <= 20 && tiny.rect.h <= 20);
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

    #[test]
    fn an_unanswered_extension_times_out_and_the_page_still_loads() {
        // The fake never answers `add_extension` (its `extension` is None), like a hung engine.
        let (s, fake, seen) = shell();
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
            result: Ok(probe_ext()),
        });
        assert!(s.ext_state().error.is_none());
        assert!(s.ext_state().loaded.is_some());
        assert_eq!(navigations(&fake).len(), 1);
    }

    #[test]
    fn without_an_extension_the_tick_does_nothing() {
        let (mut s, fake, seen) = shell();
        s.open("http://127.0.0.1:1/page", rect(800));
        drain(&mut s, &seen);
        assert!(!s.tick(Instant::now() + EXT_TIMEOUT * 2));
        assert!(navigations(&fake).is_empty());
    }

    #[test]
    fn a_typed_address_replaces_the_held_one() {
        let (s, fake, seen) = shell();
        let mut s = s.with_extension(plan(false));
        s.open("http://127.0.0.1:1/first", rect(800));
        // The engine has not answered yet: the address is held, not sent.
        assert!(s.submit_address("http://127.0.0.1:1/second"));
        assert!(navigations(&fake).is_empty());
        fake.state.borrow_mut().extension = Some(Ok(probe_ext()));
        drain(&mut s, &seen);
        assert_eq!(navigations(&fake), ["http://127.0.0.1:1/second"]);
        // After the wait, an address goes straight to the page.
        assert!(s.submit_address("http://127.0.0.1:1/third"));
        assert_eq!(
            navigations(&fake).last().unwrap(),
            "http://127.0.0.1:1/third"
        );
    }

    #[test]
    fn a_download_from_the_popup_is_answered() {
        let dir = tempfile::tempdir().unwrap();
        let saved = Some(dir.path().join("a.zip"));
        for (folder, want) in [(Some(dir.path().to_path_buf()), saved), (None, None)] {
            let (mut s, fake, _) = shell_with(folder);
            s.on_event(WebEvent::View {
                slot: Slot::overlay("t1"),
                event: Box::new(WebEvent::Download {
                    tab: "t1".into(),
                    id: 5,
                    file: "a.zip".into(),
                    host: "example.com".into(),
                    url: "https://example.com/a.zip".into(),
                }),
            });
            assert!(fake.calls().contains(&Call::Download(5, want.clone())));
        }
    }

    #[test]
    fn the_popup_follows_the_page_area() {
        let (mut s, fake, seen) = ext_shell(true);
        s.open("http://127.0.0.1:1/page", rect(800));
        drain(&mut s, &seen);
        s.place(rect(700));
        assert!(
            !fake
                .calls()
                .iter()
                .any(|c| matches!(c, Call::ViewBounds(..)))
        );
        s.on_event(loaded("http://127.0.0.1:1/page"));
        s.place(rect(640));
        assert!(fake.calls().contains(&Call::ViewBounds(
            Slot::overlay("t1"),
            popup_rect(rect(640))
        )));
        assert_eq!(
            fake.view(&Slot::overlay("t1")).unwrap().bounds,
            popup_rect(rect(640))
        );
    }

    #[test]
    fn a_missing_popup_page_is_its_own_error_and_said_once() {
        let (s, fake, seen) = shell();
        fake.state.borrow_mut().extension = Some(Ok(probe_ext()));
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
        assert!(fake.view(&Slot::overlay("t1")).is_none());
    }

    #[test]
    fn only_the_newest_script_answers_are_kept() {
        let (mut s, _, _) = shell();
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
        let (mut s, fake, _) = three();
        s.close_all();
        assert_eq!(fake.controllers(), 0);
        assert_eq!(fake.calls().last(), Some(&Call::CloseAll));
    }

    // ---- the session (PR 4) ----

    fn saved(urls: &[&str], active: usize) -> Session {
        Session {
            tabs: urls
                .iter()
                .enumerate()
                .map(|(i, u)| SavedTab {
                    url: (*u).to_string(),
                    title: format!("Title {i}"),
                    pinned: false,
                    awake: false,
                    ..SavedTab::default()
                })
                .collect(),
            active,
            ..Session::default()
        }
    }

    fn opens(fake: &FakeWeb) -> Vec<String> {
        fake.calls()
            .into_iter()
            .filter_map(|c| match c {
                Call::Open { tab, .. } => Some(tab),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn the_helpers_switch_to_a_sleeping_tab_leaves_the_keys_where_they_are() {
        let (mut s, _fake, seen) = shell();
        s.restore(
            &saved(&["http://127.0.0.1:1/a", "http://127.0.0.1:1/b"], 0),
            None,
            rect(800),
        );
        drain(&mut s, &seen);
        assert!(s.is_asleep("t2"));
        assert!(s.pick_quiet("t2"));
        assert_eq!(s.active(), Some("t2"));
        assert!(!s.is_asleep("t2"));
        // Its view becomes ready: the page does not take the keys (a person's click on the row would).
        let events: Vec<WebEvent> = seen.lock().unwrap().drain(..).collect();
        assert!(events.iter().any(|e| matches!(e, WebEvent::Ready { .. })));
        let acts: Vec<UiAct> = events.into_iter().flat_map(|e| s.on_event(e)).collect();
        assert!(acts.is_empty(), "{acts:?}");
        // A new tab and Back by the helper leave them too.
        s.new_tab_quiet("http://127.0.0.1:1/c");
        s.go_quiet(Nav::Back);
        let events: Vec<WebEvent> = seen.lock().unwrap().drain(..).collect();
        let acts: Vec<UiAct> = events.into_iter().flat_map(|e| s.on_event(e)).collect();
        assert!(acts.is_empty(), "{acts:?}");
    }

    /// Audit 2026-12-13, 1: the only view closed before the next tab woke, and the engine lets the browser go
    /// with its last view.
    #[test]
    fn closing_the_only_awake_tab_wakes_the_next_one_before_its_view_goes() {
        let (mut s, fake, seen) = shell();
        s.restore(
            &saved(&["http://127.0.0.1:1/a", "http://127.0.0.1:1/b"], 0),
            None,
            rect(800),
        );
        drain(&mut s, &seen);
        assert!(s.is_asleep("t2"));
        s.close_tab("t1");
        let calls = fake.calls();
        let open = calls
            .iter()
            .position(|c| matches!(c, Call::Open { tab, .. } if tab == "t2"))
            .expect("t2 wakes");
        let close = calls
            .iter()
            .position(|c| *c == Call::Close("t1".into()))
            .expect("t1's view closes");
        assert!(open < close, "{calls:?}");
        assert_eq!(fake.controllers(), 1);
        assert!(visible(&fake, "t2"));
    }

    #[test]
    fn a_tabs_document_number_moves_on_a_load_and_a_commit() {
        let (mut s, _fake, seen) = shell();
        s.open("http://127.0.0.1:1/a", rect(800));
        drain(&mut s, &seen);
        let g = |s: &Shell| s.page_of("t1").unwrap().doc_gen;
        let g0 = g(&s);
        s.on_event(WebEvent::Title {
            tab: "t1".into(),
            title: "A".into(),
        });
        assert_eq!(g(&s), g0, "a title is no new document");
        s.on_event(WebEvent::Loading {
            tab: "t1".into(),
            url: "http://127.0.0.1:1/b".into(),
            nav: 9,
        });
        let g1 = g(&s);
        assert!(g1 > g0);
        s.on_event(WebEvent::Url {
            tab: "t1".into(),
            url: "http://127.0.0.1:1/b".into(),
        });
        assert!(g(&s) > g1);
    }

    /// The restore card's two answers (look pick window.p): the start waits on one blank tab, and Restore brings the
    /// saved tabs in and takes the blank one out.
    #[test]
    fn restore_over_blank_brings_the_session_back_and_drops_the_blank_tab() {
        let (mut s, _fake, _seen) = shell();
        s.restore(&Session::default(), None, rect(800));
        assert_eq!(s.tabs().len(), 1);
        assert!(s.view().newtab, "the card is drawn over the new tab page");
        let blank = s.active().unwrap().to_string();
        let urls = ["http://127.0.0.1:1/a", "http://127.0.0.1:1/b"];
        s.restore_over_blank(&saved(&urls, 1), rect(800));
        assert_eq!(s.tabs().len(), 2);
        assert!(s.tabs().get(&blank).is_none());
        let v = s.view();
        assert_eq!(v.rows[0].title, "Title 0");
        assert_eq!(v.active, Some(1));
        assert!(!v.newtab);
        // The blank tab was not worth bringing back: Ctrl+Shift+T has nothing from it.
        assert!(s.closed().is_empty());
        assert_eq!(s.session().tabs.len(), 2);
    }

    #[test]
    fn a_restore_makes_one_view_and_the_others_sleep() {
        let (mut s, fake, seen) = shell();
        let urls: Vec<String> = (0..20)
            .map(|i| format!("http://127.0.0.1:1/p{i}"))
            .collect();
        let refs: Vec<&str> = urls.iter().map(String::as_str).collect();
        s.restore(&saved(&refs, 4), None, rect(800));
        assert_eq!(s.tabs().len(), 20);
        assert_eq!(fake.controllers(), 1);
        assert_eq!(opens(&fake), ["t5"]);
        assert_eq!(s.active(), Some("t5"));
        assert!(visible(&fake, "t5"));
        assert!(s.is_asleep("t1") && !s.is_asleep("t5"));
        // A sleeping row shows its saved title.
        let v = s.view();
        assert_eq!(v.rows[0].title, "Title 0");
        assert!(!v.rows[0].loading);
        drain(&mut s, &seen);
        assert!(s.page().ready);
        // The first click on a sleeping tab makes its view, at the page area, in front; the old one hides.
        s.place(rect(640));
        assert_eq!(s.pick("t2"), vec![UiAct::FocusPage]);
        assert_eq!(fake.controllers(), 2);
        let p = fake.probe("t2").expect("a view for t2");
        assert_eq!((p.bounds, p.visible), (rect(640), true));
        assert!(!visible(&fake, "t5"));
        assert!(!s.is_asleep("t2"));
        assert_eq!(
            fake.view(&Slot::page("t2")).unwrap().url,
            "http://127.0.0.1:1/p1"
        );
        // Its saved title shows until the page says its own.
        assert_eq!(s.view().rows[1].title, "Title 1");
        // Back to a tab with a view: no new view.
        s.pick("t5");
        assert_eq!(fake.controllers(), 2);
    }

    #[test]
    fn the_session_round_trips_through_a_restore() {
        let (mut s, _, seen) = three();
        s.toggle_pin("t3");
        s.toggle_sidebar();
        s.pick("t1");
        drain(&mut s, &seen);
        s.close_tab("t2");
        let saved = s.session();
        assert_eq!(
            saved
                .tabs
                .iter()
                .map(|t| (t.url.as_str(), t.pinned))
                .collect::<Vec<_>>(),
            [
                ("http://127.0.0.1:1/c", true),
                ("http://127.0.0.1:1/a", false)
            ]
        );
        assert_eq!(saved.active, 1);
        assert_eq!(saved.sidebar, SidebarMode::Collapsed);
        assert_eq!(saved.closed.len(), 1);
        assert_eq!(saved.closed[0].tab.url, "http://127.0.0.1:1/b");
        // Through the file's text and into a new shell.
        let text = fb_tabs::restore::session_json(&saved);
        let back = fb_tabs::restore::parse_session(&text).unwrap().session;
        let (mut s2, fake2, _) = shell();
        s2.restore(&back, None, rect(800));
        assert_eq!(s2.session(), saved);
        assert_eq!(fake2.controllers(), 1);
        assert_eq!(s2.sidebar(), SidebarMode::Collapsed);
        assert!(s2.tabs().tabs()[0].pinned);
        assert_eq!(s2.active(), Some("t2"));
    }

    #[test]
    fn the_saved_address_is_the_one_the_page_is_at() {
        let (mut s, _, seen) = shell();
        s.open("http://127.0.0.1:1/a", rect(800));
        drain(&mut s, &seen);
        s.on_event(WebEvent::Url {
            tab: "t1".into(),
            url: "http://127.0.0.1:1/a".into(),
        });
        // A typed address that is still loading is not what is saved.
        s.submit_address("127.0.0.1:1/typed");
        assert_eq!(s.session().tabs[0].url, "http://127.0.0.1:1/a");
    }

    #[test]
    fn a_tab_at_an_over_long_address_survives_a_restart_as_its_origin() {
        let (mut s, _, seen) = three();
        drain(&mut s, &seen);
        let long = format!("http://127.0.0.1:1/b?q={}", "x".repeat(3000));
        s.on_event(WebEvent::Url {
            tab: "t2".into(),
            url: long,
        });
        s.pick("t2");
        let saved = s.session();
        assert_eq!(saved.tabs[1].url, "http://127.0.0.1:1/");
        let text = fb_tabs::restore::session_json(&saved);
        let back = fb_tabs::restore::parse_session(&text).unwrap().session;
        assert_eq!(back.tabs.len(), 3);
        let (mut s2, fake2, _) = shell();
        s2.restore(&back, None, rect(800));
        assert_eq!(s2.tabs().len(), 3);
        // It is still the tab in front, at its origin.
        assert_eq!(s2.active(), Some("t2"));
        assert_eq!(
            fake2.view(&Slot::page("t2")).unwrap().url,
            "http://127.0.0.1:1/"
        );
    }

    #[test]
    fn the_closed_list_holds_only_what_can_open_again() {
        let (mut s, _, seen) = three();
        drain(&mut s, &seen);
        s.on_event(WebEvent::Url {
            tab: "t1".into(),
            url: "data:text/html,hi".into(),
        });
        s.on_event(WebEvent::Url {
            tab: "t2".into(),
            url: format!("http://127.0.0.1:1/b?q={}", "x".repeat(3000)),
        });
        s.close_tab("t1");
        s.close_tab("t2");
        let urls: Vec<&str> = s.closed().iter().map(|c| c.tab.url.as_str()).collect();
        assert_eq!(urls, ["http://127.0.0.1:1/"]);
    }

    #[test]
    fn a_failed_page_is_saved_without_its_error_title() {
        let (mut s, _, _) = shell();
        s.open("http://127.0.0.1:1/a", rect(100));
        s.on_event(WebEvent::Failed {
            tab: "t1".into(),
            why: "no runtime".into(),
            missing_runtime: true,
        });
        assert_eq!(s.session().tabs[0].title, "");
    }

    #[test]
    fn savable_keeps_an_address_or_falls_back_to_its_origin() {
        assert_eq!(
            savable("https://a.example/x").as_deref(),
            Some("https://a.example/x")
        );
        let long = format!("https://a.example:8443?{}", "y".repeat(3000));
        assert_eq!(savable(&long).as_deref(), Some("https://a.example:8443/"));
        assert_eq!(savable("chrome-extension://abc/p.html"), None);
        assert_eq!(savable("data:text/html,hi"), None);
        assert_eq!(savable("about:blank").as_deref(), Some("about:blank"));
    }

    #[test]
    fn an_address_given_at_the_start_opens_after_the_restored_tabs() {
        let (mut s, fake, _) = shell();
        s.restore(
            &saved(&["http://127.0.0.1:1/a", "http://127.0.0.1:1/b"], 0),
            Some("http://127.0.0.1:1/new"),
            rect(800),
        );
        assert_eq!(order(&s), ["t1", "t2", "t3"]);
        assert_eq!(s.active(), Some("t3"));
        // Only the new tab has a view: the restored front tab sleeps until it is picked.
        assert_eq!(opens(&fake), ["t3"]);
        assert!(s.is_asleep("t1"));
        // Closing it returns to the tab used last before it (pick 9.4E-mru): the restored front tab, t1.
        s.close_tab("t3");
        assert_eq!(s.active(), Some("t1"));
        assert_eq!(opens(&fake), ["t3", "t1"]);
    }

    #[test]
    fn nothing_to_restore_opens_one_tab() {
        for session in [
            Session::default(),
            saved(
                &[
                    "javascript:alert(1)",
                    "file:///C:/x",
                    "chrome-extension://x/p.html",
                    "plain",
                ],
                0,
            ),
        ] {
            let (mut s, fake, _) = shell();
            s.restore(&session, None, rect(800));
            assert_eq!(order(&s), ["t1"]);
            assert_eq!(s.page().url, START_PAGE);
            assert_eq!(fake.controllers(), 1);
        }
        // Bad addresses are dropped alone; the front tab follows its tab.
        let (mut s, _, _) = shell();
        s.restore(
            &saved(
                &["file:///C:/x", "http://127.0.0.1:1/a", "https://b.example/"],
                2,
            ),
            None,
            rect(800),
        );
        assert_eq!(s.tabs().len(), 2);
        assert_eq!(s.page().url, "https://b.example/");
    }

    const INSTALLED: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    fn now() -> i64 {
        1
    }

    /// A shell whose extensions list holds one extension (on or off), with a pinned popup button; the engine
    /// answers its add with the probe's id.
    fn installed_shell(enabled: bool) -> (Shell, FakeWeb, Seen) {
        let (s, fake, seen) = shell();
        fake.state.borrow_mut().extension = Some(Ok(probe_ext()));
        let mut reg = fb_ext::Registry::default();
        reg.put(fb_ext::Entry {
            id: INSTALLED.into(),
            engine_id: None,
            name: "Probe".into(),
            version: "1.0".into(),
            enabled,
            pinned: true,
            source: fb_ext::Source::Folder {
                path: r"C:\src".into(),
            },
            signed: false,
            installed_ms: 1,
            permissions: Vec::new(),
            host_permissions: Vec::new(),
            popup: Some("popup.html".into()),
            title: "Probe button".into(),
            icon: None,
            options_page: Some("options.html".into()),
            has_action: true,
        });
        let x = Extensions::new(PathBuf::from(r"C:\p\extensions"), reg, now);
        (s.with_extensions(x), fake, seen)
    }

    const STORE_ID: &str = "eimadpbcbfnmbkopoojfekhnkhdbieeh";

    #[test]
    fn get_extensions_opens_the_store_in_a_new_tab_in_front_only_when_the_store_is_on() {
        let (mut s, _fake, seen) = shell();
        s.open("http://127.0.0.1:1/page", rect(800));
        drain(&mut s, &seen);
        assert!(s.ext_get().is_empty(), "the store is off: nothing opens");
        assert_eq!(s.tabs().len(), 1);
        let mut s = s.with_store(Some(StoreSite::real()));
        s.toggle_extensions();
        assert_eq!(s.ext_get(), vec![UiAct::FocusPage]);
        assert!(!s.exts().is_open(), "the extensions page is behind");
        // The page's tab, the settings tab and the store's.
        assert_eq!(s.tabs().len(), 3);
        assert_eq!(s.active(), Some(order(&s)[2].as_str()));
        assert_eq!(s.page().url, fb_ext::store::STORE_HOME);
        // The e2e's fake store: its own home.
        assert_eq!(
            StoreSite::test(Some("http://127.0.0.1:9".into()))
                .home
                .as_deref(),
            Some("http://127.0.0.1:9/")
        );
    }

    #[test]
    fn the_slint_badge_opens_slints_site_in_a_new_tab_and_closes_the_shield() {
        let (mut s, _fake, seen) = shell();
        s.open("http://127.0.0.1:1/page", rect(800));
        drain(&mut s, &seen);
        s.toggle_shield();
        assert!(s.shield().is_open());
        assert_eq!(s.open_slint_site(), vec![UiAct::FocusPage]);
        assert!(!s.shield().is_open(), "the shield page is behind");
        assert_eq!(s.tabs().len(), 3);
        assert_eq!(s.active(), Some(order(&s)[2].as_str()));
        assert_eq!(s.page().url, "https://slint.dev/");
    }

    #[test]
    fn get_extensions_never_shows_the_tab_under_the_page_on_its_way_to_the_store() {
        // Max's flash (PR 14): the page closed first, so the tab under it showed live for a moment.
        let (s, fake, seen) = shell();
        let mut s = s.with_store(Some(StoreSite::real()));
        s.open("http://127.0.0.1:1/page", rect(800));
        drain(&mut s, &seen);
        let first = s.active().unwrap().to_string();
        s.toggle_extensions();
        s.still_arrived(&first, s.air.token, Some(vec![1]));
        let before = fake.calls().len();
        let seq = s.shown_log().last().map_or(0, |(n, _, _)| *n);
        s.ext_get();
        let calls = fake.calls()[before..].to_vec();
        assert!(
            !calls
                .iter()
                .any(|c| matches!(c, Call::Visible(t, true) if *t == first)),
            "the old tab showed: {calls:?}"
        );
        let store = s.active().unwrap().to_string();
        assert_ne!(store, first);
        assert!(
            calls
                .iter()
                .any(|c| matches!(c, Call::Visible(t, true) if *t == store))
                || calls
                    .iter()
                    .any(|c| matches!(c, Call::Open { visible: true, .. })),
            "the store's tab shows: {calls:?}"
        );
        // The log the e2e reads says the same.
        assert!(
            !s.shown_log()
                .iter()
                .any(|(n, t, on)| *n > seq && *on && *t == first)
        );
    }

    #[test]
    fn an_e2e_store_with_no_fake_site_has_no_home_and_no_real_store_pages() {
        let real = format!("https://chromewebstore.google.com/detail/x/{STORE_ID}");
        let off_net = StoreSite::test(None);
        assert_eq!(off_net.home, None);
        assert_eq!(off_net.detail_id(&real), None);
        // With a fake site: its pages only, never the real store's.
        let site = StoreSite::test(Some("http://127.0.0.1:9".into()));
        assert_eq!(site.detail_id(&real), None);
        assert_eq!(
            site.detail_id(&format!("http://127.0.0.1:9/detail/x/{STORE_ID}"))
                .as_deref(),
            Some(STORE_ID)
        );
        assert_eq!(
            StoreSite::real().detail_id(&real).as_deref(),
            Some(STORE_ID)
        );
        // In the shell: Get extensions opens nothing, and the real store's page gets no bridge.
        let (s, fake, seen) = shell();
        let mut s = s.with_store(Some(StoreSite::test(None)));
        s.open(&real, rect(800));
        drain(&mut s, &seen);
        assert!(s.ext_get().is_empty());
        assert_eq!(s.tabs().len(), 1);
        assert!(fake.bridge().is_some_and(|b| b.script(&real).is_none()));
        click_store(&mut s);
        assert!(s.take_ext_jobs().is_empty());
    }

    /// The store page's bridge says the person clicked its own button.
    fn click_store(s: &mut Shell) -> Vec<UiAct> {
        let tab = s.active().unwrap().to_string();
        s.on_event(WebEvent::Bridge {
            tab,
            context: 3,
            payload: r#"{"kind":"click"}"#.into(),
        })
    }

    #[test]
    fn the_stores_own_button_installs_through_one_dialog_and_removes_with_a_question() {
        let (s, fake, seen) = shell();
        let mut s = s.with_store(Some(StoreSite::real()));
        s.open("https://example.com/", rect(800));
        drain(&mut s, &seen);
        assert!(click_store(&mut s).is_empty(), "no store page: nothing");
        assert!(s.take_ext_jobs().is_empty());
        let page = format!("https://chromewebstore.google.com/detail/dark-reader/{STORE_ID}?hl=en");
        assert!(s.submit_address(&page));
        drain(&mut s, &seen);
        // The page's bridge starts: it is told what is installed (nothing).
        let tab = s.active().unwrap().to_string();
        s.on_event(WebEvent::Bridge {
            tab: tab.clone(),
            context: 3,
            payload: r#"{"kind":"page"}"#.into(),
        });
        assert!(fake.calls().iter().any(|c| matches!(
            c, Call::BridgeReply(t, 3, js) if *t == tab && js.contains("__fbStore([])")
        )));
        assert_eq!(click_store(&mut s), vec![UiAct::FocusDialog]);
        assert!(!s.exts().is_open(), "no jump to the extensions page");
        assert_eq!(s.view().ext_dialog, Some(DialogView::Getting));
        assert!(s.overlay_open(), "the dialog covers the page");
        assert_eq!(s.take_ext_jobs(), vec![ExtJob::Stage(STORE_ID.into())]);
        // Pressed again and again while it is got ready: one dialog, no second fetch.
        assert!(click_store(&mut s).is_empty());
        assert!(click_store(&mut s).is_empty());
        assert!(s.take_ext_jobs().is_empty());
        assert_eq!(s.exts().stages(), 1);
        s.ext_done(ExtDone::Staged(Ok(store_staged(STORE_ID))));
        assert!(
            matches!(s.view().ext_dialog, Some(DialogView::Prompt(ref p)) if p.name == "Probe")
        );
        assert!(click_store(&mut s).is_empty(), "the prompt is not stacked");
        // Add extension: it is installed, the dialog closes.
        assert_eq!(s.ext_dialog(true), vec![UiAct::FocusPage]);
        assert_eq!(s.view().ext_dialog, None);
        assert!(matches!(&s.take_ext_jobs()[..], [ExtJob::Commit(_)]));
        // Once in place the store page reads Remove; a click asks before it removes.
        let staged = store_staged(STORE_ID);
        let folder = PathBuf::from(format!(r"C:\p\extensions\{STORE_ID}\1.0"));
        s.ext_done(ExtDone::Committed(Ok((staged, folder))));
        assert!(s.exts().has(STORE_ID));
        assert_eq!(click_store(&mut s), vec![UiAct::FocusDialog]);
        assert!(
            matches!(s.view().ext_dialog, Some(DialogView::Remove { ref id, .. }) if id == STORE_ID)
        );
        assert!(
            s.take_ext_jobs()
                .iter()
                .all(|j| !matches!(j, ExtJob::Stage(_)))
        );
        // Cancel keeps it.
        assert_eq!(s.ext_dialog(false), vec![UiAct::FocusPage]);
        assert!(s.exts().has(STORE_ID));
        assert!(!s.overlay_open(), "the page is live again");
    }

    fn store_staged(id: &str) -> fb_ext::install::Staged {
        fb_ext::install::Staged {
            folder: PathBuf::from(format!(r"C:\p\extensions\.staging\{id}")),
            manifest: fb_ext::Manifest::parse(
                r#"{"manifest_version":3,"name":"Probe","version":"1.0"}"#,
            )
            .unwrap(),
            id: id.into(),
            signed: true,
            source: fb_ext::registry::Source::Store { id: id.into() },
        }
    }

    #[test]
    fn a_dialog_closed_while_it_is_got_ready_drops_its_extension_unasked() {
        let (s, _fake, seen) = shell();
        let mut s = s.with_store(Some(StoreSite::real()));
        s.open(
            &format!("https://chromewebstore.google.com/detail/x/{STORE_ID}"),
            rect(800),
        );
        drain(&mut s, &seen);
        click_store(&mut s);
        assert_eq!(s.take_ext_jobs(), vec![ExtJob::Stage(STORE_ID.into())]);
        s.ext_dialog(false);
        assert_eq!(s.view().ext_dialog, None);
        s.ext_done(ExtDone::Staged(Ok(store_staged(STORE_ID))));
        assert_eq!(s.view().ext_dialog, None, "no prompt comes back");
        assert!(s.exts().prompt().is_none());
        assert_eq!(
            s.take_ext_jobs(),
            vec![ExtJob::Discard(PathBuf::from(format!(
                r"C:\p\extensions\.staging\{STORE_ID}"
            )))]
        );
        // A new click works again.
        click_store(&mut s);
        assert_eq!(s.take_ext_jobs(), vec![ExtJob::Stage(STORE_ID.into())]);
    }

    #[test]
    fn the_same_version_from_the_store_is_never_asked_again() {
        let (s, _fake, seen) = shell();
        let mut s = s.with_store(Some(StoreSite::real()));
        s.open("http://127.0.0.1:1/page", rect(800));
        drain(&mut s, &seen);
        s.ext_install(STORE_ID);
        s.take_ext_jobs();
        s.ext_done(ExtDone::Staged(Ok(store_staged(STORE_ID))));
        s.ext_dialog(true);
        s.take_ext_jobs();
        let folder = PathBuf::from(format!(r"C:\p\extensions\{STORE_ID}\1.0"));
        s.ext_done(ExtDone::Committed(Ok((store_staged(STORE_ID), folder))));
        s.take_ext_jobs();
        // The page's field again with the same id: fetched, then found to be the same version: no prompt.
        s.ext_install(STORE_ID);
        s.take_ext_jobs();
        s.ext_done(ExtDone::Staged(Ok(store_staged(STORE_ID))));
        assert_eq!(s.view().ext_dialog, None);
        assert!(s.exts().prompt().is_none());
        assert!(
            s.exts()
                .message()
                .is_some_and(|(e, t)| !*e && t.contains("already installed"))
        );
    }

    /// Installs the store's extension `STORE_ID` from the page's field through to the engine: the bubble shows.
    fn install_to_bubble(s: &mut Shell, seen: &Seen) {
        s.ext_install(STORE_ID);
        s.take_ext_jobs();
        s.ext_done(ExtDone::Staged(Ok(store_staged(STORE_ID))));
        s.ext_dialog(true);
        s.take_ext_jobs();
        let folder = PathBuf::from(format!(r"C:\p\extensions\{STORE_ID}\1.0"));
        s.ext_done(ExtDone::Committed(Ok((store_staged(STORE_ID), folder))));
        drain(s, seen);
        assert!(s.view().ext_bubble.is_some(), "the bubble shows");
    }

    #[test]
    fn a_tab_that_comes_to_the_front_under_the_bubble_is_shown_and_the_bubble_goes() {
        let (mut s, fake, seen) = installed_shell(true);
        s.open("http://127.0.0.1:1/page", rect(800));
        drain(&mut s, &seen);
        install_to_bubble(&mut s, &seen);
        assert!(
            s.overlay_open(),
            "the bubble covers the page with its still"
        );
        // The extension's welcome page opens in a new tab in front.
        let welcome = s.new_tab("http://127.0.0.1:1/welcome", Place::End, true);
        assert_eq!(s.view().ext_bubble, None);
        assert!(!s.overlay_open());
        assert!(fake.calls().iter().any(|c| matches!(
            c,
            Call::Open { tab, visible: true, .. } if *tab == welcome
        ) || matches!(c, Call::Visible(t, true) if *t == welcome)));
    }

    #[test]
    fn a_click_or_a_key_ends_the_bubble_and_the_page_comes_back() {
        let (mut s, _fake, seen) = installed_shell(true);
        s.open("http://127.0.0.1:1/page", rect(800));
        drain(&mut s, &seen);
        install_to_bubble(&mut s, &seen);
        s.dismiss_bubble();
        assert_eq!(s.view().ext_bubble, None);
        assert!(!s.overlay_open(), "the page is live again");
        // A key (Alt+Left, back) ends it too.
        let (mut s, _fake, seen) = installed_shell(true);
        s.open("http://127.0.0.1:1/page", rect(800));
        drain(&mut s, &seen);
        install_to_bubble(&mut s, &seen);
        s.on_key(&Key::new(vk::LEFT, false, false, true), false);
        assert_eq!(s.view().ext_bubble, None);
        assert!(!s.overlay_open());
    }

    #[test]
    fn another_overlay_ends_the_bubble() {
        let (mut s, _fake, seen) = installed_shell(true);
        s.open("http://127.0.0.1:1/page", rect(800));
        drain(&mut s, &seen);
        install_to_bubble(&mut s, &seen);
        // The settings tab at its Extensions section comes to the front: the bubble goes with the page.
        s.toggle_extensions();
        assert_eq!(
            s.view().ext_bubble,
            None,
            "no catch of clicks over the page"
        );
        assert!(s.exts().is_open());
        // An overlay over the page (the tab menu) ends it too.
        let (mut s, _fake, seen) = installed_shell(true);
        s.open("http://127.0.0.1:1/page", rect(800));
        drain(&mut s, &seen);
        install_to_bubble(&mut s, &seen);
        s.open_menu("t1", Instant::now());
        assert_eq!(s.view().ext_bubble, None);
        assert!(!s.overlay_open(), "the menu covers nothing");
    }

    #[test]
    fn a_remove_question_closed_by_a_remove_elsewhere_gives_the_page_back() {
        let (s, fake, seen) = shell();
        fake.state.borrow_mut().extension = Some(Ok(probe_ext()));
        let mut s = s.with_store(Some(StoreSite::real()));
        s.open(
            &format!("https://chromewebstore.google.com/detail/x/{STORE_ID}"),
            rect(800),
        );
        drain(&mut s, &seen);
        install_to_bubble(&mut s, &seen);
        s.dismiss_bubble();
        assert_eq!(click_store(&mut s), vec![UiAct::FocusDialog]);
        assert!(matches!(
            s.view().ext_dialog,
            Some(DialogView::Remove { .. })
        ));
        assert!(s.overlay_open());
        // The extension goes another way (its row on the extensions page is not open: the engine's remove alone).
        let row = s
            .exts()
            .registry()
            .entries
            .iter()
            .position(|e| e.id == STORE_ID)
            .unwrap();
        // The still was taken: the page is hidden under the question.
        let tab = s.active().unwrap().to_string();
        let capture = fake
            .calls()
            .iter()
            .rev()
            .find_map(|c| match c {
                Call::Capture(t, token) if *t == tab => Some(*token),
                _ => None,
            })
            .unwrap();
        s.on_event(WebEvent::Still {
            tab: tab.clone(),
            token: capture,
            png: None,
        });
        let before = fake.calls().len();
        s.ext_remove(row);
        drain(&mut s, &seen);
        assert!(!s.exts().has(STORE_ID));
        assert_eq!(s.view().ext_dialog, None);
        assert!(!s.overlay_open());
        assert!(
            fake.calls()[before..]
                .iter()
                .any(|c| matches!(c, Call::Visible(t, true) if *t == tab)),
            "the page is shown live again"
        );
    }

    #[test]
    fn a_toolbar_popup_opened_under_the_bubble_stays_open() {
        let (mut s, _fake, seen) = installed_shell(true);
        s.open("http://127.0.0.1:1/page", rect(800));
        drain(&mut s, &seen);
        install_to_bubble(&mut s, &seen);
        let anchor = PhysRect {
            x: 700,
            y: 5,
            w: 26,
            h: 26,
        };
        assert!(s.ext_action(0, anchor).is_empty());
        assert!(s.ext_popup().is_some());
        assert_eq!(s.view().ext_bubble, None, "the button ends the bubble");
        // The next look at the overlays keeps it.
        s.follow_overlay(Instant::now());
        assert!(s.ext_popup().is_some());
        // With the dialog up, a toolbar button opens no popup: the dialog keeps the keys.
        s.close_ext_popup("test");
        s.ext_install("C:\\x\\ext");
        assert_eq!(s.ext_action(0, anchor), vec![UiAct::FocusDialog]);
        assert!(s.ext_popup().is_none());
    }

    #[test]
    fn the_install_field_s_dialog_takes_the_keys_and_keeps_them_when_it_changes() {
        let (s, _fake, seen) = shell();
        let mut s = s.with_store(Some(StoreSite::real()));
        s.open("http://127.0.0.1:1/page", rect(800));
        drain(&mut s, &seen);
        s.toggle_extensions();
        assert_eq!(s.ext_install(STORE_ID), vec![UiAct::FocusDialog]);
        assert_eq!(s.view().ext_dialog, Some(DialogView::Getting));
        assert_eq!(
            s.ext_done(ExtDone::Staged(Ok(store_staged(STORE_ID)))),
            vec![UiAct::FocusDialog]
        );
        // An empty field opens no dialog.
        s.ext_dialog(false);
        assert!(s.ext_install("  ").is_empty());
    }

    #[test]
    fn a_tab_that_left_the_store_is_never_told_what_is_installed() {
        let (s, fake, seen) = shell();
        let mut s = s.with_store(Some(StoreSite::real()));
        let page = format!("https://chromewebstore.google.com/detail/x/{STORE_ID}");
        s.open(&page, rect(800));
        drain(&mut s, &seen);
        let tab = s.active().unwrap().to_string();
        s.on_event(WebEvent::Bridge {
            tab: tab.clone(),
            context: 3,
            payload: r#"{"kind":"page"}"#.into(),
        });
        let replies = |fake: &FakeWeb| {
            fake.calls()
                .iter()
                .filter(|c| matches!(c, Call::BridgeReply(..)))
                .count()
        };
        assert_eq!(replies(&fake), 1);
        // The tab goes to another site: a new document in place.
        s.on_event(WebEvent::Url {
            tab: tab.clone(),
            url: "https://example.com/".into(),
        });
        assert!(s.store_bridged().is_empty());
        s.tell_store_pages();
        assert_eq!(replies(&fake), 1, "no reply into the new page's worlds");
        // A word from a page that is not the store's is not taken as the bridge's.
        s.on_event(WebEvent::Bridge {
            tab: tab.clone(),
            context: 3,
            payload: r#"{"kind":"page"}"#.into(),
        });
        assert_eq!(replies(&fake), 1);
        assert!(s.store_bridged().is_empty());
    }

    #[test]
    fn with_the_store_off_a_store_page_offers_nothing() {
        let (mut s, fake, seen) = shell();
        s.open(
            &format!("https://chromewebstore.google.com/detail/x/{STORE_ID}"),
            rect(800),
        );
        drain(&mut s, &seen);
        assert!(fake.bridge().is_none(), "no bridge at all");
        assert!(click_store(&mut s).is_empty());
        assert!(s.take_ext_jobs().is_empty());
    }
    #[test]
    fn the_first_page_waits_until_the_saved_extensions_are_in_the_engine() {
        let (mut s, fake, seen) = installed_shell(true);
        s.open("http://127.0.0.1:1/page", rect(800));
        assert!(matches!(&fake.calls()[0], Call::Open { url, .. } if url == START_PAGE));
        drain(&mut s, &seen);
        let calls = fake.calls();
        let add = calls
            .iter()
            .position(|c| {
                matches!(c, Call::AddExtension(f) if f == &format!(r"C:\p\extensions\{INSTALLED}\1.0"))
            })
            .expect("the saved extension is added");
        let nav = calls
            .iter()
            .position(|c| matches!(c, Call::Navigate(_, u) if u == "http://127.0.0.1:1/page"))
            .expect("then the page goes to its address");
        assert!(add < nav);
        assert_eq!(s.exts().settle(), Settle::Done);
        assert!(s.held().is_none());
        // Audit 2026-12-07, finding 5: the released tab is no longer held, so it can sleep like any other.
        assert!(s.hold_tab.is_none(), "the hold ends with the release");
        let id = s.active().unwrap().to_string();
        let ready = PageState {
            ready: true,
            ..PageState::default()
        };
        assert!(
            !s.busy(&id, &ready, false),
            "the start tab is not held for good"
        );
    }

    #[test]
    fn a_turned_off_extension_is_off_in_the_engine_before_the_first_page() {
        let (mut s, fake, seen) = installed_shell(false);
        s.open("http://127.0.0.1:1/page", rect(800));
        drain(&mut s, &seen);
        let calls = fake.calls();
        let off = calls
            .iter()
            .position(|c| matches!(c, Call::EnableExtension(id, false) if id == &probe_ext().id))
            .expect("the extension is turned off");
        let nav = calls
            .iter()
            .position(|c| matches!(c, Call::Navigate(_, u) if u == "http://127.0.0.1:1/page"))
            .expect("then the page goes to its address");
        assert!(off < nav);
        assert!(!fake.state.borrow().installed[0].enabled);
    }

    #[test]
    fn the_button_opens_its_popup_under_it_and_escape_closes_it() {
        let (mut s, fake, seen) = installed_shell(true);
        s.open("http://127.0.0.1:1/page", rect(800));
        drain(&mut s, &seen);
        assert_eq!(s.exts().buttons().len(), 1);
        let anchor = PhysRect {
            x: 700,
            y: 5,
            w: 26,
            h: 26,
        };
        assert!(s.ext_action(0, anchor).is_empty());
        let v = fake.view(&Slot::overlay("t1")).expect("the popup view");
        assert_eq!(
            v.url,
            "chrome-extension://abcdefghijklmnopabcdefghijklmnop/popup.html"
        );
        // It opens out of sight at the biggest popup's size (PR 17); its place is under its button.
        let def = popup_place(anchor, rect(800), (POPUP_W as u32, POPUP_H as u32), 1.0).rect;
        assert_eq!(v.bounds, waiting_box(1.0, 1.0));
        assert_eq!((v.bounds.w, v.bounds.h), (800, 600));
        assert!(v.bounds.right() <= 0 && v.bounds.bottom() <= 0);
        assert_eq!(def.right(), anchor.right());
        assert_eq!(def.y, rect(800).y);
        // The engine's key hook gives the app Escape from the popup view.
        let esc = fb_web::KeyPress {
            vk: vk::ESCAPE,
            scan: 0,
            extended: false,
            ctrl: false,
            shift: false,
            alt: false,
            down: true,
            repeat: false,
            overlay: true,
        };
        assert!(Shell::popup_takes(&esc));
        let acts = s.on_event(WebEvent::View {
            slot: Slot::overlay("t1"),
            event: Box::new(WebEvent::Key {
                tab: "t1".into(),
                key: esc,
            }),
        });
        assert_eq!(acts, vec![UiAct::FocusPage]);
        assert!(s.ext_popup().is_none());
        assert!(fake.calls().contains(&Call::CloseView(Slot::overlay("t1"))));
        // Escape in the window (the keys stayed there after the click) closes it too; with none open it is not
        // taken.
        s.ext_action(0, anchor);
        assert!(s.ext_popup().is_some());
        assert_eq!(s.escape_popup(), vec![UiAct::FocusPage]);
        assert!(s.ext_popup().is_none());
        assert!(fake.view(&Slot::overlay("t1")).is_none());
        assert!(s.escape_popup().is_empty());
        // Once its view is ready and it shows, the popup takes the keys (the click left them in the page), so Escape
        // reaches the popup's key hook. Before it shows it does not.
        s.ext_action(0, anchor);
        let acts = s.on_event(WebEvent::View {
            slot: Slot::overlay("t1"),
            event: Box::new(WebEvent::Ready { tab: "t1".into() }),
        });
        assert!(acts.is_empty());
        assert!(!s.take_popup_focus());
        s.on_event(WebEvent::View {
            slot: Slot::overlay("t1"),
            event: Box::new(WebEvent::ContentSize {
                tab: "t1".into(),
                w: 300,
                h: 200,
                dpr_milli: 1000,
            }),
        });
        s.on_event(WebEvent::View {
            slot: Slot::overlay("t1"),
            event: Box::new(WebEvent::Loaded {
                tab: "t1".into(),
                url: String::new(),
                ok: true,
                status: "0".into(),
                nav: 1,
            }),
        });
        assert!(s.tick(Instant::now() + POPUP_SETTLE));
        assert!(s.take_popup_focus());
        assert!(!s.take_popup_focus());
        assert_eq!(fake.view(&Slot::overlay("t1")).unwrap().bounds.w, 300);
        s.focus_popup();
        assert!(fake.calls().contains(&Call::FocusView(Slot::overlay("t1"))));
        // A resize moves the buttons: the popup closes rather than hang at the old place.
        s.place(rect(900));
        assert!(s.ext_popup().is_none());
        assert!(fake.view(&Slot::overlay("t1")).is_none());
    }

    fn popup_says(s: &mut Shell, e: WebEvent) {
        s.on_event(WebEvent::View {
            slot: Slot::overlay("t1"),
            event: Box::new(e),
        });
    }

    fn sized(w: u32, h: u32) -> WebEvent {
        WebEvent::ContentSize {
            tab: "t1".into(),
            w,
            h,
            dpr_milli: 2250,
        }
    }

    fn popup_loaded() -> WebEvent {
        WebEvent::Loaded {
            tab: "t1".into(),
            url: String::new(),
            ok: true,
            status: "0".into(),
            nav: 1,
        }
    }

    #[test]
    fn a_popup_takes_its_pages_size_follows_it_and_shows_once_it_settled() {
        let (mut s, fake, seen) = installed_shell(true);
        let page = PhysRect {
            x: 0,
            y: 80,
            w: 3000,
            h: 2000,
        };
        s.open("http://127.0.0.1:1/page", page);
        drain(&mut s, &seen);
        s.set_ui_scale(2.25);
        let anchor = PhysRect {
            x: 2900,
            y: 10,
            w: 60,
            h: 60,
        };
        let slot = Slot::overlay("t1");
        s.ext_action(0, anchor);
        assert_eq!(fake.view(&slot).unwrap().bounds, waiting_box(2.25, 1.0));
        assert!(s.popup_shown().is_none());
        // Bitwarden's first measure (before its width is set), then its own size a moment later.
        popup_says(&mut s, sized(120, 600));
        popup_says(&mut s, popup_loaded());
        popup_says(&mut s, sized(480, 600));
        let want = popup_place(anchor, page, (480, 600), 2.25).rect;
        // Not yet: it stays out of sight, at the biggest popup's size, until it shows.
        let waiting = fake.view(&slot).unwrap().bounds;
        assert_eq!((waiting.w, waiting.h), (1800, 1350));
        assert!(waiting.right() <= 0 && waiting.bottom() <= 0);
        assert_eq!((want.w, want.h), (1080, 1350));
        // It shows only once the size stayed the same for a moment after the load.
        let t0 = Instant::now();
        assert!(!s.tick(t0));
        assert!(s.tick(t0 + POPUP_SETTLE));
        assert_eq!(fake.view(&slot).unwrap().bounds, want);
        assert_eq!(s.popup_shown(), Some(want));
        // As it shows, its view's corners are rounded as its frame's (by the web backend, on the engine's window).
        let radius = f64::from(fb_win::popup_look::geometry(2.25).0);
        assert!(radius > 0.0);
        assert!(
            fake.calls()
                .contains(&Call::ViewCorners(slot.clone(), radius))
        );
        assert!((fake.view(&slot).unwrap().corners - radius).abs() < 1e-9);
        // A change of the page's size later moves the box at once (it shows already).
        popup_says(&mut s, sized(480, 400));
        let now = popup_place(anchor, page, (480, 400), 2.25).rect;
        assert_eq!(fake.view(&slot).unwrap().bounds, now);
        assert_eq!(s.popup_shown(), Some(now));
        // The same size again changes nothing.
        let calls = fake.calls().len();
        popup_says(&mut s, sized(480, 400));
        assert_eq!(fake.calls().len(), calls);
        assert!(s.popup_log().iter().any(|l| l.starts_with("shown at ")));
        // The window moved: the popup closes (its frame would stay behind).
        s.parent_moved();
        assert!(s.ext_popup().is_none() && s.popup_fit().is_none());
    }

    #[test]
    fn a_popup_too_tall_for_the_page_area_is_zoomed_and_a_silent_one_shows_at_the_default() {
        let (mut s, fake, seen) = installed_shell(true);
        let page = PhysRect {
            x: 0,
            y: 80,
            w: 1600,
            h: 900,
        };
        s.open("http://127.0.0.1:1/page", page);
        drain(&mut s, &seen);
        s.set_ui_scale(2.25);
        let anchor = PhysRect {
            x: 400,
            y: 10,
            w: 60,
            h: 60,
        };
        let slot = Slot::overlay("t1");
        s.ext_action(0, anchor);
        // The default (360 x 480 CSS) does not fit 900 device pixels at 225 % either: zoomed from the start.
        assert!(
            fake.calls()
                .iter()
                .any(|c| matches!(c, Call::ViewZoom(v, z) if *v == slot && *z < 1.0))
        );
        // The zoom is the view's before it is live (the backend keeps it for its first document), and the waiting
        // box is sized for it, so the page's first viewport is 800 x 600 CSS px.
        let first = popup_place(anchor, page, (POPUP_W as u32, POPUP_H as u32), 2.25);
        let v = fake.view(&slot).unwrap();
        assert!((v.zoom - first.zoom).abs() < 1e-9 && first.zoom < 1.0);
        assert_eq!(v.bounds, waiting_box(2.25, first.zoom));
        popup_says(&mut s, sized(480, 600));
        let p = popup_place(anchor, page, (480, 600), 2.25);
        assert!(p.zoom < 1.0);
        assert!((p.zoom - first.zoom).abs() > 1e-9);
        assert!(fake.calls().contains(&Call::ViewZoom(slot.clone(), p.zoom)));
        // Its zoom changed while it waits: the waiting box follows it.
        let v = fake.view(&slot).unwrap();
        assert!((v.zoom - p.zoom).abs() < 1e-9);
        assert_eq!(v.bounds, waiting_box(2.25, p.zoom));
        assert!(p.rect.bottom() <= page.bottom());
        // Sized but its load never told: it shows after the longer wait.
        let t0 = Instant::now();
        assert!(!s.tick(t0 + POPUP_SETTLE));
        assert!(s.tick(t0 + POPUP_SIZED_WAIT));
        assert_eq!(fake.view(&slot).unwrap().bounds, p.rect);
        // A page that says no size at all shows at the default after its wait.
        s.close_ext_popup("test");
        s.ext_action(0, anchor);
        let t0 = Instant::now();
        popup_says(&mut s, popup_loaded());
        assert!(!s.tick(t0 + POPUP_SIZED_WAIT));
        assert!(s.tick(t0 + POPUP_WAIT));
        assert!(fake.view(&slot).unwrap().bounds.right() > 0);
        // It shows at the default box, zoomed for it (the zoom was set as it opened, never changed after).
        let v = fake.view(&slot).unwrap();
        assert_eq!(v.bounds, first.rect);
        assert!((v.zoom - first.zoom).abs() < 1e-9);
        assert!(
            s.popup_log()
                .last()
                .is_some_and(|l| l.contains("said no size")),
            "{:?}",
            s.popup_log()
        );
        // A size for no open popup (the probe's, or late) is dropped.
        s.close_ext_popup("test");
        popup_says(&mut s, sized(200, 200));
        assert!(s.popup_fit().is_none());
    }

    #[test]
    fn a_popup_stays_inside_the_page_and_a_second_click_closes_it() {
        let page = rect(800);
        let left = popup_place(
            PhysRect {
                x: 0,
                y: 5,
                w: 26,
                h: 26,
            },
            page,
            (360, 480),
            1.0,
        )
        .rect;
        assert_eq!(left.x, page.x);
        let small = popup_place(
            PhysRect {
                x: 50,
                y: 5,
                w: 26,
                h: 26,
            },
            PhysRect {
                x: 0,
                y: 36,
                w: 100,
                h: 80,
            },
            (360, 480),
            1.0,
        )
        .rect;
        assert!(
            small.x >= 0 && small.right() <= 100 && small.bottom() <= 116,
            "{small:?}"
        );
        let (mut s, fake, seen) = installed_shell(true);
        s.open("http://127.0.0.1:1/page", rect(800));
        drain(&mut s, &seen);
        s.ext_action(
            0,
            PhysRect {
                x: 700,
                y: 5,
                w: 26,
                h: 26,
            },
        );
        assert!(s.ext_popup().is_some());
        s.ext_action(
            0,
            PhysRect {
                x: 700,
                y: 5,
                w: 26,
                h: 26,
            },
        );
        assert!(s.ext_popup().is_none());
        assert!(fake.view(&Slot::overlay("t1")).is_none());
    }

    /// Audit 2026-12-07, finding 18, with the pages as tabs (2026-12-12): a toolbar button pressed with the settings
    /// tab in front opens no popup (the tab has no page for it to act on); from the page's tab it opens.
    #[test]
    fn a_toolbar_popup_opens_from_a_web_tab_only() {
        let (mut s, _fake, seen) = installed_shell(true);
        s.open("http://127.0.0.1:1/page", rect(800));
        drain(&mut s, &seen);
        s.toggle_settings();
        let anchor = PhysRect {
            x: 700,
            y: 5,
            w: 26,
            h: 26,
        };
        s.ext_action(0, anchor);
        assert!(s.ext_popup().is_none());
        assert!(s.popup_log().iter().any(|l| l.contains("Settings tab")));
        s.pick("t1");
        s.ext_action(0, anchor);
        assert!(s.ext_popup().is_some());
        // The next look at the overlays keeps the popup.
        s.follow_overlay(Instant::now());
        assert!(s.ext_popup().is_some(), "{:?}", s.popup_log());
    }

    #[test]
    fn the_probe_ignores_a_saved_session() {
        let (s, _, _) = shell();
        let mut s = s.with_extension(plan(false));
        s.restore(
            &saved(&["http://127.0.0.1:1/a", "http://127.0.0.1:1/b"], 1),
            Some("http://127.0.0.1:1/probe"),
            rect(800),
        );
        assert_eq!(order(&s), ["t1"]);
        assert_eq!(s.ext_tab(), Some("t1"));
    }

    #[test]
    fn closing_a_sleeping_tab_closes_no_view() {
        let (mut s, fake, _) = shell();
        s.restore(
            &saved(&["http://127.0.0.1:1/a", "http://127.0.0.1:1/b"], 1),
            None,
            rect(800),
        );
        s.close_tab("t1");
        assert!(!fake.calls().contains(&Call::Close("t1".into())));
        assert!(!s.is_asleep("t1"));
        assert_eq!(s.closed().len(), 1);
        assert_eq!(s.closed()[0].tab.title, "Title 0");
        // The menu's Reload on a sleeping tab behind loads it, still behind.
        let (mut s, fake, _) = shell();
        s.restore(
            &saved(&["http://127.0.0.1:1/a", "http://127.0.0.1:1/b"], 1),
            None,
            rect(800),
        );
        s.open_menu("t1", Instant::now());
        s.menu_pick(MenuItem::Reload);
        assert!(!s.is_asleep("t1"));
        assert_eq!(fake.controllers(), 2);
        assert!(!visible(&fake, "t1"));
        assert_eq!(s.active(), Some("t2"));
    }

    #[test]
    fn ctrl_shift_t_reopens_the_last_closed_tabs_where_they_stood() {
        let (mut s, fake, seen) = three();
        s.toggle_pin("t1");
        for (tab, title) in [("t1", "A"), ("t2", "B")] {
            s.on_event(WebEvent::Title {
                tab: tab.into(),
                title: title.into(),
            });
        }
        drain(&mut s, &seen);
        s.close_tab("t2");
        s.close_tab("t1");
        // A blank tab is not kept.
        s.new_blank_tab();
        s.on_key(&ctrl(vk::W), false);
        assert_eq!(s.closed().len(), 2);
        let shift_t = Key::new(vk::T, true, true, false);
        assert_eq!(s.on_key(&shift_t, false), vec![UiAct::FocusPage]);
        // t1 comes back pinned, first, in front, with its old title until the page says its own.
        assert_eq!(order(&s), ["t5", "t3"]);
        assert!(s.tabs().tabs()[0].pinned);
        assert_eq!(s.active(), Some("t5"));
        assert_eq!(s.view().rows[0].title, "A");
        assert!(visible(&fake, "t5"));
        assert_eq!(
            fake.view(&Slot::page("t5")).unwrap().url,
            "http://127.0.0.1:1/a"
        );
        // A held Ctrl+Shift+T reopens one only.
        s.on_key(&shift_t, true);
        assert_eq!(s.tabs().len(), 2);
        s.on_key(&shift_t, false);
        assert_eq!(order(&s), ["t5", "t6", "t3"]);
        assert_eq!(s.page().url, "http://127.0.0.1:1/b");
        // Nothing left: nothing happens.
        assert!(s.on_key(&shift_t, false).is_empty());
        assert_eq!(s.tabs().len(), 3);
    }

    #[test]
    fn the_closed_list_keeps_the_last_25() {
        let (mut s, _, _) = shell();
        s.open("http://127.0.0.1:1/0", rect(800));
        for i in 1..=30 {
            s.new_tab(&format!("http://127.0.0.1:1/{i}"), Place::End, true);
            s.close_index(0);
        }
        assert_eq!(s.closed().len(), fb_tabs::restore::MAX_CLOSED);
        assert_eq!(s.closed()[0].tab.url, "http://127.0.0.1:1/5");
    }

    #[test]
    fn a_second_launchs_address_opens_a_tab_in_front() {
        let (mut s, fake, _) = three();
        s.pick("t1");
        assert_eq!(
            s.open_handed("http://127.0.0.1:1/handed"),
            vec![UiAct::FocusPage]
        );
        assert_eq!(order(&s), ["t1", "t2", "t3", "t4"]);
        assert_eq!(s.active(), Some("t4"));
        assert!(visible(&fake, "t4") && !visible(&fake, "t1"));
    }

    // ---- history, bookmarks and the suggestions ----

    use crate::library::StoreOp;
    use fb_store::{Answer, Read, Suggestion, Write};

    fn clock() -> i64 {
        1_000_000
    }

    /// A shell whose bookmarks came (empty), the start's ops taken.
    fn records() -> (Shell, FakeWeb, Seen) {
        let (mut s, fake, seen) = shell();
        s.set_clock(clock);
        answer_bookmarks(&mut s, Vec::new());
        (s, fake, seen)
    }

    fn answer_bookmarks(s: &mut Shell, list: Vec<fb_store::Bookmark>) {
        let ops = s.take_store_ops();
        let token = ops
            .iter()
            .find_map(|o| match o {
                StoreOp::Read {
                    token,
                    read: Read::Bookmarks,
                } => Some(*token),
                _ => None,
            })
            .expect("the bookmarks are asked for at the start");
        assert!(s.on_store(token, Answer::Bookmarks(list)));
    }

    fn writes(s: &mut Shell) -> Vec<Write> {
        s.take_store_ops()
            .into_iter()
            .filter_map(|o| match o {
                StoreOp::Write(w) => Some(w),
                StoreOp::Read { .. } => None,
            })
            .collect()
    }

    fn last_read(s: &mut Shell) -> (u64, Read) {
        s.take_store_ops()
            .into_iter()
            .rev()
            .find_map(|o| match o {
                StoreOp::Read { token, read } => Some((token, read)),
                StoreOp::Write(_) => None,
            })
            .expect("a read")
    }

    /// The page in `tab` commits `url` with `title` and loads.
    fn visit_in(s: &mut Shell, tab: &str, url: &str, title: &str) {
        s.on_event(WebEvent::Url {
            tab: tab.into(),
            url: url.into(),
        });
        s.on_event(WebEvent::Title {
            tab: tab.into(),
            title: title.into(),
        });
        s.on_event(loaded_in(tab, url));
    }

    #[test]
    fn a_page_that_loads_is_a_visit_and_a_reload_is_not() {
        let (mut s, _, seen) = records();
        s.open("http://127.0.0.1:1/a", rect(800));
        drain(&mut s, &seen);
        visit_in(&mut s, "t1", "http://127.0.0.1:1/a", "A");
        assert_eq!(
            writes(&mut s),
            [Write::Visit {
                url: "http://127.0.0.1:1/a".into(),
                title: "A".into(),
                time: clock()
            }]
        );
        // A reload loads the same address again: no visit. A new title is kept.
        s.on_event(loaded("http://127.0.0.1:1/a"));
        s.on_event(WebEvent::Title {
            tab: "t1".into(),
            title: "A2".into(),
        });
        assert_eq!(
            writes(&mut s),
            [Write::Title {
                url: "http://127.0.0.1:1/a".into(),
                title: "A2".into()
            }]
        );
        visit_in(&mut s, "t1", "http://127.0.0.1:1/b", "B");
        assert!(
            matches!(writes(&mut s).as_slice(), [Write::Visit { url, .. }] if url.ends_with("/b"))
        );
        // A failed load and the blank page are not visits.
        s.on_event(WebEvent::Loaded {
            tab: "t1".into(),
            url: "http://127.0.0.1:1/c".into(),
            ok: false,
            status: "0".into(),
            nav: 9,
        });
        visit_in(&mut s, "t1", "about:blank", "");
        assert!(writes(&mut s).is_empty());
    }

    /// Audit 2026-12-06, 3: a step inside the page (`history.pushState`, as YouTube and GitHub move between their
    /// pages) raises no load, but is a visit; the page's later title goes to that visit.
    #[test]
    fn a_step_inside_the_page_is_a_visit_and_keeps_its_title() {
        let (mut s, _, seen) = records();
        s.open("http://127.0.0.1:1/a", rect(800));
        drain(&mut s, &seen);
        visit_in(&mut s, "t1", "http://127.0.0.1:1/a", "A");
        writes(&mut s);
        s.on_event(WebEvent::SameDocument {
            tab: "t1".into(),
            url: "http://127.0.0.1:1/watch?v=1".into(),
        });
        s.on_event(WebEvent::Title {
            tab: "t1".into(),
            title: "Video 1".into(),
        });
        assert_eq!(
            writes(&mut s),
            [
                Write::Visit {
                    url: "http://127.0.0.1:1/watch?v=1".into(),
                    title: "A".into(),
                    time: clock()
                },
                Write::Title {
                    url: "http://127.0.0.1:1/watch?v=1".into(),
                    title: "Video 1".into()
                }
            ]
        );
        // The same step said again (a `Loaded` after a fragment step, a second event) is one visit.
        s.on_event(WebEvent::SameDocument {
            tab: "t1".into(),
            url: "http://127.0.0.1:1/watch?v=1".into(),
        });
        s.on_event(loaded("http://127.0.0.1:1/watch?v=1"));
        assert!(writes(&mut s).is_empty());
        // A step to a page the records do not keep is no visit.
        s.on_event(WebEvent::SameDocument {
            tab: "t1".into(),
            url: "about:blank#x".into(),
        });
        assert!(writes(&mut s).is_empty());
    }

    /// Review of PR 19, 4: a step that only changes the `#fragment` is no visit, and a tab's steps count at most once
    /// a second, the newest written after (a map that moves its address as you pan).
    #[test]
    fn fragment_steps_are_no_visits_and_quick_steps_are_held_back() {
        static NOW: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(1_000_000);
        fn now() -> i64 {
            NOW.load(std::sync::atomic::Ordering::Relaxed)
        }
        let set = |ms: i64| NOW.store(ms, std::sync::atomic::Ordering::Relaxed);
        let (mut s, _, seen) = records();
        s.set_clock(now);
        s.open("http://127.0.0.1:1/a", rect(800));
        drain(&mut s, &seen);
        visit_in(&mut s, "t1", "http://127.0.0.1:1/a", "A");
        writes(&mut s);
        let step = |s: &mut Shell, url: &str| {
            s.on_event(WebEvent::SameDocument {
                tab: "t1".into(),
                url: url.into(),
            });
        };
        // An anchor, then its `Loaded`: no visit.
        step(&mut s, "http://127.0.0.1:1/a#part");
        s.on_event(loaded("http://127.0.0.1:1/a#part"));
        assert!(writes(&mut s).is_empty());
        // The first step is written at once; the next ones in the same second wait, and only the newest is written.
        step(&mut s, "http://127.0.0.1:1/map@1");
        assert_eq!(
            writes(&mut s),
            [Write::Visit {
                url: "http://127.0.0.1:1/map@1".into(),
                title: "A".into(),
                time: 1_000_000
            }]
        );
        set(1_000_200);
        step(&mut s, "http://127.0.0.1:1/map@2");
        set(1_000_400);
        step(&mut s, "http://127.0.0.1:1/map@3");
        s.on_event(WebEvent::Title {
            tab: "t1".into(),
            title: "Map 3".into(),
        });
        let held: Vec<Write> = writes(&mut s)
            .into_iter()
            .filter(|w| matches!(w, Write::Visit { .. }))
            .collect();
        assert!(held.is_empty(), "held back: {held:?}");
        set(1_001_000);
        assert_eq!(
            writes(&mut s),
            [Write::Visit {
                url: "http://127.0.0.1:1/map@3".into(),
                title: "Map 3".into(),
                time: 1_000_400
            }]
        );
        // A quiet tab's next step is written at once again.
        set(1_005_000);
        writes(&mut s);
        step(&mut s, "http://127.0.0.1:1/map@4");
        assert_eq!(writes(&mut s).len(), 1);
    }

    /// Audit 2026-12-06, 39: the arrows and Enter on a suggested address longer than the field takes (2048) open it,
    /// as a click on it does; it used to close the list and load nothing.
    #[test]
    fn enter_on_a_long_suggestion_opens_it() {
        let (mut s, fake, seen) = records();
        s.open("http://127.0.0.1:1/a", rect(800));
        drain(&mut s, &seen);
        s.address_typed("long");
        let (token, _) = last_read(&mut s);
        let long = format!(
            "http://127.0.0.1:1/long?{}",
            "q".repeat(fb_web::url::TARGET_MAX)
        );
        s.on_store(
            token,
            Answer::Suggest(vec![Suggestion {
                url: long.clone(),
                title: String::new(),
                visits: 1,
                bookmarked: false,
                score: 1.0,
            }]),
        );
        s.suggest_move(1);
        assert_eq!(s.records().suggest_selected, Some(0));
        assert!(s.submit_address("long"));
        assert_eq!(navigations(&fake).last(), Some(&long));
        // Typed text that long is still refused.
        assert!(!s.submit_address(&long));
    }

    #[test]
    fn a_restored_tabs_first_load_is_not_a_visit() {
        let (mut s, _, seen) = shell();
        s.set_clock(clock);
        s.restore(
            &saved(&["http://127.0.0.1:1/a", "http://127.0.0.1:1/b"], 0),
            None,
            rect(800),
        );
        drain(&mut s, &seen);
        s.take_store_ops();
        visit_in(&mut s, "t1", "http://127.0.0.1:1/a", "A");
        s.pick("t2");
        drain(&mut s, &seen);
        visit_in(&mut s, "t2", "http://127.0.0.1:1/b", "B");
        // Their titles may be said again (a title write changes no count), but no visit is recorded.
        let visits = |w: Vec<Write>| {
            w.into_iter()
                .filter(|w| matches!(w, Write::Visit { .. }))
                .count()
        };
        assert_eq!(visits(writes(&mut s)), 0);
        // A link followed from it is.
        visit_in(&mut s, "t2", "http://127.0.0.1:1/c", "C");
        assert_eq!(visits(writes(&mut s)), 1);
    }

    #[test]
    fn the_star_and_ctrl_d_bookmark_the_page_in_front() {
        let (mut s, _, seen) = shell();
        s.open("http://127.0.0.1:1/a", rect(800));
        drain(&mut s, &seen);
        visit_in(&mut s, "t1", "http://127.0.0.1:1/a", "A");
        // Before the store's bookmarks come, the star cannot act.
        assert!(!s.view().can_star);
        assert_eq!(s.toggle_star(), None);
        answer_bookmarks(&mut s, Vec::new());
        assert!(s.view().can_star);
        assert_eq!(s.toggle_star(), Some(true));
        assert!(s.view().starred);
        assert_eq!(s.records().bookmarks.len(), 1);
        assert!(matches!(writes(&mut s).as_slice(), [Write::PutBookmark(b)] if b.title == "A"));
        s.on_key(&ctrl(vk::D), false);
        assert!(!s.view().starred);
        assert_eq!(writes(&mut s), [Write::RemoveBookmark(1)]);
        // A held Ctrl+D does not toggle again and again.
        s.on_key(&ctrl(vk::D), true);
        assert!(!s.view().starred);
        // The blank page has no star.
        s.new_blank_tab();
        assert!(!s.view().can_star);
    }

    #[test]
    fn a_bookmark_opens_in_the_tab_in_front_and_a_folder_opens_its_pages() {
        let (mut s, fake, seen) = shell();
        s.open("about:blank", rect(800));
        drain(&mut s, &seen);
        let b = |id, parent, folder, url: &str| fb_store::Bookmark {
            id,
            parent,
            folder,
            url: url.into(),
            title: format!("b{id}"),
            position: id,
        };
        answer_bookmarks(
            &mut s,
            vec![
                b(1, None, false, "http://127.0.0.1:1/a"),
                b(2, None, true, ""),
                b(3, Some(2), false, "http://127.0.0.1:1/c"),
            ],
        );
        assert_eq!(s.records().bookmarks.len(), 2);
        assert!(s.bookmark_click(1).is_empty());
        assert_eq!(s.records().bookmarks.len(), 3);
        assert_eq!(s.bookmark_click(2), [UiAct::FocusPage]);
        assert_eq!(
            navigations(&fake).last().map(String::as_str),
            Some("http://127.0.0.1:1/c")
        );
        // The menu leaves the page live; Open in a new tab opens one in front.
        s.open_bookmark_menu(0);
        assert_eq!(s.records().bookmark_menu[0], "Open in a new tab");
        assert_eq!(s.phase(), Phase::Live);
        s.bookmark_menu_pick(0);
        assert!(s.records().bookmark_menu.is_empty());
        assert_eq!(s.tabs().len(), 2);
        assert_eq!(s.page().url, "http://127.0.0.1:1/a");
    }

    #[test]
    fn typed_text_asks_for_suggestions_and_they_cover_the_page() {
        let (mut s, fake, seen) = records();
        s.open("http://127.0.0.1:1/a", rect(800));
        drain(&mut s, &seen);
        s.address_typed("nav");
        let (token, read) = last_read(&mut s);
        assert_eq!(
            read,
            Read::Suggest {
                text: "nav".into(),
                now: clock(),
                limit: crate::library::SUGGESTIONS_MAX
            }
        );
        assert_eq!(s.phase(), Phase::Live);
        let sug = |u: &str| Suggestion {
            url: u.into(),
            title: String::new(),
            visits: 1,
            bookmarked: false,
            score: 1.0,
        };
        assert!(s.on_store(
            token,
            Answer::Suggest(vec![
                sug("http://127.0.0.1:1/nav-1"),
                sug("http://127.0.0.1:1/nav-2")
            ])
        ));
        assert_eq!(s.records().suggestions.len(), 2);
        // The list reaches over the page: its still is taken and the page hides behind it.
        assert!(matches!(s.phase(), Phase::Capturing(_)));
        drain(&mut s, &seen);
        assert_eq!(s.phase(), Phase::Still);
        // The arrows pick the second; Enter opens it, not the typed text.
        s.suggest_move(1);
        s.suggest_move(1);
        assert_eq!(s.records().suggest_selected, Some(1));
        assert!(s.submit_address("nav"));
        assert_eq!(
            navigations(&fake).last().map(String::as_str),
            Some("http://127.0.0.1:1/nav-2")
        );
        assert!(s.records().suggestions.is_empty());
        assert_eq!(s.phase(), Phase::Live);
        // A click on a row opens it too.
        s.address_typed("na");
        let (token, _) = last_read(&mut s);
        s.on_store(
            token,
            Answer::Suggest(vec![sug("http://127.0.0.1:1/nav-1")]),
        );
        assert_eq!(s.pick_suggestion(0), [UiAct::FocusPage]);
        assert_eq!(
            navigations(&fake).last().map(String::as_str),
            Some("http://127.0.0.1:1/nav-1")
        );
        assert_eq!(s.phase(), Phase::Live);
    }

    #[test]
    fn enter_after_more_typing_opens_the_typed_text_not_the_old_row() {
        let (mut s, fake, seen) = records();
        s.open("http://127.0.0.1:1/a", rect(800));
        drain(&mut s, &seen);
        s.address_typed("nav");
        let (token, _) = last_read(&mut s);
        let sug = |u: &str| Suggestion {
            url: u.into(),
            title: String::new(),
            visits: 1,
            bookmarked: false,
            score: 1.0,
        };
        s.on_store(
            token,
            Answer::Suggest(vec![sug("http://127.0.0.1:1/nav-1")]),
        );
        s.suggest_move(1);
        assert_eq!(s.records().suggest_selected, Some(0));
        // One more letter; Enter comes before the store's new answer.
        s.address_typed("http://127.0.0.1:1/other");
        assert!(s.submit_address("http://127.0.0.1:1/other"));
        assert_eq!(
            navigations(&fake).last().map(String::as_str),
            Some("http://127.0.0.1:1/other")
        );
    }

    #[test]
    fn a_click_away_from_the_list_closes_it_and_the_page_comes_back() {
        let (mut s, _fake, seen) = records();
        s.open("http://127.0.0.1:1/a", rect(800));
        drain(&mut s, &seen);
        s.address_typed("nav");
        let (token, _) = last_read(&mut s);
        s.on_store(
            token,
            Answer::Suggest(vec![Suggestion {
                url: "http://127.0.0.1:1/nav-1".into(),
                title: String::new(),
                visits: 1,
                bookmarked: false,
                score: 1.0,
            }]),
        );
        drain(&mut s, &seen);
        assert_eq!(s.phase(), Phase::Still);
        // The window's dismiss area over the page (`suggest-dismissed`) ends the list.
        s.end_suggest();
        assert!(s.records().suggestions.is_empty());
        drain(&mut s, &seen);
        assert_eq!(s.phase(), Phase::Live);
    }

    #[test]
    fn an_address_from_the_records_that_is_not_a_web_page_is_not_opened() {
        let (mut s, fake, seen) = records();
        s.open("http://127.0.0.1:1/a", rect(800));
        drain(&mut s, &seen);
        let before = navigations(&fake).len();
        s.address_typed("x");
        let (token, _) = last_read(&mut s);
        s.on_store(
            token,
            Answer::Suggest(vec![Suggestion {
                url: "javascript:alert(1)".into(),
                title: "x".into(),
                visits: 1,
                bookmarked: false,
                score: 1.0,
            }]),
        );
        assert_eq!(s.pick_suggestion(0), [UiAct::FocusPage]);
        assert_eq!(navigations(&fake).len(), before);
        // The history page's row, the same.
        s.on_key(&ctrl(vk::H), false);
        let (token, _) = last_read(&mut s);
        s.on_store(
            token,
            Answer::History(vec![fb_store::HistoryEntry {
                url: "file:///C:/secret.txt".into(),
                title: String::new(),
                visits: 1,
                last_visit: 1,
            }]),
        );
        s.history_open_row(0);
        assert_eq!(navigations(&fake).len(), before);
        assert!(from_records("https://ok.example/").is_some());
        assert!(from_records("JAVASCRIPT:alert(1)").is_none());
        // A long visited address (a redirect, a link) still opens from the records.
        let long = format!("https://ok.example/{}", "a".repeat(4000));
        assert_eq!(from_records(&long), Some(long.clone()));
    }

    #[test]
    fn ctrl_h_opens_the_history_tab_and_a_row_opens_in_its_place() {
        let (mut s, fake, seen) = records();
        s.open("http://127.0.0.1:1/a", rect(800));
        drain(&mut s, &seen);
        assert_eq!(s.on_key(&ctrl(vk::H), false), [UiAct::FocusHistory]);
        let (token, read) = last_read(&mut s);
        assert!(matches!(read, Read::History { ref text, .. } if text.is_empty()));
        assert!(s.records().history.is_some());
        // Its own tab: nothing of the page to cover.
        assert_eq!(s.phase(), Phase::Live);
        let entry = fb_store::HistoryEntry {
            url: "http://127.0.0.1:1/z".into(),
            title: "Z".into(),
            visits: 2,
            last_visit: 5,
        };
        assert!(s.on_store(token, Answer::History(vec![entry])));
        assert_eq!(s.records().history.unwrap().entries.len(), 1);
        s.history_delete_last(60);
        let w = writes(&mut s);
        assert_eq!(
            w,
            [Write::DeleteRange {
                from: clock() - 3_600_000,
                to: clock() + 60_000
            }]
        );
        assert_eq!(s.history_open_row(0), [UiAct::FocusPage]);
        assert!(s.records().history.is_none());
        assert_eq!(
            fake.view(&Slot::page(s.active().unwrap())).map(|v| v.url),
            Some("http://127.0.0.1:1/z".to_string())
        );
        assert!(s.app_tab(AppPage::History).is_none(), "the tab went there");
        assert_eq!(s.phase(), Phase::Live);
        // Ctrl+H twice: open, then the history tab stays (one tab, in front).
        s.on_key(&ctrl(vk::H), false);
        assert_eq!(s.on_key(&ctrl(vk::H), false), [UiAct::FocusHistory]);
        assert!(s.records().history.is_some());
    }

    #[test]
    fn the_history_page_closes_when_another_tab_comes_to_the_front_or_the_page_goes() {
        let (mut s, _, seen) = records();
        s.open("http://127.0.0.1:1/a", rect(800));
        s.new_tab("http://127.0.0.1:1/b", Place::End, true);
        drain(&mut s, &seen);
        // A click on another tab.
        s.toggle_history();
        drain(&mut s, &seen);
        assert_eq!(s.phase(), Phase::Live);
        s.pick("t1");
        assert!(s.records().history.is_none());
        assert_eq!(s.phase(), Phase::Live);
        // An address typed and entered.
        s.toggle_history();
        drain(&mut s, &seen);
        assert!(s.submit_address("http://127.0.0.1:1/c"));
        assert!(s.records().history.is_none());
        assert_eq!(s.phase(), Phase::Live);
        // A new tab, and a second launch's address.
        s.toggle_history();
        s.new_blank_tab();
        assert!(s.records().history.is_none());
        assert_eq!(s.phase(), Phase::Live);
        s.toggle_history();
        s.open_handed("http://127.0.0.1:1/d");
        assert!(s.records().history.is_none());
        assert_eq!(s.phase(), Phase::Live);
        // The bookmark menu closes on a key too.
        assert_eq!(s.toggle_star(), Some(true));
        s.open_bookmark_menu(0);
        assert!(!s.records().bookmark_menu.is_empty());
        s.on_key(&ctrl(vk::R), false);
        assert!(s.records().bookmark_menu.is_empty());
    }

    #[test]
    fn a_store_that_failed_is_said_and_the_browser_goes_on() {
        let (mut s, _, seen) = shell();
        s.open("http://127.0.0.1:1/a", rect(800));
        drain(&mut s, &seen);
        let (token, _) = last_read(&mut s);
        assert!(s.on_store(token, Answer::Failed("not open".into())));
        assert_eq!(s.library().error(), Some("not open"));
        assert!(!s.view().can_star);
        assert!(s.submit_address("http://127.0.0.1:1/b"));
    }

    // ---- tab sleeping ----

    const SEC: Duration = Duration::from_secs(1);

    /// Three loaded tabs (t3 in front) that sleep after 5 s (level 1) and 30 s (level 2).
    fn sleepy() -> (Shell, FakeWeb, Seen) {
        let (s, fake, seen) = three();
        let mut s = s.with_sleep(SleepConfig {
            on: true,
            suspend_after: 5 * SEC,
            discard_after: 30 * SEC,
            pinned_awake: true,
        });
        for (t, u) in [("t1", "a"), ("t2", "b"), ("t3", "c")] {
            s.on_event(loaded_in(t, &format!("http://127.0.0.1:1/{u}")));
        }
        drain(&mut s, &seen);
        (s, fake, seen)
    }

    /// The scroll reads the shell asked of the tab, by id.
    fn reads(fake: &FakeWeb, tab: &str) -> Vec<u64> {
        fake.calls()
            .into_iter()
            .filter_map(|c| match c {
                Call::Script(t, id, js) if t == tab && js == SCROLL_READ => Some(id),
                _ => None,
            })
            .collect()
    }

    /// Answers the tab's last scroll read with `json`.
    fn answer(s: &mut Shell, fake: &FakeWeb, seen: &Seen, tab: &str, json: &str) {
        let id = *reads(fake, tab).last().expect("a scroll read");
        assert!(id >= OWN_SCRIPTS);
        s.on_event(WebEvent::Script {
            id,
            result: Ok(json.into()),
        });
        drain(s, seen);
    }

    fn count(fake: &FakeWeb, want: &Call) -> usize {
        fake.calls().iter().filter(|c| *c == want).count()
    }

    #[test]
    fn a_tab_behind_suspends_then_closes_and_comes_back_at_its_scroll() {
        let (mut s, fake, seen) = sleepy();
        let t0 = Instant::now();
        s.tick(t0);
        s.tick(t0 + 4 * SEC);
        assert!(reads(&fake, "t1").is_empty());
        // Level 1: the scroll is read first, then the engine is asked to suspend.
        s.tick(t0 + 5 * SEC);
        assert_eq!(reads(&fake, "t1").len(), 1);
        assert_eq!(reads(&fake, "t2").len(), 1);
        assert!(reads(&fake, "t3").is_empty(), "the front tab never sleeps");
        // The e2e's answers never hold the shell's own.
        answer(&mut s, &fake, &seen, "t1", "[0,1234]");
        answer(&mut s, &fake, &seen, "t2", "[0,0]");
        assert!(s.scripts().is_empty());
        assert_eq!(count(&fake, &Call::Suspend("t1".into())), 1);
        assert_eq!(s.sleep_level("t1"), Level::Suspended);
        assert_eq!(s.view().rows[0].sleep, 1);
        assert!(fake.probe("t1").unwrap().suspended);
        // Asked once only.
        s.tick(t0 + 10 * SEC);
        assert_eq!(reads(&fake, "t1").len(), 1);
        // Level 2: the suspended page is not woken to be read again (its position was read before level 1); its
        // view closes at once.
        s.tick(t0 + 30 * SEC);
        assert_eq!(reads(&fake, "t1").len(), 1);
        assert!(!fake.calls().contains(&Call::Resume("t1".into())));
        assert!(fake.calls().contains(&Call::Close("t1".into())));
        assert_eq!(s.sleep_level("t1"), Level::Discarded);
        assert_eq!(s.view().rows[0].sleep, 2);
        assert_eq!(fake.controllers(), 1);
        assert_eq!(s.page_of("t1").unwrap().url, "http://127.0.0.1:1/a");
        // Nothing more while it has no view.
        s.tick(t0 + 100 * SEC);
        assert_eq!(reads(&fake, "t1").len(), 1);
        // A click loads the same address; the first good load puts the scroll back.
        s.pick("t1");
        assert_eq!(
            fake.view(&Slot::page("t1")).unwrap().url,
            "http://127.0.0.1:1/a"
        );
        assert_eq!(s.sleep_level("t1"), Level::Awake);
        drain(&mut s, &seen);
        s.on_event(loaded_in("t1", "http://127.0.0.1:1/a"));
        let back = fake.calls().into_iter().any(|c| {
            matches!(c, Call::Script(t, id, js) if t == "t1" && id >= OWN_SCRIPTS && js == "window.scrollTo(0, 1234)")
        });
        assert!(back, "the scroll position is put back");
        // A tab at the top gets no scroll script; its load is not a visit (it was one before).
        s.pick("t2");
        drain(&mut s, &seen);
        s.on_event(loaded_in("t2", "http://127.0.0.1:1/b"));
        assert!(!fake.calls().into_iter().any(|c| {
            matches!(c, Call::Script(t, _, js) if t == "t2" && js.starts_with("window.scrollTo"))
        }));
    }

    #[test]
    fn a_hung_scroll_read_goes_on_without_it() {
        let (mut s, fake, _seen) = sleepy();
        let t0 = Instant::now();
        s.tick(t0);
        s.tick(t0 + 30 * SEC);
        assert_eq!(reads(&fake, "t1").len(), 1);
        s.tick(t0 + 31 * SEC);
        assert!(!fake.calls().contains(&Call::Close("t1".into())));
        s.tick(t0 + 32 * SEC);
        assert!(fake.calls().contains(&Call::Close("t1".into())));
        // Its reads were not asked again meanwhile.
        assert_eq!(reads(&fake, "t1").len(), 1);
    }

    #[test]
    fn audio_downloads_keep_awake_and_pinned_tabs_never_sleep() {
        let dir = tempfile::tempdir().unwrap();
        let (s, fake, seen) = shell_with(Some(dir.path().to_path_buf()));
        let mut s = s.with_sleep(SleepConfig {
            on: true,
            suspend_after: 5 * SEC,
            discard_after: 30 * SEC,
            pinned_awake: true,
        });
        s.open("http://127.0.0.1:1/a", rect(800));
        for u in ["b", "c", "d", "e"] {
            s.new_tab(&format!("http://127.0.0.1:1/{u}"), Place::End, true);
        }
        for t in ["t1", "t2", "t3", "t4", "t5"] {
            s.on_event(loaded_in(t, "http://127.0.0.1:1/x"));
        }
        drain(&mut s, &seen);
        // t1 plays sound, t2 downloads, t3 is kept awake, t4 is pinned; t5 is in front.
        s.on_event(WebEvent::Audio {
            tab: "t1".into(),
            playing: true,
        });
        s.on_event(WebEvent::Download {
            tab: "t2".into(),
            id: 7,
            file: "big.bin".into(),
            host: "127.0.0.1".into(),
            url: "http://127.0.0.1:1/big.bin".into(),
        });
        s.toggle_keep_awake("t3");
        s.toggle_pin("t4");
        assert_eq!(s.sleep_guard("t1"), Some(fb_tabs::sleep::Guard::Audio));
        assert_eq!(s.sleep_guard("t2"), Some(fb_tabs::sleep::Guard::Download));
        assert_eq!(s.sleep_guard("t3"), Some(fb_tabs::sleep::Guard::KeepAwake));
        assert_eq!(s.sleep_guard("t4"), Some(fb_tabs::sleep::Guard::Pinned));
        assert_eq!(s.sleep_guard("t5"), Some(fb_tabs::sleep::Guard::Front));
        let t0 = Instant::now();
        for t in [0, 5, 30, 3600] {
            s.tick(t0 + t * SEC);
        }
        for t in ["t1", "t2", "t3", "t4", "t5"] {
            assert!(reads(&fake, t).is_empty(), "{t} must stay awake");
        }
        // "Sleep now" on the downloading tab does nothing either.
        s.sleep_now("t2", t0);
        assert!(reads(&fake, "t2").is_empty());
        // The sound stops and the download ends: their clocks start from then.
        s.on_event(WebEvent::Audio {
            tab: "t1".into(),
            playing: false,
        });
        s.on_event(WebEvent::DownloadProgress {
            id: 7,
            received: 1,
            total: Some(1),
            state: fb_web::DownloadState::Done,
        });
        s.tick(t0 + 3601 * SEC);
        assert!(reads(&fake, "t1").is_empty() && reads(&fake, "t2").is_empty());
        s.tick(t0 + 3606 * SEC);
        assert_eq!(reads(&fake, "t1").len(), 1);
        assert_eq!(reads(&fake, "t2").len(), 1);
        // Let go of "keep awake": it may sleep again.
        s.toggle_keep_awake("t3");
        s.tick(t0 + 3607 * SEC);
        s.tick(t0 + 3612 * SEC);
        assert_eq!(reads(&fake, "t3").len(), 1);
    }

    #[test]
    fn a_pinned_tab_sleeps_when_the_setting_says_so() {
        let (s, fake, _seen) = sleepy();
        let mut s = s.with_sleep(SleepConfig {
            on: true,
            suspend_after: 5 * SEC,
            discard_after: 30 * SEC,
            pinned_awake: false,
        });
        s.toggle_pin("t1");
        let t0 = Instant::now();
        s.tick(t0);
        s.tick(t0 + 5 * SEC);
        assert_eq!(reads(&fake, "t1").len(), 1);
    }

    #[test]
    fn the_menu_puts_a_tab_behind_to_sleep_now_and_keeps_one_awake() {
        let (mut s, fake, seen) = sleepy();
        let now = Instant::now();
        // The front tab stays.
        s.sleep_now("t3", now);
        assert!(reads(&fake, "t3").is_empty());
        // A kept-awake tab behind still sleeps when the person asks.
        s.toggle_keep_awake("t1");
        s.open_menu("t1", now);
        s.menu_pick(MenuItem::Sleep);
        answer(&mut s, &fake, &seen, "t1", "[0,40]");
        assert_eq!(s.sleep_level("t1"), Level::Discarded);
        assert!(s.kept_awake("t1"));
        // The menu's rows 4 and 5.
        assert_eq!(MenuItem::of_index(4), Some(MenuItem::Sleep));
        assert_eq!(MenuItem::of_index(5), Some(MenuItem::KeepAwake));
        // Keep awake on a suspended tab wakes it.
        let t0 = Instant::now();
        s.tick(t0);
        s.tick(t0 + 5 * SEC);
        answer(&mut s, &fake, &seen, "t2", "[0,0]");
        assert_eq!(s.sleep_level("t2"), Level::Suspended);
        s.open_menu("t2", t0);
        s.menu_pick(MenuItem::KeepAwake);
        assert!(fake.calls().contains(&Call::Resume("t2".into())));
        assert_eq!(s.sleep_level("t2"), Level::Awake);
        assert!(s.view().rows[1].keep_awake);
        // Kept awake is saved, and comes back with a restore and a reopen.
        let saved = s.session();
        assert!(saved.tabs[0].awake && saved.tabs[1].awake && !saved.tabs[2].awake);
        let (mut r, _, _) = shell();
        r.restore(&saved, None, rect(800));
        assert!(r.kept_awake("t1") && r.kept_awake("t2") && !r.kept_awake("t3"));
        s.close_tab("t2");
        assert!(s.closed().last().unwrap().tab.awake);
        s.reopen_closed();
        let back = s.active().unwrap().to_string();
        assert!(s.kept_awake(&back));
    }

    #[test]
    fn fronting_or_reloading_a_suspended_tab_wakes_it() {
        let (mut s, fake, seen) = sleepy();
        let t0 = Instant::now();
        s.tick(t0);
        s.tick(t0 + 5 * SEC);
        answer(&mut s, &fake, &seen, "t1", "[0,0]");
        answer(&mut s, &fake, &seen, "t2", "[0,0]");
        assert_eq!(s.sleep_level("t1"), Level::Suspended);
        s.pick("t1");
        assert!(fake.calls().contains(&Call::Resume("t1".into())));
        assert_eq!(s.sleep_level("t1"), Level::Awake);
        // A reload of a tab behind (the menu's) wakes it: its page loads again.
        s.on_event(WebEvent::Loading {
            tab: "t2".into(),
            url: "http://127.0.0.1:1/t2".into(),
            nav: 11,
        });
        assert_eq!(s.sleep_level("t2"), Level::Awake);
        // An answer for a tab that is now in front does not suspend it.
        s.tick(t0 + 100 * SEC);
        s.on_event(WebEvent::Suspended {
            tab: "t1".into(),
            ok: true,
        });
        assert_eq!(s.sleep_level("t1"), Level::Awake);
    }

    /// The shell's own `scrollTo` scripts in the tab.
    fn scrolls(fake: &FakeWeb, tab: &str) -> usize {
        fake.calls()
            .into_iter()
            .filter(|c| matches!(c, Call::Script(t, _, js) if t == tab && js.starts_with("window.scrollTo")))
            .count()
    }

    /// t1 and t2 at level 1, t1 read at 1234.
    fn suspended_pair() -> (Shell, FakeWeb, Seen, Instant) {
        let (mut s, fake, seen) = sleepy();
        let t0 = Instant::now();
        s.tick(t0);
        s.tick(t0 + 5 * SEC);
        answer(&mut s, &fake, &seen, "t1", "[0,1234]");
        answer(&mut s, &fake, &seen, "t2", "[0,0]");
        assert_eq!(s.sleep_level("t1"), Level::Suspended);
        (s, fake, seen, t0)
    }

    #[test]
    fn a_position_read_for_level_1_never_lands_on_another_page() {
        // Suspended, fronted (no reload), then sent elsewhere: no scroll.
        let (mut s, fake, seen, _) = suspended_pair();
        s.pick("t1");
        drain(&mut s, &seen);
        s.on_event(WebEvent::Url {
            tab: "t1".into(),
            url: "http://127.0.0.1:1/other".into(),
        });
        s.on_event(loaded_in("t1", "http://127.0.0.1:1/other"));
        s.on_event(loaded_in("t1", "http://127.0.0.1:1/a"));
        assert_eq!(scrolls(&fake, "t1"), 0);
        // At level 2, woken, then sent elsewhere before its first load ends: the other page is not scrolled, and
        // the position is gone after that load.
        let (mut s, fake, seen, t0) = suspended_pair();
        s.tick(t0 + 30 * SEC);
        assert_eq!(s.sleep_level("t1"), Level::Discarded);
        s.pick("t1");
        drain(&mut s, &seen);
        s.on_event(loaded_in("t1", "http://127.0.0.1:1/elsewhere"));
        s.on_event(loaded_in("t1", "http://127.0.0.1:1/a"));
        assert_eq!(scrolls(&fake, "t1"), 0);
    }

    #[test]
    fn a_tab_awake_since_its_last_read_goes_to_level_2_at_the_new_position() {
        // Woken from level 1, scrolled to the top, behind again: the level-2 read says [0,0] and the old 1234 is
        // not put back.
        let (mut s, fake, seen, t0) = suspended_pair();
        s.pick("t1");
        s.pick("t3");
        drain(&mut s, &seen);
        let t1 = t0 + 100 * SEC;
        s.tick(t1);
        s.tick(t1 + 30 * SEC);
        answer(&mut s, &fake, &seen, "t1", "[0,0]");
        assert_eq!(s.sleep_level("t1"), Level::Discarded);
        s.pick("t1");
        drain(&mut s, &seen);
        s.on_event(loaded_in("t1", "http://127.0.0.1:1/a"));
        assert_eq!(scrolls(&fake, "t1"), 0);
    }

    #[test]
    fn an_open_overlay_leaves_the_front_page_at_the_normal_memory_target() {
        let (mut s, fake, seen) = three();
        let now = Instant::now();
        assert!(!fake.probe("t3").unwrap().memory_low);
        assert!(fake.probe("t1").unwrap().memory_low && fake.probe("t2").unwrap().memory_low);
        cover(&mut s, now);
        drain(&mut s, &seen);
        assert!(!visible(&fake, "t3"), "the overlay hides the page");
        assert!(!fake.probe("t3").unwrap().memory_low);
        uncover(&mut s);
        // A new front tab gets the normal target and the old one goes Low.
        s.pick("t1");
        drain(&mut s, &seen);
        assert!(!fake.probe("t1").unwrap().memory_low);
        assert!(fake.probe("t3").unwrap().memory_low);
    }

    #[test]
    fn pinning_a_suspended_tab_wakes_it() {
        let (mut s, fake, _seen, _) = suspended_pair();
        s.toggle_pin("t1");
        assert!(fake.calls().contains(&Call::Resume("t1".into())));
        assert_eq!(s.sleep_level("t1"), Level::Awake);
        assert!(!fake.probe("t1").unwrap().suspended);
        assert_eq!(s.sleep_guard("t1"), Some(fb_tabs::sleep::Guard::Pinned));
    }

    #[test]
    fn a_gone_page_leaves_no_sound_or_level_behind() {
        let (mut s, _fake, seen, _) = suspended_pair();
        s.on_event(WebEvent::Audio {
            tab: "t2".into(),
            playing: true,
        });
        for t in ["t1", "t2"] {
            s.on_event(WebEvent::Gone {
                tab: t.into(),
                why: "the renderer ended".into(),
            });
        }
        assert_eq!(s.sleep_level("t1"), Level::Awake);
        assert!(!s.playing("t2"));
        // A dead page behind is not busy for ever: it may go to level 2, which frees its view.
        assert_eq!(s.sleep_guard("t2"), None);
        // A reload makes a new view that starts silent.
        s.on_event(WebEvent::Audio {
            tab: "t2".into(),
            playing: true,
        });
        s.pick("t2");
        s.go(Nav::Reload);
        drain(&mut s, &seen);
        assert!(!s.playing("t2"));
    }

    #[test]
    fn a_guard_during_the_read_lets_level_1_be_asked_again() {
        let (mut s, fake, seen) = sleepy();
        let t0 = Instant::now();
        s.tick(t0);
        s.tick(t0 + 5 * SEC);
        s.on_event(WebEvent::Audio {
            tab: "t1".into(),
            playing: true,
        });
        answer(&mut s, &fake, &seen, "t1", "[0,10]");
        assert_eq!(count(&fake, &Call::Suspend("t1".into())), 0);
        s.tick(t0 + 6 * SEC);
        s.on_event(WebEvent::Audio {
            tab: "t1".into(),
            playing: false,
        });
        s.tick(t0 + 7 * SEC);
        s.tick(t0 + 12 * SEC);
        answer(&mut s, &fake, &seen, "t1", "[0,10]");
        assert_eq!(count(&fake, &Call::Suspend("t1".into())), 1);
        assert_eq!(s.sleep_level("t1"), Level::Suspended);
    }

    #[test]
    fn a_page_that_begins_to_load_during_the_read_keeps_its_navigation() {
        let (mut s, fake, seen) = sleepy();
        let t0 = Instant::now();
        s.tick(t0);
        s.tick(t0 + 30 * SEC);
        s.on_event(WebEvent::Loading {
            tab: "t1".into(),
            url: "http://127.0.0.1:1/next".into(),
            nav: 12,
        });
        answer(&mut s, &fake, &seen, "t1", "[0,10]");
        assert!(!fake.calls().contains(&Call::Close("t1".into())));
        assert_eq!(s.sleep_level("t1"), Level::Awake);
    }

    #[test]
    fn sleep_now_during_a_level_1_read_closes_the_view() {
        let (mut s, fake, seen) = sleepy();
        let t0 = Instant::now();
        s.tick(t0);
        s.tick(t0 + 5 * SEC);
        assert_eq!(reads(&fake, "t1").len(), 1);
        s.sleep_now("t1", t0 + 5 * SEC);
        answer(&mut s, &fake, &seen, "t1", "[0,10]");
        assert_eq!(s.sleep_level("t1"), Level::Discarded);
        // Sleep now on a suspended tab closes it without waking it to read.
        answer(&mut s, &fake, &seen, "t2", "[0,0]");
        assert_eq!(s.sleep_level("t2"), Level::Suspended);
        s.sleep_now("t2", t0 + 6 * SEC);
        assert_eq!(s.sleep_level("t2"), Level::Discarded);
        assert_eq!(reads(&fake, "t2").len(), 1);
    }

    #[test]
    fn the_menu_offers_sleep_now_only_where_it_acts() {
        let dir = tempfile::tempdir().unwrap();
        let (mut s, _fake, seen) = shell_with(Some(dir.path().to_path_buf()));
        s.open("http://127.0.0.1:1/a", rect(800));
        s.new_tab("http://127.0.0.1:1/b", Place::End, true);
        s.new_tab("http://127.0.0.1:1/c", Place::End, true);
        drain(&mut s, &seen);
        // Still loading: nothing to put to sleep yet.
        assert!(!s.view().rows[0].can_sleep);
        for t in ["t1", "t2", "t3"] {
            s.on_event(loaded_in(t, "http://127.0.0.1:1/x"));
        }
        s.on_event(WebEvent::Download {
            tab: "t2".into(),
            id: 7,
            file: "big.bin".into(),
            host: "127.0.0.1".into(),
            url: "http://127.0.0.1:1/big.bin".into(),
        });
        let rows = s.view().rows;
        assert!(rows[0].can_sleep);
        assert!(!rows[1].can_sleep, "a download under way");
        assert!(!rows[2].can_sleep, "the front tab");
    }

    #[test]
    fn a_page_woken_by_a_call_or_an_old_answer_is_awake() {
        let (mut s, fake, seen, _) = suspended_pair();
        // A call into the page (a script, a find) woke it: the engine says so.
        s.on_event(WebEvent::Resumed { tab: "t1".into() });
        assert_eq!(s.sleep_level("t1"), Level::Awake);
        // An answer that comes after the tab was fronted and left again does not mark it.
        s.pick("t2");
        s.pick("t3");
        drain(&mut s, &seen);
        s.on_event(WebEvent::Suspended {
            tab: "t2".into(),
            ok: true,
        });
        assert_eq!(s.sleep_level("t2"), Level::Awake);
        assert!(!fake.probe("t2").unwrap().suspended);
    }

    #[test]
    fn closing_a_sleeping_tab_forgets_it_and_off_means_never() {
        let (mut s, fake, seen) = sleepy();
        let t0 = Instant::now();
        s.tick(t0);
        s.tick(t0 + 5 * SEC);
        answer(&mut s, &fake, &seen, "t1", "[0,0]");
        s.close_tab("t1");
        assert_eq!(s.sleep_level("t1"), Level::Awake);
        let (s2, fake2, _) = sleepy();
        let mut s2 = s2.with_sleep(SleepConfig {
            on: false,
            ..SleepConfig::default()
        });
        s2.tick(t0);
        s2.tick(t0 + 7200 * SEC);
        assert!(reads(&fake2, "t1").is_empty());
    }

    #[test]
    fn a_scroll_answer_is_two_numbers_not_both_zero() {
        assert_eq!(scroll_of("[0,1234]"), Some((0.0, 1234.0)));
        assert_eq!(scroll_of("[12.5,3]"), Some((12.5, 3.0)));
        assert_eq!(scroll_of("[0,0]"), None);
        assert_eq!(scroll_of("null"), None);
        assert_eq!(scroll_of("[\"a\",1]"), None);
        assert_eq!(scroll_of("not json"), None);
    }

    // ---- the internal pages as tabs (Max, 2026-12-12; PR 16 made them pages of the tab before) ----

    const PAGES: [InternalPage; 6] = [
        InternalPage::History,
        InternalPage::Downloads,
        InternalPage::Shield,
        InternalPage::Extensions,
        InternalPage::Settings,
        InternalPage::Setup,
    ];

    /// Round H4: the setup page is a page tab: opening it twice is one tab, its flag shows in the view, and its end
    /// (Start browsing, Skip) closes the tab and goes back to the tab before.
    #[test]
    fn the_setup_page_opens_once_as_a_tab_and_its_end_goes_back() {
        let (mut s, _fake, seen) = with_page(InternalPage::Setup);
        let before = s.tabs().len();
        assert!(s.view().setup_open);
        assert!(!s.view().settings_open);
        let tab = s.app_tab(AppPage::Setup).unwrap().to_string();
        assert_eq!(s.active(), Some(tab.as_str()));
        // Again: no second tab.
        assert_eq!(s.open_setup(), vec![UiAct::FocusSetup]);
        assert_eq!(s.tabs().len(), before);
        drain(&mut s, &seen);
        let _ = s.close_setup();
        assert!(s.app_tab(AppPage::Setup).is_none());
        assert!(!s.view().setup_open);
        assert_eq!(s.tabs().len(), before - 1);
        assert_eq!(s.app_page_of(s.active().unwrap()), None);
    }

    /// A shell with one tab at a page, then the internal page `page` in its tab, in front.
    fn with_page(page: InternalPage) -> (Shell, FakeWeb, Seen) {
        let (mut s, fake, seen) = shell();
        s.open("https://a.example/", rect(800));
        drain(&mut s, &seen);
        s.on_event(WebEvent::Url {
            tab: "t1".into(),
            url: "https://a.example/".into(),
        });
        s.on_event(loaded("https://a.example/"));
        assert_eq!(s.open_page(page), vec![page.focus()]);
        drain(&mut s, &seen);
        assert_eq!(s.internal_page(), Some(page));
        assert_eq!(s.app_page_of(s.active().unwrap()), Some(AppPage::of(page)));
        (s, fake, seen)
    }

    /// The address the view of the tab in front was opened at.
    fn front_view_url(s: &Shell, fake: &FakeWeb) -> String {
        fake.view(&Slot::page(s.active().unwrap()))
            .map(|v| v.url)
            .unwrap_or_default()
    }

    #[test]
    fn a_page_tab_names_itself_in_the_field_with_no_back() {
        for page in PAGES {
            let (s, _, _) = with_page(page);
            let v = s.view();
            assert_eq!(v.address, page.label(), "{page:?}");
            assert_eq!(v.window_title, page.label());
            assert!(!v.can_back, "{page:?}: the page tab has no history");
            assert_eq!(v.security, Security::None);
            assert!(!v.can_star);
        }
    }

    #[test]
    fn an_address_typed_on_a_page_tab_opens_in_its_place() {
        for page in PAGES {
            let (mut s, fake, seen) = with_page(page);
            assert!(s.submit_address("b.example"));
            drain(&mut s, &seen);
            assert_eq!(s.internal_page(), None, "{page:?}");
            assert_eq!(s.app_tab(AppPage::of(page)), None);
            assert_eq!(front_view_url(&s, &fake), "https://b.example/");
            assert_eq!(s.view().address, "https://b.example/");
            assert_eq!(s.focus_in_front(), UiAct::FocusPage);
            assert_eq!(s.tabs().len(), 2, "{page:?}: t1 and the new web tab");
        }
    }

    #[test]
    fn the_centered_bar_on_a_page_tab_opens_in_its_place() {
        for page in PAGES {
            let (mut s, fake, seen) = with_page(page);
            assert_eq!(s.open_omni(), vec![UiAct::FocusOmni]);
            drain(&mut s, &seen);
            assert_eq!(s.phase(), Phase::Live, "{page:?}: no still of a page tab");
            let acts = s.submit_omni("b.example", false);
            drain(&mut s, &seen);
            assert_eq!(s.internal_page(), None, "{page:?}");
            assert_eq!(
                acts,
                vec![UiAct::FocusPage],
                "{page:?}: the page takes the keys"
            );
            assert_eq!(front_view_url(&s, &fake), "https://b.example/");
        }
    }

    #[test]
    fn the_centered_bar_closed_on_a_page_tab_hands_the_keys_to_the_page() {
        for page in PAGES {
            let (mut s, _, seen) = with_page(page);
            s.open_omni();
            drain(&mut s, &seen);
            assert_eq!(s.close_omni(false), vec![page.focus()], "{page:?}");
            assert_eq!(s.internal_page(), Some(page));
        }
    }

    #[test]
    fn enter_on_the_pages_own_name_keeps_it() {
        let (mut s, fake, seen) = with_page(InternalPage::Extensions);
        let before = fake.calls().len();
        assert!(s.submit_address("Extensions"));
        drain(&mut s, &seen);
        assert_eq!(s.internal_page(), Some(InternalPage::Extensions));
        assert!(
            !fake.calls()[before..]
                .iter()
                .any(|c| matches!(c, Call::Navigate(..) | Call::Open { .. }))
        );
        assert_eq!(s.focus_in_front(), UiAct::FocusExtensions);
    }

    #[test]
    fn back_forward_and_reload_on_a_page_tab_do_nothing() {
        for page in PAGES {
            let (mut s, fake, seen) = with_page(page);
            let before = fake.calls().len();
            assert!(s.go(Nav::Back).is_empty());
            assert!(s.go(Nav::Forward).is_empty());
            assert!(s.go(Nav::Reload).is_empty());
            s.on_key(&Key::new(vk::F5, false, false, false), false);
            drain(&mut s, &seen);
            assert!(
                !fake.calls()[before..]
                    .iter()
                    .any(|c| matches!(c, Call::Go(..))),
                "{page:?}"
            );
            assert_eq!(s.internal_page(), Some(page));
        }
    }

    #[test]
    fn another_tab_hides_the_page_and_its_tab_shows_it_again() {
        for page in PAGES {
            let (mut s, _, seen) = with_page(page);
            let tab = s.active().unwrap().to_string();
            assert_eq!(s.new_blank_tab(), vec![UiAct::FocusAddress]);
            drain(&mut s, &seen);
            assert_eq!(s.internal_page(), None, "{page:?}: Ctrl+T");
            s.pick("t1");
            drain(&mut s, &seen);
            assert_eq!(s.internal_page(), None, "{page:?}: the web tab");
            assert_eq!(s.pick(&tab), vec![page.focus()]);
            assert_eq!(s.internal_page(), Some(page), "{page:?}: its own tab");
        }
    }

    /// Review of PR 16, 5: typing the page's own name (any case) is a search, as anywhere else; only Enter on the
    /// untouched name keeps the page.
    #[test]
    fn the_page_commands_on_a_page_tab_reach_no_view() {
        for page in PAGES {
            let (mut s, fake, seen) = with_page(page);
            let id = s.active().unwrap().to_string();
            // The find bar opened on the web tab stays up on the page tab, and does nothing there.
            let web_tab = s.tabs.ids()[0].clone();
            s.pick(&web_tab);
            s.open_find();
            s.pick(&id);
            let before = fake.calls().len();
            assert!(s.open_find().is_empty(), "{page:?}: no find on a page");
            s.find_typed("needle");
            s.find_step(true);
            s.close_find();
            assert_eq!(s.toggle_star(), None, "{page:?}: no star for a page tab");
            for item in [
                MenuItem::Reload,
                MenuItem::Sleep,
                MenuItem::KeepAwake,
                MenuItem::Pin,
            ] {
                s.open_menu(&id, Instant::now());
                s.menu_pick(item);
            }
            s.place(rect(700));
            s.tick(Instant::now() + Duration::from_secs(3600));
            s.focus_page();
            drain(&mut s, &seen);
            let named: Vec<Call> = fake.calls()[before..]
                .iter()
                .filter(|c| format!("{c:?}").contains(&format!("\"{id}\"")))
                .cloned()
                .collect();
            assert!(
                named.is_empty(),
                "{page:?}: web calls for the page tab: {named:?}"
            );
            assert_eq!(s.internal_page(), Some(page), "{page:?}: the page stays");
        }
    }

    #[test]
    fn a_typed_name_of_the_page_is_a_search() {
        for page in PAGES {
            for typed in [page.label().to_lowercase(), page.label().to_string()] {
                let (mut s, fake, seen) = with_page(page);
                s.address_typed(&typed);
                assert!(s.submit_address(&typed));
                drain(&mut s, &seen);
                assert_eq!(s.internal_page(), None, "{page:?} {typed}");
                let url = front_view_url(&s, &fake);
                assert!(
                    url.contains(&typed.to_lowercase()) || url.contains(&typed),
                    "{page:?}: a search for {typed}: {url}"
                );
            }
        }
        // Typed, then Escape: the field shows the name again, untouched.
        let (mut s, _, seen) = with_page(InternalPage::History);
        s.address_typed("hist");
        s.address_reset();
        assert!(s.submit_address("History"));
        drain(&mut s, &seen);
        assert_eq!(s.internal_page(), Some(InternalPage::History));
    }

    #[test]
    fn the_popup_log_names_why_a_popup_closed() {
        let (mut s, _, seen) = installed_shell(true);
        s.open("http://127.0.0.1:1/page", rect(800));
        drain(&mut s, &seen);
        let anchor = PhysRect {
            x: 700,
            y: 5,
            w: 26,
            h: 26,
        };
        assert!(s.ext_action(0, anchor).is_empty());
        drain(&mut s, &seen);
        s.toggle_history();
        drain(&mut s, &seen);
        let log = s.popup_log();
        assert!(log[0].starts_with("open chrome-extension://"), "{log:?}");
        // The history tab came to the front (2026-12-12: the pages are tabs).
        assert_eq!(log[1], "close: another tab in front");
    }

    /// Max's path (PR 16): the pointer rests on the button (its tooltip shows in its own window since PR 23, the page
    /// stays live), then the click opens the popup, which stays.
    #[test]
    fn a_click_after_the_tooltip_opens_the_popup_and_it_stays() {
        let (mut s, _, seen) = installed_shell(true);
        s.open("http://127.0.0.1:1/page", rect(800));
        drain(&mut s, &seen);
        assert_eq!(s.phase(), Phase::Live);
        let anchor = PhysRect {
            x: 700,
            y: 5,
            w: 26,
            h: 26,
        };
        assert!(s.ext_action(0, anchor).is_empty());
        drain(&mut s, &seen);
        assert!(s.ext_popup_open(), "{:?}", s.popup_log());
        assert_eq!(s.popup_log().len(), 1, "{:?}", s.popup_log());
    }
}
