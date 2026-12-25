//! The room row above the tab list and the settings page's rooms, headless (docs/rooms.md): their room, a press, the
//! list's scroll, and pictures (under `FB_LOOK_SHOT_DIR` when it is set).

use fb_theme::look::Palette;
use slint::platform::{PointerEventButton, WindowEvent};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use crate::agents_test::save;
use crate::layout_test::{h3_settings_window, window};
use crate::rooms_glue::{COLOURS, colours};
use crate::{AppWindow, Motion, RoomItem, RoomList, TabRow};

const SLACK: f32 = 1.5;

fn set(app: &AppWindow, p: &Palette, names: &[&str], front: i32) {
    let fills = colours(p);
    let g = app.global::<RoomList>();
    let rooms: Vec<RoomItem> = (names.iter().enumerate())
        .map(|(i, n)| RoomItem {
            id: i as i32 + 1,
            name: (*n).into(),
            fill: fills[i % 6],
            colour: (i % 6) as i32,
            line: "3 tabs".into(),
        })
        .collect();
    g.set_rooms(ModelRc::new(VecModel::from(rooms)));
    g.set_colours(ModelRc::new(VecModel::from(fills)));
    let all: Vec<SharedString> = COLOURS.iter().map(|(n, _)| (*n).into()).collect();
    g.set_colour_names(ModelRc::new(VecModel::from(all)));
    g.set_front(front);
    g.set_front_id(front + 1);
}

const TONES: [(&str, bool); 2] = [("dark", true), ("light", false)];

fn tone(dark: bool) -> Palette {
    let p = if dark {
        Palette::dark()
    } else {
        Palette::light()
    };
    crate::look::apply_theme(&p, dark, false);
    p
}

/// The row takes its room from the tab list alone, in every look, open and as the rail, in small windows; with no
/// rooms the window is as it was.
#[test]
fn the_room_row_sits_between_the_top_and_the_tabs() {
    for (name, dark) in TONES {
        let p = tone(dark);
        for look in 0..3 {
            for (w, h) in [(560u32, 400u32), (900, 640), (1400, 1000)] {
                for collapsed in [false, true] {
                    let app = window(look, w, h, collapsed, 0, false);
                    crate::look::join(&app, &app);
                    app.global::<Motion>().set_reduce(true);
                    let bare = app.get_layout_facts();
                    assert!(bare.room_h.abs() < f32::EPSILON);
                    set(&app, &p, &["Kitchen renovation, spring", "Home"], 0);
                    let f = app.get_layout_facts();
                    let at = format!("rooms-{name}-{look}-{w}x{h}-{collapsed}");
                    assert!((f.room_h - 36.0).abs() < SLACK, "{at}: {}", f.room_h);
                    assert!((f.room_y - bare.tab_list_y).abs() < SLACK, "{at}");
                    assert!((f.tab_list_y - f.room_y - f.room_h).abs() < SLACK, "{at}");
                    assert!((f.foot_y - bare.foot_y).abs() < SLACK, "{at}");
                    save(&at, app.window());
                    set(&app, &p, &[], -1);
                    assert_eq!(app.get_layout_facts(), bare, "{at}: back as it was");
                }
            }
        }
    }
}

#[test]
fn a_press_on_the_row_asks_for_the_list() {
    let p = tone(true);
    for collapsed in [false, true] {
        let app = window(1, 900, 640, collapsed, 0, false);
        app.global::<Motion>().set_reduce(true);
        set(&app, &p, &["Work", "Home"], 1);
        let got = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let g = std::rc::Rc::clone(&got);
        app.on_room_menu(move |x, y, w, h| g.borrow_mut().push((x, y, w, h)));
        let f = app.get_layout_facts();
        let position = slint::LogicalPosition::new(22.0, f.room_y + 17.0);
        let button = PointerEventButton::Left;
        let w = app.window();
        w.dispatch_event(WindowEvent::PointerMoved { position });
        w.dispatch_event(WindowEvent::PointerPressed { position, button });
        w.dispatch_event(WindowEvent::PointerReleased { position, button });
        let got = got.borrow();
        assert_eq!(got.len(), 1, "collapsed {collapsed}");
        assert!((got[0].1 - f.room_y - 2.0).abs() < SLACK && got[0].3 >= 30.0 - SLACK);
    }
}

