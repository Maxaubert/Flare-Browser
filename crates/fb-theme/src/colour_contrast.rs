//! Composites, legible ink, selection and the commit rule (Task 9). Source: PT `core/renderer/lib/colour.ts`
//! lines 196 to 425 and the rest of `colour.test.ts`.

use crate::ansi::{contrast_ratio, mix_hex, toward_room};
use crate::colour::{opaque, parse_colour, to_stored, with_alpha, Rgba};
use crate::num::{clamp, js_round};

/// The opaque `#rrggbb` the eye gets when `c`, with its alpha, lies on the opaque `ground`.
pub fn composite(c: &str, ground: &str) -> String {
    let g = parse_colour(ground).unwrap_or(Rgba {
        r: 0.0,
        g: 0.0,
        b: 0.0,
        a: 1.0,
    });
    match parse_colour(c) {
        None => to_stored(&Rgba { a: 1.0, ..g }),
        Some(p) => to_stored(&Rgba {
            r: g.r + (p.r - g.r) * p.a,
            g: g.g + (p.g - g.g) * p.a,
            b: g.b + (p.b - g.b) * p.a,
            a: 1.0,
        }),
    }
}

/// `colour` (opaque) walked towards white or black, the LEAST distance that reaches `floor` (PT `towardsFloor`:
/// a bisection, so the result follows its input smoothly).
fn towards_floor(colour: &str, ground: &str, floor: f64) -> String {
    if contrast_ratio(colour, ground) >= floor {
        return colour.to_string();
    }
    let to = toward_room(ground);
    if contrast_ratio(to, ground) < floor {
        return to.to_string();
    }
    let (mut lo, mut hi) = (0.0_f64, 1.0_f64);
    for _ in 0..20 {
        let mid = (lo + hi) / 2.0;
        if contrast_ratio(&mix_hex(colour, to, mid), ground) >= floor {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    mix_hex(colour, to, hi)
}

/// A see-through colour that must stay legible, as the opaque colour it shows (PT `legibleOn`). The floor is
/// `min(floor, contrast of the opaque pick)`, so alpha never makes a colour less legible than the user's pick.
pub fn legible_on(c: &str, ground: &str, floor: f64) -> String {
    let g = opaque(ground, "#000000");
    let f = floor.min(contrast_ratio(&opaque(c, "#000000"), &g));
    towards_floor(&composite(c, &g), &g, f)
}

/// `(opaque fill, ink)` for a text-bearing selection fill (PT `selectionFor`). The ink clears 4.5:1 on the fill
/// as seen over every ground; if neither leaning ink can, the pair whose worst ground reads best is kept.
pub fn selection_for(fill: &str, grounds: &[&str]) -> (String, &'static str) {
    let p = parse_colour(fill).unwrap_or(Rgba {
        r: 0.0,
        g: 0.0,
        b: 0.0,
        a: 1.0,
    });
    let a = p.a;
    let solid = to_stored(&Rgba { a: 1.0, ..p });
    let gs: Vec<String> = if grounds.is_empty() {
        vec![solid.clone()]
    } else {
        grounds.iter().map(|g| opaque(g, "#000000")).collect()
    };
    let seen =
        |c: &str| -> Vec<String> { gs.iter().map(|g| composite(&with_alpha(c, a), g)).collect() };
    let worst = |c: &str, ink: &str| -> f64 {
        seen(c)
            .iter()
            .map(|s| contrast_ratio(ink, s))
            .fold(f64::INFINITY, f64::min)
    };
    let first = seen(&solid)[0].clone();
    let leaning = if contrast_ratio("#ffffff", &first) >= contrast_ratio("#0b0d12", &first) {
        "#ffffff"
    } else {
        "#0b0d12"
    };
    let mut best_fill = solid.clone();
    let mut best_ink = leaning;
    let mut best_score = -1.0_f64;
    let other = if leaning == "#ffffff" {
        "#0b0d12"
    } else {
        "#ffffff"
    };
    for ink in [leaning, other] {
        let towards = if ink == "#ffffff" {
            "#000000"
        } else {
            "#ffffff"
        };
        for i in 0..=25 {
            let c = mix_hex(&solid, towards, f64::from(i) * 0.04);
            let score = worst(&c, ink);
            if score >= 4.5 {
                return (c, ink);
            }
            if score > best_score {
                best_fill = c;
                best_ink = ink;
                best_score = score;
            }
        }
    }
    (best_fill, best_ink)
}

/// What a field may hold for alpha (PT `AlphaRange`). Default: alpha allowed, 0 to 1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AlphaRange {
    pub alpha: bool,
    pub alpha_min: f64,
    pub alpha_max: f64,
}

impl Default for AlphaRange {
    fn default() -> Self {
        AlphaRange {
            alpha: true,
            alpha_min: 0.0,
            alpha_max: 1.0,
        }
    }
}

/// A colour held to a field's alpha rules (PT `fitAlpha`).
pub fn fit_alpha(c: &Rgba, r: &AlphaRange) -> Rgba {
    Rgba {
        a: if r.alpha {
            clamp(c.a, r.alpha_min, r.alpha_max)
        } else {
            1.0
        },
        ..*c
    }
}

/// The arguments of a functional colour: comma syntax, or space syntax with an optional `/ alpha`. A copy of
/// `colour.rs`'s private helper (that file belongs to another task); keep the two in step.
fn args(body: &str) -> Option<Vec<String>> {
    let s = body.trim();
    if s.contains(',') {
        let parts: Vec<String> = s.split(',').map(|p| p.trim().to_string()).collect();
        return parts.iter().all(|p| !p.is_empty()).then_some(parts);
    }
    let mut it = s.split('/');
    let main = it.next().unwrap_or("");
    let alpha = it.next();
    if it.next().is_some() {
        return None;
    }
    let mut parts: Vec<String> = main.split_whitespace().map(str::to_string).collect();
    if let Some(a) = alpha {
        let a = a.trim();
        if a.is_empty() {
            return None;
        }
        parts.push(a.to_string());
    }
    Some(parts)
}

/// Whether a typed code carries an alpha of its own: `#rgba`, `#rrggbbaa`, or a fourth argument to rgb()/hsl()
/// (PT `saysAlpha`). It reads the code, not the colour.
pub fn says_alpha(text: &str) -> bool {
    let v = text.trim().to_lowercase();
    let h = v.strip_prefix('#').unwrap_or(&v);
    if !h.is_empty() && h.bytes().all(|b| b.is_ascii_hexdigit()) {
        return h.len() == 4 || h.len() == 8;
    }
    let Some(open) = v.find('(') else {
        return false;
    };
    let name = &v[..open];
    if !matches!(name, "rgb" | "rgba" | "hsl" | "hsla") || !v.ends_with(')') {
        return false;
    }
    let body = &v[open + 1..v.len() - 1];
    args(body).is_some_and(|a| a.len() == 4)
}

/// Options for `snap_alpha_step` (PT `SnapOpts`). Default: min 0, max 1, no host steps.
#[derive(Clone, Copy, Default)]
pub struct SnapOpts<'a> {
    pub min: f64,
    pub max: f64,
    pub snap: Option<&'a dyn Fn(f64) -> f64>,
}

