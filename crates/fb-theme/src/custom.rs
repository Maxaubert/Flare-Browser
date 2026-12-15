//! The person's own colours on top of a theme (look plan H2): an accent colour, a background tint and the window
//! material. Pure: a [`Custom`] and a palette in, a palette out. The app applies it in one place (`ThemeUi::look`), so
//! the start, a theme change, the sun and Windows' mode all get the same result.

use crate::look::{Palette, Rgba};

pub type Rgb = [u8; 3];

/// The ten accent swatches of the picker (the first is the browser's own orange).
pub const ACCENTS: [(&str, Rgb); 10] = [
    ("Orange", [0xfe, 0x8f, 0x34]),
    ("Red", [0xf0, 0x4f, 0x4f]),
    ("Pink", [0xe8, 0x5c, 0xa8]),
    ("Violet", [0x8f, 0x73, 0xff]),
    ("Blue", [0x3d, 0x8b, 0xfd]),
    ("Sky", [0x35, 0xb4, 0xe8]),
    ("Teal", [0x22, 0xb8, 0xa6]),
    ("Green", [0x4c, 0xc2, 0x5e]),
    ("Yellow", [0xe8, 0xc5, 0x2c]),
    ("Grey", [0x9a, 0xa0, 0xaa]),
];

/// The background tint's hue (none leaves the theme's greys alone).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Tint {
    #[default]
    None,
    Cool,
    Warm,
    Green,
    Purple,
    Rose,
}

impl Tint {
    pub const ALL: [Tint; 6] = [
        Tint::None,
        Tint::Cool,
        Tint::Warm,
        Tint::Green,
        Tint::Purple,
        Tint::Rose,
    ];

    pub fn word(self) -> &'static str {
        match self {
            Tint::None => "none",
            Tint::Cool => "cool",
            Tint::Warm => "warm",
            Tint::Green => "green",
            Tint::Purple => "purple",
            Tint::Rose => "rose",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Tint::None => "None",
            Tint::Cool => "Cool",
            Tint::Warm => "Warm",
            Tint::Green => "Green",
            Tint::Purple => "Purple",
            Tint::Rose => "Rose",
        }
    }

    pub fn from_word(w: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|t| t.word() == w)
    }

    pub fn index(self) -> i32 {
        Self::ALL.iter().position(|t| *t == self).unwrap_or(0) as i32
    }

    pub fn from_index(i: i32) -> Option<Self> {
        usize::try_from(i)
            .ok()
            .and_then(|i| Self::ALL.get(i).copied())
    }

    /// The hue the greys lean to (a saturated mid colour; its brightness is matched to each surface).
    pub fn colour(self) -> Rgb {
        match self {
            Tint::None => [0x80, 0x80, 0x80],
            Tint::Cool => [0x3c, 0x6e, 0xd0],
            Tint::Warm => [0xc8, 0x82, 0x32],
            Tint::Green => [0x2c, 0xa0, 0x58],
            Tint::Purple => [0x84, 0x52, 0xd8],
            Tint::Rose => [0xd0, 0x4c, 0x78],
        }
    }
}

/// Whether the window can draw over the desktop.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Material {
    #[default]
    Solid,
    /// Windows 11's Mica behind the sidebar and top row. Experimental: it needs a see-through window.
    Mica,
    /// The sidebar and top row are faint tints of the ink over the ground (the Liquid glass surfaces on any theme).
    GlassTint,
}

impl Material {
    pub const ALL: [Material; 3] = [Material::Solid, Material::Mica, Material::GlassTint];

    pub fn word(self) -> &'static str {
        match self {
            Material::Solid => "solid",
            Material::Mica => "mica",
            Material::GlassTint => "glass",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Material::Solid => "Solid",
            Material::Mica => "Mica (experimental)",
            Material::GlassTint => "Glass tint",
        }
    }

    pub fn from_word(w: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.word() == w)
    }

    pub fn index(self) -> i32 {
        Self::ALL.iter().position(|m| *m == self).unwrap_or(0) as i32
    }

    pub fn from_index(i: i32) -> Option<Self> {
        usize::try_from(i)
            .ok()
            .and_then(|i| Self::ALL.get(i).copied())
    }
}

