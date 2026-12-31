//! Tests of `shell/air.rs`.

use super::*;

// ---- the still drawn before the view hides (PR 15) ----

#[test]
fn the_view_hides_only_once_the_window_has_the_still_covered() {
    let (mut s, fake, seen) = three();
    fake.state.borrow_mut().still = Some(vec![9, 9]);
    s.set_quick_still(true);
    s.open_quick();
    drain_events(&mut s, &seen);
    // The still arrived: the window has it ready, the view still on top (hidden at once, the first open showed
    // the bare area until the still's first frame).
    let t = s.covering().expect("the still is made ready first");
    assert!(!s.view().show_still && s.still().0.is_some());
    assert!(visible(&fake, "t3"));
    // An older still changes nothing.
    assert!(!s.hide_behind_still(t - 1, true));
    assert!(visible(&fake, "t3"));
    // The window has it decoded and covered: the view hides.
    assert!(s.hide_behind_still(t, true));
    assert_eq!(s.phase(), Phase::Still);
    assert!(s.view().show_still && !visible(&fake, "t3"));
    assert_eq!(s.hide_log().last().map(|h| h.1), Some("covered"));
    // A second time changes nothing.
    assert!(!s.hide_behind_still(t, true));
    assert_eq!(s.hide_log().len(), 1);
}

#[test]
fn the_bar_closed_before_the_stills_frame_leaves_the_page_live() {
    let (mut s, fake, seen) = three();
    fake.state.borrow_mut().still = Some(vec![9, 9]);
    s.set_quick_still(true);
    s.open_quick();
    drain_events(&mut s, &seen);
    let t = s.covering().expect("covering");
    s.close_quick(false);
    assert_eq!(s.phase(), Phase::Live);
    assert!(visible(&fake, "t3") && !s.view().show_still);
    // The window's late turn hides nothing.
    assert!(!s.hide_behind_still(t, true));
    assert!(visible(&fake, "t3"));
}

#[test]
fn a_stills_frame_that_never_comes_hides_the_view_after_its_time_out() {
    let (mut s, fake, seen) = three();
    fake.state.borrow_mut().still = Some(vec![9, 9]);
    s.set_quick_still(true);
    s.open_quick();
    drain_events(&mut s, &seen);
    assert!(s.covering().is_some());
    let now = Instant::now();
    s.tick(now);
    assert!(s.covering().is_some() && visible(&fake, "t3"));
    assert!(s.tick(now + Duration::from_millis(COVER_TIMEOUT_MS)));
    assert_eq!(s.phase(), Phase::Still);
    assert!(!visible(&fake, "t3"));
    assert_eq!(s.hide_log().last().map(|h| h.1), Some("timeout"));
    // The window draws the page area again after this hide too, once.
    assert!(s.take_uncovered_hide());
    assert!(!s.take_uncovered_hide());
}

/// A blurred background takes the window longer: the view waits the time it asked for, then hides anyway.
#[test]
fn a_still_being_blurred_keeps_the_view_up_for_the_wait_asked() {
    let (mut s, fake, seen) = three();
    fake.state.borrow_mut().still = Some(vec![9, 9]);
    s.set_quick_still(true);
    s.open_quick();
    drain_events(&mut s, &seen);
    let t = s.covering().expect("covering");
    // An older token asks for nothing.
    s.cover_wait(t + 1, Duration::from_secs(5));
    let now = Instant::now();
    s.cover_wait(t, Duration::from_millis(900));
    s.tick(now + Duration::from_millis(COVER_TIMEOUT_MS));
    assert!(s.covering().is_some() && visible(&fake, "t3"));
    // The blur came: the window covers and hides as always.
    assert!(s.hide_behind_still(t, true));
    assert!(!visible(&fake, "t3"));
    // The next still waits the usual time again.
    s.close_quick(false);
    s.set_quick_still(true);
    s.open_quick();
    drain_events(&mut s, &seen);
    assert!(s.covering().is_some());
    assert!(s.tick(Instant::now() + Duration::from_millis(COVER_TIMEOUT_MS)));
    assert_eq!(s.hide_log().last().map(|h| h.1), Some("timeout"));
}

#[test]
fn a_still_being_blurred_hides_the_view_when_its_wait_ends() {
    let (mut s, fake, seen) = three();
    fake.state.borrow_mut().still = Some(vec![9, 9]);
    s.set_quick_still(true);
    s.open_quick();
    drain_events(&mut s, &seen);
    let t = s.covering().expect("covering");
    s.cover_wait(t, Duration::from_millis(900));
    assert!(s.tick(Instant::now() + Duration::from_millis(900)));
    assert!(!visible(&fake, "t3"));
    assert_eq!(s.hide_log().last().map(|h| h.1), Some("timeout"));
}

