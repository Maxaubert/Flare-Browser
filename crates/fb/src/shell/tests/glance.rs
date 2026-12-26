//! Tests of `shell/glance.rs`.

use super::*;
use crate::shell::glance::glance_card;

const A: &str = "http://one.example/a";
const OTHER: &str = "http://two.example/x";

/// A shell with one tab on `A`, loaded, the page area wide enough for a card.
fn one() -> (Shell, FakeWeb, Seen) {
    let (mut s, fake, seen) = shell();
    s.open(A, rect(800));
    drain(&mut s, &seen);
    s.on_event(WebEvent::Url {
        tab: "t1".into(),
        url: A.into(),
    });
    loaded_all(&mut s);
    (s, fake, seen)
}

/// Alt+click on a link of the tab `tab`: the popup's id once it is up.
fn ask(s: &mut Shell, seen: &Seen, tab: &str, url: &str, asked: bool) -> Option<String> {
    s.on_event(WebEvent::Glance {
        tab: tab.into(),
        url: url.into(),
        asked,
    });
    drain(s, seen);
    s.glance_arrived();
    s.glance().map(|(g, _)| g.to_string())
}

#[test]
fn the_view_waits_for_the_card_to_grow_and_hides_as_it_leaves() {
    let (mut s, fake, seen) = one();
    s.on_event(WebEvent::Glance {
        tab: "t1".into(),
        url: OTHER.into(),
        asked: true,
    });
    drain(&mut s, &seen);
    let g = s.glance().unwrap().0.to_string();
    assert!(s.glance_shown().is_some() && !visible(&fake, &g));
    s.glance_arrived();
    assert!(visible(&fake, &g));
    s.leave_glance();
    assert!(!visible(&fake, &g));
    s.glance_arrived();
    assert!(
        !visible(&fake, &g),
        "a late end of the way in shows nothing"
    );
}

fn key(s: &mut Shell, k: Key) -> Vec<UiAct> {
    s.on_key(&k, false)
}

fn closed(fake: &FakeWeb, id: &str) -> bool {
    fake.calls().contains(&Call::Close(id.to_string()))
}

#[test]
fn the_popup_is_a_live_view_over_the_covered_page_and_no_tab() {
    let (mut s, fake, seen) = one();
    let g = ask(&mut s, &seen, "t1", OTHER, true).expect("a popup");
    assert_eq!(order(&s), ["t1"]);
    assert!(visible(&fake, &g) && !visible(&fake, "t1"));
    let card = glance_card(rect(800), 1.0).unwrap();
    assert_eq!(fake.probe(&g).unwrap().bounds, card);
    let shown = s.glance_shown().expect("drawn");
    assert_eq!((shown.card.x, shown.card.y), (card.x, card.y - 36));
    // The field speaks for the popup's site, and nothing of it is saved.
    assert_eq!(s.view().address, "http://two.example/x");
    assert_eq!(s.session().tabs.len(), 1);
    assert_eq!(s.window_of(&g), Some(MAIN_WINDOW));
    assert_eq!(s.close_glance(), vec![UiAct::FocusPage]);
    drain(&mut s, &seen);
    assert!(closed(&fake, &g) && visible(&fake, "t1"));
    assert!(s.glance().is_none() && s.page_of(&g).is_none());
    assert_eq!(s.view().address, A);
}

#[test]
fn a_pinned_tab_alone_opens_a_popup_by_its_links_to_another_site() {
    let (mut s, fake, seen) = one();
    // Not pinned: the request is a new window's, a new tab. The page it came from stays.
    assert_eq!(ask(&mut s, &seen, "t1", OTHER, false), None);
    assert_eq!(s.tabs().len(), 2);
    assert!(!fake.calls().iter().any(|c| matches!(c, Call::Navigate(..))));
    s.pick("t1");
    drain(&mut s, &seen);
    s.toggle_pin("t1");
    assert!(fake.calls().contains(&Call::LinkGlance("t1".into(), true)));
    // Its own site opens no popup either.
    assert_eq!(
        ask(&mut s, &seen, "t1", "http://www.one.example/b", false),
        None
    );
    s.pick("t1");
    drain(&mut s, &seen);
    assert!(ask(&mut s, &seen, "t1", OTHER, false).is_some());
    s.close_glance();
    s.toggle_pin("t1");
    assert!(fake.calls().contains(&Call::LinkGlance("t1".into(), false)));
}

