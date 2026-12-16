//! The pure part of the chrome glass: wallpapers in, window pictures out. Set `FB_K3_SHOTS` to a folder to keep the
//! pictures as PNG files.
#![allow(clippy::chunks_exact_to_as_chunks)]

use super::*;
use crate::glass_ground::{self, Colours, Place, Source};
use std::time::Instant;

/// A test wallpaper: 0 a dark night with soft blobs, 1 a bright day (sky, hills, sun), 2 colourful bands. Every one
/// carries straight lines (a grid) so a bend is easy to see.
pub(crate) fn wallpaper(kind: u32, w: u32, h: u32) -> Rgba {
    let mut px = vec![255u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let (u, v) = (x as f32 / w as f32, y as f32 / h as f32);
            let c: [f32; 3] = match kind {
                0 => {
                    let b = |cx: f32, cy: f32, r: f32| {
                        (-(((u - cx).powi(2) + (v - cy).powi(2)) / r)).exp()
                    };
                    [
                        14.0 + 90.0 * b(0.2, 0.3, 0.05) + 30.0 * b(0.8, 0.8, 0.08),
                        18.0 + 40.0 * b(0.5, 0.5, 0.06) + 60.0 * b(0.8, 0.8, 0.08),
                        40.0 + 120.0 * b(0.3, 0.7, 0.07) + 90.0 * b(0.2, 0.3, 0.05),
                    ]
                }
                1 => {
                    let sun = (-(((u - 0.72).powi(2) + (v - 0.28).powi(2)) / 0.01)).exp();
                    let hill = if v > 0.62 + 0.08 * (u * 7.0).sin() {
                        1.0
                    } else {
                        0.0
                    };
                    [
                        (150.0 + 90.0 * v + 80.0 * sun) * (1.0 - hill) + 70.0 * hill,
                        (190.0 + 40.0 * v + 60.0 * sun) * (1.0 - hill) + 150.0 * hill,
                        (235.0 - 20.0 * v) * (1.0 - hill) + 80.0 * hill,
                    ]
                }
                _ => {
                    let t = (u * 3.0 + v * 2.0 + (v * 9.0).sin() * 0.15).rem_euclid(1.0);
                    [
                        120.0 + 120.0 * (t * std::f32::consts::TAU).sin(),
                        110.0 + 100.0 * (t * std::f32::consts::TAU + 2.1).sin(),
                        130.0 + 110.0 * (t * std::f32::consts::TAU + 4.2).sin(),
                    ]
                }
            };
            let grid = x % 60 < 3 || y % 60 < 3;
            let o = ((y * w + x) * 4) as usize;
            for k in 0..3 {
                px[o + k] = if grid {
                    245
                } else {
                    c[k].clamp(0.0, 255.0) as u8
                };
            }
        }
    }
    Rgba {
        width: w,
        height: h,
        pixels: px,
    }
}

/// The boxes the Slint window gives for the new look (card): the same numbers as `glass-boxes` in `app.slint`.
pub(crate) fn boxes(w: u32, h: u32, side_w: f32, scale: f32) -> Vec<Slab> {
    let k = |v: f32| (v * scale).round();
    let b = |kind, x: f32, y: f32, ww: f32, hh: f32, r: f32| Slab {
        kind,
        x: k(x) as i32,
        y: k(y) as i32,
        w: k(ww).max(1.0) as u32,
        h: k(hh).max(1.0) as u32,
        radius: k(r),
    };
    let (lw, lh) = (w as f32 / scale, h as f32 / scale);
    vec![
        b(Kind::Side, 6.0, 38.0, side_w - 12.0, lh - 38.0 - 6.0, 14.0),
        b(Kind::Row, 6.0, 3.0, lw - 12.0, 30.0, 15.0),
        b(Kind::Nav, 12.0, 4.0, 84.0, 28.0, 14.0),
        b(
            Kind::Pill,
            lw / 2.0 - 150.0 + side_w / 2.0,
            5.0,
            300.0,
            26.0,
            13.0,
        ),
    ]
}

fn save(name: &str, img: &Rgba) {
    if let Ok(dir) = std::env::var("FB_K3_SHOTS") {
        let d = std::path::Path::new(&dir);
        let _ = std::fs::create_dir_all(d);
        let bytes = crate::png_image::encode_png(img).expect("png");
        std::fs::write(d.join(format!("{name}.png")), bytes).expect("write");
    }
}

