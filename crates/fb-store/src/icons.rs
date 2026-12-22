//! The site icons kept on disk (`site-icons.bin` in the profile), so the new tab page's tiles, the bookmarks and
//! the history rows have their pictures after a restart or a new version.
//!
//! A file of its own, not a table of `browser.db`: an older build refuses a database of a newer version and records
//! nothing, so a migration would cost a person who goes back a version their history. An older build does not know
//! this file and leaves it alone.
//!
//! The format is [`MAGIC`], then per icon: the host's length (u16 LE), the host, the PNG's length (u32 LE), the
//! PNG. The least recently seen first. Everything read is checked and bounded: a broken tail is dropped.
//!
//! [`IconStore`] is a thread of its own that does every read and write, in order, so a clear is never undone by a
//! write asked for before it.

use std::collections::BTreeSet;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::Duration;

/// The file's name in the profile.
pub const FILE: &str = "site-icons.bin";
const MAGIC: &[u8] = b"FBICONS1";
/// The most sites kept.
pub const MAX_SITES: usize = 512;
/// The largest icon kept.
pub const MAX_ICON: usize = 24 * 1024;
/// The longest host kept.
const MAX_HOST: usize = 253;
/// The largest file written and read.
pub const MAX_FILE: usize = 4 * 1024 * 1024;
const PNG_MAGIC: &[u8] = &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
/// The wait after a change before the file is written, so a burst of icons is one write.
const QUIET: Duration = Duration::from_millis(1500);

/// One site's icon.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Icon {
    pub host: String,
    pub png: Vec<u8>,
}

/// May this be kept: a plain host, and a PNG of at most [`MAX_ICON`].
pub fn valid(host: &str, png: &[u8]) -> bool {
    !host.is_empty()
        && host.len() <= MAX_HOST
        && !host.chars().any(|c| c.is_control() || c.is_whitespace())
        && png.len() <= MAX_ICON
        && png.starts_with(PNG_MAGIC)
}

/// The icons of a file's bytes, the least recently seen first. Stops at the first entry that does not hold up.
pub fn decode(bytes: &[u8]) -> Vec<Icon> {
    fn take<'a>(b: &mut &'a [u8], n: usize) -> Option<&'a [u8]> {
        let (head, rest) = b.split_at_checked(n)?;
        *b = rest;
        Some(head)
    }
    let mut out = Vec::new();
    let Some(mut b) = bytes.strip_prefix(MAGIC) else {
        return out;
    };
    while out.len() < MAX_SITES {
        let entry = (|| {
            let n = u16::from_le_bytes(take(&mut b, 2)?.try_into().ok()?);
            let host = std::str::from_utf8(take(&mut b, usize::from(n))?).ok()?;
            let n = u32::from_le_bytes(take(&mut b, 4)?.try_into().ok()?);
            let png = take(&mut b, usize::try_from(n).ok()?)?;
            valid(host, png).then(|| Icon {
                host: host.to_string(),
                png: png.to_vec(),
            })
        })();
        let Some(entry) = entry else { break };
        out.push(entry);
    }
    out
}

/// The file's bytes for `icons` (every one already checked by [`Icons::put`] or [`decode`]).
pub fn encode(icons: &[Icon]) -> Vec<u8> {
    let mut out = MAGIC.to_vec();
    for i in icons {
        out.extend_from_slice(&(i.host.len() as u16).to_le_bytes());
        out.extend_from_slice(i.host.as_bytes());
        out.extend_from_slice(&(i.png.len() as u32).to_le_bytes());
        out.extend_from_slice(&i.png);
    }
    out
}

fn entry_size(i: &Icon) -> usize {
    6 + i.host.len() + i.png.len()
}

/// The icons in memory, bounded in count and in the file's size.
#[derive(Default)]
pub struct Icons {
    list: Vec<Icon>,
}

impl Icons {
    pub fn from_list(list: Vec<Icon>) -> Self {
        let mut s = Self { list };
        s.trim();
        s
    }

    pub fn list(&self) -> &[Icon] {
        &self.list
    }

