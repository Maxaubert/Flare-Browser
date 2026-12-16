//! A browser-shaped window whose sidebar and top bar are clear liquid glass over the live desktop behind it.
//!
//! The monitor is captured with Windows.Graphics.Capture, our window is left out of the capture
//! (`WDA_EXCLUDEFROMCAPTURE`), the box under the window goes through the glass shader, and Slint's chrome is drawn
//! on top. The page is a WebView2 in composition hosting, opaque, under a hole in the glass.
//!
//! `desk-glass --show` is the demo on screen. Without `--show` nothing is ever shown: the window is parked at
//! (-32000, -32000), inactive and off the taskbar:
//! `desk-glass --mode shots|input|live|perf|selfcheck --out <dir> [--scale 1.5] [--at x,y]`

mod backdrop;
mod gpu;

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use gpu::{read_back, texture, Constants, Gpu};
use i_slint_backend_winit::{force_full_chrome, set_chrome_sink, ChromeFrame};
use slint::winit_030::WinitWindowAccessor;
use slint::ComponentHandle;
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::*;
use windows::core::{Interface, Result, HSTRING, PCWSTR, PWSTR};
use windows::Foundation::TypedEventHandler;
use windows::Graphics::Capture::{
    Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession,
};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::{CoInitializeEx, CoTaskMemFree, COINIT_APARTMENTTHREADED};
use windows::Win32::System::JobObjects::*;
use windows::Win32::System::Threading::*;
use windows::Win32::System::WinRT::Composition::{ICompositorDesktopInterop, ICompositorInterop};
use windows::Win32::System::WinRT::Direct3D11::{
    CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::System::WinRT::{
    CreateDispatcherQueueController, DispatcherQueueOptions, DQTAT_COM_STA, DQTYPE_THREAD_CURRENT,
};
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture, SetFocus};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::{Compositor, ContainerVisual, SpriteVisual, Visual};
use windows_numerics::{Vector2, Vector3};

slint::include_modules!();

const PAGE: &str = include_str!("page.html");
/// A frame waits in the capture pool.
const APP_FRAME: u32 = WM_APP + 1;
/// The window went to another monitor, or the displays changed.
const APP_MONITOR: u32 = WM_APP + 2;
const WM_MOUSELEAVE: u32 = 0x02A3;
/// The colour of the exclusion self-check, RGBA.
const MARKER: [u8; 4] = [255, 0, 255, 255];

static SHOW: AtomicBool = AtomicBool::new(false);
static OLD_PROC: AtomicIsize = AtomicIsize::new(0);
static FRAME_PENDING: AtomicBool = AtomicBool::new(false);
/// A frame arrived while one was waiting or being drawn.
static FRAME_MISSED: AtomicBool = AtomicBool::new(false);
static OVER_PAGE: AtomicBool = AtomicBool::new(false);
/// A button went down on this side and keeps the pointer (0 none, 1 chrome, 2 page).
static DRAG: AtomicIsize = AtomicIsize::new(0);
static FRAMES: AtomicU64 = AtomicU64::new(0);
static REDRAWS: AtomicU64 = AtomicU64::new(0);
static SKIPPED: AtomicU64 = AtomicU64::new(0);

// ---------------------------------------------------------------- layout (as ui/desk.slint)

const M: f32 = 36.0;
const SIDE: f32 = 236.0;
const TOP: f32 = 56.0;

#[derive(Clone, Copy)]
struct Look {
    preset: usize,
    bend: f32,
    front: usize,
}

const PRESETS: [(&str, f32, f32); 3] = [
    // name, frost level (0..3), tint strength
    ("Clear", 0.85, 0.09),
    ("Medium", 1.75, 0.17),
    ("Frosted", 3.0, 0.32),
];

/// The page's box in device pixels.
fn page_rect((w, h): (u32, u32), s: f32) -> RECT {
    let v = |x: f32| (x * s).round() as i32;
    RECT {
        left: v(M + SIDE),
        top: v(M + TOP),
        right: (w as i32 - v(M + 14.0)).max(v(M + SIDE) + 1),
        bottom: (h as i32 - v(M + 14.0)).max(v(M + TOP) + 1),
    }
}

/// The glass: the slab first, then the raised pieces.
fn shapes((w, h): (u32, u32), s: f32, look: Look) -> Vec<Constants> {
    let (lw, lh) = (w as f32 / s, h as f32 / s);
    let (_, frost, tint) = PRESETS[look.preset];
    let page = page_rect((w, h), s);
    let hole = [
        page.left as f32,
        page.top as f32,
        (page.right - page.left) as f32,
        (page.bottom - page.top) as f32,
    ];
    let shape = |r: [f32; 4], radius: f32, bezel: f32, bend: f32, raised: bool| Constants {
        rect: [r[0] * s, r[1] * s, r[2] * s, r[3] * s],
        lens: [radius * s, bezel * s, bend * look.bend * s, 0.10],
        look: [
            frost,
            tint,
            if raised { 1.0 } else { 0.0 },
            if raised { 0.16 } else { 0.40 },
        ],
        hole,
        more: [w as f32, h as f32, s, 18.0 * s],
    };
    vec![
        shape([M, M, lw - 2.0 * M, lh - 2.0 * M], 28.0, 36.0, 46.0, false),
        shape(
            [
                M + 10.0,
                M + 60.0 + look.front as f32 * 42.0,
                SIDE - 20.0,
                36.0,
            ],
            18.0,
            16.0,
            18.0,
            true,
        ),
        shape(
            [M + SIDE + 4.0, M + 10.0, 108.0, 36.0],
            18.0,
            16.0,
            18.0,
            true,
        ),
        shape(
            [
                M + SIDE + 122.0,
                M + 10.0,
                lw - 2.0 * M - SIDE - 218.0,
                36.0,
            ],
            18.0,
            16.0,
            18.0,
            true,
        ),
        shape(
            [lw - M - 86.0, M + 10.0, 78.0, 36.0],
            18.0,
            16.0,
            18.0,
            true,
        ),
        shape(
            [M + 14.0, lh - M - 50.0, 164.0, 36.0],
            18.0,
            16.0,
            18.0,
            true,
        ),
    ]
}

// ---------------------------------------------------------------- capture

struct Capture {
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
}

impl Capture {
    fn new(
        device: &IDirect3DDevice,
        item: &GraphicsCaptureItem,
        arrived: impl Fn() + Send + 'static,
        monitor: bool,
    ) -> Result<Self> {
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
            device,
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            2,
            item.Size()?,
        )?;
        pool.FrameArrived(&TypedEventHandler::new(move |_, _| {
            arrived();
            Ok(())
        }))?;
        let session = pool.CreateCaptureSession(item)?;
        if monitor {
            // No yellow border around the monitor, and no pointer in the picture (it would bend with the glass).
            let border = session
                .SetIsBorderRequired(false)
                .and_then(|()| session.IsBorderRequired());
            println!("capture border required: {border:?}");
            // Offscreen runs must not put anything on the person's screen.
            if !SHOW.load(Ordering::Relaxed) && !matches!(border, Ok(false)) {
                return Err(windows::core::Error::new(
                    E_FAIL,
                    "the capture border cannot be turned off",
                ));
            }
            session.SetIsCursorCaptureEnabled(false)?;
        }
        // Windows hands out about 50 to 60 frames a second unless asked for more.
        let unlocked =
            session.SetMinUpdateInterval(windows::Foundation::TimeSpan { Duration: 10_000 });
        if monitor {
            println!(
                "capture unlocked past 60 frames a second: {}",
                unlocked.is_ok()
            );
        }
        session.StartCapture()?;
        Ok(Capture { pool, session })
    }

    fn newest(
        &self,
    ) -> Option<(
        windows::Graphics::Capture::Direct3D11CaptureFrame,
        ID3D11Texture2D,
    )> {
        let mut newest = None;
        while let Ok(frame) = self.pool.TryGetNextFrame() {
            newest = Some(frame);
        }
        let frame = newest?;
        let access: IDirect3DDxgiInterfaceAccess = frame.Surface().ok()?.cast().ok()?;
        // SAFETY: the surface of a capture frame is a 2D texture of the device we gave the pool.
        let texture: ID3D11Texture2D = unsafe { access.GetInterface().ok()? };
        Some((frame, texture))
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}

