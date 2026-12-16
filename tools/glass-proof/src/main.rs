//! Proof of real liquid glass over a live WebView2 page. Never shows anything on screen: the window is parked at
//! (-32000, -32000), cannot be activated and has no taskbar button.
//!
//! Tree (Windows.UI.Composition, one window):
//!   root
//!     web    <- the WebView2 draws here (`RootVisualTarget`); this visual alone is captured
//!     glass  <- a swapchain our pixel shader draws into, above the page
//!
//! `glass-proof --mode shots|perf|input --out <dir> --user-data-dir <dir> [--glass off] [--seconds N]`

mod gpu;

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicIsize, Ordering};
use std::time::{Duration, Instant};

use gpu::{Gpu, Shape};
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::*;
use windows::core::{w, Error, Interface, Result, HSTRING, PCWSTR};
use windows::Foundation::TypedEventHandler;
use windows::Graphics::Capture::{
    Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession,
};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::System::DispatcherQueueController;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::System::JobObjects::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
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
use windows::UI::Composition::{Compositor, ContainerVisual, Visual};
use windows_numerics::Vector2;

const W: u32 = 1280;
const H: u32 = 800;
const PAGE: &str = include_str!("page.html");
/// Declared in the common-controls headers; not worth that feature.
const WM_MOUSELEAVE: u32 = 0x02A3;

fn fail(message: &str) -> Error {
    Error::new(E_FAIL, message)
}

// ---------------------------------------------------------------- the glass

/// The shapes of the demo: a sidebar, a pill bar, a round lens, and a few flat fills that stand for the app's UI.
fn shapes(probe: bool) -> Vec<Shape> {
    let glass =
        |x: f32, y: f32, w: f32, h: f32, radius: f32, bezel: f32, thick: f32, frost: f32| Shape {
            rect: [x, y, w, h],
            lens: [radius, bezel, thick, 1.5],
            look: [0.09, frost, 1.35, 0.10],
            tint: [0.92, 0.95, 1.0, 12.0],
            screen: [0.0, 0.0, 0.0, 0.34],
        };
    let flat = |x: f32, y: f32, w: f32, h: f32, radius: f32, alpha: f32| Shape {
        rect: [x, y, w, h],
        lens: [radius, 1.0, 0.0, 1.5],
        look: [0.0, 0.0, 1.0, alpha],
        tint: [1.0, 1.0, 1.0, 0.0],
        screen: [0.0, 0.0, 1.0, 0.0],
    };
    let mut all = vec![
        glass(16.0, 16.0, 270.0, 768.0, 34.0, 40.0, 30.0, 0.94),
        glass(440.0, 24.0, 620.0, 68.0, 34.0, 26.0, 20.0, 0.72),
        glass(1040.0, 300.0, 190.0, 190.0, 95.0, 66.0, 46.0, 0.0),
        glass(380.0, 660.0, 420.0, 104.0, 52.0, 34.0, 30.0, 0.0),
    ];
    for i in 0..5 {
        let alpha = if i == 1 { 0.22 } else { 0.09 };
        all.push(flat(34.0, 44.0 + 52.0 * i as f32, 234.0, 40.0, 14.0, alpha));
    }
    all.push(flat(464.0, 40.0, 36.0, 36.0, 18.0, 0.18));
    all.push(flat(512.0, 40.0, 36.0, 36.0, 18.0, 0.18));
    all.push(flat(566.0, 40.0, 470.0, 36.0, 18.0, 0.10));
    if probe {
        // A straight copy of the captured picture over the right half of the page's frame-number strip:
        // left and right show different numbers when the glass is behind the page.
        all.push(Shape {
            rect: [640.0, 560.0, 80.0, 60.0],
            lens: [0.0, 1.0, 0.0, 1.5],
            screen: [0.0, 0.0, 2.0, 0.0],
            ..Default::default()
        });
    }
    all
}

// ---------------------------------------------------------------- capture

struct Capture {
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    signal: HANDLE,
}

