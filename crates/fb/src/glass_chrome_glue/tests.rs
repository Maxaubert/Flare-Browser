//! The glass chrome inside the real window, headless (look step K3): pictures through a real Slint snapshot, and the
//! repaint counts. Set `FB_K3_SHOTS` to keep the pictures.
#![allow(clippy::chunks_exact_to_as_chunks)]

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use fb_theme::look::Appearance;
use slint::ComponentHandle;
use slint::platform::software_renderer::{
    MinimalSoftwareWindow, PremultipliedRgbaColor, RepaintBufferType,
};

use super::*;
use crate::glass_chrome::tests::wallpaper;
use crate::glass_ground::Place;

thread_local! {
    static WIN: RefCell<Option<Rc<MinimalSoftwareWindow>>> = const { RefCell::new(None) };
}

/// A platform whose window keeps the buffer between frames, so the renderer reports what it repainted.
struct Reuse;
impl slint::platform::Platform for Reuse {
    fn create_window_adapter(
        &self,
    ) -> Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError> {
        let w = MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer);
        WIN.with(|c| *c.borrow_mut() = Some(w.clone()));
        Ok(w)
    }
}

trait WindowRef {
    fn window_ref(&self) -> &slint::Window;
}
impl<C: ComponentHandle> WindowRef for C {
    fn window_ref(&self) -> &slint::Window {
        self.window()
    }
}

fn sleep_ms(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
    slint::platform::update_timers_and_animations();
}

/// What the tick does for the window: the key's pieces, the picture, the mode. Returns the lens times.
fn apply_glass(
    app: &crate::AppWindow,
    wall: Option<&Rgba>,
    win_at: (i32, i32),
) -> Vec<(Kind, f64, bool)> {
    let size = app.window().size();
    let scale = app.window().scale_factor();
    let slabs = slabs_of(app, size.width, size.height, scale);
    let place = Place {
        mon: (0, 0, 1920, 1080),
        win: (win_at.0, win_at.1, size.width, size.height),
    };
    let (g, _) = glass_ground::ground(wall, place, Colours::glass()).expect("a ground");
    let s = fb_theme::look::Palette::glass().side;
    let done = glass_chrome::compose(
        &g,
        &slabs,
        scale,
        [s[0], s[1], s[2], s[3]],
        &[],
        &mut cache().lock().unwrap(),
    );
    let buf =
        slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(&done.px, done.w, done.h);
    app.set_glass_picture(slint::Image::from_rgba8_premultiplied(buf));
    set_mode(app, 2);
    done.slabs
}

fn glass_window(w: u32, h: u32) -> crate::AppWindow {
    let l = Appearance::Glass.resolve(true);
    crate::look::apply_theme(&l.palette, l.dark, false);
    let app = crate::layout_test::window(1, w, h, false, 2, true);
    crate::look::join(&app, &app);
    app.set_url("https://example.com/notes".into());
    app.set_security(1);
    app.set_can_star(true);
    app
}

fn save_shot(name: &str, app: &impl WindowRef) -> Option<Rgba> {
    sleep_ms(200);
    let shot = app.window_ref().take_snapshot().expect("a snapshot");
    let img = Rgba {
        width: shot.width(),
        height: shot.height(),
        pixels: shot.as_bytes().to_vec(),
    };
    if let Ok(dir) = std::env::var("FB_K3_SHOTS") {
        let d = std::path::Path::new(&dir);
        let _ = std::fs::create_dir_all(d);
        std::fs::write(
            d.join(format!("{name}.png")),
            crate::png_image::encode_png(&img).expect("png"),
        )
        .expect("write");
    }
    Some(img)
}

/// The window's chrome, as people see it: 1280x800 and 900x600, three wallpapers (dark, bright, colourful), and the aurora.
#[test]
fn k3_window_pictures() {
    let _ = slint::platform::set_platform(Box::new(crate::layout_test::Headless));
    for (w, h) in [(1280u32, 800u32), (900, 600)] {
        for kind in 0..3 {
            let app = glass_window(w, h);
            let wall = wallpaper(kind, 1920, 1080);
            let ms = apply_glass(&app, Some(&wall), (300, 120));
            let img = save_shot(&format!("window-{w}x{h}-wall{kind}"), &app).unwrap();
            assert_eq!((img.width, img.height), (w, h));
            println!(
                "K3-WINDOW {w}x{h} wall{kind}: {:?}",
                ms.iter()
                    .map(|(k, ms, f)| format!("{k:?} {ms:.1}{}", if *f { " flat" } else { "" }))
                    .collect::<Vec<_>>()
            );
        }
        let app = glass_window(w, h);
        apply_glass(&app, None, (0, 0));
        save_shot(&format!("window-{w}x{h}-aurora"), &app);
    }
    // The same window with the picture not ready (mode 1): the flat tint of PR 80, unchanged.
    let app = glass_window(1280, 800);
    set_mode(&app, 1);
    save_shot("window-1280x800-flat", &app);
    crate::look::apply_theme(&Appearance::Dark.resolve(true).palette, true, false);
}

