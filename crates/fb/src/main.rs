//! Flare Browser: the app (PR 1 skeleton). One Slint window with a custom title bar and one page area;
//! one WebView2 tab in it, at the address from the command line or the start page.
//!
//! Start order: the profile folder and its log, the Job Object (before any child exists), the
//! single-instance lock (a second launch hands its address to the first and exits), then the window
//! and the engine. Everything the app writes is under the profile folder (spec section 6).
#![cfg_attr(not(test), windows_subsystem = "windows")]

mod args;
mod e2e;
// The version resource text is built by `build.rs`; its tests run here.
#[cfg(test)]
mod rc_text;
mod shell;

use std::cell::RefCell;
use std::path::Path;
use std::process::ExitCode;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use fb_web::host::{HostConfig, WebHost, installed_runtime};
use fb_web::{Sink, WebEvent};
use fb_win::job::Job;
use fb_win::single_instance::{self, Acquired, Handoff};
use fb_win::{dwm, names, paths, resize_edges, window_app_id, window_park};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use slint::ComponentHandle;
use slint::winit_030::WinitWindowAccessor;

use crate::args::Args;
use crate::shell::{ExtPlan, Shell, UiAct};

slint::include_modules!();

fn main() -> ExitCode {
    // The WebView2 loader would let these replace the profile's engine folder and the browser's flags.
    let overrides: Vec<&str> = fb_web::host::OVERRIDE_ENV_VARS
        .into_iter()
        .filter(|v| std::env::var_os(v).is_some())
        .collect();
    // SAFETY: the first thing `main` does; no other thread exists yet.
    unsafe { fb_web::host::clear_override_env() };
    let args = Args::parse(std::env::args().skip(1));
    let Some(profile) = paths::profile_dir(args.user_data_dir.as_deref()) else {
        eprintln!("no profile folder: give --user-data-dir or set APPDATA");
        return ExitCode::from(2);
    };
    if let Err(e) = std::fs::create_dir_all(paths::log_dir(&profile)) {
        eprintln!(
            "the profile folder {} cannot be made: {e}",
            profile.display()
        );
        return ExitCode::from(2);
    }
    init_log(&profile);
    log::info!(
        "{} {} starting (e2e: {})",
        names::PRODUCT_TITLE,
        env!("CARGO_PKG_VERSION"),
        args.e2e
    );
    for v in overrides {
        log::warn!("the environment variable {v} was removed (the engine stays in the profile)");
    }
    for flag in &args.unknown {
        log::info!("an unknown flag was ignored: {flag}");
    }
    // Every child goes into one job with kill-on-close, so nothing outlives the app (spec section 4.2).
    // The handle is left open for Windows to close at exit: closing it here would end the app at once
    // with exit code 0, whatever `main` returns.
    match Job::kill_on_close().and_then(|j| j.assign_self().map(|()| j)) {
        Ok(j) => j.leak(),
        Err(e) => log::warn!("the job object could not be set up: {e}"),
    }
    let instance = single_instance::instance_names(&profile);
    let _guard = match single_instance::acquire(&instance) {
        Ok(Acquired::First(guard)) => Some(guard),
        Ok(Acquired::Second) => return hand_off(&instance),
        Err(e) => {
            log::warn!("the single-instance lock: {e}");
            None
        }
    };
    match run(&args, &profile, &instance) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            log::error!("{e}");
            ExitCode::FAILURE
        }
    }
}

/// The log file `<profile>\logs\fb.log`, level from `FB_LOG` (default `info`).
fn init_log(profile: &Path) {
    let file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(paths::log_dir(profile).join("fb.log"));
    let mut b = env_logger::Builder::from_env(env_logger::Env::new().filter_or("FB_LOG", "info"));
    if let Ok(f) = file {
        b.target(env_logger::Target::Pipe(Box::new(f)));
    }
    let _ = b.try_init();
}

