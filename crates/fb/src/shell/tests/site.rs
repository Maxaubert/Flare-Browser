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
    assert_eq!(
        rows(&s)[..3],
        ["shop.example", "Connection is secure", "Counting..."]
    );
    drain(&mut s, &seen);
    assert_eq!(rows(&s)[2], "3 cookies, 4.0 KB stored");
    assert!(rows(&s)[3].contains("locked"), "{:?}", rows(&s));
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
    assert_eq!(rows(&s)[2], "Clearing...");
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
    assert_eq!(rows(&s)[2], "Counting...");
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
}

fn visits(s: &mut Shell) -> Vec<String> {
    writes(s)
        .into_iter()
        .filter_map(|w| match w {
            Write::Visit { url, .. } => Some(url),
            _ => None,
        })
        .collect()
}

/// The site forgotten on t1 (behind) and t3 (in front) at 1000 s, their reloads on the way as navigation 20.
fn forgotten() -> (Shell, FakeWeb, Seen) {
    let (mut s, fake, seen) = at_site();
    s.set_clock(|| 1_000_000);
    s.open_site_card();
    pick(&mut s, "Forget this site");
    pick(&mut s, "Forget");
    drain(&mut s, &seen);
    assert_eq!(reloads(&fake), ["t1", "t3"]);
    s.take_store_ops();
    for (tab, url) in [("t1", "https://www.shop.example/basket"), ("t3", ORIGIN)] {
        begins(&mut s, tab, url, 20);
    }
    (s, fake, seen)
}

fn begins(s: &mut Shell, tab: &str, url: &str, nav: u64) {
    s.on_event(WebEvent::Loading {
        tab: tab.into(),
        url: url.into(),
        nav,
    });
}

fn ends(s: &mut Shell, tab: &str, url: &str, nav: u64, ok: bool) {
    if ok {
        s.on_event(WebEvent::Url {
            tab: tab.into(),
            url: url.into(),
        });
    }
    s.on_event(WebEvent::Loaded {
        tab: tab.into(),
        url: url.into(),
        ok,
        status: "0".into(),
        nav,
    });
}

fn steps(s: &mut Shell, tab: &str, url: &str) {
    s.on_event(WebEvent::SameDocument {
        tab: tab.into(),
        url: url.into(),
    });
}

#[test]
fn a_forgotten_page_that_sends_itself_on_is_no_visit() {
    let (mut s, _, _) = forgotten();
    for tab in ["t1", "t3"] {
        ends(&mut s, tab, ORIGIN, 20, true);
        // The script finds the person signed out.
        steps(&mut s, tab, &format!("{ORIGIN}/login"));
        begins(&mut s, tab, &format!("{ORIGIN}/sign-in"), 21);
        ends(&mut s, tab, &format!("{ORIGIN}/sign-in"), 21, true);
    }
    assert_eq!(visits(&mut s), [""; 0]);
    // Later in front: what the person does. Behind, nobody was there to do it.
    s.set_clock(|| 1_011_000);
    steps(&mut s, "t1", &format!("{ORIGIN}/late"));
    steps(&mut s, "t3", &format!("{ORIGIN}/shoes"));
    assert_eq!(visits(&mut s), [format!("{ORIGIN}/shoes")]);
    // The tab behind comes to the front: its page has a moment again, then it is the person's.
    s.pick("t1");
    s.reveal();
    steps(&mut s, "t1", &format!("{ORIGIN}/login"));
    assert_eq!(visits(&mut s), [""; 0]);
    s.set_clock(|| 1_022_000);
    steps(&mut s, "t1", &format!("{ORIGIN}/hats"));
    assert_eq!(visits(&mut s), [format!("{ORIGIN}/hats")]);
}

