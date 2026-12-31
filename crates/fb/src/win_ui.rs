//! One window's glue (step 3 of the tab drag plan): the Slint window, its models, timers, overlay windows and its own
//! terminal. [`Ctl`] keeps one [`WinUi`] per window, beside the shell's [`crate::shell::WinId`] state, and every
//! call acts on the selected one.

use std::path::Path;

use super::*;

pub(crate) struct WinUi {
    pub(crate) app: slint::Weak<AppWindow>,
    /// The window has Mica behind it.
    pub(crate) mica: bool,
    /// Where the pointer was at the last drag's release, screen pixels.
    pub(crate) dropped: Option<(i32, i32)>,
    /// Where the window stood at the last look.
    pub(crate) moved_to: Option<slint::PhysicalPosition>,
    pub(crate) hwnd: isize,
    /// The sidebar's rows, kept as one model so a row's own state (a press, a hover) lives through an update.
    pub(crate) rows: Rc<slint::VecModel<TabRow>>,
    /// Tab row motion (look G1): the state, the ghost rows' model, the rows as the last sync gave them (a frame
    /// steps on those), each row's last data by id (a closed tab's ghost is drawn from it) and the frame timer.
    pub(crate) tab_motion: tab_motion::TabMotion,
    pub(crate) drag_ui: drag_glue::DragUi,
    pub(crate) tab_ghosts: Rc<slint::VecModel<GhostRow>>,
    pub(crate) tab_ins: Vec<tab_motion::RowIn>,
    pub(crate) tab_cache: HashMap<String, TabRow>,
    pub(crate) tab_timer: slint::Timer,
    /// The tab switch's slide (look G2, 9.14C): the old tab's picture over the page area, its 16 ms step, the
    /// setting ("Tab switch effect", on by default) with its file, and why the last switch slid or did not (for
    /// the e2e's state).
    pub(crate) tab_slide: Option<tab_slide::Running>,
    pub(crate) tab_slide_timer: slint::Timer,
    pub(crate) tab_slide_last: String,
    /// The pages' lists, each kept as one model, so a row's own state (a hover, a press, a bar's or a switch's
    /// motion) lives through an update: changed rows are set in place ([`set_rows`]).
    pub(crate) download_model: Rc<slint::VecModel<DownloadItem>>,
    pub(crate) ext_model: Rc<slint::VecModel<ExtRowItem>>,
    /// The toolbar's extension buttons: set in place, so a popup opening does not make new buttons under the
    /// pointer (their hover would start a tooltip, whose still closed the popup again, PR 14).
    pub(crate) ext_button_model: Rc<slint::VecModel<ExtButtonItem>>,
    pub(crate) history_model: Rc<slint::VecModel<HistRow>>,
    pub(crate) bookmark_model: Rc<slint::VecModel<BookmarkItem>>,
    /// The decoded still, by its count.
    pub(crate) still: (u64, Option<still_cover::Picture>),
    /// The bars' backgrounds and the blurred still (`backdrop_glue`).
    pub(crate) backdrop: backdrop_glue::BackdropUi,
    /// The new tab page: its background, tiles and picture (`newtab_glue`).
    pub(crate) newtab: newtab_glue::NewTabUi,
    pub(crate) setup_art: setup_glue::SetupArt,
    /// The window's arrangement (`window_look`).
    pub(crate) window_look: window_look::WindowLookUi,
    /// The settings page was open at the last sync (`default_glue`).
    pub(crate) settings_seen: bool,
    /// The tooltip asked for: its text and the box it belongs to.
    pub(crate) tip_want: Option<(String, f32, f32, f32, f32)>,
    pub(crate) tip_timer: slint::Timer,
    /// The tooltip's own window while one shows (PR 23, [`tip_window`]): above the page's view, so the page stays live.
    pub(crate) tip_window: Option<tip_window::TipWindow>,
    /// The last look found the keys here though they were said to be away (`Ctl::keys_came_unsaid`).
    pub(crate) keys_unsaid: bool,
    /// A page in full screen: the window's mode and the banner (`page_full`).
    pub(crate) full: page_full::FullUi,
    /// The link popup's picture on its way out (`glance_fade`), and its steps.
    pub(crate) glance_fade: Option<glance_fade::Fade>,
    pub(crate) glance_timer: slint::Timer,
    /// The popup whose way in has begun.
    pub(crate) glance_in: Option<String>,
    /// The page area's click guard while the shown view waits for its still ([`click_guard`]).
    pub(crate) click_guard: Option<click_guard::ClickGuard>,
    /// The glow around the page while Claude works and Claude's pointer (PR 25, [`glow_window`]), made at the first
    /// glow; its frames (about 60 a second, only while it shows); whether the windows could not be made.
    pub(crate) glow_win: Option<glow_window::GlowWindows>,
    pub(crate) glow_timer: slint::Timer,
    pub(crate) glow_failed: bool,
    /// The glow's model frames (shown or not).
    pub(crate) glow_frames: u64,
    /// The centered bar's fade-out (PR 13): its end brings the live page back.
    /// The centered bar's own window over the live page (`omni_window`).
    pub(crate) owin: omni_window::OmniWin,
    /// The downloads popup (`downloads_popup.rs`).
    pub(crate) dpop: downloads_popup::DlPop,
    /// The restore card's window (`crash_window.rs`).
    pub(crate) cwin: crash_window::CrashWin,
    /// The Ctrl+Tab switcher (`switcher_glue.rs`).
    pub(crate) sw: switcher_glue::Switcher,
    /// The tab, bookmark and tool menus' own window over the live page (`menu_window.rs`).
    pub(crate) menu_win: menu_window::MenuWin,
    /// The quick message bar (Ctrl+Space, `quick_glue`): its motion out, the send's Enter, a held text, the cards.
    pub(crate) quick: quick_glue::QuickUi,
    /// The quick message key: its row on the settings page and the key Windows hands the window in front.
    pub(crate) quick_keys: quick_key_glue::QuickKeyUi,
    /// The sidebar's key: its row on the settings page.
    pub(crate) side_key: crate::side_key_glue::SideKeyUi,
    /// The corner card's window (`card_glue`): the quick message's replies, questions and notices.
    pub(crate) card: card_glue::CardUi,
    /// The quick message bar's own window over the live page (`quick_window`).
    pub(crate) qwin: quick_window::QuickWin,
    /// The quick message bar's agent and model pickers (docs/quick-message.md 2.7).
    pub(crate) picker: quick_picker::Picker,
    /// The send dot after a quick message (`quick_dot`).
    pub(crate) qdot: quick_dot::DotUi,
    /// The tab in front at the last sync: when it changes, the address field shows the new tab's address.
    pub(crate) front: Option<String>,
    /// `window.json`, the window's last normal bounds, and the state last handed to the store.
    pub(crate) window_store: Arc<WindowStateStore>,
    pub(crate) normal: NormalBounds,
    pub(crate) window_saved: Option<WindowState>,
    /// The records' rows as last handed to the window (set again only when they change).
    pub(crate) shown: Shown,
    /// Where the bookmark menu opens (logical pixels, window coordinates).
    pub(crate) bookmark_menu_at: (f32, f32),
    /// Where an address field permission icon's menu was asked for.
    pub(crate) site_menu_at: (f32, f32),
    /// The downloads list's count as last handed to the window.
    pub(crate) downloads_shown: Option<(u64, downloads::Shown)>,
    /// The still's cover while the page's view hides (PR 15, [`still_cover`]), its timer, and when covers were
    /// shown and went (wall clock ms, and why), for the e2e.
    pub(crate) cover: Option<still_cover::Cover>,
    pub(crate) cover_timer: Rc<slint::Timer>,
    pub(crate) cover_log: Vec<serde_json::Value>,
    /// The frame around the shown toolbar popup (PR 17, [`popup_frame`]): rounded corners, border, shadow.
    pub(crate) popup_frame: Option<popup_frame::Frame>,
    /// The shield page's lists line as last handed to the window.
    pub(crate) shield_lists: String,
    /// The terminal panel (PR 8): nothing of it exists before the first Ctrl+`.
    pub(crate) term: term_glue::TermUi,
    /// The toolbar's pins and its right-click menu (PR 30).
    pub(crate) toolbar: toolbar_glue::ToolbarUi,
    /// The foot dock's list and tiles (2026-12-17): the tools it holds are not in the toolbar.
    pub(crate) dock: foot_dock_glue::DockUi,
    /// The rooms as last handed to the window (docs/rooms.md).
    pub(crate) rooms: rooms_glue::RoomsUi,
    /// The tiles as last handed to the window (docs/tiles.md).
    pub(crate) tiles: tiles_glue::TilesUi,
    pub(crate) icon_pick: Option<crate::icon_picker::Picker>,
    /// The extensions' page and buttons as last handed to the window (their generation and popup).
    pub(crate) ext_shown: Option<(u64, Option<String>)>,
    /// The dialog's card as last shown, with the extensions' generation it was of.
    pub(crate) dialog_shown: Option<(u64, Option<crate::extensions::DialogView>)>,
    /// The sidebar's slide (PR 11): its width, eased frame by frame, on the clock that starts at `slide_t0`.
    pub(crate) slide: side_slide::SideSlide,
    pub(crate) slide_t0: Instant,
    /// Steps the slide when no frame comes (a window that is not drawn); frames step it otherwise.
    pub(crate) slide_timer: slint::Timer,
    /// The e2e holds the slide at an offset for a check: no frame moves it until released.
    pub(crate) slide_held: bool,
    /// The steps of the last slide, for the e2e: by a frame, by the fallback tick, and how many of them showed a
    /// width strictly between the two rests.
    pub(crate) slide_steps: SlideSteps,
}