/// A crop enlarged by whole pixels, to look at the rim.
fn zoom(px: &[u8], w: u32, x0: u32, y0: u32, cw: u32, ch: u32, k: u32) -> Rgba {
    let mut out = vec![255u8; (cw * k * ch * k * 4) as usize];
    for y in 0..ch * k {
        for x in 0..cw * k {
            let s = (((y0 + y / k) * w + x0 + x / k) * 4) as usize;
            let o = ((y * cw * k + x) * 4) as usize;
            out[o..o + 3].copy_from_slice(&px[s..s + 3]);
        }
    }
    Rgba {
        width: cw * k,
        height: ch * k,
        pixels: out,
    }
}

fn place(w: u32, h: u32) -> Place {
    Place {
        mon: (0, 0, 1920, 1080),
        win: (320, 140, w, h),
    }
}

#[test]
fn the_ground_is_the_wallpaper_at_the_windows_place_and_is_dim_enough() {
    for kind in 0..3 {
        let wall = wallpaper(kind, 1920, 1080);
        let (g, src) =
            glass_ground::ground(Some(&wall), place(1280, 800), Colours::glass()).unwrap();
        assert_eq!(src, Source::Wallpaper);
        assert_eq!((g.width, g.height), (1280, 800));
        assert!(g.pixels.chunks_exact(4).all(|p| p[3] == 255));
        let mean = g
            .pixels
            .chunks_exact(4)
            .map(|p| 0.2126 * f32::from(p[0]) + 0.7152 * f32::from(p[1]) + 0.0722 * f32::from(p[2]))
            .sum::<f32>()
            / (1280.0 * 800.0)
            / 255.0;
        // Bright wallpapers are brought down so light text reads on them.
        assert!(mean < 0.40, "wallpaper {kind} stays too bright: {mean}");
        save(&format!("ground-wall{kind}"), &g);
    }
}

#[test]
fn the_ground_moves_with_the_window_and_falls_back_to_the_aurora() {
    let wall = wallpaper(2, 1920, 1080);
    let a = glass_ground::ground(Some(&wall), place(640, 400), Colours::glass())
        .unwrap()
        .0;
    let mut p = place(640, 400);
    p.win.0 += 400;
    let b = glass_ground::ground(Some(&wall), p, Colours::glass())
        .unwrap()
        .0;
    assert_ne!(
        a.pixels, b.pixels,
        "a moved window sees another part of the wallpaper"
    );
    let (c, src) = glass_ground::ground(None, place(640, 400), Colours::glass()).unwrap();
    assert_eq!(src, Source::Aurora);
    assert!(c.pixels.chunks_exact(4).all(|p| p[3] == 255));
    // A wallpaper that is not a whole picture is the aurora too.
    let bad = Rgba {
        width: 10,
        height: 10,
        pixels: vec![0; 12],
    };
    assert_eq!(
        glass_ground::ground(Some(&bad), place(64, 64), Colours::glass())
            .unwrap()
            .1,
        Source::Aurora
    );
    assert!(glass_ground::ground(None, place(0, 64), Colours::glass()).is_none());
}

fn flat_tint() -> [u8; 4] {
    let s = fb_theme::look::Palette::glass().side;
    [s[0], s[1], s[2], s[3]]
}

#[test]
fn the_slabs_refract_the_ground_and_leave_the_middle_straight() {
    // A ground of straight vertical lines: inside the sidebar the lines stay straight in the middle and are moved in the
    // bezel (the displacement is along the normal, toward the middle).
    let (w, h) = (400u32, 300u32);
    let mut g = Rgba {
        width: w,
        height: h,
        pixels: vec![40; (w * h * 4) as usize],
    };
    for y in 0..h {
        for x in 0..w {
            let o = ((y * w + x) * 4) as usize;
            g.pixels[o + 3] = 255;
            if x % 20 == 0 {
                g.pixels[o..o + 3].copy_from_slice(&[230, 230, 230]);
            }
        }
    }
    let slab = Slab {
        kind: Kind::Side,
        x: 40,
        y: 20,
        w: 200,
        h: 260,
        radius: 14.0,
    };
    let mut cache = LensCache::new();
    let done = compose(&g, &[slab], 1.0, flat_tint(), &[], &mut cache);
    assert_eq!((done.w, done.h), (w, h));
    assert!(done.px.chunks_exact(4).all(|p| p[3] == 255));
    // The middle: the line at x = 140 stays at x = 140 for every row between y = 100 and 200.
    let col_of_line = |y: u32| -> u32 {
        (100..180)
            .max_by_key(|&x| u32::from(done.px[((y * w + x) * 4) as usize + 1]))
            .unwrap()
    };
    assert!(
        (100..200)
            .step_by(10)
            .all(|y| col_of_line(y) == col_of_line(100)),
        "the middle stays straight"
    );
    // Outside the slab, far from its shadow, the ground is untouched.
    let o = ((150 * w + 380) * 4) as usize;
    assert_eq!(&done.px[o..o + 3], &g.pixels[o..o + 3]);
    // Inside the bezel the picture differs from a plain tint of the ground: the line that sat at x = 60 is not at 60.
    let near_rim = |x: u32| u32::from(done.px[((150 * w + x) * 4) as usize + 1]);
    let plain_line = near_rim(60);
    let moved = (46..60).chain(61..80).map(near_rim).max().unwrap();
    assert!(
        moved > plain_line || plain_line < 100,
        "a line near the rim is displaced"
    );
}

