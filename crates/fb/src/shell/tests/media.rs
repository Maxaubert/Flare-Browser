//! Tests of `shell/media.rs`.

use super::*;
use crate::media_script::Verb;
use crate::shell::media::{ASK_FOR, FAR_LOOK, LOOK, PAUSED_KEEP, QUIET_KEEP, SETTLE};

const SEC: Duration = Duration::from_secs(1);

/// The questions about a player sent so far: the tab, the call's number and what was asked.
/// The page's main frame and the app's world in it are answered first.
fn asks(s: &mut Shell, fake: &FakeWeb) -> Vec<(String, u64, String)> {
    for _ in 0..2 {
        for c in fake.calls() {
            let Call::Cdp(_, id, method, _) = c else {
                continue;
            };
            let v = match method.as_str() {
                "Page.getFrameTree" => serde_json::json!({"frameTree": {"frame": {"id": "F1"}}}),
                "Page.createIsolatedWorld" => serde_json::json!({"executionContextId": 7}),
                _ => continue,
            };
            // One that was answered before is no question any more.
            s.media_answer(id, &Ok(v.to_string()));
        }
    }
    let word = |p: &str| {
        let v: serde_json::Value = serde_json::from_str(p).unwrap();
        let e = v["expression"].as_str().unwrap().to_string();
        let call = e.rsplit_once('\n').unwrap().1.trim_start_matches("})");
        format!("{})", call.split_once(", [").unwrap().0)
    };
    (fake.calls().iter())
        .filter_map(|c| match c {
            Call::Cdp(tab, id, _, p) if p.contains("requestPictureInPicture") => {
                Some((tab.clone(), *id, word(p)))
            }
            _ => None,
        })
        .collect()
}

/// A page's player.
#[derive(Clone, Copy)]
struct Player {
    found: bool,
    video: bool,
    paused: bool,
    muted: bool,
    floating: bool,
}

const SONG: Player = Player {
    found: true,
    video: false,
    paused: false,
    muted: false,
    floating: false,
};
const FILM: Player = Player {
    video: true,
    ..SONG
};
const NOTHING: Player = Player {
    found: false,
    paused: true,
    ..SONG
};

/// The page answers the last question asked of `tab`: a video that can float is asked to at once.
fn say(s: &mut Shell, fake: &FakeWeb, tab: &str, p: Player) {
    let mut last = || {
        let all = asks(s, fake).into_iter().rev();
        all.into_iter().find(|a| a.0 == tab).expect("asked")
    };
    let (_, id, what) = last();
    if what.contains("can-float") && p.found {
        let still = Player {
            floating: false,
            ..p
        };
        say_to(s, tab, id, still);
        let (_, id, what) = (asks(s, fake).into_iter().rev())
            .find(|a| a.0 == tab)
            .unwrap();
        assert!(what.contains("('float'"), "{what}");
        say_to(s, tab, id, p);
    } else {
        say_to(s, tab, id, p);
    }
}

fn say_to(s: &mut Shell, tab: &str, id: u64, p: Player) {
    let v = serde_json::json!({"result": {"value": {
        "found": p.found, "video": p.video, "paused": p.paused, "muted": p.muted,
        "floating": p.floating, "skip": p.found, "error": if p.found { "" } else { "none" }}}});
    s.on_event(WebEvent::Cdp {
        tab: tab.into(),
        id,
        result: Ok(v.to_string()),
    });
}

fn sound(s: &mut Shell, tab: &str, playing: bool) {
    s.on_event(WebEvent::Audio {
        tab: tab.into(),
        playing,
    });
}

fn at(s: &mut Shell, tab: &str, url: &str) {
    s.on_event(WebEvent::Url {
        tab: tab.into(),
        url: url.into(),
    });
}

/// Three tabs on web pages, the third in front.
fn pages() -> (Shell, FakeWeb) {
    let (mut s, fake, seen) = three();
    for (t, u) in [("t1", "a"), ("t2", "b"), ("t3", "c")] {
        let url = format!("http://site-{u}.example/");
        at(&mut s, t, &url);
        s.on_event(loaded_in(t, &url));
    }
    drain(&mut s, &seen);
    (s, fake)
}