/// Everything the person adds to a theme.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Custom {
    /// None: the theme's own accent.
    pub accent: Option<Rgb>,
    pub tint: Tint,
    /// 0 to 1.
    pub strength: f32,
    pub material: Material,
}

impl Custom {
    pub const DEFAULT_STRENGTH: f32 = 0.5;

    pub fn new() -> Self {
        Self {
            strength: Self::DEFAULT_STRENGTH,
            ..Self::default()
        }
    }
}

/// `#rgb`, `#rrggbb` or the same without the `#` (case-blind); anything else is None.
pub fn parse_hex(text: &str) -> Option<Rgb> {
    let t = text.trim().trim_start_matches('#');
    if !t.is_ascii() {
        return None;
    }
    let h = |s: &str| u8::from_str_radix(s, 16).ok();
    match t.len() {
        3 => {
            let d = |i: usize| h(&t[i..=i]).map(|v| v * 17);
            Some([d(0)?, d(1)?, d(2)?])
        }
        6 => Some([h(&t[0..2])?, h(&t[2..4])?, h(&t[4..6])?]),
        _ => None,
    }
}

pub fn to_hex(c: Rgb) -> String {
    format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])
}

fn lin(v: u8) -> f32 {
    let c = f32::from(v) / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// WCAG relative luminance.
pub fn luminance(c: Rgb) -> f32 {
    0.2126 * lin(c[0]) + 0.7152 * lin(c[1]) + 0.0722 * lin(c[2])
}

/// WCAG contrast ratio, 1 to 21.
pub fn contrast(a: Rgb, b: Rgb) -> f32 {
    let (x, y) = (luminance(a), luminance(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    let one = |x: u8, y: u8| {
        (f32::from(x) + (f32::from(y) - f32::from(x)) * t.clamp(0.0, 1.0)).round() as u8
    };
    [one(a[0], b[0]), one(a[1], b[1]), one(a[2], b[2])]
}

/// The text colour for a fill: near black or white, whichever reads better on `fill`.
pub fn ink_on(fill: Rgb) -> Rgb {
    const DARK: Rgb = [0x16, 0x11, 0x0a];
    const LIGHT: Rgb = [0xff, 0xff, 0xff];
    if contrast(DARK, fill) >= contrast(LIGHT, fill) {
        DARK
    } else {
        LIGHT
    }
}

/// `c` moved toward white (on a dark ground) or black (on a light one) until it holds `floor` against `ground`.
pub fn readable(c: Rgb, ground: Rgb, floor: f32, dark: bool) -> Rgb {
    let to = if dark { [255, 255, 255] } else { [0, 0, 0] };
    let mut out = c;
    for i in 0..=20 {
        out = mix(c, to, i as f32 * 0.05);
        if contrast(out, ground) >= floor {
            break;
        }
    }
    out
}

fn rgba(c: Rgb, a: u8) -> Rgba {
    [c[0], c[1], c[2], a]
}

/// Sets the accent family from one colour: the fill, its hover shade, the accent-coloured text (held at 4.5 on the
/// ground), the text on the fill (dark or white, whichever has more contrast) and the selection wash.
fn set_accent(p: &mut Palette, c: Rgb, dark: bool) {
    let ground = [p.ground_solid[0], p.ground_solid[1], p.ground_solid[2]];
    p.accent = rgba(c, 0xff);
    p.accent_hi = rgba(mix(c, [255, 255, 255], 0.22), 0xff);
    p.accent_ink = rgba(readable(c, ground, 4.5, dark), 0xff);
    p.on_accent = rgba(ink_on(c), 0xff);
    p.selection = rgba(c, if dark { 0x59 } else { 0x40 });
}

/// The surfaces a background tint moves: opaque grounds and cards (their alpha is kept).
fn tint_tokens(p: &mut Palette) -> [&mut Rgba; 10] {
    [
        &mut p.ground,
        &mut p.ground_solid,
        &mut p.title,
        &mut p.side,
        &mut p.side_flat,
        &mut p.card_ground,
        &mut p.card_ground_alt,
        &mut p.card_raised,
        &mut p.popup_ground,
        &mut p.chip_tint,
    ]
}

fn tint_one(tok: &mut Rgba, hue: Rgb, amount: f32) {
    let cur = [tok[0], tok[1], tok[2]];
    // The tint's colour at the surface's own brightness (with a floor so pure black can take some), so a tint
    // changes the hue and leaves the light or dark of each surface where the theme put it.
    let want = luminance(cur).max(0.004);
    let end: Rgb = if want > luminance(hue) {
        [255, 255, 255]
    } else {
        [0, 0, 0]
    };
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    for _ in 0..14 {
        let mid = (lo + hi) / 2.0;
        let l = luminance(mix(hue, end, mid));
        // Moving toward white raises the light, toward black lowers it.
        if (l < want) == (end[0] == 255) {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    let target = mix(hue, end, (lo + hi) / 2.0);
    let m = mix(cur, target, amount);
    tok[0] = m[0];
    tok[1] = m[1];
    tok[2] = m[2];
}

/// The faint glass surfaces on any theme: the sidebar and top row become a few percent of the ink over the ground.
fn glass_surfaces(p: &mut Palette, dark: bool) {
    if dark {
        p.title = [255, 255, 255, 0x0d];
        p.side = [255, 255, 255, 0x0f];
        p.side_flat = [255, 255, 255, 0x17];
        p.divider = [255, 255, 255, 0x29];
        p.line = [255, 255, 255, 0x29];
    } else {
        p.title = [0, 0, 0, 0x08];
        p.side = [0, 0, 0, 0x0c];
        p.side_flat = [255, 255, 255, 0x80];
        p.divider = [0, 0, 0, 0x24];
        p.line = [0, 0, 0, 0x1c];
    }
}

/// `p` with the person's choices on it. `dark`: the theme's side.
pub fn apply(mut p: Palette, dark: bool, c: &Custom) -> Palette {
    if c.tint != Tint::None && c.strength > 0.0 {
        let (hue, amount) = (c.tint.colour(), c.strength.clamp(0.0, 1.0) * 0.9);
        for t in tint_tokens(&mut p) {
            tint_one(t, hue, amount);
        }
    }
    if c.material == Material::GlassTint {
        glass_surfaces(&mut p, dark);
    }
    if let Some(a) = c.accent {
        set_accent(&mut p, a, dark);
    }
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_parses_and_rejects() {
        assert_eq!(parse_hex("#fe8f34"), Some([0xfe, 0x8f, 0x34]));
        assert_eq!(parse_hex("FE8F34"), Some([0xfe, 0x8f, 0x34]));
        assert_eq!(parse_hex(" #f80 "), Some([0xff, 0x88, 0x00]));
        for bad in [
            "", "#", "#12", "#12345", "#1234567", "#gg0000", "orange", "#ff80é",
        ] {
            assert_eq!(parse_hex(bad), None, "{bad}");
        }
        assert_eq!(to_hex([1, 2, 255]), "#0102ff");
    }

    #[test]
    fn the_text_on_an_accent_flips_with_its_brightness() {
        assert_eq!(ink_on([0xff, 0xf0, 0x80]), [0x16, 0x11, 0x0a]);
        assert_eq!(ink_on([0x14, 0x20, 0x90]), [255, 255, 255]);
        // Every swatch, on every theme, has text that reads on it.
        for (_, c) in ACCENTS {
            assert!(contrast(ink_on(c), c) >= 4.5);
        }
    }

    #[test]
    fn an_accent_gives_readable_ink_on_dark_and_light() {
        let cases = [
            (Palette::dark(), true),
            (Palette::oled(), true),
            (Palette::noctua(), true),
            (Palette::light(), false),
            (Palette::cream(), false),
        ];
        for (base, dark) in cases {
            for (name, c) in ACCENTS {
                let custom = Custom {
                    accent: Some(c),
                    ..Custom::new()
                };
                let p = apply(base.clone(), dark, &custom);
                let g = [p.ground[0], p.ground[1], p.ground[2]];
                assert_eq!(&p.accent[..3], &c[..], "{name}");
                assert!(
                    contrast([p.accent_ink[0], p.accent_ink[1], p.accent_ink[2]], g) >= 4.5,
                    "{name} ink on {dark} ground {g:?}"
                );
                assert!(
                    contrast([p.on_accent[0], p.on_accent[1], p.on_accent[2]], c) >= 4.5,
                    "{name} text on fill"
                );
            }
        }
    }

    #[test]
    fn no_choices_changes_nothing() {
        let d = Palette::dark();
        assert_eq!(apply(d.clone(), true, &Custom::new()), d);
        let zero = Custom {
            tint: Tint::Cool,
            strength: 0.0,
            ..Custom::new()
        };
        assert_eq!(apply(d.clone(), true, &zero), d);
    }

    #[test]
    fn a_tint_leans_the_greys_and_keeps_their_brightness() {
        for (base, dark) in [(Palette::dark(), true), (Palette::light(), false)] {
            for tint in &Tint::ALL[1..] {
                let c = Custom {
                    tint: *tint,
                    strength: 1.0,
                    ..Custom::new()
                };
                let p = apply(base.clone(), dark, &c);
                let (a, b) = (base.ground, p.ground);
                let moved: i32 = (0..3)
                    .map(|i| (i32::from(a[i]) - i32::from(b[i])).abs())
                    .sum();
                assert!(moved >= 8, "{tint:?} leans: {a:?} {b:?}");
                let (la, lb) = (luminance([a[0], a[1], a[2]]), luminance([b[0], b[1], b[2]]));
                assert!(
                    (la - lb).abs() < 0.03,
                    "{tint:?} keeps the light: {la} {lb}"
                );
                // Text still reads on the tinted ground.
                assert!(contrast([p.text[0], p.text[1], p.text[2]], [b[0], b[1], b[2]]) >= 7.0);
                assert_eq!(b[3], 0xff);
            }
        }
    }

    #[test]
    fn a_stronger_tint_moves_further() {
        let at = |s: f32| {
            let c = Custom {
                tint: Tint::Purple,
                strength: s,
                ..Custom::new()
            };
            let g = apply(Palette::dark(), true, &c).ground;
            g[..3].iter().max().unwrap() - g[..3].iter().min().unwrap()
        };
        assert!(at(0.25) < at(0.6) && at(0.6) < at(1.0));
    }

    #[test]
    fn glass_tint_makes_the_panels_faint() {
        let c = Custom {
            material: Material::GlassTint,
            ..Custom::new()
        };
        let p = apply(Palette::dark(), true, &c);
        assert!(p.side[3] > 0 && p.side[3] < 0x40);
        let l = apply(Palette::light(), false, &c);
        assert!(l.side[3] > 0 && l.side[3] < 0x40 && l.side[0] == 0);
    }

    #[test]
    fn words_round_trip() {
        for t in Tint::ALL {
            assert_eq!(Tint::from_word(t.word()), Some(t));
            assert_eq!(Tint::from_index(t.index()), Some(t));
        }
        for m in Material::ALL {
            assert_eq!(Material::from_word(m.word()), Some(m));
            assert_eq!(Material::from_index(m.index()), Some(m));
        }
    }
}
