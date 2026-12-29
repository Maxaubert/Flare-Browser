//! Flare Browser: the app. One Slint window: the tab sidebar, the address row merged with the title bar, and
//! the page area, where the tab in front's WebView2 view sits. The first tab opens the address from the
//! command line, or the start page. The logic is in `shell/`; this file is the controller.
//!
//! Start order: the profile folder and its log, the Job Object (before any child exists), the
//! single-instance lock (a second launch hands its address to the first and exits), then the window
//! (at its saved size and place) and the engine, with the saved tabs. Everything the app writes is under
//! the profile folder (spec section 6): `session.json` (the tabs, saved on a short delay after each change
//! and at the quit), `window.json` (the window's normal size, place and maximised flag) and `browser.db`
//! (history, bookmarks and downloads, written by the store's own thread: the window never waits on it). A
//! Windows log-off or shutdown writes them at once. Downloads are saved to the person's Downloads folder; under
//! `--e2e` to `<profile>\downloads` only, and a downloaded file is never opened or shown there. The ad blocker
//! keeps its lists, its compiled engine and its switches in `<profile>\adblock\`, fetched and written by its own
//! thread; under `--e2e` it fetches only the lists the test names (none by default).
#![cfg_attr(not(test), windows_subsystem = "windows")]

mod act_job;
mod act_web;
mod agent_work;
mod agents;
mod agents_glue;
mod ambient;
mod args;
mod autofill;
mod backdrop_glue;
mod backdrop_prefs;
mod card_body;
mod card_glue;
mod card_queue;
mod crash;
mod crash_glue;
mod crash_window;
mod default_glue;
mod dock;
mod downloads;
mod downloads_popup;
mod drag_glue;
mod drag_overlay;
mod e2e;
mod ext_worker;
mod extensions;
mod glance_fade;
mod glow;
mod glow_window;
mod helper;
mod helper_cli;
mod helper_host;
mod icon_pack;
mod icon_picker;
mod import_file;
mod import_run;
mod library;
mod local_glue;
mod local_page;
mod local_probe;
mod look;
mod newtab_art;
mod newtab_glue;
mod newtab_picture;
mod newtab_prefs;
mod ntp_fetch;
mod ntp_glue;
mod ntp_page;
mod ntp_read;
mod ntp_widgets;
mod omni_window;
mod page_full;
mod page_look;
mod permissions;
mod png_image;
mod popup_frame;
mod quick_agent;
mod quick_attach;
mod quick_dot;
mod quick_glow;
mod quick_glue;
mod quick_key_glue;
mod quick_picker;
mod quick_prefs;
mod quick_prompts;
mod quick_ring;
mod quick_send;
mod quick_stamps;
mod quick_tone;
mod quick_window;
mod quit;
mod rooms_glue;
#[cfg(test)]
mod rooms_test;
mod sun;
mod tab_colour;
mod tab_motion;
mod tab_slide;
mod tiles_glue;
#[cfg(test)]
mod tiles_test;
mod win_ui;
// The version resource text is built by `build.rs`; its tests run here.
#[cfg(test)]
mod agents_test;
mod chat_cards;
mod chat_files;
mod chat_glue;
mod chat_list;
mod chat_mic;
mod chat_offers;
mod chat_page;
mod chat_quick;
#[cfg(test)]
mod chat_side_test;
mod chat_store;
mod chat_tools;
mod chat_voice;
#[cfg(test)]
mod chip_test;
mod claude_args;
mod click_guard;
mod dock_style;
mod e2e_ctl;
mod foot_dock;
mod foot_dock_glue;
#[cfg(test)]
mod foot_dock_test;
#[cfg(test)]
mod frame_cost_test;
#[cfg(test)]
mod layout_test;
mod look_demo;
mod media_script;
mod menu_window;
#[cfg(test)]
mod now_card_test;
#[cfg(test)]
mod rc_text;
mod scale_guard;
mod settings_file;
mod settings_find;
mod settings_nav;
mod settings_writer;
mod setup_glue;
mod shell;
mod shield;
mod side_slide;
mod site_icons;
mod site_zoom;
mod sleep_settings;
mod split_glue;
mod standby;
mod start_page;
mod startup;
mod still_blur;
mod still_cover;
mod store_page;
mod suggest_hit;
mod switcher_glue;
mod term;
mod term_caret;
mod term_glue;
mod term_mouse;
mod term_prefs;
mod term_ready;
mod theme_glue;
mod theme_perf;
mod thumbs;
mod tip_window;
mod toolbar;
mod toolbar_glue;
mod win_glue;
mod window_look;
mod wiring;

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::process::ExitCode;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use fb_store::Db;
use fb_web::host::{HostConfig, WebHost, installed_runtime};
use fb_web::{Sink, WebEvent};
use fb_win::job::Job;
use fb_win::session_end::SessionEndWatch;
use fb_win::single_instance::{self, Acquired, Handoff, SecondLaunch};
use fb_win::tip_look;
use fb_win::window_state::{NormalBounds, Observed, WindowState, WindowStateStore};
use fb_win::{monitors, names, paths, resize_edges, window_app_id, window_park};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use slint::ComponentHandle;
use slint::winit_030::WinitWindowAccessor;

use fb_tabs::keymap::{self, Key};
use fb_tabs::restore::WindowPlace;
use fb_tabs::restore::{SavedTint, Session};
use fb_tabs::sidebar::{ROW_PITCH, SidebarMode};
use fb_tabs::tabs_store::{SAVE_DELAY, SessionStore};
use fb_web::{DownloadControl, Nav};
use slint::Model;

use fb_win::diag;

use crate::args::Args;
use crate::library::StoreOp;
use crate::shell::{
    ExtPlan, MAIN_WINDOW, MenuItem, RowView, Security, Shell, ShellView, UiAct, WinId,
};

pub(crate) use e2e_ctl::window_snapshot;
#[cfg(test)]
use startup::ENGINE_EXIT_LIMIT;
use startup::{Live, ctrl_held, run};
use win_ui::WinUi;
pub(crate) use wiring::{place_window, row_id, window_chord, wire_window, wire_winit_events};

slint::include_modules!();

fn main() -> ExitCode {
    // The browsing helper's two small programs (PR 18), started by Claude Code in a terminal panel's shell: they
    // only talk to the running app over its pipe, so nothing else of the app starts (no log, no lock, no window).
    match std::env::args().nth(1).as_deref() {
        Some("--helper-hook") => {
            let kind = std::env::args().nth(2);
            return ExitCode::from(helper_cli::hook(kind.as_deref()));
        }
        Some("--helper-mcp") => return ExitCode::from(helper_cli::mcp()),
        // The opener copy (audit 2026-12-06, 2): started outside the app's job to open a downloaded file, so the app
        // it opens outlives the browser. One call, then it ends.
        Some(fb_win::detached::OPEN_FLAG) => {
            let args: Vec<String> = std::env::args().skip(2).collect();
            return ExitCode::from(fb_win::detached::run_copy(&args));
        }
        _ => {}
    }
    // The WebView2 loader would let these replace the profile's engine folder and the browser's flags.
    let overrides: Vec<&str> = fb_web::host::OVERRIDE_ENV_VARS
        .into_iter()
        .filter(|v| std::env::var_os(v).is_some())
        .collect();
    // SAFETY: the first thing `main` does; no other thread exists yet.
    unsafe { fb_web::host::clear_override_env() };
    let args = Args::parse(std::env::args().skip(1));
    // The import (`--import-file`) runs only on a profile folder the caller named: never on the default profile by a
    // slip. The file is left alone; its writer removes it.
    if args.import_refused() {
        eprintln!("--import-file works only with an explicit --user-data-dir: refused");
        return ExitCode::from(2);
    }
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
    diag::log_panics();
    diag::step("log");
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
        // Only its name: what follows a `=` may be an address.
        let name = flag.split('=').next().unwrap_or_default();
        log::info!("an unknown flag was ignored: {name}");
    }
    // Every child goes into one job with kill-on-close, so nothing outlives the app (spec section 4.2), but what the
    // app opens for the person: started with CREATE_BREAKAWAY_FROM_JOB (`fb_win::detached`), it leaves the job.
    // The handle is left open for Windows to close at exit: closing it here would end the app at once
    // with exit code 0, whatever `main` returns.
    // `ManuallyDrop` keeps it open on every path out of `main`; `run` waits on it at the quit
    // (`wait_for_engine`).
    let job = match Job::kill_on_close_breakaway_ok().and_then(|j| j.assign_self().map(|()| j)) {
        Ok(j) => Some(std::mem::ManuallyDrop::new(j)),
        Err(e) => {
            log::warn!("the job object could not be set up: {e}");
            None
        }
    };
    // A terminal's console host and shell start out of the app's job, into the shell's own kill-on-close job, so a
    // window app the person starts from a shell can leave that one and outlive the browser (audit 2026-12-06, 2).
    if let Some(raw) = job.as_deref().map(Job::raw) {
        APP_JOB.store(raw, std::sync::atomic::Ordering::Relaxed);
        fb_term::pty::set_around_spawn(move |start| fb_win::job::with_silent_breakaway(raw, start));
    }
    // The one-off import: no window, no app, no hand-off (`import_run.rs`).
    if let Some((file, dry_run)) = args.import() {
        return import_run::run(file, dry_run, &profile, job.as_deref());
    }
    let instance = single_instance::instance_names(&profile);
    if args.end_standby {
        let ended = standby::end(&instance);
        return flushed(ExitCode::from(u8::from(!ended)));
    }
    let guard = match single_instance::acquire(&instance) {
        Ok(Acquired::First(guard)) => Some(guard),
        // The person was faster: a window is there, or comes.
        Ok(Acquired::Second) if args.standby => return flushed(ExitCode::SUCCESS),
        Ok(Acquired::Second) => match hand_off(&instance) {
            SecondLaunch::HandedOff => return flushed(ExitCode::SUCCESS),
            SecondLaunch::Failed(_) => return flushed(ExitCode::FAILURE),
            SecondLaunch::First(guard) => {
                log::info!(
                    "the running instance ended during the hand-off: this launch runs as the first"
                );
                Some(guard)
            }
        },
        Err(e) => {
            log::warn!("the single-instance lock: {e}");
            None
        }
    };
    // Switched off meanwhile, or a last run that ended badly: the next start asks about that itself.
    if args.standby && !args.e2e && (!standby::enabled(&profile) || crash::left(&profile)) {
        log::info!("standby: not wanted");
        return flushed(ExitCode::SUCCESS);
    }
    if !args.e2e && !args.standby {
        single_instance::hold_running_mutex();
    }
    let code = match run(&args, &profile, &instance, job.as_deref()) {
        Ok(()) => {
            drop(guard);
            standby::start_if_wanted(args.user_data_dir.as_deref());
            ExitCode::SUCCESS
        }
        Err(e) => {
            log::error!("{e}");
            ExitCode::FAILURE
        }
    };
    flushed(code)
}

/// The log's last lines are written by its own thread: waited for before the process ends.
fn flushed(code: ExitCode) -> ExitCode {
    diag::flush_log(Duration::from_secs(1));
    code
}

/// The log file `<profile>\logs\fb.log`, level from `FB_LOG` (default `info`). A thread of its own writes it and
/// keeps its size bounded (`diag`, docs/logging.md).
fn init_log(profile: &Path) {
    let mut b = env_logger::Builder::from_env(env_logger::Env::new().filter_or("FB_LOG", "info"));
    b.format_timestamp_millis();
    if let Some(f) = diag::log_pipe(paths::log_dir(profile).join("fb.log")) {
        b.target(env_logger::Target::Pipe(Box::new(f)));
    }
    let _ = b.try_init();
}

/// How long one try of the hand-off waits for the running instance's pipe.
const HANDOFF_STEP: Duration = Duration::from_secs(1);
/// How long a second launch keeps trying: the hand-off, or the lock of an instance that is quitting (its engine may
/// take [`ENGINE_EXIT_LIMIT`] and its files a few seconds more).
const HANDOFF_TOTAL: Duration = Duration::from_secs(20);

/// A second launch: hand the address to the first instance and end; or, when that instance is quitting (its pipe is
/// gone, its lock still held), wait for its lock and run as the first.
fn hand_off(
    instance: &single_instance::InstanceNames,
) -> SecondLaunch<single_instance::InstanceGuard> {
    let h = Handoff {
        cwd: std::env::current_dir()
            .map(|d| d.to_string_lossy().into_owned())
            .unwrap_or_default(),
        args: args::whole_link(std::env::args()),
    };
    // Split once: a retry sends only the parts not yet sent (review of PR 19, 8).
    let parts = single_instance::split_handoff(&h);
    let mut sent = 0;
    let r = single_instance::second_launch(
        |wait| single_instance::send_parts(instance, &parts, &mut sent, wait),
        || {
            single_instance::acquire(instance).map(|a| match a {
                Acquired::First(guard) => Some(guard),
                Acquired::Second => None,
            })
        },
        HANDOFF_STEP,
        HANDOFF_TOTAL,
    );
    match &r {
        SecondLaunch::HandedOff => log::info!("handed off to the running instance"),
        SecondLaunch::Failed(e) => log::error!("the hand-off failed: {e}"),
        SecondLaunch::First(_) => {}
    }
    r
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

/// The virtual-key code of a key Slint reports (`keymap::vk_of_slint`). With Ctrl, the key left of 1 is
/// [`keymap::vk::OEM_3`] by its scan code whatever the layout types with it, as on the page's path
/// (`keymap::layout_free_vk`): Slint gives no scan code, so the key's state is read. Call it in Slint's own key
/// callback, while the key is down.
pub(crate) fn slint_vk(text: &str, ctrl: bool) -> Option<u32> {
    slint_vk_with(text, ctrl, || {
        fb_win::keyboard::scan_down(keymap::BACKQUOTE_SCAN)
    })
}

/// [`slint_vk`], told whether the key left of 1 is held. A modifier key alone is no key: Slint reports the held ones
/// when the window gets the keys, so a Ctrl+` that opened the terminal from a page closed it again (2026-12-26).
fn slint_vk_with(text: &str, ctrl: bool, backquote_held: impl Fn() -> bool) -> Option<u32> {
    if keymap::is_lone_modifier(text) {
        return None;
    }
    if ctrl && backquote_held() {
        return Some(keymap::vk::OEM_3);
    }
    keymap::vk_of_slint(text)
}

#[cfg(test)]
mod slint_vk_test {
    use super::{keymap, slint_vk_with};

    #[test]
    fn a_held_modifier_is_not_the_terminals_key_again() {
        // The window gets the keys while Ctrl+` is still down: Slint reports the Ctrl by itself.
        assert_eq!(slint_vk_with("\u{11}", true, || true), None);
        assert_eq!(slint_vk_with("\u{10}", true, || true), None);
        // The key itself, as a Norwegian layout types it.
        assert_eq!(slint_vk_with("|", true, || true), Some(keymap::vk::OEM_3));
        assert_eq!(slint_vk_with("t", true, || false), Some(keymap::vk::T));
    }
}

/// The app's own job's handle (0: none), for the e2e's look at what is in it.
static APP_JOB: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

/// The main window's HWND once it exists: every later window (the detached terminal) is made owned by it, so it
/// has no taskbar button of its own, stays above the main window and is hidden with it (spec section 11).
static OWNER: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

/// Names the owner of every window made from now on (0: none).
pub(crate) fn set_window_owner(hwnd: isize) {
    OWNER.store(hwnd, std::sync::atomic::Ordering::Relaxed);
}

/// Every window's attributes: under `--e2e` born parked ([`e2e_attributes`]), and owned by the main window once
/// there is one ([`set_window_owner`]).
fn window_attributes(
    attributes: slint::winit_030::winit::window::WindowAttributes,
    e2e: bool,
) -> slint::winit_030::winit::window::WindowAttributes {
    use slint::winit_030::winit::platform::windows::WindowAttributesExtWindows;
    let attributes = if e2e {
        e2e_attributes(attributes)
    } else {
        attributes
    };
    // The corner card (`card_glue`) and the quick bar's window (`quick_window`): shown without activation, no taskbar
    // button, born off every screen (each is made ahead of its first use and placed when it shows).
    let attributes = if card_glue::take_card_next()
        || quick_window::take_quick_next()
        || omni_window::take_omni_next()
        || menu_window::take_next()
        || downloads_popup::take_next()
        || crash_window::take_next()
        || switcher_glue::take_next()
        || standby::take_next()
    {
        attributes
            .with_active(false)
            .with_skip_taskbar(true)
            .with_position(slint::winit_030::winit::dpi::PhysicalPosition::new(
                -32000, -32000,
            ))
    } else {
        attributes
    };
    match OWNER.load(std::sync::atomic::Ordering::Relaxed) {
        0 => attributes,
        owner => attributes.with_owner_window(owner),
    }
}

/// The address field is the person's: it has the keys, or holds text typed before the window lost them. The page's
/// address does not go into it.
fn address_held(app: &AppWindow) -> bool {
    app.get_address_focused() || app.get_address_edited()
}

/// The address field let the keys go. To another part of this window (the find bar, a page of ours): typed text is
/// dropped. To another app or to the page (`keys-away`): it stays; a click on the page drops it (`Ctl::on_event`).
fn address_left(app: &AppWindow) {
    if app.get_address_edited() && !app.get_address_focused() && !app.get_keys_away() {
        app.invoke_drop_typed();
    }
}

/// A sync's part of the address field: it shows the page's address now, unless it is the person's (PR 16). The field's
/// own `changed url` runs only at its next frame, so after Back or Forward it showed the address before until something
/// else drew.
fn show_page_address(app: &AppWindow, address: &str) {
    if !address_held(app) && app.get_draft().as_str() != address {
        app.invoke_show_address();
    }
}

/// The page's view in device pixels, as the window lays it out now: the page area less the window's resize band
/// where the area reaches the window's edge (none while the window is maximised or full screen).
fn page_rect(app: &AppWindow) -> fb_web::url::PhysRect {
    let band = if app.get_bars_hidden() {
        0
    } else {
        hwnd_of(app)
            .and_then(resize_edges::window_band)
            .map_or(0, |b| b.x)
    };
    if app.get_resize_band() != band {
        app.set_resize_band(band);
    }
    fb_web::url::PhysRect {
        x: app.get_page_x(),
        y: app.get_page_y(),
        w: app.get_page_w().max(0),
        h: app.get_page_h().max(0),
    }
}

/// A Slint image of a PNG of at most `max_pixels` pixels.
fn slint_image(png: &[u8], max_pixels: u64) -> Option<slint::Image> {
    let img = png_image::decode_png(png, max_pixels)?;
    let buf = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
        &img.pixels,
        img.width,
        img.height,
    );
    Some(slint::Image::from_rgba8(buf))
}

