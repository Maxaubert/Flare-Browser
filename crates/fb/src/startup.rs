//! The start of the app: the engine, the workers, the window, the timers and the run loop.

use fb_tabs::restore::SavedWindow;

use super::*;

/// How long after the start the day's backup is looked at, and how often after that.
const BACKUP_AFTER: Duration = Duration::from_secs(30);
const BACKUP_EVERY: Duration = Duration::from_secs(60 * 60);

/// What lives as long as the event loop: the timers and the hand-off pipe.
pub(crate) struct Live {
    _timers: Vec<slint::Timer>,
    pub(crate) server: Option<single_instance::PipeServer>,
    _session_end: Option<SessionEndWatch>,
}

pub(crate) fn run(
    args: &Args,
    profile: &Path,
    instance: &single_instance::InstanceNames,
    job: Option<&Job>,
) -> Result<(), String> {
    let e2e = args.e2e;
    slint::BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name("software".into())
        .with_winit_window_attributes_hook(move |a| window_attributes(a, e2e))
        .with_winit_custom_application_handler(quit::EndLoop)
        .select()
        .map_err(|e| format!("the window backend: {e}"))?;
    let app = AppWindow::new().map_err(|e| format!("the window: {e}"))?;
    // Windows' "Animation effects" off: every motion in the window is 0 ms (never under --e2e, which waits on the
    // motions it checks).
    app.global::<Motion>().set_reduce(!e2e && animations_off());
    app.global::<SettingsFind>()
        .on_hit(|text, query| settings_find::hit(&text, &query));
    look::start(&app, &theme_glue::ThemeUi::new(profile, e2e).look());
    fb_win::diag::step("ui");
    // The waiting copy gets its place when it shows.
    let placed = place_window(&app, profile, e2e || args.standby).filter(|_| !args.standby);
    if args.standby {
        crate::standby::hide_next();
    }
    wire_winit_events(
        &app,
        placed.clone().filter(|w| !w.maximised),
        e2e,
        MAIN_WINDOW,
    );
    app.show()
        .map_err(|e| format!("the window could not show: {e}"))?;
    // Maximised once it exists (never under --e2e: that would show and activate the parked window).
    if !e2e && placed.is_some_and(|w| w.maximised) {
        app.window().set_maximized(true);
    }
    wire_window(&app, MAIN_WINDOW);
    fb_win::diag::step("wired");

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
                // Once the loop runs, so its window exists.
                if !fb_win::loop_window::guard() {
                    log::warn!("the event loop's own window was not found to guard");
                }
                match start(&app, &args, &profile, &instance) {
                    Ok(live) => LIVE.with(|l| *l.borrow_mut() = Some(live)),
                    Err(e) => {
                        FAILED.with(|f| *f.borrow_mut() = Some(e));
                        quit::ask();
                    }
                }
            },
        );
    }

    fb_win::diag::watch_this_thread();
    let result = slint::run_event_loop().map_err(|e| format!("the event loop: {e}"));
    fb_win::diag::rest();
    quit::loop_ended();
    if let Some(live) = LIVE.with(|l| l.borrow_mut().take())
        && let Some(s) = live.server
    {
        s.stop();
    }
    let t0 = Instant::now();
    CTL.with(|c| c.borrow_mut().take());
    win_glue::let_go_all();
    drop(boot);
    drop(app);
    log::info!("the controller and the window let go in {:?}", t0.elapsed());
    if let Some(job) = job {
        wait_for_engine(job);
    }
    log::info!("{} ended", names::PRODUCT_TITLE);
    if let Some(e) = FAILED.with(|f| f.borrow_mut().take()) {
        return Err(e);
    }
    result
}

/// How long the quit waits for the engine's processes to end on their own.
pub(crate) const ENGINE_EXIT_LIMIT: Duration = Duration::from_secs(5);

