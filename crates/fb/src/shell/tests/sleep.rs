//! Tests of `shell/sleep.rs`.

use super::*;

#[test]
fn an_agent_moves_neither_the_view_nor_the_keys() {
    let (mut s, fake, seen) = shell();
    s.restore(
        &saved(&["http://127.0.0.1:1/a", "http://127.0.0.1:1/b"], 0),
        None,
        rect(800),
    );
    drain(&mut s, &seen);
    assert!(s.is_asleep("t2"));
    assert!(s.wake_behind("t2") && !s.is_asleep("t2"));
    s.work_tab("t2", true);
    assert!(s.sleep_guard("t2").is_some(), "it stays awake");
    let new = s.agent_new_tab("http://127.0.0.1:1/c", Some("t2"));
    assert_eq!(s.tabs().ids(), ["t1", "t2", new.as_str()]);
    s.agent_go("t2", Nav::Back);
    assert_eq!(
        s.agent_navigate("t2", "http://127.0.0.1:1/d").as_deref(),
        Some("t2")
    );
    // A link its click opens in a new tab: behind too, and the agent is told.
    let who = crate::agent_work::Who::Term(1);
    s.agent_input("t2", who, Some(false));
    // Another one's input, there or elsewhere, takes nothing from it.
    s.agent_input("t1", crate::agent_work::Who::Term(2), None);
    s.agent_input("t2", crate::agent_work::Who::Term(2), None);
    let link = |tab: &str| WebEvent::NewTab {
        tab: tab.into(),
        url: "http://127.0.0.1:1/e".into(),
        behind: false,
        link: true,
        ask: None,
    };
    s.on_event(link("t2"));
    let opened = s.take_agent_opened();
    assert!(matches!(opened.as_slice(), [(w, from, _)] if *w == who && from == "t2"));
    // One click brings one tab. A second one is still no reason to come in front, and nobody follows it; nor does
    // anyone follow a tab from a click that was not theirs.
    s.on_event(link("t2"));
    assert!(s.take_agent_opened().is_empty());
    assert_eq!(s.active(), Some("t1"));
    let events: Vec<WebEvent> = seen.lock().unwrap().drain(..).collect();
    let acts: Vec<UiAct> = events.into_iter().flat_map(|e| s.on_event(e)).collect();
    assert!(acts.is_empty(), "{acts:?}");
    assert!(fake.calls().contains(&Call::Working("t2".into(), true)));
    // The person's own click still opens in front.
    s.on_event(link("t1"));
    assert_ne!(s.active(), Some("t1"));
}

/// Audit 2026-12-13, 1: the only view closed before the next tab woke, and the engine lets the browser go
/// with its last view.
#[test]
fn closing_the_only_awake_tab_wakes_the_next_one_before_its_view_goes() {
    let (mut s, fake, seen) = shell();
    s.restore(
        &saved(&["http://127.0.0.1:1/a", "http://127.0.0.1:1/b"], 0),
        None,
        rect(800),
    );
    drain(&mut s, &seen);
    answers(&fake);
    assert!(s.is_asleep("t2"));
    s.close_tab("t1");
    // The closed view goes once the next one is painted.
    for ms in [200, 500] {
        drain(&mut s, &seen);
        s.tick(Instant::now() + Duration::from_millis(ms));
    }
    left(&mut s);
    let calls = fake.calls();
    let open = calls
        .iter()
        .position(|c| matches!(c, Call::Open { tab, .. } if tab == "t2"))
        .expect("t2 wakes");
    let close = calls
        .iter()
        .position(|c| *c == Call::Close("t1".into()))
        .expect("t1's view closes");
    assert!(open < close, "{calls:?}");
    assert_eq!(fake.controllers(), 1);
    assert!(visible(&fake, "t2"));
}