/// The widths a site's icon is drawn at, logical: a pinned bookmark, a row, the centered bar.
const MARK_SMALL: f32 = 14.0;
const MARK_ROW: f32 = 16.0;
const MARK_LARGE: f32 = 20.0;

/// An icon `side` logical pixels wide, in the window's physical pixels (as `Px.snap` rounds it).
fn icon_px(side: f32, scale: f32) -> u32 {
    (side * scale).round().max(1.0) as u32
}

/// A site's icon once at each width it is drawn at.
#[derive(Clone)]
struct MarkIcons {
    small: slint::Image,
    row: slint::Image,
    large: slint::Image,
}

fn mark_icons(png: &[u8], scale: f32) -> Option<MarkIcons> {
    let at = |side| icon_image(png, icon_px(side, scale));
    Some(MarkIcons {
        small: at(MARK_SMALL)?,
        row: at(MARK_ROW)?,
        large: at(MARK_LARGE)?,
    })
}

/// A page's or a site's icon at exactly `px` pixels ([`png_image::fit`]): the renderer then draws it 1:1.
fn icon_image(png: &[u8], px: u32) -> Option<slint::Image> {
    let img = png_image::fit(png_image::decode_png(png, png_image::ICON_MAX_PIXELS)?, px);
    let buf = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
        &img.pixels,
        img.width,
        img.height,
    );
    Some(slint::Image::from_rgba8(buf))
}

/// How long the pointer rests on an icon before its tooltip shows.
const TIP_WAIT: Duration = Duration::from_millis(450);
/// The longest a quit waits for `browser.db`'s thread to finish its queue and close the file.
const DB_CLOSE_WITHIN: Duration = Duration::from_secs(3);
/// The longest a quit waits for the site icons to be written.
const ICONS_CLOSE_WITHIN: Duration = Duration::from_secs(2);
/// The longest a quit waits for the extensions' list to be written.
const EXT_CLOSE_WITHIN: Duration = Duration::from_secs(2);
/// The largest extension icon file read.
const EXT_ICON_MAX: u64 = 1024 * 1024;
/// The longest a quit waits for the ad blocker's switches to be written.
const ADBLOCK_CLOSE_WITHIN: Duration = Duration::from_secs(2);
/// Room around the tooltip bubble that still counts as the bubble (its drop shadow, its 2 px entrance).
const TIP_MARGIN: f32 = 12.0;
/// How far a tooltip stands from what it belongs to, and the least it keeps from the window's edges.
const TIP_GAP: f32 = 8.0;
const TIP_EDGE: f32 = 6.0;

/// Where a tooltip's bubble `(bw, bh)` goes for the box it belongs to `(x, y, w, h)` in a window `(ww, wh)` (all
/// logical px). A box in the sidebar `(side_w, top)` (its column, under the top row; not the foot's dock row) has it at its right, level with
/// its middle (Max, 2026-12-13: a sidebar button's tooltip sat under it, against the window's foot). Any other has
/// it centred below, above when there is no room below. Always inside the window.
fn tip_place(
    (x, y, w, h): (f32, f32, f32, f32),
    (bw, bh): (f32, f32),
    (ww, wh): (f32, f32),
    (side_w, top): (f32, f32),
) -> (f32, f32, tip_look::Edge) {
    let across = |v: f32| v.clamp(TIP_EDGE, (ww - bw - TIP_EDGE).max(TIP_EDGE));
    let down = |v: f32| v.clamp(TIP_EDGE, (wh - bh - TIP_EDGE).max(TIP_EDGE));
    // The expanded sidebar's dock (9.16D) is a row at the window's foot: beside a button would cover its neighbours,
    // so its tooltips go the other way (above, there is no room below).
    // (Its box is told apart by its shape: 14 px taller than wide, `FootDock::point`.)
    let dock = side_w > 100.0 && w <= 46.0 && (h - w - 14.0).abs() < 0.5 && y + h > wh - 30.0;
    if x + w <= side_w && y >= top && !dock {
        return (
            across(x + w + TIP_GAP),
            down(y + h / 2.0 - bh / 2.0),
            tip_look::Edge::Left,
        );
    }
    let tx = across(x + w / 2.0 - bw / 2.0);
    let below = y + h + TIP_GAP;
    if below + bh + TIP_EDGE <= wh {
        (tx, below, tip_look::Edge::Top)
    } else {
        (tx, down(y - bh - TIP_GAP), tip_look::Edge::Bottom)
    }
}

/// A Slint colour as RGB (its alpha dropped).
fn rgb_of(c: slint::Color) -> [u8; 3] {
    [c.red(), c.green(), c.blue()]
}

/// A row index from a Slint callback (an `i32`) as a list index. A negative one becomes `usize::MAX`, which no list
/// has, so the callee finds no row (one rule for the row callbacks, audit 2026-12-07 finding 30). The terminal's
/// `term_pick_tab` keeps its own rule (a negative index picks the first tab), unchanged by that finding.
fn row_index(i: i32) -> usize {
    usize::try_from(i).unwrap_or(usize::MAX)
}

/// An engine event's fixed word, for the log: never its contents.
fn event_word(e: &WebEvent) -> &'static str {
    match e {
        WebEvent::Pump => "event-pump",
        WebEvent::Runtime(_) => "event-runtime",
        WebEvent::Still { .. } => "event-still",
        WebEvent::Loaded { .. } => "event-loaded",
        WebEvent::Ready { .. } => "event-ready",
        WebEvent::Bridge { .. } => "event-bridge",
        WebEvent::Blocked { .. } => "event-blocked",
        WebEvent::Issue { .. } => "event-issue",
        _ => "event-other",
    }
}

/// The tooltip of the address field's count of errors.
fn issues_tip(count: &str) -> String {
    let s = if count == "1" { "" } else { "s" };
    format!("{count} error{s} on this page. Send to the AI")
}

/// Two boxes (x, y, width, height) share some area.
fn overlaps(a: (f32, f32, f32, f32), b: (f32, f32, f32, f32)) -> bool {
    a.0 < b.0 + b.2 && b.0 < a.0 + a.2 && a.1 < b.1 + b.3 && b.1 < a.1 + a.3
}

struct Ctl {
    /// What the selected window has of its own ([`Ctl::select`]).
    win: WinUi,
    win_id: WinId,
    /// The other windows' glue.
    parked: BTreeMap<WinId, WinUi>,
    /// What a new window is made with.
    args: Args,
    profile: std::path::PathBuf,
    /// Windows asked for and not there yet: nothing is saved meanwhile (a restore would lose them).
    opening: usize,
    /// Addresses from other programs that wait for the normal window being made for them.
    handing: Vec<String>,
    /// The closes asked for and not yet done (`win_glue`).
    closing: std::collections::BTreeSet<WinId>,
    /// They are every window there is, and wait for one that is being made.
    close_waits: bool,
    syncing_all: bool,
    /// The window the e2e's commands act on and its state describes.
    e2e_window: WinId,
    shell: Shell,
    hook: Option<e2e::Hook>,
    e2e: bool,
    /// `--e2e-motion`: the tab effect and the rows' motion run under `--e2e` too.
    e2e_motion: bool,
    /// The window moves the keys for real (SetFocus, the views' MoveFocus): a normal run, or `--e2e-focus` on a
    /// desktop that is not the person's (PR 16). Never in a plain e2e run: its parked window must not be activated.
    real_focus: bool,
    /// The keys the e2e typed as Windows delivers them (`os-key`), and where each went.
    os_keys: Vec<serde_json::Value>,
    tab_effect: bool,
    /// Tiles are boxes over the tab list, not rows of it (docs/tiles.md).
    tiles_on: bool,
    tab_effect_file: std::path::PathBuf,
    /// Each tab's decoded icon, by the icon's count.
    icons: HashMap<String, (u64, u32, Option<slint::Image>)>,
    /// The last icon seen for each site (by host) this session, for the history page and the bookmarks (PR 12;
    /// nothing is kept on disk), and its count of changes (a change only when a site's icon is new or another).
    site_icons: site_icons::SiteIcons<MarkIcons>,
    site_icons_gen: u64,
    /// The icons saved on disk (`site-icons.bin`), and as read from it at the start, by host.
    icon_store: fb_store::IconStore,
    saved_icons: HashMap<String, Vec<u8>>,
    /// The zooms on their way to `settings.json`.
    zoom_file: settings_writer::Latest,
    owed_file: settings_writer::Latest,
    /// The marks drawn from `saved_icons`, made as each is first shown, at a row's size in device px.
    saved_marks: std::cell::RefCell<HashMap<(String, u32), Option<MarkIcons>>>,
    /// Coloured tabs (look T1): the two choices, each site's colour (memory only, never on disk), the colours the
    /// theme's text reads on, and the icon bytes' hash each host's colour was last made from this session.
    tint_prefs: tab_colour::Prefs,
    tint_cache: tab_colour::Cache,
    tint_ground: tab_colour::Ground,
    tint_seen: HashMap<String, u64>,
    tint_file: std::path::PathBuf,
    /// The new tab as a web page: its settings, messages and pushes (`ntp_glue`).
    ntp: ntp_glue::NtpGlue,
    /// The theme choice and Windows' mode (`theme_glue`).
    theme: theme_glue::ThemeUi,
    /// The AI agents of every window's terminal tabs, for the sidebars' list (`agents_glue`).
    agents: agents_glue::AgentList,
    /// The chat beside the page (`chat_glue`).
    chat: chat_glue::ChatUi,
    /// The local pages' tools (`local_glue`).
    local: local_glue::LocalUi,
    /// The last e2e command done.
    cmd_done: u64,
    /// `session.json`, and the session last handed to it (a save happens only when it changed).
    store: Arc<SessionStore>,
    saved: Option<Session>,
    /// The restore card's question after a bad end (`crash_glue`): nothing is saved while it waits.
    crash: Option<crash_glue::CrashAsk>,
    /// The run marker (`crash`), removed at a clean quit.
    marker: Arc<crash::Marker>,
    /// This is the copy that waits with no window (`standby.rs`).
    standby: Option<standby::Standby>,
    /// The setting, and that this end is for real whatever it says.
    stay_ready: bool,
    quit_wanted: bool,
    /// The window is ending: nothing more is saved (the views' last words must not write a session).
    ending: bool,
    /// `browser.db`'s thread.
    db: Arc<Db>,
    /// What Open and Show in folder would have done under the e2e (they launch nothing there).
    launched: Vec<String>,
    /// Whether this is Windows' default browser (`default_glue`; None: not asked yet).
    default_browser: Option<fb_win::default_browser::Status>,
    /// Windows' settings did not open when they were asked for.
    default_failed: bool,
    /// The e2e's last snapshot: its file, size and colours, or its error (PR 12).
    snapshot: serde_json::Value,
    /// The ad blocker's thread (None until it started, or when it could not).
    adblock: Option<fb_adblock::Worker>,
    /// The browsing helper (PR 18; started with the terminal panel, which passes its environment to the shells): its
    /// pipe server, jobs, refs and glow model, next to the glow's windows and timer it drives (audit 2026-12-07,
    /// finding 33: it was a field of the terminal's UI state).
    helper: helper_host::Host,
    /// The quick message bar's saved prompts, the same in every window.
    prompts: quick_prompts::Prompts,
    /// The extensions' thread (None when it could not start).
    ext_worker: Option<ext_worker::ExtWorker>,
    /// Each extension icon file, decoded once.
    ext_icons: HashMap<std::path::PathBuf, Option<slint::Image>>,
}

/// The steps one slide took (e2e).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SlideSteps {
    pub frames: u32,
    pub ticks: u32,
    pub between: u32,
}

/// The records' rows the window shows now (the history's and the bookmarks' are in their models).
#[derive(Default)]
struct Shown {
    suggestions: Vec<SuggestRow>,
    /// The inline autofill offered to the fields (typed text, text to hold) and how often one was offered.
    fill: Option<(String, String)>,
    fill_gen: i32,
    history_open: bool,
    menu: Vec<slint::SharedString>,
    /// What the rows were made from: the records' key and, while the history page is open, the local day (its day
    /// headings, Today and Yesterday, move on at midnight). None: not made yet.
    key: Option<ShownKey>,
}

/// A site's mark as the window draws it (PR 12).
struct SiteMark {
    icon: Option<slint::Image>,
    letter: String,
    tint: slint::Color,
}

/// `Shell::records_key` and the local day, when the history page is open. The site icons' count of changes comes
/// last (a late icon shows in the rows).
type ShownKey = ((u64, Option<i64>), Option<i64>, u64);

/// Puts `new` into `model`. When every row is the same item as before (by `same`), only the changed rows are set,
/// so each keeps its element and its state; another list (a row added, gone or moved) replaces them all.
fn set_rows<T: Clone + PartialEq + 'static>(
    model: &slint::VecModel<T>,
    new: Vec<T>,
    same: impl Fn(&T, &T) -> bool,
) {
    let kept = model.row_count() == new.len()
        && new
            .iter()
            .enumerate()
            .all(|(i, r)| model.row_data(i).is_some_and(|old| same(&old, r)));
    if !kept {
        model.set_vec(new);
        return;
    }
    for (i, r) in new.into_iter().enumerate() {
        if model.row_data(i).as_ref() != Some(&r) {
            model.set_row_data(i, r);
        }
    }
}

impl Ctl {
    fn on_event(&mut self, e: WebEvent) {
        // An event of a tab is handled in the window that has the tab.
        // A copy that waits is of no use without its engine: the next start is a plain one.
        if self.standby.is_some() && matches!(e, WebEvent::Gone { .. } | WebEvent::Failed { .. }) {
            log::warn!("standby: its engine is gone: it ends");
            self.shut_down();
            return;
        }
        let win = match &e {
            // The engine names any page for an extension's window: it opens in the window in front.
            WebEvent::ExtensionWindow { .. } => Some(self.shell.front()),
            e => e.tab().and_then(|t| self.shell.window_of(t)),
        };
        if let Some(win) = win {
            self.select(win);
        }
        // A chord from the page ends a tooltip, as a key in the window does.
        if matches!(e, WebEvent::Key { .. }) {
            self.hide_tip();
        }
        // A blocked request only moves the shield's count, and an ad-heavy page has hundreds: they share one sync. A
        // local page's errors only move theirs, and a broken page has hundreds too.
        let count_only = matches!(e, WebEvent::Blocked { .. } | WebEvent::Issue { .. });
        // An untouched new tab's page never takes the keys by itself (a site's autofocus): only a click on it does.
        if let WebEvent::Focus { tab, has: true } = &e
            && self.shell.is_untouched(tab)
            && self.shell.active() == Some(tab.as_str())
        {
            if self.page_pressed() {
                self.shell.touch(tab);
            } else {
                log::debug!("a new tab's page took the keys by itself: taken back tab={tab}");
                if self.shell.browser_full() && self.shell.omni() == shell::Omni::Open {
                    self.omni_window_keys();
                } else {
                    self.keys_back();
                }
                return;
            }
        }
        // A click on the page takes the keys from the address pill (clicked inline, Escape or a click elsewhere ends
        // it): the pill narrows again. Only a real focus move; the e2e window never moves the keys. The word of a page
        // that is left by now (Ctrl+T out of its full screen) comes late: the new tab's field keeps the keys.
        if let WebEvent::Focus { tab, has: true } = &e
            && self.real_focus
            && self.shell.can_take_keys(tab)
            && let Some(app) = self.win.app.upgrade()
            && address_held(&app)
        {
            // Typed text counts too: the field lost the keys before this event came.
            app.invoke_blur_address();
        }
        let _span = diag::span(event_word(&e));
        let acts = self.shell.on_event(e);
        if count_only {
            sync_soon();
            return;
        }
        self.ntp_pump();
        self.chat_pump();
        self.chat_cards_came();
        self.helper_drain();
        // The quick bar's page colour reads, as their answers come.
        self.quick_tone_drain();
        self.attach_drain();
        self.apply(acts);
    }

    /// The window takes the keys from the page's child window (never under --e2e: the parked window must not be
    /// activated).
    fn keys_back(&self) {
        if self.real_focus {
            // SAFETY: SetFocus on our own live window, from its own thread.
            unsafe {
                windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus(self.win.hwnd as *mut _);
            }
        }
    }

    /// The window has the keys, but the last word of them was that they went (seen after Ctrl+T out of a page's full
    /// screen: Windows gives and takes them within each other's messages). The address field then looked and acted as
    /// one without them for good. Two looks in a row say so, as the word may still be on its way.
    fn keys_came_unsaid(&mut self) {
        let Some(app) = self.win.app.upgrade() else {
            return;
        };
        // SAFETY: only reads this thread's focus: none while another program is in front.
        let has = unsafe { windows_sys::Win32::UI::Input::KeyboardAndMouse::GetFocus() } as isize;
        if !self.real_focus || !app.get_keys_away() || has != self.win.hwnd {
            self.win.keys_unsaid = false;
            return;
        }
        if !std::mem::replace(&mut self.win.keys_unsaid, true) {
            return;
        }
        self.win.keys_unsaid = false;
        log::info!("the window has the keys and was not told: it is now");
        app.set_keys_away(false);
        app.window()
            .dispatch_event(slint::platform::WindowEvent::WindowActiveChanged(true));
    }

