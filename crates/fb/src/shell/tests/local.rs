use super::*;
use crate::local_page::Wait;
use fb_web::{IssueKind, IssueNews, PageIssue};

const APP: &str = "http://localhost:5173/";

/// A shell with the tools on, one tab at `url`.
fn local(url: &str) -> (Shell, FakeWeb, Seen, String) {
    let (s, fake, seen) = shell();
    let mut s = s.with_local_tools(true);
    s.open(url, rect(1000));
    drain(&mut s, &seen);
    let id = s.active().unwrap().to_string();
    (s, fake, seen, id)
}

fn loading(s: &mut Shell, tab: &str, url: &str, nav: u64) {
    s.on_event(WebEvent::Loading {
        tab: tab.into(),
        url: url.into(),
        nav,
    });
}

/// A load that ends, a failed one on the engine's error page at the same address.
fn loaded(s: &mut Shell, tab: &str, url: &str, nav: u64, status: &str) {
    s.on_event(WebEvent::Url {
        tab: tab.into(),
        url: url.into(),
    });
    s.on_event(WebEvent::Loaded {
        tab: tab.into(),
        url: url.into(),
        ok: status == "ok",
        status: status.into(),
        nav,
    });
}

fn failed(s: &mut Shell, tab: &str, url: &str, nav: u64, status: &str) {
    loading(s, tab, url, nav);
    loaded(s, tab, url, nav, status);
}

fn wait_of<'a>(s: &'a Shell, tab: &str) -> Option<&'a Wait> {
    s.page_of(tab).and_then(|p| p.wait.as_ref())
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
fn a_tab_waits_for_its_server_and_loads_once_it_is_there() {
    let (mut s, fake, _seen, id) = local(APP);
    failed(&mut s, &id, APP, 1, "12");
    assert_eq!(s.view().rows[0].title, "Waiting for localhost:5173");
    let now = Instant::now();
    assert!(s.take_local_probes(now).is_empty(), "not at once");
    let at = now + Duration::from_secs(2);
    let probes = s.take_local_probes(at);
    assert_eq!(probes.len(), 1);
    assert_eq!(probes[0].origin.port, 5173);
    assert!(s.take_local_probes(at).is_empty(), "one at a time");
    s.local_answer(&id, probes[0].seq, false, at);
    assert!(navigations(&fake).is_empty());
    let at = at + Duration::from_secs(2);
    let probes = s.take_local_probes(at);
    // An answer of an older wait says nothing.
    s.local_answer(&id, probes[0].seq + 1, true, at);
    assert!(navigations(&fake).is_empty());
    s.local_answer(&id, probes[0].seq, true, at);
    assert_eq!(navigations(&fake), [APP]);
    // The reload keeps the wait until it ends well.
    loading(&mut s, &id, APP, 2);
    assert!(wait_of(&s, &id).is_some());
    assert!(s.take_local_probes(at + Duration::from_secs(60)).is_empty());
    loaded(&mut s, &id, APP, 2, "ok");
    assert_eq!(wait_of(&s, &id), None);
    assert_ne!(s.view().rows[0].title, "Waiting for localhost:5173");
}

#[test]
fn only_a_server_that_is_not_there_is_waited_for() {
    // A link to a file ends as 9, a stopped load as 14.
    for status in ["9", "14", "7", "13"] {
        let (mut s, _fake, _seen, id) = local(APP);
        failed(&mut s, &id, APP, 1, status);
        assert_eq!(wait_of(&s, &id), None, "{status}");
    }
    // One the engine says nothing about: only with nothing at the port.
    for up in [true, false] {
        let (mut s, _fake, _seen, id) = local(APP);
        failed(&mut s, &id, APP, 1, "0");
        assert_ne!(s.view().rows[0].title, "Waiting for localhost:5173");
        let now = Instant::now();
        let probes = s.take_local_probes(now);
        assert_eq!(probes.len(), 1, "asked at once");
        s.local_answer(&id, probes[0].seq, up, now);
        assert_eq!(wait_of(&s, &id).is_none(), up);
        assert_eq!(s.view().rows[0].title == "Waiting for localhost:5173", !up);
    }
    let (mut s, _fake, _seen, id) = local("https://example.com/");
    failed(&mut s, &id, "https://example.com/", 1, "12");
    assert_eq!(wait_of(&s, &id), None);
    // The word of a load that another one replaced is old.
    let (mut s, _fake, _seen, id) = local(APP);
    loading(&mut s, &id, APP, 1);
    loading(&mut s, &id, APP, 2);
    loaded(&mut s, &id, APP, 1, "12");
    assert_eq!(wait_of(&s, &id), None);
}