impl Capture {
    fn new(
        device: &IDirect3DDevice,
        visual: &Visual,
        signal: HANDLE,
        unlocked: bool,
    ) -> Result<Self> {
        let item = GraphicsCaptureItem::CreateFromVisual(visual)?;
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
            device,
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            2,
            item.Size()?,
        )?;
        let raw = signal.0 as isize;
        pool.FrameArrived(&TypedEventHandler::new(move |_, _| {
            // SAFETY: the event lives as long as the process.
            unsafe { SetEvent(HANDLE(raw as *mut _)) }
        }))?;
        let session = pool.CreateCaptureSession(&item)?;
        // Windows 11 hands out about 50 to 60 frames a second unless asked for more.
        if unlocked {
            session.SetMinUpdateInterval(windows::Foundation::TimeSpan { Duration: 10_000 })?;
        }
        session.StartCapture()?;
        Ok(Capture {
            pool,
            session,
            signal,
        })
    }

    /// The newest waiting frame's texture and its composition time in 100 ns units.
    fn newest(
        &self,
    ) -> Option<(
        windows::Graphics::Capture::Direct3D11CaptureFrame,
        ID3D11Texture2D,
        i64,
    )> {
        let mut newest = None;
        while let Ok(frame) = self.pool.TryGetNextFrame() {
            newest = Some(frame);
        }
        let frame = newest?;
        let access: IDirect3DDxgiInterfaceAccess = frame.Surface().ok()?.cast().ok()?;
        // SAFETY: the surface of a capture frame is a 2D texture of the device we gave the pool.
        let texture: ID3D11Texture2D = unsafe { access.GetInterface().ok()? };
        let time = frame.SystemRelativeTime().ok()?.Duration;
        Some((frame, texture, time))
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}

fn now_100ns() -> i64 {
    let (mut t, mut f) = (0i64, 0i64);
    // SAFETY: plain out parameters.
    unsafe {
        let _ = QueryPerformanceCounter(&mut t);
        let _ = QueryPerformanceFrequency(&mut f);
    }
    ((t as i128 * 10_000_000) / f.max(1) as i128) as i64
}

// ---------------------------------------------------------------- the window and input forwarding

/// `--capture-interval default` leaves the capture API's own frame pacing, for comparison.
static DEFAULT_INTERVAL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The composition controller, for the window procedure. Set once, on the only UI thread.
static CONTROLLER: AtomicIsize = AtomicIsize::new(0);

thread_local! {
    static ROUTED: std::cell::RefCell<VecDeque<String>> = const { std::cell::RefCell::new(VecDeque::new()) };
}

fn note(line: String) {
    ROUTED.with(|r| r.borrow_mut().push_back(line));
}