    /// A mouse button is down over the page area, or was pressed there since the last look (the low bit, which this
    /// look clears): how a click on the page is told from a page that takes the keys by itself.
    fn page_pressed(&self) -> bool {
        use windows_sys::Win32::Foundation::POINT;
        use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
            GetAsyncKeyState, VK_LBUTTON, VK_MBUTTON, VK_RBUTTON,
        };
        use windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos;
        let mut pressed = false;
        for button in [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON] {
            // SAFETY: only reads the button's state.
            let s = unsafe { GetAsyncKeyState(i32::from(button)) };
            pressed |= s < 0 || s & 1 != 0;
        }
        let Some(app) = self.win.app.upgrade() else {
            return false;
        };
        let (mut origin, mut at) = (POINT { x: 0, y: 0 }, POINT { x: 0, y: 0 });
        // SAFETY: both calls write the point they are given; the window is our own.
        let found = unsafe {
            ClientToScreen(self.win.hwnd as _, &raw mut origin) != 0
                && GetCursorPos(&raw mut at) != 0
        };
        let page = page_rect(&app);
        let (x, y) = (at.x - origin.x - page.x, at.y - origin.y - page.y);
        pressed && found && x >= 0 && y >= 0 && x < page.w && y < page.h
    }

    /// Carries out what the shell asked of the window, then shows its state.
    fn apply(&mut self, acts: Vec<UiAct>) {
        for act in acts {
            match act {
                UiAct::NewPrivateWindow => self.open_private_window(),
                UiAct::AgentJump => self.jump_to_agent(),
                UiAct::FocusAddress => {
                    // A click made before (on the sidebar's New tab row) is not one on the page that follows.
                    self.page_pressed();
                    // The window takes the keys from the page's child window first.
                    self.keys_back();
                    if self.shell.browser_full() {
                        // The field is hidden: the centered bar is where an address is typed.
                        if self.shell.omni() != shell::Omni::Open {
                            let acts = self.shell.open_omni();
                            self.apply(acts);
                        }
                    } else if let Some(app) = self.win.app.upgrade() {
                        app.invoke_focus_address();
                    }
                }
                // The centered bar has the keys then.
                UiAct::HoldAddress if self.shell.browser_full() => {}
                UiAct::HoldAddress => {
                    self.keys_back();
                    if let Some(app) = self.win.app.upgrade()
                        && !app.get_address_focused()
                    {
                        app.invoke_hold_address();
                    }
                }
                UiAct::FocusOmni | UiAct::SelectOmni => {
                    let fresh = matches!(act, UiAct::FocusOmni);
                    if let Some(app) = self.win.app.upgrade() {
                        if self.real_focus {
                            // SAFETY: SetFocus on our own live window, from its own thread.
                            unsafe {
                                windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus(
                                    self.win.hwnd as *mut _,
                                );
                            }
                        }
                        // The bar shows the page's address, and so does the toolbar field.
                        app.invoke_drop_typed();
                        // Hides the toolbar field's own list under the bar.
                        app.set_omni_open(true);
                    }
                    // The bar's window opens over the live page and takes the keys (`omni_window.rs`).
                    self.open_omni_window(fresh);
                }
                UiAct::LeaveGlance => self.glance_dismiss(),
                UiAct::FocusPage => {
                    // The keys go to the page on purpose (Escape, Enter, a click beside the suggestions).
                    self.shell.touch_front();
                    if let Some(app) = self.win.app.upgrade() {
                        app.invoke_blur_address();
                    }
                    if self.real_focus {
                        self.shell.focus_page();
                    }
                }
                UiAct::KeysIfFree => {
                    let taken = (self.win.app.upgrade())
                        .is_some_and(|app| self.keys_taken(&app) || self.keys_in_own_window());
                    if self.shell.front() == self.win_id && !taken {
                        let act = self.shell.focus_in_front();
                        self.apply(vec![act]);
                    }
                }
                UiAct::FocusHistory => {
                    if let Some(app) = self.win.app.upgrade() {
                        if self.real_focus {
                            // SAFETY: SetFocus on our own live window, from its own thread.
                            unsafe {
                                windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus(
                                    self.win.hwnd as *mut _,
                                );
                            }
                        }
                        // The page was blank, the field empty: the search starts empty.
                        app.set_history_query("".into());
                        app.invoke_focus_history();
                    }
                }
                UiAct::FocusBookmarks => {
                    if let Some(app) = self.win.app.upgrade() {
                        if self.real_focus {
                            // SAFETY: SetFocus on our own live window, from its own thread.
                            unsafe {
                                windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus(
                                    self.win.hwnd as *mut _,
                                );
                            }
                        }
                        // The page shows first, so it can take the keys.
                        app.set_bookmarks_open(true);
                        app.invoke_focus_bookmarks();
                    }
                }
                UiAct::FocusFind => {
                    if let Some(app) = self.win.app.upgrade() {
                        if self.real_focus {
                            // SAFETY: SetFocus on our own live window, from its own thread.
                            unsafe {
                                windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus(
                                    self.win.hwnd as *mut _,
                                );
                            }
                        }
                        // The bar shows first, so its field can take the keys.
                        app.set_find_open(true);
                        app.invoke_focus_find();
                    }
                }
                UiAct::FocusDownloads => {
                    if let Some(app) = self.win.app.upgrade() {
                        if self.real_focus {
                            // SAFETY: SetFocus on our own live window, from its own thread.
                            unsafe {
                                windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus(
                                    self.win.hwnd as *mut _,
                                );
                            }
                        }
                        // The list shows first, so it can take the keys.
                        app.set_downloads_open(true);
                        app.invoke_focus_downloads();
                    }
                }
                UiAct::FocusShield => {
                    if let Some(app) = self.win.app.upgrade() {
                        if self.real_focus {
                            // SAFETY: SetFocus on our own live window, from its own thread.
                            unsafe {
                                windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus(
                                    self.win.hwnd as *mut _,
                                );
                            }
                        }
                        // The page shows first, so it can take the keys.
                        app.set_shield_open(true);
                        app.invoke_focus_shield();
                    }
                }
                UiAct::ShowClear => {
                    if let Some(app) = self.win.app.upgrade() {
                        app.invoke_shield_show_clear();
                    }
                }
                UiAct::FocusExtensions => {
                    if let Some(app) = self.win.app.upgrade() {
                        if self.real_focus {
                            // SAFETY: SetFocus on our own live window, from its own thread.
                            unsafe {
                                windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus(
                                    self.win.hwnd as *mut _,
                                );
                            }
                        }
                        // The page shows first, so it can take the keys.
                        app.set_extensions_open(true);
                        app.invoke_focus_extensions();
                    }
                }
                UiAct::FocusSettings => {
                    if let Some(app) = self.win.app.upgrade() {
                        if self.real_focus {
                            // SAFETY: SetFocus on our own live window, from its own thread.
                            unsafe {
                                windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus(
                                    self.win.hwnd as *mut _,
                                );
                            }
                        }
                        // The page shows first, so it can take the keys.
                        app.set_settings_open(true);
                        app.invoke_focus_settings();
                    }
                }
                UiAct::FocusSetup => {
                    if let Some(app) = self.win.app.upgrade() {
                        if self.real_focus {
                            // SAFETY: SetFocus on our own live window, from its own thread.
                            unsafe {
                                windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus(
                                    self.win.hwnd as *mut _,
                                );
                            }
                        }
                        // The page shows first, so it can take the keys.
                        app.set_setup_open(true);
                        app.invoke_focus_setup();
                    }
                }
                UiAct::OpenFile(id, path) => self.launch("open", id, path),
                UiAct::ShowInFolder(id, path) => self.launch("show", id, path),
                UiAct::ToggleTerminal => self.toggle_terminal(),
                UiAct::CloseWindow => self.ask_close(self.win_id),
                UiAct::CopyText(text) => {
                    // The clipboard is the person's: an e2e run only notes what it would copy.
                    if self.e2e {
                        self.launched.push(format!("copy {text}"));
                    } else if let Err(e) = fb_win::clipboard::set_text(&text) {
                        log::warn!("copy link: {e}");
                    }
                }
                UiAct::TearOff { tab, dragged } => {
                    // Where the pointer let go, on the screen. The menu's move has none: an older release's
                    // place is not it.
                    let at = self.win.dropped.take().filter(|_| dragged);
                    self.tear_off(&tab, at);
                }
                UiAct::MoveAcross { tab, dest, landing } => {
                    if matches!(landing, shell::Landing::Page(_))
                        && let Some(ui) = self.parked.get_mut(&dest)
                    {
                        ui.drag_ui.landed = true;
                    }
                    // On the loop's next turn: the move may close this window, and its carry timer with it.
                    slint::Timer::single_shot(Duration::ZERO, move || {
                        with_win(dest, move |c| c.accept_tab(&tab, landing))
                    });
                }
                UiAct::FocusPopup => {
                    if self.real_focus {
                        self.shell.focus_popup();
                    }
                }
                UiAct::FocusDialog => {
                    if let Some(app) = self.win.app.upgrade() {
                        // Not for a window behind: that would bring it over the one in use.
                        if self.real_focus && self.shell.front() == self.win_id {
                            // SAFETY: SetFocus on our own live window, from its own thread.
                            unsafe {
                                windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus(
                                    self.win.hwnd as *mut _,
                                );
                            }
                        }
                        // The dialog shows first, so it can take the keys.
                        app.set_ext_dialog_open(true);
                        app.invoke_focus_ext_dialog();
                    }
                }
                UiAct::FocusIcons => self.focus_icon_pick(),
                UiAct::FocusQuick => self.focus_quick(true),
                UiAct::CloseQuick => self.quick_close(),
                UiAct::QuickSend(text) => {
                    self.quick_send(&text);
                }
            }
        }
        self.sync();
    }

    /// Opens a downloaded file, or shows it in its folder, on a worker (the shell's call may wait on the app it
    /// starts). The worker first looks for the file (a network share or a removed drive can take seconds; review of
    /// PR 31, 6): one moved or deleted since marks the list row `id` gone. Never launched under the e2e: it is only
    /// noted there.
    fn launch(&mut self, what: &'static str, id: i64, path: std::path::PathBuf) {
        let e2e = self.e2e;
        let spawned = std::thread::Builder::new()
            .name("fb-open".into())
            .spawn(move || {
                // sync-ok: a worker of its own
                let there = if what == "open" {
                    path.is_file()
                } else {
                    path.exists()
                };
                if !there || e2e {
                    let note = format!("{what} {}", path.to_string_lossy());
                    let _ = slint::invoke_from_event_loop(move || {
                        with_app(move |c| {
                            if there {
                                c.launched.push(note);
                            } else {
                                c.shell.download_gone(id);
                            }
                            c.sync();
                        })
                    });
                    return;
                }
                let what_open = if what == "open" {
                    fb_win::detached::Open::File
                } else {
                    fb_win::detached::Open::Folder
                };
                // Through a copy of the app outside its job: the app it opens outlives the browser, and the quit
                // does not wait for it (audit 2026-12-06, 2).
                let r = std::env::current_exe()
                    .map_err(|e| format!("the app's own path: {e}"))
                    .and_then(|exe| {
                        fb_win::detached::open(
                            &exe,
                            what_open,
                            &path,
                            fb_win::detached::ANSWER_WAIT,
                        )
                    });
                if let Err(e) = r {
                    log::warn!("a download's {what}: {e}");
                }
            });
        if let Err(e) = spawned {
            log::warn!("a download's {what}: no worker: {e}");
        }
    }

    /// The zoom chip and the default zoom's row; the address field's permission icons and the open icon's menu (each set only when it changed: a new model
    /// makes new buttons, which would drop a hover).
    fn show_site_permissions(&mut self, app: &AppWindow, v: &ShellView) {
        use slint::Model;
        let percent = |p: u16| slint::SharedString::from(format!("{p}%"));
        app.set_zoom(v.zoom.map(percent).unwrap_or_default());
        app.set_issues(v.issues.as_str().into());
        app.set_issues_tip(issues_tip(&v.issues).into());
        let default = self.shell.default_zoom();
        let chosen = site_zoom::CHOICES.iter().position(|&c| c == default);
        let g = app.global::<SettingsSections>();
        g.set_zoom_chosen(chosen.unwrap_or(site_zoom::CHOICES.len()) as i32);
        g.set_zoom_extra(if chosen.is_none() {
            percent(default)
        } else {
            Default::default()
        });
        let icons: Vec<PermIcon> = v
            .site_perms
            .iter()
            .map(|i| PermIcon {
                kind: i.kind as i32,
                tone: match i.state {
                    permissions::State::Allowed => 0,
                    permissions::State::Blocked => 1,
                    permissions::State::InUse => 2,
                },
                tip: i.label().into(),
            })
            .collect();
        if !app.get_perm_icons().iter().eq(icons.iter().cloned()) {
            app.set_perm_icons(slint::ModelRc::new(slint::VecModel::from(icons)));
        }
        let (items, glyphs): (Vec<slint::SharedString>, Vec<slint::SharedString>) =
            v.site_menu.as_ref().map_or_else(Default::default, |m| {
                (
                    m.items.iter().map(Into::into).collect(),
                    m.glyphs.iter().map(|g| (*g).into()).collect(),
                )
            });
        if !app.get_site_menu_items().iter().eq(items.iter().cloned())
            || !app.get_site_menu_glyphs().iter().eq(glyphs.iter().cloned())
        {
            app.set_site_menu_x(self.win.site_menu_at.0);
            app.set_site_menu_y(self.win.site_menu_at.1);
            app.set_site_menu_wide(v.site_menu.as_ref().is_some_and(|m| m.wide));
            app.set_site_menu_glyphs(slint::ModelRc::new(slint::VecModel::from(glyphs)));
            app.set_site_menu_items(slint::ModelRc::new(slint::VecModel::from(items)));
        }
    }

    /// Shows the find bar and the downloads (the list only when it changed).
    fn show_find_and_downloads(&mut self, app: &AppWindow, v: &ShellView) {
        app.set_find_open(v.find.open);
        app.set_find_readout(v.find.readout().as_str().into());
        app.set_find_can_step(v.find.can_step());
        app.set_downloads_open(v.downloads_open);
        app.set_bookmarks_open(v.bookmarks_open);
        app.set_dl_active(i32::try_from(v.downloads_mark.active).unwrap_or(i32::MAX));
        app.set_dl_fraction(v.downloads_mark.fraction.unwrap_or(-1.0));
        app.set_dl_done(v.downloads_mark.done);
        app.set_perm_open(v.perm_drawer.open);
        app.set_perm_site(v.perm_drawer.site.as_str().into());
        app.set_perm_letter(v.perm_drawer.letter.as_str().into());
        app.set_perm_text(v.perm_drawer.text.as_str().into());
        app.set_perm_more(i32::try_from(v.perm_drawer.more).unwrap_or(i32::MAX));
        app.set_perm_once_only(v.perm_drawer.once_only);
        self.show_site_permissions(app, v);
        crate::look::set_private(app, v.private);
        let d = self.shell.downloads();
        app.set_downloads_loaded(d.loaded());
        let which = self.shell.downloads_here();
        if self.win.downloads_shown == Some((d.generation(), which)) {
            return;
        }
        self.win.downloads_shown = Some((d.generation(), which));
        let rows: Vec<DownloadItem> = d
            .items_for(which)
            .map(|i| DownloadItem {
                id: i.id.to_string().as_str().into(),
                file: i.file().as_str().into(),
                kind: page_look::file_kind(&i.file()).into(),
                status: d.text_of(i).as_str().into(),
                fraction: i.fraction().unwrap_or(-1.0),
                state: match i.status {
                    downloads::Status::Running => "running",
                    downloads::Status::Paused => "paused",
                    // A file not found at Open: only Remove is offered.
                    downloads::Status::Done if !d.is_gone(i.id) => "done",
                    _ => "ended",
                }
                .into(),
                failed: matches!(i.status, downloads::Status::Failed(_)),
            })
            .collect();
        // A progress step sets its row in place: the bar glides, and a hover or a press on another row stays.
        set_rows(&self.win.download_model, rows, |a, b| a.id == b.id);
    }

    /// Shows the terminal's settings (PR 28): its key, the wait for a new one, and what new tabs start with. The wait
    /// ends when the page or its Terminal section goes, and the lines under the key and the start go with it (review
    /// of PR 28, 10: "X opens and hides the terminal." stayed for the whole session). The command field is filled
    /// only while it is not being typed in (the saved text is trimmed, which would eat a space as it is typed).
    fn show_term_prefs(&mut self, app: &AppWindow, settings_open: bool) {
        let sub = app.get_settings_sub();
        if !settings_nav::keys_shown(settings_open, sub) {
            self.win.term.recording = false;
            self.win.term.key_note = None;
        } else if let Some(note) = self.win.term.refused_note.take() {
            self.win.term.key_note = Some((note, true));
        }
        let p = &self.win.term.prefs;
        app.set_term_key_label(p.key_label().into());
        app.set_term_key_default(p.key == keymap::DEFAULT_TERMINAL_KEY);
        app.set_key_recording(self.win.term.recording);
        let (note, error) = self.win.term.key_note.clone().unwrap_or_default();
        app.set_key_note(note.into());
        app.set_key_note_error(error);
    }

    /// Shows the shield button and page.
    fn show_shield(&mut self, app: &AppWindow, v: &ShellView) {
        let s = &v.shield;
        app.set_shield_open(s.open);
        app.set_shield_count(i32::try_from(s.count).unwrap_or(i32::MAX));
        app.set_shield_site(s.site.as_str().into());
        app.set_shield_site_on(s.site_on);
        app.set_shield_all_on(s.on);
        let clear = app.global::<ClearData>();
        clear.set_range(v.clear.range as i32);
        clear.set_history(v.clear.picks[0]);
        clear.set_cookies(v.clear.picks[1]);
        clear.set_cache(v.clear.picks[2]);
        clear.set_downloads(v.clear.picks[3]);
        clear.set_can(v.clear.any() && v.clear.state != shell::ClearState::Busy);
        clear.set_confirm(v.clear.confirm);
        clear.set_note(v.clear.note().as_str().into());
        let line = shield::lists_line(&s.status, library::now_ms());
        if line != self.win.shield_lists {
            app.set_shield_lists(line.as_str().into());
            self.win.shield_lists = line;
        }
    }

    /// Shows the extensions page and the toolbar buttons (rebuilt only when they changed).
    fn show_extensions(&mut self, app: &AppWindow, v: &ShellView) {
        app.set_extensions_open(v.extensions_open);
        app.set_ext_popup_open(v.ext_popup.is_some());
        let x = self.shell.exts();
        // The dialog's card is not the list's alone: a private window's close asks in it too.
        let dialog = (x.generation(), v.ext_dialog.clone());
        let same_dialog = self.win.dialog_shown.as_ref() == Some(&dialog);
        let key = (x.generation(), v.ext_popup.clone());
        if !same_dialog {
            self.win.dialog_shown = Some(dialog);
            self.show_ext_dialog(app, v.ext_dialog.as_ref());
        }
        let x = self.shell.exts();
        if self.win.ext_shown.as_ref() == Some(&key) {
            return;
        }
        self.win.ext_shown = Some(key);
        let rows: Vec<ExtRowItem> = x
            .rows()
            .into_iter()
            .map(|r| {
                let icon = r
                    .icon
                    .as_ref()
                    .and_then(|p| Self::ext_icon(&mut self.ext_icons, p));
                ExtRowItem {
                    name: r.name.as_str().into(),
                    version: r.version.as_str().into(),
                    enabled: r.enabled,
                    pinned: r.pinned,
                    has_action: r.has_action,
                    has_options: r.has_options,
                    permissions: r.permissions.as_str().into(),
                    source: r.source.as_str().into(),
                    has_icon: icon.is_some(),
                    icon: icon.unwrap_or_default(),
                }
            })
            .collect();
        // A switch turned sets its row in place: the knob slides and the icon dims.
        set_rows(&self.win.ext_model, rows, |a, b| {
            a.name == b.name && a.source == b.source
        });
        let (error, text) = x.message().cloned().unwrap_or_default();
        app.set_ext_message(text.as_str().into());
        app.set_ext_message_error(error);
        app.set_ext_busy(x.busy());
        // Extensions are off in a private window.
        let buttons = if v.private { Vec::new() } else { x.buttons() };
        let open = v.ext_popup.clone();
        let items: Vec<ExtButtonItem> = buttons
            .iter()
            .map(|b| {
                let icon = b
                    .icon
                    .as_ref()
                    .and_then(|p| Self::ext_icon(&mut self.ext_icons, p));
                ExtButtonItem {
                    title: b.title.as_str().into(),
                    has_icon: icon.is_some(),
                    icon: icon.unwrap_or_default(),
                    open: open.as_deref() == Some(b.id.as_str()),
                }
            })
            .collect();
        set_rows(&self.win.ext_button_model, items, |a, b| a.title == b.title);
    }

    /// Shows the extensions' dialog over the page (PR 14), or hides it.
    fn show_ext_dialog(&mut self, app: &AppWindow, d: Option<&extensions::DialogView>) {
        use extensions::DialogView;
        app.set_ext_dialog_open(d.is_some());
        let Some(d) = d else { return };
        let strings = |v: &[String]| {
            let items: Vec<slint::SharedString> = v.iter().map(|s| s.as_str().into()).collect();
            slint::ModelRc::new(slint::VecModel::from(items))
        };
        let mut icon_path = None;
        match d {
            DialogView::Getting => app.set_ext_dialog_mode(0),
            DialogView::Prompt(p) => {
                app.set_ext_dialog_mode(1);
                app.set_ext_dialog_name(p.name.as_str().into());
                let version = match &p.replaces {
                    Some(old) if *old != p.version => {
                        format!("Updates version {old} to {}", p.version)
                    }
                    _ => format!("Version {}", p.version),
                };
                app.set_ext_dialog_version(version.as_str().into());
                app.set_ext_dialog_warnings(strings(&p.warnings));
                app.set_ext_dialog_details(strings(&p.permissions));
                let source = format!("From {}, {}", p.source, p.signing);
                app.set_ext_dialog_source(source.as_str().into());
                icon_path = p.icon.clone();
            }
            DialogView::Remove { name, icon, .. } => {
                app.set_ext_dialog_mode(2);
                app.set_ext_dialog_name(name.as_str().into());
                icon_path = icon.clone();
            }
            DialogView::Failed(why) => {
                app.set_ext_dialog_mode(3);
                app.set_ext_dialog_error(why.as_str().into());
            }
            DialogView::EndDownloads(files) => {
                app.set_ext_dialog_mode(4);
                app.set_ext_dialog_error(extensions::end_downloads_text(files).into());
            }
        }
        let icon = icon_path
            .as_ref()
            .and_then(|p| Self::ext_icon(&mut self.ext_icons, p));
        app.set_ext_dialog_has_icon(icon.is_some());
        app.set_ext_dialog_icon(icon.unwrap_or_default());
    }

    /// An extension's icon file, decoded once into `cache` (a file over [`EXT_ICON_MAX`] bytes, or not a PNG, gives
    /// none). The cache is passed alone, so the call can run while the shell is borrowed.
    fn ext_icon(
        cache: &mut HashMap<std::path::PathBuf, Option<slint::Image>>,
        path: &Path,
    ) -> Option<slint::Image> {
        if let Some(img) = cache.get(path) {
            return img.clone();
        }
        let img = e2e::read_small_bytes(path, EXT_ICON_MAX)
            .and_then(|b| slint_image(&b, png_image::ICON_MAX_PIXELS));
        cache.insert(path.to_path_buf(), img.clone());
        img
    }

    /// Hands what the shell wants of the extensions' thread to it.
    fn dispatch_ext(&mut self) {
        // The engine's version, once the backend reported it: the store is asked for packages it runs.
        if let (Some(w), Some(v)) = (&self.ext_worker, self.shell.runtime()) {
            w.engine_version(v);
        }
        for job in self.shell.take_ext_jobs() {
            match &self.ext_worker {
                Some(w) => w.send(job),
                None => log::warn!("extensions: the thread is not running"),
            }
        }
    }

    /// The toolbar's Back, Forward, Reload and Stop buttons: the one body their callbacks and the e2e's `nav-button`
    /// both run.
    fn nav_button(&mut self, nav: Nav) {
        self.hide_tip();
        let acts = self.shell.go(nav);
        self.apply(acts);
    }

    /// An extension's button, at its box in the window (logical pixels): its popup opens under it.
    fn ext_action(&mut self, index: usize, x: f32, y: f32, w: f32, h: f32) {
        let win = self.win_id;
        self.hide_tip();
        let scale = self
            .win
            .app
            .upgrade()
            .map_or(1.0, |a| a.window().scale_factor());
        let px = |v: f32| (v * scale).round() as i32;
        let anchor = fb_web::url::PhysRect {
            x: px(x),
            y: px(y),
            w: px(w),
            h: px(h),
        };
        self.shell.set_ui_scale(scale);
        let acts = self.shell.ext_action(index, anchor);
        self.apply(acts);
        // Which view is drawn over which, as the popup opens and a moment after (PR 16): the popup's view must be
        // above the page's. Logged for a popup that "does not open" on a person's PC; the second line comes even when
        // the popup closed at once.
        if self.shell.ext_popup_open() {
            let hwnd = self.win.hwnd;
            let order = move || fb_win::child_order::describe(&fb_win::child_order::children(hwnd));
            log::info!(
                "extensions: the toolbar popup: windows at the open, top first: {}",
                order()
            );
            slint::Timer::single_shot(Duration::from_millis(600), move || {
                with_win(win, move |c| {
                    let state = if c.shell.ext_popup_open() {
                        "open"
                    } else {
                        "closed"
                    };
                    log::info!(
                        "extensions: the toolbar popup ({state} after 600 ms): windows, top first: {}",
                        order()
                    );
                });
            });
        }
    }

    /// The frame around the toolbar popup follows it (PR 17): it shows with the popup, follows its box (its size
    /// follows the page) and goes with it. The view's own rounded corners are `fb-web`'s (`set_view_corners`).
    fn sync_popup_frame(&mut self, scale: f32) {
        let want = self.shell.popup_shown().map(|r| (r.x, r.y, r.w, r.h));
        match (want, self.win.popup_frame.as_mut()) {
            (None, _) => {
                if let Some(f) = self.win.popup_frame.take() {
                    f.close();
                }
            }
            (Some(r), Some(f)) => {
                if (f.rect != r || (f.scale - scale).abs() > f32::EPSILON)
                    && let Err(why) = f.update(self.win.hwnd, r, scale)
                {
                    log::warn!("extensions: the toolbar popup's frame: {why}");
                }
            }
            (Some(r), None) => match popup_frame::Frame::show(self.win.hwnd, r, scale) {
                Ok(f) => {
                    log::info!(
                        "extensions: the toolbar popup's frame shows (view's corners rounded: {})",
                        self.shell.popup_view_region().is_some()
                    );
                    self.win.popup_frame = Some(f);
                }
                Err(why) => log::warn!("extensions: the toolbar popup's frame: {why}"),
            },
        }
    }

    /// The click guard follows the shell's phase (PR 23 review): up over the page area while the shown view waits
    /// for its still, gone at once otherwise. A guard left behind would leave the page dead to clicks, so it is
    /// looked at on every sync and every 50 ms.
    fn sync_click_guard(&mut self, app: &AppWindow) {
        let scrolls = self.shell.pick_scrolling().is_some();
        if !click_guard::wanted(self.shell.phase(), scrolls) {
            if self.win.click_guard.take().is_some() {
                self.write_state();
            }
            return;
        }
        let p = page_rect(app);
        let area = (p.x, p.y, p.w, p.h);
        if let Some(g) = self.win.click_guard.as_mut() {
            if !g.follow(self.win.hwnd, area) {
                self.win.click_guard = None;
            }
            return;
        }
        match click_guard::ClickGuard::show(self.win.hwnd, area) {
            Ok(g) => {
                self.win.click_guard = Some(g);
                // The quick bar (Blur, Both) stays over the guard.
                self.raise_quick_window();
                self.write_state();
            }
            Err(why) => log::warn!("the page area's click guard could not show: {why}"),
        }
    }

    /// The glow's frames run while it shows (PR 25): started by a turn or a request, stopped by the frame that finds
    /// it gone.
    pub(crate) fn glow_kick(&mut self) {
        let win = self.win_id;
        if self.win.glow_timer.running() || !self.helper.glow.visible() {
            return;
        }
        // Windows' animation setting, read again at each glow (it can change while the app runs).
        self.helper.glow.set_reduced(glow::reduced_motion());
        self.win.glow_timer.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(16),
            move || with_win(win, Ctl::glow_frame),
        );
        self.write_state();
    }

    /// One frame of the glow and Claude's pointer: the model moves on, and the windows draw it over the page area
    /// while the page in front is shown live (not under a menu's still, not an internal page). Gone: the windows
    /// hide and the frames stop.
    fn glow_frame(&mut self) {
        self.win.glow_frames += 1;
        let host = &mut self.helper;
        // Waits and pointer asks whose answer never came (a tab closed, a view gone) end here too, so a lost one
        // cannot keep the rings grown (and the frames running) for good.
        host.prune(Instant::now());
        let now = host.glow_now();
        let busy = host.busy();
        let was_on = host.glow.on();
        let Some(look) = host.glow.frame(now, busy) else {
            host.pointer.hide();
            host.take_pointer_goes();
            // The windows, their pictures and the angle maps go with the glow (made again at the next turn).
            self.win.glow_win = None;
            self.win.glow_timer.stop();
            self.write_state();
            return;
        };
        let ended = was_on && !host.glow.on();
        let reduced = host.glow.reduced();
        let Some(app) = self.win.app.upgrade() else {
            return;
        };
        // In a split the glow goes around the focused pane.
        let p = if self.shell.split_shown().is_some() {
            self.shell.focused_box()
        } else {
            page_rect(&app)
        };
        let scale = app.window().scale_factor();
        let s = f64::from(scale);
        // The points are the page's own pixels.
        let of_page = s * self.shell.shown_zoom();
        let host = &mut self.helper;
        for (x, y, press) in host.take_pointer_goes() {
            // A first point comes in from the right edge's middle, where the glow comes in.
            let enter = (f64::from(p.w) - 1.0, f64::from(p.h) / 2.0);
            host.pointer
                .go(now, (x * of_page, y * of_page), press, enter, reduced);
        }
        if !host.glow.on() {
            host.pointer.hide();
        }
        // An extension's toolbar popup is a view above the page, not an overlay (the phase stays live), and the
        // glow's windows would sit above it: hidden while one is open.
        let show = p.w > 0
            && p.h > 0
            && self.shell.phase() == fb_web::url::Phase::Live
            && (self.shell.active()).is_some_and(|t| self.helper.work_icons.contains_key(t))
            && self.shell.internal_page().is_none()
            && !self.shell.ext_popup_open();
        if !show {
            if let Some(w) = self.win.glow_win.as_mut() {
                w.hide();
            }
        } else {
            if self.win.glow_win.is_none() && !self.win.glow_failed {
                match glow_window::GlowWindows::new(self.win.hwnd) {
                    Ok(w) => self.win.glow_win = Some(w),
                    Err(why) => {
                        self.win.glow_failed = true;
                        log::warn!("the glow's windows could not be made: {why}");
                    }
                }
            }
            let detached = self
                .win
                .term
                .window
                .as_ref()
                .and_then(|t| term_glue::hwnd_of_window(t.window()));
            let host = &mut self.helper;
            if let Some(w) = self.win.glow_win.as_mut() {
                w.keep_below(detached);
                let area = (p.x, p.y, p.w, p.h);
                let pointer = if host.pointer.shown() {
                    let k = host.pointer.ripple(now);
                    Some((host.pointer.at(now), k))
                } else {
                    None
                };
                w.frame(area, scale, &look, pointer);
            }
        }
        // The e2e reads the glow a few times a second (counted in the model's frames, so also while it is hidden),
        // and at once when the turn ends.
        if self.hook.is_some() && (ended || self.win.glow_frames.is_multiple_of(8)) {
            self.write_state();
        }
    }

    /// The glow's facts for the e2e: the model and the windows.
    fn glow_facts(&self) -> serde_json::Value {
        let mut v = self.helper.glow_json();
        v["windows"] = self
            .win
            .glow_win
            .as_ref()
            .map_or(serde_json::Value::Null, glow_window::GlowWindows::facts);
        v["shown"] = serde_json::json!(
            self.win
                .glow_win
                .as_ref()
                .is_some_and(glow_window::GlowWindows::shown)
        );
        v["failed"] = serde_json::json!(self.win.glow_failed);
        v
    }

    /// Hands what the shell wants of the ad blocker to its thread.
    fn dispatch_adblock(&mut self) {
        for op in self.shell.take_adblock_ops() {
            match (op, &self.adblock) {
                (shield::AdblockOp::Save(s), Some(w)) => w.save_switches(&s),
                (shield::AdblockOp::Refresh, Some(w)) => w.refresh_now(),
                (_, None) => log::warn!("the ad blocker's thread is not running"),
            }
        }
    }

    /// Hands what the shell wants of the store to the store's thread. A read's answer comes back on the
    /// window's thread.
    fn dispatch_store(&mut self) {
        for op in self.shell.take_store_ops() {
            match op {
                StoreOp::Write(w) => self.db.write(w),
                StoreOp::Read { token, read } => self.db.read(
                    read,
                    Box::new(move |answer| {
                        let _ = slint::invoke_from_event_loop(move || {
                            with_app(move |c| {
                                if c.shell.on_store(token, answer) {
                                    c.sync();
                                }
                            })
                        });
                    }),
                ),
            }
        }
    }

    /// A site's mark for a record of `url`: its icon when one was seen this session, else its letter (from its host,
    /// else from `title`) and that letter's colour. `side` is the width the icon is drawn at ([`MARK_ROW`] and so on).
    fn site_mark(&self, url: &str, title: &str, side: f32) -> SiteMark {
        let host = page_look::host_of(url);
        let key = if host.is_empty() {
            title
        } else {
            host.as_str()
        };
        let (r, g, b) = page_look::mark_colour(key);
        SiteMark {
            icon: self
                .site_icons
                .get(&host)
                .or_else(|| self.saved_mark(&host))
                .map(|i| {
                    if side < MARK_ROW {
                        i.small
                    } else if side > MARK_ROW {
                        i.large
                    } else {
                        i.row
                    }
                }),
            letter: page_look::monogram(key),
            tint: slint::Color::from_rgb_u8(r, g, b),
        }
    }

    /// The mark of a site seen in an earlier run: its saved icon, decoded as it is first shown.
    fn saved_mark(&self, host: &str) -> Option<MarkIcons> {
        let png = self.saved_icons.get(host)?;
        let scale = self
            .win
            .app
            .upgrade()
            .map_or(1.0, |app| app.window().scale_factor());
        self.saved_marks
            .borrow_mut()
            .entry((host.to_string(), icon_px(MARK_ROW, scale)))
            .or_insert_with(|| mark_icons(png, scale))
            .clone()
    }

    /// The disk's icons arrived (soon after the start): the tiles, bookmarks and history rows take them.
    fn icons_loaded(&mut self, list: Vec<fb_store::Icon>) {
        for i in list {
            // One seen in this run already is newer than the disk's.
            self.saved_icons.entry(i.host).or_insert(i.png);
        }
        self.site_icons_gen += 1;
        self.ntp_push_tiles("");
        self.each_window(Ctl::sync);
    }

    /// After a delete from the history: the icons and the zooms of the sites it no longer holds go, in memory and on
    /// disk, bar the bookmarked, pinned and added ones. After a bookmark or a pin gone only icons go.
    fn forget_icons(&mut self) {
        let Some(left) = self.shell.take_remaining() else {
            return;
        };
        let mut keep = left.hosts;
        keep.extend(self.shell.kept_hosts());
        keep.extend(
            self.win
                .newtab
                .prefs
                .added
                .iter()
                .map(|u| page_look::host_of(u)),
        );
        self.saved_icons.retain(|h, _| keep.contains(h));
        self.site_icons.retain(|h| keep.contains(h));
        self.ntp.keep_icons(&keep);
        if left.cut {
            self.shell.forget_zooms(&keep);
        }
        self.icon_store.retain(keep);
        self.saved_marks.borrow_mut().clear();
        self.site_icons_gen += 1;
        self.ntp_push_tiles("");
    }

    /// Shows the records: the star, the suggestions, the history page, the bookmarks and their menu.
    fn show_records(&mut self, app: &AppWindow, v: &ShellView) {
        self.forget_icons();
        app.set_can_star(v.can_star);
        app.set_starred(v.starred);
        let now = library::now_ms();
        let mut offsets = page_look::Offsets::default();
        let now_offset = offsets.at(now);
        let records = self.shell.records_key();
        let today = self
            .shell
            .library()
            .history_open()
            .then(|| page_look::local_day(now, now_offset));
        let key = Some((records, today, self.site_icons_gen));
        if key == self.win.shown.key {
            return;
        }
        self.win.shown.key = key;
        let v = self.shell.records();
        // The open tabs' rows first (the centered bar's "Switch to tab"), then the records'; the selection counts
        // over both.
        let rows = v
            .tab_hits
            .iter()
            .map(|t| (t.url.as_str(), t.title.as_str(), false, true))
            .chain(
                v.suggestions
                    .iter()
                    .map(|s| (s.url.as_str(), s.title.as_str(), s.bookmarked, false)),
            );
        // The centered bar's empty field: "Recent" over the recent pages, "Bookmarks" over the bookmarks after them.
        let head = |i: usize| match v.recent_rows {
            Some(n) if i == 0 && n > 0 => "Recent",
            Some(n) if i == n => "Bookmarks",
            _ => "",
        };
        let mut lead = 0;
        let suggestions: Vec<SuggestRow> = rows
            .enumerate()
            .map(|(i, (url, title, bookmarked, tab))| {
                let mark = self.site_mark(url, title, MARK_LARGE);
                let head = head(i);
                if !head.is_empty() {
                    lead += 1;
                }
                let [title_pre, title_hit, title_post] =
                    suggest_hit::split(if title.is_empty() { url } else { title }, &v.query);
                let [url_pre, url_hit, url_post] = suggest_hit::split(url, &v.query);
                SuggestRow {
                    head: head.into(),
                    lead,
                    title_pre: title_pre.into(),
                    title_hit: title_hit.into(),
                    title_post: title_post.into(),
                    url_pre: url_pre.into(),
                    url_hit: url_hit.into(),
                    url_post: url_post.into(),
                    title: title.into(),
                    url: url.into(),
                    bookmarked,
                    selected: v.suggest_selected == Some(i),
                    tab,
                    has_icon: mark.icon.is_some(),
                    icon: mark.icon.unwrap_or_default(),
                    letter: mark.letter.into(),
                    tint: mark.tint,
                }
            })
            .collect();
        if suggestions != self.win.shown.suggestions {
            app.set_suggestions(slint::ModelRc::new(slint::VecModel::from(
                suggestions.clone(),
            )));
            self.win.shown.suggestions = suggestions;
        }
        if v.autofill != self.win.shown.fill {
            if let Some((typed, full)) = &v.autofill {
                self.win.shown.fill_gen = self.win.shown.fill_gen.wrapping_add(1);
                app.set_fill_typed(typed.as_str().into());
                app.set_fill_text(full.as_str().into());
                app.set_fill_from(i32::try_from(typed.len()).unwrap_or(0));
                app.set_fill_to(i32::try_from(full.len()).unwrap_or(0));
                app.set_fill_gen(self.win.shown.fill_gen);
            }
            self.win.shown.fill = v.autofill.clone();
        }
        let open = v.history.is_some();
        if open != self.win.shown.history_open {
            app.set_history_open(open);
            self.win.shown.history_open = open;
        }
        let history: Vec<HistRow> = v
            .history
            .as_ref()
            .map(|h| {
                let mut last_day = String::new();
                h.entries
                    .iter()
                    .map(|e| {
                        // Each visit by the clock of its own time (summer time or not then).
                        let offset = offsets.at(e.last_visit);
                        let day = page_look::day_label(e.last_visit, offset, now, now_offset);
                        let first = day != last_day;
                        last_day.clone_from(&day);
                        let mark = self.site_mark(&e.url, &e.title, MARK_ROW);
                        HistRow {
                            title: e.title.as_str().into(),
                            url: e.url.as_str().into(),
                            host: page_look::host_of(&e.url).as_str().into(),
                            when: page_look::clock(e.last_visit, offset).into(),
                            day: day.as_str().into(),
                            first,
                            has_icon: mark.icon.is_some(),
                            icon: mark.icon.unwrap_or_default(),
                            letter: mark.letter.into(),
                            tint: mark.tint,
                        }
                    })
                    .collect()
            })
            .unwrap_or_default();
        set_rows(&self.win.history_model, history, |a, b| a.url == b.url);
        app.set_history_loaded(v.history.as_ref().is_some_and(|h| h.loaded));
        app.set_history_error(
            v.history
                .as_ref()
                .and_then(|h| h.error.as_deref())
                .unwrap_or_default()
                .into(),
        );
        app.set_store_error(
            self.shell
                .library()
                .bookmarks_error()
                .unwrap_or_default()
                .into(),
        );
        let bookmarks: Vec<BookmarkItem> = v
            .bookmarks
            .iter()
            .map(|b| {
                let mark = self.site_mark(&b.url, &b.title, MARK_SMALL);
                BookmarkItem {
                    title: b.title.as_str().into(),
                    folder: b.folder,
                    open: b.open,
                    inner: b.inner,
                    has_icon: mark.icon.is_some(),
                    icon: mark.icon.unwrap_or_default(),
                    letter: mark.letter.into(),
                    tint: mark.tint,
                }
            })
            .collect();
        set_rows(&self.win.bookmark_model, bookmarks, |a, b| {
            a.title == b.title && a.folder == b.folder && a.inner == b.inner
        });
        let menu: Vec<slint::SharedString> =
            v.bookmark_menu.iter().map(|m| m.as_str().into()).collect();
        if menu != self.win.shown.menu
            || (app.get_bookmark_menu_x(), app.get_bookmark_menu_y()) != self.win.bookmark_menu_at
                && !menu.is_empty()
        {
            app.set_bookmark_menu_x(self.win.bookmark_menu_at.0);
            app.set_bookmark_menu_y(self.win.bookmark_menu_at.1);
            app.set_bookmark_menu_glyphs(slint::ModelRc::new(slint::VecModel::from(
                v.bookmark_menu_glyphs
                    .iter()
                    .map(|g| (*g).into())
                    .collect::<Vec<slint::SharedString>>(),
            )));
            app.set_bookmark_menu_items(slint::ModelRc::new(slint::VecModel::from(menu.clone())));
            self.win.shown.menu = menu;
        }
    }

    /// Takes the still's cover away, if one shows, and notes why (PR 15).
    fn end_cover(&mut self, why: &'static str) {
        if let Some(c) = self.win.cover.take() {
            log::debug!(target: diag::TARGET, "still cover down ({why})");
            let shown = wall_ms()
                .saturating_sub(u64::try_from(c.shown_at.elapsed().as_millis()).unwrap_or(0));
            let facts = (c.hidden_after, Some(c.view_at_show));
            c.close();
            self.note_cover(shown, why, facts);
            self.win.cover_timer.stop();
            if let Some(app) = self.win.app.upgrade() {
                app.set_page_bare(true);
            }
            // The link popup waits for this. Another cover may take its place at once: looked at after this turn.
            if self.shell.glance().is_some() {
                let win = self.win_id;
                slint::Timer::single_shot(Duration::ZERO, move || with_win(win, Ctl::sync));
            }
        }
    }

    /// Adds a line to the covers' log (the e2e reads it): when the cover showed and went (wall clock ms), why it
    /// went, the ms from its show until the view was seen hidden, and whether the view was seen shown at the show.
    fn note_cover(
        &mut self,
        shown: u64,
        why: &str,
        (hidden_after, view_at_show): (Option<u64>, Option<bool>),
    ) {
        if self.win.cover_log.len() >= 16 {
            self.win.cover_log.remove(0);
        }
        self.win.cover_log.push(serde_json::json!([
            shown,
            wall_ms(),
            why,
            hidden_after,
            view_at_show
        ]));
    }

    /// Looks each tick whether the view's window is really hidden and the window has begun frames since
    /// ([`still_cover::Cover::look`]): then, or after [`still_cover::COVER_MAX`], the cover goes. Until then the
    /// page area is drawn again each tick, as a frame drawn before the view was really gone may have been lost.
    fn watch_cover(&mut self) {
        let win = self.win_id;
        self.win.cover_timer.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(16),
            move || {
                with_win(win, |c| {
                    let hwnd = c.win.hwnd;
                    let Some(cover) = &mut c.win.cover else {
                        c.win.cover_timer.stop();
                        return;
                    };
                    if let Some(why) = cover.look(hwnd) {
                        if why == "timeout" {
                            log::info!("the still's cover went by its time-out");
                        }
                        c.end_cover(why);
                        c.stamp_bar();
                        c.write_state();
                    } else if let Some(app) = c.win.app.upgrade() {
                        app.set_still_repaint(app.get_still_repaint().wrapping_add(1));
                        ask_frame(&app);
                    }
                });
            },
        );
    }

    /// A section of the settings page's list (PR 28, renumbered in look round H3: `settings_nav`). Privacy and Shield
    /// and Extensions are the pages that had their own buttons, shown in the same frame; the rest are the settings
    /// page's own.
    pub(crate) fn settings_section(&mut self, i: i32) {
        let page = match i {
            settings_nav::EXTENSIONS => shell::InternalPage::Extensions,
            settings_nav::SHIELD => shell::InternalPage::Shield,
            _ => {
                if let Some(app) = self.win.app.upgrade() {
                    app.set_settings_sub(settings_nav::own_section(i));
                }
                shell::InternalPage::Settings
            }
        };
        let acts = self.shell.open_section(page);
        self.apply(acts);
    }

    /// Shows the shell's state in the window and writes the e2e state.
    fn sync(&mut self) {
        let span = diag::span("sync");
        self.sync_window();
        drop(span);
        if diag::synced() {
            let _ = slint::invoke_from_event_loop(diag::turn);
        }
    }

    fn sync_window(&mut self) {
        let Some(app) = self.win.app.upgrade() else {
            return;
        };
        // This sync shows whatever a later one was owed for.
        SYNC_OWED.take();
        // The first page area reaches the shell before the controller can hear `page-moved`.
        self.shell.set_ui_scale(app.window().scale_factor());
        self.sync_popup_frame(app.window().scale_factor());
        self.sync_click_guard(&app);
        self.sync_page_full(&app);
        let v = self.shell.view();
        // The rows: changed ones are set in place, so a row being pressed keeps its state.
        self.show_tiles(&app, &v.rows);
        self.show_icon_pick(&app);
        let listed = &v.rows[self.win.tiles.shown..];
        let mut rows: Vec<TabRow> = listed.iter().map(|r| self.row(r)).collect();
        self.sync_tab_motion(&app, listed, &mut rows);
        if rows.len() == self.win.rows.row_count() {
            for (i, r) in rows.into_iter().enumerate() {
                if self.win.rows.row_data(i).as_ref() != Some(&r) {
                    self.win.rows.set_row_data(i, r);
                }
            }
        } else {
            self.win.rows.set_vec(rows);
        }
        let ids = self.shell.all_tab_ids();
        let live: std::collections::HashSet<&str> = ids.iter().map(String::as_str).collect();
        self.icons.retain(|id, _| live.contains(id.as_str()));
        let collapsed = v.sidebar == SidebarMode::Collapsed;
        app.set_collapsed(collapsed);
        self.aim_slide(&app, collapsed);
        app.set_carrying(self.shell.dragging());
        app.set_url(v.address.as_str().into());
        // Another tab in front: the field shows its address, even while it holds the keys (the text typed
        // belonged to the tab before).
        let front = self.shell.active().map(str::to_string);
        if front != self.win.front {
            self.win.front = front;
            app.invoke_show_address();
            // A tooltip belongs to where the pointer was: a new front tab ends it, its window and any wait for one.
            self.win.tip_want = None;
            self.win.tip_timer.stop();
            self.close_tip_window();
            app.set_tip_shown(false);
            // Another switch ends a slide under way (its picture is of a tab no longer the one left).
            self.end_tab_slide("switch");
            repaint_page_area(&app);
        } else {
            show_page_address(&app, &v.address);
        }
        if let Some((from, to)) = self.shell.take_switch() {
            let _span = diag::span("tab-effect");
            self.try_tab_slide(&app, &v, &from, &to);
        }
        if self.win.tab_slide.is_some()
            && (self.win.cover.is_some()
                || self.shell.phase() != fb_web::url::Phase::Live
                || self.shell.omni() != shell::Omni::Closed)
        {
            self.end_tab_slide("overlay");
        }
        // The toolbar field without the keys or typed text shows the page, untouched: an Enter on an internal page's
        // name after it is the name again (the centered bar keeps what is typed in it while it is open).
        if !address_held(&app) && self.shell.omni() == shell::Omni::Closed {
            self.shell.address_reset();
        }
        app.set_loading(v.loading);
        app.set_can_back(v.can_back);
        app.set_can_forward(v.can_forward);
        app.set_security(match v.security {
            Security::None => 0,
            Security::Secure => 1,
            Security::Plain | Security::Broken => 2,
        });
        app.set_window_title(v.window_title.as_str().into());
        app.set_tab_slide(self.tab_effect);
        app.set_tab_colours(self.tint_prefs.on);
        app.set_tab_colours_strength(self.tint_prefs.intensity.index());
        app.set_menu_open(v.menu.is_some());
        if let Some(i) = v.menu {
            app.set_menu_pinned(v.rows.get(i).is_some_and(|r| r.pinned));
            app.set_menu_can_sleep(v.rows.get(i).is_some_and(|r| r.can_sleep));
            app.set_menu_keep_awake(v.rows.get(i).is_some_and(|r| r.keep_awake));
            app.set_menu_can_split(v.rows.get(i).is_some_and(|r| r.can_split));
            app.set_menu_in_split(v.rows.get(i).is_some_and(|r| r.in_split));
            app.set_menu_can_move(self.shell.tabs().all_tabs().count() > 1);
            app.set_menu_web_tab(v.rows.get(i).is_some_and(|r| r.web_tab));
            app.set_menu_has_link(v.rows.get(i).is_some_and(|r| r.has_link));
            app.set_menu_muted(v.rows.get(i).is_some_and(|r| r.muted));
            app.set_menu_can_room(self.shell.tabs().has_rooms());
            app.set_menu_tile(v.rows.get(i).is_some_and(|r| r.tile));
            app.set_menu_tile_away(v.rows.get(i).is_some_and(|r| r.tile_away));
            app.set_menu_can_tile(self.tiles_on && v.rows.get(i).is_some_and(|r| r.can_tile));
        }
        self.show_split(&app, v.split.as_ref());
        let glance = v.glance.as_ref();
        app.set_glance_open(glance.is_some());
        app.set_glance_leaving(glance.is_some_and(|g| g.leaving));
        app.set_glance_can_split(glance.is_some_and(|g| g.can_split));
        if let Some(g) = glance {
            app.set_glance_card(PaneBox {
                x: g.card.x,
                y: g.card.y,
                w: g.card.w,
                h: g.card.h,
            });
        }
        self.sync_drag(&app);
        // A bar set to Blur or Both shows the still blurred (`backdrop_glue`): made once per still on a thread of its
        // own; the view stays up until it comes (the shell waits for it), and the sharp still is decoded only when
        // the blurred one is not wanted, could not be made, or is late after the view hid anyway. While the view still
        // shows, it is decoded on a thread of its own and the shell waits for it the same way.
        let blur = self.still_wants_blur();
        let covering = self.shell.covering();
        let (png, generation) = self.shell.still();
        let has_png = png.is_some();
        let no_png = png.is_none();
        let blurred = if blur && has_png {
            self.win.backdrop.blurred(generation).map(|b| b.cloned())
        } else {
            None
        };
        let blur_waiting = blur && has_png && self.win.backdrop.waiting(generation);
        let mut blur_src = None;
        let mut decode_src = None;
        if no_png {
            // No still (the overlay closed): its pixels are let go, here and in the window.
            if self.win.still.1.is_some() {
                self.win.still = (generation, None);
                app.set_still(slint::Image::default());
            }
            self.win.backdrop.forget();
        } else {
            if blur && blurred.is_none() && !blur_waiting {
                blur_src = self.still_src();
            }
            let sharp_needed =
                !blur || matches!(blurred, Some(None)) || (blur_waiting && covering.is_none());
            if sharp_needed && self.win.still.0 != generation {
                if covering.is_some() {
                    // Copied once: not again while its decode runs.
                    decode_src = self
                        .still_src()
                        .filter(|_| !self.win.backdrop.decoding(generation));
                } else {
                    // The view is hidden already: the page area must not stay bare for a thread's answer.
                    let ready = self
                        .still_src()
                        .and_then(|s| s.decode(png_image::STILL_MAX_PIXELS))
                        .and_then(still_cover::Ready::of);
                    self.win.still = (generation, ready.map(still_cover::Picture::from));
                }
            }
        }
        let sharp = self
            .win
            .still
            .1
            .clone()
            .filter(|_| self.win.still.0 == generation);
        let shown = match blurred {
            Some(Some(img)) => Some(img),
            _ => sharp,
        };
        if let Some(src) = blur_src {
            self.start_blur(generation, src);
        }
        if let Some(src) = decode_src {
            self.start_decode(generation, src);
        }
        let making = (blur && has_png && self.win.backdrop.waiting(generation))
            || (shown.is_none() && self.win.backdrop.decoding(generation));
        let picture = has_png && shown.is_some();
        app.set_has_still(picture);
        if let Some(p) = shown.as_ref().filter(|_| picture) {
            app.set_still(p.image.clone());
        }
        // The still arrived and is decoded (PR 15): its cover goes over the page area first, then the view is told
        // to hide and the window draws the still in its place, in the frames that follow; the cover goes once the
        // view's window is really hidden and the window has drawn since (`still_cover`).
        let mut show_still = v.show_still;
        if let Some(token) = covering.filter(|_| making) {
            // The still's picture is being made: the view stays up a little longer for it.
            self.shell.cover_wait(token, backdrop_glue::BLUR_WAIT);
        } else if let Some(token) = covering {
            let r = page_rect(&app);
            let tab = self.shell.active().unwrap_or_default().to_string();
            let cover = shown
                .as_ref()
                .filter(|_| picture)
                .map(|p| p.pixels.as_ref())
                .ok_or("no-picture")
                .and_then(|px| {
                    still_cover::Cover::show(
                        self.win.hwnd,
                        self.win_id.0,
                        &tab,
                        (r.x, r.y, r.w, r.h),
                        px,
                    )
                });
            self.end_cover("replaced");
            let covered = match cover {
                Ok(c) => {
                    log::debug!(target: diag::TARGET, "still cover up tab={}", c.tab);
                    self.win.cover = Some(c);
                    // The quick bar (Blur, Both) stays over the still's cover.
                    self.raise_quick_window();
                    true
                }
                Err(why) => {
                    log::info!("no cover for the still: {why}");
                    self.note_cover(wall_ms(), &format!("no-cover: {why}"), (None, None));
                    false
                }
            };
            if self.shell.hide_behind_still(token, covered) {
                show_still = true;
                repaint_page_area(&app);
                if self.win.cover.is_some() {
                    self.watch_cover();
                }
            }
        } else if let Some(c) = &self.win.cover {
            if self.shell.phase() != fb_web::url::Phase::Still {
                // The overlay closed before the cover went.
                self.end_cover("closed");
            } else if self.shell.active() != Some(c.tab.as_str()) {
                // Another tab came to the front: the cover shows the old one's still.
                self.end_cover("tab");
            }
        }
        if self.shell.take_reveal_request() {
            reveal_after_draw(&app, self.win_id);
        }
        if self.shell.take_uncovered_hide() {
            // The view hid by the shell's time-out, with no cover: the page area is drawn again as after any hide.
            repaint_page_area(&app);
        }
        app.set_show_still(show_still);
        app.set_page_bare(self.win.cover.is_none());
        self.glance_begins(&app);
        app.set_omni_open(v.omni);
        self.sync_quick_window();
        self.stamp_bar();
        self.show_now_playing(&app, &v);
        app.set_ext_bubble(v.ext_bubble.as_deref().unwrap_or_default().into());
        self.show_find_and_downloads(&app, &v);
        self.show_shield(&app, &v);
        self.show_extensions(&app, &v);
        app.set_settings_open(v.settings_open);
        app.set_setup_open(v.setup_open);
        self.sync_chat(&app);
        self.show_setup_art(&app, v.setup_open);
        self.show_term_prefs(&app, v.settings_open);
        self.show_quick_key(&app, v.settings_open);
        self.show_backdrop(&app, v.settings_open);
        self.show_default_browser(&app, v.settings_open);
        self.show_newtab(&app, &v);
        self.show_crash(&app);
        self.show_appearance(&app);
        self.show_window_look(&app);
        app.set_helper_actions(self.helper.actions());
        app.set_helper_glow(self.helper.show_glow);
        self.show_toolbar(&app);
        self.show_rooms(&app);
        self.show_records(&app, &v);
        // After the records: it takes their rows. Before them, the bar showed each list one sync late, or not at all.
        self.sync_omni_window();
        self.dispatch_ext();
        self.dispatch_store();
        self.dispatch_adblock();
        self.sync_menu_window();
        self.persist();
        self.save_zoom();
        self.save_owed();
        self.say_in_full(&app);
        {
            // Only under `--e2e`: apart, so a `sync` time can be read without it.
            let _span = self.hook.is_some().then(|| diag::span("e2e-state"));
            self.write_state();
        }
        // A Ctrl+Tab press starts the switcher's wait (or steps a bar already up) at once, not on the next tick.
        self.switcher_tick();
        self.sync_others_soon();
    }

    /// An action of a tab is not done after two seconds: what the window shows then (ids and numbers only).
    fn log_stuck(&mut self) {
        let tabs = diag::overdue();
        if tabs.is_empty() {
            return;
        }
        let front = self.shell.active().unwrap_or_default().to_string();
        let view = self.shell.view_probe(&front).map_or_else(
            || "none".to_string(),
            |p| {
                let b = p.bounds;
                format!(
                    "visible={} bounds={},{},{}x{}",
                    p.visible, b.x, b.y, b.w, b.h
                )
            },
        );
        log::warn!(
            target: diag::TARGET,
            "not done after 2 s: tabs={} front={front} view={view} phase={:?} cover={} effect={} stills_open={}",
            tabs.join(","),
            self.shell.phase(),
            self.win.cover.is_some(),
            self.win.tab_slide.is_some(),
            diag::stills_open()
        );
    }

    // ---- the tab switch's slide (look G2, 9.14C) ----

    /// The front tab changed from `from` to `to` between two web pages: their two pictures are laid over the page
    /// area and move, when every guard in [`tab_slide::skip`] says they may, else the switch stays instant.
    fn try_tab_slide(&mut self, app: &AppWindow, v: &ShellView, from: &str, to: &str) {
        let r = page_rect(app);
        let idx = |id: &str| v.rows.iter().position(|row| row.id == id);
        let dir = tab_slide::direction(idx(from), idx(to));
        let guards = tab_slide::Guards {
            enabled: self.tab_effect,
            e2e: self.e2e && !self.e2e_motion,
            reduced: app.global::<Motion>().get_reduce(),
            placed: dir.is_some(),
            busy: self.win.cover.is_some()
                || self.win.tab_slide.is_some()
                || self.win.slide.running()
                || self.shell.walking()
                || self.shell.phase() != fb_web::url::Phase::Live
                || self.shell.omni() != shell::Omni::Closed
                || r.w <= 0
                || r.h <= 0,
        };
        if let Some(why) = tab_slide::skip(&guards) {
            self.win.tab_slide_last = format!("skip: {why}");
            return;
        }
        let Some(dir) = dir else {
            return;
        };
        // A page's real picture when there is a good one, else the stand-in: ground and the tab's own colour.
        let ground = theme_glue::page_look(&self.theme.look()).background;
        let now = Instant::now();
        let picture = |id: &str| {
            let pic = self.shell.slide_picture(id, now);
            let kind = tab_slide::cover_kind(pic.as_ref().map(|m| m.size()), (r.w, r.h));
            let real = pic
                .filter(|_| kind == tab_slide::CoverKind::Picture)
                .and_then(|m| m.pixels())
                .and_then(|m| still_cover::StillPixels::from_rgba(m.width, m.height, m.pixels));
            if let Some(s) = real {
                return (s, tab_slide::CoverKind::Picture);
            }
            let colour = v
                .rows
                .iter()
                .find(|row| row.id == id)
                .map_or((ground[0], ground[1], ground[2]), |row| {
                    tab_slide::stand_in_accent(&row.url, &row.title, ground)
                });
            (
                tab_slide::sweep_pixels(colour, ground, dir),
                tab_slide::CoverKind::Sweep,
            )
        };
        let (old, new) = (picture(from), picture(to));
        match tab_slide::Running::start(
            self.win.hwnd,
            (r.x, r.y, r.w, r.h),
            to,
            dir,
            (&old.0, &new.0),
            ground,
        ) {
            Ok(mut run) => {
                run.woke =
                    self.shell.page_of(to).is_some_and(|p| !p.ready) || self.shell.ntp_waiting(to);
                log::debug!(target: diag::TARGET, "effect windows up tab={to}");
                self.win.tab_slide = Some(run);
                self.win.tab_slide_last = format!("running: {}, {}", old.1.word(), new.1.word());
                self.start_tab_slide_timer();
            }
            Err(why) => self.win.tab_slide_last = format!("skip: {why}"),
        }
    }

    /// Ends the slide under way (its window goes) and notes why.
    fn end_tab_slide(&mut self, why: &str) {
        if self.win.tab_slide.take().is_some() {
            log::debug!(target: diag::TARGET, "effect windows down ({why})");
            self.win.tab_slide_last = format!("ended: {why}");
        }
        self.win.tab_slide_timer.stop();
    }

    /// The 16 ms tick of the slide: its picture takes its place, or it ends.
    fn on_tab_slide_frame(&mut self) {
        let _span = diag::span("frame-tab-effect");
        let Some(mut run) = self.win.tab_slide.take() else {
            self.win.tab_slide_timer.stop();
            return;
        };
        let moved = self.win.app.upgrade().is_none_or(|app| {
            let r = page_rect(&app);
            (r.x, r.y, r.w, r.h) != run.area
        });
        let gone = self.shell.active() != Some(run.to.as_str());
        let why = if moved {
            Some("moved")
        } else if gone {
            Some("tab")
        } else {
            let loaded = !run.woke
                || (!self.shell.ntp_waiting(&run.to)
                    && self
                        .shell
                        .page_of(&run.to)
                        .is_some_and(|p| p.ready && !p.loading));
            let seen = loaded && still_cover::view_shows(self.win.hwnd, run.area);
            run.step(self.slide_now(), seen)
        };
        match why {
            None => self.win.tab_slide = Some(run),
            Some(why) => {
                drop(run);
                log::debug!(target: diag::TARGET, "effect windows down ({why})");
                self.win.tab_slide_last = format!("ended: {why}");
                self.win.tab_slide_timer.stop();
            }
        }
    }

    fn start_tab_slide_timer(&mut self) {
        let win = self.win_id;
        self.win.tab_slide_timer.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(SLIDE_STEP_MS),
            move || with_win(win, Ctl::on_tab_slide_frame),
        );
    }

    /// The settings page's "Tab switch effect" switch: flipped, in force at once and saved.
    pub(crate) fn toggle_tab_effect(&mut self) {
        let on = !self.tab_effect;
        self.tab_effect = on;
        if !on {
            self.end_tab_slide("off");
        }
        let file = self.tab_effect_file.clone();
        settings_writer::later(
            "the tab switch effect",
            move || settings_file::update(&file, tab_slide::SETTINGS_KEY, serde_json::json!(on)),
            move |c, _| {
                // Not saved: the switch goes back to what the file holds.
                c.tab_effect = !on;
                c.sync();
            },
        );
        self.sync();
    }

    // ---- tab row motion (look G1) ----

    /// The shell's rows reach the motion: it hands back each row's offset, unborn and bump, and the ghost rows.
    /// Off (plain rows, no ghosts) under `--e2e` and when the window's motions are reduced.
    fn sync_tab_motion(&mut self, app: &AppWindow, listed: &[RowView], rows: &mut [TabRow]) {
        let carried = self.shell.carry_id().map(str::to_string);
        self.win.tab_ins = listed
            .iter()
            .map(|r| tab_motion::RowIn {
                id: r.id.clone(),
                pinned: r.pinned,
                offset: f64::from(r.offset),
                carried: carried.as_deref() == Some(r.id.as_str()),
            })
            .collect();
        for r in rows.iter() {
            self.win.tab_cache.insert(r.id.to_string(), r.clone());
        }
        // Another room's rows are not these ones moved: they stand in their places at once.
        let same_room = !self.shell.take_room_switched();
        let enabled =
            same_room && (!self.e2e || self.e2e_motion) && !app.global::<Motion>().get_reduce();
        let now = self.slide_now();
        self.win.tab_motion.update(&self.win.tab_ins, now, enabled);
        let keep: std::collections::HashSet<String> = self
            .win
            .tab_ins
            .iter()
            .map(|r| r.id.clone())
            .chain(
                self.win
                    .tab_motion
                    .closed_ids()
                    .into_iter()
                    .map(str::to_string),
            )
            .collect();
        self.win.tab_cache.retain(|id, _| keep.contains(id));
        let out = self.win.tab_motion.rows();
        if out.len() == rows.len() {
            for (r, o) in rows.iter_mut().zip(out) {
                r.offset = o.offset as f32;
                r.unborn = o.unborn as f32;
                r.bump = o.bump as f32;
            }
        }
        self.show_tab_ghosts(app);
        if self.win.tab_motion.running() {
            ask_frame(app);
            self.start_tab_timer();
        } else {
            self.win.tab_timer.stop();
        }
    }

    fn show_tab_ghosts(&self, app: &AppWindow) {
        let ghosts: Vec<GhostRow> = self
            .win
            .tab_motion
            .ghosts()
            .iter()
            .filter_map(|g| {
                let mut tab = self.win.tab_cache.get(&g.id)?.clone();
                tab.offset = 0.0;
                tab.unborn = 0.0;
                tab.bump = 0.0;
                Some(GhostRow {
                    tab,
                    x: g.x as f32,
                    y: g.y as f32,
                    f: g.f as f32,
                })
            })
            .collect();
        if ghosts.is_empty() && self.win.tab_ghosts.row_count() == 0 {
            // Nothing before, nothing now.
        } else {
            self.win.tab_ghosts.set_vec(ghosts);
        }
        app.set_tab_tail(self.win.tab_motion.tail() as f32);
    }

    /// A frame begins (or the 16 ms step ticks): the rows' motion takes its place. True while more is owed.
    fn on_tab_frame(&mut self) -> bool {
        let _span = fb_win::diag::span("frame-rows");
        if !self.win.tab_motion.running() {
            self.win.tab_timer.stop();
            return false;
        }
        let Some(app) = self.win.app.upgrade() else {
            return false;
        };
        let now = self.slide_now();
        self.win.tab_motion.frame(&self.win.tab_ins, now);
        let out = self.win.tab_motion.rows();
        if out.len() == self.win.rows.row_count() {
            for (i, o) in out.iter().enumerate() {
                if let Some(mut r) = self.win.rows.row_data(i) {
                    let (off, un, bu) = (o.offset as f32, o.unborn as f32, o.bump as f32);
                    if r.offset != off || r.unborn != un || r.bump != bu {
                        r.offset = off;
                        r.unborn = un;
                        r.bump = bu;
                        self.win.rows.set_row_data(i, r);
                    }
                }
            }
        }
        self.show_tab_ghosts(&app);
        let more = self.win.tab_motion.running();
        if !more {
            self.win.tab_timer.stop();
            let keep: std::collections::HashSet<&str> =
                self.win.tab_ins.iter().map(|r| r.id.as_str()).collect();
            self.win
                .tab_cache
                .retain(|id, _| keep.contains(id.as_str()));
        }
        more
    }

    /// The 16 ms step beside the frames, as the slide has: a window that is not drawn still steps.
    fn start_tab_timer(&mut self) {
        if self.win.tab_timer.running() {
            return;
        }
        let win = self.win_id;
        self.win.tab_timer.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(SLIDE_STEP_MS),
            move || {
                if step_tabs(win) {
                    ask_frame_of(win);
                }
            },
        );
    }

    // ---- the sidebar's slide (PR 11, Flare's audit V3) ----

    /// The slide's clock: fractional ms since the controller was made.
    fn slide_now(&self) -> f64 {
        self.win.slide_t0.elapsed().as_secs_f64() * 1000.0
    }

    /// The sidebar's mode reached the window: its width heads for the new rest. A slide shows its start until its
    /// first frame takes the time ([`Ctl::on_frame`]). Outside the e2e, Windows' "animation effects" off jumps.
    fn aim_slide(&mut self, app: &AppWindow, collapsed: bool) {
        // Windows is asked only when the rest changes (every `sync` comes here).
        let changes = self.win.slide.target() != Some(side_slide::rest(collapsed));
        let reduced = changes && !self.e2e && animations_off();
        let owed = self.win.slide.aim(collapsed, reduced);
        if changes {
            self.win.slide_steps = SlideSteps::default();
        }
        app.set_side_w_now(self.win.slide.shown());
        app.set_side_sliding(self.win.slide.running());
        if owed {
            ask_frame(app);
            self.start_slide_timer();
        } else if !self.win.slide_held {
            // Toggled back before the first frame, or a jump: nothing owed, so the fallback step stops.
            self.win.slide_timer.stop();
        }
    }

    /// A frame begins: a slide that has not started starts now, and the width takes its place on the curve at
    /// this moment (`tick`: the fallback timer's step, not a frame). True while the slide owes more frames.
    fn on_frame(&mut self, tick: bool) -> bool {
        let _span = fb_win::diag::span("frame-sidebar");
        if self.win.slide_held {
            return false;
        }
        if !self.win.slide.running() {
            // Nothing to step (the slide ended or was undone elsewhere): the fallback step need not tick on.
            self.win.slide_timer.stop();
            return false;
        }
        let Some(app) = self.win.app.upgrade() else {
            return false;
        };
        let w = self.win.slide.frame(self.slide_now());
        app.set_side_w_now(w);
        let steps = &mut self.win.slide_steps;
        if tick {
            steps.ticks += 1;
        } else {
            steps.frames += 1;
        }
        let w = f64::from(w);
        if w > side_slide::RAIL_W + 0.5 && w < side_slide::FULL_W - 0.5 {
            steps.between += 1;
        }
        let more = self.win.slide.running();
        if !more {
            self.win.slide_timer.stop();
            app.set_side_sliding(false);
            // The terminal's grid was held at its size during the slide: it fits once now, to the boxes of the
            // last width (laid out here first: `content-moved` would come only after this frame).
            self.layout_terminal();
            self.term_tick();
            self.write_state();
        }
        more
    }

    /// The e2e's check at an offset: Some(ms) puts a running slide ms into its time and holds it there until None
    /// lets it go on.
    fn hold_slide(&mut self, ms: Option<f64>) {
        let Some(app) = self.win.app.upgrade() else {
            return;
        };
        match ms {
            Some(ms) => {
                let w = self.win.slide.place(self.slide_now(), ms.max(0.0));
                app.set_side_w_now(w);
                self.win.slide_held = true;
            }
            None => {
                self.win.slide_held = false;
                if self.win.slide.running() {
                    ask_frame(&app);
                    self.start_slide_timer();
                } else {
                    // Held past its end: it has arrived, the fallback step stops and the docked terminal fits.
                    self.win.slide_timer.stop();
                    app.set_side_sliding(false);
                    self.layout_terminal();
                    self.term_tick();
                }
            }
        }
    }

    /// Steps the slide every 16 ms besides the frames: a window that is not drawn (the parked e2e window may get
    /// no frames) still slides, and a frame that comes steps it at its own time anyway.
    fn start_slide_timer(&mut self) {
        if self.win.slide_timer.running() {
            return;
        }
        let win = self.win_id;
        self.win.slide_timer.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(SLIDE_STEP_MS),
            move || {
                if step_slide(win, true) {
                    ask_frame_of(win);
                }
            },
        );
    }

    /// Hands the session to its store when it changed since the last save (written on a short delay).
    fn persist(&mut self) {
        if self.ending || self.opening > 0 || self.standby.is_some() {
            return;
        }
        if self.crash_pending() {
            return;
        }
        let now = self.shell.session();
        if self.saved.as_ref() != Some(&now) {
            self.store.save(&now);
            self.saved = Some(now);
        }
    }

    /// Hands a changed zoom to the settings' writer.
    fn save_zoom(&mut self) {
        if let Some(value) = self.shell.take_zoom_save() {
            let file = self.profile.join(names::SETTINGS_FILE);
            self.zoom_file.save("the page zoom", value, move |v| {
                settings_file::update(&file, site_zoom::SETTINGS_KEY, v)
            });
        }
    }

    /// Hands a changed list of unfinished clears to the settings' writer.
    fn save_owed(&mut self) {
        if let Some(value) = self.shell.take_owed_save() {
            let file = self.profile.join(names::SETTINGS_FILE);
            self.owed_file
                .save("the unfinished clears", value, move |v| {
                    settings_file::update(&file, shell::OWED_KEY, v)
                });
        }
    }

    /// Looks at the window's size, place and mode: its normal bounds are saved when they changed. The e2e
    /// window is parked, so its place and mode are never saved (only its size).
    fn observe_window(&mut self) {
        // In full screen the place, the size and "maximised" saved last stay: the window comes back to them.
        if self.ending || self.standby.is_some() || self.win.full.wide || self.shell.bars_hidden() {
            return;
        }
        let Some(app) = self.win.app.upgrade() else {
            return;
        };
        let w = app.window();
        let (size, pos) = (w.size(), w.position());
        let o = Observed {
            width_phys: i32::try_from(size.width).unwrap_or(i32::MAX),
            height_phys: i32::try_from(size.height).unwrap_or(i32::MAX),
            x: pos.x,
            y: pos.y,
            scale: f64::from(w.scale_factor()),
            maximised: !self.e2e && w.is_maximized(),
            minimised: w.is_minimized(),
            fullscreen: w.is_fullscreen(),
        };
        if o.width_phys <= 0 || o.height_phys <= 0 {
            return;
        }
        self.win.normal.observe(&o);
        let Some(mut st) = self.win.normal.state(o.maximised) else {
            return;
        };
        if self.e2e {
            st.x = None;
            st.y = None;
        }
        let moved = self
            .shell
            .set_window_place(self.win_id, win_glue::place_of(&st));
        // `window.json` is the window used last's.
        let front = self.parked.is_empty() || self.shell.front() == self.win_id;
        if !self.shell.private() && to_save(&mut self.win.window_saved, &st, front) {
            self.win.window_store.save(&st);
        }
        // The session keeps each window's place.
        if moved {
            self.persist();
        }
    }

    /// A second launch: its address opens as a tab in front. Outside the e2e the window comes forward (the
    /// second launch allowed this process to take the foreground).
    fn handed_off(&mut self, url: Option<String>) {
        // The window is quitting: its views are closed and it is hiding (the pipe stops during the quit,
        // so this is only a hand-off that was already queued).
        if self.ending {
            log::warn!("a hand-off came while the window quits: ignored");
            return;
        }
        self.leave_standby();
        // Never into a private window: the address came from another program.
        self.handing.extend(url);
        match self.shell.normal_window() {
            None => self.open_normal_window(),
            // The window is still being made: it takes them when it is there.
            Some(id) if !self.select(id) => {}
            Some(id) => {
                self.front_window(id);
                self.open_handed();
            }
        }
    }

    /// The addresses that wait open in the selected window, a normal one.
    fn open_handed(&mut self) {
        for url in std::mem::take(&mut self.handing) {
            let acts = self.shell.open_handed(&url);
            self.apply(acts);
        }
    }

    /// A page's icon was decoded: its site's colour is read from the pixels (once per change of the icon's bytes this
    /// session) and kept for the host, and the file is written when the cache changed.
    fn note_tab_colour(&mut self, icon_url: &str, bytes: &[u8]) {
        let host = page_look::host_of(icon_url);
        if host.is_empty() {
            return;
        }
        let hash = site_icons::bytes_hash(bytes);
        if self.tint_seen.get(&host) == Some(&hash) {
            return;
        }
        let Some(img) = png_image::decode_png(bytes, png_image::ICON_MAX_PIXELS) else {
            return;
        };
        let base = match tab_colour::dominant(&img) {
            tab_colour::Found::Colour(c) => tab_colour::Base::Colour(c),
            tab_colour::Found::Neutral => tab_colour::Base::Neutral,
            tab_colour::Found::Nothing => return,
        };
        self.tint_seen.insert(host.clone(), hash);
        self.tint_cache.put(&host, base);
    }

    /// The settings page's "Coloured tabs" switch: flipped, in force at once and saved.
    pub(crate) fn toggle_tab_colours(&mut self) {
        self.tint_prefs.on = !self.tint_prefs.on;
        self.save_tab_colours();
    }

    /// The settings page's "Colour strength" choice.
    pub(crate) fn pick_tab_colour_strength(&mut self, i: i32) {
        let Some(k) = tab_colour::Intensity::from_index(i) else {
            return;
        };
        self.tint_prefs.intensity = k;
        self.save_tab_colours();
    }

    fn save_tab_colours(&mut self) {
        let (file, value) = (self.tint_file.clone(), self.tint_prefs.to_value());
        settings_writer::later(
            "the coloured tabs",
            move || settings_file::update(&file, tab_colour::SETTINGS_KEY, value),
            |_, _| {},
        );
        self.sync();
    }

    /// The row's site colour and the session: a colour the last run saved with a sleeping tab is used until the
    /// icon says its own, and the colour known now goes back to the tab's session entry (look round W3).
    fn keep_tint(&mut self, r: &RowView, host: &str) {
        if r.app_page.is_some() || host.is_empty() {
            return;
        }
        if self.tint_cache.get(host).is_none()
            && let Some(saved) = self.shell.page_of(&r.id).and_then(|p| p.tint)
        {
            self.tint_cache.put(
                host,
                match saved {
                    SavedTint::Colour(r, g, b) => tab_colour::Base::Colour((r, g, b)),
                    SavedTint::Neutral => tab_colour::Base::Neutral,
                },
            );
        }
        if let Some(base) = self.tint_cache.get(host) {
            let tint = match base {
                tab_colour::Base::Colour((r, g, b)) => SavedTint::Colour(r, g, b),
                tab_colour::Base::Neutral => SavedTint::Neutral,
            };
            self.shell.set_tint(&r.id, tint);
        }
    }

    /// The now playing card, with its tab's icon.
    fn show_now_playing(&mut self, app: &AppWindow, v: &ShellView) {
        let card = v.now_playing.as_ref().map(|n| {
            // Not from the rows: the tab may be in another room.
            let url = (self.shell.page_of(&n.tab)).map_or(String::new(), |p| p.url.clone());
            let icon = self.tab_icon(&n.tab, &url, &n.title);
            NowCard {
                shown: true,
                title: n.title.as_str().into(),
                site: n.site.as_str().into(),
                has_icon: icon.is_some(),
                icon: icon.unwrap_or_default(),
                playing: n.playing,
                controls: n.controls,
                skip: n.skip,
                can_float: n.can_float,
                floating: n.floating,
                float_key: float_key().into(),
            }
        });
        app.set_now_card(card.unwrap_or_default());
    }

    /// A button of the now playing card (`shell::MediaAct::of_index`).
    pub(crate) fn media_action(&mut self, i: i32) {
        if let Some(act) = shell::MediaAct::of_index(i) {
            self.hide_tip();
            let acts = self.shell.media_act(act);
            self.apply(acts);
        }
    }

    /// The icon of the tab `id` (at `url`) as its row shows it, decoded once per change.
    fn tab_icon(&mut self, id: &str, url: &str, title: &str) -> Option<slint::Image> {
        let favicon_gen = (self.shell.page_of(id))
            .filter(|p| p.favicon.is_some())
            .map(|p| p.favicon_gen);
        let icon = if let Some(favicon_gen) = favicon_gen {
            let scale = self
                .win
                .app
                .upgrade()
                .map_or(1.0, |app| app.window().scale_factor());
            let px = icon_px(MARK_ROW, scale);
            let cached = self
                .icons
                .get(id)
                .filter(|(g, at, _)| *g == favicon_gen && *at == px);
            match cached {
                Some((_, _, img)) => img.clone(),
                None => {
                    let page = self.shell.page_of(id);
                    let bytes = page.and_then(|p| p.favicon.as_deref());
                    let img = bytes.and_then(|b| icon_image(b, px));
                    // A private page's icon and colour are its row's alone: neither is kept for its site.
                    let bytes = bytes.filter(|_| !fb_win::private::is_private(id));

                    // The icon is its site's: the site of the address it was seen on (the tab may be on another
                    // by now), kept small. The same icon again changes nothing, so the rows are not rebuilt.
                    let host = page
                        .map(|p| page_look::host_of(&p.favicon_url))
                        .unwrap_or_default();
                    let for_tile = bytes.filter(|_| img.is_some()).map(<[u8]>::to_vec);
                    if let Some(b) = bytes
                        && img.is_some()
                        && self
                            .site_icons
                            // The size is part of what is kept: another screen's scale draws it again.
                            .put(&host, site_icons::bytes_hash(b) ^ u64::from(px), || {
                                mark_icons(b, scale)
                            })
                    {
                        self.site_icons_gen += 1;
                    }
                    if let Some(b) = bytes
                        && let Some(url) = page.map(|p| p.favicon_url.clone())
                    {
                        let b = b.to_vec();
                        self.note_tab_colour(&url, &b);
                    }
                    // The new tab web page's tile gets the same icon, as a PNG data address.
                    if let Some(png) = for_tile {
                        self.ntp.note_icon(&host, &png);
                        self.icon_store.put(&host, &png);
                        // The copy in memory follows the file, at most as many sites.
                        if fb_store::icons::valid(&host, &png) {
                            if self.saved_icons.len() >= fb_store::icons::MAX_SITES
                                && !self.saved_icons.contains_key(&host)
                                && let Some(other) = self.saved_icons.keys().next().cloned()
                            {
                                self.saved_icons.remove(&other);
                            }
                            self.saved_icons.insert(host.clone(), png);
                        }
                    }
                    self.icons
                        .insert(id.to_string(), (favicon_gen, px, img.clone()));
                    img
                }
            }
        } else {
            None
        };
        // A new tab at the person's address has the icon kept for its site until the page has said its own.
        icon.or_else(|| {
            (self.shell.takes_kept_icon(id))
                .then(|| self.site_mark(url, title, MARK_ROW).icon)
                .flatten()
        })
    }

    /// The site colour `base` as a front row's and a resting row's fill.
    pub(crate) fn washes(&self, base: tab_colour::Base) -> (slint::Color, slint::Color) {
        let w = tab_colour::wash(base, &self.tint_ground, self.tint_prefs.intensity);
        let c = |p: [u8; 4]| slint::Color::from_argb_u8(p[3], p[0], p[1], p[2]);
        (c(w.front), c(w.rest))
    }

    /// One sidebar row as Slint draws it.
    fn row(&mut self, r: &RowView) -> TabRow {
        let icon = self.tab_icon(&r.id, &r.url, &r.title);
        // The page's own colour (9.1E) and the hover card's lines (9.8A): the title, the site, the ads blocked.
        let host = page_look::host_of(&r.url);
        let key = if host.is_empty() {
            r.title.as_str()
        } else {
            host.as_str()
        };
        let (tr, tg, tb) = page_look::mark_colour(key);
        self.keep_tint(r, &host);
        let coloured = self.tint_prefs.on;
        let (front, wash) = if coloured {
            // A page with no site (an app page, the new tab, a blank) has no colour of its own to wash with.
            let base = if r.app_page.is_some() || r.start_icon != 0 || host.is_empty() {
                tab_colour::Base::Neutral
            } else {
                self.tint_cache
                    .get(&host)
                    .unwrap_or_else(|| tab_colour::hashed(key))
            };
            self.washes(base)
        } else {
            (
                slint::Color::from_rgb_u8(tr, tg, tb),
                slint::Color::default(),
            )
        };
        let detail = if r.app_page.is_some() {
            String::new()
        } else {
            let mut d = host.clone();
            if r.blocked > 0 {
                if !d.is_empty() {
                    d.push('\n');
                }
                d.push_str(&format!(
                    "{} {} blocked",
                    r.blocked,
                    if r.blocked == 1 { "ad" } else { "ads" }
                ));
            }
            d
        };
        TabRow {
            tint: front,
            coloured,
            wash,
            detail: detail.into(),
            id: r.id.as_str().into(),
            title: r.title.as_str().into(),
            has_icon: icon.is_some(),
            icon: icon.unwrap_or_default(),
            active: r.active,
            pinned: r.pinned,
            loading: r.loading,
            group: r.group,
            group_front: r.group_front,
            sleep: r.sleep,
            keep_awake: r.keep_awake,
            offset: r.offset,
            page: r.app_page.map_or(r.start_icon, shell::AppPage::number),
            unborn: 0.0,
            bump: 0.0,
            agent: self.helper.work_icons.get(&r.id).map_or(0, |i| i + 1),
        }
    }

    /// A key the window's widgets did not take, as its virtual-key code ([`slint_vk`]).
    fn slint_key(&mut self, vk: u32, mods: (bool, bool, bool), repeat: bool) {
        self.hide_tip();
        let key = Key::new(vk, mods.0, mods.1, mods.2);
        let acts = self.shell.on_key(&key, repeat);
        self.apply(acts);
    }

    /// The address field's Enter: the page goes there and takes the keys back. Refused text stays in the field as typed.
    fn submit(&mut self, text: &str) {
        if self.shell.submit_address(text) {
            if let Some(app) = self.win.app.upgrade() {
                // The field falls back to the window's address: the new one, not the page's before (`about:blank`
                // leaves the keys in the field, which no sync changes then).
                app.set_url(self.shell.view().address.as_str().into());
                app.invoke_drop_typed();
            }
            // The page takes the keys; an internal page kept by an Enter on its own name keeps them.
            let act = self.shell.focus_in_front();
            self.apply(vec![act]);
        } else {
            self.sync();
        }
    }

    /// The centered bar fades out (PR 13): not when the window's motions are off (`Motion.reduce`, Windows'
    /// "Animation effects" at start; never under --e2e). One source, so the bar and every other motion agree.
    fn omni_fade(&self) -> bool {
        self.win
            .app
            .upgrade()
            .is_none_or(|app| !app.global::<Motion>().get_reduce())
    }

    /// The centered bar was closed by `acts`' call (`Shell::close_omni` and its kin): while it fades out over the
    /// still, a timer waits for the fade's end, then the live page comes back and what is in front takes the keys.
    /// One timer, started again by each close: a close, a reopen and a close within the fade leave only the last
    /// fade's end, so an earlier one cannot end the later fade early.
    fn omni_closed(&mut self, acts: Vec<UiAct>) {
        self.apply(acts);
        // The window leaves by its motion (or at once), and finishes the shell's bar when it is gone.
        self.sync_omni_window();
    }

    /// The centered bar's fade is over. When another control took the keys during the fade (a click on the toolbar
    /// field, the terminal, the find row), it keeps them: the page comes back live without taking them.
    fn omni_faded(&mut self) {
        let mut acts = self.shell.finish_omni();
        let taken = self.win.app.upgrade().is_some_and(|app| {
            app.get_address_focused()
                || app.get_find_focused()
                || app.get_term_focused()
                || app.get_downloads_focused()
                || app.get_shield_focused()
                || app.get_extensions_focused()
                || app.get_settings_focused()
        });
        if taken {
            acts.clear();
        }
        self.apply(acts);
    }

    /// The centered bar's field lost the keys while it was open: to another control in the window (a Tab, a click
    /// on the toolbar field or the terminal), the bar closes. Not when the whole window lost the keys to another
    /// app: the bar stays, and its field has them again when the window comes back.
    fn omni_blurred(&mut self) {
        // SAFETY: GetForegroundWindow takes nothing and only reads which window is in front.
        let front = unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow() };
        if self.real_focus && front as isize != self.win.hwnd {
            return;
        }
        let acts = self.shell.close_omni(self.omni_fade());
        self.omni_closed(acts);
    }

    /// Enter in the centered bar.
    fn omni_submit(&mut self, text: &str) {
        let acts = self.shell.submit_omni(text, self.omni_fade());
        self.omni_closed(acts);
    }

    /// A right click on the row at `index`, at (`x`, `y`) in the window.
    fn open_menu(&mut self, index: usize, x: f32, y: f32) {
        let Some(id) = self.shell.tabs().tabs().get(index).map(|t| t.id.clone()) else {
            return;
        };
        self.hide_tip();
        if let Some(app) = self.win.app.upgrade() {
            app.set_menu_x(x);
            app.set_menu_y(y);
        }
        // Its list of rooms opens in its place.
        self.win.toolbar.menu_at = (x, y);
        self.shell.open_menu(&id, Instant::now());
        self.sync();
    }

    /// A tooltip is asked for (`text` empty: the pointer left). It shows after a short rest, in its own window above
    /// the page (PR 23): the page is never hidden or stilled for a tooltip.
    fn tip(&mut self, text: String, b: (f32, f32, f32, f32)) {
        let win = self.win_id;
        if text.is_empty() {
            self.hide_tip();
            return;
        }
        self.win.tip_want = Some((text, b.0, b.1, b.2, b.3));
        self.win
            .tip_timer
            .start(slint::TimerMode::SingleShot, TIP_WAIT, move || {
                with_win(win, Ctl::show_tip)
            });
    }

    fn show_tip(&mut self) {
        let Some((text, x, y, w, h)) = self.win.tip_want.clone() else {
            return;
        };
        let Some(app) = self.win.app.upgrade() else {
            return;
        };
        // No tooltip over an open toolbar popup: the pointer is on its way into the popup (PR 14), and the popup's
        // view would sit over the bubble.
        if self.shell.dragging_any()
            || self.menu_is_up()
            || self.shell.ext_popup_open()
            || self.win.full.on
        {
            return;
        }
        // No tooltip while another app is in front (its rest may end after an Alt+Tab).
        if !tip_window::may_show(self.e2e, self.win.hwnd, tip_window::foreground_root()) {
            return;
        }
        self.close_tip_window();
        let scale = app.window().scale_factor();
        let size = app.window().size().to_logical(scale);
        let window = (size.width, size.height);
        let page = page_rect(&app);
        let area = (
            page.x as f32 / scale,
            page.y as f32 / scale,
            page.w as f32 / scale,
            page.h as f32 / scale,
        );
        let side = (app.get_side_w_now(), area.1);
        // The bubble in its own window (PR 23): drawn at the window's scale, above the page's view.
        let theme = app.global::<Theme>();
        // The tooltip stays dark in every look (pick 1.4A): its own tokens.
        let edge = theme.get_tip_edge();
        let look = tip_window::Look {
            fill: rgb_of(theme.get_tip_ground()),
            ink: rgb_of(theme.get_tip_ink()),
            dim: rgb_of(theme.get_tip_dim()),
            divider: [edge.red(), edge.green(), edge.blue(), edge.alpha()],
            font: theme.get_font_ui().to_string(),
        };
        let shown = tip_window::Bubble::draw(&text, &look, scale).and_then(|b| {
            let (bw, bh) = (b.w as f32 / scale, b.h as f32 / scale);
            let (tx, ty, edge) = tip_place((x, y, w, h), (bw, bh), window, side);
            let at = ((tx * scale).round() as i32, (ty * scale).round() as i32);
            // The arrow points at the middle of what the tooltip belongs to.
            let (want, len) = match edge {
                tip_look::Edge::Left => (y + h / 2.0 - ty, b.h),
                _ => (x + w / 2.0 - tx, b.w),
            };
            let arrow = (edge, tip_look::arrow_at(want * scale, len as f32, scale));
            tip_window::TipWindow::show(self.win.hwnd, &text, &b, at, Some(arrow))
                .map_err(|e| log::warn!("the tooltip's window could not show: {e}"))
                .ok()
        });
        if let Some(tw) = shown {
            self.win.tip_window = Some(tw);
            app.set_tip_shown(false);
            self.write_state();
            return;
        }
        // No window (GDI or the system said no): Slint draws the bubble, but only where it does not reach over the
        // page (it would be under the page's view, and a tooltip never hides the page).
        app.set_tip_text(text.into());
        let (bw, bh) = (app.get_tip_w(), app.get_tip_h());
        let (tx, ty, edge) = tip_place((x, y, w, h), (bw, bh), window, side);
        let m = TIP_MARGIN;
        if overlaps((tx - m, ty - m, bw + 2.0 * m, bh + 2.0 * m), area) {
            // A bubble already shown would keep its old place with the new text.
            if app.get_tip_shown() {
                app.set_tip_shown(false);
                self.write_state();
            }
            return;
        }
        app.set_tip_x(tx);
        app.set_tip_y(ty);
        app.set_tip_side(match edge {
            tip_look::Edge::Top => 0,
            tip_look::Edge::Bottom => 1,
            tip_look::Edge::Left => 2,
        });
        app.set_tip_shown(true);
        self.write_state();
    }

    fn close_tip_window(&mut self) {
        if let Some(tw) = self.win.tip_window.take() {
            tw.close();
        }
    }

    pub(crate) fn hide_tip(&mut self) {
        self.win.tip_want = None;
        self.win.tip_timer.stop();
        let had_window = self.win.tip_window.is_some();
        self.close_tip_window();
        if let Some(app) = self.win.app.upgrade()
            && (app.get_tip_shown() || had_window)
        {
            app.set_tip_shown(false);
            self.write_state();
        }
    }

    /// The tooltip shows now: its text, in its own window or Slint's bubble (for the e2e and the terminal's facts).
    pub(crate) fn tip_text_shown(&self, app: &AppWindow) -> Option<String> {
        if let Some(tw) = &self.win.tip_window {
            Some(tw.text.clone())
        } else if app.get_tip_shown() {
            Some(app.get_tip_text().to_string())
        } else {
            None
        }
    }

    /// The window is ending: the views and the browser go, then the event loop.
    fn shut_down(&mut self) {
        // The session and the window are written now, before the views go: what they say while they end
        // must not change the saved tabs.
        if !self.ending {
            let t0 = Instant::now();
            self.each_window(Ctl::observe_window);
            self.persist();
            self.shell.flush_records();
            self.dispatch_store();
            // The last switches go to the ad blocker's writer, which is waited for a little (it never waits on a
            // fetch, so this is a small file's write).
            self.dispatch_ext();
            if let Some(mut w) = self.ext_worker.take() {
                w.close_within(EXT_CLOSE_WITHIN);
            }
            self.dispatch_adblock();
            if let Some(w) = self.adblock.take() {
                let t = Instant::now();
                let written = w.close_within(ADBLOCK_CLOSE_WITHIN);
                log::info!(
                    "quit: the ad-block switches {} in {:?}",
                    if written {
                        "written"
                    } else {
                        "not written (left)"
                    },
                    t.elapsed()
                );
            }
            self.ending = true;
            self.store.flush();
            self.win.window_store.flush();
            self.marker.clear();
            let saved = t0.elapsed();
            // The records written so far reach the file; its thread ends and the file is closed. A quit never
            // waits on the file for long: past the limit the thread is left to finish as the process ends.
            let t1 = Instant::now();
            let closed = self.db.close_within(DB_CLOSE_WITHIN);
            if !self.icon_store.close_within(ICONS_CLOSE_WITHIN) {
                log::warn!("quit: the site icons were not written in time (left)");
            }
            log::info!(
                "quit: session and window saved in {saved:?}, the records {} in {:?}",
                if closed {
                    "closed"
                } else {
                    "not closed (left)"
                },
                t1.elapsed()
            );
        }
        // The hand-off pipe stops before the views go: a second launch from now on fails its hand-off (and
        // says so) instead of handing an address to a window that is going.
        let server = LIVE.with(|l| {
            l.try_borrow_mut()
                .ok()
                .and_then(|mut l| l.as_mut().and_then(|l| l.server.take()))
        });
        let t2 = Instant::now();
        if let Some(s) = server {
            s.stop();
        }
        self.each_window(Ctl::close_window_terminal);
        self.close_terminal();
        quick_attach::empty_at_quit(&self.profile);
        // The settings asked for reach the file before the process goes (never longer than the limit).
        if !settings_writer::flush_within(settings_writer::CLOSE_WITHIN) {
            log::warn!("quit: a settings save was not done in time (left)");
        }
        self.shell.close_all();
        log::info!(
            "quit: the hand-off pipe stopped and the views closed in {:?}",
            t2.elapsed()
        );
        // Everything is written: from here the process ends within seconds, whatever becomes of the loop.
        quit::ask();
    }
}

