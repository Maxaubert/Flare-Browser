//! The command line: `FlareBrowser.exe [--user-data-dir <dir>] [--e2e] [url]`.
//!
//! Hidden flags of the extension probe (PR 2, spec section 2.2): `--load-extension <folder>` adds the
//! unpacked extension in the folder before the first page loads, and `--ext-popup` then opens its popup
//! page in a small second view above the page. The extensions page replaces both in PR 9. Both work only
//! with `--e2e` and an explicit `--user-data-dir` (see [`Args::probe_extension`]): the engine keeps an added
//! extension in the profile, so a launch on the person's own profile would leave it there with no way to
//! remove it yet.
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
    /// `--load-extension <folder>`: an unpacked extension to add before the first page loads.
    pub load_extension: Option<PathBuf>,
    /// `--ext-popup`: open the loaded extension's popup in a second small view.
    pub ext_popup: bool,
    /// The address or search text the person gave, as typed.
    pub url: Option<String>,
    /// Flags that were not understood (logged, never fatal).
    pub unknown: Vec<String>,
}

impl Args {
    /// Parses the arguments after the program name.
    pub fn parse(args: impl IntoIterator<Item = String>) -> Self {
        let mut out = Args::default();
        let mut it = args.into_iter().peekable();
        while let Some(a) = it.next() {
            if a == "--e2e" {
                out.e2e = true;
            } else if a == "--ext-popup" {
                out.ext_popup = true;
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
                    out.user_data_dir = Some(PathBuf::from(dir));
                }
            } else if let Some(dir) = a.strip_prefix("--user-data-dir=") {
                if !dir.is_empty() {
                    out.user_data_dir = Some(PathBuf::from(dir));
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

impl Args {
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

    /// The probe flags were given without `--e2e` or without `--user-data-dir`, so they are ignored.
    pub fn probe_flags_ignored(&self) -> bool {
        !self.probe_allowed() && (self.load_extension.is_some() || self.ext_popup)
    }

    fn probe_allowed(&self) -> bool {
        self.e2e && self.user_data_dir.is_some()
    }
}

/// The page a new window opens when no address was given.
pub const START_PAGE: &str = "about:blank";

/// The address to open: the one given (an address, or a search for anything else), else the start page.
/// Text that may not open (a `file:` or `javascript:` address) opens the start page.
pub fn start_url(given: Option<&str>) -> String {
    given
        .and_then(|g| fb_web::url::address_or_search(g).ok())
        .unwrap_or_else(|| START_PAGE.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(a: &[&str]) -> Args {
        Args::parse(a.iter().map(|s| s.to_string()))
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
    fn e2e_and_the_first_word_are_read_and_unknown_flags_kept_aside() {
        let a = parse(&["--e2e", "--odd", "http://127.0.0.1:9/x", "second"]);
        assert!(a.e2e);
        assert_eq!(a.url.as_deref(), Some("http://127.0.0.1:9/x"));
        assert_eq!(a.unknown, vec!["--odd".to_string()]);
        assert_eq!(parse(&[]), Args::default());
    }

    #[test]
    fn the_start_url_is_the_address_a_search_or_the_start_page() {
        assert_eq!(start_url(None), START_PAGE);
        assert_eq!(start_url(Some("example.com")), "https://example.com/");
        assert_eq!(
            start_url(Some("http://127.0.0.1:8080/a")),
            "http://127.0.0.1:8080/a"
        );
        assert!(start_url(Some("two words")).contains("search?q=two+words"));
        assert_eq!(start_url(Some("javascript:alert(1)")), START_PAGE);
        assert_eq!(start_url(Some("file:///C:/x")), START_PAGE);
    }
}
