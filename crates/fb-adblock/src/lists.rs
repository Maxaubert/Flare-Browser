//! The filter lists and their fetch (spec section 9). The lists are never in the repo nor in the build: their
//! licences (GPLv3, CC BY-SA) allow them to be fetched at run time only. Each is fetched over HTTPS with its ETag,
//! so a list that did not change costs one small answer (304). A body is read up to a cap and checked before it
//! is kept: a page of HTML, binary junk or a list with no rule never replaces a good copy.

use std::io::Read;
use std::time::Duration;

/// One filter list the app fetches.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListSource {
    /// The list's name in the cache (letters, digits and `-` only: it is a file name).
    pub id: String,
    /// What the About section calls it.
    pub title: String,
    pub url: String,
    /// Who makes it and under which licence, for the About section's credits.
    pub credit: String,
}

impl ListSource {
    fn new(id: &str, title: &str, url: &str, credit: &str) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            url: url.into(),
            credit: credit.into(),
        }
    }
}

/// The lists the app blocks with (checked 2026-12-05: each answers 200 with an ETag).
pub fn default_lists() -> Vec<ListSource> {
    const UBO: &str = "uBlock Origin's uAssets team, GPLv3";
    vec![
        ListSource::new(
            "easylist",
            "EasyList",
            "https://easylist.to/easylist/easylist.txt",
            "The EasyList authors (easylist.to), GPLv3 or CC BY-SA 3.0",
        ),
        ListSource::new(
            "easyprivacy",
            "EasyPrivacy",
            "https://easylist.to/easylist/easyprivacy.txt",
            "The EasyList authors (easylist.to), GPLv3 or CC BY-SA 3.0",
        ),
        ListSource::new(
            "ublock-filters",
            "uBlock filters",
            "https://ublockorigin.github.io/uAssets/filters/filters.txt",
            UBO,
        ),
        ListSource::new(
            "ublock-privacy",
            "uBlock filters: Privacy",
            "https://ublockorigin.github.io/uAssets/filters/privacy.txt",
            UBO,
        ),
        ListSource::new(
            "ublock-unbreak",
            "uBlock filters: Unbreak",
            "https://ublockorigin.github.io/uAssets/filters/unbreak.txt",
            UBO,
        ),
        ListSource::new(
            "ublock-quick-fixes",
            "uBlock filters: Quick fixes",
            "https://ublockorigin.github.io/uAssets/filters/quick-fixes.txt",
            UBO,
        ),
    ]
}

/// The scriptlets and redirect resources the lists' `+js(...)` rules name, as adblock-rust reads them (Brave's
/// build of uBlock Origin's resources). Fetched as the lists are; never bundled.
pub fn default_resources() -> ListSource {
    ListSource::new(
        "resources",
        "Scriptlet resources",
        "https://raw.githubusercontent.com/brave/adblock-resources/master/dist/resources.json",
        "Brave Software (adblock-resources, MPL-2.0) and uBlock Origin's authors (GPLv3)",
    )
}

/// Lists given by address (the e2e's fixture lists): named `list-0`, `list-1`, ... in the order given.
pub fn given_lists(urls: &[String]) -> Vec<ListSource> {
    urls.iter()
        .enumerate()
        .map(|(i, u)| {
            ListSource::new(
                &format!("list-{i}"),
                &format!("List {}", i + 1),
                u,
                "Given on the command line",
            )
        })
        .collect()
}

/// The largest list body read (EasyList is about 2 MB in 2026).
pub const LIST_MAX: u64 = 16 * 1024 * 1024;
/// The largest resources body read (about 1.2 MB in 2026).
pub const RESOURCES_MAX: u64 = 16 * 1024 * 1024;
/// How long a connection may take to open.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// How long a whole fetch may take, the body included.
pub const FETCH_TIMEOUT: Duration = Duration::from_secs(60);

/// What a fetch brought.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fetched {
    /// A new copy and its ETag (None: the server gave none).
    New { text: String, etag: Option<String> },
    /// The copy we have is still the server's (304).
    NotModified,
    /// Nothing usable; the words say why (for the log, never shown with an address).
    Failed(String),
}

