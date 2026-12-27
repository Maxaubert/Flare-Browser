//! The window's side of the new tab web page (look N1; the pure parts are in `ntp_page.rs`).
//!
//! The shell hands over the page's messages ([`crate::shell::Shell::take_ntp_inbox`]); each is rate limited, parsed
//! against the closed list and answered through the bridge. The page learns the theme, the motion flags, its settings
//! and its tiles from here, and is told again (a push) when one of them changes. The wallpaper's settings live in
//! `newtab-page.json`; the tiles' choices stay in `settings.json` with the Slint page's (hidden, added, order, count),
//! so the fallback page and this one show the same sites.
//!
//! Nothing about the person leaves the app: no request, no log line holds an address or a name.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use fb_theme::look::Appearance;
use serde_json::{Value, json};
use slint::ComponentHandle;

use crate::ntp_fetch::{self, Cache, Fetched, Rates, Refused};
use crate::ntp_page::{self, Data, Limiter, Media, Msg, Open, PageState, Pref, Req, TileOp};
use crate::ntp_read::{self, PriceGate};
use crate::ntp_widgets::{self, WStore, Widgets};
use crate::shell::{self, UiAct};
use crate::{Ctl, Motion, newtab_prefs, page_look, settings_writer, with_app};

/// Messages a tab may send in a second (a slider sends a few, the page waits a moment between saves).
const RATE: u32 = 60;
/// Tile menu rows that open a tab or a window or write the clipboard, in a second: a person's clicks, no more.
const ACT_RATE: u32 = 4;
/// The largest favicon kept for a tile, in bytes, and how many sites.
const ICON_MAX: usize = fb_store::icons::MAX_ICON;
const ICONS_MAX: usize = 512;

/// The new tab page's state in the window.
pub struct NtpGlue {
    pub state: PageState,
    prefs_file: PathBuf,
    profile: PathBuf,
    e2e: bool,
    limiters: HashMap<String, Limiter>,
    acts: Limiter,
    /// Favicons as PNG data addresses, by site.
    icons: HashMap<String, String>,
    /// The tiles as last pushed: the records', the icons' and the choices' counts of changes.
    tiles_key: Option<(u64, u64, u64)>,
    /// The tiles each tab on the page has (a hash of the message, icons too), so equal ones are not sent again: a
    /// message wakes a suspended tab.
    tiles_given: HashMap<String, u64>,
    /// A file dialog or an import is running.
    picking: bool,
    /// The theme and motion as last given to the pages (text), to see a change.
    pushed: String,
    /// Battery saver is on (looked at every two seconds).
    saver: bool,
    saver_at: Option<Instant>,
    read_saver: fn() -> bool,
    /// The last look at the pushes (every 200 ms at most).
    looked: Option<Instant>,
    /// File dialog requests under `--e2e` (counted, never shown).
    pub dialog_requests: u64,
    /// The grid layout, the widgets the person added and what they stored (look N2).
    pub layout: Value,
    pub widgets: Widgets,
    pub wstore: WStore,
    /// Storage written but not yet on the disk (saved from the tick, so a counter's clicks make one write).
    wstore_dirty: Option<Instant>,
    rates: Rates,
    cache: Cache,
    /// Host fetches running now (at most 4 at a time).
    fetching: u32,
    /// Fetches asked for under `--e2e` (counted, never run).
    pub fetch_requests: u64,
    /// The System widget's look at the PC (the last answer is reused inside a second).
    sys: fb_win::sys_stats::Sampler,
    sys_last: Option<(Instant, fb_win::sys_stats::Stats)>,
    /// When each product page was last read, and which shops asked us to stop (saved).
    price_gate: PriceGate,
    /// Settings asked for a new tab in edit mode: the next page's first state carries it (for ten seconds).
    edit_next: Option<Instant>,
    /// The line under the new tab rows in Settings (what the last button did).
    pub note: String,
}

/// Host fetches at once.
const FETCH_AT_ONCE: u32 = 4;
/// The product pages' rhythm, in the profile.
const PRICE_FILE: &str = "new_tab_price.json";

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0))
}

impl NtpGlue {
    pub fn new(profile: &std::path::Path, e2e: bool) -> Self {
        let prefs_file = profile.join(ntp_page::PREFS_FILE);
        Self {
            state: PageState::read(&prefs_file),
            prefs_file,
            profile: profile.to_path_buf(),
            e2e,
            limiters: HashMap::new(),
            acts: Limiter::new(ACT_RATE, Duration::from_secs(1)),
            icons: HashMap::new(),
            tiles_key: None,
            tiles_given: HashMap::new(),
            picking: false,
            pushed: String::new(),
            saver: false,
            saver_at: None,
            read_saver: fb_win::power::battery_saver,
            looked: None,
            dialog_requests: 0,
            layout: ntp_widgets::read_layout(profile),
            widgets: Widgets::read(profile),
            wstore: WStore::read(profile),
            wstore_dirty: None,
            // 20 a minute for one widget, 60 a minute for all
            rates: Rates::new(Duration::from_secs(60), 20, 60),
            cache: Cache::default(),
            fetching: 0,
            fetch_requests: 0,
            sys: fb_win::sys_stats::Sampler::default(),
            sys_last: None,
            edit_next: None,
            note: String::new(),
            price_gate: PriceGate::from_json(
                &ntp_widgets::read_json(&profile.join(PRICE_FILE), 256 * 1024)
                    .unwrap_or(Value::Null),
                now_secs(),
            ),
        }
    }

    /// Those of `tabs` that do not have the tiles message `body` yet. All of them count as having it from now on.
    fn tiles_owed(&mut self, tabs: &[String], body: &Value) -> Vec<String> {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut h = DefaultHasher::new();
        body.to_string().hash(&mut h);
        let mark = h.finish();
        tabs.iter()
            .filter(|t| self.tiles_given.insert((*t).clone(), mark) != Some(mark))
            .cloned()
            .collect()
    }

    /// The motion flags as the page takes them. Battery saver is read here, at most every two seconds, so the first
    /// page's first answer has it too.
    fn motion(&mut self, reduce: bool, now: Instant) -> Value {
        if self
            .saver_at
            .is_none_or(|t| now.saturating_duration_since(t) >= Duration::from_secs(2))
        {
            self.saver_at = Some(now);
            self.saver = (self.read_saver)();
        }
        json!({ "reduce": reduce, "saver": self.saver })
    }

    /// Forgets the tile icons of every site not in `keep`.
    pub fn keep_icons(&mut self, keep: &std::collections::BTreeSet<String>) {
        self.icons.retain(|h, _| keep.contains(h));
    }

    /// Keeps a site's icon for its tile: PNG bytes only, small, and a bounded number of sites.
    pub fn note_icon(&mut self, host: &str, png: &[u8]) {
        if host.is_empty()
            || png.len() > ICON_MAX
            || !png.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A])
        {
            return;
        }
        if self.icons.len() >= ICONS_MAX
            && !self.icons.contains_key(host)
            && let Some(other) = self.icons.keys().next().cloned()
        {
            // One makes room: the others stay (a tile it was for takes the saved icon).
            self.icons.remove(&other);
        }
        self.icons.insert(host.to_string(), data_url(png));
    }
}

/// A PNG as the page takes it, never a thing it fetches.
fn data_url(png: &[u8]) -> String {
    use base64::Engine as _;
    format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(png)
    )
}

