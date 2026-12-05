//! Install by Chrome Web Store id or link (spec section 12, path 3): the id is read from what the person typed,
//! and the CRX is fetched from the store's update endpoint, the address Chrome itself uses:
//! `https://clients2.google.com/service/update2/crx?response=redirect&acceptformat=crx3&prodversion=<v>&x=id%3D<id>%26uc`.
//! It answers with a redirect to the file on `clients2.googleusercontent.com`.
//!
//! The fetch is HTTPS only (redirects included), capped at [`MAX_DOWNLOAD`] bytes whatever the server says, and
//! the CRX's signatures must prove the id that was asked for ([`crate::verify`]): another extension, or a changed
//! file, is refused before anything is written.
//!
//! Install by store id is on in a normal run (Max's yes, 2026-12-05). The store's terms for a browser that is not
//! Chrome were not checked (spec section 14).

use std::io::Read;
use std::time::Duration;

/// The store's update endpoint.
pub const UPDATE_ENDPOINT: &str = "https://clients2.google.com/service/update2/crx";
/// The Chrome version the endpoint is told while the engine's own is not known (it serves the newest package that
/// version can run). [`prod_version`] gives the engine's when it is known.
pub const PROD_VERSION: &str = "131.0.0.0";

/// The Chrome version to tell the endpoint: the engine's (the WebView2 runtime's version, whose major number is
/// its Chromium's), as `<major>.0.0.0`, or [`PROD_VERSION`] when it is not known or older.
pub fn prod_version(engine: Option<&str>) -> String {
    let floor: u32 = PROD_VERSION
        .split('.')
        .next()
        .and_then(|m| m.parse().ok())
        .unwrap_or(0);
    engine
        .and_then(|v| v.trim().split('.').next()?.parse::<u32>().ok())
        .filter(|m| *m > floor)
        .map_or_else(|| PROD_VERSION.to_string(), |m| format!("{m}.0.0.0"))
}
/// The largest CRX fetched (real ones are up to a few tens of MB).
pub const MAX_DOWNLOAD: u64 = 200 * 1024 * 1024;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const FETCH_TIMEOUT: Duration = Duration::from_secs(180);

/// An extension id: 32 letters `a` to `p`.
pub fn is_id(text: &str) -> bool {
    text.len() == 32 && text.bytes().all(|b| (b'a'..=b'p').contains(&b))
}

/// The store id in what the person typed: a bare id, or a store page's link
/// (`https://chromewebstore.google.com/detail/<name>/<id>`, the older
/// `https://chrome.google.com/webstore/detail/<name>/<id>`, with or without the name, a query or a fragment).
/// None for anything else.
pub fn store_id(text: &str) -> Option<String> {
    let text = text.trim();
    if is_id(text) {
        return Some(text.to_string());
    }
    let url = url_parts(text)?;
    let (host, path) = url;
    let path = path.trim_end_matches('/');
    let rest = match host.as_str() {
        "chromewebstore.google.com" => path.strip_prefix("/detail/")?,
        "chrome.google.com" => path.strip_prefix("/webstore/detail/")?,
        _ => return None,
    };
    detail_rest_id(rest)
}

/// The id in a detail path after `/detail/`: `<name>/<id>` or `<id>`, maybe followed by a sub-page
/// (`/reviews`, `/support`, `/privacy`). Only the first two parts are looked at, the second first.
fn detail_rest_id(rest: &str) -> Option<String> {
    let parts: Vec<&str> = rest.split('/').take(2).collect();
    parts
        .iter()
        .rev()
        .find(|p| is_id(p))
        .map(|id| (*id).to_string())
}

/// The store's home page, opened by the extensions page's "Get extensions".
pub const STORE_HOME: &str = "https://chromewebstore.google.com/";

