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
    // Allow always: the engine is told, the answer is saved, the chip says it is on.
    s.permission_choose(1);
    assert_eq!(answered(&fake), [(1, true)]);
    assert!(s.take_store_ops().iter().any(|o| matches!(
        o,
        StoreOp::Write(fb_store::Write::PutPermission(r)) if r.allow && r.kind == "camera"
    )));
    let v = s.view();
    assert!(!v.perm_drawer.open);
    let chip = v.perm_chip.unwrap();
    assert_eq!((chip.text.as_str(), chip.stop), ("Camera allowed", true));
    // The consent store says the camera is open (the poll's answer): in use.
    s.set_capture_source(Box::new(OpenNow));
    s.tick(Instant::now() + Duration::from_secs(2));
    let chip = s.view().perm_chip.unwrap();
    assert_eq!((chip.text.as_str(), chip.in_use), ("Camera in use", true));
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

#[test]
fn stop_reloads_the_page_and_a_tab_with_a_question_or_a_grant_does_not_sleep() {
    use fb_web::PermissionKind::{Camera, Clipboard};
    let (mut s, fake, _) = three();
    s.on_store(PERMISSIONS_TOKEN, fb_store::Answer::Permissions(Vec::new()));
    ask(&mut s, "t2", 1, Clipboard);
    assert!(!s.can_sleep_now("t2"));
    s.pick("t3");
    ask(&mut s, "t3", 2, Camera);
    s.permission_choose(0);
    assert_eq!(answered(&fake), [(2, true)]);
    // Allow once is not saved.
    assert!(
        !s.take_store_ops()
            .iter()
            .any(|o| matches!(o, StoreOp::Write(fb_store::Write::PutPermission(_))))
    );
    s.permission_stop();
    assert!(fake.calls().contains(&Call::Go("t3".into(), Nav::Reload)));
    assert!(s.view().perm_chip.is_none());
    // It is denied what it was stopped from, until it leaves.
    ask(&mut s, "t3", 3, Camera);
    assert!(answered(&fake).contains(&(3, false)));
}
