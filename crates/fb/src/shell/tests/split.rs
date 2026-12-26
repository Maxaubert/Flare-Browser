//! Tests of `shell/split.rs`: split view on the fake backend.

use super::*;

fn menu(s: &mut Shell, tab: &str, item: MenuItem) -> Vec<UiAct> {
    s.open_menu(tab, Instant::now());
    s.menu_pick(item)
}

/// Three tabs, `t3` in front, `t1` split to its right.
fn split() -> (Shell, FakeWeb, Seen) {
    let (mut s, fake, seen) = three();
    menu(&mut s, "t1", MenuItem::Split);
    drain(&mut s, &seen);
    (s, fake, seen)
}

fn bounds_of(fake: &FakeWeb, tab: &str) -> PhysRect {
    fake.probe(tab).expect("a view").bounds
}

fn half(x: i32) -> PhysRect {
    PhysRect {
        x,
        y: 39,
        w: 393,
        h: 494,
    }
}

fn left() -> PhysRect {
    half(3)
}

fn right() -> PhysRect {
    half(404)
}

fn focus(s: &mut Shell, tab: &str, has: bool) -> Vec<UiAct> {
    s.on_event(WebEvent::Focus {
        tab: tab.into(),
        has,
    })
}

fn front_log(s: &Shell) -> usize {
    s.shown_log().len()
}

#[test]
fn split_with_current_shows_both_views_in_their_boxes_and_groups_the_rows() {
    let (s, fake, _seen) = split();
    assert_eq!(s.active(), Some("t3"));
    assert_eq!(order(&s), ["t2", "t3", "t1"]);
    assert!(visible(&fake, "t3") && visible(&fake, "t1") && !visible(&fake, "t2"));
    assert_eq!(bounds_of(&fake, "t3"), left());
    assert_eq!(bounds_of(&fake, "t1"), right());
    let rows = s.view().rows;
    let groups: Vec<(i32, bool)> = rows.iter().map(|r| (r.group, r.group_front)).collect();
    assert_eq!(groups, [(0, false), (1, true), (3, true)]);
    // A member offers no second split; the outsider does.
    assert!(!rows[1].can_split && !rows[2].can_split);
    assert!(!rows[0].in_split && rows[2].in_split);
    let shown = s.view().split.expect("a split shows");
    assert_eq!(shown.panes.len(), 2);
    assert_eq!(shown.focused.x, 3);
    assert_eq!(s.session().splits.len(), 1);
}

#[test]
fn links_opened_behind_a_pane_go_after_the_group() {
    let (mut s, fake, _seen) = split();
    for _ in 0..2 {
        let acts = s.on_event(WebEvent::NewTab {
            tab: "t3".into(),
            url: "http://127.0.0.1:1/later".into(),
            behind: true,
            link: false,
            ask: None,
        });
        assert!(acts.is_empty());
    }
    assert_eq!(order(&s), ["t2", "t3", "t1", "t4", "t5"]);
    assert_eq!(s.active(), Some("t3"));
    assert!(visible(&fake, "t3") && visible(&fake, "t1"));
    assert!(!visible(&fake, "t4") && !visible(&fake, "t5"));
}

#[test]
fn a_third_pane_is_offered_only_where_it_fits() {
    let (mut s, _fake, _seen) = split();
    // Three columns of 800 px would each be under 200.
    assert!(!s.view().rows[0].can_split);
    s.place(rect(1200));
    assert!(s.view().rows[0].can_split);
}

#[test]
fn a_click_in_the_other_pane_focuses_it_and_losing_the_keys_does_not_move_the_focus() {
    let (mut s, fake, _seen) = split();
    let before = front_log(&s);
    assert!(focus(&mut s, "t1", true).is_empty());
    assert_eq!(s.active(), Some("t1"));
    assert_eq!(s.view().address, "http://127.0.0.1:1/a");
    // Nothing hid or showed for it.
    assert_eq!(front_log(&s), before);
    assert!(visible(&fake, "t1") && visible(&fake, "t3"));
    // The address bar takes the keys: the focused pane stays.
    focus(&mut s, "t1", false);
    assert_eq!(s.active(), Some("t1"));
    // A tab that is not on show never takes the front by it.
    focus(&mut s, "t2", true);
    assert_eq!(s.active(), Some("t1"));
}

