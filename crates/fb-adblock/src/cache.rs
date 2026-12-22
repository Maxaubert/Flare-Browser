//! The ad blocker's folder, `<profile>\adblock\` (spec section 6): the lists as fetched, their ETags and times,
//! the compiled engine (for a fast start), the scriptlet resources and the switches. Every file is written whole
//! (a temporary file, then a rename) and its size is looked at before it is read, so a damaged or huge file is
//! never loaded into memory. Only the worker reads and writes here.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

use adblock::Engine;
use adblock::resources::Resource;
use serde::{Deserialize, Serialize};

use crate::lists::{LIST_MAX, RESOURCES_MAX};
use crate::switches::{SWITCHES_MAX, Switches};

/// The largest compiled engine read (all default lists make about 10 MB in 2026).
pub const ENGINE_MAX: u64 = 128 * 1024 * 1024;
/// The largest `meta.json` read.
pub const META_MAX: u64 = 1024 * 1024;
/// The adblock-rust version the engine file was made by: another version makes it anew.
pub const ENGINE_VERSION: &str = "adblock-0.13.7";

/// What the cache knows of one list.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListMeta {
    pub url: String,
    #[serde(default)]
    pub etag: Option<String>,
    /// When the server was last asked (ms since the epoch).
    #[serde(default)]
    pub checked_ms: i64,
    /// When the copy last changed.
    #[serde(default)]
    pub changed_ms: i64,
}

/// What the compiled engine was made from.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EngineMeta {
    pub version: String,
    /// [`engine_key`] of the lists it was made from.
    pub key: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Meta {
    #[serde(default)]
    pub lists: BTreeMap<String, ListMeta>,
    #[serde(default)]
    pub engine: Option<EngineMeta>,
}

