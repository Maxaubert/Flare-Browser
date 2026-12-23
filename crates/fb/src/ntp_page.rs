//! The new tab as a web page (look N1). Its files are in the exe (`crates/fb/ntp/`), written to `<profile>\ntp\` and
//! served to a tab's view at `https://newtab.fbapp.localhost/index.html` by the engine's virtual host (`WebBackend::map_site`,
//! no network, other origins denied, Range answered by the engine so a video seeks).
//!
//! Its one way to the app is the page bridge ([`fb_web::backend::PageBridger`]): a script in an isolated world of
//! the page's main frame, at exactly this address, with a CDP binding the page's own scripts cannot see. The page and
//! the script talk through two elements of the DOM (`#fb-tx`, `#fb-rx`), which a widget frame (an opaque origin) can
//! never reach. This file holds the pure parts: the files, the script, the closed list of messages with their size
//! and shape checks, the rate limit, the saved settings and the import of a picture or a video.

use std::hash::{Hash, Hasher};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use fb_web::backend::PageBridger;
use serde_json::{Map, Value, json};

use crate::ntp_widgets::{self, Record};

/// The virtual host the page is served at, and its address. It must end in `.localhost`: the engine looks the name up
/// before the mapping answers, and a name it cannot resolve itself (`.invalid` was used) held every new tab for about
/// 2 s, more on a slow DNS. `.localhost` it resolves on its own.
pub const HOST: &str = "newtab.fbapp.localhost";
pub const ORIGIN: &str = "https://newtab.fbapp.localhost";
/// The engine's virtual host serves files only: the bare root `/` is a 404 (found on screen, look W2), so the page is
/// named by its file.
pub const URL: &str = "https://newtab.fbapp.localhost/index.html";
/// The profile's folder of the page's files (checked at each start) and, inside it, the imported media.
pub const DIR: &str = "ntp";
pub const MEDIA_DIR: &str = "media";
/// The saved settings of the page (outside the served folder).
pub const PREFS_FILE: &str = "newtab-page.json";

/// The files of the page, as they are in the exe.
pub const ASSETS: [(&str, &str); 14] = [
    ("index.html", include_str!("../ntp/index.html")),
    ("ntp.css", include_str!("../ntp/ntp.css")),
    ("core.js", include_str!("../ntp/core.js")),
    ("walls.js", include_str!("../ntp/walls.js")),
    ("app.js", include_str!("../ntp/app.js")),
    ("grid.js", include_str!("../ntp/grid.js")),
    ("manifest.js", include_str!("../ntp/manifest.js")),
    ("widgets.js", include_str!("../ntp/widgets.js")),
    ("builtin.js", include_str!("../ntp/builtin.js")),
    ("studio.js", include_str!("../ntp/studio.js")),
    ("bw_time.js", include_str!("../ntp/bw_time.js")),
    ("bw_web.js", include_str!("../ntp/bw_web.js")),
    ("bw_local.js", include_str!("../ntp/bw_local.js")),
    ("bw_shop.js", include_str!("../ntp/bw_shop.js")),
];

/// `url` is the page: the address itself, with at most a query or a fragment (never another path).
pub fn is_page(url: &str) -> bool {
    url.strip_prefix(URL)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('?') || rest.starts_with('#'))
}

/// The start of the name of the empty file that says which version's files the folder holds ([`mark`]).
const MARK: &str = "files-";

/// The name of the marker of this build's files.
fn mark() -> String {
    let mut h = std::hash::DefaultHasher::new();
    ASSETS.hash(&mut h);
    format!("{MARK}{:016x}", h.finish())
}

/// The page's files are in `<profile>\ntp\`: the folder. When this version wrote them before, only their sizes are
/// looked at here, and a thread compares the bytes: reading them held the window's start for 0.2 s and more (a virus
/// scanner looks into each script as it is opened).
pub fn ready_assets(profile: &Path) -> std::io::Result<PathBuf> {
    let dir = profile.join(DIR);
    let there = |name: &str, len: usize| {
        std::fs::metadata(dir.join(name)).is_ok_and(|m| m.is_file() && m.len() == len as u64)
    };
    if !there(&mark(), 0)
        || !dir.join(MEDIA_DIR).is_dir()
        || !ASSETS.iter().all(|(name, text)| there(name, text.len()))
    {
        return write_assets(profile);
    }
    let profile = profile.to_path_buf();
    let spawned = std::thread::Builder::new()
        .name("fb-ntp-files".into())
        .spawn(move || {
            if let Err(e) = write_assets(&profile) {
                log::warn!("the new tab page's files could not be checked: {e}");
            }
        });
    if let Err(e) = spawned {
        log::warn!("the new tab page's files were not checked: {e}");
    }
    Ok(dir)
}

/// Writes the page's files to `<profile>\ntp\` (a file already the same is left) and returns the folder.
fn write_assets(profile: &Path) -> std::io::Result<PathBuf> {
    let dir = profile.join(DIR);
    std::fs::create_dir_all(dir.join(MEDIA_DIR))?;
    let mark = mark();
    // Another version's marker goes first: its files are about to change.
    for old in std::fs::read_dir(&dir)?.flatten() {
        let name = old.file_name();
        if name.to_string_lossy().starts_with(MARK) && name.to_string_lossy() != mark {
            std::fs::remove_file(old.path())?;
        }
    }
    for (name, text) in ASSETS {
        let file = dir.join(name);
        if std::fs::read(&file).is_ok_and(|old| old == text.as_bytes()) {
            continue;
        }
        let tmp = dir.join(format!("{name}.tmp"));
        std::fs::write(&tmp, text)?;
        std::fs::rename(&tmp, &file)?;
    }
    std::fs::write(dir.join(mark), "")?;
    Ok(dir)
}

/// The script of the bridge: it relays the page's requests (the `<i>` elements it puts in `#fb-tx`) to the app and
/// the app's answers (`__fbNtpRx(text)`) into `#fb-rx`. It acts in the main frame at the page's own origin only.
const RELAY: &str = r#"(() => {
  if (window.top !== window) return;
  if (location.origin !== __ORIGIN__) return;
  if (globalThis.__fbNtpOn) return;
  globalThis.__fbNtpOn = true;
  const tx = document.getElementById('fb-tx');
  const rx = document.getElementById('fb-rx');
  if (!tx || !rx) return;
  const pump = () => {
    for (const n of Array.from(tx.children)) {
      const t = n.textContent || '';
      tx.removeChild(n);
      if (t.length <= __MAX__) {
        try { fbBridge(t); } catch (e) {}
      }
    }
  };
  tx.addEventListener('fb-tx', pump);
  globalThis.__fbNtpRx = (text) => {
    const i = document.createElement('i');
    i.textContent = String(text);
    rx.appendChild(i);
    rx.dispatchEvent(new Event('fb-rx'));
  };
  pump();
})();"#;

/// The largest message the page may send (a video's poster is the biggest part of one).
pub const MESSAGE_MAX: usize = 200_000;

/// The bridge's script for the page's address.
pub struct NtpBridge;

