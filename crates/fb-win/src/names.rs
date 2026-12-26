//! Every name that the outside world sees, in one file (spec section 5). Nothing else spells these
//! out, so a rename is one edit, and the identity check (`tools/check-identity.sh`) and the tests
//! below read this file. No name may equal Flare's, so a test launch can never touch a running Flare.

/// The product and window title.
pub const PRODUCT_TITLE: &str = "Flare Browser";
/// The app executable.
pub const EXE_NAME: &str = "FlareBrowser.exe";
/// The profile folder under `%APPDATA%` (roaming data).
pub const PROFILE_FOLDER: &str = "FlareBrowser";
/// The folder under `%LOCALAPPDATA%` (local data).
pub const LOCAL_FOLDER: &str = "FlareBrowser";
/// The WebView2 user data folder, inside the profile folder.
pub const WEBVIEW_FOLDER: &str = "WebView2";
/// The log folder, inside the profile folder.
pub const LOG_FOLDER: &str = "logs";
/// The Application User Model ID that the app sets on its windows.
pub const AUMID: &str = "com.flarebrowser.app";
/// The prefix of the single-instance mutex (`Local\<prefix>.<sid>.<session>.<hash>`).
pub const MUTEX_PREFIX: &str = "FlareBrowser.Single";
/// The prefix of the single-instance hand-off pipe (`\\.\pipe\<prefix>.<...>`).
pub const PIPE_PREFIX: &str = "FlareBrowser.Handoff";
/// The prefix of every environment variable the app reads or sets.
pub const ENV_PREFIX: &str = "FB_";
/// Env var: carries a terminal tab id into a shell (PR 8).
pub const ENV_TERM_ID: &str = "FB_TERM_ID";
/// The prefix of the browsing helper's pipe (`\\.\pipe\<prefix>.<sid>.<session>.<hash>`, PR 18).
pub const HELPER_PIPE_PREFIX: &str = "FlareBrowser.Helper";
/// Env vars the terminal's shells get (PR 18): the helper pipe's name, the PID of the browser serving it, this
/// run's token (never on disk), and the real `claude` the helper's shim runs.
pub const ENV_HELPER_PIPE: &str = "FB_HELPER_PIPE";
pub const ENV_HELPER_PID: &str = "FB_HELPER_PID";
pub const ENV_HELPER_TOKEN: &str = "FB_HELPER_TOKEN";
pub const ENV_HELPER_CLAUDE: &str = "FB_HELPER_CLAUDE";
/// The helper's files, inside the profile folder: Claude Code's MCP config, settings (the prompt hook and the
/// read-only tools' permissions) and system prompt note, and `bin\` with the `claude` shim.
pub const HELPER_FOLDER: &str = "helper";
/// The MCP server's name in Claude Code (its tools are `mcp__flare-browser__<tool>`).
pub const HELPER_MCP_NAME: &str = "flare-browser";
/// The prefix of every window class the app registers.
pub const WINDOW_CLASS_PREFIX: &str = "FlareBrowser.";
/// The registry prefix that a test sandbox writes under `HKCU` (never the real `Software\Classes`).
pub const E2E_REG_PREFIX: &str = r"Software\FlareBrowserE2E\";
/// The open tabs, the closed-tab list and the sidebar, inside the profile folder (spec section 6).
pub const SESSION_FILE: &str = "session.json";
/// A copy of `session.json` kept when the person picks Start fresh after a crash (never deleted by the app).
pub const SESSION_CRASHED_FILE: &str = "session.crashed.json";
/// Written at start and removed at a clean quit: when it is still there at the next start, the last run ended badly.
pub const RUNNING_FILE: &str = "running.marker";
/// The window's size, position and maximised flag, inside the profile folder.
pub const WINDOW_FILE: &str = "window.json";
/// History, bookmarks and downloads (SQLite), inside the profile folder (spec section 6). SQLite keeps its
/// write-ahead log beside it (`browser.db-wal`, `browser.db-shm`) while the file is open.
pub const DB_FILE: &str = "browser.db";
/// The e2e hook's folder, inside the profile folder (only under `--e2e`).
pub const E2E_FOLDER: &str = "e2e";
/// The state file the app writes in the e2e hook's folder.
pub const E2E_STATE_FILE: &str = "state.json";
/// The file the e2e runner creates in the hook's folder to ask the app to quit.
pub const E2E_QUIT_FILE: &str = "quit";
/// The file the e2e runner writes in the hook's folder to have the app run one script in a view; the app
/// takes it (removes it) and writes the answer into the state.
pub const E2E_SCRIPT_FILE: &str = "script.json";
/// The file the e2e runner writes in the hook's folder to have the app do one thing the person would (a key, a
/// click, a typed address); the app takes it and writes its id into the state once done.
pub const E2E_CMD_FILE: &str = "cmd.json";
/// Where downloads go under `--e2e`, inside the profile folder: a test never writes to the person's own
/// Downloads folder.
pub const E2E_DOWNLOADS_FOLDER: &str = "downloads";
/// The ad blocker's folder, inside the profile folder (spec section 6): the filter lists as fetched, the compiled
/// engine and the switches.
pub const ADBLOCK_FOLDER: &str = "adblock";
/// The installed extensions' folder, inside the profile folder (spec section 6): `extensions.json` and one
/// `<id>\<version>\` folder per extension, which the engine loads (PR 9).
pub const EXTENSIONS_FOLDER: &str = "extensions";
/// The few settings, inside the profile folder (spec section 6): the terminal dock's place and sizes (PR 8).
pub const SETTINGS_FILE: &str = "settings.json";
/// What Windows calls our web links (`HKCU\Software\Classes\<this>`), written by the setup program only.
pub const PROG_ID: &str = "FlareBrowserURL";
/// Our entry in Windows' list of browsers (`Software\Clients\StartMenuInternet\<this>`), by the setup program only.
pub const CLIENT_KEY: &str = "FlareBrowser";
/// Held while the app runs, on any profile: the setup program looks for it, and asks to close the app first.
pub const RUNNING_MUTEX: &str = r"Local\FlareBrowser.Running";
/// The copies of the records, inside the profile folder (docs/installer.md).
pub const BACKUPS_FOLDER: &str = "backups";
/// The public repository.
pub const REPO_URL: &str = "https://github.com/Maxaubert/Flare-Browser";

