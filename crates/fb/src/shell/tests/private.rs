//! Tests of `shell/private.rs`: what a private window keeps to itself.

use super::*;
use fb_store::Write;
use fb_web::PermissionKind::Camera;

const A: &str = "http://127.0.0.1:1/a";
const SECRET: &str = "http://127.0.0.1:1/secret";

/// The first window with one page (t1), and a private one in front with a blank tab (p2) sent to `SECRET`.
fn with_private(folder: Option<PathBuf>) -> (Shell, FakeWeb, Seen, WinId) {
    let (mut s, fake, seen) = shell_with(folder);
    s.set_window_handle(11);
    s.open(A, rect(800));
    drain(&mut s, &seen);
    s.on_event(loaded(A));
    s.on_store(PERMISSIONS_TOKEN, fb_store::Answer::Permissions(Vec::new()));
    s.take_store_ops();
    let private = s.new_window(true).expect("a private window");
    assert!(s.select(private));
    s.set_window_handle(22);
    s.place(rect(800));
    s.set_front(private);
    s.open_private_tab();
    drain(&mut s, &seen);
    assert_eq!(s.tabs().ids(), ["p2"]);
    s.go_to("p2", SECRET);
    drain(&mut s, &seen);
    s.on_event(WebEvent::Title {
        tab: "p2".into(),
        title: "Secret".into(),
    });
    s.on_event(loaded_in("p2", SECRET));
    (s, fake, seen, private)
}

fn writes(s: &mut Shell) -> Vec<Write> {
    (s.take_store_ops().into_iter())
        .filter_map(|o| match o {
            StoreOp::Write(w) => Some(w),
            StoreOp::Read { .. } => None,
        })
        .collect()
}

#[test]
fn the_key_asks_for_a_private_window() {
    let (mut s, _, _) = shell();
    s.open(A, rect(800));
    let key = Key::new(vk::N, true, true, false);
    assert_eq!(s.on_key(&key, false), [UiAct::NewPrivateWindow]);
}

#[test]
fn its_view_is_private_and_the_window_says_so() {
    let (mut s, fake, seen, _) = with_private(None);
    let private = |tab: &str| fake.probe(tab).is_some_and(|p| p.in_private);
    assert!(private("p2") && !private("t1"));
    let v = s.view();
    assert!(v.private);
    assert_eq!(v.window_title, "Secret - Private");
    assert!(s.select(MAIN_WINDOW));
    assert!(!s.view().private);
    // An engine with no private profile: an error, never a normal view.
    fake.state.borrow_mut().fail_private = true;
    let w = s.new_window(true).expect("a window");
    assert!(s.select(w));
    s.place(rect(800));
    s.open_private_tab();
    drain(&mut s, &seen);
    let id = s.active().expect("a tab").to_string();
    assert!(fake.probe(&id).is_none());
    assert!(s.page_of(&id).is_some_and(|p| p.failed.is_some()));
}

#[test]
fn nothing_of_it_reaches_the_records_or_the_session() {
    let (mut s, _, _, private) = with_private(None);
    s.flush_records();
    assert_eq!(writes(&mut s), []);
    // The same page in the normal window is a visit: the check above can fail.
    assert!(s.select(MAIN_WINDOW));
    s.on_event(loaded_in("t1", SECRET));
    assert!(matches!(writes(&mut s).first(), Some(Write::Visit { .. })));
    let urls = |s: &Shell| -> Vec<String> {
        let now = s.session();
        assert!(now.others.is_empty());
        now.tabs.iter().map(|t| t.url.clone()).collect()
    };
    assert_eq!(urls(&s), [A]);
    // Its window closes: no tab of it can be opened again, there or here.
    assert!(s.select(private));
    s.close_tab("p2");
    assert!(s.reopen_closed().is_empty());
    assert!(s.close_window(private));
    assert!(s.session().closed.is_empty());
    assert!(s.reopen_closed().is_empty());
    assert_eq!(urls(&s), [A]);
}

#[test]
fn the_last_normal_window_closed_beside_it_comes_back() {
    let (mut s, _, _, _) = with_private(None);
    let before = s.session();
    assert!(s.close_window(MAIN_WINDOW));
    assert_eq!(s.normal_window(), None);
    let now = s.session();
    assert_eq!(now.tabs, before.tabs, "a quit now keeps its tabs");
    assert!(now.closed.is_empty(), "not twice");
    // An address from another program: a normal window gets them.
    let next = s.new_window(false).expect("a window");
    let held = s.take_held(next).expect("the held window");
    assert!(s.take_held(next).is_none(), "one window takes them");
    assert!(s.select(next));
    s.place(rect(800));
    s.restore_window(&held, rect(800));
    assert_eq!(s.tabs().ids().len(), 1);
    assert_eq!(s.normal_window(), Some(next));
    assert_eq!(s.session().tabs[0].url, A);
    assert!(s.session().others.is_empty());
}

