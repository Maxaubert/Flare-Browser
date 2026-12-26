//! Tests of `shell/rooms.rs`: rooms on the fake backend.

use super::*;
use fb_tabs::restore::SavedRoom;
use fb_tabs::rooms::Label;
use fb_web::fake::FakeWeb;

const ONE: isize = 11;
const TWO: isize = 22;

/// Three tabs in "Room 1" (t3 in front) and an empty "Room 2".
fn rooms() -> (Shell, FakeWeb, Seen) {
    let (mut s, fake, seen) = three();
    s.place(rect(800));
    assert!(s.new_room());
    drain(&mut s, &seen);
    (s, fake, seen)
}

/// The same with t2 moved to the second room: t1 and t3 in front, t2 behind.
fn moved() -> (Shell, FakeWeb, Seen) {
    let (mut s, fake, seen) = rooms();
    let room = s.tabs().rooms()[1].id();
    s.move_to_room("t2", room);
    drain(&mut s, &seen);
    (s, fake, seen)
}

fn names(s: &Shell) -> Vec<String> {
    let rooms = s.tabs().rooms().iter();
    rooms.map(|r| r.label.name.clone()).collect()
}

fn shown(fake: &FakeWeb, ids: &[&str]) -> Vec<bool> {
    ids.iter().map(|t| visible(fake, t)).collect()
}

#[test]
fn a_new_room_keeps_the_tabs_where_they_are() {
    let (s, fake, _) = rooms();
    assert_eq!(names(&s), ["Room 1", "Room 2"]);
    assert_eq!(order(&s), ["t1", "t2", "t3"]);
    assert_eq!(s.active(), Some("t3"));
    assert!(visible(&fake, "t3"));
    assert!(s.tabs().room_tabs(1).is_empty());
}

#[test]
fn a_switch_shows_only_that_rooms_tabs_and_comes_back_as_it_was() {
    let (mut s, fake, seen) = rooms();
    s.pick("t2");
    s.switch_room(1);
    drain(&mut s, &seen);
    let blank = s.active().expect("a new tab").to_string();
    assert_eq!(order(&s), [blank.as_str()], "an empty room gets a new tab");
    assert_eq!(shown(&fake, &["t1", "t2", "t3"]), [false; 3]);
    let made = opens(&fake).len();
    s.switch_room(0);
    s.reveal();
    drain(&mut s, &seen);
    assert_eq!(order(&s), ["t1", "t2", "t3"]);
    assert_eq!(s.active(), Some("t2"));
    assert!(visible(&fake, "t2") && !visible(&fake, &blank));
    assert_eq!(opens(&fake).len(), made, "the pages lived on");
    assert!(
        s.take_switch().is_none(),
        "no slide between two rooms' tabs"
    );
}

#[test]
fn the_two_keys_go_round_the_rooms() {
    let (mut s, _, _) = moved();
    let key = |v| Key::new(v, true, true, false);
    s.on_key(&key(vk::NEXT), false);
    assert_eq!(s.active(), Some("t2"));
    s.on_key(&key(vk::NEXT), false);
    assert_eq!(s.active(), Some("t3"));
    s.on_key(&key(vk::PRIOR), false);
    assert_eq!(s.active(), Some("t2"));
}

#[test]
fn both_halves_of_a_split_hide_and_come_back() {
    let (mut s, fake, seen) = rooms();
    s.open_menu("t1", Instant::now());
    s.menu_pick(MenuItem::Split);
    drain(&mut s, &seen);
    assert_eq!(shown(&fake, &["t1", "t3"]), [true; 2]);
    s.switch_room(1);
    drain(&mut s, &seen);
    assert_eq!(shown(&fake, &["t1", "t3"]), [false; 2]);
    s.switch_room(0);
    s.reveal();
    drain(&mut s, &seen);
    assert_eq!(shown(&fake, &["t1", "t3"]), [true; 2]);
}

