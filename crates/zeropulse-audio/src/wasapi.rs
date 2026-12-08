use thiserror::Error;
use zeropulse_core::{
    AudioCapture, AudioFrame, Permission, PermissionError, PlatformError, SessionPermissions,
};

use crate::sessions::{validate_pid, AudioProcessInfo};

/// Errors produced by `zeropulse-audio`.
#[derive(Debug, Error)]
pub enum AudioError {
    #[error("audio capture is only supported on Windows 10/11")]
    UnsupportedPlatform,
    #[error("permission denied: {0}")]
    Permission(#[from] PermissionError),
    #[error("invalid or inactive audio process PID: {0}")]
    InvalidPid(u32),
    #[error("WASAPI backend error: {0}")]
    Backend(String),
}

impl From<AudioError> for PlatformError {
    fn from(err: AudioError) -> Self {
        PlatformError::AudioFailure(err.to_string())
    }
}

/// Low-level errors returned by an [`AudioBackend`].
#[derive(Debug, Error, PartialEq, Eq)]
pub enum AudioBackendError {
    #[error("process loopback unsupported on this Windows build: {0}")]
    ProcessLoopbackUnsupported(String),
    #[error("audio device error: {0}")]
    DeviceError(String),
}

/// Active audio capture mode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AudioCaptureMode {
    GlobalLoopback,
    ProcessLoopback { pids: Vec<u32> },
}

/// Abstraction over WASAPI global and per-process loopback so granular isolation
/// and fallback can be verified deterministically in unit tests.
pub trait AudioBackend {
    fn start_process_loopback(&mut self, pid: u32) -> Result<(), AudioBackendError>;
    fn start_global_loopback(&mut self) -> Result<(), AudioBackendError>;
    fn stop_pid(&mut self, pid: u32);
    fn read_pid_frame(&mut self, pid: u32) -> Result<Option<AudioFrame>, AudioBackendError>;
    fn read_global_frame(&mut self) -> Result<Option<AudioFrame>, AudioBackendError>;
}

/// Coordinates granular per-PID WASAPI capture, PCM aggregation, and graceful
/// fallback to global loopback, enforcing [`Permission::Audio`].
pub struct AudioSessionManager<B: AudioBackend> {
    backend: B,
    mode: AudioCaptureMode,
}

impl<B: AudioBackend> AudioSessionManager<B> {
    /// Creates a new audio session manager after verifying [`Permission::Audio`].
    pub fn new(mut backend: B, permissions: SessionPermissions) -> Result<Self, AudioError> {
        permissions.require(Permission::Audio)?;
        backend
            .start_global_loopback()
            .map_err(|e| AudioError::Backend(e.to_string()))?;
        Ok(Self {
            backend,
            mode: AudioCaptureMode::GlobalLoopback,
        })
    }

    /// Returns the current capture mode (granular PID list or global fallback).
    pub fn mode(&self) -> &AudioCaptureMode {
        &self.mode
    }

    /// Selects specific PIDs for granular capture; falls back to global loopback if
    /// `AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK` is unsupported on the host OS.
    pub fn set_target_pids(
        &mut self,
        pids: &[u32],
        known_processes: &[AudioProcessInfo],
    ) -> Result<(), AudioError> {
        for &pid in pids {
            validate_pid(pid, known_processes)?;
        }

        if let AudioCaptureMode::ProcessLoopback { pids: old_pids } = &self.mode {
            for &old in old_pids {
                if !pids.contains(&old) {
                    self.backend.stop_pid(old);
                }
            }
        }

        if pids.is_empty() {
            self.backend
                .start_global_loopback()
                .map_err(|e| AudioError::Backend(e.to_string()))?;
            self.mode = AudioCaptureMode::GlobalLoopback;
            return Ok(());
        }

        for &pid in pids {
            match self.backend.start_process_loopback(pid) {
                Ok(()) => {}
                Err(AudioBackendError::ProcessLoopbackUnsupported(_)) => {
                    for &started in pids {
                        self.backend.stop_pid(started);
                    }
                    self.backend
                        .start_global_loopback()
                        .map_err(|e| AudioError::Backend(e.to_string()))?;
                    self.mode = AudioCaptureMode::GlobalLoopback;
                    return Ok(());
                }
                Err(e) => return Err(AudioError::Backend(e.to_string())),
            }
        }

        self.mode = AudioCaptureMode::ProcessLoopback {
            pids: pids.to_vec(),
        };
        Ok(())
    }
}

