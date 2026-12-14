//! import-browser: reads a Zen or Chrome profile from copies and writes the `--import-file` JSON for Flare Browser.
//! A tool run by hand for the owner of the profiles, not part of the app or its installer. See README.md.
//!
//! ```text
//! import-browser <zen|chrome> --list [--root DIR]
//! import-browser <zen|chrome> --profile NAME --counts [--root DIR]
//! import-browser <zen|chrome> --profile NAME --out FILE [--root DIR]
//! ```
//! Counts and site names are printed; a cookie value, name, address or title never is.

mod chrome;
mod copyset;
mod model;
mod win;
mod zen;

use std::path::{Path, PathBuf};

const USAGE: &str = "usage: import-browser <zen|chrome> (--list | --profile NAME (--counts | --out FILE)) [--root DIR]";

#[derive(Debug, PartialEq)]
enum Mode {
    List,
    Counts(String),
    Out(String, PathBuf),
}

#[derive(Debug, PartialEq)]
struct Args {
    chrome: bool,
    root: Option<PathBuf>,
    mode: Mode,
}

fn parse(argv: &[String]) -> Result<Args, String> {
    let mut it = argv.iter();
    let chrome = match it.next().map(String::as_str) {
        Some("zen") => false,
        Some("chrome") => true,
        _ => return Err(USAGE.into()),
    };
    let (mut list, mut counts, mut profile, mut out, mut root) = (false, false, None, None, None);
    while let Some(a) = it.next() {
        let mut val = |what: &str| it.next().cloned().ok_or(format!("{what} needs a value"));
        match a.as_str() {
            "--list" => list = true,
            "--counts" => counts = true,
            "--profile" => profile = Some(val("--profile")?),
            "--out" => out = Some(PathBuf::from(val("--out")?)),
            "--root" => root = Some(PathBuf::from(val("--root")?)),
            _ => return Err(format!("unknown argument {a}\n{USAGE}")),
        }
    }
    let mode = match (list, counts, profile, out) {
        (true, false, None, None) => Mode::List,
        (false, true, Some(p), None) => Mode::Counts(p),
        (false, false, Some(p), Some(o)) => Mode::Out(p, o),
        (false, true, _, Some(_)) => return Err("--counts writes nothing: leave out --out".into()),
        _ => return Err(USAGE.into()),
    };
    Ok(Args { chrome, root, mode })
}

/// A profile name is a folder name under the root; a full path is also accepted. No ".." and no separators in a name.
fn profile_dir(root: &Path, p: &str) -> Result<PathBuf, String> {
    let direct = Path::new(p);
    let dir = if direct.is_absolute() {
        direct.to_path_buf()
    } else if p.contains(['/', '\\']) || p.contains("..") || p.is_empty() {
        return Err("a profile is a folder name under the root, or a full path".into());
    } else {
        root.join(p)
    };
    if dir.is_dir() {
        Ok(dir)
    } else {
        Err("that profile folder does not exist (try --list)".into())
    }
}

fn ago(secs: i64) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    if secs <= 0 {
        return "unknown".into();
    }
    let d = (now - secs).max(0) / 86_400;
    if d == 0 {
        "today".into()
    } else {
        format!("{d} days ago")
    }
}

fn run(argv: &[String]) -> Result<(), String> {
    let a = parse(argv)?;
    let root = a.root.unwrap_or_else(|| {
        if a.chrome {
            chrome::default_root()
        } else {
            zen::default_root()
        }
    });
    match a.mode {
        Mode::List => {
            let rows: Vec<(String, Option<usize>, i64)> = if a.chrome {
                chrome::list(&root)
                    .into_iter()
                    .map(|l| (l.name, l.cookies, l.changed))
                    .collect()
            } else {
                zen::list(&root)
                    .into_iter()
                    .map(|l| (l.name, l.cookies, l.changed))
                    .collect()
            };
            if rows.is_empty() {
                println!("no profiles found under {}", root.display());
            }
            for (name, cookies, changed) in rows {
                let n = cookies.map_or("cookies not readable".to_string(), |n| {
                    format!("{n} cookies")
                });
                println!("{name}: {n}, changed {}", ago(changed));
            }
            Ok(())
        }
        Mode::Counts(p) => {
            let (ex, st) = read(a.chrome, &root, &profile_dir(&root, &p)?)?;
            print!("{}", model::counts_text(&ex, &st));
            Ok(())
        }
        Mode::Out(p, out) => {
            let (ex, st) = read(a.chrome, &root, &profile_dir(&root, &p)?)?;
            write_out(&out, &ex)?;
            print!("{}", model::counts_text(&ex, &st));
            println!(
                "written: {} (holds cookie values: the app deletes it after the import)",
                out.display()
            );
            Ok(())
        }
    }
}

