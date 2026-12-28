//! Tests of `shell/private.rs`: what a private window keeps to itself.

use super::*;
use crate::downloads::Shown;
use fb_store::Write;
use fb_web::DownloadState;
use fb_web::PermissionKind::Camera;

const A: &str = "http://127.0.0.1:1/a";
const SECRET: &str = "http://127.0.0.1:1/secret";

/// The first window with one page (t1), and a private one in front with a blank tab (p2) sent to `SECRET`.
pub(super) fn with_private(folder: Option<PathBuf>) -> (Shell, FakeWeb, Seen, WinId) {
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
    assert_eq!(s.held_place(), None);
    let place = fb_tabs::restore::WindowPlace {
        width: 900,
        height: 700,
        x: Some(40),
        y: Some(30),
        maximised: true,
        scale_pct: 150,
    };
    s.set_window_place(MAIN_WINDOW, place);
    let before = s.session();
    assert!(s.close_window(MAIN_WINDOW));
    assert_eq!(s.normal_window(), None);
    assert_eq!(s.held_place(), Some(place), "it comes back where it was");
    let now = s.session();
    assert_eq!(now.tabs, before.tabs, "a quit now keeps its tabs");
    assert!(now.closed.is_empty(), "not twice");
    // An address from another program: a normal window gets them.
    let next = s.new_window(false).expect("a window");
    let held = s.take_held(next).expect("the held window");
    assert!(s.take_held(next).is_none(), "one window takes them");
    assert_eq!(s.held_place(), None);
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
    assert!(
        s.drag_shown().is_some_and(|d| d.refused),
        "the chip says so"
    );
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
    assert_eq!(s.downloads().items_for(Shown::Private).count(), 1);
    assert_eq!(s.downloads().items_for(Shown::Normal).count(), 0);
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

fn download(s: &mut Shell, tab: &str, id: u64) {
    s.on_event(WebEvent::Download {
        tab: tab.into(),
        id,
        file: format!("{id}.bin"),
        host: "h".into(),
        url: "http://127.0.0.1:1/x".into(),
    });
}

fn ended(s: &mut Shell, id: u64, state: DownloadState) {
    s.on_event(WebEvent::DownloadProgress {
        id,
        received: 5,
        total: Some(5),
        state,
    });
}

/// The view of a closed popup lives on for its download, and may start another while any window is selected.
#[test]
fn a_download_is_of_its_tabs_kind_whatever_window_is_in_front() {
    let dir = tempfile::tempdir().unwrap();
    let (mut s, fake, _, private) = with_private(Some(dir.path().to_path_buf()));
    assert!(s.select(MAIN_WINDOW));
    s.set_front(MAIN_WINDOW);
    let toasts = s.toasts();
    download(&mut s, "p77", 7);
    assert_eq!(writes(&mut s), []);
    assert_eq!(s.downloads().items_for(Shown::Normal).count(), 0);
    ended(&mut s, 7, DownloadState::Done);
    assert_eq!(writes(&mut s), []);
    assert_eq!(s.toasts(), toasts, "not said in the normal window");
    assert!(s.select(private));
    assert_eq!(s.toasts(), 2);
    // The other way round: a normal tab's file is kept, though the private window is selected.
    s.set_front(private);
    download(&mut s, "t78", 8);
    assert!(matches!(writes(&mut s)[..], [Write::PutDownload(_)]));
    assert_eq!(s.downloads().items_for(Shown::Private).count(), 1);
    // With no private window left there is none.
    assert!(s.close_window(private));
    download(&mut s, "p77", 9);
    let refused = Call::Download(9, None);
    assert!(fake.calls().contains(&refused), "{:?}", fake.calls().last());
}

/// The page of a closed popup whose download goes on asked for a window: it came in the window in front, with that
/// one's cookies and history.
#[test]
fn a_page_with_no_tab_opens_nothing_in_any_window() {
    let dir = tempfile::tempdir().unwrap();
    for from_private in [true, false] {
        for same_kind in [true, false] {
            for behind in [true, false] {
                let (mut s, fake, seen, private) = with_private(Some(dir.path().to_path_buf()));
                let (win, page) = if from_private {
                    (private, "p2")
                } else {
                    (MAIN_WINDOW, "t1")
                };
                assert!(s.select(win));
                s.on_event(WebEvent::Glance {
                    tab: page.into(),
                    url: SECRET.into(),
                    asked: true,
                });
                drain(&mut s, &seen);
                let popup = s.glance().expect("a popup").0.to_string();
                download(&mut s, &popup, 7);
                // Its first page was the file: the popup is gone and its view waits.
                assert!(s.glance().is_none());
                assert!(fake.view(&fb_web::Slot::page(&popup)).is_some());
                let here = if from_private == same_kind {
                    private
                } else {
                    MAIN_WINDOW
                };
                assert!(s.select(here));
                let before = s.all_tab_ids();
                let acts = s.on_event(WebEvent::NewTab {
                    tab: popup.clone(),
                    url: SECRET.into(),
                    behind,
                    link: false,
                    ask: Some(5),
                });
                assert!(acts.is_empty(), "{acts:?}");
                assert_eq!(s.all_tab_ids(), before);
                assert!(fake.calls().contains(&Call::Window(5, None)));
                assert!(!s.session().tabs.iter().any(|t| t.url == SECRET));
            }
        }
    }
}

/// "Forget this site" in a normal window is about the person's own profile.
#[test]
fn a_site_forgotten_elsewhere_changes_nothing_there() {
    let (mut s, fake, seen, private) = with_private(None);
    fake.state.borrow_mut().cdp = Some(Box::new(|_, _| Ok("{}".into())));
    let origin = "http://127.0.0.1:1";
    let ask = |s: &mut Shell, tab: &str, id: u64, kind| {
        s.on_event(WebEvent::Permission {
            tab: tab.into(),
            id,
            kind,
            origin: origin.into(),
        });
    };
    ask(&mut s, "p2", 1, Camera);
    let _ = s.view();
    s.permission_choose(1);
    ask(&mut s, "p2", 2, fb_web::PermissionKind::Microphone);
    s.on_event(WebEvent::Url {
        tab: "p2".into(),
        url: SECRET.into(),
    });
    s.on_event(WebEvent::Url {
        tab: "t1".into(),
        url: A.into(),
    });
    s.open_site_card();
    let card = s.view().site_menu.expect("a card").items;
    assert!(s.select(MAIN_WINDOW));
    // The engine does not clear it all: that is said here, not in the private window's card.
    fake.state.borrow_mut().site_cookies = Some(Err("no".into()));
    s.open_site_card();
    for word in ["Forget this site", "Forget"] {
        let rows = s.view().site_menu.expect("a card").items;
        s.site_menu_pick(rows.iter().position(|r| r == word).expect(word));
    }
    drain(&mut s, &seen);
    let failed = "Some data could not be cleared".to_string();
    assert!(s.view().site_menu.expect("a card").items.contains(&failed));
    assert!(s.select(private));
    assert_eq!(s.view().site_menu.expect("a card").items, card);
    assert!(card.contains(&"Camera allowed for now".to_string()));
    assert!(s.perms.front_request("p2").is_some());
    let reloaded = |tab: &str| fake.calls().contains(&Call::Go(tab.into(), Nav::Reload));
    assert!(reloaded("t1") && !reloaded("p2"));
    // A failure with no card to say it waits for a card in a normal window.
    s.site_failed.insert(origin.into());
    s.close_site_menu();
    s.open_site_card();
    assert!(!s.view().site_menu.expect("a card").items.contains(&failed));
    assert!(!s.site_failed.is_empty());
}

#[test]
fn the_last_private_window_asks_before_it_ends_a_download() {
    let dir = tempfile::tempdir().unwrap();
    let (mut s, _, _, private) = with_private(Some(dir.path().to_path_buf()));
    let none = BTreeSet::new();
    assert!(!s.ask_private_close(&none), "nothing comes in");
    download(&mut s, "p2", 7);
    // Not while another private window stays, nor in a normal one.
    let other = s.new_window(true).expect("a window");
    assert!(!s.ask_private_close(&none));
    s.drop_empty_window(other);
    assert!(s.select(MAIN_WINDOW));
    assert!(!s.ask_private_close(&none));
    assert!(s.select(private));
    assert!(s.ask_private_close(&none));
    let Some(DialogView::EndDownloads(files)) = s.view().ext_dialog else {
        panic!("no question");
    };
    assert_eq!(files, s.downloads().private_files());
    assert_eq!(files.len(), 1);
    assert!(crate::extensions::end_downloads_text(&files).contains(&files[0]));
    assert!(s.overlay_open());
    // Keep open.
    assert!(!s.ext_dialog(false).contains(&UiAct::CloseWindow));
    assert!(s.view().ext_dialog.is_none() && !s.overlay_open());
    // Close: the next ask goes through.
    assert!(s.ask_private_close(&none));
    assert_eq!(s.ext_dialog(true), [UiAct::CloseWindow]);
    assert!(!s.ask_private_close(&none));
    // The file came in while it asked: nothing to ask, and the window stays.
    assert!(s.ask_private_close(&none));
    assert!(s.select(MAIN_WINDOW));
    ended(&mut s, 7, DownloadState::Done);
    assert_eq!(s.selected(), MAIN_WINDOW);
    assert!(s.select(private));
    assert!(!s.close_asked() && !s.overlay_open());
    assert!(!s.ask_private_close(&none));
}

/// "Close all windows": every window is asked, one right after the other.
#[test]
fn the_last_of_several_private_windows_closed_at_once_asks() {
    let dir = tempfile::tempdir().unwrap();
    let (mut s, _, _, private) = with_private(Some(dir.path().to_path_buf()));
    download(&mut s, "p2", 7);
    let other = s.new_window(true).expect("a window");
    let mut closing = BTreeSet::from([MAIN_WINDOW]);
    assert!(s.select(private));
    assert!(!s.ask_private_close(&closing), "the other one stays");
    closing.insert(private);
    assert!(s.select(other));
    assert!(s.ask_private_close(&closing));
    assert!(s.close_asked());
}

#[test]
fn the_close_question_names_one_file_and_counts_more() {
    use crate::extensions::end_downloads_text;
    let names = |v: &[&str]| v.iter().map(ToString::to_string).collect::<Vec<_>>();
    assert!(end_downloads_text(&names(&["report.pdf"])).starts_with("\"report.pdf\" is still"));
    assert!(end_downloads_text(&names(&["a", "b"])).starts_with("2 files are still"));
    // A long name keeps its beginning and its kind.
    let long = format!("holiday{}.zip", "x".repeat(200));
    let text = end_downloads_text(&[long]);
    let name = text.split('"').nth(1).unwrap();
    assert_eq!(name.chars().count(), 40);
    assert!(name.starts_with("holiday") && name.ends_with(".zip"));
}

/// What "Clear browsing data" clears is the normal windows', so a private window's page clears nothing and changes
/// nothing there.
#[test]
fn a_private_window_clears_no_normal_data() {
    let (mut s, fake, seen, private) = with_private(None);
    s.open_clear();
    let form = s.view().clear;
    for (op, i) in [("pick", 1), ("range", 3), ("ask", 0), ("yes", 0)] {
        assert!(!s.clear_act(op, i), "{op}");
        assert_eq!(s.view().clear, form, "{op}");
    }
    drain(&mut s, &seen);
    assert!(s.take_store_ops().is_empty());
    let clears = |f: &FakeWeb| {
        (f.calls().iter())
            .filter(|c| matches!(c, Call::ClearData(..)))
            .count()
    };
    assert_eq!(clears(&fake), 0);
    // A question in the normal window stays as it is while the private one opens its page.
    assert!(s.select(MAIN_WINDOW));
    s.open_clear();
    s.clear_act("ask", 0);
    assert!(s.select(private));
    s.open_clear();
    s.clear_act("cancel", 0);
    assert!(s.select(MAIN_WINDOW));
    assert!(s.view().clear.confirm);
    s.clear_act("yes", 0);
    drain(&mut s, &seen);
    assert_eq!(clears(&fake), 1);
}

#[test]
fn a_normal_download_shows_in_a_private_window_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    let (mut s, _, _, private) = with_private(Some(dir.path().to_path_buf()));
    assert!(s.select(MAIN_WINDOW));
    download(&mut s, "t1", 8);
    assert!(s.select(private));
    assert_eq!(s.view().downloads_mark.active, 0);
    assert!(s.close_window(MAIN_WINDOW));
    assert_eq!(s.downloads_here(), Shown::Alone);
    assert_eq!(s.view().downloads_mark.active, 1);
    let toasts = s.toasts();
    ended(&mut s, 8, DownloadState::Done);
    assert_eq!(s.toasts(), toasts + 1);
    assert_eq!(s.downloads().items_for(Shown::Alone).count(), 1);
    assert!(s.view().downloads_mark.done);
    s.downloads_seen();
    assert!(!s.view().downloads_mark.done);
}

