//! Tests of `shell/spare.rs`.

use super::*;
use crate::shell::ntp::NTP_LOAD_MS;
use crate::shell::spare::{SPARE_DELAY_MS, SPARE_MAX_MS, WARM_MS};
use crate::start_page::StartPage;
use fb_store::Write;

/// Long past the delay, also with a front page that never says it loaded.
fn quiet() -> Instant {
    Instant::now() + Duration::from_secs(30)
}

/// The window's spare, made: its id.
fn made(s: &mut Shell, seen: &Seen) -> String {
    s.tick(Instant::now() + Duration::from_millis(SPARE_DELAY_MS + 100));
    s.tick(quiet());
    drain(s, seen);
    s.spare().expect("a spare").0.to_string()
}

/// The spare's page loads and says it is ready.
fn answers(s: &mut Shell, seen: &Seen, tab: &str) {
    s.on_event(WebEvent::Url {
        tab: tab.to_string(),
        url: crate::ntp_page::URL.to_string(),
    });
    s.on_event(WebEvent::Bridge {
        tab: tab.to_string(),
        context: 7,
        payload: "{}".to_string(),
    });
    s.on_event(WebEvent::Loaded {
        tab: tab.to_string(),
        url: crate::ntp_page::URL.to_string(),
        ok: true,
        status: "0".to_string(),
        nav: 1,
    });
    s.ntp_ready(tab);
    drain(s, seen);
    s.take_ntp_inbox();
    // It paints below the window, then stands still, hidden.
    s.tick(Instant::now());
    s.tick(Instant::now() + Duration::from_millis(WARM_MS + 100));
}

fn opens(fake: &FakeWeb) -> usize {
    fake.calls()
        .iter()
        .filter(|c| matches!(c, Call::Open { url, .. } if url == crate::ntp_page::URL))
        .count()
}

#[test]
fn a_spare_is_made_hidden_and_muted_and_is_no_tab() {
    let (mut s, fake, seen) = web_ntp_shell();
    let before = order(&s);
    let spare = made(&mut s, &seen);
    assert_eq!(order(&s), before);
    assert!(!before.contains(&spare));
    assert_eq!(s.window_of(&spare), Some(MAIN_WINDOW));
    let view = fake.view(&Slot::page(&spare)).expect("a view");
    assert!(!view.visible && view.muted && view.background);
    assert_eq!(view.url, crate::ntp_page::URL);
    // Not in the session, and not in the history.
    assert_eq!(s.session().tabs.len(), 1);
    s.take_store_ops();
    answers(&mut s, &seen, &spare);
    assert!(s.take_store_ops().is_empty(), "no visit of a spare");
    assert_eq!(s.spare(), Some((spare.as_str(), true)));
    let view = fake.view(&Slot::page(&spare)).unwrap();
    assert!(!view.visible && view.bounds == rect(800));
    // The app's pushes (theme, tiles, layout, widgets) reach it too: it is never stale when it shows.
    assert_eq!(s.ntp_tabs(), std::slice::from_ref(&spare));
    // One per window, however long the window waits.
    for _ in 0..5 {
        s.tick(quiet());
    }
    assert_eq!(opens(&fake), 1);
}

#[test]
fn a_new_tab_takes_the_spare_and_shows_it_once_it_has_painted() {
    let (mut s, fake, seen) = web_ntp_shell();
    let spare = made(&mut s, &seen);
    answers(&mut s, &seen, &spare);
    let acts = s.new_blank_tab();
    assert_eq!(acts, [UiAct::FocusAddress]);
    assert_eq!(s.active(), Some(spare.as_str()));
    assert_eq!(opens(&fake), 1, "no new view");
    let view = fake.view(&Slot::page(&spare)).unwrap();
    assert!(view.visible && !view.muted && !view.background);
    assert!(view.bounds.y > 1_000, "it paints below the window first");
    assert!(visible(&fake, "t1"), "the old page stays up meanwhile");
    assert!(s.spare().is_none());
    // The page says it has painted: it takes its place.
    s.ntp_ready(&spare);
    assert_eq!(fake.view(&Slot::page(&spare)).unwrap().bounds, rect(800));
    // And another is made once things are quiet, not at once.
    s.tick(Instant::now());
    assert!(s.spare().is_none());
    s.tick(quiet());
    s.tick(quiet());
    drain(&mut s, &seen);
    let next = s.spare().expect("a new spare").0.to_string();
    assert_ne!(next, spare);
    assert_eq!(opens(&fake), 2);
}

