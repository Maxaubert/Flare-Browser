//! Built-in ad and tracker blocking (spec section 9, plan PR 7), with Brave's adblock-rust (MPL-2.0, used
//! unmodified; its notice is in `THIRD-PARTY-NOTICES.md`).
//!
//! - [`lists`]: the filter lists (EasyList, EasyPrivacy, uBlock filters) and their fetch with ETags. The lists are
//!   fetched at run time into the profile and never committed nor bundled (their licences are GPLv3 and CC BY-SA).
//! - [`cache`]: `<profile>\adblock\`: the lists, their ETags and times, the compiled engine, the scriptlet
//!   resources and the switches. Every read is capped by the file's size first.
//! - [`worker`]: the thread that reads the cache, fetches (once a day), makes the engine and writes the switches.
//! - [`engine`]: the [`engine::Blocker`] the window asks: a request's verdict and a page's hide rules and
//!   scriptlets, with the person's switches (off everywhere, off for a site).
//!
//! No engine (a first start with no network) blocks nothing; the browser works as before.

pub mod cache;
pub mod engine;
pub mod lists;
pub mod switches;
pub mod worker;

pub use engine::{Blocker, Status, site_key};
pub use lists::ListSource;
pub use switches::Switches;
pub use worker::{Config, Update, Worker};