#[test]
fn a_wait_ends_with_its_page() {
    let waiting = || {
        let w = local(APP);
        let (mut s, fake, seen, id) = w;
        failed(&mut s, &id, APP, 1, "12");
        assert!(wait_of(&s, &id).is_some());
        (s, fake, seen, id)
    };
    // Another address.
    let (mut s, _f, _q, id) = waiting();
    loading(&mut s, &id, "https://example.com/", 2);
    assert_eq!(wait_of(&s, &id), None);
    // Another kind of failure.
    let (mut s, _f, _q, id) = waiting();
    failed(&mut s, &id, APP, 2, "14");
    assert_eq!(wait_of(&s, &id), None);
    // Its process.
    let (mut s, _f, _q, id) = waiting();
    s.on_event(WebEvent::Gone {
        tab: id.clone(),
        why: "x".into(),
    });
    assert_eq!(wait_of(&s, &id), None);
    // A file.
    let (mut s, _f, _q, id) = waiting();
    s.on_event(WebEvent::Download {
        tab: id.clone(),
        id: 1,
        file: "a.bin".into(),
        host: "localhost".into(),
        url: APP.into(),
    });
    assert_eq!(wait_of(&s, &id), None);
    // Level 2 sleep.
    let (mut s, _f, seen, id) = waiting();
    s.new_blank_tab();
    drain(&mut s, &seen);
    s.sleep_now(&id, Instant::now());
    let script = *s.scroll_reads.keys().next().expect("a scroll read");
    s.on_event(WebEvent::Script {
        id: script,
        result: Ok("[0,0]".into()),
    });
    assert!(s.is_asleep(&id));
    assert_eq!(wait_of(&s, &id), None);
}

#[test]
fn the_engine_s_own_tries_keep_the_wait_and_a_file_ends_it() {
    let (mut s, fake, _seen, id) = local(APP);
    failed(&mut s, &id, APP, 1, "12");
    failed(&mut s, &id, APP, 2, "9");
    assert!(wait_of(&s, &id).is_some());
    let at = Instant::now() + Duration::from_secs(2);
    let probes = s.take_local_probes(at);
    // An answer that comes while the engine tries is dropped, and that try's end asks again.
    loading(&mut s, &id, APP, 3);
    s.local_answer(&id, probes[0].seq, true, at);
    assert!(navigations(&fake).is_empty());
    loaded(&mut s, &id, APP, 3, "9");
    let probes = s.take_local_probes(at);
    s.local_answer(&id, probes[0].seq, true, at);
    assert_eq!(navigations(&fake), [APP]);
    failed(&mut s, &id, APP, 4, "9");
    assert_eq!(wait_of(&s, &id), None);
}

