//! The link popup (Glance): the page script that sees a person's click on a link, and the context menu's item.
//!
//! The script runs in the page's main world from the start of each document, before the page's own scripts, and
//! leaves nothing on `window`. It asks for a popup with `window.open(url, name)`, which the engine reports as a
//! request for a new window: no channel to the app is opened, and no DevTools domain is turned on. A page that
//! knows the names could ask for a popup itself after a click; that gives it nothing it could not already do with a
//! new tab, and the address field shows the popup's site.
//!
//! Only a person's click (`isTrusted`) on a link counts: a redirect or a script's navigation raises no click, so
//! a sign-in that sends the page elsewhere is left alone. A pinned tab's link that looks like a sign-in (its host, path
//! or query) stays in the tab too.
//!
//! The same script sees a click with Ctrl or the middle button, whose tab opens behind the page: the engine's own
//! request for a window does not say how the link was clicked.

/// The window name of an explicit request (Alt+click).
pub const NAME_ASKED: &str = "fb-glance";
/// The window name of a pinned tab's plain click on a link to another site.
pub const NAME_LINK: &str = "fb-glance-link";
/// The start of the window name of a link whose tab opens behind; a number follows, so that two quick clicks never
/// share a window.
pub const NAME_BEHIND: &str = "fb-behind-";

/// The helpers both scripts share.
const HELPERS: &str = r#"
  const open = window.open.bind(window);
  const stop = Event.prototype.preventDefault;
  const hush = Event.prototype.stopImmediatePropagation;
  const linkOf = (e) => {
    for (const n of e.composedPath()) {
      if (n && (n.localName === 'a' || n.localName === 'area')
          && (n.hasAttribute('href') || n.hasAttribute('xlink:href'))) return n;
    }
    return null;
  };
  const urlOf = (a) => {
    try {
      const u = new URL(typeof a.href === 'string' ? a.href : a.href.baseVal, document.baseURI);
      return u.protocol === 'http:' || u.protocol === 'https:' ? u : null;
    } catch (_) { return null; }
  };
"#;

/// Alt+click on a link, in any frame. First in line (capture on `window`), so the engine never starts its
/// Alt+click download.
const ALT: &str = r#"
  window.addEventListener('click', (e) => {
    if (!e.isTrusted || e.button !== 0 || !e.altKey || e.ctrlKey || e.metaKey || e.shiftKey) return;
    const a = linkOf(e);
    const u = a && urlOf(a);
    if (!u) return;
    stop.call(e);
    hush.call(e);
    open(u.href, '__ASKED__');
  }, true);
"#;

/// A click on a link with Ctrl, or with the middle button (Shift asks for the front: the engine's own way), in any
/// frame. Last in line, as [`PINNED`]. The window is asked for before the click is stopped: a frame that may open none
/// (a sandbox without `allow-popups`) gets null, and the click stays the engine's. For a request the host handles
/// without a window the engine gives a stand-in, not null. A page that stops the click on its way (a menu, a card) without
/// handling it (`preventDefault`) gets the same: each node on the way looks whether it went no further. Not seen: a link
/// in a closed shadow root, and a click stopped on its way down or by `stopImmediatePropagation`.
const BEHIND: &str = r#"
  let asked = 0;
  const behind = (e) => {
    if (!e.isTrusted || e.defaultPrevented) return;
    const a = linkOf(e);
    if (!a || a.hasAttribute('download') || a.isContentEditable) return;
    const u = urlOf(a);
    if (u && open(u.href, '__BEHIND__' + (++asked))) stop.call(e);
  };
  const listen = EventTarget.prototype.addEventListener;
  const unlisten = EventTarget.prototype.removeEventListener;
  let way = [];
  const halted = (e) => { if (e.cancelBubble) behind(e); };
  const wanted = {
    click: (e) => e.button === 0 && e.ctrlKey && !e.shiftKey && !e.altKey && !e.metaKey,
    auxclick: (e) => e.button === 1 && !e.shiftKey,
  };
  for (const kind of ['click', 'auxclick']) {
    window.addEventListener(kind, (e) => {
      if (!e.isTrusted) return;
      window.removeEventListener(kind, behind);
      for (const [n, k] of way) unlisten.call(n, k, halted);
      way = [];
      if (!wanted[kind](e) || !linkOf(e)) return;
      window.addEventListener(kind, behind);
      for (const n of e.composedPath()) {
        if (n === window) continue;
        listen.call(n, kind, halted);
        way.push([n, kind]);
      }
    }, true);
  }
"#;

