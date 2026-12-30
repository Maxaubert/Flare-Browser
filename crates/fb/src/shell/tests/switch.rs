//! Tests of `shell/switch.rs`.

use super::*;

#[test]
fn a_switch_between_two_loaded_live_tabs_is_noted_once_for_the_slide() {
    let (mut s, _fake, seen) = three();
    loaded_all(&mut s);
    assert!(s.take_switch().is_none());
    s.pick("t2");
    drain(&mut s, &seen);
    assert_eq!(s.take_switch(), Some(("t3".to_string(), "t2".to_string())));
    // Taken once.
    assert!(s.take_switch().is_none());
    // Picking the tab already in front is no switch.
    s.pick("t2");
    assert!(s.take_switch().is_none());
}

#[test]
fn a_switch_is_noted_into_a_tab_still_loading_but_not_into_a_failed_one() {
    let (mut s, _fake, seen) = three();
    loaded_all(&mut s);
    // A tab still loading its page moves too (it used to be instant: most pages in use are loading).
    s.pages.get_mut("t2").expect("page").loading = true;
    s.pick("t2");
    drain(&mut s, &seen);
    assert!(s.take_switch().is_some());
    // A page that failed shows its error at once.
    s.pages.get_mut("t1").expect("page").failed = Some("gone".into());
    s.pick("t1");
    drain(&mut s, &seen);
    assert!(s.take_switch().is_none());
}

/// Past the moment the old view stays under the new one.
fn later() -> Instant {
    Instant::now() + Duration::from_millis(super::super::hold::SWAP_MS + 50)
}

#[test]
fn a_new_tab_waits_unseen_until_its_page_is_ready_and_never_slides() {
    let (mut s, fake, seen) = web_ntp_shell();
    answers(&fake);
    loaded_all(&mut s);
    let front = s.active().unwrap().to_string();
    let area = fake.probe(&front).unwrap().bounds;
    let blank = on_ntp_page(&mut s, &seen, &fake);
    // Ctrl+T: the old page stays on show, the new view is shown below the window, nothing moves.
    assert!(s.take_switch().is_none());
    assert!(fake.probe(&front).unwrap().visible);
    let waiting = fake.probe(&blank).unwrap();
    assert!(waiting.visible && waiting.bounds.y >= area.y + area.h);
    // Neither a tick nor its load ends that.
    s.tick(Instant::now());
    drain(&mut s, &seen);
    assert!(fake.probe(&front).unwrap().visible);
    s.ntp_ready(&blank);
    // It takes its place over the old one, which hides a moment later.
    assert_eq!(fake.probe(&blank).unwrap().bounds, area);
    assert!(fake.probe(&front).unwrap().visible);
    drain(&mut s, &seen);
    s.tick(later());
    assert!(!fake.probe(&front).unwrap().visible);
    // Between tabs that are there, the switch still slides.
    s.pick(&front);
    drain(&mut s, &seen);
    assert_eq!(s.take_switch(), Some((blank.clone(), front.clone())));
    s.pick(&blank);
    drain(&mut s, &seen);
    assert_eq!(s.take_switch(), Some((front, blank)));
}

#[test]
fn tabs_opened_faster_than_they_load_keep_the_same_old_page_up() {
    let (mut s, fake, seen) = web_ntp_shell();
    answers(&fake);
    loaded_all(&mut s);
    let front = s.active().unwrap().to_string();
    let first = on_ntp_page(&mut s, &seen, &fake);
    let second = on_ntp_page(&mut s, &seen, &fake);
    assert!(fake.probe(&front).unwrap().visible);
    assert!(!fake.probe(&first).unwrap().visible);
    assert!(fake.probe(&second).unwrap().visible);
    // Closing the one that waits leaves the other waiting one in front: the old page stays.
    s.close_tab(&second);
    drain(&mut s, &seen);
    assert!(s.take_switch().is_none());
    assert!(fake.probe(&front).unwrap().visible);
    assert!(fake.probe(&first).unwrap().visible);
    s.ntp_ready(&first);
    drain(&mut s, &seen);
    // Ready and painted, it takes its place; the old one hides after it.
    s.tick(later());
    drain(&mut s, &seen);
    s.tick(later() + Duration::from_secs(1));
    assert!(!fake.probe(&front).unwrap().visible);
}

