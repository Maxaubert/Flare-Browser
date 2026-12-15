//! Pictures and timings of every wired surface over three page stills, headless (Slint's software renderer, no
//! screen). Set `FB_GLASS_SHOTS` to a folder: `cargo nextest run -p fb glass_popups_pictures`. Without it the test
//! only checks that each surface draws.

#![allow(clippy::too_many_arguments, clippy::type_complexity)]

use super::*;
use crate::glass_glue::{Surface, picture_for};
use slint::ComponentHandle;

const FONT: [(char, [u8; 5]); 27] = [
    ('A', [0b111, 0b101, 0b111, 0b101, 0b101]),
    ('B', [0b110, 0b101, 0b110, 0b101, 0b110]),
    ('C', [0b111, 0b100, 0b100, 0b100, 0b111]),
    ('D', [0b110, 0b101, 0b101, 0b101, 0b110]),
    ('E', [0b111, 0b100, 0b110, 0b100, 0b111]),
    ('G', [0b111, 0b100, 0b101, 0b101, 0b111]),
    ('H', [0b101, 0b101, 0b111, 0b101, 0b101]),
    ('I', [0b111, 0b010, 0b010, 0b010, 0b111]),
    ('L', [0b100, 0b100, 0b100, 0b100, 0b111]),
    ('N', [0b101, 0b111, 0b111, 0b111, 0b101]),
    ('O', [0b111, 0b101, 0b101, 0b101, 0b111]),
    ('P', [0b111, 0b101, 0b111, 0b100, 0b100]),
    ('R', [0b110, 0b101, 0b110, 0b101, 0b101]),
    ('S', [0b111, 0b100, 0b111, 0b001, 0b111]),
    ('T', [0b111, 0b010, 0b010, 0b010, 0b010]),
    ('U', [0b101, 0b101, 0b101, 0b101, 0b111]),
    ('W', [0b101, 0b101, 0b111, 0b111, 0b101]),
    ('0', [0b111, 0b101, 0b101, 0b101, 0b111]),
    ('1', [0b010, 0b110, 0b010, 0b010, 0b111]),
    ('2', [0b111, 0b001, 0b111, 0b100, 0b111]),
    ('3', [0b111, 0b001, 0b111, 0b001, 0b111]),
    ('4', [0b101, 0b101, 0b111, 0b001, 0b001]),
    ('5', [0b111, 0b100, 0b111, 0b001, 0b111]),
    ('6', [0b111, 0b100, 0b111, 0b101, 0b111]),
    ('7', [0b111, 0b001, 0b001, 0b001, 0b001]),
    ('8', [0b111, 0b101, 0b111, 0b101, 0b111]),
    (' ', [0, 0, 0, 0, 0]),
];

fn put(b: &mut [u8], w: u32, x: i32, y: i32, c: [u8; 3]) {
    if x >= 0 && y >= 0 && (x as u32) < w {
        let i = ((y as u32 * w + x as u32) * 4) as usize;
        if i + 2 < b.len() {
            b[i..i + 3].copy_from_slice(&c);
        }
    }
}

fn text(b: &mut [u8], w: u32, s: &str, x0: i32, y0: i32, scale: i32, c: [u8; 3]) {
    let mut x = x0;
    for ch in s.chars() {
        let g = FONT
            .iter()
            .find(|(k, _)| *k == ch)
            .map_or([0; 5], |(_, g)| *g);
        for (ry, row) in g.iter().enumerate() {
            for rx in 0..3 {
                if row >> (2 - rx) & 1 == 1 {
                    for dy in 0..scale {
                        for dx in 0..scale {
                            put(b, w, x + rx * scale + dx, y0 + ry as i32 * scale + dy, c);
                        }
                    }
                }
            }
        }
        x += 4 * scale;
    }
}

