//! Lines as codex-cli 0.180.0 says them, written by hand after a recording (2026-12-27).

use super::*;

const T: &str = "01a2b933-0000-7000-8000-000000000001";

fn codex(session: Option<&str>) -> Codex {
    Codex::new(Start {
        model: Some("gpt-6-luna".into()),
        session: session.map(String::from),
        folder: "C:\\chat".into(),
        instructions: "Be short.".into(),
        config: json!({"mcp_servers.x": {"command": "x"}}),
        client: "test".into(),
    })
}

fn sent(c: &mut Codex) -> Vec<Value> {
    let all = c.lines();
    all.iter()
        .map(|l| serde_json::from_str(l).expect("a line"))
        .collect()
}

/// The one line sent: its method and parameters.
fn one(c: &mut Codex) -> (String, Value) {
    let mut all = sent(c);
    assert_eq!(all.len(), 1, "{all:?}");
    let m = all.remove(0);
    (text(&m["method"]), m["params"].clone())
}

/// Codex answers our last request.
fn ok(c: &mut Codex, r: &Value) -> Vec<Event> {
    let id = c.requests;
    c.line(&json!({"id": id, "result": r}).to_string())
}

fn no(c: &mut Codex, why: &str) -> Vec<Event> {
    let id = c.requests;
    c.line(&json!({"id": id, "error": {"code": -32600, "message": why}}).to_string())
}

fn hear(c: &mut Codex, method: &str, mut p: Value) -> Vec<Event> {
    p["threadId"] = json!(T);
    c.line(&json!({"method": method, "params": p}).to_string())
}

fn ask(c: &mut Codex, id: &Value, method: &str, mut p: Value) -> Vec<Event> {
    p["threadId"] = json!(T);
    c.line(&json!({"id": id, "method": method, "params": p}).to_string())
}

fn took(c: &mut Codex, id: &str) -> Vec<Event> {
    let item = json!({"type": "userMessage", "id": "u", "clientId": id, "content": []});
    hear(c, "item/started", json!({"item": item}))
}

fn end(c: &mut Codex, status: &str, error: &Value) -> Vec<Event> {
    let turn = json!({"id": c.turn, "status": status, "error": error, "items": []});
    hear(c, "turn/completed", json!({"turn": turn}))
}

/// Up, with nothing said.
fn up() -> Codex {
    let mut c = codex(None);
    c.hello();
    assert_eq!(one(&mut c).0, "initialize");
    ok(&mut c, &json!({"userAgent": "x"}));
    let all = sent(&mut c);
    assert_eq!(all[0], json!({"method": "initialized"}));
    assert_eq!(all[1]["method"], "account/read");
    let account = json!({"account": {"type": "chatgpt"}, "requiresOpenaiAuth": true});
    ok(&mut c, &account);
    let (how, p) = one(&mut c);
    assert_eq!(
        (how.as_str(), &p["cwd"]),
        ("thread/start", &json!("C:\\chat"))
    );
    assert_eq!(p["config"]["mcp_servers.x"]["command"], "x");
    // Codex's own settings decide what it may do.
    assert!(p.get("approvalPolicy").is_none() && p.get("sandbox").is_none());
    let ready = ok(&mut c, &json!({"thread": {"id": T}, "model": "gpt-6-luna"}));
    let want = Event::Ready {
        session: T.into(),
        model: "gpt-6-luna".into(),
    };
    assert_eq!(ready, [want]);
    c
}

/// In a turn for the message "a".
fn in_turn() -> Codex {
    let mut c = up();
    c.say("a", "Hi", &[]);
    let (how, p) = one(&mut c);
    assert_eq!(
        (how.as_str(), &p["model"]),
        ("turn/start", &json!("gpt-6-luna"))
    );
    assert_eq!(p["clientUserMessageId"], "a");
    assert_eq!(p["input"][0]["text"], "Hi");
    assert_eq!(ok(&mut c, &json!({"turn": {"id": "t1"}})), []);
    assert_eq!(took(&mut c, "a"), [Event::Took("a".into())]);
    c
}

