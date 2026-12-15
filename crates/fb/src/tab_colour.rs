//! Coloured tabs (look pick 9.1E, round T1): each tab row takes a wash of its site's colour.
//!
//! The colour comes from the site's icon: the strongest vivid hue among its pixels ([`dominant`]), else a quiet
//! neutral (an icon of greys, black or white), else, for a site with no icon yet, the hue [`hashed`] takes from its
//! host. The colour is kept per host ([`Cache`], in memory and in a small file in the profile, read back with every
//! field checked). [`wash`] turns a colour into the row's three washes (resting, hovered, in front) for one theme: the
//! colour is first made clean (vivid, not muddy, neither too dark nor too pale), then each wash's strength is lowered
//! until the row's text still reads at 4.5 to 1 on it. Pure and tested; the glue gives the washes to the window.

use std::collections::HashMap;

use serde_json::{Value, json};

use crate::png_image::Rgba;

pub type Rgb = (u8, u8, u8);

/// The `settings.json` key of the two choices.
pub const SETTINGS_KEY: &str = "tab_colours";
/// The cache's file in the profile.
pub const FILE: &str = "tab-colours.json";
/// The most hosts kept, in memory and in the file.
pub const CACHE_MAX: usize = 400;
/// The largest cache file read.
pub const FILE_MAX: u64 = 64 * 1024;
/// The longest host kept.
const HOST_MAX: usize = 120;

/// How strong the wash is (Settings, Tabs).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Intensity {
    Subtle,
    #[default]
    Normal,
    Strong,
}

impl Intensity {
    pub const ALL: [Intensity; 3] = [Intensity::Subtle, Intensity::Normal, Intensity::Strong];

    pub fn word(self) -> &'static str {
        match self {
            Intensity::Subtle => "subtle",
            Intensity::Normal => "normal",
            Intensity::Strong => "strong",
        }
    }

    pub fn index(self) -> i32 {
        Self::ALL
            .iter()
            .position(|i| *i == self)
            .map_or(1, |i| i as i32)
    }

    pub fn from_index(i: i32) -> Option<Self> {
        usize::try_from(i)
            .ok()
            .and_then(|i| Self::ALL.get(i).copied())
    }

    /// The strengths (resting, hovered, in front) before the contrast check, for a dark ground.
    fn alphas(self) -> (f32, f32, f32) {
        match self {
            Intensity::Subtle => (0.03, 0.09, 0.16),
            Intensity::Normal => (0.05, 0.14, 0.25),
            Intensity::Strong => (0.085, 0.20, 0.34),
        }
    }
}

/// The two choices: whether rows are coloured, and how strongly.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Prefs {
    pub on: bool,
    pub intensity: Intensity,
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            on: true,
            intensity: Intensity::Normal,
        }
    }
}

impl Prefs {
    /// From the `settings.json` value; anything missing or wrong keeps its default.
    pub fn from_value(v: &Value) -> Self {
        let d = Self::default();
        Self {
            on: v.get("on").and_then(Value::as_bool).unwrap_or(d.on),
            intensity: v
                .get("intensity")
                .and_then(Value::as_str)
                .and_then(|w| Intensity::ALL.into_iter().find(|i| i.word() == w))
                .unwrap_or(d.intensity),
        }
    }

    pub fn to_value(self) -> Value {
        json!({"on": self.on, "intensity": self.intensity.word()})
    }
}

/// What a site's colour is known as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Base {
    /// A vivid colour of the site's icon (or its host's hash).
    Colour(Rgb),
    /// An icon of greys, black or white: the row takes the theme's own ink, quietly.
    Neutral,
}

/// What an icon's pixels say.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Found {
    Colour(Rgb),
    /// The icon shows, but has no vivid hue.
    Neutral,
    /// Nothing to see (empty or see-through).
    Nothing,
}

