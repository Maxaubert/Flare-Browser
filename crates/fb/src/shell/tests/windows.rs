//! Tests of `shell/windows.rs`: several windows.

use super::*;
use fb_tabs::restore::{SavedWindow, Session};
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
    let two = s.new_window(false).expect("a second window");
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

// ---- a tab dragged into another window (step 5) ----

const SIDE: f64 = 200.0;
const TOP: f64 = 50.0;

/// Both windows with a page area: window 1 has a (in front) and b, window 2 has c.
fn drag_windows() -> (Shell, FakeWeb, Seen, WinId) {
    let (mut s, fake, seen, two) = two_windows();
    s.place(page());
    assert!(s.select(two));
    s.place(page());
    s.new_tab("http://127.0.0.1:1/c", Place::End, true);
    assert!(s.select(MAIN_WINDOW));
    drain(&mut s, &seen);
    (s, fake, seen, two)
}

fn page() -> PhysRect {
    PhysRect {
        x: 200,
        y: 36,
        w: 806,
        h: 500,
    }
}

fn frame(x: f64, y: f64) -> DestFrame {
    DestFrame {
        at: (x, y),
        side_right: SIDE,
        size: (1100.0, 800.0),
        list_top: TOP,
    }
}

/// Holds the tab `tab` of window 1 outside it, over `two` at `(x, y)`.
fn carry_over(s: &mut Shell, tab: &str, two: WinId, x: f64, y: f64) {
    let row = s.tabs().index_of(tab).expect("a row");
    let at = TOP + 32.0 * row as f64 + 10.0;
    s.drag_press(row, at, TOP);
    s.drag_frame(100.0, SIDE, (1100.0, 800.0));
    s.drag_to(-10.0, 300.0);
    assert!(s.drag_across(Some((two, frame(x, y)))));
}

fn land(s: &mut Shell) -> Vec<UiAct> {
    let acts = s.drag_release();
    let moved = acts.into_iter().find_map(|a| match a {
        UiAct::MoveAcross { tab, dest, landing } => Some((tab, dest, landing)),
        _ => None,
    });
    let Some((tab, dest, landing)) = moved else {
        return Vec::new();
    };
    assert!(s.select(dest));
    s.land(&tab, landing)
}

#[test]
fn over_another_windows_page_it_previews_and_splits_there() {
    let (mut s, fake, _seen, two) = drag_windows();
    carry_over(&mut s, "t1", two, 900.0, 250.0);
    assert_eq!(s.drag_shown(), None, "not drawn in its own window");
    assert!(s.select(two));
    let shown = s.drag_shown().expect("drawn in the other one");
    assert!(shown.foreign);
    let (at, _) = shown.preview.expect("a preview");
    assert!(s.select(MAIN_WINDOW));
    land(&mut s);
    assert_eq!(s.selected(), two);
    assert_eq!(s.window_of("t1"), Some(two));
    assert_eq!(s.pane_of("t1"), Some(at), "the preview was the pane");
    assert_eq!(parent_of(&fake, "t1"), Some(TWO));
    assert_eq!(s.drag_shown(), None);
    assert!(s.select(MAIN_WINDOW));
    assert_eq!(s.tabs().ids(), ["t2"]);
    assert_eq!(s.drag_shown(), None);
}

#[test]
fn over_another_windows_sidebar_the_rows_make_a_gap_and_it_lands_there() {
    let (mut s, _fake, _seen, two) = drag_windows();
    carry_over(&mut s, "t1", two, 100.0, TOP + 2.0);
    assert!(s.select(two));
    assert_eq!(s.view().rows[0].offset, 32.0);
    assert!(s.select(MAIN_WINDOW));
    land(&mut s);
    assert_eq!(s.tabs().ids(), ["t1", "t3"]);
    assert_eq!(s.active(), Some("t1"));
    assert_eq!(s.view().rows[1].offset, 0.0);
}

#[test]
fn leaving_the_other_window_or_cancelling_takes_the_preview_away() {
    let (mut s, _fake, _seen, two) = drag_windows();
    carry_over(&mut s, "t1", two, 900.0, 250.0);
    // Over nothing again: a release tears it off, as before.
    assert!(s.drag_across(None));
    assert!(s.select(two));
    assert_eq!(s.drag_shown(), None);
    assert!(s.select(MAIN_WINDOW));
    assert!(
        matches!(s.drag_release().last(), Some(UiAct::TearOff { .. })),
        "outside every window"
    );

    carry_over(&mut s, "t1", two, 900.0, 250.0);
    s.drag_cancel();
    assert!(s.select(two));
    assert_eq!(s.drag_shown(), None);
    assert!(s.select(MAIN_WINDOW));
    assert_eq!(s.window_of("t1"), Some(MAIN_WINDOW));

    // The other window's top row: nothing happens.
    carry_over(&mut s, "t1", two, 600.0, 10.0);
    assert!(land(&mut s).is_empty());
    assert_eq!(s.window_of("t1"), Some(MAIN_WINDOW));

    // Back over its own sidebar.
    carry_over(&mut s, "t1", two, 900.0, 250.0);
    s.drag_to(100.0, TOP + 10.0);
    assert!(s.select(two));
    assert_eq!(s.drag_shown(), None);
}

