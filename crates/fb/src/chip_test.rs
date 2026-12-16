//! The front tab's chip (look pick 9.14D), drawn headless on a clock the test sets: it travels from the old row to
//! the new one in 450 ms on the mockup's curve, after a click or a key switch, a close and in the rail, and rides
//! the list's scroll. Set `FB_LOOK_SHOT_DIR` to keep a strip of frames.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use slint::{ComponentHandle, Model, VecModel};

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

const W: u32 = 1000;
const H: u32 = 620;
/// The part of the window kept in the strip.
const CROP: (usize, usize) = (224, 420);

fn row(n: usize, active: bool) -> crate::TabRow {
    crate::TabRow {
        id: format!("t{n}").into(),
        title: format!("Tab number {n}").into(),
        tint: slint::Color::from_rgb_u8(0x2f, 0x7b, 0xf5),
        active,
        ..Default::default()
    }
}

struct Sidebar {
    app: crate::AppWindow,
    rows: Rc<VecModel<crate::TabRow>>,
}

impl Sidebar {
    fn new(collapsed: bool, count: usize, front: usize) -> Self {
        let _ = slint::platform::set_platform(Box::new(Clocked));
        let app = crate::AppWindow::new().expect("the window");
        app.set_window_look(1);
        app.set_collapsed(collapsed);
        app.set_side_w_now(if collapsed { 48.0 } else { 224.0 });
        let rows = Rc::new(VecModel::from(
            (0..count).map(|n| row(n, n == front)).collect::<Vec<_>>(),
        ));
        app.set_rows(rows.clone().into());
        app.window().set_size(slint::PhysicalSize::new(W, H));
        app.show().expect("shown");
        let s = Sidebar { app, rows };
        s.run(600);
        s
    }

    fn shot(&self) -> Vec<u8> {
        let shot = self.app.window().take_snapshot().expect("a snapshot");
        shot.as_bytes().to_vec()
    }

    /// The clock goes on `ms` in 16 ms frames.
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

    /// The front tab changes to `to` in place, as a click or a key switch does.
    fn switch(&self, to: usize) {
        for i in 0..self.rows.row_count() {
            let mut r = self.rows.row_data(i).expect("row");
            if r.active != (i == to) {
                r.active = i == to;
                self.rows.set_row_data(i, r);
            }
        }
    }

    /// The chip's top: the first tall run of pixels in a clean column of the list that is not the sidebar's ground.
    fn chip_top(&self) -> Option<usize> {
        let px = self.shot();
        let x = if self.app.get_collapsed() { 13 } else { 9 };
        let at = |y: usize| {
            let o = (y * W as usize + x) * 4;
            [px[o], px[o + 1], px[o + 2]]
        };
        // The rail's foot is the dock's column (9.16D), taller than the row: look above it.
        let under = if self.app.get_collapsed() { 240 } else { 120 };
        let ground = at(H as usize - under);
        let mut run = 0;
        for y in 0..H as usize - under.max(100) {
            let p = at(y);
            if (0..3).any(|c| p[c].abs_diff(ground[c]) > 6) {
                run += 1;
                if run == 16 {
                    // Past the rounded corner's first rows.
                    return Some(y - 15);
                }
            } else {
                run = 0;
            }
        }
        None
    }

    fn crop(&self) -> Vec<u8> {
        let px = self.shot();
        let mut out = Vec::new();
        for y in 0..CROP.1 {
            let o = y * W as usize * 4;
            out.extend_from_slice(&px[o..o + CROP.0 * 4]);
        }
        out
    }

    /// The chip's top and a picture at each of `times` (ms after now).
    fn film(&self, times: &[u64]) -> (Vec<usize>, Vec<Vec<u8>>) {
        let (mut tops, mut shots) = (Vec::new(), Vec::new());
        // The change handlers run at the next turn of the loop, the travel starts there.
        slint::platform::update_timers_and_animations();
        let _ = self.shot();
        slint::platform::update_timers_and_animations();
        let mut at = 0;
        for &t in times {
            if t > at {
                self.run(t - at);
                at = t;
            }
            tops.push(self.chip_top().expect("a chip"));
            shots.push(self.crop());
        }
        (tops, shots)
    }
}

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
    let file = std::fs::File::create(std::path::Path::new(&dir).join(format!("{name}.png")))
        .expect("png file");
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w as u32, h as u32);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()
        .expect("png header")
        .write_image_data(&out)
        .expect("png data");
}

const TIMES: [u64; 7] = [0, 32, 64, 112, 192, 320, 480];

