//! The one-off import's run (`--import-file`, PR 4 of docs/downloads-popup-and-import.md): read the file, delete it,
//! check it, put its history and bookmarks in `browser.db` and its cookies in the engine's profile, write
//! `<profile>\import-report.json` (counts only) and end. `--import-dry-run` stops after the check and writes no
//! record to the profile.
//!
//! No window of any kind. It is not the app: no Slint, no tabs, no session, no ad blocker, no terminal and no
//! hand-off. The engine needs a parent window to make a view, so a plain window that is never shown (`STATIC` class,
//! a tool window that is not shown, no activation, no taskbar button) holds one view of `about:blank`, hidden; the
//! cookies go in through it (`WebBackend::import_cookies`) and the view, the engine and the window are closed. The
//! engine's own processes run in the app's job like any run, and the run waits for them to end so the cookie
//! jar is written out (the engine writes it as it shuts down).
//!
//! The file holds secrets. It is read once with the capped reader, deleted at once (also when its content is bad),
//! kept in memory only, and never printed or logged. A launch that finds an instance of the app on the profile does
//! nothing but report that (it never hands anything to it). A file that is not a regular file, is a device name or is
//! over the size limit is not read and not deleted: it is not an import file, and the caller removes its own.

use std::path::Path;
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use fb_store::{Answer, Bookmarks, Db, Read, Write};
use fb_web::host::{HostConfig, WebHost, installed_runtime};
use fb_web::url::PhysRect;
use fb_web::{CookieImport, ImportCookie, Sink, WebBackend, WebEvent};
use fb_win::job::Job;
use fb_win::single_instance::{self, Acquired};
use fb_win::{names, paths};

use crate::import_file::{self, Outcome, Parsed, Reject};

/// The report's file name, in the profile folder.
pub const REPORT_FILE: &str = "import-report.json";

/// The longest wait for the store's reads and writes.
const STORE_WAIT: Duration = Duration::from_secs(180);
/// The longest wait for the engine to take the cookies.
const ENGINE_WAIT: Duration = Duration::from_secs(90);
/// The longest wait for the engine's processes to end after the cookies went in (the jar is written as they end).
const ENGINE_EXIT: Duration = Duration::from_secs(20);

/// The whole run. The exit code is 0 when everything asked was done, 1 when the report names a failure.
pub fn run(file: &Path, dry_run: bool, profile: &Path, job: Option<&Job>) -> ExitCode {
    let mut out = Outcome {
        dry_run,
        ..Outcome::default()
    };
    let bytes = match read_source(file) {
        Ok(b) => b,
        Err(why) => {
            log::warn!("import: the file was not read: {why}");
            out.error = Some(why);
            return finish(profile, None, None, &out);
        }
    };
    // Deleted at once, whatever it holds. A dry run keeps it: the real run, after the person's yes, needs it.
    if !dry_run {
        match std::fs::remove_file(file) {
            Ok(()) => out.file_deleted = true,
            Err(e) => log::warn!("import: the file could not be deleted: {e}"),
        }
    }
    let parsed = match import_file::parse(&bytes, now_s()) {
        Ok(p) => p,
        Err(why) => {
            drop(bytes);
            log::warn!("import: the file was refused: {}", why.word());
            return finish(profile, None, Some(why), &out);
        }
    };
    drop(bytes);
    log::info!(
        "import: {} cookies, {} addresses, {} bookmarks pass the check (dry run: {dry_run})",
        parsed.cookies.len(),
        parsed.visits.len(),
        parsed.bookmarks.len()
    );
    if dry_run {
        return finish(profile, Some(&parsed), None, &out);
    }
    // The profile is the app's: no second instance may be using it.
    let instance = single_instance::instance_names(profile);
    let _guard = match single_instance::acquire(&instance) {
        Ok(Acquired::First(guard)) => Some(guard),
        Ok(Acquired::Second) => {
            log::warn!("import: the app is running on this profile");
            out.error = Some("app-running");
            return finish(profile, Some(&parsed), None, &out);
        }
        Err(e) => {
            // Fail closed: without the lock the profile may be in use.
            log::warn!("import: the single-instance lock: {e}");
            out.error = Some("lock-failed");
            return finish(profile, Some(&parsed), None, &out);
        }
    };
    apply_records(profile, &parsed, &mut out);
    if !parsed.cookies.is_empty() {
        match apply_cookies_checked(profile, &parsed.cookies, job) {
            Ok((done, ended)) => {
                out.cookies_applied = Some(done.added);
                out.cookies_refused = Some(done.refused.len());
                out.engine_ended = ended;
                if ended == Some(false) {
                    out.error.get_or_insert("engine-did-not-end");
                }
            }
            Err(why) => {
                out.error.get_or_insert(why);
            }
        }
    } else {
        out.cookies_applied = Some(0);
        out.cookies_refused = Some(0);
    }
    finish(profile, Some(&parsed), None, &out)
}

