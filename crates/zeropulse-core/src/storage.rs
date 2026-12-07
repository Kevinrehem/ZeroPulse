//! Local secure storage: Windows DPAPI data protection, Argon2id password
//! hashing/verification, and an in-memory brute-force rate limiter.

use std::time::{Duration, Instant};

use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use argon2::Argon2;
use rand_core::OsRng;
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
