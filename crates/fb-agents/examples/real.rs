//! By hand only: a chat with the real Claude Code of this PC. `real <claude.exe> <empty folder>`. Uses a little of the
//! plan's limit (Haiku, and one short answer by Sonnet).

use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use fb_agents::chat::{Item, State};
use fb_agents::claude::Start;
use fb_agents::run::{Place, Run};
use fb_agents::{Ask, AskKind, Chat, Event, Reply};

/// Lets the held process go (the app does it with its job; an example has none).
#[cfg(windows)]
fn go(pid: u32) -> std::io::Result<()> {
    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn NtResumeProcess(h: isize) -> i32;
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> isize;
        fn CloseHandle(h: isize) -> i32;
    }
    // SAFETY: plain calls with a handle that is opened, checked and closed here.
    unsafe {
        let h = OpenProcess(0x0800, 0, pid);
        if h == 0 {
            return Err(std::io::Error::last_os_error());
        }
        NtResumeProcess(h);
        CloseHandle(h);
    }
    Ok(())
}
#[cfg(not(windows))]
fn go(_: u32) -> std::io::Result<()> {
    Ok(())
}

fn turn(
    c: &mut Chat,
    r: &mut Run,
    rx: &Receiver<Event>,
    stop_early: bool,
    answer: impl Fn(&Ask) -> Reply,
) {
    let from = Instant::now();
    let mut first = None;
    while c.state() != State::Idle {
        let e = rx
            .recv_timeout(Duration::from_secs(60))
            .expect("the tool answers");
        if let Event::Ask(a) = &e {
            println!("  asks: {a:?}");
            assert!(r.reply(&a.id, &answer(a)));
            continue;
        }
        if matches!(e, Event::Text(_)) && first.is_none() {
            first = Some(from.elapsed());
            if stop_early {
                r.stop();
            }
        }
        c.apply(e);
    }
    println!(
        "  {:?}, first text {first:?}, all {:?}",
        c.items.last(),
        from.elapsed()
    );
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let place = Place {
        program: a[1].clone().into(),
        folder: a[2].clone().into(),
        env: std::env::vars()
            .filter(|(k, _)| !k.starts_with("CLAUDE"))
            .collect(),
    };
    let id = |n: u32| {
        let t = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("time");
        format!("{:08x}-0000-4000-8000-{n:012x}", t.as_nanos() as u32)
    };
    let mut start = Start {
        model: Some("haiku".into()),
        session: id(0),
        ..Start::default()
    };
    let (tx, rx) = channel();
    let on = tx.clone();
    let mut r = Run::claude(&place, &start, go, move |e| drop(on.send(e))).expect("starts");
    let mut c = Chat::default();
    let say = |c: &mut Chat, r: &mut Run, n: u32, t: &str| {
        println!("{t}");
        let id = id(n);
        c.sent(&id, t);
        assert!(r.say(&id, t));
    };
    let yes = |a: &Ask| match &a.kind {
        AskKind::Questions(q) => Reply::Answers(q.iter().map(|q| q.options[0].0.clone()).collect()),
        AskKind::Permission { .. } => Reply::Allow,
    };
    say(
        &mut c,
        &mut r,
        1,
        "Write one.txt with the word hi using the Write tool, then say done.",
    );
    turn(&mut c, &mut r, &rx, false, |_| Reply::AllowForChat);
    say(
        &mut c,
        &mut r,
        2,
        "Write two.txt the same way, then say done.",
    );
    turn(&mut c, &mut r, &rx, false, |_| {
        panic!("asked again after a yes for the chat")
    });
    say(
        &mut c,
        &mut r,
        3,
        "Ask me tea or coffee with the AskUserQuestion tool, then name my pick.",
    );
    turn(&mut c, &mut r, &rx, false, yes);
    r.model("sonnet");
    say(
        &mut c,
        &mut r,
        4,
        "Which model are you? One short sentence.",
    );
    turn(&mut c, &mut r, &rx, false, yes);
    r.model("haiku");
    say(&mut c, &mut r, 5, "Count from 1 to 300 in words.");
    turn(&mut c, &mut r, &rx, true, yes);
    println!("commands: {}, session {}", c.commands.len(), c.session);
    r.finish();
    while !matches!(
        rx.recv_timeout(Duration::from_secs(20)),
        Ok(Event::Closed { .. })
    ) {}
    drop(r);
    start.resume = true;
    let mut r = Run::claude(&place, &start, go, move |e| drop(tx.send(e))).expect("starts again");
    say(&mut c, &mut r, 6, "What drink did I pick? One word.");
    turn(&mut c, &mut r, &rx, false, yes);
    let answers = c
        .items
        .iter()
        .filter(|i| matches!(i, Item::Answer { .. }))
        .count();
    assert_eq!(answers, 6, "an answer to each message");
}