/// A light web page: white, a heading, columns of text lines, a straight grid of rules and a few blocks of colour.
fn light_page(w: u32, h: u32) -> Vec<u8> {
    let mut b = rgba(w, h, |_, _| [250, 250, 248]);
    for x in (0..w).step_by(40) {
        for y in 0..h {
            put(&mut b, w, x as i32, y as i32, [214, 218, 226]);
        }
    }
    for y in (0..h).step_by(40) {
        for x in 0..w {
            put(&mut b, w, x as i32, y as i32, [214, 218, 226]);
        }
    }
    for (i, line) in [
        "WORLD NEWS 2024",
        "LIQUID GLASS",
        "THE PAGE STAYS STRAIGHT",
        "GRID 8 LINES",
    ]
    .iter()
    .enumerate()
    {
        text(&mut b, w, line, 60, 60 + i as i32 * 90, 8, [24, 28, 40]);
    }
    for (i, c) in [
        [220, 60, 60],
        [60, 140, 220],
        [250, 190, 40],
        [60, 180, 110],
    ]
    .iter()
    .enumerate()
    {
        for y in 380..470 {
            for x in 70 + i as i32 * 290..70 + i as i32 * 290 + 230 {
                put(&mut b, w, x, y, *c);
            }
        }
    }
    for i in 0..14 {
        text(
            &mut b,
            w,
            "TEXT LINE 0123456789 ",
            60,
            520 + i * 16,
            2,
            [60, 66, 80],
        );
    }
    b
}

/// A dark page: near-black, light rules and text, coloured bars.
fn dark_page(w: u32, h: u32) -> Vec<u8> {
    let mut b = rgba(w, h, |x, y| {
        [16 + (y * 10 / h) as u8 + (x / 200) as u8, 18, 28]
    });
    for x in (0..w).step_by(32) {
        for y in 0..h {
            put(&mut b, w, x as i32, y as i32, [64, 76, 110]);
        }
    }
    for y in (0..h).step_by(32) {
        for x in 0..w {
            put(&mut b, w, x as i32, y as i32, [64, 76, 110]);
        }
    }
    for (i, line) in [
        "DARK MODE",
        "LINES 2 4 6 8",
        "SEARCH THE WEB",
        "WIDE TEXT 0123",
    ]
    .iter()
    .enumerate()
    {
        text(&mut b, w, line, 60, 50 + i as i32 * 96, 9, [232, 236, 245]);
    }
    for (i, c) in [[255, 120, 60], [90, 200, 255], [190, 120, 255]]
        .iter()
        .enumerate()
    {
        for y in 440..500 {
            for x in 60 + i as i32 * 380..60 + i as i32 * 380 + 300 {
                put(&mut b, w, x, y, *c);
            }
        }
    }
    b
}

/// A busy photo-like page: a warm to cold gradient, smooth blobs, fine stripes and noise.
fn photo(w: u32, h: u32) -> Vec<u8> {
    let mut seed = 0x9e3779b9u32;
    let mut rnd = move || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        (seed & 0xff) as f32 / 255.0
    };
    rgba(w, h, |x, y| {
        let (fx, fy) = (x as f32 / w as f32, y as f32 / h as f32);
        let mut c = [
            255.0 * (0.9 - 0.7 * fx + 0.1 * (fy * 6.0).sin()),
            255.0 * (0.35 + 0.4 * (fx * 5.0 + fy * 3.0).sin().abs()),
            255.0 * (0.25 + 0.7 * fx * fy),
        ];
        for (cx, cy, r, col) in [
            (0.3, 0.4, 0.22, [255.0, 220.0, 90.0]),
            (0.75, 0.3, 0.18, [40.0, 90.0, 200.0]),
            (0.55, 0.78, 0.25, [20.0, 130.0, 80.0]),
        ] {
            let d = (((fx - cx) * 1.6).powi(2) + (fy - cy).powi(2)).sqrt() / r;
            if d < 1.0 {
                let t = (1.0 - d).powf(0.6);
                for k in 0..3 {
                    c[k] = c[k] * (1.0 - t) + col[k] * t;
                }
            }
        }
        let stripe = if ((x + y) / 6) % 2 == 0 { 14.0 } else { -14.0 };
        let n = (rnd() - 0.5) * 30.0;
        [
            (c[0] + stripe + n).clamp(0.0, 255.0) as u8,
            (c[1] + stripe + n).clamp(0.0, 255.0) as u8,
            (c[2] + stripe + n).clamp(0.0, 255.0) as u8,
        ]
    })
}

/// `c` (premultiplied BGRA) laid over the opaque RGBA picture `still`, its slab corner at `at`.
fn lay(still: &mut [u8], sw: i32, c: &Composed, at: (i32, i32)) {
    for y in 0..c.h {
        for x in 0..c.w {
            let (px, py) = (at.0 - c.pad + x, at.1 - c.pad + y);
            if px < 0 || py < 0 || px >= sw {
                continue;
            }
            let i = ((py * sw + px) * 4) as usize;
            if i + 3 >= still.len() {
                continue;
            }
            let s = ((y * c.w + x) * 4) as usize;
            let a = u32::from(c.px[s + 3]);
            let (b, g, r) = (c.px[s], c.px[s + 1], c.px[s + 2]);
            for (k, v) in [r, g, b].into_iter().enumerate() {
                still[i + k] =
                    (u32::from(v) + u32::from(still[i + k]) * (255 - a) / 255).min(255) as u8;
            }
        }
    }
}

