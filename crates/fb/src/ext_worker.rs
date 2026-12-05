//! The extensions' thread (PR 9): the file and network work of [`crate::extensions`], so the window never waits on
//! a download, an unpack, a copy or a write. Jobs come in order on a channel; answers go back through `done`, which
//! queues them to the UI thread.

use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use fb_ext::install::{self, MAX_PACKAGE, Staged};
use fb_ext::registry::Source;
use fb_ext::store;

use crate::extensions::{ExtDone, ExtJob};

/// Where store installs come from: the endpoint, and whether plain HTTP is refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoreSource {
    pub endpoint: String,
    pub https_only: bool,
}

pub struct ExtWorker {
    tx: Option<mpsc::Sender<ExtJob>>,
    handle: Option<JoinHandle<()>>,
}

impl ExtWorker {
    /// Starts the thread for the extensions folder `root`.
    pub fn start(
        root: PathBuf,
        store: StoreSource,
        done: impl Fn(ExtDone) + Send + 'static,
    ) -> std::io::Result<Self> {
        let (tx, rx) = mpsc::channel::<ExtJob>();
        let handle = std::thread::Builder::new()
            .name("fb-extensions".into())
            .spawn(move || {
                for job in rx {
                    if let Some(answer) = run(&root, &store, job) {
                        done(answer);
                    }
                }
            })?;
        Ok(Self {
            tx: Some(tx),
            handle: Some(handle),
        })
    }

    pub fn send(&self, job: ExtJob) {
        if let Some(tx) = &self.tx
            && tx.send(job).is_err()
        {
            log::warn!("extensions: the thread has ended");
        }
    }

    /// The window is ending: no more jobs; the ones queued (a list's last write) get up to `within` to finish. A
    /// download under way is left behind (the process ends).
    pub fn close_within(&mut self, within: Duration) {
        self.tx = None;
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

/// Does one job; the answer, for the jobs that have one.
fn run(root: &Path, store: &StoreSource, job: ExtJob) -> Option<ExtDone> {
    match job {
        ExtJob::Stage(text) => Some(ExtDone::Staged(stage(root, store, &text))),
        ExtJob::Commit(s) => Some(ExtDone::Committed(
            install::commit(root, &s).map(|folder| (*s, folder)),
        )),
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

/// Stages what the person typed: a store link or id (fetched, its signatures checked against that id), or the
/// full path of a folder, `.crx` or `.zip` file.
pub fn stage(root: &Path, src: &StoreSource, text: &str) -> Result<Staged, String> {
    if let Some(id) = store::store_id(text) {
        let url = store::crx_url(&src.endpoint, &id);
        let bytes = store::download(&url, store::MAX_DOWNLOAD, src.https_only)?;
        return install::stage_package(root, &bytes, Source::Store { id: id.clone() }, Some(&id));
    }
    let path = Path::new(text);
    if !path.is_absolute() {
        return Err(
            "not a Chrome Web Store link or id, nor the full path of a folder, .crx or .zip file"
                .into(),
        );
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

    fn source() -> StoreSource {
        StoreSource {
            endpoint: "https://127.0.0.1:9/crx".into(),
            https_only: true,
        }
    }

    #[test]
    fn text_that_is_neither_a_store_link_nor_a_full_path_is_refused() {
        let root = tempfile::tempdir().unwrap();
        for bad in ["dark reader", "ext", r"relative\folder"] {
            let e = stage(root.path(), &source(), bad).unwrap_err();
            assert!(e.contains("not a Chrome Web Store"), "{bad}: {e}");
        }
        let missing = root.path().join("nope");
        let e = stage(root.path(), &source(), missing.to_str().unwrap()).unwrap_err();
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
    fn a_store_id_is_fetched_from_the_endpoint_and_refused_over_plain_http() {
        let root = tempfile::tempdir().unwrap();
        let src = StoreSource {
            endpoint: "http://127.0.0.1:9/crx".into(),
            https_only: true,
        };
        assert!(stage(root.path(), &src, &"a".repeat(32)).is_err());
    }
}