/// Where the alpha bar lands for a pointer or key value (PT `snapAlphaStep`).
pub fn snap_alpha_step(a: f64, held: f64, key: bool, opts: &SnapOpts) -> f64 {
    let fit = |n: f64| opts.max.min(opts.min.max(n));
    let want = fit(a);
    let Some(snap) = opts.snap else {
        return want;
    };
    let at = snap(want);
    let was = snap(held);
    if !key || at != was || (want - held).abs() > 0.011 {
        return at;
    }
    let dir: i64 = if want > held { 1 } else { -1 };
    let lo = js_round(opts.min * 100.0) as i64;
    let hi = js_round(opts.max * 100.0) as i64;
    let mut p = js_round(want * 100.0) as i64 + dir;
    while p >= lo && p <= hi {
        let next = snap(fit(p as f64 / 100.0));
        if next != was {
            return next;
        }
        p += dir;
    }
    was
}

#[cfg(test)]
mod tests {
    use super::*;

    fn steps95(a: f64) -> f64 {
        if a >= 1.0 {
            1.0
        } else {
            a.min(0.95)
        }
    }

    fn snap_opts() -> SnapOpts<'static> {
        SnapOpts {
            min: 0.0,
            max: 1.0,
            snap: Some(&steps95 as &dyn Fn(f64) -> f64),
        }
    }

    #[test]
    fn composite_alpha_0_is_the_ground_and_alpha_1_the_colour() {
        assert_eq!(composite("#ff000000", "#102030"), "#102030");
        assert_eq!(composite("#ff0000", "#102030"), "#ff0000");
        assert_eq!(composite("#ffffff80", "#000000"), "#808080");
    }

    #[test]
    fn legible_on_at_alpha_1_returns_the_pick_unchanged() {
        assert_eq!(legible_on("#222222", "#111111", 4.5), "#222222");
        assert_eq!(legible_on("#d7dae1", "#0b0b0f", 4.5), "#d7dae1");
    }

    #[test]
    fn legible_on_is_never_less_legible_than_the_opaque_pick() {
        for ground in ["#0b0b0f", "#ffffff", "#3c3c64", "#808080"] {
            for pick in ["#e05561", "#d7dae1", "#4aa5f0", "#222222", "#fafafa"] {
                for a in 1..=10 {
                    let c = with_alpha(pick, f64::from(a) / 10.0);
                    let want = contrast_ratio(pick, ground).min(4.5);
                    let got = contrast_ratio(&legible_on(&c, ground, 4.5), ground);
                    assert!(got >= want - 0.02, "{c} on {ground}: {got} < {want}");
                }
            }
        }
    }

    #[test]
    fn legible_on_is_continuous_in_alpha() {
        let lum = |h: &str| -> i64 {
            (1..7)
                .step_by(2)
                .map(|i| i64::from_str_radix(&h[i..i + 2], 16).unwrap())
                .sum()
        };
        let mut prev = lum(&legible_on(&with_alpha("#4aa5f0", 0.0), "#0b0b0f", 4.5));
        for a in 1..=255 {
            let next = lum(&legible_on(
                &with_alpha("#4aa5f0", f64::from(a) / 255.0),
                "#0b0b0f",
                4.5,
            ));
            assert!((next - prev).abs() <= 12, "alpha {a}");
            prev = next;
        }
    }

    #[test]
    fn selection_for_ink_clears_4_5_over_every_ground() {
        let grounds = ["#0b0b0f", "#1b1d24"];
        for accent in ["#4682fb", "#ec9448", "#5b5bd6", "#a6e22e"] {
            for a in [0.4, 0.6, 0.8, 1.0] {
                let (fill, ink) = selection_for(&with_alpha(accent, a), &grounds);
                assert_eq!(fill.len(), 7, "{fill}");
                for g in grounds {
                    let seen = composite(&with_alpha(&fill, a), g);
                    assert!(contrast_ratio(ink, &seen) >= 4.5, "{accent} {a} on {g}");
                }
            }
        }
    }

    #[test]
    fn selection_for_keeps_the_best_pair_when_no_fill_serves() {
        let (_, ink) = selection_for("#4682fb66", &["#000000", "#f5f5f5"]);
        assert!(ink == "#ffffff" || ink == "#0b0d12");
    }

    #[test]
    fn says_alpha_reads_the_code_not_the_colour() {
        assert_eq!(
            [
                says_alpha("#abc"),
                says_alpha("#abcd"),
                says_alpha("aabbcc"),
                says_alpha("#aabbcc80")
            ],
            [false, true, false, true]
        );
        assert_eq!(
            [
                says_alpha("rgb(1,2,3)"),
                says_alpha("rgba(1,2,3,0.5)"),
                says_alpha("hsl(1 2% 3% / 50%)")
            ],
            [false, true, true]
        );
    }

    #[test]
    fn snap_without_host_steps_is_the_value() {
        assert_eq!(
            snap_alpha_step(
                0.42,
                1.0,
                true,
                &SnapOpts {
                    min: 0.0,
                    max: 1.0,
                    snap: None
                }
            ),
            0.42
        );
    }

    #[test]
    fn snap_shows_the_stored_step() {
        assert_eq!(snap_alpha_step(0.98, 1.0, false, &snap_opts()), 0.95);
    }

    #[test]
    fn one_key_press_down_from_solid_lands_on_95() {
        assert_eq!(snap_alpha_step(0.99, 1.0, true, &snap_opts()), 0.95);
    }

    #[test]
    fn one_key_press_up_from_95_reaches_solid() {
        assert_eq!(snap_alpha_step(0.96, 0.95, true, &snap_opts()), 1.0);
    }

    #[test]
    fn below_the_steps_a_key_press_moves_one_percent() {
        assert_eq!(snap_alpha_step(0.6, 0.61, true, &snap_opts()), 0.6);
    }

}
