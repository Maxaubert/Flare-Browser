//! The signature check of a CRX3 file, as Chromium's `crx_verifier.cc` does it:
//!
//! - Every proof in the header must verify: its public key (DER, SubjectPublicKeyInfo) and signature over the
//!   bytes `"CRX3 SignedData\0"`, the length of `signed_header_data` (4 bytes, little-endian), the
//!   `signed_header_data` itself, then the whole zip body. RSA proofs are PKCS #1 v1.5 over SHA-256; ECDSA
//!   proofs are P-256 over SHA-256 with a DER signature.
//! - One of the verified keys must hash to the signed id (`crx_id` in `signed_header_data`): that key is the
//!   extension's own, and the id is the one the engine gives it.
//!
//! The cryptography is Windows' own (CNG, through `bcrypt.dll` and `crypt32.dll`), so no crypto crate is added.
//! A file with no proof at all is refused: only a bare zip is installed unsigned, and the install prompt says so.

use sha2::{Digest, Sha256};

use crate::crx::{CrxError, CrxHeader, Proof, split};

/// The context string every CRX3 signature starts with, its closing NUL included.
pub const SIGNATURE_CONTEXT: &[u8] = b"CRX3 SignedData\0";

/// Why a CRX's signatures were refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VerifyError {
    /// Not a CRX3 file (a bare zip has no signature).
    NotCrx,
    /// The header has no proof at all.
    NoProof,
    /// The header has no signed id.
    NoId,
    /// A proof's key could not be read.
    BadKey,
    /// A proof's signature does not match the file.
    BadSignature,
    /// No verified key hashes to the signed id.
    IdNotProven,
    /// This system has no signature check (not Windows).
    Unsupported,
}

impl std::fmt::Display for VerifyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let text = match self {
            VerifyError::NotCrx => "not a CRX3 file",
            VerifyError::NoProof => "the CRX has no signature",
            VerifyError::NoId => "the CRX has no signed id",
            VerifyError::BadKey => "a CRX signature's key cannot be read",
            VerifyError::BadSignature => {
                "a CRX signature does not match the file (changed or damaged)"
            }
            VerifyError::IdNotProven => "no CRX signature proves the extension's id",
            VerifyError::Unsupported => "CRX signatures cannot be checked on this system",
        };
        f.write_str(text)
    }
}

impl std::error::Error for VerifyError {}

impl From<VerifyError> for CrxError {
    fn from(e: VerifyError) -> Self {
        CrxError::Signature(e.to_string())
    }
}

/// The SHA-256 of what every proof of the CRX signs.
pub fn signed_digest(signed_data: &[u8], zip: &[u8]) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(SIGNATURE_CONTEXT);
    h.update((signed_data.len() as u32).to_le_bytes());
    h.update(signed_data);
    h.update(zip);
    h.finalize().into()
}

/// Checks every signature of the CRX3 file `bytes`; the answer is the proven id (32 letters `a` to `p`).
pub fn verify(bytes: &[u8]) -> Result<String, VerifyError> {
    let package = split(bytes).map_err(|_| VerifyError::NotCrx)?;
    let header = package.header.ok_or(VerifyError::NotCrx)?;
    verify_header(&header, package.zip)
}

/// As [`verify`], for a header and zip body already split.
pub fn verify_header(header: &CrxHeader, zip: &[u8]) -> Result<String, VerifyError> {
    if header.rsa.is_empty() && header.ecdsa.is_empty() {
        return Err(VerifyError::NoProof);
    }
    let id = header
        .crx_id
        .map(|b| crate::crx::id_from_bytes(&b))
        .ok_or(VerifyError::NoId)?;
    let digest = signed_digest(&header.signed_data, zip);
    let mut proven = false;
    for (proof, rsa) in header
        .rsa
        .iter()
        .map(|p| (p, true))
        .chain(header.ecdsa.iter().map(|p| (p, false)))
    {
        check(proof, rsa, &digest)?;
        if crate::crx::id_from_key(&proof.public_key) == id {
            proven = true;
        }
    }
    if !proven {
        return Err(VerifyError::IdNotProven);
    }
    Ok(id)
}

