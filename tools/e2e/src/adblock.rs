//! The ad blocker's scenarios (PR 7). The app fetches only the fixture list and resources the test server holds
//! (`--filter-list`, `--filter-resources`); a real filter list is never fetched. The "ad" host is a second test
//! server on `127.0.0.2`: another site to the browser, so its script is third party.
//!
//! - `adblock-block`: the ad page's script from the ad host is blocked (the page sees it fail) and the page's count
//!   and the shield button's say 1. The shield page opens over the page with the keys; blocking switched off for
//!   the site loads the page again and the script then loads; the switch is saved in the profile. Switched on, it
//!   is blocked again; blocking off everywhere lets it load.
//! - `adblock-hide`: the fixture's hide rule hides the box on the page's host (a hide rule with an unclosed `[`
//!   comes before it and must not take it along), the fixture scriptlet marks the page, the generic rule (by class
//!   name, applied once the document is parsed) hides its box, a reload keeps all three, and so does the same page
//!   with a Content Security Policy that refuses inline styles. The same page on the ad host keeps its box and stays
//!   unmarked (those rules name the page's host), while the generic rule still hides there.
//! - `adblock-frames`: a frame from the ad host is blocked (the `$subdocument` rule), and a page that goes to the
//!   ad host itself through a redirect loads (the main frame's document is never filtered).
//! - `adblock-offline`: the lists' server is not there, or never answers: the first start does not wait on it,
//!   pages load, nothing is blocked, the failure reaches the shield page's lists line, a site switch made while a
//!   fetch hangs is in the profile after the quit, and the quit is prompt.
//! - `adblock-perf`: the load time of a page of many images that no rule names, with blocking on (the request
//!   filter and the page scripts set) against a run with no request filter at all (`--no-request-filter`), the
//!   median of several loads each. Failed past 10 percent more (the acceptance check of plan PR 7). The fixture
//!   list is small: the cost it measures is the request filter's own (each request goes past the app), not that
//!   of matching against the real lists.

use std::ffi::OsString;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::tabs::{WAIT, check, front_title};
use crate::{Ctx, Run, check_park};

fn adblock(s: &Value) -> &Value {
    &s["adblock"]
}

/// The flags that point the app at the fixtures.
fn fixture_flags(ctx: &Ctx) -> Vec<OsString> {
    vec![
        "--filter-list".into(),
        format!("{}/lists/fixture.txt", ctx.base).into(),
        "--filter-resources".into(),
        format!("{}/lists/resources.json", ctx.base).into(),
    ]
}

/// The ad page's address on the page host, with the ad host in its query.
fn ad_page(ctx: &Ctx) -> Result<String, String> {
    if ctx.ad_base.is_empty() {
        return Err("no ad host: the second test server (127.0.0.2) did not start".into());
    }
    Ok(format!(
        "{}/ad-page?ad={}",
        ctx.base,
        ctx.ad_base.trim_start_matches("http://")
    ))
}

/// Starts the app on the boot page with the fixture lists and waits for the engine.
fn start_blocking(ctx: &Ctx) -> Result<Run, String> {
    let mut run = Run::start_with(
        ctx,
        &format!("{}/boot", ctx.base),
        &fixture_flags(ctx),
        |_| Ok(()),
    )?;
    let s = run.wait_for(
        "the boot page and the ad-block engine",
        Duration::from_secs(45),
        |s| front_title(s, "fb-e2e boot") && adblock(s)["ready"] == true,
    )?;
    check_park(&s)?;
    check(
        adblock(&s)["lists"] == json!(["list-0"]),
        &format!("the engine's lists: {}", adblock(&s)["lists"]),
        &s,
    )?;
    Ok(run)
}

/// Goes to `url` in the front tab and waits until its ad script has an answer (`window.fbAd`).
fn load_ad_page(run: &mut Run, url: &str) -> Result<String, String> {
    run.cmd(json!({"do": "address", "text": url}))?;
    run.wait_for("the ad page", WAIT, |s| {
        front_title(s, "fb-e2e ad page") && s["url"].as_str() == Some(url)
    })?;
    ad_answer(run)
}

