//! The size of an overlay view's document (PR 17): Chrome sizes an extension's action popup to its page's preferred
//! size (the document's min-content width, its height at that width), from 25 x 25 up to 800 x 600 CSS pixels, and
//! follows it as the page changes. WebView2 has no such mode, so a script of the app measures the document and tells
//! the app through a DevTools binding ([`SIZE_BINDING`]) in an isolated world of its own ([`SIZE_WORLD`]): the page's
//! own scripts share the DOM with it but never its globals, and web messages stay off.
//!
//! - At the overlay view's start the Runtime domain goes on and the binding is named for the world. Each call becomes
//!   a `WebEvent::ContentSize`.
//! - Once a document's DOM is loaded, the script runs in a new world in it (as the page bridge's does, see
//!   [`crate::bridge`]). It measures at once, at the window's `load`, a few times in the first second (a page that
//!   sets its size from storage, as Bitwarden does), and after any change of the DOM or of the root's or body's box
//!   (a `MutationObserver` and a `ResizeObserver`, 40 ms after a change, about 4 times a second at most for a page
//!   that changes all the time). It calls the binding only when the numbers change.
//! - The measure: the root element's width set to `min-content` and its height to `auto` for one synchronous layout,
//!   then put back, through a style sheet of the script's own world that the document adopts (empty between
//!   measures): no attribute of the page changes, so neither the page's observers nor the script's own see it, and
//!   nothing is drawn in between. The scroll of every box the person scrolled, and of the window, is put back too:
//!   that layout may clamp it. So a `height: 100%` page does not report the box it was given back as its wish; a root
//!   with a size of its own in its style (a px `width` or `height`, not `auto` or a percentage) keeps it. That is
//!   read from the style, not from the box: a root of its own size is the viewport's size once the popup took it.

use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::{DOMContentLoadedEventHandler, DevToolsProtocolEventReceivedEventHandler};
use windows::core::{Interface, PCWSTR, PWSTR};

use crate::backend::{ViewSink, WebEvent};
use crate::bridge::{call, run_in_world};

/// The isolated world the measuring script runs in.
pub const SIZE_WORLD: &str = "fb-popup-size";
/// The binding the measuring script calls with `"<w>,<h>,<dpr x 1000>"`.
pub const SIZE_BINDING: &str = "fbPopupSize";

/// Chrome's limits for an action popup, in CSS pixels (`ExtensionPopup::kMinSize` and `kMaxSize`).
pub const MIN_W: u32 = 25;
pub const MIN_H: u32 = 25;
pub const MAX_W: u32 = 800;
pub const MAX_H: u32 = 600;

/// The measuring script (see the module's notes). Runs once per document.
pub const SCRIPT: &str = r#"(() => {
  const send = globalThis.fbPopupSize;
  if (typeof send !== 'function' || window.top !== window) return;
  let last = '', timer = 0, recent = [];
  // The boxes the person scrolled: the measure's layout may clamp their scroll, so it is put back after it.
  const scrolled = new Set();
  document.addEventListener('scroll', (e) => { if (e.target && e.target.nodeType === 1) scrolled.add(e.target); }, true);
  const px = (v) => parseFloat(v) || 0;
  // The measure's override lives in a sheet of this world's own that the document adopts, empty between measures:
  // no attribute of the page changes, so the page's own observers never see a measure.
  let sheet = null;
  try { sheet = new CSSStyleSheet(); } catch (e) {}
  const RULE = ':root { width: min-content !important; height: auto !important }';
  // A size of the root's own on an axis: a length from the page's style (`width: 700px`), not `auto` or a
  // percentage (a `height: 100%` root is the viewport's size, not a wish).
  const own = (d, p) => {
    try { const v = d.computedStyleMap().get(p); return !!v && v.unit === 'px'; } catch (e) { return false; }
  };
  const measure = () => {
    const d = document.documentElement;
    if (!d || !sheet) return;
    const cs = getComputedStyle(d);
    const mx = px(cs.marginLeft) + px(cs.marginRight), my = px(cs.marginTop) + px(cs.marginBottom);
    const ownW = own(d, 'width'), ownH = own(d, 'height');
    const box = d.getBoundingClientRect();
    for (const e of scrolled) if (!e.isConnected) scrolled.delete(e);
    const at = [...scrolled].map((e) => [e, e.scrollLeft, e.scrollTop]);
    const win = [scrollX, scrollY];
    // The page may have set its own list of adopted sheets since: ours goes (back) in at its end.
    const list = document.adoptedStyleSheets;
    if (!list.includes(sheet)) document.adoptedStyleSheets = [...list, sheet];
    sheet.replaceSync(RULE);
    const r = d.getBoundingClientRect();
    sheet.replaceSync('');
    for (const [e, l, t] of at) { if (e.scrollLeft !== l) e.scrollLeft = l; if (e.scrollTop !== t) e.scrollTop = t; }
    if (scrollX !== win[0] || scrollY !== win[1]) scrollTo(win[0], win[1]);
    let w = r.width + mx, h = r.height + my;
    if (ownW) w = Math.max(w, box.width + mx);
    if (ownH) h = Math.max(h, box.height + my);
    const msg = Math.ceil(w - 0.01) + ',' + Math.ceil(h - 0.01) + ',' + Math.round(devicePixelRatio * 1000);
    if (msg !== last) { last = msg; send(msg); }
  };
  // 40 ms after a change; a page that changes all the time (a spinner, a clock) is measured at most about 4 times a
  // second once it made 5 measures in the last second.
  const soon = () => {
    if (timer) return;
    const now = performance.now();
    recent = recent.filter((t) => now - t < 1000);
    timer = setTimeout(() => { timer = 0; recent.push(performance.now()); measure(); }, recent.length >= 5 ? 250 : 40);
  };
  const mo = new MutationObserver(soon);
  mo.observe(document, { subtree: true, childList: true, attributes: true, characterData: true });
  const ro = new ResizeObserver(soon);
  ro.observe(document.documentElement);
  if (document.body) ro.observe(document.body);
  addEventListener('load', soon);
  for (const t of [100, 300, 700, 1200]) setTimeout(measure, t);
  measure();
})()"#;

