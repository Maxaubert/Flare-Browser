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
    // A page with no site keeps nothing.
    for url in ["about:blank", crate::ntp_page::URL] {
        zoom(&mut s, url, 150);
        assert!(s.take_zoom_save().is_none(), "{url}");
    }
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
