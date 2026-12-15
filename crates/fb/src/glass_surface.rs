//! Glass under the floating surfaces (look step K2): the K1 lens ([`crate::glass_lens`]) put under each bar and popup
//! window of the Liquid glass theme, over a picture of the page that we hold.
//!
//! Honest limit: the lens bends a PICTURE, never the live page (an opaque WebView2 child window). The picture is
//! the page's still where the shell already takes one (the quick bar), else the front tab's mid-size picture
//! (`thumbs.rs`, at most [`crate::thumbs::MID_AGE`] old, asked again at open). When the page changes behind a surface
//! the glass keeps showing the picture taken at open. Where a surface sits over the app's own chrome (the downloads
//! popup hangs under the toolbar) the part outside the page area is a flat ground colour, not the chrome's pixels.
//!
//! How a surface uses it:
//! 1. [`crop_backdrop`] cuts the picture under the slab (plus the blur's margin) at device size, on the UI thread.
//! 2. [`Plate::want`] renders the lens on a thread of its own (the map is cached per size in one shared
//!    [`LensCache`]; the UI never waits). Until it comes, or when the surface is too big or too slow, the surface
//!    keeps its flat tint (`Theme.glass-mode` 1).
//! 3. [`Plate::compose`] puts the lens under the window's snapshot, in the premultiplied BGRA a layered window takes.
//!    The pointer's spot is added there from a cached sprite (never a new lens pass); a press asks for the deeper
//!    lens ([`LensParams::pressed`]) and shows it when it comes.
//!
//! The lens is drawn only for the Liquid glass theme: every call is gated on it by the owner.

use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

use crate::glass_lens::{
    self, Backdrop, LensCache, LensMap, LensParams, Preset, Rect, Rendered, Tone,
};

/// The longest a render may take in a release build before the surface falls back to the flat tint for good (ms).
pub const BUDGET_MS: f64 = 90.0;
/// A render slower than the budget is judged only in release builds (a debug build is 8 to 15 times slower).
const JUDGE: bool = !cfg!(debug_assertions);

/// The lens maps, shared by every surface (a few sizes are kept; the cache is the K1 one).
fn shared() -> &'static Arc<Mutex<LensCache>> {
    static SHARED: OnceLock<Arc<Mutex<LensCache>>> = OnceLock::new();
    SHARED.get_or_init(|| Arc::new(Mutex::new(LensCache::new())))
}

/// The glass of a floating surface, in logical px (`radius` is the surface's own corner radius), grown by `scale`.
/// A frosted-clear mix: a few px of blur, a convex bezel that bends the picture, a tint that keeps light text
/// readable over a white page.
pub fn surface_params(radius: f32, scale: f32) -> LensParams {
    let mut p = LensParams::preset(Preset::Frosted, Tone::Dark, radius);
    p.bezel = 17.0;
    p.relief = 22.0;
    p.base = 12.0;
    p.max_shift = 26.0;
    p.dispersion = 0.20;
    p.blur = 2.0;
    p.saturation = 1.5;
    p.brightness = 0.84;
    p.tint = [0.05, 0.06, 0.09, 0.32];
    p.rim = 1.3;
    p.glow = 0.30;
    p.shade = 0.30;
    p.spot = 0.38;
    crate::glass_style::apply(&mut p);
    p.at_scale(scale)
}

/// The surface's glass kept readable over THIS picture (look V3): the lens starts bright and clear, so a vivid page
/// shows through it; a bright page (white, a pale photo) takes the brightness down and the tint up until light text
/// holds. `rgba` is the straight RGBA picture under the slab (its margin included). None keeps `p`.
pub fn adapt_to_backdrop(mut p: LensParams, rgba: Option<&[u8]>) -> LensParams {
    let Some(px) = rgba else {
        return p;
    };
    let n = px.len() / 4;
    if n == 0 {
        return p;
    }
    // Every 5th pixel is enough for a mean.
    let (mut sum, mut cnt) = (0.0f64, 0u32);
    for i in (0..n).step_by(5) {
        let q = &px[i * 4..i * 4 + 3];
        sum += 0.2126 * f64::from(q[0]) + 0.7152 * f64::from(q[1]) + 0.0722 * f64::from(q[2]);
        cnt += 1;
    }
    if cnt == 0 {
        return p;
    }
    let lum = (sum / f64::from(cnt) / 255.0) as f32;
    // What the picture would reach after the lens's brightness and saturation: keep it near 0.34.
    let cap = (0.34 / lum.max(0.02)).clamp(0.40, 1.2);
    p.brightness = p.brightness.min(cap);
    if lum > 0.5 {
        p.tint[3] = (p.tint[3] + (lum - 0.5) * 0.28).min(0.5);
    }
    p
}

