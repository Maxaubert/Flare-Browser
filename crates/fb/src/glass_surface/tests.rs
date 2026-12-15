use super::*;
use std::time::{Duration, Instant};

fn rgba(w: u32, h: u32, mut f: impl FnMut(u32, u32) -> [u8; 3]) -> Vec<u8> {
    let mut v = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let c = f(x, y);
            v.extend_from_slice(&[c[0], c[1], c[2], 255]);
        }
    }
    v
}

#[test]
fn a_crop_of_a_same_size_picture_is_a_copy_and_swaps_bgra() {
    let px = rgba(10, 10, |x, y| [x as u8 * 10, y as u8 * 10, 7]);
    let shot = Shot {
        w: 10,
        h: 10,
        px: &px,
        bgra: false,
    };
    let c = crop_backdrop(shot, (10, 10), (2, 3, 4, 2), 0, [1, 2, 3]).unwrap();
    assert_eq!(c.len(), 4 * 2 * 4);
    assert_eq!(&c[0..4], &[20, 30, 7, 255]);
    // The same bytes read as BGRA come out as RGBA.
    let swapped = crop_backdrop(
        Shot { bgra: true, ..shot },
        (10, 10),
        (2, 3, 4, 2),
        0,
        [1, 2, 3],
    )
    .unwrap();
    assert_eq!(&swapped[0..4], &[7, 30, 20, 255]);
}

#[test]
fn a_crop_takes_the_ground_outside_the_page_and_a_margin_around() {
    let px = rgba(8, 8, |_, _| [200, 100, 50]);
    let shot = Shot {
        w: 8,
        h: 8,
        px: &px,
        bgra: false,
    };
    // A slab reaching 2 px above the page area: its top rows are the ground; a margin of 1 adds a ring.
    let c = crop_backdrop(shot, (8, 8), (1, -2, 4, 4), 1, [9, 8, 7]).unwrap();
    let w = 6;
    assert_eq!(&c[0..3], &[9, 8, 7]);
    let at = |x: usize, y: usize| &c[(y * w + x) * 4..(y * w + x) * 4 + 3];
    assert_eq!(at(2, 2), &[9, 8, 7]);
    assert_eq!(at(2, 4), &[200, 100, 50]);
    assert!(crop_backdrop(shot, (8, 8), (0, 0, 0, 4), 0, [0; 3]).is_none());
    assert!(
        crop_backdrop(
            Shot {
                px: &px[..8],
                ..shot
            },
            (8, 8),
            (0, 0, 2, 2),
            0,
            [0; 3]
        )
        .is_none()
    );
}

#[test]
fn a_smaller_picture_is_sampled_smoothly_to_the_page_size() {
    // A 2 x 1 picture of black and white stretched over 8 px: a ramp, not two blocks.
    let px = vec![0, 0, 0, 255, 255, 255, 255, 255];
    let shot = Shot {
        w: 2,
        h: 1,
        px: &px,
        bgra: false,
    };
    let c = crop_backdrop(shot, (8, 2), (0, 0, 8, 1), 0, [0; 3]).unwrap();
    let row: Vec<u8> = (0..8).map(|x| c[x * 4]).collect();
    assert!(row.windows(2).all(|p| p[0] <= p[1]), "{row:?}");
    assert_eq!(row[0], 0);
    assert_eq!(row[7], 255);
    assert!(row[3] > 0 && row[3] < 255, "{row:?}");
}

#[test]
fn the_mode_is_clear_only_for_the_glass_theme() {
    assert_eq!(mode(false, true), 0);
    assert_eq!(mode(false, false), 0);
    assert_eq!(mode(true, false), 1);
    assert_eq!(mode(true, true), 2);
}

