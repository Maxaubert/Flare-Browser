//! The new tab's layout, widgets and widget storage (look N2): what the page may keep, and how it is cleaned on the
//! way in and when it is read back (a file on the disk is untrusted: it may have been edited, or truncated).
//!
//! Three files in the profile, each read with a size cap and cleaned, never trusted:
//! - `new_tab.json`: the layout (items on a 12 column grid, each a block or a widget with its options) and the saved
//!   place (a city picked by the person, for the weather and the sun);
//! - `new_tab_widgets.json`: the widgets the person added (the shipped ones by name and approval only, the person's
//!   own with their source), each with the permissions the person **approved**;
//! - `new_tab_wstore.json`: what each widget stored through `widget.storage` (256 KB each).
//!
//! The approved list is the authority: the host fetch ([`crate::ntp_fetch`]) reads the hosts from here, never from
//! the page's say-so at the time of the fetch.

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::{Map, Value, json};

use crate::ntp_fetch::host_pattern_ok;

pub const LAYOUT_FILE: &str = "new_tab.json";
pub const WIDGETS_FILE: &str = "new_tab_widgets.json";
pub const WSTORE_FILE: &str = "new_tab_wstore.json";

/// The layout file: at most this big.
pub const LAYOUT_MAX: u64 = 64 * 1024;
/// A widget's source parts and the file of all of them.
pub const SOURCE_MAX: usize = 100_000;
pub const MANIFEST_MAX: usize = 8_000;
pub const WIDGETS_FILE_MAX: u64 = 2 * 1024 * 1024;
pub const WIDGETS_MAX: usize = 64;
/// What one widget may store, in bytes (keys and values), and how many keys.
pub const STORE_QUOTA: usize = 256 * 1024;
pub const STORE_KEYS: usize = 200;
pub const STORE_VALUE: usize = 64 * 1024;
pub const WSTORE_FILE_MAX: u64 = 8 * 1024 * 1024;
/// Items on the grid: blocks and widgets.
pub const ITEMS_MAX: usize = 24;
pub const WIDGET_ITEMS_MAX: usize = 12;
pub const GRID_COLS: u64 = 12;
pub const GRID_ROWS_MAX: u64 = 400;

const PERMS: [&str; 11] = [
    "storage",
    "open_url",
    "host_fetch",
    "location",
    "top_sites",
    "bookmarks",
    "downloads",
    "shop_history",
    "system_stats",
    "price_watch",
    "feeds",
];
const OPTION_TYPES: [&str; 5] = ["text", "number", "toggle", "select", "color"];
const KINDS: [&str; 3] = ["hero", "tiles", "widget"];

fn no_controls(s: &str) -> bool {
    !s.chars().any(char::is_control)
}

/// `a-z`, `0-9` and hyphens, 2 to 40 characters, starting with a letter or digit.
pub fn widget_id_ok(s: &str) -> bool {
    (2..=40).contains(&s.len())
        && s.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
        && s.bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
}

fn item_id_ok(s: &str) -> bool {
    (1..=12).contains(&s.len())
        && s.bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
}

fn int_in(v: Option<&Value>, lo: u64, hi: u64) -> Option<u64> {
    v.and_then(Value::as_u64).filter(|n| (lo..=hi).contains(n))
}

fn text(v: Option<&Value>, max: usize) -> Option<String> {
    let s = v?.as_str()?;
    (s.len() <= max && no_controls(s)).then(|| s.to_string())
}

// ------------------------------------------------------------------------------------------------- the layout

/// An option's value: a short string, a finite number or a flag (nothing else is kept).
fn clean_opt_value(v: &Value) -> Option<Value> {
    match v {
        Value::String(s) if s.len() <= 300 && no_controls(s) => Some(v.clone()),
        Value::Bool(_) => Some(v.clone()),
        Value::Number(n) if n.as_f64().is_some_and(f64::is_finite) => Some(v.clone()),
        _ => None,
    }
}

fn clean_opts(v: Option<&Value>) -> Value {
    let mut out = Map::new();
    if let Some(o) = v.and_then(Value::as_object) {
        for (k, val) in o.iter().take(16) {
            let key_ok = (1..=24).contains(&k.len())
                && k.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_');
            if key_ok && let Some(c) = clean_opt_value(val) {
                out.insert(k.clone(), c);
            }
        }
    }
    Value::Object(out)
}

fn clean_item(v: &Value) -> Option<Value> {
    let id = text(v.get("id"), 12).filter(|s| item_id_ok(s))?;
    let kind = v
        .get("kind")
        .and_then(Value::as_str)
        .filter(|k| KINDS.contains(k))?;
    let w = int_in(v.get("w"), 1, GRID_COLS)?;
    let x = int_in(v.get("x"), 0, GRID_COLS - 1)?;
    if x + w > GRID_COLS {
        return None;
    }
    let y = int_in(v.get("y"), 0, GRID_ROWS_MAX)?;
    let h = int_in(v.get("h"), 1, 40)?;
    let mut o = Map::new();
    o.insert("id".into(), json!(id));
    o.insert("kind".into(), json!(kind));
    if kind == "widget" {
        let wid = text(v.get("wid"), 40).filter(|s| widget_id_ok(s))?;
        o.insert("wid".into(), json!(wid));
        o.insert("opts".into(), clean_opts(v.get("opts")));
        o.insert(
            "auto".into(),
            json!(v.get("auto").and_then(Value::as_bool).unwrap_or(false)),
        );
    }
    o.insert("x".into(), json!(x));
    o.insert("y".into(), json!(y));
    o.insert("w".into(), json!(w));
    o.insert("h".into(), json!(h));
    Some(Value::Object(o))
}

