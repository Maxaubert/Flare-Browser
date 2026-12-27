//! A page in full screen (issue 132): the window covers its monitor, only the page shows (`page-full` in `app.slint`),
//! and a banner says which site it is and that Escape leaves it.
//!
//! The shell says which page is in full screen ([`crate::shell::Shell::page_full`]); [`Ctl::sync_page_full`] is the
//! one place that follows it. The banner copies Chrome's: "example.com – To exit full screen, press [Esc]" near the top
//! centre, in over [`IN_MS`], there for [`STAY_MS`], out over [`OUT_MS`]. It is a window of its own (layered, no clicks,
//! no keys, never the focus), never a script in the page: a page could fake or hide that.
//!
//! F11 does the same to the window for every page (`bars-hidden` in `app.slint`): the bars go, while the find bar and the
//! docked terminal, rows of their own, stay. A page may go into full screen inside it, and comes back to it. The
//! pointer at the top edge brings F11's banner back, and a click on it ends the full screen ([`Ctl::full_edge_tick`]).
//! The banner also says what the hidden bars would have shown: the zoom, a bookmark ([`Ctl::say_in_full`]).
//!
//! The change itself happens behind black, as in Chrome (`fb_win::shroud`): the monitor fades to black over
//! [`BLACK_MS`] ([`BLACK_LEAVE_MS`] on the way out), the window changes, the black stays [`SETTLE_MS`] while the page draws at its new size, then fades out
//! over [`LIFT_MS`]. With Windows' animations off there is no fade.
//!
//! Under `--e2e` there is no black and the window's mode is never changed (it would pull the parked window onto the screen): the layout, the
//! banner and the wanted mode are what the e2e reads (`full` in the state).

use std::time::{Duration, Instant};

use slint::ComponentHandle;
use windows_sys::Win32::Foundation::{HWND, POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    ANTIALIASED_QUALITY, CLIP_DEFAULT_PRECIS, ClientToScreen, CreateCompatibleDC, CreateFontW,
    DEFAULT_CHARSET, DEFAULT_PITCH, DT_CALCRECT, DT_NOPREFIX, DT_SINGLELINE, DeleteDC,
    DeleteObject, DrawTextW, FW_NORMAL, GdiFlush, HDC, HGDIOBJ, OUT_DEFAULT_PRECIS, SelectObject,
    SetBkMode, SetTextColor, TRANSPARENT,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DestroyWindow, GWL_EXSTYLE, GetClientRect, GetCursorPos, GetForegroundWindow,
    GetWindowLongPtrW, SW_SHOWNOACTIVATE, SetWindowLongPtrW, ShowWindow, WS_EX_TRANSPARENT,
};

use crate::shell::{Omni, Said};
use crate::term_glue::hwnd_of_window;
use crate::{AppWindow, Ctl, with_win};
use fb_win::layered;

/// Chrome's times.
const IN_MS: u64 = 350;
const STAY_MS: u64 = 3_800;
const OUT_MS: u64 = 700;
/// How long a word about what the person just did stays.
const SAY_MS: u64 = 1_200;
/// How long a sentence stays that nothing else in the window says: it has to be noticed first.
const TELL_MS: u64 = 5_000;
/// The top edge that brings F11's banner back, and how far under the banner the pointer may go (logical px).
const EDGE: f32 = 2.0;
const NEAR: f32 = 24.0;
/// The black: its way in, the margin after it before the window changes, how long it stays after that, its way out.
/// Prism X's times (its cover first lifted after 60 ms, which was too soon: the resize showed).
/// The way in is shorter when the full screen ends: the engine has laid the page out as an ordinary one by then, still as
/// big as the monitor, and that shows until it is black.
const BLACK_MS: u32 = 150;
const BLACK_LEAVE_MS: u32 = 80;
const BLACK_MARGIN_MS: u64 = 40;
const SETTLE_MS: u64 = 320;
const LIFT_MS: u32 = 280;
/// How far under the window's top edge the banner rests, and how far it moves on its way in and out (logical px).
const TOP: f32 = 45.0;
const TRAVEL: f32 = 24.0;
/// The banner's ground, and how much of the page shows through it.
const GROUND: [u8; 3] = [0x1b, 0x1b, 0x1d];
const GROUND_ALPHA: f32 = 0.88;
/// The longest site name shown; of a longer one the end stays (it is the part that says whose site it is).
const SITE_MAX: usize = 60;

const F11_WORDS: &str = "To exit full screen, press";
const F11_CLICK_WORDS: &str = "Click here to exit full screen, or press";
/// What F11's banners say first in a private window: its sign in the top row is hidden.
const PRIVATE_WORDS: &str = "Private window \u{2013} ";

