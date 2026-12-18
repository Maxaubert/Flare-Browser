//! Tests of `shell/drag.rs`: a tab dragged onto the page, and the gaps of a split, on the fake backend.

use super::*;
use fb_tabs::drag_zone::Kind;
use fb_tabs::sidebar::ROW_PITCH;

const TOP: f64 = 50.0;
const PAGE: PhysRect = PhysRect {
    x: 200,
    y: 36,
    w: 806,
    h: 500,
};
const WINDOW: (f64, f64) = (1100.0, 800.0);

fn row_y(row: usize) -> f64 {
    TOP + f64::from(ROW_PITCH) * row as f64 + 10.0
}

/// Presses the row, as the window does: the sidebar ends at 200.
fn press(s: &mut Shell, tab: &str) {
    let row = s.tabs().index_of(tab).expect("a row");
    s.drag_press(row, row_y(row), TOP);
    s.drag_frame(100.0, 200.0, WINDOW);
}

/// The pointer at shares of the page area.
fn over(s: &mut Shell, fx: f64, fy: f64) {
    s.drag_to(
        f64::from(PAGE.x) + f64::from(PAGE.w) * fx,
        f64::from(PAGE.y) + f64::from(PAGE.h) * fy,
    );
}

fn three_tabs() -> (Shell, FakeWeb, Seen) {
    let (mut s, fake, seen) = three();
    s.place(PAGE);
    (s, fake, seen)
}

fn preview(s: &Shell) -> (PhysRect, Kind) {
    s.drag_shown().and_then(|d| d.preview).expect("a preview")
}

fn pane(s: &Shell, tab: &str) -> PhysRect {
    s.pane_of(tab).expect("a pane")
}

fn four() -> Vec<String> {
    ["t1", "t2", "t3", "t4"].map(String::from).to_vec()
}

#[test]
fn each_side_of_the_page_splits_there_and_the_preview_is_the_pane() {
    for (fx, fy) in [(0.1, 0.5), (0.9, 0.5), (0.5, 0.1), (0.5, 0.9)] {
        let (mut s, fake, _seen) = three_tabs();
        press(&mut s, "t1");
        over(&mut s, fx, fy);
        // The page shows the tab that was in front, with the preview on it.
        assert_eq!(s.active(), Some("t3"));
        assert!(visible(&fake, "t3") && !visible(&fake, "t1"));
        assert!(!s.dragging(), "the rows are not carried over the page");
        assert!(s.view().rows.iter().all(|r| r.offset == 0.0));
        let (at, _) = preview(&s);
        s.drag_release();
        assert_eq!(s.active(), Some("t1"), "{fx} {fy}");
        assert_eq!(pane(&s, "t1"), at, "{fx} {fy}");
        assert!(visible(&fake, "t1") && visible(&fake, "t3"));
        let other = pane(&s, "t3");
        let before = if fx == 0.5 {
            (at.y < other.y) == (fy < 0.5)
        } else {
            (at.x < other.x) == (fx < 0.5)
        };
        assert!(before, "{fx} {fy}: {at:?} {other:?}");
    }
}

#[test]
fn a_third_and_fourth_pane_nest_and_a_full_split_replaces() {
    let (mut s, fake, seen) = three_tabs();
    s.place(PhysRect { h: 700, ..PAGE });
    s.new_tab("http://127.0.0.1:1/d", Place::End, true);
    s.new_tab("http://127.0.0.1:1/e", Place::End, true);
    s.pick("t1");
    drain(&mut s, &seen);
    let drop = |s: &mut Shell, tab: &str, target: &str, fx: f64, fy: f64| {
        press(s, tab);
        // Over the page first: the split comes up, then its pane is aimed at.
        over(s, 0.5, 0.5);
        let r = pane(s, target);
        s.drag_to(
            f64::from(r.x) + f64::from(r.w) * fx,
            f64::from(r.y) + f64::from(r.h) * fy,
        );
        let shown = preview(s);
        s.drag_release();
        shown
    };
    drop(&mut s, "t2", "t1", 0.9, 0.5);
    s.pick("t1");
    let (at, _) = drop(&mut s, "t3", "t2", 0.5, 0.85);
    assert_eq!(pane(&s, "t3"), at);
    s.pick("t1");
    drop(&mut s, "t4", "t1", 0.5, 0.85);
    assert_eq!(s.panes().len(), 4);
    let fifth = s.tabs().ids().into_iter().find(|t| !four().contains(t));
    let fifth = fifth.expect("a fifth tab");
    s.pick("t1");
    let (at, kind) = drop(&mut s, &fifth, "t2", 0.5, 0.3);
    assert_eq!(kind, Kind::Replace);
    assert_eq!(pane(&s, &fifth), at);
    assert_eq!(s.panes().len(), 4);
    assert!(!s.is_visible("t2") && !visible(&fake, "t2"));
    assert!(s.tabs().split_of("t2").is_none());
}

