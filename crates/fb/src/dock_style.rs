//! The dock's colour styles: five per theme, chosen per theme and kept in `settings.json` under [`KEY`]. Max picked
//! the five on the Dark theme from twenty (2026-12-19, `research\flare-browser\2026-12-19-dock-dark-20.html`:
//! 20 Neon edge, 15 Violet dusk, 12 Bare glyphs, 4 Soft solid, 1 Deep jewel) and asked for the same five ideas in the
//! other themes, each in its own colours: 1 a bright edge on a near-ground tile, 2 a ramp from the accent colour (the one style that follows it), 3 bare
//! neutral glyphs, 4 soft solid tiles, 5 deep jewels.
//!
//! A style is six stops. Like the rainbow, a row of `n` tiles spans them by place.

use fb_theme::look::Appearance;
use serde_json::{Map, Value, json};

use crate::foot_dock::{self, DockList};

/// The `settings.json` key, beside `foot_dock`: `{"dark": 2, "oled": 5, ...}` by the theme's word. (A new key since
/// the styles were renumbered: choices saved under `foot_dock_style` are not read.)
pub const KEY: &str = "foot_dock_colours";

/// The styles of a theme, numbered 1 to `COUNT`.
pub const COUNT: u8 = 5;

/// The default.
pub const FIRST: u8 = 1;

/// The page's six tiles.
const STOPS: usize = 6;

/// One theme's choice each, in `Appearance::ALL` order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Styles([u8; Appearance::ALL.len()]);

impl Default for Styles {
    fn default() -> Self {
        Self([FIRST; Appearance::ALL.len()])
    }
}

fn slot(a: Appearance) -> usize {
    usize::try_from(a.index()).unwrap_or(0)
}

impl Styles {
    pub fn get(&self, a: Appearance) -> u8 {
        self.0[slot(a)]
    }

    /// Sets the theme's style; false (nothing changes) for a number outside 1 to [`COUNT`] or the one it has.
    pub fn set(&mut self, a: Appearance, style: u8) -> bool {
        if !(1..=COUNT).contains(&style) || self.get(a) == style {
            return false;
        }
        self.0[slot(a)] = style;
        true
    }

    /// What the key's value holds; anything missing or not a whole number 1 to 5 is [`FIRST`].
    pub fn from_json(v: &Value) -> Self {
        let mut out = Self::default();
        for a in Appearance::ALL {
            if let Some(n) = v[a.word()]
                .as_u64()
                .and_then(|n| u8::try_from(n).ok())
                .filter(|n| (1..=COUNT).contains(n))
            {
                out.0[slot(a)] = n;
            }
        }
        out
    }

    pub fn to_json(self) -> Value {
        Value::Object(
            Appearance::ALL
                .iter()
                .map(|a| (a.word().to_string(), json!(self.get(*a))))
                .collect::<Map<_, _>>(),
        )
    }
}

/// Red, green, blue, alpha.
pub type Rgba = [u8; 4];

const CLEAR: Rgba = [0, 0, 0, 0];

/// How one tile is painted: its fill, its 1.3 px inner ring (clear: none) and its glyph.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Face {
    pub fill: Rgba,
    pub ring: Rgba,
    pub ink: Rgba,
}

/// The hues of the stops: the full wheel for Dark, OLED and Light, printing inks for Cream, warm ones for Noctua.
const HUES: [f32; STOPS] = [22.0, 55.0, 88.0, 150.0, 245.0, 305.0];
const PRESS: [f32; STOPS] = [30.0, 58.0, 85.0, 125.0, 225.0, 340.0];
const LODEN: [f32; STOPS] = [32.0, 55.0, 78.0, 105.0, 75.0, 25.0];

/// An `oklch(L C h / a)` of the page, without the hue.
type Lca = (f32, f32, f32);

const PRINT: [u32; STOPS] = [0xb4482f, 0xcc6d1c, 0xa8801a, 0x647c33, 0x3f6f82, 0x8a5378];
const WARM: [u32; STOPS] = [0xe08a6c, 0xe2a66e, 0xe2c489, 0xbcba82, 0xc3b5a1, 0xd79c8d];
const DUSK: [u32; STOPS] = [0x6e2f24, 0x7a4a22, 0x6b5a22, 0x4a5228, 0x3f4a48, 0x5e3340];

