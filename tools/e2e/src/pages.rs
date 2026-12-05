//! The pages' design (PR 12): each page over the page area (history, downloads, shield, extensions) is drawn
//! empty and then with rows, and Slint's own drawing of the window is written as a PNG. The shots are for the eye
//! (`--shots <folder>` keeps them; without it they go in the run's throwaway profile). The test checks only what a
//! picture can prove without a golden: each shot has the window's size and is not flat (a page that did not draw,
//! or drew one colour, fails), the empty and the filled shot of a page differ, and the downloads and extensions
//! pages, whose rows sit on a surface, have more ink (pixels off the ground) with rows than empty.
//!
//! - `page-design`: the four pages empty, then after three visits, a bookmark and a folder, a download and an
//!   extension install: the four pages filled, and the sidebar with its bookmarks.

use std::path::PathBuf;

use serde_json::{Value, json};

use crate::ext::fixture;
use crate::ext_install::install;
use crate::tabs::{WAIT, check, front_title, start, typed};
use crate::{Ctx, Run, check_park};

/// The pages, in the order [`all_pages`] shoots them.
const PAGES: [&str; 4] = ["history", "downloads", "shield", "extensions"];

/// The fewest colours a drawn page has (text with its smoothing, icons, fills; a flat shot has one or two).
const MIN_COLOURS: u64 = 24;

/// Where the shots go: `--shots`, or the run's profile.
fn shots_dir(ctx: &Ctx, run: &Run) -> Result<PathBuf, String> {
    let dir = ctx
        .shots
        .clone()
        .unwrap_or_else(|| run.profile().join("shots"));
    std::fs::create_dir_all(&dir)
        .map_err(|e| format!("the shots folder {}: {e}", dir.display()))?;
    Ok(dir)
}

/// Writes the window as `<name>.png` once the page's entrance has settled, and checks it: `area` names the count to
/// hold to [`MIN_COLOURS`] (`page_colours`: the page area alone; `colours`: the whole window). The answer is the page
/// area's ink: how much of it is drawn on, per thousand.
fn shot(run: &mut Run, dir: &std::path::Path, name: &str, area: &str) -> Result<u64, String> {
    // The entrance (at most 150 ms, spec section 13) is over well before this.
    std::thread::sleep(std::time::Duration::from_millis(400));
    let path = dir.join(format!("{name}.png"));
    let s = run.cmd(json!({"do": "snapshot", "path": path.to_string_lossy()}))?;
    let snap = &s["snapshot"];
    if let Some(e) = snap["error"].as_str() {
        return Err(format!("the shot {name}: {e}"));
    }
    let (w, h) = (
        snap["w"].as_u64().unwrap_or(0),
        snap["h"].as_u64().unwrap_or(0),
    );
    let colours = snap[area].as_u64().unwrap_or(0);
    check(
        w > 400 && h > 300 && path.is_file(),
        &format!("the shot {name} has the window's size ({w} x {h}) and a file"),
        &s,
    )?;
    check(
        colours >= MIN_COLOURS,
        &format!("the shot {name} is drawn ({colours} colours in {area}, at least {MIN_COLOURS})"),
        &s,
    )?;
    let ink = snap["page_ink"].as_u64().unwrap_or(0);
    println!(
        "  {name}: {w} x {h}, {colours} {area}, page ink {ink}, {}",
        path.display()
    );
    Ok(ink)
}

/// The bytes of a shot written before.
fn bytes(dir: &std::path::Path, name: &str) -> Vec<u8> {
    std::fs::read(dir.join(format!("{name}.png"))).unwrap_or_default()
}

/// Opens a page by its key or command, shoots it and closes it again. The answer: the page area's ink.
fn page(
    run: &mut Run,
    dir: &std::path::Path,
    name: &str,
    open: Value,
    is_open: impl Fn(&Value) -> bool,
    close: Value,
) -> Result<u64, String> {
    run.cmd(open)?;
    run.wait_for(&format!("the {name} page"), WAIT, |s| {
        is_open(s) && s["overlay"]["phase"] == "still"
    })?;
    let ink = shot(run, dir, name, "page_colours")?;
    run.cmd(close)?;
    run.wait_for(&format!("the {name} page closed"), WAIT, |s| !is_open(s))?;
    Ok(ink)
}

fn history_open(s: &Value) -> bool {
    let h = &s["records"]["history"];
    !h.is_null() && h["loaded"] == true
}

