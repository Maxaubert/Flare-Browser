//! The engine's side of the page bridge (PR 14, [`crate::backend::PageBridger`]): a script of the app in an isolated
//! world of its own ([`BRIDGE_WORLD`]) of a tab's page, with a DevTools binding ([`BRIDGE_BINDING`]) in that world
//! only as its way to the app. The page's own scripts share the DOM with it but never its globals, so they can neither
//! see nor call it, and nothing is left on the page's `window`.
//!
//! - At the view's start its `Runtime.bindingCalled` events are heard; each call of ours becomes a `WebEvent::Bridge`
//!   with the world's execution context.
//! - At each navigation of the main frame the Runtime domain is turned on when the new address is one the bridge has
//!   a script for (the binding's calls are reported only then). It is turned off once a new document at another
//!   address commits (not at the start: a navigation that never commits leaves the store's document and its
//!   binding in place), so no other site runs with it for the bridge ([`crate::runtime_use`] shares it with the watch
//!   of a local page's errors). `Runtime.addBinding` names the binding for the bridge's
//!   world with each turn on (turning it off drops it).
//! - Once a main-frame document's DOM is loaded, at such an address, the script runs in a new world of the bridge's in
//!   it (`Page.createIsolatedWorld`, then `Runtime.evaluate`): one world per document. (Not
//!   `Page.addScriptToEvaluateOnNewDocument`: added at a navigation's start, it missed the new document when the
//!   navigation moved to another renderer process, as a first load from `about:blank` does; checked 2026-12-06.) A
//!   store's moves inside one document (`history.pushState`) keep the document and its script, which follows them.
//! - The app answers with `Runtime.evaluate` in that context, never as the person's gesture.

use std::rc::Rc;

use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::{
    CallDevToolsProtocolMethodCompletedHandler, DOMContentLoadedEventHandler,
    DevToolsProtocolEventReceivedEventHandler,
};
use windows::core::{Interface, PCWSTR, PWSTR};

use crate::backend::{BRIDGE_BINDING, BRIDGE_WORLD, PageBridge, ViewSink, WebEvent};
use crate::filter::Cell;
use crate::runtime_use::RuntimeUse;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub(crate) fn get_string(f: impl FnOnce(*mut PWSTR) -> windows::core::Result<()>) -> String {
    let mut p = PWSTR::null();
    match f(&mut p) {
        Ok(()) => webview2_com::take_pwstr(p),
        Err(_) => String::new(),
    }
}

/// How much of a long text's end is read with its start.
const END_READ: usize = 64;

/// [`get_string`], but no more than the first `max` characters (UTF-16) are copied; and when more came, the text's last
/// ones ([`END_READ`]).
fn get_start(
    max: usize,
    f: impl FnOnce(*mut PWSTR) -> windows::core::Result<()>,
) -> (String, Option<String>) {
    let mut p = PWSTR::null();
    if f(&mut p).is_err() || p.is_null() {
        return (String::new(), None);
    }
    // SAFETY: the string is ours until `take_pwstr` frees it, and ends with a NUL.
    let all = unsafe { p.as_wide() };
    let end = (all.len() > max)
        .then(|| String::from_utf16_lossy(&all[all.len().saturating_sub(END_READ)..]));
    if end.is_some() {
        // SAFETY: `max` is a place inside the string; `all` is not used any more.
        unsafe { *p.0.add(max) = 0 };
    }
    (webview2_com::take_pwstr(p), end)
}

/// Calls the DevTools method `method` with `params`; `then` gets the answer's JSON (None: it failed).
pub(crate) fn call(
    webview: &ICoreWebView2,
    method: &str,
    params: &str,
    then: impl FnOnce(Option<String>) + 'static,
) {
    // Shared with the handler: a call refused at once never reaches it, and `then` still runs (with None).
    let then = std::rc::Rc::new(std::cell::RefCell::new(Some(then)));
    let held = std::rc::Rc::clone(&then);
    let h = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |err, json| {
        let f = held.borrow_mut().take();
        if let Some(f) = f {
            f(err.is_ok().then_some(json));
        }
        Ok(())
    }));
    let (m, p) = (wide(method), wide(params));
    // SAFETY: a live view and handler; both strings are NUL-terminated and outlive the call.
    let r =
        unsafe { webview.CallDevToolsProtocolMethod(PCWSTR(m.as_ptr()), PCWSTR(p.as_ptr()), &h) };
    if let Err(e) = r {
        log::warn!("the DevTools call {method}: {}", e.message());
        let f = then.borrow_mut().take();
        if let Some(f) = f {
            f(None);
        }
    }
}

