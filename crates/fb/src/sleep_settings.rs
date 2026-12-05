//! When tabs sleep (spec section 10.1), as `settings.json` says it (its `sleep` object), and the e2e's short times.
//!
//! ```json
//! {"sleep": {"on": true, "suspend_after_s": 300, "discard_after_s": 1800, "pinned_awake": true}}
//! ```
//!
//! Every key may be missing (the default is kept). A time under [`MIN_SECS`] is raised to it, and level 2 never comes
//! before level 1. The file is read once at the start (size looked at first); the app does not write this object.

use std::path::Path;
use std::time::Duration;

use fb_tabs::sleep::SleepConfig;
use serde_json::Value;

use crate::args::RamFlags;

/// The largest `settings.json` read.
const SETTINGS_MAX: u64 = 64 * 1024;
/// The shortest time a setting may give (a person's file; the e2e's flags may go lower).
pub const MIN_SECS: u64 = 30;

/// The `sleep` object of `settings.json` over the defaults.
pub fn from_json(v: &Value) -> SleepConfig {
    let mut c = SleepConfig::default();
    if let Some(on) = v["on"].as_bool() {
        c.on = on;
    }
    if let Some(s) = v["suspend_after_s"].as_u64() {
        c.suspend_after = Duration::from_secs(s.max(MIN_SECS));
    }
    if let Some(s) = v["discard_after_s"].as_u64() {
        c.discard_after = Duration::from_secs(s.max(MIN_SECS));
    }
    if let Some(p) = v["pinned_awake"].as_bool() {
        c.pinned_awake = p;
    }
    c.discard_after = c.discard_after.max(c.suspend_after);
    c
}

/// The sleep of this run: `settings.json`'s, then the e2e's flags over it (the baseline turns it off).
pub fn config(settings_file: &Path, flags: Option<&RamFlags>) -> SleepConfig {
    let v = crate::e2e::read_small_bytes(settings_file, SETTINGS_MAX)
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .unwrap_or(Value::Null);
    with_flags(from_json(&v["sleep"]), flags)
}

/// The e2e's flags over `c`.
pub fn with_flags(mut c: SleepConfig, flags: Option<&RamFlags>) -> SleepConfig {
    let Some(f) = flags else { return c };
    if let Some(ms) = f.sleep_after_ms {
        c.suspend_after = Duration::from_millis(ms);
    }
    if let Some(ms) = f.discard_after_ms {
        c.discard_after = Duration::from_millis(ms);
    }
    c.discard_after = c.discard_after.max(c.suspend_after);
    if f.baseline {
        c.on = false;
    }
    c
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn missing_keys_keep_the_defaults() {
        assert_eq!(from_json(&Value::Null), SleepConfig::default());
        assert_eq!(from_json(&json!({"odd": 1})), SleepConfig::default());
    }

    #[test]
    fn the_settings_are_read_and_held_to_sane_times() {
        let c = from_json(&json!({
            "on": false, "suspend_after_s": 600, "discard_after_s": 7200, "pinned_awake": false
        }));
        assert!(!c.on && !c.pinned_awake);
        assert_eq!(c.suspend_after, Duration::from_secs(600));
        assert_eq!(c.discard_after, Duration::from_secs(7200));
        // Too short is raised; level 2 never before level 1.
        let c = from_json(&json!({"suspend_after_s": 1, "discard_after_s": 2}));
        assert_eq!(c.suspend_after, Duration::from_secs(MIN_SECS));
        assert_eq!(c.discard_after, Duration::from_secs(MIN_SECS));
        let c = from_json(&json!({"suspend_after_s": 900, "discard_after_s": 60}));
        assert_eq!(c.discard_after, Duration::from_secs(900));
        // A wrong type is ignored.
        assert_eq!(
            from_json(&json!({"suspend_after_s": "soon"})),
            SleepConfig::default()
        );
    }

    #[test]
    fn the_e2e_flags_go_over_the_file_and_the_baseline_turns_it_off() {
        let f = RamFlags {
            sleep_after_ms: Some(1500),
            discard_after_ms: Some(4000),
            ..RamFlags::default()
        };
        let c = with_flags(SleepConfig::default(), Some(&f));
        assert_eq!(c.suspend_after, Duration::from_millis(1500));
        assert_eq!(c.discard_after, Duration::from_millis(4000));
        assert!(c.on);
        let base = RamFlags {
            baseline: true,
            ..RamFlags::default()
        };
        assert!(!with_flags(SleepConfig::default(), Some(&base)).on);
        assert_eq!(
            with_flags(SleepConfig::default(), None),
            SleepConfig::default()
        );
    }

    #[test]
    fn a_missing_or_huge_file_gives_the_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("settings.json");
        assert_eq!(config(&file, None), SleepConfig::default());
        std::fs::write(&file, r#"{"sleep":{"pinned_awake":false}}"#).unwrap();
        assert!(!config(&file, None).pinned_awake);
        std::fs::write(&file, vec![b' '; (SETTINGS_MAX + 1) as usize]).unwrap();
        assert_eq!(config(&file, None), SleepConfig::default());
        // The big file is left alone (never removed).
        assert!(file.exists());
    }
}