/// At the quit, once the window, the views and the browser environment are gone: waits (up to
/// [`ENGINE_EXIT_LIMIT`]) for the WebView2 processes to end on their own. The browser writes its cookie store
/// and `Local State` as it shuts down; returning at once would let kill-on-close end it first, and a login
/// made just before the quit would be gone at the next start. Messages are pumped meanwhile.
fn wait_for_engine(job: &Job) {
    let t0 = Instant::now();
    match job.wait_for_others(ENGINE_EXIT_LIMIT, pump_messages) {
        Ok(0) => log::info!(
            "the engine ended on its own in {} ms",
            t0.elapsed().as_millis()
        ),
        Ok(left) => log::warn!(
            "{left} engine processes still ran after {} ms: kill-on-close ends them",
            t0.elapsed().as_millis()
        ),
        Err(e) => log::warn!("the engine's processes could not be listed: {e}"),
    }
}

/// Dispatches the messages waiting for this thread's windows, without blocking: at most 64 per call, as a
/// window whose event loop has ended can be sent the same message again and again (a paint it never
/// validates), and draining to empty would then never end.
pub(crate) fn pump_messages() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, MSG, PM_REMOVE, PeekMessageW, TranslateMessage,
    };
    // SAFETY: a zeroed MSG is valid; it is only read after PeekMessageW filled it.
    let mut msg: MSG = unsafe { std::mem::zeroed() };
    for _ in 0..64 {
        // SAFETY: a null window takes every message of this thread; `msg` is a live, writable record.
        if unsafe { PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) } == 0 {
            break;
        }
        // SAFETY: `msg` was just filled by PeekMessageW.
        unsafe {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

/// The installed extensions and their threads: the list as saved, the probe's runs keeping what they add, and the
/// store's endpoint (none: install by store id is off; only the e2e names one).
fn start_extensions(
    args: &Args,
    profile: &Path,
) -> (extensions::Extensions, Option<ext_worker::ExtWorker>) {
    let root = profile.join(names::EXTENSIONS_FOLDER);
    let (reg, note) = fb_ext::Registry::load(&root);
    log::info!("extensions: {} installed", reg.entries.len());
    let mut x = extensions::Extensions::new(root.clone(), reg, library::now_ms);
    if let Some(n) = note {
        log::warn!("extensions: {n}; nothing is removed this run");
        x.list_damaged();
    }
    if args.probe_extension().is_some() {
        x.keep_unknown();
    }
    if args.store_flag_ignored() {
        log::warn!("--ext-store-endpoint works only with --e2e and --user-data-dir: ignored");
    }
    let store = args
        .store_endpoint()
        .map(|(endpoint, https_only)| ext_worker::StoreSource {
            endpoint,
            https_only,
        });
    let worker = ext_worker::ExtWorker::start(root, store, |done| {
        let _ = slint::invoke_from_event_loop(move || {
            with_app(move |c| {
                let acts = c.shell.ext_done(done);
                // The dialog's keys go to the window that shows it, not to the one used last.
                if !acts.is_empty() {
                    let win = c.shell.dialog_window();
                    c.select(win);
                }
                c.apply(acts);
            })
        });
    });
    match worker {
        Ok(w) => (x, Some(w)),
        Err(e) => {
            log::warn!("extensions: no thread: {e}");
            (x, None)
        }
    }
}

/// The ad blocker's lists, its folder and its credits: the defaults, or under `--e2e` only the lists the test
/// names (none: nothing is fetched).
fn adblock_config(args: &Args, profile: &Path) -> (fb_adblock::Config, Vec<String>) {
    use fb_adblock::lists;
    let sources = args.adblock_sources();
    // The default sources are HTTPS only; the e2e's fixtures are local plain HTTP.
    let https_only = sources.is_none();
    let (lists, resources) = match sources {
        None => (lists::default_lists(), Some(lists::default_resources())),
        Some((given, res)) => {
            let resources = res.map(|u| {
                let mut r = lists::default_resources();
                r.url = u;
                r.sha256 = None;
                r
            });
            (lists::given_lists(&given), resources)
        }
    };
    let credits = shield::credits(&lists, resources.as_ref());
    let config = fb_adblock::Config {
        cache: profile.join(names::ADBLOCK_FOLDER),
        lists,
        resources,
        refresh: fb_adblock::worker::REFRESH,
        https_only,
    };
    (config, credits)
}

/// Starts the ad blocker's thread; its updates come to the window's thread.
fn start_adblock(config: fb_adblock::Config) -> Option<fb_adblock::Worker> {
    let started = fb_adblock::worker::start(config, |u| {
        let _ = slint::invoke_from_event_loop(move || {
            with_app(move |c| {
                c.shell.adblock_update(u);
                c.sync();
            })
        });
    });
    match started {
        Ok(w) => Some(w),
        Err(e) => {
            log::warn!("the ad blocker's thread could not start: {e}");
            None
        }
    }
}

/// Makes the downloads folder once, at the start, on a worker of its own: a folder on a slow or offline share never
/// holds up the window. A download that comes before it is made makes it then (`Shell::begin_download`).
fn make_folder_on_worker(folder: std::path::PathBuf) {
    let spawned = std::thread::Builder::new()
        .name("fb-downloads-folder".into())
        .spawn(move || {
            if let Err(e) = std::fs::create_dir_all(&folder) {
                log::warn!("the downloads folder could not be made: {e}");
            }
        });
    if let Err(e) = spawned {
        log::warn!("the downloads folder: no worker: {e}");
    }
}

/// Ctrl is held down now (the physical key, wherever the keyboard is: the page's process gets the key
/// messages, so this thread's own key state would be stale).
pub(crate) fn ctrl_held() -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    // SAFETY: a plain query of the keyboard's state.
    let state = unsafe { GetAsyncKeyState(i32::from(keymap::vk::CONTROL as u16)) };
    state < 0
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
    fb_win::diag::step("window");
    let real_focus = set_window_mode(hwnd, args);
    if args.standby {
        crate::standby::hide(hwnd);
    }
    // The app icon in the title bar, Alt+Tab and the taskbar (again on every DPI change, `wire_winit_events`).
    fb_win::window_icon::set(hwnd);

    // The engine's events are queued to the UI thread; they never run inside a WebView2 callback.
    let sink: Sink = Arc::new(|e: WebEvent| {
        let _ = slint::invoke_from_event_loop(move || with_app(move |c| c.on_event(e)));
    });
    // Downloads go to the person's Downloads folder; a test's only ever to its own profile (never a fallback).
    let downloads_folder = downloads::downloads_folder_for(e2e, profile, paths::downloads_folder);
    match &downloads_folder {
        Some(folder) => make_folder_on_worker(folder.clone()),
        None => log::warn!("no Downloads folder: downloads are refused"),
    }
    // The RAM tool's and the sleep tests' flags (e2e on a profile of its own only).
    if args.ram_flags_ignored() {
        log::warn!(
            "--sleep-after-ms, --discard-after-ms, --engine-switch-off and --ram-baseline work only with --e2e and --user-data-dir: ignored"
        );
    }
    let ram = args.ram_flags();
    let switches_off = ram
        .as_ref()
        .map(|r| r.switches_off.clone())
        .unwrap_or_default();
    let host = WebHost::new(HostConfig {
        parent: hwnd,
        data_dir: paths::webview_dir(profile),
        download_dir: downloads_folder.clone(),
        sink,
        runtime: Arc::new(installed_runtime),
        browser_args: fb_web::switches::browser_args(&switches_off),
        low_memory_hidden: !ram.as_ref().is_some_and(|r| r.baseline),
    });
    let hook = if e2e {
        Some(e2e::Hook::new(profile).map_err(|err| format!("the e2e folder: {err}"))?)
    } else {
        None
    };
    let sleep = sleep_settings::config(&profile.join(names::SETTINGS_FILE), ram.as_ref());
    log::info!(
        "tab sleeping: {} (level 1 after {:?}, level 2 after {:?}, pinned awake: {}); engine switches: {}",
        if sleep.on { "on" } else { "off" },
        sleep.suspend_after,
        sleep.discard_after,
        sleep.pinned_awake,
        if switches_off.is_empty() {
            "all".to_string()
        } else {
            format!("without {}", switches_off.join(", "))
        },
    );
    let start = start_page::read(&profile.join(names::SETTINGS_FILE));
    let float_real = !args.e2e || fb_win::window_park::on_test_desktop();
    let mut shell = Shell::new(Box::new(host), downloads_folder)
        .with_sleep(sleep)
        .with_start_page(start)
        .with_zoom(site_zoom::SiteZoom::from_value(
            &settings_file::read(&profile.join(names::SETTINGS_FILE)).get(site_zoom::SETTINGS_KEY),
        ))
        .with_owed(&settings_file::read(&profile.join(names::SETTINGS_FILE)).get(shell::OWED_KEY))
        .with_blank_ahead(!(args.e2e && args.e2e_no_view_ahead));
    // The theme the profile chose, told to the engine before its first view.
    let theme_ui = theme_glue::ThemeUi::new(profile, args.e2e);
    let tint_ground = {
        let l = theme_ui.look();
        tab_colour::Ground::of(&l.palette, l.dark)
    };
    shell.set_page_look(theme_glue::page_look(&theme_ui.look()));
    shell.set_float_real(float_real);
    if args.probe_flags_ignored() {
        log::warn!(
            "--load-extension and --ext-popup work only with --e2e and --user-data-dir: ignored"
        );
    }
    if let Some((folder, popup)) = args.probe_extension() {
        shell = shell.with_extension(ext_plan(folder, popup));
    }
    fb_win::diag::step("shell");
    let (exts, ext_worker) = start_extensions(args, profile);
    fb_win::diag::step("extensions");
    // The store's pages (PR 11): on whenever install by store id is (its endpoint), the e2e's fake site in a test.
    // Under `--e2e` only the fake site counts: with no site flag there is no home and no detail page, so a run
    // never opens the real store.
    let store_site = args.store_endpoint().map(|_| {
        if args.e2e {
            crate::shell::StoreSite::test(args.store_site())
        } else {
            crate::shell::StoreSite::real()
        }
    });
    // The page offers "Get extensions" (and names store links) only where there is a store to open.
    app.set_ext_store_on(store_site.as_ref().is_some_and(|s| s.home.is_some()));
    shell = shell
        .with_extensions(exts)
        .with_store(store_site)
        .with_local_tools(args.local_tools());
    // The new tab is a web page served from the exe's own files (look N1). Without its files on disk the Slint page
    // is used, as before.
    if args.web_ntp() {
        match ntp_page::ready_assets(profile) {
            Ok(folder) => shell.serve_ntp(&folder),
            Err(e) => log::warn!("the new tab page's files could not be written: {e}"),
        }
    }
    fb_win::diag::step("ntp_files");
    shell.take_keys();
    // The ad blocker: its switches as saved (a small capped file), its credits for the About section, and the
    // filter and scripts the engine asks (before the first view). Its thread starts once the controller exists.
    if args.filter_flags_ignored() {
        log::warn!(
            "--filter-list, --filter-resources and --no-request-filter work only with --e2e and --user-data-dir: ignored"
        );
    }
    let (adblock_config, credits) = adblock_config(args, profile);
    let switches = fb_adblock::worker::read_switches(&adblock_config.cache);
    app.set_shield_credits(slint::ModelRc::new(slint::VecModel::from(
        credits
            .iter()
            .map(|c| slint::SharedString::from(c.as_str()))
            .collect::<Vec<_>>(),
    )));
    app.set_shield_notice(shield::ENGINE_NOTICE.into());
    app.set_shield_about(shield::about_line(env!("CARGO_PKG_VERSION")).into());
    shell = shell.with_shield(shield::Shield::new(switches, credits));
    // Camera and microphone "in use" (look G4): Windows' consent store, read only while a tab holds a grant. Never
    // under `--e2e` (a test must not depend on what this PC's camera is doing).
    #[cfg(windows)]
    if !args.e2e {
        shell.set_capture_source(Box::new(fb_win::capture_use::RegistryCapture));
    }
    // The e2e's perf baseline (`--no-request-filter`): no request filter and no page script at all.
    if args.request_filter_off() {
        log::info!("e2e: the ad blocker's request filter is not set");
    } else {
        shell.take_requests();
    }
    fb_win::diag::step("adblock");
    let store = Arc::new(SessionStore::new(
        profile.join(names::SESSION_FILE),
        SAVE_DELAY,
    ));
    let window_store = Arc::new(WindowStateStore::new(
        profile.join(names::WINDOW_FILE),
        SAVE_DELAY,
    ));
    // The records' own thread opens `browser.db` (the window never waits on the file).
    let db = Arc::new(Db::open(profile.join(names::DB_FILE)));
    let (marker, unclean) = crash::Marker::begin(profile, e2e || args.standby);
    let marker = Arc::new(marker);
    let session_end = watch_session_end(&store, &window_store, &db, &marker);
    fb_win::diag::step("stores");
    tab_colour::remove_leftover(profile);
    let saved = store.load();
    let others = saved.others.clone();
    let url = args.url.as_deref().and_then(args::given_url);
    // After a bad end the start waits on one blank tab and the card (an address given at the start skips it).
    let crash_ask = (url.is_none() && crash::should_ask(unclean, &saved))
        .then(|| crash_glue::CrashAsk::new(saved.clone()));
    // Before the first layout: a restored split's panes are sized by it.
    shell.set_ui_scale(app.window().scale_factor());
    if args.standby {
        shell.stand_by();
    }
    fb_win::diag::step("session");
    let area = page_rect(app);
    fb_win::diag::step("layout");
    if crash_ask.is_some() {
        log::info!("the last run ended badly: the restore card is up");
        shell.restore(&Session::default(), None, area);
    } else {
        shell.restore(&saved, url.as_deref(), area);
    }
    fb_win::diag::step("restored");
    // The first start (look H4): the setup page opens in its own tab, over the page area.
    if !args.standby
        && ((args.setup && !e2e)
            || setup_glue::needed(
                &settings_file::read(&profile.join(names::SETTINGS_FILE)),
                e2e,
            ))
    {
        log::info!("first start: the setup page opens");
        let _ = shell.open_setup();
    }
    log::info!(
        "{} tabs restored, {} open now",
        saved.tabs.len(),
        shell.tabs().len()
    );
    // Both settable keys are read first, together: the terminal's settings below see the quick message key.
    let win = WinUi::new(app, hwnd, profile, e2e, Arc::clone(&window_store));
    let agents = agents_glue::AgentList::default();
    agents.show_in(app, shell.selected(), false);
    let ctl = Rc::new(RefCell::new(Ctl {
        win,
        agents,
        args: args.clone(),
        profile: profile.to_path_buf(),
        opening: 0,
        handing: Vec::new(),
        closing: std::collections::BTreeSet::new(),
        close_waits: false,
        syncing_all: false,
        e2e_window: MAIN_WINDOW,
        win_id: MAIN_WINDOW,
        parked: BTreeMap::new(),
        shell,
        hook,
        e2e,
        real_focus,
        e2e_motion: args.e2e && args.e2e_motion,
        os_keys: Vec::new(),
        icons: HashMap::new(),
        site_icons: site_icons::SiteIcons::new(site_icons::MAX),
        site_icons_gen: 0,
        icon_store: fb_store::IconStore::open(profile.join(fb_store::icons::FILE), |list| {
            let _ = slint::invoke_from_event_loop(move || with_app(|c| c.icons_loaded(list)));
        }),
        saved_icons: HashMap::new(),
        zoom_file: Default::default(),
        owed_file: Default::default(),
        saved_marks: Default::default(),
        tint_prefs: tab_colour::Prefs::from_value(
            &settings_file::read(&profile.join(names::SETTINGS_FILE)).get(tab_colour::SETTINGS_KEY),
        ),
        tint_cache: tab_colour::Cache::default(),
        tint_ground,
        tint_seen: HashMap::new(),
        tint_file: profile.join(names::SETTINGS_FILE),
        local: Default::default(),
        cmd_done: 0,
        store,
        saved: None,
        crash: crash_ask,
        marker,
        standby: args.standby.then(|| crate::standby::Standby {
            others: others.clone(),
        }),
        stay_ready: crate::standby::enabled(profile),
        quit_wanted: false,
        ending: false,
        db,
        launched: Vec::new(),
        default_browser: None,
        default_failed: false,
        snapshot: serde_json::Value::Null,
        adblock: None,
        ntp: ntp_glue::NtpGlue::new(profile, e2e),
        chat: chat_glue::ChatUi::new(profile, e2e),
        theme: theme_ui,
        helper: helper_host::Host::new(profile),
        prompts: quick_prompts::Prompts::new(profile),
        ext_worker,
        ext_icons: HashMap::new(),
        tab_effect: tab_slide::enabled_from(
            &settings_file::read(&profile.join(names::SETTINGS_FILE)).get(tab_slide::SETTINGS_KEY),
        ),
        tiles_on: settings_file::read(&profile.join(names::SETTINGS_FILE))
            .get(tiles_glue::SETTINGS_KEY)
            .as_bool()
            .unwrap_or(true),
        tab_effect_file: profile.join(names::SETTINGS_FILE),
    }));
    CTL.with(|c| *c.borrow_mut() = Some(Rc::clone(&ctl)));
    quick_key_glue::install(hwnd);
    if !fb_win::keys_home::install(hwnd) {
        log::warn!("the keys will not go back to the page: the window's listener could not be set");
    }
    ctl.borrow_mut().shell.set_window_handle(hwnd);
    // Its updates go through the controller, so the thread starts once the controller is there.
    ctl.borrow_mut().adblock = start_adblock(adblock_config);
    ctl.borrow_mut().save_mapped_theme();
    // The other windows of the last run come back, unless the restore card asks first. Before the first sync:
    // nothing is saved until they are all there.
    if !args.standby && !ctl.borrow().crash_pending() {
        ctl.borrow_mut().restore_windows(&others);
    }
    fb_win::diag::step("controller");
    ctl.borrow_mut().sync();
    ctl.borrow().sync_prompts_page(true);
    drop(quick_attach::empty_pictures(profile));
    fb_win::diag::step("synced");

    let timers = start_timers(e2e);
    let server = serve_hand_off(instance);
    Ok(Live {
        _timers: timers,
        server,
        _session_end: session_end,
    })
}