/// Hears the DevTools event `name` of the view: `got` has its parameters (JSON), once its domain is on.
pub(crate) fn hear(
    webview: &ICoreWebView2,
    name: &'static str,
    got: impl Fn(&ICoreWebView2, String) + 'static,
) {
    hear_start(webview, name, usize::MAX, move |w, json, _| got(w, json));
}

/// [`hear`], with no more than the first `max` characters of an event's parameters, and their end when more came.
pub(crate) fn hear_start(
    webview: &ICoreWebView2,
    name: &'static str,
    max: usize,
    got: impl Fn(&ICoreWebView2, String, Option<String>) + 'static,
) {
    let wide_name = wide(name);
    // SAFETY: a live view; `wide_name` is NUL-terminated and outlives the call.
    let receiver = unsafe { webview.GetDevToolsProtocolEventReceiver(PCWSTR(wide_name.as_ptr())) };
    let Ok(receiver) = receiver else {
        log::warn!("the DevTools event {name} cannot be heard");
        return;
    };
    let h = DevToolsProtocolEventReceivedEventHandler::create(Box::new(move |w, args| {
        if let (Some(w), Some(args)) = (w, args) {
            // SAFETY: `args` is the live argument of this callback.
            let (json, end) = get_start(max, |p| unsafe { args.ParameterObjectAsJson(p) });
            got(&w, json, end);
        }
        Ok(())
    }));
    let mut token = 0i64;
    // SAFETY: the receiver and the handler are live COM objects; `token` is a valid out value.
    let _ = unsafe { receiver.add_DevToolsProtocolEventReceived(&h, &mut token) };
}

/// The parameters of the binding's add.
pub fn binding_params() -> String {
    serde_json::json!({ "name": BRIDGE_BINDING, "executionContextName": BRIDGE_WORLD }).to_string()
}

/// The parameters of a new isolated world named `world` in the frame `frame`.
pub fn world_params(frame: &str, world: &str) -> String {
    serde_json::json!({ "frameId": frame, "worldName": world }).to_string()
}

/// The parameters of an evaluation in the world `context`: never the person's gesture.
pub fn reply_params(context: i64, js: &str) -> String {
    serde_json::json!({
        "expression": js,
        "contextId": context,
        "returnByValue": true,
        "userGesture": false,
        "silent": true,
    })
    .to_string()
}

/// A `Runtime.bindingCalled` event's parameters: the text and the context, when the call is to our binding.
pub fn called(json: &str) -> Option<(i64, String)> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    if v.get("name")?.as_str()? != BRIDGE_BINDING {
        return None;
    }
    let context = v.get("executionContextId")?.as_i64()?;
    let payload = v.get("payload")?.as_str()?.to_string();
    Some((context, payload))
}

/// The main frame's id in a `Page.getFrameTree` answer.
pub fn main_frame(json: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    Some(v["frameTree"]["frame"]["id"].as_str()?.to_string())
}

/// The context id in a `Page.createIsolatedWorld` answer.
pub fn world_context(json: &str) -> Option<i64> {
    serde_json::from_str::<serde_json::Value>(json).ok()?["executionContextId"].as_i64()
}

/// One page's bridge.
#[derive(Clone)]
pub(crate) struct DocBridge {
    source: Cell<PageBridge>,
    /// The view's Runtime domain, shared with the watch of a local page's errors.
    runtime: Rc<RuntimeUse>,
}

impl DocBridge {
    pub(crate) fn new(source: Cell<PageBridge>, runtime: Rc<RuntimeUse>) -> Self {
        Self { source, runtime }
    }

    /// The script for `url`, when the bridge has one.
    fn script(source: &Cell<PageBridge>, url: &str) -> Option<String> {
        source
            .try_borrow()
            .ok()
            .and_then(|s| s.clone())
            .and_then(|s| s.script(url))
    }

    /// The view is new: its binding's calls are heard, and its documents get the script once their DOM is loaded.
    pub(crate) fn hear(&self, webview: &ICoreWebView2, sink: ViewSink) {
        hear(webview, "Runtime.bindingCalled", move |_, json| {
            if let Some((context, payload)) = called(&json) {
                sink.send(|tab| WebEvent::Bridge {
                    tab,
                    context,
                    payload,
                });
            }
        });
        let Ok(w2) = webview.cast::<ICoreWebView2_2>() else {
            return;
        };
        let source = Rc::clone(&self.source);
        let h = DOMContentLoadedEventHandler::create(Box::new(move |w, _args| {
            let Some(w) = w else { return Ok(()) };
            // SAFETY: `w` is the live sender of this callback.
            let url = get_string(|p| unsafe { w.Source(p) });
            if let Some(js) = Self::script(&source, &url) {
                run_now(&w, js);
            }
            Ok(())
        }));
        let mut token = 0i64;
        // SAFETY: `w2` and the handler are live COM objects.
        let _ = unsafe { w2.add_DOMContentLoaded(&h, &mut token) };
    }

