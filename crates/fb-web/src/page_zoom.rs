//! A tab's page at its site's zoom. The app says which ([`ZoomRule`]); this puts it on as a document commits, inside the
//! engine's own callback (the window's events are queued, and the page would lay out at the old zoom first), and tells
//! the window when the person zooms with the wheel ([`WebEvent::Zoom`]).
//!
//! The engine has a zoom of its own per host name and may bring it back after a navigation: a change in the first moments
//! of a document is that, never the person's.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use webview2_com::Microsoft::Web::WebView2::Win32::{ICoreWebView2, ICoreWebView2Controller};
use webview2_com::{
    ContentLoadingEventHandler, SourceChangedEventHandler, ZoomFactorChangedEventHandler,
};
use windows::core::BOOL;

use crate::backend::{ViewSink, WebEvent, ZoomRule};
use crate::host::get_string;

/// How long after a commit a change of the zoom is the engine's.
const SETTLE: Duration = Duration::from_millis(300);
/// Two factors this close are the same.
const SAME: f64 = 0.001;

/// The zoom of one page's view. The view owns it and the handlers hold it weakly: it holds the controller they are on.
pub(crate) struct PageZoom {
    controller: ICoreWebView2Controller,
    rule: Rc<RefCell<Option<ZoomRule>>>,
    /// The factor the page is to have: the app's, or the person's last.
    asked: Cell<f64>,
    committed: Cell<Option<Instant>>,
}

impl PageZoom {
    pub(crate) fn hear(
        controller: &ICoreWebView2Controller,
        webview: &ICoreWebView2,
        rule: Rc<RefCell<Option<ZoomRule>>>,
        sink: ViewSink,
    ) -> Rc<Self> {
        let zoom = Rc::new(Self {
            controller: controller.clone(),
            rule,
            asked: Cell::new(1.0),
            committed: Cell::new(None),
        });
        let mut token = 0i64;
        let of = |z: &Rc<Self>| -> Weak<Self> { Rc::downgrade(z) };

        let me = of(&zoom);
        let source = SourceChangedEventHandler::create(Box::new(move |w, args| {
            let new_document = args.is_none_or(|a| {
                let mut on = BOOL(0);
                // SAFETY: the live argument of this callback; `on` is a valid out value.
                unsafe { a.IsNewDocument(&mut on) }.is_err() || on.as_bool()
            });
            if let (Some(z), Some(w), true) = (me.upgrade(), w, new_document) {
                z.commit(&w);
            }
            Ok(())
        }));
        // A reload changes no address.
        let me = of(&zoom);
        let loading = ContentLoadingEventHandler::create(Box::new(move |w, _| {
            if let (Some(z), Some(w)) = (me.upgrade(), w) {
                z.commit(&w);
            }
            Ok(())
        }));
        let me = of(&zoom);
        let changed = ZoomFactorChangedEventHandler::create(Box::new(move |_, _| {
            if let Some(z) = me.upgrade() {
                z.changed(&sink);
            }
            Ok(())
        }));
        // SAFETY: the view and the handlers are live COM objects; `token` is a valid out value.
        unsafe {
            let _ = webview.add_SourceChanged(&source, &mut token);
            let _ = webview.add_ContentLoading(&loading, &mut token);
            let _ = controller.add_ZoomFactorChanged(&changed, &mut token);
        }
        zoom
    }

    /// The zoom of a page at `url`, as the app has it now.
    pub(crate) fn rule_of(&self, url: &str) -> f64 {
        let rule = self.rule.borrow().clone();
        rule.map_or(1.0, |r| r(url))
    }

    /// The engine's zoom now.
    fn now(&self) -> f64 {
        let mut f = 1.0f64;
        // SAFETY: the controller is a live COM object; `f` is a valid out value.
        match unsafe { self.controller.ZoomFactor(&mut f) } {
            Ok(()) => f,
            Err(_) => self.asked.get(),
        }
    }

    pub(crate) fn put(&self, factor: f64) {
        // First: the engine may say the change while it is made.
        self.asked.set(factor);
        // SAFETY: the controller is a live COM object.
        let _ = unsafe { self.controller.SetZoomFactor(factor) };
    }

    fn commit(&self, webview: &ICoreWebView2) {
        // SAFETY: the live sender of the callback this runs in.
        let want = self.rule_of(&get_string(|p| unsafe { webview.Source(p) }));
        let was = self.now();
        log::debug!("page zoom: a document at {want:.3} (the engine had {was:.3})");
        self.committed.set(Some(Instant::now()));
        if (want - self.asked.get()).abs() > SAME || (want - was).abs() > SAME {
            self.put(want);
        }
    }

    fn changed(&self, sink: &ViewSink) {
        let factor = self.now();
        let since = self.committed.get().map(|t| t.elapsed());
        log::debug!(
            "page zoom: the engine says {factor:.3}, asked {:.3}, {:?} after the commit",
            self.asked.get(),
            since
        );
        if (factor - self.asked.get()).abs() <= SAME {
            return;
        }
        if since.is_none_or(|t| t < SETTLE) {
            self.put(self.asked.get());
            return;
        }
        // Not set here: a fast wheel would be pulled back.
        self.asked.set(factor);
        // SAFETY: the controller is a live COM object, and so is its view.
        let Ok(webview) = (unsafe { self.controller.CoreWebView2() }) else {
            return;
        };
        // SAFETY: as above.
        let url = get_string(|p| unsafe { webview.Source(p) });
        let percent = (factor * 100.0).round().clamp(1.0, 1000.0) as u16;
        sink.send(|tab| WebEvent::Zoom { tab, url, percent });
    }
}