/// `tab` sounds for long enough at `t0`, its page has the player `p`; the time then.
fn plays(s: &mut Shell, fake: &FakeWeb, tab: &str, p: Player, t0: Instant) -> Instant {
    sound(s, tab, true);
    s.tick(t0);
    let t = t0 + SETTLE;
    s.tick(t);
    say(s, fake, tab, p);
    s.tick(t);
    t
}

fn alt_v() -> Key {
    Key::new(vk::V, false, false, true)
}

fn card(s: &Shell) -> Option<String> {
    s.now_playing().map(|c| c.tab)
}

#[test]
fn a_page_with_no_sound_is_never_asked() {
    let (mut s, fake) = pages();
    let t0 = Instant::now();
    for i in 0..3600 {
        s.tick(t0 + i * SEC);
    }
    assert!(asks(&mut s, &fake).is_empty());
    assert_eq!(s.now_playing(), None);
    assert!(!s.media_answer(77, &Ok("{}".into())), "not a question here");
}

#[test]
fn a_ding_shows_no_card() {
    let (mut s, fake) = pages();
    let t0 = Instant::now();
    sound(&mut s, "t1", true);
    s.tick(t0);
    s.tick(t0 + SEC);
    sound(&mut s, "t1", false);
    s.tick(t0 + 2 * SEC);
    s.tick(t0 + 10 * SEC);
    assert!(asks(&mut s, &fake).is_empty());
    assert_eq!(card(&s), None);
}

#[test]
fn sound_for_three_seconds_shows_the_card() {
    let (mut s, fake) = pages();
    let t0 = Instant::now();
    sound(&mut s, "t1", true);
    s.tick(t0);
    assert!(s.now_playing().is_none());
    // It comes with its buttons, once the page answered.
    assert!(!s.tick(t0 + SETTLE));
    assert!(s.now_playing().is_none());
    say(&mut s, &fake, "t1", FILM);
    assert!(s.tick(t0 + SETTLE));
    let c = s.now_playing().expect("a card");
    assert_eq!((c.tab.as_str(), c.site.as_str()), ("t1", "site-a.example"));
    assert!(c.controls && c.can_float && c.playing && !c.floating);
    // Once is enough while it plays on.
    for i in 4..600 {
        s.tick(t0 + i * SEC);
    }
    assert_eq!(asks(&mut s, &fake).len(), 1);
    // The card's title goes to the tab.
    s.media_act(MediaAct::Jump);
    assert_eq!(s.active(), Some("t1"));
}

#[test]
fn the_buttons_ask_the_player() {
    let (mut s, fake) = pages();
    plays(&mut s, &fake, "t1", SONG, Instant::now());
    s.media_act(MediaAct::Back);
    s.media_act(MediaAct::Forward);
    s.media_act(MediaAct::Toggle);
    let said: Vec<String> = asks(&mut s, &fake)
        .into_iter()
        .skip(1)
        .map(|a| a.2)
        .collect();
    assert_eq!(said, ["('skip', -10)", "('skip', 10)", "('toggle', 0)"]);
    // The button changes with the answer, though the sound is still heard for a moment.
    say(
        &mut s,
        &fake,
        "t1",
        Player {
            paused: true,
            ..SONG
        },
    );
    let c = s.now_playing().expect("a card");
    assert!(!c.playing && c.controls);
    assert!(!c.can_float, "no video");
    assert_eq!(s.active(), Some("t3"), "the front tab stays");
}

#[test]
fn a_pause_keeps_the_card_five_minutes() {
    let (mut s, fake) = pages();
    let t = plays(&mut s, &fake, "t1", SONG, Instant::now()) + SEC;
    sound(&mut s, "t1", false);
    s.tick(t);
    say(
        &mut s,
        &fake,
        "t1",
        Player {
            paused: true,
            ..SONG
        },
    );
    s.tick(t);
    let n = asks(&mut s, &fake).len();
    s.tick(t + PAUSED_KEEP - SEC);
    assert!(s.now_playing().is_some_and(|c| !c.playing && c.controls));
    s.tick(t + PAUSED_KEEP);
    assert_eq!(card(&s), None);
    assert_eq!(asks(&mut s, &fake).len(), n, "a paused page is left alone");
}

