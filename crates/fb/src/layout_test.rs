//! The window's layout, headless (look plan P4): the checks of the e2e's `layout-small` (`check_top_row`,
//! `check_sidebar`) for each window look at its four sizes, read from Slint's `LayoutFacts` with no screen. The e2e
//! is not run in this stack; this is its stand-in for the top row.

use slint::ComponentHandle;

thread_local! {
    /// A held animation clock, so a test can take frames at exact times however slow the machine renders them.
    static HELD: std::cell::Cell<Option<std::time::Duration>> = const { std::cell::Cell::new(None) };
}

fn real_time() -> std::time::Duration {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    START.get_or_init(std::time::Instant::now).elapsed()
}

pub(crate) struct Headless;
impl slint::platform::Platform for Headless {
    fn duration_since_start(&self) -> std::time::Duration {
        HELD.get().unwrap_or_else(real_time)
    }

    fn create_window_adapter(
        &self,
    ) -> Result<std::rc::Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError> {
        use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
        Ok(MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer))
    }
}

const SLACK: f32 = 1.5;

pub(crate) fn window(
    look: i32,
    w: u32,
    h: u32,
    collapsed: bool,
    pinned: usize,
    can_forward: bool,
) -> crate::AppWindow {
    let _ = slint::platform::set_platform(Box::new(Headless));
    let app = crate::AppWindow::new().expect("the window");
    app.set_window_look(look);
    app.set_collapsed(collapsed);
    app.set_can_forward(can_forward);
    app.set_can_back(true);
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
        unborn: 0.0,
        bump: 0.0,
        agent: 0,
    };
    app.set_rows(slint::ModelRc::new(slint::VecModel::from(vec![
        row("One", true),
        row("Two", false),
        row("Three", false),
    ])));
    let ext = |n: usize| crate::ExtButtonItem {
        title: format!("Extension {n}").into(),
        icon: Default::default(),
        has_icon: false,
        open: false,
    };
    app.set_ext_buttons(slint::ModelRc::new(slint::VecModel::from(
        (0..pinned).map(ext).collect::<Vec<_>>(),
    )));
    foot_dock(&app);
    app.window().set_size(slint::PhysicalSize::new(w, h));
    app.show().expect("shown");
    app
}

/// The sidebar's foot row holds its buttons as in the app, in the theme's own look.
fn foot_dock(app: &crate::AppWindow) {
    use fb_theme::look::{Appearance, Palette};
    let (a, p) = if app.global::<crate::Theme>().get_light() {
        (Appearance::Light, Palette::light())
    } else {
        (Appearance::Dark, Palette::dark())
    };
    let style = crate::dock_style::Styles::default().get(a);
    let [r, g, b, _] = p.accent;
    app.set_dock_tiles(slint::ModelRc::new(slint::VecModel::from(
        crate::dock_style::slint_tiles(&crate::foot_dock::DockList::default(), a, style, [r, g, b]),
    )));
}

/// The foot row with no buttons draws nothing: its plate alone would be a small empty pill.
#[test]
fn an_empty_foot_row_draws_nothing() {
    for collapsed in [false, true] {
        let app = window(1, 900, 600, collapsed, 0, true);
        app.global::<crate::Motion>().set_reduce(true);
        let (x, w) = (0usize, app.get_layout_facts().side_right as usize);
        let kinds = |app: &crate::AppWindow| {
            settle();
            let shot = app.window().take_snapshot().expect("a snapshot");
            let mut seen = std::collections::HashSet::new();
            for y in 540..590 {
                for x in x + 3..w - 3 {
                    let p = shot.as_slice()[y * 900 + x];
                    seen.insert([p.r, p.g, p.b]);
                }
            }
            seen.len()
        };
        assert!(kinds(&app) > 10, "collapsed {collapsed}: the buttons");
        app.set_dock_tiles(slint::ModelRc::default());
        assert_eq!(kinds(&app), 1, "collapsed {collapsed}: nothing");
    }
}

/// The e2e's `check_top_row`: the tools between the sidebar and the window buttons (or in the sidebar's top), the field
/// left of them, and a usable field.
fn check_top_row(app: &crate::AppWindow, name: &str) {
    let f = app.get_layout_facts();
    let across = app.get_window_look() != 0;
    let (side, tools_x, tools_r, buttons) = (f.side_right, f.tools_x, f.tools_right, f.buttons_x);
    let (field_x, field_w) = (f.field_x, f.field_w);
    if f.tools_in_side {
        assert!(
            tools_x >= 0.0 && tools_r <= side - 32.0 + SLACK,
            "{name}: the tools ({tools_x} to {tools_r}) sit in the sidebar's top (sidebar to {side})"
        );
    } else if across {
        // Under the row across the window the tools only keep clear of the window buttons.
        assert!(
            tools_x >= 0.0 && tools_r <= buttons + SLACK,
            "{name}: the tools ({tools_x} to {tools_r}) end before the window buttons ({buttons})"
        );
    } else {
        assert!(
            tools_x >= side - SLACK && tools_r <= buttons + SLACK,
            "{name}: the tools ({tools_x} to {tools_r}) sit between the sidebar ({side}) and the window buttons ({buttons})"
        );
    }
    let end = if f.tools_in_side { buttons } else { tools_x };
    assert!(
        field_w >= 0.0 && field_x + field_w <= end + SLACK,
        "{name}: the field ({field_x}, {field_w} wide) ends left of the tools or the window buttons ({end})"
    );
    assert!(
        field_w >= 110.0,
        "{name}: the address field is {field_w} wide, at least 110"
    );
}

/// The e2e's `check_sidebar`: the tab list keeps at least half of what it shares with the bookmarks.
fn check_sidebar(app: &crate::AppWindow, name: &str, h: f32) {
    let f = app.get_layout_facts();
    let shared = h - 40.0 - 30.0 - 70.0;
    assert!(
        f.tab_list_h >= shared * 0.5 - SLACK,
        "{name}: the tab list keeps {} of {shared} beside the bookmarks",
        f.tab_list_h
    );
}

/// The page area is inside the window and not empty.
fn check_page(app: &crate::AppWindow, name: &str, w: f32, h: f32) {
    let f = app.get_layout_facts();
    assert!(
        f.page_w > 100.0 && f.page_h > 100.0,
        "{name}: the page is {} x {}",
        f.page_w,
        f.page_h
    );
    assert!(
        f.page_x + f.page_w <= w + SLACK && f.page_y + f.page_h <= h + SLACK,
        "{name}: the page ({}, {}, {} x {}) is inside the window",
        f.page_x,
        f.page_y,
        f.page_w,
        f.page_h
    );
    assert!(
        f.page_y >= 35.0,
        "{name}: the page starts under the row ({})",
        f.page_y
    );
}

#[test]
fn every_look_lays_out_at_every_size() {
    for look in 0..3 {
        for (lw, lh) in [(560u32, 400u32), (560, 720), (900, 400), (900, 640)] {
            for collapsed in [false, true] {
                for (pinned, fwd) in [(3, false), (3, true), (0, true)] {
                    let name = format!(
                        "look {look} {lw}x{lh} collapsed {collapsed} pinned {pinned} fwd {fwd}"
                    );
                    let app = window(look, lw, lh, collapsed, pinned, fwd);
                    if std::env::var("FB_LAYOUT_PRINT").is_ok() {
                        let f = app.get_layout_facts();
                        println!(
                            "{name}: side {} field {}+{} tools {}..{} in_side {} buttons {} page {},{} {}x{} list {}",
                            f.side_right,
                            f.field_x,
                            f.field_w,
                            f.tools_x,
                            f.tools_right,
                            f.tools_in_side,
                            f.buttons_x,
                            f.page_x,
                            f.page_y,
                            f.page_w,
                            f.page_h,
                            f.tab_list_h
                        );
                    }
                    check_top_row(&app, &name);
                    check_sidebar(&app, &name, lh as f32);
                    check_page(&app, &name, lw as f32, lh as f32);
                }
            }
        }
    }
}

/// Draws each look with the software renderer (no screen). Set `FB_LOOK_SHOT_DIR` to keep the pictures as PNG files.
#[test]
fn the_looks_draw() {
    for look in 0..3 {
        let app = window(look, 900, 560, false, 2, look == 1);
        app.set_url("https://example.com/notes".into());
        app.set_security(1);
        app.set_can_star(true);
        app.set_dl_active(1);
        app.set_dl_fraction(0.4);
        let shot = app.window().take_snapshot().expect("a snapshot");
        let (w, h) = (shot.width(), shot.height());
        let bytes = shot.as_bytes();
        let lit = bytes.chunks(4).filter(|p| p[3] != 0).count();
        assert!(lit > 10_000, "look {look} drew {lit} pixels");
        if look == 1 {
            // The card's top-left corner is rounded: the pixel at its very corner is the frame's, not the card's.
            let f = app.get_layout_facts();
            let at = |x: f32, y: f32| {
                let i = ((y as usize) * (w as usize) + x as usize) * 4;
                [bytes[i], bytes[i + 1], bytes[i + 2]]
            };
            assert_ne!(
                at(f.page_x, f.page_y),
                at(f.page_x + 40.0, f.page_y + 40.0),
                "the card's corner is cut round"
            );
        }
        if let Ok(dir) = std::env::var("FB_LOOK_SHOT_DIR") {
            let path = std::path::Path::new(&dir).join(format!("window-look-{look}.png"));
            let file = std::fs::File::create(path).expect("png file");
            let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w, h);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            enc.write_header()
                .expect("png header")
                .write_image_data(bytes)
                .expect("png data");
        }
    }
}

/// Lets the window's 150 ms animations end before a picture.
pub(crate) fn settle() {
    std::thread::sleep(std::time::Duration::from_millis(200));
    slint::platform::update_timers_and_animations();
}

fn save_png(name: &str, app: &crate::AppWindow) {
    foot_dock(app);
    settle();
    let shot = app.window().take_snapshot().expect("a snapshot");
    let (w, h) = (shot.width(), shot.height());
    let lit = shot.as_bytes().chunks(4).filter(|p| p[3] != 0).count();
    assert!(lit > 10_000, "{name} drew {lit} pixels");
    if let Ok(dir) = std::env::var("FB_LOOK_SHOT_DIR") {
        let path = std::path::Path::new(&dir).join(format!("{name}.png"));
        let file = std::fs::File::create(path).expect("png file");
        let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w, h);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.write_header()
            .expect("png header")
            .write_image_data(shot.as_bytes())
            .expect("png data");
    }
}

/// Pick 16A: the permission drawer opens at the sidebar's edge and pushes the page over by its width, in every look
/// and at the sizes that still have room for a page; shut, it takes no room.
#[test]
fn the_permission_drawer_pushes_the_page_over() {
    for look in 0..3 {
        for collapsed in [false, true] {
            let app = window(look, 1100, 700, collapsed, 0, true);
            // The animation is a width: with motion off it lands at once.
            app.global::<crate::Motion>().set_reduce(true);
            let before = app.get_layout_facts();
            app.set_perm_site("meet.example".into());
            app.set_perm_letter("M".into());
            app.set_perm_text("wants to use your camera.".into());
            app.set_perm_open(true);
            let open = app.get_layout_facts();
            let name = format!("look {look}, collapsed {collapsed}");
            assert!(
                (open.page_x - before.page_x - 208.0).abs() <= SLACK,
                "{name}: the page moved from {} to {}",
                before.page_x,
                open.page_x
            );
            assert!(
                (before.page_w - open.page_w - 208.0).abs() <= SLACK,
                "{name}: the page narrowed from {} to {}",
                before.page_w,
                open.page_w
            );
            check_page(&app, &name, 1100.0, 700.0);
            app.set_perm_open(false);
            let shut = app.get_layout_facts();
            assert!((shut.page_x - before.page_x).abs() <= SLACK, "{name}: shut");
        }
    }
}

/// The drawer and the address field's permission icons draw (a picture under `FB_LOOK_SHOT_DIR` when it is set).
#[test]
fn the_permission_drawer_and_icons_draw() {
    let app = window(1, 900, 560, false, 0, true);
    app.global::<crate::Motion>().set_reduce(true);
    app.set_perm_site("meet.example".into());
    app.set_perm_letter("M".into());
    app.set_perm_text("wants to use your camera.".into());
    app.set_perm_more(1);
    app.set_perm_open(true);
    app.set_perm_icons(slint::ModelRc::new(slint::VecModel::from(
        (0..4)
            .map(|k| crate::PermIcon {
                kind: k,
                tone: k % 3,
                tip: "Camera allowed".into(),
            })
            .collect::<Vec<_>>(),
    )));
    save_png("permission-drawer", &app);
    crate::look::set_private(&app, true);
    app.set_perm_once_only(true);
    save_png("permission-drawer-private", &app);
}

/// The question before the last private window closes with a download under way, in a wide and a small window.
#[test]
fn the_question_before_a_private_window_closes_draws() {
    use fb_theme::look::Palette;
    for (tone, pal, dark) in [
        ("dark", Palette::dark(), true),
        ("light", Palette::light(), false),
    ] {
        crate::look::apply_theme(&pal, dark, false);
        for (w, h) in [(1100u32, 700u32), (560, 400)] {
            let app = window(1, w, h, false, 0, true);
            crate::look::join(&app, &app);
            crate::look::set_private(&app, true);
            app.set_ext_dialog_mode(4);
            app.set_ext_dialog_error(
                crate::extensions::end_downloads_text(&[
                    "Kitchen renovation offers, spring 2027 (final version).pdf".into(),
                ])
                .into(),
            );
            app.set_ext_dialog_open(true);
            save_png(&format!("private-close-{tone}-{w}x{h}"), &app);
            assert!(app.get_ext_dialog_yes_w() > 60.0 && app.get_ext_dialog_no_w() > 60.0);
            let right = app.get_ext_dialog_no_x() + app.get_ext_dialog_no_w();
            assert!(right <= w as f32, "{tone} {w}x{h}");
            // Two lines of words at least: the card is taller than with one.
            let tall = app.get_layout_facts().card_h;
            app.set_ext_dialog_error("One line.".into());
            assert!(tall > app.get_layout_facts().card_h + 10.0, "{tall}");
        }
    }
}

/// The e2e's click on the install dialog's buttons, sent before anything was drawn: it hits, wherever the lines the
/// card gets at its first event move the button to.
#[test]
fn a_click_on_a_dialog_just_opened_hits_its_button() {
    for yes in [true, false] {
        let app = window(1, 1180, 780, false, 0, true);
        let _ = app.window().take_snapshot().expect("a snapshot");
        let got = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let g = got.clone();
        app.on_ext_dialog_answer(move |y| g.borrow_mut().push(y));
        // As the app does: getting it ready first, then the prompt with its lines.
        app.set_ext_dialog_mode(0);
        app.set_ext_dialog_open(true);
        let _ = app.window().take_snapshot().expect("a snapshot");
        app.set_ext_dialog_mode(1);
        app.set_ext_dialog_name("fb ext probe".into());
        app.set_ext_dialog_version("Version 1.0.0".into());
        app.set_ext_dialog_warnings(slint::ModelRc::new(slint::VecModel::from(vec![
            slint::SharedString::from("Read and change all your data on all websites"),
        ])));
        crate::e2e_ctl::click_dialog(&app, yes);
        assert_eq!(*got.borrow(), [yes]);
    }
}

/// All four permission icons never take the address's text away: a narrow field shows fewer.
#[test]
fn a_narrow_address_field_shows_only_the_icons_that_fit() {
    let mut counts = std::collections::BTreeSet::new();
    for look in [0, 1] {
        let app = window(look, 1100, 500, false, 0, true);
        app.global::<crate::Motion>().set_reduce(true);
        app.set_can_star(true);
        app.set_security(1);
        app.set_perm_icons(slint::ModelRc::new(slint::VecModel::from(
            (0..4)
                .map(|kind| crate::PermIcon {
                    kind,
                    tone: 0,
                    tip: "Camera allowed".into(),
                })
                .collect::<Vec<_>>(),
        )));
        for w in (360..=1100).step_by(4) {
            app.window().set_size(slint::PhysicalSize::new(w, 500));
            let (field, icons) = (app.get_field_w(), app.get_perm_w());
            counts.insert((icons / 22.0).round() as i32);
            assert!(
                icons <= 0.0 || field - icons >= 128.0 - SLACK,
                "look {look}, {w} wide: icons {icons} in a field of {field}"
            );
        }
        assert!(
            (app.get_perm_w() - 88.0).abs() < SLACK,
            "all four when wide"
        );
    }
    println!("icon counts seen: {counts:?}");
    assert!(counts.iter().any(|n| (1..4).contains(n)), "{counts:?}");
}

/// The zoom chip, the permission icons and the star never lie over each other, and a narrow field drops the chip before
/// any of the icons.
#[test]
fn the_zoom_chip_keeps_clear_of_the_icons_and_goes_in_a_narrow_field() {
    let (mut seen, mut gone) = (0, 0);
    for look in [0, 1] {
        let app = window(look, 1100, 500, false, 0, true);
        app.global::<crate::Motion>().set_reduce(true);
        app.set_can_star(true);
        app.set_security(1);
        app.set_zoom("500%".into());
        app.set_perm_icons(slint::ModelRc::new(slint::VecModel::from(
            (0..4)
                .map(|kind| crate::PermIcon {
                    kind,
                    tone: 0,
                    tip: "Camera allowed".into(),
                })
                .collect::<Vec<_>>(),
        )));
        for w in (360..=1100).step_by(4) {
            app.window().set_size(slint::PhysicalSize::new(w, 500));
            let (field, chip) = (app.get_field_w(), app.get_zoom_w());
            let (px, pw) = (app.get_perm_x(), app.get_perm_w());
            assert_eq!(chip > 0.0, app.get_zoom_fits(), "look {look}, {w}");
            if chip <= 0.0 {
                gone += 1;
                // The four icons take 88 px, the address 128 px, the chip under 60 px.
                assert!(field < 276.0, "look {look}, {w}: no chip in {field}");
                let fit = ((field - 128.0) / 22.0).floor().clamp(0.0, 4.0);
                assert!(
                    (pw - fit * 22.0).abs() <= 22.0 * 0.5,
                    "{w}: icons {pw} in {field}"
                );
                continue;
            }
            seen += 1;
            assert!((pw - 88.0).abs() <= SLACK, "look {look}, {w}: icons {pw}");
            assert!(
                pw <= 0.0 || px + pw <= app.get_zoom_x() + SLACK,
                "look {look}, {w}: icons to {} over the chip at {}",
                px + pw,
                app.get_zoom_x()
            );
            assert!(field - pw - chip >= 128.0 - SLACK, "look {look}, {w}");
        }
    }
    assert!(seen > 0 && gone > 0, "{seen} with the chip, {gone} without");
}

/// The count of a local page's errors keeps clear of the zoom, the icons and the address, and is the last to go in a
/// narrow field. (Pictures under `FB_LOOK_SHOT_DIR`.)
#[test]
fn the_error_count_keeps_clear_of_the_rest_of_the_field() {
    let (mut seen, mut gone) = (0, 0);
    for look in [0, 1, 2] {
        let app = window(look, 1100, 500, false, 0, true);
        app.global::<crate::Motion>().set_reduce(true);
        app.set_can_star(true);
        app.set_security(1);
        app.set_zoom("500%".into());
        app.set_issues("99+".into());
        app.set_perm_icons(slint::ModelRc::new(slint::VecModel::from(
            (0..4)
                .map(|kind| crate::PermIcon {
                    kind,
                    tone: 0,
                    tip: "Camera allowed".into(),
                })
                .collect::<Vec<_>>(),
        )));
        for w in (360..=1100).step_by(4) {
            app.window().set_size(slint::PhysicalSize::new(w, 500));
            let field = app.get_field_w();
            let (x, n) = (app.get_issues_x(), app.get_issues_w());
            if n <= 0.0 {
                gone += 1;
                assert!(
                    field < 128.0 + 60.0,
                    "look {look}, {w}: no count in {field}"
                );
                assert!(app.get_zoom_w() <= 0.0, "the zoom goes first");
                continue;
            }
            seen += 1;
            let (px, pw) = (app.get_perm_x(), app.get_perm_w());
            assert!(x + n <= px + SLACK, "look {look}, {w}: over the icons");
            let zoom = app.get_zoom_w();
            assert!(
                zoom <= 0.0 || px + pw <= app.get_zoom_x() + SLACK,
                "look {look}, {w}: the icons over the zoom"
            );
            assert!(
                field - pw - zoom - n >= 128.0 - SLACK,
                "look {look}, {w}: {field} less {pw}, {zoom} and {n}"
            );
        }
    }
    assert!(
        seen > 0 && gone > 0,
        "{seen} with the count, {gone} without"
    );
}

