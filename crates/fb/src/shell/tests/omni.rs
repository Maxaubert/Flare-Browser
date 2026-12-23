//! Tests of `shell/omni.rs`.

use super::*;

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

/// A new tab at the person's own address that nothing was done with is as empty as a blank one.
#[test]
fn a_new_tab_nobody_used_is_no_tab_to_switch_to() {
    let (s, _fake, seen) = shell();
    let mut s = s.with_start_page(crate::start_page::StartPage {
        custom: true,
        address: "http://127.0.0.1:1/home".into(),
        ..Default::default()
    });
    s.open("http://127.0.0.1:1/a", rect(800));
    drain(&mut s, &seen);
    s.on_key(&ctrl(vk::T), false);
    let first = s.active().unwrap().to_string();
    s.on_key(&ctrl(vk::T), false);
    drain(&mut s, &seen);
    assert!(s.is_untouched(&first) && s.active() != Some(first.as_str()));
    s.address_typed("hom");
    assert!(s.records().tab_hits.is_empty());
    // Used: worth going back to.
    s.touch(&first);
    s.address_typed("home");
    let hits = s.records().tab_hits;
    assert_eq!(
        hits.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(),
        [first.as_str()]
    );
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

fn host_sug(u: &str) -> Suggestion {
    Suggestion {
        url: u.into(),
        title: String::new(),
        visits: 3,
        bookmarked: false,
        score: 1.0,
    }
}

/// Max, 2026-12-20: the toolbar's field did not fill in the rest of an address and showed fewer rows than the
/// centered bar. Both fields take the same rule, so the same text gives the same fill and the same rows.
#[test]
fn both_fields_fill_in_the_rest_of_an_address_by_one_rule() {
    for centered in [false, true] {
        let (mut s, _fake, seen) = records();
        s.open("http://127.0.0.1:1/a", rect(800));
        drain(&mut s, &seen);
        if centered {
            s.open_omni();
            drain(&mut s, &seen);
        }
        s.address_typed("exa");
        let (token, _) = last_read(&mut s);
        s.on_store(
            token,
            Answer::Suggest(vec![
                host_sug("https://other.org/"),
                host_sug("https://www.example.com/docs"),
            ]),
        );
        assert_eq!(
            s.records().autofill,
            Some(("exa".into(), "example.com".into())),
            "centered: {centered}"
        );
        // The same text again (Backspace took the filled rest away): nothing is offered again.
        s.address_typed("exa");
        assert_eq!(s.records().autofill, None, "centered: {centered}");
        // Typing on fills again; deleting a letter does not; the arrows picking a row stop it.
        s.address_typed("exam");
        let (token, _) = last_read(&mut s);
        s.on_store(
            token,
            Answer::Suggest(vec![host_sug("https://www.example.com/docs")]),
        );
        assert_eq!(
            s.records().autofill,
            Some(("exam".into(), "example.com".into()))
        );
        s.address_typed("exa");
        assert_eq!(s.records().autofill, None, "a shorter text: {centered}");
        s.address_typed("exam");
        let (token, _) = last_read(&mut s);
        s.on_store(
            token,
            Answer::Suggest(vec![host_sug("https://www.example.com/docs")]),
        );
        s.suggest_move(1);
        assert_eq!(s.records().autofill, None, "a row picked: {centered}");
    }
}

/// The toolbar's field offers the open tabs that match too, as the centered bar does.
#[test]
fn the_toolbar_field_offers_open_tabs_like_the_centered_bar() {
    let mut rows = Vec::new();
    for centered in [false, true] {
        let (mut s, _, seen) = three();
        s.set_clock(clock);
        if centered {
            s.open_omni();
        }
        drain(&mut s, &seen);
        s.address_typed("127.0.0.1 /a");
        rows.push(s.records().tab_hits);
    }
    assert!(!rows[0].is_empty(), "the toolbar's list has the tab");
    assert_eq!(rows[0], rows[1], "one rule for both fields");
}