const CLASS: &[u16] = &[b'F' as u16, b'b' as u16, b'F' as u16, b's' as u16, 0];

/// The window's side of a page in full screen.
#[derive(Default)]
pub(crate) struct FullUi {
    /// The window shows only the page now.
    pub(crate) on: bool,
    /// The window covers its monitor and has no bars now: for that page, or for F11.
    pub(crate) wide: bool,
    /// F11's full screen, as last followed, and whether its banner is still to be shown.
    f11: bool,
    greet: bool,
    /// The page the banner was last shown for, and its site: another one gets the banner again.
    told: Option<(String, String)>,
    /// The page last in full screen, kept until the window is back.
    page: Option<String>,
    banner: Option<Banner>,
    timer: slint::Timer,
    /// The full screen ends for the terminal, which takes the keys once the window is back.
    for_terminal: bool,
    /// The screen is black, or on its way there, for a change of the window.
    black: bool,
    /// The next step of that: the window's change, then the black's way out.
    swap: slint::Timer,
}

/// The site the banner names for a page at `url`. A page made by another one (`blob:`) is that one's; a page with no
/// site of its own (`data:`, a file) is said to be just a page, never left out.
fn site_of(url: &str) -> String {
    let inner = ["blob:", "filesystem:"]
        .iter()
        .find_map(|p| url.strip_prefix(p))
        .unwrap_or(url);
    let host = crate::page_look::host_of(inner);
    if host.is_empty() {
        "This page".to_string()
    } else {
        host
    }
}

/// The banner's words before the key.
fn words(site: &str) -> String {
    let n = site.chars().count();
    let site: String = if n > SITE_MAX {
        let end: String = site.chars().skip(n - SITE_MAX + 1).collect();
        format!("\u{2026}{end}")
    } else {
        site.to_string()
    };
    format!("{site} \u{2013} To exit full screen, press")
}

/// What a banner is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// How to leave the full screen that just began.
    Leave,
    /// The same, for as long as the pointer is near it, and a click on it leaves.
    Click,
    /// What the person just did.
    Say,
    /// The same, as a sentence that nothing else says.
    Tell,
}

impl Kind {
    fn stay(self) -> u64 {
        match self {
            Kind::Leave => STAY_MS,
            Kind::Click => 0,
            Kind::Say => SAY_MS,
            Kind::Tell => TELL_MS,
        }
    }

    /// The kind of the banner for `s`.
    fn of(s: Said) -> Self {
        match s {
            Said::Zoom(_) | Said::Bookmark(_) => Kind::Say,
            Said::CannotFloat | Said::NoAgent | Said::WindowLimit | Said::RoomsCame => Kind::Tell,
        }
    }

    fn says(self) -> bool {
        matches!(self, Kind::Say | Kind::Tell)
    }
}

/// F11's `words`, in a private window with its sign.
fn f11_words(words: &str, private: bool) -> String {
    let sign = if private { PRIVATE_WORDS } else { "" };
    format!("{sign}{words}")
}

/// Whether the pointer at `(x, y)` of a window `w` wide wants F11's banner: at the top edge, or, while it shows, not far
/// under it (`foot`: its lower edge).
fn at_edge((x, y): (i32, i32), w: i32, foot: Option<i32>, scale: f32) -> bool {
    let reach = foot.map_or(EDGE * scale, |f| f as f32 + NEAR * scale);
    (0..w).contains(&x) && y >= 0 && y as f32 <= reach
}

/// The words for what the person just did.
fn said(s: Said) -> String {
    match s {
        Said::Zoom(percent) => format!("Zoom {percent}%"),
        Said::Bookmark(true) => "Bookmark added".into(),
        Said::Bookmark(false) => "Bookmark removed".into(),
        Said::CannotFloat => "No video here can float".into(),
        Said::NoAgent => "No AI tool is running".into(),
        Said::WindowLimit => "No more windows can open".into(),
        Said::RoomsCame => "The closed window's rooms are here now".into(),
    }
}

/// How much of the banner shows `ms` after its start (0 to 1), when it stays for `stay`. None once it is over. With
/// reduced motion it is there or it is not.
fn shown_at(ms: u64, stay: u64, reduced: bool) -> Option<f32> {
    if ms >= IN_MS + stay + OUT_MS {
        return None;
    }
    if reduced {
        return Some(1.0);
    }
    let ease = |t: f32| 1.0 - (1.0 - t).powi(3);
    Some(if ms < IN_MS {
        ease(ms as f32 / IN_MS as f32)
    } else if ms < IN_MS + stay {
        1.0
    } else {
        1.0 - ease((ms - IN_MS - stay) as f32 / OUT_MS as f32)
    })
}