/// The terminal's offer of a local address stays left of the header's buttons in the narrowest panel, its x inside it.
#[test]
fn the_terminals_offer_fits_a_narrow_panel() {
    for (panel, words) in [
        (220.0, "localhost:65535"),
        (150.0, "127.0.0.1:65535"),
        (900.0, "localhost:80"),
    ] {
        let app = window(0, 1200, 700, false, 0, true);
        app.set_term_docked(true);
        app.set_panel_box_x(200.0);
        app.set_panel_box_y(0.0);
        app.set_panel_box_w(panel);
        app.set_panel_box_h(400.0);
        assert!(app.get_term_offer_w() <= 0.0, "none without an address");
        app.set_term_offer(words.into());
        settle();
        let _ = app.window().take_snapshot().expect("a snapshot");
        let w = app.get_term_offer_w();
        assert!(w >= 80.0 && w <= panel - 60.0, "{w} in a panel of {panel}");
        assert!(app.get_term_offer_x() >= 0.0);
    }
}

/// F11: the page has the whole window, but for the find bar, which stays.
#[test]
fn with_the_bars_hidden_the_page_has_the_whole_window() {
    for look in [0, 1, 2] {
        for collapsed in [false, true] {
            let app = window(look, 1100, 700, collapsed, 1, true);
            app.global::<crate::Motion>().set_reduce(true);
            app.set_bars_hidden(true);
            let name = format!("look {look}, collapsed {collapsed}");
            let f = app.get_layout_facts();
            let got = [f.page_x, f.page_y, f.page_w, f.page_h];
            for (g, want) in got.iter().zip([0.0, 0.0, 1100.0, 700.0]) {
                assert!((g - want).abs() <= SLACK, "{name}: the page at {got:?}");
            }
            app.set_find_open(true);
            let f = app.get_layout_facts();
            assert!(f.page_y > 20.0, "{name}: no find bar at {}", f.page_y);
        }
    }
}

/// The chat's width is dragged by the strip between it and the page (it once lay in the middle of the chat, under
/// the chat's view, where no pointer reaches it).
#[test]
fn the_chat_is_dragged_by_the_strip_beside_it() {
    use slint::platform::{PointerEventButton, WindowEvent};
    use std::{cell::RefCell, rc::Rc};
    for look in [0, 1, 2] {
        let app = window(look, 1400, 800, false, 0, false);
        app.set_chat_open(true);
        app.set_chat_w(448.0);
        let asked: Rc<RefCell<Vec<f32>>> = Rc::default();
        let l = asked.clone();
        app.on_chat_drag(move |x| l.borrow_mut().push(x));
        let at = |x: f32| slint::LogicalPosition::new(x, 400.0);
        let (strip, button) = (app.get_chat_x() as f32 - 4.0, PointerEventButton::Left);
        let w = app.window();
        w.dispatch_event(WindowEvent::PointerMoved {
            position: at(strip),
        });
        w.dispatch_event(WindowEvent::PointerPressed {
            position: at(strip),
            button,
        });
        w.dispatch_event(WindowEvent::PointerMoved {
            position: at(strip - 60.0),
        });
        w.dispatch_event(WindowEvent::PointerReleased {
            position: at(strip - 60.0),
            button,
        });
        let last = asked.borrow().last().copied();
        assert!(
            last.is_some_and(|x| (x - (strip - 60.0)).abs() <= SLACK),
            "look {look}: {last:?}, the strip is at {strip}"
        );
    }
}

/// In F11 a private window keeps a violet line along its top, over the page and not under it; a page's own full screen
/// (a film) has the whole window.
#[test]
fn a_private_window_in_f11_keeps_a_line() {
    let app = window(1, 1100, 700, false, 1, true);
    crate::look::apply_theme(&fb_theme::look::Palette::dark(), true, false);
    crate::look::join(&app, &app);
    crate::look::set_private(&app, true);
    app.set_bars_hidden(true);
    save_png("private-f11", &app);
    let f = app.get_layout_facts();
    let at = [f.page_x, f.page_y, f.page_w, f.page_h];
    assert_eq!(at, [0.0, 4.0, 1100.0, 696.0]);
    let shot = app.window().take_snapshot().expect("a snapshot");
    for x in [0usize, 550, 1099] {
        let p = shot.as_slice()[1100 + x];
        assert_eq!((p.r, p.g, p.b), (0x7a, 0x5c, 0xff), "at {x}");
    }
    app.set_page_full(true);
    assert_eq!(app.get_layout_facts().page_h, 700.0);
}

/// Look picks 10.3E and 10.7A: the new tab page draws its eight backgrounds and the tiles in the page area.
#[test]
fn the_new_tab_page_draws_each_background_and_its_tiles() {
    let tile = |host: &str, letter: &str, r: u8| crate::NewTile {
        url: format!("https://{host}/").into(),
        label: host.into(),
        host: host.into(),
        has_icon: false,
        icon: Default::default(),
        letter: letter.into(),
        tint: slint::Color::from_rgb_u8(r, 90, 140),
        kind: 0,
    };
    let tiles: Vec<crate::NewTile> = [
        ("example.test", "E", 40),
        ("news.test", "N", 120),
        ("docs.test", "D", 80),
        ("maps.test", "M", 160),
        ("mail.test", "M", 100),
        ("video.test", "V", 60),
    ]
    .into_iter()
    .map(|(h, l, r)| tile(h, l, r))
    .collect();
    // A stand-in picture: a diagonal ramp.
    let mut buf = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(320, 200);
    for (i, p) in buf.make_mut_slice().iter_mut().enumerate() {
        let (x, y) = ((i % 320) as u8, (i / 320) as u8);
        *p = slint::Rgba8Pixel {
            r: x,
            g: y,
            b: 200,
            a: 255,
        };
    }
    let mut seen: Vec<Vec<u8>> = Vec::new();
    let pal = crate::newtab_art::Palette {
        ground: [23, 23, 23],
        ink: [222, 218, 207],
        accent: [254, 143, 52],
    };
    for look in 0..8 {
        let app = window(0, 900, 560, false, 2, false);
        app.set_newtab_open(true);
        app.set_newtab_background(look);
        app.set_newtab_tiles(slint::ModelRc::new(slint::VecModel::from(tiles.clone())));
        // The picture's own (2) or a drawn frame (4 to 7), at the page area's size.
        let img = match crate::newtab_prefs::Background::from_index(look).and_then(|b| b.art()) {
            Some(kind) => {
                let (w, h) = (app.get_page_w() as u32, app.get_page_h() as u32);
                let f = crate::newtab_art::render(kind, w, h, crate::newtab_art::STILL_STEP, &pal)
                    .expect("a frame");
                slint::Image::from_rgba8(
                    slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
                        &f.pixels, f.width, f.height,
                    ),
                )
            }
            None => slint::Image::from_rgba8(buf.clone()),
        };
        app.set_newtab_picture(img);
        app.set_newtab_has_picture(true);
        save_png(&format!("newtab-{look}"), &app);
        let shot = app.window().take_snapshot().expect("a snapshot");
        seen.push(shot.as_bytes().to_vec());
    }
    // Each background looks its own.
    for a in 0..8 {
        for b in (a + 1)..8 {
            assert_ne!(seen[a], seen[b], "backgrounds {a} and {b} look alike");
        }
    }
    // No tiles: the line says so, and the page still draws.
    let app = window(0, 900, 560, false, 2, false);
    app.set_newtab_open(true);
    save_png("newtab-empty", &app);
}

/// A private window says so in the top row and on its blank tab, in dark and light, down to the smallest window: the
/// top row's checks hold with the chip in it.
#[test]
fn a_private_window_shows_its_chip_and_page() {
    use fb_theme::look::Palette;
    for (tone, pal, dark) in [
        ("dark", Palette::dark(), true),
        ("light", Palette::light(), false),
    ] {
        crate::look::apply_theme(&pal, dark, false);
        for look in 0..3 {
            for (w, h) in [(1200u32, 700u32), (853, 600), (700, 480), (560, 400)] {
                // No extension's button: they are off there.
                let app = window(look, w, h, false, 0, true);
                crate::look::join(&app, &app);
                assert_eq!(app.global::<crate::Theme>().get_light(), !dark);
                app.set_newtab_open(true);
                settle();
                let plain = app.window().take_snapshot().expect("a snapshot");
                crate::look::set_private(&app, true);
                let name = format!("private-{tone}-{look}-{w}x{h}");
                save_png(&name, &app);
                let shot = app.window().take_snapshot().expect("a snapshot");
                assert_ne!(plain.as_bytes(), shot.as_bytes(), "{name}");
                check_top_row(&app, &name);
                // The word stays at every size, and white reads on its ground, which stands out from the row's.
                assert!(!app.get_private_short(), "{name}: no word");
                let f = app.get_layout_facts();
                let at = |x: f32, y: f32| {
                    let p = shot.as_slice()[y as usize * w as usize + x as usize];
                    [p.r, p.g, p.b]
                };
                let chip = at(f.tools_x + 8.0, 18.0);
                let row = at(f.tools_x + 1.0, 18.0);
                assert!(contrast(chip, [255; 3]) >= 4.5, "{name}: {chip:?}");
                assert!(contrast(chip, row) >= 3.0, "{name}: {chip:?} on {row:?}");
            }
        }
    }
    // Every tool in the row, in the smallest window: the glyph alone.
    let app = window(1, 560, 400, false, 0, true);
    crate::look::set_private(&app, true);
    app.set_show_history(true);
    app.set_show_bookmarks(true);
    app.set_show_shield(true);
    app.set_show_extensions(true);
    app.set_show_settings(true);
    assert!(app.get_private_short());
}

/// The quiet text and the glyphs still read on a private window's violet frame, in every look, and are as before in a
/// normal window.
#[test]
fn quiet_text_reads_on_a_private_windows_frame() {
    use fb_theme::look::Appearance;
    let rgb = |c: slint::Color| [c.red(), c.green(), c.blue()];
    let app = window(1, 900, 560, false, 0, true);
    crate::look::join(&app, &app);
    let t = app.global::<crate::Theme>();
    for a in Appearance::ALL {
        let l = a.resolve();
        crate::look::apply_theme(&l.palette, l.dark, false);
        let plain = [t.get_dim(), t.get_icon()];
        crate::look::set_private(&app, true);
        let inks = [t.get_dim(), t.get_icon()];
        // A theme change in a private window keeps them.
        crate::look::apply_theme(&l.palette, l.dark, false);
        assert_eq!(inks, [t.get_dim(), t.get_icon()], "{a:?}");
        for ground in [t.get_side(), t.get_title()] {
            let ground = t.invoke_frame(ground);
            for ink in inks {
                let c = contrast(rgb(ink), rgb(ground));
                assert!(c >= 4.5, "{a:?}: {ink:?} on {ground:?}: {c}");
            }
        }
        crate::look::set_private(&app, false);
        assert_eq!(plain, [t.get_dim(), t.get_icon()], "{a:?}");
    }
}

/// The Page zoom row keeps its words in few lines in the smallest window (they had 66 px beside a wide button).
#[test]
fn the_zoom_row_is_low_in_a_small_window() {
    let dir = tempfile::tempdir().expect("a folder");
    let t = crate::theme_glue::ThemeUi::new_with(dir.path(), Some(true));
    let l = t.look();
    crate::look::apply_theme(&l.palette, l.dark, false);
    let tall = |w: u32, open: bool| {
        let app = h3_settings_window(&t, w, 560, 0);
        app.set_settings_query("page zoom".into());
        app.set_settings_zoom_open(open);
        settle();
        save_png(&format!("find-zoom-{w}-{open}"), &app);
        app.get_settings_content_h()
    };
    for open in [false, true] {
        let (small, wide) = (tall(560, open), tall(900, open));
        assert!(small <= wide + 45.0, "open {open}: {small}, {wide}");
    }
}

fn contrast(a: [u8; 3], b: [u8; 3]) -> f64 {
    let hex = fb_theme::custom::to_hex;
    fb_theme::ansi::contrast_ratio(&hex(a), &hex(b))
}

/// Where tile `i` of `n` sits in the window (logical pixels): the page area's origin and the page's own layout rule.
fn tile_origin(app: &crate::AppWindow, i: usize, n: usize) -> (f32, f32) {
    let s = app.window().scale_factor();
    let (px, py) = (app.get_page_x() as f32 / s, app.get_page_y() as f32 / s);
    let (w, h) = (app.get_page_w() as f32 / s, app.get_page_h() as f32 / s);
    let max_cols = if n > 9 { 6 } else { 4 };
    let cols = ((w - 32.0) / 120.0)
        .floor()
        .min(n as f32)
        .min(max_cols as f32)
        .max(1.0) as usize;
    let rows = n.div_ceil(cols);
    let grid_w = cols as f32 * 104.0 + (cols as f32 - 1.0) * 16.0;
    let grid_h = rows as f32 * 87.0 + (rows as f32 - 1.0) * 16.0;
    let gx = ((w - grid_w) / 2.0).round();
    let gy = (((h - grid_h) / 2.0 - 24.0).max(24.0)).round();
    (
        px + gx + (i % cols) as f32 * 120.0,
        py + gy + (i / cols) as f32 * 103.0,
    )
}

/// The x of a tile hides it, a click elsewhere on the tile opens it, the plus tile takes an address, Escape closes
/// the field. (Headless: the window's own pointer and key events.)
#[test]
fn the_tiles_hide_open_and_add() {
    use slint::platform::{Key, WindowEvent};
    use std::cell::RefCell;
    use std::rc::Rc;
    let app = window(0, 900, 560, false, 0, false);
    app.global::<crate::Motion>().set_reduce(true);
    let tile = |host: &str, kind: i32| crate::NewTile {
        url: if kind == 2 {
            "".into()
        } else {
            format!("https://{host}/").into()
        },
        label: host.into(),
        host: host.into(),
        has_icon: false,
        icon: Default::default(),
        letter: "X".into(),
        tint: slint::Color::from_rgb_u8(40, 90, 140),
        kind,
    };
    let tiles = vec![tile("a.test", 0), tile("b.test", 1), tile("", 2)];
    app.set_newtab_open(true);
    app.set_newtab_tiles(slint::ModelRc::new(slint::VecModel::from(tiles)));
    let log: Rc<RefCell<Vec<String>>> = Rc::default();
    let l = log.clone();
    app.on_newtab_open_tile(move |u| l.borrow_mut().push(format!("open {u}")));
    let l = log.clone();
    app.on_newtab_hide_tile(move |u, k| l.borrow_mut().push(format!("hide {u} {k}")));
    let l = log.clone();
    app.on_newtab_add_tile(move |a| l.borrow_mut().push(format!("add {a}")));
    let w = app.window();
    let at = |x: f32, y: f32| slint::LogicalPosition::new(x, y);
    let click = |x: f32, y: f32| {
        let position = at(x, y);
        let button = slint::platform::PointerEventButton::Left;
        w.dispatch_event(WindowEvent::PointerMoved { position });
        w.dispatch_event(WindowEvent::PointerPressed { position, button });
        w.dispatch_event(WindowEvent::PointerReleased { position, button });
    };
    // The x, at the card's top right: the first tile hides.
    let (x0, y0) = tile_origin(&app, 0, 3);
    click(x0 + 104.0 - 16.0, y0 + 3.0 + 16.0);
    // The tile's body: it opens.
    click(x0 + 40.0, y0 + 50.0);
    // An added site's x: kind 1.
    let (x1, y1) = tile_origin(&app, 1, 3);
    click(x1 + 104.0 - 16.0, y1 + 3.0 + 16.0);
    assert_eq!(
        *log.borrow(),
        vec![
            "hide https://a.test/ 0".to_string(),
            "open https://a.test/".to_string(),
            "hide https://b.test/ 1".to_string(),
        ]
    );
    // The x is drawn only while the pointer is on the tile.
    w.dispatch_event(WindowEvent::PointerMoved {
        position: at(5.0, 5.0),
    });
    let away = app
        .window()
        .take_snapshot()
        .expect("a snapshot")
        .as_bytes()
        .to_vec();
    w.dispatch_event(WindowEvent::PointerMoved {
        position: at(x0 + 40.0, y0 + 50.0),
    });
    let over = app
        .window()
        .take_snapshot()
        .expect("a snapshot")
        .as_bytes()
        .to_vec();
    assert_ne!(away, over, "the x (and the lift) show under the pointer");
    save_png("newtab-tile-hover", &app);
    // The plus tile: a click opens its field (the property is the window's), Enter sends what was typed.
    let (x2, y2) = tile_origin(&app, 2, 3);
    click(x2 + 50.0, y2 + 40.0);
    assert!(app.get_newtab_adding(), "the plus tile opened its field");
    assert!(log.borrow().iter().all(|e| !e.starts_with("add")));
    let type_text = |s: &str| {
        for ch in s.chars() {
            let text: slint::SharedString = ch.to_string().into();
            w.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
            w.dispatch_event(WindowEvent::KeyReleased { text });
        }
    };
    type_text("exam");
    // A new list of tiles arrives while typing (an icon came): the text typed and the keys stay.
    app.set_newtab_tiles(slint::ModelRc::new(slint::VecModel::from(vec![
        tile("a.test", 0),
        tile("b.test", 1),
        tile("c.test", 1),
        tile("", 2),
    ])));
    type_text("ple.org");
    w.dispatch_event(WindowEvent::KeyPressed {
        text: Key::Return.into(),
    });
    w.dispatch_event(WindowEvent::KeyReleased {
        text: Key::Return.into(),
    });
    assert_eq!(
        log.borrow().last().map(String::as_str),
        Some("add example.org")
    );
    save_png("newtab-adding", &app);
    // Escape closes the field.
    w.dispatch_event(WindowEvent::KeyPressed {
        text: Key::Escape.into(),
    });
    w.dispatch_event(WindowEvent::KeyReleased {
        text: Key::Escape.into(),
    });
    assert!(!app.get_newtab_adding(), "Escape closed the field");
}

/// Dragging a tile (look G3), with the window's own pointer events: a press and a move past the threshold lifts it and
/// the tiles step aside; a release sends `reorder(from, to)` and never opens the site. A plain click still opens it, a
/// small wobble is still a click, the plus tile does not drag, and a drag to the same place sends nothing.
#[test]
fn a_tile_is_dragged_to_a_new_place() {
    use slint::platform::WindowEvent;
    use std::cell::RefCell;
    use std::rc::Rc;
    let app = window(0, 900, 560, false, 0, false);
    app.global::<crate::Motion>().set_reduce(true);
    let tile = |host: &str, kind: i32| crate::NewTile {
        url: if kind == 2 {
            "".into()
        } else {
            format!("https://{host}/").into()
        },
        label: host.into(),
        host: host.into(),
        has_icon: false,
        icon: Default::default(),
        letter: "X".into(),
        tint: slint::Color::from_rgb_u8(40, 90, 140),
        kind,
    };
    let names = ["a.test", "b.test", "c.test", "d.test", "e.test"];
    let mut tiles: Vec<_> = names.iter().map(|h| tile(h, 0)).collect();
    tiles.push(tile("", 2));
    let n = tiles.len();
    app.set_newtab_open(true);
    app.set_newtab_tiles(slint::ModelRc::new(slint::VecModel::from(tiles)));
    let log: Rc<RefCell<Vec<String>>> = Rc::default();
    let l = log.clone();
    app.on_newtab_open_tile(move |u| l.borrow_mut().push(format!("open {u}")));
    let l = log.clone();
    app.on_newtab_reorder_tile(move |a, b| l.borrow_mut().push(format!("reorder {a} {b}")));
    let w = app.window();
    let at = |x: f32, y: f32| slint::LogicalPosition::new(x, y);
    let button = slint::platform::PointerEventButton::Left;
    let snap = |app: &crate::AppWindow| {
        app.window()
            .take_snapshot()
            .expect("a snapshot")
            .as_bytes()
            .to_vec()
    };
    // The middle of tile `i` (four in a row, so tile 4 is the second row's first).
    let mid = |i: usize| {
        let (x, y) = tile_origin(&app, i, n);
        (x + 52.0, y + 3.0 + 50.0)
    };
    let log_len = || log.borrow().len();

    // A plain click opens the site.
    let (x0, y0) = mid(0);
    w.dispatch_event(WindowEvent::PointerMoved {
        position: at(x0, y0),
    });
    w.dispatch_event(WindowEvent::PointerPressed {
        position: at(x0, y0),
        button,
    });
    w.dispatch_event(WindowEvent::PointerReleased {
        position: at(x0, y0),
        button,
    });
    assert_eq!(*log.borrow(), vec!["open https://a.test/".to_string()]);

    // A wobble under the threshold is still a click.
    w.dispatch_event(WindowEvent::PointerPressed {
        position: at(x0, y0),
        button,
    });
    w.dispatch_event(WindowEvent::PointerMoved {
        position: at(x0 + 3.0, y0 + 2.0),
    });
    w.dispatch_event(WindowEvent::PointerReleased {
        position: at(x0 + 3.0, y0 + 2.0),
        button,
    });
    assert_eq!(log.borrow().last().unwrap(), "open https://a.test/");
    assert_eq!(log_len(), 2);

    // A drag from the first tile to the third place: the tiles step aside while it is held, and the release sends the
    // places. It does not open the site.
    let before = snap(&app);
    let (x2, y2) = mid(2);
    w.dispatch_event(WindowEvent::PointerPressed {
        position: at(x0, y0),
        button,
    });
    w.dispatch_event(WindowEvent::PointerMoved {
        position: at(x0 + 20.0, y0),
    });
    w.dispatch_event(WindowEvent::PointerMoved {
        position: at(x2, y2),
    });
    let held = snap(&app);
    assert_ne!(
        before, held,
        "the tile is lifted and the others stepped aside"
    );
    save_png("newtab-tile-drag", &app);
    assert_eq!(log_len(), 2, "nothing is sent while the tile is held");
    w.dispatch_event(WindowEvent::PointerReleased {
        position: at(x2, y2),
        button,
    });
    assert_eq!(log.borrow().last().unwrap(), "reorder 0 2");
    assert_eq!(log_len(), 3, "the drag did not open the site");

    // A drag down to the second row (tile 4's place), from tile 1.
    let (x1, y1) = mid(1);
    let (x4, y4) = mid(4);
    w.dispatch_event(WindowEvent::PointerMoved {
        position: at(x1, y1),
    });
    w.dispatch_event(WindowEvent::PointerPressed {
        position: at(x1, y1),
        button,
    });
    w.dispatch_event(WindowEvent::PointerMoved {
        position: at(x1, y1 + 30.0),
    });
    w.dispatch_event(WindowEvent::PointerMoved {
        position: at(x4, y4),
    });
    w.dispatch_event(WindowEvent::PointerReleased {
        position: at(x4, y4),
        button,
    });
    assert_eq!(log.borrow().last().unwrap(), "reorder 1 4");

    // Past the last tile: the place is clamped before the plus tile (the plus tile is at 5, the last place is 4).
    let (x3, y3) = mid(3);
    let (xp, yp) = mid(5);
    w.dispatch_event(WindowEvent::PointerMoved {
        position: at(x3, y3),
    });
    w.dispatch_event(WindowEvent::PointerPressed {
        position: at(x3, y3),
        button,
    });
    w.dispatch_event(WindowEvent::PointerMoved {
        position: at(x3, y3 + 30.0),
    });
    w.dispatch_event(WindowEvent::PointerMoved {
        position: at(xp, yp),
    });
    w.dispatch_event(WindowEvent::PointerReleased {
        position: at(xp, yp),
        button,
    });
    assert_eq!(log.borrow().last().unwrap(), "reorder 3 4");

    // Dragged and let go over its own place: nothing is sent, and the site is not opened.
    let count = log_len();
    w.dispatch_event(WindowEvent::PointerMoved {
        position: at(x3, y3),
    });
    w.dispatch_event(WindowEvent::PointerPressed {
        position: at(x3, y3),
        button,
    });
    w.dispatch_event(WindowEvent::PointerMoved {
        position: at(x3 + 15.0, y3 - 8.0),
    });
    w.dispatch_event(WindowEvent::PointerReleased {
        position: at(x3 + 15.0, y3 - 8.0),
        button,
    });
    assert_eq!(log_len(), count);

    // The plus tile does not drag: a press and a move over it sends nothing.
    w.dispatch_event(WindowEvent::PointerMoved {
        position: at(xp, yp),
    });
    w.dispatch_event(WindowEvent::PointerPressed {
        position: at(xp, yp),
        button,
    });
    w.dispatch_event(WindowEvent::PointerMoved {
        position: at(x0, y0),
    });
    w.dispatch_event(WindowEvent::PointerReleased {
        position: at(x0, y0),
        button,
    });
    assert!(log.borrow().iter().all(|e| !e.starts_with("reorder 5")));
    assert!(app.get_newtab_adding() || log_len() >= count);
}

