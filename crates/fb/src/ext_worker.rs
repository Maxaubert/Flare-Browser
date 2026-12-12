//! The extensions' threads (PR 9): the file and network work of [`crate::extensions`], so the window never waits on
//! a download, an unpack, a copy or a write. Staging (a copy, an unpack, a download) runs on a thread of its own,
//! so a long one never holds up the list's writes; every other job runs in order on the second thread. Answers go
//! back through `done`, which queues them to the UI thread.

use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, mpsc};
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
    /// The engine's version once the backend reported it ([`ExtWorker::engine_version`]): the store is told it.
    engine: Arc<OnceLock<String>>,
}

impl ExtWorker {
    /// Starts the threads for the extensions folder `root`.
    pub fn start(
        root: PathBuf,
        store: Option<StoreSource>,
        done: impl Fn(ExtDone) + Send + Sync + 'static,
    ) -> std::io::Result<Self> {
        let done = Arc::new(done);
        let engine = Arc::new(OnceLock::<String>::new());
        let (stage_tx, stage_rx) = mpsc::channel::<String>();
        {
            let (root, done, engine) = (root.clone(), Arc::clone(&done), Arc::clone(&engine));
            // Left behind at the end (the process ends): a download may run for minutes.
            std::thread::Builder::new()
                .name("fb-ext-stage".into())
                .spawn(move || {
                    // An extension's `__MSG_` name is filled in for the person's languages (PR 14), so the
                    // prompt and the list name it as the engine will.
                    let langs = fb_win::languages::ui_languages();
                    for text in stage_rx {
                        let version = store::prod_version(engine.get().map(String::as_str));
                        let staged = stage(&root, store.as_ref(), &version, &text).map(|mut s| {
                            fb_ext::locales::localize(&mut s.manifest, &s.folder, &langs);
                            s
                        });
                        done(ExtDone::Staged(staged));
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
            engine,
        })
    }

    /// The engine's version, as the backend reported it (the WebView2 runtime's): store fetches from now on ask
    /// for the newest package that this Chrome version runs. Only the first report counts.
    pub fn engine_version(&self, version: &str) {
        if self.engine.get().is_none() {
            let _ = self.engine.set(version.to_string());
        }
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
/// store link or id (fetched for the Chrome version `prodversion`, its signatures checked against that id).
pub fn stage(
    root: &Path,
    src: Option<&StoreSource>,
    prodversion: &str,
    text: &str,
) -> Result<Staged, String> {
    if let Some(id) = store::store_id(text) {
        let Some(src) = src else {
            return Err(STORE_OFF.into());
        };
        let url = store::crx_url(&src.endpoint, &id, prodversion);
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
            let e = stage(root.path(), source().as_ref(), store::PROD_VERSION, bad).unwrap_err();
            assert!(e.contains("not the full path"), "{bad}: {e}");
        }
        let missing = root.path().join("nope");
        let e = stage(
            root.path(),
            source().as_ref(),
            store::PROD_VERSION,
            missing.to_str().unwrap(),
        )
        .unwrap_err();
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
            assert_eq!(
                stage(root.path(), None, store::PROD_VERSION, &text).unwrap_err(),
                STORE_OFF
            );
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
        let e = stage(
            root.path(),
            Some(&src),
            store::PROD_VERSION,
            &"a".repeat(32),
        )
        .unwrap_err();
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

    #[test]
    fn the_store_is_told_the_engines_version_and_a_204_says_none_runs_here() {
        use std::io::{Read, Write};
        let root = tempfile::tempdir().unwrap();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let src = StoreSource {
            endpoint: format!("http://{}/crx", listener.local_addr().unwrap()),
            https_only: false,
        };
        let seen = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let mut buf = [0u8; 4096];
            let n = s.read(&mut buf).unwrap_or(0);
            let _ = s.write_all(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n");
            String::from_utf8_lossy(&buf[..n]).into_owned()
        });
        let (tx, rx) = mpsc::channel();
        let mut w = ExtWorker::start(root.path().to_path_buf(), Some(src), move |d| {
            let _ = tx.send(d);
        })
        .unwrap();
        w.engine_version("143.0.3650.75");
        w.engine_version("1.0.0.0");
        w.send(ExtJob::Stage("a".repeat(32)));
        let ExtDone::Staged(Err(e)) = rx.recv_timeout(Duration::from_secs(10)).unwrap() else {
            panic!("staged from a 204");
        };
        assert!(
            e.contains("no version of this extension that runs here"),
            "{e}"
        );
        let request = seen.join().unwrap();
        assert!(request.contains("prodversion=143.0.0.0&"), "{request}");
        w.close_within(Duration::from_secs(5));
    }
}