#[test]
fn closing_a_sleeping_tab_closes_no_view() {
    let (mut s, fake, _) = shell();
    s.restore(
        &saved(&["http://127.0.0.1:1/a", "http://127.0.0.1:1/b"], 1),
        None,
        rect(800),
    );
    s.close_tab("t1");
    assert!(!fake.calls().contains(&Call::Close("t1".into())));
    assert!(!s.is_asleep("t1"));
    assert_eq!(s.closed().len(), 1);
    assert_eq!(s.closed()[0].tab.title, "Title 0");
    // The menu's Reload on a sleeping tab behind loads it, still behind.
    let (mut s, fake, _) = shell();
    s.restore(
        &saved(&["http://127.0.0.1:1/a", "http://127.0.0.1:1/b"], 1),
        None,
        rect(800),
    );
    s.open_menu("t1", Instant::now());
    s.menu_pick(MenuItem::Reload);
    assert!(!s.is_asleep("t1"));
    assert_eq!(fake.controllers(), 2);
    assert!(!visible(&fake, "t1"));
    assert_eq!(s.active(), Some("t2"));
}

#[test]
fn a_tab_behind_suspends_then_closes_and_comes_back_at_its_scroll() {
    let (mut s, fake, seen) = sleepy();
    let t0 = Instant::now();
    s.tick(t0);
    s.tick(t0 + 4 * SEC);
    assert!(reads(&fake, "t1").is_empty());
    // Level 1: the scroll is read first, then the engine is asked to suspend.
    s.tick(t0 + 5 * SEC);
    assert_eq!(reads(&fake, "t1").len(), 1);
    assert_eq!(reads(&fake, "t2").len(), 1);
    assert!(reads(&fake, "t3").is_empty(), "the front tab never sleeps");
    // The e2e's answers never hold the shell's own.
    answer(&mut s, &fake, &seen, "t1", "[0,1234]");
    answer(&mut s, &fake, &seen, "t2", "[0,0]");
    assert!(s.scripts().is_empty());
    assert_eq!(count(&fake, &Call::Suspend("t1".into())), 1);
    assert_eq!(s.sleep_level("t1"), Level::Suspended);
    assert_eq!(s.view().rows[0].sleep, 1);
    assert!(fake.probe("t1").unwrap().suspended);
    // Asked once only.
    s.tick(t0 + 10 * SEC);
    assert_eq!(reads(&fake, "t1").len(), 1);
    // Level 2: the suspended page is not woken to be read again (its position was read before level 1); its
    // view closes at once.
    s.tick(t0 + 30 * SEC);
    assert_eq!(reads(&fake, "t1").len(), 1);
    assert!(!fake.calls().contains(&Call::Resume("t1".into())));
    assert!(fake.calls().contains(&Call::Close("t1".into())));
    assert_eq!(s.sleep_level("t1"), Level::Discarded);
    assert_eq!(s.view().rows[0].sleep, 2);
    assert_eq!(fake.controllers(), 1);
    assert_eq!(s.page_of("t1").unwrap().url, "http://127.0.0.1:1/a");
    // Nothing more while it has no view.
    s.tick(t0 + 100 * SEC);
    assert_eq!(reads(&fake, "t1").len(), 1);
    // A click loads the same address; the first good load puts the scroll back.
    s.pick("t1");
    assert_eq!(
        fake.view(&Slot::page("t1")).unwrap().url,
        "http://127.0.0.1:1/a"
    );
    assert_eq!(s.sleep_level("t1"), Level::Awake);
    drain(&mut s, &seen);
    s.on_event(loaded_in("t1", "http://127.0.0.1:1/a"));
    let back = fake.calls().into_iter().any(|c| {
            matches!(c, Call::Script(t, id, js) if t == "t1" && id >= OWN_SCRIPTS && js == "window.scrollTo(0, 1234)")
        });
    assert!(back, "the scroll position is put back");
    // A tab at the top gets no scroll script; its load is not a visit (it was one before).
    s.pick("t2");
    drain(&mut s, &seen);
    s.on_event(loaded_in("t2", "http://127.0.0.1:1/b"));
    assert!(!fake.calls().into_iter().any(|c| {
        matches!(c, Call::Script(t, _, js) if t == "t2" && js.starts_with("window.scrollTo"))
    }));
}

