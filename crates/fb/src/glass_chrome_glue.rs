//! The controller's side of the glass chrome (look step K3): when the window's backdrop picture and the sidebar's, the
//! row's, the nav buttons' and the pill's lenses are made, and how the window is told.
//!
//! Only the Liquid glass theme draws any of it. In every other theme `Theme.glass-mode` of the main window stays 0 and
//! nothing here runs.
//!
//! The rules (the performance and honesty ones from the step's brief):
//! - One window-sized picture ([`crate::glass_ground`] then [`crate::glass_chrome::compose`]) is made on a thread. It is
//!   made again only when its key changes: the window's size, scale or place, the slabs' boxes, or the wallpaper. A
//!   change must hold still for [`SETTLE`] first (a resize or a move is judged when it ends, not each step), except the
//!   first picture, which starts at once.
//! - The window's property for the picture is set only when a new picture came; the mode only when it changes. An idle
//!   window is never told anything, so it repaints nothing (a test holds that, `idle_repaints`).
//! - Until the picture is ready (or when its size is not the window's) the panels keep their flat tint (mode 1).
//!   Under Windows' "Animation effects" off they keep it too.
//! - The wallpaper is read once on a thread, never under `--e2e`, and kept in memory only.
//! - A slab that takes more than 60 ms in a release build falls back to its flat tint for that size and bigger.

use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use slint::ComponentHandle;

use crate::glass_chrome::{self, Kind, Slab};
use crate::glass_glue::set_mode;
use crate::glass_ground::{self, Colours, Place, Source};
use crate::glass_lens::LensCache;
use crate::png_image::Rgba;
use crate::{AppWindow, Ctl, Motion};

/// A change of the key must hold this long before a new picture is made.
pub const SETTLE: Duration = Duration::from_millis(150);

/// The lens maps of the chrome: one cache for the thread that renders, so a repeat of a size is a hit.
fn cache() -> &'static Mutex<LensCache> {
    static C: OnceLock<Mutex<LensCache>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(LensCache::new()))
}

/// What a picture was made for.
#[derive(Clone, Debug, PartialEq)]
pub struct Key {
    w: u32,
    h: u32,
    scale: u32,
    place: Place,
    wall: u64,
    style: u32,
    slabs: Vec<(Kind, i32, i32, u32, u32, u32)>,
}

enum Wall {
    Unread,
    Reading,
    /// Read (or not readable); the number changes with each read.
    Known(Option<Arc<Rgba>>, u64),
}

enum Msg {
    Wall(Option<Rgba>),
    Made(Key, Option<Made>),
}

struct Made {
    done: glass_chrome::Done,
    source: Source,
    ground_ms: f64,
    total_ms: f64,
}

/// The numbers of the last picture, for the e2e state and the PR.
#[derive(Clone, Debug, Default)]
pub struct Stats {
    pub ground_ms: f64,
    pub total_ms: f64,
    pub slabs: Vec<(String, f64, bool)>,
    pub source: &'static str,
}

/// The glass chrome's state.
pub struct ChromeUi {
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    wall: Wall,
    /// The newest key seen, and since when it has held.
    want: Option<(Key, Instant)>,
    busy: Option<Key>,
    shown: Option<Key>,
    slow: Vec<(Kind, u64)>,
    /// The picture came in with the theme on.
    pub active: bool,
    pub stats: Option<Stats>,
    pub renders: u32,
    pub why_flat: &'static str,
    /// The wallpaper is never read (the e2e and the tests).
    pub no_wallpaper: bool,
    /// What the control lenses were made for (scale, accent, ground, washes).
    sprites: Option<[u32; 6]>,
}

impl ChromeUi {
    pub fn new(e2e: bool) -> Self {
        let (tx, rx) = channel();
        Self {
            tx,
            rx,
            wall: Wall::Unread,
            want: None,
            busy: None,
            shown: None,
            slow: Vec::new(),
            active: false,
            stats: None,
            renders: 0,
            why_flat: "not asked",
            no_wallpaper: e2e,
            sprites: None,
        }
    }

    fn wall_gen(&self) -> Option<u64> {
        match self.wall {
            Wall::Known(_, g) => Some(g),
            _ => None,
        }
    }

    /// The theme went away (or the glass cannot be drawn): the picture is let go.
    fn reset(&mut self) {
        self.want = None;
        self.shown = None;
        self.active = false;
        self.why_flat = "not asked";
    }

    /// The e2e state.
    pub fn json(&self) -> serde_json::Value {
        let s = self.stats.clone().unwrap_or_default();
        serde_json::json!({
            "on": self.active,
            "shown": self.shown.is_some(),
            "renders": self.renders,
            "why_flat": self.why_flat,
            "source": s.source,
            "ground_ms": s.ground_ms,
            "total_ms": s.total_ms,
            "slabs": s.slabs.iter().map(|(k, ms, flat)| serde_json::json!({"kind": k, "ms": ms, "flat": flat})).collect::<Vec<_>>(),
        })
    }
}

