//! Sunrise and sunset from a date and a place (look checklist newtab.m, "Switch with the sun"): no network and no
//! location API. The place is a latitude and longitude in `settings.json` (`sun_place`, default 60 N, 10 E: Norway).
//! The time zone name table is not used: a zone name gives no better place than the person's own numbers, and the
//! sums need no local time offset because they work on the UTC instant and the longitude.
//!
//! The maths is NOAA's general solar calculation (accurate to a few minutes between 70 N and 70 S, and fine for
//! a theme switch beyond that). Day is the time from sunrise to sunset; dark is the rest.

/// A place on Earth, degrees. North and east are positive.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    pub lat: f64,
    pub lon: f64,
}

impl Default for Place {
    /// Norway.
    fn default() -> Self {
        Self {
            lat: 60.0,
            lon: 10.0,
        }
    }
}

impl Place {
    /// The saved place, if the value holds a valid one (`None` for no key or numbers out of range).
    pub fn saved(v: &serde_json::Value) -> Option<Self> {
        let n = |k: &str, lim: f64| {
            v.get(k)
                .and_then(serde_json::Value::as_f64)
                .filter(|x| x.is_finite() && x.abs() <= lim)
        };
        Some(Self {
            lat: n("lat", 90.0)?,
            lon: n("lon", 180.0)?,
        })
    }

    /// A place from saved numbers; anything that is not a number in range is the default.
    pub fn from_json(v: &serde_json::Value) -> Self {
        let n = |k: &str, lim: f64| {
            v.get(k)
                .and_then(serde_json::Value::as_f64)
                .filter(|x| x.is_finite() && x.abs() <= lim)
        };
        match (n("lat", 90.0), n("lon", 180.0)) {
            (Some(lat), Some(lon)) => Self { lat, lon },
            _ => Self::default(),
        }
    }
}

/// The places the settings page offers: name, latitude, longitude. The place after these is "Custom".
pub const CITIES: [(&str, f64, f64); 12] = [
    ("Oslo", 59.91, 10.75),
    ("Bergen", 60.39, 5.32),
    ("Tromso", 69.65, 18.96),
    ("Stockholm", 59.33, 18.07),
    ("Copenhagen", 55.68, 12.57),
    ("Helsinki", 60.17, 24.94),
    ("London", 51.51, -0.13),
    ("Berlin", 52.52, 13.40),
    ("New York", 40.71, -74.01),
    ("Los Angeles", 34.05, -118.24),
    ("Tokyo", 35.68, 139.69),
    ("Sydney", -33.87, 151.21),
];

/// The choice index of "Custom" (after the cities).
pub const CUSTOM: usize = CITIES.len();

/// Windows time zone key names and the city a first start guesses from them (an index into `CITIES`). A guess only:
/// the person's own choice always wins.
const ZONES: [(&str, usize); 12] = [
    ("W. Europe Standard Time", 0),
    ("Romance Standard Time", 4),
    ("Central Europe Standard Time", 7),
    ("Central European Standard Time", 7),
    ("FLE Standard Time", 5),
    ("GMT Standard Time", 6),
    ("Greenwich Standard Time", 6),
    ("Eastern Standard Time", 8),
    ("Pacific Standard Time", 9),
    ("Tokyo Standard Time", 10),
    ("AUS Eastern Standard Time", 11),
    ("E. Australia Standard Time", 11),
];

/// The city a Windows time zone name stands for, if the table has one.
pub fn city_for_zone(zone: &str) -> Option<usize> {
    ZONES
        .iter()
        .find(|(z, _)| z.eq_ignore_ascii_case(zone))
        .map(|&(_, i)| i)
}

/// The place of city `i`, or `None` for Custom or a number out of range.
pub fn city_place(i: usize) -> Option<Place> {
    CITIES.get(i).map(|&(_, lat, lon)| Place { lat, lon })
}

/// The city whose name the saved `sun_place` carries, when its numbers are that city's. Anything else is Custom.
pub fn saved_city(v: &serde_json::Value) -> usize {
    let place = Place::from_json(v);
    v.get("name")
        .and_then(serde_json::Value::as_str)
        .and_then(|n| CITIES.iter().position(|c| c.0 == n))
        .filter(|&i| city_place(i) == Some(place))
        .unwrap_or(CUSTOM)
}

/// Days since 1970-01-01 to (year, day of year 1..=366).
fn year_and_day(days: i64) -> (i64, u32) {
    // Civil date from days (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy_mar = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy_mar + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(m <= 2);
    let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    let cum = [0u32, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334];
    let d = doy_mar - (153 * mp + 2) / 5 + 1;
    let doy = cum[(m - 1) as usize] + d as u32 + u32::from(leap && m > 2);
    (year, doy)
}

