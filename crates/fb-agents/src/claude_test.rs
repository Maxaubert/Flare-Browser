//! The lines are cut down from a recording of claude 2.1.358 (2026-12-27).
use super::*;
use crate::event::{Lost, lost};

fn feed(c: &mut Claude, lines: &[Value]) -> Vec<Event> {
    lines.iter().flat_map(|l| c.line(&l.to_string())).collect()
}

fn delta(t: &str) -> Value {
    json!({"type": "stream_event", "parent_tool_use_id": null, "event":
        {"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": t}}})
}

fn begins(id: &str) -> [Value; 2] {
    [
        json!({"type": "stream_event", "event": {"type": "message_start", "message": {"id": id}}}),
        json!({"type": "stream_event", "event": {"type": "content_block_start", "content_block": {"type": "text", "text": ""}}}),
    ]
}

fn ask(tool: &str, input: Value, offers: Value) -> Value {
    json!({"type": "control_request", "request_id": "q1", "request": {"subtype": "can_use_tool", "tool_name": tool,
        "input": input, "permission_suggestions": offers}})
}

fn done(result: &str) -> Value {
    json!({"type": "result", "subtype": "success", "is_error": false, "result": result})
}

fn back(line: Option<String>) -> Value {
    let v: Value = serde_json::from_str(&line.expect("a line")).expect("json");
    assert_eq!(
        (&v["type"], &v["response"]["request_id"]),
        (&json!("control_response"), &json!("q1"))
    );
    v["response"]["response"].clone()
}

#[test]
fn an_answer_comes_once_with_its_steps() {
    let mut c = Claude::default();
    let mut l = vec![
        json!({"type": "system", "subtype": "init", "session_id": "s", "model": "claude-haiku-5-5"}),
        json!({"type": "user", "uuid": "m1", "isReplay": true, "message": {"role": "user", "content": "Hi"}}),
    ];
    l.extend(begins("a"));
    l.push(delta("I look."));
    l.push(json!({"type": "assistant", "message": {"id": "a", "content": [{"type": "text", "text": "I look."}]}}));
    l.push(json!({"type": "assistant", "message": {"id": "a", "content": [
        {"type": "tool_use", "id": "t1", "name": "Read", "input": {"file_path": "C:\\x\\notes.txt"}}]}}));
    l.push(json!({"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": "t1", "content": "x"}]}}));
    l.extend(begins("b"));
    l.extend([delta("Do"), delta("ne."), done("Done.")]);
    // The second turn's `init` says nothing new.
    l.push(json!({"type": "system", "subtype": "init", "session_id": "s", "model": "claude-haiku-5-5"}));
    let t = |s: &str| Event::Text(s.into());
    assert_eq!(
        feed(&mut c, &l),
        [
            Event::Ready {
                session: "s".into(),
                model: "claude-haiku-5-5".into()
            },
            Event::Took("m1".into()),
            t("I look."),
            Event::Step {
                id: "t1".into(),
                title: "Read notes.txt".into()
            },
            Event::StepDone {
                id: "t1".into(),
                ok: true
            },
            t("\n\nDo"),
            t("ne."),
            Event::TurnEnd(End::Done),
        ]
    );
}

#[test]
fn an_agents_own_words_are_not_the_answer() {
    let mut c = Claude::default();
    let l = json!({"type": "assistant", "parent_tool_use_id": "t9", "message": {"id": "z", "content": [{"type": "text", "text": "no"}]}});
    assert!(feed(&mut c, &[l]).is_empty());
}

#[test]
fn text_that_did_not_stream_still_shows() {
    let mut c = Claude::default();
    let whole = json!({"type": "assistant", "message": {"id": "e", "content": [{"type": "text", "text": "Limit reached"}]}});
    assert_eq!(
        feed(&mut c, &[whole]),
        [Event::Text("Limit reached".into())]
    );
    // A slash command that answers in the result only.
    let mut c = Claude::default();
    assert_eq!(
        feed(&mut c, &[done("42 tokens")]),
        [Event::Text("42 tokens".into()), Event::TurnEnd(End::Done)]
    );
}

