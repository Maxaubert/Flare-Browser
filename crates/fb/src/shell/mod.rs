//! The app's logic, with no Slint and no COM: the page tabs (one engine view per tab), the address bar,
//! the keys, the tab menu over the page and the extension probe. It holds the engine behind [`WebBackend`]
//! (build rule 13), takes the engine's events in and keeps what the window shows; the glue in `main.rs`
//! reads it back ([`Shell::view`]) after each call. Unit tests drive it with the fake backend.
//!
//! - Tabs: [`fb_tabs::model::TabModel`] keeps the order, the pinned group and the used list. Each tab has
//!   its own view; only the tab in front is visible, and only it follows the page area (a tab brought to the
//!   front is placed first). Closing the last tab opens a fresh one, so the window always has a page.
//! - Page tabs (Max, 2026-12-12): Settings, History, Bookmarks and Downloads open as tabs of their own, one per page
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
use fb_tabs::model::{Ids, TabModel};
use fb_tabs::restore::{
    ClosedTab, ICON_MAX, SavedTab, SavedTint, SavedWindow, Session, URL_MAX, clean_title,
    push_closed,
};
use fb_tabs::sidebar::{ROW_PITCH, SidebarMode, row_lanes, row_span};
use fb_tabs::sleep::{Level, SleepConfig, Sleeper, Step, TabFacts};
use fb_tabs::split::Node;
use fb_tabs::tab_drag::{Axis, Release, TabDrag};
use fb_tabs::tabs::Place;
use fb_web::backend::PageBridger;
use fb_web::url::{
    CAPTURE_LATE_MS, CAPTURE_TIMEOUT_MS, COVER_TIMEOUT_MS, Phase, PhysRect, WebShow,
    address_or_search, normalize_url, site_of, step, typed_address,
};
use fb_web::{
    DownloadControl, FindAsk, FindMatches, LoadedExtension, Nav, Slot, WebBackend, WebEvent,
};
use fb_win::diag;
use fb_win::private::is_private;

use crate::downloads::{DOWNLOADS_TOKEN, Downloads, Mark};
use crate::extensions::{DialogView, EngineOp, ExtDone, ExtJob, Extensions, Settle};
use crate::library::{
    BookmarkAct, BookmarkRow, HistoryPage, Library, Picked, StoreOp, TabHit, match_tabs, now_ms,
};
use crate::permissions::{Choice, DrawerView, PERMISSIONS_TOKEN, Permissions, Setting, SiteItem};
use crate::shield::{AdblockOp, Shield, ShieldView};

mod agent;
mod air;
mod chat;
mod drag;
mod events;
mod ext;
mod glance;
mod hold;
mod keys;
mod local;
mod media;
mod nav;
mod ntp;
mod omni;
mod perms;
mod pick;
mod pics;
mod popup;
mod private;
mod quick;
mod records;
mod rooms;
mod shield;
mod site;
mod sleep;
mod spare;
mod split;
mod start;
mod switch;
mod tiles;
mod win;
mod windows;
mod zoom;

use air::Airspace;
pub use drag::{DestFrame, DragShown, Landing, Over};
pub use ext::{EXT_TIMEOUT, EXT_TIMEOUT_ERROR, ExtPlan, ExtState, extension_url};
pub use glance::GlanceShown;
use keys::page_vk;
pub use media::{MediaAct, NowPlaying};
#[cfg(test)]
use nav::icon_site_matches;
pub use nav::{from_records, recordable, restorable, savable, tab_title};
use nav::{saved_icon_ok, saved_title, usable_tabs, without_fragment};
#[cfg(test)]
use ntp::{NTP_LOAD_MS, NTP_READY_MS, NTP_RETRY_MS};
pub use omni::Omni;
#[cfg(test)]
use popup::POPUP_GAP;
#[cfg(test)]
use popup::{MIN_POPUP_ZOOM, POPUP_SETTLE, POPUP_SIZED_WAIT, POPUP_WAIT};
pub use popup::{POPUP_H, POPUP_W, PopupFit, popup_place, popup_rect, waiting_box};
pub use records::FindBar;
pub use site::{ClearForm, ClearState, OWED_KEY, SITE_IDS};
use site::{SitePanel, SiteStep};
use sleep::ScrollRead;
#[cfg(test)]
use sleep::{SCROLL_READ, scroll_of};
pub use split::SplitShown;
pub use zoom::Said;

use win::WinState;
pub use win::{MAIN_WINDOW, WinId};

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
/// The quick bar's reads of the page's colour under it (`quick_tone.rs`) have ids from here up to [`PICK_IDS`]:
/// their answers go to the bar only ([`Shell::take_tone`]), never to the e2e's answers.
pub const TONE_IDS: u64 = 1 << 52;
/// What the quick bar asks the page for its attachments (`quick_attach.rs`) has ids from here up to [`HELPER_IDS`]
/// ([`Shell::take_pick`]).
pub const PICK_IDS: u64 = 1 << 54;
/// What the browsing helper is told of a page in a private window.
pub const PRIVATE_PAGE: &str =
    "The front window is private. Its pages are not shared with AI tools.";
/// The longest text the quick message bar sends (characters; the rest is cut).
pub const QUICK_TEXT_MAX: usize = 20_000;
/// What the window is to do now, beyond showing [`Shell::view`]. Each says who takes the keys.
#[allow(clippy::enum_variant_names)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UiAct {
    /// The address field takes the keys, its text selected (a new tab, a click on it).
    FocusAddress,
    /// The address field takes the keys if it does not have them, and keeps what is typed (an untouched new tab
    /// whose page came up).
    HoldAddress,
    /// The centered address bar opens and takes the keys, the page's address selected (Ctrl+L, PR 13).
    FocusOmni,
    /// Ctrl+L with the centered bar open: the keys come back to its field and its text is selected again; the
    /// text typed and the list stay.
    SelectOmni,
    /// The page in front takes the keys.
    FocusPage,
    /// The tab in front changed by itself, not by the person: its page (or the address field of a blank one) takes the
    /// keys, but not in a window behind, nor from a field or terminal that has them.
    KeysIfFree,
    /// The history page's search field takes the keys.
    FocusHistory,
    /// The bookmarks page takes the keys.
    FocusBookmarks,
    /// The find bar's field takes the keys, its text selected.
    FocusFind,
    /// The downloads list takes the keys (Escape closes it).
    FocusDownloads,
    /// The shield page takes the keys (Escape closes it).
    FocusShield,
    /// The shield page scrolls to "Clear browsing data".
    ShowClear,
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
    /// The card with a tile's icons shows, its field with the keys.
    FocusIcons,
    /// The quick message bar opens (Ctrl+Space) and takes the keys, its field empty.
    FocusQuick,
    /// Ctrl+Space with the quick message bar open: it closes (the key toggles it), as by Escape.
    CloseQuick,
    /// Ctrl+Shift+N: a private window opens.
    NewPrivateWindow,
    /// To the AI tool that needs the person (Ctrl+Shift+A).
    AgentJump,
    /// The window's last tab was closed while other windows are open: it closes ([`Shell::close_window`]).
    CloseWindow,
    /// A link goes to the clipboard (the tab menu, a tile's menu).
    CopyText(String),
    /// The tab goes to a window of its own (the tab menu, or `dragged` outside the window).
    TearOff { tab: String, dragged: bool },
    /// A tab let go over another window goes there.
    MoveAcross {
        tab: String,
        dest: WinId,
        landing: Landing,
    },
    /// Enter in the quick message bar: the text goes to the AI session in the terminal panel, which stays closed
    /// (`quick_glue.rs`).
    QuickSend(String),
    /// Escape ends the link popup: its close animation plays, then [`Shell::close_glance`].
    LeaveGlance,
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
    /// A new tab at the person's address, untouched (`start.rs`).
    pub untouched: bool,
    /// It was opened as one and has not been sent anywhere since: its first load is no visit.
    pub start_load: bool,
    /// When that first load ended.
    pub start_done: Option<Instant>,
    /// It still is a new tab to the person: its row says so, whatever the page's own title (issue 129).
    pub new_tab: bool,
    /// Where the tab was while it was a new tab: the site may have moved it on from the person's address (a sign-in).
    pub start_home: String,
    /// The colour the site gave the tab's row, as the window last worked it out (saved in the tab's session entry).
    pub tint: Option<SavedTint>,
    /// Pop-ups the page opened as tabs.
    pub opened: u32,
    /// It is a window its opener page asked for, with a link to that page: `window.close()` closes its tab.
    pub window: bool,
    /// Where that window is to go, until its first page comes (`url` is blank so long).
    pub asked_url: String,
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
    /// Where the navigation that began last goes (`url` and `committed` change only once it commits).
    pub heading: String,
    /// The site was forgotten and its page loads again: what it does by itself is no visit.
    pub quiet: Option<site::Quiet>,
    /// Its site's data went while it was on its way to another one: its page loads again if it stays.
    pub late_reload: Option<site::LateReload>,
    /// The errors of its page, one this PC serves itself, and the wait for the server of such a page (`local.rs`).
    pub issues: crate::local_page::Issues,
    pub wait: Option<crate::local_page::Wait>,
    /// The local address the person or the app sent it to: the only one it waits for.
    pub own: crate::local_page::Own,
}

