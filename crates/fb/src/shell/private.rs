//! Private windows (`docs/private-windows.md`): what the shell keeps out of the records, and what ends with the last
//! one. A private window's tabs are known by their ids (`fb_win::private`).

use fb_tabs::restore::SavedWindow;

use super::*;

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
        if saved.tabs.is_empty() {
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

    /// The selected window is about to close and is the last private one: its downloads end with it.
    pub(super) fn end_private_downloads(&mut self) {
        if !self.win.private || self.parked.values().any(|w| w.private) {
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
            self.private_zoom.clear();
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
