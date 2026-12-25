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
            ("paused", 900, 560, false, 2, on.clone()),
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
