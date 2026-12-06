//! `ext-popup-size` (PR 17, Max's Bitwarden on 2026-12-06: the popup was smaller than in Zen, flat, oddly placed,
//! and its menus and dialogs reached past its edge, out of reach). A probe whose popup is sized as Bitwarden's
//! (`fixtures/ext-size`: the root's minimum height 600 px, the body's width set to 480 px by a script 60 ms after
//! the start) is installed and its button clicked:
//! - Size from content: the popup's page says 480 x 600 CSS pixels (Chrome's rule: the document's min-content width,
//!   its height at that width, inside 25..800 x 25..600), and the popup's box is that times the window's scale (and
//!   the zoom, 1 when it fits), rounded up. The page's viewport is exactly the box: `innerWidth x devicePixelRatio`
//!   is the box's width, and the viewport holds the whole wish.
//! - It shows only once that size has settled: the box it first shows at is the final one (no jump from the
//!   default size or from the early measure before the script set the width).
//! - Anchor: right under the button, its left edge at the button's or (near the window's right edge) its right edge
//!   at the button's, inside the page area.
//! - Inside: the item menu (at the right edge) and the dialog (bottom right) with its close X are fully inside the
//!   viewport, and the X is what a click at its centre hits.
//! - Resize on change: the root's minimum height down to 300 px gives a 300 px tall box at once; a body with no
//!   width gives a narrow popup (its min-content), as in Chrome.
//! - Frame: an owned, layered, click-through, no-activate window around the box (the box plus its margin), and the
//!   view's window has a rounded region.
//! - Too short a window: the popup is zoomed out so the whole page still fits (nothing cut).
//!
//! Shots (`popup-size-*.png`, the main window with the frame put over it) go to `--shots` or the run's profile.
//! With `--store-id <id>` (by hand, network) the real store extension is installed instead and its size and
//! overlays are checked the same way, as far as a page with no account shows them.

use std::ffi::OsString;
use std::path::PathBuf;
use std::time::Duration;

use serde_json::{Value, json};

use crate::ext::fixture;
use crate::ext_install::{install, install_any, start};
use crate::pages::shots_dir;
use crate::{Ctx, Run, check_park};

/// The size probe's popup, written over the probe's `popup.html`.
const SIZE_FILES: &[(&str, &str)] = &[
    ("popup.html", include_str!("../fixtures/ext-size/size.html")),
    ("size.css", include_str!("../fixtures/ext-size/size.css")),
    ("size.js", include_str!("../fixtures/ext-size/size.js")),
];

const WAIT: Duration = Duration::from_secs(30);

/// Bitwarden's id in the Chrome Web Store.
const BITWARDEN: &str = "nngceckbapebfimnlniiiahkandclblb";

fn fixture_sized() -> Result<tempfile::TempDir, String> {
    let dir = fixture()?;
    for (name, text) in SIZE_FILES {
        std::fs::write(dir.path().join(name), text)
            .map_err(|e| format!("the size probe's {name}: {e}"))?;
    }
    Ok(dir)
}

fn f(v: &Value) -> f64 {
    v.as_f64().unwrap_or(f64::NAN)
}

fn n(v: &Value) -> i64 {
    v.as_i64().unwrap_or(i64::MIN)
}

fn fit(s: &Value) -> &Value {
    &s["extensions"]["popup"]["fit"]
}

/// The popup shows with its page's wish `w` x `h` (CSS pixels).
fn shown_at(w: u64, h: u64) -> impl Fn(&Value) -> bool {
    move |s: &Value| {
        let x = fit(s);
        x["shown"] == true
            && x["wish"][0].as_u64() == Some(w)
            && x["wish"][1].as_u64() == Some(h)
            && same(&s["extensions"]["popup_probe"]["bounds"], &x["rect"], 2)
            && same(&s["extensions"]["popup_frame"]["popup_box"], &x["rect"], 0)
    }
}

