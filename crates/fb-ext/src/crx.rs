//! CRX packages: the file the Chrome Web Store serves. A CRX3 file is the magic `Cr24`, the format version
//! (3), the length of a protobuf header, the header, then a plain zip of the extension's folder. The header
//! holds the publisher's public keys and signatures and, signed, the extension's id.
//!
//! This module reads the header for the id, the public keys and the signatures, and unpacks the zip into a
//! folder the engine can load (`AddBrowserExtension` loads unpacked folders only). The signatures are checked
//! by [`crate::verify`] before an install. A bare `.zip` of an extension folder is unpacked the same way (it
//! has no signature).
//!
//! The unpack refuses anything that could write outside the target folder: absolute paths, `..`, drive
//! letters, backslashes, Windows device names, names ending in a dot or a space, symlinks, and archives
//! larger than the limits below. Each file is streamed to disk and counted as it is written, so a highly
//! compressed entry never fills memory.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::manifest::{MANIFEST_FILE, Manifest, ManifestError, read_manifest_text, strip_comments};

/// The four bytes every CRX starts with.
pub const CRX_MAGIC: &[u8; 4] = b"Cr24";
/// The four bytes a zip's first local file header starts with.
const ZIP_MAGIC: &[u8; 4] = b"PK\x03\x04";

/// The largest CRX header read (real ones are a few kB).
const HEADER_MAX: u32 = 1024 * 1024;
/// The most entries an archive may hold.
pub const MAX_ENTRIES: usize = 20_000;
/// The most bytes an archive may unpack to, all files together.
pub const MAX_TOTAL: u64 = 512 * 1024 * 1024;
/// The most bytes one file may unpack to (real extensions ship wasm and rule files of tens of MB).
pub const MAX_FILE: u64 = 128 * 1024 * 1024;

/// The limits of one unpack.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub entries: usize,
    pub total: u64,
    pub file: u64,
}

impl Limits {
    /// [`MAX_ENTRIES`], [`MAX_TOTAL`] and [`MAX_FILE`].
    pub const DEFAULT: Limits = Limits {
        entries: MAX_ENTRIES,
        total: MAX_TOTAL,
        file: MAX_FILE,
    };
}

/// Why a package could not be read or unpacked.
#[derive(Debug)]
pub enum CrxError {
    /// Neither a CRX nor a zip.
    NotAPackage,
    /// A CRX of another format version (2 is the old, unsupported one).
    Version(u32),
    /// The file ends inside the header, or the header is larger than allowed.
    Truncated,
    /// The protobuf header is malformed.
    Header(&'static str),
    /// The signed id matches none of the header's public keys, or the manifest's `"key"` gives another id
    /// than the CRX header.
    IdMismatch,
    /// The zip body cannot be read.
    Zip(String),
    /// An entry's name could write outside the target folder; the name is given.
    UnsafePath(String),
    /// A symbolic link entry.
    Symlink(String),
    /// More entries or bytes than allowed.
    TooLarge,
    /// The target folder exists and is not empty.
    TargetNotEmpty,
    /// The unpacked folder has no valid manifest.
    Manifest(ManifestError),
    /// The CRX's signatures were refused ([`crate::verify`]).
    Signature(String),
    Io(String),
}

impl std::fmt::Display for CrxError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CrxError::NotAPackage => write!(f, "not a CRX or zip file"),
            CrxError::Version(v) => write!(f, "CRX version {v} is not supported (only 3)"),
            CrxError::Truncated => write!(f, "the CRX header is cut short or too large"),
            CrxError::Header(why) => write!(f, "the CRX header is malformed: {why}"),
            CrxError::IdMismatch => {
                write!(
                    f,
                    "the CRX id matches none of its keys or not the manifest's key"
                )
            }
            CrxError::Zip(e) => write!(f, "the zip body cannot be read: {e}"),
            CrxError::UnsafePath(p) => write!(f, "an entry would leave the folder: {p}"),
            CrxError::Symlink(p) => write!(f, "an entry is a symbolic link: {p}"),
            CrxError::TooLarge => write!(f, "the package is larger than allowed"),
            CrxError::TargetNotEmpty => write!(f, "the target folder is not empty"),
            CrxError::Manifest(e) => write!(f, "{e}"),
            CrxError::Signature(e) => write!(f, "{e}"),
            CrxError::Io(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for CrxError {}

/// One signature of a CRX3 header: a public key (DER, SubjectPublicKeyInfo) and its signature over the
/// signed data ([`crate::verify`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Proof {
    pub public_key: Vec<u8>,
    pub signature: Vec<u8>,
}

/// What the CRX3 header says.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CrxHeader {
    /// The signed 16-byte id, when the header has one.
    pub crx_id: Option<[u8; 16]>,
    /// The public key (DER, SubjectPublicKeyInfo) whose hash is the id.
    pub public_key: Option<Vec<u8>>,
    /// How many RSA and ECDSA proofs the header carries.
    pub proofs: usize,
    /// The `sha256_with_rsa` proofs (RSA PKCS #1 v1.5 over SHA-256).
    pub rsa: Vec<Proof>,
    /// The `sha256_with_ecdsa` proofs (ECDSA P-256 over SHA-256, DER signatures).
    pub ecdsa: Vec<Proof>,
    /// The `signed_header_data` bytes as they are in the file (the signatures cover them).
    pub signed_data: Vec<u8>,
}

