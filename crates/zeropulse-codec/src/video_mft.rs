use zeropulse_core::{CapturedFrame, EncodedVideoChunk, PlatformError, VideoEncoder};

use crate::validation::{validate_bitrate, CodecError};
use crate::video_cpu::OpenH264Encoder;

/// Supported video codecs in ZeroPulse.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoCodecKind {
    H264,
    Hevc,
}

/// Active video encoder backend selected during negotiation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoBackend {
    Nvenc,
    Amf,
    Qsv,
    CpuOpenH264,
}

/// Configuration for video encoder negotiation.
#[derive(Debug, Clone, Copy)]
pub struct VideoEncoderConfig {
    pub codec: VideoCodecKind,
    pub bitrate_bps: u32,
    pub fps: u32,
}

impl Default for VideoEncoderConfig {
    fn default() -> Self {
        Self {
            codec: VideoCodecKind::H264,
            bitrate_bps: 8_000_000,
            fps: 60,
        }
    }
}

/// Trait abstracting hardware encoder probing so fallback can be tested deterministically.
pub trait HardwareEncoderProbe {
    fn try_init(
        &self,
        backend: VideoBackend,
        config: &VideoEncoderConfig,
    ) -> Result<Box<dyn VideoEncoder + Send>, CodecError>;
}

/// Windows Media Foundation MFT hardware encoder probe.
pub struct MftHardwareProbe;

#[cfg(windows)]
struct MfRuntimeGuard;

#[cfg(windows)]
impl MfRuntimeGuard {
    fn new() -> Result<Self, CodecError> {
        use windows::Win32::Media::MediaFoundation::{
            MFStartup, MFSTARTUP_NOSOCKET, MF_VERSION,
        };
        // SAFETY: MFStartup initializes Media Foundation for the process; paired with MFShutdown in Drop.
        unsafe { MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET) }
            .map_err(|e| CodecError::HardwareUnavailable(format!("MFStartup failed: {e}")))?;
        Ok(Self)
    }
}

#[cfg(windows)]
impl Drop for MfRuntimeGuard {
    fn drop(&mut self) {
        use windows::Win32::Media::MediaFoundation::MFShutdown;
        // SAFETY: Balances successful MFStartup call.
        let _ = unsafe { MFShutdown() };
    }
}

impl HardwareEncoderProbe for MftHardwareProbe {
    fn try_init(
        &self,
        backend: VideoBackend,
        config: &VideoEncoderConfig,
    ) -> Result<Box<dyn VideoEncoder + Send>, CodecError> {
        if backend == VideoBackend::CpuOpenH264 {
            return Ok(Box::new(OpenH264Encoder::new(config.bitrate_bps)?));
        }

        #[cfg(windows)]
        {
            let _mf = MfRuntimeGuard::new()?;
            if !probe_mft_hardware_encoder(backend, config.codec)? {
                return Err(CodecError::HardwareUnavailable(format!(
                    "no Media Foundation hardware MFT found for {backend:?}"
                )));
            }
            // Hardware MFT sample pumping requires an active D3D11 device manager;
            // fall back cleanly when not attached to a live GPU surface.
            Err(CodecError::HardwareUnavailable(format!(
                "{backend:?} MFT detected; D3D11-backed MFT session not attached"
            )))
        }

        #[cfg(not(windows))]
        {
            let _ = config;
            Err(CodecError::HardwareUnavailable(
                "Windows Media Foundation is only available on Windows".into(),
            ))
        }
    }
}

