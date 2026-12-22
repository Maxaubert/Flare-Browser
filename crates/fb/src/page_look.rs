//! What the pages show beside their records (PR 12): a site's host, its letter mark and the mark's colour when no
//! icon of the site is known, the day a visit belongs to and its clock time, and a downloaded file's kind. Pure and
//! tested; the glue hands the results to the window.

/// The host of `url`, without a leading `www.` ("" when the address has none, as `about:blank`).
pub fn host_of(url: &str) -> String {
    // `host_label` gives the address back when it has no host.
    let host = fb_web::url::host_label(url);
    if host == url || host.is_empty() {
        return String::new();
    }
    host.strip_prefix("www.").unwrap_or(&host).to_string()
}

/// The letter a site's mark shows: the first letter or digit of `key` (its host, else its title), upper case.
pub fn monogram(key: &str) -> String {
    key.chars()
        .find(|c| c.is_alphanumeric())
        .map(|c| c.to_uppercase().collect())
        .unwrap_or_else(|| "?".to_string())
}

/// The fill of a site's letter mark: a muted colour of its own for each key (the same key, the same colour), dark
/// enough for the light letter on it to read (contrast over 4.5:1 with `#f2efe6`).
pub fn mark_colour(key: &str) -> (u8, u8, u8) {
    hsl(key_hue(key), 0.32, 0.30)
}

/// The hue (degrees) of a site's colour: FNV-1a, stable across runs and builds.
fn key_hue(key: &str) -> f64 {
    let mut h: u32 = 0x811c_9dc5;
    for b in key.bytes() {
        h ^= u32::from(b);
        h = h.wrapping_mul(0x0100_0193);
    }
    f64::from(h % 360)
}

/// The same site colour, bright and clear, for a line or a wash that must show on a dark or a light ground (the tab
/// switch's accent line and sweep). The hue is [`mark_colour`]'s.
pub fn accent_colour(key: &str) -> (u8, u8, u8) {
    hsl(key_hue(key), 0.72, 0.58)
}

/// HSL (hue in degrees, saturation and lightness 0 to 1) as RGB.
fn hsl(h: f64, s: f64, l: f64) -> (u8, u8, u8) {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let hp = h / 60.0;
    let x = c * (1.0 - (hp % 2.0 - 1.0).abs());
    let (r, g, b) = match hp as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c / 2.0;
    let to = |v: f64| ((v + m) * 255.0).round().clamp(0.0, 255.0) as u8;
    (to(r), to(g), to(b))
}

/// The local day number of `ms` (ms since the Unix epoch, `offset_ms` the local time's distance from UTC then).
pub fn local_day(ms: i64, offset_ms: i64) -> i64 {
    (ms + offset_ms).div_euclid(86_400_000)
}

/// The civil date (year, month 1 to 12, day 1 to 31) of a day number (days since 1970-01-01).
fn civil(days: i64) -> (i64, u32, u32) {
    // Howard Hinnant's days_from_civil, inverted.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d)
}

const WEEKDAYS: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];
const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// The heading of the day `then` falls on, seen at `now`: Today, Yesterday, the weekday within the week, else the
/// date (with the year only when it is not this year's). Each time has its own distance from UTC (`then_offset`,
/// `now_offset`): a clock change (summer time) may lie between them.
pub fn day_label(then: i64, then_offset: i64, now: i64, now_offset: i64) -> String {
    let (d, today) = (local_day(then, then_offset), local_day(now, now_offset));
    match today - d {
        i64::MIN..=0 => "Today".to_string(),
        1 => "Yesterday".to_string(),
        2..=6 => WEEKDAYS[(d + 4).rem_euclid(7) as usize].to_string(),
        _ => {
            let (y, m, day) = civil(d);
            let month = MONTHS[(m - 1) as usize];
            if y == civil(today).0 {
                format!("{day} {month}")
            } else {
                format!("{day} {month} {y}")
            }
        }
    }
}

