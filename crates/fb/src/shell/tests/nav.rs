//! Tests of `shell/nav.rs`.

use super::*;

#[test]
fn the_settings_sections_share_one_tab_and_the_cog_switches_to_it() {
    let (mut s, _fake, seen) = shell();
    s.open("http://127.0.0.1:1/a", rect(800));
    drain(&mut s, &seen);
    // The cog (or Ctrl+,): the settings page in a tab of its own, in front, after the page's tab.
    assert_eq!(s.toggle_settings(), vec![UiAct::FocusSettings]);
    let tab = s.app_tab(AppPage::Settings).unwrap().to_string();
    assert_eq!(s.active(), Some(tab.as_str()));
    assert_eq!(order(&s), ["t1", tab.as_str()]);
    assert_eq!(s.internal_page(), Some(InternalPage::Settings));
    // A section picked: it shows in the same tab; the one shown again keeps it.
    assert_eq!(
        s.open_section(InternalPage::Shield),
        vec![UiAct::FocusShield]
    );
    assert_eq!(s.internal_page(), Some(InternalPage::Shield));
    assert!(!s.view().settings_open);
    assert_eq!(
        s.open_section(InternalPage::Extensions),
        vec![UiAct::FocusExtensions]
    );
    assert_eq!(s.internal_page(), Some(InternalPage::Extensions));
    assert_eq!(s.tabs().len(), 2, "one tab for every section");
    // The cog with the settings tab in front: it stays, at the section it shows.
    assert_eq!(s.toggle_settings(), vec![UiAct::FocusExtensions]);
    assert_eq!(s.tabs().len(), 2);
    // Back on the page: the cog switches to the settings tab, on its last section.
    s.pick("t1");
    assert_eq!(s.internal_page(), None);
    assert_eq!(s.toggle_settings(), vec![UiAct::FocusExtensions]);
    assert_eq!(s.active(), Some(tab.as_str()));
    assert_eq!(s.tabs().len(), 2);
    // The shield button from the page: the same tab, its Ad blocking section.
    s.pick("t1");
    assert_eq!(s.toggle_shield(), vec![UiAct::FocusShield]);
    assert_eq!(s.active(), Some(tab.as_str()));
    assert_eq!(s.internal_page(), Some(InternalPage::Shield));
    // History is not a section: a tab of its own.
    assert_eq!(s.toggle_history(), vec![UiAct::FocusHistory]);
    assert_ne!(s.active(), Some(tab.as_str()));
    assert_eq!(s.tabs().len(), 3);
    assert_eq!(s.app_page_of(s.active().unwrap()), Some(AppPage::History));
}

/// Max, 2026-12-12: "opening a new tab flashes the settings tab". The window draws nothing under a view that
/// shows, so the web tab after a page tab shows only once the window has drawn without the page.
#[test]
fn a_web_view_waits_for_a_draw_after_a_page_tab() {
    let (mut s, fake, seen) = shell();
    s.open("http://127.0.0.1:1/a", rect(800));
    drain(&mut s, &seen);
    s.toggle_settings();
    s.pick("t1");
    assert!(!visible(&fake, "t1"), "shown before the window drew");
    s.focus_page();
    assert!(s.take_reveal_request());
    assert!(!s.take_reveal_request(), "asked once");
    s.reveal();
    assert!(visible(&fake, "t1"));
    // Closing the page tab in front goes the same way.
    s.toggle_settings();
    let tab = s.app_tab(AppPage::Settings).unwrap().to_string();
    s.close_tab(&tab);
    assert!(!visible(&fake, "t1"));
    s.reveal();
    assert!(visible(&fake, "t1"));
    // Another tab in front before the draw: the waiting view stays hidden.
    s.toggle_settings();
    s.pick("t1");
    s.toggle_settings();
    s.reveal();
    assert!(!visible(&fake, "t1"));
}

/// Max, 2026-12-12: "also settings and other different things should open as tabs when you click them". Each
/// page tab has its title and icon in the sidebar, no view, no Back and its name in the address field.
#[test]
fn page_tabs_are_rows_with_the_pages_title_and_no_view() {
    let (mut s, fake, seen) = shell();
    s.open("http://127.0.0.1:1/a", rect(800));
    drain(&mut s, &seen);
    s.on_event(loaded("http://127.0.0.1:1/b"));
    let views = fake.state.borrow().views.len();
    s.toggle_downloads();
    s.toggle_history();
    s.toggle_settings();
    assert_eq!(
        fake.state.borrow().views.len(),
        views,
        "a page tab makes no view"
    );
    let v = s.view();
    let titles: Vec<_> = v.rows.iter().map(|r| r.title.as_str()).collect();
    // Each opened from the tab in front, right after it.
    assert_eq!(titles[1..], ["Downloads", "History", "Settings"]);
    let pages: Vec<_> = v.rows.iter().map(|r| r.app_page).collect();
    assert_eq!(
        pages,
        [
            None,
            Some(AppPage::Downloads),
            Some(AppPage::History),
            Some(AppPage::Settings)
        ]
    );
    assert_eq!(v.address, "Settings");
    assert_eq!(v.window_title, "Settings");
    assert!(!v.can_back && !v.can_forward && !v.loading && !v.can_star);
    assert!(!v.show_still, "nothing to cover: the page tab has no view");
    s.open_omni();
    assert!(
        !s.view().show_still,
        "the centered bar is a window of its own: no still"
    );
    assert_eq!(s.phase(), Phase::Live);
    s.close_omni(false);
    assert_eq!(s.phase(), Phase::Live);
    // Back, Forward and Reload do nothing on a page tab.
    assert!(s.go(Nav::Back).is_empty());
    s.go(Nav::Reload);
    assert_eq!(s.active(), s.app_tab(AppPage::Settings));
    // The web tab's view stays hidden behind the page tab.
    assert!(!visible(&fake, "t1"));
}