impl PageBridger for NtpBridge {
    fn script(&self, url: &str) -> Option<String> {
        if !is_page(url) {
            return None;
        }
        let origin = serde_json::to_string(ORIGIN).ok()?;
        Some(
            RELAY
                .replace("__ORIGIN__", &origin)
                .replace("__MAX__", &MESSAGE_MAX.to_string()),
        )
    }
}

/// What the page may ask. The list is closed: anything else is refused.
#[derive(Debug, PartialEq)]
pub enum Req {
    GetState,
    MostVisited,
    SetPref(Pref),
    /// An address as the address bar takes it (a search or a URL), or a tile's address.
    Open(Open),
    PickFile(Media),
    ReportReady,
    /// Install or change a widget: its checked record, or the words for why it was refused (look N2).
    WidgetSave(Box<Result<Record, String>>),
    WidgetDelete(String),
    /// One widget's record with its source.
    WidgetGet(String),
    /// A city search for the weather's place (the host asks the geocoder; the page never does).
    PlaceSearch(String),
    /// What a widget stored, one write, one removal (the widget must exist and have the storage permission).
    WStoreGet(String),
    WStoreSet {
        wid: String,
        key: String,
        value: String,
    },
    WStoreDel {
        wid: String,
        key: String,
    },
    /// A widget's request for an address, answered by the host fetch (`ntp_fetch`). A body makes it a JSON post.
    WidgetFetch {
        wid: String,
        url: String,
        body: Option<String>,
    },
    /// A picture from an approved host, answered as a `data:` address (a signature check, 1 MB at most).
    WidgetImage {
        wid: String,
        url: String,
    },
    /// A city search for a widget with the `location` permission.
    WidgetPlace {
        wid: String,
        q: String,
    },
    /// A read-only look at one kind of the browser's own data (look N3). The kind and the permission it needs are fixed.
    WData {
        wid: String,
        what: Data,
    },
    /// Price Watch: read the price of a product page the person chose (look N3).
    PriceRead {
        wid: String,
        url: String,
        selector: Option<String>,
        force: bool,
    },
    /// The news feed widget: read one feed the person chose (look N3).
    FeedRead {
        wid: String,
        url: String,
    },
}

/// The kinds of browser data a widget may look at, each behind its own permission.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Data {
    TopSites,
    Bookmarks,
    Downloads,
    ShopSearches,
    System,
}

impl Data {
    /// The permission the widget must have been given.
    pub fn perm(self) -> &'static str {
        match self {
            Data::TopSites => "top_sites",
            Data::Bookmarks => "bookmarks",
            Data::Downloads => "downloads",
            Data::ShopSearches => "shop_history",
            Data::System => "system_stats",
        }
    }
}

#[derive(Debug, PartialEq)]
pub enum Pref {
    /// The wallpaper's settings, cleaned ([`clean_wall`]).
    Wall(Value),
    /// The page's settings, cleaned ([`clean_ui`]).
    Ui(Value),
    TileCount(usize),
    TileOp(TileOp),
    /// The grid layout and the saved place, cleaned ([`ntp_widgets::clean_layout`]).
    Layout(Value),
}

#[derive(Debug, PartialEq)]
pub enum TileOp {
    Hide {
        url: String,
        kind: i32,
    },
    /// The tile's own menu: gone from the page and, when the site is bookmarked, from the bookmarks too.
    Remove {
        url: String,
        kind: i32,
    },
    Unhide,
    /// The tile's menu: the site opens in a tab behind, or in a window of its own; its address is copied.
    OpenTab {
        url: String,
        kind: i32,
    },
    OpenWindow {
        url: String,
        kind: i32,
    },
    CopyLink {
        url: String,
        kind: i32,
    },
    /// The name under the tile; empty gives the site's own back.
    Rename {
        url: String,
        kind: i32,
        name: String,
    },
    Add {
        text: String,
    },
    Reorder {
        from: usize,
        to: usize,
    },
}

