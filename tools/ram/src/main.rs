//! fb-ram: measures Flare Browser's RAM, headless (spec section 10.3).
//!
//! `fb-ram --exe <path>\FlareBrowser.exe [--out <file.md>] [--runs <n>] [--settle <seconds>] [--quick]`
//!
//! It starts the release exe with `--e2e` and a throwaway profile (parked off-screen, unfocusable), in a Job Object of
//! its own with kill-on-close, opens a fixed set of pages from its own loopback servers (one site per server, so the
//! numbers never depend on the network), waits for the memory to settle and sums the private working set (Task
//! Manager's "Memory") of every process in the job. Processes are found by job and PID, never by name. The same pages
//! are measured in a stock WebView2 (`--ram-baseline`: no engine switches, no low memory target, no sleeping), and the
//! engine switches one by one. It prints a Markdown table and writes it to `--out` when given. It runs by hand before a
//! merge that touches the engine, the tabs or the terminal, never as a CI gate (CI machines differ); CI runs `--quick`
//! only to see that it works.

mod app;
mod server;

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use app::App;

/// The tabs of the 10-tab scenarios.
const TABS: usize = 10;
/// The tabs of the restore scenario.
const RESTORED: usize = 20;
/// The level-1 time of the measured runs: long enough to measure 10 awake tabs first.
const LEVEL1_MS: u64 = 60_000;
/// Level 2 comes only from the menu's "Sleep now" in the measured runs.
const LEVEL2_MS: u64 = 3_600_000;
const PAGE_WAIT: Duration = Duration::from_secs(45);

struct Opts {
    exe: PathBuf,
    out: Option<PathBuf>,
    runs: usize,
    settle: Duration,
    quick: bool,
}

fn parse() -> Result<Opts, String> {
    let mut o = Opts {
        exe: PathBuf::new(),
        out: None,
        runs: 1,
        settle: Duration::from_secs(8),
        quick: false,
    };
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "--exe" => o.exe = it.next().map(PathBuf::from).ok_or("--exe needs a path")?,
            "--out" => o.out = it.next().map(PathBuf::from),
            "--runs" => {
                o.runs = it
                    .next()
                    .and_then(|n| n.parse().ok())
                    .filter(|n| (1..=9).contains(n))
                    .ok_or("--runs needs 1 to 9")?
            }
            "--settle" => {
                o.settle = it
                    .next()
                    .and_then(|n| n.parse().ok())
                    .map(Duration::from_secs)
                    .ok_or("--settle needs seconds")?
            }
            "--quick" => o.quick = true,
            f => return Err(format!("unknown argument {f}")),
        }
    }
    if !o.exe.is_file() {
        return Err(format!("no exe at {} (give --exe)", o.exe.display()));
    }
    if o.quick {
        o.runs = 1;
        o.settle = Duration::from_secs(3);
    }
    Ok(o)
}

/// One measure: the whole job, the app's own process, and how many processes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Sample {
    tree: u64,
    app: u64,
    procs: usize,
    /// Private bytes committed by the whole tree (in RAM or paged out): a low memory target trims the working set,
    /// not this.
    commit: u64,
}

/// The middle value (the lower middle of an even count).
fn median(mut v: Vec<u64>) -> u64 {
    v.sort_unstable();
    v.get(v.len().saturating_sub(1) / 2).copied().unwrap_or(0)
}

/// Waits `settle`, then takes five looks a second apart: the median of each.
fn measure(app: &App, settle: Duration) -> Result<Sample, String> {
    std::thread::sleep(settle);
    let (mut tree, mut own, mut commit, mut procs) = (Vec::new(), Vec::new(), Vec::new(), 0);
    for i in 0..5 {
        if i > 0 {
            std::thread::sleep(Duration::from_secs(1));
        }
        let m = app.mem()?;
        tree.push(m.private_ws());
        own.push(m.private_ws_of(app.pid()));
        commit.push(m.procs.iter().map(|p| p.private_commit).sum());
        procs = m.procs.len();
    }
    Ok(Sample {
        tree: median(tree),
        app: median(own),
        procs,
        commit: median(commit),
    })
}

