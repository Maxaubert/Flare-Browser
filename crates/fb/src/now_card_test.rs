//! The now playing card in the sidebar, headless (docs/now-playing.md): its room, its buttons, and pictures (under
//! `FB_LOOK_SHOT_DIR` when it is set).

use slint::ComponentHandle;
use slint::platform::{PointerEventButton, WindowEvent};

use crate::agents_test::{save, set, some};
use crate::layout_test::window;
use crate::{Motion, NowCard};

const SLACK: f32 = 1.5;

fn card() -> NowCard {
    NowCard {
        shown: true,
        title: "How the northern lights are made, and where to see them".into(),
        site: "video.example.com".into(),
        icon: Default::default(),
        has_icon: false,
        playing: true,
        controls: true,
        skip: true,
        can_float: true,
        floating: false,
        float_key: "Alt+V".into(),
    }
}

/// The tabs, the agents, the card and the dock never overlap, and the tabs keep two rows: in the smallest window the
/// card gives way.
#[test]
fn the_card_keeps_clear_of_the_rest() {
    for look in 0..3 {
        for (w, h) in [(560u32, 400u32), (560, 720), (900, 640), (1400, 1000)] {
            for collapsed in [false, true] {
                for n in [0, 1, 6] {
                    let app = window(look, w, h, collapsed, 0, false);
                    app.global::<Motion>().set_reduce(true);
                    set(&app, some(n));
                    let bare = app.get_layout_facts();
                    let name = format!("look {look} {w}x{h} collapsed {collapsed} agents {n}");
                    assert!(bare.now_h.abs() < f32::EPSILON, "{name}: none, no room");
                    for controls in [true, false] {
                        app.set_now_card(NowCard { controls, ..card() });
                        let f = app.get_layout_facts();
                        let shown = f.now_h > 0.0;
                        assert!(
                            shown || (h == 400 && (n > 0 || collapsed)),
                            "{name}: no card with room for it"
                        );
                        if shown {
                            assert!(f.tab_list_h >= 64.0 - SLACK, "{name}: {}", f.tab_list_h);
                            let (list, agents) =
                                (f.tab_list_y + f.tab_list_h, f.agents_y + f.agents_h);
                            assert!(
                                list <= f.agents_y + SLACK && agents <= f.now_y + SLACK,
                                "{name}: list to {list}, agents to {agents}, card {}",
                                f.now_y
                            );
                            assert!(
                                (0.0..14.0).contains(&(f.foot_y - f.now_y - f.now_h + SLACK)),
                                "{name}: right above the foot"
                            );
                        }
                        assert!((f.tab_rows_y - bare.tab_rows_y).abs() < SLACK);
                    }
                    app.set_now_card(NowCard::default());
                    assert_eq!(app.get_layout_facts(), bare, "{name}: back as it was");
                }
            }
        }
    }
}

/// Audit 2026-12-25: the smallest window's rail had room for one tab and a half beside a room and an agent.
#[test]
fn the_smallest_rail_keeps_two_tab_rows() {
    let (w, h) = fb_win::window_state::MIN_WINDOW;
    let p = fb_theme::look::Palette::dark();
    for look in 0..3 {
        let app = window(look, w as u32, h as u32, true, 0, false);
        app.global::<Motion>().set_reduce(true);
        crate::rooms_test::set(&app, &p, &["Work", "Home"], 0);
        for n in [1, 6] {
            set(&app, some(n));
            app.set_now_card(card());
            let f = app.get_layout_facts();
            assert!(f.agents_h >= 36.0, "look {look}, {n}: the agent stays");
            assert!(f.tab_list_h >= 64.0, "look {look}, {n}: {}", f.tab_list_h);
        }
    }
}