#[test]
fn only_a_web_address_of_a_page_on_show_opens_one() {
    let (mut s, _fake, seen) = one();
    s.new_tab("http://one.example/b", Place::End, true);
    drain(&mut s, &seen);
    assert_eq!(ask(&mut s, &seen, "t1", OTHER, true), None, "a tab behind");
    assert_eq!(ask(&mut s, &seen, "t2", "javascript:alert(1)", true), None);
    assert_eq!(ask(&mut s, &seen, "t2", "file:///c:/x", true), None);
}

#[test]
fn links_and_new_windows_of_the_popup_stay_in_it() {
    let (mut s, fake, seen) = one();
    let g = ask(&mut s, &seen, "t1", OTHER, true).unwrap();
    for e in [
        WebEvent::Glance {
            tab: g.clone(),
            url: "http://three.example/".into(),
            asked: true,
        },
        WebEvent::NewTab {
            tab: g.clone(),
            url: "http://four.example/".into(),
            behind: false,
            link: false,
            ask: None,
        },
    ] {
        s.on_event(e);
    }
    for u in ["http://three.example/", "http://four.example/"] {
        assert!(fake.calls().contains(&Call::Navigate(g.clone(), u.into())));
    }
    assert_eq!(order(&s), ["t1"]);
    assert_eq!(s.glance().unwrap().0, g);
}

#[test]
fn open_as_tab_keeps_the_view_and_its_page() {
    let (mut s, fake, seen) = one();
    let g = ask(&mut s, &seen, "t1", OTHER, true).unwrap();
    let before = fake.calls().len();
    s.keep_glance(false);
    drain(&mut s, &seen);
    assert_eq!(order(&s), ["t1".to_string(), g.clone()]);
    assert_eq!(s.active(), Some(g.as_str()));
    assert!(visible(&fake, &g) && !visible(&fake, "t1"));
    assert_eq!(fake.probe(&g).unwrap().bounds, rect(800));
    assert!(s.glance().is_none());
    // Nothing made, loaded or closed again.
    assert!(!fake.calls()[before..].iter().any(|c| matches!(
        c,
        Call::Open { .. } | Call::Navigate(..) | Call::Close(_) | Call::Go(..)
    )));
    assert_eq!(s.session().tabs.len(), 2);
}

#[test]
fn open_in_split_puts_it_beside_its_page_but_not_beside_a_pinned_one() {
    let (mut s, fake, seen) = one();
    let g = ask(&mut s, &seen, "t1", OTHER, true).unwrap();
    assert!(s.glance_can_split());
    s.keep_glance(true);
    drain(&mut s, &seen);
    assert!(visible(&fake, &g) && visible(&fake, "t1"));
    assert_eq!(s.panes().len(), 2);
    assert_eq!(s.active(), Some(g.as_str()));

    let (mut s, fake, seen) = one();
    s.toggle_pin("t1");
    let g = ask(&mut s, &seen, "t1", OTHER, true).unwrap();
    assert!(!s.glance_can_split());
    assert!(s.keep_glance(true).is_empty());
    assert_eq!(s.glance().unwrap().0, g);
    assert!(!closed(&fake, &g));
}

#[test]
fn another_tab_in_front_or_its_tab_closed_ends_it() {
    let (mut s, fake, seen) = one();
    s.new_tab("http://one.example/b", Place::End, true);
    drain(&mut s, &seen);
    loaded_all(&mut s);
    let g = ask(&mut s, &seen, "t2", OTHER, true).unwrap();
    s.pick("t1");
    drain(&mut s, &seen);
    assert!(s.glance().is_none() && closed(&fake, &g) && visible(&fake, "t1"));
    let g = ask(&mut s, &seen, "t1", OTHER, true).unwrap();
    s.close_tab("t1");
    drain(&mut s, &seen);
    assert!(s.glance().is_none() && closed(&fake, &g));
    let g = ask(&mut s, &seen, "t2", OTHER, true).unwrap();
    s.new_blank_tab();
    assert!(s.glance().is_none() && closed(&fake, &g));
}