/// A player in another site's frame, or none in the page at all: the card only goes to the tab, and leaves soon after
/// the sound.
#[test]
fn a_player_out_of_reach_has_no_buttons() {
    for p in [
        NOTHING,
        Player {
            paused: true,
            ..FILM
        },
    ] {
        let (mut s, fake) = pages();
        let t = plays(&mut s, &fake, "t1", p, Instant::now());
        let c = s.now_playing().expect("a card");
        assert!(c.playing);
        if p.found {
            // The page's own paused video may be the one that was paused a moment ago: asked once more.
            s.tick(t + LOOK);
            say(&mut s, &fake, "t1", p);
        }
        let c = s.now_playing().expect("a card");
        assert!(c.playing && !c.controls && !c.can_float);
        let n = asks(&mut s, &fake).len();
        s.tick(t + FAR_LOOK - SEC);
        assert_eq!(asks(&mut s, &fake).len(), n, "seldom asked");
        let t = t + LOOK + FAR_LOOK;
        sound(&mut s, "t1", false);
        s.tick(t);
        say(&mut s, &fake, "t1", p);
        s.tick(t + QUIET_KEEP - SEC);
        assert!(s.now_playing().is_some_and(|c| !c.playing));
        s.tick(t + QUIET_KEEP);
        assert_eq!(card(&s), None);
    }
}

#[test]
fn a_quiet_passage_is_not_a_pause() {
    let (mut s, fake) = pages();
    let t = plays(&mut s, &fake, "t1", FILM, Instant::now()) + SEC;
    sound(&mut s, "t1", false);
    let mut now = t;
    // Minutes with no sound, but the player plays on.
    while now < t + PAUSED_KEEP {
        let before = asks(&mut s, &fake).len();
        s.tick(now);
        if asks(&mut s, &fake).len() > before {
            say(&mut s, &fake, "t1", FILM);
        }
        assert!(s.now_playing().is_some_and(|c| c.playing));
        now += LOOK;
    }
    // A clip without a sound would go on for ever: nothing heard for that long is nothing that plays.
    s.tick(now);
    assert_eq!(card(&s), None);
    let n = asks(&mut s, &fake).len();
    s.tick(now + 10 * LOOK);
    assert_eq!(asks(&mut s, &fake).len(), n, "and its page is left alone");
    plays(&mut s, &fake, "t1", FILM, now + 20 * LOOK);
    assert_eq!(card(&s).as_deref(), Some("t1"), "heard again");
}

/// The time without sound is not the time of the pause: the card stays its minutes from the pause, or from the end of
/// the float.
#[test]
fn the_card_stays_from_the_pause_on() {
    let still = Player {
        paused: true,
        ..FILM
    };
    // Quiet for four minutes, then paused.
    let (mut s, fake) = pages();
    let t = plays(&mut s, &fake, "t1", FILM, Instant::now()) + SEC;
    sound(&mut s, "t1", false);
    s.tick(t);
    say(&mut s, &fake, "t1", FILM);
    let t = t + PAUSED_KEEP - 60 * SEC;
    s.media_act(MediaAct::Toggle);
    say(&mut s, &fake, "t1", still);
    s.tick(t);
    s.tick(t + PAUSED_KEEP - SEC);
    assert!(card(&s).is_some());
    s.tick(t + PAUSED_KEEP);
    assert_eq!(card(&s), None);
    // Paused in its small window for longer than that, then put back.
    let (mut s, fake) = pages();
    let mut t = plays(&mut s, &fake, "t1", FILM, Instant::now()) + SEC;
    s.media_act(MediaAct::Float);
    let up = Player {
        floating: true,
        ..still
    };
    say(&mut s, &fake, "t1", up);
    sound(&mut s, "t1", false);
    for _ in 0..400 {
        let n = asks(&mut s, &fake).len();
        s.tick(t);
        if asks(&mut s, &fake).len() > n {
            say(&mut s, &fake, "t1", up);
        }
        t += SEC;
    }
    s.on_key(&alt_v(), false);
    say(&mut s, &fake, "t1", still);
    s.tick(t);
    s.tick(t + 60 * SEC);
    assert!(s.now_playing().is_some_and(|c| !c.floating && !c.playing));
    // The person is done with it.
    s.media_act(MediaAct::Dismiss);
    s.tick(t + 61 * SEC);
    assert_eq!(card(&s), None);
}

