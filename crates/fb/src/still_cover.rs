//! The still's cover (PR 15): a window of its own that shows the page's still over the page area while the page's
//! view hides, until the main window has drawn the still there.
//!
//! Why: the page's view is a child window. The main window draws nothing under it while it shows (WS_CLIPCHILDREN),
//! so the moment the view hides, the page area shows what the main window last painted there: nothing (black) on
//! the first overlay after the start, the page of the overlay before later. That lasted until the still's first
//! frame (Max on 2026-12-06: "the first time i open the search it flashes the screen"). The view hides in its browser
//! process a moment after it is told to, and a frame drawn before that is lost. The cover is a layered pop-up owned
//! by the main window (so always above it), filled with the still before the view hides; it takes no clicks, no keys
//! and never the focus.
//!
//! When it goes is decided by facts the app owns, never by reading pixels back (that only worked while a test's
//! recorder made the window's surface readable): the view's own window is really hidden (`IsWindowVisible`), and
//! after that the main window has drawn [`HOLD_FRAMES`] frame that draws the page area again. A view
//! that does not hide, or a window that draws no frames, ends it after [`COVER_MAX`]. It also goes at once when the
//! window moves or resizes, the page area moves, or another tab comes to the front ([`Cover::tab`]).

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{HWND, LPARAM, POINT, RECT, SIZE};
use windows_sys::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, ClientToScreen,
    CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, HGDIOBJ,
    ReleaseDC, ScreenToClient, SelectObject,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, EnumChildWindows, GetParent, GetWindowRect,
    IsWindowVisible, RegisterClassW, SW_SHOWNOACTIVATE, ShowWindow, ULW_ALPHA, UpdateLayeredWindow,
    WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT, WS_POPUP,
};

/// The longest a cover stays. It hides whatever the window draws over the page area (the bar, its dim, a menu, a
/// page), so a cover that cannot tell when to go must go soon.
pub const COVER_MAX: Duration = Duration::from_millis(150);

/// How many frames the main window must begin after the view is seen hidden before the cover goes. The tick that
/// sees the view hidden marks the page area to be drawn again and asks for a frame right after it noted the count,
/// so every frame that begins after that draws the still there. The hook counts a frame as it begins, and the frame
/// is drawn and presented in that same turn of the event loop, so by the next tick that sees the count grown, the
/// frame is on the window. One is enough; more only keep the cover over the overlay for longer.
pub const HOLD_FRAMES: u64 = 1;

/// The frames the main window began since the start (the window's event hook counts them, see [`frame_began`]).
static FRAMES: AtomicU64 = AtomicU64::new(0);

/// A frame of the main window begins (called from its `RedrawRequested` hook; never borrows the app's state).
pub fn frame_began() {
    FRAMES.fetch_add(1, Ordering::Relaxed);
}

fn frames() -> u64 {
    FRAMES.load(Ordering::Relaxed)
}

/// Why a cover goes, or None while it should stay. `hidden_from`: the frame count when the view was first seen
/// hidden.
pub fn verdict(
    elapsed: Duration,
    hidden_from: Option<u64>,
    frames_now: u64,
) -> Option<&'static str> {
    if hidden_from.is_some_and(|f| frames_now >= f + HOLD_FRAMES) {
        Some("landed")
    } else if elapsed >= COVER_MAX {
        Some("timeout")
    } else {
        None
    }
}

/// The still's pixels, 32-bit BGRA rows top down, as GDI takes them.
pub struct StillPixels {
    pub w: i32,
    pub h: i32,
    pub bgra: Vec<u8>,
}

impl StillPixels {
    pub fn of(img: &slint::Image) -> Option<StillPixels> {
        let px = img.to_rgba8()?;
        let w = i32::try_from(px.width()).ok()?;
        let h = i32::try_from(px.height()).ok()?;
        let mut bgra = Vec::with_capacity(px.as_slice().len() * 4);
        for p in px.as_slice() {
            bgra.extend_from_slice(&[p.b, p.g, p.r, 255]);
        }
        (w > 0 && h > 0).then_some(StillPixels { w, h, bgra })
    }

