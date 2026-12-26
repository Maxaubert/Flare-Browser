//! Tests of `shell/zoom.rs`: each site's zoom on its pages, and F11's full screen.

use super::*;
use crate::site_zoom::SiteZoom;

const OTHER: &str = "http://127.0.0.2:1/x";

/// Two tabs of one site and one of another, in front.
fn three_sites() -> (Shell, FakeWeb, Seen) {
    let (s, fake, seen) = shell();
    let mut s = s.with_zoom(SiteZoom::default());
    s.open("http://127.0.0.1:1/a", rect(800));
    s.new_tab("http://127.0.0.1:1/b", Place::End, true);
    s.new_tab(OTHER, Place::End, true);
    drain(&mut s, &seen);
    for (tab, url) in [
        ("t1", "http://127.0.0.1:1/a"),
        ("t2", "http://127.0.0.1:1/b"),
        ("t3", OTHER),
    ] {
        s.on_event(loaded_in(tab, url));
    }
    s.take_zoom_save();
    (s, fake, seen)
}

fn percent(fake: &FakeWeb, tab: &str) -> u32 {
    fake.probe(tab).expect("a view").zoom_milli / 10
}

fn f11() -> Key {
    Key::new(vk::F11, false, false, false)
}

#[test]
fn a_zoom_key_changes_every_page_of_the_site_and_no_other() {
    let (mut s, fake, _seen) = three_sites();
    s.pick("t1");
    s.on_key(&ctrl(vk::OEM_PLUS), false);
    s.on_key(&ctrl(vk::OEM_PLUS), false);
    assert_eq!(
        ["t1", "t2", "t3"].map(|t| percent(&fake, t)),
        [125, 125, 100]
    );
    assert_eq!(s.view().zoom, Some(125));
    let saved = s.take_zoom_save().expect("something to save");
    assert_eq!(saved["sites"]["http://127.0.0.1:1"], 125);
    assert!(s.take_zoom_save().is_none(), "once");
    s.pick("t3");
    assert_eq!(s.view().zoom, None);
    s.on_key(&ctrl(vk::OEM_MINUS), false);
    assert_eq!(percent(&fake, "t3"), 90);
    assert_eq!(percent(&fake, "t1"), 125);
    // A page of the site opened later starts with it.
    s.new_tab("http://127.0.0.1:1/late", Place::End, true);
    let id = s.active().unwrap().to_string();
    assert_eq!(percent(&fake, &id), 125);
    s.on_key(&ctrl(u32::from(b'0')), false);
    assert_eq!(percent(&fake, "t1"), 100);
    assert_eq!(s.view().zoom, None);
}

#[test]
fn the_wheel_is_kept_for_the_site_and_not_sent_back_to_its_page() {
    let (mut s, fake, _seen) = three_sites();
    let calls = |f: &FakeWeb| f.calls().len();
    let zoom = |s: &mut Shell, url: &str, percent: u16| {
        s.on_event(WebEvent::Zoom {
            tab: "t1".into(),
            url: url.into(),
            percent,
        });
    };
    let before = calls(&fake);
    zoom(&mut s, "http://127.0.0.1:1/a", 110);
    assert_eq!(percent(&fake, "t2"), 110);
    assert_eq!(percent(&fake, "t1"), 100, "the engine did that one itself");
    assert_eq!(calls(&fake), before + 1);
    assert!(s.take_zoom_save().is_some());
    // Again the same: nothing to do.
    zoom(&mut s, "http://127.0.0.1:1/a", 110);
    assert_eq!(calls(&fake), before + 1);
    assert!(s.take_zoom_save().is_none());
}

#[test]
fn a_page_with_no_site_zooms_and_goes_back_by_key() {
    let (s, fake, seen) = web_ntp_shell();
    let mut s = s.with_zoom(SiteZoom::default());
    s.set_default_zoom(150);
    let blank = on_ntp_page(&mut s, &seen, &fake);
    s.take_zoom_save();
    assert_eq!((percent(&fake, &blank), s.view().zoom), (100, None));
    // The wheel: the engine zoomed the page already.
    s.on_event(WebEvent::Zoom {
        tab: blank.clone(),
        url: crate::ntp_page::URL.into(),
        percent: 125,
    });
    assert_eq!(s.view().zoom, Some(125));
    assert!((s.shown_zoom() - 1.25).abs() < 1e-9, "the AI's pointer");
    s.on_key(&ctrl(vk::OEM_PLUS), false);
    assert_eq!(percent(&fake, &blank), 150);
    assert_eq!(s.take_zoom_save().expect("saved")["other"], 150);
    // Its own 100 %, not the default of the sites, which are left alone.
    s.on_key(&ctrl(u32::from(b'0')), false);
    assert_eq!((percent(&fake, &blank), s.view().zoom), (100, None));
    assert_eq!(percent(&fake, "t1"), 150);
}

