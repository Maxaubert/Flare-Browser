//! Pages this PC serves itself (docs/localhost.md), against the real engine, with `--e2e-local-tools`.
//!
//! - `local-chip` (dark) and `local-chip-light`: an address on the terminal's screen is offered in its header; a click
//!   opens it beside the page with the keys left in the terminal, and the offer goes; the x hides one for good.
//! - `local-wait`: a tab at a closed port waits, and loads once when a server comes there; so does one whose server
//!   takes the connection and says nothing; a file is downloaded once and nothing waits.
//! - `local-errors` (dark) and `local-errors-light`: a page's first error, a console error and a failed request are
//!   counted once each, again after a reload, and never on a clean page, another site, or without the tools.
//! - `local-bridge`: the store's button works before and after local pages, on a local store too: one DevTools domain
//!   serves both.
//! - `local-sleep`: a watched page sleeps as any other.
//! - `local-send`: a click on the count sends the errors to the agent once.
//! - `local-send-server`: with a server in the terminal the agent starts in a tab of its own, the server gets nothing
//!   typed, its row goes back to it, and a next click goes to the agent that runs. The card's button types nothing into
//!   the server either.
//! - `local-send-fails`: an agent that does not come leaves the terminal as it was, and a card says so.
//! - `local-send-waits`: one that runs but waits for the person keeps its tab, and the next click starts no other.
//! - `local-send-coming`: one that was just started gets the errors once it is connected, in its own tab.
//! - `local-link`: a page's link to a server that is not there is no wait.

use std::ffi::OsString;
use std::io::Read;
use std::net::TcpListener;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::omni::shot_path;
use crate::server::{hits, start_at};
use crate::tabs::{WAIT, check, front_title};
use crate::{Ctx, Run, check_park};

const FLAG: &str = "--e2e-local-tools";
const BROKEN: &str = "fb-e2e broken";
const CLEAN: &str = "fb-e2e clean";
const START: Duration = Duration::from_secs(45);

fn start_plain(ctx: &Ctx, url: &str, flags: &[&str], settings: Value) -> Result<Run, String> {
    let flags: Vec<OsString> = flags.iter().map(OsString::from).collect();
    Run::start_with(ctx, url, &flags, |p| {
        std::fs::write(p.join("settings.json"), settings.to_string())
    })
}

fn start(ctx: &Ctx, url: &str, look: &str) -> Result<Run, String> {
    start_plain(
        ctx,
        url,
        &[FLAG],
        json!({"appearance": look, "accent": "#5b8cff"}),
    )
}

fn go(run: &mut Run, url: &str, title: &str) -> Result<Value, String> {
    run.cmd(json!({"do": "address", "text": url}))?;
    run.wait_for(&format!("{url}: {title}"), WAIT, |s| {
        front_title(s, title) && s["url"] == url && s["bar"]["loading"] == false
    })
}

fn shot(ctx: &Ctx, run: &mut Run, name: &str) -> Result<(), String> {
    std::thread::sleep(Duration::from_millis(400));
    let path = shot_path(ctx, run, name)?;
    run.cmd(json!({"do": "snapshot", "path": path.to_string_lossy()}))?;
    println!("    shot: {}", path.display());
    Ok(())
}

/// A port nothing listens on.
fn closed_port() -> Result<u16, String> {
    let l = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    Ok(l.local_addr().map_err(|e| e.to_string())?.port())
}

fn local(s: &Value) -> &Value {
    &s["local"]
}

/// The kinds of the page's errors, in order.
fn kinds(s: &Value) -> Vec<&str> {
    let all = local(s)["issues"].as_array();
    let mut k: Vec<&str> = all
        .into_iter()
        .flatten()
        .filter_map(|i| i["kind"].as_str())
        .collect();
    k.sort_unstable();
    k
}

const ALL_THREE: [&str; 3] = ["Console", "Exception", "Request"];

// ---- the chip ----

pub fn chip(ctx: &Ctx) -> Result<(), String> {
    chip_in(ctx, "dark")
}

pub fn chip_light(ctx: &Ctx) -> Result<(), String> {
    chip_in(ctx, "light")
}

/// Prints `url` in the terminal (the typed line holds it in two parts, so only the output is a link).
fn echo(run: &mut Run, url: &str) -> Result<(), String> {
    let rest = url.trim_start_matches("http:");
    crate::term::run_line(run, &format!("echo ('http:' + '{rest}')"), url)?;
    Ok(())
}

