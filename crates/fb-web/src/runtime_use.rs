//! Who needs the DevTools Runtime domain of a tab's page: the page bridge ([`crate::bridge`]) and the watch of a local
//! page's errors ([`crate::page_watch`]). One view has one domain, so this is the only place that turns it on or off:
//! neither user can take it from the other, and it is never turned off and on again under one that has it.

use std::cell::Cell;

use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2;

use crate::backend::BRIDGE_BINDING;
use crate::bridge::{binding_params, call};
use crate::url::is_local_url;

/// The users of one page view's Runtime domain.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Users {
    bridge: bool,
    watch: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    RuntimeOn,
    RuntimeOff,
    BindingOn,
    BindingOff,
    LogOn,
    LogOff,
}

/// The DevTools calls that take the domain from `was` to `now`, in their order.
fn steps(was: Users, now: Users) -> Vec<Step> {
    let on = |u: Users| u.bridge || u.watch;
    let mut out = Vec::new();
    if on(now) && !on(was) {
        out.push(Step::RuntimeOn);
    }
    match (was.bridge, now.bridge) {
        (false, true) => out.push(Step::BindingOn),
        // Turning the domain off drops the binding with it.
        (true, false) if on(now) => out.push(Step::BindingOff),
        _ => {}
    }
    match (was.watch, now.watch) {
        (false, true) => out.push(Step::LogOn),
        (true, false) => out.push(Step::LogOff),
        _ => {}
    }
    if on(was) && !on(now) {
        out.push(Step::RuntimeOff);
    }
    out
}

/// One page view's Runtime domain.
pub(crate) struct RuntimeUse {
    users: Cell<Users>,
    /// Local pages are watched in this view.
    watches: bool,
}

impl RuntimeUse {
    pub(crate) fn new(watches: bool) -> Self {
        Self {
            users: Cell::default(),
            watches,
        }
    }

    /// A new document at `url` is in place, and the bridge wants it or not. A local page keeps the domain the bridge
    /// had on: turned off and on again it would tell the page's first errors twice.
    pub(crate) fn committed(&self, webview: &ICoreWebView2, url: &str, bridge: bool) {
        let watch = self.users.get().watch || (self.watches && is_local_url(url));
        self.go(webview, Users { bridge, watch });
    }

    pub(crate) fn set_bridge(&self, webview: &ICoreWebView2, bridge: bool) {
        let now = Users {
            bridge,
            ..self.users.get()
        };
        self.go(webview, now);
    }

    pub(crate) fn set_watch(&self, webview: &ICoreWebView2, watch: bool) {
        let now = Users {
            watch,
            ..self.users.get()
        };
        self.go(webview, now);
    }

    /// The page's errors are watched.
    pub(crate) fn watching(&self) -> bool {
        self.users.get().watch
    }

    fn go(&self, webview: &ICoreWebView2, now: Users) {
        for step in steps(self.users.replace(now), now) {
            let (method, params) = match step {
                Step::RuntimeOn => ("Runtime.enable", "{}".to_string()),
                Step::RuntimeOff => ("Runtime.disable", "{}".to_string()),
                Step::BindingOn => ("Runtime.addBinding", binding_params()),
                Step::BindingOff => (
                    "Runtime.removeBinding",
                    serde_json::json!({ "name": BRIDGE_BINDING }).to_string(),
                ),
                Step::LogOn => ("Log.enable", "{}".to_string()),
                Step::LogOff => ("Log.disable", "{}".to_string()),
            };
            call(webview, method, &params, move |a| {
                if a.is_none() {
                    log::warn!("{method} failed");
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_user_gets_the_domain_and_leaves_it_to_the_other() {
        use Step::*;
        let u = |n: u8| Users {
            bridge: n & 1 != 0,
            watch: n & 2 != 0,
        };
        // From (none, bridge, watch, both) to the same four.
        let want: [[&[Step]; 4]; 4] = [
            [
                &[],
                &[RuntimeOn, BindingOn],
                &[RuntimeOn, LogOn],
                &[RuntimeOn, BindingOn, LogOn],
            ],
            [&[RuntimeOff], &[], &[BindingOff, LogOn], &[LogOn]],
            [
                &[LogOff, RuntimeOff],
                &[BindingOn, LogOff],
                &[],
                &[BindingOn],
            ],
            [&[LogOff, RuntimeOff], &[LogOff], &[BindingOff], &[]],
        ];
        for (was, row) in (0u8..).zip(want) {
            for (now, steps_wanted) in (0u8..).zip(row) {
                assert_eq!(steps(u(was), u(now)), steps_wanted, "{was} to {now}");
            }
        }
    }
}
