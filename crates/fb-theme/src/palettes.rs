//! The extra themes (look plan H2): OLED, Cream and Noctua. Each is a short list of changes on top of the dark or
//! light palette, as `glass_overrides` is; every other token (violet, status colours, tooltips) stays.

use crate::look::{rgba, Palette};

/// OLED: a pure black ground, title and sidebar, with the greys under 0x20 so an OLED panel lights nothing it does not
/// have to. Cards and popups are near black, not the dark theme's grey, so no grey slab sits on the black.
pub const fn oled_overrides(d: Palette) -> Palette {
    Palette {
        ground: rgba(0x000000ff),
        ground_solid: rgba(0x000000ff),
        title: rgba(0x000000ff),
        side: rgba(0x000000ff),
        side_flat: rgba(0x121212ff),
        text: rgba(0xe9e7e0ff),
        text_soft: rgba(0xc6c3b9ff),
        icon: rgba(0x9b9992ff),
        dim: rgba(0x9b9992ff),
        dim2: rgba(0x77756fff),
        field: rgba(0xffffff0d),
        divider: rgba(0xffffff17),
        line: rgba(0xffffff14),
        card_ground: rgba(0x0a0a0aff),
        card_ground_alt: rgba(0x0a0a0aff),
        card_raised: rgba(0x1a1a1aff),
        popup_ground: rgba(0x0a0a0af2),
        chip_tint: rgba(0x2a2d33ff),
        face_ground: rgba(0x05060aff),
        face_popup: rgba(0x0c0c10ff),
        ..d
    }
}

/// Cream: warm paper, brown ink and a deeper orange (so orange text passes 4.5 on the cream).
pub const fn cream_overrides(l: Palette) -> Palette {
    Palette {
        ground: rgba(0xf8ecccff),
        ground_solid: rgba(0xf8ecccff),
        title: rgba(0xf8ecccff),
        side: rgba(0xeedfb4ff),
        side_flat: rgba(0xfdf3d4ff),
        text: rgba(0x3b2a1aff),
        text_soft: rgba(0x59452fff),
        icon: rgba(0x6a563eff),
        dim: rgba(0x6a563eff),
        dim2: rgba(0x8d7a62ff),
        hover: rgba(0x3b2a1a0f),
        hover_hi: rgba(0x3b2a1a1a),
        divider: rgba(0x3b2a1a24),
        line: rgba(0x3b2a1a14),
        surface: rgba(0x3b2a1a0a),
        row_hover: rgba(0x3b2a1a0f),
        field: rgba(0xfff7e0d9),
        accent: rgba(0xe8741cff),
        accent_hi: rgba(0xf08a3cff),
        accent_ink: rgba(0xa5470aff),
        on_accent: rgba(0x2a1203ff),
        selection: rgba(0xe8741c40),
        card_ground: rgba(0xfff6dcff),
        card_ground_alt: rgba(0xfff6dcff),
        card_raised: rgba(0xf1e2bcff),
        popup_ground: rgba(0xfff6dcf2),
        edge_text: rgba(0x3b2a1a1c),
        chip_tint: rgba(0xe3d3a4ff),
        ..l
    }
}