/// The strongest hue cluster of an icon. Near-white, near-black and near-grey pixels and see-through ones count for
/// nothing; the rest are weighed by saturation and brightness in 24 hue bins, and the best bin with its two
/// neighbours gives the colour (the mean of its pixels).
pub fn dominant(img: &Rgba) -> Found {
    const BINS: usize = 24;
    let mut w = [0f64; BINS];
    let mut sum = [[0f64; 3]; BINS];
    let mut opaque = 0u32;
    for px in img.pixels.as_chunks::<4>().0 {
        let a = f64::from(px[3]);
        if a < 96.0 {
            continue;
        }
        opaque += 1;
        let (r, g, b) = (f64::from(px[0]), f64::from(px[1]), f64::from(px[2]));
        let (mx, mn) = (r.max(g).max(b), r.min(g).min(b));
        let v = mx / 255.0;
        let s = if mx == 0.0 { 0.0 } else { (mx - mn) / mx };
        if v < 0.16 || s < 0.24 || (v > 0.95 && s < 0.35) {
            continue;
        }
        let d = mx - mn;
        let h = if mx == r {
            ((g - b) / d).rem_euclid(6.0)
        } else if mx == g {
            (b - r) / d + 2.0
        } else {
            (r - g) / d + 4.0
        } * 60.0;
        let i = ((h / 15.0) as usize).min(BINS - 1);
        let weight = s * (0.4 + 0.6 * v) * (a / 255.0);
        w[i] += weight;
        sum[i][0] += r * weight;
        sum[i][1] += g * weight;
        sum[i][2] += b * weight;
    }
    if opaque == 0 {
        return Found::Nothing;
    }
    let near = |i: usize| [(i + BINS - 1) % BINS, i, (i + 1) % BINS];
    let score = |i: usize| near(i).iter().map(|j| w[*j]).sum::<f64>() + 0.5 * w[i];
    let best = (0..BINS)
        .max_by(|a, b| score(*a).total_cmp(&score(*b)))
        .unwrap_or(0);
    let total: f64 = near(best).iter().map(|j| w[*j]).sum();
    // Under one pixel in fifty with a hue: a grey icon with a stray coloured edge.
    if total < (f64::from(opaque) * 0.02).max(0.4) {
        return Found::Neutral;
    }
    let mut c = [0f64; 3];
    for j in near(best) {
        for (k, v) in c.iter_mut().enumerate() {
            *v += sum[j][k];
        }
    }
    let to = |v: f64| (v / total).round().clamp(0.0, 255.0) as u8;
    Found::Colour((to(c[0]), to(c[1]), to(c[2])))
}

/// The colour a site gets with no icon: the hue its host hashes to, vivid.
pub fn hashed(key: &str) -> Base {
    Base::Colour(crate::page_look::accent_colour(key))
}

// ---- The cache ----

/// The colours by host, at most [`CACHE_MAX`], the one used or set longest ago let go first.
#[derive(Default)]
pub struct Cache {
    map: HashMap<String, (Base, u64)>,
    clock: u64,
    /// Changed since it was last written.
    dirty: bool,
}