#[test]
fn switching_away_and_back_keeps_the_page_and_its_section() {
    let (mut s, fake, seen) = shell();
    s.open("http://127.0.0.1:1/a", rect(800));
    drain(&mut s, &seen);
    s.toggle_extensions();
    let tab = s.app_tab(AppPage::Settings).unwrap().to_string();
    assert_eq!(s.pick("t1"), vec![UiAct::FocusPage]);
    assert_eq!(s.internal_page(), None);
    s.reveal();
    assert!(visible(&fake, "t1"), "the page is live again");
    assert!(!s.view().extensions_open);
    assert_eq!(s.pick(&tab), vec![UiAct::FocusExtensions]);
    assert_eq!(s.internal_page(), Some(InternalPage::Extensions));
    assert!(!visible(&fake, "t1"));
    // Ctrl+Tab walks to it like any tab.
    s.pick("t1");
    s.on_key(&ctrl(vk::TAB), false);
    s.ctrl_released();
    assert_eq!(s.active(), Some(tab.as_str()));
    assert_eq!(s.internal_page(), Some(InternalPage::Extensions));
}

#[test]
fn closing_a_page_tab_goes_back_to_the_tab_it_came_from() {
    let (mut s, _fake, seen) = three();
    drain(&mut s, &seen);
    s.pick("t1");
    s.toggle_settings();
    let tab = s.app_tab(AppPage::Settings).unwrap().to_string();
    assert_eq!(order(&s), ["t1", tab.as_str(), "t2", "t3"]);
    // Its close (the page's X, Escape on it): the tab goes, the front back to t1 (not the right neighbour).
    assert_eq!(s.close_settings(), vec![UiAct::FocusPage]);
    assert_eq!(s.active(), Some("t1"));
    assert_eq!(s.tabs().len(), 3);
    assert!(s.app_tab(AppPage::Settings).is_none());
    assert_eq!(s.internal_page(), None);
    // Not kept for Ctrl+Shift+T: it was the browser's page.
    assert!(s.closed().is_empty());
    // The tab's own close button works the same; a new open makes a new tab.
    s.toggle_downloads();
    let dl = s.app_tab(AppPage::Downloads).unwrap().to_string();
    s.close_tab(&dl);
    assert_eq!(s.active(), Some("t1"));
    s.toggle_downloads();
    assert_ne!(s.app_tab(AppPage::Downloads), Some(dl.as_str()));
    // The opener closed in between: the tab used last before it (pick 9.4E-mru), here t3, not the right neighbour.
    let dl = s.app_tab(AppPage::Downloads).unwrap().to_string();
    s.close_tab("t1");
    s.pick(&dl);
    s.close_downloads();
    assert_eq!(s.active(), Some("t3"));
    // A close of a page that is not open does nothing.
    assert!(s.close_history().is_empty());
}

/// Review, 2026-12-12: a page tab fronted by a click on its row (not by its button) closes back to the tab the
/// click came from, not to the tab it was first opened from.
#[test]
fn a_page_tab_closes_back_to_the_tab_it_was_last_fronted_from() {
    let (mut s, _fake, seen) = three();
    drain(&mut s, &seen);
    s.pick("t1");
    s.toggle_settings();
    let tab = s.app_tab(AppPage::Settings).unwrap().to_string();
    s.pick("t3");
    s.pick(&tab);
    assert_eq!(s.close_settings(), vec![UiAct::FocusPage]);
    assert_eq!(s.active(), Some("t3"));
}