/// What a run of the app goes through.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Plan {
    /// A blank start, 1 tab, 10 tabs.
    TenTabs,
    /// Then level 1 (waited for) and level 2 (the menu), unless quick.
    Sleep,
    /// 20 tabs restored from a session, one awake.
    Restore,
}

struct Config {
    key: &'static str,
    flags: Vec<&'static str>,
    /// All tabs on one site (else one site per tab).
    one_site: bool,
    plan: Plan,
}

fn configs(quick: bool) -> Vec<Config> {
    let mut v = vec![
        Config {
            key: "flare",
            flags: vec![],
            one_site: false,
            plan: Plan::Sleep,
        },
        Config {
            key: "baseline",
            flags: vec!["--ram-baseline"],
            one_site: false,
            plan: Plan::TenTabs,
        },
    ];
    if quick {
        return v;
    }
    v.extend([
        Config {
            key: "restore",
            flags: vec![],
            one_site: false,
            plan: Plan::Restore,
        },
        Config {
            key: "no-pps",
            flags: vec!["--engine-switch-off", "process-per-site"],
            one_site: false,
            plan: Plan::TenTabs,
        },
        Config {
            key: "no-hygiene",
            flags: vec![
                "--engine-switch-off",
                "no-background-networking",
                "--engine-switch-off",
                "no-component-update",
                "--engine-switch-off",
                "no-pings",
                "--engine-switch-off",
                "disable-features",
            ],
            one_site: false,
            plan: Plan::TenTabs,
        },
        Config {
            key: "flare-1site",
            flags: vec![],
            one_site: true,
            plan: Plan::TenTabs,
        },
        Config {
            key: "no-pps-1site",
            flags: vec!["--engine-switch-off", "process-per-site"],
            one_site: true,
            plan: Plan::TenTabs,
        },
        Config {
            key: "baseline-1site",
            flags: vec!["--ram-baseline"],
            one_site: true,
            plan: Plan::TenTabs,
        },
    ]);
    v
}

/// The address of page `n` (on its own site, or all on the first).
fn page_url(sites: &[String], n: usize, one_site: bool) -> String {
    let base = if one_site {
        &sites[0]
    } else {
        &sites[n % sites.len()]
    };
    format!("{base}/p?i={n}")
}

fn front_is(s: &Value, title: &str) -> bool {
    s["title"] == title && s["loaded"].as_u64().unwrap_or(0) >= 1
}

fn tabs(s: &Value) -> Vec<Value> {
    s["tabs"].as_array().cloned().unwrap_or_default()
}

/// The `session.json` of `n` tabs over the sites, the first in front.
fn session(sites: &[String], n: usize) -> String {
    let tabs: Vec<Value> = (0..n)
        .map(|i| json!({"url": page_url(sites, i, false), "title": format!("fb-ram page {i}"), "pinned": false}))
        .collect();
    json!({"version": 1, "tabs": tabs, "active": 0, "sidebar": "expanded", "closed": []})
        .to_string()
}

/// Opens page `n` in a new tab in front.
fn open_tab(app: &mut App, url: &str, n: usize) -> Result<(), String> {
    app.cmd(json!({"do": "key", "key": "ctrl+t"}))?;
    app.cmd(json!({"do": "address", "text": url}))?;
    let title = server::ready_title(n);
    app.wait_for(&format!("page {n}"), PAGE_WAIT, |s| front_is(s, &title))?;
    Ok(())
}

/// An error when the app's window is not parked off-screen (the state's `park` lists what is wrong).
fn headless(s: &Value) -> Result<(), String> {
    if s["park"]["problems"]
        .as_array()
        .is_some_and(|p| !p.is_empty())
    {
        return Err(format!("the window is not headless: {}", s["park"]));
    }
    Ok(())
}