/// Its page is drawn at its own zoom from the first moment, not once it has loaded.
#[test]
fn a_zoom_there_holds_for_the_next_page_as_it_comes() {
    let (s, fake, seen, _) = with_private(None);
    let mut s = s.with_zoom(crate::site_zoom::SiteZoom::default());
    s.on_key(&ctrl(vk::OEM_PLUS), false);
    let zoom = |tab: &str| fake.probe(tab).map(|p| p.zoom_milli);
    s.go_to("p2", "http://127.0.0.1:1/next");
    assert_eq!(zoom("p2"), Some(1100));
    s.go_to("p2", "http://other.example/");
    assert_eq!(zoom("p2"), Some(1000), "another site has its own");
    drain(&mut s, &seen);
    assert!(s.select(MAIN_WINDOW));
    s.go_to("t1", "http://127.0.0.1:1/next");
    assert_eq!(zoom("t1"), Some(1000));
}

#[test]
fn the_icons_menu_there_is_for_its_tab() {
    let (mut s, fake, _, _) = with_private(None);
    s.on_event(WebEvent::Url {
        tab: "p2".into(),
        url: format!("{ORIGIN}/c"),
    });
    ask(&mut s, "p2", 1, Camera);
    assert!(s.view().perm_drawer.once_only);
    s.permission_choose(2);
    s.open_site_menu(0);
    let menu = s.view().site_menu.expect("its menu");
    assert_eq!(menu.items.last().unwrap(), "For this private tab only");
    s.site_menu_pick(1);
    ask(&mut s, "p2", 2, Camera);
    assert_eq!(answered(&fake), [(1, false), (2, true)]);
    s.open_site_menu(0);
    s.site_menu_pick(2);
    assert!(fake.calls().contains(&Call::Go("p2".into(), Nav::Reload)));
    assert_eq!(writes(&mut s), []);
}