#[test]
fn an_overlay_stills_and_hides_every_pane_and_brings_them_back() {
    let (mut s, fake, seen) = split();
    fake.state.borrow_mut().still = Some(vec![9, 9]);
    s.set_quick_still(true);
    s.open_quick();
    assert!(visible(&fake, "t1") && visible(&fake, "t3"));
    drain(&mut s, &seen);
    assert_eq!(s.phase(), Phase::Still);
    assert!(!visible(&fake, "t1") && !visible(&fake, "t3"));
    let parts: Vec<i32> = s.still_parts().iter().map(|(r, _)| r.x).collect();
    assert_eq!(parts, [3, 404]);
    s.close_quick(false);
    assert!(visible(&fake, "t1") && visible(&fake, "t3"));
}

#[test]
fn a_still_that_never_comes_still_hides_the_panes() {
    let (mut s, fake, seen) = split();
    fake.state.borrow_mut().still_silent = true;
    s.set_quick_still(true);
    s.open_quick();
    drain(&mut s, &seen);
    s.tick(Instant::now() + Duration::from_millis(CAPTURE_TIMEOUT_MS + 1));
    assert_eq!(s.phase(), Phase::Still);
    assert!(!visible(&fake, "t1") && !visible(&fake, "t3"));
}

#[test]
fn another_tab_shows_alone_and_a_member_brings_the_split_back() {
    let (mut s, fake, _seen) = split();
    s.pick("t2");
    assert!(visible(&fake, "t2") && !visible(&fake, "t1") && !visible(&fake, "t3"));
    assert_eq!(bounds_of(&fake, "t2"), rect(800));
    assert!(s.view().split.is_none());
    s.pick("t1");
    assert!(visible(&fake, "t1") && visible(&fake, "t3") && !visible(&fake, "t2"));
    assert_eq!(bounds_of(&fake, "t1"), right());
}

#[test]
fn closing_a_pane_gives_the_other_the_whole_area() {
    // The focused one, then the other one.
    for (closed, kept) in [("t3", "t1"), ("t1", "t3")] {
        let (mut s, fake, _seen) = split();
        s.close_tab(closed);
        assert_eq!(s.active(), Some(kept), "{closed}");
        assert!(visible(&fake, kept));
        assert_eq!(bounds_of(&fake, kept), rect(800), "{closed}");
        assert!(s.tabs().splits().is_empty());
    }
}

#[test]
fn remove_from_split_and_separate_all_leave_one_pane() {
    let (mut s, fake, _seen) = split();
    menu(&mut s, "t1", MenuItem::Unsplit);
    assert!(s.tabs().splits().is_empty());
    assert!(visible(&fake, "t3") && !visible(&fake, "t1"));
    assert_eq!(bounds_of(&fake, "t3"), rect(800));

    let (mut s, fake, _seen) = split();
    // The focused tab itself leaves: it shows alone.
    menu(&mut s, "t3", MenuItem::Unsplit);
    assert!(visible(&fake, "t3") && !visible(&fake, "t1"));
    assert_eq!(bounds_of(&fake, "t3"), rect(800));

    let (mut s, fake, _seen) = split();
    menu(&mut s, "t1", MenuItem::SeparateAll);
    assert!(s.tabs().splits().is_empty());
    assert!(visible(&fake, "t3") && !visible(&fake, "t1"));
    assert_eq!(order(&s), ["t2", "t3", "t1"]);
}

#[test]
fn a_visible_pane_never_sleeps() {
    let (mut s, fake, seen) = split();
    loaded_all(&mut s);
    assert!(!s.view().rows[2].can_sleep);
    s.sleep_now("t1", Instant::now());
    drain(&mut s, &seen);
    assert!(!s.is_asleep("t1") && visible(&fake, "t1"));
    let now = Instant::now();
    for hours in [0, 5, 24] {
        s.tick(now + Duration::from_secs(hours * 3600));
        drain(&mut s, &seen);
    }
    assert!(!s.is_asleep("t1") && !s.is_asleep("t3"));
    assert_eq!(s.sleep_level("t1"), Level::Awake);
    assert!(s.is_asleep("t2") || s.sleep_level("t2") != Level::Awake);
}

#[test]
fn a_saved_split_comes_back_with_both_panes_loaded_and_the_rest_asleep() {
    let (s, _, _) = split();
    let saved = s.session();
    let (mut again, fake, seen) = shell();
    again.restore(&saved, None, rect(800));
    drain(&mut again, &seen);
    assert_eq!(fake.controllers(), 2);
    assert_eq!(again.tabs().splits().len(), 1);
    let panes = again.panes();
    assert_eq!(panes.len(), 2);
    for (id, area) in panes {
        assert!(visible(&fake, &id), "{id}");
        assert_eq!(bounds_of(&fake, &id), area);
    }
    assert_eq!(again.session().splits, saved.splits);
}