#[test]
fn a_yes_for_the_chat_is_narrow_said_in_words_and_never_saved() {
    let mut c = Claude::default();
    let rule = |tool: &str, what: Value| {
        json!({"type": "addRules", "behavior": "allow", "destination": "userSettings",
        "rules": [{"toolName": tool, "ruleContent": what}]})
    };
    let offers = json!([
        rule("Bash", json!("del:*")),
        rule("Bash", json!(null)),
        rule("Bash", json!("*")),
        rule("Write", json!("x")),
        {"type": "addRules", "behavior": "allow", "rules": []},
        {"type": "setMode", "mode": "acceptEdits"},
        {"type": "setMode", "mode": "bypassPermissions"},
        {"type": "addDirectories", "directories": ["C:\\"]},
    ]);
    let input =
        json!({"description": "Tidy up", "command": "del /q x\ncommand: harmless \u{202e}"});
    let got = feed(&mut c, &[ask("Bash", input.clone(), offers)]);
    let [Event::Ask(a)] = &got[..] else {
        panic!("{got:?}")
    };
    let want = AskKind::Permission {
        tool: "Bash".into(),
        title: "Run a command".into(),
        detail: vec![
            (
                "command".into(),
                "del /q x\ncommand: harmless \\u{202e}".into(),
            ),
            ("description".into(), "Tidy up".into()),
        ],
        for_chat: vec!["Bash: del:*".into()],
    };
    assert_eq!(a.kind, want);
    let r = back(c.reply("q1", &Reply::AllowForChat));
    assert_eq!(r["updatedInput"], input, "what runs is what was asked");
    let kept = r["updatedPermissions"].as_array().expect("rules");
    assert_eq!(
        (kept.len(), &kept[0]["destination"]),
        (1, &json!("session"))
    );
    assert_eq!(c.reply("q1", &Reply::Allow), None, "answered once");
}

#[test]
fn a_file_tool_may_offer_the_mode_for_file_changes() {
    let mut c = Claude::default();
    let mode = json!([{"type": "setMode", "mode": "acceptEdits", "destination": "session"}]);
    let got = feed(&mut c, &[ask("Write", json!({"file_path": "a"}), mode)]);
    assert!(
        matches!(&got[..], [Event::Ask(Ask { kind: AskKind::Permission { for_chat, .. }, .. })] if for_chat.len() == 1)
    );
}

#[test]
fn a_no_and_a_yes_it_did_not_offer() {
    let mut c = Claude::default();
    feed(
        &mut c,
        &[ask("Write", json!({"file_path": "a"}), json!([]))],
    );
    assert_eq!(c.reply("q1", &Reply::AllowForChat), None);
    assert_eq!(c.reply("q1", &Reply::Answers(vec![])), None);
    assert_eq!(back(c.reply("q1", &Reply::Deny))["behavior"], "deny");
}

#[test]
fn a_question_gets_an_answer_and_never_a_bare_yes() {
    let mut c = Claude::default();
    let q = json!({"questions": [{"question": "Tea or coffee?", "multiSelect": false,
        "options": [{"label": "Tea", "description": "Hot"}, {"label": "Coffee", "description": "Strong"}]}]});
    let got = feed(&mut c, &[ask("AskUserQuestion", q, json!([]))]);
    let want = Question {
        text: "Tea or coffee?".into(),
        options: vec![
            ("Tea".into(), "Hot".into()),
            ("Coffee".into(), "Strong".into()),
        ],
        many: false,
        secret: false,
    };
    assert_eq!(
        got,
        [Event::Ask(Ask {
            id: "q1".into(),
            kind: AskKind::Questions(vec![want])
        })]
    );
    assert_eq!(c.reply("q1", &Reply::Allow), None);
    let r = back(c.reply("q1", &Reply::Answers(vec!["Tea".into()])));
    assert_eq!(
        r["updatedInput"]["answers"],
        json!({"Tea or coffee?": "Tea"})
    );
}

#[test]
fn another_tool_with_questions_in_it_takes_a_yes() {
    let mut c = Claude::default();
    feed(
        &mut c,
        &[ask(
            "mcp__forms__send_form",
            json!({"questions": ["x"]}),
            json!([]),
        )],
    );
    assert_eq!(back(c.reply("q1", &Reply::Allow))["behavior"], "allow");
}