#[test]
fn a_zoom_that_changes_nothing_is_not_saved_and_not_sent() {
    let (mut s, fake, _seen) = three_sites();
    s.pick("t1");
    for _ in 0..20 {
        s.on_key(&ctrl(vk::OEM_PLUS), true);
    }
    assert_eq!(percent(&fake, "t1"), 500);
    s.take_zoom_save();
    s.take_said();
    let before = fake.calls().len();
    s.on_key(&ctrl(vk::OEM_PLUS), true);
    assert!(s.take_zoom_save().is_none());
    assert_eq!(fake.calls().len(), before);
    // The end of the range is still said.
    assert_eq!(s.take_said(), Some(Said::Zoom(500)));
    s.zoom_reset();
    assert!(s.take_zoom_save().is_some());
    s.zoom_reset();
    s.set_default_zoom(100);
    assert!(s.take_zoom_save().is_none());
}

/// An editor may zoom its own canvas: these keys go to the page, and the engine zooms if the page lets them be.
#[test]
fn the_page_has_the_zoom_keys_first() {
    let (mut s, fake, _seen) = three_sites();
    s.take_keys();
    s.view();
    let filter = fake.state.borrow().filter.clone().expect("a filter");
    let takes = |vk: u32, ctrl: bool| {
        filter(&fb_web::KeyPress {
            vk,
            scan: 0,
            extended: false,
            ctrl,
            shift: false,
            alt: false,
            down: true,
            repeat: false,
            overlay: false,
        })
    };
    for k in [vk::OEM_PLUS, vk::ADD, vk::OEM_MINUS, vk::KEY_0, vk::NUMPAD0] {
        assert!(!takes(k, true), "{k:#x}");
    }
    assert!(takes(vk::F11, false) && takes(vk::T, true));
    // The engine's reset goes to the zoom the app gave the page: at another one the app's own does it.
    let wheel = |s: &mut Shell, percent: u16| {
        s.on_event(WebEvent::Zoom {
            tab: "t3".into(),
            url: OTHER.into(),
            percent,
        });
        s.view();
    };
    wheel(&mut s, 125);
    assert!(takes(vk::KEY_0, true) && !takes(vk::OEM_PLUS, true));
    wheel(&mut s, 100);
    assert!(takes(vk::KEY_0, true), "the page began at another");
    s.on_event(WebEvent::Url {
        tab: "t3".into(),
        url: OTHER.into(),
    });
    s.view();
    assert!(!takes(vk::KEY_0, true), "a new page, at the default");
    s.on_key(&ctrl(vk::OEM_PLUS), false);
    s.view();
    assert!(takes(vk::KEY_0, true));
    s.on_key(&ctrl(vk::KEY_0), false);
    s.view();
    assert!(!takes(vk::KEY_0, true));
}

/// After a delete from the history the sites it no longer holds lose their zoom, as their icons go, but for the sites
/// that are open.
#[test]
fn a_cleared_history_forgets_the_zooms_but_of_the_sites_kept() {
    let (mut s, fake, _seen) = three_sites();
    s.pick("t1");
    s.on_key(&ctrl(vk::OEM_PLUS), false);
    s.pick("t3");
    s.on_key(&ctrl(vk::OEM_MINUS), false);
    s.take_zoom_save();
    s.forget_zooms(&["127.0.0.2".to_string()].into());
    assert!(s.take_zoom_save().is_none());
    assert_eq!(
        ["t1", "t2", "t3"].map(|t| percent(&fake, t)),
        [110, 110, 90]
    );
    // Closed.
    s.close_tab("t1");
    s.close_tab("t2");
    s.forget_zooms(&["127.0.0.1".to_string()].into());
    assert!(s.take_zoom_save().is_none());
    s.forget_zooms(&["127.0.0.2".to_string()].into());
    let saved = s.take_zoom_save().expect("something to save");
    assert_eq!(
        saved["sites"],
        serde_json::json!({"http://127.0.0.2:1": 90})
    );
}

/// A bookmark or a pin gone asks about the history too, for the icons: the zooms are not its business.
#[test]
fn a_bookmark_removed_takes_no_zoom_away() {
    for lost in [false, true] {
        let (mut s, _fake, _seen) = three_sites();
        answer_bookmarks(&mut s, Vec::new());
        s.pick("t1");
        s.on_key(&ctrl(vk::OEM_PLUS), false);
        s.close_tab("t1");
        s.close_tab("t2");
        s.take_zoom_save();
        assert_eq!(s.toggle_star(), Some(true));
        assert_eq!(s.toggle_star(), Some(false));
        let (token, read) = last_read(&mut s);
        assert!(matches!(read, Read::Visited { .. }));
        s.on_store(
            token,
            if lost {
                Answer::Failed("disk full".into())
            } else {
                Answer::Visited(Vec::new())
            },
        );
        let left = s.take_remaining().expect("an answer");
        assert!(!left.cut, "the window drops icons only");
    }
}