#[test]
fn a_page_that_never_says_ready_is_shown_anyway_and_a_close_of_the_old_one_shows_it() {
    let (mut s, fake, seen) = web_ntp_shell();
    answers(&fake);
    loaded_all(&mut s);
    let front = s.active().unwrap().to_string();
    let area = fake.probe(&front).unwrap().bounds;
    let blank = on_ntp_page(&mut s, &seen, &fake);
    s.tick(Instant::now() + Duration::from_millis(super::super::hold::HOLD_MS + 100));
    assert_eq!(fake.probe(&blank).unwrap().bounds, area);
    drain(&mut s, &seen);
    s.tick(Instant::now() + Duration::from_millis(super::super::hold::HOLD_MS + 500));
    assert!(!fake.probe(&front).unwrap().visible);
    s.pick(&front);
    drain(&mut s, &seen);
    let next = on_ntp_page(&mut s, &seen, &fake);
    // The old view is on the screen: closed, it stays there until the new page is in place.
    s.close_tab(&front);
    drain(&mut s, &seen);
    assert!(fake.probe(&front).unwrap().visible);
    s.ntp_ready(&next);
    drain(&mut s, &seen);
    s.tick(later());
    drain(&mut s, &seen);
    s.tick(later() + Duration::from_secs(1));
    left(&mut s);
    assert!(fake.probe(&front).is_none());
    assert_eq!(fake.probe(&next).unwrap().bounds, area);
    assert!(fake.probe(&next).unwrap().visible);
}

#[test]
fn a_closed_front_tab_stays_on_screen_until_the_next_one_is_painted() {
    let (mut s, fake, seen) = three();
    answers(&fake);
    loaded_all(&mut s);
    let area = fake.probe("t3").unwrap().bounds;
    s.close_tab("t3");
    drain(&mut s, &seen);
    let front = s.active().unwrap().to_string();
    assert!(fake.probe("t3").unwrap().visible);
    let next = fake.probe(&front).unwrap();
    assert!(next.visible && next.bounds != area);
    s.tick(Instant::now() + Duration::from_millis(super::super::hold::PAINT_MS + 10));
    assert_eq!(fake.probe(&front).unwrap().bounds, area);
    assert!(fake.probe("t3").is_some());
    drain(&mut s, &seen);
    s.tick(later() + Duration::from_millis(super::super::hold::PAINT_MS));
    // It hides first and is closed later: closed while it showed, the window was black for a frame (issue 134).
    assert!(!fake.probe("t3").unwrap().visible);
    s.tick(Instant::now() + Duration::from_millis(super::super::hold::LEAVE_MS - 100));
    assert!(fake.probe("t3").is_some());
    s.tick(Instant::now() + Duration::from_millis(super::super::hold::LEAVE_MS));
    assert!(fake.probe("t3").is_none());
    assert!(s.take_switch().is_none());
}

#[test]
fn a_closed_page_is_muted_and_waits_no_longer_than_its_limit() {
    let (mut s, fake, seen) = web_ntp_shell();
    answers(&fake);
    loaded_all(&mut s);
    let front = s.active().unwrap().to_string();
    let next = on_ntp_page(&mut s, &seen, &fake);
    s.ntp_ready(&next);
    drain(&mut s, &seen);
    s.tick(later());
    s.pick(&front);
    drain(&mut s, &seen);
    let blank = on_ntp_page(&mut s, &seen, &fake);
    // The page on the screen closes while the next one never says it is ready.
    s.close_tab(&front);
    drain(&mut s, &seen);
    assert!(fake.probe(&front).is_some());
    assert!(fake.calls().contains(&Call::Muted(front.clone(), true)));
    let cap = Duration::from_millis(super::super::hold::CLOSE_MS + 100);
    s.tick(Instant::now() + cap);
    drain(&mut s, &seen);
    s.tick(Instant::now() + cap + Duration::from_millis(super::super::hold::SWAP_MS + 50));
    left(&mut s);
    assert!(fake.probe(&front).is_none());
    assert!(fake.probe(&blank).unwrap().visible);
}

#[test]
fn typing_right_after_a_new_tab_takes_no_still_of_the_unpainted_page() {
    let (mut s, fake, seen) = web_ntp_shell();
    loaded_all(&mut s);
    let front = s.active().unwrap().to_string();
    let area = fake.probe(&front).unwrap().bounds;
    let blank = on_ntp_page(&mut s, &seen, &fake);
    let asked = s.last_still_ask();
    // An address typed at once, and the records' rows for it.
    s.take_store_ops();
    s.address_typed("gre");
    let token = s
        .take_store_ops()
        .into_iter()
        .rev()
        .find_map(|o| match o {
            crate::library::StoreOp::Read { token, .. } => Some(token),
            crate::library::StoreOp::Write(_) => None,
        })
        .expect("the rows are asked for");
    s.on_store(
        token,
        fb_store::Answer::Suggest(vec![fb_store::Suggestion {
            url: "http://127.0.0.1:1/green".into(),
            title: "Green".into(),
            visits: 3,
            bookmarked: false,
            score: 1.0,
        }]),
    );
    assert!(s.library().suggesting());
    // The list waits with the page: the old view stays, no picture is asked for.
    assert_eq!(s.last_still_ask(), asked);
    assert!(fake.probe(&front).unwrap().visible);
    assert!(fake.probe(&blank).unwrap().bounds != area);
    // The page is ready: it takes its place, and only then is its picture taken.
    s.ntp_ready(&blank);
    assert_eq!(fake.probe(&blank).unwrap().bounds, area);
    s.tick(Instant::now());
    assert_ne!(s.last_still_ask(), asked);
    assert!(!fake.probe(&front).unwrap().visible);
}

