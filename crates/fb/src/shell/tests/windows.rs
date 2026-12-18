//! Tests of `shell/windows.rs`: several windows.

use super::*;
use fb_tabs::restore::Session;
use fb_web::Slot;
use fb_web::fake::FakeWeb;

const ONE: isize = 11;
const TWO: isize = 22;
const A: &str = "http://127.0.0.1:1/a";
const B: &str = "http://127.0.0.1:1/b";

/// Two tabs in the first window, the first in front; a second, empty window.
fn two_windows() -> (Shell, FakeWeb, Seen, WinId) {
    let (mut s, fake, seen) = shell();
    s.set_window_handle(ONE);
    s.restore(&saved(&[A, B], 0), None, rect(800));
    drain(&mut s, &seen);
    let two = s.new_window().expect("a second window");
    assert!(s.select(two));
    s.set_window_handle(TWO);
    s.place(rect(600));
    assert!(s.select(MAIN_WINDOW));
    (s, fake, seen, two)
}

fn parent_of(fake: &FakeWeb, tab: &str) -> Option<isize> {
    fake.state.borrow().parents.get(&Slot::page(tab)).copied()
}

fn opens(fake: &FakeWeb) -> usize {
    fake.calls()
        .iter()
        .filter(|c| matches!(c, Call::Open { .. }))
        .count()
}

#[test]
fn a_moved_tab_keeps_its_page_and_the_window_it_left_can_go() {
    let (mut s, fake, seen, two) = two_windows();
    let made = opens(&fake);
    assert!(s.move_tab("t1", two));
    assert_eq!(
        opens(&fake),
        made + 1,
        "only the next tab of the source wakes"
    );
    assert_eq!(s.selected(), two);
    assert_eq!(s.active(), Some("t1"));
    assert_eq!(parent_of(&fake, "t1"), Some(TWO));
    assert_eq!(parent_of(&fake, "t2"), Some(ONE));
    assert_eq!(s.window_of("t1"), Some(two));
    assert_eq!(fake.view(&Slot::page("t1")).map(|v| v.visible), Some(true));
    drain(&mut s, &seen);
    // The window it came from goes: the moved page lives.
    assert!(s.move_tab("t2", two));
    assert!(s.close_window(MAIN_WINDOW));
    fake.destroy_window(ONE);
    assert_eq!(s.windows(), [two]);
    assert!(fake.state.borrow().dead.is_empty());
}

#[test]
fn a_move_the_engine_refuses_changes_nothing() {
    let (mut s, fake, _seen, two) = two_windows();
    fake.state.borrow_mut().refuse_moves = true;
    assert!(!s.move_tab("t1", two));
    assert_eq!(s.selected(), MAIN_WINDOW);
    assert_eq!(s.window_of("t1"), Some(MAIN_WINDOW));
    assert_eq!(s.active(), Some("t1"));
    assert!(!s.move_tab("t1", MAIN_WINDOW));
    assert!(!s.move_tab("t9", two));
    assert!(!s.move_tab("t1", WinId(99)));
}

#[test]
fn a_sleeping_tab_moves_and_wakes_in_its_new_window() {
    let (mut s, fake, _seen, two) = two_windows();
    assert!(s.is_asleep("t2"));
    assert!(s.move_tab("t2", two));
    assert!(!s.is_asleep("t2"));
    assert_eq!(parent_of(&fake, "t2"), Some(TWO));
}

#[test]
fn closing_a_window_keeps_its_tabs_as_closed_ones() {
    let (mut s, fake, _seen, two) = two_windows();
    assert!(s.move_tab("t1", two));
    assert!(s.close_window(two));
    assert_eq!(s.windows(), [MAIN_WINDOW]);
    assert!(fake.view(&Slot::page("t1")).is_none());
    let session = s.session();
    assert_eq!(session.tabs.len(), 1);
    assert_eq!(session.closed.last().map(|c| c.tab.url.as_str()), Some(A));
    assert!(!s.close_window(MAIN_WINDOW), "the only window stays");
}

#[test]
fn the_last_tab_of_a_window_closes_the_window_only_beside_others() {
    let (mut s, _fake, _seen, two) = two_windows();
    assert!(s.move_tab("t2", two));
    assert_eq!(s.close_tab("t2"), [UiAct::CloseWindow]);
    assert_eq!(s.tabs().len(), 1, "the glue closes the window");
    // The browsing helper's close keeps the window.
    s.close_tab_quiet("t2");
    assert_eq!(s.tabs().len(), 1);
    assert!(s.window_of("t2").is_none());
}