fn save(path: &std::path::Path, px: &[u8], w: u32, h: u32) {
    let file = std::fs::File::create(path).expect("png file");
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()
        .expect("header")
        .write_image_data(px)
        .expect("data");
}

/// The part of `px` at (x, y), w by h, `k` times larger; `pair`: two such parts side by side.
fn zoom(px: &[u8], pw: u32, x: u32, y: u32, w: u32, h: u32, k: u32) -> (Vec<u8>, u32, u32) {
    let mut out = vec![255u8; (w * k * h * k * 4) as usize];
    for oy in 0..h * k {
        for ox in 0..w * k {
            let (sx, sy) = (x + ox / k, y + oy / k);
            let s = ((sy * pw + sx) * 4) as usize;
            let d = ((oy * w * k + ox) * 4) as usize;
            if s + 3 < px.len() {
                out[d..d + 4].copy_from_slice(&px[s..s + 4]);
            }
        }
    }
    (out, w * k, h * k)
}

fn side_by_side(a: (Vec<u8>, u32, u32), b: (Vec<u8>, u32, u32)) -> (Vec<u8>, u32, u32) {
    let (w, h) = (a.1 + 8 + b.1, a.2.max(b.2));
    let mut out = vec![128u8; (w * h * 4) as usize];
    for (img, x0) in [(&a, 0u32), (&b, a.1 + 8)] {
        for y in 0..img.2 {
            let d = ((y * w + x0) * 4) as usize;
            out[d..d + (img.1 * 4) as usize]
                .copy_from_slice(&img.0[(y * img.1 * 4) as usize..((y + 1) * img.1 * 4) as usize]);
        }
    }
    (out, w, h)
}

fn snapshot_of(w: &slint::Window) -> Option<(Vec<u8>, u32, u32)> {
    std::thread::sleep(Duration::from_millis(60));
    slint::platform::update_timers_and_animations();
    let shot = w.take_snapshot().ok()?;
    Some((
        crate::quick_window::premultiplied_bgra(shot.as_bytes()),
        shot.width(),
        shot.height(),
    ))
}

/// What one run of a surface cost.
struct Cost {
    crop_ms: f64,
    render_ms: f64,
    compose_ms: f64,
}

/// Asks the surface's lens as the app does (picture crop on this thread, render on a worker), waits for it.
fn lens_for(
    surf: &mut Surface,
    still: &[u8],
    page: (u32, u32),
    at: (i32, i32),
    size: (u32, u32),
    radius: f32,
    scale: f32,
    pressed: bool,
) -> Cost {
    let params = surface_params(radius, scale);
    let k = Key {
        w: size.0,
        h: size.1,
        radius: radius.to_bits(),
        scale: scale.to_bits(),
        src: 7,
        pressed,
        style: 0,
    };
    let t0 = Instant::now();
    let crop = crop_backdrop(
        Shot {
            w: page.0,
            h: page.1,
            px: still,
            bgra: false,
        },
        page,
        (at.0, at.1, size.0, size.1),
        margin_for(&params),
        [0x16, 0x18, 0x1f],
    );
    let crop_ms = t0.elapsed().as_secs_f64() * 1000.0;
    assert!(surf.plate.want(k, &params, || crop, || {}));
    assert!(wait_ready(&mut surf.plate));
    Cost {
        crop_ms,
        render_ms: surf.plate.last_ms.unwrap_or(0.0),
        compose_ms: 0.0,
    }
}

struct Rig {
    omni: crate::OmniWindow,
    pop: crate::DownloadsPopup,
    sw: crate::TabSwitcher,
}