impl CrxHeader {
    /// The extension's id (32 letters `a` to `p`), from the signed id or else the key.
    pub fn id(&self) -> Option<String> {
        self.crx_id
            .map(|b| id_from_bytes(&b))
            .or_else(|| self.public_key.as_deref().map(id_from_key))
    }
}

/// A package split into its header (none for a bare zip) and its zip body.
#[derive(Debug)]
pub struct Package<'a> {
    pub header: Option<CrxHeader>,
    pub zip: &'a [u8],
}

/// Splits a CRX3 or a bare zip. A bare zip is known only by the signature of a first local file header
/// (`PK\x03\x04`), so an empty zip (only an end record) or a spanned one is [`CrxError::NotAPackage`]; neither
/// can hold an extension.
pub fn split(bytes: &[u8]) -> Result<Package<'_>, CrxError> {
    if bytes.starts_with(ZIP_MAGIC) {
        return Ok(Package {
            header: None,
            zip: bytes,
        });
    }
    if !bytes.starts_with(CRX_MAGIC) {
        return Err(CrxError::NotAPackage);
    }
    let word = |at: usize| -> Result<u32, CrxError> {
        let b = bytes.get(at..at + 4).ok_or(CrxError::Truncated)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    };
    let version = word(4)?;
    if version != 3 {
        return Err(CrxError::Version(version));
    }
    let len = word(8)?;
    if len > HEADER_MAX {
        return Err(CrxError::Truncated);
    }
    let end = 12 + len as usize;
    let header = bytes.get(12..end).ok_or(CrxError::Truncated)?;
    Ok(Package {
        header: Some(parse_header(header)?),
        zip: &bytes[end..],
    })
}

/// The extension id of a public key: the first 16 bytes of its SHA-256, each nibble a letter `a` to `p`.
pub fn id_from_key(der: &[u8]) -> String {
    let hash = Sha256::digest(der);
    let mut first = [0u8; 16];
    first.copy_from_slice(&hash[..16]);
    id_from_bytes(&first)
}

pub(crate) fn id_from_bytes(b: &[u8; 16]) -> String {
    b.iter()
        .flat_map(|x| [x >> 4, x & 0x0f])
        .map(|n| char::from(b'a' + n))
        .collect()
}

/// Reads the `CrxFileHeader` protobuf: field 2 (RSA proofs) and 3 (ECDSA proofs) each hold an
/// `AsymmetricKeyProof` whose field 1 is the public key; field 10000 is `SignedData`, whose field 1 is the id.
fn parse_header(buf: &[u8]) -> Result<CrxHeader, CrxError> {
    let mut rsa = Vec::new();
    let mut ecdsa = Vec::new();
    let mut crx_id = None;
    let mut signed_data = Vec::new();
    for field in Fields::new(buf) {
        let (number, value) = field?;
        match (number, value) {
            (2 | 3, Value::Bytes(raw)) => {
                let mut proof = Proof::default();
                for f in Fields::new(raw) {
                    match f? {
                        (1, Value::Bytes(key)) => proof.public_key = key.to_vec(),
                        (2, Value::Bytes(sig)) => proof.signature = sig.to_vec(),
                        _ => {}
                    }
                }
                if number == 2 {
                    rsa.push(proof);
                } else {
                    ecdsa.push(proof);
                }
            }
            (10000, Value::Bytes(signed)) => {
                signed_data = signed.to_vec();
                for f in Fields::new(signed) {
                    if let (1, Value::Bytes(id)) = f? {
                        let id: [u8; 16] = id
                            .try_into()
                            .map_err(|_| CrxError::Header("the id is not 16 bytes"))?;
                        crx_id = Some(id);
                    }
                }
            }
            _ => {}
        }
    }
    let proofs = rsa.len() + ecdsa.len();
    let keys = || rsa.iter().chain(&ecdsa).map(|p| &p.public_key);
    let public_key = match crx_id {
        Some(id) => {
            let want = id_from_bytes(&id);
            let key = keys().find(|k| id_from_key(k) == want).cloned();
            if key.is_none() && proofs > 0 {
                return Err(CrxError::IdMismatch);
            }
            key
        }
        None => keys().next().cloned(),
    };
    Ok(CrxHeader {
        crx_id,
        public_key,
        proofs,
        rsa,
        ecdsa,
        signed_data,
    })
}