/// What the sun does on one UTC day at a place.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SunDay {
    /// Rises and sets: the two instants, in seconds since the Unix epoch (UTC).
    Normal { rise: i64, set: i64 },
    /// Never sets (midnight sun).
    Up,
    /// Never rises (polar night).
    Down,
}

/// The sun's day for the UTC day number `days` (days since 1970-01-01).
pub fn sun_day(days: i64, p: Place) -> SunDay {
    let (year, doy) = year_and_day(days);
    let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    let len = if leap { 366.0 } else { 365.0 };
    // Fractional year at about local noon.
    let g = 2.0 * std::f64::consts::PI / len * (f64::from(doy) - 1.0);
    let eqtime = 229.18
        * (0.000_075 + 0.001_868 * g.cos()
            - 0.032_077 * g.sin()
            - 0.014_615 * (2.0 * g).cos()
            - 0.040_849 * (2.0 * g).sin());
    let decl = 0.006_918 - 0.399_912 * g.cos() + 0.070_257 * g.sin() - 0.006_758 * (2.0 * g).cos()
        + 0.000_907 * (2.0 * g).sin()
        - 0.002_697 * (3.0 * g).cos()
        + 0.001_48 * (3.0 * g).sin();
    let lat = p.lat.to_radians();
    // 90.833 degrees: the sun's edge and the air's bending.
    let cos_ha = 90.833_f64.to_radians().cos() / (lat.cos() * decl.cos()) - lat.tan() * decl.tan();
    if cos_ha > 1.0 {
        return SunDay::Down;
    }
    if cos_ha < -1.0 {
        return SunDay::Up;
    }
    let ha = cos_ha.acos().to_degrees();
    let noon_min = 720.0 - 4.0 * p.lon - eqtime;
    let base = days * 86_400;
    SunDay::Normal {
        rise: base + ((noon_min - 4.0 * ha) * 60.0).round() as i64,
        set: base + ((noon_min + 4.0 * ha) * 60.0).round() as i64,
    }
}

/// True when the sun is down at `unix` seconds (UTC) at the place. The day before, the day and the day after are
/// looked at, so a place whose sunrise falls on another UTC day than the instant still answers right.
pub fn is_dark(unix: i64, p: Place) -> bool {
    let today = unix.div_euclid(86_400);
    for d in today - 1..=today + 1 {
        match sun_day(d, p) {
            SunDay::Normal { rise, set } if rise <= unix && unix < set => return false,
            SunDay::Normal { .. } => {}
            // Only the instant's own day decides a polar day or night.
            SunDay::Up if d == today => return false,
            SunDay::Up | SunDay::Down => {}
        }
    }
    true
}