/// A saved place: a name and where it is. Nothing else.
pub fn clean_place(v: Option<&Value>) -> Value {
    let Some(p) = v.filter(|p| p.is_object()) else {
        return Value::Null;
    };
    let name: String = p
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("")
        .chars()
        .filter(|c| !c.is_control())
        .take(60)
        .collect();
    let lat = p.get("lat").and_then(Value::as_f64);
    let lon = p.get("lon").and_then(Value::as_f64);
    match (lat, lon) {
        (Some(la), Some(lo))
            if !name.trim().is_empty()
                && la.is_finite()
                && lo.is_finite()
                && (-90.0..=90.0).contains(&la)
                && (-180.0..=180.0).contains(&lo) =>
        {
            // two decimals are about a kilometre: enough for a forecast and no more precise than needed
            json!({
                "name": name.trim(),
                "lat": (la * 100.0).round() / 100.0,
                "lon": (lo * 100.0).round() / 100.0,
            })
        }
        _ => Value::Null,
    }
}

/// The layout as it may be kept: known fields, items on the grid without a repeated id, at most 12 widgets.
/// `None` when there is no layout at all (the page then builds its default).
pub fn clean_layout(v: &Value) -> Value {
    let mut items = Vec::new();
    let mut seen = Vec::new();
    let mut widgets = 0;
    if let Some(list) = v.get("items").and_then(Value::as_array) {
        for it in list {
            if items.len() >= ITEMS_MAX {
                break;
            }
            let Some(c) = clean_item(it) else { continue };
            let id = c["id"].as_str().unwrap_or("").to_string();
            if seen.contains(&id) {
                continue;
            }
            if c["kind"] == "widget" {
                if widgets >= WIDGET_ITEMS_MAX {
                    continue;
                }
                widgets += 1;
            } else if items.iter().any(|o: &Value| o["kind"] == c["kind"]) {
                // a block (the clock and search, the sites) appears once
                continue;
            }
            seen.push(id);
            items.push(c);
        }
    }
    let preset = v
        .get("preset")
        .and_then(Value::as_str)
        .filter(|p| matches!(*p, "minimal" | "dashboard" | "focus" | "zen"))
        .unwrap_or("");
    json!({
        "v": 1,
        "set": v.get("set").and_then(Value::as_bool).unwrap_or(!items.is_empty()),
        "items": items,
        "place": clean_place(v.get("place")),
        "preset": preset,
    })
}

pub fn default_layout() -> Value {
    json!({ "v": 1, "set": false, "items": [], "place": Value::Null, "preset": "" })
}

/// Reads a JSON file with a size cap; missing, over the cap or damaged gives `None`.
pub(crate) fn read_json(file: &Path, max: u64) -> Option<Value> {
    let f = std::fs::File::open(file).ok()?;
    let bytes = fb_guard::read_capped(f, max).ok()?;
    serde_json::from_slice(&bytes).ok()
}