/// One run of a config: its rows, by name.
fn run_config(
    o: &Opts,
    sites: &[String],
    c: &Config,
    runtime: &mut String,
) -> Result<Vec<(&'static str, Sample)>, String> {
    let mut flags: Vec<OsString> = c.flags.iter().map(OsString::from).collect();
    flags.extend(
        [
            "--sleep-after-ms".to_string(),
            LEVEL1_MS.to_string(),
            "--discard-after-ms".to_string(),
            LEVEL2_MS.to_string(),
        ]
        .map(OsString::from),
    );
    let mut rows = Vec::new();
    if c.plan == Plan::Restore {
        let text = session(sites, RESTORED);
        let mut app = App::start(&o.exe, None, &flags, |p| {
            std::fs::write(p.join(fb_win::names::SESSION_FILE), &text)
        })?;
        let first = server::ready_title(0);
        let s = app.wait_for("the restored front tab", PAGE_WAIT, |s| {
            front_is(s, &first) && tabs(s).len() == RESTORED
        })?;
        if s["controllers"] != 1 {
            return Err(format!(
                "{} views after a restore of {RESTORED}",
                s["controllers"]
            ));
        }
        headless(&s)?;
        rows.push(("restore", measure(&app, o.settle)?));
        app.quit()?;
        return Ok(rows);
    }
    let mut app = App::start(&o.exe, None, &flags, |_| Ok(()))?;
    let s = app.wait_for("a blank tab", PAGE_WAIT, |s| {
        tabs(s).len() == 1 && s["ready"] == true
    })?;
    if let Some(r) = s["runtime"].as_str() {
        runtime.clone_from(&r.to_string());
    }
    headless(&s)?;
    rows.push(("empty", measure(&app, o.settle)?));
    app.cmd(json!({"do": "address", "text": page_url(sites, 0, c.one_site)}))?;
    let first = server::ready_title(0);
    app.wait_for("page 0", PAGE_WAIT, |s| front_is(s, &first))?;
    rows.push(("1 tab", measure(&app, o.settle)?));
    for n in 1..TABS {
        open_tab(&mut app, &page_url(sites, n, c.one_site), n)?;
    }
    rows.push(("10 tabs", measure(&app, o.settle)?));
    if c.plan == Plan::Sleep {
        if !o.quick {
            app.wait_for(
                "nine tabs at level 1",
                Duration::from_millis(LEVEL1_MS) + Duration::from_secs(90),
                |s| (0..TABS - 1).all(|i| tabs(s)[i]["sleep"] == "suspended"),
            )?;
            rows.push(("level 1", measure(&app, o.settle)?));
        }
        for i in 0..TABS - 1 {
            app.cmd(json!({"do": "menu", "index": i}))?;
            app.cmd(json!({"do": "menu-pick", "item": 4}))?;
        }
        app.wait_for("nine tabs at level 2", PAGE_WAIT, |s| {
            s["controllers"] == 1 && (0..TABS - 1).all(|i| tabs(s)[i]["sleep"] == "discarded")
        })?;
        rows.push(("level 2", measure(&app, o.settle)?));
    }
    app.quit()?;
    Ok(rows)
}

/// The commit measured (`git rev-parse`), with `-dirty` when the tree has changes not committed, or `?`.
fn commit() -> String {
    let git = |args: &[&str]| {
        std::process::Command::new("git")
            .args(args)
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
    };
    let Some(head) = git(&["rev-parse", "--short", "HEAD"]) else {
        return "?".into();
    };
    match git(&["status", "--porcelain"]) {
        Some(changes) if changes.is_empty() => head,
        _ => format!("{head}-dirty"),
    }
}

/// The machine: processor, logical processors and RAM.
fn machine() -> String {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut m = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: `m` is a writable record with its length set, as the call needs.
    let ram = if unsafe { GlobalMemoryStatusEx(&mut m) } != 0 {
        format!("{:.0} GiB RAM", m.ullTotalPhys as f64 / 1024f64.powi(3))
    } else {
        "RAM unknown".into()
    };
    format!(
        "{}, {} logical processors, {ram}",
        std::env::var("PROCESSOR_IDENTIFIER").unwrap_or_else(|_| "?".into()),
        std::env::var("NUMBER_OF_PROCESSORS").unwrap_or_else(|_| "?".into())
    )
}

type Results = BTreeMap<(&'static str, &'static str), Vec<Sample>>;