#[test]
fn a_hung_scroll_read_goes_on_without_it() {
    let (mut s, fake, _seen) = sleepy();
    let t0 = Instant::now();
    s.tick(t0);
    s.tick(t0 + 30 * SEC);
    assert_eq!(reads(&fake, "t1").len(), 1);
    s.tick(t0 + 31 * SEC);
    assert!(!fake.calls().contains(&Call::Close("t1".into())));
    s.tick(t0 + 32 * SEC);
    assert!(fake.calls().contains(&Call::Close("t1".into())));
    // Its reads were not asked again meanwhile.
    assert_eq!(reads(&fake, "t1").len(), 1);
}

/// A silent call behind another tab was frozen after 5 minutes and closed after 30 (measured 2026-12-29).
#[test]
fn a_tab_in_a_call_never_sleeps() {
    let (s, fake, seen) = shell();
    let mut s = s.with_sleep(SleepConfig {
        on: true,
        suspend_after: 5 * SEC,
        discard_after: 30 * SEC,
        pinned_awake: true,
    });
    s.set_capture_source(Box::new(OpenNow));
    s.on_store(
        PERMISSIONS_TOKEN,
        fb_store::Answer::Permissions(vec![fb_store::PermissionRow {
            origin: ORIGIN.into(),
            kind: "camera".into(),
            allow: true,
        }]),
    );
    s.open("http://127.0.0.1:1/a", rect(800));
    for u in ["b", "c"] {
        s.new_tab(&format!("http://127.0.0.1:1/{u}"), Place::End, true);
    }
    for t in ["t1", "t2", "t3"] {
        s.on_event(loaded_in(t, "http://127.0.0.1:1/x"));
    }
    drain(&mut s, &seen);
    // t1 shares the screen, t2 may use the camera, and Windows says that the camera is open.
    s.on_event(WebEvent::Shares { tab: "t1".into() });
    ask(&mut s, "t2", 1, fb_web::PermissionKind::Camera);
    let t0 = Instant::now();
    for t in [0, 5, 30, 3600] {
        s.tick(t0 + t * SEC);
    }
    for t in ["t1", "t2"] {
        assert_eq!(s.sleep_guard(t), Some(fb_tabs::sleep::Guard::Call), "{t}");
        assert!(reads(&fake, t).is_empty(), "{t} must stay awake");
    }
    // The page goes to another site: the sharing is over and the tab may sleep.
    s.on_event(WebEvent::Url {
        tab: "t1".into(),
        url: "http://127.0.0.1:2/".into(),
    });
    assert_ne!(s.sleep_guard("t1"), Some(fb_tabs::sleep::Guard::Call));
}

