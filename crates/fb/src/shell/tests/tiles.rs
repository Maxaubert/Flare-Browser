//! Tests of `shell/tiles.rs`: tiles on the fake backend.

use super::*;
use fb_web::fake::FakeWeb;

const HOME: &str = "http://127.0.0.1:1/a";
const AWAY: &str = "http://127.0.0.1:1/away";

fn pick_menu(s: &mut Shell, tab: &str, item: MenuItem) -> Vec<UiAct> {
    s.open_menu(tab, Instant::now());
    s.menu_pick(item)
}

fn go(s: &mut Shell, seen: &Seen, tab: &str, url: &str, title: &str) {
    drain(s, seen);
    visit_in(s, tab, url, title);
    drain(s, seen);
}

/// t1 (at `/a`) is a tile, t2 and t3 are not; t1 is in front, on another page than its home.
fn away() -> (Shell, FakeWeb, Seen) {
    let (mut s, fake, seen) = three();
    s.place(rect(800));
    go(&mut s, &seen, "t1", HOME, "Home page");
    pick_menu(&mut s, "t1", MenuItem::Tile);
    s.pick("t1");
    go(&mut s, &seen, "t1", AWAY, "Another page");
    (s, fake, seen)
}

fn tiles(s: &Shell) -> Vec<String> {
    let all = s.tabs().tabs().iter().filter(|t| t.tile);
    all.map(|t| t.id.clone()).collect()
}

/// The tab's view is there, and where it was sent last.
fn at(s: &Shell, id: &str) -> (bool, String) {
    let url = s.pages.get(id).map(|p| p.url.clone());
    (s.has_view(id), url.unwrap_or_default())
}

#[test]
fn a_tab_becomes_a_tile_and_keeps_its_page() {
    let (mut s, fake, seen) = three();
    go(&mut s, &seen, "t2", AWAY, "B");
    let made = opens(&fake).len();
    assert!(s.view().rows[1].can_tile);
    pick_menu(&mut s, "t2", MenuItem::Tile);
    assert_eq!(order(&s), ["t2", "t1", "t3"], "tiles come first");
    assert_eq!(s.tile_home("t2").map(|h| h.url.as_str()), Some(AWAY));
    assert_eq!(opens(&fake).len(), made, "the page lives on");
    let row = &s.view().rows[0];
    assert!(row.tile && !row.tile_away && !row.can_tile);
}

#[test]
fn a_blank_tab_and_a_browser_page_are_no_tiles() {
    let (mut s, _, _) = three();
    s.new_blank_tab();
    let id = s.active().expect("a tab").to_string();
    assert!(!s.can_tile(&id) && !s.add_tile(&id));
    s.open_page(InternalPage::Settings);
    let id = s.active().expect("a tab").to_string();
    assert!(!s.can_tile(&id) && !s.add_tile(&id));
    assert!(tiles(&s).is_empty());
}

#[test]
fn a_close_leaves_the_tile_and_the_next_click_is_home() {
    let (mut s, fake, seen) = away();
    answers(&fake);
    let closed = s.closed.len();
    s.close_tab("t1");
    for ms in [200, 500] {
        drain(&mut s, &seen);
        s.tick(Instant::now() + Duration::from_millis(ms));
    }
    left(&mut s);
    let id = tiles(&s)[0].clone();
    assert_eq!(tiles(&s).len(), 1);
    assert_eq!(at(&s, &id), (false, HOME.to_string()));
    assert_eq!(fake.probe("t1"), None, "its page is gone");
    assert_eq!(
        s.closed.len(),
        closed,
        "nothing to reopen: it is still there"
    );
    assert_eq!(s.active(), Some("t3"));
    // Close again: nothing more to close.
    s.close_tab(&id);
    assert_eq!(tiles(&s), [id.as_str()]);
    s.pick(&id);
    drain(&mut s, &seen);
    assert_eq!(s.active(), Some(id.as_str()));
    assert!(navigations(&fake).iter().any(|u| u == HOME) || at(&s, &id).0);
    assert_eq!(at(&s, &id), (true, HOME.to_string()));
}

#[test]
fn with_only_tiles_left_no_tab_is_in_front_until_a_click() {
    let (mut s, _, seen) = away();
    s.close_tab("t2");
    s.close_tab("t3");
    s.close_tab("t1");
    left(&mut s);
    drain(&mut s, &seen);
    let id = tiles(&s)[0].clone();
    let front = s.active().map(str::to_string);
    assert_ne!(front.as_deref(), Some(id.as_str()), "a close opens no tile");
    s.pick(&id);
    drain(&mut s, &seen);
    assert_eq!(s.active(), Some(id.as_str()));
}