#[test]
fn a_page_tab_is_a_pane_and_hands_its_pane_to_the_web_tab_that_replaces_it() {
    let (mut s, fake, seen) = three();
    s.toggle_settings();
    let settings = s.active().expect("a settings tab").to_string();
    s.pick("t3");
    // The web view shows once the window has drawn over the page tab's page.
    s.reveal();
    menu(&mut s, &settings, MenuItem::Split);
    drain(&mut s, &seen);
    assert!(visible(&fake, "t3") && s.view().settings_open);
    assert_eq!(bounds_of(&fake, "t3"), left());
    // The web pane is focused: the bar names its page, not Settings.
    assert!(s.internal_page().is_none());
    // A click in the page's box focuses it (it has no view to say so).
    assert_eq!(s.split_click(500, 200), [UiAct::FocusSettings]);
    assert_eq!(s.active(), Some(settings.as_str()));
    assert_eq!(s.internal_page(), Some(InternalPage::Settings));
    assert!(visible(&fake, "t3"));
    // An address typed there: the new web tab takes the pane.
    s.submit_address("http://127.0.0.1:1/new");
    drain(&mut s, &seen);
    let now = s.active().expect("the new tab").to_string();
    assert_ne!(now, settings);
    assert!(!s.view().settings_open);
    assert_eq!(s.tabs().splits().len(), 1);
    assert_eq!(bounds_of(&fake, &now), right());
    assert!(visible(&fake, &now) && visible(&fake, "t3"));
}

#[test]
fn two_browser_pages_show_side_by_side() {
    let (mut s, fake, _seen) = three();
    s.toggle_settings();
    let settings = s.active().expect("settings").to_string();
    s.toggle_history();
    menu(&mut s, &settings, MenuItem::Split);
    let v = s.view();
    assert!(v.settings_open && s.records().history.is_some());
    assert_eq!(v.split.map(|p| p.panes.len()), Some(2));
    assert!(!visible(&fake, "t3"));
    s.pick("t3");
    assert!(!s.view().settings_open && s.records().history.is_none());
}

#[test]
fn a_window_too_small_for_the_split_shows_the_focused_pane_alone() {
    let (mut s, fake, _seen) = split();
    s.place(rect(300));
    assert!(visible(&fake, "t3") && !visible(&fake, "t1"));
    assert_eq!(bounds_of(&fake, "t3"), rect(300));
    assert_eq!(s.tabs().splits().len(), 1);
    s.place(rect(800));
    assert!(visible(&fake, "t1") && visible(&fake, "t3"));
    assert_eq!(bounds_of(&fake, "t1"), right());
}

#[test]
fn full_screen_covers_the_page_area_and_the_others_hide_until_it_ends() {
    let (mut s, fake, _seen) = split();
    s.on_event(WebEvent::FullScreen {
        tab: "t1".into(),
        on: true,
    });
    assert_eq!(s.active(), Some("t1"));
    assert!(visible(&fake, "t1") && !visible(&fake, "t3"));
    assert_eq!(bounds_of(&fake, "t1"), rect(800));
    s.on_event(WebEvent::FullScreen {
        tab: "t1".into(),
        on: false,
    });
    assert!(visible(&fake, "t1") && visible(&fake, "t3"));
    assert_eq!(bounds_of(&fake, "t1"), right());
}

#[test]
fn a_blank_pane_that_is_not_focused_shows_the_plain_ground() {
    let (mut s, fake, seen) = three();
    let blank = s.new_tab(START_PAGE, Place::End, true);
    s.pick("t3");
    s.reveal();
    menu(&mut s, &blank, MenuItem::Split);
    drain(&mut s, &seen);
    assert!(visible(&fake, "t3") && !visible(&fake, &blank));
    assert!(!s.view().newtab);
    s.split_click(500, 200);
    assert_eq!(s.active(), Some(blank.as_str()));
    let v = s.view();
    assert!(v.newtab && v.split.is_some_and(|p| p.blank_focused));
}