/// Turns a DER ECDSA signature (`SEQUENCE { INTEGER r, INTEGER s }`) into the 64 bytes `r || s` CNG takes.
pub fn ecdsa_raw(der: &[u8]) -> Option<[u8; 64]> {
    fn len(b: &[u8], at: &mut usize) -> Option<usize> {
        let first = *b.get(*at)?;
        *at += 1;
        if first < 0x80 {
            return Some(usize::from(first));
        }
        let n = usize::from(first & 0x7f);
        if n == 0 || n > 2 {
            return None;
        }
        let mut v = 0usize;
        for _ in 0..n {
            v = (v << 8) | usize::from(*b.get(*at)?);
            *at += 1;
        }
        Some(v)
    }
    fn int(b: &[u8], at: &mut usize, out: &mut [u8]) -> Option<()> {
        if *b.get(*at)? != 0x02 {
            return None;
        }
        *at += 1;
        let n = len(b, at)?;
        let v = b.get(*at..*at + n)?;
        *at += n;
        let v = match v {
            [0, rest @ ..] => rest,
            v => v,
        };
        if v.len() > out.len() {
            return None;
        }
        let start = out.len() - v.len();
        out[start..].copy_from_slice(v);
        Some(())
    }
    let mut at = 0;
    if *der.first()? != 0x30 {
        return None;
    }
    at += 1;
    let n = len(der, &mut at)?;
    if at + n != der.len() {
        return None;
    }
    let mut raw = [0u8; 64];
    int(der, &mut at, &mut raw[..32])?;
    int(der, &mut at, &mut raw[32..])?;
    (at == der.len()).then_some(raw)
}

#[cfg(windows)]
fn check(proof: &Proof, rsa: bool, digest: &[u8; 32]) -> Result<(), VerifyError> {
    cng::verify(&proof.public_key, &proof.signature, rsa, digest)
}

#[cfg(not(windows))]
fn check(_proof: &Proof, _rsa: bool, _digest: &[u8; 32]) -> Result<(), VerifyError> {
    Err(VerifyError::Unsupported)
}

#[cfg(windows)]
mod cng {
    use super::{VerifyError, ecdsa_raw};
    use windows_sys::Win32::Security::Cryptography::{
        BCRYPT_KEY_HANDLE, BCRYPT_PAD_PKCS1, BCRYPT_PKCS1_PADDING_INFO, BCRYPT_SHA256_ALGORITHM,
        BCryptDestroyKey, BCryptVerifySignature, CERT_PUBLIC_KEY_INFO,
        CRYPT_OID_INFO_PUBKEY_SIGN_KEY_FLAG, CryptDecodeObjectEx, CryptImportPublicKeyInfoEx2,
        X509_ASN_ENCODING, X509_PUBLIC_KEY_INFO,
    };

    /// A CNG key, destroyed when dropped.
    pub(super) struct Key(pub(super) BCRYPT_KEY_HANDLE);

