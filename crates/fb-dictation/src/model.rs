//! The model: one file, fetched once when the person asks for it. It takes its name only after its size and its SHA-256
//! are right, so what has the name was checked. A model that Flare has on this PC is used without a download: it is only
//! read there.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{RecvTimeoutError, sync_channel};
use std::time::Duration;

use sha2::{Digest, Sha256};

pub struct Model {
    pub file: &'static str,
    pub url: &'static str,
    pub bytes: u64,
    pub sha256: &'static str,
}

/// NVIDIA's Parakeet TDT 0.6B v3 (CC BY 4.0), as ggml-org converted it. 25 languages of Europe; Norwegian is not one.
pub const PARAKEET: Model = Model {
    file: "parakeet-v3.bin",
    url: "https://huggingface.co/ggml-org/parakeet-GGUF/resolve/35156454d1a39de06863303dd209fd2bed6ee079/ggml-parakeet-tdt-0.6b-v3-q8_0.bin",
    bytes: 668_757_119,
    sha256: "4d64e9e96c2792186d072fde0034df0ad670cf680a2f53069052ead827fd600e",
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fail {
    Network,
    /// The bytes are not the model's.
    Wrong,
    Disk,
    Stopped,
}

/// No byte for this long: the line is dead.
const QUIET: Duration = Duration::from_secs(60);

impl Model {
    /// The model in `dir`, when it is there.
    pub fn in_dir(&self, dir: &Path) -> Option<PathBuf> {
        let p = dir.join(self.file);
        // sync-ok: one look at one file
        let size = std::fs::metadata(&p).ok().filter(|m| m.is_file())?.len();
        (size == self.bytes).then_some(p)
    }

    /// Takes the model from `other`, another program's folder, when it has it: a second name for the same file, or a copy
    /// on another disk.
    pub fn take_from(&self, other: &Path, dir: &Path) -> Option<PathBuf> {
        let theirs = self.in_dir(other)?;
        let part = self.part(dir).ok()?;
        // sync-ok: a worker's call
        if std::fs::hard_link(&theirs, &part).is_err() {
            std::fs::copy(&theirs, &part).ok()?; // sync-ok: the same
        }
        if crate::engine::sha256(&part).ok()? != self.sha256 {
            let _ = std::fs::remove_file(&part); // sync-ok: the same
            return None;
        }
        self.keep(&part, dir).ok()
    }

    /// An empty place for the part that has come. An old one may be a name of another program's file: it is taken away,
    /// never written over.
    fn part(&self, dir: &Path) -> Result<PathBuf, Fail> {
        std::fs::create_dir_all(dir).map_err(|_| Fail::Disk)?; // sync-ok: a worker's call
        let part = dir.join(format!("{}.part", self.file));
        match std::fs::remove_file(&part) {
            // sync-ok: the same
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(Fail::Disk),
            _ => Ok(part),
        }
    }

    fn keep(&self, part: &Path, dir: &Path) -> Result<PathBuf, Fail> {
        let p = dir.join(self.file);
        std::fs::rename(part, &p).map_err(|_| Fail::Disk)?; // sync-ok: a worker's call
        Ok(p)
    }

    /// Fetches it. `came` is told how many bytes there are, now and then.
    pub fn fetch(
        &self,
        dir: &Path,
        stop: &AtomicBool,
        came: &mut dyn FnMut(u64),
    ) -> Result<PathBuf, Fail> {
        let part = self.part(dir)?;
        let got = self.fetch_to(&part, stop, came);
        if got.is_err() {
            let _ = std::fs::remove_file(&part); // sync-ok: a worker's call
        }
        got?;
        self.keep(&part, dir)
    }

    fn fetch_to(
        &self,
        part: &Path,
        stop: &AtomicBool,
        came: &mut dyn FnMut(u64),
    ) -> Result<(), Fail> {
        let mut file = std::fs::File::create_new(part).map_err(|_| Fail::Disk)?; // sync-ok: a worker's call
        // A read cannot be ended from outside: it has a thread of its own, left alone when nobody waits for it.
        let (tx, rx) = sync_channel::<Option<Vec<u8>>>(16);
        let url = self.url;
        std::thread::Builder::new()
            .name("speech-model".into())
            .spawn(move || {
                let sent = body(url, &mut |b| tx.send(Some(b.to_vec())).is_ok());
                if sent {
                    let _ = tx.send(None);
                }
            })
            .map_err(|_| Fail::Network)?;
        let (mut hash, mut n, mut quiet, mut told) = (Sha256::new(), 0u64, Duration::ZERO, 0u64);
        const LOOK: Duration = Duration::from_millis(200);
        loop {
            if stop.load(Ordering::SeqCst) {
                return Err(Fail::Stopped);
            }
            // sync-ok: a worker's call, with a limit
            match rx.recv_timeout(LOOK) {
                Ok(Some(b)) => {
                    n += b.len() as u64;
                    quiet = Duration::ZERO;
                    if n > self.bytes {
                        return Err(Fail::Wrong);
                    }
                    hash.update(&b);
                    file.write_all(&b).map_err(|_| Fail::Disk)?;
                    if n - told > self.bytes / 200 {
                        told = n;
                        came(n);
                    }
                }
                Ok(None) => break,
                Err(RecvTimeoutError::Disconnected) => return Err(Fail::Network),
                Err(RecvTimeoutError::Timeout) => {
                    quiet += LOOK;
                    if quiet >= QUIET {
                        return Err(Fail::Network);
                    }
                }
            }
        }
        let got: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
        if n != self.bytes || got != self.sha256 {
            return Err(Fail::Wrong);
        }
        file.sync_all().map_err(|_| Fail::Disk)
    }
}

/// Reads all of `url` into `sink`. False when it broke off.
fn body(url: &str, sink: &mut dyn FnMut(&[u8]) -> bool) -> bool {
    let tls = ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::NativeTls)
        .root_certs(ureq::tls::RootCerts::PlatformVerifier)
        .build();
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .tls_config(tls)
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_recv_response(Some(Duration::from_secs(60)))
        .user_agent("FlareBrowser")
        .build()
        .into();
    let answer = match agent.get(url).call() {
        Ok(a) => a,
        Err(e) => {
            log::warn!("the speech model does not come: {e}");
            return false;
        }
    };
    let mut from = answer.into_body().into_reader();
    let mut buf = vec![0; 128 * 1024];
    loop {
        match from.read(&mut buf) {
            Ok(0) => return true,
            Ok(n) if sink(&buf[..n]) => {}
            _ => return false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    /// "hello", from a server here.
    fn hello(sha256: &'static str, say: &'static str) -> Model {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/m", l.local_addr().unwrap());
        std::thread::spawn(move || {
            let (mut c, _) = l.accept().unwrap();
            let _ = c.read(&mut [0; 1024]);
            let head = "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: 5\r\n\r\n";
            let _ = c.write_all(format!("{head}{say}").as_bytes());
        });
        Model {
            file: "m.bin",
            url: url.leak(),
            bytes: 5,
            sha256,
        }
    }
    const HELLO: &str = "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824";
    static GO: AtomicBool = AtomicBool::new(false);

    #[test]
    fn a_model_comes_whole_or_not_at_all() {
        let t = tempfile::tempdir().unwrap();
        for say in ["hullo", "hel", "hello, more"] {
            let r = hello(HELLO, say).fetch(t.path(), &GO, &mut |_| ());
            assert!(
                matches!(r, Err(Fail::Wrong | Fail::Network)) || say.len() > 5,
                "{say}: {r:?}"
            );
            if r.is_err() {
                assert_eq!(std::fs::read_dir(t.path()).unwrap().count(), 0, "{say}");
            }
            let _ = std::fs::remove_file(t.path().join("m.bin"));
        }
        let m = hello(HELLO, "hello");
        assert_eq!(m.in_dir(t.path()), None);
        assert_eq!(
            m.fetch(t.path(), &AtomicBool::new(true), &mut |_| ()),
            Err(Fail::Stopped)
        );
        let p = hello(HELLO, "hello")
            .fetch(t.path(), &GO, &mut |_| ())
            .unwrap();
        assert_eq!(m.in_dir(t.path()), Some(p));
    }

    /// By hand: the whole model, from its real place.
    #[test]
    #[ignore = "fetches 669 MB"]
    fn real_fetch() {
        let t = tempfile::tempdir().unwrap();
        let mut told = 0;
        let p = PARAKEET.fetch(t.path(), &GO, &mut |_| told += 1).unwrap();
        assert!(told > 50 && PARAKEET.in_dir(t.path()) == Some(p), "{told}");
    }

    #[test]
    fn a_model_of_another_program_is_only_read() {
        let (theirs, ours) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let m = hello(HELLO, "");
        let from = theirs.path().join("m.bin");
        std::fs::write(&from, "hullo").unwrap();
        assert_eq!(m.take_from(theirs.path(), ours.path()), None);
        assert_eq!(std::fs::read(&from).unwrap(), b"hullo");
        std::fs::write(&from, "hello").unwrap();
        // A part left by a crash, with their file's own bytes behind it.
        std::fs::hard_link(&from, ours.path().join("m.bin.part")).unwrap();
        assert!(
            hello(HELLO, "HELLO")
                .fetch(ours.path(), &GO, &mut |_| ())
                .is_err()
        );
        assert_eq!(std::fs::read(&from).unwrap(), b"hello");
        assert!(m.take_from(theirs.path(), ours.path()).is_some());
        assert_eq!(std::fs::read(&from).unwrap(), b"hello");
        assert_eq!(std::fs::read_dir(theirs.path()).unwrap().count(), 1);
    }
}