#[test]
fn both_windows_are_saved_the_one_used_last_first_and_come_back() {
    let (mut s, _fake, _seen, two) = two_windows();
    assert!(s.move_tab("t2", two));
    s.set_front(two);
    let session = s.session();
    assert_eq!(session.tabs[0].url, B);
    assert_eq!(session.others.len(), 1);
    assert_eq!(session.others[0].tabs[0].url, A);

    let text = fb_tabs::restore::session_json(&session);
    let back: Session = fb_tabs::restore::parse_session(&text)
        .expect("read back")
        .session;
    assert_eq!(back, session);
    let (mut s, fake, seen) = shell();
    s.set_window_handle(ONE);
    s.restore(&back, None, rect(800));
    let second = s.new_window().expect("a window");
    assert!(s.select(second));
    s.set_window_handle(TWO);
    s.restore_window(&back.others[0], rect(600));
    drain(&mut s, &seen);
    let views: Vec<Option<isize>> = fake
        .state
        .borrow()
        .views
        .keys()
        .map(|slot| fake.state.borrow().parents.get(slot).copied())
        .collect();
    assert_eq!(views, [Some(ONE), Some(TWO)]);
    assert_eq!(s.session(), back);
}

#[test]
fn a_page_up_in_one_window_is_not_up_in_the_other() {
    let (mut s, _fake, _seen, two) = two_windows();
    assert!(s.move_tab("t2", two));
    assert!(s.select(MAIN_WINDOW));
    s.toggle_history();
    assert_eq!(s.internal_page(), Some(InternalPage::History));
    assert!(s.select(two));
    assert_eq!(s.internal_page(), None);
    assert!(s.select(MAIN_WINDOW));
    assert_eq!(s.internal_page(), Some(InternalPage::History));
}

#[test]
fn a_tab_let_go_outside_the_window_asks_for_one_of_its_own() {
    let (mut s, _fake, _seen, _two) = two_windows();
    s.drag_press(1, 100.0, 40.0);
    s.drag_frame(100.0, 200.0, (900.0, 600.0));
    s.drag_to(1200.0, 100.0);
    assert_eq!(s.drag_shown().map(|d| d.over), Some(Over::Outside));
    let acts = s.drag_release();
    let tear = UiAct::TearOff {
        tab: "t2".into(),
        dragged: true,
    };
    assert_eq!(acts.last(), Some(&tear));
    assert_eq!(s.active(), Some("t1"), "the window keeps its front tab");
}

#[test]
fn a_tab_behind_in_another_window_still_sleeps() {
    let (mut s, fake, seen, two) = two_windows();
    assert!(s.move_tab("t1", two));
    s.new_tab("http://127.0.0.1:1/c", Place::End, true);
    drain(&mut s, &seen);
    loaded_all(&mut s);
    assert!(s.select(MAIN_WINDOW));
    let start = Instant::now();
    s.tick(start);
    s.tick(start + Duration::from_secs(24 * 3600));
    // The scroll read before the step, then its time-out.
    s.tick(start + Duration::from_secs(24 * 3600 + 5));
    drain(&mut s, &seen);
    assert!(s.is_asleep("t1"), "{:?}", fake.calls());
    assert_eq!(s.selected(), MAIN_WINDOW);
}

#[test]
fn the_extensions_dialog_of_a_closed_window_shows_in_one_that_stays() {
    let (s, _fake, _seen) = shell();
    let mut s = s.with_store(Some(StoreSite::real()));
    s.set_window_handle(ONE);
    s.restore(&saved(&[A], 0), None, rect(800));
    let two = s.new_window().expect("a second window");
    assert!(s.select(two));
    s.set_window_handle(TWO);
    s.ext_install("C:\\x\\ext");
    assert!(s.view().ext_dialog.is_some());
    assert!(s.close_window(two));
    assert!(
        s.view().ext_dialog.is_some(),
        "not left open where no window shows it"
    );
}

#[test]
fn the_added_bubble_of_a_window_behind_still_goes() {
    let (mut s, _fake, _seen, two) = two_windows();
    assert!(s.select(two));
    s.win.bubble = Some(("x".into(), Instant::now()));
    assert!(s.select(MAIN_WINDOW));
    s.tick(Instant::now() + Duration::from_secs(3600));
    assert!(s.select(two));
    assert_eq!(s.view().ext_bubble, None);
}