/// Writes the report and gives the exit code. A report that cannot be written is a failure too.
fn finish(profile: &Path, parsed: Option<&Parsed>, why: Option<Reject>, out: &Outcome) -> ExitCode {
    let report = import_file::report(parsed, why, out);
    let ok = report["ok"] == true;
    match write_report(profile, &report) {
        Ok(()) => log::info!("import: report written (ok: {ok})"),
        Err(e) => {
            log::error!("import: the report could not be written: {e}");
            return ExitCode::FAILURE;
        }
    }
    if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn write_report(profile: &Path, report: &serde_json::Value) -> std::io::Result<()> {
    let text = serde_json::to_string_pretty(report).map_err(std::io::Error::other)?;
    let tmp = profile.join(format!("{REPORT_FILE}.tmp"));
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, profile.join(REPORT_FILE))
}

fn now_s() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

/// The file's bytes, read once and capped. Not a regular file, a device name, a file that cannot be read or one over
/// the limit gives a fixed word and is left alone.
fn read_source(file: &Path) -> Result<Vec<u8>, &'static str> {
    if file
        .file_name()
        .and_then(|n| n.to_str())
        .is_none_or(fb_guard::is_device_name)
    {
        return Err("not-a-file");
    }
    let meta = std::fs::metadata(file).map_err(|_| "unreadable")?;
    if !meta.is_file() {
        return Err("not-a-file");
    }
    let f = std::fs::File::open(file).map_err(|_| "unreadable")?;
    fb_guard::read_capped(f, import_file::FILE_MAX).map_err(|e| match e {
        fb_guard::Capped::TooLarge => "too-large",
        fb_guard::Capped::Io(_) => "unreadable",
    })
}

/// History and bookmarks, through the store's own thread and the same writes as a live visit and a star.
fn apply_records(profile: &Path, parsed: &Parsed, out: &mut Outcome) {
    if parsed.visits.is_empty() && parsed.bookmarks.is_empty() {
        out.history_written = Some(0);
        out.bookmarks = Some(fb_store::BookmarkImport::default());
        return;
    }
    let db = Db::open(profile.join(names::DB_FILE));
    let (tx, rx) = channel();
    db.read(
        Read::Bookmarks,
        Box::new(move |a| {
            let _ = tx.send(a);
        }),
    );
    match rx.recv_timeout(STORE_WAIT) {
        Ok(Answer::Bookmarks(rows)) => {
            let (mut tree, repairs) = Bookmarks::load(rows);
            for w in repairs {
                db.write(w);
            }
            let (done, writes) = tree.import(&parsed.bookmarks);
            for w in writes {
                db.write(w);
            }
            out.bookmarks = Some(done);
            db.write(Write::ImportVisits(parsed.visits.clone()));
            out.history_written = Some(parsed.visits.len());
            if !db.flush(STORE_WAIT) {
                out.error.get_or_insert("store-timeout");
            }
        }
        _ => {
            out.error.get_or_insert("store-unavailable");
        }
    }
    if !db.close_within(Duration::from_secs(20)) {
        out.error.get_or_insert("store-timeout");
    }
}

