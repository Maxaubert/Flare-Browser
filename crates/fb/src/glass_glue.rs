//! The controller's side of the glass under floating surfaces (look step K2, `glass_surface.rs`): which picture the
//! lens takes, when a surface asks for its lens, how the pointer's spot and a press reach it, and how a window's
//! snapshot is composed over the lens.
//!
//! Only the Liquid glass theme (`BackdropUi::glass`) draws any of it: other themes keep `Theme.glass-mode` 0 and the
//! windows' pictures go out as they always did.
//!
//! The picture is, in this order: the blurred still when a bar that takes the shell's still is open (the quick bar's
//! own surroundings are that same picture, so the glass lines up with them); the page's still; the front tab's
//! mid-size picture ([`crate::thumbs`], at most ten seconds old, asked again when a surface opens). A surface over
//! the live page never hides the view and never takes the keys from its own window (the search bar's window holds them;
//! the earlier rule that the page stays behind a still so it cannot take typed keys is unchanged and not touched here).

use std::time::{Duration, Instant};

use fb_web::url::Phase;
use slint::{ComponentHandle, Global};

use crate::glass_surface::{self, Key, Plate, Shot, surface_params};
use crate::{Ctl, Theme};

/// A new capture is asked for at most this often while a surface waits for a picture, and this many times an open.
const ASK_EVERY: Duration = Duration::from_millis(1200);
const ASKS_MAX: u8 = 3;
/// The pointer's spot is drawn again at most this often.
pub const SPOT_EVERY: Duration = Duration::from_millis(16);

/// The surfaces that have glass.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Which {
    Omni,
    Downloads,
    Switcher,
}

/// One surface's glass state.
pub struct Surface {
    pub plate: Plate,
    /// The pointer in the window's pixels, while it is over the surface.
    pub pointer: Option<(f32, f32)>,
    pub pressed: bool,
    asked_at: Option<Instant>,
    asks: u8,
    last_spot: Option<Instant>,
    /// The key the lens was last asked for (the e2e state).
    pub key: Option<Key>,
}

impl Default for Surface {
    fn default() -> Self {
        Self::new()
    }
}

impl Surface {
    pub fn new() -> Self {
        Self {
            plate: Plate::new(),
            pointer: None,
            pressed: false,
            asked_at: None,
            asks: 0,
            last_spot: None,
            key: None,
        }
    }

    /// A surface opens: the last open's lens and pointer are let go.
    pub fn opened(&mut self) {
        self.plate.reset();
        self.pointer = None;
        self.pressed = false;
        self.asked_at = None;
        self.asks = 0;
        self.key = None;
    }

    /// The pointer moved (or left: None). True when the spot should be drawn again now; a move that comes within
    /// [`SPOT_EVERY`] of the last draw waits for the next one.
    pub fn pointer_moved(&mut self, at: Option<(f32, f32)>, now: Instant) -> bool {
        if self.pointer == at {
            return false;
        }
        self.pointer = at;
        self.spot_due(now)
    }

    /// Whether a draw for the spot is due at `now` (and notes it).
    pub fn spot_due(&mut self, now: Instant) -> bool {
        if self
            .last_spot
            .is_some_and(|t| now.saturating_duration_since(t) < SPOT_EVERY)
        {
            return false;
        }
        self.last_spot = Some(now);
        true
    }
}

/// Sets a window's `Theme.glass-mode`.
pub(crate) fn set_mode<C: ComponentHandle>(w: &C, mode: i32)
where
    for<'a> Theme<'a>: Global<'a, C>,
{
    let t = w.global::<Theme>();
    if t.get_glass_mode() != mode {
        t.set_glass_mode(mode);
    }
}

impl Ctl {
    pub(crate) fn glass_on(&self) -> bool {
        self.backdrop.glass
    }

    fn glass_of(&mut self, which: Which) -> &mut Surface {
        match which {
            Which::Omni => &mut self.owin.glass,
            Which::Downloads => &mut self.dpop.glass,
            Which::Switcher => &mut self.sw.glass,
        }
    }

    /// The picture the lens takes now, with a number that changes when the picture does.
    fn glass_shot(&self) -> Option<(u64, Shot<'_>)> {
        let (png, generation) = self.shell.still();
        if self.shell.phase() == Phase::Still && png.is_some() {
            if let Some(Some(p)) = self.backdrop.blurred(generation) {
                let px = &p.pixels;
                return Some((
                    generation << 2 | 2,
                    Shot {
                        w: px.w as u32,
                        h: px.h as u32,
                        px: &px.bgra,
                        bgra: true,
                    },
                ));
            }
            if self.still.0 == generation
                && let Some(p) = &self.still.1
            {
                let px = &p.pixels;
                return Some((
                    generation << 2 | 1,
                    Shot {
                        w: px.w as u32,
                        h: px.h as u32,
                        px: &px.bgra,
                        bgra: true,
                    },
                ));
            }
        }
        let tab = self.shell.active()?;
        let img = self.shell.mid_picture(tab, Instant::now())?;
        let count = self.shell.thumb_of(tab).map_or(0, |t| t.0);
        Some((
            1 << 62 | count,
            Shot {
                w: img.width,
                h: img.height,
                px: &img.pixels,
                bgra: false,
            },
        ))
    }

