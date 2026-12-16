//! The host-side fetch for new tab widgets (look N2). A widget has no network of its own (its frame's policy is
//! `connect-src 'none'`); it asks the page, the page asks the app, and the app fetches here, under these rules:
//!
//! - https only, port 443 only, no user name or password in the address, an address of at most 2000 characters;
//! - the host must match one of the hosts the person approved for that widget (`host_allowed`);
//! - every address the name resolves to must be public: loopback, private, link-local, shared (CGNAT), multicast,
//!   unspecified, documentation and mapped-IPv4 forms of those are refused, **at connect time inside the resolver**
//!   (so a name that answers a public address first and a private one later gets nothing: DNS rebinding);
//! - redirects are followed by hand, at most 3, and each hop goes through every rule above again (it must stay on
//!   an approved host);
//! - no cookies, no credentials, no referrer, a polite User-Agent, a body of at most 1 MB read with a cap, a
//!   10 second limit for the whole request;
//! - a per-widget and a global rate limit, and a short cache, so a page that loops cannot hammer a server.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::{Duration, Instant};

use ureq::unversioned::resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::{DefaultConnector, NextTimeout};

/// The largest body a widget gets, in bytes.
pub const BODY_MAX: u64 = 1 << 20;
/// The whole request must end within this.
pub const TIMEOUT: Duration = Duration::from_secs(10);
/// Redirects followed.
pub const HOPS_MAX: usize = 3;
/// The longest address.
pub const URL_MAX: usize = 2000;
/// How long an answer is reused.
pub const CACHE_FOR: Duration = Duration::from_secs(60);

const MARK: &str = "fb-blocked-address";

/// Why a request was refused before or while it ran (words for the widget's console; never an address).
#[derive(Debug, PartialEq, Eq)]
pub enum Refused {
    NotHttps,
    BadAddress,
    HostNotApproved,
    PrivateAddress,
    TooManyRedirects,
    TooBig,
    Failed(&'static str),
    Status(u16),
    RateLimited,
}

impl Refused {
    pub fn words(&self) -> String {
        match self {
            Refused::NotHttps => "only https addresses on port 443 can be fetched".into(),
            Refused::BadAddress => "that is not a fetchable address".into(),
            Refused::HostNotApproved => "that host is not in the widget's approved list".into(),
            Refused::PrivateAddress => {
                "that name points at a private or local address, which is never fetched".into()
            }
            Refused::TooManyRedirects => "too many redirects".into(),
            Refused::TooBig => "the answer is over 1 MB".into(),
            Refused::Failed(w) => format!("the request failed: {w}"),
            Refused::Status(s) => format!("the server answered {s}"),
            Refused::RateLimited => "too many requests: wait a little".into(),
        }
    }
}

/// An address a widget may reach: not loopback, private, link-local, shared, multicast, unspecified, broadcast,
/// documentation, benchmarking or reserved; mapped and compatible IPv4 forms follow their IPv4 rules.
pub fn is_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(a) => public_v4(a),
        IpAddr::V6(a) => public_v6(a),
    }
}

fn public_v4(a: Ipv4Addr) -> bool {
    let o = a.octets();
    !(a.is_loopback()
        || a.is_private()
        || a.is_link_local()
        || a.is_unspecified()
        || a.is_broadcast()
        || a.is_multicast()
        || a.is_documentation()
        || o[0] == 0
        // 100.64.0.0/10 shared address space (CGNAT)
        || (o[0] == 100 && (o[1] & 0xC0) == 0x40)
        // 192.0.0.0/24 protocol assignments, 198.18.0.0/15 benchmarking
        || (o[0] == 192 && o[1] == 0 && o[2] == 0)
        || (o[0] == 198 && (o[1] & 0xFE) == 18)
        // 240.0.0.0/4 reserved
        || o[0] >= 240)
}