/// The slabs of the window's `glass-boxes`, in device pixels, kept inside the window.
pub fn slabs_of(app: &AppWindow, w: u32, h: u32, scale: f32) -> Vec<Slab> {
    use slint::Model;
    let boxes = app.get_glass_boxes();
    let mut out = Vec::new();
    for b in boxes.iter() {
        let Some(kind) = Kind::from_index(b.kind) else {
            continue;
        };
        let k = |v: f32| (v * scale).round();
        let (x0, y0) = (k(b.x).max(0.0) as i32, k(b.y).max(0.0) as i32);
        let (x1, y1) = (
            (k(b.x) + k(b.w)).min(w as f32) as i32,
            (k(b.y) + k(b.h)).min(h as f32) as i32,
        );
        if x1 - x0 < 8 || y1 - y0 < 8 {
            continue;
        }
        out.push(Slab {
            kind,
            x: x0,
            y: y0,
            w: (x1 - x0) as u32,
            h: (y1 - y0) as u32,
            radius: k(b.r),
        });
    }
    out
}

impl Ctl {
    /// Each tick (50 ms): the glass chrome follows the theme, the window and the wallpaper. Does nothing when nothing
    /// changed.
    pub(crate) fn glass_chrome_tick(&mut self) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        if !self.glass_on() {
            if self.chrome.active {
                self.chrome.reset();
                app.set_glass_picture(slint::Image::default());
                self.chrome.sprites = None;
                set_sprites(&app, None);
            }
            set_mode(&app, 0);
            return;
        }
        self.chrome.active = true;
        // The held controls' lenses follow the palette and the scale.
        let pal = self.theme.look().palette;
        let scale = app.window().scale_factor().max(0.1);
        let sk = [
            scale.to_bits(),
            u32::from_le_bytes(pal.accent),
            u32::from_le_bytes(pal.ground),
            u32::from_le_bytes(pal.wash_1f),
            u32::from_le_bytes(pal.wash_0f),
            crate::glass_style::bits(),
        ];
        if self.chrome.sprites != Some(sk) {
            self.chrome.sprites = Some(sk);
            set_sprites(&app, Some(crate::glass_sprites::make(&pal, scale)));
        }
        if app.global::<Motion>().get_reduce() {
            self.chrome.why_flat = "animation effects are off";
            set_mode(&app, 1);
            return;
        }
        // The wallpaper: read once, on a thread.
        if matches!(self.chrome.wall, Wall::Unread) {
            if self.chrome.no_wallpaper {
                self.chrome.wall = Wall::Known(None, 1);
            } else {
                self.chrome.wall = Wall::Reading;
                let tx = self.chrome.tx.clone();
                let ok = std::thread::Builder::new()
                    .name("fb-wallpaper".into())
                    .spawn(move || {
                        let w = glass_ground::read_desktop_wallpaper();
                        let _ = tx.send(Msg::Wall(w));
                        let _ = slint::invoke_from_event_loop(|| {
                            crate::with_ctl(Ctl::glass_chrome_ready)
                        });
                    })
                    .is_ok();
                if !ok {
                    self.chrome.wall = Wall::Known(None, 1);
                }
            }
        }
        let size = app.window().size();
        let (w, h) = (size.width, size.height);
        let Some(wall_gen) = self.chrome.wall_gen() else {
            self.chrome.why_flat = "reading the wallpaper";
            self.show_mode(&app, (w, h));
            return;
        };
        let place = glass_ground::place_of(self.hwnd).map_or(
            Place {
                mon: (0, 0, w, h),
                win: (0, 0, w, h),
            },
            |mut p| {
                // The picture is the window's pixels, whatever the client rectangle says this moment.
                p.win.2 = w;
                p.win.3 = h;
                p
            },
        );
        let slabs = slabs_of(&app, w, h, scale);
        let key = Key {
            w,
            h,
            scale: scale.to_bits(),
            place,
            wall: wall_gen,
            style: crate::glass_style::bits(),
            slabs: slabs
                .iter()
                .map(|s| (s.kind, s.x, s.y, s.w, s.h, s.radius.to_bits()))
                .collect(),
        };
        let now = Instant::now();
        match &self.chrome.want {
            Some((k, _)) if *k == key => {}
            _ => self.chrome.want = Some((key.clone(), now)),
        }
        let since = self.chrome.want.as_ref().map_or(now, |(_, t)| *t);
        let due = self.chrome.shown.is_none() || now.saturating_duration_since(since) >= SETTLE;
        if self.chrome.shown.as_ref() != Some(&key)
            && self.chrome.busy.as_ref() != Some(&key)
            && self.chrome.busy.is_none()
            && due
            && w > 0
            && h > 0
        {
            self.start_chrome(key, slabs, scale);
        }
        self.show_mode(&app, (w, h));
    }

    /// The window's mode: the lens is under the panels only while a picture of the window's size is on show.
    fn show_mode(&mut self, app: &AppWindow, size: (u32, u32)) {
        let fits = self.chrome.shown.as_ref().is_some_and(|k| {
            (k.w, k.h) == size && k.scale == app.window().scale_factor().max(0.1).to_bits()
        });
        set_mode(app, if fits { 2 } else { 1 });
    }

    fn start_chrome(&mut self, key: Key, slabs: Vec<Slab>, scale: f32) {
        let wall = match &self.chrome.wall {
            Wall::Known(w, _) => w.clone(),
            _ => None,
        };
        let slow = self.chrome.slow.clone();
        let tx = self.chrome.tx.clone();
        let k2 = key.clone();
        self.chrome.busy = Some(key.clone());
        self.chrome.why_flat = "rendering";
        let spawned = std::thread::Builder::new()
            .name("fb-glass-chrome".into())
            .spawn(move || {
                let t0 = Instant::now();
                let col = Colours::glass();
                let made = glass_ground::ground(wall.as_deref(), key.place, col).and_then(
                    |(g, source)| {
                        let ground_ms = t0.elapsed().as_secs_f64() * 1000.0;
                        let s = fb_theme::look::Palette::glass().side;
                        let mut c = cache().lock().ok()?;
                        let done = glass_chrome::compose(
                            &g,
                            &slabs,
                            scale,
                            [s[0], s[1], s[2], s[3]],
                            &slow,
                            &mut c,
                        );
                        Some(Made {
                            done,
                            source,
                            ground_ms,
                            total_ms: t0.elapsed().as_secs_f64() * 1000.0,
                        })
                    },
                );
                let _ = tx.send(Msg::Made(k2, made));
                let _ = slint::invoke_from_event_loop(|| crate::with_ctl(Ctl::glass_chrome_ready));
            });
        if spawned.is_err() {
            self.chrome.busy = None;
            self.chrome.why_flat = "no thread";
        }
    }

    /// A thread's result came.
    pub(crate) fn glass_chrome_ready(&mut self) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        while let Ok(m) = self.chrome.rx.try_recv() {
            match m {
                Msg::Wall(w) => {
                    let g = self.chrome.wall_gen().unwrap_or(0) + 1;
                    self.chrome.wall = Wall::Known(w.map(Arc::new), g);
                }
                Msg::Made(key, made) => {
                    self.chrome.busy = None;
                    let Some(m) = made else {
                        self.chrome.why_flat = "no picture";
                        continue;
                    };
                    self.chrome.renders += 1;
                    for &(k, a) in &m.done.slow {
                        if !self.chrome.slow.contains(&(k, a)) {
                            self.chrome.slow.push((k, a));
                        }
                    }
                    self.chrome.stats = Some(Stats {
                        ground_ms: m.ground_ms,
                        total_ms: m.total_ms,
                        slabs: m
                            .done
                            .slabs
                            .iter()
                            .map(|(k, ms, f)| (format!("{k:?}"), *ms, *f))
                            .collect(),
                        source: match m.source {
                            Source::Wallpaper => "wallpaper",
                            Source::Aurora => "aurora",
                        },
                    });
                    let buf = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
                        &m.done.px, m.done.w, m.done.h,
                    );
                    app.set_glass_picture(slint::Image::from_rgba8_premultiplied(buf));
                    self.chrome.shown = Some(key);
                    self.chrome.why_flat = "";
                }
            }
        }
        self.glass_chrome_tick();
    }
}

/// Gives the window's `Theme` the control lenses (None: none, as in every other theme).
fn set_sprites<C: ComponentHandle>(app: &C, s: Option<crate::glass_sprites::Sprites>)
where
    for<'a> crate::Theme<'a>: slint::Global<'a, C>,
{
    let t = app.global::<crate::Theme>();
    let img = |sp: &crate::glass_sprites::Sprite| {
        if sp.w == 0 || sp.h == 0 {
            return slint::Image::default();
        }
        slint::Image::from_rgba8_premultiplied(
            slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(&sp.px, sp.w, sp.h),
        )
    };
    match s {
        Some(s) => {
            t.set_lens_toggle_off(img(&s.toggle_off));
            t.set_lens_toggle_on(img(&s.toggle_on));
            t.set_lens_slider(img(&s.slider));
            t.set_lens_marker(img(&s.marker));
        }
        None => {
            t.set_lens_toggle_off(slint::Image::default());
            t.set_lens_toggle_on(slint::Image::default());
            t.set_lens_slider(slint::Image::default());
            t.set_lens_marker(slint::Image::default());
        }
    }
}

#[cfg(test)]
mod tests;