/// The window's mode for this run: parked and unfocusable under `--e2e`, parked but taking the keys under
/// `--e2e-focus` on a hidden desktop, or the normal window (resize edges, dark frame). Its app id is set in all
/// three. True when the window takes the keys for real.
pub(crate) fn set_window_mode(hwnd: isize, args: &Args) -> bool {
    let e2e = args.e2e;
    // `--e2e-focus` (PR 16): the window takes the keys as in a normal run, but only on a desktop the person does
    // not see (the e2e's hidden desktop, told by its name). Anywhere else (the person's desktop, a locked screen) the
    // flag is refused.
    let focus_mode = args.focus_mode() && {
        let hidden = window_park::on_test_desktop();
        if !hidden {
            log::warn!("--e2e-focus works only on a hidden desktop: refused");
        }
        hidden
    };
    if focus_mode {
        window_park::park(hwnd);
        window_park::activate(hwnd);
        log::info!("e2e: the window takes the keys for real (a hidden desktop)");
    } else if e2e {
        window_park::make_unfocusable(hwnd);
        window_park::park(hwnd);
    } else {
        resize_edges::install(hwnd);
        look::follow_frame(hwnd);
    }
    if !fb_win::dwm::set_opaque(hwnd) {
        log::warn!(
            "the window could not be made opaque: it may show what is under it for an instant"
        );
    }
    if let Err(e) = window_app_id::set(
        hwnd,
        &names::aumid_for_profile(args.user_data_dir.as_deref()),
    ) {
        log::warn!("the window's app id: {e}");
    }
    !e2e || focus_mode
}