/// A page that hangs when it is asked first (an alert) has the card without buttons, and is asked again later.
#[test]
fn a_page_that_misses_its_question_is_asked_again() {
    let (mut s, fake) = pages();
    let t0 = Instant::now();
    sound(&mut s, "t1", true);
    for i in 0..=4 {
        s.tick(t0 + i * SEC);
    }
    let c = s.now_playing().expect("a card with no answer");
    assert!(c.playing && !c.controls && !c.can_float);
    let calls = |fake: &FakeWeb| {
        let one = |c: &Call| matches!(c, Call::Cdp(_, _, m, _) if m == "Page.getFrameTree");
        fake.calls().iter().filter(|c| one(c)).count()
    };
    assert_eq!(calls(&fake), 1);
    let t = t0 + SETTLE + ASK_FOR;
    s.tick(t);
    assert_eq!(calls(&fake), 1, "not at once: it may hang for long");
    s.tick(t + FAR_LOOK);
    assert_eq!(calls(&fake), 2);
    say(&mut s, &fake, "t1", FILM);
    assert!(s.now_playing().is_some_and(|c| c.controls));
    s.tick(t + 10 * FAR_LOOK);
    assert_eq!(asks(&mut s, &fake).len(), 1, "then it is as any page");
}

/// The app's world of the page went with a document of before: made anew, and the question asked again, once.
#[test]
fn a_world_that_is_gone_is_made_anew() {
    let (mut s, fake) = pages();
    plays(&mut s, &fake, "t1", FILM, Instant::now());
    s.media_act(MediaAct::Toggle);
    let trees = |fake: &FakeWeb| {
        let one = |c: &Call| matches!(c, Call::Cdp(_, _, m, _) if m == "Page.getFrameTree");
        fake.calls().iter().filter(|c| one(c)).count()
    };
    assert_eq!(trees(&fake), 1, "the world is kept");
    for want in [2, 2] {
        let id = asks(&mut s, &fake).pop().unwrap().1;
        s.on_event(WebEvent::Cdp {
            tab: "t1".into(),
            id,
            result: Err("Cannot find context with specified id".into()),
        });
        assert_eq!(asks(&mut s, &fake).pop().unwrap().2, "('toggle', 0)");
        assert_eq!(trees(&fake), want);
    }
}

/// The click that a float needs goes only to a page that has a video for it.
#[test]
fn a_page_without_a_video_gets_no_click() {
    let (mut s, fake) = pages();
    plays(&mut s, &fake, "t1", FILM, Instant::now());
    s.on_key(&alt_v(), false);
    say(&mut s, &fake, "t3", NOTHING);
    say(&mut s, &fake, "t1", FILM);
    let clicked: Vec<(String, u64)> = (fake.calls().into_iter())
        .filter_map(|c| match c {
            Call::Cdp(tab, id, _, p) if p.contains("\"userGesture\":true") => Some((tab, id)),
            _ => None,
        })
        .collect();
    assert_eq!(clicked.len(), 1);
    assert_eq!(clicked[0].0, "t1");
    // The engine is told that the click is lent, of this call only.
    assert_eq!(fake.state.borrow().clicks, [clicked[0].1]);
}