/// `rgba(r,g,b,a)` for a palette colour.
fn css(c: [u8; 4]) -> String {
    format!(
        "rgba({},{},{},{:.3})",
        c[0],
        c[1],
        c[2],
        f64::from(c[3]) / 255.0
    )
}

impl Ctl {
    /// The theme as the page takes it: the name, the side and the tokens it uses.
    pub(crate) fn ntp_theme(&self) -> Value {
        let look = self.theme.look();
        let p = &look.palette;
        let name = match self.theme.appearance {
            Appearance::Dark => "dark",
            Appearance::Oled => "oled",
            Appearance::Light => "light",
            Appearance::Cream => "cream",
            Appearance::Noctua => "noctua",
        };
        json!({
            "name": name,
            "dark": look.dark,
            "tokens": {
                "ground": css(p.ground),
                "groundSolid": css(p.ground_solid),
                "text": css(p.text),
                "textSoft": css(p.text_soft),
                "dim": css(p.dim),
                "dim2": css(p.dim2),
                "accent": css(p.accent),
                "accentHi": css(p.accent_hi),
                "accentInk": css(p.accent_ink),
                "onAccent": css(p.on_accent),
                "surface": css(p.surface),
                "line": css(p.line),
                "hover": css(p.hover),
                "hoverHi": css(p.hover_hi),
                "side": css(p.side),
                "field": css(p.field),
                "danger": css(p.danger),
                "violet": css(p.violet),
                "link": css(p.link),
                "divider": css(p.divider),
                "shadowCard": css(p.shadow_card),
            }
        })
    }

    /// Windows' animation effects are off, or battery saver is on: the page holds still.
    pub(crate) fn ntp_motion(&mut self) -> Value {
        let reduce = self
            .win
            .app
            .upgrade()
            .is_some_and(|a| a.global::<Motion>().get_reduce());
        self.ntp.motion(reduce, Instant::now())
    }

    /// The tiles on show, in the person's order: the sites added first, the most visited after, as the Slint page makes
    /// them. Icons are PNG data addresses the page never fetches.
    fn ntp_tiles(&self) -> Vec<Value> {
        let prefs = &self.win.newtab.prefs;
        let make = |url: &str, title: &str, host: &str, kind: i32| {
            let icon_host = page_look::host_of(url);
            let key = if icon_host.is_empty() {
                title
            } else {
                icon_host.as_str()
            };
            let (r, g, b) = page_look::mark_colour(key);
            let own = if title.trim().is_empty() {
                host.to_string()
            } else {
                title.trim().to_string()
            };
            let named = prefs.names.get(&newtab_prefs::name_key(url, host, kind));
            let label = named.cloned().unwrap_or(own);
            (
                host.to_string(),
                json!({
                    "url": url,
                    "host": host,
                    "label": label,
                    "letter": page_look::monogram(key),
                    "tint": format!("rgb({r},{g},{b})"),
                    // Seen in this run, else saved by an earlier one.
                    "icon": self
                        .ntp
                        .icons
                        .get(&icon_host)
                        .cloned()
                        .or_else(|| self.saved_icons.get(&icon_host).map(|p| data_url(p)))
                        .unwrap_or_default(),
                    "kind": kind,
                }),
            )
        };
        let mut skip = prefs.hidden.clone();
        let mut tiles: Vec<(String, Value)> = Vec::new();
        for url in &prefs.added {
            let host = page_look::host_of(url).to_ascii_lowercase();
            skip.push(host.clone());
            tiles.push(make(url, "", &host, 1));
        }
        let room = prefs.count.saturating_sub(prefs.added.len());
        for t in self.shell.library().tiles(room, &skip) {
            tiles.push(make(&t.url, &t.title, &t.host, 0));
        }
        newtab_prefs::apply_order(tiles, &prefs.order, |t| t.0.clone())
            .into_iter()
            .map(|t| t.1)
            .collect()
    }

    /// The host of the tile with this address and kind, when the page was given one.
    fn ntp_served_host(&self, url: &str, kind: i32) -> Option<String> {
        self.ntp_tiles()
            .iter()
            .find(|t| {
                t.get("url").and_then(Value::as_str) == Some(url)
                    && t.get("kind").and_then(Value::as_i64) == Some(i64::from(kind))
            })
            .and_then(|t| t.get("host").and_then(Value::as_str).map(str::to_string))
    }

    fn ntp_served(&self, url: &str, kind: i32) -> bool {
        self.ntp_served_host(url, kind).is_some()
    }

    fn ntp_tiles_msg(&self, note: &str) -> Value {
        json!({
            "tiles": self.ntp_tiles(),
            "hidden": self.win.newtab.prefs.hidden.len(),
            "count": self.win.newtab.prefs.count,
            "canAdd": self.win.newtab.prefs.added.len() < newtab_prefs::ADDED_MAX,
            "note": note,
        })
    }

    /// What the page needs to draw: the theme, the motion flags, its settings and its tiles (`tiles`, the message).
    fn ntp_state(&mut self, tiles: Value) -> Value {
        let mut m = match tiles {
            Value::Object(m) => m,
            _ => serde_json::Map::new(),
        };
        m.insert("v".into(), json!(1));
        m.insert("theme".into(), self.ntp_theme());
        m.insert("motion".into(), self.ntp_motion());
        m.insert(
            "prefs".into(),
            json!({ "wall": self.ntp.state.wall, "ui": self.ntp.state.ui }),
        );
        m.insert("layout".into(), self.ntp.layout.clone());
        m.insert(
            "widgets".into(),
            Value::Array(self.ntp.widgets.list.iter().map(|r| r.meta()).collect()),
        );
        m.insert(
            "caps".into(),
            json!({
                "picture": format!("{} MB", Media::Picture.cap() / (1024 * 1024)),
                "video": format!("{} MB", Media::Video.cap() / (1024 * 1024)),
            }),
        );
        Value::Object(m)
    }

    fn ntp_send(&mut self, tab: &str, v: &Value) {
        if let Some(js) = ntp_page::rx_script(v) {
            self.shell.ntp_reply(tab, &js);
        }
    }

    /// Gives every tab on the page (but `except`) a push of `what` with `body` merged in.
    fn ntp_push(&mut self, what: &str, body: Value, except: Option<&str>) {
        let mut m = match body {
            Value::Object(m) => m,
            _ => serde_json::Map::new(),
        };
        m.insert("push".into(), json!(what));
        let v = Value::Object(m);
        for tab in self.shell.ntp_tabs() {
            if Some(tab.as_str()) != except {
                self.ntp_send(&tab, &v);
            }
        }
    }

    /// What a widget keeps under `key` changed: the other open pages take it, so that none of them writes its older
    /// copy back.
    fn ntp_push_stored(&mut self, wid: &str, key: &str, except: Option<&str>) {
        let value = self.ntp.wstore.all(wid)[key].clone();
        self.ntp_push(
            "stored",
            json!({ "wid": wid, "key": key, "value": value }),
            except,
        );
    }

    // ---- Settings > New tab: the page's own actions (look N4) ----

    /// "Customize": a new tab on the built-in page, in edit mode (never the person's own new tab address).
    pub(crate) fn ntp_settings_customize(&mut self) {
        self.ntp.edit_next = Some(Instant::now());
        // A page made ahead has its state already and would not open in edit mode.
        self.shell.drop_spare();
        let acts = self.shell.new_builtin_tab();
        self.apply(acts);
    }