/// `local-chip-focus` (hidden desktop, `--e2e-focus`): with the real focus the new pane's page does not take the keys.
pub fn chip_focus(ctx: &Ctx) -> Result<(), String> {
    chip_with(ctx, "dark", &[FLAG, "--e2e-focus"])
}

/// `local-sleep`: a watched page still sleeps, and its errors are counted anew when it comes back.
pub fn sleep(ctx: &Ctx) -> Result<(), String> {
    let flags = [
        FLAG,
        "--sleep-after-ms",
        "1000",
        "--discard-after-ms",
        "5000",
    ];
    let mut run = start_plain(ctx, &format!("{}/broken", ctx.base), &flags, json!({}))?;
    run.wait_for("the three errors", START, three)?;
    run.key("ctrl+t")?;
    let first = |s: &Value| s["tabs"][0]["probe"]["suspended"] == true;
    run.wait_for("the watched page suspended", WAIT, first)?;
    run.wait_for("its view closed", WAIT, |s| s["tabs"][0]["asleep"] == true)?;
    run.cmd(json!({"do": "pick", "index": 0}))?;
    run.wait_for("the three errors after the wake", WAIT, three)?;
    run.quit()
}

fn chip_in(ctx: &Ctx, look: &str) -> Result<(), String> {
    chip_with(ctx, look, &[FLAG])
}

fn chip_with(ctx: &Ctx, look: &str, flags: &[&str]) -> Result<(), String> {
    // The page in front is another site's.
    let mut run = start_plain(
        ctx,
        &format!("{}/boot", ctx.ad_base),
        flags,
        json!({"appearance": look, "accent": "#5b8cff"}),
    )?;
    let s = run.wait_for("the page", START, |s| front_title(s, "fb-e2e boot"))?;
    check_park(&s)?;
    crate::term::open(&mut run)?;
    run.cmd(json!({"do": "term-dock", "place": "bottom"}))?;
    let url = format!("{}/clean", ctx.base);
    let port = ctx.base.rsplit(':').next().unwrap_or_default();
    echo(&mut run, &url)?;
    let want = format!("127.0.0.1:{port}/clean");
    let s = run.wait_for("the offer", WAIT, |s| local(s)["offer"] == want.as_str())?;
    check(
        s["term"]["focused"] == true,
        "the terminal has the keys",
        &s,
    )?;
    shot(ctx, &mut run, &format!("local-chip-{look}"))?;
    // Its tooltip has the whole address.
    let at = |i: usize| s["local"]["offer_box"][i].as_f64().unwrap_or(0.0);
    let (x, y) = ((at(0) + 20.0) as i64, (at(1) + at(3) / 2.0) as i64);
    run.cmd(json!({"do": "hover-at", "x": x, "y": y}))?;
    let tip = format!("Open {url} beside the page");
    run.wait_for("the offer's tooltip", WAIT, |s| {
        s["extensions"]["tip"]["want"] == tip.as_str()
            || s["extensions"]["tip"]["shown"] == tip.as_str()
    })?;
    run.cmd(json!({"do": "term-offer"}))?;
    let s = run.wait_for("the page beside", WAIT, |s| {
        s["split"]["panes"].as_array().map_or(0, Vec::len) == 2
            && front_title(s, CLEAN)
            && s["url"] == url.as_str()
    })?;
    check(local(&s)["offer"] == "", "no offer of a page on show", &s)?;
    let s = run.state().unwrap_or(s);
    check(
        s["term"]["focused"] == true,
        "the terminal still has the keys",
        &s,
    )?;
    check_park(&s)?;
    shot(ctx, &mut run, &format!("local-chip-open-{look}"))?;
    // Another one, refused: it does not come back.
    let other = format!("http://localhost:{}/", closed_port()?);
    let label = other
        .trim_start_matches("http://")
        .trim_end_matches('/')
        .to_string();
    echo(&mut run, &other)?;
    run.wait_for("the other offer", WAIT, |s| {
        local(s)["offer"] == label.as_str()
    })?;
    // A narrow panel: the words are cut, the x stays.
    run.cmd(json!({"do": "term-dock", "place": "right"}))?;
    // The parked window is laid out as it draws: the second picture has the panes in their new place.
    shot(ctx, &mut run, &format!("local-chip-right-{look}"))?;
    shot(ctx, &mut run, &format!("local-chip-right-{look}"))?;
    run.cmd(json!({"do": "term-offer", "open": false}))?;
    let gone = |s: &Value| local(s)["offer"] != label.as_str();
    run.wait_for("the offer refused", WAIT, gone)?;
    echo(&mut run, &other)?;
    std::thread::sleep(Duration::from_millis(500));
    let s = run.cmd(json!({"do": "noop"}))?;
    check(gone(&s), "a refused address stays away", &s)?;
    check(
        s["tabs"].as_array().map_or(0, Vec::len) == 2,
        "the x opened nothing",
        &s,
    )?;
    run.quit()
}

