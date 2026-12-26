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
        behind: false,
        link: false,
        ask: None,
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
        behind: false,
        link: false,
        ask: None,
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

fn page_loaded(s: &mut Shell, tab: &str, ok: bool, status: &str) {
    s.on_event(WebEvent::Loaded {
        tab: tab.to_string(),
        url: crate::ntp_page::URL.to_string(),
        ok,
        status: status.to_string(),
        nav: 1,
    });
}

fn after(ms: u64) -> Instant {
    Instant::now() + Duration::from_millis(ms + 100)
}

fn opened_at_the_page(fake: &FakeWeb, id: &str) -> bool {
    fake.calls().iter().any(|c| {
        matches!(c,
        fb_web::fake::Call::Open { tab, url, .. } if tab == id && url == crate::ntp_page::URL)
    })
}

#[test]
fn the_built_in_page_opens_for_customize_also_with_an_own_address() {
    let (mut s, fake, seen) = web_ntp_shell();
    s.set_start_page(crate::start_page::StartPage {
        custom: true,
        address: "example.com".into(),
        ..Default::default()
    });
    assert_eq!(s.new_builtin_tab(), [UiAct::FocusAddress]);
    drain(&mut s, &seen);
    let id = s.active().unwrap().to_string();
    assert_ne!(id, "t1");
    assert!(opened_at_the_page(&fake, &id));
    assert_eq!(s.page().url, START_PAGE);
    assert!(!s.is_untouched(&id));
    // Any other new tab still opens the person's address.
    s.new_blank_tab();
    assert_eq!(s.page().url, "https://example.com/");
}

#[test]
fn a_late_page_gives_only_its_tab_the_slint_page_and_comes_back_when_it_answers() {
    // Loaded but not ready, and not even loaded.
    for loaded in [true, false] {
        let (mut s, fake, seen) = web_ntp_shell();
        s.new_blank_tab();
        drain(&mut s, &seen);
        let blank = s.active().unwrap().to_string();
        if loaded {
            s.on_event(WebEvent::Url {
                tab: blank.clone(),
                url: crate::ntp_page::URL.to_string(),
            });
            page_loaded(&mut s, &blank, true, "0");
        }
        s.tick(Instant::now());
        assert!(!s.view().newtab);
        let ms = if loaded { NTP_READY_MS } else { NTP_LOAD_MS };
        s.tick(after(ms));
        assert!(s.view().newtab, "loaded: {loaded}");
        assert!(!visible(&fake, &blank));
        assert!(!s.ntp_waiting(&blank));
        assert!(s.ntp_in_use(), "the session keeps the web page");
        // The next blank tab tries the web page again.
        s.new_blank_tab();
        drain(&mut s, &seen);
        let next = s.active().unwrap().to_string();
        assert!(opened_at_the_page(&fake, &next));
        s.tick(Instant::now());
        assert!(!s.view().newtab);
        // The late answer: the first tab shows the web page again.
        s.pick(&blank);
        s.tick(Instant::now());
        s.ntp_ready(&blank);
        s.tick(Instant::now());
        assert!(!s.view().newtab);
        assert!(s.take_reveal_request());
        s.reveal();
        assert!(visible(&fake, &blank));
    }
}

#[test]
fn a_tab_closed_or_put_to_sleep_before_its_page_answers_times_nothing_out() {
    // A page still loading does not sleep, so the sleeping case is a loaded one.
    for (loaded, sleeps) in [(false, false), (true, false), (true, true)] {
        let (mut s, _fake, seen) = web_ntp_shell();
        s.new_blank_tab();
        drain(&mut s, &seen);
        let blank = s.active().unwrap().to_string();
        if loaded {
            s.on_event(WebEvent::Url {
                tab: blank.clone(),
                url: crate::ntp_page::URL.to_string(),
            });
            page_loaded(&mut s, &blank, true, "0");
        }
        if sleeps {
            s.on_event(WebEvent::Ready { tab: blank.clone() });
            s.pick("t1");
            s.sleep_now(&blank, Instant::now());
            // The scroll position is read first: it does not come, and the tab sleeps without it.
            s.tick(after(5_000));
            assert!(!s.has_view(&blank));
        } else {
            s.close_tab(&blank);
        }
        s.tick(Instant::now());
        s.tick(after(NTP_LOAD_MS));
        assert!(s.ntp_fallback.is_empty(), "{loaded} {sleeps}");
        // Nothing owed but by the page made ahead (`spare.rs`).
        assert!(
            (s.ntp_nav.keys().chain(s.ntp_loaded.keys())).all(|t| s.is_spare(t)),
            "{loaded} {sleeps}"
        );
        assert!(s.ntp_in_use());
    }
}

