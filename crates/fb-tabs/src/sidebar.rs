//! The tab sidebar's state and sizes (the idea of Flare's `flare-tabs/src/sidebar_state.rs`, cut to two
//! widths and no slide: spec section 13 keeps motion under 150 ms, so the width changes at once). Every row
//! has the same pitch, so a drag's lanes come from the row count alone.

use crate::tab_drop::Lane;

/// How the sidebar shows the tabs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SidebarMode {
    /// Icon and title.
    #[default]
    Expanded,
    /// Icons only.
    Collapsed,
}

impl SidebarMode {
    pub fn toggled(self) -> Self {
        match self {
            SidebarMode::Expanded => SidebarMode::Collapsed,
            SidebarMode::Collapsed => SidebarMode::Expanded,
        }
    }

    /// The sidebar's width in logical pixels.
    pub fn width(self) -> f32 {
        match self {
            SidebarMode::Expanded => EXPANDED_W,
            SidebarMode::Collapsed => COLLAPSED_W,
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            SidebarMode::Expanded => "expanded",
            SidebarMode::Collapsed => "collapsed",
        }
    }
}

/// The expanded sidebar's width (logical pixels).
pub const EXPANDED_W: f32 = 224.0;
/// The collapsed sidebar's width: one icon column.
pub const COLLAPSED_W: f32 = 48.0;
/// One tab row's height.
pub const ROW_H: f32 = 30.0;
/// The gap between two rows.
pub const ROW_GAP: f32 = 2.0;
/// From one row's top to the next one's.
pub const ROW_PITCH: f32 = ROW_H + ROW_GAP;

/// The lanes of `n` rows whose first row starts at `top` (along the sidebar, in the same units as the
/// pointer's y), for [`crate::tab_drag::TabDrag`].
pub fn row_lanes(n: usize, top: f64) -> Vec<Lane> {
    let pitch = f64::from(ROW_PITCH);
    (0..n)
        .map(|i| {
            let left = top + pitch * i as f64;
            Lane {
                left,
                width: pitch,
                mid: left + pitch / 2.0,
            }
        })
        .collect()
}

/// The span the rows of a drag stay inside: from the first row of the group to the end of its last row.
pub fn row_span(first: usize, count: usize, top: f64) -> (f64, f64) {
    let pitch = f64::from(ROW_PITCH);
    let low = top + pitch * first as f64;
    (low, low + pitch * count as f64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tab_drop::drop_slot;

    #[test]
    fn the_mode_toggles_and_names_its_width() {
        assert_eq!(SidebarMode::default(), SidebarMode::Expanded);
        assert_eq!(SidebarMode::Expanded.toggled(), SidebarMode::Collapsed);
        assert_eq!(SidebarMode::Collapsed.toggled(), SidebarMode::Expanded);
        assert!(SidebarMode::Collapsed.width() < SidebarMode::Expanded.width());
        assert_eq!(SidebarMode::Collapsed.word(), "collapsed");
    }

    #[test]
    fn lanes_follow_the_row_pitch_and_a_drag_lands_by_them() {
        let lanes = row_lanes(3, 100.0);
        assert_eq!(lanes.len(), 3);
        assert_eq!(lanes[1].left, 100.0 + f64::from(ROW_PITCH));
        assert_eq!(lanes[2].mid, 100.0 + 2.5 * f64::from(ROW_PITCH));
        // The first row dragged down past the third row's middle lands at the end.
        let past = 2.0 * f64::from(ROW_PITCH) + 1.0;
        assert_eq!(drop_slot(&lanes, 0, past), 3);
        assert_eq!(row_span(1, 2, 10.0), (10.0 + 32.0, 10.0 + 96.0));
    }
}
