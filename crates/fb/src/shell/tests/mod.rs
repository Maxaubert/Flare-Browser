
use super::*;
use fb_tabs::keymap::vk;
use fb_web::fake::{Call, FakeWeb};
use std::sync::{Arc, Mutex};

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

#[test]
fn the_bar_goes_back_to_the_committed_address_only_when_there_is_one() {
    let mut p = PageState {
        url: "https://typed.example/".into(),
        committed: "https://a.example/".into(),
        ..PageState::default()
    };
    p.back_to_committed();
    assert_eq!(p.url, "https://a.example/");
    let mut fresh = PageState {
        url: "https://typed.example/".into(),
        ..PageState::default()
    };
    fresh.back_to_committed();
    assert_eq!(fresh.url, "https://typed.example/");
}

type Seen = Arc<Mutex<Vec<WebEvent>>>;

/// A shell with no downloads folder (every download refused).
fn shell() -> (Shell, FakeWeb, Seen) {
    shell_with(None)
}

/// A shell whose downloads go to `folder`.
fn shell_with(folder: Option<PathBuf>) -> (Shell, FakeWeb, Seen) {
    let seen: Seen = Arc::default();
    let keep = Arc::clone(&seen);
    let fake = FakeWeb::new(Arc::new(move |e| keep.lock().unwrap().push(e)));
    (Shell::new(Box::new(fake.clone()), folder), fake, seen)
}

/// The theme reaches the engine through the shell (look plan P2).
#[test]
fn the_theme_is_handed_to_the_engine() {
    let (mut s, fake, _seen) = shell();
    let look = fb_web::PageLook {
        scheme: fb_web::ColorScheme::Light,
        background: [0xf5, 0xf2, 0xeb],
    };
    s.set_page_look(look);
    assert!(fake.calls().contains(&fb_web::fake::Call::PageLook(look)));
}

fn rect(w: i32) -> PhysRect {
    PhysRect {
        x: 0,
        y: 36,
        w,
        h: 500,
    }
}

/// Feeds every event the fake has said so far into the shell, until it says nothing new.
/// The engine's events, then the window's frame with a still drawn (as the real window does after each).
fn drain(s: &mut Shell, seen: &Seen) {
    loop {
        let next: Vec<WebEvent> = seen.lock().unwrap().drain(..).collect();
        if next.is_empty() {
            return;
        }
        for e in next {
            s.on_event(e);
        }
        if let Some(t) = s.covering() {
            s.hide_behind_still(t, true);
        }
    }
}

/// The engine's events only: a still that arrives stays under the view (the window has not taken it yet).
fn drain_events(s: &mut Shell, seen: &Seen) {
    loop {
        let next: Vec<WebEvent> = seen.lock().unwrap().drain(..).collect();
        if next.is_empty() {
            return;
        }
        for e in next {
            s.on_event(e);
        }
    }
}

fn loaded_in(tab: &str, url: &str) -> WebEvent {
    WebEvent::Loaded {
        tab: tab.into(),
        url: url.into(),
        ok: true,
        status: "0".into(),
        nav: 9,
    }
}

fn loaded(url: &str) -> WebEvent {
    loaded_in("t1", url)
}

fn ctrl(v: u32) -> Key {
    Key::new(v, true, false, false)
}

/// The downloads list's id of the row at `i` (-1: no row there).
fn row(s: &Shell, i: usize) -> i64 {
    s.downloads().items().get(i).map_or(-1, |x| x.id)
}

/// The tabs' ids in order.
fn order(s: &Shell) -> Vec<String> {
    s.tabs().ids()
}