#[test]
fn a_slow_or_huge_slab_falls_back_to_the_flat_tint() {
    let g = Rgba {
        width: 300,
        height: 200,
        pixels: [30u8, 40, 60, 255].repeat(300 * 200),
    };
    let s = Slab {
        kind: Kind::Pill,
        x: 50,
        y: 50,
        w: 160,
        h: 40,
        radius: 20.0,
    };
    let mut cache = LensCache::new();
    let flat = compose(
        &g,
        &[s],
        1.0,
        [255, 255, 255, 60],
        &[(Kind::Pill, 100)],
        &mut cache,
    );
    assert_eq!(flat.slabs, vec![(Kind::Pill, flat.slabs[0].1, true)]);
    let o = ((70 * 300 + 130) * 4) as usize;
    assert!(
        flat.px[o] > 30,
        "the flat tint lightens the middle of the pill"
    );
    let lens = compose(&g, &[s], 1.0, [255, 255, 255, 60], &[], &mut cache);
    assert!(!lens.slabs[0].2);
}

/// Pictures and times: the window's chrome over each wallpaper at two sizes and a fractional scale. `FB_K3_SHOTS`.
#[test]
fn k3_chrome_pictures_and_times() {
    let mut cache = LensCache::new();
    for (name, w, h, scale, side) in [
        ("1280x800", 1280u32, 800u32, 1.0f32, 224.0f32),
        ("900x600", 900, 600, 1.0, 224.0),
        ("1280x800-s150", 1920, 1200, 1.5, 224.0),
    ] {
        for kind in 0..3 {
            let wall = wallpaper(kind, 1920, 1080);
            let t0 = Instant::now();
            let (g, _) = glass_ground::ground(Some(&wall), place(w, h), Colours::glass()).unwrap();
            let g_ms = t0.elapsed().as_secs_f64() * 1000.0;
            let t1 = Instant::now();
            let done = compose(
                &g,
                &boxes(w, h, side, scale),
                scale,
                flat_tint(),
                &[],
                &mut cache,
            );
            let c_ms = t1.elapsed().as_secs_f64() * 1000.0;
            let per: Vec<String> = done
                .slabs
                .iter()
                .map(|(k, ms, f)| format!("{k:?} {ms:.1}{}", if *f { " flat" } else { "" }))
                .collect();
            println!(
                "K3-TIME {name} wall{kind}: ground {g_ms:.1} ms, slabs {c_ms:.1} ms ({})",
                per.join(", ")
            );
            if kind == 0 || kind == 2 {
                save(
                    &format!("zoom-{name}-wall{kind}"),
                    &zoom(&done.px, done.w, 0, 0, 300, 200, 4),
                );
            }
            save(
                &format!("chrome-{name}-wall{kind}"),
                &Rgba {
                    width: done.w,
                    height: done.h,
                    pixels: done.px,
                },
            );
        }
    }
}