#[derive(Debug, PartialEq)]
pub enum Open {
    Text(String),
    Url(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Media {
    Picture,
    Video,
}

impl Media {
    /// The largest file taken, in bytes.
    pub fn cap(self) -> u64 {
        match self {
            Media::Picture => 24 * 1024 * 1024,
            Media::Video => 200 * 1024 * 1024,
        }
    }
}

/// A request with the number the page gave it (the answer carries it back).
#[derive(Debug, PartialEq)]
pub struct Msg {
    pub id: u64,
    pub req: Req,
}

/// Why a message was refused (logged by kind only, never by content).
#[derive(Debug, PartialEq, Eq)]
pub enum Bad {
    TooBig,
    NotJson,
    Shape,
    Unknown,
}

const ADDRESS_MAX: usize = 2000;
const ID_MAX: u64 = 1 << 53;
const WALL_KINDS: [&str; 15] = [
    "plain", "soft", "theme", "picture", "video", "aurora", "stars", "waves", "dots", "mesh",
    "blobs", "grain", "rain", "night", "topo",
];
const PALETTES: [&str; 6] = ["theme", "dusk", "ocean", "ember", "forest", "mono"];
const CLOCK_SIZES: [&str; 3] = ["s", "m", "l"];

fn no_controls(s: &str) -> bool {
    !s.chars().any(char::is_control)
}

fn text_of(v: &Value, key: &str, max: usize) -> Result<String, Bad> {
    let s = v.get(key).and_then(Value::as_str).ok_or(Bad::Shape)?;
    if s.is_empty() || s.len() > max || !no_controls(s) {
        return Err(Bad::Shape);
    }
    Ok(s.to_string())
}

fn wid_of(v: &Value, key: &str) -> Result<String, Bad> {
    let s = text_of(v, key, 40)?;
    if ntp_widgets::widget_id_ok(&s) {
        Ok(s)
    } else {
        Err(Bad::Shape)
    }
}

fn index_of(v: &Value, key: &str) -> Result<usize, Bad> {
    let n = v.get(key).and_then(Value::as_u64).ok_or(Bad::Shape)?;
    usize::try_from(n)
        .ok()
        .filter(|&n| n < 64)
        .ok_or(Bad::Shape)
}

/// One message of the page, parsed and checked. Unknown fields are ignored; unknown kinds are refused.
pub fn parse(payload: &str) -> Result<Msg, Bad> {
    if payload.len() > MESSAGE_MAX {
        return Err(Bad::TooBig);
    }
    let v: Value = serde_json::from_str(payload).map_err(|_| Bad::NotJson)?;
    let obj = v.as_object().ok_or(Bad::Shape)?;
    let id = obj
        .get("id")
        .and_then(Value::as_u64)
        .filter(|&n| n > 0 && n < ID_MAX)
        .ok_or(Bad::Shape)?;
    let t = obj.get("t").and_then(Value::as_str).ok_or(Bad::Shape)?;
    let req = match t {
        "get_state" => Req::GetState,
        "most_visited" => Req::MostVisited,
        "report_ready" => Req::ReportReady,
        "widget_save" => Req::WidgetSave(Box::new(ntp_widgets::clean_record(
            obj.get("w").ok_or(Bad::Shape)?,
        ))),
        "widget_delete" => Req::WidgetDelete(wid_of(&v, "wid")?),
        "widget_get" => Req::WidgetGet(wid_of(&v, "wid")?),
        "place_search" => Req::PlaceSearch(text_of(&v, "q", 60)?),
        "wstore_get" => Req::WStoreGet(wid_of(&v, "wid")?),
        "wstore_set" => Req::WStoreSet {
            wid: wid_of(&v, "wid")?,
            key: text_of(&v, "key", 64)?,
            // a value may be empty text; it is a string of at most 64 KB without a limit on characters
            value: {
                let s = v.get("value").and_then(Value::as_str).ok_or(Bad::Shape)?;
                if s.len() > ntp_widgets::STORE_VALUE {
                    return Err(Bad::TooBig);
                }
                s.to_string()
            },
        },
        "wstore_del" => Req::WStoreDel {
            wid: wid_of(&v, "wid")?,
            key: text_of(&v, "key", 64)?,
        },
        "widget_fetch" => Req::WidgetFetch {
            wid: wid_of(&v, "wid")?,
            url: text_of(&v, "url", crate::ntp_fetch::URL_MAX)?,
            body: match obj.get("body") {
                None | Some(Value::Null) => None,
                Some(Value::String(b)) if !b.is_empty() && b.len() <= 4000 => {
                    // a post carries JSON and nothing else
                    if serde_json::from_str::<Value>(b).is_err() {
                        return Err(Bad::Shape);
                    }
                    Some(b.clone())
                }
                Some(_) => return Err(Bad::Shape),
            },
        },
        "widget_image" => Req::WidgetImage {
            wid: wid_of(&v, "wid")?,
            url: text_of(&v, "url", crate::ntp_fetch::URL_MAX)?,
        },
        "widget_place" => Req::WidgetPlace {
            wid: wid_of(&v, "wid")?,
            q: text_of(&v, "q", 60)?,
        },
        "wdata" => Req::WData {
            wid: wid_of(&v, "wid")?,
            what: match obj.get("what").and_then(Value::as_str) {
                Some("top_sites") => Data::TopSites,
                Some("bookmarks") => Data::Bookmarks,
                Some("downloads") => Data::Downloads,
                Some("shop_searches") => Data::ShopSearches,
                Some("system") => Data::System,
                _ => return Err(Bad::Shape),
            },
        },
        "price_read" => Req::PriceRead {
            wid: wid_of(&v, "wid")?,
            url: text_of(&v, "url", crate::ntp_fetch::URL_MAX)?,
            selector: match obj.get("selector") {
                None | Some(Value::Null) => None,
                Some(Value::String(t)) if t.is_empty() => None,
                Some(Value::String(t)) if t.len() <= 120 && no_controls(t) => Some(t.clone()),
                Some(_) => return Err(Bad::Shape),
            },
            force: obj.get("force").and_then(Value::as_bool).unwrap_or(false),
        },
        "feed_read" => Req::FeedRead {
            wid: wid_of(&v, "wid")?,
            url: text_of(&v, "url", crate::ntp_fetch::URL_MAX)?,
        },
        "open_url" => {
            if obj.contains_key("text") {
                Req::Open(Open::Text(text_of(&v, "text", ADDRESS_MAX)?))
            } else {
                Req::Open(Open::Url(text_of(&v, "url", ADDRESS_MAX)?))
            }
        }
        "pick_file" => match obj.get("kind").and_then(Value::as_str) {
            Some("picture") => Req::PickFile(Media::Picture),
            Some("video") => Req::PickFile(Media::Video),
            _ => return Err(Bad::Shape),
        },
        "set_pref" => {
            let k = obj.get("k").and_then(Value::as_str).ok_or(Bad::Shape)?;
            let val = obj.get("v").ok_or(Bad::Shape)?;
            Req::SetPref(match k {
                "wall" => Pref::Wall(clean_wall(val)),
                "layout" => Pref::Layout(ntp_widgets::clean_layout(val)),
                "ui" => Pref::Ui(clean_ui(val)),
                "tile_count" => {
                    let n = val.as_u64().ok_or(Bad::Shape)?;
                    match n {
                        4 | 8 | 12 => Pref::TileCount(n as usize),
                        _ => return Err(Bad::Shape),
                    }
                }
                "tile_op" => Pref::TileOp(match val.get("op").and_then(Value::as_str) {
                    Some(
                        op @ ("hide" | "remove" | "open_tab" | "open_window" | "copy" | "rename"),
                    ) => {
                        let url = text_of(val, "url", ADDRESS_MAX)?;
                        let kind = match val.get("kind").and_then(Value::as_i64) {
                            Some(0) => 0,
                            Some(1) => 1,
                            _ => return Err(Bad::Shape),
                        };
                        match op {
                            "remove" => TileOp::Remove { url, kind },
                            "open_tab" => TileOp::OpenTab { url, kind },
                            "open_window" => TileOp::OpenWindow { url, kind },
                            "copy" => TileOp::CopyLink { url, kind },
                            "rename" => {
                                let name = val
                                    .get("name")
                                    .and_then(Value::as_str)
                                    .filter(|n| n.len() <= 400 && no_controls(n))
                                    .ok_or(Bad::Shape)?
                                    .to_string();
                                TileOp::Rename { url, kind, name }
                            }
                            _ => TileOp::Hide { url, kind },
                        }
                    }
                    Some("unhide") => TileOp::Unhide,
                    Some("add") => TileOp::Add {
                        text: text_of(val, "text", 300)?,
                    },
                    Some("reorder") => TileOp::Reorder {
                        from: index_of(val, "from")?,
                        to: index_of(val, "to")?,
                    },
                    _ => return Err(Bad::Unknown),
                }),
                _ => return Err(Bad::Unknown),
            })
        }
        _ => return Err(Bad::Unknown),
    };
    Ok(Msg { id, req })
}

fn num(v: Option<&Value>, lo: f64, hi: f64, default: f64) -> f64 {
    v.and_then(Value::as_f64)
        .filter(|n| n.is_finite())
        .map_or(default, |n| n.clamp(lo, hi))
}

/// `media/wall-<letters, digits, hyphens>.<ext>`: a file of the profile's media folder by name, never a path.
pub fn media_name_ok(s: &str) -> bool {
    let Some(rest) = s.strip_prefix("media/") else {
        return false;
    };
    let Some((stem, ext)) = rest.rsplit_once('.') else {
        return false;
    };
    matches!(ext, "mp4" | "webm" | "jpg" | "jpeg" | "png" | "webp")
        && !stem.is_empty()
        && stem.len() <= 48
        && stem.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
        && stem
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// A poster: a small JPEG as a data address, and nothing else.
fn poster_ok(s: &str) -> bool {
    const HEAD: &str = "data:image/jpeg;base64,";
    s.len() < 150_000
        && s.strip_prefix(HEAD).is_some_and(|b| {
            b.len() >= 16
                && b.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'+' | b'/' | b'='))
        })
}

/// The wallpaper's settings as the page may keep them: known fields only, numbers clamped, names from closed lists.
/// Anything read back from the disk goes through here too.
pub fn clean_wall(v: &Value) -> Value {
    let kind = v
        .get("kind")
        .and_then(Value::as_str)
        .filter(|k| WALL_KINDS.contains(k))
        .unwrap_or("aurora");
    let palette = v
        .get("palette")
        .and_then(Value::as_str)
        .filter(|k| PALETTES.contains(k))
        .unwrap_or("theme");
    let media = v
        .get("media")
        .and_then(Value::as_str)
        .filter(|m| media_name_ok(m))
        .unwrap_or("");
    let poster = v
        .get("poster")
        .and_then(Value::as_str)
        .filter(|p| poster_ok(p))
        .unwrap_or("");
    json!({
        "kind": kind,
        "palette": palette,
        "speed": num(v.get("speed"), 0.1, 3.0, 1.0),
        "dim": num(v.get("dim"), 0.0, 0.85, 0.18),
        "blur": num(v.get("blur"), 0.0, 24.0, 0.0),
        "still": v.get("still").and_then(Value::as_bool).unwrap_or(false),
        "media": media,
        "poster": poster,
    })
}

/// The page's settings as it may keep them.
pub fn clean_ui(v: &Value) -> Value {
    let flag = |k: &str, d: bool| v.get(k).and_then(Value::as_bool).unwrap_or(d);
    let name: String = v
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("")
        .chars()
        .filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '.' | '\'' | '-'))
        .take(24)
        .collect();
    let size = v
        .get("clockSize")
        .and_then(Value::as_str)
        .filter(|s| CLOCK_SIZES.contains(s))
        .unwrap_or("m");
    json!({
        "greeting": flag("greeting", true),
        "name": name.trim(),
        "h24": flag("h24", false),
        "date": flag("date", true),
        "clock": flag("clock", true),
        "clockSize": size,
        "perf": flag("perf", false),
    })
}

