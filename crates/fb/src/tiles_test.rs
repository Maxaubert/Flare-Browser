//! The tiles' grid as the window draws it (headless), and its pictures (`FB_LOOK_SHOT_DIR`).

use std::cell::RefCell;
use std::rc::Rc;

use slint::platform::{PointerEventButton, WindowEvent};
use slint::{ComponentHandle, ModelRc, VecModel};

use crate::layout_test::{settle, t1_icon_image, t1_rows, window};
use crate::{AppWindow, Motion, TileItem, TileList};

const SLACK: f32 = 0.6;

/// A tile's fill when it is in front: YouTube's red and so on, from the icon, as the app makes it.
fn front_of(kind: &str, pal: &fb_theme::look::Palette, dark: bool) -> slint::Color {
    use crate::tab_colour::{Base, Found, Ground, Intensity, dominant, hashed, wash};
    let base = match crate::layout_test::t1_icon(kind).as_ref().map(dominant) {
        Some(Found::Colour(c)) => Base::Colour(c),
        Some(Found::Neutral) => Base::Neutral,
        _ => hashed(kind),
    };
    let [r, g, b, a] = wash(base, &Ground::of(pal, dark), Intensity::Normal).front;
    slint::Color::from_argb_u8(a, r, g, b)
}

fn fill(app: &AppWindow, n: usize, collapsed: bool, front: Option<usize>) {
    fill_in(
        app,
        n,
        collapsed,
        front,
        (&fb_theme::look::Palette::dark(), true),
    );
}

fn fill_in(
    app: &AppWindow,
    n: usize,
    collapsed: bool,
    front: Option<usize>,
    (pal, dark): (&fb_theme::look::Palette, bool),
) {
    let kinds = [
        "youtube", "github", "green", "purple", "none", "orange", "blue",
    ];
    let tiles: Vec<TileItem> = (0..n)
        .map(|i| {
            let icon = t1_icon_image(kinds[i % kinds.len()]);
            TileItem {
                id: format!("tile{i}").into(),
                title: format!("Tile {i}").into(),
                has_icon: icon.is_some(),
                icon: icon.unwrap_or_default(),
                letter: "P".into(),
                tint: slint::Color::from_rgb_u8(0x4a, 0x7b, 0xc8),
                active: front == Some(i),
                loading: false,
                coloured: true,
                front: front_of(kinds[i % kinds.len()], pal, dark),
            }
        })
        .collect();
    let g = app.global::<TileList>();
    g.set_cols(crate::tiles_glue::columns(n, collapsed) as i32);
    g.set_front(front.is_some());
    g.set_tiles(ModelRc::new(VecModel::from(tiles)));
}

fn draw(app: &AppWindow) {
    settle();
    let _ = app.window().take_snapshot();
    settle();
}

fn to(app: &AppWindow, x: f32, y: f32) {
    app.window().dispatch_event(WindowEvent::PointerMoved {
        position: slint::LogicalPosition::new(x, y),
    });
}

fn press(app: &AppWindow, x: f32, y: f32, down: bool, button: PointerEventButton) {
    let position = slint::LogicalPosition::new(x, y);
    app.window().dispatch_event(if down {
        WindowEvent::PointerPressed { position, button }
    } else {
        WindowEvent::PointerReleased { position, button }
    });
}

#[test]
fn with_no_tile_there_is_nothing() {
    for collapsed in [false, true] {
        let app = window(1, 1000, 700, collapsed, 0, false);
        draw(&app);
        let list = app.get_list_top();
        assert!(app.get_tiles_h().abs() < SLACK);
        fill(&app, 3, collapsed, None);
        draw(&app);
        let lines = if collapsed { 3.0 * 38.0 } else { 50.0 };
        assert!((app.get_tiles_h() - lines - 6.0).abs() < SLACK);
        assert!((app.get_list_top() - list - lines - 6.0).abs() < SLACK);
        fill(&app, 0, collapsed, None);
        draw(&app);
        assert!((app.get_list_top() - list).abs() < SLACK);
    }
}