/// The signed distance of a point from a rounded box (negative inside).
fn rounded(px: f32, py: f32, (x, y, w, h): (f32, f32, f32, f32), r: f32) -> f32 {
    let qx = (px - x - w / 2.0).abs() - w / 2.0 + r;
    let qy = (py - y - h / 2.0).abs() - h / 2.0 + r;
    qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - r
}

/// The drawn banner: premultiplied BGRA, top down.
struct Picture {
    w: i32,
    h: i32,
    px: Vec<u8>,
}

impl Picture {
    /// The banner for `words` and the key `key` ("": none), in `font` at the window's scale.
    fn draw(words: &str, key: &str, font: &str, scale: f32) -> Option<Picture> {
        let s = |v: f32| (v * scale).round();
        let mut text: Vec<u16> = words.encode_utf16().collect();
        let mut key: Vec<u16> = key.encode_utf16().collect();
        let face: Vec<u16> = font.encode_utf16().chain(Some(0)).collect();
        let flags = DT_SINGLELINE | DT_NOPREFIX;
        // SAFETY: GDI objects made and let go here; the texts live for the calls and their lengths are given; the
        // slice covers the DIB's `w * h * 4` bytes and is copied before the bitmap goes.
        unsafe {
            let dc = CreateCompatibleDC(std::ptr::null_mut());
            if dc.is_null() {
                return None;
            }
            let f = CreateFontW(
                -(s(16.0) as i32),
                0,
                0,
                0,
                FW_NORMAL as i32,
                0,
                0,
                0,
                u32::from(DEFAULT_CHARSET),
                u32::from(OUT_DEFAULT_PRECIS),
                u32::from(CLIP_DEFAULT_PRECIS),
                u32::from(ANTIALIASED_QUALITY),
                u32::from(DEFAULT_PITCH),
                face.as_ptr(),
            );
            let old_font = SelectObject(dc, f as HGDIOBJ);
            let size = |dc: HDC, t: &mut Vec<u16>| {
                // Its pointer is to nothing then, which GDI reads.
                if t.is_empty() {
                    return (0, 0);
                }
                let mut r: RECT = std::mem::zeroed();
                DrawTextW(
                    dc,
                    t.as_mut_ptr(),
                    i32::try_from(t.len()).unwrap_or(0),
                    &raw mut r,
                    flags | DT_CALCRECT,
                );
                (r.right - r.left, r.bottom - r.top)
            };
            let (tw, th) = size(dc, &mut text);
            let (kw, kh) = size(dc, &mut key);
            let (pad_x, pad_y, gap, cap_x, cap_y) = (
                s(22.0) as i32,
                s(16.0) as i32,
                s(10.0) as i32,
                s(9.0) as i32,
                s(4.0) as i32,
            );
            let cap = (!key.is_empty()).then_some((
                pad_x + tw + gap,
                pad_y - cap_y,
                kw + 2 * cap_x,
                kh + 2 * cap_y,
            ));
            let end = cap.map_or(pad_x + tw, |c| c.0 + c.2);
            let (w, h) = (end + pad_x, th + 2 * pad_y);
            let mut out = None;
            if let Some((bmp, bits)) = layered::dib32(dc, w, h) {
                let old_bmp = SelectObject(dc, bmp as HGDIOBJ);
                // White on the DIB's black: a pixel's brightness is how much of it the letters cover.
                SetBkMode(dc, TRANSPARENT as i32);
                SetTextColor(dc, 0x00ff_ffff);
                let key_x = cap.map_or(0, |c| c.0 + cap_x);
                for (t, x, tw) in [(&mut text, pad_x, tw), (&mut key, key_x, kw)] {
                    if t.is_empty() {
                        continue;
                    }
                    let mut at = RECT {
                        left: x,
                        top: pad_y,
                        right: x + tw,
                        bottom: h,
                    };
                    let n = i32::try_from(t.len()).unwrap_or(0);
                    DrawTextW(dc, t.as_mut_ptr(), n, &raw mut at, flags);
                }
                GdiFlush();
                let len = usize::try_from(w).unwrap_or(0) * usize::try_from(h).unwrap_or(0) * 4;
                let ink = std::slice::from_raw_parts(bits, len);
                out = Some(Picture {
                    w,
                    h,
                    px: compose(w, h, ink, cap, scale),
                });
                SelectObject(dc, old_bmp);
                DeleteObject(bmp as HGDIOBJ);
            }
            SelectObject(dc, old_font);
            DeleteObject(f as HGDIOBJ);
            DeleteDC(dc);
            out
        }
    }

