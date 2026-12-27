//! The page engine behind the [`WebBackend`] seam (copied from Flare's `flare-web`, Windows only).
//!
//! `host` is the real thing: WebView2 (`host.rs`, COM). `fake` is a stand-in with no browser for the app
//! logic's tests. `backend` is the trait and the events between them and the window. `url` holds the
//! address rules and the overlay state machine, `walls` the navigation and permission decisions, `slot`
//! where a view sits, `site` what one site is to the site card, `switches` the engine's Chromium switches,
//! `favicon` the sharp page icon, `page_watch` the errors of a local page, `runtime_use` who has the DevTools Runtime
//! domain.

pub mod backend;
#[cfg(windows)]
pub mod bridge;
#[cfg(windows)]
mod ext_workers;
pub mod fake;
mod favicon;
#[cfg(windows)]
pub mod filter;
pub mod glance;
#[cfg(windows)]
pub mod host;
#[cfg(windows)]
mod lent;
#[cfg(windows)]
mod page_watch;
#[cfg(windows)]
mod page_zoom;
#[cfg(windows)]
pub mod panel;
#[cfg(windows)]
mod runtime_use;
mod scripts;
pub mod site;
#[cfg(windows)]
pub mod sizer;
pub mod slot;
pub mod switches;
pub mod url;
pub mod walls;

pub use backend::*;
