//! with_resume, RESUME_ENV.

use crate::list::ShellDef;

/// The variable that carries the resume id into the shell (never written into the command line).
pub const RESUME_ENV: &str = "FB_RESUME_ID";

/// cmd.exe's switch that keeps the current folder out of the program search.
const NO_CWD_EXE: &str = "NoDefaultCurrentDirectoryInExePath";

/// How a shell is started for a resumed tab.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Launch {
    pub exe: String,
    pub args: Vec<String>,
    pub env: Option<(String, String)>,
}

/// The launch for a resumed tab; the id travels in the environment, so two resumes share one command line.
pub fn with_resume(def: &ShellDef, resume: &str) -> Launch {
    let prior = std::env::var(NO_CWD_EXE).ok();
    with_resume_prior(def, resume, prior.as_deref())
}

/// A user's own value of the search switch can go back after the resume only if cmd reads it as plain text:
/// no character that ends or reshapes a command line.
fn plain_switch_value(v: &str) -> bool {
    !v.is_empty()
        && v.chars().all(|c| c.is_ascii_graphic() || c == ' ')
        && !v.contains(['&', '|', '<', '>', '^', '%', '"', '!', '(', ')'])
}

/// `with_resume` with the shell's own value of `NoDefaultCurrentDirectoryInExePath` (what the tab inherits)
/// given: the resume line puts it back when the agent ends, where it used to erase it.
pub fn with_resume_prior(def: &ShellDef, resume: &str, prior: Option<&str>) -> Launch {
    let restore = match prior {
        Some(v) if plain_switch_value(v) => format!("set {NO_CWD_EXE}={v}"),
        _ => format!("set {NO_CWD_EXE}="),
    };
    // A marker resumes the agent's most recent session in the folder, or starts a new blank Claude (rule 1286): no id
    // travels, and the line is a constant.
    let marker = match resume {
        "codex:last" => Some("codex resume --last"),
        "agy:last" => Some("agy -c"),
        "claude:new" => Some("claude"),
        _ => None,
    };
    let env = if marker.is_some() {
        None
    } else {
        Some((RESUME_ENV.to_string(), resume.to_string()))
    };
    let (args, env) = match def.id.as_str() {
        "pwsh" | "powershell" if !def.args.is_empty() => {
            let step = if let Some(line) = marker {
                line.to_string()
            } else {
                format!(
                    "& {{ $r = $env:{RESUME_ENV}; Remove-Item Env:{RESUME_ENV}; claude --resume $r }}"
                )
            };
            let mut args = def.args.clone();
            if let Some(last) = args.last_mut() {
                last.push_str("; ");
                last.push_str(&step);
            }
            (args, env)
        }
        "cmd" => {
            // cmd looks in the current folder (the tab's project) before PATH; a claude.cmd a
            // repo carries must never run on a restore.
            let step = if let Some(line) = marker {
                format!("set {NO_CWD_EXE}=1& {line}& {restore}")
            } else {
                format!(
                    "set {NO_CWD_EXE}=1& set {RESUME_ENV}=& claude --resume %{RESUME_ENV}%& {restore}"
                )
            };
            (vec!["/K".to_string(), step], env)
        }
        // The macOS shells: the command line stays the plain login shell, and Flare's shell integration
        // runs the resume once the user's startup files have set PATH (`macos/scripts`). The id (or the
        // marker) rides in the environment, so a Mac tab comes back resumed as a Windows one does.
        "zsh" | "bash" | "fish" => (
            def.args.clone(),
            Some((RESUME_ENV.to_string(), resume.to_string())),
        ),
        _ => (def.args.clone(), None),
    };
    Launch {
        exe: def.exe.clone(),
        args,
        env,
    }
}