/// The page's saved settings.
#[derive(Clone, Debug, PartialEq)]
pub struct PageState {
    pub wall: Value,
    pub ui: Value,
}

impl Default for PageState {
    fn default() -> Self {
        Self {
            wall: clean_wall(&Value::Null),
            ui: clean_ui(&Value::Null),
        }
    }
}

/// The most the saved file may be (the poster is the bulk of it).
const FILE_MAX: u64 = 1 << 20;

impl PageState {
    /// Reads the file (missing or damaged: the defaults), cleaned.
    pub fn read(file: &Path) -> Self {
        let Ok(f) = std::fs::File::open(file) else {
            return Self::default();
        };
        let Ok(bytes) = fb_guard::read_capped(f, FILE_MAX) else {
            return Self::default();
        };
        let v: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        Self {
            wall: clean_wall(v.get("wall").unwrap_or(&Value::Null)),
            ui: clean_ui(v.get("ui").unwrap_or(&Value::Null)),
        }
    }

    pub fn to_json(&self) -> String {
        json!({ "wall": self.wall, "ui": self.ui }).to_string()
    }

    /// Writes the file whole through a temporary one.
    pub fn save(&self, file: &Path) -> std::io::Result<()> {
        let tmp = file.with_extension("json.tmp");
        std::fs::write(&tmp, self.to_json())?;
        std::fs::rename(&tmp, file)
    }
}

/// Allows at most `max` messages in each `window`: the rest are dropped.
pub struct Limiter {
    window: Duration,
    max: u32,
    start: Option<Instant>,
    seen: u32,
}

impl Limiter {
    pub fn new(max: u32, window: Duration) -> Self {
        Self {
            window,
            max,
            start: None,
            seen: 0,
        }
    }

    pub fn allow(&mut self, now: Instant) -> bool {
        match self.start {
            Some(s) if now.duration_since(s) < self.window => {}
            _ => {
                self.start = Some(now);
                self.seen = 0;
            }
        }
        self.seen += 1;
        self.seen <= self.max
    }
}

/// The JavaScript the app evaluates in the bridge's world to give the page `json` (a reply or a push).
pub fn rx_script(json: &Value) -> Option<String> {
    let text = json.to_string();
    if text.len() > 2_000_000 {
        return None;
    }
    let quoted = serde_json::to_string(&text).ok()?;
    Some(format!(
        "globalThis.__fbNtpRx && globalThis.__fbNtpRx({quoted})"
    ))
}

/// An answer to request `id`.
pub fn answer(id: u64, ok: bool, extra: Value) -> Value {
    let mut m = match extra {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    m.insert("id".into(), json!(id));
    m.insert("ok".into(), json!(ok));
    Value::Object(m)
}

// ---- import of a picture or a video ----

/// What a file's first bytes say it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sniffed {
    Png,
    Jpeg,
    Mp4,
    Webm,
}

impl Sniffed {
    pub fn ext(self) -> &'static str {
        match self {
            Sniffed::Png => "png",
            Sniffed::Jpeg => "jpg",
            Sniffed::Mp4 => "mp4",
            Sniffed::Webm => "webm",
        }
    }
}

/// The kind of a file from its first bytes (never from its name).
pub fn sniff(head: &[u8]) -> Option<Sniffed> {
    if head.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        Some(Sniffed::Png)
    } else if head.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some(Sniffed::Jpeg)
    } else if head.len() >= 12
        && &head[4..8] == b"ftyp"
        && !matches!(
            &head[8..12],
            b"heic" | b"heix" | b"hevc" | b"mif1" | b"avif"
        )
    {
        Some(Sniffed::Mp4)
    } else if head.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]) {
        Some(Sniffed::Webm)
    } else {
        None
    }
}

fn fits(kind: Media, s: Sniffed) -> bool {
    match kind {
        Media::Picture => matches!(s, Sniffed::Png | Sniffed::Jpeg),
        Media::Video => matches!(s, Sniffed::Mp4 | Sniffed::Webm),
    }
}

/// A fresh file name: `wall-` and twelve hex digits.
fn fresh_stem() -> String {
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u128(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos()),
    );
    format!("wall-{:012x}", h.finish() & 0xffff_ffff_ffff)
}