#[test]
fn a_page_whose_process_ended_is_neither_late_nor_sent_back() {
    let (mut s, fake, seen) = web_ntp_shell();
    let blank = on_ntp_page(&mut s, &seen, &fake);
    page_loaded(&mut s, &blank, true, "0");
    s.on_event(WebEvent::Gone {
        tab: blank.clone(),
        why: "the page's process ended".to_string(),
    });
    let before = fake.calls().len();
    s.tick(after(NTP_LOAD_MS));
    assert!(s.ntp_fallback.is_empty() && s.ntp_nav.is_empty() && s.ntp_loaded.is_empty());
    assert!(
        !fake.calls()[before..]
            .iter()
            .any(|c| matches!(c, fb_web::fake::Call::Navigate(..)))
    );
}

#[test]
fn ready_before_the_load_ends_is_ready() {
    let (mut s, fake, seen) = web_ntp_shell();
    let blank = on_ntp_page(&mut s, &seen, &fake);
    s.ntp_ready(&blank);
    page_loaded(&mut s, &blank, true, "0");
    s.tick(after(NTP_READY_MS));
    assert!(!s.view().newtab);
}

#[test]
fn a_stopped_load_is_no_failure() {
    for status in ["14", "9"] {
        let (mut s, fake, seen) = web_ntp_shell();
        let blank = on_ntp_page(&mut s, &seen, &fake);
        page_loaded(&mut s, &blank, false, status);
        s.tick(Instant::now());
        assert!(!s.view().newtab, "{status}");
    }
}

#[test]
fn only_failures_in_a_row_take_the_web_page_from_every_tab_and_only_for_a_while() {
    let (mut s, fake, seen) = web_ntp_shell();
    let first = on_ntp_page(&mut s, &seen, &fake);
    page_loaded(&mut s, &first, false, "12");
    s.tick(Instant::now());
    assert!(s.view().newtab, "the Slint page covers the failed tab");
    assert!(!visible(&fake, &first));
    // The blank page the view went back to does not bring it to the web page again.
    s.on_event(WebEvent::Url {
        tab: first.clone(),
        url: START_PAGE.to_string(),
    });
    s.tick(Instant::now());
    assert!(s.view().newtab);
    assert!(s.ntp_in_use(), "one failure is not the session's");
    let second = on_ntp_page(&mut s, &seen, &fake);
    page_loaded(&mut s, &second, false, "12");
    s.tick(Instant::now());
    assert!(!s.ntp_in_use());
    assert!(s.view().newtab);
    // Later it is tried again.
    s.tick(after(NTP_RETRY_MS));
    assert!(s.ntp_in_use());
    s.ntp_ready(&second);
    s.tick(Instant::now());
    assert!(!s.view().newtab);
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

#[test]
fn a_click_or_a_close_that_lands_on_a_blank_tab_gives_the_address_field_the_keys() {
    // The built-in web page, and the page drawn in the window.
    for web_ntp in [true, false] {
        let (mut s, _fake, seen) = if web_ntp { web_ntp_shell() } else { shell() };
        if !web_ntp {
            s.open("http://127.0.0.1:1/a", rect(800));
            drain(&mut s, &seen);
        }
        s.new_blank_tab();
        drain(&mut s, &seen);
        let blank = s.active().unwrap().to_string();
        assert_eq!(s.pick("t1"), [UiAct::FocusPage], "{web_ntp}");
        assert_eq!(s.pick(&blank), [UiAct::FocusAddress], "{web_ntp}");
        // A page after it is closed.
        let after = s.new_tab("http://127.0.0.1:1/b", Place::End, true);
        drain(&mut s, &seen);
        let acts = s.close_tab(&after);
        assert_eq!(s.active(), Some(blank.as_str()));
        assert_eq!(acts, [UiAct::FocusAddress], "{web_ntp}");
        // A close that lands on a web page still gives that page the keys.
        assert_eq!(s.close_tab(&blank), [UiAct::FocusPage], "{web_ntp}");
    }
}
