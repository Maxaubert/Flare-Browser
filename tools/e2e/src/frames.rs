//! Records what the app's window really shows (PR 15): `PrintWindow` with full content, as DWM composes it (the
//! page's own child window included), every few ms on a thread of its own, while the test drives the app. The Slint
//! snapshot hook draws only Slint's scene, never the page's view, so it cannot see a page area left bare between
//! the view's hide and the still's first frame. Works on the parked window (it is never on screen).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::Duration;

use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    CreateCompatibleDC, DeleteDC, DeleteObject, GetDC, HGDIOBJ, ReleaseDC, SelectObject,
};
use windows_sys::Win32::Storage::Xps::PrintWindow;
use windows_sys::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext,
};
use windows_sys::Win32::UI::WindowsAndMessaging::GetClientRect;

/// `PW_CLIENTONLY | PW_RENDERFULLCONTENT`: the client area, as DWM composes it.
const PW_FLAGS: u32 = 1 | 2;

/// One frame's page area, sampled on a grid outside the bar's column.
#[derive(Clone, Copy, Debug)]
pub struct Frame {
    /// Wall clock, ms since 1970 (the app's hide log uses the same clock).
    pub ms: u64,
    /// Of the samples, the share that has the page's colour (its hue, at any brightness: the dim keeps the hue).
    pub page_share: f64,
    /// The samples' mean colour.
    pub mean: [u8; 3],
    /// Of the samples, the share that differs from the commonest colour: near 0 is an empty page area.
    pub detail: f64,
}

/// Is `px` (r, g, b) the page's colour `want` in hue, at any brightness: its strongest channel is the same one and it
/// stands out from the others.
pub fn same_hue(px: [u8; 3], want: [u8; 3]) -> bool {
    let rank = |c: [u8; 3]| {
        let mut i = [0usize, 1, 2];
        i.sort_by_key(|&k| std::cmp::Reverse(c[k]));
        i
    };
    let (a, b) = (rank(px), rank(want));
    let (hi, mid) = (i32::from(px[a[0]]), i32::from(px[a[1]]));
    a[0] == b[0] && hi - mid >= 20
}

pub struct Recorder {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<Result<Recording, String>>>,
}

/// The page area in the client area, physical pixels, and the bar's column (x from, x to) left out of the samples.
#[derive(Clone, Copy, Debug)]
pub struct Area {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub skip: (i32, i32),
}

/// The fewest frames a second a recording must have. Low, for a slow CI PC: a recording that works has many more.
const MIN_RATE: u64 = 5;

/// Whether a recording of `len_ms` can say that nothing wrong was on the screen: its frames came at `times` (ms since
/// it began), and `failed` captures gave none. The answer is the longest time without a frame.
fn enough(times: &[u64], failed: usize, len_ms: u64) -> Result<u64, String> {
    let n = times.len();
    if failed > 0 {
        return Err(format!(
            "{failed} captures of the window failed, {n} worked: an empty frame could be missed"
        ));
    }
    if n == 0 || (n as u64) * 1000 < MIN_RATE * len_ms {
        return Err(format!(
            "only {n} frames were recorded in {len_ms} ms: too few to go by"
        ));
    }
    let mut last = 0;
    let mut gap = 0;
    for &t in times.iter().chain([&len_ms]) {
        gap = gap.max(t.saturating_sub(last));
        last = t;
    }
    Ok(gap)
}

/// What the recorder's thread gives back.
struct Recording {
    frames: Vec<Frame>,
    /// The captures that failed.
    failed: usize,
    /// Wall clock, as the frames'.
    from: u64,
    to: u64,
}

