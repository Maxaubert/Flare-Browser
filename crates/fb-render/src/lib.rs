//! Window-free terminal grid rendering: the grid model, layout into a scene, and the CPU painter.

pub mod blend;
pub mod color;
pub mod cpu;
pub mod decor;
pub mod fallback;
pub mod font_catalog;
pub mod glyph;
pub mod grid;
pub mod hit;
pub mod metrics;
pub mod presentation;
pub mod raster;
pub mod scene;
pub mod shapes;