#[test]
fn a_tab_moves_and_the_person_stays() {
    let (mut s, fake, seen) = rooms();
    let room = s.tabs().rooms()[1].id();
    s.move_to_room("t3", room);
    drain(&mut s, &seen);
    assert_eq!(s.tabs().front_room(), Some(0));
    assert_eq!(order(&s), ["t1", "t2"]);
    assert!(!visible(&fake, "t3") && visible(&fake, s.active().unwrap()));
    // The menu's row opens the list of the other rooms; its pick moves the tab.
    s.open_menu("t1", Instant::now());
    s.menu_pick(MenuItem::ToRoom);
    match s.tool_menu() {
        Some(crate::toolbar::Tool::TabToRoom { tab, rooms }) => {
            assert_eq!((tab.as_str(), rooms.len()), ("t1", 1));
        }
        other => panic!("{other:?}"),
    }
    // The last tab goes too: the room has a new one.
    assert!(s.move_to_room("t1", room).is_empty(), "t2 stays in front");
    let acts = s.move_to_room("t2", room);
    assert_eq!(acts, [UiAct::FocusAddress], "the new tab has the keys");
    drain(&mut s, &seen);
    assert_eq!(s.tabs().len(), 1);
    assert_eq!(s.tabs().room_tabs(1).len(), 3);
}

#[test]
fn a_hidden_tab_that_closes_itself_changes_nothing_in_front() {
    let (mut s, fake, seen) = moved();
    s.close_tab_quiet("t2");
    drain(&mut s, &seen);
    assert_eq!(s.active(), Some("t3"));
    assert_eq!(order(&s), ["t1", "t3"]);
    assert!(s.tabs().get_any("t2").is_none() && s.page_of("t2").is_none());
    assert!(fake.probe("t2").is_none());
    assert_eq!(s.tabs().rooms().len(), 2, "its room stays");
}

#[test]
fn the_last_tab_of_a_room_closes_and_the_window_stays() {
    let (mut s, _, seen) = moved();
    s.switch_room(1);
    let acts = s.close_tab("t2");
    drain(&mut s, &seen);
    assert!(!acts.contains(&UiAct::CloseWindow));
    assert_eq!(s.tabs().len(), 1);
    assert_eq!(s.tabs().front_room(), Some(1));
}

#[test]
fn a_page_of_another_room_opens_its_tab_there() {
    let (mut s, fake, seen) = moved();
    s.on_event(WebEvent::NewTab {
        tab: "t2".into(),
        url: "http://127.0.0.1:1/new".into(),
        behind: false,
        link: false,
        ask: None,
    });
    drain(&mut s, &seen);
    assert_eq!(s.active(), Some("t3"));
    assert_eq!(order(&s), ["t1", "t3"]);
    assert_eq!(s.tabs().room_tabs(1).len(), 2);
    assert!(visible(&fake, "t3"));
}

#[test]
fn tabs_a_hidden_page_opens_stay_in_their_order() {
    let (mut s, _, _) = moved();
    let urls = ["1", "2", "3"].map(|n| format!("http://127.0.0.1:1/{n}"));
    for url in &urls {
        s.on_event(WebEvent::NewTab {
            tab: "t2".into(),
            url: url.clone(),
            behind: false,
            link: false,
            ask: None,
        });
    }
    let list = s.tabs().room_tabs(1).iter().skip(1);
    let got: Vec<&str> = list
        .map(|t| s.page_of(&t.id).unwrap().url.as_str())
        .collect();
    assert_eq!(got, urls);
}

