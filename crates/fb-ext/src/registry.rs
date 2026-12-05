//! The installed extensions (spec section 6): `<profile>\extensions\extensions.json` beside the folders
//! `<profile>\extensions\<id>\<version>\` that the engine loads. The engine keeps its own list in its profile
//! (it remembers an added extension across runs); this file is the app's side of it: where each one came from,
//! its folder, whether the person turned it off, and whether its button sits in the address bar. The app
//! brings the engine in step with it at each start.
//!
//! The file is small and rewritten whole (a temporary file, then a rename). A file that is too large or cannot
//! be read is kept aside as `extensions.json.bad` and the list starts empty; entries whose id or version could
//! not make a safe folder name are dropped.

use std::io::Read;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::manifest::version_ok;
use crate::store::is_id;

/// The list's file, in the extensions folder.
pub const REGISTRY_FILE: &str = "extensions.json";
/// The largest list read.
pub const REGISTRY_MAX: u64 = 1024 * 1024;
/// The list's format.
pub const REGISTRY_VERSION: u32 = 1;

/// Where an extension came from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Source {
    /// An unpacked folder, copied in.
    Folder { path: String },
    /// A `.crx` or `.zip` file.
    File { path: String },
    /// The Chrome Web Store, by id.
    Store { id: String },
}

impl Source {
    /// The words the extensions page shows for it.
    pub fn label(&self) -> String {
        match self {
            Source::Folder { path } => format!("folder {path}"),
            Source::File { path } => format!("file {path}"),
            Source::Store { .. } => "Chrome Web Store".to_string(),
        }
    }
}

/// One installed extension.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// The folder's id (32 letters `a` to `p`): the store's id or the manifest key's, else one made at install.
    pub id: String,
    /// The engine's id, once the engine has added it (its pages are `chrome-extension://<engine_id>/`). It
    /// equals `id` when the manifest has a key; without one the engine takes it from the folder's path.
    #[serde(default)]
    pub engine_id: Option<String>,
    pub name: String,
    pub version: String,
    pub enabled: bool,
    /// The button sits in the address bar.
    pub pinned: bool,
    pub source: Source,
    /// Its CRX signatures were checked (a folder or a zip has none).
    #[serde(default)]
    pub signed: bool,
    /// When it was installed (ms since the Unix epoch).
    #[serde(default)]
    pub installed_ms: i64,
    #[serde(default)]
    pub permissions: Vec<String>,
    #[serde(default)]
    pub host_permissions: Vec<String>,
    /// The popup page, the button's title and icon, and the options page, from the manifest.
    #[serde(default)]
    pub popup: Option<String>,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub options_page: Option<String>,
}

impl Entry {
    /// The folder the engine loads: `<root>\<id>\<version>`.
    pub fn folder(&self, root: &Path) -> PathBuf {
        root.join(&self.id).join(&self.version)
    }

    /// The id and version make a safe folder name.
    pub fn is_sound(&self) -> bool {
        is_id(&self.id) && version_ok(&self.version)
    }
}

/// The list, in install order.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Registry {
    #[serde(default)]
    pub version: u32,
    #[serde(default)]
    pub entries: Vec<Entry>,
}

impl Registry {
    pub fn get(&self, id: &str) -> Option<&Entry> {
        self.entries.iter().find(|e| e.id == id)
    }

    pub fn get_mut(&mut self, id: &str) -> Option<&mut Entry> {
        self.entries.iter_mut().find(|e| e.id == id)
    }

    /// The entry the engine knows by `engine_id`.
    pub fn by_engine(&self, engine_id: &str) -> Option<&Entry> {
        self.entries
            .iter()
            .find(|e| e.engine_id.as_deref() == Some(engine_id))
    }

    /// Adds `entry`, or replaces the one with its id (a new version keeps the old place, its switch and its pin).
    /// The replaced entry is returned.
    pub fn put(&mut self, mut entry: Entry) -> Option<Entry> {
        match self.entries.iter().position(|e| e.id == entry.id) {
            Some(i) => {
                let old = self.entries[i].clone();
                entry.enabled = old.enabled;
                entry.pinned = old.pinned;
                self.entries[i] = entry;
                Some(old)
            }
            None => {
                self.entries.push(entry);
                None
            }
        }
    }

    pub fn remove(&mut self, id: &str) -> Option<Entry> {
        let i = self.entries.iter().position(|e| e.id == id)?;
        Some(self.entries.remove(i))
    }

    /// Reads the list in the extensions folder `root`. A missing file is an empty list; one that is too large or
    /// cannot be read is moved aside (`extensions.json.bad`) and the list is empty, with the reason.
    pub fn load(root: &Path) -> (Registry, Option<String>) {
        let path = root.join(REGISTRY_FILE);
        let text = match read_capped(&path, REGISTRY_MAX) {
            Ok(Some(t)) => t,
            Ok(None) => return (Registry::default(), None),
            Err(why) => return (Registry::default(), Some(set_aside(&path, why))),
        };
        match serde_json::from_str::<Registry>(&text) {
            Ok(mut r) => {
                let before = r.entries.len();
                r.entries.retain(Entry::is_sound);
                let mut seen = std::collections::BTreeSet::new();
                r.entries.retain(|e| seen.insert(e.id.clone()));
                r.version = REGISTRY_VERSION;
                let dropped = before - r.entries.len();
                let note = (dropped > 0).then(|| {
                    format!(
                        "{dropped} entries were dropped (an unsafe id or version, or a repeated id)"
                    )
                });
                (r, note)
            }
            Err(e) => (
                Registry::default(),
                Some(set_aside(&path, format!("not valid: {e}"))),
            ),
        }
    }

