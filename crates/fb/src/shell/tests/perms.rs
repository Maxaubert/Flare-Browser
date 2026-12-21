//! Tests of `shell/perms.rs`.

use super::*;

#[test]
fn a_click_right_after_the_drawer_shows_a_question_does_not_answer_it() {
    use fb_web::PermissionKind::Camera;
    let (mut s, fake, _) = three();
    s.on_store(PERMISSIONS_TOKEN, fb_store::Answer::Permissions(Vec::new()));
    s.perm_guard = Duration::from_millis(500);
    ask(&mut s, "t3", 1, Camera);
    // Never shown yet: no answer.
    s.permission_choose(1);
    assert!(answered(&fake).is_empty());
    // Shown just now: still no answer.
    let _ = s.view();
    s.permission_choose(1);
    assert!(answered(&fake).is_empty());
    // Shown long enough: the answer goes.
    s.perm_shown
        .set(Some((1, Instant::now() - Duration::from_secs(1))));
    s.permission_choose(1);
    assert_eq!(answered(&fake), [(1, true)]);
}

#[test]
fn a_permission_question_opens_the_drawer_and_the_answer_goes_to_the_engine() {
    use fb_web::PermissionKind::Camera;
    let (mut s, fake, _) = three();
    s.on_store(PERMISSIONS_TOKEN, fb_store::Answer::Permissions(Vec::new()));
    ask(&mut s, "t3", 1, Camera);
    // Nothing is allowed while the person has not picked.
    assert!(answered(&fake).is_empty());
    let v = s.view();
    assert!(v.perm_drawer.open);
    assert_eq!(v.perm_drawer.site, "http://127.0.0.1:1");
    assert_eq!(v.perm_drawer.text, "wants to use your camera.");
    // Allow always: the engine is told, the answer is saved, the address field shows its icon.
    s.permission_choose(1);
    assert_eq!(answered(&fake), [(1, true)]);
    assert!(s.take_store_ops().iter().any(|o| matches!(
        o,
        StoreOp::Write(fb_store::Write::PutPermission(r)) if r.allow && r.kind == "camera"
    )));
    let v = s.view();
    assert!(!v.perm_drawer.open);
    assert_eq!(icons(&s), ["Camera allowed"]);
    // The consent store says the camera is open (the poll's answer): in use.
    s.set_capture_source(Box::new(OpenNow));
    s.tick(Instant::now() + Duration::from_secs(2));
    assert_eq!(icons(&s), ["Camera in use"]);
}

#[test]
fn a_saved_answer_is_used_with_no_drawer_and_nothing_before_it_is_read() {
    use fb_web::PermissionKind::Microphone;
    let (mut s, fake, _) = three();
    ask(&mut s, "t3", 1, Microphone);
    assert!(answered(&fake).is_empty());
    s.on_store(
        PERMISSIONS_TOKEN,
        fb_store::Answer::Permissions(vec![fb_store::PermissionRow {
            origin: ORIGIN.into(),
            kind: "microphone".into(),
            allow: false,
        }]),
    );
    assert_eq!(answered(&fake), [(1, false)]);
    ask(&mut s, "t3", 2, Microphone);
    assert_eq!(answered(&fake), [(1, false), (2, false)]);
    assert!(!s.view().perm_drawer.open);
}

#[test]
fn a_question_ends_with_its_tab_and_with_a_move_to_another_site() {
    use fb_web::PermissionKind::Location;
    let (mut s, fake, _) = three();
    s.on_store(PERMISSIONS_TOKEN, fb_store::Answer::Permissions(Vec::new()));
    ask(&mut s, "t2", 1, Location);
    ask(&mut s, "t3", 2, Location);
    // Only the tab in front shows its question.
    assert!(s.view().perm_drawer.open);
    s.close_tab("t3");
    // The closed tab's question is gone; the tab that came to the front shows its own.
    assert_eq!(s.active(), Some("t2"));
    assert!(s.view().perm_drawer.open);
    s.permission_choose(0);
    assert_eq!(answered(&fake), [(1, true)]);
    ask(&mut s, "t2", 3, Location);
    assert!(s.view().perm_drawer.open);
    // The page went to another site: the question is denied and gone, never left under the old name.
    s.on_event(WebEvent::Url {
        tab: "t2".into(),
        url: "https://elsewhere.example/".into(),
    });
    assert!(answered(&fake).contains(&(3, false)));
    assert!(!s.view().perm_drawer.open);
    // A request from a tab that is gone is denied at once.
    ask(&mut s, "t9", 7, Location);
    assert!(answered(&fake).contains(&(7, false)));
}