/// Mouse messages arrive at our window, not at the page: in composition hosting the app sends them on.
/// Points over glass belong to the app's own UI and are not sent.
unsafe fn forward_mouse(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> bool {
    let raw = CONTROLLER.load(Ordering::Relaxed);
    if raw == 0 {
        return false;
    }
    let ptr = raw as *mut std::ffi::c_void;
    // SAFETY: the pointer is a controller `main` keeps alive until after the last message.
    let Some(controller) = (unsafe { ICoreWebView2CompositionController::from_raw_borrowed(&ptr) })
    else {
        return false;
    };
    let mut point = POINT {
        x: (lparam.0 & 0xffff) as i16 as i32,
        y: ((lparam.0 >> 16) & 0xffff) as i16 as i32,
    };
    if msg == WM_MOUSEWHEEL || msg == WM_MOUSEHWHEEL {
        // Wheel messages carry screen coordinates.
        // SAFETY: our window.
        let _ = unsafe { ScreenToClient(hwnd, &mut point) };
    }
    if msg != WM_MOUSELEAVE
        && shapes(false)
            .iter()
            .any(|s| s.screen[2] == 0.0 && s.contains(point.x as f32, point.y as f32))
    {
        note(format!(
            "msg {msg:#06x} at {},{} is on glass: kept by the app",
            point.x, point.y
        ));
        return true;
    }
    let data = match msg {
        WM_MOUSEWHEEL | WM_MOUSEHWHEEL => ((wparam.0 >> 16) & 0xffff) as i16 as i32 as u32,
        WM_XBUTTONDOWN | WM_XBUTTONUP | WM_XBUTTONDBLCLK => ((wparam.0 >> 16) & 0xffff) as u32,
        _ => 0,
    };
    if msg == WM_MOUSELEAVE {
        point = POINT::default();
    }
    // The event kinds and the key flags have the values of the window messages and of MK_*.
    // SAFETY: a live controller.
    let sent = unsafe {
        controller.SendMouseInput(
            COREWEBVIEW2_MOUSE_EVENT_KIND(msg as i32),
            COREWEBVIEW2_MOUSE_EVENT_VIRTUAL_KEYS((wparam.0 & 0xffff) as i32),
            data,
            point,
        )
    };
    note(format!(
        "msg {msg:#06x} at {},{} sent to the page: {}",
        point.x,
        point.y,
        sent.map(|()| "ok".into()).unwrap_or_else(|e| e.message())
    ));
    true
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let mouse = (WM_MOUSEFIRST..=WM_MOUSELAST).contains(&msg) || msg == WM_MOUSELEAVE;
    // SAFETY: called by the system for our own window.
    if mouse && unsafe { forward_mouse(hwnd, msg, wparam, lparam) } {
        return LRESULT(0);
    }
    if msg == WM_MOUSEACTIVATE {
        return LRESULT(MA_NOACTIVATE as isize);
    }
    // SAFETY: the default handling of our own window's message.
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

fn make_window() -> Result<HWND> {
    // SAFETY: a class and a window of our own; parked off every monitor, never activated.
    unsafe {
        let instance = GetModuleHandleW(None)?;
        let class = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: instance.into(),
            lpszClassName: w!("glass-proof"),
            ..Default::default()
        };
        RegisterClassW(&class);
        let hwnd = CreateWindowExW(
            WS_EX_NOREDIRECTIONBITMAP | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            w!("glass-proof"),
            w!("glass-proof"),
            WS_POPUP,
            -32000,
            -32000,
            W as i32,
            H as i32,
            None,
            None,
            Some(instance.into()),
            None,
        )?;
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        Ok(hwnd)
    }
}

fn pump() {
    let mut msg = MSG::default();
    // SAFETY: the usual loop body on our own thread.
    unsafe {
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

/// Sleeps until a message, the event or the time limit.
fn wait(events: &[HANDLE], limit: Duration) {
    // SAFETY: live event handles.
    unsafe {
        MsgWaitForMultipleObjectsEx(
            Some(events),
            limit.as_millis() as u32,
            QS_ALLINPUT,
            MWMO_INPUTAVAILABLE,
        );
    }
}

// ---------------------------------------------------------------- the engine

struct Web {
    controller: ICoreWebView2Controller,
    composition: ICoreWebView2CompositionController,
    view: ICoreWebView2,
}

fn start_web(hwnd: HWND, visual: &ContainerVisual, data: &Path, extra_args: &str) -> Result<Web> {
    let options = CoreWebView2EnvironmentOptions::default();
    // SAFETY: not yet shared with the loader.
    unsafe { options.set_additional_browser_arguments(extra_args.to_string()) };
    let options: ICoreWebView2EnvironmentOptions = options.into();
    let folder = HSTRING::from(data.as_os_str());

    let (tx, rx) = std::sync::mpsc::channel();
    CreateCoreWebView2EnvironmentCompletedHandler::wait_for_async_operation(
        Box::new(move |handler| {
            // SAFETY: the folder and options outlive the call.
            unsafe {
                CreateCoreWebView2EnvironmentWithOptions(
                    PCWSTR::null(),
                    PCWSTR(folder.as_ptr()),
                    &options,
                    &handler,
                )
            }
            .map_err(webview2_com::Error::WindowsError)
        }),
        Box::new(move |result, environment| {
            result?;
            let _ = tx.send(environment);
            Ok(())
        }),
    )
    .map_err(|e| fail(&format!("environment: {e:?}")))?;
    let environment: ICoreWebView2Environment3 = rx
        .recv()
        .ok()
        .flatten()
        .ok_or_else(|| fail("no environment"))?
        .cast()?;

    let (tx, rx) = std::sync::mpsc::channel();
    CreateCoreWebView2CompositionControllerCompletedHandler::wait_for_async_operation(
        Box::new(move |handler| {
            // SAFETY: our window.
            unsafe { environment.CreateCoreWebView2CompositionController(hwnd, &handler) }
                .map_err(webview2_com::Error::WindowsError)
        }),
        Box::new(move |result, controller| {
            result?;
            let _ = tx.send(controller);
            Ok(())
        }),
    )
    .map_err(|e| fail(&format!("composition controller: {e:?}")))?;
    let composition = rx
        .recv()
        .ok()
        .flatten()
        .ok_or_else(|| fail("no composition controller"))?;
    let controller: ICoreWebView2Controller = composition.cast()?;
    // SAFETY: live objects on their own thread.
    let view = unsafe {
        composition.SetRootVisualTarget(visual)?;
        let c3: ICoreWebView2Controller3 = controller.cast()?;
        c3.SetShouldDetectMonitorScaleChanges(false)?;
        c3.SetBoundsMode(COREWEBVIEW2_BOUNDS_MODE_USE_RAW_PIXELS)?;
        c3.SetRasterizationScale(1.0)?;
        controller.SetBounds(RECT {
            left: 0,
            top: 0,
            right: W as i32,
            bottom: H as i32,
        })?;
        controller.SetIsVisible(true)?;
        controller.CoreWebView2()?
    };
    Ok(Web {
        controller,
        composition,
        view,
    })
}

impl Web {
    fn load(&self, html: &str) -> Result<()> {
        let done = std::rc::Rc::new(std::cell::Cell::new(false));
        let flag = done.clone();
        let handler = NavigationCompletedEventHandler::create(Box::new(move |_, _| {
            flag.set(true);
            Ok(())
        }));
        let mut token = 0i64;
        // SAFETY: live view; the handler is kept by the view.
        unsafe {
            self.view.add_NavigationCompleted(&handler, &mut token)?;
            self.view.NavigateToString(&HSTRING::from(html))?;
        }
        let end = Instant::now() + Duration::from_secs(20);
        while !done.get() {
            if Instant::now() > end {
                return Err(fail("the page did not load"));
            }
            pump();
            wait(&[], Duration::from_millis(5));
        }
        Ok(())
    }

    /// Runs one of our own constant scripts in our own local test page.
    fn ask_page(&self, script: &str) -> Result<String> {
        let view = self.view.clone();
        let script = HSTRING::from(script);
        let (tx, rx) = std::sync::mpsc::channel();
        ExecuteScriptCompletedHandler::wait_for_async_operation(
            Box::new(move |handler| {
                // SAFETY: live view.
                unsafe { view.ExecuteScript(&script, &handler) }
                    .map_err(webview2_com::Error::WindowsError)
            }),
            Box::new(move |result, value| {
                result?;
                let _ = tx.send(value);
                Ok(())
            }),
        )
        .map_err(|e| fail(&format!("script: {e:?}")))?;
        rx.recv().map_err(|_| fail("no script result"))
    }
}

// ---------------------------------------------------------------- a job, so nothing outlives the run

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

/// CPU time (user + kernel) of every process in the job, and of this process alone, in seconds.
fn cpu_seconds(job: HANDLE) -> (f64, f64) {
    let mut all = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
    let (mut c, mut e, mut k, mut u) = Default::default();
    // SAFETY: out buffers of the right types.
    unsafe {
        let _ = QueryInformationJobObject(
            Some(job),
            JobObjectBasicAccountingInformation,
            (&raw mut all).cast(),
            size_of_val(&all) as u32,
            None,
        );
        let _ = GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u);
    }
    let ft = |f: FILETIME| ((f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64) as f64 / 1e7;
    (
        (all.TotalUserTime + all.TotalKernelTime) as f64 / 1e7,
        ft(k) + ft(u),
    )
}

// ---------------------------------------------------------------- the run

struct Args {
    mode: String,
    out: PathBuf,
    data: PathBuf,
    glass: bool,
    seconds: u64,
    browser_args: String,
    /// Another test page than the built-in one (a file of our own).
    page: Option<PathBuf>,
}

fn args() -> Result<Args> {
    let mut a = Args {
        mode: "shots".into(),
        out: PathBuf::new(),
        data: PathBuf::new(),
        glass: true,
        seconds: 10,
        browser_args: String::new(),
        page: None,
    };
    let mut it = std::env::args().skip(1);
    while let Some(flag) = it.next() {
        let value = it.next().ok_or_else(|| fail("a flag without a value"))?;
        match flag.as_str() {
            "--mode" => a.mode = value,
            "--out" => a.out = value.into(),
            "--user-data-dir" => a.data = value.into(),
            "--glass" => a.glass = value != "off",
            "--seconds" => a.seconds = value.parse().map_err(|_| fail("bad --seconds"))?,
            "--browser-args" => a.browser_args = value,
            "--page" => a.page = Some(value.into()),
            "--capture-interval" => DEFAULT_INTERVAL.store(value == "default", Ordering::Relaxed),
            _ => return Err(fail("unknown flag")),
        }
    }
    if a.out.as_os_str().is_empty() || a.data.as_os_str().is_empty() {
        return Err(fail(
            "--out and --user-data-dir are needed (throwaway folders)",
        ));
    }
    Ok(a)
}

fn save_png(path: &Path, (w, h, mut rgba): (u32, u32, Vec<u8>)) -> Result<()> {
    for p in rgba.as_chunks_mut::<4>().0 {
        p[3] = 255;
    }
    let file = std::fs::File::create(path).map_err(|e| fail(&e.to_string()))?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()
        .and_then(|mut wr| wr.write_image_data(&rgba))
        .map_err(|e| fail(&e.to_string()))
}

struct App {
    gpu: Gpu,
    web: Web,
    page: Capture,
    root: ContainerVisual,
    winrt: IDirect3DDevice,
    shapes: Vec<Shape>,
    glass: bool,
    /// Composition time of each page frame used, ms after it at present, and CPU ms of the draw call.
    times: Vec<i64>,
    latency_ms: Vec<f64>,
    cpu_ms: Vec<f64>,
}

impl App {
    /// Pumps messages and draws glass for every new page frame until `limit` has passed.
    fn run_for(&mut self, limit: Duration) -> Result<()> {
        let end = Instant::now() + limit;
        while Instant::now() < end {
            pump();
            self.step()?;
            wait(&[self.page.signal], Duration::from_millis(4));
        }
        Ok(())
    }

    fn step(&mut self) -> Result<()> {
        if let Some((frame, texture, time)) = self.page.newest() {
            self.times.push(time);
            if self.glass {
                let start = Instant::now();
                self.gpu.render(&texture, &self.shapes)?;
                self.cpu_ms.push(start.elapsed().as_secs_f64() * 1000.0);
                self.latency_ms.push((now_100ns() - time) as f64 / 10_000.0);
            }
            let _ = frame.Close();
        }
        Ok(())
    }

    fn clear_stats(&mut self) {
        self.times.clear();
        self.latency_ms.clear();
        self.cpu_ms.clear();
        self.gpu.gpu_ms.clear();
    }

    /// Captures `visual` (the composed result, as the compositor makes it) and hands `count` frames to `each`.
    fn grab(
        &mut self,
        visual: &Visual,
        count: usize,
        gap: Duration,
        mut each: impl FnMut(usize, (u32, u32, Vec<u8>)) -> Result<()>,
    ) -> Result<()> {
        // SAFETY: a new auto-reset event.
        let signal = unsafe { CreateEventW(None, false, false, None)? };
        let capture = Capture::new(&self.winrt, visual, signal, true)?;
        let end = Instant::now() + gap * count as u32 + Duration::from_secs(5);
        let mut next = Instant::now() + Duration::from_millis(100);
        let mut got = 0;
        while got < count {
            if Instant::now() > end {
                return Err(fail("the capture of the result gave no frames"));
            }
            pump();
            self.step()?;
            if Instant::now() >= next {
                if let Some((frame, texture, _)) = capture.newest() {
                    each(
                        got,
                        gpu::read_back(&self.gpu.device, &self.gpu.context, &texture)?,
                    )?;
                    let _ = frame.Close();
                    got += 1;
                    next = Instant::now() + gap;
                }
            }
            wait(&[self.page.signal, signal], Duration::from_millis(4));
        }
        // SAFETY: the capture is closed first, so nothing signals it again.
        drop(capture);
        Ok(())
    }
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

fn run() -> Result<()> {
    let a = args()?;
    std::fs::create_dir_all(&a.out).map_err(|e| fail(&e.to_string()))?;
    let job = make_job()?;
    // A hang must never leave processes behind: the job ends them with us.
    let limit = a.seconds + 60;
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(limit));
        eprintln!("watchdog: {limit} s passed, ending");
        std::process::exit(3);
    });
    // SAFETY: process and thread start-up calls, once each.
    let (_queue, signal): (DispatcherQueueController, HANDLE) = unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        (
            CreateDispatcherQueueController(DispatcherQueueOptions {
                dwSize: size_of::<DispatcherQueueOptions>() as u32,
                threadType: DQTYPE_THREAD_CURRENT,
                apartmentType: DQTAT_COM_STA,
            })?,
            CreateEventW(None, false, false, None)?,
        )
    };
    let foreground = unsafe { GetForegroundWindow() };
    let hwnd = make_window()?;

    let compositor = Compositor::new()?;
    // SAFETY: our window.
    let target = unsafe {
        compositor
            .cast::<ICompositorDesktopInterop>()?
            .CreateDesktopWindowTarget(hwnd, true)?
    };
    let size = Vector2 {
        X: W as f32,
        Y: H as f32,
    };
    let root = compositor.CreateContainerVisual()?;
    root.SetSize(size)?;
    target.SetRoot(&root)?;
    let web_visual = compositor.CreateContainerVisual()?;
    web_visual.SetSize(size)?;
    root.Children()?.InsertAtTop(&web_visual)?;

    let gpu = Gpu::new(W, H)?;
    let glass_visual = compositor.CreateSpriteVisual()?;
    glass_visual.SetSize(size)?;
    // SAFETY: the swapchain belongs to the device made just above.
    let surface = unsafe {
        compositor
            .cast::<ICompositorInterop>()?
            .CreateCompositionSurfaceForSwapChain(&gpu.swapchain)?
    };
    glass_visual.SetBrush(&compositor.CreateSurfaceBrushWithSurface(&surface)?)?;
    if a.glass {
        root.Children()?.InsertAtTop(&glass_visual)?;
    }

    let web = start_web(hwnd, &web_visual, &a.data, &a.browser_args)?;
    CONTROLLER.store(web.composition.as_raw() as isize, Ordering::Relaxed);
    let page_html = match &a.page {
        Some(file) => std::fs::read_to_string(file).map_err(|e| fail(&e.to_string()))?,
        None => PAGE.to_string(),
    };
    web.load(&page_html)?;

    // SAFETY: wraps our D3D11 device for the capture API.
    let winrt: IDirect3DDevice = unsafe {
        CreateDirect3D11DeviceFromDXGIDevice(&gpu.device.cast::<IDXGIDevice>()?)?.cast()?
    };
    let visual: Visual = web_visual.cast()?;
    let page = Capture::new(
        &winrt,
        &visual,
        signal,
        !DEFAULT_INTERVAL.load(Ordering::Relaxed),
    )?;
    println!("adapter: {}", gpu.adapter);
    println!(
        "capture supported: {}",
        GraphicsCaptureSession::IsSupported()?
    );

    let mut app = App {
        gpu,
        web,
        page,
        root,
        winrt,
        shapes: shapes(a.mode == "lag"),
        glass: a.glass,
        times: Vec::new(),
        latency_ms: Vec::new(),
        cpu_ms: Vec::new(),
    };
    app.run_for(Duration::from_millis(1200))?;
    println!("page frames in the first 1.2 s: {}", app.times.len());
    if app.times.is_empty() {
        return Err(fail("the capture of the web visual gave no frames"));
    }

    match a.mode.as_str() {
        "shots" => shots(&mut app, &a, &visual)?,
        "lag" => lag(&mut app, &a)?,
        "perf" => perf(&mut app, &a, job)?,
        "input" => input(&mut app, hwnd, &a)?,
        _ => return Err(fail("unknown mode")),
    }

    // SAFETY: a plain query.
    let now = unsafe { GetForegroundWindow() };
    println!("took the foreground: {}", now == hwnd && foreground != hwnd);
    CONTROLLER.store(0, Ordering::Relaxed);
    // SAFETY: closing our own engine and window.
    unsafe {
        let _ = app.web.controller.Close();
        let _ = DestroyWindow(hwnd);
    }
    Ok(())
}