#[test]
fn a_float_that_fails_is_said() {
    let (mut s, fake) = pages();
    let fails = |s: &mut Shell, fake: &FakeWeb| {
        let id = asks(s, fake).pop().unwrap().1;
        let v = serde_json::json!({"result": {"value": {
            "found": true, "video": true, "paused": false, "muted": false, "floating": false,
            "skip": true, "error": "NotAllowedError"}}});
        s.media_answer(id, &Ok(v.to_string()));
    };
    // Nothing in the front page, and no card.
    s.on_key(&alt_v(), false);
    assert_eq!(s.take_said(), None);
    say(&mut s, &fake, "t3", NOTHING);
    assert_eq!(s.take_said(), Some(Said::CannotFloat));
    assert_eq!(s.take_said(), None);
    // The engine lets it not, by the card's button.
    plays(&mut s, &fake, "t1", FILM, Instant::now());
    s.media_act(MediaAct::Float);
    let id = asks(&mut s, &fake).pop().unwrap().1;
    say_to(&mut s, "t1", id, FILM);
    fails(&mut s, &fake);
    assert_eq!(s.take_said(), Some(Said::CannotFloat));
    // One that floats says nothing.
    s.media_act(MediaAct::Float);
    let up = Player {
        floating: true,
        ..FILM
    };
    say(&mut s, &fake, "t1", up);
    assert_eq!(s.take_said(), None);
    // A page that shows none of the engine's.
    let (mut s, _) = pages();
    s.toggle_settings();
    s.on_key(&alt_v(), false);
    assert_eq!(s.take_said(), Some(Said::CannotFloat));
}

/// The full screen page's own video floats: its full screen ends. Nothing else ends it.
#[test]
fn only_the_full_screen_video_that_floats_ends_it() {
    let (mut s, fake) = pages();
    let full = |s: &mut Shell| {
        s.on_event(WebEvent::FullScreen {
            tab: "t3".into(),
            on: true,
        });
        assert_eq!(s.page_full(), Some("t3"));
    };
    let up = Player {
        floating: true,
        ..FILM
    };
    plays(&mut s, &fake, "t1", FILM, Instant::now());
    full(&mut s);
    // Another tab's video, there and back.
    s.on_key(&alt_v(), false);
    say(&mut s, &fake, "t3", NOTHING);
    say(&mut s, &fake, "t1", up);
    assert!(s.floats("t1"));
    s.on_key(&alt_v(), false);
    say(&mut s, &fake, "t1", FILM);
    assert_eq!(s.page_full(), Some("t3"));
    s.on_key(&alt_v(), false);
    say(&mut s, &fake, "t3", up);
    assert_eq!(s.page_full(), None);
}

#[test]
fn a_page_that_goes_on_to_one_without_a_player_loses_the_card() {
    let (mut s, fake) = pages();
    let t = plays(&mut s, &fake, "t1", FILM, Instant::now());
    let late = {
        s.media_act(MediaAct::Toggle);
        asks(&mut s, &fake).last().unwrap().1
    };
    sound(&mut s, "t1", false);
    at(&mut s, "t1", "http://site-a.example/next");
    // An answer of the page before counts no more.
    say_to(
        &mut s,
        "t1",
        late,
        Player {
            paused: true,
            ..FILM
        },
    );
    assert!(s.now_playing().is_some_and(|c| c.can_float));
    s.tick(t + ASK_FOR);
    say(&mut s, &fake, "t1", NOTHING);
    assert_eq!(card(&s), None);
}

#[test]
fn a_floating_video_never_sleeps() {
    let (s, fake) = pages();
    let mut s = s.with_sleep(SleepConfig {
        on: true,
        suspend_after: 5 * SEC,
        discard_after: 30 * SEC,
        pinned_awake: true,
    });
    // A silent video of the front tab floats by the key: no sound was ever heard.
    s.on_key(&alt_v(), false);
    say(
        &mut s,
        &fake,
        "t3",
        Player {
            muted: true,
            floating: true,
            ..FILM
        },
    );
    assert!(s.now_playing().is_some_and(|c| c.floating && c.tab == "t3"));
    s.pick("t2");
    let mut now = Instant::now();
    for _ in 0..60 {
        now += LOOK;
        let before = asks(&mut s, &fake).len();
        s.tick(now);
        if asks(&mut s, &fake).len() > before {
            // Paused in its small window too.
            say(
                &mut s,
                &fake,
                "t3",
                Player {
                    paused: true,
                    muted: true,
                    floating: true,
                    ..FILM
                },
            );
        }
    }
    assert_eq!(
        s.sleep_level("t1"),
        Level::Discarded,
        "a tab like it sleeps"
    );
    assert_eq!(s.sleep_guard("t3"), Some(fb_tabs::sleep::Guard::Audio));
    // Its window was closed: seen at the next look, and nothing keeps it awake.
    s.tick(now + LOOK);
    say(
        &mut s,
        &fake,
        "t3",
        Player {
            paused: true,
            muted: true,
            ..FILM
        },
    );
    assert_eq!(s.sleep_guard("t3"), None);
    s.tick(now + 2 * LOOK);
    s.tick(now + 2 * LOOK + QUIET_KEEP);
    assert_eq!(card(&s), None);
}