/// Whether the window's state goes to `window.json` now: the window used last, when it changed. Another window
/// forgets what it saved, so it saves again when it is used again (the file then holds another's).
fn to_save<T: Clone + PartialEq>(saved: &mut Option<T>, now: &T, front: bool) -> bool {
    if !front {
        *saved = None;
        return false;
    }
    if saved.as_ref() == Some(now) {
        return false;
    }
    *saved = Some(now.clone());
    true
}

#[cfg(test)]
mod window_save_tests {
    use super::to_save;

    #[test]
    fn a_window_used_again_saves_its_place_again() {
        let mut a = None;
        assert!(to_save(&mut a, &1, true));
        assert!(!to_save(&mut a, &1, true));
        assert!(!to_save(&mut a, &1, false), "another window is in front");
        assert!(to_save(&mut a, &1, true), "back in front, unmoved");
    }
}

type Call<T> = Box<dyn FnOnce(&mut T)>;

/// Calls on `T` in the order they came. One timer for each late call is not enough: Slint runs timers of the same
/// millisecond last one first, so letters typed while the app was busy reached the address bar's list in reverse.
struct Calls<T> {
    all: RefCell<std::collections::VecDeque<Call<T>>>,
    /// A timer comes for those that are left.
    timer: std::cell::Cell<bool>,
}

