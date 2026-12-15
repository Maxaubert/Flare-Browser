//! The palette the chrome draws with (look plan P1). One list of tokens: its names, the Slint setters in the app
//! and the dark values. `Palette::dark()` is today's look; `crates/fb/ui/theme.slint` has the same values as its
//! defaults and a test in `fb` keeps both equal.

/// One colour as red, green, blue, alpha.
pub type Rgba = [u8; 4];

const fn rgba(v: u32) -> Rgba {
    [(v >> 24) as u8, (v >> 16) as u8, (v >> 8) as u8, v as u8]
}

/// Calls `$m!` with `name: setter = 0xRRGGBBAA,` for every token, once. The app builds its Slint setters from it.
#[macro_export]
macro_rules! palette_tokens {
    ($m:ident) => {
        $m! {
        ground: set_ground = 0x171717ff,
        text: set_text = 0xdedacfff,
        text_soft: set_text_soft = 0xc2bfb5ff,
        icon: set_icon = 0x929089ff,
        dim: set_dim = 0x929089ff,
        dim2: set_dim2 = 0x716f6aff,
        hover: set_hover = 0xffffff0f,
        hover_hi: set_hover_hi = 0xffffff1c,
        divider: set_divider = 0xffffff12,
        accent: set_accent = 0xfe8f34ff,
        accent_hi: set_accent_hi = 0xf6a25bff,
        close_hover: set_close_hover = 0xfb2c36cc,
        title: set_title = 0x171717ff,
        ground_solid: set_ground_solid = 0x171717ff,
        side: set_side = 0x131313ff,
        side_flat: set_side_flat = 0x1f1f1eff,
        field: set_field = 0xffffff0a,
        on_accent: set_on_accent = 0x1d1306ff,
        knob: set_knob = 0xf2efe6ff,
        danger: set_danger = 0xf0a39aff,
        surface: set_surface = 0xffffff08,
        row_hover: set_row_hover = 0xffffff0a,
        line: set_line = 0xffffff0f,
        selection: set_selection = 0xfe8f3459,
        on_strong: set_on_strong = 0xffffffff,
        scrim_base: set_scrim_base = 0x000000ff,
        scrim: set_scrim = 0x00000059,
        shadow_soft: set_shadow_soft = 0x00000059,
        shadow_tip: set_shadow_tip = 0x00000073,
        shadow_card: set_shadow_card = 0x00000080,
        shadow_menu: set_shadow_menu = 0x0000008c,
        shadow_pop: set_shadow_pop = 0x00000099,
        shadow_omni: set_shadow_omni = 0x000000b0,
        wash_06: set_wash_06 = 0xffffff06,
        wash_08: set_wash_08 = 0xffffff08,
        wash_0a: set_wash_0a = 0xffffff0a,
        wash_0d: set_wash_0d = 0xffffff0d,
        wash_0f: set_wash_0f = 0xffffff0f,
        wash_10: set_wash_10 = 0xffffff10,
        wash_12: set_wash_12 = 0xffffff12,
        wash_14: set_wash_14 = 0xffffff14,
        wash_1f: set_wash_1f = 0xffffff1f,
        wash_2e: set_wash_2e = 0xffffff2e,
        violet: set_violet = 0x7a5cffff,
        violet_hi: set_violet_hi = 0x8f73ffff,
        violet_wash: set_violet_wash = 0x7a6cff1c,
        violet_wash_hi: set_violet_wash_hi = 0x7a6cff1f,
        violet_sel: set_violet_sel = 0x7a6cff66,
        violet_edge: set_violet_edge = 0x7a6cff80,
        violet_edge_mid: set_violet_edge_mid = 0x7a6cff8c,
        violet_edge_hi: set_violet_edge_hi = 0x7a6cff99,
        link: set_link = 0xb9a8ffff,
        link_wash: set_link_wash = 0xb9a8ff66,
        caret: set_caret = 0xa98bffff,
        violet_ink: set_violet_ink = 0xc9a0ffff,
        card_ground: set_card_ground = 0x1c1c1bff,
        card_ground_alt: set_card_ground_alt = 0x1c1c1cff,
        card_raised: set_card_raised = 0x2a2a29ff,
        popup_ground: set_popup_ground = 0x1b1b1af0,
        edge_text: set_edge_text = 0xdedacf1a,
        chip_tint: set_chip_tint = 0x3b3f46ff,
        face_edge: set_face_edge = 0x6f5ae0ff,
        face_ground: set_face_ground = 0x14161cff,
        face_popup: set_face_popup = 0x1b1b1fff,
        face_ink: set_face_ink = 0xf3f1ecff,
        }
    };
}

macro_rules! define_palette {
    ($($name:ident: $setter:ident = $dark:expr,)*) => {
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

            /// Every token as (Slint name with hyphens, colour), in list order.
            pub fn tokens(&self) -> Vec<(String, Rgba)> {
                vec![$((stringify!($name).replace('_', "-"), self.$name),)*]
            }
        }
    };
}

palette_tokens!(define_palette);

impl Default for Palette {
    fn default() -> Self {
        Self::dark()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
