//! Tests of `shell/popup.rs`.

use super::*;
use crate::shell::popup::EXT_WINDOW_WAIT;

#[test]
fn the_popup_opens_once_after_the_page_loads_in_the_corner() {
    let (mut s, fake, seen) = ext_shell(true);
    s.open("http://127.0.0.1:1/page", rect(800));
    drain(&mut s, &seen);
    assert!(fake.view(&Slot::overlay("t1")).is_none());
    s.on_event(loaded("http://127.0.0.1:1/page"));
    let v = fake.view(&Slot::overlay("t1")).expect("the popup view");
    assert_eq!(
        v.url,
        "chrome-extension://abcdefghijklmnopabcdefghijklmnop/popup.html"
    );
    assert_eq!(v.bounds, popup_rect(rect(800)));
    assert!(v.visible);
    drain(&mut s, &seen);
    assert!(s.popup().ready);
    s.on_event(loaded("http://127.0.0.1:1/other"));
    let opens = fake
        .calls()
        .iter()
        .filter(|c| matches!(c, Call::OpenView { .. }))
        .count();
    assert_eq!(opens, 1);
}

#[test]
fn the_popups_events_are_kept_apart_from_the_pages() {
    let (mut s, _, _) = shell();
    s.open("about:blank", rect(100));
    let wrap = |event: WebEvent| WebEvent::View {
        slot: Slot::overlay("t1"),
        event: Box::new(event),
    };
    s.on_event(wrap(WebEvent::Title {
        tab: "t1".into(),
        title: "popup".into(),
    }));
    s.on_event(wrap(loaded("chrome-extension://x/popup.html")));
    assert_eq!(s.popup().title, "popup");
    assert_eq!(s.popup().loaded, 1);
    assert_eq!(s.page().title, "");
    assert_eq!(s.page().loaded, 0);
    s.on_event(wrap(WebEvent::Refused {
        tab: "t1".into(),
        url: "chrome-extension://x/popup.html".into(),
    }));
    assert!(s.popup().failed.as_deref().unwrap().starts_with("refused"));
}

#[test]
fn a_toolbar_popup_is_its_pages_size_in_device_pixels_under_its_button() {
    // Max's screen (PR 17): 225 %, a tall page area. Bitwarden asks 480 x 600 CSS pixels.
    let page = PhysRect {
        x: 0,
        y: 80,
        w: 3000,
        h: 2000,
    };
    let anchor = PhysRect {
        x: 2900,
        y: 10,
        w: 60,
        h: 60,
    };
    let p = popup_place(anchor, page, (480, 600), 2.25);
    assert_eq!((p.rect.w, p.rect.h, p.zoom), (1080, 1350, 1.0));
    // Near the window's right edge: its right edge at the button's, right under the toolbar.
    assert_eq!((p.rect.right(), p.rect.y), (2960, 80));
    // Room to the right: its left edge at the button's.
    let left = popup_place(
        PhysRect {
            x: 400,
            y: 10,
            w: 60,
            h: 60,
        },
        page,
        (480, 600),
        2.25,
    );
    assert_eq!(left.rect.x, 400);
    // A size that is not a whole device pixel is rounded up: the viewport is never below the wish.
    let odd = popup_place(anchor, page, (361, 333), 1.25);
    assert_eq!((odd.rect.w, odd.rect.h), (452, 417));
    // At 100 % the CSS size is the device size.
    let one = popup_place(anchor, page, (480, 600), 1.0);
    assert_eq!((one.rect.w, one.rect.h), (480, 600));
}

