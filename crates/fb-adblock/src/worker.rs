//! The ad blocker's own thread (spec section 9): everything that touches the disk or the network. The window
//! never waits on it.
//!
//! At the start it hands over the cached engine when that was made from the lists as cached now (a fast start),
//! else it makes one from the cached lists. Then each list older than the refresh age (a day) is asked for again
//! with its ETag; when any copy changed, the engine is made anew, cached and handed over. A list that could not be
//! fetched is asked for again after [`RETRY`]. No network at all costs nothing but a log line: the window works
//! without an engine (nothing is blocked).
//!
//! The person's switches are written by a second small thread, never behind a fetch: a fetch may take up to its
//! time limit, and a switch must reach the disk even when the app quits during one. At the quit the window hands
//! over the last switches and waits a little for them ([`Worker::close_within`]).
//!
//! The threads end when the window lets its [`Worker`] go. A fetch under way is then left to its time limit; every
//! file is written whole, so a quit in the middle leaves the cache as it was.

use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use adblock::Engine;
use adblock::resources::Resource;

use crate::cache::{Cache, ENGINE_VERSION, EngineMeta, ListMeta, Meta, engine_key};
use crate::engine::{Status, compile};
use crate::lists::{Body, Fetched, LIST_MAX, ListSource, RESOURCES_MAX, agent, fetch};
use crate::switches::Switches;

/// A list that could not be fetched is asked for again after this long.
pub const RETRY: Duration = Duration::from_secs(30 * 60);
/// The default refresh age: once a day (spec section 9).
pub const REFRESH: Duration = Duration::from_secs(24 * 60 * 60);
/// The longest the thread sleeps between two looks at the clock.
const NAP_MAX: Duration = Duration::from_secs(60 * 60);

/// What the thread is set up with.
#[derive(Clone)]
pub struct Config {
    pub cache: std::path::PathBuf,
    pub lists: Vec<ListSource>,
    /// The scriptlet resources (None: none are fetched).
    pub resources: Option<ListSource>,
    /// How old a copy may get before it is asked for again.
    pub refresh: Duration,
    /// Only HTTPS, redirects included (the default sources; the e2e's local fixtures are plain HTTP).
    pub https_only: bool,
}

/// What the thread hands the window.
pub enum Update {
    /// A new engine, its scriptlet resources and the status.
    Engine {
        engine: Box<Engine>,
        resources: Vec<Resource>,
        status: Status,
    },
    /// Only the status moved (the lists were looked at and nothing changed, or a fetch failed).
    Status(Status),
}

enum Msg {
    RefreshNow,
}

/// The window's handle on the threads: dropping it ends them.
pub struct Worker {
    tx: Sender<Msg>,
    /// The switches to write (None once the quit began).
    saves: Option<Sender<Switches>>,
    /// Said once the writer wrote the last switches and ended.
    saved: Receiver<()>,
}

impl Worker {
    /// Writes the switches (on the writer thread, never behind a fetch).
    pub fn save_switches(&self, s: &Switches) {
        if let Some(tx) = &self.saves {
            let _ = tx.send(s.clone());
        }
    }

    /// Asks every list again now, whatever its age (the About section's button).
    pub fn refresh_now(&self) {
        let _ = self.tx.send(Msg::RefreshNow);
    }