    impl Drop for Key {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: the handle came from CNG and is destroyed once.
                unsafe { BCryptDestroyKey(self.0) };
            }
        }
    }

    /// Imports a DER SubjectPublicKeyInfo (RSA or EC) as a CNG key for signature checks.
    pub(super) fn import(der: &[u8]) -> Result<Key, VerifyError> {
        let len = u32::try_from(der.len()).map_err(|_| VerifyError::BadKey)?;
        let mut size = 0u32;
        // SAFETY: a size query: `der` is valid for `len` bytes and the output pointer is null.
        let ok = unsafe {
            CryptDecodeObjectEx(
                X509_ASN_ENCODING,
                X509_PUBLIC_KEY_INFO,
                der.as_ptr(),
                len,
                0,
                std::ptr::null(),
                std::ptr::null_mut(),
                &mut size,
            )
        };
        if ok == 0 || size == 0 || size > 64 * 1024 {
            return Err(VerifyError::BadKey);
        }
        // u64s, so the structure the call writes at the buffer's start is aligned.
        let mut buf = vec![0u64; (size as usize).div_ceil(8)];
        // SAFETY: `buf` holds at least `size` bytes; `der` as above.
        let ok = unsafe {
            CryptDecodeObjectEx(
                X509_ASN_ENCODING,
                X509_PUBLIC_KEY_INFO,
                der.as_ptr(),
                len,
                0,
                std::ptr::null(),
                buf.as_mut_ptr().cast(),
                &mut size,
            )
        };
        if ok == 0 {
            return Err(VerifyError::BadKey);
        }
        let info = buf.as_ptr().cast::<CERT_PUBLIC_KEY_INFO>();
        let mut key: BCRYPT_KEY_HANDLE = std::ptr::null_mut();
        // SAFETY: `info` points at the decoded structure inside `buf`, which outlives the call.
        let ok = unsafe {
            CryptImportPublicKeyInfoEx2(
                X509_ASN_ENCODING,
                info,
                CRYPT_OID_INFO_PUBKEY_SIGN_KEY_FLAG,
                std::ptr::null(),
                &mut key,
            )
        };
        if ok == 0 || key.is_null() {
            return Err(VerifyError::BadKey);
        }
        Ok(Key(key))
    }

    pub(super) fn verify(
        der: &[u8],
        signature: &[u8],
        rsa: bool,
        digest: &[u8; 32],
    ) -> Result<(), VerifyError> {
        let key = import(der)?;
        let raw;
        let (sig, padding, flags): (&[u8], *const core::ffi::c_void, u32) = if rsa {
            (signature, std::ptr::null(), BCRYPT_PAD_PKCS1)
        } else {
            raw = ecdsa_raw(signature).ok_or(VerifyError::BadSignature)?;
            (&raw, std::ptr::null(), 0)
        };
        let pad = BCRYPT_PKCS1_PADDING_INFO {
            pszAlgId: BCRYPT_SHA256_ALGORITHM,
        };
        let padding = if rsa {
            std::ptr::from_ref(&pad).cast()
        } else {
            padding
        };
        let sig_len = u32::try_from(sig.len()).map_err(|_| VerifyError::BadSignature)?;
        // SAFETY: `key` is a live CNG key; the digest and signature are valid for their lengths; `pad`
        // outlives the call.
        let status = unsafe {
            BCryptVerifySignature(
                key.0,
                padding,
                digest.as_ptr(),
                32,
                sig.as_ptr(),
                sig_len,
                flags,
            )
        };
        if status == 0 {
            Ok(())
        } else {
            Err(VerifyError::BadSignature)
        }
    }
}

/// Signing, for tests and the e2e only (`test-sign` feature): a fresh RSA or ECDSA P-256 key in CNG, and a CRX3
/// file of a zip signed with it, laid out as the store's are.
#[cfg(all(windows, any(test, feature = "test-sign")))]
pub mod sign {
    use super::signed_digest;
    use windows_sys::Win32::Security::Cryptography::{
        BCRYPT_ALG_HANDLE, BCRYPT_ECDSA_P256_ALGORITHM, BCRYPT_KEY_HANDLE, BCRYPT_PAD_PKCS1,
        BCRYPT_PKCS1_PADDING_INFO, BCRYPT_RSA_ALGORITHM, BCRYPT_SHA256_ALGORITHM,
        BCryptCloseAlgorithmProvider, BCryptDestroyKey, BCryptFinalizeKeyPair,
        BCryptGenerateKeyPair, BCryptOpenAlgorithmProvider, BCryptSignHash, CERT_PUBLIC_KEY_INFO,
        CryptEncodeObjectEx, CryptExportPublicKeyInfoFromBCryptKeyHandle, X509_ASN_ENCODING,
        X509_PUBLIC_KEY_INFO, szOID_ECC_PUBLIC_KEY, szOID_RSA_RSA,
    };

    /// An RSA 2048 or ECDSA P-256 key pair made for one test run; never saved.
    pub struct TestKey {
        key: BCRYPT_KEY_HANDLE,
        alg: BCRYPT_ALG_HANDLE,
        ecdsa: bool,
        /// The public key, DER SubjectPublicKeyInfo.
        pub public_der: Vec<u8>,
    }

    impl Drop for TestKey {
        fn drop(&mut self) {
            // SAFETY: both handles came from CNG and are let go once.
            unsafe {
                BCryptDestroyKey(self.key);
                BCryptCloseAlgorithmProvider(self.alg, 0);
            }
        }
    }

    impl TestKey {
        /// An RSA 2048 key.
        pub fn new() -> Result<Self, String> {
            Self::make(false)
        }

        /// An ECDSA P-256 key.
        pub fn new_ecdsa() -> Result<Self, String> {
            Self::make(true)
        }