#[test]
fn a_new_ordinary_tab_is_still_instant() {
    let (mut s, _fake, seen) = three();
    loaded_all(&mut s);
    s.new_tab("http://127.0.0.1:1/z", Place::End, true);
    drain(&mut s, &seen);
    assert!(s.take_switch().is_none());
}

#[test]
fn a_switch_into_a_sleeping_tab_is_noted_too() {
    let (mut s, _fake, seen) = three();
    loaded_all(&mut s);
    // As a restored tab is: no view until first picked.
    s.asleep.insert("t1".to_string());
    s.pages.get_mut("t1").expect("page").ready = false;
    s.pick("t1");
    drain(&mut s, &seen);
    assert_eq!(s.take_switch(), Some(("t3".to_string(), "t1".to_string())));
}

#[test]
fn an_ordinary_switch_has_no_picture_of_the_page_left_so_the_stand_in_must_carry_it() {
    // Why Max never saw the slide: the picture of the tab left is made only while the tab is in front (every
    // few seconds) or as it is left (it arrives after the switch). Two tabs that were just opened and are
    // switched between at once have none: the old rule then made the switch instant.
    let (mut s, _fake, seen) = three();
    loaded_all(&mut s);
    s.pick("t2");
    drain(&mut s, &seen);
    assert_eq!(s.take_switch(), Some(("t3".to_string(), "t2".to_string())));
    assert!(
        s.slide_picture("t3", Instant::now()).is_none(),
        "no picture yet: the slide must not depend on one"
    );
}

/// The front page's answer to "do you show a video", as the engine gives it. False when it was not asked.
fn says_video(s: &mut Shell, fake: &FakeWeb, video: bool) -> bool {
    let ask = fake.calls().iter().rev().find_map(|c| match c {
        Call::Script(_, id, js) if js == super::super::switch::VIDEO_ON_SHOW => Some(*id),
        _ => None,
    });
    let result = Ok(video.to_string());
    ask.is_some_and(|id| {
        let open = s.video_asks.contains_key(&id);
        s.on_event(WebEvent::Script { id, result });
        open
    })
}

/// A tick, and the front page says that it shows no video.
fn tick_no_video(s: &mut Shell, fake: &FakeWeb, now: Instant) {
    s.tick(now);
    says_video(s, fake, false);
}

/// Issue 133: a picture of a page makes its video blink.
#[test]
fn a_page_with_a_video_on_show_is_pictured_only_when_it_is_left() {
    let (mut s, fake, seen) = three();
    loaded_all(&mut s);
    let n = |f: &FakeWeb| {
        let calls = f.calls();
        calls
            .iter()
            .filter(|c| matches!(c, Call::Capture(t, _) if t == "t3"))
            .count()
    };
    let t0 = Instant::now();
    let before = n(&fake);
    for k in 0..10 {
        s.tick(t0 + Duration::from_secs(3 * k));
        assert!(
            says_video(&mut s, &fake, true),
            "asked at every due time ({k})"
        );
        assert!(s.video_on_show("t3"));
    }
    assert_eq!(n(&fake), before, "a picture over a video");
    // The video goes: pictures again.
    s.tick(t0 + Duration::from_secs(33));
    assert!(says_video(&mut s, &fake, false));
    assert_eq!(n(&fake), before + 1);
    assert!(!s.video_on_show("t3"));
    // Left: its picture is taken, video or not. (The e2e cannot check this: the engine may give a blank one, which is
    // dropped.)
    s.tick(t0 + Duration::from_secs(60));
    assert!(says_video(&mut s, &fake, true));
    drain(&mut s, &seen);
    let front = n(&fake);
    s.pick("t2");
    assert_eq!(n(&fake), front + 1, "no picture when the page was left");
    drain(&mut s, &seen);
    // An answer that comes after the tab was left takes none.
    let left = n(&fake);
    s.pick("t3");
    drain(&mut s, &seen);
    s.tick(t0 + Duration::from_secs(90));
    s.pick("t2");
    let now = n(&fake);
    says_video(&mut s, &fake, false);
    assert_eq!(n(&fake), now, "a late answer pictured a tab left ({left})");
}