    /// The picture with only `part` (0 to 1) of its strength.
    fn faded(&self, part: f32) -> Vec<u8> {
        let k = (part.clamp(0.0, 1.0) * 256.0) as u32;
        self.px
            .iter()
            .map(|&c| u8::try_from((u32::from(c) * k) >> 8).unwrap_or(255))
            .collect()
    }
}

/// The rounded dark ground, the key's outline `cap` (x, y, w, h) and the letters (`ink`: white on black, BGRA).
fn compose(w: i32, h: i32, ink: &[u8], cap: Option<(i32, i32, i32, i32)>, scale: f32) -> Vec<u8> {
    let mut out = vec![0u8; ink.len()];
    let whole = (0.0, 0.0, w as f32, h as f32);
    let cap = cap.map(|c| (c.0 as f32, c.1 as f32, c.2 as f32, c.3 as f32));
    let line = scale.max(1.0);
    let row = usize::try_from(w).unwrap_or(1).max(1);
    for (i, px) in out.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let (x, y) = ((i % row) as f32 + 0.5, (i / row) as f32 + 0.5);
        let ground = (0.5 - rounded(x, y, whole, 8.0 * scale)).clamp(0.0, 1.0) * GROUND_ALPHA;
        let edge = cap.map_or(0.0, |cap| {
            let d = rounded(x, y, cap, 4.0 * scale);
            (0.5 - d).clamp(0.0, 1.0) * (d + line + 0.5).clamp(0.0, 1.0) * 0.7
        });
        let white = (f32::from(ink[i * 4 + 1]) / 255.0).max(edge);
        for (k, c) in px.iter_mut().take(3).enumerate() {
            let v = 255.0 * white + f32::from(GROUND[2 - k]) * ground * (1.0 - white);
            *c = v.round().clamp(0.0, 255.0) as u8;
        }
        px[3] = ((white + ground * (1.0 - white)) * 255.0)
            .round()
            .clamp(0.0, 255.0) as u8;
    }
    out
}

/// The banner while it shows. Its window goes with it.
struct Banner {
    hwnd: HWND,
    owner: isize,
    pic: Picture,
    text: String,
    key: &'static str,
    kind: Kind,
    /// The pointer is near it (`Kind::Click`): it stays.
    near: bool,
    /// The left button was down at the last look.
    was_down: bool,
    scale: f32,
    since: Instant,
    reduced: bool,
    /// The box it was last drawn at, client px of the owner.
    at: (i32, i32),
}

impl Banner {
    fn show(
        owner: isize,
        (kind, text, key): (Kind, String, &'static str),
        font: &str,
        scale: f32,
        reduced: bool,
    ) -> Option<Banner> {
        let pic = Picture::draw(&text, key, font, scale)?;
        let hwnd = layered::create_overlay(CLASS, owner, (0, 0, pic.w, pic.h))?;
        if kind == Kind::Click {
            // SAFETY: our own window, made above: this one takes the clicks on it, and still never the keys.
            unsafe {
                let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex & !(WS_EX_TRANSPARENT as isize));
            }
        }
        let mut b = Banner {
            hwnd,
            owner,
            pic,
            text,
            key,
            kind,
            near: kind == Kind::Click,
            was_down: true,
            scale,
            since: Instant::now(),
            reduced,
            at: (0, 0),
        };
        b.step();
        // SAFETY: our own window, made above.
        unsafe { ShowWindow(b.hwnd, SW_SHOWNOACTIVATE) };
        Some(b)
    }

    /// Draws it as it is now, over the owner's client area as that is now. False when it is over.
    fn step(&mut self) -> bool {
        let mut ms = u64::try_from(self.since.elapsed().as_millis()).unwrap_or(u64::MAX);
        if self.near && ms > IN_MS {
            self.hold();
            ms = IN_MS;
        }
        let Some(part) = shown_at(ms, self.kind.stay(), self.reduced) else {
            return false;
        };
        let owner = self.owner as HWND;
        // SAFETY: plain queries on the live owner window.
        let (origin, client) = unsafe {
            let mut p = POINT { x: 0, y: 0 };
            let mut r: RECT = std::mem::zeroed();
            if ClientToScreen(owner, &raw mut p) == 0 || GetClientRect(owner, &raw mut r) == 0 {
                return false;
            }
            (p, r)
        };
        self.at = (
            (client.right - self.pic.w) / 2,
            ((TOP - TRAVEL * (1.0 - part)) * self.scale).round() as i32,
        );
        let at = POINT {
            x: origin.x + self.at.0,
            y: origin.y + self.at.1,
        };
        let px = self.pic.faded(part);
        layered::put_pixels(self.hwnd as isize, at, self.pic.w, self.pic.h, &px).is_ok()
    }