/// Review of PR 192: the address a page chose was loaded again as if the person had typed it.
#[test]
fn a_page_s_link_to_a_server_that_is_not_there_never_waits() {
    let reset = "http://localhost:5173/reset";
    let (mut s, fake, seen, id) = local("https://example.com/");
    loading(&mut s, &id, "https://example.com/", 1);
    loaded(&mut s, &id, "https://example.com/", 1, "ok");
    failed(&mut s, &id, reset, 2, "12");
    assert_eq!(wait_of(&s, &id), None);
    // Nor by the person's reload of the failed page, nor in a tab the page opened.
    s.go(Nav::Reload);
    failed(&mut s, &id, reset, 3, "12");
    assert_eq!(wait_of(&s, &id), None);
    let opened = s.new_tab_by_page(reset, id.clone());
    drain(&mut s, &seen);
    failed(&mut s, &opened, reset, 1, "12");
    assert_eq!(wait_of(&s, &opened), None);
    // The person's own Enter there is waited for, also after a stop and a reload.
    s.go_to(&id, reset);
    failed(&mut s, &id, reset, 4, "12");
    assert!(wait_of(&s, &id).is_some());
    assert_eq!(navigations(&fake), [reset]);
    s.pick(&id);
    s.go(Nav::Stop);
    assert_eq!(wait_of(&s, &id), None);
    s.go(Nav::Reload);
    failed(&mut s, &id, reset, 5, "12");
    assert!(wait_of(&s, &id).is_some());
    // Then another site, and its link back to the same address.
    s.go_to(&id, "https://example.com/");
    loading(&mut s, &id, "https://example.com/", 6);
    loaded(&mut s, &id, "https://example.com/", 6, "ok");
    failed(&mut s, &id, reset, 7, "12");
    assert_eq!(wait_of(&s, &id), None);
}

/// Sleep, a restart and a crash made the address another site opened the person's own.
#[test]
fn an_address_another_site_opened_stays_its_own_through_sleep_a_restart_and_a_new_view() {
    let evil = "https://example.com/";
    let target = "http://localhost:3000/do?x";
    // Sent there by the page in front, or opened by it in a tab.
    for opened in [false, true] {
        let start = || {
            let (mut s, _fake, seen, id) = local(evil);
            loading(&mut s, &id, evil, 1);
            loaded(&mut s, &id, evil, 1, "ok");
            let tab = if opened {
                s.new_tab_by_page(target, id)
            } else {
                id
            };
            drain(&mut s, &seen);
            loading(&mut s, &tab, target, 2);
            loaded(&mut s, &tab, target, 2, "ok");
            (s, seen, tab)
        };
        // A crash.
        let (mut s, _seen, tab) = start();
        s.on_event(WebEvent::Gone {
            tab: tab.clone(),
            why: "crashed".into(),
        });
        s.go(Nav::Reload);
        failed(&mut s, &tab, target, 3, "12");
        assert_eq!(wait_of(&s, &tab), None);
        // Sleep.
        let (mut s, seen, tab) = start();
        s.new_tab(evil, Place::End, true);
        drain(&mut s, &seen);
        assert!(s.discard(&tab, None));
        let saved = s.session();
        s.pick(&tab);
        failed(&mut s, &tab, target, 3, "12");
        assert_eq!(wait_of(&s, &tab), None);
        // Closed and opened again.
        s.close_tab(&tab);
        s.reopen_closed();
        let again = s.active().unwrap().to_string();
        assert_eq!(s.page().url, target);
        failed(&mut s, &again, target, 1, "12");
        assert_eq!(wait_of(&s, &again), None);
        // The next start; an address sent there by the person is theirs in it.
        let (s, _fake, seen) = shell();
        let mut s = s.with_local_tools(true);
        s.restore(&saved, None, rect(1000));
        drain(&mut s, &seen);
        let at = saved.tabs.iter().position(|t| t.url == target).unwrap();
        let tab = order(&s)[at].clone();
        s.pick(&tab);
        failed(&mut s, &tab, target, 1, "12");
        assert_eq!(wait_of(&s, &tab), None);
        s.go_to(&tab, target);
        failed(&mut s, &tab, target, 2, "12");
        assert!(wait_of(&s, &tab).is_some());
        assert!(!s.session().tabs[at].by_page);
    }
    // The person's own address, and where its pages lead inside the server, is waited for after a restart.
    let (mut s, _fake, _seen, id) = local(APP);
    let about = "http://localhost:5173/about";
    for (url, nav) in [(APP, 1), (about, 2)] {
        loading(&mut s, &id, url, nav);
        loaded(&mut s, &id, url, nav, "ok");
    }
    let saved = s.session();
    assert!(!saved.tabs[0].by_page);
    let (s, _fake, seen) = shell();
    let mut s = s.with_local_tools(true);
    s.restore(&saved, None, rect(1000));
    drain(&mut s, &seen);
    let id = s.active().unwrap().to_string();
    failed(&mut s, &id, about, 1, "12");
    assert!(wait_of(&s, &id).is_some());
}