    /// The pixels stretched to `w` by `h` (nearest pixel), for a page area that changed size since the still was
    /// taken. The same pixels when the size is the same.
    pub fn sized(&self, w: i32, h: i32) -> Option<Vec<u8>> {
        if w <= 0 || h <= 0 || self.w <= 0 || self.h <= 0 {
            return None;
        }
        if (w, h) == (self.w, self.h) {
            return Some(self.bgra.clone());
        }
        let (sw, sh) = (i64::from(self.w), i64::from(self.h));
        let mut out = Vec::with_capacity(usize::try_from(w).ok()? * usize::try_from(h).ok()? * 4);
        for y in 0..i64::from(h) {
            let sy = (y * sh / i64::from(h)).min(sh - 1);
            for x in 0..i64::from(w) {
                let sx = (x * sw / i64::from(w)).min(sw - 1);
                let i = usize::try_from((sy * sw + sx) * 4).ok()?;
                out.extend_from_slice(self.bgra.get(i..i + 4)?);
            }
        }
        Some(out)
    }
}

/// A shown cover.
pub struct Cover {
    hwnd: HWND,
    pub shown_at: Instant,
    /// The tab whose still it shows: another tab in front ends it.
    pub tab: String,
    /// The page area it covers (client px of the owner), where the view's window is looked for.
    area: (i32, i32, i32, i32),
    /// The frame count when the view was first seen hidden.
    hidden_from: Option<u64>,
    /// Ms from the show until the view was seen hidden, for the e2e.
    pub hidden_after: Option<u64>,
    /// The view's window was seen shown when the cover showed (it is, the hide comes after), for the e2e: proof
    /// that the look for it finds it at all.
    pub view_at_show: bool,
}

const CLASS: &[u16] = &[
    b'F' as u16,
    b'b' as u16,
    b'S' as u16,
    b't' as u16,
    b'i' as u16,
    b'l' as u16,
    b'l' as u16,
    b'C' as u16,
    b'o' as u16,
    b'v' as u16,
    b'e' as u16,
    b'r' as u16,
    0,
];