/// The key of an engine made from these lists: each one's id, address and ETag, in id order. A list with another
/// copy (a new ETag), or a list added or dropped, makes another key.
pub fn engine_key(meta: &Meta, ids: &[String]) -> String {
    let mut ids: Vec<&String> = ids.iter().collect();
    ids.sort();
    ids.iter()
        .map(|id| {
            let m = meta.lists.get(*id).cloned().unwrap_or_default();
            format!(
                "{id} {} {} {}",
                m.url,
                m.etag.unwrap_or_default(),
                m.changed_ms
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub struct Cache {
    dir: PathBuf,
}

/// The file's bytes when it is there and at most `max` long (None: missing, too big or unreadable).
fn read_capped(path: &Path, max: u64) -> Option<Vec<u8>> {
    let len = std::fs::metadata(path).ok()?.len();
    if len > max {
        log::warn!(
            "{} is {len} bytes, over the {max} allowed: not read",
            path.display()
        );
        return None;
    }
    // Capped again while reading: a file that grows after the size check is refused too.
    let file = std::fs::File::open(path).ok()?;
    match fb_guard::read_capped(file, max) {
        Ok(bytes) => Some(bytes),
        Err(fb_guard::Capped::TooLarge) => {
            log::warn!(
                "{} grew past the {max} allowed while it was read: not read",
                path.display()
            );
            None
        }
        Err(fb_guard::Capped::Io(_)) => None,
    }
}

/// Writes `data` to `path` whole: a sibling temporary file, then a rename over it.
fn write_whole(path: &Path, data: &[u8]) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    std::fs::write(&tmp, data)?;
    std::fs::rename(&tmp, path)
}

impl Cache {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn list_path(&self, id: &str) -> PathBuf {
        self.dir.join("lists").join(format!("{id}.txt"))
    }

    fn engine_path(&self) -> PathBuf {
        self.dir.join(format!("engine-{ENGINE_VERSION}.dat"))
    }

    fn meta_path(&self) -> PathBuf {
        self.dir.join("meta.json")
    }

    fn resources_path(&self) -> PathBuf {
        self.dir.join("resources.json")
    }

    fn switches_path(&self) -> PathBuf {
        self.dir.join("switches.json")
    }

    /// The cache's facts; a missing or bad file gives none (everything is fetched again).
    pub fn read_meta(&self) -> Meta {
        read_capped(&self.meta_path(), META_MAX)
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    pub fn write_meta(&self, meta: &Meta) -> io::Result<()> {
        let text = serde_json::to_string_pretty(meta).map_err(io::Error::other)?;
        write_whole(&self.meta_path(), text.as_bytes())
    }

    /// The list's copy, when it is there and valid text.
    pub fn read_list(&self, id: &str) -> Option<String> {
        read_capped(&self.list_path(id), LIST_MAX).and_then(|b| String::from_utf8(b).ok())
    }

    pub fn write_list(&self, id: &str, text: &str) -> io::Result<()> {
        write_whole(&self.list_path(id), text.as_bytes())
    }

    /// The compiled engine, when the file is there and reads (a damaged one is removed).
    pub fn read_engine(&self) -> Option<Engine> {
        let path = self.engine_path();
        let bytes = read_capped(&path, ENGINE_MAX)?;
        let mut engine = Engine::default();
        match engine.deserialize(&bytes) {
            Ok(()) => Some(engine),
            Err(_) => {
                log::warn!("the cached ad-block engine did not read: it is made anew");
                let _ = std::fs::remove_file(&path);
                None
            }
        }
    }

    pub fn write_engine(&self, engine: &Engine) -> io::Result<()> {
        write_whole(&self.engine_path(), &engine.serialize())
    }

    /// The scriptlet resources (none when missing or bad).
    pub fn read_resources(&self) -> Vec<Resource> {
        read_capped(&self.resources_path(), RESOURCES_MAX)
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    pub fn write_resources(&self, text: &str) -> io::Result<()> {
        write_whole(&self.resources_path(), text.as_bytes())
    }

    /// Drops the resources' copy (its address changed: the old one must not be used).
    pub fn remove_resources(&self) {
        let _ = std::fs::remove_file(self.resources_path());
    }

    /// The person's switches (the defaults, blocking on, when missing or bad).
    pub fn read_switches(&self) -> Switches {
        read_capped(&self.switches_path(), SWITCHES_MAX)
            .and_then(|b| String::from_utf8(b).ok())
            .map(|t| Switches::from_json(&t))
            .unwrap_or_default()
    }

    pub fn write_switches(&self, s: &Switches) -> io::Result<()> {
        write_whole(&self.switches_path(), s.to_json().as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::{Blocker, Status, compile};

    #[test]
    fn the_engine_round_trips_through_the_cache_and_still_blocks() {
        let dir = tempfile::tempdir().unwrap();
        let c = Cache::new(dir.path().join("adblock"));
        assert!(c.read_engine().is_none());
        c.write_engine(&compile(["||ads.example^\nexample.com##.ad"]))
            .unwrap();
        let mut b = Blocker::default();
        b.set_engine(c.read_engine().unwrap(), Vec::new(), Status::default());
        assert!(b.should_block(
            "https://ads.example/x.js",
            "https://a.org/",
            "script",
            "get"
        ));
        assert!(
            b.page_script("https://example.com/")
                .unwrap()
                .contains(".ad{")
        );
    }

    #[test]
    fn a_damaged_engine_file_is_dropped_and_a_huge_one_never_read() {
        let dir = tempfile::tempdir().unwrap();
        let c = Cache::new(dir.path().to_path_buf());
        std::fs::write(c.engine_path(), b"not an engine").unwrap();
        assert!(c.read_engine().is_none());
        assert!(!c.engine_path().exists());
        // A file past the cap is not read (here: a meta file of a sparse 2 MB).
        let f = std::fs::File::create(c.meta_path()).unwrap();
        f.set_len(META_MAX + 1).unwrap();
        assert_eq!(c.read_meta(), Meta::default());
    }

    #[test]
    fn meta_lists_resources_and_switches_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let c = Cache::new(dir.path().to_path_buf());
        let mut m = Meta::default();
        m.lists.insert(
            "easylist".into(),
            ListMeta {
                url: "https://e/x".into(),
                etag: Some("\"1\"".into()),
                checked_ms: 5,
                changed_ms: 4,
            },
        );
        c.write_meta(&m).unwrap();
        assert_eq!(c.read_meta(), m);
        c.write_list("easylist", "||a^").unwrap();
        assert_eq!(c.read_list("easylist").as_deref(), Some("||a^"));
        assert!(c.read_list("nope").is_none());
        assert!(c.read_resources().is_empty());
        let mut s = Switches::default();
        s.set_site("a.example", false);
        c.write_switches(&s).unwrap();
        assert_eq!(c.read_switches(), s);
    }

    #[test]
    fn the_engine_key_follows_each_lists_copy() {
        let mut m = Meta::default();
        let ids = vec!["b".to_string(), "a".to_string()];
        let k1 = engine_key(&m, &ids);
        m.lists.insert(
            "a".into(),
            ListMeta {
                etag: Some("x".into()),
                ..ListMeta::default()
            },
        );
        let k2 = engine_key(&m, &ids);
        assert_ne!(k1, k2);
        assert_eq!(k2, engine_key(&m, &["a".to_string(), "b".to_string()]));
    }

    /// A bump of the crate must make the saved engine anew: the key names the version `Cargo.lock` has.
    #[test]
    fn the_engine_version_is_the_locked_one() {
        let lock = include_str!("../../../Cargo.lock").replace("\r\n", "\n");
        let locked = lock
            .split("[[package]]")
            .find(|p| p.contains("\nname = \"adblock\"\n"))
            .and_then(|p| p.split("\nversion = \"").nth(1))
            .and_then(|v| v.split('"').next())
            .expect("adblock is in Cargo.lock");
        assert_eq!(ENGINE_VERSION, format!("adblock-{locked}"));
    }
}
