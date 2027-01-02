//! The restore page after a crash (look pick window.p, 15.8E): the marker file that tells a bad end from a clean
//! one, and the two answers the card gives.
//!
//! `running.marker` is written (whole, by a temporary file and a rename) at start and removed at a clean quit or a
//! Windows log-off. Found at the next start, the last run ended badly: a crash, a kill, a power cut. Then the card
//! asks: Restore (the session comes back as it does today) or Start fresh (one empty tab; `session.json` is kept
//! as `session.crashed.json`, never deleted). A clean start shows nothing. Under `--e2e` the marker is not used
//! and the card never shows.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use fb_tabs::restore::{SavedTab, Session};
use fb_win::atomic::write_atomic;
use fb_win::names::{RUNNING_FILE, SESSION_CRASHED_FILE};

/// The run's marker file.
pub struct Marker {
    file: PathBuf,
    /// This run wrote it (so this run removes it).
    written: AtomicBool,
}

impl Marker {
    /// Looks for the last run's marker, then writes this run's. Returns the marker and whether the last run ended
    /// badly. `inert` (the e2e): nothing is read or written, and the answer is a clean start.
    pub fn begin(profile: &Path, inert: bool) -> (Self, bool) {
        let file = profile.join(RUNNING_FILE);
        if inert {
            return (
                Self {
                    file,
                    written: AtomicBool::new(false),
                },
                false,
            );
        }
        let unclean = file.exists(); // sync-ok: the start, before the window shows
        let marker = Self {
            file,
            written: AtomicBool::new(false),
        };
        marker.arm();
        (marker, unclean)
    }

    /// The run counts from now on (the waiting copy's, once its window shows).
    pub fn arm(&self) {
        match write_atomic(&self.file, "running\n") {
            Ok(()) => self.written.store(true, Ordering::Relaxed),
            Err(e) => log::warn!("the run marker could not be written: {e}"),
        }
    }

    /// A clean quit: the marker goes. Safe to call twice and from any thread.
    pub fn clear(&self) {
        if self.written.load(Ordering::Relaxed) {
            let _ = std::fs::remove_file(&self.file); // sync-ok: the quit, after the last save
        }
    }
}

/// The last run of `profile` ended badly, and nobody was asked yet.
pub fn left(profile: &Path) -> bool {
    profile.join(RUNNING_FILE).exists() // sync-ok: the waiting copy's start, no window
}

/// Every tab of the saved session, of every window and room.
fn all_tabs(saved: &Session) -> impl Iterator<Item = &SavedTab> {
    let rooms = (saved.rooms.iter()).chain(saved.others.iter().flat_map(|w| &w.rooms));
    (saved.tabs.iter())
        .chain(saved.others.iter().flat_map(|w| &w.tabs))
        .chain(rooms.flat_map(|r| &r.tabs))
}

/// How many tabs of the saved session the card promises (the ones that would come back).
pub fn restorable_tabs(saved: &Session) -> usize {
    all_tabs(saved)
        .filter(|t| {
            crate::shell::AppPage::from_saved(&t.url).is_some()
                || crate::shell::restorable(&t.url).is_some()
        })
        .count()
}

/// The card's question has to be asked: the last run ended badly and there is something to bring back. Blank tabs
/// alone are nothing: they come back without a question.
pub fn should_ask(unclean: bool, saved: &Session) -> bool {
    unclean
        && all_tabs(saved).any(|t| {
            crate::shell::AppPage::from_saved(&t.url).is_some()
                || crate::shell::restorable(&t.url)
                    .is_some_and(|url| url != crate::shell::START_PAGE)
        })
}

/// Start fresh: `session.json` is copied to `session.crashed.json` (a copy made beside it first and renamed over
/// an older one, so a copy is always whole). The original stays until the next save replaces it.
pub fn keep_crashed(session_file: &Path) -> std::io::Result<PathBuf> {
    let dir = session_file.parent().unwrap_or_else(|| Path::new("."));
    let to = dir.join(SESSION_CRASHED_FILE);
    let mut part = to.as_os_str().to_owned();
    part.push(".part");
    let part = PathBuf::from(part);
    let made = std::fs::copy(session_file, &part).and_then(|_| std::fs::rename(&part, &to)); // sync-ok: one small file on a click
    if made.is_err() {
        let _ = std::fs::remove_file(&part); // sync-ok: clean-up of the failed copy
    }
    made.map(|()| to)
}

/// The card's line under the title.
pub fn count_line(n: usize) -> String {
    if n == 1 {
        "1 tab was open.".to_string()
    } else {
        format!("{n} tabs were open.")
    }
}

/// The most colour dots the card shows; the tabs past them are a "+N" count.
pub const MAX_DOTS: usize = 12;

/// The card's dots: one colour per restorable saved tab (the colour of its site's letter mark, from its host, else
/// its title), at most [`MAX_DOTS`], and how many tabs are past them.
pub fn dots(saved: &Session) -> (Vec<(u8, u8, u8)>, usize) {
    let all: Vec<(u8, u8, u8)> = saved
        .tabs
        .iter()
        .filter(|t| {
            crate::shell::AppPage::from_saved(&t.url).is_some()
                || crate::shell::restorable(&t.url).is_some()
        })
        .map(|t| {
            let host = crate::page_look::host_of(&t.url);
            let key = if host.is_empty() { &t.title } else { &host };
            crate::page_look::mark_colour(key)
        })
        .collect();
    let more = all.len().saturating_sub(MAX_DOTS);
    (all.into_iter().take(MAX_DOTS).collect(), more)
}

