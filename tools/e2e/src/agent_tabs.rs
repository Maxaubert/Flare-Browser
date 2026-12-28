//! Agents at work in a tab of their own (docs/chat-plan.md, "an agent works in its own tab").
//!
//! - `hidden-page-probe` (by name): what a page behind the front one still does: its frames, timers, clicks, keys, wheel
//!   and pictures, as it is and when an agent works in it. It prints, and checks nothing.
//! - `agent-tabs`: two agents work in two tabs while the person goes to another tab, room and window. Nothing an agent
//!   does moves the person's view.
//! - `agent-tab-keys`: the person types while an agent works behind.

use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::tabs::{WAIT, check, front_title, ids, open_tab, start, tabs};
use crate::{Ctx, Run};

const PAGE: &str = r#"(() => {
  document.body.insertAdjacentHTML('afterbegin', '<div style="position:fixed;left:0;top:0;background:#fff;z-index:9"><button id=b style="width:200px;height:60px">b</button><input id=i style="width:200px;height:40px"><div id=sm style="height:20px"></div></div>');
  const w = window.p = {raf: 0, timer: 0, clicks: 0, keys: 0, scroll: 0, smooth: 0};
  const f = () => { w.raf++; requestAnimationFrame(f); }; f();
  setInterval(() => w.timer++, 50);
  b.onclick = () => { w.clicks++; requestAnimationFrame(() => w.painted = (w.painted || 0) + 1); };
  i.oninput = () => w.keys++;
  addEventListener('scroll', () => w.scroll++);
  return 1;
})()"#;

fn eval(run: &mut Run, tab: &str, js: &str) -> Result<Value, String> {
    let v = run.cdp_in(
        Some(tab),
        "Runtime.evaluate",
        &json!({"expression": js, "returnByValue": true, "awaitPromise": true}),
    )?;
    Ok(v["result"]["value"].clone())
}

fn measure(run: &mut Run, tab: &str, name: &str) -> Result<(), String> {
    let look = "JSON.stringify({...p, y: scrollY, v: i.value, vis: document.visibilityState, focus: document.hasFocus()})";
    eval(
        run,
        tab,
        "Object.keys(p).forEach((k) => p[k] = 0); i.value = ''; scrollTo(0, 0); 1",
    )?;
    std::thread::sleep(Duration::from_secs(3));
    println!("  {name}: 3 s at rest: {}", eval(run, tab, look)?);
    let mut times = Vec::new();
    let mut step = |run: &mut Run, method: &str, p: Value| -> Result<Value, String> {
        let t0 = Instant::now();
        let r = run.cdp_in(Some(tab), method, &p);
        times.push(format!(
            "{method} {} ms{}",
            t0.elapsed().as_millis(),
            if r.is_err() { " FAILED" } else { "" }
        ));
        Ok(r.unwrap_or_default())
    };
    for kind in ["mouseMoved", "mousePressed", "mouseReleased"] {
        step(
            run,
            "Input.dispatchMouseEvent",
            json!({"type": kind, "x": 50, "y": 20, "button": if kind == "mouseMoved" { "none" } else { "left" }, "clickCount": 1}),
        )?;
    }
    step(run, "Runtime.evaluate", json!({"expression": "i.focus()"}))?;
    step(run, "Input.insertText", json!({"text": "hello"}))?;
    for kind in ["keyDown", "keyUp"] {
        step(
            run,
            "Input.dispatchKeyEvent",
            json!({"type": kind, "key": "a", "code": "KeyA", "text": "a", "windowsVirtualKeyCode": 65}),
        )?;
    }
    step(
        run,
        "Input.dispatchMouseEvent",
        json!({"type": "mouseWheel", "x": 300, "y": 400, "deltaX": 0, "deltaY": 300}),
    )?;
    step(run, "DOM.getDocument", json!({}))?;
    step(run, "Accessibility.getFullAXTree", json!({"depth": 2}))?;
    let shot = step(run, "Page.captureScreenshot", json!({"format": "png"}))?;
    std::thread::sleep(Duration::from_millis(500));
    println!("    after input: {}", eval(run, tab, look)?);
    println!(
        "    picture: {} characters; {}",
        shot["data"].as_str().map_or(0, str::len),
        times.join(", ")
    );
    Ok(())
}

pub fn probe(ctx: &Ctx) -> Result<(), String> {
    let url = format!("{}/tall", ctx.base);
    let mut run = Run::start_with(ctx, &url, &[], |_| Ok(()))?;
    let s = run.wait_for("the tall page", WAIT, |s| front_title(s, "fb-e2e tall"))?;
    let tab = tabs(&s)[0]["id"].as_str().unwrap_or_default().to_string();
    eval(&mut run, &tab, PAGE)?;
    measure(&mut run, &tab, "in front")?;
    run.key("ctrl+t")?;
    run.cmd(json!({"do": "address", "text": format!("{}/page-a", ctx.base)}))?;
    run.wait_for("page a", WAIT, |s| front_title(s, "fb-e2e page a"))?;
    measure(&mut run, &tab, "behind")?;
    run.cmd(json!({"do": "work-tab", "tab": tab, "on": true}))?;
    measure(&mut run, &tab, "behind, worked in")?;
    run.quit()
}