// ---- the wait ----

pub fn wait(ctx: &Ctx) -> Result<(), String> {
    for host in ["127.0.0.1", "localhost"] {
        let port = closed_port()?;
        let path = format!("/clean?wait={port}");
        let url = format!("http://{host}:{port}{path}");
        let mut run = start(ctx, &url, "dark")?;
        let name = format!("{host}:{port}");
        let waits = |s: &Value| local(s)["waiting"][0] == name.as_str();
        let s = run.wait_for(&format!("waiting for {name}"), START, waits)?;
        check_park(&s)?;
        if host == "localhost" {
            shot(ctx, &mut run, "local-wait")?;
        }
        // A few tries at the closed port load nothing.
        std::thread::sleep(Duration::from_secs(3));
        let s = run.cmd(json!({"do": "noop"}))?;
        check(waits(&s), "it still waits", &s)?;
        start_at("127.0.0.1", port).map_err(|e| format!("the late server: {e}"))?;
        let t = Instant::now();
        let s = run.wait_for("the page of the late server", WAIT, |s| {
            front_title(s, CLEAN) && local(s)["waiting"][0].is_null()
        })?;
        println!("    {name}: loaded {:?} after its server came", t.elapsed());
        check(s["url"] == url.as_str(), "the same address", &s)?;
        std::thread::sleep(Duration::from_secs(2));
        check(
            hits(&path) == 1,
            &format!("one request for the page, not {}", hits(&path)),
            &s,
        )?;
        run.quit()?;
    }
    no_answer(ctx)?;
    file(ctx)
}

/// A server that takes the connection and closes it with no answer (one that is starting).
fn no_answer(ctx: &Ctx) -> Result<(), String> {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    let l = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    let port = l.local_addr().map_err(|e| e.to_string())?.port();
    let (ready, asked) = (
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicUsize::new(0)),
    );
    let (r, a) = (Arc::clone(&ready), Arc::clone(&asked));
    std::thread::spawn(move || {
        for mut c in l.incoming().flatten() {
            let mut head = [0u8; 2048];
            let n = c.read(&mut head).unwrap_or(0);
            if n == 0 {
                continue; // a probe
            }
            a.fetch_add(1, Ordering::SeqCst);
            if r.load(Ordering::SeqCst) {
                let _ = crate::server::plain_page(&mut c, CLEAN);
            }
        }
    });
    let mut run = start(ctx, &format!("http://127.0.0.1:{port}/starting"), "dark")?;
    run.wait_for("the wait for a server that says nothing", START, |s| {
        local(s)["waiting"][0] == format!("127.0.0.1:{port}").as_str()
    })?;
    std::thread::sleep(Duration::from_secs(8));
    let n = asked.load(Ordering::SeqCst);
    println!("    a server that says nothing was asked {n} times in 8 s");
    // The engine asks some times for each load.
    if !(2..=40).contains(&n) {
        return Err(format!("asked {n} times in 8 s: not a slow retry"));
    }
    ready.store(true, Ordering::SeqCst);
    run.wait_for("its page once it is ready", Duration::from_secs(25), |s| {
        front_title(s, CLEAN) && local(s)["waiting"][0].is_null()
    })?;
    run.quit()
}