/// The extra picture the blur reads around the slab, in px.
pub fn margin_for(p: &LensParams) -> u32 {
    let s = p.cleaned().blur;
    if s >= 0.4 {
        (3.0 * s).ceil() as u32 + 1
    } else {
        0
    }
}

/// A picture of the page area: straight RGBA, or BGRA as the still's cover holds it.
#[derive(Clone, Copy)]
pub struct Shot<'a> {
    pub w: u32,
    pub h: u32,
    pub px: &'a [u8],
    pub bgra: bool,
}

/// The picture under a slab, for the lens: `slab` is (x, y, w, h) in the PAGE AREA's device pixels (it may reach
/// past the area: those pixels take `ground`), grown by `margin` on every side. `page` is the area's size in device
/// px; the picture may be smaller than that (a mid-size picture), then it is sampled bilinearly. Straight RGBA, opaque,
/// `(w + 2 margin) x (h + 2 margin)`. None for an empty picture or slab.
pub fn crop_backdrop(
    shot: Shot,
    page: (u32, u32),
    slab: (i32, i32, u32, u32),
    margin: u32,
    ground: [u8; 3],
) -> Option<Vec<u8>> {
    let (sw, sh) = (shot.w as usize, shot.h as usize);
    if sw == 0
        || sh == 0
        || page.0 == 0
        || page.1 == 0
        || slab.2 == 0
        || slab.3 == 0
        || shot.px.len() != sw.checked_mul(sh)?.checked_mul(4)?
    {
        return None;
    }
    let (ow, oh) = (
        (slab.2 + 2 * margin) as usize,
        (slab.3 + 2 * margin) as usize,
    );
    let mut out = vec![255u8; ow * oh * 4];
    let (kx, ky) = (sw as f32 / page.0 as f32, sh as f32 / page.1 as f32);
    let same = (sw as u32, sh as u32) == page;
    let (r, b) = if shot.bgra { (2, 0) } else { (0, 2) };
    let at = |x: usize, y: usize, c: usize| f32::from(shot.px[(y * sw + x) * 4 + c]);
    for y in 0..oh {
        let py = slab.1 as i64 - margin as i64 + y as i64;
        for x in 0..ow {
            let px = slab.0 as i64 - margin as i64 + x as i64;
            let o = (y * ow + x) * 4;
            if px < 0 || py < 0 || px >= i64::from(page.0) || py >= i64::from(page.1) {
                out[o..o + 3].copy_from_slice(&ground);
                continue;
            }
            if same {
                let s = (py as usize * sw + px as usize) * 4;
                out[o] = shot.px[s + r];
                out[o + 1] = shot.px[s + 1];
                out[o + 2] = shot.px[s + b];
                continue;
            }
            let (fx, fy) = (
                ((px as f32 + 0.5) * kx - 0.5).max(0.0),
                ((py as f32 + 0.5) * ky - 0.5).max(0.0),
            );
            let (x0, y0) = ((fx as usize).min(sw - 1), (fy as usize).min(sh - 1));
            let (x1, y1) = ((x0 + 1).min(sw - 1), (y0 + 1).min(sh - 1));
            let (tx, ty) = (fx - x0 as f32, fy - y0 as f32);
            for (k, c) in [r, 1, b].into_iter().enumerate() {
                let top = at(x0, y0, c) + (at(x1, y0, c) - at(x0, y0, c)) * tx;
                let bot = at(x0, y1, c) + (at(x1, y1, c) - at(x0, y1, c)) * tx;
                out[o + k] = (top + (bot - top) * ty).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    Some(out)
}

/// What a render was made for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Key {
    pub w: u32,
    pub h: u32,
    pub radius: u32,
    pub scale: u32,
    /// Which picture (its count and kind), so a new still gives a new lens.
    pub src: u64,
    pub pressed: bool,
    /// The glass style and strength ([`crate::glass_style::bits`]), so a change makes the lens again.
    pub style: u32,
}

struct Done {
    key: Key,
    out: Option<(Rendered, Arc<LensMap>)>,
    ms: f64,
}

struct Ready {
    key: Key,
    rendered: Rendered,
    map: Arc<LensMap>,
}

/// One surface's glass.
pub struct Plate {
    tx: Sender<Done>,
    rx: Receiver<Done>,
    wanted: Option<Key>,
    ready: Option<Ready>,
    /// The smallest slab area (px) a render was too slow for: this area and bigger fall back for good.
    slow_area: Option<u64>,
    sprite: Option<(u32, Arc<Vec<u8>>)>,
    spot: f32,
    light: [f32; 3],
    /// The last render's time in ms, and how many ran (for the e2e state and the PR's numbers).
    pub last_ms: Option<f64>,
    pub renders: u32,
    /// Why the surface shows the flat tint now, when it does.
    pub why_flat: &'static str,
}

impl Default for Plate {
    fn default() -> Self {
        Self::new()
    }
}

impl Plate {
    pub fn new() -> Self {
        let (tx, rx) = channel();
        Self {
            tx,
            rx,
            wanted: None,
            ready: None,
            slow_area: None,
            sprite: None,
            spot: 0.0,
            light: [1.0; 3],
            last_ms: None,
            renders: 0,
            why_flat: "not asked",
        }
    }

    /// The lens for `key` is made or on its way.
    pub fn has(&self, key: Key) -> bool {
        self.wanted == Some(key)
    }

    /// Whether a lens of this size is worth asking for at all (not too big, not known to be too slow).
    pub fn can(&mut self, key: Key) -> bool {
        let area = u64::from(key.w) * u64::from(key.h);
        if !glass_lens::affordable(key.w, key.h) {
            self.why_flat = "too big";
            return false;
        }
        if self.slow_area.is_some_and(|a| area >= a) {
            self.why_flat = "too slow";
            return false;
        }
        true
    }

    /// The lens for `key` is asked for, unless it is made or on its way. `crop` makes the picture under the slab
    /// (with [`margin_for`] around it) on this thread; `wake` is called from the render's thread when it is done.
    /// False when the surface stays flat (too big, too slow, or no picture).
    pub fn want(
        &mut self,
        key: Key,
        params: &LensParams,
        crop: impl FnOnce() -> Option<Vec<u8>>,
        wake: impl Fn() + Send + 'static,
    ) -> bool {
        if self.wanted == Some(key) {
            return true;
        }
        let area = u64::from(key.w) * u64::from(key.h);
        if !glass_lens::affordable(key.w, key.h) {
            self.why_flat = "too big";
            self.wanted = None;
            return false;
        }
        if self.slow_area.is_some_and(|a| area >= a) {
            self.why_flat = "too slow";
            self.wanted = None;
            return false;
        }
        let Some(rgba) = crop() else {
            self.why_flat = "no picture";
            self.wanted = None;
            return false;
        };
        let params = if key.pressed {
            params.pressed()
        } else {
            *params
        };
        self.spot = params.spot;
        self.light = params.light;
        self.wanted = Some(key);
        let margin = margin_for(&params);
        let tx = self.tx.clone();
        let spawned = std::thread::Builder::new()
            .name("fb-glass".into())
            .spawn(move || {
                let t0 = Instant::now();
                let (bw, bh) = (key.w + 2 * margin, key.h + 2 * margin);
                let back = Backdrop {
                    width: bw,
                    height: bh,
                    rgba: &rgba,
                };
                let rect = Rect {
                    x: margin as i32,
                    y: margin as i32,
                    w: key.w,
                    h: key.h,
                };
                let out = shared().lock().ok().and_then(|mut cache| {
                    let map = cache.map(key.w, key.h, &params)?;
                    let r = glass_lens::render(&mut cache, &back, rect, &params, None)?;
                    Some((r, map))
                });
                let ms = t0.elapsed().as_secs_f64() * 1000.0;
                let _ = tx.send(Done { key, out, ms });
                wake();
            });
        if spawned.is_err() {
            self.wanted = None;
            self.why_flat = "no thread";
            return false;
        }
        self.why_flat = "rendering";
        true
    }

    /// Takes the renders that came. True when the lens on show changed.
    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        while let Ok(d) = self.rx.try_recv() {
            if Some(d.key) != self.wanted {
                continue;
            }
            self.last_ms = Some(d.ms);
            self.renders += 1;
            match d.out {
                Some((rendered, map)) if !(JUDGE && d.ms > BUDGET_MS) => {
                    self.ready = Some(Ready {
                        key: d.key,
                        rendered,
                        map,
                    });
                    self.why_flat = "";
                    changed = true;
                }
                _ => {
                    // Too slow for the budget (or the lens could not be made): flat for this size and bigger.
                    let area = u64::from(d.key.w) * u64::from(d.key.h);
                    self.slow_area = Some(self.slow_area.map_or(area, |a| a.min(area)));
                    self.why_flat = "too slow";
                    self.ready = None;
                    self.wanted = None;
                    changed = true;
                }
            }
        }
        changed
    }

    /// A lens of exactly this size is ready to go under the surface.
    pub fn fits(&self, w: u32, h: u32) -> bool {
        self.ready
            .as_ref()
            .is_some_and(|r| r.key.w == w && r.key.h == h)
    }

    /// The glass is gone (the surface closed, the theme changed): the next open starts flat.
    pub fn reset(&mut self) {
        self.wanted = None;
        self.ready = None;
        self.why_flat = "not asked";
    }

    /// Whether the deeper (pressed) lens is the one on show.
    #[allow(dead_code)]
    pub fn shows_pressed(&self) -> bool {
        self.ready.as_ref().is_some_and(|r| r.key.pressed)
    }

    /// Puts the lens under `snap` (premultiplied BGRA, `sw` x `sh`, the slab's size) and returns the picture for the
    /// layered window: the slab with its drop shadow's room (`pad`) around it. `pointer` is in slab px. None when no
    /// lens of this size is ready.
    pub fn compose(
        &mut self,
        snap: &[u8],
        sw: u32,
        sh: u32,
        pointer: Option<(f32, f32)>,
    ) -> Option<Composed> {
        let r = self
            .ready
            .as_ref()
            .filter(|r| r.key.w == sw && r.key.h == sh)?;
        if snap.len() != sw as usize * sh as usize * 4 {
            return None;
        }
        let (ow, oh, pad) = (r.rendered.width, r.rendered.height, r.rendered.pad);
        let sprite = match pointer {
            Some((px, py)) if self.spot > 0.0 => {
                let rad = ((sw.min(sh) as f32) * 0.9).clamp(8.0, 90.0) as u32;
                let s = match &self.sprite {
                    Some((k, s)) if *k == rad => s.clone(),
                    _ => {
                        let s = shared().lock().ok()?.sprite(rad);
                        self.sprite = Some((rad, s.clone()));
                        s
                    }
                };
                Some((s, rad as i32, px.round() as i32, py.round() as i32))
            }
            _ => None,
        };
        let mut out = vec![0u8; ow as usize * oh as usize * 4];
        let (sw_, pad_) = (sw as usize, pad as usize);
        for y in 0..oh as usize {
            let in_y = y >= pad_ && y < pad_ + sh as usize;
            for x in 0..ow as usize {
                let i = (y * ow as usize + x) * 4;
                let l = &r.rendered.pixels[i..i + 4];
                // Premultiplied RGBA to premultiplied BGRA.
                let mut c = [f32::from(l[2]), f32::from(l[1]), f32::from(l[0])];
                let a = f32::from(l[3]);
                if in_y && x >= pad_ && x < pad_ + sw_ {
                    let (sx, sy) = ((x - pad_) as i32, (y - pad_) as i32);
                    if let Some((sp, rad, px0, py0)) = &sprite {
                        let (ux, uy) = (sx - px0 + rad, sy - py0 + rad);
                        let n = 2 * rad + 1;
                        if ux >= 0 && uy >= 0 && ux < n && uy < n && a > 0.0 {
                            let s = f32::from(sp[(uy * n + ux) as usize]) / 255.0;
                            let e = f32::from(r.map.edge(sx as u32, sy as u32)) / 255.0;
                            let add = (self.spot * s * (0.25 + 0.75 * e)).clamp(0.0, 1.0);
                            let lc = [self.light[2], self.light[1], self.light[0]];
                            for k in 0..3 {
                                c[k] += (lc[k] * a - c[k]) * add;
                            }
                        }
                    }
                    let si = ((y - pad_) * sw_ + (x - pad_)) * 4;
                    let sa = f32::from(snap[si + 3]);
                    let keep = (255.0 - sa) / 255.0;
                    for k in 0..3 {
                        out[i + k] = (f32::from(snap[si + k]) + c[k] * keep)
                            .round()
                            .clamp(0.0, 255.0) as u8;
                    }
                    out[i + 3] = (sa + a * keep).round().clamp(0.0, 255.0) as u8;
                } else {
                    for k in 0..3 {
                        out[i + k] = c[k].round().clamp(0.0, 255.0) as u8;
                    }
                    out[i + 3] = l[3];
                }
            }
        }
        Some(Composed {
            px: out,
            w: ow as i32,
            h: oh as i32,
            pad: pad as i32,
        })
    }
}

/// The finished picture of a surface for its layered window.
pub struct Composed {
    /// Premultiplied BGRA.
    pub px: Vec<u8>,
    pub w: i32,
    pub h: i32,
    /// The room around the slab (for the drop shadow): the picture goes at the slab's place minus this.
    pub pad: i32,
}

/// What `Theme.glass-mode` of a surface's window is: 0 the theme is not Liquid glass (nothing changes), 1 flat tint,
/// 2 the lens is under the surface (its panel is transparent).
pub fn mode(glass: bool, lens: bool) -> i32 {
    match (glass, lens) {
        (false, _) => 0,
        (true, false) => 1,
        (true, true) => 2,
    }
}

#[cfg(test)]
mod tests;