/// A Claude session id as Flare accepts one for a typed line: a lower-case UUID, nothing else (36 bytes, hex and four
/// dashes in their places). The typed start line is built from it, so nothing else may reach the shell.
fn is_typed_session_id(id: &str) -> bool {
    let b = id.as_bytes();
    b.len() == 36
        && b.iter().enumerate().all(|(i, &c)| match i {
            8 | 13 | 18 | 23 => c == b'-',
            _ => c.is_ascii_digit() || (b'a'..=b'f').contains(&c),
        })
}

/// The line the "Start Claude" rows type at a live shell's prompt (rule 1381; the Enter is the caller's): `claude
/// --resume <id>` for a known session, else `claude`. In cmd the line runs inside the restore's guard (the current
/// folder kept out of the program search, the user's own switch value put back after), so a `claude.cmd` in the
/// project never runs. `None` for a shell this line is not made for (WSL, an unknown shell): nothing is typed there.
/// An id that is not a session id is never typed: the line starts a new Claude instead.
pub fn typed_start_line(shell_id: &str, resume: Option<&str>) -> Option<String> {
    let prior = std::env::var(NO_CWD_EXE).ok();
    typed_start_line_prior(shell_id, resume, prior.as_deref())
}

/// [`typed_start_line`] with the shell's own value of `NoDefaultCurrentDirectoryInExePath` given.
pub fn typed_start_line_prior(
    shell_id: &str,
    resume: Option<&str>,
    prior: Option<&str>,
) -> Option<String> {
    let claude = match resume.filter(|r| is_typed_session_id(r)) {
        Some(id) => format!("claude --resume {id}"),
        None => "claude".to_string(),
    };
    match shell_id {
        "pwsh" | "powershell" | "zsh" | "bash" | "fish" => Some(claude),
        "cmd" => {
            let restore = match prior {
                Some(v) if plain_switch_value(v) => format!("set {NO_CWD_EXE}={v}"),
                _ => format!("set {NO_CWD_EXE}="),
            };
            Some(format!("set {NO_CWD_EXE}=1& {claude}& {restore}"))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "5a1d0c2e-1111-4222-8333-94445555a666";

    /// Rule 1381: the typed start line is `claude` or `claude --resume <id>`, cmd's inside the search guard, and a
    /// shell it is not made for gets none.
    #[test]
    fn the_typed_start_line_resumes_a_known_session_or_starts_a_new_claude() {
        for sh in ["pwsh", "powershell", "zsh", "bash", "fish"] {
            assert_eq!(
                typed_start_line_prior(sh, Some(A), None).as_deref(),
                Some(format!("claude --resume {A}").as_str()),
                "{sh}"
            );
            assert_eq!(
                typed_start_line_prior(sh, None, None).as_deref(),
                Some("claude")
            );
        }
        assert_eq!(
            typed_start_line_prior("cmd", Some(A), None).as_deref(),
            Some(format!("set {NO_CWD_EXE}=1& claude --resume {A}& set {NO_CWD_EXE}=").as_str())
        );
        assert_eq!(
            typed_start_line_prior("cmd", None, Some("1")).as_deref(),
            Some(format!("set {NO_CWD_EXE}=1& claude& set {NO_CWD_EXE}=1").as_str()),
            "the user's own value goes back"
        );
        assert_eq!(
            typed_start_line_prior("cmd", None, Some("x& calc")).as_deref(),
            Some(format!("set {NO_CWD_EXE}=1& claude& set {NO_CWD_EXE}=").as_str()),
            "a value cmd would run is not put back"
        );
        assert_eq!(typed_start_line_prior("wsl-Arch", Some(A), None), None);
        assert_eq!(typed_start_line_prior("", None, None), None);
    }

    /// Rule 1381: only a session id reaches the line; anything else starts a new Claude.
    #[test]
    fn a_bad_id_is_never_typed() {
        for bad in [
            "x; rm -rf ~",
            "5A1D0C2E-1111-4222-8333-94445555A666",
            "5a1d0c2e-1111-4222-8333-94445555a66",
            "5a1d0c2e-1111-4222-8333-94445555a666 & calc",
            "",
        ] {
            assert_eq!(
                typed_start_line_prior("pwsh", Some(bad), None).as_deref(),
                Some("claude"),
                "{bad}"
            );
        }
    }
    const B: &str = "0f0e0d0c-2222-4333-8444-955566667777";

    fn def(id: &str, exe: &str, args: &[&str]) -> ShellDef {
        ShellDef {
            id: id.to_string(),
            name: id.to_string(),
            exe: exe.to_string(),
            args: args.iter().map(|s| s.to_string()).collect(),
        }
    }

    fn pwsh() -> ShellDef {
        def(
            "pwsh",
            "pwsh.exe",
            &["-NoLogo", "-NoExit", "-Command", "boot"],
        )
    }

    fn powershell() -> ShellDef {
        def(
            "powershell",
            "powershell.exe",
            &["-NoLogo", "-NoExit", "-Command", "boot"],
        )
    }

    fn cmd() -> ShellDef {
        def("cmd", "cmd.exe", &[])
    }

    #[test]
    fn two_resumes_share_one_command_line() {
        for d in [pwsh(), powershell(), cmd()] {
            let ra = with_resume(&d, A);
            let rb = with_resume(&d, B);
            assert_eq!(ra.args, rb.args);
            assert!(!ra.args.join(" ").contains(A));
            assert_eq!(ra.env, Some(("FB_RESUME_ID".to_string(), A.to_string())));
            assert_eq!(rb.env, Some(("FB_RESUME_ID".to_string(), B.to_string())));
        }
    }

    #[test]
    fn powershell_resume_clears_the_variable() {
        let r = with_resume(&pwsh(), A);
        assert_eq!(r.exe, "pwsh.exe");
        assert_eq!(r.args[..3], ["-NoLogo", "-NoExit", "-Command"]);
        assert_eq!(
            r.args[3],
            "boot; & { $r = $env:FB_RESUME_ID; Remove-Item Env:FB_RESUME_ID; claude --resume $r }"
        );
    }

    #[test]
    fn cmd_resume_has_no_quote() {
        let r = with_resume_prior(&cmd(), A, None);
        assert_eq!(
            r.args,
            [
                "/K",
                "set NoDefaultCurrentDirectoryInExePath=1& set FB_RESUME_ID=& claude --resume %FB_RESUME_ID%& set NoDefaultCurrentDirectoryInExePath="
            ]
        );
        assert!(!r.args[1].contains('"'));
    }

    #[test]
    fn a_cmd_resume_clears_the_search_switch_once_the_agent_ends() {
        for id in [A, "codex:last", "agy:last", "claude:new"] {
            let r = with_resume_prior(&cmd(), id, None);
            assert!(
                r.args[1].ends_with("& set NoDefaultCurrentDirectoryInExePath="),
                "{}",
                r.args[1]
            );
        }
    }

    /// A user's own value of the switch is put back, not erased (new-4 residual).
    #[test]
    fn a_cmd_resume_puts_the_users_own_switch_value_back() {
        for id in [A, "codex:last", "agy:last", "claude:new"] {
            let r = with_resume_prior(&cmd(), id, Some("1"));
            assert!(
                r.args[1].ends_with("& set NoDefaultCurrentDirectoryInExePath=1"),
                "{}",
                r.args[1]
            );
            assert!(
                r.args[1].starts_with("set NoDefaultCurrentDirectoryInExePath=1& "),
                "{}",
                r.args[1]
            );
            // A value cmd would read as more than text is cleared, never spliced into the line.
            for bad in ["a&calc", "x|y", "%PATH%", "q\"z", ""] {
                let r = with_resume_prior(&cmd(), id, Some(bad));
                assert!(
                    r.args[1].ends_with("& set NoDefaultCurrentDirectoryInExePath="),
                    "{bad}: {}",
                    r.args[1]
                );
                assert!(!r.args[1].contains(bad) || bad.is_empty());
            }
        }
    }

    #[test]
    fn a_cmd_resume_never_searches_the_current_folder() {
        for id in [A, "codex:last", "agy:last", "claude:new"] {
            let r = with_resume_prior(&cmd(), id, None);
            assert!(
                r.args[1].starts_with("set NoDefaultCurrentDirectoryInExePath=1& "),
                "{:?}",
                r.args
            );
        }
    }

    #[test]
    fn codex_resume_has_no_id() {
        assert_eq!(
            with_resume(&pwsh(), "codex:last"),
            Launch {
                exe: "pwsh.exe".to_string(),
                args: [
                    "-NoLogo",
                    "-NoExit",
                    "-Command",
                    "boot; codex resume --last"
                ]
                .iter()
                .map(|s| s.to_string())
                .collect(),
                env: None,
            }
        );
        let r = with_resume_prior(&cmd(), "codex:last", None);
        assert_eq!(
            r.args,
            [
                "/K",
                "set NoDefaultCurrentDirectoryInExePath=1& codex resume --last& set NoDefaultCurrentDirectoryInExePath="
            ]
        );
        assert_eq!(r.env, None);
    }

    #[test]
    fn agy_resumes_its_last_conversation_with_no_id() {
        let r = with_resume(&pwsh(), "agy:last");
        assert_eq!(r.args[3], "boot; agy -c");
        assert_eq!(r.env, None);
        let r = with_resume_prior(&cmd(), "agy:last", None);
        assert_eq!(
            r.args,
            [
                "/K",
                "set NoDefaultCurrentDirectoryInExePath=1& agy -c& set NoDefaultCurrentDirectoryInExePath="
            ]
        );
        assert_eq!(r.env, None);
    }

    /// Rule 1286: a Claude tab whose session was never used starts a new blank Claude: plain `claude`, no
    /// `--resume` or `--continue`, and nothing in the environment on Windows.
    #[test]
    fn the_new_claude_marker_starts_plain_claude_on_every_windows_shell() {
        for d in [pwsh(), powershell()] {
            let r = with_resume(&d, "claude:new");
            assert_eq!(r.args[3], "boot; claude", "{}", d.id);
            assert_eq!(r.env, None, "{}", d.id);
        }
        let r = with_resume_prior(&cmd(), "claude:new", None);
        assert_eq!(
            r.args,
            [
                "/K",
                "set NoDefaultCurrentDirectoryInExePath=1& claude& set NoDefaultCurrentDirectoryInExePath="
            ]
        );
        assert_eq!(r.env, None);
    }

    /// Rule 1133: a Mac tab that hosted Claude hands the id to its zsh, bash or fish, which the
    /// integration turns into `claude --resume <id>`; the command line stays the plain login shell.
    #[test]
    fn a_mac_shell_carries_the_resume_in_its_environment() {
        let zsh = def("zsh", "/bin/zsh", &["-l"]);
        let bash = def("bash", "/bin/bash", &["--rcfile", "/si/bash/flare.bash"]);
        let fish = def(
            "fish",
            "/opt/homebrew/bin/fish",
            &["-l", "--init-command", "source '/si/fish/flare.fish'"],
        );
        for d in [zsh, bash, fish] {
            for id in [A, "codex:last", "agy:last", "claude:new"] {
                let r = with_resume(&d, id);
                assert_eq!(r.exe, d.exe, "{}", d.id);
                assert_eq!(
                    r.args, d.args,
                    "{}: the command line is the plain shell",
                    d.id
                );
                assert_eq!(
                    r.env,
                    Some((RESUME_ENV.to_string(), id.to_string())),
                    "{} {id}",
                    d.id
                );
            }
            assert_eq!(with_resume(&d, A).args, with_resume(&d, B).args);
        }
    }

    #[test]
    fn other_shells_are_left_alone() {
        let wsl = def("wsl-Ubuntu", "wsl.exe", &["-d", "Ubuntu"]);
        assert_eq!(
            with_resume(&wsl, A),
            Launch {
                exe: "wsl.exe".to_string(),
                args: vec!["-d".to_string(), "Ubuntu".to_string()],
                env: None
            }
        );
    }
}