/// A local link to a file: its load ends as a failed one, and it must be asked for once.
fn file(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx, &format!("{}/clean", ctx.base), "dark")?;
    run.wait_for("the clean page", START, |s| front_title(s, CLEAN))?;
    let before = hits("/file.bin?local");
    run.cmd(json!({"do": "address", "text": format!("{}/file.bin?local", ctx.base)}))?;
    let t = Instant::now();
    while hits("/file.bin?local") == before && t.elapsed() < WAIT {
        std::thread::sleep(Duration::from_millis(100));
    }
    std::thread::sleep(Duration::from_secs(4));
    let s = run.cmd(json!({"do": "noop"}))?;
    check(
        local(&s)["waiting"][0].is_null() && hits("/file.bin?local") == before + 1,
        &format!("a file is asked for once ({})", hits("/file.bin?local")),
        &s,
    )?;
    run.quit()
}

// ---- the errors ----

pub fn errors(ctx: &Ctx) -> Result<(), String> {
    errors_in(ctx, "dark")
}

pub fn errors_light(ctx: &Ctx) -> Result<(), String> {
    errors_in(ctx, "light")
}

fn three(s: &Value) -> bool {
    local(s)["total"] == 3 && kinds(s) == ALL_THREE && local(s)["label"] == "3"
}

fn errors_in(ctx: &Ctx, look: &str) -> Result<(), String> {
    let broken = format!("{}/broken", ctx.base);
    let mut run = start(ctx, &broken, look)?;
    let s = run.wait_for("the three errors", START, |s| {
        front_title(s, BROKEN) && three(s)
    })?;
    check_park(&s)?;
    println!("    {}", local(&s)["issues"]);
    check(
        local(&s)["button"][1].as_f64().unwrap_or(0.0) > 20.0,
        "the count shows",
        &s,
    )?;
    shot(ctx, &mut run, &format!("local-errors-{look}"))?;
    // Late ones do not come: each was counted once.
    std::thread::sleep(Duration::from_secs(1));
    let s = run.cmd(json!({"do": "noop"}))?;
    check(three(&s), &format!("still three: {}", local(&s)), &s)?;
    // A reload starts again.
    let loads = s["loaded"].as_u64().unwrap_or(0);
    run.cmd(json!({"do": "chord", "key": "f5"}))?;
    let again = |s: &Value| s["loaded"].as_u64().unwrap_or(0) > loads && three(s);
    run.wait_for("the same three after a reload", WAIT, again)?;
    // A click in the page adds one.
    run.script(false, "setTimeout(() => console.error('late'), 0); 1")?;
    run.wait_for("a later one", WAIT, |s| local(s)["label"] == "4")?;
    // A flood, with a text too long to read in it: every one counts.
    run.script(
        false,
        "for (let i = 0; i < 3000; i++) { console.log('x'.repeat(2000)); console.error('e' + i); } \
         setTimeout(() => console.error('y'.repeat(300000)), 4000); 1",
    )?;
    let t = Instant::now();
    run.wait_for("the flood's count", WAIT, |s| local(s)["label"] == "99+")?;
    println!("    99+ after {:?}", t.elapsed());
    // The rest of a flood is told with the next error.
    run.wait_for("every error of a flood", WAIT, |s| {
        local(s)["total"] == 3005 && local(s)["label"] == "99+"
    })?;
    println!("    3000 errors and logs counted after {:?}", t.elapsed());
    let clean = |s: &Value| local(s)["total"] == 0 && local(s)["label"] == "";
    for (url, title) in [
        (format!("{}/clean", ctx.base), CLEAN),
        (broken.clone(), BROKEN),
        (format!("{}/broken", ctx.ad_base), BROKEN),
    ] {
        go(&mut run, &url, title)?;
        std::thread::sleep(Duration::from_millis(800));
        let s = run.cmd(json!({"do": "noop"}))?;
        let ok = if url == broken { three(&s) } else { clean(&s) };
        check(ok, &format!("{url}: {}", local(&s)), &s)?;
    }
    // The window at its smallest: the address keeps its room.
    go(&mut run, &broken, BROKEN)?;
    run.cmd(json!({"do": "resize", "w": 560, "h": 500}))?;
    shot(ctx, &mut run, &format!("local-errors-small-{look}"))?;
    run.quit()?;
    if look == "light" {
        return Ok(());
    }
    // Without the tools nothing is heard.
    let mut run = start_plain(ctx, &broken, &[], json!({}))?;
    run.wait_for("the broken page", START, |s| front_title(s, BROKEN))?;
    std::thread::sleep(Duration::from_secs(1));
    let s = run.cmd(json!({"do": "noop"}))?;
    check(clean(&s), "nothing without the tools", &s)?;
    run.quit()
}

