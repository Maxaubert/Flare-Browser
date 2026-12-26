//! Settings > Advanced > Default browser, and the daily backup of the records (docs/installer.md). What the app may do
//! about the default is read it and open Windows' own page: the registration is the setup program's.

use fb_win::default_browser::{self, SETTINGS_URI, Status};
use fb_win::names;
use slint::ComponentHandle;

use crate::{AppWindow, Ctl, DefaultBrowser, library, with_app};

/// What the row says, and whether it has the button to Windows' settings. `failed`: they did not open.
fn row(status: Option<Status>, failed: bool) -> (&'static str, bool) {
    match status {
        Some(Status::Registered) if failed => (
            "Windows' settings did not open. Open them yourself and go to Apps > Default apps > Flare Browser.",
            true,
        ),
        // Asked, not answered yet.
        None => ("", false),
        Some(Status::Default) => ("Flare Browser is your default browser.", false),
        Some(Status::Registered) => (
            "Another browser is the default. You choose it in Windows' settings.",
            true,
        ),
        Some(Status::NotInstalled) => (
            "Install Flare Browser to make it the default. This copy runs without an installer.",
            false,
        ),
    }
}

/// A state's word, for the e2e.
fn word(status: Option<Status>) -> &'static str {
    match status {
        None => "",
        Some(Status::Default) => "default",
        Some(Status::Registered) => "registered",
        Some(Status::NotInstalled) => "not-installed",
    }
}

/// The state a word names.
pub(crate) fn from_word(text: &str) -> Option<Status> {
    [Status::NotInstalled, Status::Registered, Status::Default]
        .into_iter()
        .find(|&s| word(Some(s)) == text)
}

pub(crate) fn show(app: &AppWindow, status: Option<Status>, failed: bool) {
    let (line, can_open) = row(status, failed);
    let g = app.global::<DefaultBrowser>();
    g.set_line(line.into());
    g.set_can_open(can_open);
    g.set_failed(can_open && failed);
}

impl Ctl {
    /// The row as the window draws it. The settings page that just opened asks Windows again.
    pub(crate) fn show_default_browser(&mut self, app: &AppWindow, settings_open: bool) {
        if settings_open && !std::mem::replace(&mut self.win.settings_seen, settings_open) {
            self.default_failed = false;
            self.ask_default_browser();
        }
        self.win.settings_seen = settings_open;
        self.show_stay_ready(app);
        show(app, self.default_browser, self.default_failed);
    }

    /// The window has the keys again: the person may have made the choice in Windows' settings.
    pub(crate) fn default_browser_focus(&mut self) {
        if self.win.settings_seen {
            self.ask_default_browser();
        }
    }

    /// Asks Windows on a worker (the shell's own objects take their time). Never under the e2e, which sets the state.
    fn ask_default_browser(&mut self) {
        if self.e2e {
            return;
        }
        let spawned = std::thread::Builder::new()
            .name("fb-default".into())
            .spawn(|| {
                let status = default_browser::status();
                let _ = slint::invoke_from_event_loop(move || {
                    with_app(move |c| c.set_default_browser(status))
                });
            });
        if let Err(e) = spawned {
            log::warn!("the default browser: no worker: {e}");
        }
    }

    pub(crate) fn set_default_browser(&mut self, status: Status) {
        if self.default_browser.replace(status) != Some(status) {
            self.each_window(Ctl::sync);
        }
    }

    pub(crate) fn set_default_failed(&mut self, failed: bool) {
        if std::mem::replace(&mut self.default_failed, failed) != failed {
            self.each_window(Ctl::sync);
        }
    }

    /// Settings > Advanced > Profile files: the folder in Explorer. Only noted under the e2e.
    pub(crate) fn open_profile_folder(&mut self) {
        // No download has this id.
        self.launch("show", -1, self.profile.join(names::DB_FILE));
    }

    /// The button: Windows' settings, at this browser's page. Only noted under the e2e.
    pub(crate) fn open_default_settings(&mut self) {
        self.set_default_failed(false);
        if self.e2e {
            self.launched.push(format!("settings {SETTINGS_URI}"));
            self.sync();
            return;
        }
        let spawned = std::thread::Builder::new()
            .name("fb-open".into())
            .spawn(|| {
                if let Err(e) = fb_win::shell_open::open_app_uri_on_worker(SETTINGS_URI) {
                    log::warn!("Windows' settings did not open: {e}");
                    let _ =
                        slint::invoke_from_event_loop(|| with_app(|c| c.set_default_failed(true)));
                }
            });
        if let Err(e) = spawned {
            log::warn!("Windows' settings: no worker: {e}");
            self.set_default_failed(true);
        }
    }

    pub(crate) fn default_browser_json(&self, app: &AppWindow) -> serde_json::Value {
        let g = app.global::<DefaultBrowser>();
        serde_json::json!({
            "state": word(self.default_browser),
            "line": g.get_line().to_string(),
            "can_open": g.get_can_open(),
            "failed": g.get_failed(),
            "box": [app.get_default_open_x(), app.get_default_open_y(), app.get_default_open_w(), app.get_default_open_h()],
        })
    }

    /// Asks the store's thread for the day's backup: nothing when there is one already.
    pub(crate) fn backup_daily(&self) {
        let files = [names::SESSION_FILE, names::SETTINGS_FILE];
        self.db.backup(
            fb_store::backup::day_name(library::now_ms()),
            files.map(|f| self.profile.join(f)).to_vec(),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_registered_browser_has_the_button() {
        for s in [Status::NotInstalled, Status::Registered, Status::Default] {
            let (line, can_open) = row(Some(s), false);
            assert!(!line.is_empty());
            assert_eq!(can_open, s == Status::Registered);
            assert_eq!(from_word(word(Some(s))), Some(s));
        }
        assert_eq!(row(None, true), ("", false));
        let (line, can_open) = row(Some(Status::Registered), true);
        assert!(can_open && line.contains("Default apps"), "{line}");
        let default = Some(Status::Default);
        assert_eq!(row(default, true), row(default, false));
        assert_eq!(from_word(""), None);
    }
}