fn public_v6(a: Ipv6Addr) -> bool {
    if let Some(v4) = a.to_ipv4_mapped() {
        return public_v4(v4);
    }
    let s = a.segments();
    // ::/96 compatible forms and the NAT64 prefix carry an IPv4 address in the last 32 bits.
    if s[..6] == [0, 0, 0, 0, 0, 0] {
        return public_v4(Ipv4Addr::new(
            (s[6] >> 8) as u8,
            s[6] as u8,
            (s[7] >> 8) as u8,
            s[7] as u8,
        )) && !a.is_unspecified()
            && !a.is_loopback();
    }
    if s[0] == 0x64 && s[1] == 0xff9b && s[2..6] == [0, 0, 0, 0] {
        return public_v4(Ipv4Addr::new(
            (s[6] >> 8) as u8,
            s[6] as u8,
            (s[7] >> 8) as u8,
            s[7] as u8,
        ));
    }
    !(a.is_loopback()
        || a.is_unspecified()
        || a.is_multicast()
        // fc00::/7 unique local, fe80::/10 link-local, fec0::/10 site-local (retired)
        || (s[0] & 0xFE00) == 0xFC00
        || (s[0] & 0xFFC0) == 0xFE80
        || (s[0] & 0xFFC0) == 0xFEC0
        // 2001:db8::/32 documentation, 2001::/32 Teredo, 2002::/16 6to4 (carries an IPv4 address)
        || (s[0] == 0x2001 && (s[1] == 0x0db8 || s[1] == 0))
        || s[0] == 0x2002)
}

/// Keeps the addresses only if every one is public (an empty or mixed answer gives `None`: fail closed).
pub fn only_public(addrs: &[SocketAddr]) -> Option<Vec<SocketAddr>> {
    if addrs.is_empty() || addrs.iter().any(|a| !is_public_ip(a.ip())) {
        None
    } else {
        Some(addrs.to_vec())
    }
}

/// A host pattern: `example.com` (exactly that host) or `*.example.com` (any subdomain, never the bare name).
/// Lower-case letters, digits, hyphens and dots; at least two labels; no wildcard anywhere else.
pub fn host_pattern_ok(p: &str) -> bool {
    let body = p.strip_prefix("*.").unwrap_or(p);
    if body.len() > 253 || body.is_empty() {
        return false;
    }
    let labels: Vec<&str> = body.split('.').collect();
    labels.len() >= 2
        && labels.iter().all(|l| {
            !l.is_empty()
                && l.len() <= 63
                && !l.starts_with('-')
                && !l.ends_with('-')
                && l.bytes()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
        })
        // a bare IP is not a name
        && !labels.iter().all(|l| l.bytes().all(|c| c.is_ascii_digit()))
        // the last label is a name, not a number
        && !labels.last().is_some_and(|l| l.bytes().all(|c| c.is_ascii_digit()))
}

/// `host` (lower case) is allowed by one of the approved patterns.
pub fn host_allowed(host: &str, approved: &[String]) -> bool {
    approved.iter().any(|p| {
        if !host_pattern_ok(p) {
            return false;
        }
        match p.strip_prefix("*.") {
            Some(base) => host.len() > base.len() + 1 && host.ends_with(&format!(".{base}")),
            None => host == p,
        }
    })
}

/// The checked parts of an address a widget wants.
#[derive(Debug, PartialEq, Eq)]
pub struct Target {
    pub url: String,
    pub host: String,
}

/// The address checked against the shape rules and the approved hosts (not yet resolved).
pub fn check_url(raw: &str, approved: &[String]) -> Result<Target, Refused> {
    if raw.len() > URL_MAX || raw.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(Refused::BadAddress);
    }
    let u = url::Url::parse(raw).map_err(|_| Refused::BadAddress)?;
    if u.scheme() != "https" {
        return Err(Refused::NotHttps);
    }
    if !u.username().is_empty() || u.password().is_some() {
        return Err(Refused::BadAddress);
    }
    if u.port().is_some_and(|p| p != 443) {
        return Err(Refused::NotHttps);
    }
    let host = match u.host() {
        Some(url::Host::Domain(d)) => d.to_ascii_lowercase(),
        // an address typed as a number is never an approved host name
        Some(_) => return Err(Refused::HostNotApproved),
        None => return Err(Refused::BadAddress),
    };
    if !host_allowed(&host, approved) {
        return Err(Refused::HostNotApproved);
    }
    Ok(Target {
        url: u.to_string(),
        host,
    })
}

/// The resolver the agent uses: the system's, then only public addresses (the check at connect time).
#[derive(Debug, Default)]
struct PublicOnly(DefaultResolver);