#[test]
fn a_forget_reload_that_lands_elsewhere_fails_or_never_comes_hides_no_other_visit() {
    // Sent to a sign-in site: no visit. The next page there is one.
    let (mut s, _, _) = forgotten();
    begins(&mut s, "t3", "https://accounts.example/in", 20);
    ends(&mut s, "t3", "https://accounts.example/in", 20, true);
    assert_eq!(visits(&mut s), [""; 0]);
    begins(&mut s, "t3", "https://accounts.example/help", 21);
    ends(&mut s, "t3", "https://accounts.example/help", 21, true);
    assert_eq!(visits(&mut s), ["https://accounts.example/help"]);
    // The reload fails: another site is a visit at once, and the typed address of the forgotten one too.
    let (mut s, _, _) = forgotten();
    ends(&mut s, "t3", ORIGIN, 20, false);
    begins(&mut s, "t3", "https://news.example/", 21);
    ends(&mut s, "t3", "https://news.example/", 21, true);
    assert_eq!(visits(&mut s), ["https://news.example/"]);
    let (mut s, _, _) = forgotten();
    ends(&mut s, "t3", ORIGIN, 20, false);
    s.go_to("t3", &format!("{ORIGIN}/"));
    begins(&mut s, "t3", &format!("{ORIGIN}/"), 21);
    ends(&mut s, "t3", &format!("{ORIGIN}/"), 21, true);
    assert_eq!(visits(&mut s), [format!("{ORIGIN}/")]);
    // It never ends (the page's own question was answered with stay): the quiet does.
    let (mut s, _, _) = forgotten();
    s.set_clock(|| 1_031_000);
    steps(&mut s, "t3", &format!("{ORIGIN}/shoes"));
    assert_eq!(visits(&mut s), [format!("{ORIGIN}/shoes")]);
}

#[test]
fn a_tab_on_its_way_to_another_site_is_not_loaded_again() {
    let (mut s, fake, seen) = at_site();
    s.open_site_card();
    pick(&mut s, "Clear data and reload");
    pick(&mut s, "Clear data");
    // A link pressed meanwhile: the address is still the old one. And a redirect inside the site.
    begins(&mut s, "t3", "https://elsewhere.example/", 30);
    begins(&mut s, "t1", "https://www.shop.example/next", 30);
    drain(&mut s, &seen);
    assert_eq!(reloads(&fake), ["t1"]);
    ends(&mut s, "t3", "https://elsewhere.example/", 30, true);
    s.tick(Instant::now() + Duration::from_secs(60));
    assert_eq!(reloads(&fake), ["t1"]);
}

/// t3 on its way elsewhere as the site was forgotten; it holds the camera.
fn forgotten_on_its_way() -> (Shell, FakeWeb, Seen) {
    let (mut s, fake, seen) = at_site();
    s.set_clock(|| 1_000_000);
    s.on_event(WebEvent::Permission {
        tab: "t3".into(),
        id: 1,
        kind: fb_web::PermissionKind::Camera,
        origin: ORIGIN.into(),
    });
    s.permission_choose(1);
    s.open_site_card();
    pick(&mut s, "Forget this site");
    pick(&mut s, "Forget");
    begins(&mut s, "t3", "https://hangs.example/", 30);
    drain(&mut s, &seen);
    assert_eq!(reloads(&fake), ["t1"]);
    s.take_store_ops();
    (s, fake, seen)
}