impl<T> Calls<T> {
    fn new() -> Self {
        Self {
            all: RefCell::default(),
            timer: std::cell::Cell::new(false),
        }
    }

    fn push(&self, f: impl FnOnce(&mut T) + 'static) {
        self.all.borrow_mut().push_back(Box::new(f));
    }

    /// Runs what is there now, `first` before each; what comes meanwhile waits for the loop's next turn. True when the
    /// caller must start the timer for the rest.
    fn run(&self, on: &RefCell<T>, first: impl Fn(&mut T)) -> bool {
        let n = self.all.borrow().len();
        for _ in 0..n {
            let Ok(mut t) = on.try_borrow_mut() else {
                break;
            };
            let Some(f) = self.all.borrow_mut().pop_front() else {
                break;
            };
            first(&mut t);
            f(&mut t);
        }
        !self.all.borrow().is_empty() && !self.timer.replace(true)
    }
}

#[cfg(test)]
mod calls_tests {
    use super::Calls;
    use std::cell::RefCell;
    use std::rc::Rc;

    #[test]
    fn calls_that_came_while_busy_run_in_their_order() {
        let (q, on) = (
            Rc::new(Calls::<String>::new()),
            Rc::new(RefCell::new(String::new())),
        );
        let busy = on.borrow_mut();
        let mut timers = 0;
        for c in ["a", "b", "c"] {
            q.push(move |s| s.push_str(c));
            timers += usize::from(q.run(&on, |_| {}));
        }
        assert_eq!(timers, 1, "one timer for all");
        drop(busy);
        // A call when it is free again, before the timer: behind the ones that wait.
        q.push(|s| s.push('d'));
        assert!(!q.run(&on, |_| {}));
        assert_eq!(*on.borrow(), "abcd");
    }