/// The extension id of a store detail page at `url` (the page in front), for the address row's "Add to Flare
/// Browser": a store link as [`store_id`] reads it (never a bare id: that is no page), or, when `site` is given
/// (the e2e's fake store, no trailing `/`), `<site>/detail/<name>/<id>`. None for any other page.
pub fn detail_page_id(url: &str, site: Option<&str>) -> Option<String> {
    let url = url.trim();
    if let Some(site) = site
        && is_site_detail(url, site)
    {
        return site_detail_id(url, site);
    }
    if is_id(url) {
        return None;
    }
    store_id(url)
}

/// `url` is under `<site>/detail/` (the e2e's fake store, no trailing `/`).
fn is_site_detail(url: &str, site: &str) -> bool {
    !site.is_empty()
        && url
            .strip_prefix(site)
            .is_some_and(|r| r.starts_with("/detail/"))
}

/// The extension id of the fake store's detail page `<site>/detail/<name>/<id>` at `url`, and nothing for any other
/// page (the real store's included).
pub fn site_detail_id(url: &str, site: &str) -> Option<String> {
    let url = url.trim();
    if !is_site_detail(url, site) {
        return None;
    }
    let rest = &url[site.len() + "/detail/".len()..];
    let end = rest.find(['?', '#']).unwrap_or(rest.len());
    detail_rest_id(&rest[..end])
}

