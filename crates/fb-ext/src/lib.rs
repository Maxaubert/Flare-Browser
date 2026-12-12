//! fb-ext: Chrome extensions (spec section 12). `manifest` reads and checks an extension's `manifest.json`;
//! `crx` splits a CRX3 file (or a bare zip) and unpacks it safely into a folder that the engine loads with
//! `AddBrowserExtension`; `verify` checks a CRX's signatures; `store` reads a Chrome Web Store id or link and
//! fetches its CRX; `install` stages, commits and removes the folders under `<profile>\extensions\`; `registry`
//! is the list of installed extensions (`extensions.json`). No engine here: the engine calls live behind
//! `fb_web::WebBackend`.

pub mod crx;
pub mod install;
pub mod locales;
pub mod manifest;
pub mod registry;
pub mod store;
pub mod verify;
pub mod warnings;

pub use crx::{CrxError, Unpacked, id_from_key, unpack};
pub use manifest::{Manifest, ManifestError};
pub use registry::{Entry, Registry, Source};
