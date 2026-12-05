//! The blocker the window asks (spec section 9): adblock-rust's engine with the person's switches. It lives on the
//! UI thread; the engine is built (or read from the cache) on the worker and handed over whole.
//!
//! - A request is checked with its address, the tab's page and its kind. Nothing is blocked while there is no
//!   engine yet, while blocking is off, on a site switched off, or for an address that is not http(s) or ws(s).
//! - A page's script holds its hide rules (one CSS rule per selector, each put in a constructed style sheet on its
//!   own, so one bad selector drops only itself and a page's CSP cannot stop them) and its scriptlets. It runs in
//!   every frame of the page as each document is made, so it checks the host itself and runs once per document.
//! - The lists' generic rules (`##.ad-banner`) are keyed by class name and id: once a page's document is parsed,
//!   its class names and ids give the selectors to hide ([`Blocker::generic_hides`]), run once in that document.

use std::collections::BTreeSet;

use adblock::Engine;
use adblock::lists::{FilterSet, ParseOptions};
use adblock::request::Request;
use adblock::resources::Resource;

use crate::switches::Switches;

/// The engine made from the lists' texts (the order does not matter).
pub fn compile<'a>(lists: impl IntoIterator<Item = &'a str>) -> Engine {
    let mut set = FilterSet::new(false);
    for text in lists {
        set.add_filter_list(text.to_string(), ParseOptions::default());
    }
    Engine::new_with_filter_set(set)
}

/// What the window knows of the engine's state.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Status {
    /// An engine is loaded (from the cache or new).
    pub ready: bool,
    /// The lists it was made from, by id.
    pub lists: Vec<String>,
    /// When the lists were last looked at (ms since the epoch; 0: never).
    pub checked_ms: i64,
    /// The last fetch's trouble, when the last refresh had one (for the About section).
    pub trouble: Option<String>,
}

/// The engine, the switches and the status.
pub struct Blocker {
    engine: Option<Engine>,
    switches: Switches,
    status: Status,
    /// The page script's once-per-document mark (see [`page_script`]).
    mark: String,
}

impl Default for Blocker {
    fn default() -> Self {
        Self::new(Switches::default())
    }
}

/// The host of an address in lower case, or None when it has none.
pub fn host_of(url: &str) -> Option<String> {
    let u = url::Url::parse(url).ok()?;
    u.host_str()
        .filter(|h| !h.is_empty())
        .map(|h| h.to_ascii_lowercase())
}

/// The site a switch names: the host without a leading `www.`.
pub fn site_key(url: &str) -> Option<String> {
    let host = host_of(url)?;
    Some(
        host.strip_prefix("www.")
            .map_or(host.clone(), str::to_string),
    )
}

impl Blocker {
    pub fn new(switches: Switches) -> Self {
        Self {
            engine: None,
            switches,
            status: Status::default(),
            mark: new_mark(),
        }
    }

    /// A new engine (with its scriptlet resources, which the cache does not keep inside it).
    pub fn set_engine(&mut self, mut engine: Engine, resources: Vec<Resource>, status: Status) {
        engine.use_resources(resources);
        self.engine = Some(engine);
        self.status = Status {
            ready: true,
            ..status
        };
    }

    /// The worker looked at the lists and nothing changed (or a fetch failed): only the status moves.
    pub fn set_status(&mut self, mut status: Status) {
        status.ready = self.engine.is_some();
        self.status = status;
    }

    pub fn status(&self) -> &Status {
        &self.status
    }

    pub fn switches(&self) -> &Switches {
        &self.switches
    }

    pub fn switches_mut(&mut self) -> &mut Switches {
        &mut self.switches
    }

    /// Is blocking on for the page at `page` (on everywhere, and its site not switched off)?
    pub fn on_for(&self, page: &str) -> bool {
        self.switches.on && site_key(page).is_none_or(|s| !self.switches.is_off(&s))
    }

    /// Is this request of the page at `page` blocked? `kind` is the lists' name for it (`script`, `image`, ...),
    /// `method` in lower case.
    pub fn should_block(&self, url: &str, page: &str, kind: &str, method: &str) -> bool {
        let Some(engine) = &self.engine else {
            return false;
        };
        let scheme_ok = ["http://", "https://", "ws://", "wss://"]
            .iter()
            .any(|s| url.len() >= s.len() && url[..s.len()].eq_ignore_ascii_case(s));
        if !scheme_ok || !self.on_for(page) {
            return false;
        }
        match Request::new(url, page, kind, method) {
            Ok(r) => engine.check_network_request(&r).should_block(),
            Err(_) => false,
        }
    }