/// The settings' wallpaper picker draws with its pictures (smoke: it must not break the settings page).
#[test]
fn the_settings_draw_with_the_wallpaper_picker() {
    let app = window(0, 900, 640, false, 0, false);
    app.global::<crate::Motion>().set_reduce(true);
    app.set_settings_open(true);
    let one = |c: u8| crate::NewThumb {
        has: true,
        img: slint::Image::from_rgba8(slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(
            8 + c as u32,
            6,
        )),
    };
    let none = crate::NewThumb {
        has: false,
        img: Default::default(),
    };
    app.set_newtab_thumbs(slint::ModelRc::new(slint::VecModel::from(vec![
        none.clone(),
        none.clone(),
        none.clone(),
        none,
        one(1),
        one(2),
        one(3),
        one(4),
    ])));
    app.set_newtab_preview(one(5));
    app.set_newtab_background(5);
    save_png("settings-newtab", &app);
}

/// The default (8 sites and the plus tile) lays out four in a row, 4 + 4 + 1, and the last tile (the plus) is where
/// the page's own rule puts it; twelve sites and the plus tile are six in a row.
#[test]
fn nine_tiles_are_four_in_a_row_and_thirteen_are_six() {
    for (n, per_row, width) in [(9usize, 4usize, 900u32), (13, 6, 1300)] {
        let app = window(0, width, 560, false, 0, false);
        app.global::<crate::Motion>().set_reduce(true);
        let tile = |i: usize| crate::NewTile {
            url: format!("https://s{i}.test/").into(),
            label: format!("s{i}.test").into(),
            host: format!("s{i}.test").into(),
            has_icon: false,
            icon: Default::default(),
            letter: "S".into(),
            tint: slint::Color::from_rgb_u8(40, 90, 140),
            kind: if i + 1 == n { 2 } else { 0 },
        };
        app.set_newtab_open(true);
        app.set_newtab_tiles(slint::ModelRc::new(slint::VecModel::from(
            (0..n).map(tile).collect::<Vec<_>>(),
        )));
        let (x, y) = tile_origin(&app, n - 1, n);
        let (x0, y0) = tile_origin(&app, 0, n);
        assert_eq!(((x - x0) / 120.0).round() as usize, (n - 1) % per_row);
        assert_eq!(((y - y0) / 103.0).round() as usize, (n - 1) / per_row);
        let w = app.window();
        let position = slint::LogicalPosition::new(x + 50.0, y + 40.0);
        let button = slint::platform::PointerEventButton::Left;
        use slint::platform::WindowEvent;
        w.dispatch_event(WindowEvent::PointerMoved { position });
        w.dispatch_event(WindowEvent::PointerPressed { position, button });
        w.dispatch_event(WindowEvent::PointerReleased { position, button });
        assert!(
            app.get_newtab_adding(),
            "{n} tiles: the plus tile is under the click"
        );
        save_png(&format!("newtab-{n}-tiles"), &app);
    }
}

/// The window's change handlers run, as they do at its next frame.
fn pump() {
    slint::platform::update_timers_and_animations();
}

fn press_key(app: &crate::AppWindow, text: slint::SharedString) {
    use slint::platform::WindowEvent;
    let w = app.window();
    w.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    w.dispatch_event(WindowEvent::KeyReleased { text });
}

/// The window with `git` typed into its address field, on a page at `https://a.test/`.
fn typed_git() -> crate::AppWindow {
    let app = window(1, 1280, 800, false, 0, false);
    app.set_url("https://a.test/".into());
    pump();
    app.invoke_focus_address();
    pump();
    for c in ["g", "i", "t"] {
        press_key(&app, c.into());
    }
    pump();
    assert!(app.get_address_focused());
    assert_eq!(app.get_draft(), "git", "typed over the address");
    app
}

/// Another app takes the keys, as an Alt+Tab or a page that calls `focus()` does.
fn window_loses_the_keys(app: &crate::AppWindow) {
    app.window()
        .dispatch_event(slint::platform::WindowEvent::WindowActiveChanged(false));
    pump();
    assert!(!app.get_address_focused());
}

/// Text typed in the address field was dropped when the window lost the keys (an Alt+Tab, a page that took them).
#[test]
fn typed_address_text_stays_when_the_window_loses_the_keys() {
    let app = typed_git();
    window_loses_the_keys(&app);
    assert_eq!(app.get_draft(), "git", "kept while another app is in front");
    // The page goes on loading meanwhile, and its address changes.
    app.set_url("https://a.test/home".into());
    pump();
    assert_eq!(app.get_draft(), "git", "kept when the address changes");
    app.window()
        .dispatch_event(slint::platform::WindowEvent::WindowActiveChanged(true));
    pump();
    assert!(app.get_address_focused());
    press_key(&app, "h".into());
    pump();
    assert_eq!(app.get_draft(), "gith", "the next letter goes after it");
}

/// An Enter that was refused (an address that may not open) leaves the text to correct, over an Alt+Tab too. Nothing
/// takes the text here: no `submit` handler is set.
#[test]
fn refused_address_text_stays_when_the_window_loses_the_keys() {
    let app = typed_git();
    press_key(&app, slint::platform::Key::Return.into());
    pump();
    assert!(app.get_address_focused());
    assert_eq!(app.get_draft(), "git", "refused, still there");
    window_loses_the_keys(&app);
    assert_eq!(app.get_draft(), "git", "kept while another app is in front");
}

/// The explicit ends show the page's address: a click on the page (`blur-address`), Escape, another tab
/// (`show-address`), with the keys in the field or after the window lost them.
#[test]
fn a_page_click_escape_and_a_tab_switch_drop_typed_address_text() {
    use slint::platform::Key;
    for lost in [false, true] {
        let start = || {
            let app = typed_git();
            if lost {
                window_loses_the_keys(&app);
            }
            app
        };
        let app = start();
        app.invoke_blur_address();
        pump();
        assert_eq!(app.get_draft(), "https://a.test/", "a page click ({lost})");
        let app = start();
        app.invoke_show_address();
        pump();
        assert_eq!(app.get_draft(), "https://a.test/", "a tab switch ({lost})");
    }
    let app = typed_git();
    press_key(&app, Key::Escape.into());
    pump();
    assert_eq!(app.get_draft(), "https://a.test/", "Escape");
    // Nothing typed since: the field follows the page again.
    window_loses_the_keys(&app);
    app.set_url("https://a.test/b".into());
    pump();
    assert_eq!(app.get_draft(), "https://a.test/b");
}

/// The window's syncs leave typed text alone while the window is without the keys, and a new tab whose page came up
/// (`HoldAddress`) does not select it. Keys that only move inside the window drop it.
#[test]
fn typed_address_text_is_held_against_syncs_and_dropped_inside_the_window() {
    let app = typed_git();
    app.set_keys_away(true);
    window_loses_the_keys(&app);
    crate::address_left(&app);
    // The sync that follows `address-blurred`.
    crate::show_page_address(&app, "https://a.test/");
    assert!(crate::address_held(&app));
    assert_eq!(app.get_draft(), "git", "the window lost the keys");
    app.invoke_hold_address();
    app.set_keys_away(false);
    app.window()
        .dispatch_event(slint::platform::WindowEvent::WindowActiveChanged(true));
    pump();
    press_key(&app, "h".into());
    assert_eq!(app.get_draft(), "gith", "held, not selected");
    // Ctrl+L and a new tab still select it all.
    app.invoke_focus_address();
    press_key(&app, "x".into());
    assert_eq!(app.get_draft(), "x");
    // The downloads page takes the keys inside the window.
    app.invoke_focus_downloads();
    pump();
    assert!(!app.get_address_focused());
    crate::address_left(&app);
    assert!(!crate::address_held(&app));
    assert_eq!(app.get_draft(), "https://a.test/");
    // The syncs show the page's address again, before the field's own `changed url` runs.
    app.set_url("https://a.test/next".into());
    crate::show_page_address(&app, "https://a.test/next");
    assert_eq!(app.get_draft(), "https://a.test/next");
}

/// Round H1: the whole window as pictures, for people to look at. Set `FB_LOOK_SHOT_DIR`; without it this only checks
/// that every state draws. States: sidebar open, collapsed rail, small window, dark and light, Forward hidden or shown,
/// loading (Stop) and the address pill in focus.
#[test]
fn h1_window_pictures() {
    let palettes = [
        ("dark", fb_theme::look::Palette::dark(), true),
        ("light", fb_theme::look::Palette::light(), false),
    ];
    for (tone, pal, dark) in palettes {
        crate::look::apply_theme(&pal, dark, false);
        for (w, h) in [(1280u32, 800u32), (900, 600)] {
            for collapsed in [false, true] {
                let app = window(1, w, h, collapsed, 2, true);
                crate::look::join(&app, &app);
                app.set_url("https://example.com/notes".into());
                app.set_security(1);
                app.set_can_star(true);
                let name = format!(
                    "h1-{tone}-{w}x{h}{}",
                    if collapsed { "-collapsed" } else { "" }
                );
                save_png(&name, &app);
                if !collapsed {
                    app.set_can_forward(false);
                    app.set_loading(true);
                    save_png(&format!("{name}-loading-nofwd"), &app);
                    // A click on the pill: it has the keys, widens over the page and the tools step aside.
                    let before = app.get_layout_facts();
                    app.invoke_focus_address();
                    std::thread::sleep(std::time::Duration::from_millis(200));
                    slint::platform::update_timers_and_animations();
                    let after = app.get_layout_facts();
                    assert!(
                        app.get_address_focused(),
                        "{name}: the address has the keys"
                    );
                    assert!(
                        after.field_w > before.field_w + 40.0,
                        "{name}: the pill widens on focus ({} to {})",
                        before.field_w,
                        after.field_w
                    );
                    save_png(&format!("{name}-address-focus"), &app);
                }
            }
        }
    }
}

/// Round H2: the window in each theme, with an accent and a tint, and the settings page with the pickers, as pictures.
/// Set `FB_LOOK_SHOT_DIR`. The page area is empty here (no engine), so only the chrome is shown.
#[test]
fn h2_theme_pictures() {
    use fb_theme::custom::{self, Custom, Tint};
    use fb_theme::look::Appearance;
    let themes = [
        Appearance::Dark,
        Appearance::Oled,
        Appearance::Light,
        Appearance::Cream,
        Appearance::Noctua,
    ];
    let show = |name: &str, l: &fb_theme::look::Look, w: u32, h: u32| {
        crate::look::apply_theme(&l.palette, l.dark, false);
        let app = window(1, w, h, false, 2, true);
        crate::look::join(&app, &app);
        app.set_url("https://example.com/notes".into());
        app.set_security(1);
        app.set_can_star(true);
        save_png(&format!("h2-{name}-{w}x{h}"), &app);
    };
    for a in themes {
        for (w, h) in [(1280u32, 800u32), (900, 600)] {
            show(a.word(), &a.resolve(), w, h);
        }
    }
    // An accent and a tint on top of a theme.
    let with = |a: Appearance, c: Custom| {
        let mut l = a.resolve();
        l.palette = custom::apply(l.palette, l.dark, &c);
        l
    };
    let green = Custom {
        accent: Some([0x3d, 0x8b, 0xfd]),
        tint: Tint::Green,
        strength: 0.8,
    };
    show(
        "dark-blue-accent-green-tint",
        &with(Appearance::Dark, green),
        1280,
        800,
    );
    let rose = Custom {
        accent: Some([0xe8, 0x5c, 0xa8]),
        tint: Tint::Rose,
        strength: 0.8,
    };
    show(
        "light-pink-accent-rose-tint",
        &with(Appearance::Light, rose),
        1280,
        800,
    );
    let purple = Custom {
        tint: Tint::Purple,
        strength: 1.0,
        ..Custom::new()
    };
    show(
        "oled-purple-tint",
        &with(Appearance::Oled, purple),
        1280,
        800,
    );
    let yellow = Custom {
        accent: Some([0xe8, 0xc5, 0x2c]),
        ..Custom::new()
    };
    show(
        "noctua-yellow-accent",
        &with(Appearance::Noctua, yellow),
        1280,
        800,
    );
    crate::look::apply_theme(&Appearance::Dark.resolve().palette, true, false);
}

/// Round H2: the settings page with the theme tiles and the pickers, in dark and light, at 900x600 and 760x640.
#[test]
fn h2_settings_pictures() {
    use fb_theme::look::Appearance;
    let _ = slint::platform::set_platform(Box::new(Headless));
    let dir = tempfile::tempdir().unwrap();
    for (tone, a, dark) in [
        ("dark", Appearance::Dark, true),
        ("light", Appearance::Light, false),
        ("cream", Appearance::Cream, false),
    ] {
        let mut t = crate::theme_glue::ThemeUi::new_with(dir.path(), Some(true));
        t.appearance = a;
        t.custom.accent = Some([0x3d, 0x8b, 0xfd]);
        t.custom.tint = fb_theme::custom::Tint::Cool;
        t.accent_text = "#3d8bfd".into();
        let l = t.look();
        crate::look::apply_theme(&l.palette, dark, false);
        for (w, h) in [(900u32, 600u32), (760, 640), (900, 1250)] {
            let s = crate::SettingsDemo::new().expect("settings");
            crate::look::join(&s, &crate::AppWindow::new().unwrap());
            crate::theme_glue::show_pickers(
                &slint::ComponentHandle::global::<crate::Appear>(&s),
                &t,
            );
            s.set_appearance(a.index());
            s.window().set_size(slint::PhysicalSize::new(w, h));
            s.show().expect("shown");
            settle();
            let shot = s.window().take_snapshot().expect("a snapshot");
            assert!(shot.as_bytes().chunks(4).filter(|p| p[3] != 0).count() > 10_000);
            if let Ok(d) = std::env::var("FB_LOOK_SHOT_DIR") {
                let path = std::path::Path::new(&d).join(format!("h2-settings-{tone}-{w}x{h}.png"));
                let file = std::fs::File::create(path).expect("png file");
                let mut enc =
                    png::Encoder::new(std::io::BufWriter::new(file), shot.width(), shot.height());
                enc.set_color(png::ColorType::Rgba);
                enc.set_depth(png::BitDepth::Eight);
                enc.write_header()
                    .unwrap()
                    .write_image_data(shot.as_bytes())
                    .unwrap();
            }
        }
    }
}

/// The real window with the settings page open at `section`, filled with sample data (the pickers, a custom sun place,
/// the new tab's pictures and the toolbar's tools).
pub(crate) fn h3_settings_window(
    t: &crate::theme_glue::ThemeUi,
    w: u32,
    h: u32,
    section: i32,
) -> crate::AppWindow {
    let app = window(1, w, h, false, 2, true);
    crate::look::join(&app, &app);
    app.global::<crate::Motion>().set_reduce(true);
    app.global::<crate::SettingsFind>()
        .on_hit(|t, q| crate::settings_find::hit(&t, &q));
    crate::theme_glue::show_pickers(&app.global::<crate::Appear>(), t);
    app.set_appearance(t.appearance.index());
    app.set_sun_custom("Custom (59.91, 10.75)".into());
    app.set_sun_place(12);
    app.set_start_custom(true);
    app.set_start_address("example.com".into());
    app.set_start_letter("E".into());
    app.set_start_icon(2);
    app.set_newtab_hidden(2);
    app.set_newtab_line("Your picture: holiday.jpg".into());
    fill_newtab_thumbs(&app);
    app.set_newtab_background(6);
    let tool = |title: &str, line: &str, kind: i32, locked: bool| crate::ToolbarItem {
        title: title.into(),
        line: line.into(),
        on: true,
        locked,
        kind,
        has_icon: false,
        icon: Default::default(),
    };
    app.set_toolbar_items(slint::ModelRc::new(slint::VecModel::from(vec![
        tool("Downloads", "The list of files you fetched.", 1, false),
        tool(
            "Terminal",
            "A shell and the AI tools, under the page.",
            2,
            false,
        ),
        tool("Bitwarden", "Password manager (an extension).", 0, false),
        tool("Settings", "Always in the toolbar.", 3, true),
    ])));
    app.set_settings_open(true);
    app.set_settings_sub(section);
    app
}

/// The wallpaper picker's pictures, drawn as the app draws them (the four drawn backgrounds), so the New tab section
/// shows what Max sees.
fn fill_newtab_thumbs(app: &crate::AppWindow) {
    use crate::newtab_art::Kind::*;
    let pal = crate::newtab_art::Palette {
        ground: [23, 23, 23],
        ink: [222, 218, 207],
        accent: [254, 143, 52],
    };
    let thumb = |kind: Option<crate::newtab_art::Kind>, w: u32, h: u32| match kind {
        Some(k) => {
            let f = crate::newtab_art::render(k, w, h, crate::newtab_art::STILL_STEP, &pal)
                .expect("a frame");
            crate::NewThumb {
                has: true,
                img: slint::Image::from_rgba8(
                    slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
                        &f.pixels, f.width, f.height,
                    ),
                ),
            }
        }
        None => crate::NewThumb {
            has: false,
            img: Default::default(),
        },
    };
    let none = || thumb(None, 1, 1);
    let list = vec![
        none(),
        none(),
        none(),
        none(),
        thumb(Some(Aurora), 176, 52),
        thumb(Some(Stars), 176, 52),
        thumb(Some(Waves), 176, 52),
        thumb(Some(Dots), 176, 52),
    ];
    app.set_newtab_thumbs(slint::ModelRc::new(slint::VecModel::from(list)));
    app.set_newtab_preview(thumb(Some(Waves), 192, 130));
}

