//! fb-ext: Chrome extension packages (spec section 12). `manifest` reads and checks an extension's
//! `manifest.json`; `crx` splits a CRX3 file (or a bare zip) and unpacks it safely into a folder that the
//! engine loads with `AddBrowserExtension`. No network and no engine here: the engine calls live behind
//! `fb_web::WebBackend`.

pub mod crx;
pub mod manifest;

pub use crx::{CrxError, Unpacked, id_from_key, unpack};
pub use manifest::{Manifest, ManifestError};