/// The local clock time of `ms`, as `14:05`.
pub fn clock(ms: i64, offset_ms: i64) -> String {
    let mins = (ms + offset_ms).div_euclid(60_000).rem_euclid(24 * 60);
    format!("{:02}:{:02}", mins / 60, mins % 60)
}

/// The local time's distance from UTC (ms) at the time `ms` (ms since the Unix epoch), by the system's time zone
/// and its rules for that date (summer time or not then, not now); 0 when it cannot be read.
pub fn local_offset_at(ms: i64) -> i64 {
    use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows_sys::Win32::System::Time::{
        FileTimeToSystemTime, SystemTimeToFileTime, SystemTimeToTzSpecificLocalTime,
    };
    // 100 ns steps since 1601-01-01.
    let ticks = (ms + 11_644_473_600_000).max(0) as u64 * 10_000;
    let utc = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let zero = SYSTEMTIME {
        wYear: 0,
        wMonth: 0,
        wDayOfWeek: 0,
        wDay: 0,
        wHour: 0,
        wMinute: 0,
        wSecond: 0,
        wMilliseconds: 0,
    };
    let (mut utc_st, mut local_st) = (zero, zero);
    let mut local = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    // SAFETY: every pointer is to a live FILETIME or SYSTEMTIME on this stack; a null zone is the system's own.
    let ok = unsafe {
        FileTimeToSystemTime(&utc, &mut utc_st) != 0
            && SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc_st, &mut local_st) != 0
            && SystemTimeToFileTime(&local_st, &mut local) != 0
    };
    if !ok {
        return 0;
    }
    let l = (u64::from(local.dwHighDateTime) << 32) | u64::from(local.dwLowDateTime);
    (l as i64 - ticks as i64) / 10_000
}

/// [`local_offset_at`], asked once for each quarter hour (a zone's clock changes happen on a quarter hour in UTC).
#[derive(Default)]
pub struct Offsets(std::collections::HashMap<i64, i64>);

impl Offsets {
    pub fn at(&mut self, ms: i64) -> i64 {
        *self
            .0
            .entry(ms.div_euclid(900_000))
            .or_insert_with(|| local_offset_at(ms))
    }
}