/// Extensions are changed in a normal window, and the store's button in a private one says so.
#[test]
fn the_stores_button_there_says_why_it_installs_nothing() {
    let (s, fake, seen) = shell();
    let mut s = s.with_store(Some(StoreSite::real()));
    s.open(A, rect(800));
    let w = s.new_window(true).expect("a window");
    assert!(s.select(w));
    s.place(rect(800));
    s.open_private_tab();
    let tab = s.active().expect("a tab").to_string();
    let page = format!("https://chromewebstore.google.com/detail/dark-reader/{STORE_ID}");
    s.go_to(&tab, &page);
    drain(&mut s, &seen);
    assert_eq!(click_store(&mut s), [UiAct::FocusDialog]);
    assert!(matches!(
        s.view().ext_dialog,
        Some(DialogView::Failed(why)) if why.contains("private")
    ));
    assert!(s.take_ext_jobs().is_empty());
    s.ext_dialog(false);
    assert!(s.view().ext_dialog.is_none());
    s.toggle_extensions();
    assert!(s.ext_install(STORE_ID).is_empty() && s.ext_get().is_empty());
    assert!(s.take_ext_jobs().is_empty());
    let asked = |c: &Call| matches!(c, Call::RemoveExtension(_) | Call::EnableExtension(..));
    assert!(!fake.calls().iter().any(asked));
}