/// A log-off or a shutdown flushes both stores and the records on the watch's own thread (Windows ends the app
/// right after): the last save of the session and the window is on the disk, not still in its delay. None (and
/// a warning) when the watch could not start.
fn watch_session_end(
    store: &Arc<SessionStore>,
    window_store: &Arc<WindowStateStore>,
    db: &Arc<Db>,
    marker: &Arc<crash::Marker>,
) -> Option<SessionEndWatch> {
    let (store, window_store, db) = (Arc::clone(store), Arc::clone(window_store), Arc::clone(db));
    let marker = Arc::clone(marker);
    let watch = SessionEndWatch::start(move || {
        crate::standby::session_ends();
        store.flush();
        window_store.flush();
        // Known limit (accepted): this runs on the watch's thread, so records the window has not handed to
        // the store's thread yet are not in this flush: those queued since its last event (at most one
        // event's worth) and a title still waiting for its gap (`library::TITLE_GAP_MS`). Handing them over
        // would mean waiting on the window's thread while Windows is ending the session; losing the last
        // event's visit is the smaller cost.
        db.flush(Duration::from_secs(2));
        settings_writer::flush_within(settings_writer::CLOSE_WITHIN);
        marker.clear();
        log::info!("the Windows session ends: saved");
    });
    match watch {
        Ok(w) => Some(w),
        Err(e) => {
            log::warn!("no session-end watch: {e}");
            None
        }
    }
}