/// `agent-tab-keys` (hidden desktop, `--e2e-focus`): the person types in the page in front while an agent clicks and
/// types in the one behind. Every key of the person's goes to their page, none to the agent's.
pub fn keys(ctx: &Ctx) -> Result<(), String> {
    let url = format!("{}/tall", ctx.base);
    let mut run = Run::start_with(ctx, &url, &["--e2e-focus".into()], |_| Ok(()))?;
    let s = run.wait_for("the tall page", WAIT, |s| front_title(s, "fb-e2e tall"))?;
    let tab = tabs(&s)[0]["id"].as_str().unwrap_or_default().to_string();
    eval(&mut run, &tab, PAGE)?;
    run.key("ctrl+t")?;
    run.cmd(json!({"do": "address", "text": format!("{}/page-a", ctx.base)}))?;
    let s = run.wait_for("page a", WAIT, |s| front_title(s, "fb-e2e page a"))?;
    let mine = s["active"].as_str().unwrap_or_default().to_string();
    eval(&mut run, &mine, PAGE)?;
    run.cmd(json!({"do": "work-tab", "tab": tab, "on": true}))?;
    run.cmd(json!({"do": "pane-focus", "tab": mine}))?;
    eval(&mut run, &mine, "i.focus(); 1")?;
    let mut classes = Vec::new();
    for round in 0..12 {
        for kind in ["mousePressed", "mouseReleased"] {
            // The button, then the field.
            let y = if round % 2 == 0 { 20 } else { 80 };
            let p = json!({"type": kind, "x": 50, "y": y, "button": "left", "clickCount": 1});
            run.cdp_in(Some(&tab), "Input.dispatchMouseEvent", &p)?;
        }
        eval(&mut run, &tab, "i.focus(); 1")?;
        run.cdp_in(Some(&tab), "Input.insertText", &json!({"text": "-"}))?;
        let s = run.cmd(json!({"do": "os-key", "key": "x"}))?;
        classes.push(s["keys_class"].to_string());
        std::thread::sleep(Duration::from_millis(200));
    }
    let agent = eval(&mut run, &tab, "i.value")?;
    let person = eval(&mut run, &mine, "i.value")?;
    println!("  the agent's field {agent}, the person's {person}, the keys at {classes:?}");
    if agent != "-".repeat(12).as_str() {
        return Err(format!(
            "the person's keys went to the agent's page: {agent}"
        ));
    }
    // The hidden desktop's window loses the keys for a moment now and then: not every key has to arrive.
    if person.as_str().is_none_or(|p| p.len() < 6) {
        return Err(format!("the person's page lost the keys: {person}"));
    }
    run.quit()
}

/// One tool call of the agent `who`; the answer may come later.
fn agent(run: &mut Run, who: u64, method: &str, mut params: Value) -> Result<String, String> {
    params["agent"] = json!(who);
    let of = |s: &Value| s["term"]["helper"]["answer"].as_str().map(str::to_string);
    let s = run.cmd(json!({"do": "card", "method": method, "params": params}))?;
    if let Some(a) = of(&s) {
        return Ok(a);
    }
    let s = run.wait_for(&format!("{method}'s answer"), WAIT, |s| of(s).is_some())?;
    Ok(of(&s).unwrap_or_default())
}

/// The same, with `want` in the answer.
fn says(run: &mut Run, who: u64, method: &str, params: Value, want: &str) -> Result<(), String> {
    let a = agent(run, who, method, params)?;
    if a.contains(want) {
        return Ok(());
    }
    Err(format!("{method} of agent {who}, for {want:?}: {a}"))
}

fn begin(run: &mut Run, who: u64) -> Result<(), String> {
    let p = json!({"term": who, "turn": "start"});
    run.cmd(json!({"do": "card", "method": "page", "params": p}))?;
    Ok(())
}

