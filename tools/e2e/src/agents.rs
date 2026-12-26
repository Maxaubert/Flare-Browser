//! The agent list in the sidebar and the card queue (docs/quick-message.md 2.8 and 2.4), with the stand-ins of
//! `quick.rs` (Node programs; the ones for Claude start the build's own helper session) in two terminal tabs.
//!
//! - `agents-list`: a hook's request changes its own tab's row only; Done stays Done; Gone keeps its name; the click.
//! - `agents-hookless`: Codex's stand-in is only ever Running, then Gone.
//! - `agents-queue`: a second agent's question waits behind the first one's; replies and refusals reach the right tab.
//! - `agents-refused`: a reply that its agent cannot take goes to no other agent, and its card's button goes to that
//!   agent's tab; a double click on a card's button counts once.
//! - `agents-restart`: a restart from the bar with a third agent in front: a reply to the closing agent is refused,
//!   and the person stays in the tab they went to; a send there meanwhile gives the restart up.
//! - `agents-windows`: an agent of the second window is in the first one's list, the first window says it when it asks,
//!   and the click goes there; when it ends unseen its row says so.
//! - `agents-private`: an agent of a private window is in a normal window's list and card without its words.
//! - `agents-full`: a card's button and a row's click bring the docked terminal, with the keys, out of a page's full
//!   screen.

use std::time::Duration;

use serde_json::{Value, json};

use crate::pages::shots_dir;
use crate::quick::{
    ECHO_AGENT, card_shot, card_title, chord, got, helper, lines, open_bar, quick_closed,
};
use crate::tabs::{WAIT, check, open_tab, start};
use crate::{Ctx, Run, check_park};

const BOOT: Duration = Duration::from_secs(60);
/// A card that came out of the queue takes clicks after this (`CARD_CLICK_AFTER` and a bit).
const CARD_CLICK: Duration = Duration::from_millis(600);