/// The seconds since the Unix epoch now (UTC).
pub fn now_unix() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0))
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_cities_are_in_range_and_unique() {
        let mut names: Vec<_> = CITIES.iter().map(|c| c.0).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), CITIES.len());
        for (_, lat, lon) in CITIES {
            assert!(lat.abs() <= 90.0 && lon.abs() <= 180.0);
        }
        assert_eq!(city_place(CUSTOM), None);
        assert_eq!(CITIES[0].0, "Oslo");
    }

    #[test]
    fn a_zone_name_gives_a_city_and_an_unknown_one_none() {
        assert_eq!(city_for_zone("W. Europe Standard Time"), Some(0));
        assert_eq!(city_for_zone("w. europe standard time"), Some(0));
        assert_eq!(
            CITIES[city_for_zone("Tokyo Standard Time").unwrap()].0,
            "Tokyo"
        );
        assert_eq!(city_for_zone("Mars Standard Time"), None);
        for (_, i) in ZONES {
            assert!(i < CITIES.len());
        }
    }

    #[test]
    fn a_saved_place_is_a_city_only_by_name_and_numbers() {
        let v = serde_json::json!({"lat": 59.91, "lon": 10.75, "name": "Oslo"});
        assert_eq!(saved_city(&v), 0);
        // Hand-edited numbers under a city's name are Custom.
        let v = serde_json::json!({"lat": 1.0, "lon": 10.75, "name": "Oslo"});
        assert_eq!(saved_city(&v), CUSTOM);
        assert_eq!(
            saved_city(&serde_json::json!({"lat": 59.91, "lon": 10.75})),
            CUSTOM
        );
        assert_eq!(saved_city(&serde_json::Value::Null), CUSTOM);
        assert_eq!(Place::saved(&serde_json::Value::Null), None);
        assert_eq!(
            Place::saved(&serde_json::json!({"lat": 1000, "lon": 5})),
            None
        );
        assert_eq!(
            Place::saved(&serde_json::json!({"lat": 60, "lon": 10})),
            Some(Place::default())
        );
    }

    use super::*;

    const OSLO: Place = Place {
        lat: 59.91,
        lon: 10.75,
    };

    /// Unix day number of a civil date, for the tests.
    fn days(y: i64, m: i64, d: i64) -> i64 {
        let y = if m <= 2 { y - 1 } else { y };
        let era = y.div_euclid(400);
        let yoe = y.rem_euclid(400);
        let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        era * 146_097 + doe - 719_468
    }

    /// Minutes into the UTC day.
    fn min(unix: i64, day: i64) -> i64 {
        (unix - day * 86_400) / 60
    }

    fn near(got: i64, h: i64, m: i64) {
        let want = h * 60 + m;
        assert!((got - want).abs() <= 6, "got {got} want {want}");
    }

    #[test]
    fn the_day_number_is_right() {
        assert_eq!(days(1970, 1, 1), 0);
        assert_eq!(year_and_day(days(2026, 6, 21)), (2026, 172));
        assert_eq!(year_and_day(days(2024, 12, 31)), (2024, 366));
        assert_eq!(year_and_day(days(2026, 1, 1)), (2026, 1));
    }

    #[test]
    fn oslo_midsummer() {
        let d = days(2026, 6, 21);
        // 03:54 and 22:44 in CEST.
        let SunDay::Normal { rise, set } = sun_day(d, OSLO) else {
            panic!()
        };
        near(min(rise, d), 1, 54);
        near(min(set, d), 20, 44);
    }

    #[test]
    fn oslo_midwinter() {
        let d = days(2026, 12, 21);
        // 09:18 and 15:12 in CET.
        let SunDay::Normal { rise, set } = sun_day(d, OSLO) else {
            panic!()
        };
        near(min(rise, d), 8, 18);
        near(min(set, d), 14, 12);
    }

    #[test]
    fn the_equator_at_the_equinox_has_twelve_hours() {
        let d = days(2026, 3, 20);
        let SunDay::Normal { rise, set } = sun_day(d, Place { lat: 0.0, lon: 0.0 }) else {
            panic!()
        };
        near(min(rise, d), 6, 5);
        near(min(set, d), 18, 10);
    }

    #[test]
    fn the_poles_have_a_polar_day_and_night() {
        let tromso = Place {
            lat: 69.65,
            lon: 18.96,
        };
        assert_eq!(sun_day(days(2026, 12, 21), tromso), SunDay::Down);
        assert_eq!(sun_day(days(2026, 6, 21), tromso), SunDay::Up);
        let noon = days(2026, 6, 21) * 86_400 + 43_200;
        assert!(!is_dark(noon, tromso));
        assert!(!is_dark(noon + 43_200, tromso));
        let dec = days(2026, 12, 21) * 86_400;
        assert!(is_dark(dec + 43_200, tromso));
    }

    #[test]
    fn dark_is_outside_sunrise_and_sunset() {
        let d = days(2026, 12, 21);
        let at = |h: i64, m: i64| d * 86_400 + (h * 60 + m) * 60;
        // Oslo, 21 December: sunrise 08:18 UTC, sunset 14:12 UTC.
        assert!(is_dark(at(7, 0), OSLO));
        assert!(!is_dark(at(10, 0), OSLO));
        assert!(!is_dark(at(14, 0), OSLO));
        assert!(is_dark(at(14, 30), OSLO));
        assert!(is_dark(at(23, 0), OSLO));
    }

    #[test]
    fn a_far_east_place_whose_day_crosses_the_utc_date_still_answers() {
        // Auckland, mid-summer: the local noon is about 00:00 UTC, the sun is up across the UTC midnight.
        let auckland = Place {
            lat: -36.85,
            lon: 174.76,
        };
        let d = days(2026, 12, 21);
        assert!(!is_dark(d * 86_400 + 60, auckland));
        assert!(!is_dark(d * 86_400 - 3600, auckland));
        // Local midnight is about 12:00 UTC.
        assert!(is_dark(d * 86_400 + 12 * 3600, auckland));
    }

    #[test]
    fn a_saved_place_is_read_with_limits() {
        use serde_json::json;
        assert_eq!(
            Place::from_json(&json!({"lat": 40.5, "lon": -3.7})),
            Place {
                lat: 40.5,
                lon: -3.7
            }
        );
        assert_eq!(
            Place::from_json(&json!({"lat": 120.0, "lon": 1.0})),
            Place::default()
        );
        assert_eq!(Place::from_json(&json!({"lat": "x"})), Place::default());
        assert_eq!(Place::from_json(&json!(null)), Place::default());
    }
}