#[test]
fn a_taken_spare_that_says_nothing_more_keeps_its_page() {
    use crate::shell::ntp::NTP_READY_MS;
    for from_settings in [false, true] {
        let (mut s, fake, seen) = web_ntp_shell();
        let spare = made(&mut s, &seen);
        answers(&mut s, &seen, &spare);
        if from_settings {
            // No page is up to hold on the screen.
            s.toggle_settings();
        }
        s.new_blank_tab();
        assert_eq!(s.active(), Some(spare.as_str()));
        s.tick(Instant::now() + Duration::from_secs(1));
        s.tick(Instant::now() + Duration::from_millis(NTP_READY_MS + 1_000));
        assert!(!s.view().newtab, "settings: {from_settings}");
        assert!(!s.ntp_waiting(&spare));
        if !from_settings {
            assert_eq!(fake.view(&Slot::page(&spare)).unwrap().bounds, rect(800));
        }
    }
}

#[test]
fn quick_new_tabs_do_not_make_spares_between_them() {
    let (mut s, fake, seen) = web_ntp_shell();
    made(&mut s, &seen);
    for _ in 0..4 {
        s.new_blank_tab();
        drain(&mut s, &seen);
        s.tick(Instant::now());
    }
    // The spare's own, and one each for the three tabs after it.
    assert_eq!(opens(&fake), 4);
    assert!(s.spare().is_none());
}

/// The person's own new tab address, and how the engine is told it.
const OWN: &str = "https://example.com/";

fn own_page() -> StartPage {
    StartPage {
        custom: true,
        address: "example.com".into(),
        ..StartPage::default()
    }
}

/// How often a view was opened at the person's address or sent there.
fn visits_of_own(fake: &FakeWeb) -> usize {
    fake.calls()
        .iter()
        .filter(|c| matches!(c, Call::Open { url, .. } | Call::Navigate(_, url) if url == OWN))
        .count()
}

/// A shell with the person's address and the blank view made ahead in the front window, its first page up.
fn warm_shell() -> (Shell, FakeWeb, Seen) {
    let (s, fake, seen) = shell();
    let mut s = s.with_start_page(own_page());
    s.serve_ntp(Path::new("C:/profile/ntp"));
    s.open("http://127.0.0.1:1/a", rect(800));
    drain(&mut s, &seen);
    (s, fake, seen)
}

/// The blank view, made and ready: its id.
fn made_blank(s: &mut Shell, seen: &Seen) -> String {
    let id = made(s, seen);
    s.tick(quiet());
    assert_eq!(s.spare(), Some((id.as_str(), true)));
    id
}

#[test]
fn a_blank_view_made_ahead_visits_nothing_until_its_tab_opens() {
    let (mut s, fake, seen) = warm_shell();
    let before = order(&s);
    let blank = made_blank(&mut s, &seen);
    assert_eq!(order(&s), before);
    let view = fake.view(&Slot::page(&blank)).expect("a view");
    assert_eq!(view.url, "", "sent nowhere");
    assert!(!view.visible && view.muted && view.background);
    assert_eq!(visits_of_own(&fake), 0);
    assert_eq!(opens(&fake), 0);
    s.take_store_ops();

    assert_eq!(s.new_blank_tab(), [UiAct::FocusAddress]);
    assert_eq!(s.active(), Some(blank.as_str()));
    assert!(s.spare().is_none());
    assert_eq!(visits_of_own(&fake), 1);
    assert!(
        fake.calls()
            .contains(&Call::Navigate(blank.clone(), OWN.into()))
    );
    assert!(s.is_untouched(&blank) && s.page().loading);
    assert_eq!(s.page().url, OWN);
    assert_eq!(s.view().address, "");
    let view = fake.view(&Slot::page(&blank)).unwrap();
    assert!(view.visible && !view.muted && !view.background);
    assert!(view.bounds.y > 1_000, "it paints below the window first");
    assert!(visible(&fake, "t1"), "the old page stays up meanwhile");

    // Its own page's load is no visit, also once the person clicked in it.
    s.touch_front();
    s.on_event(WebEvent::Url {
        tab: blank.clone(),
        url: OWN.into(),
    });
    s.on_event(loaded_in(&blank, OWN));
    let visit = |op: &StoreOp| matches!(op, StoreOp::Write(Write::Visit { .. }));
    assert!(!s.take_store_ops().iter().any(visit));
}