/// A page that kept a load elsewhere going stayed as it was, and could write the site's data back.
#[test]
fn a_cleared_page_that_does_not_leave_is_loaded_again() {
    let camera = |s: &Shell| s.perms.holds("t3");
    // The load brings nothing (a file, no content, a stop).
    let (mut s, fake, _) = forgotten_on_its_way();
    assert!(camera(&s), "its icon stays while the page does");
    steps(&mut s, "t3", &format!("{ORIGIN}/back"));
    assert_eq!(visits(&mut s), [""; 0]);
    ends(&mut s, "t3", "https://hangs.example/", 30, false);
    assert_eq!(reloads(&fake), ["t1", "t3"]);
    assert!(!camera(&s));
    // Once, and the page that comes back is no visit.
    begins(&mut s, "t3", ORIGIN, 31);
    ends(&mut s, "t3", ORIGIN, 31, true);
    s.tick(Instant::now() + Duration::from_secs(60));
    assert_eq!(reloads(&fake), ["t1", "t3"]);
    assert_eq!(visits(&mut s), [""; 0]);
    // A load that never ends, and new ones that take its place.
    let (mut s, fake, _) = forgotten_on_its_way();
    s.tick(Instant::now() + Duration::from_secs(5));
    begins(&mut s, "t3", "https://hangs.example/2", 31);
    ends(&mut s, "t3", "https://hangs.example/", 30, false);
    assert_eq!(reloads(&fake), ["t1"]);
    s.tick(Instant::now() + Duration::from_secs(16));
    assert_eq!(reloads(&fake), ["t1", "t3"]);
    // A step inside the page is no new page.
    let (mut s, fake, _) = forgotten_on_its_way();
    begins(&mut s, "t3", &format!("{ORIGIN}/#a"), 31);
    steps(&mut s, "t3", &format!("{ORIGIN}/#a"));
    s.on_event(WebEvent::Loaded {
        tab: "t3".into(),
        url: format!("{ORIGIN}/#a"),
        ok: true,
        status: "0".into(),
        nav: 31,
    });
    assert_eq!(reloads(&fake), ["t1", "t3"]);
    // An address the person typed gets the time it needs.
    let (mut s, fake, _) = forgotten_on_its_way();
    s.go_to("t3", "https://slow.example/");
    begins(&mut s, "t3", "https://slow.example/", 31);
    s.tick(Instant::now() + Duration::from_secs(60));
    assert_eq!(reloads(&fake), ["t1"]);
    ends(&mut s, "t3", "https://slow.example/", 31, true);
    assert_eq!(visits(&mut s), ["https://slow.example/"]);
    // Gone from the site: what the person does there later is a visit again.
    begins(&mut s, "t3", &format!("{ORIGIN}/"), 32);
    ends(&mut s, "t3", &format!("{ORIGIN}/"), 32, true);
    assert_eq!(visits(&mut s), [format!("{ORIGIN}/")]);
    assert!(!camera(&s));
}

fn clears(fake: &FakeWeb) -> usize {
    let is = |c: &&Call| matches!(c, Call::SiteCookies(_, _, true));
    fake.calls().iter().filter(is).count()
}

/// What it wrote after the clear goes too, before it loads again.
#[test]
fn a_page_that_outlived_the_clear_is_cleared_once_more_when_no_other_tab_is_there() {
    let alone = || {
        let (mut s, fake, seen) = at_site();
        goes(&mut s, "t1", "https://third.example/");
        s.take_store_ops();
        s.open_site_card();
        pick(&mut s, "Clear data and reload");
        pick(&mut s, "Clear data");
        begins(&mut s, "t3", "https://hangs.example/", 30);
        drain(&mut s, &seen);
        assert_eq!((clears(&fake), reloads(&fake).len()), (1, 0));
        (s, fake, seen)
    };
    // It stays: cleared, and loaded again only at the answer.
    let (mut s, fake, seen) = alone();
    ends(&mut s, "t3", "https://hangs.example/", 30, false);
    assert_eq!((clears(&fake), reloads(&fake).len()), (2, 0));
    drain(&mut s, &seen);
    assert_eq!((clears(&fake), reloads(&fake)), (2, vec!["t3".into()]));
    // It leaves: cleared, and the new page is let be.
    let (mut s, fake, seen) = alone();
    ends(&mut s, "t3", "https://hangs.example/", 30, true);
    drain(&mut s, &seen);
    assert_eq!((clears(&fake), reloads(&fake).len()), (2, 0));
    // The person types another address before the second answer: that load is not taken away.
    let (mut s, fake, seen) = alone();
    ends(&mut s, "t3", "https://hangs.example/", 30, false);
    s.go_to("t3", "https://slow.example/");
    begins(&mut s, "t3", "https://slow.example/", 31);
    drain(&mut s, &seen);
    assert_eq!((clears(&fake), reloads(&fake).len()), (2, 0));
    // Another tab went to the site meanwhile: the person may have signed in there.
    let (mut s, fake, seen) = alone();
    goes(&mut s, "t1", &format!("{ORIGIN}/account"));
    ends(&mut s, "t3", "https://hangs.example/", 30, false);
    drain(&mut s, &seen);
    assert_eq!((clears(&fake), reloads(&fake)), (1, vec!["t3".into()]));
}