// ---------------------------------------------------------------- state of the UI thread

struct Web {
    controller: ICoreWebView2Controller,
    composition: ICoreWebView2CompositionController,
    view: ICoreWebView2,
}

struct State {
    hwnd: HWND,
    gpu: Gpu,
    winrt: IDirect3DDevice,
    _target: DesktopWindowTarget,
    web_visual: ContainerVisual,
    glass: SpriteVisual,
    base: ContainerVisual,
    web: Option<Web>,
    scale: f32,
    look: Look,
    /// Our copy of what is behind: the whole monitor, or the made-up desktop.
    desk: Option<(ID3D11Texture2D, (u32, u32))>,
    /// The screen position of the desk's top left corner.
    origin: (i32, i32),
    monitor: HMONITOR,
    capture: Option<Capture>,
    /// Offscreen: where the window is pretended to be, in desk pixels.
    at: Option<(i32, i32)>,
    /// The exclusion self-check is on screen and waits for a captured frame.
    marker: bool,
    status_due: bool,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
    static APP: RefCell<Option<slint::Weak<DeskChrome>>> = const { RefCell::new(None) };
}

fn state<R>(f: impl FnOnce(&mut State) -> R) -> R {
    STATE.with(|s| f(s.borrow_mut().as_mut().expect("state")))
}

/// For the window procedure, which Windows may enter while the state is in use.
fn try_state<R>(f: impl FnOnce(&mut State) -> R) -> Option<R> {
    STATE.with(|s| s.try_borrow_mut().ok()?.as_mut().map(f))
}

fn app() -> DeskChrome {
    APP.with(|a| a.borrow().as_ref().and_then(|w| w.upgrade()))
        .expect("app")
}

fn position(s: &State) -> (i32, i32) {
    if let Some(at) = s.at {
        return at;
    }
    let mut r = RECT::default();
    // SAFETY: our window.
    let _ = unsafe { GetWindowRect(s.hwnd, &mut r) };
    (r.left - s.origin.0, r.top - s.origin.1)
}

/// Draws the glass again if what is behind it changed, or anyway with `force` (the chrome or the look changed).
fn refresh(s: &mut State, force: bool) {
    // SAFETY: our window.
    if unsafe { IsIconic(s.hwnd) }.as_bool() {
        return;
    }
    let Some((desk, _)) = s.desk.as_ref() else {
        return;
    };
    let (x, y) = position(s);
    s.gpu.take_backdrop(desk, x, y);
    if !force && !s.gpu.backdrop_changed().expect("diff") {
        SKIPPED.fetch_add(1, Ordering::Relaxed);
        return;
    }
    let list = shapes(s.gpu.size(), s.scale, s.look);
    s.gpu.redraw(true, &list).expect("redraw");
    REDRAWS.fetch_add(1, Ordering::Relaxed);
}

/// The sizes of the visuals and the web view follow the window.
fn place(s: &State) {
    let size = s.gpu.size();
    let v = Vector2 {
        X: size.0 as f32,
        Y: size.1 as f32,
    };
    let _ = s.base.SetSize(v);
    let _ = s.glass.SetSize(v);
    let page = page_rect(size, s.scale);
    let _ = s.web_visual.SetOffset(Vector3 {
        X: page.left as f32,
        Y: page.top as f32,
        Z: 0.0,
    });
    let _ = s.web_visual.SetSize(Vector2 {
        X: (page.right - page.left) as f32,
        Y: (page.bottom - page.top) as f32,
    });
    if let Some(web) = &s.web {
        // SAFETY: a live controller on its own thread.
        unsafe {
            if let Ok(c3) = web.controller.cast::<ICoreWebView2Controller3>() {
                let _ = c3.SetRasterizationScale(s.scale as f64);
            }
            let _ = web.controller.SetBounds(page);
        }
    }
}

/// Slint drew its chrome (on the first frame, a change, a resize or a new scale).
fn sink(window: &slint::Window, f: ChromeFrame<'_>) {
    let scale = window.scale_factor();
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        let Some(s) = s.as_mut() else { return };
        let moved = (f.width, f.height) != s.gpu.size() || scale != s.scale;
        if moved {
            s.gpu.resize(f.width, f.height).expect("resize");
            s.scale = scale;
            place(s);
        }
        // SAFETY: `PremultipliedRgbaColor` is four bytes, red green blue alpha.
        let bytes: &[u8] =
            unsafe { std::slice::from_raw_parts(f.pixels.as_ptr().cast(), f.pixels.len() * 4) };
        s.gpu
            .upload_chrome(bytes, (!f.full && !moved).then_some(f.dirty));
        if s.marker {
            upload_marker(s);
        }
        refresh(s, true);
    });
}

/// A square of the marker colour at the chrome's top left, for the exclusion self-check.
fn marker_rect(s: &State) -> (u32, u32, u32) {
    let v = |x: f32| (x * s.scale) as u32;
    (v(M + 190.0), v(M + 18.0), v(16.0))
}

fn upload_marker(s: &mut State) {
    let (x, y, side) = marker_rect(s);
    let (w, h) = s.gpu.size();
    let mut full = vec![0u8; (w * h * 4) as usize];
    for row in y..(y + side).min(h) {
        for col in x..(x + side).min(w) {
            full[((row * w + col) * 4) as usize..][..4].copy_from_slice(&MARKER);
        }
    }
    s.gpu.upload_chrome(&full, Some((x, y, side, side)));
}

/// The made-up desktop as what is behind the window.
fn use_synthetic(s: &mut State) {
    s.capture = None;
    let (w, h) = s.gpu.size();
    let pad = (200.0 * s.scale) as u32;
    let size = (w + pad, h + pad);
    let pixels = backdrop::synthetic(size.0, size.1, s.scale);
    let tex = texture(
        &s.gpu.device,
        size,
        DXGI_FORMAT_B8G8R8A8_UNORM,
        D3D11_USAGE_DEFAULT,
        D3D11_BIND_SHADER_RESOURCE.0 as u32,
        0,
        Some(&pixels),
    )
    .expect("desk");
    s.desk = Some((tex, size));
    s.at = Some(((pad / 2) as i32, (pad / 2) as i32));
}

