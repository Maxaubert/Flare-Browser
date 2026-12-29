//! Keeps an extension's `chrome.windows.remove` from ending the engine, its `chrome.windows.create` from being refused, and
//! its `chrome.windows.update` from leaving a view that draws nothing.
//!
//! `create` with a `left` and `top` that the engine does not find on the screen opens nothing, and the caller often
//! hears no error (2026-12-28, Bitwarden's "Unlock account": it works the place out from `windows.get` of the page's
//! window). The app puts every such window at the page's corner itself, so the place is left out.
//!
//! `create` answers `undefined` in this engine, window or not, where Chrome answers the window. Bitwarden reads the `id` of
//! the answer for a passkey: that threw, the site heard "failed" at once and the window stayed empty (Max, 2026-12-29). So
//! the new window is looked for, by its page among the tabs that were not there before, and that one is the answer.
//!
//! `update` with a size or a place changes the engine's own window inside ours and tells the app nothing: the view's box
//! stays as it was and draws no more, so old pixels of the window show in it (2026-12-28, Bitwarden's page asks for its
//! width as it starts, and its worker for the whole place when "Unlock account" is clicked again). The app alone says
//! where a view is, so these are left out; `focused` goes through.
//!
//! Measured 2026-12-27 (Runtime 159.0.4402.78): `chrome.windows.remove` on any view of ours, a web page's tab too, ends
//! the engine's browser process, and every page with it. Bitwarden calls it after each unlock. `chrome.tabs.remove` is
//! fine: the engine asks us to close the view (`WindowCloseRequested`). Each view is a window with one tab to an
//! extension, so [`SAFE_WINDOWS`] puts the second in the place of the first.
//!
//! An extension's worker is no page, so no document script reaches it. One of our pages hears of each worker as it starts
//! (`Target.targetCreated`; a worker that slept comes back as a new target), a session runs the script there and goes at
//! once: a worker with a DevTools session never sleeps.

use crate::bridge::{call, hear};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2;