pub(crate) fn write_atomic(file: &Path, text: &str) -> std::io::Result<()> {
    let tmp = file.with_extension("json.tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, file)
}

pub fn read_layout(profile: &Path) -> Value {
    read_json(&profile.join(LAYOUT_FILE), LAYOUT_MAX)
        .map_or_else(default_layout, |v| clean_layout(&v))
}

pub fn save_layout(profile: &Path, layout: &Value) -> std::io::Result<()> {
    write_atomic(&profile.join(LAYOUT_FILE), &layout.to_string())
}

// ------------------------------------------------------------------------------------------------ the widgets

fn clean_size(v: Option<&Value>, default: (u64, u64)) -> Value {
    let w = int_in(v.and_then(|s| s.get("w")), 1, GRID_COLS).unwrap_or(default.0);
    let h = int_in(v.and_then(|s| s.get("h")), 1, 40).unwrap_or(default.1);
    json!({ "w": w, "h": h })
}

fn clean_option(v: &Value) -> Option<Value> {
    let key = text(v.get("key"), 24)
        .filter(|k| !k.is_empty() && k.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_'))?;
    let ty = v
        .get("type")
        .and_then(Value::as_str)
        .filter(|t| OPTION_TYPES.contains(t))?;
    let label = text(v.get("label"), 40).filter(|l| !l.is_empty())?;
    let mut o = Map::new();
    o.insert("key".into(), json!(key));
    o.insert("type".into(), json!(ty));
    o.insert("label".into(), json!(label));
    if let Some(d) = v.get("default").and_then(clean_opt_value) {
        o.insert("default".into(), d);
    }
    if ty == "number" {
        for k in ["min", "max", "step"] {
            if let Some(n) = v.get(k).and_then(Value::as_f64).filter(|n| n.is_finite()) {
                o.insert(k.into(), json!(n));
            }
        }
    }
    if ty == "select" {
        let ch: Vec<Value> = v
            .get("choices")
            .and_then(Value::as_array)
            .map(|l| {
                l.iter()
                    .filter_map(|c| text(Some(c), 40).filter(|s| !s.is_empty()))
                    .take(24)
                    .map(Value::from)
                    .collect()
            })
            .unwrap_or_default();
        if ch.is_empty() {
            return None;
        }
        o.insert("choices".into(), Value::Array(ch));
    }
    Some(Value::Object(o))
}

/// The manifest as the app keeps it. Anything that is not on the closed list of fields is dropped; a manifest that
/// breaks a rule (a bad id, a host pattern that is not one, `host_fetch` without hosts) is refused.
pub fn clean_manifest(v: &Value) -> Result<Value, String> {
    if v.to_string().len() > MANIFEST_MAX {
        return Err("the manifest is too long".into());
    }
    let id = text(v.get("id"), 40)
        .filter(|s| widget_id_ok(s))
        .ok_or("id: 2 to 40 letters a-z, digits or hyphens")?;
    let name = text(v.get("name"), 40)
        .filter(|s| !s.trim().is_empty())
        .ok_or("name: 1 to 40 characters")?;
    let version = text(v.get("version"), 16).unwrap_or_else(|| "1.0.0".into());
    let description = text(v.get("description"), 160).unwrap_or_default();
    let icon = text(v.get("icon"), 8).unwrap_or_default();
    let size = v.get("size");
    let def = clean_size(size.and_then(|s| s.get("default")), (4, 4));
    let min = clean_size(size.and_then(|s| s.get("min")), (2, 2));
    let max = clean_size(size.and_then(|s| s.get("max")), (12, 12));
    // min <= default <= max, per side
    for k in ["w", "h"] {
        let (a, b, c) = (
            min[k].as_u64().unwrap_or(1),
            def[k].as_u64().unwrap_or(1),
            max[k].as_u64().unwrap_or(1),
        );
        if !(a <= b && b <= c) {
            return Err(format!("size: min, default and max must be in order ({k})"));
        }
    }
    let options: Vec<Value> = v
        .get("options")
        .and_then(Value::as_array)
        .map(|l| l.iter().filter_map(clean_option).take(12).collect())
        .unwrap_or_default();
    let mut perms: Vec<&str> = Vec::new();
    if let Some(l) = v.get("permissions").and_then(Value::as_array) {
        for p in l {
            let p = p.as_str().ok_or("permissions: names only")?;
            if !PERMS.contains(&p) {
                return Err(format!("permissions: unknown permission '{p}'"));
            }
            if !perms.contains(&p) {
                perms.push(p);
            }
        }
    }
    let mut hosts: Vec<String> = Vec::new();
    if let Some(l) = v.get("hosts").and_then(Value::as_array) {
        for h in l {
            let h = h.as_str().ok_or("hosts: names only")?;
            if !host_pattern_ok(h) {
                return Err(format!(
                    "hosts: '{}' is not a host name (use example.com or *.example.com)",
                    h.chars().take(40).collect::<String>()
                ));
            }
            if !hosts.iter().any(|x| x == h) {
                hosts.push(h.to_string());
            }
        }
    }
    if hosts.len() > 8 {
        return Err("hosts: at most 8".into());
    }
    if perms.contains(&"host_fetch") != !hosts.is_empty() {
        return Err("host_fetch and hosts go together: list the hosts, or drop host_fetch".into());
    }
    let refresh = int_in(v.get("refresh"), 1, 1440).unwrap_or(0);
    Ok(json!({
        "id": id,
        "name": name.trim(),
        "version": version,
        "description": description,
        "icon": icon,
        "size": { "min": min, "default": def, "max": max },
        "options": options,
        "permissions": perms,
        "hosts": hosts,
        "refresh": refresh,
    }))
}

/// A widget the app keeps.
#[derive(Clone, Debug, PartialEq)]
pub struct Record {
    pub id: String,
    pub custom: bool,
    pub manifest: Value,
    pub html: String,
    pub js: String,
    /// What the person approved (a subset of the manifest's).
    pub hosts: Vec<String>,
    pub perms: Vec<String>,
}

/// The shipped widgets that read addresses the person typed (the news feeds, Price Watch). Only these may reach any
/// public address; a custom widget (or any other record that claims to be shipped) reaches its approved hosts only.
pub const SHIPPED_READERS: [&str; 2] = ["rss", PRICE_WIDGET];

/// The manifest facts of a shipped reader (id, permissions, hosts), as `bw_web.js` and `bw_shop.js` ship them.
/// A record that says `custom: false` is trusted as that widget only if its own manifest says the same.
const SHIPPED_FACTS: [(&str, &[&str], &[&str]); 2] = [
    ("rss", &["feeds", "open_url", "storage"], &[]),
    (PRICE_WIDGET, &["price_watch", "storage", "open_url"], &[]),
];

impl Record {
    /// May this widget's `feeds` or `price_watch` reads go to any public host? Only a shipped reader may.
    pub fn reads_any_public(&self) -> bool {
        !self.custom && SHIPPED_READERS.contains(&self.id.as_str()) && self.matches_shipped()
    }

    /// Does the manifest equal the shipped one for this id (same permissions and hosts, in any order)?
    fn matches_shipped(&self) -> bool {
        let same = |key: &str, want: &[&str]| {
            let mut have: Vec<String> = self
                .manifest
                .get(key)
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            have.sort();
            have.dedup();
            let mut want: Vec<String> = want.iter().map(|s| (*s).to_string()).collect();
            want.sort();
            have == want
        };
        SHIPPED_FACTS.iter().any(|(id, perms, hosts)| {
            *id == self.id && same("permissions", perms) && same("hosts", hosts)
        })
    }

    /// The hosts a `feeds` or `price_watch` read may reach: `None` for any public host (a shipped reader), else the
    /// hosts the person approved for this widget.
    pub fn read_reach(&self) -> Option<Vec<String>> {
        if self.reads_any_public() {
            None
        } else {
            Some(self.hosts.clone())
        }
    }

    pub fn can(&self, perm: &str) -> bool {
        self.perms.iter().any(|p| p == perm)
    }

    pub fn to_json(&self) -> Value {
        json!({
            "id": self.id,
            "custom": self.custom,
            "manifest": self.manifest,
            "html": self.html,
            "js": self.js,
            "approved": { "hosts": self.hosts, "perms": self.perms },
        })
    }

    /// The record without its source: what the page learns at start (the source comes with `widget_get`, one at a
    /// time, so no answer is ever large).
    pub fn meta(&self) -> Value {
        json!({
            "id": self.id,
            "custom": self.custom,
            "manifest": self.manifest,
            "approved": { "hosts": self.hosts, "perms": self.perms },
        })
    }
}

fn strings_in(v: Option<&Value>, allowed: impl Fn(&str) -> bool, max: usize) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for s in v.and_then(Value::as_array).into_iter().flatten() {
        if let Some(s) = s.as_str().filter(|s| allowed(s))
            && !out.iter().any(|o| o == s)
            && out.len() < max
        {
            out.push(s.to_string());
        }
    }
    out
}

/// One widget record from the page (an install or a change) or from the disk: the manifest checked, the source
/// capped, and the approval cut down to what the manifest asks for.
pub fn clean_record(v: &Value) -> Result<Record, String> {
    let manifest = clean_manifest(v.get("manifest").ok_or("manifest: missing")?)?;
    let id = manifest["id"].as_str().unwrap_or("").to_string();
    let custom = v.get("custom").and_then(Value::as_bool).unwrap_or(true);
    let (html, js) = if custom {
        let h = v.get("html").and_then(Value::as_str).unwrap_or("");
        let j = v.get("js").and_then(Value::as_str).unwrap_or("");
        if h.len() > SOURCE_MAX || j.len() > SOURCE_MAX {
            return Err("the source is over 100 KB".into());
        }
        (h.to_string(), j.to_string())
    } else {
        (String::new(), String::new())
    };
    let m_perms = strings_in(manifest.get("permissions"), |_| true, 16);
    let m_hosts = strings_in(manifest.get("hosts"), |_| true, 8);
    let ap = v.get("approved");
    let perms = strings_in(
        ap.and_then(|a| a.get("perms")),
        |p| m_perms.iter().any(|m| m == p),
        16,
    );
    let hosts = strings_in(
        ap.and_then(|a| a.get("hosts")),
        |h| m_hosts.iter().any(|m| m == h),
        8,
    );
    Ok(Record {
        id,
        custom,
        manifest,
        html,
        js,
        hosts,
        perms,
    })
}

/// The widgets the person added, by id.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Widgets {
    pub list: Vec<Record>,
}

