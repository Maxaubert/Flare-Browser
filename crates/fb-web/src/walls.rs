//! The walls of a page view, as decisions with no COM (copied from Flare's `flare-web/src/walls.rs`, cut to
//! the browser's one kind of view: Flare's mini-app and plugin walls are not copied). The WebView2 host
//! puts them up through its events (`host.rs`), so the decisions are tested here without a browser.
//!
//! - Navigation: a page's main frame goes to http, https and `about:blank`, or to a `blob:` it made
//!   itself; its frames go anywhere the engine allows. An overlay view (an extension popup) may also open
//!   a page of an enabled extension the engine has ([`extension_page_allowed`]). A tab may open one (an
//!   extension's options page) only when the app sent it to that very address (the host keeps a one-shot mark
//!   per view), or from a page of the same extension; never when a web page, a redirect or a new window did
//!   ([`extension_tab_allowed`]).
//!   A file of this PC opens in a tab only when the app sent it there, from another such file, or on the way back
//!   or forward to one ([`file_allowed`]): a website never opens one.
//! - Permissions: denied by default (spec section 7). Four kinds (camera, microphone, location, clipboard read)
//!   may be asked about, for a page view's http or https origin only ([`askable`]): the window decides
//!   (`WebEvent::Permission`, `answer_permission`). Notifications and every other kind are denied here.

use crate::backend::PermissionKind;
use crate::url::{is_local_file, navigation_allowed, own_blob, same_local_file};

/// May a frame of a page navigate to `url`, coming from the page at `from`? The main frame goes to a web
/// address or a blob the page made itself; a sub-frame anywhere.
pub fn nav_allowed(url: &str, from: &str, main: bool) -> bool {
    !main || navigation_allowed(url) || own_blob(url, from)
}

/// May a tab's main frame go to the file of this PC at `url`, coming from `from`? When the app sent the tab to it
/// (`app_sent`, the host's one-shot mark), from a file's own link or reload, and back or forward (`history`) to one that
/// was open before. Never from a web page.
pub fn file_allowed(url: &str, from: &str, app_sent: Option<&str>, history: bool) -> bool {
    is_local_file(url)
        && (history || is_local_file(from) || app_sent.is_some_and(|a| same_local_file(a, url)))
}

/// The schemes an extension's own pages use: Chromium's, and the one Edge shows for the same pages.
pub const EXTENSION_SCHEMES: [&str; 2] = ["chrome-extension", "extension"];

/// May an overlay view (an extension popup, spec section 3) go to `url`? Only to a page of an enabled extension
/// the engine has, named by its id in `loaded`.
pub fn extension_page_allowed(url: &str, loaded: &[String]) -> bool {
    let Ok(u) = url::Url::parse(url.trim()) else {
        return false;
    };
    EXTENSION_SCHEMES.contains(&u.scheme())
        && u.username().is_empty()
        && u.password().is_none()
        && u.port().is_none()
        && u.host_str()
            .is_some_and(|h| loaded.iter().any(|id| id.eq_ignore_ascii_case(h)))
}

/// May a tab's main frame go to `url`, coming from `from`? To a page of an enabled extension (`loaded`) only when
/// the app sent the tab to this very address (`app_sent`, the host's one-shot mark of the app's last open or
/// navigate) or that same extension's own page did. A web page, a server's redirect or a new window never sends a
/// tab to an extension's page: an empty or `about:blank` `from` alone proves nothing.
pub fn extension_tab_allowed(
    url: &str,
    from: &str,
    app_sent: Option<&str>,
    loaded: &[String],
) -> bool {
    if !extension_page_allowed(url, loaded) {
        return false;
    }
    let parsed = |u: &str| url::Url::parse(u.trim()).ok();
    if app_sent
        .and_then(parsed)
        .is_some_and(|a| Some(a) == parsed(url))
    {
        return true;
    }
    let host = |u: &str| {
        parsed(u)
            .filter(|u| EXTENSION_SCHEMES.contains(&u.scheme()))
            .and_then(|u| u.host_str().map(str::to_ascii_lowercase))
    };
    host(from).is_some_and(|f| Some(f) == host(url))
}