/// A downloaded file's kind for its tile: its extension in capitals, at most four letters (`FILE` when it has none
/// or a long one).
pub fn file_kind(name: &str) -> String {
    let ext = std::path::Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("");
    if ext.is_empty() || ext.chars().count() > 4 || !ext.chars().all(char::is_alphanumeric) {
        "FILE".to_string()
    } else {
        ext.to_uppercase()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosts_lose_www_and_odd_addresses_have_none() {
        assert_eq!(host_of("https://www.example.com/a?b"), "example.com");
        assert_eq!(host_of("http://127.0.0.1:8080/x"), "127.0.0.1");
        assert_eq!(host_of("about:blank"), "");
        assert_eq!(host_of("not a url"), "");
    }

    #[test]
    fn the_mark_is_the_first_letter_or_digit() {
        assert_eq!(monogram("example.com"), "E");
        assert_eq!(monogram("  42 things"), "4");
        assert_eq!(monogram("ärlig"), "Ä");
        assert_eq!(monogram("--"), "?");
        assert_eq!(monogram(""), "?");
    }

    /// The WCAG contrast ratio of two colours.
    fn contrast(a: (u8, u8, u8), b: (u8, u8, u8)) -> f64 {
        let lum = |c: (u8, u8, u8)| {
            let ch = |v: u8| {
                let v = f64::from(v) / 255.0;
                if v <= 0.039_28 {
                    v / 12.92
                } else {
                    ((v + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * ch(c.0) + 0.7152 * ch(c.1) + 0.0722 * ch(c.2)
        };
        let (x, y) = (lum(a), lum(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }

    #[test]
    fn a_marks_colour_is_its_own_and_its_letter_reads() {
        assert_eq!(mark_colour("example.com"), mark_colour("example.com"));
        let many: std::collections::HashSet<_> =
            ["a.com", "b.org", "news.site", "mail.box", "x.io"]
                .iter()
                .map(|k| mark_colour(k))
                .collect();
        assert!(many.len() >= 4, "the colours differ between sites");
        // Every hue the hash can give reads, not only these keys.
        for hue in 0..360 {
            let c = hsl(f64::from(hue), 0.32, 0.30);
            assert!(contrast(c, (0xf2, 0xef, 0xe6)) >= 4.5, "hue {hue}: {c:?}");
        }
        for k in ["a", "b", "example.com", "127.0.0.1", "zzz", "Q"] {
            let c = mark_colour(k);
            assert!(contrast(c, (0xf2, 0xef, 0xe6)) >= 4.5, "{k}: {c:?}");
        }
    }

    const DAY: i64 = 86_400_000;

    #[test]
    fn days_are_named_from_today_back() {
        // 2026-12-05 12:00 UTC, a Saturday.
        let now = 1_796_472_000_000;
        assert_eq!(civil(local_day(now, 0)), (2026, 12, 5));
        assert_eq!(day_label(now - 3_600_000, 0, now, 0), "Today");
        assert_eq!(day_label(now - DAY, 0, now, 0), "Yesterday");
        assert_eq!(day_label(now - 2 * DAY, 0, now, 0), "Thursday");
        assert_eq!(day_label(now - 6 * DAY, 0, now, 0), "Sunday");
        assert_eq!(day_label(now - 7 * DAY, 0, now, 0), "28 November");
        assert_eq!(day_label(now - 400 * DAY, 0, now, 0), "31 October 2025");
        // A time a little in the future (a clock moved back) is today.
        assert_eq!(day_label(now + 60_000, 0, now, 0), "Today");
    }

    #[test]
    fn the_local_offset_moves_the_day_and_the_clock() {
        // 2026-12-05 23:30 UTC: in UTC+1 it is already the 6th, 00:30.
        let t = 1_796_472_000_000 + 11 * 3_600_000 + 30 * 60_000;
        let h = 3_600_000;
        assert_eq!(clock(t, 0), "23:30");
        assert_eq!(clock(t, h), "00:30");
        assert_eq!(day_label(t, h, t + h, h), "Today");
        assert_eq!(day_label(t - h, h, t + h, h), "Yesterday");
        assert_eq!(clock(0, -h), "23:00");
    }

    #[test]
    fn a_visit_before_a_clock_change_keeps_its_own_offset() {
        // Summer time (UTC+2) then, winter time (UTC+1) now: 2026-10-24 22:30 UTC is 00:30 on the 25th in summer
        // time. With today's offset it would read 23:30 on the 24th.
        let then = 1_792_881_000_000;
        let now = then + 2 * DAY;
        let (summer, winter) = (2 * 3_600_000, 3_600_000);
        assert_eq!(clock(then, summer), "00:30");
        assert_eq!(clock(then, winter), "23:30");
        // Two days on, at 23:30 winter time on the 26th: the visit was yesterday by its own clock.
        assert_eq!(day_label(then, summer, now, winter), "Yesterday");
        assert_eq!(day_label(then, winter, now, winter), "Saturday");
    }

    #[test]
    fn the_offsets_are_asked_once_a_quarter_hour() {
        let mut o = Offsets::default();
        o.0.insert(0, 7);
        assert_eq!(o.at(0), 7);
        assert_eq!(o.at(899_999), 7);
        // The system's own offset is a whole number of minutes.
        assert_eq!(o.at(1_792_881_000_000) % 60_000, 0);
    }

    #[test]
    fn a_files_kind_is_its_short_extension() {
        assert_eq!(file_kind("report.pdf"), "PDF");
        assert_eq!(file_kind("a.tar.gz"), "GZ");
        assert_eq!(file_kind("setup"), "FILE");
        assert_eq!(file_kind("x.verylong"), "FILE");
        assert_eq!(file_kind("odd.a b"), "FILE");
        assert_eq!(file_kind("file.bin"), "BIN");
    }
}
