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
            group: 0,
            group_front: false,
            offset: 0.0,
            page: 0,
            tint: slint::Color::from_rgb_u8(0x2f, 0x7b, 0xf5),
            detail: Default::default(),
            coloured: false,
            wash: Default::default(),
            wash_hover: Default::default(),
            unborn: 0.0,
            bump: 0.0,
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
            ("settings-newtab", "new tab"),
        ] {
            let s = crate::SettingsDemo::new().expect("settings window");
            s.global::<crate::SettingsFind>()
                .on_hit(|t, q| crate::settings_find::hit(&t, &q));
            s.set_find(find.into());
            if name == "settings-newtab" {
                // The wallpaper picker with the pictures the app makes, Aurora chosen.
                let pal = crate::newtab_art::Palette {
                    ground: [23, 23, 23],
                    ink: [222, 218, 207],
                    accent: [254, 143, 52],
                };
                let thumb = |k: Option<crate::newtab_art::Kind>, w: u32, h: u32| match k {
                    Some(k) => {
                        let f = crate::newtab_art::render(k, w, h, 16, &pal).expect("a frame");
                        crate::NewThumb {
                            has: true,
                            img: slint::Image::from_rgba8(slint::SharedPixelBuffer::<
                                slint::Rgba8Pixel,
                            >::clone_from_slice(
                                &f.pixels, f.width, f.height
                            )),
                        }
                    }
                    None => crate::NewThumb {
                        has: false,
                        img: Default::default(),
                    },
                };
                use crate::newtab_art::Kind::*;
                let list = vec![
                    thumb(None, 1, 1),
                    thumb(None, 1, 1),
                    thumb(None, 1, 1),
                    thumb(None, 1, 1),
                    thumb(Some(Aurora), 176, 52),
                    thumb(Some(Stars), 176, 52),
                    thumb(Some(Waves), 176, 52),
                    thumb(Some(Dots), 176, 52),
                ];
                s.set_newtab_thumbs(slint::ModelRc::new(slint::VecModel::from(list)));
                s.set_newtab_preview(thumb(Some(Aurora), 192, 130));
                s.set_newtab_art(true);
                s.set_newtab_background(4);
                s.set_newtab_hidden(2);
            }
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

    #[test]
    fn search_and_downloads_snapshots() {
        let _ = slint::platform::set_platform(Box::new(Headless));
        let mark = |l: &str| (l.to_string(), slint::Color::from_rgb_u8(0x6e, 0x77, 0x81));
        let row = |title: &str, url: &str, q: &str, tab: bool, selected: bool| {
            let [tp, th, tn] = crate::suggest_hit::split(title, q);
            let [up, uh, un] = crate::suggest_hit::split(url, q);
            let (letter, tint) = mark(&title[..1]);
            crate::SuggestRow {
                title: title.into(),
                url: url.into(),
                bookmarked: !tab && !selected,
                selected,
                tab,
                has_icon: false,
                icon: Default::default(),
                letter: letter.into(),
                tint,
                head: "".into(),
                lead: 0,
                title_pre: tp.into(),
                title_hit: th.into(),
                title_post: tn.into(),
                url_pre: up.into(),
                url_hit: uh.into(),
                url_post: un.into(),
            }
        };
        let o = crate::OmniWindow::new().expect("omni window");
        o.set_open(true);
        o.set_rows(slint::ModelRc::new(slint::VecModel::from(vec![
            row(
                "GitHub: Flare-Browser",
                "github.com/Maxaubert/Flare-Browser",
                "git",
                true,
                false,
            ),
            row(
                "Slint docs: Animations",
                "slint.dev/docs/animations",
                "git",
                false,
                true,
            ),
            row(
                "A very long title about the git history of a browser that goes on and on",
                "news.ycombinator.com/item?id=1",
                "git",
                false,
                false,
            ),
            row("Hacker News", "news.ycombinator.com", "git", false, false),
        ])));
        o.set_text("git".into());
        o.set_room(200.0);
        o.window().set_size(slint::PhysicalSize::new(640, 280));
        o.show().expect("shown");
        assert!(save("omni-rows", o.window()) > 1000);
        crate::look::set_all(&o, &fb_theme::look::Palette::light());
        settle();
        assert!(save("omni-rows-light", o.window()) > 1000);

        let item = |id: &str, file: &str, status: &str, f: f32, state: &str, failed: bool| {
            crate::DownloadItem {
                id: id.into(),
                file: file.into(),
                status: status.into(),
                fraction: f,
                state: state.into(),
                kind: "ZIP".into(),
                failed,
            }
        };
        let rows = vec![
            item(
                "1",
                "big-archive.zip",
                "41 MB of 90 MB, 6 MB/s",
                0.45,
                "running",
                false,
            ),
            item("2", "report.pdf", "2.1 MB", 1.0, "done", false),
            item(
                "3",
                "broken.iso",
                "Failed (server said 403)",
                0.4,
                "ended",
                true,
            ),
        ];
        let d = crate::DownloadsPopup::new().expect("popup");
        d.set_rows(slint::ModelRc::new(slint::VecModel::from(rows.clone())));
        d.set_show_foot(true);
        d.window().set_size(slint::PhysicalSize::new(380, 280));
        d.show().expect("shown");
        assert!(save("downloads-popup", d.window()) > 1000);
        crate::look::set_all(&d, &fb_theme::look::Palette::light());
        settle();
        assert!(save("downloads-popup-light", d.window()) > 1000);
    }
}