/// Whether a permission request of `kind` (the WebView2 `COREWEBVIEW2_PERMISSION_KIND` number) is
/// allowed with no question. None is: a kind that may be asked about goes to the window ([`askable`]).
pub fn permission_allowed(kind: i32) -> bool {
    let _ = kind;
    false
}

/// The kind of a request the window may be asked about, from WebView2's number. Notifications, sensors, file
/// access and the rest are never asked: they are denied.
pub fn permission_kind(kind: i32) -> Option<PermissionKind> {
    match kind {
        1 => Some(PermissionKind::Microphone),
        2 => Some(PermissionKind::Camera),
        3 => Some(PermissionKind::Location),
        6 => Some(PermissionKind::Clipboard),
        _ => None,
    }
}

/// The origin (`scheme://host[:port]`, lower case) of an http or https address, the key a permission is saved
/// under. Any other address (about:blank, an app page, a file, an address with a user name) has none.
pub fn origin_of(url: &str) -> Option<String> {
    let u = url::Url::parse(url.trim()).ok()?;
    if !matches!(u.scheme(), "http" | "https") || !u.username().is_empty() || u.password().is_some()
    {
        return None;
    }
    let host = u.host_str().filter(|h| !h.is_empty())?;
    Some(match u.port() {
        Some(p) => format!("{}://{}:{}", u.scheme(), host.to_ascii_lowercase(), p),
        None => format!("{}://{}", u.scheme(), host.to_ascii_lowercase()),
    })
}

