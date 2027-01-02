//! The command line: `FlareBrowser.exe [--user-data-dir <dir>] [--e2e] [url]`.
//!
//! Hidden flags of the extension probe (PR 2, spec section 2.2): `--load-extension <folder>` adds the
//! unpacked extension in the folder before the first page loads, and `--ext-popup` then opens its popup
//! page in a small second view above the page. The extensions page replaces both in PR 9. Both work only
//! with `--e2e` and an explicit `--user-data-dir` (see [`Args::probe_extension`]): the engine keeps an added
//! extension in the profile, so a launch on the person's own profile would leave it there with no way to
//! remove it yet.
//!
//! Hidden flags of the ad blocker's tests (PR 7): `--filter-list <url>` (again for more) replaces the default filter
//! lists with these, and `--filter-resources <url>` the scriptlet resources. Like the probe flags they work only with
//! `--e2e` and an explicit `--user-data-dir` ([`Args::adblock_sources`]). Under `--e2e` without them, nothing is
//! fetched at all: a test never reaches the network. `--no-request-filter` (same rule) sets no request filter and no
//! page script in the engine at all: the baseline of the ad blocker's perf test.
//!
//! Install by Chrome Web Store id is on in a normal run (Max's yes, 2026-12-05): packages come from the store's
//! update endpoint over HTTPS only. Hidden flags of the extensions' tests (PR 9, PR 11): `--ext-store-endpoint <url>`
//! fetches store installs from this address instead (the e2e's local server, plain HTTP allowed), and
//! `--ext-store-site <url>` makes `<url>/detail/<name>/<id>` count as a store page and `<url>/` the store's home.
//! Same rule: only with `--e2e` and an explicit `--user-data-dir` ([`Args::store_endpoint`], [`Args::store_site`]).
//! Under `--e2e` without the endpoint flag install by store id is off, so a test never reaches the store.
//!
//! Hidden flags of tab sleeping and the RAM tool (PR 10): `--sleep-after-ms <n>` and `--discard-after-ms <n>` replace
//! the times before level 1 and level 2 (short ones for the tests), `--engine-switch-off <name>` (again for more)
//! leaves one of the engine's switches out ([`fb_web::switches`], names from that list only), and `--ram-baseline`
//! is a stock WebView2: no switches, no low memory target for pages behind, no sleeping. Same rule: only with `--e2e`
//! and an explicit `--user-data-dir` ([`Args::ram_flags`]).
//!
//! The one-off import (PR 4, docs/downloads-popup-and-import.md part 2): `--import-file <path>` reads a JSON file the
//! by-hand import tool wrote (`import_file.rs`), puts its cookies, history and bookmarks in the profile, deletes the
//! file and ends (`import_run.rs`); `--import-dry-run` only checks it and writes the counts. It is accepted ONLY with an
//! explicit `--user-data-dir` ([`Args::import`]): without one the launch is refused, never run on the default profile
//! by a slip. There is no window: it is not `--e2e`, and it never starts the app.
//!
//! `--open-url <address>` is what the setup program registers for web links (docs/installer.md). Everything after it is
//! the address, never a flag: a link comes from any program, and one with a quote in it would otherwise end its own
//! argument and add flags. Only a web address opens. A second launch hands it over as one argument ([`whole_link`]).
//!
//! `--standby` starts the copy that waits with no window, and `--end-standby` ends it (`standby.rs`).
//!
//! `--user-data-dir` gives a separate profile, and with it a separate mutex, pipe and AUMID (spec
//! section 5). `--e2e` is the test mode: the window is parked off-screen and unfocusable, and the e2e
//! hook writes the page's state into `<profile>\e2e\` (see `e2e.rs`). A `--user-data-dir` value may
//! not start with `-`. Anything else that starts with `-` is ignored; the first other word is the
//! address to open.

