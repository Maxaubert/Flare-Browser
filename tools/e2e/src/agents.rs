//! The agent list in the sidebar and the card queue (docs/quick-message.md 2.8 and 2.4), with the stand-ins of
//! `quick.rs` (Node programs; the ones for Claude start the build's own helper session) in two terminal tabs.
//!
//! - `agents-list`: a hook's request changes its own tab's row only; Done stays Done; Gone keeps its name; the click.
//! - `agents-hookless`: Codex's stand-in is only ever Running, then Gone.
//! - `agents-queue`: a second agent's question waits behind the first one's; replies and refusals reach the right tab.
//! - `agents-windows`: an agent of the second window is in the first one's list, and the click goes there.

use std::time::Duration;

use serde_json::{Value, json};

use crate::pages::shots_dir;
use crate::quick::{
    ECHO_AGENT, card_shot, card_title, chord, got, helper, lines, open_bar, quick_closed,
};
use crate::tabs::{WAIT, check, open_tab, start};
use crate::{Ctx, Run, check_park};

const BOOT: Duration = Duration::from_secs(60);

/// Claude's stand-in of `quick-send`, which also ends on a line with "quit" in it.
fn claude(ctx: &Ctx) -> String {
    let line = lines(ctx);
    assert_eq!(line.matches("{ n++; ").count(), 1, "the stand-in's line");
    line.replace(
        "{ n++; ",
        "{ n++; if (b.includes('qu' + 'it')) process.exit(0); ",
    )
}

fn agents(s: &Value) -> &[Value] {
    s["agents"].as_array().map_or(&[], Vec::as_slice)
}

/// The row of terminal tab `id`.
fn row(s: &Value, id: u64) -> &Value {
    agents(s)
        .iter()
        .find(|a| a["id"] == id)
        .unwrap_or(&Value::Null)
}

fn is(s: &Value, id: u64, state: &str) -> bool {
    row(s, id)["state"] == state
}

/// The page with Claude's stand-in in the terminal: gives its tab.
fn one_agent(ctx: &Ctx) -> Result<(Run, u64), String> {
    let mut run = start(ctx, "/page-a", "fb-e2e page a")?;
    let s = run.state().unwrap_or_default();
    check(
        agents(&s).is_empty() && s["layout"]["agents_h"].as_f64() == Some(0.0),
        "no agents, no room taken",
        &s,
    )?;
    let id = add_window_agent(ctx, &mut run)?;
    Ok((run, id))
}

/// Claude's stand-in in the first terminal tab of the window the commands go to.
fn add_window_agent(ctx: &Ctx, run: &mut Run) -> Result<u64, String> {
    run.cmd(json!({"do": "term-start", "index": 4, "command": claude(ctx)}))?;
    run.key("ctrl+`")?;
    let s = run.wait_for("the agent's row", BOOT, |s| agents(s).len() == 1)?;
    check(
        agents(&s)[0]["state"] == "Ready"
            && agents(&s)[0]["name"] == "Claude"
            && agents(&s)[0]["hooks"] == true,
        &format!("Claude, ready ({})", s["agents"]),
        &s,
    )?;
    agents(&s)[0]["id"]
        .as_u64()
        .ok_or_else(|| "no id".to_string())
}

/// Two stand-ins, the second one's tab in front.
fn two_agents(ctx: &Ctx) -> Result<(Run, u64, u64), String> {
    let (mut run, a) = one_agent(ctx)?;
    run.cmd(json!({"do": "term-new-tab"}))?;
    let s = run.wait_for("the second agent's row", BOOT, |s| {
        agents(s).len() == 2 && agents(s)[1]["state"] == "Ready"
    })?;
    check(
        agents(&s)[1]["name"] == "Claude 2",
        &format!("a number of its own ({})", s["agents"]),
        &s,
    )?;
    let b = agents(&s)[1]["id"].as_u64().ok_or("no id")?;
    run.wait_for("its input box", WAIT, |s| {
        crate::term::has_row(s, "stand-in ready")
    })?;
    Ok((run, a, b))
}