fn icons(s: &Shell) -> Vec<String> {
    s.view().site_perms.iter().map(|i| i.label()).collect()
}

#[test]
fn a_tab_with_a_question_or_a_grant_does_not_sleep() {
    use fb_web::PermissionKind::Clipboard;
    let (mut s, _, _) = three();
    s.on_store(PERMISSIONS_TOKEN, fb_store::Answer::Permissions(Vec::new()));
    ask(&mut s, "t2", 1, Clipboard);
    assert!(!s.can_sleep_now("t2"));
}

#[test]
fn the_icons_menu_blocks_and_forgets_and_reloads_a_page_that_held_the_grant() {
    use fb_web::PermissionKind::Camera;
    let (mut s, fake, _) = three();
    s.on_store(PERMISSIONS_TOKEN, fb_store::Answer::Permissions(Vec::new()));
    assert!(icons(&s).is_empty());
    ask(&mut s, "t3", 1, Camera);
    s.permission_choose(0);
    assert_eq!(icons(&s), ["Camera allowed for now"]);
    s.take_store_ops();
    // Allow once: nothing is saved, so "Ask next time" is the marked row.
    s.open_site_menu(0);
    let menu = s.view().site_menu.unwrap();
    assert_eq!(
        menu.items,
        [
            "Camera allowed for now",
            "Allow",
            "Block",
            "Ask next time",
            "Block or Ask reloads page"
        ]
    );
    assert_eq!(menu.glyphs, ["head", "", "", "check", "note"]);
    // The head and the note are not picked.
    s.site_menu_pick(0);
    assert!(s.view().site_menu.is_some());
    s.site_menu_pick(2);
    assert!(s.view().site_menu.is_none());
    assert!(fake.calls().contains(&Call::Go("t3".into(), Nav::Reload)));
    assert_eq!(icons(&s), ["Camera blocked"]);
    assert!(s.take_store_ops().iter().any(|o| matches!(
        o,
        StoreOp::Write(fb_store::Write::PutPermission(r)) if !r.allow && r.kind == "camera"
    )));
    ask(&mut s, "t3", 2, Camera);
    assert!(answered(&fake).contains(&(2, false)));
    // Ask next time: the icon goes and the next request asks.
    s.open_site_menu(0);
    s.site_menu_pick(3);
    assert!(icons(&s).is_empty());
    ask(&mut s, "t3", 3, Camera);
    assert!(s.view().perm_drawer.open);
}

#[test]
fn a_navigation_on_its_way_keeps_the_icons_of_the_page_that_runs() {
    use fb_web::PermissionKind::Camera;
    let (mut s, fake, _) = three();
    s.on_store(PERMISSIONS_TOKEN, fb_store::Answer::Permissions(Vec::new()));
    s.on_event(WebEvent::Url {
        tab: "t3".into(),
        url: format!("{ORIGIN}/c"),
    });
    ask(&mut s, "t3", 1, Camera);
    s.permission_choose(0);
    s.take_store_ops();
    // Typed, not there yet: the old document and its camera still run.
    assert!(s.submit_address("https://next.example/"));
    assert_eq!(icons(&s), ["Camera allowed for now"]);
    s.open_site_menu(0);
    s.site_menu_pick(2);
    assert!(fake.calls().contains(&Call::Go("t3".into(), Nav::Reload)));
    assert!(s.take_store_ops().iter().any(|o| matches!(
        o,
        StoreOp::Write(fb_store::Write::PutPermission(r)) if r.origin == ORIGIN && !r.allow
    )));
}

#[test]
fn the_icons_menu_closes_when_the_page_goes_to_another_site_or_another_tab_comes() {
    use fb_web::PermissionKind::Location;
    let (mut s, _, _) = three();
    s.on_store(PERMISSIONS_TOKEN, fb_store::Answer::Permissions(Vec::new()));
    ask(&mut s, "t3", 1, Location);
    s.permission_choose(1);
    s.open_site_menu(0);
    assert!(s.view().site_menu.is_some());
    s.on_event(WebEvent::Url {
        tab: "t3".into(),
        url: "https://elsewhere.example/".into(),
    });
    assert!(s.view().site_menu.is_none() && icons(&s).is_empty());
    // Back at the site, the menu does not come back unasked.
    s.on_event(WebEvent::Url {
        tab: "t3".into(),
        url: format!("{ORIGIN}/"),
    });
    assert!(s.view().site_menu.is_none() && icons(&s) == ["Location allowed"]);
    s.pick("t2");
    // The saved answer shows on every tab of the site.
    assert_eq!(icons(&s), ["Location allowed"]);
    s.open_site_menu(0);
    s.pick("t1");
    assert!(s.view().site_menu.is_none());
}