/// Captures the monitor the window is on (the primary one while it is parked off screen).
fn start_capture(s: &mut State) -> Result<()> {
    let flags = if s.at.is_some() {
        MONITOR_DEFAULTTOPRIMARY
    } else {
        MONITOR_DEFAULTTONEAREST
    };
    // SAFETY: our window, plain queries.
    let monitor = unsafe { MonitorFromWindow(s.hwnd, flags) };
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: a sized structure.
    unsafe { GetMonitorInfoW(monitor, &mut info).ok()? };
    let interop = windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
    // SAFETY: a live monitor handle.
    let item: GraphicsCaptureItem = unsafe { interop.CreateForMonitor(monitor) }?;
    let size = item.Size()?;
    let size = (size.Width as u32, size.Height as u32);
    s.capture = None;
    let hwnd = s.hwnd.0 as isize;
    FRAME_PENDING.store(false, Ordering::SeqCst);
    s.capture = Some(Capture::new(
        &s.winrt,
        &item,
        move || {
            if FRAME_PENDING.swap(true, Ordering::SeqCst) {
                FRAME_MISSED.store(true, Ordering::SeqCst);
            } else {
                // SAFETY: a message to our own window; it is delivered in a move or size loop too.
                let _ = unsafe {
                    PostMessageW(Some(HWND(hwnd as *mut _)), APP_FRAME, WPARAM(0), LPARAM(0))
                };
            }
        },
        true,
    )?);
    let tex = texture(
        &s.gpu.device,
        size,
        DXGI_FORMAT_B8G8R8A8_UNORM,
        D3D11_USAGE_DEFAULT,
        D3D11_BIND_SHADER_RESOURCE.0 as u32,
        0,
        None,
    )?;
    s.desk = Some((tex, size));
    s.origin = (info.rcMonitor.left, info.rcMonitor.top);
    s.monitor = monitor;
    println!("capturing a monitor of {} x {}", size.0, size.1);
    Ok(())
}

/// One frame at most is posted at a time, and the next only after this one is drawn: posted messages come before
/// input in the queue, so a busy desktop must not keep one there all the time.
fn take_frame(hwnd: HWND) {
    FRAME_MISSED.store(false, Ordering::SeqCst);
    try_state(|s| {
        let Some((frame, texture)) = s.capture.as_ref().and_then(|c| c.newest()) else {
            return;
        };
        FRAMES.fetch_add(1, Ordering::Relaxed);
        if let Some((desk, _)) = &s.desk {
            // SAFETY: both textures have the monitor's size and format.
            unsafe { s.gpu.context.CopyResource(desk, &texture) };
        }
        let _ = frame.Close();
        if s.marker {
            check_exclusion(s);
        } else {
            refresh(s, false);
        }
    });
    FRAME_PENDING.store(false, Ordering::SeqCst);
    if FRAME_MISSED.load(Ordering::SeqCst) {
        // A frame waits in the pool. A timer comes after input and paint.
        // SAFETY: our own window.
        unsafe { SetTimer(Some(hwnd), 1, 1, None) };
    }
}

/// The first captured frame after our window was shown with a marker: the marker must not be in it.
fn check_exclusion(s: &mut State) {
    s.marker = false;
    let Some((desk, _)) = &s.desk else { return };
    let (w, h, px) = read_back(&s.gpu.device, &s.gpu.context, desk).expect("read");
    let (wx, wy) = position(s);
    let (mx, my, side) = marker_rect(s);
    let (x, y) = (wx + (mx + side / 2) as i32, wy + (my + side / 2) as i32);
    let found = x >= 0 && y >= 0 && (x as u32) < w && (y as u32) < h && {
        // Loosely: with HDR on, the captured colour is not exact.
        let p = &px[((y as u32 * w + x as u32) * 4) as usize..][..3];
        p[0] > 190 && p[1] < 90 && p[2] > 190
    };
    if found {
        println!("exclusion self-check FAILED: our own window is in the capture. Showing the made-up desktop.");
        use_synthetic(s);
    } else {
        println!("exclusion self-check passed: our window is not in the captured picture");
    }
    // Slint draws the whole chrome again, without the marker.
    force_full_chrome();
    app().window().request_redraw();
    refresh(s, true);
}

// ---------------------------------------------------------------- keys and input

fn status(look: Look) -> String {
    format!(
        "{} \u{b7} bend {:.0} % \u{b7} 1 2 3  + -  Esc",
        PRESETS[look.preset].0,
        look.bend * 100.0
    )
}

/// One of the demo's keys. Returns false for any other.
fn key(name: &str) -> bool {
    let changed = try_state(|s| {
        match name {
            "1" | "2" | "3" => s.look.preset = name.parse::<usize>().unwrap_or(1) - 1,
            "+" => s.look.bend = (s.look.bend + 0.25).min(2.5),
            "-" => s.look.bend = (s.look.bend - 0.25).max(0.0),
            _ => return None,
        }
        s.status_due = true;
        refresh(s, true);
        Some(s.look)
    })
    .flatten();
    if let Some(look) = changed {
        println!("look: {}", status(look));
        app().set_status(status(look).into());
        return true;
    }
    if name == "Escape" {
        let _ = slint::quit_event_loop();
        return true;
    }
    false
}

/// The resize zones: the shadow's room and a little of the slab's edge.
fn hit_test(hwnd: HWND, lparam: LPARAM) -> Option<u32> {
    let (x, y) = (
        (lparam.0 & 0xffff) as i16 as i32,
        ((lparam.0 >> 16) & 0xffff) as i16 as i32,
    );
    let mut r = RECT::default();
    // SAFETY: our window.
    unsafe {
        GetWindowRect(hwnd, &mut r).ok()?;
        if IsZoomed(hwnd).as_bool() {
            return None;
        }
    }
    let scale = try_state(|s| s.scale)?;
    let band = ((M + 8.0) * scale) as i32;
    let (l, t) = (x < r.left + band, y < r.top + band);
    let (rt, b) = (x >= r.right - band, y >= r.bottom - band);
    Some(match (l, rt, t, b) {
        (true, _, true, _) => HTTOPLEFT,
        (_, true, true, _) => HTTOPRIGHT,
        (true, _, _, true) => HTBOTTOMLEFT,
        (_, true, _, true) => HTBOTTOMRIGHT,
        (true, ..) => HTLEFT,
        (_, true, ..) => HTRIGHT,
        (_, _, true, _) => HTTOP,
        (.., true) => HTBOTTOM,
        _ => HTCLIENT,
    })
}

fn composition() -> Option<(ICoreWebView2CompositionController, RECT)> {
    try_state(|s| {
        Some((
            s.web.as_ref()?.composition.clone(),
            page_rect(s.gpu.size(), s.scale),
        ))
    })
    .flatten()
}

