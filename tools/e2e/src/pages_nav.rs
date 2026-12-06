//! The internal pages act as pages of the tab (PR 16, Max 2026-12-06: "when you're on the extension page you can't
//! get away from it ... it's just a normal page like any other"). For each of the history, downloads, shield and
//! extensions pages, every way out leaves it and shows what was asked, live:
//!
//! - Back (the key, and the button's code, not a click): the page under it, with no navigation of the tab.
//! - Ctrl+L, an address and Enter; the toolbar field, an address and Enter; a suggestion of the toolbar field; a
//!   bookmark; a row of the history page: the tab goes there. Back from there shows the internal page again, and
//!   Back once more the page under.
//! - Forward (the key, and the button): the tab's next page.
//! - A new tab, and "Switch to tab" in the centered bar: the other tab, with no internal page over it, and none over
//!   the first tab when it comes back.
//!
//! On a hidden desktop (`tools/e2e/hidden.ps1`) it runs with `--e2e-focus`, the focus calls included.
//!
//! While the page is up the address field shows its name, and Back is on. After a plain Back or Forward the field
//! shows the new address at once (it showed the one before until the next frame).

use std::time::Duration;

use serde_json::{Value, json};

use crate::tabs::front_title;
use crate::{Ctx, Run, check_park};

const NAV1: &str = "fb-e2e nav 1";
const NAV2: &str = "fb-e2e nav 2";

/// The four pages: the label the field shows, and how each opens.
const PAGES: [&str; 4] = ["History", "Downloads", "Shield", "Extensions"];

fn open_page(run: &mut Run, label: &str) -> Result<(), String> {
    match label {
        "History" => run.key("ctrl+h")?,
        "Downloads" => run.cmd(json!({"do": "downloads"}))?,
        "Shield" => run.cmd(json!({"do": "shield"}))?,
        _ => run.cmd(json!({"do": "extensions"}))?,
    };
    let s = run.wait_for(&format!("the {label} page"), Duration::from_secs(10), |s| {
        s["internal_page"] == label && s["ui"]["address"] == label
    })?;
    if s["bar"]["can_back"] != true {
        return Err(format!("{label}: Back is off while the page is up"));
    }
    if s["bar"]["window_title"] != label {
        return Err(format!(
            "{label}: the window's title is {}",
            s["bar"]["window_title"]
        ));
    }
    Ok(())
}

/// The internal page is gone and the tab in front shows `title` at `url`, live, the field showing its address.
fn left(run: &mut Run, what: &str, url: &str, title: &str) -> Result<Value, String> {
    run.wait_for(what, Duration::from_secs(20), |s| {
        s["internal_page"].is_null()
            && s["title"] == title
            && s["bar"]["loading"] != true
            && s["overlay"]["phase"] == "live"
            && s["probe"]["visible"] == true
            && s["ui"]["address"]
                .as_str()
                .is_some_and(|a| a.starts_with(url))
            && s["downloads"]["shown"] != true
            && s["extensions"]["shown"] != true
            && s["adblock"]["shown"] != true
    })
}

/// The internal page `label` is up again over the tab's page at `title`.
fn back_on_page(run: &mut Run, what: &str, label: &str, title: &str) -> Result<(), String> {
    run.wait_for(what, Duration::from_secs(20), |s| {
        s["internal_page"] == label && front_title(s, title) && s["ui"]["address"] == label
    })?;
    Ok(())
}

fn submit_in_bar(run: &mut Run, text: &str) -> Result<(), String> {
    run.key("ctrl+l")?;
    run.wait_for("the centered bar", Duration::from_secs(10), |s| {
        s["omni"]["state"] == "open"
    })?;
    run.cmd(json!({"do": "type-here", "text": text}))?;
    run.cmd(json!({"do": "press", "key": "enter"}))?;
    Ok(())
}