use std::path::PathBuf;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Args {
    pub user_data_dir: Option<PathBuf>,
    pub e2e: bool,
    /// `--standby`: start with no window and wait to be wanted (`standby.rs`).
    pub standby: bool,
    /// `--end-standby`: a waiting copy ends; nothing starts.
    pub end_standby: bool,
    /// `--load-extension <folder>`: an unpacked extension to add before the first page loads.
    pub load_extension: Option<PathBuf>,
    /// `--ext-popup`: open the loaded extension's popup in a second small view.
    pub ext_popup: bool,
    /// `--filter-list <url>`, in the order given: the filter lists to use in place of the defaults.
    pub filter_lists: Vec<String>,
    /// `--filter-resources <url>`: the scriptlet resources to use in place of the default.
    pub filter_resources: Option<String>,
    /// `--no-request-filter`: no request filter nor page script is set (the perf test's baseline).
    pub no_request_filter: bool,
    /// `--ext-store-endpoint <url>`: where store installs are fetched from (the e2e's server).
    pub ext_store_endpoint: Option<String>,
    /// `--ext-store-site <url>`: the e2e's fake store pages (its home and detail pages).
    pub ext_store_site: Option<String>,
    /// `--sleep-after-ms <n>` and `--discard-after-ms <n>`: the times before level 1 and level 2 of tab sleeping.
    pub sleep_after_ms: Option<u64>,
    pub discard_after_ms: Option<u64>,
    /// `--engine-switch-off <name>`: engine switches left out (known names only).
    pub switches_off: Vec<String>,
    /// `--ram-baseline`: a stock WebView2 (no switches, no low memory target, no sleeping).
    pub ram_baseline: bool,
    /// `--e2e-focus`: the e2e window takes the keys for real (only on a hidden desktop, PR 16).
    pub e2e_focus: bool,
    /// `--import-file <path>`: a file of cookies, history and bookmarks to import and delete ([`Args::import`]).
    pub import_file: Option<PathBuf>,
    /// `--import-dry-run`: check the import file and write the counts only; nothing is written to the profile.
    pub import_dry_run: bool,
    /// `--e2e-web-ntp`: the new tab is the web page under `--e2e` too (a normal run always has it; the older e2e
    /// scenarios of the Slint page keep it off).
    pub e2e_web_ntp: bool,
    /// `--e2e-local-tools`: localhost pages get their tools (the wait, the errors, the terminal's offer) under `--e2e`
    /// too. The runner's own pages are on 127.0.0.1, so the other scenarios keep them off.
    pub e2e_local_tools: bool,
    /// `--e2e-no-view-ahead`: under `--e2e`, no blank view is made ahead for the person's own new tab address.
    pub e2e_no_view_ahead: bool,
    /// `--e2e-motion`: the tab switch effect and the tab rows' motion run under `--e2e` too (they never do otherwise).
    pub e2e_motion: bool,
    /// `--setup`: show the first-run setup page at the start, though the profile has a look saved (not under `--e2e`).
    pub setup: bool,
    /// The address or search text the person gave, as typed.
    pub url: Option<String>,
    /// Flags that were not understood (logged, never fatal).
    pub unknown: Vec<String>,
}