// ---- the store's button ----

pub fn bridge(ctx: &Ctx) -> Result<(), String> {
    for base in [&ctx.ad_base, &ctx.base] {
        let (endpoint, id) = crate::ext_install::fake_store()?;
        let site = format!("{base}/store");
        let page = format!("{site}/detail/fb-probe/{id}");
        let flags = [
            "--ext-store-endpoint",
            &endpoint,
            "--ext-store-site",
            &site,
            FLAG,
        ];
        let mut run = start_plain(ctx, &format!("{}/broken", ctx.base), &flags, json!({}))?;
        let errors = |run: &mut Run| run.wait_for("the page's errors", START, three);
        errors(&mut run)?;
        for round in 0..2 {
            store_answers(&mut run, &page, &id)?;
            go(&mut run, &format!("{}/broken", ctx.base), BROKEN)?;
            errors(&mut run)?;
            println!("    {base}, round {round}: the store answers and the errors are heard");
        }
        // The script has no way to the app on a local page.
        let v = run.script(false, "typeof fbBridge")?;
        check(v == "undefined", "no bridge on the page", &v)?;
        store_answers(&mut run, &page, &id)?;
        run.quit()?;
    }
    Ok(())
}

/// The store's page opens and its button brings the install dialog (its click goes through the bridge).
fn store_answers(run: &mut Run, page: &str, id: &str) -> Result<(), String> {
    run.cmd(json!({"do": "address", "text": page}))?;
    run.wait_for("the store page's bridge", Duration::from_secs(30), |s| {
        s["extensions"]["store_page"] == id
            && s["title"] == crate::server::STORE_TITLE
            && s["loading"].is_null()
            && s["extensions"]["store_bridged"]
                .as_array()
                .is_some_and(|b| b.iter().any(|t| *t == s["active"]))
    })?;
    crate::ext_install::click_store_button(run)?;
    run.wait_for("the install dialog", Duration::from_secs(30), |s| {
        s["extensions"]["dialog"]["mode"] == "prompt"
    })?;
    run.cmd(json!({"do": "press", "key": "escape"}))?;
    run.wait_for("the dialog gone", WAIT, |s| {
        s["extensions"]["dialog"].is_null()
    })?;
    Ok(())
}

/// A page's link to a server that is not there.
pub fn link(ctx: &Ctx) -> Result<(), String> {
    let page = format!("{}/boot", ctx.ad_base);
    let mut run = start(ctx, &page, "dark")?;
    run.wait_for("the page", START, |s| front_title(s, "fb-e2e boot"))?;
    let url = format!("http://localhost:{}/reset?all=1", closed_port()?);
    let nothing = |run: &mut Run, what: &str| {
        std::thread::sleep(Duration::from_secs(4));
        let s = run.cmd(json!({"do": "noop"}))?;
        check(local(&s)["waiting"][0].is_null(), what, &s)
    };
    run.script(false, &format!("location.href = '{url}'; 1"))?;
    run.wait_for("the failed page", WAIT, |s| {
        s["url"] == url.as_str() && s["bar"]["loading"] == false
    })?;
    nothing(&mut run, "a page's link is no wait")?;
    run.cmd(json!({"do": "chord", "key": "f5"}))?;
    nothing(&mut run, "nor its reload")?;
    // The person's own Enter there.
    run.cmd(json!({"do": "address", "text": url}))?;
    run.wait_for("the person's own address waits", WAIT, |s| {
        local(s)["waiting"][0].is_string()
    })?;
    // Another site, and its link back to the same address.
    go(&mut run, &page, "fb-e2e boot")?;
    run.script(false, &format!("location.href = '{url}'; 1"))?;
    run.wait_for("the failed page again", WAIT, |s| {
        s["url"] == url.as_str() && s["bar"]["loading"] == false
    })?;
    nothing(&mut run, "a site's link back is no wait")?;
    run.quit()
}

// ---- the send ----

/// The page with errors and, in the terminal, a server that says what is typed into it. Gives its terminal tab.
/// The page with the three errors, counted.
pub(crate) fn broken(ctx: &Ctx) -> Result<Run, String> {
    let mut run = start(ctx, &format!("{}/broken", ctx.base), "dark")?;
    run.wait_for("the three errors", START, three)?;
    Ok(run)
}

