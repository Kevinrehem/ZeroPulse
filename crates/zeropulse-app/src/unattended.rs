//! Unattended access authentication via Argon2id password and trusted `Ed25519` keys,
//! persisted with DPAPI and protected by `AuthRateLimiter`.

use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use zeropulse_core::storage::{
    hash_password, protect_local_secret, unprotect_local_secret, verify_password,
    write_secret_file, AuthRateLimiter, StorageError,
};
use zeropulse_core::{PermissionError, SessionPermissions};

#[derive(Debug, thiserror::Error)]
pub enum UnattendedError {
    #[error("unattended access is disabled")]
    Disabled,

    #[error("password cannot be empty")]
    EmptyPassword,

    #[error("invalid unattended credentials")]
    InvalidCredentials,

    #[error("untrusted Ed25519 peer key")]
    UntrustedKey,

    #[error("rate limited; retry after {retry_after:?}")]
    RateLimited { retry_after: Duration },

    #[error("storage/crypto error: {0}")]
    Storage(#[from] StorageError),

    #[error("permission error: {0}")]
    Permission(#[from] PermissionError),

    #[error("serialization error: {0}")]
    Serialization(#[from] serde_json::Error),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

/// Serializable unattended access configuration (protected at rest via DPAPI).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UnattendedConfig {
    pub enabled: bool,
    pub password_phc_hash: Option<String>,
    pub trusted_ed25519_keys: Vec<[u8; 32]>,
}

/// Authenticates unattended sessions with rate-limiting and DPAPI-backed persistence.
pub struct UnattendedAuthenticator {
    config: UnattendedConfig,
    rate_limiter: AuthRateLimiter,
}

impl Default for UnattendedAuthenticator {
    fn default() -> Self {
        Self::new(UnattendedConfig::default(), 5, Duration::from_secs(60))
    }
}

impl UnattendedAuthenticator {
    pub fn new(config: UnattendedConfig, max_attempts: u32, window: Duration) -> Self {
        Self {
            config,
            rate_limiter: AuthRateLimiter::new(max_attempts, window, window * 4),
        }
    }

    pub fn config(&self) -> &UnattendedConfig {
        &self.config
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        self.config.enabled = enabled;
    }

    /// Sets the unattended password by storing only its Argon2id PHC hash.
    pub fn set_password(&mut self, password: &str) -> Result<(), UnattendedError> {
        if password.is_empty() {
            return Err(UnattendedError::EmptyPassword);
        }
        let phc = hash_password(password)?;
        self.config.password_phc_hash = Some(phc);
        Ok(())
    }

    pub fn add_trusted_key(&mut self, public_key: [u8; 32]) {
        if !self.config.trusted_ed25519_keys.contains(&public_key) {
            self.config.trusted_ed25519_keys.push(public_key);
        }
    }

    pub fn remove_trusted_key(&mut self, public_key: &[u8; 32]) {
        self.config.trusted_ed25519_keys.retain(|k| k != public_key);
    }

    /// Authenticates an unattended peer using an Argon2id password with `AuthRateLimiter`.
    pub fn authenticate_password(
        &mut self,
        _peer_id: &str,
        password: &str,
        now: Instant,
    ) -> Result<SessionPermissions, UnattendedError> {
        if !self.config.enabled {
            return Err(UnattendedError::Disabled);
        }
        if let Err(StorageError::RateLimited { retry_after }) = self.rate_limiter.check_allowed(now)
        {
            return Err(UnattendedError::RateLimited { retry_after });
        }

        let Some(ref phc_hash) = self.config.password_phc_hash else {
            self.rate_limiter.record_failure(now);
            return Err(UnattendedError::InvalidCredentials);
        };

        if verify_password(password, phc_hash)? {
            self.rate_limiter.record_success();
            Ok(SessionPermissions::all())
        } else {
            self.rate_limiter.record_failure(now);
            Err(UnattendedError::InvalidCredentials)
        }
    }

    /// Authenticates an unattended peer using a pre-authorized `Ed25519` public key.
    pub fn authenticate_trusted_key(
        &self,
        verifying_key: &[u8; 32],
    ) -> Result<SessionPermissions, UnattendedError> {
        if !self.config.enabled {
            return Err(UnattendedError::Disabled);
        }
        if self.config.trusted_ed25519_keys.contains(verifying_key) {
            Ok(SessionPermissions::all())
        } else {
            Err(UnattendedError::UntrustedKey)
        }
    }

    /// Persists the configuration encrypted via the platform's local secret backend
    /// (DPAPI on Windows, `ChaCha20-Poly1305` + `0600` on Linux).
    pub fn save_dpapi(&self, path: &Path) -> Result<(), UnattendedError> {
        let json = serde_json::to_vec(&self.config)?;
        let protected = protect_local_secret(&json)?;
        write_secret_file(path, &protected)?;
        Ok(())
    }

    /// Loads encrypted configuration from disk, returning default if missing.
    pub fn load_dpapi(path: &Path) -> Result<Self, UnattendedError> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let ciphertext = fs::read(path)?;
        let plaintext = unprotect_local_secret(&ciphertext)?;
        let config: UnattendedConfig = serde_json::from_slice(&plaintext)?;
        Ok(Self::new(config, 5, Duration::from_secs(60)))
    }
}