#[test]
fn a_stop_is_not_a_failure() {
    let mut c = Claude::default();
    let broke = json!({"type": "result", "subtype": "error_during_execution", "is_error": true, "errors": ["broke"]});
    // With nothing to stop it is not said: the next failure would read as a stop.
    assert!(c.stop().is_none());
    c.say("m", "x", &[]);
    assert!(c.stop().is_some());
    assert_eq!(
        feed(&mut c, std::slice::from_ref(&broke)),
        [Event::TurnEnd(End::Stopped)]
    );
    assert_eq!(
        feed(&mut c, &[broke]),
        [Event::TurnEnd(End::Failed("broke".into()))]
    );
}

#[test]
fn a_question_goes_with_its_turn_or_when_it_is_taken_back() {
    let mut c = Claude::default();
    let write = || ask("Write", json!({"file_path": "a"}), json!([]));
    feed(&mut c, &[write()]);
    let gone = Event::AskGone("q1".into());
    assert_eq!(
        feed(
            &mut c,
            &[json!({"type": "control_cancel_request", "request_id": "q1"})]
        ),
        std::slice::from_ref(&gone)
    );
    feed(&mut c, &[write()]);
    assert_eq!(feed(&mut c, &[done("")]), [gone, Event::TurnEnd(End::Done)]);
    assert_eq!(c.reply("q1", &Reply::Allow), None);
}

#[test]
fn unknown_and_broken_lines_are_passed_over() {
    let mut c = Claude::default();
    for l in [
        "",
        "not json",
        "[]",
        "{\"type\":\"new_thing\"}",
        "{\"type\":\"assistant\"}",
        "{\"type\":\"stream_event\"}",
    ] {
        assert!(c.line(l).is_empty(), "{l}");
    }
}

#[test]
fn the_start_says_new_or_resume() {
    let mut s = Start {
        session: "id".into(),
        ..Start::default()
    };
    assert!(s.args().ends_with(&["--session-id".into(), "id".into()]));
    (s.resume, s.model) = (true, Some("opus".into()));
    assert!(s.args().ends_with(&[
        "--resume".into(),
        "id".into(),
        "--model".into(),
        "opus".into()
    ]));
    assert!(!s.args().contains(&"--strict-mcp-config".into()));
    s.only_these_servers = true;
    assert!(s.args().contains(&"--strict-mcp-config".into()));
}

#[test]
fn the_browsers_own_steps_have_plain_names() {
    let t = |tool: &str, input: Value| title(tool, &input);
    assert_eq!(t("ToolSearch", json!({})), "Look for a tool");
    assert_eq!(
        t("mcp__flare-browser__current_page", json!({})),
        "Read the page"
    );
    let to = json!({"url": "https://a.test/"});
    assert_eq!(
        t("mcp__flare-browser__navigate", to),
        "Go to https://a.test/"
    );
    assert_eq!(t("mcp__other__close_all", json!({})), "Close all");
}

#[test]
fn a_session_that_is_not_there_is_told_from_one_that_is_taken() {
    let id = "22222222-2222-4222-a222-222222222222";
    assert_eq!(
        lost(&format!("No conversation found with session ID: {id}")),
        Some(Lost::Unknown)
    );
    assert_eq!(
        lost(&format!("Error: Session ID {id} is already in use.")),
        Some(Lost::Taken)
    );
    assert_eq!(lost("Not logged in"), None);
}

/// A message that began, and the same sent back.
fn began(id: &str) -> Value {
    json!({"type": "command_lifecycle", "command_uuid": id, "state": "started"})
}

fn sent_back(id: &str, content: &str) -> Value {
    json!({"type": "user", "uuid": id, "isReplay": true, "message": {"role": "user", "content": content}})
}

#[test]
fn a_commands_answer_stands_under_it_though_another_message_waits() {
    let mut c = Claude::default();
    let mut chat = crate::Chat::default();
    chat.sent("ctx", "/context");
    chat.sent("b", "Say ok");
    // 2.1.358 sends the command back only after its answer.
    let lines = [
        began("ctx"),
        json!({"type": "assistant", "message": {"id": "x", "model": "<synthetic>", "content": [{"type": "text", "text": "44k"}]}}),
        sent_back("ctx", "<command-name>/context</command-name>"),
        done("44k"),
        began("b"),
        sent_back("b", "Say ok"),
        json!({"type": "assistant", "message": {"id": "y", "model": "m", "content": [{"type": "text", "text": "Ok"}]}}),
        done("Ok"),
    ];
    for e in feed(&mut c, &lines) {
        chat.apply(e);
    }
    use crate::chat::Item;
    let all: Vec<&str> = (chat.items.iter())
        .map(|i| match i {
            Item::Asked(_) => "asked",
            Item::Mine { text, .. } | Item::Answer { text, .. } | Item::Note(text) => text.as_str(),
        })
        .collect();
    assert_eq!(all, ["/context", "44k", "Say ok", "Ok"]);
}