/// The travel from row `from` to row `to`: starts at the old row, passes between, ends on the new one.
fn travels(name: &str, tops: &[usize], shots: &[Vec<u8>], top0: usize, from: usize, to: usize) {
    save(name, shots);
    let (a, b) = (top0 + from * 32, top0 + to * 32);
    eprintln!("{name}: {tops:?} from {a} to {b}");
    assert!(tops[0].abs_diff(a) <= 1, "{name}: starts on the old row");
    assert!(
        tops[tops.len() - 1].abs_diff(b) <= 1,
        "{name}: ends on the new row"
    );
    assert!(
        tops.windows(2)
            .all(|w| if b > a { w[1] >= w[0] } else { w[1] <= w[0] }),
        "{name}: one way"
    );
    // The mockup's curve: under way at 64 ms, not there yet, and past the middle by 112 ms.
    let done = |i: usize| (tops[i] as f64 - a as f64) / (b as f64 - a as f64);
    assert!(done(2) > 0.3 && done(2) < 0.9, "{name}: {}", done(2));
    let want = crate::side_slide::ease(64.0 / 450.0);
    assert!(
        (done(2) - want).abs() < 0.12,
        "{name}: {} against {want}",
        done(2)
    );
}

#[test]
fn the_chip_travels_on_a_switch_a_close_and_in_the_rail() {
    for (rail, tag) in [(false, "wide"), (true, "rail")] {
        let s = Sidebar::new(rail, 8, 0);
        let top0 = s.chip_top().expect("a chip on the first row");
        s.switch(5);
        let (tops, shots) = s.film(&TIMES);
        travels(&format!("914d-{tag}-down"), &tops, &shots, top0, 0, 5);
        s.switch(1);
        let (tops, shots) = s.film(&TIMES);
        travels(&format!("914d-{tag}-up"), &tops, &shots, top0, 5, 1);
    }
}

#[test]
fn the_chip_holds_its_place_over_a_close_and_travels_after_the_last_one() {
    let s = Sidebar::new(false, 8, 3);
    let top0 = s.chip_top().expect("a chip") - 3 * 32;
    // The front tab closes, the next one takes its slot: the shape stays.
    s.rows.remove(3);
    s.switch(3);
    let (tops, _) = s.film(&TIMES);
    assert!(
        tops.iter().all(|t| t.abs_diff(top0 + 3 * 32) <= 1),
        "{tops:?}"
    );
    // The last tab in front closes: the shape travels up one row.
    s.switch(6);
    s.run(600);
    s.rows.remove(6);
    s.switch(5);
    let (tops, shots) = s.film(&TIMES);
    travels("914d-close-last", &tops, &shots, top0, 6, 5);
    // A tab closed above the front one: the shape goes with its row at once.
    s.rows.remove(0);
    let (tops, _) = s.film(&[0, 32, 480]);
    assert!(
        tops.iter().all(|t| t.abs_diff(top0 + 4 * 32) <= 1),
        "{tops:?}"
    );
}

#[test]
fn a_tab_opened_elsewhere_does_not_cut_the_travel_short() {
    let s = Sidebar::new(false, 8, 0);
    let top0 = s.chip_top().expect("a chip");
    s.switch(5);
    let (first, _) = s.film(&[0, 64]);
    s.rows.push(row(20, false));
    let (then, _) = s.film(&[0, 500]);
    assert!(
        then[0] >= first[1] && then[0] < top0 + 5 * 32 - 2,
        "{first:?} {then:?}"
    );
    assert!(then[1].abs_diff(top0 + 5 * 32) <= 1, "{then:?}");
}

#[test]
fn the_chip_rides_the_scroll_and_reduced_motion_jumps() {
    let s = Sidebar::new(false, 30, 4);
    let top = s.chip_top().expect("a chip");
    s.app
        .window()
        .dispatch_event(slint::platform::WindowEvent::PointerScrolled {
            position: slint::LogicalPosition::new(120.0, 300.0),
            delta_x: 0.0,
            delta_y: -64.0,
        });
    s.run(600);
    let after = s.chip_top().expect("a chip");
    assert!(
        top > after && (top - after).abs_diff(64) <= 2,
        "{top} {after}"
    );
    s.app.global::<crate::Motion>().set_reduce(true);
    s.switch(8);
    let (tops, _) = s.film(&[0, 480]);
    assert_eq!(tops[0], tops[1], "no travel: {tops:?}");
    assert!(tops[0].abs_diff(after + 4 * 32) <= 1, "{tops:?} {after}");
}
