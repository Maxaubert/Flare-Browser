//! By hand only: a chat with the real Claude Code, Codex or Antigravity of this PC. `real <claude.exe, codex.exe or agy.exe>
//! <empty folder> [an MCP server's script]`. Uses a little of the plan's limit (the small models). Codex's sessions of that
//! folder are deleted at the end, Antigravity's are named (the app's own test `antigravity_forgets_a_real_chat` takes them).

use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use fb_agents::agy::{self, Agy};
use fb_agents::chat::{Item, State};
use fb_agents::claude::{ClaudeTalk, Start};
use fb_agents::codex::{self, Codex};
use fb_agents::run::{Place, Run, Talk, agy_sessions, forget_codex};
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

/// When the person stops the turn.
#[derive(Clone, Copy, PartialEq)]
enum Stop {
    Never,
    /// As soon as the message is sent.
    AtOnce,
    AtText,
    /// In the middle of a command.
    InStep,
}

fn turn(
    c: &mut Chat,
    r: &mut Run,
    rx: &Receiver<Event>,
    stop: Stop,
    answer: impl Fn(&Ask) -> Reply,
) {
    let from = Instant::now();
    let mut first = None;
    let mut stopped = None;
    if stop == Stop::AtOnce && r.stop() {
        stopped = Some(Instant::now());
    }
    while c.state() != State::Idle {
        let e = rx
            .recv_timeout(Duration::from_secs(90))
            .expect("the tool answers");
        if let Event::Ask(a) = &e {
            println!("  asks: {a:?}");
            assert!(r.reply(&a.id, &answer(a)));
            continue;
        }
        if matches!(e, Event::Text(_)) && first.is_none() {
            first = Some(from.elapsed());
        }
        let now = match stop {
            Stop::AtText => matches!(e, Event::Text(_)),
            Stop::InStep => matches!(e, Event::Step { .. }),
            Stop::Never | Stop::AtOnce => false,
        };
        if now && stopped.is_none() {
            // Well into the command.
            if stop == Stop::InStep {
                std::thread::sleep(Duration::from_secs(2));
            }
            assert!(r.stop(), "there is a turn to stop");
            stopped = Some(Instant::now());
        }
        if matches!(e, Event::TurnEnd(_))
            && let Some(t) = stopped
        {
            println!("  STOPPED after {:?}: {e:?}", t.elapsed());
        }
        assert!(!matches!(e, Event::Closed { .. }), "it was ended: {e:?}");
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
    let is_codex = a[1].to_lowercase().contains("codex");
    let is_agy = a[1].to_lowercase().contains("agy");
    let models = if is_agy {
        ["gemini-4-hydrogen-low", "gemini-4-neon-medium"]
    } else if is_codex {
        ["gpt-6-luna", "gpt-6-sol"]
    } else {
        ["haiku", "sonnet"]
    };
    let begin = |start: &Start, session: Option<String>, tx: std::sync::mpsc::Sender<Event>| {
        let (args, talk): (Vec<String>, Box<dyn Talk>) = if is_agy {
            let s = agy::Start {
                model: Some(models[0].into()),
                session,
                folder: a[2].clone(),
                instructions: "Always end an answer with the word PEAR.".into(),
                server: a.get(3).map(|f| agy::Server {
                    name: "fbtest".into(),
                    program: "python".into(),
                    args: vec![f.clone()],
                    env: vec![("FB_TEST_TOKEN".into(), "MARK-TOKEN-7731".into())],
                    allowed: vec!["page_word".into()],
                }),
                client: "example".into(),
            };
            (agy::ARGS.map(String::from).to_vec(), Box::new(Agy::new(s)))
        } else if is_codex {
            let s = codex::Start {
                model: Some(models[0].into()),
                session,
                folder: a[2].clone(),
                client: "example".into(),
                config: serde_json::json!({}),
                ..codex::Start::default()
            };
            (
                codex::ARGS.map(String::from).to_vec(),
                Box::new(Codex::new(s)),
            )
        } else {
            (start.args(), Box::new(ClaudeTalk::default()))
        };
        Run::start(&place, &args, talk, go, move |e| drop(tx.send(e))).expect("starts")
    };
    let (tx, rx) = channel();
    let mut r = begin(&start, None, tx.clone());
    let mut c = Chat::default();
    let say = |c: &mut Chat, r: &mut Run, n: u32, t: &str| {
        println!("{t}");
        let id = id(n);
        c.sent(&id, t);
        assert!(r.say(&id, t, &[]));
    };
    let yes = |a: &Ask| match &a.kind {
        AskKind::Questions(q) => Reply::Answers(q.iter().map(|q| q.options[0].0.clone()).collect()),
        AskKind::Permission { .. } => Reply::Allow,
    };
    say(
        &mut c,
        &mut r,
        1,
        "Write one.txt with the word hi with your tool for files, not a shell, then say done.",
    );
    turn(&mut c, &mut r, &rx, Stop::Never, |_| Reply::AllowForChat);
    say(
        &mut c,
        &mut r,
        2,
        "Write two.txt the same way, then say done.",
    );
    turn(&mut c, &mut r, &rx, Stop::Never, |_| {
        // Codex's yes is for the same file only, Antigravity's for once.
        assert!(is_codex || is_agy, "asked again after a yes for the chat");
        Reply::Allow
    });
    say(
        &mut c,
        &mut r,
        3,
        "I pick tea over coffee. Ask me tea or coffee if you have a tool for questions, else just name my pick.",
    );
    turn(&mut c, &mut r, &rx, Stop::Never, yes);
    r.model(models[1]);
    say(
        &mut c,
        &mut r,
        4,
        "Which model are you? One short sentence.",
    );
    turn(&mut c, &mut r, &rx, Stop::Never, yes);
    r.model(models[0]);
    say(&mut c, &mut r, 5, "Count from 1 to 300 in words.");
    turn(&mut c, &mut r, &rx, Stop::AtText, yes);
    let run =
        |s: u32| format!("Run this command and wait for it: ping -n {s} 127.0.0.1. Then say done.");
    say(&mut c, &mut r, 9, &run(40));
    turn(&mut c, &mut r, &rx, Stop::InStep, yes);
    say(&mut c, &mut r, 10, "Say hi.");
    turn(&mut c, &mut r, &rx, Stop::AtOnce, yes);
    // Seconds with no word from it: it is not taken for one that ended.
    say(&mut c, &mut r, 11, &run(8));
    turn(&mut c, &mut r, &rx, Stop::Never, yes);
    if is_agy {
        // A message into a turn, and the app's own server.
        println!("Two messages, one turn");
        for (n, t) in [
            (7, "Run this command and wait for it: ping -n 5 127.0.0.1"),
            (
                8,
                "MARK-WORD-7731. Also give me the secret word of the page.",
            ),
        ] {
            let id = id(n);
            c.sent(&id, t);
            assert!(r.say(&id, t, &[]));
            std::thread::sleep(Duration::from_secs(4));
        }
        turn(&mut c, &mut r, &rx, Stop::Never, yes);
        let more = rx.recv_timeout(Duration::from_secs(4));
        println!("  after the turn: {more:?}");
    }
    println!("commands: {}, session {}", c.commands.len(), c.session);
    r.finish();
    while !matches!(
        rx.recv_timeout(Duration::from_secs(20)),
        Ok(Event::Closed { .. })
    ) {}
    drop(r);
    start.resume = true;
    let mut r = begin(&start, Some(c.session.clone()), tx);
    say(&mut c, &mut r, 6, "What drink did I pick? One word.");
    turn(&mut c, &mut r, &rx, Stop::Never, yes);
    let answers = c
        .items
        .iter()
        .filter(|i| matches!(i, Item::Answer { .. }))
        .count();
    println!("answers: {answers}, items: {:#?}", c.items);
    assert!(answers >= 6, "an answer to each message");
    drop(r);
    if is_agy {
        let max = Duration::from_secs(60);
        println!("sessions: {:?}", agy_sessions(&place, &place.folder, max));
    }
    if is_codex {
        let max = Duration::from_secs(30);
        println!("deleted: {:?}", forget_codex(&place, &place.folder, max));
        assert_eq!(forget_codex(&place, &place.folder, max), Ok(0));
    }
}
