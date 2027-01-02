//! fb-e2e: the headless end-to-end runner (the pattern of Flare's `tools/e2e`, written new).
//!
//! `fb-e2e --exe <path>\FlareBrowser.exe [--list] [--keep] [--real-ext <crx, zip or folder>] [--shots <folder>]`
//! `[--old-exe <path>] [--store-id <id>] [filter ...]`
//!
//! `--old-exe` is an older build that `ext-upgrade-popup` installs with first (default: `--exe`); `--store-id` makes
//! it install that extension from the real Chrome Web Store (network, by hand only) instead of the probe fixture.
//! Scenarios that need the window to take the keys for real (`ext-popup-focus`) run only on a hidden desktop:
//! `tools/e2e/hidden.ps1` runs the whole runner there, and the app gets `--e2e-focus`.
//!
//! Each scenario starts the app with `--e2e` and a throwaway `--user-data-dir`, inside a Job Object of
//! the runner's with kill-on-close, and talks to it through the e2e hook folder (`<profile>\e2e\`: the
//! app writes `state.json`, the runner creates `quit`, `script.json` and `cmd.json`). Test pages come from a tiny HTTP server on
//! 127.0.0.1. The app's window is parked off-screen and unfocusable; a scenario fails if it is not.
//! Processes are found and ended by job and PID only, never by name (build rule 4).

mod adblock;
mod address_fill;
mod agent_tabs;
mod agents;
mod chat;
mod downloads;
mod ext;
mod ext_install;
mod ext_window;
mod frames;
mod glance;
mod import;
mod installer;
mod layout;
mod links;
mod local;
mod media;
mod newtab_preload;
mod newtab_smooth;
mod newtab_url;
mod omni;
mod page_full;
mod page_ground;
mod page_video;
mod pages;
mod pages_nav;
mod permission_icon;
mod popup_size;
mod popup_window;
mod private;
mod quick;
mod quick_attach;
mod quick_flicker;
mod quick_keys;
mod quit;
mod rooms;
mod server;
mod session;
mod settings_cog;
mod shots;
mod site_data;
mod sleep;
mod split;
mod store;
mod tab_perf;
mod tab_spam;
mod tabs;
mod term;
mod term_ready;
mod tiles;
mod tips;
mod toolbar_pins;
mod windows;
mod zoom;

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitCode};
use std::time::{Duration, Instant};

use fb_win::job::Job;
// Is the process still running? (By PID; one copy for every test, audit 2026-12-07 finding 31.)
use fb_win::test_proc::alive as pid_alive;
use serde_json::Value;

use fb_win::names::{
    E2E_CMD_FILE as CMD_FILE, E2E_QUIT_FILE as QUIT_FILE, E2E_SCRIPT_FILE as SCRIPT_FILE,
    E2E_STATE_FILE as STATE_FILE,
};
/// The title of the boot page.
const BOOT_TITLE: &str = "fb-e2e boot";
/// The largest state file read.
const STATE_MAX: u64 = 32 * 1024 * 1024;

struct Opts {
    exe: PathBuf,
    keep: bool,
    list: bool,
    real_ext: Option<PathBuf>,
    shots: Option<PathBuf>,
    old_exe: Option<PathBuf>,
    store_id: Option<String>,
    filters: Vec<String>,
}

fn parse() -> Result<Opts, String> {
    let mut exe = None;
    let (mut keep, mut list, mut filters) = (false, false, Vec::new());
    let mut real_ext = None;
    let mut shots = None;
    let (mut old_exe, mut store_id) = (None, None);
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "--exe" => exe = it.next().map(PathBuf::from),
            "--keep" => keep = true,
            "--list" => list = true,
            "--real-ext" => real_ext = it.next().map(PathBuf::from),
            "--old-exe" => old_exe = it.next().map(PathBuf::from),
            "--store-id" => store_id = it.next(),
            "--shots" => match it.next() {
                Some(dir) if !dir.starts_with('-') => shots = Some(PathBuf::from(dir)),
                _ => return Err("--shots needs a folder".to_string()),
            },
            f if f.starts_with('-') => return Err(format!("unknown flag {f}")),
            f => filters.push(f.to_string()),
        }
    }
    let exe = match (exe, list) {
        (Some(e), _) => e,
        (None, true) => PathBuf::new(),
        (None, false) => return Err("--exe <path to FlareBrowser.exe> is needed".into()),
    };
    Ok(Opts {
        exe,
        keep,
        list,
        real_ext,
        shots,
        old_exe,
        store_id,
        filters,
    })
}

type Scenario = fn(&Ctx) -> Result<(), String>;

/// What a scenario needs beyond the exe and the test server.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Needs {
    Nothing,
    /// A real extension given with `--real-ext` (never in CI: it is fetched by hand, never committed).
    RealExt,
    /// A desktop the person does not see: the window takes the keys for real (`tools/e2e/hidden.ps1`, PR 16).
    HiddenDesktop,
    /// A measurement, not a check: only when its name is given.
    ByName,
}