/// Claude's stand-in of `quick-send`, which also ends on a line with "quit" in it (bracketed paste off, as
/// Claude Code leaves it).
fn claude(ctx: &Ctx) -> String {
    let line = lines(ctx);
    assert_eq!(line.matches("{ n++; ").count(), 1, "the stand-in's line");
    line.replace(
        "{ n++; ",
        "{ n++; if (b.includes('qu' + 'it')) { \
         process.stdout.write(String.fromCharCode(27) + '[?2004l'); process.exit(0); } ",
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
    run.cmd(json!({"do": "term-start", "command": claude(ctx)}))?;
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
    // The click opens the closed panel on the agent's tab, a second one hides it, a third opens it again.
    run.cmd(json!({"do": "term-hide"}))?;
    run.wait_for("the panel closed", WAIT, |s| s["term"]["open"] != true)?;
    for open in [true, false, true] {
        let s = run.cmd(json!({"do": "agent-click", "term": a}))?;
        check(
            s["term"]["open"] == open && s["term"]["panel"]["active"] == 0,
            &format!(
                "the panel on the first agent, open {open} (open {}, tab {}, {})",
                s["term"]["open"], s["term"]["panel"]["active"], s["agents"]
            ),
            &s,
        )?;
    }
    // The list marks the tab in front and the open bar names its agent, also when another one comes to the front.
    let marked = |s: &Value, id: u64| s["agent_front"].as_str() == Some(id.to_string().as_str());
    let to = |s: &Value, name: &str| s["quick"]["picker"]["to_name"] == name;
    run.key("ctrl+space")?;
    run.wait_for("the bar writes to Claude", WAIT, |s| {
        marked(s, a) && to(s, "Claude")
    })?;
    run.cmd(json!({"do": "agent-click", "term": b}))?;
    run.wait_for("the bar writes to Claude 2", WAIT, |s| {
        marked(s, b) && to(s, "Claude 2")
    })?;
    run.key("ctrl+space")?;
    run.wait_for("the bar closed", WAIT, quick_closed)?;
    run.cmd(json!({"do": "agent-click", "term": a}))?;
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
    // The key goes to it: from the page with the panel closed, and again from the terminal, where it stays.
    run.cmd(json!({"do": "term-hide"}))?;
    run.wait_for("the panel closed again", WAIT, |s| {
        s["term"]["open"] != true
    })?;
    for from in ["the page", "the terminal"] {
        run.key("ctrl+shift+a")?;
        run.wait_for(
            &format!("the key goes to the agent from {from}"),
            WAIT,
            |s| s["term"]["open"] == true && marked(s, b),
        )?;
    }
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
        quick_closed(s) && card_title(s) == "Claude 2 is waiting for you"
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
    let s = helper(&mut run, "card", short("Reply A", a))?;
    check(
        s["card"]["agent_name"] == "Claude",
        "the full card will name its agent",
        &s,
    )?;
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
    std::thread::sleep(CARD_CLICK);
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

/// The id of the terminal tab in front, by its place in the panel.
fn active(s: &Value) -> Option<u64> {
    s["term"]["panel"]["active"].as_u64()
}

fn reply_card(run: &mut Run, tab: u64, title: &str) -> Result<Value, String> {
    helper(
        run,
        "card",
        json!({"term": tab, "mood": "happy", "title": title, "verdict": "v", "body": "All of it."}),
    )
}

/// A reply typed in the full card on show.
fn reply(run: &mut Run, text: &str) -> Result<Value, String> {
    run.cmd(json!({"do": "card-press", "what": "read-all"}))?;
    run.cmd(json!({"do": "card-press", "what": "reply", "text": text}))
}

pub fn refused(ctx: &Ctx) -> Result<(), String> {
    let (mut run, a, b) = two_agents(ctx)?;
    // Both ask: a double click on the button is for the first one's card only.
    for t in [a, b] {
        helper(
            &mut run,
            "notice",
            json!({"kind": "permission_prompt", "message": "May I?", "term": t}),
        )?;
    }
    run.cmd(json!({"do": "card-press", "what": "act"}))?;
    let s = run.cmd(json!({"do": "card-press", "what": "act"}))?;
    check(
        active(&s) == Some(0) && s["quick"]["card"]["from"] == b && s["card"]["shown"] == true,
        &format!(
            "the second click left the second card ({})",
            s["quick"]["card"]
        ),
        &s,
    )?;
    run.wait_for("the first tab's input box", WAIT, |s| {
        s["term"]["panel"]["tabs"][0]["loading"].is_null()
            && crate::term::has_row(s, "stand-in ready")
    })?;
    // The first agent waits, the second one's tab in front: a reply to the first is refused, naming it, and the button
    // goes to it.
    helper(&mut run, "turn", json!({"phase": "stop", "term": b}))?;
    reply_card(&mut run, a, "Reply A")?;
    run.cmd(json!({"do": "agent-click", "term": b}))?;
    let s = reply(&mut run, "fb-agents not now")?;
    check(
        card_title(&s) == "Claude is waiting for you"
            && s["quick"]["card"]["to"] == a
            && s["quick"]["sent"] == json!([])
            && active(&s) == Some(1),
        &format!(
            "refused for the first agent ({}, sent {}, held {}, {})",
            s["quick"]["card"], s["quick"]["sent"], s["quick"]["held"], s["agents"]
        ),
        &s,
    )?;
    let s = run.cmd(json!({"do": "card-press", "what": "act"}))?;
    check(active(&s) == Some(0), "its button goes to that agent", &s)?;
    // It ends; the second one, ready, is in front. A reply to the first starts nothing and reaches nobody.
    helper(&mut run, "turn", json!({"phase": "stop", "term": a}))?;
    reply_card(&mut run, a, "Reply A again")?;
    run.cmd(json!({"do": "type-here", "text": "quit"}))?;
    run.cmd(json!({"do": "press", "key": "enter"}))?;
    run.cmd(json!({"do": "agent-click", "term": b}))?;
    run.wait_for("the first agent gone", WAIT, |s| is(s, a, "Gone"))?;
    let s = reply(&mut run, "fb-agents too late")?;
    let action = &s["quick"]["card"]["action"];
    check(
        card_title(&s) == "Claude is not running" && *action == "Open terminal",
        &format!("no Start for a reply ({})", s["quick"]["card"]),
        &s,
    )?;
    let s = run.cmd(json!({"do": "card-press", "what": "act"}))?;
    check(active(&s) == Some(0), "the button goes to its tab", &s)?;
    std::thread::sleep(Duration::from_millis(1000));
    run.cmd(json!({"do": "agent-click", "term": b}))?;
    let s = run.wait_for("the second tab's screen", WAIT, |s| {
        active(s) == Some(1) && crate::term::has_row(s, "stand-in ready")
    })?;
    check(
        got(&s, 1).is_none() && s["quick"]["sent"] == json!([]) && s["quick"]["held"].is_null(),
        "the second agent got nothing",
        &s,
    )?;
    // The bar kept it.
    run.cmd(json!({"do": "term-hide"}))?;
    let s = open_bar(ctx, &mut run, "agents-refused-bar")?;
    check(
        s["quick"]["text"] == "fb-agents too late",
        &format!("the bar opens with the reply ({})", s["quick"]["text"]),
        &s,
    )?;
    run.quit()
}

/// The bar opens on the tab in front, and a text goes with Codex picked: a restart, while its slow start runs.
fn restart_with_codex(ctx: &Ctx, run: &mut Run, text: &str) -> Result<(u64, u64), String> {
    // A terminal with the keys keeps Ctrl+Space.
    run.cmd(json!({"do": "term-hide"}))?;
    open_bar(ctx, run, "agents-restart")?;
    let rows = run.state().ok_or("no state")?["quick"]["picker"]["rows"].clone();
    let model = (rows.as_array().into_iter().flatten())
        .find(|r| r[0] == "codex")
        .and_then(|r| r[1].as_str())
        .ok_or("no Codex model in the list")?;
    crate::quick::choose(run, "codex", model)?;
    run.cmd(json!({"do": "type-here", "text": text}))?;
    run.cmd(json!({"do": "press", "key": "enter"}))?;
    let s = run.wait_for("the restart", WAIT, |s| !s["quick"]["restart"].is_null())?;
    let id = |k: &str| s["quick"]["restart"][k].as_u64().ok_or("no restart tab");
    Ok((id("old")?, id("new")?))
}

pub fn restart(ctx: &Ctx) -> Result<(), String> {
    const TASK: &str = "fb-agents for the new one";
    let (mut run, a, b) = two_agents(ctx)?;
    // Codex's stand-in takes its time to start.
    let script = shots_dir(ctx, &run)?.join("fb-agents-slow.js");
    let slow = format!("setTimeout(() => {{ {ECHO_AGENT} }}, 5000);\n");
    std::fs::write(&script, slow).map_err(|e| format!("{}: {e}", script.display()))?;
    let command = format!("node '{}'", script.to_string_lossy().replace('\\', "/"));
    run.cmd(json!({"do": "quick-agent-cmd", "agent": "codex", "command": command}))?;
    reply_card(&mut run, b, "Reply B")?;
    let (old, new) = restart_with_codex(ctx, &mut run, TASK)?;
    check(
        old == b,
        "the second agent's tab restarts",
        &run.state().unwrap_or_default(),
    )?;
    // A reply to the one that is about to close is not written there.
    let s = reply(&mut run, "fb-agents to the closing one")?;
    check(
        card_title(&s) == "Claude 2 is closing" && s["quick"]["sent"] == json!([]),
        &format!("refused, not lost ({})", s["quick"]["card"]),
        &s,
    )?;
    run.cmd(json!({"do": "card-press", "what": "close"}))?;
    // The person goes to the first agent: the restart's end leaves them there.
    let s = run.cmd(json!({"do": "agent-click", "term": a}))?;
    check(
        active(&s) == Some(0) && !s["quick"]["restart"].is_null(),
        "the first agent in front, the restart under way",
        &s,
    )?;
    let s = run.wait_for("the restart's end", BOOT, |s| {
        s["quick"]["restart"].is_null()
    })?;
    check(
        active(&s) == Some(0)
            && s["quick"]["sent"] == json!([TASK])
            && row(&s, b).is_null()
            && !row(&s, a).is_null(),
        &format!("still the first agent's tab ({})", s["agents"]),
        &s,
    )?;
    run.cmd(json!({"do": "agent-click", "term": new}))?;
    run.wait_for("Codex read the text", WAIT, |s| {
        got(s, 1).is_some_and(|r| r.contains(TASK))
    })?;
    // Again, from the first agent's tab; and a text to Codex's tab while the new one starts gives the restart up: the
    // first agent stays.
    run.cmd(json!({"do": "agent-click", "term": a}))?;
    let (old, third) = restart_with_codex(ctx, &mut run, "fb-agents left behind")?;
    check(
        old == a,
        "the first agent's tab restarts",
        &run.state().unwrap_or_default(),
    )?;
    run.cmd(json!({"do": "agent-click", "term": new}))?;
    let (old, fourth) = restart_from_claude(ctx, &mut run)?;
    let s = run.wait_for("the first agent's row again", WAIT, |s| {
        !row(s, a).is_null()
    })?;
    check(
        old == new
            && fourth != third
            && row(&s, third).is_null()
            && s["quick"]["held"] == "fb-agents another way"
            && card_title(&s) == "Codex did not get your message",
        &format!(
            "the first restart was given up ({}, {})",
            s["agents"], s["quick"]
        ),
        &s,
    )?;
    run.quit()
}

/// The bar opens on Codex's tab, and a text goes with Claude picked (the terminal's start command: a stand-in).
fn restart_from_claude(ctx: &Ctx, run: &mut Run) -> Result<(u64, u64), String> {
    run.cmd(json!({"do": "term-hide"}))?;
    open_bar(ctx, run, "agents-restart-back")?;
    chord(run, "alt+a")?;
    run.cmd(json!({"do": "press", "key": "home"}))?;
    run.cmd(json!({"do": "press", "key": "enter"}))?;
    run.wait_for("Claude picked", WAIT, |s| {
        s["quick"]["picker"]["agent"] == "claude" && s["quick"]["picker"]["menu"] == 0
    })?;
    let before = run.state().unwrap_or_default()["quick"]["restart"].clone();
    run.cmd(json!({"do": "type-here", "text": "fb-agents another way"}))?;
    run.cmd(json!({"do": "press", "key": "enter"}))?;
    let s = run.wait_for("the other restart", WAIT, |s| {
        !s["quick"]["restart"].is_null() && s["quick"]["restart"] != before
    })?;
    let id = |k: &str| s["quick"]["restart"][k].as_u64().ok_or("no restart tab");
    Ok((id("old")?, id("new")?))
}

pub fn windows(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx, "/page-a", "fb-e2e page a")?;
    open_tab(&mut run, ctx, "/page-b", "fb-e2e page b")?;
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
    // It asks: the window in front says so, once, and the answer takes the card away.
    let asked = |s: &Value| card_title(s) == "Claude needs you" && s["card"]["shown"] == true;
    let s = question(&mut run, id, "Blue or green?")?;
    check(
        asked(&s)
            && s["quick"]["card"]["verdict"] == "Blue or green?"
            && s["quick"]["card"]["from"] == id
            && s["quick"]["queue"] == json!([]),
        &format!("the first window says who asks ({})", s["quick"]["card"]),
        &s,
    )?;
    let s = helper(&mut run, "question", json!({"term": id, "phase": "done"}))?;
    check(s["card"]["shown"] == false, "answered: no card", &s)?;
    question(&mut run, id, "Blue or green, again?")?;
    let s = run.cmd(json!({"do": "card-press", "what": "act"}))?;
    check(
        s["term"]["made"] == false && s["card"]["shown"] == false,
        "no terminal in the first window",
        &s,
    )?;
    run.cmd(json!({"do": "focus-window", "index": 1}))?;
    let s = run.wait_for("the second window's panel", WAIT, |s| {
        s["term"]["open"] == true
    })?;
    check(
        s["quick"]["card"].is_null(),
        "its question went with the click",
        &s,
    )?;
    // It ends while its panel is open, but the person is in the first window: the row says so until they look.
    run.cmd(json!({"do": "type-here", "text": "quit"}))?;
    run.cmd(json!({"do": "press", "key": "enter"}))?;
    run.cmd(json!({"do": "focus-window", "index": 0}))?;
    run.wait_for("the agent gone", WAIT, |s| is(s, id, "Gone"))?;
    std::thread::sleep(Duration::from_millis(800));
    let s = run.state().unwrap_or_default();
    check(is(&s, id, "Gone"), "it still says so", &s)?;
    run.cmd(json!({"do": "focus-window", "index": 1}))?;
    run.wait_for("its row gone once seen", WAIT, |s| agents(s).is_empty())?;
    // A model picked in the first window is where the second one's bar begins.
    run.cmd(json!({"do": "term-hide"}))?;
    let s = open_bar(ctx, &mut run, "agents-windows-before")?;
    check(
        s["quick"]["picker"]["model"] == "sonnet",
        &format!("Sonnet so far ({})", s["quick"]["picker"]),
        &s,
    )?;
    run.cmd(json!({"do": "press", "key": "escape"}))?;
    run.cmd(json!({"do": "focus-window", "index": 0}))?;
    open_bar(ctx, &mut run, "agents-windows-pick")?;
    crate::quick::choose(&mut run, "claude", "opus")?;
    run.cmd(json!({"do": "press", "key": "escape"}))?;
    run.cmd(json!({"do": "focus-window", "index": 1}))?;
    let s = open_bar(ctx, &mut run, "agents-windows-picked")?;
    check(
        s["quick"]["picker"]["model"] == "opus"
            && s["quick"]["picker"]["saved"] == json!(["claude", "opus"]),
        &format!("the first window's pick ({})", s["quick"]["picker"]),
        &s,
    )?;
    run.cmd(json!({"do": "press", "key": "escape"}))?;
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

/// `agents-private`.
pub fn private(ctx: &Ctx) -> Result<(), String> {
    const TASK: &str = "fb-agents private words";
    let mut run = start(ctx, "/page-a", "fb-e2e page a")?;
    std::thread::sleep(Duration::from_secs(2));
    crate::private::open_private(&mut run, 2)?;
    let id = add_window_agent(ctx, &mut run)?;
    let s = helper(
        &mut run,
        "page",
        json!({"turn": "start", "term": id, "prompt": "x", "task": TASK}),
    )?;
    check(
        row(&s, id)["shown"][0] == TASK,
        &format!("its own window has the task ({})", s["agents"]),
        &s,
    )?;
    run.cmd(json!({"do": "focus-window", "index": 0}))?;
    let s = question(&mut run, id, TASK)?;
    let shown = &row(&s, id)["shown"];
    check(
        shown[0] == "Claude"
            && shown[1]
                .as_str()
                .is_some_and(|l| l.starts_with("Needs you")),
        &format!("the normal window has its name and state only ({shown})"),
        &s,
    )?;
    let card = &s["quick"]["card"];
    check(
        card_title(&s) == "Claude needs you"
            && card["from"] == id
            && !card.to_string().contains(TASK),
        &format!("and the card not its words ({card})"),
        &s,
    )?;
    shot(ctx, &mut run, "agents-private")?;
    run.quit()
}

/// `agents-full`.
pub fn full(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx, "/full", crate::page_full::TITLE)?;
    let id = add_window_agent(ctx, &mut run)?;
    let back = |s: &Value| {
        s["full"]["on"] == false && s["term"]["open"] == true && s["ui"]["page_rect"][1] != 0
    };
    // The panel is open under the page.
    crate::page_full::enter(&mut run)?;
    question(&mut run, id, "Blue or green?")?;
    run.cmd(json!({"do": "card-press", "what": "act"}))?;
    run.wait_for("the terminal by the card's button", WAIT, back)?;
    // The panel is closed.
    run.cmd(json!({"do": "term-hide"}))?;
    crate::page_full::enter(&mut run)?;
    run.cmd(json!({"do": "agent-click", "term": id}))?;
    run.wait_for("the terminal by the row", WAIT, back)?;
    // It has the keys: the stand-in ends on this.
    run.cmd(json!({"do": "type-here", "text": "quit"}))?;
    run.cmd(json!({"do": "press", "key": "enter"}))?;
    run.wait_for("the typed line reached the agent", WAIT, |s| {
        agents(s).is_empty() || is(s, id, "Gone")
    })?;
    run.quit()
}