    /// The script for the documents of the page at `url`: its hide rules and scriptlets, or None when there are
    /// none (or blocking is off for it).
    pub fn page_script(&self, url: &str) -> Option<String> {
        let engine = self.engine.as_ref()?;
        let lower = url.to_ascii_lowercase();
        if !(lower.starts_with("http://") || lower.starts_with("https://")) || !self.on_for(url) {
            return None;
        }
        let host = host_of(url)?;
        let res = engine.url_cosmetic_resources(url);
        let selectors: BTreeSet<&str> = res.hide_selectors.iter().map(String::as_str).collect();
        page_script(&host, &selectors, &res.injected_script, &self.mark)
    }
}

impl Blocker {
    /// The script that hides the generic rules' elements of the page at `url`, given the class names and ids its
    /// document holds; None when none applies (or blocking is off for it, or a `$generichide` rule says so).
    pub fn generic_hides(&self, url: &str, classes: &[String], ids: &[String]) -> Option<String> {
        let engine = self.engine.as_ref()?;
        let lower = url.to_ascii_lowercase();
        if !(lower.starts_with("http://") || lower.starts_with("https://")) || !self.on_for(url) {
            return None;
        }
        let host = host_of(url)?;
        let res = engine.url_cosmetic_resources(url);
        if res.generichide {
            return None;
        }
        let sel = engine.hidden_class_id_selectors(classes, ids, &res.exceptions);
        let sel: BTreeSet<&str> = sel.iter().map(String::as_str).collect();
        hide_script(&host, &sel)
    }
}

/// The script that hides `selectors` in a document of `host` (run once, after the document is parsed).
pub fn hide_script(host: &str, selectors: &BTreeSet<&str>) -> Option<String> {
    let rules = rules_of(selectors);
    if rules.is_empty() {
        return None;
    }
    Some(format!(
        "(function(){{ if (location.hostname.toLowerCase() !== {}) return;\n{HIDE_JS}hide({});\n}})();",
        js_string(host),
        js_array(&rules)
    ))
}

/// One CSS rule per selector; a selector with a brace is skipped (it could hold a rule of its own).
fn rules_of(selectors: &BTreeSet<&str>) -> Vec<String> {
    selectors
        .iter()
        .filter(|s| !s.contains(['{', '}']))
        .map(|s| format!("{s}{{display:none!important}}"))
        .collect()
}

/// `hide(rules)`: the rules go into a constructed style sheet one by one, each in its own try, so a bad selector
/// (an unclosed `[`, a quote, a comment) drops only its own rule. The sheet is adopted by the document, which a
/// page's Content Security Policy does not stop (an added `<style>` it would), and adopted again once the document
/// is parsed in case the page's own code replaced the document's list.
const HIDE_JS: &str = "var hide = function(rules){ try { var sh = new CSSStyleSheet(); \
for (var i = 0; i < rules.length; i++) { try { sh.insertRule(rules[i], sh.cssRules.length); } catch (e) {} } \
var add = function(){ var d = document, l = Array.from(d.adoptedStyleSheets || []); \
if (l.indexOf(sh) < 0) { l.push(sh); d.adoptedStyleSheets = l; } }; add(); \
if (document.readyState === 'loading') { document.addEventListener('DOMContentLoaded', add); } } catch (e) {} };\n";

/// A JavaScript string literal of `s` (JSON's, with `<` escaped so `</script>` cannot end a script).
fn js_string(s: &str) -> String {
    serde_json::to_string(s)
        .unwrap_or_else(|_| "\"\"".into())
        .replace('<', "\\u003c")
}

/// A JavaScript array literal of `items` (escaped as [`js_string`]).
fn js_array(items: &[String]) -> String {
    serde_json::to_string(items)
        .unwrap_or_else(|_| "[]".into())
        .replace('<', "\\u003c")
}

/// A name for the once-per-document mark that a page cannot know ahead: random for each run of the app.
fn new_mark() -> String {
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u64(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| u64::from(d.subsec_nanos())),
    );
    format!("__fb{:016x}", h.finish())
}

