use super::*;
use fb_tabs::keymap::vk;
use fb_web::fake::{Call, FakeWeb};
use std::sync::{Arc, Mutex};

mod air;
mod drag;
mod events;
mod ext;
mod glance;
mod keys;
mod local;
mod media;
mod nav;
mod ntp;
mod omni;
mod painted;
mod perms;
mod pick;
mod pics;
mod popup;
mod private;
mod quick;
mod records;
mod rooms;
mod shield;
mod site;
mod sleep;
mod spare;
mod split;
mod start;
mod switch;
mod tiles;
mod windows;
mod zoom;

type Seen = Arc<Mutex<Vec<WebEvent>>>;

/// A shell with no downloads folder (every download refused).
fn shell() -> (Shell, FakeWeb, Seen) {
    shell_with(None)
}

/// A shell whose downloads go to `folder`.
fn shell_with(folder: Option<PathBuf>) -> (Shell, FakeWeb, Seen) {
    let seen: Seen = Arc::default();
    let keep = Arc::clone(&seen);
    let fake = FakeWeb::new(Arc::new(move |e| keep.lock().unwrap().push(e)));
    (Shell::new(Box::new(fake.clone()), folder), fake, seen)
}

/// The pages answer every DevTools call at once (the shell asks whether a page has painted, `hold.rs`).
fn answers(fake: &FakeWeb) {
    fake.state.borrow_mut().cdp = Some(Box::new(|_, _| Ok("{}".into())));
}

/// The theme reaches the engine through the shell (look plan P2).
#[test]
fn the_theme_is_handed_to_the_engine() {
    let (mut s, fake, _seen) = shell();
    let look = fb_web::PageLook {
        scheme: fb_web::ColorScheme::Light,
        background: [0xf5, 0xf2, 0xeb],
    };
    s.set_page_look(look);
    assert!(fake.calls().contains(&fb_web::fake::Call::PageLook(look)));
}

fn rect(w: i32) -> PhysRect {
    PhysRect {
        x: 0,
        y: 36,
        w,
        h: 500,
    }
}

/// Feeds every event the fake has said so far into the shell, until it says nothing new.
/// The engine's events, then the window's frame with a still drawn (as the real window does after each).
fn drain(s: &mut Shell, seen: &Seen) {
    loop {
        let next: Vec<WebEvent> = seen.lock().unwrap().drain(..).collect();
        if next.is_empty() {
            return;
        }
        for e in next {
            s.on_event(e);
        }
        if let Some(t) = s.covering() {
            s.hide_behind_still(t, true);
        }
    }
}

/// The engine's events only: a still that arrives stays under the view (the window has not taken it yet).
fn drain_events(s: &mut Shell, seen: &Seen) {
    loop {
        let next: Vec<WebEvent> = seen.lock().unwrap().drain(..).collect();
        if next.is_empty() {
            return;
        }
        for e in next {
            s.on_event(e);
        }
    }
}

fn loaded_in(tab: &str, url: &str) -> WebEvent {
    WebEvent::Loaded {
        tab: tab.into(),
        url: url.into(),
        ok: true,
        status: "0".into(),
        nav: 9,
    }
}

fn loaded(url: &str) -> WebEvent {
    loaded_in("t1", url)
}

fn ctrl(v: u32) -> Key {
    Key::new(v, true, false, false)
}

/// The downloads list's id of the row at `i` (-1: no row there).
fn row(s: &Shell, i: usize) -> i64 {
    s.downloads().items().get(i).map_or(-1, |x| x.id)
}

/// The tabs' ids in order.
fn order(s: &Shell) -> Vec<String> {
    s.tabs().ids()
}

/// A shell whose ad blocker has an engine with one network rule and one hide rule.
fn blocking() -> (Shell, FakeWeb, Seen) {
    let (s, fake, seen) = shell();
    let mut s = s.with_shield(Shield::new(
        fb_adblock::Switches::default(),
        vec!["a".into()],
    ));
    s.take_requests();
    s.adblock_update(fb_adblock::Update::Engine {
        engine: Box::new(fb_adblock::engine::compile([
            "||ads.example^\nshop.example##.ad",
        ])),
        resources: Vec::new(),
        status: fb_adblock::Status::default(),
    });
    (s, fake, seen)
}

/// A shell with three tabs open, the third in front.
/// A consent store that says the camera is open.
struct OpenNow;
impl fb_win::capture_use::CaptureSource for OpenNow {
    fn in_use(&self, d: fb_win::capture_use::Device) -> bool {
        d == fb_win::capture_use::Device::Camera
    }
}