/// Run in an extension's worker or page. Its answer is `true` once it is in place.
pub const SAFE_WINDOWS: &str = r#"(() => {
  let done = false;
  for (const api of [globalThis.chrome, globalThis.browser]) {
    try {
      const { windows, tabs, runtime } = api || {};
      if (!windows || !tabs || typeof windows.remove !== 'function') continue;
      const remove = function remove(id, callback) {
        const all = tabs.query({ windowId: id }).then((l) => tabs.remove(l.map((t) => t.id))).then(() => undefined);
        if (typeof callback !== 'function') return all;
        all.then(() => callback(), () => callback());
        return undefined;
      };
      Object.defineProperty(windows, 'remove', { value: remove, configurable: true, writable: true });
      if (typeof windows.create === 'function') {
        const make = windows.create.bind(windows);
        const page = (u) => { try { return new URL(u, runtime.getURL('/')).href.split(/[?#]/)[0]; } catch (e) { return ''; } };
        const create = function create(data, callback) {
          if (data && typeof data === 'object') { data = { ...data }; delete data.left; delete data.top; }
          const url = data && [].concat(data.url || [])[0], want = url ? page(url) : '';
          // Asked before the window is there.
          const before = tabs.query({}).then((l) => new Set(l.map((t) => t.id)));
          before.catch(() => {});
          const find = async (made) => {
            if (made || !want) return made;
            try {
              const had = await before;
              for (let n = 0; n < 60; n++) {
                const t = (await tabs.query({})).find((t) => !had.has(t.id) && [t.pendingUrl, t.url].some((u) => u && page(u) === want));
                if (t) return await windows.get(t.windowId, { populate: true });
                await new Promise((ok) => setTimeout(ok, 50));
              }
            } catch (e) {}
            return made;
          };
          if (typeof callback !== 'function') return make(data).then(find);
          // An error is heard inside the engine's own call only.
          return make(data, (made) => { if (runtime.lastError || made) callback(made); else find(made).then(callback); });
        };
        Object.defineProperty(windows, 'create', { value: create, configurable: true, writable: true });
      }
      if (typeof windows.update === 'function') {
        const change = windows.update.bind(windows);
        const update = function update(id, data, callback) {
          if (data && typeof data === 'object') {
            data = { ...data };
            for (const k of ['left', 'top', 'width', 'height', 'state']) delete data[k];
          }
          return typeof callback === 'function' ? change(id, data, callback) : change(id, data);
        };
        Object.defineProperty(windows, 'update', { value: update, configurable: true, writable: true });
      }
      done = true;
    } catch (e) {}
  }
  return done;
})()"#;

/// How often the script is sent again to a worker that is not ready for it yet.
const TRIES: u32 = 50;

/// The sessions under way, by id, with the tries left. One for all views.
#[derive(Clone, Default)]
pub(crate) struct Workers {
    sessions: Rc<RefCell<HashMap<String, u32>>>,
    message: Rc<Cell<u64>>,
}

/// The target's id in a `Target.targetCreated` event, when it is an extension's worker (or an old background page).
pub fn worker(json: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    let t = &v["targetInfo"];
    let ours = matches!(t["type"].as_str()?, "service_worker" | "background_page")
        && t["url"].as_str()?.starts_with("chrome-extension://");
    ours.then(|| t["targetId"].as_str().map(str::to_string))?
}

/// The session of a `Target.receivedMessageFromTarget` event and whether the script is in place there.
pub fn answer(json: &str) -> Option<(String, bool)> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    let m: serde_json::Value = serde_json::from_str(v["message"].as_str()?).ok()?;
    // An event of the worker is no answer.
    m["id"].as_u64()?;
    let done = m["result"]["result"]["value"].as_bool() == Some(true);
    Some((v["sessionId"].as_str()?.to_string(), done))
}

impl Workers {
    /// Readies a tab's page for [`watch`]: what it hears is dealt with.
    pub(crate) fn hear(&self, webview: &ICoreWebView2) {
        let me = self.clone();
        hear(webview, "Target.targetCreated", move |w, json| {
            let Some(target) = worker(&json) else {
                return;
            };
            let params = serde_json::json!({ "targetId": target, "flatten": false }).to_string();
            let (me, view) = (me.clone(), w.clone());
            call(w, "Target.attachToTarget", &params, move |a| {
                let session = a
                    .and_then(|a| serde_json::from_str::<serde_json::Value>(&a).ok())
                    .and_then(|v| v["sessionId"].as_str().map(str::to_string));
                if let Some(session) = session {
                    me.sessions.borrow_mut().insert(session.clone(), TRIES);
                    me.send(&view, &session);
                }
            });
        });
        let me = self.clone();
        hear(
            webview,
            "Target.receivedMessageFromTarget",
            move |w, json| {
                let Some((session, done)) = answer(&json) else {
                    return;
                };
                let left = me.sessions.borrow().get(&session).copied();
                let Some(left) = left else {
                    return;
                };
                if !done && left > 0 {
                    me.sessions.borrow_mut().insert(session.clone(), left - 1);
                    me.send(w, &session);
                    return;
                }
                if !done {
                    // An extension with no `chrome.windows` at all has nothing to be kept from.
                    log::debug!("an extension's worker did not take its window script");
                }
                me.sessions.borrow_mut().remove(&session);
                let params = serde_json::json!({ "sessionId": session }).to_string();
                call(w, "Target.detachFromTarget", &params, |_| {});
            },
        );
    }

    fn send(&self, webview: &ICoreWebView2, session: &str) {
        self.message.set(self.message.get() + 1);
        let message = serde_json::json!({
            "id": self.message.get(),
            "method": "Runtime.evaluate",
            "params": { "expression": SAFE_WINDOWS, "returnByValue": true },
        });
        let params =
            serde_json::json!({ "sessionId": session, "message": message.to_string() }).to_string();
        let (me, session) = (self.clone(), session.to_string());
        call(webview, "Target.sendMessageToTarget", &params, move |a| {
            if a.is_none() {
                me.sessions.borrow_mut().remove(&session);
            }
        });
    }
}

/// The page hears of every worker there is, and of each that starts, or no longer does.
pub(crate) fn watch(webview: &ICoreWebView2, on: bool) {
    let params = serde_json::json!({ "discover": on }).to_string();
    call(webview, "Target.setDiscoverTargets", &params, move |a| {
        if on && a.is_none() {
            log::warn!("the extensions' workers cannot be watched");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_extensions_worker_is_a_target() {
        let of = |kind: &str, url: &str| {
            worker(
                &serde_json::json!({"targetInfo": {"type": kind, "url": url, "targetId": "T"}})
                    .to_string(),
            )
        };
        let ext = "chrome-extension://aaaa/sw.js";
        assert_eq!(of("service_worker", ext).as_deref(), Some("T"));
        assert_eq!(of("background_page", ext).as_deref(), Some("T"));
        assert_eq!(of("page", ext), None);
        assert_eq!(of("service_worker", "https://a.example/sw.js"), None);
        assert_eq!(worker("no json"), None);
    }

    #[test]
    fn an_answer_says_whether_the_script_is_in_place() {
        let of = |m: serde_json::Value| {
            answer(&serde_json::json!({"sessionId": "S", "message": m.to_string()}).to_string())
        };
        let ok =
            serde_json::json!({"id": 1, "result": {"result": {"type": "boolean", "value": true}}});
        assert_eq!(of(ok), Some(("S".into(), true)));
        let early = serde_json::json!({"id": 1, "error": {"message": "no context"}});
        assert_eq!(of(early), Some(("S".into(), false)));
        assert_eq!(of(serde_json::json!({"method": "Runtime.x"})), None);
    }
}