    /// "Reset the page": the layout, the widgets the person added, what they stored and the price rhythm go. The
    /// wallpaper, the name and the tiles stay.
    pub(crate) fn ntp_settings_reset(&mut self) {
        self.ntp.layout = ntp_widgets::default_layout();
        self.ntp.widgets.list.clear();
        self.ntp.wstore = WStore::default();
        self.ntp.price_gate = PriceGate::default();
        self.ntp_save_layout();
        self.ntp_save_widgets();
        self.ntp_save_wstore();
        let _ = std::fs::remove_file(self.ntp.profile.join(PRICE_FILE));
        let body = json!({
            "layout": self.ntp.layout,
            "widgets": Vec::<Value>::new(),
        });
        self.ntp_push("stored", json!({ "reset": true }), None);
        self.ntp_push("state", body, None);
        self.shell.spares_stale(None, Instant::now());
        self.ntp.note = "The layout and the widgets are back to the start.".into();
        self.sync();
    }

    /// "Clear price history": every watched product keeps its place and forgets its older prices.
    pub(crate) fn ntp_settings_forget_prices(&mut self) {
        let n = self.ntp.wstore.forget_price_history();
        if n > 0 {
            self.ntp_save_wstore();
            self.ntp_push_stored(ntp_widgets::PRICE_WIDGET, "items", None);
            self.shell.spares_stale(None, Instant::now());
        }
        self.ntp.note = match n {
            0 => "There was no price history to clear.".into(),
            1 => "Cleared 1 older price.".into(),
            n => format!("Cleared {n} older prices."),
        };
        self.sync();
    }

    /// "Clear the shopping searches list": the widget hides what it lists now. Your history is not touched.
    pub(crate) fn ntp_settings_hide_shop(&mut self) {
        self.ntp
            .wstore
            .hide_shop_searches(now_secs().saturating_mul(1000));
        self.ntp_save_wstore();
        self.ntp_push_stored(ntp_widgets::SHOP_WIDGET, "state", None);
        self.shell.spares_stale(None, Instant::now());
        self.ntp.note =
            "The shopping searches list is empty now. Your history is untouched.".into();
        self.sync();
    }

    /// The Settings rows' state.
    pub(crate) fn ntp_settings_widget_count(&self) -> i32 {
        let n = self
            .ntp
            .layout
            .get("items")
            .and_then(Value::as_array)
            .map_or(0, |a| {
                a.iter()
                    .filter(|i| i.get("kind").and_then(Value::as_str) == Some("widget"))
                    .count()
            });
        i32::try_from(n).unwrap_or(0)
    }

    /// The messages the shell collected from the pages.
    pub(crate) fn ntp_pump(&mut self) {
        for (tab, payload) in self.shell.take_ntp_inbox() {
            self.ntp_handle(&tab, &payload);
        }
        // Tabs that closed take their rate limits with them.
        if self.ntp.limiters.len() > 64 {
            let live = self.shell.ntp_tabs();
            self.ntp.limiters.retain(|t, _| live.contains(t));
        }
    }

    fn ntp_handle(&mut self, tab: &str, payload: &str) {
        let now = Instant::now();
        let ok = self
            .ntp
            .limiters
            .entry(tab.to_string())
            .or_insert_with(|| Limiter::new(RATE, Duration::from_secs(1)))
            .allow(now);
        if !ok {
            log::warn!("the new tab page sends too fast: a message was dropped");
            return;
        }
        let Msg { id, req } = match ntp_page::parse(payload) {
            Ok(m) => m,
            Err(bad) => {
                log::warn!("a message of the new tab page was refused ({bad:?})");
                return;
            }
        };
        let acts = matches!(
            req,
            Req::SetPref(Pref::TileOp(
                TileOp::OpenTab { .. } | TileOp::OpenWindow { .. } | TileOp::CopyLink { .. }
            ))
        );
        if acts && !self.ntp.acts.allow(now) {
            log::warn!("the new tab page asks to open or copy too fast: refused");
            return;
        }
        match req {
            Req::GetState => {
                let tiles = self.ntp_tiles_msg("");
                self.ntp.tiles_owed(&[tab.to_string()], &tiles);
                let mut st = self.ntp_state(tiles);
                if self
                    .ntp
                    .edit_next
                    .take()
                    .is_some_and(|t| t.elapsed() < Duration::from_secs(10))
                    && let Value::Object(m) = &mut st
                {
                    m.insert("edit".into(), json!(true));
                }
                let v = ntp_page::answer(id, true, st);
                self.ntp_send(tab, &v);
            }
            Req::MostVisited => {
                // The answer is what is known now; the store's fresh list arrives as a push, if it differs.
                self.shell.ntp_refresh_tiles();
                let tiles = self.ntp_tiles_msg("");
                self.ntp.tiles_owed(&[tab.to_string()], &tiles);
                let v = ntp_page::answer(id, true, tiles);
                self.ntp_send(tab, &v);
            }
            Req::ReportReady => {
                self.shell.ntp_ready(tab);
                let v = ntp_page::answer(id, true, json!({}));
                self.ntp_send(tab, &v);
            }
            Req::Open(open) => {
                let acts = match open {
                    Open::Text(t) => self.shell.ntp_open_text(tab, &t),
                    Open::Url(u) => self.shell.ntp_open_url(tab, &u),
                };
                let v = ntp_page::answer(id, !acts.is_empty(), json!({}));
                self.ntp_send(tab, &v);
                self.apply(acts);
            }
            Req::PickFile(kind) => self.ntp_pick(tab, id, kind),
            Req::WidgetSave(r) => self.ntp_widget_save(tab, id, *r),
            Req::WidgetDelete(wid) => self.ntp_widget_delete(tab, id, &wid),
            Req::WidgetGet(wid) => {
                let v = match self.ntp.widgets.get(&wid) {
                    Some(r) => ntp_page::answer(id, true, json!({ "widget": r.to_json() })),
                    None => ntp_page::answer(id, false, json!({ "note": "No such widget." })),
                };
                self.ntp_send(tab, &v);
            }
            Req::WStoreGet(wid) => {
                let ok = self.ntp.widgets.get(&wid).is_some_and(|r| r.can("storage"));
                let v = if ok {
                    ntp_page::answer(id, true, json!({ "data": self.ntp.wstore.all(&wid) }))
                } else {
                    ntp_page::answer(id, false, json!({ "note": "That widget has no storage." }))
                };
                self.ntp_send(tab, &v);
            }
            Req::WStoreSet { wid, key, value } => {
                let allowed = self.ntp.widgets.get(&wid).is_some_and(|r| r.can("storage"));
                let before = self.ntp.wstore.all(&wid);
                let res = if allowed {
                    self.ntp.wstore.set(&wid, &key, &value)
                } else {
                    Err("That widget has no storage.".to_string())
                };
                if res.is_ok() {
                    self.ntp.wstore_dirty.get_or_insert_with(Instant::now);
                    if self.ntp.wstore.all(&wid) != before {
                        self.shell.spares_stale(Some(tab), Instant::now());
                        self.ntp_push_stored(&wid, &key, Some(tab));
                    }
                }
                self.ntp_answer_result(tab, id, res);
            }
            Req::WStoreDel { wid, key } => {
                if self.ntp.widgets.get(&wid).is_some_and(|r| r.can("storage")) {
                    let before = self.ntp.wstore.all(&wid);
                    self.ntp.wstore.remove(&wid, &key);
                    self.ntp.wstore_dirty.get_or_insert_with(Instant::now);
                    if self.ntp.wstore.all(&wid) != before {
                        self.shell.spares_stale(Some(tab), Instant::now());
                        self.ntp_push_stored(&wid, &key, Some(tab));
                    }
                }
                self.ntp_answer_result(tab, id, Ok(()));
            }
            Req::WidgetFetch { wid, url, body } => {
                self.ntp_widget_fetch(tab, id, &wid, &url, body.as_deref())
            }
            Req::WidgetImage { wid, url } => self.ntp_widget_image(tab, id, &wid, &url),
            Req::WidgetPlace { wid, q } => {
                if self
                    .ntp
                    .widgets
                    .get(&wid)
                    .is_some_and(|r| r.can("location"))
                {
                    self.ntp_place_search(tab, id, &q);
                } else {
                    self.ntp_refuse(tab, id, "That widget may not search places.");
                }
            }
            Req::WData { wid, what } => self.ntp_data(tab, id, &wid, what),
            Req::PriceRead {
                wid,
                url,
                selector,
                force,
            } => self.ntp_price_read(tab, id, &wid, &url, selector, force),
            Req::FeedRead { wid, url } => self.ntp_feed_read(tab, id, &wid, &url),
            Req::PlaceSearch(q) => self.ntp_place_search(tab, id, &q),
            Req::SetPref(pref) => self.ntp_set_pref(tab, id, pref),
        }
    }