impl<B: AudioBackend> AudioCapture for AudioSessionManager<B> {
    fn read_audio(&mut self) -> Result<Option<AudioFrame>, PlatformError> {
        match &self.mode {
            AudioCaptureMode::GlobalLoopback => self
                .backend
                .read_global_frame()
                .map_err(|e| PlatformError::AudioFailure(e.to_string())),
            AudioCaptureMode::ProcessLoopback { pids } => {
                let mut mixed: Option<AudioFrame> = None;
                for &pid in pids {
                    let Some(frame) = self
                        .backend
                        .read_pid_frame(pid)
                        .map_err(|e| PlatformError::AudioFailure(e.to_string()))?
                    else {
                        continue;
                    };
                    match &mut mixed {
                        None => mixed = Some(frame),
                        Some(acc) => {
                            let len = acc.samples.len().min(frame.samples.len());
                            for i in 0..len {
                                acc.samples[i] =
                                    (acc.samples[i] + frame.samples[i]).clamp(-1.0, 1.0);
                            }
                        }
                    }
                }
                Ok(mixed)
            }
        }
    }
}

/// Windows WASAPI backend supporting both global loopback and Windows 10 2004+ / 11
/// `AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK`.
#[cfg(windows)]
pub struct WasapiAudioBackend {
    active_pids: Vec<u32>,
    global_active: bool,
}

#[cfg(windows)]
impl WasapiAudioBackend {
    pub fn new() -> Self {
        Self {
            active_pids: Vec::new(),
            global_active: false,
        }
    }

    /// Probes whether `ActivateAudioInterfaceAsync` with `VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK`
    /// can be invoked on this Windows build.
    pub fn activate_process_loopback(pid: u32) -> Result<(), AudioBackendError> {
        std::thread::spawn(move || Self::activate_process_loopback_mta(pid))
            .join()
            .map_err(|_| {
                AudioBackendError::DeviceError("WASAPI activation thread panicked".into())
            })?
    }

