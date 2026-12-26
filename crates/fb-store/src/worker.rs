//! [`Db`]: the store's own thread. It opens the file and then takes jobs in the order they were sent: a write
//! is applied (and committed) at once, a read is answered through its [`Reply`]. Sending never waits on the
//! file, so the window and a page load never wait on the database. A store that could not be opened answers
//! every read with [`Answer::Failed`] and drops the writes (the browser still works, unrecorded).
//!
//! A suggestion question that a newer one has already followed in the queue is skipped (its reply is never
//! called): each keystroke asks one, and only the newest answer is shown.
//!
//! What a delete leaves to do (the file's log, the backups) waits until no job does, one backup at a time. A file that
//! has to be written anew waits for a quiet moment ([`SHRINK_AFTER`]).

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, TryRecvError, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::{Answer, Read, Store, Write};

/// Where a read's answer goes. It is called on the store's thread.
pub type Reply = Box<dyn FnOnce(Answer) + Send>;

/// How long no job came before the live file is written anew (once in the life of a file, seldom more): it can take a
/// second, and a suggestion would wait for it.
const SHRINK_AFTER: Duration = Duration::from_millis(if cfg!(test) { 50 } else { 5000 });
/// How long a quit goes on with the backups: the next run does the rest. A quit waits for it on the window's thread.
const CLOSE_BUDGET: Duration = Duration::from_millis(200);

enum Job {
    Write(Write),
    Read(Read, Reply),
    /// The day's backup, with these files beside the database.
    Backup {
        day: String,
        files: Vec<PathBuf>,
    },
    /// Answers once every job sent before it is done.
    Flush(Sender<()>),
    /// Keeps the thread busy for a while (tests: a page load must not wait on a busy store).
    #[cfg(test)]
    Pause(Duration),
}

/// How the store's thread opens its store.
enum Opener {
    File(PathBuf),
    #[cfg(test)]
    Memory,
}

pub struct Db {
    tx: Mutex<Option<Sender<Job>>>,
    thread: Mutex<Option<JoinHandle<()>>>,
    /// Disconnects when the thread ends (its sender is dropped on the way out), so a close can wait a
    /// bounded time.
    ended: Mutex<Option<Receiver<()>>>,
    /// The writes that did not reach the file ([`Db::failed_writes`]).
    failed: Arc<AtomicUsize>,
}

impl Db {
    /// Starts the thread that opens `path` (made when it is missing).
    pub fn open(path: PathBuf) -> Self {
        Self::start(Opener::File(path))
    }

    /// A store in memory (tests).
    #[cfg(test)]
    fn in_memory() -> Self {
        Self::start(Opener::Memory)
    }

    fn start(opener: Opener) -> Self {
        let (tx, rx) = channel();
        let (ended_tx, ended_rx) = channel::<()>();
        let failed = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&failed);
        let thread = std::thread::Builder::new()
            .name("fb-store".into())
            .spawn(move || {
                let _ended = ended_tx;
                run(opener, rx, &count);
            });
        let thread = match thread {
            Ok(t) => Some(t),
            Err(e) => {
                log::error!("the store's thread could not start: {e}");
                None
            }
        };
        Self {
            tx: Mutex::new(thread.as_ref().map(|_| tx)),
            thread: Mutex::new(thread),
            ended: Mutex::new(Some(ended_rx)),
            failed,
        }
    }

    fn send(&self, job: Job) -> bool {
        match self.tx.lock() {
            Ok(tx) => tx.as_ref().is_some_and(|tx| tx.send(job).is_ok()),
            Err(_) => false,
        }
    }

    /// Queues a write.
    pub fn write(&self, w: Write) {
        if !self.send(Job::Write(w)) {
            self.failed.fetch_add(1, Ordering::Relaxed);
            log::debug!("the store is closed: a write was dropped");
        }
    }

    /// Queues a read; `reply` gets the answer on the store's thread. A closed store never calls it.
    pub fn read(&self, r: Read, reply: Reply) {
        if !self.send(Job::Read(r, reply)) {
            log::debug!("the store is closed: a read was dropped");
        }
    }

    /// Queues the backup of `day` ([`crate::backup::day_name`]): nothing is done when the day has one, or when the store
    /// is not open.
    pub fn backup(&self, day: String, files: Vec<PathBuf>) {
        self.send(Job::Backup { day, files });
    }

    /// Waits until every job sent before is done, for up to `within`. False when it was not.
    pub fn flush(&self, within: Duration) -> bool {
        let (tx, rx) = channel();
        self.send(Job::Flush(tx)) && rx.recv_timeout(within).is_ok()
    }

    /// How many writes so far did not reach the file: the write failed, or the store was not open. [`Db::flush`] only
    /// says the jobs were run, so a caller that must know its writes are in asks this after it.
    pub fn failed_writes(&self) -> usize {
        self.failed.load(Ordering::Relaxed)
    }

    /// Ends the thread after the jobs sent before (the file is closed, its log folded in), waiting as long
    /// as that takes.
    pub fn close(&self) {
        self.stop_taking();
        let thread = self.thread.lock().ok().and_then(|mut t| t.take());
        if let Some(t) = thread {
            let _ = t.join();
        }
    }

    /// Ends the thread after the jobs sent before, waiting at most `within`. True when it ended; else it is
    /// left to finish on its own (the app is quitting, and a quit never waits on the file).
    pub fn close_within(&self, within: Duration) -> bool {
        self.stop_taking();
        let ended = self.ended.lock().ok().and_then(|mut e| e.take());
        let done = match ended {
            // The thread's sender is dropped as it ends: a disconnect, never a message.
            Some(rx) => matches!(rx.recv_timeout(within), Err(RecvTimeoutError::Disconnected)),
            // Closed before: done when the thread is.
            None => self
                .thread
                .lock()
                .ok()
                .is_none_or(|t| t.as_ref().is_none_or(JoinHandle::is_finished)),
        };
        let thread = self.thread.lock().ok().and_then(|mut t| t.take());
        if let Some(t) = thread {
            if done {
                let _ = t.join();
            } else {
                // Detached: dropping a handle does not stop the thread.
                drop(t);
            }
        }
        done
    }

    /// No job is taken from now on.
    fn stop_taking(&self) {
        if let Ok(mut tx) = self.tx.lock() {
            tx.take();
        }
    }

    #[cfg(test)]
    fn pause(&self, d: Duration) {
        self.send(Job::Pause(d));
    }
}

