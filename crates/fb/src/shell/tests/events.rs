//! Tests of `shell/events.rs`.

use super::*;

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

#[test]
fn a_pages_popup_opens_as_a_tab_beside_it() {
    let (mut s, fake, _) = three();
    s.pick("t1");
    s.on_event(WebEvent::NewTab {
        tab: "t1".into(),
        url: "http://127.0.0.1:1/popup".into(),
        behind: false,
        link: false,
        ask: None,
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

/// The answers to the pages' requests for a window, in order.
fn window_answers(fake: &FakeWeb) -> Vec<(u64, Option<String>)> {
    fake.calls()
        .into_iter()
        .filter_map(|c| match c {
            fb_web::fake::Call::Window(ask, tab) => Some((ask, tab)),
            _ => None,
        })
        .collect()
}

fn ask_window(s: &mut Shell, tab: &str, url: &str, ask: u64) {
    s.on_event(WebEvent::NewTab {
        tab: tab.into(),
        url: url.into(),
        behind: false,
        link: false,
        ask: Some(ask),
    });
}

fn closes_itself(s: &mut Shell, tab: &str) -> Vec<UiAct> {
    s.on_event(WebEvent::Note {
        tab: tab.into(),
        note: fb_web::WebNote::new(fb_web::NoteKind::CloseIgnored, "", ""),
    })
}

#[test]
fn a_pages_window_becomes_the_new_tabs_view_and_its_close_ends_the_tab() {
    let (mut s, fake, _) = three();
    s.pick("t1");
    ask_window(&mut s, "t1", "http://127.0.0.1:1/signin", 7);
    assert_eq!(window_answers(&fake), [(7, Some("t4".to_string()))]);
    assert_eq!(s.active(), Some("t4"));
    // The page under it cannot end its own tab this way.
    closes_itself(&mut s, "t1");
    assert_eq!(order(&s), ["t1", "t4", "t2", "t3"]);
    // The person may be typing elsewhere by then.
    assert_eq!(closes_itself(&mut s, "t4"), [UiAct::KeysIfFree]);
    assert_eq!(order(&s), ["t1", "t2", "t3"]);
    assert_eq!(s.active(), Some("t1"));
}

#[test]
fn a_page_that_ends_its_tab_leaves_the_keys_also_when_the_next_page_must_be_made() {
    let (mut s, _fake, seen) = three();
    s.pick("t1");
    ask_window(&mut s, "t1", "http://127.0.0.1:1/signin", 7);
    drain(&mut s, &seen);
    assert!(s.discard("t1", None));
    assert_eq!(closes_itself(&mut s, "t4"), [UiAct::KeysIfFree]);
    assert_eq!(s.active(), Some("t1"));
    let ready = std::mem::take(&mut *seen.lock().unwrap());
    let acts: Vec<UiAct> = ready.into_iter().flat_map(|e| s.on_event(e)).collect();
    assert_eq!(acts, [UiAct::KeysIfFree]);
    // The person's own pick of a sleeping tab gives its page the keys, as ever.
    s.pick("t2");
    drain(&mut s, &seen);
    assert!(s.discard("t1", None));
    s.pick("t1");
    let ready = std::mem::take(&mut *seen.lock().unwrap());
    let acts: Vec<UiAct> = ready.into_iter().flat_map(|e| s.on_event(e)).collect();
    assert_eq!(acts, [UiAct::FocusPage]);
}

#[test]
fn a_page_never_closes_the_window_it_is_the_last_tab_of() {
    let (mut s, fake, seen) = three();
    s.pick("t1");
    ask_window(&mut s, "t1", "http://127.0.0.1:1/signin", 7);
    drain(&mut s, &seen);
    let other = s.new_window(false).expect("a second window");
    assert!(s.select(other));
    s.new_blank_tab();
    assert!(s.select(MAIN_WINDOW));
    for id in ["t1", "t2", "t3"] {
        s.close_tab(id);
    }
    assert_eq!(order(&s), ["t4"]);
    assert_eq!(closes_itself(&mut s, "t4"), [UiAct::KeysIfFree]);
    assert_eq!((s.windows().len(), order(&s).len()), (2, 1));
    assert_eq!(s.page().url, START_PAGE);
    drain(&mut s, &seen);
    s.end_hold("the test");
    left(&mut s);
    assert!(fake.calls().contains(&Call::Close("t4".into())));
    // The person's own close of that tab closes the window.
    let last = order(&s).remove(0);
    assert_eq!(s.close_tab(&last), [UiAct::CloseWindow]);
}

#[test]
fn a_pages_window_with_no_page_yet_keeps_the_address_it_was_asked_for() {
    let signin = "http://127.0.0.1:1/signin";
    let asked = || {
        let (mut s, fake, seen) = three();
        s.pick("t1");
        ask_window(&mut s, "t1", signin, 7);
        drain(&mut s, &seen);
        assert_eq!(s.page().url, START_PAGE);
        (s, fake, seen)
    };
    let view = |fake: &FakeWeb| fake.view(&Slot::page("t4")).unwrap().url;
    // Saved, and closed and opened again.
    let (mut s, _, _) = asked();
    assert_eq!(s.session().tabs[1].url, signin);
    s.close_tab("t4");
    s.reopen_closed();
    assert_eq!(s.page().url, signin);
    // The engine could not make its view.
    let (mut s, fake, _) = asked();
    s.on_event(WebEvent::Failed {
        tab: "t4".into(),
        why: "no view".into(),
        missing_runtime: false,
    });
    s.go(Nav::Reload);
    assert_eq!(view(&fake), signin);
    assert_eq!(s.page().url, signin);
    // Put to sleep before it came.
    let (mut s, fake, seen) = asked();
    s.pick("t1");
    drain(&mut s, &seen);
    assert!(s.discard("t4", None));
    s.pick("t4");
    assert_eq!(view(&fake), signin);
    // Its page came, or the person sent it elsewhere: that is where it is.
    let (mut s, _, _) = asked();
    s.go_to("t4", "http://127.0.0.1:1/b");
    assert_eq!(s.session().tabs[1].url, "http://127.0.0.1:1/b");
    let (mut s, _, _) = asked();
    s.on_event(WebEvent::Url {
        tab: "t4".into(),
        url: "http://127.0.0.1:1/in".into(),
    });
    assert_eq!(s.session().tabs[1].url, "http://127.0.0.1:1/in");
    assert_eq!(s.page().asked_url, "");
}

#[test]
fn a_pages_window_shows_the_address_it_asked_for_only_once_it_is_there() {
    let (mut s, _, _) = three();
    s.pick("t1");
    let bank = "https://bank.example/";
    ask_window(&mut s, "t1", bank, 9);
    let blank = |s: &Shell| {
        let p = s.page_of("t4").unwrap();
        assert_eq!(p.url, START_PAGE);
        assert_eq!(Security::of(&p.url), Security::None);
    };
    blank(&s);
    // Its page has the keys, not the address field.
    assert_eq!(s.focus_front(), UiAct::FocusPage);
    // On its way there it is still the opener's to write into; so is it when the load comes to nothing.
    s.on_event(WebEvent::Loading {
        tab: "t4".into(),
        url: bank.into(),
        nav: 1,
    });
    blank(&s);
    s.on_event(WebEvent::Loaded {
        tab: "t4".into(),
        url: bank.into(),
        ok: false,
        status: String::new(),
        nav: 1,
    });
    blank(&s);
    s.on_event(WebEvent::Url {
        tab: "t4".into(),
        url: bank.into(),
    });
    assert_eq!(s.page_of("t4").unwrap().url, bank);
}

#[test]
fn a_blank_window_a_page_writes_into_opens_as_a_live_tab() {
    let (mut s, fake, _) = three();
    s.pick("t1");
    ask_window(&mut s, "t1", "about:blank", 8);
    assert_eq!(window_answers(&fake), [(8, Some("t4".to_string()))]);
    assert_eq!(fake.view(&Slot::page("t4")).unwrap().url, "about:blank");
    assert!(visible(&fake, "t4"));
}

/// Sends the page of `tab`'s request for a tab behind it: the window is asked for nothing.
fn link_behind(s: &mut Shell, tab: &str) {
    let acts = s.on_event(WebEvent::NewTab {
        tab: tab.into(),
        url: "http://127.0.0.1:1/later".into(),
        behind: true,
        link: false,
        ask: None,
    });
    assert!(acts.is_empty(), "{acts:?}");
}

#[test]
fn links_opened_behind_leave_the_page_and_stand_in_the_order_of_the_clicks() {
    let (mut s, fake, seen) = three();
    s.pick("t1");
    drain(&mut s, &seen);
    link_behind(&mut s, "t1");
    link_behind(&mut s, "t1");
    assert_eq!(order(&s), ["t1", "t4", "t5", "t2", "t3"]);
    assert_eq!(s.active(), Some("t1"));
    assert!(visible(&fake, "t1") && !visible(&fake, "t4") && !visible(&fake, "t5"));
    assert_eq!(s.page_of("t1").unwrap().opened, 2);
    // Their pages take no keys as their views come.
    let ready = seen.lock().unwrap().drain(..).collect::<Vec<_>>();
    assert!(!ready.is_empty());
    let acts: Vec<UiAct> = ready.into_iter().flat_map(|e| s.on_event(e)).collect();
    assert!(acts.is_empty(), "{acts:?}");
    // Another page's go beside that one.
    link_behind(&mut s, "t2");
    assert_eq!(order(&s), ["t1", "t4", "t5", "t2", "t6", "t3"]);
    // The last one closed: beside the page again.
    s.close_tab("t5");
    link_behind(&mut s, "t1");
    assert_eq!(order(&s), ["t1", "t7", "t4", "t2", "t6", "t3"]);
}

#[test]
fn links_opened_behind_a_pinned_page_lead_the_unpinned_tabs() {
    let (mut s, _, _) = three();
    s.toggle_pin("t1");
    s.toggle_pin("t2");
    s.pick("t1");
    link_behind(&mut s, "t1");
    link_behind(&mut s, "t1");
    assert_eq!(order(&s), ["t1", "t2", "t4", "t5", "t3"]);
    assert_eq!(s.active(), Some("t1"));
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
    let icon = |i: usize| s.page_of(&v.rows[i].id).unwrap().favicon.is_some();
    assert!(icon(1) && !icon(0));
    assert_eq!(s.page_of(&v.rows[1].id).unwrap().favicon_gen, 1);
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
fn close_all_lets_every_view_go() {
    let (mut s, fake, _) = three();
    s.close_all();
    assert_eq!(fake.controllers(), 0);
    assert_eq!(fake.calls().last(), Some(&Call::CloseAll));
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

// ---- a link that is a file ----

const PAGE: &str = "http://127.0.0.1:1/a";
const FILE: &str = "http://127.0.0.1:1/file.zip";

/// A shell with one tab on [`PAGE`], loaded, whose downloads go to `folder` (none: they are refused).
fn on_page(folder: Option<PathBuf>) -> (Shell, FakeWeb, Seen) {
    let (mut s, fake, seen) = shell_with(folder);
    s.open(PAGE, rect(800));
    drain(&mut s, &seen);
    s.on_event(WebEvent::Url {
        tab: "t1".into(),
        url: PAGE.into(),
    });
    loaded_all(&mut s);
    (s, fake, seen)
}

/// The page `t1` opens [`FILE`] in the new tab `t2`.
fn link_to_file(s: &mut Shell, behind: bool) {
    s.on_event(WebEvent::NewTab {
        tab: "t1".into(),
        url: FILE.into(),
        behind,
        link: false,
        ask: None,
    });
    assert_eq!(order(s), ["t1", "t2"]);
}

/// The view of `tab` turns out to load a file.
fn turns_into_file(s: &mut Shell, tab: &str) -> Vec<UiAct> {
    s.on_event(WebEvent::Download {
        tab: tab.into(),
        id: 1,
        file: "file.zip".into(),
        host: "127.0.0.1".into(),
        url: FILE.into(),
    })
}

fn file_moves(s: &mut Shell, state: fb_web::DownloadState) {
    s.on_event(WebEvent::DownloadProgress {
        id: 1,
        received: 3,
        total: Some(3),
        state,
    });
}

#[test]
fn a_pages_window_that_is_a_file_is_not_opened_again() {
    let dir = tempfile::tempdir().unwrap();
    let (mut s, _fake, seen) = on_page(Some(dir.path().into()));
    ask_window(&mut s, "t1", FILE, 7);
    drain(&mut s, &seen);
    assert_eq!(turns_into_file(&mut s, "t2"), [UiAct::KeysIfFree]);
    assert_eq!(order(&s), ["t1"]);
    assert!(file_is_forgotten(&s));
}

/// Nothing the next start or Ctrl+Shift+T opens is the file.
fn file_is_forgotten(s: &Shell) -> bool {
    s.closed().iter().all(|c| c.tab.url != FILE) && s.session().tabs.iter().all(|t| t.url != FILE)
}

#[test]
fn a_links_tab_that_is_a_file_goes_and_its_view_waits_for_the_download() {
    let dir = tempfile::tempdir().unwrap();
    let (mut s, fake, seen) = on_page(Some(dir.path().into()));
    link_to_file(&mut s, false);
    assert_eq!(s.active(), Some("t2"));
    let acts = turns_into_file(&mut s, "t2");
    // The person may be typing in another window or in the terminal by now.
    assert_eq!(acts, [UiAct::KeysIfFree]);
    drain(&mut s, &seen);
    assert_eq!(order(&s), ["t1"]);
    assert_eq!(s.active(), Some("t1"));
    assert!(visible(&fake, "t1") && !visible(&fake, "t2"));
    assert!(fake.calls().contains(&Call::Muted("t2".into(), true)));
    assert!(s.closed().is_empty() && file_is_forgotten(&s));
    // Closing the view could end the download: it goes with its end.
    file_moves(&mut s, fb_web::DownloadState::Running);
    assert!(!fake.calls().contains(&Call::Close("t2".into())));
    file_moves(&mut s, fb_web::DownloadState::Done);
    assert_eq!(count(&fake, &Call::Close("t2".into())), 1);
}

#[test]
fn a_tab_opened_behind_and_picked_at_once_gets_the_keys_when_its_view_is_there() {
    let (mut s, _fake, seen) = on_page(None);
    link_behind(&mut s, "t1");
    s.pick("t2");
    assert_eq!(s.active(), Some("t2"));
    let ready = std::mem::take(&mut *seen.lock().unwrap());
    let acts: Vec<UiAct> = ready.into_iter().flat_map(|e| s.on_event(e)).collect();
    assert_eq!(acts, [UiAct::FocusPage]);
}

#[test]
fn a_file_opened_behind_leaves_the_front_tab_as_it_is() {
    let dir = tempfile::tempdir().unwrap();
    let (mut s, fake, seen) = on_page(Some(dir.path().into()));
    link_to_file(&mut s, true);
    drain(&mut s, &seen);
    let before = fake.calls().len();
    let acts = turns_into_file(&mut s, "t2");
    assert!(acts.is_empty(), "{acts:?}");
    drain(&mut s, &seen);
    assert_eq!(order(&s), ["t1"]);
    assert_eq!(s.active(), Some("t1"));
    assert!(visible(&fake, "t1") && file_is_forgotten(&s));
    let calls = fake.calls()[before..].to_vec();
    let touched = calls.iter().any(|c| match c {
        Call::Visible(t, _) | Call::Focus(t) => t == "t1",
        Call::Close(_) => true,
        _ => false,
    });
    assert!(!touched, "{calls:?}");
    file_moves(&mut s, fb_web::DownloadState::Done);
    assert!(fake.calls().contains(&Call::Close("t2".into())));
    // The next link opened behind stands beside the page.
    link_behind(&mut s, "t1");
    assert_eq!(order(&s), ["t1", "t3"]);
}

#[test]
fn a_file_opened_behind_keeps_the_order_of_the_links_around_it() {
    let dir = tempfile::tempdir().unwrap();
    let (mut s, _fake, seen) = on_page(Some(dir.path().into()));
    link_behind(&mut s, "t1");
    s.on_event(WebEvent::NewTab {
        tab: "t1".into(),
        url: FILE.into(),
        behind: true,
        link: false,
        ask: None,
    });
    drain(&mut s, &seen);
    assert_eq!(order(&s), ["t1", "t2", "t3"]);
    turns_into_file(&mut s, "t3");
    assert_eq!(order(&s), ["t1", "t2"]);
    link_behind(&mut s, "t1");
    assert_eq!(order(&s), ["t1", "t2", "t4"]);
}

#[test]
fn a_links_tab_whose_file_was_refused_closes_with_its_view() {
    let (mut s, fake, seen) = on_page(None);
    link_to_file(&mut s, false);
    turns_into_file(&mut s, "t2");
    drain(&mut s, &seen);
    assert!(fake.calls().contains(&Call::Download(1, None)));
    assert_eq!(order(&s), ["t1"]);
    assert!(visible(&fake, "t1") && file_is_forgotten(&s));
    s.end_hold("the test");
    left(&mut s);
    assert!(fake.calls().contains(&Call::Close("t2".into())));
}

#[test]
fn a_file_in_the_last_tab_leaves_the_window_a_new_one() {
    let dir = tempfile::tempdir().unwrap();
    let (mut s, fake, seen) = on_page(Some(dir.path().into()));
    link_to_file(&mut s, false);
    s.close_tab("t1");
    let acts = turns_into_file(&mut s, "t2");
    assert_eq!(acts, [UiAct::KeysIfFree]);
    drain(&mut s, &seen);
    assert_eq!(order(&s), ["t3"]);
    assert_eq!(s.page().url, START_PAGE);
    assert!(!visible(&fake, "t2") && file_is_forgotten(&s));
    assert!(!fake.calls().contains(&Call::Close("t2".into())));
}

#[test]
fn a_links_tab_that_showed_a_page_stays_when_it_loads_a_file() {
    let dir = tempfile::tempdir().unwrap();
    let (mut s, _fake, _seen) = on_page(Some(dir.path().into()));
    link_to_file(&mut s, false);
    s.on_event(WebEvent::Url {
        tab: "t2".into(),
        url: "http://127.0.0.1:1/thanks".into(),
    });
    assert!(turns_into_file(&mut s, "t2").is_empty());
    assert_eq!(order(&s), ["t1", "t2"]);
    assert_eq!(s.active(), Some("t2"));
    assert_eq!(s.page().url, "http://127.0.0.1:1/thanks");
}

#[test]
fn a_tab_no_page_opened_stays_and_never_loads_its_file_again() {
    let dir = tempfile::tempdir().unwrap();
    // A second launch's address.
    let (mut s, _fake, seen) = on_page(Some(dir.path().into()));
    s.open_handed(FILE);
    drain(&mut s, &seen);
    turns_into_file(&mut s, "t2");
    assert_eq!(order(&s), ["t1", "t2"]);
    assert_eq!(s.page().url, START_PAGE);
    assert!(file_is_forgotten(&s));
    // A saved session's tab.
    let (mut s, _fake, seen) = shell_with(Some(dir.path().into()));
    s.restore(&saved(&[FILE], 0), None, rect(800));
    drain(&mut s, &seen);
    turns_into_file(&mut s, "t1");
    assert_eq!(order(&s), ["t1"]);
    assert!(file_is_forgotten(&s));
    assert_eq!(s.view().rows[0].title, "New tab");
}
