//! parse_osc9, parse_cwd_report, cd_command.

use crate::ps_quote::ps_quote;

/// The path out of an OSC 9 payload as handed over by the scanner: the text after the first ';' of the
/// OSC, so a Windows Terminal report arrives as "9;C:\\path". Only payloads starting "9;" count. The rest is
/// trimmed (whitespace), one pair of surrounding double quotes is removed, and the result must be an absolute
/// drive path (`X:\` or `X:/`) or a UNC path (`\\` followed by a char that is not '\' or '/'); else None.
pub fn parse_osc9(data: &str) -> Option<String> {
    let rest = data.strip_prefix("9;")?;
    let mut p = rest.trim();
    if p.len() > 1 && p.starts_with('"') && p.ends_with('"') {
        p = &p[1..p.len() - 1];
    }
    if is_absolute(p) && !has_control(p) {
        Some(p.to_string())
    } else {
        None
    }
}

/// The folder out of a folder report: OSC 9;9 (the Windows Terminal convention, what the PowerShell
/// and cmd hooks send). `ident` is the OSC number, `data` the text after its ';'. None for anything
/// else (OSC 7 too).
pub fn parse_cwd_report(ident: u32, data: &str) -> Option<String> {
    match ident {
        9 => parse_osc9(data),
        _ => None,
    }
}

/// True when the text holds a C0 control, DEL or a C1 control. A real Windows folder name never does, and in
/// a typed `cd` line a CR or LF would end the command and run the rest.
pub fn has_control(p: &str) -> bool {
    p.chars()
        .any(|c| c < ' ' || ('\u{7f}'..='\u{9f}').contains(&c))
}

/// `X:\` or `X:/` (a drive path), or `\\` followed by a char that is not a slash (UNC).
fn is_absolute(p: &str) -> bool {
    let b = p.as_bytes();
    let drive = b.len() >= 3
        && b[0].is_ascii_alphabetic()
        && b[1] == b':'
        && (b[2] == b'\\' || b[2] == b'/');
    let unc = b.len() >= 3 && b[0] == b'\\' && b[1] == b'\\' && b[2] != b'\\' && b[2] != b'/';
    drive || unc
}