#[test]
fn a_blank_view_is_kept_when_a_widget_saves_or_time_goes() {
    let (mut s, _fake, seen) = warm_shell();
    let blank = made_blank(&mut s, &seen);
    s.spares_stale(Some("t1"), Instant::now());
    s.tick(quiet());
    s.tick(quiet() + Duration::from_millis(SPARE_MAX_MS));
    assert_eq!(s.spare(), Some((blank.as_str(), true)));
}

#[test]
fn a_change_of_the_new_tab_page_does_not_give_the_wrong_view() {
    // Ctrl+T before the next look at the spare: each kind is refused for the other page.
    let (mut s, fake, seen) = warm_shell();
    let blank = made_blank(&mut s, &seen);
    s.set_start_page(StartPage::default());
    s.new_blank_tab();
    assert_ne!(s.active(), Some(blank.as_str()));
    s.tick(Instant::now());
    assert!(s.spare().is_none());
    assert!(fake.view(&Slot::page(&blank)).is_none());

    let (mut s, fake, seen) = web_ntp_shell();
    let ours = made(&mut s, &seen);
    answers(&mut s, &seen, &ours);
    s.set_start_page(own_page());
    s.new_blank_tab();
    assert_ne!(s.active(), Some(ours.as_str()));
    assert_eq!(visits_of_own(&fake), 1);
    s.tick(Instant::now());
    assert!(fake.view(&Slot::page(&ours)).is_none());
}

#[test]
fn a_blank_view_that_is_not_ready_is_not_used() {
    let (mut s, fake, seen) = warm_shell();
    s.tick(Instant::now() + Duration::from_millis(SPARE_DELAY_MS + 100));
    s.tick(quiet());
    let blank = s.spare().expect("a spare").0.to_string();
    // The engine has not answered yet.
    s.new_blank_tab();
    assert_ne!(s.active(), Some(blank.as_str()));
    assert_eq!(visits_of_own(&fake), 1);
    // It is there for the next one.
    drain(&mut s, &seen);
    s.tick(Instant::now());
    s.new_blank_tab();
    assert_eq!(s.active(), Some(blank.as_str()));
}

#[test]
fn only_the_window_in_front_has_a_blank_view() {
    let (mut s, fake, seen) = warm_shell();
    let two = s.new_window(false).expect("a second window");
    let blank = made_blank(&mut s, &seen);
    s.set_front(two);
    s.tick(quiet());
    assert!(s.spare().is_none());
    assert!(fake.view(&Slot::page(&blank)).is_none());
}

#[test]
fn no_blank_view_takes_the_place_of_the_page_that_waits_for_the_extensions() {
    let (s, fake, seen) = installed_shell(true);
    let mut s = s.with_start_page(own_page());
    let saved = Session {
        tabs: vec![SavedTab {
            url: AppPage::Settings.saved_url().into(),
            ..SavedTab::default()
        }],
        ..Session::default()
    };
    s.restore(&saved, None, rect(800));
    s.tick(Instant::now() + Duration::from_millis(SPARE_DELAY_MS + 100));
    s.tick(quiet());
    assert!(s.spare().is_none());
    // The first new tab waits on the blank page, as any first tab, and goes to the address once they are in step.
    s.new_blank_tab();
    assert_eq!(visits_of_own(&fake), 0);
    drain(&mut s, &seen);
    let calls = fake.calls();
    let at = |f: &dyn Fn(&Call) -> bool| calls.iter().position(f);
    let add = at(&|c| matches!(c, Call::AddExtension(_))).expect("the extension is added");
    let nav = at(&|c| matches!(c, Call::Navigate(_, u) if u == OWN)).expect("then the address");
    assert!(add < nav);
    // From then on there is one ahead.
    let tab = s.active().unwrap().to_string();
    s.on_event(loaded_in(&tab, OWN));
    made_blank(&mut s, &seen);
}

