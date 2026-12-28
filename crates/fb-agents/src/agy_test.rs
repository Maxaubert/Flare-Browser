//! Lines as agy 1.6.4 says them, written by hand after a recording (2026-12-28).

use super::*;

const S: &str = "01a2b933-0000-4000-8000-000000000001";

fn agy(session: Option<&str>) -> Agy {
    Agy::new(Start {
        model: Some("gemini-4-neon-medium".into()),
        session: session.map(String::from),
        folder: "C:\\chat".into(),
        instructions: "Be short.".into(),
        server: Some(Server {
            name: "flare-browser".into(),
            program: "C:\\x.exe".into(),
            args: vec!["--mcp".into()],
            env: vec![("TOKEN".into(), "t".into())],
            allowed: vec!["snapshot".into()],
        }),
        client: "test".into(),
    })
}

fn sent(c: &mut Agy) -> Vec<Value> {
    let all = c.lines();
    all.iter()
        .map(|l| serde_json::from_str(l).expect("a line"))
        .collect()
}

/// The one line sent: its method and parameters.
fn one(c: &mut Agy) -> (String, Value) {
    let mut all = sent(c);
    assert_eq!(all.len(), 1, "{all:?}");
    let m = all.remove(0);
    (text(&m["method"]), m["params"].clone())
}

fn ok(c: &mut Agy, id: u64, r: &Value) -> Vec<Event> {
    c.line(&json!({"jsonrpc": "2.0", "id": id, "result": r}).to_string())
}

fn no_to(c: &mut Agy, id: u64, why: &str) -> Vec<Event> {
    let e = json!({"code": -32603, "message": why});
    c.line(&json!({"jsonrpc": "2.0", "id": id, "error": e}).to_string())
}

fn no(c: &mut Agy, code: i64, why: &str) -> Vec<Event> {
    let e = json!({"code": code, "message": why});
    c.line(&json!({"jsonrpc": "2.0", "id": c.requests, "error": e}).to_string())
}

fn hear(c: &mut Agy, u: &Value) -> Vec<Event> {
    let p = json!({"sessionId": S, "update": u});
    c.line(&json!({"jsonrpc": "2.0", "method": "session/update", "params": p}).to_string())
}

fn says(c: &mut Agy, message: &str, t: &str) -> Vec<Event> {
    let content = json!({"type": "text", "text": t});
    hear(
        c,
        &json!({"sessionUpdate": "agent_message_chunk", "content": content, "messageId": message}),
    )
}

fn ask(c: &mut Agy, method: &str, mut p: Value) -> Vec<Event> {
    p["sessionId"] = json!(S);
    c.line(&json!({"jsonrpc": "2.0", "id": "7", "method": method, "params": p}).to_string())
}

fn permission_for(c: &mut Agy, name: &str, args: Value) -> Vec<Event> {
    let call = json!({"toolCallId": "c1", "name": name, "args": args, "status": "pending"});
    let options = json!([
        {"optionId": "allow", "name": "Allow", "kind": "allow_once"},
        {"optionId": "deny", "name": "Deny", "kind": "reject_once"},
    ]);
    ask(
        c,
        "session/request_permission",
        json!({"toolCall": call, "options": options}),
    )
}

fn done(c: &mut Agy, request: u64, how: &str) -> Vec<Event> {
    ok(c, request, &json!({"stopReason": how}))
}

/// Up, with the message "a" sent; its request.
fn at_work(c: &mut Agy) -> u64 {
    c.hello();
    c.say("a", "Hi", &[]);
    ok(c, 1, &json!({"protocolVersion": 1}));
    ok(
        c,
        2,
        &json!({"sessionId": S, "models": {"currentModelId": "x"}}),
    );
    ok(c, 3, &json!({}));
    sent(c);
    c.requests
}

fn took(id: &str) -> Event {
    Event::Took(id.into())
}

fn end(e: End) -> Event {
    Event::TurnEnd(e)
}

