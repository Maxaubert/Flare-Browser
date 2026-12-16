//! The palette the chrome draws with (look plan P1). One list of tokens: its names, the Slint setters in the app
//! and the dark values. `Palette::dark()` is today's look; `crates/fb/ui/theme.slint` has the same values as its
//! defaults and a test in `fb` keeps both equal.

/// One colour as red, green, blue, alpha.
pub type Rgba = [u8; 4];

pub(crate) const fn rgba(v: u32) -> Rgba {
    [(v >> 24) as u8, (v >> 16) as u8, (v >> 8) as u8, v as u8]
}

/// Calls `$m!` with `name: setter = 0xDARK, 0xLIGHT,` (each 0xRRGGBBAA) for every token, once. The app builds its Slint setters from it.
#[macro_export]
macro_rules! palette_tokens {
    ($m:ident) => {
        $m! {
        ground: set_ground = 0x171717ff, 0xf4f5f6ff,
        text: set_text = 0xdedacfff, 0x1b2230ff,
        text_soft: set_text_soft = 0xc2bfb5ff, 0x3d4658ff,
        icon: set_icon = 0x929089ff, 0x5f697aff,
        dim: set_dim = 0x929089ff, 0x5f697aff,
        dim2: set_dim2 = 0x716f6aff, 0x788294ff,
        hover: set_hover = 0xffffff0f, 0x0000000c,
        hover_hi: set_hover_hi = 0xffffff1c, 0x00000016,
        divider: set_divider = 0xffffff12, 0x1b223016,
        accent: set_accent = 0xfe8f34ff, 0xfe8f34ff,
        accent_hi: set_accent_hi = 0xf6a25bff, 0xf6a25bff,
        accent_ink: set_accent_ink = 0xf6a25bff, 0xa8520eff,
        close_hover: set_close_hover = 0xfb2c36cc, 0xfb2c36cc,
        // The flat window buttons' Close (pick 15.1A, Windows 11's red).
        close_flat: set_close_flat = 0xc42b1cff, 0xc42b1cff,
        title: set_title = 0x171717ff, 0xf4f5f6ff,
        ground_solid: set_ground_solid = 0x171717ff, 0xf4f5f6ff,
        side: set_side = 0x131313ff, 0xe6eaf0ff,
        side_flat: set_side_flat = 0x1f1f1eff, 0xffffffff,
        field: set_field = 0xffffff0a, 0xffffffd9,
        on_accent: set_on_accent = 0x1d1306ff, 0x2a1503ff,
        knob: set_knob = 0xf2efe6ff, 0xffffffff,
        danger: set_danger = 0xf0a39aff, 0xb4281cff,
        surface: set_surface = 0xffffff08, 0x00000008,
        row_hover: set_row_hover = 0xffffff0a, 0x0000000a,
        line: set_line = 0xffffff0f, 0x1b223012,
        selection: set_selection = 0xfe8f3459, 0xfe8f3440,
        on_strong: set_on_strong = 0xffffffff, 0xffffffff,
        scrim_base: set_scrim_base = 0x000000ff, 0x000000ff,
        scrim: set_scrim = 0x00000059, 0x00000040,
        shadow_soft: set_shadow_soft = 0x00000059, 0x0000002e,
        shadow_tip: set_shadow_tip = 0x00000073, 0x00000073,
        shadow_card: set_shadow_card = 0x00000080, 0x00000040,
        shadow_menu: set_shadow_menu = 0x0000008c, 0x00000047,
        shadow_pop: set_shadow_pop = 0x00000099, 0x0000004d,
        shadow_omni: set_shadow_omni = 0x000000b0, 0x00000059,
        wash_06: set_wash_06 = 0xffffff06, 0x00000006,
        wash_08: set_wash_08 = 0xffffff08, 0x00000008,
        wash_0a: set_wash_0a = 0xffffff0a, 0x0000000a,
        wash_0d: set_wash_0d = 0xffffff0d, 0x0000000d,
        wash_0f: set_wash_0f = 0xffffff0f, 0x0000000f,
        wash_10: set_wash_10 = 0xffffff10, 0x00000010,
        wash_12: set_wash_12 = 0xffffff12, 0x00000012,
        wash_14: set_wash_14 = 0xffffff14, 0x00000014,
        wash_1f: set_wash_1f = 0xffffff1f, 0x0000001f,
        wash_2e: set_wash_2e = 0xffffff2e, 0x0000002e,
        violet: set_violet = 0x7a5cffff, 0x7a5cffff,
        violet_hi: set_violet_hi = 0x8f73ffff, 0x8f73ffff,
        violet_wash: set_violet_wash = 0x7a6cff1c, 0x7a6cff1c,
        violet_wash_hi: set_violet_wash_hi = 0x7a6cff1f, 0x7a6cff1f,
        violet_sel: set_violet_sel = 0x7a6cff66, 0x7a6cff66,
        violet_edge: set_violet_edge = 0x7a6cff80, 0x7a6cff80,
        violet_edge_mid: set_violet_edge_mid = 0x7a6cff8c, 0x7a6cff8c,
        violet_edge_hi: set_violet_edge_hi = 0x7a6cff99, 0x7a6cff99,
        link: set_link = 0xb9a8ffff, 0x5b3fd6ff,
        link_wash: set_link_wash = 0xb9a8ff66, 0x5b3fd633,
        caret: set_caret = 0xa98bffff, 0x6a4be0ff,
        violet_ink: set_violet_ink = 0xc9a0ffff, 0x7a3fd0ff,
        card_ground: set_card_ground = 0x1c1c1bff, 0xffffffff,
        card_ground_alt: set_card_ground_alt = 0x1c1c1cff, 0xffffffff,
        card_raised: set_card_raised = 0x2a2a29ff, 0xe9edf3ff,
        popup_ground: set_popup_ground = 0x1b1b1af0, 0xfffffff0,
        edge_text: set_edge_text = 0xdedacf1a, 0x1b22301a,
        chip_tint: set_chip_tint = 0x3b3f46ff, 0xd9dde3ff,
        face_edge: set_face_edge = 0x6f5ae0ff, 0x6f5ae0ff,
        face_ground: set_face_ground = 0x14161cff, 0xf3f1ffff,
        face_popup: set_face_popup = 0x1b1b1fff, 0xffffffff,
        face_ink: set_face_ink = 0xf3f1ecff, 0x1c1b22ff,
        tip_ground: set_tip_ground = 0x272625ff, 0x272625ff,
        tip_ink: set_tip_ink = 0xdedacfff, 0xdedacfff,
        tip_dim: set_tip_dim = 0x929089ff, 0x929089ff,
        tip_edge: set_tip_edge = 0xdedacf1f, 0xdedacf1f,
        // A download that went well and one that failed (pick 8.4F): the badge on the file's tile and the failed bar.
        ok: set_ok = 0x3ecf8eff, 0x1f9a63ff,
        ok_ink: set_ok_ink = 0x0c2a1cff, 0xffffffff,
        fail: set_fail = 0xff5c5cff, 0xd9372bff,
        }
    };
}