/// With a test's switch there is no view ahead at all.
#[test]
fn no_view_is_made_ahead_when_a_test_says_so() {
    let (mut s, fake, seen) = web_ntp_shell();
    s = s.with_blank_ahead(false);
    let spare = made(&mut s, &seen);
    s.set_start_page(own_page());
    s.tick(quiet());
    assert!(s.spare().is_none());
    assert!(fake.view(&Slot::page(&spare)).is_none());
    s.tick(quiet());
    s.tick(quiet());
    assert!(s.spare().is_none());
    assert_eq!(visits_of_own(&fake), 0);
    s.new_blank_tab();
    assert_eq!(s.page().url, OWN);
    assert_eq!(visits_of_own(&fake), 1);
}

#[test]
fn a_spare_that_fails_is_dropped_and_not_made_again_at_once() {
    for gone in [true, false] {
        let (mut s, fake, seen) = web_ntp_shell();
        let spare = made(&mut s, &seen);
        if gone {
            s.on_event(WebEvent::Gone {
                tab: spare.clone(),
                why: "x".into(),
            });
            s.tick(quiet());
        } else {
            // It never loads.
            s.tick(Instant::now() + Duration::from_millis(NTP_LOAD_MS + 100));
        }
        assert!(s.spare().is_none(), "gone: {gone}");
        assert!(fake.view(&Slot::page(&spare)).is_none());
        for _ in 0..5 {
            s.tick(quiet());
        }
        assert_eq!(opens(&fake), 1, "no refill loop");
        // It says nothing against the page: a new tab still gets it.
        s.new_blank_tab();
        assert_eq!(opens(&fake), 2);
    }
}

#[test]
fn an_old_spare_is_replaced() {
    let (mut s, fake, seen) = web_ntp_shell();
    let spare = made(&mut s, &seen);
    answers(&mut s, &seen, &spare);
    let later = Instant::now() + Duration::from_millis(SPARE_MAX_MS) + Duration::from_secs(60);
    s.tick(later);
    assert!(s.spare().is_none());
    // The front page of the fake engine never says it loaded: the spare does not wait for it for good.
    s.tick(later + Duration::from_secs(30));
    assert_ne!(s.spare().expect("a fresh one").0, spare);
    assert_eq!(opens(&fake), 2);
}

#[test]
fn what_a_spare_asks_for_is_refused() {
    let (mut s, fake, seen) = web_ntp_shell();
    let spare = made(&mut s, &seen);
    let tabs = order(&s);
    s.on_event(WebEvent::NewTab {
        tab: spare.clone(),
        url: "https://example.com/".into(),
        behind: false,
        link: false,
        ask: None,
    });
    s.on_event(WebEvent::Permission {
        tab: spare.clone(),
        id: 4,
        kind: fb_web::backend::PermissionKind::Camera,
        origin: crate::ntp_page::ORIGIN.into(),
    });
    assert_eq!(order(&s), tabs);
    assert!(fake.calls().contains(&Call::Permission(4, false)));
}

#[test]
fn a_spare_drawn_before_a_widget_saved_is_made_again() {
    use crate::shell::spare::STALE_MS;
    let (mut s, fake, seen) = web_ntp_shell();
    let spare = made(&mut s, &seen);
    answers(&mut s, &seen, &spare);
    // Its own page's saves as it loads change nothing, or it would be made over and over.
    s.spares_stale(Some(&spare), Instant::now());
    assert!(s.spare().is_some());
    s.spares_stale(Some("t1"), Instant::now());
    assert!(s.spare().is_none());
    assert!(fake.view(&Slot::page(&spare)).is_none());
    // Not while the person still types: a quiet moment first.
    s.tick(Instant::now() + Duration::from_millis(STALE_MS - 500));
    assert!(s.spare().is_none());
    // (One tick: a second, later than a load may take, would give the new one up.)
    s.tick(quiet());
    drain(&mut s, &seen);
    assert_ne!(s.spare().expect("a fresh one").0, spare);
}

