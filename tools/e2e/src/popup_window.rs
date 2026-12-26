//! `popup-window`: a window a page opens after a click is a real window of that page, in a tab.
//!
//! - It has its `window.opener`, answers it, and its `window.close()` ends the tab with the opener in front again (how
//!   a "sign in with" popup works).
//! - The ad blocker covers its very first page: the request and the hide rules.
//! - A blank window the page writes into, and then sends somewhere, shows both.
//! - A form that opens a new window keeps what it sent (a POST stays a POST).

use serde_json::{Value, json};

use crate::adblock::{ad_answer, ad_page, start_blocking};
use crate::tabs::{WAIT, active, check, front_title, tabs, typed, views_follow_front};
use crate::{Ctx, Run};

/// Runs `js` in the page in front as after the person's click.
fn clicked(run: &mut Run, js: &str) -> Result<(), String> {
    run.cdp(
        "Runtime.evaluate",
        &json!({"expression": format!("{js}; 1"), "userGesture": true}),
    )?;
    Ok(())
}

fn window(run: &mut Run, title: &str) -> Result<Value, String> {
    run.wait_for(&format!("the window {title}"), WAIT, |s| {
        tabs(s).len() == 2
            && s["active_index"] == 1
            && front_title(s, title)
            && views_follow_front(s)
    })
}

/// The page in front ends itself, and its opener is in front again.
fn ends_itself(run: &mut Run, title: &str) -> Result<Value, String> {
    // A page is gone before its answer comes: it closes a moment after the script.
    clicked(run, "setTimeout(() => window.close(), 50)")?;
    run.wait_for("the opener in front again", WAIT, |s| {
        tabs(s).len() == 1 && active(s) == "t1" && front_title(s, title) && views_follow_front(s)
    })
}

/// The ad blocker in the page in front, which has not been loaded again: the ad is refused, its box hidden by the
/// page's script, and that script ran once (each run adds a `y` to the mark).
fn ads_go(run: &mut Run, s: &Value) -> Result<(), String> {
    let ads = ad_answer(run)?;
    check(ads == "blocked", &format!("the popup's ad was {ads}"), s)?;
    run.script_until(
        false,
        "the ad box hidden by one script",
        "[getComputedStyle(document.getElementById('ad-box')).display, document.documentElement.dataset.fbMark]",
        WAIT,
        |v| *v == json!(["none", "y"]),
    )?;
    Ok(())
}

pub fn run(ctx: &Ctx) -> Result<(), String> {
    let ad = ad_page(ctx)?;
    let mut run = start_blocking(ctx)?;
    run.cmd(json!({"do": "address", "text": typed(ctx, "/signin")}))?;
    run.wait_for("the page that signs in", WAIT, |s| {
        front_title(s, "fb-e2e signin")
    })?;

    clicked(
        &mut run,
        &format!("window.open('{ad}', 'signin', 'width=500,height=600')"),
    )?;
    let s = window(&mut run, "fb-e2e ad page")?;
    ads_go(&mut run, &s)?;
    let opener = run.script(
        false,
        "window.opener ? (window.opener.postMessage('ok', '*'), 'yes') : 'no'",
    )?;
    check(opener == "yes", "the popup has its opener", &s)?;
    ends_itself(&mut run, "fb-e2e signed in ok")?;

    clicked(
        &mut run,
        "window.w = window.open('', 'blank', 'width=400,height=400'); w.document.title = 'fb-e2e written'",
    )?;
    let s = window(&mut run, "fb-e2e written")?;
    check(
        tabs(&s)[0]["opened"] == 2,
        "the opener counts its windows",
        &s,
    )?;
    clicked(&mut run, "window.opener.w.location = '/page-b'")?;
    window(&mut run, "fb-e2e page b")?;
    ends_itself(&mut run, "fb-e2e signed in ok")?;

    // The other ways a page opens one. The server's other name is another site, which the hide rule does not name: the
    // page that opens the last one is there.
    let other = typed(ctx, "/signin").replacen("127.0.0.1", "localhost", 1);
    for (how, js) in [
        (
            "blank, then sent",
            format!("window.w = window.open('', 'c', 'width=400'); w.location = '{ad}'"),
        ),
        (
            "no opener",
            format!("window.open('{ad}', '_blank', 'noopener')"),
        ),
        (
            "redirected",
            format!("window.open('/redirect?to={ad}', 'e', 'width=400')"),
        ),
        (
            "another site",
            format!("window.open('{ad}', 'd', 'width=400')"),
        ),
    ] {
        println!("  a window: {how}");
        if how == "another site" {
            run.cmd(json!({"do": "address", "text": other}))?;
            run.wait_for("the opener on another site", WAIT, |s| {
                front_title(s, "fb-e2e signin")
                    && s["url"]
                        .as_str()
                        .is_some_and(|u| u.contains("//localhost:"))
            })?;
        }
        clicked(&mut run, &js)?;
        let s = window(&mut run, "fb-e2e ad page")?;
        ads_go(&mut run, &s)?;
        run.cmd(json!({"do": "close", "index": 1}))?;
        run.wait_for("the opener again", WAIT, |s| {
            tabs(s).len() == 1 && views_follow_front(s)
        })?;
    }

    crate::glance::click(&mut run, "send", 0)?;
    window(&mut run, "fb-e2e sent by POST")?;
    run.quit()
}