fn read(
    chrome: bool,
    root: &Path,
    profile: &Path,
) -> Result<(model::Export, model::Stats), String> {
    if chrome {
        chrome::read(root, profile)
    } else {
        zen::read(profile)
    }
}

/// Creates the file new (never over an existing one). It lives in the caller's scratch folder, which only this user
/// can read; the app deletes it after the import.
fn write_out(path: &Path, ex: &model::Export) -> Result<(), String> {
    use std::io::Write;
    // Built before the file exists, so a failure here leaves nothing behind.
    let json = serde_json::to_vec(ex).map_err(|e| e.to_string())?;
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|e| {
            format!(
                "could not create the output file ({}); it must not exist yet",
                e.kind()
            )
        })?;
    // The file holds cookie values: a write that fails part way must not leave the part on the disk.
    let done = f.write_all(&json).and_then(|()| f.sync_all());
    drop(f);
    if let Err(e) = done {
        let _ = std::fs::remove_file(path);
        return Err(e.to_string());
    }
    Ok(())
}

fn main() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    if let Err(e) = run(&argv) {
        eprintln!("{e}");
        std::process::exit(2);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(s: &str) -> Vec<String> {
        s.split_whitespace().map(String::from).collect()
    }

    #[test]
    fn arguments() {
        assert_eq!(parse(&a("zen --list")).unwrap().mode, Mode::List);
        assert_eq!(
            parse(&a("chrome --profile Default --counts")).unwrap().mode,
            Mode::Counts("Default".into())
        );
        assert!(parse(&a("zen --profile x --out f.json")).is_ok());
        assert!(
            parse(&a("zen --profile x --counts --out f.json")).is_err(),
            "counts writes nothing"
        );
        assert!(parse(&a("zen --profile x")).is_err());
        assert!(parse(&a("edge --list")).is_err());
        assert!(parse(&a("zen --out f.json")).is_err());
    }

    #[test]
    fn profile_names_stay_under_the_root() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir(d.path().join("p1")).unwrap();
        assert!(profile_dir(d.path(), "p1").is_ok());
        assert!(profile_dir(d.path(), "..").is_err());
        assert!(profile_dir(d.path(), "p1/../x").is_err());
        assert!(profile_dir(d.path(), "nope").is_err());
    }

    #[test]
    fn the_file_is_created_new_and_matches_the_app_schema() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("o.json");
        let ex = model::Export {
            version: 1,
            source: "zen",
            cookies: vec![model::Cookie {
                host: ".a.com".into(),
                name: "n".into(),
                value: "v".into(),
                path: "/".into(),
                expires: None,
                secure: true,
                http_only: false,
                same_site: "lax",
            }],
            history: vec![],
            bookmarks: vec![],
        };
        write_out(&f, &ex).unwrap();
        assert!(write_out(&f, &ex).is_err(), "never over an existing file");
        let j: serde_json::Value = serde_json::from_slice(&std::fs::read(&f).unwrap()).unwrap();
        assert_eq!(j["version"], 1);
        assert_eq!(j["source"], "zen");
        assert!(j["cookies"][0]["expires"].is_null());
        assert_eq!(j["cookies"][0]["same_site"], "lax");
        assert_eq!(j["cookies"][0]["http_only"], false);
    }
}
