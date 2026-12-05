//! The walls of a page view, as decisions with no COM (copied from Flare's `flare-web/src/walls.rs`, cut to
//! the browser's one kind of view: Flare's mini-app and plugin walls are not copied). The WebView2 host
//! puts them up through its events (`host.rs`), so the decisions are tested here without a browser.
//!
//! - Navigation: a page's main frame goes to http, https and `about:blank`, or to a `blob:` it made
//!   itself; its frames go anywhere the engine allows.
//! - Permissions (camera, microphone, location, notifications and the rest): denied by default
//!   (spec section 7). Asking in the UI comes with the permission prompt in a later PR.

use crate::url::{navigation_allowed, own_blob};

/// May a frame of a page navigate to `url`, coming from the page at `from`? The main frame goes to a web
/// address or a blob the page made itself; a sub-frame anywhere.
pub fn nav_allowed(url: &str, from: &str, main: bool) -> bool {
    !main || navigation_allowed(url) || own_blob(url, from)
}

/// Whether a permission request of `kind` (the WebView2 `COREWEBVIEW2_PERMISSION_KIND` number) is
/// allowed. Every kind is denied until the UI asks the person (spec section 7).
pub fn permission_allowed(kind: i32) -> bool {
    let _ = kind;
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_main_frame_goes_only_to_web_addresses_and_its_own_blob() {
        assert!(nav_allowed("https://a.example/", "", true));
        assert!(nav_allowed("http://127.0.0.1:8080/x", "", true));
        assert!(nav_allowed("about:blank", "", true));
        for bad in [
            "file:///C:/x",
            "javascript:alert(1)",
            "data:text/html,x",
            "ms-settings:",
        ] {
            assert!(!nav_allowed(bad, "https://a.example/", true), "{bad}");
        }
        // A blob the page made itself, and no other site's.
        assert!(nav_allowed(
            "blob:https://a.example/1",
            "https://a.example/page",
            true
        ));
        assert!(!nav_allowed(
            "blob:https://b.example/1",
            "https://a.example/page",
            true
        ));
    }

    #[test]
    fn a_sub_frame_is_not_held_to_the_main_frame_rule() {
        assert!(nav_allowed("about:srcdoc", "https://a.example/", false));
    }

    #[test]
    fn every_permission_is_denied_by_default() {
        // Camera, microphone, location, notifications, clipboard and an unknown kind.
        for kind in [-1, 0, 1, 2, 3, 4, 5, 6, 7, 99] {
            assert!(!permission_allowed(kind), "{kind}");
        }
    }
}
