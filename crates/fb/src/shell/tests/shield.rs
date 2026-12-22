//! Tests of `shell/shield.rs`.

use super::*;

#[test]
fn a_page_gets_its_kept_count_back_once() {
    let mut p = PageState {
        blocked: 2,
        blocked_kept: Some(5),
        ..PageState::default()
    };
    p.restore_blocked();
    assert_eq!((p.blocked, p.blocked_kept), (7, None));
    p.restore_blocked();
    assert_eq!((p.blocked, p.blocked_kept), (7, None));
    let mut full = PageState {
        blocked: u32::MAX,
        blocked_kept: Some(1),
        ..PageState::default()
    };
    full.restore_blocked();
    assert_eq!(full.blocked, u32::MAX);
}

/// Audit 2026-12-13, 19: with blocking off everywhere every request still waited for the app.
#[test]
fn the_engine_has_no_request_filter_while_blocking_is_off_everywhere() {
    let (mut s, fake, seen) = blocking();
    s.open("https://shop.example/", rect(800));
    drain(&mut s, &seen);
    assert!(fake.state.borrow().requests.is_some());
    s.shield_switch(true);
    assert!(fake.state.borrow().requests.is_none());
    s.shield_switch(true);
    assert!(fake.state.borrow().requests.is_some());
}

#[test]
fn the_engine_asks_the_shells_blocker_and_each_tab_counts_its_blocked_requests() {
    let (mut s, fake, seen) = blocking();
    s.open("https://shop.example/", rect(800));
    drain(&mut s, &seen);
    let filter = fake.state.borrow().requests.clone().unwrap();
    let scripts = fake.state.borrow().page_scripts.clone().unwrap();
    let ask = |url: &str| {
        filter(&fb_web::WebRequest {
            url,
            page: "https://shop.example/",
            kind: fb_web::ResourceKind::Script,
            method: "get",
        })
    };
    assert!(ask("https://ads.example/a.js"));
    assert!(!ask("https://shop.example/app.js"));
    assert!(
        scripts
            .script("https://shop.example/")
            .unwrap()
            .contains(".ad{")
    );
    for _ in 0..2 {
        s.on_event(WebEvent::Blocked { tab: "t1".into() });
    }
    // A closed tab's word is dropped.
    s.on_event(WebEvent::Blocked { tab: "t9".into() });
    s.on_event(WebEvent::Url {
        tab: "t1".into(),
        url: "https://shop.example/".into(),
    });
    let v = s.view().shield;
    assert_eq!(
        (v.count, v.site.as_str(), v.site_on, v.on),
        (2, "shop.example", true, true)
    );
    // A new navigation starts the page's count again.
    s.on_event(WebEvent::Loading {
        tab: "t1".into(),
        url: "https://shop.example/next".into(),
        nav: 2,
    });
    assert_eq!(s.view().shield.count, 0);
    // It became a download: the document in front stays, and so does its count (with one blocked since).
    s.on_event(WebEvent::Blocked { tab: "t1".into() });
    s.on_event(WebEvent::Download {
        tab: "t1".into(),
        id: 1,
        file: "a.zip".into(),
        host: "shop.example".into(),
        url: "https://shop.example/a.zip".into(),
    });
    s.on_event(WebEvent::Loaded {
        tab: "t1".into(),
        url: "https://shop.example/".into(),
        ok: false,
        status: "0".into(),
        nav: 2,
    });
    assert_eq!(s.view().shield.count, 3);
    // A navigation that commits a new document: its own count only.
    s.on_event(WebEvent::Loading {
        tab: "t1".into(),
        url: "https://shop.example/next".into(),
        nav: 3,
    });
    s.on_event(WebEvent::Url {
        tab: "t1".into(),
        url: "https://shop.example/next".into(),
    });
    s.on_event(WebEvent::Blocked { tab: "t1".into() });
    s.on_event(WebEvent::Loaded {
        tab: "t1".into(),
        url: "https://shop.example/next".into(),
        ok: true,
        status: "0".into(),
        nav: 3,
    });
    assert_eq!(s.view().shield.count, 1);
    // A reload (no new address, so no `Url`): its count starts again.
    s.on_event(WebEvent::Loading {
        tab: "t1".into(),
        url: "https://shop.example/next".into(),
        nav: 4,
    });
    s.on_event(WebEvent::Loaded {
        tab: "t1".into(),
        url: "https://shop.example/next".into(),
        ok: true,
        status: "0".into(),
        nav: 4,
    });
    assert_eq!(s.view().shield.count, 0);
    // A navigation inside the same document (a `#fragment`): the document keeps its count.
    s.on_event(WebEvent::Blocked { tab: "t1".into() });
    s.on_event(WebEvent::Loading {
        tab: "t1".into(),
        url: "https://shop.example/next#part".into(),
        nav: 5,
    });
    s.on_event(WebEvent::SameDocument {
        tab: "t1".into(),
        url: "https://shop.example/next#part".into(),
    });
    s.on_event(WebEvent::Loaded {
        tab: "t1".into(),
        url: "https://shop.example/next#part".into(),
        ok: true,
        status: "0".into(),
        nav: 5,
    });
    assert_eq!(s.view().shield.count, 1);
}

