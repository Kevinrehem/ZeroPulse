//! `zeropulse-core` — Foundational binary protocol, E2EE cryptography,
//! granular session permissions, local secret storage, path sanitization,
//! and platform abstraction traits for ZeroPulse.

pub mod crypto;
pub mod path_guard;
pub mod permissions;
pub mod protocol;
pub mod storage;
pub mod traits;

pub use crypto::{
    CryptoError, DeviceId, DeviceIdentity, EphemeralHandshake, HandshakeMessage, HandshakeRole,
    SessionCipher,
};
pub use path_guard::{sanitize_relative_path, PathError};
pub use permissions::{
    Permission, PermissionError, SessionMode, SessionPermissions, SessionState, SessionStateMachine,
};
pub use protocol::{
    ClipboardImageMessage, ClipboardMessage, ControlMessage, FileTransferMessage, Frame,
    InputEvent, MediaPacket, MessageType, ProtocolError, ProtocolMessage, HEADER_SIZE,
    MAGIC_BYTES, MAX_CLIPBOARD_BYTES, MAX_FRAME_SIZE, PROTOCOL_VERSION,
};
pub use storage::{
    dpapi_protect, dpapi_unprotect, hash_password, protect_local_secret,
    protect_local_secret_with_key, unprotect_local_secret, unprotect_local_secret_with_key,
    verify_password, write_secret_file, AuthRateLimiter, StorageError,
};
pub use traits::{
    AudioCapture, AudioFrame, CapturedFrame, EncodedVideoChunk, PlatformError, ScreenCapture,
    Transport, VideoEncoder,
};
