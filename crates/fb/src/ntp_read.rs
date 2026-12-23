//! What the new tab's built-in widgets read for the person (look N3): pure functions with tests.
//!
//! - Shopping searches found in the history (`shop_searches`): only the search words and the shop, never a full address
//!   of a page; the app rebuilds a plain search address from them.
//! - The price of a product page (`find_price`): JSON-LD `Product` offers first, then the `og:` and `product:` meta
//!   tags, then a simple selector the person gave. Nothing is run: the page is only read as text.
//! - A news feed (`parse_feed`): RSS and Atom, a few fields, cleaned.
//! - `robots.txt` (`robots_allows`): the reader of a product page asks it first and keeps to it.
//!
//! Every text that leaves here is short, has no control characters and is cut to a fixed size: the page that gets it
//! is a sandbox of ours, but a page on the web wrote the text, so it is never trusted.

use serde_json::Value;

// ---------------------------------------------------------------------------------------------------- text kit

fn clean_text(s: &str, max: usize) -> String {
    let mut out = String::new();
    let mut last_space = true;
    for c in s.chars() {
        let c = if c.is_control() || c.is_whitespace() {
            ' '
        } else {
            c
        };
        if c == ' ' {
            if last_space {
                continue;
            }
            last_space = true;
        } else {
            last_space = false;
        }
        out.push(c);
        if out.chars().count() >= max {
            break;
        }
    }
    out.trim().to_string()
}

fn decode_entities(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        let tail = &rest[i..];
        if let Some(j) = tail.find(';').filter(|&j| j <= 10) {
            let name = &tail[1..j];
            let rep = match name {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                "nbsp" => Some(' '),
                _ => name.strip_prefix('#').and_then(|n| {
                    let v = match n.strip_prefix(['x', 'X']) {
                        Some(h) => u32::from_str_radix(h, 16).ok(),
                        None => n.parse::<u32>().ok(),
                    };
                    v.and_then(char::from_u32)
                }),
            };
            if let Some(c) = rep {
                out.push(c);
                rest = &tail[j + 1..];
                continue;
            }
        }
        out.push('&');
        rest = &tail[1..];
    }
    out.push_str(rest);
    out
}