#[test]
fn the_shield_section_is_about_the_site_and_a_switch_reloads_its_tab() {
    let (mut s, fake, seen) = blocking();
    s.open("https://shop.example/", rect(800));
    drain(&mut s, &seen);
    s.on_event(WebEvent::Url {
        tab: "t1".into(),
        url: "https://shop.example/".into(),
    });
    // The shield button: the settings tab at its Ad blocking section, about the site it was pressed on.
    assert_eq!(s.toggle_shield(), vec![UiAct::FocusShield]);
    let v = s.view().shield;
    assert!(v.open && v.site == "shop.example" && v.site_on);
    let tab = s.app_tab(AppPage::Settings).unwrap().to_string();
    assert_eq!(s.active(), Some(tab.as_str()));
    // No still of the page for the overlays (only the switcher's small picture of the tab left): the page tab is
    // in front, and the page's view is only hidden.
    assert!(
        !fake
            .calls()
            .iter()
            .any(|c| matches!(c, Call::Capture(_, token) if !crate::thumbs::Thumbs::owns(*token)))
    );
    // The downloads tab, then the shield's again: its own tab each.
    s.toggle_downloads();
    assert!(!s.view().shield.open && s.view().downloads_open);
    s.toggle_shield();
    assert!(s.view().shield.open && !s.view().downloads_open);
    assert_eq!(s.active(), Some(tab.as_str()));
    let before = fake.calls().len();
    assert_eq!(s.shield_switch(false), vec![UiAct::FocusShield]);
    let v = s.view().shield;
    assert!(
        v.open && !v.site_on && v.on,
        "the section stays and shows the switch"
    );
    assert!(fake.calls()[before..].contains(&Call::Go("t1".into(), Nav::Reload)));
    let ops = s.take_adblock_ops();
    assert!(matches!(&ops[..], [AdblockOp::Save(sw)] if sw.is_off("shop.example")));
    // Everywhere off, then the lists asked again.
    s.shield_switch(true);
    assert!(!s.view().shield.on);
    s.shield_refresh();
    assert_eq!(s.take_adblock_ops().last(), Some(&AdblockOp::Refresh));
    // Its close (Escape on it) closes the tab: the front goes back to the tab it came from (the downloads
    // tab), whose close brings the page back.
    assert_eq!(s.close_shield(), vec![UiAct::FocusDownloads]);
    assert!(!s.view().shield.open);
    assert_eq!(s.close_downloads(), vec![UiAct::FocusPage]);
    assert_eq!(s.active(), Some("t1"));
    s.reveal();
    assert!(visible(&fake, "t1"));
}

#[test]
fn the_slint_badge_opens_slints_site_in_a_new_tab_and_closes_the_shield() {
    let (mut s, _fake, seen) = shell();
    s.open("http://127.0.0.1:1/page", rect(800));
    drain(&mut s, &seen);
    s.toggle_shield();
    assert!(s.shield().is_open());
    assert_eq!(s.open_slint_site(), vec![UiAct::FocusPage]);
    assert!(!s.shield().is_open(), "the shield page is behind");
    assert_eq!(s.tabs().len(), 3);
    assert_eq!(s.active(), Some(order(&s)[2].as_str()));
    assert_eq!(s.page().url, "https://slint.dev/");
}