#[test]
fn the_question_says_how_many_tabs_load_again_and_whose_cookies_go() {
    let reloads_two = "Signs you out, reloads 2 tabs".to_string();
    let reloads_one = "Signs you out, then reloads".to_string();
    let ports = "Cookies of all ports go".to_string();
    for word in ["Clear data and reload", "Forget this site"] {
        let (mut s, _, _) = at_site();
        let two = s.new_window(false).expect("a second window");
        assert!(s.select(two));
        s.new_blank_tab();
        let here = s.active().unwrap().to_string();
        goes(&mut s, &here, &format!("{ORIGIN}/"));
        s.open_site_card();
        pick(&mut s, word);
        let three = "Signs you out, reloads 3 tabs".to_string();
        assert!(rows(&s).contains(&three), "{:?}", rows(&s));
        assert!(!rows(&s).contains(&ports));
        s.close_site_menu();
        goes(&mut s, "t1", "http://localhost:3000/");
        s.open_site_card();
        pick(&mut s, word);
        assert!(rows(&s).contains(&reloads_two), "{:?}", rows(&s));
        s.close_site_menu();
        assert!(s.select(MAIN_WINDOW));
        s.pick("t1");
        s.reveal();
        s.open_site_card();
        pick(&mut s, word);
        assert!(rows(&s).contains(&reloads_one) && rows(&s).contains(&ports));
    }
}

#[test]
fn a_double_click_answers_no_question_and_stays_on_the_card() {
    use fb_web::PermissionKind::{Camera, Location};
    let long = "a-very-long-name-of-a-shop.with.many.parts.under.one.long-company-name.example";
    let names = [
        ORIGIN.to_string(),
        format!("https://{long}"),
        "http://localhost:3000".to_string(),
    ];
    for origin in names {
        for granted in 0..=2 {
            let (mut s, _, seen) = at_site();
            goes(&mut s, "t3", &format!("{origin}/"));
            for (id, kind) in [(1, Camera), (2, Location)].into_iter().take(granted) {
                s.on_event(WebEvent::Permission {
                    tab: "t3".into(),
                    id,
                    kind,
                    origin: origin.clone(),
                });
                s.permission_choose(1);
            }
            for word in ["Clear data and reload", "Forget this site"] {
                s.open_site_card();
                drain(&mut s, &seen);
                let at = rows(&s).iter().position(|r| r == word).unwrap();
                pick(&mut s, word);
                let question = rows(&s);
                assert!(question.len() > at, "{question:?} is under row {at}");
                let last = question.iter().position(|r| r == "Cancel").unwrap();
                assert!(last < at, "{question:?}: row {at} answers");
                s.site_menu_pick(at);
                assert_eq!(rows(&s), question);
                s.close_site_menu();
            }
        }
    }
}

#[test]
fn a_long_name_is_whole_in_the_question() {
    let (mut s, _, _) = at_site();
    let long = "secure.login.accounts.shop-of-one-company.example";
    goes(&mut s, "t3", &format!("https://{long}/"));
    s.open_site_card();
    let named = |rows: &[String]| rows.concat().contains(long);
    assert!(named(&rows(&s)), "{:?}", rows(&s));
    pick(&mut s, "Forget this site");
    assert!(
        named(&rows(&s)) && rows(&s)[0] == "Forget:",
        "{:?}",
        rows(&s)
    );
    // Too long for its rows: the end, which says whose it is, stays.
    goes(
        &mut s,
        "t3",
        &format!("https://{}{long}/", "sub.".repeat(30)),
    );
    s.open_site_card();
    assert!(rows(&s)[0].starts_with('\u{2026}'), "{:?}", rows(&s));
    assert!(named(&rows(&s)), "{:?}", rows(&s));
    assert!(rows(&s)[3].starts_with("Connection"));
}

