//! The gate of the move to real glass: can the app's own chrome (Slint 1.18.1, software renderer, winit backend) be
//! drawn sharp above the GPU glass, with input going to the right layer?
//!
//! One winit window (made by Slint, no redirection bitmap), one composition tree:
//!   root
//!     web    <- the WebView2 (composition hosting); this visual alone is captured
//!     glass  <- our swapchain: the glass shapes, then the chrome texture 1:1 on top
//! The chrome pixels come from `chrome-sink.patch`: the backend's software renderer draws into a premultiplied
//! buffer of ours instead of presenting with softbuffer.
//!
//! Never shows anything: the window is born at (-32000, -32000), inactive, off the taskbar. All input is messages
//! posted to our own window.
//!
//! `chrome-proof --mode run|cost --out <dir> --user-data-dir <dir> [--scale 1.5]`

#[allow(dead_code)]
#[path = "../gpu.rs"]
mod gpu;

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use gpu::{chrome_texture, Gpu, Shape};
use i_slint_backend_winit::{force_full_chrome, set_chrome_sink, ChromeFrame};
use slint::winit_030::WinitWindowAccessor;
use slint::ComponentHandle;
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::*;
use windows::core::{Interface, Result, HSTRING, PCWSTR};
use windows::Foundation::TypedEventHandler;
use windows::Graphics::Capture::{
    Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession,
};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::System::JobObjects::*;
use windows::Win32::System::Threading::*;
use windows::Win32::System::WinRT::Composition::{ICompositorDesktopInterop, ICompositorInterop};
use windows::Win32::System::WinRT::Direct3D11::{
    CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
};
use windows::Win32::System::WinRT::{
    CreateDispatcherQueueController, DispatcherQueueOptions, DQTAT_COM_STA, DQTYPE_THREAD_CURRENT,
};
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::{Compositor, ContainerVisual, Visual};
use windows_numerics::Vector2;

slint::include_modules!();

const PAGE: &str = include_str!("../page.html");
const FLAT_PAGE: &str = "<!doctype html><body style='margin:0;background:#406080'></body>";
const WM_MOUSELEAVE: u32 = 0x02A3;
/// Our own leave message carries this; a real one (the person's pointer is elsewhere) is dropped.
const MARK: usize = 0x6d61726b;

// ---------------------------------------------------------------- layout, in logical pixels (as ui/chrome.slint)

/// The parts that are the app's: input there goes to Slint.
fn chrome_rects(h: f32) -> [[f32; 4]; 2] {
    [[16.0, 16.0, 270.0, h - 32.0], [440.0, 24.0, 620.0, 68.0]]
}

/// Glass under the chrome, and two bare pieces over the page to show the refraction.
fn shapes(h: f32, scale: f32) -> Vec<Shape> {
    let glass = |r: [f32; 4], radius: f32, bezel: f32, thick: f32, frost: f32, tint: f32| Shape {
        rect: [r[0] * scale, r[1] * scale, r[2] * scale, r[3] * scale],
        lens: [radius * scale, bezel * scale, thick * scale, 1.5],
        look: [0.09, frost, 1.35, tint],
        tint: [0.09, 0.10, 0.14, 12.0 * scale],
        screen: [0.0, 0.0, 0.0, 0.34],
    };
    let [side, pill] = chrome_rects(h);
    vec![
        glass(side, 34.0, 40.0, 30.0, 0.94, 0.42),
        glass(pill, 34.0, 26.0, 20.0, 0.80, 0.38),
        glass([1040.0, 300.0, 190.0, 190.0], 95.0, 66.0, 46.0, 0.0, 0.0),
        glass([380.0, 660.0, 420.0, 104.0], 52.0, 34.0, 30.0, 0.0, 0.0),
    ]
}

// ---------------------------------------------------------------- state of the UI thread

struct Capture {
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
}

