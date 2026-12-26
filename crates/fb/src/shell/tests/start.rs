//! Tests of `shell/start.rs`.

use super::*;
use crate::start_page::{StartIcon, StartPage};
use fb_store::Write;

const HOME: &str = "http://127.0.0.1:1/home";

fn custom() -> (Shell, FakeWeb, Seen) {
    let (s, fake, seen) = shell();
    let s = s.with_start_page(StartPage {
        custom: true,
        address: HOME.into(),
        ..StartPage::default()
    });
    (s, fake, seen)
}

fn visits(s: &mut Shell) -> Vec<String> {
    s.take_store_ops()
        .into_iter()
        .filter_map(|op| match op {
            StoreOp::Write(Write::Visit { url, .. }) => Some(url),
            _ => None,
        })
        .collect()
}

/// The first tab, then Ctrl+T: the new tab's id.
fn open_new() -> (Shell, FakeWeb, Seen, String) {
    let (mut s, fake, seen) = custom();
    s.open("http://127.0.0.1:1/a", rect(800));
    drain(&mut s, &seen);
    s.take_store_ops();
    assert_eq!(s.on_key(&ctrl(vk::T), false), [UiAct::FocusAddress]);
    let id = s.active().unwrap().to_string();
    (s, fake, seen, id)
}

fn land(s: &mut Shell, tab: &str, url: &str) {
    s.on_event(WebEvent::Url {
        tab: tab.into(),
        url: url.into(),
    });
    s.on_event(loaded_in(tab, url));
}

#[test]
fn a_new_tab_opens_the_address_with_an_empty_field_and_is_no_visit() {
    let (mut s, _fake, seen, id) = open_new();
    assert!(s.is_untouched(&id));
    assert_eq!(s.page().url, HOME);
    assert_eq!(s.view().address, "");
    // A redirect, its load and its title leave the field empty and write no visit.
    drain(&mut s, &seen);
    land(&mut s, &id, "http://127.0.0.1:1/home/en");
    s.on_event(WebEvent::Title {
        tab: id.clone(),
        title: "Home".into(),
    });
    s.on_event(WebEvent::SameDocument {
        tab: id.clone(),
        url: "http://127.0.0.1:1/home/en/step".into(),
    });
    assert_eq!(s.view().address, "");
    assert_eq!(s.view().security, Security::None);
    assert!(visits(&mut s).is_empty());
    // Taken by the person: the address shows, and where they go next is a visit.
    s.touch_front();
    assert_eq!(s.view().address, "http://127.0.0.1:1/home/en/step");
    land(&mut s, &id, "http://127.0.0.1:1/next");
    assert_eq!(visits(&mut s), ["http://127.0.0.1:1/next"]);
}

#[test]
fn typing_an_address_takes_the_tab_and_that_is_a_visit_even_to_the_same_page() {
    let (mut s, _fake, seen, id) = open_new();
    drain(&mut s, &seen);
    assert!(s.submit_address(HOME));
    assert!(!s.is_untouched(&id));
    s.on_event(loaded_in(&id, HOME));
    assert_eq!(visits(&mut s), [HOME]);
}

#[test]
fn a_click_before_the_page_loaded_still_counts_no_visit_of_the_new_tabs_own_page() {
    let (mut s, _fake, _seen, id) = open_new();
    s.touch_front();
    land(&mut s, &id, HOME);
    assert!(visits(&mut s).is_empty());
}

/// A link clicked on the new tab's page while that page still loads: its load is cut off, and the link is a visit.
#[test]
fn a_link_clicked_before_the_new_tabs_own_page_loaded_is_a_visit() {
    let (mut s, _fake, _seen, id) = open_new();
    let next = "http://127.0.0.1:1/next";
    let loading = |url: &str, nav| WebEvent::Loading {
        tab: id.clone(),
        url: url.into(),
        nav,
    };
    s.on_event(loading(HOME, 1));
    s.on_event(WebEvent::Url {
        tab: id.clone(),
        url: HOME.into(),
    });
    s.touch_front();
    s.on_event(loading(next, 2));
    s.on_event(WebEvent::Loaded {
        tab: id.clone(),
        url: HOME.into(),
        ok: false,
        status: "9".into(),
        nav: 1,
    });
    assert!(visits(&mut s).is_empty());
    land(&mut s, &id, next);
    assert_eq!(visits(&mut s), [next]);
}

