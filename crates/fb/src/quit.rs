//! The end of the event loop, and the net under it. `slint::quit_event_loop` is one posted window message: if
//! that is lost, `run_event_loop` never returns and a closed browser stays as a hidden, idle process. So:
//!
//! 1. the loop is asked the usual way;
//! 2. after [`DIRECT_AFTER`] it is ended from inside ([`EndLoop`], no message needed); a timer keeps it turning
//!    until then;
//! 3. after [`KILL_AFTER`] a thread ends the process (a loop that stopped turning, or a step after it that
//!    never returns).
//!
//! Ask only once every file is written. The engine's processes are in the job object and end with us.

use crate::settings_writer;
use fb_win::diag;
use slint::winit_030::winit::event::{StartCause, WindowEvent};
use slint::winit_030::winit::event_loop::ActiveEventLoop;
use slint::winit_030::{CustomApplicationHandler, EventResult};
use std::cell::RefCell;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// How long the posted quit has before the loop is ended from inside.
const DIRECT_AFTER: Duration = Duration::from_millis(500);
/// How long the whole end has before the process is ended. Longer than the usual tail, whose longest wait is
/// `ENGINE_EXIT_LIMIT` (5 s, the engine writing its cookies).
pub const KILL_AFTER: Duration = Duration::from_secs(10);
const TICK: Duration = Duration::from_millis(100);

/// When the end was first asked for.
static ASKED: OnceLock<Instant> = OnceLock::new();

thread_local! {
    static TICKS: RefCell<Option<slint::Timer>> = const { RefCell::new(None) };
}

fn direct_exit_due(asked: Option<Instant>, now: Instant) -> bool {
    asked.is_some_and(|at| now.saturating_duration_since(at) >= DIRECT_AFTER)
}

/// Ends the event loop. On the loop's thread.
pub fn ask() {
    if let Err(e) = slint::quit_event_loop() {
        log::warn!("quit: the event loop could not be asked to end: {e}");
    }
    if ASKED.set(Instant::now()).is_err() {
        return;
    }
    // Keeps the loop turning, so that `EndLoop` is called.
    let ticks = slint::Timer::default();
    ticks.start(slint::TimerMode::Repeated, TICK, || {});
    TICKS.with(|t| *t.borrow_mut() = Some(ticks));
    let backstop = std::thread::Builder::new()
        .name("fb-quit".into())
        .spawn(|| {
            // sync-ok: this thread only waits for the process to end
            std::thread::sleep(KILL_AFTER);
            let written = settings_writer::flush_within(settings_writer::CLOSE_WITHIN);
            log::warn!(
                "quit: not ended after {KILL_AFTER:?} (settings written: {written}): the process is ended"
            );
            fb_win::diag::flush_log(Duration::from_secs(1));
            fb_win::loop_window::end_process();
        });
    if let Err(e) = backstop {
        log::warn!("quit: no backstop thread: {e}");
    }
}

/// The loop has returned: the timer goes, before the platform does.
pub fn loop_ended() {
    TICKS.with(|t| t.borrow_mut().take());
}

/// The winit hook that ends a loop whose posted quit did not arrive. It also tells the log's stall watchdog when the
/// loop turns and when it waits (there is one hook for the whole app).
pub struct EndLoop;

impl CustomApplicationHandler for EndLoop {
    fn new_events(&mut self, _: &ActiveEventLoop, _: StartCause) -> EventResult {
        diag::loop_woke();
        EventResult::Propagate
    }

    fn window_event(
        &mut self,
        _: &ActiveEventLoop,
        _: slint::winit_030::winit::window::WindowId,
        _: Option<&slint::winit_030::winit::window::Window>,
        _: Option<&slint::Window>,
        event: &WindowEvent,
    ) -> EventResult {
        // Until the turn ends or a named piece of work begins.
        diag::crumb(match event {
            WindowEvent::RedrawRequested => "draw",
            WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => "resize",
            _ => "window-event",
        });
        EventResult::Propagate
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) -> EventResult {
        diag::loop_waits();
        if !event_loop.exiting() && direct_exit_due(ASKED.get().copied(), Instant::now()) {
            log::warn!("quit: the posted quit did not arrive: ending the event loop directly");
            event_loop.exit();
        }
        EventResult::Propagate
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_loop_is_ended_from_inside_only_after_the_posted_quit_had_its_time() {
        let at = Instant::now();
        assert!(!direct_exit_due(None, at + KILL_AFTER), "never unasked");
        assert!(!direct_exit_due(Some(at), at));
        assert!(!direct_exit_due(Some(at), at + DIRECT_AFTER - TICK));
        assert!(direct_exit_due(Some(at), at + DIRECT_AFTER));
    }

    #[test]
    fn the_backstop_leaves_the_usual_end_its_time() {
        assert!(KILL_AFTER > DIRECT_AFTER + crate::ENGINE_EXIT_LIMIT);
    }
}