fn strip_tags(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_tag = false;
    for c in s.chars() {
        match c {
            '<' => in_tag = true,
            '>' if in_tag => {
                in_tag = false;
                out.push(' ');
            }
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    out
}

fn find_ci(hay: &str, needle: &str, from: usize) -> Option<usize> {
    let h = hay.as_bytes();
    let n = needle.as_bytes();
    if n.is_empty() || h.len() < n.len() || from > h.len() - n.len() {
        return None;
    }
    (from..=h.len() - n.len()).find(|&i| h[i..i + n.len()].eq_ignore_ascii_case(n))
}

// ------------------------------------------------------------------------------------------- shopping searches

/// One shop search found in the history.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShopSearch {
    pub term: String,
    /// The shop's name as the widget shows it (`Amazon`, `Prisjakt`).
    pub shop: String,
    /// The host the search was made on (no `www.`).
    pub host: String,
    /// A plain search address rebuilt from the host and the words.
    pub open: String,
    /// The last visit (ms since the Unix epoch).
    pub at: i64,
}

/// Shops the reader knows: (host ends with, name, path that marks a search, query parameter).
const SHOPS: [(&str, &str, &str, &str); 22] = [
    ("amazon.com", "Amazon", "/s", "k"),
    ("amazon.de", "Amazon", "/s", "k"),
    ("amazon.co.uk", "Amazon", "/s", "k"),
    ("amazon.se", "Amazon", "/s", "k"),
    ("amazon.fr", "Amazon", "/s", "k"),
    ("prisjakt.no", "Prisjakt", "/search", "search"),
    ("prisjakt.nu", "Prisjakt", "/search", "search"),
    ("finn.no", "FINN", "/recommerce/forsale/search", "q"),
    ("komplett.no", "Komplett", "/search", "q"),
    ("elkjop.no", "Elkjop", "/search", "q"),
    ("proshop.no", "Proshop", "/search", "q"),
    ("power.no", "Power", "/search", "q"),
    ("kjell.com", "Kjell", "/search", "q"),
    ("netonnet.no", "NetOnNet", "/search", "query"),
    ("webhallen.com", "Webhallen", "/search", "q"),
    ("ebay.com", "eBay", "/sch", "_nkw"),
    ("aliexpress.com", "AliExpress", "/w", "SearchText"),
    ("camelcamelcamel.com", "CamelCamelCamel", "/search", "sq"),
    ("pricerunner.com", "PriceRunner", "/search", "q"),
    ("geizhals.eu", "Geizhals", "/", "fs"),
    (
        "idealo.de",
        "idealo",
        "/preisvergleich/MainSearchProductCategory.html",
        "q",
    ),
    ("google.com", "Google Shopping", "/search", "q"),
];

fn path_marks_search(path: &str, mark: &str) -> bool {
    let p = path.to_ascii_lowercase();
    let m = mark.to_ascii_lowercase();
    if m == "/" {
        return true;
    }
    p == m
        || p.starts_with(&format!("{m}/"))
        || p.starts_with(&format!("{m}.html"))
        || p.contains("/search")
        || p.contains("/sok")
}

/// The shop search an address is, or none. Google counts only when it is a shopping search (`tbm=shop`, `udm=28`).
pub fn shop_search_of(raw: &str, at: i64) -> Option<ShopSearch> {
    let u = url::Url::parse(raw).ok()?;
    if !matches!(u.scheme(), "http" | "https") {
        return None;
    }
    let host = u.host_str()?.to_ascii_lowercase();
    let host = host.strip_prefix("www.").unwrap_or(&host).to_string();
    let (_, name, mark, param) = SHOPS
        .iter()
        .find(|(h, ..)| host == *h || host.ends_with(&format!(".{h}")))?;
    if *name == "Google Shopping" {
        let shop = u
            .query_pairs()
            .any(|(k, v)| (k == "tbm" && v == "shop") || (k == "udm" && v == "28"));
        if !shop {
            return None;
        }
    }
    if !path_marks_search(u.path(), mark) {
        return None;
    }
    let term = u
        .query_pairs()
        .find(|(k, _)| k == param || (*name != "Amazon" && k == "q"))
        .map(|(_, v)| clean_text(&v, 80))?;
    if term.chars().count() < 2 {
        return None;
    }
    let mut open = url::Url::parse(&format!("https://{host}")).ok()?;
    open.set_path(if *mark == "/" { "/" } else { mark });
    open.query_pairs_mut().append_pair(param, &term);
    Some(ShopSearch {
        term,
        shop: (*name).to_string(),
        host,
        open: open.to_string(),
        at,
    })
}

/// The searches of a history list (newest first), one per shop and words, at most `max`, newest first.
pub fn shop_searches(rows: &[(String, i64)], max: usize) -> Vec<ShopSearch> {
    let mut out: Vec<ShopSearch> = Vec::new();
    for (url, at) in rows {
        let Some(s) = shop_search_of(url, *at) else {
            continue;
        };
        let key = (s.shop.clone(), s.term.to_lowercase());
        if out
            .iter()
            .any(|o| (o.shop.clone(), o.term.to_lowercase()) == key)
        {
            continue;
        }
        out.push(s);
    }
    out.sort_by_key(|s| std::cmp::Reverse(s.at));
    out.truncate(max);
    out
}

// ------------------------------------------------------------------------------------------------- robots.txt

/// One `User-agent` group of a robots file: its agent names and its (allow, path) rules.
type Group = (Vec<String>, Vec<(bool, String)>);

/// May `path` (with its query) be read by an agent called `agent`? Longest matching rule wins, `Allow` wins a tie;
/// a missing or empty file allows. Only `User-agent`, `Allow` and `Disallow` count, with `*` and `$`.
pub fn robots_allows(robots: &str, agent: &str, path: &str) -> bool {
    let agent = agent.to_ascii_lowercase();
    let mut groups: Vec<Group> = Vec::new();
    let mut last_was_agent = false;
    for line in robots.lines() {
        let line = line.split('#').next().unwrap_or("").trim();
        let Some((k, v)) = line.split_once(':') else {
            continue;
        };
        let (k, v) = (k.trim().to_ascii_lowercase(), v.trim());
        match k.as_str() {
            "user-agent" => {
                if !last_was_agent || groups.is_empty() {
                    groups.push((Vec::new(), Vec::new()));
                }
                if let Some(g) = groups.last_mut() {
                    g.0.push(v.to_ascii_lowercase());
                }
                last_was_agent = true;
            }
            "allow" | "disallow" => {
                last_was_agent = false;
                if let Some(g) = groups.last_mut()
                    && !v.is_empty()
                {
                    g.1.push((k == "allow", v.to_string()));
                } else if k == "disallow" {
                    // an empty Disallow allows everything: nothing to record
                }
            }
            _ => {
                last_was_agent = false;
            }
        }
    }
    let named: Vec<&Group> = groups
        .iter()
        .filter(|g| g.0.iter().any(|a| a != "*" && agent.contains(a.as_str())))
        .collect();
    let chosen: Vec<&Group> = if named.is_empty() {
        groups
            .iter()
            .filter(|g| g.0.iter().any(|a| a == "*"))
            .collect()
    } else {
        named
    };
    let mut best: Option<(usize, bool)> = None;
    for g in chosen {
        for (allow, rule) in &g.1 {
            if rule_matches(rule, path) {
                let len = rule.len();
                match best {
                    Some((l, a)) if l > len || (l == len && a) => {}
                    _ => best = Some((len, *allow)),
                }
            }
        }
    }
    best.is_none_or(|(_, a)| a)
}

fn rule_matches(rule: &str, path: &str) -> bool {
    let (rule, end) = match rule.strip_suffix('$') {
        Some(r) => (r, true),
        None => (rule, false),
    };
    let parts: Vec<&str> = rule.split('*').collect();
    let mut pos = 0usize;
    for (i, part) in parts.iter().enumerate() {
        if i == 0 {
            if !path.starts_with(part) {
                return false;
            }
            pos = part.len();
        } else {
            match path[pos..].find(part) {
                Some(j) => pos += j + part.len(),
                None => return false,
            }
        }
    }
    !end || pos == path.len() || parts.last().is_some_and(|l| l.is_empty())
}

// ----------------------------------------------------------------------------------------------- price reader

/// The price of a product page and where it was found.
#[derive(Clone, Debug, PartialEq)]
pub struct Price {
    pub amount: f64,
    pub currency: String,
    pub title: String,
    /// `json-ld`, `meta` or `selector`.
    pub source: &'static str,
}

/// A number as shops write it: `1 299,00`, `1,299.00`, `1.299,00`, `1299`, `kr 1 299,-`. None when no digits.
pub fn parse_amount(s: &str) -> Option<f64> {
    let mut digits = String::new();
    let mut started = false;
    for c in s.chars() {
        if c.is_ascii_digit() {
            started = true;
            digits.push(c);
        } else if started && matches!(c, '.' | ',' | ' ' | '\u{a0}' | '\u{202f}' | '\'') {
            digits.push(
                if c == ' ' || c == '\u{a0}' || c == '\u{202f}' || c == '\'' {
                    '_'
                } else {
                    c
                },
            );
        } else if started {
            break;
        }
    }
    let digits = digits.trim_end_matches(['.', ',', '_']).to_string();
    if digits.is_empty() {
        return None;
    }
    // groups separated by space are thousands: join them when each later group has three digits
    let compact: String = digits.replace('_', "");
    let last_dot = compact.rfind('.');
    let last_comma = compact.rfind(',');
    let normal = match (last_dot, last_comma) {
        (Some(d), Some(c)) => {
            let (dec, thou) = if d > c { ('.', ',') } else { (',', '.') };
            compact.replace(thou, "").replace(dec, ".")
        }
        (Some(i), None) | (None, Some(i)) => {
            let sep = compact.as_bytes()[i] as char;
            let after = compact.len() - i - 1;
            let count = compact.matches(sep).count();
            if count > 1 || after == 3 {
                compact.replace(sep, "")
            } else {
                compact.replace(sep, ".")
            }
        }
        (None, None) => compact,
    };
    let v: f64 = normal.parse().ok()?;
    (v.is_finite() && v > 0.0 && v < 1.0e9).then_some(v)
}

fn currency_in(s: &str) -> String {
    let up = s.to_ascii_uppercase();
    for c in [
        "NOK", "SEK", "DKK", "EUR", "USD", "GBP", "CHF", "PLN", "CZK", "JPY",
    ] {
        if up.contains(c) {
            return c.to_string();
        }
    }
    if s.contains('€') {
        "EUR".into()
    } else if s.contains('£') {
        "GBP".into()
    } else if s.contains('$') {
        "USD".into()
    } else if up.contains("KR") {
        "NOK".into()
    } else {
        String::new()
    }
}

fn currency_code(s: &str) -> String {
    let c: String = s
        .trim()
        .chars()
        .filter(char::is_ascii_alphabetic)
        .take(3)
        .collect::<String>()
        .to_ascii_uppercase();
    if c.len() == 3 { c } else { String::new() }
}

/// One start tag of the page.
#[derive(Debug)]
struct Tag {
    name: String,
    attrs: Vec<(String, String)>,
    /// Where the tag ends (just after `>`).
    end: usize,
}

impl Tag {
    fn attr(&self, k: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(n, _)| n == k)
            .map(|(_, v)| v.as_str())
    }
}

