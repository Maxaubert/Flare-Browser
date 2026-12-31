//! Extensions, the store bridge and the toolbar's tool menu.

use super::popup::EXT_WINDOW_CSS;
use super::*;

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

/// The address of a page inside an extension.
pub fn extension_url(id: &str, page: &str) -> String {
    format!("chrome-extension://{id}/{}", page.trim_start_matches('/'))
}

impl Shell {
    // ---- extensions ----

    pub fn exts(&self) -> &Extensions {
        &self.exts
    }

    /// Hands the engine what the extensions asked of it.
    pub(super) fn flush_ext(&mut self) {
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
    pub(super) fn settled(&mut self) {
        self.settle_at = None;
        if self.ext.is_none() && !self.standby {
            self.release_held();
        }
    }

    /// The first tab waits for [`Shell::leave_standby`], on an empty page. Before the restore.
    pub fn stand_by(&mut self) {
        self.standby = true;
    }

    /// The window shows: the first tab goes to its address, or does once the extensions have settled.
    pub fn leave_standby(&mut self) {
        self.standby = false;
        if self.settle_at.is_none() {
            self.settled();
        }
    }

    /// The waiting copy's tick: only the extensions' time-out. True while they settle.
    pub fn standby_tick(&mut self, now: Instant) -> bool {
        let late = |at| now.saturating_duration_since(at) >= EXT_TIMEOUT;
        if self.settle_at.is_some_and(late) {
            self.exts.give_up();
            self.settled();
        }
        self.settle_at.is_some()
    }

    /// What the extensions' thread is to do now (taken, so each is done once).
    pub fn take_ext_jobs(&mut self) -> Vec<ExtJob> {
        self.exts.take_jobs()
    }

    /// The extensions' thread answered.
    pub fn ext_done(&mut self, done: ExtDone) -> Vec<UiAct> {
        let back = self.win_id;
        self.select(self.dialog_win);
        let before = self.exts.dialog();
        self.exts.on_done(done);
        self.flush_ext();
        // The dialog may have closed (the same version was there already).
        self.follow_overlay(Instant::now());
        // A dialog that changed (getting ready to the prompt, or to why it failed) keeps the keys: Escape cancels.
        let after = self.exts.dialog();
        let changed = after.is_some() && after != before;
        self.select(back);
        if changed {
            vec![UiAct::FocusDialog]
        } else {
            Vec::new()
        }
    }

    /// An install or a remove ended in the engine: the bubble shows for a new extension, and the store's pages
    /// read Add or Remove again.
    pub(super) fn exts_changed(&mut self) {
        // The bubble and the dialog belong to the window the install was asked in, not to the one used last.
        let back = self.win_id;
        if let Some(added) = self.exts.take_added() {
            self.select(self.dialog_win);
            self.win.bubble = Some((added.name, Instant::now()));
        }
        // The bubble may have come, or a remove question may have closed (its extension went another way): the
        // page follows.
        self.follow_overlay(Instant::now());
        self.select(self.dialog_win);
        self.follow_overlay(Instant::now());
        self.select(back);
        self.tell_store_pages();
    }

    /// The added bubble ends before its time: a click on it or on the page's still, a key, a toolbar button. The
    /// page it covered comes back live.
    pub fn dismiss_bubble(&mut self) {
        if self.win.bubble.take().is_some() {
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
        if self.win.private {
            return Vec::new();
        }
        self.dialog_win = self.win_id;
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
        if self.win.private {
            return Vec::new();
        }
        let Some(home) = self.store.as_ref().and_then(|s| s.home.clone()) else {
            return Vec::new();
        };
        // The page is not closed first: that would show the tab under it live for a moment before the new one
        // comes (Max's flash, PR 14). The new tab in front closes it (`front_changed`), straight to the store.
        let id = self.new_tab(&home, Place::End, true);
        self.win.focus_when_ready = Some(id);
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
    pub(super) fn on_store_bridge(&mut self, tab: &str, context: i64, payload: &str) -> Vec<UiAct> {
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
                if is_private(tab) {
                    self.dialog_win = self.win_id;
                    self.exts.refuse_private();
                } else if self.exts.has(&id) {
                    self.dialog_win = self.win_id;
                    self.exts.ask_remove(&id);
                } else {
                    self.dialog_win = self.win_id;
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
    pub(super) fn is_store_url(&self, url: &str) -> bool {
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
        // The page shows them in its button: a private one is told of none.
        let ids: Vec<&str> = (self.exts.registry().entries.iter())
            .filter(|_| !is_private(tab))
            .map(|e| e.id.as_str())
            .collect();
        let js = format!(
            "globalThis.__fbStore && globalThis.__fbStore({})",
            serde_json::to_string(&ids).unwrap_or_else(|_| "[]".into())
        );
        self.web.bridge_reply(tab, context, &js);
    }

    /// Every store page is told what is installed now (an install or a remove ended).
    pub(super) fn tell_store_pages(&mut self) {
        let tabs: Vec<String> = self.store_tabs.keys().cloned().collect();
        for tab in tabs {
            if self.win.tabs.get_any(&tab).is_some() {
                self.tell_store_page(&tab);
            } else {
                self.store_tabs.remove(&tab);
            }
        }
    }

    /// The dialog's yes ("Add extension", "Remove"), or its Cancel (Escape too). The question before a close has the
    /// dialog's card too, and goes first.
    pub fn ext_dialog(&mut self, yes: bool) -> Vec<UiAct> {
        if self.win.close_ask {
            return self.answer_close(yes);
        }
        if !self.exts.dialog_open() {
            return Vec::new();
        }
        if yes && self.win.private {
            // Its own window closed under it.
            self.exts.dialog_cancel();
            self.exts.refuse_private();
        } else if yes {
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

    /// The id of the page's row at `index`. None in a private window: the page only shows what there is (its changes go
    /// through a page of the person's own profile, and there may be none).
    fn ext_row(&self, index: usize) -> Option<String> {
        if self.win.private {
            return None;
        }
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
            self.close_popups_of(&id, "its extension was removed");
            self.exts.remove(&id);
            self.flush_ext();
        }
    }

    /// Closes the toolbar popup of the extension `entry` in every window that has it open.
    pub(super) fn close_popups_of(&mut self, entry: &str, why: &str) {
        let back = self.win_id;
        for win in self.windows() {
            if self.select(win)
                && self
                    .win
                    .ext_popup
                    .as_ref()
                    .is_some_and(|(_, e, _)| e == entry)
            {
                self.close_ext_popup(why);
            }
        }
        self.select(back);
    }

    /// The window the extensions' dialog shows in.
    pub fn dialog_window(&self) -> WinId {
        self.dialog_win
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
        self.win.focus_when_ready = Some(id);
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
        // An extension acts on the front tab: the popup over it ends first.
        self.close_glance();
        let reopen = !self.popup_waits()
            && (self.win.ext_popup.as_ref()).is_some_and(|(_, id, _)| *id == button.id);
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
        self.win.popup = PageState {
            url: url.clone(),
            ..PageState::default()
        };
        // It opens at the default size; it shows once its page has said its own size (PR 17).
        let place = popup_place(
            anchor,
            self.win.bounds,
            (POPUP_W as u32, POPUP_H as u32),
            self.win.ui_scale,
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
            self.win.bounds.x,
            self.win.bounds.y,
            self.win.bounds.w,
            self.win.bounds.h,
            self.win.ui_scale
        ));
        self.win.ext_popup = Some((tab.clone(), button.id, anchor));
        let now = Instant::now();
        self.win.popup_fit = Some(PopupFit {
            window: false,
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
            waiting_box(self.win.ui_scale, place.zoom),
            true,
        );
        if place.zoom < 1.0 {
            self.web.set_view_zoom(&Slot::overlay(&tab), place.zoom);
        }
        Vec::new()
    }

    /// A window at an extension's page was asked for ([`WebEvent::ExtensionWindow`]; Bitwarden's "Unlock account"): it
    /// opens as the extension's popup does, at the top right of the page in front. Only for the page the extension has
    /// as its popup. The view is the engine's to send there or not, and shows only once its page has loaded: a web
    /// page's request gets that far too, and no further.
    pub(super) fn ext_window(&mut self, url: &str, ask: u64) {
        let page = |u: &str| u.split(['?', '#']).next().unwrap_or_default().to_string();
        let wanted = page(url);
        let entry = (self.exts.registry().entries.iter())
            .map(|e| e.id.clone())
            .find(|id| self.exts.popup_url(id).is_some_and(|u| page(&u) == wanted));
        let front = self.active().map(str::to_string);
        let (Some(entry), Some(tab)) = (entry, front) else {
            self.note_popup("no-window: not an extension's popup page".to_string());
            self.web.answer_extension_window(ask, None);
            return;
        };
        // One that does not show (its page never came, or not yet) is no reason to refuse the next.
        if self.popup_waits() {
            self.close_ext_popup("asked for again");
        }
        // An open popup stays: a web page could close it by asking.
        let why = if self.win.private {
            Some("a private window")
        } else if self.exts.dialog_open() {
            Some("the dialog is open")
        } else if self.app_page_of(&tab).is_some() {
            Some("a page tab is in front")
        } else if self.win.ext_popup.is_some() {
            Some("a popup is open")
        } else {
            None
        };
        if let Some(why) = why {
            self.note_popup(format!("no-window: {why}"));
            self.web.answer_extension_window(ask, None);
            return;
        }
        self.close_menu();
        self.close_bookmark_menu();
        self.end_suggest();
        self.dismiss_bubble();
        let area = self.win.bounds;
        let scale = self.win.ui_scale;
        let anchor = PhysRect {
            x: area.right() - (12.0 * scale) as i32,
            y: area.y,
            w: 0,
            h: 0,
        };
        let place = popup_place(anchor, area, EXT_WINDOW_CSS, scale);
        self.note_popup(format!(
            "window for {entry} (out of sight until its page is there)"
        ));
        self.win.popup = PageState {
            url: url.to_string(),
            ..PageState::default()
        };
        self.win.ext_popup = Some((tab.clone(), entry, anchor));
        let now = Instant::now();
        self.win.popup_fit = Some(PopupFit {
            window: true,
            wish: None,
            place,
            shown: false,
            loaded: false,
            opened: now,
            changed: now,
        });
        // Its own size from the start, out of sight.
        let r = place.rect;
        let waits = PhysRect {
            x: -r.w,
            y: -r.h,
            ..r
        };
        let slot = Slot::overlay(&tab);
        self.web.open_view(&slot, url, waits, true);
        if place.zoom < 1.0 {
            self.web.set_view_zoom(&slot, place.zoom);
        }
        self.web.answer_extension_window(ask, Some(&tab));
    }

    // ---- the extension probe ----

    /// Runs one of the e2e's scripts in the tab in front (`overlay` false) or the probe's popup; its answer
    /// is kept by id.
    pub fn run_script(&mut self, overlay: bool, id: u64, js: &str) {
        if overlay {
            let tab = match &self.win.ext_popup {
                Some((t, _, _)) => t.clone(),
                None => self.ext_tab.clone().unwrap_or_default(),
            };
            self.web.run_view_script(&Slot::overlay(&tab), id, js);
        } else {
            let tab = self.shown_tab().unwrap_or_default().to_string();
            self.web.run_view_script(&Slot::page(&tab), id, js);
        }
    }

    /// Calls a DevTools Protocol method of the tab `tab` (None: the one in front) for the e2e (a click the page sees as the
    /// person's); the answer is kept by id with the scripts'.
    pub fn run_cdp(&mut self, tab: Option<&str>, id: u64, method: &str, params: &str) {
        let tab = tab.or(self.shown_tab()).unwrap_or_default().to_string();
        self.web.cdp(&tab, id, method, params);
    }

    pub(super) fn keep_answer(&mut self, id: u64, result: Result<String, String>) {
        self.scripts.insert(id, result);
        // Only the newest answers are kept: the state is written on every event.
        while self.scripts.len() > SCRIPTS_KEPT {
            self.scripts.pop_first();
        }
    }

    /// The probe tab's view exists: the extension is added now, if there is one.
    pub(super) fn ask_extension(&mut self) {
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
    pub(super) fn release_held(&mut self) {
        if let (Some(url), Some(tab)) = (self.held_url.take(), self.hold_tab.take()) {
            if let Some(p) = self.pages.get_mut(&tab) {
                p.url = url.clone();
            }
            self.web.navigate(&tab, &url);
        }
    }

    /// The engine answered for the extension: the page goes to its address. A late answer (after the
    /// time-out) still says what became of the extension.
    pub(super) fn extension_answered(&mut self, result: Result<LoadedExtension, String>) {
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

    /// A right click on a toolbar tool (PR 30): its menu, over the live page.
    pub fn open_tool_menu(&mut self, tool: crate::toolbar::Tool) {
        self.close_menu();
        self.win.bookmark_menu = None;
        self.win.site_menu = None;
        self.end_suggest();
        self.menu_opens();
        self.win.tool_menu = Some(tool);
        self.follow_overlay(Instant::now());
    }

    /// The open menu shows `tool`'s rows now, in the same place.
    pub fn swap_tool_menu(&mut self, tool: crate::toolbar::Tool) {
        if let Some(open) = self.win.tool_menu.as_mut() {
            *open = tool;
        }
    }

    /// The toolbar's menu closes (a press outside it or a pick).
    pub fn close_tool_menu(&mut self) {
        if self.win.tool_menu.take().is_some() {
            self.follow_overlay(Instant::now());
        }
    }

    /// The tool whose menu is open.
    pub fn tool_menu(&self) -> Option<&crate::toolbar::Tool> {
        self.win.tool_menu.as_ref()
    }

    /// A row of the toolbar's menu: the menu closes, and the tool and what to do are handed back (the pins are the
    /// window's to keep).
    pub fn tool_menu_pick(
        &mut self,
        item: usize,
    ) -> Option<(crate::toolbar::Tool, crate::toolbar::MenuAct)> {
        let tool = self.win.tool_menu.clone()?;
        let act = crate::toolbar::menu(&tool).get(item).map(|(a, _)| *a);
        // These two show a list in the menu's place, or keep it up.
        use crate::toolbar::MenuAct;
        if !matches!(act, Some(MenuAct::ManageToolbar | MenuAct::Toggle(_))) {
            self.close_tool_menu();
        }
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
}