/// Noctua: the fan's warm brown and beige on a darker brown ground, with its tan as the accent.
pub const fn noctua_overrides(d: Palette) -> Palette {
    Palette {
        ground: rgba(0x2a211aff),
        ground_solid: rgba(0x2a211aff),
        title: rgba(0x2a211aff),
        side: rgba(0x211a14ff),
        side_flat: rgba(0x382c23ff),
        text: rgba(0xebdec2ff),
        text_soft: rgba(0xcfbfa2ff),
        icon: rgba(0xa99679ff),
        dim: rgba(0xa99679ff),
        dim2: rgba(0x87745dff),
        hover: rgba(0xebdec212),
        hover_hi: rgba(0xebdec220),
        divider: rgba(0xebdec21a),
        line: rgba(0xebdec214),
        surface: rgba(0xebdec20c),
        row_hover: rgba(0xebdec212),
        field: rgba(0xebdec20f),
        accent: rgba(0xd4a373ff),
        accent_hi: rgba(0xe2b98aff),
        accent_ink: rgba(0xe2b98aff),
        on_accent: rgba(0x2a1a0cff),
        selection: rgba(0xd4a37359),
        card_ground: rgba(0x30261eff),
        card_ground_alt: rgba(0x30261eff),
        card_raised: rgba(0x40332aff),
        popup_ground: rgba(0x2a211af2),
        edge_text: rgba(0xebdec21f),
        chip_tint: rgba(0x4b3c2fff),
        ..d
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::custom::contrast;

    fn rgb(c: [u8; 4]) -> [u8; 3] {
        [c[0], c[1], c[2]]
    }

    #[test]
    fn every_extra_theme_reads_well() {
        for (name, p) in [
            ("oled", Palette::oled()),
            ("cream", Palette::cream()),
            ("noctua", Palette::noctua()),
        ] {
            // Body ink on the ground and on the sidebar; dim ink and orange ink on the ground.
            assert!(contrast(rgb(p.text), rgb(p.ground)) >= 7.0, "{name} text");
            assert!(
                contrast(rgb(p.text), rgb(p.side)) >= 7.0,
                "{name} text on side"
            );
            assert!(contrast(rgb(p.dim), rgb(p.ground)) >= 4.5, "{name} dim");
            assert!(
                contrast(rgb(p.accent_ink), rgb(p.ground)) >= 4.5,
                "{name} ink"
            );
            // The text on an accent fill.
            assert!(
                contrast(rgb(p.on_accent), rgb(p.accent)) >= 4.5,
                "{name} on accent"
            );
        }
    }

    #[test]
    fn oled_is_black_and_has_no_grey_cards() {
        let p = Palette::oled();
        for c in [p.ground, p.ground_solid, p.title, p.side] {
            assert_eq!(rgb(c), [0, 0, 0]);
        }
        for c in [
            p.card_ground,
            p.card_ground_alt,
            p.popup_ground,
            p.side_flat,
        ] {
            assert!(c[0] <= 0x12, "a card on black stays near black");
        }
        assert!(p.card_raised[0] <= 0x20);
    }

    #[test]
    fn cream_is_light_and_noctua_is_brown() {
        let c = Palette::cream();
        assert!(
            c.ground[0] > 0xf0 && c.ground[2] < c.ground[0],
            "warm paper"
        );
        let n = Palette::noctua();
        assert!(
            n.ground[0] > n.ground[2] && n.ground[0] < 0x40,
            "dark brown"
        );
        assert_ne!(c, Palette::light());
        assert_ne!(n, Palette::dark());
    }

    /// Look K4: Light is a cool white and Cream a clearly yellower paper, and both keep their ink readable.
    #[test]
    fn light_is_cool_cream_is_yellow_and_both_read() {
        let (l, c) = (Palette::light(), Palette::cream());
        assert!(
            l.ground[2] >= l.ground[0],
            "light is cool: blue is not below red"
        );
        assert!(
            i32::from(c.ground[0]) - i32::from(c.ground[2]) >= 40,
            "cream is clearly yellow"
        );
        for (name, p) in [("light", &l), ("cream", &c)] {
            assert!(contrast(rgb(p.text), rgb(p.ground)) >= 7.0, "{name} text");
            assert!(
                contrast(rgb(p.text), rgb(p.side)) >= 7.0,
                "{name} text on the sidebar"
            );
            assert!(
                contrast(rgb(p.icon), rgb(p.side)) >= 4.5,
                "{name} icons on the sidebar"
            );
            assert!(
                contrast(rgb(p.dim2), rgb(p.ground)) >= 3.0,
                "{name} faint text"
            );
        }
    }
}