    /// It is all the way in, from now on.
    fn hold(&mut self) {
        let now = Instant::now();
        self.since = now.checked_sub(Duration::from_millis(IN_MS)).unwrap_or(now);
    }

    /// A press of the left button on it, since the last look.
    fn pressed(&mut self) -> bool {
        // SAFETY: a plain input query.
        let down = unsafe { GetAsyncKeyState(i32::from(VK_LBUTTON)) } < 0;
        let new = down && !std::mem::replace(&mut self.was_down, down);
        new && pointer_in(self.owner).is_some_and(|((x, y), _)| {
            (self.at.0..self.at.0 + self.pic.w).contains(&x)
                && (self.at.1..self.at.1 + self.pic.h).contains(&y)
        })
    }
}

/// The pointer in the client area of the window `owner`, and that area's width (px); None: not over it.
fn pointer_in(owner: isize) -> Option<((i32, i32), i32)> {
    let mut p = POINT { x: 0, y: 0 };
    let mut o = POINT { x: 0, y: 0 };
    let mut r = RECT::default();
    // SAFETY: plain queries on the live owner window and the pointer.
    let ok = unsafe {
        GetCursorPos(&raw mut p) != 0
            && ClientToScreen(owner as HWND, &raw mut o) != 0
            && GetClientRect(owner as HWND, &raw mut r) != 0
    };
    let (x, y) = (p.x - o.x, p.y - o.y);
    (ok && x >= 0 && y >= 0 && x < r.right && y < r.bottom).then_some(((x, y), r.right))
}

impl Drop for Banner {
    fn drop(&mut self) {
        // SAFETY: our own window, made in `show`; only here is it destroyed.
        unsafe { DestroyWindow(self.hwnd) };
    }
}

impl Ctl {
    /// Follows the shell: a page went into or out of full screen, or F11 was pressed.
    pub(crate) fn sync_page_full(&mut self, app: &AppWindow) {
        // A question the page asks opens beside the page, where nothing shows now: the full screen ends for it.
        if self.shell.page_full().is_some() && self.shell.view().perm_drawer.open {
            self.shell.end_full();
        }
        let page = self.shell.page_full().map(|id| {
            let url = self.shell.page_of(id).map_or("", |p| p.url.as_str());
            (id.to_string(), site_of(url))
        });
        let f11 = self.shell.browser_full();
        if page == self.win.full.told && f11 == self.win.full.f11 {
            return;
        }
        self.win.full.told.clone_from(&page);
        // The banner says how to leave F11's full screen once, as it begins.
        self.win.full.greet = f11 && (!self.win.full.f11 || self.win.full.greet);
        self.win.full.f11 = f11;
        if let Some((id, _)) = &page {
            self.win.full.page = Some(id.clone());
        }
        let wide = self.shell.bars_hidden();
        if page.is_none() {
            self.win.full.timer.stop();
            self.win.full.banner = None;
        } else if self.win.full.on && !self.win.full.black {
            // Another page took the full screen over.
            self.show_full_banner(app);
        }
        if page.is_some() == self.win.full.on && wide == self.win.full.wide && !self.win.full.black
        {
            return;
        }
        self.hide_tip();
        self.end_tab_slide("full screen");
        if wide {
            self.close_menus();
            self.dl_popup_gone();
        }
        // A video in F11's full screen moves nothing but the page: the window is there already.
        let stays = wide == self.win.full.wide && !self.win.full.black;
        if stays || self.e2e || crate::glow::reduced_motion() {
            self.full_swap(app);
            self.show_full_banner(app);
            return;
        }
        // A change of mind while it is black (or going black) goes on from there.
        self.win.full.black = true;
        let black = if wide { BLACK_MS } else { BLACK_LEAVE_MS };
        fb_win::shroud::raise(self.win.hwnd, black);
        self.full_later(u64::from(black) + BLACK_MARGIN_MS, |c, app| {
            c.full_swap(app);
            c.full_later(SETTLE_MS, |c, app| {
                c.win.full.black = false;
                fb_win::shroud::lift(LIFT_MS);
                c.show_full_banner(app);
            });
        });
    }

    /// Does `then` after `ms`, in place of the step that was waiting.
    fn full_later(&mut self, ms: u64, then: fn(&mut Ctl, &AppWindow)) {
        let win = self.win_id;
        self.win.full.swap.start(
            slint::TimerMode::SingleShot,
            Duration::from_millis(ms),
            move || {
                with_win(win, move |c| {
                    if let Some(app) = c.win.app.upgrade() {
                        then(c, &app);
                    }
                });
            },
        );
    }

