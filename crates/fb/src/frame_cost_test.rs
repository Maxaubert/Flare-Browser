//! What the main window repaints on a 4K screen at 225 %, headless. The software renderer paints on the UI thread,
//! so a change that repaints more than it shows is time the person waits. Times (not asserted, the PC decides them)
//! are printed by `cargo test --release -p fb --bin FlareBrowser frame_cost -- --nocapture`.

use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::{ComponentHandle, Model};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

thread_local! {
    static LAST: RefCell<Option<Rc<MinimalSoftwareWindow>>> = const { RefCell::new(None) };
}

struct Reused;
impl slint::platform::Platform for Reused {
    fn create_window_adapter(
        &self,
    ) -> Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError> {
        let w = MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer);
        LAST.with(|l| *l.borrow_mut() = Some(w.clone()));
        Ok(w)
    }
}

const W: u32 = 3840;
const H: u32 = 2160;

struct Screen {
    window: Rc<MinimalSoftwareWindow>,
    buffer: Vec<slint::Rgb8Pixel>,
}

impl Screen {
    /// Draws what is owed, as the event loop does: the share of the window repainted (0 when nothing was).
    fn draw(&mut self, name: &str) -> f64 {
        slint::platform::update_timers_and_animations();
        if self.window.has_active_animations() {
            self.window.request_redraw();
        }
        let (buffer, mut share) = (&mut self.buffer, 0.0);
        let start = Instant::now();
        self.window.draw_if_needed(|r| {
            let area: u64 = (r.render(buffer, W as usize).iter())
                .map(|(_, s)| u64::from(s.width) * u64::from(s.height))
                .sum();
            share = area as f64 / (f64::from(W) * f64::from(H));
        });
        if share > 0.0 && !name.is_empty() {
            let ms = start.elapsed().as_secs_f64() * 1000.0;
            println!("FRAME {name}: {:.2} % in {ms:.1} ms", share * 100.0);
        }
        share
    }

    /// Draws until every animation is over.
    fn settle(&mut self) {
        for _ in 0..300 {
            self.draw("");
            if !self.window.has_active_animations() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        self.draw("");
    }
}

#[test]
fn frame_cost() {
    let _ = slint::platform::set_platform(Box::new(Reused));
    let app = crate::layout_test::window(1, 1280, 800, false, 2, true);
    let window = LAST.with(|l| l.borrow().clone()).expect("a window");
    window.dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged { scale_factor: 2.25 });
    app.window().set_size(slint::PhysicalSize::new(W, H));
    crate::look::start(&app, &fb_theme::look::Appearance::Oled.resolve());
    let mut screen = Screen {
        window,
        buffer: vec![slint::Rgb8Pixel::default(); (W * H) as usize],
    };
    screen.settle();

    for _ in 0..3 {
        std::thread::sleep(Duration::from_millis(20));
        assert_eq!(screen.draw("idle"), 0.0, "an idle window repaints nothing");
    }
    assert!(
        !screen.window.has_active_animations(),
        "an idle window animates nothing"
    );

    let rows = app.get_rows();
    let title = |t: &str| {
        let mut r = rows.row_data(1).expect("a row");
        r.title = t.into();
        rows.set_row_data(1, r);
    };
    title("Another title");
    let share = screen.draw("a row's title");
    assert!(share > 0.0 && share < 0.02, "one row repaints: {share}");
    screen.settle();

    // The same values again, as a sync with no change sets them (the rows are compared before they are set).
    app.set_side_w_now(app.get_side_w_now());
    app.set_url(app.get_url());
    app.set_loading(false);
    assert_eq!(screen.draw("same values"), 0.0, "no change, no repaint");

    // A switch: the first frame, then only what still moves.
    for (i, active) in [(0, false), (1, true)] {
        let mut r = rows.row_data(i).expect("a row");
        r.active = active;
        rows.set_row_data(i, r);
    }
    screen.draw("tab switch, first frame");
    for _ in 0..5 {
        std::thread::sleep(Duration::from_millis(10));
        let share = screen.draw("tab switch, moving");
        assert!(share < 0.05, "the ring's motion stays small: {share}");
    }
    screen.settle();

    // The link popup's way in and out over the page's still.
    let mut still = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(
        u32::try_from(app.get_page_w()).unwrap(),
        u32::try_from(app.get_page_h()).unwrap(),
    );
    still
        .make_mut_slice()
        .fill(slint::Rgba8Pixel::new(90, 120, 160, 255));
    app.set_still(slint::Image::from_rgba8(still));
    app.set_has_still(true);
    app.set_show_still(true);
    let (w, h) = (app.get_page_w(), app.get_page_h());
    app.set_glance_card(crate::PaneBox {
        x: w / 10,
        y: h / 20,
        w: w * 8 / 10,
        h: h * 9 / 10,
    });
    app.set_glance_open(true);
    screen.draw("the still");
    app.set_glance_uncovered(true);
    let mut most = 0.0f64;
    for what in ["popup in", "popup out"] {
        app.set_glance_leaving(what == "popup out");
        app.set_glance_pictured(true);
        for _ in 0..8 {
            std::thread::sleep(Duration::from_millis(10));
            most = most.max(screen.draw(what));
        }
        screen.settle();
    }
    println!(
        "FRAME popup: at most {:.0} % of the window in one frame",
        most * 100.0
    );
}