#[test]
fn audio_downloads_keep_awake_and_pinned_tabs_never_sleep() {
    let dir = tempfile::tempdir().unwrap();
    let (s, fake, seen) = shell_with(Some(dir.path().to_path_buf()));
    let mut s = s.with_sleep(SleepConfig {
        on: true,
        suspend_after: 5 * SEC,
        discard_after: 30 * SEC,
        pinned_awake: true,
    });
    s.open("http://127.0.0.1:1/a", rect(800));
    for u in ["b", "c", "d", "e"] {
        s.new_tab(&format!("http://127.0.0.1:1/{u}"), Place::End, true);
    }
    for t in ["t1", "t2", "t3", "t4", "t5"] {
        s.on_event(loaded_in(t, "http://127.0.0.1:1/x"));
    }
    drain(&mut s, &seen);
    // t1 plays sound, t2 downloads, t3 is kept awake, t4 is pinned; t5 is in front.
    s.on_event(WebEvent::Audio {
        tab: "t1".into(),
        playing: true,
    });
    s.on_event(WebEvent::Download {
        tab: "t2".into(),
        id: 7,
        file: "big.bin".into(),
        host: "127.0.0.1".into(),
        url: "http://127.0.0.1:1/big.bin".into(),
    });
    s.toggle_keep_awake("t3");
    s.toggle_pin("t4");
    assert_eq!(s.sleep_guard("t1"), Some(fb_tabs::sleep::Guard::Audio));
    assert_eq!(s.sleep_guard("t2"), Some(fb_tabs::sleep::Guard::Download));
    assert_eq!(s.sleep_guard("t3"), Some(fb_tabs::sleep::Guard::KeepAwake));
    assert_eq!(s.sleep_guard("t4"), Some(fb_tabs::sleep::Guard::Pinned));
    assert_eq!(s.sleep_guard("t5"), Some(fb_tabs::sleep::Guard::Front));
    let t0 = Instant::now();
    for t in [0, 5, 30, 3600] {
        s.tick(t0 + t * SEC);
    }
    for t in ["t1", "t2", "t3", "t4", "t5"] {
        assert!(reads(&fake, t).is_empty(), "{t} must stay awake");
    }
    // "Sleep now" on the downloading tab does nothing either.
    s.sleep_now("t2", t0);
    assert!(reads(&fake, "t2").is_empty());
    // The sound stops and the download ends: their clocks start from then.
    s.on_event(WebEvent::Audio {
        tab: "t1".into(),
        playing: false,
    });
    s.on_event(WebEvent::DownloadProgress {
        id: 7,
        received: 1,
        total: Some(1),
        state: fb_web::DownloadState::Done,
    });
    s.tick(t0 + 3601 * SEC);
    assert!(reads(&fake, "t1").is_empty() && reads(&fake, "t2").is_empty());
    s.tick(t0 + 3606 * SEC);
    assert_eq!(reads(&fake, "t1").len(), 1);
    assert_eq!(reads(&fake, "t2").len(), 1);
    // Let go of "keep awake": it may sleep again.
    s.toggle_keep_awake("t3");
    s.tick(t0 + 3607 * SEC);
    s.tick(t0 + 3612 * SEC);
    assert_eq!(reads(&fake, "t3").len(), 1);
}

#[test]
fn a_pinned_tab_sleeps_when_the_setting_says_so() {
    let (s, fake, _seen) = sleepy();
    let mut s = s.with_sleep(SleepConfig {
        on: true,
        suspend_after: 5 * SEC,
        discard_after: 30 * SEC,
        pinned_awake: false,
    });
    s.toggle_pin("t1");
    let t0 = Instant::now();
    s.tick(t0);
    s.tick(t0 + 5 * SEC);
    assert_eq!(reads(&fake, "t1").len(), 1);
}

#[test]
fn the_menu_puts_a_tab_behind_to_sleep_now_and_keeps_one_awake() {
    let (mut s, fake, seen) = sleepy();
    let now = Instant::now();
    // The front tab stays.
    s.sleep_now("t3", now);
    assert!(reads(&fake, "t3").is_empty());
    // A kept-awake tab behind still sleeps when the person asks.
    s.toggle_keep_awake("t1");
    s.open_menu("t1", now);
    s.menu_pick(MenuItem::Sleep);
    answer(&mut s, &fake, &seen, "t1", "[0,40]");
    assert_eq!(s.sleep_level("t1"), Level::Discarded);
    assert!(s.kept_awake("t1"));
    // The menu's rows 4 and 5.
    assert_eq!(MenuItem::of_index(4), Some(MenuItem::Sleep));
    assert_eq!(MenuItem::of_index(5), Some(MenuItem::KeepAwake));
    // Keep awake on a suspended tab wakes it.
    let t0 = Instant::now();
    s.tick(t0);
    s.tick(t0 + 5 * SEC);
    answer(&mut s, &fake, &seen, "t2", "[0,0]");
    assert_eq!(s.sleep_level("t2"), Level::Suspended);
    s.open_menu("t2", t0);
    s.menu_pick(MenuItem::KeepAwake);
    assert!(fake.calls().contains(&Call::Resume("t2".into())));
    assert_eq!(s.sleep_level("t2"), Level::Awake);
    assert!(s.view().rows[1].keep_awake);
    // Kept awake is saved, and comes back with a restore and a reopen.
    let saved = s.session();
    assert!(saved.tabs[0].awake && saved.tabs[1].awake && !saved.tabs[2].awake);
    let (mut r, _, _) = shell();
    r.restore(&saved, None, rect(800));
    assert!(r.kept_awake("t1") && r.kept_awake("t2") && !r.kept_awake("t3"));
    s.close_tab("t2");
    assert!(s.closed().last().unwrap().tab.awake);
    s.reopen_closed();
    let back = s.active().unwrap().to_string();
    assert!(s.kept_awake(&back));
}

