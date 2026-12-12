//! What an extension may do, in words (PR 14): the permission warnings of the install prompt, as Chrome writes them
//! ("Read and change all your data on all websites"), grouped and with no line twice, in place of the raw API list
//! (which the prompt still shows under "Details").
//!
//! Chrome's rules (its permission message table), cut to the permissions extensions commonly ask for:
//! - Sites, from `host_permissions`, the content scripts' `matches` and any match pattern in `permissions`: every
//!   site (`<all_urls>`, `*://*/*`, `http://*/*`, `https://*/*`) is one line that also covers reading the browsing
//!   history (`tabs`, `webNavigation`, `topSites`...). Otherwise up to three hosts are named, then "a number of
//!   websites". `file:` patterns give no line (file access is off unless the person turns it on).
//! - `clipboardRead` and `clipboardWrite` together are one line.
//! - Permissions with no warning in Chrome (`storage`, `alarms`, `activeTab`, `scripting`, `contextMenus`, `idle`,
//!   `offscreen`, `sidePanel`, `unlimitedStorage`, `webRequest`...) give none here either.

use crate::manifest::Manifest;

/// The line for every site.
pub const ALL_SITES: &str = "Read and change all your data on all websites";
/// The line for reading the history without access to every site.
pub const HISTORY_READ: &str = "Read your browsing history";

/// Permissions that reach every site's data (their line is the every-site line, which then covers the history
/// line).
const FULL_ACCESS: &[&str] = &["pageCapture", "proxy", "tabCapture", "debugger"];

/// One permission's line, in the order the lines are shown.
const LINES: &[(&str, &str)] = &[
    ("debugger", "Access the page debugger backend"),
    ("pageCapture", ALL_SITES),
    ("proxy", ALL_SITES),
    ("tabCapture", ALL_SITES),
    (
        "history",
        "Read and change your browsing history on all your signed-in devices",
    ),
    ("tabs", HISTORY_READ),
    ("webNavigation", HISTORY_READ),
    ("sessions", HISTORY_READ),
    ("declarativeNetRequestFeedback", HISTORY_READ),
    (
        "topSites",
        "Read a list of your most frequently visited websites",
    ),
    ("favicon", "Read the icons of the websites you visit"),
    ("bookmarks", "Read and change your bookmarks"),
    ("readingList", "Read and change entries in the reading list"),
    ("tabGroups", "View and manage your tab groups"),
    ("declarativeNetRequest", "Block content on any page"),
    ("downloads", "Manage your downloads"),
    ("downloads.open", "Open downloaded files"),
    ("management", "Manage your apps, extensions, and themes"),
    (
        "nativeMessaging",
        "Communicate with cooperating native applications",
    ),
    ("privacy", "Change your privacy-related settings"),
    (
        "contentSettings",
        "Change your settings that control websites' access to features such as cookies, JavaScript, plugins, geolocation, microphone, camera etc.",
    ),
    ("geolocation", "Detect your physical location"),
    ("desktopCapture", "Capture content of your screen"),
    ("identity.email", "Know your email address"),
    ("ttsEngine", "Read all text spoken using synthesized speech"),
    ("system.storage", "Identify and eject storage devices"),
    ("notifications", "Display notifications"),
];

/// Where a match pattern reaches.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Reach {
    All,
    /// A host (`mail.google.com`), or every host of a domain (`*.google.com` as `google.com` with `true`).
    Host(String, bool),
    /// No web site (`file:`, `chrome-extension:`, or not a pattern).
    None,
}

/// What the match pattern `p` reaches.
fn reach(p: &str) -> Reach {
    let p = p.trim();
    if p == "<all_urls>" {
        return Reach::All;
    }
    let Some((scheme, rest)) = p.split_once("://") else {
        return Reach::None;
    };
    if !matches!(scheme, "*" | "http" | "https" | "ws" | "wss") {
        return Reach::None;
    }
    let host = rest.split('/').next().unwrap_or_default();
    let host = host.rsplit_once('@').map_or(host, |(_, h)| h);
    let host = host
        .split(':')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    match host.as_str() {
        "" => Reach::None,
        "*" => Reach::All,
        h => match h.strip_prefix("*.") {
            Some(domain) if !domain.is_empty() => Reach::Host(domain.to_string(), true),
            _ => Reach::Host(h.to_string(), false),
        },
    }
}

/// The site line for the hosts the extension reaches (none for an empty list).
fn site_line(hosts: &[(String, bool)]) -> Option<String> {
    let name = |(h, all): &(String, bool)| {
        if *all {
            format!("all {h} sites")
        } else {
            h.clone()
        }
    };
    match hosts {
        [] => None,
        [a] => Some(format!("Read and change your data on {}", name(a))),
        [a, b] => Some(format!(
            "Read and change your data on {} and {}",
            name(a),
            name(b)
        )),
        [a, b, c] => Some(format!(
            "Read and change your data on {}, {}, and {}",
            name(a),
            name(b),
            name(c)
        )),
        _ => Some("Read and change your data on a number of websites".to_string()),
    }
}

