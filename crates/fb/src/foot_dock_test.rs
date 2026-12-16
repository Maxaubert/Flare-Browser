//! The foot's floating dock (pick 9.16D), drawn headless on a clock the test sets: the sizes against the pointer, the
//! fit in the sidebar and the rail, the ease in and out, clicks and tooltips. Set `FB_LOOK_SHOT_DIR` for pictures.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use fb_theme::look::Appearance;
use slint::platform::{PointerEventButton, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, Model};

thread_local!(static NOW: Cell<u64> = const { Cell::new(1000) });

struct Clocked;
impl slint::platform::Platform for Clocked {
    fn create_window_adapter(
        &self,
    ) -> Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError> {
        use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
        Ok(MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer))
    }

    fn duration_since_start(&self) -> Duration {
        Duration::from_millis(NOW.with(Cell::get))
    }
}

/// The part of the window in a picture: the sidebar's lower corner, a little past its edge.
const CROP: (usize, usize) = (260, 300);

struct Dock {
    app: crate::AppWindow,
    w: u32,
    h: u32,
}

/// One button: x, y and size.
type Button = (f32, f32, f32);

impl Dock {
    fn new(collapsed: bool, (w, h): (u32, u32)) -> Self {
        let _ = slint::platform::set_platform(Box::new(Clocked));
        let app = crate::AppWindow::new().expect("the window");
        app.set_window_look(1);
        app.set_collapsed(collapsed);
        app.set_rows(
            Rc::new(slint::VecModel::from(vec![crate::TabRow {
                id: "a".into(),
                title: "A tab".into(),
                active: true,
                ..Default::default()
            }]))
            .into(),
        );
        app.window().set_size(slint::PhysicalSize::new(w, h));
        app.show().expect("shown");
        let d = Dock { app, w, h };
        d.run(600);
        d
    }

    fn shot(&self) -> Vec<u8> {
        let shot = self.app.window().take_snapshot().expect("a snapshot");
        shot.as_bytes().to_vec()
    }

    fn run(&self, ms: u64) {
        let mut left = ms;
        loop {
            let step = left.min(16);
            NOW.with(|n| n.set(n.get() + step));
            slint::platform::update_timers_and_animations();
            let _ = self.shot();
            left -= step;
            if left == 0 {
                break;
            }
        }
    }

    fn buttons(&self) -> Vec<Button> {
        let m = self.app.get_dock_boxes();
        let v: Vec<f32> = (0..m.row_count()).filter_map(|i| m.row_data(i)).collect();
        v.chunks(3).map(|c| (c[0], c[1], c[2])).collect()
    }

    fn move_to(&self, x: f32, y: f32) {
        self.app.window().dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new(x, y),
        });
        slint::platform::update_timers_and_animations();
    }

    fn click(&self, x: f32, y: f32, button: PointerEventButton) {
        self.move_to(x, y);
        let position = LogicalPosition::new(x, y);
        let win = self.app.window();
        win.dispatch_event(WindowEvent::PointerPressed { position, button });
        win.dispatch_event(WindowEvent::PointerReleased { position, button });
        slint::platform::update_timers_and_animations();
    }

    fn crop(&self) -> Vec<u8> {
        let px = self.shot();
        let mut out = Vec::new();
        for y in self.h as usize - CROP.1..self.h as usize {
            let o = y * self.w as usize * 4;
            out.extend_from_slice(&px[o..o + CROP.0 * 4]);
        }
        out
    }
}

/// The pictures side by side, each pixel doubled.
fn save(name: &str, shots: &[Vec<u8>]) {
    let Ok(dir) = std::env::var("FB_LOOK_SHOT_DIR") else {
        return;
    };
    let gap = 6;
    let (w, h) = (shots.len() * (CROP.0 + gap) + gap, CROP.1 + 2 * gap);
    let mut out = [0x80u8, 0x80, 0x80, 255].repeat(w * h);
    for (n, s) in shots.iter().enumerate() {
        for y in 0..CROP.1 {
            let d = ((y + gap) * w + n * (CROP.0 + gap) + gap) * 4;
            out[d..d + CROP.0 * 4].copy_from_slice(&s[y * CROP.0 * 4..(y + 1) * CROP.0 * 4]);
        }
    }
    let mut big = Vec::with_capacity(out.len() * 4);
    for row in out.chunks(w * 4) {
        let line: Vec<u8> = row.chunks(4).flat_map(|p| [p, p].concat()).collect();
        big.extend_from_slice(&line);
        big.extend_from_slice(&line);
    }
    let file = std::fs::File::create(std::path::Path::new(&dir).join(format!("{name}.png")))
        .expect("png file");
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w as u32 * 2, h as u32 * 2);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()
        .expect("png header")
        .write_image_data(&big)
        .expect("png data");
}