#[test]
fn a_drag_that_comes_back_to_the_sidebar_reorders_as_before() {
    let (mut s, fake, _seen) = three_tabs();
    press(&mut s, "t1");
    over(&mut s, 0.5, 0.5);
    s.drag_to(100.0, row_y(2) + 2.0);
    assert_eq!(s.active(), Some("t1"));
    assert!(s.dragging() && visible(&fake, "t1"));
    s.drag_release();
    assert_eq!(order(&s), ["t2", "t3", "t1"]);
    assert_eq!(s.active(), Some("t1"));
    assert!(s.tabs().splits().is_empty());
}

#[test]
fn a_release_elsewhere_or_a_cancel_changes_nothing() {
    for end in ["top row", "outside", "cancel", "escape"] {
        let (mut s, fake, _seen) = three_tabs();
        press(&mut s, "t1");
        over(&mut s, 0.9, 0.5);
        match end {
            "top row" => {
                s.drag_to(600.0, 10.0);
                assert_eq!(s.drag_shown().unwrap().preview, None);
                s.drag_release();
            }
            "outside" => {
                s.drag_to(-30.0, 300.0);
                s.drag_release();
            }
            "cancel" => {
                s.drag_cancel();
            }
            _ => {
                s.on_key(&Key::new(vk::ESCAPE, false, false, false), false);
            }
        }
        assert_eq!(s.active(), Some("t3"), "{end}");
        assert_eq!(order(&s), ["t1", "t2", "t3"], "{end}");
        assert!(s.tabs().splits().is_empty() && !s.holding(), "{end}");
        assert!(visible(&fake, "t3") && !visible(&fake, "t1"), "{end}");
        // The button's late release does nothing.
        s.drag_release();
        assert_eq!(s.active(), Some("t3"), "{end}");
    }
}

#[test]
fn a_pull_sideways_picks_the_row_up_and_a_still_press_is_a_click() {
    let (mut s, _fake, _seen) = three_tabs();
    press(&mut s, "t1");
    s.drag_to(103.0, row_y(0));
    assert!(!s.dragging_any());
    s.drag_to(104.0, row_y(0));
    assert!(s.dragging_any());
    s.drag_release();
    assert_eq!(order(&s), ["t1", "t2", "t3"]);
    assert_eq!(s.active(), Some("t1"));
}

#[test]
fn the_front_tab_dragged_pairs_with_the_tab_used_before_it() {
    let (mut s, fake, _seen) = three_tabs();
    s.pick("t1");
    s.pick("t2");
    press(&mut s, "t2");
    over(&mut s, 0.9, 0.5);
    assert_eq!(s.active(), Some("t1"));
    s.drag_release();
    assert_eq!(s.active(), Some("t2"));
    assert!(visible(&fake, "t1") && visible(&fake, "t2") && !visible(&fake, "t3"));
    assert!(pane(&s, "t2").x > pane(&s, "t1").x);
}

#[test]
fn a_member_dragged_moves_within_its_split() {
    let (mut s, _fake, _seen) = three_tabs();
    press(&mut s, "t1");
    over(&mut s, 0.9, 0.5);
    s.drag_release();
    press(&mut s, "t1");
    over(&mut s, 0.5, 0.5);
    // Over its own pane the layout stays.
    let own = pane(&s, "t1");
    s.drag_to(f64::from(own.x + own.w / 2), f64::from(own.y + own.h / 2));
    assert_eq!(preview(&s), (own, Kind::Stay));
    s.drag_release();
    assert_eq!(pane(&s, "t1"), own);
    press(&mut s, "t1");
    let other = pane(&s, "t3");
    s.drag_to(
        f64::from(other.x + other.w / 5),
        f64::from(other.y + other.h / 2),
    );
    s.drag_release();
    assert!(pane(&s, "t1").x < pane(&s, "t3").x);
    assert_eq!(s.panes().len(), 2);
}

