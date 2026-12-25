//! The settings saves of the running window, off its thread (audit 2026-12-13, 17): each one flushes the file to the
//! disk before it replaces it, which can stall on a slow or scanned disk. One thread runs them in the order they
//! were asked for, so two changes of one object never lose each other. The quit and the session's end wait for
//! them ([`flush_within`]).

use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use serde_json::Value;

use crate::{Ctl, with_app};

/// The newest value of a setting that changes many times a second, until it is written: a save that waits takes the
/// newest one, so a slow disk never gets a queue of them.
#[derive(Clone, Default)]
pub struct Latest(Arc<Mutex<Option<Value>>>);

impl Latest {
    /// Saves `value` with `save`. The windows are not told: whoever sets it shows it everywhere.
    pub fn save(
        &self,
        what: &'static str,
        value: Value,
        save: impl FnOnce(Value) -> Result<(), String> + Send + 'static,
    ) {
        let waiting = (self.0.lock().unwrap_or_else(|e| e.into_inner())).replace(value);
        if waiting.is_some() {
            return;
        }
        let slot = Arc::clone(&self.0);
        run(Box::new(move || {
            let newest = slot.lock().unwrap_or_else(|e| e.into_inner()).take();
            if let Some(Err(e)) = newest.map(save) {
                log::warn!("{what}: {e}");
            }
        }));
    }
}

type Job = Box<dyn FnOnce() + Send>;

/// How long the quit and the session's end wait for the saves asked for.
pub const CLOSE_WITHIN: Duration = Duration::from_secs(2);

/// The writer thread's queue (None: it could not start, and a save runs where it is asked).
fn queue() -> Option<&'static Sender<Job>> {
    static QUEUE: OnceLock<Option<Sender<Job>>> = OnceLock::new();
    QUEUE
        .get_or_init(|| {
            let (tx, rx) = channel::<Job>();
            std::thread::Builder::new()
                .name("fb-settings".into())
                .spawn(move || {
                    while let Ok(job) = rx.recv() {
                        job();
                    }
                })
                .inspect_err(|e| log::warn!("the settings' thread: {e}"))
                .ok()
                .map(|_| tx)
        })
        .as_ref()
}

fn run(job: Job) {
    match queue() {
        Some(q) => {
            if let Err(back) = q.send(job) {
                (back.0)();
            }
        }
        None => job(),
    }
}

/// Runs `save` on the writer's thread. A save that fails is logged under `what`, and `failed` is told its reason
/// on the window's thread.
pub fn later(
    what: &'static str,
    save: impl FnOnce() -> Result<(), String> + Send + 'static,
    failed: impl FnOnce(&mut Ctl, String) + Send + 'static,
) {
    run(Box::new(move || {
        let Err(e) = save() else {
            // The other windows hold copies of some settings.
            let _ = slint::invoke_from_event_loop(|| with_app(Ctl::prefs_changed));
            return;
        };
        log::warn!("{what}: {e}");
        // No event loop (a test, or the window has gone): the log line is all.
        let _ = slint::invoke_from_event_loop(move || with_app(move |c| failed(c, e)));
    }));
}

/// Waits until every save asked for so far is done, for at most `max`; true when they are.
pub fn flush_within(max: Duration) -> bool {
    let (tx, rx) = channel::<()>();
    run(Box::new(move || {
        let _ = tx.send(());
    }));
    rx.recv_timeout(max).is_ok() // sync-ok: the quit, the session's end and the e2e hook, bounded by `max`
}

#[cfg(test)]
mod tests {
    use super::*;

    /// While the thread is busy the values of one setting do not queue up: the last one is written, once.
    #[test]
    fn only_the_newest_of_many_values_is_written() {
        let (go, wait) = channel::<()>();
        run(Box::new(move || {
            // sync-ok: a test's slow disk
            let _ = wait.recv_timeout(CLOSE_WITHIN);
        }));
        let (latest, seen) = (Latest::default(), Arc::new(Mutex::new(Vec::new())));
        for i in 0..50 {
            let seen = Arc::clone(&seen);
            latest.save("a test", i.into(), move |v| {
                seen.lock().unwrap().push(v);
                Ok(())
            });
        }
        go.send(()).unwrap();
        assert!(flush_within(CLOSE_WITHIN));
        assert_eq!(*seen.lock().unwrap(), [Value::from(49)]);
    }

    /// The saves run in the order asked, off the caller's thread, and a flush waits for them.
    #[test]
    fn saves_run_in_order_and_a_flush_waits() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        for i in 0..5 {
            let seen = Arc::clone(&seen);
            later(
                "a test",
                move || {
                    // sync-ok: a test's slow disk
                    std::thread::sleep(Duration::from_millis(5));
                    let here = std::thread::current().name().map(str::to_string);
                    seen.lock().unwrap().push((i, here));
                    Ok(())
                },
                |_, _| {},
            );
        }
        assert!(flush_within(CLOSE_WITHIN));
        let seen = seen.lock().unwrap();
        let order: Vec<i32> = seen.iter().map(|s| s.0).collect();
        assert_eq!(order, [0, 1, 2, 3, 4]);
        assert!(seen.iter().all(|s| s.1.as_deref() == Some("fb-settings")));
    }
}