/// Copies the picture or video at `src` into `<profile>\ntp\media\` under a fresh name and returns the page's name
/// for it (`media/wall-....mp4`). The file is checked before anything is kept: a real file (not a device), within the
/// size cap (counted while copying, not only from its length), and its first bytes are the kind asked for. A
/// picture also gets its pixel count checked. The path is never saved; the earlier wallpaper files go, but not `used`
/// (the page's name of the wallpaper set now): the new one may still be turned down by the page.
pub fn import_media(
    src: &Path,
    kind: Media,
    profile: &Path,
    used: Option<&str>,
) -> Result<String, String> {
    let name_bad = src
        .file_name()
        .and_then(|n| n.to_str())
        .is_none_or(fb_guard::is_device_name);
    if name_bad {
        return Err("That file cannot be used.".into());
    }
    let meta = std::fs::metadata(src).map_err(|_| "The file could not be read.".to_string())?;
    if !meta.is_file() {
        return Err("That is not a file.".into());
    }
    let too_big = || {
        format!(
            "That file is too large (up to {} MB).",
            kind.cap() / (1024 * 1024)
        )
    };
    if meta.len() > kind.cap() {
        return Err(too_big());
    }
    let mut file =
        std::fs::File::open(src).map_err(|_| "The file could not be opened.".to_string())?;
    let mut head = [0u8; 16];
    let n = file
        .read(&mut head)
        .map_err(|_| "The file could not be read.".to_string())?;
    let sniffed = sniff(&head[..n])
        .filter(|s| fits(kind, *s))
        .ok_or_else(|| {
            match kind {
                Media::Picture => "Only PNG and JPEG pictures can be used.",
                Media::Video => "Only MP4 (H.264) and WebM videos can be used.",
            }
            .to_string()
        })?;
    let dir = profile.join(DIR).join(MEDIA_DIR);
    std::fs::create_dir_all(&dir).map_err(|_| "The profile folder is not writable.".to_string())?;
    let stem = fresh_stem();
    let final_name = format!("{stem}.{}", sniffed.ext());
    let tmp = dir.join(format!("{stem}.part"));
    let copied = (|| -> std::io::Result<u64> {
        let mut out = std::fs::File::create(&tmp)?;
        out.write_all(&head[..n])?;
        let mut rest = file.take(kind.cap() + 1 - n as u64);
        let more = std::io::copy(&mut rest, &mut out)?;
        out.flush()?;
        Ok(n as u64 + more)
    })();
    let total = match copied {
        Ok(t) => t,
        Err(_) => {
            let _ = std::fs::remove_file(&tmp);
            return Err("The file could not be copied.".into());
        }
    };
    if total > kind.cap() {
        let _ = std::fs::remove_file(&tmp);
        return Err(too_big());
    }
    if kind == Media::Picture {
        // The pixel count, from a decode of the copy (the renderer must not meet a 200 MP picture).
        let ok = std::fs::read(&tmp)
            .ok()
            .is_some_and(|b| crate::newtab_picture::decode(&b).is_ok());
        if !ok {
            let _ = std::fs::remove_file(&tmp);
            return Err("The picture could not be read, or it is too large.".into());
        }
    }
    let dest = dir.join(&final_name);
    if std::fs::rename(&tmp, &dest).is_err() {
        let _ = std::fs::remove_file(&tmp);
        return Err("The file could not be kept.".into());
    }
    let used = used.and_then(|u| u.rsplit('/').next());
    // The earlier wallpaper files go.
    if let Ok(rd) = std::fs::read_dir(&dir) {
        for e in rd.flatten() {
            let p = e.path();
            let old = p
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("wall-") && n != final_name && Some(n) != used);
            if old {
                let _ = std::fs::remove_file(p);
            }
        }
    }
    Ok(format!("{MEDIA_DIR}/{final_name}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msg(v: Value) -> Result<Msg, Bad> {
        parse(&v.to_string())
    }

    #[test]
    fn only_the_page_address_gets_the_bridge() {
        let b = NtpBridge;
        let s = b.script(URL).expect("the page");
        assert!(s.contains(r#"location.origin !== "https://newtab.fbapp.localhost""#));
        assert!(s.contains("window.top !== window"));
        assert!(
            b.script("https://newtab.fbapp.localhost/index.html?perf=1")
                .is_some()
        );
        assert!(
            b.script("https://newtab.fbapp.localhost/index.html#x")
                .is_some()
        );
        for other in [
            "https://newtab.fbapp.localhost/other",
            "https://newtab.fbapp.localhost/",
            "https://newtab.fbapp.localhost/index.html/x",
            "https://newtab.fbapp.localhost.evil.example/",
            "https://evil.example/https://newtab.fbapp.localhost/",
            "http://newtab.fbapp.localhost/",
            "https://newtab.fbapp.localhost:8443/",
            "https://user@newtab.fbapp.localhost/",
            "about:blank",
            "chrome-extension://abc/p.html",
            "",
        ] {
            assert!(b.script(other).is_none(), "{other}");
            assert!(!is_page(other), "{other}");
        }
    }

    #[test]
    fn the_relay_reads_only_the_two_elements() {
        // A widget frame cannot reach these (an opaque origin); the script never reads the page's other state.
        assert!(RELAY.contains("getElementById('fb-tx')"));
        assert!(RELAY.contains("getElementById('fb-rx')"));
        assert!(!RELAY.contains("addEventListener('message'"));
        assert!(!RELAY.contains("eval("));
    }

    #[test]
    fn the_message_list_is_closed() {
        assert_eq!(
            msg(json!({"id":1,"t":"get_state"})).unwrap().req,
            Req::GetState
        );
        assert_eq!(
            msg(json!({"id":2,"t":"most_visited"})).unwrap().req,
            Req::MostVisited
        );
        assert_eq!(
            msg(json!({"id":3,"t":"report_ready","ms":120}))
                .unwrap()
                .req,
            Req::ReportReady
        );
        for bad in [
            "eval",
            "fetch",
            "read_file",
            "set_prefs",
            "",
            "GET_STATE",
            "navigate",
        ] {
            assert_eq!(msg(json!({"id":1,"t":bad})), Err(Bad::Unknown), "{bad}");
        }
        assert_eq!(msg(json!({"t":"get_state"})), Err(Bad::Shape));
        assert_eq!(msg(json!({"id":0,"t":"get_state"})), Err(Bad::Shape));
        assert_eq!(msg(json!({"id":-1,"t":"get_state"})), Err(Bad::Shape));
        assert_eq!(msg(json!({"id":"1","t":"get_state"})), Err(Bad::Shape));
        assert_eq!(msg(json!({"id":1,"t":5})), Err(Bad::Shape));
        assert_eq!(parse("[1,2]"), Err(Bad::Shape));
        assert_eq!(parse("nope"), Err(Bad::NotJson));
        assert_eq!(parse(&"x".repeat(MESSAGE_MAX + 1)), Err(Bad::TooBig));
    }

    #[test]
    fn open_takes_text_or_an_address_within_limits() {
        assert_eq!(
            msg(json!({"id":1,"t":"open_url","text":"rust lang"}))
                .unwrap()
                .req,
            Req::Open(Open::Text("rust lang".into()))
        );
        assert_eq!(
            msg(json!({"id":1,"t":"open_url","url":"https://example.com/"}))
                .unwrap()
                .req,
            Req::Open(Open::Url("https://example.com/".into()))
        );
        assert!(msg(json!({"id":1,"t":"open_url"})).is_err());
        assert!(msg(json!({"id":1,"t":"open_url","text":""})).is_err());
        assert!(msg(json!({"id":1,"t":"open_url","text":"a\nb"})).is_err());
        assert!(msg(json!({"id":1,"t":"open_url","url":"x".repeat(2001)})).is_err());
        assert!(msg(json!({"id":1,"t":"open_url","url":5})).is_err());
    }

    #[test]
    fn pick_file_names_a_kind() {
        assert_eq!(
            msg(json!({"id":1,"t":"pick_file","kind":"video"}))
                .unwrap()
                .req,
            Req::PickFile(Media::Video)
        );
        assert!(msg(json!({"id":1,"t":"pick_file","kind":"exe"})).is_err());
        assert!(msg(json!({"id":1,"t":"pick_file"})).is_err());
        assert_eq!(Media::Video.cap(), 200 * 1024 * 1024);
    }

    #[test]
    fn the_tile_menu_s_ops_need_an_address_and_a_kind() {
        let op = |op: &str, extra: Value| {
            let mut v = json!({"op": op, "url": "https://a.example/", "kind": 0});
            if let (Some(v), Some(e)) = (v.as_object_mut(), extra.as_object()) {
                v.extend(e.clone());
            }
            msg(json!({"id":1,"t":"set_pref","k":"tile_op","v":v}))
        };
        for name in ["open_tab", "open_window", "copy"] {
            assert!(op(name, json!({})).is_ok(), "{name}");
            assert!(op(name, json!({"kind": 2})).is_err(), "{name}");
        }
        assert!(matches!(
            op("rename", json!({"name": ""})).map(|m| m.req),
            Ok(Req::SetPref(Pref::TileOp(TileOp::Rename { .. })))
        ));
        assert!(op("rename", json!({})).is_err());
        assert!(op("rename", json!({"name": "a\nb"})).is_err());
        assert!(op("rename", json!({"name": "x".repeat(401)})).is_err());
    }

    #[test]
    fn set_pref_keys_and_tile_ops_are_closed() {
        assert!(matches!(
            msg(json!({"id":1,"t":"set_pref","k":"tile_count","v":12}))
                .unwrap()
                .req,
            Req::SetPref(Pref::TileCount(12))
        ));
        assert!(msg(json!({"id":1,"t":"set_pref","k":"tile_count","v":13})).is_err());
        assert!(matches!(
            msg(json!({"id":1,"t":"set_pref","k":"tile_op","v":{"op":"remove","url":"https://a.example/","kind":0}}))
                .unwrap()
                .req,
            Req::SetPref(Pref::TileOp(TileOp::Remove { kind: 0, .. }))
        ));
        // The plus tile and made-up kinds are no tile to remove.
        assert!(msg(json!({"id":1,"t":"set_pref","k":"tile_op","v":{"op":"remove","url":"https://a.example/","kind":2}})).is_err());
        assert!(
            msg(json!({"id":1,"t":"set_pref","k":"tile_op","v":{"op":"remove","kind":0}})).is_err()
        );
        assert_eq!(
            msg(json!({"id":1,"t":"set_pref","k":"search","v":1})),
            Err(Bad::Unknown)
        );
        assert_eq!(msg(json!({"id":1,"t":"set_pref","v":1})), Err(Bad::Shape));
        assert!(matches!(
            msg(json!({"id":1,"t":"set_pref","k":"tile_op","v":{"op":"reorder","from":0,"to":3}}))
                .unwrap()
                .req,
            Req::SetPref(Pref::TileOp(TileOp::Reorder { from: 0, to: 3 }))
        ));
        assert!(
            msg(
                json!({"id":1,"t":"set_pref","k":"tile_op","v":{"op":"reorder","from":0,"to":999}})
            )
            .is_err()
        );
        assert!(
            msg(json!({"id":1,"t":"set_pref","k":"tile_op","v":{"op":"reorder","from":-1,"to":2}}))
                .is_err()
        );
        assert_eq!(
            msg(json!({"id":1,"t":"set_pref","k":"tile_op","v":{"op":"format_disk"}})),
            Err(Bad::Unknown)
        );
        assert!(msg(json!({"id":1,"t":"set_pref","k":"tile_op","v":{"op":"hide","url":"https://a.example/","kind":7}})).is_err());
        assert!(matches!(
            msg(json!({"id":1,"t":"set_pref","k":"tile_op","v":{"op":"add","text":"example.com"}}))
                .unwrap()
                .req,
            Req::SetPref(Pref::TileOp(TileOp::Add { .. }))
        ));
    }

    #[test]
    fn a_wall_setting_is_cleaned_on_the_way_in_and_out() {
        let w = clean_wall(
            &json!({"kind":"<script>","palette":"x","speed":99,"dim":-1,"blur":1e9,"media":"../x.mp4","poster":"http://x","extra":1}),
        );
        assert_eq!(w["kind"], "aurora");
        assert_eq!(w["palette"], "theme");
        assert_eq!(w["speed"], 3.0);
        assert_eq!(w["dim"], 0.0);
        assert_eq!(w["blur"], 24.0);
        assert_eq!(w["media"], "");
        assert_eq!(w["poster"], "");
        assert!(w.get("extra").is_none());
        let ok = clean_wall(
            &json!({"kind":"video","media":"media/wall-0123456789ab.mp4","poster":"data:image/jpeg;base64,/9j/4AAQSkZJRgABAQ=="}),
        );
        assert_eq!(ok["kind"], "video");
        assert_eq!(ok["media"], "media/wall-0123456789ab.mp4");
        assert!(
            ok["poster"]
                .as_str()
                .unwrap()
                .starts_with("data:image/jpeg")
        );
        assert_eq!(clean_wall(&json!({"speed": f64::NAN}))["speed"], 1.0);
        for bad in [
            "media/../x.mp4",
            "media/a/b.mp4",
            "/media/x.mp4",
            "media/x.exe",
            "media/.mp4",
            "file:///c:/x.mp4",
            "media/X.mp4",
            "media/a b.mp4",
            "media/a\\b.mp4",
        ] {
            assert!(!media_name_ok(bad), "{bad}");
        }
        assert!(media_name_ok("media/wall-1a2b.webm"));
    }

    #[test]
    fn the_poster_must_be_a_small_jpeg_data_address() {
        assert!(poster_ok("data:image/jpeg;base64,/9j/4AAQSkZJRgABAQ=="));
        assert!(!poster_ok("data:image/svg+xml;base64,PHN2Zz4AAAAAAAAAAAAA"));
        assert!(!poster_ok(
            "data:image/jpeg;base64,<script>alert(1)</script>"
        ));
        assert!(!poster_ok(&format!(
            "data:image/jpeg;base64,{}",
            "A".repeat(150_000)
        )));
        assert!(!poster_ok("https://example.com/p.jpg"));
    }

    #[test]
    fn page_settings_are_cleaned() {
        let u = clean_ui(&json!({"name":"  <b>Max</b>  ","clockSize":"xl","glass":5,"h24":"yes"}));
        assert_eq!(u["name"], "bMaxb");
        assert_eq!(u["clockSize"], "m");
        assert!(u.get("glass").is_none(), "an old key is dropped");
        assert_eq!(u["h24"], false);
        assert_eq!(
            clean_ui(&json!({"name":"x".repeat(100)}))["name"]
                .as_str()
                .unwrap()
                .len(),
            24
        );
        assert_eq!(clean_ui(&Value::Null)["clock"], true);
    }

    #[test]
    fn saved_settings_come_back_cleaned_and_damage_means_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join(PREFS_FILE);
        assert_eq!(PageState::read(&f), PageState::default());
        let s = PageState {
            wall: clean_wall(&json!({"kind":"waves","palette":"ocean"})),
            ..PageState::default()
        };
        s.save(&f).unwrap();
        assert_eq!(PageState::read(&f).wall["kind"], "waves");
        std::fs::write(&f, b"{ not json").unwrap();
        assert_eq!(PageState::read(&f), PageState::default());
        std::fs::write(
            &f,
            br#"{"wall":{"kind":"video","media":"../../etc/passwd"},"ui":{"name":"\u0000x"}}"#,
        )
        .unwrap();
        let r = PageState::read(&f);
        assert_eq!(r.wall["media"], "");
        assert_eq!(r.ui["name"], "x");
        // A file past the cap is not read at all.
        std::fs::write(&f, vec![b' '; (FILE_MAX + 10) as usize]).unwrap();
        assert_eq!(PageState::read(&f), PageState::default());
    }

    #[test]
    fn the_rate_limit_counts_inside_a_window() {
        let mut l = Limiter::new(3, Duration::from_secs(1));
        let t = Instant::now();
        assert!(l.allow(t) && l.allow(t) && l.allow(t));
        assert!(!l.allow(t));
        assert!(!l.allow(t + Duration::from_millis(500)));
        assert!(l.allow(t + Duration::from_millis(1100)));
    }

    #[test]
    fn a_reply_is_a_quoted_script_that_cannot_break_out() {
        let js = rx_script(&answer(
            7,
            true,
            json!({"note":"</script>\"; alert(1); //"}),
        ))
        .unwrap();
        assert!(js.starts_with("globalThis.__fbNtpRx && globalThis.__fbNtpRx(\""));
        // The whole reply is one JSON string literal: the quote inside is escaped.
        let lit = js
            .trim_start_matches("globalThis.__fbNtpRx && globalThis.__fbNtpRx(")
            .trim_end_matches(')');
        let back: String = serde_json::from_str(lit).unwrap();
        let v: Value = serde_json::from_str(&back).unwrap();
        assert_eq!(v["id"], 7);
        assert_eq!(v["ok"], true);
    }

    #[test]
    fn the_widget_messages_are_closed_and_shaped() {
        let manifest = json!({ "id": "my-w", "name": "Mine", "permissions": ["storage"] });
        let Req::WidgetSave(r) =
            msg(json!({"id":1,"t":"widget_save","w":{"manifest":manifest,"html":"<p>","js":"1"}}))
                .unwrap()
                .req
        else {
            panic!("a widget save")
        };
        assert_eq!(r.as_ref().as_ref().unwrap().id, "my-w");
        // a bad manifest still parses: the answer carries the words for why it was refused
        let Req::WidgetSave(bad) =
            msg(json!({"id":2,"t":"widget_save","w":{"manifest":{"id":"X"}}}))
                .unwrap()
                .req
        else {
            panic!("a widget save")
        };
        assert!(bad.is_err());
        assert_eq!(msg(json!({"id":3,"t":"widget_save"})), Err(Bad::Shape));
        assert_eq!(
            msg(json!({"id":4,"t":"widget_delete","wid":"my-w"}))
                .unwrap()
                .req,
            Req::WidgetDelete("my-w".into())
        );
        for wid in ["", "A", "../x", "a b", "x", &"a".repeat(41)] {
            assert_eq!(
                msg(json!({"id":5,"t":"wstore_get","wid":wid})),
                Err(Bad::Shape),
                "{wid}"
            );
        }
        assert_eq!(
            msg(json!({"id":6,"t":"wstore_set","wid":"my-w","key":"k","value":""}))
                .unwrap()
                .req,
            Req::WStoreSet {
                wid: "my-w".into(),
                key: "k".into(),
                value: String::new()
            }
        );
        assert_eq!(
            msg(json!({"id":7,"t":"wstore_set","wid":"my-w","key":"k","value":5})),
            Err(Bad::Shape)
        );
        assert_eq!(
            msg(json!({"id":8,"t":"wstore_set","wid":"my-w","key":"k","value":"x".repeat(70_000)})),
            Err(Bad::TooBig)
        );
        assert_eq!(
            msg(json!({"id":9,"t":"widget_fetch","wid":"my-w","url":"https://a.com/x"}))
                .unwrap()
                .req,
            Req::WidgetFetch {
                wid: "my-w".into(),
                url: "https://a.com/x".into(),
                body: None
            }
        );
        // a post body is JSON of at most 4000 characters
        let Req::WidgetFetch { body, .. } = msg(
            json!({"id":9,"t":"widget_fetch","wid":"my-w","url":"https://a.com/x","body":"{\"a\":1}"}),
        )
        .unwrap()
        .req
        else {
            panic!("a fetch")
        };
        assert_eq!(body.as_deref(), Some("{\"a\":1}"));
        for bad in [
            json!("not json"),
            json!(5),
            json!("x".repeat(4001)),
            json!({"a":1}),
        ] {
            assert_eq!(
                msg(
                    json!({"id":9,"t":"widget_fetch","wid":"my-w","url":"https://a.com/x","body":bad})
                ),
                Err(Bad::Shape)
            );
        }
        // the data kinds and their permissions are a closed list
        for (what, perm) in [
            ("top_sites", "top_sites"),
            ("bookmarks", "bookmarks"),
            ("downloads", "downloads"),
            ("shop_searches", "shop_history"),
            ("system", "system_stats"),
        ] {
            let Req::WData { what: d, .. } =
                msg(json!({"id":20,"t":"wdata","wid":"my-w","what":what}))
                    .unwrap()
                    .req
            else {
                panic!("data")
            };
            assert_eq!(d.perm(), perm);
        }
        for what in ["history", "passwords", "cookies", "", "all"] {
            assert_eq!(
                msg(json!({"id":21,"t":"wdata","wid":"my-w","what":what})),
                Err(Bad::Shape),
                "{what}"
            );
        }
        let Req::PriceRead {
            selector, force, ..
        } = msg(json!({"id":22,"t":"price_read","wid":"my-w","url":"https://a.com/p","selector":"span.price","force":true}))
            .unwrap()
            .req
        else {
            panic!("price")
        };
        assert_eq!((selector.as_deref(), force), (Some("span.price"), true));
        assert_eq!(
            msg(
                json!({"id":23,"t":"price_read","wid":"my-w","url":"https://a.com/p","selector":"x".repeat(121)})
            ),
            Err(Bad::Shape)
        );
        assert!(
            msg(json!({"id":24,"t":"feed_read","wid":"my-w","url":"https://a.com/rss"})).is_ok()
        );
        assert_eq!(
            msg(json!({"id":25,"t":"feed_read","wid":"my-w"})),
            Err(Bad::Shape)
        );
        assert_eq!(
            msg(json!({"id":10,"t":"widget_fetch","wid":"my-w","url":"https://a.com/\nx"})),
            Err(Bad::Shape)
        );
        assert_eq!(
            msg(json!({"id":11,"t":"widget_fetch","wid":"my-w","url":"x".repeat(2001)})),
            Err(Bad::Shape)
        );
        // the layout goes through its own cleaning
        let Req::SetPref(Pref::Layout(l)) = msg(json!({"id":12,"t":"set_pref","k":"layout","v":{"items":[
            {"id":"a","kind":"hero","x":0,"y":0,"w":12,"h":6},{"id":"b","kind":"widget","wid":"../x","x":0,"y":6,"w":4,"h":4}]}}))
            .unwrap()
            .req
        else {
            panic!("a layout")
        };
        assert_eq!(l["items"].as_array().unwrap().len(), 1);
        // there is still no way to evaluate, read a file, or reach another address
        for t in [
            "eval",
            "proxy",
            "read_file",
            "write_file",
            "exec",
            "widget_eval",
            "storage_all",
            "fetch_any",
        ] {
            assert_eq!(msg(json!({"id":13,"t":t})), Err(Bad::Unknown), "{t}");
        }
    }

    #[test]
    fn a_widget_cannot_stand_in_for_the_page() {
        // The page's frame policy has no network and the widget frames are sandboxed without allow-same-origin:
        // the files are checked here so a later edit cannot loosen them without a test failing.
        let html = ASSETS[0].1;
        assert!(html.contains("connect-src 'none'"));
        assert!(!html.contains("allow-same-origin"));
        let widgets = ASSETS[7].1;
        assert!(widgets.contains("sandbox', 'allow-scripts'"));
        assert!(!widgets.contains("allow-same-origin"));
        assert!(!widgets.contains("allow-top-navigation"));
        assert!(!widgets.contains("allow-popups"));
        assert!(!widgets.contains("allow-forms"));
        // the relay never listens to window messages: only the two elements carry requests
        assert!(!RELAY.contains("message"));
    }

    #[test]
    fn the_files_are_in_the_exe_and_written_once() {
        assert_eq!(ASSETS.len(), 14);
        for (name, text) in ASSETS {
            assert!(!text.is_empty(), "{name}");
            assert!(!text.contains('\u{2014}'), "{name}");
        }
        let html = ASSETS[0].1;
        assert!(html.contains("connect-src 'none'"));
        assert!(html.contains("default-src 'none'"));
        assert!(
            !html.contains("http://") && !html.contains("https://"),
            "no remote address in the page"
        );
        let dir = tempfile::tempdir().unwrap();
        let d = write_assets(dir.path()).unwrap();
        assert_eq!(
            std::fs::read_to_string(d.join("app.js")).unwrap(),
            ASSETS[4].1
        );
        assert!(d.join(MEDIA_DIR).is_dir());
        std::fs::write(d.join("app.js"), "old").unwrap();
        write_assets(dir.path()).unwrap();
        assert_eq!(
            std::fs::read_to_string(d.join("app.js")).unwrap(),
            ASSETS[4].1
        );
    }

    #[test]
    fn a_start_reads_no_file_of_its_own_version_and_repairs_one_behind() {
        let profile = tempfile::tempdir().unwrap();
        let d = ready_assets(profile.path()).unwrap();
        let (app, right) = (d.join("app.js"), ASSETS[4].1);
        assert!(d.join(mark()).is_file());
        assert_eq!(std::fs::read_to_string(&app).unwrap(), right);
        // The same size, other bytes: found by the thread, a moment later.
        std::fs::write(&app, "x".repeat(right.len())).unwrap();
        ready_assets(profile.path()).unwrap();
        let t = Instant::now();
        while std::fs::read(&app).is_ok_and(|b| b != right.as_bytes()) {
            assert!(t.elapsed() < Duration::from_secs(20), "never repaired");
            std::thread::sleep(Duration::from_millis(10));
        }
        // Another size, a missing file or another version's marker: written before the answer.
        let whole = || {
            ready_assets(profile.path()).unwrap();
            assert_eq!(std::fs::read_to_string(&app).unwrap(), right);
        };
        std::fs::write(&app, "short").unwrap();
        whole();
        std::fs::remove_file(&app).unwrap();
        whole();
        std::fs::rename(d.join(mark()), d.join("files-old")).unwrap();
        std::fs::write(&app, "x".repeat(right.len())).unwrap();
        whole();
        assert!(!d.join("files-old").exists() && d.join(mark()).is_file());
    }

    #[test]
    fn files_are_told_by_their_first_bytes() {
        assert_eq!(
            sniff(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0]),
            Some(Sniffed::Png)
        );
        assert_eq!(sniff(&[0xFF, 0xD8, 0xFF, 0xE0]), Some(Sniffed::Jpeg));
        assert_eq!(sniff(b"\0\0\0\x20ftypisom\0\0\0\0"), Some(Sniffed::Mp4));
        assert_eq!(sniff(b"\0\0\0\x20ftypheic\0\0\0\0"), None);
        assert_eq!(sniff(&[0x1A, 0x45, 0xDF, 0xA3, 1]), Some(Sniffed::Webm));
        assert_eq!(sniff(b"MZ\x90\0"), None);
        assert_eq!(sniff(b"GIF89a"), None);
        assert_eq!(sniff(b""), None);
    }

    fn mp4_bytes(len: usize) -> Vec<u8> {
        let mut v = b"\0\0\0\x20ftypisom\0\0\x02\0isomiso2".to_vec();
        v.resize(len, 7);
        v
    }

    #[test]
    fn a_video_is_copied_under_a_fresh_name_and_the_old_one_goes() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("holiday.mp4");
        std::fs::write(&src, mp4_bytes(5000)).unwrap();
        let profile = dir.path().join("profile");
        let first = import_media(&src, Media::Video, &profile, None).unwrap();
        assert!(media_name_ok(&first), "{first}");
        assert!(first.ends_with(".mp4"));
        assert_eq!(
            std::fs::read(profile.join(DIR).join(&first)).unwrap().len(),
            5000
        );
        // The path of the original is nowhere in the name.
        assert!(!first.contains("holiday"));
        let second = import_media(&src, Media::Video, &profile, None).unwrap();
        assert_ne!(first, second);
        assert!(!profile.join(DIR).join(&first).exists());
        assert!(profile.join(DIR).join(&second).exists());
        let left: Vec<_> = std::fs::read_dir(profile.join(DIR).join(MEDIA_DIR))
            .unwrap()
            .flatten()
            .collect();
        assert_eq!(left.len(), 1);
        // The wallpaper in use stays until another one is set (the page may turn the new one down).
        let third = import_media(&src, Media::Video, &profile, Some(&second)).unwrap();
        assert!(profile.join(DIR).join(&second).exists());
        assert!(profile.join(DIR).join(&third).exists());
    }

    #[test]
    fn the_wrong_kind_or_a_renamed_program_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let profile = dir.path().join("p");
        let exe = dir.path().join("setup.mp4");
        std::fs::write(&exe, b"MZ\x90\0\x03\0\0\0 not a video").unwrap();
        assert!(
            import_media(&exe, Media::Video, &profile, None)
                .unwrap_err()
                .contains("MP4")
        );
        let vid = dir.path().join("v.mp4");
        std::fs::write(&vid, mp4_bytes(100)).unwrap();
        assert!(
            import_media(&vid, Media::Picture, &profile, None)
                .unwrap_err()
                .contains("PNG")
        );
        assert!(import_media(dir.path(), Media::Video, &profile, None).is_err());
        assert!(import_media(&dir.path().join("none.mp4"), Media::Video, &profile, None).is_err());
        let media = profile.join(DIR).join(MEDIA_DIR);
        let n = std::fs::read_dir(&media).map_or(0, Iterator::count);
        assert_eq!(n, 0, "nothing is kept after a refusal");
    }

    #[test]
    fn a_picture_needs_a_real_decode() {
        let dir = tempfile::tempdir().unwrap();
        let profile = dir.path().join("p");
        let fake = dir.path().join("x.png");
        let mut b = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        b.extend_from_slice(b"junk junk junk junk");
        std::fs::write(&fake, b).unwrap();
        assert!(import_media(&fake, Media::Picture, &profile, None).is_err());
        assert_eq!(
            std::fs::read_dir(profile.join(DIR).join(MEDIA_DIR)).map_or(0, Iterator::count),
            0
        );
    }
}