fn with_server(ctx: &Ctx, look: &str) -> Result<Run, String> {
    let mut run = start(ctx, &format!("{}/broken", ctx.base), look)?;
    run.wait_for("the three errors", START, three)?;
    std::thread::sleep(Duration::from_secs(2));
    crate::term::open(&mut run)?;
    let server = "node -e \"process.stdin.on('data', () => console.log('was' + ' typed')); \
                  console.log('server' + ' up')\"";
    crate::term::run_line(&mut run, server, "server up")?;
    Ok(run)
}

/// The terminal has the keys while it shows, Ctrl+Space too.
fn hide_terminal(run: &mut Run) -> Result<(), String> {
    run.key("ctrl+`")?;
    run.wait_for("the panel hidden", WAIT, |s| s["term"]["open"] == false)?;
    Ok(())
}

fn term_tabs(s: &Value) -> &[Value] {
    let tabs = s["term"]["panel"]["tabs"].as_array();
    tabs.map_or(&[], Vec::as_slice)
}

/// The row of the terminal with no agent: a click brings the server back, and nothing was typed into it.
fn back_to_server(run: &mut Run) -> Result<(), String> {
    let s = run.wait_for("the server's row", WAIT, |s| s["terminals"][0].is_u64())?;
    run.cmd(json!({"do": "agent-click", "term": s["terminals"][0]}))?;
    let s = run.wait_for("the server in front", WAIT, |s| {
        crate::term::has_row(s, "server up")
    })?;
    let typed = |s: &Value| {
        crate::term::screen(s)
            .iter()
            .any(|r| r.contains("was typed"))
    };
    check(!typed(&s), "nothing was typed into the server", &s)
}

fn sent_is(s: &Value, n: usize) -> bool {
    s["quick"]["sent"].as_array().map_or(0, Vec::len) == n && s["quick"]["held"].is_null()
}

pub fn send_server(ctx: &Ctx) -> Result<(), String> {
    let mut run = with_server(ctx, "dark")?;
    run.cmd(json!({"do": "term-start", "command": crate::quick::lines(ctx)}))?;
    run.cmd(json!({"do": "issues-send"}))?;
    let s = run.wait_for("the agent in a tab of its own", WAIT, |s| {
        term_tabs(s).len() == 2 && s["quick"]["held"].is_string()
    })?;
    check(s["card"]["shown"] != true, "no card", &s)?;
    run.wait_for("the errors sent", Duration::from_secs(40), |s| {
        sent_is(s, 1)
    })?;
    shot(ctx, &mut run, "local-send-server")?;
    back_to_server(&mut run)?;
    // The guard against a double click.
    std::thread::sleep(Duration::from_secs(2));
    run.cmd(json!({"do": "issues-send"}))?;
    let s = run.wait_for("sent to the agent behind", WAIT, |s| sent_is(s, 2))?;
    check(term_tabs(&s).len() == 2, "no third tab", &s)?;
    std::thread::sleep(Duration::from_secs(1));
    back_to_server(&mut run)?;
    run.quit()?;
    // The bar's own text with the server in front: refused, and the card's button starts beside it.
    let mut run = with_server(ctx, "dark")?;
    run.cmd(json!({"do": "term-start", "command": crate::quick::lines(ctx)}))?;
    hide_terminal(&mut run)?;
    crate::quick::open_bar(ctx, &mut run, "local-send-bar")?;
    run.cmd(json!({"do": "type-here", "text": "hello there"}))?;
    run.cmd(json!({"do": "press", "key": "enter"}))?;
    run.wait_for("the card", WAIT, |s| {
        s["quick"]["card"]["action"] == "Start Claude" && s["card"]["shown"] == true
    })?;
    std::thread::sleep(Duration::from_millis(600));
    run.cmd(json!({"do": "card-press", "what": "act"}))?;
    let s = run.wait_for("the text sent", Duration::from_secs(40), |s| sent_is(s, 1))?;
    check(term_tabs(&s).len() == 2, "a tab of its own", &s)?;
    // Its agent ends: the server still has its row.
    let agent = s["agents"][0]["id"].clone();
    run.cmd(json!({"do": "term-close-tab", "index": 1}))?;
    let s = run.wait_for("one tab, no rows", WAIT, |s| {
        term_tabs(s).len() == 1 && s["agents"][0].is_null() && s["terminals"][0].is_null()
    })?;
    check(agent.is_u64(), "the agent had a row", &s)?;
    run.cmd(json!({"do": "term-new-tab"}))?;
    run.wait_for(
        "two terminals with a row each",
        Duration::from_secs(40),
        |s| {
            let rows = |k: &str| s[k].as_array().map_or(0, Vec::len);
            rows("terminals") + rows("agents") == 2
        },
    )?;
    back_to_server(&mut run)?;
    run.quit()
}

