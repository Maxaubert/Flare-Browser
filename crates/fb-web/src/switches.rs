//! The Chromium switches the engine starts with (`AdditionalBrowserArguments`, spec section 4.3): the RAM switch and
//! the "hygiene" switches that stop the engine calling anyone on its own. Each has a short name of ours, so the RAM
//! tool can turn one off at a time (`--engine-switch-off <name>`, e2e only) and measure what it does; only this list
//! can be turned off, never a free text of switches. Measured in `docs/ram.md`.
//!
//! Flare's list (`flare-cef/src/macos/engine.rs`) was the start. Not taken: the macOS keychain switch, the crash
//! bubble and error dialog switches (WebView2 shows neither), the component updater's dead address (CEF only) and
//! the pop-up blocker switch (WebView2 asks the app about every new window already).

/// One switch: our name for it, what the engine gets, and why.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Switch {
    pub name: &'static str,
    pub arg: &'static str,
    pub why: &'static str,
}

// `no-threaded-animation`, in full: with the compositor running animations, a renderer's main thread can wait for
// ever in `cc::Animation::WaitForProtectedSequenceCompletion` while it cancels an animation of a page just hidden,
// the compositor thread idle (seen in a dump, runtime 159.0.4402.72). With one renderer per site, new tab pages opened
// after that in the same renderer showed only their ground (grey). The e2e `tab-spam` reproduces it. Scrolling stays
// on the compositor.

/// The Chromium features [`SWITCHES`]' `disable-features` turns off: network time queries, the optimization guide's
/// hints and models (and the model download), and the media router's search for devices on the network. WebView2
/// merges a `--disable-features` given here with its own.
pub const DISABLED_FEATURES: &str = "NetworkTimeServiceQuerying,OptimizationHints,\
OptimizationTargetPrediction,OptimizationGuideModelExecution,OnDeviceModelBackgroundDownload,MediaRouter,\
DialMediaRouteProvider";

/// Every switch, in the order the engine gets them.
pub const SWITCHES: &[Switch] = &[
    Switch {
        name: "process-per-site",
        arg: "--process-per-site",
        why: "tabs of one site share one renderer process (RAM)",
    },
    Switch {
        name: "no-threaded-animation",
        arg: "--disable-threaded-animation",
        why: "a renderer deadlock that left later new tab pages grey (2026-12-20)",
    },
    Switch {
        name: "no-background-networking",
        arg: "--disable-background-networking",
        why: "no variations, time or other background fetches",
    },
    Switch {
        name: "no-component-update",
        arg: "--disable-component-update",
        why: "no component downloads",
    },
    Switch {
        name: "no-pings",
        arg: "--no-pings",
        why: "no hyperlink-auditing pings (<a ping>)",
    },
    Switch {
        name: "disable-features",
        arg: "",
        why: "network time, optimization guide models, media router discovery",
    },
];

/// Is `name` one of [`SWITCHES`]?
pub fn known(name: &str) -> bool {
    SWITCHES.iter().any(|s| s.name == name)
}

/// The `AdditionalBrowserArguments` text: every switch but those named in `off`. Empty when all are off.
pub fn browser_args(off: &[String]) -> String {
    SWITCHES
        .iter()
        .filter(|s| !off.iter().any(|o| o == s.name))
        .map(|s| {
            if s.name == "disable-features" {
                format!("--disable-features={DISABLED_FEATURES}")
            } else {
                s.arg.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The names of every switch (to turn them all off: the RAM tool's baseline).
pub fn all_names() -> Vec<String> {
    SWITCHES.iter().map(|s| s.name.to_string()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_switches_go_in_and_each_can_be_left_out() {
        let all = browser_args(&[]);
        assert!(all.starts_with("--process-per-site "));
        assert!(all.contains("--disable-background-networking"));
        assert!(all.contains(&format!("--disable-features={DISABLED_FEATURES}")));
        assert!(!all.contains("  "));
        let some = browser_args(&["process-per-site".to_string()]);
        assert!(!some.contains("process-per-site"));
        assert!(some.contains("--no-pings"));
        assert_eq!(browser_args(&all_names()), "");
    }

    #[test]
    fn only_listed_names_are_known_and_every_switch_is_a_flag() {
        assert!(known("process-per-site"));
        assert!(!known("--process-per-site"));
        assert!(!known("disable-web-security"));
        for s in SWITCHES {
            assert!(s.name == "disable-features" || s.arg.starts_with("--"));
            assert!(!s.arg.contains(' '));
        }
        // No switch that weakens the sandbox or the web's rules.
        let all = browser_args(&[]);
        for bad in ["no-sandbox", "disable-web-security", "remote-debugging"] {
            assert!(!all.contains(bad));
        }
    }

    /// Without this switch a renderer can deadlock as tabs are opened and closed fast (later new tabs grey).
    #[test]
    fn animations_stay_off_the_compositor() {
        assert!(
            browser_args(&[])
                .split(' ')
                .any(|a| a == "--disable-threaded-animation")
        );
    }
}