/// Idle repaints are zero in the glass theme, and a hover repaints only a small rectangle.
#[test]
fn idle_repaints_are_zero_and_a_hover_repaints_a_small_rect() {
    let _ = slint::platform::set_platform(Box::new(Reuse));
    let app = glass_window(1280, 800);
    let win = WIN
        .with(|c| c.borrow().clone())
        .expect("the window adapter");
    let wall = wallpaper(2, 1920, 1080);
    match std::env::var("FB_K3_MODE").as_deref() {
        Ok("dark") => {
            let l = Appearance::Dark.resolve(true);
            crate::look::apply_theme(&l.palette, l.dark, false);
        }
        Ok("flat") => set_mode(&app, 1),
        _ => {
            apply_glass(&app, Some(&wall), (300, 120));
        }
    }
    let (w, h) = (1280usize, 800usize);
    let mut buf = vec![PremultipliedRgbaColor::default(); w * h];
    // Draws if the window asks; the area of what it repainted (px), and the bounding box.
    let frame = |buf: &mut Vec<PremultipliedRgbaColor>| -> Option<(u64, u64)> {
        let mut out = None;
        win.draw_if_needed(|r| {
            let reg = r.render(buf, w);
            let area: u64 = reg
                .iter()
                .map(|(_, s)| u64::from(s.width) * u64::from(s.height))
                .sum();
            let b = reg.bounding_box_size();
            out = Some((area, u64::from(b.width) * u64::from(b.height)));
        });
        out
    };
    // Settle: the first frames and the entrance animations.
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_millis(700) {
        sleep_ms(16);
        let _ = frame(&mut buf);
    }
    // Idle for one second, with the tick's reads going on: nothing is drawn.
    let mut idle_draws = 0;
    let t1 = Instant::now();
    while t1.elapsed() < Duration::from_millis(1000) {
        sleep_ms(16);
        let _ = slabs_of(&app, w as u32, h as u32, 1.0);
        let _ = app.get_glass_boxes();
        if frame(&mut buf).is_some() {
            idle_draws += 1;
        }
    }
    println!("K3-IDLE repaints in 1 s idle: {idle_draws}");
    assert_eq!(idle_draws, 0, "an idle glass window repaints nothing");
    // Hover the Back button: a few small frames, nothing like the whole window.
    let back = app.get_glass_boxes();
    use slint::Model;
    let nav = back.row_data(2).expect("the nav slab");
    let pos = slint::LogicalPosition::new(nav.x + 16.0, nav.y + nav.h / 2.0);
    app.window()
        .dispatch_event(slint::platform::WindowEvent::PointerMoved { position: pos });
    let (mut max_area, mut frames) = (0u64, 0u32);
    let t2 = Instant::now();
    while t2.elapsed() < Duration::from_millis(400) {
        sleep_ms(16);
        if let Some((a, _)) = frame(&mut buf) {
            frames += 1;
            max_area = max_area.max(a);
        }
    }
    let whole = (w * h) as u64;
    println!(
        "K3-HOVER frames {frames}, largest repaint {max_area} px of {whole} ({:.2} %)",
        max_area as f64 * 100.0 / whole as f64
    );
    assert!(frames > 0, "the hover draws");
    assert!(
        max_area * 40 < whole,
        "a hover repaints a small rectangle, not the window ({max_area} px)"
    );
    // And once more idle after the pointer left.
    app.window()
        .dispatch_event(slint::platform::WindowEvent::PointerExited);
    let t3 = Instant::now();
    while t3.elapsed() < Duration::from_millis(400) {
        sleep_ms(16);
        let _ = frame(&mut buf);
    }
    let mut after = 0;
    let t4 = Instant::now();
    while t4.elapsed() < Duration::from_millis(500) {
        sleep_ms(16);
        if frame(&mut buf).is_some() {
            after += 1;
        }
    }
    assert_eq!(after, 0, "idle again after the pointer left");
    let _ = app.window().take_snapshot();
    let first = Instant::now();
    for _ in 0..3 {
        let _ = app.window().take_snapshot();
    }
    println!(
        "K3-FRAME full frame ({}): {:.1} ms (debug build)",
        std::env::var("FB_K3_MODE").unwrap_or_else(|_| "glass".into()),
        first.elapsed().as_secs_f64() * 1000.0 / 3.0
    );
    crate::look::apply_theme(&Appearance::Dark.resolve(true).palette, true, false);
}

