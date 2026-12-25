//! What "this site" means to the site card (`docs/site-card.md`), in one place: the page's origin with either scheme,
//! and its `www.` twin, at the same explicit port. Other subdomains are other sites.

use crate::walls::origin_of;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Site {
    /// The host as the person reads it, with an explicit port.
    label: String,
    origins: Vec<String>,
    hosts: Vec<String>,
    ports: bool,
}

impl Site {
    /// The site of the page at `url` (None: not an http or https page).
    pub fn of(url: &str) -> Option<Self> {
        let origin = origin_of(url)?;
        let (_, rest) = origin.split_once("://")?;
        let parsed = url::Url::parse(&origin).ok()?;
        let host = parsed.host_str()?.to_string();
        let port = parsed.port().map_or(String::new(), |p| format!(":{p}"));
        let named = matches!(parsed.host(), Some(url::Host::Domain(d)) if d != "localhost");
        let mut hosts = vec![host.clone()];
        // An address of numbers and a name with no dot (localhost) have no twin.
        if matches!(parsed.host(), Some(url::Host::Domain(_))) {
            let twin = match host.strip_prefix("www.") {
                Some(bare) => bare.to_string(),
                None => format!("www.{host}"),
            };
            if host.contains('.') && twin.contains('.') {
                hosts.push(twin);
            }
        }
        let origins = hosts
            .iter()
            .flat_map(|h| ["https", "http"].map(|s| format!("{s}://{h}{port}")))
            .collect();
        Some(Self {
            label: rest.to_string(),
            origins,
            hosts,
            ports: !named || !port.is_empty(),
        })
    }

    pub fn label(&self) -> &str {
        &self.label
    }

    pub fn origins(&self) -> &[String] {
        &self.origins
    }

    /// The hosts whose cookies are the site's (a cookie has no port).
    pub fn hosts(&self) -> &[String] {
        &self.hosts
    }

    /// Other sites may well be at other ports of its host: they share its cookies.
    pub fn has_port_neighbours(&self) -> bool {
        self.ports
    }

    /// Whether the page at `url` is one of the site's.
    pub fn holds(&self, url: &str) -> bool {
        origin_of(url).is_some_and(|o| self.origins.contains(&o))
    }
}

/// Whether a cookie kept for `domain` is sent to one of `hosts`: with a leading dot it goes to the domain and all under
/// it, without one to that host only.
pub fn cookie_reaches(domain: &str, hosts: &[String]) -> bool {
    let domain = domain.to_ascii_lowercase();
    match domain.strip_prefix('.') {
        Some("") => false,
        Some(parent) => hosts
            .iter()
            .any(|h| h == parent || h.strip_suffix(parent).is_some_and(|sub| sub.ends_with('.'))),
        None => hosts.contains(&domain),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_site_is_both_schemes_and_the_www_twin_at_one_port() {
        let s = Site::of("https://Example.com/a?b#c").unwrap();
        assert_eq!(s.label(), "example.com");
        assert_eq!(s.hosts(), ["example.com", "www.example.com"]);
        assert_eq!(
            s.origins(),
            [
                "https://example.com",
                "http://example.com",
                "https://www.example.com",
                "http://www.example.com"
            ]
        );
        assert_eq!(
            Site::of("http://www.example.com/").unwrap().hosts()[1],
            "example.com"
        );
        for yes in ["http://example.com/", "https://www.example.com/x"] {
            assert!(s.holds(yes), "{yes}");
        }
        for no in [
            "https://notexample.com/",
            "https://example.com.evil/",
            "https://mail.example.com/",
            "https://example.com:8443/",
            "about:blank",
            "",
        ] {
            assert!(!s.holds(no), "{no}");
        }
    }

    #[test]
    fn ports_numbers_and_bare_names() {
        let s = Site::of("http://localhost:3000/").unwrap();
        assert_eq!((s.label(), s.hosts().len()), ("localhost:3000", 1));
        assert!(s.holds("https://localhost:3000/") && !s.holds("http://localhost:5173/"));
        assert_eq!(
            Site::of("http://127.0.0.1:8/").unwrap().hosts(),
            ["127.0.0.1"]
        );
        assert_eq!(Site::of("http://[::1]/").unwrap().hosts(), ["[::1]"]);
        assert_eq!(Site::of("https://www.com/").unwrap().hosts(), ["www.com"]);
        let ports = |url: &str| Site::of(url).unwrap().has_port_neighbours();
        for yes in [
            "http://localhost/",
            "http://localhost:3000/",
            "http://192.168.1.1/",
            "http://[::1]/",
            "https://shop.example:8443/",
        ] {
            assert!(ports(yes), "{yes}");
        }
        assert!(!ports("https://shop.example/") && !ports("https://shop.example:443/"));
        for none in [
            "about:blank",
            "fb:settings",
            "chrome-extension://abc/x.html",
            "",
        ] {
            assert_eq!(Site::of(none), None, "{none}");
        }
    }

    #[test]
    fn a_cookie_counts_when_it_is_sent_to_the_site() {
        let hosts = Site::of("https://shop.example.com/").unwrap().hosts;
        for yes in [
            "shop.example.com",
            ".shop.example.com",
            ".example.com",
            ".Example.com",
        ] {
            assert!(cookie_reaches(yes, &hosts), "{yes}");
        }
        for no in [
            "example.com",
            "mail.example.com",
            ".mail.example.com",
            ".ple.com",
            ".notexample.com",
            ".",
            "",
        ] {
            assert!(!cookie_reaches(no, &hosts), "{no}");
        }
    }
}