fn question(run: &mut Run, tab: u64, text: &str) -> Result<Value, String> {
    helper(
        run,
        "question",
        json!({"term": tab, "phase": "open", "questions": [{
            "question": text, "header": "Pick", "multiSelect": false,
            "options": [{"label": "Yes"}, {"label": "No"}]}]}),
    )
}

/// A picture of the window (`FB_E2E_SHOT_DIR` keeps it).
fn shot(ctx: &Ctx, run: &mut Run, name: &str) -> Result<(), String> {
    let path = shots_dir(ctx, run)?.join(format!("{name}.png"));
    let s = run.cmd(json!({"do": "snapshot", "path": path.to_string_lossy()}))?;
    check(s["snapshot"]["error"].is_null(), "the picture", &s)
}

pub fn list(ctx: &Ctx) -> Result<(), String> {
    let (mut run, a, b) = two_agents(ctx)?;
    // A prompt in the first tab, though the second one is in front: its own row works, with its task.
    let s = helper(
        &mut run,
        "page",
        json!({"turn": "start", "term": a, "prompt": "findacable", "task": "Find a usb-c cable"}),
    )?;
    check(
        is(&s, a, "Working")
            && row(&s, a)["line1"] == "Find a usb-c cable"
            && is(&s, b, "Ready")
            && row(&s, b)["task"] == ""
            && s["quick"]["busy"] == false,
        &format!("the first agent alone works ({})", s["agents"]),
        &s,
    )?;
    helper(
        &mut run,
        "page",
        json!({"turn": "start", "term": b, "prompt": "x", "task": "Write the report"}),
    )?;
    // A short prompt keeps the task.
    helper(
        &mut run,
        "page",
        json!({"turn": "start", "term": b, "prompt": "yes", "task": "yes"}),
    )?;
    let s = helper(&mut run, "turn", json!({"phase": "stop", "term": a}))?;
    check(
        is(&s, a, "Done") && is(&s, b, "Working") && row(&s, b)["task"] == "Write the report",
        &format!("one is done, the other works on ({})", s["agents"]),
        &s,
    )?;
    let s = helper(
        &mut run,
        "notice",
        json!({"kind": "idle_prompt", "term": a}),
    )?;
    check(is(&s, a, "Done"), "Claude's idle notice leaves Done", &s)?;
    // A permission prompt, answered by a key in the terminal: the row works on, the bar still refuses to send.
    let s = helper(
        &mut run,
        "notice",
        json!({"kind": "permission_request", "term": b}),
    )?;
    check(
        is(&s, b, "Needs you") && is(&s, a, "Done") && s["quick"]["waiting"] == true,
        &format!("the second one needs the person ({})", s["agents"]),
        &s,
    )?;
    shot(ctx, &mut run, "agents-list")?;
    let l = &s["layout"];
    let n = |k: &str| l[k].as_f64().unwrap_or(-1.0);
    check(
        n("agents_h") > 90.0
            && n("tab_list_y") + n("tab_list_h") <= n("agents_y") + 1.5
            && n("agents_y") + n("agents_h") <= n("foot_y") + 1.5,
        &format!("the list, the agents and the dock apart ({l})"),
        &s,
    )?;
    // The rail: the agents' icons right above the foot dock too.
    run.cmd(json!({"do": "sidebar"}))?;
    let s = run.wait_for("the rail", WAIT, |s| {
        s["sidebar"]["mode"] == "collapsed" && s["sidebar"]["sliding"] == false
    })?;
    let l = &s["layout"];
    let n = |k: &str| l[k].as_f64().unwrap_or(-1.0);
    let gap = n("foot_y") - n("agents_y") - n("agents_h");
    check(
        n("agents_h") > 70.0 && (-1.5..14.0).contains(&gap),
        &format!("the icons above the dock ({l})"),
        &s,
    )?;
    shot(ctx, &mut run, "agents-rail")?;
    run.cmd(json!({"do": "sidebar"}))?;
    run.cmd(json!({"do": "term-focus"}))?;
    run.cmd(json!({"do": "type-here", "text": "1"}))?;
    let s = run.wait_for("answered by a key", WAIT, |s| is(s, b, "Working"))?;
    check(s["quick"]["waiting"] == true, "the send gate waits on", &s)?;
    // The click opens the closed panel on the agent's tab; a second one leaves it open.
    run.cmd(json!({"do": "term-hide"}))?;
    run.wait_for("the panel closed", WAIT, |s| s["term"]["open"] != true)?;
    for _ in 0..2 {
        let s = run.cmd(json!({"do": "agent-click", "term": a}))?;
        check(
            s["term"]["open"] == true && s["term"]["panel"]["active"] == 0,
            &format!(
                "the panel open on the first agent (open {}, tab {}, {})",
                s["term"]["open"], s["term"]["panel"]["active"], s["agents"]
            ),
            &s,
        )?;
    }
    // It ends while the other tab is in front: Gone, with its name and task, until its tab is looked at.
    run.cmd(json!({"do": "type-here", "text": "quit"}))?;
    run.cmd(json!({"do": "press", "key": "enter"}))?;
    run.cmd(json!({"do": "agent-click", "term": b}))?;
    let s = run.wait_for("the first agent gone", WAIT, |s| is(s, a, "Gone"))?;
    check(
        row(&s, a)["name"] == "Claude" && row(&s, a)["task"] == "Find a usb-c cable",
        &format!("Gone keeps its name ({})", s["agents"]),
        &s,
    )?;
    run.cmd(json!({"do": "agent-click", "term": a}))?;
    let s = run.wait_for("its row gone", WAIT, |s| agents(s).len() == 1)?;
    check(!row(&s, b).is_null(), "the other one stays", &s)?;
    check_park(&s)?;
    run.quit()
}