#[test]
fn the_keys_speak_for_the_popup() {
    let (mut s, fake, seen) = one();
    let g = ask(&mut s, &seen, "t1", OTHER, true).unwrap();
    key(&mut s, ctrl(u32::from(b'R')));
    assert!(fake.calls().contains(&Call::Go(g.clone(), Nav::Reload)));
    assert!(!fake.calls().contains(&Call::Go("t1".into(), Nav::Reload)));
    assert!(key(&mut s, ctrl(u32::from(b'F'))).is_empty());
    assert!(s.glance().is_some());
    assert_eq!(
        key(&mut s, Key::new(vk::ESCAPE, false, false, false)),
        vec![UiAct::LeaveGlance]
    );
    s.leave_glance();
    assert!(!visible(&fake, &g));
    assert!(s.glance_shown().unwrap().leaving);
    // Ctrl+W closes the popup, never the tab under it.
    key(&mut s, ctrl(u32::from(b'W')));
    assert!(s.glance().is_none() && closed(&fake, &g));
    assert_eq!(order(&s), ["t1"]);
}

#[test]
fn a_permission_of_the_popup_is_asked_with_its_own_origin() {
    let (mut s, fake, seen) = one();
    let g = ask(&mut s, &seen, "t1", OTHER, true).unwrap();
    s.on_event(WebEvent::Permission {
        tab: g,
        id: 4,
        kind: fb_web::PermissionKind::Location,
        origin: "http://two.example".into(),
    });
    let drawer = s.view().perm_drawer;
    assert!(drawer.open && drawer.site.contains("two.example"));
    s.close_glance();
    assert!(fake.calls().contains(&Call::Permission(4, false)));
}

#[test]
fn a_link_that_is_a_file_leaves_no_empty_card_and_keeps_its_download() {
    let dir = tempfile::tempdir().unwrap();
    let (mut s, fake, seen) = shell_with(Some(dir.path().into()));
    s.open(A, rect(800));
    drain(&mut s, &seen);
    let g = ask(&mut s, &seen, "t1", "http://two.example/f.zip", true).unwrap();
    s.on_event(WebEvent::Download {
        tab: g.clone(),
        id: 1,
        file: "f.zip".into(),
        host: "two.example".into(),
        url: "http://two.example/f.zip".into(),
    });
    assert!(s.glance().is_none());
    assert!(!closed(&fake, &g), "the download's view waits for it");
    s.on_event(WebEvent::DownloadProgress {
        id: 1,
        received: 3,
        total: Some(3),
        state: fb_web::DownloadState::Done,
    });
    assert!(closed(&fake, &g));
}

/// A sign-in in a popup ends itself when the server says so: the person may be typing elsewhere by then.
#[test]
fn a_popup_that_ends_itself_leaves_the_keys() {
    let (mut s, _fake, seen) = one();
    let id = ask(&mut s, &seen, "t1", "https://other.example/in", true).unwrap();
    let acts = s.on_event(WebEvent::Note {
        tab: id,
        note: fb_web::WebNote::new(fb_web::NoteKind::CloseIgnored, "", ""),
    });
    assert_eq!(acts, [UiAct::KeysIfFree]);
    assert!(s.glance().is_none());
}

#[test]
fn the_site_icons_speak_for_the_popup_not_the_page_under_it() {
    let (mut s, _fake, seen) = one();
    s.on_event(WebEvent::Permission {
        tab: "t1".into(),
        id: 1,
        kind: fb_web::PermissionKind::Location,
        origin: "http://one.example".into(),
    });
    s.permission_choose(1);
    assert!(!s.view().site_perms.is_empty(), "the page's own icon");
    ask(&mut s, &seen, "t1", OTHER, true).unwrap();
    assert!(
        s.view().site_perms.is_empty(),
        "not on another site's popup"
    );
    s.close_glance();
    assert!(!s.view().site_perms.is_empty());
}

#[test]
fn in_full_screen_escape_is_left_to_the_popups_page() {
    let (mut s, _fake, seen) = one();
    let g = ask(&mut s, &seen, "t1", OTHER, true).unwrap();
    assert!(s.glance_keys.get());
    s.on_event(WebEvent::FullScreen {
        tab: g.clone(),
        on: true,
    });
    assert!(!s.glance_keys.get());
    // Alt+V does nothing here, not even end it.
    s.on_key(&Key::new(vk::V, false, false, true), false);
    assert_eq!(s.page_full(), Some(g.as_str()));
    s.on_event(WebEvent::FullScreen { tab: g, on: false });
    assert!(s.glance_keys.get());
}

