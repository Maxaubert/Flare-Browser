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

use crate::ntp_page::{self, Limiter, Media, Msg, Open, PageState, Pref, Req, TileOp};
use crate::{Ctl, Motion, newtab_prefs, page_look, settings_writer, with_ctl};

/// Messages a tab may send in a second (a slider sends a few, the page waits a moment between saves).
const RATE: u32 = 60;
/// The largest favicon kept for a tile, in bytes, and how many sites.
const ICON_MAX: usize = 24 * 1024;
const ICONS_MAX: usize = 512;

/// The new tab page's state in the window.
pub struct NtpGlue {
    pub state: PageState,
    prefs_file: PathBuf,
    profile: PathBuf,
    e2e: bool,
    limiters: HashMap<String, Limiter>,
    /// Favicons as PNG data addresses, by site.
    icons: HashMap<String, String>,
    /// The tiles as last pushed: the records', the icons' and the choices' counts of changes.
    tiles_key: Option<(u64, u64, u64)>,
    /// A file dialog or an import is running.
    picking: bool,
    /// The theme and motion as last given to the pages (text), to see a change.
    pushed: String,
    /// Battery saver is on (looked at every two seconds).
    saver: bool,
    saver_at: Option<Instant>,
    /// The last look at the pushes (every 200 ms at most).
    looked: Option<Instant>,
    /// File dialog requests under `--e2e` (counted, never shown).
    pub dialog_requests: u64,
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
            icons: HashMap::new(),
            tiles_key: None,
            picking: false,
            pushed: String::new(),
            saver: false,
            saver_at: None,
            looked: None,
            dialog_requests: 0,
        }
    }

    /// Keeps a site's icon for its tile: PNG bytes only, small, and a bounded number of sites.
    pub fn note_icon(&mut self, host: &str, png: &[u8]) {
        use base64::Engine as _;
        if host.is_empty()
            || png.len() > ICON_MAX
            || !png.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A])
        {
            return;
        }
        if self.icons.len() >= ICONS_MAX && !self.icons.contains_key(host) {
            self.icons.clear();
        }
        let url = format!(
            "data:image/png;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(png)
        );
        self.icons.insert(host.to_string(), url);
    }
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
    fn ntp_theme(&self) -> Value {
        let look = self.theme.look();
        let p = &look.palette;
        let name = match self.theme.appearance {
            Appearance::Dark => "dark",
            Appearance::Oled => "oled",
            Appearance::Light => "light",
            Appearance::Cream => "cream",
            Appearance::Noctua => "noctua",
            Appearance::Glass => "liquid",
            Appearance::System => {
                if look.dark {
                    "dark"
                } else {
                    "light"
                }
            }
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
    fn ntp_motion(&self) -> Value {
        let reduce = self
            .app
            .upgrade()
            .is_some_and(|a| a.global::<Motion>().get_reduce());
        json!({ "reduce": reduce, "saver": self.ntp.saver })
    }

    /// The tiles on show, in the person's order: the sites added first, the most visited after, as the Slint page makes
    /// them. Icons are PNG data addresses the page never fetches.
    fn ntp_tiles(&self) -> Vec<Value> {
        let prefs = &self.newtab.prefs;
        let make = |url: &str, title: &str, host: &str, kind: i32| {
            let icon_host = page_look::host_of(url);
            let key = if icon_host.is_empty() {
                title
            } else {
                icon_host.as_str()
            };
            let (r, g, b) = page_look::mark_colour(key);
            let label = if title.trim().is_empty() {
                host.to_string()
            } else {
                title.trim().to_string()
            };
            (
                host.to_string(),
                json!({
                    "url": url,
                    "host": host,
                    "label": label,
                    "letter": page_look::monogram(key),
                    "tint": format!("rgb({r},{g},{b})"),
                    "icon": self.ntp.icons.get(&icon_host).cloned().unwrap_or_default(),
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

    fn ntp_tiles_msg(&self, note: &str) -> Value {
        json!({
            "tiles": self.ntp_tiles(),
            "hidden": self.newtab.prefs.hidden.len(),
            "count": self.newtab.prefs.count,
            "canAdd": self.newtab.prefs.added.len() < newtab_prefs::ADDED_MAX,
            "note": note,
        })
    }

    /// What the page needs to draw: the theme, the motion flags, its settings and its tiles.
    fn ntp_state(&self) -> Value {
        let mut m = match self.ntp_tiles_msg("") {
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
        match req {
            Req::GetState => {
                let v = ntp_page::answer(id, true, self.ntp_state());
                self.ntp_send(tab, &v);
            }
            Req::MostVisited => {
                // The answer is what is known now; the store's fresh list arrives as a push (the tiles' key moves).
                self.shell.ntp_refresh_tiles();
                let v = ntp_page::answer(id, true, self.ntp_tiles_msg(""));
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
            Pref::Ui(v) => {
                self.ntp.state.ui = v;
                self.ntp_save();
                let body =
                    json!({ "prefs": { "wall": self.ntp.state.wall, "ui": self.ntp.state.ui } });
                self.ntp_push("state", body, Some(tab));
            }
            Pref::TileCount(n) => {
                self.newtab.prefs.count = n;
                self.newtab_save();
            }
            Pref::TileOp(op) => match op {
                TileOp::Hide { url, kind } => {
                    let changed = if kind == 1 {
                        self.newtab.prefs.unadd(&url)
                    } else {
                        let host = page_look::host_of(&url);
                        self.newtab.prefs.hide(&host)
                    };
                    if changed {
                        self.newtab_save();
                    }
                }
                TileOp::Unhide => {
                    if !self.newtab.prefs.hidden.is_empty() {
                        self.newtab.prefs.hidden.clear();
                        self.newtab_save();
                    }
                }
                TileOp::Add { text } => match self.newtab.prefs.add(&text) {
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
                    if self.newtab.prefs.reorder(&shown, from, to) {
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

    /// Every page on the new tab gets the tiles again.
    fn ntp_push_tiles(&mut self, note: &str) {
        let body = self.ntp_tiles_msg(note);
        self.ntp.tiles_key = Some(self.ntp_key());
        self.ntp_push("tiles", body, None);
    }

    fn ntp_key(&self) -> (u64, u64, u64) {
        (
            self.shell.library().generation(),
            self.site_icons_gen,
            self.newtab.prefs_gen,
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
        let (owner, profile, tab) = (self.hwnd, self.ntp.profile.clone(), tab.to_string());
        let started = std::thread::Builder::new()
            .name("fb-ntp-pick".into())
            .spawn({
                let tab = tab.clone();
                move || {
                    let picked = match kind {
                        Media::Picture => fb_win::file_dialog::pick_picture(owner),
                        Media::Video => fb_win::file_dialog::pick_video(owner),
                    };
                    let result = picked.map(|p| ntp_page::import_media(&p, kind, &profile));
                    // The event loop may be gone (a quit): then nobody is waiting for the answer.
                    let _ = slint::invoke_from_event_loop(move || {
                        with_ctl(move |c| c.ntp_picked(&tab, id, result));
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
        if self.shell.ntp_tabs().is_empty() {
            return;
        }
        if self
            .ntp
            .saver_at
            .is_none_or(|t| now.duration_since(t) >= Duration::from_secs(2))
        {
            self.ntp.saver_at = Some(now);
            self.ntp.saver = fb_win::power::battery_saver();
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
        if self.ntp.tiles_key != Some(self.ntp_key()) {
            self.ntp_push_tiles("");
        }
    }
}