#[test]
fn a_hung_page_is_asked_for_a_video_again_only_after_a_while() {
    let (mut s, fake, _seen) = three();
    loaded_all(&mut s);
    let asks = |f: &FakeWeb| {
        f.calls()
            .iter()
            .filter(|c| matches!(c, Call::Script(_, _, js) if js == super::super::switch::VIDEO_ON_SHOW))
            .count()
    };
    let t0 = Instant::now();
    s.tick(t0);
    let first = asks(&fake);
    assert!(first > 0);
    s.tick(t0 + Duration::from_secs(5));
    assert_eq!(asks(&fake), first);
    s.tick(t0 + Duration::from_secs(11));
    assert_eq!(asks(&fake), first + 1);
}

#[test]
fn a_page_that_finished_loading_gets_its_picture_taken_soon_in_front_of_the_interval() {
    let (mut s, fake, _seen) = three();
    let front = s.active().expect("front").to_string();
    let t0 = Instant::now();
    // The first tick takes one (the interval had not started); the next, a second later, does not.
    tick_no_video(&mut s, &fake, t0);
    let n = |f: &FakeWeb| {
        f.calls()
            .iter()
            .filter(|c| matches!(c, Call::Capture(..)))
            .count()
    };
    let first = n(&fake);
    tick_no_video(&mut s, &fake, t0 + Duration::from_secs(1));
    assert_eq!(n(&fake), first);
    // A load that ends pokes it: a tick a settle later asks again (the first ask must be answered or it waits).
    assert!(first > 0, "the first tick took one");
    // Its answer comes (nothing in it), so a new ask may go.
    let token = fake
        .calls()
        .iter()
        .rev()
        .find_map(|c| match c {
            Call::Capture(t, token) if *t == front => Some(*token),
            _ => None,
        })
        .expect("a capture of the front tab");
    s.on_event(WebEvent::Still {
        tab: front.clone(),
        token,
        png: None,
    });
    let asked = n(&fake);
    s.on_event(loaded_in(&front, "https://example.com/"));
    tick_no_video(
        &mut s,
        &fake,
        t0 + Duration::from_secs(1) + crate::thumbs::SETTLE + Duration::from_millis(10),
    );
    assert!(
        n(&fake) > asked,
        "a load end took a picture inside the interval"
    );
}

/// Pick 9.15: a tab's picture is asked for when it is left, once per Ctrl walk (a tab only passed through has
/// not drawn), and the walk's list and place are there for the switcher to show.
#[test]
fn a_tab_is_pictured_when_left_and_the_walk_is_shown() {
    let (mut s, fake, seen) = three();
    let png = crate::png_image::encode_png(&crate::png_image::Rgba {
        width: 8,
        height: 4,
        pixels: (0..8 * 4 * 4).map(|i| (i * 7 % 251) as u8).collect(),
    })
    .unwrap();
    fake.state.borrow_mut().still = Some(png);
    let asks = |fake: &FakeWeb| -> Vec<(String, u64)> {
        fake.calls()
            .iter()
            .filter_map(|c| match c {
                Call::Capture(t, token) if crate::thumbs::Thumbs::owns(*token) => {
                    Some((t.clone(), *token))
                }
                _ => None,
            })
            .collect()
    };
    assert_eq!(s.walk_view(), None);
    // The first tick takes the front tab's picture (the refresh); the next one comes seconds later.
    tick_no_video(&mut s, &fake, Instant::now());
    drain(&mut s, &seen);
    // Opening the tabs left t1 and t2 (their pictures were asked for before the still was set).
    let base = asks(&fake).len();
    s.on_key(&ctrl(vk::TAB), false);
    assert_eq!(
        s.walk_view(),
        Some((order(&s).iter().rev().cloned().collect(), 1))
    );
    // The front tab stays while Ctrl is held: nothing is left, so nothing is asked for until the release.
    s.on_key(&ctrl(vk::TAB), true);
    assert_eq!(s.walk_view().unwrap().1, 2);
    assert_eq!(asks(&fake).len(), base);
    s.ctrl_released();
    assert_eq!(asks(&fake).len(), base + 1);
    assert_eq!(asks(&fake)[base].0, "t3");
    assert_eq!(s.walk_view(), None);
    drain(&mut s, &seen);
    let end = Instant::now() + Duration::from_secs(5);
    while s.thumb_of("t3").is_none() && Instant::now() < end {
        s.tick(Instant::now());
        std::thread::sleep(Duration::from_millis(5));
    }
    let (_, img) = s.thumb_of("t3").expect("t3 has a picture");
    assert_eq!((img.width, img.height), (8, 4));
    assert!(s.thumb_of("t2").is_none());
    // A click on another tab leaves t1 (in front after the walk) with a new ask; a closed tab's picture goes.
    s.pick("t3");
    assert_eq!(asks(&fake).len(), base + 2);
    s.close_tab("t3");
    s.tick(Instant::now());
    assert!(s.thumb_of("t3").is_none());
}
