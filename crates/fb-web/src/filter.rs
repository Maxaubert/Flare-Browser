//! The engine's side of the ad blocker (spec section 9): every request of a tab's page goes past the app's
//! [`RequestFilter`] (`WebResourceRequested` on `*`), and each navigation of the page swaps in the script the app's
//! [`PageScripts`] gives for its address (`AddScriptToExecuteOnDocumentCreated`, added as the navigation starts).
//! That add is the script's only way into a document, so it runs once per document with no mark on the page's
//! `window` (a mark would be readable by every site). Only a tab's page is filtered, never an overlay view (an
//! extension's popup), and the page's own main-frame document is never asked about.
//! Once the main frame's document is parsed, its class names and ids are read (a script of ours, so the page never
//! talks to the app) and the scripter's generic hide rules for them are run in it.
//!
//! Our scripts run through DevTools' `Runtime.evaluate` with `userGesture: false`, never `ExecuteScript`: a script
//! run by `ExecuteScript` counts as the person's click, and the page could then open a popup on its own.
//!
//! The handlers hold the filter's cell and the view's sink, never the host: a callback that comes while the app is
//! busy cannot re-enter it. The filter is asked with the cell borrowed for the call only; a cell that is being set
//! lets the request go.

use std::cell::RefCell;
use std::rc::Rc;

use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::{
    AddScriptToExecuteOnDocumentCreatedCompletedHandler,
    CallDevToolsProtocolMethodCompletedHandler, ContentLoadingEventHandler,
    DOMContentLoadedEventHandler, WebResourceRequestedEventHandler,
};
use windows::core::{Interface, PCWSTR, PWSTR, w};

use crate::backend::{PageScripts, RequestFilter, ResourceKind, ViewSink, WebEvent, WebRequest};

/// The filter or the scripts as the app set them (None: none).
pub(crate) type Cell<T> = Rc<RefCell<Option<T>>>;

/// The navigation of the page's main frame that began last (its number, where it goes and the page it left), as
/// `NavigationStarting` said it: the document it goes to is never filtered.
pub(crate) type MainDocument = Rc<RefCell<Option<(u64, String, String)>>>;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// The `Runtime.evaluate` parameters for `js`: its value comes back as JSON, and it is never the person's gesture.
pub fn evaluate_params(js: &str) -> String {
    serde_json::json!({
        "expression": js,
        "returnByValue": true,
        "userGesture": false,
        "silent": true,
    })
    .to_string()
}

/// Runs `js` in the main frame's page world with no gesture; `then` gets the answer's JSON (None: it failed).
fn evaluate(webview: &ICoreWebView2, js: &str, then: impl FnOnce(Option<String>) + 'static) {
    let mut then = Some(then);
    let h = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |err, json| {
        if let Some(f) = then.take() {
            f(err.is_ok().then_some(json));
        }
        Ok(())
    }));
    let (m, p) = (wide("Runtime.evaluate"), wide(&evaluate_params(js)));
    // SAFETY: a live view and handler; both strings are NUL-terminated and outlive the call.
    let _ =
        unsafe { webview.CallDevToolsProtocolMethod(PCWSTR(m.as_ptr()), PCWSTR(p.as_ptr()), &h) };
}

fn get_string(f: impl FnOnce(*mut PWSTR) -> windows::core::Result<()>) -> String {
    let mut p = PWSTR::null();
    match f(&mut p) {
        Ok(()) => webview2_com::take_pwstr(p),
        Err(_) => String::new(),
    }
}

/// The kind of a request the engine names by its resource context. A document is a frame's (the main frame's own
/// is told apart by its address before this is asked).
pub fn resource_kind(context: i32) -> ResourceKind {
    match COREWEBVIEW2_WEB_RESOURCE_CONTEXT(context) {
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT => ResourceKind::SubFrame,
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_SCRIPT => ResourceKind::Script,
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE => ResourceKind::Image,
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_STYLESHEET => ResourceKind::Stylesheet,
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FONT => ResourceKind::Font,
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_MEDIA | COREWEBVIEW2_WEB_RESOURCE_CONTEXT_TEXT_TRACK => {
            ResourceKind::Media
        }
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_XML_HTTP_REQUEST
        | COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FETCH
        | COREWEBVIEW2_WEB_RESOURCE_CONTEXT_EVENT_SOURCE => ResourceKind::Xhr,
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_WEBSOCKET => ResourceKind::WebSocket,
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_PING
        | COREWEBVIEW2_WEB_RESOURCE_CONTEXT_CSP_VIOLATION_REPORT => ResourceKind::Ping,
        _ => ResourceKind::Other,
    }
}

/// An address without its `#fragment` (the engine's request never has one; a navigation may).
pub fn without_fragment(url: &str) -> &str {
    url.split('#').next().unwrap_or(url)
}

