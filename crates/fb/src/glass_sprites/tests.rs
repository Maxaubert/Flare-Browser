use super::*;
use std::time::Instant;

fn rgba_on(bg: [u8; 3], s: &Sprite) -> crate::png_image::Rgba {
    let mut px = Vec::new();
    for p in s.px.chunks(4) {
        let keep = u32::from(255 - p[3]);
        for k in 0..3 {
            px.push((u32::from(p[k]) + u32::from(bg[k]) * keep / 255).min(255) as u8);
        }
        px.push(255);
    }
    crate::png_image::Rgba {
        width: s.w,
        height: s.h,
        pixels: px,
    }
}

#[test]
fn the_sprites_have_their_sizes_and_a_see_through_corner() {
    let pal = fb_theme::look::Palette::glass();
    for scale in [1.0f32, 1.5] {
        let t0 = Instant::now();
        let s = make(&pal, scale);
        println!(
            "K3-SPRITES scale {scale}: four lenses in {:.1} ms (debug build)",
            t0.elapsed().as_secs_f64() * 1000.0
        );
        for (sp, size) in [
            (&s.toggle_off, TOGGLE),
            (&s.toggle_on, TOGGLE),
            (&s.slider, SLIDER),
            (&s.marker, MARKER),
        ] {
            assert_eq!(
                (sp.w, sp.h),
                (
                    (size.0 * scale).round() as u32,
                    (size.1 * scale).round() as u32
                )
            );
            assert_eq!(sp.px.len(), (sp.w * sp.h * 4) as usize);
            assert_eq!(sp.px[3], 0, "the corner is clear");
            let mid = ((sp.h / 2 * sp.w + sp.w / 2) * 4 + 3) as usize;
            assert_eq!(sp.px[mid], 255, "the middle is solid glass");
        }
    }
}

/// Pictures of each sprite on the page colour, enlarged, for people to look at. `FB_K3_SHOTS`.
#[test]
fn k3_sprite_pictures() {
    let Ok(dir) = std::env::var("FB_K3_SHOTS") else {
        return;
    };
    let pal = fb_theme::look::Palette::glass();
    let s = make(&pal, 1.0);
    let g = [pal.ground[0], pal.ground[1], pal.ground[2]];
    // Four sprites side by side, 5 times.
    let (k, gap) = (5u32, 10u32);
    let imgs: Vec<_> = [&s.toggle_off, &s.toggle_on, &s.slider, &s.marker]
        .iter()
        .map(|sp| rgba_on(g, sp))
        .collect();
    let (tw, th) = (
        imgs.iter().map(|i| i.width * k + gap).sum::<u32>() + gap,
        48 * k + 2 * gap,
    );
    let mut out = vec![0u8; (tw * th * 4) as usize];
    for p in out.chunks_mut(4) {
        p.copy_from_slice(&[g[0], g[1], g[2], 255]);
    }
    let mut x0 = gap;
    for i in &imgs {
        for y in 0..i.height * k {
            for x in 0..i.width * k {
                let s = (((y / k) * i.width + x / k) * 4) as usize;
                let o = (((y + gap) * tw + x0 + x) * 4) as usize;
                out[o..o + 4].copy_from_slice(&i.pixels[s..s + 4]);
            }
        }
        x0 += i.width * k + gap;
    }
    let d = std::path::Path::new(&dir);
    let _ = std::fs::create_dir_all(d);
    let bytes = crate::png_image::encode_png(&crate::png_image::Rgba {
        width: tw,
        height: th,
        pixels: out,
    })
    .unwrap();
    std::fs::write(d.join("sprites-5x.png"), bytes).unwrap();
}
