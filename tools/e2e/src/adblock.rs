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
//!   unmarked (those rules name the page's host), while the generic rule still hides there. The scriptlet counts its
//!   runs: exactly one per document. `window`'s own names and symbols where the page script ran are the same as on
//!   the page with none (the script leaves no mark a site could read).
//! - `adblock-frames`: a frame from the ad host is blocked (the `$subdocument` rule), and a page that goes to the
//!   ad host itself through a redirect loads (the main frame's document is never filtered).
//! - `adblock-offline`: the lists' server is not there, or never answers: the first start does not wait on it,
//!   pages load, nothing is blocked, the failure reaches the shield page's lists line, a site switch made while a
//!   fetch hangs is in the profile after the quit, and the quit is prompt.
//! - `adblock-perf`: the cost the request filter adds to each request. A page of 300 images that no rule names
//!   (each its own request, counted by the page's timing entries) loads with blocking on (the request filter and
//!   the page scripts set) and in a run with no request filter at all (`--no-request-filter`), the median of 9
//!   loads each. The difference over the requests is the cost per request; the median of 3 such pairs of runs
//!   must stay under 1 ms (the acceptance check of plan PR 7). A loopback page loads in a few ms, so a share of the
//!   load time would measure WebView2's `WebResourceRequested` hop against no network at all. The fixture list is
//!   small: the cost it measures is the request filter's own (each request goes past the app), not that of
//!   matching against the real lists.

use std::ffi::OsString;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::tabs::{WAIT, check, front_title};
use crate::{Ctx, Run, check_park};

fn adblock(s: &Value) -> &Value {
    &s["adblock"]
}

/// The flags that point the app at the fixtures.
pub(crate) fn fixture_flags(ctx: &Ctx) -> Vec<OsString> {
    vec![
        "--filter-list".into(),
        format!("{}/lists/fixture.txt", ctx.base).into(),
        "--filter-resources".into(),
        format!("{}/lists/resources.json", ctx.base).into(),
    ]
}

/// The ad page's address on the page host, with the ad host in its query.
pub(crate) fn ad_page(ctx: &Ctx) -> Result<String, String> {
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
pub(crate) fn start_blocking(ctx: &Ctx) -> Result<Run, String> {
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
pub(crate) fn ad_answer(run: &mut Run) -> Result<String, String> {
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

    // The shield button opens the settings tab at Ad blocking (2026-12-12: pages are tabs), which holds the keys;
    // Escape-like Close closes the tab and brings the page back.
    run.cmd(json!({"do": "shield"}))?;
    let s = run.wait_for("the shield page in the settings tab", WAIT, |s| {
        adblock(s)["shown"] == true
            && adblock(s)["focused"] == true
            && s["overlay"]["phase"] == "live"
            && s["active_index"] == 1
    })?;
    check_park(&s)?;
    check(
        adblock(&s)["credits"].as_u64() == Some(2),
        "the About section's credits",
        &s,
    )?;

    // Ctrl+W closes the settings tab and brings the page back. The switches below act on the web tab used last,
    // with or without the settings tab in front.
    run.key("ctrl+w")?;
    run.wait_for("the settings tab closed", WAIT, |s| {
        adblock(s)["shown"] == false && s["active_index"] == 0 && s["overlay"]["phase"] == "live"
    })?;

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

/// The page's marks: the host's hide rule hid its box, the kept box shows, the scriptlet marked the page exactly once
/// (the page script runs once per document), and the generic rule hid its box.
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
         marked: document.documentElement.getAttribute('data-fb-mark') === 'y' } : null; })()";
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
    // The page script ran here (the marks say so); it left no name or symbol on `window`.
    let injected = window_keys(&mut run)?;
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
    // The same page with no page script: `window` holds the same names and symbols as where the script ran.
    let plain = window_keys(&mut run)?;
    let extra: Vec<&String> = injected.difference(&plain).collect();
    check(
        extra.is_empty(),
        &format!("the page script left these on window: {extra:?}"),
        &s,
    )?;
    println!(
        "  window after the page script: {} names and symbols, none new",
        injected.len()
    );
    run.quit()
}

/// The own property names of the front page's `window`, and its own symbols (as `Symbol(...)` text, `s:` before
/// each so a name cannot pass for one).
fn window_keys(run: &mut Run) -> Result<std::collections::BTreeSet<String>, String> {
    let v = run.script(
        false,
        "(function(){ return Object.getOwnPropertyNames(window).concat( \
         Object.getOwnPropertySymbols(window).map(function(x){ return 's:' + String(x); })); })()",
    )?;
    let keys: std::collections::BTreeSet<String> = v
        .as_array()
        .ok_or_else(|| format!("window's keys did not come back as a list: {v}"))?
        .iter()
        .filter_map(|x| x.as_str().map(str::to_string))
        .collect();
    if keys.len() < 50 {
        return Err(format!("too few keys on window to trust: {}", keys.len()));
    }
    Ok(keys)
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

/// The medians of `n` loads of `url` (each after a load of another page, so each is a new navigation): the page's
/// own load time (navigation start to the load event, ms) and the image requests it made (its timing entries).
fn median_load(run: &mut Run, ctx: &Ctx, url: &str, n: usize) -> Result<(f64, f64), String> {
    let (mut times, mut counts) = (Vec::new(), Vec::new());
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
             if (!e || !(e.loadEventEnd > 0)) { return null; } \
             var n = performance.getEntriesByType('resource').filter(function(r){ \
             return r.name.indexOf('/px.gif?') >= 0; }).length; \
             return { t: e.loadEventEnd - e.startTime, n: n }; })()",
            WAIT,
            |v| v["t"].is_number(),
        )?;
        times.push(v["t"].as_f64().unwrap_or(0.0));
        counts.push(v["n"].as_f64().unwrap_or(0.0));
    }
    Ok((median(times), median(counts)))
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v.get(v.len() / 2).copied().unwrap_or(0.0)
}

/// The images of the perf page (each a request past the filter), the loads per app run, and the app runs per side.
const PERF_IMAGES: usize = 300;
const PERF_LOADS: usize = 9;
const PERF_RUNS: usize = 3;
/// The most the request filter may add to each request (plan PR 7): the median over the runs.
const PERF_BUDGET_MS: f64 = 1.0;

/// One app run's medians of the perf page (load ms, image requests); `filter`: the request filter and page scripts
/// are set.
fn perf_run(ctx: &Ctx, filter: bool) -> Result<(f64, f64), String> {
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
    let mut per_request = Vec::new();
    for i in 0..PERF_RUNS {
        let (off, n_off) = perf_run(ctx, false)?;
        let (on, n_on) = perf_run(ctx, true)?;
        // Every image is its own request on both sides (none from a cache), or the sum is not per request.
        if n_on < PERF_IMAGES as f64 || n_off < PERF_IMAGES as f64 {
            return Err(format!(
                "the perf page made {n_on} image requests with the filter and {n_off} without, not {PERF_IMAGES}"
            ));
        }
        let each = (on - off) / n_on;
        println!(
            "  run {}: {n_on} requests, request filter on {on:.1} ms, none {off:.1} ms: {each:+.3} ms per request",
            i + 1
        );
        per_request.push(each);
    }
    let each = median(per_request);
    println!(
        "  added cost per request, median of {PERF_RUNS} runs: {each:+.3} ms (budget {PERF_BUDGET_MS} ms)"
    );
    if each > PERF_BUDGET_MS {
        return Err(format!(
            "the request filter adds {each:.3} ms per request (budget {PERF_BUDGET_MS} ms)"
        ));
    }
    Ok(())
}