fn rows(app: &AppWindow, n: usize, active: usize) {
    use slint::Model;
    let one: TabRow = app.get_rows().row_data(0).expect("a row");
    let list: Vec<TabRow> = (0..n)
        .map(|i| TabRow {
            id: format!("{n}-{i}").into(),
            title: format!("Tab {i}").into(),
            active: i == active,
            ..one.clone()
        })
        .collect();
    app.set_rows(ModelRc::new(VecModel::from(list)));
    app.global::<RoomList>().set_front_row(active as i32);
}

/// From a long room scrolled down to a short one: its tabs are in sight. Back: the front tab is.
#[test]
fn the_list_shows_the_front_tab_of_the_room_that_came() {
    let p = tone(true);
    let app = window(1, 900, 500, false, 0, false);
    app.global::<Motion>().set_reduce(true);
    let settle = || {
        slint::platform::update_timers_and_animations();
        let _ = app.window().take_snapshot();
        slint::platform::update_timers_and_animations();
    };
    let go = |n: usize, active: usize, front: i32| {
        rows(&app, n, active);
        set(&app, &p, &["Long", "Short"], front);
        settle();
        app.get_layout_facts()
    };
    let shows = |f: &crate::LayoutFacts, row: f32| {
        let y = f.tab_rows_y + row * 32.0;
        y >= f.tab_list_y - SLACK && y + 32.0 <= f.tab_list_y + f.tab_list_h + SLACK
    };
    let f = go(40, 38, 0);
    assert!(shows(&f, 38.0), "{} {}", f.tab_rows_y, f.tab_list_y);
    let f = go(3, 0, 1);
    assert!(
        (f.tab_rows_y - f.tab_list_y).abs() < SLACK,
        "{}",
        f.tab_rows_y
    );
    let f = go(40, 30, 0);
    assert!(shows(&f, 30.0), "{} {}", f.tab_rows_y, f.tab_list_y);
}

/// A name typed on the settings page: each letter is said, and the field keeps what is typed though the kept name is
/// cleaned of its spaces.
#[test]
fn a_typed_name_is_said_at_each_letter() {
    use slint::Model;
    let dir = tempfile::tempdir().unwrap();
    let t = crate::theme_glue::ThemeUi::new_with(dir.path(), Some(true));
    let p = tone(true);
    let app = h3_settings_window(&t, 1280, 900, crate::settings_nav::TABS);
    set(&app, &p, &["Home", "Work"], 0);
    let (weak, said) = (
        app.as_weak(),
        std::rc::Rc::<std::cell::RefCell<Vec<String>>>::default(),
    );
    let s = std::rc::Rc::clone(&said);
    app.global::<RoomList>().on_renamed(move |id, name| {
        s.borrow_mut().push(name.to_string());
        let rooms = weak.unwrap().global::<RoomList>().get_rooms();
        let at = id as usize - 1;
        let mut r = rooms.row_data(at).unwrap();
        r.name = name.trim().into();
        rooms.set_row_data(at, r);
    });
    save("rooms-typed-before", app.window());
    // The first room's field, as in the picture.
    let position = slint::LogicalPosition::new(700.0, 680.0);
    let button = PointerEventButton::Left;
    let w = app.window();
    w.dispatch_event(WindowEvent::WindowActiveChanged(true));
    w.dispatch_event(WindowEvent::PointerMoved { position });
    w.dispatch_event(WindowEvent::PointerPressed { position, button });
    w.dispatch_event(WindowEvent::PointerReleased { position, button });
    for c in [" ", "2"] {
        let text: SharedString = c.into();
        w.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        w.dispatch_event(WindowEvent::KeyReleased { text });
    }
    save("rooms-typed", app.window());
    assert_eq!(*said.borrow(), ["Home ", "Home 2"]);
}

#[test]
fn the_settings_rows_draw() {
    let dir = tempfile::tempdir().unwrap();
    let t = crate::theme_glue::ThemeUi::new_with(dir.path(), Some(true));
    for (name, dark) in TONES {
        let p = tone(dark);
        for (w, h) in [(1280u32, 900u32), (560, 900)] {
            let mut heights = Vec::new();
            for names in [&[][..], &["Kitchen renovation", "Home"][..]] {
                let app = h3_settings_window(&t, w, h, crate::settings_nav::TABS);
                set(&app, &p, names, names.len().min(1) as i32 - 1);
                let at = format!("rooms-settings-{name}-{w}-{}", names.len());
                save(&at, app.window());
                heights.push(app.get_settings_content_h());
            }
            assert!(heights[1] >= heights[0] + 200.0, "{heights:?}");
        }
    }
}