/// Is this request the page's own main-frame document (never filtered)?
pub fn is_main_document(context: i32, url: &str, main: &str) -> bool {
    COREWEBVIEW2_WEB_RESOURCE_CONTEXT(context) == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT
        && without_fragment(url) == without_fragment(main)
}

/// Sends the page's watched requests ([`watch_requests`]) past the app's filter. A blocked one gets an empty 403
/// answer (the page sees a failed load) and the tab is told.
pub(crate) fn filter_requests(
    webview: &ICoreWebView2,
    env: &ICoreWebView2Environment,
    filter: Cell<RequestFilter>,
    main: MainDocument,
    sink: ViewSink,
) {
    let env = env.clone();
    let h = WebResourceRequestedEventHandler::create(Box::new(move |w, args| {
        let (Some(w), Some(args)) = (w, args) else {
            return Ok(());
        };
        // The filter is taken out for the call (a clone of the Rc), so the cell is never borrowed while it runs.
        let Some(f) = filter.try_borrow().ok().and_then(|f| f.clone()) else {
            return Ok(());
        };
        // SAFETY: `args` is the live argument of this callback.
        let Ok(request) = (unsafe { args.Request() }) else {
            return Ok(());
        };
        // SAFETY: `request` is live for the whole callback.
        let url = get_string(|p| unsafe { request.Uri(p) });
        let mut context = COREWEBVIEW2_WEB_RESOURCE_CONTEXT(0);
        // SAFETY: as above; `context` is a valid out value.
        let _ = unsafe { args.ResourceContext(&mut context) };
        let is_main = main.try_borrow().is_ok_and(|m| {
            m.as_ref()
                .is_some_and(|(_, to, _)| is_main_document(context.0, &url, to))
        });
        if is_main {
            return Ok(());
        }
        // SAFETY: `w` is the live sender of this callback.
        let page = get_string(|p| unsafe { w.Source(p) });
        // SAFETY: as above.
        let method = get_string(|p| unsafe { request.Method(p) }).to_ascii_lowercase();
        let blocked = f(&WebRequest {
            url: &url,
            page: &page,
            kind: resource_kind(context.0),
            method: &method,
        });
        if blocked {
            // SAFETY: a live environment; the two texts are static NUL-terminated strings.
            let answer = unsafe { env.CreateWebResourceResponse(None, 403, w!("Blocked"), w!("")) };
            if let Ok(answer) = answer {
                // SAFETY: as above.
                let _ = unsafe { args.SetResponse(&answer) };
                sink.send(|tab| WebEvent::Blocked { tab });
            }
        }
        Ok(())
    }));
    let mut token = 0i64;
    // SAFETY: `webview` and the handler are live COM objects; `token` is a valid out value.
    let _ = unsafe { webview.add_WebResourceRequested(&h, &mut token) };
}

/// Starts (`on`) or stops sending every request of the page to the handler of [`filter_requests`]: a watched
/// request waits for the app, so none is while there is nothing to block (audit 2026-12-13, 19). Every source the
/// engine can name (workers too) is watched where the runtime knows them, else the page's documents.
pub(crate) fn watch_requests(webview: &ICoreWebView2, on: bool) {
    let all = webview.cast::<ICoreWebView2_22>().and_then(|w22| {
        let (context, sources) = (
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
            COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_ALL,
        );
        // SAFETY: a live view; the filter text is a static NUL-terminated string.
        unsafe {
            if on {
                w22.AddWebResourceRequestedFilterWithRequestSourceKinds(w!("*"), context, sources)
            } else {
                w22.RemoveWebResourceRequestedFilterWithRequestSourceKinds(
                    w!("*"),
                    context,
                    sources,
                )
            }
        }
    });
    if all.is_err() {
        // SAFETY: as above.
        let r = unsafe {
            if on {
                webview
                    .AddWebResourceRequestedFilter(w!("*"), COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL)
            } else {
                webview.RemoveWebResourceRequestedFilter(
                    w!("*"),
                    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
                )
            }
        };
        if let Err(e) = r {
            log::warn!("the request filter could not be changed: {}", e.message());
        }
    }
}

/// The script of the page's current address, swapped at each navigation of its main frame.
#[derive(Default)]
struct Current {
    /// The engine's id of the script added for the documents now (None: none, or not answered yet).
    id: Option<String>,
    /// Counts the swaps: an answer for an older one removes its script at once.
    seq: u64,
    /// The view is a page's window and its first page has not come yet ([`DocScripts::hear_window`]).
    window: bool,
}

/// One page's scripts from the app's [`PageScripts`].
#[derive(Clone)]
pub(crate) struct DocScripts {
    source: Cell<PageScripts>,
    current: Rc<RefCell<Current>>,
}

impl DocScripts {
    pub(crate) fn new(source: Cell<PageScripts>) -> Self {
        Self {
            source,
            current: Rc::default(),
        }
    }