    /// The full screen that just ended did so for the docked terminal: it is out of sight until the window is back, and
    /// takes the keys then.
    pub(crate) fn full_leaves_for_terminal(&mut self) {
        self.win.full.for_terminal = self.win.full.on;
    }

    /// The window goes into or out of full screen, as the shell says now.
    fn full_swap(&mut self, app: &AppWindow) {
        let on = self.shell.page_full().is_some();
        let wide = self.shell.bars_hidden();
        let (was_on, was_wide) = (self.win.full.on, self.win.full.wide);
        self.win.full.on = on;
        self.win.full.wide = wide;
        app.set_page_full(on);
        app.set_bars_hidden(wide);
        if wide != was_wide && !self.e2e {
            app.window().set_fullscreen(wide);
        }
        if std::mem::take(&mut self.win.full.for_terminal) && was_on && !on {
            self.win.full.page = None;
            self.focus_terminal();
        } else if on != was_on {
            // On the way out the page takes the keys only when nothing else has them by now; typed address text stays.
            let page_has_keys = on || {
                let taken = self.keys_taken(app) || self.keys_in_own_window();
                let was = self.win.full.page.take();
                was.is_some_and(|id| self.shell.page_keys_after_full(&id, taken))
            };
            if self.real_focus && page_has_keys {
                self.shell.focus_page();
            }
        } else if wide && !was_wide && crate::address_held(app) {
            // The address field had the keys, and is hidden now.
            app.invoke_blur_address();
            // On purpose, as with `UiAct::FocusPage`: a fresh new tab's page may keep them.
            self.shell.touch_front();
            if self.real_focus {
                self.shell.focus_page();
            }
        }
    }

    /// The address field (typed text counts too), the find bar or the terminal has the keys.
    pub(crate) fn keys_taken(&self, app: &AppWindow) -> bool {
        // The terminal's own window: its find field too, and the body of one just made that Windows has yet to show.
        let detached = self.win.term.window.as_ref().is_some_and(|w| {
            w.get_term_focused()
                || hwnd_of_window(w.window()).is_some_and(fb_win::system_caret::has_focus)
        });
        detached
            || self.chat.typing(self.win_id)
            || crate::address_held(app)
            || app.get_find_focused()
            || app.get_term_focused()
    }

    /// The person types in one of this window's own small windows: the centered bar, the quick message bar, or an agent's
    /// card (its reply, its Other field). An open bar counts with another app in front too: it gets the keys back.
    pub(crate) fn keys_in_own_window(&self) -> bool {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow;
        // SAFETY: only reads which of this thread's windows is active.
        let active = unsafe { GetActiveWindow() } as isize;
        [self.shell.omni(), self.shell.quick()].contains(&Omni::Open)
            || self.win.card.has_keys(active)
    }

    /// The banner for the page in full screen now, if any, or for F11's full screen that just began.
    fn show_full_banner(&mut self, app: &AppWindow) {
        let greet = std::mem::take(&mut self.win.full.greet);
        let what = match &self.win.full.told {
            Some((_, site)) => (Kind::Leave, words(site), "Esc"),
            None if greet => (
                Kind::Leave,
                f11_words(F11_WORDS, self.shell.private()),
                "F11",
            ),
            None => return,
        };
        self.show_banner(app, what);
    }

    /// What the person just did, when nothing else in the window says it: the bars are hidden, or, for the zoom, the
    /// address field has no room for its chip. What nothing in the bars says is said in any case. Never in place of the banner that names a page in full screen.
    pub(crate) fn say_in_full(&mut self, app: &AppWindow) {
        let Some(s) = self.shell.take_said() else {
            return;
        };
        let hidden = self.win.full.wide && !self.win.full.black;
        let no_chip = matches!(s, Said::Zoom(_)) && !app.get_zoom_fits();
        let always = Kind::of(s) == Kind::Tell;
        let named = self.win.full.told.is_some()
            && (self.win.full.banner.as_ref()).is_some_and(|b| b.kind == Kind::Leave);
        if !(hidden || no_chip || always) || named {
            return;
        }
        // The next step of a zoom takes the place of the one before, with no new way in.
        let again = (self.win.full.banner.as_ref()).is_some_and(|b| b.kind.says());
        self.show_banner(app, (Kind::of(s), said(s), ""));
        if let Some(b) = self.win.full.banner.as_mut().filter(|_| again) {
            b.hold();
            b.step();
        }
    }

