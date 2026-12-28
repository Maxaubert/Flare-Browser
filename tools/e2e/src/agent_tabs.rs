//! Agents at work in a tab of their own (docs/chat-plan.md, "an agent works in its own tab").
//!
//! - `hidden-page-probe` (by name): what a page behind the front one still does: its frames, timers, clicks, keys, wheel
//!   and pictures, as it is and when an agent works in it. It prints, and checks nothing.

use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::tabs::{WAIT, front_title, tabs};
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