#[test]
fn the_cards_buttons() {
    let clicks = |collapsed: bool, c: NowCard, at: &[(f32, f32)]| {
        let app = window(1, 900, 640, collapsed, 0, false);
        app.global::<Motion>().set_reduce(true);
        app.set_now_card(c);
        let got = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let g = std::rc::Rc::clone(&got);
        app.on_media(move |i| g.borrow_mut().push(i));
        let f = app.get_layout_facts();
        for (x, y) in at {
            let x = if *x < 0.0 { f.side_right + x } else { *x };
            let position = slint::LogicalPosition::new(x, f.now_y + y);
            let button = PointerEventButton::Left;
            let w = app.window();
            w.dispatch_event(WindowEvent::PointerMoved { position });
            w.dispatch_event(WindowEvent::PointerPressed { position, button });
            w.dispatch_event(WindowEvent::PointerReleased { position, button });
        }
        got.take()
    };
    let row = [
        (80.0, 20.0),
        (48.0, 60.0),
        (82.0, 60.0),
        (116.0, 60.0),
        (-26.0, 60.0),
    ];
    assert_eq!(clicks(false, card(), &row), [3, 1, 0, 2, 4]);
    // Only the buttons that work are there.
    let plain = NowCard {
        skip: false,
        can_float: false,
        ..card()
    };
    assert_eq!(clicks(false, plain, &row), [3, 0]);
    assert_eq!(clicks(true, card(), &[(22.0, 18.0)]), [0]);
    let far = NowCard {
        controls: false,
        ..card()
    };
    assert_eq!(clicks(true, far.clone(), &[(22.0, 18.0)]), [3]);
    assert_eq!(clicks(false, far, &row[..1]), [3]);
    // A paused one can be taken away, one that plays or floats cannot.
    let close = [(-24.0, 24.0)];
    let paused = NowCard {
        playing: false,
        ..card()
    };
    assert_eq!(clicks(false, paused.clone(), &close), [5]);
    let up = NowCard {
        floating: true,
        ..paused
    };
    assert_eq!(clicks(false, up, &close), [3]);
}

/// The tooltip of one button never lies over another one (it stood 8 px right of its button, on the next).
#[test]
fn a_buttons_tooltip_covers_no_other_button() {
    for (w, h) in [(560u32, 720u32), (900, 640)] {
        let app = window(1, w, h, false, 0, false);
        app.global::<Motion>().set_reduce(true);
        app.set_now_card(card());
        let got = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let g = std::rc::Rc::clone(&got);
        app.on_tip(move |t, x, y, w, h| {
            if !t.is_empty() {
                g.borrow_mut().push((t.to_string(), (x, y, w, h)));
            }
        });
        let f = app.get_layout_facts();
        let xs = [48.0, 82.0, 116.0, f.side_right - 26.0];
        for (x, says) in xs.into_iter().zip(["Back", "Pause", "Forward", "Float"]) {
            let position = slint::LogicalPosition::new(x, f.now_y + 60.0);
            app.window()
                .dispatch_event(WindowEvent::PointerMoved { position });
            turn(&app);
            let (words, b) = got.borrow().last().cloned().expect("a tooltip");
            assert!(words.starts_with(says), "{words}");
            let bubble = (100.0, 26.0);
            let side = (f.side_right, 36.0);
            let (tx, ty, _) = crate::tip_place(b, bubble, (w as f32, h as f32), side);
            for other in xs {
                let clear = tx >= other + 15.0
                    || tx + bubble.0 <= other - 15.0
                    || ty + bubble.1 <= f.now_y + 45.0
                    || ty >= f.now_y + 75.0;
                assert!(
                    clear,
                    "{w}: {words} at {tx}, {ty} is on the button at {other}"
                );
            }
        }
    }
}

/// A page that counts in its title, or whose player stops, while a button is held down: the click still counts.
#[test]
fn a_new_title_keeps_a_press() {
    for (x, want) in [(48.0, 1), (82.0, 0), (116.0, 2), (-26.0, 4)] {
        let app = window(1, 900, 640, false, 0, false);
        app.global::<Motion>().set_reduce(true);
        app.set_now_card(card());
        let got = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let g = std::rc::Rc::clone(&got);
        app.on_media(move |i| g.borrow_mut().push(i));
        let f = app.get_layout_facts();
        let x = if x < 0.0 { f.side_right + x } else { x };
        let position = slint::LogicalPosition::new(x, f.now_y + 60.0);
        let button = PointerEventButton::Left;
        let w = app.window();
        w.dispatch_event(WindowEvent::PointerMoved { position });
        w.dispatch_event(WindowEvent::PointerPressed { position, button });
        app.set_now_card(NowCard {
            title: "(2) another title".into(),
            playing: false,
            ..card()
        });
        turn(&app);
        w.dispatch_event(WindowEvent::PointerReleased { position, button });
        assert_eq!(*got.borrow(), [want]);
    }
}

/// What a frame and a turn of the event loop do.
fn turn(app: &crate::AppWindow) {
    for _ in 0..2 {
        let _ = app.window().take_snapshot();
        slint::platform::update_timers_and_animations();
    }
}

/// `n` tabs, the one at `front` in front.
fn tabs(app: &crate::AppWindow, n: usize, front: usize) {
    use slint::Model;
    let row = app.get_rows().row_data(0).expect("a row");
    let rows: Vec<crate::TabRow> = (0..n)
        .map(|i| crate::TabRow {
            id: format!("n{i}").into(),
            active: i == front,
            ..row.clone()
        })
        .collect();
    app.set_rows(slint::ModelRc::new(slint::VecModel::from(rows)));
    turn(app);
}