#[test]
fn a_closed_room_goes_with_its_tabs() {
    // One behind: nothing in front changes, and its tabs can come back.
    let (mut s, fake, seen) = moved();
    s.on_event(loaded_in("t2", "http://127.0.0.1:1/b"));
    assert!(s.close_room(1).is_empty());
    drain(&mut s, &seen);
    assert!(!s.tabs().has_rooms());
    assert_eq!(order(&s), ["t1", "t3"]);
    assert_eq!(s.active(), Some("t3"));
    assert!(fake.probe("t2").is_none() && s.page_of("t2").is_none());
    s.reopen_closed();
    assert_eq!(s.page().url, "http://127.0.0.1:1/b");
    // The one in front: the next comes, and the settings page goes with the person.
    let (mut s, fake, seen) = moved();
    s.new_room();
    s.open_page(InternalPage::Settings);
    let page = s.active().unwrap().to_string();
    assert!(!s.close_room(0).is_empty());
    drain(&mut s, &seen);
    assert_eq!(names(&s), ["Room 2", "Room 3"]);
    assert_eq!(order(&s), ["t2", page.as_str()]);
    assert_eq!(s.internal_page(), Some(InternalPage::Settings));
    assert!(fake.probe("t1").is_none() && fake.probe("t3").is_none());
    assert!(s.close_room(9).is_empty());
    assert_eq!(names(&s).len(), 2);
    // The next room is empty, and the page asked from is a web page.
    let (mut s, fake, seen) = rooms();
    s.close_room(0);
    s.reveal();
    drain(&mut s, &seen);
    assert_eq!(s.tabs().len(), 1);
    assert!(!s.tabs().has_rooms());
    // As after a plain switch to an empty room.
    let (mut plain, other, seen) = rooms();
    plain.switch_room(1);
    plain.reveal();
    drain(&mut plain, &seen);
    let state = |s: &Shell, f: &FakeWeb| {
        let id = s.active().unwrap();
        (s.is_visible(id), visible(f, id), s.phase())
    };
    assert_eq!(state(&s, &fake), state(&plain, &other));
    assert!(s.is_visible(s.active().unwrap()));
}

#[test]
fn a_removed_room_makes_old_tab_numbers_known() {
    let (mut s, _, _) = moved();
    s.new_room();
    let before = s.front_room_key();
    s.remove_room(1);
    assert!(s.tabs().has_rooms());
    assert_ne!(s.front_room_key(), before);
}

#[test]
fn a_page_tab_of_another_room_comes_here() {
    let (mut s, _, seen) = rooms();
    s.open_page(InternalPage::Settings);
    let page = s.active().unwrap().to_string();
    let room = s.tabs().rooms()[1].id();
    s.move_to_room(&page, room);
    assert_eq!(s.internal_page(), None);
    s.open_page(InternalPage::Settings);
    drain(&mut s, &seen);
    assert_eq!(s.internal_page(), Some(InternalPage::Settings));
    assert_eq!(s.active(), Some(page.as_str()), "the same tab");
    assert!(s.tabs().room_tabs(1).is_empty());
}

#[test]
fn a_hidden_tab_sleeps_as_one_behind() {
    let (s, fake, seen) = moved();
    let mut s = s.with_sleep(SleepConfig {
        on: true,
        suspend_after: 5 * SEC,
        discard_after: 30 * SEC,
        pinned_awake: true,
    });
    for (t, u) in [("t1", "a"), ("t2", "b"), ("t3", "c")] {
        s.on_event(loaded_in(t, &format!("http://127.0.0.1:1/{u}")));
    }
    drain(&mut s, &seen);
    let t0 = Instant::now();
    s.tick(t0);
    s.tick(t0 + 5 * SEC);
    answer(&mut s, &fake, &seen, "t2", "[0,0]");
    assert_eq!(s.sleep_level("t2"), Level::Suspended);
    s.tick(t0 + 40 * SEC);
    drain(&mut s, &seen);
    assert_eq!(s.sleep_level("t2"), Level::Discarded);
    assert!(fake.probe("t2").is_none());
}

#[test]
fn a_removed_room_gives_its_tabs_to_the_one_in_front() {
    let (mut s, fake, seen) = moved();
    s.remove_room(1);
    drain(&mut s, &seen);
    assert!(!s.tabs().has_rooms());
    assert_eq!(order(&s), ["t1", "t3", "t2"]);
    assert_eq!(s.active(), Some("t3"));
    assert_eq!(shown(&fake, &["t1", "t2", "t3"]), [false, false, true]);
    // The room in front goes: the next one's name and tabs come here.
    let (mut s, _, _) = moved();
    s.rename_room(1, "Work");
    s.new_room();
    s.remove_room(0);
    assert_eq!(names(&s), ["Work", "Room 2"]);
    assert_eq!(s.tabs().len(), 3);
}

