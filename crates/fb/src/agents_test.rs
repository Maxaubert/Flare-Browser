//! The agent list in the sidebar and the card's foot line, headless (docs/quick-message.md 2.8): their room, a click,
//! and pictures (under `FB_LOOK_SHOT_DIR` when it is set).

use slint::ComponentHandle;
use slint::platform::{PointerEventButton, WindowEvent};

use crate::layout_test::window;
use crate::{AgentRow, AppWindow, Motion};

const SLACK: f32 = 1.5;

fn agent(id: u64, icon: i32, line1: &str, line2: &str, needs: bool) -> AgentRow {
    AgentRow {
        id: id.to_string().into(),
        window: i32::from(id == 2_000_001),
        icon,
        line1: line1.into(),
        line2: line2.into(),
        needs,
    }
}

pub(crate) fn some(n: usize) -> Vec<AgentRow> {
    let all = [
        agent(
            1,
            0,
            "Find a usb-c cable under 200 kr",
            "Working \u{b7} 4 min \u{b7} Claude",
            false,
        ),
        agent(
            1_000_001,
            0,
            "Rewrite the report's introduction",
            "Needs you \u{b7} now \u{b7} Claude 2",
            true,
        ),
        agent(2_000_001, 1, "Codex", "Running \u{b7} 12 min", false),
        // A long name takes the line's end, never the state.
        agent(
            3_000_001,
            3,
            "Sort the photos of the summer",
            "Gone \u{b7} 1 h \u{b7} My very own home-made assistant",
            false,
        ),
        agent(4_000_001, 2, "Antigravity", "Running \u{b7} now", false),
        agent(5_000_001, 0, "Claude 3", "Ready \u{b7} now", false),
    ];
    all.into_iter().take(n).collect()
}

pub(crate) fn set(app: &AppWindow, rows: Vec<AgentRow>) {
    app.set_agents(slint::ModelRc::new(slint::VecModel::from(rows)));
}

pub(crate) fn save(name: &str, w: &slint::Window) {
    std::thread::sleep(std::time::Duration::from_millis(200));
    slint::platform::update_timers_and_animations();
    let shot = w.take_snapshot().expect("a snapshot");
    let Ok(dir) = std::env::var("FB_LOOK_SHOT_DIR") else {
        return;
    };
    let path = std::path::Path::new(&dir).join(format!("{name}.png"));
    let file = std::fs::File::create(path).expect("png file");
    let mut enc = png::Encoder::new(file, shot.width(), shot.height());
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()
        .and_then(|mut w| w.write_image_data(shot.as_bytes()))
        .expect("png data");
}

/// The tab list, the agents and the foot dock never overlap, in every look, open and as the rail, in small windows; the
/// agents take at most 40 % of the room and one row at least, and none at all with no agents.
#[test]
fn the_agents_keep_clear_of_the_tabs_and_the_dock() {
    for look in 0..3 {
        for (w, h) in [(560u32, 400u32), (560, 720), (900, 640), (1400, 1000)] {
            for collapsed in [false, true] {
                let app = window(look, w, h, collapsed, 0, false);
                app.global::<Motion>().set_reduce(true);
                let bare = app.get_layout_facts();
                let name = format!("look {look} {w}x{h} collapsed {collapsed}");
                assert!(bare.agents_h.abs() < f32::EPSILON, "{name}: none, no room");
                let slot = if collapsed { 36.0 } else { 46.0 };
                for n in [1, 2, 6] {
                    set(&app, some(n));
                    let f = app.get_layout_facts();
                    let (list_end, end) = (f.tab_list_y + f.tab_list_h, f.agents_y + f.agents_h);
                    assert!(
                        list_end <= f.agents_y + SLACK && end <= f.foot_y + SLACK,
                        "{name}, {n}: list to {list_end}, agents {} to {end}, foot {}",
                        f.agents_y,
                        f.foot_y
                    );
                    assert!(
                        f.foot_y - end < 14.0,
                        "{name}, {n}: right above the foot, {end} of {}",
                        f.foot_y
                    );
                    assert!(f.agents_h >= slot, "{name}, {n}: a row at least");
                    assert!(
                        f.agents_h <= (bare.tab_list_h * 0.4).max(slot) + 9.0 + SLACK,
                        "{name}, {n}: {} of {}",
                        f.agents_h,
                        bare.tab_list_h
                    );
                    assert!((f.tab_list_y - bare.tab_list_y).abs() < SLACK);
                    assert!(
                        (f.tab_rows_y - bare.tab_rows_y).abs() < SLACK,
                        "{name}, {n}: the tabs do not move"
                    );
                }
                set(&app, Vec::new());
                assert_eq!(app.get_layout_facts(), bare, "{name}: back as it was");
            }
        }
    }
}