impl Capture {
    fn new(
        device: &IDirect3DDevice,
        visual: &Visual,
        arrived: impl Fn() + Send + 'static,
    ) -> Result<Self> {
        let item = GraphicsCaptureItem::CreateFromVisual(visual)?;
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
        let session = pool.CreateCaptureSession(&item)?;
        session.SetMinUpdateInterval(windows::Foundation::TimeSpan { Duration: 10_000 })?;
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

struct Web {
    controller: ICoreWebView2Controller,
    composition: ICoreWebView2CompositionController,
    view: ICoreWebView2,
}

/// One frame the sink got.
#[derive(Clone, Copy)]
struct Drawn {
    full: bool,
    dirty: (u32, u32, u32, u32),
    render_us: f64,
}

struct State {
    gpu: Gpu,
    winrt: IDirect3DDevice,
    _target: DesktopWindowTarget,
    root: ContainerVisual,
    web_visual: ContainerVisual,
    web: Option<Web>,
    page: Option<Capture>,
    grab: Option<Capture>,
    shapes: Vec<Shape>,
    /// The last chrome buffer (premultiplied RGBA).
    chrome: Vec<u8>,
    drawn: Vec<Drawn>,
    page_frames: u64,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
    static APP: RefCell<Option<slint::Weak<Chrome>>> = const { RefCell::new(None) };
}

fn state<R>(f: impl FnOnce(&mut State) -> R) -> R {
    STATE.with(|s| f(s.borrow_mut().as_mut().expect("state")))
}

fn app() -> Chrome {
    APP.with(|a| a.borrow().as_ref().and_then(|w| w.upgrade()))
        .expect("app")
}

// ---------------------------------------------------------------- input routing

static OLD_PROC: AtomicIsize = AtomicIsize::new(0);
static CAPTURED: AtomicIsize = AtomicIsize::new(0);
static BLENDED: AtomicIsize = AtomicIsize::new(0);

/// Ends the run if our window is ever the foreground one (it must never be: the person is at the PC).
fn guard_foreground(hwnd: isize, step: &str) {
    // SAFETY: a plain query.
    if unsafe { GetForegroundWindow() }.0 as isize == hwnd {
        eprintln!("our window became the foreground window at {step}: ending the run");
        std::process::exit(4);
    }
}
/// Device pixels per logical pixel, and the logical height, for the hit test.
static SCALE: std::sync::OnceLock<(f32, f32)> = std::sync::OnceLock::new();
static OVER_PAGE: AtomicBool = AtomicBool::new(false);
/// A button went down on this side: it keeps the pointer until it is up (0 none, 1 chrome, 2 page).
static DRAG: AtomicIsize = AtomicIsize::new(0);

fn on_chrome(x: i32, y: i32) -> bool {
    let (scale, h) = *SCALE.get().expect("scale");
    let (x, y) = (x as f32 / scale, y as f32 / scale);
    chrome_rects(h)
        .iter()
        .any(|r| x >= r[0] && y >= r[1] && x < r[0] + r[2] && y < r[1] + r[3])
}

fn composition() -> Option<ICoreWebView2CompositionController> {
    STATE.with(|s| {
        s.try_borrow()
            .ok()?
            .as_ref()?
            .web
            .as_ref()
            .map(|w| w.composition.clone())
    })
}

/// The window's messages before winit (and so Slint) sees them. The app's parts are winit's as they are today; the
/// rest goes to the page.
unsafe extern "system" fn route(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // SAFETY: the procedure that was there before ours, set once.
    let old: WNDPROC = unsafe { std::mem::transmute(OLD_PROC.load(Ordering::Relaxed)) };
    // SAFETY: passing our own window's message on.
    let pass = move || unsafe { CallWindowProcW(old, hwnd, msg, wparam, lparam) };
    if msg == WM_MOUSEACTIVATE {
        return LRESULT(MA_NOACTIVATE as isize);
    }
    if msg == WM_MOUSELEAVE && wparam.0 != MARK {
        return LRESULT(0);
    }
    if msg == WM_SETCURSOR && OVER_PAGE.load(Ordering::Relaxed) {
        if let Some(c) = composition() {
            let mut cursor = HCURSOR::default();
            // SAFETY: a live controller.
            if unsafe { c.Cursor(&mut cursor) }.is_ok() {
                // SAFETY: a cursor the engine gave.
                unsafe { SetCursor(Some(cursor)) };
                return LRESULT(1);
            }
        }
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
    let chrome = match DRAG.load(Ordering::Relaxed) {
        1 => true,
        2 => false,
        _ => on_chrome(point.x, point.y),
    };
    match msg {
        WM_LBUTTONDOWN => DRAG.store(if chrome { 1 } else { 2 }, Ordering::Relaxed),
        WM_LBUTTONUP => DRAG.store(0, Ordering::Relaxed),
        _ => {}
    }
    let was_page = OVER_PAGE.swap(!chrome, Ordering::Relaxed);
    let Some(controller) = composition() else {
        return pass();
    };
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
    // SAFETY: a live controller; the kinds and key flags are the window messages' own values.
    let _ = unsafe {
        controller.SendMouseInput(
            COREWEBVIEW2_MOUSE_EVENT_KIND(msg as i32),
            COREWEBVIEW2_MOUSE_EVENT_VIRTUAL_KEYS((wparam.0 & 0xffff) as i32),
            data,
            point,
        )
    };
    LRESULT(0)
}

// ---------------------------------------------------------------- the UI thread's work

fn draw_page() {
    state(|s| {
        let Some((frame, texture)) = s.page.as_ref().and_then(|p| p.newest()) else {
            return;
        };
        s.gpu.set_page(&texture).expect("page");
        s.gpu.compose(&s.shapes).expect("compose");
        s.page_frames += 1;
        let _ = frame.Close();
    });
}

fn sink(_window: &slint::Window, f: ChromeFrame<'_>) {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        let Some(s) = s.as_mut() else { return };
        // SAFETY: `PremultipliedRgbaColor` is four bytes, red green blue alpha.
        let bytes: &[u8] =
            unsafe { std::slice::from_raw_parts(f.pixels.as_ptr().cast(), f.pixels.len() * 4) };
        if s.chrome.len() != bytes.len() {
            s.chrome = bytes.to_vec();
        } else {
            let (x, y, w, h) = f.dirty;
            for row in y..y + h {
                let a = ((row * f.width + x) * 4) as usize;
                let b = a + w as usize * 4;
                s.chrome[a..b].copy_from_slice(&bytes[a..b]);
            }
        }
        s.gpu.upload_chrome(bytes, (!f.full).then_some(f.dirty));
        s.gpu.compose(&s.shapes).expect("compose");
        s.drawn.push(Drawn {
            full: f.full,
            dirty: f.dirty,
            render_us: f.render_us,
        });
    });
}

fn start_web(hwnd: HWND, data: &Path, scale: f32, size: (u32, u32), html: &'static str) {
    let options: ICoreWebView2EnvironmentOptions = CoreWebView2EnvironmentOptions::default().into();
    let folder = HSTRING::from(data.as_os_str());
    let controller_done = CreateCoreWebView2CompositionControllerCompletedHandler::create(
        Box::new(move |result, composition| {
            result?;
            let composition = composition.expect("composition controller");
            let controller: ICoreWebView2Controller = composition.cast()?;
            // SAFETY: live objects on their own thread.
            let view = unsafe {
                let visual = state(|s| s.web_visual.clone());
                composition.SetRootVisualTarget(&visual)?;
                let c3: ICoreWebView2Controller3 = controller.cast()?;
                c3.SetShouldDetectMonitorScaleChanges(false)?;
                c3.SetBoundsMode(COREWEBVIEW2_BOUNDS_MODE_USE_RAW_PIXELS)?;
                c3.SetRasterizationScale(scale as f64)?;
                controller.SetBounds(RECT {
                    left: 0,
                    top: 0,
                    right: size.0 as i32,
                    bottom: size.1 as i32,
                })?;
                controller.SetIsVisible(true)?;
                let view = controller.CoreWebView2()?;
                view.NavigateToString(&HSTRING::from(html))?;
                view
            };
            state(|s| {
                s.web = Some(Web {
                    controller,
                    composition,
                    view,
                });
                let visual: Visual = s.web_visual.cast().expect("visual");
                let pending = std::sync::Arc::new(AtomicBool::new(false));
                s.page = Some(
                    Capture::new(&s.winrt, &visual, move || {
                        if !pending.swap(true, Ordering::SeqCst) {
                            let pending = pending.clone();
                            let _ = slint::invoke_from_event_loop(move || {
                                pending.store(false, Ordering::SeqCst);
                                draw_page();
                            });
                        }
                    })
                    .expect("capture"),
                );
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

/// The composed result as the compositor makes it (`page_only`: the page frame the glass last took), RGBA.
/// One capture session for the whole run; a new compose makes it hand out a frame.
fn grab(page_only: bool) -> (u32, u32, Vec<u8>) {
    if page_only {
        return ui(|| {
            state(|s| {
                gpu::read_back(&s.gpu.device, &s.gpu.context, s.gpu.page_texture()).expect("read")
            })
        });
    }
    for _ in 0..2 {
        ui(|| {
            state(|s| {
                if s.grab.is_none() {
                    let visual: Visual = s.root.cast().expect("visual");
                    s.grab = Some(Capture::new(&s.winrt, &visual, || {}).expect("capture"));
                }
                drop(s.grab.as_ref().and_then(|g| g.newest()));
            })
        });
        for _ in 0..40 {
            sleep(15);
            let got = ui(|| {
                state(|s| {
                    s.gpu.compose(&s.shapes).expect("compose");
                    let (frame, texture) = s.grab.as_ref()?.newest()?;
                    let px = gpu::read_back(&s.gpu.device, &s.gpu.context, &texture).expect("read");
                    let _ = frame.Close();
                    Some(px)
                })
            });
            if let Some(px) = got {
                CAPTURED.fetch_add(1, Ordering::Relaxed);
                println!("  (this picture: the compositor's capture)");
                return px;
            }
        }
        ui(|| state(|s| s.grab = None));
    }
    // The compositor gave no frame of the result: blend what it would have blended, our premultiplied swapchain
    // picture over the page. (Where the capture does work, the two are the same: see the exactness line.)
    BLENDED.fetch_add(1, Ordering::Relaxed);
    println!("  (this picture: blended by the proof)");
    ui(|| {
        state(|s| {
            let (w, h, mut out) =
                gpu::read_back(&s.gpu.device, &s.gpu.context, s.gpu.page_texture()).expect("read");
            let over = s.gpu.overlay(&s.shapes).expect("overlay");
            for (o, t) in out
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(over.as_chunks::<4>().0)
            {
                for k in 0..3 {
                    let under = (o[k] as u32 * (255 - t[3] as u32) + 127) / 255;
                    o[k] = (t[k] as u32 + under).min(255) as u8;
                }
            }
            (w, h, out)
        })
    })
}

fn save(path: &Path, w: u32, h: u32, rgba: &[u8]) {
    let mut opaque = rgba.to_vec();
    for p in opaque.as_chunks_mut::<4>().0 {
        p[3] = 255;
    }
    let file = std::fs::File::create(path).expect("png file");
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()
        .and_then(|mut wr| wr.write_image_data(&opaque))
        .expect("png");
}

/// A box of the picture, each pixel made `n` x `n` (to look at edges).
fn crop(path: &Path, shot: &(u32, u32, Vec<u8>), x: u32, y: u32, w: u32, h: u32, n: u32) {
    let mut out = vec![0u8; (w * n * h * n * 4) as usize];
    for j in 0..h * n {
        for i in 0..w * n {
            let from = (((y + j / n) * shot.0 + x + i / n) * 4) as usize;
            let to = ((j * w * n + i) * 4) as usize;
            out[to..to + 4].copy_from_slice(&shot.2[from..from + 4]);
        }
    }
    save(path, w * n, h * n, &out);
}

/// Windows sends no paint message to a window that is off every screen, so the proof sends one: winit then asks
/// Slint to draw, and Slint draws only what changed.
fn paint(hwnd: isize) {
    // SAFETY: a message to our own window.
    unsafe { SendMessageW(HWND(hwnd as *mut _), WM_PAINT, None, None) };
}

#[derive(Clone, Copy)]
struct Target {
    hwnd: isize,
    scale: f32,
}

impl Target {
    fn post_raw(self, msg: u32, wparam: usize, lparam: isize) {
        // SAFETY: a message to our own window; no system input is made.
        unsafe {
            PostMessageW(
                Some(HWND(self.hwnd as *mut _)),
                msg,
                WPARAM(wparam),
                LPARAM(lparam),
            )
        }
        .expect("post");
        sleep(60);
        paint(self.hwnd);
        sleep(60);
        guard_foreground(self.hwnd, &format!("message {msg:#06x}"));
    }

    /// A mouse message at a logical point of the client area.
    fn mouse(self, msg: u32, wparam: usize, x: f32, y: f32) {
        let (x, y) = ((x * self.scale) as i32, (y * self.scale) as i32);
        self.post_raw(msg, wparam, ((y << 16) | (x & 0xffff)) as isize);
    }

    fn hover(self, x: f32, y: f32) {
        self.mouse(WM_MOUSEMOVE, 0, x - 1.0, y);
        self.mouse(WM_MOUSEMOVE, 0, x, y);
    }

    fn click(self, x: f32, y: f32) {
        self.hover(x, y);
        self.mouse(WM_LBUTTONDOWN, 1, x, y);
        self.mouse(WM_LBUTTONUP, 0, x, y);
    }
}

const PAGE_STATE: &str =
    "JSON.stringify({clicks:seen.clicks,under:seen.under,wheels:seen.wheels,moves:seen.moves,\
     keys:seen.keys,scrollY:scrollY})";

fn slint_state() -> String {
    ui(|| {
        let a = app();
        format!(
            "clicks {}, front tab {}, address field focused {}, text {:?}",
            a.get_clicks(),
            a.get_front(),
            a.get_typing(),
            a.get_address().as_str()
        )
    })
}

/// The app's buffer against a fresh full render of the same UI (`take_snapshot`): what partial repaints left behind.
fn stale_check(t: Target, label: &str) {
    // Draw what is pending (a caret that blinked since the last paint), then compare.
    paint(t.hwnd);
    let line = ui(|| {
        let shot = app().window().take_snapshot().expect("snapshot");
        state(|s| {
            let fresh: &[u8] = shot.as_bytes();
            assert_eq!(fresh.len(), s.chrome.len());
            let (mut max, mut off) = (0i32, 0u64);
            let w = shot.width() as usize;
            let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0, 0);
            for (i, (a, b)) in s
                .chrome
                .as_chunks::<4>()
                .0
                .iter()
                .zip(fresh.as_chunks::<4>().0)
                .enumerate()
            {
                // The snapshot is straight alpha: premultiply it again.
                let al = b[3] as u32;
                let pre = |c: u8| ((c as u32 * al + 127) / 255) as i32;
                let d = [
                    (a[0] as i32 - pre(b[0])).abs(),
                    (a[1] as i32 - pre(b[1])).abs(),
                    (a[2] as i32 - pre(b[2])).abs(),
                    (a[3] as i32 - al as i32).abs(),
                ];
                let m = d.into_iter().max().unwrap_or(0);
                max = max.max(m);
                if m > 2 {
                    off += 1;
                    (x0, y0) = (x0.min(i % w), y0.min(i / w));
                    (x1, y1) = (x1.max(i % w), y1.max(i / w));
                }
            }
            let place = if off > 0 {
                format!(" (in x {x0}..{x1}, y {y0}..{y1})")
            } else {
                String::new()
            };
            format!("max channel difference {max}, pixels off by more than 2: {off}{place}")
        })
    });
    println!("buffer against a fresh full render, {label}: {line}");
}

fn drawn_since(from: usize) -> Vec<Drawn> {
    ui(move || state(|s| s.drawn[from..].to_vec()))
}

fn drawn_count() -> usize {
    ui(|| state(|s| s.drawn.len()))
}

fn stats(values: &[f64]) -> String {
    if values.is_empty() {
        return "none".into();
    }
    let mut v = values.to_vec();
    v.sort_by(f64::total_cmp);
    let at = |q: f64| v[((v.len() - 1) as f64 * q) as usize];
    format!(
        "median {:.3}, p95 {:.3}, max {:.3} (n={})",
        at(0.5),
        at(0.95),
        at(1.0),
        v.len()
    )
}

// ---------------------------------------------------------------- the runs

fn run_checks(t: Target, out: &Path) {
    let h = SCALE.get().expect("scale").1;
    println!("chrome frames drawn so far: {}", drawn_count());
    let idle = grab(false);
    save(&out.join("chrome-idle.png"), idle.0, idle.1, &idle.2);
    let page = grab(true);
    save(&out.join("chrome-page-only.png"), page.0, page.1, &page.2);

    // Hover: the third tab row, then the reload button.
    let before = drawn_count();
    t.hover(150.0, 16.0 + 28.0 + 2.0 * 52.0 + 20.0);
    sleep(200);
    let d = drawn_since(before);
    println!(
        "hover on a tab row: {} chrome frame(s), boxes {:?}",
        d.len(),
        d.iter().map(|d| d.dirty).collect::<Vec<_>>()
    );
    let hover = grab(false);
    save(&out.join("chrome-hover.png"), hover.0, hover.1, &hover.2);
    let s = t.scale;
    let px = |v: f32| (v * s) as u32;
    crop(
        &out.join("crop-sidebar.png"),
        &hover,
        px(10.0),
        px(10.0),
        px(290.0),
        px(230.0),
        3,
    );
    t.hover(440.0 + 100.0 + 18.0, 24.0 + 16.0 + 18.0);
    sleep(200);
    let button = grab(false);
    crop(
        &out.join("crop-pill.png"),
        &button,
        px(430.0),
        px(14.0),
        px(640.0),
        px(90.0),
        3,
    );
    println!("state: {}", slint_state());

    // Click a tab row and a button: Slint's.
    println!("page before: {}", ask(PAGE_STATE));
    t.click(150.0, 16.0 + 28.0 + 3.0 * 52.0 + 20.0);
    println!("after a click on tab row 4: {}", slint_state());
    t.click(440.0 + 118.0, 24.0 + 34.0);
    println!("after a click on reload: {}", slint_state());
    // The page's button under the sidebar stays unclicked; the page's free button is clicked.
    t.click(120.0, 330.0);
    println!(
        "after a click on the sidebar over a page button: {} / page {}",
        slint_state(),
        ask(PAGE_STATE)
    );
    t.click(1010.0, 675.0);
    println!("after a click on the page button: page {}", ask(PAGE_STATE));
    println!("state: {}", slint_state());
    // Wheel over the page: screen coordinates, as Windows sends them.
    let at = |v: f32| (v * t.scale) as i32;
    let wheel = (-120i16 as u16 as usize) << 16;
    for _ in 0..3 {
        let (x, y) = (-32000 + at(900.0), -32000 + at(400.0));
        t.post_raw(WM_MOUSEWHEEL, wheel, ((y << 16) | (x & 0xffff)) as isize);
    }
    sleep(600);
    println!("after three wheel steps: page {}", ask(PAGE_STATE));

    // The pointer leaves the chrome for the page: no hover may stay.
    t.hover(150.0, 16.0 + 28.0 + 2.0 * 52.0 + 20.0);
    t.hover(800.0, 400.0);
    sleep(300);
    let after = grab(false);
    save(&out.join("chrome-unhover.png"), after.0, after.1, &after.2);
    stale_check(t, "after hover, click and leave");

    // Keys to the chrome: click the address field, then key messages to our window.
    t.click(440.0 + 144.0 + 414.0 - 20.0, 24.0 + 34.0);
    println!("after a click in the address field: {}", slint_state());
    for (vk, scan) in [(0x41u16, 0x1eu32), (0x42, 0x30), (0x43, 0x2e), (0x08, 0x0e)] {
        t.post_raw(WM_KEYDOWN, vk as usize, (1 | (scan << 16)) as isize);
        t.post_raw(
            WM_KEYUP,
            vk as usize,
            (1u32 | (scan << 16) | 0xc000_0000) as i32 as isize,
        );
    }
    println!("after a, b, c, Backspace: {}", slint_state());
    println!("page after the keys: {}", ask(PAGE_STATE));
    let typed = grab(false);
    crop(
        &out.join("crop-address.png"),
        &typed,
        px(580.0),
        px(36.0),
        px(420.0),
        px(46.0),
        4,
    );
    // A caret blinks in the focused field: look several times, a blink apart, to tell it from a left-over.
    for i in 0..5 {
        sleep(270);
        stale_check(t, &format!("after typing, look {i}"));
    }

    // Exactness: a flat page and no glass, so the composed picture must be the buffer over the flat colour.
    ui(|| {
        state(|s| {
            s.shapes.clear();
            let view = &s.web.as_ref().expect("web").view;
            // SAFETY: live view.
            unsafe { view.NavigateToString(&HSTRING::from(FLAT_PAGE)) }.expect("navigate");
        })
    });
    sleep(1200);
    let flat = grab(true);
    let before = CAPTURED.load(Ordering::Relaxed);
    let composed = grab(false);
    let how = if CAPTURED.load(Ordering::Relaxed) > before {
        "the compositor's capture"
    } else {
        "OUR OWN BLEND (not a check of the compositor)"
    };
    save(
        &out.join("chrome-flat.png"),
        composed.0,
        composed.1,
        &composed.2,
    );
    let chrome = ui(|| state(|s| s.chrome.clone()));
    let (mut max, mut off) = (0i32, 0u64);
    for ((c, f), o) in chrome
        .as_chunks::<4>()
        .0
        .iter()
        .zip(flat.2.as_chunks::<4>().0)
        .zip(composed.2.as_chunks::<4>().0)
    {
        for k in 0..3 {
            let want = c[k] as i32 + (f[k] as i32 * (255 - c[3] as i32) + 127) / 255;
            let d = (want.min(255) - o[k] as i32).abs();
            max = max.max(d);
            off += (d > 1) as u64;
        }
    }
    println!(
        "exactness (buffer over flat {:?} against {how}): max difference {max}, channels off by \
         more than 1: {off}",
        &flat.2[..3]
    );
    println!("logical height {h}, scale {}", t.scale);
}

fn run_cost(t: Target, out: &Path, size: (u32, u32)) {
    sleep(500);
    let shot = grab(false);
    save(&out.join("cost-4k.png"), shot.0, shot.1, &shot.2);

    // A full render of the chrome.
    let from = drawn_count();
    for _ in 0..30 {
        ui(|| {
            force_full_chrome();
            app().window().request_redraw();
        });
        paint(t.hwnd);
        sleep(80);
    }
    let full: Vec<f64> = drawn_since(from)
        .iter()
        .filter(|d| d.full)
        .map(|d| d.render_us / 1000.0)
        .collect();
    println!("Slint full render, ms: {}", stats(&full));

    // Hover moving from row to row (two rows change).
    let from = drawn_count();
    for i in 0..40 {
        let row = (i % 5) as f32;
        t.mouse(
            WM_MOUSEMOVE,
            0,
            150.0 + row,
            16.0 + 28.0 + row * 52.0 + 20.0,
        );
    }
    let hover = drawn_since(from);
    let ms: Vec<f64> = hover.iter().map(|d| d.render_us / 1000.0).collect();
    println!("Slint hover render, ms: {}", stats(&ms));
    let area: Vec<f64> = hover
        .iter()
        .map(|d| (d.dirty.2 * d.dirty.3) as f64)
        .collect();
    println!("hover dirty box, pixels: {}", stats(&area));
    let mut boxes: Vec<_> = hover.iter().map(|d| d.dirty).collect();
    boxes.sort_by_key(|b| b.2 * b.3);
    let typical = boxes
        .get(boxes.len() / 2)
        .copied()
        .unwrap_or((0, 0, 64, 64));
    println!("hover dirty box used for the upload test: {typical:?}");

    // The public route without the patch: take_snapshot.
    let snaps: Vec<f64> = ui(|| {
        (0..20)
            .map(|_| {
                let start = Instant::now();
                let shot = app().window().take_snapshot().expect("snapshot");
                std::hint::black_box(shot.as_bytes().len());
                start.elapsed().as_secs_f64() * 1000.0
            })
            .collect()
    });
    println!(
        "take_snapshot (full render and un-premultiply), ms: {}",
        stats(&snaps)
    );

    // The upload, waited for on the GPU.
    let lines = ui(move || {
        state(|s| {
            let (w, h) = size;
            let px = s.chrome.clone();
            let mut lines = Vec::new();
            let mut time = |s: &mut State, name: &str, f: &mut dyn FnMut(&mut State)| {
                s.gpu.finish().expect("finish");
                let (mut call, mut done) = (Vec::new(), Vec::new());
                for _ in 0..200 {
                    let start = Instant::now();
                    f(s);
                    call.push(start.elapsed().as_secs_f64() * 1000.0);
                    // SAFETY: our own context.
                    unsafe { s.gpu.context.Flush() };
                    s.gpu.finish().expect("finish");
                    done.push(start.elapsed().as_secs_f64() * 1000.0);
                }
                lines.push(format!("{name}: call returns, ms: {}", stats(&call)));
                lines.push(format!("{name}: GPU done, ms: {}", stats(&done)));
            };
            time(s, "nothing (the wait itself)", &mut |_| {});
            time(s, "UpdateSubresource, whole 3840x2160", &mut |s| {
                s.gpu.upload_chrome(&px, None)
            });
            time(s, "UpdateSubresource, hover box", &mut |s| {
                s.gpu.upload_chrome(&px, Some(typical))
            });
            let dynamic = chrome_texture(&s.gpu.device, w, h, true).expect("texture");
            time(s, "Map discard, whole 3840x2160", &mut |s| {
                let mut map = D3D11_MAPPED_SUBRESOURCE::default();
                // SAFETY: a dynamic texture of `w` x `h`; every row written is inside it.
                unsafe {
                    s.gpu
                        .context
                        .Map(&dynamic, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut map))
                        .expect("map");
                    for y in 0..h as usize {
                        std::ptr::copy_nonoverlapping(
                            px[y * w as usize * 4..].as_ptr(),
                            map.pData.cast::<u8>().add(y * map.RowPitch as usize),
                            w as usize * 4,
                        );
                    }
                    s.gpu.context.Unmap(&dynamic, 0);
                }
            });
            time(s, "compose (glass, chrome, present)", &mut |s| {
                s.gpu.compose(&s.shapes).expect("compose")
            });
            lines.push(format!(
                "GPU ms of one compose pass: {}",
                stats(&s.gpu.gpu_ms)
            ));
            lines
        })
    });
    for line in lines {
        println!("{line}");
    }
}

// ---------------------------------------------------------------- start

struct Args {
    mode: String,
    out: PathBuf,
    data: PathBuf,
    scale: f32,
}

fn args() -> Args {
    let mut a = Args {
        mode: "run".into(),
        out: PathBuf::new(),
        data: PathBuf::new(),
        scale: 1.0,
    };
    let mut it = std::env::args().skip(1);
    while let Some(flag) = it.next() {
        let value = it.next().expect("a flag without a value");
        match flag.as_str() {
            "--mode" => a.mode = value,
            "--out" => a.out = value.into(),
            "--user-data-dir" => a.data = value.into(),
            "--scale" => a.scale = value.parse().expect("--scale"),
            _ => panic!("unknown flag"),
        }
    }
    assert!(
        !a.out.as_os_str().is_empty() && !a.data.as_os_str().is_empty(),
        "--out and --user-data-dir are needed (throwaway folders)"
    );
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

/// A favicon drawn at its exact device size (the software renderer scales images by nearest pixel).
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
    std::fs::create_dir_all(&a.out).expect("out");
    let cost = a.mode == "cost";
    let scale = a.scale;
    let size: (u32, u32) = if cost {
        (3840, 2160)
    } else {
        ((1280.0 * scale) as u32, (800.0 * scale) as u32)
    };
    SCALE.set((scale, size.1 as f32 / scale)).expect("set once");
    // Read by the winit backend when it makes the window.
    std::env::set_var("SLINT_SCALE_FACTOR", scale.to_string());
    let _job = make_job().expect("job");
    std::thread::spawn(|| {
        sleep(180_000);
        eprintln!("watchdog: ending");
        std::process::exit(3);
    });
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
    // SAFETY: a plain query.
    let foreground = unsafe { GetForegroundWindow() }.0 as isize;

    slint::BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name("software".into())
        .with_winit_window_attributes_hook(|attributes| {
            use slint::winit_030::winit::platform::windows::WindowAttributesExtWindows;
            attributes
                .with_no_redirection_bitmap(true)
                .with_active(false)
                .with_skip_taskbar(true)
                .with_position(slint::winit_030::winit::dpi::PhysicalPosition::new(
                    -32000, -32000,
                ))
        })
        .select()
        .expect("backend");
    set_chrome_sink(sink);
    let chrome = Chrome::new().expect("ui");
    let px = (16.0 * scale).round() as u32;
    chrome.set_icons(slint::ModelRc::new(slint::VecModel::from(
        [
            [255, 122, 40],
            [61, 107, 255],
            [31, 214, 122],
            [255, 45, 120],
            [170, 120, 255],
        ]
        .map(|c| icon(px, c))
        .to_vec(),
    )));
    chrome
        .window()
        .set_size(slint::PhysicalSize::new(size.0, size.1));
    APP.with(|a| *a.borrow_mut() = Some(chrome.as_weak()));
    chrome.show().expect("show");

    let (mode, out, data) = (a.mode.clone(), a.out.clone(), a.data.clone());
    let driver = std::thread::spawn(move || {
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
            let scale_now = ui(move || {
                setup(HWND(hwnd as *mut _), size, scale);
                start_web(HWND(hwnd as *mut _), &data, scale, size, PAGE);
                force_full_chrome();
                app().window().request_redraw();
                app().window().scale_factor()
            });
            paint(hwnd);
            println!("window {size:?}, Slint scale {scale_now}");
            ui(move || {
                let h = HWND(hwnd as *mut _);
                let mut r = RECT::default();
                // SAFETY: plain queries on our own window.
                unsafe {
                    let _ = GetWindowRect(h, &mut r);
                    println!(
                        "window visible {}, iconic {}, at {},{}, style {:#x}, ex {:#x}",
                        IsWindowVisible(h).as_bool(),
                        IsIconic(h).as_bool(),
                        r.left,
                        r.top,
                        GetWindowLongPtrW(h, GWL_STYLE),
                        GetWindowLongPtrW(h, GWL_EXSTYLE)
                    );
                }
            });
            for _ in 0..200 {
                sleep(100);
                if ui(|| state(|s| s.page_frames)) > 20 {
                    break;
                }
            }
            println!(
                "adapter: {}, page frames so far: {}",
                ui(|| state(|s| s.gpu.adapter.clone())),
                ui(|| state(|s| s.page_frames))
            );
            sleep(800);
            let t = Target { hwnd, scale };
            match mode.as_str() {
                "run" => run_checks(t, &out),
                "cost" => run_cost(t, &out, size),
                _ => panic!("unknown mode"),
            }
            // SAFETY: a plain query.
            let now = unsafe { GetForegroundWindow() };
            println!(
                "pictures of the result: {} from the compositor's capture, {} blended by the proof",
                CAPTURED.load(Ordering::Relaxed),
                BLENDED.load(Ordering::Relaxed)
            );
            println!(
                "took the foreground: {}",
                now.0 as isize == hwnd && foreground != hwnd
            );
        });
        let failed = done.is_err();
        let _ = slint::invoke_from_event_loop(|| {
            STATE.with(|s| {
                if let Some(web) = s.borrow().as_ref().and_then(|s| s.web.as_ref()) {
                    // SAFETY: closing our own engine.
                    let _ = unsafe { web.controller.Close() };
                }
            });
            let _ = slint::quit_event_loop();
        });
        failed
    });
    slint::run_event_loop_until_quit().expect("loop");
    if driver.join().unwrap_or(true) {
        std::process::exit(1);
    }
}

/// The composition tree and the D3D11 side on winit's window, and the message routing in front of winit's.
fn setup(hwnd: HWND, size: (u32, u32), scale: f32) {
    let compositor = Compositor::new().expect("compositor");
    // SAFETY: the window winit made.
    let target = unsafe {
        compositor
            .cast::<ICompositorDesktopInterop>()
            .and_then(|i| i.CreateDesktopWindowTarget(hwnd, true))
    }
    .expect("window target");
    let v = Vector2 {
        X: size.0 as f32,
        Y: size.1 as f32,
    };
    let root = compositor.CreateContainerVisual().expect("root");
    root.SetSize(v).expect("size");
    let base = compositor.CreateContainerVisual().expect("base");
    base.SetSize(v).expect("size");
    target.SetRoot(&base).expect("root");
    // Everything hangs in `root`, a child of the target's root: it is what the proof captures to see the result.
    base.Children()
        .and_then(|c| c.InsertAtTop(&root))
        .expect("insert");
    let web_visual = compositor.CreateContainerVisual().expect("web visual");
    web_visual.SetSize(v).expect("size");
    root.Children()
        .and_then(|c| c.InsertAtTop(&web_visual))
        .expect("insert");
    let gpu = Gpu::new(size.0, size.1).expect("gpu");
    let glass = compositor.CreateSpriteVisual().expect("glass visual");
    glass.SetSize(v).expect("size");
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
    root.Children()
        .and_then(|c| c.InsertAtTop(&glass))
        .expect("insert");
    // SAFETY: wraps our D3D11 device for the capture API.
    let winrt: IDirect3DDevice = unsafe {
        CreateDirect3D11DeviceFromDXGIDevice(&gpu.device.cast::<IDXGIDevice>().expect("dxgi"))
            .and_then(|d| d.cast())
    }
    .expect("winrt device");
    STATE.with(|s| {
        *s.borrow_mut() = Some(State {
            gpu,
            winrt,
            _target: target,
            root,
            web_visual,
            web: None,
            page: None,
            grab: None,
            shapes: shapes(size.1 as f32 / scale, scale),
            chrome: Vec::new(),
            drawn: Vec::new(),
            page_frames: 0,
        })
    });
    // SAFETY: our own window. Unfocusable and off the taskbar, the styles the app's `--e2e` window gets
    // (`fb_win::window_park::unfocusable_style`); then the old procedure is kept and called.
    unsafe {
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        let ex = (ex | WS_EX_NOACTIVATE.0 | WS_EX_TOOLWINDOW.0) & !WS_EX_APPWINDOW.0;
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex as isize);
        let old = GetWindowLongPtrW(hwnd, GWLP_WNDPROC);
        OLD_PROC.store(old, Ordering::Relaxed);
        SetWindowLongPtrW(hwnd, GWLP_WNDPROC, route as *const () as isize);
    }
}
