//! Where a pointer event on the terminal's body goes (PR 18): to the program, as an xterm mouse report, when the
//! program asked for the mouse (DECSET 1000, 1002 or 1003, encoded as SGR with 1006), or to the panel's own
//! selection otherwise. Shift held at the press gives the selection back to the person, as in xterm and Flare. The
//! choice is made at the press and kept until that button's release, so a release always goes where its press went.
//! The rules are Flare's (`term_ui.rs`, `on_down`, `on_move`, `on_up`); the bytes are `fb_term::mouse_report`'s.
//!
//! Pure: no PTY, no window. The panel ([`crate::term::Panel`]) writes the bytes and runs the selection.

use fb_term::click_caret::MouseTracking;
use fb_term::mouse_report::{MouseButton, MouseEvt, MouseKind, MouseMods, encode_mouse};
use fb_term::wheel::{WheelAction, WheelContext, wheel_action};

/// Logical pixels of one wheel notch (Slint's winit backend gives 60 a line step).
pub const NOTCH_PX: f32 = 60.0;

/// One pointer event on the grid: what happened, the button, the cell (view row and column, 0-based) and the
/// modifiers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PtrIn {
    pub kind: MouseKind,
    pub button: Option<MouseButton>,
    pub col: usize,
    pub row: usize,
    pub mods: MouseMods,
}

/// What the panel does with it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Route {
    /// Bytes for the program (a mouse report).
    Report(Vec<u8>),
    /// The panel's own selection takes it (left button only).
    Select,
    /// Nothing: a report the program's mode does not ask for, or a button the panel has no use for.
    Nothing,
}

/// The program's mouse modes, as the emulator reads them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MouseModes {
    pub tracking: MouseTracking,
    pub sgr: bool,
}

fn index(b: MouseButton) -> usize {
    match b {
        MouseButton::Left => 0,
        MouseButton::Middle => 1,
        MouseButton::Right => 2,
    }
}

/// The router's memory between events: the button held, which buttons' presses went to the program, and the last
/// cell reported (moves inside one cell send nothing).
#[derive(Clone, Debug, Default)]
pub struct MouseRouter {
    held: Option<MouseButton>,
    reporting: [bool; 3],
    last_cell: Option<(usize, usize)>,
}

impl MouseRouter {
    /// Forgets everything (another tab in front, a tab closed, the pointer gone).
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// A press went to the program and its release has not come yet.
    pub fn reporting(&self) -> bool {
        self.reporting.iter().any(|r| *r)
    }

    fn report(e: &PtrIn, kind: MouseKind, button: Option<MouseButton>, m: MouseModes) -> Route {
        let evt = MouseEvt {
            kind,
            button,
            col: e.col,
            row: e.row,
            mods: e.mods,
        };
        match encode_mouse(&evt, m.tracking, m.sgr) {
            Some(b) => Route::Report(b),
            None => Route::Nothing,
        }
    }

    /// Where one event goes, given the program's modes now.
    pub fn event(&mut self, e: &PtrIn, m: MouseModes) -> Route {
        let owned = m.tracking != MouseTracking::None && !e.mods.shift;
        let cell = (e.col, e.row);
        match (e.kind, e.button) {
            (MouseKind::Press, Some(b)) => {
                self.held = Some(b);
                if owned {
                    self.reporting[index(b)] = true;
                    self.last_cell = Some(cell);
                    return Self::report(e, MouseKind::Press, Some(b), m);
                }
                if b == MouseButton::Left {
                    Route::Select
                } else {
                    Route::Nothing
                }
            }
            (MouseKind::Release, Some(b)) => {
                if self.held == Some(b) {
                    self.held = None;
                }
                if std::mem::take(&mut self.reporting[index(b)]) {
                    self.last_cell = Some(cell);
                    return Self::report(e, MouseKind::Release, Some(b), m);
                }
                if b == MouseButton::Left {
                    Route::Select
                } else {
                    Route::Nothing
                }
            }
            (MouseKind::Move, _) => match self.held {
                Some(b) if self.reporting[index(b)] => {
                    if self.last_cell == Some(cell) {
                        return Route::Nothing;
                    }
                    self.last_cell = Some(cell);
                    Self::report(e, MouseKind::Move, Some(b), m)
                }
                Some(MouseButton::Left) => Route::Select,
                Some(_) => Route::Nothing,
                None if owned => {
                    if self.last_cell == Some(cell) {
                        return Route::Nothing;
                    }
                    self.last_cell = Some(cell);
                    Self::report(e, MouseKind::Move, None, m)
                }
                None => Route::Nothing,
            },
            // A press or release with no button the terminal knows (back, forward): nothing.
            (_, None) => Route::Nothing,
        }
    }
}

/// The wheel: what turning it does in the terminal. `notches` are whole notches (up positive). With the program
/// owning the mouse (and no Shift), it gets wheel reports at the pointer's cell; on the alternate screen it gets
/// arrow keys (when it asked for them, DECSET 1007); else the view scrolls (None: the caller's own scroll).
pub fn wheel_route(
    notches: i32,
    ctx: &WheelContext,
    shift: bool,
    col: usize,
    row: usize,
) -> Option<WheelAction> {
    let owned = ctx.mouse != MouseTracking::None && !shift;
    if !owned && !(ctx.alt_screen && !shift) {
        return None;
    }
    let mut ctx = *ctx;
    if !owned {
        ctx.mouse = MouseTracking::None;
    }
    Some(wheel_action(notches, &ctx, col, row))
}

