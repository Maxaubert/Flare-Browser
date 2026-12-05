//! The extensions' threads (PR 9): the file and network work of [`crate::extensions`], so the window never waits on
//! a download, an unpack, a copy or a write. Staging (a copy, an unpack, a download) runs on a thread of its own,
//! so a long one never holds up the list's writes; every other job runs in order on the second thread. Answers go
//! back through `done`, which queues them to the UI thread.

use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use fb_ext::install::{self, MAX_PACKAGE, Staged};
use fb_ext::registry::Source;
use fb_ext::store;

use crate::extensions::{ExtDone, ExtJob};

/// Where store installs come from: the endpoint, and whether plain HTTP is refused. A normal run has the Chrome Web
/// Store's (HTTPS only; Max's yes, 2026-12-05); an e2e run only its own local endpoint, or none (no source: install
/// by store id is off).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoreSource {
    pub endpoint: String,
    pub https_only: bool,
}

/// What a store id or link gets while install by store id is off.
pub const STORE_OFF: &str = "install by Chrome Web Store id is not turned on; download the .crx or .zip file and give its path";

pub struct ExtWorker {
    tx: Option<mpsc::Sender<ExtJob>>,
    stage_tx: Option<mpsc::Sender<String>>,
    handle: Option<JoinHandle<()>>,
}

impl ExtWorker {
    /// Starts the threads for the extensions folder `root`.
    pub fn start(
        root: PathBuf,
        store: Option<StoreSource>,
        done: impl Fn(ExtDone) + Send + Sync + 'static,
    ) -> std::io::Result<Self> {
        let done = Arc::new(done);
        let (stage_tx, stage_rx) = mpsc::channel::<String>();
        {
            let (root, done) = (root.clone(), Arc::clone(&done));
            // Left behind at the end (the process ends): a download may run for minutes.
            std::thread::Builder::new()
                .name("fb-ext-stage".into())
                .spawn(move || {
                    for text in stage_rx {
                        done(ExtDone::Staged(stage(&root, store.as_ref(), &text)));
                    }
                })?;
        }
        let (tx, rx) = mpsc::channel::<ExtJob>();
        let handle = std::thread::Builder::new()
            .name("fb-extensions".into())
            .spawn(move || {
                for job in rx {
                    if let Some(answer) = run(&root, job) {
                        done(answer);
                    }
                }
            })?;
        Ok(Self {
            tx: Some(tx),
            stage_tx: Some(stage_tx),
            handle: Some(handle),
        })
    }

    pub fn send(&self, job: ExtJob) {
        if let ExtJob::Stage(text) = job {
            if let Some(tx) = &self.stage_tx
                && tx.send(text).is_err()
            {
                log::warn!("extensions: the staging thread has ended");
            }
            return;
        }
        if let Some(tx) = &self.tx
            && tx.send(job).is_err()
        {
            log::warn!("extensions: the thread has ended");
        }
    }

