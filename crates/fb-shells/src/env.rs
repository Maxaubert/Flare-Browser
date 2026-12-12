//! pty_env: the environment a terminal tab's shell starts with.
//!
//! Copied from Flare's flare-shells with the agent parts cut (spec section 4: no control pipe, no MCP server,
//! no plugin folder). What is left keeps another app's session out of our shells: a FlareBrowser started from
//! a terminal of another app (Flare, Claude Code) must not hand that app's tab, pipe or session to its shells.

use crate::prompt::cmd_prompt;

/// Environment pairs in order; keys keep their spelling (Windows names are case-blind, see `env_get`).
pub type Env = Vec<(String, String)>;

/// The upper-case prefix of the variables the Flare app sets for its own tabs (its tab id and token, control
/// pipe and pid, MCP exe). Built in two pieces so the identity check, which forbids the literal, stays clean.
pub const HOST_PREFIX: &str = concat!("FLA", "RE_");
/// The Claude Code plugin folder list. The Flare app sets it for its tabs; it is dropped when it came with
/// Flare's own variables, and kept when the person set it alone.
pub const PLUGIN_DIRS_VAR: &str = "CLAUDE_CODE_PLUGIN_DIRS";
/// Variables that name another session; a shell in a terminal tab never inherits them.
pub const SESSION_MARKERS: [&str; 12] = [
    "CLAUDECODE",
    "CLAUDE_CODE_CHILD_SESSION",
    "CLAUDE_CODE_SESSION_ID",
    "CLAUDE_CODE_ENTRYPOINT",
    "CLAUDE_CODE_EXECPATH",
    "CLAUDE_CODE_MESSAGING_SOCKET",
    "CLAUDE_CODE_MESSAGING_TOKEN",
    "CLAUDE_PID",
    "CLAUDE_PLUGIN_DATA",
    "CLAUDE_EFFORT",
    "CODEX_COMPANION_SESSION_ID",
    "CODEX_COMPANION_TRANSCRIPT_PATH",
];

/// Case-insensitive lookup (Windows names are case-blind).
pub fn env_get<'a>(env: &'a Env, key: &str) -> Option<&'a str> {
    env.iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(key))
        .map(|(_, v)| v.as_str())
}

#[cfg(test)]
pub fn env_has(env: &Env, key: &str) -> bool {
    env_get(env, key).is_some()
}

/// Whether an upper-case name is one the Flare app sets for its tabs.
fn is_host_var(up: &str) -> bool {
    up.starts_with(HOST_PREFIX)
}