#[test]
fn a_popup_taller_than_the_page_area_is_zoomed_out_to_fit_never_cut() {
    let anchor = PhysRect {
        x: 400,
        y: 10,
        w: 60,
        h: 60,
    };
    // 600 CSS pixels at 225 % is 1350 device pixels; the page area under the button has 900.
    let page = PhysRect {
        x: 0,
        y: 80,
        w: 1600,
        h: 900,
    };
    let p = popup_place(anchor, page, (480, 600), 2.25);
    assert!(p.zoom < 1.0, "{p:?}");
    assert!(p.rect.bottom() <= page.bottom() && p.rect.h >= 899, "{p:?}");
    // The page's viewport (CSS pixels) is still its whole wish: box / (scale x zoom).
    let css_h = f64::from(p.rect.h) / (2.25 * p.zoom);
    let css_w = f64::from(p.rect.w) / (2.25 * p.zoom);
    assert!(css_h >= 599.9 && css_w >= 479.9, "{css_w} x {css_h}");
    // Too narrow too: the smaller of the two fits.
    let narrow = popup_place(
        anchor,
        PhysRect {
            x: 0,
            y: 80,
            w: 500,
            h: 300,
        },
        (480, 600),
        2.0,
    );
    assert!(
        narrow.rect.w <= 500 && narrow.rect.bottom() <= 380,
        "{narrow:?}"
    );
    assert!(narrow.zoom >= MIN_POPUP_ZOOM);
    // Never below WebView2's lower limit.
    let tiny = popup_place(
        anchor,
        PhysRect {
            x: 0,
            y: 80,
            w: 20,
            h: 20,
        },
        (800, 600),
        2.0,
    );
    assert_eq!(tiny.zoom, MIN_POPUP_ZOOM);
    assert!(tiny.rect.w <= 20 && tiny.rect.h <= 20);
}

#[test]
fn the_popup_rect_stays_inside_the_page() {
    let r = popup_rect(rect(800));
    assert_eq!((r.w, r.h), (POPUP_W, POPUP_H));
    assert_eq!(r.right(), 800 - POPUP_GAP);
    assert_eq!(r.y, 36 + POPUP_GAP);
    let tiny = popup_rect(PhysRect {
        x: 10,
        y: 10,
        w: 100,
        h: 50,
    });
    assert!(tiny.x >= 10 && tiny.w <= 100 && tiny.h <= 50);
    for h in [0, 5, 50, 300, POPUP_H, POPUP_H + POPUP_GAP - 1] {
        let page = PhysRect {
            x: 0,
            y: 36,
            w: 800,
            h,
        };
        let r = popup_rect(page);
        assert!(r.y >= page.y && r.y + r.h <= page.y + page.h, "{h}: {r:?}");
        assert!(r.x >= page.x && r.right() <= page.right(), "{h}: {r:?}");
    }
    assert_eq!(
        extension_url("abc", "/ui/p.html"),
        "chrome-extension://abc/ui/p.html"
    );
}

#[test]
fn a_download_from_the_popup_is_answered() {
    let dir = tempfile::tempdir().unwrap();
    let saved = Some(dir.path().join("a.zip"));
    for (folder, want) in [(Some(dir.path().to_path_buf()), saved), (None, None)] {
        let (mut s, fake, _) = shell_with(folder);
        s.on_event(WebEvent::View {
            slot: Slot::overlay("t1"),
            event: Box::new(WebEvent::Download {
                tab: "t1".into(),
                id: 5,
                file: "a.zip".into(),
                host: "example.com".into(),
                url: "https://example.com/a.zip".into(),
            }),
        });
        assert!(fake.calls().contains(&Call::Download(5, want.clone())));
    }
}

#[test]
fn the_popup_follows_the_page_area() {
    let (mut s, fake, seen) = ext_shell(true);
    s.open("http://127.0.0.1:1/page", rect(800));
    drain(&mut s, &seen);
    s.place(rect(700));
    assert!(
        !fake
            .calls()
            .iter()
            .any(|c| matches!(c, Call::ViewBounds(..)))
    );
    s.on_event(loaded("http://127.0.0.1:1/page"));
    s.place(rect(640));
    assert!(fake.calls().contains(&Call::ViewBounds(
        Slot::overlay("t1"),
        popup_rect(rect(640))
    )));
    assert_eq!(
        fake.view(&Slot::overlay("t1")).unwrap().bounds,
        popup_rect(rect(640))
    );
}