const SCENARIOS: &[(&str, Scenario, Needs)] = &[
    ("boot", boot, Needs::Nothing),
    ("tab-perf", tab_perf::perf, Needs::ByName),
    ("hidden-page-probe", agent_tabs::probe, Needs::ByName),
    ("agent-tab-keys", agent_tabs::keys, Needs::HiddenDesktop),
    ("agent-tabs", agent_tabs::tabs_of_their_own, Needs::Nothing),
    ("tab-spam", tab_spam::spam, Needs::ByName),
    ("newtab-smooth", newtab_smooth::smooth, Needs::Nothing),
    (
        "newtab-close-fast",
        newtab_smooth::close_fast,
        Needs::Nothing,
    ),
    (
        "newtab-close-sleeping",
        newtab_smooth::close_sleeping,
        Needs::Nothing,
    ),
    ("newtab-preload", newtab_preload::preload, Needs::Nothing),
    (
        "newtab-own-ahead",
        newtab_preload::own_ahead,
        Needs::Nothing,
    ),
    ("newtab-time", newtab_preload::time, Needs::ByName),
    (
        "newtab-preload-focus",
        newtab_preload::focus,
        Needs::HiddenDesktop,
    ),
    ("reap", reap, Needs::Nothing),
    ("fail-exit", fail_exit, Needs::Nothing),
    ("ext-content-script", ext::content_script, Needs::Nothing),
    ("ext-service-worker", ext::service_worker, Needs::Nothing),
    ("ext-popup", ext::popup, Needs::Nothing),
    ("ext-tabs-api", ext::tabs_api, Needs::Nothing),
    ("ext-persist", ext::persist, Needs::Nothing),
    ("ext-real", ext::real, Needs::RealExt),
    (
        "ext-install-folder",
        ext_install::install_folder,
        Needs::Nothing,
    ),
    ("ext-install-crx", ext_install::install_crx, Needs::Nothing),
    (
        "ext-install-store",
        ext_install::install_store,
        Needs::Nothing,
    ),
    (
        "ext-store-button",
        ext_install::store_button,
        Needs::Nothing,
    ),
    (
        "ext-disable-restart",
        ext_install::disable_restart,
        Needs::Nothing,
    ),
    ("ext-remove", ext_install::remove, Needs::Nothing),
    (
        "ext-action-popup",
        ext_install::action_popup,
        Needs::Nothing,
    ),
    (
        "ext-upgrade-popup",
        ext_install::upgrade_popup,
        Needs::Nothing,
    ),
    ("ext-popup-size", popup_size::popup_size, Needs::Nothing),
    ("ext-window", ext_window::window, Needs::Nothing),
    ("ext-window-woken", ext_window::woken, Needs::Nothing),
    ("ext-window-focus", ext_window::focus, Needs::HiddenDesktop),
    ("ext-window-real", ext_window::real, Needs::ByName),
    (
        "ext-popup-focus",
        ext_install::popup_focus,
        Needs::HiddenDesktop,
    ),
    (
        "first-page-back",
        newtab_url::first_page_back,
        Needs::Nothing,
    ),
    ("pages-tabs", pages_nav::tabs_scenario, Needs::Nothing),
    ("favicon-sharp", pages_nav::favicon_sharp, Needs::Nothing),
    (
        "newtab-no-stale-page",
        pages_nav::new_tab_stale,
        Needs::Nothing,
    ),
    (
        "ext-options-reinstall",
        ext_install::options_reinstall,
        Needs::Nothing,
    ),
    (
        "tabs-open-switch-close",
        tabs::open_switch_close,
        Needs::Nothing,
    ),
    ("tabs-nav", tabs::navigate, Needs::Nothing),
    ("omni-bar", omni::bar, Needs::Nothing),
    ("omni-window", omni::window, Needs::Nothing),
    ("omni-recents", omni::recents, Needs::Nothing),
    ("address-autofill", address_fill::dark, Needs::Nothing),
    (
        "address-autofill-light",
        address_fill::light,
        Needs::Nothing,
    ),
    ("glance", glance::dark, Needs::Nothing),
    ("glance-light", glance::light, Needs::Nothing),
    ("glance-pinned", glance::pinned, Needs::Nothing),
    ("links-behind", links::behind, Needs::Nothing),
    ("zoom-site", zoom::dark, Needs::Nothing),
    ("zoom-site-light", zoom::light, Needs::Nothing),
    ("zoom-keys", zoom::keys, Needs::HiddenDesktop),
    ("full-new-tab", zoom::new_tab, Needs::HiddenDesktop),
    ("full-browser", zoom::browser, Needs::Nothing),
    ("page-full", page_full::full, Needs::Nothing),
    ("page-ground", page_ground::ground_of_pages, Needs::Nothing),
    ("page-video", page_video::video, Needs::Nothing),
    ("media-none", media::none, Needs::Nothing),
    ("media-card", media::card, Needs::Nothing),
    ("media-card-light", media::card_light, Needs::Nothing),
    ("media-float-dry", media::float_dry, Needs::Nothing),
    ("media-float", media::float, Needs::HiddenDesktop),
    (
        "media-float-click",
        media::float_click,
        Needs::HiddenDesktop,
    ),
    ("page-full-esc", page_full::escape, Needs::HiddenDesktop),
    ("page-full-keys", page_full::keys, Needs::HiddenDesktop),
    ("window-back-keys", page_full::back, Needs::HiddenDesktop),
    ("permission-icon", permission_icon::dark, Needs::Nothing),
    ("local-chip", local::chip, Needs::Nothing),
    ("local-chip-light", local::chip_light, Needs::Nothing),
    ("local-chip-focus", local::chip_focus, Needs::HiddenDesktop),
    ("local-sleep", local::sleep, Needs::Nothing),
    ("local-wait", local::wait, Needs::Nothing),
    ("local-errors", local::errors, Needs::Nothing),
    ("local-errors-light", local::errors_light, Needs::Nothing),
    ("local-bridge", local::bridge, Needs::Nothing),
    ("local-send", local::send, Needs::Nothing),
    ("local-send-server", local::send_server, Needs::Nothing),
    ("local-send-fails", local::send_fails, Needs::Nothing),
    ("local-send-waits", local::send_waits, Needs::Nothing),
    ("local-send-coming", local::send_coming, Needs::Nothing),
    ("local-link", local::link, Needs::Nothing),
    ("site-card", site_data::card, Needs::Nothing),
    ("site-card-light", site_data::card_light, Needs::Nothing),
    ("site-forget", site_data::forget, Needs::Nothing),
    ("clear-data", site_data::clear_data, Needs::Nothing),
    ("clear-data-asleep", site_data::clear_asleep, Needs::Nothing),
    (
        "permission-icon-light",
        permission_icon::light,
        Needs::Nothing,
    ),
    ("sidebar-newtab", tabs::new_tab_row, Needs::Nothing),
    ("newtab-links", newtab_url::links, Needs::Nothing),
    ("newtab-url", newtab_url::set_and_use, Needs::Nothing),
    ("newtab-url-fast", newtab_smooth::url_fast, Needs::Nothing),
    (
        "newtab-first-paint",
        newtab_url::shows_at_first_paint,
        Needs::Nothing,
    ),
    (
        "newtab-url-focus",
        newtab_url::keeps_the_keys,
        Needs::HiddenDesktop,
    ),
    ("backdrop-blur", quick::backdrop_blur, Needs::Nothing),
    ("quick-face-look", quick::face_look, Needs::Nothing),
    ("quick-bar", quick::bar, Needs::Nothing),
    ("quick-glow", quick::glow, Needs::Nothing),
    ("quick-flicker", quick_flicker::flicker, Needs::Nothing),
    ("quick-tone-cost", quick_flicker::cost, Needs::Nothing),
    ("chat-panel", chat::panel, Needs::Nothing),
    ("chat-walls", chat::walls, Needs::Nothing),
    ("chat-ends", chat::ends, Needs::Nothing),
    ("chat-window", chat::window, Needs::Nothing),
    ("chat-hangs", chat::hangs, Needs::Nothing),
    ("chat-secret", chat::secret, Needs::Nothing),
    ("chat-list", chat::list, Needs::Nothing),
    ("chat-quick", chat::quick_bar, Needs::Nothing),
    ("chat-quick-more", chat::quick_more, Needs::Nothing),
    ("chat-errors", chat::errors, Needs::Nothing),
    ("chat-codex", chat::codex, Needs::Nothing),
    ("chat-agy", chat::agy, Needs::Nothing),
    ("chat-attach", chat::attach, Needs::Nothing),
    ("chat-voice", chat::voice, Needs::Nothing),
    ("chat-mic", chat::mic, Needs::Nothing),
    ("chat-mic-real", chat::mic_real, Needs::ByName),
    ("chat-delete", chat::delete, Needs::Nothing),
    ("agents-list", agents::list, Needs::Nothing),
    ("agents-hookless", agents::hookless, Needs::Nothing),
    ("agents-queue", agents::queue, Needs::Nothing),
    ("agents-refused", agents::refused, Needs::Nothing),
    ("agents-restart", agents::restart, Needs::Nothing),
    ("agents-windows", agents::windows, Needs::Nothing),
    ("agents-private", agents::private, Needs::Nothing),
    ("agents-full", agents::full, Needs::Nothing),
    ("quick-send", quick::send, Needs::Nothing),
    ("quick-pick", quick::pick, Needs::Nothing),
    ("quick-pick-asks", quick::pick_asks, Needs::Nothing),
    (
        "quick-attach-selection",
        quick_attach::selection,
        Needs::Nothing,
    ),
    ("quick-attach-pick", quick_attach::pick, Needs::Nothing),
    (
        "quick-attach-focus",
        quick_attach::focus,
        Needs::HiddenDesktop,
    ),
    ("quick-attach-again", quick_attach::again, Needs::Nothing),
    ("quick-attach-ends", quick_attach::ends, Needs::Nothing),
    (
        "quick-attach-scroll-click",
        quick_attach::scroll_click,
        Needs::Nothing,
    ),
    ("quick-prompts", quick_attach::prompts, Needs::Nothing),
    ("quick-card", quick::card, Needs::Nothing),
    ("quick-card-click", quick::card_click, Needs::Nothing),
    ("quick-card-keys", quick::card_keys, Needs::HiddenDesktop),
    (
        "quick-page-keys",
        quick_keys::page_keys,
        Needs::HiddenDesktop,
    ),
    ("tabs-popup", tabs::popup, Needs::Nothing),
    ("popup-window", popup_window::run, Needs::Nothing),
    ("tabs-menu-live", tabs::menu_live, Needs::Nothing),
    ("tabs-icons-restart", tabs::icons_restart, Needs::Nothing),
    ("tabs-layout", tabs::layout, Needs::Nothing),
    ("tabs-drag-pin", tabs::drag_pin, Needs::Nothing),
    ("tabs-sidebar-slide", tabs::sidebar_slide, Needs::Nothing),
    ("toolbar-right", tabs::toolbar_right, Needs::Nothing),
    ("split-open", split::open, Needs::Nothing),
    ("split-focus", split::focus, Needs::Nothing),
    ("split-menu", split::menu_rows, Needs::Nothing),
    ("split-close", split::close, Needs::Nothing),
    ("split-restore", split::restore, Needs::Nothing),
    ("split-sleep", split::sleep, Needs::Nothing),
    ("split-pages", split::pages, Needs::Nothing),
    ("drag-split-4-sides", split::drag_sides, Needs::Nothing),
    ("drag-split-nested", split::drag_nested, Needs::Nothing),
    ("drag-split-full", split::drag_full, Needs::Nothing),
    ("drag-cancel", split::drag_cancel, Needs::Nothing),
    ("window-tear-off", windows::tear_off, Needs::Nothing),
    ("window-menu-move", windows::menu_move, Needs::Nothing),
    (
        "drag-between-windows",
        windows::between_windows,
        Needs::Nothing,
    ),
    (
        "drag-between-windows-split",
        windows::between_windows_split,
        Needs::Nothing,
    ),
    ("window-restore-two", windows::restore_two, Needs::Nothing),
    ("standby-wait", windows::standby, Needs::Nothing),
    ("standby-quit", windows::standby_quit, Needs::Nothing),
    ("rooms", rooms::rooms, Needs::Nothing),
    ("rooms-split", rooms::split, Needs::Nothing),
    ("rooms-restore", rooms::restore, Needs::Nothing),
    ("rooms-windows", rooms::windows, Needs::Nothing),
    ("rooms-helper", rooms::helper, Needs::Nothing),
    ("rooms-terminal", rooms::terminal, Needs::Nothing),
    ("tiles", tiles::tiles, Needs::Nothing),
    ("tiles-restart", tiles::restart, Needs::Nothing),
    ("tiles-drag", tiles::drag, Needs::Nothing),
    ("tiles-off", tiles::off, Needs::Nothing),
    ("tiles-icon", tiles::icon, Needs::Nothing),
    ("rooms-keys", rooms::keys, Needs::HiddenDesktop),
    ("rooms-downgrade", rooms::downgrade, Needs::ByName),
    ("private-window", private::window, Needs::Nothing),
    (
        "private-leaves-nothing",
        private::leaves_nothing,
        Needs::Nothing,
    ),
    ("private-extensions", private::extensions, Needs::Nothing),
    ("private-close-asks", private::close_asks, Needs::Nothing),
    ("private-popup", private::popup, Needs::Nothing),
    ("private-handoff", private::handoff, Needs::Nothing),
    ("private-helper", private::helper, Needs::Nothing),
    (
        "drag-reorder-unchanged",
        split::drag_reorder,
        Needs::Nothing,
    ),
    ("split-resize", split::resize, Needs::Nothing),
    ("session-restore", session::restore, Needs::Nothing),
    ("session-cookie", session::cookie, Needs::Nothing),
    ("session-kill", session::kill, Needs::Nothing),
    ("session-handoff", session::handoff, Needs::Nothing),
    ("open-url-handoff", installer::open_url, Needs::Nothing),
    ("open-local-file", installer::local_file, Needs::Nothing),
    ("backup-daily", installer::daily, Needs::Nothing),
    ("backup-forget", installer::forget, Needs::Nothing),
    ("session-lazy-20", session::lazy_twenty, Needs::Nothing),
    ("import-file", import::file, Needs::Nothing),
    ("store-history", store::history, Needs::Nothing),
    ("store-bookmark", store::bookmark, Needs::Nothing),
    ("store-suggest", store::suggest, Needs::Nothing),
    ("store-suggest-input", store::suggest_input, Needs::Nothing),
    ("downloads-save", downloads::save, Needs::Nothing),
    ("downloads-cancel", downloads::cancel, Needs::Nothing),
    ("downloads-new-tab", downloads::new_tab, Needs::Nothing),
    ("downloads-keys", downloads::keys, Needs::HiddenDesktop),
    ("downloads-popup", downloads::popup, Needs::Nothing),
    ("find-count", downloads::find, Needs::Nothing),
    ("adblock-block", adblock::block, Needs::Nothing),
    ("adblock-hide", adblock::hide, Needs::Nothing),
    ("adblock-frames", adblock::frames, Needs::Nothing),
    ("adblock-offline", adblock::offline, Needs::Nothing),
    ("adblock-perf", adblock::perf, Needs::Nothing),
    ("term-lazy", term::lazy, Needs::Nothing),
    ("term-echo", term::echo, Needs::Nothing),
    ("term-dock", term::dock, Needs::Nothing),
    ("term-detach", term::detach, Needs::Nothing),
    ("quit-close-window", quit::close_window, Needs::Nothing),
    (
        "quit-close-all-windows",
        quit::close_all_windows,
        Needs::Nothing,
    ),
    ("quit-no-wake", quit::no_wake, Needs::Nothing),
    ("term-quit", term::quit, Needs::Nothing),
    ("term-job", term::job, Needs::Nothing),
    ("term-settings", term::settings, Needs::Nothing),
    ("term-features", term::features, Needs::Nothing),
    ("term-sidebar-slide", term::sidebar_slide, Needs::Nothing),
    ("term-mouse", term::mouse, Needs::Nothing),
    ("term-close", term::close, Needs::Nothing),
    ("term-helper", term::helper, Needs::Nothing),
    ("term-acts", term::acts, Needs::Nothing),
    ("term-glow", term::glow_turn, Needs::Nothing),
    ("term-caret", term::caret_follow, Needs::Nothing),
    ("settings-cog", settings_cog::cog_page, Needs::Nothing),
    (
        "default-browser-row",
        installer::default_row,
        Needs::Nothing,
    ),
    ("settings-term-key", settings_cog::term_key, Needs::Nothing),
    (
        "settings-quick-key",
        settings_cog::quick_key_row,
        Needs::Nothing,
    ),
    ("term-plain-tabs", settings_cog::plain_tabs, Needs::Nothing),
    ("term-dock-list", settings_cog::dock_list, Needs::Nothing),
    ("toolbar-pins", toolbar_pins::pins_scenario, Needs::Nothing),
    ("sidebar-menu", toolbar_pins::sidebar_menu, Needs::Nothing),
    (
        "sidebar-key",
        toolbar_pins::sidebar_key,
        Needs::HiddenDesktop,
    ),
    (
        "foot-dock-edit",
        toolbar_pins::dock_scenario,
        Needs::Nothing,
    ),
    ("term-ai-ready", term_ready::ai_ready, Needs::Nothing),
    ("sleep-levels", sleep::levels, Needs::Nothing),
    ("sleep-download", sleep::download, Needs::Nothing),
    ("sleep-ram", sleep::ram, Needs::Nothing),
    ("page-design", pages::design, Needs::Nothing),
    ("layout-small", layout::small, Needs::Nothing),
    ("layout-fit", layout::fit, Needs::Nothing),
    ("about-slint", layout::about, Needs::Nothing),
    ("tip-no-grey", tips::no_grey, Needs::Nothing),
    ("still-late", tips::late, Needs::Nothing),
    ("still-big", tips::big, Needs::Nothing),
];

