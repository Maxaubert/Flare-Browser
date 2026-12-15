use super::*;

/// A backdrop of one solid colour.
fn solid(w: u32, h: u32, c: [u8; 3]) -> Vec<u8> {
    let mut v = Vec::with_capacity((w * h * 4) as usize);
    for _ in 0..w * h {
        v.extend_from_slice(&[c[0], c[1], c[2], 255]);
    }
    v
}

/// The lens with every look switched off: only the bending is left.
fn neutral(radius: f32) -> LensParams {
    LensParams {
        blur: 0.0,
        saturation: 1.0,
        brightness: 1.0,
        lift: 0.0,
        tint: [0.0; 4],
        rim: 0.0,
        glow: 0.0,
        shade: 0.0,
        spot: 0.0,
        shadow: None,
        dispersion: 0.0,
        ..LensParams::preset(Preset::Clear, Tone::Dark, radius)
    }
}

fn rect(w: u32, h: u32) -> Rect {
    Rect { x: 0, y: 0, w, h }
}

/// White vertical line at column `col` on black.
fn vline(w: u32, h: u32, col: u32) -> Vec<u8> {
    let mut v = solid(w, h, [0, 0, 0]);
    for y in 0..h {
        let i = ((y * w + col) * 4) as usize;
        v[i..i + 3].copy_from_slice(&[255, 255, 255]);
    }
    v
}

fn px(r: &Rendered, x: u32, y: u32) -> [u8; 4] {
    let i = (((y + r.pad) * r.width + x + r.pad) * 4) as usize;
    [
        r.pixels[i],
        r.pixels[i + 1],
        r.pixels[i + 2],
        r.pixels[i + 3],
    ]
}

/// The column in row `y` where channel `ch` is brightest (the line's apparent place).
fn peak(r: &Rendered, y: u32, ch: usize, w: u32) -> f32 {
    let (mut best, mut at) = (0u8, 0u32);
    for x in 0..w {
        let v = px(r, x, y)[ch];
        if v > best {
            best = v;
            at = x;
        }
    }
    at as f32
}

#[test]
fn centre_pixel_is_unchanged() {
    // A smooth colour ramp: the centre, far from the bezel, must come out exactly as it went in.
    let (w, h) = (200u32, 100u32);
    let mut b = solid(w, h, [0, 0, 0]);
    for y in 0..h {
        for x in 0..w {
            let i = ((y * w + x) * 4) as usize;
            b[i] = (x * 255 / w) as u8;
            b[i + 1] = (y * 255 / h) as u8;
            b[i + 2] = 90;
        }
    }
    let bd = Backdrop {
        width: w,
        height: h,
        rgba: &b,
    };
    let mut c = LensCache::new();
    let r = render(&mut c, &bd, rect(w, h), &neutral(20.0), None).unwrap();
    let i = ((50 * w + 100) * 4) as usize;
    assert_eq!(&px(&r, 100, 50)[..3], &b[i..i + 3]);
    // With the full Clear look the centre moves only by the blur, tint and lift (a smooth ramp stays close).
    let full = LensParams::preset(Preset::Clear, Tone::Dark, 20.0);
    let f = render(
        &mut c,
        &bd,
        rect(w, h),
        &LensParams {
            shadow: None,
            ..full
        },
        None,
    )
    .unwrap();
    let a = px(&f, 100, 50);
    for k in 0..3 {
        assert!(
            (a[k] as i32 - b[i + k] as i32).abs() < 40,
            "channel {k}: {a:?} vs {:?}",
            &b[i..i + 3]
        );
    }
}

#[test]
fn the_line_near_the_edge_bends_and_the_centre_stays_straight() {
    let (w, h) = (200u32, 100u32);
    let near = vline(w, h, 6);
    let mut c = LensCache::new();
    let r = render(
        &mut c,
        &Backdrop {
            width: w,
            height: h,
            rgba: &near,
        },
        rect(w, h),
        &neutral(20.0),
        None,
    )
    .unwrap();
    // The sample comes from nearer the middle, so the line is seen nearer the rim than where it is.
    let at = peak(&r, 50, 1, 40);
    assert!(at < 5.0, "line at 6 seen at {at}");
    // The map says the same.
    let (dx, dy) = c.map(w, h, &neutral(20.0)).unwrap().shift(2, 50);
    assert!(dx > 1.0 && dy.abs() < 1e-3, "{dx} {dy}");
    // A line in the flat middle stays put, on every row.
    let mid = vline(w, h, 100);
    let r = render(
        &mut c,
        &Backdrop {
            width: w,
            height: h,
            rgba: &mid,
        },
        rect(w, h),
        &neutral(20.0),
        None,
    )
    .unwrap();
    for y in [30, 50, 70] {
        assert_eq!(px(&r, 100, y)[..3], [255, 255, 255]);
        assert_eq!(px(&r, 99, y)[..3], [0, 0, 0]);
    }
}

