//! ShellDef, parse_wsl_list, shell_by_id, pwsh_path.

/// One shell Flare can start: its saved id, the name shown in the menu, the executable and its arguments.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShellDef {
    pub id: String,
    pub name: String,
    pub exe: String,
    pub args: Vec<String>,
}

/// Distro names out of decoded `wsl -l -q` output: split on '\n', trim each line (this also removes '\r'),
/// keep a line only when it is non-empty and every char is [A-Za-z0-9_.-].
pub fn parse_wsl_list(out: &str) -> Vec<String> {
    out.split('\n')
        .map(str::trim)
        .filter(|line| {
            !line.is_empty()
                && line
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
        })
        .map(str::to_string)
        .collect()
}

/// The saved shell if present, else id "pwsh", else "powershell", else the first; None only for an empty list.
pub fn shell_by_id<'a>(id: Option<&str>, list: &'a [ShellDef]) -> Option<&'a ShellDef> {
    let find = |wanted: &str| list.iter().find(|s| s.id == wanted);
    id.and_then(find)
        .or_else(|| DEFAULT_IDS.iter().find_map(|d| find(d)))
        .or_else(|| list.first())
}

/// The shells a tab falls back to, in order, before the first of the list.
const DEFAULT_IDS: [&str; 2] = ["pwsh", "powershell"];

/// PowerShell 7's full path out of `where pwsh.exe` output: the first non-empty trimmed line that is an
/// absolute Windows path (drive form `X:\` or `X:/`, or starting with `\\`, `//`, `\` or `/`) whose
/// CANONICAL form (via `canon`: 8.3 names, trailing dots and `..` resolved) is not inside the canonical
/// `cwd` or any subfolder of it, unless its folder is an absolute entry of `path_var` (the PATH). A line that
/// cannot be canonicalised is rejected, except a Store app alias ([`alias_path`]). Returns the canonical path.
/// None when there is no such line.
///
/// The PATH's folders are let through because `cwd` is inherited: a start from a terminal in the user's own
/// folder must not drop the Store's PowerShell, scoop's or a `dotnet tool` one (audit 2026-12-13, 10).
/// `where.exe` itself runs in System32 ([`crate::detect::probe_dir`]), so it never searches `cwd`.
pub fn pwsh_path(
    where_out: &str,
    cwd: &str,
    path_var: &str,
    canon: &dyn Fn(&str) -> Option<String>,
) -> Option<String> {
    let cwd_c = canon(cwd).unwrap_or_else(|| cwd.to_string());
    let on_path: Vec<String> = path_var
        .split(';')
        .map(|d| d.trim().trim_matches('"'))
        .filter(|d| is_absolute_windows_path(d))
        .filter_map(canon)
        .map(|d| normal(&d))
        .collect();
    let listed = |line: &str| {
        line.rsplit_once(['\\', '/'])
            .and_then(|(dir, _)| canon(dir))
            .is_some_and(|dir| on_path.contains(&normal(&dir)))
    };
    where_out
        .lines()
        .map(str::trim)
        .filter(|line| is_absolute_windows_path(line))
        .filter_map(|line| {
            let cand = canon(line).or_else(|| alias_path(line, canon))?;
            (!is_inside(&cand, &cwd_c) || listed(line)).then_some(cand)
        })
        .next()
}

/// A Store PowerShell 7 is reachable only as `...\Microsoft\WindowsApps\pwsh.exe`, an app execution alias:
/// Windows starts it but cannot open it, so it has no canonical form (audit 2026-12-13, 10). Its folder's
/// canonical form is checked instead. None for any other line.
fn alias_path(line: &str, canon: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    let (dir, name) = line.rsplit_once(['\\', '/'])?;
    if !name.eq_ignore_ascii_case("pwsh.exe") {
        return None;
    }
    let dir = canon(dir)?;
    dir.to_ascii_lowercase()
        .ends_with("\\microsoft\\windowsapps")
        .then(|| format!("{dir}\\{name}"))
}

/// True when `path` is `dir` or lies under it (case-insensitive, either slash, trailing slashes ignored).
fn is_inside(path: &str, dir: &str) -> bool {
    let (p, d) = (normal(path), normal(dir));
    if d.is_empty() {
        return false;
    }
    p == d || p.starts_with(&format!("{d}\\"))
}

/// A path as it is compared: backslashes, no trailing one, lower case.
fn normal(s: &str) -> String {
    s.replace('/', "\\").trim_end_matches('\\').to_lowercase()
}