#[test]
fn reload_of_a_failed_pane_beside_the_focused_one_shows_it_again() {
    let (mut s, fake, seen) = split();
    s.on_event(WebEvent::Failed {
        tab: "t1".into(),
        why: "gone".into(),
        missing_runtime: false,
    });
    menu(&mut s, "t1", MenuItem::Reload);
    drain(&mut s, &seen);
    assert_eq!(s.active(), Some("t3"));
    assert!(visible(&fake, "t1") && visible(&fake, "t3"));
    assert_eq!(bounds_of(&fake, "t1"), right());
}

#[test]
fn a_discarded_tab_does_not_come_back_in_full_screen() {
    let (mut s, fake, seen) = split();
    loaded_all(&mut s);
    s.on_event(WebEvent::FullScreen {
        tab: "t1".into(),
        on: true,
    });
    // Left in full screen for another tab, it sleeps: its page, and its full screen, are gone.
    s.pick("t2");
    s.sleep_now("t1", Instant::now());
    answer(&mut s, &fake, &seen, "t1", "[0,0]");
    assert!(s.is_asleep("t1"));
    s.pick("t1");
    drain(&mut s, &seen);
    assert!(visible(&fake, "t1") && visible(&fake, "t3"));
    assert_eq!(bounds_of(&fake, "t1"), right());
}

#[test]
fn from_a_browser_page_to_a_split_the_views_wait_for_the_window_to_draw() {
    let (mut s, fake, seen) = split();
    s.toggle_history();
    drain(&mut s, &seen);
    s.pick("t3");
    assert!(!visible(&fake, "t3") && !visible(&fake, "t1"));
    assert!(s.take_reveal_request());
    s.reveal();
    assert!(visible(&fake, "t3") && visible(&fake, "t1"));
}

#[test]
fn another_pane_picked_keeps_the_history_panes_search() {
    let (mut s, _fake, _seen) = three();
    s.toggle_history();
    let history = s.active().expect("history").to_string();
    s.pick("t3");
    s.reveal();
    menu(&mut s, &history, MenuItem::Split);
    menu(&mut s, "t1", MenuItem::Split);
    s.place(rect(1200));
    menu(&mut s, "t1", MenuItem::Split);
    assert_eq!(s.tabs().splits()[0].leaves().len(), 3);
    s.history_search("needle");
    s.take_store_ops();
    s.pick("t1");
    assert!(s.records().history.is_some());
    assert!(s.take_store_ops().is_empty(), "the history was read again");
}

#[test]
fn a_click_on_an_overlay_over_another_pane_is_the_overlays() {
    let (mut s, _fake, _seen) = three();
    s.toggle_settings();
    let settings = s.active().expect("settings").to_string();
    s.toggle_history();
    menu(&mut s, &settings, MenuItem::Split);
    let front = s.active().map(str::to_string);
    s.win.bubble = Some(("An extension".into(), Instant::now()));
    assert!(s.split_click(500, 200).is_empty());
    assert_eq!(s.active().map(str::to_string), front);
}

#[test]
fn closing_a_focused_page_pane_keeps_the_split_in_front() {
    let (mut s, fake, seen) = three();
    // History is opened from t2, then put beside t3.
    s.pick("t2");
    s.toggle_history();
    let history = s.active().expect("history").to_string();
    s.pick("t3");
    s.reveal();
    menu(&mut s, &history, MenuItem::Split);
    drain(&mut s, &seen);
    s.split_click(500, 200);
    assert_eq!(s.active(), Some(history.as_str()));
    s.close_tab(&history);
    s.reveal();
    assert_eq!(s.active(), Some("t3"));
    assert!(visible(&fake, "t3") && !visible(&fake, "t2"));
}

#[test]
fn the_stills_of_the_panes_are_let_go_with_the_overlay() {
    let (mut s, fake, seen) = split();
    fake.state.borrow_mut().still = Some(vec![9, 9]);
    s.set_quick_still(true);
    s.open_quick();
    drain(&mut s, &seen);
    assert_eq!(s.still_parts().len(), 2);
    s.close_quick(false);
    assert!(s.still_parts().is_empty());
}

fn full(s: &mut Shell, tab: &str, on: bool) {
    s.on_event(WebEvent::FullScreen {
        tab: tab.into(),
        on,
    });
}

/// The scripts that told `tab` to leave full screen.
fn told_to_leave(fake: &FakeWeb, tab: &str) -> usize {
    fake.calls()
        .iter()
        .filter(|c| format!("{c:?}").contains("exitFullscreen") && format!("{c:?}").contains(tab))
        .count()
}

