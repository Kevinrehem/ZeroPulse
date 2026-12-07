//! End-to-end encryption (E2EE): Ed25519 device identity, authenticated X25519
//! ephemeral handshake, HKDF-SHA256 key derivation, and ChaCha20-Poly1305 AEAD
//! with monotonic anti-replay nonce enforcement.

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{ChaCha20Poly1305, Nonce};
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use hkdf::Hkdf;
use rand_core::{OsRng, RngCore};
use sha2::{Digest, Sha256};
use thiserror::Error;
use x25519_dalek::{PublicKey as X25519PublicKey, StaticSecret};
use zeroize::{Zeroize, Zeroizing};

const HANDSHAKE_DOMAIN: &[u8] = b"zeropulse-handshake-v1";
const INFO_INIT_TO_RESP: &[u8] = b"zeropulse-e2ee-v1-init-to-resp";
const INFO_RESP_TO_INIT: &[u8] = b"zeropulse-e2ee-v1-resp-to-init";
const AEAD_TAG_LEN: usize = 16;
const NONCE_PREFIX_LEN: usize = 8;

/// Cryptographic and handshake errors.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum CryptoError {
    #[error("invalid Ed25519 public key")]
    InvalidIdentityKey,

    #[error("invalid handshake signature")]
    InvalidSignature,

    #[error("malformed handshake message")]
    MalformedHandshake,

    #[error("key derivation failed")]
    KeyDerivationFailed,

    #[error("AEAD encryption failed")]
    EncryptionFailed,

    #[error("AEAD decryption/authentication failed")]
    DecryptionFailed,

    #[error("replay attack detected for nonce {0}")]
    ReplayDetected(u64),

    #[error("session nonce exhausted")]
    NonceExhausted,
}

/// Unique 256-bit device identifier derived from the SHA-256 hash of the Ed25519 public key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DeviceId(pub [u8; 32]);

impl DeviceId {
    /// Derives a `DeviceId` from an Ed25519 verifying key.
    pub fn from_verifying_key(key: &VerifyingKey) -> Self {
        let digest = Sha256::digest(key.as_bytes());
        let mut bytes = [0u8; 32];
        bytes.copy_from_slice(&digest);
        Self(bytes)
    }

    /// Returns a short human-readable hex prefix (first 8 bytes).
    pub fn short_hex(&self) -> String {
        self.0[..8].iter().map(|b| format!("{b:02x}")).collect()
    }
}

/// Persistent Ed25519 identity for a ZeroPulse device.
pub struct DeviceIdentity {
    signing_key: SigningKey,
}

impl DeviceIdentity {
    /// Generates a new random Ed25519 device identity using `OsRng`.
    pub fn generate() -> Self {
        let mut csprng = OsRng;
        let signing_key = SigningKey::generate(&mut csprng);
        Self { signing_key }
    }

    /// Reconstructs an identity from a 32-byte private seed.
    pub fn from_secret_bytes(bytes: &[u8; 32]) -> Self {
        Self {
            signing_key: SigningKey::from_bytes(bytes),
        }
    }

    /// Exports the 32-byte private seed in a zeroizing container.
    pub fn secret_bytes(&self) -> Zeroizing<[u8; 32]> {
        Zeroizing::new(self.signing_key.to_bytes())
    }

    /// Returns the public Ed25519 verifying key.
    pub fn verifying_key(&self) -> VerifyingKey {
        self.signing_key.verifying_key()
    }

    /// Returns the deterministic `DeviceId`.
    pub fn device_id(&self) -> DeviceId {
        DeviceId::from_verifying_key(&self.verifying_key())
    }

    /// Signs an arbitrary message with the device's Ed25519 key.
    pub fn sign(&self, message: &[u8]) -> Signature {
        self.signing_key.sign(message)
    }
}

/// Role of a peer in the E2EE handshake (determines directional key assignment).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HandshakeRole {
    Initiator,
    Responder,
}

/// Authenticated ephemeral handshake message exchanged between peers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HandshakeMessage {
    pub identity_pk: [u8; 32],
    pub ephemeral_pk: [u8; 32],
    pub nonce: [u8; 16],
    pub signature: [u8; 64],
}

impl HandshakeMessage {
    /// Serializes the handshake message (144 bytes).
    pub fn to_bytes(&self) -> [u8; 144] {
        let mut out = [0u8; 144];
        out[0..32].copy_from_slice(&self.identity_pk);
        out[32..64].copy_from_slice(&self.ephemeral_pk);
        out[64..80].copy_from_slice(&self.nonce);
        out[80..144].copy_from_slice(&self.signature);
        out
    }