impl Recorder {
    /// Starts recording the window `hwnd`; `want` is the page's colour.
    pub fn start(hwnd: isize, area: Area, want: [u8; 3]) -> Recorder {
        let stop = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&stop);
        let thread = std::thread::spawn(move || record(hwnd, area, want, &flag));
        Recorder {
            stop,
            thread: Some(thread),
        }
    }

    /// Stops and gives the frames; an error when there are too few of them to go by ([`enough`]).
    pub fn finish(mut self) -> Result<Vec<Frame>, String> {
        self.stop.store(true, Ordering::SeqCst);
        let r = self
            .thread
            .take()
            .ok_or("no recorder")?
            .join()
            .map_err(|_| "the recorder panicked".to_string())??;
        let len_ms = r.to.saturating_sub(r.from);
        let times: Vec<u64> = (r.frames.iter())
            .map(|f| f.ms.saturating_sub(r.from))
            .collect();
        let gap = enough(&times, r.failed, len_ms)?;
        println!(
            "  recorded {} frames in {len_ms} ms, at most {gap} ms apart",
            times.len()
        );
        Ok(r.frames)
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn record(hwnd: isize, a: Area, want: [u8; 3], stop: &AtomicBool) -> Result<Recording, String> {
    let hwnd = hwnd as HWND;
    // Device pixels, as the areas are: unaware, a scaled screen gives only the window's top left part.
    // SAFETY: a setting of this thread, which ends with the recording.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let mut rc = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    // SAFETY: a window handle (a stale one fails the call) and a RECT that lives for the call.
    if unsafe { GetClientRect(hwnd, &raw mut rc) } == 0 {
        return Err("the window's client area".into());
    }
    let (cw, ch) = (rc.right - rc.left, rc.bottom - rc.top);
    if cw <= 0 || ch <= 0 {
        return Err(format!("an empty client area {cw}x{ch}"));
    }
    // SAFETY: plain GDI calls on objects made here and let go of below; the DIB's bits live as long as the bitmap.
    unsafe {
        let screen = GetDC(std::ptr::null_mut());
        let dc = CreateCompatibleDC(screen);
        let Some((bmp, bits)) = fb_win::layered::dib32(dc, cw, ch) else {
            DeleteDC(dc);
            ReleaseDC(std::ptr::null_mut(), screen);
            return Err("no bitmap for the recorder".into());
        };
        let old = SelectObject(dc, bmp as HGDIOBJ);
        let len = usize::try_from(cw * ch).unwrap_or(0) * 4;
        let px = std::slice::from_raw_parts(bits, len);
        let mut frames = Vec::new();
        let mut failed = 0;
        // By hand: `FB_E2E_FRAME_DIR` keeps a small picture of the window at each change, to be looked at.
        let dir = std::env::var_os("FB_E2E_FRAME_DIR");
        let mut kept: Vec<(u64, crate::shots::Picture)> = Vec::new();
        let from = wall_ms();
        while !stop.load(Ordering::SeqCst) {
            if PrintWindow(hwnd, dc, PW_FLAGS) != 0 {
                let f = sample(px, cw, ch, a, want);
                if dir.is_some() {
                    keep(&mut kept, f.ms, px, cw, ch);
                }
                frames.push(f);
            } else {
                failed += 1;
            }
            // No pause: a window parked off screen keeps the app's GDI paints only while it is being read, and a
            // paint that lands between two reads is lost for good (softbuffer copies each changed area once). With
            // a 2 ms pause `newtab-no-stale-page` failed about 1 run in 6 on a correct app, with 30 ms 1 in 2.
            std::thread::sleep(Duration::ZERO);
        }
        let to = wall_ms();
        SelectObject(dc, old);
        DeleteObject(bmp as HGDIOBJ);
        DeleteDC(dc);
        ReleaseDC(std::ptr::null_mut(), screen);
        if let Some(dir) = dir {
            for (ms, pic) in &kept {
                let path = std::path::Path::new(&dir).join(format!("{ms}.png"));
                std::fs::write(path, crate::shots::png(pic))
                    .map_err(|e| format!("a frame: {e}"))?;
            }
        }
        Ok(Recording {
            frames,
            failed,
            from,
            to,
        })
    }
}

/// Adds the window at a quarter of its size, when it looks other than the picture kept last.
fn keep(kept: &mut Vec<(u64, crate::shots::Picture)>, ms: u64, px: &[u8], cw: i32, ch: i32) {
    let (w, h) = (cw / 4, ch / 4);
    let mut bgra = Vec::with_capacity(usize::try_from(w * h * 4).unwrap_or(0));
    for y in 0..h {
        for x in 0..w {
            let i = usize::try_from((y * 4 * cw + x * 4) * 4).unwrap_or(0);
            bgra.extend_from_slice(px.get(i..i + 4).unwrap_or(&[0; 4]));
        }
    }
    let other = kept.last().is_none_or(|(_, last)| {
        let changed = last
            .bgra
            .as_chunks::<4>()
            .0
            .iter()
            .zip(bgra.as_chunks::<4>().0)
            .filter(|(a, b)| a.iter().zip(*b).any(|(a, b)| a.abs_diff(*b) > 6))
            .count();
        changed * 100 > bgra.len() / 4
    });
    if other && kept.len() < 1500 {
        kept.push((ms, crate::shots::Picture { w, h, bgra }));
    }
}

/// The lines of the app's log within `before` ms before and `after` ms after the wall clock time `ms`.
pub fn log_near(log: &str, ms: u64, before: u64, after: u64) -> Vec<&str> {
    let day = 24 * 3_600_000;
    let at = ms % day;
    log.lines()
        .filter(|l| {
            log_ms(l).is_some_and(|t| {
                let since = (t + day - at) % day;
                since <= after || day - since <= before
            })
        })
        .collect()
}

/// The time of day of a log line (`[2026-12-23T07:08:41.050Z ...`), in ms.
fn log_ms(line: &str) -> Option<u64> {
    let t = line.strip_prefix('[')?.split_once('T')?.1.get(..12)?;
    let n = |from: usize, to: usize| t.get(from..to)?.parse::<u64>().ok();
    Some(((n(0, 2)? * 60 + n(3, 5)?) * 60 + n(6, 8)?) * 1000 + n(9, 12)?)
}

/// When (wall clock, ms) the app's log first said `what` in the ten seconds from `from` on.
pub fn logged_at(log: &str, what: &str, from: u64) -> Option<u64> {
    let day = 24 * 3_600_000;
    log.lines().filter(|l| l.contains(what)).find_map(|l| {
        let since = (log_ms(l)? + day - from % day) % day;
        (since < 10_000).then_some(from + since)
    })
}

/// Wall clock, ms since 1970.
pub fn wall_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

fn sample(px: &[u8], cw: i32, ch: i32, a: Area, want: [u8; 3]) -> Frame {
    let (mut n, mut hits, mut sum) = (0u64, 0u64, [0u64; 3]);
    let mut seen = std::collections::HashMap::<[u8; 3], u64>::new();
    let x1 = (a.x + a.w).min(cw);
    let y1 = (a.y + a.h).min(ch);
    let mut y = a.y.max(0) + 6;
    while y < y1 - 6 {
        let mut x = a.x.max(0) + 6;
        while x < x1 - 6 {
            if x < a.skip.0 || x >= a.skip.1 {
                let i = usize::try_from((y * cw + x) * 4).unwrap_or(0);
                if let Some(p) = px.get(i..i + 3) {
                    // BGRA.
                    let c = [p[2], p[1], p[0]];
                    n += 1;
                    *seen.entry(c).or_insert(0) += 1;
                    hits += u64::from(same_hue(c, want));
                    for k in 0..3 {
                        sum[k] += u64::from(c[k]);
                    }
                }
            }
            x += 12;
        }
        y += 12;
    }
    let n1 = n.max(1);
    let mean = sum.map(|s| u8::try_from(s / n1).unwrap_or(255));
    Frame {
        ms: wall_ms(),
        page_share: if n == 0 { 0.0 } else { hits as f64 / n as f64 },
        mean,
        detail: 1.0 - seen.values().copied().max().unwrap_or(0) as f64 / n1 as f64,
    }
}

#[cfg(test)]
mod tests {
    use super::{enough, log_near, logged_at, same_hue};

    #[test]
    fn a_recording_with_too_few_frames_says_nothing() {
        assert!(enough(&[], 0, 1000).is_err());
        assert!(enough(&[], 0, 0).is_err());
        // Two seconds need ten frames.
        let nine: Vec<u64> = (1..10).map(|i| i * 200).collect();
        assert!(enough(&nine, 0, 2000).is_err());
        assert!(enough(&[&nine[..], &[1900]].concat(), 0, 2000).is_ok());
        // A capture that failed may have been the one with the empty page area.
        let many: Vec<u64> = (0..100).map(|i| i * 20).collect();
        assert!(enough(&many, 1, 2000).is_err());
    }

    #[test]
    fn the_longest_time_without_a_frame_is_told() {
        let mut times: Vec<u64> = (1..=20).map(|i| i * 10).collect();
        times.extend([500, 510]);
        assert_eq!(enough(&times, 0, 600), Ok(300));
        // Before the first frame and after the last one count too.
        assert_eq!(enough(&times, 0, 1000), Ok(490));
        assert_eq!(enough(&[400, 410, 420], 0, 500), Ok(400));
    }

    #[test]
    fn the_log_lines_around_a_moment_are_found() {
        let log = "[2026-12-23T00:00:01.050Z INFO  diag] a\n[2026-12-23T00:00:01.250Z INFO  diag] b\nno time\n\
                   [2026-12-23T00:00:09.000Z INFO  diag] c\n";
        let day = 24 * 3_600_000;
        let near = log_near(log, 5 * day + 1200, 200, 100);
        assert_eq!(near.len(), 2, "{near:?}");
        assert!(log_near(log, 5 * day + 1200, 10, 10).is_empty());
    }

    #[test]
    fn a_moment_of_the_log_is_given_on_the_wall_clock() {
        let log = "[2026-12-23T23:59:58.000Z DEBUG diag] new tab key\n\
                   [2026-12-23T23:59:59.990Z INFO  diag] other\n\
                   [2026-12-24T00:00:00.020Z DEBUG diag] new tab key\n";
        let day = 24 * 3_600_000;
        // Asked just before midnight: the first line is from before, the last one is 30 ms later.
        assert_eq!(
            logged_at(log, "new tab key", 5 * day - 10),
            Some(5 * day + 20)
        );
        assert_eq!(logged_at(log, "new tab key", 5 * day + 21), None);
        assert_eq!(logged_at(log, "nothing", 5 * day - 10), None);
    }

    #[test]
    fn the_page_colour_is_known_at_any_brightness() {
        let green = [0x1f, 0xa0, 0x40];
        assert!(same_hue(green, green));
        // The dim (black at 32 %) keeps the hue.
        assert!(same_hue([0x15, 0x6d, 0x2b], green));
        // The window's ground (a near grey) and another page are not it.
        assert!(!same_hue([0x1e, 0x1f, 0x22], green));
        assert!(!same_hue([0xc0, 0x20, 0x8c], green));
        assert!(!same_hue([255, 255, 255], green));
    }
}