    fn ntp_set_pref(&mut self, tab: &str, id: u64, pref: Pref) {
        let mut note = String::new();
        let mut ok = true;
        let tiles = matches!(pref, Pref::TileCount(_) | Pref::TileOp(_));
        match pref {
            Pref::Wall(v) => {
                self.ntp.state.wall = v;
                self.ntp_save();
                let body =
                    json!({ "prefs": { "wall": self.ntp.state.wall, "ui": self.ntp.state.ui } });
                self.ntp_push("state", body, Some(tab));
            }
            Pref::Layout(v) => {
                self.ntp.layout = v;
                self.ntp_save_layout();
                let body = json!({ "layout": self.ntp.layout });
                self.ntp_push("layout", body, Some(tab));
            }
            Pref::Ui(v) => {
                self.ntp.state.ui = v;
                self.ntp_save();
                let body =
                    json!({ "prefs": { "wall": self.ntp.state.wall, "ui": self.ntp.state.ui } });
                self.ntp_push("state", body, Some(tab));
            }
            Pref::TileCount(n) => {
                self.win.newtab.prefs.count = n;
                self.newtab_save();
            }
            Pref::TileOp(op) => match op {
                TileOp::Hide { url, kind } => {
                    if self.win.newtab.prefs.remove_tile(&url, kind) {
                        self.newtab_save();
                        if kind == 1 {
                            self.shell.forget_unkept_icons();
                        }
                    }
                }
                TileOp::Remove { url, kind } => {
                    // The page is not trusted: only a tile it was given may take a bookmark with it.
                    if self.ntp_served(&url, kind) {
                        self.shell.remove_site_bookmarks(&url);
                        if self.win.newtab.prefs.remove_tile(&url, kind) {
                            self.newtab_save();
                            if kind == 1 {
                                self.shell.forget_unkept_icons();
                            }
                        }
                    } else {
                        ok = false;
                    }
                }
                TileOp::OpenTab { url, kind } => {
                    ok = self.ntp_served(&url, kind) && self.shell.tile_open_behind(&url);
                }
                TileOp::OpenWindow { url, kind } => {
                    let acts = if self.ntp_served(&url, kind) {
                        self.shell.tile_open_window(&url)
                    } else {
                        Vec::new()
                    };
                    ok = !acts.is_empty();
                    // After this handler: the new window is made with the controller free.
                    let win = self.win_id;
                    slint::Timer::single_shot(Duration::ZERO, move || {
                        crate::with_win(win, move |c| c.apply(acts))
                    });
                }
                TileOp::CopyLink { url, kind } => {
                    if self.ntp_served(&url, kind)
                        && let Some(url) = shell::from_records(&url)
                    {
                        self.apply(vec![UiAct::CopyText(url)]);
                    } else {
                        ok = false;
                    }
                }
                TileOp::Rename { url, kind, name } => {
                    let host = self.ntp_served_host(&url, kind);
                    if let Some(host) = host {
                        let key = newtab_prefs::name_key(&url, &host, kind);
                        if self.win.newtab.prefs.rename(&key, &name) {
                            self.newtab_save();
                        }
                    } else {
                        ok = false;
                    }
                }
                TileOp::Unhide => {
                    if !self.win.newtab.prefs.hidden.is_empty() {
                        self.win.newtab.prefs.hidden.clear();
                        self.newtab_save();
                    }
                }
                TileOp::Add { text } => match self.win.newtab.prefs.add(&text) {
                    Ok(_) => self.newtab_save(),
                    Err(why) => {
                        ok = false;
                        note = why;
                    }
                },
                TileOp::Reorder { from, to } => {
                    let shown: Vec<String> = self
                        .ntp_tiles()
                        .iter()
                        .filter_map(|t| t.get("host").and_then(Value::as_str).map(str::to_string))
                        .collect();
                    if self.win.newtab.prefs.reorder(&shown, from, to) {
                        self.newtab_save();
                    }
                }
            },
        }
        let v = ntp_page::answer(id, ok, json!({ "note": note }));
        self.ntp_send(tab, &v);
        // The tiles follow the choices at once (every page on the new tab, this one too).
        if tiles {
            self.ntp_push_tiles("");
        }
    }

    fn ntp_answer_result(&mut self, tab: &str, id: u64, res: Result<(), String>) {
        let v = match res {
            Ok(()) => ntp_page::answer(id, true, json!({})),
            Err(note) => ntp_page::answer(id, false, json!({ "note": note })),
        };
        self.ntp_send(tab, &v);
    }

    fn ntp_save_layout(&mut self) {
        let layout = self.ntp.layout.clone();
        let profile = self.ntp.profile.clone();
        settings_writer::later(
            "the new tab layout",
            move || ntp_widgets::save_layout(&profile, &layout).map_err(|e| e.to_string()),
            |_c, _e| {},
        );
    }

    fn ntp_save_widgets(&mut self) {
        let widgets = self.ntp.widgets.clone();
        let profile = self.ntp.profile.clone();
        settings_writer::later(
            "the new tab widgets",
            move || widgets.save(&profile).map_err(|e| e.to_string()),
            |_c, _e| {},
        );
    }

    fn ntp_save_wstore(&mut self) {
        self.ntp.wstore_dirty = None;
        let store = self.ntp.wstore.clone();
        let profile = self.ntp.profile.clone();
        settings_writer::later(
            "the new tab widgets' storage",
            move || store.save(&profile).map_err(|e| e.to_string()),
            |_c, _e| {},
        );
    }

    /// An install or a change of a widget: the record was checked while the message was read.
    fn ntp_widget_save(&mut self, tab: &str, id: u64, rec: Result<ntp_widgets::Record, String>) {
        let res = rec.and_then(|r| self.ntp.widgets.put(r));
        if res.is_ok() {
            self.ntp_save_widgets();
            let body = json!({ "widgets": self.ntp.widgets.list.iter().map(|r| r.meta()).collect::<Vec<_>>() });
            self.ntp_push("widgets", body, Some(tab));
        }
        self.ntp_answer_result(tab, id, res);
    }