fn three() -> (Shell, FakeWeb, Seen) {
    let (mut s, fake, seen) = shell();
    s.open("http://127.0.0.1:1/a", rect(800));
    s.new_tab("http://127.0.0.1:1/b", Place::End, true);
    s.new_tab("http://127.0.0.1:1/c", Place::End, true);
    drain(&mut s, &seen);
    (s, fake, seen)
}

/// The time a closed tab's hidden view waits before it is closed is over.
fn left(s: &mut Shell) {
    s.close_left(Instant::now() + Duration::from_millis(super::hold::LEAVE_MS));
}

fn visible(fake: &FakeWeb, tab: &str) -> bool {
    fake.probe(tab).is_some_and(|p| p.visible)
}

// ---- the tab switch's slide (look G2, 9.14C) ----

/// Every page has loaded once (the fake engine says nothing of loads).
fn loaded_all(s: &mut Shell) {
    for p in s.pages.values_mut() {
        p.ready = true;
        p.loaded = 1;
        p.loading = false;
    }
}

#[test]
fn open_makes_one_visible_view_at_the_page_area() {
    let (mut s, fake, seen) = shell();
    s.open("http://127.0.0.1:1/", rect(800));
    assert_eq!(fake.controllers(), 1);
    let p = fake.probe("t1").expect("a view");
    assert_eq!((p.bounds, p.visible), (rect(800), true));
    drain(&mut s, &seen);
    assert!(s.page().ready);
    assert_eq!(s.active(), Some("t1"));
}

#[test]
fn only_the_front_tab_is_visible() {
    let (mut s, fake, _) = three();
    assert_eq!(fake.controllers(), 3);
    assert!(!visible(&fake, "t1") && !visible(&fake, "t2") && visible(&fake, "t3"));
    s.pick("t1");
    assert!(visible(&fake, "t1") && !visible(&fake, "t2") && !visible(&fake, "t3"));
    // A tab opened in the background stays hidden.
    let bg = s.new_tab("http://127.0.0.1:1/d", Place::End, false);
    assert!(!visible(&fake, &bg));
    assert_eq!(s.active(), Some("t1"));
}

#[test]
fn open_switch_close_keeps_the_order_and_the_front() {
    let (mut s, fake, seen) = three();
    answers(&fake);
    assert_eq!(order(&s), ["t1", "t2", "t3"]);
    s.pick("t2");
    assert_eq!(s.active(), Some("t2"));
    s.close_index(1);
    assert_eq!(order(&s), ["t1", "t3"]);
    // The right neighbour takes the front; the closed view goes once it is painted.
    assert_eq!(s.active(), Some("t3"));
    for ms in [200, 500] {
        drain(&mut s, &seen);
        s.tick(Instant::now() + Duration::from_millis(ms));
    }
    left(&mut s);
    assert!(visible(&fake, "t3"));
    assert!(fake.probe("t2").is_none());
    assert_eq!(fake.controllers(), 2);
    // Closing a tab behind changes nothing in front.
    s.close_tab("t1");
    assert_eq!(s.active(), Some("t3"));
    assert_eq!(s.view().rows.len(), 1);
}

/// A shell that serves the new tab as a web page (look N1), with one web tab open.
fn web_ntp_shell() -> (Shell, FakeWeb, Seen) {
    let (mut s, fake, seen) = shell();
    s.serve_ntp(Path::new("C:/profile/ntp"));
    s.open("http://127.0.0.1:1/a", rect(800));
    drain(&mut s, &seen);
    (s, fake, seen)
}

fn on_ntp_page(s: &mut Shell, seen: &Seen, fake: &FakeWeb) -> String {
    s.new_blank_tab();
    drain(s, seen);
    let blank = s.active().unwrap().to_string();
    s.on_event(WebEvent::Url {
        tab: blank.clone(),
        url: crate::ntp_page::URL.to_string(),
    });
    let _ = fake;
    blank
}

/// The window's 50 ms tick: true makes a full sync of every window, so a settled shell must answer false.
#[test]
fn an_idle_shell_asks_for_no_sync() {
    let (mut s, fake, seen) = web_ntp_shell();
    answers(&fake);
    s.new_tab("http://127.0.0.1:1/b", Place::End, true);
    drain(&mut s, &seen);
    let blank = on_ntp_page(&mut s, &seen, &fake);
    s.ntp_ready(&blank);
    let start = Instant::now();
    let at = |ms: u64| start + Duration::from_millis(ms);
    // What the last events left owed.
    s.tick(at(0));
    drain(&mut s, &seen);
    s.tick(at(50));
    drain(&mut s, &seen);
    // The old view under the new tab page goes a moment after it.
    s.tick(at(300));
    for i in 7..100 {
        assert!(!s.tick(at(i * 50)), "tick {i} asked for a sync");
    }
}