#[test]
fn a_window_closed_takes_its_popup_and_a_popups_downloading_view() {
    let dir = tempfile::tempdir().unwrap();
    let (mut s, fake, seen) = shell_with(Some(dir.path().into()));
    s.open(A, rect(800));
    drain(&mut s, &seen);
    let w = s.new_window(false).expect("a second window");
    assert!(s.select(w));
    s.place(rect(800));
    s.new_tab("http://one.example/b", Place::End, true);
    drain(&mut s, &seen);
    let tab = s.active().unwrap().to_string();
    let file = ask(&mut s, &seen, &tab, "http://two.example/f.zip", true).unwrap();
    s.on_event(WebEvent::Download {
        tab: file.clone(),
        id: 1,
        file: "f.zip".into(),
        host: "two.example".into(),
        url: "http://two.example/f.zip".into(),
    });
    let open = ask(&mut s, &seen, &tab, OTHER, true).unwrap();
    assert!(!closed(&fake, &file));
    assert!(s.close_window(w));
    assert!(closed(&fake, &file) && closed(&fake, &open));
    assert!(s.glance().is_none() && s.glance_lingering.is_empty());
}

#[test]
fn a_quit_with_a_popup_up_saves_only_the_tabs() {
    let (mut s, _fake, seen) = one();
    ask(&mut s, &seen, "t1", OTHER, true).unwrap();
    let saved = s.session();
    assert_eq!(saved.tabs.len(), 1);
    assert_eq!(saved.tabs[0].url, A);
}

#[test]
fn a_pinned_tabs_popup_kept_as_a_tab_is_not_pinned() {
    let (mut s, _fake, seen) = one();
    s.new_tab("http://one.example/b", Place::End, true);
    drain(&mut s, &seen);
    s.toggle_pin("t1");
    s.toggle_pin("t2");
    s.pick("t1");
    drain(&mut s, &seen);
    let g = ask(&mut s, &seen, "t1", OTHER, false).unwrap();
    s.keep_glance(false);
    assert_eq!(order(&s), ["t1".to_string(), "t2".to_string(), g.clone()]);
    assert!(s.tabs().get(&g).is_some_and(|t| !t.pinned));
}

#[test]
fn a_page_area_too_small_for_a_card_opens_a_tab() {
    let (mut s, _fake, seen) = one();
    s.place(PhysRect {
        x: 0,
        y: 36,
        w: 300,
        h: 150,
    });
    assert_eq!(ask(&mut s, &seen, "t1", OTHER, true), None);
    assert_eq!(s.tabs().len(), 2);
}

#[test]
fn the_card_and_its_buttons_stay_inside_the_page_area() {
    for scale in [1.0f32, 1.25, 1.5, 2.0] {
        for (w, h) in [(400, 300), (640, 420), (1280, 800), (3840, 2000)] {
            let k = |v: i32| (f64::from(v) * f64::from(scale)).round() as i32;
            let area = PhysRect {
                x: 10,
                y: 40,
                w: k(w),
                h: k(h),
            };
            let c = glance_card(area, scale).expect("a card");
            assert!(c.x > area.x && c.y > area.y && c.bottom() < area.bottom());
            // The buttons: 8 px past the card, 32 px wide, three of them.
            assert!(
                c.right() + k(8) + k(32) <= area.right(),
                "{w}x{h} at {scale}"
            );
            assert!(c.y + k(112) <= area.bottom(), "{w}x{h} at {scale}");
        }
        let tiny = PhysRect {
            x: 0,
            y: 0,
            w: 100,
            h: 100,
        };
        assert!(glance_card(tiny, scale).is_none());
    }
}

#[test]
fn the_popups_video_covers_the_window_and_escape_in_the_window_ends_it_first() {
    let (mut s, _fake, seen) = one();
    let g = ask(&mut s, &seen, "t1", OTHER, true).unwrap();
    s.on_event(WebEvent::FullScreen {
        tab: g.clone(),
        on: true,
    });
    assert_eq!(s.page_full(), Some(g.as_str()));
    let esc = Key::new(fb_tabs::keymap::vk::ESCAPE, false, false, false);
    assert_eq!(s.on_key(&esc, false), vec![UiAct::FocusPage]);
    assert_eq!(s.page_full(), None);
    assert!(s.glance().is_some(), "the popup stays");
    assert_eq!(s.on_key(&esc, false), vec![UiAct::LeaveGlance]);
}

#[test]
fn a_popup_over_a_page_in_full_screen_ends_it() {
    let (mut s, _fake, seen) = one();
    s.on_event(WebEvent::FullScreen {
        tab: "t1".into(),
        on: true,
    });
    assert_eq!(s.page_full(), Some("t1"));
    ask(&mut s, &seen, "t1", OTHER, true).expect("a popup");
    assert_eq!(s.page_full(), None);
}