pub fn tabs_of_their_own(ctx: &Ctx) -> Result<(), String> {
    let (a, b) = (11, 12);
    let url = |p: &str| json!({"url": format!("{}{p}", ctx.base)});
    let mut run = start(ctx, "/opener", "fb-e2e opener")?;
    begin(&mut run, a)?;
    open_tab(&mut run, ctx, "/page-b", "fb-e2e page b")?;
    begin(&mut run, b)?;
    let s = open_tab(&mut run, ctx, "/page-c", "fb-e2e page c")?;
    let mine = s["active"].clone();
    let icons = |s: &Value| {
        s["term"]["helper"]["work"]
            .as_object()
            .map_or(0, |o| o.len())
    };
    let stays = |run: &mut Run, what: &str| {
        let s = run.cmd(json!({"do": "noop"}))?;
        check(s["active"] == mine, what, &s)
    };

    // Each reads its own page, not the one in front.
    says(&mut run, a, "page_text", json!({}), "/opener")?;
    says(&mut run, b, "page_text", json!({}), "/page-b")?;
    let s = run.wait_for("two tabs worked in", WAIT, |s| icons(s) == 2)?;
    check(s["active"] == mine, "the view stays", &s)?;

    // A click on a link that opens a new tab: behind, and the agent goes along.
    let link = json!({"text": "a link that opens a new window"});
    says(&mut run, a, "click", link, "clicked")?;
    run.wait_for("the link's tab behind", WAIT, |s| {
        ids(s).len() == 4 && s["active"] == mine
    })?;
    says(
        &mut run,
        a,
        "press",
        json!({"key": "Enter"}),
        "opened a new tab",
    )?;
    says(&mut run, a, "wait", json!({"load": true}), "true")?;
    says(&mut run, a, "page_text", json!({}), "/popup-target")?;

    // The other one goes somewhere, back, and opens a tab.
    says(&mut run, b, "navigate", url("/page-a"), "/page-a")?;
    says(&mut run, b, "wait", json!({"load": true}), "true")?;
    says(&mut run, b, "page_text", json!({}), "/page-a")?;
    says(&mut run, b, "navigate", json!({"action": "back"}), "back")?;
    says(&mut run, b, "wait", json!({"text": "Page B"}), "true")?;
    says(&mut run, b, "open_tab", url("/tall"), "/tall")?;
    says(&mut run, b, "wait", json!({"load": true}), "true")?;
    says(&mut run, b, "scroll", json!({"dy": 400}), "ok")?;
    says(&mut run, b, "screenshot", json!({}), "png")?;
    stays(&mut run, "the view stays through all of it")?;

    // The person goes to another room, then to a private window: both work on, and see nothing of the private one.
    let list = agent(&mut run, a, "tabs", json!({}))?;
    let list: Value = serde_json::from_str(&list).map_err(|e| e.to_string())?;
    let rows = list["result"]["tabs"]
        .as_array()
        .or(list["tabs"].as_array());
    let rows = rows.ok_or(format!("the list: {list}"))?.clone();
    let place = |k: &str| rows.iter().position(|t| t[k] == true).map(|i| i + 1);
    let (yours, front) = (place("yours"), place("front"));
    if rows.len() != 5 || yours.is_none() || front.is_none() || yours == front {
        return Err(format!("the list says whose is whose: {list}"));
    }
    run.cmd(json!({"do": "room-new"}))?;
    crate::rooms::go(&mut run, 1)?;
    run.wait_for("the new room", WAIT, |s| ids(s).len() == 1)?;
    says(&mut run, a, "page_text", json!({}), "/popup-target")?;
    crate::private::open_private(&mut run, 2)?;
    run.cmd(json!({"do": "address", "text": format!("{}/page-c?secret", ctx.base)}))?;
    run.wait_for("the private page", WAIT, |s| {
        front_title(s, "fb-e2e page c")
    })?;
    says(&mut run, b, "page_text", json!({}), "/tall")?;
    if agent(&mut run, b, "tabs", json!({}))?.contains("secret") {
        return Err("an agent saw a private tab".into());
    }
    // The numbers of the list it has still mean the same tabs.
    let n = json!({"number": front});
    says(&mut run, a, "switch_tab", n, "/page-c")?;
    says(&mut run, a, "page_text", json!({}), "/page-c")?;
    let s = run.cmd(json!({"do": "noop"}))?;
    check(
        s["url"].as_str().is_some_and(|u| u.contains("secret")),
        "the private window stays in front",
        &s,
    )?;

    // Its own tab closed: it is told, and does not go on in the person's.
    let n = json!({"numbers": [front]});
    says(&mut run, a, "close_tab", n, "\"own_closed\":true")?;
    says(&mut run, a, "page_text", json!({}), "was closed")?;

    // A link to a file in a new window: the empty tab closes by itself, and the agent is back in its page.
    crate::private::focus(&mut run, 0)?;
    says(&mut run, a, "open_tab", url("/files"), "/files")?;
    says(&mut run, a, "wait", json!({"load": true}), "true")?;
    let link = json!({"text": "a file in a new window"});
    says(&mut run, a, "click", link, "clicked")?;
    run.wait_for("the download, and its tab gone", WAIT, |s| {
        s["downloads"]["items"]
            .as_array()
            .is_some_and(|d| !d.is_empty())
            && !s["tabs"].to_string().contains("steady.bin")
    })?;
    says(
        &mut run,
        a,
        "press",
        json!({"key": "Enter"}),
        "closed again",
    )?;
    says(&mut run, a, "page_text", json!({}), "/files")?;

    // The turns end: no page is kept going.
    for who in [a, b] {
        let p = json!({"term": who, "phase": "stop"});
        run.cmd(json!({"do": "card", "method": "turn", "params": p}))?;
    }
    run.wait_for("nobody at work", WAIT, |s| icons(s) == 0)?;
    run.quit()
}