/// The pictures of the calm cards (2026-12-21): the two pages beside the list, top and foot, and searches
/// with one hit.
fn cards_pictures(t: &crate::theme_glue::ThemeUi, tone: &str, w: u32, h: u32) {
    let name = |n: &str| format!("h3-{tone}-{w}x{h}-{n}");
    let down = |app: &crate::AppWindow, n: &str| {
        settle();
        let page_h = app.get_layout_facts().page_h;
        app.set_settings_scroll_y(-(app.get_settings_content_h() - page_h).max(0.0));
        save_png(&name(n), app);
    };
    for web in [false, true] {
        let app = h3_settings_window(t, w, h, 3);
        app.set_newtab_web(web);
        app.set_newtab_widgets(3);
        save_png(&name(if web { "newtab-web" } else { "newtab-plain" }), &app);
        down(
            &app,
            if web {
                "newtab-web-foot"
            } else {
                "newtab-plain-foot"
            },
        );
    }
    let app = h3_settings_window(t, w, h, 0);
    app.set_settings_query("page zoom".into());
    app.global::<crate::SettingsSections>()
        .set_zoom_chosen(crate::site_zoom::CHOICES.len() as i32);
    app.global::<crate::SettingsSections>()
        .set_zoom_extra("130%".into());
    save_png(&name("find-zoom"), &app);
    app.set_settings_zoom_open(true);
    save_png(&name("find-zoom-open"), &app);
    let app = h3_settings_window(t, w, h, 0);
    down(&app, "look-foot");
    for (q, n) in [("price", "find-price"), ("cookies", "find-clear")] {
        let app = h3_settings_window(t, w, h, 1);
        app.set_newtab_web(true);
        app.set_settings_query(q.into());
        save_png(&name(n), &app);
    }
    let app = h3_settings_window(t, w, h, 0);
    app.set_settings_open(false);
    app.set_shield_open(true);
    app.set_shield_site("example.com".into());
    app.set_shield_site_on(true);
    app.set_shield_all_on(true);
    app.set_shield_count(12);
    app.set_shield_lists("2 lists, checked today.".into());
    app.set_shield_about("Flare Browser".into());
    app.set_shield_notice(
        "Ad blocking uses adblock-rust, unmodified, under the Mozilla Public License 2.0. Its source is on GitHub."
            .into(),
    );
    app.set_shield_credits(slint::ModelRc::new(slint::VecModel::from(vec![
        "EasyList authors".into(),
        "uBlock Origin authors".into(),
    ])));
    save_png(&name("s5-shield"), &app);
    crate::look::set_private(&app, true);
    app.invoke_shield_show_clear();
    save_png(&name("s5-shield-private"), &app);
    crate::look::set_private(&app, false);
    let clear = app.global::<crate::ClearData>();
    clear.set_history(true);
    clear.set_cache(true);
    clear.set_can(true);
    app.invoke_shield_show_clear();
    save_png(&name("s5-clear"), &app);
    clear.set_range(3);
    clear.set_confirm(true);
    let asks = |range, picks| {
        let form = crate::shell::ClearForm {
            range,
            picks,
            confirm: true,
            ..Default::default()
        };
        slint::SharedString::from(form.note())
    };
    clear.set_note(asks(3, [true, false, true, false]));
    save_png(&name("s5-clear-ask"), &app);
    assert!(
        app.get_shield_clear_top() < 300.0,
        "the key shows the group ({})",
        app.get_shield_clear_top()
    );
    app.set_settings_credits_open(true);
    save_png(&name("s5-shield-credits"), &app);
    // The credits' wrapped height is worked out from their length: seen on the narrowest page too.
    let narrow = h3_settings_window(t, 560, 1100, 0);
    narrow.set_settings_open(false);
    narrow.set_shield_open(true);
    narrow.set_shield_site("example.com".into());
    narrow.set_shield_notice(app.get_shield_notice());
    narrow.set_shield_credits(app.get_shield_credits());
    narrow.set_shield_lists(app.get_shield_lists());
    let clear = narrow.global::<crate::ClearData>();
    clear.set_history(true);
    clear.set_can(true);
    clear.set_confirm(true);
    clear.set_cookies(true);
    clear.set_cache(true);
    clear.set_downloads(true);
    clear.set_note(asks(2, [true; 4]));
    narrow.invoke_shield_show_clear();
    save_png(&name("s5-clear-narrow"), &narrow);
    narrow.invoke_shield_scroll_to_end();
    narrow.set_settings_credits_open(true);
    save_png(&name("s5-shield-credits-narrow"), &narrow);
    let app = h3_settings_window(t, w, h, 0);
    app.set_settings_open(false);
    app.set_extensions_open(true);
    app.set_ext_rows(slint::ModelRc::new(slint::VecModel::from(vec![
        crate::ExtRowItem {
            name: "Bitwarden".into(),
            version: "2026.1.0".into(),
            enabled: true,
            pinned: true,
            has_action: true,
            has_options: true,
            permissions: "Can use: storage, tabs, every site".into(),
            source: "Chrome Web Store".into(),
            has_icon: false,
            icon: Default::default(),
        },
    ])));
    save_png(&name("s6-extensions"), &app);
    let rows = app.get_layout_facts().ext_switch_right;
    crate::look::set_private(&app, true);
    app.set_ext_store_on(true);
    save_png(&name("s6-extensions-private"), &app);
    assert_eq!(app.get_layout_facts().ext_switch_right, rows);
}

/// The new tab's icon tiles: eight in a row, two rows of four on a narrow page, and without the site's own (the
/// default page). Pictures for the eye.
#[test]
fn the_new_tab_icon_tiles_draw() {
    let _ = slint::platform::set_platform(Box::new(Headless));
    let dir = tempfile::tempdir().unwrap();
    let t = crate::theme_glue::ThemeUi::new_with(dir.path(), Some(true));
    crate::look::apply_theme(&t.look().palette, true, false);
    for (w, high) in [(1280, 64.0), (640, 136.0)] {
        for own in [true, false] {
            let app = h3_settings_window(&t, w, 700, 3);
            app.set_start_custom(own);
            app.set_start_icon(if own { 0 } else { 2 });
            settle();
            assert_eq!(app.get_start_icon_h(), high, "{w} {own}");
            save_png(&format!("start-icons-{w}-{own}"), &app);
        }
    }
}

/// In a window too small for the whole group, the question brings its buttons into view.
#[test]
fn the_clear_question_keeps_its_buttons_in_view() {
    let _ = slint::platform::set_platform(Box::new(Headless));
    let dir = tempfile::tempdir().unwrap();
    let t = crate::theme_glue::ThemeUi::new_with(dir.path(), Some(true));
    crate::look::apply_theme(&t.look().palette, true, false);
    let app = h3_settings_window(&t, 560, 400, 0);
    app.set_settings_open(false);
    app.set_shield_open(true);
    let clear = app.global::<crate::ClearData>();
    clear.set_history(true);
    clear.set_can(true);
    app.invoke_shield_show_clear();
    settle();
    assert!(app.get_shield_clear_foot() > 0.0, "it does not fit");
    clear.set_confirm(true);
    clear.set_note("Delete history from the last hour? This cannot be undone.".into());
    save_png("clear-ask-small", &app);
    settle();
    let foot = app.get_shield_clear_foot();
    assert!((-40.0..=0.0).contains(&foot), "{foot}");
}

/// Round H3: the settings page inside the real window, every section, as pictures (the harness that looks at it).
/// Set `FB_LOOK_SHOT_DIR`. Each long section is drawn in steps down its scroll. `FB_H3_SECTION` keeps one section,
/// `FB_H3_FAST` one size.
#[test]
fn h3_settings_pictures() {
    use fb_theme::look::Appearance;
    let _ = slint::platform::set_platform(Box::new(Headless));
    let dir = tempfile::tempdir().unwrap();
    let only: Option<i32> = std::env::var("FB_H3_SECTION")
        .ok()
        .and_then(|v| v.parse().ok());
    let sizes: Vec<(u32, u32)> = if std::env::var("FB_H3_FAST").is_ok() {
        vec![(1280, 800)]
    } else {
        vec![(1280, 800), (900, 600)]
    };
    for (tone, a, dark) in [
        ("dark", Appearance::Dark, true),
        ("light", Appearance::Light, false),
    ] {
        let mut t = crate::theme_glue::ThemeUi::new_with(dir.path(), Some(true));
        t.appearance = a;
        // A red accent, so what takes the accent is easy to tell from what does not.
        t.custom.accent = fb_theme::custom::parse_hex("#f04f4f");
        let l = t.look();
        crate::look::apply_theme(&l.palette, dark, false);
        for (w, h) in sizes.iter().copied() {
            for section in 0..crate::settings_nav::SECTIONS.len() as i32 {
                if only.is_some_and(|o| o != section) || crate::settings_nav::is_page(section) {
                    continue;
                }
                let app = h3_settings_window(&t, w, h, section);
                let name = format!("h3-{tone}-{w}x{h}-s{section}");
                save_png(&name, &app);
                let page_h = app.get_layout_facts().page_h;
                let total = app.get_settings_content_h();
                let (mut y, mut k) = (0.0f32, 1);
                while y < total - page_h && k < 8 {
                    y = (y + page_h - 90.0).min(total - page_h);
                    app.set_settings_scroll_y(-y);
                    save_png(&format!("{name}-down{k}"), &app);
                    k += 1;
                }
            }
            if only.is_some() {
                continue;
            }
            cards_pictures(&t, tone, w, h);
            // The place list open, the search, and a narrow window (the list across the top).
            let app = h3_settings_window(&t, w, h, 0);
            app.set_settings_place_open(true);
            app.set_settings_scroll_y(-(app.get_layout_facts().page_h * 0.28));
            save_png(&format!("h3-{tone}-{w}x{h}-place-open"), &app);
            for (q, n) in [
                ("ai", "search-ai"),
                ("colour", "search-colour"),
                ("zzz", "search-none"),
            ] {
                let app = h3_settings_window(&t, w, h, 3);
                app.set_settings_query(q.into());
                save_png(&format!("h3-{tone}-{w}x{h}-{n}"), &app);
            }
        }
        for section in [0, 3, 7] {
            let app = h3_settings_window(&t, 560, 560, section);
            assert!(app.get_settings_across(), "a narrow window lists across");
            save_png(&format!("h3-{tone}-560x560-s{section}"), &app);
        }
    }
}

/// Round H3: the list's number of the section in front, whichever page draws it, and the boxes the e2e reads that
/// only exist (have a size) in their own section.
#[test]
fn the_settings_list_names_its_sections_and_the_boxes_follow_them() {
    use crate::settings_nav as nav;
    let dir = tempfile::tempdir().unwrap();
    let t = crate::theme_glue::ThemeUi::new_with(dir.path(), Some(true));
    let app = h3_settings_window(&t, 1280, 800, nav::TERMINAL);
    assert_eq!(app.get_settings_current(), nav::TERMINAL);
    assert!(app.get_settings_any());
    app.set_settings_sub(nav::LAYOUT);
    assert_eq!(app.get_settings_current(), nav::LAYOUT);
    // Only the Layout section gives the toolbar's boxes a size; no other section does.
    settle();
    assert!(app.get_settings_content_h() > 100.0);
    app.set_settings_open(false);
    app.set_shield_open(true);
    assert_eq!(app.get_settings_current(), nav::SHIELD);
    assert!(app.get_settings_any());
    app.set_shield_open(false);
    app.set_extensions_open(true);
    assert_eq!(app.get_settings_current(), nav::EXTENSIONS);
}

/// Settings > Advanced > Default browser: the button has a box only when there is something to choose, inside the page
/// at each size, and a search finds the row. (Pictures under `FB_LOOK_SHOT_DIR`.)
#[test]
fn the_default_browser_row_has_its_button_only_when_registered() {
    use fb_win::default_browser::Status;
    let _ = slint::platform::set_platform(Box::new(Headless));
    let dir = tempfile::tempdir().unwrap();
    for (tone, look) in [
        ("dark", fb_theme::look::Appearance::Dark),
        ("light", fb_theme::look::Appearance::Light),
    ] {
        let mut t = crate::theme_glue::ThemeUi::new_with(dir.path(), Some(true));
        t.appearance = look;
        let l = t.look();
        crate::look::apply_theme(&l.palette, tone == "dark", false);
        for (w, h) in [(1280u32, 800u32), (560, 560)] {
            let app = h3_settings_window(&t, w, h, crate::settings_nav::ADVANCED);
            let mut tall = Vec::new();
            for (name, status) in [
                ("not-installed", Status::NotInstalled),
                ("registered", Status::Registered),
                ("default", Status::Default),
            ] {
                crate::default_glue::show(&app, Some(status), false);
                save_png(&format!("default-{tone}-{w}x{h}-{name}"), &app);
                let (x, wide) = (app.get_default_open_x(), app.get_default_open_w());
                assert_eq!(wide > 0.0, status == Status::Registered, "{name}");
                assert!(
                    x + wide <= w as f32,
                    "{name}: the button ends at {}",
                    x + wide
                );
                if wide > 0.0 {
                    // Beside the text on a wide page, under it on a narrow one.
                    let list = app.get_layout_facts().page_x;
                    assert_eq!(x > list + 200.0, w > 600, "{name}: the button at {x}");
                }
                tall.push(app.get_settings_content_h());
            }
            crate::default_glue::show(&app, Some(Status::Registered), true);
            save_png(&format!("default-{tone}-{w}x{h}-failed"), &app);
            crate::default_glue::show(&app, Some(Status::Registered), false);
            for query in [
                "make default browser",
                "set as default",
                "change my browser",
                "default browser",
            ] {
                app.set_settings_query(query.into());
                save_png(&format!("default-{tone}-{w}x{h}-search"), &app);
                assert!(
                    app.get_default_open_w() > 0.0 && app.get_settings_content_h() < tall[1],
                    "{query}"
                );
            }
            app.set_settings_query("backups".into());
            save_png(&format!("default-{tone}-{w}x{h}-files"), &app);
            assert_eq!(app.get_default_open_w(), 0.0, "another search hides it");
        }
    }
}

/// Round H3: every section of the settings page fits its column (nothing wider than the page), and a long one
/// scrolls: its content is taller than the page only when it has to be.
#[test]
fn every_settings_section_lays_out_inside_its_page() {
    let dir = tempfile::tempdir().unwrap();
    let t = crate::theme_glue::ThemeUi::new_with(dir.path(), Some(true));
    for (w, h) in [(1280u32, 800u32), (900, 600), (560, 560)] {
        for section in 0..crate::settings_nav::SECTIONS.len() as i32 {
            if crate::settings_nav::is_page(section) {
                continue;
            }
            let app = h3_settings_window(&t, w, h, section);
            settle();
            let f = app.get_layout_facts();
            let total = app.get_settings_content_h();
            assert!(
                total > 150.0 && total < 3000.0,
                "{w}x{h} section {section}: content {total} tall (page {})",
                f.page_h
            );
            // The close button stays inside the window.
            assert!(
                f.head_close_right <= w as f32 + SLACK,
                "{w}x{h} section {section}: the close button ends at {}",
                f.head_close_right
            );
        }
    }
}

/// Gives the setup its drawn ground, as `setup_glue.rs` does (the frame for the window's size and colours).
fn m3_ground(app: &crate::AppWindow, w: u32, h: u32, step: u32) {
    use slint::ComponentHandle;
    let t = app.global::<crate::Theme>();
    let c = |c: slint::Color| [c.red(), c.green(), c.blue()];
    let pal = crate::newtab_art::Palette {
        ground: c(t.get_ground()),
        ink: c(t.get_text()),
        accent: c(t.get_accent()),
    };
    let mut px = vec![0u8; w as usize * h as usize * 4];
    assert!(crate::ambient::Mesh::default().draw(w, h, u64::from(step) * 500, &pal, &mut px));
    app.set_setup_art(slint::Image::from_rgba8(slint::SharedPixelBuffer::<
        slint::Rgba8Pixel,
    >::clone_from_slice(&px, w, h)));
    app.set_setup_has_art(true);
}

/// A setup window in `a`'s colours.
fn m3_window(
    a: fb_theme::look::Appearance,
    w: u32,
    h: u32,
    dir: &std::path::Path,
) -> crate::AppWindow {
    use slint::ComponentHandle;
    let mut t = crate::theme_glue::ThemeUi::new_with(dir, Some(true));
    t.appearance = a;
    let l = t.look();
    crate::look::apply_theme(&l.palette, l.dark, false);
    let app = window(1, w, h, false, 0, false);
    crate::look::join(&app, &app);
    app.global::<crate::Motion>().set_reduce(true);
    crate::theme_glue::show_pickers(&app.global::<crate::Appear>(), &t);
    app.set_appearance(a.index());
    app.set_window_look(1);
    m3_ground(&app, w, h, 6);
    app.set_setup_open(true);
    settle();
    app
}

/// Round M3: the first-run setup, full window, every step, in three themes at two sizes. Set `FB_LOOK_SHOT_DIR`. The
/// sidebar and the top row must be under it (the overlay is opaque), and the screen draws every step.
#[test]
fn m3_setup_pictures() {
    use fb_theme::look::Appearance;
    let dir = tempfile::tempdir().unwrap();
    for (tone, a) in [
        ("dark", Appearance::Dark),
        ("light", Appearance::Light),
        ("cream", Appearance::Cream),
    ] {
        for (w, h) in [(1280u32, 800u32), (900, 600)] {
            let app = m3_window(a, w, h, dir.path());
            for step in 0..5 {
                app.set_setup_step(step);
                save_png(&format!("m3-setup-{tone}-{w}x{h}-step{}", step + 1), &app);
            }
        }
    }
}

/// Round M3: a step change as five frames (0, 40, 80, 120, 150 ms), half size, in a contact sheet.
#[test]
fn m3_setup_transition_sheet() {
    use fb_theme::look::Appearance;
    let dir = tempfile::tempdir().unwrap();
    let half = |app: &crate::AppWindow| -> (Vec<u8>, usize, usize) {
        let shot = app.window().take_snapshot().expect("a snapshot");
        let (w, h) = (shot.width() as usize, shot.height() as usize);
        let b = shot.as_bytes();
        let (hw, hh) = (w / 2, h / 2);
        let mut out = vec![0u8; hw * hh * 4];
        for y in 0..hh {
            for x in 0..hw {
                for k in 0..4 {
                    let at = |dx: usize, dy: usize| {
                        u32::from(b[((2 * y + dy) * w + 2 * x + dx) * 4 + k])
                    };
                    out[(y * hw + x) * 4 + k] =
                        ((at(0, 0) + at(1, 0) + at(0, 1) + at(1, 1)) / 4) as u8;
                }
            }
        }
        (out, hw, hh)
    };
    for (tone, a) in [("dark", Appearance::Dark), ("light", Appearance::Light)] {
        let app = m3_window(a, 1280, 800, dir.path());
        for (from, to) in [(0, 1), (1, 2)] {
            app.set_setup_step(from);
            settle();
            app.global::<crate::Motion>().set_reduce(false);
            // 10 times slower, so a debug build's slow snapshots still land at 0, 40, 80, 120 and 150 ms of the real motion.
            app.global::<crate::Motion>().set_slow(10.0);
            let mut tiles = vec![half(&app)];
            let start = std::time::Instant::now();
            app.set_setup_step(to);
            for ms in [0u64, 40, 80, 120, 150] {
                let due = std::time::Duration::from_millis(ms * 10);
                if let Some(wait) = due.checked_sub(start.elapsed()) {
                    std::thread::sleep(wait);
                }
                slint::platform::update_timers_and_animations();
                tiles.push(half(&app));
            }
            app.global::<crate::Motion>().set_slow(1.0);
            m1_sheet(&format!("m3-transition-{tone}-{from}to{to}"), &tiles);
            // In flight the picture is neither the old step nor the new one.
            let end = {
                settle();
                half(&app)
            };
            let diff = |x: &(Vec<u8>, usize, usize), y: &(Vec<u8>, usize, usize)| {
                x.0.iter().zip(&y.0).filter(|(p, q)| p != q).count()
            };
            assert!(
                diff(&tiles[2], &tiles[0]) > 1000 && diff(&tiles[2], &end) > 1000,
                "{tone}: frame 2 is mid-way"
            );
            assert!(
                diff(&tiles[5], &end) < diff(&tiles[2], &end),
                "{tone}: it settles"
            );
            app.global::<crate::Motion>().set_reduce(true);
        }
    }
}