#[test]
fn the_card_says_how_the_connection_is() {
    let (mut s, _, _) = at_site();
    goes(&mut s, "t3", "http://plain.example/");
    s.open_site_card();
    let mark = |s: &Shell| s.view().site_menu.expect("a card").glyphs[1];
    assert_eq!(rows(&s)[1], "Not secure: not encrypted");
    assert_eq!(mark(&s), "warn");
    goes(&mut s, "t3", "https://bad.example/");
    s.cert_errors
        .insert(crate::shell::site_of("https://bad.example/"));
    s.open_site_card();
    assert_eq!(rows(&s)[1], "Not secure: bad certificate");
    assert_eq!(mark(&s), "warn");
    goes(&mut s, "t3", "https://good.example/");
    s.open_site_card();
    assert_eq!(mark(&s), "note");
}

#[test]
fn a_failure_is_said_once_and_hides_no_count() {
    let (mut s, fake, seen) = at_site();
    let failure = "Some data could not be cleared".to_string();
    fake.state.borrow_mut().site_cookies = Some(Err("no".into()));
    s.open_site_card();
    pick(&mut s, "Clear data and reload");
    pick(&mut s, "Clear data");
    fake.state.borrow_mut().site_cookies = Some(Ok(2));
    drain(&mut s, &seen);
    assert_eq!(rows(&s)[2..4], ["2 cookies, 4.0 KB stored", &failure]);
    s.open_site_card();
    drain(&mut s, &seen);
    assert!(!rows(&s).contains(&failure), "{:?}", rows(&s));
    // The card is closed when it fails: the next one says it, once.
    fake.state.borrow_mut().site_cookies = Some(Err("no".into()));
    pick(&mut s, "Clear data and reload");
    pick(&mut s, "Clear data");
    s.close_site_menu();
    drain(&mut s, &seen);
    s.open_site_card();
    assert!(rows(&s).contains(&failure));
    s.open_site_card();
    assert!(!rows(&s).contains(&failure));
}

#[test]
fn another_sites_clear_leaves_this_sites_card_as_it_is() {
    let (mut s, fake, seen) = at_site();
    fake.state.borrow_mut().clear_silent = true;
    s.open_site_card();
    pick(&mut s, "Clear data and reload");
    pick(&mut s, "Clear data");
    drain(&mut s, &seen);
    assert_eq!(rows(&s)[2], "Clearing...");
    fake.state.borrow_mut().clear_silent = false;
    s.pick("t2");
    drain(&mut s, &seen);
    s.open_site_card();
    drain(&mut s, &seen);
    assert_eq!(rows(&s)[2], "No cookies, 4.0 KB stored");
    pick(&mut s, "Clear data and reload");
    pick(&mut s, "Clear data");
    drain(&mut s, &seen);
    assert_eq!(reloads(&fake), ["t2"]);
    // The slow one still ends by itself.
    s.tick(Instant::now() + Duration::from_secs(16));
    assert_eq!(reloads(&fake), ["t2", "t1", "t3"]);
}

/// The engine's clears asked for: what, and the range.
fn engine_clears(fake: &FakeWeb) -> Vec<(ClearWhat, Option<(f64, f64)>)> {
    fake.calls()
        .into_iter()
        .filter_map(|c| match c {
            Call::ClearData(_, _, what, range) => Some((what, range)),
            _ => None,
        })
        .collect()
}

const HISTORY: ClearWhat = ClearWhat {
    history: true,
    cookies: false,
    cache: false,
    downloads: false,
};