/// A window that is never shown: the engine's view needs a parent. No taskbar button, never active.
fn hidden_window() -> Result<isize, &'static str> {
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
    };
    let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
    // SAFETY: a window of the system's own STATIC class, made on this thread and never shown; the class name is
    // NUL-terminated and outlives the call.
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class.as_ptr(),
            std::ptr::null(),
            WS_POPUP,
            0,
            0,
            400,
            300,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            GetModuleHandleW(std::ptr::null()),
            std::ptr::null(),
        )
    };
    if hwnd.is_null() {
        Err("no-window")
    } else {
        Ok(hwnd as isize)
    }
}

fn destroy_window(hwnd: isize) {
    // SAFETY: the window this module made, on the thread that made it.
    unsafe { windows_sys::Win32::UI::WindowsAndMessaging::DestroyWindow(hwnd as _) };
}

/// The cookies go in, and a second engine reads the jar back from the disk: an engine that ends soon after it took them
/// may not have written them. Short of what the first one held, they go in once more; short again is a failure.
fn apply_cookies_checked(
    profile: &Path,
    cookies: &[ImportCookie],
    job: Option<&Job>,
) -> Result<(CookieImport, Option<bool>), &'static str> {
    for attempt in 1..=2 {
        let (done, ended) = apply_cookies(profile, cookies.to_vec(), job)?;
        let (on_disk, _) = apply_cookies(profile, Vec::new(), job)?;
        if on_disk.lasting >= done.lasting {
            return Ok((done, ended));
        }
        log::warn!(
            "import: attempt {attempt}: {} of {} lasting cookies are on the disk",
            on_disk.lasting,
            done.lasting
        );
    }
    Err("cookies-not-saved")
}

/// Puts the cookies in the engine through one hidden view. The answer: what the engine took, and whether its
/// processes had ended on their own before the limit (None: no job to ask).
fn apply_cookies(
    profile: &Path,
    cookies: Vec<ImportCookie>,
    job: Option<&Job>,
) -> Result<(CookieImport, Option<bool>), &'static str> {
    let hwnd = hidden_window()?;
    let (tx, rx) = channel::<WebEvent>();
    let sink: Sink = Arc::new(move |e| {
        let _ = tx.send(e);
    });
    let mut host = WebHost::new(HostConfig {
        parent: hwnd,
        data_dir: paths::webview_dir(profile),
        download_dir: None,
        sink,
        runtime: Arc::new(installed_runtime),
        browser_args: fb_web::switches::browser_args(&[]),
        low_memory_hidden: false,
    });
    let result = drive(&mut host, &rx, cookies);
    // The view, the engine's environment and the window go; then the engine's processes are given time to end, which
    // is when they write the cookie jar.
    host.close_all();
    drop(host);
    destroy_window(hwnd);
    crate::startup::pump_messages();
    let ended = match job {
        Some(job) => job
            .wait_for_others(ENGINE_EXIT, crate::startup::pump_messages)
            .map(|left| left == 0)
            .ok(),
        None => {
            let t0 = Instant::now();
            while t0.elapsed() < Duration::from_secs(5) {
                crate::startup::pump_messages();
                std::thread::sleep(Duration::from_millis(20));
            }
            None
        }
    };
    result.map(|done| (done, ended))
}