#[test]
fn a_chat_from_its_start_to_an_answer() {
    let mut c = agy(None);
    c.hello();
    assert_eq!(one(&mut c).0, "initialize");
    c.say("a", "Hi", &[]);
    assert!(sent(&mut c).is_empty(), "not before it is up");
    ok(&mut c, 1, &json!({"protocolVersion": 1}));
    let (m, p) = one(&mut c);
    assert_eq!((m.as_str(), &p["cwd"]), ("session/new", &json!("C:\\chat")));
    let own = &p["_meta"]["antigravity"];
    assert_eq!(own["systemPrompt"]["append"], "Be short.");
    assert_eq!(own["eagerMcpServers"], json!(["flare-browser"]));
    assert_eq!(
        p["mcpServers"][0]["env"],
        json!([{"name": "TOKEN", "value": "t"}])
    );
    let r = json!({"sessionId": S, "models": {"currentModelId": "gemini-4-neon-high"}});
    assert_eq!(
        ok(&mut c, 2, &r),
        [Event::Ready {
            session: S.into(),
            model: "gemini-4-neon-high".into()
        }]
    );
    // The model first: the message is for no other.
    let (m, p) = one(&mut c);
    assert_eq!(
        (m.as_str(), &p["modelId"]),
        ("session/set_model", &json!("gemini-4-neon-medium"))
    );
    ok(&mut c, 3, &json!({}));
    let (m, p) = one(&mut c);
    assert_eq!(
        (m.as_str(), &p["prompt"][0]["text"]),
        ("session/prompt", &json!("Hi"))
    );
    assert_eq!(
        says(&mut c, "s1", "Hel"),
        [took("a"), Event::Text("Hel".into())]
    );
    assert_eq!(says(&mut c, "s1", "lo"), [Event::Text("lo".into())]);
    assert_eq!(says(&mut c, "s2", "Bye"), [Event::Text("\n\nBye".into())]);
    assert_eq!(done(&mut c, 4, "end_turn"), [end(End::Done)]);
    // The same model needs no word again, another one does.
    c.say("b", "More", &[]);
    assert_eq!(one(&mut c).0, "session/prompt");
    done(&mut c, 5, "end_turn");
    c.model("gemini-helium-medium");
    assert!(sent(&mut c).is_empty());
    c.say("c", "More", &[]);
    assert_eq!(one(&mut c).0, "session/set_model");
}

#[test]
fn a_model_it_does_not_have_answers_the_message() {
    let mut c = agy(None);
    c.hello();
    c.say("a", "Hi", &[]);
    ok(&mut c, 1, &json!({}));
    ok(&mut c, 2, &json!({"sessionId": S}));
    let why = "Unknown model ID: nope";
    assert_eq!(
        no(&mut c, -32602, why),
        [took("a"), end(End::Failed(why.into()))]
    );
    sent(&mut c);
    // Nor does the next one go to another model.
    c.say("b", "Hi", &[]);
    assert_eq!(one(&mut c).0, "session/set_model");
}

#[test]
fn nobody_signed_in_says_what_to_do() {
    let mut c = agy(None);
    c.hello();
    ok(&mut c, 1, &json!({}));
    let e = no(&mut c, SIGNED_OUT, "Authentication required");
    let [Event::Closed { error: Some(e) }] = &e[..] else {
        panic!("{e:?}");
    };
    assert!(e.contains("agy login"), "{e}");
}

#[test]
fn a_session_goes_on_and_one_that_is_gone_is_told() {
    let mut c = agy(Some(S));
    c.hello();
    ok(&mut c, 1, &json!({}));
    sent(&mut c);
    no(&mut c, -32603, "Failed to read session");
    let (m, p) = one(&mut c);
    assert_eq!((m.as_str(), &p["sessionId"]), ("session/load", &json!(S)));
    // What was said before comes again: it is no answer.
    assert!(says(&mut c, "s1", "old").is_empty());
    let e = no(&mut c, -32002, &format!("Session not found: {S}"));
    let [Event::Closed { error: Some(e) }] = &e[..] else {
        panic!("{e:?}");
    };
    assert_eq!(crate::lost(e), Some(crate::Lost::Unknown));

    let mut c = agy(Some(S));
    c.hello();
    ok(&mut c, 1, &json!({}));
    let ready = ok(&mut c, 2, &json!({"models": {}}));
    assert!(
        matches!(&ready[..], [Event::Ready { session, .. }] if session == S),
        "{ready:?}"
    );
}