/// The chrome over a SHARP picture (no ground blur): the grid must bend inside each bezel and stay straight in the
/// middle of the slab. A real wallpaper is soft, so this is the picture that shows the warp.
#[test]
fn k3_chrome_warp_on_a_sharp_grid() {
    // The grid is bright on purpose: switch the luma cap off so the lines keep their order of brightness.
    super::CAP_OFF.store(true, std::sync::atomic::Ordering::Relaxed);
    let (w, h) = (1280u32, 800u32);
    let mut g = wallpaper(0, w, h);
    // A brighter grid every 20 px, so lines fall inside the bezel as well as in the middle.
    for y in 0..h {
        for x in 0..w {
            let o = ((y * w + x) * 4) as usize;
            if x % 20 < 3 || y % 20 < 3 {
                g.pixels[o..o + 3].copy_from_slice(&[240, 200, 90]);
            }
        }
    }
    let mut cache = LensCache::new();
    let done = compose(
        &g,
        &boxes(w, h, 224.0, 1.0),
        1.0,
        flat_tint(),
        &[],
        &mut cache,
    );
    save(
        "sharp-full",
        &Rgba {
            width: w,
            height: h,
            pixels: done.px.clone(),
        },
    );
    save("sharp-zoom-side", &zoom(&done.px, w, 0, 30, 240, 160, 5));
    save("sharp-zoom-row", &zoom(&done.px, w, 0, 0, 240, 40, 5));
    save("sharp-zoom-pill", &zoom(&done.px, w, 460, 0, 240, 40, 5));
    // A vertical grid line is found by its brightest column on a row between two horizontal lines, in the middle of the
    // sidebar's height (the chrome caps bright backdrops, so the grid is dim and a horizontal line would tie).
    let col_of = |lo: u32, hi: u32| -> u32 {
        (lo..hi)
            .max_by_key(|&x| u32::from(done.px[((410 * w + x) * 4) as usize]))
            .unwrap()
    };
    // The slab starts at x = 6. The line at x = 120 (114 px in) stays where it is; the one at x = 20 (14 px in, inside
    // the bezel) is moved toward the middle.
    let mid = col_of(117, 126);
    assert!(
        (120..=122).contains(&mid),
        "a line in the middle stays where it is (found at {mid})"
    );
    let rim = col_of(10, 30);
    assert!(
        rim != 20 && rim != 21,
        "a line in the bezel is bent toward the middle (found at {rim})"
    );
    // And down the line it stays vertical in the middle: the same column on every row.
    let col_at = |y: u32| {
        (117..126)
            .max_by_key(|&x| u32::from(done.px[(((y + 10) * w + x) * 4) as usize]))
            .unwrap()
    };
    let cols: Vec<u32> = (120..700).step_by(40).map(col_at).collect();
    // (The sidebar's calmer, wider blur of look W3 smears a line over several columns, so the brightest one may tie
    // and move by one column: the line is still straight.)
    assert!(
        cols.iter().all(|&c| c.abs_diff(mid) <= 1),
        "mid {mid}, columns {cols:?}"
    );
}

/// Look K4: the same sharp grid under the sidebar's corner in every style and at three strengths, zoomed. `FB_K3_SHOTS`.
#[test]
fn k4_sharp_grid_styles_and_strengths() {
    use crate::glass_style::{self, GlassPrefs, Style};
    let (w, h) = (1280u32, 800u32);
    let mut g = wallpaper(0, w, h);
    for y in 0..h {
        for x in 0..w {
            let o = ((y * w + x) * 4) as usize;
            if x % 20 < 3 || y % 20 < 3 {
                g.pixels[o..o + 3].copy_from_slice(&[240, 200, 90]);
            }
        }
    }
    let mut cache = LensCache::new();
    let mut shifts = Vec::new();
    for (style, strength) in [
        (Style::Clear, 50u32),
        (Style::Clear, 100),
        (Style::Clear, 130),
        (Style::Frosted, 100),
        (Style::Edge, 100),
    ] {
        glass_style::set(GlassPrefs { style, strength });
        let done = compose(
            &g,
            &boxes(w, h, 224.0, 1.0),
            1.0,
            flat_tint(),
            &[],
            &mut cache,
        );
        let name = format!("k4-grid-{}-{strength}", style.word());
        save(&name, &zoom(&done.px, w, 0, 30, 130, 100, 6));
        // How far the line at x = 20 (14 px inside the slab) moved.
        let col = (10..40u32)
            .max_by_key(|&x| u32::from(done.px[((400 * w + x) * 4) as usize]))
            .unwrap();
        shifts.push((name, col));
    }
    glass_style::set(GlassPrefs::default());
    println!("K4-GRID line at x=20 found at {shifts:?}");
    let by = |n: &str| shifts.iter().find(|s| s.0 == n).unwrap().1;
    assert!(
        by("k4-grid-clear-130").abs_diff(20) >= by("k4-grid-clear-50").abs_diff(20),
        "a stronger glass bends the rim line at least as far"
    );
}