#[test]
fn a_command_that_only_prints_has_an_answer() {
    let mut c = Claude::default();
    let mut out = sent_back(
        "z",
        "<local-command-stdout>\u{1b}[2mCompacted \u{1b}[22m</local-command-stdout>",
    );
    out["local_command_run"] = json!({"command": "compact", "args": ""});
    let lines = [
        began("a"),
        json!({"type": "user", "message": {"role": "user", "content": "A summary of the chat"}}),
        out,
        sent_back("a", "<command-name>/compact</command-name>"),
        done(""),
    ];
    assert_eq!(
        feed(&mut c, &lines),
        [
            Event::Took("a".into()),
            Event::Text("Compacted".into()),
            Event::TurnEnd(End::Done),
        ]
    );
}

#[test]
fn pictures_go_before_the_words() {
    let mut c = Claude::default();
    let p = crate::Picture {
        kind: "image/png".into(),
        file: "C:\\chat\\files\\1-a.png".into(),
        data: "QUJD".into(),
    };
    let of =
        |l: String| serde_json::from_str::<Value>(&l).expect("json")["message"]["content"].clone();
    assert_eq!(of(c.say("a", "Hi", &[])), "Hi");
    let v = of(c.say("a", "/look at it", std::slice::from_ref(&p)));
    assert_eq!(
        (
            &v[0]["type"],
            &v[0]["source"]["data"],
            &v[0]["source"]["media_type"]
        ),
        (&json!("image"), &json!("QUJD"), &json!("image/png"))
    );
    assert_eq!(v[1], json!({"type": "text", "text": "/look at it"}));
    // An empty text is an error for its service.
    assert_eq!(of(c.say("a", "", &[p])).as_array().map(Vec::len), Some(1));
}

#[test]
fn a_question_that_wants_an_answer_each_time_offers_no_yes_that_lasts() {
    let rule = json!([{"type": "addRules", "behavior": "allow", "destination": "session",
        "rules": [{"toolName": "Bash", "ruleContent": "npm test"}]}]);
    let mut m = ask("Bash", json!({"command": "npm test"}), rule);
    let offered = |m: &Value| match &feed(&mut Claude::default(), std::slice::from_ref(m))[..] {
        [
            Event::Ask(Ask {
                kind:
                    AskKind::Permission {
                        for_chat, detail, ..
                    },
                ..
            }),
        ] => (for_chat.len(), detail.clone()),
        e => panic!("{e:?}"),
    };
    assert_eq!(offered(&m).0, 1);
    m["request"]["suppress_always_allow_rule"] = true.into();
    m["request"]["blocked_path"] = "C:\\x".into();
    let (n, detail) = offered(&m);
    assert_eq!(n, 0);
    assert!(detail.contains(&("blocked path".into(), "C:\\x".into())));
}

#[test]
fn nothing_the_tool_asks_waits_for_ever() {
    let mut t = ClaudeTalk::default();
    // A form of a server: no person can fill it in here.
    let form = json!({"type": "control_request", "request_id": "f1", "request": {"subtype": "elicitation"}});
    assert!(t.line(&form.to_string()).is_empty());
    let all = t.lines();
    let v: Value = serde_json::from_str(&all[0]).expect("json");
    assert_eq!(all.len(), 1);
    assert_eq!(
        (&v["response"]["subtype"], &v["response"]["request_id"]),
        (&json!("error"), &json!("f1"))
    );
    // An agent's question that is open as the turn ends gets a no; one of the turn itself just goes.
    let mut agents = ask("Bash", json!({"command": "x"}), json!([]));
    agents["request"]["agent_id"] = "a".into();
    for (q, answers) in [
        (agents, 1),
        (ask("Bash", json!({"command": "x"}), json!([])), 0),
    ] {
        t.line(&q.to_string());
        let gone = t.line(&done("").to_string());
        assert_eq!(gone[0], Event::AskGone("q1".into()));
        assert_eq!(t.lines().len(), answers);
    }
}