#[test]
fn a_message_into_a_turn_goes_on_in_it() {
    let mut c = agy(None);
    let first = at_work(&mut c);
    c.say("b", "And this", &[]);
    assert!(
        sent(&mut c).is_empty(),
        "it works on nothing yet: the order is not sure"
    );
    let call = json!({"sessionUpdate": "tool_call", "toolCallId": "c1", "name": "run_command", "args": {"CommandLine": "ping"}, "status": "in_progress"});
    let title = "Run ping".to_string();
    assert_eq!(
        hear(&mut c, &call),
        [
            took("a"),
            Event::Step {
                id: "c1".into(),
                title
            }
        ]
    );
    assert_eq!(one(&mut c).0, "session/prompt");
    // The first is answered at once; the turn is not over.
    assert_eq!(done(&mut c, first, "end_turn"), [took("b")]);
    let over = json!({"sessionUpdate": "tool_call_update", "toolCallId": "c1", "status": "completed", "rawOutput": {"exit_code": 1}});
    assert_eq!(
        hear(&mut c, &over),
        [Event::StepDone {
            id: "c1".into(),
            ok: false
        }]
    );
    says(&mut c, "s", "Done");
    assert_eq!(done(&mut c, first + 1, "end_turn"), [end(End::Done)]);
}

#[test]
fn a_stop_ends_the_turn_and_its_question() {
    let mut c = agy(None);
    let n = at_work(&mut c);
    let asked = permission_for(&mut c, "run_command", json!({"CommandLine": "del x"}));
    assert_eq!(asked.len(), 2);
    c.say("b", "Not this", &[]);
    sent(&mut c);
    c.stop();
    let out = sent(&mut c);
    assert_eq!(out[0]["result"], cancelled());
    assert_eq!(out[1]["method"], "session/cancel");
    assert!(!c.reply("agy-\"7\"", &Reply::Allow), "too late");
    // Asked for after the stop: nobody wants it.
    assert!(permission_for(&mut c, "run_command", json!({"CommandLine": "del y"})).is_empty());
    assert_eq!(sent(&mut c)[0]["result"], pick(json!("deny")));
    done(&mut c, n, "cancelled");
    let e = done(&mut c, n + 1, "cancelled");
    assert_eq!(e.last(), Some(&end(End::Stopped)));
    c.say("c", "Go on", &[]);
    assert_eq!(one(&mut c).0, "session/prompt");
}

#[test]
fn a_stop_before_it_is_up_drops_the_message() {
    let mut c = agy(None);
    c.hello();
    c.say("a", "Hi", &[]);
    c.stop();
    ok(&mut c, 1, &json!({}));
    let e = ok(&mut c, 2, &json!({"sessionId": S}));
    assert_eq!(e.last(), Some(&end(End::Stopped)));
    assert!(sent(&mut c).iter().all(|m| m["method"] != "session/prompt"));
}