fn shots(app: &mut App, a: &Args, web_visual: &Visual) -> Result<()> {
    let root: Visual = app.root.cast()?;
    for i in 0..4 {
        let path = a.out.join(format!("frame-{i}.png"));
        app.grab(&root, 1, Duration::ZERO, |_, shot| save_png(&path, shot))?;
        // The same moment without the glass, for comparison.
        let path = a.out.join(format!("page-only-{i}.png"));
        app.grab(web_visual, 1, Duration::ZERO, |_, shot| {
            save_png(&path, shot)
        })?;
        app.run_for(Duration::from_millis(900))?;
    }
    // A short film: 36 frames, one every 80 ms. Kept in memory first, so saving does not stretch the gaps.
    let mut film = Vec::new();
    app.grab(&root, 36, Duration::from_millis(80), |_, shot| {
        film.push(shot);
        Ok(())
    })?;
    for (i, shot) in film.into_iter().enumerate() {
        save_png(&a.out.join(format!("film-{i:03}.png")), shot)?;
    }
    println!("saved 4 frame pairs and 36 film frames");
    Ok(())
}

/// How many page frames the glass shows late: the page paints its frame number as a colour, and a probe shape
/// copies half of that strip through the capture and the shader. Both halves are read from the composed result.
fn lag(app: &mut App, a: &Args) -> Result<()> {
    let root: Visual = app.root.cast()?;
    let mut behind = Vec::new();
    app.grab(&root, 80, Duration::from_millis(23), |i, (w, h, px)| {
        let number = |x: u32, y: u32| {
            let o = ((y * w + x) * 4) as usize;
            px[o] as i32 + 256 * px[o + 1] as i32
        };
        behind.push((number(600, 590) - number(680, 590)) as f64);
        if i == 0 {
            save_png(&a.out.join("lag.png"), (w, h, px.clone()))?;
        }
        Ok(())
    })?;
    let span = app.times.len();
    app.clear_stats();
    app.run_for(Duration::from_secs(2))?;
    println!("page frames the glass is behind: {}", stats(&behind));
    let mut histogram = std::collections::BTreeMap::new();
    for d in &behind {
        *histogram.entry(*d as i64).or_insert(0) += 1;
    }
    println!("histogram (frames behind: samples): {histogram:?}");
    let zero = behind.iter().filter(|&&d| d == 0.0).count();
    println!(
        "samples with no lag: {zero} of {} ({span} frames drawn)",
        behind.len()
    );
    println!(
        "page frame rate here: {:.1} per s",
        app.times.len() as f64 / 2.0
    );
    Ok(())
}