impl Resolver for PublicOnly {
    fn resolve(
        &self,
        uri: &ureq::http::Uri,
        config: &ureq::config::Config,
        timeout: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let all = self.0.resolve(uri, config, timeout)?;
        let list: Vec<SocketAddr> = all.iter().copied().collect();
        match only_public(&list) {
            Some(_) => Ok(all),
            None => Err(ureq::Error::Io(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                MARK,
            ))),
        }
    }
}

fn agent_config() -> ureq::config::Config {
    let tls = ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::NativeTls)
        .root_certs(ureq::tls::RootCerts::PlatformVerifier)
        .build();
    ureq::Agent::config_builder()
        .tls_config(tls)
        .timeout_global(Some(TIMEOUT))
        .timeout_connect(Some(Duration::from_secs(5)))
        .http_status_as_error(false)
        .https_only(true)
        .max_redirects(0)
        // No proxy, whatever HTTP_PROXY, HTTPS_PROXY or ALL_PROXY say: the address check runs in our resolver, and a
        // proxy would resolve the name itself and skip it (SSRF). Cost: a person who can reach the web only through
        // a proxy gets "failed" from widget fetches.
        .proxy(None)
        .user_agent(concat!(
            "FlareBrowser/",
            env!("CARGO_PKG_VERSION"),
            " (new tab widget)"
        ))
        .build()
}

fn agent() -> ureq::Agent {
    ureq::Agent::with_parts(
        agent_config(),
        DefaultConnector::default(),
        PublicOnly::default(),
    )
}

/// What a fetch gave.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fetched {
    pub status: u16,
    pub ctype: String,
    pub text: String,
}

/// A name for the answer's kind, kept short (the part before `;`, lower case, at most 60 characters).
fn ctype_of(v: Option<&str>) -> String {
    v.unwrap_or("")
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase()
        .chars()
        .filter(|c| c.is_ascii_graphic())
        .take(60)
        .collect()
}

/// The next address after a redirect: `Location` against the current address, then every rule again.
#[cfg(test)]
pub fn next_hop(current: &str, location: &str, approved: &[String]) -> Result<Target, Refused> {
    next_hop_in(current, location, Scope::Hosts(approved))
}

/// Which hosts a request may reach: the ones the person approved for a widget, or (only for the closed readers of
/// Price Watch and the feed list, where the person typed the address themselves) any public name.
#[derive(Clone, Copy, Debug)]
pub enum Scope<'a> {
    Hosts(&'a [String]),
    AnyPublic,
}

/// The scope for a read: `None` is any public host (shipped readers only), `Some` the widget's approved hosts.
pub fn scope_of(reach: &Option<Vec<String>>) -> Scope<'_> {
    match reach {
        None => Scope::AnyPublic,
        Some(h) => Scope::Hosts(h),
    }
}

/// A name that is not a public internet name at all (checked before any lookup; the lookup is checked again).
fn internal_name(host: &str) -> bool {
    // `localhost.` (a trailing dot) is the same name
    let host = host.trim_end_matches('.');
    !host.contains('.')
        || [
            ".local",
            ".localhost",
            ".internal",
            ".lan",
            ".home",
            ".invalid",
            ".corp",
            ".intranet",
            ".private",
            ".localdomain",
        ]
        .iter()
        .any(|t| host.ends_with(t))
        || host == "localhost"
}

/// [`check_url`] for a scope.
pub fn check_url_in(raw: &str, scope: Scope<'_>) -> Result<Target, Refused> {
    match scope {
        Scope::Hosts(h) => check_url(raw, h),
        Scope::AnyPublic => {
            // The shape rules are the same; only the list of hosts differs, so ask with a wildcard-free stand-in.
            let t = check_url(raw, &["any.invalid".to_string()]);
            match t {
                Err(Refused::HostNotApproved) => {
                    let u = url::Url::parse(raw).map_err(|_| Refused::BadAddress)?;
                    match u.host() {
                        Some(url::Host::Domain(d)) => {
                            let host = d.to_ascii_lowercase();
                            if internal_name(&host) {
                                return Err(Refused::HostNotApproved);
                            }
                            Ok(Target {
                                url: u.to_string(),
                                host,
                            })
                        }
                        _ => Err(Refused::HostNotApproved),
                    }
                }
                other => other,
            }
        }
    }
}

fn next_hop_in(current: &str, location: &str, scope: Scope<'_>) -> Result<Target, Refused> {
    let base = url::Url::parse(current).map_err(|_| Refused::BadAddress)?;
    let next = base.join(location).map_err(|_| Refused::BadAddress)?;
    check_url_in(next.as_str(), scope)
}