impl Cache {
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.map.len()
    }

    pub fn get(&self, host: &str) -> Option<Base> {
        self.map.get(host).map(|e| e.0)
    }

    /// Files `base` under `host`. True when what the host shows changed.
    pub fn put(&mut self, host: &str, base: Base) -> bool {
        if host.is_empty() || host.len() > HOST_MAX {
            return false;
        }
        self.clock += 1;
        if let Some(e) = self.map.get_mut(host) {
            e.1 = self.clock;
            if e.0 == base {
                return false;
            }
            e.0 = base;
            self.dirty = true;
            return true;
        }
        if self.map.len() >= CACHE_MAX
            && let Some(old) = self
                .map
                .iter()
                .min_by_key(|(_, e)| e.1)
                .map(|(k, _)| k.clone())
        {
            self.map.remove(&old);
        }
        self.map.insert(host.to_string(), (base, self.clock));
        self.dirty = true;
        true
    }

    /// True once after a change: the file is to be written.
    pub fn take_dirty(&mut self) -> bool {
        std::mem::take(&mut self.dirty)
    }

    /// The file's text: `[["host","#rrggbb"], ["host","n"]]`, the oldest first.
    pub fn encode(&self) -> String {
        let mut all: Vec<(&String, &(Base, u64))> = self.map.iter().collect();
        all.sort_by_key(|(_, e)| e.1);
        let rows: Vec<Value> = all
            .into_iter()
            .map(|(h, (b, _))| {
                let c = match b {
                    Base::Colour((r, g, bl)) => format!("#{r:02x}{g:02x}{bl:02x}"),
                    Base::Neutral => "n".to_string(),
                };
                json!([h, c])
            })
            .collect();
        Value::Array(rows).to_string()
    }

    /// A cache from the file's text. Every field is checked: a row that is not a short host with `n` or `#rrggbb` is
    /// dropped, the rest kept (the last [`CACHE_MAX`]); text that is not the shape gives an empty cache.
    pub fn decode(text: &str) -> Self {
        let mut c = Self::default();
        let Ok(Value::Array(rows)) = serde_json::from_str::<Value>(text) else {
            return c;
        };
        let skip = rows.len().saturating_sub(CACHE_MAX);
        for row in rows.into_iter().skip(skip) {
            let (Some(host), Some(col)) = (
                row.get(0).and_then(Value::as_str),
                row.get(1).and_then(Value::as_str),
            ) else {
                continue;
            };
            let ok_host = !host.is_empty()
                && host.len() <= HOST_MAX
                && host.chars().all(|ch| {
                    ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | ':' | '_' | '[' | ']')
                });
            if !ok_host {
                continue;
            }
            let base = if col == "n" {
                Base::Neutral
            } else if let Some(hex) = col.strip_prefix('#')
                && hex.len() == 6
                && hex.chars().all(|ch| ch.is_ascii_hexdigit())
                && let Ok(v) = u32::from_str_radix(hex, 16)
            {
                Base::Colour(((v >> 16) as u8, (v >> 8) as u8, v as u8))
            } else {
                continue;
            };
            c.put(host, base);
        }
        c.dirty = false;
        c
    }

    /// Reads the file (a missing, large or broken one gives an empty cache).
    pub fn read(file: &std::path::Path) -> Self {
        let Ok(f) = std::fs::File::open(file) else {
            return Self::default();
        };
        match fb_guard::read_capped_string(f, FILE_MAX) {
            Ok(text) => Self::decode(&text),
            Err(_) => Self::default(),
        }
    }
}

// ---- The wash ----

/// The theme's colours a row's text reads on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ground {
    /// The sidebar's colour as the eye gets it (over the window's ground when it has an alpha).
    pub side: Rgb,
    /// The hover chip's colour (white or black at a few per cent), which lies under a hovered row.
    pub chip: [u8; 4],
    /// The front row's text, and the other rows'.
    pub text: Rgb,
    pub soft: Rgb,
    pub dark: bool,
}

impl Ground {
    pub fn of(p: &fb_theme::look::Palette, dark: bool) -> Self {
        let over = |top: [u8; 4], under: Rgb| -> Rgb {
            let a = f32::from(top[3]) / 255.0;
            let m = |t: u8, u: u8| (f32::from(t) * a + f32::from(u) * (1.0 - a)).round() as u8;
            (m(top[0], under.0), m(top[1], under.1), m(top[2], under.2))
        };
        let ground = (p.ground_solid[0], p.ground_solid[1], p.ground_solid[2]);
        Self {
            side: over(p.side, ground),
            chip: p.wash_12,
            text: (p.text[0], p.text[1], p.text[2]),
            soft: (p.text_soft[0], p.text_soft[1], p.text_soft[2]),
            dark,
        }
    }
}

/// A row's three washes as RGBA, for one theme: resting, hovered, in front.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Wash {
    pub rest: [u8; 4],
    pub hover: [u8; 4],
    pub front: [u8; 4],
}