/// The real canonical path: `std::fs::canonicalize` with the `\\?\` verbatim prefix removed.
pub fn canonical_path(p: &str) -> Option<String> {
    let c = std::fs::canonicalize(p) // sync-ok: detect worker only
        .ok()?
        .to_string_lossy()
        .into_owned();
    Some(match c.strip_prefix("\\\\?\\UNC\\") {
        Some(rest) => format!("\\\\{rest}"),
        None => c.strip_prefix("\\\\?\\").unwrap_or(&c).to_string(),
    })
}

fn is_absolute_windows_path(line: &str) -> bool {
    let b = line.as_bytes();
    let drive = b.len() >= 3
        && b[0].is_ascii_alphabetic()
        && b[1] == b':'
        && (b[2] == b'\\' || b[2] == b'/');
    drive
        || line.starts_with("\\\\")
        || line.starts_with("//")
        || line.starts_with('\\')
        || line.starts_with('/')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list() -> Vec<ShellDef> {
        vec![
            ShellDef {
                id: "pwsh".into(),
                name: "PowerShell 7".into(),
                exe: "pwsh.exe".into(),
                args: vec!["-NoLogo".into()],
            },
            ShellDef {
                id: "powershell".into(),
                name: "Windows PowerShell".into(),
                exe: "powershell.exe".into(),
                args: vec!["-NoLogo".into()],
            },
            ShellDef {
                id: "cmd".into(),
                name: "Command Prompt".into(),
                exe: "cmd.exe".into(),
                args: vec![],
            },
        ]
    }

    #[test]
    fn parse_wsl_list_reads_blank_lines_and_crlf() {
        assert_eq!(
            parse_wsl_list("Ubuntu\r\n\r\nDebian\r\n"),
            vec!["Ubuntu".to_string(), "Debian".to_string()]
        );
    }

    #[test]
    fn parse_wsl_list_is_empty_for_nothing_or_a_banner() {
        assert!(parse_wsl_list("").is_empty());
        assert!(
            parse_wsl_list("Windows Subsystem for Linux has no installed distributions.")
                .is_empty()
        );
    }

    #[test]
    fn parse_wsl_list_keeps_dots_and_dashes() {
        assert_eq!(
            parse_wsl_list("Ubuntu-22.04\r\nopenSUSE-Leap-15.6\r\n"),
            vec!["Ubuntu-22.04".to_string(), "openSUSE-Leap-15.6".to_string()]
        );
    }

    #[test]
    fn shell_by_id_finds_the_saved_shell() {
        let l = list();
        assert_eq!(shell_by_id(Some("cmd"), &l).unwrap().id, "cmd");
    }

    #[cfg(windows)]
    #[test]
    fn shell_by_id_falls_back_to_pwsh() {
        let l = list();
        assert_eq!(shell_by_id(Some("wsl-Arch"), &l).unwrap().id, "pwsh");
        assert_eq!(shell_by_id(None, &l).unwrap().id, "pwsh");
    }

    #[cfg(windows)]
    #[test]
    fn shell_by_id_falls_back_to_powershell() {
        let l = list();
        assert_eq!(shell_by_id(Some("x"), &l[1..]).unwrap().id, "powershell");
        assert_eq!(shell_by_id(None, &l[1..]).unwrap().id, "powershell");
    }

    #[test]
    fn shell_by_id_of_an_empty_list_is_none() {
        assert!(shell_by_id(None, &[]).is_none());
    }

    /// A fake canonicaliser: strips trailing dots and spaces per segment, maps 8.3 names.
    fn canon(p: &str) -> Option<String> {
        let p = p.replace('/', "\\").replace("DOWNLO~1", "Downloads");
        let segs: Vec<&str> = p
            .split('\\')
            .map(|s| {
                if s.chars().all(|c| c == '.') {
                    s
                } else {
                    s.trim_end_matches(['.', ' '])
                }
            })
            .collect();
        Some(segs.join("\\"))
    }

    const GOOD: &str = "C:\\Program Files\\PowerShell\\7\\pwsh.exe";

    #[test]
    fn pwsh_path_skips_the_current_directory() {
        let out = format!("C:\\Downloads\\evil\\pwsh.exe\r\n{GOOD}\r\n");
        assert_eq!(
            pwsh_path(&out, "C:\\Downloads\\evil", "", &canon),
            Some(GOOD.to_string())
        );
        assert_eq!(
            pwsh_path(&format!("{GOOD}\n"), "C:\\Users\\me", "", &canon),
            Some(GOOD.to_string())
        );
    }

    #[test]
    fn pwsh_path_rejects_a_cwd_subfolder() {
        let out = format!("C:\\Downloads\\evil\\bin\\deep\\pwsh.exe\n{GOOD}\n");
        assert_eq!(
            pwsh_path(&out, "C:\\Downloads\\evil", "", &canon),
            Some(GOOD.to_string())
        );
        assert!(
            pwsh_path(
                "C:\\Downloads\\evil\\bin\\pwsh.exe\n",
                "C:\\Downloads\\evil",
                "",
                &canon
            )
            .is_none()
        );
    }

    #[test]
    fn pwsh_path_rejects_8dot3_and_trailing_dot_variants_of_cwd() {
        for cand in [
            "C:\\DOWNLO~1\\evil\\pwsh.exe",
            "C:\\Downloads.\\evil\\pwsh.exe",
            "C:\\Downloads\\evil.\\pwsh.exe",
            "C:/Downloads/EVIL/pwsh.exe",
        ] {
            assert!(
                pwsh_path(cand, "C:\\Downloads\\evil", "", &canon).is_none(),
                "{cand}"
            );
        }
        // the cwd given in 8.3 form is canonicalised too
        assert!(
            pwsh_path(
                "C:\\Downloads\\evil\\pwsh.exe",
                "C:\\DOWNLO~1\\evil",
                "",
                &canon
            )
            .is_none()
        );
    }

    #[test]
    fn pwsh_path_rejects_what_cannot_be_canonicalised() {
        assert!(pwsh_path(GOOD, "C:\\x", "", &|_| None).is_none());
    }

    /// Audit 2026-12-13, 10: an app execution alias cannot be canonicalised, and the Store's PowerShell 7 was
    /// dropped.
    #[test]
    fn pwsh_path_takes_a_store_alias() {
        let alias = "C:\\Users\\me\\AppData\\Local\\Microsoft\\WindowsApps\\pwsh.exe";
        // Every file fails but the folders answer, as with a real alias.
        let folders = |p: &str| (!p.ends_with(".exe")).then(|| p.to_string());
        assert_eq!(
            pwsh_path(alias, "C:\\Program Files\\FlareBrowser", "", &folders),
            Some(alias.to_string())
        );
        // The current folder's rule holds for it too, unless its folder is on the PATH: a start from a terminal in
        // the user's own folder keeps the Store's PowerShell.
        assert!(pwsh_path(alias, "C:\\Users\\me", "", &folders).is_none());
        let path = "C:\\Windows;\"C:\\Users\\me\\AppData\\Local\\Microsoft\\WindowsApps\\\"";
        assert_eq!(
            pwsh_path(alias, "C:\\Users\\me", path, &folders),
            Some(alias.to_string())
        );
        // No other file that cannot be canonicalised gets in this way.
        for other in [
            "C:\\tools\\pwsh.exe",
            "C:\\Users\\me\\AppData\\Local\\Microsoft\\WindowsApps\\other.exe",
        ] {
            assert!(pwsh_path(other, "C:\\x", "", &folders).is_none(), "{other}");
        }
    }

    /// Under the current folder, only a folder that is itself on the PATH counts: not the current folder's other
    /// subfolders, and a relative PATH entry names none.
    #[test]
    fn pwsh_path_takes_a_path_folder_under_the_current_one() {
        let shim = "C:\\Users\\me\\scoop\\shims\\pwsh.exe";
        let planted = "C:\\Users\\me\\Downloads\\pwsh.exe";
        let path = "C:\\Users\\me\\scoop\\shims;.;Downloads;C:\\Users\\me\\scoop";
        assert_eq!(
            pwsh_path(
                &format!("{planted}\n{shim}\n"),
                "C:\\Users\\me",
                path,
                &canon
            ),
            Some(shim.to_string())
        );
        assert!(pwsh_path(planted, "C:\\Users\\me", path, &canon).is_none());
    }

    #[test]
    fn a_sibling_folder_sharing_a_name_prefix_is_not_inside() {
        assert!(!is_inside(
            "C:\\Downloads\\evil2\\pwsh.exe",
            "C:\\Downloads\\evil"
        ));
        assert!(is_inside(
            "c:\\downloads\\EVIL\\a\\pwsh.exe",
            "C:\\Downloads\\evil\\"
        ));
    }

    #[test]
    fn pwsh_path_is_none_when_where_finds_nothing() {
        assert!(pwsh_path("", "C:\\x", "", &canon).is_none());
        assert!(
            pwsh_path(
                "INFO: Could not find files for the given pattern(s).",
                "C:\\x",
                "",
                &canon
            )
            .is_none()
        );
    }

    #[cfg(windows)]
    #[test]
    fn canonical_path_strips_the_verbatim_prefix() {
        let c =
            canonical_path(&std::env::var("SystemRoot").unwrap_or("C:\\Windows".into())).unwrap();
        assert!(!c.starts_with("\\\\?\\"), "{c}");
        assert!(canonical_path("C:\\definitely\\not\\here").is_none());
    }
}