/// The agent every fetch uses: the system's TLS and certificate store, the time limits above, no cookies, and
/// any HTTP status kept as an answer (not an error), so a 304 reads as one.
pub fn agent() -> ureq::Agent {
    let tls = ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::NativeTls)
        .build();
    ureq::Agent::config_builder()
        .tls_config(tls)
        .timeout_connect(Some(CONNECT_TIMEOUT))
        .timeout_global(Some(FETCH_TIMEOUT))
        .http_status_as_error(false)
        .user_agent(concat!("FlareBrowser/", env!("CARGO_PKG_VERSION")))
        .build()
        .new_agent()
}

/// What kind of body a fetch expects.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Body {
    /// A filter list (see [`looks_like_list`]).
    List,
    /// Scriptlet resources (see [`looks_like_resources`]).
    Resources,
}

/// Fetches `url`, asking only for a change since `etag`. At most `max` bytes are read, whatever the server says
/// its length is; a longer body is refused.
pub fn fetch(agent: &ureq::Agent, url: &str, etag: Option<&str>, max: u64, body: Body) -> Fetched {
    let mut req = agent.get(url);
    if let Some(tag) = etag.filter(|t| !t.is_empty()) {
        req = req.header("If-None-Match", tag);
    }
    let resp = match req.call() {
        Ok(r) => r,
        Err(e) => return Fetched::Failed(format!("no answer: {}", error_word(&e))),
    };
    let status = resp.status().as_u16();
    if status == 304 {
        return Fetched::NotModified;
    }
    if status != 200 {
        return Fetched::Failed(format!("the server answered {status}"));
    }
    let tag = resp
        .headers()
        .get("etag")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let mut bytes = Vec::new();
    let read = resp
        .into_body()
        .into_reader()
        .take(max + 1)
        .read_to_end(&mut bytes);
    if let Err(e) = read {
        return Fetched::Failed(format!("the body could not be read: {}", e.kind()));
    }
    if bytes.len() as u64 > max {
        return Fetched::Failed(format!("the body is over {max} bytes"));
    }
    let Ok(text) = String::from_utf8(bytes) else {
        return Fetched::Failed("the body is not UTF-8 text".into());
    };
    let good = match body {
        Body::List => looks_like_list(&text),
        Body::Resources => looks_like_resources(&text),
    };
    if !good {
        return Fetched::Failed("the body is not a filter list".into());
    }
    Fetched::New { text, etag: tag }
}

/// A short, address-free word for a fetch error.
fn error_word(e: &ureq::Error) -> &'static str {
    match e {
        ureq::Error::Timeout(_) => "timed out",
        ureq::Error::HostNotFound => "host not found",
        ureq::Error::Io(_) => "network error",
        ureq::Error::Tls(_) => "TLS error",
        ureq::Error::BadUri(_) => "bad address",
        _ => "error",
    }
}

/// Is this text a filter list? Not HTML (a captive portal's or an error page), no NUL bytes, and at least one line
/// that is a rule (not empty, not a `!` comment, not a `[Adblock Plus]` header).
pub fn looks_like_list(text: &str) -> bool {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let head = text.trim_start();
    if head.starts_with('<') || text.contains('\0') {
        return false;
    }
    text.lines()
        .map(str::trim)
        .any(|l| !l.is_empty() && !l.starts_with('!') && !(l.starts_with('[') && l.ends_with(']')))
}