/// The rows' controls do nothing there, and work again in the normal window (so the test can fail).
#[test]
fn an_extensions_row_there_changes_nothing() {
    let (mut s, fake, seen) = installed_shell(true);
    s.open(A, rect(800));
    drain(&mut s, &seen);
    let w = s.new_window(true).expect("a window");
    assert!(s.select(w));
    s.place(rect(800));
    s.open_private_tab();
    drain(&mut s, &seen);
    let row = |s: &Shell| {
        let e = &s.exts().registry().entries[0];
        (e.enabled, e.pinned)
    };
    let engine = |fake: &FakeWeb| {
        (fake.calls().iter())
            .filter(|c| matches!(c, Call::RemoveExtension(_) | Call::EnableExtension(..)))
            .count()
    };
    // The start's own jobs.
    s.take_ext_jobs();
    let (was, calls) = (row(&s), engine(&fake));
    s.ext_toggle(0);
    s.ext_pin(0);
    s.ext_remove(0);
    assert!(s.ext_options(0).is_empty());
    drain(&mut s, &seen);
    assert_eq!(s.tabs().len(), 1, "no options page");
    assert_eq!(s.exts().registry().entries.len(), 1);
    assert_eq!((row(&s), engine(&fake)), (was, calls));
    assert!(s.take_ext_jobs().is_empty());
    assert!(s.select(MAIN_WINDOW));
    let tabs = s.tabs().len();
    assert_eq!(s.ext_options(0), [UiAct::FocusPage]);
    assert_eq!(s.tabs().len(), tabs + 1);
    s.ext_pin(0);
    s.ext_toggle(0);
    assert_ne!(row(&s), was);
    assert!(engine(&fake) > calls);
}