/// Review, 2026-12-12: the tab menu's Keep awake on a page tab sets no mark (a page tab never sleeps), and the
/// find bar left open on a web tab hides while a page tab is in front.
#[test]
fn a_page_tab_has_no_keep_awake_mark_and_no_find_bar() {
    let (mut s, _fake, seen) = shell();
    s.open("http://127.0.0.1:1/a", rect(800));
    drain(&mut s, &seen);
    s.open_find();
    assert!(s.view().find.open);
    s.toggle_history();
    let tab = s.app_tab(AppPage::History).unwrap().to_string();
    assert!(!s.view().find.open, "no find bar on a page tab");
    s.toggle_keep_awake(&tab);
    assert!(!s.view().rows[1].keep_awake);
    s.pick("t1");
    assert!(s.view().find.open, "the web tab's find bar is back");
}

#[test]
fn the_last_tab_being_a_page_tab_closes_to_a_fresh_one() {
    let (mut s, _fake, seen) = shell();
    s.open("http://127.0.0.1:1/a", rect(800));
    drain(&mut s, &seen);
    s.toggle_history();
    s.close_tab("t1");
    assert_eq!(s.tabs().len(), 1);
    assert_eq!(s.close_history(), vec![UiAct::FocusAddress]);
    assert_eq!(s.tabs().len(), 1);
    assert_eq!(s.page().url, START_PAGE);
    assert_eq!(s.internal_page(), None);
}

#[test]
fn a_page_tab_that_goes_somewhere_becomes_a_web_tab_in_its_place() {
    let (mut s, fake, seen) = shell();
    s.open("http://127.0.0.1:1/a", rect(800));
    drain(&mut s, &seen);
    s.toggle_settings();
    let tab = s.app_tab(AppPage::Settings).unwrap().to_string();
    s.toggle_pin(&tab);
    // Enter on the page's own name keeps it.
    assert!(s.submit_address("Settings"));
    assert_eq!(s.active(), Some(tab.as_str()));
    assert!(s.submit_address("http://127.0.0.1:1/b"));
    let now = s.active().unwrap().to_string();
    assert_ne!(now, tab);
    assert!(s.app_page_of(&now).is_none());
    assert!(s.app_tab(AppPage::Settings).is_none());
    assert_eq!(
        order(&s),
        [now.as_str(), "t1"],
        "in its place, pinned as it was"
    );
    assert!(s.tabs().get(&now).unwrap().pinned);
    assert_eq!(s.internal_page(), None);
    assert!(visible(&fake, &now));
    assert_eq!(s.page().url, "http://127.0.0.1:1/b");
}

/// Review, 2026-12-12: a pinned page tab before another pinned tab keeps its place when it becomes a web tab.
#[test]
fn a_pinned_page_tab_becomes_a_web_tab_in_its_own_place() {
    let (mut s, _fake, seen) = shell();
    s.open("http://127.0.0.1:1/a", rect(800));
    drain(&mut s, &seen);
    s.toggle_settings();
    let tab = s.app_tab(AppPage::Settings).unwrap().to_string();
    s.toggle_pin(&tab);
    s.toggle_pin("t1");
    assert_eq!(order(&s), [tab.as_str(), "t1"]);
    s.pick(&tab);
    assert!(s.submit_address("http://127.0.0.1:1/b"));
    let now = s.active().unwrap().to_string();
    assert_eq!(order(&s), [now.as_str(), "t1"]);
    assert!(s.tabs().get(&now).unwrap().pinned);
}

#[test]
fn page_tabs_are_saved_and_come_back_one_per_page() {
    let (mut s, _fake, seen) = shell();
    s.open("http://127.0.0.1:1/a", rect(800));
    drain(&mut s, &seen);
    s.on_event(loaded("http://127.0.0.1:1/a"));
    s.toggle_downloads();
    s.toggle_settings();
    let saved = s.session();
    let urls: Vec<_> = saved.tabs.iter().map(|t| t.url.as_str()).collect();
    assert_eq!(
        urls,
        ["http://127.0.0.1:1/a", "fb:downloads", "fb:settings"]
    );
    assert_eq!(saved.active, 2);
    // A second settings tab in the file (changed by hand) is dropped: one tab per page.
    let mut file = saved.clone();
    file.tabs.push(file.tabs[2].clone());
    let (mut r, fake, _seen) = shell();
    r.restore(&file, None, rect(800));
    assert_eq!(r.tabs().len(), 3);
    let front = r.active().unwrap().to_string();
    assert_eq!(r.app_page_of(&front), Some(AppPage::Settings));
    assert_eq!(r.internal_page(), Some(InternalPage::Settings));
    assert_eq!(
        fake.state.borrow().views.len(),
        0,
        "the web tab sleeps; the page tab needs no view"
    );
    let pages: Vec<_> = r.view().rows.iter().map(|x| x.app_page).collect();
    assert_eq!(
        pages,
        [None, Some(AppPage::Downloads), Some(AppPage::Settings)]
    );
    // The web tab wakes when picked; the downloads tab opens its page.
    r.pick("t1");
    assert_eq!(fake.state.borrow().views.len(), 1);
    let dl = r.app_tab(AppPage::Downloads).unwrap().to_string();
    assert_eq!(r.pick(&dl), vec![UiAct::FocusDownloads]);
    assert!(r.view().downloads_open);
}