fn perf(app: &mut App, a: &Args, job: HANDLE) -> Result<()> {
    let painted = |app: &App| -> Result<f64> {
        app.web
            .ask_page("seen.frames")?
            .parse()
            .map_err(|_| fail("no frame count"))
    };
    let n0 = painted(app)?;
    app.clear_stats();
    let (all0, own0) = cpu_seconds(job);
    let start = Instant::now();
    app.run_for(Duration::from_secs(a.seconds))?;
    let secs = start.elapsed().as_secs_f64();
    let (all1, own1) = cpu_seconds(job);
    let n1 = painted(app)?;
    println!("page's own frames per second: {:.1}", (n1 - n0) / secs);
    println!("process id: {}", std::process::id());
    let gaps: Vec<f64> = app
        .times
        .windows(2)
        .map(|w| (w[1] - w[0]) as f64 / 10_000.0)
        .collect();
    println!("glass: {}", if a.glass { "on" } else { "off" });
    println!("seconds: {secs:.1}");
    println!(
        "page frames per second: {:.1}",
        app.times.len() as f64 / secs
    );
    println!("ms between page frames: {}", stats(&gaps));
    println!("GPU ms per glass pass: {}", stats(&app.gpu.gpu_ms));
    println!("CPU ms per draw and present call: {}", stats(&app.cpu_ms));
    println!(
        "ms from page composited to glass presented: {}",
        stats(&app.latency_ms)
    );
    println!(
        "CPU, this process: {:.1} % of one core",
        (own1 - own0) / secs * 100.0
    );
    println!(
        "CPU, this process and the engine: {:.1} % of one core",
        (all1 - all0) / secs * 100.0
    );
    Ok(())
}