/// What the ad page's script said: `loaded` or `blocked`.
fn ad_answer(run: &mut Run) -> Result<String, String> {
    let v = run.script_until(
        false,
        "the ad script's answer",
        "window.fbAd || 'none'",
        WAIT,
        |v| v == "loaded" || v == "blocked",
    )?;
    Ok(v.as_str().unwrap_or("").to_string())
}

/// `adblock-block`.
pub fn block(ctx: &Ctx) -> Result<(), String> {
    let url = ad_page(ctx)?;
    let mut run = start_blocking(ctx)?;
    let answer = load_ad_page(&mut run, &url)?;
    let s = run.wait_for("the blocked count", WAIT, |s| adblock(s)["count"] == 1)?;
    check(
        answer == "blocked",
        &format!("the ad script {answer}, not blocked"),
        &s,
    )?;
    check(
        adblock(&s)["site"] == "127.0.0.1" && adblock(&s)["site_on"] == true,
        &format!("the shield's site: {}", adblock(&s)),
        &s,
    )?;
    run.wait_for("the button's count", WAIT, |s| {
        adblock(s)["button_count"] == 1
    })?;

    // The shield page covers the page with its still and holds the keys; Escape-like Close brings it back.
    run.cmd(json!({"do": "shield"}))?;
    let s = run.wait_for("the shield page over the page", WAIT, |s| {
        adblock(s)["shown"] == true
            && adblock(s)["focused"] == true
            && s["overlay"]["phase"] == "still"
    })?;
    check_park(&s)?;
    check(
        adblock(&s)["credits"].as_u64() == Some(2),
        "the About section's credits",
        &s,
    )?;

    // Off for the site: the page loads again and its ad script now loads; the switch is in the profile.
    mark_old(&mut run)?;
    run.cmd(json!({"do": "shield-site"}))?;
    let s = run.wait_for("the site switched off", WAIT, |s| {
        adblock(s)["site_on"] == false
            && adblock(s)["shown"] == false
            && s["overlay"]["phase"] == "live"
    })?;
    check(
        adblock(&s)["on"] == true,
        "blocking stays on everywhere",
        &s,
    )?;
    let answer = reload_answer(&mut run)?;
    let s = run.state().unwrap_or_default();
    check(
        answer == "loaded",
        &format!("with the site off the ad script {answer}"),
        &s,
    )?;
    check(
        adblock(&s)["count"] == 0,
        &format!("the count with the site off: {}", adblock(&s)["count"]),
        &s,
    )?;
    let saved = std::fs::read_to_string(
        run.profile()
            .join(fb_win::names::ADBLOCK_FOLDER)
            .join("switches.json"),
    )
    .unwrap_or_default();
    check(
        saved.contains("\"127.0.0.1\""),
        &format!("the saved switches: {saved}"),
        &s,
    )?;

    // On again for the site: blocked again. Off everywhere: it loads.
    mark_old(&mut run)?;
    run.cmd(json!({"do": "shield-site"}))?;
    run.wait_for("the site switched on", WAIT, |s| {
        adblock(s)["site_on"] == true
    })?;
    let answer = reload_answer(&mut run)?;
    let s = run.wait_for("the count again", WAIT, |s| adblock(s)["count"] == 1)?;
    check(
        answer == "blocked",
        &format!("with the site on again the ad script {answer}"),
        &s,
    )?;
    mark_old(&mut run)?;
    run.cmd(json!({"do": "shield-all"}))?;
    run.wait_for("blocking off everywhere", WAIT, |s| {
        adblock(s)["on"] == false
    })?;
    let answer = reload_answer(&mut run)?;
    let s = run.state().unwrap_or_default();
    check(
        answer == "loaded",
        &format!("with blocking off the ad script {answer}"),
        &s,
    )?;
    run.quit()
}

/// Marks the document in front, so [`reload_answer`] can tell the next one from it.
fn mark_old(run: &mut Run) -> Result<(), String> {
    run.script(false, "window.fbOld = true")?;
    Ok(())
}