fn centre(b: Button) -> (f32, f32) {
    (b.0 + b.2 / 2.0, b.1 + b.2 / 2.0)
}

/// Six buttons, none over another, all inside the sidebar (`side` wide) and the window.
fn inside(d: &Dock, side: f32, name: &str) {
    let b = d.buttons();
    assert_eq!(b.len(), 6);
    for (i, &(x, y, s)) in b.iter().enumerate() {
        assert!(x >= 0.0 && x + s <= side, "{name}: {i} across {b:?}");
        assert!(y >= 0.0 && y + s <= d.h as f32, "{name}: {i} down {b:?}");
    }
    for p in b.windows(2) {
        let apart = (p[1].0 - p[0].0 - p[0].2).max(p[1].1 - p[0].1 - p[0].2);
        assert!(apart >= 0.0, "{name}: {b:?}");
    }
}

#[test]
fn the_row_magnifies_toward_the_pointer_and_stays_in_the_sidebar() {
    let d = Dock::new(false, (900, 560));
    let rest = d.buttons();
    inside(&d, 224.0, "rest");
    assert!(rest.iter().all(|b| b.2 == 30.0), "{rest:?}");
    // The mockup's panel at rest: 30 px buttons, 4 px apart, centred.
    assert_eq!(rest[1].0 - rest[0].0, 34.0);
    assert!((rest[0].0 - (224.0 - rest[5].0 - rest[5].2)).abs() <= 1.0);
    let y = centre(rest[0]).1;
    let mut shots = vec![d.crop()];
    for (i, b) in rest.iter().enumerate() {
        d.move_to(centre(*b).0, y);
        d.run(300);
        let now = d.buttons();
        inside(&d, 224.0, &format!("on {i}"));
        let peak = (0..6)
            .max_by(|&a, &c| now[a].2.total_cmp(&now[c].2))
            .unwrap();
        assert_eq!(peak, i, "{now:?}");
        assert!(now[i].2 >= 40.0 && now[i].2 <= 44.0, "{now:?}");
        // The row's buttons stand on one line.
        assert!(
            now.iter()
                .all(|n| (n.1 + n.2 - rest[0].1 - 30.0).abs() <= 1.0),
            "{now:?}"
        );
        // Far from the pointer a button keeps its size (but for the little all give up to fit).
        let far = if i < 3 { 5 } else { 0 };
        assert!(now[far].2 >= 28.0 && now[far].2 <= 30.0, "{now:?}");
        shots.push(d.crop());
    }
    save("916d-row", &shots);
    // A sweep a pixel at a time: inside the sidebar all the way, and no size jumps.
    let mut last = d.buttons();
    for x in 2..222 {
        d.move_to(x as f32, y);
        d.run(16);
        inside(&d, 224.0, &format!("x {x}"));
        let now = d.buttons();
        if x > 2 {
            assert!(
                now.iter().zip(&last).all(|(a, b)| (a.2 - b.2).abs() <= 2.0),
                "x {x}: {last:?} {now:?}"
            );
        }
        last = now;
    }
    // A still pointer: nothing moves (no shaking).
    let a = d.buttons();
    d.run(200);
    assert_eq!(a, d.buttons());
}

#[test]
fn the_growth_eases_in_and_out() {
    let d = Dock::new(false, (900, 560));
    let rest = d.buttons();
    let (x, y) = centre(rest[2]);
    d.move_to(x, y);
    let mut grown = Vec::new();
    for _ in 0..12 {
        d.run(16);
        grown.push(d.buttons()[2].2);
    }
    assert!(grown[1] > 30.0 && grown[1] < grown[11], "{grown:?}");
    assert!(grown.windows(2).all(|w| w[1] >= w[0]), "{grown:?}");
    d.move_to(600.0, 100.0);
    let mut back = Vec::new();
    let mut shots = Vec::new();
    for _ in 0..12 {
        d.run(16);
        back.push(d.buttons()[2].2);
        shots.push(d.crop());
    }
    assert!(back[1] < grown[11] && back[1] > 30.0, "{back:?}");
    assert_eq!(d.buttons(), rest);
    save("916d-leave", &shots[..7]);
}

