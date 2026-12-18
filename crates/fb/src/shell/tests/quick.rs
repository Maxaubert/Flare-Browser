//! Tests of `shell/quick.rs`.

use super::*;

// ---- the quick message bar (docs/quick-message.md) ----

#[test]
fn ctrl_space_opens_the_quick_bar_over_the_still_and_its_fade_ends_live() {
    let (mut s, fake, seen) = three();
    // A background set to Blur or Both: the bar needs the page's still.
    s.set_quick_still(true);
    assert_eq!(s.on_key(&ctrl(vk::SPACE), false), [UiAct::FocusQuick]);
    assert!(s.view().quick && !s.view().omni);
    assert_eq!(s.quick(), Omni::Open);
    assert!(matches!(s.phase(), Phase::Capturing(_)));
    drain(&mut s, &seen);
    assert_eq!(s.phase(), Phase::Still);
    assert!(s.view().show_still && !visible(&fake, "t3"));
    // A held Ctrl+Space does not act again; pressed again, it closes the bar (the key toggles it).
    assert!(s.on_key(&ctrl(vk::SPACE), true).is_empty());
    assert_eq!(s.on_key(&ctrl(vk::SPACE), false), [UiAct::CloseQuick]);
    assert_eq!(s.quick(), Omni::Open);
    // Escape: it fades out over the still, the page still hidden, then the page is live and takes the keys.
    assert!(s.close_quick(true).is_empty());
    assert_eq!(s.quick(), Omni::Closing);
    assert!(!s.view().quick);
    assert_eq!(s.phase(), Phase::Still);
    assert_eq!(s.finish_quick(), [UiAct::FocusPage]);
    assert_eq!((s.quick(), s.phase()), (Omni::Closed, Phase::Live));
    assert!(visible(&fake, "t3") && !s.view().show_still);
    assert!(s.finish_quick().is_empty());
    // No fade (Windows' animations off): the page comes back at once. Closed already: nothing.
    s.open_quick();
    drain(&mut s, &seen);
    assert_eq!(s.close_quick(false), [UiAct::FocusPage]);
    assert_eq!((s.quick(), s.phase()), (Omni::Closed, Phase::Live));
    assert!(s.close_quick(true).is_empty());
}

#[test]
fn with_no_blur_the_quick_bar_opens_over_the_live_page_and_its_key_closes_it() {
    let (mut s, fake, seen) = three();
    // Off or Dim (the default): no still is asked for, the page's view stays shown.
    assert_eq!(s.on_key(&ctrl(vk::SPACE), false), [UiAct::FocusQuick]);
    drain(&mut s, &seen);
    assert_eq!((s.quick(), s.phase()), (Omni::Open, Phase::Live));
    assert!(visible(&fake, "t3") && !s.view().show_still);
    assert!(!s.overlay_names().contains(&"quick message bar"));
    // Its key again: the glue closes it with its motion, and the page was never hidden.
    assert_eq!(s.on_key(&ctrl(vk::SPACE), false), [UiAct::CloseQuick]);
    assert!(s.close_quick(true).is_empty());
    assert_eq!((s.quick(), s.phase()), (Omni::Closing, Phase::Live));
    // Pressed while it goes: it opens again.
    assert_eq!(s.on_key(&ctrl(vk::SPACE), false), [UiAct::FocusQuick]);
    assert_eq!(s.quick(), Omni::Open);
    // Blur picked while it is open: the still is asked for now.
    s.set_quick_still(true);
    assert!(matches!(s.phase(), Phase::Capturing(_)));
    drain(&mut s, &seen);
    assert_eq!(s.phase(), Phase::Still);
    s.set_quick_still(false);
    drain(&mut s, &seen);
    assert_eq!(s.phase(), Phase::Live);
    assert!(visible(&fake, "t3"));
    assert_eq!(s.close_quick(false), [UiAct::FocusPage]);
}