/// The script for a page of `host`: hides `selectors` and runs `scriptlets` (adblock-rust's injected script, made
/// from the lists' resources). It runs once per document of that host and does nothing elsewhere: the first run
/// marks the window with `mark` (a name the page cannot know ahead, so it cannot set it first to stop the script).
/// None when there is nothing to do.
pub fn page_script(
    host: &str,
    selectors: &BTreeSet<&str>,
    scriptlets: &str,
    mark: &str,
) -> Option<String> {
    if selectors.is_empty() && scriptlets.trim().is_empty() {
        return None;
    }
    let rules = rules_of(selectors);
    let mut js = String::new();
    js.push_str("(function(){\n");
    js.push_str(&format!(
        "if (location.hostname.toLowerCase() !== {}) return;\n",
        js_string(host)
    ));
    // Once per document: the ContentLoading pass and the document-created one share this mark.
    js.push_str(&format!(
        "var k = {}; if (Object.prototype.hasOwnProperty.call(window, k)) return;\n",
        js_string(mark)
    ));
    js.push_str(
        "try { Object.defineProperty(window, k, { value: true }); } catch (e) { return; }\n",
    );
    if !rules.is_empty() {
        js.push_str(HIDE_JS);
        js.push_str(&format!("hide({});\n", js_array(&rules)));
    }
    if !scriptlets.trim().is_empty() {
        js.push_str("try {\n");
        js.push_str(scriptlets);
        js.push_str("\n} catch (e) {}\n");
    }
    js.push_str("})();\n");
    Some(js)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &str = "\
! Title: fb fixture
||ads.example^
/fb-ad.js$third-party
@@||ads.example/allowed.js
example.com##.ad-box
127.0.0.1##.fb-ad-box
example.com#@#.not-an-ad
";

    fn blocker() -> Blocker {
        let mut b = Blocker::new(Switches::default());
        b.set_engine(compile([FIXTURE]), Vec::new(), Status::default());
        b
    }

    #[test]
    fn a_matching_rule_blocks_and_an_exception_lets_it_go() {
        let b = blocker();
        let page = "https://news.example.org/story";
        assert!(b.should_block("https://ads.example/banner.png", page, "image", "get"));
        assert!(b.should_block("https://cdn.ads.example/x.js", page, "script", "get"));
        assert!(!b.should_block("https://ads.example/allowed.js", page, "script", "get"));
        assert!(!b.should_block("https://news.example.org/app.js", page, "script", "get"));
        // Not an address the lists are about.
        assert!(!b.should_block("data:text/plain,ads.example", page, "other", "get"));
    }

    /// The e2e's own shape: the page at one loopback IP and a port, the ad at another.
    #[test]
    fn the_e2e_fixture_rule_blocks_an_ip_hosts_third_party_script() {
        let b = blocker();
        let page = "http://127.0.0.1:49152/ad-page?ad=127.0.0.2:49153";
        assert!(b.should_block("http://127.0.0.2:49153/fb-ad.js", page, "script", "get"));
        // The same file from the page's own host is first party: the rule says third party only.
        assert!(!b.should_block("http://127.0.0.1:49152/fb-ad.js", page, "script", "get"));
        let js = b.page_script(page).unwrap();
        assert!(js.contains(".fb-ad-box{display:none!important}"));
        assert!(js.contains("\"127.0.0.1\""));
    }

    #[test]
    fn nothing_is_blocked_without_an_engine_or_with_blocking_off() {
        let none = Blocker::new(Switches::default());
        assert!(!none.should_block(
            "https://ads.example/a.png",
            "https://a.org/",
            "image",
            "get"
        ));
        assert!(none.page_script("https://example.com/").is_none());
        let mut b = blocker();
        b.switches_mut().set_site("www.news.example.org", false);
        assert!(!b.should_block(
            "https://ads.example/a.png",
            "https://news.example.org/",
            "image",
            "get"
        ));
        assert!(b.should_block(
            "https://ads.example/a.png",
            "https://other.example.org/",
            "image",
            "get"
        ));
        b.switches_mut().set_site("news.example.org", true);
        assert!(b.should_block(
            "https://ads.example/a.png",
            "https://news.example.org/",
            "image",
            "get"
        ));
        b.switches_mut().on = false;
        assert!(!b.should_block(
            "https://ads.example/a.png",
            "https://other.example.org/",
            "image",
            "get"
        ));
        assert!(b.page_script("https://example.com/").is_none());
    }

    #[test]
    fn a_page_gets_its_sites_hide_rules_and_others_get_none() {
        let b = blocker();
        let js = b.page_script("https://example.com/news").unwrap();
        assert!(js.contains(".ad-box{display:none!important}"));
        assert!(js.contains("\"example.com\""));
        assert!(!js.contains(".not-an-ad"));
        assert!(b.page_script("https://elsewhere.org/").is_none());
        assert!(b.page_script("about:blank").is_none());
    }

    #[test]
    fn generic_rules_hide_by_the_pages_class_names_and_ids() {
        let mut b = Blocker::new(Switches::default());
        b.set_engine(
            compile(["##.ad-banner\n###top-ad\nquiet.example#@#.ad-banner\n@@||plain.example^$generichide"]),
            Vec::new(),
            Status::default(),
        );
        let classes = vec!["ad-banner".to_string(), "story".to_string()];
        let ids = vec!["top-ad".to_string()];
        let js = b
            .generic_hides("https://news.example/", &classes, &ids)
            .unwrap();
        assert!(js.contains(".ad-banner{display:none!important}"));
        assert!(js.contains("#top-ad{display:none!important}"));
        assert!(!js.contains("story"));
        // An exception for the site, a $generichide page, a page with none of them, blocking off: nothing.
        let quiet = b.generic_hides("https://quiet.example/", &classes, &[]);
        assert!(quiet.is_none_or(|j| !j.contains("ad-banner")));
        assert!(
            b.generic_hides("https://plain.example/", &classes, &ids)
                .is_none()
        );
        assert!(
            b.generic_hides("https://news.example/", &["story".into()], &[])
                .is_none()
        );
        b.switches_mut().on = false;
        assert!(
            b.generic_hides("https://news.example/", &classes, &ids)
                .is_none()
        );
    }

    #[test]
    fn the_script_cannot_be_ended_early_and_skips_odd_selectors() {
        let sel: BTreeSet<&str> =
            ["div</script><script>alert(1)", "a{}b", ".a[href=\"x", ".ok"].into();
        let js = page_script("x.example", &sel, "", "__fbmark").unwrap();
        assert!(!js.contains("</script>"));
        assert!(!js.contains("a{}b"));
        // Each rule is its own item, given to `insertRule` on its own: the unclosed one cannot take `.ok` with it.
        assert_eq!(
            rules_of(&sel),
            vec![
                ".a[href=\"x{display:none!important}".to_string(),
                ".ok{display:none!important}".into(),
                "div</script><script>alert(1){display:none!important}".into(),
            ]
        );
        assert!(js.contains("\".ok{display:none!important}\""));
        assert!(js.contains("insertRule(rules[i]"));
        assert!(!js.contains("createElement('style')"));
        assert!(page_script("x.example", &BTreeSet::new(), "  ", "__fbmark").is_none());
    }

    /// The e2e's fixture holds a hide rule with an unclosed `[` before the box's own: the lists keep it, so the
    /// e2e shows in a real page that it does not take the box's rule with it.
    #[test]
    fn a_hide_rule_with_an_unclosed_bracket_reaches_the_page_script() {
        let mut b = Blocker::default();
        b.set_engine(
            compile(["127.0.0.1##.fb-aa[href=\"x
127.0.0.1##.fb-ad-box
"]),
            Vec::new(),
            Status::default(),
        );
        let js = b.page_script("http://127.0.0.1:5/ad-page").unwrap();
        assert!(
            js.contains("\".fb-aa[href=\\\"x{display:none!important}\""),
            "{js}"
        );
        assert!(
            js.contains("\".fb-ad-box{display:none!important}\""),
            "{js}"
        );
    }

    #[test]
    fn the_once_per_document_mark_is_a_name_of_this_run() {
        let (a, b) = (Blocker::default(), Blocker::default());
        assert!(
            a.mark.starts_with("__fb") && a.mark.len() == 20,
            "{}",
            a.mark
        );
        assert_ne!(a.mark, b.mark);
        let mut a = a;
        a.set_engine(compile([FIXTURE]), Vec::new(), Status::default());
        let js = a.page_script("https://example.com/").unwrap();
        assert!(js.contains(&format!("var k = \"{}\"", a.mark)));
        assert!(!js.contains("__fbCosmetic"));
    }

    #[test]
    fn scriptlets_run_from_the_resources() {
        use adblock::resources::{MimeType, ResourceType};
        let mut b = Blocker::new(Switches::default());
        let body = "(function(){ document.documentElement.dataset.fbMark = 'yes'; })();";
        let res = Resource {
            name: "fb-mark.js".into(),
            aliases: vec![],
            kind: ResourceType::Template,
            content: base64_of(body),
            dependencies: vec![],
            permission: Default::default(),
        };
        let _ = MimeType::ApplicationJavascript;
        b.set_engine(
            compile(["example.com##+js(fb-mark)"]),
            vec![res],
            Status::default(),
        );
        let js = b.page_script("https://example.com/").unwrap();
        assert!(js.contains("fbMark"), "{js}");
    }

    fn base64_of(s: &str) -> String {
        const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let b = s.as_bytes();
        let mut out = String::new();
        for c in b.chunks(3) {
            let n = (u32::from(c[0]) << 16)
                | (u32::from(*c.get(1).unwrap_or(&0)) << 8)
                | u32::from(*c.get(2).unwrap_or(&0));
            for i in 0..4 {
                if i <= c.len() {
                    out.push(T[((n >> (18 - 6 * i)) & 63) as usize] as char);
                } else {
                    out.push('=');
                }
            }
        }
        out
    }
}