    #[test]
    fn a_call_made_by_a_call_waits_for_the_next_turn() {
        let (q, on) = (
            Rc::new(Calls::<String>::new()),
            Rc::new(RefCell::new(String::new())),
        );
        let (q2, on2) = (q.clone(), on.clone());
        q.push(move |s| {
            q2.push(|s| s.push('2'));
            assert!(q2.run(&on2, |_| {}), "the timer for it");
            s.push('1');
        });
        assert!(!q.run(&on, |_| {}), "it has its timer");
        assert_eq!(*on.borrow(), "1");
        q.timer.set(false);
        assert!(!q.run(&on, |_| {}));
        assert_eq!(*on.borrow(), "12");
    }
}

thread_local! {
    static CALLS: Calls<Ctl> = Calls::new();
    static CTL: RefCell<Option<Rc<RefCell<Ctl>>>> = const { RefCell::new(None) };
}

/// Runs `f` on the controller (on the UI thread), for what belongs to the app: an answer of a worker or the engine.
/// It acts on the window selected then. A call that arrives while it is busy (a COM call that pumped messages) is
/// runs behind the current one, in the order the calls came ([`Calls`]).
fn with_app(f: impl FnOnce(&mut Ctl) + 'static) {
    let ctl = CTL.with(|c| c.borrow().clone());
    let Some(ctl) = ctl else { return };
    CALLS.with(|q| q.push(f));
    run_calls(&ctl);
}

