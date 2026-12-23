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