pub fn send_fails(ctx: &Ctx) -> Result<(), String> {
    let mut run = with_server(ctx, "dark")?;
    run.cmd(json!({"do": "term-start", "command": "echo no-agent"}))?;
    run.cmd(json!({"do": "issues-send"}))?;
    run.wait_for("the agent's tab", WAIT, |s| term_tabs(s).len() == 2)?;
    // Another click while it waits says so.
    std::thread::sleep(Duration::from_millis(2100));
    run.cmd(json!({"do": "issues-send"}))?;
    run.wait_for("the card that it waits", WAIT, |s| {
        s["card"]["shown"] == true && s["quick"]["card"]["title"] == "Claude is starting"
    })?;
    let s = run.wait_for("the card that it failed", Duration::from_secs(30), |s| {
        s["quick"]["card"]["title"] == "Claude did not start"
    })?;
    check(
        term_tabs(&s).len() == 1 && sent_is(&s, 0) && crate::term::has_row(&s, "server up"),
        "the server is in front again, alone",
        &s,
    )?;
    shot(ctx, &mut run, "local-send-fails")?;
    crate::quick::card_shot(ctx, &mut run, "local-send-fails-card", |_| true)?;
    hide_terminal(&mut run)?;
    run.cmd(json!({"do": "chord", "key": "ctrl+space"}))?;
    let s = run.wait_for("the bar", WAIT, |s| s["quick"]["state"] == "open")?;
    check(s["quick"]["text"] == "", "the bar opens empty", &s)?;
    run.quit()
}

/// A stand-in for Claude Code under its own name (Node's program copied): `js` runs in it. The name's halves are apart,
/// so that nothing on the screen is taken for the program's own words.
fn named_claude(run: &Run, js: &str) -> Result<String, String> {
    let node = std::process::Command::new("node")
        .args(["-p", "process.execPath"])
        .output()
        .map_err(|e| format!("node: {e}"))?;
    let node = String::from_utf8_lossy(&node.stdout).trim().to_string();
    let to = run.profile().join("claude.exe");
    std::fs::copy(&node, &to).map_err(|e| format!("{node}: {e}"))?;
    Ok(format!("& '{}' -e \"{js}\"", to.display()))
}

pub fn send_waits(ctx: &Ctx) -> Result<(), String> {
    let mut run = with_server(ctx, "light")?;
    let asks = named_claude(
        &run,
        "console.log('sign' + ' in please'); setInterval(() => 0, 1000)",
    )?;
    run.cmd(json!({"do": "term-start", "command": asks}))?;
    run.cmd(json!({"do": "issues-send"}))?;
    let not_ready = |s: &Value| {
        s["quick"]["card"]["title"] == "Claude is not ready"
            && s["quick"]["card"]["action"] == "Open terminal"
            && s["quick"]["held"].is_null()
    };
    let s = run.wait_for(
        "the card that it is not ready",
        Duration::from_secs(40),
        not_ready,
    )?;
    let kept = |s: &Value| {
        term_tabs(s).len() == 2 && crate::term::has_row(s, "sign in please") && sent_is(s, 0)
    };
    check(kept(&s), "its tab stays in front", &s)?;
    shot(ctx, &mut run, "local-send-waits")?;
    crate::quick::card_shot(ctx, &mut run, "local-send-waits-card", |_| true)?;
    run.cmd(json!({"do": "issues-send"}))?;
    let s = run.wait_for("the errors wait for it", WAIT, |s| {
        s["quick"]["held"].is_string()
    })?;
    check(term_tabs(&s).len() == 2, "no third tab", &s)?;
    let s = run.wait_for("the card again", Duration::from_secs(30), not_ready)?;
    check(kept(&s), "its tab stays again", &s)?;
    run.quit()
}