#[test]
fn many_tiles_scroll_and_leave_the_list_its_room() {
    let app = window(1, 900, 420, false, 0, false);
    fill(&app, 40, false, None);
    draw(&app);
    assert!(app.get_tiles_h() < 420.0 * 0.45, "{}", app.get_tiles_h());
}

#[test]
fn a_click_opens_a_right_click_asks_and_a_drag_carries() {
    let app = window(1, 1000, 700, false, 0, false);
    app.global::<Motion>().set_reduce(true);
    fill(&app, 4, false, None);
    draw(&app);
    let said: Rc<RefCell<Vec<String>>> = Rc::default();
    let g = app.global::<TileList>();
    let s = Rc::clone(&said);
    g.on_open(move |id| s.borrow_mut().push(format!("open {id}")));
    let s = Rc::clone(&said);
    g.on_menu(move |id, _, _| s.borrow_mut().push(format!("menu {id}")));
    let s = Rc::clone(&said);
    g.on_closed(move |id| s.borrow_mut().push(format!("close {id}")));
    let s = Rc::clone(&said);
    g.on_carried(move |id, x, y, w, _| {
        let at = crate::tiles_glue::place_at(4, 2, (x, y), w, 50.0);
        s.borrow_mut().push(format!("carry {id} {at}"));
    });
    let s = Rc::clone(&said);
    g.on_dropped(move |id, kept| s.borrow_mut().push(format!("drop {id} {kept}")));
    let top = app.get_tiles_y();
    // Two by two: tile 3 is at the right of the second line.
    let (x, y) = (170.0, top + 2.0 + 50.0 + 20.0);
    for button in [
        PointerEventButton::Left,
        PointerEventButton::Right,
        PointerEventButton::Middle,
    ] {
        to(&app, x, y);
        press(&app, x, y, true, button);
        press(&app, x, y, false, button);
    }
    assert_eq!(*said.borrow(), ["open tile3", "menu tile3", "close tile3"]);
    said.borrow_mut().clear();
    // To the first place, and let go.
    press(&app, x, y, true, PointerEventButton::Left);
    to(&app, 40.0, top + 20.0);
    assert!(app.get_tile_lifted());
    press(&app, 40.0, top + 20.0, false, PointerEventButton::Left);
    assert_eq!(*said.borrow(), ["carry tile3 0", "drop tile3 true"]);
    said.borrow_mut().clear();
    // Escape puts it back, and the button that goes up after it opens nothing.
    to(&app, x, y);
    press(&app, x, y, true, PointerEventButton::Left);
    to(&app, 40.0, top + 20.0);
    app.invoke_cancel_tile_drag();
    press(&app, 40.0, top + 20.0, false, PointerEventButton::Left);
    assert_eq!(
        said.borrow().last().map(String::as_str),
        Some("drop tile3 false")
    );
    assert!(!app.get_tile_lifted());
}

/// The sidebar from the tiles on, 420 px of it, in device pixels at 200 %.
fn crop(app: &AppWindow) -> (Vec<u8>, usize, usize) {
    let shot = app.window().take_snapshot().expect("a snapshot");
    let sw = shot.width() as usize;
    let (w, h) = (app.get_layout_facts().side_right as usize * 2, 840);
    let y0 = app.get_tiles_y() as usize * 2;
    let bytes = shot.as_bytes();
    let rows = (y0..y0 + h).flat_map(|y| &bytes[y * sw * 4..(y * sw + w) * 4]);
    (rows.copied().collect(), w, h)
}