impl PageState {
    /// The address to open again for this tab: a page's window that shows nothing yet has the one it was asked for.
    fn address(&self) -> &str {
        if self.committed.is_empty() && !self.asked_url.is_empty() {
            &self.asked_url
        } else {
            &self.url
        }
    }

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
        } else if self.window {
            self.url = START_PAGE.to_string();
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

/// How many shows and hides of the tabs' views the log keeps.
const SHOWN_LOG: usize = 64;
/// How many stills' times the e2e can read.
const STILL_TIMES_KEPT: usize = 16;

/// How many hides of the front view behind its still the log keeps.
const HIDE_LOG: usize = 16;
/// How long the bubble for an extension just added stays (PR 14).
pub const BUBBLE_TIME: Duration = Duration::from_secs(5);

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
    Bookmarks,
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
            InternalPage::Bookmarks => "Bookmarks",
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
            InternalPage::Bookmarks => UiAct::FocusBookmarks,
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
    Bookmarks,
}

impl AppPage {
    /// The tab that shows the internal page `page`.
    pub fn of(page: InternalPage) -> Self {
        match page {
            InternalPage::History => AppPage::History,
            InternalPage::Bookmarks => AppPage::Bookmarks,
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
            AppPage::Bookmarks => "Bookmarks",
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
            AppPage::Bookmarks => "fb:bookmarks",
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
            AppPage::Bookmarks,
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
            AppPage::Bookmarks => 5,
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
    /// It is a tile; it is away from its home; a tab that is none can become one (docs/tiles.md).
    pub tile: bool,
    pub tile_away: bool,
    pub can_tile: bool,
    pub loading: bool,
    /// The carry's offset of this row along the sidebar (logical pixels).
    pub offset: f32,
    /// How deep it sleeps ([`Level::number`]).
    pub sleep: i32,
    /// The person keeps it awake.
    pub keep_awake: bool,
    /// The tab menu's "Sleep now" can act on it: a tab behind with a view, not loading or held, and no download under
    /// way.
    pub can_sleep: bool,
    /// The browser's own page the tab shows (a page tab), for its icon; None for a web tab.
    pub app_page: Option<AppPage>,
    /// It is a new tab with one of the browser's own icons ([`StartIcon::number`]); 0 for any other tab.
    pub start_icon: i32,
    /// The page's address and the ads blocked in it, for the row's hover card (pick 9.8A).
    pub url: String,
    pub blocked: u32,
    /// Its place in a split's group of rows: 0 in none, 1 the first, 2 between, 3 the last.
    pub group: i32,
    /// The group is the one shown (the tab in front is one of its panes).
    pub group_front: bool,
    /// The tab menu's "Split with current tab" can act on it, and "Remove from split" / "Separate all".
    pub can_split: bool,
    pub in_split: bool,
    /// The tab menu's "Duplicate tab" and "Mute tab" can act on it (a web tab), "Copy link" (a web address).
    pub web_tab: bool,
    pub has_link: bool,
    /// The person silenced it.
    pub muted: bool,
}

/// What the window shows, read after each call.
/// An address field icon's menu, or the site card: its rows' words and marks (`head` and `note` rows are not picked).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SiteMenu {
    pub items: Vec<String>,
    pub glyphs: Vec<&'static str>,
    /// The site card's width.
    pub wide: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ShellView {
    /// The window is a private one.
    pub private: bool,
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
    pub bookmarks_open: bool,
    /// The downloads button's mark.
    pub downloads_mark: Mark,
    /// The permission drawer (16A): the question of the tab in front.
    pub perm_drawer: DrawerView,
    /// The zoom chip's percent; None: the page is at the default zoom.
    pub zoom: Option<u16>,
    /// How many errors the local page has, as the address field says it ("": none, no button).
    pub issues: String,
    /// The permission icons in the address field, and the open icon's menu.
    pub site_perms: Vec<SiteItem>,
    pub site_menu: Option<SiteMenu>,
    pub clear: ClearForm,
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
    /// The panes of the split shown now (None: the tab in front is shown alone).
    pub split: Option<SplitShown>,
    /// The link popup, once the page under it is covered.
    pub glance: Option<GlanceShown>,
    /// The now playing card of the sidebar.
    pub now_playing: Option<NowPlaying>,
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
    /// Inline autofill: the text typed and the text the field should hold (the typed text and the rest of an
    /// address, selected), for the toolbar field and the centered bar alike.
    pub autofill: Option<(String, String)>,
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
    /// Each of its rows' icon, by name.
    pub bookmark_menu_glyphs: Vec<&'static str>,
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
    /// Shows the tab beside the one in front (split view).
    Split,
    /// The tab leaves its split.
    Unsplit,
    /// The split ends; its tabs stay.
    SeparateAll,
    /// The tab goes to a window of its own.
    NewWindow,
    /// A second tab at the same address, right after this one, in front.
    Duplicate,
    /// The tab's address goes to the clipboard.
    CopyLink,
    /// Silences the tab, or gives it its sound back.
    Mute,
    /// A new private window, as Ctrl+Shift+N.
    PrivateWindow,
    /// The list of the window's other rooms opens: the tab goes to the one picked.
    ToRoom,
    /// The tab becomes a tile, its page the home; or a tile is a normal tab again.
    Tile,
    /// The tile goes to its home, takes the page it is at as its home, or gets a typed one.
    GoHome,
    HomeHere,
    HomeEdit,
    /// The card with the icons a tile can have.
    IconEdit,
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
            6 => Some(MenuItem::Split),
            7 => Some(MenuItem::Unsplit),
            8 => Some(MenuItem::SeparateAll),
            9 => Some(MenuItem::NewWindow),
            10 => Some(MenuItem::Duplicate),
            11 => Some(MenuItem::CopyLink),
            12 => Some(MenuItem::Mute),
            13 => Some(MenuItem::PrivateWindow),
            14 => Some(MenuItem::ToRoom),
            15 => Some(MenuItem::Tile),
            16 => Some(MenuItem::GoHome),
            17 => Some(MenuItem::HomeHere),
            18 => Some(MenuItem::HomeEdit),
            19 => Some(MenuItem::IconEdit),
            _ => None,
        }
    }
}