/// What one request asks beyond the address.
#[derive(Clone, Debug, Default)]
pub struct Ask<'a> {
    /// A JSON body: the request is a POST (never followed through a redirect).
    pub body: Option<&'a str>,
    /// The `Accept` header.
    pub accept: Option<&'a str>,
    /// The cap on the body, in bytes (at most [`BODY_MAX`]).
    pub cap: Option<u64>,
}

/// A whole answer, as bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Raw {
    pub status: u16,
    pub ctype: String,
    pub body: Vec<u8>,
}

/// The one request header the Entur journey planner asks of every client.
fn client_name(host: &str) -> Option<&'static str> {
    (host == "api.entur.io").then_some("flarebrowser-newtab")
}

/// Fetches `raw` under `scope`. Blocking: call it on a thread. A non-2xx answer is returned (the caller decides);
/// every refusal of the rules is an `Err`.
pub fn fetch_raw(raw: &str, scope: Scope<'_>, ask: &Ask<'_>) -> Result<Raw, Refused> {
    let mut target = check_url_in(raw, scope)?;
    let agent = agent();
    let started = Instant::now();
    let cap = ask.cap.unwrap_or(BODY_MAX).min(BODY_MAX);
    for _ in 0..=HOPS_MAX {
        if started.elapsed() >= TIMEOUT {
            return Err(Refused::Failed("timed out"));
        }
        let accept = ask
            .accept
            .unwrap_or("application/json, text/plain, application/xml, text/xml, */*;q=0.5");
        let result = match ask.body {
            Some(body) => {
                let mut r = agent
                    .post(&target.url)
                    .header("Accept", accept)
                    .header("Accept-Language", "en")
                    .header("Content-Type", "application/json");
                if let Some(n) = client_name(&target.host) {
                    r = r.header("ET-Client-Name", n);
                }
                r.send(body)
            }
            None => {
                let mut r = agent
                    .get(&target.url)
                    .header("Accept", accept)
                    .header("Accept-Language", "en");
                if let Some(n) = client_name(&target.host) {
                    r = r.header("ET-Client-Name", n);
                }
                r.call()
            }
        };
        let resp = result.map_err(|e| match &e {
            ureq::Error::Io(io) if io.to_string() == MARK => Refused::PrivateAddress,
            ureq::Error::Timeout(_) => Refused::Failed("timed out"),
            ureq::Error::HostNotFound => Refused::Failed("host not found"),
            ureq::Error::Tls(_) => Refused::Failed("TLS error"),
            _ => Refused::Failed("network error"),
        })?;
        let status = resp.status().as_u16();
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            if ask.body.is_some() {
                return Err(Refused::Failed("the server redirected a post"));
            }
            let loc = resp
                .headers()
                .get("location")
                .and_then(|v| v.to_str().ok())
                .ok_or(Refused::BadAddress)?
                .to_string();
            target = next_hop_in(&target.url, &loc, scope)?;
            continue;
        }
        let ctype = ctype_of(
            resp.headers()
                .get("content-type")
                .and_then(|v| v.to_str().ok()),
        );
        let body =
            fb_guard::read_capped(resp.into_body().into_reader(), cap).map_err(|e| match e {
                fb_guard::Capped::TooLarge => Refused::TooBig,
                fb_guard::Capped::Io(_) => Refused::Failed("the answer could not be read"),
            })?;
        return Ok(Raw {
            status,
            ctype,
            body,
        });
    }
    Err(Refused::TooManyRedirects)
}

/// Fetches `raw` for a widget whose approved hosts are `approved`. Blocking: call it on a thread.
pub fn fetch(raw: &str, approved: &[String]) -> Result<Fetched, Refused> {
    fetch_ask(raw, approved, &Ask::default())
}

/// [`fetch`] with a body or other asks; the answer is text and a bad status is an error.
pub fn fetch_ask(raw: &str, approved: &[String], ask: &Ask<'_>) -> Result<Fetched, Refused> {
    let r = fetch_raw(raw, Scope::Hosts(approved), ask)?;
    if !(200..300).contains(&r.status) {
        return Err(Refused::Status(r.status));
    }
    Ok(Fetched {
        status: r.status,
        ctype: r.ctype,
        text: String::from_utf8_lossy(&r.body).into_owned(),
    })
}

