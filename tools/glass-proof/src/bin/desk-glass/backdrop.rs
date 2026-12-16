//! A made-up desktop for the offscreen checks and the committed pictures: a wallpaper, a white document and a dark
//! terminal with real text (GDI). Nothing of the person's screen is in it.

use windows::core::HSTRING;
use windows::Win32::Foundation::{COLORREF, RECT};
use windows::Win32::Graphics::Gdi::*;

/// BGRA rows of a `w` x `h` desktop, drawn at `s` device pixels per logical pixel.
pub fn synthetic(w: u32, h: u32, s: f32) -> Vec<u8> {
    let mut px = vec![0u8; (w * h * 4) as usize];
    // The wallpaper: a diagonal gradient with soft colour discs and thin diagonal stripes.
    let discs: [(f32, f32, f32, [f32; 3]); 6] = [
        (0.12, 0.16, 150.0, [255.0, 122.0, 40.0]),
        (0.30, 0.05, 110.0, [31.0, 214.0, 122.0]),
        (0.08, 0.55, 190.0, [255.0, 45.0, 120.0]),
        (0.55, 0.10, 130.0, [255.0, 214.0, 40.0]),
        (0.92, 0.80, 210.0, [40.0, 200.0, 255.0]),
        (0.40, 0.92, 160.0, [170.0, 120.0, 255.0]),
    ];
    for y in 0..h {
        for x in 0..w {
            let t = (x as f32 / w as f32 + y as f32 / h as f32) / 2.0;
            let mut c = [20.0 + 30.0 * t, 60.0 + 90.0 * t, 150.0 + 60.0 * t];
            for (dx, dy, r, col) in discs {
                let d = (x as f32 - dx * w as f32).hypot(y as f32 - dy * h as f32);
                let a = (r * s + 0.5 - d).clamp(0.0, 1.0);
                for k in 0..3 {
                    c[k] += (col[k] - c[k]) * a;
                }
            }
            if ((x + y) as f32 / s) % 46.0 < 3.0 {
                for v in &mut c {
                    *v += (255.0 - *v) * 0.55;
                }
            }
            let at = ((y * w + x) * 4) as usize;
            px[at..at + 4].copy_from_slice(&[c[2] as u8, c[1] as u8, c[0] as u8, 255]);
        }
    }
    draw_windows(&mut px, w, h, s);
    for p in px.as_chunks_mut::<4>().0 {
        p[3] = 255;
    }
    px
}

fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    COLORREF(r as u32 | (g as u32) << 8 | (b as u32) << 16)
}

fn draw_windows(px: &mut [u8], w: u32, h: u32, s: f32) {
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w as i32,
            biHeight: -(h as i32),
            biPlanes: 1,
            biBitCount: 32,
            ..Default::default()
        },
        ..Default::default()
    };
    // SAFETY: a memory DC with a top-down 32-bit section of `w` x `h`; `bits` is valid until the bitmap is deleted,
    // and every object made here is deleted before returning.
    unsafe {
        let dc = CreateCompatibleDC(None);
        let mut bits = std::ptr::null_mut();
        let bitmap = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0)
            .expect("dib section");
        std::ptr::copy_nonoverlapping(px.as_ptr(), bits.cast::<u8>(), px.len());
        let old = SelectObject(dc, bitmap.into());
        SetBkMode(dc, TRANSPARENT);
        let v = |x: f32| (x * s) as i32;
        let fill = |x: i32, y: i32, x2: i32, y2: i32, c: COLORREF| {
            let brush = CreateSolidBrush(c);
            FillRect(
                dc,
                &RECT {
                    left: x,
                    top: y,
                    right: x2,
                    bottom: y2,
                },
                brush,
            );
            let _ = DeleteObject(brush.into());
        };
        let font = |size: f32, weight: i32, face: &str| {
            CreateFontW(
                -v(size),
                0,
                0,
                0,
                weight,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                ANTIALIASED_QUALITY,
                0,
                &HSTRING::from(face),
            )
        };
        let text = |x: i32, y: i32, f: HFONT, c: COLORREF, line: &str| {
            let old = SelectObject(dc, f.into());
            SetTextColor(dc, c);
            let wide: Vec<u16> = line.encode_utf16().collect();
            let _ = TextOutW(dc, x, y, &wide);
            SelectObject(dc, old);
        };
        let title = font(28.0, 700, "Segoe UI");
        let body = font(15.0, 400, "Segoe UI");
        let mono = font(14.0, 400, "Consolas");

        // A white document that reaches under the middle of the sidebar and the right of the top bar.
        fill(v(170.0), v(330.0), v(760.0), v(640.0), rgb(250, 250, 248));
        fill(v(170.0), v(330.0), v(760.0), v(362.0), rgb(225, 228, 234));
        text(
            v(190.0),
            v(338.0),
            body,
            rgb(40, 40, 40),
            "notes.txt - Editor",
        );
        text(
            v(190.0),
            v(380.0),
            title,
            rgb(20, 20, 24),
            "Behind the sidebar",
        );
        for i in 0..9 {
            text(
                v(130.0),
                v(428.0 + 23.0 * i as f32),
                body,
                rgb(30, 30, 34),
                "Small dark text on a white window, to see what the glass does with it. 0123456789",
            );
        }
        // A white window behind the top bar's right half.
        fill(v(820.0), v(40.0), v(1300.0), v(260.0), rgb(255, 255, 255));
        for i in 0..8 {
            text(
                v(840.0),
                v(60.0 + 24.0 * i as f32),
                body,
                rgb(0, 80, 180),
                "A second window with blue links and straight edges.",
            );
        }
        // A dark terminal under the foot of the sidebar.
        fill(v(40.0), v(660.0), v(640.0), v(940.0), rgb(14, 16, 22));
        for i in 0..11 {
            let colour = [rgb(110, 230, 140), rgb(230, 230, 235), rgb(255, 180, 90)][i % 3];
            text(
                v(56.0),
                v(674.0 + 23.0 * i as f32),
                mono,
                colour,
                "$ cargo build --profile proof   Compiling glass-proof v0.0.0",
            );
        }
        // Big letters behind the top bar's left half.
        let big = font(64.0, 800, "Segoe UI");
        text(v(330.0), v(60.0), big, rgb(255, 255, 255), "WALLPAPER");
        for f in [title, body, mono, big] {
            let _ = DeleteObject(f.into());
        }
        let _ = GdiFlush();
        std::ptr::copy_nonoverlapping(bits.cast::<u8>(), px.as_mut_ptr(), px.len());
        SelectObject(dc, old);
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(dc);
    }
}