#[test]
fn fronting_or_reloading_a_suspended_tab_wakes_it() {
    let (mut s, fake, seen) = sleepy();
    let t0 = Instant::now();
    s.tick(t0);
    s.tick(t0 + 5 * SEC);
    answer(&mut s, &fake, &seen, "t1", "[0,0]");
    answer(&mut s, &fake, &seen, "t2", "[0,0]");
    assert_eq!(s.sleep_level("t1"), Level::Suspended);
    s.pick("t1");
    assert!(fake.calls().contains(&Call::Resume("t1".into())));
    assert_eq!(s.sleep_level("t1"), Level::Awake);
    // A reload of a tab behind (the menu's) wakes it: its page loads again.
    s.on_event(WebEvent::Loading {
        tab: "t2".into(),
        url: "http://127.0.0.1:1/t2".into(),
        nav: 11,
    });
    assert_eq!(s.sleep_level("t2"), Level::Awake);
    // An answer for a tab that is now in front does not suspend it.
    s.tick(t0 + 100 * SEC);
    s.on_event(WebEvent::Suspended {
        tab: "t1".into(),
        ok: true,
    });
    assert_eq!(s.sleep_level("t1"), Level::Awake);
}

#[test]
fn a_position_read_for_level_1_never_lands_on_another_page() {
    // Suspended, fronted (no reload), then sent elsewhere: no scroll.
    let (mut s, fake, seen, _) = suspended_pair();
    s.pick("t1");
    drain(&mut s, &seen);
    s.on_event(WebEvent::Url {
        tab: "t1".into(),
        url: "http://127.0.0.1:1/other".into(),
    });
    s.on_event(loaded_in("t1", "http://127.0.0.1:1/other"));
    s.on_event(loaded_in("t1", "http://127.0.0.1:1/a"));
    assert_eq!(scrolls(&fake, "t1"), 0);
    // At level 2, woken, then sent elsewhere before its first load ends: the other page is not scrolled, and
    // the position is gone after that load.
    let (mut s, fake, seen, t0) = suspended_pair();
    s.tick(t0 + 30 * SEC);
    assert_eq!(s.sleep_level("t1"), Level::Discarded);
    s.pick("t1");
    drain(&mut s, &seen);
    s.on_event(loaded_in("t1", "http://127.0.0.1:1/elsewhere"));
    s.on_event(loaded_in("t1", "http://127.0.0.1:1/a"));
    assert_eq!(scrolls(&fake, "t1"), 0);
}

#[test]
fn a_tab_awake_since_its_last_read_goes_to_level_2_at_the_new_position() {
    // Woken from level 1, scrolled to the top, behind again: the level-2 read says [0,0] and the old 1234 is
    // not put back.
    let (mut s, fake, seen, t0) = suspended_pair();
    s.pick("t1");
    s.pick("t3");
    drain(&mut s, &seen);
    let t1 = t0 + 100 * SEC;
    s.tick(t1);
    s.tick(t1 + 30 * SEC);
    answer(&mut s, &fake, &seen, "t1", "[0,0]");
    assert_eq!(s.sleep_level("t1"), Level::Discarded);
    s.pick("t1");
    drain(&mut s, &seen);
    s.on_event(loaded_in("t1", "http://127.0.0.1:1/a"));
    assert_eq!(scrolls(&fake, "t1"), 0);
}

