//! Platform abstraction traits for screen capture, video encoding, audio capture,
//! and network transport.

use thiserror::Error;

/// Raw BGRA/RGBA captured screen frame.
#[derive(Debug, Clone)]
pub struct CapturedFrame {
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    pub timestamp_us: u64,
    pub data: Vec<u8>,
}

/// Encoded video bitstream chunk.
#[derive(Debug, Clone)]
pub struct EncodedVideoChunk {
    pub sequence: u64,
    pub timestamp_us: u64,
    pub keyframe: bool,
    pub data: Vec<u8>,
}

/// Captured PCM audio frame.
#[derive(Debug, Clone)]
pub struct AudioFrame {
    pub sample_rate: u32,
    pub channels: u16,
    pub timestamp_us: u64,
    pub samples: Vec<f32>,
}

/// Generic platform/subsystem error for trait implementations.
#[derive(Debug, Error)]
pub enum PlatformError {
    #[error("capture unavailable: {0}")]
    CaptureUnavailable(String),

    #[error("encoder failure: {0}")]
    EncoderFailure(String),

    #[error("audio failure: {0}")]
    AudioFailure(String),

    #[error("transport failure: {0}")]
    TransportFailure(String),
}

/// Screen capture abstraction (e.g., DXGI Desktop Duplication on Windows).
pub trait ScreenCapture {
    fn capture_frame(&mut self, timeout_ms: u32) -> Result<Option<CapturedFrame>, PlatformError>;
}

/// Hardware/software video encoder abstraction (e.g., NVENC/AMF/QSV).
pub trait VideoEncoder {
    fn encode(&mut self, frame: &CapturedFrame) -> Result<EncodedVideoChunk, PlatformError>;
    fn force_keyframe(&mut self);
}

/// Audio capture abstraction (e.g., WASAPI Process Loopback on Windows 10/11).
pub trait AudioCapture {
    fn read_audio(&mut self) -> Result<Option<AudioFrame>, PlatformError>;
}

/// Framed byte-level transport abstraction (e.g., UDP P2P or Relay).
pub trait Transport {
    fn send_bytes(&mut self, data: &[u8]) -> Result<(), PlatformError>;
    fn recv_bytes(&mut self) -> Result<Option<Vec<u8>>, PlatformError>;
}