/// The start tags of an HTML text, leaving out comments and the insides of `script` and `style`.
fn start_tags(html: &str) -> Vec<Tag> {
    let b = html.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] != b'<' {
            i += 1;
            continue;
        }
        if html[i..].starts_with("<!--") {
            i = html[i..].find("-->").map_or(b.len(), |j| i + j + 3);
            continue;
        }
        let mut j = i + 1;
        if j >= b.len() || !(b[j].is_ascii_alphabetic()) {
            i += 1;
            continue;
        }
        let ns = j;
        while j < b.len() && (b[j].is_ascii_alphanumeric() || b[j] == b'-' || b[j] == b':') {
            j += 1;
        }
        let name = html[ns..j].to_ascii_lowercase();
        let mut attrs = Vec::new();
        loop {
            while j < b.len() && (b[j].is_ascii_whitespace() || b[j] == b'/') {
                j += 1;
            }
            if j >= b.len() {
                break;
            }
            if b[j] == b'>' {
                j += 1;
                break;
            }
            let ks = j;
            while j < b.len()
                && !b[j].is_ascii_whitespace()
                && b[j] != b'='
                && b[j] != b'>'
                && b[j] != b'/'
            {
                j += 1;
            }
            let key = html[ks..j].to_ascii_lowercase();
            while j < b.len() && b[j].is_ascii_whitespace() {
                j += 1;
            }
            let mut val = String::new();
            if j < b.len() && b[j] == b'=' {
                j += 1;
                while j < b.len() && b[j].is_ascii_whitespace() {
                    j += 1;
                }
                if j < b.len() && (b[j] == b'"' || b[j] == b'\'') {
                    let q = b[j];
                    let vs = j + 1;
                    let ve = b[vs..]
                        .iter()
                        .position(|&c| c == q)
                        .map_or(b.len(), |p| vs + p);
                    val = html[vs..ve].to_string();
                    j = (ve + 1).min(b.len());
                } else {
                    let vs = j;
                    while j < b.len() && !b[j].is_ascii_whitespace() && b[j] != b'>' {
                        j += 1;
                    }
                    val = html[vs..j].to_string();
                }
            }
            if !key.is_empty() && attrs.len() < 40 {
                attrs.push((key, decode_entities(&val)));
            }
        }
        let raw_text = matches!(name.as_str(), "script" | "style");
        let end = j;
        out.push(Tag {
            name: name.clone(),
            attrs,
            end,
        });
        if out.len() > 20_000 {
            break;
        }
        i = end;
        if raw_text {
            let close = format!("</{name}");
            i = find_ci(html, &close, end).unwrap_or(b.len());
        }
    }
    out
}

