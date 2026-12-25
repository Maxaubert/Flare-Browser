//! Tests of `shell/media.rs`.

use super::*;
use crate::media_script::Verb;
use crate::shell::media::{ASK_FOR, FAR_LOOK, LOOK, PAUSED_KEEP, QUIET_KEEP, SETTLE};

const SEC: Duration = Duration::from_secs(1);

/// The questions about a player sent so far: the tab, the call's number and what was asked.
fn asks(fake: &FakeWeb) -> Vec<(String, u64, String)> {
    let word = |p: &str| {
        let v: serde_json::Value = serde_json::from_str(p).unwrap();
        let e = v["expression"].as_str().unwrap().to_string();
        e.rsplit_once('\n')
            .unwrap()
            .1
            .trim_start_matches("})")
            .to_string()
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

/// The page answers the last question asked of `tab`.
fn say(s: &mut Shell, fake: &FakeWeb, tab: &str, p: Player) {
    let (_, id, _) = (asks(fake).into_iter().rev())
        .find(|a| a.0 == tab)
        .expect("asked");
    say_to(s, tab, id, p);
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
    assert!(asks(&fake).is_empty());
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
    assert!(asks(&fake).is_empty());
    assert_eq!(card(&s), None);
}

#[test]
fn sound_for_three_seconds_shows_the_card() {
    let (mut s, fake) = pages();
    let t0 = Instant::now();
    sound(&mut s, "t1", true);
    s.tick(t0);
    assert!(s.now_playing().is_none());
    assert!(s.tick(t0 + SETTLE));
    // It shows before the page answered: the title and the way to the tab.
    let c = s.now_playing().expect("a card");
    assert_eq!((c.tab.as_str(), c.site.as_str()), ("t1", "site-a.example"));
    assert!(c.playing && !c.controls && !c.can_float);
    say(&mut s, &fake, "t1", FILM);
    let c = s.now_playing().expect("a card");
    assert!(c.controls && c.can_float && c.playing && !c.floating);
    // Once is enough while it plays on.
    for i in 4..600 {
        s.tick(t0 + i * SEC);
    }
    assert_eq!(asks(&fake).len(), 1);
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
    let said: Vec<String> = asks(&fake).into_iter().skip(1).map(|a| a.2).collect();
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
    let n = asks(&fake).len();
    s.tick(t + PAUSED_KEEP - SEC);
    assert!(s.now_playing().is_some_and(|c| !c.playing && c.controls));
    s.tick(t + PAUSED_KEEP);
    assert_eq!(card(&s), None);
    assert_eq!(asks(&fake).len(), n, "a paused page is left alone");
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
        let n = asks(&fake).len();
        s.tick(t + FAR_LOOK - SEC);
        assert_eq!(asks(&fake).len(), n, "seldom asked");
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
    // Ten minutes with no sound, but the player plays on.
    while now < t + 2 * PAUSED_KEEP {
        let before = asks(&fake).len();
        s.tick(now);
        if asks(&fake).len() > before {
            say(&mut s, &fake, "t1", FILM);
        }
        now += LOOK;
    }
    assert!(s.now_playing().is_some_and(|c| c.playing));
}

#[test]
fn a_page_that_goes_on_to_one_without_a_player_loses_the_card() {
    let (mut s, fake) = pages();
    let t = plays(&mut s, &fake, "t1", FILM, Instant::now());
    let late = {
        s.media_act(MediaAct::Toggle);
        asks(&fake).last().unwrap().1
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
        let before = asks(&fake).len();
        s.tick(now);
        if asks(&fake).len() > before {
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
    let n = asks(&fake).len();
    s.tick(t + 100 * SEC);
    assert_eq!((asks(&fake).len(), card(&s)), (n, None));
}

#[test]
fn the_key_floats_the_front_video_then_the_one_that_plays() {
    let (mut s, fake) = pages();
    plays(&mut s, &fake, "t1", FILM, Instant::now());
    s.on_key(&alt_v(), true);
    assert_eq!(asks(&fake).len(), 1, "a held key asks nothing");
    s.on_key(&alt_v(), false);
    let last = asks(&fake).pop().unwrap();
    assert_eq!((last.0.as_str(), last.2.as_str()), ("t3", "('float', 1)"));
    // The front page has nothing that plays.
    say(&mut s, &fake, "t3", NOTHING);
    let last = asks(&fake).pop().unwrap();
    assert_eq!((last.0.as_str(), last.2.as_str()), ("t1", "('float', 0)"));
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
    let last = asks(&fake).pop().unwrap();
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
    assert_eq!(asks(&fake).pop().unwrap().2, "('float', 1)");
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
    s.media_send(
        "t2",
        Verb::Float {
            only_playing: false,
        },
        t,
        false,
        None,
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
    assert!(asks(&fake).iter().all(|a| !a.2.contains("float")));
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
    assert!(asks(&fake).is_empty());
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
    let two = s.new_window().expect("a second window");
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
    let last = asks(&fake).pop().unwrap();
    assert_eq!((last.0.as_str(), last.2.as_str()), ("t2", "('back', 0)"));
}
