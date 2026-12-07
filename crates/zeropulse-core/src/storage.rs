//! Local secure storage: Windows DPAPI data protection, Argon2id password
//! hashing/verification, and an in-memory brute-force rate limiter.

use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use argon2::Argon2;
use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{ChaCha20Poly1305, Nonce};
use hkdf::Hkdf;
use rand_core::{OsRng, RngCore};
use sha2::Sha256;
use thiserror::Error;
use zeroize::Zeroizing;

/// Errors returned by local secret storage and authentication helpers.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum StorageError {
    #[error("DPAPI protection failed (win32 error code {0})")]
    DpapiProtectFailed(u32),

    #[error("DPAPI unprotection failed (win32 error code {0})")]
    DpapiUnprotectFailed(u32),

    #[error("DPAPI is only supported on Windows")]
    UnsupportedPlatform,

    #[error("password hashing failed")]
    PasswordHashFailed,

    #[error("invalid password hash format")]
    InvalidPasswordHash,

    #[error("authentication rate-limited; retry after {retry_after:?}")]
    RateLimited { retry_after: Duration },

    #[error("local secret protection failed")]
    LocalProtectFailed,

    #[error("local secret unprotection failed")]
    LocalUnprotectFailed,

    #[error("local storage I/O error: {0}")]
    Io(String),
}

/// Protects sensitive bytes using the current Windows user/machine DPAPI context.
#[cfg(windows)]
pub fn dpapi_protect(plaintext: &[u8]) -> Result<Vec<u8>, StorageError> {
    use std::ptr;
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CryptProtectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };

    let input = CRYPT_INTEGER_BLOB {
        cbData: u32::try_from(plaintext.len()).map_err(|_| StorageError::DpapiProtectFailed(0))?,
        pbData: plaintext.as_ptr() as *mut u8,
    };
    let mut output = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: ptr::null_mut(),
    };

    // SAFETY: `input` points to valid `plaintext` bytes for the duration of the call,
    // and `output.pbData` is freed with `LocalFree` after copying.
    let ok = unsafe {
        CryptProtectData(
            &input,
            ptr::null(),
            ptr::null(),
            ptr::null_mut(),
            ptr::null_mut(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output,
        )
    };

    if ok == 0 {
        return Err(StorageError::DpapiProtectFailed(0));
    }

    let protected = unsafe {
        let slice = std::slice::from_raw_parts(output.pbData, output.cbData as usize);
        let vec = slice.to_vec();
        LocalFree(output.pbData as _);
        vec
    };

    Ok(protected)
}

/// Unprotects bytes previously encrypted with `dpapi_protect`.
#[cfg(windows)]
pub fn dpapi_unprotect(ciphertext: &[u8]) -> Result<Zeroizing<Vec<u8>>, StorageError> {
    use std::ptr;
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };

    let input = CRYPT_INTEGER_BLOB {
        cbData: u32::try_from(ciphertext.len())
            .map_err(|_| StorageError::DpapiUnprotectFailed(0))?,
        pbData: ciphertext.as_ptr() as *mut u8,
    };
    let mut output = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: ptr::null_mut(),
    };

    // SAFETY: `input` points to valid `ciphertext` bytes; `output.pbData` is zeroized and freed.
    let ok = unsafe {
        CryptUnprotectData(
            &input,
            ptr::null_mut(),
            ptr::null(),
            ptr::null_mut(),
            ptr::null_mut(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output,
        )
    };

    if ok == 0 {
        return Err(StorageError::DpapiUnprotectFailed(0));
    }

    let plaintext = unsafe {
        let slice = std::slice::from_raw_parts_mut(output.pbData, output.cbData as usize);
        let mut vec = Zeroizing::new(slice.to_vec());
        for b in slice.iter_mut() {
            std::ptr::write_volatile(b, 0);
        }
        LocalFree(output.pbData as _);
        let _ = &mut vec;
        vec
    };

    Ok(plaintext)
}

#[cfg(not(windows))]
pub fn dpapi_protect(_plaintext: &[u8]) -> Result<Vec<u8>, StorageError> {
    Err(StorageError::UnsupportedPlatform)
}

#[cfg(not(windows))]
pub fn dpapi_unprotect(_ciphertext: &[u8]) -> Result<Zeroizing<Vec<u8>>, StorageError> {
    Err(StorageError::UnsupportedPlatform)
}

const LOCAL_SECRET_MAGIC: &[u8; 4] = b"ZPLC";
const LOCAL_SECRET_NONCE_LEN: usize = 12;
const LOCAL_SECRET_INFO: &[u8] = b"zeropulse-local-secret-v1";

/// Writes sensitive bytes to `path`, creating parent directories and enforcing
/// `0600` permissions on Unix platforms.
pub fn write_secret_file(path: &Path, data: &[u8]) -> Result<(), StorageError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| StorageError::Io(e.to_string()))?;
    }

    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

        let mut file = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(path)
            .map_err(|e| StorageError::Io(e.to_string()))?;
        file.write_all(data)
            .map_err(|e| StorageError::Io(e.to_string()))?;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))
            .map_err(|e| StorageError::Io(e.to_string()))?;
    }

    #[cfg(not(unix))]
    {
        fs::write(path, data).map_err(|e| StorageError::Io(e.to_string()))?;
    }

    Ok(())
}

