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

/// The window name of an explicit request (Alt+click).
pub const NAME_ASKED: &str = "fb-glance";
/// The window name of a pinned tab's plain click on a link to another site.
pub const NAME_LINK: &str = "fb-glance-link";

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
}

/// The script every tab's page gets.
pub fn alt_script() -> String {
    wrap(ALT)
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
    fn the_scripts_name_their_window_and_leave_nothing_on_window() {
        for s in [alt_script(), pinned_script()] {
            assert!(s.starts_with("(() => {") && s.ends_with("})();"));
            assert!(!s.contains("__ASKED__") && !s.contains("__LINK__"));
            assert!(!s.contains("window.fb") && !s.contains("globalThis"));
        }
        assert!(alt_script().contains("'fb-glance')"));
        assert!(pinned_script().contains("'fb-glance-link')"));
        assert!(
            pinned_script().contains("'fb-glance-off'") && PINNED_OFF.contains("'fb-glance-off'")
        );
    }
}