pub struct Shell {
    /// The window the calls act on ([`Shell::select`]).
    win: WinState,
    win_id: WinId,
    /// The other windows' state (none until a second window can be opened).
    parked: BTreeMap<WinId, WinState>,
    web: Box<dyn WebBackend>,
    /// Pictures of the tabs for the Ctrl+Tab switcher (pick 9.15).
    thumbs: crate::thumbs::Thumbs,
    /// Front pages asked whether they show a video: the script's id to the tab and when.
    video_asks: BTreeMap<u64, (String, Instant)>,
    /// The tabs whose page showed one at the last answer.
    videos: BTreeSet<String>,
    /// The downloads and their list.
    downloads: Downloads,
    /// Site permission questions, answers and grants (look pick 16A).
    perms: Permissions,
    /// The question the drawer showed last and since when (an answer is taken only after `perm_guard`, so a click
    /// aimed at the page below cannot answer it).
    perm_shown: std::cell::Cell<Option<(u64, Instant)>>,
    perm_guard: Duration,
    /// The number of the last find started: an answer for an older one is dropped.
    find_seq: u64,
    pages: BTreeMap<String, PageState>,
    /// Where each tab's view was last placed.
    placed: BTreeMap<String, PhysRect>,
    /// The last [`PageState::doc_gen`] handed out.
    doc_seq: u64,
    /// Sites whose server certificate the engine refused in this run.
    cert_errors: BTreeSet<String>,
    /// The same of the private windows, and the zoom of their pages: tab to site and percent. Neither outlives the last
    /// one.
    private_cert_errors: BTreeSet<String>,
    private_zoom: Rc<std::cell::RefCell<BTreeMap<String, (String, u16)>>>,
    ext: Option<ExtPlan>,
    ext_state: ExtState,
    /// The tab the extension probe runs in (the first tab).
    ext_tab: Option<String>,
    /// The probe tab's address while it waits on `about:blank` for the extension.
    held_url: Option<String>,
    /// When the engine was asked to add the extension (for the time-out).
    asked_at: Option<Instant>,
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
    /// The ad blocker and the shield page.
    shield: Shield,
    /// The engine was handed the ad blocker's requests (`take_requests`; not under `--no-request-filter`).
    filtering: bool,
    /// The installed extensions, their page and their buttons.
    exts: Extensions,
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
    /// No window shows yet (`standby.rs`): the first tab stays on `about:blank` until one does.
    standby: bool,
    /// Tab sleeping: the idle clocks.
    sleeper: Sleeper,
    /// Tabs the engine says are suspended (level 1).
    suspended: BTreeSet<String>,
    /// Tabs the person keeps awake (the tab menu).
    keep_awake: BTreeSet<String>,
    /// Tabs whose page plays sound.
    audio: BTreeSet<String>,
    /// What plays, the questions to pages about it, their count in the run, the order tabs began to play in, whether a
    /// video really floats, and the tab whose video would have (`media.rs`).
    media: BTreeMap<String, media::Media>,
    media_asks: BTreeMap<u64, media::MediaAsk>,
    /// The pages asked for the pictures of the chat's cards, and what they gave (`pics.rs`).
    pic_asks: BTreeMap<u64, pics::PicAsk>,
    pics: Vec<pics::Found>,
    /// The app's world in a page: its document and the world's context.
    media_worlds: BTreeMap<String, (u64, i64)>,
    media_count: u64,
    media_order: u64,
    float_real: bool,
    float_wanted: Option<String>,
    /// Tabs the person silenced (the tab menu), for this run.
    muted: BTreeSet<String>,
    /// The counter every window's tab ids come from.
    ids: Ids,
    /// The last window number handed out.
    last_win: u32,
    /// The window used last (it takes a second start's address, and is saved first).
    front: WinId,
    /// The normal window used last ([`Shell::normal_window`]).
    front_normal: WinId,
    /// The window whose address field the suggestions belong to, and whose page asked the extensions' dialog.
    lib_win: WinId,
    dialog_win: WinId,
    /// The window each download under way started in (its toast shows there).
    download_wins: BTreeMap<u64, (WinId, bool)>,
    /// Saved windows not restored yet, with the window made for each: the session keeps them until they are back.
    unopened: Vec<(Option<WinId>, SavedWindow)>,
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
    /// The answers for the quick bar's attachments, and the last call's number (`pick.rs`).
    pick_done: Vec<(u64, Result<String, String>)>,
    pick_seq: u64,
    /// The last shows and hides of the tabs' views (see [Shell::shown_log]), and their count in the run.
    shown_log: Vec<(u64, String, bool)>,
    shown_seq: u64,
    /// The last hides of the front view behind its still (see [Shell::hide_log]).
    hide_log: Vec<(u64, &'static str)>,
    /// The store pages whose bridge has spoken: the tab and the bridge's world there (PR 14).
    store_tabs: BTreeMap<String, i64>,
    /// The last opens and closes of the toolbar popup, each with its reason (see [Shell::popup_log]).
    popup_log: Vec<String>,
    /// Tabs a page opened (`window.open`): a blank one of them is live, its opener writes into it, so it never shows
    /// the new tab page.
    page_opened: BTreeSet<String>,
    /// The page's request for a window that is being answered now (`WebEvent::NewTab`'s `ask`).
    window_ask: Option<u64>,
    /// The tab each page opened behind it last: the next one goes after it, in the order of the clicks.
    last_behind: BTreeMap<String, String>,
    /// The tabs an agent works in: their pages go on while hidden, and never sleep (`agent.rs`).
    working: BTreeSet<String>,
    /// The agents' last input to each page, and the tabs that opened of it.
    agent_inputs: BTreeMap<String, agent::AgentInput>,
    agent_opened: Vec<(crate::agent_work::Who, String, String)>,
    /// A tab a page opens is being made: its view is not hidden at birth.
    opening_by_page: bool,
    /// What a new blank tab opens.
    start_page: crate::start_page::StartPage,
    /// The tab being made is a new one at that address.
    opening_start: bool,
    /// A blank view is made ahead for that address (`spare.rs`); off only for tests.
    blank_ahead: bool,
    /// A spare new tab page failed: none is made before this.
    spare_off: Option<Instant>,
    /// When a spare last went out of date, and how long the next one waits (`spare.rs`).
    spare_stale: Option<(Instant, u64)>,
    /// Each site's zoom, shared with the engine's zoom rule (`zoom.rs`).
    zoom: Rc<std::cell::RefCell<crate::site_zoom::SiteZoom>>,
    zoom_unsaved: bool,
    /// What the person just did, for a window whose bars are hidden, and the window it is said in.
    said: Option<(WinId, Said)>,
    /// Pages that take their zoom when they next show.
    zoom_late: BTreeSet<String>,
    /// Pages the engine itself zoomed since the app last gave them a zoom.
    wheeled: BTreeSet<String>,
    /// Ctrl+0 is the app's (the page's key hook reads it, with no borrow).
    zoom_key: Rc<std::cell::Cell<bool>>,
    /// The new tab page is a web page in the tab's own view (look N1): served from the app, with the page bridge.
    /// The tab's address stays `about:blank` for everything else in the shell (the engine's events for the page's
    /// address are renamed, [`Shell::alias_ntp`]).
    web_ntp: bool,
    /// The web page failed to load again and again: the Slint page for every tab until this time.
    ntp_down: Option<Instant>,
    /// The tabs whose document is the page now, with the bridge's context once it spoke (never from a payload).
    ntp_on: BTreeMap<String, Option<i64>>,
    /// A navigation to the page began at this time (its load has not ended yet).
    ntp_nav: BTreeMap<String, Instant>,
    /// The page loaded at this time and has not said it is ready yet.
    ntp_loaded: BTreeMap<String, Instant>,
    /// Tabs whose page said ready (until its next document begins).
    ntp_said: BTreeSet<String>,
    /// Tabs the Slint page stands in for: the page was late or did not load.
    ntp_fallback: BTreeSet<String>,
    /// Load failures in a row (a ready page ends the row).
    ntp_fails: u32,
    /// Messages of the page not yet handled by the window (tab, text).
    ntp_inbox: Vec<(String, String)>,
    /// What the chat panel's view said (`shell/chat.rs`).
    chat_inbox: Vec<WebEvent>,
    /// The front window has a link popup: the page's key hook takes Escape (it answers at once, with no borrow).
    glance_keys: Rc<std::cell::Cell<bool>>,
    /// Views of ended popups, and of tabs whose link was a file, kept until the downloads they started end, by download.
    glance_lingering: BTreeMap<u64, (WinId, String)>,
    /// The homes of the tiles, by tab id (`tiles.rs`).
    tiles: BTreeMap<String, tiles::Home>,
    /// The tabs whose page has the pinned link rule.
    linked: BTreeSet<String>,
    /// The site card's calls so far, the clears under way and the sites whose last one failed with no card to say so (`site.rs`).
    site_seq: u64,
    site_jobs: Vec<site::SiteJob>,
    site_failed: BTreeSet<String>,
    /// "Clear browsing data", and the engine's part under way.
    clear: ClearForm,
    clear_job: Option<site::ClearJob>,
    /// The last clear ended while no settings tab was open.
    clear_unseen: bool,
    /// What the engine still has to clear, whether the first view is to do so, and whether the list is to be saved.
    owed: Vec<site::Owed>,
    owed_due: bool,
    owed_changed: bool,
    /// Pages this PC serves itself get their tools (`local.rs`), and the last wait's number.
    local_tools: bool,
    local_seq: u64,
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

impl Shell {
    /// The shell over `web`. Downloads are saved in `downloads_folder` (None: they are refused).
    pub fn new(web: Box<dyn WebBackend>, downloads_folder: Option<PathBuf>) -> Self {
        let ids = Ids::default();
        Self {
            win: WinState::new(&ids),
            ids,
            last_win: MAIN_WINDOW.0,
            front: MAIN_WINDOW,
            front_normal: MAIN_WINDOW,
            lib_win: MAIN_WINDOW,
            dialog_win: MAIN_WINDOW,
            download_wins: BTreeMap::new(),
            unopened: Vec::new(),
            win_id: MAIN_WINDOW,
            parked: BTreeMap::new(),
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
            find_seq: 0,
            pages: BTreeMap::new(),
            placed: BTreeMap::new(),
            doc_seq: 0,
            cert_errors: BTreeSet::new(),
            private_cert_errors: BTreeSet::new(),
            private_zoom: Rc::default(),
            ext: None,
            ext_state: ExtState::default(),
            ext_tab: None,
            held_url: None,
            asked_at: None,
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
            shield: Shield::default(),
            filtering: false,
            exts: Extensions::none(),
            last_section: InternalPage::Settings,
            store: None,
            hold_tab: None,
            hold_next: false,
            settle_at: None,
            standby: false,
            sleeper: Sleeper::new(SleepConfig::default()),
            thumbs: crate::thumbs::Thumbs::new(),
            video_asks: BTreeMap::new(),
            videos: BTreeSet::new(),
            suspended: BTreeSet::new(),
            keep_awake: BTreeSet::new(),
            audio: BTreeSet::new(),
            media: BTreeMap::new(),
            media_asks: BTreeMap::new(),
            pic_asks: BTreeMap::new(),
            pics: Vec::new(),
            media_worlds: BTreeMap::new(),
            media_count: 0,
            media_order: 0,
            float_real: true,
            float_wanted: None,
            muted: BTreeSet::new(),
            download_tabs: BTreeMap::new(),
            scroll: BTreeMap::new(),
            restore: BTreeMap::new(),
            scroll_reads: BTreeMap::new(),
            own_seq: OWN_SCRIPTS,
            helper_done: Vec::new(),
            tone_done: Vec::new(),
            pick_done: Vec::new(),
            pick_seq: 0,
            shown_log: Vec::new(),
            hide_log: Vec::new(),
            shown_seq: 0,
            store_tabs: BTreeMap::new(),
            popup_log: Vec::new(),
            page_opened: BTreeSet::new(),
            window_ask: None,
            last_behind: BTreeMap::new(),
            working: BTreeSet::new(),
            agent_inputs: BTreeMap::new(),
            agent_opened: Vec::new(),
            opening_by_page: false,
            start_page: Default::default(),
            opening_start: false,
            blank_ahead: true,
            spare_off: None,
            spare_stale: None,
            zoom: Rc::default(),
            zoom_unsaved: false,
            said: None,
            zoom_late: BTreeSet::new(),
            wheeled: BTreeSet::new(),
            zoom_key: Rc::default(),
            web_ntp: false,
            ntp_down: None,
            ntp_said: BTreeSet::new(),
            ntp_fallback: BTreeSet::new(),
            ntp_fails: 0,
            ntp_on: BTreeMap::new(),
            ntp_nav: BTreeMap::new(),
            ntp_loaded: BTreeMap::new(),
            glance_keys: Rc::default(),
            glance_lingering: BTreeMap::new(),
            tiles: BTreeMap::new(),
            linked: BTreeSet::new(),
            site_seq: 0,
            site_jobs: Vec::new(),
            site_failed: BTreeSet::new(),
            clear: ClearForm::default(),
            clear_job: None,
            clear_unseen: false,
            owed: Vec::new(),
            owed_due: false,
            owed_changed: false,
            local_tools: false,
            local_seq: 0,
            ntp_inbox: Vec::new(),
            chat_inbox: Vec::new(),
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

    /// The first tab of a start with nothing to restore: a new blank tab, as the person has it set.
    fn open_blank(&mut self, bounds: PhysRect) {
        let custom = self.start_page.url();
        self.opening_start = custom.is_some();
        self.open(custom.as_deref().unwrap_or(START_PAGE), bounds);
        self.opening_start = false;
    }

    /// Opens the first tab at `url`, in the page area `bounds`. With an extension to add, the page waits on
    /// `about:blank` until the engine has answered.
    pub fn open(&mut self, url: &str, bounds: PhysRect) {
        self.win.bounds = bounds;
        let id = self.win.tabs.open(&Place::End, true);
        let first = if self.ext.is_some() {
            self.held_url = Some(url.to_string());
            self.ext_tab = Some(id.clone());
            self.hold_tab = Some(id.clone());
            START_PAGE
        } else {
            self.hold_next = self.exts.must_hold() || self.standby;
            url
        };
        self.make_view(&id, first, true);
        self.win.focus_when_ready = Some(id);
    }

    /// The start with a saved session: its tabs come back in order with their pinned flags, the sidebar's
    /// mode and the closed-tab list too. Only the tab in front gets a view; the others sleep until they are
    /// first fronted. An address given at the start (`url`) opens as a new tab in front, after them.
    /// Addresses the engine may not open are dropped. With nothing to restore, or with the extension probe
    /// (its tab must be the first), this is [`Shell::open`].
    pub fn restore(&mut self, saved: &Session, url: Option<&str>, bounds: PhysRect) {
        self.closed = saved
            .closed
            .iter()
            .filter(|c| restorable(&c.tab.url).is_some())
            .cloned()
            .collect();
        self.restore_tabs(
            (&saved.tabs, saved.active, saved.sidebar, &saved.splits),
            url,
            bounds,
        );
        self.restore_rooms(&saved.rooms);
    }

    /// One window's saved tabs come back in the selected window.
    pub(super) fn restore_tabs(
        &mut self,
        (saved_tabs, saved_active, sidebar, splits): (
            &[SavedTab],
            usize,
            SidebarMode,
            &[Node<usize>],
        ),
        url: Option<&str>,
        bounds: PhysRect,
    ) {
        self.win.sidebar = sidebar;
        let tabs = usable_tabs(saved_tabs);
        if tabs.is_empty() || self.ext.is_some() {
            match url {
                Some(u) => self.open(u, bounds),
                None => self.open_blank(bounds),
            }
            return;
        }
        self.win.bounds = bounds;
        // While another window's page waits for the extensions, this one's front tab stays asleep
        // ([`Shell::tick`] wakes it then).
        let wait = self.hold_tab.is_some();
        self.hold_next = !wait && (self.exts.must_hold() || self.standby);
        let front = self.adopt_saved(&tabs, saved_active, splits);
        let id = match url {
            Some(u) => {
                let id = self.win.tabs.open(&Place::End, true);
                self.make_view(&id, u, true);
                id
            }
            None => {
                let Some(f) = front else { return };
                if let Some(p) = self.app_page_of(&f) {
                    self.show_page(self.section_of(p));
                    self.sync_panes();
                    return;
                }
                // A pane of a split is made at its box.
                if wait {
                    self.win.wake_due = true;
                } else {
                    self.wake(&f, true);
                }
                f
            }
        };
        self.sync_panes();
        self.win.focus_when_ready = Some(id);
    }

    /// The saved tabs (with their places in the file) join the selected window's list, asleep, with their splits. The
    /// answer is the one in front.
    fn adopt_saved(
        &mut self,
        tabs: &[(usize, SavedTab)],
        saved_active: usize,
        splits: &[Node<usize>],
    ) -> Option<String> {
        let mut front = None;
        // The saved tab's place in the file to its new id, for the saved splits.
        let mut ids: BTreeMap<usize, String> = BTreeMap::new();
        for (i, t) in tabs {
            if let Some(p) = AppPage::from_saved(&t.url)
                && self.win.app_tabs.id_of(p).is_some()
            {
                continue;
            }
            let id = self.win.tabs.open(&Place::End, false);
            ids.insert(*i, id.clone());
            if t.tile && recordable(&t.url) {
                self.adopt_tile(&id, t);
                if t.awake {
                    self.keep_awake.insert(id.clone());
                }
                if *i == saved_active || front.is_none() {
                    front = Some(id);
                }
                continue;
            }
            if t.pinned {
                self.win.tabs.set_pinned(&id, true);
            }
            if let Some(p) = AppPage::from_saved(&t.url) {
                self.win.app_tabs.adopt(&id, p);
                if *i == saved_active || front.is_none() {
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
                    own: led_if(t.by_page),
                    ..PageState::default()
                },
            );
            self.asleep.insert(id.clone());
            if *i == saved_active || front.is_none() {
                front = Some(id);
            }
        }
        if let Some(f) = &front {
            self.win.tabs.pick(f);
        }
        for tree in splits {
            if let Some(tree) = tree.filter_map(&mut |i| ids.get(i).cloned()) {
                self.win.tabs.adopt_split(&tree);
            }
        }
        front
    }

    /// The tab in front is a new one nobody went anywhere with, whichever page draws it (the web new tab page, the
    /// one drawn in the window, the person's own address): the restore card stays up over it.
    pub fn front_is_blank(&self) -> bool {
        self.active().is_some_and(|id| {
            self.app_page_of(id).is_none()
                && (self.pages.get(id))
                    .is_none_or(|p| p.untouched || p.url.eq_ignore_ascii_case(START_PAGE))
        })
    }

    /// The restore card's Restore (look pick window.p): the saved session comes back as at a normal start, and the
    /// blank tabs that were open under the card go. Tabs the person made another page of stay.
    pub fn restore_over_blank(&mut self, saved: &Session, bounds: PhysRect) {
        let before = self.win.tabs.ids();
        self.restore(saved, None, bounds);
        for id in before {
            let blank = self.app_page_of(&id).is_none()
                && self
                    .pages
                    .get(&id)
                    .is_none_or(|p| p.untouched || p.url.eq_ignore_ascii_case(START_PAGE));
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
        let url = p.address().to_string();
        p.url.clone_from(&url);
        p.asked_url.clear();
        // Asleep or not since the last start, the address is as much the person's choice as it was.
        if !p.own.is_led() {
            p.own.send(&url);
        }
        let area = self.pane_of(id).unwrap_or(self.win.bounds);
        self.placed.insert(id.to_string(), area);
        let first = self.first_address(id, &url);
        let first = self.ntp_first(id, first);
        // A tab woken behind, beside no one (the menu's Reload), is not the new tab page's business.
        let front = self.active() == Some(id) || !self.is_visible(id);
        let visible = visible && !self.newtab_blocks(id, first, front) && !self.blank_pane(id);
        diag::waits(id);
        self.open_page_view(id, first, area, visible);
        self.keep_muted(id);
        self.sync_link_glance();
        if visible {
            self.win.shown.insert(id.to_string());
            self.log_shown(id, true);
        }
        let behind = !self.is_visible(id);
        self.web.set_background(id, behind);
        true
    }

    /// The address the tab `id`'s first view opens: `url`, or `about:blank` when it is to wait for the start's
    /// extensions (the address is held until they settle).
    fn first_address<'a>(&mut self, id: &str, url: &'a str) -> &'a str {
        // A private tab waits for no extension, and leaves the hold to the next normal one.
        let exts = self.exts.must_hold();
        if is_private(id) || !std::mem::take(&mut self.hold_next) || !(exts || self.standby) {
            return url;
        }
        self.hold_tab = Some(id.to_string());
        self.held_url = Some(url.to_string());
        self.settle_at = exts.then(Instant::now);
        START_PAGE
    }

    /// Makes the tab's view at `url`; `front` shows it.
    fn make_view(&mut self, id: &str, url: &str, front: bool) {
        self.pages.insert(
            id.to_string(),
            // Not the blank page the start's extensions wait on.
            if self.opening_start {
                PageState::new_start(url)
            } else {
                PageState {
                    url: url.to_string(),
                    loading: true,
                    ..PageState::default()
                }
            },
        );
        if let Some(p) = self.pages.get_mut(id) {
            p.own = led_if(self.opening_by_page);
            if !self.opening_by_page {
                p.own.send(url);
            }
        }
        let visible = front && self.win.air.phase == Phase::Live;
        let area = self.pane_of(id).unwrap_or(self.win.bounds);
        self.placed.insert(id.to_string(), area);
        let first = self.first_address(id, url);
        let first = self.ntp_first(id, first);
        let visible = visible && !self.newtab_blocks(id, first, front);
        if front {
            diag::waits(id);
        }
        self.open_page_view(id, first, area, visible);
        // The window a page asked for, unless the start holds the tab on another address.
        if self.opening_by_page
            && first == url
            && let Some(ask) = self.window_ask.take()
        {
            self.web.answer_window(ask, Some(id));
            if let Some(p) = self.pages.get_mut(id) {
                p.window = true;
                // Its opener can write into it until its first page comes, and the address it asked for may never: the
                // bar shows where the window is, not where it is said to go.
                p.url = START_PAGE.to_string();
                p.asked_url = url.to_string();
            }
        }
        self.keep_muted(id);
        self.sync_link_glance();
        if visible {
            self.win.shown.insert(id.to_string());
            self.log_shown(id, true);
        }
        // Behind the front tab or not, whether an overlay hides it now or not.
        self.web.set_background(id, !front);
    }

    /// Makes a page's view, its corners as this window has them.
    fn open_page_view(&mut self, id: &str, url: &str, area: PhysRect, visible: bool) {
        self.web.open(id, url, area, visible);
        if self.working.contains(id) {
            self.web.set_working(id, true);
        }
        if self.win.page_corners > 0.0 {
            self.web
                .set_view_corners(&Slot::page(id), self.win.page_corners);
        }
    }

    // ---- reading ----

    pub fn tabs(&self) -> &TabModel {
        &self.win.tabs
    }

    pub fn active(&self) -> Option<&str> {
        self.win.tabs.active()
    }

    /// Notes the colour the site gave tab `id`'s row, so the session keeps it with the tab's entry. Returns true when
    /// the saved session changed.
    pub fn set_tint(&mut self, id: &str, tint: SavedTint) -> bool {
        match self.pages.get_mut(id) {
            Some(p) if p.tint != Some(tint) => {
                p.tint = Some(tint);
                self.note_home(id);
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
            untouched: false,
            start_load: false,
            start_done: None,
            new_tab: false,
            start_home: String::new(),
            opened: 0,
            window: false,
            asked_url: String::new(),
            committed: String::new(),
            nav: 0,
            visited: String::new(),
            blocked: 0,
            blocked_kept: None,
            doc_gen: 0,
            heading: String::new(),
            quiet: None,
            late_reload: None,
            issues: crate::local_page::Issues::NONE,
            wait: None,
            own: crate::local_page::Own::NONE,
        };
        self.active()
            .and_then(|a| self.pages.get(a))
            .unwrap_or(&NONE)
    }

    pub fn bounds(&self) -> PhysRect {
        self.win.bounds
    }

    pub fn sidebar(&self) -> SidebarMode {
        self.win.sidebar
    }

    pub fn menu_tab(&self) -> Option<&str> {
        self.win.menu.as_deref()
    }

    /// The front tab's phase with the overlays.
    pub fn phase(&self) -> Phase {
        self.win.air.phase
    }

    /// The still under the overlay, and its count.
    pub fn still(&self) -> (Option<&[u8]>, u64) {
        (self.win.air.still.as_deref(), self.win.air.still_gen)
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
        &self.win.popup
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

    /// What the window shows now.
    pub fn view(&self) -> ShellView {
        self.note_zoom_key();
        let active = self.active();
        let drag_stale = self.drag_stale();
        let rows = self
            .win
            .tabs
            .tabs()
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let (group, group_front) = self.group_of(i);
                let page = self.pages.get(&t.id);
                let app_page = self.app_page_of(&t.id);
                let title = match app_page {
                    Some(a) => a.title().to_string(),
                    None => self.web_title(&t.id),
                };
                RowView {
                    id: t.id.clone(),
                    title,
                    active: Some(t.id.as_str()) == active,
                    pinned: t.pinned,
                    tile: t.tile,
                    tile_away: self.tile_away(&t.id),
                    can_tile: self.can_tile(&t.id),
                    loading: page.is_some_and(|p| p.loading),
                    // The rows make a gap for a tab carried here from another window.
                    offset: if let Some(slot) = self.incoming_slot() {
                        if i >= slot { ROW_PITCH } else { 0.0 }
                    } else if drag_stale || !self.dragging() {
                        0.0
                    } else {
                        self.win.drag.offset(&t.id, i) as f32
                    },
                    sleep: self.sleep_level(&t.id).number(),
                    keep_awake: self.keep_awake.contains(&t.id),
                    can_sleep: self.can_sleep_now(&t.id),
                    app_page,
                    start_icon: self.start_icon(&t.id),
                    url: page.map_or(String::new(), |p| p.url.clone()),
                    blocked: page.map_or(0, |p| p.blocked),
                    group,
                    group_front,
                    can_split: self.can_split(&t.id),
                    in_split: self.win.tabs.split_of(&t.id).is_some(),
                    web_tab: app_page.is_none(),
                    has_link: self.copy_address(&t.id).is_some(),
                    muted: self.muted.contains(&t.id),
                }
            })
            .collect();
        // The link popup's page speaks for the field, the lock and the buttons: the person sees which site it is on.
        let page = self.shown_page();
        // An internal page is the tab's page while it is up (PR 16): the field and the title name it, Back leaves
        // it, and it has no lock and no star.
        let internal = self.internal_page();
        let star = self.star_url().filter(|_| internal.is_none());
        let window_title = match (&page.failed, internal) {
            (_, Some(p)) => p.label().to_string(),
            (Some(_), _) if !page.ready => "The page could not be opened".to_string(),
            _ if page.new_tab => nav::NEW_TAB.to_string(),
            _ if page.title.is_empty() => fb_win::names::PRODUCT_TITLE.to_string(),
            _ => page.title.clone(),
        };
        let window_title = if self.win.private {
            format!("{window_title} - Private")
        } else {
            window_title
        };
        // A page tab has no history of its own (its page is the browser's): no Back, no Forward.
        let can_back = page.can_back;
        let newtab = internal.is_none() && active.is_some_and(|a| self.newtab_covers(a));
        ShellView {
            private: self.win.private,
            rows,
            active: active.and_then(|a| self.win.tabs.index_of(a)),
            address: match internal {
                Some(p) => p.label().to_string(),
                None if page.untouched => String::new(),
                None => shown_address(&page.url).to_string(),
            },
            security: match internal {
                Some(_) => Security::None,
                None if page.untouched => Security::None,
                None => Security::of_page(&page.url, self.bad_certs()),
            },
            loading: page.loading && internal.is_none(),
            can_back,
            can_forward: page.can_forward,
            window_title,
            sidebar: self.win.sidebar,
            menu: self
                .win
                .menu
                .as_deref()
                .and_then(|m| self.win.tabs.index_of(m)),
            // A page tab has no view to hide: an overlay over it counts as covered at once (the centered bar shows
            // once the page is covered), with no still drawn.
            show_still: matches!(self.win.air.phase, Phase::Still)
                || ((internal.is_some() || newtab)
                    && self.overlay_open()
                    && self.web_panes().is_empty()),
            newtab,
            can_star: star.is_some() && self.lib.bookmarks().is_some(),
            starred: star.is_some_and(|u| self.lib.is_bookmarked(&u)),
            // A page tab has no find: the bar left open on a web tab hides while it is in front (review, 2026-12-12).
            find: FindBar {
                open: self.win.find.open && self.internal_page().is_none(),
                ..self.win.find.clone()
            },
            downloads_open: self.page_up(InternalPage::Downloads),
            bookmarks_open: self.win.bookmarks_open,
            downloads_mark: self.downloads.mark(self.downloads_here()),
            perm_drawer: {
                let d = self
                    .perm_tab()
                    .map(|t| self.perms.drawer(t))
                    .unwrap_or_default();
                self.note_perm_shown(d.open);
                d
            },
            zoom: self.zoom_chip(),
            issues: self
                .shown_issues()
                .map(|(_, i)| i.label())
                .unwrap_or_default(),
            site_perms: self.site_permissions(),
            site_menu: self.site_menu(),
            clear: self.clear.clone(),
            // The site the ad blocking is about: the tab in front, or the web tab used last under a page tab.
            shield: {
                // The switch of a site is saved, so a private window only shows it.
                let site = self.site_page();
                let mut v = self.shield.view(&site.url, site.blocked);
                v.open = self.page_up(InternalPage::Shield);
                v
            },
            extensions_open: self.page_up(InternalPage::Extensions),
            settings_open: self.win.settings_open,
            setup_open: self.win.setup_open,
            ext_popup: self.win.ext_popup.as_ref().map(|(_, id, _)| id.clone()),
            ext_dialog: if self.win.close_ask {
                Some(DialogView::EndDownloads(self.downloads.private_files()))
            } else {
                (self.exts.dialog()).filter(|_| self.dialog_win == self.win_id)
            },
            ext_bubble: self.win.bubble.as_ref().map(|(name, _)| name.clone()),
            omni: self.win.omni == Omni::Open,
            quick: self.win.quick == Omni::Open,
            split: self.split_shown(),
            glance: self.glance_shown(),
            now_playing: self.now_playing(),
        }
    }

    /// The downloads and their list.
    pub fn downloads(&self) -> &Downloads {
        &self.downloads
    }

    /// The person looked at the downloads (the popup is open): the button's check mark goes.
    pub fn downloads_seen(&mut self) {
        self.downloads.note_seen(self.downloads_here());
    }

    /// Changes whenever what [`Shell::records`] gives changes.
    pub fn records_key(&self) -> (u64, Option<i64>) {
        (self.lib.generation(), self.win.bookmark_menu)
    }

    /// The records the window shows (see [`RecordsView`]).
    pub fn records(&self) -> RecordsView {
        // The suggestions are of one window's field.
        let here = self.lib_win == self.win_id;
        RecordsView {
            suggestions: if here {
                self.lib.suggestions().to_vec()
            } else {
                Vec::new()
            },
            suggest_selected: self.lib.selected().filter(|_| here),
            autofill: self.lib.autofill().filter(|_| here),
            query: if here {
                self.lib.suggest_text().to_string()
            } else {
                String::new()
            },
            tab_hits: if here {
                self.lib.tab_hits().to_vec()
            } else {
                Vec::new()
            },
            recent_rows: self.lib.recent_rows().filter(|_| here),
            history: self
                .lib
                .history()
                .cloned()
                .filter(|_| self.page_up(InternalPage::History)),
            bookmarks: self.lib.bookmark_rows(),
            bookmark_menu: self.bookmark_menu_rows().map(|(_, l)| l).collect(),
            bookmark_menu_glyphs: self.bookmark_menu_rows().map(|(a, _)| a.glyph()).collect(),
        }
    }

    /// The rows of the bookmark menu that is open (none: no menu).
    fn bookmark_menu_rows(&self) -> impl Iterator<Item = (BookmarkAct, String)> + use<> {
        self.win
            .bookmark_menu
            .map(|id| self.lib.bookmark_menu(id))
            .unwrap_or_default()
            .into_iter()
    }

    // ---- tabs ----

    /// Opens a new tab at `url`; `front` brings it to the front. The answer is its id.
    pub fn new_tab(&mut self, url: &str, place: Place, front: bool) -> String {
        // Not while tabs are being opened: the next spare waits for a quiet moment.
        self.spare_later(Instant::now());
        let before = self.active().map(str::to_string);
        let id = self.win.tabs.open(&place, front);
        let started = Instant::now();
        diag::begin(diag::Kind::NewTab, &id);
        self.make_view(&id, url, front);
        if front {
            self.front_changed(before.as_deref());
            // A new tab appears as it is: the switch effect is for going between tabs that are there.
            self.win.switch = None;
        }
        diag::part(&id, "handler", started.elapsed());
        id
    }

    /// A tab a page opened (a link, `window.open`) beside `tab`, in front: its blank page is live, never the new tab
    /// page. The answer is its id.
    fn new_tab_by_page(&mut self, url: &str, tab: String) -> String {
        self.open_by_page(url, Place::After(tab), true)
    }

    /// A tab the page of `tab` opened behind it: after the last one it opened so, while that one still stands
    /// somewhere after the page in this window, else beside the page.
    fn new_tab_behind(&mut self, url: &str, tab: String) -> String {
        // The place in its room, which may not be the one in front.
        let tabs = &self.win.tabs;
        let room = tabs.room_of(&tab);
        let at = |id: &str| match room {
            Some(k) => tabs.room_tabs(k).iter().position(|t| t.id == id),
            None => tabs.index_of(id),
        };
        let last = self.last_behind.get(&tab);
        let last = last.filter(|l| at(l) > at(&tab)).cloned();
        let place = Place::After(last.unwrap_or_else(|| tab.clone()));
        let id = self.open_by_page(url, place, false);
        self.last_behind.insert(tab, id.clone());
        id
    }

    fn open_by_page(&mut self, url: &str, place: Place, front: bool) -> String {
        self.opening_by_page = true;
        let id = self.new_tab(url, place, front);
        self.opening_by_page = false;
        self.page_opened.insert(id.clone());
        id
    }

    /// The new tab button and Ctrl+T: a blank tab at the end, in front, the address field taking the keys.
    pub fn new_blank_tab(&mut self) -> Vec<UiAct> {
        self.close_menu();
        self.new_start_tab(Place::End, true);
        vec![UiAct::FocusAddress]
    }

    /// Fronts the tab `id` (a click on its row).
    pub fn pick(&mut self, id: &str) -> Vec<UiAct> {
        let before = self.active().map(str::to_string);
        if self.win.tabs.pick(id) {
            let started = Instant::now();
            diag::begin(diag::Kind::SwitchTab, id);
            self.front_changed(before.as_deref());
            diag::part(id, "handler", started.elapsed());
            return vec![self.focus_front()];
        }
        Vec::new()
    }

    /// Who takes the keys once another tab is in front: a page tab's page, else the page, a blank one too (a click on
    /// a tab, a close and the tab keys use [`Shell::focus_front`]: the address field for a blank tab).
    fn keys_to_front(&self) -> UiAct {
        let other = if self.page().untouched {
            UiAct::FocusAddress
        } else {
            UiAct::FocusPage
        };
        self.internal_page().map_or(other, InternalPage::focus)
    }

    /// Runs `f` for the browsing helper: what it does never hands the keys to the page (a sleeping tab it fronts
    /// would take them once its view is ready). The terminal keeps them (PR 24).
    fn quietly<T>(&mut self, f: impl FnOnce(&mut Self) -> T) -> T {
        let before = self.win.focus_when_ready.clone();
        let r = f(self);
        if self.win.focus_when_ready != before {
            self.win.focus_when_ready = before;
        }
        r
    }

    /// Closes the tab `id` for the browsing helper; the keys stay where they are (Ctrl+Shift+T brings it back).
    pub fn close_tab_quiet(&mut self, id: &str) {
        self.quietly(|s| {
            let _ = s.close_tab_here(id);
        });
    }

    /// Closes the tab `id` and its view. The last tab is replaced by a fresh one first, so the window
    /// keeps a page.
    pub fn close_tab(&mut self, id: &str) -> Vec<UiAct> {
        // With rooms the window has more than this one's tabs: it stays.
        if self.win.tabs.index_of(id).is_some()
            && !self.win.tabs.has_rooms()
            && !self.win.tabs.others_than(id)
            && !self.nothing_to_close(id)
            && self.last_tab_closes_window()
        {
            return vec![UiAct::CloseWindow];
        }
        self.close_tab_here(id)
    }

    /// The tab `id` is a tile that nobody opened: it has no page, and a close leaves it as it is.
    fn nothing_to_close(&self, id: &str) -> bool {
        self.win.tabs.get(id).is_some_and(|t| t.cold)
    }

    /// [`Shell::close_tab`] that always keeps the window (a fresh tab takes the last one's place). A tile stays: its page
    /// closes, and it sleeps at its home.
    fn close_tab_here(&mut self, id: &str) -> Vec<UiAct> {
        if self.win.tabs.is_hidden(id) {
            self.close_hidden(id);
            return Vec::new();
        }
        if self.win.tabs.index_of(id).is_none() || self.nothing_to_close(id) {
            return Vec::new();
        }
        let started = Instant::now();
        diag::begin(diag::Kind::CloseTab, id);
        if self.win.menu.as_deref() == Some(id) {
            self.close_menu();
        }
        // Its view is on the screen: it stays there while the next front tab paints (`hold.rs`).
        let on_screen = self.win.shown.contains(id)
            && !self.is_held(id)
            && self.win.tabs.split_of(id).is_none();
        let mut acts = Vec::new();
        if !self.win.tabs.others_than(id) {
            self.new_start_tab(Place::End, true);
            acts.push(UiAct::FocusAddress);
        }
        let before = self.active().map(str::to_string);
        let home = self.tiles.get(id).cloned();
        let awake = self.keep_awake.contains(id);
        // A tile does not join the closed tabs.
        let index = self.win.tabs.index_of(id).filter(|_| home.is_none());
        let pinned = self.win.tabs.get(id).is_some_and(|t| t.pinned);
        // A page tab in front hands the front back to the tab it was opened from (Max, 2026-12-12), unless it is a
        // pane: the front stays in its split.
        let back_to = (before.as_deref() == Some(id) && self.win.tabs.split_of(id).is_none())
            .then(|| self.win.app_tabs.return_to(&self.win.tabs, id))
            .flatten();
        let (closed, tile) = if home.is_some() {
            (self.win.tabs.close_tile_page(id))
                .map_or((None, None), |(c, new)| (Some(c), Some(new)))
        } else {
            (self.win.tabs.close(id), None)
        };
        let Some(mut closed) = closed else {
            return acts;
        };
        self.win.app_tabs.forget(id);
        if let Some(b) = back_to
            && closed.front.as_deref() != Some(b.as_str())
        {
            self.win.tabs.pick(&b);
            closed.front = Some(b);
        }
        // Closed at the end, once the next front tab has its view: the engine lets the browser go with its
        // last view, and waking a sleeping tab after that would start a whole new one (audit 2026-12-13, 1).
        let had_view = self.release_tab(id, index, pinned);
        if let (Some(home), Some(new)) = (home, tile) {
            self.tiles.insert(new.clone(), home);
            self.sleep_at_home(&new);
            if awake {
                self.keep_awake.insert(new);
            }
        }
        // The view to close stays up when it is on the screen; with no next view to wait for it goes below.
        // The view of a tab whose link was a file waits unseen for its download: closing it could end that.
        let downloads = self.glance_lingering.values().any(|(_, t)| t == id);
        let lingers = had_view
            && !downloads
            && on_screen
            && (closed.front_changed || self.win.hold.is_some());
        if lingers {
            self.web.set_muted(id, true);
            self.win.closing.push(id.to_string());
        }
        if closed.front_changed {
            self.front_changed(before.as_deref().filter(|b| *b != id));
            if acts.is_empty() {
                acts.push(self.focus_front());
            }
        }
        self.perms.tab_closed(id);
        if self.win.hold.is_none() {
            self.close_lingering();
        }
        if downloads {
            self.web.set_visible(id, false);
            self.web.set_muted(id, true);
        } else if had_view && !lingers {
            self.web.close(id);
        }
        // A pane closed beside the one in front: the others fill its space.
        self.sync_panes();
        diag::part(id, "handler", started.elapsed());
        acts
    }

    /// Lets go of what the app keeps of the tab `id`, taken out of the selected window's list at `index`: it
    /// joins the closed tabs. True when it has a view, which the caller closes.
    pub(super) fn release_tab(&mut self, id: &str, index: Option<usize>, pinned: bool) -> bool {
        if self.glance().is_some_and(|(_, owner)| owner == id) {
            self.drop_glance();
        }
        let had_view = self.has_view(id);
        self.asleep.remove(id);
        // The view's own mute stays: a lingering page goes on silent.
        self.muted.remove(id);
        self.tiles.remove(id);
        self.win.shown.remove(id);
        if self.win.full.as_deref() == Some(id) {
            self.win.full = None;
        }
        let page = self.pages.remove(id).filter(|_| !is_private(id));
        if let (Some(index), Some(page)) = (index, page) {
            // A blank tab is not worth bringing back, nor one the engine may not open again (the list
            // holds only what Ctrl+Shift+T can reopen, in this run and the next).
            if let Some(url) = savable(&self.saved_url(id, &page))
                && !url.eq_ignore_ascii_case(START_PAGE)
                && !page.untouched
            {
                push_closed(
                    &mut self.closed,
                    ClosedTab {
                        tab: SavedTab {
                            url,
                            title: saved_title(&page),
                            pinned,
                            awake: self.keep_awake.contains(id),
                            by_page: page.own.is_led(),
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
        if self.win.ext_popup.as_ref().is_some_and(|(t, _, _)| t == id) {
            self.close_ext_popup("its tab closed");
        }
        had_view
    }

    /// Closes the tab at `index`.
    pub fn close_index(&mut self, index: usize) -> Vec<UiAct> {
        match self.win.tabs.tabs().get(index).map(|t| t.id.clone()) {
            Some(id) => self.close_tab(&id),
            None => Vec::new(),
        }
    }

    /// Pins or unpins the tab `id`.
    pub fn toggle_pin(&mut self, id: &str) {
        if let Some(t) = self.win.tabs.get(id) {
            let pinned = !t.pinned;
            self.win.tabs.set_pinned(id, pinned);
            // Pinned tabs never sleep (when the setting says so): a suspended one wakes.
            if pinned && self.sleeper.config().pinned_awake && self.woke_from_level_1(id) {
                self.web.resume(id);
            }
            // A pinned tab leaves its split.
            self.sync_panes();
            self.sync_link_glance();
            if !pinned {
                self.forget_unkept_icons();
            }
        }
    }

    /// The sidebar's collapse button.
    pub fn toggle_sidebar(&mut self) {
        self.win.sidebar = self.win.sidebar.toggled();
    }

    /// The tab in front changed from `before`: the old view hides, the new one is placed and shown (or
    /// stays hidden under an open overlay).
    fn front_changed(&mut self, before: Option<&str>) {
        // The link popup belongs to the page before.
        self.drop_glance();
        // So does a full screen, unless the page in it is the front one still.
        if self.win.full.as_deref() != self.active() {
            self.end_full();
        }
        self.win.switch = None;
        let under = self.active().is_some_and(|a| self.under_hold(a));
        // A tab that waited unseen is left again: it hides, and nothing moves from it.
        let unseen = self.drop_hold();
        let before_unseen = unseen.is_some() && unseen.as_deref() == before;
        // A page is drawn in the window now, or a view still waits for the window to draw over one.
        // A tab that showed the new tab page leaves it behind too: its pixels stay under a view shown at once.
        let from_newtab = self.win.newtab_hidden.take().is_some();
        // In a split a browser page may be drawn in a pane that is not the focused one, so any page up counts, unless
        // the new front pane's view shows already.
        let pane_shown =
            self.front_in_split() && self.active().is_some_and(|a| self.win.shown.contains(a));
        let over_page =
            (self.any_page_up() && !pane_shown) || self.win.reveal.take().is_some() || from_newtab;
        // The bookmark menu and the suggestions belonged to the page before: they close, so
        // the new front page is not left hidden under them. (A history pane that stays on show keeps its search:
        // `close_pages_quiet` and `sync_panes` below close the page only when it goes.)
        self.lib.end_suggest();
        // The centered bar belonged to the page before too (a tab it switched to, Ctrl+T from it), and so did the
        // quick message bar and a pick on the page.
        self.win.omni = Omni::Closed;
        self.win.quick = Omni::Closed;
        self.win.pick = None;
        // The internal pages are pages of the tab before (PR 16): another tab shows its own page. The pages of a
        // split's panes are kept in step by `sync_panes`.
        if !self.front_in_split() {
            self.close_pages_quiet();
        }
        // The dialog belonged to the page before (its store page): it is cancelled. The added bubble goes too: it
        // covers the page with its still, and the new front page (often the extension's welcome page) must show.
        self.exts.dialog_cancel();
        self.win.bubble = None;
        self.win.bookmark_menu = None;
        self.win.tool_menu = None;
        self.win.site_menu = None;
        self.close_ext_popup("another tab in front");
        // The new front tab's page is not painted yet and another view is up: that one stays until it is.
        let unpainted =
            !under && unseen.is_some() && self.active().is_some_and(|a| self.can_wait_unseen(a));
        // It sleeps, and a closed tab's view is up: that one stays until the view made below has painted.
        let woken = !under && self.active().is_some_and(|a| self.can_hold_woken(a));
        let holds =
            unpainted || woken || (!under && self.active().is_some_and(|a| self.can_hold(a)));
        if let Some(b) = before
            && self.has_view(b)
            && !before_unseen
        {
            self.ask_thumb(b);
            // A pane of the split shown now stays where it is.
            if !self.is_visible(b) && !holds {
                self.set_shown(b, false);
                self.web.set_background(b, true);
            }
            // The find's marks stay with nobody: the old page's go, and the new front page is searched below.
            if self.win.find.open && !self.win.find.query.is_empty() {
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
                self.win.app_tabs.came_from(&now, b);
            }
            if !self.front_in_split() {
                self.show_page(self.section_of(page));
            }
            self.win.air.asked = None;
            self.win.air.drawn = None;
            self.win.air.still = None;
            self.win.air.phase = Phase::Live;
            self.win.find.matches = None;
            self.win.find.error = None;
            self.sync_panes();
            self.close_lingering();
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
            self.win.focus_when_ready = Some(now.clone());
        } else {
            // A tab opened behind whose view is still being made: its page takes the keys once that exists.
            let making = |p: &PageState| !p.ready && p.failed.is_none();
            if self.pages.get(&now).is_some_and(making) && self.focus_front() == UiAct::FocusPage {
                self.win.focus_when_ready = Some(now.clone());
            }
            // The front page gets the normal memory target, even while an overlay hides it.
            self.web.set_background(&now, false);
            let area = self.pane_of(&now).unwrap_or(self.win.bounds);
            if self.placed.get(&now) != Some(&area) {
                self.placed.insert(now.clone(), area);
                self.web.set_bounds(&now, area);
            }
        }
        // A new front tab starts its own life with the overlays: no still of it exists yet.
        self.win.air.asked = None;
        self.win.air.drawn = None;
        self.win.air.still = None;
        if self.overlay_open() {
            self.win.air.phase = Phase::Still;
        } else {
            self.win.air.phase = Phase::Live;
            if holds {
                self.start_hold(&now, unpainted, woken);
            } else if !woke {
                // The window draws nothing under a view that shows: shown now, the page tab's pixels would stay
                // under it, and the next tab to open would flash them (Max, 2026-12-12).
                if over_page {
                    self.win.reveal = Some(Reveal {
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
        self.win.find.matches = None;
        self.win.find.error = None;
        if self.win.find.open && !self.win.find.query.is_empty() && !woke {
            self.start_find(&now);
        }
        // The other panes of a split, and any view left shown.
        self.sync_panes();
        if before_unseen {
            self.win.switch = None;
        }
        if self.win.hold.is_none() {
            self.close_lingering();
        }
    }

    fn has_view(&self, id: &str) -> bool {
        self.pages.contains_key(id) && !self.asleep.contains(id)
    }

    // ---- the menu over the page ----

    /// Opens the tab menu for the tab `id`, over the live page.
    pub fn open_menu(&mut self, id: &str, now: Instant) {
        if self.win.tabs.index_of(id).is_none() {
            return;
        }
        self.menu_opens();
        self.win.menu = Some(id.to_string());
        self.win.tool_menu = None;
        self.win.site_menu = None;
        self.follow_overlay(now);
    }

    /// Closes the menu: the page comes back live.
    pub fn close_menu(&mut self) {
        if self.win.menu.take().is_some() {
            self.follow_overlay(Instant::now());
        }
    }

    /// A row of the menu was picked: the menu closes, then the row acts on its tab.
    pub fn menu_pick(&mut self, item: MenuItem) -> Vec<UiAct> {
        let Some(id) = self.win.menu.clone() else {
            return Vec::new();
        };
        self.close_menu();
        match item {
            MenuItem::NewTab => self.new_blank_tab(),
            MenuItem::PrivateWindow => vec![UiAct::NewPrivateWindow],
            MenuItem::Reload => {
                self.reload(&id);
                Vec::new()
            }
            MenuItem::Pin => {
                self.toggle_pin(&id);
                Vec::new()
            }
            MenuItem::Close => self.close_tab(&id),
            MenuItem::Tile if self.win.tabs.is_tile(&id) => self.remove_tile(&id),
            MenuItem::Tile => {
                self.add_tile(&id);
                Vec::new()
            }
            MenuItem::GoHome => self.go_home(&id),
            MenuItem::HomeHere => {
                if let Some(url) = self.home_here(&id) {
                    self.set_home(&id, &url);
                }
                Vec::new()
            }
            MenuItem::HomeEdit => self.edit_home(&id),
            MenuItem::IconEdit => self.edit_icon(&id),
            MenuItem::NewWindow => vec![UiAct::TearOff {
                tab: id,
                dragged: false,
            }],
            MenuItem::Sleep => {
                self.sleep_now(&id, Instant::now());
                Vec::new()
            }
            MenuItem::KeepAwake => {
                self.toggle_keep_awake(&id);
                Vec::new()
            }
            MenuItem::ToRoom => {
                let front = self.win.tabs.front_room();
                let rooms: Vec<_> = (self.win.tabs.rooms().iter().enumerate())
                    .filter(|(k, _)| Some(*k) != front)
                    .map(|(_, r)| (r.id(), r.label.clone()))
                    .collect();
                if !rooms.is_empty() {
                    self.open_tool_menu(crate::toolbar::Tool::TabToRoom { tab: id, rooms });
                }
                Vec::new()
            }
            MenuItem::Split => self.split_with_current(&id),
            MenuItem::Unsplit => self.split_remove(&id),
            MenuItem::SeparateAll => self.split_separate(&id),
            MenuItem::Duplicate => self.duplicate_tab(&id),
            MenuItem::CopyLink => self
                .copy_address(&id)
                .map(|url| vec![UiAct::CopyText(url)])
                .unwrap_or_default(),
            MenuItem::Mute => {
                if self.app_page_of(&id).is_none() {
                    let muted = !self.muted.contains(&id);
                    self.set_tab_muted(&id, muted);
                }
                Vec::new()
            }
        }
    }

    /// The address the tab menu's "Copy link" copies: a web page's only.
    fn copy_address(&self, id: &str) -> Option<String> {
        if self.app_page_of(id).is_some() {
            return None;
        }
        let url = self.saved_url(id, self.pages.get(id)?);
        // Not `from_records`: this runs for every row on every view, and a blank tab is nothing to warn about.
        recordable(&url).then_some(url)
    }

    /// A second tab at `id`'s address, right after it, in front (the tab menu). A muted tab's copy is muted too.
    /// The browser's own pages have one tab each: nothing for them.
    fn duplicate_tab(&mut self, id: &str) -> Vec<UiAct> {
        if self.app_page_of(id).is_some() {
            return Vec::new();
        }
        let Some(url) = self
            .pages
            .get(id)
            .and_then(|p| savable(&self.saved_url(id, p)))
        else {
            return Vec::new();
        };
        let copy = self.new_tab(&url, Place::After(id.to_string()), true);
        if self.muted.contains(id) {
            self.set_tab_muted(&copy, true);
        }
        if url.eq_ignore_ascii_case(START_PAGE) {
            vec![UiAct::FocusAddress]
        } else {
            vec![self.keys_to_front()]
        }
    }

    /// Silences the tab `id` or gives it its sound back. It stays so for this run: asleep, awake again, in another
    /// window.
    fn set_tab_muted(&mut self, id: &str, muted: bool) {
        if muted {
            self.muted.insert(id.to_string());
        } else {
            self.muted.remove(id);
        }
        if self.has_view(id) {
            self.web.set_muted(id, muted);
        }
    }

    /// A view just made for a muted tab is silenced.
    fn keep_muted(&mut self, id: &str) {
        if self.muted.contains(id) {
            self.web.set_muted(id, true);
        }
    }

    /// The tabs kept silent (the e2e's state).
    pub fn muted_tabs(&self) -> Vec<String> {
        self.muted.iter().cloned().collect()
    }

    /// Who takes the keys when the tab in front changed: the address field for a blank page, else the page.
    /// A probe tab waiting on `about:blank` counts as the address it waits to open.
    pub(crate) fn focus_front(&self) -> UiAct {
        if let Some(page) = self.internal_page() {
            return page.focus();
        }
        let held = self
            .held_url
            .as_deref()
            .filter(|_| self.hold_tab.as_deref() == self.active());
        let url = held.unwrap_or(&self.page().url);
        // A page's own window is no blank tab to type an address in, blank or not.
        let blank = url.eq_ignore_ascii_case(START_PAGE) && !self.page().window;
        if self.page().untouched || blank {
            UiAct::FocusAddress
        } else {
            UiAct::FocusPage
        }
    }

    /// Tells the engine the colour scheme pages see and the colour its views show before a page has painted (the
    /// theme, look plan P2).
    pub fn set_page_look(&mut self, look: fb_web::PageLook) {
        self.web.set_page_look(look);
    }

    /// Rounds the corners of this window's pages to `radius` device pixels, those open now and those made later (the
    /// window look with a page card, P4). Per window: one in full screen has square ones, the others keep theirs.
    pub fn set_page_corners(&mut self, radius: f64) {
        self.win.page_corners = radius;
        let mut ids = self.win.tabs.all_ids();
        ids.extend(self.win.spare.as_ref().map(|s| s.tab.clone()));
        for id in ids {
            if self.has_view(&id) {
                self.web.set_view_corners(&Slot::page(&id), radius);
            }
        }
    }
}

/// The keys go where `acts` say only when nothing has them.
fn if_free(acts: Vec<UiAct>) -> Vec<UiAct> {
    let free = |act| match act {
        UiAct::FocusPage | UiAct::FocusAddress => UiAct::KeysIfFree,
        act => act,
    };
    acts.into_iter().map(free).collect()
}

fn led_if(led: bool) -> crate::local_page::Own {
    if led {
        crate::local_page::Own::LED
    } else {
        crate::local_page::Own::NONE
    }
}

#[cfg(test)]
mod tests;