/// A per-key and a global rate limit with a window; `allow` is false when either is full.
pub struct Rates {
    per_key: HashMap<String, (Instant, u32)>,
    global: (Instant, u32),
    window: Duration,
    key_max: u32,
    global_max: u32,
}

impl Rates {
    pub fn new(window: Duration, key_max: u32, global_max: u32) -> Self {
        Self {
            per_key: HashMap::new(),
            global: (Instant::now(), 0),
            window,
            key_max,
            global_max,
        }
    }

    pub fn allow(&mut self, key: &str, now: Instant) -> bool {
        if now.duration_since(self.global.0) >= self.window {
            self.global = (now, 0);
        }
        if self.per_key.len() > 256 {
            let w = self.window;
            self.per_key.retain(|_, (t, _)| now.duration_since(*t) < w);
        }
        let e = self.per_key.entry(key.to_string()).or_insert((now, 0));
        if now.duration_since(e.0) >= self.window {
            *e = (now, 0);
        }
        if e.1 >= self.key_max || self.global.1 >= self.global_max {
            return false;
        }
        e.1 += 1;
        self.global.1 += 1;
        true
    }
}

/// A small answer cache: (widget, address) for [`CACHE_FOR`], at most 64 entries.
#[derive(Default)]
pub struct Cache {
    items: HashMap<(String, String), (Instant, Fetched)>,
}

impl Cache {
    pub fn get(&self, wid: &str, url: &str, now: Instant) -> Option<Fetched> {
        self.items
            .get(&(wid.to_string(), url.to_string()))
            .filter(|(t, _)| now.duration_since(*t) < CACHE_FOR)
            .map(|(_, f)| f.clone())
    }

