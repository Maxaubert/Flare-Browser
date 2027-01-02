//! Tests of `shell/keys.rs`.

use super::*;

#[test]
fn the_keys_open_close_and_walk_the_tabs() {
    let (mut s, fake, _) = three();
    assert_eq!(s.on_key(&ctrl(vk::T), false), vec![UiAct::FocusAddress]);
    assert_eq!(order(&s), ["t1", "t2", "t3", "t4"]);
    assert_eq!(s.active(), Some("t4"));
    // A held Ctrl+T opens one tab only.
    s.on_key(&ctrl(vk::T), true);
    assert_eq!(s.tabs().len(), 4);
    // Ctrl+Tab goes to the tab used before, and on while Ctrl is held.
    s.on_key(&ctrl(vk::TAB), false);
    // The page stays while Ctrl is held (Max, 2026-12-30).
    assert_eq!(s.active(), Some("t4"));
    assert!(s.walking());
    s.on_key(&ctrl(vk::TAB), true);
    assert_eq!(s.active(), Some("t4"));
    assert_eq!(s.ctrl_released(), vec![UiAct::FocusPage]);
    assert_eq!(s.active(), Some("t2"));
    assert!(!s.walking());
    // Used now: t2, t4, t3, t1. A fresh Ctrl+Tab flips back to t4.
    s.on_key(&ctrl(vk::TAB), false);
    s.ctrl_released();
    assert_eq!(s.active(), Some("t4"));
    // Ctrl+1 and Ctrl+9.
    s.on_key(&ctrl(vk::KEY_1), false);
    assert_eq!(s.active(), Some("t1"));
    s.on_key(&ctrl(vk::KEY_9), false);
    assert_eq!(s.active(), Some("t4"));
    // Ctrl+PageUp goes left in order.
    s.on_key(&ctrl(vk::PRIOR), false);
    assert_eq!(s.active(), Some("t3"));
    // Ctrl+W closes the tab in front.
    s.on_key(&ctrl(vk::W), false);
    assert_eq!(order(&s), ["t1", "t2", "t4"]);
    // t4 is a blank tab: the new tab page shows, not its view.
    assert!(!visible(&fake, "t4"));
    assert!(s.view().newtab);
    // Ctrl+L opens the centered bar (PR 13).
    assert_eq!(s.on_key(&ctrl(vk::L), false), vec![UiAct::FocusOmni]);
    // A key that is no chord does nothing.
    assert!(
        s.on_key(&Key::new(vk::T, false, false, false), false)
            .is_empty()
    );
    assert!(Shell::takes_key(&ctrl(vk::T)));
    assert!(!Shell::takes_key(&Key::new(vk::T, false, false, false)));
}

#[test]
fn the_address_bar_and_the_history_keys_drive_the_front_tab() {
    let (mut s, fake, _) = three();
    assert!(s.submit_address("127.0.0.1:1/x"));
    assert!(
        fake.calls()
            .contains(&Call::Navigate("t3".into(), "http://127.0.0.1:1/x".into()))
    );
    assert_eq!(s.page().url, "http://127.0.0.1:1/x");
    assert!(s.submit_address("two words"));
    assert!(s.page().url.contains("search?q=two+words"));
    assert!(!s.submit_address("javascript:alert(1)"));
    assert!(!s.submit_address("file://server/x.html"));
    assert!(s.submit_address(r"C:\a b\x.html"));
    assert_eq!(s.page().url, "file:///C:/a%20b/x.html");
    // The AI tools keep out of it.
    assert!(s.shows_file("t3") && !s.shows_file("t2"));
    assert_eq!(s.told_page("t3"), ("", "a file of this PC"));
    s.on_event(WebEvent::Loading {
        tab: "t2".into(),
        url: "file:///C:/x.html".into(),
        nav: 9,
    });
    assert!(s.shows_file("t2"), "on its way to one");
    s.on_key(&Key::new(vk::LEFT, false, false, true), false);
    s.on_key(&Key::new(vk::RIGHT, false, false, true), false);
    s.on_key(&ctrl(vk::R), false);
    s.go(Nav::Stop);
    let gos: Vec<_> = fake
        .calls()
        .into_iter()
        .filter_map(|c| match c {
            Call::Go(t, n) => Some((t, n)),
            _ => None,
        })
        .collect();
    assert_eq!(
        gos,
        [
            ("t3".to_string(), Nav::Back),
            ("t3".to_string(), Nav::Forward),
            ("t3".to_string(), Nav::Reload),
            ("t3".to_string(), Nav::Stop),
        ]
    );
}

/// Max, 2026-12-30: "have the sidebar open with control and s".
#[test]
fn ctrl_s_opens_and_closes_the_sidebar() {
    let (mut s, _, _) = three();
    let was = s.sidebar();
    s.on_key(&ctrl(vk::S), false);
    let other = s.sidebar();
    assert_ne!(other, was);
    // Held, it does not flap; with the bars hidden it does nothing nobody sees.
    s.on_key(&ctrl(vk::S), true);
    assert_eq!(s.sidebar(), other);
    s.on_key(
        &fb_tabs::keymap::Key::new(vk::F11, false, false, false),
        false,
    );
    assert!(s.bars_hidden());
    s.on_key(&ctrl(vk::S), false);
    assert_eq!(s.sidebar(), other);
    assert!(s.bars_hidden());
}

/// A key pressed while the switcher is up acts on the tab it is at.
#[test]
fn ctrl_w_in_the_switcher_closes_the_tab_it_is_at() {
    let (mut s, _, _) = three();
    assert_eq!(s.active(), Some("t3"));
    s.on_key(&ctrl(vk::TAB), false);
    assert_eq!(s.active(), Some("t3"));
    s.on_key(&ctrl(vk::W), false);
    assert_eq!(order(&s), ["t1", "t3"]);
    assert!(!s.walking());
}