fn rig() -> Rig {
    let _ = slint::platform::set_platform(Box::new(crate::layout_test::Headless));
    let pal = fb_theme::look::Palette::glass();
    let suggest = |title: &str, url: &str, tab: bool, selected: bool| {
        let [tp, th, tn] = crate::suggest_hit::split(title, "git");
        let [up, uh, un] = crate::suggest_hit::split(url, "git");
        crate::SuggestRow {
            title: title.into(),
            url: url.into(),
            bookmarked: !tab && !selected,
            selected,
            tab,
            has_icon: false,
            icon: Default::default(),
            letter: title[..1].into(),
            tint: slint::Color::from_rgb_u8(0x6e, 0x77, 0x81),
            head: "".into(),
            lead: 0,
            title_pre: tp.into(),
            title_hit: th.into(),
            title_post: tn.into(),
            url_pre: up.into(),
            url_hit: uh.into(),
            url_post: un.into(),
        }
    };
    let omni = crate::OmniWindow::new().expect("omni");
    crate::look::set_all(&omni, &pal);
    omni.set_open(true);
    omni.set_rows(slint::ModelRc::new(slint::VecModel::from(vec![
        suggest(
            "GitHub: Flare-Browser",
            "github.com/Maxaubert/Flare-Browser",
            true,
            false,
        ),
        suggest(
            "Slint docs: Animations",
            "slint.dev/docs/animations",
            false,
            true,
        ),
        suggest(
            "Git history of a browser",
            "news.example/item?id=1",
            false,
            false,
        ),
    ])));
    omni.set_text("git".into());
    omni.set_room(200.0);
    let dl = |id: &str, file: &str, status: &str, f: f32, state: &str, failed: bool| {
        crate::DownloadItem {
            id: id.into(),
            file: file.into(),
            status: status.into(),
            fraction: f,
            state: state.into(),
            kind: "ZIP".into(),
            failed,
        }
    };
    let pop = crate::DownloadsPopup::new().expect("popup");
    crate::look::set_all(&pop, &pal);
    pop.set_rows(slint::ModelRc::new(slint::VecModel::from(vec![
        dl(
            "1",
            "big-archive.zip",
            "41 MB of 90 MB, 6 MB/s",
            0.45,
            "running",
            false,
        ),
        dl("2", "report.pdf", "2.1 MB", 1.0, "done", false),
        dl(
            "3",
            "broken.iso",
            "Failed (server said 403)",
            0.4,
            "ended",
            true,
        ),
    ])));
    pop.set_show_foot(true);
    let sw = crate::TabSwitcher::new().expect("switcher");
    crate::look::set_all(&sw, &pal);
    let item = |title: &str, marked: bool, r: u8| crate::SwitchItem {
        title: title.into(),
        icon: Default::default(),
        has_icon: false,
        thumb: Default::default(),
        has_thumb: false,
        tint: slint::Color::from_rgb_u8(r, 90, 140),
        letter: title[..1].into(),
        marked,
    };
    sw.set_items(slint::ModelRc::new(slint::VecModel::from(vec![
        item("Example", false, 40),
        item("News", true, 120),
        item("Docs", false, 80),
        item("Maps", false, 160),
    ])));
    omni.show().expect("shown");
    pop.show().expect("shown");
    sw.show().expect("shown");
    Rig { omni, pop, sw }
}

