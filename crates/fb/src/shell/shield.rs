//! The ad blocker's side.

use super::*;

impl Shell {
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

    /// A press on the About block's Slint badge: Slint's site opens in a new tab in front, which closes the shield
    /// page (`front_changed`), as "Get extensions" does.
    pub fn open_slint_site(&mut self) -> Vec<UiAct> {
        let id = self.new_tab(crate::shield::SLINT_URL, Place::End, true);
        self.win.focus_when_ready = Some(id);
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
        } else if self.win.private {
            false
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
}
