//! The Chrome Web Store's own blue button (PR 14). In WebView2 the store's "Add to Chrome" calls
//! `chrome.webstorePrivate.beginInstallWithManifest3`, which never answers there (checked 2026-12-06 with
//! WebView2 158: no dialog, no install, the button stays pending). So the app takes that button over: a script of
//! its own, in an isolated world of the store's pages ([`fb_web::bridge`]), catches the person's click on it and tells
//! the app, which installs the page's extension through its own dialog (or asks to remove an installed one). The
//! app tells the script which extensions are installed, and the button reads "Add to Chrome" or
//! "Remove from Chrome" as it should.
//!
//! The script runs in its own world, so the store's scripts cannot see or call it, and the page's `window` gets
//! nothing. It acts only on a click the person made (`isTrusted`) on the button, and the id installed is the one of
//! the tab's address as the app knows it, never one the page names.

use fb_web::backend::PageBridger;

use crate::shell::StoreSite;

/// The script, with `__SITE__` for the store site's origin (a JSON string).
const SCRIPT: &str = r#"(() => {
  if (window.top !== window) return;
  const SITE = __SITE__;
  if (!location.href.startsWith(SITE)) return;
  if (globalThis.__fbStoreOn) return;
  globalThis.__fbStoreOn = true;
  const ID = /\/detail\/(?:[^/?#]+\/)?([a-p]{32})(?:[/?#]|$)/;
  const idNow = () => {
    const m = location.pathname.match(ID);
    return m ? m[1] : null;
  };
  let installed = null;
  const send = (o) => {
    try { fbBridge(JSON.stringify(o)); } catch (e) {}
  };
  // The store's Add/Remove button: near the extension's title. Its known label wins; a store in another language
  // names Chrome in its own words. A banner's button ("Switch to Chrome", "Install Chrome") is never it.
  const KNOWN = /^(add to chrome|remove from chrome)$/i;
  const BANNER = /\b(switch|install|get|download|use|try|open)\b[^]*\bchrome\b/i;
  const findButton = () => {
    const h1 = document.querySelector('h1');
    let n = h1;
    for (let i = 0; n && i < 8; i++, n = n.parentElement) {
      let other = null;
      for (const b of n.querySelectorAll('button')) {
        const t = (b.textContent || '').trim();
        if (t.length === 0 || t.length >= 60 || !/chrome/i.test(t) || BANNER.test(t)) continue;
        if (KNOWN.test(t)) return b;
        if (!other) other = b;
      }
      // The nearest block that holds a button is the item's header: no wider block is searched.
      if (other) return other;
    }
    return null;
  };
  const labelOf = (b) => {
    const w = document.createTreeWalker(b, NodeFilter.SHOW_TEXT);
    let best = null;
    for (let t = w.nextNode(); t; t = w.nextNode()) {
      if (t.nodeValue.trim() && (!best || t.nodeValue.trim().length > best.nodeValue.trim().length)) best = t;
    }
    return best;
  };
  const apply = () => {
    if (installed === null) return;
    const id = idNow();
    if (!id) return;
    const b = findButton();
    if (!b) return;
    const want = installed.includes(id) ? 'Remove from Chrome' : 'Add to Chrome';
    const label = labelOf(b);
    if (label && label.nodeValue.trim() !== want) label.nodeValue = want;
    if (b.disabled) b.disabled = false;
    if (b.getAttribute('aria-disabled') === 'true') b.removeAttribute('aria-disabled');
  };
  globalThis.__fbStore = (list) => {
    installed = Array.isArray(list) ? list : [];
    apply();
  };
  window.addEventListener('click', (e) => {
    if (!e.isTrusted || !idNow()) return;
    const b = findButton();
    if (!b || !e.composedPath().includes(b)) return;
    e.preventDefault();
    e.stopImmediatePropagation();
    send({ kind: 'click' });
  }, true);
  let at = location.href;
  let queued = false;
  const changed = () => {
    // A new address, or no answer yet (the binding may come after the script): the app is told again.
    if (location.href !== at || installed === null) {
      at = location.href;
      send({ kind: 'page' });
    }
    apply();
  };
  const watch = () => {
    new MutationObserver(() => {
      if (queued) return;
      queued = true;
      requestAnimationFrame(() => { queued = false; changed(); });
    }).observe(document.documentElement, { childList: true, subtree: true, characterData: true });
  };
  if (document.documentElement) watch(); else document.addEventListener('DOMContentLoaded', watch);
  setInterval(changed, 500);
  // Back from the back/forward cache: no new document and no DOMContentLoaded, so this world lives on with an old
  // list. It asks again (and again every half second until the app answers).
  window.addEventListener('pageshow', (e) => {
    if (!e.persisted) return;
    installed = null;
    send({ kind: 'page' });
  });
  send({ kind: 'page' });
})();"#;

/// The store's pages get the script.
pub struct StoreBridge {
    store: StoreSite,
}

impl StoreBridge {
    pub fn new(store: StoreSite) -> Self {
        Self { store }
    }

    /// The origin of the store's pages (the e2e's fake site, or the real store).
    fn site(&self) -> Option<String> {
        if let Some(site) = &self.store.test_site {
            return Some(site.trim_end_matches('/').to_string());
        }
        // The home's scheme and host: `https://chromewebstore.google.com/` gives `https://chromewebstore.google.com`.
        let home = self.store.home.as_deref()?;
        let (scheme, rest) = home.split_once("://")?;
        let host = rest
            .split(['/', '?', '#'])
            .next()
            .filter(|h| !h.is_empty())?;
        Some(format!("{scheme}://{host}"))
    }
}

/// Whether `url` is one of the store's pages (one the bridge has a script for).
fn on_site(site: &str, url: &str) -> bool {
    url.strip_prefix(site)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/') || rest.starts_with('?'))
}

/// Whether `url` is a page of `store` that gets the bridge: the shell answers a bridge only there.
pub fn is_store_page(store: &StoreSite, url: &str) -> bool {
    StoreBridge::new(store.clone())
        .site()
        .is_some_and(|site| on_site(&site, url))
}

impl PageBridger for StoreBridge {
    fn script(&self, url: &str) -> Option<String> {
        let site = self.site()?;
        if !on_site(&site, url) {
            return None;
        }
        let quoted = serde_json::to_string(&site).ok()?;
        Some(SCRIPT.replace("__SITE__", &quoted))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_stores_pages_get_the_script() {
        let b = StoreBridge::new(StoreSite::real());
        let s = b
            .script("https://chromewebstore.google.com/detail/x/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
            .unwrap();
        assert!(s.contains(r#"const SITE = "https://chromewebstore.google.com";"#));
        assert!(b.script("https://chromewebstore.google.com/").is_some());
        assert!(
            b.script("https://chromewebstore.google.com.evil.example/")
                .is_none()
        );
        assert!(b.script("https://example.com/").is_none());
        let t = StoreBridge::new(StoreSite::test(Some("http://127.0.0.1:5000".into())));
        assert!(
            t.script("http://127.0.0.1:5000/detail/x/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
                .is_some()
        );
        assert!(t.script("http://127.0.0.1:50001/").is_none());
        assert!(
            StoreBridge::new(StoreSite::test(None))
                .script("http://127.0.0.1:5000/")
                .is_none()
        );
    }
}