    /// Deserializes a 144-byte handshake message.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, CryptoError> {
        if bytes.len() != 144 {
            return Err(CryptoError::MalformedHandshake);
        }
        Ok(Self {
            identity_pk: bytes[0..32].try_into().unwrap(),
            ephemeral_pk: bytes[32..64].try_into().unwrap(),
            nonce: bytes[64..80].try_into().unwrap(),
            signature: bytes[80..144].try_into().unwrap(),
        })
    }

    /// Verifies the Ed25519 signature over the domain, ephemeral public key, and nonce.
    pub fn verify(&self) -> Result<VerifyingKey, CryptoError> {
        let vk = VerifyingKey::from_bytes(&self.identity_pk)
            .map_err(|_| CryptoError::InvalidIdentityKey)?;
        let sig = Signature::from_bytes(&self.signature);
        let transcript = handshake_transcript(&self.ephemeral_pk, &self.nonce);
        vk.verify(&transcript, &sig)
            .map_err(|_| CryptoError::InvalidSignature)?;
        Ok(vk)
    }
}

/// Ephemeral X25519 state for an in-progress handshake. Zeroized on drop.
pub struct EphemeralHandshake {
    secret: StaticSecret,
    public: X25519PublicKey,
    nonce: [u8; 16],
    message: HandshakeMessage,
}

impl Drop for EphemeralHandshake {
    fn drop(&mut self) {
        self.nonce.zeroize();
    }
}

impl EphemeralHandshake {
    /// Starts a new ephemeral handshake signed by `identity`.
    pub fn new(identity: &DeviceIdentity) -> Self {
        let secret = StaticSecret::random_from_rng(OsRng);
        let public = X25519PublicKey::from(&secret);
        let mut nonce = [0u8; 16];
        OsRng.fill_bytes(&mut nonce);

        let transcript = handshake_transcript(public.as_bytes(), &nonce);
        let sig = identity.sign(&transcript);

        let message = HandshakeMessage {
            identity_pk: identity.verifying_key().to_bytes(),
            ephemeral_pk: *public.as_bytes(),
            nonce,
            signature: sig.to_bytes(),
        };

        Self {
            secret,
            public,
            nonce,
            message,
        }
    }

    /// Returns the public handshake message to send to the peer.
    pub fn message(&self) -> &HandshakeMessage {
        &self.message
    }

    /// Completes the handshake with the peer's message and derives a directional `SessionCipher`.
    pub fn finish(
        &self,
        peer_msg: &HandshakeMessage,
        role: HandshakeRole,
    ) -> Result<(VerifyingKey, SessionCipher), CryptoError> {
        let peer_vk = peer_msg.verify()?;
        let peer_eph_pk = X25519PublicKey::from(peer_msg.ephemeral_pk);

        let shared = self.secret.diffie_hellman(&peer_eph_pk);

        let mut salt = [0u8; 32];
        match role {
            HandshakeRole::Initiator => {
                salt[0..16].copy_from_slice(&self.nonce);
                salt[16..32].copy_from_slice(&peer_msg.nonce);
            }
            HandshakeRole::Responder => {
                salt[0..16].copy_from_slice(&peer_msg.nonce);
                salt[16..32].copy_from_slice(&self.nonce);
            }
        }

        let hk = Hkdf::<Sha256>::new(Some(&salt), shared.as_bytes());
        let mut init_to_resp = Zeroizing::new([0u8; 32]);
        let mut resp_to_init = Zeroizing::new([0u8; 32]);

        hk.expand(INFO_INIT_TO_RESP, init_to_resp.as_mut())
            .map_err(|_| CryptoError::KeyDerivationFailed)?;
        hk.expand(INFO_RESP_TO_INIT, resp_to_init.as_mut())
            .map_err(|_| CryptoError::KeyDerivationFailed)?;

        let (send_key, recv_key) = match role {
            HandshakeRole::Initiator => (init_to_resp, resp_to_init),
            HandshakeRole::Responder => (resp_to_init, init_to_resp),
        };

        let _ = &self.public;
        Ok((peer_vk, SessionCipher::new(send_key, recv_key)))
    }
}

/// Authenticated E2EE session cipher with monotonic anti-replay protection.
pub struct SessionCipher {
    send_key: Zeroizing<[u8; 32]>,
    recv_key: Zeroizing<[u8; 32]>,
    send_nonce: u64,
    highest_recv_nonce: Option<u64>,
}

impl SessionCipher {
    fn new(send_key: Zeroizing<[u8; 32]>, recv_key: Zeroizing<[u8; 32]>) -> Self {
        Self {
            send_key,
            recv_key,
            send_nonce: 0,
            highest_recv_nonce: None,
        }
    }