    /// The window is ending: no more jobs; the ones queued (a list's last write) get up to `within` to finish. A
    /// staging under way (a download) is left behind (the process ends); it never holds up the list's writes.
    pub fn close_within(&mut self, within: Duration) {
        self.tx = None;
        self.stage_tx = None;
        let t0 = Instant::now();
        while let Some(h) = &self.handle {
            if h.is_finished() {
                let _ = self.handle.take().map(JoinHandle::join);
                return;
            }
            if t0.elapsed() >= within {
                log::warn!("extensions: the thread did not end in time");
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

/// Does one job of the ordered thread; the answer, for the jobs that have one.
fn run(root: &Path, job: ExtJob) -> Option<ExtDone> {
    match job {
        ExtJob::Stage(_) => None,
        ExtJob::Commit(s) => Some(ExtDone::Committed(match install::commit(root, &s) {
            Ok(folder) => Ok((*s, folder)),
            Err(e) => {
                // Not left in `.staging` until the next start.
                install::discard(root, &s.folder);
                Err(e)
            }
        })),
        ExtJob::Discard(folder) => {
            install::discard(root, &folder);
            None
        }
        ExtJob::Save(reg) => {
            if let Err(e) = reg.save(root) {
                log::warn!("extensions: the list could not be written: {e}");
            }
            None
        }
        ExtJob::RemoveFiles(id) => {
            if let Err(e) = install::remove_id(root, &id) {
                // A file the engine still holds: the next start's sweep removes it.
                log::warn!("extensions: files left for the next start: {e}");
            }
            None
        }
        ExtJob::RemoveVersion(id, version) => {
            if let Err(e) = install::remove_version(root, &id, &version) {
                log::warn!("extensions: an old version left for the next start: {e}");
            }
            None
        }
        ExtJob::Sweep(keep) => {
            install::sweep(root, &keep);
            None
        }
    }
}

/// Stages what the person typed: the full path of a folder, `.crx` or `.zip` file, or (only with a store source) a
/// store link or id (fetched, its signatures checked against that id).
pub fn stage(root: &Path, src: Option<&StoreSource>, text: &str) -> Result<Staged, String> {
    if let Some(id) = store::store_id(text) {
        let Some(src) = src else {
            return Err(STORE_OFF.into());
        };
        let url = store::crx_url(&src.endpoint, &id);
        let bytes = store::download(&url, store::MAX_DOWNLOAD, src.https_only)?;
        return install::stage_package(root, &bytes, Source::Store { id: id.clone() }, Some(&id));
    }
    let path = Path::new(text);
    if !path.is_absolute() {
        return Err("not the full path of a folder, .crx or .zip file".into());
    }
    if path.is_dir() {
        return install::stage_folder(root, path);
    }
    if path.is_file() {
        let bytes = install::read_package(path, MAX_PACKAGE)?;
        return install::stage_package(
            root,
            &bytes,
            Source::File {
                path: text.to_string(),
            },
            None,
        );
    }
    Err(format!("there is no folder or file at {text}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source() -> Option<StoreSource> {
        Some(StoreSource {
            endpoint: "https://127.0.0.1:9/crx".into(),
            https_only: true,
        })
    }

    #[test]
    fn text_that_is_neither_a_store_link_nor_a_full_path_is_refused() {
        let root = tempfile::tempdir().unwrap();
        for bad in ["dark reader", "ext", r"relative\folder"] {
            let e = stage(root.path(), source().as_ref(), bad).unwrap_err();
            assert!(e.contains("not the full path"), "{bad}: {e}");
        }
        let missing = root.path().join("nope");
        let e = stage(root.path(), source().as_ref(), missing.to_str().unwrap()).unwrap_err();
        assert!(e.contains("no folder or file"), "{e}");
    }

    #[test]
    fn a_folder_path_is_staged_and_the_thread_answers_in_order() {
        let root = tempfile::tempdir().unwrap();
        let src = tempfile::tempdir().unwrap();
        std::fs::write(
            src.path().join("manifest.json"),
            r#"{"manifest_version":3,"name":"t","version":"1"}"#,
        )
        .unwrap();
        let (tx, rx) = mpsc::channel();
        let mut w = ExtWorker::start(root.path().to_path_buf(), source(), move |d| {
            let _ = tx.send(d);
        })
        .unwrap();
        w.send(ExtJob::Stage(src.path().to_string_lossy().into_owned()));
        let ExtDone::Staged(Ok(s)) = rx.recv_timeout(Duration::from_secs(10)).unwrap() else {
            panic!("not staged");
        };
        w.send(ExtJob::Commit(Box::new(s.clone())));
        let ExtDone::Committed(Ok((_, folder))) = rx.recv_timeout(Duration::from_secs(10)).unwrap()
        else {
            panic!("not committed");
        };
        assert_eq!(folder, root.path().join(&s.id).join("1"));
        w.close_within(Duration::from_secs(5));
        assert!(w.handle.is_none());
    }

    #[test]
    fn a_store_id_is_refused_without_a_store_source_before_any_connection() {
        // A real local server: with the store off, nothing connects to it, whatever the id.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let root = tempfile::tempdir().unwrap();
        let id = "a".repeat(32);
        for text in [
            id.clone(),
            format!("https://chromewebstore.google.com/detail/x/{id}"),
        ] {
            assert_eq!(stage(root.path(), None, &text).unwrap_err(), STORE_OFF);
        }
        assert!(listener.accept().is_err(), "a connection was made");
    }

    #[test]
    fn a_store_id_with_a_plain_http_endpoint_is_refused_when_https_is_required() {
        let root = tempfile::tempdir().unwrap();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let src = StoreSource {
            endpoint: format!("http://{}/crx", listener.local_addr().unwrap()),
            https_only: true,
        };
        let e = stage(root.path(), Some(&src), &"a".repeat(32)).unwrap_err();
        assert_eq!(e, "only an HTTPS address is fetched");
        assert!(listener.accept().is_err(), "a connection was made");
    }

    #[test]
    fn a_long_staging_never_holds_up_the_lists_write() {
        let root = tempfile::tempdir().unwrap();
        // A store endpoint that accepts and never answers: the staging thread waits on it.
        let hang = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let src = StoreSource {
            endpoint: format!("http://{}/crx", hang.local_addr().unwrap()),
            https_only: false,
        };
        let (tx, _rx) = mpsc::channel();
        let mut w = ExtWorker::start(root.path().to_path_buf(), Some(src), move |d| {
            let _ = tx.send(d);
        })
        .unwrap();
        w.send(ExtJob::Stage("a".repeat(32)));
        std::thread::sleep(Duration::from_millis(200));
        w.send(ExtJob::Save(fb_ext::Registry::default()));
        w.close_within(Duration::from_secs(5));
        assert!(w.handle.is_none(), "the list's thread did not end");
        assert!(root.path().join(fb_ext::registry::REGISTRY_FILE).is_file());
        drop(hang);
    }
}