/// The popup's last log line now (its log keeps only the last lines, so a count would not do).
fn last_line(run: &Run) -> Option<String> {
    run.state().and_then(|s| {
        s["extensions"]["popup_log"]
            .as_array()
            .and_then(|l| l.last())
            .and_then(Value::as_str)
            .map(str::to_string)
    })
}

/// Two `[x, y, w, h]` boxes within `slack` pixels per number.
fn same(a: &Value, b: &Value, slack: i64) -> bool {
    (0..4).all(|i| a[i].is_i64() && b[i].is_i64() && (n(&a[i]) - n(&b[i])).abs() <= slack)
}

/// The box is the wish times the scale and zoom (rounded up), under its button, inside the page area; the page's
/// viewport is exactly the box. The answer: the viewport `[innerWidth, innerHeight, devicePixelRatio]`.
fn check_box(run: &mut Run, s: &Value, css: (f64, f64)) -> Result<Value, String> {
    let x = &s["extensions"];
    let (scale, zoom) = (f(&x["scale"]), f(&fit(s)["zoom"]));
    let r = &fit(s)["rect"];
    let (rx, ry, rw, rh) = (n(&r[0]), n(&r[1]), n(&r[2]), n(&r[3]));
    let page = &s["probe"]["bounds"];
    let (gx, gy, gw, gh) = (n(&page[0]), n(&page[1]), n(&page[2]), n(&page[3]));
    let a = &x["popup"]["anchor"];
    let (ax, ay, aw, ah) = (n(&a[0]), n(&a[1]), n(&a[2]), n(&a[3]));
    let up = |v: f64| (v * scale * zoom - 1e-6).ceil() as i64;
    let (ww, wh) = (up(css.0).min(gw), up(css.1).min(gh - (ry - gy)));
    if (rw - ww).abs() > 1 || (rh - wh).abs() > 1 {
        return Err(format!(
            "the popup's box {r} is not its page's {} x {} CSS px at scale {scale} and zoom {zoom} ({ww} x {wh})",
            css.0, css.1
        ));
    }
    if zoom < 1.0 && rh < gh - (ry - gy) - 2 && rw < gw - 2 {
        return Err(format!(
            "zoomed to {zoom} with room to spare: {r} in {page}"
        ));
    }
    let inside = rx >= gx && ry >= gy && rx + rw <= gx + gw && ry + rh <= gy + gh;
    let top = ry == gy.max(ay + ah);
    let side = rx == ax || rx + rw == ax + aw || rx == gx || rx + rw == gx + gw;
    if !inside || !top || !side {
        return Err(format!(
            "the popup {r} is not under its button {a} inside the page area {page}"
        ));
    }
    let v = run.script(true, "[innerWidth, innerHeight, devicePixelRatio]")?;
    let (iw, ih, dpr) = (f(&v[0]), f(&v[1]), f(&v[2]));
    // `innerWidth` and `innerHeight` are whole CSS pixels (a viewport of 87.1 says 88): one CSS pixel of slack.
    let slack = dpr + 0.5;
    if (iw * dpr - rw as f64).abs() > slack || (ih * dpr - rh as f64).abs() > slack {
        return Err(format!(
            "the page's viewport {iw} x {ih} at {dpr} is not the box {rw} x {rh}"
        ));
    }
    if (dpr - scale * zoom).abs() > 0.02 {
        return Err(format!(
            "the page lays out at {dpr} device px per CSS px, the window at {scale} x zoom {zoom}"
        ));
    }
    if iw < css.0 - 0.5 || ih < css.1 - 0.5 {
        return Err(format!(
            "the viewport {iw} x {ih} is smaller than the page's wish {} x {}",
            css.0, css.1
        ));
    }
    println!(
        "  box {r} for {} x {} CSS px at scale {scale}, zoom {zoom:.3}; viewport {iw} x {ih} at {dpr}; button {a}, \
         page area {page}",
        css.0, css.1
    );
    Ok(v)
}