    /// Keeps `png` for `host`. True when something changed.
    pub fn put(&mut self, host: &str, png: &[u8]) -> bool {
        if !valid(host, png) {
            return false;
        }
        if let Some(at) = self.list.iter().position(|i| i.host == host) {
            if self.list[at].png == png {
                return false;
            }
            self.list.remove(at);
        }
        self.list.push(Icon {
            host: host.to_string(),
            png: png.to_vec(),
        });
        self.trim();
        true
    }

    /// Drops every icon whose host is not in `keep`. True when something went.
    pub fn retain(&mut self, keep: &BTreeSet<String>) -> bool {
        let before = self.list.len();
        self.list.retain(|i| keep.contains(&i.host));
        before != self.list.len()
    }

    /// Drops one site's icon. True when it was there.
    pub fn remove(&mut self, host: &str) -> bool {
        let before = self.list.len();
        self.list.retain(|i| i.host != host);
        before != self.list.len()
    }

    fn trim(&mut self) {
        let mut size: usize = MAGIC.len() + self.list.iter().map(entry_size).sum::<usize>();
        let mut drop = 0;
        while drop < self.list.len() && (self.list.len() - drop > MAX_SITES || size > MAX_FILE) {
            size -= entry_size(&self.list[drop]);
            drop += 1;
        }
        self.list.drain(..drop);
    }
}

/// The icons the file at `path` holds (none when it is missing, too large or not ours).
pub fn read(path: &Path) -> Vec<Icon> {
    let Ok(file) = std::fs::File::open(path) else {
        return Vec::new();
    };
    match fb_guard::read_capped(file, MAX_FILE as u64) {
        Ok(bytes) => decode(&bytes),
        Err(_) => {
            log::warn!("the site icons' file could not be read: left out");
            Vec::new()
        }
    }
}

/// Writes the file beside itself, then puts it in place, so a crash leaves the old one or the new one.
fn write(path: &Path, icons: &[Icon]) -> std::io::Result<()> {
    let tmp = path.with_extension("tmp");
    let mut f = std::fs::File::create(&tmp)?;
    f.write_all(&encode(icons))?;
    f.sync_all()?;
    drop(f);
    std::fs::rename(&tmp, path)
}

enum Op {
    Put(String, Vec<u8>),
    Retain(BTreeSet<String>),
    Remove(String),
    Close(Sender<()>),
}

/// The icons' thread.
pub struct IconStore {
    tx: Option<Sender<Op>>,
}

impl IconStore {
    /// Starts the thread; it reads the file first and hands what it holds to `loaded`.
    pub fn open(path: PathBuf, loaded: impl FnOnce(Vec<Icon>) + Send + 'static) -> Self {
        let (tx, rx) = channel();
        let spawned = std::thread::Builder::new()
            .name("fb-icons".into())
            .spawn(move || run(&path, &rx, loaded))
            .inspect_err(|e| log::warn!("the site icons' thread: {e}"));
        Self {
            tx: spawned.ok().map(|_| tx),
        }
    }

    fn send(&self, op: Op) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(op);
        }
    }

    pub fn put(&self, host: &str, png: &[u8]) {
        if valid(host, png) {
            self.send(Op::Put(host.to_string(), png.to_vec()));
        }
    }

    /// Forgets every site not in `keep` (after a delete from the history).
    pub fn retain(&self, keep: BTreeSet<String>) {
        self.send(Op::Retain(keep));
    }

    pub fn remove(&self, host: &str) {
        self.send(Op::Remove(host.to_string()));
    }

    /// Writes what waits and ends the thread, waiting at most `within`. True when it finished.
    pub fn close_within(&mut self, within: Duration) -> bool {
        let Some(tx) = self.tx.take() else {
            return true;
        };
        let (done, wait) = channel();
        // sync-ok: the quit, bounded by `within`
        tx.send(Op::Close(done)).is_ok() && wait.recv_timeout(within).is_ok()
    }
}

