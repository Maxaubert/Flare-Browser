//! The window's side of the restore card (look pick window.p): what the card holds while it waits, and its two
//! answers.
//!
//! After a bad end the start does not restore. It opens one blank tab (the new tab page is drawn in the page area)
//! and the card over it, and saves nothing until the person answers, so `session.json` stays as the crash left it.
//! Restore brings the saved tabs in; Start fresh copies the file to `session.crashed.json` first. Anything else
//! that takes the front tab off the blank page counts as Start fresh, so a long session is never left unsaved.

use fb_tabs::restore::Session;

use crate::crash;
use crate::shell::ShellView;
use crate::{AppWindow, Ctl};

/// The question being asked: the session the crash left, and how many tabs of it would come back.
pub struct CrashAsk {
    pub saved: Session,
    pub count: usize,
}

impl CrashAsk {
    pub fn new(saved: Session) -> Self {
        let count = crash::restorable_tabs(&saved);
        Self { saved, count }
    }
}

impl Ctl {
    /// The card waits for an answer: saving is held back.
    pub(crate) fn crash_pending(&self) -> bool {
        self.crash.is_some()
    }

    /// Restore: the saved tabs come back, as at a normal start.
    pub(crate) fn crash_restore(&mut self) {
        let (Some(ask), Some(app)) = (self.crash.take(), self.win.app.upgrade()) else {
            return;
        };
        let rect = crate::page_rect(&app);
        self.shell.restore_over_blank(&ask.saved, rect);
        self.restore_windows(&ask.saved.others);
        log::info!("crash card: restore, {} tabs", ask.count);
        self.sync();
    }

    /// Start fresh: the old session is kept beside the profile's files, the empty tab stays.
    pub(crate) fn crash_fresh(&mut self) {
        let Some(ask) = self.crash.take() else {
            return;
        };
        match crash::keep_crashed(self.store.file()) {
            Ok(to) => log::info!(
                "crash card: start fresh, {} tabs kept in {}",
                ask.count,
                to.display()
            ),
            Err(e) => log::warn!("crash card: the old session could not be copied: {e}"),
        }
        self.sync();
    }

    /// Shows the card while it is owed and the blank page is in front; else the question is over.
    pub(crate) fn show_crash(&mut self, app: &AppWindow, v: &ShellView) {
        if self.crash.is_some() && !v.newtab {
            // The person went somewhere else: that is Start fresh.
            self.crash_fresh();
        }
        app.set_crash_open(self.crash.is_some());
        // The card is a window of its own (`crash_window`): it fades in while owed and out when answered.
        self.crash_win_want(self.crash.is_some());
    }
}