enum Value<'a> {
    Varint,
    Bytes(&'a [u8]),
    Fixed,
}

/// The top-level fields of one protobuf message.
struct Fields<'a> {
    buf: &'a [u8],
    at: usize,
    broken: bool,
}

impl<'a> Fields<'a> {
    fn new(buf: &'a [u8]) -> Self {
        Self {
            buf,
            at: 0,
            broken: false,
        }
    }

    fn varint(&mut self) -> Result<u64, CrxError> {
        let mut v = 0u64;
        for shift in (0..64).step_by(7) {
            let b = *self
                .buf
                .get(self.at)
                .ok_or(CrxError::Header("a number runs past the end"))?;
            self.at += 1;
            v |= u64::from(b & 0x7f) << shift;
            if b & 0x80 == 0 {
                return Ok(v);
            }
        }
        Err(CrxError::Header("a number is too long"))
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], CrxError> {
        let end = self
            .at
            .checked_add(n)
            .ok_or(CrxError::Header("a length overflows"))?;
        let s = self
            .buf
            .get(self.at..end)
            .ok_or(CrxError::Header("a field runs past the end"))?;
        self.at = end;
        Ok(s)
    }

    fn next_field(&mut self) -> Result<(u64, Value<'a>), CrxError> {
        let tag = self.varint()?;
        let number = tag >> 3;
        let value = match tag & 7 {
            0 => {
                self.varint()?;
                Value::Varint
            }
            1 => {
                self.take(8)?;
                Value::Fixed
            }
            2 => {
                let n = usize::try_from(self.varint()?)
                    .map_err(|_| CrxError::Header("a length overflows"))?;
                Value::Bytes(self.take(n)?)
            }
            5 => {
                self.take(4)?;
                Value::Fixed
            }
            _ => return Err(CrxError::Header("an unknown wire type")),
        };
        Ok((number, value))
    }
}

impl<'a> Iterator for Fields<'a> {
    type Item = Result<(u64, Value<'a>), CrxError>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.broken || self.at >= self.buf.len() {
            return None;
        }
        let r = self.next_field();
        self.broken = r.is_err();
        Some(r)
    }
}

/// What an unpack made.
#[derive(Debug, Clone)]
pub struct Unpacked {
    pub folder: PathBuf,
    pub manifest: Manifest,
    /// The id the package's key gives (None for a bare zip whose manifest has no key).
    pub id: Option<String>,
    /// The CRX's public key was written into `manifest.json` as `"key"`, so the engine gives the extension
    /// the store's id instead of one made from the folder's path.
    pub key_added: bool,
    pub files: usize,
}

/// Unpacks a CRX3 or a bare zip into `dest` (made if missing; it must be empty) and checks the manifest.
/// On any error the files written so far are removed.
pub fn unpack(bytes: &[u8], dest: &Path) -> Result<Unpacked, CrxError> {
    let package = split(bytes)?;
    if dest.exists() {
        let mut entries = std::fs::read_dir(dest).map_err(|e| CrxError::Io(e.to_string()))?;
        if entries.next().is_some() {
            return Err(CrxError::TargetNotEmpty);
        }
    }
    std::fs::create_dir_all(dest).map_err(|e| CrxError::Io(e.to_string()))?;
    let r = extract(package.zip, dest, Limits::DEFAULT).and_then(|files| {
        let key = package.header.as_ref().and_then(|h| h.public_key.clone());
        let key_added = match &key {
            Some(k) => add_key(dest, k)?,
            None => false,
        };
        let manifest = Manifest::read_dir(dest).map_err(CrxError::Manifest)?;
        // The engine takes the id from the manifest's key when there is one: it must be the header's id.
        let manifest_id = manifest
            .key
            .as_deref()
            .and_then(base64_decode)
            .map(|k| id_from_key(&k));
        let header_id = package.header.as_ref().and_then(CrxHeader::id);
        if let (Some(m), Some(h)) = (&manifest_id, &header_id)
            && m != h
        {
            return Err(CrxError::IdMismatch);
        }
        let id = manifest_id.or(header_id);
        Ok(Unpacked {
            folder: dest.to_path_buf(),
            manifest,
            id,
            key_added,
            files,
        })
    });
    if r.is_err() {
        clear_dir(dest);
    }
    r
}