fn collect_products(v: &Value, out: &mut Vec<Value>, depth: usize) {
    if depth > 8 || out.len() > 8 {
        return;
    }
    match v {
        Value::Array(a) => a
            .iter()
            .take(60)
            .for_each(|x| collect_products(x, out, depth + 1)),
        Value::Object(o) => {
            let is_product = match o.get("@type") {
                Some(Value::String(t)) => t.ends_with("Product") || t == "ProductGroup",
                Some(Value::Array(a)) => a
                    .iter()
                    .any(|t| t.as_str().is_some_and(|t| t.ends_with("Product"))),
                _ => false,
            };
            if is_product {
                out.push(v.clone());
            }
            for (k, x) in o.iter().take(60) {
                if k == "@graph" || k == "mainEntity" || k == "itemListElement" || k == "item" {
                    collect_products(x, out, depth + 1);
                }
            }
        }
        _ => {}
    }
}

fn number_of(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64().filter(|x| *x > 0.0),
        Value::String(s) => parse_amount(s),
        _ => None,
    }
}

fn offer_price(offers: &Value, depth: usize) -> Option<(f64, String)> {
    if depth > 4 {
        return None;
    }
    match offers {
        Value::Array(a) => a.iter().take(20).find_map(|o| offer_price(o, depth + 1)),
        Value::Object(o) => {
            let cur = o
                .get("priceCurrency")
                .and_then(Value::as_str)
                .map(currency_code)
                .unwrap_or_default();
            let direct = o
                .get("price")
                .and_then(number_of)
                .or_else(|| o.get("lowPrice").and_then(number_of));
            if let Some(p) = direct {
                return Some((p, cur));
            }
            if let Some(ps) = o.get("priceSpecification")
                && let Some((p, c)) = offer_price(ps, depth + 1)
            {
                return Some((p, if c.is_empty() { cur } else { c }));
            }
            o.get("offers").and_then(|x| offer_price(x, depth + 1))
        }
        _ => None,
    }
}

fn from_json_ld(html: &str, tags: &[Tag]) -> Option<Price> {
    for t in tags {
        if t.name != "script"
            || !t
                .attr("type")
                .is_some_and(|ty| ty.to_ascii_lowercase().contains("ld+json"))
        {
            continue;
        }
        let close = find_ci(html, "</script", t.end)?;
        let body = &html[t.end..close];
        if body.len() > 400_000 {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(body.trim()) else {
            continue;
        };
        let mut products = Vec::new();
        collect_products(&v, &mut products, 0);
        for p in products {
            if let Some(offers) = p.get("offers")
                && let Some((amount, currency)) = offer_price(offers, 0)
            {
                let title = p
                    .get("name")
                    .and_then(Value::as_str)
                    .map(|s| clean_text(&decode_entities(s), 140))
                    .unwrap_or_default();
                return Some(Price {
                    amount,
                    currency,
                    title,
                    source: "json-ld",
                });
            }
        }
    }
    None
}

fn meta_value<'a>(tags: &'a [Tag], names: &[&str]) -> Option<&'a str> {
    tags.iter().find_map(|t| {
        if t.name != "meta" {
            return None;
        }
        let key = t
            .attr("property")
            .or_else(|| t.attr("name"))
            .or_else(|| t.attr("itemprop"))?
            .to_ascii_lowercase();
        if names.iter().any(|n| *n == key) {
            t.attr("content")
        } else {
            None
        }
    })
}

fn page_title(html: &str, tags: &[Tag]) -> String {
    if let Some(t) = meta_value(tags, &["og:title", "twitter:title"]) {
        return clean_text(t, 140);
    }
    if let Some(i) = find_ci(html, "<title", 0)
        && let Some(s) = html[i..].find('>')
        && let Some(e) = find_ci(html, "</title", i + s)
    {
        return clean_text(&decode_entities(&html[i + s + 1..e]), 140);
    }
    String::new()
}

fn from_meta(html: &str, tags: &[Tag]) -> Option<Price> {
    let amount = meta_value(
        tags,
        &[
            "product:price:amount",
            "og:price:amount",
            "product:sale_price:amount",
            "price",
            "twitter:data1",
        ],
    )
    .and_then(parse_amount)?;
    let cur = meta_value(
        tags,
        &[
            "product:price:currency",
            "og:price:currency",
            "product:sale_price:currency",
            "pricecurrency",
        ],
    )
    .map(currency_code)
    .unwrap_or_default();
    Some(Price {
        amount,
        currency: cur,
        title: page_title(html, tags),
        source: "meta",
    })
}

/// A simple selector: an optional tag, then `#id`, `.class` and `[attr]` or `[attr=value]` parts, joined with no
/// space. Descendant and other combinators are not supported (the editor says so).
#[derive(Debug, Default, PartialEq)]
pub struct Selector {
    tag: Option<String>,
    id: Option<String>,
    classes: Vec<String>,
    attrs: Vec<(String, Option<String>)>,
}