/// Encrypts `plaintext` with `ChaCha20-Poly1305` using a key derived via HKDF-SHA256
/// from `master_key` and optional machine-binding context.
pub fn protect_local_secret_with_key(
    plaintext: &[u8],
    master_key: &[u8; 32],
    machine_context: &[u8],
) -> Result<Vec<u8>, StorageError> {
    let hk = Hkdf::<Sha256>::new(Some(machine_context), master_key);
    let mut derived = Zeroizing::new([0u8; 32]);
    hk.expand(LOCAL_SECRET_INFO, &mut *derived)
        .map_err(|_| StorageError::LocalProtectFailed)?;

    let cipher =
        ChaCha20Poly1305::new_from_slice(&*derived).map_err(|_| StorageError::LocalProtectFailed)?;
    let mut nonce_bytes = [0u8; LOCAL_SECRET_NONCE_LEN];
    OsRng.fill_bytes(&mut nonce_bytes);
    let nonce = Nonce::from_slice(&nonce_bytes);

    let ciphertext = cipher
        .encrypt(nonce, plaintext)
        .map_err(|_| StorageError::LocalProtectFailed)?;

    let mut out = Vec::with_capacity(LOCAL_SECRET_MAGIC.len() + LOCAL_SECRET_NONCE_LEN + ciphertext.len());
    out.extend_from_slice(LOCAL_SECRET_MAGIC);
    out.extend_from_slice(&nonce_bytes);
    out.extend_from_slice(&ciphertext);
    Ok(out)
}

/// Decrypts bytes produced by `protect_local_secret_with_key`.
pub fn unprotect_local_secret_with_key(
    blob: &[u8],
    master_key: &[u8; 32],
    machine_context: &[u8],
) -> Result<Zeroizing<Vec<u8>>, StorageError> {
    let min_len = LOCAL_SECRET_MAGIC.len() + LOCAL_SECRET_NONCE_LEN + 16;
    if blob.len() < min_len || &blob[..LOCAL_SECRET_MAGIC.len()] != LOCAL_SECRET_MAGIC {
        return Err(StorageError::LocalUnprotectFailed);
    }

    let nonce_start = LOCAL_SECRET_MAGIC.len();
    let ct_start = nonce_start + LOCAL_SECRET_NONCE_LEN;
    let nonce = Nonce::from_slice(&blob[nonce_start..ct_start]);
    let ciphertext = &blob[ct_start..];

    let hk = Hkdf::<Sha256>::new(Some(machine_context), master_key);
    let mut derived = Zeroizing::new([0u8; 32]);
    hk.expand(LOCAL_SECRET_INFO, &mut *derived)
        .map_err(|_| StorageError::LocalUnprotectFailed)?;

    let cipher = ChaCha20Poly1305::new_from_slice(&*derived)
        .map_err(|_| StorageError::LocalUnprotectFailed)?;
    let plaintext = cipher
        .decrypt(nonce, ciphertext)
        .map_err(|_| StorageError::LocalUnprotectFailed)?;
    Ok(Zeroizing::new(plaintext))
}