    fn ntp_widget_delete(&mut self, tab: &str, id: u64, wid: &str) {
        if self.ntp.widgets.remove(wid) {
            self.ntp.wstore.drop_widget(wid);
            self.ntp_save_widgets();
            self.ntp_save_wstore();
            let body = json!({ "widgets": self.ntp.widgets.list.iter().map(|r| r.meta()).collect::<Vec<_>>() });
            self.ntp_push("widgets", body, Some(tab));
        }
        self.ntp_answer_result(tab, id, Ok(()));
    }

    /// A widget's fetch: only for a widget with the approved `host_fetch` permission and an approved host, rate
    /// limited, cached for a minute, run on a thread (the page is answered when it ends). Nothing about the person
    /// is in the request: the address the widget chose, a polite User-Agent, no cookies.
    fn ntp_widget_fetch(&mut self, tab: &str, id: u64, wid: &str, url: &str, body: Option<&str>) {
        let Some(rec) = self.ntp.widgets.get(wid).filter(|r| r.can("host_fetch")) else {
            self.ntp_refuse(tab, id, "That widget may not fetch.");
            return;
        };
        let hosts = rec.hosts.clone();
        match body {
            None => self.ntp_run_fetch(tab, id, wid, url, hosts, Self::fetch_answer),
            Some(b) => {
                // A post is never cached and counts like any other request.
                let target = match ntp_fetch::check_url(url, &hosts) {
                    Ok(t) => t.url,
                    Err(r) => return self.ntp_refuse(tab, id, &r.words()),
                };
                let b = b.to_string();
                self.ntp_job(tab, id, wid, move || {
                    let ask = ntp_fetch::Ask {
                        body: Some(&b),
                        ..ntp_fetch::Ask::default()
                    };
                    Self::fetch_answer(id, ntp_fetch::fetch_ask(&target, &hosts, &ask))
                });
            }
        }
    }

    fn ntp_refuse(&mut self, tab: &str, id: u64, note: &str) {
        let v = ntp_page::answer(id, false, json!({ "note": note }));
        self.ntp_send(tab, &v);
    }

    /// Runs `work` on a thread (a network read) and sends its answer. Rate limited and at most four at once; under
    /// `--e2e` nothing runs.
    fn ntp_job(
        &mut self,
        tab: &str,
        id: u64,
        wid: &str,
        work: impl FnOnce() -> Value + Send + 'static,
    ) {
        self.ntp_job_then(tab, id, wid, work, |_, _| {});
    }