/// What a scenario has: the exe, the test server and whether to keep the profile folders.
struct Ctx {
    exe: PathBuf,
    base: String,
    /// The second test server, on 127.0.0.2: another site (the ad blocker's "ad" host). Empty when it could not
    /// start (the ad-block scenarios then fail and say so).
    ad_base: String,
    keep: bool,
    real_ext: Option<PathBuf>,
    /// Where `page-design` writes its shots (`--shots`); None: in the run's throwaway profile.
    shots: Option<PathBuf>,
    /// The older build `ext-upgrade-popup` installs with (`--old-exe`).
    old_exe: Option<PathBuf>,
    /// A real store extension for `ext-upgrade-popup` (`--store-id`, by hand only: it needs the network).
    store_id: Option<String>,
    /// The runner is on the e2e's own hidden desktop (`hidden.ps1`), told by the desktop's name.
    hidden_desktop: bool,
}

fn main() -> ExitCode {
    let opts = match parse() {
        Ok(o) => o,
        Err(e) => {
            eprintln!("fb-e2e: {e}");
            return ExitCode::from(2);
        }
    };
    let chosen: Vec<_> = SCENARIOS
        .iter()
        .filter(|(name, _, _)| {
            opts.filters.is_empty() || opts.filters.iter().any(|f| name.contains(f.as_str()))
        })
        .collect();
    if opts.list {
        for (name, _, _) in &chosen {
            println!("{name}");
        }
        return ExitCode::SUCCESS;
    }
    if !opts.exe.is_file() {
        eprintln!("fb-e2e: no exe at {}", opts.exe.display());
        return ExitCode::from(2);
    }
    let base = match server::start() {
        Ok(b) => b,
        Err(e) => {
            eprintln!("fb-e2e: the test server: {e}");
            return ExitCode::from(2);
        }
    };
    let ad_base = server::start_on("127.0.0.2").unwrap_or_else(|e| {
        eprintln!("fb-e2e: the ad host's server (127.0.0.2): {e}");
        String::new()
    });
    let ctx = Ctx {
        exe: opts.exe,
        base,
        ad_base,
        keep: opts.keep,
        real_ext: opts.real_ext,
        shots: opts.shots,
        old_exe: opts.old_exe,
        store_id: opts.store_id,
        // The same positive test as the app's: a locked screen is not a hidden desktop.
        hidden_desktop: fb_win::window_park::on_test_desktop(),
    };
    let (mut failed, mut skipped) = (0, 0);
    for (name, run, needs) in &chosen {
        if *needs == Needs::RealExt && ctx.real_ext.is_none() {
            skipped += 1;
            println!("SKIP {name}: needs --real-ext <crx, zip or folder>");
            continue;
        }
        if *needs == Needs::HiddenDesktop && !ctx.hidden_desktop {
            skipped += 1;
            println!("SKIP {name}: needs a hidden desktop (tools/e2e/hidden.ps1)");
            continue;
        }
        if *needs == Needs::ByName && !opts.filters.iter().any(|f| f == name) {
            skipped += 1;
            println!("SKIP {name}: runs only when named");
            continue;
        }
        let t0 = Instant::now();
        match run(&ctx) {
            Ok(()) => println!("PASS {name} ({} ms)", t0.elapsed().as_millis()),
            Err(e) => {
                failed += 1;
                println!("FAIL {name} ({} ms): {e}", t0.elapsed().as_millis());
            }
        }
    }
    let run = chosen.len() - skipped;
    println!(
        "{run} scenarios run: {} passed, {failed} failed, {skipped} skipped",
        run - failed
    );
    if failed == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// One run of the app: its throwaway profile, its process and the runner's job around it. Dropping it
/// ends whatever is left in the job (kill-on-close) and removes the profile unless `--keep`.
struct Run {
    profile: Option<tempfile::TempDir>,
    child: Child,
    job: Option<Job>,
    keep: bool,
    /// The last script id used.
    scripts: u64,
}

impl Run {
    fn start(ctx: &Ctx, url: &str) -> Result<Self, String> {
        Self::start_in(ctx, url, |_| Ok(()))
    }

    /// As `start`, with `prepare` run on the empty profile folder before the app starts.
    fn start_in(
        ctx: &Ctx,
        url: &str,
        prepare: impl FnOnce(&Path) -> std::io::Result<()>,
    ) -> Result<Self, String> {
        Self::start_with(ctx, url, &[], prepare)
    }

    /// As `start_in`, with more flags for the app.
    fn start_with(
        ctx: &Ctx,
        url: &str,
        flags: &[OsString],
        prepare: impl FnOnce(&Path) -> std::io::Result<()>,
    ) -> Result<Self, String> {
        let profile = tempfile::Builder::new()
            .prefix("fb-e2e-")
            .tempdir()
            .map_err(|e| format!("a profile folder: {e}"))?;
        prepare(profile.path()).map_err(|e| format!("the profile could not be prepared: {e}"))?;
        Self::start_on(ctx, url, flags, profile)
    }

    /// As `start_with`, on a profile a run before used (see `take_profile`). The old hook files are removed
    /// first, so the new run neither quits at once nor is read from the old state.
    fn start_on(
        ctx: &Ctx,
        url: &str,
        flags: &[OsString],
        profile: tempfile::TempDir,
    ) -> Result<Self, String> {
        Self::start_exe(ctx, &ctx.exe, url, flags, profile)
    }

    /// As `start_on`, with another build of the app (`--old-exe`: an older release on the same profile, PR 16).
    fn start_exe(
        ctx: &Ctx,
        exe: &Path,
        url: &str,
        flags: &[OsString],
        profile: tempfile::TempDir,
    ) -> Result<Self, String> {
        let hook = profile.path().join(fb_win::names::E2E_FOLDER);
        for name in [QUIT_FILE, STATE_FILE, SCRIPT_FILE, CMD_FILE] {
            let file = hook.join(name);
            if file.exists() {
                std::fs::remove_file(&file).map_err(|e| format!("the old {name}: {e}"))?;
            }
        }
        let job = Job::kill_on_close().map_err(|e| format!("the runner's job: {e}"))?;
        let mut command = Command::new(exe);
        // A failed scenario can then say what the tabs and views did (`frames::log_near`).
        if std::env::var_os("FB_LOG").is_none() {
            command.env("FB_LOG", "info,diag=debug");
        }
        command
            .arg("--e2e")
            .arg("--user-data-dir")
            .arg(profile.path())
            .args(flags);
        if std::env::var("FB_E2E_NO_AHEAD").is_ok_and(|v| v == "1") {
            command.arg("--e2e-no-view-ahead");
        }
        // Any scenario with the localhost tools on (`local.rs`), as in a normal run.
        let local = std::ffi::OsStr::new("--e2e-local-tools");
        if std::env::var("FB_E2E_LOCAL_TOOLS").is_ok_and(|v| v == "1")
            && !flags.iter().any(|f| f == local)
        {
            command.arg(local);
        }
        // No address: the app opens what its session holds.
        if !url.is_empty() {
            command.arg(url);
        }
        let mut child =
            spawn_suspended(&mut command).map_err(|e| format!("the app did not start: {e}"))?;
        // Started suspended, it joins the runner's job before it runs a line: its own job (made early in its `main`)
        // is then always inside the runner's, never the other way round (review of PR 19, 6).
        if let Err(e) = join_and_resume(&job, &child) {
            // Outside the job nothing would end it: it is ended here, by its own handle (so by PID).
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("the app could not join the runner's job: {e}"));
        }
        Ok(Self {
            profile: Some(profile),
            child,
            job: Some(job),
            keep: ctx.keep,
            scripts: 0,
        })
    }
}