#[test]
fn a_restart_brings_every_tile_home_asleep() {
    let (mut s, _, seen) = away();
    s.pick("t3");
    drain(&mut s, &seen);
    let saved = s.session();
    assert!(saved.tabs[0].tile && saved.tabs[0].url == HOME);
    assert_eq!(saved.tabs[0].title, "Home page");
    let (mut s, fake, seen) = shell();
    s.restore(&saved, None, rect(800));
    drain(&mut s, &seen);
    let id = tiles(&s)[0].clone();
    assert_eq!(at(&s, &id), (false, HOME.to_string()));
    assert_eq!(opens(&fake).len(), 1, "only the front tab loads");
    assert_eq!(s.active(), Some(order(&s)[2].as_str()));
}

#[test]
fn a_tile_in_front_at_the_quit_loads_its_home() {
    let (s, _, _) = away();
    let saved = s.session();
    assert_eq!(saved.active, 0);
    let (mut s, _, seen) = shell();
    s.restore(&saved, None, rect(800));
    drain(&mut s, &seen);
    let id = tiles(&s)[0].clone();
    assert_eq!(s.active(), Some(id.as_str()));
    assert_eq!(at(&s, &id), (true, HOME.to_string()));
}

#[test]
fn the_tiles_are_in_every_room_also_after_a_restart() {
    let (mut s, fake, seen) = away();
    assert!(s.new_room());
    s.switch_room(1);
    s.reveal();
    drain(&mut s, &seen);
    assert_eq!(tiles(&s), ["t1"]);
    assert_eq!(fake.probe("t1").map(|p| p.visible), Some(false));
    let saved = s.session();
    let (mut s, _, seen) = shell();
    s.restore(&saved, None, rect(800));
    drain(&mut s, &seen);
    assert_eq!(tiles(&s).len(), 1);
    s.switch_room(0);
    drain(&mut s, &seen);
    assert_eq!(tiles(&s).len(), 1);
    assert_eq!(s.tabs().rooms().len(), 2);
}

#[test]
fn the_menu_goes_home_and_takes_a_new_one() {
    let (mut s, _, seen) = away();
    assert!(s.view().rows[0].tile_away);
    pick_menu(&mut s, "t1", MenuItem::HomeHere);
    assert_eq!(s.tile_home("t1").map(|h| h.url.as_str()), Some(AWAY));
    assert_eq!(
        s.tile_home("t1").map(|h| h.title.as_str()),
        Some("Another page")
    );
    assert!(!s.view().rows[0].tile_away);
    go(&mut s, &seen, "t1", HOME, "Home page");
    s.pick("t2");
    pick_menu(&mut s, "t1", MenuItem::GoHome);
    drain(&mut s, &seen);
    assert_eq!(s.active(), Some("t1"), "it comes to the front");
    assert_eq!(at(&s, "t1").1, AWAY);
}

#[test]
fn a_typed_home_is_an_address_or_nothing() {
    let (mut s, _, _) = away();
    pick_menu(&mut s, "t1", MenuItem::HomeEdit);
    assert_eq!(s.home_edited(), Some(HOME));
    s.submit_omni("not an address at all", false);
    assert_eq!(s.home_edited(), Some(HOME), "the bar stays open");
    s.submit_omni("http://127.0.0.1:1/new", false);
    assert_eq!(s.home_edited(), None);
    assert_eq!(
        s.tile_home("t1").map(|h| h.url.as_str()),
        Some("http://127.0.0.1:1/new")
    );
    assert_eq!(at(&s, "t1").1, AWAY, "a tab on another page stays there");
}

#[test]
fn a_picked_icon_stays_with_its_tile() {
    let (mut s, _, seen) = away();
    let face = |s: &Shell, id: &str| s.tile_home(id).and_then(|h| h.face.clone());
    assert!(s.edit_icon("t2").is_empty(), "only a tile has one");
    let acts = pick_menu(&mut s, "t1", MenuItem::IconEdit);
    assert_eq!(acts, [UiAct::FocusIcons]);
    assert_eq!(s.icon_edited(), Some("t1"));
    assert!(s.overlay_open(), "the page is covered by its still");
    s.set_face("t1", Some("s:youtube #f04f4f".into()));
    assert_eq!(s.close_icon_edit(), [UiAct::FocusPage]);
    assert!(s.icon_edited().is_none() && !s.overlay_open());
    // A new address keeps it, and so does the saved session.
    s.set_home("t1", "http://127.0.0.1:1/new");
    assert_eq!(face(&s, "t1").as_deref(), Some("s:youtube #f04f4f"));
    let saved = s.saved_tile("t1").expect("a tile");
    assert_eq!(saved.face.as_deref(), Some("s:youtube #f04f4f"));
    s.adopt_tile("t1", &saved);
    assert_eq!(face(&s, "t1"), saved.face);
    // A file somebody changed: not an icon's name.
    let bad = SavedTab {
        face: Some("../x".into()),
        ..saved
    };
    s.adopt_tile("t1", &bad);
    assert!(face(&s, "t1").is_none());
    // The card goes with its tile, and gives way to the centered bar.
    pick_menu(&mut s, "t1", MenuItem::IconEdit);
    s.open_omni();
    drain(&mut s, &seen);
    assert!(s.icon_edited().is_none());
    s.close_omni(false);
    pick_menu(&mut s, "t1", MenuItem::IconEdit);
    pick_menu(&mut s, "t1", MenuItem::Tile);
    drain(&mut s, &seen);
    assert!(s.icon_edited().is_none() && !s.overlay_open());
}