/// The pipe a second launch hands its address to: it opens as a new tab in this window. None (and a warning)
/// when the pipe could not be made.
fn serve_hand_off(
    instance: &single_instance::InstanceNames,
) -> Option<single_instance::PipeServer> {
    let server = single_instance::serve(instance, |h: Handoff| {
        let a = Args::parse(h.args.into_iter().skip(1));
        let url = a.url.as_deref().and_then(args::given_url);
        let _ = slint::invoke_from_event_loop(move || {
            with_app(move |c| {
                if !a.end_standby {
                    c.handed_off(url);
                } else if c.standby.is_some() {
                    log::info!("standby: asked to end");
                    c.shut_down();
                }
            })
        });
    });
    match server {
        Ok(s) => Some(s),
        Err(e) => {
            log::warn!("the hand-off pipe: {e}");
            None
        }
    }
}

/// The window's timers, held for the run: the window's place (four times a second), the fast tick (`Shell::tick`,
/// popup focus, the end of a Ctrl+Tab walk) and, under `--e2e`, the hook's quit, script and command watch.
fn start_timers(e2e: bool) -> Vec<slint::Timer> {
    let mut timers = Vec::new();
    // The window's place on the screen, looked at four times a second: a move tells the engine, so the
    // popups it draws itself (a select's list) open at the right place. Its size and mode are saved then too.
    let moved = slint::Timer::default();
    {
        moved.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(250),
            || with_app(Ctl::windows_moved),
        );
    }
    timers.push(moved);
    // "Switch with the sun": looked at once a minute whether the sun has set or risen (a no-op unless the switch is on).
    let sun = slint::Timer::default();
    sun.start(slint::TimerMode::Repeated, Duration::from_secs(60), || {
        with_app(|c| c.sun_tick())
    });
    timers.push(sun);
    // The day's backup of the records (docs/installer.md). The e2e asks for its own.
    if !e2e {
        slint::Timer::single_shot(BACKUP_AFTER, || with_app(|c| c.backup_daily()));
        let backup = slint::Timer::default();
        backup.start(slint::TimerMode::Repeated, BACKUP_EVERY, || {
            with_app(|c| c.backup_daily())
        });
        timers.push(backup);
    }
    // The still of a page under a menu may never come (a hung page), nor the engine's answer for an
    // extension: looked at every 50 ms (`Shell::tick`), so the page is hidden within the capture's time-out. Outside the e2e, the end of a Ctrl+Tab walk is Ctrl let go.
    let fast = slint::Timer::default();
    fast.start(
        slint::TimerMode::Repeated,
        Duration::from_millis(50),
        move || {
            fb_win::diag::beat();
            with_app(move |c| {
                let _span = fb_win::diag::span("tick");
                if c.standby.is_some() {
                    c.shell.standby_tick(Instant::now());
                    return;
                }
                // The browsing helper's actions (PR 24): waits look again, jobs past their time end.
                c.helper_tick();
                c.each_window(Ctl::window_ticks);
                let changed = c.shell.tick(Instant::now());
                c.local_tick();
                c.each_window(move |c| {
                    if changed {
                        c.sync();
                    } else if let Some(app) = c.win.app.upgrade() {
                        // The click guard follows the phase, and the page area as the window moves.
                        c.sync_click_guard(&app);
                    }
                });
                c.each_window(move |c| c.window_after_tick(e2e));
                c.log_stuck();
            })
        },
    );
    timers.push(fast);
    // The e2e hook's quit request, looked for every 50 ms (e2e only).
    if e2e {
        let quit_watch = slint::Timer::default();
        quit_watch.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(50),
            || {
                with_app(|c| {
                    c.select_e2e_window();
                    if c.hook.as_ref().is_some_and(e2e::Hook::quit_asked) {
                        log::info!("e2e: quit asked");
                        c.shut_down();
                        return;
                    }
                    if let Some(ask) = c.hook.as_ref().and_then(e2e::Hook::take_script) {
                        if ask.chat {
                            c.shell.run_chat_script(ask.id, &ask.js);
                        } else {
                            c.shell.run_script(ask.popup, ask.id, &ask.js);
                        }
                        c.write_state();
                    }
                    match c.hook.as_ref().and_then(e2e::Hook::take_cmd) {
                        Some(Ok((id, cmd))) => c.run_cmd(id, cmd),
                        Some(Err(Some(id))) => {
                            c.cmd_done = id;
                            c.write_state();
                        }
                        Some(Err(None)) | None => {}
                    }
                })
            },
        );
        timers.push(quit_watch);
    }
    timers
}

