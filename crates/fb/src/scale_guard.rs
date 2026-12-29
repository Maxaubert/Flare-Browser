//! A window whose scale changes and whose size does not (a maximised window as a screen wakes or another one takes over).
//!
//! Slint takes the new scale and keeps the old logical size until a new size comes, and with a larger scale that is more
//! pixels than the window has. Windows sends no new size when the pixels stay the same, so the next draw ended the app
//! ("buffer ... is too small", Max's PC, 2026-12-29 at night; Slint 1.18.1, a TODO in its winit window). So every window of
//! ours is told its size with its new scale.

use slint::platform::WindowEvent as SlintEvent;
use slint::winit_030::winit::event::WindowEvent;
use slint::winit_030::{EventResult, WinitWindowAccessor};

/// Called first in a window's winit hook, before Slint hears of the event.
pub fn follow(w: &slint::Window, ev: &WindowEvent) {
    if let WindowEvent::ScaleFactorChanged { scale_factor, .. } = ev {
        at_scale(w, *scale_factor as f32);
    }
}

/// The hook of a window that has no other use for one.
pub fn watch(w: &slint::Window) {
    w.on_winit_window_event(|w, ev| {
        follow(w, ev);
        EventResult::Propagate
    });
}

fn at_scale(w: &slint::Window, scale: f32) {
    if !scale.is_finite() || scale <= 0.0 {
        return;
    }
    let size = w.size();
    w.dispatch_event(SlintEvent::ScaleFactorChanged {
        scale_factor: scale,
    });
    if size.width > 0 && size.height > 0 {
        w.dispatch_event(SlintEvent::Resized {
            size: size.to_logical(scale),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
    use slint::{ComponentHandle, PhysicalSize};
    use std::cell::RefCell;
    use std::rc::Rc;

    thread_local!(static MADE: RefCell<Option<Rc<MinimalSoftwareWindow>>> = const { RefCell::new(None) });
    struct One;
    impl slint::platform::Platform for One {
        fn create_window_adapter(
            &self,
        ) -> Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError> {
            let w = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
            MADE.with_borrow_mut(|m| *m = Some(w.clone()));
            Ok(w)
        }
    }

    /// Draws the window of 900 x 560 pixels after `change`.
    fn drawn(change: impl FnOnce(&slint::Window)) {
        let _ = slint::platform::set_platform(Box::new(One));
        let app = crate::AppWindow::new().expect("the window");
        app.window().set_size(PhysicalSize::new(900, 560));
        app.show().expect("shown");
        change(app.window());
        assert_eq!(app.window().size(), PhysicalSize::new(900, 560));
        let mut px = vec![slint::Rgb8Pixel::default(); 900 * 560];
        let w = MADE.with_borrow(|m| m.clone()).expect("made");
        w.request_redraw();
        assert!(w.draw_if_needed(|r| {
            r.render(&mut px, 900);
        }));
    }

    #[test]
    #[should_panic(expected = "too small to handle a window of size")]
    fn slint_alone_draws_past_the_window_at_a_larger_scale() {
        // Should this no longer fail after an update of Slint, the guard may go.
        drawn(|w| w.dispatch_event(SlintEvent::ScaleFactorChanged { scale_factor: 2.25 }));
    }

    #[test]
    fn a_window_draws_when_only_its_scale_changed() {
        for scale in [2.25, 1.0, 0.5] {
            drawn(|w| at_scale(w, scale));
        }
    }
}