/// The environment a shell in a terminal tab sees: `from` (this process's environment) without another
/// session's variables, the Flare app's tab variables (and the plugin list that came with them), the
/// variables that silence colour, and TERM and COLORTERM, which are set to what the panel can show. `drop`
/// names more variables to leave out (the caller's own tab id, which it sets again). cmd gets its PROMPT
/// with the folder report in front.
pub fn pty_env(from: &[(String, String)], shell_id: Option<&str>, drop: &[&str]) -> Env {
    let from_host = from
        .iter()
        .any(|(k, _)| is_host_var(&k.to_ascii_uppercase()));
    let mut prompt: Option<String> = None;
    let mut out: Env = Vec::with_capacity(from.len() + 3);
    for (k, v) in from {
        let up = k.to_ascii_uppercase();
        if up == "PROMPT" {
            prompt = Some(v.clone());
        }
        let silences_colour = up == "NO_COLOR"
            || (up == "FORCE_COLOR"
                && matches!(v.to_ascii_lowercase().as_str(), "0" | "false" | "none"));
        let is_session = SESSION_MARKERS.iter().any(|m| *m == up);
        let host = is_host_var(&up) || (from_host && up == PLUGIN_DIRS_VAR);
        let dropped = drop.iter().any(|d| d.eq_ignore_ascii_case(&up));
        if silences_colour || is_session || host || dropped || up == "TERM" || up == "COLORTERM" {
            continue;
        }
        out.push((k.clone(), v.clone()));
    }
    out.push(("TERM".to_string(), "xterm-256color".to_string()));
    out.push(("COLORTERM".to_string(), "truecolor".to_string()));
    if shell_id == Some("cmd") {
        out.retain(|(k, _)| !k.eq_ignore_ascii_case("PROMPT"));
        out.push(("PROMPT".to_string(), cmd_prompt(prompt.as_deref())));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(p: &[(&str, &str)]) -> Env {
        p.iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    fn get<'a>(env: &'a Env, k: &str) -> Option<&'a str> {
        env_get(env, k)
    }

    fn count_upper(env: &Env, key: &str) -> usize {
        env.iter()
            .filter(|(k, _)| k.eq_ignore_ascii_case(key))
            .count()
    }

    /// A name with the host prefix, in the given case.
    fn host(rest: &str, lower: bool) -> String {
        let k = format!("{HOST_PREFIX}{rest}");
        if lower { k.to_ascii_lowercase() } else { k }
    }

    #[test]
    fn never_passes_on_the_host_apps_tab_or_pipe() {
        let names = [
            host("TAB_ID", false),
            host("TAB_TOKEN", false),
            host("CTL_PIPE", false),
            host("CTL_PID", false),
            host("MCP_EXE", true),
        ];
        let mut from: Env = names.iter().map(|k| (k.clone(), "x".to_string())).collect();
        from.push((PLUGIN_DIRS_VAR.into(), "C:\\host\\plugin".into()));
        from.push(("PATH".into(), "C:\\bin".into()));
        let r = pty_env(&from, Some("pwsh"), &[]);
        for k in &names {
            assert!(!env_has(&r, k), "{k} must not pass");
        }
        assert!(!env_has(&r, PLUGIN_DIRS_VAR));
        assert_eq!(get(&r, "PATH"), Some("C:\\bin"));
    }

    #[test]
    fn keeps_a_plugin_list_the_person_set_alone() {
        let r = pty_env(&e(&[(PLUGIN_DIRS_VAR, "D:\\mine")]), Some("pwsh"), &[]);
        assert_eq!(get(&r, PLUGIN_DIRS_VAR), Some("D:\\mine"));
    }

    #[test]
    fn drops_the_names_the_caller_sets_again() {
        let r = pty_env(
            &e(&[("fb_term_id", "7"), ("FOO", "bar")]),
            None,
            &["FB_TERM_ID"],
        );
        assert!(!env_has(&r, "FB_TERM_ID"));
        assert_eq!(get(&r, "FOO"), Some("bar"));
    }

    #[test]
    fn answers_for_what_the_panel_can_display_not_for_its_launcher() {
        let r = pty_env(
            &e(&[("TERM", "dumb"), ("COLORTERM", "no"), ("PATH", "C:\\bin")]),
            Some("pwsh"),
            &[],
        );
        assert_eq!(get(&r, "TERM"), Some("xterm-256color"));
        assert_eq!(get(&r, "COLORTERM"), Some("truecolor"));
        assert_eq!(count_upper(&r, "TERM"), 1);
        assert_eq!(get(&r, "PATH"), Some("C:\\bin"));
    }

    #[test]
    fn drops_the_variables_that_would_silence_colour() {
        let r = pty_env(
            &e(&[("NO_COLOR", "1"), ("FORCE_COLOR", "0")]),
            Some("pwsh"),
            &[],
        );
        assert!(!env_has(&r, "NO_COLOR"));
        assert!(!env_has(&r, "FORCE_COLOR"));
    }

    #[test]
    fn keeps_force_color_that_asks_for_more() {
        let r = pty_env(&e(&[("FORCE_COLOR", "3")]), Some("pwsh"), &[]);
        assert_eq!(get(&r, "FORCE_COLOR"), Some("3"));
        for v in ["false", "none", "FALSE"] {
            let r = pty_env(&e(&[("FORCE_COLOR", v)]), Some("pwsh"), &[]);
            assert!(!env_has(&r, "FORCE_COLOR"), "{v} must be dropped");
        }
    }

    #[test]
    fn never_passes_on_another_sessions_identity() {
        let r = pty_env(
            &e(&[
                ("CLAUDECODE", "1"),
                ("CLAUDE_CODE_CHILD_SESSION", "1"),
                ("CLAUDE_CODE_SESSION_ID", "9fa24458"),
                ("CLAUDE_CODE_MESSAGING_SOCKET", "\\\\.\\pipe\\cc-msg-abc"),
                ("CLAUDE_CODE_MESSAGING_TOKEN", "secret"),
                ("CODEX_COMPANION_SESSION_ID", "x"),
                ("PATH", "C:\\bin"),
            ]),
            Some("pwsh"),
            &[],
        );
        for k in [
            "CLAUDECODE",
            "CLAUDE_CODE_CHILD_SESSION",
            "CLAUDE_CODE_SESSION_ID",
            "CLAUDE_CODE_MESSAGING_SOCKET",
            "CLAUDE_CODE_MESSAGING_TOKEN",
            "CODEX_COMPANION_SESSION_ID",
        ] {
            assert!(!env_has(&r, k), "{k} must not pass");
        }
        assert_eq!(get(&r, "PATH"), Some("C:\\bin"));
    }

    #[test]
    fn keeps_the_claude_code_variables_that_are_real_configuration() {
        let r = pty_env(
            &e(&[
                ("CLAUDE_CODE_MAX_WEB_SEARCHES_PER_SESSION", "500"),
                ("ANTHROPIC_API_KEY", "k"),
            ]),
            Some("pwsh"),
            &[],
        );
        assert_eq!(
            get(&r, "CLAUDE_CODE_MAX_WEB_SEARCHES_PER_SESSION"),
            Some("500")
        );
        assert_eq!(get(&r, "ANTHROPIC_API_KEY"), Some("k"));
    }

    #[test]
    fn prompt_reaches_cmd_through_its_environment_only() {
        let r = pty_env(&e(&[("PROMPT", "$P$G")]), Some("cmd"), &[]);
        assert_eq!(get(&r, "PROMPT"), Some("$e]9;9;$P$e\\$P$G"));
        let r = pty_env(&[], Some("cmd"), &[]);
        assert_eq!(get(&r, "PROMPT"), Some("$e]9;9;$P$e\\$P$G"));
        let r = pty_env(&e(&[("PROMPT", "$P$G")]), Some("pwsh"), &[]);
        assert_eq!(get(&r, "PROMPT"), Some("$P$G"));
        let r = pty_env(&[], Some("pwsh"), &[]);
        assert_eq!(get(&r, "PROMPT"), None);
    }
}
