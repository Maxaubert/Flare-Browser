//! The chats' rows in the sidebar, headless (docs/chat-plan.md, step 3): their room, their clicks, and pictures (under
//! `FB_LOOK_SHOT_DIR` when it is set).

use std::cell::RefCell;
use std::rc::Rc;

use slint::ComponentHandle;
use slint::platform::{PointerEventButton, WindowEvent};

use crate::agents_test::{save, set as set_agents, some as agents};
use crate::layout_test::window;
use crate::{AgentRow, AppWindow, Motion};

const SLACK: f32 = 1.5;

fn chats(n: usize) -> Vec<AgentRow> {
    let all = [
        (
            "Find a quiet keyboard under 1000 kr",
            "Needs you \u{b7} now",
            true,
        ),
        (
            "What does this page say about returns?",
            "Working \u{b7} 2 min",
            false,
        ),
        ("Compare these two monitors for me", "3 h ago", false),
        ("A fourth one that works too", "Working \u{b7} 9 min", false),
        ("And a fifth", "Working \u{b7} 9 min", false),
    ];
    let rows = all.into_iter().zip(1..).take(n);
    rows.map(|((a, b, needs), id)| AgentRow {
        id: id.to_string().into(),
        window: 0,
        icon: 0,
        line1: a.into(),
        line2: b.into(),
        needs,
    })
    .collect()
}

fn set(app: &AppWindow, n: usize, more: bool) {
    app.set_chats(slint::ModelRc::new(slint::VecModel::from(chats(n))));
    app.set_chats_more(more);
}

#[test]
fn the_chats_keep_clear_of_the_tabs_the_agents_and_the_dock() {
    for look in 0..3 {
        for (w, h) in [(560u32, 400u32), (560, 720), (900, 640), (1400, 1000)] {
            for collapsed in [false, true] {
                let app = window(look, w, h, collapsed, 0, false);
                app.global::<Motion>().set_reduce(true);
                let bare = app.get_layout_facts();
                assert!(bare.chats_h.abs() < f32::EPSILON, "none, no room");
                for (n, a) in [(1, 0), (3, 0), (5, 0), (3, 2), (5, 6)] {
                    set(&app, n, n > 2);
                    set_agents(&app, agents(a));
                    let f = app.get_layout_facts();
                    let name = format!("look {look} {w}x{h} collapsed {collapsed}, {n} and {a}");
                    let end = f.chats_y + f.chats_h;
                    assert!(
                        f.tab_list_y + f.tab_list_h <= f.chats_y + SLACK
                            && end <= f.agents_y + SLACK
                            && f.agents_y + f.agents_h <= f.foot_y + SLACK,
                        "{name}: {f:?}"
                    );
                    let slot = if collapsed { 45.0 } else { 55.0 };
                    let gone = f.chats_h.abs() < f32::EPSILON;
                    assert!(f.chats_h >= slot - SLACK || (gone && h == 400), "{name}");
                    assert!(!gone || a > 0, "{name}: alone it stays");
                    assert!(
                        gone || f.tab_list_h >= 68.0 - SLACK,
                        "{name}: two tabs stay: {f:?}"
                    );
                }
                set(&app, 0, false);
                set_agents(&app, Vec::new());
                assert_eq!(app.get_layout_facts(), bare, "back as it was");
            }
        }
    }
}

/// The row, its delete button and "All chats" each say their own word.
#[test]
fn each_click_reaches_its_own() {
    for collapsed in [false, true] {
        let app = window(1, 900, 700, collapsed, 0, false);
        app.global::<Motion>().set_reduce(true);
        set(&app, 3, true);
        let got = Rc::new(RefCell::new(Vec::<String>::new()));
        let g = got.clone();
        app.on_chat_row(move |id| g.borrow_mut().push(format!("open {id}")));
        let g = got.clone();
        app.on_chat_drop(move |id| g.borrow_mut().push(format!("drop {id}")));
        let g = got.clone();
        app.on_chats_all(move || g.borrow_mut().push("all".into()));
        let f = app.get_layout_facts();
        let slot = if collapsed { 36.0 } else { 46.0 };
        let click = |x: f32, y: f32| {
            let (position, button) = (slint::LogicalPosition::new(x, y), PointerEventButton::Left);
            let w = app.window();
            w.dispatch_event(WindowEvent::PointerMoved { position });
            w.dispatch_event(WindowEvent::PointerPressed { position, button });
            w.dispatch_event(WindowEvent::PointerReleased { position, button });
        };
        let row = |n: f32| f.chats_y + 8.0 + slot * (n + 0.5);
        click(22.0, row(1.0));
        click(f.side_right - 24.0, row(2.0));
        click(22.0, f.chats_y + f.chats_h - 16.0);
        let del = if collapsed { "open 3" } else { "drop 3" };
        assert_eq!(*got.borrow(), ["open 2", del, "all"], "{collapsed}");
    }
}

