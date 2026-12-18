//! Tests of `shell/records.rs`.

use super::*;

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
fn the_bookmarks_page_is_a_tab_of_its_own_apart_from_history() {
    let (mut s, _, seen) = records();
    s.open("http://127.0.0.1:1/a", rect(800));
    drain(&mut s, &seen);
    let ctrl_shift_o = Key::new(vk::O, true, true, false);
    assert_eq!(s.on_key(&ctrl_shift_o, false), [UiAct::FocusBookmarks]);
    let tab = s.app_tab(AppPage::Bookmarks).expect("its tab").to_string();
    assert_eq!(s.internal_page(), Some(InternalPage::Bookmarks));
    assert!(s.view().bookmarks_open);
    assert!(s.records().history.is_none(), "history stays shut");
    // History is another tab; going back to the bookmarks switches, never a second one.
    s.toggle_history();
    assert!(!s.view().bookmarks_open);
    assert_eq!(s.toggle_bookmarks(), [UiAct::FocusBookmarks]);
    assert_eq!(s.active(), Some(tab.as_str()));
    assert!(s.records().history.is_none());
    s.close_bookmarks();
    assert!(s.app_tab(AppPage::Bookmarks).is_none());
    assert_eq!(
        AppPage::from_saved("fb:bookmarks"),
        Some(AppPage::Bookmarks)
    );
}

#[test]
fn a_bookmark_clicked_on_the_bookmarks_page_opens_in_its_tab() {
    let (mut s, _, seen) = records();
    s.open("http://127.0.0.1:1/a", rect(800));
    drain(&mut s, &seen);
    assert_eq!(s.toggle_star(), Some(true));
    s.toggle_bookmarks();
    s.bookmark_click(0);
    drain(&mut s, &seen);
    assert!(
        s.app_tab(AppPage::Bookmarks).is_none(),
        "the tab went there"
    );
    assert!(!s.view().bookmarks_open);
    assert_eq!(s.internal_page(), None);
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
