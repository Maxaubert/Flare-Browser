//! Tests of `shell/site.rs`.

use super::*;
use crate::shell::site::ClearState;
use fb_store::Write;
use fb_web::ClearWhat;

const ORIGIN: &str = "https://shop.example";

/// t1 and t3 at the site (t3 in front), t2 at another one, all loaded; every DevTools call says 1000 bytes.
fn at_site() -> (Shell, FakeWeb, Seen) {
    let (mut s, fake, seen) = three();
    fake.state.borrow_mut().cdp = Some(Box::new(|_, _| Ok(r#"{"usage":1000}"#.into())));
    goes(&mut s, "t1", "https://www.shop.example/basket");
    goes(&mut s, "t2", "https://other.example/");
    goes(&mut s, "t3", &format!("{ORIGIN}/"));
    s.on_store(PERMISSIONS_TOKEN, fb_store::Answer::Permissions(Vec::new()));
    drain(&mut s, &seen);
    s.take_store_ops();
    fake.state.borrow_mut().calls.clear();
    (s, fake, seen)
}

fn goes(s: &mut Shell, tab: &str, url: &str) {
    s.on_event(WebEvent::Url {
        tab: tab.into(),
        url: url.into(),
    });
    s.on_event(loaded_in(tab, url));
}

fn rows(s: &Shell) -> Vec<String> {
    s.view().site_menu.map(|m| m.items).unwrap_or_default()
}

fn pick(s: &mut Shell, word: &str) {
    let row = rows(s).iter().position(|r| r == word);
    s.site_menu_pick(row.unwrap_or_else(|| panic!("no row {word:?} in {:?}", rows(s))));
}

fn reloads(fake: &FakeWeb) -> Vec<String> {
    fake.calls()
        .into_iter()
        .filter_map(|c| match c {
            Call::Go(tab, Nav::Reload) => Some(tab),
            _ => None,
        })
        .collect()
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

fn removed(fake: &FakeWeb) -> bool {
    fake.calls()
        .iter()
        .any(|c| matches!(c, Call::SiteCookies(_, _, true)))
}

#[test]
fn the_card_counts_and_asks_before_it_clears() {
    let (mut s, fake, seen) = at_site();
    fake.state.borrow_mut().site_cookies = Some(Ok(3));
    s.open_site_card();
    assert_eq!(rows(&s)[..2], ["shop.example", "Counting..."]);
    drain(&mut s, &seen);
    assert_eq!(rows(&s)[1], "3 cookies, 4.0 KB stored");
    assert!(rows(&s)[2].contains("locked"), "{:?}", rows(&s));
    let from = rows(&s).len() - 2;
    pick(&mut s, "Clear data and reload");
    assert!(
        !removed(&fake) && reloads(&fake).is_empty(),
        "not asked yet"
    );
    // A double click's second press lands on the first one's row or on nothing: never on the row that clears.
    assert!(rows(&s).iter().position(|r| r == "Clear data").unwrap() < from);
    pick(&mut s, "Clear data");
    assert!(
        removed(&fake) && reloads(&fake).is_empty(),
        "reloads at the end"
    );
    assert_eq!(rows(&s)[1], "Clearing...");
    assert!(!rows(&s).contains(&"Forget this site".to_string()));
    drain(&mut s, &seen);
    // Both tabs of the site, not the other one, and the app's own records stay.
    assert_eq!(reloads(&fake), ["t1", "t3"]);
    assert!(s.view().site_menu.is_none());
    assert!(writes(&mut s).is_empty());
}

#[test]
fn cancel_and_a_page_that_moved_clear_nothing() {
    let (mut s, fake, seen) = at_site();
    s.open_site_card();
    drain(&mut s, &seen);
    pick(&mut s, "Forget this site");
    pick(&mut s, "Cancel");
    assert!(s.view().site_menu.is_none());
    s.open_site_card();
    pick(&mut s, "Forget this site");
    goes(&mut s, "t3", "https://elsewhere.example/");
    assert!(s.view().site_menu.is_none());
    s.site_menu_pick(3);
    drain(&mut s, &seen);
    assert!(!removed(&fake) && reloads(&fake).is_empty());
}

#[test]
fn an_old_count_does_not_reach_a_new_card() {
    let (mut s, fake, seen) = at_site();
    fake.state.borrow_mut().clear_silent = true;
    s.open_site_card();
    let old = fake
        .calls()
        .iter()
        .find_map(|c| match c {
            Call::SiteCookies(id, ..) => Some(*id),
            _ => None,
        })
        .unwrap();
    drain(&mut s, &seen);
    s.open_site_card();
    drain(&mut s, &seen);
    s.on_event(WebEvent::SiteCookies {
        id: old,
        result: Ok(99),
    });
    assert_eq!(rows(&s)[1], "Counting...");
}

#[test]
fn forget_takes_the_apps_records_of_the_site_and_no_others() {
    use fb_web::PermissionKind::Camera;
    let (mut s, fake, seen) = at_site();
    s.on_event(WebEvent::Permission {
        tab: "t3".into(),
        id: 1,
        kind: Camera,
        origin: ORIGIN.into(),
    });
    s.permission_choose(1);
    s.on_event(WebEvent::Permission {
        tab: "t2".into(),
        id: 2,
        kind: Camera,
        origin: "https://other.example".into(),
    });
    s.on_event(WebEvent::Zoom {
        tab: "t3".into(),
        url: format!("{ORIGIN}/"),
        percent: 150,
    });
    s.new_tab(&format!("{ORIGIN}/closed"), Place::End, true);
    drain(&mut s, &seen);
    let id = s.active().unwrap().to_string();
    s.close_tab(&id);
    assert_eq!(s.closed.len(), 1);
    s.pick("t3");
    drain(&mut s, &seen);
    s.take_store_ops();
    s.open_site_card();
    assert!(rows(&s).contains(&"Camera allowed".to_string()));
    pick(&mut s, "Forget this site");
    pick(&mut s, "Forget");
    drain(&mut s, &seen);
    let w = writes(&mut s);
    assert!(w.iter().any(|w| matches!(w, Write::DeleteSite(o)
        if o.contains(&ORIGIN.to_string()) && o.contains(&"http://www.shop.example".to_string()))));
    assert!(
        w.iter()
            .any(|w| matches!(w, Write::RemovePermission { origin, .. } if origin == ORIGIN))
    );
    assert!(s.closed.is_empty() && s.zoom_chip().is_none());
    // The other site's question still waits.
    assert!(s.perms.front_request("t2").is_some());
    assert_eq!(reloads(&fake), ["t1", "t3"]);
    // The page that comes back is not a visit, also when the site sends it to its sign-in page; the next one is.
    s.on_event(loaded_in("t3", &format!("{ORIGIN}/")));
    goes(&mut s, "t1", "https://www.shop.example/sign-in");
    assert!(
        !writes(&mut s)
            .iter()
            .any(|w| matches!(w, Write::Visit { .. }))
    );
    goes(&mut s, "t1", "https://www.shop.example/next");
    assert!(
        writes(&mut s)
            .iter()
            .any(|w| matches!(w, Write::Visit { .. }))
    );
}

#[test]
fn a_failed_or_silent_clear_reloads_and_says_so() {
    let (mut s, fake, seen) = at_site();
    s.open_site_card();
    drain(&mut s, &seen);
    fake.state.borrow_mut().site_cookies = Some(Err("no".into()));
    pick(&mut s, "Clear data and reload");
    pick(&mut s, "Clear data");
    drain(&mut s, &seen);
    assert_eq!(reloads(&fake).len(), 2);
    assert_eq!(rows(&s)[1], "Some data could not be cleared");
    fake.state.borrow_mut().clear_silent = true;
    pick(&mut s, "Clear data and reload");
    pick(&mut s, "Clear data");
    drain(&mut s, &seen);
    assert_eq!(rows(&s)[1], "Clearing...");
    s.tick(Instant::now() + Duration::from_secs(16));
    assert_eq!(rows(&s)[1], "Some data could not be cleared");
    assert_eq!(reloads(&fake).len(), 4);
}

#[test]
fn an_app_page_has_no_card() {
    let (mut s, _, _) = at_site();
    s.toggle_settings();
    s.open_site_card();
    assert!(s.view().site_menu.is_none());
}

// ---- clear browsing data ----

#[test]
fn the_key_opens_the_shield_page_at_the_clear() {
    let (mut s, _, _) = at_site();
    let acts = s.on_key(&Key::new(vk::DELETE, true, true, false), false);
    assert_eq!(acts, [UiAct::FocusShield, UiAct::ShowClear]);
    assert_eq!(s.view().clear, ClearForm::default());
}

#[test]
fn a_clear_runs_only_after_the_yes_through_a_view_of_its_own() {
    let (mut s, fake, seen) = at_site();
    s.set_clock(|| 10_000_000);
    s.clear_act("yes", 0);
    s.clear_act("ask", 0);
    // Any change ends the question.
    s.clear_act("pick", 1);
    s.clear_act("yes", 0);
    assert!(writes(&mut s).is_empty() && s.clear_job.is_none());
    s.clear_act("ask", 0);
    s.clear_act("yes", 0);
    assert_eq!(s.view().clear.state, ClearState::Busy);
    assert_eq!(fake.controllers(), 4);
    // The view is no tab.
    assert_eq!(order(&s), ["t1", "t2", "t3"]);
    drain(&mut s, &seen);
    assert_eq!(s.view().clear.state, ClearState::Done);
    assert_eq!(fake.controllers(), 3);
    let asked = fake.calls().into_iter().find_map(|c| match c {
        Call::ClearData(_, _, what, range) => Some((what, range)),
        _ => None,
    });
    let what = ClearWhat {
        history: true,
        cookies: true,
        cache: true,
    };
    // Seconds, not milliseconds.
    assert_eq!(asked, Some((what, Some((6_400.0, 10_060.0)))));
    assert!(writes(&mut s).contains(&Write::DeleteRange {
        from: 6_400_000,
        to: 10_060_000
    }));
}

#[test]
fn all_time_takes_the_closed_tabs_and_the_downloads_list_needs_no_engine() {
    let (mut s, fake, seen) = at_site();
    s.close_tab("t2");
    assert_eq!(s.closed.len(), 1);
    s.clear_act("range", 3);
    s.clear_act("ask", 0);
    s.clear_act("yes", 0);
    drain(&mut s, &seen);
    assert!(s.closed.is_empty());
    assert!(writes(&mut s).contains(&Write::ClearHistory));
    assert!(
        fake.calls()
            .iter()
            .any(|c| matches!(c, Call::ClearData(_, _, _, None)))
    );
    fake.state.borrow_mut().calls.clear();
    s.clear_act("pick", 0);
    s.clear_act("pick", 2);
    assert_eq!(s.view().clear.note(), "Nothing is picked.");
    s.clear_act("ask", 0);
    assert!(!s.view().clear.confirm);
    s.clear_act("pick", 3);
    s.clear_act("ask", 0);
    s.clear_act("yes", 0);
    assert_eq!(s.view().clear.state, ClearState::Done);
    assert!(fake.calls().is_empty());
    assert!(matches!(writes(&mut s)[..], [Write::ClearDownloads { .. }]));
}

#[test]
fn a_clear_that_fails_or_never_ends_says_so() {
    let (mut s, fake, seen) = at_site();
    fake.state.borrow_mut().clear_error = Some("no".into());
    s.clear_act("ask", 0);
    s.clear_act("yes", 0);
    drain(&mut s, &seen);
    assert_eq!(s.view().clear.state, ClearState::Failed);
    fake.state.borrow_mut().clear_silent = true;
    s.clear_act("ask", 0);
    s.clear_act("yes", 0);
    drain(&mut s, &seen);
    // Nothing else starts meanwhile.
    s.clear_act("ask", 0);
    assert!(!s.view().clear.confirm);
    s.tick(Instant::now() + Duration::from_secs(121));
    assert_eq!(s.view().clear.state, ClearState::Failed);
    assert_eq!(fake.controllers(), 3);
}
