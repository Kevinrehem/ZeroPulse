use openh264::decoder::Decoder;
use openh264::encoder::{Encoder, EncoderConfig};
use openh264::formats::{BgraSliceU8, YUVBuffer, YUVSource};
use zeropulse_core::{CapturedFrame, EncodedVideoChunk, PlatformError, VideoEncoder};

use crate::validation::{
    validate_bitrate, validate_compressed_packet, validate_frame_dimensions, CodecError,
    MediaLimits,
};

/// Statically linked CPU H.264 encoder backed by `openh264`.
pub struct OpenH264Encoder {
    encoder: Encoder,
    bitrate_bps: u32,
    sequence: u64,
    force_next_keyframe: bool,
    last_dimensions: Option<(u32, u32)>,
}

impl OpenH264Encoder {
    /// Creates a low-latency `OpenH264` encoder with the specified target bitrate.
    pub fn new(bitrate_bps: u32) -> Result<Self, CodecError> {
        validate_bitrate(bitrate_bps)?;
        let config = EncoderConfig::new().set_bitrate_bps(bitrate_bps);
        let encoder = Encoder::with_api_config(openh264::OpenH264API::from_source(), config)
            .map_err(|e| CodecError::EncoderInit(format!("OpenH264 init failed: {e}")))?;
        Ok(Self {
            encoder,
            bitrate_bps,
            sequence: 0,
            force_next_keyframe: false,
            last_dimensions: None,
        })
    }

    /// Updates target bitrate when it changes by >= 15%, reconfiguring the encoder and
    /// requesting an intra-frame so the decoder adapts cleanly.
    pub fn set_bitrate(&mut self, new_bitrate_bps: u32) -> Result<(), CodecError> {
        validate_bitrate(new_bitrate_bps)?;
        let diff = self.bitrate_bps.abs_diff(new_bitrate_bps);
        if diff * 100 < self.bitrate_bps * 15 {
            return Ok(());
        }
        let config = EncoderConfig::new().set_bitrate_bps(new_bitrate_bps);
        self.encoder = Encoder::with_api_config(openh264::OpenH264API::from_source(), config)
            .map_err(|e| CodecError::EncoderInit(format!("OpenH264 reinit failed: {e}")))?;
        self.bitrate_bps = new_bitrate_bps;
        self.force_next_keyframe = true;
        Ok(())
    }
}

impl VideoEncoder for OpenH264Encoder {
    fn encode(&mut self, frame: &CapturedFrame) -> Result<EncodedVideoChunk, PlatformError> {
        validate_frame_dimensions(frame.width, frame.height)?;

        let expected_min_bytes = (frame.width as usize) * (frame.height as usize) * 4;
        if frame.data.len() < expected_min_bytes {
            return Err(PlatformError::EncoderFailure(format!(
                "frame buffer too small: {} < {}",
                frame.data.len(),
                expected_min_bytes
            )));
        }

        if self.last_dimensions != Some((frame.width, frame.height)) {
            if self.last_dimensions.is_some() {
                let config = EncoderConfig::new().set_bitrate_bps(self.bitrate_bps);
                self.encoder = Encoder::with_api_config(openh264::OpenH264API::from_source(), config)
                    .map_err(|e| {
                        PlatformError::EncoderFailure(format!(
                            "OpenH264 reinit on resolution change failed: {e}"
                        ))
                    })?;
                self.force_next_keyframe = true;
            }
            self.last_dimensions = Some((frame.width, frame.height));
        }

        if self.force_next_keyframe {
            self.encoder.force_intra_frame();
            self.force_next_keyframe = false;
        }

        let bgra = BgraSliceU8::new(&frame.data, (frame.width as usize, frame.height as usize));
        let yuv = YUVBuffer::from_rgb_source(bgra);

        let bitstream = self
            .encoder
            .encode(&yuv)
            .map_err(|e| PlatformError::EncoderFailure(format!("OpenH264 encode failed: {e}")))?;

        let keyframe = matches!(
            bitstream.frame_type(),
            openh264::encoder::FrameType::IDR | openh264::encoder::FrameType::I
        );
        let data = bitstream.to_vec();
        let seq = self.sequence;
        self.sequence += 1;

        Ok(EncodedVideoChunk {
            sequence: seq,
            timestamp_us: frame.timestamp_us,
            keyframe,
            data,
        })
    }

    fn force_keyframe(&mut self) {
        self.force_next_keyframe = true;
    }
}

/// Statically linked CPU H.264 decoder backed by `openh264`, outputting BGRA8 frames for `wgpu`.
pub struct OpenH264Decoder {
    decoder: Decoder,
}