fn wait_ready(p: &mut Plate) -> bool {
    let end = Instant::now() + Duration::from_secs(20);
    while Instant::now() < end {
        if p.poll() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    false
}

fn key(w: u32, h: u32, pressed: bool) -> Key {
    Key {
        w,
        h,
        radius: 12f32.to_bits(),
        scale: 1f32.to_bits(),
        src: 1,
        pressed,
        style: 0,
    }
}

fn ask(p: &mut Plate, k: Key, back: &[u8], page: (u32, u32), at: (i32, i32)) -> bool {
    let params = surface_params(12.0, 1.0);
    let m = margin_for(&params);
    p.want(
        k,
        &params,
        || {
            crop_backdrop(
                Shot {
                    w: page.0,
                    h: page.1,
                    px: back,
                    bgra: false,
                },
                page,
                (at.0, at.1, k.w, k.h),
                m,
                [0; 3],
            )
        },
        || {},
    )
}

#[test]
fn a_lens_is_made_off_thread_and_composes_under_a_snapshot() {
    let back = rgba(300, 200, |x, y| {
        if x % 20 == 0 || y % 20 == 0 {
            [255, 255, 255]
        } else {
            [40, 90, 160]
        }
    });
    let mut p = Plate::new();
    let k = key(160, 60, false);
    assert!(ask(&mut p, k, &back, (300, 200), (40, 40)));
    assert!(p.has(k));
    // Not ready yet: nothing fits, the surface keeps its flat tint.
    assert!(!p.fits(160, 60) || p.last_ms.is_some());
    assert!(wait_ready(&mut p));
    assert!(p.fits(160, 60));
    assert!(!p.fits(160, 61));
    // A snapshot with a solid opaque square in the middle: it stays on top of the lens.
    let (sw, sh) = (160usize, 60usize);
    let mut snap = vec![0u8; sw * sh * 4];
    for y in 20..40 {
        for x in 60..100 {
            let i = (y * sw + x) * 4;
            snap[i..i + 4].copy_from_slice(&[10, 20, 30, 255]);
        }
    }
    let c = p.compose(&snap, 160, 60, None).unwrap();
    assert_eq!((c.w, c.h), (160 + 2 * c.pad, 60 + 2 * c.pad));
    let at = |x: i32, y: i32| {
        let i = (((y + c.pad) * c.w + x + c.pad) * 4) as usize;
        [c.px[i], c.px[i + 1], c.px[i + 2], c.px[i + 3]]
    };
    assert_eq!(at(80, 30), [10, 20, 30, 255]);
    // The lens is solid inside the slab and clear far outside it.
    assert_eq!(at(20, 30)[3], 255);
    assert_eq!(at(-c.pad, -c.pad)[3], 0);
    // A wrong-size snapshot is refused (the window falls back to its flat tint).
    assert!(p.compose(&snap, 159, 60, None).is_none());
}

#[test]
fn the_pointer_spot_lights_the_rim_without_a_new_lens() {
    let back = rgba(300, 200, |_, _| [30, 30, 40]);
    let mut p = Plate::new();
    assert!(ask(
        &mut p,
        key(200, 60, false),
        &back,
        (300, 200),
        (30, 30)
    ));
    assert!(wait_ready(&mut p));
    let renders = p.renders;
    let snap = vec![0u8; 200 * 60 * 4];
    let still = p.compose(&snap, 200, 60, None).unwrap();
    let spot = p.compose(&snap, 200, 60, Some((30.0, 2.0))).unwrap();
    assert_eq!(p.renders, renders);
    let sum = |c: &Composed, x0: usize, x1: usize| -> u32 {
        let mut t = 0u32;
        for y in 0..(c.h as usize) {
            for x in x0..x1 {
                t += u32::from(c.px[(y * c.w as usize + x) * 4]);
            }
        }
        t
    };
    let pad = still.pad as usize;
    let near = (pad, pad + 70);
    let far = (pad + 130, pad + 200);
    assert!(sum(&spot, near.0, near.1) > sum(&still, near.0, near.1));
    assert_eq!(sum(&spot, far.0, far.1), sum(&still, far.0, far.1));
}

#[test]
fn a_press_asks_for_the_deeper_lens() {
    let back = rgba(300, 200, |x, _| [(x % 256) as u8, 80, 80]);
    let mut p = Plate::new();
    assert!(ask(
        &mut p,
        key(120, 50, false),
        &back,
        (300, 200),
        (30, 30)
    ));
    assert!(wait_ready(&mut p));
    assert!(!p.shows_pressed());
    assert!(ask(&mut p, key(120, 50, true), &back, (300, 200), (30, 30)));
    // The shallow lens stays up until the deep one comes.
    assert!(p.fits(120, 50));
    assert!(wait_ready(&mut p));
    assert!(p.shows_pressed());
}

#[test]
fn a_surface_too_big_for_the_budget_stays_flat() {
    let back = rgba(64, 64, |_, _| [0; 3]);
    let mut p = Plate::new();
    let k = key(2000, 900, false);
    assert!(!ask(&mut p, k, &back, (64, 64), (0, 0)));
    assert!(!p.can(k));
    assert_eq!(p.why_flat, "too big");
    assert!(!p.fits(2000, 900));
}

#[test]
fn a_slow_render_makes_that_size_and_bigger_flat_for_good() {
    let mut p = Plate::new();
    p.slow_area = Some(100 * 100);
    assert!(p.can(key(99, 100, false)));
    assert!(!p.can(key(100, 100, false)));
    assert!(!p.can(key(200, 100, false)));
}

#[test]
fn no_picture_means_flat_and_nothing_is_started() {
    let mut p = Plate::new();
    let params = surface_params(12.0, 1.0);
    assert!(!p.want(key(100, 40, false), &params, || None, || {}));
    assert!(!p.has(key(100, 40, false)));
    assert_eq!(p.why_flat, "no picture");
}

#[test]
fn a_bright_picture_dims_the_glass_and_a_dark_one_keeps_it_clear() {
    let base = surface_params(12.0, 1.0);
    let white = rgba(40, 40, |_, _| [250, 250, 250]);
    let dark = rgba(40, 40, |_, _| [12, 14, 20]);
    let w = adapt_to_backdrop(base, Some(&white));
    let d = adapt_to_backdrop(base, Some(&dark));
    assert!(w.brightness < 0.5 && w.tint[3] > base.tint[3]);
    assert!((d.brightness - base.brightness).abs() < 1e-6 && d.tint[3] == base.tint[3]);
    assert_eq!(adapt_to_backdrop(base, None), base);
}

mod pictures;