impl Drop for Db {
    fn drop(&mut self) {
        self.close();
    }
}

fn run(opener: Opener, rx: Receiver<Job>, failed: &AtomicUsize) {
    let store = match opener {
        Opener::File(path) => Store::open(&path),
        #[cfg(test)]
        Opener::Memory => Store::in_memory(),
    };
    let store = match store {
        Ok(s) => Some(s),
        Err(e) => {
            log::error!("the store did not open: {e}");
            None
        }
    };
    let why = "the store is not open".to_string();
    let mut queue: VecDeque<Job> = VecDeque::new();
    loop {
        if queue.is_empty() {
            let next = match rx.try_recv() {
                Err(TryRecvError::Empty) => {
                    if store.as_ref().is_some_and(Store::forget_step) {
                        continue;
                    }
                    match store.as_ref().filter(|s| s.unshrunk()) {
                        Some(s) => match rx.recv_timeout(SHRINK_AFTER) {
                            Err(RecvTimeoutError::Timeout) => {
                                s.shrink_left();
                                continue;
                            }
                            Err(RecvTimeoutError::Disconnected) => Err(TryRecvError::Disconnected),
                            Ok(job) => Ok(job),
                        },
                        None => rx.recv().map_err(|_| TryRecvError::Disconnected),
                    }
                }
                next => next,
            };
            match next {
                Ok(job) => queue.push_back(job),
                Err(_) => break,
            }
        }
        // Everything already sent joins the queue, in order, so a stale question can be seen.
        queue.extend(rx.try_iter());
        let Some(job) = queue.pop_front() else {
            continue;
        };
        match job {
            Job::Write(w) => match store.as_ref().map(|s| s.apply_first(&w)) {
                Some(Ok(())) => {}
                Some(Err(e)) => {
                    failed.fetch_add(1, Ordering::Relaxed);
                    log::warn!("a store write failed: {e}");
                }
                None => {
                    failed.fetch_add(1, Ordering::Relaxed);
                }
            },
            Job::Read(r, reply) => {
                if matches!(r, Read::Suggest { .. }) && queue.iter().any(is_suggest) {
                    // A newer suggestion question follows: this answer would be dropped anyway.
                    drop(reply);
                    continue;
                }
                reply(match &store {
                    Some(s) => s.answer(&r),
                    None => Answer::Failed(why.clone()),
                });
            }
            Job::Backup { day, files } => {
                let t0 = Instant::now();
                match store.as_ref().map(|s| s.backup(&day, &files)) {
                    Some(Ok(true)) => log::info!("the backup of {day}: {:?}", t0.elapsed()),
                    // The next look tries again.
                    Some(Err(e)) => log::warn!("no backup: {e}"),
                    Some(Ok(false)) | None => {}
                }
            }
            Job::Flush(done) => {
                let _ = done.send(());
            }
            #[cfg(test)]
            Job::Pause(d) => std::thread::sleep(d),
        }
    }
    let t0 = Instant::now();
    if let Some(s) = store {
        s.close(CLOSE_BUDGET);
    }
    log::debug!("the store closed in {:?}", t0.elapsed());
}