fn mix_rgba(a: Rgba, b: Rgba, t: f32) -> Rgba {
    let t = t.clamp(0.0, 1.0);
    let one = |x: u8, y: u8| (f32::from(x) + (f32::from(y) - f32::from(x)) * t).round() as u8;
    [
        one(a[0], b[0]),
        one(a[1], b[1]),
        one(a[2], b[2]),
        one(a[3], b[3]),
    ]
}

macro_rules! define_palette {
    ($($name:ident: $setter:ident = $dark:expr, $light:expr,)*) => {
        /// All colour tokens of one look.
        #[derive(Clone, Debug, PartialEq, Eq)]
        pub struct Palette {
            $(pub $name: Rgba,)*
        }

        impl Palette {
            /// The dark palette: the colours Flare Browser has always drawn.
            pub const fn dark() -> Self {
                Self { $($name: rgba($dark),)* }
            }

            /// The light palette (look plan P2, mockup 1.1D "paper"): warm paper, dark ink, the same accent.
            pub const fn light() -> Self {
                Self { $($name: rgba($light),)* }
            }

            /// The liquid glass palette (look plan P7, page 18 in its "what Flare can draw" mode): the dark one with a
            /// cool ground, translucent surfaces and bright 1 px edge lines. See [`glass_overrides`].
            pub const fn glass() -> Self {
                glass_overrides(Self::dark())
            }

            /// OLED: [`oled_overrides`] on the dark palette.
            pub const fn oled() -> Self {
                crate::palettes::oled_overrides(Self::dark())
            }

            /// Cream: [`cream_overrides`] on the light palette.
            pub const fn cream() -> Self {
                crate::palettes::cream_overrides(Self::light())
            }

            /// Noctua: [`noctua_overrides`] on the dark palette.
            pub const fn noctua() -> Self {
                crate::palettes::noctua_overrides(Self::dark())
            }

            /// This palette moved `t` (0 to 1) of the way to `other`, token by token (the theme change's cross-fade).
            pub fn mix(&self, other: &Palette, t: f32) -> Palette {
                Self { $($name: mix_rgba(self.$name, other.$name, t),)* }
            }

            /// Every token as (Slint name with hyphens, colour), in list order.
            pub fn tokens(&self) -> Vec<(String, Rgba)> {
                vec![$((stringify!($name).replace('_', "-"), self.$name),)*]
            }
        }
    };
}