/// Removes what is inside `dest`, leaving the folder itself.
fn clear_dir(dest: &Path) {
    if let Ok(entries) = std::fs::read_dir(dest) {
        for e in entries.flatten() {
            let p = e.path();
            let _ = if p.is_dir() {
                std::fs::remove_dir_all(&p)
            } else {
                std::fs::remove_file(&p)
            };
        }
    }
}

/// Writes every entry of the zip under `dest`, within `limits`; the number of files written.
fn extract(zip_bytes: &[u8], dest: &Path, limits: Limits) -> Result<usize, CrxError> {
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(zip_bytes))
        .map_err(|e| CrxError::Zip(e.to_string()))?;
    if archive.len() > limits.entries {
        return Err(CrxError::TooLarge);
    }
    let mut buf = vec![0u8; 64 * 1024];
    let mut total = 0u64;
    let mut files = 0usize;
    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| CrxError::Zip(e.to_string()))?;
        let name = entry
            .name()
            .map_err(|e| CrxError::Zip(e.to_string()))?
            .into_owned();
        if entry.is_symlink() {
            return Err(CrxError::Symlink(name));
        }
        let rel = safe_entry_path(&name).ok_or_else(|| CrxError::UnsafePath(name.clone()))?;
        // The library's own check as a second guard.
        if entry.enclosed_name().is_none() {
            return Err(CrxError::UnsafePath(name));
        }
        let out = dest.join(&rel);
        if entry.is_dir() {
            std::fs::create_dir_all(&out).map_err(|e| CrxError::Io(e.to_string()))?;
            continue;
        }
        if let Some(parent) = out.parent() {
            std::fs::create_dir_all(parent).map_err(|e| CrxError::Io(e.to_string()))?;
        }
        // `create_new`: two entries with the same name (or names Windows folds together) never overwrite.
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&out)
            .map_err(|e| CrxError::Io(format!("{name}: {e}")))?;
        // Streamed in chunks and counted as written: the declared size is not trusted.
        let cap = limits.file.min(limits.total - total);
        let mut written = 0u64;
        loop {
            let n = entry
                .read(&mut buf)
                .map_err(|e| CrxError::Zip(format!("{name}: {e}")))?;
            if n == 0 {
                break;
            }
            written += n as u64;
            if written > cap {
                return Err(CrxError::TooLarge);
            }
            f.write_all(&buf[..n])
                .map_err(|e| CrxError::Io(format!("{name}: {e}")))?;
        }
        total += written;
        files += 1;
    }
    Ok(files)
}

/// Windows device names, which open a device instead of a file whatever the extension. Windows also reads
/// the superscript digits 1, 2 and 3 as the plain ones.
const DEVICE_NAMES: &[&str] = &[
    "con",
    "prn",
    "aux",
    "nul",
    "com0",
    "com1",
    "com2",
    "com3",
    "com4",
    "com5",
    "com6",
    "com7",
    "com8",
    "com9",
    "com\u{b9}",
    "com\u{b2}",
    "com\u{b3}",
    "lpt0",
    "lpt1",
    "lpt2",
    "lpt3",
    "lpt4",
    "lpt5",
    "lpt6",
    "lpt7",
    "lpt8",
    "lpt9",
    "lpt\u{b9}",
    "lpt\u{b2}",
    "lpt\u{b3}",
    "conin$",
    "conout$",
];

/// The relative path an entry may be written to, or None when its name is unsafe.
pub fn safe_entry_path(name: &str) -> Option<PathBuf> {
    let trimmed = name.strip_suffix('/').unwrap_or(name);
    if trimmed.is_empty()
        || trimmed.starts_with('/')
        || trimmed.contains('\\')
        || trimmed.contains(':')
        || trimmed.contains('\0')
    {
        return None;
    }
    let mut out = PathBuf::new();
    for seg in trimmed.split('/') {
        if seg.is_empty() || seg == "." || seg == ".." || seg.ends_with('.') || seg.ends_with(' ') {
            return None;
        }
        if seg.chars().any(|c| c.is_control() || "<>\"|?*".contains(c)) {
            return None;
        }
        // Windows drops the spaces before an extension too: `con .txt` is the device.
        let stem = seg
            .split('.')
            .next()
            .unwrap_or(seg)
            .trim_end_matches(' ')
            .to_ascii_lowercase();
        if DEVICE_NAMES.contains(&stem.as_str()) {
            return None;
        }
        out.push(seg);
    }
    Some(out)
}