pub fn parse_selector(s: &str) -> Option<Selector> {
    let s = s.trim();
    if s.is_empty()
        || s.len() > 120
        || s.chars()
            .any(|c| c.is_control() || c == ' ' || c == '>' || c == '+' || c == '~' || c == ',')
    {
        return None;
    }
    let b: Vec<char> = s.chars().collect();
    let mut sel = Selector::default();
    let mut i = 0;
    let ident = |i: &mut usize| -> String {
        let st = *i;
        while *i < b.len() && (b[*i].is_alphanumeric() || b[*i] == '-' || b[*i] == '_') {
            *i += 1;
        }
        b[st..*i].iter().collect()
    };
    if i < b.len() && (b[i].is_alphabetic() || b[i] == '*') {
        if b[i] == '*' {
            i += 1;
        } else {
            sel.tag = Some(ident(&mut i).to_ascii_lowercase());
        }
    }
    while i < b.len() {
        match b[i] {
            '#' => {
                i += 1;
                let id = ident(&mut i);
                if id.is_empty() {
                    return None;
                }
                sel.id = Some(id);
            }
            '.' => {
                i += 1;
                let c = ident(&mut i);
                if c.is_empty() {
                    return None;
                }
                sel.classes.push(c);
            }
            '[' => {
                i += 1;
                let name = ident(&mut i).to_ascii_lowercase();
                if name.is_empty() {
                    return None;
                }
                let mut val = None;
                if i < b.len() && b[i] == '=' {
                    i += 1;
                    let q = if i < b.len() && (b[i] == '"' || b[i] == '\'') {
                        let q = b[i];
                        i += 1;
                        Some(q)
                    } else {
                        None
                    };
                    let st = i;
                    while i < b.len() && Some(b[i]) != q && (q.is_some() || b[i] != ']') {
                        i += 1;
                    }
                    val = Some(b[st..i].iter().collect::<String>());
                    if q.is_some() {
                        i += 1;
                    }
                }
                if i >= b.len() || b[i] != ']' {
                    return None;
                }
                i += 1;
                sel.attrs.push((name, val));
            }
            _ => return None,
        }
    }
    (sel.tag.is_some() || sel.id.is_some() || !sel.classes.is_empty() || !sel.attrs.is_empty())
        .then_some(sel)
}

impl Selector {
    fn matches(&self, t: &Tag) -> bool {
        if self.tag.as_ref().is_some_and(|n| *n != t.name) {
            return false;
        }
        if self
            .id
            .as_ref()
            .is_some_and(|i| t.attr("id") != Some(i.as_str()))
        {
            return false;
        }
        if !self.classes.iter().all(|c| {
            t.attr("class")
                .is_some_and(|v| v.split_whitespace().any(|x| x == c))
        }) {
            return false;
        }
        self.attrs.iter().all(|(k, v)| match (t.attr(k), v) {
            (Some(_), None) => true,
            (Some(a), Some(v)) => a == v,
            _ => false,
        })
    }
}

const VOID: [&str; 14] = [
    "meta", "link", "img", "br", "hr", "input", "area", "base", "col", "embed", "source", "track",
    "wbr", "param",
];

fn from_selector(html: &str, tags: &[Tag], sel: &Selector) -> Option<Price> {
    for t in tags.iter().filter(|t| sel.matches(t)).take(20) {
        let text = if let Some(c) = t.attr("content") {
            c.to_string()
        } else if VOID.contains(&t.name.as_str()) {
            continue;
        } else {
            // the text up to the matching end tag (same name, nested ones counted)
            let open = format!("<{}", t.name);
            let close = format!("</{}", t.name);
            let mut depth = 1;
            let mut pos = t.end;
            let mut end = html.floor_char_boundary(t.end + 4000);
            while depth > 0 {
                let n = find_ci(html, &open, pos);
                let c = find_ci(html, &close, pos);
                match (n, c) {
                    (Some(n), Some(c)) if n < c => {
                        depth += 1;
                        pos = n + open.len();
                    }
                    (_, Some(c)) => {
                        depth -= 1;
                        pos = c + close.len();
                        if depth == 0 {
                            end = c;
                        }
                    }
                    _ => break,
                }
                if pos > t.end + 4000 {
                    break;
                }
            }
            decode_entities(&strip_tags(&html[t.end..end.max(t.end)]))
        };
        if let Some(amount) = parse_amount(&text) {
            return Some(Price {
                amount,
                currency: currency_in(&text),
                title: page_title(html, tags),
                source: "selector",
            });
        }
    }
    None
}

/// The price of a page: the person's selector first (when given: they chose it because the rest is wrong), then
/// JSON-LD, then the meta tags.
pub fn find_price(html: &str, selector: Option<&str>) -> Option<Price> {
    let tags = start_tags(html);
    if let Some(s) = selector.filter(|s| !s.trim().is_empty()) {
        let sel = parse_selector(s)?;
        return from_selector(html, &tags, &sel);
    }
    from_json_ld(html, &tags).or_else(|| from_meta(html, &tags))
}

// ----------------------------------------------------------------------------------------------------- feeds

/// One item of a feed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FeedItem {
    pub title: String,
    pub link: String,
    pub date: String,
}

fn inner<'a>(block: &'a str, tag: &str) -> Option<&'a str> {
    let open = format!("<{tag}");
    let mut from = 0;
    loop {
        let i = find_ci(block, &open, from)?;
        let after = block
            .as_bytes()
            .get(i + open.len())
            .copied()
            .unwrap_or(b'>');
        if !(after == b'>' || after == b' ' || after == b'/' || after.is_ascii_whitespace()) {
            from = i + open.len();
            continue;
        }
        let gt = block[i..].find('>')? + i;
        if block.as_bytes()[gt - 1] == b'/' {
            return Some("");
        }
        let close = format!("</{tag}");
        let e = find_ci(block, &close, gt)?;
        return Some(&block[gt + 1..e]);
    }
}

fn text_of_node(raw: &str, max: usize) -> String {
    let t = raw.trim();
    let t = t
        .strip_prefix("<![CDATA[")
        .and_then(|x| x.strip_suffix("]]>"))
        .map_or_else(|| decode_entities(t), str::to_string);
    clean_text(&decode_entities(&strip_tags(&t)), max)
}