fn run_calls(ctl: &RefCell<Ctl>) {
    let left = CALLS.with(|q| {
        q.run(ctl, |c| {
            // What belongs to the app acts on the window used last.
            if !c.parked.is_empty() {
                let front = c.shell.front();
                c.select(front);
            }
        })
    });
    if left {
        slint::Timer::single_shot(Duration::ZERO, || {
            CALLS.with(|q| q.timer.set(false));
            let ctl = CTL.with(|c| c.borrow().clone());
            if let Some(ctl) = ctl {
                run_calls(&ctl);
            }
        });
    }
}

/// [`with_app`] on the window `win`: it is selected first. A late call of a window that is gone does nothing.
fn with_win(win: WinId, f: impl FnOnce(&mut Ctl) + 'static) {
    with_app(move |c| {
        if c.select(win) {
            f(c);
        }
    });
}

/// [`with_app`] on the window with the native window `hwnd`.
fn with_hwnd(hwnd: isize, f: impl FnOnce(&mut Ctl) + 'static) {
    with_app(move |c| {
        let mut found = None;
        c.each_window(|c| {
            if c.win.hwnd == hwnd {
                found = Some(c.win_id);
            }
        });
        if let Some(id) = found
            && c.select(id)
        {
            f(c);
        }
    });
}