/// The host (lower case) and path of an `https://` address with no user, port or odd characters.
fn url_parts(text: &str) -> Option<(String, String)> {
    let rest = text
        .strip_prefix("https://")
        .or_else(|| text.strip_prefix("HTTPS://"))?;
    let end = rest.find(['?', '#']).unwrap_or(rest.len());
    let rest = &rest[..end];
    let (host, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    if host.is_empty() || host.contains(['@', ':']) || path.contains(['\\', ' ']) {
        return None;
    }
    Some((host.to_ascii_lowercase(), path.to_string()))
}

/// The address the CRX of `id` is fetched from, at `endpoint` (the store's, or the e2e's local one), for the Chrome
/// version `prodversion` ([`prod_version`]).
pub fn crx_url(endpoint: &str, id: &str, prodversion: &str) -> String {
    format!(
        "{endpoint}?response=redirect&acceptformat=crx3&prodversion={prodversion}&x=id%3D{id}%26uc"
    )
}

/// Fetches the CRX at `url`: at most `max` bytes are read. `https_only`: a plain HTTP address or a redirect to
/// one is refused (always, outside the e2e).
pub fn download(url: &str, max: u64, https_only: bool) -> Result<Vec<u8>, String> {
    let tls = ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::NativeTls)
        .root_certs(ureq::tls::RootCerts::PlatformVerifier)
        .build();
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .tls_config(tls)
        .timeout_connect(Some(CONNECT_TIMEOUT))
        .timeout_global(Some(FETCH_TIMEOUT))
        .http_status_as_error(false)
        .https_only(https_only)
        .user_agent(concat!("FlareBrowser/", env!("CARGO_PKG_VERSION")))
        .build()
        .new_agent();
    let resp = agent.get(url).call().map_err(|e| match e {
        ureq::Error::Timeout(_) => "the store did not answer in time".to_string(),
        ureq::Error::HostNotFound => "the store could not be reached".to_string(),
        ureq::Error::Tls(_) => "the store's secure connection failed".to_string(),
        ureq::Error::RequireHttpsOnly(_) => "only an HTTPS address is fetched".to_string(),
        _ => "the store could not be reached".to_string(),
    })?;
    let status = resp.status().as_u16();
    // 204: the store has nothing for this id that the Chrome version it was told can run (or no such id).
    if status == 204 {
        return Err(
            "the store has no version of this extension that runs here (or no such extension)"
                .into(),
        );
    }
    if status == 404 {
        return Err("the store has no such extension".into());
    }
    if status != 200 {
        return Err(format!("the store answered {status}"));
    }
    let mut bytes = Vec::new();
    resp.into_body()
        .into_reader()
        .take(max + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("the download broke off: {}", e.kind()))?;
    if bytes.len() as u64 > max {
        return Err(format!("the download is over {max} bytes"));
    }
    if bytes.is_empty() {
        return Err("the store has no such extension".into());
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "eimadpbcbfnmbkopoojfekhnkhdbieeh";

    #[test]
    fn a_store_id_is_read_from_an_id_or_a_store_link() {
        for good in [
            ID,
            "  eimadpbcbfnmbkopoojfekhnkhdbieeh ",
            "https://chromewebstore.google.com/detail/dark-reader/eimadpbcbfnmbkopoojfekhnkhdbieeh",
            "https://chromewebstore.google.com/detail/eimadpbcbfnmbkopoojfekhnkhdbieeh",
            "https://chromewebstore.google.com/detail/dark-reader/eimadpbcbfnmbkopoojfekhnkhdbieeh?hl=en&pli=1",
            "https://chromewebstore.google.com/detail/dark-reader/eimadpbcbfnmbkopoojfekhnkhdbieeh/",
            "https://chrome.google.com/webstore/detail/dark-reader/eimadpbcbfnmbkopoojfekhnkhdbieeh#x",
            "https://CHROMEWEBSTORE.google.com/detail/x/eimadpbcbfnmbkopoojfekhnkhdbieeh",
        ] {
            assert_eq!(store_id(good).as_deref(), Some(ID), "{good}");
        }
        for bad in [
            "",
            "eimadpbcbfnmbkopoojfekhnkhdbieez",
            "eimadpbcbfnmbkopoojfekhnkhdbiee",
            "EIMADPBCBFNMBKOPOOJFEKHNKHDBIEEH",
            "http://chromewebstore.google.com/detail/x/eimadpbcbfnmbkopoojfekhnkhdbieeh",
            "https://evil.example/detail/x/eimadpbcbfnmbkopoojfekhnkhdbieeh",
            "https://chromewebstore.google.com.evil.example/detail/x/eimadpbcbfnmbkopoojfekhnkhdbieeh",
            "https://user@chromewebstore.google.com/detail/x/eimadpbcbfnmbkopoojfekhnkhdbieeh",
            "https://chromewebstore.google.com:444/detail/x/eimadpbcbfnmbkopoojfekhnkhdbieeh",
            "https://chromewebstore.google.com/search/eimadpbcbfnmbkopoojfekhnkhdbieeh",
            "C:\\ext\\eimadpbcbfnmbkopoojfekhnkhdbieeh",
        ] {
            assert_eq!(store_id(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_detail_page_is_the_stores_own_or_the_tests_site() {
        let page = format!("https://chromewebstore.google.com/detail/dark-reader/{ID}?hl=en");
        assert_eq!(detail_page_id(&page, None).as_deref(), Some(ID));
        assert_eq!(
            detail_page_id(&page, Some("http://127.0.0.1:9")).as_deref(),
            Some(ID)
        );
        // A bare id, the store's home, a search and other sites are no detail page.
        for not in [
            ID.to_string(),
            STORE_HOME.to_string(),
            "https://chromewebstore.google.com/search/dark".to_string(),
            format!("https://example.com/detail/x/{ID}"),
            format!("http://127.0.0.1:9/detail/x/{ID}"),
        ] {
            assert_eq!(detail_page_id(&not, None), None, "{not}");
        }
        // The e2e's fake store: its own detail pages only.
        let site = Some("http://127.0.0.1:9");
        assert_eq!(
            detail_page_id(&format!("http://127.0.0.1:9/detail/fb-probe/{ID}#x"), site).as_deref(),
            Some(ID)
        );
        assert_eq!(
            detail_page_id(&format!("http://127.0.0.1:9/detail/{ID}/"), site).as_deref(),
            Some(ID)
        );
        assert_eq!(
            detail_page_id("http://127.0.0.1:9/detail/x/nope", site),
            None
        );
        assert_eq!(
            detail_page_id(&format!("http://127.0.0.1:90/detail/x/{ID}"), site),
            None
        );
    }

    #[test]
    fn the_crx_address_names_the_id_and_asks_for_crx3() {
        assert_eq!(
            crx_url(UPDATE_ENDPOINT, ID, "143.0.0.0"),
            format!(
                "https://clients2.google.com/service/update2/crx?response=redirect&acceptformat=crx3&prodversion=143.0.0.0&x=id%3D{ID}%26uc"
            )
        );
    }

    #[test]
    fn the_endpoint_is_told_the_engines_chrome_version() {
        assert_eq!(prod_version(Some("143.0.3650.75")), "143.0.0.0");
        assert_eq!(prod_version(Some(" 150.1.2.3 beta")), "150.0.0.0");
        // Not known, not a version, or older than the floor: the floor.
        for v in [None, Some(""), Some("x.1"), Some("120.0.1.1")] {
            assert_eq!(prod_version(v), PROD_VERSION, "{v:?}");
        }
    }

    #[test]
    fn a_detail_pages_sub_page_still_names_its_extension() {
        for sub in ["reviews", "support", "privacy"] {
            let page =
                format!("https://chromewebstore.google.com/detail/dark-reader/{ID}/{sub}?hl=en");
            assert_eq!(detail_page_id(&page, None).as_deref(), Some(ID), "{page}");
            assert_eq!(
                store_id(&format!(
                    "https://chromewebstore.google.com/detail/{ID}/{sub}"
                ))
                .as_deref(),
                Some(ID)
            );
        }
        // Deeper than the second part is not looked at.
        assert_eq!(
            store_id(&format!(
                "https://chromewebstore.google.com/detail/a/b/{ID}"
            )),
            None
        );
        let site = "http://127.0.0.1:9";
        assert_eq!(
            site_detail_id(&format!("{site}/detail/fb-probe/{ID}/reviews"), site).as_deref(),
            Some(ID)
        );
        // The fake site's reader never takes the real store's pages.
        assert_eq!(
            site_detail_id(
                &format!("https://chromewebstore.google.com/detail/x/{ID}"),
                site
            ),
            None
        );
    }

    /// A server on a local port that answers every request with `body` and counts the connections it took.
    fn counting_server(
        body: &'static [u8],
    ) -> (String, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
        use std::io::Write;
        use std::sync::atomic::Ordering;
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let count = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let seen = std::sync::Arc::clone(&count);
        std::thread::spawn(move || {
            for s in listener.incoming() {
                let Ok(mut s) = s else { return };
                seen.fetch_add(1, Ordering::SeqCst);
                let mut buf = [0u8; 4096];
                let _ = std::io::Read::read(&mut s, &mut buf);
                let _ = write!(
                    s,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = s.write_all(body);
            }
        });
        (format!("http://127.0.0.1:{port}/x.crx"), count)
    }

    #[test]
    fn a_plain_http_download_is_refused_when_https_is_required() {
        use std::sync::atomic::Ordering;
        // A real server that would answer: with HTTPS required it is never even connected to.
        let (url, count) = counting_server(b"crx");
        let e = download(&url, 10, true).unwrap_err();
        assert_eq!(e, "only an HTTPS address is fetched");
        assert_eq!(count.load(Ordering::SeqCst), 0);
        // The same address is fetched when plain HTTP is allowed (the e2e's local store).
        assert_eq!(download(&url, 10, false).unwrap(), b"crx");
        assert_eq!(count.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_download_is_capped_and_an_empty_one_refused() {
        use std::io::Write;
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let serve = std::thread::spawn(move || {
            for body in [&b"0123456789ABCDEF"[..], &b""[..], &b"0123"[..]] {
                let (mut s, _) = listener.accept().unwrap();
                let mut buf = [0u8; 4096];
                let _ = std::io::Read::read(&mut s, &mut buf);
                let _ = write!(
                    s,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = s.write_all(body);
            }
        });
        let url = format!("http://127.0.0.1:{port}/x.crx");
        assert!(download(&url, 8, false).unwrap_err().contains("over 8"));
        assert!(download(&url, 8, false).unwrap_err().contains("no such"));
        assert_eq!(download(&url, 8, false).unwrap(), b"0123");
        serve.join().unwrap();
    }
}