impl Ctl {
    /// What the fast tick does for each window.
    fn window_ticks(&mut self) {
        // The corner card: its place, its time, a click on the page.
        self.card_tick();
        // The quick bar's window, made ahead.
        self.quick_win_tick();
        self.omni_window_tick();
        self.dl_popup_tick();
        self.full_edge_tick();
        // The restore card is the first window's.
        if self.win_id == MAIN_WINDOW {
            self.crash_win_tick();
        }
        self.switcher_tick();
        self.dock_drag_tick();
        self.menu_window_tick();
        self.quick_dot_tick();
        self.stamp_bar();
        self.ntp_tick();
        self.chat_tick();
    }

    fn window_after_tick(&mut self, e2e: bool) {
        self.keys_came_unsaid();
        // A toolbar popup that just showed takes the keys (PR 17: it opens hidden until its size is known).
        if self.shell.take_popup_focus() {
            self.apply(vec![UiAct::FocusPopup]);
        }
        // The tooltip's window does not follow the main window: a move the window's events did not tell
        // (PR 23) ends it too. So does another app in front: while the page holds the keys, the window's
        // own `Focused(false)` came long before, so an Alt+Tab tells it nothing.
        if self.win.tip_window.as_ref().is_some_and(|t| {
            t.owner_moved(self.win.hwnd)
                || !tip_window::may_show(e2e, self.win.hwnd, tip_window::foreground_root())
        }) {
            self.hide_tip();
        }
        if !e2e && self.shell.walking() && !ctrl_held() {
            self.shell.ctrl_released();
            self.sync();
        }
    }