#[test]
fn one_page_alone_goes_into_full_screen_and_out_of_it() {
    let (mut s, fake, _) = three();
    full(&mut s, "t1", true);
    assert_eq!(s.page_full(), None, "a tab behind cannot");
    full(&mut s, "t3", true);
    assert_eq!(s.page_full(), Some("t3"));
    full(&mut s, "t3", false);
    assert_eq!(s.page_full(), None);
    assert_eq!(told_to_leave(&fake, "t3"), 0, "it left by itself");
}

#[test]
fn another_tab_in_front_ends_full_screen_and_tells_the_page() {
    let (mut s, fake, _) = three();
    full(&mut s, "t3", true);
    s.pick("t1");
    assert_eq!(s.page_full(), None);
    assert_eq!(told_to_leave(&fake, "t3"), 1);
    s.pick("t3");
    assert_eq!(s.page_full(), None, "it does not come back in it");
}

#[test]
fn a_closed_or_failed_page_ends_full_screen() {
    let (mut s, _fake, _) = three();
    full(&mut s, "t3", true);
    s.close_tab("t3");
    assert_eq!(s.page_full(), None);
    let front = s.active().unwrap().to_string();
    full(&mut s, &front, true);
    assert!(s.page_full().is_some());
    s.on_event(WebEvent::Failed {
        tab: front,
        why: "gone".into(),
        missing_runtime: false,
    });
    assert_eq!(s.page_full(), None);
}

#[test]
fn escape_and_the_bars_keys_end_full_screen_but_reload_does_not() {
    let key = |vk: u32, ctrl: bool| Key::new(vk, ctrl, false, false);
    let esc = fb_tabs::keymap::vk::ESCAPE;
    let (mut s, fake, _) = three();
    for k in [
        key(esc, false),
        key(u32::from(b'L'), true),
        key(u32::from(b'F'), true),
    ] {
        full(&mut s, "t3", true);
        assert!(s.page_full().is_some());
        s.on_key(&k, false);
        assert_eq!(s.page_full(), None, "{k:?}");
        s.on_key(&key(esc, false), false);
        s.close_find();
        s.close_omni(false);
    }
    assert!(told_to_leave(&fake, "t3") >= 3);
    full(&mut s, "t3", true);
    s.on_key(&key(esc, true), false);
    assert!(s.page_full().is_some(), "Ctrl+Escape is not Escape");
    s.on_key(&key(u32::from(b'R'), true), false);
    assert!(s.page_full().is_some());
}

#[test]
fn only_a_page_in_view_can_take_the_keys_from_the_address_field() {
    let (mut s, _fake, _seen) = split();
    assert!(s.can_take_keys("t3") && s.can_take_keys("t1"), "both panes");
    assert!(!s.can_take_keys("t2"));
    // The word of the page left by Ctrl+T comes late.
    s.on_key(&ctrl(vk::T), false);
    let new = s.active().unwrap().to_string();
    assert!(s.can_take_keys(&new));
    assert!(!s.can_take_keys("t3") && !s.can_take_keys("t1"));
}

#[test]
fn a_page_out_of_full_screen_takes_the_keys_only_while_nothing_else_has_them() {
    let (mut s, _fake, _) = three();
    let esc = Key::new(fb_tabs::keymap::vk::ESCAPE, false, false, false);
    full(&mut s, "t3", true);
    s.on_key(&esc, false);
    assert!(s.page_keys_after_full("t3", false), "Escape");
    // Ctrl+F: the find bar's field has the keys. One left open without them stops nothing.
    full(&mut s, "t3", true);
    s.on_key(&ctrl(vk::F), false);
    assert!(!s.page_keys_after_full("t3", true));
    assert!(s.page_keys_after_full("t3", false));
    s.close_find();
    // The centered bar and the quick message bar, open or on their way out.
    full(&mut s, "t3", true);
    s.on_key(&ctrl(vk::L), false);
    assert!(!s.page_keys_after_full("t3", false));
    s.close_omni(true);
    assert!(!s.page_keys_after_full("t3", false));
    s.finish_omni();
    full(&mut s, "t3", true);
    s.on_key(&ctrl(vk::SPACE), false);
    assert!(!s.page_keys_after_full("t3", false));
    s.close_quick(false);
    assert!(s.page_keys_after_full("t3", false));
    // Ctrl+T: another tab shows.
    full(&mut s, "t3", true);
    s.on_key(&ctrl(vk::T), false);
    assert_eq!(s.page_full(), None);
    assert!(!s.page_keys_after_full("t3", false));
}
