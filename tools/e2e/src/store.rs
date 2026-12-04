//! The store scenarios (PR 5): history, bookmarks and the address bar's suggestions, kept in the profile's
//! `browser.db`. A restart is a second run on the first run's profile, started with no address.
//!
//! - `store-history`: three pages visited in one tab are in the history page in order, newest first; after a
//!   restart they still are, and the restored tab's load did not count as a visit. A row is deleted, then all.
//! - `store-bookmark`: Ctrl+D bookmarks a page; after a restart the star is set, the bookmark is in the sidebar
//!   and a click on it opens the page in a new blank tab. The star then removes it.
//! - `store-suggest`: typing part of a visited page's title into a new tab's address field suggests that
//!   page (and not another), the list covers the page with its still, and a click on it opens the page.

use std::time::Duration;

use serde_json::{Value, json};

use crate::tabs::{WAIT, active, check, front_title, start, tabs, typed};
use crate::{Ctx, Run, check_park};

const START: Duration = Duration::from_secs(45);

fn records(s: &Value) -> &Value {
    &s["records"]
}

/// The history page's addresses, when it is open and answered.
fn history_urls(s: &Value) -> Option<Vec<String>> {
    let h = &records(s)["history"];
    if h.is_null() || h["loaded"] != true {
        return None;
    }
    Some(
        h["entries"]
            .as_array()
            .map(|e| {
                e.iter()
                    .map(|x| x["url"].as_str().unwrap_or("").to_string())
                    .collect()
            })
            .unwrap_or_default(),
    )
}

/// The page's address for a test path.
fn url(ctx: &Ctx, path: &str) -> String {
    format!("{}{path}", ctx.base)
}

/// The front tab goes to `path` through the address field, and its page loads.
fn go(run: &mut Run, ctx: &Ctx, path: &str, title: &str) -> Result<Value, String> {
    run.cmd(json!({"do": "address", "text": typed(ctx, path)}))?;
    run.wait_for(&format!("the page {title}"), WAIT, |s| {
        front_title(s, title)
    })
}

/// `store-history`.
pub fn history(ctx: &Ctx) -> Result<(), String> {
    let mut run = start(ctx, "/page-a", "fb-e2e page a")?;
    go(&mut run, ctx, "/page-b", "fb-e2e page b")?;
    go(&mut run, ctx, "/page-c", "fb-e2e page c")?;
    let order = [
        url(ctx, "/page-c"),
        url(ctx, "/page-b"),
        url(ctx, "/page-a"),
    ];
    run.key("ctrl+h")?;
    let s = run.wait_for("the history page with three pages", WAIT, |s| {
        history_urls(s).is_some_and(|u| u.len() == 3)
    })?;
    check(
        history_urls(&s).as_deref() == Some(&order[..]),
        &format!("the history in order, newest first: {:?}", history_urls(&s)),
        &s,
    )?;
    // The history page reaches over the page: the page is hidden behind its still.
    run.wait_for("the page covered by the history page", WAIT, |s| {
        s["overlay"]["phase"] == "still"
    })?;
    run.key("ctrl+h")?;
    run.wait_for("the history page closed", WAIT, |s| {
        records(s)["history"].is_null() && s["overlay"]["phase"] == "live"
    })?;
    run.quit()?;
    let profile = run.take_profile()?;
    let mut run = Run::start_on(ctx, "", &[], profile)?;
    run.wait_for("page c restored", START, |s| {
        front_title(s, "fb-e2e page c")
    })?;
    run.key("ctrl+h")?;
    let s = run.wait_for("the history after the restart", WAIT, |s| {
        history_urls(s).is_some_and(|u| u.len() == 3)
    })?;
    check(
        history_urls(&s).as_deref() == Some(&order[..]),
        &format!("the same history after the restart: {:?}", history_urls(&s)),
        &s,
    )?;
    check(
        records(&s)["history"]["entries"][0]["visits"] == 1,
        "the restored tab's load was not a visit",
        &s,
    )?;
    check_park(&s)?;
    // One row deleted (page b), then all.
    run.cmd(json!({"do": "history-delete", "index": 1}))?;
    let want = [url(ctx, "/page-c"), url(ctx, "/page-a")];
    run.wait_for("page b deleted from the history", WAIT, |s| {
        history_urls(s).as_deref() == Some(&want[..])
    })?;
    run.cmd(json!({"do": "history-clear"}))?;
    run.wait_for("the history cleared", WAIT, |s| {
        history_urls(s).is_some_and(|u| u.is_empty())
    })?;
    run.quit()
}

