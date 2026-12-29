//! The engine's events, placing, the tick and the close.

use super::*;

impl Shell {
    // ---- the window ----

    /// The page area moved or changed size: the view in front follows, and the probe's popup with it.
    /// Hidden tabs are placed when they come to the front.
    pub fn place(&mut self, bounds: PhysRect) {
        if bounds == self.win.bounds {
            return;
        }
        self.win.bounds = bounds;
        self.end_hold("resized");
        // A page tab has no view to place; the web tab in front next is placed when it comes.
        for (id, area) in self.panes() {
            if self.has_view(&id) {
                self.placed.insert(id.clone(), area);
                self.web.set_bounds(&id, area);
            }
        }
        // A window that became too small for the split shows the focused pane alone, and back.
        self.sync_panes();
        self.glance_step();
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
        if let Some(r) = &mut self.win.reveal
            && self.win.tabs.active() == Some(r.tab.as_str())
        {
            r.focus = true;
            return;
        }
        if let Some(id) = self.shown_tab().map(str::to_string)
            && self.has_view(&id)
        {
            self.web.focus(&id);
        }
    }

    /// True once for each view waiting to show: the window draws, then calls [`Shell::reveal`].
    pub fn take_reveal_request(&mut self) -> bool {
        self.win
            .reveal
            .as_mut()
            .is_some_and(|r| !std::mem::replace(&mut r.asked, true))
    }

    /// The window has drawn the page area without the page tab's page: the front tab's view shows.
    pub fn reveal(&mut self) {
        let Some(r) = self.win.reveal.take() else {
            return;
        };
        if self.overlay_open() {
            return;
        }
        if self.win.tabs.active() == Some(r.tab.as_str()) && self.has_view(&r.tab) {
            self.set_shown(&r.tab, true);
            if r.focus {
                self.web.focus(&r.tab);
            }
        }
        // The other panes of a split waited with it.
        self.sync_panes();
    }

    /// The window is ending: every view and the browser go now.
    pub fn close_all(&mut self) {
        self.web.close_all();
    }

    /// The selected window's part of [`Shell::tick`].
    fn tick_window(&mut self, now: Instant) -> bool {
        let mut changed = false;
        // No picture of a view that waits unseen.
        if self.win.hold.is_none() {
            self.refresh_front_thumb(now);
        }
        if self.ntp_sync(now) {
            changed = true;
        }
        if self.spare_tick(now) {
            changed = true;
        }
        self.close_left(now);
        if self.hold_step(now) {
            changed = true;
        }
        if self.win.overlay_held && !self.overlay_waits(now) {
            self.win.overlay_held = false;
            self.follow_overlay(now);
            changed = true;
        }
        if self.newtab_sync() {
            changed = true;
        }
        if self.popup_tick(now) {
            changed = true;
        }
        if self.win.wake_due && self.hold_tab.is_none() {
            self.win.wake_due = false;
            if let Some(front) = self.active().map(str::to_string)
                && self.wake(&front, !self.overlay_open())
            {
                self.win.focus_when_ready = Some(front);
                changed = true;
            }
        }
        // The split's other panes: one that waited for the extensions wakes now.
        if self.front_in_split() {
            self.sync_panes();
        }
        if let (Phase::Capturing(t), Some(at)) = (self.win.air.phase, self.win.air.asked) {
            let waited = now.saturating_duration_since(at);
            if waited >= Duration::from_millis(CAPTURE_TIMEOUT_MS) && self.active().is_some() {
                log::info!(
                    "the page's still did not come in {} ms: hidden without one",
                    waited.as_millis()
                );
                self.stills_given_up(t);
                changed = true;
            } else if waited >= Duration::from_millis(CAPTURE_LATE_MS) && !self.win.air.late {
                // Late, not lost (PR 23): the page stays shown until it comes, never the bare page area.
                self.win.air.late = true;
                log::info!(
                    "the page's still is late ({} ms, {} x {} px): the page stays shown until it comes",
                    waited.as_millis(),
                    self.win.bounds.w,
                    self.win.bounds.h
                );
            }
        }
        let cover_wait =
            (self.win.air.cover_wait).unwrap_or(Duration::from_millis(COVER_TIMEOUT_MS));
        if let (Phase::Covering(t), Some(at)) = (self.win.air.phase, self.win.air.drawn)
            && now.saturating_duration_since(at) >= cover_wait
        {
            log::info!("the window did not take the still in time: the page hidden anyway");
            if self.hide_over_still(t, "timeout") {
                self.win.uncovered_hide = true;
                changed = true;
            }
        }
        if let Some((_, at)) = &self.win.bubble
            && now.saturating_duration_since(*at) >= BUBBLE_TIME
        {
            self.win.bubble = None;
            self.follow_overlay(now);
            changed = true;
        }
        // Last: a still held back by the e2e that goes on now is taken by the window before its own time-out runs.
        if self.release_stills(now) {
            changed = true;
        }
        changed
    }

