//! The window's side of the local pages' tools (docs/localhost.md): the terminal's offer, the ports tried for the tabs
//! that wait, and the address field's count of errors with its send.

use std::time::{Duration, Instant};

use fb_web::url::local_origin;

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

    /// The words of the terminal's offer ("" for none: it goes while its page is on the screen).
    pub(crate) fn term_offer_label(&self) -> String {
        if !self.shell.local_tools() {
            return String::new();
        }
        (self.win.term.panel.as_ref())
            .and_then(|p| p.offer())
            .filter(|u| !self.shell.local_shown(u))
            .and_then(local_origin)
            .map(|o| format!("Open {}", o.label()))
            .unwrap_or_default()
    }

    /// The offer was clicked: its page opens and the keys stay in the terminal. Or its x (`open` false).
    pub(crate) fn term_offer(&mut self, open: bool) {
        // Only what is on show is answered (a click queued behind another one).
        if self.term_offer_label().is_empty() {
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
        let label = self.term_offer_label();
        match self.win.term.window.as_ref() {
            Some(w) => w.set_offer(label.into()),
            None => {
                if let Some(app) = self.win.app.upgrade() {
                    app.set_term_offer(label.into());
                }
            }
        }
    }

    /// A click on the count: the errors go to the agent in the terminal. One that runs is never restarted (whatever
    /// the quick bar's pick is); with none the picked one starts, as from the bar.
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
        self.quick_send_from_page(&text);
        self.sync();
    }

    /// A text of the app's own to the agent. A refused one says why on its card and is not kept as the bar's draft: the
    /// person's own unsent text stays there.
    pub(crate) fn quick_send_from_page(&mut self, text: &str) {
        // A text waits for its session already: a second one would take its place.
        if self.win.quick.holding() {
            log::info!("the page's errors were not sent: another text waits");
            return;
        }
        let draft = self.win.quick.draft.clone();
        let sent = match self.quick_running() {
            Some(_) => self.quick_send_to_front(text),
            None => self.quick_send(text),
        };
        match sent {
            Sent::Refused => self.win.quick.draft = draft,
            Sent::Now { .. } | Sent::Held => {
                let busy = self.quick_dot_busy();
                self.quick_dot_sent(!busy);
            }
        }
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