#[test]
fn closing_the_last_tab_opens_a_fresh_one() {
    let (mut s, fake, _) = shell();
    s.open("http://127.0.0.1:1/a", rect(800));
    let acts = s.close_tab("t1");
    assert_eq!(acts, vec![UiAct::FocusAddress]);
    assert_eq!(order(&s), ["t2"]);
    assert_eq!(s.active(), Some("t2"));
    assert_eq!(fake.controllers(), 1);
    // The blank tab shows the new tab page: its view stays hidden.
    assert!(!visible(&fake, "t2"));
    assert!(s.view().newtab);
    assert_eq!(s.page().url, START_PAGE);
    assert_eq!(s.view().address, "");
}

#[test]
fn a_hidden_tab_is_placed_when_it_comes_to_the_front() {
    let (mut s, fake, _) = three();
    s.place(rect(640));
    assert_eq!(fake.probe("t3").unwrap().bounds, rect(640));
    // Hidden tabs are not moved until they show.
    assert_eq!(fake.probe("t1").unwrap().bounds, rect(800));
    s.pick("t1");
    assert_eq!(fake.probe("t1").unwrap().bounds, rect(640));
    // The same place again is not sent twice.
    let before = fake.calls().len();
    s.place(rect(640));
    assert_eq!(fake.calls().len(), before);
}

#[test]
fn the_bar_shows_the_front_tabs_state() {
    let (mut s, _, _) = three();
    s.on_event(WebEvent::Loading {
        tab: "t3".into(),
        url: "https://a.example/".into(),
        nav: 1,
    });
    s.on_event(WebEvent::Url {
        tab: "t3".into(),
        url: "https://a.example/".into(),
    });
    s.on_event(WebEvent::History {
        tab: "t3".into(),
        can_back: true,
        can_forward: false,
    });
    s.on_event(WebEvent::Title {
        tab: "t3".into(),
        title: "A".into(),
    });
    let v = s.view();
    assert!(v.loading && v.can_back && !v.can_forward);
    assert_eq!(v.security, Security::Secure);
    assert_eq!(v.address, "https://a.example/");
    assert_eq!(v.window_title, "A");
    assert_eq!(v.rows[2].title, "A");
    assert!(v.rows[2].loading && v.rows[2].active);
    s.on_event(loaded_in("t3", "https://a.example/"));
    assert!(!s.view().loading);
    // Another tab's events never show in the bar.
    s.on_event(WebEvent::Title {
        tab: "t1".into(),
        title: "Other".into(),
    });
    assert_eq!(s.view().window_title, "A");
    assert_eq!(s.view().rows[0].title, "Other");
    assert_eq!(Security::of("http://x/"), Security::Plain);
    assert_eq!(Security::of("about:blank"), Security::None);
}

#[test]
fn a_row_without_a_title_shows_its_address_or_new_tab() {
    let mut p = PageState {
        url: START_PAGE.into(),
        ..PageState::default()
    };
    assert_eq!(tab_title(&p), "New tab");
    p.url = "http://a/".into();
    assert_eq!(tab_title(&p), "http://a/");
    p.title = "T".into();
    assert_eq!(tab_title(&p), "T");
}

#[test]
fn a_drag_in_the_sidebar_reorders_inside_the_group() {
    let (mut s, _, _) = three();
    let pitch = f64::from(fb_tabs::sidebar::ROW_PITCH);
    let top = 50.0;
    // Press t1 (row 0), carry it below t3's middle, let go.
    s.drag_press(0, top + 5.0, top);
    assert_eq!(s.active(), Some("t1"));
    s.drag_move(top + 5.0 + 2.0 * pitch + 2.0);
    assert!(s.dragging());
    assert!(s.view().rows[0].offset > 0.0);
    s.drag_release();
    assert_eq!(order(&s), ["t2", "t3", "t1"]);
    assert!(!s.dragging());
    // A press without a move is a pick only.
    s.drag_press(0, top + 5.0, top);
    s.drag_release();
    assert_eq!(order(&s), ["t2", "t3", "t1"]);
    assert_eq!(s.active(), Some("t2"));
    // A pinned tab stays among the pinned ones.
    s.toggle_pin("t1");
    assert_eq!(order(&s), ["t1", "t2", "t3"]);
    s.drag_press(2, top + 2.0 * pitch + 5.0, top);
    s.drag_move(top - 100.0);
    s.drag_release();
    assert_eq!(order(&s), ["t1", "t3", "t2"]);
}

