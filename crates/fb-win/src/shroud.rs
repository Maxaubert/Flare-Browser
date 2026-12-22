//! A black window over a whole monitor that fades in before the main window goes into or out of full screen, and fades
//! out after it, as Chrome does. The window's own frames in between (the resize, the taskbar going) never show.
//!
//! Taken from Max's Prism X (`src-tauri/src/player/shroud.rs`, itself from Prism), which came to it after covers inside
//! the window: those leave the taskbar and the desktop lit, and Windows' own resize frames get out.
//!
//! It is on top of everything, takes no clicks, no keys and never the focus, and it lifts by itself after
//! [`WATCHDOG_MS`] whatever the caller did: a screen left black is the one thing worse than a flash. One window for the
//! app, made at its first use on a thread of its own, so the fade goes on while the window's thread resizes. Never used
//! under `--e2e` (it would cover the person's screen).

use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::Instant;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Dwm::{
    DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND,
    DwmSetWindowAttribute,
};
use windows_sys::Win32::Graphics::Gdi::{
    BLACK_BRUSH, GetMonitorInfoW, GetStockObject, MONITOR_DEFAULTTONEAREST, MONITORINFO,
    MonitorFromWindow,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, HWND_TOPMOST, KillTimer,
    LWA_ALPHA, MSG, PostMessageW, RegisterClassW, SW_HIDE, SWP_NOACTIVATE, SWP_SHOWWINDOW,
    SetLayeredWindowAttributes, SetTimer, SetWindowPos, ShowWindow, TranslateMessage, WM_APP,
    WM_TIMER, WNDCLASSW, WS_EX_TOPMOST, WS_POPUP,
};

const CLASS: &[u16] = &[b'F' as u16, b'b' as u16, b'S' as u16, b'h' as u16, 0];
const WM_RAISE: u32 = WM_APP + 1;
const WM_LIFT: u32 = WM_APP + 2;
const FADE_TIMER: usize = 1;
const WATCHDOG_TIMER: usize = 2;
/// It lifts by this time after it rose, whatever the caller did.
pub const WATCHDOG_MS: u32 = 3_000;
const WATCHDOG_LIFT_MS: u32 = 280;

/// A fade from one strength (0 to 255) to another.
#[derive(Clone, Copy)]
struct Fade {
    from: f32,
    to: f32,
    ms: u32,
    start: Instant,
}

impl Fade {
    /// The strength `ms` after the start, and whether the fade is over.
    fn at(&self, ms: f32) -> (f32, bool) {
        let k = (ms / self.ms.max(1) as f32).clamp(0.0, 1.0);
        (self.from + (self.to - self.from) * k, k >= 1.0)
    }

    fn now(&self) -> (f32, bool) {
        self.at(self.start.elapsed().as_secs_f32() * 1000.0)
    }
}

static FADE: Mutex<Option<Fade>> = Mutex::new(None);
/// The monitor it covers next.
static PLACE: Mutex<[i32; 4]> = Mutex::new([0; 4]);

/// Fades to black over `ms` on the monitor that holds the window `owner` (its handle as a number). From a fade out still
/// under way it goes on from where that is.
pub fn raise(owner: isize, ms: u32) {
    // SAFETY: plain queries; a stale handle gives the nearest monitor.
    let r = unsafe {
        let mut info: MONITORINFO = std::mem::zeroed();
        info.cbSize = u32::try_from(std::mem::size_of::<MONITORINFO>()).unwrap_or(40);
        let monitor = MonitorFromWindow(owner as HWND, MONITOR_DEFAULTTONEAREST);
        if GetMonitorInfoW(monitor, &raw mut info) == 0 {
            return;
        }
        info.rcMonitor
    };
    let RECT {
        left,
        top,
        right,
        bottom,
    } = r;
    *PLACE.lock().unwrap_or_else(PoisonError::into_inner) = [left, top, right - left, bottom - top];
    if let Some(hwnd) = window(true) {
        // SAFETY: a message to our own window.
        unsafe { PostMessageW(hwnd, WM_RAISE, ms as WPARAM, 0) };
    }
}

/// Fades the black out over `ms`.
pub fn lift(ms: u32) {
    if let Some(hwnd) = window(false) {
        // SAFETY: a message to our own window.
        unsafe { PostMessageW(hwnd, WM_LIFT, ms as WPARAM, 0) };
    }
}

/// The black window, made the first time when `make` is set.
fn window(make: bool) -> Option<HWND> {
    static SLOT: OnceLock<AtomicIsize> = OnceLock::new();
    let start = || {
        let (tx, rx) = std::sync::mpsc::channel();
        let made = std::thread::Builder::new()
            .name("screen-shroud".into())
            .spawn(move || {
                let hwnd = create();
                let _ = tx.send(hwnd as isize);
                if !hwnd.is_null() {
                    pump();
                }
            });
        let hwnd = made
            .ok()
            .and_then(|_| rx.recv_timeout(std::time::Duration::from_millis(500)).ok())
            .unwrap_or(0);
        if hwnd == 0 {
            log::warn!("the black window for full screen could not be made");
        }
        AtomicIsize::new(hwnd)
    };
    let slot = if make {
        SLOT.get_or_init(start)
    } else {
        SLOT.get()?
    };
    let hwnd = slot.load(Ordering::Acquire);
    (hwnd != 0).then_some(hwnd as HWND)
}