/// More tabs than the list shows: the card takes its room from below, and the front tab with the New tab row stays in
/// sight. Nothing moves when it was not in the way.
#[test]
fn the_front_tab_stays_in_sight_when_the_card_comes() {
    let app = window(1, 900, 640, false, 0, false);
    app.global::<Motion>().set_reduce(true);
    turn(&app);
    tabs(&app, 30, 29);
    let ends = || {
        let f = app.get_layout_facts();
        f.new_tab_y + 32.0 - (f.tab_list_y + f.tab_list_h)
    };
    assert!(ends() <= SLACK, "at the end: {}", ends());
    app.set_now_card(card());
    turn(&app);
    assert!(app.get_layout_facts().now_h > 80.0);
    assert!(ends() <= SLACK, "still at the end: {}", ends());
    app.set_now_card(NowCard::default());
    turn(&app);
    let f = app.get_layout_facts();
    let gap = f.tab_list_y + f.tab_list_h - f.new_tab_y - 36.0;
    assert!(gap.abs() < SLACK, "no gap under the list: {gap}");
    // The first tab in front, the list at its top: it does not move.
    let app = window(1, 900, 640, false, 0, false);
    app.global::<Motion>().set_reduce(true);
    turn(&app);
    tabs(&app, 30, 0);
    let top = app.get_layout_facts().new_tab_y;
    app.set_now_card(card());
    turn(&app);
    assert!((app.get_layout_facts().new_tab_y - top).abs() < SLACK);
    // A front tab in the middle that the card would cover.
    let list = app.get_layout_facts().tab_list_h;
    app.set_now_card(NowCard::default());
    turn(&app);
    let at = (list / 32.0) as usize;
    let app = window(1, 900, 640, false, 0, false);
    app.global::<Motion>().set_reduce(true);
    turn(&app);
    tabs(&app, 30, at);
    app.set_now_card(card());
    turn(&app);
    let f = app.get_layout_facts();
    let end = f.new_tab_y - (29 - at) as f32 * 32.0;
    assert!(f.new_tab_y < top - SLACK, "it had to scroll");
    assert!(
        end <= f.tab_list_y + f.tab_list_h + SLACK,
        "row {at} ends at {end}"
    );
}

/// The card makes the agents' room lower: the one that waits for the person stays in sight.
#[test]
fn an_agent_that_waits_stays_in_sight_when_the_card_comes() {
    let app = window(1, 560, 560, false, 0, false);
    app.global::<Motion>().set_reduce(true);
    let mut rows = some(4);
    for (i, r) in rows.iter_mut().enumerate() {
        r.needs = i == 3;
    }
    set(&app, rows);
    turn(&app);
    let room = app.get_layout_facts().agents_h - 9.0;
    app.set_now_card(card());
    turn(&app);
    let f = app.get_layout_facts();
    assert!(
        f.agents_h - 9.0 < room,
        "less room: {} of {room}",
        f.agents_h
    );
    assert!(
        (4.0 * 46.0 - f.agents_scroll - (f.agents_h - 9.0)).abs() < SLACK,
        "scrolled {} in {}",
        f.agents_scroll,
        f.agents_h
    );
}

#[test]
fn the_card_draws() {
    let on = NowCard {
        playing: false,
        floating: true,
        ..card()
    };
    let far = NowCard {
        controls: false,
        ..card()
    };
    for (tone, pal, dark) in [
        ("light", fb_theme::look::Palette::light(), false),
        ("dark", fb_theme::look::Palette::dark(), true),
    ] {
        crate::look::apply_theme(&pal, dark, false);
        for (size, w, h, collapsed, agents, c) in [
            ("open", 900, 560, false, 0, card()),
            ("floats", 900, 560, false, 2, on.clone()),
            (
                "paused",
                900,
                560,
                false,
                2,
                NowCard {
                    floating: false,
                    ..on.clone()
                },
            ),
            ("far-rail", 900, 560, true, 0, far.clone()),
            ("far", 900, 560, false, 0, far.clone()),
            ("rail", 900, 560, true, 1, card()),
            ("small", 560, 400, false, 0, card()),
        ] {
            let app = window(1, w, h, collapsed, 0, false);
            app.global::<Motion>().set_reduce(true);
            crate::look::join(&app, &app);
            set(&app, some(agents));
            app.set_now_card(c);
            save(&format!("now-{size}-{tone}"), app.window());
        }
    }
}