#[test]
fn a_suspended_tab_is_never_asked() {
    let (mut s, fake) = pages();
    let t = plays(&mut s, &fake, "t1", SONG, Instant::now());
    sound(&mut s, "t1", false);
    s.sleeper.suspend_asked("t1");
    s.on_event(WebEvent::Suspended {
        tab: "t1".into(),
        ok: true,
    });
    assert_eq!(s.sleep_level("t1"), Level::Suspended);
    let n = asks(&mut s, &fake).len();
    s.tick(t + 100 * SEC);
    assert_eq!((asks(&mut s, &fake).len(), card(&s)), (n, None));
}

#[test]
fn the_key_floats_the_front_video_then_the_one_that_plays() {
    let (mut s, fake) = pages();
    plays(&mut s, &fake, "t1", FILM, Instant::now());
    s.on_key(&alt_v(), true);
    assert_eq!(asks(&mut s, &fake).len(), 1, "a held key asks nothing");
    s.on_key(&alt_v(), false);
    let last = asks(&mut s, &fake).pop().unwrap();
    assert_eq!(
        (last.0.as_str(), last.2.as_str()),
        ("t3", "('can-float', 1)")
    );
    // The front page has nothing that plays.
    say(&mut s, &fake, "t3", NOTHING);
    let last = asks(&mut s, &fake).pop().unwrap();
    assert_eq!(
        (last.0.as_str(), last.2.as_str()),
        ("t1", "('can-float', 0)")
    );
    say(
        &mut s,
        &fake,
        "t1",
        Player {
            floating: true,
            ..FILM
        },
    );
    assert!(s.now_playing().is_some_and(|c| c.floating));
    assert_eq!(s.active(), Some("t3"), "the front tab stays");
    // Again: back into its page.
    s.on_key(&alt_v(), false);
    let last = asks(&mut s, &fake).pop().unwrap();
    assert_eq!((last.0.as_str(), last.2.as_str()), ("t1", "('back', 0)"));
    say(&mut s, &fake, "t1", FILM);
    assert!(s.now_playing().is_some_and(|c| !c.floating));
    // A small window closed a moment before the key: the key floats it anew.
    s.on_key(&alt_v(), false);
    say(&mut s, &fake, "t3", NOTHING);
    say(
        &mut s,
        &fake,
        "t1",
        Player {
            floating: true,
            ..FILM
        },
    );
    s.on_key(&alt_v(), false);
    say(&mut s, &fake, "t1", NOTHING);
    assert_eq!(asks(&mut s, &fake).pop().unwrap().2, "('can-float', 1)");
}

#[test]
fn a_second_floating_video_ends_the_first() {
    let (mut s, fake) = pages();
    let t = plays(&mut s, &fake, "t1", FILM, Instant::now());
    s.media_act(MediaAct::Float);
    say(
        &mut s,
        &fake,
        "t1",
        Player {
            floating: true,
            ..FILM
        },
    );
    plays(&mut s, &fake, "t2", FILM, t);
    assert_eq!(
        card(&s).as_deref(),
        Some("t1"),
        "the floating one has the card"
    );
    s.media_ask(
        "t2",
        Verb::CanFloat {
            only_playing: false,
        },
        t,
    );
    say(
        &mut s,
        &fake,
        "t2",
        Player {
            floating: true,
            ..FILM
        },
    );
    assert!(s.floats("t2") && !s.floats("t1"));
    assert_eq!(card(&s).as_deref(), Some("t2"));
}