pub fn hookless(ctx: &Ctx) -> Result<(), String> {
    const TASK: &str = "fb-agents hookless text";
    let mut run = start(ctx, "/page-a", "fb-e2e page a")?;
    let script = shots_dir(ctx, &run)?.join("fb-agents-codex.js");
    std::fs::write(&script, ECHO_AGENT).map_err(|e| format!("{}: {e}", script.display()))?;
    let command = format!("node '{}'", script.to_string_lossy().replace('\\', "/"));
    run.cmd(json!({"do": "quick-agent-cmd", "agent": "codex", "command": command}))?;
    open_bar(ctx, &mut run, "agents-hookless")?;
    chord(&mut run, "alt+a")?;
    run.cmd(json!({"do": "press", "key": "down"}))?;
    run.cmd(json!({"do": "press", "key": "enter"}))?;
    run.wait_for("Codex picked", WAIT, |s| {
        s["quick"]["picker"]["agent"] == "codex" && s["quick"]["picker"]["menu"] == 0
    })?;
    run.cmd(json!({"do": "type-here", "text": TASK}))?;
    run.cmd(json!({"do": "press", "key": "enter"}))?;
    let s = run.wait_for("Codex read the text", BOOT, |s| got(s, 1).is_some())?;
    check(
        agents(&s).len() == 1
            && agents(&s)[0]["name"] == "Codex"
            && agents(&s)[0]["state"] == "Running"
            && agents(&s)[0]["hooks"] == false
            && agents(&s)[0]["line1"] == TASK,
        &format!("Codex runs, no more is known ({})", s["agents"]),
        &s,
    )?;
    let id = agents(&s)[0]["id"].as_u64().unwrap_or(0);
    // A turn said by hooks it does not have changes nothing of its row.
    helper(&mut run, "page", json!({"turn": "start", "term": id}))?;
    let s = helper(&mut run, "turn", json!({"phase": "stop", "term": id}))?;
    check(is(&s, id, "Running"), "still only Running", &s)?;
    open_bar(ctx, &mut run, "agents-hookless-quit")?;
    run.cmd(json!({"do": "type-here", "text": "please quit now"}))?;
    run.cmd(json!({"do": "press", "key": "enter"}))?;
    let s = run.wait_for("Codex gone", WAIT, |s| is(s, id, "Gone"))?;
    check(s["term"]["open"] != true, "the panel stayed closed", &s)?;
    run.quit()
}

