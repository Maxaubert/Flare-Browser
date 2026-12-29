//! What one window has of its own (step 3 of the tab drag plan): its tabs, page boxes and what is open over them.
//! [`Shell`] keeps one [`WinState`] per window, and every call acts on the selected one.

use super::*;

/// A window's number in the app. The first window is [`MAIN_WINDOW`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct WinId(pub u32);

pub const MAIN_WINDOW: WinId = WinId(1);

pub(super) struct WinState {
    /// A private window, from its first moment to its last (`private.rs`).
    pub(super) private: bool,
    /// The window's HWND (0 until the glue says it): new views are made in it, moved ones put there.
    pub(super) hwnd: isize,
    /// Where the window stands, for the saved session.
    pub(super) place: Option<fb_tabs::restore::WindowPlace>,
    /// The browser's own pages whose data and search live in app-wide objects, up in this window.
    pub(super) pages_up: Vec<InternalPage>,
    /// The restored front tab waits for another window's extensions before it wakes.
    pub(super) wake_due: bool,
    /// A switch of the front tab that the window may show as a slide (look 9.14C): from, to. Set when the new tab's
    /// view was shown at once on a live page; taken by the window ([`Shell::take_switch`]).
    pub(super) switch: Option<(String, String)>,
    /// The tab the walk started from was left (and its picture asked for); the tabs a walk only passes through
    /// are not (their view had no time to draw).
    pub(super) walk_left: bool,
    pub(super) find: FindBar,
    pub(super) tabs: TabModel,
    /// The page area (device pixels).
    pub(super) bounds: PhysRect,
    pub(super) sidebar: SidebarMode,
    pub(super) drag: TabDrag,
    /// The tab ids in order when the carry was pressed: the carry's lanes and slot are in terms of that list.
    pub(super) drag_ids: Vec<String>,
    /// The held row's drag beside the carry, and the held gap of a split.
    pub(super) carried: Option<drag::Carried>,
    /// A tab carried over this window from another one.
    pub(super) incoming: Option<drag::Incoming>,
    /// Downloads that started or ended well from this window: its toast follows the count.
    pub(super) toasts: u64,
    /// The window asks whether to close with its downloads under way, and the person said yes (`private.rs`).
    pub(super) close_ask: bool,
    pub(super) close_sure: bool,
    pub(super) gap_drag: Option<drag::GapDrag>,
    /// The tab the menu is open for.
    pub(super) menu: Option<String>,
    /// The tabs whose views are shown now.
    pub(super) shown: BTreeSet<String>,
    /// The last [`Shell::sync_panes`] showed more than one pane.
    pub(super) split_up: bool,
    /// The tab whose page is in full screen: in a split it covers the page area and the other panes hide.
    pub(super) full: Option<String>,
    /// F11's full screen: the window covers its monitor and the bars are hidden.
    pub(super) browser_full: bool,
    /// The tab whose page takes the keys once its view exists (the first tab, a pop-up's tab).
    pub(super) focus_when_ready: Option<String>,
    /// The same for a tab that came to the front by itself: only when the keys are free by then
    /// ([`UiAct::KeysIfFree`]).
    pub(super) ready_if_free: Option<String>,
    /// A web tab that took the front from a page tab: its view shows once the window has drawn the page area
    /// without that page ([`Shell::reveal`]).
    pub(super) reveal: Option<Reveal>,
    /// A new tab page that waits unseen for its first paint (`hold.rs`).
    pub(super) hold: Option<super::hold::Hold>,
    /// An overlay waits for that page: the tick covers the page area once it may.
    pub(super) overlay_held: bool,
    /// Views of closed tabs still on the screen while the next one paints.
    pub(super) closing: Vec<String>,
    /// Views of closed tabs that were just hidden, and when: they are closed a moment later (`hold.rs`).
    pub(super) leaving: Vec<(String, Instant)>,
    /// The new tab page made ahead of its tab (`spare.rs`).
    pub(super) spare: Option<super::spare::Spare>,
    /// A spare just taken for a tab, whose view waits for its page's frame (`spare.rs`).
    pub(super) taken: Option<(String, Instant)>,
    /// No spare is made before this (`spare.rs`).
    pub(super) spare_after: Option<Instant>,
    pub(super) air: Airspace,
    pub(super) popup: PageState,
    /// The bookmark the menu is open for.
    pub(super) bookmark_menu: Option<i64>,
    /// The toolbar tool whose right-click menu is open (PR 30).
    pub(super) tool_menu: Option<crate::toolbar::Tool>,
    /// The address field's open menu: a permission icon's, or the site card.
    pub(super) site_menu: Option<super::site::SitePanel>,
    /// The settings page is open over the page area (PR 24).
    pub(super) settings_open: bool,
    /// The first-run setup page is open over the page area (look H4).
    pub(super) setup_open: bool,
    pub(super) bookmarks_open: bool,
    /// The toolbar popup: its tab, its entry and the button it hangs under.
    pub(super) ext_popup: Option<(String, String, PhysRect)>,
    /// The open toolbar popup's size, zoom and whether it shows yet (PR 17).
    pub(super) popup_fit: Option<PopupFit>,
    /// The popup just showed and is to take the keys (the window hands them over, [`Shell::take_popup_focus`]).
    pub(super) popup_focus_due: bool,
    /// The centered address bar (PR 13).
    pub(super) omni: Omni,
    /// The tile whose home the open bar changes.
    pub(super) home_edit: Option<String>,
    /// The tile whose icon is being picked.
    pub(super) icon_edit: Option<String>,
    /// The quick message bar (Ctrl+Space, docs/quick-message.md): open, closed, or fading out (or pinching to a dot
    /// after a send), as the centered bar. It is drawn in a window of its own over the live page
    /// (`quick_window.rs`): only a background set to Blur or Both needs the page's still (`quick_still`).
    pub(super) quick: Omni,
    pub(super) quick_still: bool,
    /// An element of the page is being picked for the bar, and the bar that opens next comes back from that (`pick.rs`).
    pub(super) pick: Option<super::pick::Pick>,
    pub(super) pick_back: bool,
    /// The view hid with no cover since the window last asked ([`Shell::take_uncovered_hide`]).
    pub(super) uncovered_hide: bool,
    /// The bubble for an extension just added, and when it showed (PR 14).
    pub(super) bubble: Option<(String, Instant)>,
    /// The window's scale (device pixels per logical pixel), for the popup's size.
    pub(super) ui_scale: f32,
    /// The radius of its pages' corners, in device pixels ([`Shell::set_page_corners`]).
    pub(super) page_corners: f64,
    /// The browser's own pages open as tabs, one tab per page (Max, 2026-12-12).
    pub(super) app_tabs: AppTabs<AppPage>,
    /// The person typed in the address field while an internal page was up: Enter on the page's name is then a
    /// search, not the page's own name (cleared when a page closes or opens, and on Escape).
    pub(super) typed_over_page: bool,
    /// The blank tab whose view is hidden under the new tab page, or that was kept from showing by it (the view
    /// shows again, through [`Shell::reveal`], once the tab leaves the blank page).
    pub(super) newtab_hidden: Option<String>,
    /// The list shows another room's tabs since the window last asked: its rows do not move there one by one.
    pub(super) room_switched: bool,
    /// The link popup over the front tab (`glance.rs`).
    pub(super) glance: Option<super::glance::Glance>,
}