#[test]
fn the_field_keeps_the_keys_when_the_page_comes_up_and_when_the_tab_comes_back() {
    let (mut s, _fake, seen) = custom();
    s.open(HOME, rect(800));
    drain(&mut s, &seen);
    // A first start with nothing to restore.
    let (mut s, _fake, seen) = custom();
    s.restore(&Session::default(), None, rect(800));
    assert!(s.is_untouched("t1"));
    let acts = s.on_event(WebEvent::Ready { tab: "t1".into() });
    assert_eq!(acts, [UiAct::HoldAddress]);
    drain(&mut s, &seen);
    s.new_tab("http://127.0.0.1:1/b", Place::End, true);
    assert_eq!(s.pick("t1"), [UiAct::FocusAddress]);
}

#[test]
fn the_last_tab_closed_gives_a_new_one_and_an_untouched_tab_is_not_reopened() {
    let (mut s, _fake, seen) = custom();
    s.open("http://127.0.0.1:1/a", rect(800));
    drain(&mut s, &seen);
    assert_eq!(s.close_tab("t1"), [UiAct::FocusAddress]);
    let id = s.active().unwrap().to_string();
    assert!(s.is_untouched(&id));
    s.close_tab(&id);
    // Only the page the person had is on the closed list.
    s.on_key(&Key::new(vk::T, true, true, false), false);
    assert_eq!(s.page().url, "http://127.0.0.1:1/a");
}

#[test]
fn the_old_page_stays_until_the_new_one_has_loaded() {
    let (mut s, fake, seen, id) = open_new();
    // The page has nothing to show until its load ends; then it answers when asked whether it has painted.
    fake.state.borrow_mut().cdp = Some(Box::new(|_, js| {
        if js.contains("first-contentful-paint") {
            Err("the page went".into())
        } else {
            Ok("{}".into())
        }
    }));
    let now = Instant::now();
    s.tick(now);
    assert!(visible(&fake, "t1"), "the old page is still up");
    drain_events(&mut s, &seen);
    s.on_event(loaded_in(&id, HOME));
    s.tick(Instant::now() + Duration::from_millis(hold::PAINT_MS + 10));
    drain_events(&mut s, &seen);
    s.tick(Instant::now() + Duration::from_millis(hold::PAINT_MS + hold::SWAP_MS + 20));
    assert!(!visible(&fake, "t1"));
    assert!(visible(&fake, &id));
}

/// The questions for the first paint asked of `tab`.
fn first_paint_asks(fake: &FakeWeb, tab: &str) -> Vec<u64> {
    fake.calls()
        .into_iter()
        .filter_map(|c| match c {
            fb_web::fake::Call::Cdp(t, id, _, p)
                if t == tab && p.contains("first-contentful-paint") =>
            {
                Some(id)
            }
            _ => None,
        })
        .collect()
}

#[test]
fn a_page_shows_at_its_first_paint_though_it_still_loads() {
    let (mut s, fake, _seen, id) = open_new();
    let answer = |s: &mut Shell, n: u64, result: Result<String, String>| {
        s.on_event(WebEvent::Cdp {
            tab: id.clone(),
            id: n,
            result,
        });
    };
    let asked = first_paint_asks(&fake, &id);
    assert_eq!(asked.len(), 1);
    // The blank page went when the address came: no paint, and the new page is asked at the next look.
    answer(&mut s, asked[0], Err("navigated".into()));
    assert!(s.is_held(&id));
    s.tick(Instant::now());
    let asked = first_paint_asks(&fake, &id);
    assert_eq!(asked.len(), 2);
    s.tick(Instant::now() + Duration::from_millis(hold::PAINT_MS * 10));
    assert!(s.is_held(&id), "it has said nothing yet");
    assert_eq!(first_paint_asks(&fake, &id).len(), 2, "asked once");
    // It drew: it is in its place at once, no load has ended.
    answer(&mut s, asked[1], Ok("{}".into()));
    assert!(!s.is_held(&id));
    assert!(s.page().loading);
    assert!(visible(&fake, "t1"), "the old page is still under it");
}

