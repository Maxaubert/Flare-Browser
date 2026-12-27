//! The window's side of the local pages' tools (docs/localhost.md): the terminal's offer, the ports tried for the tabs
//! that wait, and the address field's count of errors with its send.

use std::time::{Duration, Instant};

use crate::quick_glue::Sent;
use crate::{AppWindow, Ctl, with_app, with_win};

/// A second click on the count this soon sends nothing: the same errors would go twice.
const SEND_GUARD: Duration = Duration::from_secs(2);

/// The local pages' part of the controller.
#[derive(Default)]
pub struct LocalUi {
    prober: crate::local_probe::Prober,
    /// The last click on the count, and the page it was for.
    clicked: Option<(Instant, String)>,
}

impl Ctl {
    /// Asks for the ports of the tabs that wait (the tick).
    pub(crate) fn local_tick(&mut self) {
        for p in self.shell.take_local_probes(Instant::now()) {
            self.local.prober.ask(p, |p, up| {
                let told = slint::invoke_from_event_loop(move || {
                    with_app(move |c| {
                        if c.shell.local_answer(&p.tab, p.seq, up, Instant::now()) {
                            c.sync();
                        }
                    });
                });
                if told.is_err() {
                    log::debug!("a local server's answer came after the window's end");
                }
            });
        }
    }

    /// The address the terminal offers, in short, and its tooltip (empty for none: it goes while its page is on the
    /// screen).
    pub(crate) fn term_offer_words(&self) -> (String, String) {
        if !self.shell.local_tools() {
            return Default::default();
        }
        (self.win.term.panel.as_ref())
            .and_then(|p| p.offer())
            .filter(|u| !self.shell.local_shown(u))
            .and_then(crate::local_page::offer_words)
            .unwrap_or_default()
    }

    /// The offer was clicked: its page opens and the keys stay in the terminal. Or its x (`open` false).
    pub(crate) fn term_offer(&mut self, open: bool) {
        // Only what is on show is answered (a click queued behind another one).
        if self.term_offer_words().0.is_empty() {
            return;
        }
        let taken = self.win.term.panel.as_mut();
        let Some(url) = taken.and_then(|p| p.answer_offer(open)) else {
            return;
        };
        if open {
            log::info!("the terminal's local address opens");
            self.shell.open_local(&url);
        }
        self.show_offer();
        self.sync();
    }

    /// The offer, in the window the panel is in.
    pub(crate) fn show_offer(&self) {
        let (words, tip) = self.term_offer_words();
        match self.win.term.window.as_ref() {
            Some(w) => {
                w.set_offer(words.into());
                w.set_offer_tip(tip.into());
            }
            None => {
                if let Some(app) = self.win.app.upgrade() {
                    app.set_term_offer(words.into());
                    app.set_term_offer_tip(tip.into());
                }
            }
        }
    }

    /// A click on the count: the errors go to the chat, or with it off to this window's agent
    /// ([`Ctl::quick_send_page`]).
    pub(crate) fn issues_send(&mut self) {
        let Some((url, issues)) = self.shell.shown_issues() else {
            return;
        };
        let (url, text) = (url.to_string(), crate::local_page::message(url, issues));
        let now = Instant::now();
        let again = (self.local.clicked.as_ref())
            .is_some_and(|(t, u)| *u == url && now.saturating_duration_since(*t) < SEND_GUARD);
        if again {
            return;
        }
        self.local.clicked = Some((now, url));
        log::info!("the page's errors go to the agent");
        if self.quick_send_page(&text) != Sent::Refused {
            let busy = self.quick_dot_busy();
            self.quick_dot_sent(!busy);
        }
        self.sync();
    }

    pub(crate) fn local_json(&self, app: &AppWindow) -> serde_json::Value {
        let waits: Vec<_> = (self.shell.tabs().ids().iter())
            .filter_map(|id| self.shell.page_of(id)?.wait.as_ref())
            .filter(|w| w.title().is_some())
            .map(|w| w.origin.label())
            .collect();
        let page = self.shell.shown_page();
        serde_json::json!({
            "waiting": waits,
            "total": page.issues.total,
            "issues": page.issues.list.iter().map(|(i, n)| serde_json::json!({
                "kind": format!("{:?}", i.kind), "text": i.text, "url": i.url, "line": i.line, "times": n,
            })).collect::<Vec<_>>(),
            "button": [app.get_issues_x(), app.get_issues_w()],
            "label": app.get_issues().to_string(),
            "offer": match self.win.term.window.as_ref() {
                Some(w) => w.get_offer().to_string(),
                None => app.get_term_offer().to_string(),
            },
            // The offer's and its x's boxes in the main window.
            "offer_box": [app.get_term_offer_x(), app.get_term_offer_y(), app.get_term_offer_w(), app.get_term_offer_h()],
        })
    }
}

pub fn wire(app: &AppWindow, win: crate::shell::WinId) {
    app.on_issues_send(move || with_win(win, Ctl::issues_send));
    app.on_term_offer_answer(move |open| with_win(win, move |c| c.term_offer(open)));
}