pub fn queue(ctx: &Ctx) -> Result<(), String> {
    const REPLY: &str = "fb-agents to the second";
    let (mut run, a, b) = two_agents(ctx)?;
    run.cmd(json!({"do": "term-hide"}))?;
    question(&mut run, a, "First one?")?;
    question(&mut run, b, "Second one?")?;
    let s = card_shot(ctx, &mut run, "agents-queue-card", |s| {
        s["card"]["shown"] == true
    })?;
    check(
        card_title(&s) == "First one?"
            && s["quick"]["queue"][0]["title"] == "Second one?"
            && s["quick"]["queue"][0]["from"] == b
            && s["card"]["foot_note"] == "Claude \u{b7} 1 more waiting",
        &format!(
            "the second question waits ({}, {})",
            s["quick"]["queue"], s["card"]["foot_note"]
        ),
        &s,
    )?;
    check(
        is(&s, a, "Needs you") && is(&s, b, "Needs you"),
        &format!("both need the person ({})", s["agents"]),
        &s,
    )?;
    // The first is answered: the second one shows. The first agent's stop, and one out of a tab that is not there,
    // leave it.
    let s = helper(&mut run, "question", json!({"term": a, "phase": "done"}))?;
    check(
        card_title(&s) == "Second one?" && s["quick"]["queue"] == json!([]),
        &format!("the second question's turn ({})", s["quick"]["card"]),
        &s,
    )?;
    helper(&mut run, "turn", json!({"phase": "stop", "term": a}))?;
    helper(&mut run, "turn", json!({"phase": "stop", "term": 999}))?;
    helper(&mut run, "question", json!({"phase": "done", "term": 999}))?;
    let s = helper(&mut run, "page", json!({"turn": "start", "term": 999}))?;
    check(
        card_title(&s) == "Second one?"
            && s["card"]["shown"] == true
            && s["quick"]["waiting"] == true
            && is(&s, b, "Needs you")
            && is(&s, a, "Done"),
        &format!("the second agent still waits ({})", s["agents"]),
        &s,
    )?;
    // So the bar does not write to it; the refusal shows at once, and the question comes back after it.
    open_bar(ctx, &mut run, "agents-queue-refused")?;
    run.cmd(json!({"do": "type-here", "text": "fb-agents never"}))?;
    run.cmd(json!({"do": "press", "key": "enter"}))?;
    let s = run.wait_for("the refusal", WAIT, |s| {
        quick_closed(s) && card_title(s) == "Claude is waiting for you"
    })?;
    check(
        s["quick"]["sent"] == json!([]) && s["quick"]["queue"][0]["title"] == "Second one?",
        &format!("nothing sent, the question kept ({})", s["quick"]),
        &s,
    )?;
    let s = run.cmd(json!({"do": "card-press", "what": "close"}))?;
    check(card_title(&s) == "Second one?", "the question again", &s)?;
    // A click made for the card before it does not close the card that came in its place.
    helper(&mut run, "question", json!({"term": b, "phase": "done"}))?;
    let short =
        |t: &str, tab: u64| json!({"term": tab, "mood": "happy", "title": t, "verdict": "v"});
    helper(&mut run, "card", short("Reply A", a))?;
    let mut full = short("Reply B", b);
    full["body"] = json!("All of it.");
    helper(&mut run, "card", full)?;
    let s = run.cmd(json!({"do": "card-press", "what": "page"}))?;
    check(card_title(&s) == "Reply B", "the next reply", &s)?;
    let s = run.cmd(json!({"do": "card-press", "what": "page"}))?;
    check(
        card_title(&s) == "Reply B",
        "a quick second click leaves it",
        &s,
    )?;
    // Its reply field writes to its own agent, though the first one's tab is in front.
    run.cmd(json!({"do": "agent-click", "term": a}))?;
    run.cmd(json!({"do": "card-press", "what": "read-all"}))?;
    let s = run.cmd(json!({"do": "card-press", "what": "reply", "text": REPLY}))?;
    check(
        s["term"]["panel"]["active"] == 0 && s["quick"]["sent"] == json!([REPLY]),
        &format!(
            "sent with the other tab in front ({}, tab {})",
            s["quick"]["sent"], s["term"]["panel"]["active"]
        ),
        &s,
    )?;
    std::thread::sleep(Duration::from_millis(700));
    let s = run.cmd(json!({"do": "agent-click", "term": b}))?;
    check(s["term"]["panel"]["active"] == 1, "the second tab", &s)?;
    run.wait_for("the second agent read it", WAIT, |s| {
        got(s, 1).is_some_and(|r| r.contains(REPLY))
    })?;
    run.cmd(json!({"do": "agent-click", "term": a}))?;
    let s = run.wait_for("the first tab's screen", WAIT, |s| {
        s["term"]["panel"]["active"] == 0 && crate::term::has_row(s, "stand-in ready")
    })?;
    check(got(&s, 1).is_none(), "the first agent got nothing", &s)?;
    run.quit()
}

