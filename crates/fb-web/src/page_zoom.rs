//! A tab's page at its site's zoom. The app says which ([`ZoomRule`]); this puts it on as a document commits, inside the
//! engine's own callback (the window's events are queued, and the page would lay out at the old zoom first), and tells
//! the window when the person zooms with the wheel, or with a key the page left to the engine ([`WebEvent::Zoom`]).
//!
//! The engine has a zoom of its own per host name and may bring it back after a navigation: a change in the first moments
//! of a document is that, unless a zoom key was pressed in them.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use webview2_com::Microsoft::Web::WebView2::Win32::{
    COREWEBVIEW2_KEY_EVENT_KIND, COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN, ICoreWebView2,
    ICoreWebView2Controller,
};
use webview2_com::{
    AcceleratorKeyPressedEventHandler, ContentLoadingEventHandler, SourceChangedEventHandler,
    ZoomFactorChangedEventHandler,
};
use windows::core::BOOL;

use crate::backend::{ViewSink, WebEvent, ZoomRule};
use crate::host::{get_string, modifier_down};

/// How long after a commit a change of the zoom is the engine's.
const SETTLE: Duration = Duration::from_millis(300);
/// Two factors this close are the same.
const SAME: f64 = 0.001;

/// The zoom of one page's view. The view owns it and the handlers hold it weakly: it holds the controller they are on.
pub(crate) struct PageZoom {
    controller: ICoreWebView2Controller,
    tab: String,
    rule: Rc<RefCell<Option<ZoomRule>>>,
    /// The factor the page is to have: the app's, or the person's last.
    asked: Cell<f64>,
    committed: Cell<Option<Instant>>,
    /// A zoom key was pressed in the page since the commit.
    keyed: Cell<bool>,
}

/// Ctrl with one of these is the engine's zoom key: + - 0, the numpad's too.
fn is_zoom_key(vk: u32) -> bool {
    matches!(vk, 0xBB | 0xBD | 0x30 | 0x6B | 0x6D | 0x60)
}

impl PageZoom {
    pub(crate) fn hear(
        controller: &ICoreWebView2Controller,
        webview: &ICoreWebView2,
        (tab, rule): (&str, Rc<RefCell<Option<ZoomRule>>>),
        sink: ViewSink,
    ) -> Rc<Self> {
        let zoom = Rc::new(Self {
            controller: controller.clone(),
            tab: tab.to_string(),
            rule,
            asked: Cell::new(1.0),
            committed: Cell::new(None),
            keyed: Cell::new(false),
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
        let me = of(&zoom);
        let key = AcceleratorKeyPressedEventHandler::create(Box::new(move |_, args| {
            let (mut kind, mut vk) = (COREWEBVIEW2_KEY_EVENT_KIND(0), 0u32);
            if let (Some(z), Some(args)) = (me.upgrade(), args) {
                // SAFETY: the live argument of this callback; both are valid out values.
                unsafe {
                    let _ = args.KeyEventKind(&mut kind);
                    let _ = args.VirtualKey(&mut vk);
                }
                if kind == COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN
                    && is_zoom_key(vk)
                    && modifier_down(0x11)
                {
                    z.keyed.set(true);
                }
            }
            Ok(())
        }));
        // SAFETY: the view and the handlers are live COM objects; `token` is a valid out value.
        unsafe {
            let _ = controller.add_AcceleratorKeyPressed(&key, &mut token);
            let _ = webview.add_SourceChanged(&source, &mut token);
            let _ = webview.add_ContentLoading(&loading, &mut token);
            let _ = controller.add_ZoomFactorChanged(&changed, &mut token);
        }
        zoom
    }

    /// The zoom of a page at `url`, as the app has it now.
    pub(crate) fn rule_of(&self, url: &str) -> f64 {
        let rule = self.rule.borrow().clone();
        rule.map_or(1.0, |r| r(&self.tab, url))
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
        self.keyed.set(false);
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
        if since.is_none_or(|t| t < SETTLE) && !self.keyed.get() {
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