/// A second launch: hand the address to the first instance and end.
fn hand_off(instance: &single_instance::InstanceNames) -> ExitCode {
    let h = Handoff {
        cwd: std::env::current_dir()
            .map(|d| d.to_string_lossy().into_owned())
            .unwrap_or_default(),
        args: std::env::args().collect(),
    };
    match single_instance::send_handoff(instance, &h, Duration::from_secs(5)) {
        Ok(()) => {
            log::info!("handed off to the running instance");
            ExitCode::SUCCESS
        }
        Err(e) => {
            log::error!("the hand-off failed: {e:?}");
            ExitCode::FAILURE
        }
    }
}

/// The window's HWND, when it has one.
fn hwnd_of(app: &AppWindow) -> Option<isize> {
    app.window()
        .with_winit_window(|w| match w.window_handle().ok()?.as_raw() {
            RawWindowHandle::Win32(h) => Some(h.hwnd.get()),
            _ => None,
        })
        .flatten()
}

/// The `--e2e` window is BORN inactive, off the taskbar and parked off every monitor, so it never
/// shows at its normal place (build rule 3).
fn e2e_attributes(
    attributes: slint::winit_030::winit::window::WindowAttributes,
) -> slint::winit_030::winit::window::WindowAttributes {
    use slint::winit_030::winit::platform::windows::WindowAttributesExtWindows;
    let (x, y) = window_park::parked_origin();
    attributes
        .with_active(false)
        .with_skip_taskbar(true)
        .with_position(slint::winit_030::winit::dpi::PhysicalPosition::new(x, y))
}

/// The page area in device pixels, as the window lays it out now.
fn page_rect(app: &AppWindow) -> fb_web::url::PhysRect {
    fb_web::url::PhysRect {
        x: app.get_page_x(),
        y: app.get_page_y(),
        w: app.get_page_w().max(0),
        h: app.get_page_h().max(0),
    }
}

struct Ctl {
    app: slint::Weak<AppWindow>,
    shell: Shell,
    hwnd: isize,
    hook: Option<e2e::Hook>,
}

impl Ctl {
    fn on_event(&mut self, e: WebEvent) {
        for act in self.shell.on_event(e) {
            match act {
                UiAct::Title(t) => {
                    if let Some(app) = self.app.upgrade() {
                        app.set_page_title(t.into());
                    }
                }
            }
        }
        self.write_state();
    }

    fn write_state(&self) {
        let Some(hook) = &self.hook else { return };
        let r = window_park::report(self.hwnd);
        let park = e2e::Park {
            rect: r.rect,
            ex_style: r.ex_style,
            foreground: r.foreground,
            problems: r.problems(),
        };
        hook.write(&e2e::shell_json(self.hwnd, &self.shell, &park));
    }

    /// The window is ending: the views and the browser go, then the event loop.
    fn shut_down(&mut self) {
        self.shell.close_all();
        let _ = slint::quit_event_loop();
    }
}

thread_local! {
    static CTL: RefCell<Option<Rc<RefCell<Ctl>>>> = const { RefCell::new(None) };
}

/// Runs `f` on the controller (on the UI thread). A call that arrives while it is busy (a COM call
/// that pumped messages) is queued again behind the current one.
fn with_ctl(f: impl FnOnce(&mut Ctl) + 'static) {
    let ctl = CTL.with(|c| c.borrow().clone());
    let Some(ctl) = ctl else { return };
    match ctl.try_borrow_mut() {
        Ok(mut c) => f(&mut c),
        Err(_) => {
            slint::Timer::single_shot(Duration::ZERO, move || with_ctl(f));
        }
    }
}

/// What lives as long as the event loop: the timers and the hand-off pipe.
struct Live {
    _timers: Vec<slint::Timer>,
    server: Option<single_instance::PipeServer>,
}

thread_local! {
    static LIVE: RefCell<Option<Live>> = const { RefCell::new(None) };
    /// Why the start failed, when it did (the exit code is then 1).
    static FAILED: RefCell<Option<String>> = const { RefCell::new(None) };
}