#[test]
fn a_bookmark_by_its_key_is_said() {
    let (mut s, _fake, _seen) = three_sites();
    s.on_key(&f11(), false);
    s.take_said();
    answer_bookmarks(&mut s, Vec::new());
    s.on_key(&ctrl(u32::from(b'D')), false);
    assert_eq!(s.take_said(), Some(Said::Bookmark(true)));
    s.on_key(&ctrl(u32::from(b'D')), false);
    assert_eq!(s.take_said(), Some(Said::Bookmark(false)));
    assert_eq!(s.take_said(), None);
}

#[test]
fn the_default_zoom_reaches_the_sites_not_zoomed_by_hand() {
    let (mut s, fake, _seen) = three_sites();
    s.pick("t1");
    s.on_key(&ctrl(vk::OEM_PLUS), false);
    s.set_default_zoom(150);
    assert_eq!(percent(&fake, "t1"), 110);
    assert_eq!(percent(&fake, "t3"), 150);
    assert_eq!(s.view().zoom, Some(110));
    s.zoom_reset();
    assert_eq!(percent(&fake, "t2"), 150);
    assert_eq!(s.view().zoom, None);
}

#[test]
fn a_suspended_page_takes_its_zoom_when_it_shows() {
    let (mut s, fake, _seen) = three_sites();
    s.pick("t1");
    s.suspended.insert("t2".into());
    s.on_key(&ctrl(vk::OEM_PLUS), false);
    assert_eq!(percent(&fake, "t2"), 100, "not woken for it");
    s.pick("t2");
    assert_eq!(percent(&fake, "t2"), 110);
}

fn video(s: &mut Shell, on: bool) {
    s.on_event(WebEvent::FullScreen {
        tab: "t3".into(),
        on,
    });
}

#[test]
fn f11_hides_the_bars_and_a_video_inside_it_comes_back_to_it() {
    let (mut s, _fake, _seen) = three_sites();
    let state = |s: &Shell| (s.browser_full(), s.page_full().is_some(), s.bars_hidden());
    s.on_key(&f11(), false);
    assert_eq!(state(&s), (true, false, true));
    // Escape is the page's; another tab, reload and find stay in it.
    let esc = Key::new(vk::ESCAPE, false, false, false);
    s.on_key(&esc, false);
    s.on_key(&ctrl(u32::from(b'F')), false);
    assert!(s.view().find.open, "the find bar opens");
    s.close_find();
    s.pick("t1");
    s.pick("t3");
    assert_eq!(state(&s), (true, false, true));
    // A video in it: Escape goes back to F11's.
    video(&mut s, true);
    assert_eq!(state(&s), (true, true, true));
    s.on_key(&esc, false);
    assert_eq!(state(&s), (true, false, true));
    // F11 over a video: all the way out, from either.
    video(&mut s, true);
    s.on_key(&f11(), false);
    assert_eq!(state(&s), (false, false, false));
    video(&mut s, true);
    s.on_key(&f11(), false);
    assert_eq!(state(&s), (false, false, false));
    s.on_key(&f11(), false);
    s.on_key(&f11(), false);
    assert_eq!(state(&s), (false, false, false));
}

#[test]
fn closing_the_centered_bar_over_f11_does_not_ask_for_the_hidden_field() {
    let (mut s, _fake, _seen) = three_sites();
    s.on_key(&f11(), false);
    s.on_key(&ctrl(vk::T), false);
    s.on_key(&ctrl(vk::L), false);
    assert_eq!(s.omni(), Omni::Open);
    let acts = s.close_omni(true);
    assert!(!acts.contains(&UiAct::FocusAddress), "{acts:?}");
}

/// Audit 2026-12-25: a zoom key closed the centered bar and the quick message bar.
#[test]
fn a_zoom_key_in_a_bar_changes_the_page_behind_it_and_leaves_the_bar() {
    for quick in [false, true] {
        let (mut s, fake, seen) = three_sites();
        if quick {
            s.open_quick();
        } else {
            s.open_omni();
        }
        drain(&mut s, &seen);
        for (key, want) in [
            (vk::OEM_PLUS, 110),
            (vk::OEM_MINUS, 100),
            (vk::OEM_MINUS, 90),
            (u32::from(b'0'), 100),
        ] {
            assert!(s.on_key(&ctrl(key), false).is_empty(), "the keys stay");
            assert_eq!(percent(&fake, "t3"), want);
            assert_eq!(
                (s.quick() == Omni::Open, s.omni() == Omni::Open),
                (quick, !quick)
            );
        }
    }
}
