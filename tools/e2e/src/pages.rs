//! The pages' design (PR 12): each page over the page area (history, downloads, shield, extensions) is drawn
//! empty and then with rows, and Slint's own drawing of the window is written as a PNG. The shots are for the eye
//! (`--shots <folder>` keeps them; without it they go in the run's throwaway profile). The test checks what a
//! picture can prove without a golden: each shot is taken once the page's fade is over, has the window's size and is
//! not flat (a page that did not draw, or drew one colour, fails); the page area (not the whole window, whose address
//! and sidebar change between the passes) differs between the empty and the filled shot of a page; the downloads
//! and extensions pages, whose rows sit on a surface, have more ink with rows than empty; and the history, whose rows
//! carry a many-coloured site icon, has more colours with rows than its grey empty state. The window's own count of
//! rows, and of rows with an icon, is checked beside the shots.
//!
//! - `page-design`: the four pages empty, then after three visits (the last to a page with an icon), a bookmark and a
//!   folder, a download, an extension with an icon and blocking turned off for the site: the four pages filled, and
//!   the sidebar with its bookmarks.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::ext::fixture;
use crate::ext_install::install;
use crate::server::{ICON_PAGE_TITLE, icon_png};
use crate::tabs::{WAIT, check, front_title, start, typed};
use crate::{Ctx, Run, check_park};

/// The pages, in the order [`all_pages`] shoots them.
const PAGES: [&str; 4] = ["history", "downloads", "shield", "extensions"];

/// The fewest colours a drawn page has (text with its smoothing, icons, fills; a flat shot has one or two).
const MIN_COLOURS: u64 = 24;

/// The longest a shot waits for the page's fade to end (the fade is at most 150 ms, spec section 13).
const SETTLE: Duration = Duration::from_secs(3);

/// What a shot found: the page area's ink (per thousand), its colours and its hash, and the app's state then.
#[derive(Clone, Debug, Default)]
pub(crate) struct Shot {
    ink: u64,
    colours: u64,
    hash: u64,
    pub(crate) state: Value,
}

/// Where the shots go: `--shots`, or the run's profile.
pub(crate) fn shots_dir(ctx: &Ctx, run: &Run) -> Result<PathBuf, String> {
    let dir = ctx
        .shots
        .clone()
        .unwrap_or_else(|| run.profile().join("shots"));
    std::fs::create_dir_all(&dir)
        .map_err(|e| format!("the shots folder {}: {e}", dir.display()))?;
    Ok(dir)
}

/// Writes the window as `<name>.png` once the page's entrance has settled (the shot is taken again until the page
/// in front is fully opaque; `whole` shots, of the sidebar, need no page) and checks it: `area` names the count to
/// hold to [`MIN_COLOURS`] (`page_colours`: the page area alone; `colours`: the whole window).
pub(crate) fn shot(
    run: &mut Run,
    dir: &std::path::Path,
    name: &str,
    area: &str,
    whole: bool,
) -> Result<Shot, String> {
    let path = dir.join(format!("{name}.png"));
    let want = path.to_string_lossy().to_string();
    let t0 = Instant::now();
    let (s, snap) = loop {
        let s = run.cmd(json!({"do": "snapshot", "path": want}))?;
        let snap = s["snapshot"].clone();
        if let Some(e) = snap["error"].as_str() {
            return Err(format!("the shot {name}: {e}"));
        }
        // The answer is this shot's, not an earlier one's.
        check(
            snap["path"].as_str() == Some(want.as_str()),
            &format!("the shot {name} is the one asked for ({})", snap["path"]),
            &s,
        )?;
        let opacity = snap["page_opacity"].as_f64().unwrap_or(0.0);
        if whole || opacity >= 0.999 {
            break (s, snap);
        }
        if t0.elapsed() > SETTLE {
            return Err(format!(
                "the shot {name}: the page's fade did not end (opacity {opacity} after {SETTLE:?})"
            ));
        }
        std::thread::sleep(Duration::from_millis(30));
    };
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
    let got = Shot {
        ink: snap["page_ink"].as_u64().unwrap_or(0),
        colours: snap["page_colours"].as_u64().unwrap_or(0),
        hash: snap["page_hash"].as_u64().unwrap_or(0),
        state: s.clone(),
    };
    println!(
        "  {name}: {w} x {h}, {colours} {area}, page ink {}, {}",
        got.ink,
        path.display()
    );
    Ok(got)
}

/// Opens a page by its key or command, shoots it and closes it again.
fn page(
    run: &mut Run,
    dir: &std::path::Path,
    name: &str,
    open: Value,
    is_open: impl Fn(&Value) -> bool,
    close: Value,
) -> Result<Shot, String> {
    run.cmd(open)?;
    run.wait_for(&format!("the {name} page"), WAIT, |s| {
        // Its own tab (2026-12-12): nothing of a web page to cover.
        is_open(s) && s["overlay"]["phase"] == "live"
    })?;
    let got = shot(run, dir, name, "page_colours", false)?;
    run.cmd(close)?;
    run.wait_for(&format!("the {name} page closed"), WAIT, |s| !is_open(s))?;
    Ok(got)
}