/// A style's recipe.
enum Recipe {
    /// Every part of a tile in the stop's hue.
    Hued {
        hues: [f32; STOPS],
        fill: Option<Lca>,
        ring: Option<Lca>,
        ink: (f32, f32),
    },
    /// A scale from the accent: lightness runs from the first tile to the last, and the hue from the accent's to
    /// [`SWEEP`] degrees further round (red goes through orange toward yellow). A greyish accent gives a greyish scale.
    Ramp {
        l: (f32, f32),
        c: f32,
        ink: (f32, f32),
    },
    /// The stops' own colours: the fill (`None`: bare) and one glyph colour.
    Inks {
        fill: Option<[u32; STOPS]>,
        ink: u32,
    },
}

/// Styles 1 to 5 of a theme (`None`: no such style).
fn recipe(a: Appearance, style: u8) -> Option<Recipe> {
    use Appearance::{Cream, Dark, Light, Noctua, Oled};
    let hued = |hues, fill, ring, ink| Recipe::Hued {
        hues,
        fill,
        ring,
        ink,
    };
    let ramp = |l, c, ink| Recipe::Ramp { l, c, ink };
    let inks = |fill, ink| Recipe::Inks { fill, ink };
    let neon = |hues, ground: (f32, f32), edge: (f32, f32), ink| {
        hued(
            hues,
            Some((ground.0, ground.1, 1.0)),
            Some((edge.0, edge.1, 0.82)),
            ink,
        )
    };
    let solid = |hues, l, c, ink| hued(hues, Some((l, c, 1.0)), None, ink);
    Some(match (a, style) {
        (Dark, 1) => neon(HUES, (0.16, 0.02), (0.75, 0.17), (0.85, 0.14)),
        (Oled, 1) => neon(HUES, (0.12, 0.02), (0.7, 0.16), (0.8, 0.13)),
        (Light, 1) => neon(HUES, (0.98, 0.012), (0.6, 0.19), (0.48, 0.16)),
        (Cream, 1) => neon(PRESS, (0.96, 0.03), (0.56, 0.14), (0.45, 0.12)),
        (Noctua, 1) => neon(LODEN, (0.19, 0.025), (0.72, 0.12), (0.84, 0.1)),
        (Dark, 2) => ramp((0.33, 0.5), 0.1, (0.96, 0.025)),
        (Oled, 2) => ramp((0.26, 0.42), 0.1, (0.9, 0.05)),
        (Light, 2) => ramp((0.52, 0.64), 0.13, (0.98, 0.01)),
        (Cream, 2) => ramp((0.42, 0.56), 0.11, (0.96, 0.035)),
        (Noctua, 2) => ramp((0.34, 0.58), 0.07, (0.96, 0.03)),
        (Dark | Oled, 3) => inks(None, 0x00d9_d7d0),
        (Light, 3) => inks(None, 0x002b_3344),
        (Cream, 3) => inks(None, 0x004a_3826),
        (Noctua, 3) => inks(None, 0x00f0_e2c6),
        (Dark, 4) => solid(HUES, 0.72, 0.1, (0.2, 0.04)),
        (Oled, 4) => solid(HUES, 0.64, 0.1, (0.15, 0.03)),
        (Light, 4) => solid(HUES, 0.83, 0.085, (0.27, 0.07)),
        (Cream, 4) => solid(PRESS, 0.77, 0.085, (0.27, 0.06)),
        (Noctua, 4) => inks(Some(WARM), 0x002a_1a0c),
        (Dark, 5) => solid(HUES, 0.42, 0.085, (0.93, 0.035)),
        (Oled, 5) => solid(HUES, 0.34, 0.085, (0.9, 0.05)),
        (Light, 5) => solid(HUES, 0.47, 0.12, (0.97, 0.015)),
        (Cream, 5) => inks(Some(PRINT), 0x00ff_f6dc),
        (Noctua, 5) => inks(Some(DUSK), 0x00f6_ead0),
        _ => return None,
    })
}

fn alpha(a: f32) -> u8 {
    (a * 255.0).round().clamp(0.0, 255.0) as u8
}

fn oklch(l: f32, c: f32, h: f32, a: f32) -> Rgba {
    let [r, g, b] = foot_dock::oklch_linear(l, c, h).map(foot_dock::srgb8);
    [r, g, b, alpha(a)]
}

fn rgb(x: u32) -> [u8; 3] {
    let [_, r, g, b] = x.to_be_bytes();
    [r, g, b]
}

fn mix(a: [u8; 3], b: [u8; 3], f: f32) -> [u8; 3] {
    std::array::from_fn(|k| {
        (f32::from(a[k]) + (f32::from(b[k]) - f32::from(a[k])) * f).round() as u8
    })
}

/// How far round the colour wheel the accent's scale runs.
const SWEEP: f32 = 55.0;