#[test]
fn an_open_overlay_leaves_the_front_page_at_the_normal_memory_target() {
    let (mut s, fake, seen) = three();
    let now = Instant::now();
    assert!(!fake.probe("t3").unwrap().memory_low);
    assert!(fake.probe("t1").unwrap().memory_low && fake.probe("t2").unwrap().memory_low);
    cover(&mut s, now);
    drain(&mut s, &seen);
    assert!(!visible(&fake, "t3"), "the overlay hides the page");
    assert!(!fake.probe("t3").unwrap().memory_low);
    uncover(&mut s);
    // A new front tab gets the normal target and the old one goes Low.
    s.pick("t1");
    drain(&mut s, &seen);
    assert!(!fake.probe("t1").unwrap().memory_low);
    assert!(fake.probe("t3").unwrap().memory_low);
}

#[test]
fn pinning_a_suspended_tab_wakes_it() {
    let (mut s, fake, _seen, _) = suspended_pair();
    s.toggle_pin("t1");
    assert!(fake.calls().contains(&Call::Resume("t1".into())));
    assert_eq!(s.sleep_level("t1"), Level::Awake);
    assert!(!fake.probe("t1").unwrap().suspended);
    assert_eq!(s.sleep_guard("t1"), Some(fb_tabs::sleep::Guard::Pinned));
}

#[test]
fn a_gone_page_leaves_no_sound_or_level_behind() {
    let (mut s, _fake, seen, _) = suspended_pair();
    s.on_event(WebEvent::Audio {
        tab: "t2".into(),
        playing: true,
    });
    for t in ["t1", "t2"] {
        s.on_event(WebEvent::Gone {
            tab: t.into(),
            why: "the renderer ended".into(),
        });
    }
    assert_eq!(s.sleep_level("t1"), Level::Awake);
    assert!(!s.playing("t2"));
    // A dead page behind is not busy for ever: it may go to level 2, which frees its view.
    assert_eq!(s.sleep_guard("t2"), None);
    // A reload makes a new view that starts silent.
    s.on_event(WebEvent::Audio {
        tab: "t2".into(),
        playing: true,
    });
    s.pick("t2");
    s.go(Nav::Reload);
    drain(&mut s, &seen);
    assert!(!s.playing("t2"));
}

#[test]
fn a_guard_during_the_read_lets_level_1_be_asked_again() {
    let (mut s, fake, seen) = sleepy();
    let t0 = Instant::now();
    s.tick(t0);
    s.tick(t0 + 5 * SEC);
    s.on_event(WebEvent::Audio {
        tab: "t1".into(),
        playing: true,
    });
    answer(&mut s, &fake, &seen, "t1", "[0,10]");
    assert_eq!(count(&fake, &Call::Suspend("t1".into())), 0);
    s.tick(t0 + 6 * SEC);
    s.on_event(WebEvent::Audio {
        tab: "t1".into(),
        playing: false,
    });
    s.tick(t0 + 7 * SEC);
    s.tick(t0 + 12 * SEC);
    answer(&mut s, &fake, &seen, "t1", "[0,10]");
    assert_eq!(count(&fake, &Call::Suspend("t1".into())), 1);
    assert_eq!(s.sleep_level("t1"), Level::Suspended);
}

#[test]
fn a_page_that_begins_to_load_during_the_read_keeps_its_navigation() {
    let (mut s, fake, seen) = sleepy();
    let t0 = Instant::now();
    s.tick(t0);
    s.tick(t0 + 30 * SEC);
    s.on_event(WebEvent::Loading {
        tab: "t1".into(),
        url: "http://127.0.0.1:1/next".into(),
        nav: 12,
    });
    answer(&mut s, &fake, &seen, "t1", "[0,10]");
    assert!(!fake.calls().contains(&Call::Close("t1".into())));
    assert_eq!(s.sleep_level("t1"), Level::Awake);
}