/// A sync owed for events that only move a count: many of them ask, one sync pays.
struct Owed(std::sync::atomic::AtomicBool);

impl Owed {
    const fn new() -> Self {
        Self(std::sync::atomic::AtomicBool::new(false))
    }

    /// True for the first ask since the last [`Owed::take`]: the caller schedules the sync.
    fn ask(&self) -> bool {
        !self.0.swap(true, std::sync::atomic::Ordering::Relaxed)
    }

    /// True when one is owed; it is not any more.
    fn take(&self) -> bool {
        self.0.swap(false, std::sync::atomic::Ordering::Relaxed)
    }
}

static SYNC_OWED: Owed = Owed::new();
static OTHERS_OWED: Owed = Owed::new();
/// How long a count may wait for its sync.
const SYNC_SOON: Duration = Duration::from_millis(50);

/// One sync in [`SYNC_SOON`] for all who ask until then; none if another sync comes first.
fn sync_soon() {
    if SYNC_OWED.ask() {
        slint::Timer::single_shot(SYNC_SOON, || {
            with_app(|c| {
                if SYNC_OWED.take() {
                    c.sync();
                }
            });
        });
    }
}

/// The name of the key that floats the video; empty while the person has it for something else.
fn float_key() -> &'static str {
    let k = Key::new(fb_tabs::keymap::vk::V, false, false, true);
    if fb_tabs::keymap::chord_of(&k) == Some(fb_tabs::keymap::Chord::FloatVideo) {
        "Alt+V"
    } else {
        ""
    }
}

/// The slide's fallback step when no frame comes (Flare's `SLIDE_STEP_MS`).
const SLIDE_STEP_MS: u64 = 16;

/// Runs `f` on the window `win` at once, for a caller that needs the answer. None: the controller is busy, gone or
/// has no such window.
fn win_now<R>(win: WinId, f: impl FnOnce(&mut Ctl) -> R) -> Option<R> {
    let ctl = CTL.with(|c| c.borrow().clone())?;
    let mut c = ctl.try_borrow_mut().ok()?;
    c.select(win).then(|| f(&mut c))
}

/// A frame begins (or the fallback timer ticks): the sidebar's slide takes its place. True while it owes more
/// frames. A busy controller skips this one; the next frame or tick steps it.
fn step_slide(win: WinId, tick: bool) -> bool {
    win_now(win, |c| c.on_frame(tick)).unwrap_or(false)
}

/// A frame begins (or the timer ticks): the tab rows' motion takes its place. True while it owes more frames.
fn step_tabs(win: WinId) -> bool {
    win_now(win, Ctl::on_tab_frame).unwrap_or(false)
}

/// Asks for a frame of the window `win` ([`ask_frame`]).
fn ask_frame_of(win: WinId) {
    if let Some(app) = win_now(win, |c| c.win.app.upgrade()).flatten() {
        ask_frame(&app);
    }
}

/// Wall clock, ms since 1970 (the e2e's recorder uses the same clock).
fn wall_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// When the page area is drawn again after the view hid behind its still (ms after the hide, PR 15).
const REPAINT_AFTER_HIDE_MS: [u64; 4] = [0, 16, 40, 100];

/// The view just hid behind its still (PR 15): the page area is drawn again a few times in the next moments, each
/// asked for straight from the OS window. The view hides in its browser process, a moment after it is told to, and
/// the window draws nothing under a view that still shows (WS_CLIPCHILDREN), and Slint draws only what changed: a
/// frame drawn too early left the area with what was painted there last (black on the first overlay after the
/// start, as nothing was ever painted under the view; the page of the overlay before, later). A window that is not
/// on screen (the parked e2e window) gets frames only when asked.
pub(crate) fn repaint_page_area(app: &AppWindow) {
    for ms in REPAINT_AFTER_HIDE_MS {
        let app = app.as_weak();
        slint::Timer::single_shot(Duration::from_millis(ms), move || {
            if let Some(app) = app.upgrade() {
                app.set_still_repaint(app.get_still_repaint().wrapping_add(1));
                ask_frame(&app);
            }
        });
    }
}

/// How long the window has to draw the page area before a view shows over it (ms): a couple of frames.
const REVEAL_AFTER_MS: u64 = 40;

/// Draws the window now, then shows the view that waits for it ([`shell::Shell::reveal`]).
fn reveal_after_draw(app: &AppWindow, win: WinId) {
    ask_frame(app);
    slint::Timer::single_shot(Duration::from_millis(REVEAL_AFTER_MS), move || {
        with_win(win, |c| {
            c.shell.reveal();
            c.sync();
        });
    });
}

/// Asks for a frame at once, straight from the OS window: Slint's own request waits for its frame timer.
fn ask_frame(app: &AppWindow) {
    let os = app
        .window()
        .with_winit_window(|w| w.request_redraw())
        .is_some();
    if !os {
        app.window().request_redraw();
    }
}

/// Windows' "Animation effects" are off (Settings, Accessibility, Visual effects): the sidebar jumps.
fn animations_off() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW,
    };
    let mut on: i32 = 1;
    // SAFETY: SPI_GETCLIENTAREAANIMATION writes one BOOL into the pointed-to i32, which lives for the call.
    let ok =
        unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, (&raw mut on).cast(), 0) };
    ok != 0 && on == 0
}

thread_local! {
    static LIVE: RefCell<Option<Live>> = const { RefCell::new(None) };
    /// Why the start failed, when it did (the exit code is then 1).
    static FAILED: RefCell<Option<String>> = const { RefCell::new(None) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn many_count_events_owe_one_sync() {
        let owed = Owed::new();
        assert!(!owed.take());
        assert!(owed.ask(), "the first schedules it");
        assert!(!owed.ask() && !owed.ask(), "the rest ride along");
        assert!(owed.take());
        assert!(!owed.take(), "paid");
        assert!(owed.ask(), "a later event schedules the next");
    }

    /// Finding 30: a Slint row index is a list index, and a negative one names no row.
    #[test]
    fn a_negative_row_index_names_no_row() {
        assert_eq!(row_index(0), 0);
        assert_eq!(row_index(7), 7);
        assert_eq!(row_index(i32::MAX), 2_147_483_647);
        assert_eq!(row_index(-1), usize::MAX);
        assert_eq!(row_index(i32::MIN), usize::MAX);
        assert!([1, 2, 3].get(row_index(-1)).is_none());
    }

    #[test]
    fn a_tooltip_stands_beside_the_sidebar_and_under_anything_else_inside_the_window() {
        let (win, side) = ((1000.0, 700.0), (224.0, 40.0));
        let at = |b| {
            let (x, y, _) = tip_place(b, (80.0, 24.0), win, side);
            (x, y)
        };
        let edge = |b| tip_place(b, (80.0, 24.0), win, side).2;
        assert_eq!(edge((500.0, 10.0, 26.0, 26.0)), tip_look::Edge::Top);
        assert_eq!(edge((600.0, 680.0, 20.0, 18.0)), tip_look::Edge::Bottom);
        assert_eq!(edge((8.0, 600.0, 32.0, 30.0)), tip_look::Edge::Left);
        // Under the box, centred; kept off the window's right edge; above it at the window's foot.
        assert_eq!(at((500.0, 10.0, 26.0, 26.0)), (473.0, 44.0));
        assert_eq!(at((980.0, 10.0, 20.0, 26.0)), (914.0, 44.0));
        assert_eq!(at((600.0, 680.0, 20.0, 18.0)), (570.0, 648.0));
        // A button of the dock's row: above it, centred, not over its neighbours.
        assert_eq!(edge((60.0, 644.0, 30.0, 44.0)), tip_look::Edge::Bottom);
        assert_eq!(at((60.0, 644.0, 30.0, 44.0)), (35.0, 612.0));
        // A sidebar button: at its right, level with its middle, and never against the window's foot.
        assert_eq!(at((8.0, 600.0, 32.0, 30.0)), (48.0, 603.0));
        assert_eq!(at((8.0, 672.0, 32.0, 30.0)), (48.0, 670.0));
        // The sidebar's column but in the top row (the tools on the smallest window): below, as the row's others.
        assert_eq!(at((60.0, 6.0, 26.0, 26.0)), (33.0, 40.0));
    }
}