    /// The page's main frame is going to `url`: the script of the last address goes and this one's comes.
    pub(crate) fn navigating(&self, webview: &ICoreWebView2, url: &str) {
        let Some(source) = self.source.try_borrow().ok().and_then(|s| s.clone()) else {
            return;
        };
        let js = source.script(url);
        let Ok(mut cur) = self.current.try_borrow_mut() else {
            return;
        };
        if cur.window {
            return;
        }
        cur.seq += 1;
        if let Some(old) = cur.id.take() {
            let old = wide(&old);
            // SAFETY: a live view; `old` is NUL-terminated and outlives the call.
            let _ = unsafe { webview.RemoveScriptToExecuteOnDocumentCreated(PCWSTR(old.as_ptr())) };
        }
        let Some(js) = js else {
            return;
        };
        let seq = cur.seq;
        drop(cur);
        let (current, view) = (Rc::clone(&self.current), webview.clone());
        let h = AddScriptToExecuteOnDocumentCreatedCompletedHandler::create(Box::new(
            move |err, id| {
                if err.is_err() {
                    return Ok(());
                }
                let stale = match current.try_borrow_mut() {
                    Ok(mut cur) if cur.seq == seq => {
                        cur.id = Some(id.clone());
                        false
                    }
                    _ => true,
                };
                if stale {
                    let id = wide(&id);
                    // SAFETY: a live view; `id` is NUL-terminated and outlives the call.
                    let _ =
                        unsafe { view.RemoveScriptToExecuteOnDocumentCreated(PCWSTR(id.as_ptr())) };
                }
                Ok(())
            },
        ));
        let script = wide(&js);
        // SAFETY: a live view and handler; `script` is NUL-terminated and outlives the call.
        let r = unsafe { webview.AddScriptToExecuteOnDocumentCreated(PCWSTR(script.as_ptr()), &h) };
        if let Err(e) = r {
            log::warn!("the page's script could not be added: {}", e.message());
        }
    }
}

/// The most class names, and ids, read from a page (a page with more gets the rules of the first ones).
pub const NAMES_MAX: usize = 4000;

/// Reads the class names and ids of the document (at most [`NAMES_MAX`] of each) as `{"c": [...], "i": [...]}`.
pub const COLLECT_JS: &str = "(function(){ var c = new Set(), i = new Set(), max = 4000; \
var all = document.querySelectorAll('[class],[id]'); \
for (var n = 0; n < all.length && (c.size < max || i.size < max); n++) { var e = all[n]; \
if (e.id && i.size < max) { i.add(e.id); } \
var l = e.classList; if (l) { for (var k = 0; k < l.length && c.size < max; k++) { c.add(l[k]); } } } \
return { c: Array.from(c), i: Array.from(i) }; })()";

/// The class names and ids [`COLLECT_JS`] gave (`Runtime.evaluate`'s answer), capped at [`NAMES_MAX`] each; None
/// when it is not that.
pub fn names_of(json: &str) -> Option<(Vec<String>, Vec<String>)> {
    let answer: serde_json::Value = serde_json::from_str(json).ok()?;
    let v = answer.get("result")?.get("value")?;
    let list = |key: &str| -> Option<Vec<String>> {
        Some(
            v.get(key)?
                .as_array()?
                .iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .take(NAMES_MAX)
                .collect(),
        )
    };
    Some((list("c")?, list("i")?))
}

impl DocScripts {
    /// The view becomes a window another page opened. The engine runs no added script in the first page of such a
    /// window while it has its opener (blank first or not, same site or not, redirected or not; seen 2026-12-24),
    /// and does in one opened with `noopener`. So none is added for that page: its script, and `every` (the one each
    /// document gets), run in it once as its document starts, a moment later than an added one would. The pages after
    /// it are as any tab's.
    pub(crate) fn hear_window(&self, webview: &ICoreWebView2, every: String) {
        let Ok(mut cur) = self.current.try_borrow_mut() else {
            return;
        };
        cur.window = true;
        drop(cur);
        let (source, current) = (Rc::clone(&self.source), Rc::clone(&self.current));
        let h = ContentLoadingEventHandler::create(Box::new(move |w, _args| {
            let Some(w) = w else { return Ok(()) };
            // SAFETY: `w` is the live sender of this callback.
            let url = get_string(|p| unsafe { w.Source(p) });
            if url.is_empty() || url.eq_ignore_ascii_case("about:blank") {
                return Ok(());
            }
            match current.try_borrow_mut() {
                Ok(mut cur) if cur.window => cur.window = false,
                _ => return Ok(()),
            }
            let js = (source.try_borrow().ok())
                .and_then(|s| s.clone())
                .and_then(|s| s.script(&url));
            if let Some(js) = js {
                evaluate(&w, &js, |_| {});
            }
            evaluate(&w, &every, |_| {});
            crate::host::add_document_script(&w, &every, |_| {});
            Ok(())
        }));
        let mut token = 0i64;
        // SAFETY: `webview` and the handler are live COM objects; `token` is a valid out value.
        let _ = unsafe { webview.add_ContentLoading(&h, &mut token) };
    }