pub fn send_coming(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx, &format!("{}/broken", ctx.base), "dark")?;
    run.wait_for("the three errors", START, three)?;
    std::thread::sleep(Duration::from_secs(2));
    // It draws at once, and connects its helper later.
    let js = crate::quick::lines(ctx)
        .trim_start_matches("node -e \"")
        .trim_end_matches('"')
        .replace(
            "globalThis.mcp =",
            "console.log('up' + ' now'); setTimeout(() => globalThis.mcp =",
        )
        .replace("'ignore'] });", "'ignore'] }), 5000);");
    let late = named_claude(&run, &js)?;
    run.cmd(json!({"do": "term-start", "command": late}))?;
    run.key("ctrl+`")?;
    let s = run.wait_for("the agent's first words", Duration::from_secs(40), |s| {
        crate::term::has_row(s, "up now") && s["term"]["panel"]["tabs"][0]["loading"].is_null()
    })?;
    check(term_tabs(&s).len() == 1, "one tab", &s)?;
    run.cmd(json!({"do": "issues-send"}))?;
    let s = run.wait_for("the errors wait", WAIT, |s| s["quick"]["held"].is_string())?;
    check(term_tabs(&s).len() == 1, "no second agent", &s)?;
    let s = run.wait_for("the errors sent", Duration::from_secs(40), |s| {
        sent_is(s, 1)
    })?;
    check(term_tabs(&s).len() == 1, "in its own tab", &s)?;
    run.wait_for("it read them", WAIT, |s| {
        crate::quick::got(s, 1).is_some_and(|r| r.contains("The page"))
    })?;
    run.quit()
}

pub fn send(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx, &format!("{}/broken", ctx.base), "dark")?;
    run.wait_for("the three errors", START, three)?;
    // The launch's background start runs 1.5 s after it (as `quick-send`).
    std::thread::sleep(Duration::from_secs(2));
    // No agent to start: a card says so, and the errors are not left in the person's own field.
    run.cmd(json!({"do": "issues-send"}))?;
    let s = run.wait_for("the card", WAIT, |s| s["card"]["shown"] == true)?;
    check(
        s["quick"]["sent"].as_array().is_some_and(Vec::is_empty),
        "nothing sent",
        &s,
    )?;
    // Drawn and with the keys: only then its own key closes it.
    let s = crate::quick::open_bar(ctx, &mut run, "local-send-empty")?;
    check(s["quick"]["text"] == "", "the bar opens empty", &s)?;
    run.cmd(json!({"do": "chord", "key": "ctrl+space"}))?;
    run.wait_for("the bar gone", WAIT, |s| s["quick"]["state"] == "closed")?;
    std::thread::sleep(Duration::from_secs(2));
    run.cmd(json!({"do": "term-start", "command": crate::quick::lines(ctx)}))?;
    run.cmd(json!({"do": "issues-send"}))?;
    // A second click at once sends nothing more.
    run.cmd(json!({"do": "issues-send"}))?;
    let s = run.wait_for("the errors sent", Duration::from_secs(40), |s| {
        s["quick"]["sent"].as_array().map_or(0, Vec::len) == 1 && s["quick"]["held"].is_null()
    })?;
    let text = s["quick"]["sent"][0]
        .as_str()
        .unwrap_or_default()
        .to_string();
    println!("{text}");
    for part in [
        "The page on 127.0.0.1:",
        " shows 3 errors. ",
        "\npage: \"http://127.0.0.1:",
        "/broken\"\n",
        "console: \"a console error 7\"",
        "uncaught: \"Uncaught Error: the first error\"",
        "request failed: ",
        "/missing.png",
        "PAGE CONTENT",
    ] {
        check(
            text.matches(part).count() >= 1,
            &format!("the text says {part}"),
            &s,
        )?;
    }
    run.wait_for("the agent read the first line", WAIT, |s| {
        crate::quick::got(s, 1).is_some_and(|r| r.contains("^[[200~The page"))
    })?;
    std::thread::sleep(Duration::from_secs(1));
    let s = run.cmd(json!({"do": "noop"}))?;
    check(
        s["quick"]["sent"].as_array().map_or(0, Vec::len) == 1,
        "sent once",
        &s,
    )?;
    shot(ctx, &mut run, "local-send")?;
    run.quit()
}