    pub fn put(&mut self, wid: &str, url: &str, f: Fetched, now: Instant) {
        if self.items.len() >= 64 {
            self.items
                .retain(|_, (t, _)| now.duration_since(*t) < CACHE_FOR);
            if self.items.len() >= 64 {
                self.items.clear();
            }
        }
        self.items
            .insert((wid.to_string(), url.to_string()), (now, f));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    fn hosts(l: &[&str]) -> Vec<String> {
        l.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn the_agent_ignores_proxy_settings() {
        assert!(agent_config().proxy().is_none());
    }

    #[test]
    fn a_host_scope_refuses_a_public_host_outside_its_list() {
        let reach = Some(vec!["feeds.example.com".to_string()]);
        let scope = scope_of(&reach);
        assert!(check_url_in("https://feeds.example.com/rss", scope).is_ok());
        assert!(check_url_in("https://evil.example.net/?d=secret", scope).is_err());
        assert!(check_url_in("https://evil.example.net/", scope_of(&None)).is_ok());
        let none = Some(Vec::new());
        assert!(check_url_in("https://feeds.example.com/rss", scope_of(&none)).is_err());
    }

    #[test]
    fn private_and_special_addresses_are_never_public() {
        for bad in [
            "127.0.0.1",
            "127.8.8.8",
            "10.0.0.1",
            "172.16.5.5",
            "172.31.255.255",
            "192.168.1.1",
            "169.254.169.254",
            "0.0.0.0",
            "0.1.2.3",
            "100.64.0.1",
            "100.127.255.255",
            "192.0.0.8",
            "198.18.0.1",
            "198.19.255.255",
            "224.0.0.1",
            "255.255.255.255",
            "240.0.0.1",
            "192.0.2.1",
            "::1",
            "::",
            "fe80::1",
            "fc00::1",
            "fd12:3456::1",
            "fec0::1",
            "ff02::1",
            "::ffff:127.0.0.1",
            "::ffff:10.1.2.3",
            "::ffff:169.254.169.254",
            "::127.0.0.1",
            "64:ff9b::7f00:1",
            "2001:db8::1",
            "2002:7f00:1::1",
        ] {
            assert!(!is_public_ip(ip(bad)), "{bad} must be refused");
        }
    }

    #[test]
    fn ordinary_public_addresses_pass() {
        for good in [
            "1.1.1.1",
            "8.8.8.8",
            "93.184.216.34",
            "172.32.0.1",
            "100.63.255.255",
            "100.128.0.1",
            "198.17.255.255",
            "198.20.0.1",
            "2606:4700:4700::1111",
            "2a00:1450:4001::200e",
            "::ffff:8.8.8.8",
        ] {
            assert!(is_public_ip(ip(good)), "{good} must pass");
        }
    }

    #[test]
    fn a_mixed_or_empty_answer_gets_nothing() {
        let a = |s: &str| SocketAddr::new(ip(s), 443);
        assert!(only_public(&[a("8.8.8.8"), a("1.1.1.1")]).is_some());
        // DNS rebinding in one answer: one public and one private address is refused whole.
        assert!(only_public(&[a("8.8.8.8"), a("127.0.0.1")]).is_none());
        assert!(only_public(&[a("169.254.169.254")]).is_none());
        assert!(only_public(&[]).is_none());
    }

    #[test]
    fn host_patterns_are_closed() {
        assert!(host_pattern_ok("api.open-meteo.com"));
        assert!(host_pattern_ok("*.example.com"));
        for bad in [
            "*",
            "*.*",
            "example",
            "*.com.",
            "*example.com",
            "ex*ample.com",
            "Example.com",
            "a..b.com",
            "-a.com",
            "a.com/",
            "a.com:443",
            "127.0.0.1",
            "1.2.3.4",
            "a b.com",
            "",
            "*.",
            "a.1",
        ] {
            assert!(!host_pattern_ok(bad), "{bad:?} must be refused");
        }
    }

    #[test]
    fn a_wildcard_means_a_subdomain_and_never_the_bare_name() {
        let a = hosts(&["*.example.com", "api.other.org"]);
        assert!(host_allowed("x.example.com", &a));
        assert!(host_allowed("a.b.example.com", &a));
        assert!(!host_allowed("example.com", &a));
        assert!(!host_allowed("badexample.com", &a));
        assert!(!host_allowed("example.com.evil.net", &a));
        assert!(host_allowed("api.other.org", &a));
        assert!(!host_allowed("x.api.other.org", &a));
        assert!(!host_allowed("a.com", &[]));
        assert!(!host_allowed("a.com", &hosts(&["*"])));
    }

    #[test]
    fn the_address_shape_is_checked() {
        let ok = hosts(&["api.example.com"]);
        assert!(check_url("https://api.example.com/v1/x?y=1", &ok).is_ok());
        assert!(check_url("https://API.example.com:443/x", &ok).is_ok());
        assert_eq!(
            check_url("http://api.example.com/", &ok),
            Err(Refused::NotHttps)
        );
        assert_eq!(
            check_url("https://api.example.com:8443/", &ok),
            Err(Refused::NotHttps)
        );
        assert_eq!(
            check_url("https://user:pw@api.example.com/", &ok),
            Err(Refused::BadAddress)
        );
        assert_eq!(
            check_url("https://other.example.com/", &ok),
            Err(Refused::HostNotApproved)
        );
        assert_eq!(
            check_url("https://127.0.0.1/", &ok),
            Err(Refused::HostNotApproved)
        );
        assert_eq!(
            check_url("https://[::1]/", &ok),
            Err(Refused::HostNotApproved)
        );
        assert_eq!(
            check_url("https://2130706433/", &ok),
            Err(Refused::HostNotApproved)
        );
        assert_eq!(
            check_url("file:///c:/windows/win.ini", &ok),
            Err(Refused::NotHttps)
        );
        assert_eq!(
            check_url("https://api.example.com/\nx", &ok),
            Err(Refused::BadAddress)
        );
        assert_eq!(
            check_url(
                &format!("https://api.example.com/{}", "a".repeat(2000)),
                &ok
            ),
            Err(Refused::BadAddress)
        );
        assert_eq!(check_url("not a url", &ok), Err(Refused::BadAddress));
    }

    #[test]
    fn a_redirect_must_stay_on_an_approved_https_host() {
        let ok = hosts(&["api.example.com"]);
        let here = "https://api.example.com/a";
        assert!(next_hop(here, "/b", &ok).is_ok());
        assert!(next_hop(here, "https://api.example.com/c", &ok).is_ok());
        // away to another host, to plain http, to a private name, to a number
        assert!(next_hop(here, "https://evil.net/", &ok).is_err());
        assert!(next_hop(here, "http://api.example.com/", &ok).is_err());
        assert!(next_hop(here, "https://127.0.0.1/admin", &ok).is_err());
        assert!(next_hop(here, "https://169.254.169.254/latest/meta-data", &ok).is_err());
        assert!(next_hop(here, "//evil.net/x", &ok).is_err());
        assert!(next_hop(here, "file:///x", &ok).is_err());
    }

    #[test]
    fn the_any_public_readers_refuse_every_way_to_name_this_pc_or_the_lan() {
        // look N4: the price and feed readers take any public https address, so the shape rules carry the weight.
        for bad in [
            "https://127.0.0.1/",
            "https://127.1/",
            "https://0x7f.0.0.1/",
            "https://0177.0.0.1/",
            "https://2130706433/",
            "https://[::1]/",
            "https://[::ffff:127.0.0.1]/",
            "https://[::ffff:7f00:1]/",
            "https://10.0.0.5/",
            "https://192.168.1.1/",
            "https://169.254.169.254/latest/meta-data",
            "https://[fe80::1]/",
            "https://[fd00::1]/",
            "https://localhost/",
            "https://localhost./",
            "https://printer.local/",
            "https://router.lan/",
            "https://intranet/",
            "https://a.localhost/",
            "https://user:pw@example.com/",
            "https://example.com:444/",
            "http://example.com/",
            "ftp://example.com/",
            "file:///c:/windows/win.ini",
            "javascript:alert(1)",
            "https://",
            "https:///x",
        ] {
            assert!(
                check_url_in(bad, Scope::AnyPublic).is_err(),
                "the reader accepted {bad}"
            );
        }
        assert!(check_url_in("https://www.komplett.no/product/1", Scope::AnyPublic).is_ok());
        // a redirect from a public page to any of these is refused at the hop
        for loc in [
            "https://127.0.0.1/",
            "http://example.com/x",
            "//10.1.1.1/",
            "https://[::1]/",
        ] {
            assert!(
                next_hop_in("https://example.com/a", loc, Scope::AnyPublic).is_err(),
                "a redirect to {loc} was followed"
            );
        }
        assert!(next_hop_in("https://example.com/a", "/b", Scope::AnyPublic).is_ok());
    }

    #[test]
    fn a_name_that_points_at_this_pc_is_refused_when_it_is_connected() {
        // a bare name has one label, so it is not an approved pattern at all
        assert_eq!(
            fetch("https://localhost/", &hosts(&["localhost"])),
            Err(Refused::HostNotApproved)
        );
        // the same stop one step later: the resolver itself refuses a name that points at this PC
        let uri: ureq::http::Uri = "https://localhost/".parse().unwrap();
        let config = ureq::Agent::config_builder().build();
        let r = PublicOnly::default().resolve(
            &uri,
            &config,
            NextTimeout {
                after: ureq::unversioned::transport::time::Duration::NotHappening,
                reason: ureq::Timeout::Global,
                per_read: None,
                per_write: None,
            },
        );
        assert!(r.is_err(), "localhost must not resolve for a widget");
    }

    #[test]
    fn rates_count_per_widget_and_in_all() {
        let now = Instant::now();
        let mut r = Rates::new(Duration::from_secs(60), 3, 5);
        assert!(r.allow("a", now));
        assert!(r.allow("a", now));
        assert!(r.allow("a", now));
        assert!(!r.allow("a", now));
        assert!(r.allow("b", now));
        assert!(r.allow("b", now));
        assert!(!r.allow("c", now), "the global limit of 5 is full");
        let later = now + Duration::from_secs(61);
        assert!(r.allow("a", later));
    }

    #[test]
    fn the_cache_keeps_an_answer_for_a_minute() {
        let now = Instant::now();
        let mut c = Cache::default();
        let f = Fetched {
            status: 200,
            ctype: "application/json".into(),
            text: "{}".into(),
        };
        c.put("w", "https://a.com/", f.clone(), now);
        assert_eq!(c.get("w", "https://a.com/", now), Some(f));
        assert!(c.get("other", "https://a.com/", now).is_none());
        assert!(
            c.get("w", "https://a.com/", now + Duration::from_secs(61))
                .is_none()
        );
    }

    #[test]
    fn the_answer_kind_is_short_and_plain() {
        assert_eq!(
            ctype_of(Some("Application/JSON; charset=utf-8")),
            "application/json"
        );
        assert_eq!(ctype_of(None), "");
    }
}