palette_tokens!(define_palette);

/// The tokens glass changes on top of the dark palette; the rest (accent, violet, tooltips, status colours) stay.
///
/// Flare draws no live blur and no refraction, so glass here is a flat tint: the page area and the window's own
/// ground are a cool dark (`#16181f`, the mockup's `22 22 24` leaning blue); the sidebar, top row and fields are white
/// at a few percent over it; edges are 1 px lines at 16 % white (the mockup's `--ln`); shadows are fainter because
/// glass casts almost none. Floating bars and popups keep an alpha of 0xe0 or more: they sit over the page's frozen
/// picture (blurred once, `still_blur.rs`), never over a live backdrop.
pub const fn glass_overrides(d: Palette) -> Palette {
    Palette {
        ground: rgba(0x16181fff),
        ground_solid: rgba(0x16181fff),
        title: rgba(0xffffff0d),
        side: rgba(0xffffff0f),
        side_flat: rgba(0x232733fa),
        text: rgba(0xece9dfff),
        text_soft: rgba(0xcbc8bdff),
        // The fainter inks are lifted (look W3): over a bright or vivid wallpaper the old greys read at about 3 to 1.
        icon: rgba(0xd2cec3ff),
        dim: rgba(0xc4c0b4ff),
        dim2: rgba(0x9f9c92ff),
        hover: rgba(0xffffff17),
        hover_hi: rgba(0xffffff2b),
        divider: rgba(0xffffff29),
        line: rgba(0xffffff29),
        field: rgba(0xffffff12),
        surface: rgba(0xffffff0d),
        row_hover: rgba(0xffffff14),
        edge_text: rgba(0xece9df29),
        shadow_soft: rgba(0x00000033),
        shadow_card: rgba(0x00000040),
        shadow_menu: rgba(0x00000047),
        shadow_pop: rgba(0x0000004d),
        shadow_omni: rgba(0x00000059),
        card_ground: rgba(0x1c1f27e6),
        card_ground_alt: rgba(0x1c1f27e6),
        card_raised: rgba(0x2a2e39ff),
        popup_ground: rgba(0x181b22e6),
        chip_tint: rgba(0x3b4150ff),
        ..d
    }
}

impl Default for Palette {
    fn default() -> Self {
        Self::dark()
    }
}