/// pwsh and powershell: format!("Set-Location -LiteralPath '{}'\r", ps_escape(path)) where every one of
/// ' U+2018 U+2019 U+201A U+201B is doubled. cmd: None if the path has '%', '"', '!' or '^', else
/// format!("cd /d \"{path}\"\r"). Anything else (wsl-*, None), an empty path or one holding a control
/// character (C0, DEL, C1): None (regression rule 133).
pub fn cd_command(shell_id: Option<&str>, path: &str) -> Option<String> {
    if path.is_empty() || has_control(path) {
        return None;
    }
    match shell_id {
        Some("pwsh") | Some("powershell") => {
            Some(format!("Set-Location -LiteralPath {}\r", ps_quote(path)))
        }
        Some("cmd") if !path.contains(['%', '"', '!', '^']) => Some(format!("cd /d \"{path}\"\r")),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_osc9_reads_the_report_quoted_or_not() {
        assert_eq!(
            parse_osc9("9;C:\\Users\\me\\proj"),
            Some("C:\\Users\\me\\proj".to_string())
        );
        assert_eq!(
            parse_osc9("9;\"C:\\Users\\me\\proj\""),
            Some("C:\\Users\\me\\proj".to_string())
        );
        assert_eq!(
            parse_osc9("9;\\\\srv\\share\\x"),
            Some("\\\\srv\\share\\x".to_string())
        );
    }

    #[test]
    fn parse_osc9_refuses_everything_else() {
        assert_eq!(parse_osc9("4;100;50"), None);
        assert_eq!(parse_osc9("9;"), None);
        assert_eq!(parse_osc9("9;Cert:\\LocalMachine"), None);
        assert_eq!(parse_osc9("9;/home/me"), None);
    }

    #[test]
    fn cd_command_for_the_powershells() {
        assert_eq!(
            cd_command(Some("pwsh"), "C:\\it's\\here"),
            Some("Set-Location -LiteralPath 'C:\\it''s\\here'\r".to_string())
        );
        assert_eq!(
            cd_command(Some("powershell"), "C:\\a b"),
            Some("Set-Location -LiteralPath 'C:\\a b'\r".to_string())
        );
    }

    #[test]
    fn cd_command_doubles_the_curly_quotes() {
        assert_eq!(
            cd_command(Some("pwsh"), "C:\\x\u{2019}; calc; \u{2019}y"),
            Some(
                "Set-Location -LiteralPath 'C:\\x\u{2019}\u{2019}; calc; \u{2019}\u{2019}y'\r"
                    .to_string()
            )
        );
        assert_eq!(
            cd_command(Some("pwsh"), "C:\\a\u{2018}b\u{201A}c\u{201B}d"),
            Some(
                "Set-Location -LiteralPath 'C:\\a\u{2018}\u{2018}b\u{201A}\u{201A}c\u{201B}\u{201B}d'\r"
                    .to_string()
            )
        );
    }

    #[test]
    fn cd_command_for_cmd_uses_cd_d() {
        assert_eq!(
            cd_command(Some("cmd"), "D:\\a b"),
            Some("cd /d \"D:\\a b\"\r".to_string())
        );
    }

    #[test]
    fn cd_command_for_cmd_refuses_percent_and_quote() {
        assert_eq!(cd_command(Some("cmd"), "D:\\%PATH%\\x"), None);
        assert_eq!(cd_command(Some("cmd"), "D:\\a\"b"), None);
    }

    #[test]
    fn parse_osc9_refuses_control_characters() {
        for bad in [
            "9;C:\\x\rcalc",
            "9;C:\\x\ncalc",
            "9;C:\\x\x1b[0m",
            "9;C:\\x\x7f",
            "9;C:\\x\u{85}y",
            "9;C:\\x\u{9b}y",
            "9;C:\\x\0y",
            "9;\\\\h\\s\rcalc",
        ] {
            assert_eq!(parse_osc9(bad), None, "{bad:?}");
        }
        assert_eq!(
            parse_osc9("9;C:\\Users\\Zo\u{eb} \u{65e5}\u{672c}\\a b"),
            Some("C:\\Users\\Zo\u{eb} \u{65e5}\u{672c}\\a b".to_string())
        );
    }

    #[test]
    fn cd_command_refuses_control_characters_in_every_shell() {
        for shell in ["pwsh", "powershell", "cmd"] {
            for bad in [
                "C:\\x\rcalc",
                "C:\\x\ncalc",
                "C:\\x\x1b",
                "C:\\x\x7f",
                "C:\\x\u{85}",
                "C:\\x\u{9b}",
            ] {
                assert_eq!(cd_command(Some(shell), bad), None, "{shell} {bad:?}");
            }
        }
        assert!(cd_command(Some("pwsh"), "C:\\a b\\\u{e9}").is_some());
    }

    #[test]
    fn cd_command_for_cmd_refuses_bang_and_caret() {
        assert_eq!(cd_command(Some("cmd"), "D:\\a!b"), None);
        assert_eq!(cd_command(Some("cmd"), "D:\\a^b"), None);
    }

    #[test]
    fn a_folder_report_is_osc_9_9() {
        assert_eq!(parse_cwd_report(9, "9;C:\\w").as_deref(), Some("C:\\w"));
        assert!(parse_cwd_report(9, "file:///tmp").is_none());
        assert!(parse_cwd_report(8, "9;C:\\w").is_none());
    }

    #[test]
    fn osc_7_is_no_folder_report_on_windows() {
        assert!(parse_cwd_report(7, "file:///C:/w").is_none());
        assert!(parse_cwd_report(7, "file:///tmp").is_none());
    }

    #[test]
    fn cd_command_for_other_shells_is_none() {
        assert_eq!(cd_command(Some("wsl-Ubuntu"), "C:\\x"), None);
        assert_eq!(cd_command(None, "C:\\x"), None);
        assert_eq!(cd_command(Some("pwsh"), ""), None);
    }
}