/// Round M3: the setup's keys and buttons work through Slint's own events: Enter goes on, Right and Left pick (the theme,
/// then the accent, then the layout), Backspace goes back, Esc skips, and Start browsing ends it.
#[test]
fn the_setup_screen_steps_picks_and_ends() {
    use slint::ComponentHandle;
    use slint::platform::{Key, WindowEvent};
    use std::cell::Cell;
    use std::rc::Rc;
    let dir = tempfile::tempdir().unwrap();
    let app = m3_window(fb_theme::look::Appearance::Dark, 1280, 800, dir.path());
    let (finished, skipped) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
    let (theme, look) = (Rc::new(Cell::new(-1)), Rc::new(Cell::new(-1)));
    {
        let f = finished.clone();
        app.on_setup_finish(move || f.set(f.get() + 1));
        let s = skipped.clone();
        app.on_setup_skip(move || s.set(s.get() + 1));
        let p = theme.clone();
        app.on_appearance_picked(move |i| p.set(i));
        let l = look.clone();
        app.on_window_look_picked(move |i| l.set(i));
    }
    app.invoke_focus_setup();
    let key = |k: Key| {
        let text: slint::SharedString = k.into();
        app.window()
            .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        app.window()
            .dispatch_event(WindowEvent::KeyReleased { text });
    };
    assert_eq!(app.get_setup_step(), 0);
    key(Key::Return);
    assert_eq!(app.get_setup_step(), 1, "Enter goes on");
    key(Key::RightArrow);
    assert_eq!(theme.get(), 1, "Right picks the next theme (OLED)");
    key(Key::DownArrow);
    assert_eq!(
        theme.get(),
        4,
        "Down is a row (four tiles) along from the first tile"
    );
    key(Key::Return);
    key(Key::Return);
    assert_eq!(app.get_setup_step(), 3);
    key(Key::RightArrow);
    assert_eq!(look.get(), 2, "Right picks the next layout");
    key(Key::Backspace);
    assert_eq!(app.get_setup_step(), 2, "Backspace goes back");
    key(Key::Return);
    key(Key::Return);
    assert_eq!((app.get_setup_step(), finished.get()), (4, 0));
    // Next is the big button at the right of the foot: a click on it is Start browsing here.
    let click = |x: f32, y: f32| {
        use slint::platform::PointerEventButton;
        let position = slint::LogicalPosition::new(x, y);
        app.window()
            .dispatch_event(WindowEvent::PointerMoved { position });
        app.window().dispatch_event(WindowEvent::PointerPressed {
            position,
            button: PointerEventButton::Left,
        });
        app.window().dispatch_event(WindowEvent::PointerReleased {
            position,
            button: PointerEventButton::Left,
        });
    };
    let (nx, ny) = (app.get_setup_next_x(), app.get_setup_next_y());
    click(nx, ny);
    assert_eq!(
        finished.get(),
        1,
        "a click on the foot's button is Start browsing"
    );
    key(Key::Escape);
    assert_eq!(skipped.get(), 1, "Esc skips");
    let (sx, sy) = (app.get_setup_skip_x(), app.get_setup_skip_y());
    click(sx, sy);
    assert_eq!(skipped.get(), 2, "the Skip button skips");
}

/// Saves any window's snapshot as a PNG under `FB_LOOK_SHOT_DIR`, laid over a mid grey so the corners of the
/// transparent card windows show. Returns the number of drawn pixels.
pub(crate) fn save_win(name: &str, w: &slint::Window) -> usize {
    settle();
    let shot = w.take_snapshot().expect("a snapshot");
    let (sw, sh) = (shot.width(), shot.height());
    let lit = shot.as_bytes().chunks(4).filter(|p| p[3] != 0).count();
    if let Ok(dir) = std::env::var("FB_LOOK_SHOT_DIR") {
        let mut out = Vec::with_capacity(shot.as_bytes().len());
        for p in shot.as_bytes().chunks(4) {
            let a = u32::from(p[3]);
            for (c, back) in p[..3].iter().zip([0x7au32, 0x80, 0x88]) {
                // The snapshot is premultiplied: colour + back x (1 - alpha).
                out.push((u32::from(*c) + back * (255 - a) / 255).min(255) as u8);
            }
            out.push(255);
        }
        let path = std::path::Path::new(&dir).join(format!("{name}.png"));
        let file = std::fs::File::create(path).expect("png file");
        let mut enc = png::Encoder::new(std::io::BufWriter::new(file), sw, sh);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.write_header()
            .expect("png header")
            .write_image_data(&out)
            .expect("png data");
    }
    lit
}