    fn ntp_job_then(
        &mut self,
        tab: &str,
        id: u64,
        wid: &str,
        work: impl FnOnce() -> Value + Send + 'static,
        after: impl FnOnce(&mut Self, &Value) + Send + 'static,
    ) {
        if self.ntp.e2e {
            self.ntp.fetch_requests += 1;
            return self.ntp_refuse(tab, id, "No network under test.");
        }
        let now = Instant::now();
        if self.ntp.fetching >= FETCH_AT_ONCE || !self.ntp.rates.allow(wid, now) {
            return self.ntp_refuse(tab, id, &Refused::RateLimited.words());
        }
        self.ntp.fetching += 1;
        let tab_s = tab.to_string();
        let started = std::thread::Builder::new()
            .name("fb-ntp-read".into())
            .spawn({
                let tab_s = tab_s.clone();
                move || {
                    // A panic in the work must still free its place among the four.
                    let v = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work))
                        .unwrap_or_else(|_| {
                            log::error!("a read for a widget panicked");
                            ntp_page::answer(id, false, json!({ "note": "The request failed." }))
                        });
                    let _ = slint::invoke_from_event_loop(move || {
                        with_app(move |c| {
                            c.ntp.fetching = c.ntp.fetching.saturating_sub(1);
                            after(c, &v);
                            c.ntp_send(&tab_s, &v);
                        });
                    });
                }
            });
        if started.is_err() {
            self.ntp.fetching -= 1;
            self.ntp_refuse(tab, id, "The request failed: no thread.");
        }
    }

    /// A picture for a widget: an approved host, a signature check, 1 MB at most, handed back as a `data:` address.
    fn ntp_widget_image(&mut self, tab: &str, id: u64, wid: &str, url: &str) {
        let Some(rec) = self.ntp.widgets.get(wid).filter(|r| r.can("host_fetch")) else {
            return self.ntp_refuse(tab, id, "That widget may not fetch.");
        };
        let hosts = rec.hosts.clone();
        let target = match ntp_fetch::check_url(url, &hosts) {
            Ok(t) => t.url,
            Err(r) => return self.ntp_refuse(tab, id, &r.words()),
        };
        self.ntp_job(tab, id, wid, move || {
            use base64::Engine as _;
            let ask = ntp_fetch::Ask {
                accept: Some("image/jpeg, image/png, image/webp"),
                ..ntp_fetch::Ask::default()
            };
            match ntp_fetch::fetch_raw(&target, ntp_fetch::Scope::Hosts(&hosts), &ask) {
                Err(e) => ntp_page::answer(id, false, json!({ "note": e.words() })),
                Ok(r) if !(200..300).contains(&r.status) => ntp_page::answer(
                    id,
                    false,
                    json!({ "note": Refused::Status(r.status).words() }),
                ),
                Ok(r) => {
                    let mime = if r.body.starts_with(&[0x89, b'P', b'N', b'G']) {
                        "image/png"
                    } else if r.body.starts_with(&[0xFF, 0xD8, 0xFF]) {
                        "image/jpeg"
                    } else if r.body.len() > 12
                        && &r.body[..4] == b"RIFF"
                        && &r.body[8..12] == b"WEBP"
                    {
                        "image/webp"
                    } else {
                        return ntp_page::answer(
                            id,
                            false,
                            json!({ "note": "That is not a picture." }),
                        );
                    };
                    let data = base64::engine::general_purpose::STANDARD.encode(&r.body);
                    ntp_page::answer(
                        id,
                        true,
                        json!({ "dataUrl": format!("data:{mime};base64,{data}") }),
                    )
                }
            }
        });
    }

    /// One kind of the browser's own data for a widget that was given its permission. Read only; capped.
    fn ntp_data(&mut self, tab: &str, id: u64, wid: &str, what: Data) {
        if !self
            .ntp
            .widgets
            .get(wid)
            .is_some_and(|r| r.can(what.perm()))
        {
            return self.ntp_refuse(tab, id, "That widget may not look at this.");
        }
        let body = match what {
            Data::TopSites => {
                let tiles: Vec<Value> = self
                    .ntp_tiles()
                    .into_iter()
                    .take(12)
                    .map(|mut t| {
                        // a big icon is left out: the widget draws a letter instead
                        if t["icon"].as_str().is_some_and(|i| i.len() > 14_000) {
                            t["icon"] = json!("");
                        }
                        t
                    })
                    .collect();
                json!({ "tiles": tiles })
            }
            Data::Bookmarks => {
                let mut items = Vec::new();
                if let Some(b) = self.shell.library().bookmarks() {
                    for m in b.children(None).into_iter().take(120) {
                        let mut o = json!({ "title": ntp_text(&m.title, 120), "url": m.url, "folder": m.folder });
                        if m.folder {
                            let kids: Vec<Value> = b
                                .children(Some(m.id))
                                .into_iter()
                                .filter(|k| !k.folder)
                                .take(60)
                                .map(|k| json!({ "title": ntp_text(&k.title, 120), "url": k.url }))
                                .collect();
                            o["children"] = Value::Array(kids);
                        }
                        items.push(o);
                    }
                }
                let items = Value::Array(items)
                    .as_array()
                    .map(|l| {
                        l.iter()
                            .filter(|i| {
                                i["folder"].as_bool() == Some(true)
                                    || i["url"].as_str().is_some_and(crate::shell::recordable)
                            })
                            .cloned()
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default();
                json!({ "items": items })
            }
            Data::Downloads => {
                let items: Vec<Value> = self
                    .shell
                    .downloads()
                    .items_for(crate::downloads::Shown::Normal)
                    .take(12)
                    .map(|i| {
                        let size = i.total.unwrap_or(i.received);
                        json!({
                            "name": ntp_text(&i.file(), 120),
                            "state": i.status.word().split(':').next().unwrap_or("").to_string(),
                            "fraction": i.fraction(),
                            "size": crate::downloads::size_text(size),
                            "ended": i.ended,
                            "host": page_look::host_of(&i.url),
                        })
                    })
                    .collect();
                json!({ "items": items })
            }
            Data::ShopSearches => {
                self.shell.ntp_ask_shop();
                let (rows, loaded) = self.shell.library().shop_rows();
                let list: Vec<Value> = ntp_read::shop_searches(rows, 30)
                    .into_iter()
                    .map(|s| json!({ "term": s.term, "shop": s.shop, "host": s.host, "open": s.open, "at": s.at }))
                    .collect();
                json!({ "searches": list, "loaded": loaded })
            }
            Data::System => {
                let now = Instant::now();
                let stats = match self.ntp.sys_last {
                    Some((t, s)) if now.duration_since(t) < Duration::from_millis(900) => s,
                    _ => {
                        let s = self.ntp.sys.look();
                        self.ntp.sys_last = Some((now, s));
                        s
                    }
                };
                json!({
                    "cpu": stats.cpu,
                    "memUsed": stats.mem_used,
                    "memTotal": stats.mem_total,
                    "diskFree": stats.disk_free,
                    "diskTotal": stats.disk_total,
                    "battery": stats.battery,
                    "plugged": stats.plugged,
                    "uptime": stats.uptime,
                })
            }
        };
        let v = ntp_page::answer(id, true, body);
        self.ntp_send(tab, &v);
    }

    /// Price Watch: one product page the person chose. Public https only (the same address rules as every fetch),
    /// FINN refused, `robots.txt` asked first and kept to, once in six hours for one address, a day's rest for a shop
    /// that said 403 or 429, no cookies and no login, a 1 MB page at most. Only the price, its currency and a title
    /// come back.
    fn ntp_price_read(
        &mut self,
        tab: &str,
        id: u64,
        wid: &str,
        url: &str,
        selector: Option<String>,
        force: bool,
    ) {
        let Some(rec) = self.ntp.widgets.get(wid).filter(|r| r.can("price_watch")) else {
            return self.ntp_refuse(tab, id, "That widget may not read prices.");
        };
        // Only the shipped Price Watch reads any public shop; a custom widget reaches its approved hosts only.
        let reach = rec.read_reach();
        if reach.as_ref().is_some_and(Vec::is_empty) {
            return self.ntp_refuse(tab, id, "This widget needs a host list to fetch.");
        }
        let target = match ntp_fetch::check_url_in(url, ntp_fetch::scope_of(&reach)) {
            Ok(t) => t,
            Err(r) => return self.ntp_refuse(tab, id, &r.words()),
        };
        let host = target.host.clone();
        if host == "finn.no" || host.ends_with(".finn.no") {
            return self.ntp_refuse(
                tab,
                id,
                "FINN does not allow automatic reading of its pages, so Flare does not do it.",
            );
        }
        if let Some(s) = selector.as_deref()
            && ntp_read::parse_selector(s).is_none()
        {
            return self.ntp_refuse(
                tab,
                id,
                "That selector is not one Flare reads (a tag, .class, #id, [attr=value]).",
            );
        }
        let now = now_secs();
        if let Err(w) = self.ntp.price_gate.check(&target.url, &host, force, now) {
            let v = ntp_page::answer(
                id,
                true,
                json!({ "throttled": true, "blocked": w.blocked, "waitSecs": w.secs }),
            );
            return self.ntp_send(tab, &v);
        }
        let warn = if host.contains("amazon.") {
            "amazon"
        } else if host.contains("prisjakt.") {
            "prisjakt"
        } else {
            ""
        };
        let page = target.url.clone();
        self.ntp_job_then(
            tab,
            id,
            wid,
            move || {
                price_work(
                    id,
                    &page,
                    &host_of_target(&page),
                    selector.as_deref(),
                    warn,
                    &reach,
                )
            },
            move |c, v| {
                let t = now_secs();
                if v.get("blocked").and_then(Value::as_bool) == Some(true) {
                    c.ntp.price_gate.blocked(&host_of_target(&target.url), t);
                } else if v.get("ok").and_then(Value::as_bool) == Some(true) {
                    c.ntp.price_gate.done(&target.url, t);
                }
                let gate = c.ntp.price_gate.to_json().to_string();
                let file = c.ntp.profile.join(PRICE_FILE);
                settings_writer::later(
                    "the price watch rhythm",
                    move || ntp_widgets::write_atomic(&file, &gate).map_err(|e| e.to_string()),
                    |_c, _e| {},
                );
            },
        );
    }

    /// The news feed widget: one feed address the person chose.
    fn ntp_feed_read(&mut self, tab: &str, id: u64, wid: &str, url: &str) {
        let Some(rec) = self.ntp.widgets.get(wid).filter(|r| r.can("feeds")) else {
            return self.ntp_refuse(tab, id, "That widget may not read feeds.");
        };
        // Only the shipped news widget reads any public feed; a custom widget reaches its approved hosts only.
        let reach = rec.read_reach();
        if reach.as_ref().is_some_and(Vec::is_empty) {
            return self.ntp_refuse(tab, id, "This widget needs a host list to fetch.");
        }
        let target = match ntp_fetch::check_url_in(url, ntp_fetch::scope_of(&reach)) {
            Ok(t) => t.url,
            Err(r) => return self.ntp_refuse(tab, id, &r.words()),
        };
        self.ntp_job(tab, id, wid, move || {
            let ask = ntp_fetch::Ask {
                accept: Some("application/rss+xml, application/atom+xml, application/xml, text/xml, */*;q=0.5"),
                ..ntp_fetch::Ask::default()
            };
            match ntp_fetch::fetch_raw(&target, ntp_fetch::scope_of(&reach), &ask) {
                Err(e) => ntp_page::answer(id, false, json!({ "note": e.words() })),
                Ok(r) if !(200..300).contains(&r.status) => ntp_page::answer(
                    id,
                    false,
                    json!({ "note": Refused::Status(r.status).words() }),
                ),
                Ok(r) => {
                    let text = String::from_utf8_lossy(&r.body);
                    let (title, items) = ntp_read::parse_feed(&text, 30);
                    if items.is_empty() {
                        return ntp_page::answer(id, false, json!({ "note": "No stories found in that feed." }));
                    }
                    let items: Vec<Value> = items
                        .into_iter()
                        .map(|i| json!({ "title": i.title, "link": i.link, "date": i.date }))
                        .collect();
                    ntp_page::answer(id, true, json!({ "title": title, "items": items }))
                }
            }
        });
    }

    /// The shared part: checks, rate, cache, thread. `deliver` shapes the answer from the fetch result.
    fn ntp_run_fetch(
        &mut self,
        tab: &str,
        id: u64,
        wid: &str,
        url: &str,
        hosts: Vec<String>,
        deliver: fn(u64, Result<Fetched, Refused>) -> Value,
    ) {
        let now = Instant::now();
        let fail = |c: &mut Self, r: Refused| {
            let v = ntp_page::answer(id, false, json!({ "note": r.words() }));
            c.ntp_send(tab, &v);
        };
        let target = match ntp_fetch::check_url(url, &hosts) {
            Ok(t) => t,
            Err(r) => return fail(self, r),
        };
        if let Some(hit) = self.ntp.cache.get(wid, &target.url, now) {
            let v = deliver(id, Ok(hit));
            self.ntp_send(tab, &v);
            return;
        }
        if self.ntp.e2e {
            self.ntp.fetch_requests += 1;
            let v = ntp_page::answer(id, false, json!({ "note": "No network under test." }));
            self.ntp_send(tab, &v);
            return;
        }
        if self.ntp.fetching >= FETCH_AT_ONCE || !self.ntp.rates.allow(wid, now) {
            return fail(self, Refused::RateLimited);
        }
        self.ntp.fetching += 1;
        let (tab_s, wid_s) = (tab.to_string(), wid.to_string());
        let started = std::thread::Builder::new()
            .name("fb-ntp-fetch".into())
            .spawn({
                let (tab_s, wid_s, url_s) = (tab_s.clone(), wid_s.clone(), target.url.clone());
                move || {
                    let result = ntp_fetch::fetch(&url_s, &hosts);
                    let _ = slint::invoke_from_event_loop(move || {
                        with_app(move |c| {
                            c.ntp_fetched(&tab_s, id, &wid_s, &url_s, result, deliver)
                        });
                    });
                }
            });
        if started.is_err() {
            self.ntp.fetching -= 1;
            fail(self, Refused::Failed("no thread"));
        }
    }

    fn ntp_fetched(
        &mut self,
        tab: &str,
        id: u64,
        wid: &str,
        url: &str,
        result: Result<Fetched, Refused>,
        deliver: fn(u64, Result<Fetched, Refused>) -> Value,
    ) {
        self.ntp.fetching = self.ntp.fetching.saturating_sub(1);
        if let Ok(f) = &result {
            self.ntp.cache.put(wid, url, f.clone(), Instant::now());
        }
        let v = deliver(id, result);
        self.ntp_send(tab, &v);
    }

    fn fetch_answer(id: u64, r: Result<Fetched, Refused>) -> Value {
        match r {
            Ok(f) => ntp_page::answer(
                id,
                true,
                json!({ "status": f.status, "ctype": f.ctype, "text": f.text }),
            ),
            Err(e) => ntp_page::answer(id, false, json!({ "note": e.words() })),
        }
    }

    /// The weather's place: the city the person typed goes to the geocoder (Open-Meteo) and nothing else leaves.
    fn ntp_place_search(&mut self, tab: &str, id: u64, q: &str) {
        let mut u = match url::Url::parse("https://geocoding-api.open-meteo.com/v1/search") {
            Ok(u) => u,
            Err(_) => return,
        };
        u.query_pairs_mut()
            .append_pair("name", q.trim())
            .append_pair("count", "6")
            .append_pair("language", "en")
            .append_pair("format", "json");
        let hosts = vec!["geocoding-api.open-meteo.com".to_string()];
        self.ntp_run_fetch(tab, id, "place", u.as_str(), hosts, Self::place_answer);
    }

    fn place_answer(id: u64, r: Result<Fetched, Refused>) -> Value {
        let list = match r {
            Ok(f) => serde_json::from_str::<Value>(&f.text).unwrap_or(Value::Null),
            Err(e) => return ntp_page::answer(id, false, json!({ "note": e.words() })),
        };
        let mut out = Vec::new();
        for r in list
            .get("results")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .take(6)
        {
            let name = r.get("name").and_then(Value::as_str).unwrap_or("");
            let admin = r.get("admin1").and_then(Value::as_str).unwrap_or("");
            let country = r.get("country").and_then(Value::as_str).unwrap_or("");
            let label = [name, admin, country]
                .iter()
                .filter(|s| !s.is_empty())
                .copied()
                .collect::<Vec<_>>()
                .join(", ");
            let p = ntp_widgets::clean_place(Some(&json!({
                "name": label,
                "lat": r.get("latitude"),
                "lon": r.get("longitude"),
            })));
            if !p.is_null() {
                out.push(p);
            }
        }
        ntp_page::answer(id, true, json!({ "places": out }))
    }

    /// Every page on the new tab gets the tiles again, also those that have them (a person's action is answered).
    pub(crate) fn ntp_push_tiles(&mut self, note: &str) {
        let body = self.ntp_tiles_msg(note);
        self.ntp.tiles_key = Some(self.ntp_key());
        self.ntp.tiles_owed(&self.shell.ntp_tabs(), &body);
        self.ntp_push("tiles", body, None);
    }

    fn ntp_key(&self) -> (u64, u64, u64) {
        (
            self.shell.library().generation(),
            self.site_icons_gen,
            self.win.newtab.prefs_gen,
        )
    }

    /// Saves the page's own settings on the writer's thread.
    fn ntp_save(&mut self) {
        let state = self.ntp.state.clone();
        let file = self.ntp.prefs_file.clone();
        settings_writer::later(
            "the new tab page's settings",
            move || state.save(&file).map_err(|e| e.to_string()),
            |_c, _e| {},
        );
    }

    /// The file dialog (a picture or a video) on a thread, then the import on it; the answer comes back through the
    /// event loop. Under `--e2e` nothing opens: the request is counted and answered as cancelled.
    fn ntp_pick(&mut self, tab: &str, id: u64, kind: Media) {
        if self.ntp.picking {
            let v = ntp_page::answer(
                id,
                false,
                json!({ "note": "A file is being chosen already." }),
            );
            self.ntp_send(tab, &v);
            return;
        }
        if self.ntp.e2e {
            self.ntp.dialog_requests += 1;
            let v = ntp_page::answer(id, false, json!({ "cancelled": true }));
            self.ntp_send(tab, &v);
            return;
        }
        self.ntp.picking = true;
        let (owner, profile, tab) = (self.win.hwnd, self.ntp.profile.clone(), tab.to_string());
        let used = self.ntp.state.wall["media"].as_str().map(str::to_string);
        let started = std::thread::Builder::new()
            .name("fb-ntp-pick".into())
            .spawn({
                let tab = tab.clone();
                move || {
                    let picked = match kind {
                        Media::Picture => fb_win::file_dialog::pick_picture(owner),
                        Media::Video => fb_win::file_dialog::pick_video(owner),
                    };
                    let result =
                        picked.map(|p| ntp_page::import_media(&p, kind, &profile, used.as_deref()));
                    // The event loop may be gone (a quit): then nobody is waiting for the answer.
                    let _ = slint::invoke_from_event_loop(move || {
                        with_app(move |c| {
                            // The dialog's page may be in another window than the one used last.
                            if let Some(win) = c.shell.window_of(&tab)
                                && c.select(win)
                            {
                                c.ntp_picked(&tab, id, result);
                            }
                        });
                    });
                }
            });
        if started.is_err() {
            self.ntp.picking = false;
            let v = ntp_page::answer(
                id,
                false,
                json!({ "note": "The file dialog could not start." }),
            );
            self.ntp_send(&tab, &v);
        }
    }

    fn ntp_picked(&mut self, tab: &str, id: u64, result: Option<Result<String, String>>) {
        self.ntp.picking = false;
        let v = match result {
            None => ntp_page::answer(id, false, json!({ "cancelled": true })),
            Some(Ok(media)) => ntp_page::answer(id, true, json!({ "media": media })),
            Some(Err(note)) => ntp_page::answer(id, false, json!({ "note": note })),
        };
        self.ntp_send(tab, &v);
    }

    /// Every 50 ms: battery saver, and the pushes for a theme, a motion flag or a tile list that changed.
    pub(crate) fn ntp_tick(&mut self) {
        let now = Instant::now();
        if self
            .ntp
            .wstore_dirty
            .is_some_and(|t| now.duration_since(t) >= Duration::from_millis(400))
        {
            self.ntp_save_wstore();
        }
        let tabs = self.shell.ntp_tabs();
        // A tab that left the page may come back to a kept one with old tiles: it is owed them again.
        self.ntp.tiles_given.retain(|t, _| tabs.contains(t));
        if tabs.is_empty() {
            return;
        }
        if self
            .ntp
            .looked
            .is_some_and(|t| now.duration_since(t) < Duration::from_millis(200))
        {
            return;
        }
        self.ntp.looked = Some(now);
        let theme = self.ntp_theme();
        let motion = self.ntp_motion();
        let look = format!("{theme}{motion}");
        if look != self.ntp.pushed {
            let first = self.ntp.pushed.is_empty();
            self.ntp.pushed = look;
            // The first look only records: a page that has just asked got the same in its answer.
            if !first {
                self.ntp_push("state", json!({ "theme": theme, "motion": motion }), None);
            }
        }
        // The counts move on every key typed in the address bar too: only tiles that differ are sent.
        let key = self.ntp_key();
        if self.ntp.tiles_key != Some(key) {
            self.ntp.tiles_key = Some(key);
            let mut body = self.ntp_tiles_msg("");
            let owed = self.ntp.tiles_owed(&tabs, &body);
            body["push"] = json!("tiles");
            for tab in owed {
                self.ntp_send(&tab, &body);
            }
        }
    }
}

/// A text from the browser's own records, as a widget gets it: no control characters, cut to `max` characters.
fn ntp_text(s: &str, max: usize) -> String {
    s.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(max)
        .collect::<String>()
        .trim()
        .to_string()
}

fn host_of_target(url: &str) -> String {
    url::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_ascii_lowercase))
        .unwrap_or_default()
}