    /// Once the main frame's document is parsed: its class names and ids are read, and the scripter's hide rules
    /// for them are run in it.
    pub(crate) fn hear_dom_loaded(&self, webview: &ICoreWebView2) {
        let Ok(w2) = webview.cast::<ICoreWebView2_2>() else {
            return;
        };
        let source = Rc::clone(&self.source);
        let h = DOMContentLoadedEventHandler::create(Box::new(move |w, _args| {
            let Some(w) = w else { return Ok(()) };
            if source.try_borrow().map_or(true, |s| s.is_none()) {
                return Ok(());
            }
            // SAFETY: `w` is the live sender of this callback.
            let url = get_string(|p| unsafe { w.Source(p) });
            let (source, view) = (Rc::clone(&source), w.clone());
            evaluate(&w, COLLECT_JS, move |json| {
                let Some((classes, ids)) = json.as_deref().and_then(names_of) else {
                    return;
                };
                let js = source
                    .try_borrow()
                    .ok()
                    .and_then(|s| s.clone())
                    .and_then(|s| s.hides(&url, &classes, &ids));
                if let Some(js) = js {
                    evaluate(&view, &js, |_| {});
                }
            });
            Ok(())
        }));
        let mut token = 0i64;
        // SAFETY: `w2` and the handler are live COM objects.
        let _ = unsafe { w2.add_DOMContentLoaded(&h, &mut token) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_engines_contexts_are_the_lists_kinds() {
        let k = |c: COREWEBVIEW2_WEB_RESOURCE_CONTEXT| resource_kind(c.0).word();
        assert_eq!(k(COREWEBVIEW2_WEB_RESOURCE_CONTEXT_SCRIPT), "script");
        assert_eq!(k(COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT), "sub_frame");
        assert_eq!(k(COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FETCH), "xmlhttprequest");
        assert_eq!(
            k(COREWEBVIEW2_WEB_RESOURCE_CONTEXT_XML_HTTP_REQUEST),
            "xmlhttprequest"
        );
        assert_eq!(k(COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE), "image");
        assert_eq!(k(COREWEBVIEW2_WEB_RESOURCE_CONTEXT_PING), "ping");
        assert_eq!(k(COREWEBVIEW2_WEB_RESOURCE_CONTEXT_MANIFEST), "other");
        assert_eq!(resource_kind(999).word(), "other");
    }

    #[test]
    fn the_pages_names_are_read_from_the_collect_scripts_answer() {
        let answer = |v: serde_json::Value| {
            serde_json::json!({"result": {"type": "object", "value": v}}).to_string()
        };
        let (c, i) = names_of(&answer(
            serde_json::json!({"c":["ad","banner"],"i":["top"]}),
        ))
        .unwrap();
        assert_eq!(
            (c, i),
            (
                vec!["ad".to_string(), "banner".into()],
                vec!["top".to_string()]
            )
        );
        assert!(names_of("null").is_none());
        assert!(names_of(&answer(serde_json::json!({"c":["a"]}))).is_none());
        assert!(names_of(r#"{"c":[],"i":[]}"#).is_none());
        let many: Vec<String> = (0..NAMES_MAX + 10).map(|n| format!("c{n}")).collect();
        let json = answer(serde_json::json!({"c": many, "i": []}));
        assert_eq!(names_of(&json).unwrap().0.len(), NAMES_MAX);
        assert!(COLLECT_JS.contains("max = 4000"));
        // Never the person's gesture (a page could open a popup with one).
        let p: serde_json::Value = serde_json::from_str(&evaluate_params("1")).unwrap();
        assert_eq!(
            (p["userGesture"].clone(), p["returnByValue"].clone()),
            (false.into(), true.into())
        );
    }

    #[test]
    fn only_the_main_frames_own_document_is_let_through_unasked() {
        let doc = COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT.0;
        let script = COREWEBVIEW2_WEB_RESOURCE_CONTEXT_SCRIPT.0;
        assert!(is_main_document(
            doc,
            "https://a.example/p",
            "https://a.example/p#top"
        ));
        // A frame with another address, or a script at the page's address, is asked about.
        assert!(!is_main_document(
            doc,
            "https://ads.example/f",
            "https://a.example/p"
        ));
        assert!(!is_main_document(
            script,
            "https://a.example/p",
            "https://a.example/p"
        ));
        assert_eq!(
            without_fragment("https://a.example/#x#y"),
            "https://a.example/"
        );
    }
}