#[test]
fn a_widget_that_saves_on_a_timer_does_not_keep_making_views() {
    let (mut s, fake, seen) = web_ntp_shell();
    let spare = made(&mut s, &seen);
    answers(&mut s, &seen, &spare);
    // The front page has loaded, so nothing else holds a spare back.
    answers(&mut s, &seen, "t1");
    let mut now = Instant::now();
    // Ten minutes of a save every 4 s.
    for _ in 0..150 {
        now += Duration::from_secs(4);
        s.spares_stale(Some("t1"), now);
        s.tick(now + Duration::from_millis(3_500));
        drain(&mut s, &seen);
        if let Some(id) = s.spare().map(|(id, _)| id.to_string()) {
            s.ntp_ready(&id);
        }
    }
    assert!(opens(&fake) <= 3, "{} views", opens(&fake));
}

#[test]
fn after_a_calm_time_a_save_with_no_spare_waits_the_short_time_again() {
    use crate::shell::spare::STALE_MS;
    let (mut s, _fake, seen) = web_ntp_shell();
    made(&mut s, &seen);
    // The front page has loaded, so nothing else holds a spare back.
    answers(&mut s, &seen, "t1");
    let mut now = Instant::now();
    // Each spare goes out of date soon after the one before: the wait grows.
    for _ in 0..5 {
        s.spares_stale(Some("t1"), now);
        assert!(s.spare().is_none());
        now += Duration::from_secs(6 * 60);
        s.tick(now);
        drain(&mut s, &seen);
        let id = s.spare().expect("a fresh one").0.to_string();
        s.ntp_ready(&id);
    }
    // A save while there is no spare.
    s.drop_spare();
    let short = Duration::from_millis(STALE_MS + 100);
    // Soon after: the long wait still counts.
    now += Duration::from_secs(60);
    s.spares_stale(Some("t1"), now);
    s.tick(now + short);
    assert!(s.spare().is_none(), "the wait stays long");
    // Long after: the short one again.
    now += Duration::from_secs(16 * 60);
    s.spares_stale(Some("t1"), now);
    s.tick(now + short);
    assert!(s.spare().is_some(), "the short wait again");
}

#[test]
fn a_spare_goes_nowhere_by_itself() {
    let (mut s, fake, seen) = web_ntp_shell();
    let spare = made(&mut s, &seen);
    answers(&mut s, &seen, &spare);
    assert!(s.ntp_open_url(&spare, "https://example.com/").is_empty());
    assert!(s.ntp_open_text(&spare, "example.com").is_empty());
    assert_eq!(
        fake.view(&Slot::page(&spare)).unwrap().url,
        crate::ntp_page::URL
    );
}

#[test]
fn a_spare_in_a_window_behind_goes_with_its_window() {
    let (mut s, fake, seen) = web_ntp_shell();
    let spare = made(&mut s, &seen);
    let two = s.new_window(false).expect("a second window");
    assert!(s.move_tab("t1", two));
    assert_eq!(s.selected(), two);
    assert!(s.close_window(MAIN_WINDOW));
    assert!(fake.view(&Slot::page(&spare)).is_none());
}

#[test]
fn closing_a_window_closes_its_spare() {
    let (mut s, fake, seen) = web_ntp_shell();
    let two = s.new_window(false).expect("a second window");
    assert!(s.move_tab("t1", two));
    s.set_front(two);
    assert!(s.select(two));
    s.place(rect(600));
    let spare = made(&mut s, &seen);
    assert_eq!(s.window_of(&spare), Some(two));
    assert!(s.close_window(two));
    assert!(fake.view(&Slot::page(&spare)).is_none());
}