/// Audit 2026-12-07, finding 20: a carry whose press is cancelled (the grab lost mid-drag) ends with nothing moved,
/// so the sidebar is not left carrying; a later release does nothing.
#[test]
fn a_cancelled_press_ends_the_carry_where_it_began() {
    let (mut s, _, _) = three();
    let pitch = f64::from(fb_tabs::sidebar::ROW_PITCH);
    let top = 50.0;
    s.drag_press(0, top + 5.0, top);
    s.drag_move(top + 5.0 + 2.0 * pitch + 2.0);
    assert!(s.dragging());
    s.drag_cancel();
    assert!(!s.dragging(), "the carry ended");
    assert!(
        s.view().rows.iter().all(|r| r.offset.abs() < 1e-6),
        "no row is moved"
    );
    s.drag_release();
    assert_eq!(order(&s), ["t1", "t2", "t3"]);
}

/// Audit 2026-12-06, 46: a tab that opens or closes while another is carried cancels the carry: its slot was
/// counted in the old list, so it landed one place off, and the wrong rows slid.
#[test]
fn a_tab_that_opens_or_closes_during_a_carry_cancels_it() {
    let (mut s, _, _) = three();
    let pitch = f64::from(fb_tabs::sidebar::ROW_PITCH);
    let top = 50.0;
    // Carry t1 below t3; a page opens a tab meanwhile.
    s.drag_press(0, top + 5.0, top);
    s.drag_move(top + 5.0 + 2.0 * pitch + 2.0);
    assert!(s.dragging());
    s.open_handed("http://127.0.0.1:1/new");
    assert!(
        s.view().rows.iter().all(|r| r.offset == 0.0),
        "no row slides"
    );
    s.drag_release();
    assert_eq!(order(&s), ["t1", "t2", "t3", "t4"], "nothing moved");
    assert!(!s.dragging());
    // A tab closes during a carry: the same.
    s.drag_press(0, top + 5.0, top);
    s.drag_move(top + 5.0 + 2.0 * pitch + 2.0);
    assert!(s.dragging());
    s.close_tab("t4");
    s.drag_move(top + 5.0 + 2.0 * pitch + 4.0);
    assert!(!s.dragging(), "a move after the change ends the carry");
    s.drag_release();
    assert_eq!(order(&s), ["t1", "t2", "t3"]);
    // With the list unchanged a carry still lands.
    s.drag_press(0, top + 5.0, top);
    s.drag_move(top + 5.0 + 2.0 * pitch + 2.0);
    s.drag_release();
    assert_eq!(order(&s), ["t2", "t3", "t1"]);
}

/// An overlay that hides the page behind its still (the quick message bar with a blurred background), asked for
/// at `now`. The menus are windows of their own and cover nothing.
fn cover(s: &mut Shell, now: Instant) {
    s.win.quick_still = true;
    s.win.quick = Omni::Open;
    s.follow_overlay(now);
}

fn uncover(s: &mut Shell) {
    s.win.quick = Omni::Closed;
    s.follow_overlay(Instant::now());
}

#[test]
fn a_menu_row_closes_the_menu_then_acts() {
    let (mut s, fake, seen) = three();
    s.open_menu("t1", Instant::now());
    drain(&mut s, &seen);
    s.menu_pick(MenuItem::Pin);
    assert!(s.menu_tab().is_none());
    assert!(visible(&fake, "t3"));
    assert!(s.tabs().get("t1").unwrap().pinned);
    s.open_menu("t2", Instant::now());
    s.menu_pick(MenuItem::Close);
    assert_eq!(order(&s), ["t1", "t3"]);
    s.open_menu("t3", Instant::now());
    s.menu_pick(MenuItem::Reload);
    assert!(fake.calls().contains(&Call::Go("t3".into(), Nav::Reload)));
    s.open_menu("t3", Instant::now());
    assert_eq!(s.menu_pick(MenuItem::NewTab), vec![UiAct::FocusAddress]);
    assert_eq!(s.tabs().len(), 3);
    assert_eq!(MenuItem::of_index(3), Some(MenuItem::Close));
    assert_eq!(MenuItem::of_index(9), Some(MenuItem::NewWindow));
    assert_eq!(MenuItem::of_index(10), Some(MenuItem::Duplicate));
    assert_eq!(MenuItem::of_index(12), Some(MenuItem::Mute));
    assert_eq!(MenuItem::of_index(13), Some(MenuItem::PrivateWindow));
    assert_eq!(MenuItem::of_index(14), Some(MenuItem::ToRoom));
    assert_eq!(MenuItem::of_index(18), Some(MenuItem::HomeEdit));
    assert_eq!(MenuItem::of_index(19), Some(MenuItem::IconEdit));
    assert_eq!(MenuItem::of_index(20), None);
}