/// The window's messages before winit (and so Slint) sees them.
unsafe extern "system" fn route(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // SAFETY: the procedure that was there before ours, set once.
    let old: WNDPROC = unsafe { std::mem::transmute(OLD_PROC.load(Ordering::Relaxed)) };
    // SAFETY: passing our own window's message on.
    let pass = move || unsafe { CallWindowProcW(old, hwnd, msg, wparam, lparam) };
    let show = SHOW.load(Ordering::Relaxed);
    match msg {
        APP_FRAME => {
            take_frame(hwnd);
            return LRESULT(0);
        }
        WM_TIMER if wparam.0 == 1 => {
            // SAFETY: our own timer.
            let _ = unsafe { KillTimer(Some(hwnd), 1) };
            take_frame(hwnd);
            return LRESULT(0);
        }
        // A move or size loop eats the button's release.
        WM_ENTERSIZEMOVE | WM_EXITSIZEMOVE => DRAG.store(0, Ordering::Relaxed),
        APP_MONITOR => {
            try_state(|s| {
                if s.capture.is_some() {
                    if let Err(e) = start_capture(s) {
                        println!("capture on the new monitor failed: {e}");
                    }
                }
            });
            return LRESULT(0);
        }
        WM_DISPLAYCHANGE => {
            // SAFETY: our own window.
            let _ = unsafe { PostMessageW(Some(hwnd), APP_MONITOR, WPARAM(0), LPARAM(0)) };
        }
        WM_WINDOWPOSCHANGED => {
            let result = pass();
            try_state(|s| {
                if s.at.is_none() && s.capture.is_some() {
                    // SAFETY: our window.
                    let monitor = unsafe { MonitorFromWindow(s.hwnd, MONITOR_DEFAULTTONEAREST) };
                    if monitor != s.monitor {
                        // SAFETY: our own window.
                        let _ = unsafe {
                            PostMessageW(Some(s.hwnd), APP_MONITOR, WPARAM(0), LPARAM(0))
                        };
                    }
                }
                // The picture we hold is drawn at the new place at once; no new capture frame is needed.
                if !s.marker {
                    refresh(s, false);
                }
                if let Some(web) = &s.web {
                    // SAFETY: a live controller.
                    let _ = unsafe { web.controller.NotifyParentWindowPositionChanged() };
                }
            });
            return result;
        }
        WM_NCHITTEST => {
            if let Some(code) = hit_test(hwnd, lparam) {
                return LRESULT(code as isize);
            }
        }
        WM_MOUSEACTIVATE if !show => return LRESULT(MA_NOACTIVATE as isize),
        // Offscreen: a real leave message (the person's pointer is elsewhere) would clear our made-up hover.
        WM_MOUSELEAVE if !show => return LRESULT(0),
        WM_KEYDOWN => {
            let name = match wparam.0 as u32 {
                0x1B => Some("Escape"),
                0x31 | 0x61 => Some("1"),
                0x32 | 0x62 => Some("2"),
                0x33 | 0x63 => Some("3"),
                0xBB | 0x6B => Some("+"),
                0xBD | 0x6D => Some("-"),
                _ => None,
            };
            if let Some(name) = name {
                // In the address field the digits and signs are text.
                if (name == "Escape" || !app().get_typing()) && key(name) {
                    return LRESULT(0);
                }
            }
        }
        WM_SETCURSOR
            if OVER_PAGE.load(Ordering::Relaxed) && (lparam.0 & 0xffff) as u32 == HTCLIENT =>
        {
            if let Some((c, _)) = composition() {
                let mut cursor = HCURSOR::default();
                // SAFETY: a live controller and a cursor it gave.
                if unsafe { c.Cursor(&mut cursor) }.is_ok() {
                    // SAFETY: as above.
                    unsafe { SetCursor(Some(cursor)) };
                    return LRESULT(1);
                }
            }
        }
        _ => {}
    }
    if !(WM_MOUSEFIRST..=WM_MOUSELAST).contains(&msg) {
        return pass();
    }
    let mut point = POINT {
        x: (lparam.0 & 0xffff) as i16 as i32,
        y: ((lparam.0 >> 16) & 0xffff) as i16 as i32,
    };
    if msg == WM_MOUSEWHEEL || msg == WM_MOUSEHWHEEL {
        // SAFETY: our window.
        let _ = unsafe { ScreenToClient(hwnd, &mut point) };
    }
    let Some((controller, page)) = composition() else {
        return pass();
    };
    let chrome = match DRAG.load(Ordering::Relaxed) {
        1 => true,
        2 => false,
        _ => {
            point.x < page.left
                || point.x >= page.right
                || point.y < page.top
                || point.y >= page.bottom
        }
    };
    match msg {
        WM_LBUTTONDOWN => {
            DRAG.store(if chrome { 1 } else { 2 }, Ordering::Relaxed);
            if chrome && show {
                // The page may hold the keyboard: a click on the chrome takes it back.
                // SAFETY: our own window.
                let _ = unsafe { SetFocus(Some(hwnd)) };
            }
        }
        WM_LBUTTONUP => DRAG.store(0, Ordering::Relaxed),
        _ => {}
    }
    if show && !chrome {
        // A drag that starts on the page keeps the pointer outside it.
        // SAFETY: our own window.
        unsafe {
            if msg == WM_LBUTTONDOWN {
                SetCapture(hwnd);
            } else if msg == WM_LBUTTONUP {
                let _ = ReleaseCapture();
            }
        }
    }
    let was_page = OVER_PAGE.swap(!chrome, Ordering::Relaxed);
    if chrome {
        if was_page {
            // SAFETY: a live controller; a leave has no point.
            let _ = unsafe {
                controller.SendMouseInput(
                    COREWEBVIEW2_MOUSE_EVENT_KIND(WM_MOUSELEAVE as i32),
                    COREWEBVIEW2_MOUSE_EVENT_VIRTUAL_KEYS(0),
                    0,
                    POINT::default(),
                )
            };
        }
        return pass();
    }
    if !was_page {
        app()
            .window()
            .dispatch_event(slint::platform::WindowEvent::PointerExited);
    }
    let data = match msg {
        WM_MOUSEWHEEL | WM_MOUSEHWHEEL => ((wparam.0 >> 16) & 0xffff) as i16 as i32 as u32,
        WM_XBUTTONDOWN | WM_XBUTTONUP | WM_XBUTTONDBLCLK => ((wparam.0 >> 16) & 0xffff) as u32,
        _ => 0,
    };
    let local = POINT {
        x: point.x - page.left,
        y: point.y - page.top,
    };
    // SAFETY: a live controller; the kinds and key flags are the window messages' own values.
    let _ = unsafe {
        controller.SendMouseInput(
            COREWEBVIEW2_MOUSE_EVENT_KIND(msg as i32),
            COREWEBVIEW2_MOUSE_EVENT_VIRTUAL_KEYS((wparam.0 & 0xffff) as i32),
            data,
            local,
        )
    };
    LRESULT(0)
}

// ---------------------------------------------------------------- start of the page and of the tree

fn start_web(hwnd: HWND, data: &Path) {
    let options: ICoreWebView2EnvironmentOptions = CoreWebView2EnvironmentOptions::default().into();
    let folder = HSTRING::from(data.as_os_str());
    let controller_done = CreateCoreWebView2CompositionControllerCompletedHandler::create(
        Box::new(move |result, composition| {
            result?;
            let composition = composition.expect("composition controller");
            let controller: ICoreWebView2Controller = composition.cast()?;
            let message = WebMessageReceivedEventHandler::create(Box::new(|_, args| {
                if let Some(args) = args {
                    let mut text = PWSTR::null();
                    // SAFETY: the engine gives a string that we free.
                    unsafe {
                        args.TryGetWebMessageAsString(&mut text)?;
                        let name = text.to_string().unwrap_or_default();
                        CoTaskMemFree(Some(text.0.cast()));
                        key(&name);
                    }
                }
                Ok(())
            }));
            // SAFETY: live objects on their own thread.
            let view = unsafe {
                let visual = state(|s| s.web_visual.clone());
                composition.SetRootVisualTarget(&visual)?;
                let c3: ICoreWebView2Controller3 = controller.cast()?;
                c3.SetShouldDetectMonitorScaleChanges(false)?;
                c3.SetBoundsMode(COREWEBVIEW2_BOUNDS_MODE_USE_RAW_PIXELS)?;
                controller.SetIsVisible(true)?;
                let view = controller.CoreWebView2()?;
                let mut token = 0i64;
                view.add_WebMessageReceived(&message, &mut token)?;
                view.NavigateToString(&HSTRING::from(PAGE))?;
                view
            };
            state(|s| {
                s.web = Some(Web {
                    controller,
                    composition,
                    view,
                });
                place(s);
            });
            Ok(())
        }),
    );
    let environment_done = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(
        move |result, environment| {
            result?;
            let environment: ICoreWebView2Environment3 =
                environment.expect("environment").cast()?;
            // SAFETY: our window.
            unsafe { environment.CreateCoreWebView2CompositionController(hwnd, &controller_done) }?;
            Ok(())
        },
    ));
    // SAFETY: the folder and options outlive the call.
    unsafe {
        CreateCoreWebView2EnvironmentWithOptions(
            PCWSTR::null(),
            PCWSTR(folder.as_ptr()),
            &options,
            &environment_done,
        )
    }
    .expect("environment");
}