#[test]
fn a_missing_popup_page_is_its_own_error_and_said_once() {
    let (s, fake, seen) = shell();
    fake.state.borrow_mut().extension = Some(Ok(probe_ext()));
    let mut s = s.with_extension(ExtPlan {
        popup: None,
        ..plan(true)
    });
    s.open("http://127.0.0.1:1/page", rect(800));
    drain(&mut s, &seen);
    s.on_event(loaded("http://127.0.0.1:1/page"));
    assert!(s.ext_state().error.is_none());
    assert_eq!(
        s.ext_state().popup_error.as_deref(),
        Some("the extension has no popup page")
    );
    s.on_event(loaded("http://127.0.0.1:1/other"));
    assert!(fake.view(&Slot::overlay("t1")).is_none());
}

#[test]
fn the_button_opens_its_popup_under_it_and_escape_closes_it() {
    let (mut s, fake, seen) = installed_shell(true);
    s.open("http://127.0.0.1:1/page", rect(800));
    drain(&mut s, &seen);
    assert_eq!(s.exts().buttons().len(), 1);
    let anchor = PhysRect {
        x: 700,
        y: 5,
        w: 26,
        h: 26,
    };
    assert!(s.ext_action(0, anchor).is_empty());
    let v = fake.view(&Slot::overlay("t1")).expect("the popup view");
    assert_eq!(
        v.url,
        "chrome-extension://abcdefghijklmnopabcdefghijklmnop/popup.html"
    );
    // It opens out of sight at the biggest popup's size (PR 17); its place is under its button.
    let def = popup_place(anchor, rect(800), (POPUP_W as u32, POPUP_H as u32), 1.0).rect;
    assert_eq!(v.bounds, waiting_box(1.0, 1.0));
    assert_eq!((v.bounds.w, v.bounds.h), (800, 600));
    assert!(v.bounds.right() <= 0 && v.bounds.bottom() <= 0);
    assert_eq!(def.right(), anchor.right());
    assert_eq!(def.y, rect(800).y);
    // The engine's key hook gives the app Escape from the popup view.
    let esc = fb_web::KeyPress {
        vk: vk::ESCAPE,
        scan: 0,
        extended: false,
        ctrl: false,
        shift: false,
        alt: false,
        down: true,
        repeat: false,
        overlay: true,
    };
    assert!(Shell::popup_takes(&esc));
    let acts = s.on_event(WebEvent::View {
        slot: Slot::overlay("t1"),
        event: Box::new(WebEvent::Key {
            tab: "t1".into(),
            key: esc,
        }),
    });
    assert_eq!(acts, vec![UiAct::FocusPage]);
    assert!(s.ext_popup().is_none());
    assert!(fake.calls().contains(&Call::CloseView(Slot::overlay("t1"))));
    // Escape in the window (the keys stayed there after the click) closes it too; with none open it is not
    // taken.
    s.ext_action(0, anchor);
    assert!(s.ext_popup().is_some());
    assert_eq!(s.escape_popup(), vec![UiAct::FocusPage]);
    assert!(s.ext_popup().is_none());
    assert!(fake.view(&Slot::overlay("t1")).is_none());
    assert!(s.escape_popup().is_empty());
    // Once its view is ready and it shows, the popup takes the keys (the click left them in the page), so Escape
    // reaches the popup's key hook. Before it shows it does not.
    s.ext_action(0, anchor);
    let acts = s.on_event(WebEvent::View {
        slot: Slot::overlay("t1"),
        event: Box::new(WebEvent::Ready { tab: "t1".into() }),
    });
    assert!(acts.is_empty());
    assert!(!s.take_popup_focus());
    s.on_event(WebEvent::View {
        slot: Slot::overlay("t1"),
        event: Box::new(WebEvent::ContentSize {
            tab: "t1".into(),
            w: 300,
            h: 200,
            dpr_milli: 1000,
        }),
    });
    s.on_event(WebEvent::View {
        slot: Slot::overlay("t1"),
        event: Box::new(WebEvent::Loaded {
            tab: "t1".into(),
            url: String::new(),
            ok: true,
            status: "0".into(),
            nav: 1,
        }),
    });
    assert!(s.tick(Instant::now() + POPUP_SETTLE));
    assert!(s.take_popup_focus());
    assert!(!s.take_popup_focus());
    assert_eq!(fake.view(&Slot::overlay("t1")).unwrap().bounds.w, 300);
    s.focus_popup();
    assert!(fake.calls().contains(&Call::FocusView(Slot::overlay("t1"))));
    // A resize moves the buttons: the popup closes rather than hang at the old place.
    s.place(rect(900));
    assert!(s.ext_popup().is_none());
    assert!(fake.view(&Slot::overlay("t1")).is_none());
}