    /// The quit: the switches handed over so far are written, waited for at most `within`; the fetch thread is
    /// let go. True when the writer finished in time.
    pub fn close_within(mut self, within: Duration) -> bool {
        drop(self.saves.take());
        self.saved.recv_timeout(within).is_ok()
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

/// The switches as saved, read on the caller's thread (once, at the start: a small capped file).
pub fn read_switches(cache: &std::path::Path) -> Switches {
    Cache::new(cache.to_path_buf()).read_switches()
}

/// Starts the thread. `deliver` is called on it with each update.
pub fn start(config: Config, deliver: impl Fn(Update) + Send + 'static) -> std::io::Result<Worker> {
    let (saves, to_save) = mpsc::channel::<Switches>();
    let (said, saved) = mpsc::channel();
    let writer = Cache::new(config.cache.clone());
    std::thread::Builder::new()
        .name("fb-adblock-save".into())
        .spawn(move || {
            while let Ok(mut s) = to_save.recv() {
                // Only the newest of the switches waiting is written.
                while let Ok(newer) = to_save.try_recv() {
                    s = newer;
                }
                if let Err(e) = writer.write_switches(&s) {
                    log::warn!("the ad-block switches could not be saved: {e}");
                }
            }
            let _ = said.send(());
        })?;
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("fb-adblock".into())
        .spawn(move || {
            let mut job = Job::new(config);
            job.start(&deliver);
            loop {
                job.refresh(&deliver);
                match rx.recv_timeout(job.nap()) {
                    Ok(Msg::RefreshNow) => job.force = true,
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            }
        })?;
    Ok(Worker {
        tx,
        saves: Some(saves),
        saved,
    })
}

/// The thread's state.
struct Job {
    config: Config,
    cache: Cache,
    meta: Meta,
    agent: ureq::Agent,
    /// When each list last failed to come (ms), in this run only.
    failed: std::collections::BTreeMap<String, i64>,
    /// The last fetch's trouble, for the status.
    trouble: Option<String>,
    /// An engine was handed over in this run.
    delivered: bool,
    /// Every list is asked for at the next refresh, whatever its age.
    force: bool,
}

impl Job {
    fn new(config: Config) -> Self {
        let cache = Cache::new(config.cache.clone());
        let meta = cache.read_meta();
        let agent = agent(config.https_only);
        Self {
            config,
            cache,
            meta,
            agent,
            failed: Default::default(),
            trouble: None,
            delivered: false,
            force: false,
        }
    }

    fn ids(&self) -> Vec<String> {
        self.config.lists.iter().map(|l| l.id.clone()).collect()
    }

    fn status(&self) -> Status {
        Status {
            ready: self.delivered,
            lists: self
                .config
                .lists
                .iter()
                .filter(|l| self.meta.lists.contains_key(&l.id))
                .map(|l| l.id.clone())
                .collect(),
            checked_ms: self
                .config
                .lists
                .iter()
                .filter_map(|l| self.meta.lists.get(&l.id).map(|m| m.checked_ms))
                .max()
                .unwrap_or(0),
            trouble: self.trouble.clone(),
        }
    }

    /// The fast start: the cached engine when it was made from the lists as cached now, else one made from the
    /// cached lists (when there are any).
    fn start(&mut self, deliver: &dyn Fn(Update)) {
        // A list whose address changed (a new build, a given list) is not the cached one.
        let urls: Vec<(String, String)> = self
            .config
            .lists
            .iter()
            .chain(self.config.resources.iter())
            .map(|l| (l.id.clone(), l.url.clone()))
            .collect();
        for (id, url) in urls {
            if self.meta.lists.get(&id).is_some_and(|m| m.url != url) {
                self.meta.lists.remove(&id);
                // The old resources must not be handed over with the engine.
                if self.config.resources.as_ref().is_some_and(|r| r.id == id) {
                    self.cache.remove_resources();
                }
            }
        }
        let key = engine_key(&self.meta, &self.ids());
        let cached = self
            .meta
            .engine
            .as_ref()
            .is_some_and(|e| e.version == ENGINE_VERSION && e.key == key);
        if cached && let Some(engine) = self.cache.read_engine() {
            self.hand_over(engine, deliver);
            return;
        }
        if self
            .config
            .lists
            .iter()
            .any(|l| self.meta.lists.contains_key(&l.id))
        {
            self.rebuild(deliver);
        }
    }

    /// Hands the engine over with the cached resources.
    fn hand_over(&mut self, engine: Engine, deliver: &dyn Fn(Update)) {
        self.delivered = true;
        let resources = self.cache.read_resources();
        deliver(Update::Engine {
            engine: Box::new(engine),
            resources,
            status: self.status(),
        });
    }

    /// Makes the engine from the cached lists, caches it and hands it over. A list whose copy is gone from the disk
    /// is forgotten, so it is fetched again at once and the engine's key and status do not name it.
    fn rebuild(&mut self, deliver: &dyn Fn(Update)) {
        let mut texts = Vec::new();
        for l in &self.config.lists {
            if !self.meta.lists.contains_key(&l.id) {
                continue;
            }
            match self.cache.read_list(&l.id) {
                Some(t) => texts.push(t),
                None => {
                    log::warn!("the ad-block list {} is gone from the cache", l.id);
                    self.meta.lists.remove(&l.id);
                }
            }
        }
        let t0 = std::time::Instant::now();
        let engine = compile(texts.iter().map(String::as_str));
        log::info!(
            "the ad-block engine was made from {} lists in {} ms",
            texts.len(),
            t0.elapsed().as_millis()
        );
        match self.cache.write_engine(&engine) {
            Ok(()) => {
                self.meta.engine = Some(EngineMeta {
                    version: ENGINE_VERSION.into(),
                    key: engine_key(&self.meta, &self.ids()),
                });
                self.save_meta();
            }
            Err(e) => log::warn!("the ad-block engine could not be cached: {e}"),
        }
        self.hand_over(engine, deliver);
    }

    fn save_meta(&self) {
        if let Err(e) = self.cache.write_meta(&self.meta) {
            log::warn!("the ad-block cache facts could not be saved: {e}");
        }
    }

    /// Is the list due to be asked for now?
    fn due(&self, l: &ListSource, now: i64) -> bool {
        if self.force {
            return true;
        }
        if let Some(f) = self.failed.get(&l.id)
            && now - f < ms(RETRY)
        {
            return false;
        }
        match self.meta.lists.get(&l.id) {
            None => true,
            Some(m) => now - m.checked_ms >= ms(self.config.refresh) || now < m.checked_ms,
        }
    }

    /// How long to sleep before the next list is due (at most [`NAP_MAX`], at least a second).
    fn nap(&self) -> Duration {
        let now = now_ms();
        let next = self
            .config
            .lists
            .iter()
            .chain(self.config.resources.iter())
            .map(|l| {
                let checked = self.meta.lists.get(&l.id).map_or(0, |m| m.checked_ms);
                let mut at = checked + ms(self.config.refresh);
                if let Some(f) = self.failed.get(&l.id) {
                    at = at.max(f + ms(RETRY));
                }
                at
            })
            .min()
            .unwrap_or(now + ms(NAP_MAX));
        let wait = u64::try_from(next - now).unwrap_or(0);
        Duration::from_millis(wait).clamp(Duration::from_secs(1), NAP_MAX)
    }

    /// Asks for every list that is due; makes the engine anew when a list changed, and hands the engine over
    /// again with them when only the resources did. A failure is told at once (the next list may take its whole
    /// time limit).
    fn refresh(&mut self, deliver: &dyn Fn(Update)) {
        let now = now_ms();
        let mut lists_changed = false;
        let mut resources_changed = false;
        let mut asked = false;
        let mut trouble = None;
        let lists: Vec<ListSource> = self.config.lists.clone();
        for l in &lists {
            if !self.due(l, now) {
                continue;
            }
            asked = true;
            match self.fetch_one(l, Body::List, LIST_MAX, now) {
                Ok(c) => lists_changed |= c,
                Err(why) => {
                    trouble = Some(format!("{}: {why}", l.title));
                    self.tell_trouble(trouble.clone(), deliver);
                }
            }
        }
        if let Some(r) = self.config.resources.clone()
            && self.due(&r, now)
        {
            asked = true;
            match self.fetch_one(&r, Body::Resources, RESOURCES_MAX, now) {
                Ok(c) => resources_changed |= c,
                Err(why) => {
                    trouble = Some(format!("{}: {why}", r.title));
                    self.tell_trouble(trouble.clone(), deliver);
                }
            }
        }
        self.force = false;
        if !asked {
            return;
        }
        self.trouble = trouble;
        self.save_meta();
        let have_lists = self
            .config
            .lists
            .iter()
            .any(|l| self.meta.lists.contains_key(&l.id));
        if have_lists && (lists_changed || !self.delivered) {
            self.rebuild(deliver);
            return;
        }
        if have_lists && resources_changed {
            // The lists are as the cached engine was made from: it is handed over again with the new resources.
            let key = engine_key(&self.meta, &self.ids());
            let current = self
                .meta
                .engine
                .as_ref()
                .is_some_and(|e| e.version == ENGINE_VERSION && e.key == key);
            match current.then(|| self.cache.read_engine()).flatten() {
                Some(engine) => self.hand_over(engine, deliver),
                None => self.rebuild(deliver),
            }
            return;
        }
        deliver(Update::Status(self.status()));
    }

    /// A fetch failed: the window hears of it now, with the engine it has.
    fn tell_trouble(&mut self, trouble: Option<String>, deliver: &dyn Fn(Update)) {
        self.trouble = trouble;
        deliver(Update::Status(self.status()));
    }

    /// Asks for one list; true when its copy changed. A failure keeps the old copy.
    fn fetch_one(
        &mut self,
        l: &ListSource,
        body: Body,
        max: u64,
        now: i64,
    ) -> Result<bool, String> {
        let etag = self.meta.lists.get(&l.id).and_then(|m| m.etag.clone());
        // A copy missing from the disk is fetched whole.
        let have = match body {
            Body::List => self.cache.read_list(&l.id).is_some(),
            Body::Resources => !self.cache.read_resources().is_empty(),
        };
        let etag = etag.filter(|_| have);
        let got = match fetch(&self.agent, &l.url, etag.as_deref(), max, body) {
            Fetched::New { text, .. }
                if l.sha256.as_deref().is_some_and(|h| sha256_hex(&text) != h) =>
            {
                Fetched::Failed("the body is not the pinned copy".into())
            }
            got => got,
        };
        match got {
            Fetched::New { text, etag } => {
                let saved = match body {
                    Body::List => self.cache.write_list(&l.id, &text),
                    Body::Resources => self.cache.write_resources(&text),
                };
                if let Err(e) = saved {
                    self.failed.insert(l.id.clone(), now);
                    return Err(format!("not saved: {e}"));
                }
                self.failed.remove(&l.id);
                self.meta.lists.insert(
                    l.id.clone(),
                    ListMeta {
                        url: l.url.clone(),
                        etag,
                        checked_ms: now,
                        changed_ms: now,
                    },
                );
                log::info!("the ad-block list {} came new", l.id);
                Ok(true)
            }
            Fetched::NotModified => {
                self.failed.remove(&l.id);
                if let Some(m) = self.meta.lists.get_mut(&l.id) {
                    m.checked_ms = now;
                }
                Ok(false)
            }
            Fetched::Failed(why) => {
                log::warn!("the ad-block list {} could not be fetched: {why}", l.id);
                self.failed.insert(l.id.clone(), now);
                Err(why)
            }
        }
    }
}

/// The SHA-256 of `text` in lower-case hex.
fn sha256_hex(text: &str) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(text.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn ms(d: Duration) -> i64 {
    i64::try_from(d.as_millis()).unwrap_or(i64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::Blocker;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    /// A list server that counts its 200s and answers 304 to a known ETag.
    fn serve(list: &'static str) -> (String, Arc<Mutex<u32>>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        let full = Arc::new(Mutex::new(0u32));
        let count = Arc::clone(&full);
        std::thread::spawn(move || {
            for s in l.incoming().flatten() {
                let mut r = BufReader::new(s.try_clone().unwrap());
                let (mut head, mut line) = (String::new(), String::new());
                while r.read_line(&mut line).unwrap_or(0) > 2 {
                    head.push_str(&line);
                    line.clear();
                }
                let mut s = s;
                let out = if head.to_ascii_lowercase().contains("if-none-match: \"7\"") {
                    "HTTP/1.1 304 Not Modified\r\nETag: \"7\"\r\nConnection: close\r\n\r\n"
                        .to_string()
                } else {
                    *count.lock().unwrap() += 1;
                    format!(
                        "HTTP/1.1 200 OK\r\nETag: \"7\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{list}",
                        list.len()
                    )
                };
                let _ = s.write_all(out.as_bytes());
            }
        });
        (base, full)
    }

    fn collect() -> (impl Fn(Update) + Send + 'static, mpsc::Receiver<Update>) {
        let (tx, rx) = mpsc::channel();
        let tx = Mutex::new(tx);
        (move |u| drop(tx.lock().unwrap().send(u)), rx)
    }

    fn engine_of(u: Update) -> Blocker {
        match u {
            Update::Engine {
                engine,
                resources,
                status,
            } => {
                let mut b = Blocker::default();
                b.set_engine(*engine, resources, status);
                b
            }
            Update::Status(s) => panic!("a status, not an engine: {s:?}"),
        }
    }

    const WAIT: Duration = Duration::from_secs(20);

    #[test]
    fn the_first_start_fetches_and_the_next_one_starts_from_the_cache() {
        let (base, full) = serve("||ads.example^\n");
        let dir = tempfile::tempdir().unwrap();
        let config = Config {
            cache: dir.path().join("adblock"),
            lists: crate::lists::given_lists(&[format!("{base}/list.txt")]),
            resources: None,
            refresh: REFRESH,
            https_only: false,
        };
        let (deliver, rx) = collect();
        let w = start(config.clone(), deliver).unwrap();
        let b = engine_of(rx.recv_timeout(WAIT).unwrap());
        assert!(b.status().ready);
        assert!(b.should_block(
            "https://ads.example/a.js",
            "https://x.org/",
            "script",
            "get"
        ));
        drop(w);
        assert_eq!(*full.lock().unwrap(), 1);
        // The second start: the cached engine at once, and nothing is fetched (the copy is a day fresh).
        let (deliver, rx) = collect();
        let _w = start(config, deliver).unwrap();
        let b = engine_of(rx.recv_timeout(WAIT).unwrap());
        assert!(b.should_block(
            "https://ads.example/a.js",
            "https://x.org/",
            "script",
            "get"
        ));
        assert!(rx.recv_timeout(Duration::from_millis(500)).is_err());
        assert_eq!(*full.lock().unwrap(), 1);
    }

    #[test]
    fn an_old_copy_is_asked_again_with_its_etag_and_a_304_keeps_it() {
        let (base, full) = serve("||ads.example^\n");
        let dir = tempfile::tempdir().unwrap();
        let config = Config {
            cache: dir.path().join("adblock"),
            lists: crate::lists::given_lists(&[format!("{base}/list.txt")]),
            resources: None,
            // Every copy is old at once.
            refresh: Duration::ZERO,
            https_only: false,
        };
        let (deliver, rx) = collect();
        let w = start(config.clone(), deliver).unwrap();
        let _ = engine_of(rx.recv_timeout(WAIT).unwrap());
        drop(w);
        let (deliver, rx) = collect();
        let _w = start(config, deliver).unwrap();
        // The cached engine, then the refresh: a 304, so only the status.
        let _ = engine_of(rx.recv_timeout(WAIT).unwrap());
        match rx.recv_timeout(WAIT).unwrap() {
            Update::Status(s) => assert!(s.ready && s.trouble.is_none()),
            Update::Engine { .. } => panic!("a 304 makes no new engine"),
        }
        assert_eq!(*full.lock().unwrap(), 1);
    }

    #[test]
    fn no_network_gives_a_status_with_trouble_and_no_engine() {
        let port = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let dir = tempfile::tempdir().unwrap();
        let config = Config {
            cache: dir.path().join("adblock"),
            lists: crate::lists::given_lists(&[format!("http://127.0.0.1:{port}/list.txt")]),
            resources: None,
            refresh: REFRESH,
            https_only: false,
        };
        let (deliver, rx) = collect();
        let _w = start(config, deliver).unwrap();
        match rx.recv_timeout(WAIT).unwrap() {
            Update::Status(s) => assert!(!s.ready && s.trouble.is_some()),
            Update::Engine { .. } => panic!("no list, no engine"),
        }
    }

    #[test]
    fn the_switches_are_written_by_the_thread() {
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path().join("adblock");
        let config = Config {
            cache: cache.clone(),
            lists: Vec::new(),
            resources: None,
            refresh: REFRESH,
            https_only: false,
        };
        let w = start(config, |_| {}).unwrap();
        let mut s = Switches::default();
        s.set_site("a.example", false);
        w.save_switches(&s);
        let t0 = std::time::Instant::now();
        while read_switches(&cache) != s && t0.elapsed() < WAIT {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(read_switches(&cache), s);
    }

    /// A server that takes each request and never answers (a fetch that hangs).
    fn hang() -> String {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        std::thread::spawn(move || {
            let mut held = Vec::new();
            for s in l.incoming().flatten() {
                held.push(s);
            }
        });
        base
    }

    #[test]
    fn switches_saved_while_a_fetch_hangs_are_written_by_the_quit() {
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path().join("adblock");
        let config = Config {
            cache: cache.clone(),
            lists: crate::lists::given_lists(&[format!("{}/list.txt", hang())]),
            resources: None,
            refresh: REFRESH,
            https_only: false,
        };
        let w = start(config, |_| {}).unwrap();
        // The fetch is under way (and hangs) before the switch is made.
        std::thread::sleep(Duration::from_millis(300));
        let mut s = Switches::default();
        s.set_site("a.example", false);
        w.save_switches(&s);
        let t0 = std::time::Instant::now();
        assert!(w.close_within(Duration::from_secs(5)));
        assert!(t0.elapsed() < Duration::from_secs(5));
        assert_eq!(read_switches(&cache), s);
    }

    #[test]
    fn a_list_gone_from_the_cache_is_fetched_again_and_not_counted_in_the_engine() {
        let (base, full) = serve("||ads.example^\n");
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path().join("adblock");
        let config = Config {
            cache: cache.clone(),
            lists: crate::lists::given_lists(&[format!("{base}/list.txt")]),
            resources: None,
            refresh: REFRESH,
            https_only: false,
        };
        let (deliver, rx) = collect();
        let w = start(config.clone(), deliver).unwrap();
        let _ = engine_of(rx.recv_timeout(WAIT).unwrap());
        drop(w);
        std::fs::remove_file(cache.join("lists").join("list-0.txt")).unwrap();
        std::fs::remove_file(cache.join(format!("engine-{ENGINE_VERSION}.dat"))).unwrap();
        let (deliver, rx) = collect();
        let _w = start(config, deliver).unwrap();
        // The engine made at the start has no list (and says so); the list is fetched at once and the next has it.
        let first = engine_of(rx.recv_timeout(WAIT).unwrap());
        assert!(first.status().lists.is_empty(), "{:?}", first.status());
        let next = engine_of(rx.recv_timeout(WAIT).unwrap());
        assert_eq!(next.status().lists, vec!["list-0".to_string()]);
        assert!(next.should_block(
            "https://ads.example/a.js",
            "https://x.org/",
            "script",
            "get"
        ));
        assert_eq!(*full.lock().unwrap(), 2);
    }

    #[test]
    fn a_resources_copy_that_is_not_the_pinned_one_is_refused() {
        let (base, full) = serve("[]");
        let dir = tempfile::tempdir().unwrap();
        let mut r = crate::lists::default_resources();
        r.url = format!("{base}/resources.json");
        let config = Config {
            cache: dir.path().join("adblock"),
            lists: Vec::new(),
            resources: Some(r),
            refresh: REFRESH,
            https_only: false,
        };
        let (deliver, rx) = collect();
        let _w = start(config, deliver).unwrap();
        match rx.recv_timeout(WAIT).unwrap() {
            Update::Status(s) => assert!(
                s.trouble.as_deref().is_some_and(|t| t.contains("pinned")),
                "{s:?}"
            ),
            Update::Engine { .. } => panic!("no list, no engine"),
        }
        assert_eq!(*full.lock().unwrap(), 1);
        assert_eq!(
            sha256_hex("abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    /// The engine crosses from the thread to the window.
    #[test]
    fn the_engine_is_send() {
        fn send<T: Send>() {}
        send::<Engine>();
        send::<Update>();
    }
}