#[test]
fn another_tab_in_front_while_the_still_is_drawn_starts_over() {
    let (mut s, fake, seen) = three();
    fake.state.borrow_mut().still = Some(vec![9, 9]);
    s.set_quick_still(true);
    s.open_quick();
    drain_events(&mut s, &seen);
    let t = s.covering().expect("covering");
    s.close_quick(false);
    s.pick("t1");
    drain(&mut s, &seen);
    assert!(!s.hide_behind_still(t, true));
    assert_eq!(s.phase(), Phase::Live);
    assert!(visible(&fake, "t1"));
}

/// Max, 2026-12-18: a right click on a tab stopped the page's animation. No menu hides the page or takes a
/// still, and another menu takes the place of the open one.
#[test]
fn a_menu_leaves_the_page_live() {
    let (mut s, fake, seen) = three();
    fake.state.borrow_mut().still = Some(vec![9, 9]);
    s.open_menu("t3", Instant::now());
    assert_eq!(s.view().menu, Some(2));
    drain(&mut s, &seen);
    assert_eq!(s.phase(), Phase::Live);
    assert!(visible(&fake, "t3") && !s.view().show_still);
    // A right click on another row in the same gesture.
    s.open_menu("t1", Instant::now());
    assert_eq!(s.view().menu, Some(0));
    s.open_tool_menu(crate::toolbar::Tool::Downloads);
    assert_eq!(s.view().menu, None, "one menu at a time");
    assert_eq!(s.phase(), Phase::Live);
    assert!(visible(&fake, "t3") && s.still().0.is_none());
}

#[test]
fn an_overlay_covers_the_page_with_its_still_and_gives_it_back() {
    let (mut s, fake, seen) = three();
    fake.state.borrow_mut().still = Some(vec![9, 9]);
    let now = Instant::now();
    cover(&mut s, now);
    // The still is asked for while the page still shows.
    assert!(matches!(s.phase(), Phase::Capturing(_)));
    assert!(visible(&fake, "t3"));
    drain(&mut s, &seen);
    assert_eq!(s.phase(), Phase::Still);
    assert!(!visible(&fake, "t3"));
    assert_eq!(s.still().0, Some(&[9u8, 9][..]));
    assert!(s.view().show_still);
    uncover(&mut s);
    assert_eq!(s.phase(), Phase::Live);
    assert!(visible(&fake, "t3"));
    assert!(s.still().0.is_none());
    assert!(!s.view().show_still);
}

#[test]
fn a_new_front_tab_shows_its_page_live() {
    // PR 23: a tooltip is no overlay (it has a window of its own), so nothing a tooltip does reaches the shell.
    // Closing the tab in front, a new tab and a key that switches leave the page in front live and shown.
    let (mut s, fake, seen) = three();
    s.close_tab("t3");
    assert_eq!(s.phase(), Phase::Live);
    assert!(visible(&fake, "t2"));
    assert!(!s.view().show_still);
    s.new_blank_tab();
    drain(&mut s, &seen);
    assert_eq!(s.phase(), Phase::Live);
    let front = s.active().unwrap().to_string();
    assert!(!visible(&fake, &front));
    assert!(s.view().newtab);
    s.on_key(&ctrl(vk::KEY_1), false);
    assert_eq!(s.phase(), Phase::Live);
    // Coming from the new tab page, the view shows once the window drew the page area without it.
    assert!(s.take_reveal_request());
    s.reveal();
    assert!(visible(&fake, "t1"));
    assert!(s.hide_log().is_empty(), "no view hid behind a still");
}

