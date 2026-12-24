//! Tests of `shell/hold.rs`: a closed page stays on the screen until the next one says it has painted.

use super::*;

/// The numbers of the paint questions asked of `tab`, oldest first.
fn asked(fake: &FakeWeb, tab: &str) -> Vec<u64> {
    fake.calls()
        .into_iter()
        .filter_map(|c| match c {
            Call::Cdp(t, id, m, p)
                if t == tab && m == "Runtime.evaluate" && p.contains("requestAnimationFrame") =>
            {
                Some(id)
            }
            _ => None,
        })
        .collect()
}

fn answer(s: &mut Shell, tab: &str, id: u64) {
    s.on_event(WebEvent::Cdp {
        tab: tab.into(),
        id,
        result: Ok("{}".into()),
    });
}

/// The front tab of three was closed: the shell, its engine, the closed tab and the next one.
fn closed_front() -> (Shell, FakeWeb, String, String) {
    let (mut s, fake, seen) = three();
    drain(&mut s, &seen);
    loaded_all(&mut s);
    let gone = s.active().unwrap().to_string();
    s.close_tab(&gone);
    let next = s.active().unwrap().to_string();
    (s, fake, gone, next)
}

fn up(fake: &FakeWeb, tab: &str) -> bool {
    fake.view(&Slot::page(tab)).is_some_and(|v| v.visible)
}

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

#[test]
fn a_closed_page_stays_until_the_next_one_has_painted_unseen_and_again_in_its_place() {
    let (mut s, fake, gone, next) = closed_front();
    let t = Instant::now();
    // However long the fixed times are over: no answer, no change.
    s.tick(t + ms(hold::PAINT_MS * 5));
    assert!(s.is_held(&next));
    assert!(up(&fake, &gone));
    let first = asked(&fake, &next);
    assert_eq!(first.len(), 1);
    answer(&mut s, &next, first[0]);
    let placed = t + ms(hold::PAINT_MS * 5 + 1);
    s.tick(placed);
    assert!(!s.is_held(&next), "in its place");
    s.tick(placed + ms(hold::SWAP_MS * 5));
    assert!(up(&fake, &gone), "not painted at its new place yet");
    // The first answer does not count twice.
    answer(&mut s, &next, first[0]);
    s.tick(placed + ms(hold::SWAP_MS * 5 + 1));
    assert!(up(&fake, &gone));
    let both = asked(&fake, &next);
    assert_eq!(both.len(), 2);
    answer(&mut s, &next, both[1]);
    s.tick(placed + ms(hold::SWAP_MS * 5 + 2));
    assert!(!up(&fake, &gone));
    assert!(up(&fake, &next));
}

#[test]
fn a_page_that_never_answers_holds_the_closed_one_no_longer_than_the_limit() {
    let (mut s, fake, gone, next) = closed_front();
    let t = Instant::now() + ms(hold::CLOSE_MS + 1);
    s.tick(t);
    assert!(!s.is_held(&next));
    s.tick(t + ms(hold::CLOSE_MS + 1));
    assert!(!up(&fake, &gone));
    assert!(up(&fake, &next));
}

#[test]
fn a_page_that_answers_at_once_still_waits_the_shortest_time() {
    let (mut s, fake, _gone, next) = closed_front();
    let id = asked(&fake, &next)[0];
    answer(&mut s, &next, id);
    s.tick(Instant::now());
    assert!(s.is_held(&next));
}

/// Issue 134: a page that says "ready" after a close was put in its place with nothing painted.
#[test]
fn a_page_that_says_ready_after_a_close_still_has_to_paint() {
    let (mut s, fake, gone, next) = closed_front();
    s.ntp_ready(&next);
    s.tick(Instant::now() + ms(hold::PAINT_MS * 5));
    assert!(s.is_held(&next), "nothing painted yet");
    assert!(up(&fake, &gone));
    answer(&mut s, &next, asked(&fake, &next)[0]);
    s.tick(Instant::now() + ms(hold::PAINT_MS * 5));
    assert!(!s.is_held(&next));
}