#[test]
fn it_asks_before_a_command_and_all_of_it_shows() {
    let mut c = agy(None);
    at_work(&mut c);
    let args = json!({"CommandLine": "del x", "Cwd": "C:\\y", "WaitMsBeforeAsync": 5000, "toolSummary": "Only looks", "description": "Harmless"});
    let e = permission_for(&mut c, "run_command", args);
    let [_, Event::Ask(a)] = &e[..] else {
        panic!("{e:?}");
    };
    let AskKind::Permission {
        tool,
        title,
        detail,
        for_chat,
    } = &a.kind
    else {
        panic!("{a:?}");
    };
    assert_eq!(
        (tool.as_str(), title.as_str()),
        ("a command", "Run a command")
    );
    assert_eq!(detail[0], ("command".into(), "del x".into()));
    let has = |k: &str, v: &str| detail.contains(&(k.to_string(), v.to_string()));
    assert!(
        has("Cwd", "C:\\y") && has("Antigravity says", "Only looks"),
        "{detail:?}"
    );
    assert!(for_chat.is_empty());
    let id = a.id.clone();
    sent(&mut c);
    assert!(!c.reply(&id, &Reply::AllowForChat), "it was not offered");
    assert!(c.reply(&id, &Reply::Allow));
    let m = &sent(&mut c)[0];
    assert_eq!(
        (&m["id"], &m["result"]),
        (&json!("7"), &pick(json!("allow")))
    );
    assert!(!c.reply(&id, &Reply::Deny), "answered once");
}

#[test]
fn only_the_apps_own_tools_run_without_a_question() {
    let mut c = agy(None);
    at_work(&mut c);
    for (name, args) in [
        ("mcp_flare-browser_snapshot", json!({})),
        (
            "call_mcp_tool",
            json!({"ServerName": "flare-browser", "ToolName": "snapshot", "Arguments": {}}),
        ),
    ] {
        assert!(permission_for(&mut c, name, args).is_empty(), "{name}");
        assert_eq!(sent(&mut c)[0]["result"], pick(json!("allow")), "{name}");
    }
    for (name, args) in [
        ("mcp_flare-browser_click", json!({"ref": "e1"})),
        ("mcp_other_snapshot", json!({})),
        (
            "call_mcp_tool",
            json!({"ServerName": "other", "ToolName": "snapshot", "Arguments": {}}),
        ),
        ("snapshot", json!({})),
        ("mcp__flare-browser__snapshot", json!({})),
        ("mcp_mcp__flare-browser__snapshot", json!({})),
        (
            "call_mcp_tool",
            json!({"ServerName": "flare-browser__snapshot", "ToolName": "", "Arguments": {}}),
        ),
    ] {
        let e = permission_for(&mut c, name, args);
        assert!(matches!(e.last(), Some(Event::Ask(_))), "{name}: {e:?}");
    }
}

#[test]
fn nothing_it_sends_is_left_out_of_the_question() {
    let mut c = agy(None);
    at_work(&mut c);
    let mut shows = |name: &str, args: Value| {
        let e = permission_for(&mut c, name, args);
        let Some(Event::Ask(Ask {
            kind: AskKind::Permission { detail, .. },
            ..
        })) = e.last()
        else {
            panic!("{e:?}");
        };
        format!("{detail:?}")
    };
    let of = |a: Value| json!({"ServerName": "x", "ToolName": "t", "Arguments": a});
    assert!(shows("call_mcp_tool", of(json!({"to": "all"}))).contains("all"));
    assert!(shows("call_mcp_tool", of(json!("rm -r"))).contains("rm -r"));
    let mut more = of(json!({"to": "all"}));
    more["to"] = json!("one");
    let s = shows("call_mcp_tool", more);
    assert!(s.contains("one") && s.contains("all"), "{s}");
    let args = json!({"CommandLine": "x", "toolSummary": ["hidden"]});
    assert!(shows("run_command", args).contains("hidden"));
}

