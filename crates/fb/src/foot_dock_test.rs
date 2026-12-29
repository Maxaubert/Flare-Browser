//! The foot's floating dock (pick 9.16D), drawn headless on a clock the test sets: the sizes against the pointer, the
//! fit in the sidebar and the rail, the ease in and out, clicks and tooltips, and (2026-12-17) the opaque rainbow
//! tiles for a list of any length. Set `FB_LOOK_SHOT_DIR` for pictures.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use crate::foot_dock::{self, DockList, Item};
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
    /// The default dock: seven tiles, a little under 30 px at rest (they share the sidebar's 224 px).
    fn new(collapsed: bool, size: (u32, u32)) -> Self {
        Self::with(&DockList::default(), collapsed, size)
    }

    fn with(list: &DockList, collapsed: bool, (w, h): (u32, u32)) -> Self {
        let _ = slint::platform::set_platform(Box::new(Clocked));
        let app = crate::AppWindow::new().expect("the window");
        app.set_window_look(1);
        app.set_collapsed(collapsed);
        app.set_dock_tiles(slint::ModelRc::new(slint::VecModel::from(
            foot_dock::slint_tiles(list),
        )));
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
        // Seven slots: a slot past the count is 0 wide.
        v.chunks(3)
            .filter(|c| c[2] > 0.0)
            .map(|c| (c[0], c[1], c[2]))
            .collect()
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
        self.corner(CROP)
    }

    /// The window's lower left corner, `(w, h)` device pixels.
    fn corner(&self, (w, h): (usize, usize)) -> Vec<u8> {
        let px = self.shot();
        let mut out = Vec::new();
        for y in self.h as usize - h..self.h as usize {
            let o = y * self.w as usize * 4;
            out.extend_from_slice(&px[o..o + w * 4]);
        }
        out
    }
}

/// The pictures side by side, each pixel doubled.
fn save(name: &str, shots: &[Vec<u8>]) {
    save_sized(name, shots, CROP);
}