#[test]
fn a_saved_icon_is_kept_only_for_its_own_site_and_keeps_its_address() {
    let (mut s, _, _) = three();
    // The tab moved to site B; the icon read on site A arrives late.
    s.on_event(WebEvent::Url {
        tab: "t2".into(),
        url: "https://b.example/".into(),
    });
    s.on_event(WebEvent::Favicon {
        tab: "t2".into(),
        url: "https://a.example/".into(),
        png: Some(vec![1, 2, 3]),
    });
    let t = s.session().tabs[1].clone();
    assert_eq!(t.url, "https://b.example/");
    assert_eq!((t.icon, t.icon_url.as_str()), (None, ""));
    assert_eq!(t.tint, None);
    // An icon read on the tab's own site is saved with its own address, and restored with it.
    s.on_event(WebEvent::Favicon {
        tab: "t2".into(),
        url: "https://b.example/page".into(),
        png: Some(vec![1, 2, 3]),
    });
    let saved = s.session();
    assert_eq!(saved.tabs[1].icon, Some(vec![1, 2, 3]));
    assert_eq!(saved.tabs[1].icon_url, "https://b.example/page");
    let (mut r, _, _) = shell();
    r.restore(&saved, None, rect(800));
    let id = r.tabs().tabs()[1].id.clone();
    assert_eq!(
        r.page_of(&id).unwrap().favicon_url,
        "https://b.example/page"
    );
    // A file from before the field, or an address on another site or not http(s): icon and colour dropped.
    let tint = Some(SavedTint::Neutral);
    for bad in ["", "https://evil.example/fav.png", "file:///c:/x.png"] {
        let mut old = saved.clone();
        old.tabs[1].icon_url = bad.into();
        old.tabs[1].tint = tint;
        let (mut r, _, _) = shell();
        r.restore(&old, None, rect(800));
        let id = r.tabs().tabs()[1].id.clone();
        let p = r.page_of(&id).unwrap();
        assert_eq!((p.favicon.is_none(), p.tint), (true, None), "{bad}");
        assert_eq!(p.favicon_url, "", "{bad}");
    }
    // www. on either side is the same site
    assert!(icon_site_matches(
        "https://www.a.com/i.png",
        "https://a.com/"
    ));
    assert!(icon_site_matches(
        "https://a.com/i.png",
        "https://www.a.com/x"
    ));
    assert!(!icon_site_matches("https://b.com/i.png", "https://a.com/"));
}

/// The restore card's two answers (look pick window.p): the start waits on one blank tab, and Restore brings the
/// saved tabs in and takes the blank one out.
#[test]
fn restore_over_blank_brings_the_session_back_and_drops_the_blank_tab() {
    let (mut s, _fake, _seen) = shell();
    s.restore(&Session::default(), None, rect(800));
    assert_eq!(s.tabs().len(), 1);
    assert!(s.view().newtab, "the card is drawn over the new tab page");
    let blank = s.active().unwrap().to_string();
    let urls = ["http://127.0.0.1:1/a", "http://127.0.0.1:1/b"];
    s.restore_over_blank(&saved(&urls, 1), rect(800));
    assert_eq!(s.tabs().len(), 2);
    assert!(s.tabs().get(&blank).is_none());
    let v = s.view();
    assert_eq!(v.rows[0].title, "Title 0");
    assert_eq!(v.active, Some(1));
    assert!(!v.newtab);
    // The blank tab was not worth bringing back: Ctrl+Shift+T has nothing from it.
    assert!(s.closed().is_empty());
    assert_eq!(s.session().tabs.len(), 2);
}

#[test]
fn a_restore_makes_one_view_and_the_others_sleep() {
    let (mut s, fake, seen) = shell();
    let urls: Vec<String> = (0..20)
        .map(|i| format!("http://127.0.0.1:1/p{i}"))
        .collect();
    let refs: Vec<&str> = urls.iter().map(String::as_str).collect();
    s.restore(&saved(&refs, 4), None, rect(800));
    assert_eq!(s.tabs().len(), 20);
    assert_eq!(fake.controllers(), 1);
    assert_eq!(opens(&fake), ["t5"]);
    assert_eq!(s.active(), Some("t5"));
    assert!(visible(&fake, "t5"));
    assert!(s.is_asleep("t1") && !s.is_asleep("t5"));
    // A sleeping row shows its saved title.
    let v = s.view();
    assert_eq!(v.rows[0].title, "Title 0");
    assert!(!v.rows[0].loading);
    drain(&mut s, &seen);
    assert!(s.page().ready);
    // The first click on a sleeping tab makes its view, at the page area, in front; the old one hides.
    s.place(rect(640));
    assert_eq!(s.pick("t2"), vec![UiAct::FocusPage]);
    assert_eq!(fake.controllers(), 2);
    let p = fake.probe("t2").expect("a view for t2");
    assert_eq!((p.bounds, p.visible), (rect(640), true));
    assert!(!visible(&fake, "t5"));
    assert!(!s.is_asleep("t2"));
    assert_eq!(
        fake.view(&Slot::page("t2")).unwrap().url,
        "http://127.0.0.1:1/p1"
    );
    // Its saved title shows until the page says its own.
    assert_eq!(s.view().rows[1].title, "Title 1");
    // Back to a tab with a view: no new view.
    s.pick("t5");
    assert_eq!(fake.controllers(), 2);
}