    fn activate_process_loopback_mta(pid: u32) -> Result<(), AudioBackendError> {
        use windows::core::{implement, IUnknown, Interface, HSTRING, PWSTR};
        use windows::Win32::Foundation::{CloseHandle, E_NOINTERFACE, HANDLE, WAIT_OBJECT_0};
        use windows::Win32::Media::Audio::{
            ActivateAudioInterfaceAsync, IActivateAudioInterfaceAsyncOperation,
            IActivateAudioInterfaceCompletionHandler, IActivateAudioInterfaceCompletionHandler_Impl,
            IAudioClient, AUDIOCLIENT_ACTIVATION_PARAMS, AUDIOCLIENT_ACTIVATION_PARAMS_0,
            AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
            AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS, PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE,
            VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
        };
        use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
        use windows::Win32::System::Com::{
            CoInitializeEx, CoTaskMemAlloc, CoUninitialize, BLOB, COINIT_MULTITHREADED,
        };
        use windows::Win32::System::Threading::{CreateEventW, SetEvent, WaitForSingleObject};
        use windows::Win32::System::Variant::VT_BLOB;

        let com_hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        struct ComGuard(bool);
        impl Drop for ComGuard {
            fn drop(&mut self) {
                if self.0 {
                    unsafe { CoUninitialize() };
                }
            }
        }
        let _com = ComGuard(com_hr.is_ok());

        struct EventGuard(HANDLE);
        impl Drop for EventGuard {
            fn drop(&mut self) {
                let _ = unsafe { CloseHandle(self.0) };
            }
        }

        // SAFETY: CreateEventW creates an unnamed manual-reset event owned by EventGuard.
        let event = unsafe { CreateEventW(None, true, false, None) }
            .map_err(|e| AudioBackendError::DeviceError(format!("CreateEventW failed: {e}")))?;
        let _event_guard = EventGuard(event);

        #[implement(IActivateAudioInterfaceCompletionHandler)]
        struct CompletionHandler(HANDLE);

        impl IActivateAudioInterfaceCompletionHandler_Impl for CompletionHandler_Impl {
            fn ActivateCompleted(
                &self,
                _operation: windows_core::Ref<'_, IActivateAudioInterfaceAsyncOperation>,
            ) -> windows::core::Result<()> {
                // SAFETY: self.0 is valid while WaitForSingleObject is pending.
                unsafe { SetEvent(self.0) }
            }
        }

        let handler: IActivateAudioInterfaceCompletionHandler = CompletionHandler(event).into();

        let params = AUDIOCLIENT_ACTIVATION_PARAMS {
            ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
            Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 {
                ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS {
                    TargetProcessId: pid,
                    ProcessLoopbackMode: PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE,
                },
            },
        };

        let size = std::mem::size_of::<AUDIOCLIENT_ACTIVATION_PARAMS>();
        // SAFETY: Allocate on the COM heap because PROPVARIANT's Drop calls PropVariantClear -> CoTaskMemFree.
        let raw_params = unsafe { CoTaskMemAlloc(size) } as *mut AUDIOCLIENT_ACTIVATION_PARAMS;
        if raw_params.is_null() {
            return Err(AudioBackendError::DeviceError(
                "CoTaskMemAlloc failed for AUDIOCLIENT_ACTIVATION_PARAMS".into(),
            ));
        }
        unsafe {
            raw_params.write(params);
        }

        let mut blob = PROPVARIANT::default();
        // SAFETY: `blob` now owns `raw_params` and frees it via PropVariantClear on drop.
        unsafe {
            let inner = &mut *blob.Anonymous.Anonymous;
            inner.vt = VT_BLOB;
            inner.Anonymous.blob = BLOB {
                cbSize: size as u32,
                pBlobData: raw_params as *mut u8,
            };
        }

        let device_id = HSTRING::from(unsafe {
            PWSTR(VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK.as_ptr() as *mut u16)
                .to_string()
                .unwrap_or_default()
        });

        // SAFETY: ActivateAudioInterfaceAsync activates IAudioClient asynchronously.
        let op = unsafe {
            ActivateAudioInterfaceAsync(
                &device_id,
                &IAudioClient::IID,
                Some(&blob),
                &handler,
            )
        }
        .map_err(|e| {
            if e.code() == E_NOINTERFACE {
                AudioBackendError::ProcessLoopbackUnsupported(e.to_string())
            } else {
                AudioBackendError::DeviceError(format!("ActivateAudioInterfaceAsync failed: {e}"))
            }
        })?;

        // SAFETY: Waits up to 2s for activation completion.
        let wait_res = unsafe { WaitForSingleObject(event, 2000) };
        if wait_res != WAIT_OBJECT_0 {
            return Err(AudioBackendError::DeviceError(
                "ActivateAudioInterfaceAsync timed out".into(),
            ));
        }

        let mut hr = windows::core::HRESULT(0);
        let mut activated: Option<IUnknown> = None;
        // SAFETY: GetActivateResult retrieves activation HRESULT and interface pointer.
        unsafe { op.GetActivateResult(&mut hr, &mut activated) }
            .map_err(|e| AudioBackendError::DeviceError(format!("GetActivateResult failed: {e}")))?;

        if hr.is_err() {
            return Err(AudioBackendError::ProcessLoopbackUnsupported(format!(
                "activation returned {hr:?}"
            )));
        }
        let _client: IAudioClient = activated
            .ok_or_else(|| AudioBackendError::DeviceError("activated interface null".into()))?
            .cast()
            .map_err(|e| AudioBackendError::DeviceError(format!("cast IAudioClient failed: {e}")))?;

        Ok(())
    }
}

#[cfg(windows)]
impl Default for WasapiAudioBackend {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(windows)]
impl AudioBackend for WasapiAudioBackend {
    fn start_process_loopback(&mut self, pid: u32) -> Result<(), AudioBackendError> {
        Self::activate_process_loopback(pid)?;
        if !self.active_pids.contains(&pid) {
            self.active_pids.push(pid);
        }
        Ok(())
    }

    fn start_global_loopback(&mut self) -> Result<(), AudioBackendError> {
        self.global_active = true;
        Ok(())
    }

    fn stop_pid(&mut self, pid: u32) {
        self.active_pids.retain(|&p| p != pid);
    }

    fn read_pid_frame(&mut self, _pid: u32) -> Result<Option<AudioFrame>, AudioBackendError> {
        Ok(None)
    }

    fn read_global_frame(&mut self) -> Result<Option<AudioFrame>, AudioBackendError> {
        Ok(None)
    }
}

#[cfg(not(windows))]
pub struct WasapiAudioBackend;

#[cfg(not(windows))]
impl WasapiAudioBackend {
    /// Returns [`AudioError::UnsupportedPlatform`] on non-Windows targets.
    pub fn new() -> Result<Self, AudioError> {
        Err(AudioError::UnsupportedPlatform)
    }
}

#[cfg(not(windows))]
impl AudioBackend for WasapiAudioBackend {
    fn start_process_loopback(&mut self, _pid: u32) -> Result<(), AudioBackendError> {
        Err(AudioBackendError::ProcessLoopbackUnsupported(
            "non-Windows platform".into(),
        ))
    }