    /// F11's way out for the mouse: the pointer at the window's top edge brings the banner, a click on it leaves.
    pub(crate) fn full_edge_tick(&mut self) {
        if self.e2e || !self.win.full.f11 || self.win.full.told.is_some() || self.win.full.black {
            return;
        }
        // SAFETY: a plain query.
        let front = unsafe { GetForegroundWindow() } as isize;
        // The window's own bars are windows too, in front while they are open.
        let front = front == self.win.hwnd
            || [self.win.owin.hwnd, self.win.qwin.hwnd].contains(&Some(front));
        let at = pointer_in(self.win.hwnd).filter(|_| front);
        let banner = self.win.full.banner.as_ref();
        let foot = banner
            .filter(|b| b.kind == Kind::Click)
            .map(|b| b.at.1 + b.pic.h);
        let scale = self
            .win
            .app
            .upgrade()
            .map_or(1.0, |a| a.window().scale_factor());
        self.full_edge(at.is_some_and(|(p, w)| at_edge(p, w, foot, scale)));
    }

    /// The pointer is at the top edge, or near the banner it brought (the e2e says so itself).
    pub(crate) fn full_edge(&mut self, near: bool) {
        let clicks = |b: &Banner| b.kind == Kind::Click;
        if let Some(b) = self.win.full.banner.as_mut().filter(|b| clicks(b)) {
            if near && !b.near {
                b.hold();
            }
            b.near = near;
        } else if near && let Some(app) = self.win.app.upgrade() {
            let words = f11_words(F11_CLICK_WORDS, self.shell.private());
            self.show_banner(&app, (Kind::Click, words, "F11"));
            self.write_state();
        }
    }

    /// A click on the banner the pointer brought.
    pub(crate) fn full_banner_click(&mut self) {
        if (self.win.full.banner.as_ref()).is_some_and(|b| b.kind == Kind::Click) {
            self.shell.leave_browser_full();
            self.sync();
        }
    }

    fn show_banner(&mut self, app: &AppWindow, what: (Kind, String, &'static str)) {
        let font = app.global::<crate::Theme>().get_font_ui().to_string();
        let reduced = !self.e2e && crate::glow::reduced_motion();
        let scale = app.window().scale_factor();
        self.win.full.banner = Banner::show(self.win.hwnd, what, &font, scale, reduced);
        if self.win.full.banner.is_none() {
            log::warn!("the full screen banner could not show");
            return;
        }
        let win = self.win_id;
        self.win.full.timer.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(16),
            move || {
                with_win(win, |c| {
                    let click = |b: &mut Banner| b.kind == Kind::Click && b.pressed();
                    if !c.e2e && c.win.full.banner.as_mut().is_some_and(click) {
                        c.full_banner_click();
                        return;
                    }
                    if !c.win.full.banner.as_mut().is_some_and(Banner::step) {
                        c.win.full.timer.stop();
                        c.win.full.banner = None;
                        c.write_state();
                    }
                });
            },
        );
    }

