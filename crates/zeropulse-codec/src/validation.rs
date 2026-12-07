use thiserror::Error;
use zeropulse_core::{PlatformError, MAX_FRAME_SIZE};

/// Security and resource bounds for media encoding/decoding.
pub struct MediaLimits;

impl MediaLimits {
    pub const MAX_VIDEO_WIDTH: u32 = 7680;
    pub const MAX_VIDEO_HEIGHT: u32 = 4320;
    pub const MAX_BITRATE_BPS: u32 = 150_000_000;
    pub const MAX_VIDEO_PACKET_BYTES: usize = MAX_FRAME_SIZE;
    pub const MAX_AUDIO_PACKET_BYTES: usize = 64 * 1024;
}

/// Errors produced by `zeropulse-codec`.
#[derive(Debug, Error)]
pub enum CodecError {
    #[error("invalid video dimensions: {width}x{height}")]
    InvalidDimensions { width: u32, height: u32 },
    #[error("invalid bitrate: {0} bps")]
    InvalidBitrate(u32),
    #[error("invalid compressed packet: {0}")]
    InvalidPacket(String),
    #[error("encoder initialization failed: {0}")]
    EncoderInit(String),
    #[error("encode failed: {0}")]
    EncodeFailure(String),
    #[error("decoder initialization failed: {0}")]
    DecoderInit(String),
    #[error("decode failed: {0}")]
    DecodeFailure(String),
    #[error("hardware encoder unavailable: {0}")]
    HardwareUnavailable(String),
}

impl From<CodecError> for PlatformError {
    fn from(err: CodecError) -> Self {
        PlatformError::EncoderFailure(err.to_string())
    }
}

/// Validates frame dimensions against non-zero and 8K upper bounds.
pub fn validate_frame_dimensions(width: u32, height: u32) -> Result<(), CodecError> {
    if width == 0
        || height == 0
        || width > MediaLimits::MAX_VIDEO_WIDTH
        || height > MediaLimits::MAX_VIDEO_HEIGHT
    {
        return Err(CodecError::InvalidDimensions { width, height });
    }
    Ok(())
}

/// Validates encoder target bitrate.
pub fn validate_bitrate(bitrate_bps: u32) -> Result<(), CodecError> {
    if bitrate_bps == 0 || bitrate_bps > MediaLimits::MAX_BITRATE_BPS {
        return Err(CodecError::InvalidBitrate(bitrate_bps));
    }
    Ok(())
}

/// Validates compressed packet size before passing untrusted bytes to a decoder.
pub fn validate_compressed_packet(data: &[u8], max_bytes: usize) -> Result<(), CodecError> {
    if data.is_empty() {
        return Err(CodecError::InvalidPacket("packet is empty".into()));
    }
    if data.len() > max_bytes {
        return Err(CodecError::InvalidPacket(format!(
            "packet size {} exceeds limit {}",
            data.len(),
            max_bytes
        )));
    }
    Ok(())
}