        fn make(ecdsa: bool) -> Result<Self, String> {
            let (name, bits) = if ecdsa {
                (BCRYPT_ECDSA_P256_ALGORITHM, 256)
            } else {
                (BCRYPT_RSA_ALGORITHM, 2048)
            };
            let mut alg: BCRYPT_ALG_HANDLE = std::ptr::null_mut();
            let mut key: BCRYPT_KEY_HANDLE = std::ptr::null_mut();
            // SAFETY: plain CNG calls with valid out pointers.
            unsafe {
                if BCryptOpenAlgorithmProvider(&mut alg, name, std::ptr::null(), 0) != 0 {
                    return Err("no key provider".into());
                }
                if BCryptGenerateKeyPair(alg, &mut key, bits, 0) != 0
                    || BCryptFinalizeKeyPair(key, 0) != 0
                {
                    BCryptCloseAlgorithmProvider(alg, 0);
                    return Err("no key".into());
                }
            }
            let mut me = Self {
                key,
                alg,
                ecdsa,
                public_der: Vec::new(),
            };
            me.public_der = me.export()?;
            Ok(me)
        }

        fn export(&self) -> Result<Vec<u8>, String> {
            let oid = if self.ecdsa {
                szOID_ECC_PUBLIC_KEY
            } else {
                szOID_RSA_RSA
            };
            let mut size = 0u32;
            // SAFETY: a size query, then a fill of a buffer of that size (u64s for alignment).
            unsafe {
                CryptExportPublicKeyInfoFromBCryptKeyHandle(
                    self.key,
                    X509_ASN_ENCODING,
                    oid,
                    0,
                    std::ptr::null(),
                    std::ptr::null_mut(),
                    &mut size,
                );
                let mut info = vec![0u64; (size as usize).div_ceil(8)];
                if CryptExportPublicKeyInfoFromBCryptKeyHandle(
                    self.key,
                    X509_ASN_ENCODING,
                    oid,
                    0,
                    std::ptr::null(),
                    info.as_mut_ptr().cast::<CERT_PUBLIC_KEY_INFO>(),
                    &mut size,
                ) == 0
                {
                    return Err("the public key could not be exported".into());
                }
                let mut der_len = 0u32;
                CryptEncodeObjectEx(
                    X509_ASN_ENCODING,
                    X509_PUBLIC_KEY_INFO,
                    info.as_ptr().cast(),
                    0,
                    std::ptr::null(),
                    std::ptr::null_mut(),
                    &mut der_len,
                );
                let mut der = vec![0u8; der_len as usize];
                if CryptEncodeObjectEx(
                    X509_ASN_ENCODING,
                    X509_PUBLIC_KEY_INFO,
                    info.as_ptr().cast(),
                    0,
                    std::ptr::null(),
                    der.as_mut_ptr().cast(),
                    &mut der_len,
                ) == 0
                {
                    return Err("the public key could not be encoded".into());
                }
                der.truncate(der_len as usize);
                Ok(der)
            }
        }

        /// A signature of a SHA-256 digest, as a CRX holds it: RSA PKCS #1 v1.5, or ECDSA in DER.
        pub fn sign(&self, digest: &[u8; 32]) -> Result<Vec<u8>, String> {
            let pad = BCRYPT_PKCS1_PADDING_INFO {
                pszAlgId: BCRYPT_SHA256_ALGORITHM,
            };
            let (padding, flags): (*const core::ffi::c_void, u32) = if self.ecdsa {
                (std::ptr::null(), 0)
            } else {
                (std::ptr::from_ref(&pad).cast(), BCRYPT_PAD_PKCS1)
            };
            let mut out = vec![0u8; 512];
            let mut n = 0u32;
            // SAFETY: `out` is 512 bytes (enough for RSA 2048 and P-256); `pad` outlives the call.
            let st = unsafe {
                BCryptSignHash(
                    self.key,
                    padding,
                    digest.as_ptr(),
                    32,
                    out.as_mut_ptr(),
                    out.len() as u32,
                    &mut n,
                    flags,
                )
            };
            if st != 0 {
                return Err(format!("the signature failed: {st:#x}"));
            }
            out.truncate(n as usize);
            if self.ecdsa {
                return Ok(ecdsa_der(&out));
            }
            Ok(out)
        }
    }

