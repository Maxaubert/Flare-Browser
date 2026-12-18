//! Flare Browser: the app. One Slint window: the tab sidebar, the address row merged with the title bar, and
//! the page area, where the tab in front's WebView2 view sits. The first tab opens the address from the
//! command line, or the start page. The logic is in `shell.rs`; this file is the glue.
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
mod ambient;
mod args;
mod backdrop_glue;
mod backdrop_prefs;
mod card_body;
mod card_glue;
mod crash;
mod crash_glue;
mod crash_window;
mod dock;
mod downloads;
mod downloads_popup;
mod e2e;
mod ext_worker;
mod extensions;
mod glow;
mod glow_window;
mod helper;
mod helper_cli;
mod helper_host;
mod library;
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
mod page_look;
mod permissions;
mod png_image;
mod popup_frame;
mod quick_agent;
mod quick_dot;
mod quick_glow;
mod quick_glue;
mod quick_key_glue;
mod quick_picker;
mod quick_prefs;
mod quick_ring;
mod quick_send;
mod quick_stamps;
mod quick_tone;
mod quick_window;
mod quit;
mod sun;
mod tab_colour;
mod tab_motion;
mod tab_slide;
// The version resource text is built by `build.rs`; its tests run here.
#[cfg(test)]
mod chip_test;
mod click_guard;
mod dock_style;
mod foot_dock;
mod foot_dock_glue;
#[cfg(test)]
mod foot_dock_test;
#[cfg(test)]
mod layout_test;
mod look_demo;
mod menu_window;
#[cfg(test)]
mod rc_text;
mod settings_file;
mod settings_find;
mod settings_nav;
mod settings_writer;
mod setup_glue;
mod shell;
mod shield;
mod side_slide;
mod site_icons;
mod sleep_settings;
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
mod window_look;

use std::cell::RefCell;
use std::collections::HashMap;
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
use fb_tabs::restore::{SavedTint, Session};
use fb_tabs::sidebar::{ROW_PITCH, SidebarMode};
use fb_tabs::tabs_store::{SAVE_DELAY, SessionStore};
use fb_web::{DownloadControl, Nav};
use slint::Model;