#[test]
fn the_rail_stacks_the_six_and_magnifies_them_downward() {
    let d = Dock::new(true, (900, 560));
    let rest = d.buttons();
    inside(&d, 48.0, "rail rest");
    assert_eq!(rest[1].1 - rest[0].1, 34.0);
    let mut shots = vec![d.crop()];
    for (i, b) in rest.iter().enumerate().rev() {
        let (x, y) = centre(*b);
        d.move_to(x, y);
        d.run(300);
        let now = d.buttons();
        inside(&d, 48.0, &format!("rail on {i}"));
        assert!(now[i].2 >= 40.0, "{i}: {now:?}");
        assert!(
            now.iter()
                .enumerate()
                .all(|(j, n)| j == i || n.2 < now[i].2),
            "{now:?}"
        );
        shots.push(d.crop());
    }
    save("916d-rail", &shots);
}

#[test]
fn a_click_runs_the_button_and_a_tooltip_names_it() {
    let d = Dock::new(false, (900, 560));
    let log = Rc::new(RefCell::new(Vec::<String>::new()));
    macro_rules! note {
        ($on:ident, $name:literal) => {{
            let log = log.clone();
            d.app.$on(move || log.borrow_mut().push($name.into()));
        }};
    }
    note!(on_settings_clicked, "settings");
    note!(on_foot_history, "history");
    note!(on_foot_downloads, "downloads");
    note!(on_shield_clicked, "shield");
    note!(on_terminal_clicked, "terminal");
    note!(on_toggle_sidebar, "collapse");
    let tips = Rc::new(RefCell::new(Vec::<String>::new()));
    let t = tips.clone();
    d.app
        .on_tip(move |s, _, _, _, _| t.borrow_mut().push(s.into()));
    let rest = d.buttons();
    let y = centre(rest[0]).1;
    for b in &rest {
        // The rest place of a button: it grows under the pointer and is still the one there.
        d.click(centre(*b).0, y, PointerEventButton::Left);
        d.run(32);
    }
    assert_eq!(
        *log.borrow(),
        [
            "settings",
            "history",
            "downloads",
            "shield",
            "terminal",
            "collapse"
        ]
    );
    let tips = tips.borrow();
    for want in [
        "Settings (Ctrl+,)",
        "Ad blocking",
        "Terminal (Ctrl+`)",
        "Collapse sidebar",
    ] {
        assert!(tips.iter().any(|t| t == want), "{want}: {tips:?}");
    }
}

#[test]
fn the_dock_draws_in_every_theme_with_its_states() {
    for (name, look) in [
        ("dark", Appearance::Dark),
        ("oled", Appearance::Oled),
        ("light", Appearance::Light),
        ("cream", Appearance::Cream),
        ("noctua", Appearance::Noctua),
        ("glass", Appearance::Glass),
    ] {
        let d = Dock::new(false, (900, 560));
        let l = look.resolve();
        crate::look::apply_theme(&l.palette, l.dark, false);
        crate::look::join(&d.app, &d.app);
        d.app.set_term_open(true);
        d.app.set_dl_active(1);
        d.app.set_dl_fraction(0.4);
        d.run(400);
        let mut shots = vec![d.crop()];
        let (x, y) = centre(d.buttons()[3]);
        d.move_to(x, y);
        d.run(300);
        shots.push(d.crop());
        d.app.set_dl_active(0);
        d.app.set_dl_done(true);
        d.app.set_shield_open(true);
        d.run(300);
        shots.push(d.crop());
        save(&format!("916d-{name}"), &shots);
    }
}

#[test]
fn the_dock_fits_the_smallest_window() {
    for collapsed in [false, true] {
        let d = Dock::new(collapsed, (560, 400));
        let side = if collapsed { 48.0 } else { 224.0 };
        inside(&d, side, "smallest");
        let last = d.buttons()[5];
        d.move_to(centre(last).0, centre(last).1);
        d.run(300);
        inside(&d, side, "smallest, hover");
        d.app.set_perm_chip("Camera on".into());
        d.app.set_perm_stop(true);
        d.run(100);
        inside(&d, side, "smallest, chip");
        // Grown, the dock stays under the chip.
        let top = d.buttons()[0].1;
        for i in 0..6 {
            let (x, y) = centre(d.buttons()[i]);
            d.move_to(x, y);
            d.run(300);
            let room = if collapsed { 6.0 } else { 14.0 };
            assert!(d.buttons()[0].1 >= top - room, "{:?}", d.buttons());
        }
        // The tab list keeps room above the foot.
        assert!(d.buttons()[0].1 > 100.0, "{:?}", d.buttons());
        save(
            if collapsed {
                "916d-small-rail"
            } else {
                "916d-small"
            },
            &[d.crop()],
        );
    }
}