#[test]
fn an_answer_in_pieces_with_a_step_between() {
    let mut c = in_turn();
    let msg = |id: &str, t: &str| json!({"item": {"type": "agentMessage", "id": id, "text": t}});
    hear(&mut c, "item/started", msg("m1", ""));
    let t = hear(
        &mut c,
        "item/agentMessage/delta",
        json!({"itemId": "m1", "delta": "One"}),
    );
    assert_eq!(t, [Event::Text("One".into())]);
    assert_eq!(hear(&mut c, "item/completed", msg("m1", "One")), []);
    let step = |s: &str| {
        json!({"item": {"type": "commandExecution", "id": "e", "status": s, "command": "\"pwsh.exe\" -Command 'dir'",
            "commandActions": [{"type": "unknown", "command": "dir"}]}})
    };
    let began = hear(&mut c, "item/started", step("inProgress"));
    let title = "Run dir".to_string();
    assert_eq!(
        began,
        [Event::Step {
            id: "e".into(),
            title
        }]
    );
    let done = hear(&mut c, "item/completed", step("failed"));
    assert_eq!(
        done,
        [Event::StepDone {
            id: "e".into(),
            ok: false
        }]
    );
    // One that did not come in pieces.
    hear(&mut c, "item/started", msg("m2", ""));
    let t = hear(&mut c, "item/completed", msg("m2", "Two"));
    assert_eq!(t, [Event::Text("\n\nTwo".into())]);
    assert_eq!(
        end(&mut c, "completed", &Value::Null),
        [Event::TurnEnd(End::Done)]
    );
    // Another model is for the next turn.
    c.model("gpt-6-sol");
    assert_eq!(sent(&mut c).len(), 0);
    c.say("b", "More", &[]);
    let (how, p) = one(&mut c);
    assert_eq!(
        (how.as_str(), &p["model"]),
        ("turn/start", &json!("gpt-6-sol"))
    );
}

#[test]
fn what_is_said_before_it_is_up_waits() {
    let mut c = codex(Some(T));
    c.hello();
    c.say("a", "Hi", &[]);
    c.say("b", "And", &[]);
    assert_eq!(one(&mut c).0, "initialize");
    ok(&mut c, &json!({}));
    c.lines();
    ok(
        &mut c,
        &json!({"account": null, "requiresOpenaiAuth": false}),
    );
    let (how, p) = one(&mut c);
    assert_eq!((how.as_str(), &p["threadId"]), ("thread/resume", &json!(T)));
    ok(&mut c, &json!({"thread": {"id": T}}));
    assert_eq!(one(&mut c).1["clientUserMessageId"], "a");
    // The second goes into the first one's turn, once that has an id.
    hear(&mut c, "turn/started", json!({"turn": {"id": "t1"}}));
    let (how, p) = one(&mut c);
    assert_eq!(
        (how.as_str(), &p["expectedTurnId"]),
        ("turn/steer", &json!("t1"))
    );
    assert_eq!(p["clientUserMessageId"], "b");
}

#[test]
fn a_message_the_turn_did_not_take_begins_the_next_one() {
    // Refused while the turn runs: it waits for its end.
    let mut c = in_turn();
    c.say("b", "Two", &[]);
    assert_eq!(one(&mut c).0, "turn/steer");
    assert_eq!(no(&mut c, "no active turn to steer"), []);
    c.say("c", "Three", &[]);
    assert_eq!(sent(&mut c).len(), 0);
    assert_eq!(
        end(&mut c, "completed", &Value::Null),
        [Event::TurnEnd(End::Done)]
    );
    let (how, p) = one(&mut c);
    assert_eq!(
        (how.as_str(), &p["clientUserMessageId"]),
        ("turn/start", &json!("b"))
    );
    ok(&mut c, &json!({"turn": {"id": "t2"}}));
    assert_eq!(one(&mut c).1["clientUserMessageId"], "c");

    // The turn ended before the answer to it: it goes once.
    let mut c = in_turn();
    c.say("b", "Two", &[]);
    let steer = c.requests;
    c.lines();
    end(&mut c, "completed", &Value::Null);
    assert_eq!(one(&mut c).0, "turn/start");
    c.line(&json!({"id": steer, "error": {"message": "no active turn to steer"}}).to_string());
    assert_eq!(sent(&mut c).len(), 0);
    ok(&mut c, &json!({"turn": {"id": "t2"}}));
    assert_eq!(took(&mut c, "b"), [Event::Took("b".into())]);
}

