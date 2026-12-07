use audiopus::coder::{Decoder, Encoder};
use audiopus::{Application, Channels, SampleRate};
use zeropulse_core::AudioFrame;

use crate::validation::{validate_compressed_packet, CodecError, MediaLimits};

/// Configuration for low-latency Opus audio encoding/decoding.
#[derive(Debug, Clone, Copy)]
pub struct OpusConfig {
    pub sample_rate: u32,
    pub channels: u16,
    pub frame_duration_ms: u16,
}

impl Default for OpusConfig {
    fn default() -> Self {
        Self {
            sample_rate: 48_000,
            channels: 2,
            frame_duration_ms: 20,
        }
    }
}

impl OpusConfig {
    pub fn samples_per_channel(&self) -> usize {
        ((self.sample_rate as usize) * (self.frame_duration_ms as usize)) / 1000
    }
}

/// Low-latency Opus encoder + decoder pair (10ms/20ms frames).
pub struct OpusCodec {
    encoder: Encoder,
    decoder: Decoder,
    config: OpusConfig,
}

impl OpusCodec {
    pub fn new(config: OpusConfig) -> Result<Self, CodecError> {
        let sample_rate = match config.sample_rate {
            48_000 => SampleRate::Hz48000,
            24_000 => SampleRate::Hz24000,
            16_000 => SampleRate::Hz16000,
            other => {
                return Err(CodecError::EncoderInit(format!(
                    "unsupported Opus sample rate: {other}"
                )))
            }
        };
        let channels = match config.channels {
            1 => Channels::Mono,
            2 => Channels::Stereo,
            other => {
                return Err(CodecError::EncoderInit(format!(
                    "unsupported Opus channel count: {other}"
                )))
            }
        };

        let encoder = Encoder::new(sample_rate, channels, Application::LowDelay)
            .map_err(|e| CodecError::EncoderInit(format!("Opus encoder init failed: {e}")))?;
        let decoder = Decoder::new(sample_rate, channels)
            .map_err(|e| CodecError::DecoderInit(format!("Opus decoder init failed: {e}")))?;

        Ok(Self {
            encoder,
            decoder,
            config,
        })
    }

    /// Encodes interleaved f32 PCM samples into a compressed Opus packet.
    pub fn encode(&mut self, frame: &AudioFrame) -> Result<Vec<u8>, CodecError> {
        let expected_samples =
            self.config.samples_per_channel() * (self.config.channels as usize);
        if frame.samples.len() != expected_samples {
            return Err(CodecError::EncodeFailure(format!(
                "expected {expected_samples} PCM samples, got {}",
                frame.samples.len()
            )));
        }

        let mut out = vec![0u8; 4000];
        let len = self
            .encoder
            .encode_float(&frame.samples, &mut out)
            .map_err(|e| CodecError::EncodeFailure(format!("Opus encode failed: {e}")))?;
        out.truncate(len);
        Ok(out)
    }

    /// Decodes a compressed Opus packet into an interleaved f32 [`AudioFrame`].
    pub fn decode(&mut self, packet: &[u8], timestamp_us: u64) -> Result<AudioFrame, CodecError> {
        validate_compressed_packet(packet, MediaLimits::MAX_AUDIO_PACKET_BYTES)?;

        let expected_samples =
            self.config.samples_per_channel() * (self.config.channels as usize);
        let mut pcm = vec![0.0f32; expected_samples];
        let decoded_per_ch = self
            .decoder
            .decode_float(Some(packet), &mut pcm, false)
            .map_err(|e| CodecError::DecodeFailure(format!("Opus decode failed: {e}")))?;

        pcm.truncate(decoded_per_ch * (self.config.channels as usize));
        Ok(AudioFrame {
            sample_rate: self.config.sample_rate,
            channels: self.config.channels,
            timestamp_us,
            samples: pcm,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tp02_opus_pcm_roundtrip() {
        let config = OpusConfig::default();
        let mut codec = OpusCodec::new(config).expect("Opus codec should initialize");

        let total_samples = config.samples_per_channel() * (config.channels as usize);
        let samples: Vec<f32> = (0..total_samples)
            .map(|i| ((i as f32) * 0.05).sin() * 0.25)
            .collect();

        let input = AudioFrame {
            sample_rate: config.sample_rate,
            channels: config.channels,
            timestamp_us: 99_000,
            samples,
        };

        let packet = codec.encode(&input).expect("Opus encode should succeed");
        assert!(!packet.is_empty());

        let decoded = codec
            .decode(&packet, input.timestamp_us)
            .expect("Opus decode should succeed");
        assert_eq!(decoded.sample_rate, config.sample_rate);
        assert_eq!(decoded.channels, config.channels);
        assert_eq!(decoded.samples.len(), total_samples);
    }
}