#[test]
fn a_removed_tile_is_a_tab_and_one_nobody_opened_goes() {
    let (mut s, _, seen) = away();
    pick_menu(&mut s, "t1", MenuItem::Tile);
    assert_eq!(order(&s), ["t1", "t2", "t3"]);
    assert!(tiles(&s).is_empty() && s.tile_home("t1").is_none());
    assert!(at(&s, "t1").0, "its page stays");
    pick_menu(&mut s, "t1", MenuItem::Tile);
    s.close_tab("t1");
    left(&mut s);
    drain(&mut s, &seen);
    let id = tiles(&s)[0].clone();
    pick_menu(&mut s, &id, MenuItem::Tile);
    assert_eq!(order(&s), ["t2", "t3"]);
}

#[test]
fn tiles_change_places_and_leave_for_the_list() {
    let (mut s, _, seen) = three();
    for t in ["t1", "t2", "t3"] {
        assert!(s.add_tile(t));
    }
    s.place_tile("t1", 2);
    assert_eq!(order(&s), ["t2", "t3", "t1"]);
    s.place_tile("t1", 0);
    assert_eq!(order(&s), ["t1", "t2", "t3"]);
    s.place_tile("t3", 9);
    assert_eq!(order(&s), ["t1", "t2", "t3"]);
    s.tile_to_list("t1", 0);
    assert_eq!(
        (order(&s), tiles(&s).len()),
        (["t2", "t3", "t1"].map(String::from).to_vec(), 2)
    );
    // One nobody opened comes along asleep.
    s.close_tab("t2");
    left(&mut s);
    drain(&mut s, &seen);
    let id = tiles(&s)[0].clone();
    s.tile_to_list(&id, 2);
    assert_eq!(order(&s), ["t3".to_string(), "t1".into(), id.clone()]);
    assert!(!at(&s, &id).0);
}

#[test]
fn a_window_that_closes_gives_its_tiles_to_the_one_that_stays() {
    for with_rooms in [false, true] {
        let (mut s, fake, seen) = away();
        s.set_window_handle(11);
        if with_rooms {
            assert!(s.new_room());
        }
        let two = s.new_window(false).expect("a second window");
        assert!(s.select(two));
        s.set_window_handle(22);
        s.place(rect(600));
        s.new_tab("http://127.0.0.1:1/other", Place::End, true);
        drain(&mut s, &seen);
        assert!(s.close_window(MAIN_WINDOW), "rooms {with_rooms}");
        fake.destroy_window(11);
        assert!(s.select(two));
        drain(&mut s, &seen);
        assert_eq!(tiles(&s).len(), 1, "rooms {with_rooms}");
        let id = tiles(&s)[0].clone();
        assert_eq!(s.tile_home(&id).map(|h| h.url.as_str()), Some(HOME));
        s.pick(&id);
        drain(&mut s, &seen);
        assert!(at(&s, &id).0);
        assert!(fake.state.borrow().dead.is_empty());
    }
}

#[test]
fn a_tile_that_goes_to_another_window_is_a_tile_there() {
    let (mut s, _, seen) = away();
    s.set_window_handle(11);
    let two = s.new_window(false).expect("a second window");
    assert!(s.select(two));
    s.set_window_handle(22);
    s.place(rect(600));
    assert!(s.select(MAIN_WINDOW));
    assert!(s.move_tab("t1", two));
    drain(&mut s, &seen);
    assert_eq!(s.selected(), two);
    assert_eq!(tiles(&s), ["t1"]);
    assert_eq!(s.tile_home("t1").map(|h| h.url.as_str()), Some(HOME));
    assert_eq!(at(&s, "t1").1, AWAY);
}