#[test]
fn a_popup_takes_its_pages_size_follows_it_and_shows_once_it_settled() {
    let (mut s, fake, seen) = installed_shell(true);
    let page = PhysRect {
        x: 0,
        y: 80,
        w: 3000,
        h: 2000,
    };
    s.open("http://127.0.0.1:1/page", page);
    drain(&mut s, &seen);
    s.set_ui_scale(2.25);
    let anchor = PhysRect {
        x: 2900,
        y: 10,
        w: 60,
        h: 60,
    };
    let slot = Slot::overlay("t1");
    s.ext_action(0, anchor);
    assert_eq!(fake.view(&slot).unwrap().bounds, waiting_box(2.25, 1.0));
    assert!(s.popup_shown().is_none());
    // Bitwarden's first measure (before its width is set), then its own size a moment later.
    popup_says(&mut s, sized(120, 600));
    popup_says(&mut s, popup_loaded());
    popup_says(&mut s, sized(480, 600));
    let want = popup_place(anchor, page, (480, 600), 2.25).rect;
    // Not yet: it stays out of sight, at the biggest popup's size, until it shows.
    let waiting = fake.view(&slot).unwrap().bounds;
    assert_eq!((waiting.w, waiting.h), (1800, 1350));
    assert!(waiting.right() <= 0 && waiting.bottom() <= 0);
    assert_eq!((want.w, want.h), (1080, 1350));
    // It shows only once the size stayed the same for a moment after the load.
    let t0 = Instant::now();
    assert!(!s.tick(t0));
    assert!(s.tick(t0 + POPUP_SETTLE));
    assert_eq!(fake.view(&slot).unwrap().bounds, want);
    assert_eq!(s.popup_shown(), Some(want));
    // As it shows, its view's corners are rounded as its frame's (by the web backend, on the engine's window).
    let radius = f64::from(fb_win::popup_look::geometry(2.25).0);
    assert!(radius > 0.0);
    assert!(
        fake.calls()
            .contains(&Call::ViewCorners(slot.clone(), radius))
    );
    assert!((fake.view(&slot).unwrap().corners - radius).abs() < 1e-9);
    // A change of the page's size later moves the box at once (it shows already).
    popup_says(&mut s, sized(480, 400));
    let now = popup_place(anchor, page, (480, 400), 2.25).rect;
    assert_eq!(fake.view(&slot).unwrap().bounds, now);
    assert_eq!(s.popup_shown(), Some(now));
    // The same size again changes nothing.
    let calls = fake.calls().len();
    popup_says(&mut s, sized(480, 400));
    assert_eq!(fake.calls().len(), calls);
    assert!(s.popup_log().iter().any(|l| l.starts_with("shown at ")));
    // The window moved: the popup closes (its frame would stay behind).
    s.parent_moved();
    assert!(s.ext_popup().is_none() && s.popup_fit().is_none());
}