/// Under `--e2e` on the person's own desktop the engine's window would show on the screen.
#[test]
fn a_dry_float_never_reaches_the_engine() {
    let (mut s, fake) = pages();
    s.set_float_real(false);
    plays(&mut s, &fake, "t1", FILM, Instant::now());
    s.on_key(&alt_v(), false);
    s.media_act(MediaAct::Float);
    assert!(asks(&mut s, &fake).iter().all(|a| !a.2.contains("float")));
    assert_eq!(s.media_json()["float_wanted"], "t1");
}

#[test]
fn the_new_tab_page_and_page_tabs_have_no_card() {
    let (mut s, fake) = pages();
    let t0 = Instant::now();
    s.new_blank_tab();
    let blank = s.active().unwrap().to_string();
    sound(&mut s, &blank, true);
    s.tick(t0);
    s.tick(t0 + SETTLE);
    s.toggle_settings();
    s.on_key(&alt_v(), false);
    assert!(asks(&mut s, &fake).is_empty());
    assert_eq!(card(&s), None);
}

#[test]
fn a_closed_or_sleeping_tab_takes_its_card_along() {
    for close in [true, false] {
        let (mut s, fake) = pages();
        plays(&mut s, &fake, "t1", FILM, Instant::now());
        plays(&mut s, &fake, "t2", FILM, Instant::now() + 60 * SEC);
        assert_eq!(card(&s).as_deref(), Some("t2"), "the one that began last");
        if close {
            s.close_tab("t2");
        } else {
            let now = Instant::now();
            s.sleep_now("t2", now);
            s.sleep_tick(now + 60 * SEC);
            assert!(s.is_asleep("t2"));
        }
        assert_eq!(card(&s).as_deref(), Some("t1"));
    }
}

#[test]
fn each_window_shows_its_own_tab() {
    let (mut s, fake) = pages();
    let one = s.win_id;
    let two = s.new_window(false).expect("a second window");
    let t = Instant::now();
    plays(&mut s, &fake, "t1", FILM, t);
    plays(&mut s, &fake, "t2", FILM, t);
    assert!(s.move_tab("t1", two));
    assert!(s.select(one));
    assert_eq!(card(&s).as_deref(), Some("t2"));
    s.media_act(MediaAct::Float);
    say(
        &mut s,
        &fake,
        "t2",
        Player {
            floating: true,
            ..FILM
        },
    );
    // The key of the other window puts it back too.
    assert!(s.select(two));
    assert_eq!(card(&s).as_deref(), Some("t1"));
    s.on_key(&alt_v(), false);
    let last = asks(&mut s, &fake).pop().unwrap();
    assert_eq!((last.0.as_str(), last.2.as_str()), ("t2", "('back', 0)"));
}

/// Closed by hand a moment ago in one window, the key of another floats that window's video, and says there that none
/// can.
#[test]
fn the_key_floats_in_the_window_it_was_pressed_in() {
    let (mut s, fake) = pages();
    let one = s.win_id;
    let two = s.new_window(false).expect("a second window");
    let t = Instant::now();
    plays(&mut s, &fake, "t1", FILM, t);
    plays(&mut s, &fake, "t2", FILM, t);
    assert!(s.move_tab("t1", two));
    assert!(s.select(one));
    s.media_act(MediaAct::Float);
    let up = Player {
        floating: true,
        ..FILM
    };
    say(&mut s, &fake, "t2", up);
    assert!(s.select(two));
    s.on_key(&alt_v(), false);
    // The answer comes as an event of the first window's tab.
    let id = asks(&mut s, &fake).pop().unwrap().1;
    assert!(s.select(one));
    say_to(&mut s, "t2", id, NOTHING);
    assert_eq!(s.win_id, one);
    let last = asks(&mut s, &fake).pop().unwrap();
    assert_eq!(
        (last.0.as_str(), last.2.as_str()),
        ("t1", "('can-float', 0)")
    );
    say(&mut s, &fake, "t1", NOTHING);
    assert_eq!(s.take_said(), None, "not in this window");
    assert!(s.select(two));
    assert_eq!(s.take_said(), Some(Said::CannotFloat));
}
