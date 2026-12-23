//! What `claude` is started with in the terminal, for the launcher (`src/bin/fb-claude.rs`) and the shell script beside
//! it (`helper::shim_sh`). Only the standard library: the launcher is a small program of its own.

use std::ffi::OsString;
use std::path::Path;

/// `claude` subcommands and flags that manage Claude Code itself: the shim passes them through untouched.
pub const PASS_THROUGH: [&str; 16] = [
    "mcp",
    "config",
    "update",
    "doctor",
    "install",
    "plugin",
    "plugins",
    "setup-token",
    "migrate-installer",
    "auth",
    "agents",
    "-v",
    "--version",
    "-h",
    "--help",
    "upgrade",
];

/// The arguments for the real `claude`: the helper's flags (its files are in `dir`) before the person's `given`, or
/// only those for a management subcommand.
#[allow(dead_code)] // The launcher's.
pub fn full(dir: &Path, given: Vec<OsString>) -> Vec<OsString> {
    let plain = given.first().is_some_and(|a| {
        PASS_THROUGH
            .iter()
            .any(|w| a.to_string_lossy().eq_ignore_ascii_case(w))
    });
    if plain {
        return given;
    }
    let mut all: Vec<OsString> = Vec::with_capacity(given.len() + 6);
    for (flag, file) in [
        ("--mcp-config", "mcp.json"),
        ("--settings", "settings.json"),
        ("--append-system-prompt-file", "system-prompt.md"),
    ] {
        all.push(flag.into());
        all.push(dir.join(file).into());
    }
    all.extend(given);
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_flags_come_first_and_management_commands_go_untouched() {
        let dir = Path::new(r"C:\Users\Åse 100%\helper");
        let os = |v: &[&str]| v.iter().map(OsString::from).collect::<Vec<_>>();
        let all = full(dir, os(&["-p", "a \"b\" & c %PATH%"]));
        assert_eq!(all.len(), 8);
        assert_eq!(all[0], "--mcp-config");
        assert_eq!(all[1], r"C:\Users\Åse 100%\helper\mcp.json");
        assert_eq!(all[7], "a \"b\" & c %PATH%");
        assert_eq!(full(dir, os(&["MCP", "list"])), os(&["MCP", "list"]));
        assert_eq!(full(dir, Vec::new()).len(), 6);
    }
}