/// The taskbar identity of a run. The default profile keeps [`AUMID`]. A run with its own
/// `--user-data-dir` gets `com.flarebrowser.app.p<16 hex>`: the FNV-1a 64 hash of the profile path,
/// lowercased, with `/` read as `\` and trailing separators dropped. Stable across runs; letters,
/// digits and dots only (an AUMID may hold 128).
pub fn aumid_for_profile(user_data_dir: Option<&std::path::Path>) -> String {
    let Some(dir) = user_data_dir else {
        return AUMID.to_string();
    };
    // A `\\?\` prefix is dropped and a relative path is read against the cwd, so the spellings of
    // one folder give one identity (no canonicalize: the folder may not exist yet).
    let lossy = dir.to_string_lossy();
    let raw = lossy.strip_prefix(r"\\?\").unwrap_or(&lossy).to_string();
    let abs = if std::path::Path::new(&raw).is_absolute() || raw.starts_with(['/', '\\']) {
        raw
    } else {
        match std::env::current_dir() {
            Ok(c) => format!("{}\\{raw}", c.to_string_lossy().trim_start_matches(r"\\?\")),
            Err(_) => raw,
        }
    };
    let text = abs.to_lowercase().replace('/', "\\");
    let text = text.trim_end_matches('\\');
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in text.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{AUMID}.p{h:016x}")
}

/// Every name above, for the tests and the identity check.
pub const ALL: [&str; 37] = [
    PRODUCT_TITLE,
    EXE_NAME,
    PROFILE_FOLDER,
    LOCAL_FOLDER,
    WEBVIEW_FOLDER,
    LOG_FOLDER,
    AUMID,
    MUTEX_PREFIX,
    PIPE_PREFIX,
    ENV_PREFIX,
    ENV_TERM_ID,
    WINDOW_CLASS_PREFIX,
    E2E_REG_PREFIX,
    E2E_FOLDER,
    E2E_STATE_FILE,
    E2E_QUIT_FILE,
    E2E_SCRIPT_FILE,
    E2E_CMD_FILE,
    E2E_DOWNLOADS_FOLDER,
    ADBLOCK_FOLDER,
    EXTENSIONS_FOLDER,
    REPO_URL,
    HELPER_PIPE_PREFIX,
    ENV_HELPER_PIPE,
    ENV_HELPER_PID,
    ENV_HELPER_TOKEN,
    ENV_HELPER_CLAUDE,
    HELPER_FOLDER,
    HELPER_MCP_NAME,
    PROG_ID,
    CLIENT_KEY,
    RUNNING_MUTEX,
    BACKUPS_FOLDER,
    // The ones the outside world only sees through a path or a prefix.
    "FlareBrowser.Single",
    "FlareBrowser.Handoff",
    "FlareBrowserE2E",
    "FlareBrowser.Helper",
];

#[cfg(test)]
mod tests {
    use super::*;

    /// Flare's own names, spelled in parts so the identity check never finds them in this file.
    fn flare_names() -> Vec<String> {
        [
            ["Fla", "re"].concat(),
            ["Fla", "re.exe"].concat(),
            ["com.fla", "re.terminal"].concat(),
            ["Fla", "re.Single"].concat(),
            ["Fla", "re.Handoff"].concat(),
            ["Software\\Fla", "reE2E\\"].concat(),
            ["https://github.com/Maxaubert/Fla", "re"].concat(),
            ["FLA", "RE_TAB_ID"].concat(),
            ["fla", "re-status"].concat(),
            ["fla", "re-agent"].concat(),
        ]
        .to_vec()
    }

    #[test]
    fn no_name_equals_a_flare_name() {
        let flare = flare_names();
        for name in ALL {
            for f in &flare {
                assert!(
                    !name.eq_ignore_ascii_case(f),
                    "{name} is a Flare name ({f})"
                );
            }
        }
    }

    #[test]
    fn no_prefix_or_folder_could_match_a_flare_one() {
        // A Flare mutex, pipe or env var starts with these; none of ours may.
        let flare_prefixes = [
            ["Fla", "re."].concat(),
            ["FLA", "RE_"].concat(),
            ["com.fla", "re.terminal"].concat(),
        ];
        for name in [
            AUMID,
            MUTEX_PREFIX,
            PIPE_PREFIX,
            ENV_PREFIX,
            ENV_TERM_ID,
            HELPER_PIPE_PREFIX,
            ENV_HELPER_PIPE,
            ENV_HELPER_PID,
            ENV_HELPER_TOKEN,
            ENV_HELPER_CLAUDE,
        ] {
            for p in &flare_prefixes {
                assert!(!name.starts_with(p.as_str()), "{name} starts with {p}");
            }
        }
        // The data folders are never Flare's `%APPDATA%\<name>` or `%LOCALAPPDATA%\<name>`.
        assert_ne!(PROFILE_FOLDER, ["Fla", "re"].concat());
        assert_ne!(LOCAL_FOLDER, ["Fla", "re"].concat());
    }

    #[test]
    fn the_names_are_the_spec_values() {
        assert_eq!(PRODUCT_TITLE, "Flare Browser");
        assert_eq!(EXE_NAME, "FlareBrowser.exe");
        assert_eq!(AUMID, "com.flarebrowser.app");
        assert_eq!(E2E_REG_PREFIX, "Software\\FlareBrowserE2E\\");
        assert!(ENV_TERM_ID.starts_with(ENV_PREFIX));
    }

    #[test]
    fn aumid_is_the_plain_one_for_the_default_profile_and_per_profile_otherwise() {
        use std::path::Path;
        assert_eq!(aumid_for_profile(None), AUMID);
        let a = aumid_for_profile(Some(Path::new(
            "C:\\Users\\x\\AppData\\Local\\StableBrowser\\profile",
        )));
        assert!(a.starts_with("com.flarebrowser.app.p"));
        assert_eq!(a.len(), AUMID.len() + 2 + 16);
        assert!(a.chars().all(|c| c.is_ascii_alphanumeric() || c == '.'));
        // Case, slash form and a trailing separator do not change it.
        let b = aumid_for_profile(Some(Path::new(
            "c:/users/X/appdata/local/stablebrowser/profile/",
        )));
        assert_eq!(a, b);
        let c = aumid_for_profile(Some(Path::new("C:\\other")));
        assert_ne!(a, c);
        assert!(a.len() <= 128);
    }
}