/// `store-bookmark`.
pub fn bookmark(ctx: &Ctx) -> Result<(), String> {
    let a = url(ctx, "/page-a");
    let mut run = start(ctx, "/page-a", "fb-e2e page a")?;
    run.wait_for("the star", WAIT, |s| records(s)["can_star"] == true)?;
    run.key("ctrl+d")?;
    let s = run.wait_for("the page bookmarked", WAIT, |s| {
        records(s)["starred"] == true
    })?;
    check(
        records(&s)["bookmarks"]
            .as_array()
            .is_some_and(|b| b.len() == 1 && b[0]["url"] == a.as_str()),
        "the bookmark is in the sidebar",
        &s,
    )?;
    run.quit()?;
    let profile = run.take_profile()?;
    let mut run = Run::start_on(ctx, "", &[], profile)?;
    let s = run.wait_for("the star set after the restart", START, |s| {
        front_title(s, "fb-e2e page a") && records(s)["starred"] == true
    })?;
    check(
        records(&s)["bookmarks"][0]["title"] == "fb-e2e page a",
        "the bookmark keeps its title",
        &s,
    )?;
    // A new blank tab, then a click on the bookmark: it opens there.
    run.key("ctrl+t")?;
    let s = run.wait_for("a blank tab in front", WAIT, |s| {
        tabs(s).len() == 2 && records(s)["can_star"] == false
    })?;
    let blank = active(&s);
    run.cmd(json!({"do": "bookmark-click", "index": 0}))?;
    let s = run.wait_for("the bookmark opened in the blank tab", WAIT, |s| {
        active(s) == blank && front_title(s, "fb-e2e page a") && records(s)["starred"] == true
    })?;
    check(tabs(&s).len() == 2, "no other tab was opened", &s)?;
    check_park(&s)?;
    // The star removes it.
    run.cmd(json!({"do": "star"}))?;
    run.wait_for("the bookmark removed", WAIT, |s| {
        records(s)["starred"] == false
            && records(s)["bookmarks"]
                .as_array()
                .is_some_and(Vec::is_empty)
    })?;
    run.quit()
}

/// `store-suggest`.
pub fn suggest(ctx: &Ctx) -> Result<(), String> {
    let nav = url(ctx, "/nav-1");
    let mut run = start(ctx, "/nav-1", "fb-e2e nav 1")?;
    go(&mut run, ctx, "/page-b", "fb-e2e page b")?;
    run.key("ctrl+t")?;
    run.cmd(json!({"do": "type", "text": "nav 1"}))?;
    let s = run.wait_for("a suggestion for the typed title", WAIT, |s| {
        records(s)["suggestions"]
            .as_array()
            .is_some_and(|l| !l.is_empty())
    })?;
    let list = records(&s)["suggestions"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    check(
        list.len() == 1 && list[0]["url"] == nav.as_str() && list[0]["title"] == "fb-e2e nav 1",
        &format!("only nav 1 is suggested: {list:?}"),
        &s,
    )?;
    // The list reaches over the page: the page hides behind its still.
    run.wait_for("the page covered by the list", WAIT, |s| {
        s["overlay"]["phase"] == "still"
    })?;
    run.cmd(json!({"do": "suggest-pick", "index": 0}))?;
    let s = run.wait_for("the suggestion opened", WAIT, |s| {
        active(s) == "t2"
            && front_title(s, "fb-e2e nav 1")
            && s["overlay"]["phase"] == "live"
            && records(s)["suggestions"]
                .as_array()
                .is_some_and(Vec::is_empty)
    })?;
    check_park(&s)?;
    run.quit()
}