fn run(
    args: &Args,
    profile: &Path,
    instance: &single_instance::InstanceNames,
) -> Result<(), String> {
    let e2e = args.e2e;
    slint::BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name("software".into())
        .with_winit_window_attributes_hook(move |a| if e2e { e2e_attributes(a) } else { a })
        .select()
        .map_err(|e| format!("the window backend: {e}"))?;
    let app = AppWindow::new().map_err(|e| format!("the window: {e}"))?;
    app.show()
        .map_err(|e| format!("the window could not show: {e}"))?;
    wire_window(&app);

    // winit makes the native window once the event loop runs: the rest starts when it exists (looked
    // for every 10 ms, for up to 10 s).
    let boot = Rc::new(slint::Timer::default());
    {
        let weak = app.as_weak();
        let (args, profile, instance) = (args.clone(), profile.to_path_buf(), instance.clone());
        let tries = std::cell::Cell::new(0u32);
        let me = Rc::downgrade(&boot);
        boot.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(10),
            move || {
                let Some(app) = weak.upgrade() else { return };
                tries.set(tries.get() + 1);
                if hwnd_of(&app).is_none() && tries.get() < 1000 {
                    return;
                }
                if let Some(t) = me.upgrade() {
                    t.stop();
                }
                match start(&app, &args, &profile, &instance) {
                    Ok(live) => LIVE.with(|l| *l.borrow_mut() = Some(live)),
                    Err(e) => {
                        FAILED.with(|f| *f.borrow_mut() = Some(e));
                        let _ = slint::quit_event_loop();
                    }
                }
            },
        );
    }

    let result = slint::run_event_loop().map_err(|e| format!("the event loop: {e}"));
    if let Some(live) = LIVE.with(|l| l.borrow_mut().take())
        && let Some(s) = live.server
    {
        s.stop();
    }
    CTL.with(|c| c.borrow_mut().take());
    drop(boot);
    drop(app);
    log::info!("{} ended", names::PRODUCT_TITLE);
    if let Some(e) = FAILED.with(|f| f.borrow_mut().take()) {
        return Err(e);
    }
    result
}

/// The window's own buttons and its close.
fn wire_window(app: &AppWindow) {
    app.on_page_moved({
        let weak = app.as_weak();
        move || {
            if let Some(app) = weak.upgrade() {
                let r = page_rect(&app);
                with_ctl(move |c| c.shell.place(r));
            }
        }
    });
    app.on_minimize_clicked({
        let weak = app.as_weak();
        move || {
            if let Some(app) = weak.upgrade() {
                app.window().set_minimized(true);
            }
        }
    });
    app.on_maximize_clicked({
        let weak = app.as_weak();
        move || {
            if let Some(app) = weak.upgrade() {
                let w = app.window();
                w.set_maximized(!w.is_maximized());
            }
        }
    });
    app.on_close_clicked(|| {
        with_ctl(Ctl::shut_down);
        if CTL.with(|c| c.borrow().is_none()) {
            let _ = slint::quit_event_loop();
        }
    });
    app.window().on_close_requested(|| {
        with_ctl(Ctl::shut_down);
        if CTL.with(|c| c.borrow().is_none()) {
            let _ = slint::quit_event_loop();
        }
        slint::CloseRequestResponse::HideWindow
    });
}

/// The extension the probe flags ask for: its folder made absolute (the engine needs a full path) and
/// its popup page from the manifest. A manifest this app refuses is noted; the engine is asked anyway, so
/// the probe records the engine's own answer.
fn ext_plan(folder: &Path, open_popup: bool) -> ExtPlan {
    let folder = std::path::absolute(folder).unwrap_or_else(|_| folder.to_path_buf());
    let (popup, manifest_error) = match fb_ext::Manifest::read_dir(&folder) {
        Ok(m) => (m.popup().map(str::to_string), None),
        Err(e) => {
            log::warn!("the extension's manifest: {e}");
            (None, Some(e.to_string()))
        }
    };
    ExtPlan {
        folder,
        popup,
        open_popup,
        manifest_error,
    }
}