/// The frame window is there, owned, layered, click-through, never active, around the box; the view is rounded to
/// the box. The answer: a line about it.
fn frame_ok(s: &Value) -> Result<String, String> {
    let pf = &s["extensions"]["popup_frame"];
    let r = &fit(s)["rect"];
    if pf.is_null() {
        return Err("no frame around the shown popup".into());
    }
    for k in [
        "owned",
        "visible",
        "layered",
        "click_through",
        "no_activate",
    ] {
        if pf[k] != true {
            return Err(format!("the popup's frame is not {k}: {pf}"));
        }
    }
    let m = n(&pf["margin"]);
    let want = json!([
        n(&r[0]) - m,
        n(&r[1]) - m,
        n(&r[2]) + 2 * m,
        n(&r[3]) + 2 * m
    ]);
    if !same(&pf["client_box"], &want, 1) {
        return Err(format!(
            "the frame's box {} is not {want}",
            pf["client_box"]
        ));
    }
    if pf["rounded"] != true || pf["view_region"].is_null() {
        return Err(format!("the popup's view has no rounded corners: {pf}"));
    }
    // The region follows the box: a region left from an earlier size would cut the view or leave square corners.
    let b = &pf["view_region"]["box"];
    let (bw, bh) = (n(&b[2]) - n(&b[0]), n(&b[3]) - n(&b[1]));
    if (bw - n(&r[2])).abs() > 1 || (bh - n(&r[3])).abs() > 1 {
        return Err(format!("the view's rounded region {b} is not the box {r}"));
    }
    Ok(format!(
        "  frame {} (margin {m}, radius {}), view region {}",
        pf["client_box"], pf["radius"], pf["view_region"]
    ))
}

/// [`frame_ok`], said.
fn check_frame(s: &Value) -> Result<(), String> {
    println!("{}", frame_ok(s)?);
    Ok(())
}

/// Writes a shot of the window with the frame over it.
fn shot(run: &Run, dir: &std::path::Path, name: &str, s: &Value) -> Result<PathBuf, String> {
    let path = dir.join(format!("{name}.png"));
    let pf = &s["extensions"]["popup_frame"];
    let i = |v: &Value| i32::try_from(n(v)).unwrap_or(0);
    let over = (!pf.is_null()).then(|| crate::shots::FrameAt {
        x: i(&pf["client_box"][0]),
        y: i(&pf["client_box"][1]),
        w: i(&pf["popup_box"][2]),
        h: i(&pf["popup_box"][3]),
        scale: f(&s["extensions"]["scale"]) as f32,
    });
    crate::shots::save(run.hwnd()?, over.as_ref(), &path)?;
    println!("  shot {}", path.display());
    Ok(path)
}

/// The probe's menu and dialog: fully inside the viewport, and the menu's last item and the dialog's close X are
/// what a click at their centres hits.
const INSIDE_JS: &str = r#"(() => {
  const $ = (id) => document.getElementById(id);
  if ($('menu').hidden) $('kebab').click();
  $('dialog').hidden = false;
  const vw = innerWidth, vh = innerHeight;
  const box = (id) => { const r = $(id).getBoundingClientRect(); return [r.left, r.top, r.right, r.bottom]; };
  const inside = (b) => b[0] >= 0 && b[1] >= 0 && b[2] <= vw + 0.5 && b[3] <= vh + 0.5;
  const hit = (id) => { const r = $(id).getBoundingClientRect();
    return document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2) === $(id); };
  return { vw, vh, menu: box('menu'), dialog: box('dialog'), close: box('close'),
    inside: inside(box('menu')) && inside(box('dialog')) && inside(box('close')),
    hits: hit('last') && hit('close') };
})()"#;

