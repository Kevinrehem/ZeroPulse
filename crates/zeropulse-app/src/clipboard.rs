//! Bidirectional clipboard synchronization (UTF-8 text and RGBA8 images)
//! with strict payload size bounds and `Permission::Clipboard` gating.

use zeropulse_core::{
    ClipboardImageMessage, ClipboardMessage, Permission, PermissionError, ProtocolMessage,
    SessionPermissions, MAX_CLIPBOARD_BYTES,
};

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ClipboardError {
    #[error("permission error: {0}")]
    Permission(#[from] PermissionError),

    #[error("clipboard payload too large: {size} bytes (max {max})")]
    PayloadTooLarge { size: usize, max: usize },

    #[error("clipboard backend error: {0}")]
    Backend(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClipboardContent {
    Text(String),
    Image {
        width: u32,
        height: u32,
        rgba_bytes: Vec<u8>,
    },
}

pub trait ClipboardBackend: Send {
    fn get_text(&mut self) -> Result<Option<String>, ClipboardError>;
    fn set_text(&mut self, text: &str) -> Result<(), ClipboardError>;
    fn get_image(&mut self) -> Result<Option<(u32, u32, Vec<u8>)>, ClipboardError>;
    fn set_image(&mut self, width: u32, height: u32, rgba: &[u8]) -> Result<(), ClipboardError>;
}

/// `arboard`-backed clipboard implementation.
pub struct ArboardClipboardBackend {
    inner: arboard::Clipboard,
}

impl ArboardClipboardBackend {
    pub fn new() -> Result<Self, ClipboardError> {
        let inner = arboard::Clipboard::new().map_err(|e| ClipboardError::Backend(e.to_string()))?;
        Ok(Self { inner })
    }
}

impl ClipboardBackend for ArboardClipboardBackend {
    fn get_text(&mut self) -> Result<Option<String>, ClipboardError> {
        match self.inner.get_text() {
            Ok(text) => Ok(Some(text)),
            Err(arboard::Error::ContentNotAvailable) => Ok(None),
            Err(e) => Err(ClipboardError::Backend(e.to_string())),
        }
    }

    fn set_text(&mut self, text: &str) -> Result<(), ClipboardError> {
        self.inner
            .set_text(text.to_owned())
            .map_err(|e| ClipboardError::Backend(e.to_string()))
    }

    fn get_image(&mut self) -> Result<Option<(u32, u32, Vec<u8>)>, ClipboardError> {
        match self.inner.get_image() {
            Ok(img) => Ok(Some((img.width as u32, img.height as u32, img.bytes.into_owned()))),
            Err(arboard::Error::ContentNotAvailable) => Ok(None),
            Err(e) => Err(ClipboardError::Backend(e.to_string())),
        }
    }

    fn set_image(&mut self, width: u32, height: u32, rgba: &[u8]) -> Result<(), ClipboardError> {
        let img = arboard::ImageData {
            width: width as usize,
            height: height as usize,
            bytes: std::borrow::Cow::Borrowed(rgba),
        };
        self.inner
            .set_image(img)
            .map_err(|e| ClipboardError::Backend(e.to_string()))
    }
}

/// Validates that a clipboard payload does not exceed `MAX_CLIPBOARD_BYTES`.
pub fn validate_clipboard_size(len: usize) -> Result<(), ClipboardError> {
    if len > MAX_CLIPBOARD_BYTES {
        return Err(ClipboardError::PayloadTooLarge {
            size: len,
            max: MAX_CLIPBOARD_BYTES,
        });
    }
    Ok(())
}

/// Permission- and size-gated clipboard synchronization service.
pub struct ClipboardService<B: ClipboardBackend> {
    backend: B,
}

impl<B: ClipboardBackend> ClipboardService<B> {
    pub fn new(backend: B) -> Self {
        Self { backend }
    }

    pub fn backend_mut(&mut self) -> &mut B {
        &mut self.backend
    }

    /// Reads local clipboard text and prepares an outgoing `ProtocolMessage` if permitted and within limits.
    pub fn prepare_outgoing_text(
        &mut self,
        permissions: SessionPermissions,
    ) -> Result<Option<ProtocolMessage>, ClipboardError> {
        permissions.require(Permission::Clipboard)?;
        let Some(text) = self.backend.get_text()? else {
            return Ok(None);
        };
        validate_clipboard_size(text.len())?;
        Ok(Some(ProtocolMessage::Clipboard(ClipboardMessage {
            utf8_text: text,
        })))
    }

    /// Applies an incoming text clipboard message after enforcing `Permission::Clipboard` and size limits.
    pub fn apply_incoming_text(
        &mut self,
        permissions: SessionPermissions,
        msg: &ClipboardMessage,
    ) -> Result<(), ClipboardError> {
        permissions.require(Permission::Clipboard)?;
        validate_clipboard_size(msg.utf8_text.len())?;
        self.backend.set_text(&msg.utf8_text)
    }

    /// Applies an incoming RGBA8 image clipboard message after enforcing `Permission::Clipboard` and size limits.
    pub fn apply_incoming_image(
        &mut self,
        permissions: SessionPermissions,
        msg: &ClipboardImageMessage,
    ) -> Result<(), ClipboardError> {
        permissions.require(Permission::Clipboard)?;
        validate_clipboard_size(msg.rgba_bytes.len())?;
        self.backend
            .set_image(msg.width, msg.height, &msg.rgba_bytes)
    }
}
