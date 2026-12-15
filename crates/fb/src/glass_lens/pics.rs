use super::*;
use std::time::Instant;

const FONT: [(char, [u8; 5]); 20] = [
    ('L', [0b100, 0b100, 0b100, 0b100, 0b111]),
    ('I', [0b111, 0b010, 0b010, 0b010, 0b111]),
    ('Q', [0b111, 0b101, 0b101, 0b111, 0b001]),
    ('U', [0b101, 0b101, 0b101, 0b101, 0b111]),
    ('D', [0b110, 0b101, 0b101, 0b101, 0b110]),
    ('G', [0b111, 0b100, 0b101, 0b101, 0b111]),
    ('A', [0b111, 0b101, 0b111, 0b101, 0b101]),
    ('S', [0b111, 0b100, 0b111, 0b001, 0b111]),
    ('E', [0b111, 0b100, 0b110, 0b100, 0b111]),
    ('N', [0b101, 0b111, 0b111, 0b111, 0b101]),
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

fn put(b: &mut [u8], w: u32, h: u32, x: i32, y: i32, c: [u8; 3]) {
    if x >= 0 && y >= 0 && (x as u32) < w && (y as u32) < h {
        let i = ((y as u32 * w + x as u32) * 4) as usize;
        b[i..i + 3].copy_from_slice(&c);
    }
}

fn text(b: &mut [u8], w: u32, h: u32, s: &str, x0: i32, y0: i32, scale: i32, c: [u8; 3]) {
    let mut x = x0;
    for ch in s.chars() {
        let g = FONT
            .iter()
            .find(|(k, _)| *k == ch)
            .map(|(_, g)| *g)
            .unwrap_or([0; 5]);
        for (ry, row) in g.iter().enumerate() {
            for rx in 0..3 {
                if row >> (2 - rx) & 1 == 1 {
                    for dy in 0..scale {
                        for dx in 0..scale {
                            put(b, w, h, x + rx * scale + dx, y0 + ry as i32 * scale + dy, c);
                        }
                    }
                }
            }
        }
        x += 4 * scale;
    }
}

/// Grid lines, colour blobs and text: straight things, so any bending shows.
fn backdrop(w: u32, h: u32, dark: bool) -> Vec<u8> {
    let (bg, grid, ink) = if dark {
        ([22u8, 26, 38], [70u8, 80, 110], [235u8, 238, 245])
    } else {
        ([232u8, 236, 244], [150u8, 160, 185], [25u8, 30, 45])
    };
    let mut b = vec![255u8; (w * h * 4) as usize];
    let blobs: [(f32, f32, f32, [f32; 3]); 5] = [
        (140.0, 120.0, 120.0, [0.95, 0.35, 0.25]),
        (420.0, 90.0, 140.0, [0.2, 0.7, 0.95]),
        (700.0, 220.0, 150.0, [0.95, 0.8, 0.2]),
        (300.0, 380.0, 150.0, [0.5, 0.9, 0.4]),
        (640.0, 440.0, 130.0, [0.8, 0.3, 0.9]),
    ];
    for y in 0..h {
        for x in 0..w {
            let mut c = [bg[0] as f32, bg[1] as f32, bg[2] as f32];
            for (bx, by, br, bc) in blobs {
                let d = (((x as f32 - bx).powi(2) + (y as f32 - by).powi(2)).sqrt() / br).min(1.0);
                let a = (1.0 - d).powi(2) * 0.85;
                for k in 0..3 {
                    c[k] += (bc[k] * 255.0 - c[k]) * a;
                }
            }
            let i = ((y * w + x) * 4) as usize;
            for k in 0..3 {
                b[i + k] = c[k] as u8;
            }
        }
    }
    for y in 0..h {
        for x in 0..w {
            // Grid every 20 px, diagonals every 60 px and rings round (400, 260): lines that meet the edge at every angle.
            let (dx, dy) = (x as f32 - 400.0, y as f32 - 260.0);
            let ring = ((dx * dx + dy * dy).sqrt() % 40.0) < 1.5;
            if x % 20 == 0 || y % 20 == 0 || (x + y) % 60 < 2 || (x + 2000 - y) % 60 < 2 || ring {
                put(&mut b, w, h, x as i32, y as i32, grid);
            }
        }
    }
    for (i, line) in [
        "LIQUID GLASS 2468",
        "LENS 0123 5678",
        "GLASS LINES 1234",
        "LIQUID LENS 8642",
    ]
    .iter()
    .enumerate()
    {
        for k in 0..4 {
            text(
                &mut b,
                w,
                h,
                line,
                24 + (k % 2) * 380,
                14 + i as i32 * 36 + (k / 2) * 280,
                4,
                ink,
            );
        }
    }
    b
}

fn over(base: &mut [u8], bw: u32, bh: u32, r: &Rendered, x0: i32, y0: i32) {
    for y in 0..r.height {
        for x in 0..r.width {
            let (bx, by) = (x0 + x as i32 - r.pad as i32, y0 + y as i32 - r.pad as i32);
            if bx < 0 || by < 0 || bx as u32 >= bw || by as u32 >= bh {
                continue;
            }
            let s = ((y * r.width + x) * 4) as usize;
            let d = ((by as u32 * bw + bx as u32) * 4) as usize;
            let a = r.pixels[s + 3] as u32;
            for k in 0..3 {
                base[d + k] =
                    (r.pixels[s + k] as u32 + base[d + k] as u32 * (255 - a) / 255).min(255) as u8;
            }
        }
    }
}

fn save(path: &std::path::Path, px: &[u8], w: u32, h: u32) {
    let f = std::fs::File::create(path).unwrap();
    let mut e = png::Encoder::new(std::io::BufWriter::new(f), w, h);
    e.set_color(png::ColorType::Rgba);
    e.set_depth(png::BitDepth::Eight);
    e.write_header().unwrap().write_image_data(px).unwrap();
}

fn zoom(src: &[u8], sw: u32, x0: u32, y0: u32, w: u32, h: u32, k: u32) -> (Vec<u8>, u32, u32) {
    let (zw, zh) = (w * k, h * k);
    let mut o = vec![255u8; (zw * zh * 4) as usize];
    for y in 0..zh {
        for x in 0..zw {
            let s = (((y0 + y / k) * sw + x0 + x / k) * 4) as usize;
            let d = ((y * zw + x) * 4) as usize;
            o[d..d + 4].copy_from_slice(&src[s..s + 4]);
        }
    }
    (o, zw, zh)
}

#[test]
fn glass_lens_pictures() {
    let Ok(dir) = std::env::var("FB_GLASS_SHOTS") else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).unwrap();
    let (bw, bh) = (800u32, 520u32);
    let mut log = String::new();
    let mut cache = LensCache::new();
    let surfaces: [(&str, i32, i32, u32, u32, f32); 4] = [
        ("bar", 100, 30, 600, 64, 32.0),
        ("card", 60, 160, 320, 200, 24.0),
        ("button", 470, 190, 40, 40, 20.0),
        ("knob", 470, 300, 56, 26, 13.0),
    ];
    for dark in [true, false] {
        let tone = if dark { Tone::Dark } else { Tone::Light };
        let back = backdrop(bw, bh, dark);
        let bd = Backdrop {
            width: bw,
            height: bh,
            rgba: &back,
        };
        if dark {
            save(&dir.join("backdrop-dark.png"), &back, bw, bh);
        }
        for (pname, preset) in [
            ("clear", Preset::Clear),
            ("frosted", Preset::Frosted),
            ("edge", Preset::Edge),
        ] {
            let mut comp = back.clone();
            for (name, x, y, w, h, r) in surfaces {
                let p = LensParams::preset(preset, tone, r);
                let t0 = Instant::now();
                let first = render(&mut cache, &bd, Rect { x, y, w, h }, &p, None).unwrap();
                let cold = t0.elapsed().as_secs_f64() * 1e3;
                let t1 = Instant::now();
                let n = 5;
                for _ in 0..n {
                    render(&mut cache, &bd, Rect { x, y, w, h }, &p, None).unwrap();
                }
                let warm = t1.elapsed().as_secs_f64() * 1e3 / n as f64;
                log.push_str(&format!(
                    "{} {} {}: {}x{} cold (map built) {:.2} ms, warm (cached map) {:.2} ms\n",
                    if dark { "dark" } else { "light" },
                    pname,
                    name,
                    w,
                    h,
                    cold,
                    warm
                ));
                over(&mut comp, bw, bh, &first, x, y);
            }
            let tag = format!("{}-{}", pname, if dark { "dark" } else { "light" });
            save(&dir.join(format!("sheet-{tag}.png")), &comp, bw, bh);
            // Zooms: the bar's left end, the button and the knob, 4x.
            let (z, zw, zh) = zoom(&comp, bw, 90, 20, 150, 84, 5);
            save(&dir.join(format!("zoom-bar-{tag}.png")), &z, zw, zh);
            let (z, zw, zh) = zoom(&comp, bw, 450, 170, 100, 180, 4);
            save(&dir.join(format!("zoom-small-{tag}.png")), &z, zw, zh);
        }
    }
    // The pointer spot and the pressed state, on the dark card.
    let back = backdrop(bw, bh, true);
    let bd = Backdrop {
        width: bw,
        height: bh,
        rgba: &back,
    };
    let mut comp = back.clone();
    let p = LensParams::preset(Preset::Clear, Tone::Dark, 32.0);
    let a = render(
        &mut cache,
        &bd,
        Rect {
            x: 100,
            y: 30,
            w: 600,
            h: 64,
        },
        &p,
        Some((140.0, 10.0)),
    )
    .unwrap();
    over(&mut comp, bw, bh, &a, 100, 30);
    let q = LensParams::preset(Preset::Clear, Tone::Dark, 20.0).pressed();
    let b = render(
        &mut cache,
        &bd,
        Rect {
            x: 470,
            y: 190,
            w: 40,
            h: 40,
        },
        &q,
        None,
    )
    .unwrap();
    over(&mut comp, bw, bh, &b, 470, 190);
    save(&dir.join("pointer-and-pressed.png"), &comp, bw, bh);
    std::fs::write(dir.join("timings.txt"), log).unwrap();
}