#[test]
fn the_ad_blocking_page_there_names_the_site_and_its_count() {
    let (mut s, _, _, _) = with_private(None);
    for _ in 0..12 {
        s.on_event(WebEvent::Blocked { tab: "p2".into() });
    }
    let v = s.view().shield;
    assert!(!v.site.is_empty());
    assert_eq!(v.count, 12);
    let before = s.view().shield.site_on;
    s.shield_switch(false);
    assert_eq!(s.view().shield.site_on, before, "the switch is saved");
}

#[test]
fn the_tab_menu_opens_a_private_window() {
    let (mut s, _, _) = shell();
    s.open(A, rect(800));
    s.open_menu("t1", Instant::now());
    let item = MenuItem::of_index(13).expect("the row");
    assert_eq!(s.menu_pick(item), [UiAct::NewPrivateWindow]);
}

/// Idle past the discard time, with a page the engine did not suspend: it is asked once, not at every tick.
#[test]
fn a_private_tab_long_idle_is_left_alone() {
    let (mut s, fake, seen, _) = with_private(None);
    s.new_blank_tab();
    drain(&mut s, &seen);
    let t0 = Instant::now();
    s.tick(t0);
    for ms in 0..100 {
        let before = reads(&fake, "p2").len();
        s.tick(t0 + 2 * fb_tabs::sleep::DISCARD_AFTER + Duration::from_millis(50 * ms));
        if reads(&fake, "p2").len() > before {
            answer(&mut s, &fake, &seen, "p2", "[0,0]");
        }
        // The engine would not suspend it.
        s.on_event(WebEvent::Suspended {
            tab: "p2".into(),
            ok: false,
        });
    }
    assert_eq!(reads(&fake, "p2").len(), 1);
    assert_eq!(count(&fake, &Call::Suspend("p2".into())), 1);
    assert!(!s.is_asleep("p2"));
}

#[test]
fn its_view_never_closes_in_the_back_and_ai_tools_get_nothing_of_its_page() {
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