#[test]
fn a_tab_stays_on_its_side() {
    let (mut s, _, _, private) = with_private(None);
    assert!(!s.move_tab("p2", MAIN_WINDOW));
    assert!(!s.move_tab("t1", private));
    let other = s.new_window(true).expect("a window");
    assert!(s.move_tab("p2", other));
    // Carried over a normal window: no preview there, and a release changes nothing.
    assert!(s.select(MAIN_WINDOW));
    s.drag_press(0, 60.0, 50.0);
    s.drag_frame(100.0, 200.0, (1100.0, 800.0));
    s.drag_to(-10.0, 300.0);
    let over = DestFrame {
        at: (100.0, 60.0),
        side_right: 200.0,
        size: (1100.0, 800.0),
        list_top: 50.0,
    };
    s.drag_across(Some((other, over)));
    assert_eq!(s.drag_across_window(), None);
    let acts = s.drag_release();
    let moves = |a: &UiAct| matches!(a, UiAct::TearOff { .. } | UiAct::MoveAcross { .. });
    assert!(!acts.iter().any(moves), "{acts:?}");
    assert_eq!(s.window_of("t1"), Some(MAIN_WINDOW));
}

#[test]
fn a_permission_given_there_is_for_once() {
    let (mut s, fake, _, _) = with_private(None);
    ask(&mut s, "p2", 1, Camera);
    let _ = s.view();
    s.permission_choose(1);
    assert_eq!(answered(&fake), [(1, true)]);
    assert_eq!(writes(&mut s), []);
    ask(&mut s, "p2", 2, Camera);
    assert_eq!(answered(&fake), [(1, true)], "asked again");
    let _ = s.view();
    // Block holds for the tab, and is not saved.
    s.permission_choose(2);
    ask(&mut s, "p2", 3, Camera);
    assert_eq!(answered(&fake), [(1, true), (2, false), (3, false)]);
    assert_eq!(writes(&mut s), []);
    // Neither answers for the normal window.
    assert!(s.select(MAIN_WINDOW));
    ask(&mut s, "t1", 4, Camera);
    assert_eq!(answered(&fake).len(), 3);
}

#[test]
fn a_zoom_there_is_not_saved() {
    let (mut s, fake, _, _) = with_private(None);
    s.on_key(&ctrl(vk::OEM_PLUS), false);
    assert_eq!(fake.probe("p2").map(|p| p.zoom_milli), Some(1100));
    assert_eq!(fake.probe("t1").map(|p| p.zoom_milli), Some(1000));
    assert_eq!(s.view().zoom, Some(110));
    assert!(s.take_zoom_save().is_none());
}

#[test]
fn a_download_there_keeps_its_file_and_no_row() {
    let dir = tempfile::tempdir().unwrap();
    let (mut s, fake, _, private) = with_private(Some(dir.path().to_path_buf()));
    let begin = |s: &mut Shell, tab: &str, id: u64| {
        s.on_event(WebEvent::Download {
            tab: tab.into(),
            id,
            file: format!("{id}.bin"),
            host: "h".into(),
            url: "http://127.0.0.1:1/x".into(),
        });
    };
    begin(&mut s, "p2", 7);
    assert_eq!(s.downloads().items_for(true).count(), 1);
    assert_eq!(s.downloads().items_for(false).count(), 0);
    assert_eq!(s.view().downloads_mark.active, 1);
    assert!(s.select(MAIN_WINDOW));
    assert_eq!(s.view().downloads_mark.active, 0);
    assert_eq!(writes(&mut s), []);
    begin(&mut s, "t1", 8);
    assert!(matches!(writes(&mut s)[..], [Write::PutDownload(_)]));
    // The last private window closes: its download ends and leaves the list.
    assert!(s.close_window(private));
    assert!(
        (fake.calls().iter())
            .any(|c| matches!(c, Call::DownloadControl(7, DownloadControl::Cancel)))
    );
    assert_eq!(s.downloads().items().len(), 1);
    assert_eq!(writes(&mut s), []);
}

#[test]
fn it_never_sleeps_and_ai_tools_get_nothing_of_its_page() {
    let (mut s, fake, _, _) = with_private(None);
    s.new_blank_tab();
    assert!(!s.can_sleep_now("p2"));
    let before = fake.calls().len();
    s.helper_script("p2", HELPER_IDS, "1");
    s.helper_still("p2", HELPER_IDS + 1);
    s.helper_cdp("p2", HELPER_IDS + 2, "Page.enable", "{}");
    assert_eq!(fake.calls().len(), before, "the engine is not asked");
    let done = s.take_helper();
    assert!(matches!(
        done[..],
        [
            HelperDone::Script(_, Err(_)),
            HelperDone::Still(_, None),
            HelperDone::Cdp(_, Err(_)),
        ]
    ));
}

#[test]
fn a_new_tab_there_is_blank() {
    let (s, _, _) = shell();
    let mut s = s.with_start_page(crate::start_page::StartPage {
        custom: true,
        address: "https://start.example/".into(),
        ..crate::start_page::StartPage::default()
    });
    s.open(A, rect(800));
    let w = s.new_window(true).expect("a window");
    assert!(s.select(w));
    s.place(rect(800));
    s.open_private_tab();
    let id = s.active().expect("a tab").to_string();
    assert_eq!(s.page_of(&id).map(|p| p.url.as_str()), Some(START_PAGE));
}