fn create() -> HWND {
    // SAFETY: `CLASS` is NUL-terminated; every pointer outlives its call; the window belongs to this thread.
    unsafe {
        let inst = GetModuleHandleW(std::ptr::null());
        let wc = WNDCLASSW {
            lpfnWndProc: Some(proc),
            hInstance: inst,
            hbrBackground: GetStockObject(BLACK_BRUSH),
            lpszClassName: CLASS.as_ptr(),
            ..std::mem::zeroed()
        };
        RegisterClassW(&raw const wc);
        let hwnd = CreateWindowExW(
            crate::layered::OVERLAY_EX_STYLE | WS_EX_TOPMOST,
            CLASS.as_ptr(),
            std::ptr::null(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            inst,
            std::ptr::null(),
        );
        if hwnd.is_null() {
            return hwnd;
        }
        SetLayeredWindowAttributes(hwnd, 0, 0, LWA_ALPHA);
        // Square corners and no border line round the monitor.
        let corners = DWMWCP_DONOTROUND;
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE as u32,
            (&raw const corners).cast(),
            4,
        );
        let border = DWMWA_COLOR_NONE;
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR as u32,
            (&raw const border).cast(),
            4,
        );
        hwnd
    }
}

fn pump() {
    // SAFETY: the message loop of the thread that made the window.
    unsafe {
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&raw mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&raw const msg);
            DispatchMessageW(&raw const msg);
        }
    }
}

/// Starts a fade to `to` from the strength it has now.
fn fade(hwnd: HWND, to: f32, ms: u32) {
    {
        let mut f = FADE.lock().unwrap_or_else(PoisonError::into_inner);
        let from = f.map_or(0.0, |f| f.now().0);
        *f = Some(Fade {
            from,
            to,
            ms,
            start: Instant::now(),
        });
    }
    // SAFETY: our own window, on its own thread.
    unsafe { SetTimer(hwnd, FADE_TIMER, 10, None) };
    step(hwnd);
}

/// One frame of the fade. Fully out, the window hides.
fn step(hwnd: HWND) {
    let Some(f) = *FADE.lock().unwrap_or_else(PoisonError::into_inner) else {
        return;
    };
    let (alpha, over) = f.now();
    // SAFETY: our own window, on its own thread.
    unsafe {
        SetLayeredWindowAttributes(hwnd, 0, alpha.round().clamp(0.0, 255.0) as u8, LWA_ALPHA);
        if over {
            KillTimer(hwnd, FADE_TIMER);
            if f.to <= 0.0 {
                ShowWindow(hwnd, SW_HIDE);
            }
        }
    }
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let ms = u32::try_from(w).unwrap_or(0);
    match msg {
        WM_RAISE => {
            let [x, y, cx, cy] = *PLACE.lock().unwrap_or_else(PoisonError::into_inner);
            // SAFETY: our own window, on its own thread.
            unsafe {
                let flags = SWP_NOACTIVATE | SWP_SHOWWINDOW;
                SetWindowPos(hwnd, HWND_TOPMOST, x, y, cx, cy, flags);
                SetTimer(hwnd, WATCHDOG_TIMER, WATCHDOG_MS, None);
            }
            fade(hwnd, 255.0, ms);
        }
        WM_LIFT => {
            // SAFETY: our own window, on its own thread.
            unsafe { KillTimer(hwnd, WATCHDOG_TIMER) };
            fade(hwnd, 0.0, ms);
        }
        WM_TIMER if w == FADE_TIMER => step(hwnd),
        WM_TIMER if w == WATCHDOG_TIMER => {
            // SAFETY: our own window, on its own thread.
            unsafe { KillTimer(hwnd, WATCHDOG_TIMER) };
            fade(hwnd, 0.0, WATCHDOG_LIFT_MS);
        }
        // SAFETY: the default handling, with the message's own values.
        _ => return unsafe { DefWindowProcW(hwnd, msg, w, l) },
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    // The window itself is never shown here: it would cover the person's screen.
    #[test]
    fn a_fade_goes_evenly_and_ends_where_it_should() {
        let f = |from, to, ms| Fade {
            from,
            to,
            ms,
            start: Instant::now(),
        };
        let up = f(0.0, 255.0, 100);
        assert_eq!(up.at(0.0), (0.0, false));
        assert_eq!(up.at(50.0), (127.5, false));
        assert_eq!(up.at(100.0), (255.0, true));
        assert_eq!(up.at(900.0), (255.0, true));
        // Turned round half way: from there, not from full black.
        assert_eq!(f(127.5, 0.0, 280).at(0.0), (127.5, false));
        // No time: there at once.
        assert_eq!(f(0.0, 255.0, 0).at(1.0), (255.0, true));
    }

    #[test]
    fn a_lift_with_no_black_window_makes_none() {
        lift(1);
        assert!(window(false).is_none());
    }
}