#[test]
fn the_address_that_comes_is_asked_for_its_first_paint_at_once() {
    let (mut s, fake, _seen, id) = open_new();
    let answer = |s: &mut Shell, n: u64, result: Result<String, String>| {
        s.on_event(WebEvent::Cdp {
            tab: id.clone(),
            id: n,
            result,
        });
    };
    let comes = |s: &mut Shell| {
        s.on_event(WebEvent::Url {
            tab: id.clone(),
            url: HOME.into(),
        });
    };
    answer(
        &mut s,
        first_paint_asks(&fake, &id)[0],
        Err("no web view".into()),
    );
    comes(&mut s);
    // No tick in between.
    let asked = first_paint_asks(&fake, &id);
    assert_eq!(asked.len(), 2);
    // The blank page's answer comes late: it says nothing of this one.
    answer(&mut s, asked[0], Err("navigated".into()));
    s.tick(Instant::now());
    assert!(s.is_held(&id));
    assert_eq!(first_paint_asks(&fake, &id).len(), 2);
    answer(&mut s, asked[1], Ok("{}".into()));
    assert!(!s.is_held(&id));
    // In its place it is not asked for a first paint again.
    comes(&mut s);
    assert_eq!(first_paint_asks(&fake, &id).len(), 2);
}

#[test]
fn links_and_duplicates_are_ordinary_tabs_and_the_default_is_unchanged() {
    let (mut s, _fake, seen, id) = open_new();
    drain(&mut s, &seen);
    s.on_event(WebEvent::NewTab {
        tab: id,
        url: "http://127.0.0.1:1/link".into(),
        behind: false,
        link: false,
        ask: None,
    });
    assert!(!s.is_untouched(s.active().unwrap()));
    s.set_start_page(StartPage::default());
    s.new_blank_tab();
    assert_eq!(s.page().url, START_PAGE);
    assert!(!s.is_untouched(s.active().unwrap()));
}