/// The popup is not a tab (PR 17). In Chrome `chrome.tabs.getCurrent()` answers `undefined` in an action popup
/// ("a non-tab context"). WebView2's extension system sees every view as a tab, so in our popup it answered with
/// one, and Bitwarden (2026.11.0) took itself to be open in a tab: it then never sets its popup width (480 CSS px)
/// and its page was 48 px wide. Run in the popup's own world before its scripts, at each of its documents.
pub const NOT_A_TAB: &str = r#"(() => {
  try {
    if (window.top !== window || location.protocol !== 'chrome-extension:') return;
    const tabs = globalThis.chrome && chrome.tabs;
    if (!tabs || typeof tabs.getCurrent !== 'function') return;
    const getCurrent = function getCurrent(callback) {
      if (typeof callback === 'function') { setTimeout(() => callback(undefined), 0); return undefined; }
      return Promise.resolve(undefined);
    };
    Object.defineProperty(tabs, 'getCurrent', { value: getCurrent, configurable: true, writable: true });
  } catch (e) {}
})();"#;

/// A size as the page wants it: CSS pixels and the device pixels per CSS pixel (thousandths).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Wish {
    pub w: u32,
    pub h: u32,
    pub dpr_milli: u32,
}

/// The binding's payload (`"<w>,<h>,<dpr x 1000>"`), clamped to Chrome's limits. None: not three numbers.
pub fn parse(payload: &str) -> Option<Wish> {
    let mut it = payload.split(',').map(|p| p.trim().parse::<u64>().ok());
    let (w, h, dpr) = (it.next()??, it.next()??, it.next()??);
    if it.next().is_some() {
        return None;
    }
    let clamp = |v: u64, lo: u32, hi: u32| u32::try_from(v).unwrap_or(u32::MAX).clamp(lo, hi);
    Some(Wish {
        w: clamp(w, MIN_W, MAX_W),
        h: clamp(h, MIN_H, MAX_H),
        dpr_milli: clamp(dpr, 1, 100_000),
    })
}

/// The parameters of the binding's add.
pub fn binding_params() -> String {
    serde_json::json!({ "name": SIZE_BINDING, "executionContextName": SIZE_WORLD }).to_string()
}