// ---- site permissions (look pick 16A) ----

const ORIGIN: &str = "http://127.0.0.1:1";

fn ask(s: &mut Shell, tab: &str, id: u64, kind: fb_web::PermissionKind) {
    s.on_event(WebEvent::Permission {
        tab: tab.into(),
        id,
        kind,
        origin: ORIGIN.into(),
    });
}

fn answered(fake: &FakeWeb) -> Vec<(u64, bool)> {
    fake.calls()
        .iter()
        .filter_map(|c| match c {
            Call::Permission(id, allow) => Some((*id, *allow)),
            _ => None,
        })
        .collect()
}

#[test]
fn the_sidebar_collapses_and_expands() {
    let (mut s, _, _) = shell();
    assert_eq!(s.view().sidebar, SidebarMode::Expanded);
    s.toggle_sidebar();
    assert_eq!(s.sidebar(), SidebarMode::Collapsed);
    s.toggle_sidebar();
    assert_eq!(s.sidebar(), SidebarMode::Expanded);
}

/// The engine's answer for the find under way.
fn found(s: &Shell, tab: &str, count: u32, active: u32) -> WebEvent {
    WebEvent::Found {
        tab: tab.into(),
        seq: s.find_seq,
        result: Ok(FindMatches { count, active }),
    }
}

fn start(text: &str, seq: u64) -> FindAsk {
    FindAsk::Start {
        text: text.into(),
        seq,
    }
}

fn finds(fake: &FakeWeb) -> Vec<(String, FindAsk)> {
    fake.calls()
        .into_iter()
        .filter_map(|c| match c {
            Call::Find(t, a) => Some((t, a)),
            _ => None,
        })
        .collect()
}

fn plan(open_popup: bool) -> ExtPlan {
    ExtPlan {
        folder: PathBuf::from(r"C:\t\ext"),
        popup: Some("popup.html".into()),
        open_popup,
        manifest_error: None,
    }
}

fn probe_ext() -> LoadedExtension {
    LoadedExtension {
        id: "abcdefghijklmnopabcdefghijklmnop".into(),
        name: "probe".into(),
        enabled: true,
    }
}