#[test]
fn the_page_brought_to_the_front_by_a_key_or_a_pop_up_takes_the_keys() {
    let (mut s, _, seen) = three();
    // A page tab by key: the page takes the keys; a blank one by key: the address field.
    assert_eq!(s.on_key(&ctrl(vk::KEY_1), false), vec![UiAct::FocusPage]);
    s.on_key(&ctrl(vk::T), false);
    drain(&mut s, &seen);
    assert_eq!(s.on_key(&ctrl(vk::KEY_1), false), vec![UiAct::FocusPage]);
    assert_eq!(s.on_key(&ctrl(vk::KEY_9), false), vec![UiAct::FocusAddress]);
    assert_eq!(s.on_key(&ctrl(vk::PRIOR), false), vec![UiAct::FocusPage]);
    assert!(s.on_key(&ctrl(vk::TAB), false).is_empty());
    assert_eq!(s.ctrl_released(), vec![UiAct::FocusAddress]);
    // A jump to the tab already in front changes nothing.
    assert!(s.on_key(&ctrl(vk::KEY_9), false).is_empty());
    // A pop-up's tab: the address field lets the keys go now, the page takes them once its view exists.
    s.pick("t1");
    let acts = s.on_event(WebEvent::NewTab {
        tab: "t1".into(),
        url: "http://127.0.0.1:1/popup".into(),
        behind: false,
        link: false,
        ask: None,
    });
    assert_eq!(acts, vec![UiAct::FocusPage]);
    let tab = s.active().unwrap().to_string();
    let ready = seen.lock().unwrap().drain(..).collect::<Vec<_>>();
    let acts: Vec<UiAct> = ready.into_iter().flat_map(|e| s.on_event(e)).collect();
    assert_eq!(acts, vec![UiAct::FocusPage]);
    // Only once: a second Ready (a view made again) does not take the keys.
    assert!(s.on_event(WebEvent::Ready { tab }).is_empty());
}

#[test]
fn the_first_page_takes_the_keys_once_its_view_exists() {
    let (mut s, _, seen) = shell();
    s.open("http://127.0.0.1:1/a", rect(800));
    let acts: Vec<UiAct> = seen
        .lock()
        .unwrap()
        .drain(..)
        .collect::<Vec<_>>()
        .into_iter()
        .flat_map(|e| s.on_event(e))
        .collect();
    assert_eq!(acts, vec![UiAct::FocusPage]);
    // A blank start page gives the address field the keys.
    let (mut s, _, seen) = shell();
    s.open(START_PAGE, rect(800));
    let acts: Vec<UiAct> = seen
        .lock()
        .unwrap()
        .drain(..)
        .collect::<Vec<_>>()
        .into_iter()
        .flat_map(|e| s.on_event(e))
        .collect();
    assert_eq!(acts, vec![UiAct::FocusAddress]);
}

#[test]
fn a_still_that_never_comes_is_given_up_on() {
    let (mut s, fake, _) = three();
    fake.state.borrow_mut().still_silent = true;
    let now = Instant::now();
    cover(&mut s, now);
    assert!(!s.tick(now));
    assert!(visible(&fake, "t3"));
    assert!(s.tick(now + Duration::from_millis(CAPTURE_TIMEOUT_MS)));
    assert_eq!(s.phase(), Phase::Still);
    assert!(!visible(&fake, "t3"));
    assert!(s.still().0.is_none());
    uncover(&mut s);
    assert!(visible(&fake, "t3"));
}

/// PR 23, Max's 4K screen: a still that takes longer than the old 250 ms time-out is late, not lost. The page
/// stays shown until it comes (never the bare page area), then hides behind it as usual.
#[test]
fn a_late_still_keeps_the_page_shown_until_it_comes() {
    let (mut s, fake, seen) = three();
    fake.state.borrow_mut().still = Some(vec![9, 9]);
    s.hold_stills(400);
    let now = Instant::now();
    cover(&mut s, now);
    drain(&mut s, &seen);
    assert!(matches!(s.phase(), Phase::Capturing(_)), "held back");
    s.tick(now + Duration::from_millis(CAPTURE_LATE_MS + 50));
    assert!(
        matches!(s.phase(), Phase::Capturing(_)),
        "late, still waited for"
    );
    assert!(
        visible(&fake, "t3"),
        "the page stays shown while it is late"
    );
    assert!(s.hide_log().is_empty());
    // It comes: decoded under the shown view, then the view hides behind it.
    assert!(s.tick(now + Duration::from_millis(1000)));
    let t = s.covering().expect("the late still is taken");
    assert!(s.hide_behind_still(t, true));
    assert!(!visible(&fake, "t3"));
    let hides: Vec<&str> = s.hide_log().iter().map(|h| h.1).collect();
    assert_eq!(hides, vec!["covered"]);
    assert_eq!(s.still_times().len(), 1);
    assert!(s.still_times()[0].1.is_some());
    uncover(&mut s);
    assert!(visible(&fake, "t3"));
    const {
        assert!(
            CAPTURE_TIMEOUT_MS >= 1000 && CAPTURE_LATE_MS < CAPTURE_TIMEOUT_MS,
            "a slow still is waited for"
        )
    };
}