/// The median sample of a config's row over the runs.
fn row(r: &Results, config: &str, name: &str) -> Option<Sample> {
    let v = r
        .iter()
        .find(|((c, n), _)| *c == config && *n == name)
        .map(|(_, v)| v)?;
    Some(Sample {
        tree: median(v.iter().map(|s| s.tree).collect()),
        app: median(v.iter().map(|s| s.app).collect()),
        procs: median(v.iter().map(|s| s.procs as u64).collect()) as usize,
        commit: median(v.iter().map(|s| s.commit).collect()),
    })
}

fn mb(s: Option<Sample>, f: impl Fn(Sample) -> u64) -> String {
    s.map_or("n/a".into(), |s| format!("{:.1}", fb_win::mem::mib(f(s))))
}

fn procs(s: Option<Sample>) -> String {
    s.map_or("n/a".into(), |s| s.procs.to_string())
}

/// The Markdown table of the results.
fn table(r: &Results, head: &str) -> String {
    let mut t = String::new();
    t.push_str(head);
    t.push_str("\n| Scenario | Flare Browser, whole tree (MiB) | FlareBrowser.exe alone (MiB) | Processes | Private commit (MiB) | Stock WebView2, whole tree (MiB) | Processes | Stock commit (MiB) |\n|---|---:|---:|---:|---:|---:|---:|---:|\n");
    for (name, label) in [
        ("empty", "Empty start (one blank tab)"),
        ("1 tab", "1 tab"),
        ("10 tabs", "10 tabs, 10 sites"),
        ("level 1", "10 tabs, 9 at level 1 (suspended)"),
        ("level 2", "10 tabs, 9 at level 2 (no view)"),
    ] {
        let f = row(r, "flare", name);
        let b = if name.starts_with("level") {
            row(r, "baseline", "10 tabs")
        } else {
            row(r, "baseline", name)
        };
        t.push_str(&format!(
            "| {label} | {} | {} | {} | {} | {} | {} | {} |\n",
            mb(f, |s| s.tree),
            mb(f, |s| s.app),
            procs(f),
            mb(f, |s| s.commit),
            mb(b, |s| s.tree),
            procs(b),
            mb(b, |s| s.commit)
        ));
    }
    let rs = row(r, "restore", "restore");
    t.push_str(&format!(
        "| {RESTORED} restored tabs, 1 awake | {} | {} | {} | {} | n/a | n/a | n/a |\n",
        mb(rs, |s| s.tree),
        mb(rs, |s| s.app),
        procs(rs),
        mb(rs, |s| s.commit)
    ));
    t.push_str("\nThe stock column's level rows repeat its 10-tab number: it does not sleep.\n");
    if r.keys().any(|(c, _)| *c == "no-pps") {
        t.push_str("\n### The engine switches, 10 tabs (whole tree, MiB; processes)\n\n| Variant | 10 sites | 1 site |\n|---|---:|---:|\n");
        for (key, key1, label) in [
            ("flare", "flare-1site", "All switches (shipped)"),
            ("no-pps", "no-pps-1site", "Without `--process-per-site`"),
            ("no-hygiene", "", "Without the hygiene switches"),
            (
                "baseline",
                "baseline-1site",
                "Stock WebView2 (no switches, no low target)",
            ),
        ] {
            let a = row(r, key, "10 tabs");
            let b = row(r, key1, "10 tabs");
            let cell = |s: Option<Sample>| {
                s.map_or("n/a".into(), |s| {
                    format!("{:.1} ({})", fb_win::mem::mib(s.tree), s.procs)
                })
            };
            t.push_str(&format!("| {label} | {} | {} |\n", cell(a), cell(b)));
        }
    }
    t
}