#[test]
fn dispersion_separates_channels_only_in_the_bezel() {
    let (w, h) = (200u32, 100u32);
    let mut b = solid(w, h, [0, 0, 0]);
    for y in 0..h {
        for x in 0..w {
            let i = ((y * w + x) * 4) as usize;
            let v = (x * 255 / w) as u8;
            b[i..i + 3].copy_from_slice(&[v, v, v]);
        }
    }
    let bd = Backdrop {
        width: w,
        height: h,
        rgba: &b,
    };
    let mut c = LensCache::new();
    let p = LensParams {
        dispersion: 0.3,
        ..neutral(20.0)
    };
    let r = render(&mut c, &bd, rect(w, h), &p, None).unwrap();
    let rim = px(&r, 3, 50);
    assert!(rim[0] != rim[2], "rim channels {rim:?}");
    let mid = px(&r, 100, 50);
    assert!(
        mid[0] == mid[1] && mid[1] == mid[2],
        "centre channels {mid:?}"
    );
    let r0 = render(&mut c, &bd, rect(w, h), &neutral(20.0), None).unwrap();
    let rim0 = px(&r0, 3, 50);
    assert!(rim0[0] == rim0[2]);
}

#[test]
fn the_map_is_symmetric() {
    let mut c = LensCache::new();
    let (w, h) = (120u32, 70u32);
    let m = c.map(w, h, &neutral(25.0)).unwrap();
    for y in 0..h {
        for x in 0..w {
            let (dx, dy) = m.shift(x, y);
            let (mx, my) = m.shift(w - 1 - x, y);
            assert!(
                (dx + mx).abs() < 1e-3 && (dy - my).abs() < 1e-3,
                "x mirror at {x},{y}"
            );
            let (vx, vy) = m.shift(x, h - 1 - y);
            assert!(
                (dx - vx).abs() < 1e-3 && (dy + vy).abs() < 1e-3,
                "y mirror at {x},{y}"
            );
            assert_eq!(m.coverage(x, y), m.coverage(w - 1 - x, h - 1 - y));
        }
    }
}

#[test]
fn corners_are_antialiased() {
    let mut c = LensCache::new();
    let m = c.map(100, 100, &neutral(30.0)).unwrap();
    assert_eq!(m.coverage(0, 0), 0);
    assert_eq!(m.coverage(50, 50), 255);
    let partial = (0..30u32)
        .flat_map(|y| (0..30u32).map(move |x| (x, y)))
        .filter(|&(x, y)| (1..255).contains(&m.coverage(x, y)))
        .count();
    assert!(partial >= 20, "only {partial} partial pixels on the arc");
}

#[test]
fn the_cache_returns_the_same_map() {
    let mut c = LensCache::new();
    let p = neutral(20.0);
    let a = c.map(100, 60, &p).unwrap();
    let b = c.map(100, 60, &p).unwrap();
    assert!(Arc::ptr_eq(&a, &b));
    assert_eq!((c.hits, c.misses), (1, 1));
    // Blur, tint and colour do not change the map.
    let q = LensParams {
        blur: 9.0,
        saturation: 2.0,
        ..p
    };
    assert!(Arc::ptr_eq(&a, &c.map(100, 60, &q).unwrap()));
    // A new size or radius is a new map; the cache keeps at most CACHE_MAPS.
    for i in 0..10 {
        c.map(100 + i, 60, &p).unwrap();
    }
    assert!(c.maps.len() <= CACHE_MAPS);
    assert!(!Arc::ptr_eq(&a, &c.map(100, 60, &p).unwrap()));
}

