//! The engine's part of a panel ([`crate::Slot::panel`]): a page of the app's own beside the tabs (the chat). It may
//! answer what an AI tool asks, so nothing but the app's own page may speak in it:
//!
//! - A profile of its own ([`PROFILE`]), kept in memory only. Extensions run in the person's profile, never here, and no
//!   site's cookies are here.
//! - Its page comes from the exe as text (`NavigateToString`), never from a file or an address: an AI tool that can write
//!   files cannot change it, and no tab can open it.
//! - It goes nowhere else: every other navigation, a new window, a download and a permission is refused. A
//!   dropped file goes to the page, which attaches it; one it does not take would be a navigation.
//! - It alone has web messages: each one the page posts is a `WebEvent::Said`, and [`tell`] posts one to the page.

use std::cell::Cell;

use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::{
    DownloadStartingEventHandler, NavigationStartingEventHandler, NewWindowRequestedEventHandler,
    PermissionRequestedEventHandler, WebMessageReceivedEventHandler,
};
use windows::core::{HSTRING, Interface};

use crate::backend::{ViewSink, WebEvent};
use crate::host::get_string;

/// The panels' profile.
pub const PROFILE: &str = "panel";
/// The largest message taken from the page.
const SAID_MAX: usize = 1024 * 1024;

/// The name of the profile the view is in ("" when the engine does not say).
pub(crate) fn profile_of(webview: &ICoreWebView2) -> String {
    let profile = webview
        .cast::<ICoreWebView2_13>()
        // SAFETY: a live COM object.
        .and_then(|w| unsafe { w.Profile() });
    profile.map_or_else(
        |_| String::new(),
        // SAFETY: as above.
        |p| get_string(|s| unsafe { p.ProfileName(s) }),
    )
}

/// The panel's settings and walls. A wall that cannot be put up is an error: there is no panel then.
pub(crate) fn configure(
    webview: &ICoreWebView2,
    controller: &ICoreWebView2Controller,
    events: ViewSink,
) -> Result<(), String> {
    walls(webview, controller, events).map_err(|e| format!("the panel's walls: {}", e.message()))
}

fn walls(
    webview: &ICoreWebView2,
    controller: &ICoreWebView2Controller,
    events: ViewSink,
) -> windows::core::Result<()> {
    let mut token = 0i64;
    // SAFETY: live COM objects of this thread; the handlers use only the live arguments of their own call.
    unsafe {
        let s = webview.Settings()?;
        s.SetIsWebMessageEnabled(true)?;
        s.SetAreHostObjectsAllowed(false)?;
        s.SetIsStatusBarEnabled(false)?;
        s.SetAreDefaultContextMenusEnabled(false)?;
        s.SetAreDevToolsEnabled(false)?;
        s.SetIsZoomControlEnabled(false)?;
        // Its reload, print and find keys would act on the app's page as on a site.
        s.cast::<ICoreWebView2Settings3>()?
            .SetAreBrowserAcceleratorKeysEnabled(false)?;
        let s4 = s.cast::<ICoreWebView2Settings4>()?;
        s4.SetIsPasswordAutosaveEnabled(false)?;
        s4.SetIsGeneralAutofillEnabled(false)?;
        controller
            .cast::<ICoreWebView2Controller4>()?
            .SetAllowExternalDrop(true)?;

        let shown = Cell::new(false);
        let h = NavigationStartingEventHandler::create(Box::new(move |_w, args| {
            let Some(args) = args else { return Ok(()) };
            // The page the app gave ([`show`]), once.
            let own = get_string(|p| args.Uri(p)).starts_with("data:text/html");
            if !own || shown.replace(true) {
                args.SetCancel(true)?;
            }
            Ok(())
        }));
        webview.add_NavigationStarting(&h, &mut token)?;
        let h = NewWindowRequestedEventHandler::create(Box::new(|_w, args| match args {
            Some(a) => a.SetHandled(true),
            None => Ok(()),
        }));
        webview.add_NewWindowRequested(&h, &mut token)?;
        let h = PermissionRequestedEventHandler::create(Box::new(|_w, args| match args {
            Some(a) => a.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY),
            None => Ok(()),
        }));
        webview.add_PermissionRequested(&h, &mut token)?;
        let h = DownloadStartingEventHandler::create(Box::new(|_w, args| match args {
            Some(a) => a.SetCancel(true),
            None => Ok(()),
        }));
        webview
            .cast::<ICoreWebView2_4>()?
            .add_DownloadStarting(&h, &mut token)?;
        let h = WebMessageReceivedEventHandler::create(Box::new(move |_w, args| {
            let Some(args) = args else { return Ok(()) };
            let text = get_string(|p| args.TryGetWebMessageAsString(p));
            if !text.is_empty() && text.len() <= SAID_MAX {
                events.send(|_| WebEvent::Said(text));
            }
            Ok(())
        }));
        webview.add_WebMessageReceived(&h, &mut token)
    }
}

/// Puts the app's page in the view.
pub(crate) fn show(webview: &ICoreWebView2, html: &str) {
    // SAFETY: a live COM object; the string outlives the call.
    if let Err(e) = unsafe { webview.NavigateToString(&HSTRING::from(html)) } {
        log::warn!("the panel's page: {}", e.message());
    }
}

/// Posts `json` to the page.
pub(crate) fn tell(webview: &ICoreWebView2, json: &str) {
    // SAFETY: as in `show`.
    if let Err(e) = unsafe { webview.PostWebMessageAsJson(&HSTRING::from(json)) } {
        log::debug!("a message for the panel: {}", e.message());
    }
}