#[test]
fn a_popup_too_tall_for_the_page_area_is_zoomed_and_a_silent_one_shows_at_the_default() {
    let (mut s, fake, seen) = installed_shell(true);
    let page = PhysRect {
        x: 0,
        y: 80,
        w: 1600,
        h: 900,
    };
    s.open("http://127.0.0.1:1/page", page);
    drain(&mut s, &seen);
    s.set_ui_scale(2.25);
    let anchor = PhysRect {
        x: 400,
        y: 10,
        w: 60,
        h: 60,
    };
    let slot = Slot::overlay("t1");
    s.ext_action(0, anchor);
    // The default (360 x 480 CSS) does not fit 900 device pixels at 225 % either: zoomed from the start.
    assert!(
        fake.calls()
            .iter()
            .any(|c| matches!(c, Call::ViewZoom(v, z) if *v == slot && *z < 1.0))
    );
    // The zoom is the view's before it is live (the backend keeps it for its first document), and the waiting
    // box is sized for it, so the page's first viewport is 800 x 600 CSS px.
    let first = popup_place(anchor, page, (POPUP_W as u32, POPUP_H as u32), 2.25);
    let v = fake.view(&slot).unwrap();
    assert!((v.zoom - first.zoom).abs() < 1e-9 && first.zoom < 1.0);
    assert_eq!(v.bounds, waiting_box(2.25, first.zoom));
    popup_says(&mut s, sized(480, 600));
    let p = popup_place(anchor, page, (480, 600), 2.25);
    assert!(p.zoom < 1.0);
    assert!((p.zoom - first.zoom).abs() > 1e-9);
    assert!(fake.calls().contains(&Call::ViewZoom(slot.clone(), p.zoom)));
    // Its zoom changed while it waits: the waiting box follows it.
    let v = fake.view(&slot).unwrap();
    assert!((v.zoom - p.zoom).abs() < 1e-9);
    assert_eq!(v.bounds, waiting_box(2.25, p.zoom));
    assert!(p.rect.bottom() <= page.bottom());
    // Sized but its load never told: it shows after the longer wait.
    let t0 = Instant::now();
    assert!(!s.tick(t0 + POPUP_SETTLE));
    assert!(s.tick(t0 + POPUP_SIZED_WAIT));
    assert_eq!(fake.view(&slot).unwrap().bounds, p.rect);
    // A page that says no size at all shows at the default after its wait.
    s.close_ext_popup("test");
    s.ext_action(0, anchor);
    let t0 = Instant::now();
    popup_says(&mut s, popup_loaded());
    assert!(!s.tick(t0 + POPUP_SIZED_WAIT));
    assert!(s.tick(t0 + POPUP_WAIT));
    assert!(fake.view(&slot).unwrap().bounds.right() > 0);
    // It shows at the default box, zoomed for it (the zoom was set as it opened, never changed after).
    let v = fake.view(&slot).unwrap();
    assert_eq!(v.bounds, first.rect);
    assert!((v.zoom - first.zoom).abs() < 1e-9);
    assert!(
        s.popup_log()
            .last()
            .is_some_and(|l| l.contains("said no size")),
        "{:?}",
        s.popup_log()
    );
    // A size for no open popup (the probe's, or late) is dropped.
    s.close_ext_popup("test");
    popup_says(&mut s, sized(200, 200));
    assert!(s.popup_fit().is_none());
}

#[test]
fn a_popup_stays_inside_the_page_and_a_second_click_closes_it() {
    let page = rect(800);
    let left = popup_place(
        PhysRect {
            x: 0,
            y: 5,
            w: 26,
            h: 26,
        },
        page,
        (360, 480),
        1.0,
    )
    .rect;
    assert_eq!(left.x, page.x);
    let small = popup_place(
        PhysRect {
            x: 50,
            y: 5,
            w: 26,
            h: 26,
        },
        PhysRect {
            x: 0,
            y: 36,
            w: 100,
            h: 80,
        },
        (360, 480),
        1.0,
    )
    .rect;
    assert!(
        small.x >= 0 && small.right() <= 100 && small.bottom() <= 116,
        "{small:?}"
    );
    let (mut s, fake, seen) = installed_shell(true);
    s.open("http://127.0.0.1:1/page", rect(800));
    drain(&mut s, &seen);
    s.ext_action(
        0,
        PhysRect {
            x: 700,
            y: 5,
            w: 26,
            h: 26,
        },
    );
    assert!(s.ext_popup().is_some());
    s.ext_action(
        0,
        PhysRect {
            x: 700,
            y: 5,
            w: 26,
            h: 26,
        },
    );
    assert!(s.ext_popup().is_none());
    assert!(fake.view(&Slot::overlay("t1")).is_none());
}

