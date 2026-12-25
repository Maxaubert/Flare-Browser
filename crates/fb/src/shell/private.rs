//! Private windows (`docs/private-windows.md`): what the shell keeps out of the records, and what ends with the last
//! one. A private window's tabs are known by their ids (`fb_win::private`).

use fb_tabs::restore::{SavedWindow, WindowPlace};

use super::*;
use crate::downloads::Shown;

impl Shell {
    /// The selected window is a private one.
    pub fn private(&self) -> bool {
        self.win.private
    }

    pub fn private_window(&self, id: WinId) -> bool {
        self.state_of(id).is_some_and(|w| w.private)
    }

    fn any_private(&self) -> bool {
        self.win.private || self.parked.values().any(|w| w.private)
    }

    /// The normal window used last (None: only private ones are open).
    pub fn normal_window(&self) -> Option<WinId> {
        let normal = |id: &WinId| !self.private_window(*id);
        Some(self.front_normal)
            .filter(|id| self.state_of(*id).is_some() && normal(id))
            .or_else(|| self.windows().into_iter().find(normal))
    }

    /// The window of its kind used last (None: none is open).
    pub(super) fn window_for(&self, private: bool) -> Option<WinId> {
        if !private {
            return self.normal_window();
        }
        Some(self.front)
            .filter(|id| self.private_window(*id))
            .or_else(|| (self.windows().into_iter()).find(|id| self.private_window(*id)))
    }

    /// The downloads the selected window shows.
    pub fn downloads_here(&self) -> Shown {
        match (self.win.private, self.normal_window()) {
            (false, _) => Shown::Normal,
            (true, Some(_)) => Shown::Private,
            (true, None) => Shown::Alone,
        }
    }

    /// The normal window used last beside `id`.
    pub(super) fn normal_beside(&self, id: WinId) -> Option<WinId> {
        let ok = |w: &WinId| *w != id && self.state_of(*w).is_some_and(|s| !s.private);
        Some(self.front_normal)
            .filter(ok)
            .or_else(|| self.windows().into_iter().find(ok))
    }

    /// Another normal window than the selected one is open.
    fn other_normal(&self) -> bool {
        self.parked.values().any(|w| !w.private)
    }

    /// Closing the selected window's last tab closes the window: another one of its kind is open, or it is private and
    /// anything else is.
    pub(super) fn last_tab_closes_window(&self) -> bool {
        self.other_normal() || (self.win.private && !self.parked.is_empty())
    }

    /// The first tab of a private window: a blank one.
    pub fn open_private_tab(&mut self) -> Vec<UiAct> {
        self.new_blank_tab()
    }

    /// The selected window closes and is the last normal one, while a private one stays: its tabs are the session, which
    /// the next normal window or the next start brings back. The answer is the closed tabs as they were: its tabs do
    /// not join them too.
    pub(super) fn hold_last_normal(&mut self) -> Option<Vec<ClosedTab>> {
        if self.win.private || self.other_normal() {
            return None;
        }
        let saved = self.saved_window(&self.win);
        if saved.tabs.is_empty() && !fb_tabs::restore::has_hidden_tabs(&saved.rooms) {
            return None;
        }
        self.unopened.insert(0, (None, saved));
        Some(self.closed.clone())
    }

    /// The window that was held when the last normal one closed goes to the new window `id` ([`Shell::restore_window`]).
    pub fn take_held(&mut self, id: WinId) -> Option<SavedWindow> {
        let (win, saved) = self.unopened.iter_mut().find(|(win, _)| win.is_none())?;
        *win = Some(id);
        Some(saved.clone())
    }

    /// Where the window was that [`Shell::take_held`] gives next.
    pub fn held_place(&self) -> Option<WindowPlace> {
        let (_, saved) = self.unopened.iter().find(|(win, _)| win.is_none())?;
        saved.place
    }

    /// The selected window is the last private one.
    fn last_private(&self) -> bool {
        self.win.private && !self.parked.values().any(|w| w.private)
    }

    /// The selected window's close was asked for, and that of the windows in `closing` a moment before. True: its
    /// downloads would end with it, so the person is asked first (the dialog's card), and it stays until the answer.
    pub fn ask_private_close(&mut self, closing: &BTreeSet<WinId>) -> bool {
        let last = self.win.private
            && !(self.parked.iter()).any(|(id, w)| w.private && !closing.contains(id));
        if std::mem::take(&mut self.win.close_sure)
            || !last
            || self.downloads.private_running().is_empty()
        {
            return false;
        }
        self.close_menu();
        self.close_site_menu();
        self.win.close_ask = true;
        self.follow_overlay(Instant::now());
        true
    }

    /// The question of [`Shell::ask_private_close`] is up in the selected window.
    pub fn close_asked(&self) -> bool {
        self.win.close_ask
    }

    /// The question's answer.
    pub(super) fn answer_close(&mut self, yes: bool) -> Vec<UiAct> {
        self.win.close_ask = false;
        self.follow_overlay(Instant::now());
        if yes {
            self.win.close_sure = true;
            return vec![UiAct::CloseWindow];
        }
        vec![self.focus_front()]
    }

    /// A download ended: with none left there is nothing to ask, and the window stays open.
    pub(super) fn recheck_close_ask(&mut self) {
        if !self.downloads.private_running().is_empty() {
            return;
        }
        let back = self.win_id;
        for win in self.windows() {
            if self.select(win) && std::mem::take(&mut self.win.close_ask) {
                self.follow_overlay(Instant::now());
            }
        }
        self.select(back);
    }

    /// The selected window is about to close and is the last private one: its downloads end with it.
    pub(super) fn end_private_downloads(&mut self) {
        if !self.last_private() {
            return;
        }
        for engine in self.downloads.private_running() {
            self.web.download_control(engine, DownloadControl::Cancel);
        }
    }

    /// With the last private window gone, nothing of them is known any more.
    pub(super) fn forget_private(&mut self) {
        if !self.any_private() {
            self.downloads.forget_private();
            self.private_cert_errors.clear();
            self.private_zoom.borrow_mut().clear();
        }
    }

    /// The sites with a refused certificate, as the selected window knows them.
    pub(super) fn bad_certs(&self) -> &BTreeSet<String> {
        if self.win.private {
            &self.private_cert_errors
        } else {
            &self.cert_errors
        }
    }
}