/// The composition tree and the D3D11 side on winit's window, and our procedure in front of winit's.
fn setup(hwnd: HWND, size: (u32, u32), scale: f32) {
    let compositor = Compositor::new().expect("compositor");
    // SAFETY: the window winit made.
    let target = unsafe {
        compositor
            .cast::<ICompositorDesktopInterop>()
            .and_then(|i| i.CreateDesktopWindowTarget(hwnd, true))
    }
    .expect("window target");
    let base = compositor.CreateContainerVisual().expect("base");
    target.SetRoot(&base).expect("root");
    let web_visual = compositor.CreateContainerVisual().expect("web visual");
    base.Children()
        .and_then(|c| c.InsertAtTop(&web_visual))
        .expect("insert");
    let gpu = Gpu::new(size.0, size.1).expect("gpu");
    println!("adapter: {}", gpu.adapter);
    let glass = compositor.CreateSpriteVisual().expect("glass visual");
    // SAFETY: the swapchain belongs to the device made just above.
    let surface = unsafe {
        compositor
            .cast::<ICompositorInterop>()
            .and_then(|i| i.CreateCompositionSurfaceForSwapChain(&gpu.swapchain))
    }
    .expect("surface");
    glass
        .SetBrush(
            &compositor
                .CreateSurfaceBrushWithSurface(&surface)
                .expect("brush"),
        )
        .expect("brush");
    base.Children()
        .and_then(|c| c.InsertAtTop(&glass))
        .expect("insert");
    // SAFETY: wraps our D3D11 device for the capture API.
    let winrt: IDirect3DDevice = unsafe {
        CreateDirect3D11DeviceFromDXGIDevice(&gpu.device.cast::<IDXGIDevice>().expect("dxgi"))
            .and_then(|d| d.cast())
    }
    .expect("winrt device");
    let state = State {
        hwnd,
        gpu,
        winrt,
        _target: target,
        web_visual,
        glass,
        base,
        web: None,
        scale,
        look: Look {
            preset: 0,
            bend: 1.0,
            front: 0,
        },
        desk: None,
        origin: (0, 0),
        monitor: HMONITOR::default(),
        capture: None,
        at: None,
        marker: false,
        status_due: false,
    };
    place(&state);
    app().set_status(status(state.look).into());
    STATE.with(|s| *s.borrow_mut() = Some(state));
    // SAFETY: our own window. Windows 11 must not add its own round corners or border around ours.
    unsafe {
        let corner = DWMWCP_DONOTROUND;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            (&raw const corner).cast(),
            size_of_val(&corner) as u32,
        );
        let none = 0xFFFF_FFFEu32;
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_BORDER_COLOR, (&raw const none).cast(), 4);
        if !SHOW.load(Ordering::Relaxed) {
            // Unfocusable and off the taskbar, the styles the app's `--e2e` window gets.
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
            let ex = (ex | WS_EX_NOACTIVATE.0 | WS_EX_TOOLWINDOW.0) & !WS_EX_APPWINDOW.0;
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex as isize);
        }
        OLD_PROC.store(GetWindowLongPtrW(hwnd, GWLP_WNDPROC), Ordering::Relaxed);
        SetWindowLongPtrW(hwnd, GWLP_WNDPROC, route as *const () as isize);
    }
}

/// Puts the window in the middle of its monitor's work area, no larger than it.
fn center(hwnd: HWND) {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let mut r = RECT::default();
    // SAFETY: our own window and sized structures.
    unsafe {
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        if !GetMonitorInfoW(monitor, &mut info).as_bool() || GetWindowRect(hwnd, &mut r).is_err() {
            return;
        }
        let work = info.rcWork;
        let w = (r.right - r.left).min(work.right - work.left);
        let h = (r.bottom - r.top).min(work.bottom - work.top);
        let _ = SetWindowPos(
            hwnd,
            None,
            work.left + (work.right - work.left - w) / 2,
            work.top + (work.bottom - work.top - h) / 2,
            w,
            h,
            SWP_NOZORDER,
        );
    }
}

/// Leaves our window out of screen captures, and reads it back.
fn exclude(hwnd: HWND) -> bool {
    // SAFETY: our own window.
    unsafe {
        let set = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
        let mut now = 0u32;
        let read = GetWindowDisplayAffinity(hwnd, &mut now);
        println!("left out of capture: set {set:?}, affinity now {now:#x}");
        set.is_ok() && read.is_ok() && now == WDA_EXCLUDEFROMCAPTURE.0
    }
}

// ---------------------------------------------------------------- the driver thread

fn ui<R: Send + 'static>(f: impl FnOnce() -> R + Send + 'static) -> R {
    let (tx, rx) = mpsc::channel();
    slint::invoke_from_event_loop(move || {
        let _ = tx.send(f());
    })
    .expect("event loop");
    rx.recv_timeout(Duration::from_secs(60)).expect("ui thread")
}

