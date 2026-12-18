//! Tests of `shell/ntp.rs`.

use super::*;

#[test]
fn a_blank_tab_shows_the_new_tab_page_and_its_view_comes_when_it_goes_to_an_address() {
    let (mut s, fake, seen) = shell();
    s.open("http://127.0.0.1:1/a", rect(800));
    drain(&mut s, &seen);
    s.new_blank_tab();
    drain(&mut s, &seen);
    let blank = s.active().unwrap().to_string();
    s.tick(Instant::now());
    assert!(s.view().newtab);
    assert!(!visible(&fake, &blank));
    // An overlay over it has no still to draw: the Slint overlays draw over the Slint page.
    cover(&mut s, Instant::now());
    assert_eq!(s.phase(), Phase::Live);
    assert!(s.view().show_still);
    uncover(&mut s);
    // Enter in the address field: the page leaves the new tab page, the view shows once the window drew.
    assert!(s.submit_address("http://127.0.0.1:1/x"));
    assert!(!s.view().newtab);
    s.tick(Instant::now());
    assert!(!visible(&fake, &blank), "not before the window drew");
    assert!(s.take_reveal_request());
    s.reveal();
    assert!(visible(&fake, &blank));
    // Back to the blank page: the new tab page again, the view hidden.
    s.on_event(WebEvent::Url {
        tab: blank.clone(),
        url: START_PAGE.to_string(),
    });
    s.tick(Instant::now());
    assert!(s.view().newtab);
    assert!(!visible(&fake, &blank));
    // Another tab in front: its view shows (after the window drew), the blank one stays hidden.
    s.on_key(&ctrl(vk::KEY_1), false);
    assert!(!s.view().newtab);
    assert!(s.take_reveal_request());
    s.reveal();
    assert!(visible(&fake, "t1"));
    assert!(!visible(&fake, &blank));
}

#[test]
fn the_new_tab_page_asks_for_its_tiles_and_a_tile_opens_a_web_page_only() {
    let (mut s, _fake, seen) = shell();
    s.open("http://127.0.0.1:1/a", rect(800));
    drain(&mut s, &seen);
    s.take_store_ops();
    s.new_blank_tab();
    drain(&mut s, &seen);
    s.tick(Instant::now());
    let (token, read) = last_read(&mut s);
    assert!(matches!(read, Read::Visited { .. }));
    s.on_store(
        token,
        fb_store::Answer::Visited(vec![fb_store::HistoryEntry {
            url: "https://a.example/".into(),
            title: "A".into(),
            visits: 3,
            last_visit: 1,
        }]),
    );
    assert_eq!(s.library().tiles(8, &[]).len(), 1);
    // Only a web page opens from a tile.
    assert!(s.open_tile("javascript:alert(1)").is_empty());
    assert!(s.view().newtab);
    assert_eq!(s.open_tile("https://a.example/"), [UiAct::FocusPage]);
    assert!(!s.view().newtab);
    assert_eq!(s.page().url, "https://a.example/");
}

#[test]
fn a_blank_tab_a_page_opened_stays_a_live_view() {
    let (mut s, fake, seen) = shell();
    s.open("http://127.0.0.1:1/a", rect(800));
    drain(&mut s, &seen);
    s.on_event(WebEvent::NewTab {
        tab: "t1".to_string(),
        url: START_PAGE.to_string(),
    });
    drain(&mut s, &seen);
    let opened = s.active().unwrap().to_string();
    assert_ne!(opened, "t1");
    s.tick(Instant::now());
    assert!(!s.view().newtab);
    assert!(visible(&fake, &opened));
}

#[test]
fn the_web_new_tab_page_opens_in_the_tabs_own_view_and_the_tab_stays_blank_to_the_shell() {
    let (mut s, fake, seen) = web_ntp_shell();
    assert!(fake.calls().contains(&fb_web::fake::Call::MapSite(
        crate::ntp_page::HOST.to_string(),
        Some(PathBuf::from("C:/profile/ntp"))
    )));
    let blank = on_ntp_page(&mut s, &seen, &fake);
    // The view opened at the page and shows at once: the Slint page is not drawn and nothing is hidden.
    assert!(fake.calls().iter().any(|c| matches!(c,
            fb_web::fake::Call::Open { tab, url, visible, .. }
                if *tab == blank && url == crate::ntp_page::URL && *visible)));
    s.tick(Instant::now());
    assert!(!s.view().newtab);
    assert!(visible(&fake, &blank));
    // The address bar shows nothing for it, and a restore or a history never sees its address.
    assert_eq!(s.page().url, START_PAGE);
    assert_eq!(shown_address(&s.page().url), "");
    // The address field takes the keys, as on every blank page.
    assert_eq!(s.focus_front(), UiAct::FocusAddress);
}

#[test]
fn a_blank_tab_a_page_opened_never_gets_the_web_page() {
    let (mut s, fake, seen) = web_ntp_shell();
    s.on_event(WebEvent::NewTab {
        tab: "t1".to_string(),
        url: START_PAGE.to_string(),
    });
    drain(&mut s, &seen);
    let opened = s.active().unwrap().to_string();
    assert!(fake.calls().iter().any(|c| matches!(c,
            fb_web::fake::Call::Open { tab, url, .. } if *tab == opened && url == START_PAGE)));
    s.tick(Instant::now());
    assert!(s.ntp_tabs().is_empty());
    assert!(s.ntp_open_text(&opened, "x").is_empty());
}

