//! Installing into the extensions folder (`<profile>\extensions\`, spec sections 6 and 12). An install has two
//! steps, so the person can say yes to the permissions in between:
//!
//! 1. [`stage_folder`] or [`stage_package`] puts the extension's files in a new folder under
//!    `<root>\.staging\` and reads its manifest. A CRX's signatures are checked first ([`crate::verify`]); a store
//!    install must prove the id that was asked for. Nothing outside the staging folder is written: the unpack
//!    refuses names that leave it ([`crate::crx`]), and the folder copy refuses links, junctions and the same
//!    unsafe names, within the same limits.
//! 2. [`commit`] moves the staged folder to `<root>\<id>\<version>\`, replacing the same version if it was there.
//!    [`discard`] drops a staged folder the person said no to.
//!
//! [`remove_id`] and [`sweep`] clear what the list no longer holds. Every path they touch is built from a checked
//! id (32 letters `a` to `p`) and a checked version (dotted numbers), so none can leave the root.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use sha2::{Digest, Sha256};

use crate::crx::{CrxError, Limits, id_from_key, safe_entry_path, unpack};
use crate::manifest::{Manifest, version_ok};
use crate::registry::Source;
use crate::store::is_id;

/// The folder under the root where installs are staged.
pub const STAGING: &str = ".staging";
/// The largest `.crx` or `.zip` file read from disk.
pub const MAX_PACKAGE: u64 = 200 * 1024 * 1024;

/// An extension staged for install, waiting for the person's yes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Staged {
    /// The staging folder (under `<root>\.staging\`).
    pub folder: PathBuf,
    pub manifest: Manifest,
    /// The folder id it installs under: the proven or keyed id, else one made for it.
    pub id: String,
    /// The CRX's signatures were checked.
    pub signed: bool,
    pub source: Source,
}

/// Reads a `.crx` or `.zip` file of at most `max` bytes (its size is looked at before anything is read).
pub fn read_package(path: &Path, max: u64) -> Result<Vec<u8>, String> {
    let meta = std::fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if !meta.is_file() {
        return Err(format!("{} is not a file", path.display()));
    }
    if meta.len() > max {
        return Err(format!("the file is over {} MB", max / (1024 * 1024)));
    }
    let file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    fb_guard::read_capped(file, max).map_err(|e| match e {
        fb_guard::Capped::TooLarge => format!("the file is over {} MB", max / (1024 * 1024)),
        fb_guard::Capped::Io(e) => format!("{}: {e}", path.display()),
    })
}

/// A new, empty staging folder under `root`.
fn new_staging(root: &Path) -> Result<PathBuf, String> {
    let base = root.join(STAGING);
    std::fs::create_dir_all(&base).map_err(|e| format!("the staging folder: {e}"))?;
    for _ in 0..16 {
        let dir = base.join(fresh_name());
        match std::fs::create_dir(&dir) {
            Ok(()) => return Ok(dir),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("the staging folder: {e}")),
        }
    }
    Err("no free staging folder".into())
}

/// A name no other install uses: the time and a counter, hashed into 16 letters.
fn fresh_name() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let seed = format!(
        "{nanos}-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    );
    id_from_key(seed.as_bytes())[..16].to_string()
}