#[test]
fn a_name_is_cleaned_and_an_empty_one_refused() {
    let (mut s, _, _) = rooms();
    assert!(s.rename_room(0, "  My\nwork "));
    assert!(!names(&s)[0].contains('\n'));
    let was = names(&s);
    assert!(!s.rename_room(0, "   "));
    assert_eq!(names(&s), was);
    s.set_room_colour(0, 200);
    assert!(s.tabs().rooms()[0].label.colour < 6);
}

#[test]
fn the_session_has_every_room_and_brings_them_back_asleep() {
    let (mut s, _, _) = moved();
    s.rename_room(1, "Work");
    s.set_room_colour(1, 4);
    s.on_event(loaded_in("t2", "http://127.0.0.1:1/b"));
    let saved = s.session();
    assert_eq!(saved.tabs.len(), 2, "the old place has the room in front");
    assert_eq!(saved.rooms.len(), 2);

    let (mut s, fake, seen) = shell();
    s.restore(&saved, None, rect(800));
    drain(&mut s, &seen);
    assert_eq!(names(&s), ["Room 1", "Work"]);
    assert_eq!(s.tabs().rooms()[1].label.colour, 4);
    assert_eq!(opens(&fake).len(), 1, "only the front tab loads");
    assert_eq!(s.session().rooms, saved.rooms);
    s.switch_room(1);
    drain(&mut s, &seen);
    assert_eq!(s.page().url, "http://127.0.0.1:1/b");
}

#[test]
fn a_merged_list_longer_than_a_room_comes_back_whole() {
    let urls: Vec<String> = (0..600).map(|i| format!("https://{i}.example/")).collect();
    let urls: Vec<&str> = urls.iter().map(String::as_str).collect();
    let mut both = saved(&urls[..300], 0);
    let room = |label: &str, tabs: &[&str], front| SavedRoom {
        label: Label {
            name: label.into(),
            colour: 1,
        },
        front,
        tabs: saved(tabs, 0).tabs,
        ..SavedRoom::default()
    };
    both.rooms = vec![room("A", &[], true), room("B", &urls[300..], false)];
    let (mut s, _, seen) = shell();
    s.restore(&both, None, rect(800));
    drain(&mut s, &seen);
    s.remove_room(1);
    assert_eq!(s.tabs().len(), 600);
    // As the next start reads it.
    let text = fb_tabs::restore::session_json(&s.session());
    let again = fb_tabs::restore::parse_session(&text).unwrap().session;
    assert_eq!(again.tabs.len(), 600);
    assert_eq!(again.tabs[599].url, urls[599]);
}

#[test]
fn a_closing_window_leaves_its_rooms_to_the_other_one() {
    let (mut s, fake, seen) = moved();
    s.set_window_handle(ONE);
    let two = s.new_window(false).expect("a window");
    assert!(s.select(two));
    s.set_window_handle(TWO);
    s.place(rect(600));
    let other = s.new_tab("http://127.0.0.1:1/z", Place::End, true);
    assert!(s.close_window(MAIN_WINDOW));
    fake.destroy_window(ONE);
    drain(&mut s, &seen);
    assert_eq!(s.selected(), two);
    assert_eq!(s.take_said(), Some(Said::RoomsCame));
    assert_eq!(s.active(), Some(other.as_str()));
    assert_eq!(names(&s).len(), 3);
    assert_eq!(s.tabs().room_tabs(1).len(), 2);
    assert_eq!(s.tabs().room_tabs(2).len(), 1);
    assert_eq!(s.sleep_level("t1"), Level::Discarded);
    assert!(fake.state.borrow().dead.is_empty());
    s.switch_room(1);
    drain(&mut s, &seen);
    assert_eq!(s.active(), Some("t3"));
    assert!(visible(&fake, "t3"));
}

#[test]
fn a_private_window_has_no_rooms() {
    let (mut s, _, _) = three();
    let p = s.new_window(true).expect("a private window");
    assert!(s.select(p));
    assert!(!s.new_room());
    assert!(!s.tabs().has_rooms());
}