/// A `Runtime.bindingCalled` event's payload, when the call is to our binding.
pub fn called(json: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    if v.get("name")?.as_str()? != SIZE_BINDING {
        return None;
    }
    Some(v.get("payload")?.as_str()?.to_string())
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn get_string(f: impl FnOnce(*mut PWSTR) -> windows::core::Result<()>) -> String {
    let mut p = PWSTR::null();
    match f(&mut p) {
        Ok(()) => webview2_com::take_pwstr(p),
        Err(_) => String::new(),
    }
}

/// Sets up the measuring of an overlay view: its binding's calls are heard and become `WebEvent::ContentSize`, and
/// each of its documents gets the script once its DOM is loaded.
pub(crate) fn hear(webview: &ICoreWebView2, sink: ViewSink) {
    let name = wide("Runtime.bindingCalled");
    // SAFETY: a live view; `name` is NUL-terminated and outlives the call.
    match unsafe { webview.GetDevToolsProtocolEventReceiver(PCWSTR(name.as_ptr())) } {
        Ok(receiver) => {
            let h = DevToolsProtocolEventReceivedEventHandler::create(Box::new(move |_w, args| {
                let Some(args) = args else { return Ok(()) };
                // SAFETY: `args` is the live argument of this callback.
                let json = get_string(|p| unsafe { args.ParameterObjectAsJson(p) });
                if let Some(wish) = called(&json).as_deref().and_then(parse) {
                    sink.send(|tab| WebEvent::ContentSize {
                        tab,
                        w: wish.w,
                        h: wish.h,
                        dpr_milli: wish.dpr_milli,
                    });
                }
                Ok(())
            }));
            let mut token = 0i64;
            // SAFETY: the receiver and the handler are live COM objects; `token` is a valid out value.
            let _ = unsafe { receiver.add_DevToolsProtocolEventReceived(&h, &mut token) };
        }
        Err(_) => log::warn!("the popup's size cannot be heard"),
    }
    let Ok(w2) = webview.cast::<ICoreWebView2_2>() else {
        return;
    };
    let h = DOMContentLoadedEventHandler::create(Box::new(move |w, _args| {
        if let Some(w) = w {
            run_in_world(&w, SIZE_WORLD, SCRIPT.to_string());
        }
        Ok(())
    }));
    let mut token = 0i64;
    // SAFETY: `w2` and the handler are live COM objects.
    let _ = unsafe { w2.add_DOMContentLoaded(&h, &mut token) };
}

/// Readies an overlay view before its first navigation, then runs `then` (the navigation): the Runtime domain and
/// the size binding go on, and [`NOT_A_TAB`] is added for each new document. The calls are answered in order, so
/// `then` runs once all are in place: a navigation sent before that loses the script for its first document (seen
/// 2026-12-06 with Bitwarden: the first document never ran it, a reload did). Not
/// `AddScriptToExecuteOnDocumentCreated`: it did not run in the extension's page in our checks; the DevTools call
/// does, with the Page domain on.
pub(crate) fn prepare(webview: &ICoreWebView2, then: impl FnOnce() + 'static) {
    call(webview, "Runtime.enable", "{}", |a| {
        if a.is_none() {
            log::warn!("the popup sizer's Runtime.enable failed");
        }
    });
    call(webview, "Runtime.addBinding", &binding_params(), |a| {
        if a.is_none() {
            log::warn!("the popup sizer's binding could not be added");
        }
    });
    call(webview, "Page.enable", "{}", |_| {});
    let source = format!("{NOT_A_TAB}\n{}", crate::ext_workers::SAFE_WINDOWS);
    let params = serde_json::json!({ "source": source }).to_string();
    call(
        webview,
        "Page.addScriptToEvaluateOnNewDocument",
        &params,
        move |a| {
            if a.is_none() {
                log::warn!("the popup's not-a-tab script could not be added");
            }
            then();
        },
    );
}

/// [`prepare`] for a window an extension asked for: to its page it is a tab, as in Chrome, and its size is the app's.
pub(crate) fn prepare_window(webview: &ICoreWebView2, then: impl FnOnce() + 'static) {
    call(webview, "Page.enable", "{}", |_| {});
    let params = serde_json::json!({ "source": crate::ext_workers::SAFE_WINDOWS }).to_string();
    call(
        webview,
        "Page.addScriptToEvaluateOnNewDocument",
        &params,
        move |a| {
            if a.is_none() {
                log::warn!("the extension window's script could not be added");
            }
            then();
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wish_is_three_numbers_clamped_to_chromes_limits() {
        assert_eq!(
            parse("480,600,2250"),
            Some(Wish {
                w: 480,
                h: 600,
                dpr_milli: 2250
            })
        );
        assert_eq!(
            parse("4000,9000,1000"),
            Some(Wish {
                w: MAX_W,
                h: MAX_H,
                dpr_milli: 1000
            })
        );
        assert_eq!(
            parse("0,3,0"),
            Some(Wish {
                w: MIN_W,
                h: MIN_H,
                dpr_milli: 1
            })
        );
        for bad in ["", "1,2", "1,2,3,4", "a,2,3", "-1,2,3", "1.5,2,3"] {
            assert_eq!(parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn only_a_call_of_the_size_binding_is_heard() {
        let ok = r#"{"name":"fbPopupSize","payload":"480,600,1000","executionContextId":3}"#;
        assert_eq!(called(ok).as_deref(), Some("480,600,1000"));
        assert!(called(r#"{"name":"fbBridge","payload":"1,2,3"}"#).is_none());
        assert!(called("nope").is_none());
        let b: serde_json::Value = serde_json::from_str(&binding_params()).unwrap();
        assert_eq!(
            (b["name"].clone(), b["executionContextName"].clone()),
            (SIZE_BINDING.into(), SIZE_WORLD.into())
        );
    }
}