impl WinUi {
    /// The glue of one window: its models are set on `app`.
    pub(crate) fn new(
        app: &AppWindow,
        hwnd: isize,
        profile: &Path,
        e2e: bool,
        window_store: Arc<WindowStateStore>,
    ) -> Self {
        let rows = Rc::new(slint::VecModel::<TabRow>::default());
        app.set_rows(slint::ModelRc::from(Rc::clone(&rows)));
        let tab_ghosts = Rc::new(slint::VecModel::<GhostRow>::default());
        app.set_tab_ghosts(slint::ModelRc::from(Rc::clone(&tab_ghosts)));
        let download_model = Rc::new(slint::VecModel::<DownloadItem>::default());
        app.set_download_rows(slint::ModelRc::from(Rc::clone(&download_model)));
        let ext_model = Rc::new(slint::VecModel::<ExtRowItem>::default());
        app.set_ext_rows(slint::ModelRc::from(Rc::clone(&ext_model)));
        let ext_button_model = Rc::new(slint::VecModel::<ExtButtonItem>::default());
        app.set_ext_buttons(slint::ModelRc::from(Rc::clone(&ext_button_model)));
        let history_model = Rc::new(slint::VecModel::<HistRow>::default());
        app.set_history_rows(slint::ModelRc::from(Rc::clone(&history_model)));
        let bookmark_model = Rc::new(slint::VecModel::<BookmarkItem>::default());
        app.set_bookmarks(slint::ModelRc::from(Rc::clone(&bookmark_model)));
        let quick_keys = quick_key_glue::QuickKeyUi::new(profile);
        Self {
            app: app.as_weak(),
            mica: false,
            dropped: None,
            moved_to: None,
            hwnd,
            rows,
            download_model,
            ext_model,
            ext_button_model,
            history_model,
            bookmark_model,
            still: (0, None),
            tip_want: None,
            tip_timer: slint::Timer::default(),
            tip_window: None,
            keys_unsaid: false,
            full: page_full::FullUi::default(),
            glance_fade: None,
            glance_timer: slint::Timer::default(),
            glance_in: None,
            click_guard: None,
            glow_win: None,
            glow_timer: slint::Timer::default(),
            glow_failed: false,
            glow_frames: 0,
            owin: omni_window::OmniWin::new(),
            dpop: downloads_popup::DlPop::new(),
            cwin: crash_window::CrashWin::new(),
            sw: switcher_glue::Switcher::new(),
            menu_win: menu_window::MenuWin::default(),
            quick: quick_glue::QuickUi::new(),
            quick_keys,
            side_key: crate::side_key_glue::SideKeyUi::new(profile),
            card: card_glue::CardUi::new(),
            qwin: quick_window::QuickWin::new(),
            picker: quick_picker::Picker::new(profile, e2e),
            qdot: quick_dot::DotUi::new(),
            front: None,
            window_store,
            normal: NormalBounds::new(),
            window_saved: None,
            shown: Shown::default(),
            bookmark_menu_at: (0.0, 0.0),
            site_menu_at: (0.0, 0.0),
            downloads_shown: None,
            cover: None,
            cover_timer: Rc::new(slint::Timer::default()),
            cover_log: Vec::new(),
            popup_frame: None,
            shield_lists: String::new(),
            term: term_glue::TermUi::new(profile),
            backdrop: backdrop_glue::BackdropUi::new(profile),
            newtab: newtab_glue::NewTabUi::new(profile, e2e),
            setup_art: setup_glue::SetupArt::new(e2e),
            window_look: window_look::WindowLookUi::new(profile),
            settings_seen: false,
            toolbar: toolbar_glue::ToolbarUi::new(profile),
            dock: foot_dock_glue::DockUi::new(profile),
            rooms: rooms_glue::RoomsUi::default(),
            tiles: tiles_glue::TilesUi::default(),
            icon_pick: None,
            ext_shown: None,
            dialog_shown: None,
            tab_motion: tab_motion::TabMotion::default(),
            drag_ui: crate::drag_glue::DragUi::new(),
            tab_ghosts,
            tab_ins: Vec::new(),
            tab_cache: HashMap::new(),
            tab_timer: slint::Timer::default(),
            tab_slide: None,
            tab_slide_timer: slint::Timer::default(),
            tab_slide_last: String::new(),
            slide: side_slide::SideSlide::default(),
            slide_t0: Instant::now(),
            slide_timer: slint::Timer::default(),
            slide_held: false,
            slide_steps: SlideSteps::default(),
        }
    }
}

impl Ctl {
    /// Makes `id` the window the calls act on, here and in the shell. False: there is no such window (a late
    /// callback of one that is gone), and nothing changes.
    pub(crate) fn select(&mut self, id: WinId) -> bool {
        if id == self.win_id {
            return true;
        }
        if !self.parked.contains_key(&id) || !self.shell.select(id) {
            return false;
        }
        if let Some(next) = self.parked.remove(&id) {
            let last = std::mem::replace(&mut self.win, next);
            self.parked
                .insert(std::mem::replace(&mut self.win_id, id), last);
        }
        true
    }
}