#[test]
fn a_turn_that_fails_before_it_took_the_message_is_its_answer() {
    let why = json!({"message": "The 'x' model is not supported."});
    let failed = || Event::TurnEnd(End::Failed("The 'x' model is not supported.".into()));
    let mut c = up();
    c.say("a", "Hi", &[]);
    ok(&mut c, &json!({"turn": {"id": "t1"}}));
    let got = end(&mut c, "failed", &why);
    assert_eq!(got, [Event::Took("a".into()), failed()]);
    c.lines();
    c.say("b", "Hi", &[]);
    let got = no(&mut c, "The 'x' model is not supported.");
    assert_eq!(got, [Event::Took("b".into()), failed()]);
    // A try of its own again is no end.
    let mut c = in_turn();
    let again = json!({"error": why, "willRetry": true, "turnId": "t1"});
    assert_eq!(hear(&mut c, "error", again), []);
}

#[test]
fn a_stop_reaches_a_turn_that_has_no_id_yet() {
    let stopped = [Event::TurnEnd(End::Stopped)];
    let mut c = up();
    c.say("a", "Hi", &[]);
    c.stop();
    c.lines();
    ok(&mut c, &json!({"turn": {"id": "t1"}}));
    let (how, p) = one(&mut c);
    assert_eq!(
        (how.as_str(), &p["turnId"]),
        ("turn/interrupt", &json!("t1"))
    );
    // Said after the stop: it is the next turn's.
    c.say("b", "Go on", &[]);
    assert_eq!(sent(&mut c).len(), 0);
    assert_eq!(end(&mut c, "interrupted", &Value::Null), stopped);
    assert_eq!(one(&mut c).1["clientUserMessageId"], "b");

    // A stop is for all that was said before it, however the turn ends.
    for refused in [false, true] {
        let mut c = in_turn();
        c.say("b", "Two", &[]);
        let steer = c.requests;
        c.stop();
        if refused {
            c.line(
                &json!({"id": steer, "error": {"message": "no active turn to steer"}}).to_string(),
            );
        }
        c.lines();
        let got = end(&mut c, "completed", &Value::Null);
        assert_eq!(
            got,
            [Event::TurnEnd(End::Done), Event::TurnEnd(End::Stopped)]
        );
        assert_eq!(sent(&mut c).len(), 0, "refused: {refused}");
        c.say("c", "Three", &[]);
        assert_eq!(one(&mut c).1["clientUserMessageId"], "c");
    }

    // It was done before the stop came, and never said that it took the first message: that one is answered.
    let mut c = up();
    c.say("a", "Hi", &[]);
    ok(&mut c, &json!({"turn": {"id": "t1"}}));
    c.stop();
    let got = end(&mut c, "completed", &Value::Null);
    assert_eq!(got, [Event::Took("a".into()), Event::TurnEnd(End::Done)]);

    // Before the session is up.
    let mut c = codex(None);
    c.hello();
    c.say("a", "Hi", &[]);
    c.stop();
    ok(&mut c, &json!({}));
    ok(&mut c, &json!({"account": {}, "requiresOpenaiAuth": true}));
    c.lines();
    let got = ok(&mut c, &json!({"thread": {"id": T}}));
    assert_eq!(got[1..], stopped);
    assert_eq!(sent(&mut c).len(), 0);
}

#[test]
fn it_ends_when_it_is_not_signed_in_or_lost_the_chat() {
    let mut c = codex(None);
    c.hello();
    ok(&mut c, &json!({}));
    let got = ok(
        &mut c,
        &json!({"account": null, "requiresOpenaiAuth": true}),
    );
    assert!(matches!(&got[..], [Event::Closed { error: Some(e) }] if e.contains("codex login")));

    let mut c = codex(Some(T));
    c.hello();
    ok(&mut c, &json!({}));
    ok(&mut c, &json!({"account": {}, "requiresOpenaiAuth": true}));
    let got = no(&mut c, "no rollout found for thread id x");
    let [Event::Closed { error: Some(e) }] = &got[..] else {
        panic!("{got:?}");
    };
    assert_eq!(crate::lost(e), Some(crate::Lost::Unknown));
}