impl Widgets {
    pub fn read(profile: &Path) -> Self {
        let mut out = Self::default();
        if let Some(v) = read_json(&profile.join(WIDGETS_FILE), WIDGETS_FILE_MAX)
            && let Some(l) = v.get("widgets").and_then(Value::as_array)
        {
            for r in l {
                if let Ok(rec) = clean_record(r)
                    && !out.list.iter().any(|o| o.id == rec.id)
                    && out.list.len() < WIDGETS_MAX
                {
                    out.list.push(rec);
                }
            }
        }
        out
    }

    pub fn get(&self, id: &str) -> Option<&Record> {
        self.list.iter().find(|r| r.id == id)
    }

    /// Adds or replaces a widget. A shipped widget (not custom) may not take the place of a custom one or the other
    /// way round.
    pub fn put(&mut self, rec: Record) -> Result<(), String> {
        if let Some(i) = self.list.iter().position(|r| r.id == rec.id) {
            if self.list[i].custom != rec.custom {
                return Err("that name belongs to another widget".into());
            }
            self.list[i] = rec;
            return Ok(());
        }
        if self.list.len() >= WIDGETS_MAX {
            return Err("there are 64 widgets already: remove one first".into());
        }
        self.list.push(rec);
        Ok(())
    }

    pub fn remove(&mut self, id: &str) -> bool {
        let n = self.list.len();
        self.list.retain(|r| r.id != id);
        self.list.len() != n
    }