    /// Encrypts `plaintext` with `aad` using ChaCha20-Poly1305 and a monotonic 64-bit nonce.
    /// Output layout: `[nonce_u64_be (8 bytes) || ciphertext_with_tag]`.
    pub fn encrypt(&mut self, aad: &[u8], plaintext: &[u8]) -> Result<Vec<u8>, CryptoError> {
        let nonce_val = self.send_nonce;
        self.send_nonce = self
            .send_nonce
            .checked_add(1)
            .ok_or(CryptoError::NonceExhausted)?;

        let cipher = ChaCha20Poly1305::new_from_slice(self.send_key.as_ref())
            .map_err(|_| CryptoError::EncryptionFailed)?;
        let nonce_bytes = make_aead_nonce(nonce_val);
        let nonce = Nonce::from_slice(&nonce_bytes);

        let ciphertext = cipher
            .encrypt(
                nonce,
                Payload {
                    msg: plaintext,
                    aad,
                },
            )
            .map_err(|_| CryptoError::EncryptionFailed)?;

        let mut out = Vec::with_capacity(NONCE_PREFIX_LEN + ciphertext.len());
        out.extend_from_slice(&nonce_val.to_be_bytes());
        out.extend_from_slice(&ciphertext);
        Ok(out)
    }

    /// Decrypts and authenticates a packet produced by `encrypt`, rejecting replayed nonces.
    pub fn decrypt(&mut self, aad: &[u8], packet: &[u8]) -> Result<Vec<u8>, CryptoError> {
        if packet.len() < NONCE_PREFIX_LEN + AEAD_TAG_LEN {
            return Err(CryptoError::DecryptionFailed);
        }

        let nonce_val = u64::from_be_bytes(packet[0..NONCE_PREFIX_LEN].try_into().unwrap());
        if let Some(highest) = self.highest_recv_nonce {
            if nonce_val <= highest {
                return Err(CryptoError::ReplayDetected(nonce_val));
            }
        }

        let cipher = ChaCha20Poly1305::new_from_slice(self.recv_key.as_ref())
            .map_err(|_| CryptoError::DecryptionFailed)?;
        let nonce_bytes = make_aead_nonce(nonce_val);
        let nonce = Nonce::from_slice(&nonce_bytes);

        let plaintext = cipher
            .decrypt(
                nonce,
                Payload {
                    msg: &packet[NONCE_PREFIX_LEN..],
                    aad,
                },
            )
            .map_err(|_| CryptoError::DecryptionFailed)?;

        self.highest_recv_nonce = Some(nonce_val);
        Ok(plaintext)
    }
}

fn handshake_transcript(ephemeral_pk: &[u8; 32], nonce: &[u8; 16]) -> Vec<u8> {
    let mut transcript = Vec::with_capacity(HANDSHAKE_DOMAIN.len() + 32 + 16);
    transcript.extend_from_slice(HANDSHAKE_DOMAIN);
    transcript.extend_from_slice(ephemeral_pk);
    transcript.extend_from_slice(nonce);
    transcript
}

fn make_aead_nonce(counter: u64) -> [u8; 12] {
    let mut nonce = [0u8; 12];
    nonce[4..12].copy_from_slice(&counter.to_be_bytes());
    nonce
}

#[cfg(test)]
mod tests {
    use super::*;

    // TE-02: Tentativa de replay (mesmo nonce AEAD) ou payload adulterado
    #[test]
    fn te02_replay_and_tampering_rejected() {
        let host_id = DeviceIdentity::generate();
        let client_id = DeviceIdentity::generate();

        let host_hs = EphemeralHandshake::new(&host_id);
        let client_hs = EphemeralHandshake::new(&client_id);

        let (_, mut host_cipher) = host_hs
            .finish(client_hs.message(), HandshakeRole::Responder)
            .expect("host handshake");
        let (_, mut client_cipher) = client_hs
            .finish(host_hs.message(), HandshakeRole::Initiator)
            .expect("client handshake");

        let aad = b"frame-aad";
        let encrypted = client_cipher.encrypt(aad, b"secret-input").expect("encrypt");

        // First decryption succeeds
        let decrypted = host_cipher.decrypt(aad, &encrypted).expect("decrypt");
        assert_eq!(decrypted, b"secret-input");

        // Replaying exact same packet must fail with ReplayDetected(0)
        assert_eq!(
            host_cipher.decrypt(aad, &encrypted),
            Err(CryptoError::ReplayDetected(0))
        );

        // Tampering with ciphertext must fail authentication
        let mut tampered = client_cipher.encrypt(aad, b"next-msg").expect("encrypt 2");
        let last = tampered.len() - 1;
        tampered[last] ^= 0xFF;
        assert_eq!(
            host_cipher.decrypt(aad, &tampered),
            Err(CryptoError::DecryptionFailed)
        );
    }
}