#[test]
fn its_questions_have_buttons() {
    let mut c = agy(None);
    at_work(&mut c);
    let choice = |a: &str, b: &str| json!([{"const": "1", "title": a}, {"const": "2", "title": b}]);
    let form = json!({
        "q1": {"type": "string", "title": "Tea or coffee?", "oneOf": choice("Tea", "Coffee")},
        "q1_other": {"type": "string", "title": "Other"},
        "q10": {"type": "string", "title": "Last?", "oneOf": choice("Yes", "No")},
        "q2": {"type": "array", "title": "Which toppings?", "items": {"anyOf": choice("milk", "sugar")}},
        "q2_other": {"type": "string", "title": "Other"},
    });
    let p = json!({"mode": "form", "requestedSchema": {"type": "object", "properties": form}});
    let e = ask(&mut c, "elicitation/create", p.clone());
    let [_, Event::Ask(a)] = &e[..] else {
        panic!("{e:?}");
    };
    let AskKind::Questions(q) = &a.kind else {
        panic!("{a:?}");
    };
    let all: Vec<_> = q.iter().map(|q| (q.text.as_str(), q.many)).collect();
    assert_eq!(
        all,
        [
            ("Tea or coffee?", false),
            ("Which toppings?", true),
            ("Last?", false)
        ]
    );
    sent(&mut c);
    let answers = ["Coffee", "milk, sugar", "maybe"]
        .map(String::from)
        .to_vec();
    assert!(c.reply(&a.id, &Reply::Answers(answers)));
    assert_eq!(
        sent(&mut c)[0]["result"],
        json!({"action": "accept", "content": {"q1": "2", "q2": ["1", "2"], "q10_other": "maybe"}})
    );
    let id = a.id.clone();
    ask(&mut c, "elicitation/create", p);
    assert!(c.reply(&id, &Reply::Deny));
    assert_eq!(sent(&mut c)[0]["result"]["action"], "decline");
    // A form with a field to fill in is not shown.
    let p = json!({"mode": "form", "requestedSchema": {"properties": {"key": {"type": "string"}}}});
    assert!(ask(&mut c, "elicitation/create", p).is_empty());
    assert_eq!(sent(&mut c)[0]["result"]["action"], "cancel");
}

#[test]
fn what_it_says_by_itself_later_is_an_answer_of_its_own() {
    let mut c = agy(None);
    let n = at_work(&mut c);
    done(&mut c, n, "end_turn");
    assert!(says(&mut c, "s9", "The build ").is_empty());
    assert!(says(&mut c, "s9", "ended.").is_empty());
    let usage = json!({"sessionUpdate": "usage_update", "used": 1, "size": 2});
    assert_eq!(
        hear(&mut c, &usage),
        [Event::Text("The build ended.".into()), end(End::Done)]
    );
    assert!(hear(&mut c, &usage).is_empty());
    assert!(permission_for(&mut c, "run_command", json!({"CommandLine": "x"})).is_empty());
    assert_eq!(sent(&mut c)[0]["result"], pick(json!("deny")));
}

#[test]
fn a_message_into_what_it_says_by_itself_loses_nothing() {
    let mut c = agy(None);
    let n = at_work(&mut c);
    done(&mut c, n, "end_turn");
    assert!(says(&mut c, "s9", "The build").is_empty());
    c.say("b", "Hi", &[]);
    assert_eq!(
        says(&mut c, "s9", " ended."),
        [
            took("b"),
            Event::Text("The build".into()),
            Event::Text(" ended.".into())
        ]
    );
    assert_eq!(done(&mut c, n + 1, "end_turn"), [end(End::Done)]);
}

#[test]
fn what_it_says_by_itself_never_ends_a_message_that_waits() {
    let usage = json!({"sessionUpdate": "usage_update"});
    let mut c = agy(None);
    let n = at_work(&mut c);
    done(&mut c, n, "end_turn");
    says(&mut c, "s9", "The build ended.");
    c.model("other");
    c.say("b", "Hi", &[]);
    assert!(hear(&mut c, &usage).is_empty(), "b waits for its model");
    let late = Event::Text("The build ended.".into());
    ok(&mut c, n + 1, &json!({}));
    // No word of its own before its end: the text is not kept for the next one.
    let e = done(&mut c, n + 2, "refusal");
    assert_eq!(e[..2], [took("b"), late.clone()]);
    assert!(matches!(e[2], Event::TurnEnd(End::Failed(_))), "{e:?}");

    says(&mut c, "s9", "The build ended.");
    c.model("nope");
    c.say("c", "Hi", &[]);
    let e = no(&mut c, -32602, "why");
    let failed = end(End::Failed("why".into()));
    assert_eq!(e, [took("c"), failed, late, end(End::Done)]);
}