/// Turns the probe's `main` into a list that fills the rest of the popup and scrolls (40 rows, past 600 px).
const SCROLLER_JS: &str = r#"(() => {
  const st = document.createElement('style');
  st.id = 'fbscroll';
  st.textContent = 'body { display: flex; flex-direction: column } main { flex: 1; min-height: 0; overflow: auto }';
  document.head.appendChild(st);
  const rows = document.createElement('div');
  rows.id = 'rows';
  for (let i = 0; i < 40; i++) {
    const r = document.createElement('div');
    r.style.height = '24px';
    r.textContent = 'row ' + i;
    rows.appendChild(r);
  }
  document.querySelector('main').appendChild(rows);
  return 1;
})()"#;

/// A real extension's open overlays (Angular CDK panes, dialogs, menus) and its body: inside the viewport.
const REAL_INSIDE_JS: &str = r#"(() => {
  const vw = innerWidth, vh = innerHeight;
  const out = [];
  const sel = 'body, .cdk-overlay-pane, [role=dialog], [role=menu], [role=listbox]';
  for (const e of document.querySelectorAll(sel)) {
    const r = e.getBoundingClientRect();
    if (r.width === 0 || r.height === 0) continue;
    out.push({ what: e.tagName.toLowerCase() + (e.className && typeof e.className === 'string' ? '.' + e.className.split(' ')[0] : ''),
      box: [Math.round(r.left), Math.round(r.top), Math.round(r.right), Math.round(r.bottom)],
      inside: r.left >= -0.5 && r.top >= -0.5 && r.right <= vw + 0.5 && r.bottom <= vh + 0.5 });
  }
  return { vw, vh, scrollW: document.documentElement.scrollWidth, scrollH: document.documentElement.scrollHeight, out };
})()"#;

/// Opens a real extension's first menu or listbox trigger, if its page has one, so its overlay is checked too.
const REAL_OPEN_JS: &str = r#"(() => {
  const t = document.querySelector('[aria-haspopup=menu], [aria-haspopup=listbox], [aria-haspopup=true], button[bitmenutriggerfor], bit-select, select');
  if (!t) return 'none';
  t.click();
  return t.outerHTML.slice(0, 120);
})()"#;