#[test]
fn the_engines_own_history_of_a_forgotten_site_goes_at_the_next_start() {
    let (mut s, fake, seen) = at_site();
    s.set_clock(|| 1_000_000);
    for word in ["Clear data", "Forget", "Forget"] {
        let first = if word == "Forget" {
            "Forget this site"
        } else {
            "Clear data and reload"
        };
        s.open_site_card();
        pick(&mut s, first);
        pick(&mut s, word);
        drain(&mut s, &seen);
        // Not now: every open tab would lose its Back.
        assert_eq!(engine_clears(&fake), []);
        let saved = s.take_owed_save();
        assert_eq!(saved.is_some(), word == "Forget");
        assert!(saved.is_none_or(|v| v.as_array().unwrap().len() == 1));
    }
    s.owed_changed = true;
    let saved = s.take_owed_save().unwrap();
    // It fails once, and is tried at each start until it is done.
    for (error, left) in [(Some("no".to_string()), 1), (None, 0)] {
        let (s, fake, seen) = shell();
        let mut s = s.with_owed(&saved);
        fake.state.borrow_mut().clear_error = error;
        s.open("https://other.example/", rect(800));
        drain(&mut s, &seen);
        s.new_tab("https://other.example/2", Place::End, true);
        drain(&mut s, &seen);
        assert_eq!(engine_clears(&fake), [(HISTORY, Some((0.0, 1_000.0)))]);
        assert_eq!(s.owed.len(), left);
        assert_eq!(s.take_owed_save().is_some(), left == 0);
    }
}

#[test]
fn a_clear_cut_off_by_the_end_goes_on_at_the_next_start() {
    let (mut s, fake, seen) = at_site();
    s.set_clock(|| 10_000_000);
    s.clear_act("pick", 1);
    s.clear_act("range", 3);
    s.clear_act("ask", 0);
    s.clear_act("yes", 0);
    let saved = s.take_owed_save().expect("saved before the engine is done");
    drain(&mut s, &seen);
    assert_eq!(s.view().clear.state, ClearState::Done);
    assert_eq!(s.take_owed_save(), Some(serde_json::json!([])));
    assert_eq!(engine_clears(&fake).len(), 1);
    let (s, fake, seen) = shell();
    let mut s = s.with_owed(&saved);
    s.open("https://other.example/", rect(800));
    drain(&mut s, &seen);
    let what = ClearWhat {
        cookies: true,
        cache: true,
        ..HISTORY
    };
    // Up to the time of the question: a login made since stays.
    assert_eq!(engine_clears(&fake), [(what, Some((0.0, 10_000.0)))]);
    assert_eq!(s.view().clear, ClearForm::default());
    // What is not a clear is left out.
    let bad = serde_json::json!([1, {}, {"history": true}, {"history": true, "from": 5, "to": 2}]);
    assert!(shell().0.with_owed(&bad).owed.is_empty());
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
    assert_eq!(rows(&s)[3], "Some data could not be cleared");
    fake.state.borrow_mut().clear_silent = true;
    pick(&mut s, "Clear data and reload");
    pick(&mut s, "Clear data");
    drain(&mut s, &seen);
    assert_eq!(rows(&s)[2], "Clearing...");
    s.tick(Instant::now() + Duration::from_secs(16));
    assert_eq!(rows(&s)[3], "Some data could not be cleared");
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
        downloads: false,
    };
    // Seconds, not milliseconds.
    assert_eq!(asked, Some((what, Some((6_400.0, 10_060.0)))));
    assert!(writes(&mut s).contains(&Write::DeleteRange {
        from: 6_400_000,
        to: 10_060_000
    }));
}