#[test]
fn the_chats_draw() {
    for (tone, pal, dark) in [
        ("dark", fb_theme::look::Palette::dark(), true),
        ("light", fb_theme::look::Palette::light(), false),
    ] {
        crate::look::apply_theme(&pal, dark, false);
        for (size, collapsed) in [("open", false), ("rail", true)] {
            let app = window(1, 900, 700, collapsed, 0, false);
            app.global::<Motion>().set_reduce(true);
            crate::look::join(&app, &app);
            app.global::<crate::Theme>().set_light(!dark);
            set(&app, 3, true);
            app.set_chat_front("2".into());
            let f = app.get_layout_facts();
            let position = slint::LogicalPosition::new(60.0, f.chats_y + 8.0 + 2.5 * 46.0);
            app.window()
                .dispatch_event(WindowEvent::PointerMoved { position });
            save(&format!("chats-{size}-{tone}"), app.window());
        }
    }
}

/// The chat's cards (step 4), as the corner shows them.
#[test]
fn a_chats_cards_fit_and_have_one_button() {
    use crate::chat_quick::{KEYS, ask_card, end_card};
    use fb_agents::{Ask, AskKind, End, Question};
    use fb_theme::look::Appearance;
    let _ = window(1, 900, 640, false, 0, false);
    let ask = |kind| Ask {
        id: "q".into(),
        kind,
    };
    let options = [
        ("Under 1000 kr", "Membrane, very quiet"),
        ("1000 to 2000 kr", "Mechanical, with quiet switches"),
    ];
    let reply = "Keychron K3 Max is the quiet one\n1 299 kr at two shops, both have it in stock.";
    let failed =
        End::Failed("Claude Code is not signed in. Open a terminal and run: claude".into());
    let cards = [
        ("reply", 0, end_card(KEYS, "Claude", reply, &End::Done)),
        ("failed", 0, end_card(KEYS, "Claude", "", &failed)),
        (
            "permission",
            3,
            Some(ask_card(
                KEYS,
                "Claude",
                &ask(AskKind::Permission {
                    tool: "PowerShell".into(),
                    title: "Run a command".into(),
                    detail: vec![("command".into(), "Get-ChildItem C:\\Users -Recurse".into())],
                    for_chat: Vec::new(),
                }),
            )),
        ),
        (
            "question",
            2,
            Some(ask_card(
                KEYS,
                "Claude",
                &ask(AskKind::Questions(vec![Question {
                    text: "How much may the keyboard cost?".into(),
                    options: options.map(|(a, b)| (a.into(), b.into())).into(),
                    many: false,
                    secret: false,
                }])),
            )),
        ),
        (
            "many",
            2,
            Some(ask_card(
                KEYS,
                "Claude",
                &ask(AskKind::Questions(vec![Question {
                    text: "Which shops may I look at?".into(),
                    options: options.map(|(a, b)| (a.into(), b.into())).into(),
                    many: true,
                    secret: false,
                }])),
            )),
        ),
    ];
    for a in [Appearance::Oled, Appearance::Light] {
        let l = a.resolve();
        for (name, mode, card) in &cards {
            let card = card.as_ref().expect("a card");
            let w = crate::CardWindow::new().expect("a card's window");
            crate::look::set_all(&w, &l.palette);
            crate::card_glue::fill(&w, card);
            assert_eq!(w.get_action(), "Open chat");
            w.set_mode(*mode);
            w.window().set_size(slint::PhysicalSize::new(360, 200));
            w.show().expect("shown");
            let h = w.get_want_h();
            assert!((60.0..420.0).contains(&h), "{name}: {h}");
            w.window()
                .set_size(slint::PhysicalSize::new(360, h.ceil() as u32));
            save(&format!("chat-card-{}-{name}", a.word()), w.window());
        }
    }
}