fn history_open(s: &Value) -> bool {
    let h = &s["records"]["history"];
    !h.is_null() && h["loaded"] == true
}

/// The four pages, shot as `<prefix>-<page>`, in the order of [`PAGES`].
fn all_pages(run: &mut Run, dir: &std::path::Path, prefix: &str) -> Result<Vec<Shot>, String> {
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
        json!({"do": "key", "key": "ctrl+w"}),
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

/// The probe extension with an icon: [`icon_png`] as `icon.png`, named in its manifest's `icons`.
fn fixture_with_icon() -> Result<tempfile::TempDir, String> {
    let ext = fixture()?;
    let manifest = ext.path().join("manifest.json");
    let text = std::fs::read_to_string(&manifest).map_err(|e| format!("the manifest: {e}"))?;
    let mut m: Value = serde_json::from_str(&text).map_err(|e| format!("the manifest: {e}"))?;
    m["icons"] = json!({"32": "icon.png"});
    std::fs::write(&manifest, m.to_string()).map_err(|e| format!("the manifest: {e}"))?;
    std::fs::write(ext.path().join("icon.png"), icon_png())
        .map_err(|e| format!("the extension's icon: {e}"))?;
    Ok(ext)
}

/// `page-design`.
pub fn design(ctx: &Ctx) -> Result<(), String> {
    let ext = fixture_with_icon()?;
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

    // Rows for every page: visits (the last to a page with an icon: the engine gives the other pages a plain globe,
    // and a site's mark is the last icon seen on it), a bookmark and a folder, a
    // download, an extension with an icon, and the site's blocking turned off.
    for (path, title) in [
        ("/page-b", "fb-e2e page b"),
        ("/page-c", "fb-e2e page c"),
        ("/icon-page", ICON_PAGE_TITLE),
    ] {
        run.cmd(json!({"do": "address", "text": typed(ctx, path)}))?;
        run.wait_for(&format!("the page {title}"), WAIT, |s| {
            front_title(s, title)
        })?;
    }
    run.wait_for("the site's icon", WAIT, |s| {
        s["marks"]["site_icons"].as_u64().unwrap_or(0) >= 1
    })?;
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
    run.wait_for("the icon page in front", WAIT, |s| {
        front_title(s, ICON_PAGE_TITLE)
    })?;
    run.cmd(json!({"do": "shield-site"}))?;
    let s = run.wait_for("the site's blocking off", WAIT, |s| {
        s["adblock"]["site_on"] == false
            && s["overlay"]["phase"] == "live"
            && front_title(s, ICON_PAGE_TITLE)
    })?;
    check_park(&s)?;
    // The rows carry their icons: the site's in the history and the bookmark, the extension's own.
    check(
        s["marks"]["bookmark_icons"].as_u64().unwrap_or(0) >= 1
            && s["marks"]["ext_icons"].as_u64().unwrap_or(0) >= 1,
        &format!(
            "the bookmark and the extension show their icons: {}",
            s["marks"]
        ),
        &s,
    )?;
    let full = all_pages(&mut run, &dir, "full")?;
    // The state while the history page was open, at its shot.
    let history = &full[0].state;
    check(
        history["records"]["history"]["entries"]
            .as_array()
            .is_some_and(|e| e.len() >= 3)
            && history["marks"]["history_rows"].as_u64().unwrap_or(0) >= 3
            && history["marks"]["history_icons"].as_u64().unwrap_or(0) >= 3,
        &format!(
            "the history page had the three visits with the site's icon: {}",
            history["marks"]
        ),
        history,
    )?;
    shot(&mut run, &dir, "full-sidebar", "colours", true)?;

    for (i, name) in PAGES.iter().enumerate() {
        let (a, b) = (&empty[i], &full[i]);
        if a.hash == 0 || a.hash == b.hash {
            return Err(format!(
                "the {name} page area looks the same empty and with rows"
            ));
        }
        // A group of rows is a surface over the ground: more ink than the empty state. The history's rows sit on
        // the ground with about the ink of its empty state, but carry the site's many-coloured icon; the shield page
        // has no rows of its own (its site switch and line change).
        if (*name == "downloads" || *name == "extensions") && b.ink <= a.ink {
            return Err(format!(
                "the {name} page with rows has no more ink than empty ({} against {} per thousand): were its rows drawn?",
                b.ink, a.ink
            ));
        }
        if *name == "history" && b.colours <= a.colours {
            return Err(format!(
                "the history page with rows has no more colours than empty ({} against {}): were its rows drawn?",
                b.colours, a.colours
            ));
        }
    }
    run.quit()
}