/// The key of an extension whose package proves no id and whose manifest has no key: a SHA-256 of where it came
/// from (the full path, as Windows names it, in lower case), so installing the same folder or file again gives
/// the same id and replaces it, as Chrome does for an unpacked extension. It goes into the staged manifest as
/// `"key"`, so the engine's id is the folder id and stays the same from one version to the next (without a key
/// the engine makes the id from the folder's path, and each version has its own folder, so each new version lost
/// the extension's saved data).
fn made_key(source: &Source) -> Vec<u8> {
    let seed = match source {
        Source::Folder { path } | Source::File { path } => {
            let p = std::fs::canonicalize(path)
                .map_or_else(|_| path.clone(), |c| c.to_string_lossy().into_owned());
            let p = p.strip_prefix(r"\\?\").unwrap_or(&p);
            let p = p.replace('/', "\\").to_lowercase();
            format!("fb-path:{}", p.trim_end_matches('\\'))
        }
        Source::Store { id } => format!("fb-store:{id}"),
        Source::Recovered => format!("fb-new:{}", fresh_name()),
    };
    let mut h = Sha256::new();
    h.update(seed.as_bytes());
    h.finalize().to_vec()
}

/// Writes the made key into the staged copy at `folder` and reads its manifest again. The answer is the
/// manifest and the id (the made id, which the key gives). Called only when the manifest has no valid key: an
/// empty or not valid `"key"` is replaced, so the engine's id is the made one too (review of PR 31, 8).
fn keyed(folder: &Path, source: &Source) -> Result<(Manifest, String), String> {
    let key = made_key(source);
    crate::crx::set_key(folder, &key).map_err(|e| e.to_string())?;
    let m = Manifest::read_dir(folder).map_err(|e| e.to_string())?;
    let id = id_from_key(&key);
    if key_id(&m).as_deref() != Some(id.as_str()) {
        return Err("the extension's key could not be written".into());
    }
    Ok((m, id))
}

/// The id the manifest's key gives, when it has a valid one.
fn key_id(m: &Manifest) -> Option<String> {
    m.key
        .as_deref()
        .and_then(crate::crx::base64_decode)
        .filter(|k| !k.is_empty())
        .map(|k| id_from_key(&k))
}

/// Stages a `.crx` or `.zip` (`bytes`). A CRX's signatures must all verify; with `want_id` (a store install) the
/// proven id must be that one, and a bare zip is refused. A zip is staged unsigned.
pub fn stage_package(
    root: &Path,
    bytes: &[u8],
    source: Source,
    want_id: Option<&str>,
) -> Result<Staged, String> {
    let is_crx = bytes.starts_with(crate::crx::CRX_MAGIC);
    let proven = if is_crx {
        let id = crate::verify::verify(bytes).map_err(|e| e.to_string())?;
        if let Some(want) = want_id
            && want != id
        {
            return Err(format!(
                "the package is the extension {id}, not the one asked for ({want})"
            ));
        }
        Some(id)
    } else {
        if want_id.is_some() {
            return Err("the store sent no CRX file".into());
        }
        None
    };
    let folder = new_staging(root)?;
    let unpacked = match unpack(bytes, &folder) {
        Ok(u) => u,
        Err(e) => {
            let _ = std::fs::remove_dir_all(&folder);
            return Err(e.to_string());
        }
    };
    let (manifest, id) = match proven.or(unpacked.id) {
        Some(id) => (unpacked.manifest, id),
        None => match keyed(&folder, &source) {
            Ok(k) => k,
            Err(e) => {
                let _ = std::fs::remove_dir_all(&folder);
                return Err(e);
            }
        },
    };
    Ok(Staged {
        folder,
        manifest,
        id,
        signed: is_crx,
        source,
    })
}

/// Stages an unpacked extension folder: its files are copied (within [`Limits::DEFAULT`]), never linked.
pub fn stage_folder(root: &Path, src: &Path) -> Result<Staged, String> {
    // A folder that is not an extension is refused before anything is copied.
    Manifest::read_dir(src).map_err(|e| e.to_string())?;
    let folder = new_staging(root)?;
    if let Err(e) = copy_folder(src, &folder, Limits::DEFAULT) {
        let _ = std::fs::remove_dir_all(&folder);
        return Err(e.to_string());
    }
    // The copy is what gets installed: its manifest is read again (the source may have changed meanwhile).
    let manifest_copy = match Manifest::read_dir(&folder) {
        Ok(m) => m,
        Err(e) => {
            let _ = std::fs::remove_dir_all(&folder);
            return Err(e.to_string());
        }
    };
    let source = Source::Folder {
        path: src.to_string_lossy().into_owned(),
    };
    let (manifest_copy, id) = match key_id(&manifest_copy) {
        Some(id) => (manifest_copy, id),
        None => match keyed(&folder, &source) {
            Ok(k) => k,
            Err(e) => {
                let _ = std::fs::remove_dir_all(&folder);
                return Err(e);
            }
        },
    };
    Ok(Staged {
        folder,
        manifest: manifest_copy,
        id,
        signed: false,
        source,
    })
}

/// FILE_ATTRIBUTE_REPARSE_POINT: a link or a junction.
#[cfg(windows)]
fn is_reparse(meta: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    meta.file_attributes() & 0x400 != 0
}

#[cfg(not(windows))]
fn is_reparse(_meta: &std::fs::Metadata) -> bool {
    false
}

/// Copies the folder `src` into the empty folder `dest`: plain files and folders only (a link or junction is
/// refused, never followed), names checked as a zip's are, and the entry and byte limits of an unpack. Each file
/// is streamed and counted as it is copied, so one that grows meanwhile is still held to the limit.
pub fn copy_folder(src: &Path, dest: &Path, limits: Limits) -> Result<usize, CrxError> {
    let io = |e: std::io::Error| CrxError::Io(e.to_string());
    let root_meta = std::fs::symlink_metadata(src).map_err(io)?;
    if !root_meta.is_dir() || root_meta.file_type().is_symlink() || is_reparse(&root_meta) {
        return Err(CrxError::Io(format!(
            "{} is not a plain folder",
            src.display()
        )));
    }
    let mut stack: Vec<String> = vec![String::new()];
    let (mut entries, mut files, mut total) = (0usize, 0usize, 0u64);
    let mut buf = vec![0u8; 64 * 1024];
    while let Some(rel) = stack.pop() {
        let dir = if rel.is_empty() {
            src.to_path_buf()
        } else {
            src.join(&rel)
        };
        for item in std::fs::read_dir(&dir).map_err(io)? {
            let item = item.map_err(io)?;
            entries += 1;
            if entries > limits.entries {
                return Err(CrxError::TooLarge);
            }
            let name = item
                .file_name()
                .into_string()
                .map_err(|n| CrxError::UnsafePath(n.to_string_lossy().into_owned()))?;
            let child = if rel.is_empty() {
                name.clone()
            } else {
                format!("{rel}/{name}")
            };
            let safe =
                safe_entry_path(&child).ok_or_else(|| CrxError::UnsafePath(child.clone()))?;
            let meta = std::fs::symlink_metadata(item.path()).map_err(io)?;
            if meta.file_type().is_symlink() || is_reparse(&meta) {
                return Err(CrxError::Symlink(child));
            }
            let out = dest.join(&safe);
            if meta.is_dir() {
                std::fs::create_dir(&out).map_err(io)?;
                stack.push(child);
                continue;
            }
            if !meta.is_file() {
                return Err(CrxError::UnsafePath(child));
            }
            let cap = limits.file.min(limits.total - total);
            if meta.len() > cap {
                return Err(CrxError::TooLarge);
            }
            let mut from = std::fs::File::open(item.path()).map_err(io)?;
            let mut to = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&out)
                .map_err(|e| CrxError::Io(format!("{child}: {e}")))?;
            let mut written = 0u64;
            loop {
                let n = from.read(&mut buf).map_err(io)?;
                if n == 0 {
                    break;
                }
                written += n as u64;
                if written > cap {
                    return Err(CrxError::TooLarge);
                }
                to.write_all(&buf[..n]).map_err(io)?;
            }
            total += written;
            files += 1;
        }
    }
    Ok(files)
}