/// Whether a request of `kind` from the address `asking`, made in a page whose address is `top`, may be asked
/// about: a kind in the list, with the same http(s) origin as the page (a frame of another site is denied, so the
/// question never names a site the person is not looking at). Gives the kind and the origin.
pub fn askable(kind: i32, asking: &str, top: &str) -> Option<(PermissionKind, String)> {
    let kind = permission_kind(kind)?;
    let origin = origin_of(asking)?;
    (origin_of(top).as_deref() == Some(origin.as_str())).then_some((kind, origin))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_overlay_opens_only_pages_of_extensions_the_engine_added() {
        let loaded = vec!["abcdefghijklmnopabcdefghijklmnop".to_string()];
        assert!(extension_page_allowed(
            "chrome-extension://abcdefghijklmnopabcdefghijklmnop/popup.html",
            &loaded
        ));
        assert!(extension_page_allowed(
            "extension://ABCDEFGHIJKLMNOPABCDEFGHIJKLMNOP/ui/p.html?x=1",
            &loaded
        ));
        for bad in [
            "chrome-extension://pppppppppppppppppppppppppppppppp/popup.html",
            "chrome-extension://abcdefghijklmnopabcdefghijklmnop.evil/popup.html",
            "chrome-extension://u:p@abcdefghijklmnopabcdefghijklmnop/popup.html",
            "https://abcdefghijklmnopabcdefghijklmnop/popup.html",
            "chrome://abcdefghijklmnopabcdefghijklmnop/",
            "javascript:alert(1)",
            "not a url",
        ] {
            assert!(!extension_page_allowed(bad, &loaded), "{bad}");
        }
        assert!(!extension_page_allowed(
            "chrome-extension://abcdefghijklmnopabcdefghijklmnop/popup.html",
            &[]
        ));
        // A page's main frame still never goes to an extension page.
        assert!(!nav_allowed(
            "chrome-extension://abcdefghijklmnopabcdefghijklmnop/popup.html",
            "",
            true
        ));
    }

    #[test]
    fn a_tab_opens_an_extension_page_only_from_the_app_or_that_extension() {
        let loaded = vec!["abcdefghijklmnopabcdefghijklmnop".to_string()];
        let opts = "chrome-extension://abcdefghijklmnopabcdefghijklmnop/options.html";
        // The app sent the tab there (the same address, parsed).
        assert!(extension_tab_allowed(opts, "", Some(opts), &loaded));
        assert!(extension_tab_allowed(
            opts,
            "about:blank",
            Some(" chrome-extension://abcdefghijklmnopabcdefghijklmnop/options.html "),
            &loaded
        ));
        // A new view's first navigation or a page on about:blank with no mark: a redirect or a web page did it.
        assert!(!extension_tab_allowed(opts, "", None, &loaded));
        assert!(!extension_tab_allowed(opts, "about:blank", None, &loaded));
        // The app sent the tab to a web page, which redirects to the extension.
        assert!(!extension_tab_allowed(
            opts,
            "",
            Some("https://evil.example/r"),
            &loaded
        ));
        // The same extension's own page.
        assert!(extension_tab_allowed(
            opts,
            "chrome-extension://abcdefghijklmnopabcdefghijklmnop/popup.html",
            None,
            &loaded
        ));
        assert!(!extension_tab_allowed(
            opts,
            "https://evil.example/",
            None,
            &loaded
        ));
        assert!(!extension_tab_allowed(
            opts,
            "chrome-extension://pppppppppppppppppppppppppppppppp/x.html",
            None,
            &loaded
        ));
        assert!(!extension_tab_allowed(opts, "", Some(opts), &[]));
        assert!(!extension_tab_allowed(
            "https://a.example/",
            "",
            Some("https://a.example/"),
            &loaded
        ));
    }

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
    fn a_file_opens_for_the_person_and_never_for_a_website() {
        let (file, web) = ("file:///C:/a%20b/x.html", "https://a.example/");
        assert!(file_allowed(file, "about:blank", Some(file), false));
        assert!(file_allowed(
            file,
            web,
            Some("file:///c:/a b/x.html"),
            false
        ));
        assert!(file_allowed(file, "file:///C:/index.html", None, false));
        assert!(file_allowed(file, web, None, true));
        for from in [web, "", "about:blank"] {
            assert!(!file_allowed(file, from, None, false), "{from}");
            assert!(!file_allowed(file, from, Some(web), false), "{from}");
            assert!(!file_allowed(file, from, Some("file:///C:/y"), false));
        }
        let share = "file://server/x.html";
        assert!(!file_allowed(share, file, Some(share), true));
        assert!(!file_allowed(web, file, Some(web), true));
    }

    #[test]
    fn a_sub_frame_is_not_held_to_the_main_frame_rule() {
        assert!(nav_allowed("about:srcdoc", "https://a.example/", false));
    }

    #[test]
    fn only_four_kinds_of_the_pages_own_http_origin_are_asked() {
        let (a, top) = (
            "https://Meet.Example/room?x=1",
            "https://meet.example/other",
        );
        assert_eq!(
            askable(2, a, top),
            Some((PermissionKind::Camera, "https://meet.example".to_string()))
        );
        assert_eq!(askable(1, a, top).unwrap().0, PermissionKind::Microphone);
        assert_eq!(askable(3, a, top).unwrap().0, PermissionKind::Location);
        assert_eq!(askable(6, a, top).unwrap().0, PermissionKind::Clipboard);
        // Notifications, sensors, unknown kinds.
        for k in [-1, 0, 4, 5, 7, 8, 12, 99] {
            assert_eq!(askable(k, a, top), None, "{k}");
        }
        // Another origin in a frame, another scheme or port, and addresses with no http origin.
        assert_eq!(askable(2, "https://ads.example/", top), None);
        assert_eq!(askable(2, "http://meet.example/", top), None);
        assert_eq!(askable(2, "https://meet.example:8443/", top), None);
        for bad in [
            "about:blank",
            "fb://settings",
            "file:///c:/a.html",
            "",
            "https://u:p@meet.example/",
        ] {
            assert_eq!(askable(2, bad, bad), None, "{bad}");
        }
        assert_eq!(askable(2, a, "about:blank"), None);
    }

    #[test]
    fn every_permission_is_denied_by_default() {
        // Camera, microphone, location, notifications, clipboard and an unknown kind.
        for kind in [-1, 0, 1, 2, 3, 4, 5, 6, 7, 99] {
            assert!(!permission_allowed(kind), "{kind}");
        }
    }
}