/// Dark and light: one, two, three and five tiles, one in front, one under the pointer, and the narrow sidebar.
#[test]
fn tiles_pictures() {
    use crate::tab_colour::Intensity;
    use fb_theme::look::Palette;
    for (tone, pal, dark) in [
        ("dark", Palette::dark(), true),
        ("light", Palette::light(), false),
    ] {
        let mut sheet = Vec::new();
        for (n, front, collapsed, over) in [
            (0, None, false, false),
            (1, None, false, false),
            (2, Some(0), false, false),
            (3, None, false, true),
            (4, Some(3), false, false),
            (5, Some(1), false, true),
            (4, Some(1), true, false),
        ] {
            crate::look::apply_theme(&pal, dark, false);
            let app = window(1, 1280, 800, collapsed, 0, true);
            // Drawn at 200 %, as a sharp screen has it.
            app.window()
                .dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: 2.0 });
            app.window().set_size(slint::PhysicalSize::new(2560, 1600));
            crate::look::join(&app, &app);
            let row = if front.is_some() { usize::MAX } else { 2 };
            app.set_rows(t1_rows(&pal, dark, Intensity::Normal, true, row));
            fill_in(&app, n, collapsed, front, (&pal, dark));
            draw(&app);
            if over {
                to(&app, 40.0, app.get_tiles_y() + 20.0);
                draw(&app);
            }
            sheet.push(crop(&app));
        }
        crate::layout_test::m1_sheet(&format!("tiles-{tone}"), &sheet);
    }
}

/// The tile you are on has its site's colour, the others are grey; with coloured tabs off it is grey too.
#[test]
fn the_tile_in_front_takes_its_sites_colour() {
    let app = window(1, 1280, 800, false, 0, true);
    let at = |app: &AppWindow, x: f32| {
        let shot = app.window().take_snapshot().expect("a snapshot");
        let y = app.get_tiles_y() as usize + 8;
        let i = (y * shot.width() as usize + x as usize) * 4;
        let p = &shot.as_bytes()[i..i + 3];
        (i32::from(p[0]), i32::from(p[1]), i32::from(p[2]))
    };
    let spread = |(r, g, b): (i32, i32, i32)| r.max(g).max(b) - r.min(g).min(b);
    // Two tiles, YouTube in front.
    fill(&app, 2, false, Some(0));
    draw(&app);
    let (on, off) = (at(&app, 30.0), at(&app, 150.0));
    assert!(on.0 > on.1 + 15 && on.0 > on.2 + 15, "red: {on:?}");
    assert!(spread(off) < 10, "grey: {off:?}");
    let g = app.global::<TileList>();
    let mut t = slint::Model::row_data(&g.get_tiles(), 0).expect("a tile");
    t.coloured = false;
    slint::Model::set_row_data(&g.get_tiles(), 0, t);
    draw(&app);
    let plain = at(&app, 30.0);
    assert!(spread(plain) < 10, "grey: {plain:?}");
}

/// The tab menu on a tab, on a tile at its home, and on one away from it.
#[test]
fn tile_menu_pictures() {
    use fb_theme::look::Palette;
    let menu = crate::PopupMenu::new().expect("a menu");
    menu.set_tab(true);
    menu.set_web_tab(true);
    menu.set_has_link(true);
    menu.set_can_move(true);
    menu.set_can_room(true);
    menu.set_can_split(true);
    let mut heights = Vec::new();
    for (tone, pal, dark) in [
        ("dark", Palette::dark(), true),
        ("light", Palette::light(), false),
    ] {
        crate::look::apply_theme(&pal, dark, false);
        let app = window(1, 1000, 700, false, 0, false);
        crate::look::join(&menu, &app);
        for (name, tile, away) in [
            ("tab", false, false),
            ("home", true, false),
            ("away", true, true),
        ] {
            menu.set_pinned(tile);
            menu.set_tile(tile);
            menu.set_tile_away(away);
            menu.set_can_tile(!tile);
            heights.push((menu.get_want_h() - 17.0) / 28.0);
            menu.window().set_size(slint::LogicalSize::new(
                menu.get_want_w(),
                menu.get_want_h(),
            ));
            settle();
            assert!(
                crate::layout_test::save_win(&format!("tile-menu-{tone}-{name}"), menu.window())
                    > 1000
            );
        }
    }
    // New tab, private, reload, duplicate, copy, mute, awake and close, with: a tab's add, pin, window, room and split; a
    // tile's address, icon, remove and window; and its two ways home.
    assert_eq!(heights[..3], [13.0, 12.0, 14.0]);
}
