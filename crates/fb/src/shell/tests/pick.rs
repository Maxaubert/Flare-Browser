//! Tests of `shell/pick.rs`.

use super::*;

const ESC: Key = Key {
    vk: vk::ESCAPE,
    ctrl: false,
    shift: false,
    alt: false,
};

fn picking() -> (Shell, FakeWeb, Seen) {
    let (mut s, fake, seen) = three();
    fake.state.borrow_mut().still = Some(vec![9, 9]);
    assert!(!s.begin_pick(), "only from the open bar");
    s.open_quick();
    drain(&mut s, &seen);
    assert_eq!(s.phase(), Phase::Live);
    assert!(s.can_pick() && s.begin_pick());
    assert_eq!(s.quick(), Omni::Closed);
    drain(&mut s, &seen);
    (s, fake, seen)
}

#[test]
fn a_pick_holds_the_page_still_and_escape_or_the_bar_s_key_goes_back_to_the_bar() {
    for back in [ESC, ctrl(vk::SPACE)] {
        let (mut s, fake, seen) = picking();
        assert!(s.picking() && !s.pick_lost());
        assert_eq!(s.phase(), Phase::Still);
        assert!(s.view().show_still && !visible(&fake, "t3"));
        assert!(s.overlay_names().contains(&"element pick"));
        // Held keys, and keys that are no chord, do nothing.
        assert!(s.on_key(&back, true).is_empty() && s.picking());
        let a = Key::new(u32::from(b'A') as _, false, false, false);
        assert!(s.on_key(&a, false).is_empty() && s.picking());
        assert_eq!(s.on_key(&back, false), [UiAct::FocusQuick]);
        assert!(!s.picking() && s.quick() == Omni::Open);
        assert!(s.take_pick_back(), "the bar keeps its text");
        assert!(!s.take_pick_back(), "once");
        drain(&mut s, &seen);
        assert_eq!(s.phase(), Phase::Live);
        assert!(visible(&fake, "t3"));
        // A fresh open is not one that comes back.
        s.close_quick(false);
        s.open_quick();
        assert!(!s.take_pick_back());
    }
}

#[test]
fn another_tab_or_another_key_ends_the_pick_with_the_bar_closed() {
    let (mut s, fake, seen) = picking();
    s.pick("t1");
    drain(&mut s, &seen);
    assert!(!s.picking() && s.quick() == Omni::Closed);
    assert_eq!(s.phase(), Phase::Live);
    assert!(visible(&fake, "t1"));

    let (mut s, _fake, seen) = picking();
    s.on_key(&ctrl(vk::L), false);
    drain(&mut s, &seen);
    assert!(!s.picking() && s.quick() == Omni::Closed);
    assert_eq!(s.omni(), Omni::Open);
}

#[test]
fn a_page_that_moves_on_or_has_no_picture_ends_the_pick() {
    let (mut s, fake, seen) = three();
    fake.state.borrow_mut().still = None;
    s.open_quick();
    assert!(s.begin_pick());
    drain(&mut s, &seen);
    assert!(
        s.pick_blank() && !s.pick_lost(),
        "nothing to stand still behind"
    );

    let (mut s, _fake, _seen) = picking();
    let doc = s.attach_doc();
    assert_eq!(doc.as_ref().map(|d| d.0.as_str()), Some("t3"));
    s.on_event(WebEvent::Url {
        tab: "t3".into(),
        url: "http://127.0.0.1:1/d".into(),
    });
    assert!(s.pick_lost());
    assert_ne!(s.doc_of("t3"), doc.map(|d| d.1));
}

#[test]
fn the_browser_s_own_pages_and_a_link_popup_have_nothing_to_pick() {
    let (mut s, _fake, seen) = three();
    assert!(s.can_pick());
    s.on_key(&ctrl(vk::H), false);
    drain(&mut s, &seen);
    assert!(!s.can_pick() && s.attach_doc().is_none());
    s.open_quick();
    assert!(!s.begin_pick() && s.quick() == Omni::Open);
}

#[test]
fn the_page_is_live_while_it_scrolls_and_stands_still_again_after() {
    let (mut s, fake, seen) = picking();
    assert!(s.pick_scrolling().is_none());
    s.pick_scroll(Instant::now());
    drain(&mut s, &seen);
    assert!(s.picking() && s.pick_scrolling().is_some());
    assert_eq!(s.phase(), Phase::Live);
    assert!(visible(&fake, "t3") && !s.pick_lost() && !s.pick_blank());
    s.pick_settle();
    drain(&mut s, &seen);
    assert!(s.picking() && s.phase() == Phase::Still);
    assert!(!visible(&fake, "t3"));
    // A second settle, or a scroll with no pick, is nothing.
    s.pick_settle();
    s.drop_pick();
    s.pick_scroll(Instant::now());
    drain(&mut s, &seen);
    assert!(!s.picking() && s.phase() == Phase::Live);
    assert_eq!(s.quick(), Omni::Closed, "dropped: the bar stays closed");
    assert!(!s.take_pick_back());
}

#[test]
fn the_page_s_answers_come_by_their_number() {
    let (mut s, _fake, seen) = three();
    let a = s.pick_cdp("t3", "Page.getFrameTree", "{}");
    let b = s.pick_cdp("t3", "Runtime.evaluate", "{}");
    assert!(a != b && (PICK_IDS..HELPER_IDS).contains(&a));
    drain(&mut s, &seen);
    for id in [a, b] {
        s.on_event(WebEvent::Cdp {
            tab: "t3".into(),
            id,
            result: Ok(id.to_string()),
        });
    }
    assert_eq!(s.take_pick(b), Some(Ok(b.to_string())));
    assert!(s.take_pick(b).is_none(), "once");
    // Answers nobody takes do not pile up.
    for id in 0..100 {
        s.pick_answer(PICK_IDS + 1000 + id, Ok(String::new()));
    }
    assert!(s.pick_done.len() <= 16);
}