/// The person's choice in Settings (look plan P2, pick 1.2C; H2 added OLED, Cream and Noctua): the theme, saved as a
/// word in `settings.json`. The old words (`light`, `dark`, `glass`) keep their meaning; the old "System" theme is gone
/// (Max, 2026-12-16): `system`, like no word at all, starts as Light or Dark as Windows is ([`Appearance::for_windows`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Appearance {
    Light,
    #[default]
    Dark,
    /// The liquid glass look (page 18): the dark side with the glass palette. Never the default.
    Glass,
    /// Pure black ground and sidebar, very dark greys (dark side).
    Oled,
    /// Warm paper: a cream ground, brown ink, an orange accent (light side).
    Cream,
    /// The Noctua fan's colours: warm browns and beige on a darker brown ground (dark side).
    Noctua,
}

/// What an [`Appearance`] comes to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Look {
    pub palette: Palette,
    /// Frames, scrollbars and pages take the dark side.
    pub dark: bool,
    /// The glass look is chosen (floating bars take the blurred still, `backdrop_glue`).
    pub glass: bool,
}

impl Appearance {
    /// In the order of the Settings picker (Dark first, the default).
    pub const ALL: [Appearance; 6] = [
        Appearance::Dark,
        Appearance::Oled,
        Appearance::Light,
        Appearance::Cream,
        Appearance::Noctua,
        Appearance::Glass,
    ];

    pub fn word(self) -> &'static str {
        match self {
            Appearance::Light => "light",
            Appearance::Dark => "dark",
            Appearance::Glass => "glass",
            Appearance::Oled => "oled",
            Appearance::Cream => "cream",
            Appearance::Noctua => "noctua",
        }
    }

    /// The name the Settings picker shows.
    pub fn label(self) -> &'static str {
        match self {
            Appearance::Light => "Light",
            Appearance::Dark => "Dark",
            Appearance::Glass => "Liquid glass",
            Appearance::Oled => "OLED",
            Appearance::Cream => "Cream",
            Appearance::Noctua => "Noctua",
        }
    }

    pub fn from_word(w: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|a| a.word() == w)
    }

    /// The place in [`Self::ALL`] (the picker's index).
    pub fn index(self) -> i32 {
        Self::ALL.iter().position(|a| *a == self).unwrap_or(0) as i32
    }

    pub fn from_index(i: i32) -> Option<Self> {
        usize::try_from(i)
            .ok()
            .and_then(|i| Self::ALL.get(i).copied())
    }

    /// The theme a profile with none of its own starts in: Light or Dark, as Windows' app mode is (Dark when
    /// Windows does not say).
    pub fn for_windows(dark: Option<bool>) -> Appearance {
        if dark == Some(false) {
            Appearance::Light
        } else {
            Appearance::Dark
        }
    }

    /// The palette and side to draw.
    pub fn resolve(self) -> Look {
        let dark = match self {
            Appearance::Light | Appearance::Cream => false,
            Appearance::Dark | Appearance::Glass | Appearance::Oled | Appearance::Noctua => true,
        };
        Look {
            palette: match self {
                Appearance::Glass => Palette::glass(),
                Appearance::Oled => Palette::oled(),
                Appearance::Cream => Palette::cream(),
                Appearance::Noctua => Palette::noctua(),
                _ if dark => Palette::dark(),
                _ => Palette::light(),
            },
            dark,
            glass: self == Appearance::Glass,
        }
    }
}

/// The window's whole arrangement (look plan P4; page 5 and page 15 of the mockups). Saved as a word in
/// `settings.json` under `window_look`; a missing or broken value is Inset, the picked arrangement.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum WindowLook {
    /// The arrangement before the new look: the sidebar full height, the row beside it, the page edge to edge.
    Classic,
    /// The picks and the default: flat window buttons (15.1A), an inset rounded page card (15.5E), the address as a
    /// centered pill that widens on a click (15.6A), Back, Forward and Reload at the far left of a row across the
    /// window (17E).
    #[default]
    Inset,
    /// Page 5E, Quiet Pro: the same row as Inset, the page edge to edge, and 1 px lines in place of the card.
    Quiet,
}