#[test]
fn the_session_round_trips_through_a_restore() {
    let (mut s, _, seen) = three();
    s.toggle_pin("t3");
    s.toggle_sidebar();
    s.pick("t1");
    drain(&mut s, &seen);
    s.close_tab("t2");
    let saved = s.session();
    assert_eq!(
        saved
            .tabs
            .iter()
            .map(|t| (t.url.as_str(), t.pinned))
            .collect::<Vec<_>>(),
        [
            ("http://127.0.0.1:1/c", true),
            ("http://127.0.0.1:1/a", false)
        ]
    );
    assert_eq!(saved.active, 1);
    assert_eq!(saved.sidebar, SidebarMode::Collapsed);
    assert_eq!(saved.closed.len(), 1);
    assert_eq!(saved.closed[0].tab.url, "http://127.0.0.1:1/b");
    // Through the file's text and into a new shell.
    let text = fb_tabs::restore::session_json(&saved);
    let back = fb_tabs::restore::parse_session(&text).unwrap().session;
    let (mut s2, fake2, _) = shell();
    s2.restore(&back, None, rect(800));
    assert_eq!(s2.session(), saved);
    assert_eq!(fake2.controllers(), 1);
    assert_eq!(s2.sidebar(), SidebarMode::Collapsed);
    assert!(s2.tabs().tabs()[0].pinned);
    assert_eq!(s2.active(), Some("t2"));
}

#[test]
fn the_saved_address_is_the_one_the_page_is_at() {
    let (mut s, _, seen) = shell();
    s.open("http://127.0.0.1:1/a", rect(800));
    drain(&mut s, &seen);
    s.on_event(WebEvent::Url {
        tab: "t1".into(),
        url: "http://127.0.0.1:1/a".into(),
    });
    // A typed address that is still loading is not what is saved.
    s.submit_address("127.0.0.1:1/typed");
    assert_eq!(s.session().tabs[0].url, "http://127.0.0.1:1/a");
}

#[test]
fn a_tab_at_an_over_long_address_survives_a_restart_as_its_origin() {
    let (mut s, _, seen) = three();
    drain(&mut s, &seen);
    let long = format!("http://127.0.0.1:1/b?q={}", "x".repeat(3000));
    s.on_event(WebEvent::Url {
        tab: "t2".into(),
        url: long,
    });
    s.pick("t2");
    let saved = s.session();
    assert_eq!(saved.tabs[1].url, "http://127.0.0.1:1/");
    let text = fb_tabs::restore::session_json(&saved);
    let back = fb_tabs::restore::parse_session(&text).unwrap().session;
    assert_eq!(back.tabs.len(), 3);
    let (mut s2, fake2, _) = shell();
    s2.restore(&back, None, rect(800));
    assert_eq!(s2.tabs().len(), 3);
    // It is still the tab in front, at its origin.
    assert_eq!(s2.active(), Some("t2"));
    assert_eq!(
        fake2.view(&Slot::page("t2")).unwrap().url,
        "http://127.0.0.1:1/"
    );
}

#[test]
fn the_closed_list_holds_only_what_can_open_again() {
    let (mut s, _, seen) = three();
    drain(&mut s, &seen);
    s.on_event(WebEvent::Url {
        tab: "t1".into(),
        url: "data:text/html,hi".into(),
    });
    s.on_event(WebEvent::Url {
        tab: "t2".into(),
        url: format!("http://127.0.0.1:1/b?q={}", "x".repeat(3000)),
    });
    s.close_tab("t1");
    s.close_tab("t2");
    let urls: Vec<&str> = s.closed().iter().map(|c| c.tab.url.as_str()).collect();
    assert_eq!(urls, ["http://127.0.0.1:1/"]);
}

#[test]
fn a_failed_page_is_saved_without_its_error_title() {
    let (mut s, _, _) = shell();
    s.open("http://127.0.0.1:1/a", rect(100));
    s.on_event(WebEvent::Failed {
        tab: "t1".into(),
        why: "no runtime".into(),
        missing_runtime: true,
    });
    assert_eq!(s.session().tabs[0].title, "");
}