/// Waits for the page's next document (the switch or Ctrl+R reloads it; [`mark_old`] marked the one before) and
/// gives its ad script's answer.
fn reload_answer(run: &mut Run) -> Result<String, String> {
    let t0 = Instant::now();
    loop {
        let v = run.script(false, "window.fbOld ? 'old' : (window.fbAd || 'none')")?;
        let s = run.state().unwrap_or_default();
        if (v == "loaded" || v == "blocked") && s["bar"]["loading"] == false {
            return Ok(v.as_str().unwrap_or("").to_string());
        }
        if t0.elapsed() > WAIT {
            return Err(format!(
                "no answer from the ad script after the reload: {v}"
            ));
        }
        std::thread::sleep(Duration::from_millis(150));
    }
}

/// The page's marks: the host's hide rule hid its box, the kept box shows, the scriptlet marked the page, and the
/// generic rule hid its box.
#[derive(Debug, PartialEq, Eq)]
struct Marks {
    hidden: bool,
    kept: bool,
    marked: bool,
    generic: bool,
}

/// The marks of the page in front, once the generic rule's pass had its chance (it runs after the document is
/// parsed: waited for up to `generic_within`).
fn marks(run: &mut Run, generic_within: Duration) -> Result<Marks, String> {
    let js = "(function(){ var b = document.getElementById('ad-box'), k = document.getElementById('keep'), \
         g = document.getElementById('generic'); var hid = function(e){ return getComputedStyle(e).display === 'none'; }; \
         return b && k && g && document.readyState !== 'loading' ? { hidden: hid(b), kept: !hid(k), generic: hid(g), \
         marked: document.documentElement.getAttribute('data-fb-mark') === 'yes' } : null; })()";
    let v = run.script_until(false, "the page's boxes", js, WAIT, |v| !v.is_null())?;
    let v = if v["generic"] == true {
        v
    } else {
        run.script_until(false, "the generic rule", js, generic_within, |v| {
            v["generic"] == true
        })
        .unwrap_or(v)
    };
    Ok(Marks {
        hidden: v["hidden"] == true,
        kept: v["kept"] == true,
        marked: v["marked"] == true,
        generic: v["generic"] == true,
    })
}

/// `adblock-hide`.
pub fn hide(ctx: &Ctx) -> Result<(), String> {
    let url = ad_page(ctx)?;
    let mut run = start_blocking(ctx)?;
    load_ad_page(&mut run, &url)?;
    let all = Marks {
        hidden: true,
        kept: true,
        marked: true,
        generic: true,
    };
    let m = marks(&mut run, Duration::from_secs(5))?;
    let s = run.state().unwrap_or_default();
    check(m == all, &format!("on the page's host: {m:?}"), &s)?;
    // A reload keeps both (the script is the page's address's, not a one-off).
    mark_old(&mut run)?;
    run.key("ctrl+r")?;
    reload_answer(&mut run)?;
    let m = marks(&mut run, Duration::from_secs(5))?;
    let s = run.state().unwrap_or_default();
    check(m == all, &format!("after a reload: {m:?}"), &s)?;
    // A page whose policy refuses inline styles: the page's own added <style> is refused, ours still hide.
    let csp = format!(
        "{}/ad-page-csp?ad={}",
        ctx.base,
        ctx.ad_base.trim_start_matches("http://")
    );
    load_ad_page(&mut run, &csp)?;
    let m = marks(&mut run, Duration::from_secs(5))?;
    let inline = run.script(
        false,
        "(function(){ var k = document.getElementById('keep'), s = document.createElement('style'); \
         s.textContent = '#keep{color:rgb(1, 2, 3)}'; document.head.appendChild(s); \
         return getComputedStyle(k).color; })()",
    )?;
    let s = run.state().unwrap_or_default();
    check(
        inline.as_str().is_some_and(|c| c != "rgb(1, 2, 3)"),
        &format!("the policy let an inline style in ({inline}): the page does not test it"),
        &s,
    )?;
    check(m == all, &format!("under the page's CSP: {m:?}"), &s)?;
    // The same page on the ad host: the rules name 127.0.0.1 only.
    let other = format!("{}/ad-page", ctx.ad_base);
    run.cmd(json!({"do": "address", "text": other}))?;
    run.wait_for("the ad page on the other host", WAIT, |s| {
        front_title(s, "fb-e2e ad page") && s["url"].as_str() == Some(other.as_str())
    })?;
    let m = marks(&mut run, Duration::from_secs(5))?;
    let s = run.state().unwrap_or_default();
    let want = Marks {
        hidden: false,
        kept: true,
        marked: false,
        generic: true,
    };
    check(m == want, &format!("on the other host: {m:?}"), &s)?;
    run.quit()
}