impl Cover {
    /// Shows the still over the page area `(x, y, w, h)` (client px of `owner`), now, stretched when the area's
    /// size changed since the still was taken. Err with a reason when no cover could be shown (the view then hides
    /// as before). It sits just under `under` (the floating terminal's window, PR 26 review) when one shows, so that
    /// window is not painted over.
    pub fn show(
        owner: isize,
        tab: &str,
        (x, y, w, h): (i32, i32, i32, i32),
        still: &StillPixels,
        under: Option<isize>,
    ) -> Result<Cover, &'static str> {
        let px = still.sized(w, h).ok_or("no-area")?;
        let owner = owner as HWND;
        // SAFETY: plain Win32 calls on a window and GDI objects made here; every object made is let go before the
        // return, the window by `close` (or here on failure). The pixel copy stays inside the DIB's `w * h * 4`
        // (`px` is exactly that long).
        unsafe {
            let mut at = POINT { x, y };
            if ClientToScreen(owner, &raw mut at) == 0 {
                return Err("no-place");
            }
            let inst = GetModuleHandleW(std::ptr::null());
            let class = WNDCLASSW {
                lpfnWndProc: Some(DefWindowProcW),
                hInstance: inst,
                lpszClassName: CLASS.as_ptr(),
                ..std::mem::zeroed()
            };
            // A second register fails harmlessly (the class exists).
            RegisterClassW(&raw const class);
            let hwnd = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                CLASS.as_ptr(),
                std::ptr::null(),
                WS_POPUP,
                at.x,
                at.y,
                w,
                h,
                owner,
                std::ptr::null_mut(),
                inst,
                std::ptr::null(),
            );
            if hwnd.is_null() {
                return Err("no-window");
            }
            let screen = GetDC(std::ptr::null_mut());
            let dc = if screen.is_null() {
                std::ptr::null_mut()
            } else {
                CreateCompatibleDC(screen)
            };
            let mut ok = false;
            if !dc.is_null() {
                let mut bi: BITMAPINFO = std::mem::zeroed();
                bi.bmiHeader = BITMAPINFOHEADER {
                    biSize: u32::try_from(std::mem::size_of::<BITMAPINFOHEADER>()).unwrap_or(40),
                    biWidth: w,
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    ..std::mem::zeroed()
                };
                let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
                let bmp = CreateDIBSection(
                    dc,
                    &raw const bi,
                    DIB_RGB_COLORS,
                    &raw mut bits,
                    std::ptr::null_mut(),
                    0,
                );
                if !bmp.is_null() && !bits.is_null() {
                    std::ptr::copy_nonoverlapping(px.as_ptr(), bits.cast::<u8>(), px.len());
                    let old = SelectObject(dc, bmp as HGDIOBJ);
                    let size = SIZE { cx: w, cy: h };
                    let src = POINT { x: 0, y: 0 };
                    let blend = BLENDFUNCTION {
                        BlendOp: u8::try_from(AC_SRC_OVER).unwrap_or(0),
                        BlendFlags: 0,
                        SourceConstantAlpha: 255,
                        AlphaFormat: u8::try_from(AC_SRC_ALPHA).unwrap_or(1),
                    };
                    ok = UpdateLayeredWindow(
                        hwnd,
                        screen,
                        &raw const at,
                        &raw const size,
                        dc,
                        &raw const src,
                        0,
                        &raw const blend,
                        ULW_ALPHA,
                    ) != 0;
                    SelectObject(dc, old);
                }
                if !bmp.is_null() {
                    DeleteObject(bmp as HGDIOBJ);
                }
                DeleteDC(dc);
            }
            if !screen.is_null() {
                ReleaseDC(std::ptr::null_mut(), screen);
            }
            if !ok {
                DestroyWindow(hwnd);
                return Err("no-picture");
            }
            crate::click_guard::place_under(hwnd, under);
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            Ok(Cover {
                hwnd,
                shown_at: Instant::now(),
                tab: tab.to_string(),
                area: (x, y, w, h),
                hidden_from: None,
                hidden_after: None,
                view_at_show: view_shows(owner as isize, (x, y, w, h)),
            })
        }
    }

    /// Looks again (once per tick): notes when the view's window is first seen hidden, and says why the cover
    /// should go now ([`verdict`]), or None.
    pub fn look(&mut self, owner: isize) -> Option<&'static str> {
        if self.hidden_from.is_none() && !view_shows(owner, self.area) {
            self.hidden_from = Some(frames());
            self.hidden_after =
                Some(u64::try_from(self.shown_at.elapsed().as_millis()).unwrap_or(0));
        }
        verdict(self.shown_at.elapsed(), self.hidden_from, frames())
    }

    /// The cover's window (for the e2e's z-order check).
    pub fn hwnd(&self) -> isize {
        self.hwnd as isize
    }

    pub fn close(self) {
        // SAFETY: our own window, made in `show`.
        unsafe {
            DestroyWindow(self.hwnd);
        }
    }
}

/// Does `inner` cover at least half of `area` (both `(x, y, w, h)`)?
pub fn covers_most(area: (i32, i32, i32, i32), inner: (i32, i32, i32, i32)) -> bool {
    let (ax, ay, aw, ah) = area;
    let (ix, iy, iw, ih) = inner;
    let w = i64::from((ax + aw).min(ix + iw) - ax.max(ix)).max(0);
    let h = i64::from((ay + ah).min(iy + ih) - ay.max(iy)).max(0);
    aw > 0 && ah > 0 && w * h * 2 >= i64::from(aw) * i64::from(ah)
}

