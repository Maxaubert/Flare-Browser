//! Windows data protection (DPAPI) and AES-256-GCM through the system's own calls (CNG), so no crypto crate is added.
//! Only what Chrome's "v10"/"v11" cookie values need: the profile key is unwrapped as the same Windows user.

use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::LocalFree;
use windows_sys::Win32::Security::Cryptography::{
    BCryptCloseAlgorithmProvider, BCryptDecrypt, BCryptDestroyKey, BCryptGenerateSymmetricKey,
    BCryptOpenAlgorithmProvider, BCryptSetProperty, CryptUnprotectData, BCRYPT_AES_ALGORITHM,
    BCRYPT_ALG_HANDLE, BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO, BCRYPT_CHAINING_MODE,
    BCRYPT_KEY_HANDLE, CRYPT_INTEGER_BLOB,
};

const TAG: usize = 16;
const NONCE: usize = 12;

/// Unwraps a DPAPI blob for the current user. None when Windows refuses (another user, a damaged blob).
pub fn unprotect(blob: &[u8]) -> Option<Vec<u8>> {
    let input = CRYPT_INTEGER_BLOB {
        cbData: u32::try_from(blob.len()).ok()?,
        pbData: blob.as_ptr().cast_mut(),
    };
    let mut out = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: null_mut(),
    };
    // SAFETY: `input` points at `blob` for the call; `out` receives a buffer Windows allocates, copied and freed below.
    let ok = unsafe { CryptUnprotectData(&input, null_mut(), null(), null(), null(), 0, &mut out) };
    if ok == 0 || out.pbData.is_null() {
        return None;
    }
    // SAFETY: Windows filled `out` with `cbData` readable bytes; they are copied, then the buffer is released.
    let v = unsafe { std::slice::from_raw_parts(out.pbData, out.cbData as usize) }.to_vec();
    // SAFETY: `pbData` came from the system allocator that CryptUnprotectData documents LocalFree for.
    unsafe { LocalFree(out.pbData.cast()) };
    Some(v)
}

/// An AES-256-GCM key, ready to open many values.
pub struct Gcm {
    alg: BCRYPT_ALG_HANDLE,
    key: BCRYPT_KEY_HANDLE,
}

impl Gcm {
    pub fn new(key: &[u8]) -> Option<Gcm> {
        if key.len() != 32 {
            return None;
        }
        let mut alg: BCRYPT_ALG_HANDLE = null_mut();
        // SAFETY: plain CNG calls with valid out pointers; every failure path closes what was opened.
        unsafe {
            if BCryptOpenAlgorithmProvider(&mut alg, BCRYPT_AES_ALGORITHM, null(), 0) != 0 {
                return None;
            }
            let mode: Vec<u8> = "ChainingModeGCM\0"
                .encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect();
            if BCryptSetProperty(
                alg,
                BCRYPT_CHAINING_MODE,
                mode.as_ptr(),
                mode.len() as u32,
                0,
            ) != 0
            {
                BCryptCloseAlgorithmProvider(alg, 0);
                return None;
            }
            let mut k: BCRYPT_KEY_HANDLE = null_mut();
            if BCryptGenerateSymmetricKey(alg, &mut k, null_mut(), 0, key.as_ptr(), 32, 0) != 0 {
                BCryptCloseAlgorithmProvider(alg, 0);
                return None;
            }
            Some(Gcm { alg, key: k })
        }
    }

    /// Opens `nonce(12) || ciphertext || tag(16)` (Chrome's layout after its 3 byte prefix). None on a bad tag.
    pub fn open(&self, sealed: &[u8]) -> Option<Vec<u8>> {
        if sealed.len() < NONCE + TAG {
            return None;
        }
        let (nonce, rest) = sealed.split_at(NONCE);
        let (ct, tag) = rest.split_at(rest.len() - TAG);
        let mut info = BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO {
            cbSize: size_of::<BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO>() as u32,
            dwInfoVersion: 1,
            pbNonce: nonce.as_ptr().cast_mut(),
            cbNonce: NONCE as u32,
            pbAuthData: null_mut(),
            cbAuthData: 0,
            pbTag: tag.as_ptr().cast_mut(),
            cbTag: TAG as u32,
            pbMacContext: null_mut(),
            cbMacContext: 0,
            cbAAD: 0,
            cbData: 0,
            dwFlags: 0,
        };
        let mut out = vec![0u8; ct.len()];
        let mut n = 0u32;
        // SAFETY: every pointer in `info` and the buffers live across the call; `out` is as long as `ct`.
        let st = unsafe {
            BCryptDecrypt(
                self.key,
                ct.as_ptr(),
                ct.len() as u32,
                (&raw mut info).cast(),
                null_mut(),
                0,
                out.as_mut_ptr(),
                out.len() as u32,
                &mut n,
                0,
            )
        };
        if st != 0 {
            return None;
        }
        out.truncate(n as usize);
        Some(out)
    }
}

impl Drop for Gcm {
    fn drop(&mut self) {
        // SAFETY: both handles were made in `new` and are released once.
        unsafe {
            BCryptDestroyKey(self.key);
            BCryptCloseAlgorithmProvider(self.alg, 0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::Security::Cryptography::CryptProtectData;

    fn hex(s: &str) -> Vec<u8> {
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
            .collect()
    }

    #[test]
    fn gcm_opens_the_published_test_vector() {
        // McGrew and Viega, test case 14: AES-256, zero key, zero nonce, 16 zero bytes of plaintext.
        let g = Gcm::new(&[0u8; 32]).unwrap();
        let mut sealed = vec![0u8; 12];
        sealed.extend(hex("cea7403d4d606b6e074ec5d3baf39d18"));
        sealed.extend(hex("d0d1c8a799996bf0265b98b5d48ab919"));
        assert_eq!(g.open(&sealed).unwrap(), vec![0u8; 16]);
        let n = sealed.len();
        sealed[n - 1] ^= 1;
        assert!(g.open(&sealed).is_none(), "a changed tag is refused");
        assert!(g.open(&[0u8; 10]).is_none());
        assert!(Gcm::new(&[0u8; 16]).is_none());
    }

    #[test]
    fn dpapi_round_trip_for_this_user() {
        let secret = b"not a real key, a test string";
        let input = CRYPT_INTEGER_BLOB {
            cbData: secret.len() as u32,
            pbData: secret.as_ptr().cast_mut(),
        };
        let mut out = CRYPT_INTEGER_BLOB {
            cbData: 0,
            pbData: null_mut(),
        };
        // SAFETY: valid in and out blobs; the output buffer is copied and freed.
        let (blob, ok) = unsafe {
            let ok = CryptProtectData(&input, null(), null(), null(), null(), 0, &mut out);
            let v = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
            LocalFree(out.pbData.cast());
            (v, ok)
        };
        assert_ne!(ok, 0);
        assert_eq!(unprotect(&blob).unwrap(), secret);
        assert!(unprotect(b"garbage").is_none());
    }
}