    /// A surface of `size` px at `at` on the screen asks for its lens (when it has none for this size and picture).
    /// `radius` is its corner radius in logical px, `scale` the window's scale.
    pub(crate) fn glass_ask(
        &mut self,
        which: Which,
        at: (i32, i32),
        size: (u32, u32),
        radius: f32,
        scale: f32,
    ) {
        if !self.glass_on() {
            return;
        }
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let pressed = self.glass_of(which).pressed;
        let params = surface_params(radius, scale);
        let page_screen = self.page_on_screen(&app);
        let page = (page_screen.2.max(0) as u32, page_screen.3.max(0) as u32);
        let slab = (at.0 - page_screen.0, at.1 - page_screen.1, size.0, size.1);
        let Some(src) = self.glass_shot().map(|(s, _)| s) else {
            // No picture yet: one is asked for (a few times an open), and the surface stays flat.
            let now = Instant::now();
            let s = self.glass_of(which);
            let due = s.asks < ASKS_MAX
                && s.asked_at
                    .is_none_or(|t| now.duration_since(t) >= ASK_EVERY);
            if due {
                s.asks += 1;
                s.asked_at = Some(now);
                s.plate.why_flat = "waiting for a picture";
                self.shell.ask_front_mid();
            }
            return;
        };
        let key = Key {
            w: size.0,
            h: size.1,
            radius: radius.to_bits(),
            scale: scale.to_bits(),
            src,
            pressed,
            style: crate::glass_style::bits(),
        };
        {
            let plate = &mut self.glass_of(which).plate;
            if plate.has(key) || !plate.can(key) {
                return;
            }
        }
        let margin = glass_surface::margin_for(&params);
        let ground = fb_theme::look::Palette::glass().ground;
        // The shot borrows from `self`: the crop is cut before the surface is borrowed mutably.
        let crop = self.glass_shot().and_then(|(_, shot)| {
            glass_surface::crop_backdrop(
                shot,
                page,
                slab,
                margin,
                [ground[0], ground[1], ground[2]],
            )
        });
        let wake = || {
            let _ = slint::invoke_from_event_loop(|| crate::with_ctl(Ctl::glass_ready));
        };
        let params = glass_surface::adapt_to_backdrop(params, crop.as_deref());
        let s = self.glass_of(which);
        s.key = Some(key);
        s.plate.want(key, &params, || crop, wake);
    }

    /// A lens came (from a render's thread): the surfaces that show are drawn again.
    pub(crate) fn glass_ready(&mut self) {
        let mut any = [false; 3];
        for (i, which) in [Which::Omni, Which::Downloads, Which::Switcher]
            .into_iter()
            .enumerate()
        {
            any[i] = self.glass_of(which).plate.poll();
        }
        if any[0] && self.owin.shown {
            self.present_omni();
        }
        if any[1] && self.dpop.shown {
            self.present_dl_popup();
        }
        if any[2] && self.sw.shown {
            self.present_switcher();
        }
    }

    /// Each tick: a surface that shows with no lens asks again (its picture may have come).
    pub(crate) fn glass_tick(&mut self) {
        if !self.glass_on() {
            return;
        }
        if self.owin.shown {
            self.omni_glass_ask();
        }
        if self.dpop.shown {
            self.dl_popup_glass_ask();
        }
        if self.sw.shown {
            self.switcher_glass_ask();
        }
    }

    /// The pointer or a press changed on a surface: its lens is asked for again (a press is the deeper one) and the
    /// spot is drawn.
    pub(crate) fn glass_pointer(
        &mut self,
        which: Which,
        moved: Option<Option<(f32, f32)>>,
        pressed: Option<bool>,
    ) {
        if !self.glass_on() {
            return;
        }
        let now = Instant::now();
        let (moved, press) = {
            let s = self.glass_of(which);
            let moved = moved.is_some_and(|at| s.pointer_moved(at, now));
            let press = pressed.is_some_and(|p| p != s.pressed);
            if let Some(p) = pressed {
                s.pressed = p;
            }
            (moved, press)
        };
        if press {
            match which {
                Which::Omni => self.omni_glass_ask(),
                Which::Downloads => self.dl_popup_glass_ask(),
                Which::Switcher => {}
            }
        }
        if moved || press {
            match which {
                Which::Omni => self.omni_redraw_for_glass(),
                Which::Downloads => self.dl_popup_redraw_for_glass(),
                Which::Switcher => {}
            }
        }
    }
}

/// The picture of a window for its layered window: the snapshot over the lens when the lens fits it (else the
/// snapshot alone, and the window is told to draw its flat tint). `size` is the window's pixels; `draw` takes the
/// snapshot (premultiplied BGRA and its size). Returns the picture, its size and the room around the slab.
pub(crate) fn picture_for<C: ComponentHandle>(
    w: &C,
    glass: bool,
    surf: &mut Surface,
    size: (u32, u32),
    snapshot: impl Fn() -> Option<(Vec<u8>, u32, u32)>,
) -> Option<(Vec<u8>, i32, i32, i32)>
where
    for<'a> Theme<'a>: Global<'a, C>,
{
    let lens = glass && surf.plate.fits(size.0, size.1);
    set_mode(w, glass_surface::mode(glass, lens));
    let (px, pw, ph) = snapshot()?;
    if lens {
        if let Some(c) = surf.plate.compose(&px, pw, ph, surf.pointer) {
            return Some((c.px, c.w, c.h, c.pad));
        }
        // The window's picture was not the lens's size after all: its flat tint, once.
        set_mode(w, glass_surface::mode(glass, false));
        let (px, pw, ph) = snapshot()?;
        return Some((px, pw as i32, ph as i32, 0));
    }
    Some((px, pw as i32, ph as i32, 0))
}
