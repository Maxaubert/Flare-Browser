//! Terminal font faces, sizes and session zoom (Task 8).

/// One terminal face as Prism Terminal lists it (`stack` is the CSS font-family list).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TermFont {
    pub id: &'static str,
    pub name: &'static str,
    pub stack: &'static str,
}

pub use crate::fonts_data::TERM_FONTS;

/// The face a fresh install shows.
pub const DEFAULT_FONT_ID: &str = "cascadia";
/// The base font size in pixels at 100 percent (PT's `TERM_BASE_FONT_PX`).
pub const TERM_BASE_FONT_PX: i32 = 13;
/// Sizes, 50 to 200 percent in tens (PT's `FONT_PCTS`).
pub const FONT_PCTS: [u32; 16] = [
    50, 60, 70, 80, 90, 100, 110, 120, 130, 140, 150, 160, 170, 180, 190, 200,
];
/// The session zoom range in pixels (PT's `zoomSession`).
pub const ZOOM_MIN_PX: i32 = 7;
/// See [`ZOOM_MIN_PX`].
pub const ZOOM_MAX_PX: i32 = 64;

/// The CSS stack of that face (the default face's for an unknown id).
pub fn font_stack(id: &str) -> &'static str {
    TERM_FONTS
        .iter()
        .find(|f| f.id == id)
        .unwrap_or(&TERM_FONTS[0])
        .stack
}

/// `Math.round(13 * pct / 100)`.
pub fn base_font_px(pct: u32) -> i32 {
    crate::num::js_round(f64::from(TERM_BASE_FONT_PX) * f64::from(pct) / 100.0) as i32
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::fixture;

    #[test]
    fn a_size_maps_to_pixels() {
        assert_eq!(base_font_px(120), 16);
        assert_eq!(base_font_px(50), 7);
        assert_eq!(base_font_px(200), 26);
    }

    #[test]
    fn fifteen_faces_cascadia_first() {
        assert_eq!(TERM_FONTS.len(), 15);
        let ids: Vec<&str> = TERM_FONTS.iter().map(|f| f.id).collect();
        assert_eq!(
            ids,
            [
                "cascadia",
                "cascadia-code",
                "consolas",
                "jetbrains",
                "jetbrains-nf",
                "fira",
                "source",
                "lucida",
                "courier",
                "ibm-plex",
                "roboto-mono",
                "ubuntu-mono",
                "hack",
                "iosevka",
                "dejavu",
            ]
        );
        let mut unique = ids.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), 15);
    }

    #[test]
    fn oracle_fonts_equal() {
        let want = fixture("fonts.json");
        let want = want.as_array().expect("fonts.json is an array");
        assert_eq!(want.len(), TERM_FONTS.len());
        for (got, want) in TERM_FONTS.iter().zip(want) {
            assert_eq!(got.id, want["id"].as_str().unwrap());
            assert_eq!(got.name, want["name"].as_str().unwrap());
            assert_eq!(got.stack, want["stack"].as_str().unwrap());
        }
    }

}