/// The page read for Price Watch (on a thread): `robots.txt` first, then the page, then the price in it.
fn price_work(
    id: u64,
    page: &str,
    host: &str,
    selector: Option<&str>,
    warn: &str,
    reach: &Option<Vec<String>>,
) -> Value {
    use ntp_fetch::{Ask, fetch_raw, scope_of};
    let fail = |note: &str| ntp_page::answer(id, false, json!({ "note": note }));
    let path = url::Url::parse(page).ok().map_or_else(String::new, |u| {
        let mut p = u.path().to_string();
        if let Some(q) = u.query() {
            p.push('?');
            p.push_str(q);
        }
        p
    });
    let robots_url = format!("https://{host}/robots.txt");
    let robots_ask = Ask {
        accept: Some("text/plain"),
        cap: Some(300_000),
        ..Ask::default()
    };
    match fetch_raw(&robots_url, scope_of(reach), &robots_ask) {
        Ok(r) if (200..300).contains(&r.status) => {
            let text = String::from_utf8_lossy(&r.body);
            if !ntp_read::robots_allows(&text, "FlareBrowser", &path) {
                return fail(
                    "That shop's robots.txt asks programs not to read this page, so Flare does not.",
                );
            }
        }
        // a missing file allows (RFC 9309); a server error means the shop cannot say: leave it alone
        Ok(r) if r.status >= 500 => {
            return fail("That shop did not answer for robots.txt: try later.");
        }
        Ok(_) => {}
        // a robots file over the cap is a refusal to be read whole: do not guess
        Err(ntp_fetch::Refused::TooBig) => {
            return fail("That shop's robots.txt is too big to read.");
        }
        Err(e) => return fail(&e.words()),
    }
    let ask = Ask {
        accept: Some("text/html, application/xhtml+xml"),
        ..Ask::default()
    };
    let r = match fetch_raw(page, scope_of(reach), &ask) {
        Ok(r) => r,
        Err(ntp_fetch::Refused::TooBig) => {
            return fail("That page is too big to read (over 1 MB).");
        }
        Err(e) => return fail(&e.words()),
    };
    if matches!(r.status, 403 | 429) {
        let mut v =
            fail("The shop refused (it may block programs). Flare will leave it alone for a day.");
        v["blocked"] = json!(true);
        return v;
    }
    if !(200..300).contains(&r.status) {
        return fail(&Refused::Status(r.status).words());
    }
    let html = String::from_utf8_lossy(&r.body);
    match ntp_read::find_price(&html, selector) {
        Some(p) => ntp_page::answer(
            id,
            true,
            json!({
                "price": p.amount,
                "currency": p.currency,
                "title": p.title,
                "source": p.source,
                "warn": warn,
            }),
        ),
        None => fail("No price found on that page. Try a selector for the price (Options)."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_icon_at_the_cap_drops_one_and_keeps_the_rest() {
        let profile = std::env::temp_dir().join("fb-ntp-icon-cap-test-not-made");
        let mut n = NtpGlue::new(&profile, true);
        for i in 0..=ICONS_MAX {
            n.note_icon(&format!("s{i}.example"), b"\x89PNG\r\n\x1a\n");
        }
        assert_eq!(n.icons.len(), ICONS_MAX);
        assert!(n.icons.contains_key(&format!("s{ICONS_MAX}.example")));
    }

    #[test]
    fn equal_tiles_are_sent_to_nobody_and_changed_ones_to_every_tab() {
        let mut n = NtpGlue::new(
            &std::env::temp_dir().join("fb-ntp-tiles-test-not-made"),
            true,
        );
        let tabs = ["t1".to_string(), "t2".to_string()];
        let body = |icon: &str| json!({ "tiles": [{ "url": "https://a.example/", "icon": icon }] });
        // One page got them in its answer: only the other one is owed them.
        n.tiles_owed(&tabs[..1], &body(""));
        assert_eq!(n.tiles_owed(&tabs, &body("")), tabs[1..]);
        assert!(n.tiles_owed(&tabs, &body("")).is_empty());
        // A new icon alone is a change.
        let icon = body("data:image/png;base64,AA==");
        assert_eq!(n.tiles_owed(&tabs, &icon), tabs);
        assert!(n.tiles_owed(&tabs, &icon).is_empty());
    }

    #[test]
    fn the_first_answer_has_battery_saver() {
        let mut n = NtpGlue::new(
            &std::env::temp_dir().join("fb-ntp-saver-test-not-made"),
            true,
        );
        n.read_saver = || true;
        let now = Instant::now();
        assert_eq!(n.motion(false, now)["saver"], json!(true));
        // Read again only after two seconds.
        n.read_saver = || false;
        assert_eq!(n.motion(false, now)["saver"], json!(true));
        let later = now + Duration::from_secs(2);
        assert_eq!(n.motion(false, later)["saver"], json!(false));
    }
}