/// Is a window of the owner's own children (the page's view) still shown over most of the page area `area`
/// (client px)? The pages' views are the main window's only child windows; the front one fills the page area.
fn view_shows(owner: isize, area: (i32, i32, i32, i32)) -> bool {
    struct Acc {
        parent: HWND,
        area: (i32, i32, i32, i32),
        found: bool,
    }
    unsafe extern "system" fn each(hwnd: HWND, lparam: LPARAM) -> i32 {
        // SAFETY: `lparam` is the `&mut Acc` passed below, alive for the whole enumeration on this thread.
        let acc = unsafe { &mut *(lparam as *mut Acc) };
        // SAFETY: plain window queries on a handle the enumeration just gave.
        unsafe {
            if GetParent(hwnd) != acc.parent || IsWindowVisible(hwnd) == 0 {
                return 1;
            }
            let mut r: RECT = std::mem::zeroed();
            if GetWindowRect(hwnd, &raw mut r) == 0 {
                return 1;
            }
            let mut tl = POINT {
                x: r.left,
                y: r.top,
            };
            ScreenToClient(acc.parent, &raw mut tl);
            if covers_most(acc.area, (tl.x, tl.y, r.right - r.left, r.bottom - r.top)) {
                acc.found = true;
                return 0;
            }
        }
        1
    }
    let mut acc = Acc {
        parent: owner as HWND,
        area,
        found: false,
    };
    // SAFETY: `acc` outlives the call and the callback only runs inside it, on this thread.
    unsafe {
        EnumChildWindows(
            owner as HWND,
            Some(each),
            std::ptr::addr_of_mut!(acc) as LPARAM,
        );
    }
    acc.found
}

#[cfg(test)]
mod tests {
    use super::{COVER_MAX, HOLD_FRAMES, StillPixels, covers_most, verdict};
    use std::time::Duration;

    #[test]
    fn the_cover_goes_frames_after_the_hide_or_at_its_time_out() {
        let soon = Duration::from_millis(20);
        // The view still shows: it stays, however many frames come.
        assert_eq!(verdict(soon, None, 99), None);
        // Seen hidden at frame 10: it stays until HOLD_FRAMES more frames began.
        assert_eq!(verdict(soon, Some(10), 10), None);
        assert_eq!(verdict(soon, Some(10), 10 + HOLD_FRAMES - 1), None);
        assert_eq!(verdict(soon, Some(10), 10 + HOLD_FRAMES), Some("landed"));
        // A view that never hides, or a window that draws no frame, ends it by the time-out.
        assert_eq!(verdict(COVER_MAX, None, 0), Some("timeout"));
        assert_eq!(verdict(COVER_MAX, Some(10), 10), Some("timeout"));
        const {
            assert!(
                COVER_MAX.as_millis() <= 200,
                "short: the cover hides the overlay"
            )
        };
    }

    #[test]
    fn a_view_window_counts_when_it_fills_most_of_the_page_area() {
        let area = (100, 50, 1000, 800);
        assert!(covers_most(area, area));
        assert!(covers_most(area, (98, 48, 1004, 804)));
        // A popup of an extension, or a window elsewhere.
        assert!(!covers_most(area, (700, 60, 360, 480)));
        assert!(!covers_most(area, (2000, 50, 1000, 800)));
        assert!(!covers_most((0, 0, 0, 0), area));
    }

    #[test]
    fn a_still_of_another_size_is_stretched_to_the_area() {
        // 2 x 1: red, blue (BGRA).
        let s = StillPixels {
            w: 2,
            h: 1,
            bgra: vec![0, 0, 255, 255, 255, 0, 0, 255],
        };
        assert_eq!(s.sized(2, 1), Some(s.bgra.clone()));
        let big = s.sized(4, 2).expect("stretched");
        assert_eq!(big.len(), 4 * 2 * 4);
        assert_eq!(&big[0..4], &[0, 0, 255, 255]);
        assert_eq!(&big[12..16], &[255, 0, 0, 255]);
        assert_eq!(&big[16..20], &[0, 0, 255, 255]);
        assert_eq!(s.sized(0, 5), None);
    }
}
