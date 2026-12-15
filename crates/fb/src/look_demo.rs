//! Headless drawings of the new look's parts (look plan P3): the controls, the bar's buttons, the sidebar and the
//! settings page, drawn with Slint's software renderer and no screen. They fail on a blank picture; set
//! `FB_LOOK_SHOT_DIR` to a folder to keep them as PNG files to look at.

#[cfg(test)]
mod tests {
    use slint::ComponentHandle;

    struct Headless;
    impl slint::platform::Platform for Headless {
        fn create_window_adapter(
            &self,
        ) -> Result<std::rc::Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError> {
            use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
            Ok(MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer))
        }
    }

    /// Lets the animations that a change started run out (they go by the clock).
    fn settle() {
        std::thread::sleep(std::time::Duration::from_millis(250));
        slint::platform::update_timers_and_animations();
    }

    fn save(name: &str, w: &slint::Window) -> usize {
        let shot = w.take_snapshot().expect("a snapshot");
        let (sw, sh) = (shot.width(), shot.height());
        let bytes = shot.as_bytes();
        let lit = bytes.chunks(4).filter(|p| p[3] != 0).count();
        if let Ok(dir) = std::env::var("FB_LOOK_SHOT_DIR") {
            let path = std::path::Path::new(&dir).join(format!("{name}.png"));
            let file = std::fs::File::create(path).expect("png file");
            let mut enc = png::Encoder::new(std::io::BufWriter::new(file), sw, sh);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            enc.write_header()
                .expect("png header")
                .write_image_data(bytes)
                .expect("png data");
        }
        lit
    }

    #[test]
    fn look_snapshots() {
        let _ = slint::platform::set_platform(Box::new(Headless));
        let size = |w: &slint::Window, x: u32, y: u32| {
            w.set_size(slint::PhysicalSize::new(x, y));
        };
        let a = crate::ControlsDemo::new().expect("demo window");
        let row = |t: &str, active: bool| crate::TabRow {
            id: t.into(),
            title: t.into(),
            icon: Default::default(),
            has_icon: false,
            active,
            pinned: false,
            loading: false,
            sleep: 0,
            keep_awake: false,
            offset: 0.0,
            page: 0,
            tint: slint::Color::from_rgb_u8(0x2f, 0x7b, 0xf5),
            detail: Default::default(),
        };
        a.set_rows(slint::ModelRc::new(slint::VecModel::from(vec![
            row("First tab", false),
            row("Second tab", true),
            row("Third tab", false),
        ])));
        size(a.window(), 520, 560);
        a.show().expect("shown");
        assert!(save("controls", a.window()) > 1000);
        crate::look::set_all(&a, &fb_theme::look::Palette::light());
        settle();
        assert!(save("controls-light", a.window()) > 1000);

        for (name, find) in [
            ("settings", ""),
            ("settings-find", "ai"),
            ("settings-none", "zzz"),
        ] {
            let s = crate::SettingsDemo::new().expect("settings window");
            s.global::<crate::SettingsFind>()
                .on_hit(|t, q| crate::settings_find::hit(&t, &q));
            s.set_find(find.into());
            size(s.window(), 760, 640);
            s.show().expect("shown");
            assert!(save(name, s.window()) > 1000);
            if name == "settings" {
                crate::look::set_all(&s, &fb_theme::look::Palette::light());
                settle();
                assert!(save("settings-light", s.window()) > 1000);
            }
        }
    }
}