fn sleep(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

fn ask(script: &'static str) -> String {
    let (tx, rx) = mpsc::channel();
    ui(move || {
        let view = state(|s| s.web.as_ref().expect("web").view.clone());
        let handler = ExecuteScriptCompletedHandler::create(Box::new(move |result, value| {
            result?;
            let _ = tx.send(value);
            Ok(())
        }));
        // SAFETY: live view.
        unsafe { view.ExecuteScript(&HSTRING::from(script), &handler) }.expect("script");
    });
    rx.recv_timeout(Duration::from_secs(20)).expect("script")
}

/// Windows sends no paint message to a window that is off every screen, so the offscreen runs send one.
fn paint(hwnd: isize) {
    // SAFETY: a message to our own window.
    unsafe { SendMessageW(HWND(hwnd as *mut _), WM_PAINT, None, None) };
    // SAFETY: a plain query.
    if unsafe { GetForegroundWindow() }.0 as isize == hwnd {
        eprintln!("our offscreen window became the foreground window: ending the run");
        std::process::exit(4);
    }
}

fn settle(hwnd: isize) {
    for _ in 0..4 {
        paint(hwnd);
        sleep(60);
    }
}

fn post(hwnd: isize, msg: u32, wparam: usize, lparam: isize) {
    // SAFETY: a message to our own window; no system input is made.
    unsafe {
        PostMessageW(
            Some(HWND(hwnd as *mut _)),
            msg,
            WPARAM(wparam),
            LPARAM(lparam),
        )
    }
    .expect("post");
    sleep(60);
    paint(hwnd);
    sleep(60);
}

fn point(x: f32, y: f32) -> isize {
    (((y as i32) << 16) | (x as i32 & 0xffff)) as isize
}

fn click(hwnd: isize, x: f32, y: f32) {
    post(hwnd, WM_MOUSEMOVE, 0, point(x - 1.0, y));
    post(hwnd, WM_MOUSEMOVE, 0, point(x, y));
    post(hwnd, WM_LBUTTONDOWN, 1, point(x, y));
    post(hwnd, WM_LBUTTONUP, 0, point(x, y));
}

fn save(path: &Path, w: u32, h: u32, rgba: &[u8]) {
    let file = std::fs::File::create(path).expect("png file");
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()
        .and_then(|mut wr| wr.write_image_data(rgba))
        .expect("png");
}

/// The page as its visual holds it (RGBA), by a capture of that visual alone.
fn page_picture() -> (u32, u32, Vec<u8>) {
    let capture = ui(|| {
        state(|s| {
            let visual: Visual = s.web_visual.cast().expect("visual");
            let item = GraphicsCaptureItem::CreateFromVisual(&visual).expect("item");
            Capture::new(&s.winrt, &item, || {}, false).expect("capture")
        })
    });
    // The capture types may move between threads; the frame is read on the UI thread, which owns the context.
    let capture = std::sync::Arc::new(capture);
    for _ in 0..100 {
        sleep(30);
        let c = capture.clone();
        let got = ui(move || {
            state(|s| {
                let (frame, texture) = c.newest()?;
                let px = read_back(&s.gpu.device, &s.gpu.context, &texture).expect("read");
                let _ = frame.Close();
                Some(px)
            })
        });
        if let Some(px) = got {
            return px;
        }
    }
    println!("no picture of the page: it is left grey");
    (1, 1, vec![128, 128, 128, 255])
}

/// What the screen would show: the desk, the page over it, our premultiplied picture over both, added as DWM does.
/// Saves the whole desk with the window on it.
fn shot(out: &Path, name: &str) {
    let page = page_picture();
    let (w, h, px, rect, ms) = ui(move || {
        state(|s| {
            let list = shapes(s.gpu.size(), s.scale, s.look);
            refresh(s, true);
            let (over, _) = s.gpu.overlay_and_backdrop(&list).expect("overlay");
            let (desk, _) = s.desk.as_ref().expect("desk");
            let (dw, dh, mut out) = read_back(&s.gpu.device, &s.gpu.context, desk).expect("read");
            let (wx, wy) = position(s);
            let size = s.gpu.size();
            let rect = page_rect(size, s.scale);
            for y in 0..size.1 as i32 {
                for x in 0..size.0 as i32 {
                    let (tx, ty) = (wx + x, wy + y);
                    if tx < 0 || ty < 0 || tx >= dw as i32 || ty >= dh as i32 {
                        continue;
                    }
                    let to = ((ty as u32 * dw + tx as u32) * 4) as usize;
                    let (px, py) = (x - rect.left, y - rect.top);
                    if px >= 0 && py >= 0 && px < page.0 as i32 && py < page.1 as i32 {
                        let from = ((py as u32 * page.0 + px as u32) * 4) as usize;
                        out[to..to + 3].copy_from_slice(&page.2[from..from + 3]);
                    }
                    let t = &over[((y as u32 * size.0 + x as u32) * 4) as usize..][..4];
                    for k in 0..3 {
                        let under = (out[to + k] as u32 * (255 - t[3] as u32) + 127) / 255;
                        out[to + k] = (t[k] as u32 + under).min(255) as u8;
                    }
                    out[to + 3] = 255;
                }
            }
            (dw, dh, out, (wx, wy, size), s.gpu.gpu_ms.clone())
        })
    });
    save(&out.join(format!("{name}.png")), w, h, &px);
    println!(
        "saved {name}.png ({w} x {h}), window at {},{} size {:?}, GPU ms so far: {}",
        rect.0,
        rect.1,
        rect.2,
        stats(&ms)
    );
}

fn stats(values: &[f64]) -> String {
    if values.is_empty() {
        return "none".into();
    }
    let mut v = values.to_vec();
    v.sort_by(f64::total_cmp);
    let at = |q: f64| v[((v.len() - 1) as f64 * q) as usize];
    format!("median {:.3}, p95 {:.3} (n={})", at(0.5), at(0.95), v.len())
}

/// CPU time of this process (not the engine's), in seconds.
fn cpu_seconds() -> f64 {
    let (mut a, mut b, mut k, mut u) = Default::default();
    // SAFETY: four out structures for our own process.
    let _ = unsafe { GetProcessTimes(GetCurrentProcess(), &mut a, &mut b, &mut k, &mut u) };
    let t = |f: FILETIME| (((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64) as f64 / 1e7;
    t(k) + t(u)
}

/// Runs `body` for `secs` and prints what happened per second.
fn phase(name: &str, secs: u64, mut body: impl FnMut()) {
    use std::io::Write;
    println!("PHASE {name} start {}", std::process::id());
    let _ = std::io::stdout().flush();
    ui(|| state(|s| s.gpu.gpu_ms.clear()));
    let counters = || {
        (
            FRAMES.load(Ordering::Relaxed),
            REDRAWS.load(Ordering::Relaxed),
            SKIPPED.load(Ordering::Relaxed),
        )
    };
    let (before, cpu, start) = (counters(), cpu_seconds(), Instant::now());
    while start.elapsed() < Duration::from_secs(secs) {
        body();
    }
    let t = start.elapsed().as_secs_f64();
    let after = counters();
    let gpu = ui(|| state(|s| s.gpu.gpu_ms.clone()));
    println!(
        "PHASE {name} end: capture frames {:.1}/s, redraws {:.1}/s, unchanged {:.1}/s, CPU of the app {:.1} % of a \
         core, GPU ms per redraw {}",
        (after.0 - before.0) as f64 / t,
        (after.1 - before.1) as f64 / t,
        (after.2 - before.2) as f64 / t,
        (cpu_seconds() - cpu) / t * 100.0,
        stats(&gpu)
    );
    let _ = std::io::stdout().flush();
}

/// Moves the pretended window back and forth, as a drag does.
fn drag_step(i: u64, base: (i32, i32)) {
    let dx = ((i as f32 / 40.0).sin() * 90.0) as i32;
    ui(move || {
        state(|s| {
            s.at = Some((base.0 + dx, base.1));
            refresh(s, false);
        })
    });
    sleep(7);
}

fn run(mode: &str, hwnd: isize, out: &Path, at: Option<(i32, i32)>) {
    // Nothing of the desktop is read unless our window can be left out of it.
    let excluded = ui(move || exclude(HWND(hwnd as *mut _)));
    match mode {
        "shots" => {
            ui(|| state(use_synthetic));
            settle(hwnd);
            for (k, name) in [("1", "clear"), ("2", "medium"), ("3", "frosted")] {
                ui(move || key(k));
                settle(hwnd);
                shot(out, name);
            }
            ui(|| {
                key("1");
                for _ in 0..4 {
                    key("+");
                }
            });
            settle(hwnd);
            shot(out, "clear-bend-200");
            ui(|| {
                for _ in 0..4 {
                    key("-");
                }
            });
            // A new size, as a resize by the edge gives.
            let (w, h) = ui(|| state(|s| s.gpu.size()));
            ui(move || {
                // SAFETY: our own window; it stays off screen and inactive.
                let _ = unsafe {
                    SetWindowPos(
                        HWND(hwnd as *mut _),
                        None,
                        -32000,
                        -32000,
                        w as i32 * 3 / 4,
                        h as i32 * 4 / 5,
                        SWP_NOACTIVATE | SWP_NOZORDER,
                    )
                };
            });
            settle(hwnd);
            sleep(300);
            println!(
                "after a resize: glass is {:?}",
                ui(|| state(|s| s.gpu.size()))
            );
            shot(out, "resized");
        }
        "input" => {
            ui(|| state(use_synthetic));
            settle(hwnd);
            sleep(1000);
            let (scale, page) = ui(|| state(|s| (s.scale, page_rect(s.gpu.size(), s.scale))));
            let v = |x: f32| x * scale;
            click(hwnd, v(M + 60.0), v(M + 60.0 + 2.0 * 42.0 + 18.0));
            println!(
                "click on tab row 3: front {}, clicks {}",
                ui(|| app().get_front()),
                ui(|| app().get_clicks())
            );
            // The page's button: find it in the page, then click there.
            let mut at = String::new();
            for _ in 0..50 {
                at = ask("window.seen ? (()=>{const r=b.getBoundingClientRect();return [r.x+r.width/2,r.y+r.height/2,devicePixelRatio]})() : null");
                if at.starts_with('[') {
                    break;
                }
                sleep(100);
            }
            let n: Vec<f32> = at
                .trim_matches(['[', ']'])
                .split(',')
                .filter_map(|n| n.parse().ok())
                .collect();
            click(
                hwnd,
                page.left as f32 + n[0] * n[2],
                page.top as f32 + n[1] * n[2],
            );
            sleep(300);
            println!(
                "click on the page's button (at CSS {at}): page counted {}",
                ask("seen.clicks")
            );
            for vk in [0x33usize, 0xBB, 0xBB] {
                post(hwnd, WM_KEYDOWN, vk, 1);
            }
            println!(
                "after keys 3 + +: {}",
                ui(|| app().get_status().to_string())
            );
            let hits = ui(move || {
                let h = HWND(hwnd as *mut _);
                let mut r = RECT::default();
                // SAFETY: our own window.
                let _ = unsafe { GetWindowRect(h, &mut r) };
                let hit = |x: i32, y: i32| {
                    // SAFETY: our own window.
                    unsafe {
                        SendMessageW(
                            h,
                            WM_NCHITTEST,
                            None,
                            Some(LPARAM(point(x as f32, y as f32))),
                        )
                    }
                    .0
                };
                (
                    hit(r.left + 4, (r.top + r.bottom) / 2),
                    hit(r.right - 4, r.bottom - 4),
                    hit((r.left + r.right) / 2, (r.top + r.bottom) / 2),
                )
            });
            println!(
                "hit test: left edge {}, bottom right {}, middle {} (10, 17, 1 expected)",
                hits.0, hits.1, hits.2
            );
            settle(hwnd);
            shot(out, "after-input");
            post(hwnd, WM_KEYDOWN, 0x1B, 1);
            println!("Esc sent: the loop should end now");
        }
        "live" | "perf" => {
            if !excluded {
                println!("our window cannot be left out of the capture: the desktop is not read");
                return;
            }
            let base = at.unwrap_or((200, 150));
            if mode == "perf" {
                ui(|| state(use_synthetic));
                settle(hwnd);
                sleep(1000);
                let synthetic_at = ui(|| state(|s| s.at.expect("at")));
                phase("idle-still-picture", 8, || sleep(200));
                let mut i = 0;
                phase("drag-still-picture", 8, || {
                    i += 1;
                    drag_step(i, synthetic_at);
                });
            }
            ui(move || {
                state(|s| {
                    s.at = Some(base);
                    if let Err(e) = start_capture(s) {
                        println!("monitor capture failed: {e}");
                    }
                })
            });
            sleep(1500);
            settle(hwnd);
            println!(
                "after 1.5 s: {} frames, {} redraws",
                FRAMES.load(Ordering::Relaxed),
                REDRAWS.load(Ordering::Relaxed)
            );
            if mode == "perf" {
                phase("live-desktop-window-still", 12, || sleep(200));
                let mut i = 0;
                phase("live-desktop-drag", 8, || {
                    i += 1;
                    drag_step(i, base);
                });
            } else {
                // The person's desktop is in these: they stay in the folder given (a scratch folder).
                let line = ui(|| {
                    state(|s| {
                        let Some((desk, _)) = s.desk.as_ref() else {
                            return "no desk".to_string();
                        };
                        let (w, h, px) =
                            read_back(&s.gpu.device, &s.gpu.context, desk).expect("read");
                        let mut colours = std::collections::HashSet::new();
                        for p in px.as_chunks::<4>().0.iter().step_by(97) {
                            colours.insert([p[0], p[1], p[2]]);
                        }
                        format!(
                            "captured frame {w} x {h}, {} different colours in a sample",
                            colours.len()
                        )
                    })
                });
                println!("{line}");
                let desk = ui(|| {
                    state(|s| {
                        let (desk, _) = s.desk.as_ref().expect("desk");
                        read_back(&s.gpu.device, &s.gpu.context, desk).expect("read")
                    })
                });
                save(
                    &out.join("private-desktop-frame.png"),
                    desk.0,
                    desk.1,
                    &desk.2,
                );
                shot(out, "private-desktop-glass");
            }
        }
        // The demo's own start, without showing anything: it checks that the path runs (not the exclusion itself,
        // which a window on no monitor passes by itself).
        "selfcheck" => {
            if excluded {
                start_desktop(Some(at.unwrap_or((200, 150))));
                sleep(1500);
                println!(
                    "frames {}, redraws {}, marker still waiting: {}",
                    FRAMES.load(Ordering::Relaxed),
                    REDRAWS.load(Ordering::Relaxed),
                    ui(|| state(|s| s.marker))
                );
            }
        }
        _ => println!("unknown mode"),
    }
}

/// Shows the window with a marker over a plain picture, then starts the capture: the first captured frame tests
/// that our window is left out of it. `at` is the pretended place of an offscreen run.
fn start_desktop(at: Option<(i32, i32)>) {
    ui(|| {
        state(|s| {
            use_synthetic(s);
            s.marker = true;
            upload_marker(s);
            refresh(s, true);
        })
    });
    sleep(600);
    ui(move || {
        state(|s| {
            s.at = at;
            if let Err(e) = start_capture(s) {
                println!("monitor capture failed: {e}. A made-up desktop is shown.");
                s.marker = false;
                use_synthetic(s);
                refresh(s, true);
            }
        })
    });
}

/// The demo on screen: capture the desktop, or say why not.
fn run_show(hwnd: isize) {
    ui(move || center(HWND(hwnd as *mut _)));
    sleep(300);
    let ok = ui(move || exclude(HWND(hwnd as *mut _)));
    if !ok {
        println!("this window cannot be left out of the capture: the desktop behind is NOT shown, a made-up one is");
        ui(|| {
            state(|s| {
                use_synthetic(s);
                refresh(s, true);
            })
        });
        return;
    }
    start_desktop(None);
    // Every two seconds: what the demo costs.
    let (mut frames, mut redraws, mut cpu) = (0, 0, cpu_seconds());
    loop {
        sleep(2000);
        let now = (
            FRAMES.load(Ordering::Relaxed),
            REDRAWS.load(Ordering::Relaxed),
            cpu_seconds(),
        );
        println!(
            "capture {:>5.1} frames/s, redraws {:>5.1}/s, CPU {:>4.1} % of a core",
            (now.0 - frames) as f64 / 2.0,
            (now.1 - redraws) as f64 / 2.0,
            (now.2 - cpu) / 2.0 * 100.0
        );
        (frames, redraws, cpu) = now;
    }
}

// ---------------------------------------------------------------- start

struct Args {
    show: bool,
    mode: String,
    out: PathBuf,
    data: PathBuf,
    scale: f32,
    at: Option<(i32, i32)>,
}

fn args() -> Args {
    let mut a = Args {
        show: false,
        mode: String::new(),
        out: PathBuf::new(),
        data: std::env::temp_dir().join("flare-glass-demo"),
        scale: 1.0,
        at: None,
    };
    let mut it = std::env::args().skip(1);
    while let Some(flag) = it.next() {
        if flag == "--show" {
            a.show = true;
            continue;
        }
        let value = it.next().expect("a flag without a value");
        match flag.as_str() {
            "--mode" => a.mode = value,
            "--out" => a.out = value.into(),
            "--user-data-dir" => a.data = value.into(),
            "--scale" => a.scale = value.parse().expect("--scale"),
            "--at" => {
                let (x, y) = value.split_once(',').expect("--at x,y");
                a.at = Some((x.parse().expect("x"), y.parse().expect("y")));
            }
            _ => panic!("unknown flag {flag}"),
        }
    }
    if !a.show && (a.mode.is_empty() || a.out.as_os_str().is_empty()) {
        eprintln!("desk-glass --show  (the demo on screen)\ndesk-glass --mode shots|input|live|perf|selfcheck --out <folder>  (offscreen)");
        std::process::exit(2);
    }
    a
}

/// Everything of this run ends with it.
fn make_job() -> Result<HANDLE> {
    // SAFETY: an unnamed job holding only this process and, by inheritance, the engine it starts.
    unsafe {
        let job = CreateJobObjectW(None, None)?;
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            (&raw const limits).cast(),
            size_of_val(&limits) as u32,
        )?;
        AssignProcessToJobObject(job, GetCurrentProcess())?;
        Ok(job)
    }
}

/// A tab's icon drawn at its exact device size.
fn icon(px: u32, rgb: [u8; 3]) -> slint::Image {
    let mut buf = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(px, px);
    let c = (px as f32 - 1.0) / 2.0;
    for (i, p) in buf.make_mut_slice().iter_mut().enumerate() {
        let (x, y) = ((i as u32 % px) as f32 - c, (i as u32 / px) as f32 - c);
        let d = (x * x + y * y).sqrt();
        let a = (c + 0.5 - d).clamp(0.0, 1.0);
        let dot = (c * 0.4 + 0.5 - d).clamp(0.0, 1.0);
        let mix = |v: u8| (v as f32 + (255.0 - v as f32) * dot) as u8;
        *p = slint::Rgba8Pixel::new(mix(rgb[0]), mix(rgb[1]), mix(rgb[2]), (a * 255.0) as u8);
    }
    slint::Image::from_rgba8(buf)
}

fn main() {
    let a = args();
    let show = a.show;
    SHOW.store(show, Ordering::Relaxed);
    if !show {
        std::fs::create_dir_all(&a.out).expect("out");
        // Read by the winit backend when it makes the window.
        std::env::set_var("SLINT_SCALE_FACTOR", a.scale.to_string());
        std::thread::spawn(|| {
            sleep(180_000);
            eprintln!("watchdog: ending");
            std::process::exit(3);
        });
    }
    let _job = make_job().expect("job");
    // SAFETY: process and thread start-up calls, once each.
    let _queue = unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        CoInitializeEx(None, COINIT_APARTMENTTHREADED)
            .ok()
            .expect("com");
        CreateDispatcherQueueController(DispatcherQueueOptions {
            dwSize: size_of::<DispatcherQueueOptions>() as u32,
            threadType: DQTYPE_THREAD_CURRENT,
            apartmentType: DQTAT_COM_STA,
        })
        .expect("dispatcher queue")
    };
    slint::BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name("software".into())
        .with_winit_window_attributes_hook(move |attributes| {
            use slint::winit_030::winit::dpi::{LogicalSize, PhysicalPosition};
            use slint::winit_030::winit::platform::windows::WindowAttributesExtWindows;
            let attributes = attributes
                .with_no_redirection_bitmap(true)
                .with_min_inner_size(LogicalSize::new(720.0, 480.0))
                .with_title("Flare glass demo");
            if show {
                attributes
            } else {
                attributes
                    .with_active(false)
                    .with_skip_taskbar(true)
                    .with_position(PhysicalPosition::new(-32000, -32000))
            }
        })
        .select()
        .expect("backend");
    set_chrome_sink(sink);
    let chrome = DeskChrome::new().expect("ui");
    // Icons at twice the size: sharp enough at every scale for round dots.
    chrome.set_icons(slint::ModelRc::new(slint::VecModel::from(
        [
            [255, 122, 40],
            [61, 107, 255],
            [31, 214, 122],
            [255, 45, 120],
            [170, 120, 255],
        ]
        .map(|c| icon((16.0 * if show { 2.0 } else { a.scale }).round() as u32, c))
        .to_vec(),
    )));
    chrome.on_select(|i| {
        // The raised glass piece follows the front tab. The state is free: this is a Slint input callback.
        try_state(|s| {
            s.look.front = i as usize;
            refresh(s, true);
        });
    });
    let weak = chrome.as_weak();
    chrome.on_drag(move || {
        if let (true, Some(c)) = (SHOW.load(Ordering::Relaxed), weak.upgrade()) {
            c.window().with_winit_window(|w| {
                let _ = w.drag_window();
            });
        }
    });
    let weak = chrome.as_weak();
    chrome.on_minimise(move || {
        if let (true, Some(c)) = (SHOW.load(Ordering::Relaxed), weak.upgrade()) {
            c.window().set_minimized(true);
        }
    });
    chrome.on_quit(|| {
        let _ = slint::quit_event_loop();
    });
    chrome.window().on_close_requested(|| {
        let _ = slint::quit_event_loop();
        slint::CloseRequestResponse::HideWindow
    });
    if !show {
        chrome.window().set_size(slint::PhysicalSize::new(
            (1280.0 * a.scale) as u32,
            (820.0 * a.scale) as u32,
        ));
    }
    APP.with(|c| *c.borrow_mut() = Some(chrome.as_weak()));
    chrome.show().expect("show");

    let (mode, out, data, at) = (a.mode.clone(), a.out.clone(), a.data.clone(), a.at);
    let _driver = std::thread::spawn(move || {
        let done = std::panic::catch_unwind(move || {
            let hwnd = loop {
                sleep(50);
                let found = ui(|| {
                    app()
                        .window()
                        .with_winit_window(|w| {
                            use slint::winit_030::winit::raw_window_handle::{
                                HasWindowHandle, RawWindowHandle,
                            };
                            match w.window_handle().ok()?.as_raw() {
                                RawWindowHandle::Win32(h) => Some(h.hwnd.get()),
                                _ => None,
                            }
                        })
                        .flatten()
                });
                if let Some(h) = found {
                    break h;
                }
            };
            ui(move || {
                let h = HWND(hwnd as *mut _);
                let window = app().window().size();
                setup(
                    h,
                    (window.width, window.height),
                    app().window().scale_factor(),
                );
                start_web(h, &data);
                force_full_chrome();
                app().window().request_redraw();
            });
            for _ in 0..100 {
                if !show {
                    paint(hwnd);
                }
                sleep(100);
                if ui(|| state(|s| s.web.is_some())) {
                    break;
                }
            }
            sleep(500);
            println!(
                "window {:?}, scale {}",
                ui(|| state(|s| s.gpu.size())),
                ui(|| state(|s| s.scale))
            );
            if show {
                run_show(hwnd);
            } else {
                run(&mode, hwnd, &out, at);
            }
        });
        // The demo stays until Esc; an offscreen run ends here.
        if !show || done.is_err() {
            let _ = slint::invoke_from_event_loop(|| {
                let _ = slint::quit_event_loop();
            });
        }
        if done.is_err() {
            std::process::exit(1);
        }
    });
    slint::run_event_loop_until_quit().expect("loop");
    // Close the capture and the engine before the process ends.
    STATE.with(|s| {
        if let Some(s) = s.borrow_mut().as_mut() {
            s.capture = None;
            if let Some(web) = &s.web {
                // SAFETY: closing our own engine.
                let _ = unsafe { web.controller.Close() };
            }
        }
    });
}