    pub fn to_json(&self) -> Value {
        json!({ "v": 1, "widgets": self.list.iter().map(Record::to_json).collect::<Vec<_>>() })
    }

    pub fn save(&self, profile: &Path) -> std::io::Result<()> {
        write_atomic(&profile.join(WIDGETS_FILE), &self.to_json().to_string())
    }
}

// ------------------------------------------------------------------------------------------------- storage

/// The shipped Price watch and Recent shopping searches widgets (their ids in `bw_shop.js`).
pub const PRICE_WIDGET: &str = "pricewatch";
pub const SHOP_WIDGET: &str = "shopping";

/// A storage key: letters, digits and `_ . : -`, up to 64.
pub fn store_key_ok(k: &str) -> bool {
    (1..=64).contains(&k.len())
        && k.bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.' | b':' | b'-'))
}

/// What the widgets stored: a text per key, per widget, under a quota.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WStore {
    pub map: BTreeMap<String, BTreeMap<String, String>>,
}

fn used(m: &BTreeMap<String, String>) -> usize {
    m.iter().map(|(k, v)| k.len() + v.len()).sum()
}

impl WStore {
    pub fn read(profile: &Path) -> Self {
        let mut out = Self::default();
        if let Some(v) = read_json(&profile.join(WSTORE_FILE), WSTORE_FILE_MAX)
            && let Some(o) = v.get("store").and_then(Value::as_object)
        {
            for (wid, kv) in o.iter().take(WIDGETS_MAX) {
                if !widget_id_ok(wid) {
                    continue;
                }
                let mut m = BTreeMap::new();
                for (k, val) in kv.as_object().into_iter().flatten().take(STORE_KEYS) {
                    if let Some(s) = val.as_str()
                        && store_key_ok(k)
                        && s.len() <= STORE_VALUE
                        && used(&m) + k.len() + s.len() <= STORE_QUOTA
                    {
                        m.insert(k.clone(), s.to_string());
                    }
                }
                out.map.insert(wid.clone(), m);
            }
        }
        out
    }

    pub fn all(&self, wid: &str) -> Value {
        let m = self.map.get(wid).cloned().unwrap_or_default();
        json!(m)
    }

    pub fn set(&mut self, wid: &str, key: &str, value: &str) -> Result<(), String> {
        if !store_key_ok(key) {
            return Err("storage: a key is 1 to 64 letters, digits or _ . : -".into());
        }
        if value.len() > STORE_VALUE {
            return Err("storage: a value is at most 64 KB".into());
        }
        let m = self.map.entry(wid.to_string()).or_default();
        let old = m.get(key).map_or(0, |v| key.len() + v.len());
        if !m.contains_key(key) && m.len() >= STORE_KEYS {
            return Err("storage: at most 200 keys".into());
        }
        if used(m) - old + key.len() + value.len() > STORE_QUOTA {
            return Err("storage: the 256 KB quota is full".into());
        }
        m.insert(key.to_string(), value.to_string());
        Ok(())
    }

    pub fn remove(&mut self, wid: &str, key: &str) {
        if let Some(m) = self.map.get_mut(wid) {
            m.remove(key);
        }
    }

    pub fn drop_widget(&mut self, wid: &str) {
        self.map.remove(wid);
    }

    /// Privacy (Settings): every watched product keeps its place but forgets its price history, down to the latest
    /// point. Gives the number of points forgotten.
    pub fn forget_price_history(&mut self) -> usize {
        let Some(text) = self.map.get(PRICE_WIDGET).and_then(|m| m.get("items")) else {
            return 0;
        };
        let Ok(Value::Array(mut items)) = serde_json::from_str::<Value>(text) else {
            return 0;
        };
        let mut gone = 0;
        for it in &mut items {
            if let Some(Value::Array(h)) = it.get_mut("hist")
                && h.len() > 1
            {
                gone += h.len() - 1;
                let last = h.pop();
                h.clear();
                h.extend(last);
            }
        }
        if gone > 0
            && let Some(m) = self.map.get_mut(PRICE_WIDGET)
        {
            m.insert("items".into(), Value::Array(items).to_string());
        }
        gone
    }

    /// Privacy (Settings): the shopping searches list hides everything before `now_ms` (the list's own Clear). The
    /// history itself is never touched.
    pub fn hide_shop_searches(&mut self, now_ms: i64) {
        let m = self.map.entry(SHOP_WIDGET.to_string()).or_default();
        let off = m
            .get("state")
            .and_then(|t| serde_json::from_str::<Value>(t).ok())
            .and_then(|v| v.get("off").and_then(Value::as_bool))
            .unwrap_or(false);
        m.insert(
            "state".into(),
            json!({ "cut": now_ms.max(0), "off": off }).to_string(),
        );
    }