impl Args {
    /// Parses the arguments after the program name.
    pub fn parse(args: impl IntoIterator<Item = String>) -> Self {
        let mut out = Args::default();
        let mut it = whole_link(args).into_iter().peekable();
        while let Some(a) = it.next() {
            if let Some(link) = a.strip_prefix(OPEN_URL) {
                // As text, an address with a space in it would be a web search.
                out.url = Some(link.replace(' ', "%20")).filter(|u| fb_store::web_address(u));
            } else if a == "--e2e" {
                out.e2e = true;
            } else if a == crate::standby::FLAG {
                out.standby = true;
            } else if a == crate::standby::END_FLAG {
                out.end_standby = true;
            } else if a == "--ext-popup" {
                out.ext_popup = true;
            } else if a == "--no-request-filter" {
                out.no_request_filter = true;
            } else if a == "--ram-baseline" {
                out.ram_baseline = true;
            } else if a == "--e2e-focus" {
                out.e2e_focus = true;
            } else if a == "--import-dry-run" {
                out.import_dry_run = true;
            } else if a == "--import-file" {
                if let Some(file) = it.next_if(|d| !d.is_empty() && !d.starts_with('-')) {
                    out.import_file = Some(absolute_dir(file));
                }
            } else if let Some(file) = a.strip_prefix("--import-file=") {
                if !file.is_empty() {
                    out.import_file = Some(absolute_dir(file));
                }
            } else if a == "--setup" {
                out.setup = true;
            } else if a == "--e2e-motion" {
                out.e2e_motion = true;
            } else if a == "--e2e-no-view-ahead" {
                out.e2e_no_view_ahead = true;
            } else if a == "--e2e-web-ntp" {
                out.e2e_web_ntp = true;
            } else if a == "--e2e-local-tools" {
                out.e2e_local_tools = true;
            } else if a == "--sleep-after-ms" || a == "--discard-after-ms" {
                if let Some(ms) = it
                    .next_if(|d| !d.starts_with('-'))
                    .and_then(|d| d.parse::<u64>().ok())
                {
                    if a == "--sleep-after-ms" {
                        out.sleep_after_ms = Some(ms);
                    } else {
                        out.discard_after_ms = Some(ms);
                    }
                }
            } else if a == "--engine-switch-off" {
                if let Some(name) = it.next_if(|d| fb_web::switches::known(d)) {
                    out.switches_off.push(name);
                }
            } else if a == "--filter-list" || a == "--filter-resources" {
                if let Some(url) = it.next_if(|d| !d.is_empty() && !d.starts_with('-')) {
                    if a == "--filter-list" {
                        out.filter_lists.push(url);
                    } else {
                        out.filter_resources = Some(url);
                    }
                }
            } else if a == "--ext-store-endpoint" || a == "--ext-store-site" {
                if let Some(url) = it.next_if(|d| !d.is_empty() && !d.starts_with('-')) {
                    if a == "--ext-store-endpoint" {
                        out.ext_store_endpoint = Some(url);
                    } else {
                        out.ext_store_site = Some(url);
                    }
                }
            } else if a == "--load-extension" {
                if let Some(dir) = it.next_if(|d| !d.is_empty() && !d.starts_with('-')) {
                    out.load_extension = Some(PathBuf::from(dir));
                }
            } else if let Some(dir) = a.strip_prefix("--load-extension=") {
                if !dir.is_empty() {
                    out.load_extension = Some(PathBuf::from(dir));
                }
            } else if a == "--user-data-dir" {
                // A following flag is not a folder: it is left to be read as the flag it is.
                if let Some(dir) = it.next_if(|d| !d.is_empty() && !d.starts_with('-')) {
                    out.user_data_dir = Some(absolute_dir(dir));
                }
            } else if let Some(dir) = a.strip_prefix("--user-data-dir=") {
                if !dir.is_empty() {
                    out.user_data_dir = Some(absolute_dir(dir));
                }
            } else if a.starts_with('-') {
                out.unknown.push(a);
            } else if out.url.is_none() && !a.trim().is_empty() {
                out.url = Some(a);
            }
        }
        out
    }
}

/// A link and its flag as one argument.
const OPEN_URL: &str = "--open-url=";

/// `args` with all that follows `--open-url` in the one argument `--open-url=<address>`: however many words a link has,
/// a hand-off that splits a long list never cuts it.
pub fn whole_link(args: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut out = Vec::new();
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        let first = match a.strip_prefix(OPEN_URL) {
            Some(link) => Some(link.to_string()),
            None if a == "--open-url" => None,
            None => {
                out.push(a);
                continue;
            }
        };
        let words: Vec<String> = first.into_iter().chain(it).collect();
        out.push(format!("{OPEN_URL}{}", words.join(" ")));
        break;
    }
    out
}

impl Args {
    /// The import to run: its file, and whether it is a dry run. Only with an explicit `--user-data-dir`.
    pub fn import(&self) -> Option<(&std::path::Path, bool)> {
        match (&self.import_file, &self.user_data_dir) {
            (Some(file), Some(_)) => Some((file, self.import_dry_run)),
            _ => None,
        }
    }

    /// `--import-file` was given with no `--user-data-dir`: the launch is refused (and the file is left alone).
    pub fn import_refused(&self) -> bool {
        self.import_file.is_some() && self.user_data_dir.is_none()
    }

    /// The extension the probe flags ask for, and whether to open its popup: only in the e2e mode on a
    /// profile of its own. Otherwise the flags are ignored (the caller logs that).
    pub fn probe_extension(&self) -> Option<(&std::path::Path, bool)> {
        if self.probe_allowed() {
            self.load_extension
                .as_deref()
                .map(|folder| (folder, self.ext_popup))
        } else {
            None
        }
    }

