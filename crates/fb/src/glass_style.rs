//! The Liquid glass choices (look step K4): the glass style (Clear, Frosted, Edge) and the strength of the
//! refraction, saved in `settings.json` under `glass` as `{"style": "clear", "strength": 100}` (strength is a percent).
//!
//! The choice is process-wide (every glass surface reads it when it builds its lens) and changes at once: the number
//! [`bits`] is part of each surface's key, so a change makes each lens be made again. Only the Liquid glass theme
//! reads it; the other themes draw no lens.

use std::sync::atomic::{AtomicU32, Ordering};

use serde_json::{Value, json};

use crate::glass_lens::LensParams;

/// The `settings.json` key.
pub const SETTINGS_KEY: &str = "glass";
/// The strength, in percent: 100 is the surface's own look.
pub const STRENGTH_MIN: u32 = 25;
pub const STRENGTH_MAX: u32 = 130;
pub const STRENGTH_DEFAULT: u32 = 100;

/// The three styles of mockup 18 (styles 1 to 3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    /// Style 1: little blur, strong bending at the rim, light tint.
    Clear,
    /// Style 2: more blur and tint, gentler bending.
    Frosted,
    /// Style 3: almost clear, the rim carries the look.
    Edge,
}

impl Style {
    pub const ALL: [Style; 3] = [Style::Clear, Style::Frosted, Style::Edge];

    pub fn word(self) -> &'static str {
        match self {
            Style::Clear => "clear",
            Style::Frosted => "frosted",
            Style::Edge => "edge",
        }
    }

    pub fn from_word(w: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.word() == w)
    }

    /// The number the settings page's choice takes (the order of `SettingsSections.glass-style-labels`).
    pub fn index(self) -> i32 {
        Self::ALL.iter().position(|s| *s == self).unwrap_or(0) as i32
    }

    pub fn from_index(i: i32) -> Option<Self> {
        usize::try_from(i)
            .ok()
            .and_then(|i| Self::ALL.get(i))
            .copied()
    }
}

/// The two choices.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GlassPrefs {
    pub style: Style,
    pub strength: u32,
}

impl Default for GlassPrefs {
    fn default() -> Self {
        Self {
            style: Style::Clear,
            strength: STRENGTH_DEFAULT,
        }
    }
}

impl GlassPrefs {
    pub fn to_json(self) -> Value {
        json!({ "style": self.style.word(), "strength": self.strength })
    }

    /// What `settings.json`'s object holds; anything missing or broken keeps its default.
    pub fn from_json(v: &Value) -> Self {
        let mut p = GlassPrefs::default();
        if let Some(s) = v["style"].as_str().and_then(Style::from_word) {
            p.style = s;
        }
        if let Some(n) = v["strength"].as_u64() {
            p.strength = (n.min(u64::from(STRENGTH_MAX)) as u32).max(STRENGTH_MIN);
        }
        p
    }
}

pub fn read(file: &std::path::Path) -> GlassPrefs {
    GlassPrefs::from_json(&crate::settings_file::read(file).get(SETTINGS_KEY))
}

pub fn save(file: &std::path::Path, p: &GlassPrefs) -> Result<(), String> {
    crate::settings_file::update(file, SETTINGS_KEY, p.to_json())
}

static STYLE: AtomicU32 = AtomicU32::new(0);
static STRENGTH: AtomicU32 = AtomicU32::new(STRENGTH_DEFAULT);

/// Makes `p` the choice every glass surface reads from now on.
pub fn set(p: GlassPrefs) {
    STYLE.store(p.style.index() as u32, Ordering::Relaxed);
    STRENGTH.store(
        p.strength.clamp(STRENGTH_MIN, STRENGTH_MAX),
        Ordering::Relaxed,
    );
}

pub fn current() -> GlassPrefs {
    GlassPrefs {
        style: Style::from_index(STYLE.load(Ordering::Relaxed) as i32).unwrap_or(Style::Clear),
        strength: STRENGTH.load(Ordering::Relaxed),
    }
}

/// The choice as one number, for a surface's key: a change of it makes the lens again.
pub fn bits() -> u32 {
    STYLE.load(Ordering::Relaxed) << 16 | STRENGTH.load(Ordering::Relaxed)
}

/// `p` (a surface's own glass, in logical px) with the current choice on it.
pub fn apply(p: &mut LensParams) {
    *p = shaped(*p, current());
}