    /// Called now and then by the window's timer: a still that did not come in time is given up on, and an
    /// extension the engine has not answered for within [`EXT_TIMEOUT`] lets the page go to its address.
    /// True when something changed.
    pub fn tick(&mut self, now: Instant) -> bool {
        // Pictures made since the last look come in; those of closed tabs go.
        let mut ids = self.win.tabs.all_ids();
        let mut used = self.win.tabs.mru().to_vec();
        for w in self.parked.values() {
            ids.extend(w.tabs.all_ids());
            used.extend_from_slice(w.tabs.mru());
        }
        self.thumbs.drain(&ids, &used);
        let back = self.win_id;
        let mut changed = self.sleep_tick(now);
        if self.media_tick(now) {
            changed = true;
        }
        if self.capture_tick(now) {
            changed = true;
        }
        for id in self.windows() {
            if self.select(id) {
                changed |= self.tick_window(now);
                self.glance_step();
            }
        }
        self.select(back);
        self.sync_link_glance();
        changed |= self.site_tick(now);
        if let Some(at) = self.asked_at
            && now.saturating_duration_since(at) >= EXT_TIMEOUT
        {
            self.asked_at = None;
            log::error!("the extension: {EXT_TIMEOUT_ERROR}");
            self.ext_state.error = Some(EXT_TIMEOUT_ERROR.to_string());
            self.release_held();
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
        changed
    }

    // ---- the engine's events ----

    /// Takes in one event of the engine. A key the page handed over may ask the window for something.
    pub fn on_event(&mut self, e: WebEvent) -> Vec<UiAct> {
        // Whichever page the engine named for it: it opens in the window selected, which is the one in front.
        if let WebEvent::ExtensionWindow { url, ask, .. } = &e {
            self.ext_window(url, *ask);
            return Vec::new();
        }
        if let WebEvent::NewTab { ask, .. } = &e {
            self.window_ask = *ask;
        }
        let tile = match &e {
            WebEvent::Title { tab, .. } | WebEvent::Favicon { tab, .. }
                if self.tiles.contains_key(tab) =>
            {
                Some(tab.clone())
            }
            _ => None,
        };
        let acts = self.take_event(e);
        if let Some(id) = tile {
            self.note_home(&id);
        }
        // Nobody's view became the window the page asked for: the page is told so, or it waits for ever.
        if let Some(ask) = self.window_ask.take() {
            self.web.answer_window(ask, None);
        }
        acts
    }

    fn take_event(&mut self, e: WebEvent) -> Vec<UiAct> {
        if self.spare_refuses(&e) || self.clear_event(&e) {
            return Vec::new();
        }
        let of_glance = |s: &Shell, tab: &str| s.glance().is_some_and(|(g, _)| g == tab);
        match &e {
            // A new window the popup's page asks for stays in the popup.
            WebEvent::NewTab { tab, url, .. } if of_glance(self, tab) => {
                let (tab, url) = (tab.clone(), url.clone());
                // A blank window to write into has no place in the popup: its page stays.
                if !url.eq_ignore_ascii_case(START_PAGE) {
                    self.go_to(&tab, &url);
                    // The page chose it.
                    if let Some(p) = self.pages.get_mut(&tab) {
                        p.own = Default::default();
                    }
                }
                return Vec::new();
            }
            WebEvent::FullScreen { tab, on } if of_glance(self, tab) => {
                self.glance_full(*on);
                return Vec::new();
            }
            // `window.close()` in the popup ends it (a sign-in's last step).
            WebEvent::Note { tab, note }
                if of_glance(self, tab) && note.kind() == fb_web::NoteKind::CloseIgnored =>
            {
                return self.glance_ends();
            }
            WebEvent::Gone { tab, .. } | WebEvent::Failed { tab, .. } if of_glance(self, tab) => {
                return self.glance_ends();
            }
            _ => {}
        }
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
                // A popup of an extension that is off or gone closes, in every window.
                if result.is_ok() && change != fb_web::ExtChange::Enabled(true) {
                    let entries: Vec<String> = self
                        .exts
                        .registry()
                        .entries
                        .iter()
                        .filter(|e| e.engine_id.as_deref() == Some(id.as_str()))
                        .map(|e| e.id.clone())
                        .collect();
                    for entry in entries {
                        self.close_popups_of(&entry, "its extension was turned off or removed");
                    }
                }
                if self.exts.on_changed(&id, change, result) {
                    self.settled();
                }
                self.flush_ext();
                self.exts_changed();
            }
            WebEvent::View { slot, event } if slot.is_panel() => return self.on_chat_event(*event),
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
            WebEvent::Cdp { id, result, .. } if (PICK_IDS..HELPER_IDS).contains(&id) => {
                self.pick_answer(id, result);
            }
            WebEvent::Cdp { id, result, .. } if (TONE_IDS..PICK_IDS).contains(&id) => {
                self.tone_done.push((id, result));
            }
            WebEvent::Cdp { id, result, .. } if (SITE_IDS..TONE_IDS).contains(&id) => {
                self.site_storage_came(id, result);
            }
            WebEvent::SiteCookies { id, result } => self.site_cookies_came(id, result),
            WebEvent::Script { id, result } if id >= OWN_SCRIPTS => self.own_answer(id, &result),
            WebEvent::Cdp { id, result, .. } if id >= OWN_SCRIPTS => {
                if !self.media_answer(id, &result) && !self.pic_answer(id, &result) {
                    self.painted(id, result.is_ok());
                }
            }
            WebEvent::Script { id, result } | WebEvent::Cdp { id, result, .. } => {
                self.keep_answer(id, result)
            }
            WebEvent::Suspended { tab, ok } => {
                // Still behind the front tab with its view, and not woken since it was asked (an answer that comes
                // after the tab was fronted and left again is old): the engine's answer counts.
                if ok
                    && self.has_view(&tab)
                    && !self.is_visible(&tab)
                    && self.sleeper.suspend_was_asked(&tab)
                {
                    self.forget_media(&tab);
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
            WebEvent::Shares { tab } => {
                if let Some(p) = self.pages.get(&tab) {
                    log::info!("a page asked to share the screen");
                    let origin = fb_web::walls::origin_of(p.address());
                    self.perms.shares(&tab, origin);
                }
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
            WebEvent::Still { tab, token, png } => match self.win.air.hold {
                // The e2e's late still (PR 23): kept back as a slow engine would.
                // Due `d` after its ask, on the clock the shell was given (the tick's `now`, a test's too).
                Some(d) => {
                    let asked = self
                        .win
                        .air
                        .last_ask
                        .filter(|a| a.0 == token)
                        .map_or_else(Instant::now, |a| a.1);
                    self.win.air.held.push((asked + d, tab, token, png));
                }
                None => self.still_arrived(&tab, token, png),
            },
            WebEvent::Key { key, .. } => {
                return self.on_key(
                    &Key::new(page_vk(&key), key.ctrl, key.shift, key.alt),
                    key.repeat,
                );
            }
            WebEvent::NewTab {
                tab,
                url,
                behind,
                link,
                ..
            } => {
                // A closed popup's page lives on for its download. It opens nothing: the window in front is not its own,
                // and may be of the other kind (private).
                if self.window_of(&tab).is_none() || is_private(&tab) != self.win.private {
                    log::info!("a page with no tab asked for a window: refused");
                    return Vec::new();
                }
                if link && !behind && self.start_keeps_links(&tab) {
                    self.page_follows(&tab, &url);
                    return Vec::new();
                }
                if let Some(p) = self.pages.get_mut(&tab) {
                    p.opened += 1;
                }
                // A link clicked with Ctrl or the middle button is for later: the page stays, with the keys. So does
                // the room in front when a page of another one opens a window.
                // An agent's click opens nothing over the page the person looks at: the agent goes on in the new tab.
                let asked = self.agent_asked(&tab, behind);
                if behind || asked.behind || self.win.tabs.is_hidden(&tab) {
                    let new = self.new_tab_behind(&url, tab.clone());
                    if let Some(who) = asked.who {
                        self.agent_opened.push((who, tab, new));
                    }
                    return Vec::new();
                }
                // The tab opens beside its page, in front, as Chrome does for a click on a `target=_blank` link.
                // Its page takes the keys once its view exists; the address field lets them go now.
                let id = self.new_tab_by_page(&url, tab);
                self.win.focus_when_ready = Some(id);
                return vec![UiAct::FocusPage];
            }
            WebEvent::Glance { tab, url, asked } => return self.on_glance(&tab, &url, asked),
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
                if let Some(p) = self.pages.get_mut(&tab) {
                    p.wait = None;
                }
                self.begin_download(id, &tab, &file, &url);
                // The page stays where it was, so the bar shows its address again, and its count.
                self.back_to_committed(&tab);
                self.keep_blocked_count(&tab);
                // A popup whose link was a file has nothing to show.
                let empty = self.pages.get(&tab).is_some_and(|p| p.committed.is_empty());
                if empty && self.glance().is_some_and(|(g, _)| g == tab) {
                    return self.glance_ends();
                }
                if empty {
                    return self.empty_tab_downloads(&tab, id);
                }
            }
            WebEvent::DownloadProgress {
                id,
                received,
                total,
                state,
            } => {
                let now = (self.clock)();
                let before = self.downloads.finishes();
                self.downloads.progress(id, received, total, state, now);
                let finished = self.downloads.finishes() != before;
                self.download_moved(id, state.ended(), finished);
                if state.ended() {
                    self.download_tabs.remove(&id);
                    // The view an ended popup or an empty tab left goes once the last download it started has ended.
                    if let Some((_, tab)) = self.glance_lingering.remove(&id) {
                        if self.glance_lingering.values().any(|(_, t)| *t == tab) {
                            log::debug!("a view waits for another download");
                        } else {
                            self.web.close(&tab);
                        }
                    }
                }
            }
            WebEvent::Found { tab, seq, result } => {
                // Only the front page's find is shown; an answer that comes after the bar closed, or for an older
                // text, is dropped.
                if self.win.find.open
                    && seq == self.find_seq
                    && self.active() == Some(tab.as_str())
                    && !self.win.find.query.is_empty()
                {
                    match result {
                        Ok(m) => {
                            self.win.find.matches = Some(m);
                            self.win.find.error = None;
                        }
                        Err(why) => {
                            log::info!("find: {why}");
                            self.win.find.matches = None;
                            self.win.find.error = Some(why);
                        }
                    }
                }
            }
            WebEvent::AppLink { tab, scheme, .. } => {
                let scheme = if is_private(&tab) { "private" } else { &scheme };
                log::info!("an app link ({scheme}) was not opened");
            }
            // A window a page opened ends itself (a sign-in's last step): its tab goes, and the page behind it is
            // in front again. The page may do so at any time later: it never closes the window, and what else is in it.
            WebEvent::Note { tab, note }
                if note.kind() == fb_web::NoteKind::CloseIgnored
                    && self.pages.get(&tab).is_some_and(|p| p.window) =>
            {
                return self.close_by_itself(&tab);
            }
            WebEvent::Note { tab, note } => {
                // A refused certificate marks its site: the person may go on past the engine's warning, and
                // no page of that site, in any tab, may then show as secure.
                if note.kind() == fb_web::NoteKind::Cert && !note.site().is_empty() {
                    let sites = if is_private(&tab) {
                        &mut self.private_cert_errors
                    } else {
                        &mut self.cert_errors
                    };
                    sites.insert(note.site().to_string());
                }
                // The kind only: the rest of a note names addresses.
                log::debug!("web {:?}", note.kind());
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
            WebEvent::Issue { tab, news } => self.on_issue(&tab, news),
            // Nothing is left to show in full screen, and nothing on it to leave it with.
            WebEvent::Gone { ref tab, .. } | WebEvent::Failed { ref tab, .. }
                if self.win.full.as_deref() == Some(tab.as_str()) =>
            {
                self.end_full();
                return self.on_page_event(e);
            }
            // The page in front took the keys (a click on it): a popup over it closes, as in Chrome.
            // Not one that is still to show: it was asked for by a click in the page.
            WebEvent::Focus { tab, has: true } if self.shown_tab() == Some(tab.as_str()) => {
                if !self.popup_waits() {
                    self.close_ext_popup("the page took the keys");
                }
            }
            // A click in another pane of the split: that pane is the front tab now. Losing the keys (to the
            // address bar, say) never changes the focused pane.
            WebEvent::Focus { tab, has: true } if self.is_visible(&tab) => self.focus_pane(&tab),
            WebEvent::Focus { .. } => {}
            WebEvent::FullScreen { tab, on } => self.full_screen(&tab, on),
            WebEvent::Zoom { tab, url, percent } => self.on_zoom(&tab, &url, percent),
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
            WebEvent::Url { url, .. } => {
                self.cleared_page_left(&tab, url);
                self.perms
                    .tab_moved(&tab, fb_web::walls::origin_of(url).as_deref());
                self.site_menu_moved(&tab, Some(url));
            }
            WebEvent::Gone { .. } => {
                self.perms.tab_moved(&tab, None);
                self.site_menu_moved(&tab, None);
            }
            _ => {}
        }
        self.flush_perms();
        // Nothing a private tab does is written down.
        let keep = !is_private(&tab);
        let probe_tab = self.ext_tab.as_deref() == Some(tab.as_str());
        match &e {
            WebEvent::Ready { .. } => {
                fb_win::diag::step("view");
                fb_win::diag::at(&tab, "view_at");
            }
            WebEvent::Loading { .. } => fb_win::diag::at(&tab, "nav_at"),
            WebEvent::Url { .. } => self.address_came(&tab),
            WebEvent::Loaded { .. } => {
                fb_win::diag::at(&tab, "loaded_at");
                self.start_loaded(&tab);
                // Not the blank page the start's extensions wait on.
                if self.active() == Some(tab.as_str()) && self.hold_tab.as_ref() != Some(&tab) {
                    fb_win::diag::start_done("loaded");
                }
                // The new tab page is done when it says ready, not at its load.
                if !self.ntp_waiting(&tab) {
                    fb_win::diag::finish(&tab, "loaded");
                }
            }
            WebEvent::Gone { .. } => fb_win::diag::finish(&tab, "gone"),
            WebEvent::Failed { .. } => {
                if self.active() == Some(tab.as_str()) {
                    fb_win::diag::start_done("failed");
                }
                fb_win::diag::finish(&tab, "failed");
            }
            _ => {}
        }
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
                    self.forget_media(&tab);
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
        let seen = self.on_screen(&tab);
        // Only a tab waits for a server (not the link popup).
        let waits = self.local_tools && self.win.tabs.get_any(&tab).is_some();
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
        let p_untouched = p.untouched;
        let clock = (self.clock)();
        match e {
            WebEvent::Ready { .. } => {
                p.ready = true;
                p.failed = None;
                if probe_tab {
                    self.ask_extension();
                }
                // The profile can be reached now: the start's extensions are brought in step.
                if keep && self.exts.settle() == Settle::Waiting {
                    self.exts.engine_ready();
                    self.settle_at.get_or_insert_with(Instant::now);
                    self.flush_ext();
                }
                if self.win.focus_when_ready.as_deref() == Some(tab.as_str()) {
                    self.win.focus_when_ready = None;
                    self.win.ready_if_free = None;
                    if self.active() == Some(tab.as_str()) {
                        // An untouched new tab: its field may hold typed text by now, kept as it is.
                        if p_untouched {
                            return vec![UiAct::HoldAddress];
                        }
                        return vec![self.focus_front()];
                    }
                }
                let free = self.win.ready_if_free.take_if(|t| *t == tab);
                if free.is_some() && self.active() == Some(tab.as_str()) {
                    return vec![UiAct::KeysIfFree];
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
            WebEvent::Loading { nav, url, .. } => {
                p.loading = true;
                log::debug!("a load began: nav={nav}");
                // The waited page again, or a redirect on its way, keeps the wait; another page ends it.
                if p.nav != nav && p.wait.as_ref().is_some_and(|w| w.url != url) {
                    p.wait = None;
                }
                p.own.began(&url, p.nav != nav, &p.heading, &p.committed);
                p.nav = nav;
                if let Some(q) = &mut p.quiet {
                    q.began(nav, &url);
                }
                p.heading = url;
                // A new page (or a redirect on the way to it): its own count starts. The count of the document
                // in front is kept until the navigation commits, for a navigation that leaves it in place.
                p.blocked_kept = Some(p.blocked_kept.unwrap_or(0).saturating_add(p.blocked));
                p.blocked = 0;
            }
            WebEvent::Url { url, .. } => {
                // A new document: the count since the navigation began is its own.
                p.blocked_kept = None;
                p.moves_to(&url);
                p.own.came();
                p.committed.clone_from(&url);
                p.url = url;
                p.asked_url.clear();
                // It took its site's zoom as it came.
                self.wheeled.remove(&tab);
            }
            WebEvent::SameDocument { url, .. } => {
                // The same document stays (a `#fragment`, `history.pushState`): should a navigation have begun for
                // it, the document keeps its count.
                p.restore_blocked();
                p.moves_to(&url);
                p.own.moved(&p.committed, &url);
                p.committed.clone_from(&url);
                // A step inside the page is a visit: the engine says no `Loaded` for `history.pushState` (single-page
                // sites such as YouTube or GitHub), and the page's next title is then the new address's (audit
                // 2026-12-06, 3). A step that only changes the `#fragment` is not (an anchor, a scroll-spy), and a
                // tab's steps count at most once a second, the newest after (review of PR 19, 4): a page that moves
                // its address as you pan or scroll must not flood the history.
                let quiet = (p.quiet.as_ref()).is_some_and(|q| q.covers(&url, None, clock, seen));
                if p.untouched || quiet {
                    p.visited.clone_from(&url);
                } else if recordable(&url) && without_fragment(&p.visited) != without_fragment(&url)
                {
                    p.visited.clone_from(&url);
                    if keep {
                        let title = p.title.clone();
                        let now = (self.clock)();
                        self.lib.step_visit(&tab, &url, &title, now);
                    }
                }
                p.url = url;
            }
            WebEvent::Title { title, .. } => {
                p.title = title;
                // The page already recorded changed its title: the history gets the new one.
                if keep
                    && !p.visited.is_empty()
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
            WebEvent::Loaded {
                ok,
                url,
                nav,
                status,
                ..
            } => {
                p.loading = false;
                if !ok {
                    log::debug!("a load failed: status={status} nav={nav}");
                }
                if nav == p.nav {
                    p.own.ended(ok);
                    if ok {
                        p.wait = None;
                    }
                }
                if p.start_load {
                    p.start_done.get_or_insert_with(Instant::now);
                }
                if ok {
                    // A document committed (a reload changes no address, so it raises no `Url`).
                    p.blocked_kept = None;
                } else if nav == p.nav {
                    // The navigation failed (or became a download): the document in front stays, with its count,
                    // and the bar shows where the page is again.
                    p.restore_blocked();
                    p.back_to_committed();
                    if !p.committed.is_empty() {
                        p.own.stayed(&p.heading);
                    }
                }
                let failed = nav == p.nav && !ok && waits;
                // The load that took the tab away from a cleared site brought no new page.
                let stayed = nav == p.nav && p.late_reload.is_some();
                if let Some(q) = &mut p.quiet {
                    q.ended(nav, clock);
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
                    // Nor is a new tab's own page a visit (it would fill the history and the top tiles).
                    // A link followed in it before that page's load ended is one (`new_tab` is gone by then).
                    let quiet =
                        (p.quiet.as_ref()).is_some_and(|q| q.covers(&at, Some(nav), clock, seen));
                    if quiet || p.untouched || (p.start_load && p.new_tab && p.loaded == 1) {
                        p.visited.clone_from(&at);
                    } else if recordable(&at)
                        && without_fragment(&p.visited) != without_fragment(&at)
                    {
                        p.visited.clone_from(&at);
                        if keep {
                            let title = p.title.clone();
                            let now = (self.clock)();
                            self.lib.visit(&at, &title, now);
                        }
                    }
                    // A tab woken from level 2 gets its scroll position back on its first good load (not on the
                    // blank page a held tab waits on), only if that load is of the address it slept at.
                    if url != START_PAGE
                        && let Some((at, x, y)) = self.restore.remove(&tab)
                        && at == url
                    {
                        self.own_seq += 1;
                        self.web.run_quiet_script(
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
                    if self.win.find.open
                        && !self.win.find.query.is_empty()
                        && self.active() == Some(tab.as_str())
                    {
                        self.win.find.matches = None;
                        self.start_find(&tab);
                    }
                }
                if failed {
                    let how = crate::local_page::failed_as(&status);
                    self.local_failed(&tab, how, Instant::now());
                }
                if stayed {
                    self.reload_late(&tab);
                }
            }
            WebEvent::Gone { why, .. } => {
                // The page's process or the whole browser ended: the page no longer works. A reload makes a
                // new view at the same address.
                log::warn!("a page is gone: {why}");
                p.ready = false;
                p.loading = false;
                p.failed = Some(why);
                p.wait = None;
                p.late_reload = None;
                p.issues = Default::default();
                // The page's title is no longer shown, so a later page with the same title shows it again.
                p.title.clear();
            }
            _ => {}
        }
        Vec::new()
    }
}
