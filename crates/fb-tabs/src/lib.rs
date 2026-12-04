//! fb-tabs: the pure tab logic of Flare Browser (adapted from Flare's `flare-tabs`). The page-tab list and
//! its rules, the used list and the Ctrl walk, the drag state machine, the chord table and the sidebar's
//! sizes, and the saved session (`restore` reads and writes it as JSON, `tabs_store` keeps the file). No Slint,
//! no engine, no clock: the app calls it.

pub mod keymap;
pub mod model;
pub mod restore;
pub mod sidebar;
pub mod tab_drag;
pub mod tab_drop;
pub mod tab_mru;
pub mod tabs;
pub mod tabs_store;