#[test]
fn a_pinned_tab_stays_pinned_and_a_copy_splits_the_other_window() {
    let (mut s, _fake, _seen, two) = drag_windows();
    s.win.tabs.set_pinned("t1", true);
    carry_over(&mut s, "t1", two, 900.0, 250.0);
    land(&mut s);
    assert_eq!(s.window_of("t1"), Some(MAIN_WINDOW));
    assert_eq!(s.selected(), two);
    assert_eq!(s.tabs().len(), 2);
    assert_eq!(s.panes().len(), 2);
}

#[test]
fn a_move_across_the_engine_refuses_changes_nothing() {
    let (mut s, fake, _seen, two) = drag_windows();
    carry_over(&mut s, "t1", two, 900.0, 250.0);
    fake.state.borrow_mut().refuse_moves = true;
    assert!(land(&mut s).is_empty());
    assert_eq!(s.window_of("t1"), Some(MAIN_WINDOW));
}

#[test]
fn a_window_not_restored_yet_keeps_its_tabs_in_the_session() {
    let (mut s, _fake, _seen) = shell();
    s.set_window_handle(ONE);
    s.restore(&saved(&[A], 0), None, rect(800));
    let other = SavedWindow {
        tabs: saved(&[B], 0).tabs,
        ..SavedWindow::default()
    };
    // One that no window could be made for, and one whose window is being made.
    s.hold_saved(None, &other);
    let two = s.new_window(false).expect("a window");
    s.hold_saved(Some(two), &other);
    assert_eq!(s.session().others.len(), 2);
    // Its window never came.
    s.drop_empty_window(two);
    assert_eq!(s.session().others.len(), 2);
    let three = s.new_window(false).expect("a window");
    s.hold_saved(Some(three), &other);
    assert!(s.select(three));
    s.restore_window(&other, rect(600));
    assert_eq!(s.session().others.len(), 3, "once, not twice");
}

#[test]
fn a_download_toasts_in_the_window_it_started_in() {
    let (mut s, _fake, _seen, two) = two_windows();
    assert!(s.select(two));
    s.download_wins.insert(7, (two, false));
    assert!(s.select(MAIN_WINDOW));
    s.download_moved(7, true, true);
    assert_eq!(s.toasts(), 0);
    assert!(s.select(two));
    assert_eq!(s.toasts(), 1);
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
    let second = s.new_window(false).expect("a window");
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
    let two = s.new_window(false).expect("a second window");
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

#[test]
fn closing_a_window_shuts_a_closed_page_that_still_waited_on_its_screen() {
    let (mut s, fake, seen, two) = two_windows();
    assert!(s.move_tab("t1", two));
    assert!(s.move_tab("t2", two));
    drain(&mut s, &seen);
    loaded_all(&mut s);
    let front = s.active().unwrap().to_string();
    s.close_tab(&front);
    drain(&mut s, &seen);
    assert!(fake.view(&Slot::page(&front)).is_some(), "it waits");
    assert!(s.close_window(two));
    assert!(fake.view(&Slot::page(&front)).is_none());
}

#[test]
fn closing_a_window_shuts_a_closed_page_that_was_just_hidden() {
    let (mut s, fake, seen, two) = two_windows();
    assert!(s.move_tab("t1", two));
    assert!(s.move_tab("t2", two));
    drain(&mut s, &seen);
    loaded_all(&mut s);
    let front = s.active().unwrap().to_string();
    s.close_tab(&front);
    s.end_hold("the test");
    let view = fake.view(&Slot::page(&front)).expect("closed later");
    assert!(!view.visible);
    assert!(s.close_window(two));
    assert!(fake.view(&Slot::page(&front)).is_none());
}

#[test]
fn mute_goes_with_the_tab_to_another_window() {
    let (mut s, fake, _seen, two) = two_windows();
    s.open_menu("t1", Instant::now());
    s.menu_pick(MenuItem::Mute);
    assert!(s.move_tab("t1", two));
    assert_eq!(s.muted_tabs(), ["t1"]);
    assert!(fake.probe("t1").expect("a view").muted);
    assert!(s.view().rows.iter().any(|r| r.id == "t1" && r.muted));
}

/// F11 in one window made the pages of every other one square, for good when that window closed.
#[test]
fn a_page_has_the_corners_of_its_own_window() {
    let (mut s, fake, seen, two) = two_windows();
    let corners = |tab: &str| fake.view(&Slot::page(tab)).map(|v| v.corners);
    s.set_page_corners(12.0);
    assert_eq!(corners("t1"), Some(12.0));
    // A page woken, or opened, later.
    s.pick("t2");
    drain(&mut s, &seen);
    let opened = s.new_tab(A, Place::End, false);
    drain(&mut s, &seen);
    assert_eq!([corners("t2"), corners(&opened)], [Some(12.0); 2]);
    // The other window in full screen.
    assert!(s.select(two));
    s.set_page_corners(8.0);
    let third = s.new_tab(B, Place::End, true);
    drain(&mut s, &seen);
    assert_eq!(corners(&third), Some(8.0));
    s.set_page_corners(0.0);
    assert_eq!([corners(&third), corners("t1")], [Some(0.0), Some(12.0)]);
    // A page that moves takes the corners of the window it comes to.
    assert!(s.move_tab("t1", two));
    assert_eq!(corners("t1"), Some(0.0));
    assert!(s.move_tab("t1", MAIN_WINDOW));
    assert_eq!(corners("t1"), Some(12.0));
    assert!(s.close_window(two));
    let last = s.new_tab(B, Place::End, true);
    drain(&mut s, &seen);
    for tab in ["t1", "t2", &opened, &last] {
        assert_eq!(corners(tab), Some(12.0), "{tab}");
    }
}