/// Review of PR 192: an answer that came between the person's Enter and the engine's word of it took the tab back.
#[test]
fn a_server_s_answer_does_not_take_back_a_tab_sent_elsewhere() {
    for back in [false, true] {
        let (mut s, fake, _seen, id) = local(APP);
        failed(&mut s, &id, APP, 1, "12");
        let at = Instant::now() + Duration::from_secs(2);
        let probe = s.take_local_probes(at).remove(0);
        if back {
            // With nowhere to go back to the wait goes on.
            s.go(Nav::Back);
            assert!(wait_of(&s, &id).is_some());
            s.on_event(WebEvent::History {
                tab: id.clone(),
                can_back: true,
                can_forward: false,
            });
            s.go(Nav::Back);
        } else {
            s.go_to(&id, "https://example.com/");
        }
        s.local_answer(&id, probe.seq, true, at);
        let sent = navigations(&fake);
        assert!(!sent.contains(&APP.to_string()), "{sent:?}");
        assert_eq!(wait_of(&s, &id), None);
    }
}

#[test]
fn a_redirect_on_the_way_keeps_the_wait() {
    let (mut s, _fake, _seen, id) = local(APP);
    failed(&mut s, &id, APP, 1, "12");
    loading(&mut s, &id, APP, 2);
    loading(&mut s, &id, "http://localhost:5173/login", 2);
    assert!(wait_of(&s, &id).is_some());
    // It fails at the redirect's end: that address is waited for.
    loaded(&mut s, &id, "http://localhost:5173/login", 2, "10");
    assert_eq!(
        wait_of(&s, &id).map(|w| w.url.as_str()),
        Some("http://localhost:5173/login")
    );
}

#[test]
fn without_the_tools_nothing_waits_and_nothing_is_counted() {
    let (mut s, fake, seen) = shell();
    s.open(APP, rect(1000));
    drain(&mut s, &seen);
    let id = s.active().unwrap().to_string();
    failed(&mut s, &id, APP, 1, "12");
    assert_eq!(wait_of(&s, &id), None);
    assert!(!fake.calls().contains(&Call::LocalWatch(true)));
}

#[test]
fn a_local_address_opens_beside_the_page_with_the_focus_of_the_split() {
    let (mut s, _fake, seen, page) = local("https://example.com/");
    loading(&mut s, &page, "https://example.com/", 1);
    loaded(&mut s, &page, "https://example.com/", 1, "ok");
    let keys = s.win.focus_when_ready.clone();
    s.open_local(APP);
    drain(&mut s, &seen);
    let ids: Vec<String> = s.panes().into_iter().map(|(id, _)| id).collect();
    assert_eq!(ids.len(), 2);
    assert_eq!(ids[0], page);
    assert_eq!(s.active(), Some(ids[1].as_str()));
    assert_eq!(s.page().url, APP);
    assert!(s.local_shown(APP));
    assert_eq!(s.win.focus_when_ready, keys, "the keys stay");
    // Again: the pane that has it, whatever its path.
    s.focus_pane(&page);
    s.on_event(WebEvent::Url {
        tab: ids[1].clone(),
        url: "http://localhost:5173/shop".into(),
    });
    s.open_local(APP);
    assert_eq!(s.tabs().ids().len(), 2);
    assert_eq!(s.active(), Some(ids[1].as_str()));
    // Not a local address: nothing.
    s.open_local("https://example.org/");
    assert_eq!(s.tabs().ids().len(), 2);
}