#[test]
fn only_the_tab_on_the_page_has_its_bridge_heard() {
    let (mut s, fake, seen) = web_ntp_shell();
    let blank = on_ntp_page(&mut s, &seen, &fake);
    let msg = r#"{"id":1,"t":"get_state"}"#.to_string();
    s.on_event(WebEvent::Bridge {
        tab: blank.clone(),
        context: 7,
        payload: msg.clone(),
    });
    assert_eq!(s.take_ntp_inbox(), vec![(blank.clone(), msg.clone())]);
    assert_eq!(s.ntp_tabs(), vec![blank.clone()]);
    // A web page's tab speaks to nobody: its bridge call is for the store, which is off here.
    s.on_event(WebEvent::Bridge {
        tab: "t1".to_string(),
        context: 9,
        payload: msg.clone(),
    });
    assert!(s.take_ntp_inbox().is_empty());
    // Answers go to the context the page spoke from.
    s.ntp_reply(&blank, "js");
    assert!(fake.calls().contains(&fb_web::fake::Call::BridgeReply(
        blank.clone(),
        7,
        "js".to_string()
    )));
    s.ntp_reply("t1", "js");
    assert!(!fake.calls().iter().any(|c| matches!(c,
            fb_web::fake::Call::BridgeReply(t, _, _) if t == "t1")));
    // The tab goes to a site: the page's bridge is not heard any more, and no answer goes.
    s.on_event(WebEvent::Url {
        tab: blank.clone(),
        url: "https://example.com/".to_string(),
    });
    s.on_event(WebEvent::Bridge {
        tab: blank.clone(),
        context: 8,
        payload: msg,
    });
    assert!(s.take_ntp_inbox().is_empty());
    assert!(s.ntp_tabs().is_empty());
}

#[test]
fn the_page_opens_http_and_https_only_and_only_in_its_own_tab() {
    let (mut s, fake, seen) = web_ntp_shell();
    let blank = on_ntp_page(&mut s, &seen, &fake);
    assert!(s.ntp_open_url(&blank, "javascript:alert(1)").is_empty());
    assert!(
        s.ntp_open_url(&blank, "file:///c:/windows/system.ini")
            .is_empty()
    );
    assert!(
        s.ntp_open_url(&blank, "chrome-extension://abc/p.html")
            .is_empty()
    );
    assert!(s.ntp_open_url(&blank, "about:blank").is_empty());
    assert!(s.ntp_open_url("t1", "https://example.com/").is_empty());
    assert_eq!(s.page().url, START_PAGE);
    // Search text goes through the address bar's rule: a web search, or an address.
    assert_eq!(s.ntp_open_text(&blank, "rust lang"), [UiAct::FocusPage]);
    let at = s.page().url.clone();
    assert!(
        at.starts_with("https://") || at.starts_with("http://"),
        "{at}"
    );
    s.on_event(WebEvent::Url {
        tab: blank.clone(),
        url: crate::ntp_page::URL.to_string(),
    });
    let acts = s.ntp_open_text(&blank, "javascript:alert(1)");
    assert!(
        acts.is_empty() || !s.page().url.starts_with("javascript:"),
        "never a script address"
    );
}

#[test]
fn a_page_that_does_not_load_or_answer_falls_back_to_the_slint_page() {
    // It fails to load.
    let (mut s, fake, seen) = web_ntp_shell();
    let blank = on_ntp_page(&mut s, &seen, &fake);
    s.on_event(WebEvent::Loaded {
        tab: blank.clone(),
        url: crate::ntp_page::URL.to_string(),
        ok: false,
        status: String::new(),
        nav: 1,
    });
    s.tick(Instant::now());
    assert!(s.view().newtab, "the Slint page covers the blank tab");
    assert!(!visible(&fake, &blank));
    // It loads but never says ready.
    let (mut s, fake, seen) = web_ntp_shell();
    let blank = on_ntp_page(&mut s, &seen, &fake);
    s.on_event(WebEvent::Loaded {
        tab: blank.clone(),
        url: crate::ntp_page::URL.to_string(),
        ok: true,
        status: String::new(),
        nav: 1,
    });
    s.tick(Instant::now());
    assert!(!s.view().newtab);
    s.tick(Instant::now() + Duration::from_millis(NTP_READY_MS + 100));
    assert!(s.view().newtab);
    assert!(!visible(&fake, &blank));
    // It says ready in time: it stays.
    let (mut s, fake, seen) = web_ntp_shell();
    let blank = on_ntp_page(&mut s, &seen, &fake);
    s.on_event(WebEvent::Loaded {
        tab: blank.clone(),
        url: crate::ntp_page::URL.to_string(),
        ok: true,
        status: String::new(),
        nav: 1,
    });
    s.ntp_ready(&blank);
    s.tick(Instant::now() + Duration::from_millis(NTP_READY_MS + 100));
    assert!(!s.view().newtab);
    assert!(visible(&fake, &blank));
}

#[test]
fn without_the_web_page_nothing_changes() {
    let (mut s, fake, seen) = shell();
    s.open("http://127.0.0.1:1/a", rect(800));
    drain(&mut s, &seen);
    s.new_blank_tab();
    drain(&mut s, &seen);
    assert!(
        !fake
            .calls()
            .iter()
            .any(|c| matches!(c, fb_web::fake::Call::MapSite(..)))
    );
    assert!(!fake.calls().iter().any(|c| matches!(c,
            fb_web::fake::Call::Open { url, .. } if url == crate::ntp_page::URL)));
    assert!(!s.ntp_in_use());
}