    /// The new tab is the web page: always in a normal run, under `--e2e` only with `--e2e-web-ntp`.
    pub fn web_ntp(&self) -> bool {
        !self.e2e || self.e2e_web_ntp
    }

    /// Localhost pages have their tools: always in a normal run, under `--e2e` only with `--e2e-local-tools`.
    pub fn local_tools(&self) -> bool {
        !self.e2e || self.e2e_local_tools
    }

    /// The probe flags were given without `--e2e` or without `--user-data-dir`, so they are ignored.
    pub fn probe_flags_ignored(&self) -> bool {
        !self.probe_allowed() && (self.load_extension.is_some() || self.ext_popup)
    }

    /// The filter lists and resources to fetch: `None` for the defaults (a normal run). Under `--e2e` it is always
    /// `Some`: the lists given with `--filter-list` (with `--user-data-dir` only), or none at all.
    pub fn adblock_sources(&self) -> Option<(Vec<String>, Option<String>)> {
        if !self.e2e {
            return None;
        }
        if self.probe_allowed() {
            Some((self.filter_lists.clone(), self.filter_resources.clone()))
        } else {
            Some((Vec::new(), None))
        }
    }

    /// The ad-block test flags were given outside the e2e mode on a profile of its own, so they are ignored.
    pub fn filter_flags_ignored(&self) -> bool {
        !self.probe_allowed()
            && (!self.filter_lists.is_empty()
                || self.filter_resources.is_some()
                || self.no_request_filter)
    }

    /// The engine gets no request filter nor page script: `--no-request-filter`, in the e2e mode on a profile of
    /// its own only.
    pub fn request_filter_off(&self) -> bool {
        self.probe_allowed() && self.no_request_filter
    }

    /// Where store installs are fetched from, and whether plain HTTP is refused. A normal run: the Chrome Web
    /// Store's update endpoint, HTTPS only (on with Max's yes, 2026-12-05). Under `--e2e`: only the test's server
    /// that `--ext-store-endpoint` names (on a profile of its own), else None (install by store id is off), so a
    /// test never reaches the store.
    pub fn store_endpoint(&self) -> Option<(String, bool)> {
        if !self.e2e {
            return Some((fb_ext::store::UPDATE_ENDPOINT.to_string(), true));
        }
        match (&self.ext_store_endpoint, self.probe_allowed()) {
            (Some(url), true) => Some((url.clone(), false)),
            _ => None,
        }
    }

    /// The e2e's fake store pages (`--ext-store-site`, under `--e2e` on a profile of its own): None in a normal run,
    /// where only the Chrome Web Store's own pages count.
    pub fn store_site(&self) -> Option<String> {
        self.ext_store_site
            .clone()
            .filter(|_| self.probe_allowed())
            .map(|s| s.trim_end_matches('/').to_string())
    }

    /// A store flag was given outside the e2e mode on a profile of its own, so it is ignored.
    pub fn store_flag_ignored(&self) -> bool {
        !self.probe_allowed()
            && (self.ext_store_endpoint.is_some() || self.ext_store_site.is_some())
    }

    /// The RAM and sleep test flags, when they count (`--e2e` on a profile of its own): the times before level 1
    /// and level 2, the switches left out, and the stock baseline. None: a normal run.
    pub fn ram_flags(&self) -> Option<RamFlags> {
        self.probe_allowed().then(|| RamFlags {
            sleep_after_ms: self.sleep_after_ms,
            discard_after_ms: self.discard_after_ms,
            switches_off: if self.ram_baseline {
                fb_web::switches::all_names()
            } else {
                self.switches_off.clone()
            },
            baseline: self.ram_baseline,
        })
    }

    /// The RAM and sleep flags were given outside the e2e mode on a profile of its own, so they are ignored.
    pub fn ram_flags_ignored(&self) -> bool {
        !self.probe_allowed()
            && (self.sleep_after_ms.is_some()
                || self.discard_after_ms.is_some()
                || !self.switches_off.is_empty()
                || self.ram_baseline)
    }