/// A click on a row says its terminal tab, open and in the rail.
#[test]
fn a_click_on_a_row_opens_its_agent() {
    for collapsed in [false, true] {
        let app = window(1, 900, 640, collapsed, 0, false);
        app.global::<Motion>().set_reduce(true);
        set(&app, some(3));
        let got = std::rc::Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
        let g = std::rc::Rc::clone(&got);
        app.on_agent_open(move |id| g.borrow_mut().push(id.into()));
        let f = app.get_layout_facts();
        let slot = if collapsed { 36.0 } else { 46.0 };
        let at = |i: f32| slint::LogicalPosition::new(22.0, f.agents_y + 8.0 + slot * (i + 0.5));
        for i in [1.0, 0.0] {
            let (position, button) = (at(i), PointerEventButton::Left);
            let w = app.window();
            w.dispatch_event(WindowEvent::PointerMoved { position });
            w.dispatch_event(WindowEvent::PointerPressed { position, button });
            w.dispatch_event(WindowEvent::PointerReleased { position, button });
        }
        assert_eq!(*got.borrow(), ["1000001", "1"], "collapsed {collapsed}");
    }
}

/// Review of PR 190: with more agents than rows, one that asked could be out of sight. It scrolls into sight, up or
/// down, but not under the pointer.
#[test]
fn an_agent_that_asks_comes_into_sight() {
    use slint::Model;
    let app = window(1, 560, 400, false, 0, false);
    app.global::<Motion>().set_reduce(true);
    let rows = std::rc::Rc::new(slint::VecModel::from(some(6)));
    app.set_agents(slint::ModelRc::from(std::rc::Rc::clone(&rows)));
    let asks = |i: usize, needs: bool| {
        rows.set_row_data(
            i,
            AgentRow {
                needs,
                ..rows.row_data(i).unwrap()
            },
        );
        let _ = app.window().take_snapshot();
        slint::platform::update_timers_and_animations();
        app.get_layout_facts().agents_scroll
    };
    assert!(asks(1, false).abs() < SLACK);
    let room = app.get_layout_facts().agents_h - 9.0;
    assert!(room < 46.0 * 4.0, "a small window shows few: {room}");
    let at = asks(4, true);
    assert!((at - (5.0 * 46.0 - room)).abs() < SLACK, "down to it: {at}");
    let at = asks(4, false);
    assert!((at - (5.0 * 46.0 - room)).abs() < SLACK, "it stays: {at}");
    assert!(asks(0, true).abs() < SLACK, "up to the first");
    // The pointer on a row: nothing moves under it.
    let f = app.get_layout_facts();
    let position = slint::LogicalPosition::new(22.0, f.agents_y + 20.0);
    app.window()
        .dispatch_event(WindowEvent::PointerMoved { position });
    assert!(asks(5, true).abs() < SLACK, "not under the pointer");
}