/// `adblock-frames`.
pub fn frames(ctx: &Ctx) -> Result<(), String> {
    ad_page(ctx)?;
    let mut run = start_blocking(ctx)?;
    // A frame from the ad host is a sub-document the fixture blocks.
    let framed = format!(
        "{}/frame-page?ad={}",
        ctx.base,
        ctx.ad_base.trim_start_matches("http://")
    );
    run.cmd(json!({"do": "address", "text": framed}))?;
    let s = run.wait_for("the frame blocked", WAIT, |s| {
        front_title(s, "fb-e2e frame page") && adblock(s)["count"] == 1
    })?;
    check_park(&s)?;
    // The page goes to the ad host itself, through a redirect: its main document is not a frame.
    let target = format!("{}/ad-page", ctx.ad_base);
    let hop = format!("{}/redirect?to={target}", ctx.base);
    run.cmd(json!({"do": "address", "text": hop}))?;
    let s = run.wait_for("the ad host's page through the redirect", WAIT, |s| {
        front_title(s, "fb-e2e ad page")
            && s["url"].as_str() == Some(target.as_str())
            && s["bar"]["loading"] == false
    })?;
    check(
        adblock(&s)["count"] == 0,
        &format!("blocked on the way: {}", adblock(&s)["count"]),
        &s,
    )?;
    run.quit()
}

/// `adblock-offline`.
pub fn offline(ctx: &Ctx) -> Result<(), String> {
    // A port nothing listens on, and a server that takes the request and never answers.
    let closed = std::net::TcpListener::bind("127.0.0.1:0")
        .and_then(|l| l.local_addr())
        .map_err(|e| format!("a free port: {e}"))?
        .port();
    // The closed port fails at once, then the hanging list holds the fetch thread.
    let flags: Vec<OsString> = vec![
        "--filter-list".into(),
        format!("http://127.0.0.1:{closed}/list.txt").into(),
        "--filter-list".into(),
        format!("{}/hang", ctx.base).into(),
        "--filter-resources".into(),
        format!("{}/hang", ctx.base).into(),
    ];
    let t0 = Instant::now();
    let mut run = Run::start_with(ctx, &format!("{}/boot", ctx.base), &flags, |_| Ok(()))?;
    let s = run.wait_for(
        "the boot page with no lists",
        Duration::from_secs(45),
        |s| front_title(s, "fb-e2e boot"),
    )?;
    check_park(&s)?;
    let booted = t0.elapsed();
    check(adblock(&s)["ready"] == false, "an engine with no list", &s)?;
    // The browser works: another page loads, nothing is blocked.
    run.cmd(json!({"do": "address", "text": format!("{}/page-a", ctx.base)}))?;
    let s = run.wait_for("page a", WAIT, |s| front_title(s, "fb-e2e page a"))?;
    check(adblock(&s)["count"] == 0, "nothing is blocked", &s)?;
    // The failed list is told at once (the hanging one is still under way), and the shield page's line says so.
    let s = run.wait_for("the fetch's trouble on the shield page", WAIT, |s| {
        adblock(s)["trouble"].is_string()
            && adblock(s)["lists_line"]
                .as_str()
                .is_some_and(|l| l.contains("The last check failed"))
    })?;
    check(
        adblock(&s)["ready"] == false,
        "an engine with no list, after the trouble",
        &s,
    )?;
    // A site switch while the fetch hangs: it is in the profile once the app has quit.
    run.cmd(json!({"do": "shield-site"}))?;
    run.wait_for("the site switched off", WAIT, |s| {
        adblock(s)["site_on"] == false
    })?;
    // The quit does not wait on the fetch that hangs.
    let q0 = Instant::now();
    run.quit()?;
    let quit = q0.elapsed();
    let saved = std::fs::read_to_string(
        run.profile()
            .join(fb_win::names::ADBLOCK_FOLDER)
            .join("switches.json"),
    )
    .unwrap_or_default();
    if !saved.contains("\"127.0.0.1\"") {
        return Err(format!(
            "the switch made while a fetch hung was not saved by the quit: {saved:?}"
        ));
    }
    println!(
        "  first start with no network: page in {} ms, quit in {} ms",
        booted.as_millis(),
        quit.as_millis()
    );
    if quit > Duration::from_secs(10) {
        return Err(format!("the quit took {} ms", quit.as_millis()));
    }
    Ok(())
}