/// A link the popup opens in a new window: its tab comes to the front, the popup that had the keys goes, and the new
/// page takes them.
#[test]
fn a_link_of_the_toolbar_popup_opens_a_tab_that_takes_the_keys() {
    let (mut s, _fake, seen) = installed_shell(true);
    s.open("http://127.0.0.1:1/page", rect(800));
    drain(&mut s, &seen);
    let anchor = PhysRect {
        x: 700,
        y: 5,
        w: 26,
        h: 26,
    };
    s.ext_action(0, anchor);
    drain(&mut s, &seen);
    assert!(s.ext_popup().is_some());
    let acts = s.on_event(WebEvent::View {
        slot: Slot::overlay("t1"),
        event: Box::new(WebEvent::NewTab {
            tab: "t1".into(),
            url: "http://127.0.0.1:1/x".into(),
            behind: false,
            link: false,
            ask: None,
        }),
    });
    assert_eq!(acts, vec![UiAct::FocusPage]);
    assert!(s.ext_popup().is_none());
    assert_eq!(order(&s), ["t1", "t2"]);
    assert_eq!(s.active(), Some("t2"));
    let ready = seen.lock().unwrap().drain(..).collect::<Vec<_>>();
    let acts: Vec<UiAct> = ready.into_iter().flat_map(|e| s.on_event(e)).collect();
    assert_eq!(acts, vec![UiAct::FocusPage]);
}

/// Audit 2026-12-07, finding 18, with the pages as tabs (2026-12-12): a toolbar button pressed with the settings
/// tab in front opens no popup (the tab has no page for it to act on); from the page's tab it opens.
#[test]
fn a_toolbar_popup_opens_from_a_web_tab_only() {
    let (mut s, _fake, seen) = installed_shell(true);
    s.open("http://127.0.0.1:1/page", rect(800));
    drain(&mut s, &seen);
    s.toggle_settings();
    let anchor = PhysRect {
        x: 700,
        y: 5,
        w: 26,
        h: 26,
    };
    s.ext_action(0, anchor);
    assert!(s.ext_popup().is_none());
    assert!(s.popup_log().iter().any(|l| l.contains("Settings tab")));
    s.pick("t1");
    s.ext_action(0, anchor);
    assert!(s.ext_popup().is_some());
    // The next look at the overlays keeps the popup.
    s.follow_overlay(Instant::now());
    assert!(s.ext_popup().is_some(), "{:?}", s.popup_log());
}

#[test]
fn the_popup_log_names_why_a_popup_closed() {
    let (mut s, _, seen) = installed_shell(true);
    s.open("http://127.0.0.1:1/page", rect(800));
    drain(&mut s, &seen);
    let anchor = PhysRect {
        x: 700,
        y: 5,
        w: 26,
        h: 26,
    };
    assert!(s.ext_action(0, anchor).is_empty());
    drain(&mut s, &seen);
    s.toggle_history();
    drain(&mut s, &seen);
    let log = s.popup_log();
    assert!(log[0].starts_with("open chrome-extension://"), "{log:?}");
    // The history tab came to the front (2026-12-12: the pages are tabs).
    assert_eq!(log[1], "close: another tab in front");
}

/// Max's path (PR 16): the pointer rests on the button (its tooltip shows in its own window since PR 23, the page
/// stays live), then the click opens the popup, which stays.
#[test]
fn a_click_after_the_tooltip_opens_the_popup_and_it_stays() {
    let (mut s, _, seen) = installed_shell(true);
    s.open("http://127.0.0.1:1/page", rect(800));
    drain(&mut s, &seen);
    assert_eq!(s.phase(), Phase::Live);
    let anchor = PhysRect {
        x: 700,
        y: 5,
        w: 26,
        h: 26,
    };
    assert!(s.ext_action(0, anchor).is_empty());
    drain(&mut s, &seen);
    assert!(s.ext_popup_open(), "{:?}", s.popup_log());
    assert_eq!(s.popup_log().len(), 1, "{:?}", s.popup_log());
}