/// The warnings for the manifest `m`, in the order the prompt shows them.
pub fn warnings(m: &Manifest) -> Vec<String> {
    let patterns = m
        .host_permissions
        .iter()
        .chain(
            m.permissions
                .iter()
                .filter(|p| p.contains("://") || *p == "<all_urls>"),
        )
        .chain(m.content_scripts.iter().flat_map(|c| c.matches.iter()));
    let mut all = false;
    let mut hosts: Vec<(String, bool)> = Vec::new();
    for p in patterns {
        match reach(p) {
            Reach::All => all = true,
            Reach::Host(h, any) => {
                if !hosts.iter().any(|(x, a)| *x == h && *a == any) {
                    hosts.push((h, any));
                }
            }
            Reach::None => {}
        }
    }
    let has = |name: &str| m.permissions.iter().any(|p| p == name);
    let mut out: Vec<String> = Vec::new();
    let mut push = |line: &str| {
        if !out.iter().any(|o| o == line) {
            out.push(line.to_string());
        }
    };
    // These permissions reach every site's data whatever the hosts say.
    let every_site = all || FULL_ACCESS.iter().any(|p| has(p));
    if every_site {
        push(ALL_SITES);
    } else if let Some(line) = site_line(&hosts) {
        push(&line);
    }
    // The clipboard: one line for both, right after the sites (as Chrome lists Bitwarden's).
    let (read, write) = (has("clipboardRead"), has("clipboardWrite"));
    match (read, write) {
        (true, true) => push("Read and modify data you copy and paste"),
        (true, false) => push("Read data you copy and paste"),
        (false, true) => push("Modify data you copy and paste"),
        (false, false) => {}
    }
    for (perm, line) in LINES {
        if !has(perm) || (every_site && *line == HISTORY_READ) {
            continue;
        }
        push(line);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest(perms: &str, hosts: &str, matches: &str) -> Manifest {
        Manifest::parse(&format!(
            r#"{{"manifest_version":3,"name":"x","version":"1",
                "permissions":[{perms}],"host_permissions":[{hosts}],
                "content_scripts":[{{"matches":[{matches}],"js":["c.js"]}}]}}"#
        ))
        .unwrap()
    }

    #[test]
    fn bitwarden_gets_chromes_three_lines() {
        // Bitwarden Password Manager 2026.11.0's manifest, as installed (extensions.json).
        let m = manifest(
            r#""activeTab","alarms","clipboardRead","clipboardWrite","contextMenus","idle","offscreen","scripting",
               "sidePanel","storage","tabs","unlimitedStorage","webNavigation","webRequest","webRequestAuthProvider",
               "notifications""#,
            r#""https://*/*","http://*/*""#,
            r#""*://*/*","file:///*""#,
        );
        assert_eq!(
            warnings(&m),
            [
                "Read and change all your data on all websites",
                "Read and modify data you copy and paste",
                "Display notifications",
            ]
        );
    }

    #[test]
    fn named_sites_up_to_three_then_a_number_of_them() {
        let one = manifest("", r#""https://mail.example.com/*""#, "");
        assert_eq!(
            warnings(&one),
            ["Read and change your data on mail.example.com"]
        );
        let two = manifest("", r#""https://a.example/*""#, r#""*://*.b.example/*""#);
        assert_eq!(
            warnings(&two),
            ["Read and change your data on a.example and all b.example sites"]
        );
        let three = manifest(
            "",
            r#""https://a.example/*","https://b.example/*","https://c.example/*""#,
            "",
        );
        assert_eq!(
            warnings(&three),
            ["Read and change your data on a.example, b.example, and c.example"]
        );
        let four = manifest(
            "",
            r#""https://a.example/*","https://b.example/*","https://c.example/*","https://d.example/*""#,
            "",
        );
        assert_eq!(
            warnings(&four),
            ["Read and change your data on a number of websites"]
        );
        // The same host twice is named once; a file pattern names nothing.
        let same = manifest(
            "",
            r#""https://a.example/*","http://a.example/x""#,
            r#""file:///*""#,
        );
        assert_eq!(warnings(&same), ["Read and change your data on a.example"]);
    }

    #[test]
    fn history_lines_show_without_every_site_and_once() {
        let m = manifest(r#""tabs","webNavigation","storage""#, "", "");
        assert_eq!(warnings(&m), [HISTORY_READ]);
        let m = manifest(
            r#""tabs","bookmarks","clipboardWrite""#,
            r#""<all_urls>""#,
            "",
        );
        assert_eq!(
            warnings(&m),
            [
                ALL_SITES,
                "Modify data you copy and paste",
                "Read and change your bookmarks"
            ]
        );
        // No warnings at all.
        let quiet = manifest(r#""storage","alarms","activeTab","scripting""#, "", "");
        assert!(warnings(&quiet).is_empty());
    }
}