impl OpenH264Decoder {
    pub fn new() -> Result<Self, CodecError> {
        let decoder = Decoder::new()
            .map_err(|e| CodecError::DecoderInit(format!("OpenH264 decoder init failed: {e}")))?;
        Ok(Self { decoder })
    }

    /// Decodes an H.264 Annex-B packet into an RGBA8 [`CapturedFrame`] without CPU R/B swapping.
    pub fn decode_packet_rgba(
        &mut self,
        packet: &[u8],
        timestamp_us: u64,
    ) -> Result<Option<CapturedFrame>, CodecError> {
        validate_compressed_packet(packet, MediaLimits::MAX_VIDEO_PACKET_BYTES)?;

        let maybe_yuv = self
            .decoder
            .decode(packet)
            .map_err(|e| CodecError::DecodeFailure(format!("OpenH264 decode failed: {e}")))?;

        let Some(yuv) = maybe_yuv else {
            return Ok(None);
        };

        let (width, height) = yuv.dimensions();
        let width_u32 = width as u32;
        let height_u32 = height as u32;
        validate_frame_dimensions(width_u32, height_u32)?;

        let stride = width * 4;
        let mut rgba = vec![255u8; stride * height];
        yuv.write_rgba8(&mut rgba);

        Ok(Some(CapturedFrame {
            width: width_u32,
            height: height_u32,
            stride: stride as u32,
            timestamp_us,
            data: rgba,
        }))
    }

    /// Decodes an H.264 Annex-B packet into a BGRA8 [`CapturedFrame`] if a frame is ready.
    pub fn decode_packet(
        &mut self,
        packet: &[u8],
        timestamp_us: u64,
    ) -> Result<Option<CapturedFrame>, CodecError> {
        validate_compressed_packet(packet, MediaLimits::MAX_VIDEO_PACKET_BYTES)?;

        let maybe_yuv = self
            .decoder
            .decode(packet)
            .map_err(|e| CodecError::DecodeFailure(format!("OpenH264 decode failed: {e}")))?;

        let Some(yuv) = maybe_yuv else {
            return Ok(None);
        };

        let (width, height) = yuv.dimensions();
        let width_u32 = width as u32;
        let height_u32 = height as u32;
        validate_frame_dimensions(width_u32, height_u32)?;

        let stride = width * 4;
        let mut bgra = vec![255u8; stride * height];
        yuv.write_rgba8(&mut bgra);
        for px in bgra.as_chunks_mut::<4>().0 {
            px.swap(0, 2);
        }

        Ok(Some(CapturedFrame {
            width: width_u32,
            height: height_u32,
            stride: stride as u32,
            timestamp_us,
            data: bgra,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn te02_corrupted_bitstream_returns_typed_error() {
        let mut decoder = OpenH264Decoder::new().expect("decoder should initialize");

        // Empty packet rejected by pre-decode validation
        assert!(matches!(
            decoder.decode_packet(&[], 0),
            Err(CodecError::InvalidPacket(_))
        ));

        // Corrupted/truncated NAL unit must not panic
        let garbage = [0x00, 0x00, 0x00, 0x01, 0x65, 0xFF, 0x00, 0xAB];
        let res = decoder.decode_packet(&garbage, 42);
        assert!(
            matches!(res, Err(CodecError::DecodeFailure(_)) | Ok(None)),
            "corrupted bitstream must return typed error or no frame without panic"
        );
    }

    #[test]
    fn encoder_reinitializes_cleanly_on_resolution_change() {
        let mut encoder = OpenH264Encoder::new(800_000).expect("encoder should initialize");
        let mut decoder = OpenH264Decoder::new().expect("decoder should initialize");

        let frame1 = CapturedFrame {
            width: 320,
            height: 240,
            stride: 320 * 4,
            timestamp_us: 1000,
            data: vec![64u8; 320 * 240 * 4],
        };
        let chunk1 = encoder.encode(&frame1).expect("first resolution encode");
        assert!(chunk1.keyframe);
        let dec1 = decoder
            .decode_packet(&chunk1.data, chunk1.timestamp_us)
            .expect("first decode")
            .expect("first frame");
        assert_eq!((dec1.width, dec1.height), (320, 240));

        let frame2 = CapturedFrame {
            width: 640,
            height: 360,
            stride: 640 * 4,
            timestamp_us: 2000,
            data: vec![128u8; 640 * 360 * 4],
        };
        let chunk2 = encoder.encode(&frame2).expect("second resolution encode");
        assert!(chunk2.keyframe);
        let dec2 = decoder
            .decode_packet(&chunk2.data, chunk2.timestamp_us)
            .expect("second decode")
            .expect("second frame");
        assert_eq!((dec2.width, dec2.height), (640, 360));
    }
}