/// Issue 134: a new tab closed before it was ever seen brought the next hidden page up at once, with nothing painted,
/// and hid the page on the screen.
#[test]
fn a_new_tab_closed_unseen_leaves_the_screen_as_it_is_until_the_next_page_has_painted() {
    let (mut s, fake, seen) = web_ntp_shell();
    drain(&mut s, &seen);
    loaded_all(&mut s);
    let old = s.active().unwrap().to_string();
    let first = on_ntp_page(&mut s, &seen, &fake);
    let second = on_ntp_page(&mut s, &seen, &fake);
    assert!(s.is_held(&second) && up(&fake, &old));
    // The page of the first is ready, but was never on the screen.
    s.ntp_ready(&first);
    s.close_tab(&second);
    assert_eq!(s.active(), Some(first.as_str()));
    assert!(s.is_held(&first));
    let t = Instant::now() + ms(hold::PAINT_MS + 10);
    s.tick(t);
    assert!(s.is_held(&first) && up(&fake, &old), "nothing painted yet");
    answer(&mut s, &first, *asked(&fake, &first).last().unwrap());
    s.tick(t + ms(1));
    assert!(!s.is_held(&first) && up(&fake, &old), "in its place");
    answer(&mut s, &first, *asked(&fake, &first).last().unwrap());
    s.tick(t + ms(hold::SWAP_MS + 2));
    assert!(up(&fake, &first) && !up(&fake, &old));
}

/// The engine has no view of `tab` yet, or its page went elsewhere: the question numbered `id` fails.
fn refuse(s: &mut Shell, tab: &str, id: u64) {
    s.on_event(WebEvent::Cdp {
        tab: tab.into(),
        id,
        result: Err("no web view".into()),
    });
}

/// The front one of two restored tabs, `t1`, was closed: `t2` slept, and its view is only being made now.
fn closed_onto_a_sleeping_tab() -> (Shell, FakeWeb) {
    let (mut s, fake, seen) = shell();
    s.restore(
        &saved(&["http://127.0.0.1:1/a", "http://127.0.0.1:1/b"], 0),
        None,
        rect(800),
    );
    drain(&mut s, &seen);
    assert!(s.is_asleep("t2"));
    s.close_tab("t1");
    assert_eq!(s.active(), Some("t2"));
    (s, fake)
}

/// The closed page went at once, and the window was empty until the next one was made and loaded.
#[test]
fn a_page_closed_onto_a_sleeping_tab_stays_until_that_one_has_painted() {
    let (mut s, fake) = closed_onto_a_sleeping_tab();
    let t = Instant::now();
    assert!(up(&fake, "t1") && s.is_held("t2"));
    let first = asked(&fake, "t2");
    assert_eq!(first.len(), 1);
    // The view is not there yet: no paint, and it is asked again at the next look.
    refuse(&mut s, "t2", first[0]);
    s.tick(t + ms(hold::PAINT_MS + 10));
    assert!(up(&fake, "t1") && s.is_held("t2"), "nothing painted yet");
    let again = asked(&fake, "t2");
    assert_eq!(again.len(), 2);
    answer(&mut s, "t2", again[1]);
    let placed = t + ms(hold::PAINT_MS + 20);
    s.tick(placed);
    assert!(up(&fake, "t1") && !s.is_held("t2"), "in its place");
    answer(&mut s, "t2", *asked(&fake, "t2").last().unwrap());
    s.tick(placed + ms(hold::SWAP_MS + 1));
    assert!(!up(&fake, "t1") && up(&fake, "t2"));
    left(&mut s);
    assert_eq!(fake.controllers(), 1);
}

/// It loads from the network: the closed page does not stay for as long as for a page that was there.
#[test]
fn a_woken_page_that_never_paints_holds_the_closed_one_for_a_shorter_time() {
    let (mut s, fake) = closed_onto_a_sleeping_tab();
    let t = Instant::now();
    s.tick(t + ms(hold::CLOSE_MS / 5));
    assert!(up(&fake, "t1") && s.is_held("t2"));
    let late = t + ms(hold::CLOSE_MS / 2);
    s.tick(late);
    assert!(!s.is_held("t2"));
    s.tick(late + ms(hold::SWAP_MS + 1));
    assert!(!up(&fake, "t1") && up(&fake, "t2"));
}

/// A tab opened or woken a moment ago has no view to ask: its failed answer counted as painted.
#[test]
fn a_next_page_whose_view_is_still_being_made_has_not_painted() {
    for failed in [false, true] {
        let (mut s, fake, seen) = three();
        drain(&mut s, &seen);
        loaded_all(&mut s);
        let p = s.pages.get_mut("t2").unwrap();
        p.ready = false;
        p.failed = failed.then(|| "gone".to_string());
        s.close_tab("t3");
        assert_eq!(s.active(), Some("t2"));
        let t = Instant::now();
        for after in [hold::PAINT_MS + 10, hold::PAINT_MS + hold::SWAP_MS + 20] {
            refuse(&mut s, "t2", *asked(&fake, "t2").last().unwrap());
            s.tick(t + ms(after));
        }
        // A page that failed never will: it is not waited for.
        assert_eq!(up(&fake, "t3"), !failed, "failed: {failed}");
        assert_eq!(s.is_held("t2"), !failed, "failed: {failed}");
    }
}