/// Moves a staged extension into `<root>\<id>\<version>\` and gives that folder. The same version already
/// there is replaced; other versions stay until [`sweep`] or [`remove_version`].
pub fn commit(root: &Path, staged: &Staged) -> Result<PathBuf, String> {
    let version = &staged.manifest.version;
    if !is_id(&staged.id) || !version_ok(version) {
        return Err("the extension's id or version cannot name a folder".into());
    }
    if !staged.folder.starts_with(root.join(STAGING)) {
        return Err("the staged folder is not in the staging folder".into());
    }
    let parent = root.join(&staged.id);
    std::fs::create_dir_all(&parent).map_err(|e| format!("the extension's folder: {e}"))?;
    let dest = parent.join(version);
    let old = if dest.exists() {
        let aside = new_staging(root)?;
        let _ = std::fs::remove_dir(&aside);
        std::fs::rename(&dest, &aside).map_err(|e| format!("the old copy: {e}"))?;
        Some(aside)
    } else {
        None
    };
    if let Err(e) = std::fs::rename(&staged.folder, &dest) {
        if let Some(a) = &old {
            let _ = std::fs::rename(a, &dest);
        }
        return Err(format!("the extension's folder: {e}"));
    }
    if let Some(a) = old {
        let _ = std::fs::remove_dir_all(a);
    }
    Ok(dest)
}