/// Is this text adblock-rust's resources (a JSON array of resources)?
pub fn looks_like_resources(text: &str) -> bool {
    serde_json::from_str::<Vec<adblock::resources::Resource>>(text).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;

    /// A one-shot server: answers each connection with `answer(request head)`.
    fn serve(answer: impl Fn(&str) -> Vec<u8> + Send + 'static) -> String {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        std::thread::spawn(move || {
            for s in l.incoming().flatten() {
                let mut r = BufReader::new(s.try_clone().unwrap());
                let mut head = String::new();
                let mut line = String::new();
                while r.read_line(&mut line).unwrap_or(0) > 2 {
                    head.push_str(&line);
                    line.clear();
                }
                let mut s = s;
                let _ = s.write_all(&answer(&head));
            }
        });
        base
    }

    fn reply(status: &str, extra: &str, body: &str) -> Vec<u8> {
        format!(
            "HTTP/1.1 {status}\r\nContent-Length: {}\r\n{extra}Connection: close\r\n\r\n{body}",
            body.len()
        )
        .into_bytes()
    }

    const LIST: &str = "! Title: test\n||ads.example^\n";

    #[test]
    fn a_new_list_comes_with_its_etag_and_an_unchanged_one_is_a_304() {
        let base = serve(|head| {
            if head.to_ascii_lowercase().contains("if-none-match: \"v1\"") {
                reply("304 Not Modified", "ETag: \"v1\"\r\n", "")
            } else {
                reply("200 OK", "ETag: \"v1\"\r\n", LIST)
            }
        });
        let a = agent();
        let url = format!("{base}/list.txt");
        assert_eq!(
            fetch(&a, &url, None, LIST_MAX, Body::List),
            Fetched::New {
                text: LIST.into(),
                etag: Some("\"v1\"".into())
            }
        );
        assert_eq!(
            fetch(&a, &url, Some("\"v1\""), LIST_MAX, Body::List),
            Fetched::NotModified
        );
    }

    #[test]
    fn an_error_status_a_bad_body_or_a_closed_port_keep_nothing() {
        let base = serve(|head| {
            if head.contains("/missing") {
                reply("404 Not Found", "", "nope")
            } else if head.contains("/html") {
                reply(
                    "200 OK",
                    "",
                    "<!doctype html><title>Sign in to the Wi-Fi</title>",
                )
            } else if head.contains("/empty") {
                reply("200 OK", "", "! only a comment\n[Adblock Plus 2.0]\n")
            } else {
                // Binary junk.
                let mut out =
                    b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\n".to_vec();
                out.extend_from_slice(&[0u8, 159, 146, 150]);
                out
            }
        });
        let a = agent();
        for path in ["/missing", "/html", "/empty", "/junk"] {
            let got = fetch(&a, &format!("{base}{path}"), None, LIST_MAX, Body::List);
            assert!(matches!(got, Fetched::Failed(_)), "{path}: {got:?}");
        }
        // Nothing listens on a port just let go.
        let port = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let got = fetch(
            &a,
            &format!("http://127.0.0.1:{port}/x"),
            None,
            LIST_MAX,
            Body::List,
        );
        assert!(matches!(got, Fetched::Failed(_)), "{got:?}");
    }

    #[test]
    fn a_body_over_the_cap_is_refused_whatever_its_length_says() {
        let big = "||a.example^\n".repeat(200);
        let base = serve(move |_| {
            // The header claims a small body; the server sends more.
            let mut r =
                b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\nConnection: close\r\n\r\n".to_vec();
            r.extend_from_slice(big.as_bytes());
            r
        });
        let got = fetch(&agent(), &format!("{base}/big"), None, 100, Body::List);
        // Either the cap or the length the server claimed ends it; a 2600-byte body is never kept.
        match got {
            Fetched::New { text, .. } => assert!(text.len() <= 100),
            Fetched::Failed(_) => {}
            Fetched::NotModified => panic!("a 200 is not a 304"),
        }
        let base = serve(|_| reply("200 OK", "", &"||a.example^\n".repeat(200)));
        assert!(matches!(
            fetch(&agent(), &format!("{base}/big"), None, 100, Body::List),
            Fetched::Failed(_)
        ));
    }

    #[test]
    fn a_list_is_told_from_a_web_page_and_resources_from_junk() {
        assert!(looks_like_list("[Adblock Plus 2.0]\n! x\n##.ad\n"));
        assert!(looks_like_list("\u{feff}||ads.example^"));
        assert!(!looks_like_list("  <html><body>login</body></html>"));
        assert!(!looks_like_list("! a\n! b\n\n"));
        assert!(!looks_like_list("||a^\0"));
        assert!(looks_like_resources(
            r#"[{"name":"noop.js","aliases":[],"kind":{"mime":"application/javascript"},"content":"KGZ1bmN0aW9uKCl7fSkoKTs="}]"#
        ));
        assert!(!looks_like_resources("{}"));
        assert!(!looks_like_resources("||a^"));
    }

    #[test]
    fn given_lists_are_named_in_order_and_the_defaults_are_https() {
        let g = given_lists(&["http://127.0.0.1:1/a.txt".into(), "http://x/b".into()]);
        assert_eq!(g[0].id, "list-0");
        assert_eq!(g[1].id, "list-1");
        for l in default_lists().iter().chain([default_resources()].iter()) {
            assert!(l.url.starts_with("https://"), "{}", l.url);
            assert!(l.id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'));
        }
    }
}