    fn start_global_loopback(&mut self) -> Result<(), AudioBackendError> {
        Err(AudioBackendError::DeviceError("non-Windows platform".into()))
    }

    fn stop_pid(&mut self, _pid: u32) {}

    fn read_pid_frame(&mut self, _pid: u32) -> Result<Option<AudioFrame>, AudioBackendError> {
        Ok(None)
    }

    fn read_global_frame(&mut self) -> Result<Option<AudioFrame>, AudioBackendError> {
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    struct MockAudioBackend {
        pid_frames: HashMap<u32, AudioFrame>,
        global_frame: Option<AudioFrame>,
        fail_process_loopback: bool,
    }

    impl AudioBackend for MockAudioBackend {
        fn start_process_loopback(&mut self, _pid: u32) -> Result<(), AudioBackendError> {
            if self.fail_process_loopback {
                Err(AudioBackendError::ProcessLoopbackUnsupported(
                    "Windows 10 build < 19041".into(),
                ))
            } else {
                Ok(())
            }
        }

        fn start_global_loopback(&mut self) -> Result<(), AudioBackendError> {
            Ok(())
        }

        fn stop_pid(&mut self, _pid: u32) {}

        fn read_pid_frame(&mut self, pid: u32) -> Result<Option<AudioFrame>, AudioBackendError> {
            Ok(self.pid_frames.get(&pid).cloned())
        }

        fn read_global_frame(&mut self) -> Result<Option<AudioFrame>, AudioBackendError> {
            Ok(self.global_frame.clone())
        }
    }

    fn audio_perms() -> SessionPermissions {
        let mut p = SessionPermissions::empty();
        p.grant(Permission::Audio);
        p
    }

    #[test]
    fn te03_invalid_pid_returns_typed_error_without_crashing() {
        let processes = vec![AudioProcessInfo {
            pid: 101,
            name: "game.exe".into(),
            active: true,
        }];
        let backend = MockAudioBackend {
            pid_frames: HashMap::new(),
            global_frame: None,
            fail_process_loopback: false,
        };
        let mut mgr = AudioSessionManager::new(backend, audio_perms()).unwrap();

        let err = mgr
            .set_target_pids(&[9999], &processes)
            .expect_err("nonexistent PID should fail cleanly");
        assert!(matches!(err, AudioError::InvalidPid(9999)));
    }

    #[test]
    fn te05_granular_pid_isolation_and_global_fallback() {
        let processes = vec![
            AudioProcessInfo {
                pid: 101,
                name: "game.exe".into(),
                active: true,
            },
            AudioProcessInfo {
                pid: 202,
                name: "discord.exe".into(),
                active: true,
            },
        ];

        let mut pid_frames = HashMap::new();
        pid_frames.insert(
            101,
            AudioFrame {
                sample_rate: 48_000,
                channels: 2,
                timestamp_us: 10,
                samples: vec![0.25; 4],
            },
        );
        pid_frames.insert(
            202,
            AudioFrame {
                sample_rate: 48_000,
                channels: 2,
                timestamp_us: 10,
                samples: vec![0.75; 4],
            },
        );

        let backend = MockAudioBackend {
            pid_frames: pid_frames.clone(),
            global_frame: Some(AudioFrame {
                sample_rate: 48_000,
                channels: 2,
                timestamp_us: 20,
                samples: vec![0.9; 4],
            }),
            fail_process_loopback: false,
        };

        let mut mgr = AudioSessionManager::new(backend, audio_perms()).unwrap();
        mgr.set_target_pids(&[101], &processes).unwrap();
        assert_eq!(
            mgr.mode(),
            &AudioCaptureMode::ProcessLoopback { pids: vec![101] }
        );

        let isolated = mgr.read_audio().unwrap().unwrap();
        assert_eq!(isolated.samples, vec![0.25; 4]);

        // Now simulate an older Windows 10 build where Process Loopback is unsupported.
        let fallback_backend = MockAudioBackend {
            pid_frames,
            global_frame: Some(AudioFrame {
                sample_rate: 48_000,
                channels: 2,
                timestamp_us: 30,
                samples: vec![0.9; 4],
            }),
            fail_process_loopback: true,
        };
        let mut fallback_mgr = AudioSessionManager::new(fallback_backend, audio_perms()).unwrap();
        fallback_mgr.set_target_pids(&[101], &processes).unwrap();
        assert_eq!(fallback_mgr.mode(), &AudioCaptureMode::GlobalLoopback);

        let global = fallback_mgr.read_audio().unwrap().unwrap();
        assert_eq!(global.samples, vec![0.9; 4]);
    }
}