#[test]
fn all_time_takes_the_closed_tabs_and_the_downloads_list_goes_from_the_engine_too() {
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
    drain(&mut s, &seen);
    assert_eq!(s.view().clear.state, ClearState::Done);
    let list = ClearWhat {
        downloads: true,
        ..ClearWhat::default()
    };
    assert!(
        fake.calls()
            .iter()
            .any(|c| matches!(c, Call::ClearData(_, _, what, None) if *what == list))
    );
    assert!(matches!(writes(&mut s)[..], [Write::ClearDownloads { .. }]));
}

#[test]
fn the_question_names_what_goes_and_from_when() {
    let ask = |range, picks| {
        ClearForm {
            range,
            picks,
            confirm: true,
            ..ClearForm::default()
        }
        .note()
    };
    let end = "This cannot be undone.";
    for (range, picks, says) in [
        (
            0,
            [true, false, true, false],
            "Delete history and cached files from the last hour?",
        ),
        (
            1,
            [false, true, false, false],
            "Delete cookies from the last day?",
        ),
        (
            2,
            [false, false, false, true],
            "Delete the downloads list from the last week?",
        ),
        (
            3,
            [true; 4],
            "Delete history, cookies, cached files and the downloads list from all time?",
        ),
    ] {
        assert_eq!(ask(range, picks), format!("{says} {end}"));
    }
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

#[test]
fn the_choices_and_the_result_stay_while_the_settings_tab_is_open() {
    let (mut s, fake, seen) = at_site();
    s.open_clear();
    drain(&mut s, &seen);
    s.clear_act("range", 3);
    s.clear_act("pick", 1);
    s.clear_act("ask", 0);
    s.pick("t2");
    let acts = s.open_clear();
    assert!(acts.contains(&UiAct::ShowClear));
    let form = s.view().clear;
    assert_eq!((form.range, form.picks), (3, [true, true, true, false]));
    assert!(!form.confirm, "the question ended");
    s.clear_act("ask", 0);
    s.clear_act("yes", 0);
    s.pick("t2");
    drain(&mut s, &seen);
    s.open_clear();
    assert_eq!(s.view().clear.note(), "Cleared.");
    // Closed and opened: as new.
    s.close_shield();
    s.open_clear();
    assert_eq!(s.view().clear, ClearForm::default());
    // It ended with no settings tab to say so: the next one does.
    fake.state.borrow_mut().clear_error = Some("no".into());
    s.clear_act("ask", 0);
    s.clear_act("yes", 0);
    s.close_shield();
    drain(&mut s, &seen);
    s.open_clear();
    assert_eq!(s.view().clear.state, ClearState::Failed);
    s.close_shield();
    s.open_clear();
    assert_eq!(s.view().clear, ClearForm::default());
}

#[test]
fn a_clear_goes_on_when_its_window_closes() {
    let (mut s, fake, seen) = at_site();
    let main = s.selected();
    let two = s.new_window(false).expect("a second window");
    assert!(s.select(two));
    s.new_tab("https://other.example/2", Place::End, true);
    drain(&mut s, &seen);
    let before = fake.controllers();
    s.clear_act("range", 3);
    s.clear_act("ask", 0);
    s.clear_act("yes", 0);
    assert_eq!(fake.controllers(), before + 1);
    let clears = |fake: &FakeWeb| {
        fake.calls()
            .into_iter()
            .filter(|c| matches!(c, Call::ClearData(_, _, _, None)))
            .count()
    };
    assert!(s.close_window(two));
    assert_eq!(s.selected(), main);
    // The tab and the view went, a new view came.
    assert_eq!(fake.controllers(), before);
    drain(&mut s, &seen);
    assert!(clears(&fake) >= 1);
    assert_eq!(s.view().clear.state, ClearState::Done);
    assert_eq!(fake.controllers(), before - 1);
    // Another window's end leaves the clear alone.
    let two = s.new_window(false).expect("a second window");
    s.clear_act("ask", 0);
    s.clear_act("yes", 0);
    let job = s.clear_job.as_ref().map(|j| format!("{j:?}"));
    assert!(s.close_window(two));
    assert_eq!(s.clear_job.as_ref().map(|j| format!("{j:?}")), job);
}