#[cfg(not(windows))]
fn linux_master_key_path() -> std::path::PathBuf {
    if let Ok(xdg) = std::env::var("XDG_DATA_HOME") {
        if !xdg.is_empty() {
            return std::path::PathBuf::from(xdg).join("zeropulse").join("local.key");
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        if !home.is_empty() {
            return std::path::PathBuf::from(home)
                .join(".local")
                .join("share")
                .join("zeropulse")
                .join("local.key");
        }
    }
    std::env::temp_dir().join("zeropulse").join("local.key")
}

#[cfg(not(windows))]
fn load_or_create_linux_master_key() -> Result<Zeroizing<[u8; 32]>, StorageError> {
    let path = linux_master_key_path();
    if let Ok(bytes) = fs::read(&path) {
        if bytes.len() == 32 {
            let mut key = Zeroizing::new([0u8; 32]);
            key.copy_from_slice(&bytes);
            return Ok(key);
        }
    }

    let mut key = Zeroizing::new([0u8; 32]);
    OsRng.fill_bytes(&mut *key);
    write_secret_file(&path, &*key)?;
    Ok(key)
}

#[cfg(not(windows))]
fn read_machine_context() -> Vec<u8> {
    fs::read("/etc/machine-id")
        .or_else(|_| fs::read("/var/lib/dbus/machine-id"))
        .unwrap_or_default()
}

/// Protects sensitive bytes using the platform's native local secret backend:
/// DPAPI on Windows, and `ChaCha20-Poly1305` + HKDF-SHA256 (`0600` master key
/// bound to `/etc/machine-id`) on Linux/Unix.
pub fn protect_local_secret(plaintext: &[u8]) -> Result<Vec<u8>, StorageError> {
    #[cfg(windows)]
    {
        dpapi_protect(plaintext)
    }
    #[cfg(not(windows))]
    {
        let master_key = load_or_create_linux_master_key()?;
        let machine_ctx = read_machine_context();
        protect_local_secret_with_key(plaintext, &master_key, &machine_ctx)
    }
}

/// Unprotects bytes previously sealed with `protect_local_secret`.
pub fn unprotect_local_secret(ciphertext: &[u8]) -> Result<Zeroizing<Vec<u8>>, StorageError> {
    #[cfg(windows)]
    {
        dpapi_unprotect(ciphertext)
    }
    #[cfg(not(windows))]
    {
        let master_key = load_or_create_linux_master_key()?;
        let machine_ctx = read_machine_context();
        unprotect_local_secret_with_key(ciphertext, &master_key, &machine_ctx)
    }
}

/// Hashes an unattended-access password using Argon2id with a random salt.
pub fn hash_password(password: &str) -> Result<String, StorageError> {
    let salt = SaltString::generate(&mut OsRng);
    let argon2 = Argon2::default();
    argon2
        .hash_password(password.as_bytes(), &salt)
        .map(|h| h.to_string())
        .map_err(|_| StorageError::PasswordHashFailed)
}

/// Verifies a candidate password against an Argon2id PHC hash string.
pub fn verify_password(password: &str, phc_hash: &str) -> Result<bool, StorageError> {
    let parsed = PasswordHash::new(phc_hash).map_err(|_| StorageError::InvalidPasswordHash)?;
    Ok(Argon2::default()
        .verify_password(password.as_bytes(), &parsed)
        .is_ok())
}

/// In-memory brute-force rate limiter with exponential backoff after `max_attempts`.
#[derive(Debug, Clone)]
pub struct AuthRateLimiter {
    max_attempts: u32,
    base_backoff: Duration,
    max_backoff: Duration,
    consecutive_failures: u32,
    locked_until: Option<Instant>,
}

impl AuthRateLimiter {
    /// Creates a new rate limiter.
    pub const fn new(max_attempts: u32, base_backoff: Duration, max_backoff: Duration) -> Self {
        Self {
            max_attempts,
            base_backoff,
            max_backoff,
            consecutive_failures: 0,
            locked_until: None,
        }
    }

    /// Checks whether an authentication attempt is currently allowed.
    pub fn check_allowed(&mut self, now: Instant) -> Result<(), StorageError> {
        if let Some(until) = self.locked_until {
            if now < until {
                return Err(StorageError::RateLimited {
                    retry_after: until.duration_since(now),
                });
            }
            self.locked_until = None;
        }
        Ok(())
    }

    /// Records a failed authentication attempt, engaging backoff if threshold is reached.
    pub fn record_failure(&mut self, now: Instant) {
        self.consecutive_failures = self.consecutive_failures.saturating_add(1);
        if self.consecutive_failures >= self.max_attempts {
            let excess = self.consecutive_failures - self.max_attempts;
            let multiplier = 1u32.checked_shl(excess.min(10)).unwrap_or(1024);
            let backoff = self
                .base_backoff
                .saturating_mul(multiplier)
                .min(self.max_backoff);
            self.locked_until = Some(now + backoff);
        }
    }

    /// Resets failure counters after a successful authentication.
    pub fn record_success(&mut self) {
        self.consecutive_failures = 0;
        self.locked_until = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // TP-04: Hash e verificação de senha Argon2id + DPAPI round-trip
    #[test]
    fn tp04_argon2id_and_dpapi_round_trip() {
        let hash = hash_password("CorrectHorseBatteryStaple!").expect("hash");
        assert!(verify_password("CorrectHorseBatteryStaple!", &hash).expect("verify"));
        assert!(!verify_password("WrongPassword", &hash).expect("verify wrong"));

        #[cfg(windows)]
        {
            let secret = b"zeropulse-ed25519-seed-material";
            let protected = dpapi_protect(secret).expect("dpapi protect");
            assert_ne!(protected.as_slice(), secret);
            let restored = dpapi_unprotect(&protected).expect("dpapi unprotect");
            assert_eq!(restored.as_slice(), secret);
        }
    }

    // TE-05: Excesso de tentativas inválidas de senha
    #[test]
    fn te05_rate_limiter_blocks_excessive_attempts() {
        let mut limiter = AuthRateLimiter::new(
            3,
            Duration::from_secs(5),
            Duration::from_secs(60),
        );
        let t0 = Instant::now();

        assert_eq!(limiter.check_allowed(t0), Ok(()));
        limiter.record_failure(t0);
        assert_eq!(limiter.check_allowed(t0), Ok(()));
        limiter.record_failure(t0);
        assert_eq!(limiter.check_allowed(t0), Ok(()));

        // 3rd failure triggers lockout
        limiter.record_failure(t0);
        assert_eq!(
            limiter.check_allowed(t0 + Duration::from_secs(1)),
            Err(StorageError::RateLimited {
                retry_after: Duration::from_secs(4)
            })
        );

        // Allowed again after backoff expires
        assert_eq!(limiter.check_allowed(t0 + Duration::from_secs(5)), Ok(()));
        limiter.record_success();
        assert_eq!(limiter.consecutive_failures, 0);
    }
}