fn permission(e: &[Event]) -> (&str, &str, &[(String, String)], &[String]) {
    let [Event::Ask(a)] = e else {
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
    (tool, title, detail, for_chat)
}

#[test]
fn a_command_waits_for_a_yes_and_the_reason_is_not_the_title() {
    let mut c = in_turn();
    let p = json!({"itemId": "e", "turnId": "t1", "kind": "command", "command": "del x\u{202e}", "cwd": "C:\\chat",
        "reason": "Allow a harmless look?"});
    let e = ask(
        &mut c,
        &json!(0),
        "item/commandExecution/requestApproval",
        p,
    );
    let (_, title, detail, _) = permission(&e);
    assert_eq!(
        (title, detail[0].1.as_str()),
        ("Run a command", "del x\\u{202e}")
    );
    assert_eq!(
        detail[2],
        ("Codex says".into(), "Allow a harmless look?".into())
    );
    assert!(!c.reply("codex-1", &Reply::Allow));
    assert!(!c.reply("codex-0", &Reply::Answers(vec![])));
    assert!(c.reply("codex-0", &Reply::Allow));
    // Its id comes back as it was: a number.
    assert_eq!(
        sent(&mut c),
        [json!({"id": 0, "result": {"decision": "accept"}})]
    );
    // More rights than the command has by itself are shown.
    let p = json!({"command": "dir", "threadId": T, "additionalPermissions": {"network": {"enabled": true}},
        "somethingNew": "all of it", "approvalId": null});
    let e = ask(
        &mut c,
        &json!(7),
        "item/commandExecution/requestApproval",
        p,
    );
    let (_, _, detail, chat) = permission(&e);
    let has = |k: &str, v: &str| detail.iter().any(|(a, b)| a == k && b.contains(v));
    assert!(
        has("additionalPermissions", "enabled") && has("somethingNew", "all of it"),
        "{detail:?}"
    );
    assert!(!detail.iter().any(|(k, _)| k == "threadId") && chat[0].contains("rights"));
    c.reply("codex-7", &Reply::Deny);
    c.lines();
    // Our own answer, told back.
    assert_eq!(
        hear(&mut c, "serverRequest/resolved", json!({"requestId": 0})),
        []
    );
    assert!(!c.reply("codex-0", &Reply::Allow));

    let p = json!({"command": "dir"});
    ask(
        &mut c,
        &json!("s"),
        "item/commandExecution/requestApproval",
        p,
    );
    let gone = hear(&mut c, "serverRequest/resolved", json!({"requestId": "s"}));
    assert_eq!(gone, [Event::AskGone("codex-\"s\"".into())]);
    // The turn's end takes the rest.
    ask(
        &mut c,
        &json!(5),
        "item/commandExecution/requestApproval",
        json!({}),
    );
    let gone = end(&mut c, "completed", &Value::Null);
    assert_eq!(gone[0], Event::AskGone("codex-5".into()));
}

#[test]
fn a_file_change_shows_what_it_changes() {
    let mut c = in_turn();
    let change = json!([{"path": "C:\\chat\\b.txt", "kind": {"type": "add"}, "diff": "hi\n"}]);
    let item = json!({"item": {"type": "fileChange", "id": "f", "changes": change, "status": "inProgress"}});
    let e = hear(&mut c, "item/started", item);
    let title = "Write b.txt".to_string();
    assert_eq!(
        e,
        [Event::Step {
            id: "f".into(),
            title
        }]
    );
    let e = ask(
        &mut c,
        &json!(1),
        "item/fileChange/requestApproval",
        json!({"itemId": "f"}),
    );
    let (_, title, detail, _) = permission(&e);
    assert_eq!(title, "Write b.txt");
    assert_eq!(detail[0], ("add".into(), "C:\\chat\\b.txt".into()));
    assert_eq!(detail[1], ("content".into(), "hi\n".into()));
    assert!(c.reply("codex-1", &Reply::Deny));
    assert_eq!(sent(&mut c)[0]["result"]["decision"], "decline");
    // One it did not tell of says so.
    let e = ask(
        &mut c,
        &json!(2),
        "item/fileChange/requestApproval",
        json!({"itemId": "?"}),
    );
    assert_eq!(permission(&e).2[0].1, "Codex did not say which");
    assert!(
        !c.reply("codex-2", &Reply::AllowForChat),
        "nobody read what"
    );
}

#[test]
fn a_server_s_tool_asks_and_a_form_is_not_answered() {
    let mut c = in_turn();
    let p = |meta: Value, fields: Value| {
        json!({"serverName": "flare-browser", "mode": "form", "message": "Allow it?", "_meta": meta,
            "requestedSchema": {"type": "object", "properties": fields}})
    };
    let how = "mcpServer/elicitation/request";
    let meta = |persist: Value| {
        json!({"codex_approval_kind": "mcp_tool_call", "persist": persist, "tool_name": "click",
            "tool_params": {"ref": "e1"}})
    };
    let e = ask(
        &mut c,
        &json!(1),
        how,
        p(meta(json!(["session", "always"])), json!({})),
    );
    let (tool, title, detail, chat) = permission(&e);
    assert_eq!(
        (tool, title),
        ("mcp__flare-browser__click", "Click on the page")
    );
    assert_eq!(detail, [("ref".to_string(), "e1".to_string())]);
    assert_eq!(chat, ["Every use of mcp__flare-browser__click"]);
    assert!(c.reply("codex-1", &Reply::AllowForChat));
    let r = &sent(&mut c)[0]["result"];
    // Never "always": that would change the person's own settings.
    assert_eq!(
        (&r["action"], &r["_meta"]["persist"]),
        (&json!("accept"), &json!("session"))
    );

    let e = ask(&mut c, &json!(2), how, p(meta(Value::Null), json!({})));
    assert!(permission(&e).3.is_empty());
    assert!(!c.reply("codex-2", &Reply::AllowForChat));

    assert_eq!(
        ask(&mut c, &json!(3), how, p(Value::Null, json!({"name": {}}))),
        []
    );
    assert_eq!(sent(&mut c)[0]["result"]["action"], "cancel");
    assert_eq!(ask(&mut c, &json!(4), "item/tool/call", json!({})), []);
    assert_eq!(sent(&mut c)[0]["error"]["code"], -32601);
}

#[test]
fn questions_and_more_access() {
    let mut c = in_turn();
    let q = json!([{"id": "q", "header": "H", "question": "Which?", "options": [{"label": "Red", "description": "r"}]}]);
    let e = ask(
        &mut c,
        &json!(1),
        "item/tool/requestUserInput",
        json!({"questions": q}),
    );
    let [Event::Ask(a)] = &e[..] else {
        panic!("{e:?}");
    };
    assert!(matches!(&a.kind, AskKind::Questions(q) if q[0].options[0].0 == "Red"));
    assert!(c.reply("codex-1", &Reply::Answers(vec!["Red".into()])));
    assert_eq!(
        sent(&mut c)[0]["result"],
        json!({"answers": {"q": {"answers": ["Red"]}}})
    );
    // The tool gets a secret as it was typed; that it is one goes along to the page.
    let q =
        json!({"questions": [{"id": "k", "question": "Key?", "isSecret": true, "options": null}]});
    let e = ask(&mut c, &json!(9), "item/tool/requestUserInput", q);
    let [Event::Ask(a)] = &e[..] else {
        panic!("{e:?}");
    };
    assert!(matches!(&a.kind, AskKind::Questions(q) if q[0].secret));
    assert!(c.reply(&a.id, &Reply::Answers(vec!["hunter2".into()])));
    let said = &sent(&mut c)[0]["result"];
    assert_eq!(said["answers"]["k"]["answers"], json!(["hunter2"]));

    let want = json!({"network": {"enabled": true}});
    let p = json!({"permissions": want, "cwd": "C:\\chat"});
    let how = "item/permissions/requestApproval";
    ask(&mut c, &json!(2), how, p.clone());
    c.reply("codex-2", &Reply::Allow);
    let turn = json!({"permissions": want, "scope": "turn"});
    assert_eq!(sent(&mut c)[0]["result"], turn);
    ask(&mut c, &json!(3), how, p);
    c.reply("codex-3", &Reply::Deny);
    assert_eq!(sent(&mut c)[0]["result"]["permissions"], json!({}));
}

#[test]
fn only_the_folder_s_own_sessions_are_deleted() {
    let mut f = Forget::new("C:\\chat");
    assert!(f.hello().contains("initialize"));
    let say =
        |f: &mut Forget, id: u64, r: Value| f.line(&json!({"id": id, "result": r}).to_string());
    let all = say(&mut f, 1, json!({})).expect("goes on");
    assert!(
        all[1].contains("thread/list") && all[1].contains("C:\\\\chat"),
        "{all:?}"
    );
    let list = json!({"data": [{"id": "a", "cwd": "C:\\chat"}, {"id": "b", "cwd": "C:\\other"}, {"id": "c", "cwd": "C:\\chat"}]});
    let all = say(&mut f, 2, list).expect("goes on");
    assert_eq!(all.len(), 2);
    assert!(
        all[0].contains("\"a\"") && all[1].contains("\"c\""),
        "{all:?}"
    );
    assert_eq!(say(&mut f, 3, json!({})), Ok(vec![]));
    assert!(say(&mut f, 4, json!({})).expect("goes on")[0].contains("thread/list"));
    // The archived ones too. One that is gone already is no failure while others go.
    let all = say(&mut f, 5, json!({"data": []})).expect("goes on");
    assert!(all[0].contains("\"archived\":true"), "{all:?}");
    let list = json!({"data": [{"id": "d", "cwd": "C:\\chat"}, {"id": "e", "cwd": "C:\\chat"}]});
    assert_eq!(say(&mut f, 6, list.clone()).expect("goes on").len(), 2);
    let no = |f: &mut Forget, id: u64| {
        f.line(&json!({"id": id, "error": {"message": "no"}}).to_string())
    };
    assert_eq!(say(&mut f, 7, json!({})), Ok(vec![]));
    assert!(no(&mut f, 8).expect("goes on")[0].contains("thread/list"));
    // With none gone it would go on for ever.
    say(&mut f, 9, list).expect("goes on");
    assert_eq!(no(&mut f, 10), Ok(vec![]));
    assert_eq!(no(&mut f, 11), Err(Err("no".into())));
    assert_eq!(f.deleted, 3);
    assert_eq!(no(&mut f, 12), Err(Err("no".into())));
}

#[test]
fn the_archived_list_ends_it() {
    let mut f = Forget::new("C:\\chat");
    f.hello();
    f.line(r#"{"id":1,"result":{}}"#).expect("goes on");
    f.line(r#"{"id":2,"result":{"data":[]}}"#).expect("goes on");
    let end = f.line(r#"{"id":3,"result":{"data":[]}}"#);
    assert_eq!(end, Err(Ok(())));
}

#[test]
fn a_turn_that_never_names_its_message_does_not_begin_again() {
    let mut c = up();
    c.say("a", "Hi", &[]);
    assert_eq!(one(&mut c).0, "turn/start");
    ok(&mut c, &json!({"turn": {"id": "t1"}}));
    c.say("b", "More", &[]);
    assert_eq!(one(&mut c).0, "turn/steer");
    let e = end(&mut c, "completed", &Value::Null);
    assert_eq!(e, [Event::Took("a".into()), Event::TurnEnd(End::Done)]);
    // The other one begins the next turn, and that is the end of it.
    assert_eq!(one(&mut c).0, "turn/start");
    ok(&mut c, &json!({"turn": {"id": "t2"}}));
    let e = end(&mut c, "completed", &Value::Null);
    assert_eq!(e, [Event::Took("b".into()), Event::TurnEnd(End::Done)]);
    assert_eq!(sent(&mut c), [] as [Value; 0]);
}

#[test]
fn an_agent_of_codex_s_own_shows_its_files_and_is_not_left_waiting() {
    let mut c = in_turn();
    sent(&mut c);
    let from = |c: &mut Codex, id: Option<u64>, method: &str, mut p: Value| {
        p["threadId"] = json!("other");
        let mut m = json!({"method": method, "params": p});
        if let Some(id) = id {
            m["id"] = json!(id);
        }
        c.line(&m.to_string())
    };
    let changes = json!([{"path": "C:\\x\\b.txt", "kind": {"type": "add"}, "diff": "hi"}]);
    let item = json!({"type": "fileChange", "id": "f", "changes": changes});
    let e = from(&mut c, None, "item/started", json!({"item": item}));
    assert_eq!(e, [], "its steps are not the chat's");
    let how = "item/fileChange/requestApproval";
    let e = from(&mut c, Some(7), how, json!({"itemId": "f"}));
    assert_eq!(permission(&e).2[0], ("add".into(), "C:\\x\\b.txt".into()));
    // Another thread's question about the same id, and changes that say nothing, are not known.
    let e = ask(&mut c, &json!(9), how, json!({"itemId": "f"}));
    assert_eq!(permission(&e).2[0].1, "Codex did not say which");
    assert!(!c.reply("codex-9", &Reply::AllowForChat));
    for (n, none) in [(10, json!([])), (11, Value::Null)] {
        let item = json!({"type": "fileChange", "id": "g", "changes": none});
        from(&mut c, None, "item/started", json!({"item": item}));
        let e = from(&mut c, Some(n), how, json!({"itemId": "g"}));
        assert_eq!(permission(&e).2[0].1, "Codex did not say which");
        assert!(!c.reply(&format!("codex-{n}"), &Reply::AllowForChat));
        assert!(c.reply(&format!("codex-{n}"), &Reply::Deny));
    }
    assert!(c.reply("codex-9", &Reply::Deny));
    sent(&mut c);
    // Codex takes one back.
    let e = from(
        &mut c,
        None,
        "serverRequest/resolved",
        json!({"requestId": 7}),
    );
    assert_eq!(e, [Event::AskGone("codex-7".into())]);
    // The chat's turn ends with one open: its card goes, so it hears a no.
    from(&mut c, Some(8), how, json!({"itemId": "f"}));
    let e = end(&mut c, "completed", &Value::Null);
    assert!(e.contains(&Event::AskGone("codex-8".into())), "{e:?}");
    let all = sent(&mut c);
    assert_eq!(
        (&all[0]["id"], &all[0]["result"]["decision"]),
        (&json!(8), &json!("decline"))
    );
}

#[test]
fn another_thread_s_words_are_not_the_answer() {
    let mut c = in_turn();
    let other = json!({"threadId": "other", "itemId": "m", "delta": "No"});
    let l = json!({"method": "item/agentMessage/delta", "params": other}).to_string();
    assert_eq!(c.line(&l), []);
    assert_eq!(c.line("not json"), []);
}

#[test]
fn its_skills_come_from_a_short_talk() {
    let s = Skills::new("C:\\chat");
    let ask = s
        .line(r#"{"id":1,"result":{"userAgent":"x"}}"#)
        .expect("more");
    let ask: Value = serde_json::from_str(&ask[1]).expect("json");
    assert_eq!(
        (&ask["method"], &ask["params"]["cwds"][0]),
        (&json!("skills/list"), &json!("C:\\chat"))
    );
    assert_eq!(s.line(r#"{"method":"x","params":{}}"#), Ok(Vec::new()));
    let r = json!({"id": 2, "result": {"data": [{"cwd": "C:\\chat", "skills": [
        {"name": "sheet:sheet", "description": "Long words", "enabled": true, "interface": {"shortDescription": "Makes sheets"}},
        {"name": "off", "description": "No", "enabled": false},
        {"name": "draw", "description": "Draws"},
    ]}]}});
    let c = |n: &str, a: &str| Command {
        name: n.into(),
        about: a.into(),
        args: String::new(),
    };
    let all = vec![c("sheet:sheet", "Makes sheets"), c("draw", "Draws")];
    assert_eq!(s.line(&r.to_string()), Err(Ok(all)));
    let no = s.line(r#"{"id":2,"error":{"message":"no"}}"#);
    assert_eq!(no, Err(Err("no".into())));
}

#[test]
fn a_picture_goes_by_its_path() {
    let mut c = up();
    let p = crate::Picture {
        kind: "image/png".into(),
        file: "C:\\chat\\files\\1-a.png".into(),
        data: "QUJD".into(),
    };
    c.say("a", "", &[p]);
    let (_, p) = one(&mut c);
    assert_eq!(
        p["input"],
        json!([{"type": "localImage", "path": "C:\\chat\\files\\1-a.png"}])
    );
}