    /// CNG's ECDSA signature (`r || s`, 32 bytes each) as DER: `SEQUENCE { INTEGER r, INTEGER s }`.
    pub fn ecdsa_der(raw: &[u8]) -> Vec<u8> {
        let int = |x: &[u8]| {
            let mut v: Vec<u8> = x.iter().copied().skip_while(|b| *b == 0).collect();
            if v.first().is_none_or(|b| b & 0x80 != 0) {
                v.insert(0, 0);
            }
            let mut out = vec![0x02, v.len() as u8];
            out.extend(v);
            out
        };
        let (r, s) = raw.split_at(raw.len() / 2);
        let mut body = int(r);
        body.extend(int(s));
        let mut out = vec![0x30, body.len() as u8];
        out.extend(body);
        out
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

    fn field(number: u64, data: &[u8], out: &mut Vec<u8>) {
        varint((number << 3) | 2, out);
        varint(data.len() as u64, out);
        out.extend_from_slice(data);
    }

    /// A CRX3 file of `zip`, signed with `key`, whose signed id is the key's.
    pub fn crx(zip: &[u8], key: &TestKey) -> Result<Vec<u8>, String> {
        crx_with(zip, key, &[key])
    }

    /// A CRX3 file of `zip` whose signed id is `id_key`'s, with a proof from each of `keys` (RSA ones in the
    /// RSA field, ECDSA ones in the ECDSA field).
    pub fn crx_with(zip: &[u8], id_key: &TestKey, keys: &[&TestKey]) -> Result<Vec<u8>, String> {
        let id = crate::crx::id_from_key(&id_key.public_der);
        let mut id_bytes = [0u8; 16];
        for (i, pair) in id.as_bytes().chunks(2).enumerate() {
            id_bytes[i] = ((pair[0] - b'a') << 4) | (pair[1] - b'a');
        }
        let mut signed = Vec::new();
        field(1, &id_bytes, &mut signed);
        let digest = signed_digest(&signed, zip);
        let mut header = Vec::new();
        for key in keys {
            let sig = key.sign(&digest)?;
            let mut proof = Vec::new();
            field(1, &key.public_der, &mut proof);
            field(2, &sig, &mut proof);
            field(if key.ecdsa { 3 } else { 2 }, &proof, &mut header);
        }
        field(10000, &signed, &mut header);
        let mut out = Vec::new();
        out.extend_from_slice(crate::crx::CRX_MAGIC);
        out.extend_from_slice(&3u32.to_le_bytes());
        out.extend_from_slice(&(header.len() as u32).to_le_bytes());
        out.extend_from_slice(&header);
        out.extend_from_slice(zip);
        Ok(out)
    }

    /// A zip of `files` (name, bytes), deflated, for a test package.
    pub fn zip(files: &[(&str, &[u8])]) -> Result<Vec<u8>, String> {
        use std::io::Write;
        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let mut w = zip::ZipWriter::new(&mut buf);
            let opts = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated);
            for (name, data) in files {
                w.start_file(*name, opts).map_err(|e| e.to_string())?;
                w.write_all(data).map_err(|e| e.to_string())?;
            }
            w.finish().map_err(|e| e.to_string())?;
        }
        Ok(buf.into_inner())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_der_ecdsa_signature_becomes_r_and_s() {
        // r with a leading zero (high bit set), s short.
        let mut der = vec![0x30, 0, 0x02, 33, 0];
        der.extend([0x80; 32]);
        der.extend([0x02, 2, 0x12, 0x34]);
        der[1] = (der.len() - 2) as u8;
        let raw = ecdsa_raw(&der).unwrap();
        assert_eq!(&raw[..32], &[0x80; 32]);
        assert_eq!(&raw[32..62], &[0; 30]);
        assert_eq!(&raw[62..], &[0x12, 0x34]);
        assert!(ecdsa_raw(&der[..der.len() - 1]).is_none());
        assert!(ecdsa_raw(&[0x31, 0]).is_none());
        let mut long = der.clone();
        long.push(0);
        assert!(ecdsa_raw(&long).is_none());
    }

    #[test]
    fn the_signed_bytes_start_with_the_context_and_the_length() {
        let a = signed_digest(b"ab", b"zip");
        let mut h = Sha256::new();
        h.update(b"CRX3 SignedData\0\x02\x00\x00\x00abzip");
        assert_eq!(a, <[u8; 32]>::from(h.finalize()));
    }