fn feed_link(block: &str) -> String {
    // Atom: <link href="..." rel="alternate"/>
    let mut from = 0;
    while let Some(i) = find_ci(block, "<link", from) {
        let Some(gt) = block[i..].find('>') else {
            break;
        };
        let tag = &block[i..i + gt + 1];
        from = i + gt + 1;
        let rel_ok = find_ci(tag, "rel=", 0).is_none_or(|_| {
            find_ci(tag, "alternate", 0).is_some() && find_ci(tag, "rel=\"enclosure", 0).is_none()
        });
        if let Some(h) = find_ci(tag, "href=", 0) {
            let rest = &tag[h + 5..];
            let q = rest.chars().next();
            if let Some(q @ ('"' | '\'')) = q
                && let Some(e) = rest[1..].find(q)
                && rel_ok
            {
                return decode_entities(&rest[1..1 + e]);
            }
        }
    }
    inner(block, "link")
        .map(|l| text_of_node(l, 2000))
        .unwrap_or_default()
}

/// The title of the feed and its items (RSS `item` or Atom `entry`), at most `max`.
pub fn parse_feed(xml: &str, max: usize) -> (String, Vec<FeedItem>) {
    let (item_tag, date_tags): (&str, [&str; 3]) =
        if find_ci(xml, "<entry", 0).is_some() && find_ci(xml, "<item", 0).is_none() {
            ("entry", ["updated", "published", "dc:date"])
        } else {
            ("item", ["pubDate", "dc:date", "updated"])
        };
    let first = find_ci(xml, &format!("<{item_tag}"), 0).unwrap_or(xml.len());
    let title = inner(&xml[..first], "title")
        .map(|t| text_of_node(t, 80))
        .unwrap_or_default();
    let mut items = Vec::new();
    let mut from = first;
    let open = format!("<{item_tag}");
    let close = format!("</{item_tag}");
    while items.len() < max {
        let Some(i) = find_ci(xml, &open, from) else {
            break;
        };
        let Some(e) = find_ci(xml, &close, i) else {
            break;
        };
        let block = &xml[i..e];
        from = e + close.len();
        let t = inner(block, "title")
            .map(|t| text_of_node(t, 200))
            .unwrap_or_default();
        let link = feed_link(block);
        if t.is_empty()
            || !(link.starts_with("https://") || link.starts_with("http://"))
            || link.len() > 2000
            || link.chars().any(|c| c.is_control() || c.is_whitespace())
        {
            continue;
        }
        let date = date_tags
            .iter()
            .find_map(|d| inner(block, d))
            .map(|d| text_of_node(d, 40))
            .unwrap_or_default();
        items.push(FeedItem {
            title: t,
            link,
            date,
        });
    }
    (title, items)
}

// ------------------------------------------------------------------------------------------- the price rhythm

/// A product page is read at most once in this many seconds (a person asking for it by hand: [`FORCE_SECS`]).
pub const PRICE_EVERY_SECS: i64 = 6 * 3600;
pub const FORCE_SECS: i64 = 30 * 60;
/// After a shop answers 403 or 429 it is left alone for this long.
pub const BLOCK_SECS: i64 = 24 * 3600;
const GATE_KEYS: usize = 300;

/// When each product address was last read, and which shops told us to stop. Saved, so a restart does not reset
/// the six hours.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PriceGate {
    map: std::collections::BTreeMap<String, i64>,
}

/// Why a read has to wait, and for how long.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wait {
    pub secs: i64,
    pub blocked: bool,
}

impl PriceGate {
    pub fn from_json(v: &Value, now: i64) -> Self {
        let mut map = std::collections::BTreeMap::new();
        if let Some(o) = v.get("at").and_then(Value::as_object) {
            for (k, t) in o.iter().take(GATE_KEYS) {
                let Some(t) = t.as_i64().filter(|t| (0..=now + 86_400).contains(t)) else {
                    continue;
                };
                if k.len() <= 2100 && !k.chars().any(char::is_control) {
                    map.insert(k.clone(), t);
                }
            }
        }
        Self { map }
    }

    pub fn to_json(&self) -> Value {
        let mut o = serde_json::Map::new();
        for (k, t) in &self.map {
            o.insert(k.clone(), Value::from(*t));
        }
        serde_json::json!({ "v": 1, "at": o })
    }

    /// May this address be read now? `host` is the shop's host name.
    pub fn check(&self, url: &str, host: &str, force: bool, now: i64) -> Result<(), Wait> {
        if let Some(&t) = self.map.get(&format!("block:{host}"))
            && now - t < BLOCK_SECS
        {
            return Err(Wait {
                secs: BLOCK_SECS - (now - t),
                blocked: true,
            });
        }
        if let Some(&t) = self.map.get(url) {
            let gap = if force { FORCE_SECS } else { PRICE_EVERY_SECS };
            if now - t < gap {
                return Err(Wait {
                    secs: gap - (now - t),
                    blocked: false,
                });
            }
        }
        Ok(())
    }

    pub fn done(&mut self, url: &str, now: i64) {
        self.put(url.to_string(), now);
    }

    pub fn blocked(&mut self, host: &str, now: i64) {
        self.put(format!("block:{host}"), now);
    }