/// A shell whose ad blocker has an engine with one network rule and one hide rule.
fn blocking() -> (Shell, FakeWeb, Seen) {
    let (s, fake, seen) = shell();
    let mut s = s.with_shield(Shield::new(
        fb_adblock::Switches::default(),
        vec!["a".into()],
    ));
    s.take_requests();
    s.adblock_update(fb_adblock::Update::Engine {
        engine: Box::new(fb_adblock::engine::compile([
            "||ads.example^\nshop.example##.ad",
        ])),
        resources: Vec::new(),
        status: fb_adblock::Status::default(),
    });
    (s, fake, seen)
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

/// PR 30: a right click on a toolbar tool opens its menu over the live page; a pick closes
/// it and hands back the tool and what to do; the settings page or another menu closes it too.
#[test]
fn the_toolbar_menu_leaves_the_page_live_and_hands_back_its_pick() {
    use crate::toolbar::{MenuAct, Tool};
    let (mut s, _fake, seen) = shell();
    s.open("http://127.0.0.1:1/a", rect(800));
    drain(&mut s, &seen);
    assert_eq!(s.phase(), Phase::Live);
    s.open_tool_menu(Tool::Downloads);
    assert_eq!(s.tool_menu(), Some(&Tool::Downloads));
    assert_eq!(s.phase(), Phase::Live);
    assert_eq!(s.tool_menu_pick(0), Some((Tool::Downloads, MenuAct::Unpin)));
    assert_eq!(s.tool_menu(), None);
    // The cog's menu has no Unpin: its one row leads to the Toolbar section.
    s.open_tool_menu(Tool::Settings);
    assert_eq!(
        s.tool_menu_pick(0),
        Some((Tool::Settings, MenuAct::ToolbarSettings))
    );
    assert_eq!(s.tool_menu_pick(0), None, "closed");
    // A row past the end closes the menu and does nothing.
    s.open_tool_menu(Tool::Terminal);
    assert_eq!(s.tool_menu_pick(7), None);
    assert_eq!(s.tool_menu(), None);
    // The settings page and the tab menu end it.
    s.open_tool_menu(Tool::Terminal);
    s.toggle_settings();
    assert_eq!(s.tool_menu(), None);
    s.toggle_settings();
    s.open_tool_menu(Tool::Terminal);
    s.close_tool_menu();
    assert_eq!(s.tool_menu(), None);
    // No extension button: no tool.
    assert_eq!(s.ext_button_tool(0), None);
}

/// A shell with three tabs open, the third in front.
/// A consent store that says the camera is open.
struct OpenNow;
impl fb_win::capture_use::CaptureSource for OpenNow {
    fn in_use(&self, d: fb_win::capture_use::Device) -> bool {
        d == fb_win::capture_use::Device::Camera
    }
}

fn three() -> (Shell, FakeWeb, Seen) {
    let (mut s, fake, seen) = shell();
    s.open("http://127.0.0.1:1/a", rect(800));
    s.new_tab("http://127.0.0.1:1/b", Place::End, true);
    s.new_tab("http://127.0.0.1:1/c", Place::End, true);
    drain(&mut s, &seen);
    (s, fake, seen)
}

fn visible(fake: &FakeWeb, tab: &str) -> bool {
    fake.probe(tab).is_some_and(|p| p.visible)
}

// ---- the centered address bar (PR 13) ----

#[test]
fn ctrl_l_opens_the_centered_bar_over_the_live_page_and_its_fade_ends_with_the_keys_back() {
    let (mut s, fake, seen) = three();
    assert_eq!(s.on_key(&ctrl(vk::L), false), [UiAct::FocusOmni]);
    assert!(s.view().omni);
    assert_eq!(s.omni(), Omni::Open);
    // The bar is a window of its own over the page (`omni_window.rs`): no still, the view stays shown.
    assert_eq!(s.phase(), Phase::Live);
    drain(&mut s, &seen);
    assert_eq!(s.phase(), Phase::Live);
    assert!(!s.view().show_still && visible(&fake, "t3"));
    // Ctrl+L again: it stays open, its text selected again.
    assert_eq!(s.on_key(&ctrl(vk::L), false), [UiAct::SelectOmni]);
    assert_eq!(s.omni(), Omni::Open);
    // Escape: it fades out (its window's motion), the page live all the while...
    assert!(s.close_omni(true).is_empty());
    assert_eq!(s.omni(), Omni::Closing);
    assert!(!s.view().omni);
    assert_eq!(s.phase(), Phase::Live);
    assert!(visible(&fake, "t3"));
    // ...and at the fade's end the page takes the keys.
    assert_eq!(s.finish_omni(), [UiAct::FocusPage]);
    assert_eq!(s.omni(), Omni::Closed);
    assert_eq!(s.phase(), Phase::Live);
    assert!(visible(&fake, "t3") && !s.view().show_still);
    assert!(s.finish_omni().is_empty());
    // With no fade (Windows' animations off) the keys come back at once.
    s.open_omni();
    drain(&mut s, &seen);
    assert_eq!(s.close_omni(false), [UiAct::FocusPage]);
    assert_eq!((s.omni(), s.phase()), (Omni::Closed, Phase::Live));
    assert!(visible(&fake, "t3"));
    // Closed already: nothing.
    assert!(s.close_omni(true).is_empty());
}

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

// ---- the tab switch's slide (look G2, 9.14C) ----

/// Every page has loaded once (the fake engine says nothing of loads).
fn loaded_all(s: &mut Shell) {
    for p in s.pages.values_mut() {
        p.ready = true;
        p.loaded = 1;
        p.loading = false;
    }
}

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

#[test]
fn a_new_blank_tab_on_the_web_page_slides_in_though_its_view_is_not_ready_yet() {
    let (mut s, fake, seen) = web_ntp_shell();
    loaded_all(&mut s);
    let front = s.active().unwrap().to_string();
    let blank = on_ntp_page(&mut s, &seen, &fake);
    // Ctrl+T: the view was just made (no Ready yet), yet the switch is noted and waits for the page.
    assert_eq!(s.take_switch(), Some((front.clone(), blank.clone())));
    assert!(s.ntp_waiting(&blank));
    // The page says ready: it no longer waits, and a picture of it is wanted soon.
    s.ntp_ready(&blank);
    assert!(!s.ntp_waiting(&blank));
    // And back to the web page, and again to the page (it is ready now): both are noted.
    s.pick(&front);
    drain(&mut s, &seen);
    assert_eq!(s.take_switch(), Some((blank.clone(), front.clone())));
    s.pick(&blank);
    drain(&mut s, &seen);
    assert_eq!(s.take_switch(), Some((front, blank)));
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

#[test]
fn a_page_that_finished_loading_gets_its_picture_taken_soon_in_front_of_the_interval() {
    let (mut s, fake, _seen) = three();
    let front = s.active().expect("front").to_string();
    let t0 = Instant::now();
    // The first tick takes one (the interval had not started); the next, a second later, does not.
    s.tick(t0);
    let n = |f: &FakeWeb| {
        f.calls()
            .iter()
            .filter(|c| matches!(c, Call::Capture(..)))
            .count()
    };
    let first = n(&fake);
    s.tick(t0 + Duration::from_secs(1));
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
    s.tick(t0 + Duration::from_secs(1) + crate::thumbs::SETTLE + Duration::from_millis(10));
    assert!(
        n(&fake) > asked,
        "a load end took a picture inside the interval"
    );
}

// ---- the still drawn before the view hides (PR 15) ----

#[test]
fn the_view_hides_only_once_the_window_has_the_still_covered() {
    let (mut s, fake, seen) = three();
    fake.state.borrow_mut().still = Some(vec![9, 9]);
    s.set_quick_still(true);
    s.open_quick();
    drain_events(&mut s, &seen);
    // The still arrived: the window has it ready, the view still on top (hidden at once, the first open showed
    // the bare area until the still's first frame).
    let t = s.covering().expect("the still is made ready first");
    assert!(!s.view().show_still && s.still().0.is_some());
    assert!(visible(&fake, "t3"));
    // An older still changes nothing.
    assert!(!s.hide_behind_still(t - 1, true));
    assert!(visible(&fake, "t3"));
    // The window has it decoded and covered: the view hides.
    assert!(s.hide_behind_still(t, true));
    assert_eq!(s.phase(), Phase::Still);
    assert!(s.view().show_still && !visible(&fake, "t3"));
    assert_eq!(s.hide_log().last().map(|h| h.1), Some("covered"));
    // A second time changes nothing.
    assert!(!s.hide_behind_still(t, true));
    assert_eq!(s.hide_log().len(), 1);
}

#[test]
fn the_bar_closed_before_the_stills_frame_leaves_the_page_live() {
    let (mut s, fake, seen) = three();
    fake.state.borrow_mut().still = Some(vec![9, 9]);
    s.set_quick_still(true);
    s.open_quick();
    drain_events(&mut s, &seen);
    let t = s.covering().expect("covering");
    s.close_quick(false);
    assert_eq!(s.phase(), Phase::Live);
    assert!(visible(&fake, "t3") && !s.view().show_still);
    // The window's late turn hides nothing.
    assert!(!s.hide_behind_still(t, true));
    assert!(visible(&fake, "t3"));
}

#[test]
fn a_stills_frame_that_never_comes_hides_the_view_after_its_time_out() {
    let (mut s, fake, seen) = three();
    fake.state.borrow_mut().still = Some(vec![9, 9]);
    s.set_quick_still(true);
    s.open_quick();
    drain_events(&mut s, &seen);
    assert!(s.covering().is_some());
    let now = Instant::now();
    s.tick(now);
    assert!(s.covering().is_some() && visible(&fake, "t3"));
    assert!(s.tick(now + Duration::from_millis(COVER_TIMEOUT_MS)));
    assert_eq!(s.phase(), Phase::Still);
    assert!(!visible(&fake, "t3"));
    assert_eq!(s.hide_log().last().map(|h| h.1), Some("timeout"));
    // The window draws the page area again after this hide too, once.
    assert!(s.take_uncovered_hide());
    assert!(!s.take_uncovered_hide());
}

/// A blurred background takes the window longer: the view waits the time it asked for, then hides anyway.
#[test]
fn a_still_being_blurred_keeps_the_view_up_for_the_wait_asked() {
    let (mut s, fake, seen) = three();
    fake.state.borrow_mut().still = Some(vec![9, 9]);
    s.set_quick_still(true);
    s.open_quick();
    drain_events(&mut s, &seen);
    let t = s.covering().expect("covering");
    // An older token asks for nothing.
    s.cover_wait(t + 1, Duration::from_secs(5));
    let now = Instant::now();
    s.cover_wait(t, Duration::from_millis(900));
    s.tick(now + Duration::from_millis(COVER_TIMEOUT_MS));
    assert!(s.covering().is_some() && visible(&fake, "t3"));
    // The blur came: the window covers and hides as always.
    assert!(s.hide_behind_still(t, true));
    assert!(!visible(&fake, "t3"));
    // The next still waits the usual time again.
    s.close_quick(false);
    s.set_quick_still(true);
    s.open_quick();
    drain_events(&mut s, &seen);
    assert!(s.covering().is_some());
    assert!(s.tick(Instant::now() + Duration::from_millis(COVER_TIMEOUT_MS)));
    assert_eq!(s.hide_log().last().map(|h| h.1), Some("timeout"));
}

#[test]
fn a_still_being_blurred_hides_the_view_when_its_wait_ends() {
    let (mut s, fake, seen) = three();
    fake.state.borrow_mut().still = Some(vec![9, 9]);
    s.set_quick_still(true);
    s.open_quick();
    drain_events(&mut s, &seen);
    let t = s.covering().expect("covering");
    s.cover_wait(t, Duration::from_millis(900));
    assert!(s.tick(Instant::now() + Duration::from_millis(900)));
    assert!(!visible(&fake, "t3"));
    assert_eq!(s.hide_log().last().map(|h| h.1), Some("timeout"));
}

#[test]
fn another_tab_in_front_while_the_still_is_drawn_starts_over() {
    let (mut s, fake, seen) = three();
    fake.state.borrow_mut().still = Some(vec![9, 9]);
    s.set_quick_still(true);
    s.open_quick();
    drain_events(&mut s, &seen);
    let t = s.covering().expect("covering");
    s.close_quick(false);
    s.pick("t1");
    drain(&mut s, &seen);
    assert!(!s.hide_behind_still(t, true));
    assert_eq!(s.phase(), Phase::Live);
    assert!(visible(&fake, "t1"));
}

#[test]
fn ctrl_l_again_keeps_the_text_typed_its_list_and_the_row_picked() {
    let (mut s, _, seen) = three();
    s.set_clock(clock);
    s.open_omni();
    drain(&mut s, &seen);
    s.address_typed("127.0.0.1 /a");
    let (token, _) = last_read(&mut s);
    s.on_store(
        token,
        fb_store::Answer::Suggest(vec![fb_store::Suggestion {
            url: "http://127.0.0.1:1/a/more".into(),
            title: "A".into(),
            visits: 3,
            bookmarked: false,
            score: 1.0,
        }]),
    );
    s.suggest_move(1);
    s.suggest_move(1);
    let before = s.records();
    assert_eq!(before.suggest_selected, Some(1));
    // Only selects the field's text again: no reset to the page's address, so the list and the row stay.
    assert_eq!(s.on_key(&ctrl(vk::L), false), [UiAct::SelectOmni]);
    assert_eq!(s.omni(), Omni::Open);
    let after = s.records();
    assert_eq!(after.tab_hits, before.tab_hits);
    assert_eq!(after.suggestions, before.suggestions);
    assert_eq!(after.suggest_selected, Some(1));
}

#[test]
fn the_keys_go_to_what_is_in_front_once_the_bar_is_gone() {
    let (mut s, _, seen) = three();
    // Over the history page: its search field takes them, not the hidden page.
    assert_eq!(s.on_key(&ctrl(vk::H), false), [UiAct::FocusHistory]);
    assert_eq!(s.on_key(&ctrl(vk::L), false), [UiAct::FocusOmni]);
    drain(&mut s, &seen);
    assert_eq!(s.close_omni(false), [UiAct::FocusHistory]);
    assert!(s.library().history_open());
    // At the end of a fade too.
    s.open_omni();
    drain(&mut s, &seen);
    s.close_omni(true);
    assert_eq!(s.finish_omni(), [UiAct::FocusHistory]);
    // A blank tab: the toolbar field takes them.
    assert_eq!(s.on_key(&ctrl(vk::T), false), [UiAct::FocusAddress]);
    drain(&mut s, &seen);
    s.open_omni();
    drain(&mut s, &seen);
    assert_eq!(s.close_omni(false), [UiAct::FocusAddress]);
}

#[test]
fn a_reopen_during_the_fade_keeps_the_bar_and_the_stale_fade_end_does_nothing() {
    let (mut s, fake, seen) = three();
    s.open_omni();
    drain(&mut s, &seen);
    s.close_omni(true);
    assert_eq!(s.open_omni(), [UiAct::FocusOmni]);
    assert!(s.finish_omni().is_empty());
    assert_eq!(s.omni(), Omni::Open);
    assert_eq!(s.phase(), Phase::Live);
    assert!(visible(&fake, "t3"));
}

#[test]
fn enter_in_the_centered_bar_goes_there_and_a_refused_text_keeps_it_open() {
    let (mut s, fake, seen) = three();
    s.open_omni();
    drain(&mut s, &seen);
    assert!(s.submit_omni("javascript:alert(1)", true).is_empty());
    assert_eq!(s.omni(), Omni::Open);
    assert!(s.submit_omni("127.0.0.1:1/x", true).is_empty());
    assert_eq!(
        navigations(&fake).last().map(String::as_str),
        Some("http://127.0.0.1:1/x")
    );
    assert_eq!(s.omni(), Omni::Closing);
    assert_eq!(s.finish_omni(), [UiAct::FocusPage]);
    assert_eq!(s.phase(), Phase::Live);
    // Not open: Enter does nothing there.
    assert!(s.submit_omni("127.0.0.1:1/y", true).is_empty());
}

#[test]
fn the_centered_bar_opens_on_the_recent_pages_and_goes_back_to_them_when_emptied() {
    let (mut s, fake, seen) = three();
    s.set_clock(clock);
    s.take_store_ops();
    let front = s.page().url.clone();
    s.open_omni();
    drain(&mut s, &seen);
    let (token, read) = last_read(&mut s);
    assert_eq!(
        read,
        Read::History {
            text: String::new(),
            limit: crate::library::RECENT_ASK
        }
    );
    let entry = |u: &str| fb_store::HistoryEntry {
        url: u.into(),
        title: u.into(),
        visits: 1,
        last_visit: 1,
    };
    s.on_store(
        token,
        fb_store::Answer::History(vec![entry(&front), entry("http://127.0.0.1:1/old")]),
    );
    // The page in front is left out; the row is offered under "Recent".
    let r = s.records();
    assert_eq!(r.recent_rows, Some(1));
    assert_eq!(r.suggestions.len(), 1);
    assert_eq!(r.suggestions[0].url, "http://127.0.0.1:1/old");
    // Down and Enter open it.
    s.suggest_move(1);
    s.submit_omni(&front, false);
    assert_eq!(
        navigations(&fake).last().map(String::as_str),
        Some("http://127.0.0.1:1/old")
    );
    // Typed text then an emptied field: the recent pages are asked for again.
    s.open_omni();
    s.address_typed("x");
    assert!(matches!(last_read(&mut s).1, Read::Suggest { .. }));
    s.address_typed("");
    assert!(matches!(last_read(&mut s).1, Read::History { .. }));
    // The toolbar's own field (no centered bar) gets no recent pages.
    s.close_omni(false);
    s.address_typed("");
    assert!(s.take_store_ops().is_empty());
    assert_eq!(s.records().recent_rows, None);
}

#[test]
fn the_centered_bar_offers_the_open_tabs_first_and_switches_to_one() {
    let (mut s, fake, seen) = three();
    s.set_clock(clock);
    s.open_omni();
    drain(&mut s, &seen);
    // Every tab but the one in front whose address holds the words.
    s.address_typed("127.0.0.1 /a");
    let r = s.records();
    assert_eq!(
        r.tab_hits.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(),
        ["t1"]
    );
    // The list shows before the store answers; the store's rows come after the tab's.
    assert!(s.library().suggesting());
    let (token, _) = last_read(&mut s);
    s.on_store(
        token,
        fb_store::Answer::Suggest(vec![fb_store::Suggestion {
            url: "http://127.0.0.1:1/a/more".into(),
            title: "A".into(),
            visits: 3,
            bookmarked: false,
            score: 1.0,
        }]),
    );
    assert_eq!(s.records().tab_hits.len(), 1);
    assert_eq!(s.records().suggestions.len(), 1);
    // Down picks the tab's row; Enter brings that tab to the front (no new load, no new tab).
    s.suggest_move(1);
    assert_eq!(s.records().suggest_selected, Some(0));
    let loads = navigations(&fake).len();
    assert_eq!(s.submit_omni("127.0.0.1 /a", true), [UiAct::FocusPage]);
    assert_eq!(s.active(), Some("t1"));
    assert_eq!(s.tabs().len(), 3);
    assert_eq!(navigations(&fake).len(), loads);
    // The bar is gone at once and the tab's page is live.
    assert_eq!((s.omni(), s.phase()), (Omni::Closed, Phase::Live));
    assert!(visible(&fake, "t1") && !visible(&fake, "t3"));
    // A click on a record's row (after the tabs') opens its address in the tab in front.
    s.open_omni();
    drain(&mut s, &seen);
    s.address_typed("127.0.0.1 /b");
    let (token, _) = last_read(&mut s);
    s.on_store(
        token,
        fb_store::Answer::Suggest(vec![fb_store::Suggestion {
            url: "http://127.0.0.1:1/z".into(),
            title: "Z".into(),
            visits: 1,
            bookmarked: false,
            score: 1.0,
        }]),
    );
    assert_eq!(s.records().tab_hits.len(), 1);
    assert!(s.pick_omni(1, false).contains(&UiAct::FocusPage));
    assert_eq!(s.active(), Some("t1"));
    assert_eq!(
        navigations(&fake).last().map(String::as_str),
        Some("http://127.0.0.1:1/z")
    );
    assert_eq!((s.omni(), s.phase()), (Omni::Closed, Phase::Live));
}

#[test]
fn the_toolbar_fields_list_has_no_open_tabs() {
    let (mut s, _, seen) = three();
    drain(&mut s, &seen);
    s.address_typed("127.0.0.1 /a");
    assert!(s.records().tab_hits.is_empty());
    assert_eq!(s.omni(), Omni::Closed);
}

#[test]
fn another_chord_from_the_centered_bar_closes_it_at_once() {
    let (mut s, fake, seen) = three();
    s.open_omni();
    drain(&mut s, &seen);
    // A reload: the bar goes, the page is live and takes the keys.
    assert_eq!(s.on_key(&ctrl(vk::R), false), [UiAct::FocusPage]);
    assert_eq!((s.omni(), s.phase()), (Omni::Closed, Phase::Live));
    assert!(visible(&fake, "t3"));
    // Ctrl+T: the new tab's field takes the keys (inline, not the centered bar).
    s.open_omni();
    drain(&mut s, &seen);
    assert_eq!(s.on_key(&ctrl(vk::T), false), [UiAct::FocusAddress]);
    assert_eq!(s.omni(), Omni::Closed);
    assert_eq!(s.tabs().len(), 4);
    // Ctrl+H: the history tab comes to the front (2026-12-12), its page live: nothing to cover.
    s.open_omni();
    drain(&mut s, &seen);
    assert_eq!(s.on_key(&ctrl(vk::H), false), [UiAct::FocusHistory]);
    assert_eq!(s.omni(), Omni::Closed);
    assert!(s.library().history_open());
    assert_eq!(s.phase(), Phase::Live);
    assert_eq!(s.app_page_of(s.active().unwrap()), Some(AppPage::History));
}

/// Max, 2026-12-18: no list of pages or bookmarks may show on Ctrl+T, not even when the store answers late.
#[test]
fn ctrl_t_shows_no_list_from_any_tab_and_a_late_answer_opens_none() {
    for web_ntp in [false, true] {
        let (mut s, _fake, seen) = records();
        if web_ntp {
            s.serve_ntp(Path::new("C:/profile/ntp"));
        }
        s.open("http://127.0.0.1:1/a", rect(800));
        drain(&mut s, &seen);
        let old = |s: &mut Shell, token| {
            s.on_store(
                token,
                fb_store::Answer::History(vec![fb_store::HistoryEntry {
                    url: "http://127.0.0.1:1/old".into(),
                    title: "old".into(),
                    visits: 1,
                    last_visit: 1,
                }]),
            );
        };
        // From a web page, then from the new tab it made, then from Settings.
        for from in ["web page", "new tab", "settings"] {
            if from == "settings" {
                s.toggle_settings();
                drain(&mut s, &seen);
            }
            assert_eq!(s.on_key(&ctrl(vk::T), false), [UiAct::FocusAddress]);
            assert!(s.records().suggestions.is_empty(), "{from}");
            drain(&mut s, &seen);
            assert!(s.records().suggestions.is_empty(), "{from}, drained");
        }
        // The centered bar's recent pages are still on their way when Ctrl+T comes: they open nothing.
        s.take_store_ops();
        s.open_omni();
        let (token, _) = last_read(&mut s);
        s.on_key(&ctrl(vk::T), false);
        old(&mut s, token);
        drain(&mut s, &seen);
        assert!(s.records().suggestions.is_empty(), "late answer");
        // The same with the list already up.
        s.open_omni();
        let (token, _) = last_read(&mut s);
        old(&mut s, token);
        assert!(!s.records().suggestions.is_empty());
        s.on_key(&ctrl(vk::T), false);
        assert!(s.records().suggestions.is_empty(), "list up");
    }
}

#[test]
fn open_makes_one_visible_view_at_the_page_area() {
    let (mut s, fake, seen) = shell();
    s.open("http://127.0.0.1:1/", rect(800));
    assert_eq!(fake.controllers(), 1);
    let p = fake.probe("t1").expect("a view");
    assert_eq!((p.bounds, p.visible), (rect(800), true));
    drain(&mut s, &seen);
    assert!(s.page().ready);
    assert_eq!(s.active(), Some("t1"));
}

#[test]
fn only_the_front_tab_is_visible() {
    let (mut s, fake, _) = three();
    assert_eq!(fake.controllers(), 3);
    assert!(!visible(&fake, "t1") && !visible(&fake, "t2") && visible(&fake, "t3"));
    s.pick("t1");
    assert!(visible(&fake, "t1") && !visible(&fake, "t2") && !visible(&fake, "t3"));
    // A tab opened in the background stays hidden.
    let bg = s.new_tab("http://127.0.0.1:1/d", Place::End, false);
    assert!(!visible(&fake, &bg));
    assert_eq!(s.active(), Some("t1"));
}

#[test]
fn open_switch_close_keeps_the_order_and_the_front() {
    let (mut s, fake, _) = three();
    assert_eq!(order(&s), ["t1", "t2", "t3"]);
    s.pick("t2");
    assert_eq!(s.active(), Some("t2"));
    s.close_index(1);
    assert_eq!(order(&s), ["t1", "t3"]);
    // The right neighbour takes the front.
    assert_eq!(s.active(), Some("t3"));
    assert!(visible(&fake, "t3"));
    assert!(fake.probe("t2").is_none());
    assert_eq!(fake.controllers(), 2);
    // Closing a tab behind changes nothing in front.
    s.close_tab("t1");
    assert_eq!(s.active(), Some("t3"));
    assert_eq!(s.view().rows.len(), 1);
}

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

/// A shell that serves the new tab as a web page (look N1), with one web tab open.
fn web_ntp_shell() -> (Shell, FakeWeb, Seen) {
    let (mut s, fake, seen) = shell();
    s.serve_ntp(Path::new("C:/profile/ntp"));
    s.open("http://127.0.0.1:1/a", rect(800));
    drain(&mut s, &seen);
    (s, fake, seen)
}

fn on_ntp_page(s: &mut Shell, seen: &Seen, fake: &FakeWeb) -> String {
    s.new_blank_tab();
    drain(s, seen);
    let blank = s.active().unwrap().to_string();
    s.on_event(WebEvent::Url {
        tab: blank.clone(),
        url: crate::ntp_page::URL.to_string(),
    });
    let _ = fake;
    blank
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

#[test]
fn closing_the_last_tab_opens_a_fresh_one() {
    let (mut s, fake, _) = shell();
    s.open("http://127.0.0.1:1/a", rect(800));
    let acts = s.close_tab("t1");
    assert_eq!(acts, vec![UiAct::FocusAddress]);
    assert_eq!(order(&s), ["t2"]);
    assert_eq!(s.active(), Some("t2"));
    assert_eq!(fake.controllers(), 1);
    // The blank tab shows the new tab page: its view stays hidden.
    assert!(!visible(&fake, "t2"));
    assert!(s.view().newtab);
    assert_eq!(s.page().url, START_PAGE);
    assert_eq!(s.view().address, "");
}

#[test]
fn a_hidden_tab_is_placed_when_it_comes_to_the_front() {
    let (mut s, fake, _) = three();
    s.place(rect(640));
    assert_eq!(fake.probe("t3").unwrap().bounds, rect(640));
    // Hidden tabs are not moved until they show.
    assert_eq!(fake.probe("t1").unwrap().bounds, rect(800));
    s.pick("t1");
    assert_eq!(fake.probe("t1").unwrap().bounds, rect(640));
    // The same place again is not sent twice.
    let before = fake.calls().len();
    s.place(rect(640));
    assert_eq!(fake.calls().len(), before);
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
    s.tick(Instant::now());
    drain(&mut s, &seen);
    // Opening the tabs left t1 and t2 (their pictures were asked for before the still was set).
    let base = asks(&fake).len();
    s.on_key(&ctrl(vk::TAB), false);
    assert_eq!(
        s.walk_view(),
        Some((order(&s).iter().rev().cloned().collect(), 1))
    );
    // t3 was left; a second step passes through t2 and asks for nothing more.
    s.on_key(&ctrl(vk::TAB), true);
    assert_eq!(s.walk_view().unwrap().1, 2);
    assert_eq!(asks(&fake).len(), base + 1);
    assert_eq!(asks(&fake)[base].0, "t3");
    s.ctrl_released();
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
    assert_eq!(s.active(), Some("t3"));
    assert!(s.walking());
    s.on_key(&ctrl(vk::TAB), true);
    assert_eq!(s.active(), Some("t2"));
    s.ctrl_released();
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

#[test]
fn the_bar_shows_the_front_tabs_state() {
    let (mut s, _, _) = three();
    s.on_event(WebEvent::Loading {
        tab: "t3".into(),
        url: "https://a.example/".into(),
        nav: 1,
    });
    s.on_event(WebEvent::Url {
        tab: "t3".into(),
        url: "https://a.example/".into(),
    });
    s.on_event(WebEvent::History {
        tab: "t3".into(),
        can_back: true,
        can_forward: false,
    });
    s.on_event(WebEvent::Title {
        tab: "t3".into(),
        title: "A".into(),
    });
    let v = s.view();
    assert!(v.loading && v.can_back && !v.can_forward);
    assert_eq!(v.security, Security::Secure);
    assert_eq!(v.address, "https://a.example/");
    assert_eq!(v.window_title, "A");
    assert_eq!(v.rows[2].title, "A");
    assert!(v.rows[2].loading && v.rows[2].active);
    s.on_event(loaded_in("t3", "https://a.example/"));
    assert!(!s.view().loading);
    // Another tab's events never show in the bar.
    s.on_event(WebEvent::Title {
        tab: "t1".into(),
        title: "Other".into(),
    });
    assert_eq!(s.view().window_title, "A");
    assert_eq!(s.view().rows[0].title, "Other");
    assert_eq!(Security::of("http://x/"), Security::Plain);
    assert_eq!(Security::of("about:blank"), Security::None);
}

#[test]
fn a_row_without_a_title_shows_its_address_or_new_tab() {
    let mut p = PageState {
        url: START_PAGE.into(),
        ..PageState::default()
    };
    assert_eq!(tab_title(&p), "New tab");
    p.url = "http://a/".into();
    assert_eq!(tab_title(&p), "http://a/");
    p.title = "T".into();
    assert_eq!(tab_title(&p), "T");
}

#[test]
fn a_pages_popup_opens_as_a_tab_beside_it() {
    let (mut s, fake, _) = three();
    s.pick("t1");
    s.on_event(WebEvent::NewTab {
        tab: "t1".into(),
        url: "http://127.0.0.1:1/popup".into(),
    });
    assert_eq!(order(&s), ["t1", "t4", "t2", "t3"]);
    assert_eq!(s.active(), Some("t4"));
    assert!(visible(&fake, "t4") && !visible(&fake, "t1"));
    assert_eq!(
        fake.view(&Slot::page("t4")).unwrap().url,
        "http://127.0.0.1:1/popup"
    );
    assert_eq!(s.page_of("t1").unwrap().opened, 1);
}

#[test]
fn a_favicon_is_kept_per_tab_and_counted() {
    let (mut s, _, _) = three();
    s.on_event(WebEvent::Favicon {
        tab: "t2".into(),
        url: "https://a.example/".into(),
        png: Some(vec![1, 2, 3]),
    });
    s.on_event(WebEvent::Favicon {
        tab: "t2".into(),
        url: "https://a.example/".into(),
        png: Some(vec![1, 2, 3]),
    });
    let v = s.view();
    assert!(v.rows[1].has_favicon && !v.rows[0].has_favicon);
    assert_eq!(v.rows[1].favicon_gen, 1);
    // A closed tab's late event is dropped.
    s.close_tab("t2");
    s.on_event(WebEvent::Favicon {
        tab: "t2".into(),
        url: String::new(),
        png: None,
    });
    assert!(s.page_of("t2").is_none());
}

#[test]
fn a_late_favicon_keeps_the_site_it_was_seen_on() {
    let (mut s, _, _) = three();
    // The tab went on to site B; the icon read on site A arrives only now.
    s.on_event(WebEvent::Url {
        tab: "t2".into(),
        url: "https://b.example/".into(),
    });
    s.on_event(WebEvent::Favicon {
        tab: "t2".into(),
        url: "https://a.example/".into(),
        png: Some(vec![1, 2, 3]),
    });
    let p = s.page_of("t2").unwrap();
    assert_eq!(p.url, "https://b.example/");
    assert_eq!(p.favicon_url, "https://a.example/");
    // The same bytes seen on another site are a change: that site gets them.
    let before = p.favicon_gen;
    s.on_event(WebEvent::Favicon {
        tab: "t2".into(),
        url: "https://b.example/".into(),
        png: Some(vec![1, 2, 3]),
    });
    assert_eq!(s.page_of("t2").unwrap().favicon_gen, before + 1);
    // Another page of the same site with the same bytes changes nothing.
    s.on_event(WebEvent::Favicon {
        tab: "t2".into(),
        url: "https://b.example/other".into(),
        png: Some(vec![1, 2, 3]),
    });
    assert_eq!(s.page_of("t2").unwrap().favicon_gen, before + 1);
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

#[test]
fn a_drag_in_the_sidebar_reorders_inside_the_group() {
    let (mut s, _, _) = three();
    let pitch = f64::from(fb_tabs::sidebar::ROW_PITCH);
    let top = 50.0;
    // Press t1 (row 0), carry it below t3's middle, let go.
    s.drag_press(0, top + 5.0, top);
    assert_eq!(s.active(), Some("t1"));
    s.drag_move(top + 5.0 + 2.0 * pitch + 2.0);
    assert!(s.dragging());
    assert!(s.view().rows[0].offset > 0.0);
    s.drag_release();
    assert_eq!(order(&s), ["t2", "t3", "t1"]);
    assert!(!s.dragging());
    // A press without a move is a pick only.
    s.drag_press(0, top + 5.0, top);
    s.drag_release();
    assert_eq!(order(&s), ["t2", "t3", "t1"]);
    assert_eq!(s.active(), Some("t2"));
    // A pinned tab stays among the pinned ones.
    s.toggle_pin("t1");
    assert_eq!(order(&s), ["t1", "t2", "t3"]);
    s.drag_press(2, top + 2.0 * pitch + 5.0, top);
    s.drag_move(top - 100.0);
    s.drag_release();
    assert_eq!(order(&s), ["t1", "t3", "t2"]);
}

/// Audit 2026-12-07, finding 20: a carry whose press is cancelled (the grab lost mid-drag) ends with nothing moved,
/// so the sidebar is not left carrying; a later release does nothing.
#[test]
fn a_cancelled_press_ends_the_carry_where_it_began() {
    let (mut s, _, _) = three();
    let pitch = f64::from(fb_tabs::sidebar::ROW_PITCH);
    let top = 50.0;
    s.drag_press(0, top + 5.0, top);
    s.drag_move(top + 5.0 + 2.0 * pitch + 2.0);
    assert!(s.dragging());
    s.drag_cancel();
    assert!(!s.dragging(), "the carry ended");
    assert!(
        s.view().rows.iter().all(|r| r.offset.abs() < 1e-6),
        "no row is moved"
    );
    s.drag_release();
    assert_eq!(order(&s), ["t1", "t2", "t3"]);
}

/// Audit 2026-12-06, 46: a tab that opens or closes while another is carried cancels the carry: its slot was
/// counted in the old list, so it landed one place off, and the wrong rows slid.
#[test]
fn a_tab_that_opens_or_closes_during_a_carry_cancels_it() {
    let (mut s, _, _) = three();
    let pitch = f64::from(fb_tabs::sidebar::ROW_PITCH);
    let top = 50.0;
    // Carry t1 below t3; a page opens a tab meanwhile.
    s.drag_press(0, top + 5.0, top);
    s.drag_move(top + 5.0 + 2.0 * pitch + 2.0);
    assert!(s.dragging());
    s.open_handed("http://127.0.0.1:1/new");
    assert!(
        s.view().rows.iter().all(|r| r.offset == 0.0),
        "no row slides"
    );
    s.drag_release();
    assert_eq!(order(&s), ["t1", "t2", "t3", "t4"], "nothing moved");
    assert!(!s.dragging());
    // A tab closes during a carry: the same.
    s.drag_press(0, top + 5.0, top);
    s.drag_move(top + 5.0 + 2.0 * pitch + 2.0);
    assert!(s.dragging());
    s.close_tab("t4");
    s.drag_move(top + 5.0 + 2.0 * pitch + 4.0);
    assert!(!s.dragging(), "a move after the change ends the carry");
    s.drag_release();
    assert_eq!(order(&s), ["t1", "t2", "t3"]);
    // With the list unchanged a carry still lands.
    s.drag_press(0, top + 5.0, top);
    s.drag_move(top + 5.0 + 2.0 * pitch + 2.0);
    s.drag_release();
    assert_eq!(order(&s), ["t2", "t3", "t1"]);
}

/// An overlay that hides the page behind its still (the quick message bar with a blurred background), asked for
/// at `now`. The menus are windows of their own and cover nothing.
fn cover(s: &mut Shell, now: Instant) {
    s.quick_still = true;
    s.quick = Omni::Open;
    s.follow_overlay(now);
}

fn uncover(s: &mut Shell) {
    s.quick = Omni::Closed;
    s.follow_overlay(Instant::now());
}

/// Max, 2026-12-18: a right click on a tab stopped the page's animation. No menu hides the page or takes a
/// still, and another menu takes the place of the open one.
#[test]
fn a_menu_leaves_the_page_live() {
    let (mut s, fake, seen) = three();
    fake.state.borrow_mut().still = Some(vec![9, 9]);
    s.open_menu("t3", Instant::now());
    assert_eq!(s.view().menu, Some(2));
    drain(&mut s, &seen);
    assert_eq!(s.phase(), Phase::Live);
    assert!(visible(&fake, "t3") && !s.view().show_still);
    // A right click on another row in the same gesture.
    s.open_menu("t1", Instant::now());
    assert_eq!(s.view().menu, Some(0));
    s.open_tool_menu(crate::toolbar::Tool::Downloads);
    assert_eq!(s.view().menu, None, "one menu at a time");
    assert_eq!(s.phase(), Phase::Live);
    assert!(visible(&fake, "t3") && s.still().0.is_none());
}

#[test]
fn an_overlay_covers_the_page_with_its_still_and_gives_it_back() {
    let (mut s, fake, seen) = three();
    fake.state.borrow_mut().still = Some(vec![9, 9]);
    let now = Instant::now();
    cover(&mut s, now);
    // The still is asked for while the page still shows.
    assert!(matches!(s.phase(), Phase::Capturing(_)));
    assert!(visible(&fake, "t3"));
    drain(&mut s, &seen);
    assert_eq!(s.phase(), Phase::Still);
    assert!(!visible(&fake, "t3"));
    assert_eq!(s.still().0, Some(&[9u8, 9][..]));
    assert!(s.view().show_still);
    uncover(&mut s);
    assert_eq!(s.phase(), Phase::Live);
    assert!(visible(&fake, "t3"));
    assert!(s.still().0.is_none());
    assert!(!s.view().show_still);
}

#[test]
fn a_new_front_tab_shows_its_page_live() {
    // PR 23: a tooltip is no overlay (it has a window of its own), so nothing a tooltip does reaches the shell.
    // Closing the tab in front, a new tab and a key that switches leave the page in front live and shown.
    let (mut s, fake, seen) = three();
    s.close_tab("t3");
    assert_eq!(s.phase(), Phase::Live);
    assert!(visible(&fake, "t2"));
    assert!(!s.view().show_still);
    s.new_blank_tab();
    drain(&mut s, &seen);
    assert_eq!(s.phase(), Phase::Live);
    let front = s.active().unwrap().to_string();
    assert!(!visible(&fake, &front));
    assert!(s.view().newtab);
    s.on_key(&ctrl(vk::KEY_1), false);
    assert_eq!(s.phase(), Phase::Live);
    // Coming from the new tab page, the view shows once the window drew the page area without it.
    assert!(s.take_reveal_request());
    s.reveal();
    assert!(visible(&fake, "t1"));
    assert!(s.hide_log().is_empty(), "no view hid behind a still");
}

#[test]
fn the_page_brought_to_the_front_by_a_key_or_a_pop_up_takes_the_keys() {
    let (mut s, _, seen) = three();
    // A page tab by key: the page takes the keys; a blank one by key: the address field.
    assert_eq!(s.on_key(&ctrl(vk::KEY_1), false), vec![UiAct::FocusPage]);
    s.on_key(&ctrl(vk::T), false);
    drain(&mut s, &seen);
    assert_eq!(s.on_key(&ctrl(vk::KEY_1), false), vec![UiAct::FocusPage]);
    assert_eq!(s.on_key(&ctrl(vk::KEY_9), false), vec![UiAct::FocusAddress]);
    assert_eq!(s.on_key(&ctrl(vk::PRIOR), false), vec![UiAct::FocusPage]);
    assert_eq!(s.on_key(&ctrl(vk::TAB), false), vec![UiAct::FocusAddress]);
    s.ctrl_released();
    // A jump to the tab already in front changes nothing.
    assert!(s.on_key(&ctrl(vk::KEY_9), false).is_empty());
    // A pop-up's tab: the address field lets the keys go now, the page takes them once its view exists.
    s.pick("t1");
    let acts = s.on_event(WebEvent::NewTab {
        tab: "t1".into(),
        url: "http://127.0.0.1:1/popup".into(),
    });
    assert_eq!(acts, vec![UiAct::FocusPage]);
    let tab = s.active().unwrap().to_string();
    let ready = seen.lock().unwrap().drain(..).collect::<Vec<_>>();
    let acts: Vec<UiAct> = ready.into_iter().flat_map(|e| s.on_event(e)).collect();
    assert_eq!(acts, vec![UiAct::FocusPage]);
    // Only once: a second Ready (a view made again) does not take the keys.
    assert!(s.on_event(WebEvent::Ready { tab }).is_empty());
}

#[test]
fn the_first_page_takes_the_keys_once_its_view_exists() {
    let (mut s, _, seen) = shell();
    s.open("http://127.0.0.1:1/a", rect(800));
    let acts: Vec<UiAct> = seen
        .lock()
        .unwrap()
        .drain(..)
        .collect::<Vec<_>>()
        .into_iter()
        .flat_map(|e| s.on_event(e))
        .collect();
    assert_eq!(acts, vec![UiAct::FocusPage]);
    // A blank start page gives the address field the keys.
    let (mut s, _, seen) = shell();
    s.open(START_PAGE, rect(800));
    let acts: Vec<UiAct> = seen
        .lock()
        .unwrap()
        .drain(..)
        .collect::<Vec<_>>()
        .into_iter()
        .flat_map(|e| s.on_event(e))
        .collect();
    assert_eq!(acts, vec![UiAct::FocusAddress]);
}

#[test]
fn a_refused_certificate_is_never_shown_as_secure() {
    let (mut s, _, seen) = shell();
    s.open("https://bad.example/", rect(800));
    drain(&mut s, &seen);
    s.on_event(WebEvent::Url {
        tab: "t1".into(),
        url: "https://bad.example/".into(),
    });
    assert_eq!(s.view().security, Security::Secure);
    s.on_event(WebEvent::Note {
        tab: "t1".into(),
        note: fb_web::WebNote::new(fb_web::NoteKind::Cert, "https://bad.example/x", ""),
    });
    assert_eq!(s.view().security, Security::Broken);
    assert_eq!(Security::Broken.word(), "broken");
    // Another tab on the same site: the engine's exception holds there too, so no lock either.
    let t2 = s.new_tab("https://bad.example/other", Place::End, true);
    drain(&mut s, &seen);
    assert_eq!(s.active(), Some(t2.as_str()));
    assert_eq!(s.view().security, Security::Broken);
    s.pick("t1");
    // Another site in the same tab is not marked.
    s.on_event(WebEvent::Url {
        tab: "t1".into(),
        url: "https://good.example/".into(),
    });
    assert_eq!(s.view().security, Security::Secure);
}

#[test]
fn a_navigation_that_did_not_happen_puts_the_pages_address_back() {
    let (mut s, _, seen) = shell();
    let page = "http://127.0.0.1:1/a";
    s.open(page, rect(800));
    drain(&mut s, &seen);
    s.on_event(WebEvent::Url {
        tab: "t1".into(),
        url: page.into(),
    });
    let failed = |nav| WebEvent::Loaded {
        tab: "t1".into(),
        url: page.into(),
        ok: false,
        status: "cannot-connect".into(),
        nav,
    };
    // A typed https address that fails to load: the bar shows the page again, with no lock.
    assert!(s.submit_address("https://unreachable.example/"));
    assert_eq!(s.view().security, Security::Secure);
    s.on_event(WebEvent::Loading {
        tab: "t1".into(),
        url: "https://unreachable.example/".into(),
        nav: 5,
    });
    s.on_event(failed(5));
    assert_eq!(s.view().address, page);
    assert_eq!(s.view().security, Security::Plain);
    // An older navigation's failure does not undo a newer one under way.
    s.submit_address("https://next.example/");
    s.on_event(WebEvent::Loading {
        tab: "t1".into(),
        url: "https://next.example/".into(),
        nav: 6,
    });
    s.on_event(failed(5));
    assert_eq!(s.view().address, "https://next.example/");
    // A refused navigation and a download put the address back too.
    s.on_event(WebEvent::Refused {
        tab: "t1".into(),
        url: "https://next.example/".into(),
    });
    assert_eq!(s.view().address, page);
    s.submit_address("https://files.example/a.zip");
    s.on_event(WebEvent::Download {
        tab: "t1".into(),
        id: 1,
        file: "a.zip".into(),
        host: "files.example".into(),
        url: "https://files.example/a.zip".into(),
    });
    assert_eq!(s.view().address, page);
}

#[test]
fn a_still_that_never_comes_is_given_up_on() {
    let (mut s, fake, _) = three();
    fake.state.borrow_mut().still_silent = true;
    let now = Instant::now();
    cover(&mut s, now);
    assert!(!s.tick(now));
    assert!(visible(&fake, "t3"));
    assert!(s.tick(now + Duration::from_millis(CAPTURE_TIMEOUT_MS)));
    assert_eq!(s.phase(), Phase::Still);
    assert!(!visible(&fake, "t3"));
    assert!(s.still().0.is_none());
    uncover(&mut s);
    assert!(visible(&fake, "t3"));
}

/// PR 23, Max's 4K screen: a still that takes longer than the old 250 ms time-out is late, not lost. The page
/// stays shown until it comes (never the bare page area), then hides behind it as usual.
#[test]
fn a_late_still_keeps_the_page_shown_until_it_comes() {
    let (mut s, fake, seen) = three();
    fake.state.borrow_mut().still = Some(vec![9, 9]);
    s.hold_stills(400);
    let now = Instant::now();
    cover(&mut s, now);
    drain(&mut s, &seen);
    assert!(matches!(s.phase(), Phase::Capturing(_)), "held back");
    s.tick(now + Duration::from_millis(CAPTURE_LATE_MS + 50));
    assert!(
        matches!(s.phase(), Phase::Capturing(_)),
        "late, still waited for"
    );
    assert!(
        visible(&fake, "t3"),
        "the page stays shown while it is late"
    );
    assert!(s.hide_log().is_empty());
    // It comes: decoded under the shown view, then the view hides behind it.
    assert!(s.tick(now + Duration::from_millis(1000)));
    let t = s.covering().expect("the late still is taken");
    assert!(s.hide_behind_still(t, true));
    assert!(!visible(&fake, "t3"));
    let hides: Vec<&str> = s.hide_log().iter().map(|h| h.1).collect();
    assert_eq!(hides, vec!["covered"]);
    assert_eq!(s.still_times().len(), 1);
    assert!(s.still_times()[0].1.is_some());
    uncover(&mut s);
    assert!(visible(&fake, "t3"));
    const {
        assert!(
            CAPTURE_TIMEOUT_MS >= 1000 && CAPTURE_LATE_MS < CAPTURE_TIMEOUT_MS,
            "a slow still is waited for"
        )
    };
}

#[test]
fn a_menu_row_closes_the_menu_then_acts() {
    let (mut s, fake, seen) = three();
    s.open_menu("t1", Instant::now());
    drain(&mut s, &seen);
    s.menu_pick(MenuItem::Pin);
    assert!(s.menu_tab().is_none());
    assert!(visible(&fake, "t3"));
    assert!(s.tabs().get("t1").unwrap().pinned);
    s.open_menu("t2", Instant::now());
    s.menu_pick(MenuItem::Close);
    assert_eq!(order(&s), ["t1", "t3"]);
    s.open_menu("t3", Instant::now());
    s.menu_pick(MenuItem::Reload);
    assert!(fake.calls().contains(&Call::Go("t3".into(), Nav::Reload)));
    s.open_menu("t3", Instant::now());
    assert_eq!(s.menu_pick(MenuItem::NewTab), vec![UiAct::FocusAddress]);
    assert_eq!(s.tabs().len(), 3);
    assert_eq!(MenuItem::of_index(3), Some(MenuItem::Close));
    assert_eq!(MenuItem::of_index(6), None);
}

// ---- site permissions (look pick 16A) ----

const ORIGIN: &str = "http://127.0.0.1:1";

fn ask(s: &mut Shell, tab: &str, id: u64, kind: fb_web::PermissionKind) {
    s.on_event(WebEvent::Permission {
        tab: tab.into(),
        id,
        kind,
        origin: ORIGIN.into(),
    });
}

fn answered(fake: &FakeWeb) -> Vec<(u64, bool)> {
    fake.calls()
        .iter()
        .filter_map(|c| match c {
            Call::Permission(id, allow) => Some((*id, *allow)),
            _ => None,
        })
        .collect()
}

#[test]
fn a_click_right_after_the_drawer_shows_a_question_does_not_answer_it() {
    use fb_web::PermissionKind::Camera;
    let (mut s, fake, _) = three();
    s.on_store(PERMISSIONS_TOKEN, fb_store::Answer::Permissions(Vec::new()));
    s.perm_guard = Duration::from_millis(500);
    ask(&mut s, "t3", 1, Camera);
    // Never shown yet: no answer.
    s.permission_choose(1);
    assert!(answered(&fake).is_empty());
    // Shown just now: still no answer.
    let _ = s.view();
    s.permission_choose(1);
    assert!(answered(&fake).is_empty());
    // Shown long enough: the answer goes.
    s.perm_shown
        .set(Some((1, Instant::now() - Duration::from_secs(1))));
    s.permission_choose(1);
    assert_eq!(answered(&fake), [(1, true)]);
}

#[test]
fn a_permission_question_opens_the_drawer_and_the_answer_goes_to_the_engine() {
    use fb_web::PermissionKind::Camera;
    let (mut s, fake, _) = three();
    s.on_store(PERMISSIONS_TOKEN, fb_store::Answer::Permissions(Vec::new()));
    ask(&mut s, "t3", 1, Camera);
    // Nothing is allowed while the person has not picked.
    assert!(answered(&fake).is_empty());
    let v = s.view();
    assert!(v.perm_drawer.open);
    assert_eq!(v.perm_drawer.site, "http://127.0.0.1:1");
    assert_eq!(v.perm_drawer.text, "wants to use your camera.");
    // Allow always: the engine is told, the answer is saved, the chip says it is on.
    s.permission_choose(1);
    assert_eq!(answered(&fake), [(1, true)]);
    assert!(s.take_store_ops().iter().any(|o| matches!(
        o,
        StoreOp::Write(fb_store::Write::PutPermission(r)) if r.allow && r.kind == "camera"
    )));
    let v = s.view();
    assert!(!v.perm_drawer.open);
    let chip = v.perm_chip.unwrap();
    assert_eq!((chip.text.as_str(), chip.stop), ("Camera allowed", true));
    // The consent store says the camera is open (the poll's answer): in use.
    s.set_capture_source(Box::new(OpenNow));
    s.tick(Instant::now() + Duration::from_secs(2));
    let chip = s.view().perm_chip.unwrap();
    assert_eq!((chip.text.as_str(), chip.in_use), ("Camera in use", true));
}

#[test]
fn a_saved_answer_is_used_with_no_drawer_and_nothing_before_it_is_read() {
    use fb_web::PermissionKind::Microphone;
    let (mut s, fake, _) = three();
    ask(&mut s, "t3", 1, Microphone);
    assert!(answered(&fake).is_empty());
    s.on_store(
        PERMISSIONS_TOKEN,
        fb_store::Answer::Permissions(vec![fb_store::PermissionRow {
            origin: ORIGIN.into(),
            kind: "microphone".into(),
            allow: false,
        }]),
    );
    assert_eq!(answered(&fake), [(1, false)]);
    ask(&mut s, "t3", 2, Microphone);
    assert_eq!(answered(&fake), [(1, false), (2, false)]);
    assert!(!s.view().perm_drawer.open);
}

#[test]
fn a_question_ends_with_its_tab_and_with_a_move_to_another_site() {
    use fb_web::PermissionKind::Location;
    let (mut s, fake, _) = three();
    s.on_store(PERMISSIONS_TOKEN, fb_store::Answer::Permissions(Vec::new()));
    ask(&mut s, "t2", 1, Location);
    ask(&mut s, "t3", 2, Location);
    // Only the tab in front shows its question.
    assert!(s.view().perm_drawer.open);
    s.close_tab("t3");
    // The closed tab's question is gone; the tab that came to the front shows its own.
    assert_eq!(s.active(), Some("t2"));
    assert!(s.view().perm_drawer.open);
    s.permission_choose(0);
    assert_eq!(answered(&fake), [(1, true)]);
    ask(&mut s, "t2", 3, Location);
    assert!(s.view().perm_drawer.open);
    // The page went to another site: the question is denied and gone, never left under the old name.
    s.on_event(WebEvent::Url {
        tab: "t2".into(),
        url: "https://elsewhere.example/".into(),
    });
    assert!(answered(&fake).contains(&(3, false)));
    assert!(!s.view().perm_drawer.open);
    // A request from a tab that is gone is denied at once.
    ask(&mut s, "t9", 7, Location);
    assert!(answered(&fake).contains(&(7, false)));
}

#[test]
fn stop_reloads_the_page_and_a_tab_with_a_question_or_a_grant_does_not_sleep() {
    use fb_web::PermissionKind::{Camera, Clipboard};
    let (mut s, fake, _) = three();
    s.on_store(PERMISSIONS_TOKEN, fb_store::Answer::Permissions(Vec::new()));
    ask(&mut s, "t2", 1, Clipboard);
    assert!(!s.can_sleep_now("t2"));
    s.pick("t3");
    ask(&mut s, "t3", 2, Camera);
    s.permission_choose(0);
    assert_eq!(answered(&fake), [(2, true)]);
    // Allow once is not saved.
    assert!(
        !s.take_store_ops()
            .iter()
            .any(|o| matches!(o, StoreOp::Write(fb_store::Write::PutPermission(_))))
    );
    s.permission_stop();
    assert!(fake.calls().contains(&Call::Go("t3".into(), Nav::Reload)));
    assert!(s.view().perm_chip.is_none());
    // It is denied what it was stopped from, until it leaves.
    ask(&mut s, "t3", 3, Camera);
    assert!(answered(&fake).contains(&(3, false)));
}

#[test]
fn the_sidebar_collapses_and_expands() {
    let (mut s, _, _) = shell();
    assert_eq!(s.view().sidebar, SidebarMode::Expanded);
    s.toggle_sidebar();
    assert_eq!(s.sidebar(), SidebarMode::Collapsed);
    s.toggle_sidebar();
    assert_eq!(s.sidebar(), SidebarMode::Expanded);
}

#[test]
fn a_missing_runtime_is_said_in_the_title() {
    let (mut s, _, _) = shell();
    s.open("about:blank", rect(100));
    s.on_event(WebEvent::Failed {
        tab: "t1".into(),
        why: "no runtime".into(),
        missing_runtime: true,
    });
    assert!(s.view().window_title.contains("could not be opened"));
    assert!(s.view().rows[0].title.contains("WebView2 Runtime"));
    assert_eq!(s.page().failed.as_deref(), Some("no runtime"));
    assert!(!s.page().ready);
}

#[test]
fn a_lost_page_is_made_again_by_a_reload() {
    let (mut s, fake, seen) = shell();
    s.open("http://127.0.0.1:1/a", rect(100));
    drain(&mut s, &seen);
    s.on_event(WebEvent::Gone {
        tab: "t1".into(),
        why: "the browser's process ended".into(),
    });
    assert!(!s.page().ready);
    assert_eq!(
        s.page().failed.as_deref(),
        Some("the browser's process ended")
    );
    s.go(Nav::Reload);
    let opens = fake
        .calls()
        .iter()
        .filter(|c| matches!(c, Call::Open { .. }))
        .count();
    assert_eq!(opens, 2);
    drain(&mut s, &seen);
    assert!(s.page().ready);
}

#[test]
fn a_download_is_saved_in_the_folder_and_refused_with_none() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("dl");
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(folder.join("a.zip"), b"older").unwrap();
    let (mut s, fake, _) = shell_with(Some(folder.clone()));
    s.on_event(WebEvent::Download {
        tab: "t1".into(),
        id: 4,
        file: r"..\a.zip".into(),
        host: "example.com".into(),
        url: "https://example.com/a.zip".into(),
    });
    // The proposed name is cleaned and a file already there is never written over.
    let want = folder.join("a (1).zip");
    assert!(
        fake.calls()
            .contains(&Call::Download(4, Some(want.clone())))
    );
    let item = &s.downloads().items()[0];
    assert_eq!((item.path.clone(), item.engine), (want, Some(4)));
    // With no folder, nothing is saved.
    let (mut s, fake, _) = shell();
    s.on_event(WebEvent::Download {
        tab: "t1".into(),
        id: 5,
        file: "a.zip".into(),
        host: "example.com".into(),
        url: "https://example.com/a.zip".into(),
    });
    assert!(fake.calls().contains(&Call::Download(5, None)));
    assert!(s.downloads().items().is_empty());
}

#[test]
fn a_missing_folder_is_made_and_one_that_cannot_be_refuses() {
    // The folder is made at the start, on a worker; a download makes it only when it is gone.
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("new").join("dl");
    let (mut s, fake, _) = shell_with(Some(folder.clone()));
    s.on_event(WebEvent::Download {
        tab: "t1".into(),
        id: 1,
        file: "x.bin".into(),
        host: String::new(),
        url: "http://a/x.bin".into(),
    });
    assert!(folder.is_dir());
    assert!(
        fake.calls()
            .contains(&Call::Download(1, Some(folder.join("x.bin"))))
    );
    // A file where the folder should be: refused.
    let blocked = dir.path().join("file");
    std::fs::write(&blocked, b"").unwrap();
    let (mut s, fake, _) = shell_with(Some(blocked));
    s.on_event(WebEvent::Download {
        tab: "t1".into(),
        id: 2,
        file: "x.bin".into(),
        host: String::new(),
        url: "http://a/x.bin".into(),
    });
    assert!(fake.calls().contains(&Call::Download(2, None)));
}

#[test]
fn a_download_the_lost_browser_took_ends_its_row() {
    let dir = tempfile::tempdir().unwrap();
    let (mut s, fake, _) = shell_with(Some(dir.path().to_path_buf()));
    s.on_event(WebEvent::Download {
        tab: "t1".into(),
        id: 6,
        file: "big.iso".into(),
        host: String::new(),
        url: "http://a/big.iso".into(),
    });
    s.on_event(WebEvent::DownloadProgress {
        id: 6,
        received: 10,
        total: Some(100),
        state: fb_web::DownloadState::Running,
    });
    assert_eq!(s.view().downloads_mark.active, 1);
    // The host tells each download under way that it ended with the browser.
    s.on_event(WebEvent::DownloadProgress {
        id: 6,
        received: 0,
        total: None,
        state: fb_web::DownloadState::Failed("crashed"),
    });
    assert_eq!(s.view().downloads_mark.active, 0);
    let item = &s.downloads().items()[0];
    assert_eq!(
        (item.status.clone(), item.engine, item.received),
        (crate::downloads::Status::Failed("crashed".into()), None, 10)
    );
    // Cancel asks nothing of the engine, and the row can be removed.
    s.download_control(row(&s, 0), DownloadControl::Cancel);
    assert!(
        !fake
            .calls()
            .iter()
            .any(|c| matches!(c, Call::DownloadControl(..)))
    );
    s.download_remove(row(&s, 0));
    assert!(s.downloads().items().is_empty());
}

#[test]
fn a_rows_buttons_name_their_row_even_after_a_new_download_comes_first() {
    let dir = tempfile::tempdir().unwrap();
    let (mut s, fake, _) = shell_with(Some(dir.path().to_path_buf()));
    let clocks: [fn() -> i64; 2] = [|| 2_000, || 3_000];
    for ((id, file), clock) in [(1, "first.bin"), (2, "second.bin")]
        .into_iter()
        .zip(clocks)
    {
        s.set_clock(clock);
        s.on_event(WebEvent::Download {
            tab: "t1".into(),
            id,
            file: file.into(),
            host: String::new(),
            url: format!("http://a/{file}"),
        });
        if id == 1 {
            s.on_event(WebEvent::DownloadProgress {
                id: 1,
                received: 5,
                total: Some(5),
                state: fb_web::DownloadState::Done,
            });
        }
    }
    // The click was meant for "first.bin" at the top; "second.bin" came in above it first.
    let first = s.downloads().items()[1].id;
    std::fs::write(dir.path().join("first.bin"), b"12345").unwrap();
    assert_eq!(
        s.download_open(first),
        [UiAct::OpenFile(first, dir.path().join("first.bin"))]
    );
    s.download_control(first, DownloadControl::Cancel);
    assert!(
        !fake
            .calls()
            .iter()
            .any(|c| matches!(c, Call::DownloadControl(..)))
    );
    s.download_remove(first);
    let left: Vec<String> = s.downloads().items().iter().map(|i| i.file()).collect();
    assert_eq!(left, ["second.bin"]);
}

/// Audit 2026-12-07, finding 19: Open or Show in folder on a finished download whose file was moved or deleted
/// opens nothing and the row says so (the press used to look dead, the error only in the log).
#[test]
fn open_on_a_file_that_is_gone_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let (mut s, _, _) = shell_with(Some(dir.path().to_path_buf()));
    s.on_event(WebEvent::Download {
        tab: "t1".into(),
        id: 4,
        file: "a.zip".into(),
        host: String::new(),
        url: "http://a/a.zip".into(),
    });
    s.on_event(WebEvent::DownloadProgress {
        id: 4,
        received: 3,
        total: Some(3),
        state: fb_web::DownloadState::Done,
    });
    let id = row(&s, 0);
    let before = s.downloads().generation();
    // Never written: the file is not there. The press does not look at the disk (review of PR 31, 6); the
    // launch worker does, and says so.
    assert_eq!(
        s.download_open(id),
        [UiAct::OpenFile(id, dir.path().join("a.zip"))]
    );
    assert!(!s.downloads().is_gone(id));
    s.download_gone(id);
    assert!(s.downloads().is_gone(id));
    assert!(
        s.downloads().generation() > before,
        "the list is shown again"
    );
    let item = s.downloads().items()[0].clone();
    assert_eq!(s.downloads().text_of(&item), crate::downloads::GONE_TEXT);
    // The row can still be removed, and its mark goes with it.
    s.download_remove(id);
    assert!(s.downloads().items().is_empty());
    assert!(!s.downloads().is_gone(id));
}

#[test]
fn the_downloads_list_drives_the_engine_and_writes_its_rows() {
    let dir = tempfile::tempdir().unwrap();
    let (mut s, fake, _) = shell_with(Some(dir.path().to_path_buf()));
    s.set_clock(|| 5_000);
    s.take_store_ops();
    s.on_event(WebEvent::Download {
        tab: "t1".into(),
        id: 9,
        file: "big.iso".into(),
        host: String::new(),
        url: "http://a/big.iso".into(),
    });
    let progress = |state| WebEvent::DownloadProgress {
        id: 9,
        received: 10,
        total: Some(100),
        state,
    };
    s.on_event(progress(fb_web::DownloadState::Running));
    assert_eq!(s.view().downloads_mark.active, 1);
    s.download_control(row(&s, 0), DownloadControl::Pause);
    // Resume does nothing while it runs.
    s.download_control(row(&s, 0), DownloadControl::Resume);
    s.on_event(progress(fb_web::DownloadState::Paused));
    s.download_control(row(&s, 0), DownloadControl::Resume);
    s.download_control(row(&s, 0), DownloadControl::Cancel);
    let controls: Vec<Call> = fake
        .calls()
        .into_iter()
        .filter(|c| matches!(c, Call::DownloadControl(..)))
        .collect();
    assert_eq!(
        controls,
        [
            Call::DownloadControl(9, DownloadControl::Pause),
            Call::DownloadControl(9, DownloadControl::Resume),
            Call::DownloadControl(9, DownloadControl::Cancel),
        ]
    );
    // A download under way is not opened, and a removal leaves it.
    assert!(s.download_open(row(&s, 0)).is_empty());
    s.download_remove(row(&s, 0));
    assert_eq!(s.downloads().items().len(), 1);
    s.on_event(progress(fb_web::DownloadState::Done));
    std::fs::write(dir.path().join("big.iso"), b"iso").unwrap();
    assert_eq!(
        s.download_open(row(&s, 0)),
        [UiAct::OpenFile(row(&s, 0), dir.path().join("big.iso"))]
    );
    assert_eq!(
        s.download_show(row(&s, 0)),
        [UiAct::ShowInFolder(row(&s, 0), dir.path().join("big.iso"))]
    );
    let states: Vec<String> = s
        .take_store_ops()
        .into_iter()
        .filter_map(|o| match o {
            StoreOp::Write(fb_store::Write::PutDownload(r)) => Some(r.state),
            _ => None,
        })
        .collect();
    assert_eq!(states, ["running", "paused", "done"]);
    s.download_remove(row(&s, 0));
    assert!(s.downloads().items().is_empty());
}

#[test]
fn ctrl_j_opens_the_downloads_tab_and_the_quit_writes_downloads_under_way() {
    let dir = tempfile::tempdir().unwrap();
    let (mut s, fake, seen) = shell_with(Some(dir.path().to_path_buf()));
    s.open("http://127.0.0.1:1/page", rect(800));
    drain(&mut s, &seen);
    // The list's tab comes to the front and the list takes the keys (Escape closes the tab).
    assert_eq!(s.on_key(&ctrl(vk::J), false), [UiAct::FocusDownloads]);
    drain(&mut s, &seen);
    assert!(s.view().downloads_open);
    assert_eq!(s.phase(), Phase::Live);
    assert!(!fake.view(&Slot::page("t1")).unwrap().visible);
    // Ctrl+H opens the history in a tab of its own, and Ctrl+J switches back to the list's.
    s.on_key(&ctrl(vk::H), false);
    assert!(!s.view().downloads_open && s.library().history_open());
    assert_eq!(s.on_key(&ctrl(vk::J), false), [UiAct::FocusDownloads]);
    assert!(s.view().downloads_open && !s.library().history_open());
    assert_eq!(s.tabs().len(), 3);
    // Its close goes back to the tab it was switched to from (History), whose close goes back to the page.
    assert_eq!(s.close_downloads(), [UiAct::FocusHistory]);
    assert_eq!(s.close_history(), [UiAct::FocusPage]);
    drain(&mut s, &seen);
    assert_eq!(s.phase(), Phase::Live);
    s.reveal();
    assert!(fake.view(&Slot::page("t1")).unwrap().visible);
    s.on_event(WebEvent::Download {
        tab: "t1".into(),
        id: 3,
        file: "a".into(),
        host: String::new(),
        url: "http://a/a".into(),
    });
    s.take_store_ops();
    s.flush_records();
    let ops = s.take_store_ops();
    assert!(ops.iter().any(|o| matches!(
        o,
        StoreOp::Write(fb_store::Write::PutDownload(r)) if r.state == "interrupted"
    )));
}

#[test]
fn the_stored_list_is_answered_by_its_own_token() {
    let (mut s, _, _) = shell();
    let ops = s.take_store_ops();
    assert!(ops.contains(&StoreOp::Read {
        token: DOWNLOADS_TOKEN,
        read: fb_store::Read::Downloads {
            limit: crate::downloads::LIST_MAX
        },
    }));
    assert!(!s.downloads().loaded());
    assert!(s.on_store(DOWNLOADS_TOKEN, fb_store::Answer::Downloads(Vec::new())));
    assert!(s.downloads().loaded());
}

/// The engine's answer for the find under way.
fn found(s: &Shell, tab: &str, count: u32, active: u32) -> WebEvent {
    WebEvent::Found {
        tab: tab.into(),
        seq: s.find_seq,
        result: Ok(FindMatches { count, active }),
    }
}

fn start(text: &str, seq: u64) -> FindAsk {
    FindAsk::Start {
        text: text.into(),
        seq,
    }
}

fn finds(fake: &FakeWeb) -> Vec<(String, FindAsk)> {
    fake.calls()
        .into_iter()
        .filter_map(|c| match c {
            Call::Find(t, a) => Some((t, a)),
            _ => None,
        })
        .collect()
}

#[test]
fn the_find_bar_searches_steps_and_closes_with_the_page_live() {
    let (mut s, fake, seen) = shell();
    s.open("http://127.0.0.1:1/page", rect(800));
    drain(&mut s, &seen);
    assert_eq!(s.on_key(&ctrl(vk::F), false), [UiAct::FocusFind]);
    assert!(s.view().find.open);
    // The bar is a row of its own: nothing covers the page.
    assert_eq!(s.phase(), Phase::Live);
    assert!(fake.view(&Slot::page("t1")).unwrap().visible);
    s.find_typed("kiwi");
    assert_eq!(s.view().find.readout(), "");
    s.on_event(found(&s, "t1", 3, 1));
    assert_eq!(s.view().find.readout(), "1 of 3");
    assert!(s.view().find.can_step());
    s.find_step(true);
    s.on_key(&Key::new(vk::F3, false, true, false), false);
    s.on_event(found(&s, "t1", 3, 2));
    assert_eq!(s.view().find.readout(), "2 of 3");
    // Another tab's answer is not this bar's.
    s.on_event(found(&s, "t9", 7, 7));
    assert_eq!(s.view().find.readout(), "2 of 3");
    s.find_typed("");
    s.find_typed("zzz");
    s.on_event(found(&s, "t1", 0, 0));
    assert_eq!(s.view().find.readout(), "No matches");
    assert!(!s.view().find.can_step());
    assert_eq!(s.close_find(), [UiAct::FocusPage]);
    assert!(!s.view().find.open);
    // An answer after the close is dropped.
    s.on_event(found(&s, "t1", 4, 1));
    assert_eq!(s.view().find.matches, None);
    assert_eq!(
        finds(&fake),
        [
            ("t1".to_string(), start("kiwi", 1)),
            ("t1".to_string(), FindAsk::Next),
            ("t1".to_string(), FindAsk::Previous),
            ("t1".to_string(), FindAsk::Stop),
            ("t1".to_string(), start("zzz", 2)),
            ("t1".to_string(), FindAsk::Stop),
        ]
    );
    // Ctrl+F again searches the kept text at once.
    s.on_key(&ctrl(vk::F), false);
    assert_eq!(
        finds(&fake).last(),
        Some(&("t1".to_string(), start("zzz", 3)))
    );
    // A late answer for an older text is not this text's count.
    s.on_event(WebEvent::Found {
        tab: "t1".into(),
        seq: 2,
        result: Ok(FindMatches {
            count: 9,
            active: 1,
        }),
    });
    assert_eq!(s.view().find.readout(), "");
    s.on_event(found(&s, "t1", 1, 1));
    assert_eq!(s.view().find.readout(), "1 of 1");
}

#[test]
fn f3_with_no_text_opens_the_bar_and_an_engine_with_no_find_says_so() {
    let (mut s, fake, seen) = shell();
    s.open("http://127.0.0.1:1/page", rect(800));
    drain(&mut s, &seen);
    assert_eq!(
        s.on_key(&Key::new(vk::F3, false, false, false), false),
        [UiAct::FocusFind]
    );
    assert!(finds(&fake).is_empty());
    s.find_typed("a");
    s.on_event(WebEvent::Found {
        tab: "t1".into(),
        seq: s.find_seq,
        result: Err("this WebView2 Runtime has no find".into()),
    });
    assert_eq!(s.view().find.readout(), "Find is not available");
}

#[test]
fn a_new_front_tab_and_a_new_page_are_searched_again() {
    let (mut s, fake, seen) = three();
    s.on_key(&ctrl(vk::F), false);
    s.find_typed("kiwi");
    s.on_event(found(&s, "t3", 2, 1));
    // Another tab in front: the old page's marks go and the new one is searched.
    s.pick("t1");
    drain(&mut s, &seen);
    assert_eq!(s.view().find.matches, None);
    let f = finds(&fake);
    assert_eq!(
        f[f.len() - 2..],
        [
            ("t3".to_string(), FindAsk::Stop),
            ("t1".to_string(), start("kiwi", 2)),
        ]
    );
    // The front page loads anew: searched again.
    s.on_event(loaded_in("t1", "http://127.0.0.1:1/next"));
    assert_eq!(
        finds(&fake).last(),
        Some(&("t1".to_string(), start("kiwi", 3)))
    );
    // A page behind that loads is left alone.
    let n = finds(&fake).len();
    s.on_event(loaded_in("t2", "http://127.0.0.1:1/other"));
    assert_eq!(finds(&fake).len(), n);
}

#[test]
fn a_page_not_made_yet_is_searched_once_it_has_loaded() {
    let (mut s, fake, seen) = shell();
    s.open("http://127.0.0.1:1/page", rect(800));
    // The view is still being made: no find is asked, so the bar never says find is not there.
    s.on_key(&ctrl(vk::F), false);
    s.find_typed("kiwi");
    assert!(finds(&fake).is_empty());
    assert_eq!(s.view().find.readout(), "");
    drain(&mut s, &seen);
    s.on_event(loaded("http://127.0.0.1:1/page"));
    assert_eq!(finds(&fake), [("t1".to_string(), start("kiwi", 2))]);
    drain(&mut s, &seen);
    assert_eq!(s.view().find.error, None);
}

fn plan(open_popup: bool) -> ExtPlan {
    ExtPlan {
        folder: PathBuf::from(r"C:\t\ext"),
        popup: Some("popup.html".into()),
        open_popup,
        manifest_error: None,
    }
}

fn probe_ext() -> LoadedExtension {
    LoadedExtension {
        id: "abcdefghijklmnopabcdefghijklmnop".into(),
        name: "probe".into(),
        enabled: true,
    }
}

fn ext_shell(open_popup: bool) -> (Shell, FakeWeb, Seen) {
    let (s, fake, seen) = shell();
    fake.state.borrow_mut().extension = Some(Ok(probe_ext()));
    (s.with_extension(plan(open_popup)), fake, seen)
}

fn navigations(fake: &FakeWeb) -> Vec<String> {
    fake.calls()
        .into_iter()
        .filter_map(|c| match c {
            Call::Navigate(_, u) => Some(u),
            _ => None,
        })
        .collect()
}

#[test]
fn with_an_extension_the_page_waits_on_blank_until_the_engine_answers() {
    let (mut s, fake, seen) = ext_shell(false);
    s.open("http://127.0.0.1:1/page", rect(800));
    let calls = fake.calls();
    assert!(matches!(&calls[0], Call::Open { url, .. } if url == START_PAGE));
    assert_eq!(s.page().url, START_PAGE);
    // The held tab waits on `about:blank` in a live view: it is not the new tab page.
    assert!(visible(&fake, "t1"));
    assert!(!s.view().newtab);
    drain(&mut s, &seen);
    let calls = fake.calls();
    let add = calls
        .iter()
        .position(|c| matches!(c, Call::AddExtension(f) if f == r"C:\t\ext"))
        .expect("the extension is added");
    let nav = calls
        .iter()
        .position(|c| matches!(c, Call::Navigate(_, u) if u == "http://127.0.0.1:1/page"))
        .expect("then the page goes to its address");
    assert!(add < nav);
    assert_eq!(s.ext_state().loaded.as_ref().unwrap().name, "probe");
    assert!(s.ext_state().error.is_none());
    s.on_event(loaded("http://127.0.0.1:1/page"));
    assert!(fake.view(&Slot::overlay("t1")).is_none());
}

#[test]
fn a_refused_extension_is_said_and_the_page_still_loads() {
    let (s, fake, seen) = shell();
    fake.state.borrow_mut().extension = Some(Err("bad manifest".into()));
    let mut s = s.with_extension(plan(true));
    s.open("http://127.0.0.1:1/page", rect(800));
    drain(&mut s, &seen);
    assert_eq!(s.ext_state().error.as_deref(), Some("bad manifest"));
    assert_eq!(navigations(&fake), ["http://127.0.0.1:1/page"]);
    s.on_event(loaded("http://127.0.0.1:1/page"));
    assert!(fake.view(&Slot::overlay("t1")).is_none());
}

#[test]
fn the_popup_opens_once_after_the_page_loads_in_the_corner() {
    let (mut s, fake, seen) = ext_shell(true);
    s.open("http://127.0.0.1:1/page", rect(800));
    drain(&mut s, &seen);
    assert!(fake.view(&Slot::overlay("t1")).is_none());
    s.on_event(loaded("http://127.0.0.1:1/page"));
    let v = fake.view(&Slot::overlay("t1")).expect("the popup view");
    assert_eq!(
        v.url,
        "chrome-extension://abcdefghijklmnopabcdefghijklmnop/popup.html"
    );
    assert_eq!(v.bounds, popup_rect(rect(800)));
    assert!(v.visible);
    drain(&mut s, &seen);
    assert!(s.popup().ready);
    s.on_event(loaded("http://127.0.0.1:1/other"));
    let opens = fake
        .calls()
        .iter()
        .filter(|c| matches!(c, Call::OpenView { .. }))
        .count();
    assert_eq!(opens, 1);
}

#[test]
fn the_popups_events_are_kept_apart_from_the_pages() {
    let (mut s, _, _) = shell();
    s.open("about:blank", rect(100));
    let wrap = |event: WebEvent| WebEvent::View {
        slot: Slot::overlay("t1"),
        event: Box::new(event),
    };
    s.on_event(wrap(WebEvent::Title {
        tab: "t1".into(),
        title: "popup".into(),
    }));
    s.on_event(wrap(loaded("chrome-extension://x/popup.html")));
    assert_eq!(s.popup().title, "popup");
    assert_eq!(s.popup().loaded, 1);
    assert_eq!(s.page().title, "");
    assert_eq!(s.page().loaded, 0);
    s.on_event(wrap(WebEvent::Refused {
        tab: "t1".into(),
        url: "chrome-extension://x/popup.html".into(),
    }));
    assert!(s.popup().failed.as_deref().unwrap().starts_with("refused"));
}

#[test]
fn scripts_and_devtools_calls_go_to_the_front_tab_or_the_popup() {
    let (s, fake, _) = shell();
    let mut s = s.with_extension(plan(true));
    s.open("about:blank", rect(100));
    s.new_tab("about:blank", Place::End, true);
    s.run_script(false, 1, "1+1");
    s.run_script(true, 2, "document.title");
    s.run_cdp(3, "Runtime.evaluate", "{}");
    let calls = fake.calls();
    assert!(calls.contains(&Call::Script("t2".into(), 1, "1+1".into())));
    assert!(calls.contains(&Call::ViewScript(
        Slot::overlay("t1"),
        2,
        "document.title".into()
    )));
    assert!(calls.contains(&Call::Cdp(
        "t2".into(),
        3,
        "Runtime.evaluate".into(),
        "{}".into()
    )));
    s.on_event(WebEvent::Script {
        id: 1,
        result: Ok("2".into()),
    });
    s.on_event(WebEvent::Cdp {
        tab: "t2".into(),
        id: 3,
        result: Ok("{}".into()),
    });
    assert_eq!(s.scripts().get(&1), Some(&Ok("2".to_string())));
    assert_eq!(s.scripts().get(&3), Some(&Ok("{}".to_string())));
}

#[test]
fn the_runtime_version_is_kept() {
    let (mut s, _, _) = shell();
    s.on_event(WebEvent::Runtime(Ok("143.0.1.2".into())));
    assert_eq!(s.runtime(), Some("143.0.1.2"));
}

#[test]
fn a_toolbar_popup_is_its_pages_size_in_device_pixels_under_its_button() {
    // Max's screen (PR 17): 225 %, a tall page area. Bitwarden asks 480 x 600 CSS pixels.
    let page = PhysRect {
        x: 0,
        y: 80,
        w: 3000,
        h: 2000,
    };
    let anchor = PhysRect {
        x: 2900,
        y: 10,
        w: 60,
        h: 60,
    };
    let p = popup_place(anchor, page, (480, 600), 2.25);
    assert_eq!((p.rect.w, p.rect.h, p.zoom), (1080, 1350, 1.0));
    // Near the window's right edge: its right edge at the button's, right under the toolbar.
    assert_eq!((p.rect.right(), p.rect.y), (2960, 80));
    // Room to the right: its left edge at the button's.
    let left = popup_place(
        PhysRect {
            x: 400,
            y: 10,
            w: 60,
            h: 60,
        },
        page,
        (480, 600),
        2.25,
    );
    assert_eq!(left.rect.x, 400);
    // A size that is not a whole device pixel is rounded up: the viewport is never below the wish.
    let odd = popup_place(anchor, page, (361, 333), 1.25);
    assert_eq!((odd.rect.w, odd.rect.h), (452, 417));
    // At 100 % the CSS size is the device size.
    let one = popup_place(anchor, page, (480, 600), 1.0);
    assert_eq!((one.rect.w, one.rect.h), (480, 600));
}

#[test]
fn a_popup_taller_than_the_page_area_is_zoomed_out_to_fit_never_cut() {
    let anchor = PhysRect {
        x: 400,
        y: 10,
        w: 60,
        h: 60,
    };
    // 600 CSS pixels at 225 % is 1350 device pixels; the page area under the button has 900.
    let page = PhysRect {
        x: 0,
        y: 80,
        w: 1600,
        h: 900,
    };
    let p = popup_place(anchor, page, (480, 600), 2.25);
    assert!(p.zoom < 1.0, "{p:?}");
    assert!(p.rect.bottom() <= page.bottom() && p.rect.h >= 899, "{p:?}");
    // The page's viewport (CSS pixels) is still its whole wish: box / (scale x zoom).
    let css_h = f64::from(p.rect.h) / (2.25 * p.zoom);
    let css_w = f64::from(p.rect.w) / (2.25 * p.zoom);
    assert!(css_h >= 599.9 && css_w >= 479.9, "{css_w} x {css_h}");
    // Too narrow too: the smaller of the two fits.
    let narrow = popup_place(
        anchor,
        PhysRect {
            x: 0,
            y: 80,
            w: 500,
            h: 300,
        },
        (480, 600),
        2.0,
    );
    assert!(
        narrow.rect.w <= 500 && narrow.rect.bottom() <= 380,
        "{narrow:?}"
    );
    assert!(narrow.zoom >= MIN_POPUP_ZOOM);
    // Never below WebView2's lower limit.
    let tiny = popup_place(
        anchor,
        PhysRect {
            x: 0,
            y: 80,
            w: 20,
            h: 20,
        },
        (800, 600),
        2.0,
    );
    assert_eq!(tiny.zoom, MIN_POPUP_ZOOM);
    assert!(tiny.rect.w <= 20 && tiny.rect.h <= 20);
}

#[test]
fn the_popup_rect_stays_inside_the_page() {
    let r = popup_rect(rect(800));
    assert_eq!((r.w, r.h), (POPUP_W, POPUP_H));
    assert_eq!(r.right(), 800 - POPUP_GAP);
    assert_eq!(r.y, 36 + POPUP_GAP);
    let tiny = popup_rect(PhysRect {
        x: 10,
        y: 10,
        w: 100,
        h: 50,
    });
    assert!(tiny.x >= 10 && tiny.w <= 100 && tiny.h <= 50);
    for h in [0, 5, 50, 300, POPUP_H, POPUP_H + POPUP_GAP - 1] {
        let page = PhysRect {
            x: 0,
            y: 36,
            w: 800,
            h,
        };
        let r = popup_rect(page);
        assert!(r.y >= page.y && r.y + r.h <= page.y + page.h, "{h}: {r:?}");
        assert!(r.x >= page.x && r.right() <= page.right(), "{h}: {r:?}");
    }
    assert_eq!(
        extension_url("abc", "/ui/p.html"),
        "chrome-extension://abc/ui/p.html"
    );
}

#[test]
fn an_unanswered_extension_times_out_and_the_page_still_loads() {
    // The fake never answers `add_extension` (its `extension` is None), like a hung engine.
    let (s, fake, seen) = shell();
    let mut s = s.with_extension(plan(true));
    s.open("http://127.0.0.1:1/page", rect(800));
    drain(&mut s, &seen);
    assert!(s.ext_state().asked);
    assert!(navigations(&fake).is_empty());
    assert!(!s.tick(Instant::now()));
    assert!(navigations(&fake).is_empty());
    assert!(s.tick(Instant::now() + EXT_TIMEOUT + Duration::from_secs(1)));
    assert_eq!(navigations(&fake), ["http://127.0.0.1:1/page"]);
    assert_eq!(s.ext_state().error.as_deref(), Some(EXT_TIMEOUT_ERROR));
    assert_eq!(s.page().url, "http://127.0.0.1:1/page");
    // Only once.
    assert!(!s.tick(Instant::now() + EXT_TIMEOUT * 3));
    // A late answer still says the extension was added, and the page is not sent again.
    s.on_event(WebEvent::Extension {
        folder: r"C:\t\ext".into(),
        result: Ok(probe_ext()),
    });
    assert!(s.ext_state().error.is_none());
    assert!(s.ext_state().loaded.is_some());
    assert_eq!(navigations(&fake).len(), 1);
}

#[test]
fn without_an_extension_the_tick_does_nothing() {
    let (mut s, fake, seen) = shell();
    s.open("http://127.0.0.1:1/page", rect(800));
    drain(&mut s, &seen);
    assert!(!s.tick(Instant::now() + EXT_TIMEOUT * 2));
    assert!(navigations(&fake).is_empty());
}

#[test]
fn a_typed_address_replaces_the_held_one() {
    let (s, fake, seen) = shell();
    let mut s = s.with_extension(plan(false));
    s.open("http://127.0.0.1:1/first", rect(800));
    // The engine has not answered yet: the address is held, not sent.
    assert!(s.submit_address("http://127.0.0.1:1/second"));
    assert!(navigations(&fake).is_empty());
    fake.state.borrow_mut().extension = Some(Ok(probe_ext()));
    drain(&mut s, &seen);
    assert_eq!(navigations(&fake), ["http://127.0.0.1:1/second"]);
    // After the wait, an address goes straight to the page.
    assert!(s.submit_address("http://127.0.0.1:1/third"));
    assert_eq!(
        navigations(&fake).last().unwrap(),
        "http://127.0.0.1:1/third"
    );
}

#[test]
fn a_download_from_the_popup_is_answered() {
    let dir = tempfile::tempdir().unwrap();
    let saved = Some(dir.path().join("a.zip"));
    for (folder, want) in [(Some(dir.path().to_path_buf()), saved), (None, None)] {
        let (mut s, fake, _) = shell_with(folder);
        s.on_event(WebEvent::View {
            slot: Slot::overlay("t1"),
            event: Box::new(WebEvent::Download {
                tab: "t1".into(),
                id: 5,
                file: "a.zip".into(),
                host: "example.com".into(),
                url: "https://example.com/a.zip".into(),
            }),
        });
        assert!(fake.calls().contains(&Call::Download(5, want.clone())));
    }
}

#[test]
fn the_popup_follows_the_page_area() {
    let (mut s, fake, seen) = ext_shell(true);
    s.open("http://127.0.0.1:1/page", rect(800));
    drain(&mut s, &seen);
    s.place(rect(700));
    assert!(
        !fake
            .calls()
            .iter()
            .any(|c| matches!(c, Call::ViewBounds(..)))
    );
    s.on_event(loaded("http://127.0.0.1:1/page"));
    s.place(rect(640));
    assert!(fake.calls().contains(&Call::ViewBounds(
        Slot::overlay("t1"),
        popup_rect(rect(640))
    )));
    assert_eq!(
        fake.view(&Slot::overlay("t1")).unwrap().bounds,
        popup_rect(rect(640))
    );
}

#[test]
fn a_missing_popup_page_is_its_own_error_and_said_once() {
    let (s, fake, seen) = shell();
    fake.state.borrow_mut().extension = Some(Ok(probe_ext()));
    let mut s = s.with_extension(ExtPlan {
        popup: None,
        ..plan(true)
    });
    s.open("http://127.0.0.1:1/page", rect(800));
    drain(&mut s, &seen);
    s.on_event(loaded("http://127.0.0.1:1/page"));
    assert!(s.ext_state().error.is_none());
    assert_eq!(
        s.ext_state().popup_error.as_deref(),
        Some("the extension has no popup page")
    );
    s.on_event(loaded("http://127.0.0.1:1/other"));
    assert!(fake.view(&Slot::overlay("t1")).is_none());
}

#[test]
fn only_the_newest_script_answers_are_kept() {
    let (mut s, _, _) = shell();
    for id in 1..=20 {
        s.on_event(WebEvent::Script {
            id,
            result: Ok(id.to_string()),
        });
    }
    let ids: Vec<u64> = s.scripts().keys().copied().collect();
    assert_eq!(ids, (13..=20).collect::<Vec<_>>());
}

#[test]
fn close_all_lets_every_view_go() {
    let (mut s, fake, _) = three();
    s.close_all();
    assert_eq!(fake.controllers(), 0);
    assert_eq!(fake.calls().last(), Some(&Call::CloseAll));
}

// ---- the session (PR 4) ----

fn saved(urls: &[&str], active: usize) -> Session {
    Session {
        tabs: urls
            .iter()
            .enumerate()
            .map(|(i, u)| SavedTab {
                url: (*u).to_string(),
                title: format!("Title {i}"),
                pinned: false,
                awake: false,
                ..SavedTab::default()
            })
            .collect(),
        active,
        ..Session::default()
    }
}

fn opens(fake: &FakeWeb) -> Vec<String> {
    fake.calls()
        .into_iter()
        .filter_map(|c| match c {
            Call::Open { tab, .. } => Some(tab),
            _ => None,
        })
        .collect()
}

#[test]
fn the_helpers_switch_to_a_sleeping_tab_leaves_the_keys_where_they_are() {
    let (mut s, _fake, seen) = shell();
    s.restore(
        &saved(&["http://127.0.0.1:1/a", "http://127.0.0.1:1/b"], 0),
        None,
        rect(800),
    );
    drain(&mut s, &seen);
    assert!(s.is_asleep("t2"));
    assert!(s.pick_quiet("t2"));
    assert_eq!(s.active(), Some("t2"));
    assert!(!s.is_asleep("t2"));
    // Its view becomes ready: the page does not take the keys (a person's click on the row would).
    let events: Vec<WebEvent> = seen.lock().unwrap().drain(..).collect();
    assert!(events.iter().any(|e| matches!(e, WebEvent::Ready { .. })));
    let acts: Vec<UiAct> = events.into_iter().flat_map(|e| s.on_event(e)).collect();
    assert!(acts.is_empty(), "{acts:?}");
    // A new tab and Back by the helper leave them too.
    s.new_tab_quiet("http://127.0.0.1:1/c");
    s.go_quiet(Nav::Back);
    let events: Vec<WebEvent> = seen.lock().unwrap().drain(..).collect();
    let acts: Vec<UiAct> = events.into_iter().flat_map(|e| s.on_event(e)).collect();
    assert!(acts.is_empty(), "{acts:?}");
}

/// Audit 2026-12-13, 1: the only view closed before the next tab woke, and the engine lets the browser go
/// with its last view.
#[test]
fn closing_the_only_awake_tab_wakes_the_next_one_before_its_view_goes() {
    let (mut s, fake, seen) = shell();
    s.restore(
        &saved(&["http://127.0.0.1:1/a", "http://127.0.0.1:1/b"], 0),
        None,
        rect(800),
    );
    drain(&mut s, &seen);
    assert!(s.is_asleep("t2"));
    s.close_tab("t1");
    let calls = fake.calls();
    let open = calls
        .iter()
        .position(|c| matches!(c, Call::Open { tab, .. } if tab == "t2"))
        .expect("t2 wakes");
    let close = calls
        .iter()
        .position(|c| *c == Call::Close("t1".into()))
        .expect("t1's view closes");
    assert!(open < close, "{calls:?}");
    assert_eq!(fake.controllers(), 1);
    assert!(visible(&fake, "t2"));
}

#[test]
fn a_tabs_document_number_moves_on_a_load_and_a_commit() {
    let (mut s, _fake, seen) = shell();
    s.open("http://127.0.0.1:1/a", rect(800));
    drain(&mut s, &seen);
    let g = |s: &Shell| s.page_of("t1").unwrap().doc_gen;
    let g0 = g(&s);
    s.on_event(WebEvent::Title {
        tab: "t1".into(),
        title: "A".into(),
    });
    assert_eq!(g(&s), g0, "a title is no new document");
    s.on_event(WebEvent::Loading {
        tab: "t1".into(),
        url: "http://127.0.0.1:1/b".into(),
        nav: 9,
    });
    let g1 = g(&s);
    assert!(g1 > g0);
    s.on_event(WebEvent::Url {
        tab: "t1".into(),
        url: "http://127.0.0.1:1/b".into(),
    });
    assert!(g(&s) > g1);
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
                "file:///C:/x",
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
            &["file:///C:/x", "http://127.0.0.1:1/a", "https://b.example/"],
            2,
        ),
        None,
        rect(800),
    );
    assert_eq!(s.tabs().len(), 2);
    assert_eq!(s.page().url, "https://b.example/");
}

const INSTALLED: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

fn now() -> i64 {
    1
}

/// A shell whose extensions list holds one extension (on or off), with a pinned popup button; the engine
/// answers its add with the probe's id.
fn installed_shell(enabled: bool) -> (Shell, FakeWeb, Seen) {
    let (s, fake, seen) = shell();
    fake.state.borrow_mut().extension = Some(Ok(probe_ext()));
    let mut reg = fb_ext::Registry::default();
    reg.put(fb_ext::Entry {
        id: INSTALLED.into(),
        engine_id: None,
        name: "Probe".into(),
        version: "1.0".into(),
        enabled,
        pinned: true,
        source: fb_ext::Source::Folder {
            path: r"C:\src".into(),
        },
        signed: false,
        installed_ms: 1,
        permissions: Vec::new(),
        host_permissions: Vec::new(),
        popup: Some("popup.html".into()),
        title: "Probe button".into(),
        icon: None,
        options_page: Some("options.html".into()),
        has_action: true,
    });
    let x = Extensions::new(PathBuf::from(r"C:\p\extensions"), reg, now);
    (s.with_extensions(x), fake, seen)
}

const STORE_ID: &str = "eimadpbcbfnmbkopoojfekhnkhdbieeh";

#[test]
fn get_extensions_opens_the_store_in_a_new_tab_in_front_only_when_the_store_is_on() {
    let (mut s, _fake, seen) = shell();
    s.open("http://127.0.0.1:1/page", rect(800));
    drain(&mut s, &seen);
    assert!(s.ext_get().is_empty(), "the store is off: nothing opens");
    assert_eq!(s.tabs().len(), 1);
    let mut s = s.with_store(Some(StoreSite::real()));
    s.toggle_extensions();
    assert_eq!(s.ext_get(), vec![UiAct::FocusPage]);
    assert!(!s.exts().is_open(), "the extensions page is behind");
    // The page's tab, the settings tab and the store's.
    assert_eq!(s.tabs().len(), 3);
    assert_eq!(s.active(), Some(order(&s)[2].as_str()));
    assert_eq!(s.page().url, fb_ext::store::STORE_HOME);
    // The e2e's fake store: its own home.
    assert_eq!(
        StoreSite::test(Some("http://127.0.0.1:9".into()))
            .home
            .as_deref(),
        Some("http://127.0.0.1:9/")
    );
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

#[test]
fn get_extensions_never_shows_the_tab_under_the_page_on_its_way_to_the_store() {
    // Max's flash (PR 14): the page closed first, so the tab under it showed live for a moment.
    let (s, fake, seen) = shell();
    let mut s = s.with_store(Some(StoreSite::real()));
    s.open("http://127.0.0.1:1/page", rect(800));
    drain(&mut s, &seen);
    let first = s.active().unwrap().to_string();
    s.toggle_extensions();
    s.still_arrived(&first, s.air.token, Some(vec![1]));
    let before = fake.calls().len();
    let seq = s.shown_log().last().map_or(0, |(n, _, _)| *n);
    s.ext_get();
    let calls = fake.calls()[before..].to_vec();
    assert!(
        !calls
            .iter()
            .any(|c| matches!(c, Call::Visible(t, true) if *t == first)),
        "the old tab showed: {calls:?}"
    );
    let store = s.active().unwrap().to_string();
    assert_ne!(store, first);
    assert!(
        calls
            .iter()
            .any(|c| matches!(c, Call::Visible(t, true) if *t == store))
            || calls
                .iter()
                .any(|c| matches!(c, Call::Open { visible: true, .. })),
        "the store's tab shows: {calls:?}"
    );
    // The log the e2e reads says the same.
    assert!(
        !s.shown_log()
            .iter()
            .any(|(n, t, on)| *n > seq && *on && *t == first)
    );
}

#[test]
fn an_e2e_store_with_no_fake_site_has_no_home_and_no_real_store_pages() {
    let real = format!("https://chromewebstore.google.com/detail/x/{STORE_ID}");
    let off_net = StoreSite::test(None);
    assert_eq!(off_net.home, None);
    assert_eq!(off_net.detail_id(&real), None);
    // With a fake site: its pages only, never the real store's.
    let site = StoreSite::test(Some("http://127.0.0.1:9".into()));
    assert_eq!(site.detail_id(&real), None);
    assert_eq!(
        site.detail_id(&format!("http://127.0.0.1:9/detail/x/{STORE_ID}"))
            .as_deref(),
        Some(STORE_ID)
    );
    assert_eq!(
        StoreSite::real().detail_id(&real).as_deref(),
        Some(STORE_ID)
    );
    // In the shell: Get extensions opens nothing, and the real store's page gets no bridge.
    let (s, fake, seen) = shell();
    let mut s = s.with_store(Some(StoreSite::test(None)));
    s.open(&real, rect(800));
    drain(&mut s, &seen);
    assert!(s.ext_get().is_empty());
    assert_eq!(s.tabs().len(), 1);
    assert!(fake.bridge().is_some_and(|b| b.script(&real).is_none()));
    click_store(&mut s);
    assert!(s.take_ext_jobs().is_empty());
}

/// The store page's bridge says the person clicked its own button.
fn click_store(s: &mut Shell) -> Vec<UiAct> {
    let tab = s.active().unwrap().to_string();
    s.on_event(WebEvent::Bridge {
        tab,
        context: 3,
        payload: r#"{"kind":"click"}"#.into(),
    })
}

#[test]
fn the_stores_own_button_installs_through_one_dialog_and_removes_with_a_question() {
    let (s, fake, seen) = shell();
    let mut s = s.with_store(Some(StoreSite::real()));
    s.open("https://example.com/", rect(800));
    drain(&mut s, &seen);
    assert!(click_store(&mut s).is_empty(), "no store page: nothing");
    assert!(s.take_ext_jobs().is_empty());
    let page = format!("https://chromewebstore.google.com/detail/dark-reader/{STORE_ID}?hl=en");
    assert!(s.submit_address(&page));
    drain(&mut s, &seen);
    // The page's bridge starts: it is told what is installed (nothing).
    let tab = s.active().unwrap().to_string();
    s.on_event(WebEvent::Bridge {
        tab: tab.clone(),
        context: 3,
        payload: r#"{"kind":"page"}"#.into(),
    });
    assert!(fake.calls().iter().any(|c| matches!(
        c, Call::BridgeReply(t, 3, js) if *t == tab && js.contains("__fbStore([])")
    )));
    assert_eq!(click_store(&mut s), vec![UiAct::FocusDialog]);
    assert!(!s.exts().is_open(), "no jump to the extensions page");
    assert_eq!(s.view().ext_dialog, Some(DialogView::Getting));
    assert!(s.overlay_open(), "the dialog covers the page");
    assert_eq!(s.take_ext_jobs(), vec![ExtJob::Stage(STORE_ID.into())]);
    // Pressed again and again while it is got ready: one dialog, no second fetch.
    assert!(click_store(&mut s).is_empty());
    assert!(click_store(&mut s).is_empty());
    assert!(s.take_ext_jobs().is_empty());
    assert_eq!(s.exts().stages(), 1);
    s.ext_done(ExtDone::Staged(Ok(store_staged(STORE_ID))));
    assert!(matches!(s.view().ext_dialog, Some(DialogView::Prompt(ref p)) if p.name == "Probe"));
    assert!(click_store(&mut s).is_empty(), "the prompt is not stacked");
    // Add extension: it is installed, the dialog closes.
    assert_eq!(s.ext_dialog(true), vec![UiAct::FocusPage]);
    assert_eq!(s.view().ext_dialog, None);
    assert!(matches!(&s.take_ext_jobs()[..], [ExtJob::Commit(_)]));
    // Once in place the store page reads Remove; a click asks before it removes.
    let staged = store_staged(STORE_ID);
    let folder = PathBuf::from(format!(r"C:\p\extensions\{STORE_ID}\1.0"));
    s.ext_done(ExtDone::Committed(Ok((staged, folder))));
    assert!(s.exts().has(STORE_ID));
    assert_eq!(click_store(&mut s), vec![UiAct::FocusDialog]);
    assert!(
        matches!(s.view().ext_dialog, Some(DialogView::Remove { ref id, .. }) if id == STORE_ID)
    );
    assert!(
        s.take_ext_jobs()
            .iter()
            .all(|j| !matches!(j, ExtJob::Stage(_)))
    );
    // Cancel keeps it.
    assert_eq!(s.ext_dialog(false), vec![UiAct::FocusPage]);
    assert!(s.exts().has(STORE_ID));
    assert!(!s.overlay_open(), "the page is live again");
}

fn store_staged(id: &str) -> fb_ext::install::Staged {
    fb_ext::install::Staged {
        folder: PathBuf::from(format!(r"C:\p\extensions\.staging\{id}")),
        manifest: fb_ext::Manifest::parse(
            r#"{"manifest_version":3,"name":"Probe","version":"1.0"}"#,
        )
        .unwrap(),
        id: id.into(),
        signed: true,
        source: fb_ext::registry::Source::Store { id: id.into() },
    }
}

#[test]
fn a_dialog_closed_while_it_is_got_ready_drops_its_extension_unasked() {
    let (s, _fake, seen) = shell();
    let mut s = s.with_store(Some(StoreSite::real()));
    s.open(
        &format!("https://chromewebstore.google.com/detail/x/{STORE_ID}"),
        rect(800),
    );
    drain(&mut s, &seen);
    click_store(&mut s);
    assert_eq!(s.take_ext_jobs(), vec![ExtJob::Stage(STORE_ID.into())]);
    s.ext_dialog(false);
    assert_eq!(s.view().ext_dialog, None);
    s.ext_done(ExtDone::Staged(Ok(store_staged(STORE_ID))));
    assert_eq!(s.view().ext_dialog, None, "no prompt comes back");
    assert!(s.exts().prompt().is_none());
    assert_eq!(
        s.take_ext_jobs(),
        vec![ExtJob::Discard(PathBuf::from(format!(
            r"C:\p\extensions\.staging\{STORE_ID}"
        )))]
    );
    // A new click works again.
    click_store(&mut s);
    assert_eq!(s.take_ext_jobs(), vec![ExtJob::Stage(STORE_ID.into())]);
}

#[test]
fn the_same_version_from_the_store_is_never_asked_again() {
    let (s, _fake, seen) = shell();
    let mut s = s.with_store(Some(StoreSite::real()));
    s.open("http://127.0.0.1:1/page", rect(800));
    drain(&mut s, &seen);
    s.ext_install(STORE_ID);
    s.take_ext_jobs();
    s.ext_done(ExtDone::Staged(Ok(store_staged(STORE_ID))));
    s.ext_dialog(true);
    s.take_ext_jobs();
    let folder = PathBuf::from(format!(r"C:\p\extensions\{STORE_ID}\1.0"));
    s.ext_done(ExtDone::Committed(Ok((store_staged(STORE_ID), folder))));
    s.take_ext_jobs();
    // The page's field again with the same id: fetched, then found to be the same version: no prompt.
    s.ext_install(STORE_ID);
    s.take_ext_jobs();
    s.ext_done(ExtDone::Staged(Ok(store_staged(STORE_ID))));
    assert_eq!(s.view().ext_dialog, None);
    assert!(s.exts().prompt().is_none());
    assert!(
        s.exts()
            .message()
            .is_some_and(|(e, t)| !*e && t.contains("already installed"))
    );
}

/// Installs the store's extension `STORE_ID` from the page's field through to the engine: the bubble shows.
fn install_to_bubble(s: &mut Shell, seen: &Seen) {
    s.ext_install(STORE_ID);
    s.take_ext_jobs();
    s.ext_done(ExtDone::Staged(Ok(store_staged(STORE_ID))));
    s.ext_dialog(true);
    s.take_ext_jobs();
    let folder = PathBuf::from(format!(r"C:\p\extensions\{STORE_ID}\1.0"));
    s.ext_done(ExtDone::Committed(Ok((store_staged(STORE_ID), folder))));
    drain(s, seen);
    assert!(s.view().ext_bubble.is_some(), "the bubble shows");
}

#[test]
fn a_tab_that_comes_to_the_front_under_the_bubble_is_shown_and_the_bubble_goes() {
    let (mut s, fake, seen) = installed_shell(true);
    s.open("http://127.0.0.1:1/page", rect(800));
    drain(&mut s, &seen);
    install_to_bubble(&mut s, &seen);
    assert!(
        s.overlay_open(),
        "the bubble covers the page with its still"
    );
    // The extension's welcome page opens in a new tab in front.
    let welcome = s.new_tab("http://127.0.0.1:1/welcome", Place::End, true);
    assert_eq!(s.view().ext_bubble, None);
    assert!(!s.overlay_open());
    assert!(fake.calls().iter().any(|c| matches!(
        c,
        Call::Open { tab, visible: true, .. } if *tab == welcome
    ) || matches!(c, Call::Visible(t, true) if *t == welcome)));
}

#[test]
fn a_click_or_a_key_ends_the_bubble_and_the_page_comes_back() {
    let (mut s, _fake, seen) = installed_shell(true);
    s.open("http://127.0.0.1:1/page", rect(800));
    drain(&mut s, &seen);
    install_to_bubble(&mut s, &seen);
    s.dismiss_bubble();
    assert_eq!(s.view().ext_bubble, None);
    assert!(!s.overlay_open(), "the page is live again");
    // A key (Alt+Left, back) ends it too.
    let (mut s, _fake, seen) = installed_shell(true);
    s.open("http://127.0.0.1:1/page", rect(800));
    drain(&mut s, &seen);
    install_to_bubble(&mut s, &seen);
    s.on_key(&Key::new(vk::LEFT, false, false, true), false);
    assert_eq!(s.view().ext_bubble, None);
    assert!(!s.overlay_open());
}

#[test]
fn another_overlay_ends_the_bubble() {
    let (mut s, _fake, seen) = installed_shell(true);
    s.open("http://127.0.0.1:1/page", rect(800));
    drain(&mut s, &seen);
    install_to_bubble(&mut s, &seen);
    // The settings tab at its Extensions section comes to the front: the bubble goes with the page.
    s.toggle_extensions();
    assert_eq!(
        s.view().ext_bubble,
        None,
        "no catch of clicks over the page"
    );
    assert!(s.exts().is_open());
    // An overlay over the page (the tab menu) ends it too.
    let (mut s, _fake, seen) = installed_shell(true);
    s.open("http://127.0.0.1:1/page", rect(800));
    drain(&mut s, &seen);
    install_to_bubble(&mut s, &seen);
    s.open_menu("t1", Instant::now());
    assert_eq!(s.view().ext_bubble, None);
    assert!(!s.overlay_open(), "the menu covers nothing");
}

#[test]
fn a_remove_question_closed_by_a_remove_elsewhere_gives_the_page_back() {
    let (s, fake, seen) = shell();
    fake.state.borrow_mut().extension = Some(Ok(probe_ext()));
    let mut s = s.with_store(Some(StoreSite::real()));
    s.open(
        &format!("https://chromewebstore.google.com/detail/x/{STORE_ID}"),
        rect(800),
    );
    drain(&mut s, &seen);
    install_to_bubble(&mut s, &seen);
    s.dismiss_bubble();
    assert_eq!(click_store(&mut s), vec![UiAct::FocusDialog]);
    assert!(matches!(
        s.view().ext_dialog,
        Some(DialogView::Remove { .. })
    ));
    assert!(s.overlay_open());
    // The extension goes another way (its row on the extensions page is not open: the engine's remove alone).
    let row = s
        .exts()
        .registry()
        .entries
        .iter()
        .position(|e| e.id == STORE_ID)
        .unwrap();
    // The still was taken: the page is hidden under the question.
    let tab = s.active().unwrap().to_string();
    let capture = fake
        .calls()
        .iter()
        .rev()
        .find_map(|c| match c {
            Call::Capture(t, token) if *t == tab => Some(*token),
            _ => None,
        })
        .unwrap();
    s.on_event(WebEvent::Still {
        tab: tab.clone(),
        token: capture,
        png: None,
    });
    let before = fake.calls().len();
    s.ext_remove(row);
    drain(&mut s, &seen);
    assert!(!s.exts().has(STORE_ID));
    assert_eq!(s.view().ext_dialog, None);
    assert!(!s.overlay_open());
    assert!(
        fake.calls()[before..]
            .iter()
            .any(|c| matches!(c, Call::Visible(t, true) if *t == tab)),
        "the page is shown live again"
    );
}

#[test]
fn a_toolbar_popup_opened_under_the_bubble_stays_open() {
    let (mut s, _fake, seen) = installed_shell(true);
    s.open("http://127.0.0.1:1/page", rect(800));
    drain(&mut s, &seen);
    install_to_bubble(&mut s, &seen);
    let anchor = PhysRect {
        x: 700,
        y: 5,
        w: 26,
        h: 26,
    };
    assert!(s.ext_action(0, anchor).is_empty());
    assert!(s.ext_popup().is_some());
    assert_eq!(s.view().ext_bubble, None, "the button ends the bubble");
    // The next look at the overlays keeps it.
    s.follow_overlay(Instant::now());
    assert!(s.ext_popup().is_some());
    // With the dialog up, a toolbar button opens no popup: the dialog keeps the keys.
    s.close_ext_popup("test");
    s.ext_install("C:\\x\\ext");
    assert_eq!(s.ext_action(0, anchor), vec![UiAct::FocusDialog]);
    assert!(s.ext_popup().is_none());
}

#[test]
fn the_install_field_s_dialog_takes_the_keys_and_keeps_them_when_it_changes() {
    let (s, _fake, seen) = shell();
    let mut s = s.with_store(Some(StoreSite::real()));
    s.open("http://127.0.0.1:1/page", rect(800));
    drain(&mut s, &seen);
    s.toggle_extensions();
    assert_eq!(s.ext_install(STORE_ID), vec![UiAct::FocusDialog]);
    assert_eq!(s.view().ext_dialog, Some(DialogView::Getting));
    assert_eq!(
        s.ext_done(ExtDone::Staged(Ok(store_staged(STORE_ID)))),
        vec![UiAct::FocusDialog]
    );
    // An empty field opens no dialog.
    s.ext_dialog(false);
    assert!(s.ext_install("  ").is_empty());
}

#[test]
fn a_tab_that_left_the_store_is_never_told_what_is_installed() {
    let (s, fake, seen) = shell();
    let mut s = s.with_store(Some(StoreSite::real()));
    let page = format!("https://chromewebstore.google.com/detail/x/{STORE_ID}");
    s.open(&page, rect(800));
    drain(&mut s, &seen);
    let tab = s.active().unwrap().to_string();
    s.on_event(WebEvent::Bridge {
        tab: tab.clone(),
        context: 3,
        payload: r#"{"kind":"page"}"#.into(),
    });
    let replies = |fake: &FakeWeb| {
        fake.calls()
            .iter()
            .filter(|c| matches!(c, Call::BridgeReply(..)))
            .count()
    };
    assert_eq!(replies(&fake), 1);
    // The tab goes to another site: a new document in place.
    s.on_event(WebEvent::Url {
        tab: tab.clone(),
        url: "https://example.com/".into(),
    });
    assert!(s.store_bridged().is_empty());
    s.tell_store_pages();
    assert_eq!(replies(&fake), 1, "no reply into the new page's worlds");
    // A word from a page that is not the store's is not taken as the bridge's.
    s.on_event(WebEvent::Bridge {
        tab: tab.clone(),
        context: 3,
        payload: r#"{"kind":"page"}"#.into(),
    });
    assert_eq!(replies(&fake), 1);
    assert!(s.store_bridged().is_empty());
}

#[test]
fn with_the_store_off_a_store_page_offers_nothing() {
    let (mut s, fake, seen) = shell();
    s.open(
        &format!("https://chromewebstore.google.com/detail/x/{STORE_ID}"),
        rect(800),
    );
    drain(&mut s, &seen);
    assert!(fake.bridge().is_none(), "no bridge at all");
    assert!(click_store(&mut s).is_empty());
    assert!(s.take_ext_jobs().is_empty());
}
#[test]
fn the_first_page_waits_until_the_saved_extensions_are_in_the_engine() {
    let (mut s, fake, seen) = installed_shell(true);
    s.open("http://127.0.0.1:1/page", rect(800));
    assert!(matches!(&fake.calls()[0], Call::Open { url, .. } if url == START_PAGE));
    drain(&mut s, &seen);
    let calls = fake.calls();
    let add = calls
            .iter()
            .position(|c| {
                matches!(c, Call::AddExtension(f) if f == &format!(r"C:\p\extensions\{INSTALLED}\1.0"))
            })
            .expect("the saved extension is added");
    let nav = calls
        .iter()
        .position(|c| matches!(c, Call::Navigate(_, u) if u == "http://127.0.0.1:1/page"))
        .expect("then the page goes to its address");
    assert!(add < nav);
    assert_eq!(s.exts().settle(), Settle::Done);
    assert!(s.held().is_none());
    // Audit 2026-12-07, finding 5: the released tab is no longer held, so it can sleep like any other.
    assert!(s.hold_tab.is_none(), "the hold ends with the release");
    let id = s.active().unwrap().to_string();
    let ready = PageState {
        ready: true,
        ..PageState::default()
    };
    assert!(
        !s.busy(&id, &ready, false),
        "the start tab is not held for good"
    );
}

#[test]
fn a_turned_off_extension_is_off_in_the_engine_before_the_first_page() {
    let (mut s, fake, seen) = installed_shell(false);
    s.open("http://127.0.0.1:1/page", rect(800));
    drain(&mut s, &seen);
    let calls = fake.calls();
    let off = calls
        .iter()
        .position(|c| matches!(c, Call::EnableExtension(id, false) if id == &probe_ext().id))
        .expect("the extension is turned off");
    let nav = calls
        .iter()
        .position(|c| matches!(c, Call::Navigate(_, u) if u == "http://127.0.0.1:1/page"))
        .expect("then the page goes to its address");
    assert!(off < nav);
    assert!(!fake.state.borrow().installed[0].enabled);
}

#[test]
fn the_button_opens_its_popup_under_it_and_escape_closes_it() {
    let (mut s, fake, seen) = installed_shell(true);
    s.open("http://127.0.0.1:1/page", rect(800));
    drain(&mut s, &seen);
    assert_eq!(s.exts().buttons().len(), 1);
    let anchor = PhysRect {
        x: 700,
        y: 5,
        w: 26,
        h: 26,
    };
    assert!(s.ext_action(0, anchor).is_empty());
    let v = fake.view(&Slot::overlay("t1")).expect("the popup view");
    assert_eq!(
        v.url,
        "chrome-extension://abcdefghijklmnopabcdefghijklmnop/popup.html"
    );
    // It opens out of sight at the biggest popup's size (PR 17); its place is under its button.
    let def = popup_place(anchor, rect(800), (POPUP_W as u32, POPUP_H as u32), 1.0).rect;
    assert_eq!(v.bounds, waiting_box(1.0, 1.0));
    assert_eq!((v.bounds.w, v.bounds.h), (800, 600));
    assert!(v.bounds.right() <= 0 && v.bounds.bottom() <= 0);
    assert_eq!(def.right(), anchor.right());
    assert_eq!(def.y, rect(800).y);
    // The engine's key hook gives the app Escape from the popup view.
    let esc = fb_web::KeyPress {
        vk: vk::ESCAPE,
        scan: 0,
        extended: false,
        ctrl: false,
        shift: false,
        alt: false,
        down: true,
        repeat: false,
        overlay: true,
    };
    assert!(Shell::popup_takes(&esc));
    let acts = s.on_event(WebEvent::View {
        slot: Slot::overlay("t1"),
        event: Box::new(WebEvent::Key {
            tab: "t1".into(),
            key: esc,
        }),
    });
    assert_eq!(acts, vec![UiAct::FocusPage]);
    assert!(s.ext_popup().is_none());
    assert!(fake.calls().contains(&Call::CloseView(Slot::overlay("t1"))));
    // Escape in the window (the keys stayed there after the click) closes it too; with none open it is not
    // taken.
    s.ext_action(0, anchor);
    assert!(s.ext_popup().is_some());
    assert_eq!(s.escape_popup(), vec![UiAct::FocusPage]);
    assert!(s.ext_popup().is_none());
    assert!(fake.view(&Slot::overlay("t1")).is_none());
    assert!(s.escape_popup().is_empty());
    // Once its view is ready and it shows, the popup takes the keys (the click left them in the page), so Escape
    // reaches the popup's key hook. Before it shows it does not.
    s.ext_action(0, anchor);
    let acts = s.on_event(WebEvent::View {
        slot: Slot::overlay("t1"),
        event: Box::new(WebEvent::Ready { tab: "t1".into() }),
    });
    assert!(acts.is_empty());
    assert!(!s.take_popup_focus());
    s.on_event(WebEvent::View {
        slot: Slot::overlay("t1"),
        event: Box::new(WebEvent::ContentSize {
            tab: "t1".into(),
            w: 300,
            h: 200,
            dpr_milli: 1000,
        }),
    });
    s.on_event(WebEvent::View {
        slot: Slot::overlay("t1"),
        event: Box::new(WebEvent::Loaded {
            tab: "t1".into(),
            url: String::new(),
            ok: true,
            status: "0".into(),
            nav: 1,
        }),
    });
    assert!(s.tick(Instant::now() + POPUP_SETTLE));
    assert!(s.take_popup_focus());
    assert!(!s.take_popup_focus());
    assert_eq!(fake.view(&Slot::overlay("t1")).unwrap().bounds.w, 300);
    s.focus_popup();
    assert!(fake.calls().contains(&Call::FocusView(Slot::overlay("t1"))));
    // A resize moves the buttons: the popup closes rather than hang at the old place.
    s.place(rect(900));
    assert!(s.ext_popup().is_none());
    assert!(fake.view(&Slot::overlay("t1")).is_none());
}

fn popup_says(s: &mut Shell, e: WebEvent) {
    s.on_event(WebEvent::View {
        slot: Slot::overlay("t1"),
        event: Box::new(e),
    });
}

fn sized(w: u32, h: u32) -> WebEvent {
    WebEvent::ContentSize {
        tab: "t1".into(),
        w,
        h,
        dpr_milli: 2250,
    }
}

fn popup_loaded() -> WebEvent {
    WebEvent::Loaded {
        tab: "t1".into(),
        url: String::new(),
        ok: true,
        status: "0".into(),
        nav: 1,
    }
}

#[test]
fn a_popup_takes_its_pages_size_follows_it_and_shows_once_it_settled() {
    let (mut s, fake, seen) = installed_shell(true);
    let page = PhysRect {
        x: 0,
        y: 80,
        w: 3000,
        h: 2000,
    };
    s.open("http://127.0.0.1:1/page", page);
    drain(&mut s, &seen);
    s.set_ui_scale(2.25);
    let anchor = PhysRect {
        x: 2900,
        y: 10,
        w: 60,
        h: 60,
    };
    let slot = Slot::overlay("t1");
    s.ext_action(0, anchor);
    assert_eq!(fake.view(&slot).unwrap().bounds, waiting_box(2.25, 1.0));
    assert!(s.popup_shown().is_none());
    // Bitwarden's first measure (before its width is set), then its own size a moment later.
    popup_says(&mut s, sized(120, 600));
    popup_says(&mut s, popup_loaded());
    popup_says(&mut s, sized(480, 600));
    let want = popup_place(anchor, page, (480, 600), 2.25).rect;
    // Not yet: it stays out of sight, at the biggest popup's size, until it shows.
    let waiting = fake.view(&slot).unwrap().bounds;
    assert_eq!((waiting.w, waiting.h), (1800, 1350));
    assert!(waiting.right() <= 0 && waiting.bottom() <= 0);
    assert_eq!((want.w, want.h), (1080, 1350));
    // It shows only once the size stayed the same for a moment after the load.
    let t0 = Instant::now();
    assert!(!s.tick(t0));
    assert!(s.tick(t0 + POPUP_SETTLE));
    assert_eq!(fake.view(&slot).unwrap().bounds, want);
    assert_eq!(s.popup_shown(), Some(want));
    // As it shows, its view's corners are rounded as its frame's (by the web backend, on the engine's window).
    let radius = f64::from(fb_win::popup_look::geometry(2.25).0);
    assert!(radius > 0.0);
    assert!(
        fake.calls()
            .contains(&Call::ViewCorners(slot.clone(), radius))
    );
    assert!((fake.view(&slot).unwrap().corners - radius).abs() < 1e-9);
    // A change of the page's size later moves the box at once (it shows already).
    popup_says(&mut s, sized(480, 400));
    let now = popup_place(anchor, page, (480, 400), 2.25).rect;
    assert_eq!(fake.view(&slot).unwrap().bounds, now);
    assert_eq!(s.popup_shown(), Some(now));
    // The same size again changes nothing.
    let calls = fake.calls().len();
    popup_says(&mut s, sized(480, 400));
    assert_eq!(fake.calls().len(), calls);
    assert!(s.popup_log().iter().any(|l| l.starts_with("shown at ")));
    // The window moved: the popup closes (its frame would stay behind).
    s.parent_moved();
    assert!(s.ext_popup().is_none() && s.popup_fit().is_none());
}

#[test]
fn a_popup_too_tall_for_the_page_area_is_zoomed_and_a_silent_one_shows_at_the_default() {
    let (mut s, fake, seen) = installed_shell(true);
    let page = PhysRect {
        x: 0,
        y: 80,
        w: 1600,
        h: 900,
    };
    s.open("http://127.0.0.1:1/page", page);
    drain(&mut s, &seen);
    s.set_ui_scale(2.25);
    let anchor = PhysRect {
        x: 400,
        y: 10,
        w: 60,
        h: 60,
    };
    let slot = Slot::overlay("t1");
    s.ext_action(0, anchor);
    // The default (360 x 480 CSS) does not fit 900 device pixels at 225 % either: zoomed from the start.
    assert!(
        fake.calls()
            .iter()
            .any(|c| matches!(c, Call::ViewZoom(v, z) if *v == slot && *z < 1.0))
    );
    // The zoom is the view's before it is live (the backend keeps it for its first document), and the waiting
    // box is sized for it, so the page's first viewport is 800 x 600 CSS px.
    let first = popup_place(anchor, page, (POPUP_W as u32, POPUP_H as u32), 2.25);
    let v = fake.view(&slot).unwrap();
    assert!((v.zoom - first.zoom).abs() < 1e-9 && first.zoom < 1.0);
    assert_eq!(v.bounds, waiting_box(2.25, first.zoom));
    popup_says(&mut s, sized(480, 600));
    let p = popup_place(anchor, page, (480, 600), 2.25);
    assert!(p.zoom < 1.0);
    assert!((p.zoom - first.zoom).abs() > 1e-9);
    assert!(fake.calls().contains(&Call::ViewZoom(slot.clone(), p.zoom)));
    // Its zoom changed while it waits: the waiting box follows it.
    let v = fake.view(&slot).unwrap();
    assert!((v.zoom - p.zoom).abs() < 1e-9);
    assert_eq!(v.bounds, waiting_box(2.25, p.zoom));
    assert!(p.rect.bottom() <= page.bottom());
    // Sized but its load never told: it shows after the longer wait.
    let t0 = Instant::now();
    assert!(!s.tick(t0 + POPUP_SETTLE));
    assert!(s.tick(t0 + POPUP_SIZED_WAIT));
    assert_eq!(fake.view(&slot).unwrap().bounds, p.rect);
    // A page that says no size at all shows at the default after its wait.
    s.close_ext_popup("test");
    s.ext_action(0, anchor);
    let t0 = Instant::now();
    popup_says(&mut s, popup_loaded());
    assert!(!s.tick(t0 + POPUP_SIZED_WAIT));
    assert!(s.tick(t0 + POPUP_WAIT));
    assert!(fake.view(&slot).unwrap().bounds.right() > 0);
    // It shows at the default box, zoomed for it (the zoom was set as it opened, never changed after).
    let v = fake.view(&slot).unwrap();
    assert_eq!(v.bounds, first.rect);
    assert!((v.zoom - first.zoom).abs() < 1e-9);
    assert!(
        s.popup_log()
            .last()
            .is_some_and(|l| l.contains("said no size")),
        "{:?}",
        s.popup_log()
    );
    // A size for no open popup (the probe's, or late) is dropped.
    s.close_ext_popup("test");
    popup_says(&mut s, sized(200, 200));
    assert!(s.popup_fit().is_none());
}

#[test]
fn a_popup_stays_inside_the_page_and_a_second_click_closes_it() {
    let page = rect(800);
    let left = popup_place(
        PhysRect {
            x: 0,
            y: 5,
            w: 26,
            h: 26,
        },
        page,
        (360, 480),
        1.0,
    )
    .rect;
    assert_eq!(left.x, page.x);
    let small = popup_place(
        PhysRect {
            x: 50,
            y: 5,
            w: 26,
            h: 26,
        },
        PhysRect {
            x: 0,
            y: 36,
            w: 100,
            h: 80,
        },
        (360, 480),
        1.0,
    )
    .rect;
    assert!(
        small.x >= 0 && small.right() <= 100 && small.bottom() <= 116,
        "{small:?}"
    );
    let (mut s, fake, seen) = installed_shell(true);
    s.open("http://127.0.0.1:1/page", rect(800));
    drain(&mut s, &seen);
    s.ext_action(
        0,
        PhysRect {
            x: 700,
            y: 5,
            w: 26,
            h: 26,
        },
    );
    assert!(s.ext_popup().is_some());
    s.ext_action(
        0,
        PhysRect {
            x: 700,
            y: 5,
            w: 26,
            h: 26,
        },
    );
    assert!(s.ext_popup().is_none());
    assert!(fake.view(&Slot::overlay("t1")).is_none());
}

/// Audit 2026-12-07, finding 18, with the pages as tabs (2026-12-12): a toolbar button pressed with the settings
/// tab in front opens no popup (the tab has no page for it to act on); from the page's tab it opens.
#[test]
fn a_toolbar_popup_opens_from_a_web_tab_only() {
    let (mut s, _fake, seen) = installed_shell(true);
    s.open("http://127.0.0.1:1/page", rect(800));
    drain(&mut s, &seen);
    s.toggle_settings();
    let anchor = PhysRect {
        x: 700,
        y: 5,
        w: 26,
        h: 26,
    };
    s.ext_action(0, anchor);
    assert!(s.ext_popup().is_none());
    assert!(s.popup_log().iter().any(|l| l.contains("Settings tab")));
    s.pick("t1");
    s.ext_action(0, anchor);
    assert!(s.ext_popup().is_some());
    // The next look at the overlays keeps the popup.
    s.follow_overlay(Instant::now());
    assert!(s.ext_popup().is_some(), "{:?}", s.popup_log());
}

#[test]
fn the_probe_ignores_a_saved_session() {
    let (s, _, _) = shell();
    let mut s = s.with_extension(plan(false));
    s.restore(
        &saved(&["http://127.0.0.1:1/a", "http://127.0.0.1:1/b"], 1),
        Some("http://127.0.0.1:1/probe"),
        rect(800),
    );
    assert_eq!(order(&s), ["t1"]);
    assert_eq!(s.ext_tab(), Some("t1"));
}

#[test]
fn closing_a_sleeping_tab_closes_no_view() {
    let (mut s, fake, _) = shell();
    s.restore(
        &saved(&["http://127.0.0.1:1/a", "http://127.0.0.1:1/b"], 1),
        None,
        rect(800),
    );
    s.close_tab("t1");
    assert!(!fake.calls().contains(&Call::Close("t1".into())));
    assert!(!s.is_asleep("t1"));
    assert_eq!(s.closed().len(), 1);
    assert_eq!(s.closed()[0].tab.title, "Title 0");
    // The menu's Reload on a sleeping tab behind loads it, still behind.
    let (mut s, fake, _) = shell();
    s.restore(
        &saved(&["http://127.0.0.1:1/a", "http://127.0.0.1:1/b"], 1),
        None,
        rect(800),
    );
    s.open_menu("t1", Instant::now());
    s.menu_pick(MenuItem::Reload);
    assert!(!s.is_asleep("t1"));
    assert_eq!(fake.controllers(), 2);
    assert!(!visible(&fake, "t1"));
    assert_eq!(s.active(), Some("t2"));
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

// ---- history, bookmarks and the suggestions ----

use crate::library::StoreOp;
use fb_store::{Answer, Read, Suggestion, Write};

fn clock() -> i64 {
    1_000_000
}

/// A shell whose bookmarks came (empty), the start's ops taken.
fn records() -> (Shell, FakeWeb, Seen) {
    let (mut s, fake, seen) = shell();
    s.set_clock(clock);
    answer_bookmarks(&mut s, Vec::new());
    (s, fake, seen)
}

fn answer_bookmarks(s: &mut Shell, list: Vec<fb_store::Bookmark>) {
    let ops = s.take_store_ops();
    let token = ops
        .iter()
        .find_map(|o| match o {
            StoreOp::Read {
                token,
                read: Read::Bookmarks,
            } => Some(*token),
            _ => None,
        })
        .expect("the bookmarks are asked for at the start");
    assert!(s.on_store(token, Answer::Bookmarks(list)));
}

fn writes(s: &mut Shell) -> Vec<Write> {
    s.take_store_ops()
        .into_iter()
        .filter_map(|o| match o {
            StoreOp::Write(w) => Some(w),
            StoreOp::Read { .. } => None,
        })
        .collect()
}

fn last_read(s: &mut Shell) -> (u64, Read) {
    s.take_store_ops()
        .into_iter()
        .rev()
        .find_map(|o| match o {
            StoreOp::Read { token, read } => Some((token, read)),
            StoreOp::Write(_) => None,
        })
        .expect("a read")
}

/// The page in `tab` commits `url` with `title` and loads.
fn visit_in(s: &mut Shell, tab: &str, url: &str, title: &str) {
    s.on_event(WebEvent::Url {
        tab: tab.into(),
        url: url.into(),
    });
    s.on_event(WebEvent::Title {
        tab: tab.into(),
        title: title.into(),
    });
    s.on_event(loaded_in(tab, url));
}

#[test]
fn a_page_that_loads_is_a_visit_and_a_reload_is_not() {
    let (mut s, _, seen) = records();
    s.open("http://127.0.0.1:1/a", rect(800));
    drain(&mut s, &seen);
    visit_in(&mut s, "t1", "http://127.0.0.1:1/a", "A");
    assert_eq!(
        writes(&mut s),
        [Write::Visit {
            url: "http://127.0.0.1:1/a".into(),
            title: "A".into(),
            time: clock()
        }]
    );
    // A reload loads the same address again: no visit. A new title is kept.
    s.on_event(loaded("http://127.0.0.1:1/a"));
    s.on_event(WebEvent::Title {
        tab: "t1".into(),
        title: "A2".into(),
    });
    assert_eq!(
        writes(&mut s),
        [Write::Title {
            url: "http://127.0.0.1:1/a".into(),
            title: "A2".into()
        }]
    );
    visit_in(&mut s, "t1", "http://127.0.0.1:1/b", "B");
    assert!(matches!(writes(&mut s).as_slice(), [Write::Visit { url, .. }] if url.ends_with("/b")));
    // A failed load and the blank page are not visits.
    s.on_event(WebEvent::Loaded {
        tab: "t1".into(),
        url: "http://127.0.0.1:1/c".into(),
        ok: false,
        status: "0".into(),
        nav: 9,
    });
    visit_in(&mut s, "t1", "about:blank", "");
    assert!(writes(&mut s).is_empty());
}

/// Audit 2026-12-06, 3: a step inside the page (`history.pushState`, as YouTube and GitHub move between their
/// pages) raises no load, but is a visit; the page's later title goes to that visit.
#[test]
fn a_step_inside_the_page_is_a_visit_and_keeps_its_title() {
    let (mut s, _, seen) = records();
    s.open("http://127.0.0.1:1/a", rect(800));
    drain(&mut s, &seen);
    visit_in(&mut s, "t1", "http://127.0.0.1:1/a", "A");
    writes(&mut s);
    s.on_event(WebEvent::SameDocument {
        tab: "t1".into(),
        url: "http://127.0.0.1:1/watch?v=1".into(),
    });
    s.on_event(WebEvent::Title {
        tab: "t1".into(),
        title: "Video 1".into(),
    });
    assert_eq!(
        writes(&mut s),
        [
            Write::Visit {
                url: "http://127.0.0.1:1/watch?v=1".into(),
                title: "A".into(),
                time: clock()
            },
            Write::Title {
                url: "http://127.0.0.1:1/watch?v=1".into(),
                title: "Video 1".into()
            }
        ]
    );
    // The same step said again (a `Loaded` after a fragment step, a second event) is one visit.
    s.on_event(WebEvent::SameDocument {
        tab: "t1".into(),
        url: "http://127.0.0.1:1/watch?v=1".into(),
    });
    s.on_event(loaded("http://127.0.0.1:1/watch?v=1"));
    assert!(writes(&mut s).is_empty());
    // A step to a page the records do not keep is no visit.
    s.on_event(WebEvent::SameDocument {
        tab: "t1".into(),
        url: "about:blank#x".into(),
    });
    assert!(writes(&mut s).is_empty());
}

/// Review of PR 19, 4: a step that only changes the `#fragment` is no visit, and a tab's steps count at most once
/// a second, the newest written after (a map that moves its address as you pan).
#[test]
fn fragment_steps_are_no_visits_and_quick_steps_are_held_back() {
    static NOW: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(1_000_000);
    fn now() -> i64 {
        NOW.load(std::sync::atomic::Ordering::Relaxed)
    }
    let set = |ms: i64| NOW.store(ms, std::sync::atomic::Ordering::Relaxed);
    let (mut s, _, seen) = records();
    s.set_clock(now);
    s.open("http://127.0.0.1:1/a", rect(800));
    drain(&mut s, &seen);
    visit_in(&mut s, "t1", "http://127.0.0.1:1/a", "A");
    writes(&mut s);
    let step = |s: &mut Shell, url: &str| {
        s.on_event(WebEvent::SameDocument {
            tab: "t1".into(),
            url: url.into(),
        });
    };
    // An anchor, then its `Loaded`: no visit.
    step(&mut s, "http://127.0.0.1:1/a#part");
    s.on_event(loaded("http://127.0.0.1:1/a#part"));
    assert!(writes(&mut s).is_empty());
    // The first step is written at once; the next ones in the same second wait, and only the newest is written.
    step(&mut s, "http://127.0.0.1:1/map@1");
    assert_eq!(
        writes(&mut s),
        [Write::Visit {
            url: "http://127.0.0.1:1/map@1".into(),
            title: "A".into(),
            time: 1_000_000
        }]
    );
    set(1_000_200);
    step(&mut s, "http://127.0.0.1:1/map@2");
    set(1_000_400);
    step(&mut s, "http://127.0.0.1:1/map@3");
    s.on_event(WebEvent::Title {
        tab: "t1".into(),
        title: "Map 3".into(),
    });
    let held: Vec<Write> = writes(&mut s)
        .into_iter()
        .filter(|w| matches!(w, Write::Visit { .. }))
        .collect();
    assert!(held.is_empty(), "held back: {held:?}");
    set(1_001_000);
    assert_eq!(
        writes(&mut s),
        [Write::Visit {
            url: "http://127.0.0.1:1/map@3".into(),
            title: "Map 3".into(),
            time: 1_000_400
        }]
    );
    // A quiet tab's next step is written at once again.
    set(1_005_000);
    writes(&mut s);
    step(&mut s, "http://127.0.0.1:1/map@4");
    assert_eq!(writes(&mut s).len(), 1);
}

/// Audit 2026-12-06, 39: the arrows and Enter on a suggested address longer than the field takes (2048) open it,
/// as a click on it does; it used to close the list and load nothing.
#[test]
fn enter_on_a_long_suggestion_opens_it() {
    let (mut s, fake, seen) = records();
    s.open("http://127.0.0.1:1/a", rect(800));
    drain(&mut s, &seen);
    s.address_typed("long");
    let (token, _) = last_read(&mut s);
    let long = format!(
        "http://127.0.0.1:1/long?{}",
        "q".repeat(fb_web::url::TARGET_MAX)
    );
    s.on_store(
        token,
        Answer::Suggest(vec![Suggestion {
            url: long.clone(),
            title: String::new(),
            visits: 1,
            bookmarked: false,
            score: 1.0,
        }]),
    );
    s.suggest_move(1);
    assert_eq!(s.records().suggest_selected, Some(0));
    assert!(s.submit_address("long"));
    assert_eq!(navigations(&fake).last(), Some(&long));
    // Typed text that long is still refused.
    assert!(!s.submit_address(&long));
}

#[test]
fn a_restored_tabs_first_load_is_not_a_visit() {
    let (mut s, _, seen) = shell();
    s.set_clock(clock);
    s.restore(
        &saved(&["http://127.0.0.1:1/a", "http://127.0.0.1:1/b"], 0),
        None,
        rect(800),
    );
    drain(&mut s, &seen);
    s.take_store_ops();
    visit_in(&mut s, "t1", "http://127.0.0.1:1/a", "A");
    s.pick("t2");
    drain(&mut s, &seen);
    visit_in(&mut s, "t2", "http://127.0.0.1:1/b", "B");
    // Their titles may be said again (a title write changes no count), but no visit is recorded.
    let visits = |w: Vec<Write>| {
        w.into_iter()
            .filter(|w| matches!(w, Write::Visit { .. }))
            .count()
    };
    assert_eq!(visits(writes(&mut s)), 0);
    // A link followed from it is.
    visit_in(&mut s, "t2", "http://127.0.0.1:1/c", "C");
    assert_eq!(visits(writes(&mut s)), 1);
}

#[test]
fn the_star_and_ctrl_d_bookmark_the_page_in_front() {
    let (mut s, _, seen) = shell();
    s.open("http://127.0.0.1:1/a", rect(800));
    drain(&mut s, &seen);
    visit_in(&mut s, "t1", "http://127.0.0.1:1/a", "A");
    // Before the store's bookmarks come, the star cannot act.
    assert!(!s.view().can_star);
    assert_eq!(s.toggle_star(), None);
    answer_bookmarks(&mut s, Vec::new());
    assert!(s.view().can_star);
    assert_eq!(s.toggle_star(), Some(true));
    assert!(s.view().starred);
    assert_eq!(s.records().bookmarks.len(), 1);
    assert!(matches!(writes(&mut s).as_slice(), [Write::PutBookmark(b)] if b.title == "A"));
    s.on_key(&ctrl(vk::D), false);
    assert!(!s.view().starred);
    assert_eq!(writes(&mut s), [Write::RemoveBookmark(1)]);
    // A held Ctrl+D does not toggle again and again.
    s.on_key(&ctrl(vk::D), true);
    assert!(!s.view().starred);
    // The blank page has no star.
    s.new_blank_tab();
    assert!(!s.view().can_star);
}

#[test]
fn a_bookmark_opens_in_the_tab_in_front_and_a_folder_opens_its_pages() {
    let (mut s, fake, seen) = shell();
    s.open("about:blank", rect(800));
    drain(&mut s, &seen);
    let b = |id, parent, folder, url: &str| fb_store::Bookmark {
        id,
        parent,
        folder,
        url: url.into(),
        title: format!("b{id}"),
        position: id,
    };
    answer_bookmarks(
        &mut s,
        vec![
            b(1, None, false, "http://127.0.0.1:1/a"),
            b(2, None, true, ""),
            b(3, Some(2), false, "http://127.0.0.1:1/c"),
        ],
    );
    assert_eq!(s.records().bookmarks.len(), 2);
    assert!(s.bookmark_click(1).is_empty());
    assert_eq!(s.records().bookmarks.len(), 3);
    assert_eq!(s.bookmark_click(2), [UiAct::FocusPage]);
    assert_eq!(
        navigations(&fake).last().map(String::as_str),
        Some("http://127.0.0.1:1/c")
    );
    // The menu leaves the page live; Open in a new tab opens one in front.
    s.open_bookmark_menu(0);
    assert_eq!(s.records().bookmark_menu[0], "Open in a new tab");
    assert_eq!(s.phase(), Phase::Live);
    s.bookmark_menu_pick(0);
    assert!(s.records().bookmark_menu.is_empty());
    assert_eq!(s.tabs().len(), 2);
    assert_eq!(s.page().url, "http://127.0.0.1:1/a");
}

#[test]
fn typed_text_asks_for_suggestions_and_they_cover_the_page() {
    let (mut s, fake, seen) = records();
    s.open("http://127.0.0.1:1/a", rect(800));
    drain(&mut s, &seen);
    s.address_typed("nav");
    let (token, read) = last_read(&mut s);
    assert_eq!(
        read,
        Read::Suggest {
            text: "nav".into(),
            now: clock(),
            limit: crate::library::SUGGESTIONS_MAX
        }
    );
    assert_eq!(s.phase(), Phase::Live);
    let sug = |u: &str| Suggestion {
        url: u.into(),
        title: String::new(),
        visits: 1,
        bookmarked: false,
        score: 1.0,
    };
    assert!(s.on_store(
        token,
        Answer::Suggest(vec![
            sug("http://127.0.0.1:1/nav-1"),
            sug("http://127.0.0.1:1/nav-2")
        ])
    ));
    assert_eq!(s.records().suggestions.len(), 2);
    // The list reaches over the page: its still is taken and the page hides behind it.
    assert!(matches!(s.phase(), Phase::Capturing(_)));
    drain(&mut s, &seen);
    assert_eq!(s.phase(), Phase::Still);
    // The arrows pick the second; Enter opens it, not the typed text.
    s.suggest_move(1);
    s.suggest_move(1);
    assert_eq!(s.records().suggest_selected, Some(1));
    assert!(s.submit_address("nav"));
    assert_eq!(
        navigations(&fake).last().map(String::as_str),
        Some("http://127.0.0.1:1/nav-2")
    );
    assert!(s.records().suggestions.is_empty());
    assert_eq!(s.phase(), Phase::Live);
    // A click on a row opens it too.
    s.address_typed("na");
    let (token, _) = last_read(&mut s);
    s.on_store(
        token,
        Answer::Suggest(vec![sug("http://127.0.0.1:1/nav-1")]),
    );
    assert_eq!(s.pick_suggestion(0), [UiAct::FocusPage]);
    assert_eq!(
        navigations(&fake).last().map(String::as_str),
        Some("http://127.0.0.1:1/nav-1")
    );
    assert_eq!(s.phase(), Phase::Live);
}

#[test]
fn enter_after_more_typing_opens_the_typed_text_not_the_old_row() {
    let (mut s, fake, seen) = records();
    s.open("http://127.0.0.1:1/a", rect(800));
    drain(&mut s, &seen);
    s.address_typed("nav");
    let (token, _) = last_read(&mut s);
    let sug = |u: &str| Suggestion {
        url: u.into(),
        title: String::new(),
        visits: 1,
        bookmarked: false,
        score: 1.0,
    };
    s.on_store(
        token,
        Answer::Suggest(vec![sug("http://127.0.0.1:1/nav-1")]),
    );
    s.suggest_move(1);
    assert_eq!(s.records().suggest_selected, Some(0));
    // One more letter; Enter comes before the store's new answer.
    s.address_typed("http://127.0.0.1:1/other");
    assert!(s.submit_address("http://127.0.0.1:1/other"));
    assert_eq!(
        navigations(&fake).last().map(String::as_str),
        Some("http://127.0.0.1:1/other")
    );
}

#[test]
fn a_click_away_from_the_list_closes_it_and_the_page_comes_back() {
    let (mut s, _fake, seen) = records();
    s.open("http://127.0.0.1:1/a", rect(800));
    drain(&mut s, &seen);
    s.address_typed("nav");
    let (token, _) = last_read(&mut s);
    s.on_store(
        token,
        Answer::Suggest(vec![Suggestion {
            url: "http://127.0.0.1:1/nav-1".into(),
            title: String::new(),
            visits: 1,
            bookmarked: false,
            score: 1.0,
        }]),
    );
    drain(&mut s, &seen);
    assert_eq!(s.phase(), Phase::Still);
    // The window's dismiss area over the page (`suggest-dismissed`) ends the list.
    s.end_suggest();
    assert!(s.records().suggestions.is_empty());
    drain(&mut s, &seen);
    assert_eq!(s.phase(), Phase::Live);
}

#[test]
fn an_address_from_the_records_that_is_not_a_web_page_is_not_opened() {
    let (mut s, fake, seen) = records();
    s.open("http://127.0.0.1:1/a", rect(800));
    drain(&mut s, &seen);
    let before = navigations(&fake).len();
    s.address_typed("x");
    let (token, _) = last_read(&mut s);
    s.on_store(
        token,
        Answer::Suggest(vec![Suggestion {
            url: "javascript:alert(1)".into(),
            title: "x".into(),
            visits: 1,
            bookmarked: false,
            score: 1.0,
        }]),
    );
    assert_eq!(s.pick_suggestion(0), [UiAct::FocusPage]);
    assert_eq!(navigations(&fake).len(), before);
    // The history page's row, the same.
    s.on_key(&ctrl(vk::H), false);
    let (token, _) = last_read(&mut s);
    s.on_store(
        token,
        Answer::History(vec![fb_store::HistoryEntry {
            url: "file:///C:/secret.txt".into(),
            title: String::new(),
            visits: 1,
            last_visit: 1,
        }]),
    );
    s.history_open_row(0);
    assert_eq!(navigations(&fake).len(), before);
    assert!(from_records("https://ok.example/").is_some());
    assert!(from_records("JAVASCRIPT:alert(1)").is_none());
    // A long visited address (a redirect, a link) still opens from the records.
    let long = format!("https://ok.example/{}", "a".repeat(4000));
    assert_eq!(from_records(&long), Some(long.clone()));
}

#[test]
fn ctrl_h_opens_the_history_tab_and_a_row_opens_in_its_place() {
    let (mut s, fake, seen) = records();
    s.open("http://127.0.0.1:1/a", rect(800));
    drain(&mut s, &seen);
    assert_eq!(s.on_key(&ctrl(vk::H), false), [UiAct::FocusHistory]);
    let (token, read) = last_read(&mut s);
    assert!(matches!(read, Read::History { ref text, .. } if text.is_empty()));
    assert!(s.records().history.is_some());
    // Its own tab: nothing of the page to cover.
    assert_eq!(s.phase(), Phase::Live);
    let entry = fb_store::HistoryEntry {
        url: "http://127.0.0.1:1/z".into(),
        title: "Z".into(),
        visits: 2,
        last_visit: 5,
    };
    assert!(s.on_store(token, Answer::History(vec![entry])));
    assert_eq!(s.records().history.unwrap().entries.len(), 1);
    s.history_delete_last(60);
    let w = writes(&mut s);
    assert_eq!(
        w,
        [Write::DeleteRange {
            from: clock() - 3_600_000,
            to: clock() + 60_000
        }]
    );
    assert_eq!(s.history_open_row(0), [UiAct::FocusPage]);
    assert!(s.records().history.is_none());
    assert_eq!(
        fake.view(&Slot::page(s.active().unwrap())).map(|v| v.url),
        Some("http://127.0.0.1:1/z".to_string())
    );
    assert!(s.app_tab(AppPage::History).is_none(), "the tab went there");
    assert_eq!(s.phase(), Phase::Live);
    // Ctrl+H twice: open, then the history tab stays (one tab, in front).
    s.on_key(&ctrl(vk::H), false);
    assert_eq!(s.on_key(&ctrl(vk::H), false), [UiAct::FocusHistory]);
    assert!(s.records().history.is_some());
}

#[test]
fn the_history_page_closes_when_another_tab_comes_to_the_front_or_the_page_goes() {
    let (mut s, _, seen) = records();
    s.open("http://127.0.0.1:1/a", rect(800));
    s.new_tab("http://127.0.0.1:1/b", Place::End, true);
    drain(&mut s, &seen);
    // A click on another tab.
    s.toggle_history();
    drain(&mut s, &seen);
    assert_eq!(s.phase(), Phase::Live);
    s.pick("t1");
    assert!(s.records().history.is_none());
    assert_eq!(s.phase(), Phase::Live);
    // An address typed and entered.
    s.toggle_history();
    drain(&mut s, &seen);
    assert!(s.submit_address("http://127.0.0.1:1/c"));
    assert!(s.records().history.is_none());
    assert_eq!(s.phase(), Phase::Live);
    // A new tab, and a second launch's address.
    s.toggle_history();
    s.new_blank_tab();
    assert!(s.records().history.is_none());
    assert_eq!(s.phase(), Phase::Live);
    s.toggle_history();
    s.open_handed("http://127.0.0.1:1/d");
    assert!(s.records().history.is_none());
    assert_eq!(s.phase(), Phase::Live);
    // The bookmark menu closes on a key too.
    assert_eq!(s.toggle_star(), Some(true));
    s.open_bookmark_menu(0);
    assert!(!s.records().bookmark_menu.is_empty());
    s.on_key(&ctrl(vk::R), false);
    assert!(s.records().bookmark_menu.is_empty());
}

#[test]
fn a_store_that_failed_is_said_and_the_browser_goes_on() {
    let (mut s, _, seen) = shell();
    s.open("http://127.0.0.1:1/a", rect(800));
    drain(&mut s, &seen);
    let (token, _) = last_read(&mut s);
    assert!(s.on_store(token, Answer::Failed("not open".into())));
    assert_eq!(s.library().error(), Some("not open"));
    assert!(!s.view().can_star);
    assert!(s.submit_address("http://127.0.0.1:1/b"));
}

// ---- tab sleeping ----

const SEC: Duration = Duration::from_secs(1);

/// Three loaded tabs (t3 in front) that sleep after 5 s (level 1) and 30 s (level 2).
fn sleepy() -> (Shell, FakeWeb, Seen) {
    let (s, fake, seen) = three();
    let mut s = s.with_sleep(SleepConfig {
        on: true,
        suspend_after: 5 * SEC,
        discard_after: 30 * SEC,
        pinned_awake: true,
    });
    for (t, u) in [("t1", "a"), ("t2", "b"), ("t3", "c")] {
        s.on_event(loaded_in(t, &format!("http://127.0.0.1:1/{u}")));
    }
    drain(&mut s, &seen);
    (s, fake, seen)
}

/// The scroll reads the shell asked of the tab, by id.
fn reads(fake: &FakeWeb, tab: &str) -> Vec<u64> {
    fake.calls()
        .into_iter()
        .filter_map(|c| match c {
            Call::Script(t, id, js) if t == tab && js == SCROLL_READ => Some(id),
            _ => None,
        })
        .collect()
}

/// Answers the tab's last scroll read with `json`.
fn answer(s: &mut Shell, fake: &FakeWeb, seen: &Seen, tab: &str, json: &str) {
    let id = *reads(fake, tab).last().expect("a scroll read");
    assert!(id >= OWN_SCRIPTS);
    s.on_event(WebEvent::Script {
        id,
        result: Ok(json.into()),
    });
    drain(s, seen);
}

fn count(fake: &FakeWeb, want: &Call) -> usize {
    fake.calls().iter().filter(|c| *c == want).count()
}

#[test]
fn a_tab_behind_suspends_then_closes_and_comes_back_at_its_scroll() {
    let (mut s, fake, seen) = sleepy();
    let t0 = Instant::now();
    s.tick(t0);
    s.tick(t0 + 4 * SEC);
    assert!(reads(&fake, "t1").is_empty());
    // Level 1: the scroll is read first, then the engine is asked to suspend.
    s.tick(t0 + 5 * SEC);
    assert_eq!(reads(&fake, "t1").len(), 1);
    assert_eq!(reads(&fake, "t2").len(), 1);
    assert!(reads(&fake, "t3").is_empty(), "the front tab never sleeps");
    // The e2e's answers never hold the shell's own.
    answer(&mut s, &fake, &seen, "t1", "[0,1234]");
    answer(&mut s, &fake, &seen, "t2", "[0,0]");
    assert!(s.scripts().is_empty());
    assert_eq!(count(&fake, &Call::Suspend("t1".into())), 1);
    assert_eq!(s.sleep_level("t1"), Level::Suspended);
    assert_eq!(s.view().rows[0].sleep, 1);
    assert!(fake.probe("t1").unwrap().suspended);
    // Asked once only.
    s.tick(t0 + 10 * SEC);
    assert_eq!(reads(&fake, "t1").len(), 1);
    // Level 2: the suspended page is not woken to be read again (its position was read before level 1); its
    // view closes at once.
    s.tick(t0 + 30 * SEC);
    assert_eq!(reads(&fake, "t1").len(), 1);
    assert!(!fake.calls().contains(&Call::Resume("t1".into())));
    assert!(fake.calls().contains(&Call::Close("t1".into())));
    assert_eq!(s.sleep_level("t1"), Level::Discarded);
    assert_eq!(s.view().rows[0].sleep, 2);
    assert_eq!(fake.controllers(), 1);
    assert_eq!(s.page_of("t1").unwrap().url, "http://127.0.0.1:1/a");
    // Nothing more while it has no view.
    s.tick(t0 + 100 * SEC);
    assert_eq!(reads(&fake, "t1").len(), 1);
    // A click loads the same address; the first good load puts the scroll back.
    s.pick("t1");
    assert_eq!(
        fake.view(&Slot::page("t1")).unwrap().url,
        "http://127.0.0.1:1/a"
    );
    assert_eq!(s.sleep_level("t1"), Level::Awake);
    drain(&mut s, &seen);
    s.on_event(loaded_in("t1", "http://127.0.0.1:1/a"));
    let back = fake.calls().into_iter().any(|c| {
            matches!(c, Call::Script(t, id, js) if t == "t1" && id >= OWN_SCRIPTS && js == "window.scrollTo(0, 1234)")
        });
    assert!(back, "the scroll position is put back");
    // A tab at the top gets no scroll script; its load is not a visit (it was one before).
    s.pick("t2");
    drain(&mut s, &seen);
    s.on_event(loaded_in("t2", "http://127.0.0.1:1/b"));
    assert!(!fake.calls().into_iter().any(|c| {
        matches!(c, Call::Script(t, _, js) if t == "t2" && js.starts_with("window.scrollTo"))
    }));
}

#[test]
fn a_hung_scroll_read_goes_on_without_it() {
    let (mut s, fake, _seen) = sleepy();
    let t0 = Instant::now();
    s.tick(t0);
    s.tick(t0 + 30 * SEC);
    assert_eq!(reads(&fake, "t1").len(), 1);
    s.tick(t0 + 31 * SEC);
    assert!(!fake.calls().contains(&Call::Close("t1".into())));
    s.tick(t0 + 32 * SEC);
    assert!(fake.calls().contains(&Call::Close("t1".into())));
    // Its reads were not asked again meanwhile.
    assert_eq!(reads(&fake, "t1").len(), 1);
}

#[test]
fn audio_downloads_keep_awake_and_pinned_tabs_never_sleep() {
    let dir = tempfile::tempdir().unwrap();
    let (s, fake, seen) = shell_with(Some(dir.path().to_path_buf()));
    let mut s = s.with_sleep(SleepConfig {
        on: true,
        suspend_after: 5 * SEC,
        discard_after: 30 * SEC,
        pinned_awake: true,
    });
    s.open("http://127.0.0.1:1/a", rect(800));
    for u in ["b", "c", "d", "e"] {
        s.new_tab(&format!("http://127.0.0.1:1/{u}"), Place::End, true);
    }
    for t in ["t1", "t2", "t3", "t4", "t5"] {
        s.on_event(loaded_in(t, "http://127.0.0.1:1/x"));
    }
    drain(&mut s, &seen);
    // t1 plays sound, t2 downloads, t3 is kept awake, t4 is pinned; t5 is in front.
    s.on_event(WebEvent::Audio {
        tab: "t1".into(),
        playing: true,
    });
    s.on_event(WebEvent::Download {
        tab: "t2".into(),
        id: 7,
        file: "big.bin".into(),
        host: "127.0.0.1".into(),
        url: "http://127.0.0.1:1/big.bin".into(),
    });
    s.toggle_keep_awake("t3");
    s.toggle_pin("t4");
    assert_eq!(s.sleep_guard("t1"), Some(fb_tabs::sleep::Guard::Audio));
    assert_eq!(s.sleep_guard("t2"), Some(fb_tabs::sleep::Guard::Download));
    assert_eq!(s.sleep_guard("t3"), Some(fb_tabs::sleep::Guard::KeepAwake));
    assert_eq!(s.sleep_guard("t4"), Some(fb_tabs::sleep::Guard::Pinned));
    assert_eq!(s.sleep_guard("t5"), Some(fb_tabs::sleep::Guard::Front));
    let t0 = Instant::now();
    for t in [0, 5, 30, 3600] {
        s.tick(t0 + t * SEC);
    }
    for t in ["t1", "t2", "t3", "t4", "t5"] {
        assert!(reads(&fake, t).is_empty(), "{t} must stay awake");
    }
    // "Sleep now" on the downloading tab does nothing either.
    s.sleep_now("t2", t0);
    assert!(reads(&fake, "t2").is_empty());
    // The sound stops and the download ends: their clocks start from then.
    s.on_event(WebEvent::Audio {
        tab: "t1".into(),
        playing: false,
    });
    s.on_event(WebEvent::DownloadProgress {
        id: 7,
        received: 1,
        total: Some(1),
        state: fb_web::DownloadState::Done,
    });
    s.tick(t0 + 3601 * SEC);
    assert!(reads(&fake, "t1").is_empty() && reads(&fake, "t2").is_empty());
    s.tick(t0 + 3606 * SEC);
    assert_eq!(reads(&fake, "t1").len(), 1);
    assert_eq!(reads(&fake, "t2").len(), 1);
    // Let go of "keep awake": it may sleep again.
    s.toggle_keep_awake("t3");
    s.tick(t0 + 3607 * SEC);
    s.tick(t0 + 3612 * SEC);
    assert_eq!(reads(&fake, "t3").len(), 1);
}

#[test]
fn a_pinned_tab_sleeps_when_the_setting_says_so() {
    let (s, fake, _seen) = sleepy();
    let mut s = s.with_sleep(SleepConfig {
        on: true,
        suspend_after: 5 * SEC,
        discard_after: 30 * SEC,
        pinned_awake: false,
    });
    s.toggle_pin("t1");
    let t0 = Instant::now();
    s.tick(t0);
    s.tick(t0 + 5 * SEC);
    assert_eq!(reads(&fake, "t1").len(), 1);
}

#[test]
fn the_menu_puts_a_tab_behind_to_sleep_now_and_keeps_one_awake() {
    let (mut s, fake, seen) = sleepy();
    let now = Instant::now();
    // The front tab stays.
    s.sleep_now("t3", now);
    assert!(reads(&fake, "t3").is_empty());
    // A kept-awake tab behind still sleeps when the person asks.
    s.toggle_keep_awake("t1");
    s.open_menu("t1", now);
    s.menu_pick(MenuItem::Sleep);
    answer(&mut s, &fake, &seen, "t1", "[0,40]");
    assert_eq!(s.sleep_level("t1"), Level::Discarded);
    assert!(s.kept_awake("t1"));
    // The menu's rows 4 and 5.
    assert_eq!(MenuItem::of_index(4), Some(MenuItem::Sleep));
    assert_eq!(MenuItem::of_index(5), Some(MenuItem::KeepAwake));
    // Keep awake on a suspended tab wakes it.
    let t0 = Instant::now();
    s.tick(t0);
    s.tick(t0 + 5 * SEC);
    answer(&mut s, &fake, &seen, "t2", "[0,0]");
    assert_eq!(s.sleep_level("t2"), Level::Suspended);
    s.open_menu("t2", t0);
    s.menu_pick(MenuItem::KeepAwake);
    assert!(fake.calls().contains(&Call::Resume("t2".into())));
    assert_eq!(s.sleep_level("t2"), Level::Awake);
    assert!(s.view().rows[1].keep_awake);
    // Kept awake is saved, and comes back with a restore and a reopen.
    let saved = s.session();
    assert!(saved.tabs[0].awake && saved.tabs[1].awake && !saved.tabs[2].awake);
    let (mut r, _, _) = shell();
    r.restore(&saved, None, rect(800));
    assert!(r.kept_awake("t1") && r.kept_awake("t2") && !r.kept_awake("t3"));
    s.close_tab("t2");
    assert!(s.closed().last().unwrap().tab.awake);
    s.reopen_closed();
    let back = s.active().unwrap().to_string();
    assert!(s.kept_awake(&back));
}

#[test]
fn fronting_or_reloading_a_suspended_tab_wakes_it() {
    let (mut s, fake, seen) = sleepy();
    let t0 = Instant::now();
    s.tick(t0);
    s.tick(t0 + 5 * SEC);
    answer(&mut s, &fake, &seen, "t1", "[0,0]");
    answer(&mut s, &fake, &seen, "t2", "[0,0]");
    assert_eq!(s.sleep_level("t1"), Level::Suspended);
    s.pick("t1");
    assert!(fake.calls().contains(&Call::Resume("t1".into())));
    assert_eq!(s.sleep_level("t1"), Level::Awake);
    // A reload of a tab behind (the menu's) wakes it: its page loads again.
    s.on_event(WebEvent::Loading {
        tab: "t2".into(),
        url: "http://127.0.0.1:1/t2".into(),
        nav: 11,
    });
    assert_eq!(s.sleep_level("t2"), Level::Awake);
    // An answer for a tab that is now in front does not suspend it.
    s.tick(t0 + 100 * SEC);
    s.on_event(WebEvent::Suspended {
        tab: "t1".into(),
        ok: true,
    });
    assert_eq!(s.sleep_level("t1"), Level::Awake);
}

/// The shell's own `scrollTo` scripts in the tab.
fn scrolls(fake: &FakeWeb, tab: &str) -> usize {
    fake.calls()
            .into_iter()
            .filter(|c| matches!(c, Call::Script(t, _, js) if t == tab && js.starts_with("window.scrollTo")))
            .count()
}

/// t1 and t2 at level 1, t1 read at 1234.
fn suspended_pair() -> (Shell, FakeWeb, Seen, Instant) {
    let (mut s, fake, seen) = sleepy();
    let t0 = Instant::now();
    s.tick(t0);
    s.tick(t0 + 5 * SEC);
    answer(&mut s, &fake, &seen, "t1", "[0,1234]");
    answer(&mut s, &fake, &seen, "t2", "[0,0]");
    assert_eq!(s.sleep_level("t1"), Level::Suspended);
    (s, fake, seen, t0)
}

#[test]
fn a_position_read_for_level_1_never_lands_on_another_page() {
    // Suspended, fronted (no reload), then sent elsewhere: no scroll.
    let (mut s, fake, seen, _) = suspended_pair();
    s.pick("t1");
    drain(&mut s, &seen);
    s.on_event(WebEvent::Url {
        tab: "t1".into(),
        url: "http://127.0.0.1:1/other".into(),
    });
    s.on_event(loaded_in("t1", "http://127.0.0.1:1/other"));
    s.on_event(loaded_in("t1", "http://127.0.0.1:1/a"));
    assert_eq!(scrolls(&fake, "t1"), 0);
    // At level 2, woken, then sent elsewhere before its first load ends: the other page is not scrolled, and
    // the position is gone after that load.
    let (mut s, fake, seen, t0) = suspended_pair();
    s.tick(t0 + 30 * SEC);
    assert_eq!(s.sleep_level("t1"), Level::Discarded);
    s.pick("t1");
    drain(&mut s, &seen);
    s.on_event(loaded_in("t1", "http://127.0.0.1:1/elsewhere"));
    s.on_event(loaded_in("t1", "http://127.0.0.1:1/a"));
    assert_eq!(scrolls(&fake, "t1"), 0);
}

#[test]
fn a_tab_awake_since_its_last_read_goes_to_level_2_at_the_new_position() {
    // Woken from level 1, scrolled to the top, behind again: the level-2 read says [0,0] and the old 1234 is
    // not put back.
    let (mut s, fake, seen, t0) = suspended_pair();
    s.pick("t1");
    s.pick("t3");
    drain(&mut s, &seen);
    let t1 = t0 + 100 * SEC;
    s.tick(t1);
    s.tick(t1 + 30 * SEC);
    answer(&mut s, &fake, &seen, "t1", "[0,0]");
    assert_eq!(s.sleep_level("t1"), Level::Discarded);
    s.pick("t1");
    drain(&mut s, &seen);
    s.on_event(loaded_in("t1", "http://127.0.0.1:1/a"));
    assert_eq!(scrolls(&fake, "t1"), 0);
}

#[test]
fn an_open_overlay_leaves_the_front_page_at_the_normal_memory_target() {
    let (mut s, fake, seen) = three();
    let now = Instant::now();
    assert!(!fake.probe("t3").unwrap().memory_low);
    assert!(fake.probe("t1").unwrap().memory_low && fake.probe("t2").unwrap().memory_low);
    cover(&mut s, now);
    drain(&mut s, &seen);
    assert!(!visible(&fake, "t3"), "the overlay hides the page");
    assert!(!fake.probe("t3").unwrap().memory_low);
    uncover(&mut s);
    // A new front tab gets the normal target and the old one goes Low.
    s.pick("t1");
    drain(&mut s, &seen);
    assert!(!fake.probe("t1").unwrap().memory_low);
    assert!(fake.probe("t3").unwrap().memory_low);
}

#[test]
fn pinning_a_suspended_tab_wakes_it() {
    let (mut s, fake, _seen, _) = suspended_pair();
    s.toggle_pin("t1");
    assert!(fake.calls().contains(&Call::Resume("t1".into())));
    assert_eq!(s.sleep_level("t1"), Level::Awake);
    assert!(!fake.probe("t1").unwrap().suspended);
    assert_eq!(s.sleep_guard("t1"), Some(fb_tabs::sleep::Guard::Pinned));
}

#[test]
fn a_gone_page_leaves_no_sound_or_level_behind() {
    let (mut s, _fake, seen, _) = suspended_pair();
    s.on_event(WebEvent::Audio {
        tab: "t2".into(),
        playing: true,
    });
    for t in ["t1", "t2"] {
        s.on_event(WebEvent::Gone {
            tab: t.into(),
            why: "the renderer ended".into(),
        });
    }
    assert_eq!(s.sleep_level("t1"), Level::Awake);
    assert!(!s.playing("t2"));
    // A dead page behind is not busy for ever: it may go to level 2, which frees its view.
    assert_eq!(s.sleep_guard("t2"), None);
    // A reload makes a new view that starts silent.
    s.on_event(WebEvent::Audio {
        tab: "t2".into(),
        playing: true,
    });
    s.pick("t2");
    s.go(Nav::Reload);
    drain(&mut s, &seen);
    assert!(!s.playing("t2"));
}

#[test]
fn a_guard_during_the_read_lets_level_1_be_asked_again() {
    let (mut s, fake, seen) = sleepy();
    let t0 = Instant::now();
    s.tick(t0);
    s.tick(t0 + 5 * SEC);
    s.on_event(WebEvent::Audio {
        tab: "t1".into(),
        playing: true,
    });
    answer(&mut s, &fake, &seen, "t1", "[0,10]");
    assert_eq!(count(&fake, &Call::Suspend("t1".into())), 0);
    s.tick(t0 + 6 * SEC);
    s.on_event(WebEvent::Audio {
        tab: "t1".into(),
        playing: false,
    });
    s.tick(t0 + 7 * SEC);
    s.tick(t0 + 12 * SEC);
    answer(&mut s, &fake, &seen, "t1", "[0,10]");
    assert_eq!(count(&fake, &Call::Suspend("t1".into())), 1);
    assert_eq!(s.sleep_level("t1"), Level::Suspended);
}

#[test]
fn a_page_that_begins_to_load_during_the_read_keeps_its_navigation() {
    let (mut s, fake, seen) = sleepy();
    let t0 = Instant::now();
    s.tick(t0);
    s.tick(t0 + 30 * SEC);
    s.on_event(WebEvent::Loading {
        tab: "t1".into(),
        url: "http://127.0.0.1:1/next".into(),
        nav: 12,
    });
    answer(&mut s, &fake, &seen, "t1", "[0,10]");
    assert!(!fake.calls().contains(&Call::Close("t1".into())));
    assert_eq!(s.sleep_level("t1"), Level::Awake);
}

#[test]
fn sleep_now_during_a_level_1_read_closes_the_view() {
    let (mut s, fake, seen) = sleepy();
    let t0 = Instant::now();
    s.tick(t0);
    s.tick(t0 + 5 * SEC);
    assert_eq!(reads(&fake, "t1").len(), 1);
    s.sleep_now("t1", t0 + 5 * SEC);
    answer(&mut s, &fake, &seen, "t1", "[0,10]");
    assert_eq!(s.sleep_level("t1"), Level::Discarded);
    // Sleep now on a suspended tab closes it without waking it to read.
    answer(&mut s, &fake, &seen, "t2", "[0,0]");
    assert_eq!(s.sleep_level("t2"), Level::Suspended);
    s.sleep_now("t2", t0 + 6 * SEC);
    assert_eq!(s.sleep_level("t2"), Level::Discarded);
    assert_eq!(reads(&fake, "t2").len(), 1);
}

#[test]
fn the_menu_offers_sleep_now_only_where_it_acts() {
    let dir = tempfile::tempdir().unwrap();
    let (mut s, _fake, seen) = shell_with(Some(dir.path().to_path_buf()));
    s.open("http://127.0.0.1:1/a", rect(800));
    s.new_tab("http://127.0.0.1:1/b", Place::End, true);
    s.new_tab("http://127.0.0.1:1/c", Place::End, true);
    drain(&mut s, &seen);
    // Still loading: nothing to put to sleep yet.
    assert!(!s.view().rows[0].can_sleep);
    for t in ["t1", "t2", "t3"] {
        s.on_event(loaded_in(t, "http://127.0.0.1:1/x"));
    }
    s.on_event(WebEvent::Download {
        tab: "t2".into(),
        id: 7,
        file: "big.bin".into(),
        host: "127.0.0.1".into(),
        url: "http://127.0.0.1:1/big.bin".into(),
    });
    let rows = s.view().rows;
    assert!(rows[0].can_sleep);
    assert!(!rows[1].can_sleep, "a download under way");
    assert!(!rows[2].can_sleep, "the front tab");
}

#[test]
fn a_page_woken_by_a_call_or_an_old_answer_is_awake() {
    let (mut s, fake, seen, _) = suspended_pair();
    // A call into the page (a script, a find) woke it: the engine says so.
    s.on_event(WebEvent::Resumed { tab: "t1".into() });
    assert_eq!(s.sleep_level("t1"), Level::Awake);
    // An answer that comes after the tab was fronted and left again does not mark it.
    s.pick("t2");
    s.pick("t3");
    drain(&mut s, &seen);
    s.on_event(WebEvent::Suspended {
        tab: "t2".into(),
        ok: true,
    });
    assert_eq!(s.sleep_level("t2"), Level::Awake);
    assert!(!fake.probe("t2").unwrap().suspended);
}

#[test]
fn closing_a_sleeping_tab_forgets_it_and_off_means_never() {
    let (mut s, fake, seen) = sleepy();
    let t0 = Instant::now();
    s.tick(t0);
    s.tick(t0 + 5 * SEC);
    answer(&mut s, &fake, &seen, "t1", "[0,0]");
    s.close_tab("t1");
    assert_eq!(s.sleep_level("t1"), Level::Awake);
    let (s2, fake2, _) = sleepy();
    let mut s2 = s2.with_sleep(SleepConfig {
        on: false,
        ..SleepConfig::default()
    });
    s2.tick(t0);
    s2.tick(t0 + 7200 * SEC);
    assert!(reads(&fake2, "t1").is_empty());
}

#[test]
fn a_scroll_answer_is_two_numbers_not_both_zero() {
    assert_eq!(scroll_of("[0,1234]"), Some((0.0, 1234.0)));
    assert_eq!(scroll_of("[12.5,3]"), Some((12.5, 3.0)));
    assert_eq!(scroll_of("[0,0]"), None);
    assert_eq!(scroll_of("null"), None);
    assert_eq!(scroll_of("[\"a\",1]"), None);
    assert_eq!(scroll_of("not json"), None);
}

// ---- the internal pages as tabs (Max, 2026-12-12; PR 16 made them pages of the tab before) ----

const PAGES: [InternalPage; 6] = [
    InternalPage::History,
    InternalPage::Downloads,
    InternalPage::Shield,
    InternalPage::Extensions,
    InternalPage::Settings,
    InternalPage::Setup,
];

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

/// A shell with one tab at a page, then the internal page `page` in its tab, in front.
fn with_page(page: InternalPage) -> (Shell, FakeWeb, Seen) {
    let (mut s, fake, seen) = shell();
    s.open("https://a.example/", rect(800));
    drain(&mut s, &seen);
    s.on_event(WebEvent::Url {
        tab: "t1".into(),
        url: "https://a.example/".into(),
    });
    s.on_event(loaded("https://a.example/"));
    assert_eq!(s.open_page(page), vec![page.focus()]);
    drain(&mut s, &seen);
    assert_eq!(s.internal_page(), Some(page));
    assert_eq!(s.app_page_of(s.active().unwrap()), Some(AppPage::of(page)));
    (s, fake, seen)
}

/// The address the view of the tab in front was opened at.
fn front_view_url(s: &Shell, fake: &FakeWeb) -> String {
    fake.view(&Slot::page(s.active().unwrap()))
        .map(|v| v.url)
        .unwrap_or_default()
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
        let web_tab = s.tabs.ids()[0].clone();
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

#[test]
fn the_popup_log_names_why_a_popup_closed() {
    let (mut s, _, seen) = installed_shell(true);
    s.open("http://127.0.0.1:1/page", rect(800));
    drain(&mut s, &seen);
    let anchor = PhysRect {
        x: 700,
        y: 5,
        w: 26,
        h: 26,
    };
    assert!(s.ext_action(0, anchor).is_empty());
    drain(&mut s, &seen);
    s.toggle_history();
    drain(&mut s, &seen);
    let log = s.popup_log();
    assert!(log[0].starts_with("open chrome-extension://"), "{log:?}");
    // The history tab came to the front (2026-12-12: the pages are tabs).
    assert_eq!(log[1], "close: another tab in front");
}

/// Max's path (PR 16): the pointer rests on the button (its tooltip shows in its own window since PR 23, the page
/// stays live), then the click opens the popup, which stays.
#[test]
fn a_click_after_the_tooltip_opens_the_popup_and_it_stays() {
    let (mut s, _, seen) = installed_shell(true);
    s.open("http://127.0.0.1:1/page", rect(800));
    drain(&mut s, &seen);
    assert_eq!(s.phase(), Phase::Live);
    let anchor = PhysRect {
        x: 700,
        y: 5,
        w: 26,
        h: 26,
    };
    assert!(s.ext_action(0, anchor).is_empty());
    drain(&mut s, &seen);
    assert!(s.ext_popup_open(), "{:?}", s.popup_log());
    assert_eq!(s.popup_log().len(), 1, "{:?}", s.popup_log());
}