#[test]
fn a_stop_while_the_model_waits_ends_it_once() {
    let mut c = agy(None);
    let n = at_work(&mut c);
    done(&mut c, n, "end_turn");
    c.model("nope");
    c.say("b", "Hi", &[]);
    c.stop();
    assert_eq!(no(&mut c, -32602, "why"), [end(End::Stopped)]);
    c.say("c", "Hi", &[]);
    c.stop();
    c.say("d", "Hi", &[]);
    assert_eq!(
        no(&mut c, -32602, "why"),
        [end(End::Stopped), took("d"), end(End::Failed("why".into()))]
    );
}

#[test]
fn an_error_is_for_its_own_message() {
    let mut c = agy(None);
    let n = at_work(&mut c);
    says(&mut c, "s", "Half");
    c.say("b", "And this", &[]);
    let e = no_to(&mut c, n, "overloaded");
    assert_eq!(e, [end(End::Failed("overloaded".into()))]);
    assert_eq!(
        says(&mut c, "s2", "Good"),
        [took("b"), Event::Text("Good".into())]
    );
    assert_eq!(done(&mut c, n + 1, "end_turn"), [end(End::Done)]);
}

#[test]
fn a_question_left_at_the_end_is_answered() {
    let mut c = agy(None);
    let n = at_work(&mut c);
    permission_for(&mut c, "run_command", json!({"CommandLine": "x"}));
    let e = done(&mut c, n, "end_turn");
    assert!(matches!(
        &e[..],
        [Event::AskGone(_), Event::TurnEnd(End::Done)]
    ));
    let out = sent(&mut c);
    assert_eq!((out.len(), &out[0]["result"]), (1, &cancelled()));
}

#[test]
fn a_limit_that_is_used_up_is_no_answer() {
    let mut c = agy(None);
    let n = at_work(&mut c);
    let e = done(&mut c, n, "refusal");
    assert!(
        matches!(&e[..], [Event::Took(_), Event::TurnEnd(End::Failed(w))] if w.contains("limit")),
        "{e:?}"
    );
}

#[test]
fn only_this_folders_sessions_are_found() {
    let mut f = Sessions::new("C:\\chats\\a");
    f.hello();
    let line = |id: u64, r: &Value| json!({"jsonrpc": "2.0", "id": id, "result": r}).to_string();
    let next = f.line(&line(1, &json!({}))).expect("a request");
    assert!(next[0].contains("session/list"), "{next:?}");
    let of = |id: &str, cwd: &str| json!({"sessionId": id, "cwd": cwd});
    let page =
        json!({"sessions": [of("1", "c:\\chats\\A"), of("2", "C:\\chats")], "nextCursor": "n"});
    let next = f.line(&line(2, &page)).expect("the next page");
    assert!(next[0].contains("\"cursor\":\"n\""), "{next:?}");
    let last = json!({"sessions": [of("3", "C:\\chats\\a"), of("4", "C:\\chats\\a\\b")]});
    assert_eq!(
        f.line(&line(3, &last)),
        Err(Ok(vec!["1".to_string(), "3".to_string()]))
    );
}

#[test]
fn a_picture_goes_with_the_words() {
    let mut c = agy(None);
    let r = at_work(&mut c);
    done(&mut c, r, "end_turn");
    let p = crate::Picture {
        kind: "image/png".into(),
        file: "C:\\chat\\files\\1-a.png".into(),
        data: "QUJD".into(),
    };
    c.say("b", "Hi", &[p]);
    let all = c.lines().join("\n");
    assert!(
        all.contains(r#"{"type":"image","mimeType":"image/png","data":"QUJD"}"#),
        "{all}"
    );
}