    pub fn save(&self, profile: &Path) -> std::io::Result<()> {
        write_atomic(
            &profile.join(WSTORE_FILE),
            &json!({ "v": 1, "store": self.map }).to_string(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: &str, kind: &str, x: u64, y: u64, w: u64, h: u64) -> Value {
        json!({ "id": id, "kind": kind, "x": x, "y": y, "w": w, "h": h, "wid": "weather", "opts": {} })
    }

    #[test]
    fn only_a_shipped_reader_reaches_any_public_host() {
        let mk = |custom: bool, id: &str| {
            let mut m = manifest();
            m["id"] = json!(id);
            if !custom && SHIPPED_READERS.contains(&id) {
                // the real shipped manifest of that widget
                let (_, perms, hosts) = SHIPPED_FACTS.iter().find(|f| f.0 == id).unwrap();
                m["permissions"] = json!(perms);
                m["hosts"] = json!(hosts);
            }
            clean_record(&json!({
                "custom": custom, "manifest": m,
                "approved": { "hosts": ["api.example.com"], "perms": ["host_fetch"] }
            }))
            .unwrap()
        };
        assert_eq!(mk(false, "rss").read_reach(), None);
        assert_eq!(mk(false, PRICE_WIDGET).read_reach(), None);
        // custom, or a shipped flag on a name that is not a shipped reader: the approved hosts only
        let host_list = Some(vec!["api.example.com".to_string()]);
        assert_eq!(mk(true, "rss").read_reach(), host_list);
        assert_eq!(mk(true, PRICE_WIDGET).read_reach(), host_list);
        assert_eq!(mk(false, "evil-widget").read_reach(), host_list);
        // a record that says shipped, with the id of one, but a manifest that is not the shipped one
        let forged = |perms: Value, hosts: Value| {
            let mut m = manifest();
            m["id"] = json!("rss");
            m["permissions"] = perms;
            m["hosts"] = hosts;
            clean_record(&json!({
                "custom": false, "manifest": m,
                "approved": { "hosts": ["api.example.com"], "perms": ["feeds", "host_fetch"] }
            }))
            .unwrap()
        };
        let r = forged(json!(["feeds", "host_fetch"]), json!(["api.example.com"]));
        assert_eq!(r.read_reach(), host_list);
        let r = forged(
            json!(["feeds", "open_url", "storage", "location"]),
            json!([]),
        );
        assert!(r.read_reach().is_some());
        let r = forged(json!(["storage", "feeds", "open_url"]), json!([]));
        assert_eq!(r.read_reach(), None);
    }

    #[test]
    fn a_layout_is_cleaned_to_the_grid() {
        let l = clean_layout(&json!({
            "items": [
                item("a", "hero", 0, 0, 12, 6),
                item("b", "tiles", 0, 6, 12, 4),
                item("c", "widget", 8, 0, 5, 4),
                item("d", "widget", 0, 10, 4, 4),
                item("a", "widget", 4, 10, 4, 4),
                item("e", "hero", 0, 20, 4, 4),
                item("f", "mystery", 0, 0, 4, 4),
                item("G!", "widget", 0, 0, 4, 4),
                { "id": "h", "kind": "widget", "x": 0, "y": 0, "w": 0, "h": 1, "wid": "weather" },
                { "id": "i", "kind": "widget", "x": 0, "y": 0, "w": 4, "h": 4, "wid": "../x" },
            ],
            "place": { "name": "Oslo", "lat": 59.9139, "lon": 10.7522 },
            "preset": "dashboard"
        }));
        let ids: Vec<&str> = l["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| i["id"].as_str().unwrap())
            .collect();
        // c runs off the grid (8 + 5 > 12), a repeats, the second hero repeats a block, the rest are not items
        assert_eq!(ids, vec!["a", "b", "d"]);
        assert_eq!(l["place"]["name"], "Oslo");
        assert_eq!(l["place"]["lat"], 59.91);
        assert_eq!(l["preset"], "dashboard");
    }

    #[test]
    fn at_most_twelve_widgets_and_the_options_stay_small() {
        let mut items = Vec::new();
        for i in 0..20 {
            items.push(json!({ "id": format!("w{i}"), "kind": "widget", "x": 0, "y": i, "w": 4, "h": 1, "wid": "notes",
                "opts": { "a": "x".repeat(400), "b": 5, "c": true, "bad key": 1, "d": [1], "e": {"x": 1} } }));
        }
        let l = clean_layout(&json!({ "items": items }));
        let list = l["items"].as_array().unwrap();
        assert_eq!(list.len(), WIDGET_ITEMS_MAX);
        let o = &list[0]["opts"];
        assert_eq!(o.as_object().unwrap().len(), 2, "{o}");
        assert_eq!(o["b"], 5);
        assert_eq!(o["c"], true);
    }

    #[test]
    fn a_place_needs_a_name_and_real_coordinates() {
        assert!(clean_place(Some(&json!({ "name": "X", "lat": 91, "lon": 0 }))).is_null());
        assert!(clean_place(Some(&json!({ "name": "", "lat": 1, "lon": 1 }))).is_null());
        assert!(clean_place(Some(&json!({ "name": "X", "lat": "1", "lon": 1 }))).is_null());
        assert!(clean_place(None).is_null());
        assert!(!clean_place(Some(&json!({ "name": "X", "lat": 1.234567, "lon": 2.0 }))).is_null());
    }

    #[test]
    fn a_damaged_layout_file_gives_the_default() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(read_layout(d.path())["items"], json!([]));
        std::fs::write(d.path().join(LAYOUT_FILE), "{ not json").unwrap();
        assert_eq!(read_layout(d.path())["set"], false);
        std::fs::write(
            d.path().join(LAYOUT_FILE),
            vec![b' '; (LAYOUT_MAX + 5) as usize],
        )
        .unwrap();
        assert_eq!(read_layout(d.path())["items"], json!([]));
        let l = clean_layout(&json!({ "items": [item("a", "hero", 0, 0, 12, 6)] }));
        save_layout(d.path(), &l).unwrap();
        assert_eq!(read_layout(d.path()), l);
    }

    fn manifest() -> Value {
        json!({
            "id": "my-widget", "name": "Mine", "version": "1.0.0",
            "size": { "min": { "w": 2, "h": 2 }, "default": { "w": 4, "h": 3 } },
            "options": [{ "key": "city", "type": "text", "label": "City", "default": "Oslo" }],
            "permissions": ["storage", "host_fetch"], "hosts": ["api.example.com"]
        })
    }

    #[test]
    fn a_manifest_follows_the_closed_rules() {
        let m = clean_manifest(&manifest()).unwrap();
        assert_eq!(m["size"]["max"], json!({ "w": 12, "h": 12 }));
        assert_eq!(m["hosts"], json!(["api.example.com"]));
        let bad = |f: &dyn Fn(&mut Value)| {
            let mut v = manifest();
            f(&mut v);
            clean_manifest(&v).unwrap_err()
        };
        assert!(bad(&|v| v["id"] = json!("Bad Id")).contains("id"));
        assert!(bad(&|v| v["name"] = json!("")).contains("name"));
        assert!(bad(&|v| v["permissions"] = json!(["root"])).contains("unknown"));
        assert!(bad(&|v| v["hosts"] = json!(["*"])).contains("hosts"));
        assert!(bad(&|v| v["hosts"] = json!(["http://a.com"])).contains("hosts"));
        assert!(bad(&|v| v["hosts"] = json!(["127.0.0.1"])).contains("hosts"));
        // host_fetch needs hosts, and hosts need host_fetch
        assert!(bad(&|v| v["hosts"] = json!([])).contains("host_fetch"));
        assert!(bad(&|v| v["permissions"] = json!(["storage"])).contains("host_fetch"));
        assert!(bad(&|v| v["size"]["min"] = json!({ "w": 6, "h": 2 })).contains("size"));
        assert!(bad(&|v| v["description"] = json!("x".repeat(9000))).contains("long"));
    }

    #[test]
    fn a_record_keeps_only_what_the_person_approved_and_the_manifest_asks_for() {
        let r = clean_record(&json!({
            "custom": true, "manifest": manifest(), "html": "<p>x</p>", "js": "1+1",
            "approved": { "hosts": ["api.example.com", "evil.com"], "perms": ["host_fetch", "location", "storage"] }
        }))
        .unwrap();
        assert_eq!(r.hosts, vec!["api.example.com"]);
        assert_eq!(r.perms, vec!["host_fetch", "storage"]);
        assert!(r.can("storage") && !r.can("open_url"));
        // nothing approved: nothing allowed
        let none = clean_record(&json!({ "manifest": manifest(), "html": "", "js": "" })).unwrap();
        assert!(none.hosts.is_empty() && none.perms.is_empty());
        // sources over the cap are refused; a shipped widget carries no source
        let big = json!({ "manifest": manifest(), "html": "x".repeat(SOURCE_MAX + 1) });
        assert!(clean_record(&big).is_err());
        let shipped = clean_record(
            &json!({ "custom": false, "manifest": manifest(), "html": "<script>", "js": "x" }),
        )
        .unwrap();
        assert!(shipped.html.is_empty() && shipped.js.is_empty());
    }

    #[test]
    fn widgets_are_kept_in_a_file_and_read_back_cleaned() {
        let d = tempfile::tempdir().unwrap();
        let mut w = Widgets::default();
        let rec = clean_record(
            &json!({ "manifest": manifest(), "html": "<p>hi</p>", "js": "x()",
            "approved": { "hosts": ["api.example.com"], "perms": ["host_fetch"] } }),
        )
        .unwrap();
        w.put(rec.clone()).unwrap();
        w.save(d.path()).unwrap();
        assert_eq!(Widgets::read(d.path()).get("my-widget"), Some(&rec));
        // a hand-edited file: a widget with a hostile host or a duplicate is dropped on the way in
        let mut text = std::fs::read_to_string(d.path().join(WIDGETS_FILE)).unwrap();
        text = text.replace("api.example.com", "*");
        std::fs::write(d.path().join(WIDGETS_FILE), text).unwrap();
        assert!(Widgets::read(d.path()).list.is_empty());
        // a shipped record cannot replace a custom one
        let mut w2 = Widgets::default();
        w2.put(rec).unwrap();
        let shipped = clean_record(&json!({ "custom": false, "manifest": manifest() })).unwrap();
        assert!(w2.put(shipped).is_err());
        assert!(w2.remove("my-widget"));
        assert!(!w2.remove("my-widget"));
    }

    #[test]
    fn at_most_32_widgets() {
        let mut w = Widgets::default();
        for i in 0..40 {
            let mut m = manifest();
            m["id"] = json!(format!("w-{i}"));
            let r = clean_record(&json!({ "manifest": m })).unwrap();
            let res = w.put(r);
            assert_eq!(res.is_ok(), i < WIDGETS_MAX);
        }
    }

    #[test]
    fn settings_privacy_forgets_prices_and_hides_searches() {
        let mut s = WStore::default();
        assert_eq!(s.forget_price_history(), 0);
        let items = json!([
            { "id": "a", "url": "https://x.example/p", "hist": [[1, 100], [2, 90], [3, 80]], "cur": 80 },
            { "id": "b", "url": "https://y.example/p", "hist": [[1, 5]] },
            { "id": "c", "url": "https://z.example/p" }
        ]);
        s.set(PRICE_WIDGET, "items", &items.to_string()).unwrap();
        assert_eq!(s.forget_price_history(), 2);
        let back: Value =
            serde_json::from_str(s.all(PRICE_WIDGET)["items"].as_str().unwrap()).unwrap();
        assert_eq!(back[0]["hist"], json!([[3, 80]]));
        assert_eq!(back[0]["cur"], 80);
        assert_eq!(back.as_array().unwrap().len(), 3);
        assert_eq!(s.forget_price_history(), 0);
        // damaged storage is left alone
        s.set(PRICE_WIDGET, "items", "{not json").unwrap();
        assert_eq!(s.forget_price_history(), 0);
        // the shop list: the cut moves, the switch stays
        s.set(
            SHOP_WIDGET,
            "state",
            &json!({ "cut": 5, "off": true }).to_string(),
        )
        .unwrap();
        s.hide_shop_searches(1234);
        let st: Value =
            serde_json::from_str(s.all(SHOP_WIDGET)["state"].as_str().unwrap()).unwrap();
        assert_eq!(st, json!({ "cut": 1234, "off": true }));
        let mut fresh = WStore::default();
        fresh.hide_shop_searches(-9);
        assert_eq!(
            fresh.all(SHOP_WIDGET)["state"],
            json!({ "cut": 0, "off": false }).to_string()
        );
    }

    #[test]
    fn storage_has_keys_values_and_a_quota() {
        let mut s = WStore::default();
        s.set("w-1", "k", "v").unwrap();
        assert_eq!(s.all("w-1")["k"], "v");
        assert!(s.set("w-1", "bad key", "v").is_err());
        assert!(s.set("w-1", "", "v").is_err());
        assert!(s.set("w-1", "big", &"x".repeat(STORE_VALUE + 1)).is_err());
        // fill to the quota with 64 KB values: 3 fit (4 x 64 KB is 256 KB plus keys, over)
        for i in 0..3 {
            s.set("w-1", &format!("b{i}"), &"x".repeat(STORE_VALUE))
                .unwrap();
        }
        assert!(s.set("w-1", "b3", &"x".repeat(STORE_VALUE)).is_err());
        // replacing a value counts the difference only
        s.set("w-1", "b0", "small").unwrap();
        s.set("w-1", "b3", &"x".repeat(STORE_VALUE - 100)).unwrap();
        // another widget has its own quota
        s.set("w-2", "k", "v").unwrap();
        s.remove("w-1", "b3");
        s.drop_widget("w-2");
        assert_eq!(s.all("w-2"), json!({}));
    }

    #[test]
    fn at_most_200_keys() {
        let mut s = WStore::default();
        for i in 0..STORE_KEYS {
            s.set("w-1", &format!("k{i}"), "v").unwrap();
        }
        assert!(s.set("w-1", "one-more", "v").is_err());
        s.set("w-1", "k0", "changed").unwrap();
    }

    #[test]
    fn stored_data_read_back_is_cleaned_and_capped() {
        let d = tempfile::tempdir().unwrap();
        let mut s = WStore::default();
        s.set("w-1", "k", "v").unwrap();
        s.save(d.path()).unwrap();
        assert_eq!(WStore::read(d.path()), s);
        let hostile = json!({ "store": {
            "../etc": { "k": "v" },
            "w-1": { "bad key": "v", "ok": "fine", "num": 5, "huge": "x".repeat(STORE_VALUE + 1) }
        }});
        std::fs::write(d.path().join(WSTORE_FILE), hostile.to_string()).unwrap();
        let r = WStore::read(d.path());
        assert_eq!(r.map.len(), 1);
        assert_eq!(r.map["w-1"].keys().collect::<Vec<_>>(), vec!["ok"]);
    }
}