#[test]
fn a_blank_tab_takes_the_local_page_and_a_blank_window_of_a_page_does_not() {
    let (mut s, fake, seen, page) = local("https://example.com/");
    s.new_blank_tab();
    drain(&mut s, &seen);
    s.open_local(APP);
    assert_eq!(s.tabs().ids().len(), 2);
    assert_eq!(navigations(&fake), [APP]);
    // A window the page opened: its own.
    let popup = s.new_tab_by_page(START_PAGE, page);
    drain(&mut s, &seen);
    s.open_local("http://localhost:3000/");
    assert_eq!(s.page_of(&popup).unwrap().url, START_PAGE);
    assert_eq!(s.panes().len(), 2);
}

#[test]
fn a_tab_behind_that_has_the_page_comes_beside_and_a_pinned_page_gets_a_tab() {
    let (mut s, _fake, seen, app) = local(APP);
    let other = s.new_tab("https://example.com/", Place::End, true);
    drain(&mut s, &seen);
    s.open_local(APP);
    drain(&mut s, &seen);
    assert_eq!(s.tabs().ids().len(), 2);
    assert_eq!(s.active(), Some(app.as_str()));
    assert!(s.is_visible(&other));
    // No split with a pinned tab: a tab in front.
    let (mut s, _fake, seen, page) = local("https://example.com/");
    s.win.tabs.set_pinned(&page, true);
    s.open_local(APP);
    drain(&mut s, &seen);
    assert_eq!(s.panes().len(), 1);
    assert_eq!(s.page().url, APP);
}

/// A download, or a link that failed, leaves the person's local page in front: it is still theirs, whatever loads it again.
#[test]
fn a_download_does_not_make_the_persons_own_local_page_another_sites() {
    for file in [
        "https://example.com/app.zip",
        "http://localhost:3000/app.zip",
    ] {
        for by_key in [false, true] {
            let (mut s, _fake, _seen, id) = local(APP);
            loading(&mut s, &id, APP, 1);
            loaded(&mut s, &id, APP, 1, "ok");
            loading(&mut s, &id, file, 2);
            // No new page: no `Url`.
            s.on_event(WebEvent::Loaded {
                tab: id.clone(),
                url: file.into(),
                ok: false,
                status: "9".into(),
                nav: 2,
            });
            assert!(!s.session().tabs[0].by_page, "{file}: at once");
            if by_key {
                s.reload(&id);
            }
            // Its server is gone by now: the tab waits.
            failed(&mut s, &id, APP, 3, "12");
            assert!(!s.session().tabs[0].by_page, "{file}, by key {by_key}");
            assert!(wait_of(&s, &id).is_some(), "{file}, by key {by_key}");
        }
    }
    // Another site's link to a local server with nothing there is still that site's choice.
    let (mut s, _fake, _seen, id) = local("https://example.com/");
    loading(&mut s, &id, "https://example.com/", 1);
    loaded(&mut s, &id, "https://example.com/", 1, "ok");
    failed(&mut s, &id, APP, 2, "12");
    failed(&mut s, &id, APP, 3, "12");
    assert!(s.session().tabs[0].by_page);
    assert!(wait_of(&s, &id).is_none());
}

#[test]
fn the_address_field_counts_the_errors_of_the_page_it_shows() {
    let (mut s, _fake, seen, id) = local(APP);
    loading(&mut s, &id, APP, 1);
    loaded(&mut s, &id, APP, 1, "ok");
    let say = |s: &mut Shell, news| {
        s.on_event(WebEvent::Issue {
            tab: id.clone(),
            news,
        })
    };
    assert_eq!(s.view().issues, "");
    say(
        &mut s,
        IssueNews::Add(PageIssue {
            kind: IssueKind::Exception,
            text: "x".into(),
            url: String::new(),
            line: 0,
        }),
    );
    say(&mut s, IssueNews::More(2));
    assert_eq!(s.view().issues, "3");
    assert_eq!(s.shown_issues().map(|(u, i)| (u, i.total)), Some((APP, 3)));
    // Another tab in front has none.
    s.new_blank_tab();
    drain(&mut s, &seen);
    assert_eq!(s.view().issues, "");
    s.pick(&id);
    assert_eq!(s.view().issues, "3");
    say(&mut s, IssueNews::Cleared);
    assert_eq!(s.view().issues, "");
}
