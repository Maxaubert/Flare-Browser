//! fb-tabs: the pure tab logic of Flare Browser (adapted from Flare's `flare-tabs`). The page-tab list and
//! its rules, the used list and the Ctrl walk, the drag state machine, the chord table and the sidebar's
//! sizes, the saved session (`restore` reads and writes it as JSON, `tabs_store` keeps the file), and when tabs
//! sleep (`sleep`), the browser's own pages as tabs (`app_tabs`), the layout of split view (`split`), named sets of tabs (`rooms`), and where a tab dragged over the page goes (`drag_zone`). No Slint, no engine, no clock: the app calls it.

pub mod app_tabs;
pub mod drag_zone;
pub mod keymap;
pub mod model;
pub mod restore;
pub mod rooms;
pub mod sidebar;
pub mod sleep;
pub mod split;
pub mod tab_drag;
pub mod tab_drop;
pub mod tab_mru;
pub mod tabs;
pub mod tabs_store;