fn main() -> ExitCode {
    let o = match parse() {
        Ok(o) => o,
        Err(e) => {
            eprintln!("fb-ram: {e}");
            return ExitCode::from(2);
        }
    };
    let mut sites = Vec::new();
    for n in 1..=TABS {
        match server::start_on(&format!("127.0.0.{n}")) {
            Ok(b) => sites.push(b),
            Err(e) => {
                eprintln!("fb-ram: the server on 127.0.0.{n}: {e}");
                return ExitCode::from(2);
            }
        }
    }
    let t0 = Instant::now();
    let mut results: Results = BTreeMap::new();
    let mut runtime = String::from("?");
    for run in 0..o.runs {
        for c in configs(o.quick) {
            eprintln!("fb-ram: run {} of {}: {}", run + 1, o.runs, c.key);
            match run_config(&o, &sites, &c, &mut runtime) {
                Ok(rows) => {
                    for (name, s) in rows {
                        eprintln!(
                            "  {name}: {:.1} MiB tree, {:.1} MiB app, {} processes, {:.1} MiB commit",
                            fb_win::mem::mib(s.tree),
                            fb_win::mem::mib(s.app),
                            s.procs,
                            fb_win::mem::mib(s.commit)
                        );
                        results.entry((c.key, name)).or_default().push(s);
                    }
                }
                Err(e) => {
                    eprintln!("fb-ram: {}: {e}", c.key);
                    return ExitCode::FAILURE;
                }
            }
        }
    }
    let head = format!(
        "Measured {} with `fb-ram{}`: commit {}, WebView2 Runtime {runtime}, {}. {} run(s), median; each number is the \
median of 5 looks taken after {} s to settle. Pages: `tools/ram/src/server.rs` ({} MiB of script memory each, a \
canvas, 150 paragraphs, a 300-row table, a 1 s timer), one loopback site per tab. Took {} s.\n",
        today(),
        if o.quick { " --quick" } else { "" },
        commit(),
        machine(),
        o.runs,
        o.settle.as_secs(),
        server::HELD_MB,
        t0.elapsed().as_secs()
    );
    let text = table(&results, &head);
    println!("{text}");
    if let Some(out) = &o.out
        && let Err(e) = write_out(out, &text)
    {
        eprintln!("fb-ram: {}: {e}", out.display());
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

fn write_out(path: &Path, text: &str) -> std::io::Result<()> {
    std::fs::write(path, text)
}

/// Today's date (UTC), `YYYY-MM-DD`.
fn today() -> String {
    let days = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() / 86_400) as i64;
    let (y, m, d) = civil(days);
    format!("{y:04}-{m:02}-{d:02}")
}

/// Days since 1970-01-01 as a date (Howard Hinnant's algorithm).
fn civil(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_median_is_the_middle_and_the_date_is_right() {
        assert_eq!(median(vec![5, 1, 3]), 3);
        assert_eq!(median(vec![4, 1, 3, 2]), 2);
        assert_eq!(median(vec![]), 0);
        assert_eq!(civil(0), (1970, 1, 1));
        assert_eq!(civil(20_427), (2025, 12, 5));
        assert_eq!(civil(11_016), (2000, 2, 29));
    }

    #[test]
    fn the_table_has_every_row_and_marks_what_was_not_measured() {
        let mut r: Results = BTreeMap::new();
        let s = Sample {
            tree: 300 * 1024 * 1024,
            app: 40 * 1024 * 1024,
            procs: 6,
            commit: 500 * 1024 * 1024,
        };
        r.insert(("flare", "empty"), vec![s]);
        r.insert(("baseline", "10 tabs"), vec![s, s]);
        let t = table(&r, "head\n");
        assert!(t.starts_with("head\n"));
        assert!(t.contains(
            "| Empty start (one blank tab) | 300.0 | 40.0 | 6 | 500.0 | n/a | n/a | n/a |"
        ));
        assert!(t.contains(
            "| 10 tabs, 9 at level 2 (no view) | n/a | n/a | n/a | n/a | 300.0 | 6 | 500.0 |"
        ));
        assert!(t.contains("| 20 restored tabs, 1 awake | n/a |"));
        // No switch table without its runs.
        assert!(!t.contains("Without"));
    }

    #[test]
    fn the_session_holds_every_tab_on_its_own_site() {
        let sites: Vec<String> = (1..=3).map(|n| format!("http://127.0.0.{n}:5")).collect();
        let v: Value = serde_json::from_str(&session(&sites, 5)).unwrap();
        let tabs = v["tabs"].as_array().unwrap();
        assert_eq!(tabs.len(), 5);
        assert_eq!(tabs[0]["url"], "http://127.0.0.1:5/p?i=0");
        assert_eq!(tabs[4]["url"], "http://127.0.0.2:5/p?i=4");
        assert_eq!(page_url(&sites, 4, true), "http://127.0.0.1:5/p?i=4");
    }
}