#[test]
fn a_link_on_the_new_tab_page_opens_in_its_tab() {
    let (mut s, fake, seen, id) = open_new();
    drain(&mut s, &seen);
    let home = s.start_page().url().unwrap();
    // The site moves it on by itself (a sign-in): still the new tab page.
    let landed = "http://127.0.0.1:1/dash".to_string();
    land(&mut s, &id, &landed);
    s.touch(&id);
    let link = |s: &mut Shell, tab: &str, link: bool, behind: bool| {
        let before = s.tabs().len();
        s.on_event(WebEvent::NewTab {
            tab: tab.into(),
            url: "http://127.0.0.1:1/link".into(),
            behind,
            link,
            ask: None,
        });
        s.tabs().len() - before
    };
    assert_eq!(link(&mut s, &id, true, false), 0);
    // The page goes there by itself, and the address stays the page's until the new one is there.
    let sent = fake.calls().iter().any(|c| {
        matches!(c, Call::Cdp(t, _, method, params) if *t == id && method == "Runtime.evaluate"
            && params.contains(r#"location.assign(\"http://127.0.0.1:1/link\")"#))
    });
    assert!(sent);
    assert_eq!(
        (s.active(), s.page().url.as_str()),
        (Some(id.as_str()), landed.as_str())
    );
    // From the page it led to, a link gets its tab as ever.
    land(&mut s, &id, "http://127.0.0.1:1/link");
    assert_eq!(link(&mut s, &id, true, false), 1);
    // Back on the page, or at the address itself: the same again.
    for at in [landed.as_str(), home.as_str()] {
        land(&mut s, &id, at);
        assert_eq!(link(&mut s, &id, true, false), 0, "{at}");
    }
    // Ctrl+click, and a window that works with the page (a sign-in), get their tab.
    land(&mut s, &id, &home);
    assert_eq!(link(&mut s, &id, true, true), 1);
    assert_eq!(link(&mut s, &id, false, false), 1);
    // Switched off.
    let mut start = s.start_page().clone();
    start.links_apart = true;
    s.set_start_page(start);
    assert_eq!(link(&mut s, &id, true, false), 1);
}

#[test]
fn a_page_that_never_loads_holds_the_old_one_no_longer_than_any() {
    let (mut s, fake, _seen, id) = open_new();
    s.tick(Instant::now() + Duration::from_millis(hold::HOLD_MS + 10));
    s.tick(Instant::now() + Duration::from_millis(hold::HOLD_MS + hold::SWAP_MS + 20));
    assert!(!visible(&fake, "t1"));
    assert!(visible(&fake, &id));
    assert_eq!(s.view().address, "");
}

/// The row of the tab in front: its title and the number of the browser's own icon.
fn front_row(s: &Shell) -> (String, i32) {
    let v = s.view();
    let r = v.rows.iter().find(|r| r.active).unwrap();
    (r.title.clone(), r.start_icon)
}

fn title(s: &mut Shell, tab: &str, title: &str) {
    s.on_event(WebEvent::Title {
        tab: tab.into(),
        title: title.into(),
    });
}

/// Issue 129.
#[test]
fn a_new_tab_at_an_address_says_new_tab_until_the_person_goes_somewhere_in_it() {
    let (mut s, _fake, _seen, id) = open_new();
    let new = ("New tab".to_string(), 0);
    land(&mut s, &id, HOME);
    title(&mut s, &id, "My site");
    assert_eq!(front_row(&s), new);
    assert_eq!(s.view().window_title, "New tab");
    // The site moves by itself, then a click with no step: still a new tab.
    land(&mut s, &id, "http://127.0.0.1:1/home/en");
    s.touch_front();
    land(&mut s, &id, "http://127.0.0.1:1/home/en#top");
    assert_eq!(front_row(&s), new);
    // A link on it.
    land(&mut s, &id, "http://127.0.0.1:1/news");
    title(&mut s, &id, "News");
    assert_eq!(front_row(&s), ("News".into(), 0));
    assert_eq!(s.view().window_title, "News");
    // An address typed in a fresh one, even the same.
    s.on_key(&ctrl(vk::T), false);
    let id = s.active().unwrap().to_string();
    assert_eq!(front_row(&s), new);
    assert!(s.submit_address(HOME));
    land(&mut s, &id, HOME);
    title(&mut s, &id, "My site");
    assert_eq!(front_row(&s), ("My site".into(), 0));
}

#[test]
fn the_chosen_icon_is_on_every_new_tab_and_the_sites_own_is_the_sites() {
    let (mut s, _fake, _seen, _id) = open_new();
    let mut start = s.start_page().clone();
    start.icon = StartIcon::Coffee;
    s.set_start_page(start.clone());
    assert_eq!(front_row(&s).1, StartIcon::Coffee.number());
    start.icon = StartIcon::Site;
    s.set_start_page(start.clone());
    assert_eq!(front_row(&s), ("New tab".into(), 0));
    // The default page's too.
    start.custom = false;
    start.icon = StartIcon::Spark;
    s.set_start_page(start);
    s.new_blank_tab();
    assert_eq!(front_row(&s), ("New tab".into(), StartIcon::Spark.number()));
}

/// "Site's own" follows the page each new tab opened, not the choice made since.
#[test]
fn a_new_tab_open_already_keeps_its_icon_when_the_new_tab_page_changes() {
    let (mut s, _fake, seen) = shell();
    s.open(START_PAGE, rect(800));
    drain(&mut s, &seen);
    let icon = |s: &Shell, id: &str| {
        s.view()
            .rows
            .iter()
            .find(|r| r.id == id)
            .unwrap()
            .start_icon
    };
    assert_eq!(icon(&s, "t1"), StartIcon::Home.number());
    s.set_start_page(StartPage {
        custom: true,
        address: HOME.into(),
        ..StartPage::default()
    });
    assert_eq!(icon(&s, "t1"), StartIcon::Home.number());
    s.on_key(&ctrl(vk::T), false);
    let id = s.active().unwrap().to_string();
    assert!(s.is_untouched(&id));
    assert_eq!(icon(&s, &id), 0);
    s.set_start_page(StartPage::default());
    assert_eq!(icon(&s, &id), 0);
    assert_eq!(icon(&s, "t1"), StartIcon::Home.number());
}

/// The icon kept for the site stands in on a new tab at the address only.
#[test]
fn the_sites_kept_icon_is_for_new_tabs_at_the_address_until_they_go_somewhere() {
    let (mut s, _fake, _seen, id) = open_new();
    assert!(s.takes_kept_icon(&id) && !s.takes_kept_icon("t1"));
    let mut start = s.start_page().clone();
    start.icon = StartIcon::Coffee;
    s.set_start_page(start.clone());
    assert!(!s.takes_kept_icon(&id), "the browser's own icon is chosen");
    start.icon = StartIcon::Site;
    s.set_start_page(start);
    land(&mut s, &id, HOME);
    s.touch_front();
    assert!(s.takes_kept_icon(&id));
    land(&mut s, &id, "http://127.0.0.1:1/news");
    assert!(!s.takes_kept_icon(&id));
    // A blank tab has the house.
    s.set_start_page(StartPage::default());
    s.new_blank_tab();
    assert!(!s.takes_kept_icon(s.active().unwrap()));
}

/// The browser's own new tab page, as it really is: with a title, and taken from the one made ahead.
#[test]
fn the_default_page_has_the_chosen_icon_until_the_tab_goes_somewhere() {
    let (mut s, fake, seen) = web_ntp_shell();
    let id = on_ntp_page(&mut s, &seen, &fake);
    title(&mut s, &id, "New tab");
    assert_eq!(front_row(&s), ("New tab".into(), StartIcon::Home.number()));
    assert!(s.submit_address("http://127.0.0.1:1/news"));
    land(&mut s, &id, "http://127.0.0.1:1/news");
    title(&mut s, &id, "News");
    assert_eq!(front_row(&s), ("News".into(), 0));
    // One made ahead.
    let (mut s, _fake, seen) = web_ntp_shell();
    s.tick(Instant::now() + Duration::from_millis(1_100));
    s.tick(Instant::now() + Duration::from_secs(20));
    drain(&mut s, &seen);
    let spare = s.spare().expect("a spare").0.to_string();
    title(&mut s, &spare, "New tab");
    s.on_key(&ctrl(vk::T), false);
    assert_eq!(s.active(), Some(spare.as_str()));
    assert_eq!(front_row(&s), ("New tab".into(), StartIcon::Home.number()));
}

/// Closed while it is in its place but has not said it painted there: the page under it was the only thing on the
/// screen, so it must not go below the window to wait (issue 134).
#[test]
fn a_new_tab_closed_as_it_comes_in_leaves_the_page_under_it_where_it_is() {
    let (mut s, fake, seen, id) = open_new();
    let place = fake.probe("t1").unwrap().bounds;
    drain_events(&mut s, &seen);
    s.on_event(loaded_in(&id, HOME));
    s.tick(Instant::now() + Duration::from_millis(hold::PAINT_MS + 10));
    assert!(!s.is_held(&id), "in its place");
    assert!(visible(&fake, "t1") && visible(&fake, &id));
    s.close_tab(&id);
    assert_eq!(s.active(), Some("t1"));
    assert!(visible(&fake, "t1"));
    assert_eq!(fake.probe("t1").unwrap().bounds, place);
    assert!(!visible(&fake, &id), "nothing to wait for");
}