#[test]
fn savable_keeps_an_address_or_falls_back_to_its_origin() {
    assert_eq!(
        savable("https://a.example/x").as_deref(),
        Some("https://a.example/x")
    );
    let long = format!("https://a.example:8443?{}", "y".repeat(3000));
    assert_eq!(savable(&long).as_deref(), Some("https://a.example:8443/"));
    assert_eq!(savable("chrome-extension://abc/p.html"), None);
    assert_eq!(savable("data:text/html,hi"), None);
    assert_eq!(savable("file:///C:/x").as_deref(), Some("file:///C:/x"));
    assert_eq!(savable("file://server/x"), None);
    assert_eq!(savable("about:blank").as_deref(), Some("about:blank"));
}

#[test]
fn an_address_given_at_the_start_opens_after_the_restored_tabs() {
    let (mut s, fake, _) = shell();
    s.restore(
        &saved(&["http://127.0.0.1:1/a", "http://127.0.0.1:1/b"], 0),
        Some("http://127.0.0.1:1/new"),
        rect(800),
    );
    assert_eq!(order(&s), ["t1", "t2", "t3"]);
    assert_eq!(s.active(), Some("t3"));
    // Only the new tab has a view: the restored front tab sleeps until it is picked.
    assert_eq!(opens(&fake), ["t3"]);
    assert!(s.is_asleep("t1"));
    // Closing it returns to the tab used last before it (pick 9.4E-mru): the restored front tab, t1.
    s.close_tab("t3");
    assert_eq!(s.active(), Some("t1"));
    assert_eq!(opens(&fake), ["t3", "t1"]);
}

#[test]
fn nothing_to_restore_opens_one_tab() {
    for session in [
        Session::default(),
        saved(
            &[
                "javascript:alert(1)",
                "file://server/x",
                "chrome-extension://x/p.html",
                "plain",
            ],
            0,
        ),
    ] {
        let (mut s, fake, _) = shell();
        s.restore(&session, None, rect(800));
        assert_eq!(order(&s), ["t1"]);
        assert_eq!(s.page().url, START_PAGE);
        assert_eq!(fake.controllers(), 1);
    }
    // Bad addresses are dropped alone; the front tab follows its tab.
    let (mut s, _, _) = shell();
    s.restore(
        &saved(
            &[
                "file://server/x",
                "http://127.0.0.1:1/a",
                "https://b.example/",
            ],
            2,
        ),
        None,
        rect(800),
    );
    assert_eq!(s.tabs().len(), 2);
    assert_eq!(s.page().url, "https://b.example/");
}

#[test]
fn ctrl_shift_t_reopens_the_last_closed_tabs_where_they_stood() {
    let (mut s, fake, seen) = three();
    s.toggle_pin("t1");
    for (tab, title) in [("t1", "A"), ("t2", "B")] {
        s.on_event(WebEvent::Title {
            tab: tab.into(),
            title: title.into(),
        });
    }
    drain(&mut s, &seen);
    s.close_tab("t2");
    s.close_tab("t1");
    // A blank tab is not kept.
    s.new_blank_tab();
    s.on_key(&ctrl(vk::W), false);
    assert_eq!(s.closed().len(), 2);
    let shift_t = Key::new(vk::T, true, true, false);
    assert_eq!(s.on_key(&shift_t, false), vec![UiAct::FocusPage]);
    // t1 comes back pinned, first, in front, with its old title until the page says its own.
    assert_eq!(order(&s), ["t5", "t3"]);
    assert!(s.tabs().tabs()[0].pinned);
    assert_eq!(s.active(), Some("t5"));
    assert_eq!(s.view().rows[0].title, "A");
    assert!(visible(&fake, "t5"));
    assert_eq!(
        fake.view(&Slot::page("t5")).unwrap().url,
        "http://127.0.0.1:1/a"
    );
    // A held Ctrl+Shift+T reopens one only.
    s.on_key(&shift_t, true);
    assert_eq!(s.tabs().len(), 2);
    s.on_key(&shift_t, false);
    assert_eq!(order(&s), ["t5", "t6", "t3"]);
    assert_eq!(s.page().url, "http://127.0.0.1:1/b");
    // Nothing left: nothing happens.
    assert!(s.on_key(&shift_t, false).is_empty());
    assert_eq!(s.tabs().len(), 3);
}

#[test]
fn the_closed_list_keeps_the_last_25() {
    let (mut s, _, _) = shell();
    s.open("http://127.0.0.1:1/0", rect(800));
    for i in 1..=30 {
        s.new_tab(&format!("http://127.0.0.1:1/{i}"), Place::End, true);
        s.close_index(0);
    }
    assert_eq!(s.closed().len(), fb_tabs::restore::MAX_CLOSED);
    assert_eq!(s.closed()[0].tab.url, "http://127.0.0.1:1/5");
}

#[test]
fn a_second_launchs_address_opens_a_tab_in_front() {
    let (mut s, fake, _) = three();
    s.pick("t1");
    assert_eq!(
        s.open_handed("http://127.0.0.1:1/handed"),
        vec![UiAct::FocusPage]
    );
    assert_eq!(order(&s), ["t1", "t2", "t3", "t4"]);
    assert_eq!(s.active(), Some("t4"));
    assert!(visible(&fake, "t4") && !visible(&fake, "t1"));
}