/// A pinned tab's plain click on a link to another site, in the top frame. Last in line: a page that handled the
/// click itself (`preventDefault`, a script's own navigation) keeps it.
const PINNED: &str = r#"
  if (window.top !== window) return;
  const site = (h) => h.toLowerCase().replace(/^www\./, '');
  // A link to a sign-in stays in the tab: the sign-in comes back to this page, and may need what it keeps.
  const signIn = (u) => /^(login|signin|auth|accounts?|sso|idp|oauth)\./i.test(u.hostname)
    || /\/(log[-_]?in|sign[-_]?in|oauth2?|authorize|sso|saml2?|auth)(\/|$|\.)/i.test(u.pathname)
    || ['client_id', 'redirect_uri', 'response_type', 'SAMLRequest'].some((k) => u.searchParams.has(k));
  const last = (e) => {
    if (!e.isTrusted || e.button !== 0 || e.altKey || e.ctrlKey || e.metaKey || e.shiftKey || e.defaultPrevented) return;
    const a = linkOf(e);
    if (!a || a.hasAttribute('download')) return;
    const base = document.querySelector('base[target]');
    const t = (a.getAttribute('target') || (base && base.getAttribute('target')) || '').toLowerCase();
    if (t && t !== '_self' && t !== '_blank' && t !== '_top' && t !== '_parent') return;
    const u = urlOf(a);
    if (!u || !/^https?:$/.test(location.protocol) || site(u.hostname) === site(location.hostname)) return;
    if (signIn(u)) return;
    stop.call(e);
    open(u.href, '__LINK__');
  };
  const arm = () => {
    window.removeEventListener('click', last);
    window.addEventListener('click', last, { once: true });
  };
  window.addEventListener('click', arm, true);
  // The tab is pinned no longer: the document on show lets its clicks be.
  window.addEventListener('fb-glance-off', () => window.removeEventListener('click', arm, true), { once: true });
"#;

/// Ends the pinned rule in the document on show. A page could send it itself: its clicks then just stay its own.
pub const PINNED_OFF: &str = "window.dispatchEvent(new Event('fb-glance-off'));";

fn wrap(body: &str) -> String {
    format!("(() => {{{HELPERS}{body}}})();")
        .replace("__ASKED__", NAME_ASKED)
        .replace("__LINK__", NAME_LINK)
        .replace("__BEHIND__", NAME_BEHIND)
}

/// The script every tab's page gets.
pub fn page_script() -> String {
    wrap(&format!("{ALT}{BEHIND}"))
}

/// The script a pinned tab's page gets besides.
pub fn pinned_script() -> String {
    wrap(PINNED)
}

/// Whether a request for a window is for the link popup, and whether it was asked for (not a pinned tab's rule).
pub fn request(name: Option<&str>, uri: &str, user: bool) -> Option<bool> {
    let asked = match name? {
        NAME_ASKED => true,
        NAME_LINK => false,
        _ => return None,
    };
    (user && is_web(uri)).then_some(asked)
}

/// Whether a request for a window is a link's whose tab opens behind the page.
pub fn behind(name: Option<&str>, uri: &str, user: bool) -> bool {
    let ours = name
        .and_then(|n| n.strip_prefix(NAME_BEHIND))
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
    ours && user && is_web(uri)
}

/// An `http` or `https` address: the only ones a popup opens.
pub fn is_web(url: &str) -> bool {
    let lower = url.get(..8).unwrap_or(url).to_ascii_lowercase();
    lower.starts_with("https://") || lower.starts_with("http://")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_our_names_after_a_click_to_a_web_address() {
        let u = "https://example.com/a";
        assert_eq!(request(Some(NAME_ASKED), u, true), Some(true));
        assert_eq!(request(Some(NAME_LINK), u, true), Some(false));
        assert_eq!(request(Some(NAME_ASKED), u, false), None);
        assert_eq!(request(Some("other"), u, true), None);
        assert_eq!(request(None, u, true), None);
        for bad in ["javascript:alert(1)", "file:///c:/x", "about:blank", ""] {
            assert_eq!(request(Some(NAME_ASKED), bad, true), None, "{bad}");
        }
    }

    #[test]
    fn a_tab_opens_behind_only_for_our_name_after_a_click_to_a_web_address() {
        let u = "https://example.com/a";
        assert!(behind(Some("fb-behind-1"), u, true));
        assert!(behind(Some("fb-behind-27"), "http://example.com/", true));
        assert!(!behind(Some("fb-behind-1"), u, false));
        for name in [
            None,
            Some(""),
            Some("_blank"),
            Some(NAME_BEHIND),
            Some("fb-behind-x"),
            Some(NAME_ASKED),
            Some(NAME_LINK),
        ] {
            assert!(!behind(name, u, true), "{name:?}");
        }
        for bad in ["javascript:alert(1)", "file:///c:/x", "about:blank", ""] {
            assert!(!behind(Some("fb-behind-1"), bad, true), "{bad}");
        }
        // It is no request for the link popup.
        assert_eq!(request(Some("fb-behind-1"), u, true), None);
    }

    #[test]
    fn the_scripts_name_their_window_and_leave_nothing_on_window() {
        for s in [page_script(), pinned_script()] {
            assert!(s.starts_with("(() => {") && s.ends_with("})();"));
            assert!(!s.contains("__ASKED__") && !s.contains("__LINK__"));
            assert!(!s.contains("__BEHIND__"));
            assert!(!s.contains("window.fb") && !s.contains("globalThis"));
        }
        assert!(page_script().contains("'fb-glance')"));
        assert!(page_script().contains("'fb-behind-' + "));
        assert!(pinned_script().contains("'fb-glance-link')"));
        assert!(
            pinned_script().contains("'fb-glance-off'") && PINNED_OFF.contains("'fb-glance-off'")
        );
    }
}