/// Starts `command` suspended (`CREATE_SUSPENDED`): it runs once [`join_and_resume`] let it.
fn spawn_suspended(command: &mut Command) -> std::io::Result<std::process::Child> {
    use std::os::windows::process::CommandExt;
    const CREATE_SUSPENDED: u32 = 0x0000_0004;
    command.creation_flags(CREATE_SUSPENDED).spawn()
}

/// Puts the suspended `child` in `job`, then lets it run.
fn join_and_resume(job: &Job, child: &std::process::Child) -> Result<(), String> {
    job.assign(child.id()).map_err(|e| e.to_string())?;
    fb_win::job::resume_threads(child.id())
        .map(|_| ())
        .map_err(|e| format!("it could not be resumed: {e}"))
}

impl Run {
    /// Takes the profile out of an ended run, to start another run on it. Waits until nothing is left in
    /// the job, so the profile is no longer held.
    fn take_profile(&mut self) -> Result<tempfile::TempDir, String> {
        let t0 = Instant::now();
        while !self.job_pids()?.is_empty() {
            if t0.elapsed() > Duration::from_secs(15) {
                return Err("the first run's processes did not end".into());
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        self.profile.take().ok_or_else(|| "no profile".to_string())
    }

    /// Ends the app at once, by its own process handle (so by PID, never by name), as a crash would. Its
    /// own job (kill-on-close) takes its engine processes with it.
    fn kill(&mut self) -> Result<(), String> {
        self.child
            .kill()
            .map_err(|e| format!("the app could not be killed: {e}"))?;
        self.child
            .wait()
            .map_err(|e| format!("the killed app: {e}"))?;
        Ok(())
    }

    /// A second launch of the app on this run's profile with `url`, in the runner's job too. Waits up to 30 s
    /// for it to end and gives its exit code; one that does not end is killed by its own handle.
    fn second_launch(&self, ctx: &Ctx, url: &str) -> Result<Option<i32>, String> {
        self.second_launch_with(ctx, &[url])
    }

    /// As `second_launch`, with `args` as given.
    fn second_launch_with(&self, ctx: &Ctx, args: &[&str]) -> Result<Option<i32>, String> {
        // Never without this run's own profile: an empty one would be the real default profile.
        let profile = self
            .profile
            .as_ref()
            .ok_or("the second launch needs this run's profile, and it was taken")?;
        let mut command = Command::new(&ctx.exe);
        command
            .arg("--e2e")
            .arg("--user-data-dir")
            .arg(profile.path())
            .args(args);
        let mut child = spawn_suspended(&mut command)
            .map_err(|e| format!("the second launch did not start: {e}"))?;
        let joined = match &self.job {
            Some(job) => join_and_resume(job, &child),
            None => fb_win::job::resume_threads(child.id())
                .map(|_| ())
                .map_err(|e| e.to_string()),
        };
        if let Err(e) = joined {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("the second launch could not join the job: {e}"));
        }
        let t0 = Instant::now();
        while t0.elapsed() < Duration::from_secs(30) {
            if let Ok(Some(status)) = child.try_wait() {
                return Ok(status.code());
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = child.kill();
        let _ = child.wait();
        Err("the second launch did not end within 30 s".into())
    }

    fn profile(&self) -> &Path {
        self.profile.as_ref().map_or(Path::new(""), |p| p.path())
    }

    /// The app's window, from its state (PR 15's recorder).
    fn hwnd(&self) -> Result<isize, String> {
        let s = self.state().ok_or("no state")?;
        s["hwnd"]
            .as_i64()
            .and_then(|h| isize::try_from(h).ok())
            .filter(|&h| h != 0)
            .ok_or_else(|| "no window handle in the state".to_string())
    }

    fn hook(&self) -> PathBuf {
        self.profile().join(fb_win::names::E2E_FOLDER)
    }

    /// The processes alive in the runner's job now.
    fn job_pids(&self) -> Result<Vec<u32>, String> {
        self.job
            .as_ref()
            .ok_or("no job")?
            .pids()
            .map_err(|e| format!("the job's processes: {e}"))
    }

    /// The app's last written state. Its size is looked at before it is read: a state past [`STATE_MAX`] is
    /// not one the app writes.
    fn state(&self) -> Option<Value> {
        let path = self.hook().join(STATE_FILE);
        if std::fs::metadata(&path).ok()?.len() > STATE_MAX {
            return None;
        }
        let text = std::fs::read_to_string(&path).ok()?;
        serde_json::from_str(&text).ok()
    }

    /// Waits until the state says `want`, or fails with the last state seen.
    fn wait_for(
        &mut self,
        what: &str,
        within: Duration,
        want: impl Fn(&Value) -> bool,
    ) -> Result<Value, String> {
        let t0 = Instant::now();
        let mut last = None;
        while t0.elapsed() < within {
            if let Ok(Some(status)) = self.child.try_wait() {
                return Err(format!("the app ended ({status}) while waiting for {what}"));
            }
            if let Some(s) = self.state() {
                if want(&s) {
                    return Ok(s);
                }
                last = Some(s);
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        Err(format!("no {what} within {within:?}; last state: {last:?}"))
    }

    /// Has the app run `js` in the page (`popup` false) or the popup view, and gives the script's value
    /// (the engine's JSON, parsed). Ids start at 1 and count up per run.
    fn script(&mut self, popup: bool, js: &str) -> Result<Value, String> {
        self.view_script(if popup { "popup" } else { "page" }, js)
    }

    /// [`Run::script`] in a view by its name: `page`, `popup` or `chat`.
    fn view_script(&mut self, view: &str, js: &str) -> Result<Value, String> {
        self.scripts += 1;
        let id = self.scripts;
        let ask = serde_json::json!({
            "id": id,
            "view": view,
            "js": js,
        });
        // Whole, through a temporary name and a rename: the app never reads half a request.
        let tmp = self.hook().join("script.json.tmp");
        std::fs::write(&tmp, ask.to_string()).map_err(|e| format!("the script request: {e}"))?;
        // The app takes one request at a time: wait for the last one to be taken first.
        let target = self.hook().join(SCRIPT_FILE);
        let t0 = Instant::now();
        while target.exists() && t0.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(20));
        }
        std::fs::rename(&tmp, &target).map_err(|e| format!("the script request: {e}"))?;
        let key = id.to_string();
        let s = self.wait_for("a script's answer", Duration::from_secs(15), |s| {
            !s["scripts"][&key].is_null()
        })?;
        let answer = &s["scripts"][&key];
        match (answer["ok"].as_str(), answer["err"].as_str()) {
            (Some(text), _) => {
                serde_json::from_str(text).map_err(|e| format!("the script's answer {text}: {e}"))
            }
            (_, Some(e)) => Err(format!("the script failed: {e}")),
            _ => Err(format!("a strange script answer: {answer}")),
        }
    }

    /// Has the app do one thing the person would (`cmd` is the command's JSON without its id: `{"do": ...}`),
    /// through the same path as a real key or click, and waits until it is done. The answer is the state
    /// written right after it. Ids share the scripts' count.
    fn cmd(&mut self, cmd: Value) -> Result<Value, String> {
        self.scripts += 1;
        let id = self.scripts;
        let mut ask = cmd;
        ask["id"] = serde_json::json!(id);
        let what = ask["do"].as_str().unwrap_or("?").to_string();
        let tmp = self.hook().join("cmd.json.tmp");
        std::fs::write(&tmp, ask.to_string()).map_err(|e| format!("the command {what}: {e}"))?;
        let target = self.hook().join(CMD_FILE);
        let t0 = Instant::now();
        while target.exists() && t0.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(20));
        }
        std::fs::rename(&tmp, &target).map_err(|e| format!("the command {what}: {e}"))?;
        self.wait_for(
            &format!("the command {what} done"),
            Duration::from_secs(15),
            |s| s["cmd_done"].as_u64().unwrap_or(0) >= id,
        )
    }

    /// Waits for the app to end with code 0 by itself (after a close it was sent).
    fn ended(&mut self) -> Result<(), String> {
        let t0 = Instant::now();
        while t0.elapsed() < Duration::from_secs(15) {
            if let Ok(Some(status)) = self.child.try_wait() {
                return if status.success() {
                    Ok(())
                } else {
                    Err(format!("the app ended with {status}"))
                };
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let log = log_tail(&fb_win::paths::log_dir(self.profile()).join("fb.log"));
        let tail: Vec<&str> = log.lines().rev().take(8).collect();
        Err(format!(
            "the app still ran 15 s after the close; the log ends (newest first):\n{}",
            tail.join("\n")
        ))
    }

    /// A key press, as the runner names it (`ctrl+t`), through the app's key handler.
    fn key(&mut self, key: &str) -> Result<Value, String> {
        self.cmd(serde_json::json!({"do": "key", "key": key}))
    }

    /// A DevTools Protocol call in the tab in front; the answer is the call's JSON result.
    fn cdp(&mut self, method: &str, params: &Value) -> Result<Value, String> {
        self.cdp_in(None, method, params)
    }

    /// The same in the tab `tab` (None: the one in front).
    fn cdp_in(&mut self, tab: Option<&str>, method: &str, params: &Value) -> Result<Value, String> {
        let s = self.cmd(serde_json::json!({
            "do": "cdp",
            "tab": tab,
            "method": method,
            "params": params.to_string(),
        }))?;
        let key = s["cmd_done"].as_u64().unwrap_or(0).to_string();
        let s = self.wait_for(
            &format!("the answer of {method}"),
            Duration::from_secs(15),
            |s| !s["scripts"][&key].is_null(),
        )?;
        let answer = &s["scripts"][&key];
        match (answer["ok"].as_str(), answer["err"].as_str()) {
            (Some(text), _) => {
                serde_json::from_str(text).map_err(|e| format!("the answer of {method}: {e}"))
            }
            (_, Some(e)) => Err(format!("{method} failed: {e}")),
            _ => Err(format!("a strange answer of {method}: {answer}")),
        }
    }

    /// Runs `js` again and again until `done` holds for its value, or fails with the last value.
    fn script_until(
        &mut self,
        popup: bool,
        what: &str,
        js: &str,
        within: Duration,
        done: impl Fn(&Value) -> bool,
    ) -> Result<Value, String> {
        let t0 = Instant::now();
        let mut last = Value::Null;
        while t0.elapsed() < within {
            last = self.script(popup, js)?;
            if done(&last) {
                return Ok(last);
            }
            std::thread::sleep(Duration::from_millis(150));
        }
        Err(format!("no {what} within {within:?}; last value: {last}"))
    }

    /// Asks the app to quit through the hook and waits for it to end with code 0.
    fn quit(&mut self) -> Result<(), String> {
        std::fs::write(self.hook().join(QUIT_FILE), b"")
            .map_err(|e| format!("the quit request: {e}"))?;
        let t0 = Instant::now();
        while t0.elapsed() < Duration::from_secs(15) {
            if let Ok(Some(status)) = self.child.try_wait() {
                return if status.success() {
                    Ok(())
                } else {
                    Err(format!("the app ended with {status}"))
                };
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        // The app's own log names the quit step it is stuck in (each step logs its time when done).
        let log = log_tail(&fb_win::paths::log_dir(self.profile()).join("fb.log"));
        let tail: Vec<&str> = log.lines().rev().take(8).collect();
        let tail: Vec<&str> = tail.into_iter().rev().collect();
        Err(format!(
            "the app did not end within 15 s of the quit request; the log ends:
    {}",
            tail.join(
                "
    "
            )
        ))
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        // Anything still in the runner's job ends with it (kill-on-close: by job, never by name). The job
        // goes first, so the profile folder is no longer held when it is removed.
        drop(self.job.take());
        let _ = self.child.wait();
        if let Some(p) = self.profile.take()
            && self.keep
        {
            println!("  kept {}", p.keep().display());
        }
    }
}

/// The last 64 KB of the app's log (its size is looked at first: a long log is never read whole).
fn log_tail(path: &Path) -> String {
    use std::io::{Read, Seek, SeekFrom};
    const TAIL: u64 = 64 * 1024;
    let Ok(mut f) = std::fs::File::open(path) else {
        return String::new();
    };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    if f.seek(SeekFrom::Start(len.saturating_sub(TAIL))).is_err() {
        return String::new();
    }
    let mut bytes = Vec::new();
    let _ = f.take(TAIL).read_to_end(&mut bytes);
    String::from_utf8_lossy(&bytes).into_owned()
}

/// The window is parked off-screen, unfocusable, off the taskbar and not in the foreground.
fn check_park(state: &Value) -> Result<(), String> {
    let problems = state["park"]["problems"]
        .as_array()
        .ok_or("the state has no park report")?;
    if problems.is_empty() {
        Ok(())
    } else {
        Err(format!("the window is not headless: {problems:?}"))
    }
}

/// The profile folder holds only what the app may write there.
fn check_profile(profile: &Path) -> Result<(), String> {
    let mut names: Vec<String> = std::fs::read_dir(profile)
        .map_err(|e| format!("the profile folder: {e}"))?
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    for need in [fb_win::names::WEBVIEW_FOLDER, fb_win::names::LOG_FOLDER] {
        if !names.iter().any(|n| n == need) {
            return Err(format!("the profile has no {need} folder: {names:?}"));
        }
    }
    let allowed = [
        fb_win::names::WEBVIEW_FOLDER,
        fb_win::names::LOG_FOLDER,
        fb_win::names::E2E_FOLDER,
        fb_win::names::SESSION_FILE,
        fb_win::names::WINDOW_FILE,
        fb_win::names::DB_FILE,
        fb_win::names::E2E_DOWNLOADS_FOLDER,
        fb_win::names::ADBLOCK_FOLDER,
        fb_win::names::SETTINGS_FILE,
        // SQLite's write-ahead log beside it (gone once the file is closed, unless the app was killed).
        "browser.db-wal",
        "browser.db-shm",
    ];
    let extra: Vec<_> = names
        .iter()
        .filter(|n| !allowed.contains(&n.as_str()))
        .collect();
    if extra.is_empty() {
        Ok(())
    } else {
        Err(format!("the profile holds more than it should: {extra:?}"))
    }
}

/// The default profile folders (`%APPDATA%\FlareBrowser`, `%LOCALAPPDATA%\FlareBrowser`): a run with its
/// own profile must never make them.
fn default_folders() -> Vec<PathBuf> {
    ["APPDATA", "LOCALAPPDATA"]
        .into_iter()
        .filter_map(std::env::var_os)
        .map(|d| PathBuf::from(d).join(fb_win::names::PROFILE_FOLDER))
        .collect()
}

/// `boot`: start with a throwaway profile, load a local page, read its title through the e2e hook, quit.
fn boot(ctx: &Ctx) -> Result<(), String> {
    let defaults_before: Vec<bool> = default_folders().iter().map(|d| d.exists()).collect();
    let url = format!("{}/boot", ctx.base);
    let mut run = Run::start(ctx, &url)?;
    let first = run.wait_for("a first state", Duration::from_secs(20), |_| true)?;
    check_park(&first)?;
    let state = run.wait_for("the boot page's title", Duration::from_secs(45), |s| {
        s["title"] == BOOT_TITLE && s["loaded"].as_u64().unwrap_or(0) >= 1
    })?;
    check_park(&state)?;
    if state["probe"]["title"] != BOOT_TITLE {
        return Err(format!(
            "the controller's own title differs: {}",
            state["probe"]
        ));
    }
    if !state["url"].as_str().is_some_and(|u| u.starts_with(&url)) {
        return Err(format!("the page is at {} not {url}", state["url"]));
    }
    if state["probe"]["visible"] != true {
        return Err("the page view is not visible in its (parked) window".into());
    }
    let b = &state["probe"]["bounds"];
    if b[2].as_i64().unwrap_or(0) <= 0 || b[3].as_i64().unwrap_or(0) <= 0 {
        return Err(format!("the page view has no size: {b}"));
    }
    run.quit()?;
    check_profile(run.profile())?;
    if !run.profile().join("logs").join("fb.log").is_file() {
        return Err("no log file in the profile".into());
    }
    for (dir, before) in default_folders().iter().zip(defaults_before) {
        if !before && dir.exists() {
            return Err(format!("the run made the default folder {}", dir.display()));
        }
    }
    Ok(())
}

/// `reap`: after a quit, no process from the job is alive.
fn reap(ctx: &Ctx) -> Result<(), String> {
    let mut run = Run::start(ctx, &format!("{}/boot", ctx.base))?;
    run.wait_for("the boot page", Duration::from_secs(45), |s| {
        s["loaded"].as_u64().unwrap_or(0) >= 1
    })?;
    let pids = run.job_pids()?;
    // The app and at least the WebView2 browser process.
    if pids.len() < 2 {
        return Err(format!(
            "the job holds only {pids:?}: the browser is not in it"
        ));
    }
    run.quit()?;
    let t0 = Instant::now();
    loop {
        let left = run.job_pids()?;
        if left.is_empty() {
            break;
        }
        if t0.elapsed() > Duration::from_secs(10) {
            return Err(format!(
                "{} processes outlived the app: {left:?}",
                left.len()
            ));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    // A process leaves the job's list as it ends; its handle is signalled a moment later.
    let t0 = Instant::now();
    let mut alive: Vec<u32> = pids.iter().copied().filter(|p| pid_alive(*p)).collect();
    while !alive.is_empty() && t0.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(100));
        alive.retain(|p| pid_alive(*p));
    }
    if alive.is_empty() {
        println!("  {} processes were in the job, none is left", pids.len());
        Ok(())
    } else {
        Err(format!("still alive after the quit: {alive:?}"))
    }
}

/// `fail-exit`: a start that fails after the job is set up ends with a non-zero exit code. A file named
/// like the e2e hook's folder in the profile makes the hook's folder fail (exit code 1).
fn fail_exit(ctx: &Ctx) -> Result<(), String> {
    let mut run = Run::start_in(ctx, &format!("{}/boot", ctx.base), |p| {
        std::fs::write(p.join(fb_win::names::E2E_FOLDER), b"")
    })?;
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_secs(30) {
        if let Ok(Some(status)) = run.child.try_wait() {
            return match status.code() {
                Some(1) => Ok(()),
                _ => Err(format!("the app ended with {status}, not exit code 1")),
            };
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Err("the app did not end within 30 s of a failed start".into())
}