/// Drops a staged folder (only one under `<root>\.staging\`).
pub fn discard(root: &Path, folder: &Path) {
    if folder.starts_with(root.join(STAGING)) && folder != root.join(STAGING) {
        let _ = std::fs::remove_dir_all(folder);
    }
}

/// Removes every file of the extension `id` (its whole `<root>\<id>\` folder).
pub fn remove_id(root: &Path, id: &str) -> std::io::Result<()> {
    if !is_id(id) {
        return Err(std::io::Error::other("not an extension id"));
    }
    match std::fs::remove_dir_all(root.join(id)) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        r => r,
    }
}

/// Removes one version folder of the extension `id`.
pub fn remove_version(root: &Path, id: &str, version: &str) -> std::io::Result<()> {
    if !is_id(id) || !version_ok(version) {
        return Err(std::io::Error::other("not an extension id or version"));
    }
    match std::fs::remove_dir_all(root.join(id).join(version)) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        r => r,
    }
}

/// Clears what the list does not hold: the staging folder, folders of ids not in `keep`, and versions of kept ids
/// other than the kept one. Only folders named as an id or a version are touched; anything else is left alone.
pub fn sweep(root: &Path, keep: &[(String, String)]) {
    let _ = std::fs::remove_dir_all(root.join(STAGING));
    let Ok(items) = std::fs::read_dir(root) else {
        return;
    };
    for item in items.flatten() {
        let Ok(name) = item.file_name().into_string() else {
            continue;
        };
        if !is_id(&name) || !item.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        match keep.iter().find(|(id, _)| *id == name) {
            None => {
                let _ = remove_id(root, &name);
            }
            Some((_, version)) => {
                let Ok(versions) = std::fs::read_dir(item.path()) else {
                    continue;
                };
                for v in versions.flatten() {
                    if let Ok(vn) = v.file_name().into_string()
                        && vn != *version
                        && version_ok(&vn)
                    {
                        let _ = remove_version(root, &name, &vn);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MANIFEST: &str =
        r#"{"manifest_version":3,"name":"t","version":"1.0","action":{"default_popup":"p.html"}}"#;

    fn zip_of(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let mut w = zip::ZipWriter::new(&mut buf);
            let opts = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated);
            for (name, data) in files {
                w.start_file(*name, opts).unwrap();
                w.write_all(data).unwrap();
            }
            w.finish().unwrap();
        }
        buf.into_inner()
    }

    fn folder_with(files: &[(&str, &str)]) -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        for (name, text) in files {
            let p = d.path().join(name);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
        d
    }

    #[test]
    fn a_folder_is_staged_committed_replaced_and_removed() {
        let root = tempfile::tempdir().unwrap();
        let src = folder_with(&[
            ("manifest.json", MANIFEST),
            ("p.html", "<p>"),
            ("js/a.js", "1"),
        ]);
        let s = stage_folder(root.path(), src.path()).unwrap();
        assert!(s.folder.starts_with(root.path().join(STAGING)));
        assert!(!s.signed && is_id(&s.id));
        assert!(s.folder.join("js").join("a.js").is_file());
        let dest = commit(root.path(), &s).unwrap();
        assert_eq!(dest, root.path().join(&s.id).join("1.0"));
        assert!(dest.join("p.html").is_file() && !s.folder.exists());
        // The same version again replaces the files.
        std::fs::write(src.path().join("p.html"), "<p>2").unwrap();
        // An unpacked folder without a key gets the same id each time (made from its path), so it replaces.
        let again = stage_folder(root.path(), src.path()).unwrap();
        assert_eq!(again.id, s.id);
        commit(root.path(), &again).unwrap();
        // The same path typed another way is the same extension; another folder is another.
        let other_spelling = format!("{}\\", src.path().display()).to_uppercase();
        let third = stage_folder(root.path(), Path::new(&other_spelling)).unwrap();
        assert_eq!(third.id, s.id);
        discard(root.path(), &third.folder);
        let other = folder_with(&[("manifest.json", MANIFEST), ("p.html", "<p>")]);
        let fourth = stage_folder(root.path(), other.path()).unwrap();
        assert_ne!(fourth.id, s.id);
        discard(root.path(), &fourth.folder);
        assert_eq!(
            std::fs::read_to_string(dest.join("p.html")).unwrap(),
            "<p>2"
        );
        remove_id(root.path(), &s.id).unwrap();
        assert!(!root.path().join(&s.id).exists());
        assert!(remove_id(root.path(), "..").is_err());
    }

    /// Audit 2026-12-07 finding 8: an unkeyed folder or zip gets a key made from where it came from, so the
    /// engine's id is the folder id for every version (not one made from each version's folder path).
    #[test]
    fn an_unkeyed_install_gets_a_key_that_gives_its_id_for_every_version() {
        let root = tempfile::tempdir().unwrap();
        let src = folder_with(&[("manifest.json", MANIFEST), ("p.html", "<p>")]);
        let s = stage_folder(root.path(), src.path()).unwrap();
        assert_eq!(key_id(&s.manifest).as_deref(), Some(s.id.as_str()));
        let dest = commit(root.path(), &s).unwrap();
        let on_disk = Manifest::read_dir(&dest).unwrap();
        assert_eq!(key_id(&on_disk).as_deref(), Some(s.id.as_str()));
        // A new version from the same folder: the same key, so the same id in the engine.
        std::fs::write(
            src.path().join("manifest.json"),
            MANIFEST.replace("\"1.0\"", "\"1.1\""),
        )
        .unwrap();
        let newer = stage_folder(root.path(), src.path()).unwrap();
        assert_eq!(newer.manifest.version, "1.1");
        assert_eq!(newer.id, s.id);
        assert_eq!(newer.manifest.key, s.manifest.key);
        discard(root.path(), &newer.folder);
        // A zip without a key gets one too, made from the file's path.
        let file = root.path().join("x.zip");
        let bytes = zip_of(&[("manifest.json", MANIFEST.as_bytes())]);
        std::fs::write(&file, &bytes).unwrap();
        let source = Source::File {
            path: file.to_string_lossy().into_owned(),
        };
        let z = stage_package(root.path(), &bytes, source.clone(), None).unwrap();
        assert_eq!(key_id(&z.manifest).as_deref(), Some(z.id.as_str()));
        let again = stage_package(root.path(), &bytes, source, None).unwrap();
        assert_eq!(again.id, z.id);
        assert_ne!(z.id, s.id);
        discard(root.path(), &z.folder);
        discard(root.path(), &again.folder);
        // Review of PR 31, 8: a `"key"` that gives no id (empty, or not base64) is replaced by the made one.
        for bad in ["", "not base64 !"] {
            let m = format!(r#"{{"manifest_version":3,"name":"k","version":"2","key":"{bad}"}}"#);
            let src = folder_with(&[("manifest.json", &m)]);
            let b = stage_folder(root.path(), src.path()).unwrap();
            assert_eq!(
                key_id(&b.manifest).as_deref(),
                Some(b.id.as_str()),
                "{bad:?}"
            );
            discard(root.path(), &b.folder);
            // And in a zip (audit 2026-12-13, 16: an empty key counted as an id there).
            let zip = zip_of(&[("manifest.json", m.as_bytes())]);
            let source = Source::File {
                path: "k.zip".into(),
            };
            let z = stage_package(root.path(), &zip, source, None).unwrap();
            assert_eq!(
                key_id(&z.manifest).as_deref(),
                Some(z.id.as_str()),
                "zip {bad:?}"
            );
            discard(root.path(), &z.folder);
        }
    }

    #[test]
    fn a_folder_with_a_key_installs_under_the_keys_id() {
        let root = tempfile::tempdir().unwrap();
        let key = crate::crx::base64_encode(b"some public key bytes");
        let m = format!(r#"{{"manifest_version":3,"name":"k","version":"2","key":"{key}"}}"#);
        let src = folder_with(&[("manifest.json", &m)]);
        let s = stage_folder(root.path(), src.path()).unwrap();
        assert_eq!(s.id, id_from_key(b"some public key bytes"));
    }

    #[test]
    fn a_folder_without_a_manifest_is_refused_and_nothing_is_staged() {
        let root = tempfile::tempdir().unwrap();
        let src = folder_with(&[("a.js", "1")]);
        assert!(stage_folder(root.path(), src.path()).is_err());
        let left = std::fs::read_dir(root.path().join(STAGING))
            .map(|d| d.count())
            .unwrap_or(0);
        assert_eq!(left, 0);
    }

    #[test]
    fn a_bad_manifest_in_a_folder_or_a_zip_is_refused_and_nothing_is_staged() {
        let root = tempfile::tempdir().unwrap();
        let bad = [
            "{ not json",
            r#"{"manifest_version":2,"name":"old","version":"1"}"#,
            r#"{"manifest_version":3,"name":"v","version":"1.x"}"#,
            r#"{"manifest_version":3,"version":"1"}"#,
        ];
        for m in bad {
            let src = folder_with(&[("manifest.json", m)]);
            assert!(stage_folder(root.path(), src.path()).is_err(), "{m}");
            let zip = zip_of(&[("manifest.json", m.as_bytes())]);
            let source = Source::File {
                path: "x.zip".into(),
            };
            assert!(
                stage_package(root.path(), &zip, source, None).is_err(),
                "{m}"
            );
        }
        let left = std::fs::read_dir(root.path().join(STAGING))
            .map(|d| d.count())
            .unwrap_or(0);
        assert_eq!(left, 0);
        assert!(
            !root
                .path()
                .read_dir()
                .unwrap()
                .any(|e| { e.unwrap().file_name() != std::ffi::OsStr::new(STAGING) })
        );
    }

    #[test]
    fn a_folder_over_the_limits_is_refused() {
        let src = folder_with(&[("manifest.json", MANIFEST), ("big.bin", "0123456789")]);
        let dest = tempfile::tempdir().unwrap();
        let small = Limits {
            entries: 10,
            total: 1000,
            file: 5,
        };
        assert!(matches!(
            copy_folder(src.path(), dest.path(), small),
            Err(CrxError::TooLarge)
        ));
        let dest = tempfile::tempdir().unwrap();
        let few = Limits {
            entries: 1,
            total: 1000,
            file: 1000,
        };
        assert!(matches!(
            copy_folder(src.path(), dest.path(), few),
            Err(CrxError::TooLarge)
        ));
    }

    #[cfg(windows)]
    #[test]
    fn a_junction_in_a_folder_is_refused_not_followed() {
        let outside = folder_with(&[("secret.txt", "s")]);
        let src = folder_with(&[("manifest.json", MANIFEST)]);
        let link = src.path().join("link");
        let ok = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&link)
            .arg(outside.path())
            .output()
            .is_ok_and(|o| o.status.success());
        // A junction needs no privilege on Windows: a failure here is a broken test machine, not a skip.
        assert!(ok, "mklink /J failed, so the junction case was not tested");
        let dest = tempfile::tempdir().unwrap();
        let r = copy_folder(src.path(), dest.path(), Limits::DEFAULT);
        assert!(matches!(r, Err(CrxError::Symlink(_))), "{r:?}");
        assert!(!dest.path().join("link").join("secret.txt").exists());
        let _ = std::fs::remove_dir(&link);
    }

    #[test]
    fn a_zip_stages_unsigned_and_a_traversal_never_leaves_the_folder() {
        let root = tempfile::tempdir().unwrap();
        let zip = zip_of(&[("manifest.json", MANIFEST.as_bytes()), ("p.html", b"x")]);
        let s = stage_package(
            root.path(),
            &zip,
            Source::File {
                path: "x.zip".into(),
            },
            None,
        )
        .unwrap();
        assert!(!s.signed && s.folder.join("p.html").is_file());
        // A store install refuses a bare zip.
        assert!(
            stage_package(
                root.path(),
                &zip,
                Source::Store { id: "a".into() },
                Some("a")
            )
            .is_err()
        );
        let evil = zip_of(&[
            ("manifest.json", MANIFEST.as_bytes()),
            ("../escape.txt", b"x"),
        ]);
        let e = stage_package(
            root.path(),
            &evil,
            Source::File {
                path: "e.zip".into(),
            },
            None,
        )
        .unwrap_err();
        assert!(e.contains("leave"), "{e}");
        assert!(!root.path().join("escape.txt").exists());
        assert!(!root.path().join(STAGING).join("escape.txt").exists());
    }

    #[cfg(windows)]
    #[test]
    fn a_signed_crx_stages_under_its_proven_id_and_a_store_install_wants_that_id() {
        let root = tempfile::tempdir().unwrap();
        let key = crate::verify::sign::TestKey::new().unwrap();
        let zip = zip_of(&[("manifest.json", MANIFEST.as_bytes())]);
        let crx = crate::verify::sign::crx(&zip, &key).unwrap();
        let id = id_from_key(&key.public_der);
        let s = stage_package(
            root.path(),
            &crx,
            Source::Store { id: id.clone() },
            Some(&id),
        )
        .unwrap();
        assert!(s.signed);
        assert_eq!(s.id, id);
        // The key went into the manifest, so the engine's id is the store's.
        assert_eq!(key_id(&s.manifest).as_deref(), Some(id.as_str()));
        let other = "a".repeat(32);
        let e = stage_package(
            root.path(),
            &crx,
            Source::Store { id: other.clone() },
            Some(&other),
        )
        .unwrap_err();
        assert!(e.contains("not the one asked for"), "{e}");
        let mut bad = crx.clone();
        let n = bad.len() - 3;
        bad[n] ^= 0xff;
        let e = stage_package(
            root.path(),
            &bad,
            Source::File {
                path: "x.crx".into(),
            },
            None,
        )
        .unwrap_err();
        assert!(e.contains("does not match"), "{e}");
    }

    #[test]
    fn a_package_file_is_size_checked_before_it_is_read() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("x.crx");
        std::fs::write(&p, vec![0u8; 100]).unwrap();
        assert!(read_package(&p, 99).unwrap_err().contains("over"));
        assert_eq!(read_package(&p, 100).unwrap().len(), 100);
        assert!(read_package(d.path(), 100).is_err());
    }

    #[test]
    fn the_sweep_keeps_only_the_listed_versions() {
        let root = tempfile::tempdir().unwrap();
        let a = "a".repeat(32);
        let b = "b".repeat(32);
        for p in [
            format!("{a}/1.0/x"),
            format!("{a}/0.9/x"),
            format!("{b}/1/x"),
            format!("{STAGING}/q/x"),
            "keep-me/x".to_string(),
        ] {
            let f = root.path().join(p);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, "1").unwrap();
        }
        sweep(root.path(), &[(a.clone(), "1.0".into())]);
        assert!(root.path().join(&a).join("1.0").exists());
        assert!(!root.path().join(&a).join("0.9").exists());
        assert!(!root.path().join(&b).exists());
        assert!(!root.path().join(STAGING).exists());
        assert!(root.path().join("keep-me").exists());
    }
}