fn lin(c: u8) -> f64 {
    let c = f64::from(c) / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn lum(c: Rgb) -> f64 {
    0.2126 * lin(c.0) + 0.7152 * lin(c.1) + 0.0722 * lin(c.2)
}

/// WCAG contrast ratio.
pub fn contrast(a: Rgb, b: Rgb) -> f64 {
    let (x, y) = (lum(a), lum(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

fn over(top: Rgb, alpha: f32, under: Rgb) -> Rgb {
    let m = |t: u8, u: u8| (f32::from(t) * alpha + f32::from(u) * (1.0 - alpha)).round() as u8;
    (m(top.0, under.0), m(top.1, under.1), m(top.2, under.2))
}

fn rgb_to_hsl(c: Rgb) -> (f64, f64, f64) {
    let (r, g, b) = (
        f64::from(c.0) / 255.0,
        f64::from(c.1) / 255.0,
        f64::from(c.2) / 255.0,
    );
    let (mx, mn) = (r.max(g).max(b), r.min(g).min(b));
    let l = (mx + mn) / 2.0;
    let d = mx - mn;
    if d == 0.0 {
        return (0.0, 0.0, l);
    }
    let s = d / (1.0 - (2.0 * l - 1.0).abs());
    let h = if mx == r {
        ((g - b) / d).rem_euclid(6.0)
    } else if mx == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    } * 60.0;
    (h, s, l)
}

fn hsl_to_rgb(h: f64, s: f64, l: f64) -> Rgb {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let hp = h / 60.0;
    let x = c * (1.0 - (hp % 2.0 - 1.0).abs());
    let (r, g, b) = match hp as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c / 2.0;
    let to = |v: f64| ((v + m) * 255.0).round().clamp(0.0, 255.0) as u8;
    (to(r), to(g), to(b))
}

/// A site's colour made clean for a wash: its hue kept, its saturation brought into a vivid band (a washed-out icon
/// colour looks muddy once it is a tint) and its lightness into the band that reads on the theme.
pub fn clean(c: Rgb, dark: bool) -> Rgb {
    let (h, s, l) = rgb_to_hsl(c);
    let (lo, hi) = if dark { (0.52, 0.64) } else { (0.40, 0.54) };
    hsl_to_rgb(h, s.clamp(0.55, 0.92), l.clamp(lo, hi))
}

/// The three washes of `base` on `ground` at `k`'s strength. Each strength is lowered, in steps, until the row's text
/// reads at 4.5 to 1 on the colour it lies on (never below what the bare sidebar gives, when that is lower).
pub fn wash(base: Base, g: &Ground, k: Intensity) -> Wash {
    let colour = match base {
        Base::Colour(c) => clean(c, g.dark),
        Base::Neutral => g.text,
    };
    let (ar, ah, af) = k.alphas();
    // A light ground needs a little more of a colour to show.
    let boost = if g.dark { 1.0 } else { 1.15 };
    // Neutral rows (an icon with no hue) rest quieter than coloured ones.
    let calm = if matches!(base, Base::Neutral) {
        0.5
    } else {
        1.0
    };
    let chip_a = f32::from(g.chip[3]) / 255.0;
    let chip = (g.chip[0], g.chip[1], g.chip[2]);
    let fit = |a: f32, ink: Rgb, floor_ground: Rgb| -> f32 {
        let floor = contrast(ink, floor_ground).min(4.5);
        // Checked at the alpha the window gets (a whole number of 255ths).
        let q = |a: f32| (a * 255.0).round() / 255.0;
        let mut a = q(a * boost);
        for _ in 0..60 {
            if a <= 0.004 || contrast(ink, over(colour, a, floor_ground)) >= floor {
                break;
            }
            a = q(a * 0.92).min(a - 1.0 / 255.0);
        }
        a.max(0.0)
    };
    let under_hover = over(chip, chip_a, g.side);
    let hover = fit(ah, g.soft, under_hover);
    let front = fit(af, g.text, g.side);
    // The resting wash is never the strongest (a lower strength only reads better).
    let rest = fit(ar * calm / boost, g.soft, g.side).min(hover).min(front);
    let px = |a: f32| {
        [
            colour.0,
            colour.1,
            colour.2,
            (a * 255.0).round().clamp(0.0, 255.0) as u8,
        ]
    };
    Wash {
        rest: px(rest),
        hover: px(hover),
        front: px(front),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fb_theme::look::Palette;

    fn img(w: u32, h: u32, f: impl Fn(u32, u32) -> [u8; 4]) -> Rgba {
        let mut pixels = Vec::new();
        for y in 0..h {
            for x in 0..w {
                pixels.extend(f(x, y));
            }
        }
        Rgba {
            width: w,
            height: h,
            pixels,
        }
    }

    #[test]
    fn a_red_icon_on_white_is_red_and_grey_ones_are_neutral() {
        // A red disc on a see-through ground with a white play triangle, as a video site's icon.
        let red = img(32, 32, |x, y| {
            let (dx, dy) = (x as i32 - 16, y as i32 - 16);
            if dx * dx + dy * dy > 15 * 15 {
                [0, 0, 0, 0]
            } else if dx.abs() < 4 && dy.abs() < 4 {
                [255, 255, 255, 255]
            } else {
                [229, 45, 39, 255]
            }
        });
        assert_eq!(dominant(&red), Found::Colour((229, 45, 39)));
        let black = img(16, 16, |_, _| [20, 20, 22, 255]);
        let white = img(16, 16, |_, _| [250, 250, 250, 255]);
        let grey = img(16, 16, |x, _| {
            let v = (x * 12) as u8;
            [v, v, v, 255]
        });
        assert_eq!(dominant(&black), Found::Neutral);
        assert_eq!(dominant(&white), Found::Neutral);
        assert_eq!(dominant(&grey), Found::Neutral);
        assert_eq!(
            dominant(&img(8, 8, |_, _| [200, 10, 10, 0])),
            Found::Nothing
        );
        assert_eq!(
            dominant(&Rgba {
                width: 0,
                height: 0,
                pixels: vec![]
            }),
            Found::Nothing
        );
    }

    #[test]
    fn the_strongest_hue_wins_and_a_stray_edge_does_not() {
        // Mostly blue with a little green: blue. A grey icon with one red pixel: neutral.
        let mix = img(20, 20, |x, _| {
            if x < 3 {
                [30, 200, 90, 255]
            } else {
                [40, 110, 230, 255]
            }
        });
        let Found::Colour(c) = dominant(&mix) else {
            panic!("a colour");
        };
        assert!(c.2 > c.0 && c.2 > c.1, "blue: {c:?}");
        let stray = img(32, 32, |x, y| {
            if x == 0 && y == 0 {
                [220, 20, 20, 255]
            } else {
                [120, 120, 120, 255]
            }
        });
        assert_eq!(dominant(&stray), Found::Neutral);
    }

    #[test]
    fn the_cache_keeps_the_newest_and_reads_back_only_what_is_valid() {
        let mut c = Cache::default();
        assert!(c.put("a.example", Base::Colour((1, 2, 3))));
        assert!(!c.put("a.example", Base::Colour((1, 2, 3))));
        assert!(c.put("a.example", Base::Neutral));
        assert!(!c.put("", Base::Neutral));
        assert!(!c.put(&"x".repeat(HOST_MAX + 1), Base::Neutral));
        for i in 0..CACHE_MAX + 10 {
            c.put(&format!("h{i}.example"), Base::Colour((i as u8, 9, 9)));
        }
        assert_eq!(c.len(), CACHE_MAX);
        assert!(c.get("a.example").is_none(), "the oldest went first");
        assert!(c.get(&format!("h{}.example", CACHE_MAX + 9)).is_some());
        let back = Cache::decode(&c.encode());
        assert_eq!(back.len(), CACHE_MAX);
        assert_eq!(
            back.get("h20.example"),
            Some(Base::Colour((20, 9, 9))),
            "the colour survives the file"
        );
        // Wrong shapes and fields.
        assert_eq!(Cache::decode("not json").len(), 0);
        assert_eq!(Cache::decode("{\"a\":1}").len(), 0);
        let bad = r##"[["ok.example","#a1b2c3"],["bad host","#a1b2c3"],["c.example","#a1b2c"],["d.example","red"],
            ["e.example","#zzzzzz"],[1,2],["f.example",3],["g.example","n"],["h.example","#+12345"]]"##;
        let c = Cache::decode(bad);
        assert_eq!(c.len(), 2);
        assert_eq!(c.get("ok.example"), Some(Base::Colour((0xa1, 0xb2, 0xc3))));
        assert_eq!(c.get("g.example"), Some(Base::Neutral));
    }

    #[test]
    fn the_choices_read_back_and_a_wrong_value_keeps_the_default() {
        let p = Prefs {
            on: false,
            intensity: Intensity::Strong,
        };
        assert_eq!(Prefs::from_value(&p.to_value()), p);
        assert_eq!(Prefs::from_value(&Value::Null), Prefs::default());
        assert_eq!(
            Prefs::from_value(&json!({"on": 3, "intensity": "loud"})),
            Prefs::default()
        );
        assert!(Prefs::default().on);
        for i in Intensity::ALL {
            assert_eq!(Intensity::from_index(i.index()), Some(i));
        }
    }

    fn palettes() -> Vec<(&'static str, Palette, bool)> {
        vec![
            ("dark", Palette::dark(), true),
            ("oled", Palette::oled(), true),
            ("light", Palette::light(), false),
            ("cream", Palette::cream(), false),
            ("noctua", Palette::noctua(), true),
            ("glass", Palette::glass(), true),
        ]
    }

    /// Many colours (the colour wheel at several saturations and lights, the greys, the extremes) in the six themes at
    /// every strength: the text reads at 4.5 to 1 (or as well as the bare sidebar does) on every wash, and the hovered
    /// and front washes show more than the resting one.
    #[test]
    fn text_reads_on_every_wash_in_every_theme() {
        let mut colours: Vec<Base> = vec![Base::Neutral];
        for h in (0..360).step_by(12) {
            for s in [0.2, 0.5, 0.8, 1.0] {
                for l in [0.15, 0.35, 0.5, 0.7, 0.9] {
                    colours.push(Base::Colour(hsl_to_rgb(f64::from(h), s, l)));
                }
            }
        }
        colours.extend([
            Base::Colour((0, 0, 0)),
            Base::Colour((255, 255, 255)),
            Base::Colour((255, 255, 0)),
            Base::Colour((0, 0, 255)),
            Base::Colour((229, 45, 39)),
        ]);
        for (name, pal, dark) in palettes() {
            let g = Ground::of(&pal, dark);
            let chip_a = f32::from(g.chip[3]) / 255.0;
            for k in Intensity::ALL {
                let mut shown = 0;
                for base in &colours {
                    let w = wash(*base, &g, k);
                    let px = |c: [u8; 4]| ((c[0], c[1], c[2]), f32::from(c[3]) / 255.0);
                    let (cr, ar) = px(w.rest);
                    let (ch, ah) = px(w.hover);
                    let (cf, af) = px(w.front);
                    let under_hover = over((g.chip[0], g.chip[1], g.chip[2]), chip_a, g.side);
                    let checks = [
                        ("rest", g.soft, over(cr, ar, g.side), g.side),
                        ("hover", g.soft, over(ch, ah, under_hover), under_hover),
                        ("front", g.text, over(cf, af, g.side), g.side),
                    ];
                    for (which, ink, on, bare) in checks {
                        let floor = contrast(ink, bare).min(4.5);
                        assert!(
                            contrast(ink, on) >= floor - 0.05,
                            "{name} {k:?} {base:?} {which}: {:.2} < {floor:.2}",
                            contrast(ink, on)
                        );
                    }
                    assert!(af >= ar - 0.001 && ah >= ar - 0.001, "{name} {base:?}");
                    if af > 0.05 {
                        shown += 1;
                    }
                }
                // The check must not be passed by never showing anything.
                assert!(
                    shown * 10 > colours.len() * 8,
                    "{name} {k:?}: only {shown} of {} show a front wash",
                    colours.len()
                );
            }
        }
    }

    #[test]
    fn a_clean_colour_is_vivid_and_in_its_band_and_keeps_its_hue() {
        let muddy = (120, 110, 100);
        let (_, s, l) = rgb_to_hsl(clean(muddy, true));
        assert!(s >= 0.5 && (0.5..=0.66).contains(&l), "{s} {l}");
        let (h0, ..) = rgb_to_hsl((229, 45, 39));
        let (h1, ..) = rgb_to_hsl(clean((229, 45, 39), false));
        assert!((h0 - h1).abs() < 4.0, "{h0} {h1}");
    }

    #[test]
    fn stronger_settings_show_more() {
        let g = Ground::of(&Palette::dark(), true);
        let c = Base::Colour((46, 125, 235));
        let a = |k| wash(c, &g, k).front[3];
        assert!(a(Intensity::Subtle) < a(Intensity::Normal));
        assert!(a(Intensity::Normal) < a(Intensity::Strong));
    }
}