/// The style and strength on a surface's glass. Colours stay the surface's own; lengths and mixes change.
///
/// Strength is the refraction amount: it scales how far the rim bends the picture (`relief`, `max_shift`) and the
/// colour fringe. A style is the mix around it: blur, tint, how wide the bezel is, how bright the rim.
pub fn shaped(mut p: LensParams, g: GlassPrefs) -> LensParams {
    match g.style {
        Style::Clear => {
            p.blur *= 0.6;
            p.tint[3] *= 0.75;
        }
        Style::Frosted => {
            p.blur = (p.blur * 2.4).max(3.5);
            p.tint[3] = (p.tint[3] * 1.35).min(0.62);
            p.bezel *= 0.85;
            p.relief *= 0.6;
            p.max_shift *= 0.55;
            p.dispersion *= 0.4;
            p.saturation *= 1.1;
            p.glow *= 1.3;
        }
        Style::Edge => {
            p.blur = 0.0;
            p.tint[3] *= 0.35;
            p.bezel *= 0.75;
            p.relief *= 0.75;
            p.max_shift *= 0.7;
            p.saturation = 1.0 + (p.saturation - 1.0) * 0.4;
            p.rim *= 1.3;
            p.back_rim = (p.back_rim + 0.3).min(0.9);
            p.glow *= 0.5;
            p.shade *= 0.55;
        }
    }
    let k = g.strength as f32 / 100.0;
    p.relief *= k;
    p.max_shift *= k;
    p.dispersion = (p.dispersion * k).min(0.5);
    p
}

impl crate::Ctl {
    /// The settings page's Glass style choice (0 Clear, 1 Frosted, 2 Edge): applied at once and saved.
    pub(crate) fn set_glass_style(&mut self, index: i32) {
        if let Some(s) = Style::from_index(index) {
            let mut p = self.backdrop.glass_prefs;
            p.style = s;
            self.change_glass(p);
        }
    }

    /// The Glass strength slider (percent, snapped to the allowed range): applied at once and saved.
    pub(crate) fn set_glass_strength(&mut self, percent: f32) {
        if percent.is_finite() {
            let mut p = self.backdrop.glass_prefs;
            p.strength =
                (percent.round() as i64).clamp(STRENGTH_MIN.into(), STRENGTH_MAX.into()) as u32;
            self.change_glass(p);
        }
    }

    fn change_glass(&mut self, p: GlassPrefs) {
        if p == self.backdrop.glass_prefs {
            return;
        }
        self.backdrop.glass_prefs = p;
        set(p);
        let file = self.backdrop.settings_file.clone();
        crate::settings_writer::later(
            "the glass settings",
            move || save(&file, &p),
            |c, e| {
                c.backdrop.note = Some(format!("Not saved: {e}"));
                c.sync();
            },
        );
        self.sync();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::glass_lens::{LensParams, Preset, Tone};

    #[test]
    fn json_round_trips_and_a_bad_value_keeps_the_default() {
        let p = GlassPrefs {
            style: Style::Edge,
            strength: 120,
        };
        assert_eq!(GlassPrefs::from_json(&p.to_json()), p);
        assert_eq!(
            GlassPrefs::from_json(&json!({"style": 5, "strength": "x"})),
            GlassPrefs::default()
        );
        assert_eq!(
            GlassPrefs::from_json(&json!({"strength": 9999})).strength,
            STRENGTH_MAX
        );
        assert_eq!(
            GlassPrefs::from_json(&json!({"strength": 0})).strength,
            STRENGTH_MIN
        );
    }

    #[test]
    fn strength_scales_the_bend_and_a_style_changes_the_mix() {
        let base = LensParams::preset(Preset::Clear, Tone::Dark, 20.0);
        let at = |style, strength| shaped(base, GlassPrefs { style, strength });
        assert!(at(Style::Clear, 130).max_shift > at(Style::Clear, 100).max_shift);
        assert!(at(Style::Clear, 50).relief < at(Style::Clear, 100).relief);
        assert!(at(Style::Frosted, 100).blur > at(Style::Clear, 100).blur);
        assert!(at(Style::Edge, 100).blur == 0.0);
        assert!(at(Style::Edge, 100).rim > at(Style::Clear, 100).rim);
    }

    #[test]
    fn bits_change_with_either_choice() {
        let a = {
            set(GlassPrefs::default());
            bits()
        };
        set(GlassPrefs {
            style: Style::Frosted,
            strength: 100,
        });
        let b = bits();
        set(GlassPrefs {
            style: Style::Frosted,
            strength: 120,
        });
        let c = bits();
        set(GlassPrefs::default());
        assert!(a != b && b != c && a != c);
    }
}