pub fn windows(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx, "/page-a", "fb-e2e page a")?;
    open_tab(&mut run, ctx, "/page-b", "fb-e2e page b")?;
    // Past the launch's background start (1.5 s): the first window makes no terminal of its own.
    std::thread::sleep(Duration::from_secs(2));
    run.cmd(json!({"do": "drag-start", "index": 0}))?;
    run.cmd(json!({"do": "drag-to", "x": -200, "y": 200}))?;
    run.wait_for("the carry is outside", WAIT, |s| {
        s["drag"]["over"] == "outside"
    })?;
    run.cmd(json!({"do": "drag-drop"}))?;
    run.wait_for("two windows", BOOT, |s| {
        s["windows"].as_array().map_or(0, Vec::len) == 2
    })?;
    run.cmd(json!({"do": "focus-window", "index": 1}))?;
    let id = add_window_agent(ctx, &mut run)?;
    run.cmd(json!({"do": "term-hide"}))?;
    // The first window has no terminal, and shows the second one's agent.
    run.cmd(json!({"do": "focus-window", "index": 0}))?;
    let s = helper(
        &mut run,
        "notice",
        json!({"kind": "permission_request", "term": id}),
    )?;
    check(
        s["term"]["made"] == false
            && is(&s, id, "Needs you")
            && row(&s, id)["window"] == 2
            && s["layout"]["agents_h"].as_f64().unwrap_or(0.0) > 40.0,
        &format!("in the first window's list too ({})", s["agents"]),
        &s,
    )?;
    let s = run.cmd(json!({"do": "agent-click", "term": id}))?;
    check(
        s["term"]["made"] == false,
        "no terminal in the first window",
        &s,
    )?;
    run.cmd(json!({"do": "focus-window", "index": 1}))?;
    run.wait_for("the second window's panel", WAIT, |s| {
        s["term"]["open"] == true
    })?;
    // Its window closes: the row goes.
    run.cmd(json!({"do": "close-window"}))?;
    let s = run.wait_for("one window, no agents", BOOT, |s| {
        s["windows"].as_array().map_or(0, Vec::len) == 1 && agents(s).is_empty()
    })?;
    check(
        s["layout"]["agents_h"].as_f64() == Some(0.0),
        "no room taken",
        &s,
    )?;
    run.quit()
}