/// `pages-leave`.
pub fn leave(ctx: &Ctx) -> Result<(), String> {
    let (nav1, nav2) = (format!("{}/nav-1", ctx.base), format!("{}/nav-2", ctx.base));
    for label in PAGES {
        // On a hidden desktop the window takes the keys for real, as on Max's screen (the focus calls run).
        let flags: Vec<std::ffi::OsString> = if ctx.hidden_desktop {
            vec!["--e2e-focus".into()]
        } else {
            Vec::new()
        };
        let mut run = Run::start_with(ctx, &nav2, &flags, |_| Ok(()))?;
        let s = run.wait_for("the first page", Duration::from_secs(45), |s| {
            front_title(s, NAV2)
        })?;
        check_park(&s)?;
        // nav-2 is in the history and bookmarked, and the tab is at nav-1 with nav-2 behind it.
        run.wait_for("the bookmarks", Duration::from_secs(10), |s| {
            s["records"]["bookmarks_loaded"] == true && s["records"]["can_star"] == true
        })?;
        run.cmd(json!({"do": "star"}))?;
        run.wait_for("the bookmark", Duration::from_secs(10), |s| {
            s["records"]["bookmarks"]
                .as_array()
                .is_some_and(|b| !b.is_empty())
        })?;
        run.cmd(json!({"do": "address", "text": nav1}))?;
        left(&mut run, "nav-1", &nav1, NAV1)?;

        // Back, the key: the page under it, the tab stays.
        open_page(&mut run, label)?;
        run.key("alt+left")?;
        left(&mut run, &format!("{label}: Back"), &nav1, NAV1)?;
        // Back, the button.
        open_page(&mut run, label)?;
        run.cmd(json!({"do": "nav-button", "which": "back"}))?;
        left(&mut run, &format!("{label}: the Back button"), &nav1, NAV1)?;
        println!("  {label}: Back (key and button) shows the page under it");

        // Ctrl+L, an address, Enter; then Back shows the page again, and Back once more the page under it.
        open_page(&mut run, label)?;
        run.key("ctrl+l")?;
        let s = run.wait_for("the centered bar", Duration::from_secs(10), |s| {
            s["omni"]["state"] == "open" && s["omni"]["drawn"] == true
        })?;
        let text = s["omni"]["text"].clone();
        run.cmd(json!({"do": "press", "key": "escape"}))?;
        if text != label {
            return Err(format!("{label}: Ctrl+L shows {text}, not the page's name"));
        }
        run.wait_for("the bar closed", Duration::from_secs(10), |s| {
            s["omni"]["state"] == "closed" && s["internal_page"] == label
        })?;
        submit_in_bar(&mut run, &nav2)?;
        left(&mut run, &format!("{label}: Ctrl+L and Enter"), &nav2, NAV2)?;
        run.key("alt+left")?;
        back_on_page(&mut run, &format!("{label}: Back to it"), label, NAV1)?;
        run.cmd(json!({"do": "nav-button", "which": "back"}))?;
        left(&mut run, &format!("{label}: Back again"), &nav1, NAV1)?;
        println!(
            "  {label}: Ctrl+L and Enter goes there; Back shows the page again, then the page under it"
        );

        // Forward, the key and the button: the tab's next page (nav-2 is ahead now).
        run.wait_for("Forward on", Duration::from_secs(10), |s| {
            s["bar"]["can_forward"] == true
        })?;
        run.key("alt+right")?;
        left(
            &mut run,
            "plain Forward: the field shows the new address",
            &nav2,
            NAV2,
        )?;
        run.key("alt+left")?;
        left(
            &mut run,
            "plain Back: the field shows the address",
            &nav1,
            NAV1,
        )?;
        open_page(&mut run, label)?;
        run.key("alt+right")?;
        left(&mut run, &format!("{label}: Forward"), &nav2, NAV2)?;
        run.key("alt+left")?;
        left(&mut run, "back at nav-1", &nav1, NAV1)?;
        open_page(&mut run, label)?;
        run.cmd(json!({"do": "nav-button", "which": "forward"}))?;
        left(
            &mut run,
            &format!("{label}: the Forward button"),
            &nav2,
            NAV2,
        )?;
        run.key("alt+left")?;
        left(&mut run, "back at nav-1", &nav1, NAV1)?;
        println!("  {label}: Forward (key and button) goes to the next page");

        // The toolbar field: an address and Enter.
        open_page(&mut run, label)?;
        run.cmd(json!({"do": "click-address"}))?;
        run.cmd(json!({"do": "type-here", "text": nav2}))?;
        run.cmd(json!({"do": "press", "key": "enter"}))?;
        left(
            &mut run,
            &format!("{label}: the toolbar field"),
            &nav2,
            NAV2,
        )?;
        run.key("alt+left")?;
        back_on_page(&mut run, &format!("{label}: Back to it"), label, NAV1)?;
        run.key("alt+left")?;
        left(&mut run, &format!("{label}: Back again"), &nav1, NAV1)?;
        println!("  {label}: the toolbar field's Enter goes there");

        // A suggestion of the toolbar field.
        open_page(&mut run, label)?;
        run.cmd(json!({"do": "type", "text": "nav 2"}))?;
        let s = run.wait_for("a suggestion", Duration::from_secs(10), |s| {
            s["records"]["suggestions"]
                .as_array()
                .is_some_and(|l| l.iter().any(|x| x["title"] == NAV2))
        })?;
        let i = s["records"]["suggestions"]
            .as_array()
            .and_then(|l| l.iter().position(|x| x["title"] == NAV2))
            .unwrap_or(0);
        run.cmd(json!({"do": "click-suggestion", "index": i}))?;
        left(&mut run, &format!("{label}: a suggestion"), &nav2, NAV2)?;
        run.key("alt+left")?;
        back_on_page(&mut run, &format!("{label}: Back to it"), label, NAV1)?;
        run.key("alt+left")?;
        left(&mut run, &format!("{label}: Back again"), &nav1, NAV1)?;
        println!("  {label}: a suggestion goes there");

        // A bookmark in the sidebar.
        open_page(&mut run, label)?;
        run.cmd(json!({"do": "bookmark-click", "index": 0}))?;
        left(&mut run, &format!("{label}: a bookmark"), &nav2, NAV2)?;
        run.key("alt+left")?;
        back_on_page(&mut run, &format!("{label}: Back to it"), label, NAV1)?;
        run.key("alt+left")?;
        left(&mut run, &format!("{label}: Back again"), &nav1, NAV1)?;
        println!("  {label}: a bookmark goes there");

        // A row of the history page (that page only): the tab goes there, and Back shows the history again.
        if label == "History" {
            open_page(&mut run, label)?;
            let s = run.wait_for("the history rows", Duration::from_secs(10), |s| {
                s["records"]["history"]["entries"]
                    .as_array()
                    .is_some_and(|l| l.iter().any(|x| x["url"] == nav2.as_str()))
            })?;
            let i = s["records"]["history"]["entries"]
                .as_array()
                .and_then(|l| l.iter().position(|x| x["url"] == nav2.as_str()))
                .unwrap_or(0);
            run.cmd(json!({"do": "history-open", "index": i}))?;
            left(&mut run, &format!("{label}: a history row"), &nav2, NAV2)?;
            run.key("alt+left")?;
            back_on_page(&mut run, &format!("{label}: Back to it"), label, NAV1)?;
            run.key("alt+left")?;
            left(&mut run, &format!("{label}: Back again"), &nav1, NAV1)?;
            println!("  {label}: a history row goes there");
        }

        // A new tab: a blank tab in front with no page over it; closed, the first tab shows its page.
        open_page(&mut run, label)?;
        run.cmd(json!({"do": "new-tab"}))?;
        run.wait_for(
            &format!("{label}: a new tab"),
            Duration::from_secs(10),
            |s| {
                s["active_index"] == 1
                    && s["internal_page"].is_null()
                    && s["ui"]["address"] == ""
                    && s["downloads"]["shown"] != true
                    && s["extensions"]["shown"] != true
                    && s["adblock"]["shown"] != true
            },
        )?;
        run.key("ctrl+w")?;
        left(
            &mut run,
            &format!("{label}: the first tab again"),
            &nav1,
            NAV1,
        )?;
        println!("  {label}: a new tab shows no page over it, nor does the first tab after");

        // "Switch to tab" in the centered bar.
        run.cmd(json!({"do": "new-tab"}))?;
        run.cmd(json!({"do": "address", "text": nav2}))?;
        left(&mut run, "the second tab", &nav2, NAV2)?;
        run.cmd(json!({"do": "pick", "index": 0}))?;
        left(&mut run, "the first tab", &nav1, NAV1)?;
        open_page(&mut run, label)?;
        run.key("ctrl+l")?;
        run.cmd(json!({"do": "type-here", "text": "nav 2"}))?;
        run.wait_for("the other tab offered", Duration::from_secs(10), |s| {
            s["records"]["tab_hits"]
                .as_array()
                .is_some_and(|t| !t.is_empty())
        })?;
        run.cmd(json!({"do": "click-suggestion", "index": 0}))?;
        let s = left(&mut run, &format!("{label}: Switch to tab"), &nav2, NAV2)?;
        if s["active_index"] != 1 {
            return Err(format!(
                "{label}: Switch to tab left tab {} in front",
                s["active_index"]
            ));
        }
        run.cmd(json!({"do": "pick", "index": 0}))?;
        left(
            &mut run,
            &format!("{label}: the first tab again"),
            &nav1,
            NAV1,
        )?;
        println!(
            "  {label}: Switch to tab goes to the other tab; the first has no page over it after"
        );
        run.quit()?;
    }
    Ok(())
}
