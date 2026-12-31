//! Tests of `shell/ext.rs`.

use super::*;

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
        Some((Tool::Settings, MenuAct::ManageToolbar))
    );
    // That row shows the list of every button in the same menu, and a check mark keeps it up; its last row does not.
    assert!(s.tool_menu().is_some());
    let list = || {
        let rows = crate::toolbar::manage_rows(crate::toolbar::Pins::default(), &[], |_| false);
        (rows.len(), Tool::Manage(rows))
    };
    s.swap_tool_menu(list().1);
    assert!(matches!(
        s.tool_menu_pick(1),
        Some((Tool::Manage(_), MenuAct::Toggle(1)))
    ));
    assert_eq!(s.tool_menu(), Some(&list().1));
    assert!(matches!(
        s.tool_menu_pick(list().0),
        Some((_, MenuAct::ToolbarSettings))
    ));
    assert_eq!(s.tool_menu_pick(0), None, "closed");
    s.swap_tool_menu(list().1);
    assert_eq!(s.tool_menu(), None, "nothing to swap");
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
fn scripts_and_devtools_calls_go_to_the_front_tab_or_the_popup() {
    let (s, fake, _) = shell();
    let mut s = s.with_extension(plan(true));
    s.open("about:blank", rect(100));
    s.new_tab("about:blank", Place::End, true);
    s.run_script(false, 1, "1+1");
    s.run_script(true, 2, "document.title");
    s.run_cdp(None, 3, "Runtime.evaluate", "{}");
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
fn get_extensions_never_shows_the_tab_under_the_page_on_its_way_to_the_store() {
    // Max's flash (PR 14): the page closed first, so the tab under it showed live for a moment.
    let (s, fake, seen) = shell();
    let mut s = s.with_store(Some(StoreSite::real()));
    s.open("http://127.0.0.1:1/page", rect(800));
    drain(&mut s, &seen);
    let first = s.active().unwrap().to_string();
    s.toggle_extensions();
    s.still_arrived(&first, s.win.air.token, Some(vec![1]));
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

/// Stay ready after closing: no page is asked for until the window shows, with extensions to settle and without.
#[test]
fn a_waiting_copy_opens_its_first_page_only_when_the_window_shows() {
    for with_ext in [false, true] {
        let (mut s, fake, seen) = if with_ext {
            installed_shell(true)
        } else {
            shell()
        };
        let page = "http://127.0.0.1:1/page";
        let went = |f: &FakeWeb| {
            (f.calls().iter()).any(|c| matches!(c, Call::Navigate(_, u) if u == page))
        };
        s.stand_by();
        s.open(page, rect(800));
        drain(&mut s, &seen);
        assert!(matches!(&fake.calls()[0], Call::Open { url, .. } if url == START_PAGE));
        assert!(
            !s.standby_tick(Instant::now()),
            "the extensions have settled"
        );
        assert!(!went(&fake), "with an extension: {with_ext}");
        s.leave_standby();
        assert!(went(&fake), "with an extension: {with_ext}");
        assert!(s.held().is_none() && s.hold_tab.is_none());
    }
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