    /// `--e2e-focus` asks for the window to take the keys for real: only in the e2e mode on a profile of its own
    /// (the start also checks that the window is on a hidden desktop).
    pub fn focus_mode(&self) -> bool {
        self.probe_allowed() && self.e2e_focus
    }

    fn probe_allowed(&self) -> bool {
        self.e2e && self.user_data_dir.is_some()
    }
}

/// The RAM and sleep test flags of an e2e run ([`Args::ram_flags`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RamFlags {
    pub sleep_after_ms: Option<u64>,
    pub discard_after_ms: Option<u64>,
    pub switches_off: Vec<String>,
    pub baseline: bool,
}

/// The address to open for text given on the command line: an address, a file of this PC (a whole path or a `file:`
/// address; never after `--open-url`, which is for web links), or a search for anything else.
/// Text that may not open (a `javascript:` address, a file on a server) is no address at all, so the start is a plain
/// restore and a hand-off only brings the window forward.
pub fn given_url(given: &str) -> Option<String> {
    fb_web::url::typed_address(given).ok()
}

/// `--user-data-dir` as a whole path, from the folder the app started in (audit 2026-12-07, finding 34: the same
/// relative folder typed in two folders shared one instance lock, helper pipe and AUMID). Left as typed when it
/// cannot be made whole.
fn absolute_dir(dir: impl AsRef<std::path::Path>) -> PathBuf {
    let dir = dir.as_ref();
    std::path::absolute(dir).unwrap_or_else(|_| PathBuf::from(dir))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(a: &[&str]) -> Args {
        Args::parse(a.iter().map(|s| s.to_string()))
    }

    #[test]
    fn a_link_is_never_a_standby_flag() {
        assert!(parse(&["--standby"]).standby && parse(&["--end-standby"]).end_standby);
        let link = parse(&["--open-url", "https://a.example/", "--end-standby"]);
        assert!(!link.end_standby && !link.standby);
    }

    #[test]
    fn the_setup_flag_is_read() {
        assert!(parse(&["--setup"]).setup);
        assert!(!parse(&[]).setup);
    }

    #[test]
    fn filter_lists_are_used_only_by_an_e2e_run_on_its_own_profile() {
        let a = parse(&[
            "--e2e",
            "--user-data-dir",
            r"C:\t\p",
            "--filter-list",
            "http://127.0.0.1:5/a.txt",
            "--filter-list",
            "http://127.0.0.1:5/b.txt",
            "--filter-resources",
            "http://127.0.0.1:5/r.json",
            "http://127.0.0.1:5/page",
        ]);
        assert_eq!(
            a.adblock_sources(),
            Some((
                vec![
                    "http://127.0.0.1:5/a.txt".to_string(),
                    "http://127.0.0.1:5/b.txt".to_string()
                ],
                Some("http://127.0.0.1:5/r.json".to_string())
            ))
        );
        assert_eq!(a.url.as_deref(), Some("http://127.0.0.1:5/page"));
        // An e2e run without lists fetches nothing; a normal run uses the defaults and ignores the flags.
        assert_eq!(
            parse(&["--e2e"]).adblock_sources(),
            Some((Vec::new(), None))
        );
        let normal = parse(&["--filter-list", "http://x/a.txt"]);
        assert_eq!(normal.adblock_sources(), None);
        assert!(normal.filter_flags_ignored());
        let no_profile = parse(&["--e2e", "--filter-list", "http://x/a.txt"]);
        assert_eq!(no_profile.adblock_sources(), Some((Vec::new(), None)));
    }

    #[test]
    fn the_perf_baseline_flag_works_only_in_an_e2e_run_on_its_own_profile() {
        let flag = ["--e2e", "--user-data-dir", r"C:\t\p", "--no-request-filter"];
        assert!(parse(&flag).request_filter_off());
        assert!(!parse(&flag[..3]).request_filter_off());
        let normal = parse(&["--no-request-filter"]);
        assert!(!normal.request_filter_off() && normal.filter_flags_ignored());
        assert!(!parse(&["--e2e", "--no-request-filter"]).request_filter_off());
    }

    #[test]
    fn the_ram_flags_work_only_in_an_e2e_run_on_its_own_profile() {
        let a = parse(&[
            "--e2e",
            "--user-data-dir",
            r"C:\t\p",
            "--sleep-after-ms",
            "1500",
            "--discard-after-ms",
            "4000",
            "--engine-switch-off",
            "process-per-site",
            "--engine-switch-off",
            "no-sandbox",
            "http://127.0.0.1:5/a",
        ]);
        let f = a.ram_flags().unwrap();
        assert_eq!(f.sleep_after_ms, Some(1500));
        assert_eq!(f.discard_after_ms, Some(4000));
        // Only names from the engine's own list: anything else is not taken (and is read as the address).
        assert_eq!(f.switches_off, ["process-per-site"]);
        assert!(!f.baseline);
        let base = parse(&["--e2e", "--user-data-dir", r"C:\t\p", "--ram-baseline"]);
        let f = base.ram_flags().unwrap();
        assert!(f.baseline);
        assert_eq!(f.switches_off, fb_web::switches::all_names());
        let normal = parse(&["--sleep-after-ms", "5", "--ram-baseline"]);
        assert_eq!(normal.ram_flags(), None);
        assert!(normal.ram_flags_ignored());
        assert_eq!(parse(&["--e2e", "--ram-baseline"]).ram_flags(), None);
        assert!(!parse(&["http://a/"]).ram_flags_ignored());
        // A number that is not one is dropped.
        assert_eq!(parse(&["--sleep-after-ms", "soon"]).sleep_after_ms, None);
    }

    #[test]
    fn the_profile_flag_takes_the_next_word_or_the_equals_form() {
        assert_eq!(
            parse(&["--user-data-dir", r"C:\t\p"]).user_data_dir,
            Some(PathBuf::from(r"C:\t\p"))
        );
        assert_eq!(
            parse(&[r"--user-data-dir=C:\t\q"]).user_data_dir,
            Some(PathBuf::from(r"C:\t\q"))
        );
        assert_eq!(parse(&["--user-data-dir"]).user_data_dir, None);
        assert_eq!(parse(&["--user-data-dir="]).user_data_dir, None);
    }

    /// Audit 2026-12-07, finding 34: a relative profile folder is made whole from the current folder, so the same
    /// words typed in two folders name two profiles (two instance locks).
    #[test]
    fn a_relative_profile_folder_is_made_whole() {
        let here = std::env::current_dir().unwrap();
        for a in [
            parse(&["--user-data-dir", "p"]),
            parse(&["--user-data-dir=p"]),
        ] {
            let dir = a.user_data_dir.unwrap();
            assert!(dir.is_absolute(), "{dir:?}");
            assert_eq!(dir, here.join("p"));
        }
    }

    #[test]
    fn the_profile_flag_never_takes_a_following_flag() {
        let a = parse(&["--user-data-dir", "--e2e"]);
        assert_eq!(a.user_data_dir, None);
        assert!(a.e2e);
        let b = parse(&["--user-data-dir", "", "--e2e"]);
        assert_eq!(b.user_data_dir, None);
        assert!(b.e2e);
    }

    #[test]
    fn the_extension_flags_take_a_folder_and_never_a_following_flag() {
        let a = parse(&["--load-extension", r"C:\x\ext", "--ext-popup", "http://a/"]);
        assert_eq!(a.load_extension, Some(PathBuf::from(r"C:\x\ext")));
        assert!(a.ext_popup);
        assert_eq!(a.url.as_deref(), Some("http://a/"));
        assert_eq!(
            parse(&[r"--load-extension=D:\e"]).load_extension,
            Some(PathBuf::from(r"D:\e"))
        );
        let b = parse(&["--load-extension", "--e2e"]);
        assert_eq!(b.load_extension, None);
        assert!(b.e2e && !b.ext_popup);
        assert_eq!(parse(&["--load-extension="]).load_extension, None);
    }

    #[test]
    fn the_extension_flags_count_only_in_the_e2e_mode() {
        let normal = parse(&["--load-extension", r"C:\x\ext", "--ext-popup"]);
        assert_eq!(normal.probe_extension(), None);
        assert!(normal.probe_flags_ignored());
        assert!(parse(&["--ext-popup"]).probe_flags_ignored());
        // The e2e mode on the default profile: ignored too.
        let default_profile = parse(&["--e2e", "--load-extension", r"C:\x\ext"]);
        assert_eq!(default_profile.probe_extension(), None);
        assert!(default_profile.probe_flags_ignored());
        let e2e = parse(&[
            "--e2e",
            "--user-data-dir",
            r"C:\t\p",
            "--load-extension",
            r"C:\x\ext",
            "--ext-popup",
        ]);
        assert_eq!(
            e2e.probe_extension(),
            Some((std::path::Path::new(r"C:\x\ext"), true))
        );
        assert!(!e2e.probe_flags_ignored());
        assert!(!parse(&["http://a/"]).probe_flags_ignored());
        assert_eq!(parse(&["--e2e"]).probe_extension(), None);
    }

    #[test]
    fn the_store_is_on_in_a_normal_run_and_only_the_tests_server_in_the_e2e() {
        // A normal run: the Chrome Web Store, HTTPS only; the test flags are ignored.
        let normal = parse(&["--ext-store-endpoint", "http://127.0.0.1:5/crx"]);
        assert_eq!(
            normal.store_endpoint(),
            Some((fb_ext::store::UPDATE_ENDPOINT.to_string(), true))
        );
        assert!(normal.store_flag_ignored());
        assert_eq!(normal.store_site(), None);
        assert!(!parse(&["http://a/"]).store_flag_ignored());
        // The e2e: off unless its own server is named (never the real store).
        assert_eq!(parse(&["--e2e"]).store_endpoint(), None);
        assert_eq!(
            parse(&["--e2e", "--ext-store-endpoint", "http://127.0.0.1:5/crx"]).store_endpoint(),
            None
        );
        let e2e = parse(&[
            "--e2e",
            "--user-data-dir",
            r"C:\t\p",
            "--ext-store-endpoint",
            "http://127.0.0.1:5/crx",
            "--ext-store-site",
            "http://127.0.0.1:5/store/",
        ]);
        assert_eq!(
            e2e.store_endpoint(),
            Some(("http://127.0.0.1:5/crx".to_string(), false))
        );
        assert_eq!(
            e2e.store_site().as_deref(),
            Some("http://127.0.0.1:5/store")
        );
        assert!(!e2e.store_flag_ignored());
        let site_only = parse(&["--ext-store-site", "http://127.0.0.1:5/store"]);
        assert!(site_only.store_flag_ignored());
        assert_eq!(site_only.store_site(), None);
    }

    #[test]
    fn e2e_and_the_first_word_are_read_and_unknown_flags_kept_aside() {
        let a = parse(&["--e2e", "--odd", "http://127.0.0.1:9/x", "second"]);
        assert!(a.e2e);
        assert_eq!(a.url.as_deref(), Some("http://127.0.0.1:9/x"));
        assert_eq!(a.unknown, vec!["--odd".to_string()]);
        assert_eq!(parse(&[]), Args::default());
    }

    #[test]
    fn the_given_url_is_an_address_a_search_or_none() {
        assert_eq!(
            given_url("example.com").as_deref(),
            Some("https://example.com/")
        );
        assert_eq!(
            given_url("http://127.0.0.1:8080/a").as_deref(),
            Some("http://127.0.0.1:8080/a")
        );
        assert!(
            given_url("two words")
                .unwrap()
                .contains("search?q=two+words")
        );
        assert_eq!(given_url("javascript:alert(1)"), None);
        assert_eq!(given_url("file://server/x"), None);
        for file in ["file:///C:/a%20b.html", r"C:\a b.html"] {
            let a = parse(&[file]);
            assert_eq!(
                a.url.as_deref().and_then(given_url).as_deref(),
                Some("file:///C:/a%20b.html")
            );
        }
    }

    #[test]
    fn nothing_after_open_url_is_a_flag() {
        let a = parse(&[
            "--open-url",
            "https://a.example/",
            "--e2e",
            "--user-data-dir",
            r"C:\t\p",
            "--import-file=x",
            "--load-extension",
            "x",
        ]);
        let only_url = Args {
            url: a.url.clone(),
            ..Args::default()
        };
        assert_eq!(a, only_url);
        assert!(
            a.url
                .is_some_and(|u| u.starts_with("https://a.example/%20--e2e"))
        );
        // The flag is not an address of its own either.
        assert_eq!(parse(&["--open-url"]), Args::default());
        assert_eq!(parse(&["--open-url", "--e2e"]), Args::default());
    }

    #[test]
    fn flags_before_open_url_are_read() {
        let a = parse(&[
            "--e2e",
            "--user-data-dir",
            r"C:\t\p",
            "--open-url",
            "http://a.example/",
        ]);
        assert!(a.e2e && a.user_data_dir.is_some());
        assert_eq!(a.url.as_deref(), Some("http://a.example/"));
        // The link wins over a word before it.
        let a = parse(&["word", "--open-url", "http://a.example/"]);
        assert_eq!(a.url.as_deref(), Some("http://a.example/"));
    }

    #[test]
    fn open_url_keeps_an_address_with_a_space_an_address() {
        let a = parse(&["--open-url", "https://a.example/a", "b?c=d", "e"]);
        assert_eq!(
            a.url.as_deref().and_then(given_url).as_deref(),
            Some("https://a.example/a%20b?c=d%20e")
        );
        let a = parse(&["--open-url", "https://a.example/a b"]);
        assert_eq!(a.url.as_deref(), Some("https://a.example/a%20b"));
    }

    /// The parts a second launch sends, each read alone as the running browser does.
    #[test]
    fn a_link_of_many_words_is_handed_over_whole() {
        let words: Vec<String> = (0..600).map(|n| format!("--w{n}")).collect();
        let mut args = vec!["app.exe".to_string(), "--open-url".into()];
        args.push("https://a.example/".into());
        args.extend(words.iter().cloned());
        let direct = Args::parse(args.iter().skip(1).cloned()).url;
        assert!(direct.as_ref().is_some_and(|u| u.ends_with("%20--w599")));
        let sent = fb_win::single_instance::split_handoff(&fb_win::single_instance::Handoff {
            cwd: String::new(),
            args: whole_link(args.clone()),
        });
        let [one] = sent.as_slice() else {
            panic!("{} parts", sent.len());
        };
        assert_eq!(Args::parse(one.args.iter().skip(1).cloned()).url, direct);
        // Joined twice is joined once, and other arguments stay as they are.
        assert_eq!(whole_link(one.args.clone()), one.args);
        let plain = vec!["--e2e".to_string(), "a b".into()];
        assert_eq!(whole_link(plain.clone()), plain);
    }

    #[test]
    fn open_url_refuses_other_schemes() {
        for bad in [
            "file:///C:/x",
            "javascript:alert(1)",
            "ms-settings:x",
            "two words",
            "a.example",
            "",
        ] {
            assert_eq!(parse(&["--open-url", bad]).url, None, "{bad}");
        }
    }

    #[test]
    fn the_import_runs_only_with_an_explicit_profile_folder() {
        let a = parse(&[
            "--import-file",
            r"C:\t\i.json",
            "--user-data-dir",
            r"C:\t\p",
        ]);
        let (file, dry) = a.import().unwrap();
        assert_eq!(file, std::path::Path::new(r"C:\t\i.json"));
        assert!(!dry && !a.import_refused());
        let a = parse(&[
            r"--import-file=C:\t\i.json",
            "--import-dry-run",
            r"--user-data-dir=C:\t\p",
        ]);
        assert!(a.import().is_some_and(|(_, dry)| dry));
        // No profile folder: refused, never the default profile.
        let a = parse(&["--import-file", r"C:\t\i.json"]);
        assert!(a.import().is_none() && a.import_refused());
        assert!(parse(&["--import-file", r"C:\t\i.json", "--e2e"]).import_refused());
        // No file: nothing to run, and nothing refused; a dry-run flag alone does nothing.
        let a = parse(&["--user-data-dir", r"C:\t\p", "--import-dry-run"]);
        assert!(a.import().is_none() && !a.import_refused());
        // A flag after the name is not the file.
        let a = parse(&["--import-file", "--e2e", "--user-data-dir", r"C:\t\p"]);
        assert!(a.import().is_none() && a.e2e);
    }
}