    /// What the e2e reads.
    pub(crate) fn page_full_json(&self, app: &AppWindow) -> serde_json::Value {
        serde_json::json!({
            "page": self.shell.page_full(),
            "on": self.win.full.on,
            "drawn": app.get_page_full(),
            "f11": self.shell.browser_full(),
            "bars_hidden": app.get_bars_hidden(),
            "window_mode": app.window().is_fullscreen(),
            "banner": self.win.full.banner.as_ref().map(|b| serde_json::json!({
                "text": b.text,
                "key": b.key,
                "clicks": b.kind == Kind::Click,
                "box": [b.at.0, b.at.1, b.pic.w, b.pic.h],
            })),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_words_name_the_site_and_keep_the_end_of_a_long_one() {
        assert_eq!(
            words("example.com"),
            "example.com \u{2013} To exit full screen, press"
        );
        let long = format!("{}.example.com", "a".repeat(200));
        let w = words(&long);
        assert!(w.starts_with('\u{2026}') && w.contains(".example.com \u{2013}"));
        assert!(w.chars().count() < 100);
    }

    #[test]
    fn every_page_is_named() {
        assert_eq!(site_of("https://www.example.com/watch?v=1"), "example.com");
        assert_eq!(site_of("blob:https://example.com/1234-5678"), "example.com");
        for url in [
            "data:text/html,hi",
            "about:blank",
            "blob:null/1234",
            "file:///C:/a.html",
            "",
        ] {
            assert_eq!(site_of(url), "This page", "{url}");
        }
    }

    #[test]
    fn it_comes_stays_and_goes_in_chromes_times() {
        let shown = |ms, reduced| shown_at(ms, Kind::Leave.stay(), reduced);
        assert_eq!(shown(0, false), Some(0.0));
        assert_eq!(shown(IN_MS, false), Some(1.0));
        assert_eq!(shown(IN_MS + STAY_MS - 1, false), Some(1.0));
        let going = shown(IN_MS + STAY_MS + OUT_MS / 2, false).unwrap();
        assert!(going > 0.0 && going < 0.5, "{going}");
        assert_eq!(shown(IN_MS + STAY_MS + OUT_MS, false), None);
        assert_eq!(shown(0, true), Some(1.0));
    }

    #[test]
    fn a_sentence_stays_longer_than_a_zoom() {
        for (s, ms) in [
            (Said::Zoom(125), 1_200),
            (Said::Bookmark(true), 1_200),
            (Said::CannotFloat, 5_000),
            (Said::WindowLimit, 5_000),
            (Said::RoomsCame, 5_000),
        ] {
            assert_eq!(Kind::of(s).stay(), ms, "{s:?}");
        }
    }

    #[test]
    fn f11_says_that_a_window_is_private() {
        assert_eq!(f11_words(F11_WORDS, false), F11_WORDS);
        assert_eq!(
            f11_words(F11_WORDS, true),
            "Private window \u{2013} To exit full screen, press"
        );
    }

    #[test]
    fn the_top_edge_brings_the_banner_and_the_pointer_near_it_keeps_it() {
        let at = |x, y, foot| at_edge((x, y), 1000, foot, 1.5);
        assert!(at(0, 0, None) && at(999, 3, None));
        assert!(!at(500, 4, None) && !at(-1, 0, None) && !at(1000, 0, None) && !at(500, -1, None));
        // It shows, down to 120: the way to it does not lose it.
        assert!(at(500, 60, Some(120)) && at(500, 156, Some(120)));
        assert!(!at(500, 157, Some(120)));
    }

    #[test]
    fn the_picture_is_premultiplied_with_clear_corners_letters_and_a_key() {
        for scale in [1.0, 1.5, 2.0] {
            let p =
                Picture::draw(&words("example.com"), "Esc", "Segoe UI", scale).expect("a picture");
            let f11 = Picture::draw("To exit full screen, press", "F11", "Segoe UI", scale)
                .expect("a picture");
            let click =
                Picture::draw(F11_CLICK_WORDS, "F11", "Segoe UI", scale).expect("a picture");
            let private =
                Picture::draw(&f11_words(F11_CLICK_WORDS, true), "F11", "Segoe UI", scale)
                    .expect("a picture");
            assert!(private.w > click.w);
            let zoom = Picture::draw(&said(Said::Zoom(125)), "", "Segoe UI", scale)
                .expect("a picture with no key");
            assert_eq!([f11.h, click.h, zoom.h], [p.h; 3]);
            assert!(zoom.w < f11.w / 2);
            assert!(f11.w > f11.h * 4 && f11.w < p.w);
            if let Ok(dir) = std::env::var("FB_LOOK_SHOT_DIR") {
                // BGRA to RGBA, on the picture's own dark.
                for (name, pic) in [
                    ("f11", &f11),
                    ("click", &click),
                    ("private", &private),
                    ("zoom", &zoom),
                ] {
                    let px: Vec<u8> = (pic.px.as_chunks::<4>().0.iter())
                        .flat_map(|c| [c[2], c[1], c[0], c[3]])
                        .collect();
                    let name = format!("banner-{name}-{scale}.png");
                    let file = std::fs::File::create(std::path::Path::new(&dir).join(name))
                        .expect("png file");
                    let mut enc = png::Encoder::new(file, pic.w as u32, pic.h as u32);
                    enc.set_color(png::ColorType::Rgba);
                    enc.set_depth(png::BitDepth::Eight);
                    enc.write_header()
                        .expect("png header")
                        .write_image_data(&px)
                        .expect("png data");
                }
            }
            assert_eq!(p.px.len(), (p.w * p.h * 4) as usize);
            assert!(p.w > p.h * 4);
            let all = p.px.as_chunks::<4>().0;
            for c in all {
                assert!(c[0] <= c[3] && c[1] <= c[3] && c[2] <= c[3], "{c:?}");
            }
            assert_eq!(p.px[3], 0, "the corner is clear");
            let bright = all.iter().filter(|c| c[1] > 200).count();
            assert!(bright > 50, "letters: {bright}");
            let half = p.faded(0.5);
            assert!(half.iter().zip(&p.px).all(|(a, b)| *a <= b / 2 + 1));
        }
    }
}