/// Round H5: every theme, drawn headless for people to look at: the window with tabs, the new tab page, Settings (Look),
/// the permission drawer, a context menu and a tooltip, and the separate windows (the centered bar with rows, the
/// downloads popup, the tab switcher, the crash card, the quick message bar). Set `FB_LOOK_SHOT_DIR`; `FB_H5_FAST`
/// keeps only Dark and Light.
#[test]
fn h5_every_theme_pictures() {
    use fb_theme::look::Appearance;
    let _ = slint::platform::set_platform(Box::new(Headless));
    let fast = std::env::var("FB_H5_FAST").is_ok();
    let dir = tempfile::tempdir().unwrap();
    let tile = |host: &str, letter: &str, r: u8| crate::NewTile {
        url: format!("https://{host}/").into(),
        label: host.into(),
        host: host.into(),
        has_icon: false,
        icon: Default::default(),
        letter: letter.into(),
        tint: slint::Color::from_rgb_u8(r, 90, 140),
        kind: 0,
    };
    let tiles: Vec<crate::NewTile> = [
        ("example.test", "E", 40),
        ("news.test", "N", 120),
        ("docs.test", "D", 80),
        ("maps.test", "M", 160),
    ]
    .into_iter()
    .map(|(h, l, r)| tile(h, l, r))
    .collect();
    let suggest = |title: &str, url: &str, tab: bool, selected: bool| {
        let [tp, th, tn] = crate::suggest_hit::split(title, "git");
        let [up, uh, un] = crate::suggest_hit::split(url, "git");
        crate::SuggestRow {
            title: title.into(),
            url: url.into(),
            bookmarked: !tab && !selected,
            selected,
            tab,
            has_icon: false,
            icon: Default::default(),
            letter: title[..1].into(),
            tint: slint::Color::from_rgb_u8(0x6e, 0x77, 0x81),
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
    let dl = |id: &str, file: &str, status: &str, f: f32, state: &str, failed: bool| {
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
    for a in [
        Appearance::Dark,
        Appearance::Oled,
        Appearance::Light,
        Appearance::Cream,
        Appearance::Noctua,
    ] {
        let tone = a.word();
        if fast && !matches!(a, Appearance::Dark | Appearance::Light) {
            continue;
        }
        let l = a.resolve();
        crate::look::apply_theme(&l.palette, l.dark, false);
        // The window with tabs and the new tab page.
        for (w, h) in [(1280u32, 800u32), (900, 600)] {
            let app = window(1, w, h, false, 2, true);
            crate::look::join(&app, &app);
            app.set_url("https://example.com/notes".into());
            app.set_security(1);
            app.set_can_star(true);
            save_png(&format!("h5-{tone}-{w}x{h}-main"), &app);
            app.set_newtab_open(true);
            app.set_url("".into());
            app.set_newtab_background(0);
            app.set_newtab_tiles(slint::ModelRc::new(slint::VecModel::from(tiles.clone())));
            save_png(&format!("h5-{tone}-{w}x{h}-newtab"), &app);
            // The permission drawer.
            app.set_newtab_open(false);
            app.global::<crate::Motion>().set_reduce(true);
            app.set_perm_site("meet.example".into());
            app.set_perm_letter("M".into());
            app.set_perm_text("wants to use your camera.".into());
            app.set_perm_more(1);
            app.set_perm_open(true);
            save_png(&format!("h5-{tone}-{w}x{h}-permission"), &app);
        }
        // A tooltip (the tab's menu is a window of its own, below).
        let app = window(1, 1280, 800, false, 2, true);
        crate::look::join(&app, &app);
        app.global::<crate::Motion>().set_reduce(true);
        app.set_tip_text("Back (Alt+Left)".into());
        app.set_tip_x(40.0);
        app.set_tip_y(44.0);
        app.set_tip_side(0);
        app.set_tip_shown(true);
        save_png(&format!("h5-{tone}-tooltip"), &app);
        // Settings, Look and the other sections.
        let mut t = crate::theme_glue::ThemeUi::new_with(dir.path(), Some(true));
        t.appearance = a;
        for (w, h) in [(1280u32, 800u32), (900, 600)] {
            let app = h3_settings_window(&t, w, h, 0);
            save_png(&format!("h5-{tone}-{w}x{h}-settings-look"), &app);
        }
        for section in [1, 3, 9] {
            let app = h3_settings_window(&t, 1280, 800, section);
            save_png(&format!("h5-{tone}-1280x800-settings-s{section}"), &app);
        }
        // Privacy and Shield and Extensions are pages of their own (the shield page, the extensions page).
        let app = h3_settings_window(&t, 1280, 800, 0);
        app.set_settings_open(false);
        app.set_shield_open(true);
        save_png(&format!("h5-{tone}-1280x800-settings-shield"), &app);
        let app = h3_settings_window(&t, 1280, 800, 0);
        app.set_settings_open(false);
        app.set_extensions_open(true);
        save_png(&format!("h5-{tone}-1280x800-settings-extensions"), &app);
        // The first-run steps.
        for step in 0..4 {
            let app = window(1, 1280, 800, false, 0, false);
            crate::look::join(&app, &app);
            app.global::<crate::Motion>().set_reduce(true);
            crate::theme_glue::show_pickers(&app.global::<crate::Appear>(), &t);
            app.set_appearance(a.index());
            app.set_window_look(1);
            app.set_setup_open(true);
            settle();
            app.set_setup_step(step);
            save_png(&format!("h5-{tone}-1280x800-setup{}", step + 1), &app);
        }
        // The separate windows.
        let o = crate::OmniWindow::new().expect("omni window");
        crate::look::set_all(&o, &l.palette);
        o.set_open(true);
        o.set_rows(slint::ModelRc::new(slint::VecModel::from(vec![
            suggest(
                "GitHub: Flare-Browser",
                "github.com/Maxaubert/Flare-Browser",
                true,
                false,
            ),
            suggest(
                "Slint docs: Animations",
                "slint.dev/docs/animations",
                false,
                true,
            ),
            suggest(
                "Git history of a browser",
                "news.example/item?id=1",
                false,
                false,
            ),
        ])));
        o.set_text("git".into());
        o.set_room(200.0);
        o.window().set_size(slint::PhysicalSize::new(640, 280));
        o.show().expect("shown");
        assert!(save_win(&format!("h5-{tone}-omni"), o.window()) > 1000);
        let d = crate::DownloadsPopup::new().expect("popup");
        crate::look::set_all(&d, &l.palette);
        d.set_rows(slint::ModelRc::new(slint::VecModel::from(vec![
            dl(
                "1",
                "big-archive.zip",
                "41 MB of 90 MB, 6 MB/s",
                0.45,
                "running",
                false,
            ),
            dl("2", "report.pdf", "2.1 MB", 1.0, "done", false),
            dl(
                "3",
                "broken.iso",
                "Failed (server said 403)",
                0.4,
                "ended",
                true,
            ),
        ])));
        d.set_show_foot(true);
        d.window().set_size(slint::PhysicalSize::new(380, 280));
        d.show().expect("shown");
        assert!(save_win(&format!("h5-{tone}-downloads-popup"), d.window()) > 1000);
        let menu = crate::PopupMenu::new().expect("menu");
        crate::look::set_all(&menu, &l.palette);
        menu.set_tab(true);
        menu.set_can_sleep(true);
        menu.set_can_split(true);
        menu.set_can_move(true);
        menu.set_web_tab(true);
        menu.set_has_link(true);
        assert_eq!((menu.get_want_w(), menu.get_want_h()), (188.0, 353.0));
        menu.window().set_size(slint::PhysicalSize::new(188, 353));
        menu.show().expect("shown");
        assert!(save_win(&format!("h5-{tone}-menu"), menu.window()) > 1000);
        menu_pictures(&menu, tone);
        let sw = crate::TabSwitcher::new().expect("switcher");
        crate::look::set_all(&sw, &l.palette);
        let item = |title: &str, marked: bool, r: u8| crate::SwitchItem {
            title: title.into(),
            icon: Default::default(),
            has_icon: false,
            thumb: Default::default(),
            has_thumb: false,
            tint: slint::Color::from_rgb_u8(r, 90, 140),
            letter: title[..1].into(),
            page: if title == "Docs" { 11 } else { 0 },
            marked,
        };
        sw.set_items(slint::ModelRc::new(slint::VecModel::from(vec![
            item("Example", false, 40),
            item("News", true, 120),
            item("Docs", false, 80),
            item("Maps", false, 160),
        ])));
        sw.window().set_size(slint::PhysicalSize::new(700, 150));
        sw.show().expect("shown");
        assert!(save_win(&format!("h5-{tone}-switcher"), sw.window()) > 100);
        let c = crate::CrashWindow::new().expect("crash card");
        crate::look::set_all(&c, &l.palette);
        c.set_line("Flare Browser closed in a way it did not plan. Bring back your 7 tabs?".into());
        c.set_dots(slint::ModelRc::new(slint::VecModel::from(
            [0x2f7bf5u32, 0xe8504a, 0x3fb950, 0xe8c52c, 0x9b7bff]
                .map(|c| crate::CrashDot {
                    colour: slint::Color::from_rgb_u8((c >> 16) as u8, (c >> 8) as u8, c as u8),
                })
                .to_vec(),
        )));
        c.set_more("+2".into());
        c.window().set_size(slint::PhysicalSize::new(420, 150));
        c.show().expect("shown");
        assert!(save_win(&format!("h5-{tone}-crash"), c.window()) > 100);
        let q = crate::QuickWindow::new().expect("quick bar");
        crate::look::set_all(&q, &l.palette);
        q.set_open(true);
        q.set_o_wide(1.0);
        q.set_o_tall(1.0);
        q.set_o_fill(1.0);
        q.set_o_content(1.0);
        q.set_o_ring(0.0);
        q.set_o_glow(0.0);
        q.set_label("Claude".into());
        q.set_text("Fix the failing test in the sidebar".into());
        q.window()
            .set_size(slint::PhysicalSize::new(640, q.get_tallest() as u32));
        q.show().expect("shown");
        assert!(save_win(&format!("h5-{tone}-quick"), q.window()) > 100);
    }
    crate::look::apply_theme(&Appearance::Dark.resolve().palette, true, false);
}

/// The wheel reads a long quick message back (Max, 2026-12-28), and goes no further than its ends. Pictures with
/// `FB_LOOK_SHOT_DIR`.
#[test]
fn a_long_quick_message_scrolls_with_the_wheel() {
    use slint::platform::WindowEvent;
    let pal = fb_theme::look::Appearance::Oled.resolve().palette;
    let _app = window(1, 1280, 800, false, 2, true);
    let q = crate::QuickWindow::new().expect("quick bar");
    crate::look::set_all(&q, &pal);
    q.set_open(true);
    for set in [
        crate::QuickWindow::set_o_wide,
        crate::QuickWindow::set_o_tall,
        crate::QuickWindow::set_o_fill,
        crate::QuickWindow::set_o_content,
    ] {
        set(&q, 1.0);
    }
    q.set_has_models(true);
    q.window()
        .set_size(slint::PhysicalSize::new(640, q.get_tallest() as u32));
    q.show().expect("shown");
    let turn = |delta_y: f32| {
        let position =
            slint::LogicalPosition::new(q.get_box_x() + 60.0, q.get_box_y() + q.get_box_h() / 2.0);
        q.window().dispatch_event(WindowEvent::PointerScrolled {
            position,
            delta_x: 0.0,
            delta_y,
        });
        save_win("quick-long", q.window());
        q.get_text_scroll()
    };
    q.set_text("Two words".into());
    save_win("quick-short", q.window());
    assert_eq!((turn(60.0), turn(-60.0)), (0.0, 0.0), "nothing to scroll");
    let lines: Vec<String> = (1..=20).map(|n| format!("Line {n}")).collect();
    q.set_text(lines.join("\n").into());
    save_win("quick-long-top", q.window());
    let end = turn(-100_000.0);
    assert!(end < -200.0, "the last line: {end}");
    assert_eq!(turn(-60.0), end, "no further");
    assert_eq!(turn(60.0), end + 60.0, "one notch back");
    save_win("quick-long-mid", q.window());
    assert_eq!(turn(100_000.0), 0.0, "the first line");
    turn(-100_000.0);
    q.set_text("Two words".into());
    save_win("quick-short-again", q.window());
    slint::platform::update_timers_and_animations();
    assert_eq!(
        q.get_text_scroll(),
        0.0,
        "a short text is not scrolled away"
    );
}

/// Round H6: Back, Forward and Reload (and Stop) at rest, under the pointer and pressed, cropped and scaled up 6 times,
/// side by side in one strip per button. Set `FB_LOOK_SHOT_DIR`. Reload's turn is checked by its frame index.
#[test]
fn h6_nav_pictures() {
    use slint::platform::PointerEventButton;
    use slint::platform::WindowEvent;
    let pal = fb_theme::look::Palette::dark();
    crate::look::apply_theme(&pal, true, false);
    let app = window(1, 1280, 800, false, 2, true);
    crate::look::join(&app, &app);
    app.set_url("https://example.com/notes".into());
    app.set_can_forward(true);
    let step = |ms: u64| {
        for _ in 0..(ms / 20) {
            std::thread::sleep(std::time::Duration::from_millis(20));
            slint::platform::update_timers_and_animations();
        }
    };
    // A crop of the nav group (x 4..92, y 2..34), 6 times larger, as RGBA.
    let crop = |app: &crate::AppWindow| -> (Vec<u8>, usize, usize) {
        let shot = app.window().take_snapshot().expect("a snapshot");
        let (sw, bytes) = (shot.width() as usize, shot.as_bytes().to_vec());
        let (x0, y0, w, h, k) = (4usize, 2usize, 88usize, 32usize, 6usize);
        let mut out = vec![0u8; w * k * h * k * 4];
        for y in 0..h * k {
            for x in 0..w * k {
                let s = ((y0 + y / k) * sw + x0 + x / k) * 4;
                let d = (y * w * k + x) * 4;
                out[d..d + 4].copy_from_slice(&bytes[s..s + 4]);
            }
        }
        (out, w * k, h * k)
    };
    let save_strip = |name: &str, tiles: Vec<(Vec<u8>, usize, usize)>| {
        let Ok(dir) = std::env::var("FB_LOOK_SHOT_DIR") else {
            return;
        };
        let (tw, th) = (tiles[0].1, tiles[0].2);
        let mut out = vec![0u8; tw * tiles.len() * th * 4];
        for (i, (px, _, _)) in tiles.iter().enumerate() {
            for y in 0..th {
                let d = (y * tw * tiles.len() + i * tw) * 4;
                out[d..d + tw * 4].copy_from_slice(&px[y * tw * 4..(y + 1) * tw * 4]);
            }
        }
        let path = std::path::Path::new(&dir).join(format!("{name}.png"));
        let mut enc = png::Encoder::new(
            std::io::BufWriter::new(std::fs::File::create(path).expect("png file")),
            (tw * tiles.len()) as u32,
            th as u32,
        );
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.write_header()
            .expect("png header")
            .write_image_data(&out)
            .expect("png data");
    };
    let at = |x: f32| slint::LogicalPosition::new(x, 18.0);
    let away = slint::LogicalPosition::new(600.0, 400.0);
    for (name, x) in [("back", 19.0f32), ("forward", 47.0), ("reload", 75.0)] {
        let mut tiles = Vec::new();
        app.window()
            .dispatch_event(WindowEvent::PointerMoved { position: away });
        step(400);
        tiles.push(crop(&app));
        app.window()
            .dispatch_event(WindowEvent::PointerMoved { position: at(x) });
        step(60);
        if name == "reload" {
            tiles.push(crop(&app));
        }
        step(300);
        tiles.push(crop(&app));
        app.window().dispatch_event(WindowEvent::PointerPressed {
            position: at(x),
            button: PointerEventButton::Left,
        });
        step(60);
        tiles.push(crop(&app));
        app.window().dispatch_event(WindowEvent::PointerReleased {
            position: at(x),
            button: PointerEventButton::Left,
        });
        save_strip(&format!("h6-{name}-rest-hover-press"), tiles);
    }
    // Stop (the loading state): rest and hover.
    app.set_loading(true);
    app.window()
        .dispatch_event(WindowEvent::PointerMoved { position: away });
    step(400);
    let rest = crop(&app);
    app.window()
        .dispatch_event(WindowEvent::PointerMoved { position: at(75.0) });
    step(400);
    save_strip("h6-stop-rest-hover", vec![rest, crop(&app)]);
}

// ---- Round M1: Forward always there, and the tab list's gliding chips ----

/// Six tab rows (the first `pinned` of them pinned), row `active` in front, each with the given slide offset.
fn m1_rows(active: usize, pinned: usize, offsets: &[f32]) -> slint::ModelRc<crate::TabRow> {
    let rows: Vec<crate::TabRow> = (0..6usize)
        .map(|i| crate::TabRow {
            id: format!("t{i}").into(),
            title: format!("Tab number {i}").into(),
            icon: Default::default(),
            has_icon: false,
            active: i == active,
            pinned: i < pinned,
            loading: false,
            sleep: 0,
            keep_awake: false,
            group: 0,
            group_front: false,
            offset: offsets.get(i).copied().unwrap_or(0.0),
            page: 0,
            tint: slint::Color::from_rgb_u8(0x2f, 0x7b, 0xf5),
            detail: Default::default(),
            coloured: false,
            wash: Default::default(),
            unborn: 0.0,
            bump: 0.0,
            agent: 0,
        })
        .collect();
    slint::ModelRc::new(slint::VecModel::from(rows))
}

/// The sidebar's tab list as RGBA: x 0..side, y from the list's top for `h` px.
fn m1_crop(app: &crate::AppWindow) -> (Vec<u8>, usize, usize) {
    let f = app.get_layout_facts();
    let shot = app.window().take_snapshot().expect("a snapshot");
    let sw = shot.width() as usize;
    let (w, y0, h) = (f.side_right as usize, f.tab_list_y as usize, 6 * 32 + 8);
    let bytes = shot.as_bytes();
    let mut out = vec![0u8; w * h * 4];
    for y in 0..h {
        let s = ((y0 + y) * sw) * 4;
        out[y * w * 4..(y + 1) * w * 4].copy_from_slice(&bytes[s..s + w * 4]);
    }
    (out, w, h)
}

/// The top and bottom of the filled band in the list's column 150 (clear of the icon, title and close button), as list
/// pixels, or None when the column is plain sidebar.
fn m1_band(c: &(Vec<u8>, usize, usize)) -> Option<(usize, usize)> {
    let (px, w, h) = (&c.0, c.1, c.2);
    let at = |x: usize, y: usize| &px[(y * w + x) * 4..(y * w + x) * 4 + 3];
    let bg = at(150, h - 1).to_vec();
    let differs = |y: usize| {
        at(150, y)
            .iter()
            .zip(&bg)
            .any(|(a, b)| (*a as i32 - *b as i32).abs() > 3)
    };
    let top = (0..h).find(|y| differs(*y))?;
    let bot = (0..h).rev().find(|y| differs(*y))?;
    Some((top, bot))
}

pub(crate) fn m1_sheet(name: &str, tiles: &[(Vec<u8>, usize, usize)]) {
    let Ok(dir) = std::env::var("FB_LOOK_SHOT_DIR") else {
        return;
    };
    let (tw, th) = (tiles[0].1 + 6, tiles[0].2);
    let mut out = vec![0x80u8; tw * tiles.len() * th * 4];
    for (i, (px, w, _)) in tiles.iter().enumerate() {
        for y in 0..th {
            let d = (y * tw * tiles.len() + i * tw) * 4;
            out[d..d + w * 4].copy_from_slice(&px[y * w * 4..(y + 1) * w * 4]);
        }
    }
    let path = std::path::Path::new(&dir).join(format!("{name}.png"));
    let mut enc = png::Encoder::new(
        std::io::BufWriter::new(std::fs::File::create(path).expect("png file")),
        (tw * tiles.len()) as u32,
        th as u32,
    );
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()
        .expect("png header")
        .write_image_data(&out)
        .expect("png data");
}

/// Frames at 0, 40, 80, 120 and 150 ms after `go` ran, one list crop each.
fn m1_frames(
    go: &dyn Fn(),
    each: &dyn Fn(usize),
    app: &crate::AppWindow,
) -> Vec<(Vec<u8>, usize, usize)> {
    let start = real_time();
    HELD.set(Some(start));
    slint::platform::update_timers_and_animations();
    go();
    let mut out = Vec::new();
    for (k, ms) in [0u64, 40, 80, 120, 150].into_iter().enumerate() {
        HELD.set(Some(start + std::time::Duration::from_millis(ms)));
        slint::platform::update_timers_and_animations();
        each(k);
        out.push(m1_crop(app));
    }
    // The clock never runs backwards when it is let go.
    let end = start + std::time::Duration::from_millis(150);
    if let Some(wait) = end.checked_sub(real_time()) {
        std::thread::sleep(wait);
    }
    HELD.set(None);
    out
}

/// Forward is always there (dimmed while it cannot go); Back, Forward, Reload and the pill sit at the far left, in order,
/// at both sizes, with the sidebar open and collapsed, in dark and light. The setting hides it again.
#[test]
fn m1_forward_is_always_shown() {
    for (tone, pal, dark) in [
        ("dark", fb_theme::look::Palette::dark(), true),
        ("light", fb_theme::look::Palette::light(), false),
    ] {
        crate::look::apply_theme(&pal, dark, false);
        for (w, h) in [(1280u32, 800u32), (900, 600)] {
            for collapsed in [false, true] {
                let app = window(1, w, h, collapsed, 2, false);
                crate::look::join(&app, &app);
                app.set_url("https://example.com/notes".into());
                app.set_security(1);
                let name = format!(
                    "m1-nav-{tone}-{w}x{h}{}",
                    if collapsed { "-collapsed" } else { "" }
                );
                settle();
                let f = app.get_layout_facts();
                // Back, Forward and Reload are 26 px with 2 px between from x = 6: the pill starts after the third.
                assert!(
                    f.field_x >= 6.0 + 3.0 * 26.0 + 2.0 * 2.0 - SLACK,
                    "{name}: the pill ({}) is right of the three buttons",
                    f.field_x
                );
                let with = f.field_x;
                save_png(&format!("{name}-no-forward-history"), &app);
                app.set_can_forward(true);
                settle();
                assert!(
                    (app.get_layout_facts().field_x - with).abs() <= 1.5,
                    "{name}: a page to go forward to moves nothing"
                );
            }
        }
    }
}

/// The hover chip glides, the front-tab marker jumps: five frames each, in dark and light.
#[test]
fn m1_glide_pictures() {
    use fb_theme::look::Appearance;
    use slint::platform::WindowEvent;
    for (tone, a) in [("dark", Appearance::Dark), ("light", Appearance::Light)] {
        let l = a.resolve();
        crate::look::apply_theme(&l.palette, l.dark, false);
        let app = window(1, 1280, 800, false, 2, true);
        crate::look::join(&app, &app);
        app.set_rows(m1_rows(1, 2, &[]));
        settle();
        let f = app.get_layout_facts();
        let (lx, ly) = (100.0f32, f.tab_list_y);
        let row_y = |i: usize| ly + 32.0 * i as f32 + 15.0;
        let pos = |i: usize| slint::LogicalPosition::new(lx, row_y(i));
        let top_of = |i: usize| 32 * i;

        // The hover chip: the pointer from row 3 to row 5.
        app.window()
            .dispatch_event(WindowEvent::PointerMoved { position: pos(3) });
        settle();
        let rest = m1_crop(&app);
        let b = m1_band(&rest).expect("the chip on row 3 (and the marker on row 1)");
        let _ = b;
        let w = &app;
        let frames = m1_frames(
            &|| {
                w.window()
                    .dispatch_event(WindowEvent::PointerMoved { position: pos(5) })
            },
            &|_| {},
            &app,
        );
        let mut sheet = vec![rest.clone()];
        sheet.extend(frames.iter().cloned());
        m1_sheet(&format!("m1-chip-glide-{tone}"), &sheet);
        let last = frames.last().unwrap();
        settle();
        let end = m1_crop(&app);
        let _ = last;
        // Settled on row 5: the band at column 150 starts at row 5's top (the front row 1 has its own band above).
        let (_, bot) = m1_band(&end).unwrap();
        assert!(
            (bot as i32 - (top_of(5) as i32 + 29)).abs() <= 2,
            "{tone}: the chip rests on row 5 (band ends {bot})"
        );
        // A frame in flight: some frame has the band's bottom strictly between row 3's and row 5's.
        let mid = frames
            .iter()
            .filter_map(m1_band)
            .any(|(_, b)| b > top_of(3) + 31 && b < top_of(5) + 29);
        assert!(
            mid,
            "{tone}: the chip is seen between the rows while it glides"
        );

        // The pointer leaves the list: the chip fades away.
        app.window().dispatch_event(WindowEvent::PointerMoved {
            position: slint::LogicalPosition::new(700.0, 400.0),
        });
        for _ in 0..3 {
            std::thread::sleep(std::time::Duration::from_millis(150));
            slint::platform::update_timers_and_animations();
        }
        let gone = m1_crop(&app);
        let (_, gbot) = m1_band(&gone).unwrap();
        assert!(
            gbot <= top_of(1) + 31,
            "{tone}: the chip faded out (band to {gbot})"
        );

        // The front-tab marker: row 1 to row 4 (a click, a key or Ctrl+Tab all change the model's front row).
        let frames = m1_frames(&|| w.set_rows(m1_rows(4, 2, &[])), &|_| {}, &app);
        m1_sheet(&format!("m1-marker-jump-{tone}"), &frames);
        // No glide (Max, 2026-12-16): every frame, the first one included, has the marker on row 4.
        for (k, frame) in frames.iter().enumerate() {
            let (mt, mb) = m1_band(frame).unwrap();
            assert!(
                (mt as i32 - top_of(4) as i32).abs() <= 2
                    && (mb as i32 - (top_of(4) as i32 + 29)).abs() <= 2,
                "{tone}: frame {k}: the marker is on row 4 ({mt}..{mb})"
            );
        }

        // A tab opens above the front row: the row slides down (its offset -32 to 0) and the marker rides it.
        app.set_rows(m1_rows(4, 2, &[]));
        settle();
        let mut rides = Vec::new();
        for (k, off) in [-32.0f32, -24.0, -16.0, -8.0, 0.0].into_iter().enumerate() {
            // The old front row (4) is now row 5 of the model: same tab, new place, sliding from where it was.
            let mut rows: Vec<crate::TabRow> = Vec::new();
            for i in 0..6usize {
                rows.push(crate::TabRow {
                    id: format!("t{i}").into(),
                    title: format!("Tab number {i}").into(),
                    icon: Default::default(),
                    has_icon: false,
                    active: i == 4,
                    pinned: i < 2,
                    loading: false,
                    sleep: 0,
                    keep_awake: false,
                    group: 0,
                    group_front: false,
                    offset: if i >= 3 { off } else { 0.0 },
                    page: 0,
                    tint: slint::Color::from_rgb_u8(0x2f, 0x7b, 0xf5),
                    detail: Default::default(),
                    coloured: false,
                    wash: Default::default(),
                    unborn: 0.0,
                    bump: 0.0,
                    agent: 0,
                });
            }
            // Row 3 is the new tab above (the model is the same length here for the test's sake: rows 3.. slide).
            app.set_rows(slint::ModelRc::new(slint::VecModel::from(rows)));
            slint::platform::update_timers_and_animations();
            let c = m1_crop(&app);
            if let Some((t, _)) = m1_band(&c) {
                let want = top_of(4) as f32 + off;
                assert!(
                    (t as f32 - want).abs() <= 3.0,
                    "{tone}: step {k}: the marker's top {t} follows the row's live place {want}"
                );
            }
            rides.push(c);
        }
        m1_sheet(&format!("m1-marker-rides-{tone}"), &rides);

        // A real insertion: a new tab opens above the front tab (it is row 3 now, the front tab row 5), whose own slide
        // goes from -32 to 0. The marker takes the new slot at once (the same tab) and rides the slide.
        let mut shifted = Vec::new();
        for (k, off) in [-32.0f32, -16.0, 0.0].into_iter().enumerate() {
            let rows: Vec<crate::TabRow> = (0..7usize)
                .map(|i| {
                    let id = match i {
                        0..=2 => format!("t{i}"),
                        3 => "new".to_string(),
                        _ => format!("t{}", i - 1),
                    };
                    crate::TabRow {
                        id: id.clone().into(),
                        title: id.into(),
                        icon: Default::default(),
                        has_icon: false,
                        active: i == 5,
                        pinned: i < 2,
                        loading: false,
                        sleep: 0,
                        keep_awake: false,
                        group: 0,
                        group_front: false,
                        offset: if i >= 4 { off } else { 0.0 },
                        page: 0,
                        tint: slint::Color::from_rgb_u8(0x2f, 0x7b, 0xf5),
                        detail: Default::default(),
                        coloured: false,
                        wash: Default::default(),
                        unborn: if i == 3 { 1.0 - k as f32 / 2.0 } else { 0.0 },
                        bump: 0.0,
                        agent: 0,
                    }
                })
                .collect();
            app.set_rows(slint::ModelRc::new(slint::VecModel::from(rows)));
            slint::platform::update_timers_and_animations();
            let c = m1_crop(&app);
            let (t, _) = m1_band(&c).expect("the marker");
            assert!(
                (t as f32 - (top_of(5) as f32 + off)).abs() <= 3.0,
                "{tone}: insertion step {k}: the marker's top {t} rides the front row at {}",
                top_of(5) as f32 + off
            );
            shifted.push(c);
        }
        m1_sheet(&format!("m1-marker-insert-{tone}"), &shifted);
    }
    crate::look::apply_theme(&Appearance::Dark.resolve().palette, true, false);
}

// ---- Round T1: coloured tabs ----

/// A 16 px icon of the sample sites, as their favicons look: (title, host, picture).
/// The same as the window takes it.
pub(crate) fn t1_icon_image(kind: &str) -> Option<slint::Image> {
    t1_icon(kind).map(|im| {
        slint::Image::from_rgba8(slint::SharedPixelBuffer::clone_from_slice(
            &im.pixels, im.width, im.height,
        ))
    })
}

pub(crate) fn t1_icon(kind: &str) -> Option<crate::png_image::Rgba> {
    let (bg, fg): ([u8; 4], Option<[u8; 4]>) = match kind {
        "youtube" => ([229, 45, 39, 255], Some([255, 255, 255, 255])),
        "github" => ([24, 23, 28, 255], Some([245, 245, 245, 255])),
        "blue" => ([36, 112, 235, 255], Some([255, 255, 255, 255])),
        "green" => ([29, 185, 84, 255], Some([10, 40, 20, 255])),
        "yellow" => ([250, 200, 30, 255], Some([60, 40, 0, 255])),
        "white" => ([250, 250, 250, 255], Some([200, 200, 205, 255])),
        "black" => ([14, 14, 16, 255], None),
        "orange" => ([255, 102, 0, 255], Some([255, 255, 255, 255])),
        "purple" => ([128, 80, 240, 255], Some([255, 255, 255, 255])),
        "pink" => ([236, 72, 153, 255], Some([255, 255, 255, 255])),
        "teal" => ([20, 170, 170, 255], Some([255, 255, 255, 255])),
        _ => return None,
    };
    let n = 16u32;
    let mut pixels = Vec::new();
    for y in 0..n {
        for x in 0..n {
            let (dx, dy) = (x as i32 - 8, y as i32 - 8);
            let round = dx * dx + dy * dy <= 8 * 8 + 4;
            let mark = dx.abs() <= 2 && dy.abs() <= 3;
            let px = if !round {
                [0, 0, 0, 0]
            } else if mark && let Some(f) = fg {
                f
            } else {
                bg
            };
            pixels.extend(px);
        }
    }
    Some(crate::png_image::Rgba {
        width: n,
        height: n,
        pixels,
    })
}

/// Twelve rows of sample sites, built the way the window builds them (the icon's colour, the cache, the wash).
pub(crate) fn t1_rows(
    pal: &fb_theme::look::Palette,
    dark: bool,
    k: crate::tab_colour::Intensity,
    on: bool,
    front: usize,
) -> slint::ModelRc<crate::TabRow> {
    use crate::tab_colour::{Base, Found, Ground, dominant, hashed, wash};
    let sites = [
        ("YouTube", "youtube.com", "youtube"),
        ("GitHub", "github.com", "github"),
        ("Slint docs", "slint.dev", "blue"),
        ("Spotify", "spotify.com", "green"),
        ("Yellow pages", "gul.example", "yellow"),
        ("White icon", "white.example", "white"),
        ("Black icon", "black.example", "black"),
        ("No icon yet", "plain.example", "none"),
        ("Hacker News", "news.ycombinator.com", "orange"),
        ("Figma", "figma.com", "purple"),
        ("Dribbble", "dribbble.com", "pink"),
        ("Weather", "yr.no", "teal"),
    ];
    let g = Ground::of(pal, dark);
    let rows: Vec<crate::TabRow> = sites
        .iter()
        .enumerate()
        .map(|(i, (title, host, kind))| {
            let icon = t1_icon(kind);
            let base = match icon.as_ref().map(dominant) {
                Some(Found::Colour(c)) => Base::Colour(c),
                Some(Found::Neutral) => Base::Neutral,
                _ => hashed(host),
            };
            let w = wash(base, &g, k);
            let c = |p: [u8; 4]| slint::Color::from_argb_u8(p[3], p[0], p[1], p[2]);
            let image = icon.map(|im| {
                slint::Image::from_rgba8(
                    slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
                        &im.pixels, im.width, im.height,
                    ),
                )
            });
            crate::TabRow {
                id: format!("t{i}").into(),
                title: (*title).into(),
                has_icon: image.is_some(),
                icon: image.unwrap_or_default(),
                active: i == front,
                pinned: false,
                loading: false,
                sleep: 0,
                keep_awake: false,
                group: 0,
                group_front: false,
                offset: 0.0,
                page: 0,
                tint: if on {
                    c(w.front)
                } else {
                    slint::Color::default()
                },
                detail: (*host).into(),
                coloured: on,
                wash: c(w.rest),
                unborn: 0.0,
                bump: 0.0,
                agent: 0,
            }
        })
        .collect();
    slint::ModelRc::new(slint::VecModel::from(rows))
}

/// The sidebar's list, 12 rows, as RGBA at 2x (nearest), for the sheet.
fn t1_crop(app: &crate::AppWindow) -> (Vec<u8>, usize, usize) {
    let f = app.get_layout_facts();
    let shot = app.window().take_snapshot().expect("a snapshot");
    let sw = shot.width() as usize;
    let (w, y0, h) = (f.side_right as usize, f.tab_list_y as usize, 12 * 32 + 8);
    let bytes = shot.as_bytes();
    let mut out = vec![0u8; w * 2 * h * 2 * 4];
    for y in 0..h * 2 {
        for x in 0..w * 2 {
            let s = ((y0 + y / 2) * sw + x / 2) * 4;
            let d = (y * w * 2 + x) * 4;
            out[d..d + 4].copy_from_slice(&bytes[s..s + 4]);
        }
    }
    (out, w * 2, h * 2)
}

/// Sample sites in all five themes, at three strengths, expanded and collapsed, resting and hovered. Set
/// `FB_LOOK_SHOT_DIR`: one sheet per case, the five themes side by side (Dark, OLED, Light, Cream, Noctua).
#[test]
fn t1_coloured_tab_pictures() {
    use crate::tab_colour::Intensity;
    use fb_theme::look::Palette;
    use slint::platform::WindowEvent;
    let themes = [
        ("dark", Palette::dark(), true),
        ("oled", Palette::oled(), true),
        ("light", Palette::light(), false),
        ("cream", Palette::cream(), false),
        ("noctua", Palette::noctua(), true),
    ];
    // (sheet name, strength, coloured, collapsed, hover row)
    let cases: [(&str, Intensity, bool, bool, Option<usize>); 7] = [
        ("t1-normal-expanded", Intensity::Normal, true, false, None),
        ("t1-normal-collapsed", Intensity::Normal, true, true, None),
        ("t1-normal-hover", Intensity::Normal, true, false, Some(3)),
        ("t1-subtle-expanded", Intensity::Subtle, true, false, None),
        ("t1-strong-expanded", Intensity::Strong, true, false, None),
        ("t1-strong-collapsed", Intensity::Strong, true, true, None),
        ("t1-off-expanded", Intensity::Normal, false, false, None),
    ];
    for (name, k, on, collapsed, hover) in cases {
        let mut tiles = Vec::new();
        for (_, pal, dark) in &themes {
            crate::look::apply_theme(pal, *dark, false);
            let app = window(1, 1280, 800, collapsed, 0, true);
            crate::look::join(&app, &app);
            app.set_rows(t1_rows(pal, *dark, k, on, 2));
            settle();
            if let Some(h) = hover {
                let f = app.get_layout_facts();
                app.window().dispatch_event(WindowEvent::PointerMoved {
                    position: slint::LogicalPosition::new(
                        if collapsed { 20.0 } else { 100.0 },
                        f.tab_list_y + 32.0 * h as f32 + 15.0,
                    ),
                });
                settle();
            }
            // A snapshot starts the marker's slide (its animation begins when it is first drawn): draw, wait, draw.
            let _ = app.window().take_snapshot();
            settle();
            tiles.push(t1_crop(&app));
        }
        // The washes show: the list is not one flat colour.
        let t = &tiles[0];
        let distinct = (0..12)
            .filter_map(|i| {
                let (x, y) = (if collapsed { 20 } else { 100 } * 2, (i * 32 + 10) * 2);
                t.0.get((y * t.1 + x) * 4..(y * t.1 + x) * 4 + 3)
                    .map(<[u8]>::to_vec)
            })
            .collect::<std::collections::HashSet<_>>()
            .len();
        if on {
            assert!(
                distinct >= 6,
                "{name}: rows show their own colours ({distinct})"
            );
        }
        m1_sheet(name, &tiles);
    }
}

/// Issue 145: the pointer on a tab shows the same grey whatever the site's colour, in every theme.
#[test]
fn a_hovered_tab_is_the_same_grey_on_every_site() {
    use crate::tab_colour::Intensity;
    use fb_theme::look::Palette;
    use slint::platform::WindowEvent;
    for (name, pal, dark) in [
        ("dark", Palette::dark(), true),
        ("oled", Palette::oled(), true),
        ("light", Palette::light(), false),
        ("cream", Palette::cream(), false),
        ("noctua", Palette::noctua(), true),
    ] {
        crate::look::apply_theme(&pal, dark, false);
        let mut seen = Vec::new();
        for on in [true, false] {
            let app = window(1, 1280, 800, false, 0, true);
            crate::look::join(&app, &app);
            app.set_rows(t1_rows(&pal, dark, Intensity::Strong, on, 2));
            settle();
            for row in [3usize, 4, 6] {
                let f = app.get_layout_facts();
                app.window().dispatch_event(WindowEvent::PointerMoved {
                    position: slint::LogicalPosition::new(
                        100.0,
                        f.tab_list_y + 32.0 * row as f32 + 15.0,
                    ),
                });
                settle();
                let _ = app.window().take_snapshot();
                settle();
                let (b, w, _) = t1_crop(&app);
                let at = |r: usize| {
                    let i = ((r * 32 + 5) * 2 * w + 200) * 4;
                    [b[i], b[i + 1], b[i + 2]]
                };
                assert_ne!(at(row), at(row + 1), "{name}: the hover shows");
                seen.push(at(row));
            }
        }
        assert!(
            seen.iter().all(|c| *c == seen[0]),
            "{name}: hovered rows differ: {seen:?}"
        );
    }
}

/// A crop of the window as it draws now: (pixels, width, height).
fn t2_crop(
    app: &crate::AppWindow,
    x: usize,
    y: usize,
    cw: usize,
    ch: usize,
    half: bool,
) -> (Vec<u8>, usize, usize) {
    let shot = app.window().take_snapshot().expect("a snapshot");
    let w = shot.width() as usize;
    let b = shot.as_bytes();
    let k = if half { 2 } else { 1 };
    let (ow, oh) = (cw / k, ch / k);
    let mut out = vec![0u8; ow * oh * 4];
    for yy in 0..oh {
        for xx in 0..ow {
            for c in 0..4 {
                let mut sum = 0u32;
                for dy in 0..k {
                    for dx in 0..k {
                        sum += u32::from(b[((y + yy * k + dy) * w + x + xx * k + dx) * 4 + c]);
                    }
                }
                out[(yy * ow + xx) * 4 + c] = (sum / (k * k) as u32) as u8;
            }
        }
    }
    (out, ow, oh)
}

/// Round T2: the setup's moving ground and the travelling light on the chosen theme tile. Six consecutive frames 33 ms
/// apart (30 fps), and six a second apart (to show the drift), half size; the tile's ring at six places; the Next
/// button leaning toward the pointer. Set `FB_LOOK_SHOT_DIR`.
#[test]
fn t2_ambient_pictures() {
    use fb_theme::look::Appearance;
    use slint::platform::WindowEvent;
    let dir = tempfile::tempdir().unwrap();
    for (tone, a) in [("dark", Appearance::Dark), ("light", Appearance::Light)] {
        let app = m3_window(a, 1280, 800, dir.path());
        app.set_setup_step(1);
        let mut near = Vec::new();
        let mut far = Vec::new();
        for i in 0..6u32 {
            for (list, t) in [
                (&mut near, 4000 + u64::from(i) * 33),
                (&mut far, u64::from(i) * 1500),
            ] {
                let step = (t / 500) as u32;
                // The same field m3_ground draws, at the exact time.
                let t_pal = {
                    use slint::ComponentHandle;
                    let th = app.global::<crate::Theme>();
                    let c = |c: slint::Color| [c.red(), c.green(), c.blue()];
                    crate::newtab_art::Palette {
                        ground: c(th.get_ground()),
                        ink: c(th.get_text()),
                        accent: c(th.get_accent()),
                    }
                };
                let mut px = vec![0u8; 1280 * 800 * 4];
                crate::ambient::Mesh::default().draw(1280, 800, t, &t_pal, &mut px);
                app.set_setup_art(slint::Image::from_rgba8(slint::SharedPixelBuffer::<
                    slint::Rgba8Pixel,
                >::clone_from_slice(
                    &px, 1280, 800
                )));
                let _ = step;
                slint::platform::update_timers_and_animations();
                list.push(t2_crop(&app, 0, 0, 1280, 800, true));
            }
        }
        m1_sheet(&format!("t2-ground-33ms-{tone}"), &near);
        m1_sheet(&format!("t2-ground-1500ms-{tone}"), &far);
        // 30 fps frames differ a little; frames a second and a half apart differ more.
        let d = |x: &(Vec<u8>, usize, usize), y: &(Vec<u8>, usize, usize)| {
            x.0.iter()
                .zip(&y.0)
                .map(|(p, q)| u64::from(p.abs_diff(*q)))
                .sum::<u64>()
        };
        assert!(
            d(&near[0], &near[1]) < d(&far[0], &far[1]),
            "{tone}: 33 ms moves less than 1.5 s"
        );
        // The magnetic Next: far left of the button and far right of it.
        app.set_setup_step(0);
        app.global::<crate::Motion>().set_reduce(false);
        settle();
        let (nx, ny) = (app.get_setup_next_x(), app.get_setup_next_y());
        let mut leans = Vec::new();
        let mut at_x = Vec::new();
        for dx in [-60.0f32, 0.0, 60.0] {
            app.window().dispatch_event(WindowEvent::PointerMoved {
                position: slint::LogicalPosition::new(nx + dx, ny),
            });
            settle();
            let c = t2_crop(
                &app,
                (nx + dx.min(0.0) - 120.0).max(0.0) as usize,
                (ny - 40.0) as usize,
                280,
                80,
                false,
            );
            // Where the button's accent fill starts, to prove it leaned.
            let acc = app.global::<crate::Theme>().get_accent();
            let first = (0..c.2)
                .flat_map(|y| (0..c.1).map(move |x| (x, y)))
                .find(|&(x, y)| {
                    let o = (y * c.1 + x) * 4;
                    c.0[o] == acc.red() && c.0[o + 1] == acc.green() && c.0[o + 2] == acc.blue()
                })
                .map(|(x, _)| x);
            at_x.push((dx, first));
            leans.push(c);
        }
        m1_sheet(&format!("t2-magnetic-next-{tone}"), &leans);
        eprintln!("{tone}: accent fill starts at {at_x:?}");
        app.window().dispatch_event(WindowEvent::PointerExited);
    }
}

/// The narrowest page (240 px beside a docked terminal): an extension's row keeps its switch inside the column. The
/// switch is 56 px (pick 3.1B), so the row drops its icon there.
#[test]
fn the_extensions_switch_stays_on_the_narrowest_page() {
    use slint::Model;
    let app = window(1, 900, 640, false, 0, true);
    let perms: Vec<String> = (1..=40)
        .map(|i| format!("https://site-{i}.example.com/*"))
        .collect();
    app.set_ext_rows(slint::ModelRc::new(slint::VecModel::from(vec![
        crate::ExtRowItem {
            name: "fb-e2e extension with a long name".into(),
            version: "1.0.0".into(),
            enabled: true,
            pinned: true,
            has_action: true,
            has_options: true,
            permissions: format!("Can use: storage, {}", perms.join(", ")).into(),
            source: "From a folder, not signed".into(),
            has_icon: false,
            icon: Default::default(),
        },
    ])));
    assert_eq!(app.get_ext_rows().row_count(), 1);
    app.set_term_docked(true);
    app.set_page_box_w(240.0);
    app.set_page_box_h(600.0);
    app.set_extensions_open(true);
    for _ in 0..3 {
        settle();
        let _ = app.window().take_snapshot().expect("a snapshot");
    }
    let f = app.get_layout_facts();
    // The column is the page less 12 px each side; the row's own padding is 10 px.
    let end = f.page_x + f.page_w - 12.0;
    assert!(
        f.ext_switch_right > 0.0 && f.ext_switch_right <= end + SLACK,
        "the switch ends at {}, past the column's end {end} (page {} + {})",
        f.ext_switch_right,
        f.page_x,
        f.page_w
    );
    assert!(
        f.ext_info_right < f.ext_switch_right - 56.0 + SLACK,
        "the text ({}) ends before the switch ({})",
        f.ext_info_right,
        f.ext_switch_right
    );
}

/// Clicks a grid over the window and notes what the dock style picker sends.
fn scan_dock_styles(window: &slint::Window, picked: &std::cell::RefCell<Vec<i32>>, w: u32, h: u32) {
    use slint::LogicalPosition;
    use slint::platform::{PointerEventButton, WindowEvent};
    let button = PointerEventButton::Left;
    for y in (10..h).step_by(20) {
        for x in (10..w).step_by(24) {
            if picked.borrow().len() >= 5 && (0..5).all(|i| picked.borrow().contains(&i)) {
                return;
            }
            let position = LogicalPosition::new(x as f32, y as f32);
            window.dispatch_event(WindowEvent::PointerMoved { position });
            window.dispatch_event(WindowEvent::PointerPressed { position, button });
            window.dispatch_event(WindowEvent::PointerReleased { position, button });
        }
    }
}

/// Max, 2026-12-18: Settings > Look and the setup's theme step both pick each of the five dock styles.
#[test]
fn the_dock_style_pickers_send_all_five_styles() {
    use fb_theme::look::Appearance;
    use slint::ComponentHandle;
    use std::cell::RefCell;
    use std::rc::Rc;
    let dir = tempfile::tempdir().unwrap();
    for setup in [false, true] {
        for (w, h) in [(1280u32, 800u32), (760, 640)] {
            let app = if setup {
                let a = m3_window(Appearance::Cream, w, h, dir.path());
                a.set_setup_step(1);
                a.set_dock_tiles(slint::ModelRc::new(slint::VecModel::from(
                    crate::dock_style::slint_tiles(
                        &Default::default(),
                        Appearance::Cream,
                        4,
                        [0xf2, 0x7a, 0x1a],
                    ),
                )));
                a
            } else {
                let mut t = crate::theme_glue::ThemeUi::new_with(dir.path(), Some(true));
                t.appearance = Appearance::Cream;
                h3_settings_window(&t, w, h, 0)
            };
            let picked = Rc::new(RefCell::new(Vec::new()));
            let p = picked.clone();
            app.global::<crate::Appear>()
                .on_dock_style_picked(move |i| p.borrow_mut().push(i));
            app.show().expect("shown");
            settle();
            let shot = app.window().take_snapshot().expect("a snapshot");
            if let Ok(d) = std::env::var("FB_LOOK_SHOT_DIR") {
                let name = if setup { "setup" } else { "settings" };
                let path = std::path::Path::new(&d).join(format!("dock-{name}-{w}x{h}.png"));
                let file = std::fs::File::create(path).expect("png file");
                let mut enc =
                    png::Encoder::new(std::io::BufWriter::new(file), shot.width(), shot.height());
                enc.set_color(png::ColorType::Rgba);
                enc.set_depth(png::BitDepth::Eight);
                enc.write_header()
                    .unwrap()
                    .write_image_data(shot.as_bytes())
                    .unwrap();
            }
            // On the settings page the chips can be below the fold: scroll down to them.
            for scroll in [0.0f32, 300.0, 600.0] {
                if !setup {
                    app.set_settings_scroll_y(-scroll);
                    settle();
                    let _ = app.window().take_snapshot().expect("a snapshot");
                }
                scan_dock_styles(app.window(), &picked, w, h);
            }
            let mut got = picked.borrow().clone();
            got.sort_unstable();
            got.dedup();
            assert_eq!(got, [0, 1, 2, 3, 4], "setup {setup} at {w}x{h}");
        }
    }
}

/// Split view (3A and 4A): the ring is drawn in the accent around the focused pane's box, on each window look, and
/// a light ground takes the darker accent ink.
#[test]
fn the_focused_panes_ring_draws_in_the_line_colour() {
    let app = window(0, 1200, 800, false, 0, true);
    let box_of = |x, w| crate::PaneBox { x, y: 3, w, h: 600 };
    app.set_panes_on(true);
    app.set_pane_grounds(slint::ModelRc::new(slint::VecModel::from(vec![
        box_of(3, 400),
        box_of(411, 400),
    ])));
    app.set_pane_ring(box_of(411, 400));
    let theme = app.global::<crate::Theme>();
    for light in [false, true] {
        theme.set_light(light);
        settle();
        let shot = app.window().take_snapshot().expect("a snapshot");
        let want = if light {
            theme.get_accent_ink()
        } else {
            theme.get_accent()
        };

        // The ring is 3 logical px out from the box and 2 thick: its left edge, half way down.
        let x = (app.get_page_x() + 411 - 2) as usize;
        let y = (app.get_page_y() + 300) as usize;
        let at = shot.as_slice()[y * shot.width() as usize + x];
        assert_eq!(
            (at.r, at.g, at.b),
            (want.red(), want.green(), want.blue()),
            "light {light}"
        );
    }
}

/// The .slint side of the drag: a held row reports the pointer's window coordinates, also past the sidebar, and a gap's
/// handle stands where the gap is drawn in the page area.
#[test]
fn a_held_row_and_a_gap_report_where_the_pointer_is() {
    use slint::platform::{PointerEventButton, WindowEvent};
    let app = window(0, 1200, 800, false, 0, false);
    app.set_panes_on(true);
    app.set_pane_gaps(slint::ModelRc::new(slint::VecModel::from(vec![
        crate::GapBox {
            x: 300,
            y: 10,
            w: 8,
            h: 400,
            row: true,
        },
    ])));
    type Heard = Vec<(&'static str, i32, f32, f32)>;
    let heard: std::rc::Rc<std::cell::RefCell<Heard>> = Default::default();
    let keep = heard.clone();
    app.on_tab_pressed(move |i, x, y| keep.borrow_mut().push(("press", i, x, y)));
    let keep = heard.clone();
    app.on_tab_moved(move |x, y| keep.borrow_mut().push(("move", 0, x, y)));
    let keep = heard.clone();
    app.on_gap_pressed(move |i, x, y| keep.borrow_mut().push(("gap", i, x, y)));
    let send = |e: WindowEvent| app.window().dispatch_event(e);
    let at = |x: f32, y: f32| slint::LogicalPosition::new(x, y);
    let button = PointerEventButton::Left;
    let drag = |from: slint::LogicalPosition, to: slint::LogicalPosition| {
        send(WindowEvent::PointerMoved { position: from });
        send(WindowEvent::PointerPressed {
            position: from,
            button,
        });
        send(WindowEvent::PointerMoved { position: to });
        send(WindowEvent::PointerReleased {
            position: to,
            button,
        });
    };
    let row = at(60.0, app.get_list_top() + 32.0 + 15.0);
    drag(row, at(700.0, 420.0));
    let gap = at(
        app.get_page_x() as f32 + 304.0,
        app.get_page_y() as f32 + 200.0,
    );
    drag(gap, gap);
    let heard = heard.borrow();
    assert_eq!(heard[0], ("press", 1, row.x, row.y), "{heard:?}");
    assert!(heard.contains(&("move", 0, 700.0, 420.0)), "{heard:?}");
    assert_eq!(heard.last(), Some(&("gap", 0, gap.x, gap.y)), "{heard:?}");
}

/// A right click cancels a held row. When its right button then goes up somewhere else, the next right click still
/// opens the row's menu.
#[test]
fn a_cancelled_drag_does_not_swallow_the_next_menu() {
    use slint::platform::{PointerEventButton, WindowEvent};
    let app = window(0, 1200, 800, false, 0, false);
    let menus: std::rc::Rc<std::cell::Cell<u32>> = Default::default();
    let cancels: std::rc::Rc<std::cell::Cell<u32>> = Default::default();
    let keep = menus.clone();
    app.on_tab_menu(move |_, _, _| keep.set(keep.get() + 1));
    let keep = cancels.clone();
    app.on_tab_cancelled(move || keep.set(keep.get() + 1));
    let position = slint::LogicalPosition::new(60.0, app.get_list_top() + 15.0);
    let press = |button| {
        app.window()
            .dispatch_event(WindowEvent::PointerPressed { position, button });
    };
    let release = |button| {
        app.window()
            .dispatch_event(WindowEvent::PointerReleased { position, button });
    };
    app.window()
        .dispatch_event(WindowEvent::PointerMoved { position });
    press(PointerEventButton::Left);
    press(PointerEventButton::Right);
    release(PointerEventButton::Left);
    assert_eq!((cancels.get(), menus.get()), (1, 0));
    press(PointerEventButton::Right);
    release(PointerEventButton::Right);
    assert_eq!(menus.get(), 1);
}

/// The tab menu's height in every combination of its rows, then pictures of the muted tab's menu and of a bookmark
/// menu.
fn menu_pictures(menu: &crate::PopupMenu, tone: &str) {
    menu.set_max_h(800.0);
    for bits in 0..128u32 {
        let on = |b: u32| bits & (1 << b) != 0;
        menu.set_can_sleep(on(0));
        menu.set_can_split(on(1));
        menu.set_in_split(on(2));
        menu.set_can_move(on(3));
        menu.set_web_tab(on(4));
        menu.set_has_link(on(5));
        menu.set_can_room(on(6));
        // New tab, New private window, Reload, Pin, Keep awake and Close always; 28 px a row, the line and the padding 17 px.
        let rows = 6
            + [0, 1, 3, 5, 6].into_iter().filter(|b| on(*b)).count()
            + if on(2) { 2 } else { 0 }
            + if on(4) { 2 } else { 0 };
        assert_eq!(
            menu.get_want_h(),
            (rows * 28 + 17) as f32,
            "bits {bits:07b}"
        );
    }
    // A short window: the panel stays inside it (the rows scroll).
    menu.set_max_h(200.0);
    assert_eq!(menu.get_want_h(), 192.0);
    menu.set_max_h(800.0);
    menu.set_in_split(true);
    menu.set_muted(true);
    menu.set_pinned(true);
    menu.set_keep_awake(true);
    let h = menu.get_want_h();
    menu.window()
        .set_size(slint::PhysicalSize::new(188, h as u32));
    assert!(save_win(&format!("h5-{tone}-menu-all"), menu.window()) > 1000);
    menu.set_tab(false);
    let strings = |v: &[&str]| {
        slint::ModelRc::new(slint::VecModel::from(
            v.iter()
                .map(|s| slint::SharedString::from(*s))
                .collect::<Vec<_>>(),
        ))
    };
    menu.set_items(strings(&[
        "Open in a new tab",
        "Remove",
        "Move to the top",
        "Move to Work",
    ]));
    menu.set_glyphs(strings(&["open-tab", "unstar", "top", "folder"]));
    menu.window().set_size(slint::PhysicalSize::new(208, 120));
    assert!(save_win(&format!("h5-{tone}-menu-bookmark"), menu.window()) > 1000);
    // The site card's question with a long name.
    menu.set_wide(true);
    menu.set_items(strings(&[
        "Forget:",
        "secure.login.accounts.",
        "shop-of-one-company.example",
        "Forget",
        "Cancel",
        "Data, history, zoom, permissions",
    ]));
    menu.set_glyphs(strings(&[
        "head", "head", "head", "danger", "close", "note",
    ]));
    menu.window().set_size(slint::PhysicalSize::new(248, 176));
    assert!(save_win(&format!("h5-{tone}-menu-site-long"), menu.window()) > 1000);
    // The card of a site with a bad certificate: what is wrong, and what can be done, stand out.
    menu.set_items(strings(&[
        "shop.example",
        "Not secure: bad certificate",
        "2 cookies, 4.0 KB stored",
        "3 requests blocked",
        "Clear data and reload",
        "Forget this site",
    ]));
    menu.set_glyphs(strings(&[
        "head", "warn", "note", "note", "reload", "trash",
    ]));
    assert!(save_win(&format!("h5-{tone}-menu-site-warn"), menu.window()) > 1000);
    menu.set_wide(false);
    let dock = [
        "left",
        "right",
        "undock",
        "toolbar",
        "unpin",
        "manage",
        "dock",
        "settings",
        "history",
        "downloads",
        "shield",
        "terminal",
        "extensions",
        "bookmarks",
        "room",
    ];
    menu.set_items(strings(&dock));
    menu.set_glyphs(strings(&dock));
    let h = dock.len() as u32 * 28 + 8;
    menu.window().set_size(slint::PhysicalSize::new(208, h));
    assert!(save_win(&format!("h5-{tone}-menu-tools"), menu.window()) > 1000);
}

/// The quick message bar's model list (docs/quick-message.md 2.7): the chip with its tool's icon, and the open list, dark
/// and light, wide and narrow: all inside the window, the chip always there (its icon alone in a narrow one).
#[test]
fn quick_model_list_pictures() {
    use crate::quick_agent::{self as qa, Agent};
    let _ = slint::platform::set_platform(Box::new(Headless));
    let dir = tempfile::tempdir().unwrap();
    let list = qa::list_rows(&Agent::ALL, |a| match a {
        Agent::Claude => qa::claude_models(),
        Agent::Codex => qa::codex_fallback(),
        Agent::Agy => qa::agy_fallback(),
    });
    for (tone, dark) in [("dark", true), ("light", false)] {
        let t = crate::theme_glue::ThemeUi::new_with(dir.path(), Some(dark));
        let l = t.look();
        for (size, width) in [("wide", 608u32), ("narrow", 330), ("tiny", 250)] {
            for (what, on, open, pending) in [
                ("sonnet", 2usize, false, false),
                ("list", 2, true, false),
                ("codex-restart", 4, false, true),
                ("list-end", list.len() - 1, true, false),
            ] {
                let q = crate::QuickWindow::new().expect("quick bar");
                crate::look::set_all(&q, &l.palette);
                q.set_open(true);
                for set in [
                    crate::QuickWindow::set_o_wide,
                    crate::QuickWindow::set_o_tall,
                    crate::QuickWindow::set_o_fill,
                    crate::QuickWindow::set_o_content,
                    crate::QuickWindow::set_o_ring,
                ] {
                    set(&q, 1.0);
                }
                q.set_has_models(true);
                q.set_can_pick(true);
                q.set_agent_icon(list[on].agent.index());
                q.set_agent_name(list[on].agent.name().into());
                q.set_to_name(list[on].agent.name().into());
                q.set_model_name(list[on].model.name.as_str().into());
                q.set_model_on(on as i32);
                q.set_pending(pending);
                q.set_note_text("Restarts the terminal with Codex".into());
                let rows: Vec<_> = (list.iter().enumerate())
                    .map(|(i, r)| crate::PickRow {
                        name: r.model.name.as_str().into(),
                        on: i == on,
                        hint: "".into(),
                        icon: r.agent.index(),
                        first: i > 0 && list[i - 1].agent != r.agent,
                    })
                    .collect();
                q.set_model_rows(slint::ModelRc::new(slint::VecModel::from(rows)));
                if open {
                    q.set_menu(2);
                }
                let h = q.get_tallest() + q.get_extra_h();
                q.window()
                    .set_size(slint::PhysicalSize::new(width, h.ceil() as u32));
                q.show().expect("shown");
                settle();
                if open {
                    // As the keys open it: the row in use is in view.
                    q.set_menu(0);
                    q.invoke_open_models();
                    settle();
                }
                let name = format!("models-{tone}-{size}-{what}");
                assert!(save_win(&name, q.window()) > 100);
                let (w, h) = (width as f32, h + SLACK);
                assert!(
                    q.get_chip_cx() > q.get_full_x() && q.get_chip_cx() < q.get_send_cx(),
                    "{name}: the chip is in the bar"
                );
                if open {
                    let (x, y) = (q.get_menu_x(), q.get_menu_y());
                    assert!(x >= 0.0 && x + q.get_menu_w() <= w, "{name}: {x}");
                    assert!(y >= 0.0 && y + q.get_menu_h() <= h, "{name}: {y}");
                    assert_eq!(q.get_hi(), on as i32, "{name}");
                    let row = q.get_row0_cy() + q.get_row_h() * on as f32;
                    assert!(
                        row > y && row < y + q.get_menu_h(),
                        "{name}: the row in use is in view"
                    );
                }
            }
        }
    }
}

/// The quick message bar's attachment chip, its target button and the saved prompts' menu (docs/quick-message.md 2.9),
/// the outline on the page and the settings page's box, dark and light, wide and narrow.
#[test]
fn quick_attach_pictures() {
    let _ = slint::platform::set_platform(Box::new(Headless));
    let dir = tempfile::tempdir().unwrap();
    let row = |name: &str, hint: &str| crate::PickRow {
        name: name.into(),
        on: false,
        hint: hint.into(),
        icon: -1,
        first: false,
    };
    for (tone, dark) in [("dark", true), ("light", false)] {
        let t = crate::theme_glue::ThemeUi::new_with(dir.path(), Some(dark));
        let l = t.look();
        for (size, width) in [("wide", 608u32), ("narrow", 330), ("tiny", 250)] {
            for (what, text, label, element, menu) in [
                ("empty", "", "", false, 0),
                (
                    "selection",
                    "What does this mean?",
                    "The delivery takes between three and five working days, or more",
                    false,
                    0,
                ),
                ("element", "", "button \"Buy now\"", true, 0),
                (
                    "lines",
                    "one\ntwo\nthree\nfour",
                    "button \"Buy now\"",
                    true,
                    0,
                ),
                ("prompts", "/s", "", false, 3),
                (
                    "prompts-chip",
                    "/s",
                    "Only the start: The delivery takes between three and five days",
                    false,
                    3,
                ),
                ("note", "", "note", false, 0),
            ] {
                let q = crate::QuickWindow::new().expect("quick bar");
                crate::look::set_all(&q, &l.palette);
                q.set_open(true);
                q.set_o_wide(1.0);
                q.set_o_tall(1.0);
                q.set_o_fill(1.0);
                q.set_o_content(1.0);
                q.set_o_ring(1.0);
                q.set_has_models(true);
                q.set_can_pick(true);
                q.set_text(text.into());
                if what == "note" {
                    q.set_attach_note("The page changed, nothing was picked.".into());
                } else {
                    q.set_attach_label(label.into());
                }
                q.set_attach_element(element);
                q.set_prompt_rows(slint::ModelRc::new(slint::VecModel::from(vec![
                    row("/summary", "Sum up this page in five short points."),
                    row(
                        "/simple",
                        "Explain this in plain words, for a person new to it.",
                    ),
                    row("/a name that is a good deal longer", "And its text"),
                ])));
                q.set_kb(true);
                q.set_menu(menu);
                let h = q.get_tallest() + q.get_extra_h();
                q.window()
                    .set_size(slint::PhysicalSize::new(width, h.ceil() as u32));
                q.show().expect("shown");
                settle();
                let name = format!("attach-{tone}-{size}-{what}");
                assert!(save_win(&name, q.window()) > 100);
                // Everything is inside the window, the chip over the pill.
                let (w, h) = (width as f32, h + SLACK);
                if label.is_empty() {
                    assert_eq!((q.get_att_w(), q.get_att_h()), (0.0, 0.0));
                } else {
                    let (x, y) = (q.get_att_x(), q.get_att_y());
                    assert!(x >= 0.0 && x + q.get_att_w() <= w, "{name}: {x}");
                    assert!(y >= 0.0, "{name}: the chip's top is at {y}");
                    assert!(y + q.get_att_h() <= q.get_full_y(), "{name}");
                }
                if menu != 0 {
                    let (x, y) = (q.get_menu_x(), q.get_menu_y());
                    assert!(x >= 0.0 && x + q.get_menu_w() <= w, "{name}: {x}");
                    assert!(y >= 0.0 && y + q.get_menu_h() <= h, "{name}: {y}");
                    let chip = q.get_att_h() > 0.0;
                    assert!(!chip || y + q.get_menu_h() <= q.get_att_y(), "{name}");
                }
                assert_eq!(q.get_pick_cx() > 0.0, size == "wide", "{name}: the button");
            }
        }
        // The outline on the page, under the window's top and at its foot.
        let app = window(1, 1100, 700, false, 2, true);
        crate::look::set_all(&app, &l.palette);
        let mut still = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(
            u32::try_from(app.get_page_w()).unwrap(),
            u32::try_from(app.get_page_h()).unwrap(),
        );
        let ground = if dark { 40 } else { 250 };
        still
            .make_mut_slice()
            .fill(slint::Rgba8Pixel::new(ground, ground, ground, 255));
        app.set_still(slint::Image::from_rgba8(still));
        app.set_has_still(true);
        app.set_show_still(true);
        app.set_picking(true);
        save_png(&format!("pick-{tone}-none"), &app);
        app.set_pick_label("button \"Buy now\"".into());
        let foot = app.get_page_h() - 60;
        for (at, y, h) in [("middle", 200, 60), ("top", 0, 40), ("foot", foot, 60)] {
            app.set_pick_box(crate::PaneBox {
                x: 120,
                y,
                w: 240,
                h,
            });
            save_png(&format!("pick-{tone}-{at}"), &app);
        }
        app.set_pick_cross(crate::PaneBox {
            x: 300,
            y: foot + 30,
            w: 1,
            h: 1,
        });
        app.set_pick_miss(true);
        save_png(&format!("pick-{tone}-keys"), &app);
        crate::look::apply_theme(&l.palette, dark, false);
        for (w, h) in [(1100, 760), (560, 560)] {
            let app = h3_settings_window(&t, w, h, 7);
            app.set_settings_query("saved prompts".into());
            save_png(&format!("prompts-{tone}-{w}-empty"), &app);
            app.set_prompts_box(
                "summary: Sum up this page in five short points.\nfix: Fix this, then:\n  run the tests"
                    .into(),
            );
            app.set_prompts_note("Line 3 is not saved: there is no text after the colon.".into());
            save_png(&format!("prompts-{tone}-{w}"), &app);
        }
    }
    crate::look::apply_theme(
        &fb_theme::look::Appearance::Dark.resolve().palette,
        true,
        false,
    );
}

/// The settings page's saved prompts: the box grows with its text, and the line with the caret stays in the window; a
/// wrong line is said at a long box's foot too.
#[test]
fn the_caret_stays_in_view_in_the_prompts_box() {
    use slint::platform::{Key, WindowEvent};
    let _ = slint::platform::set_platform(Box::new(Headless));
    let dir = tempfile::tempdir().unwrap();
    let t = crate::theme_glue::ThemeUi::new_with(dir.path(), Some(true));
    let app = h3_settings_window(&t, 900, 520, 7);
    app.set_settings_query("saved prompts".into());
    app.set_prompts_box(
        (0..12)
            .map(|i| format!("p{i}: x\n"))
            .collect::<String>()
            .into(),
    );
    settle();
    app.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    let shot = |name: &str| save_png(name, &app);
    shot("prompts-caret-before");
    let press = |text: slint::SharedString| {
        app.window()
            .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        app.window()
            .dispatch_event(WindowEvent::KeyReleased { text });
        settle();
    };
    // Into the box by a click: the first place down the page's middle where a letter changes it.
    let before = app.get_prompts_box();
    let button = slint::platform::PointerEventButton::Left;
    let inside = (300u16..500).step_by(16).any(|y| {
        let position = slint::LogicalPosition::new(600.0, f32::from(y));
        for e in [
            WindowEvent::PointerMoved { position },
            WindowEvent::PointerPressed { position, button },
            WindowEvent::PointerReleased { position, button },
        ] {
            app.window().dispatch_event(e);
        }
        press("z".into());
        app.get_prompts_box() != before
    });
    assert!(inside, "the box has the keys");
    let mut last = app.get_settings_scroll_y();
    for i in 0..30 {
        press(Key::DownArrow.into());
        if i > 12 {
            press(Key::Return.into());
        }
    }
    let down = app.get_settings_scroll_y();
    assert!(down < last - 100.0, "{down} after {last}");
    // Not past the page's end.
    assert!(app.get_settings_content_h() + down > 200.0);
    app.set_prompts_note("Line 3 is not saved: there is no text after the colon.".into());
    // What is wrong is said under the long box too, in sight with the next letter.
    press("w".into());
    shot("prompts-caret-after");
    let down = app.get_settings_scroll_y();
    assert!(down < last - 100.0);
    last = down;
    for _ in 0..40 {
        press(Key::UpArrow.into());
    }
    assert!(app.get_settings_scroll_y() > last + 100.0, "and up again");
}

/// The bar's keys for them: Alt+P picks, Backspace in the empty field takes the chip away, the prompts' menu takes Up,
/// Down, Enter and Escape and leaves the rest to the field.
#[test]
fn the_quick_bar_s_attach_and_prompt_keys() {
    use slint::platform::{Key, WindowEvent};
    let _ = slint::platform::set_platform(Box::new(Headless));
    let q = crate::QuickWindow::new().expect("quick bar");
    q.window().set_size(slint::PhysicalSize::new(608, 400));
    q.set_open(true);
    q.set_o_wide(1.0);
    q.set_o_tall(1.0);
    q.set_o_fill(1.0);
    q.set_o_content(1.0);
    q.show().expect("shown");
    q.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    q.invoke_show_bar();
    let log = std::rc::Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
    let note = |what: &'static str| {
        let log = std::rc::Rc::clone(&log);
        move || log.borrow_mut().push(what.into())
    };
    q.on_pick(note("pick"));
    q.on_attach_remove(note("remove"));
    q.on_escape(note("escape"));
    q.on_prompts_closed(note("closed"));
    let l = std::rc::Rc::clone(&log);
    q.on_prompt_picked(move |i| l.borrow_mut().push(format!("prompt {i}")));
    let l = std::rc::Rc::clone(&log);
    q.on_typed(move |t| l.borrow_mut().push(format!("typed {t}")));
    let l = std::rc::Rc::clone(&log);
    q.on_submit(move |t| l.borrow_mut().push(format!("submit {t}")));
    let press = |text: slint::SharedString| {
        q.window()
            .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        q.window().dispatch_event(WindowEvent::KeyReleased { text });
        std::mem::take(&mut *log.borrow_mut())
    };
    let alt_p = || {
        let alt = slint::SharedString::from(Key::Alt);
        q.window()
            .dispatch_event(WindowEvent::KeyPressed { text: alt.clone() });
        let seen = press("p".into());
        q.window()
            .dispatch_event(WindowEvent::KeyReleased { text: alt });
        seen
    };
    // With nothing to pick here too: the bar says so.
    assert_eq!(alt_p(), ["pick"]);
    q.set_can_pick(true);
    assert_eq!(alt_p(), ["pick"]);
    assert_eq!(q.get_text(), "");
    assert!(press(Key::Backspace.into()).is_empty(), "no chip");
    q.set_attach_label("x".into());
    assert_eq!(press("a".into()), ["typed a"]);
    assert_eq!(press(Key::Backspace.into()), ["typed "], "the text first");
    assert_eq!(press(Key::Backspace.into()), ["remove"]);
    // The prompts' menu.
    let row = |name: &str| crate::PickRow {
        name: name.into(),
        on: false,
        hint: "x".into(),
        icon: -1,
        first: false,
    };
    q.set_prompt_rows(slint::ModelRc::new(slint::VecModel::from(vec![
        row("/one"),
        row("/two"),
    ])));
    press("/".into());
    q.set_menu(3);
    press(Key::DownArrow.into());
    assert_eq!(q.get_hi(), 1);
    press(Key::Home.into());
    assert_eq!(q.get_hi(), 1, "Home is the field's");
    assert_eq!(press(Key::Return.into()), ["prompt 1"]);
    assert_eq!(q.get_menu(), 0);
    q.set_menu(3);
    assert_eq!(press(Key::Escape.into()), ["closed"], "the bar stays");
    assert_eq!(press(Key::Return.into()), ["submit /"]);
    // More rows than the menu shows: it opens at its top each time, whatever was scrolled to before.
    let many: Vec<_> = (0..12).map(|i| row(&format!("/p{i}"))).collect();
    q.set_prompt_rows(slint::ModelRc::new(slint::VecModel::from(many)));
    q.invoke_show_prompts(0);
    settle();
    let top = q.get_row0_cy() - q.get_menu_y();
    for _ in 0..11 {
        press(Key::DownArrow.into());
    }
    assert_eq!(q.get_hi(), 11);
    assert!(q.get_row0_cy() - q.get_menu_y() < top - 60.0, "it scrolled");
    q.invoke_show_prompts(0);
    settle();
    assert_eq!((q.get_hi(), q.get_kb()), (0, true));
    assert!((q.get_row0_cy() - q.get_menu_y() - top).abs() < 0.5);
    // No row under the ring: Enter sends the text, and an arrow goes to the first or the last row.
    q.invoke_show_prompts(-1);
    assert_eq!(press(Key::Return.into()), ["submit /"]);
    q.invoke_show_prompts(-1);
    press(Key::UpArrow.into());
    assert_eq!(q.get_hi(), 11);
    q.invoke_show_prompts(-1);
    press(Key::DownArrow.into());
    assert_eq!(press(Key::Return.into()), ["prompt 0"]);
    q.invoke_fill("æ b".into(), 4);
    assert_eq!(press("c".into()), ["typed æ bc"], "the caret is at the end");
}

type Hide = fn(&crate::AppWindow, bool);
const HIDES: [(&str, Hide); 6] = [
    ("collapse", crate::AppWindow::set_show_collapse),
    ("back", crate::AppWindow::set_show_back),
    ("forward", crate::AppWindow::set_show_forward),
    ("reload", crate::AppWindow::set_show_reload),
    ("star", crate::AppWindow::set_show_star),
    ("new-tab", crate::AppWindow::set_show_new_tab),
];

/// A hidden button leaves no gap: the row holds at every size with each one hidden and with all, and in Classic the field
/// starts further left for each of its own.
#[test]
fn hidden_buttons_leave_no_gap() {
    for look in 0..3 {
        for (w, h) in [(560u32, 400u32), (900, 640)] {
            for gone in 0..=HIDES.len() {
                let app = window(look, w, h, false, 0, true);
                let before = app.get_layout_facts().field_x;
                let mut name = format!("look {look} {w}x{h} without");
                for (i, (what, hide)) in HIDES.iter().enumerate() {
                    if gone == i || gone == HIDES.len() {
                        hide(&app, false);
                        name = format!("{name} {what}");
                    }
                }
                settle();
                check_top_row(&app, &name);
                check_sidebar(&app, &name, h as f32);
                check_page(&app, &name, w as f32, h as f32);
                let moved = before - app.get_layout_facts().field_x;
                if look == 0 && w == 900 {
                    let want = match gone {
                        0 => 30.0,
                        1..=3 => 28.0,
                        6 => 120.0,
                        _ => 0.0,
                    };
                    assert!(
                        (moved - want).abs() <= SLACK,
                        "{name}: the field moved {moved}"
                    );
                }
            }
        }
    }
}

/// A right click on the sidebar's empty space, and on its New tab row, asks for the sidebar's menu; one on a tab does not.
#[test]
fn a_right_click_on_empty_sidebar_space_asks_for_its_menu() {
    use slint::platform::{PointerEventButton, WindowEvent};
    for collapsed in [false, true] {
        let app = window(1, 900, 640, collapsed, 0, true);
        settle();
        let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let tabs = std::rc::Rc::new(std::cell::Cell::new(0));
        let (to, t) = (seen.clone(), tabs.clone());
        app.on_side_menu(move |x, y| to.borrow_mut().push((x, y)));
        app.on_tab_menu(move |_, _, _| t.set(t.get() + 1));
        let click = |x: f32, y: f32| {
            let position = slint::LogicalPosition::new(x, y);
            let button = PointerEventButton::Right;
            for e in [
                WindowEvent::PointerMoved { position },
                WindowEvent::PointerPressed { position, button },
                WindowEvent::PointerReleased { position, button },
            ] {
                app.window().dispatch_event(e);
            }
        };
        let f = app.get_layout_facts();
        let (x, row) = (f.side_right / 2.0, f.new_tab_y + 15.0);
        click(x, row + 80.0);
        click(x, row);
        assert_eq!(
            *seen.borrow(),
            [(x, row + 80.0), (x, row)],
            "collapsed {collapsed}"
        );
        click(x, row - 32.0);
        assert_eq!(
            (seen.borrow().len(), tabs.get()),
            (2, 1),
            "a tab has its own menu"
        );
        // The row hidden, its place is empty space.
        app.set_show_new_tab(false);
        click(x, row);
        assert_eq!(seen.borrow().len(), 3);
    }
}

/// Pictures: the window with the buttons hidden, the sidebar's menu and "Manage toolbar".
#[test]
fn sidebar_menu_pictures() {
    use crate::toolbar::{Button, Pins, Tool, glyphs, manage_rows, menu};
    let l = fb_theme::look::Appearance::Dark.resolve();
    crate::look::apply_theme(&l.palette, l.dark, false);
    let app = window(1, 1100, 640, false, 0, true);
    crate::look::join(&app, &app);
    app.set_can_star(true);
    save_png("hide-none", &app);
    for (_, hide) in [HIDES[0], HIDES[2]] {
        hide(&app, false);
    }
    save_png("hide-two", &app);
    let mut pins = Pins::default();
    pins.set(&Tool::Button(Button::Collapse), false);
    pins.set(&Tool::Button(Button::Forward), false);
    let side = Tool::Sidebar {
        collapsed: false,
        reopen: true,
        private: false,
        chat: false,
    };
    let list = Tool::Manage(manage_rows(pins, &[], |_| false));
    let own = Tool::Button(Button::Collapse);
    for (name, tool) in [("side", side), ("manage", list), ("button", own)] {
        let w = crate::PopupMenu::new().expect("menu");
        crate::look::join(&w, &app);
        let strings = |v: Vec<String>| {
            let v: Vec<slint::SharedString> = v.into_iter().map(Into::into).collect();
            slint::ModelRc::new(slint::VecModel::from(v))
        };
        w.set_items(strings(menu(&tool).into_iter().map(|(_, t)| t).collect()));
        w.set_glyphs(strings(glyphs(&tool).into_iter().map(Into::into).collect()));
        let size = slint::PhysicalSize::new(w.get_want_w() as u32, w.get_want_h() as u32);
        w.window().set_size(size);
        w.show().expect("shown");
        assert!(save_win(&format!("menu-{name}"), w.window()) > 1000);
    }
}