use crate::args::Args;
use crate::library::StoreOp;
use crate::shell::{ExtPlan, MenuItem, RowView, Security, Shell, ShellView, UiAct};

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
    let instance = single_instance::instance_names(&profile);
    let _guard = match single_instance::acquire(&instance) {
        Ok(Acquired::First(guard)) => Some(guard),
        Ok(Acquired::Second) => match hand_off(&instance) {
            SecondLaunch::HandedOff => return ExitCode::SUCCESS,
            SecondLaunch::Failed(_) => return ExitCode::FAILURE,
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
    match run(&args, &profile, &instance, job.as_deref()) {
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
        args: std::env::args().collect(),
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
    if ctrl && fb_win::keyboard::scan_down(keymap::BACKQUOTE_SCAN) {
        return Some(keymap::vk::OEM_3);
    }
    keymap::vk_of_slint(text)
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

/// The page's view in device pixels, as the window lays it out now: the page area less the window's resize band
/// where the area reaches the window's edge (none while the window is maximised or full screen).
fn page_rect(app: &AppWindow) -> fb_web::url::PhysRect {
    let band = hwnd_of(app)
        .and_then(resize_edges::window_band)
        .map_or(0, |b| b.x);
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

/// The e2e's view of where the window's parts sit (logical pixels, window coordinates), for the small-window layout
/// check (audit 2026-12-06, findings 20, 31, 32, 40, 41, 42 and 47 to 50).
fn layout_json(f: &LayoutFacts) -> serde_json::Value {
    let mut v = serde_json::json!({
        "side_right": f.side_right,
        "tab_list_h": f.tab_list_h,
        "tab_list_y": f.tab_list_y,
        "tab_rows_y": f.tab_rows_y,
        "new_tab_y": f.new_tab_y,
        "field_x": f.field_x,
        "field_w": f.field_w,
        "bar_folded": f.bar_folded,
        "tools_x": f.tools_x,
        "tools_in_side": f.tools_in_side,
        "tools_right": f.tools_right,
        "buttons_x": f.buttons_x,
        "pinned_shown": f.pinned_shown,
        "pinned": f.pinned,
        "find_next_right": f.find_next_right,
        "find_close_left": f.find_close_left,
        "page": [f.page_x, f.page_y, f.page_w, f.page_h],
        "head_close_right": f.head_close_right,
        "history_actions_right": f.history_actions_right,
        "history_list_h": f.history_list_h,
        "history_head_scrolls": f.history_head_scrolls,
        "omni_bottom": f.omni_bottom,
        "omni_scrolls": f.omni_scrolls,
        "card_y": f.card_y,
        "card_h": f.card_h,
        "card_scrolls": f.card_scrolls,
        "term_chips_right": f.term_chips_right,
        "term_close_x": f.term_close_x,
        "term_folded": f.term_folded,
    });
    // In two parts: one `json!` this long passes the macro's recursion limit.
    let more = serde_json::json!({
        "bar_reload": f.bar_reload,
        "find_close_right": f.find_close_right,
        "find_bar_right": f.find_bar_right,
        "history_scrolled": f.history_scrolled,
        "history_head_top": f.history_head_top,
        "history_gap": [f.history_gap_x, f.history_gap_y],
        "omni_view_top": f.omni_view_top,
        "omni_view_h": f.omni_view_h,
        "omni_scrolled": f.omni_scrolled,
        "dl_acts_right": f.dl_acts_right,
        "ext_info_right": f.ext_info_right,
        "ext_switch_right": f.ext_switch_right,
        "term": [f.term_x, f.term_y, f.term_w, f.term_h],
        "dock_chip": [f.dock_chip_x, f.dock_chip_y, f.dock_chip_w, f.dock_chip_h],
        "term_menu": [f.menu_x, f.menu_y, f.menu_w, f.menu_h],
        "term_menu_across": f.menu_across,
        "term_menu_item": [f.menu_item_w, f.menu_item_h],
        "badge": [f.badge_x, f.badge_y, f.badge_w, f.badge_h],
        "bookmark_menu": [f.bmenu_y, f.bmenu_h, f.bmenu_rows_h, f.bmenu_view_h],
        "suggest": [f.suggest_x, f.suggest_w],
    });
    if let (Some(a), Some(b)) = (v.as_object_mut(), more.as_object()) {
        a.extend(b.clone());
    }
    v
}

/// The e2e's view of the resize band (audit 2026-12-06, 4): its width, and whether a child window (the page's view)
/// covers the band's outer and inner pixel at the right edge, the bottom edge and the bottom-right corner. Windows asks
/// the window under the pointer, so a covered band does not resize. `page_center` says a child is found where the view
/// is, so a clear band is not a probe that finds nothing.
fn edges_facts(hwnd: isize, page: &fb_web::url::PhysRect, w: u32, h: u32) -> serde_json::Value {
    let (w, h) = (i32::try_from(w).unwrap_or(0), i32::try_from(h).unwrap_or(0));
    let band = resize_edges::window_band(hwnd).map_or(0, |b| b.x);
    let at = |x: i32, y: i32| resize_edges::child_at(hwnd, x, y);
    let covered: Vec<bool> = [
        (w - 1, h / 2),
        (w - band, h / 2),
        (w / 2, h - 1),
        (w / 2, h - band),
        (w - 1, h - 1),
    ]
    .into_iter()
    .map(|(x, y)| at(x, y))
    .collect();
    // The left and top edges too (review of PR 19, 9): the sidebar and the toolbar sit there today, but a view placed
    // at the window's edge would cover them the same way.
    let left_top: Vec<bool> = [
        (0, h / 2),
        ((band - 1).max(0), h / 2),
        (w / 2, 0),
        (w / 2, (band - 1).max(0)),
        (0, 0),
    ]
    .into_iter()
    .map(|(x, y)| at(x, y))
    .collect();
    serde_json::json!({
        "band": band,
        "covered": covered,
        "covered_left_top": left_top,
        "page_center": at(page.x + page.w / 2, page.y + page.h / 2),
    })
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

/// Two boxes (x, y, width, height) share some area.
fn overlaps(a: (f32, f32, f32, f32), b: (f32, f32, f32, f32)) -> bool {
    a.0 < b.0 + b.2 && b.0 < a.0 + a.2 && a.1 < b.1 + b.3 && b.1 < a.1 + a.3
}

struct Ctl {
    app: slint::Weak<AppWindow>,
    shell: Shell,
    hwnd: isize,
    hook: Option<e2e::Hook>,
    e2e: bool,
    /// The window moves the keys for real (SetFocus, the views' MoveFocus): a normal run, or `--e2e-focus` on a
    /// desktop that is not the person's (PR 16). Never in a plain e2e run: its parked window must not be activated.
    real_focus: bool,
    /// The keys the e2e typed as Windows delivers them (`os-key`), and where each went.
    os_keys: Vec<serde_json::Value>,
    /// The sidebar's rows, kept as one model so a row's own state (a press, a hover) lives through an update.
    rows: Rc<slint::VecModel<TabRow>>,
    /// Tab row motion (look G1): the state, the ghost rows' model, the rows as the last sync gave them (a frame
    /// steps on those), each row's last data by id (a closed tab's ghost is drawn from it) and the frame timer.
    tab_motion: tab_motion::TabMotion,
    tab_ghosts: Rc<slint::VecModel<GhostRow>>,
    tab_ins: Vec<tab_motion::RowIn>,
    tab_cache: HashMap<String, TabRow>,
    tab_timer: slint::Timer,
    /// The tab switch's slide (look G2, 9.14C): the old tab's picture over the page area, its 16 ms step, the
    /// setting ("Tab switch effect", on by default) with its file, and why the last switch slid or did not (for
    /// the e2e's state).
    tab_slide: Option<tab_slide::Running>,
    tab_slide_timer: slint::Timer,
    tab_effect: bool,
    tab_effect_file: std::path::PathBuf,
    tab_slide_last: String,
    /// Each tab's decoded icon, by the icon's count.
    icons: HashMap<String, (u64, u32, Option<slint::Image>)>,
    /// The last icon seen for each site (by host) this session, for the history page and the bookmarks (PR 12;
    /// nothing is kept on disk), and its count of changes (a change only when a site's icon is new or another).
    site_icons: site_icons::SiteIcons<MarkIcons>,
    site_icons_gen: u64,
    /// Coloured tabs (look T1): the two choices, each site's colour (memory only, never on disk), the colours the
    /// theme's text reads on, and the icon bytes' hash each host's colour was last made from this session.
    tint_prefs: tab_colour::Prefs,
    tint_cache: tab_colour::Cache,
    tint_ground: tab_colour::Ground,
    tint_seen: HashMap<String, u64>,
    tint_file: std::path::PathBuf,
    /// The pages' lists, each kept as one model, so a row's own state (a hover, a press, a bar's or a switch's
    /// motion) lives through an update: changed rows are set in place ([`set_rows`]).
    download_model: Rc<slint::VecModel<DownloadItem>>,
    ext_model: Rc<slint::VecModel<ExtRowItem>>,
    /// The toolbar's extension buttons: set in place, so a popup opening does not make new buttons under the
    /// pointer (their hover would start a tooltip, whose still closed the popup again, PR 14).
    ext_button_model: Rc<slint::VecModel<ExtButtonItem>>,
    history_model: Rc<slint::VecModel<HistRow>>,
    bookmark_model: Rc<slint::VecModel<BookmarkItem>>,
    /// The decoded still, by its count.
    still: (u64, Option<still_cover::Picture>),
    /// The bars' backgrounds and the blurred still (`backdrop_glue`).
    backdrop: backdrop_glue::BackdropUi,
    /// The new tab page: its background, tiles and picture (`newtab_glue`).
    newtab: newtab_glue::NewTabUi,
    setup_art: setup_glue::SetupArt,
    /// The new tab as a web page: its settings, messages and pushes (`ntp_glue`).
    ntp: ntp_glue::NtpGlue,
    /// The theme choice and Windows' mode (`theme_glue`).
    theme: theme_glue::ThemeUi,
    /// The window's arrangement (`window_look`).
    window_look: window_look::WindowLookUi,
    /// The tooltip asked for: its text and the box it belongs to.
    tip_want: Option<(String, f32, f32, f32, f32)>,
    tip_timer: slint::Timer,
    /// The tooltip's own window while one shows (PR 23, [`tip_window`]): above the page's view, so the page stays live.
    tip_window: Option<tip_window::TipWindow>,
    /// The page area's click guard while the shown view waits for its still ([`click_guard`]).
    click_guard: Option<click_guard::ClickGuard>,
    /// The glow around the page while Claude works and Claude's pointer (PR 25, [`glow_window`]), made at the first
    /// glow; its frames (about 60 a second, only while it shows); whether the windows could not be made.
    glow_win: Option<glow_window::GlowWindows>,
    glow_timer: slint::Timer,
    glow_failed: bool,
    /// The glow's model frames (shown or not).
    glow_frames: u64,
    /// The centered bar's fade-out (PR 13): its end brings the live page back.
    /// The centered bar's own window over the live page (`omni_window`).
    owin: omni_window::OmniWin,
    /// The downloads popup (`downloads_popup.rs`).
    dpop: downloads_popup::DlPop,
    /// The restore card's window (`crash_window.rs`).
    cwin: crash_window::CrashWin,
    /// The Ctrl+Tab switcher (`switcher_glue.rs`).
    sw: switcher_glue::Switcher,
    /// The tab, bookmark and tool menus' own window over the live page (`menu_window.rs`).
    menu_win: menu_window::MenuWin,
    /// The quick message bar (Ctrl+Space, `quick_glue`): its motion out, the send's Enter, a held text, the cards.
    quick: quick_glue::QuickUi,
    /// The quick message key: its row on the settings page and the key Windows hands the window in front.
    quick_keys: quick_key_glue::QuickKeyUi,
    /// The corner card's window (`card_glue`): the quick message's replies, questions and notices.
    card: card_glue::CardUi,
    /// The quick message bar's own window over the live page (`quick_window`).
    qwin: quick_window::QuickWin,
    /// The quick message bar's agent and model pickers (docs/quick-message.md 2.7).
    picker: quick_picker::Picker,
    /// The send dot after a quick message (`quick_dot`).
    qdot: quick_dot::DotUi,
    /// The tab in front at the last sync: when it changes, the address field shows the new tab's address.
    front: Option<String>,
    /// The last e2e command done.
    cmd_done: u64,
    /// `session.json`, and the session last handed to it (a save happens only when it changed).
    store: Arc<SessionStore>,
    saved: Option<Session>,
    /// The restore card's question after a bad end (`crash_glue`): nothing is saved while it waits.
    crash: Option<crash_glue::CrashAsk>,
    /// The run marker (`crash`), removed at a clean quit.
    marker: Arc<crash::Marker>,
    /// `window.json`, the window's last normal bounds, and the state last handed to the store.
    window_store: Arc<WindowStateStore>,
    normal: NormalBounds,
    window_saved: Option<WindowState>,
    /// The window is ending: nothing more is saved (the views' last words must not write a session).
    ending: bool,
    /// `browser.db`'s thread.
    db: Arc<Db>,
    /// The records' rows as last handed to the window (set again only when they change).
    shown: Shown,
    /// Where the bookmark menu opens (logical pixels, window coordinates).
    bookmark_menu_at: (f32, f32),
    /// The downloads list's count as last handed to the window.
    downloads_shown: Option<u64>,
    /// What Open and Show in folder would have done under the e2e (they launch nothing there).
    launched: Vec<String>,
    /// The e2e's last snapshot: its file, size and colours, or its error (PR 12).
    snapshot: serde_json::Value,
    /// The still's cover while the page's view hides (PR 15, [`still_cover`]), its timer, and when covers were
    /// shown and went (wall clock ms, and why), for the e2e.
    cover: Option<still_cover::Cover>,
    cover_timer: Rc<slint::Timer>,
    cover_log: Vec<serde_json::Value>,
    /// The frame around the shown toolbar popup (PR 17, [`popup_frame`]): rounded corners, border, shadow.
    popup_frame: Option<popup_frame::Frame>,
    /// The ad blocker's thread (None until it started, or when it could not).
    adblock: Option<fb_adblock::Worker>,
    /// The shield page's lists line as last handed to the window.
    shield_lists: String,
    /// The terminal panel (PR 8): nothing of it exists before the first Ctrl+`.
    term: term_glue::TermUi,
    /// The browsing helper (PR 18; started with the terminal panel, which passes its environment to the shells): its
    /// pipe server, jobs, refs and glow model, next to the glow's windows and timer it drives (audit 2026-12-07,
    /// finding 33: it was a field of the terminal's UI state).
    helper: helper_host::Host,
    /// The toolbar's pins and its right-click menu (PR 30).
    toolbar: toolbar_glue::ToolbarUi,
    /// The foot dock's list and tiles (2026-12-17): the tools it holds are not in the toolbar.
    dock: foot_dock_glue::DockUi,
    /// The extensions' thread (None when it could not start).
    ext_worker: Option<ext_worker::ExtWorker>,
    /// The extensions' page and buttons as last handed to the window (their generation and popup).
    ext_shown: Option<(u64, Option<String>)>,
    /// Each extension icon file, decoded once.
    ext_icons: HashMap<std::path::PathBuf, Option<slint::Image>>,
    /// The sidebar's slide (PR 11): its width, eased frame by frame, on the clock that starts at `slide_t0`.
    slide: side_slide::SideSlide,
    slide_t0: Instant,
    /// Steps the slide when no frame comes (a window that is not drawn); frames step it otherwise.
    slide_timer: slint::Timer,
    /// The e2e holds the slide at an offset for a check: no frame moves it until released.
    slide_held: bool,
    /// The steps of the last slide, for the e2e: by a frame, by the fallback tick, and how many of them showed a
    /// width strictly between the two rests.
    slide_steps: SlideSteps,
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
        // A chord from the page ends a tooltip, as a key in the window does.
        if matches!(e, WebEvent::Key { .. }) {
            self.hide_tip();
        }
        // A blocked request only moves the shield's count, and an ad-heavy page has hundreds: they share one sync.
        let count_only = matches!(e, WebEvent::Blocked { .. });
        // A click on the page takes the keys from the address pill (clicked inline, Escape or a click elsewhere ends
        // it): the pill narrows again. Only a real focus move; the e2e window never moves the keys.
        if matches!(e, WebEvent::Focus { has: true, .. })
            && self.real_focus
            && let Some(app) = self.app.upgrade()
            && app.get_address_focused()
        {
            app.invoke_blur_address();
        }
        let acts = self.shell.on_event(e);
        if count_only {
            sync_soon();
            return;
        }
        self.ntp_pump();
        self.helper_drain();
        // The quick bar's page colour reads, as their answers come.
        self.quick_tone_drain();
        self.apply(acts);
    }

    /// Carries out what the shell asked of the window, then shows its state.
    fn apply(&mut self, acts: Vec<UiAct>) {
        for act in acts {
            match act {
                UiAct::FocusAddress => {
                    if let Some(app) = self.app.upgrade() {
                        // The window takes the keys from the page's child window first (never under --e2e: the
                        // parked window must not be activated).
                        if self.real_focus {
                            // SAFETY: SetFocus on our own live window, from its own thread.
                            unsafe {
                                windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus(
                                    self.hwnd as *mut _,
                                );
                            }
                        }
                        app.invoke_focus_address();
                    }
                }
                UiAct::FocusOmni | UiAct::SelectOmni => {
                    let fresh = matches!(act, UiAct::FocusOmni);
                    if let Some(app) = self.app.upgrade() {
                        if self.real_focus {
                            // SAFETY: SetFocus on our own live window, from its own thread.
                            unsafe {
                                windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus(
                                    self.hwnd as *mut _,
                                );
                            }
                        }
                        // Hides the toolbar field's own list under the bar.
                        app.set_omni_open(true);
                    }
                    // The bar's window opens over the live page and takes the keys (`omni_window.rs`).
                    self.open_omni_window(fresh);
                }
                UiAct::FocusPage => {
                    if let Some(app) = self.app.upgrade() {
                        app.invoke_blur_address();
                    }
                    if self.real_focus {
                        self.shell.focus_page();
                    }
                }
                UiAct::FocusHistory => {
                    if let Some(app) = self.app.upgrade() {
                        if self.real_focus {
                            // SAFETY: SetFocus on our own live window, from its own thread.
                            unsafe {
                                windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus(
                                    self.hwnd as *mut _,
                                );
                            }
                        }
                        // The page was blank, the field empty: the search starts empty.
                        app.set_history_query("".into());
                        app.invoke_focus_history();
                    }
                }
                UiAct::FocusFind => {
                    if let Some(app) = self.app.upgrade() {
                        if self.real_focus {
                            // SAFETY: SetFocus on our own live window, from its own thread.
                            unsafe {
                                windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus(
                                    self.hwnd as *mut _,
                                );
                            }
                        }
                        // The bar shows first, so its field can take the keys.
                        app.set_find_open(true);
                        app.invoke_focus_find();
                    }
                }
                UiAct::FocusDownloads => {
                    if let Some(app) = self.app.upgrade() {
                        if self.real_focus {
                            // SAFETY: SetFocus on our own live window, from its own thread.
                            unsafe {
                                windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus(
                                    self.hwnd as *mut _,
                                );
                            }
                        }
                        // The list shows first, so it can take the keys.
                        app.set_downloads_open(true);
                        app.invoke_focus_downloads();
                    }
                }
                UiAct::FocusShield => {
                    if let Some(app) = self.app.upgrade() {
                        if self.real_focus {
                            // SAFETY: SetFocus on our own live window, from its own thread.
                            unsafe {
                                windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus(
                                    self.hwnd as *mut _,
                                );
                            }
                        }
                        // The page shows first, so it can take the keys.
                        app.set_shield_open(true);
                        app.invoke_focus_shield();
                    }
                }
                UiAct::FocusExtensions => {
                    if let Some(app) = self.app.upgrade() {
                        if self.real_focus {
                            // SAFETY: SetFocus on our own live window, from its own thread.
                            unsafe {
                                windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus(
                                    self.hwnd as *mut _,
                                );
                            }
                        }
                        // The page shows first, so it can take the keys.
                        app.set_extensions_open(true);
                        app.invoke_focus_extensions();
                    }
                }
                UiAct::FocusSettings => {
                    if let Some(app) = self.app.upgrade() {
                        if self.real_focus {
                            // SAFETY: SetFocus on our own live window, from its own thread.
                            unsafe {
                                windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus(
                                    self.hwnd as *mut _,
                                );
                            }
                        }
                        // The page shows first, so it can take the keys.
                        app.set_settings_open(true);
                        app.invoke_focus_settings();
                    }
                }
                UiAct::FocusSetup => {
                    if let Some(app) = self.app.upgrade() {
                        if self.real_focus {
                            // SAFETY: SetFocus on our own live window, from its own thread.
                            unsafe {
                                windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus(
                                    self.hwnd as *mut _,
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
                UiAct::FocusPopup => {
                    if self.real_focus {
                        self.shell.focus_popup();
                    }
                }
                UiAct::FocusDialog => {
                    if let Some(app) = self.app.upgrade() {
                        if self.real_focus {
                            // SAFETY: SetFocus on our own live window, from its own thread.
                            unsafe {
                                windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus(
                                    self.hwnd as *mut _,
                                );
                            }
                        }
                        // The dialog shows first, so it can take the keys.
                        app.set_ext_dialog_open(true);
                        app.invoke_focus_ext_dialog();
                    }
                }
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
                        with_ctl(move |c| {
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

    /// Shows the find bar and the downloads (the list only when it changed).
    fn show_find_and_downloads(&mut self, app: &AppWindow, v: &ShellView) {
        app.set_find_open(v.find.open);
        app.set_find_readout(v.find.readout().as_str().into());
        app.set_find_can_step(v.find.can_step());
        app.set_downloads_open(v.downloads_open);
        app.set_dl_active(i32::try_from(v.downloads_mark.active).unwrap_or(i32::MAX));
        app.set_dl_fraction(v.downloads_mark.fraction.unwrap_or(-1.0));
        app.set_dl_done(v.downloads_mark.done);
        let chip = v.perm_chip.clone().unwrap_or_default();
        app.set_perm_open(v.perm_drawer.open);
        app.set_perm_site(v.perm_drawer.site.as_str().into());
        app.set_perm_letter(v.perm_drawer.letter.as_str().into());
        app.set_perm_text(v.perm_drawer.text.as_str().into());
        app.set_perm_more(i32::try_from(v.perm_drawer.more).unwrap_or(i32::MAX));
        app.set_perm_chip(chip.text.as_str().into());
        app.set_perm_tone(chip.tone);
        app.set_perm_stop(chip.stop);
        app.set_perm_in_use(chip.in_use);
        let d = self.shell.downloads();
        app.set_downloads_loaded(d.loaded());
        if self.downloads_shown == Some(d.generation()) {
            return;
        }
        self.downloads_shown = Some(d.generation());
        let rows: Vec<DownloadItem> = d
            .items()
            .iter()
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
        set_rows(&self.download_model, rows, |a, b| a.id == b.id);
    }

    /// Shows the terminal's settings (PR 28): its key, the wait for a new one, and what new tabs start with. The wait
    /// ends when the page or its Terminal section goes, and the lines under the key and the start go with it (review
    /// of PR 28, 10: "X opens and hides the terminal." stayed for the whole session). The command field is filled
    /// only while it is not being typed in (the saved text is trimmed, which would eat a space as it is typed).
    fn show_term_prefs(&mut self, app: &AppWindow, settings_open: bool) {
        let sub = app.get_settings_sub();
        if !settings_nav::keys_shown(settings_open, sub) {
            self.term.recording = false;
            self.term.key_note = None;
        } else if let Some(note) = self.term.refused_note.take() {
            self.term.key_note = Some((note, true));
        }
        if !settings_nav::start_shown(settings_open, sub) {
            self.term.start_note = None;
        }
        let p = &self.term.prefs;
        app.set_term_key_label(p.key_label().into());
        app.set_term_key_default(p.key == keymap::DEFAULT_TERMINAL_KEY);
        app.set_key_recording(self.term.recording);
        let (note, error) = self.term.key_note.clone().unwrap_or_default();
        app.set_key_note(note.into());
        app.set_key_note_error(error);
        app.set_term_start(p.start.index());
        app.set_start_note(self.term.start_note.clone().unwrap_or_default().into());
        if !app.get_settings_focused() {
            app.set_term_command(p.custom.as_str().into());
        }
    }

    /// Shows the shield button and page.
    fn show_shield(&mut self, app: &AppWindow, v: &ShellView) {
        let s = &v.shield;
        app.set_shield_open(s.open);
        app.set_shield_count(i32::try_from(s.count).unwrap_or(i32::MAX));
        app.set_shield_site(s.site.as_str().into());
        app.set_shield_site_on(s.site_on);
        app.set_shield_all_on(s.on);
        let line = shield::lists_line(&s.status, library::now_ms());
        if line != self.shield_lists {
            app.set_shield_lists(line.as_str().into());
            self.shield_lists = line;
        }
    }

    /// Shows the extensions page and the toolbar buttons (rebuilt only when they changed).
    fn show_extensions(&mut self, app: &AppWindow, v: &ShellView) {
        app.set_extensions_open(v.extensions_open);
        app.set_ext_popup_open(v.ext_popup.is_some());
        let x = self.shell.exts();
        let key = (x.generation(), v.ext_popup.clone());
        if self.ext_shown.as_ref() == Some(&key) {
            return;
        }
        self.ext_shown = Some(key);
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
        set_rows(&self.ext_model, rows, |a, b| {
            a.name == b.name && a.source == b.source
        });
        let (error, text) = x.message().cloned().unwrap_or_default();
        app.set_ext_message(text.as_str().into());
        app.set_ext_message_error(error);
        app.set_ext_busy(x.busy());
        let buttons = x.buttons();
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
        set_rows(&self.ext_button_model, items, |a, b| a.title == b.title);
        self.show_ext_dialog(app, v.ext_dialog.as_ref());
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
        self.hide_tip();
        let scale = self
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
            let hwnd = self.hwnd;
            let order = move || fb_win::child_order::describe(&fb_win::child_order::children(hwnd));
            log::info!(
                "extensions: the toolbar popup: windows at the open, top first: {}",
                order()
            );
            slint::Timer::single_shot(Duration::from_millis(600), move || {
                with_ctl(move |c| {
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
        match (want, self.popup_frame.as_mut()) {
            (None, _) => {
                if let Some(f) = self.popup_frame.take() {
                    f.close();
                }
            }
            (Some(r), Some(f)) => {
                if (f.rect != r || (f.scale - scale).abs() > f32::EPSILON)
                    && let Err(why) = f.update(self.hwnd, r, scale)
                {
                    log::warn!("extensions: the toolbar popup's frame: {why}");
                }
            }
            (Some(r), None) => match popup_frame::Frame::show(self.hwnd, r, scale) {
                Ok(f) => {
                    log::info!(
                        "extensions: the toolbar popup's frame shows (view's corners rounded: {})",
                        self.shell.popup_view_region().is_some()
                    );
                    self.popup_frame = Some(f);
                }
                Err(why) => log::warn!("extensions: the toolbar popup's frame: {why}"),
            },
        }
    }

    /// The click guard follows the shell's phase (PR 23 review): up over the page area while the shown view waits
    /// for its still, gone at once otherwise. A guard left behind would leave the page dead to clicks, so it is
    /// looked at on every sync and every 50 ms.
    fn sync_click_guard(&mut self, app: &AppWindow) {
        if !click_guard::wanted(self.shell.phase()) {
            if self.click_guard.take().is_some() {
                self.write_state();
            }
            return;
        }
        let p = page_rect(app);
        let area = (p.x, p.y, p.w, p.h);
        if let Some(g) = self.click_guard.as_mut() {
            if !g.follow(self.hwnd, area) {
                self.click_guard = None;
            }
            return;
        }
        match click_guard::ClickGuard::show(self.hwnd, area) {
            Ok(g) => {
                self.click_guard = Some(g);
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
        if self.glow_timer.running() || !self.helper.glow.visible() {
            return;
        }
        // Windows' animation setting, read again at each glow (it can change while the app runs).
        self.helper.glow.set_reduced(glow::reduced_motion());
        self.glow_timer.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(16),
            || with_ctl(Ctl::glow_frame),
        );
        self.write_state();
    }

    /// One frame of the glow and Claude's pointer: the model moves on, and the windows draw it over the page area
    /// while the page in front is shown live (not under a menu's still, not an internal page). Gone: the windows
    /// hide and the frames stop.
    fn glow_frame(&mut self) {
        self.glow_frames += 1;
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
            self.glow_win = None;
            self.glow_timer.stop();
            self.write_state();
            return;
        };
        let ended = was_on && !host.glow.on();
        let reduced = host.glow.reduced();
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let p = page_rect(&app);
        let scale = app.window().scale_factor();
        let s = f64::from(scale);
        let host = &mut self.helper;
        for (x, y, press) in host.take_pointer_goes() {
            // A first point comes in from the right edge's middle, where the glow comes in.
            let enter = (f64::from(p.w) - 1.0, f64::from(p.h) / 2.0);
            host.pointer.go(now, (x * s, y * s), press, enter, reduced);
        }
        if !host.glow.on() {
            host.pointer.hide();
        }
        // An extension's toolbar popup is a view above the page, not an overlay (the phase stays live), and the
        // glow's windows would sit above it: hidden while one is open.
        let show = p.w > 0
            && p.h > 0
            && self.shell.phase() == fb_web::url::Phase::Live
            && self.shell.internal_page().is_none()
            && !self.shell.ext_popup_open();
        if !show {
            if let Some(w) = self.glow_win.as_mut() {
                w.hide();
            }
        } else {
            if self.glow_win.is_none() && !self.glow_failed {
                match glow_window::GlowWindows::new(self.hwnd) {
                    Ok(w) => self.glow_win = Some(w),
                    Err(why) => {
                        self.glow_failed = true;
                        log::warn!("the glow's windows could not be made: {why}");
                    }
                }
            }
            let detached = self
                .term
                .window
                .as_ref()
                .and_then(|t| term_glue::hwnd_of_window(t.window()));
            let host = &mut self.helper;
            if let Some(w) = self.glow_win.as_mut() {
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
        if self.hook.is_some() && (ended || self.glow_frames.is_multiple_of(8)) {
            self.write_state();
        }
    }

    /// The glow's facts for the e2e: the model and the windows.
    fn glow_facts(&self) -> serde_json::Value {
        let mut v = self.helper.glow_json();
        v["windows"] = self
            .glow_win
            .as_ref()
            .map_or(serde_json::Value::Null, glow_window::GlowWindows::facts);
        v["shown"] = serde_json::json!(
            self.glow_win
                .as_ref()
                .is_some_and(glow_window::GlowWindows::shown)
        );
        v["failed"] = serde_json::json!(self.glow_failed);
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
                            with_ctl(move |c| {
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
            icon: self.site_icons.get(&host).map(|i| {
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

    /// Shows the records: the star, the suggestions, the history page, the bookmarks and their menu.
    fn show_records(&mut self, app: &AppWindow, v: &ShellView) {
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
        if key == self.shown.key {
            return;
        }
        self.shown.key = key;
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
        if suggestions != self.shown.suggestions {
            app.set_suggestions(slint::ModelRc::new(slint::VecModel::from(
                suggestions.clone(),
            )));
            self.shown.suggestions = suggestions;
        }
        let open = v.history.is_some();
        if open != self.shown.history_open {
            app.set_history_open(open);
            self.shown.history_open = open;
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
        set_rows(&self.history_model, history, |a, b| a.url == b.url);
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
        set_rows(&self.bookmark_model, bookmarks, |a, b| {
            a.title == b.title && a.folder == b.folder && a.inner == b.inner
        });
        let menu: Vec<slint::SharedString> =
            v.bookmark_menu.iter().map(|m| m.as_str().into()).collect();
        if menu != self.shown.menu
            || (app.get_bookmark_menu_x(), app.get_bookmark_menu_y()) != self.bookmark_menu_at
                && !menu.is_empty()
        {
            app.set_bookmark_menu_x(self.bookmark_menu_at.0);
            app.set_bookmark_menu_y(self.bookmark_menu_at.1);
            app.set_bookmark_menu_items(slint::ModelRc::new(slint::VecModel::from(menu.clone())));
            self.shown.menu = menu;
        }
    }

    /// Takes the still's cover away, if one shows, and notes why (PR 15).
    fn end_cover(&mut self, why: &'static str) {
        if let Some(c) = self.cover.take() {
            let shown = wall_ms()
                .saturating_sub(u64::try_from(c.shown_at.elapsed().as_millis()).unwrap_or(0));
            let facts = (c.hidden_after, Some(c.view_at_show));
            c.close();
            self.note_cover(shown, why, facts);
            self.cover_timer.stop();
            if let Some(app) = self.app.upgrade() {
                app.set_page_bare(true);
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
        if self.cover_log.len() >= 16 {
            self.cover_log.remove(0);
        }
        self.cover_log.push(serde_json::json!([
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
        self.cover_timer.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(16),
            || {
                with_ctl(|c| {
                    let hwnd = c.hwnd;
                    let Some(cover) = &mut c.cover else {
                        c.cover_timer.stop();
                        return;
                    };
                    if let Some(why) = cover.look(hwnd) {
                        if why == "timeout" {
                            log::info!("the still's cover went by its time-out");
                        }
                        c.end_cover(why);
                        c.stamp_bar();
                        c.write_state();
                    } else if let Some(app) = c.app.upgrade() {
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
                if let Some(app) = self.app.upgrade() {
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
        let Some(app) = self.app.upgrade() else {
            return;
        };
        // This sync shows whatever a later one was owed for.
        SYNC_OWED.take();
        self.sync_popup_frame(app.window().scale_factor());
        self.sync_click_guard(&app);
        let v = self.shell.view();
        // The rows: changed ones are set in place, so a row being pressed keeps its state.
        let mut rows: Vec<TabRow> = v.rows.iter().map(|r| self.row(r)).collect();
        self.sync_tab_motion(&app, &v, &mut rows);
        if rows.len() == self.rows.row_count() {
            for (i, r) in rows.into_iter().enumerate() {
                if self.rows.row_data(i).as_ref() != Some(&r) {
                    self.rows.set_row_data(i, r);
                }
            }
        } else {
            self.rows.set_vec(rows);
        }
        let live: std::collections::HashSet<&str> = v.rows.iter().map(|r| r.id.as_str()).collect();
        self.icons.retain(|id, _| live.contains(id.as_str()));
        let collapsed = v.sidebar == SidebarMode::Collapsed;
        app.set_collapsed(collapsed);
        self.aim_slide(&app, collapsed);
        app.set_carrying(self.shell.dragging());
        app.set_url(v.address.as_str().into());
        // Another tab in front: the field shows its address, even while it holds the keys (the text typed
        // belonged to the tab before).
        let front = self.shell.active().map(str::to_string);
        if front != self.front {
            self.front = front;
            app.invoke_show_address();
            // A tooltip belongs to where the pointer was: a new front tab ends it, its window and any wait for one.
            self.tip_want = None;
            self.tip_timer.stop();
            self.close_tip_window();
            app.set_tip_shown(false);
            // Another switch ends a slide under way (its picture is of a tab no longer the one left).
            self.end_tab_slide("switch");
        } else if !app.get_address_focused() && app.get_draft().as_str() != v.address {
            // The field shows the page's address now (PR 16): the field's own `changed url` runs only at its next
            // frame, so after Back or Forward it showed the address before until something else drew.
            app.invoke_show_address();
        }
        if let Some((from, to)) = self.shell.take_switch() {
            self.try_tab_slide(&app, &v, &from, &to);
        }
        if self.tab_slide.is_some()
            && (self.cover.is_some()
                || self.shell.phase() != fb_web::url::Phase::Live
                || self.shell.omni() != shell::Omni::Closed)
        {
            self.end_tab_slide("overlay");
        }
        // The toolbar field without the keys shows the page, untouched: an Enter on an internal page's name after it
        // is the name again (the centered bar keeps what is typed in it while it is open).
        if !app.get_address_focused() && self.shell.omni() == shell::Omni::Closed {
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
        }
        // A bar set to Blur or Both shows the still blurred (`backdrop_glue`): made once per still on a thread of its
        // own; the view stays up until it comes (the shell waits for it), and the sharp still is decoded only when
        // the blurred one is not wanted, could not be made, or is late after the view hid anyway. While the view still
        // shows, it is decoded on a thread of its own and the shell waits for it the same way.
        let blur = self.still_wants_blur();
        let covering = self.shell.covering();
        let (png, generation) = self.shell.still();
        let has_png = png.is_some();
        let blurred = if blur && has_png {
            self.backdrop.blurred(generation).map(|b| b.cloned())
        } else {
            None
        };
        let blur_waiting = blur && has_png && self.backdrop.waiting(generation);
        let mut blur_png = None;
        let mut decode_png = None;
        if png.is_none() {
            // No still (the overlay closed): its pixels are let go, here and in the window.
            if self.still.1.is_some() {
                self.still = (generation, None);
                app.set_still(slint::Image::default());
            }
            self.backdrop.forget();
        } else {
            if blur && blurred.is_none() && !blur_waiting {
                blur_png = png.map(<[u8]>::to_vec);
            }
            let sharp_needed =
                !blur || matches!(blurred, Some(None)) || (blur_waiting && covering.is_none());
            if sharp_needed && self.still.0 != generation {
                if covering.is_some() {
                    // Copied once: not again while its decode runs.
                    decode_png = png
                        .filter(|_| !self.backdrop.decoding(generation))
                        .map(<[u8]>::to_vec);
                } else {
                    // The view is hidden already: the page area must not stay bare for a thread's answer.
                    let ready = png
                        .and_then(|b| still_cover::Ready::decode(b, png_image::STILL_MAX_PIXELS));
                    self.still = (generation, ready.map(still_cover::Picture::from));
                }
            }
        }
        let sharp = self.still.1.clone().filter(|_| self.still.0 == generation);
        let shown = match blurred {
            Some(Some(img)) => Some(img),
            _ => sharp,
        };
        if let Some(bytes) = blur_png {
            self.start_blur(generation, &bytes);
        }
        if let Some(bytes) = decode_png {
            self.start_decode(generation, &bytes);
        }
        let making = (blur && has_png && self.backdrop.waiting(generation))
            || (shown.is_none() && self.backdrop.decoding(generation));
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
                .and_then(|px| still_cover::Cover::show(self.hwnd, &tab, (r.x, r.y, r.w, r.h), px));
            self.end_cover("replaced");
            let covered = match cover {
                Ok(c) => {
                    self.cover = Some(c);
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
                if self.cover.is_some() {
                    self.watch_cover();
                }
            }
        } else if let Some(c) = &self.cover {
            if self.shell.phase() != fb_web::url::Phase::Still {
                // The overlay closed before the cover went.
                self.end_cover("closed");
            } else if self.shell.active() != Some(c.tab.as_str()) {
                // Another tab came to the front: the cover shows the old one's still.
                self.end_cover("tab");
            }
        }
        if self.shell.take_reveal_request() {
            reveal_after_draw(&app);
        }
        if self.shell.take_uncovered_hide() {
            // The view hid by the shell's time-out, with no cover: the page area is drawn again as after any hide.
            repaint_page_area(&app);
        }
        app.set_show_still(show_still);
        app.set_page_bare(self.cover.is_none());
        app.set_omni_open(v.omni);
        self.sync_quick_window();
        self.sync_omni_window();
        self.stamp_bar();
        app.set_ext_bubble(v.ext_bubble.as_deref().unwrap_or_default().into());
        self.show_find_and_downloads(&app, &v);
        self.show_shield(&app, &v);
        self.show_extensions(&app, &v);
        app.set_settings_open(v.settings_open);
        app.set_setup_open(v.setup_open);
        self.show_setup_art(&app, v.setup_open);
        self.show_term_prefs(&app, v.settings_open);
        self.show_quick_key(&app, v.settings_open);
        self.show_backdrop(&app, v.settings_open);
        self.show_newtab(&app, &v);
        self.show_crash(&app, &v);
        self.show_appearance(&app);
        self.show_window_look(&app);
        app.set_helper_actions(self.helper.actions());
        app.set_helper_glow(self.helper.show_glow);
        self.show_toolbar(&app);
        self.show_records(&app, &v);
        self.dispatch_ext();
        self.dispatch_store();
        self.dispatch_adblock();
        self.sync_menu_window();
        self.persist();
        self.write_state();
        // A Ctrl+Tab press starts the switcher's wait (or steps a bar already up) at once, not on the next tick.
        self.switcher_tick();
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
            e2e: self.e2e,
            reduced: app.global::<Motion>().get_reduce(),
            placed: dir.is_some(),
            busy: self.cover.is_some()
                || self.tab_slide.is_some()
                || self.slide.running()
                || self.shell.walking()
                || self.shell.phase() != fb_web::url::Phase::Live
                || self.shell.omni() != shell::Omni::Closed
                || r.w <= 0
                || r.h <= 0,
        };
        if let Some(why) = tab_slide::skip(&guards) {
            self.tab_slide_last = format!("skip: {why}");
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
            let kind = tab_slide::cover_kind(pic.map(|m| (m.width, m.height)), (r.w, r.h));
            let real = pic
                .filter(|_| kind == tab_slide::CoverKind::Picture)
                .and_then(|m| {
                    still_cover::StillPixels::from_rgba(m.width, m.height, m.pixels.clone())
                });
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
            self.hwnd,
            (r.x, r.y, r.w, r.h),
            to,
            dir,
            (&old.0, &new.0),
            ground,
        ) {
            Ok(mut run) => {
                run.woke =
                    self.shell.page_of(to).is_some_and(|p| !p.ready) || self.shell.ntp_waiting(to);
                self.tab_slide = Some(run);
                self.tab_slide_last = format!("running: {}, {}", old.1.word(), new.1.word());
                self.start_tab_slide_timer();
            }
            Err(why) => self.tab_slide_last = format!("skip: {why}"),
        }
    }

    /// Ends the slide under way (its window goes) and notes why.
    fn end_tab_slide(&mut self, why: &str) {
        if self.tab_slide.take().is_some() {
            self.tab_slide_last = format!("ended: {why}");
        }
        self.tab_slide_timer.stop();
    }

    /// The 16 ms tick of the slide: its picture takes its place, or it ends.
    fn on_tab_slide_frame(&mut self) {
        let Some(mut run) = self.tab_slide.take() else {
            self.tab_slide_timer.stop();
            return;
        };
        let moved = self.app.upgrade().is_none_or(|app| {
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
            let seen = loaded && still_cover::view_shows(self.hwnd, run.area);
            run.step(self.slide_now(), seen)
        };
        match why {
            None => self.tab_slide = Some(run),
            Some(why) => {
                drop(run);
                self.tab_slide_last = format!("ended: {why}");
                self.tab_slide_timer.stop();
            }
        }
    }

    fn start_tab_slide_timer(&mut self) {
        self.tab_slide_timer.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(SLIDE_STEP_MS),
            || with_ctl(Ctl::on_tab_slide_frame),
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
    fn sync_tab_motion(&mut self, app: &AppWindow, v: &ShellView, rows: &mut [TabRow]) {
        let carried = self.shell.carry_id().map(str::to_string);
        self.tab_ins = v
            .rows
            .iter()
            .map(|r| tab_motion::RowIn {
                id: r.id.clone(),
                pinned: r.pinned,
                offset: f64::from(r.offset),
                carried: carried.as_deref() == Some(r.id.as_str()),
            })
            .collect();
        for r in rows.iter() {
            self.tab_cache.insert(r.id.to_string(), r.clone());
        }
        let enabled = !self.e2e && !app.global::<Motion>().get_reduce();
        let now = self.slide_now();
        self.tab_motion.update(&self.tab_ins, now, enabled);
        let keep: std::collections::HashSet<String> = self
            .tab_ins
            .iter()
            .map(|r| r.id.clone())
            .chain(self.tab_motion.closed_ids().into_iter().map(str::to_string))
            .collect();
        self.tab_cache.retain(|id, _| keep.contains(id));
        let out = self.tab_motion.rows();
        if out.len() == rows.len() {
            for (r, o) in rows.iter_mut().zip(out) {
                r.offset = o.offset as f32;
                r.unborn = o.unborn as f32;
                r.bump = o.bump as f32;
            }
        }
        self.show_tab_ghosts(app);
        if self.tab_motion.running() {
            ask_frame(app);
            self.start_tab_timer();
        } else {
            self.tab_timer.stop();
        }
    }

    fn show_tab_ghosts(&self, app: &AppWindow) {
        let ghosts: Vec<GhostRow> = self
            .tab_motion
            .ghosts()
            .iter()
            .filter_map(|g| {
                let mut tab = self.tab_cache.get(&g.id)?.clone();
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
        if ghosts.is_empty() && self.tab_ghosts.row_count() == 0 {
            // Nothing before, nothing now.
        } else {
            self.tab_ghosts.set_vec(ghosts);
        }
        app.set_tab_tail(self.tab_motion.tail() as f32);
    }

    /// A frame begins (or the 16 ms step ticks): the rows' motion takes its place. True while more is owed.
    fn on_tab_frame(&mut self) -> bool {
        if !self.tab_motion.running() {
            self.tab_timer.stop();
            return false;
        }
        let Some(app) = self.app.upgrade() else {
            return false;
        };
        let now = self.slide_now();
        self.tab_motion.frame(&self.tab_ins, now);
        let out = self.tab_motion.rows();
        if out.len() == self.rows.row_count() {
            for (i, o) in out.iter().enumerate() {
                if let Some(mut r) = self.rows.row_data(i) {
                    let (off, un, bu) = (o.offset as f32, o.unborn as f32, o.bump as f32);
                    if r.offset != off || r.unborn != un || r.bump != bu {
                        r.offset = off;
                        r.unborn = un;
                        r.bump = bu;
                        self.rows.set_row_data(i, r);
                    }
                }
            }
        }
        self.show_tab_ghosts(&app);
        let more = self.tab_motion.running();
        if !more {
            self.tab_timer.stop();
            let keep: std::collections::HashSet<&str> =
                self.tab_ins.iter().map(|r| r.id.as_str()).collect();
            self.tab_cache.retain(|id, _| keep.contains(id.as_str()));
        }
        more
    }

    /// The 16 ms step beside the frames, as the slide has: a window that is not drawn still steps.
    fn start_tab_timer(&mut self) {
        if self.tab_timer.running() {
            return;
        }
        self.tab_timer.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(SLIDE_STEP_MS),
            || {
                if step_tabs() {
                    CTL.with(|c| {
                        if let Some(app) = c
                            .borrow()
                            .as_ref()
                            .and_then(|c| c.try_borrow().ok().and_then(|c| c.app.upgrade()))
                        {
                            ask_frame(&app);
                        }
                    });
                }
            },
        );
    }

    // ---- the sidebar's slide (PR 11, Flare's audit V3) ----

    /// The slide's clock: fractional ms since the controller was made.
    fn slide_now(&self) -> f64 {
        self.slide_t0.elapsed().as_secs_f64() * 1000.0
    }

    /// The sidebar's mode reached the window: its width heads for the new rest. A slide shows its start until its
    /// first frame takes the time ([`Ctl::on_frame`]). Outside the e2e, Windows' "animation effects" off jumps.
    fn aim_slide(&mut self, app: &AppWindow, collapsed: bool) {
        // Windows is asked only when the rest changes (every `sync` comes here).
        let changes = self.slide.target() != Some(side_slide::rest(collapsed));
        let reduced = changes && !self.e2e && animations_off();
        let owed = self.slide.aim(collapsed, reduced);
        if changes {
            self.slide_steps = SlideSteps::default();
        }
        app.set_side_w_now(self.slide.shown());
        app.set_side_sliding(self.slide.running());
        if owed {
            ask_frame(app);
            self.start_slide_timer();
        } else if !self.slide_held {
            // Toggled back before the first frame, or a jump: nothing owed, so the fallback step stops.
            self.slide_timer.stop();
        }
    }

    /// A frame begins: a slide that has not started starts now, and the width takes its place on the curve at
    /// this moment (`tick`: the fallback timer's step, not a frame). True while the slide owes more frames.
    fn on_frame(&mut self, tick: bool) -> bool {
        if self.slide_held {
            return false;
        }
        if !self.slide.running() {
            // Nothing to step (the slide ended or was undone elsewhere): the fallback step need not tick on.
            self.slide_timer.stop();
            return false;
        }
        let Some(app) = self.app.upgrade() else {
            return false;
        };
        let w = self.slide.frame(self.slide_now());
        app.set_side_w_now(w);
        let steps = &mut self.slide_steps;
        if tick {
            steps.ticks += 1;
        } else {
            steps.frames += 1;
        }
        let w = f64::from(w);
        if w > side_slide::RAIL_W + 0.5 && w < side_slide::FULL_W - 0.5 {
            steps.between += 1;
        }
        let more = self.slide.running();
        if !more {
            self.slide_timer.stop();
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
        let Some(app) = self.app.upgrade() else {
            return;
        };
        match ms {
            Some(ms) => {
                let w = self.slide.place(self.slide_now(), ms.max(0.0));
                app.set_side_w_now(w);
                self.slide_held = true;
            }
            None => {
                self.slide_held = false;
                if self.slide.running() {
                    ask_frame(&app);
                    self.start_slide_timer();
                } else {
                    // Held past its end: it has arrived, the fallback step stops and the docked terminal fits.
                    self.slide_timer.stop();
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
        if self.slide_timer.running() {
            return;
        }
        self.slide_timer.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(SLIDE_STEP_MS),
            || {
                if step_slide(true) {
                    CTL.with(|c| {
                        if let Some(app) = c
                            .borrow()
                            .as_ref()
                            .and_then(|c| c.try_borrow().ok().and_then(|c| c.app.upgrade()))
                        {
                            ask_frame(&app);
                        }
                    });
                }
            },
        );
    }

    /// Hands the session to its store when it changed since the last save (written on a short delay).
    fn persist(&mut self) {
        if self.ending {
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

    /// Looks at the window's size, place and mode: its normal bounds are saved when they changed. The e2e
    /// window is parked, so its place and mode are never saved (only its size).
    fn observe_window(&mut self) {
        if self.ending {
            return;
        }
        let Some(app) = self.app.upgrade() else {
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
        self.normal.observe(&o);
        let Some(mut st) = self.normal.state(o.maximised) else {
            return;
        };
        if self.e2e {
            st.x = None;
            st.y = None;
        }
        if self.window_saved.as_ref() != Some(&st) {
            self.window_store.save(&st);
            self.window_saved = Some(st);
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
        if let Some(url) = url {
            let acts = self.shell.open_handed(&url);
            self.apply(acts);
        }
        if self.real_focus {
            use windows_sys::Win32::UI::WindowsAndMessaging::{
                IsIconic, SW_RESTORE, SetForegroundWindow, ShowWindow,
            };
            // SAFETY: plain calls on our own live window, from its own thread.
            unsafe {
                if IsIconic(self.hwnd as *mut _) != 0 {
                    ShowWindow(self.hwnd as *mut _, SW_RESTORE);
                }
                SetForegroundWindow(self.hwnd as *mut _);
            }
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

    /// One sidebar row as Slint draws it, its icon decoded once per change.
    fn row(&mut self, r: &RowView) -> TabRow {
        let icon = if r.has_favicon {
            let scale = self
                .app
                .upgrade()
                .map_or(1.0, |app| app.window().scale_factor());
            let px = icon_px(MARK_ROW, scale);
            let cached = self
                .icons
                .get(&r.id)
                .filter(|(g, at, _)| *g == r.favicon_gen && *at == px);
            match cached {
                Some((_, _, img)) => img.clone(),
                None => {
                    let page = self.shell.page_of(&r.id);
                    let bytes = page.and_then(|p| p.favicon.as_deref());
                    let img = bytes.and_then(|b| icon_image(b, px));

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
                    }
                    self.icons
                        .insert(r.id.clone(), (r.favicon_gen, px, img.clone()));
                    img
                }
            }
        } else {
            None
        };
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
        let (front, wash, wash_hover) = if coloured {
            // A page with no site (an app page, the new tab, a blank) has no colour of its own to wash with.
            let base = if r.app_page.is_some() || host.is_empty() {
                tab_colour::Base::Neutral
            } else {
                self.tint_cache
                    .get(&host)
                    .unwrap_or_else(|| tab_colour::hashed(key))
            };
            let w = tab_colour::wash(base, &self.tint_ground, self.tint_prefs.intensity);
            let c = |p: [u8; 4]| slint::Color::from_argb_u8(p[3], p[0], p[1], p[2]);
            (c(w.front), c(w.rest), c(w.hover))
        } else {
            (
                slint::Color::from_rgb_u8(tr, tg, tb),
                slint::Color::default(),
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
            wash_hover,
            detail: detail.into(),
            id: r.id.as_str().into(),
            title: r.title.as_str().into(),
            has_icon: icon.is_some(),
            icon: icon.unwrap_or_default(),
            active: r.active,
            pinned: r.pinned,
            loading: r.loading,
            sleep: r.sleep,
            keep_awake: r.keep_awake,
            offset: r.offset,
            page: r.app_page.map_or(0, shell::AppPage::number),
            unborn: 0.0,
            bump: 0.0,
        }
    }

    fn write_state(&self) {
        let Some(hook) = &self.hook else { return };
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let r = window_park::report(self.hwnd);
        // Under `--e2e-focus` the window may be focusable and in front, but only on a hidden desktop: the one
        // thing that keeps it off the person's screen is checked instead.
        let problems = if self.real_focus {
            if !window_park::on_test_desktop() {
                vec!["--e2e-focus off the e2e's hidden desktop".to_string()]
            } else {
                Vec::new()
            }
        } else {
            r.problems()
        };
        let park = e2e::Park {
            rect: r.rect,
            ex_style: r.ex_style,
            foreground: r.foreground,
            problems,
        };
        let size = app.window().size();
        let ui = e2e::UiFacts {
            popup_frame: self
                .popup_frame
                .as_ref()
                .map_or(serde_json::Value::Null, |f| {
                    f.facts(self.hwnd, self.shell.popup_view_region())
                }),
            address: app.get_draft().to_string(),
            address_focused: app.get_address_focused(),
            page_rect: (
                app.get_page_x(),
                app.get_page_y(),
                app.get_page_w(),
                app.get_page_h(),
            ),
            edges: edges_facts(self.hwnd, &page_rect(&app), size.width, size.height),
            app_job: match APP_JOB.load(std::sync::atomic::Ordering::Relaxed) {
                0 => serde_json::Value::Null,
                raw => serde_json::json!(fb_win::job::pids_of(raw).unwrap_or_default()),
            },
            sidebar_w: app.get_sidebar_w(),
            window: (
                i32::try_from(size.width).unwrap_or(-1),
                i32::try_from(size.height).unwrap_or(-1),
            ),
            scale: app.window().scale_factor(),
            menu_shown: app.get_menu_open(),
            still_shown: app.get_show_still(),
            still_picture: app.get_has_still(),
            find_shown: app.get_find_open(),
            find_focused: app.get_find_focused(),
            find_text: app.get_find_query().to_string(),
            downloads_shown: app.get_downloads_open(),
            downloads_focused: app.get_downloads_focused(),
            shield_shown: app.get_shield_open(),
            shield_focused: app.get_shield_focused(),
            shield_count: app.get_shield_count(),
            shield_lists: app.get_shield_lists().to_string(),
            shield_about: app.get_shield_about().to_string(),
            extensions_shown: app.get_extensions_open(),
            extensions_focused: app.get_extensions_focused(),
            settings_shown: app.get_settings_open(),
            settings_focused: app.get_settings_focused(),
            ext_row: (app.get_ext_row_x(), app.get_ext_row_y()),
            sidebar_sliding: app.get_side_sliding(),
            sidebar_now: app.get_side_w_now(),
            sidebar_steps: (
                self.slide_steps.frames,
                self.slide_steps.ticks,
                self.slide_steps.between,
            ),
            sidebar_timer: self.slide_timer.running(),
            tools: (
                app.get_tools_ext_x(),
                app.get_tools_right(),
                app.get_window_buttons_x(),
            ),
            tool_row: (app.get_ext_row_x(), app.get_ext_row_y(), app.get_field_x()),
            tip_box: self.tip_want.as_ref().map(|w| [w.1, w.2, w.3, w.4]),
            dialog_drawn: app.get_ext_dialog_open(),
            dialog_focused: app.get_ext_dialog_has_focus(),
            dialog_yes: [
                app.get_ext_dialog_yes_x(),
                app.get_ext_dialog_yes_y(),
                app.get_ext_dialog_yes_w(),
                app.get_ext_dialog_yes_h(),
            ],
            dialog_no: [
                app.get_ext_dialog_no_x(),
                app.get_ext_dialog_no_y(),
                app.get_ext_dialog_no_w(),
                app.get_ext_dialog_no_h(),
            ],
            bubble_drawn: !app.get_ext_bubble().is_empty(),
            bar_right: app.get_bar_right(),
            tip: (
                self.tip_text_shown(&app).is_some(),
                self.tip_want.as_ref().map(|w| w.0.clone()),
            ),
            tip_window: self
                .tip_window
                .as_ref()
                .map_or(serde_json::Value::Null, |t| t.facts(self.hwnd)),
            tip_over_page: self.tip_window.as_ref().is_some_and(|t| {
                let p = page_rect(&app);
                let r = t.rect;
                let f = |v: i32| v as f32;
                overlaps(
                    (f(r.0), f(r.1), f(r.2), f(r.3)),
                    (f(p.x), f(p.y), f(p.w), f(p.h)),
                )
            }),
            click_guard: self
                .click_guard
                .as_ref()
                .map_or(serde_json::Value::Null, |g| g.facts(self.hwnd)),
            glow: self.glow_facts(),
            ext_get_btn: [
                app.get_ext_get_x(),
                app.get_ext_get_y(),
                app.get_ext_get_w(),
                app.get_ext_get_h(),
            ],
            layout: layout_json(&app.get_layout_facts()),
            cmd_done: self.cmd_done,
        };
        let mut state = e2e::shell_json(self.hwnd, &self.shell, &park, &ui);
        state["launched"] = serde_json::json!(self.launched);
        state["omni"]["window"] = self.omni_window_json();
        state["dl_popup"] = self.dl_popup_json();
        // The old keys, from the bar's window (the e2e's scenarios read them).
        let ow = state["omni"]["window"].clone();
        state["omni"]["drawn"] = ow["shown"].clone();
        // Focused once it is also on the screen (its keys go to it only then).
        state["omni"]["focused"] = serde_json::json!(ow["focused"] == true && ow["shown"] == true);
        state["omni"]["text"] = ow["text"].clone();
        state["omni"]["shown"] = ow["t"].clone();
        state["omni"]["box"] = ow["box"].clone();
        // Window coordinates of the main window (the bar's own are from its top).
        let top = ow["box"][1].as_f64().unwrap_or(0.0);
        let at_top = |k: &str| serde_json::json!(top + ow[k].as_f64().unwrap_or(0.0));
        state["omni"]["rows_y"] = at_top("rows_y");
        state["layout"]["omni_bottom"] = at_top("list_bottom");
        state["layout"]["omni_scrolls"] = ow["list_scrolls"].clone();
        state["layout"]["omni_view_top"] = at_top("view_top");
        state["layout"]["omni_view_h"] = ow["view_h"].clone();
        state["layout"]["omni_scrolled"] = ow["scrolled"].clone();
        state["snapshot"] = self.snapshot.clone();
        // The still's covers (PR 15): when each showed and went (wall clock ms), why it went, ms from its show until
        // the view was seen hidden, and whether the view was seen shown at the show; a still with no cover is a
        // line "no-cover: <why>".
        state["covers"] = serde_json::json!(self.cover_log);
        state["cover_up"] = serde_json::json!(self.cover.is_some());
        // The marks the pages draw (PR 12): how many rows show a site's or an extension's own icon.
        let with_icon = |n: usize, has: &dyn Fn(usize) -> bool| (0..n).filter(|&i| has(i)).count();
        state["marks"] = serde_json::json!({
            "site_icons": self.site_icons.len(),
            "history_rows": self.history_model.row_count(),
            "download_rows": self.download_model.row_count(),
            "ext_rows": self.ext_model.row_count(),
            "history_icons": with_icon(self.history_model.row_count(), &|i| {
                self.history_model.row_data(i).is_some_and(|r| r.has_icon)
            }),
            "bookmark_icons": with_icon(self.bookmark_model.row_count(), &|i| {
                self.bookmark_model.row_data(i).is_some_and(|r| r.has_icon)
            }),
            "ext_icons": with_icon(self.ext_model.row_count(), &|i| {
                self.ext_model.row_data(i).is_some_and(|r| r.has_icon)
            }),
        });
        state["term"] = self.term_json(&app);
        // PR 28: the settings frame's section, the terminal's key and start, the cog's and the nav's boxes.
        state["settings"]["any"] = serde_json::json!(app.get_settings_any());
        state["settings"]["section"] = serde_json::json!(app.get_settings_current());
        state["settings"]["sub"] = serde_json::json!(app.get_settings_sub());
        state["settings"]["across"] = serde_json::json!(app.get_settings_across());
        state["settings"]["nav_item"] = serde_json::json!([
            app.get_nav_item_x(),
            app.get_nav_item_y(),
            app.get_nav_item_w(),
            app.get_nav_item_h()
        ]);
        state["settings"]["nav_step"] =
            serde_json::json!([app.get_nav_step_x(), app.get_nav_step_y()]);
        state["settings"]["key_change"] = serde_json::json!([
            app.get_key_change_x(),
            app.get_key_change_y(),
            app.get_key_change_w(),
            app.get_key_change_h()
        ]);
        state["settings"]["term_key"] = serde_json::json!(app.get_term_key_label().to_string());
        state["settings"]["term_key_default"] = serde_json::json!(app.get_term_key_default());
        state["settings"]["recording"] = serde_json::json!(app.get_key_recording());
        state["settings"]["key_note"] = serde_json::json!(app.get_key_note().to_string());
        state["settings"]["key_note_error"] = serde_json::json!(app.get_key_note_error());
        state["settings"]["term_start"] = serde_json::json!(app.get_term_start());
        state["settings"]["term_command"] = serde_json::json!(app.get_term_command().to_string());
        state["settings"]["quick_key"] = self.quick_key_json(&app);
        // The Backgrounds card as the page shows it, and the blurred stills made.
        state["settings"]["backdrop"] = serde_json::json!({
            "search": app.get_search_backdrop(),
            "quick": app.get_quick_backdrop(),
            "note": app.get_backdrop_note().to_string(),
        });
        state["crash"] =
            serde_json::json!({ "open": app.get_crash_open(), "window": self.crash_win_json() });
        state["newtab"] = serde_json::json!({
            "open": app.get_newtab_open(),
            "background": app.get_newtab_background(),
            "tiles": app.get_newtab_tiles().row_count(),
            "has_picture": app.get_newtab_has_picture(),
            "web": self.shell.ntp_in_use(),
            "web_dialog_requests": self.ntp.dialog_requests,
            "art": self.newtab.art_state().0,
            "still": self.newtab.prefs.still,
            "count": self.newtab.prefs.count,
            "hidden": self.newtab.prefs.hidden,
            "added": self.newtab.prefs.added,
            "adding": app.get_newtab_adding(),
            "dialog_requests": self.newtab.dialog_requests,
            "note": self.newtab.note.clone().unwrap_or_default(),
        });
        let look = self.theme.look();
        state["settings"]["appearance"] = serde_json::json!({
            "choice": self.theme.appearance.word(),
            "index": app.get_appearance(),
            "dark": look.dark,
            "system_dark": self.theme.system_dark,
            "sun": self.theme.sun,
            "sun_dark": self.theme.sun_dark,
            "note": app.get_appearance_note().to_string(),
        });
        state["settings"]["tab_switch_effect"] = serde_json::json!({
            "on": self.tab_effect,
            "running": self.tab_slide.is_some(),
            "last": self.tab_slide_last,
        });
        state["settings"]["window_look"] = serde_json::json!({
            "choice": self.window_look.look.word(),
            "index": app.get_window_look(),
        });
        state["still_blur"] = serde_json::json!({
            "made": self.backdrop.made,
            "wanted": self.still_wants_blur(),
        });
        state["face_look"] = serde_json::json!(app.get_face_look());
        // The quick message bar and its sends (docs/quick-message.md).
        state["quick"] = self.quick_json(&app);
        state["quick"]["picker"] = self.picker_json();
        state["quick"]["dot"] = self.quick_dot_json();
        state["card"] = self.card_json();
        // The keys the page engine's accelerator hook heard (and whether the app took each), and the e2e's typed keys.
        state["page_keys"] = serde_json::json!({
            "heard": fb_web::host::heard_keys().iter().map(|(k, taken)| serde_json::json!({
                "vk": k.vk, "ctrl": k.ctrl, "shift": k.shift, "alt": k.alt, "taken": taken,
            })).collect::<Vec<_>>(),
            "typed": self.os_keys,
        });
        // PR 30: the toolbar's pins, its menu and the Toolbar section's rows and boxes.
        state["toolbar"]["pins"] = self.toolbar_json(&app);
        state["toolbar"]["dock"] = self.dock_json(&app);
        state["toolbar"]["cog"] = serde_json::json!([
            app.get_cog_x(),
            app.get_cog_y(),
            app.get_cog_w(),
            app.get_cog_h()
        ]);
        hook.write(&state);
    }

    /// A key the window's widgets did not take, as its virtual-key code ([`slint_vk`]).
    fn slint_key(&mut self, vk: u32, mods: (bool, bool, bool), repeat: bool) {
        self.hide_tip();
        let key = Key::new(vk, mods.0, mods.1, mods.2);
        let acts = self.shell.on_key(&key, repeat);
        self.apply(acts);
    }

    /// The address field's Enter: the page goes there and takes the keys back.
    fn submit(&mut self, text: &str) {
        if self.shell.submit_address(text) {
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
        self.app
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
        let taken = self.app.upgrade().is_some_and(|app| {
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
        if self.real_focus && front as isize != self.hwnd {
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
        if let Some(app) = self.app.upgrade() {
            app.set_menu_x(x);
            app.set_menu_y(y);
        }
        self.shell.open_menu(&id, Instant::now());
        self.sync();
    }

    /// A tooltip is asked for (`text` empty: the pointer left). It shows after a short rest, in its own window above
    /// the page (PR 23): the page is never hidden or stilled for a tooltip.
    fn tip(&mut self, text: String, b: (f32, f32, f32, f32)) {
        if text.is_empty() {
            self.hide_tip();
            return;
        }
        self.tip_want = Some((text, b.0, b.1, b.2, b.3));
        self.tip_timer
            .start(slint::TimerMode::SingleShot, TIP_WAIT, || {
                with_ctl(Ctl::show_tip)
            });
    }

    fn show_tip(&mut self) {
        let Some((text, x, y, w, h)) = self.tip_want.clone() else {
            return;
        };
        let Some(app) = self.app.upgrade() else {
            return;
        };
        // No tooltip over an open toolbar popup: the pointer is on its way into the popup (PR 14), and the popup's
        // view would sit over the bubble.
        if self.shell.dragging() || self.menu_is_up() || self.shell.ext_popup_open() {
            return;
        }
        // No tooltip while another app is in front (its rest may end after an Alt+Tab).
        if !tip_window::may_show(self.e2e, self.hwnd, tip_window::foreground_root()) {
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
            tip_window::TipWindow::show(self.hwnd, &text, &b, at, Some(arrow))
                .map_err(|e| log::warn!("the tooltip's window could not show: {e}"))
                .ok()
        });
        if let Some(tw) = shown {
            self.tip_window = Some(tw);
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
        if let Some(tw) = self.tip_window.take() {
            tw.close();
        }
    }

    pub(crate) fn hide_tip(&mut self) {
        self.tip_want = None;
        self.tip_timer.stop();
        let had_window = self.tip_window.is_some();
        self.close_tip_window();
        if let Some(app) = self.app.upgrade()
            && (app.get_tip_shown() || had_window)
        {
            app.set_tip_shown(false);
            self.write_state();
        }
    }

    /// The tooltip shows now: its text, in its own window or Slint's bubble (for the e2e and the terminal's facts).
    pub(crate) fn tip_text_shown(&self, app: &AppWindow) -> Option<String> {
        if let Some(tw) = &self.tip_window {
            Some(tw.text.clone())
        } else if app.get_tip_shown() {
            Some(app.get_tip_text().to_string())
        } else {
            None
        }
    }

    /// One of the e2e runner's commands, through the same paths as the person's keys and clicks.
    fn run_cmd(&mut self, id: u64, cmd: e2e::Cmd) {
        use e2e::Cmd;
        let Some(app) = self.app.upgrade() else {
            return;
        };
        match cmd {
            Cmd::Key { key, repeat } => {
                let acts = self.shell.on_key(&key, repeat);
                self.apply(acts);
            }
            Cmd::CtrlUp => self.shell.ctrl_released(),
            Cmd::Address(text) => {
                // The field takes the keys, then Enter submits the text (the same path as the field's own).
                self.apply(vec![UiAct::FocusAddress]);
                self.submit(&text);
            }
            Cmd::Pick(i) => {
                let top = f64::from(app.get_list_top());
                let y = top + f64::from(ROW_PITCH) * i as f64 + 10.0;
                let acts = self.shell.drag_press(i, y, top);
                self.shell.drag_release();
                self.apply(acts);
            }
            Cmd::Close(i) => {
                let acts = self.shell.close_index(i);
                self.apply(acts);
            }
            Cmd::NewTab => {
                let acts = self.shell.new_blank_tab();
                self.apply(acts);
            }
            Cmd::Menu(i) => {
                let top = app.get_list_top();
                let x = app.get_sidebar_w() as f32 / app.window().scale_factor() - 30.0;
                self.open_menu(i, x, top + ROW_PITCH * i as f32 + 15.0);
            }
            Cmd::MenuPick(item) => {
                if let Some(item) = MenuItem::of_index(item) {
                    let acts = self.shell.menu_pick(item);
                    self.apply(acts);
                }
            }
            Cmd::MenuClose => self.shell.close_menu(),
            Cmd::Sidebar => self.shell.toggle_sidebar(),
            Cmd::Resize(w, h) => app.window().set_size(slint::PhysicalSize::new(w, h)),
            Cmd::Drag { from, to } => {
                let top = f64::from(app.get_list_top());
                let p = f64::from(ROW_PITCH);
                let start = top + p * from as f64 + 10.0;
                // The leading edge passes the middle of the row before the slot (down) or of the slot's row (up).
                let dx = if to > from {
                    (to as f64 - 1.0 - from as f64) * p + 1.0
                } else {
                    (to as f64 - from as f64) * p + p / 2.0 - 1.0
                };
                let acts = self.shell.drag_press(from, start, top);
                for k in 1..=4 {
                    self.shell.drag_move(start + dx * f64::from(k) / 4.0);
                }
                self.shell.drag_release();
                self.apply(acts);
            }
            Cmd::Cdp { method, params } => self.shell.run_cdp(id, &method, &params),
            Cmd::Type(text) => {
                // The field takes the keys, then the text is typed into it (the same path as the field's own
                // edit: its text, then the handler).
                self.apply(vec![UiAct::FocusAddress]);
                app.invoke_type_address(text.as_str().into());
                self.shell.address_typed(&text);
            }
            Cmd::SuggestMove(d) => self.shell.suggest_move(d),
            Cmd::SuggestPick(i) => {
                let acts = self.shell.pick_suggestion(i);
                self.apply(acts);
            }
            Cmd::Star => {
                self.shell.toggle_star();
            }
            Cmd::HistorySearch(text) => {
                app.set_history_query(text.as_str().into());
                self.shell.history_search(&text);
            }
            Cmd::HistoryDelete(i) => self.shell.history_delete(i),
            Cmd::HistoryLast(minutes) => self.shell.history_delete_last(minutes),
            Cmd::HistoryClear => self.shell.history_clear(),
            Cmd::HistoryOpen(i) => {
                let acts = self.shell.history_open_row(i);
                self.apply(acts);
            }
            Cmd::HistoryClose => {
                let acts = self.shell.close_history();
                self.apply(acts);
            }
            Cmd::BookmarkClick(i) => {
                let acts = self.shell.bookmark_click(i);
                self.apply(acts);
            }
            Cmd::BookmarkFolder => self.shell.add_bookmark_folder(),
            Cmd::BookmarkMenu(i) => {
                self.bookmark_menu_at = (40.0, 200.0);
                self.shell.open_bookmark_menu(i);
            }
            Cmd::BookmarkMenuPick(i) => {
                let acts = self.shell.bookmark_menu_pick(i);
                self.apply(acts);
            }
            // Real input through the window: Slint routes it to the element that holds the keys or is under the
            // point, so the `.slint` bindings and their callbacks run as for the person (nothing reaches the
            // system's input: the window stays parked and unfocused).
            Cmd::Keys(text) => {
                self.apply(vec![UiAct::FocusAddress]);
                for c in text.chars() {
                    key_event(&app, slint::SharedString::from(c.to_string()));
                }
            }
            Cmd::TypeHere(text) => {
                // Into the window that holds the keys: the quick bar's while it is open, the detached terminal's while
                // it is out.
                let target = match (self.keys_window(), self.term.window.as_ref()) {
                    (Some(q), _) => q,
                    (None, Some(w)) => w.window(),
                    (None, None) => app.window(),
                };
                for c in text.chars() {
                    key_event_in(target, slint::SharedString::from(c.to_string()));
                }
            }
            Cmd::Press(name) => {
                use slint::platform::Key;
                let k = match name.as_str() {
                    "down" => Key::DownArrow,
                    "up" => Key::UpArrow,
                    "home" => Key::Home,
                    "end" => Key::End,
                    "enter" => Key::Return,
                    _ => Key::Escape,
                };
                let target = match (self.keys_window(), self.term.window.as_ref()) {
                    (Some(q), _) => q,
                    (None, Some(w)) => w.window(),
                    (None, None) => app.window(),
                };
                key_event_in(target, slint::SharedString::from(k));
            }
            Cmd::ClickSuggestion(i) => {
                // The centered bar's rows while it is open (in its own window), else the toolbar field's list.
                if let Some(w) = self.owin.window.as_ref().filter(|_| self.owin.shown) {
                    // A row sits under the section labels above it (the empty field's list).
                    let lead = self.shown.suggestions.get(i).map_or(0, |r| r.lead);
                    let (x, y) = (
                        60.0,
                        w.get_rows_y()
                            + omni_window::ROW_H * i as f32
                            + w.get_head_h() * lead as f32
                            + omni_window::ROW_H / 2.0,
                    );
                    let position = slint::LogicalPosition::new(x, y);
                    let button = slint::platform::PointerEventButton::Left;
                    use slint::platform::WindowEvent;
                    w.window()
                        .dispatch_event(WindowEvent::PointerMoved { position });
                    w.window()
                        .dispatch_event(WindowEvent::PointerPressed { position, button });
                    w.window()
                        .dispatch_event(WindowEvent::PointerReleased { position, button });
                } else {
                    click_at(
                        &app,
                        app.get_suggest_x() + 40.0,
                        app.get_suggest_y() + 4.0 + 34.0 * i as f32 + 17.0,
                    );
                }
            }
            Cmd::ClickAddress => {
                // A click on the toolbar field takes the keys from the bar's window: the bar closes, as the window's
                // own loss of the keys does for a real click (the e2e's windows never get the system's focus).
                if self.shell.omni() == shell::Omni::Open {
                    self.omni_blurred();
                }
                click_at(
                    &app,
                    app.get_field_x() + app.get_field_w().min(200.0) / 2.0,
                    18.0,
                );
            }
            Cmd::Find(text) => {
                // The bar opens and its field takes the keys, then the text is typed into it (the same path as
                // the field's own edit: its text, then the handler).
                let acts = self.shell.open_find();
                self.apply(acts);
                app.set_find_query(text.as_str().into());
                self.shell.find_typed(&text);
            }
            Cmd::FindNext => self.shell.find_step(true),
            Cmd::FindPrevious => self.shell.find_step(false),
            Cmd::FindClose => {
                let acts = self.shell.close_find();
                self.apply(acts);
            }
            Cmd::DownloadsButton => {
                self.dl_popup_click();
                self.sync();
            }
            Cmd::DownloadsPopupAll => self.dl_popup_all(),
            Cmd::Downloads => {
                let acts = self.shell.toggle_downloads();
                self.apply(acts);
            }
            // The runner names a row by its place now; the list's buttons name it by id, as the window's do.
            Cmd::DownloadPause(i) => {
                let id = self.download_id(i);
                self.shell.download_control(id, DownloadControl::Pause);
            }
            Cmd::DownloadResume(i) => {
                let id = self.download_id(i);
                self.shell.download_control(id, DownloadControl::Resume);
            }
            Cmd::DownloadCancel(i) => {
                let id = self.download_id(i);
                self.shell.download_control(id, DownloadControl::Cancel);
            }
            Cmd::DownloadOpen(i) => {
                let acts = self.shell.download_open(self.download_id(i));
                self.apply(acts);
            }
            Cmd::DownloadShow(i) => {
                let acts = self.shell.download_show(self.download_id(i));
                self.apply(acts);
            }
            Cmd::DownloadRemove(i) => {
                let id = self.download_id(i);
                self.shell.download_remove(id);
            }
            Cmd::Shield => {
                let acts = self.shell.toggle_shield();
                self.apply(acts);
            }
            Cmd::ShieldSite => {
                let acts = self.shell.shield_switch(false);
                self.apply(acts);
            }
            Cmd::ShieldAll => {
                let acts = self.shell.shield_switch(true);
                self.apply(acts);
            }
            Cmd::ShieldClose => {
                let acts = self.shell.close_shield();
                self.apply(acts);
            }
            Cmd::ShieldScrollEnd => app.invoke_shield_scroll_to_end(),
            Cmd::Settings => {
                let acts = self.shell.toggle_settings();
                self.apply(acts);
            }
            Cmd::SettingsActions => self.toggle_helper_actions(),
            Cmd::SettingsGlow => self.toggle_helper_glow(),
            Cmd::GlowShot {
                path,
                level,
                pointer,
            } => {
                let scale = app.window().scale_factor();
                let pointer = pointer.map(|(x, y)| (f64::from(x), f64::from(y)));
                self.helper_glow_shot(&path, f64::from(level) / 100.0, pointer, scale);
            }
            Cmd::SettingsClose => {
                let acts = self.shell.close_settings();
                self.apply(acts);
            }
            Cmd::TermDock(i) => self.term_dock(i),
            Cmd::TermNewTab => self.term_new_tab(),
            Cmd::TermButton => app.invoke_terminal_clicked(),
            Cmd::TermCloseTab(i) => self.term_close_tab(i),
            Cmd::TermPickTab(i) => self.term_pick_tab(i),
            Cmd::TermHide => self.toggle_terminal(),
            Cmd::TermFocus => self.focus_terminal(),
            Cmd::TermPointer {
                kind,
                button,
                x,
                y,
                mods,
            } => {
                self.term_pointer(kind, button, x as f32, y as f32, mods);
            }
            Cmd::TermBody(events) => self.term_body_events(events),
            Cmd::TermCloseClick { stay } => self.term_close_click(stay),
            Cmd::TermCloseHover(on) => self.term_close_hover(on),
            Cmd::TermFind(text) => {
                self.term_find(&text, None);
            }
            Cmd::TermWheel { dy, x, y, mods } => {
                self.term_wheel(dy as f32, x as f32, y as f32, mods)
            }
            Cmd::TermKey {
                text,
                ctrl,
                shift,
                alt,
            } => {
                self.term_key(&text, ctrl, shift, alt);
            }
            Cmd::CloseWindow => {
                if let Some(hwnd) = hwnd_of(&app) {
                    fb_win::loop_window::post_close(hwnd);
                }
            }
            Cmd::CloseAllWindows => fb_win::loop_window::post_close_to_all(),
            Cmd::LoseLoopWindow => fb_win::loop_window::destroy(),
            Cmd::TermCloseWindow => {
                // The same path as the detached window's own X.
                if let Some(w) = self.term.window.as_ref() {
                    w.window()
                        .dispatch_event(slint::platform::WindowEvent::CloseRequested);
                }
            }
            Cmd::Extensions => {
                let acts = self.shell.toggle_extensions();
                self.apply(acts);
            }
            Cmd::ExtClose => {
                let acts = self.shell.close_extensions();
                self.apply(acts);
            }
            // The page's field: its text, then its Install. The page's callbacks would run the same shell call,
            // but from inside this command they are put off to a later turn of the loop (the window's state is
            // borrowed here), so the state the runner reads as this command's could still be the one before it:
            // the shell is called here directly, and the command is done only once the call has run.
            Cmd::ExtInstall(text) => {
                app.set_ext_field(text.as_str().into());
                let acts = self.shell.ext_install(&text);
                self.apply(acts);
            }
            Cmd::ExtConfirm(yes) => {
                let acts = self.shell.ext_dialog(yes);
                self.apply(acts);
            }
            Cmd::ExtToggle(i) => self.shell.ext_toggle(i),
            Cmd::ExtPin(i) => self.shell.ext_pin(i),
            Cmd::ExtRemove(i) => self.shell.ext_remove(i),
            Cmd::ExtOptions(i) => {
                let acts = self.shell.ext_options(i);
                self.apply(acts);
            }
            // A left click through the window at the middle of the button's box, where the bar or the page draws
            // it, so its TouchArea and callback run as for the person's click. A button that is hidden or has no
            // width gets no click (the runner then sees nothing happen).
            Cmd::DialogClick(yes) => {
                let (x, y, w, h) = if yes {
                    (
                        app.get_ext_dialog_yes_x(),
                        app.get_ext_dialog_yes_y(),
                        app.get_ext_dialog_yes_w(),
                        app.get_ext_dialog_yes_h(),
                    )
                } else {
                    (
                        app.get_ext_dialog_no_x(),
                        app.get_ext_dialog_no_y(),
                        app.get_ext_dialog_no_w(),
                        app.get_ext_dialog_no_h(),
                    )
                };
                if app.get_ext_dialog_open() && w > 0.0 {
                    click_at(&app, x + w / 2.0, y + h / 2.0);
                }
            }
            Cmd::ExtGet => {
                let (w, h) = (app.get_ext_get_w(), app.get_ext_get_h());
                if w > 0.0 {
                    click_at(
                        &app,
                        app.get_ext_get_x() + w / 2.0,
                        app.get_ext_get_y() + h / 2.0,
                    );
                }
            }
            Cmd::DialogDetails => {
                if app.get_ext_dialog_open() {
                    app.invoke_ext_dialog_toggle_details();
                }
            }
            Cmd::ClickAt { x, y, stay, right } => {
                // An open menu is a window of its own: a click on it goes to it, one beside it closes it first.
                if let Some((menu, mx, my)) = self.menu_click_e2e(x as f32, y as f32) {
                    click_in(
                        menu.window(),
                        mx,
                        my,
                        slint::platform::PointerEventButton::Left,
                    );
                } else if right {
                    click_at_with(
                        &app,
                        x as f32,
                        y as f32,
                        slint::platform::PointerEventButton::Right,
                    );
                } else {
                    click_at(&app, x as f32, y as f32);
                }
                if !stay {
                    app.window()
                        .dispatch_event(slint::platform::WindowEvent::PointerExited);
                }
            }
            Cmd::WheelAt { x, y, dy } => {
                use slint::platform::WindowEvent;
                let position = slint::LogicalPosition::new(x as f32, y as f32);
                let w = app.window();
                w.dispatch_event(WindowEvent::PointerMoved { position });
                w.dispatch_event(WindowEvent::PointerScrolled {
                    position,
                    delta_x: 0.0,
                    delta_y: dy as f32,
                });
                w.dispatch_event(WindowEvent::PointerExited);
            }
            Cmd::Snapshot(path) => self.snapshot = snapshot(&app, Path::new(&path)),
            Cmd::DownloadsPopupShot(path) => {
                if let Some(w) = self.dpop.window.as_ref() {
                    let _ = write_shot(w.window(), Path::new(&path));
                }
            }
            Cmd::TermKeyReset => self.term_key_reset(),
            Cmd::QuickKeyReset => self.quick_key_reset(),
            Cmd::QuickClickOutside => self.quick_click_outside_e2e(),
            Cmd::QuickAgent { agent, command } => {
                if let Some(a) = quick_agent::Agent::from_word(&agent) {
                    self.picker.e2e_cmds.insert(a, command);
                }
            }
            Cmd::QuickClick { what, n } => self.quick_click_e2e(&what, n),
            Cmd::QuickCustom(v) => {
                // The way first: its choice starts its template over.
                if let Some(how) = v["how"].as_i64().and_then(|i| i32::try_from(i).ok()) {
                    self.set_custom_how(how);
                }
                for field in ["name", "letter", "command", "models", "template"] {
                    if let Some(text) = v[field].as_str() {
                        self.set_custom_field(field, text);
                    }
                }
                self.flush_custom_agent();
                self.sync_custom_page(true);
            }
            Cmd::FrontKey => {
                if !self.post_quick_key() {
                    log::warn!("e2e: the quick message key's message could not be posted");
                }
            }
            Cmd::TermStart { index, command } => {
                if let Some(text) = command {
                    self.set_term_custom(&text);
                    if let Some(app) = self.app.upgrade() {
                        app.set_term_command(self.term.prefs.custom.as_str().into());
                    }
                }
                self.set_term_start(index);
            }
            Cmd::Backdrop { quick, index } => self.set_backdrop(quick, index),
            Cmd::Card { method, params } => {
                let done = match method.as_str() {
                    "card" => self.helper_card(&params),
                    "question" => self.helper_question(&params),
                    "notice" => {
                        self.helper_notice(&params);
                        Ok(())
                    }
                    // A browser action of Claude's, or a quiet request, through the helper's own path (the glow, the
                    // send dot).
                    m @ ("tabs" | "page_text" | "hello" | "page" | "turn") => {
                        let (tx, _answer) = std::sync::mpsc::channel();
                        self.helper_request(m, &params, tx);
                        Ok(())
                    }
                    _ => {
                        self.quick_turn_stop(&params);
                        Ok(())
                    }
                };
                if let Err(e) = done {
                    log::warn!("e2e card: {e}");
                }
            }
            Cmd::CardPress { what, n, text } => self.card_press(&what, n, &text),
            Cmd::CardSnapshot(path) => self.snapshot = self.card_snapshot(Path::new(&path)),
            Cmd::QuickSnapshot { path, seen, at } => {
                self.snapshot = self.quick_snapshot_at(
                    Path::new(&path),
                    seen.as_deref().map(Path::new),
                    at.map(|a| a as f32 / 1000.0),
                );
            }
            Cmd::QuickBlend(b) => {
                use crate::quick_glow::Blend;
                self.qwin.tone.force_blend(match b.as_deref() {
                    Some("linear") => Some(Blend::Linear),
                    Some("srgb") => Some(Blend::Srgb),
                    _ => None,
                });
                if self.qwin.shown {
                    self.present_quick();
                }
            }
            Cmd::QuickDotWait(ms) => self.qdot.dot.wait = Duration::from_millis(ms),
            Cmd::MotionReduce(on) => app.global::<Motion>().set_reduce(on),
            Cmd::FaceLook(on) => {
                app.set_face_look(on);
                self.sync();
            }
            Cmd::DetachedSnapshot(path) => {
                self.snapshot = match self.term.window.as_ref() {
                    Some(w) => window_snapshot(w.window(), Path::new(&path)),
                    None => serde_json::json!({ "error": "no detached window" }),
                };
            }
            Cmd::Chord { key, detached } => {
                // The quick bar's window has the keys while it is open: its own key closes it from there.
                let target = match (detached, self.term.window.as_ref(), self.keys_window()) {
                    (true, Some(w), _) => w.window(),
                    (_, _, Some(q)) => q,
                    _ => app.window(),
                };
                if let Some(parts) = e2e::chord_parts(&key) {
                    chord_in(target, &parts);
                }
            }
            Cmd::DetachedPointer { x, y, hover, off } => {
                if let Some(w) = self.term.window.as_ref() {
                    pointer_in(w.window(), x as f32, y as f32, hover, off);
                }
            }
            Cmd::SlideHold(ms) => self.hold_slide(ms.map(f64::from)),
            Cmd::SidebarAt(ms) => {
                self.shell.toggle_sidebar();
                self.sync();
                self.hold_slide(Some(f64::from(ms)));
            }
            // A left click through the window on the extension button at place `i` (where the bar draws it), so its
            // TouchArea and callback run as for the person's click.
            Cmd::ExtAction(i) => {
                let x = app.get_ext_row_x() + 28.0 * i as f32 + 13.0;
                let y = app.get_ext_row_y() + 13.0;
                click_at(&app, x, y);
            }
            // What the buttons' callbacks do (this runs inside the window's own handler, so it cannot invoke them).
            Cmd::NavButton(back) => self.nav_button(if back { Nav::Back } else { Nav::Forward }),
            Cmd::ExtHover(i) => {
                let x = app.get_ext_row_x() + 28.0 * i as f32 + 13.0;
                let y = app.get_ext_row_y() + 13.0;
                hover_at(&app, x, y);
            }
            Cmd::HoverAt { x, y } => hover_at(&app, x as f32, y as f32),
            Cmd::StillHold(ms) => self.shell.hold_stills(ms),
            // A key in the popup view, through the same handler as the engine's key hook (the view is a child
            // window the e2e never types into).
            Cmd::PopupKey(key) => {
                let k = fb_web::KeyPress {
                    vk: key.vk,
                    scan: 0,
                    extended: false,
                    ctrl: key.ctrl,
                    shift: key.shift,
                    alt: key.alt,
                    down: true,
                    repeat: false,
                    overlay: true,
                };
                if Shell::takes_key(&key) || Shell::popup_takes(&k) {
                    let tab = self
                        .shell
                        .ext_popup()
                        .map(|(t, _, _)| t.clone())
                        .unwrap_or_default();
                    let acts = self.shell.on_event(fb_web::addressed(
                        &fb_web::Slot::overlay(&tab),
                        WebEvent::Key { tab, key: k },
                    ));
                    // As in `on_event`: an engine answer the event brought reaches the helper's waiting request.
                    self.helper_drain();
                    self.apply(acts);
                }
            }
            // A typed key as Windows delivers it, to the window that has the keys: only where the window takes the
            // keys for real (`--e2e-focus` on the hidden desktop). Its key up comes 150 ms later.
            Cmd::OsKey(key) => {
                if self.real_focus {
                    let p = fb_win::page_key::press(key.vk, key.ctrl, key.shift, key.alt);
                    self.os_keys.push(serde_json::json!({
                        "key": keymap::key_name(&key).unwrap_or_default(),
                        "hwnd": p.hwnd,
                        "class": p.class.clone(),
                    }));
                    slint::Timer::single_shot(Duration::from_millis(150), move || {
                        fb_win::page_key::release(&p);
                    });
                }
            }
            Cmd::ClickPage if self.shell.omni() == shell::Omni::Open => {
                // The centered bar is a window of its own over the page, with a dim window that takes the click.
                self.omni_close_outside();
            }
            Cmd::ClickPage if self.shell.quick() == shell::Omni::Open => {
                // The quick bar is a window of its own over the page: a click on the page reaches the page's view (a
                // child window the e2e never clicks into), so the handler a real click outside runs is called.
                self.quick_close_outside();
            }
            Cmd::ClickPage => {
                let r = page_rect(&app);
                let scale = app.window().scale_factor();
                let x = (r.x as f32 + r.w as f32 / 2.0) / scale;
                let y = (r.y as f32 + r.h as f32 / 2.0) / scale;
                click_at(&app, x, y);
            }
        }
        // The runner reads `settings.json` as soon as the command is answered.
        settings_writer::flush_within(settings_writer::CLOSE_WITHIN);
        self.cmd_done = id;
        self.sync();
    }

    /// The list's id of the row at place `i` (-1, no row, when there is none).
    fn download_id(&self, i: usize) -> i64 {
        self.shell
            .downloads()
            .items()
            .get(i)
            .map_or(-1, |item| item.id)
    }

    /// The window is ending: the views and the browser go, then the event loop.
    fn shut_down(&mut self) {
        // The session and the window are written now, before the views go: what they say while they end
        // must not change the saved tabs.
        if !self.ending {
            let t0 = Instant::now();
            self.persist();
            self.observe_window();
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
            self.window_store.flush();
            self.marker.clear();
            let saved = t0.elapsed();
            // The records written so far reach the file; its thread ends and the file is closed. A quit never
            // waits on the file for long: past the limit the thread is left to finish as the process ends.
            let t1 = Instant::now();
            let closed = self.db.close_within(DB_CLOSE_WITHIN);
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
        self.close_terminal();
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

/// One key pressed and let go, through the window (e2e).
fn key_event(app: &AppWindow, text: slint::SharedString) {
    key_event_in(app.window(), text);
}

/// A key press and release through `w` (e2e).
fn key_event_in(w: &slint::Window, text: slint::SharedString) {
    use slint::platform::WindowEvent;
    w.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    w.dispatch_event(WindowEvent::KeyReleased { text });
}

/// A key with its modifiers through `w` (e2e, PR 28): Ctrl, Shift and Alt go down as keys of their own (Slint keeps
/// the modifiers from them), then the key, then all come up in turn.
fn chord_in(w: &slint::Window, (ctrl, shift, alt, name): &(bool, bool, bool, String)) {
    use slint::platform::{Key, WindowEvent};
    let mods: Vec<slint::SharedString> = [
        (*ctrl, Key::Control),
        (*shift, Key::Shift),
        (*alt, Key::Alt),
    ]
    .into_iter()
    .filter(|(on, _)| *on)
    .map(|(_, k)| slint::SharedString::from(k))
    .collect();
    let text: slint::SharedString = match name.as_str() {
        "esc" => Key::Escape.into(),
        "space" => " ".into(),
        "enter" => Key::Return.into(),
        n if n.len() > 1 && n.starts_with('f') => {
            let keys = [
                Key::F1,
                Key::F2,
                Key::F3,
                Key::F4,
                Key::F5,
                Key::F6,
                Key::F7,
                Key::F8,
                Key::F9,
                Key::F10,
                Key::F11,
                Key::F12,
            ];
            let i = n[1..].parse::<usize>().unwrap_or(1).clamp(1, 12) - 1;
            keys[i].into()
        }
        // A letter with Shift comes as its capital, as the keyboard sends it.
        n if *shift => n.to_uppercase().into(),
        n => n.into(),
    };
    for m in &mods {
        w.dispatch_event(WindowEvent::KeyPressed { text: m.clone() });
    }
    w.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    w.dispatch_event(WindowEvent::KeyReleased { text });
    for m in mods.iter().rev() {
        w.dispatch_event(WindowEvent::KeyReleased { text: m.clone() });
    }
}

/// A left click, or the pointer resting, at a logical point of `w`, or the pointer out of it (e2e, PR 28).
fn pointer_in(w: &slint::Window, x: f32, y: f32, hover: bool, off: bool) {
    use slint::platform::{PointerEventButton, WindowEvent};
    if off {
        w.dispatch_event(WindowEvent::PointerExited);
        w.request_redraw();
        return;
    }
    let position = slint::LogicalPosition::new(x, y);
    w.dispatch_event(WindowEvent::PointerMoved { position });
    if !hover {
        w.dispatch_event(WindowEvent::PointerPressed {
            position,
            button: PointerEventButton::Left,
        });
        w.dispatch_event(WindowEvent::PointerReleased {
            position,
            button: PointerEventButton::Left,
        });
    }
    w.request_redraw();
}

/// Any window as Slint draws it, written as a PNG to `path` (e2e, PR 28): the file and its size.
fn window_snapshot(w: &slint::Window, path: &Path) -> serde_json::Value {
    let shot = match write_shot(w, path) {
        Ok(shot) => shot,
        Err(e) => return e,
    };
    serde_json::json!({
        "path": path.to_string_lossy(),
        "w": shot.width,
        "h": shot.height,
        "colours": png_image::colours(&shot, 4096),
    })
}

/// The pointer onto the window's point (x, y), logical pixels, resting there (e2e): it leaves the window first and
/// comes onto the point a moment later, so what is there sees it come (a click may have left it there). A hover's
/// `changed over` (a tooltip) runs at a frame: one is asked for each time, as a person's pointer does by drawing the
/// hover.
fn hover_at(app: &AppWindow, x: f32, y: f32) {
    let position = slint::LogicalPosition::new(x, y);
    app.window()
        .dispatch_event(slint::platform::WindowEvent::PointerExited);
    app.window().request_redraw();
    let weak = app.as_weak();
    slint::Timer::single_shot(Duration::from_millis(150), move || {
        if let Some(app) = weak.upgrade() {
            app.window()
                .dispatch_event(slint::platform::WindowEvent::PointerMoved { position });
            app.window().request_redraw();
        }
    });
}

/// A window as Slint draws it, written as a PNG to `path` (e2e): the picture, or the error's answer.
fn write_shot(w: &slint::Window, path: &Path) -> Result<png_image::Rgba, serde_json::Value> {
    let shot = match w.take_snapshot() {
        Ok(buf) => png_image::Rgba {
            width: buf.width(),
            height: buf.height(),
            pixels: buf.as_bytes().to_vec(),
        },
        Err(e) => return Err(serde_json::json!({ "error": format!("no snapshot: {e}") })),
    };
    let Some(bytes) = png_image::encode_png(&shot) else {
        return Err(serde_json::json!({ "error": "the snapshot did not encode" }));
    };
    if let Err(e) = std::fs::write(path, bytes) {
        return Err(serde_json::json!({ "error": format!("{}: {e}", path.display()) }));
    }
    Ok(shot)
}

/// A left click at a logical point of the window, through the window (e2e).
fn click_at(app: &AppWindow, x: f32, y: f32) {
    click_at_with(app, x, y, slint::platform::PointerEventButton::Left);
}

/// A click of `button` through the window at (x, y), logical (PR 30: a right click for the toolbar's menu).
fn click_at_with(app: &AppWindow, x: f32, y: f32, button: slint::platform::PointerEventButton) {
    click_in(app.window(), x, y, button);
}

/// The same in any of the app's windows.
fn click_in(w: &slint::Window, x: f32, y: f32, button: slint::platform::PointerEventButton) {
    use slint::platform::WindowEvent;
    let position = slint::LogicalPosition::new(x, y);
    w.dispatch_event(WindowEvent::PointerMoved { position });
    w.dispatch_event(WindowEvent::PointerPressed { position, button });
    w.dispatch_event(WindowEvent::PointerReleased { position, button });
}

/// The window as Slint draws it, written as a PNG to `path` (an e2e command, PR 12). The answer: the file, the
/// size, how many colours the shot and its page area have (up to 4096), the page area's ink and hash, and the open
/// page's opacity when it was taken; or the error.
fn snapshot(app: &AppWindow, path: &Path) -> serde_json::Value {
    let shot = match write_shot(app.window(), path) {
        Ok(shot) => shot,
        Err(e) => return e,
    };
    // The page area alone (where the pages draw), in device pixels; its hash tells two shots of it apart.
    let r = page_rect(app);
    let page = png_image::crop(&shot, r.x, r.y, r.w, r.h);
    // The shield page's Slint badge (PR 21), in device pixels, while that page is open: the upper half of its box,
    // where `AboutSlint` draws its logo (12 px padding, then the image at least 48 px tall; the version text is
    // below). Its ink and colours say the logo is drawn (its SVG decoded by this build's renderer).
    let logo = app
        .get_shield_open()
        .then(|| {
            let f = app.get_layout_facts();
            let s = app.window().scale_factor();
            let px = |v: f32| (v * s).round() as i32;
            png_image::crop(
                &shot,
                px(f.badge_x),
                px(f.badge_y),
                px(f.badge_w),
                px(f.badge_h / 2.0),
            )
        })
        .flatten();
    // The faces' look check (`face-look`): how many pixels of each face's colour and of the Read all button's purples
    // the window drew (device pixels; the faces are SVGs, so this says the renderer drew them).
    let faces = app.get_face_look().then(|| {
        let count = |rgb, tol| png_image::count_near(&shot, rgb, tol);
        serde_json::json!({
            "green": count([0x6f, 0xd3, 0x91], 6),
            "blue": count([0x7f, 0xa6, 0xec], 6),
            "yellow": count([0xff, 0xdf, 0x4f], 6),
            // The sparkles fade in and out: lit most of their beat, over their green glow.
            "sparkle": count([0xf2, 0xff, 0xf6], 24),
            "edge": count([0x6f, 0x5a, 0xe0], 6),
            "fill": count([0x8f, 0x73, 0xff], 6),
        })
    });
    serde_json::json!({
        "faces": faces,
        "logo_ink": logo.as_ref().map_or(0, png_image::ink),
        "logo_colours": logo.as_ref().map_or(0, |b| png_image::colours(b, 4096)),
        "path": path.to_string_lossy(),
        "w": shot.width,
        "h": shot.height,
        "colours": png_image::colours(&shot, 4096),
        "page_colours": page.as_ref().map_or(0, |p| png_image::colours(p, 4096)),
        "page_ink": page.as_ref().map_or(0, png_image::ink),
        "page_hash": page.as_ref().map_or(0, |p| site_icons::bytes_hash(&p.pixels)),
        "page_opacity": app.get_page_opacity(),
    })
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
/// How long a count may wait for its sync.
const SYNC_SOON: Duration = Duration::from_millis(50);

/// One sync in [`SYNC_SOON`] for all who ask until then; none if another sync comes first.
fn sync_soon() {
    if SYNC_OWED.ask() {
        slint::Timer::single_shot(SYNC_SOON, || {
            with_ctl(|c| {
                if SYNC_OWED.take() {
                    c.sync();
                }
            });
        });
    }
}

/// The slide's fallback step when no frame comes (Flare's `SLIDE_STEP_MS`).
const SLIDE_STEP_MS: u64 = 16;

/// A frame begins (or the fallback timer ticks): the sidebar's slide takes its place. True while it owes more
/// frames. A busy controller skips this one; the next frame or tick steps it.
fn step_slide(tick: bool) -> bool {
    CTL.with(|c| {
        c.borrow()
            .as_ref()
            .and_then(|c| c.try_borrow_mut().ok().map(|mut c| c.on_frame(tick)))
            .unwrap_or(false)
    })
}

/// A frame begins (or the timer ticks): the tab rows' motion takes its place. True while it owes more frames.
fn step_tabs() -> bool {
    CTL.with(|c| {
        c.borrow()
            .as_ref()
            .and_then(|c| c.try_borrow_mut().ok().map(|mut c| c.on_tab_frame()))
            .unwrap_or(false)
    })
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
fn repaint_page_area(app: &AppWindow) {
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
fn reveal_after_draw(app: &AppWindow) {
    ask_frame(app);
    slint::Timer::single_shot(Duration::from_millis(REVEAL_AFTER_MS), || {
        with_ctl(|c| {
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

/// How long after the start the terminal's first tab starts in the background, when new tabs start a tool (PR 30).
const PRESTART_AFTER: Duration = Duration::from_millis(1500);

/// What lives as long as the event loop: the timers and the hand-off pipe.
struct Live {
    _timers: Vec<slint::Timer>,
    server: Option<single_instance::PipeServer>,
    _session_end: Option<SessionEndWatch>,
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
    let placed = place_window(&app, profile, e2e);
    wire_winit_events(&app, placed.clone().filter(|w| !w.maximised), e2e);
    app.show()
        .map_err(|e| format!("the window could not show: {e}"))?;
    // Maximised once it exists (never under --e2e: that would show and activate the parked window).
    if !e2e && placed.is_some_and(|w| w.maximised) {
        app.window().set_maximized(true);
    }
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

    let result = slint::run_event_loop().map_err(|e| format!("the event loop: {e}"));
    quit::loop_ended();
    if let Some(live) = LIVE.with(|l| l.borrow_mut().take())
        && let Some(s) = live.server
    {
        s.stop();
    }
    let t0 = Instant::now();
    CTL.with(|c| c.borrow_mut().take());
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
const ENGINE_EXIT_LIMIT: Duration = Duration::from_secs(5);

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
fn pump_messages() {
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

/// The saved window state, applied before the window shows: its size, and outside the e2e its place when
/// that is still on a monitor (`parse_window_state` drops a place no monitor shows). No file: the window's
/// own default size.
fn place_window(app: &AppWindow, profile: &Path, e2e: bool) -> Option<WindowState> {
    let file = profile.join(names::WINDOW_FILE);
    if !file.is_file() {
        if !e2e {
            centre_first_window(app);
        }
        return None;
    }
    let (st, _) = WindowStateStore::read_at(&file, monitors::work_areas_at);
    let w = app.window();
    w.set_size(slint::LogicalSize::new(st.width as f32, st.height as f32));
    if !e2e && let (Some(x), Some(y)) = (st.x, st.y) {
        w.set_position(slint::PhysicalPosition::new(x, y));
    }
    Some(st)
}

/// A first start has no `window.json`: the OS would cascade the default size from the screen's top left, which on a
/// short screen runs under the taskbar (the setup's Continue button was cut off). Fit the default size inside the
/// first monitor's work area and centre it.
fn centre_first_window(app: &AppWindow) {
    let Some(a) = monitors::work_areas().into_iter().next() else {
        return;
    };
    let w = app.window();
    // The window has no monitor yet (its scale reads 1.0), so ask Windows for the primary monitor's scale.
    // SAFETY: a plain query.
    let dpi = unsafe { windows_sys::Win32::UI::HiDpi::GetDpiForSystem() };
    let scale = if dpi >= 48 { dpi as f32 / 96.0 } else { 1.0 };
    let (dw, dh) = fb_win::window_state::DEFAULT_WINDOW;
    let lw = (dw as f32).min(a.width as f32 / scale * 0.92);
    let lh = (dh as f32).min(a.height as f32 / scale * 0.92);
    w.set_size(slint::LogicalSize::new(lw, lh));
    let pw = (lw * scale) as i32;
    let ph = (lh * scale) as i32;
    w.set_position(slint::PhysicalPosition::new(
        a.x + (a.width - pw) / 2,
        a.y + (a.height - ph) / 2,
    ));
}

/// How long after the window is made a scale change may still re-apply the saved bounds.
const REAPPLY_WINDOW: Duration = Duration::from_secs(3);

/// The saved bounds, re-applied ONCE on a scale change at startup (copied from Flare's `window.rs`): the
/// saved scale may differ from the monitor the window opens on. Later, a scale change means the person moved
/// the window to another monitor, and snapping it back to the saved spot would be wrong: so the chance ends
/// at the first key or click, or after [`REAPPLY_WINDOW`].
struct Reapply<T> {
    value: Option<T>,
    since: Instant,
}

impl<T> Reapply<T> {
    fn new(value: Option<T>, since: Instant) -> Self {
        Self { value, since }
    }

    fn user_acted(&mut self) {
        self.value = None;
    }

    fn take(&mut self, now: Instant) -> Option<T> {
        let v = self.value.take()?;
        (now.saturating_duration_since(self.since) <= REAPPLY_WINDOW).then_some(v)
    }
}

/// The window's one winit event hook. It sets the saved logical size (and outside the e2e the saved place) once
/// more when the window's scale changes at startup. `placed`: the saved state applied before the show, none when maximised or missing.
///
/// The same hook steps the sidebar's slide (PR 11) at each frame, as Flare's software path does: while it runs,
/// the next frame is asked for straight from the OS window, and each present paces it.
fn wire_winit_events(app: &AppWindow, placed: Option<WindowState>, e2e: bool) {
    use slint::winit_030::EventResult;
    use slint::winit_030::winit::event::WindowEvent;
    let mut reapply = Reapply::new(placed, Instant::now());
    app.window().on_winit_window_event(move |w, ev| {
        match ev {
            WindowEvent::RedrawRequested => {
                still_cover::frame_began();
                let slid = step_slide(false);
                if step_tabs() || slid {
                    w.with_winit_window(|ww| ww.request_redraw());
                }
            }
            WindowEvent::KeyboardInput { .. } | WindowEvent::MouseInput { .. } => {
                reapply.user_acted();
                if let WindowEvent::MouseInput {
                    state: slint::winit_030::winit::event::ElementState::Pressed,
                    ..
                } = ev
                {
                    // A press on the window's own parts (sidebar, rows) closes the downloads list and an open menu;
                    // then it does what it does there (a right click on another item opens that item's menu).
                    with_ctl(Ctl::dl_popup_press_outside);
                    with_ctl(Ctl::close_menus);
                }
            }
            WindowEvent::Moved(_) | WindowEvent::Resized(_) => {
                // An owned pop-up does not move with its owner: the still's cover (PR 15) and the tooltip's window
                // (PR 23) would stay behind.
                with_ctl(|c| {
                    if c.cover.is_some() {
                        c.end_cover("moved");
                        c.write_state();
                    }
                    c.end_tab_slide("moved");
                    // A menu does not move with its owner.
                    c.close_menus();
                    if c.tip_window.is_some() {
                        c.hide_tip();
                    }
                    // The corner card and the quick bar follow the page area.
                    c.place_card();
                    c.place_quick_window();
                });
            }
            WindowEvent::Focused(false) | WindowEvent::Occluded(true) => {
                // The window went behind another or out of sight: its tooltip's window must not stay on top.
                with_ctl(|c| {
                    if c.tip_window.is_some() {
                        c.hide_tip();
                    }
                });
            }
            WindowEvent::ThemeChanged(theme) => {
                // Windows' app mode changed: a window set to System follows it.
                let dark = *theme == slint::winit_030::winit::window::Theme::Dark;
                with_ctl(move |c| c.system_theme_changed(dark));
            }
            WindowEvent::ScaleFactorChanged { .. } => {
                with_ctl(|c| {
                    if c.tip_window.is_some() {
                        c.hide_tip();
                    }
                    // The quick bar's window (hidden or open) goes with the page area to its monitor.
                    c.place_quick_window();
                });
                // The icon sizes follow the monitor's DPI.
                if let Some(hwnd) = term_glue::hwnd_of_window(w) {
                    fb_win::window_icon::set(hwnd);
                }
                if let Some(st) = reapply.take(Instant::now())
                    && !w.is_maximized()
                {
                    w.set_size(slint::LogicalSize::new(st.width as f32, st.height as f32));
                    if !e2e && let (Some(x), Some(y)) = (st.x, st.y) {
                        w.set_position(slint::PhysicalPosition::new(x, y));
                    }
                }
            }
            _ => {}
        }
        EventResult::Propagate
    });
}

/// The window's own buttons and its close.
fn wire_window(app: &AppWindow) {
    app.on_page_moved({
        let weak = app.as_weak();
        move || {
            if let Some(app) = weak.upgrade() {
                let r = page_rect(&app);
                with_ctl(move |c| {
                    c.shell.place(r);
                    // The still's cover (PR 15) covers the old page area.
                    c.end_cover("moved");
                    c.write_state();
                });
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
    wire_tabs(app);
    wire_records(app);
    wire_find_downloads(app);
    wire_shield(app);
    wire_extensions(app);
    toolbar_glue::wire_toolbar(app);
    foot_dock_glue::wire_dock(app);
    wire_settings(app);
    term_glue::wire_term(app);
    app.on_close_clicked(|| {
        with_ctl(Ctl::shut_down);
        if CTL.with(|c| c.borrow().is_none()) {
            quit::ask();
        }
    });
    app.window().on_close_requested(|| {
        with_ctl(Ctl::shut_down);
        if CTL.with(|c| c.borrow().is_none()) {
            quit::ask();
        }
        slint::CloseRequestResponse::HideWindow
    });
}

/// The sidebar, the address row, the menu, the tooltips and the keys.
fn wire_tabs(app: &AppWindow) {
    app.on_tab_pressed(|i, y| {
        with_ctl(move |c| {
            c.hide_tip();
            let top = c.app.upgrade().map_or(0.0, |a| a.get_list_top());
            let acts = c
                .shell
                .drag_press(row_index(i), f64::from(y), f64::from(top));
            c.apply(acts);
        })
    });
    app.on_tab_moved(|y| {
        with_ctl(move |c| {
            let now = c.slide_now();
            c.tab_motion.note_pointer(now, f64::from(y));
            c.shell.drag_move(f64::from(y));
            c.sync();
        })
    });
    app.on_tab_released(|| {
        with_ctl(|c| {
            c.shell.drag_release();
            c.sync();
        })
    });
    app.on_tab_cancelled(|| {
        with_ctl(|c| {
            c.shell.drag_cancel();
            c.sync();
        })
    });
    app.on_tab_close(|i| {
        with_ctl(move |c| {
            c.hide_tip();
            let acts = c.shell.close_index(row_index(i));
            c.apply(acts);
        })
    });
    app.on_tab_menu(|i, x, y| with_ctl(move |c| c.open_menu(row_index(i), x, y)));
    app.on_new_tab(|| {
        with_ctl(|c| {
            c.hide_tip();
            let acts = c.shell.new_blank_tab();
            c.apply(acts);
        })
    });
    app.on_toggle_sidebar(|| {
        with_ctl(|c| {
            c.hide_tip();
            c.shell.toggle_sidebar();
            c.sync();
        })
    });
    let go = |nav: Nav| move || with_ctl(move |c| c.nav_button(nav));
    app.on_back(go(Nav::Back));
    app.on_forward(go(Nav::Forward));
    app.on_reload(go(Nav::Reload));
    app.on_stop(go(Nav::Stop));
    app.on_submit(|text| {
        let text = text.to_string();
        with_ctl(move |c| c.submit(&text))
    });
    app.on_address_escape(|| {
        with_ctl(|c| {
            c.shell.address_reset();
            c.apply(vec![UiAct::FocusPage]);
        })
    });
    app.on_menu_picked(|i| {
        with_ctl(move |c| {
            if let Some(item) = MenuItem::of_index(i) {
                let acts = c.shell.menu_pick(item);
                c.apply(acts);
            }
        })
    });
    app.on_menu_dismissed(|| {
        with_ctl(|c| {
            c.shell.close_menu();
            c.sync();
        })
    });
    app.on_tip(|text, x, y, w, h| {
        let text = text.to_string();
        with_ctl(move |c| c.tip(text, (x, y, w, h)))
    });
    // The window's own keys: a chord is taken at once (the answer cannot wait) and acted on in turn.
    app.on_key({
        let weak = app.as_weak();
        move |text, ctrl, shift, alt, repeat| {
            // The settings page waits for the terminal's new key (PR 28) or the quick message key's: every key is its,
            // none acts.
            if weak.upgrade().is_some_and(|a| a.get_key_recording()) {
                let text = text.to_string();
                with_ctl(move |c| c.term_key_recorded(&text, ctrl, shift, alt));
                return true;
            }
            if weak.upgrade().is_some_and(|a| a.get_quick_key_recording()) {
                let text = text.to_string();
                with_ctl(move |c| c.quick_key_recorded(&text, ctrl, shift, alt));
                return true;
            }
            let Some(vk) = slint_vk(&text, ctrl) else {
                return false;
            };
            // Escape while a toolbar popup is open (the keys stayed in the window after the button's click).
            if vk == keymap::vk::ESCAPE
                && !(ctrl || shift || alt)
                && weak.upgrade().is_some_and(|a| a.get_ext_popup_open())
            {
                with_ctl(|c| {
                    let acts = c.shell.escape_popup();
                    c.apply(acts);
                });
                return true;
            }
            // Escape while the tab menu or a tool menu is open: it closes, as a press outside it does.
            if vk == keymap::vk::ESCAPE
                && !(ctrl || shift || alt)
                && let Some(a) = weak.upgrade()
            {
                use slint::Model;
                if a.get_menu_open() {
                    a.invoke_menu_dismissed();
                    return true;
                }
                if a.get_tool_menu_items().row_count() > 0 {
                    a.invoke_tool_menu_dismissed();
                    return true;
                }
                if a.get_bookmark_menu_items().row_count() > 0 {
                    a.invoke_bookmark_menu_dismissed();
                    return true;
                }
            }
            let key = Key::new(vk, ctrl, shift, alt);
            if !Shell::takes_key(&key) {
                return false;
            }
            // While the terminal holds the keys only Ctrl+` and Ctrl+, are the app's: Ctrl+L, Ctrl+R, Ctrl+W and the rest
            // are the shell's (the panel's own key handler gets them).
            if weak.upgrade().is_some_and(|a| a.get_term_focused())
                && !matches!(
                    keymap::chord_of(&key),
                    Some(keymap::Chord::Terminal | keymap::Chord::Settings)
                )
            {
                return false;
            }
            with_ctl(move |c| c.slint_key(vk, (ctrl, shift, alt), repeat));
            true
        }
    });
}

/// A key the quick bar's field did not take, from its own window: true when it is one of the app's chords, which then
/// acts as from the main window's widgets (its own key closes the bar; Ctrl+L, Ctrl+T and the rest close it and act).
fn window_chord(text: &str, ctrl: bool, shift: bool, alt: bool, repeat: bool) -> bool {
    let Some(vk) = slint_vk(text, ctrl) else {
        return false;
    };
    let key = Key::new(vk, ctrl, shift, alt);
    if !Shell::takes_key(&key) {
        return false;
    }
    with_ctl(move |c| c.slint_key(vk, (ctrl, shift, alt), repeat));
    true
}

/// The star, the suggestions, the history page and the bookmarks.
fn wire_records(app: &AppWindow) {
    app.on_typed(|text| {
        let text = text.to_string();
        with_ctl(move |c| {
            c.shell.address_typed(&text);
            c.sync();
        })
    });
    app.on_suggest_move(|d| {
        with_ctl(move |c| {
            c.shell.suggest_move(d);
            c.sync();
        })
    });
    app.on_suggest_picked(|i| {
        with_ctl(move |c| {
            let acts = c.shell.pick_suggestion(row_index(i));
            c.apply(acts);
        })
    });
    // The field lets the keys go (its own blur then closes the list) and the page takes them.
    app.on_suggest_dismissed(|| {
        with_ctl(|c| {
            c.shell.end_suggest();
            c.apply(vec![UiAct::FocusPage]);
        })
    });
    // The centered bar (PR 13).
    app.on_omni_submit(|text| {
        let text = text.to_string();
        with_ctl(move |c| c.omni_submit(&text))
    });
    let close = || {
        with_ctl(|c| {
            let acts = c.shell.close_omni(c.omni_fade());
            c.omni_closed(acts);
        })
    };
    app.on_omni_escape(close);
    app.on_omni_dismissed(close);
    app.on_omni_blurred(|| with_ctl(Ctl::omni_blurred));
    app.on_omni_picked(|i| {
        with_ctl(move |c| {
            let i = row_index(i);
            let acts = c.shell.pick_omni(i, c.omni_fade());
            c.omni_closed(acts);
        })
    });
    // The pill was clicked (it took the keys inside the window): the window takes them from the page's child window,
    // as Ctrl+L does, so typing and Escape reach the pill.
    app.on_address_gained(|| {
        with_ctl(|c| {
            if c.real_focus {
                // SAFETY: SetFocus on our own live window, from its own thread.
                unsafe {
                    windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus(c.hwnd as *mut _);
                }
            }
        })
    });
    app.on_address_blurred(|| {
        with_ctl(|c| {
            c.shell.end_suggest();
            c.sync();
        })
    });
    app.on_star_clicked(|| {
        with_ctl(|c| {
            c.hide_tip();
            c.shell.toggle_star();
            c.sync();
        })
    });
    app.on_history_search(|text| {
        let text = text.to_string();
        with_ctl(move |c| {
            c.shell.history_search(&text);
            c.sync();
        })
    });
    app.on_history_delete(|i| {
        with_ctl(move |c| {
            c.hide_tip();
            c.shell.history_delete(row_index(i));
            c.sync();
        })
    });
    app.on_history_open_row(|i| {
        with_ctl(move |c| {
            let acts = c.shell.history_open_row(row_index(i));
            c.apply(acts);
        })
    });
    app.on_history_clear(|| {
        with_ctl(|c| {
            c.shell.history_clear();
            c.sync();
        })
    });
    app.on_history_last_hour(|| {
        with_ctl(|c| {
            c.shell.history_delete_last(60);
            c.sync();
        })
    });
    app.on_history_last_day(|| {
        with_ctl(|c| {
            c.shell.history_delete_last(24 * 60);
            c.sync();
        })
    });
    app.on_history_close(|| {
        with_ctl(|c| {
            c.hide_tip();
            let acts = c.shell.close_history();
            c.apply(acts);
        })
    });
    app.on_bookmark_clicked(|i| {
        with_ctl(move |c| {
            c.hide_tip();
            let acts = c.shell.bookmark_click(row_index(i));
            c.apply(acts);
        })
    });
    app.on_bookmark_menu(|i, x, y| {
        with_ctl(move |c| {
            c.hide_tip();
            c.bookmark_menu_at = (x, y);
            c.shell.open_bookmark_menu(row_index(i));
            c.sync();
        })
    });
    app.on_bookmark_folder(|| {
        with_ctl(|c| {
            c.hide_tip();
            c.shell.add_bookmark_folder();
            c.sync();
        })
    });
    app.on_bookmark_menu_picked(|i| {
        with_ctl(move |c| {
            let acts = c.shell.bookmark_menu_pick(row_index(i));
            c.apply(acts);
        })
    });
    app.on_bookmark_menu_dismissed(|| {
        with_ctl(|c| {
            c.shell.close_bookmark_menu();
            c.sync();
        })
    });
}

/// The find bar's and the downloads list's callbacks. A list button names its row by the row's id (a new download
/// moves every row down, so a place could name another row by the time the click is handled).
fn wire_find_downloads(app: &AppWindow) {
    app.on_find_edited(|text| {
        let text = text.to_string();
        with_ctl(move |c| {
            c.shell.find_typed(&text);
            c.sync();
        });
    });
    app.on_find_next(|| {
        with_ctl(|c| {
            c.shell.find_step(true);
            c.sync();
        })
    });
    app.on_find_previous(|| {
        with_ctl(|c| {
            c.shell.find_step(false);
            c.sync();
        })
    });
    app.on_find_close(|| {
        with_ctl(|c| {
            c.hide_tip();
            let acts = c.shell.close_find();
            c.apply(acts);
        })
    });
    // The button opens the popup (Ctrl+J and the popup's foot row open the full list as a tab).
    app.on_downloads_clicked(|| {
        with_ctl(|c| {
            c.hide_tip();
            c.dl_popup_click();
            c.sync();
        })
    });
    app.on_downloads_close(|| {
        with_ctl(|c| {
            let acts = c.shell.close_downloads();
            c.apply(acts);
        })
    });
    let control = |control: DownloadControl| {
        move |id: slint::SharedString| {
            with_ctl(move |c| {
                if let Some(id) = row_id(&id) {
                    c.shell.download_control(id, control);
                }
                c.sync();
            })
        }
    };
    app.on_download_pause(control(DownloadControl::Pause));
    app.on_download_resume(control(DownloadControl::Resume));
    app.on_download_cancel(control(DownloadControl::Cancel));
    app.on_download_open(|id| {
        with_ctl(move |c| {
            let acts = row_id(&id).map_or(Vec::new(), |id| c.shell.download_open(id));
            c.apply(acts);
        })
    });
    app.on_download_show(|id| {
        with_ctl(move |c| {
            let acts = row_id(&id).map_or(Vec::new(), |id| c.shell.download_show(id));
            c.apply(acts);
        })
    });
    app.on_download_remove(|id| {
        with_ctl(move |c| {
            if let Some(id) = row_id(&id) {
                c.shell.download_remove(id);
            }
            c.sync();
        })
    });
}

/// The shield button's and page's callbacks.
fn wire_shield(app: &AppWindow) {
    app.on_shield_clicked(|| {
        with_ctl(|c| {
            c.hide_tip();
            let acts = c.shell.toggle_shield();
            c.apply(acts);
        })
    });
    app.on_shield_close(|| {
        with_ctl(|c| {
            let acts = c.shell.close_shield();
            c.apply(acts);
        })
    });
    app.on_shield_site_toggled(|| {
        with_ctl(|c| {
            let acts = c.shell.shield_switch(false);
            c.apply(acts);
        })
    });
    app.on_shield_all_toggled(|| {
        with_ctl(|c| {
            let acts = c.shell.shield_switch(true);
            c.apply(acts);
        })
    });
    app.on_shield_refresh(|| {
        with_ctl(|c| {
            c.shell.shield_refresh();
            c.sync();
        })
    });
    app.on_shield_open_slint(|| {
        with_ctl(|c| {
            let acts = c.shell.open_slint_site();
            c.apply(acts);
        })
    });
}

/// The settings page's callbacks (PR 24).
fn wire_settings(app: &AppWindow) {
    app.on_settings_close(|| {
        with_ctl(|c| {
            let acts = c.shell.close_settings();
            c.apply(acts);
        })
    });
    app.on_helper_actions_toggled(|| with_ctl(|c| c.toggle_helper_actions()));
    app.on_helper_glow_toggled(|| with_ctl(|c| c.toggle_helper_glow()));
    app.on_sun_theme_toggled(|| with_ctl(|c| c.toggle_sun_theme()));
    app.on_hide_forward_toggled(|| with_ctl(|c| c.toggle_hide_forward()));
    app.on_tab_slide_toggled(|| with_ctl(|c| c.toggle_tab_effect()));
    app.on_tab_colours_toggled(|| with_ctl(|c| c.toggle_tab_colours()));
    app.on_tab_colours_strength_picked(|i| with_ctl(move |c| c.pick_tab_colour_strength(i)));
    app.on_sun_place_picked(|i| with_ctl(move |c| c.set_sun_place(i)));
    // The title bar's cog (PR 28): the settings tab opens on the section it had, or comes to the front (2026-12-12).
    app.on_foot_history(|| {
        with_ctl(|c| {
            c.hide_tip();
            let acts = c.shell.toggle_history();
            c.apply(acts);
        })
    });
    app.on_foot_downloads(|| {
        with_ctl(|c| {
            c.hide_tip();
            let acts = c.shell.toggle_downloads();
            c.apply(acts);
        })
    });
    // The permission drawer's answers and the chip's Stop (16A); the focus stays where it was.
    app.on_perm_choose(|i| {
        with_ctl(move |c| {
            c.shell.permission_choose(i);
            c.sync();
        })
    });
    app.on_perm_stop_clicked(|| {
        with_ctl(|c| {
            c.shell.permission_stop();
            c.sync();
        })
    });
    app.on_settings_clicked(|| {
        with_ctl(|c| {
            c.hide_tip();
            let acts = c.shell.toggle_settings();
            c.apply(acts);
        })
    });
    // The settings page's sections (PR 28): General and Terminal are the settings page's own; Extensions and Ad
    // blocking are the pages that had their own buttons, shown in the same frame.
    app.on_settings_section(|i| with_ctl(move |c| c.settings_section(i)));
    app.on_key_record(|on| with_ctl(move |c| c.term_key_record(on)));
    app.on_key_reset(|| with_ctl(|c| c.term_key_reset()));
    app.on_quick_key_record(|on| with_ctl(move |c| c.quick_key_record(on)));
    app.on_quick_key_reset(|| with_ctl(|c| c.quick_key_reset()));
    app.on_term_focus_changed(|| with_ctl(|c| c.quick_key_term_focus()));
    app.on_start_picked(|i| with_ctl(move |c| c.set_term_start(i)));
    app.on_appearance_picked(|i| with_ctl(move |c| c.set_appearance(i)));
    app.on_setup_finish(|| with_ctl(|c| c.setup_end()));
    app.on_setup_skip(|| with_ctl(|c| c.setup_end()));
    app.on_run_setup(|| with_ctl(|c| c.run_setup()));
    {
        // The pickers under the theme (look plan H2).
        let g = app.global::<Appear>();
        g.on_accent_picked(|i| with_ctl(move |c| c.set_accent_swatch(i)));
        g.on_accent_reset(|| with_ctl(|c| c.set_accent(None)));
        g.on_accent_hex_edited(|t| {
            let t = t.to_string();
            with_ctl(move |c| c.accent_text_edited(&t));
        });
        g.on_tint_picked(|i| with_ctl(move |c| c.set_tint(i)));
        g.on_tint_strength_edited(|v| with_ctl(move |c| c.set_tint_strength(v)));
        g.on_material_picked(|i| with_ctl(move |c| c.set_material(i)));
    }
    app.global::<Appear>()
        .on_dock_style_picked(|i| with_ctl(move |c| c.set_dock_style(i)));
    app.on_window_look_picked(|i| with_ctl(move |c| c.set_window_look(i)));
    app.on_search_backdrop_picked(|i| with_ctl(move |c| c.set_backdrop(false, i)));
    app.on_quick_backdrop_picked(|i| with_ctl(move |c| c.set_backdrop(true, i)));
    app.on_newtab_background_picked(|i| with_ctl(move |c| c.set_newtab_background(i)));
    app.on_newtab_choose(|| with_ctl(|c| c.newtab_choose()));
    app.on_newtab_motion_picked(|i| with_ctl(move |c| c.set_newtab_motion(i)));
    app.on_newtab_count_picked(|i| with_ctl(move |c| c.set_newtab_count(i)));
    app.on_newtab_unhide(|| with_ctl(|c| c.newtab_unhide()));
    app.on_newtab_customize(|| with_ctl(|c| c.ntp_settings_customize()));
    app.on_newtab_reset(|| with_ctl(|c| c.ntp_settings_reset()));
    app.on_newtab_forget_prices(|| with_ctl(|c| c.ntp_settings_forget_prices()));
    app.on_newtab_hide_shop(|| with_ctl(|c| c.ntp_settings_hide_shop()));
    app.on_newtab_hide_tile(|u, k| {
        let url = u.to_string();
        with_ctl(move |c| c.newtab_hide_tile(&url, k));
    });
    app.on_newtab_reorder_tile(|a, b| with_ctl(move |c| c.newtab_reorder_tile(a, b)));
    app.on_newtab_add_tile(|a| {
        let text = a.to_string();
        with_ctl(move |c| c.newtab_add_tile(&text));
    });
    app.on_newtab_open_tile(|u| {
        let url = u.to_string();
        with_ctl(move |c| c.newtab_open_tile(&url));
    });
    app.on_command_edited(|t| {
        let t = t.to_string();
        with_ctl(move |c| c.set_term_custom(&t))
    });
    app.on_command_done(|t| {
        let t = t.to_string();
        with_ctl(move |c| c.term_custom_done(&t))
    });
    // The quick message bar's custom agent (`quick_picker.rs`).
    app.on_custom_edited(|f, t| {
        let (f, t) = (f.to_string(), t.to_string());
        with_ctl(move |c| c.set_custom_field(&f, &t))
    });
    app.on_custom_how_picked(|i| with_ctl(move |c| c.set_custom_how(i)));
}

/// The extensions button's, page's and buttons' callbacks.
fn wire_extensions(app: &AppWindow) {
    app.on_extensions_clicked(|| {
        with_ctl(|c| {
            c.hide_tip();
            let acts = c.shell.toggle_extensions();
            c.apply(acts);
        })
    });
    app.on_extensions_close(|| {
        with_ctl(|c| {
            let acts = c.shell.close_extensions();
            c.apply(acts);
        })
    });
    app.on_ext_install(|text| {
        with_ctl(move |c| {
            let acts = c.shell.ext_install(&text);
            c.apply(acts);
        })
    });
    app.on_ext_get(|| {
        with_ctl(|c| {
            let acts = c.shell.ext_get();
            c.apply(acts);
        })
    });
    app.on_ext_dialog_answer(|yes| {
        with_ctl(move |c| {
            c.hide_tip();
            let acts = c.shell.ext_dialog(yes);
            c.apply(acts);
        })
    });
    app.on_ext_bubble_dismissed(|| {
        with_ctl(|c| {
            c.shell.dismiss_bubble();
            c.sync();
        })
    });
    app.on_ext_toggle(|i| {
        with_ctl(move |c| {
            c.shell.ext_toggle(row_index(i));
            c.sync();
        })
    });
    app.on_ext_pin(|i| {
        with_ctl(move |c| {
            c.shell.ext_pin(row_index(i));
            c.sync();
        })
    });
    app.on_ext_remove(|i| {
        with_ctl(move |c| {
            c.shell.ext_remove(row_index(i));
            c.sync();
        })
    });
    app.on_ext_options(|i| {
        with_ctl(move |c| {
            let acts = c.shell.ext_options(row_index(i));
            c.apply(acts);
        })
    });
    app.on_ext_action(|i, x, y, w, h| with_ctl(move |c| c.ext_action(row_index(i), x, y, w, h)));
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
            with_ctl(move |c| {
                let acts = c.shell.ext_done(done);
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
            with_ctl(move |c| {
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

/// A downloads row's id as the list hands it back (its text: a Slint int is too small for it).
fn row_id(text: &str) -> Option<i64> {
    text.parse().ok()
}

/// Ctrl is held down now (the physical key, wherever the keyboard is: the page's process gets the key
/// messages, so this thread's own key state would be stale).
fn ctrl_held() -> bool {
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
    let real_focus = set_window_mode(hwnd, args);
    // The app icon in the title bar, Alt+Tab and the taskbar (again on every DPI change, `wire_winit_events`).
    fb_win::window_icon::set(hwnd);

    // The engine's events are queued to the UI thread; they never run inside a WebView2 callback.
    let sink: Sink = Arc::new(|e: WebEvent| {
        let _ = slint::invoke_from_event_loop(move || with_ctl(move |c| c.on_event(e)));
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
    let mut shell = Shell::new(Box::new(host), downloads_folder).with_sleep(sleep);
    // The theme the profile chose, told to the engine before its first view.
    let theme_ui = theme_glue::ThemeUi::new(profile, args.e2e);
    let tint_ground = {
        let l = theme_ui.look();
        tab_colour::Ground::of(&l.palette, l.dark)
    };
    shell.set_page_look(theme_glue::page_look(&theme_ui.look()));
    if args.probe_flags_ignored() {
        log::warn!(
            "--load-extension and --ext-popup work only with --e2e and --user-data-dir: ignored"
        );
    }
    if let Some((folder, popup)) = args.probe_extension() {
        shell = shell.with_extension(ext_plan(folder, popup));
    }
    let (exts, ext_worker) = start_extensions(args, profile);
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
    shell = shell.with_extensions(exts).with_store(store_site);
    // The new tab is a web page served from the exe's own files (look N1). Without its files on disk the Slint page
    // is used, as before.
    if args.web_ntp() {
        match ntp_page::write_assets(profile) {
            Ok(folder) => shell.serve_ntp(&folder),
            Err(e) => log::warn!("the new tab page's files could not be written: {e}"),
        }
    }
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
    let (marker, unclean) = crash::Marker::begin(profile, e2e);
    let marker = Arc::new(marker);
    let session_end = watch_session_end(&store, &window_store, &db, &marker);
    tab_colour::remove_leftover(profile);
    let saved = store.load();
    let url = args.url.as_deref().and_then(args::given_url);
    // After a bad end the start waits on one blank tab and the card (an address given at the start skips it).
    let crash_ask = (url.is_none() && crash::should_ask(unclean, &saved))
        .then(|| crash_glue::CrashAsk::new(saved.clone()));
    if crash_ask.is_some() {
        log::info!("the last run ended badly: the restore card is up");
        shell.restore(&Session::default(), None, page_rect(app));
    } else {
        shell.restore(&saved, url.as_deref(), page_rect(app));
    }
    // The first start (look H4): the setup page opens in its own tab, over the page area.
    if (args.setup && !e2e)
        || setup_glue::needed(
            &settings_file::read(&profile.join(names::SETTINGS_FILE)),
            e2e,
        )
    {
        log::info!("first start: the setup page opens");
        let _ = shell.open_setup();
    }
    log::info!(
        "{} tabs restored, {} open now",
        saved.tabs.len(),
        shell.tabs().len()
    );
    let rows = Rc::new(slint::VecModel::<TabRow>::default());
    app.set_rows(slint::ModelRc::from(Rc::clone(&rows)));
    let tab_ghosts = Rc::new(slint::VecModel::<GhostRow>::default());
    app.set_tab_ghosts(slint::ModelRc::from(Rc::clone(&tab_ghosts)));
    let download_model = Rc::new(slint::VecModel::<DownloadItem>::default());
    app.set_download_rows(slint::ModelRc::from(Rc::clone(&download_model)));
    let ext_model = Rc::new(slint::VecModel::<ExtRowItem>::default());
    app.set_ext_rows(slint::ModelRc::from(Rc::clone(&ext_model)));
    let ext_button_model = Rc::new(slint::VecModel::<ExtButtonItem>::default());
    app.set_ext_buttons(slint::ModelRc::from(Rc::clone(&ext_button_model)));
    let history_model = Rc::new(slint::VecModel::<HistRow>::default());
    app.set_history_rows(slint::ModelRc::from(Rc::clone(&history_model)));
    let bookmark_model = Rc::new(slint::VecModel::<BookmarkItem>::default());
    app.set_bookmarks(slint::ModelRc::from(Rc::clone(&bookmark_model)));
    // Both settable keys are read first, together: the terminal's settings below see the quick message key.
    let quick_keys = quick_key_glue::QuickKeyUi::new(profile);
    let ctl = Rc::new(RefCell::new(Ctl {
        app: app.as_weak(),
        shell,
        hwnd,
        hook,
        e2e,
        real_focus,
        os_keys: Vec::new(),
        rows,
        icons: HashMap::new(),
        site_icons: site_icons::SiteIcons::new(site_icons::MAX),
        site_icons_gen: 0,
        tint_prefs: tab_colour::Prefs::from_value(
            &settings_file::read(&profile.join(names::SETTINGS_FILE)).get(tab_colour::SETTINGS_KEY),
        ),
        tint_cache: tab_colour::Cache::default(),
        tint_ground,
        tint_seen: HashMap::new(),
        tint_file: profile.join(names::SETTINGS_FILE),
        download_model,
        ext_model,
        ext_button_model,
        history_model,
        bookmark_model,
        still: (0, None),
        tip_want: None,
        tip_timer: slint::Timer::default(),
        tip_window: None,
        click_guard: None,
        glow_win: None,
        glow_timer: slint::Timer::default(),
        glow_failed: false,
        glow_frames: 0,
        owin: omni_window::OmniWin::new(),
        dpop: downloads_popup::DlPop::new(),
        cwin: crash_window::CrashWin::new(),
        sw: switcher_glue::Switcher::new(),
        menu_win: menu_window::MenuWin::default(),
        quick: quick_glue::QuickUi::new(),
        quick_keys,
        card: card_glue::CardUi::new(),
        qwin: quick_window::QuickWin::new(),
        picker: quick_picker::Picker::new(profile, e2e),
        qdot: quick_dot::DotUi::new(),
        front: None,
        cmd_done: 0,
        store,
        saved: None,
        crash: crash_ask,
        marker,
        window_store,
        normal: NormalBounds::new(),
        window_saved: None,
        ending: false,
        db,
        shown: Shown::default(),
        bookmark_menu_at: (0.0, 0.0),
        downloads_shown: None,
        launched: Vec::new(),
        snapshot: serde_json::Value::Null,
        cover: None,
        cover_timer: Rc::new(slint::Timer::default()),
        cover_log: Vec::new(),
        popup_frame: None,
        adblock: None,
        shield_lists: String::new(),
        term: term_glue::TermUi::new(profile),
        backdrop: backdrop_glue::BackdropUi::new(profile),
        newtab: newtab_glue::NewTabUi::new(profile, e2e),
        setup_art: setup_glue::SetupArt::new(e2e),
        ntp: ntp_glue::NtpGlue::new(profile, e2e),
        theme: theme_ui,
        window_look: window_look::WindowLookUi::new(profile),
        helper: helper_host::Host::new(profile),
        toolbar: toolbar_glue::ToolbarUi::new(profile),
        dock: foot_dock_glue::DockUi::new(profile),
        ext_worker,
        ext_shown: None,
        ext_icons: HashMap::new(),
        tab_motion: tab_motion::TabMotion::default(),
        tab_ghosts,
        tab_ins: Vec::new(),
        tab_cache: HashMap::new(),
        tab_timer: slint::Timer::default(),
        tab_slide: None,
        tab_slide_timer: slint::Timer::default(),
        tab_effect: tab_slide::enabled_from(
            &settings_file::read(&profile.join(names::SETTINGS_FILE)).get(tab_slide::SETTINGS_KEY),
        ),
        tab_effect_file: profile.join(names::SETTINGS_FILE),
        tab_slide_last: String::new(),
        slide: side_slide::SideSlide::default(),
        slide_t0: Instant::now(),
        slide_timer: slint::Timer::default(),
        slide_held: false,
        slide_steps: SlideSteps::default(),
    }));
    CTL.with(|c| *c.borrow_mut() = Some(Rc::clone(&ctl)));
    quick_key_glue::install(hwnd);
    // Its updates go through the controller, so the thread starts once the controller is there.
    ctl.borrow_mut().adblock = start_adblock(adblock_config);
    ctl.borrow_mut().save_mapped_theme();
    ctl.borrow_mut().sync();
    ctl.borrow().sync_custom_page(true);

    // New terminal tabs that start a tool: the first one starts in the background a moment after the first view (PR 30),
    // so the window and the page come first.
    slint::Timer::single_shot(PRESTART_AFTER, || with_ctl(Ctl::prestart_terminal));
    let timers = start_timers(app, e2e);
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
fn set_window_mode(hwnd: isize, args: &Args) -> bool {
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
        let _ = slint::invoke_from_event_loop(move || with_ctl(move |c| c.handed_off(url)));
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
fn start_timers(app: &AppWindow, e2e: bool) -> Vec<slint::Timer> {
    let mut timers = Vec::new();
    // The window's place on the screen, looked at four times a second: a move tells the engine, so the
    // popups it draws itself (a select's list) open at the right place. Its size and mode are saved then too.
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
                    // A moved window closes its popup: the frame goes at once with it.
                    with_ctl(|c| {
                        c.shell.parent_moved();
                        c.sync();
                    });
                }
                with_ctl(Ctl::observe_window);
            },
        );
    }
    timers.push(moved);
    // "Switch with the sun": looked at once a minute whether the sun has set or risen (a no-op unless the switch is on).
    let sun = slint::Timer::default();
    sun.start(slint::TimerMode::Repeated, Duration::from_secs(60), || {
        with_ctl(|c| c.sun_tick())
    });
    timers.push(sun);
    // The still of a page under a menu may never come (a hung page), nor the engine's answer for an
    // extension: looked at every 50 ms (`Shell::tick`), so the page is hidden within the capture's time-out. Outside the e2e, the end of a Ctrl+Tab walk is Ctrl let go.
    let fast = slint::Timer::default();
    fast.start(
        slint::TimerMode::Repeated,
        Duration::from_millis(50),
        move || {
            with_ctl(move |c| {
                // The browsing helper's actions (PR 24): waits look again, jobs past their time end.
                c.helper_tick();
                // The corner card: its place, its time, a click on the page.
                c.card_tick();
                // The quick bar's window, made ahead.
                c.quick_win_tick();
                c.omni_window_tick();
                c.dl_popup_tick();
                c.crash_win_tick();
                c.switcher_tick();
                c.dock_drag_tick();
                c.menu_window_tick();
                c.quick_dot_tick();
                c.stamp_bar();
                c.ntp_tick();
                if c.shell.tick(Instant::now()) {
                    c.sync();
                } else if let Some(app) = c.app.upgrade() {
                    // The click guard follows the phase, and the page area as the window moves.
                    c.sync_click_guard(&app);
                }
                // A toolbar popup that just showed takes the keys (PR 17: it opens hidden until its size is known).
                if c.shell.take_popup_focus() {
                    c.apply(vec![UiAct::FocusPopup]);
                }
                // The tooltip's window does not follow the main window: a move the window's events did not tell
                // (PR 23) ends it too. So does another app in front: while the page holds the keys, the window's
                // own `Focused(false)` came long before, so an Alt+Tab tells it nothing.
                if c.tip_window.as_ref().is_some_and(|t| {
                    t.owner_moved(c.hwnd)
                        || !tip_window::may_show(e2e, c.hwnd, tip_window::foreground_root())
                }) {
                    c.hide_tip();
                }
                if !e2e && c.shell.walking() && !ctrl_held() {
                    c.shell.ctrl_released();
                    c.sync();
                }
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

    #[test]
    fn the_saved_bounds_are_reapplied_only_at_startup() {
        let t0 = Instant::now();
        let mut r = Reapply::new(Some(5), t0);
        // A user action ends the startup window: a later monitor move must not snap back.
        r.user_acted();
        assert_eq!(r.take(t0), None);
        let mut r = Reapply::new(Some(5), t0);
        assert_eq!(r.take(t0 + REAPPLY_WINDOW + Duration::from_millis(1)), None);
        let mut r = Reapply::new(Some(5), t0);
        assert_eq!(r.take(t0 + Duration::from_millis(100)), Some(5));
        assert_eq!(r.take(t0 + Duration::from_millis(200)), None);
    }
}