/// The median of the page's own load times (navigation start to the load event), `n` loads of `url`, each after a
/// load of another page (so each is a new navigation).
fn median_load(run: &mut Run, ctx: &Ctx, url: &str, n: usize) -> Result<f64, String> {
    let mut times = Vec::new();
    for _ in 0..n {
        run.cmd(json!({"do": "address", "text": format!("{}/page-a", ctx.base)}))?;
        run.wait_for("page a between loads", WAIT, |s| {
            front_title(s, "fb-e2e page a")
        })?;
        run.cmd(json!({"do": "address", "text": url}))?;
        run.wait_for("the many page", WAIT, |s| {
            front_title(s, "fb-e2e many") && s["url"].as_str() == Some(url)
        })?;
        let v = run.script_until(
            false,
            "the load time",
            "(function(){ var e = performance.getEntriesByType('navigation')[0]; \
             return e && e.loadEventEnd > 0 ? e.loadEventEnd - e.startTime : null; })()",
            WAIT,
            |v| v.is_number(),
        )?;
        times.push(v.as_f64().unwrap_or(0.0));
    }
    times.sort_by(|a, b| a.total_cmp(b));
    Ok(times[times.len() / 2])
}

/// The images of the perf page (each a request past the filter), and the loads per run.
const PERF_IMAGES: usize = 300;
const PERF_LOADS: usize = 9;

/// One run's median load time of the perf page; `filter`: the request filter and page scripts are set.
fn perf_run(ctx: &Ctx, filter: bool) -> Result<f64, String> {
    let url = format!("{}/many?n={PERF_IMAGES}", ctx.base);
    let mut flags = fixture_flags(ctx);
    if !filter {
        flags.push("--no-request-filter".into());
    }
    let mut run = Run::start_with(ctx, &format!("{}/boot", ctx.base), &flags, |_| Ok(()))?;
    let s = run.wait_for(
        "the boot page and the ad-block engine",
        Duration::from_secs(45),
        |s| front_title(s, "fb-e2e boot") && adblock(s)["ready"] == true,
    )?;
    check_park(&s)?;
    // A first load warms the engine's and the page's caches; it is not counted.
    median_load(&mut run, ctx, &url, 1)?;
    let t = median_load(&mut run, ctx, &url, PERF_LOADS)?;
    let s = run.state().unwrap_or_default();
    check(
        adblock(&s)["count"] == 0,
        "the perf page has nothing to block",
        &s,
    )?;
    run.quit()?;
    Ok(t)
}

/// `adblock-perf`.
pub fn perf(ctx: &Ctx) -> Result<(), String> {
    let off = perf_run(ctx, false)?;
    let on = perf_run(ctx, true)?;
    let rise = if off > 0.0 {
        (on - off) / off * 100.0
    } else {
        0.0
    };
    println!(
        "  a page of {PERF_IMAGES} images, median of {PERF_LOADS}: request filter on {on:.1} ms, none {off:.1} ms ({rise:+.1} %)"
    );
    if on > off * 1.10 {
        return Err(format!(
            "the request filter adds {rise:.1} % ({on:.1} ms against {off:.1} ms)"
        ));
    }
    Ok(())
}