    /// The page's main frame is going to `url`: the Runtime domain (and the binding) is turned on for an address the
    /// bridge has a script for. It is never turned off here: a navigation that does not commit (a download, a 204,
    /// Stop, a failed load) leaves the store's document in place, and its binding must stay. [`Self::committed`]
    /// turns it off once another document is in place.
    pub(crate) fn navigating(&self, webview: &ICoreWebView2, url: &str) {
        if Self::script(&self.source, url).is_some() {
            self.runtime.set_bridge(webview, true);
        }
    }

    /// A new main-frame document at `url` is in place: the Runtime domain is on only when the bridge has a script
    /// for it.
    pub(crate) fn committed(&self, webview: &ICoreWebView2, url: &str) {
        let want = Self::script(&self.source, url).is_some();
        self.runtime.committed(webview, url, want);
    }
}

/// Runs `source` now in a new world of the bridge's in the main frame's document.
fn run_now(webview: &ICoreWebView2, source: String) {
    run_in_world(webview, BRIDGE_WORLD, source);
}

/// Runs `source` now in a new isolated world named `world` in the main frame's document.
pub(crate) fn run_in_world(webview: &ICoreWebView2, world: &'static str, source: String) {
    let view = webview.clone();
    call(webview, "Page.getFrameTree", "{}", move |answer| {
        let Some(frame) = answer.as_deref().and_then(main_frame) else {
            log::warn!("the {world} world found no main frame");
            return;
        };
        let view2 = view.clone();
        call(
            &view,
            "Page.createIsolatedWorld",
            &world_params(&frame, world),
            move |answer| match answer.as_deref().and_then(world_context) {
                Some(context) => reply(&view2, context, &source),
                None => log::warn!("the {world} world could not be made"),
            },
        );
    });
}

/// Runs `js` in the bridge's world `context` of the page (an answer to its call).
pub(crate) fn reply(webview: &ICoreWebView2, context: i64, js: &str) {
    call(
        webview,
        "Runtime.evaluate",
        &reply_params(context, js),
        |_| {},
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_text_is_read_to_its_limit() {
        let read = |max| {
            get_start(max, |p| {
                // SAFETY: a valid out value; the string is freed by its reader.
                unsafe { *p = webview2_com::pwstr_from_str("abcdef") };
                Ok(())
            })
        };
        assert_eq!(read(3), ("abc".to_string(), Some("abcdef".to_string())));
        for max in [6, 7, usize::MAX] {
            assert_eq!(read(max), ("abcdef".to_string(), None), "{max}");
        }
    }

    #[test]
    fn only_a_call_of_our_binding_is_heard() {
        let ok = r#"{"name":"fbBridge","payload":"{\"kind\":\"click\"}","executionContextId":7}"#;
        assert_eq!(called(ok), Some((7, r#"{"kind":"click"}"#.to_string())));
        assert!(called(r#"{"name":"other","payload":"x","executionContextId":7}"#).is_none());
        assert!(called(r#"{"name":"fbBridge","payload":"x"}"#).is_none());
        assert!(called("nope").is_none());
    }

    #[test]
    fn the_script_lives_in_the_bridges_world_and_answers_are_never_a_gesture() {
        let w: serde_json::Value = serde_json::from_str(&world_params("F1", BRIDGE_WORLD)).unwrap();
        assert_eq!(
            (w["frameId"].clone(), w["worldName"].clone()),
            ("F1".into(), BRIDGE_WORLD.into())
        );
        let b: serde_json::Value = serde_json::from_str(&binding_params()).unwrap();
        assert_eq!(
            (b["name"].clone(), b["executionContextName"].clone()),
            (BRIDGE_BINDING.into(), BRIDGE_WORLD.into())
        );
        let r: serde_json::Value = serde_json::from_str(&reply_params(4, "go()")).unwrap();
        assert_eq!(
            (r["contextId"].clone(), r["userGesture"].clone()),
            (4.into(), false.into())
        );
        assert_eq!(
            main_frame(r#"{"frameTree":{"frame":{"id":"AB12"},"childFrames":[]}}"#).as_deref(),
            Some("AB12")
        );
        assert_eq!(world_context(r#"{"executionContextId":9}"#), Some(9));
        assert!(main_frame("{}").is_none() && world_context("{}").is_none());
    }
}