/// Round H4: the setup page is a page tab: opening it twice is one tab, its flag shows in the view, and its end
/// (Start browsing, Skip) closes the tab and goes back to the tab before.
#[test]
fn the_setup_page_opens_once_as_a_tab_and_its_end_goes_back() {
    let (mut s, _fake, seen) = with_page(InternalPage::Setup);
    let before = s.tabs().len();
    assert!(s.view().setup_open);
    assert!(!s.view().settings_open);
    let tab = s.app_tab(AppPage::Setup).unwrap().to_string();
    assert_eq!(s.active(), Some(tab.as_str()));
    // Again: no second tab.
    assert_eq!(s.open_setup(), vec![UiAct::FocusSetup]);
    assert_eq!(s.tabs().len(), before);
    drain(&mut s, &seen);
    let _ = s.close_setup();
    assert!(s.app_tab(AppPage::Setup).is_none());
    assert!(!s.view().setup_open);
    assert_eq!(s.tabs().len(), before - 1);
    assert_eq!(s.app_page_of(s.active().unwrap()), None);
}

#[test]
fn a_page_tab_names_itself_in_the_field_with_no_back() {
    for page in PAGES {
        let (s, _, _) = with_page(page);
        let v = s.view();
        assert_eq!(v.address, page.label(), "{page:?}");
        assert_eq!(v.window_title, page.label());
        assert!(!v.can_back, "{page:?}: the page tab has no history");
        assert_eq!(v.security, Security::None);
        assert!(!v.can_star);
    }
}

#[test]
fn an_address_typed_on_a_page_tab_opens_in_its_place() {
    for page in PAGES {
        let (mut s, fake, seen) = with_page(page);
        assert!(s.submit_address("b.example"));
        drain(&mut s, &seen);
        assert_eq!(s.internal_page(), None, "{page:?}");
        assert_eq!(s.app_tab(AppPage::of(page)), None);
        assert_eq!(front_view_url(&s, &fake), "https://b.example/");
        assert_eq!(s.view().address, "https://b.example/");
        assert_eq!(s.focus_in_front(), UiAct::FocusPage);
        assert_eq!(s.tabs().len(), 2, "{page:?}: t1 and the new web tab");
    }
}

#[test]
fn the_centered_bar_on_a_page_tab_opens_in_its_place() {
    for page in PAGES {
        let (mut s, fake, seen) = with_page(page);
        assert_eq!(s.open_omni(), vec![UiAct::FocusOmni]);
        drain(&mut s, &seen);
        assert_eq!(s.phase(), Phase::Live, "{page:?}: no still of a page tab");
        let acts = s.submit_omni("b.example", false);
        drain(&mut s, &seen);
        assert_eq!(s.internal_page(), None, "{page:?}");
        assert_eq!(
            acts,
            vec![UiAct::FocusPage],
            "{page:?}: the page takes the keys"
        );
        assert_eq!(front_view_url(&s, &fake), "https://b.example/");
    }
}

#[test]
fn the_centered_bar_closed_on_a_page_tab_hands_the_keys_to_the_page() {
    for page in PAGES {
        let (mut s, _, seen) = with_page(page);
        s.open_omni();
        drain(&mut s, &seen);
        assert_eq!(s.close_omni(false), vec![page.focus()], "{page:?}");
        assert_eq!(s.internal_page(), Some(page));
    }
}

#[test]
fn enter_on_the_pages_own_name_keeps_it() {
    let (mut s, fake, seen) = with_page(InternalPage::Extensions);
    let before = fake.calls().len();
    assert!(s.submit_address("Extensions"));
    drain(&mut s, &seen);
    assert_eq!(s.internal_page(), Some(InternalPage::Extensions));
    assert!(
        !fake.calls()[before..]
            .iter()
            .any(|c| matches!(c, Call::Navigate(..) | Call::Open { .. }))
    );
    assert_eq!(s.focus_in_front(), UiAct::FocusExtensions);
}

#[test]
fn back_forward_and_reload_on_a_page_tab_do_nothing() {
    for page in PAGES {
        let (mut s, fake, seen) = with_page(page);
        let before = fake.calls().len();
        assert!(s.go(Nav::Back).is_empty());
        assert!(s.go(Nav::Forward).is_empty());
        assert!(s.go(Nav::Reload).is_empty());
        s.on_key(&Key::new(vk::F5, false, false, false), false);
        drain(&mut s, &seen);
        assert!(
            !fake.calls()[before..]
                .iter()
                .any(|c| matches!(c, Call::Go(..))),
            "{page:?}"
        );
        assert_eq!(s.internal_page(), Some(page));
    }
}