/// The held controls (a toggle, a slider, a segmented control) with the real glass lens, and without it (the old ring).
/// Pictures with `FB_K3_SHOTS`.
#[test]
fn k3_held_controls() {
    let _ = slint::platform::set_platform(Box::new(crate::layout_test::Headless));
    let l = Appearance::Glass.resolve(true);
    crate::look::apply_theme(&l.palette, l.dark, false);
    let demo = crate::ControlsDemo::new().expect("demo window");
    demo.window().set_size(slint::PhysicalSize::new(520, 260));
    demo.show().expect("shown");
    crate::look::join(
        &demo,
        &crate::layout_test::window(1, 400, 300, false, 0, false),
    );
    let held = |name: &str, glass: bool, at: (f32, f32)| {
        if glass {
            set_mode(&demo, 2);
            set_sprites(&demo, Some(crate::glass_sprites::make(&l.palette, 1.0)));
        } else {
            set_mode(&demo, 0);
        }
        let pos = slint::LogicalPosition::new(at.0, at.1);
        demo.window()
            .dispatch_event(slint::platform::WindowEvent::PointerMoved { position: pos });
        demo.window()
            .dispatch_event(slint::platform::WindowEvent::PointerPressed {
                position: pos,
                button: slint::platform::PointerEventButton::Left,
            });
        sleep_ms(260);
        let img = save_shot(name, &demo).unwrap();
        demo.window()
            .dispatch_event(slint::platform::WindowEvent::PointerReleased {
                position: pos,
                button: slint::platform::PointerEventButton::Left,
            });
        sleep_ms(260);
        img
    };
    for (what, at) in [
        ("toggle", (250.0, 25.0)),
        ("slider", (338.0, 110.0)),
        ("segmented", (325.0, 162.0)),
    ] {
        let a = held(&format!("controls-{what}-ring"), false, at);
        let b = held(&format!("controls-{what}-glass"), true, at);
        assert_ne!(
            a.pixels, b.pixels,
            "{what}: the glass lens differs from the ring"
        );
    }
    crate::look::apply_theme(&Appearance::Dark.resolve(true).palette, true, false);
}

/// Look K4: the window in each glass style and at three strengths, over the colourful wallpaper. `FB_K3_SHOTS`.
#[test]
fn k4_style_and_strength_pictures() {
    use crate::glass_style::{self, GlassPrefs, Style};
    let _ = slint::platform::set_platform(Box::new(crate::layout_test::Headless));
    for style in Style::ALL {
        for strength in [50u32, 100, 130] {
            if strength != 100 && style != Style::Clear {
                continue;
            }
            glass_style::set(GlassPrefs { style, strength });
            let app = glass_window(1280, 800);
            let wall = wallpaper(2, 1920, 1080);
            let ms = apply_glass(&app, Some(&wall), (300, 120));
            let img = save_shot(&format!("k4-{}-{strength}", style.word()), &app).unwrap();
            assert_eq!((img.width, img.height), (1280, 800));
            println!(
                "K4-WINDOW {} {strength}%: {:?}",
                style.word(),
                ms.iter()
                    .map(|(k, ms, f)| format!("{k:?} {ms:.1}{}", if *f { " flat" } else { "" }))
                    .collect::<Vec<_>>()
            );
        }
    }
    glass_style::set(GlassPrefs::default());
    crate::look::apply_theme(&Appearance::Dark.resolve(true).palette, true, false);
}

/// Look K4: Settings > Look shows the Glass rows only under the glass theme, and the history page shows the bookmarks
/// at its top. `FB_K3_SHOTS`.
#[test]
fn k4_glass_settings_and_bookmarks_pictures() {
    use crate::glass_style::{self, GlassPrefs, Style};
    let _ = slint::platform::set_platform(Box::new(crate::layout_test::Headless));
    glass_style::set(GlassPrefs {
        style: Style::Frosted,
        strength: 80,
    });
    let app = glass_window(1280, 800);
    set_mode(&app, 1);
    app.set_glass_style(1);
    app.set_glass_strength(80.0);
    app.set_settings_open(true);
    save_shot("k4-settings-glass", &app);
    // The same page under another theme: no Glass rows.
    set_mode(&app, 0);
    save_shot("k4-settings-no-glass", &app);
    app.set_settings_open(false);
    // The history page with bookmarks on top.
    let item = |t: &str, folder: bool, inner: bool, open: bool| crate::BookmarkItem {
        title: t.into(),
        folder,
        open,
        inner,
        has_icon: false,
        icon: Default::default(),
        letter: t.chars().next().unwrap_or('?').to_string().into(),
        tint: slint::Color::from_rgb_u8(0x2f, 0x7b, 0xf5),
    };
    app.set_bookmarks(slint::ModelRc::new(slint::VecModel::from(vec![
        item("Reading list", true, false, true),
        item("Slint reference", false, true, false),
        item("Rust blog", false, true, false),
        item("Weather, Bergen", false, false, false),
    ])));
    app.set_history_loaded(true);
    app.set_history_open(true);
    save_shot("k4-history-bookmarks", &app);
    // A narrow window: nothing overlaps.
    let small = glass_window(900, 600);
    small.set_bookmarks(app.get_bookmarks());
    small.set_history_loaded(true);
    small.set_history_open(true);
    save_shot("k4-history-bookmarks-900", &small);
    glass_style::set(GlassPrefs::default());
    crate::look::apply_theme(&Appearance::Dark.resolve(true).palette, true, false);
}
