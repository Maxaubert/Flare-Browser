//! The glass of the controls (look step K3): the lens that shows while a toggle, a slider or a segmented control is held,
//! drawn as small pictures with the K1 lens ([`crate::glass_lens`]).
//!
//! The controls sit on the opaque page card, so there is no live picture behind them. Each lens bends a picture of its
//! OWN track (the toggle's bar, the slider's bar half accent half grey, the segmented control's pill) laid on the page's
//! colour, so the rim visibly bends the track's edge. Holding a control is the "press": the lens is the deeper one
//! ([`LensParams::pressed`]). At rest the controls keep their flat look.
//!
//! The pictures depend on the palette's accent, ground and washes and on the window's scale, so they are made again only
//! when one of those changes. They are small (the largest is 120 by 48 logical px), made on the UI thread in a few ms.

use fb_theme::look::Palette;

use crate::glass_lens::{Backdrop, LensCache, LensParams, Preset, Rect, Tone};

/// A premultiplied RGBA picture.
pub struct Sprite {
    pub w: u32,
    pub h: u32,
    pub px: Vec<u8>,
}

/// The held toggle's knob in logical px (`controls.slint`), the slider's, and the segmented marker's picture (the caps
/// are cut from its ends, its middle stretches).
pub const TOGGLE: (f32, f32) = (46.0, 32.0);
pub const SLIDER: (f32, f32) = (52.0, 38.0);
pub const MARKER: (f32, f32) = (120.0, 48.0);

pub struct Sprites {
    pub toggle_off: Sprite,
    pub toggle_on: Sprite,
    pub slider: Sprite,
    pub marker: Sprite,
}

/// Straight colour of `top` (RGBA) over an opaque `base`.
fn over(top: [u8; 4], base: [u8; 3]) -> [u8; 3] {
    let a = f32::from(top[3]) / 255.0;
    [0, 1, 2]
        .map(|i| (f32::from(base[i]) + (f32::from(top[i]) - f32::from(base[i])) * a).round() as u8)
}

fn lens(scale: f32, radius: f32, pal: &Palette) -> LensParams {
    let mut p = LensParams::preset(Preset::Clear, Tone::Dark, radius);
    p.blur = 0.6;
    p.saturation = 1.25;
    p.tint = [0.9, 0.92, 1.0, 0.10];
    p.shadow = None;
    p.spot = 0.0;
    p.light = [
        f32::from(pal.on_strong[0]) / 255.0,
        f32::from(pal.on_strong[1]) / 255.0,
        f32::from(pal.on_strong[2]) / 255.0,
    ];
    crate::glass_style::apply(&mut p);
    p.pressed().at_scale(scale)
}

/// One sprite: `size` logical px grown by `scale`; `back(x, y)` is the picture under it at device px.
fn sprite(
    cache: &mut LensCache,
    pal: &Palette,
    size: (f32, f32),
    scale: f32,
    back: impl Fn(u32, u32) -> [u8; 3],
) -> Sprite {
    let (w, h) = (
        (size.0 * scale).round() as u32,
        (size.1 * scale).round() as u32,
    );
    let mut rgba = vec![255u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let c = back(x, y);
            let o = ((y * w + x) * 4) as usize;
            rgba[o..o + 3].copy_from_slice(&c);
        }
    }
    let p = lens(scale, size.1 / 2.0, pal);
    let backdrop = Backdrop {
        width: w,
        height: h,
        rgba: &rgba,
    };
    let rect = Rect { x: 0, y: 0, w, h };
    match crate::glass_lens::render(cache, &backdrop, rect, &p, None) {
        Some(r) => Sprite {
            w: r.width,
            h: r.height,
            px: r.pixels,
        },
        None => Sprite {
            w: 0,
            h: 0,
            px: Vec::new(),
        },
    }
}

/// The four sprites for a palette at a scale.
pub fn make(pal: &Palette, scale: f32) -> Sprites {
    let mut cache = LensCache::new();
    let g = [pal.ground[0], pal.ground[1], pal.ground[2]];
    let accent = over(pal.accent, g);
    let grey = over(pal.wash_1f, g);
    let pill = over(pal.wash_0f, g);
    let band = |h: f32, total: f32, x: u32, y: u32, scale: f32, inside: [u8; 3]| -> [u8; 3] {
        let _ = x;
        let (top, bottom) = ((total - h) / 2.0 * scale, (total + h) / 2.0 * scale);
        if (y as f32) >= top && (y as f32) < bottom {
            inside
        } else {
            g
        }
    };
    let toggle_off = sprite(&mut cache, pal, TOGGLE, scale, |x, y| {
        band(26.0, TOGGLE.1, x, y, scale, grey)
    });
    let toggle_on = sprite(&mut cache, pal, TOGGLE, scale, |x, y| {
        band(26.0, TOGGLE.1, x, y, scale, accent)
    });
    let slider = sprite(&mut cache, pal, SLIDER, scale, |x, y| {
        let c = if (x as f32) < SLIDER.0 * scale / 2.0 {
            accent
        } else {
            grey
        };
        band(6.0, SLIDER.1, x, y, scale, c)
    });
    let marker = sprite(&mut cache, pal, MARKER, scale, |x, y| {
        band(40.0, MARKER.1, x, y, scale, pill)
    });
    Sprites {
        toggle_off,
        toggle_on,
        slider,
        marker,
    }
}

#[cfg(test)]
mod tests;