#[test]
fn enter_in_the_quick_bar_sends_its_text_and_pinches_over_the_still() {
    let (mut s, fake, seen) = three();
    s.set_quick_still(true);
    s.open_quick();
    drain(&mut s, &seen);
    // Blanks only: nothing is sent and the bar stays.
    assert!(s.submit_quick("  \n ", true).is_empty());
    assert_eq!(s.quick(), Omni::Open);
    // A text: it goes, trimmed, and the bar pinches out over the still.
    assert_eq!(
        s.submit_quick("  find this cheaper\nplease ", true),
        [UiAct::QuickSend("find this cheaper\nplease".into())]
    );
    assert_eq!((s.quick(), s.phase()), (Omni::Closing, Phase::Still));
    assert!(!visible(&fake, "t3"));
    // Closing already: a second Enter sends nothing.
    assert!(s.submit_quick("again", true).is_empty());
    assert_eq!(s.finish_quick(), [UiAct::FocusPage]);
    assert_eq!(s.phase(), Phase::Live);
    // Without the motion the page is back at once, after the send.
    s.open_quick();
    drain(&mut s, &seen);
    assert_eq!(
        s.submit_quick("hi", false),
        [UiAct::QuickSend("hi".into()), UiAct::FocusPage]
    );
    assert_eq!((s.quick(), s.phase()), (Omni::Closed, Phase::Live));
    // A long text is cut.
    s.open_quick();
    let long = "x".repeat(QUICK_TEXT_MAX + 50);
    match s.submit_quick(&long, false).first() {
        Some(UiAct::QuickSend(t)) => assert_eq!(t.chars().count(), QUICK_TEXT_MAX),
        other => panic!("no send: {other:?}"),
    }
}

#[test]
fn the_quick_bar_and_the_centered_bar_never_show_together() {
    let (mut s, _fake, seen) = three();
    s.set_quick_still(true);
    s.open_quick();
    drain(&mut s, &seen);
    // Ctrl+L from the quick bar: it closes at once and the centered bar opens.
    assert_eq!(s.on_key(&ctrl(vk::L), false), [UiAct::FocusOmni]);
    assert_eq!((s.quick(), s.omni()), (Omni::Closed, Omni::Open));
    // Ctrl+Space from the centered bar: the same the other way.
    assert_eq!(s.on_key(&ctrl(vk::SPACE), false), [UiAct::FocusQuick]);
    assert_eq!((s.quick(), s.omni()), (Omni::Open, Omni::Closed));
    drain(&mut s, &seen);
    assert_eq!(s.phase(), Phase::Still);
    // Another chord closes the quick bar at once; the chord's own result shows.
    assert_eq!(s.on_key(&ctrl(vk::T), false), [UiAct::FocusAddress]);
    assert_eq!(s.quick(), Omni::Closed);
}

#[test]
fn the_quick_bar_reopens_while_it_fades_and_goes_with_its_tab() {
    let (mut s, _fake, seen) = three();
    s.set_quick_still(true);
    s.open_quick();
    drain(&mut s, &seen);
    s.close_quick(true);
    // Opened again in its fade: open, and the fade's end does nothing.
    assert_eq!(s.open_quick(), [UiAct::FocusQuick]);
    assert!(s.finish_quick().is_empty());
    assert_eq!((s.quick(), s.phase()), (Omni::Open, Phase::Still));
    assert!(s.overlay_names().contains(&"quick message bar"));
    // Another tab in front: the bar belonged to the page before.
    s.pick("t1");
    drain(&mut s, &seen);
    assert_eq!((s.quick(), s.phase()), (Omni::Closed, Phase::Live));
    // No tab: nothing opens.
    let (mut empty, _f, _seen) = shell();
    assert!(empty.open_quick().is_empty());
    assert_eq!(empty.quick(), Omni::Closed);
}

#[test]
fn closing_the_quick_bar_never_opens_the_address_field() {
    // A blank tab with no web new tab page, and one with it (Ctrl+T): Ctrl+Space twice, at once and faded.
    for web_ntp in [false, true] {
        let (mut s, _fake, _seen) = if web_ntp { web_ntp_shell() } else { shell() };
        s.new_blank_tab();
        assert_eq!(s.on_key(&ctrl(vk::SPACE), false), [UiAct::FocusQuick]);
        assert_eq!(s.on_key(&ctrl(vk::SPACE), false), [UiAct::CloseQuick]);
        assert_eq!(s.close_quick(false), [UiAct::FocusPage], "{web_ntp}");
        assert!(!s.lib.suggesting());
        s.open_quick();
        assert!(s.close_quick(true).is_empty());
        assert_eq!(s.finish_quick(), [UiAct::FocusPage], "{web_ntp}");
    }
}