#[test]
fn the_agents_draw() {
    for (tone, pal, dark) in [
        ("dark", fb_theme::look::Palette::dark(), true),
        ("light", fb_theme::look::Palette::light(), false),
    ] {
        crate::look::apply_theme(&pal, dark, false);
        for (size, w, h, collapsed) in [
            ("open", 900, 560, false),
            ("rail", 900, 560, true),
            ("small", 560, 400, false),
        ] {
            let app = window(1, w, h, collapsed, 0, false);
            app.global::<Motion>().set_reduce(true);
            crate::look::join(&app, &app);
            // As `split_glue.rs` sets it.
            app.global::<crate::Theme>().set_light(!dark);
            set(&app, some(6));
            app.set_agent_front("1".into());
            save(&format!("agents-{size}-{tone}"), app.window());
            app.set_agent_front("1000001".into());
            save(&format!("agents-{size}-asks-{tone}"), app.window());
        }
        // The line around a row that waits, in the rail, is seen on the sidebar.
        let rgb = |c: slint::Color| [c.red(), c.green(), c.blue()];
        let app = window(1, 560, 400, true, 0, false);
        crate::look::join(&app, &app);
        let t = app.global::<crate::Theme>();
        t.set_light(!dark);
        let k = crate::foot_dock::contrast(rgb(t.invoke_accent_line()), rgb(t.get_side()));
        assert!(k >= 3.0, "{tone}: {k}");
        // The card's foot line, under a short notice.
        let app = AppWindow::new().expect("the window");
        let card = crate::CardWindow::new().expect("the card");
        crate::look::join(&card, &app);
        card.set_mode(3);
        card.set_heading("Claude needs you".into());
        card.set_has_verdict(true);
        card.set_verdict(slint::StyledText::from_plain_text(
            "Claude needs your permission to use Bash",
        ));
        card.set_action("Open terminal".into());
        let bare = card.get_want_h();
        card.set_foot_note("Claude 2 \u{b7} 1 more waiting".into());
        assert!((card.get_want_h() - bare - 32.0).abs() < 0.1);
        // Its width first (the words wrap to it), then the height it wants.
        card.window()
            .set_size(slint::LogicalSize::new(340.0, 200.0));
        card.show().expect("shown");
        let h = card.get_want_h();
        assert!((80.0..200.0).contains(&h), "a short card: {h}");
        card.window().set_size(slint::LogicalSize::new(340.0, h));
        save(&format!("agents-card-{tone}"), card.window());
        // Under a question the line starts where the question does.
        card.set_mode(2);
        card.set_heading("Which one do you want?".into());
        card.set_question_header("Cable".into());
        card.window()
            .set_size(slint::LogicalSize::new(340.0, card.get_want_h()));
        save(&format!("agents-card-asks-{tone}"), card.window());
        // The full reply says whose it is, at its head and in its field.
        card.set_foot_note("Claude 2".into());
        card.set_agent_name("Claude 2".into());
        card.set_heading("Kjell is cheapest, at 189 kr with the cable in stock in town".into());
        card.set_mode(1);
        card.window()
            .set_size(slint::LogicalSize::new(420.0, 180.0));
        save(&format!("agents-full-{tone}"), card.window());
    }
    crate::look::apply_theme(
        &fb_theme::look::Appearance::Dark.resolve().palette,
        true,
        false,
    );
}

/// The row of a tab says which agent works in it, open and in the rail.
#[test]
fn a_tab_shows_the_agent_at_work_in_it() {
    use slint::Model;
    for (tone, pal, dark) in [
        ("dark", fb_theme::look::Palette::dark(), true),
        ("light", fb_theme::look::Palette::light(), false),
    ] {
        crate::look::apply_theme(&pal, dark, false);
        for collapsed in [false, true] {
            let app = window(1, 900, 560, collapsed, 0, false);
            app.global::<Motion>().set_reduce(true);
            crate::look::join(&app, &app);
            app.global::<crate::Theme>().set_light(!dark);
            let first = app.get_rows().row_data(0).expect("a row");
            let rows = [
                ("USB-C cables - Kjell & Company", 0, false),
                ("USB-C to USB-C cable 2 m - Komplett", 1, true),
                ("Weekend weather in Bergen - Yr", 2, false),
                ("Cheapest price for USB-C cables", 3, false),
                ("Front page - NRK", 0, false),
            ];
            let rows = rows.map(|(title, agent, pinned)| crate::TabRow {
                id: title.into(),
                title: title.into(),
                active: agent == 0 && title.starts_with("USB"),
                agent,
                pinned,
                ..first.clone()
            });
            app.set_rows(slint::ModelRc::new(slint::VecModel::from(rows.to_vec())));
            let name = if collapsed { "rail" } else { "open" };
            save(&format!("agent-tabs-{name}-{tone}"), app.window());
        }
    }
    crate::look::apply_theme(
        &fb_theme::look::Appearance::Dark.resolve().palette,
        true,
        false,
    );
}
