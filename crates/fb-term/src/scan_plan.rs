//! The time budget of a sliced walk over a buffer (rule 16; Prism Terminal's `linkScanPlan`, #167).
//!
//! The find jobs (`find.rs`) walk the buffer in slices that stop once this budget is spent. The
//! budget covers the visiting too, so the work the caller does per line is inside the slice.

/// The time budget of one slice, in milliseconds.
pub const SLICE_MS: f64 = 8.0;