#[test]
fn the_only_tab_gets_a_new_tab_beside_it() {
    let (mut s, _fake, seen) = shell();
    s.open("http://127.0.0.1:1/a", PAGE);
    drain(&mut s, &seen);
    press(&mut s, "t1");
    over(&mut s, 0.9, 0.5);
    let (at, _) = preview(&s);
    s.drag_release();
    assert_eq!(s.tabs().len(), 2);
    assert_eq!(s.active(), Some("t1"));
    assert_eq!(pane(&s, "t1"), at);
    assert!(pane(&s, "t2").x < at.x);
}

#[test]
fn a_pinned_tab_stays_pinned_and_a_copy_goes_into_the_split() {
    let (mut s, _fake, _seen) = three_tabs();
    s.toggle_pin("t1");
    press(&mut s, "t1");
    over(&mut s, 0.9, 0.5);
    s.drag_release();
    assert!(s.tabs().get("t1").is_some_and(|t| t.pinned));
    assert!(s.tabs().split_of("t1").is_none());
    assert_eq!(s.tabs().len(), 4);
    let copy = s.active().unwrap().to_string();
    assert!(copy != "t1" && s.is_visible(&copy) && s.is_visible("t3"));
    assert_eq!(s.page_of(&copy).unwrap().url, "http://127.0.0.1:1/a");
}

#[test]
fn a_gap_resizes_the_views_live_escape_restores_and_a_double_click_evens_them() {
    let (mut s, fake, _seen) = three_tabs();
    press(&mut s, "t1");
    over(&mut s, 0.9, 0.5);
    s.drag_release();
    let even = (pane(&s, "t3"), pane(&s, "t1"));
    let gap = |s: &Shell| s.split_shown().unwrap().gaps[0].0;
    assert!(s.split_shown().unwrap().gaps[0].1, "side by side");
    let (x, y) = (PAGE.x + gap(&s).x + 2, PAGE.y + 100);
    s.gap_press(0, x, y);
    assert!(s.holding());
    s.gap_to(x + 90, y);
    assert_eq!(pane(&s, "t3").w, even.0.w + 90);
    assert_eq!(fake.probe("t3").unwrap().bounds, pane(&s, "t3"));
    // Far past the limit it stops at the smallest pane, and comes back with the pointer.
    s.gap_to(x + 5000, y);
    assert_eq!(pane(&s, "t1").w, 200);
    s.gap_to(x + 90, y);
    assert_eq!(pane(&s, "t3").w, even.0.w + 90);
    s.on_key(&Key::new(vk::ESCAPE, false, false, false), false);
    assert!(!s.holding());
    assert_eq!((pane(&s, "t3"), pane(&s, "t1")), even);
    let saved = s.session().splits;
    s.gap_press(0, x, y);
    s.gap_to(x - 60, y);
    s.gap_release();
    assert_ne!(s.session().splits, saved);
    assert_eq!(pane(&s, "t3").w, even.0.w - 60);
    s.gap_equalize(0);
    assert_eq!((pane(&s, "t3"), pane(&s, "t1")), even);
}

/// At 225 % the pointer comes in logical px and the page area in physical ones: the scale that travels with the
/// page area maps one to the other (nothing else tells the shell the scale).
#[test]
fn at_225_percent_the_pointer_over_the_page_is_over_the_page() {
    let (mut s, _fake, _seen) = three();
    let page = PhysRect {
        x: 450,
        y: 81,
        w: 1814,
        h: 1125,
    };
    s.place_at(page, 2.25);
    press(&mut s, "t1");
    // Physical (675, 675): on the page, though 300 alone is left of its physical edge.
    s.drag_to(300.0, 300.0);
    assert_eq!(s.drag_shown().unwrap().over, Over::Page);
    let (at, _) = preview(&s);
    assert!(at.x <= 675 && 675 < at.x + at.w, "{at:?}");
}

#[test]
fn a_new_scale_on_the_same_page_area_lays_the_panes_out_again() {
    let (mut s, fake, _seen) = three_tabs();
    press(&mut s, "t1");
    over(&mut s, 0.9, 0.5);
    s.drag_release();
    let before = pane(&s, "t3");
    s.place_at(PAGE, 1.5);
    assert_ne!(pane(&s, "t3"), before);
    assert_eq!(fake.probe("t3").unwrap().bounds, pane(&s, "t3"));
}

#[test]
fn a_tab_closed_mid_drag_takes_the_preview_down_though_the_pointer_is_still() {
    let (mut s, _fake, _seen) = three_tabs();
    press(&mut s, "t1");
    over(&mut s, 0.9, 0.5);
    assert!(s.drag_shown().is_some());
    s.close_tab("t2");
    assert_eq!(s.drag_shown(), None);
}