/// Whole notches out of an accumulated wheel delta: the notches to act on now, and what is left over.
pub fn take_notches(acc: f32) -> (i32, f32) {
    let n = (acc / NOTCH_PX).trunc();
    (n as i32, acc - n * NOTCH_PX)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SGR_1000: MouseModes = MouseModes {
        tracking: MouseTracking::Vt200,
        sgr: true,
    };
    const SGR_1002: MouseModes = MouseModes {
        tracking: MouseTracking::Drag,
        sgr: true,
    };
    const SGR_1003: MouseModes = MouseModes {
        tracking: MouseTracking::Any,
        sgr: true,
    };
    const NONE: MouseModes = MouseModes {
        tracking: MouseTracking::None,
        sgr: false,
    };

    fn ev(kind: MouseKind, button: Option<MouseButton>, col: usize, row: usize) -> PtrIn {
        PtrIn {
            kind,
            button,
            col,
            row,
            mods: MouseMods::default(),
        }
    }

    fn shifted(mut e: PtrIn) -> PtrIn {
        e.mods.shift = true;
        e
    }

    fn bytes(r: &Route) -> &[u8] {
        match r {
            Route::Report(b) => b,
            other => panic!("expected a report, got {other:?}"),
        }
    }

    #[test]
    fn a_click_in_sgr_1000_is_a_press_and_a_release_at_the_cell() {
        let mut r = MouseRouter::default();
        let down = r.event(
            &ev(MouseKind::Press, Some(MouseButton::Left), 4, 2),
            SGR_1000,
        );
        assert_eq!(bytes(&down), b"\x1b[<0;5;3M");
        let up = r.event(
            &ev(MouseKind::Release, Some(MouseButton::Left), 4, 2),
            SGR_1000,
        );
        assert_eq!(bytes(&up), b"\x1b[<0;5;3m");
        assert!(!r.reporting());
    }

    #[test]
    fn with_no_mouse_mode_the_left_button_selects_and_the_others_do_nothing() {
        let mut r = MouseRouter::default();
        let left = ev(MouseKind::Press, Some(MouseButton::Left), 1, 1);
        assert_eq!(r.event(&left, NONE), Route::Select);
        assert_eq!(
            r.event(&ev(MouseKind::Move, None, 3, 1), NONE),
            Route::Select
        );
        assert_eq!(
            r.event(&ev(MouseKind::Release, Some(MouseButton::Left), 3, 1), NONE),
            Route::Select
        );
        assert_eq!(
            r.event(&ev(MouseKind::Press, Some(MouseButton::Right), 3, 1), NONE),
            Route::Nothing
        );
        assert_eq!(
            r.event(&ev(MouseKind::Move, None, 5, 1), NONE),
            Route::Nothing,
            "no move report and no selection with no button"
        );
    }

    #[test]
    fn shift_gives_the_selection_back_while_the_program_owns_the_mouse() {
        let mut r = MouseRouter::default();
        let down = shifted(ev(MouseKind::Press, Some(MouseButton::Left), 2, 0));
        assert_eq!(r.event(&down, SGR_1000), Route::Select);
        assert_eq!(
            r.event(&shifted(ev(MouseKind::Move, None, 6, 0)), SGR_1000),
            Route::Select
        );
        assert_eq!(
            r.event(
                &shifted(ev(MouseKind::Release, Some(MouseButton::Left), 6, 0)),
                SGR_1000
            ),
            Route::Select
        );
        assert!(!r.reporting());
    }

    #[test]
    fn a_release_goes_where_its_press_went() {
        // Pressed for the program, Shift pressed during the drag: the release is still the program's.
        let mut r = MouseRouter::default();
        r.event(
            &ev(MouseKind::Press, Some(MouseButton::Left), 0, 0),
            SGR_1000,
        );
        let up = r.event(
            &shifted(ev(MouseKind::Release, Some(MouseButton::Left), 0, 0)),
            SGR_1000,
        );
        assert_eq!(bytes(&up), b"\x1b[<4;1;1m");
        // Pressed for the selection, the program asking for the mouse before the release: the selection's.
        r.event(&ev(MouseKind::Press, Some(MouseButton::Left), 0, 0), NONE);
        assert_eq!(
            r.event(
                &ev(MouseKind::Release, Some(MouseButton::Left), 0, 0),
                SGR_1000
            ),
            Route::Select
        );
    }

    #[test]
    fn a_drag_in_1002_reports_each_new_cell_once_and_1000_reports_none() {
        let mut r = MouseRouter::default();
        r.event(
            &ev(MouseKind::Press, Some(MouseButton::Left), 1, 1),
            SGR_1002,
        );
        let m = r.event(&ev(MouseKind::Move, None, 2, 1), SGR_1002);
        assert_eq!(bytes(&m), b"\x1b[<32;3;2M");
        assert_eq!(
            r.event(&ev(MouseKind::Move, None, 2, 1), SGR_1002),
            Route::Nothing,
            "the same cell again sends nothing"
        );
        let mut r = MouseRouter::default();
        r.event(
            &ev(MouseKind::Press, Some(MouseButton::Left), 1, 1),
            SGR_1000,
        );
        assert_eq!(
            r.event(&ev(MouseKind::Move, None, 2, 1), SGR_1000),
            Route::Nothing
        );
    }

    #[test]
    fn hover_moves_are_reported_only_in_1003() {
        let mut r = MouseRouter::default();
        let m = r.event(&ev(MouseKind::Move, None, 7, 3), SGR_1003);
        assert_eq!(bytes(&m), b"\x1b[<35;8;4M");
        assert_eq!(
            r.event(&ev(MouseKind::Move, None, 7, 3), SGR_1003),
            Route::Nothing
        );
        let mut r = MouseRouter::default();
        assert_eq!(
            r.event(&ev(MouseKind::Move, None, 7, 3), SGR_1002),
            Route::Nothing
        );
    }

    #[test]
    fn right_and_middle_buttons_are_reported_with_their_codes() {
        let mut r = MouseRouter::default();
        let d = r.event(
            &ev(MouseKind::Press, Some(MouseButton::Right), 0, 0),
            SGR_1000,
        );
        assert_eq!(bytes(&d), b"\x1b[<2;1;1M");
        let u = r.event(
            &ev(MouseKind::Release, Some(MouseButton::Right), 0, 0),
            SGR_1000,
        );
        assert_eq!(bytes(&u), b"\x1b[<2;1;1m");
        let d = r.event(
            &ev(MouseKind::Press, Some(MouseButton::Middle), 9, 9),
            SGR_1000,
        );
        assert_eq!(bytes(&d), b"\x1b[<1;10;10M");
    }

    #[test]
    fn the_default_encoding_is_used_without_1006() {
        let mut r = MouseRouter::default();
        let m = MouseModes {
            tracking: MouseTracking::Vt200,
            sgr: false,
        };
        let d = r.event(&ev(MouseKind::Press, Some(MouseButton::Left), 4, 2), m);
        assert_eq!(bytes(&d), &[0x1b, b'[', b'M', 32, 37, 35]);
        let u = r.event(&ev(MouseKind::Release, Some(MouseButton::Left), 4, 2), m);
        assert_eq!(bytes(&u), &[0x1b, b'[', b'M', 35, 37, 35]);
    }

    #[test]
    fn modifiers_ride_along_ctrl_and_alt() {
        let mut r = MouseRouter::default();
        let mut e = ev(MouseKind::Press, Some(MouseButton::Left), 0, 0);
        e.mods.ctrl = true;
        e.mods.alt = true;
        assert_eq!(bytes(&r.event(&e, SGR_1000)), b"\x1b[<24;1;1M");
    }

    #[test]
    fn reset_forgets_a_held_report() {
        let mut r = MouseRouter::default();
        r.event(
            &ev(MouseKind::Press, Some(MouseButton::Left), 0, 0),
            SGR_1002,
        );
        assert!(r.reporting());
        r.reset();
        assert!(!r.reporting());
        assert_eq!(
            r.event(&ev(MouseKind::Move, None, 1, 0), SGR_1002),
            Route::Nothing
        );
    }

    fn ctx(mouse: MouseTracking, alt_screen: bool) -> WheelContext {
        WheelContext {
            mouse,
            sgr_mouse: true,
            alt_screen,
            alternate_scroll: true,
            app_cursor: false,
        }
    }

    #[test]
    fn the_wheel_reports_to_an_owning_program_and_scrolls_the_view_otherwise() {
        assert_eq!(
            wheel_route(1, &ctx(MouseTracking::Vt200, false), false, 4, 9),
            Some(WheelAction::Bytes(b"\x1b[<64;5;10M".to_vec()))
        );
        assert_eq!(
            wheel_route(-1, &ctx(MouseTracking::Vt200, false), false, 4, 9),
            Some(WheelAction::Bytes(b"\x1b[<65;5;10M".to_vec()))
        );
        // Shift scrolls the view, as with no mode at all.
        assert_eq!(
            wheel_route(1, &ctx(MouseTracking::Vt200, false), true, 4, 9),
            None
        );
        assert_eq!(
            wheel_route(1, &ctx(MouseTracking::None, false), false, 4, 9),
            None
        );
        // The alternate screen with no mouse mode gets arrows.
        assert_eq!(
            wheel_route(1, &ctx(MouseTracking::None, true), false, 0, 0),
            Some(WheelAction::Bytes(b"\x1b[A\x1b[A\x1b[A".to_vec()))
        );
    }

    #[test]
    fn notches_come_out_whole_and_keep_the_rest() {
        assert_eq!(take_notches(60.0), (1, 0.0));
        assert_eq!(take_notches(150.0), (2, 30.0));
        assert_eq!(take_notches(-90.0), (-1, -30.0));
        assert_eq!(take_notches(20.0), (0, 20.0));
    }
}