    /// By hand only: `FB_REAL_CRX=<a store CRX> cargo test -p fb-ext -- --ignored real_store_crx`. A real store
    /// file must verify to its own id, and fail with one byte of its body changed. Never committed.
    #[test]
    #[ignore = "needs a real CRX given by hand"]
    fn real_store_crx() {
        let path = std::env::var("FB_REAL_CRX").expect("FB_REAL_CRX");
        let bytes = crate::install::read_package(std::path::Path::new(&path), 300 << 20).unwrap();
        let p = split(&bytes).unwrap();
        let h = p.header.as_ref().unwrap();
        println!(
            "{} RSA and {} ECDSA proofs, signed id {:?}",
            h.rsa.len(),
            h.ecdsa.len(),
            h.id()
        );
        let id = verify(&bytes).unwrap();
        assert_eq!(Some(id.clone()), h.id());
        println!("verified as {id}");
        let mut bad = bytes.clone();
        let n = bad.len() - 100;
        bad[n] ^= 1;
        assert_eq!(verify(&bad), Err(VerifyError::BadSignature));
    }

    #[cfg(windows)]
    #[test]
    fn a_signed_crx_verifies_and_any_change_is_refused() {
        let key = sign::TestKey::new().unwrap();
        let zip = b"PK\x03\x04 not a real zip, signatures do not care".to_vec();
        let crx = sign::crx(&zip, &key).unwrap();
        let id = verify(&crx).unwrap();
        assert_eq!(id, crate::crx::id_from_key(&key.public_der));
        // One byte of the body changed.
        let mut bad = crx.clone();
        let last = bad.len() - 1;
        bad[last] ^= 1;
        assert_eq!(verify(&bad), Err(VerifyError::BadSignature));
        // A zip has no signature.
        assert_eq!(verify(&zip), Err(VerifyError::NotCrx));
        // Another key's signature over the same id does not prove it.
        let other = sign::TestKey::new().unwrap();
        let p = split(&crx).unwrap();
        let mut h = p.header.unwrap();
        h.rsa[0] = Proof {
            public_key: other.public_der.clone(),
            signature: other.sign(&signed_digest(&h.signed_data, p.zip)).unwrap(),
        };
        assert_eq!(verify_header(&h, p.zip), Err(VerifyError::IdNotProven));
        h.rsa.clear();
        assert_eq!(verify_header(&h, p.zip), Err(VerifyError::NoProof));
        // A key that is not a key.
        h.rsa.push(Proof {
            public_key: vec![1, 2, 3],
            signature: vec![0; 256],
        });
        assert_eq!(verify_header(&h, p.zip), Err(VerifyError::BadKey));
    }

    #[cfg(windows)]
    #[test]
    fn an_ecdsa_proof_verifies_beside_an_rsa_one_and_alone() {
        let rsa = sign::TestKey::new().unwrap();
        let ec = sign::TestKey::new_ecdsa().unwrap();
        let zip = b"PK\x03\x04 body".to_vec();
        // RSA proves the id, ECDSA is a second proof (the store's layout).
        let both = sign::crx_with(&zip, &rsa, &[&rsa, &ec]).unwrap();
        let h = split(&both).unwrap().header.unwrap();
        assert_eq!((h.rsa.len(), h.ecdsa.len()), (1, 1));
        assert_eq!(
            verify(&both).unwrap(),
            crate::crx::id_from_key(&rsa.public_der)
        );
        // An ECDSA key alone proves its own id.
        let alone = sign::crx_with(&zip, &ec, &[&ec]).unwrap();
        assert_eq!(
            verify(&alone).unwrap(),
            crate::crx::id_from_key(&ec.public_der)
        );
        // A flipped bit in the ECDSA signature fails the whole file, even with a good RSA proof.
        let p = split(&both).unwrap();
        let mut h = p.header.unwrap();
        let sig = &mut h.ecdsa[0].signature;
        let last = sig.len() - 1;
        sig[last] ^= 1;
        assert_eq!(verify_header(&h, p.zip), Err(VerifyError::BadSignature));
        // A changed body fails the ECDSA-only file.
        let mut bad = alone.clone();
        let end = bad.len() - 1;
        bad[end] ^= 1;
        assert_eq!(verify(&bad), Err(VerifyError::BadSignature));
        // The DER the signer writes is what the check reads back.
        let raw = [[0x80u8; 32], [0x01u8; 32]].concat();
        let der = sign::ecdsa_der(&raw);
        assert_eq!(ecdsa_raw(&der).unwrap().to_vec(), raw);
    }
}