/// The "+N" after the dots ("" when none are left out).
pub fn more_text(more: usize) -> String {
    if more == 0 {
        String::new()
    } else {
        format!("+{more}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fb_tabs::restore::SavedTab;

    fn session(urls: &[&str]) -> Session {
        Session {
            tabs: urls
                .iter()
                .map(|u| SavedTab {
                    url: (*u).into(),
                    ..SavedTab::default()
                })
                .collect(),
            ..Session::default()
        }
    }

    #[test]
    fn a_clean_start_shows_nothing_and_a_missing_clear_shows_the_card() {
        let dir = tempfile::tempdir().unwrap();
        let (m, unclean) = Marker::begin(dir.path(), false);
        assert!(!unclean, "the first start is clean");
        assert!(dir.path().join(RUNNING_FILE).exists());
        // A crash: the marker is not removed.
        let (m2, unclean) = Marker::begin(dir.path(), false);
        assert!(unclean);
        // A clean quit removes it; the next start is clean.
        m2.clear();
        m2.clear();
        assert!(!dir.path().join(RUNNING_FILE).exists());
        let (_m3, unclean) = Marker::begin(dir.path(), false);
        assert!(!unclean);
        drop(m);
    }

    #[test]
    fn the_e2e_never_writes_or_reads_the_marker() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(RUNNING_FILE), "x").unwrap();
        let (m, unclean) = Marker::begin(dir.path(), true);
        assert!(!unclean);
        m.clear();
        assert!(dir.path().join(RUNNING_FILE).exists());
    }

    #[test]
    fn the_card_asks_only_for_a_bad_end_with_tabs_to_bring_back() {
        let some = session(&["https://a.example/", "https://b.example/"]);
        assert!(should_ask(true, &some));
        assert!(!should_ask(false, &some));
        assert!(!should_ask(true, &Session::default()));
        // Addresses the engine may not open do not count.
        assert!(!should_ask(
            true,
            &session(&["file://server/x", "javascript:1"])
        ));
        assert_eq!(restorable_tabs(&some), 2);
    }

    #[test]
    fn blank_tabs_alone_are_nothing_to_ask_about() {
        assert!(!should_ask(true, &session(&["about:blank", "About:Blank"])));
        // With a real page or one of the browser's own they come back too, and count.
        let mixed = session(&["about:blank", "https://a.example/"]);
        assert!(should_ask(true, &mixed));
        assert_eq!(restorable_tabs(&mixed), 2);
        assert!(should_ask(true, &session(&["about:blank", "fb:history"])));
        // The real page may be in another window.
        let mut windows = session(&["about:blank"]);
        windows.others.push(fb_tabs::restore::SavedWindow {
            tabs: session(&["https://a.example/"]).tabs,
            ..Default::default()
        });
        assert!(should_ask(true, &windows));
    }

    #[test]
    fn start_fresh_keeps_the_old_session_and_never_deletes_it() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(fb_win::names::SESSION_FILE);
        std::fs::write(&file, "one").unwrap();
        let kept = keep_crashed(&file).unwrap();
        assert_eq!(std::fs::read_to_string(&kept).unwrap(), "one");
        assert!(file.exists());
        // A second crash replaces the copy whole.
        std::fs::write(&file, "two").unwrap();
        keep_crashed(&file).unwrap();
        assert_eq!(std::fs::read_to_string(&kept).unwrap(), "two");
        assert!(!dir.path().join("session.crashed.json.part").exists());
        // Nothing to copy: an error, nothing made.
        std::fs::remove_file(&file).unwrap();
        assert!(keep_crashed(&file).is_err());
    }

    #[test]
    fn the_count_line_reads_in_the_singular_too() {
        assert_eq!(count_line(1), "1 tab was open.");
        assert_eq!(count_line(14), "14 tabs were open.");
    }

    #[test]
    fn one_dot_per_tab_that_comes_back_and_a_count_for_the_rest() {
        let few = session(&["https://a.example/", "https://b.example/", "javascript:1"]);
        let (d, more) = dots(&few);
        assert_eq!(d.len(), 2, "an address the engine may not open has no dot");
        assert_eq!(more, 0);
        assert_eq!(d[0], crate::page_look::mark_colour("a.example"));
        // The same site, the same colour.
        let twin = session(&["https://a.example/x", "https://a.example/y"]);
        let (d, _) = dots(&twin);
        assert_eq!(d[0], d[1]);
        // Many tabs: the dots stop at the cap and the rest are counted.
        let urls: Vec<String> = (0..20).map(|i| format!("https://s{i}.example/")).collect();
        let refs: Vec<&str> = urls.iter().map(String::as_str).collect();
        let (d, more) = dots(&session(&refs));
        assert_eq!(d.len(), MAX_DOTS);
        assert_eq!(more, 20 - MAX_DOTS);
        assert_eq!(more_text(more), "+8");
        assert_eq!(more_text(0), "");
        assert_eq!(dots(&Session::default()), (Vec::new(), 0));
    }
}