    /// A window that moved tells the engine (the popups it draws itself open at the right place); every window's
    /// size and mode are looked at.
    fn windows_moved(&mut self) {
        if self.standby.is_some() {
            return;
        }
        self.each_window(|c| {
            let Some(app) = c.win.app.upgrade() else {
                return;
            };
            let now = app.window().position();
            if c.win.moved_to.replace(now).is_some_and(|last| last != now) {
                // A moved window closes its popup: the frame goes at once with it.
                c.shell.parent_moved();
                c.sync();
            }
            c.observe_window();
        });
    }

    /// The last run's windows beside the front one come back, one each.
    pub(crate) fn restore_windows(&mut self, others: &[SavedWindow]) {
        for saved in others {
            let id = self.shell.new_window(false);
            self.shell.hold_saved(id, saved);
            let Some(id) = id else {
                continue;
            };
            let saved = saved.clone();
            let place = saved.place;
            self.open_window(
                id,
                place,
                Box::new(move |c, id| {
                    let Some(app) = c.win.app.upgrade() else {
                        return;
                    };
                    c.shell.restore_window(&saved, page_rect(&app));
                    if c.shell.active().is_none() {
                        c.close_window_now(id);
                        return;
                    }
                    c.sync();
                    // The window used last last time stays in front.
                    c.front_window(MAIN_WINDOW);
                }),
            );
        }
    }
}