#[test]
fn odd_sizes_do_not_panic_or_allocate_much() {
    let b = solid(10, 10, [9, 9, 9]);
    let bd = Backdrop {
        width: 10,
        height: 10,
        rgba: &b,
    };
    let mut c = LensCache::new();
    let p = LensParams::preset(Preset::Clear, Tone::Dark, 20.0);
    assert!(render(&mut c, &bd, rect(0, 10), &p, None).is_none());
    assert!(render(&mut c, &bd, rect(10, 0), &p, None).is_none());
    assert!(render(&mut c, &bd, rect(MAX_SIDE + 1, 4), &p, None).is_none());
    assert!(render(&mut c, &bd, rect(MAX_SIDE, MAX_SIDE), &p, None).is_none());
    assert!(render(&mut c, &bd, rect(u32::MAX, u32::MAX), &p, None).is_none());
    assert!(c.maps.is_empty());
    // A backdrop whose bytes do not match, and an empty one.
    let bad = Backdrop {
        width: 10,
        height: 10,
        rgba: &b[..8],
    };
    assert!(render(&mut c, &bad, rect(5, 5), &p, None).is_none());
    assert!(
        render(
            &mut c,
            &Backdrop {
                width: 0,
                height: 0,
                rgba: &[]
            },
            rect(5, 5),
            &p,
            None
        )
        .is_none()
    );
    // Tiny, a slab bigger than its backdrop, off the picture, and strange numbers.
    for (w, h) in [(1, 1), (2, 3), (3, 1), (40, 40)] {
        let r = render(
            &mut c,
            &bd,
            Rect { x: -30, y: 5, w, h },
            &p,
            Some((3.0, 3.0)),
        )
        .unwrap();
        assert_eq!(r.pixels.len(), (r.width * r.height * 4) as usize);
    }
    let weird = LensParams {
        radius: f32::NAN,
        bezel: f32::INFINITY,
        blur: f32::NAN,
        index: 0.0,
        relief: -5.0,
        max_shift: f32::NAN,
        ..p
    };
    let r = render(&mut c, &bd, rect(30, 30), &weird, None);
    assert!(r.is_some());
    // The biggest allowed slab stays inside the cap.
    let m = c.map(1400, 1400, &p).unwrap();
    assert!(m.px.len() as u64 <= MAX_PIXELS);
}

#[test]
fn pressing_bends_more() {
    let mut c = LensCache::new();
    let p = neutral(20.0);
    let sum = |m: &LensMap| -> f32 { m.px.iter().map(|q| q.dx.abs() + q.dy.abs()).sum() };
    let a = sum(&c.map(100, 60, &p).unwrap());
    let b = sum(&c.map(100, 60, &p.pressed()).unwrap());
    assert!(b > a * 1.2, "{a} -> {b}");
}

#[test]
fn the_pointer_spot_lights_the_rim_near_it() {
    let (w, h) = (200u32, 60u32);
    let b = solid(w, h, [40, 40, 40]);
    let bd = Backdrop {
        width: w,
        height: h,
        rgba: &b,
    };
    let p = LensParams {
        spot: 0.6,
        ..neutral(30.0)
    };
    let mut c = LensCache::new();
    let none = render(&mut c, &bd, rect(w, h), &p, None).unwrap();
    let near = render(&mut c, &bd, rect(w, h), &p, Some((150.0, 2.0))).unwrap();
    assert!(px(&near, 150, 3)[1] > px(&none, 150, 3)[1] + 10);
    assert_eq!(px(&near, 20, 30), px(&none, 20, 30));
}

#[test]
fn blur_keeps_flat_colour_and_spreads_a_point() {
    let (w, h) = (41usize, 41usize);
    let mut b = vec![255u8; w * h * 4];
    for i in 0..w * h {
        b[i * 4..i * 4 + 3].copy_from_slice(&[100, 100, 100]);
    }
    let mut flat = b.clone();
    blur3(&mut flat, w, h, 3.0);
    assert!(flat.chunks(4).all(|q| q[0] == 100));
    let mut dot = vec![255u8; w * h * 4];
    for i in 0..w * h {
        dot[i * 4..i * 4 + 3].copy_from_slice(&[0, 0, 0]);
    }
    let c = (20 * w + 20) * 4;
    dot[c..c + 3].copy_from_slice(&[255, 255, 255]);
    blur3(&mut dot, w, h, 3.0);
    assert!(dot[c] < 20 && dot[c] > 0);
    assert!(dot[(20 * w + 24) * 4] > 0);
    let total: u32 = dot.chunks(4).map(|q| q[0] as u32).sum();
    assert!((total as i32 - 255).abs() < 60, "mass {total}");
}

#[test]
fn alpha_is_solid_inside_clear_at_the_corner_and_the_shadow_stays_outside() {
    let b = solid(100, 60, [80, 80, 80]);
    let bd = Backdrop {
        width: 100,
        height: 60,
        rgba: &b,
    };
    let mut c = LensCache::new();
    let p = LensParams::preset(Preset::Clear, Tone::Dark, 30.0);
    let r = render(&mut c, &bd, rect(100, 60), &p, None).unwrap();
    assert!(r.pad > 0);
    assert_eq!(px(&r, 50, 30)[3], 255);
    // Below the slab the shadow is a partial alpha; far above it nothing.
    assert!(px(&r, 50, 60 + r.pad / 2)[3] > 0);
    assert_eq!(r.pixels[3], 0);
    // Premultiplied: no channel above alpha.
    assert!(
        r.pixels
            .chunks(4)
            .all(|q| q[0] <= q[3] && q[1] <= q[3] && q[2] <= q[3])
    );
}

#[test]
fn big_slabs_fall_back_to_the_flat_tint() {
    assert!(affordable(600, 64) && affordable(320, 200) && affordable(40, 40));
    assert!(!affordable(1920, 1080) && !affordable(0, 5));
}