fn input(app: &mut App, hwnd: HWND, a: &Args) -> Result<()> {
    let mut token = 0i64;
    let cursors = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let seen = cursors.clone();
    let handler = CursorChangedEventHandler::create(Box::new(move |controller, _| {
        if let Some(c) = controller {
            let mut id = 0u32;
            // SAFETY: a live controller and an out parameter.
            unsafe { c.SystemCursorId(&mut id)? };
            seen.borrow_mut().push(id);
        }
        Ok(())
    }));
    // SAFETY: live controller.
    unsafe {
        app.web
            .composition
            .add_CursorChanged(&handler, &mut token)?
    };

    let at = |x: i32, y: i32| LPARAM((((y & 0xffff) << 16) | (x & 0xffff)) as isize);
    let post = |app: &mut App, msg: u32, wparam: usize, lparam: LPARAM| -> Result<()> {
        // SAFETY: a message to our own window; no system input is made.
        unsafe { PostMessageW(Some(hwnd), msg, WPARAM(wparam), lparam)? };
        app.run_for(Duration::from_millis(120))
    };
    const STATE: &str = "JSON.stringify({clicks:seen.clicks,under:seen.under,wheels:seen.wheels,\
                         moves:seen.moves,keys:seen.keys,scrollY:scrollY})";
    println!("before: {}", app.web.ask_page(STATE)?);

    // Move and click on the page's button.
    post(app, WM_MOUSEMOVE, 0, at(1000, 670))?;
    post(app, WM_MOUSEMOVE, 0, at(1010, 675))?;
    post(app, WM_LBUTTONDOWN, 1, at(1010, 675))?;
    post(app, WM_LBUTTONUP, 0, at(1010, 675))?;
    println!(
        "after a click on the page button: {}",
        app.web.ask_page(STATE)?
    );
    // A click where the page has a button under the sidebar: the app keeps it.
    post(app, WM_LBUTTONDOWN, 1, at(120, 330))?;
    post(app, WM_LBUTTONUP, 0, at(120, 330))?;
    println!(
        "after a click on the sidebar glass: {}",
        app.web.ask_page(STATE)?
    );
    // Wheel down over the page (screen coordinates, as Windows sends them).
    let wheel = (-120i16 as u16 as usize) << 16;
    for _ in 0..3 {
        post(app, WM_MOUSEWHEEL, wheel, at(-32000 + 900, -32000 + 400))?;
    }
    app.run_for(Duration::from_millis(500))?;
    println!("after three wheel steps: {}", app.web.ask_page(STATE)?);
    // Over the page text for the cursor shape.
    post(app, WM_MOUSEMOVE, 0, at(800, 200))?;
    post(app, WM_MOUSEMOVE, 0, at(801, 201))?;
    println!(
        "system cursor ids the engine asked for: {:?}",
        cursors.borrow()
    );

    // Keyboard is not a forwarded message here: the engine takes keys through real focus, which this
    // never-activated window does not have. Not tested.
    println!("routing log:");
    ROUTED.with(|r| {
        for line in r.borrow().iter() {
            println!("  {line}");
        }
    });
    let root: Visual = app.root.cast()?;
    let path = a.out.join("input-after.png");
    app.grab(&root, 1, Duration::ZERO, |_, shot| save_png(&path, shot))?;
    Ok(())
}

fn main() {
    if let Err(e) = run() {
        eprintln!("glass-proof failed: {e}");
        std::process::exit(1);
    }
}