/// Runs the engine's events until the cookies are answered, the view fails or the time is up.
fn drive(
    host: &mut WebHost,
    rx: &Receiver<WebEvent>,
    cookies: Vec<ImportCookie>,
) -> Result<CookieImport, &'static str> {
    const ID: u64 = 1;
    let mut cookies = Some(cookies);
    host.open(
        "import",
        "about:blank",
        PhysRect {
            x: 0,
            y: 0,
            w: 400,
            h: 300,
        },
        false,
    );
    let t0 = Instant::now();
    loop {
        crate::startup::pump_messages();
        while let Ok(e) = rx.try_recv() {
            match e {
                WebEvent::Pump => host.pump(),
                WebEvent::Runtime(r) => host.runtime_checked(r),
                WebEvent::Ready { .. } => {
                    if let Some(c) = cookies.take() {
                        host.import_cookies(ID, c);
                    }
                }
                WebEvent::CookiesImported { id: ID, result } => {
                    return result.map_err(|why| {
                        log::warn!("import: the engine took no cookie: {why}");
                        "engine-failed"
                    });
                }
                WebEvent::Failed {
                    missing_runtime, ..
                } => {
                    return Err(if missing_runtime {
                        "no-runtime"
                    } else {
                        "engine-failed"
                    });
                }
                WebEvent::Gone { .. } => return Err("engine-failed"),
                _ => {}
            }
        }
        if t0.elapsed() > ENGINE_WAIT {
            return Err("engine-timeout");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_file_a_folder_and_a_device_name_are_not_read() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            read_source(&dir.path().join("none.json")),
            Err("unreadable")
        );
        assert_eq!(read_source(dir.path()), Err("not-a-file"));
        assert_eq!(read_source(Path::new(r"C:\x\NUL")), Err("not-a-file"));
        assert_eq!(read_source(Path::new(r"C:\x\con.json")), Err("not-a-file"));
    }

    #[test]
    fn a_regular_file_is_read_whole() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("i.json");
        std::fs::write(&f, b"{}").unwrap();
        assert_eq!(read_source(&f).unwrap(), b"{}");
    }

    fn fixture(dir: &Path) -> std::path::PathBuf {
        let f = dir.join("import.json");
        let text = serde_json::json!({
            "version": 1, "source": "chrome",
            "cookies": [{"host": ".a.example", "name": "s", "value": "SECRETVALUE", "path": "/",
                         "expires": null, "secure": false, "http_only": true, "same_site": "lax"}],
            "history": [], "bookmarks": []
        });
        std::fs::write(&f, text.to_string()).unwrap();
        f
    }

    #[test]
    fn a_dry_run_keeps_the_file_writes_only_the_report_and_holds_no_value() {
        let dir = tempfile::tempdir().unwrap();
        let profile = dir.path().join("p");
        std::fs::create_dir(&profile).unwrap();
        let f = fixture(dir.path());
        assert_eq!(run(&f, true, &profile, None), ExitCode::SUCCESS);
        assert!(f.exists(), "a dry run keeps the file for the real run");
        let text = std::fs::read_to_string(profile.join(REPORT_FILE)).unwrap();
        assert!(!text.contains("SECRETVALUE"));
        let r: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(r["mode"], "dry-run");
        assert_eq!(r["cookies"]["valid"], 1);
        assert_eq!(r["cookies"]["session"], 1);
        assert_eq!(r["cookies"]["sites"]["a.example"], 1);
        assert_eq!(r["file_deleted"], false);
        // Nothing but the report is in the profile: no database, no engine folder.
        let names: Vec<_> = std::fs::read_dir(&profile)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, [REPORT_FILE]);
    }

    #[test]
    fn a_bad_file_is_deleted_all_the_same_and_the_report_says_why() {
        let dir = tempfile::tempdir().unwrap();
        let profile = dir.path().join("p");
        std::fs::create_dir(&profile).unwrap();
        let f = dir.path().join("bad.json");
        std::fs::write(&f, br#"{"version": 9, "source": "zen"}"#).unwrap();
        assert_eq!(run(&f, false, &profile, None), ExitCode::FAILURE);
        assert!(!f.exists());
        let r: serde_json::Value =
            serde_json::from_slice(&std::fs::read(profile.join(REPORT_FILE)).unwrap()).unwrap();
        assert_eq!(r["ok"], false);
        assert_eq!(r["error"], "wrong-version");
        assert_eq!(r["file_deleted"], true);
        assert!(!profile.join(names::DB_FILE).exists());
    }

    #[test]
    fn a_file_that_is_not_there_is_reported_and_nothing_is_written_to_the_profile_but_the_report() {
        let dir = tempfile::tempdir().unwrap();
        let profile = dir.path().join("p");
        std::fs::create_dir(&profile).unwrap();
        assert_eq!(
            run(&dir.path().join("none.json"), false, &profile, None),
            ExitCode::FAILURE
        );
        let r: serde_json::Value =
            serde_json::from_slice(&std::fs::read(profile.join(REPORT_FILE)).unwrap()).unwrap();
        assert_eq!(r["error"], "unreadable");
        assert_eq!(r["file_deleted"], false);
    }
}