#[test]
fn another_tab_hides_the_page_and_its_tab_shows_it_again() {
    for page in PAGES {
        let (mut s, _, seen) = with_page(page);
        let tab = s.active().unwrap().to_string();
        assert_eq!(s.new_blank_tab(), vec![UiAct::FocusAddress]);
        drain(&mut s, &seen);
        assert_eq!(s.internal_page(), None, "{page:?}: Ctrl+T");
        s.pick("t1");
        drain(&mut s, &seen);
        assert_eq!(s.internal_page(), None, "{page:?}: the web tab");
        assert_eq!(s.pick(&tab), vec![page.focus()]);
        assert_eq!(s.internal_page(), Some(page), "{page:?}: its own tab");
    }
}

/// Review of PR 16, 5: typing the page's own name (any case) is a search, as anywhere else; only Enter on the
/// untouched name keeps the page.
#[test]
fn the_page_commands_on_a_page_tab_reach_no_view() {
    for page in PAGES {
        let (mut s, fake, seen) = with_page(page);
        let id = s.active().unwrap().to_string();
        // The find bar opened on the web tab stays up on the page tab, and does nothing there.
        let web_tab = s.win.tabs.ids()[0].clone();
        s.pick(&web_tab);
        s.open_find();
        s.pick(&id);
        let before = fake.calls().len();
        assert!(s.open_find().is_empty(), "{page:?}: no find on a page");
        s.find_typed("needle");
        s.find_step(true);
        s.close_find();
        assert_eq!(s.toggle_star(), None, "{page:?}: no star for a page tab");
        for item in [
            MenuItem::Reload,
            MenuItem::Sleep,
            MenuItem::KeepAwake,
            MenuItem::Pin,
        ] {
            s.open_menu(&id, Instant::now());
            s.menu_pick(item);
        }
        s.place(rect(700));
        s.tick(Instant::now() + Duration::from_secs(3600));
        s.focus_page();
        drain(&mut s, &seen);
        let named: Vec<Call> = fake.calls()[before..]
            .iter()
            .filter(|c| format!("{c:?}").contains(&format!("\"{id}\"")))
            .cloned()
            .collect();
        assert!(
            named.is_empty(),
            "{page:?}: web calls for the page tab: {named:?}"
        );
        assert_eq!(s.internal_page(), Some(page), "{page:?}: the page stays");
    }
}

#[test]
fn a_typed_name_of_the_page_is_a_search() {
    for page in PAGES {
        for typed in [page.label().to_lowercase(), page.label().to_string()] {
            let (mut s, fake, seen) = with_page(page);
            s.address_typed(&typed);
            assert!(s.submit_address(&typed));
            drain(&mut s, &seen);
            assert_eq!(s.internal_page(), None, "{page:?} {typed}");
            let url = front_view_url(&s, &fake);
            assert!(
                url.contains(&typed.to_lowercase()) || url.contains(&typed),
                "{page:?}: a search for {typed}: {url}"
            );
        }
    }
    // Typed, then Escape: the field shows the name again, untouched.
    let (mut s, _, seen) = with_page(InternalPage::History);
    s.address_typed("hist");
    s.address_reset();
    assert!(s.submit_address("History"));
    drain(&mut s, &seen);
    assert_eq!(s.internal_page(), Some(InternalPage::History));
}

/// Audit 2026-12-23: with the web new tab page in use the restore card answered itself with "Start fresh", since its
/// test asked for the page drawn in the window.
#[test]
fn the_front_counts_as_blank_with_the_web_new_tab_page_too() {
    let (mut s, fake, seen) = web_ntp_shell();
    assert!(!s.front_is_blank(), "a site");
    let blank = on_ntp_page(&mut s, &seen, &fake);
    assert!(s.front_is_blank());
    assert!(!s.view().newtab, "the page is not drawn in the window");
    assert!(s.submit_address("http://127.0.0.1:1/b"));
    assert!(!s.front_is_blank());
    s.close_tab(&blank);
    let _ = s.toggle_settings();
    assert!(!s.front_is_blank(), "a page of the browser");
}

/// Audit 2026-12-23: a tab whose page stopped working took no address until it was reloaded.
#[test]
fn an_address_typed_in_a_tab_whose_page_is_gone_gets_a_new_view_there() {
    let (mut s, fake, seen) = three();
    drain(&mut s, &seen);
    let id = s.active().unwrap().to_string();
    s.on_event(WebEvent::Gone {
        tab: id.clone(),
        why: "ended".into(),
    });
    let before = fake.calls().len();
    assert!(s.submit_address("http://127.0.0.1:1/again"));
    let new = fake.calls()[before..].to_vec();
    assert!(new.iter().any(
        |c| matches!(c, Call::Open { tab, url, .. } if *tab == id && url == "http://127.0.0.1:1/again")
    ));
    assert!(!new.iter().any(|c| matches!(c, Call::Navigate(..))));
}