/// An sRGB colour's OKLCH chroma and hue (degrees).
fn chroma_hue([r, g, b]: [u8; 3]) -> (f32, f32) {
    let lin = |v: u8| {
        let v = f32::from(v) / 255.0;
        if v <= 0.040_45 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    let (r, g, b) = (lin(r), lin(g), lin(b));
    let l = (0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
    let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
    let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
    let a = 1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s;
    let b = 0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s;
    (a.hypot(b), b.atan2(a).to_degrees().rem_euclid(360.0))
}

/// The face at place `t` (0 first tile, 1 last) of a recipe.
fn face_at(r: &Recipe, t: f32, accent: [u8; 3]) -> Face {
    let pos = t.clamp(0.0, 1.0) * (STOPS - 1) as f32;
    let i = (pos.floor() as usize).min(STOPS - 2);
    let f = pos - i as f32;
    match r {
        Recipe::Hued {
            hues,
            fill,
            ring,
            ink,
        } => {
            let h = hues[i] + (hues[i + 1] - hues[i]) * f;
            let paint = |p: &Option<Lca>| p.map_or(CLEAR, |(l, c, a)| oklch(l, c, h, a));
            Face {
                fill: paint(fill),
                ring: paint(ring),
                ink: oklch(ink.0, ink.1, h, 1.0),
            }
        }
        Recipe::Ramp { l, c, ink } => {
            let at = t.clamp(0.0, 1.0);
            let (chroma, hue) = chroma_hue(accent);
            let h = hue + SWEEP * at;
            // A grey accent's hue means nothing: its scale stays grey.
            let strength = (chroma / 0.1).min(1.0);
            Face {
                fill: oklch(l.0 + (l.1 - l.0) * at, c * strength, h, 1.0),
                ring: CLEAR,
                ink: oklch(ink.0, ink.1 * strength, h, 1.0),
            }
        }
        Recipe::Inks { fill, ink } => {
            let [r, g, b] = rgb(*ink);
            Face {
                fill: fill.map_or(CLEAR, |fill| {
                    let [r, g, b] = mix(rgb(fill[i]), rgb(fill[i + 1]), f);
                    [r, g, b, 255]
                }),
                ring: CLEAR,
                ink: [r, g, b, 255],
            }
        }
    }
}

/// The faces of `n` tiles in a theme's style 1 to 5 (empty for no such style).
pub fn faces(a: Appearance, style: u8, n: usize, accent: [u8; 3]) -> Vec<Face> {
    let Some(r) = recipe(a, style) else {
        return Vec::new();
    };
    (0..n)
        .map(|i| face_at(&r, foot_dock::place(i, n), accent))
        .collect()
}

/// The "+" tile beside the styles: no hue, a quiet ring and glyph in the theme's icon grey (the pages show none).
pub fn plus_face(a: Appearance) -> Face {
    let [r, g, b, _] = a.resolve().palette.icon;
    Face {
        fill: CLEAR,
        ring: [r, g, b, alpha(0.45)],
        ink: [r, g, b, 255],
    }
}

fn colour([r, g, b, a]: Rgba) -> slint::Color {
    slint::Color::from_argb_u8(a, r, g, b)
}

/// The tiles as the window takes them, in the theme's chosen style.
pub fn slint_tiles(
    list: &DockList,
    a: Appearance,
    style: u8,
    accent: [u8; 3],
) -> Vec<crate::DockTile> {
    let mut out = foot_dock::slint_tiles(list);
    if recipe(a, style).is_none() {
        return out;
    }
    let faces = faces(a, style, list.items().len(), accent);
    for (i, t) in out.iter_mut().enumerate() {
        // Past the items stands only the "+" tile.
        let f = faces.get(i).copied().unwrap_or_else(|| plus_face(a));
        t.colour = colour(f.fill);
        t.ink = colour(f.ink);
        t.ring = colour(f.ring);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::foot_dock::Item;

    #[test]
    fn every_theme_has_five_complete_styles_for_every_row_length() {
        for a in Appearance::ALL {
            for style in 1..=COUNT {
                for n in 0..=Item::ALL.len() {
                    let f = faces(a, style, n, ACCENT);
                    assert_eq!(f.len(), n, "{a:?}-{style}");
                    for t in f {
                        assert_eq!(t.ink[3], 255, "{a:?}-{style}: {t:?}");
                        // Style 3 is bare; every other tile is filled and its glyph stands apart from the fill.
                        assert_eq!(t.fill[3] == 0, style == 3, "{a:?}-{style}: {t:?}");
                        if style != 3 {
                            let c = |v: Rgba| [v[0], v[1], v[2]];
                            let k = foot_dock::contrast(c(t.fill), c(t.ink));
                            assert!(k >= 2.5, "{a:?}-{style} {n}: {t:?} {k:.2}");
                        }
                    }
                }
            }
            assert!(recipe(a, 0).is_none() && recipe(a, 6).is_none());
        }
    }

    const ACCENT: [u8; 3] = [0xe0, 0x40, 0x40];

    #[test]
    fn style_two_follows_the_accent_and_the_others_do_not() {
        let (red, blue, grey) = (ACCENT, [0x3d, 0x8b, 0xfd], [0x80, 0x80, 0x80]);
        for a in Appearance::ALL {
            for style in 1..=COUNT {
                let same = faces(a, style, 7, red) == faces(a, style, 7, blue);
                assert_eq!(same, style != 2, "{a:?}-{style}");
            }
            // Every accent keeps the glyphs apart from their tiles.
            for accent in [red, blue, grey, [0xff, 0xd6, 0x0a], [0x22, 0xc5, 0x5e]] {
                for t in faces(a, 2, 7, accent) {
                    let c = |v: Rgba| [v[0], v[1], v[2]];
                    let k = foot_dock::contrast(c(t.fill), c(t.ink));
                    assert!(k >= 2.5, "{a:?} {accent:?}: {t:?} {k:.2}");
                }
            }
        }
        // Red runs from red toward yellow: the last tile has more green than the first.
        let f = faces(Appearance::Dark, 2, 6, red);
        assert!(
            f[0].fill[0] > f[0].fill[2] && f[5].fill[1] > f[0].fill[1],
            "{f:?}"
        );
        // A grey accent gives a grey scale.
        let g = faces(Appearance::Dark, 2, 6, grey);
        assert!(
            g.iter().all(|t| t.fill[0].abs_diff(t.fill[2]) <= 2),
            "{g:?}"
        );
    }

    #[test]
    fn the_picked_dark_five_are_as_on_the_page() {
        let six = |s| faces(Appearance::Dark, s, 6, ACCENT);
        assert_eq!(six(1)[4].fill, oklch(0.16, 0.02, 245.0, 1.0));
        assert_eq!(six(1)[4].ring, oklch(0.75, 0.17, 245.0, 0.82));
        assert_eq!(six(3)[2].ink, [0xd9, 0xd7, 0xd0, 255]);
        assert_eq!(six(4)[1].fill, oklch(0.72, 0.1, 55.0, 1.0));
        assert_eq!(six(5)[1].fill, oklch(0.42, 0.085, 55.0, 1.0));
    }

    #[test]
    fn a_plus_tile_takes_the_quiet_face() {
        let list = DockList::new(&[Item::Settings]);
        let t = slint_tiles(&list, Appearance::Light, FIRST, ACCENT);
        assert_eq!(t.len(), 2);
        assert_eq!(t[1].kind, -1);
        assert_eq!(t[1].ink, colour(plus_face(Appearance::Light).ink));
    }

    #[test]
    fn each_theme_keeps_its_own_choice_and_bad_values_are_the_first() {
        assert_eq!(Styles::from_json(&Value::Null), Styles::default());
        assert_eq!(Styles::from_json(&json!("2")), Styles::default());
        let s = Styles::from_json(
            &json!({"dark": 2, "oled": 0, "light": 9, "cream": "3", "noctua": 1.5}),
        );
        assert_eq!(s.get(Appearance::Dark), 2);
        for a in [
            Appearance::Oled,
            Appearance::Light,
            Appearance::Cream,
            Appearance::Noctua,
        ] {
            assert_eq!(s.get(a), FIRST, "{a:?}");
        }
        let mut s = Styles::default();
        assert!(s.set(Appearance::Cream, 4));
        assert!(!s.set(Appearance::Cream, 4) && !s.set(Appearance::Cream, 6));
        assert!(s.set(Appearance::Oled, 3));
        assert_eq!(Styles::from_json(&s.to_json()), s);
        // Through the profile: an old file without the key keeps working, and the other keys stay.
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(fb_win::names::SETTINGS_FILE);
        std::fs::write(
            &file,
            r#"{"foot_dock":{"items":["history"]},"appearance":"cream"}"#,
        )
        .unwrap();
        let t = crate::theme_glue::ThemeUi::new_with(dir.path(), Some(true));
        assert_eq!(t.dock_styles, Styles::default());
        crate::settings_file::update(&file, KEY, s.to_json()).unwrap();
        foot_dock::save(&file, &DockList::default()).unwrap();
        let t = crate::theme_glue::ThemeUi::new_with(dir.path(), Some(true));
        assert_eq!(t.dock_styles, s);
        assert_eq!(t.dock_styles.get(t.appearance), 4);
    }
}