fn is_suggest(job: &Job) -> bool {
    matches!(job, Job::Read(Read::Suggest { .. }, _))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    fn ask(db: &Db, r: Read) -> Answer {
        let (tx, rx) = channel();
        db.read(
            r,
            Box::new(move |a| {
                let _ = tx.send(a);
            }),
        );
        rx.recv_timeout(Duration::from_secs(10)).unwrap()
    }

    fn visit(url: &str, time: i64) -> Write {
        Write::Visit {
            url: url.into(),
            title: String::new(),
            time,
        }
    }

    #[test]
    fn writes_and_reads_are_done_in_order() {
        let db = Db::in_memory();
        db.write(visit("https://a.example/", 1));
        db.write(visit("https://b.example/", 2));
        match ask(
            &db,
            Read::History {
                text: String::new(),
                limit: 10,
            },
        ) {
            Answer::History(h) => assert_eq!(h.len(), 2),
            other => panic!("{other:?}"),
        }
        assert!(db.flush(Duration::from_secs(5)));
    }

    #[test]
    fn a_page_load_never_waits_on_a_busy_store() {
        let db = Db::in_memory();
        db.pause(Duration::from_millis(600));
        // A thousand visits are queued while the store is busy: sending takes no time.
        let t0 = Instant::now();
        for i in 0..1000 {
            db.write(visit(&format!("https://a.example/{i}"), i));
        }
        let sent = t0.elapsed();
        assert!(
            sent < Duration::from_millis(100),
            "sending waited: {sent:?}"
        );
        assert!(db.flush(Duration::from_secs(20)));
        match ask(
            &db,
            Read::History {
                text: String::new(),
                limit: 2000,
            },
        ) {
            Answer::History(h) => assert_eq!(h.len(), 1000),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_store_that_did_not_open_answers_failed() {
        let dir = tempfile::tempdir().unwrap();
        // A folder where the file should be: SQLite cannot open it.
        let path = dir.path().join("browser.db");
        std::fs::create_dir(&path).unwrap();
        let db = Db::open(path);
        db.write(visit("https://a.example/", 1));
        assert!(matches!(ask(&db, Read::Bookmarks), Answer::Failed(_)));
        assert_eq!(db.failed_writes(), 1, "a dropped write is counted");
    }

    #[test]
    fn a_failed_write_is_counted_though_the_flush_is_done() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("browser.db");
        drop(Store::open(&path).unwrap());
        rusqlite::Connection::open(&path)
            .unwrap()
            .execute_batch(
                "CREATE TRIGGER no_b BEFORE INSERT ON urls WHEN NEW.url LIKE '%b.example%'
                 BEGIN SELECT RAISE(ABORT, 'refused'); END;",
            )
            .unwrap();
        let db = Db::open(path);
        db.write(visit("https://a.example/", 1));
        assert!(db.flush(Duration::from_secs(10)));
        assert_eq!(db.failed_writes(), 0);
        db.write(visit("https://b.example/", 2));
        assert!(db.flush(Duration::from_secs(10)));
        assert_eq!(db.failed_writes(), 1);
    }

    #[test]
    fn close_finishes_the_queued_writes_and_later_ones_are_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("browser.db");
        let db = Db::open(path.clone());
        db.write(visit("https://a.example/", 1));
        db.close();
        db.write(visit("https://b.example/", 2));
        let got = Arc::new(Mutex::new(None));
        let g = Arc::clone(&got);
        db.read(
            Read::Bookmarks,
            Box::new(move |a| *g.lock().unwrap() = Some(a)),
        );
        assert!(got.lock().unwrap().is_none());
        assert!(!db.flush(Duration::from_millis(100)));
        let s = Store::open(&path).unwrap();
        match s.answer(&Read::History {
            text: String::new(),
            limit: 10,
        }) {
            Answer::History(h) => assert_eq!(h.len(), 1),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_close_within_a_time_never_waits_longer_on_a_busy_store() {
        let db = Db::in_memory();
        db.pause(Duration::from_millis(1500));
        let t0 = Instant::now();
        assert!(!db.close_within(Duration::from_millis(100)));
        assert!(t0.elapsed() < Duration::from_millis(1000));
        // A store that is not busy ends in time.
        let db = Db::in_memory();
        db.write(visit("https://a.example/", 1));
        assert!(db.close_within(Duration::from_secs(10)));
        assert!(!db.flush(Duration::from_millis(50)));
    }

    #[test]
    fn a_suggestion_question_followed_by_a_newer_one_is_skipped() {
        let db = Db::in_memory();
        db.write(visit("https://alpha.example/", 1));
        db.pause(Duration::from_millis(300));
        let answered = Arc::new(Mutex::new(Vec::new()));
        for text in ["a", "al", "alp"] {
            let got = Arc::clone(&answered);
            db.read(
                Read::Suggest {
                    text: text.into(),
                    now: 2,
                    limit: 8,
                },
                Box::new(move |a| got.lock().unwrap().push((text, a))),
            );
            // A write between the questions is still applied, in its place.
            db.write(visit("https://alpine.example/", 2));
        }
        assert!(db.flush(Duration::from_secs(10)));
        let got = answered.lock().unwrap();
        assert_eq!(got.len(), 1, "{got:?}");
        assert_eq!(got[0].0, "alp");
        match &got[0].1 {
            Answer::Suggest(s) => assert_eq!(s.len(), 2),
            other => panic!("{other:?}"),
        }
    }
}