#[test]
fn a_window_an_extension_asks_for_shows_once_its_page_is_let_through() {
    let (mut s, fake, seen) = installed_shell(true);
    s.open("http://127.0.0.1:1/page", rect(800));
    drain(&mut s, &seen);
    install_to_bubble(&mut s, &seen);
    let id = s.exts().buttons()[0].id.clone();
    let url = s.exts().popup_url(&id).unwrap() + "?uilocation=popout#/lock";
    let tab = s.active().unwrap().to_string();
    let slot = Slot::overlay(&tab);
    let ask = |s: &mut Shell, url: &str, ask: u64| {
        s.on_event(WebEvent::ExtensionWindow {
            tab: "any".into(),
            url: url.into(),
            ask,
        });
    };
    let loaded = |s: &mut Shell, ok: bool| {
        s.on_event(WebEvent::View {
            slot: Slot::overlay(&tab),
            event: Box::new(WebEvent::Loaded {
                tab: tab.clone(),
                url: String::new(),
                ok,
                status: "0".into(),
                nav: 1,
            }),
        });
    };
    // The view becomes the window that was asked for; it is out of sight, and time alone does not show it.
    ask(&mut s, &url, 7);
    let given = Call::ExtensionWindow(7, Some(tab.clone()));
    assert!(fake.calls().contains(&given));
    assert!(fake.view(&slot).unwrap().bounds.x < 0);
    s.tick(Instant::now() + Duration::from_secs(5));
    assert_eq!(s.popup_shown(), None);
    // The page taking the keys after the click does not end it.
    s.on_event(WebEvent::Focus {
        tab: tab.clone(),
        has: true,
    });
    assert!(s.ext_popup().is_some());
    // The engine stopped its page (a web page had asked): nothing ever shows.
    loaded(&mut s, false);
    assert!(s.ext_popup().is_none() && fake.view(&slot).is_none());
    // The extension's own loads: it shows, inside the page, and a second request leaves it be.
    ask(&mut s, &url, 8);
    loaded(&mut s, true);
    assert!(s.tick(Instant::now()));
    let at = s.popup_shown().unwrap();
    assert!(at.x >= 0 && at.w > 0 && at.right() <= 800, "{at:?}");
    ask(&mut s, &url, 9);
    assert!(fake.calls().contains(&Call::ExtensionWindow(9, None)));
    assert_eq!(s.popup_shown(), Some(at));
    // Its close (`chrome.windows.remove`, `window.close()`) ends it.
    s.on_event(WebEvent::View {
        slot: slot.clone(),
        event: Box::new(WebEvent::Note {
            tab: tab.clone(),
            note: fb_web::WebNote::new(fb_web::NoteKind::CloseIgnored, "", ""),
        }),
    });
    assert!(s.ext_popup().is_none());
    // One whose view fails, or that is asked for again before it shows, does not hold the next one up.
    ask(&mut s, &url, 20);
    s.on_event(WebEvent::View {
        slot: slot.clone(),
        event: Box::new(WebEvent::Failed {
            tab: tab.clone(),
            why: "no".into(),
            missing_runtime: false,
        }),
    });
    assert!(s.ext_popup().is_none());
    ask(&mut s, &url, 21);
    ask(&mut s, &url, 22);
    let given = Call::ExtensionWindow(22, Some(tab.clone()));
    assert!(fake.calls().contains(&given));
    // The toolbar button opens its popup then, at once.
    s.ext_action(0, rect(20));
    assert!(s.popup_fit().is_some_and(|f| !f.window));
    s.close_ext_popup("test");
    // Asked for in the link popup: that stays, with what is typed in it.
    s.on_event(WebEvent::Glance {
        tab: tab.clone(),
        url: "http://127.0.0.1:1/login".into(),
        asked: true,
    });
    drain(&mut s, &seen);
    s.glance_arrived();
    ask(&mut s, &url, 23);
    loaded(&mut s, true);
    s.tick(Instant::now());
    s.follow_overlay(Instant::now());
    assert!(s.popup_shown().is_some() && s.glance().is_some());
    s.close_ext_popup("test");
    s.close_glance();
    drain(&mut s, &seen);
    // Another page of the extension opens nothing, nor does one that never loads stay.
    let other = url
        .replace("popup.html", "other.html")
        .replace("popup/index", "other");
    ask(&mut s, &other, 10);
    assert!(fake.calls().contains(&Call::ExtensionWindow(10, None)));
    ask(&mut s, &url, 11);
    s.tick(Instant::now() + EXT_WINDOW_WAIT);
    assert!(s.ext_popup().is_none());
}