/// The start, once the native window exists: its styles, the engine, the e2e hook, the timers and the
/// hand-off pipe.
fn start(
    app: &AppWindow,
    args: &Args,
    profile: &Path,
    instance: &single_instance::InstanceNames,
) -> Result<Live, String> {
    let e2e = args.e2e;
    let hwnd = hwnd_of(app).ok_or("the window has no HWND")?;
    if e2e {
        window_park::make_unfocusable(hwnd);
        window_park::park(hwnd);
    } else {
        resize_edges::install(hwnd);
        dwm::set_immersive_dark(hwnd, true);
    }
    if let Err(e) = window_app_id::set(
        hwnd,
        &names::aumid_for_profile(args.user_data_dir.as_deref()),
    ) {
        log::warn!("the window's app id: {e}");
    }

    // The engine's events are queued to the UI thread; they never run inside a WebView2 callback.
    let sink: Sink = Arc::new(|e: WebEvent| {
        let _ = slint::invoke_from_event_loop(move || with_ctl(move |c| c.on_event(e)));
    });
    let host = WebHost::new(HostConfig {
        parent: hwnd,
        data_dir: paths::webview_dir(profile),
        sink,
        runtime: Arc::new(installed_runtime),
    });
    let hook = if e2e {
        Some(e2e::Hook::new(profile).map_err(|err| format!("the e2e folder: {err}"))?)
    } else {
        None
    };
    let mut shell = Shell::new(Box::new(host), e2e);
    if args.probe_flags_ignored() {
        log::warn!(
            "--load-extension and --ext-popup work only with --e2e and --user-data-dir: ignored"
        );
    }
    if let Some((folder, popup)) = args.probe_extension() {
        shell = shell.with_extension(ext_plan(folder, popup));
    }
    shell.open(&args::start_url(args.url.as_deref()), page_rect(app));
    let ctl = Rc::new(RefCell::new(Ctl {
        app: app.as_weak(),
        shell,
        hwnd,
        hook,
    }));
    CTL.with(|c| *c.borrow_mut() = Some(Rc::clone(&ctl)));
    ctl.borrow().write_state();

    let mut timers = Vec::new();
    // The window's place on the screen, looked at four times a second: a move tells the engine, so the
    // popups it draws itself (a select's list) open at the right place. The same timer gives up on an
    // extension the engine has not answered for (`Shell::tick`).
    let moved = slint::Timer::default();
    {
        let weak = app.as_weak();
        let last = RefCell::new(app.window().position());
        moved.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(250),
            move || {
                let Some(app) = weak.upgrade() else { return };
                let now = app.window().position();
                if *last.borrow() != now {
                    *last.borrow_mut() = now;
                    with_ctl(|c| c.shell.parent_moved());
                }
                // The engine's answer for an extension may never come: the page then loads anyway.
                with_ctl(|c| {
                    if c.shell.tick(std::time::Instant::now()) {
                        c.write_state();
                    }
                });
            },
        );
    }
    timers.push(moved);
    // The e2e hook's quit request, looked for every 50 ms (e2e only).
    if e2e {
        let quit_watch = slint::Timer::default();
        quit_watch.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(50),
            || {
                with_ctl(|c| {
                    if c.hook.as_ref().is_some_and(e2e::Hook::quit_asked) {
                        log::info!("e2e: quit asked");
                        c.shut_down();
                        return;
                    }
                    if let Some(ask) = c.hook.as_ref().and_then(e2e::Hook::take_script) {
                        c.shell.run_script(ask.popup, ask.id, &ask.js);
                        c.write_state();
                    }
                })
            },
        );
        timers.push(quit_watch);
    }
    // A second launch's address opens in this window's tab.
    let server = single_instance::serve(instance, |h: Handoff| {
        let a = Args::parse(h.args.into_iter().skip(1));
        if let Some(url) = a.url {
            let url = args::start_url(Some(&url));
            let _ =
                slint::invoke_from_event_loop(move || with_ctl(move |c| c.shell.navigate(&url)));
        }
    });
    let server = match server {
        Ok(s) => Some(s),
        Err(e) => {
            log::warn!("the hand-off pipe: {e}");
            None
        }
    };
    Ok(Live {
        _timers: timers,
        server,
    })
}