fn run(path: &Path, rx: &Receiver<Op>, loaded: impl FnOnce(Vec<Icon>)) {
    let mut icons = Icons::from_list(read(path));
    loaded(icons.list().to_vec());
    let mut dirty = false;
    loop {
        // A clear is written at once; new icons wait for a quiet moment.
        let op = if dirty {
            rx.recv_timeout(QUIET)
        } else {
            rx.recv().map_err(|_| RecvTimeoutError::Disconnected)
        };
        let gone = matches!(op, Err(RecvTimeoutError::Disconnected));
        let mut now = false;
        let mut done = None;
        match op {
            Ok(Op::Put(host, png)) => dirty |= icons.put(&host, &png),
            Ok(Op::Retain(keep)) => {
                now = icons.retain(&keep);
                dirty |= now;
            }
            Ok(Op::Remove(host)) => {
                now = icons.remove(&host);
                dirty |= now;
            }
            Ok(Op::Close(tx)) => done = Some(tx),
            Err(_) => now = true,
        }
        let ending = done.is_some() || gone;
        if dirty && (now || ending) {
            // A write that fails is tried again at the next change.
            if let Err(e) = write(path, icons.list()) {
                log::warn!("the site icons could not be saved: {e}");
            }
            dirty = false;
        }
        if let Some(tx) = done {
            let _ = tx.send(());
        }
        if ending {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(n: u8) -> Vec<u8> {
        let mut v = PNG_MAGIC.to_vec();
        v.push(n);
        v
    }

    fn keep(hosts: &[&str]) -> BTreeSet<String> {
        hosts.iter().map(|h| h.to_string()).collect()
    }

    fn open(path: &Path) -> (IconStore, Vec<Icon>) {
        let (tx, rx) = channel();
        let store = IconStore::open(path.to_path_buf(), move |l| {
            let _ = tx.send(l);
        });
        let loaded = rx.recv_timeout(Duration::from_secs(5)).expect("loaded");
        (store, loaded)
    }

    #[test]
    fn icons_survive_a_close_and_a_new_start() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE);
        let (mut s, loaded) = open(&path);
        assert!(loaded.is_empty());
        s.put("a.example", &png(1));
        s.put("b.example", &png(2));
        assert!(s.close_within(Duration::from_secs(5)));
        let (mut s, loaded) = open(&path);
        assert_eq!(
            loaded.iter().map(|i| i.host.as_str()).collect::<Vec<_>>(),
            ["a.example", "b.example"]
        );
        assert_eq!(loaded[0].png, png(1));
        // A clear keeps only what it is told to, also on disk.
        s.retain(keep(&["b.example"]));
        assert!(s.close_within(Duration::from_secs(5)));
        assert_eq!(read(&path).len(), 1);
    }

    #[test]
    fn a_broken_or_strange_file_gives_what_holds_up() {
        assert!(decode(b"").is_empty());
        assert!(decode(b"SQLite format 3\0").is_empty());
        let good = Icon {
            host: "a.example".into(),
            png: png(1),
        };
        let mut bytes = encode(&[good.clone(), good.clone()]);
        bytes.truncate(bytes.len() - 3);
        assert_eq!(decode(&bytes), [good]);
        // Not a PNG, and a length past the end.
        let mut bad = encode(&[Icon {
            host: "x".into(),
            png: vec![1, 2, 3],
        }]);
        assert!(decode(&bad).is_empty());
        bad.truncate(MAGIC.len());
        bad.extend_from_slice(&u16::MAX.to_le_bytes());
        assert!(decode(&bad).is_empty());
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE);
        std::fs::write(&path, vec![0u8; MAX_FILE + 1]).unwrap();
        assert!(read(&path).is_empty());
    }

    #[test]
    fn count_and_size_are_bounded_and_the_oldest_go_first() {
        let mut s = Icons::default();
        for n in 0..MAX_SITES + 3 {
            assert!(s.put(&format!("h{n}.example"), &png(1)));
        }
        assert_eq!(s.list().len(), MAX_SITES);
        assert_eq!(s.list()[0].host, "h3.example");
        let mut big = png(0);
        big.resize(MAX_ICON, 7);
        for n in 0..MAX_SITES {
            s.put(&format!("b{n}.example"), &big);
        }
        assert!(encode(s.list()).len() <= MAX_FILE);
        big.push(0);
        assert!(!s.put("c.example", &big), "over the largest icon");
        assert!(!s.put("", &png(1)) && !s.put("a b", &png(1)));
    }

    #[test]
    fn the_same_icon_again_changes_nothing() {
        let mut s = Icons::default();
        assert!(s.put("a", &png(1)));
        assert!(!s.put("a", &png(1)));
        assert!(s.put("a", &png(2)));
        assert!(s.remove("a"));
        assert!(!s.remove("a"));
    }
}