impl WinState {
    /// A window with no tabs; its tab ids come from the app's counter.
    pub(super) fn new(ids: &Ids) -> Self {
        Self {
            private: ids.is_private(),
            close_ask: false,
            close_sure: false,
            hwnd: 0,
            place: None,
            pages_up: Vec::new(),
            wake_due: false,
            find: FindBar::default(),
            tabs: TabModel::with_ids(ids.clone()),
            bounds: PhysRect::default(),
            sidebar: SidebarMode::default(),
            drag: TabDrag::new(Axis::Y),
            drag_ids: Vec::new(),
            carried: None,
            incoming: None,
            toasts: 0,
            gap_drag: None,
            menu: None,
            shown: BTreeSet::new(),
            split_up: false,
            full: None,
            browser_full: false,
            focus_when_ready: None,
            ready_if_free: None,
            reveal: None,
            hold: None,
            overlay_held: false,
            closing: Vec::new(),
            leaving: Vec::new(),
            spare: None,
            spare_after: None,
            taken: None,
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
                asked_tabs: Vec::new(),
                parts: BTreeMap::new(),
                still: None,
                still_gen: 0,
            },
            popup: PageState::default(),
            bookmark_menu: None,
            tool_menu: None,
            site_menu: None,
            settings_open: false,
            setup_open: false,
            bookmarks_open: false,
            ext_popup: None,
            popup_fit: None,
            popup_focus_due: false,
            switch: None,
            walk_left: false,
            omni: Omni::Closed,
            home_edit: None,
            icon_edit: None,
            quick: Omni::Closed,
            quick_still: false,
            pick: None,
            pick_back: false,
            uncovered_hide: false,
            bubble: None,
            ui_scale: 1.0,
            page_corners: 0.0,
            app_tabs: AppTabs::new(),
            typed_over_page: false,
            newtab_hidden: None,
            room_switched: false,
            glance: None,
        }
    }
}

impl Shell {
    /// Makes `id` the window the calls act on. False: there is no such window (a late callback of one that is
    /// gone), and nothing changes.
    pub fn select(&mut self, id: WinId) -> bool {
        if id == self.win_id {
            return true;
        }
        let Some(next) = self.parked.remove(&id) else {
            return false;
        };
        let last = std::mem::replace(&mut self.win, next);
        self.parked
            .insert(std::mem::replace(&mut self.win_id, id), last);
        if self.win.hwnd != 0 {
            self.web.set_parent(self.win.hwnd);
        }
        true
    }

    /// The window that has the tab `tab` (None: no window's list has it).
    pub fn window_of(&self, tab: &str) -> Option<WinId> {
        let has = |w: &WinState| {
            w.tabs.get_any(tab).is_some()
                || w.spare.as_ref().is_some_and(|s| s.tab == tab)
                || w.glance.as_ref().is_some_and(|g| g.tab == tab)
        };
        if has(&self.win) {
            return Some(self.win_id);
        }
        self.parked.iter().find(|(_, w)| has(w)).map(|(id, _)| *id)
    }
}