fn ext_shell(open_popup: bool) -> (Shell, FakeWeb, Seen) {
    let (s, fake, seen) = shell();
    fake.state.borrow_mut().extension = Some(Ok(probe_ext()));
    (s.with_extension(plan(open_popup)), fake, seen)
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
fn the_runtime_version_is_kept() {
    let (mut s, _, _) = shell();
    s.on_event(WebEvent::Runtime(Ok("143.0.1.2".into())));
    assert_eq!(s.runtime(), Some("143.0.1.2"));
}

// ---- the session (PR 4) ----

fn saved(urls: &[&str], active: usize) -> Session {
    Session {
        tabs: urls
            .iter()
            .enumerate()
            .map(|(i, u)| SavedTab {
                url: (*u).to_string(),
                title: format!("Title {i}"),
                pinned: false,
                awake: false,
                ..SavedTab::default()
            })
            .collect(),
        active,
        ..Session::default()
    }
}

fn opens(fake: &FakeWeb) -> Vec<String> {
    fake.calls()
        .into_iter()
        .filter_map(|c| match c {
            Call::Open { tab, .. } => Some(tab),
            _ => None,
        })
        .collect()
}

const INSTALLED: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

fn now() -> i64 {
    1
}

/// A shell whose extensions list holds one extension (on or off), with a pinned popup button; the engine
/// answers its add with the probe's id.
fn installed_shell(enabled: bool) -> (Shell, FakeWeb, Seen) {
    let (s, fake, seen) = shell();
    fake.state.borrow_mut().extension = Some(Ok(probe_ext()));
    let mut reg = fb_ext::Registry::default();
    reg.put(fb_ext::Entry {
        id: INSTALLED.into(),
        engine_id: None,
        name: "Probe".into(),
        version: "1.0".into(),
        enabled,
        pinned: true,
        source: fb_ext::Source::Folder {
            path: r"C:\src".into(),
        },
        signed: false,
        installed_ms: 1,
        permissions: Vec::new(),
        host_permissions: Vec::new(),
        popup: Some("popup.html".into()),
        title: "Probe button".into(),
        icon: None,
        options_page: Some("options.html".into()),
        has_action: true,
    });
    let x = Extensions::new(PathBuf::from(r"C:\p\extensions"), reg, now);
    (s.with_extensions(x), fake, seen)
}

const STORE_ID: &str = "eimadpbcbfnmbkopoojfekhnkhdbieeh";

/// The store page's bridge says the person clicked its own button.
fn click_store(s: &mut Shell) -> Vec<UiAct> {
    let tab = s.active().unwrap().to_string();
    s.on_event(WebEvent::Bridge {
        tab,
        context: 3,
        payload: r#"{"kind":"click"}"#.into(),
    })
}

fn store_staged(id: &str) -> fb_ext::install::Staged {
    fb_ext::install::Staged {
        folder: PathBuf::from(format!(r"C:\p\extensions\.staging\{id}")),
        manifest: fb_ext::Manifest::parse(
            r#"{"manifest_version":3,"name":"Probe","version":"1.0"}"#,
        )
        .unwrap(),
        id: id.into(),
        signed: true,
        source: fb_ext::registry::Source::Store { id: id.into() },
    }
}

/// Installs the store's extension `STORE_ID` from the page's field through to the engine: the bubble shows.
fn install_to_bubble(s: &mut Shell, seen: &Seen) {
    s.ext_install(STORE_ID);
    s.take_ext_jobs();
    s.ext_done(ExtDone::Staged(Ok(store_staged(STORE_ID))));
    s.ext_dialog(true);
    s.take_ext_jobs();
    let folder = PathBuf::from(format!(r"C:\p\extensions\{STORE_ID}\1.0"));
    s.ext_done(ExtDone::Committed(Ok((store_staged(STORE_ID), folder))));
    drain(s, seen);
    assert!(s.view().ext_bubble.is_some(), "the bubble shows");
}

fn popup_says(s: &mut Shell, e: WebEvent) {
    s.on_event(WebEvent::View {
        slot: Slot::overlay("t1"),
        event: Box::new(e),
    });
}

fn sized(w: u32, h: u32) -> WebEvent {
    WebEvent::ContentSize {
        tab: "t1".into(),
        w,
        h,
        dpr_milli: 2250,
    }
}

fn popup_loaded() -> WebEvent {
    WebEvent::Loaded {
        tab: "t1".into(),
        url: String::new(),
        ok: true,
        status: "0".into(),
        nav: 1,
    }
}

// ---- history, bookmarks and the suggestions ----

use crate::library::StoreOp;
use fb_store::{Answer, Read, Suggestion, Write};

fn clock() -> i64 {
    1_000_000
}

/// A shell whose bookmarks came (empty), the start's ops taken.
fn records() -> (Shell, FakeWeb, Seen) {
    let (mut s, fake, seen) = shell();
    s.set_clock(clock);
    answer_bookmarks(&mut s, Vec::new());
    (s, fake, seen)
}

fn answer_bookmarks(s: &mut Shell, list: Vec<fb_store::Bookmark>) {
    let ops = s.take_store_ops();
    let token = ops
        .iter()
        .find_map(|o| match o {
            StoreOp::Read {
                token,
                read: Read::Bookmarks,
            } => Some(*token),
            _ => None,
        })
        .expect("the bookmarks are asked for at the start");
    assert!(s.on_store(token, Answer::Bookmarks(list)));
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

fn last_read(s: &mut Shell) -> (u64, Read) {
    s.take_store_ops()
        .into_iter()
        .rev()
        .find_map(|o| match o {
            StoreOp::Read { token, read } => Some((token, read)),
            StoreOp::Write(_) => None,
        })
        .expect("a read")
}

/// The page in `tab` commits `url` with `title` and loads.
fn visit_in(s: &mut Shell, tab: &str, url: &str, title: &str) {
    s.on_event(WebEvent::Url {
        tab: tab.into(),
        url: url.into(),
    });
    s.on_event(WebEvent::Title {
        tab: tab.into(),
        title: title.into(),
    });
    s.on_event(loaded_in(tab, url));
}

// ---- tab sleeping ----

const SEC: Duration = Duration::from_secs(1);

/// Three loaded tabs (t3 in front) that sleep after 5 s (level 1) and 30 s (level 2).
fn sleepy() -> (Shell, FakeWeb, Seen) {
    let (s, fake, seen) = three();
    let mut s = s.with_sleep(SleepConfig {
        on: true,
        suspend_after: 5 * SEC,
        discard_after: 30 * SEC,
        pinned_awake: true,
    });
    for (t, u) in [("t1", "a"), ("t2", "b"), ("t3", "c")] {
        s.on_event(loaded_in(t, &format!("http://127.0.0.1:1/{u}")));
    }
    drain(&mut s, &seen);
    (s, fake, seen)
}

/// The scroll reads the shell asked of the tab, by id.
fn reads(fake: &FakeWeb, tab: &str) -> Vec<u64> {
    fake.calls()
        .into_iter()
        .filter_map(|c| match c {
            Call::Script(t, id, js) if t == tab && js == SCROLL_READ => Some(id),
            _ => None,
        })
        .collect()
}

/// Answers the tab's last scroll read with `json`.
fn answer(s: &mut Shell, fake: &FakeWeb, seen: &Seen, tab: &str, json: &str) {
    let id = *reads(fake, tab).last().expect("a scroll read");
    assert!(id >= OWN_SCRIPTS);
    s.on_event(WebEvent::Script {
        id,
        result: Ok(json.into()),
    });
    drain(s, seen);
}

fn count(fake: &FakeWeb, want: &Call) -> usize {
    fake.calls().iter().filter(|c| *c == want).count()
}

/// The shell's own `scrollTo` scripts in the tab.
fn scrolls(fake: &FakeWeb, tab: &str) -> usize {
    fake.calls()
            .into_iter()
            .filter(|c| matches!(c, Call::Script(t, _, js) if t == tab && js.starts_with("window.scrollTo")))
            .count()
}

/// t1 and t2 at level 1, t1 read at 1234.
fn suspended_pair() -> (Shell, FakeWeb, Seen, Instant) {
    let (mut s, fake, seen) = sleepy();
    let t0 = Instant::now();
    s.tick(t0);
    s.tick(t0 + 5 * SEC);
    answer(&mut s, &fake, &seen, "t1", "[0,1234]");
    answer(&mut s, &fake, &seen, "t2", "[0,0]");
    assert_eq!(s.sleep_level("t1"), Level::Suspended);
    (s, fake, seen, t0)
}

// ---- the internal pages as tabs (Max, 2026-12-12; PR 16 made them pages of the tab before) ----

const PAGES: [InternalPage; 7] = [
    InternalPage::History,
    InternalPage::Bookmarks,
    InternalPage::Downloads,
    InternalPage::Shield,
    InternalPage::Extensions,
    InternalPage::Settings,
    InternalPage::Setup,
];

/// A shell with one tab at a page, then the internal page `page` in its tab, in front.
fn with_page(page: InternalPage) -> (Shell, FakeWeb, Seen) {
    let (mut s, fake, seen) = shell();
    s.open("https://a.example/", rect(800));
    drain(&mut s, &seen);
    s.on_event(WebEvent::Url {
        tab: "t1".into(),
        url: "https://a.example/".into(),
    });
    s.on_event(loaded("https://a.example/"));
    assert_eq!(s.open_page(page), vec![page.focus()]);
    drain(&mut s, &seen);
    assert_eq!(s.internal_page(), Some(page));
    assert_eq!(s.app_page_of(s.active().unwrap()), Some(AppPage::of(page)));
    (s, fake, seen)
}

/// The address the view of the tab in front was opened at.
fn front_view_url(s: &Shell, fake: &FakeWeb) -> String {
    fake.view(&Slot::page(s.active().unwrap()))
        .map(|v| v.url)
        .unwrap_or_default()
}

fn pick_row(s: &mut Shell, tab: &str, item: MenuItem) -> Vec<UiAct> {
    s.open_menu(tab, Instant::now());
    s.menu_pick(item)
}

#[test]
fn duplicate_opens_right_after_its_tab_in_front() {
    let (mut s, fake, seen) = three();
    pick_row(&mut s, "t1", MenuItem::Duplicate);
    drain(&mut s, &seen);
    let order = order(&s);
    assert_eq!(order.len(), 4);
    assert_eq!(order[0], "t1");
    let copy = order[1].clone();
    assert_eq!(s.active(), Some(copy.as_str()));
    assert_eq!(
        s.page_of(&copy).map(|p| p.url.clone()),
        s.page_of("t1").map(|p| p.url.clone())
    );
    assert!(fake.probe(&copy).is_some());
}

#[test]
fn copy_link_gives_the_tab_s_web_address() {
    let (mut s, _fake, _seen) = three();
    let url = s.page_of("t2").expect("a page").url.clone();
    assert_eq!(
        pick_row(&mut s, "t2", MenuItem::CopyLink),
        vec![UiAct::CopyText(url)]
    );
    // A blank tab has no link.
    s.new_blank_tab();
    let blank = s.active().unwrap().to_string();
    assert!(pick_row(&mut s, &blank, MenuItem::CopyLink).is_empty());
}

#[test]
fn mute_stays_with_the_tab_through_sleep_and_wake() {
    let (mut s, fake, seen) = three();
    pick_row(&mut s, "t1", MenuItem::Mute);
    assert!(fake.probe("t1").unwrap().muted);
    assert_eq!(s.muted_tabs(), ["t1"]);
    assert!(s.view().rows[0].muted);
    // Asleep (no view) and awake again: the new view is silent from the start.
    loaded_all(&mut s);
    pick_row(&mut s, "t1", MenuItem::Sleep);
    // The page's scroll read never answers here: past its time the tab sleeps without it.
    s.tick(Instant::now() + Duration::from_secs(60));
    drain(&mut s, &seen);
    assert!(fake.probe("t1").is_none(), "asleep: no view");
    s.pick("t1");
    drain(&mut s, &seen);
    assert!(fake.probe("t1").unwrap().muted);
    // Its copy is silent too.
    pick_row(&mut s, "t1", MenuItem::Duplicate);
    let copy = s.active().unwrap().to_string();
    assert!(fake.probe(&copy).unwrap().muted);
    pick_row(&mut s, "t1", MenuItem::Mute);
    assert!(!fake.probe("t1").unwrap().muted);
    assert_eq!(s.muted_tabs(), std::slice::from_ref(&copy));
    s.close_tab(&copy);
    assert!(s.muted_tabs().is_empty());
}

#[test]
fn a_tile_opens_behind_or_in_a_window_of_its_own() {
    let (mut s, fake, _seen) = three();
    let front = s.active().unwrap().to_string();
    assert!(s.tile_open_behind("https://behind.example/"));
    assert_eq!(s.active(), Some(front.as_str()));
    let behind = order(&s).last().unwrap().clone();
    assert!(!fake.probe(&behind).unwrap().visible);
    let acts = s.tile_open_window("https://own.example/");
    let own = order(&s).last().unwrap().clone();
    assert_eq!(
        acts,
        vec![UiAct::TearOff {
            tab: own,
            dragged: false
        }]
    );
    assert_eq!(s.active(), Some(front.as_str()));
    assert!(!s.tile_open_behind("file:///C:/x"));
    assert!(s.tile_open_window("javascript:1").is_empty());
}

#[test]
fn a_delete_from_the_history_asks_which_sites_are_left() {
    let (mut s, _fake, seen) = three();
    pick_row(&mut s, "t2", MenuItem::Pin);
    let pinned = crate::page_look::host_of(&s.page_of("t2").unwrap().url);
    assert!(s.kept_hosts().contains(&pinned));
    // All of it cleared: nothing is left to ask about, the icons go at once.
    drain(&mut s, &seen);
    s.history_clear();
    let left = s.take_remaining().expect("at once");
    assert!(left.hosts.is_empty() && left.cut);
    {
        let delete = |s: &mut Shell| s.history_delete_last(60);
        drain(&mut s, &seen);
        s.take_store_ops();
        delete(&mut s);
        let (token, read) = s
            .take_store_ops()
            .into_iter()
            .filter_map(|op| match op {
                StoreOp::Read { token, read } => Some((token, read)),
                StoreOp::Write(_) => None,
            })
            .next_back()
            .expect("a question");
        assert!(matches!(read, fb_store::Read::Visited { .. }));
        assert!(s.take_remaining().is_none(), "not before the answer");
        s.on_store(
            token,
            fb_store::Answer::Visited(vec![fb_store::HistoryEntry {
                url: "https://www.left.example/page".into(),
                title: String::new(),
                visits: 1,
                last_visit: 1,
            }]),
        );
        let left = s.take_remaining().expect("the answer");
        assert!(left.cut);
        let hosts: Vec<_> = left.hosts.into_iter().collect();
        assert_eq!(hosts, ["left.example"]);
        assert!(s.take_remaining().is_none());
    }
}

#[test]
fn unpinning_asks_which_saved_icons_may_go() {
    let (mut s, _fake, seen) = three();
    s.toggle_pin("t1");
    drain(&mut s, &seen);
    s.take_store_ops();
    s.toggle_pin("t1");
    assert!(s.take_store_ops().iter().any(|op| matches!(
        op,
        StoreOp::Read {
            read: fb_store::Read::Visited { .. },
            ..
        }
    )));
}