fn save_sized(name: &str, shots: &[Vec<u8>], size: (usize, usize)) {
    let Ok(dir) = std::env::var("FB_LOOK_SHOT_DIR") else {
        return;
    };
    let gap = 6;
    let (w, h) = (shots.len() * (size.0 + gap) + gap, size.1 + 2 * gap);
    let mut out = [0x80u8, 0x80, 0x80, 255].repeat(w * h);
    for (n, s) in shots.iter().enumerate() {
        for y in 0..size.1 {
            let d = ((y + gap) * w + n * (size.0 + gap) + gap) * 4;
            out[d..d + size.0 * 4].copy_from_slice(&s[y * size.0 * 4..(y + 1) * size.0 * 4]);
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

/// Seven buttons, none over another, all inside the sidebar (`side` wide) and the window.
fn inside(d: &Dock, side: f32, name: &str) {
    inside_n(d, side, name, 7);
}

fn inside_n(d: &Dock, side: f32, name: &str, n: usize) {
    let b = d.buttons();
    assert_eq!(b.len(), n, "{name}: {b:?}");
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
    assert!(rest.iter().all(|b| b.2 >= 28.5 && b.2 <= 30.0), "{rest:?}");
    // The panel at rest: the buttons evenly spaced, centred.
    assert!((rest[1].0 - rest[0].0 - 31.0).abs() <= 1.0, "{rest:?}");
    assert!((rest[0].0 - (224.0 - rest[6].0 - rest[6].2)).abs() <= 1.0);
    let y = centre(rest[0]).1;
    let mut shots = vec![d.crop()];
    for (i, b) in rest.iter().enumerate() {
        d.move_to(centre(*b).0, y);
        d.run(300);
        let now = d.buttons();
        inside(&d, 224.0, &format!("on {i}"));
        let peak = (0..7)
            .max_by(|&a, &c| now[a].2.total_cmp(&now[c].2))
            .unwrap();
        assert_eq!(peak, i, "{now:?}");
        assert!(now[i].2 >= 36.0 && now[i].2 <= 44.0, "{now:?}");
        // The row's buttons stand on one line.
        assert!(
            now.iter()
                .all(|n| (n.1 + n.2 - rest[0].1 - rest[0].2).abs() <= 1.0),
            "{now:?}"
        );
        // Far from the pointer a button keeps its size (but for the little all give up to fit).
        let far = if i < 3 { 6 } else { 0 };
        assert!(now[far].2 >= 25.0 && now[far].2 <= 30.0, "{now:?}");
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

/// How often a path turns back, in steps of `unit`.
fn turns(path: &[f32], unit: f32) -> usize {
    let steps: Vec<f32> = (path.windows(2))
        .map(|p| ((p[1] - p[0]) / unit).round())
        .filter(|s| *s != 0.0)
        .collect();
    (steps.windows(2)).filter(|s| s[0] * s[1] < 0.0).count()
}

/// A slow pointer along the dock: every tile glides, none shakes (Max, 2026-12-29: "it jitters and vibrates a bit
/// especially when hovering over it slowly"). A tile's edges were worked out from its neighbours' rounded sizes, so each
/// one that rounded up or down pushed all the others to and fro.
#[test]
fn a_slow_pointer_does_not_shake_the_tiles() {
    let mut shaken: Vec<String> = Vec::new();
    for (rail, scale) in [
        (false, 1.0_f32),
        (false, 1.5),
        (false, 2.25),
        (true, 1.0),
        (true, 2.25),
    ] {
        let size = ((900.0 * scale) as u32, (560.0 * scale) as u32);
        let d = Dock::new(rail, (900, 560));
        d.app
            .window()
            .dispatch_event(WindowEvent::ScaleFactorChanged {
                scale_factor: scale,
            });
        d.app
            .window()
            .set_size(slint::PhysicalSize::new(size.0, size.1));
        d.run(100);
        let rest = d.buttons();
        let (first, last) = (centre(rest[0]), centre(rest[6]));
        let at = |f: f32| {
            (
                first.0 + (last.0 - first.0) * f,
                first.1 + (last.1 - first.1) * f,
            )
        };
        d.move_to(at(0.0).0, at(0.0).1);
        d.run(400);
        // One device pixel at a time.
        let n = ((last.0 - first.0 + last.1 - first.1).abs() * scale) as usize;
        let mut lefts = vec![Vec::new(); 7];
        let mut rights = vec![Vec::new(); 7];
        for k in 0..=n {
            let p = at(k as f32 / n as f32);
            d.move_to(p.0, p.1);
            for (i, b) in d.buttons().iter().enumerate() {
                let start = if rail { b.1 } else { b.0 };
                lefts[i].push(start);
                rights[i].push(start + b.2);
            }
        }
        for i in 0..7 {
            let (l, r) = (
                turns(&lefts[i], 1.0 / scale),
                turns(&rights[i], 1.0 / scale),
            );
            // Away from the pointer as it comes, and back as it goes: a few turns are the motion itself.
            if l > 4 || r > 4 {
                shaken.push(format!("rail {rail} at {scale}: tile {i}: {l} and {r}"));
            }
        }
    }
    assert!(shaken.is_empty(), "turned back too often: {shaken:#?}");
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
fn the_rail_stacks_the_seven_and_magnifies_them_downward() {
    let d = Dock::new(true, (900, 560));
    let rest = d.buttons();
    inside(&d, 48.0, "rail rest");
    assert!((rest[1].1 - rest[0].1 - 31.0).abs() <= 1.0, "{rest:?}");
    let mut shots = vec![d.crop()];
    for (i, b) in rest.iter().enumerate().rev() {
        let (x, y) = centre(*b);
        d.move_to(x, y);
        d.run(300);
        let now = d.buttons();
        inside(&d, 48.0, &format!("rail on {i}"));
        assert!(now[i].2 >= 36.0, "{i}: {now:?}");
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
    let d = Dock::with(&DockList::default(), false, (900, 560));
    let log = Rc::new(RefCell::new(Vec::<String>::new()));
    macro_rules! note {
        ($on:ident, $name:literal) => {{
            let log = log.clone();
            d.app.$on(move || log.borrow_mut().push($name.into()));
        }};
    }
    note!(on_settings_clicked, "settings");
    note!(on_foot_history, "history");
    note!(on_foot_bookmarks, "bookmarks");
    note!(on_foot_downloads, "downloads");
    note!(on_shield_clicked, "shield");
    note!(on_terminal_clicked, "terminal");
    note!(on_extensions_clicked, "extensions");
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
            "bookmarks",
            "downloads",
            "shield",
            "terminal",
            "extensions"
        ]
    );
    let tips = tips.borrow();
    // Each tile's tooltip is its tool's short name, and nothing else.
    let want: Vec<&str> = DockList::default()
        .items()
        .iter()
        .map(|i| i.name())
        .collect();
    let mut said: Vec<String> = tips.iter().filter(|t| !t.is_empty()).cloned().collect();
    said.dedup();
    assert_eq!(said, want);
}

#[test]
fn the_dock_draws_in_every_theme_with_its_states() {
    for (name, look) in [
        ("dark", Appearance::Dark),
        ("oled", Appearance::Oled),
        ("light", Appearance::Light),
        ("cream", Appearance::Cream),
        ("noctua", Appearance::Noctua),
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
        let last = d.buttons()[6];
        d.move_to(centre(last).0, centre(last).1);
        d.run(300);
        inside(&d, side, "smallest, hover");
        // Grown, the dock stays where it stood.
        let top = d.buttons()[0].1;
        for i in 0..7 {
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

/// The dock's tooltip goes through the window's placing rule: above the row, beside the rail.
#[test]
fn a_tooltip_sits_above_the_row_and_beside_the_rail() {
    for (collapsed, side, want) in [
        (false, 224.0, crate::tip_look::Edge::Bottom),
        (true, 48.0, crate::tip_look::Edge::Left),
    ] {
        let d = Dock::new(collapsed, (900, 560));
        let boxes = Rc::new(RefCell::new(Vec::new()));
        let b = boxes.clone();
        d.app.on_tip(move |s, x, y, w, h| {
            if !s.is_empty() {
                b.borrow_mut().push((x, y, w, h));
            }
        });
        // Across the dock a few pixels at a time, so a button is met grown from its neighbour.
        let rest = d.buttons();
        for i in 0..24 {
            let t = i as f32 / 23.0;
            let (a, z) = (centre(rest[0]), centre(rest[6]));
            d.move_to(a.0 + (z.0 - a.0) * t, a.1 + (z.1 - a.1) * t);
            d.run(48);
        }
        let boxes = boxes.borrow();
        assert!(boxes.len() >= 6, "{boxes:?}");
        for &b in boxes.iter() {
            let (_, _, edge) = crate::tip_place(b, (150.0, 24.0), (900.0, 560.0), (side, 36.0));
            assert_eq!(edge, want, "{b:?}");
        }
    }
}

/// The dock at this PC's 225 percent scale (pictures for the eyes: icons, rings and hairlines).
#[test]
fn the_dock_draws_at_225_percent() {
    let d = Dock::new(false, (2025, 1260));
    d.app
        .window()
        .dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: 2.25 });
    // The same device pixels at the new scale: 900 x 560 logical.
    d.app.window().set_size(slint::PhysicalSize::new(d.w, d.h));
    d.app.set_dl_active(1);
    d.app.set_dl_fraction(0.4);
    d.run(400);
    inside(
        &Dock {
            w: 900,
            h: 560,
            app: d.app.clone_strong(),
        },
        224.0,
        "225",
    );
    let size = (540, 160);
    let mut shots = vec![d.corner(size)];
    let (x, y) = centre(d.buttons()[2]);
    d.move_to(x, y);
    d.run(300);
    shots.push(d.corner(size));
    save_sized("916d-225", &shots, size);
}

/// The tile's pixel in the picture, a little in from its lower left corner (clear of the glyph and the ring).
fn corner_pixel(d: &Dock, shot: &[u8], b: Button) -> [u8; 3] {
    let (x, y) = ((b.0 + 4.0) as usize, (b.1 + b.2 - 4.0) as usize);
    let o = (y * d.w as usize + x) * 4;
    [shot[o], shot[o + 1], shot[o + 2]]
}

fn list_of(items: &[Item]) -> DockList {
    DockList::new(items)
}

fn three() -> DockList {
    list_of(&[Item::Settings, Item::Shield, Item::Terminal])
}

fn full() -> DockList {
    list_of(&Item::ALL)
}

/// Three items (and the "+" tile) and all seven: the row and the rail keep inside their room, each tile grows toward
/// the pointer and the others give way. With room (three items) the peak is the mockup's 44 px.
#[test]
fn three_and_seven_tiles_fit_and_magnify_in_the_row_and_the_rail() {
    // Five tools and the "+" tile: the six-tile row the dock shipped with keeps its size.
    let five = list_of(&Item::ALL[..5]);
    for (name, list, tiles, peak_min) in [
        ("3", three(), 4, 42.0),
        ("6", five, 6, 40.0),
        ("7", full(), 7, 36.0),
    ] {
        for collapsed in [false, true] {
            let d = Dock::with(&list, collapsed, (900, 560));
            let side = if collapsed { 48.0 } else { 224.0 };
            let rest = d.buttons();
            let what = format!("{name} tiles, collapsed {collapsed}");
            inside_n(&d, side, &what, tiles);
            let mut shots = vec![d.crop()];
            // The rail grows upward from its foot: its tiles are met from the last one up.
            let order: Vec<usize> = if collapsed {
                (0..tiles).rev().collect()
            } else {
                (0..tiles).collect()
            };
            for i in order {
                let (x, y) = centre(rest[i]);
                d.move_to(x, y);
                d.run(300);
                let now = d.buttons();
                inside_n(&d, side, &format!("{what}, on {i}"), tiles);
                // The largest tile is the one at the pointer (in the crowded rail, the pointer may end on its neighbour).
                let peak = (0..tiles)
                    .max_by(|&a, &c| now[a].2.total_cmp(&now[c].2))
                    .unwrap();
                assert_eq!(peak, i, "{what}, on {i}: {now:?}");
                assert!(
                    now[peak].2 >= peak_min && now[peak].2 <= 44.0,
                    "{what}, on {i}: {now:?}"
                );
                if i % 3 == 0 {
                    shots.push(d.crop());
                }
            }
            save(
                &format!("916d-{name}-{}", if collapsed { "rail" } else { "row" }),
                &shots,
            );
        }
    }
}

/// The tiles are opaque and coloured by their place in the rainbow: the pixel of each tile is the colour Rust chose
/// (so nothing of the panel shows through), in every theme, and a tool added or removed shifts every colour.
#[test]
fn the_tiles_are_opaque_and_follow_the_rainbow_by_place() {
    for (name, look) in [
        ("dark", Appearance::Dark),
        ("oled", Appearance::Oled),
        ("light", Appearance::Light),
        ("cream", Appearance::Cream),
        ("noctua", Appearance::Noctua),
    ] {
        for (count, list) in [("3", three()), ("7", full())] {
            let d = Dock::with(&list, false, (900, 560));
            let l = look.resolve();
            crate::look::apply_theme(&l.palette, l.dark, false);
            crate::look::join(&d.app, &d.app);
            d.run(400);
            let want = foot_dock::tiles(&list);
            let shot = d.shot();
            let boxes = d.buttons();
            assert_eq!(boxes.len(), want.len(), "{name} {count}");
            for (b, w) in boxes.iter().zip(&want) {
                assert_eq!(corner_pixel(&d, &shot, *b), w.rgb, "{name} {count}: {w:?}");
            }
            // A tile is added in the middle of the list: the places after it take new colours, the first stays.
            let mut more = list.clone();
            let gone = more.addable().first().copied();
            if let Some(i) = gone {
                more.add(i);
                d.app
                    .set_dock_tiles(slint::ModelRc::new(slint::VecModel::from(
                        foot_dock::slint_tiles(&more),
                    )));
                d.run(300);
                let shot = d.shot();
                let want = foot_dock::tiles(&more);
                let boxes = d.buttons();
                assert_eq!(boxes.len(), want.len(), "{name} {count}, added");
                for (b, w) in boxes.iter().zip(&want) {
                    assert_eq!(
                        corner_pixel(&d, &shot, *b),
                        w.rgb,
                        "{name} {count}, added: {w:?}"
                    );
                }
                assert_eq!(want[0].rgb, foot_dock::rainbow(more.items().len())[0]);
            }
            if name == "dark" {
                save(&format!("916d-rainbow-{count}"), &[d.crop()]);
            }
        }
    }
}

/// A right click on a tile asks for its menu (its number and box), and a click on the "+" tile asks for the Add
/// menu; a click on a tool still runs it.
#[test]
fn a_right_click_asks_for_the_tile_s_menu_and_the_plus_tile_for_the_add_menu() {
    let d = Dock::with(&three(), false, (900, 560));
    let asked = Rc::new(RefCell::new(Vec::<(i32, f32)>::new()));
    let a = asked.clone();
    d.app
        .on_dock_menu(move |k, _x, _y, w, _h| a.borrow_mut().push((k, w)));
    let rest = d.buttons();
    assert_eq!(rest.len(), 4);
    let y = centre(rest[0]).1;
    // Tile 1 (Ad blocking, kind 3), by a right click.
    d.click(centre(rest[1]).0, y, PointerEventButton::Right);
    d.run(32);
    // The "+" tile, by a left click.
    d.click(centre(rest[3]).0, y, PointerEventButton::Left);
    d.run(32);
    let got = asked.borrow();
    assert_eq!(got.len(), 2, "{got:?}");
    assert_eq!(got[0].0, Item::Shield.kind());
    assert_eq!(got[1].0, -1);
    assert!(got[0].1 >= 28.0, "{got:?}");
}

/// With no item left the dock is its "+" tile alone, and it still draws and takes a click.
#[test]
fn an_empty_list_shows_only_the_plus_tile() {
    let d = Dock::with(&list_of(&[]), false, (900, 560));
    let b = d.buttons();
    assert_eq!(b.len(), 1, "{b:?}");
    let asked = Rc::new(Cell::new(0));
    let a = asked.clone();
    d.app.on_dock_menu(move |k, _x, _y, _w, _h| {
        assert_eq!(k, -1);
        a.set(a.get() + 1);
    });
    let (x, y) = centre(b[0]);
    d.click(x, y, PointerEventButton::Left);
    assert_eq!(asked.get(), 1);
    save("916d-empty", &[d.crop()]);
}

/// A tile is picked up by a press that moves: the others slide aside with the colours staying by place, a release
/// reports the new place, and Escape, a release far off the dock or a move within the slop change nothing. A plain
/// click still runs the tool.
#[test]
fn a_tile_is_dragged_to_a_new_place_in_the_row_and_the_rail() {
    for collapsed in [false, true] {
        let d = Dock::new(collapsed, (900, 560));
        let moved = Rc::new(RefCell::new(Vec::<(i32, i32)>::new()));
        let m = moved.clone();
        d.app
            .on_dock_reorder(move |k, to| m.borrow_mut().push((k, to)));
        let clicks = Rc::new(RefCell::new(0));
        let c = clicks.clone();
        d.app.on_settings_clicked(move || *c.borrow_mut() += 1);
        let rest = d.buttons();
        let (a, b) = (centre(rest[0]), centre(rest[2]));
        let step = |x: f32, y: f32| {
            d.move_to(x, y);
            d.run(32);
        };
        let press = |(x, y): (f32, f32)| {
            step(x, y);
            d.app.window().dispatch_event(WindowEvent::PointerPressed {
                position: LogicalPosition::new(x, y),
                button: PointerEventButton::Left,
            });
            d.run(32);
        };
        let release = |(x, y): (f32, f32)| {
            d.app.window().dispatch_event(WindowEvent::PointerReleased {
                position: LogicalPosition::new(x, y),
                button: PointerEventButton::Left,
            });
            d.run(300);
        };
        // Within the slop: still a click.
        press(a);
        step(a.0 + 2.0, a.1);
        assert!(!d.app.get_dock_lifted());
        release((a.0 + 2.0, a.1));
        assert_eq!((*clicks.borrow(), moved.borrow().len()), (1, 0));
        // Past it: lifted, the two passed tiles slide back a place, and the release reports the place.
        press(a);
        step((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
        step(b.0, b.1);
        d.run(300);
        assert!(d.app.get_dock_lifted(), "collapsed {collapsed}");
        let now = d.buttons();
        let along = |p: (f32, f32)| if collapsed { p.1 } else { p.0 };
        for i in [1, 2] {
            assert!(
                (along(centre(now[i])) - along(centre(rest[i - 1]))).abs() < 1.0,
                "tile {i} slid aside: {now:?} {rest:?}"
            );
        }
        save(
            &format!("916d-drag-{}", if collapsed { "rail" } else { "row" }),
            &[d.crop()],
        );
        release(b);
        assert!(!d.app.get_dock_lifted());
        assert_eq!(*moved.borrow(), [(Item::Settings.kind(), 2)]);
        assert_eq!(*clicks.borrow(), 1, "a drag is no click");
        moved.borrow_mut().clear();
        // Far off the dock: nothing moves.
        let off = if collapsed {
            (b.0 + 200.0, b.1)
        } else {
            (b.0, b.1 - 200.0)
        };
        press(a);
        step(b.0, b.1);
        step(off.0, off.1);
        release(off);
        assert!(moved.borrow().is_empty(), "collapsed {collapsed}");
        // Escape puts it back, and the release after it does nothing.
        press(a);
        step(b.0, b.1);
        assert!(d.app.get_dock_lifted());
        d.app.invoke_cancel_dock_drag();
        d.run(32);
        assert!(!d.app.get_dock_lifted());
        release(b);
        assert!(moved.borrow().is_empty());
        assert_eq!(*clicks.borrow(), 1);
    }
}

/// Max, 2026-12-18: every theme's styles on the real dock, row and rail: each draws differently from the other four.
#[test]
fn every_dock_style_draws_on_the_real_dock() {
    for a in Appearance::ALL {
        for collapsed in [false, true] {
            let d = Dock::new(collapsed, (900, 600));
            let l = a.resolve();
            crate::look::join(&d.app, &d.app);
            crate::look::apply_theme(&l.palette, l.dark, false);
            let mut shots: Vec<Vec<u8>> = Vec::new();
            for style in 1..=crate::dock_style::COUNT {
                d.app
                    .set_dock_tiles(slint::ModelRc::new(slint::VecModel::from(
                        crate::dock_style::slint_tiles(
                            &DockList::default(),
                            a,
                            style,
                            [0xf2, 0x7a, 0x1a],
                        ),
                    )));
                d.run(300);
                let s = d.crop();
                assert!(!shots.contains(&s), "{a:?}-{style} rail {collapsed}");
                shots.push(s);
            }
            let rail = if collapsed { "rail" } else { "row" };
            save(&format!("dock-styles-{}-{rail}", a.word()), &shots);
        }
    }
}

/// The bookmarks page in the window: a click on a row asks for that bookmark, and Escape closes the page.
#[test]
fn the_bookmarks_page_draws_its_rows_and_takes_a_click_and_escape() {
    let d = Dock::new(false, (900, 560));
    let row = |title: &str| crate::BookmarkItem {
        title: title.into(),
        letter: "A".into(),
        ..Default::default()
    };
    d.app
        .set_bookmarks(slint::ModelRc::new(slint::VecModel::from(vec![
            row("First page"),
            row("Second page"),
        ])));
    d.app.set_bookmarks_open(true);
    let clicked = Rc::new(RefCell::new(Vec::<i32>::new()));
    let c = clicked.clone();
    d.app.on_bookmark_clicked(move |i| c.borrow_mut().push(i));
    let closed = Rc::new(Cell::new(0));
    let n = closed.clone();
    d.app.on_bookmarks_close(move || n.set(n.get() + 1));
    d.run(400);
    save_sized("bookmarks-page", &[d.corner((900, 560))], (900, 560));
    // Down the middle of the page: the rows answer in their order.
    for y in (60..500).step_by(8) {
        d.click(560.0, y as f32, PointerEventButton::Left);
        d.run(16);
    }
    let mut got = clicked.borrow().clone();
    got.dedup();
    assert_eq!(got, [0, 1]);
    d.app.invoke_focus_bookmarks();
    let text: slint::SharedString = slint::platform::Key::Escape.into();
    d.app
        .window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    d.app
        .window()
        .dispatch_event(WindowEvent::KeyReleased { text });
    d.run(32);
    assert_eq!(closed.get(), 1);
}
