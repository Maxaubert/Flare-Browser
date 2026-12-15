//! What a theme change costs, headless (look plan H2): how many palettes the windows are given during the
//! cross-fade, how long one full repaint of the main window takes, and the wall time of the fade. Run with
//! `cargo nextest run -p fb theme_change_cost --no-capture` to read the numbers.

#[cfg(test)]
mod tests {
    use fb_theme::look::Appearance;
    use slint::ComponentHandle;
    use std::time::{Duration, Instant};

    struct Headless;
    impl slint::platform::Platform for Headless {
        fn create_window_adapter(
            &self,
        ) -> Result<std::rc::Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError> {
            use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
            Ok(MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer))
        }
    }

    fn frame_ms(app: &crate::AppWindow) -> f64 {
        let _ = app.window().take_snapshot();
        let t = Instant::now();
        for _ in 0..5 {
            let _ = app.window().take_snapshot().expect("a snapshot");
        }
        t.elapsed().as_secs_f64() * 1000.0 / 5.0
    }

    #[test]
    fn theme_change_cost() {
        let _ = slint::platform::set_platform(Box::new(Headless));
        let app = crate::AppWindow::new().expect("the window");
        app.window().set_size(slint::PhysicalSize::new(1280, 800));
        app.show().expect("shown");
        crate::look::start(&app, &Appearance::Dark.resolve(true));
        let frame = frame_ms(&app);
        // Setting every token on the window, no repaint.
        let light = Appearance::Light.resolve(false);
        let t = Instant::now();
        for _ in 0..50 {
            crate::look::set_all(&app, &light.palette);
            crate::look::set_all(&app, &Appearance::Dark.resolve(true).palette);
        }
        let set_ms = t.elapsed().as_secs_f64() * 1000.0 / 100.0;
        crate::look::apply_theme(&Appearance::Dark.resolve(true).palette, true, false);

        let n0 = crate::look::pushes();
        let t0 = Instant::now();
        crate::look::apply_theme(&light.palette, false, true);
        let (mut seen, mut painted) = (n0, 0u32);
        let mut painted_ms = 0.0;
        while t0.elapsed() < Duration::from_millis(700) {
            slint::platform::update_timers_and_animations();
            let n = crate::look::pushes();
            if n != seen {
                seen = n;
                // The shell draws a frame for each step.
                let f = Instant::now();
                let _ = app.window().take_snapshot();
                painted_ms += f.elapsed().as_secs_f64() * 1000.0;
                painted += 1;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        println!(
            "THEME-COST full frame {frame:.1} ms; set_all {set_ms:.3} ms; fade with painting: {} palettes pushed, {painted} frames painted in {painted_ms:.0} ms of painting",
            seen - n0
        );
        assert!(seen > n0);

        // The fade with no painting in the way (a fast machine): how many palettes the timer pushes, and whether
        // it stops by itself (no timer left running when the change is done).
        crate::look::apply_theme(&Appearance::Dark.resolve(true).palette, true, false);
        let n1 = crate::look::pushes();
        let t1 = Instant::now();
        crate::look::apply_theme(&light.palette, false, true);
        while t1.elapsed() < Duration::from_millis(400) {
            slint::platform::update_timers_and_animations();
            std::thread::sleep(Duration::from_millis(1));
        }
        let steps = crate::look::pushes() - n1;
        println!("THEME-COST fade without painting: {steps} palettes pushed in 400 ms");
        assert_eq!(
            steps,
            crate::look::STEPS,
            "the fade is STEPS palettes and then the timer is idle"
        );

        // Each theme: the cost of one full frame (glass's translucent layers are the likely dear one).
        for a in Appearance::ALL {
            crate::look::apply_theme(&a.resolve(true).palette, a.resolve(true).dark, false);
            println!(
                "THEME-COST frame in {:<7} {:.1} ms",
                a.word(),
                frame_ms(&app)
            );
        }
    }
}
