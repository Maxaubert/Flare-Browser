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
mod tests;