pub fn popup_size(ctx: &Ctx) -> Result<(), String> {
    let mut flags: Vec<OsString> = Vec::new();
    if ctx.store_id.is_some() {
        flags.push("--ext-store-endpoint".into());
        flags.push(fb_ext::store::UPDATE_ENDPOINT.into());
    }
    let ext = fixture_sized()?;
    let mut run = start(ctx, &flags)?;
    match &ctx.store_id {
        Some(id) => {
            install_any(&mut run, id)?;
            let _ = run.wait_for("a welcome tab", Duration::from_secs(8), |s| {
                s["tabs"].as_array().is_some_and(|t| t.len() > 1)
            });
            std::thread::sleep(Duration::from_secs(2));
        }
        None => {
            install(&mut run, &ext.path().to_string_lossy())?;
        }
    }
    run.wait_for("the extension's button", Duration::from_secs(10), |s| {
        s["extensions"]["buttons"]
            .as_array()
            .is_some_and(|b| b.len() == 1)
    })?;
    let dir = shots_dir(ctx, &run)?;
    if let Some(id) = &ctx.store_id {
        return real(&mut run, &dir, id);
    }

    // Size from content, shown once settled.
    run.cmd(json!({"do": "ext-action", "index": 0}))?;
    let s = run.wait_for("the popup at its page's size", WAIT, shown_at(480, 600))?;
    check_park(&s)?;
    let log = s["extensions"]["popup_log"].clone();
    let shown = log
        .as_array()
        .and_then(|l| {
            l.iter()
                .filter_map(Value::as_str)
                .rfind(|t| t.starts_with("shown at "))
        })
        .unwrap_or_default()
        .to_string();
    let r = &fit(&s)["rect"];
    let want = format!("shown at {},{} {}x{} ", r[0], r[1], r[2], r[3]);
    if !shown.starts_with(&want) {
        return Err(format!(
            "the popup first showed at another box than its final one ({shown}; want {want}); log: {log}"
        ));
    }
    println!("  {shown}");
    check_box(&mut run, &s, (480.0, 600.0))?;
    check_frame(&s)?;
    // At its start the page saw a popup's room, not one pixel (Bitwarden picks its layout from it).
    let first = run.script(true, "window.fbFirstHeight")?;
    if first.as_f64().unwrap_or(0.0) < 599.5 {
        return Err(format!(
            "at its start the popup's page saw a viewport {first} CSS px tall, not 600"
        ));
    }
    println!("  at its start the page saw {first} CSS px of height");
    shot(&run, &dir, "popup-size-open", &s)?;

    // Its menu and dialog stay inside, and can be clicked.
    let v = run.script(true, INSIDE_JS)?;
    if v["inside"] != true || v["hits"] != true {
        return Err(format!(
            "the popup's menu or dialog reaches past its edge: {v}"
        ));
    }
    println!(
        "  menu {} and dialog {} with its X {} inside {} x {}",
        v["menu"], v["dialog"], v["close"], v["vw"], v["vh"]
    );
    let s = run.state().ok_or("no state")?;
    shot(&run, &dir, "popup-size-menu-dialog", &s)?;
    let closed = run.script(
        true,
        "document.getElementById('close').click(); document.getElementById('dialog').hidden",
    )?;
    if closed != true {
        return Err("the dialog's X did not close it".into());
    }

    // A measure never moves the person's scroll: a list that fills the rest of the popup (its height from the
    // viewport, so the measure's layout grows it and would clamp its scroll) keeps its place across a change.
    run.script(true, SCROLLER_JS)?;
    std::thread::sleep(Duration::from_millis(500));
    let at = run.script(
        true,
        "const m = document.querySelector('main'); m.scrollTop = 300; m.scrollTop",
    )?;
    if at != 300 {
        return Err(format!("the probe's list does not scroll to 300: {at}"));
    }
    std::thread::sleep(Duration::from_millis(300));
    run.script(
        true,
        "const r = document.createElement('div'); r.textContent = 'one more'; document.getElementById('rows').appendChild(r); 1",
    )?;
    std::thread::sleep(Duration::from_millis(800));
    let kept = run.script(true, "document.querySelector('main').scrollTop")?;
    let s = run.state().ok_or("no state")?;
    if kept != 300 || !shown_at(480, 600)(&s) {
        return Err(format!(
            "after a change the list's scroll is {kept}, not 300 (or the popup moved: {})",
            fit(&s)
        ));
    }
    println!("  a change keeps the list scrolled at {kept}");
    run.script(
        true,
        "document.getElementById('fbscroll').remove(); document.getElementById('rows').remove(); 1",
    )?;

    // Resize on change: shorter, then no width of its own (narrow, as in Chrome).
    run.script(true, "document.documentElement.classList.add('short'); 1")?;
    let s = run.wait_for("the shorter popup", WAIT, shown_at(480, 300))?;
    check_box(&mut run, &s, (480.0, 300.0))?;
    check_frame(&s)?;
    shot(&run, &dir, "popup-size-short", &s)?;
    run.script(
        true,
        "document.documentElement.classList.remove('short'); document.documentElement.classList.add('auto'); 1",
    )?;
    let s = run.wait_for("the narrow popup", WAIT, |s| {
        let w = fit(s)["wish"][0].as_u64().unwrap_or(0);
        (25..300).contains(&w)
            && same(
                &s["extensions"]["popup_probe"]["bounds"],
                &fit(s)["rect"],
                2,
            )
    })?;
    let wish = fit(&s)["wish"].clone();
    check_box(&mut run, &s, (f(&wish[0]), f(&wish[1])))?;
    let s = run.wait_for("the narrow popup's frame", WAIT, |s| frame_ok(s).is_ok())?;
    check_frame(&s)?;
    println!("  with no width of its own the page asks {wish} (its min-content)");
    shot(&run, &dir, "popup-size-narrow", &s)?;
    // And back: its width again, the box, the frame and the rounded region grow with it.
    run.script(true, "document.documentElement.classList.remove('auto'); 1")?;
    let s = run.wait_for("the popup grown back", WAIT, |s| {
        shown_at(480, 600)(s) && frame_ok(s).is_ok()
    })?;
    check_box(&mut run, &s, (480.0, 600.0))?;
    check_frame(&s)?;
    println!("  back to 480 x 600");
    // A root with a size of its own (not a body width): the wish is that size and stays put (no flapping between
    // the root's size and the viewport's), up to Chrome's largest.
    for (w, h) in [(700u64, 500u64), (800, 600)] {
        let before = last_line(&run);
        run.script(
            true,
            &format!(
                "document.documentElement.style.cssText = 'width:{w}px;height:{h}px;min-height:0'; 1"
            ),
        )?;
        run.wait_for("the popup at the root's own size", WAIT, shown_at(w, h))?;
        std::thread::sleep(Duration::from_millis(1200));
        // A change of the DOM after the settle measures again: the wish must stay the root's size (a measure that
        // took the root at the viewport's size for "not its own" flipped it to the min-content size here).
        run.script(
            true,
            "const p = document.createElement('p'); p.className = 'fbpoke'; p.textContent = 'poke'; document.body.appendChild(p); 1",
        )?;
        std::thread::sleep(Duration::from_millis(400));
        run.script(
            true,
            "document.querySelectorAll('.fbpoke').forEach((p) => p.remove()); 1",
        )?;
        std::thread::sleep(Duration::from_millis(400));
        let s = run.state().ok_or("no state")?;
        let log = s["extensions"]["popup_log"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let from = before
            .as_deref()
            .and_then(|b| log.iter().rposition(|l| l.as_str() == Some(b)))
            .map_or(0, |i| i + 1);
        let sizes: Vec<&str> = log
            .iter()
            .skip(from)
            .filter_map(Value::as_str)
            .filter(|l| l.starts_with("size "))
            .collect();
        if !shown_at(w, h)(&s) || sizes.len() != 1 {
            return Err(format!(
                "a root of {w} x {h} did not settle at that size: {sizes:?} ({})",
                fit(&s)
            ));
        }
        check_box(&mut run, &s, (w as f64, h as f64))?;
    }
    run.script(true, "document.documentElement.style.cssText = ''; 1")?;
    run.wait_for("the popup back at 480 x 600", WAIT, shown_at(480, 600))?;
    println!("  a root of its own size (700 x 500, 800 x 600) settles at it");
    run.cmd(json!({"do": "press", "key": "escape"}))?;
    run.wait_for("the popup closed", WAIT, |s| {
        s["extensions"]["popup"].is_null() && s["extensions"]["popup_frame"].is_null()
    })?;
    println!("  Escape closes it and its frame");

    // A window too short for 600 CSS px: zoomed out, never cut.
    let s = run.state().ok_or("no state")?;
    let scale = f(&s["ui"]["scale"]).max(0.5);
    let w = s["ui"]["window"][0].as_u64().unwrap_or(1600);
    let h = (480.0 * scale).round() as u64;
    run.cmd(json!({"do": "resize", "w": w, "h": h}))?;
    run.wait_for("the short window", WAIT, |s| {
        s["ui"]["window"] == json!([w, h])
    })?;
    run.cmd(json!({"do": "ext-action", "index": 0}))?;
    let s = run.wait_for("the popup in the short window", WAIT, shown_at(480, 600))?;
    if f(&fit(&s)["zoom"]) >= 1.0 {
        return Err(format!("the popup was not zoomed to fit: {}", fit(&s)));
    }
    check_box(&mut run, &s, (480.0, 600.0))?;
    check_frame(&s)?;
    // The zoom is on before the page's first document: it saw 600 CSS px of height at its start, as unzoomed.
    let first = run.script(true, "window.fbFirstHeight")?;
    if first.as_f64().unwrap_or(0.0) < 599.5 {
        return Err(format!(
            "zoomed, at its start the popup's page saw a viewport {first} CSS px tall, not 600"
        ));
    }
    println!("  zoomed, at its start the page saw {first} CSS px of height");
    shot(&run, &dir, "popup-size-zoomed", &s)?;
    let v = run.script(true, INSIDE_JS)?;
    if v["inside"] != true || v["hits"] != true {
        return Err(format!(
            "zoomed, the popup's menu or dialog reaches past its edge: {v}"
        ));
    }
    println!(
        "  zoomed to {:.3}: menu and dialog still inside",
        f(&fit(&s)["zoom"])
    );
    run.quit()
}

/// The real extension (`--store-id`): its popup's size against Chrome's rule, its body and overlays inside.
fn real(run: &mut Run, dir: &std::path::Path, real_id: &str) -> Result<(), String> {
    run.cmd(json!({"do": "ext-action", "index": 0}))?;
    let s = run.wait_for("the real popup shown", WAIT, |s| {
        fit(s)["shown"] == true && !fit(s)["wish"].is_null()
    })?;
    // Its own size may come a moment after the first show (it reads it from storage): settle.
    let info = run.script_until(
        true,
        "the real popup's content",
        "[document.body ? document.body.innerText.trim().length : 0, document.body ? document.body.style.width : '', location.href]",
        Duration::from_secs(15),
        |v| v[0].as_u64().unwrap_or(0) > 0,
    );
    println!("  the real popup's content (text length, body width, address): {info:?}");
    let ctx_info = run.script(
        true,
        "[typeof chrome.tabs, String(chrome.tabs && chrome.tabs.getCurrent).slice(0, 90), \
         typeof chrome.extension, chrome.extension && chrome.extension.getViews ? chrome.extension.getViews({type: 'tab'}).length : -1, \
         chrome.extension && chrome.extension.getViews ? chrome.extension.getViews({type: 'popup'}).length : -1, \
         document.documentElement.className]",
    )?;
    println!("  the real popup's context: {ctx_info}");
    std::thread::sleep(Duration::from_millis(1500));
    let s = run.state().unwrap_or(s);
    let wish = fit(&s)["wish"].clone();
    println!(
        "  the real popup asks {wish}; log: {}",
        s["extensions"]["popup_log"]
    );
    // Bitwarden's own popup width (its "default", 480) and its root's minimum height (600), as in Chrome and Zen.
    if real_id == BITWARDEN && (wish[0] != 480 || wish[1] != 600) {
        return Err(format!("Bitwarden asks {wish}, not 480 x 600 as in Chrome"));
    }
    check_box(run, &s, (f(&wish[0]), f(&wish[1])))?;
    check_frame(&s)?;
    shot(run, dir, "popup-size-real", &s)?;
    let v = run.script(true, REAL_INSIDE_JS)?;
    println!("  body and overlays: {v}");
    let opened = run.script(true, REAL_OPEN_JS)?;
    println!("  opened: {opened}");
    std::thread::sleep(Duration::from_millis(600));
    let v2 = run.script(true, REAL_INSIDE_JS)?;
    println!("  with it open: {v2}");
    let s = run.state().unwrap_or_default();
    shot(run, dir, "popup-size-real-overlay", &s)?;
    for v in [&v, &v2] {
        let out = v["out"].as_array().cloned().unwrap_or_default();
        if let Some(bad) = out.iter().find(|o| o["inside"] != true) {
            return Err(format!(
                "the real popup's {bad} reaches past its edge ({v})"
            ));
        }
    }
    run.quit()
}