#[test]
fn sleep_now_during_a_level_1_read_closes_the_view() {
    let (mut s, fake, seen) = sleepy();
    let t0 = Instant::now();
    s.tick(t0);
    s.tick(t0 + 5 * SEC);
    assert_eq!(reads(&fake, "t1").len(), 1);
    s.sleep_now("t1", t0 + 5 * SEC);
    answer(&mut s, &fake, &seen, "t1", "[0,10]");
    assert_eq!(s.sleep_level("t1"), Level::Discarded);
    // Sleep now on a suspended tab closes it without waking it to read.
    answer(&mut s, &fake, &seen, "t2", "[0,0]");
    assert_eq!(s.sleep_level("t2"), Level::Suspended);
    s.sleep_now("t2", t0 + 6 * SEC);
    assert_eq!(s.sleep_level("t2"), Level::Discarded);
    assert_eq!(reads(&fake, "t2").len(), 1);
}

#[test]
fn the_menu_offers_sleep_now_only_where_it_acts() {
    let dir = tempfile::tempdir().unwrap();
    let (mut s, _fake, seen) = shell_with(Some(dir.path().to_path_buf()));
    s.open("http://127.0.0.1:1/a", rect(800));
    s.new_tab("http://127.0.0.1:1/b", Place::End, true);
    s.new_tab("http://127.0.0.1:1/c", Place::End, true);
    drain(&mut s, &seen);
    // Still loading: nothing to put to sleep yet.
    assert!(!s.view().rows[0].can_sleep);
    for t in ["t1", "t2", "t3"] {
        s.on_event(loaded_in(t, "http://127.0.0.1:1/x"));
    }
    s.on_event(WebEvent::Download {
        tab: "t2".into(),
        id: 7,
        file: "big.bin".into(),
        host: "127.0.0.1".into(),
        url: "http://127.0.0.1:1/big.bin".into(),
    });
    let rows = s.view().rows;
    assert!(rows[0].can_sleep);
    assert!(!rows[1].can_sleep, "a download under way");
    assert!(!rows[2].can_sleep, "the front tab");
}

#[test]
fn a_page_woken_by_a_call_or_an_old_answer_is_awake() {
    let (mut s, fake, seen, _) = suspended_pair();
    // A call into the page (a script, a find) woke it: the engine says so.
    s.on_event(WebEvent::Resumed { tab: "t1".into() });
    assert_eq!(s.sleep_level("t1"), Level::Awake);
    // An answer that comes after the tab was fronted and left again does not mark it.
    s.pick("t2");
    s.pick("t3");
    drain(&mut s, &seen);
    s.on_event(WebEvent::Suspended {
        tab: "t2".into(),
        ok: true,
    });
    assert_eq!(s.sleep_level("t2"), Level::Awake);
    assert!(!fake.probe("t2").unwrap().suspended);
}

#[test]
fn closing_a_sleeping_tab_forgets_it_and_off_means_never() {
    let (mut s, fake, seen) = sleepy();
    let t0 = Instant::now();
    s.tick(t0);
    s.tick(t0 + 5 * SEC);
    answer(&mut s, &fake, &seen, "t1", "[0,0]");
    s.close_tab("t1");
    assert_eq!(s.sleep_level("t1"), Level::Awake);
    let (s2, fake2, _) = sleepy();
    let mut s2 = s2.with_sleep(SleepConfig {
        on: false,
        ..SleepConfig::default()
    });
    s2.tick(t0);
    s2.tick(t0 + 7200 * SEC);
    assert!(reads(&fake2, "t1").is_empty());
}

#[test]
fn a_scroll_answer_is_two_numbers_not_both_zero() {
    assert_eq!(scroll_of("[0,1234]"), Some((0.0, 1234.0)));
    assert_eq!(scroll_of("[12.5,3]"), Some((12.5, 3.0)));
    assert_eq!(scroll_of("[0,0]"), None);
    assert_eq!(scroll_of("null"), None);
    assert_eq!(scroll_of("[\"a\",1]"), None);
    assert_eq!(scroll_of("not json"), None);
}