/// The four pages, shot as `<prefix>-<page>`. The answer: each page's ink, in the order of [`PAGES`].
fn all_pages(run: &mut Run, dir: &std::path::Path, prefix: &str) -> Result<Vec<u64>, String> {
    let history = page(
        run,
        dir,
        &format!("{prefix}-history"),
        json!({"do": "key", "key": "ctrl+h"}),
        history_open,
        json!({"do": "history-close"}),
    )?;
    let downloads = page(
        run,
        dir,
        &format!("{prefix}-downloads"),
        json!({"do": "downloads"}),
        |s| s["downloads"]["open"] == true,
        json!({"do": "downloads"}),
    )?;
    let shield = page(
        run,
        dir,
        &format!("{prefix}-shield"),
        json!({"do": "shield"}),
        |s| s["adblock"]["open"] == true,
        json!({"do": "shield-close"}),
    )?;
    let extensions = page(
        run,
        dir,
        &format!("{prefix}-extensions"),
        json!({"do": "extensions"}),
        |s| s["extensions"]["open"] == true,
        json!({"do": "ext-close"}),
    )?;
    Ok(vec![history, downloads, shield, extensions])
}

/// `page-design`.
pub fn design(ctx: &Ctx) -> Result<(), String> {
    let ext = fixture()?;
    let mut run = start(ctx, "/boot", "fb-e2e boot")?;
    let dir = shots_dir(ctx, &run)?;
    run.wait_for("the extensions settled", WAIT, |s| {
        s["extensions"]["settle"] == "done"
    })?;
    // The history of the start's page is cleared, so the empty shots are empty.
    run.key("ctrl+h")?;
    run.wait_for("the history page", WAIT, history_open)?;
    run.cmd(json!({"do": "history-clear"}))?;
    run.wait_for("the history cleared", WAIT, |s| {
        s["records"]["history"]["entries"]
            .as_array()
            .is_some_and(Vec::is_empty)
    })?;
    run.cmd(json!({"do": "history-close"}))?;
    run.wait_for("the history page closed", WAIT, |s| {
        s["records"]["history"].is_null()
    })?;
    let empty = all_pages(&mut run, &dir, "empty")?;

    // Rows for every page: visits, a bookmark and a folder, a download, an extension.
    for (path, title) in [
        ("/page-a", "fb-e2e page a"),
        ("/page-b", "fb-e2e page b"),
        ("/page-c", "fb-e2e page c"),
    ] {
        run.cmd(json!({"do": "address", "text": typed(ctx, path)}))?;
        run.wait_for(&format!("the page {title}"), WAIT, |s| {
            front_title(s, title)
        })?;
    }
    run.key("ctrl+d")?;
    run.wait_for("the page bookmarked", WAIT, |s| {
        s["records"]["starred"] == true
    })?;
    run.cmd(json!({"do": "bookmark-folder"}))?;
    run.wait_for("the folder", WAIT, |s| {
        s["records"]["bookmarks"]
            .as_array()
            .is_some_and(|b| b.len() >= 2)
    })?;
    run.cmd(json!({"do": "address", "text": typed(ctx, "/file.bin")}))?;
    run.wait_for("the download done", WAIT, |s| {
        s["downloads"]["items"][0]["state"] == "done"
    })?;
    install(&mut run, &ext.path().to_string_lossy())?;
    let s = run.wait_for("the page c in front", WAIT, |s| {
        front_title(s, "fb-e2e page c")
    })?;
    check_park(&s)?;
    let full = all_pages(&mut run, &dir, "full")?;
    shot(&mut run, &dir, "full-sidebar", "colours")?;

    for (i, name) in PAGES.iter().enumerate() {
        let (a, b) = (
            bytes(&dir, &format!("empty-{name}")),
            bytes(&dir, &format!("full-{name}")),
        );
        if a.is_empty() || a == b {
            return Err(format!(
                "the {name} page looks the same empty and with rows"
            ));
        }
        // A group of rows is a surface over the ground: more ink than the empty state. The shield page has no rows of
        // its own (its site line changes), and the history's rows sit on the ground with about the ink of its empty
        // state, so those two are held only to differing from their empty shot.
        if (*name == "downloads" || *name == "extensions") && full[i] <= empty[i] {
            return Err(format!(
                "the {name} page with rows has no more ink than empty ({} against {} per thousand): were its rows drawn?",
                full[i], empty[i]
            ));
        }
    }
    run.quit()
}