    /// Writes the list whole into `root` (made if missing).
    pub fn save(&self, root: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(root)?;
        let mut out = self.clone();
        out.version = REGISTRY_VERSION;
        let text = serde_json::to_string_pretty(&out).map_err(std::io::Error::other)?;
        let tmp = root.join(format!("{REGISTRY_FILE}.tmp"));
        std::fs::write(&tmp, text)?;
        std::fs::rename(&tmp, root.join(REGISTRY_FILE))
    }
}

/// The text of `path`, read only when it is at most `max` bytes; None when there is no file.
fn read_capped(path: &Path, max: u64) -> Result<Option<String>, String> {
    let meta = match std::fs::metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    if meta.len() > max {
        return Err(format!("over {max} bytes"));
    }
    let mut text = String::new();
    std::fs::File::open(path)
        .and_then(|f| f.take(max + 1).read_to_string(&mut text))
        .map_err(|e| e.to_string())?;
    if text.len() as u64 > max {
        return Err(format!("over {max} bytes"));
    }
    Ok(Some(text))
}

fn set_aside(path: &Path, why: String) -> String {
    let bad = path.with_extension("json.bad");
    let _ = std::fs::rename(path, &bad);
    format!("extensions.json {why}: kept as extensions.json.bad")
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) fn entry(id: &str, version: &str) -> Entry {
        Entry {
            id: id.into(),
            engine_id: None,
            name: "n".into(),
            version: version.into(),
            enabled: true,
            pinned: true,
            source: Source::Store { id: id.into() },
            signed: true,
            installed_ms: 1,
            permissions: vec!["storage".into()],
            host_permissions: Vec::new(),
            popup: Some("popup.html".into()),
            title: "t".into(),
            icon: None,
            options_page: None,
        }
    }

    const A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

    #[test]
    fn the_list_round_trips_and_a_missing_file_is_empty() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("extensions");
        assert_eq!(Registry::load(&root), (Registry::default(), None));
        let mut r = Registry::default();
        r.put(entry(A, "1.0"));
        r.put(entry(B, "2"));
        r.save(&root).unwrap();
        let (back, note) = Registry::load(&root);
        assert_eq!(note, None);
        assert_eq!(back.entries, r.entries);
        assert_eq!(back.version, REGISTRY_VERSION);
        assert_eq!(back.get(A).unwrap().folder(&root), root.join(A).join("1.0"));
    }

    #[test]
    fn a_new_version_keeps_the_switch_and_the_pin() {
        let mut r = Registry::default();
        let mut a = entry(A, "1.0");
        a.enabled = false;
        a.pinned = false;
        assert!(r.put(a).is_none());
        let old = r.put(entry(A, "1.1")).unwrap();
        assert_eq!(old.version, "1.0");
        let e = r.get(A).unwrap();
        assert_eq!(
            (e.version.as_str(), e.enabled, e.pinned),
            ("1.1", false, false)
        );
        assert_eq!(r.entries.len(), 1);
        assert!(r.remove(A).is_some() && r.entries.is_empty());
    }

    #[test]
    fn a_broken_or_huge_file_is_set_aside_and_unsound_entries_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::write(root.join(REGISTRY_FILE), "{ not json").unwrap();
        let (r, note) = Registry::load(root);
        assert!(r.entries.is_empty() && note.unwrap().contains("bad"));
        assert!(root.join("extensions.json.bad").exists());
        assert!(!root.join(REGISTRY_FILE).exists());

        std::fs::write(
            root.join(REGISTRY_FILE),
            vec![b' '; REGISTRY_MAX as usize + 1],
        )
        .unwrap();
        let (r, note) = Registry::load(root);
        assert!(r.entries.is_empty() && note.unwrap().contains("over"));

        let mut good = Registry::default();
        good.entries.push(entry(A, "1"));
        good.entries.push(entry("../../evil", "1"));
        good.entries.push(entry(B, "..\\..\\x"));
        good.entries.push(entry(A, "2"));
        good.save(root).unwrap();
        let (r, note) = Registry::load(root);
        assert_eq!(r.entries.len(), 1);
        assert_eq!(r.entries[0].version, "1");
        assert!(note.unwrap().starts_with("3 "));
    }

    #[test]
    fn the_engine_id_finds_its_entry() {
        let mut r = Registry::default();
        let mut a = entry(A, "1");
        a.engine_id = Some(B.into());
        r.put(a);
        assert_eq!(r.by_engine(B).unwrap().id, A);
        assert!(r.by_engine(A).is_none());
    }
}