    fn put(&mut self, k: String, now: i64) {
        self.map.insert(k, now);
        while self.map.len() > GATE_KEYS {
            let oldest = self
                .map
                .iter()
                .min_by_key(|(_, t)| **t)
                .map(|(k, _)| k.clone());
            match oldest {
                Some(k) => self.map.remove(&k),
                None => break,
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn amounts_read_the_way_shops_write_them() {
        assert_eq!(parse_amount("1 299,00"), Some(1299.0));
        assert_eq!(parse_amount("1,299.00"), Some(1299.0));
        assert_eq!(parse_amount("1.299,50 kr"), Some(1299.5));
        assert_eq!(parse_amount("kr 2\u{a0}490,-"), Some(2490.0));
        assert_eq!(parse_amount("49.99"), Some(49.99));
        assert_eq!(parse_amount("49,99"), Some(49.99));
        assert_eq!(parse_amount("12.000"), Some(12000.0));
        assert_eq!(parse_amount("free"), None);
        assert_eq!(parse_amount("0"), None);
        assert_eq!(parse_amount(""), None);
    }

    #[test]
    fn json_ld_offers_come_first() {
        let html = r#"<html><head><title>Shop</title>
        <meta property="og:price:amount" content="999">
        <script type="application/ld+json">{"@context":"https://schema.org","@graph":[{"@type":"BreadcrumbList"},
        {"@type":"Product","name":"Fine &amp; Fast Mouse","offers":{"@type":"Offer","price":"1 299,00","priceCurrency":"nok"}}]}</script>
        </head></html>"#;
        let p = find_price(html, None).unwrap();
        assert_eq!(p.amount, 1299.0);
        assert_eq!(p.currency, "NOK");
        assert_eq!(p.title, "Fine & Fast Mouse");
        assert_eq!(p.source, "json-ld");
    }

    #[test]
    fn an_aggregate_offer_and_an_offer_list_work() {
        let a = r#"<script type="application/ld+json">{"@type":["Product","Thing"],"name":"X","offers":{"@type":"AggregateOffer","lowPrice":19.5,"priceCurrency":"EUR"}}</script>"#;
        assert_eq!(find_price(a, None).unwrap().amount, 19.5);
        let b = r#"<script type="application/ld+json">[{"@type":"Product","name":"Y","offers":[{"@type":"Offer","priceSpecification":{"price":"5.00","priceCurrency":"USD"}}]}]</script>"#;
        let p = find_price(b, None).unwrap();
        assert_eq!((p.amount, p.currency.as_str()), (5.0, "USD"));
    }

    #[test]
    fn meta_tags_are_the_second_choice() {
        let html = r#"<head><title>Old</title><meta property="og:title" content="A Thing"><meta property="product:price:amount" content="249.90"><meta property="product:price:currency" content="NOK"></head>"#;
        let p = find_price(html, None).unwrap();
        assert_eq!(
            (p.amount, p.currency.as_str(), p.source),
            (249.9, "NOK", "meta")
        );
        assert_eq!(p.title, "A Thing");
    }

    #[test]
    fn a_selector_reads_text_or_an_attribute() {
        let html = r#"<div><span class="price big" id="p1">Nå <b>1&nbsp;499,-</b> kr</span><meta itemprop="price" content="12.5"></div><script>var x = '<span class="price">9</span>'</script>"#;
        let p = find_price(html, Some("span.price")).unwrap();
        assert_eq!((p.amount, p.source), (1499.0, "selector"));
        assert_eq!(p.currency, "NOK");
        assert_eq!(
            find_price(html, Some("[itemprop=price]")).unwrap().amount,
            12.5
        );
        assert_eq!(find_price(html, Some("#p1")).unwrap().amount, 1499.0);
        assert!(find_price(html, Some("div p")).is_none());
        assert!(find_price(html, Some(".missing")).is_none());
    }

    /// Audit 2026-12-23: the cut 4000 bytes on fell inside a letter of more than one byte, which ended the thread.
    #[test]
    fn a_long_unclosed_element_with_other_letters_is_cut_between_letters() {
        for pad in 0..3 {
            let html = format!("<p class=\"x\">{}{}", "a".repeat(pad), "å€".repeat(3000));
            assert!(find_price(&html, Some("p.x")).is_none());
        }
    }

    #[test]
    fn selector_syntax_is_small_and_closed() {
        assert!(parse_selector("span.price").is_some());
        assert!(parse_selector("[data-price=\"1\"]").is_some());
        assert!(parse_selector("a b").is_none());
        assert!(parse_selector("a > b").is_none());
        assert!(parse_selector("").is_none());
        assert!(parse_selector(&"a".repeat(200)).is_none());
    }

    #[test]
    fn a_page_with_no_price_gives_none() {
        assert!(find_price("<html><body>hello</body></html>", None).is_none());
        assert!(find_price("", None).is_none());
        assert!(find_price("<script type=\"application/ld+json\">{broken", None).is_none());
    }

    #[test]
    fn robots_rules_follow_the_longest_match() {
        let r = "User-agent: *\nDisallow: /search\nDisallow: /account/\nAllow: /search/ok\n\nUser-agent: BadBot\nDisallow: /\n";
        assert!(robots_allows(r, "FlareBrowser", "/p/123"));
        assert!(!robots_allows(r, "FlareBrowser", "/search?q=1"));
        assert!(robots_allows(r, "FlareBrowser", "/search/ok"));
        assert!(!robots_allows(r, "FlareBrowser", "/account/x"));
        assert!(!robots_allows(r, "badbot", "/anything"));
        assert!(robots_allows("", "FlareBrowser", "/x"));
        assert!(robots_allows(
            "User-agent: *\nDisallow:\n",
            "FlareBrowser",
            "/x"
        ));
        let w = "User-agent: *\nDisallow: /*?sort=\nDisallow: /*.pdf$\n";
        assert!(!robots_allows(w, "FlareBrowser", "/a?sort=1"));
        assert!(!robots_allows(w, "FlareBrowser", "/a/b.pdf"));
        assert!(robots_allows(w, "FlareBrowser", "/a/b.pdf.html"));
        // a named group beats the star group
        let n = "User-agent: *\nDisallow: /\n\nUser-agent: FlareBrowser\nAllow: /\n";
        assert!(robots_allows(n, "FlareBrowser/1.0", "/x"));
    }

    #[test]
    fn shop_searches_give_the_words_and_the_shop_only() {
        let s = shop_search_of("https://www.amazon.de/s?k=usb+c+cable&crid=XYZ&ref=nb", 5).unwrap();
        assert_eq!(
            (s.term.as_str(), s.shop.as_str(), s.host.as_str()),
            ("usb c cable", "Amazon", "amazon.de")
        );
        assert_eq!(s.open, "https://amazon.de/s?k=usb+c+cable");
        let p = shop_search_of("https://www.prisjakt.no/search?search=rtx%204070", 1).unwrap();
        assert_eq!((p.term.as_str(), p.shop.as_str()), ("rtx 4070", "Prisjakt"));
        let f = shop_search_of(
            "https://www.finn.no/bap/forsale/search.html?q=sofa&sort=x",
            1,
        )
        .unwrap();
        assert_eq!(f.open, "https://finn.no/recommerce/forsale/search?q=sofa");
        let k = shop_search_of("https://www.komplett.no/search?q=monitor", 1).unwrap();
        assert_eq!(k.shop, "Komplett");
        // not searches
        assert!(shop_search_of("https://www.amazon.de/dp/B000123?k=abc", 1).is_none());
        assert!(shop_search_of("https://example.com/search?q=hello", 1).is_none());
        assert!(shop_search_of("https://www.google.com/search?q=hello", 1).is_none());
        assert!(shop_search_of("https://www.google.com/search?q=hello&tbm=shop", 1).is_some());
        assert!(shop_search_of("https://www.amazon.de/s?k=", 1).is_none());
        assert!(shop_search_of("file:///c:/x", 1).is_none());
        assert!(shop_search_of("https://evilamazon.com/s?k=abc", 1).is_none());
    }

    #[test]
    fn searches_are_listed_once_newest_first() {
        let rows = vec![
            ("https://www.amazon.de/s?k=Cable".to_string(), 30),
            ("https://www.amazon.de/s?k=cable&ref=x".to_string(), 10),
            (
                "https://www.prisjakt.no/search?search=cable".to_string(),
                20,
            ),
            ("https://example.com/".to_string(), 40),
        ];
        let l = shop_searches(&rows, 10);
        assert_eq!(l.len(), 2);
        assert_eq!(l[0].shop, "Amazon");
        assert_eq!(l[1].shop, "Prisjakt");
        assert_eq!(shop_searches(&rows, 1).len(), 1);
    }

    #[test]
    fn a_product_is_read_once_in_six_hours_and_a_blocking_shop_for_a_day() {
        let mut g = PriceGate::default();
        let (u, h) = ("https://shop.example/p/1", "shop.example");
        assert!(g.check(u, h, false, 1000).is_ok());
        g.done(u, 1000);
        assert_eq!(
            g.check(u, h, false, 1000 + 3600).unwrap_err().secs,
            PRICE_EVERY_SECS - 3600
        );
        assert!(g.check(u, h, false, 1000 + PRICE_EVERY_SECS).is_ok());
        // by hand: half an hour is enough
        assert!(g.check(u, h, true, 1000 + 600).is_err());
        assert!(g.check(u, h, true, 1000 + FORCE_SECS).is_ok());
        g.blocked(h, 5000);
        let w = g
            .check("https://shop.example/p/2", h, true, 6000)
            .unwrap_err();
        assert!(w.blocked && w.secs == BLOCK_SECS - 1000);
        assert!(
            g.check("https://shop.example/p/2", h, false, 5000 + BLOCK_SECS)
                .is_ok()
        );
        // it survives a save, and a damaged file gives an empty gate
        let back = PriceGate::from_json(&g.to_json(), 10_000);
        assert_eq!(back, g);
        assert_eq!(
            PriceGate::from_json(
                &serde_json::json!({"at": {"x": "no", "y": -5, "z": 99999999999i64}}),
                10
            ),
            PriceGate::default()
        );
        assert_eq!(
            PriceGate::from_json(&serde_json::json!(5), 10),
            PriceGate::default()
        );
    }

    #[test]
    fn rss_and_atom_are_read_and_cleaned() {
        let rss = r#"<?xml version="1.0"?><rss><channel><title>News &amp; Co</title>
        <item><title><![CDATA[A <b>big</b> story]]></title><link>https://example.com/a</link><pubDate>Mon, 14 Dec 2026 10:00:00 GMT</pubDate></item>
        <item><title>No link</title></item>
        <item><title>Bad link</title><link>javascript:alert(1)</link></item>
        <item><title>Second &#8211; one</title><link>https://example.com/b</link></item></channel></rss>"#;
        let (t, items) = parse_feed(rss, 10);
        assert_eq!(t, "News & Co");
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].title, "A big story");
        assert_eq!(items[1].title, "Second \u{2013} one");
        let atom = r#"<feed xmlns="http://www.w3.org/2005/Atom"><title>Blog</title>
        <entry><title>Post</title><link rel="alternate" href="https://example.org/p?a=1&amp;b=2"/><updated>2026-12-01T10:00:00Z</updated></entry></feed>"#;
        let (t2, a) = parse_feed(atom, 10);
        assert_eq!(t2, "Blog");
        assert_eq!(a.len(), 1);
        assert_eq!(a[0].link, "https://example.org/p?a=1&b=2");
        assert_eq!(a[0].date, "2026-12-01T10:00:00Z");
        assert!(parse_feed("not xml at all", 5).1.is_empty());
        assert_eq!(parse_feed(rss, 1).1.len(), 1);
    }
}