impl WindowLook {
    /// In the order of the Settings control.
    pub const ALL: [WindowLook; 3] = [WindowLook::Classic, WindowLook::Inset, WindowLook::Quiet];

    pub fn word(self) -> &'static str {
        match self {
            WindowLook::Classic => "classic",
            WindowLook::Inset => "inset",
            WindowLook::Quiet => "quiet",
        }
    }

    pub fn from_word(w: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|l| l.word() == w)
    }

    pub fn index(self) -> i32 {
        Self::ALL.iter().position(|l| *l == self).unwrap_or(0) as i32
    }

    pub fn from_index(i: i32) -> Option<Self> {
        usize::try_from(i)
            .ok()
            .and_then(|i| Self::ALL.get(i).copied())
    }

    /// The row spans the window with Back, Forward and Reload at its far left and the address as a centered pill
    /// (17E, 15.6A), and the window buttons are flat (15.1A).
    pub fn row_across(self) -> bool {
        self != WindowLook::Classic
    }

    /// The page is a rounded card inset from the window's frame (15.5E).
    pub fn card(self) -> bool {
        self == WindowLook::Inset
    }

    /// The radius of the page card's corners, logical px (0: square).
    pub fn card_radius(self) -> f64 {
        if self.card() {
            8.0
        } else {
            0.0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn light_is_paper_and_differs_from_dark() {
        let l = Palette::light();
        assert_eq!(l.ground, [0xf4, 0xf5, 0xf6, 0xff]);
        assert_eq!(l.text, [0x1b, 0x22, 0x30, 0xff]);
        assert_eq!(l.side, [0xe6, 0xea, 0xf0, 0xff]);
        assert_eq!(l.accent, Palette::dark().accent);
        assert_ne!(l, Palette::dark());
        // Light ink on a light ground would be unreadable: the text is darker than the ground.
        let lum = |c: Rgba| c[0] as u32 + c[1] as u32 + c[2] as u32;
        assert!(lum(l.text) < lum(l.ground) / 2);
        assert!(lum(Palette::dark().text) > lum(Palette::dark().ground) * 2);
    }

    /// Tooltips stay dark in both looks (pick 1.4A).
    #[test]
    fn mix_runs_from_one_palette_to_the_other() {
        let (d, l) = (Palette::dark(), Palette::light());
        assert_eq!(d.mix(&l, 0.0), d);
        assert_eq!(d.mix(&l, 1.0), l);
        assert_eq!(d.mix(&l, 2.0), l);
        let mid = d.mix(&l, 0.5);
        assert!(mid.ground[0] > d.ground[0] && mid.ground[0] < l.ground[0]);
    }

    #[test]
    fn the_tooltip_is_the_same_in_both() {
        let (d, l) = (Palette::dark(), Palette::light());
        assert_eq!(d.tip_ground, l.tip_ground);
        assert_eq!(d.tip_ink, l.tip_ink);
        assert_eq!(d.tip_edge, l.tip_edge);
    }

    #[test]
    fn window_looks_round_trip_and_default_to_classic() {
        assert_eq!(WindowLook::default(), WindowLook::Inset);
        for l in WindowLook::ALL {
            assert_eq!(WindowLook::from_word(l.word()), Some(l));
            assert_eq!(WindowLook::from_index(l.index()), Some(l));
        }
        assert_eq!(WindowLook::from_word("sparkly"), None);
        assert_eq!(WindowLook::from_index(-1), None);
        assert!(
            !WindowLook::Classic.row_across()
                && WindowLook::Inset.row_across()
                && WindowLook::Quiet.row_across()
        );
        assert!(WindowLook::Inset.card() && !WindowLook::Quiet.card());
        assert!(WindowLook::Inset.card_radius() > 0.0 && WindowLook::Quiet.card_radius() == 0.0);
    }

    #[test]
    fn appearance_words_round_trip() {
        for a in Appearance::ALL {
            assert_eq!(Appearance::from_word(a.word()), Some(a));
            assert_eq!(Appearance::from_index(a.index()), Some(a));
        }
        assert_eq!(Appearance::from_word("blue"), None);
        assert_eq!(Appearance::from_index(7), None);
        assert_eq!(Appearance::from_index(-1), None);
        assert_eq!(Appearance::default(), Appearance::Dark);
    }

    #[test]
    fn resolve_follows_the_choice_and_windows() {
        assert!(!Appearance::Light.resolve().dark);
        assert!(Appearance::Dark.resolve().dark);
        assert_eq!(Appearance::for_windows(Some(false)), Appearance::Light);
        assert_eq!(Appearance::for_windows(Some(true)), Appearance::Dark);
        assert_eq!(Appearance::for_windows(None), Appearance::Dark);
        assert_eq!(Appearance::from_word("system"), None);
        let g = Appearance::Glass.resolve();
        assert!(g.glass && g.dark);
        assert_eq!(g.palette, Palette::glass());
        assert_eq!(Appearance::Glass.resolve().palette, Palette::glass());
        assert!(!Appearance::Dark.resolve().glass);
    }

    #[test]
    fn glass_is_dark_with_translucent_surfaces_and_bright_edges() {
        let (g, d) = (Palette::glass(), Palette::dark());
        assert_ne!(g, d);
        // The accent, tooltips and signal colours are the same as dark.
        assert_eq!(g.accent, d.accent);
        assert_eq!(g.tip_ground, d.tip_ground);
        assert_eq!(g.fail, d.fail);
        // The engine's background and the ground under the chrome stay opaque.
        assert_eq!(g.ground_solid[3], 0xff);
        assert_eq!(g.ground[3], 0xff);
        // The panels are see-through tints; edges are brighter than dark's (0x12) and still faint.
        for c in [g.side, g.title, g.field, g.surface] {
            assert!(c[3] > 0 && c[3] < 0x40, "a panel tint is faint");
        }
        assert!(g.divider[3] > d.divider[3] && g.divider[3] < 0x50);
        assert_eq!(g.line, g.divider);
        // Floating grounds keep most of their alpha: they sit over a still picture, not a live backdrop.
        for c in [g.popup_ground, g.card_ground, g.card_ground_alt] {
            assert!(c[3] >= 0xe0);
        }
        // Ink stays readable on the cool ground.
        let lum = |c: Rgba| c[0] as u32 + c[1] as u32 + c[2] as u32;
        assert!(lum(g.text) > lum(g.ground) * 4);
        assert!(lum(g.dim) > lum(g.ground) * 2);
        // Only the listed tokens move: the token list has the same names.
        assert_eq!(
            g.tokens().iter().map(|t| t.0.clone()).collect::<Vec<_>>(),
            d.tokens().iter().map(|t| t.0.clone()).collect::<Vec<_>>()
        );
    }

    #[test]
    fn dark_has_the_values_of_before() {
        let d = Palette::dark();
        assert_eq!(d.ground, [0x17, 0x17, 0x17, 0xff]);
        assert_eq!(d.text, [0xde, 0xda, 0xcf, 0xff]);
        assert_eq!(d.side, [0x13, 0x13, 0x13, 0xff]);
        assert_eq!(d.side_flat, [0x1f, 0x1f, 0x1e, 0xff]);
        assert_eq!(d.accent, [0xfe, 0x8f, 0x34, 0xff]);
        assert_eq!(d.close_hover, [0xfb, 0x2c, 0x36, 0xcc]);
        assert_eq!(d.popup_ground, [0x1b, 0x1b, 0x1a, 0xf0]);
        assert_eq!(d.selection, [0xfe, 0x8f, 0x34, 0x59]);
    }

    #[test]
    fn names_are_unique_and_kebab() {
        let t = Palette::dark().tokens();
        let mut names: Vec<_> = t.iter().map(|(n, _)| n.clone()).collect();
        names.sort();
        let n = names.len();
        names.dedup();
        assert_eq!(n, names.len());
        assert!(t.iter().all(|(n, _)| !n.contains('_')));
    }
}