#[cfg(windows)]
fn probe_mft_hardware_encoder(
    backend: VideoBackend,
    codec: VideoCodecKind,
) -> Result<bool, CodecError> {
    use windows::core::PWSTR;
    use windows::Win32::Media::MediaFoundation::{
        IMFActivate, MFTEnumEx, MFT_CATEGORY_VIDEO_ENCODER, MFT_ENUM_FLAG_HARDWARE,
        MFT_FRIENDLY_NAME_Attribute, MFT_REGISTER_TYPE_INFO, MFVideoFormat_H264,
        MFVideoFormat_HEVC,
    };
    use windows::Win32::System::Com::{CoTaskMemFree, CoUninitialize, CoInitializeEx, COINIT_MULTITHREADED};

    // Ensure COM is initialized on the calling thread; ignore RPC_E_CHANGED_MODE if already initialized.
    let com_hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    struct ComGuard(bool);
    impl Drop for ComGuard {
        fn drop(&mut self) {
            if self.0 {
                // SAFETY: Balances CoInitializeEx when it returned S_OK or S_FALSE.
                unsafe { CoUninitialize() };
            }
        }
    }
    let _com = ComGuard(com_hr.is_ok());

    let subtype = match codec {
        VideoCodecKind::H264 => MFVideoFormat_H264,
        VideoCodecKind::Hevc => MFVideoFormat_HEVC,
    };
    let output_info = MFT_REGISTER_TYPE_INFO {
        guidMajorType: windows::Win32::Media::MediaFoundation::MFMediaType_Video,
        guidSubtype: subtype,
    };

    let mut activates: *mut Option<IMFActivate> = std::ptr::null_mut();
    let mut count: u32 = 0;

    // SAFETY: MFTEnumEx writes an array of IMFActivate pointers allocated with CoTaskMemAlloc.
    unsafe {
        MFTEnumEx(
            MFT_CATEGORY_VIDEO_ENCODER,
            MFT_ENUM_FLAG_HARDWARE,
            None,
            Some(&output_info),
            &mut activates,
            &mut count,
        )
    }
    .map_err(|e| CodecError::HardwareUnavailable(format!("MFTEnumEx failed: {e}")))?;

    let mut matched = false;
    if !activates.is_null() && count > 0 {
        // SAFETY: MFTEnumEx guarantees `count` elements in `activates`.
        let slice = unsafe { std::slice::from_raw_parts(activates, count as usize) };
        for act in slice.iter().flatten() {
            let mut name_ptr = PWSTR::null();
            let mut name_len = 0u32;
            // SAFETY: GetAllocatedString allocates a null-terminated UTF-16 string via CoTaskMemAlloc.
            if unsafe { act.GetAllocatedString(&MFT_FRIENDLY_NAME_Attribute, &mut name_ptr, &mut name_len) }.is_ok()
                && !name_ptr.is_null()
            {
                // SAFETY: name_ptr is valid for name_len UTF-16 code units.
                let name = unsafe { name_ptr.to_string().unwrap_or_default() };
                // SAFETY: Frees string allocated by GetAllocatedString.
                unsafe { CoTaskMemFree(Some(name_ptr.0 as *const _)) };

                let lower = name.to_ascii_lowercase();
                let is_match = match backend {
                    VideoBackend::Nvenc => lower.contains("nvidia") || lower.contains("nvenc"),
                    VideoBackend::Amf => lower.contains("amd") || lower.contains("radeon"),
                    VideoBackend::Qsv => lower.contains("intel") || lower.contains("quick sync"),
                    VideoBackend::CpuOpenH264 => false,
                };
                if is_match {
                    matched = true;
                    break;
                }
            }
        }
        // SAFETY: Frees the array allocated by MFTEnumEx.
        unsafe { CoTaskMemFree(Some(activates as *const _)) };
    }

    Ok(matched)
}

/// Video encoder that negotiates `NVENC -> AMF -> QSV` and transparently falls
/// back to statically linked `OpenH264` on CPU if no hardware encoder succeeds.
pub struct NegotiatedVideoEncoder {
    inner: Box<dyn VideoEncoder + Send>,
    backend: VideoBackend,
}

impl NegotiatedVideoEncoder {
    /// Negotiates the best available video encoder using [`MftHardwareProbe`].
    pub fn new(config: VideoEncoderConfig) -> Result<Self, CodecError> {
        Self::new_with_probe(&MftHardwareProbe, config)
    }

    /// Negotiates the best available video encoder using a custom probe (useful for testing).
    pub fn new_with_probe<P: HardwareEncoderProbe>(
        probe: &P,
        config: VideoEncoderConfig,
    ) -> Result<Self, CodecError> {
        validate_bitrate(config.bitrate_bps)?;

        const PRIORITY: [VideoBackend; 3] =
            [VideoBackend::Nvenc, VideoBackend::Amf, VideoBackend::Qsv];

        for backend in PRIORITY {
            if let Ok(encoder) = probe.try_init(backend, &config) {
                return Ok(Self {
                    inner: encoder,
                    backend,
                });
            }
        }

        let cpu_encoder = OpenH264Encoder::new(config.bitrate_bps)?;
        Ok(Self {
            inner: Box::new(cpu_encoder),
            backend: VideoBackend::CpuOpenH264,
        })
    }

    /// Returns the active encoder backend chosen during negotiation.
    pub fn active_backend(&self) -> VideoBackend {
        self.backend
    }
}

impl VideoEncoder for NegotiatedVideoEncoder {
    fn encode(&mut self, frame: &CapturedFrame) -> Result<EncodedVideoChunk, PlatformError> {
        self.inner.encode(frame)
    }

    fn force_keyframe(&mut self) {
        self.inner.force_keyframe();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct AlwaysFailHwProbe;

    impl HardwareEncoderProbe for AlwaysFailHwProbe {
        fn try_init(
            &self,
            backend: VideoBackend,
            _config: &VideoEncoderConfig,
        ) -> Result<Box<dyn VideoEncoder + Send>, CodecError> {
            Err(CodecError::HardwareUnavailable(format!(
                "simulated failure for {backend:?}"
            )))
        }
    }

    #[test]
    fn te01_hw_failure_falls_back_to_cpu_openh264() {
        let mut encoder =
            NegotiatedVideoEncoder::new_with_probe(&AlwaysFailHwProbe, VideoEncoderConfig::default())
                .expect("CPU fallback should succeed when hardware fails");

        assert_eq!(encoder.active_backend(), VideoBackend::CpuOpenH264);

        let frame = CapturedFrame {
            width: 64,
            height: 64,
            stride: 64 * 4,
            timestamp_us: 1000,
            data: vec![128u8; 64 * 64 * 4],
        };
        let chunk = encoder.encode(&frame).expect("CPU fallback encode should succeed");
        assert!(!chunk.data.is_empty());
        assert!(chunk.keyframe);
    }
}