#[test]
fn glass_popups_pictures() {
    let dir = std::env::var("FB_GLASS_SHOTS")
        .ok()
        .map(std::path::PathBuf::from);
    if let Some(d) = &dir {
        std::fs::create_dir_all(d).unwrap();
    }
    let rig = rig();
    let page = (1280u32, 800u32);
    let stills: [(&str, Vec<u8>); 3] = [
        ("light-page", light_page(page.0, page.1)),
        ("dark-page", dark_page(page.0, page.1)),
        ("busy-photo", photo(page.0, page.1)),
    ];
    // (name, window, slab size px, place on the page, radius)
    let omni_size = (640u32, 169u32);
    rig.omni
        .window()
        .set_size(slint::PhysicalSize::new(omni_size.0, omni_size.1));
    let pop_h = crate::downloads_popup::height_for(3, true) as u32;
    rig.pop
        .window()
        .set_size(slint::PhysicalSize::new(380, pop_h));
    let sw_size = crate::switcher_glue::size_for(4);
    let sw_px = (sw_size.0 as u32, sw_size.1 as u32);
    rig.sw
        .window()
        .set_size(slint::PhysicalSize::new(sw_px.0, sw_px.1));
    let mut log = String::new();
    for (sname, still) in &stills {
        // Whole-frame picture with all three glass surfaces over this still.
        let mut frame = still.clone();
        let mut flat_frame = still.clone();
        let surfaces: [(&str, &slint::Window, (u32, u32), (i32, i32), f32); 3] = [
            ("omni", rig.omni.window(), omni_size, (320, 250), 14.0),
            ("downloads", rig.pop.window(), (380, pop_h), (860, 90), 14.0),
            ("switcher", rig.sw.window(), sw_px, (287, 560), 14.0),
        ];
        for (name, win, size, at, radius) in surfaces {
            let mut surf = Surface::new();
            let t0 = Instant::now();
            // The flat tint (what the surface is until its lens comes, and when it falls back).
            let flat = match name {
                "omni" => picture_for(&rig.omni, true, &mut surf, size, || snapshot_of(win)),
                "downloads" => picture_for(&rig.pop, true, &mut surf, size, || snapshot_of(win)),
                _ => picture_for(&rig.sw, true, &mut surf, size, || snapshot_of(win)),
            }
            .expect("flat picture");
            let flat_c = Composed {
                px: flat.0,
                w: flat.1,
                h: flat.2,
                pad: flat.3,
            };
            lay(&mut flat_frame, page.0 as i32, &flat_c, at);
            let mut cost = lens_for(&mut surf, still, page, at, size, radius, 1.0, false);
            let t1 = Instant::now();
            let glass = match name {
                "omni" => picture_for(&rig.omni, true, &mut surf, size, || snapshot_of(win)),
                "downloads" => picture_for(&rig.pop, true, &mut surf, size, || snapshot_of(win)),
                _ => picture_for(&rig.sw, true, &mut surf, size, || snapshot_of(win)),
            }
            .expect("glass picture");
            cost.compose_ms = (t1.elapsed().as_secs_f64() * 1000.0 - 60.0 * 1.0).max(0.0);
            assert!(glass.3 > 0, "{name} has room for its shadow");
            let glass_c = Composed {
                px: glass.0,
                w: glass.1,
                h: glass.2,
                pad: glass.3,
            };
            lay(&mut frame, page.0 as i32, &glass_c, at);
            log.push_str(&format!(
                "{sname} {name} {}x{} px (debug build): crop {:.2} ms, lens render {:.1} ms, compose+snapshot {:.1} ms, total {:.0} ms\n",
                size.0, size.1, cost.crop_ms, cost.render_ms, cost.compose_ms,
                t0.elapsed().as_secs_f64() * 1000.0
            ));
            if let Some(d) = &dir {
                let (x, y) = (at.0 as u32 - 30, at.1 as u32 - 24);
                let (w, h) = ((size.0 + 60).min(page.0 - x), (size.1 + 60).min(page.1 - y));
                let a = zoom(&flat_frame, page.0, x, y, w, h, 2);
                let b = zoom(&frame, page.0, x, y, w, h, 2);
                let (px, pw, ph) = side_by_side(a, b);
                save(
                    &d.join(format!("{sname}-{name}-flat-vs-glass.png")),
                    &px,
                    pw,
                    ph,
                );
            }
        }
        if let Some(d) = &dir {
            save(
                &d.join(format!("{sname}-frame-glass.png")),
                &frame,
                page.0,
                page.1,
            );
        }
    }
    // The pointer's spot and a press, on the search bar over the busy photo.
    let (sname, still) = &stills[2];
    let at = (320, 250);
    let mut surf = Surface::new();
    lens_for(&mut surf, still, page, at, omni_size, 14.0, 1.0, false);
    let mut shots = Vec::new();
    for (label, pointer, pressed) in [
        ("rest", None, false),
        ("spot-left", Some((90.0, 8.0)), false),
        ("spot-right", Some((560.0, 160.0)), false),
        ("pressed", None, true),
    ] {
        if pressed {
            lens_for(&mut surf, still, page, at, omni_size, 14.0, 1.0, true);
        }
        surf.pointer = pointer;
        let g = picture_for(&rig.omni, true, &mut surf, omni_size, || {
            snapshot_of(rig.omni.window())
        })
        .unwrap();
        let mut frame = still.clone();
        lay(
            &mut frame,
            page.0 as i32,
            &Composed {
                px: g.0,
                w: g.1,
                h: g.2,
                pad: g.3,
            },
            at,
        );
        let z = zoom(&frame, page.0, 290, 226, 700, 230, 1);
        shots.push((label, z));
    }
    if let Some(d) = &dir {
        for (label, (px, w, h)) in &shots {
            save(&d.join(format!("{sname}-omni-{label}.png")), px, *w, *h);
        }
        std::fs::write(d.join("timings-debug.txt"), &log).unwrap();
    }
    assert!(!log.is_empty());
}