/// Writes the public key into `manifest.json` as `"key"` when it has none; true when it was written. The
/// file is read with the manifest's size limit, and its comments are dropped (the rewritten file has none).
fn add_key(dest: &Path, der: &[u8]) -> Result<bool, CrxError> {
    let path = dest.join(MANIFEST_FILE);
    let text = read_manifest_text(dest).map_err(CrxError::Manifest)?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    let mut v: serde_json::Value = serde_json::from_str(&strip_comments(text))
        .map_err(|e| CrxError::Manifest(ManifestError::Json(e.to_string())))?;
    let Some(obj) = v.as_object_mut() else {
        return Err(CrxError::Manifest(ManifestError::Json(
            "not an object".into(),
        )));
    };
    if obj.contains_key("key") {
        return Ok(false);
    }
    obj.insert("key".into(), serde_json::Value::String(base64_encode(der)));
    let out = serde_json::to_string_pretty(&v).map_err(|e| CrxError::Io(e.to_string()))?;
    std::fs::write(&path, out).map_err(|e| CrxError::Io(e.to_string()))?;
    Ok(true)
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Standard base64 with padding.
pub fn base64_encode(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(char::from(B64[((n >> (18 - 6 * i)) & 63) as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// Standard base64, padding optional, whitespace ignored; None on any other character.
pub fn base64_decode(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in text.bytes().filter(|c| !c.is_ascii_whitespace()) {
        if c == b'=' {
            break;
        }
        let v = B64.iter().position(|&x| x == c)? as u32;
        acc = (acc << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    const MANIFEST: &str =
        r#"{"manifest_version":3,"name":"t","version":"1.0","action":{"default_popup":"p.html"}}"#;

    fn zip_of(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let mut w = zip::ZipWriter::new(&mut buf);
            let opts: zip::write::SimpleFileOptions = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated);
            for (name, data) in files {
                if name.ends_with('/') {
                    w.add_directory(*name, opts).unwrap();
                } else {
                    w.start_file(*name, opts).unwrap();
                    w.write_all(data).unwrap();
                }
            }
            w.finish().unwrap();
        }
        buf.into_inner()
    }

    fn varint(mut v: u64, out: &mut Vec<u8>) {
        loop {
            let b = (v & 0x7f) as u8;
            v >>= 7;
            if v == 0 {
                out.push(b);
                return;
            }
            out.push(b | 0x80);
        }
    }

    fn field(number: u64, bytes: &[u8], out: &mut Vec<u8>) {
        varint((number << 3) | 2, out);
        varint(bytes.len() as u64, out);
        out.extend_from_slice(bytes);
    }

    /// A CRX3 with one RSA proof holding `key` and, when `signed_id` is set, that id.
    fn crx_of(key: &[u8], signed_id: Option<[u8; 16]>, zip: &[u8]) -> Vec<u8> {
        let mut proof = Vec::new();
        field(1, key, &mut proof);
        field(2, b"not-a-real-signature", &mut proof);
        let mut header = Vec::new();
        field(2, &proof, &mut header);
        // An unknown varint field is skipped.
        varint(5 << 3, &mut header);
        varint(300, &mut header);
        if let Some(id) = signed_id {
            let mut signed = Vec::new();
            field(1, &id, &mut signed);
            field(10000, &signed, &mut header);
        }
        let mut out = Vec::new();
        out.extend_from_slice(CRX_MAGIC);
        out.extend_from_slice(&3u32.to_le_bytes());
        out.extend_from_slice(&(header.len() as u32).to_le_bytes());
        out.extend_from_slice(&header);
        out.extend_from_slice(zip);
        out
    }

    fn signed_id_of(key: &[u8]) -> [u8; 16] {
        let h = Sha256::digest(key);
        let mut id = [0u8; 16];
        id.copy_from_slice(&h[..16]);
        id
    }

    #[test]
    fn an_id_is_sixteen_hash_bytes_as_letters_a_to_p() {
        let id = id_from_key(b"some key");
        assert_eq!(id.len(), 32);
        assert!(id.bytes().all(|c| (b'a'..=b'p').contains(&c)));
        assert_eq!(id_from_bytes(&[0x01; 16]), "ab".repeat(16));
        assert_eq!(id_from_bytes(&[0xf0; 16]), "pa".repeat(16));
    }

    #[test]
    fn base64_round_trips_and_matches_known_text() {
        assert_eq!(base64_encode(b""), "");
        assert_eq!(base64_encode(b"f"), "Zg==");
        assert_eq!(base64_encode(b"fo"), "Zm8=");
        assert_eq!(base64_encode(b"foobar"), "Zm9vYmFy");
        for data in [&b""[..], b"x", b"xy", b"xyz", &[0u8, 255, 128, 7, 9]] {
            assert_eq!(base64_decode(&base64_encode(data)).unwrap(), data);
        }
        assert_eq!(base64_decode("Zm9v\nYmFy").unwrap(), b"foobar");
        assert!(base64_decode("Zm9v!").is_none());
    }

    #[test]
    fn a_crx3_gives_its_signed_id_key_and_zip() {
        let key = b"der-public-key".to_vec();
        let zip = zip_of(&[("manifest.json", MANIFEST.as_bytes())]);
        let crx = crx_of(&key, Some(signed_id_of(&key)), &zip);
        let p = split(&crx).unwrap();
        let h = p.header.unwrap();
        assert_eq!(h.public_key.as_deref(), Some(&key[..]));
        assert_eq!(h.id().unwrap(), id_from_key(&key));
        assert_eq!(h.proofs, 1);
        assert_eq!(p.zip, &zip[..]);
    }

    #[test]
    fn a_header_whose_id_matches_no_key_is_refused() {
        let zip = zip_of(&[("manifest.json", MANIFEST.as_bytes())]);
        let crx = crx_of(b"key-a", Some(signed_id_of(b"key-b")), &zip);
        assert!(matches!(split(&crx), Err(CrxError::IdMismatch)));
    }

    #[test]
    fn bad_packages_are_refused() {
        assert!(matches!(split(b""), Err(CrxError::NotAPackage)));
        assert!(matches!(split(b"hello world"), Err(CrxError::NotAPackage)));
        assert!(matches!(split(b"Cr24"), Err(CrxError::Truncated)));
        let mut v2 = CRX_MAGIC.to_vec();
        v2.extend_from_slice(&2u32.to_le_bytes());
        v2.extend_from_slice(&[0; 8]);
        assert!(matches!(split(&v2), Err(CrxError::Version(2))));
        // A header length past the end of the file.
        let mut short = CRX_MAGIC.to_vec();
        short.extend_from_slice(&3u32.to_le_bytes());
        short.extend_from_slice(&100u32.to_le_bytes());
        short.extend_from_slice(&[0; 10]);
        assert!(matches!(split(&short), Err(CrxError::Truncated)));
        // A header length larger than allowed.
        let mut huge = CRX_MAGIC.to_vec();
        huge.extend_from_slice(&3u32.to_le_bytes());
        huge.extend_from_slice(&u32::MAX.to_le_bytes());
        assert!(matches!(split(&huge), Err(CrxError::Truncated)));
        // A header whose field runs past its end.
        let mut broken = CRX_MAGIC.to_vec();
        broken.extend_from_slice(&3u32.to_le_bytes());
        broken.extend_from_slice(&2u32.to_le_bytes());
        broken.extend_from_slice(&[0x12, 0x7f]);
        assert!(matches!(split(&broken), Err(CrxError::Header(_))));
    }

    #[test]
    fn a_crx_unpacks_with_its_key_written_into_the_manifest() {
        let key = b"der-public-key".to_vec();
        let zip = zip_of(&[
            ("manifest.json", MANIFEST.as_bytes()),
            ("ui/", b""),
            ("ui/p.html", b"<p>hi</p>"),
            ("_locales/en/messages.json", b"{}"),
        ]);
        let crx = crx_of(&key, Some(signed_id_of(&key)), &zip);
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("ext");
        let u = unpack(&crx, &dest).unwrap();
        assert_eq!(u.files, 3);
        assert!(u.key_added);
        assert_eq!(u.id.as_deref(), Some(id_from_key(&key).as_str()));
        assert_eq!(
            u.manifest.key.as_deref(),
            Some(base64_encode(&key).as_str())
        );
        assert_eq!(u.manifest.popup(), Some("p.html"));
        assert_eq!(
            std::fs::read(dest.join("ui").join("p.html")).unwrap(),
            b"<p>hi</p>"
        );
    }

    #[test]
    fn a_bare_zip_unpacks_and_takes_its_id_from_the_manifest_key() {
        let key = b"k2";
        let manifest = format!(
            r#"{{"manifest_version":3,"name":"t","version":"1","key":"{}"}}"#,
            base64_encode(key)
        );
        let zip = zip_of(&[("manifest.json", manifest.as_bytes())]);
        let dir = tempfile::tempdir().unwrap();
        let u = unpack(&zip, dir.path()).unwrap();
        assert!(!u.key_added);
        assert_eq!(u.id.as_deref(), Some(id_from_key(key).as_str()));
        let plain = zip_of(&[("manifest.json", MANIFEST.as_bytes())]);
        let d2 = tempfile::tempdir().unwrap();
        assert_eq!(unpack(&plain, d2.path()).unwrap().id, None);
    }

    #[test]
    fn entries_that_leave_the_folder_are_refused_and_nothing_is_left() {
        for bad in [
            "../evil.js",
            "a/../../evil.js",
            "/abs.js",
            "C:/x.js",
            "c:x.js",
            "a\\..\\x.js",
            "con.txt",
            "dir/NUL",
            "trailing.",
            "space ",
            "con .txt",
            "dir/NUL .js",
            "com0.js",
            "LPT0",
            "com\u{b9}.js",
            "lpt\u{b3}.txt",
            "a//b",
            "q?.js",
        ] {
            let zip = zip_of(&[("manifest.json", MANIFEST.as_bytes()), (bad, b"x")]);
            let dir = tempfile::tempdir().unwrap();
            let dest = dir.path().join("ext");
            let r = unpack(&zip, &dest);
            assert!(matches!(r, Err(CrxError::UnsafePath(_))), "{bad}: {r:?}");
            assert_eq!(std::fs::read_dir(&dest).unwrap().count(), 0, "{bad}");
            assert!(!dir.path().join("evil.js").exists());
        }
    }

    #[test]
    fn safe_names_map_to_relative_paths() {
        assert_eq!(
            safe_entry_path("a/b.js"),
            Some(PathBuf::from("a").join("b.js"))
        );
        assert_eq!(safe_entry_path("dir/"), Some(PathBuf::from("dir")));
        assert_eq!(
            safe_entry_path("console.js"),
            Some(PathBuf::from("console.js"))
        );
        assert_eq!(safe_entry_path("com10.js"), Some(PathBuf::from("com10.js")));
        assert_eq!(safe_entry_path("a con.js"), Some(PathBuf::from("a con.js")));
        assert_eq!(safe_entry_path(""), None);
    }

    #[test]
    fn an_entry_never_overwrites_a_file() {
        // A file already there (the zip writer refuses exact duplicate names, so it is made by hand): the
        // entry is refused and the file keeps its bytes. This does not depend on case folding.
        let zip = zip_of(&[("a.js", b"2")]);
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.js"), "1").unwrap();
        let r = extract(&zip, dir.path(), Limits::DEFAULT);
        assert!(
            matches!(&r, Err(CrxError::Io(e)) if e.starts_with("a.js:")),
            "{r:?}"
        );
        assert_eq!(
            std::fs::read_to_string(dir.path().join("a.js")).unwrap(),
            "1"
        );
    }

    #[cfg(windows)]
    #[test]
    fn names_windows_folds_together_never_overwrite() {
        // On Windows `A.JS` is the same file as `a.js`: the second entry is refused, the first kept.
        let zip = zip_of(&[("a.js", b"1"), ("A.JS", b"2")]);
        let dir = tempfile::tempdir().unwrap();
        let r = extract(&zip, dir.path(), Limits::DEFAULT);
        assert!(
            matches!(&r, Err(CrxError::Io(e)) if e.starts_with("A.JS:")),
            "{r:?}"
        );
        assert_eq!(
            std::fs::read_to_string(dir.path().join("a.js")).unwrap(),
            "1"
        );
    }

    #[test]
    fn a_symlink_entry_is_refused() {
        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let mut w = zip::ZipWriter::new(&mut buf);
            let opts = zip::write::SimpleFileOptions::default();
            w.start_file("manifest.json", opts).unwrap();
            w.write_all(MANIFEST.as_bytes()).unwrap();
            w.add_symlink("link.js", "../../outside.js", opts).unwrap();
            w.finish().unwrap();
        }
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("ext");
        let r = unpack(&buf.into_inner(), &dest);
        assert!(
            matches!(&r, Err(CrxError::Symlink(n)) if n == "link.js"),
            "{r:?}"
        );
        assert_eq!(std::fs::read_dir(&dest).unwrap().count(), 0);
    }

    #[test]
    fn archives_over_the_limits_are_refused() {
        let small = |entries, total, file| Limits {
            entries,
            total,
            file,
        };
        let zip = zip_of(&[("a.js", &[b'a'; 8]), ("b.js", &[b'b'; 8]), ("c.js", b"c")]);
        // Too many entries.
        let d = tempfile::tempdir().unwrap();
        assert!(matches!(
            extract(&zip, d.path(), small(2, 1000, 1000)),
            Err(CrxError::TooLarge)
        ));
        // Too many bytes together, though each file is under the file limit.
        let d = tempfile::tempdir().unwrap();
        assert!(matches!(
            extract(&zip, d.path(), small(10, 12, 1000)),
            Err(CrxError::TooLarge)
        ));
        // One file over the file limit.
        let d = tempfile::tempdir().unwrap();
        assert!(matches!(
            extract(&zip, d.path(), small(10, 1000, 7)),
            Err(CrxError::TooLarge)
        ));
        // Exactly at the limits is fine.
        let d = tempfile::tempdir().unwrap();
        assert_eq!(extract(&zip, d.path(), small(3, 17, 8)).unwrap(), 3);
        // A highly compressed entry is stopped at the limit, not read whole.
        let bomb = zip_of(&[("big.bin", &vec![0u8; 4 * 1024 * 1024])]);
        assert!(bomb.len() < 64 * 1024);
        let d = tempfile::tempdir().unwrap();
        assert!(matches!(
            extract(&bomb, d.path(), small(10, u64::MAX, 1024 * 1024)),
            Err(CrxError::TooLarge)
        ));
    }

    #[test]
    fn a_manifest_key_that_differs_from_the_header_is_refused() {
        let key = b"der-public-key".to_vec();
        let manifest = format!(
            r#"{{"manifest_version":3,"name":"t","version":"1","key":"{}"}}"#,
            base64_encode(b"another-key")
        );
        let zip = zip_of(&[("manifest.json", manifest.as_bytes())]);
        let crx = crx_of(&key, Some(signed_id_of(&key)), &zip);
        let dir = tempfile::tempdir().unwrap();
        assert!(matches!(
            unpack(&crx, dir.path()),
            Err(CrxError::IdMismatch)
        ));
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
        // The same key in the manifest is fine, and it is not written again.
        let same = format!(
            r#"{{"manifest_version":3,"name":"t","version":"1","key":"{}"}}"#,
            base64_encode(&key)
        );
        let zip = zip_of(&[("manifest.json", same.as_bytes())]);
        let crx = crx_of(&key, Some(signed_id_of(&key)), &zip);
        let d2 = tempfile::tempdir().unwrap();
        let u = unpack(&crx, d2.path()).unwrap();
        assert!(!u.key_added);
        assert_eq!(u.id.as_deref(), Some(id_from_key(&key).as_str()));
    }

    #[test]
    fn a_crx_manifest_with_comments_unpacks_and_a_huge_one_is_refused() {
        let key = b"der-public-key".to_vec();
        let commented = "{\n  // a comment\n  \"manifest_version\": 3, \"name\": \"t\", /* x */ \"version\": \"1\"\n}";
        let zip = zip_of(&[("manifest.json", commented.as_bytes())]);
        let crx = crx_of(&key, Some(signed_id_of(&key)), &zip);
        let dir = tempfile::tempdir().unwrap();
        let u = unpack(&crx, dir.path()).unwrap();
        assert!(u.key_added);
        // Over the manifest's 1 MiB limit: refused before it is read whole.
        let huge = format!("{{{}}}", " ".repeat(1024 * 1024 + 1));
        let zip = zip_of(&[("manifest.json", huge.as_bytes())]);
        let crx = crx_of(&key, Some(signed_id_of(&key)), &zip);
        let d2 = tempfile::tempdir().unwrap();
        assert!(matches!(
            unpack(&crx, d2.path()),
            Err(CrxError::Manifest(ManifestError::TooLarge))
        ));
    }

    #[test]
    fn a_package_without_a_valid_manifest_is_refused_and_cleared() {
        let zip = zip_of(&[("readme.txt", b"no manifest")]);
        let dir = tempfile::tempdir().unwrap();
        let r = unpack(&zip, dir.path());
        assert!(matches!(
            r,
            Err(CrxError::Manifest(ManifestError::Missing(_)))
        ));
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
        let v2 = zip_of(&[(
            "manifest.json",
            br#"{"manifest_version":2,"name":"t","version":"1"}"#,
        )]);
        let d2 = tempfile::tempdir().unwrap();
        assert!(matches!(
            unpack(&v2, d2.path()),
            Err(CrxError::Manifest(ManifestError::Version(2)))
        ));
    }

    #[test]
    fn a_target_with_files_is_refused() {
        let zip = zip_of(&[("manifest.json", MANIFEST.as_bytes())]);
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("keep.txt"), "mine").unwrap();
        assert!(matches!(
            unpack(&zip, dir.path()),
            Err(CrxError::TargetNotEmpty)
        ));
        assert_eq!(
            std::fs::read_to_string(dir.path().join("keep.txt")).unwrap(),
            "mine"
        );
    }

    #[test]
    fn a_corrupt_zip_body_is_an_error_not_a_panic() {
        let mut zip = zip_of(&[("manifest.json", MANIFEST.as_bytes())]);
        let n = zip.len();
        zip.truncate(n / 2);
        let dir = tempfile::tempdir().unwrap();
        assert!(matches!(unpack(&zip, dir.path()), Err(CrxError::Zip(_))));
        // A CRX whose body is not a zip at all.
        let crx = crx_of(b"k", None, b"garbage");
        assert!(matches!(unpack(&crx, dir.path()), Err(CrxError::Zip(_))));
    }
}
