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

        if pids.is_empty() {
            if let AudioCaptureMode::ProcessLoopback { pids: old_pids } = &self.mode {
                for &old in old_pids {
                    self.backend.stop_pid(old);
                }
            }
            self.backend
                .start_global_loopback()
                .map_err(|e| AudioError::Backend(e.to_string()))?;
            self.mode = AudioCaptureMode::GlobalLoopback;
            return Ok(());
        }

        let old_pids: Vec<u32> = match &self.mode {
            AudioCaptureMode::ProcessLoopback { pids: old } => old.clone(),
            AudioCaptureMode::GlobalLoopback => Vec::new(),
        };

        let mut newly_started = Vec::new();
        for &pid in pids {
            let was_active = old_pids.contains(&pid);
            match self.backend.start_process_loopback(pid) {
                Ok(()) => {
                    if !was_active {
                        newly_started.push(pid);
                    }
                }
                Err(err) => {
                    for started in newly_started {
                        self.backend.stop_pid(started);
                    }
                    for old in old_pids {
                        self.backend.stop_pid(old);
                    }
                    self.backend
                        .start_global_loopback()
                        .map_err(|e| AudioError::Backend(e.to_string()))?;
                    self.mode = AudioCaptureMode::GlobalLoopback;
                    return match err {
                        AudioBackendError::ProcessLoopbackUnsupported(_) => Ok(()),
                        AudioBackendError::DeviceError(_) => Err(AudioError::Backend(err.to_string())),
                    };
                }
            }
        }

        for old in old_pids {
            if !pids.contains(&old) {
                self.backend.stop_pid(old);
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

const OPUS_SAMPLE_RATE: u32 = 48_000;
const OPUS_CHANNELS: u16 = 2;
const OPUS_FRAME_SAMPLES: usize = 960 * 2;
const WAVE_FORMAT_IEEE_FLOAT: u16 = 3;

#[cfg(windows)]
struct CaptureStreamHandle {
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    rx: std::sync::mpsc::Receiver<AudioFrame>,
    thread: Option<std::thread::JoinHandle<()>>,
}

#[cfg(windows)]
impl Drop for CaptureStreamHandle {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

/// Windows WASAPI backend supporting both global loopback and Windows 10 2004+ / 11
/// `AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK`.
#[cfg(windows)]
pub struct WasapiAudioBackend {
    pid_streams: std::collections::HashMap<u32, CaptureStreamHandle>,
    global_stream: Option<CaptureStreamHandle>,
}

#[cfg(windows)]
impl WasapiAudioBackend {
    pub fn new() -> Self {
        Self {
            pid_streams: std::collections::HashMap::new(),
            global_stream: None,
        }
    }

    fn target_wave_format() -> windows::Win32::Media::Audio::WAVEFORMATEX {
        windows::Win32::Media::Audio::WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_IEEE_FLOAT,
            nChannels: OPUS_CHANNELS,
            nSamplesPerSec: OPUS_SAMPLE_RATE,
            nAvgBytesPerSec: OPUS_SAMPLE_RATE * (OPUS_CHANNELS as u32) * 4,
            nBlockAlign: OPUS_CHANNELS * 4,
            wBitsPerSample: 32,
            cbSize: 0,
        }
    }

    fn pump_capture_client(
        client: windows::Win32::Media::Audio::IAudioClient,
        stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
        tx: std::sync::mpsc::SyncSender<AudioFrame>,
        init_tx: std::sync::mpsc::SyncSender<Result<(), AudioBackendError>>,
    ) {
        use std::sync::atomic::Ordering;
        use std::time::{Duration, Instant};
        use windows::Win32::Media::Audio::{IAudioCaptureClient, AUDCLNT_BUFFERFLAGS_SILENT};

        // SAFETY: `client` is already initialized on this MTA thread.
        let capture: IAudioCaptureClient = match unsafe { client.GetService() } {
            Ok(c) => c,
            Err(e) => {
                let _ = init_tx.send(Err(AudioBackendError::DeviceError(format!(
                    "GetService(IAudioCaptureClient) failed: {e}"
                ))));
                return;
            }
        };

        if let Err(e) = unsafe { client.Start() } {
            let _ = init_tx.send(Err(AudioBackendError::DeviceError(format!(
                "IAudioClient::Start failed: {e}"
            ))));
            return;
        }

        let _ = init_tx.send(Ok(()));

        let mut acc: Vec<f32> = Vec::with_capacity(OPUS_FRAME_SAMPLES * 2);
        let start = Instant::now();

        while !stop.load(Ordering::Relaxed) {
            let mut read_any = false;
            loop {
                let packet_frames = unsafe { capture.GetNextPacketSize() }.unwrap_or(0);
                if packet_frames == 0 {
                    break;
                }
                read_any = true;
                let mut data_ptr: *mut u8 = std::ptr::null_mut();
                let mut num_frames: u32 = 0;
                let mut flags: u32 = 0;
                let hr = unsafe {
                    capture.GetBuffer(
                        &mut data_ptr,
                        &mut num_frames,
                        &mut flags,
                        None,
                        None,
                    )
                };
                if hr.is_err() {
                    break;
                }

                let sample_count = (num_frames as usize) * (OPUS_CHANNELS as usize);
                if (flags & (AUDCLNT_BUFFERFLAGS_SILENT.0 as u32)) != 0 || data_ptr.is_null() {
                    acc.resize(acc.len() + sample_count, 0.0);
                } else {
                    // SAFETY: `data_ptr` points to `num_frames` stereo f32 frames until ReleaseBuffer.
                    let slice = unsafe {
                        std::slice::from_raw_parts(data_ptr as *const f32, sample_count)
                    };
                    acc.extend_from_slice(slice);
                }
                let _ = unsafe { capture.ReleaseBuffer(num_frames) };

                while acc.len() >= OPUS_FRAME_SAMPLES {
                    let samples: Vec<f32> = acc.drain(..OPUS_FRAME_SAMPLES).collect();
                    let frame = AudioFrame {
                        sample_rate: OPUS_SAMPLE_RATE,
                        channels: OPUS_CHANNELS,
                        timestamp_us: start.elapsed().as_micros() as u64,
                        samples,
                    };
                    let _ = tx.try_send(frame);
                }
            }

            if !read_any {
                std::thread::sleep(Duration::from_millis(5));
            }
        }

        let _ = unsafe { client.Stop() };
    }

    fn spawn_global_capture() -> Result<CaptureStreamHandle, AudioBackendError> {
        use std::sync::atomic::AtomicBool;
        use std::sync::{mpsc, Arc};
        use windows::Win32::Media::Audio::{
            eConsole, eRender, IAudioClient, IMMDeviceEnumerator, MMDeviceEnumerator,
            AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
            AUDCLNT_STREAMFLAGS_LOOPBACK, AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
        };
        use windows::Win32::System::Com::{
            CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED,
        };

        let stop = Arc::new(AtomicBool::new(false));
        let stop_clone = Arc::clone(&stop);
        let (frame_tx, frame_rx) = mpsc::sync_channel::<AudioFrame>(24);
        let (init_tx, init_rx) = mpsc::sync_channel::<Result<(), AudioBackendError>>(1);

        let handle = std::thread::Builder::new()
            .name("zeropulse-wasapi-global".into())
            .spawn(move || {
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

                let init_res = (|| -> Result<IAudioClient, AudioBackendError> {
                    let enumerator: IMMDeviceEnumerator =
                        unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }.map_err(
                            |e| {
                                AudioBackendError::DeviceError(format!(
                                    "MMDeviceEnumerator failed: {e}"
                                ))
                            },
                        )?;
                    let device = unsafe { enumerator.GetDefaultAudioEndpoint(eRender, eConsole) }
                        .map_err(|e| {
                            AudioBackendError::DeviceError(format!(
                                "GetDefaultAudioEndpoint failed: {e}"
                            ))
                        })?;
                    let client: IAudioClient = unsafe { device.Activate(CLSCTX_ALL, None) }
                        .map_err(|e| {
                            AudioBackendError::DeviceError(format!(
                                "Activate(IAudioClient) failed: {e}"
                            ))
                        })?;
                    let fmt = Self::target_wave_format();
                    let flags = AUDCLNT_STREAMFLAGS_LOOPBACK
                        | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
                        | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
                    unsafe {
                        client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 200_000, 0, &fmt, None)
                    }
                    .map_err(|e| {
                        AudioBackendError::DeviceError(format!(
                            "IAudioClient::Initialize(global loopback) failed: {e}"
                        ))
                    })?;
                    Ok(client)
                })();

                match init_res {
                    Ok(client) => {
                        Self::pump_capture_client(client, stop_clone, frame_tx, init_tx);
                    }
                    Err(err) => {
                        let _ = init_tx.send(Err(err));
                    }
                }
            })
            .map_err(|e| AudioBackendError::DeviceError(format!("spawn failed: {e}")))?;

        match init_rx.recv() {
            Ok(Ok(())) => Ok(CaptureStreamHandle {
                stop,
                rx: frame_rx,
                thread: Some(handle),
            }),
            Ok(Err(e)) => {
                let _ = handle.join();
                Err(e)
            }
            Err(_) => {
                let _ = handle.join();
                Err(AudioBackendError::DeviceError(
                    "WASAPI global capture thread terminated during init".into(),
                ))
            }
        }
    }

    fn spawn_process_capture(pid: u32) -> Result<CaptureStreamHandle, AudioBackendError> {
        use std::sync::atomic::AtomicBool;
        use std::sync::{mpsc, Arc};
        use windows::Win32::Media::Audio::{
            AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
            AUDCLNT_STREAMFLAGS_LOOPBACK, AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
        };
        use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

        let stop = Arc::new(AtomicBool::new(false));
        let stop_clone = Arc::clone(&stop);
        let (frame_tx, frame_rx) = mpsc::sync_channel::<AudioFrame>(24);
        let (init_tx, init_rx) = mpsc::sync_channel::<Result<(), AudioBackendError>>(1);

        let handle = std::thread::Builder::new()
            .name(format!("zeropulse-wasapi-pid-{pid}"))
            .spawn(move || {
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

                let init_res = (|| -> Result<windows::Win32::Media::Audio::IAudioClient, AudioBackendError> {
                    let client = Self::activate_process_loopback_client(pid)?;
                    let fmt = Self::target_wave_format();
                    let flags = AUDCLNT_STREAMFLAGS_LOOPBACK
                        | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
                        | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
                    unsafe {
                        client.Initialize(
                            AUDCLNT_SHAREMODE_SHARED,
                            flags,
                            200_000,
                            0,
                            &fmt,
                            None,
                        )
                    }
                    .map_err(|e| {
                        AudioBackendError::DeviceError(format!(
                            "IAudioClient::Initialize(process loopback) failed: {e}"
                        ))
                    })?;
                    Ok(client)
                })();

                match init_res {
                    Ok(client) => {
                        Self::pump_capture_client(client, stop_clone, frame_tx, init_tx);
                    }
                    Err(err) => {
                        let _ = init_tx.send(Err(err));
                    }
                }
            })
            .map_err(|e| AudioBackendError::DeviceError(format!("spawn failed: {e}")))?;

        match init_rx.recv() {
            Ok(Ok(())) => Ok(CaptureStreamHandle {
                stop,
                rx: frame_rx,
                thread: Some(handle),
            }),
            Ok(Err(e)) => {
                let _ = handle.join();
                Err(e)
            }
            Err(_) => {
                let _ = handle.join();
                Err(AudioBackendError::DeviceError(
                    "WASAPI process capture thread terminated during init".into(),
                ))
            }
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
        use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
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
        Self::activate_process_loopback_client(pid).map(|_| ())
    }

    fn activate_process_loopback_client(
        pid: u32,
    ) -> Result<windows::Win32::Media::Audio::IAudioClient, AudioBackendError> {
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
        use windows::Win32::System::Com::{CoTaskMemAlloc, IAgileObject, IAgileObject_Impl, BLOB};
        use windows::Win32::System::Threading::{CreateEventW, SetEvent, WaitForSingleObject};
        use windows::Win32::System::Variant::VT_BLOB;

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

        #[implement(IActivateAudioInterfaceCompletionHandler, IAgileObject)]
        struct CompletionHandler(HANDLE);

        impl IAgileObject_Impl for CompletionHandler_Impl {}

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
        let client: IAudioClient = activated
            .ok_or_else(|| AudioBackendError::DeviceError("activated interface null".into()))?
            .cast()
            .map_err(|e| AudioBackendError::DeviceError(format!("cast IAudioClient failed: {e}")))?;

        Ok(client)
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
        if self.pid_streams.contains_key(&pid) {
            self.global_stream = None;
            return Ok(());
        }
        let stream = Self::spawn_process_capture(pid)?;
        self.pid_streams.insert(pid, stream);
        self.global_stream = None;
        Ok(())
    }

    fn start_global_loopback(&mut self) -> Result<(), AudioBackendError> {
        self.pid_streams.clear();
        if self.global_stream.is_some() {
            return Ok(());
        }
        self.global_stream = Some(Self::spawn_global_capture()?);
        Ok(())
    }

    fn stop_pid(&mut self, pid: u32) {
        self.pid_streams.remove(&pid);
    }

    fn read_pid_frame(&mut self, pid: u32) -> Result<Option<AudioFrame>, AudioBackendError> {
        let Some(stream) = self.pid_streams.get(&pid) else {
            return Ok(None);
        };
        match stream.rx.try_recv() {
            Ok(frame) => Ok(Some(frame)),
            Err(std::sync::mpsc::TryRecvError::Empty) => Ok(None),
            Err(std::sync::mpsc::TryRecvError::Disconnected) => Err(AudioBackendError::DeviceError(
                format!("WASAPI process capture thread for PID {pid} disconnected"),
            )),
        }
    }

    fn read_global_frame(&mut self) -> Result<Option<AudioFrame>, AudioBackendError> {
        let Some(stream) = &self.global_stream else {
            return Ok(None);
        };
        match stream.rx.try_recv() {
            Ok(frame) => Ok(Some(frame)),
            Err(std::sync::mpsc::TryRecvError::Empty) => Ok(None),
            Err(std::sync::mpsc::TryRecvError::Disconnected) => Err(AudioBackendError::DeviceError(
                "WASAPI global capture thread disconnected".into(),
            )),
        }
    }
}

/// Low-latency Windows WASAPI audio playback backend for the receiving Client.
#[cfg(windows)]
pub struct WasapiPlaybackBackend {
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    tx: std::sync::mpsc::SyncSender<AudioFrame>,
    thread: Option<std::thread::JoinHandle<()>>,
}

#[cfg(windows)]
impl WasapiPlaybackBackend {
    pub fn new() -> Result<Self, AudioBackendError> {
        use std::collections::VecDeque;
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::{mpsc, Arc};
        use std::time::Duration;
        use windows::Win32::Media::Audio::{
            eConsole, eRender, IAudioClient, IAudioRenderClient, IMMDeviceEnumerator,
            MMDeviceEnumerator, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
            AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
        };
        use windows::Win32::System::Com::{
            CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED,
        };

        let stop = Arc::new(AtomicBool::new(false));
        let stop_clone = Arc::clone(&stop);
        let (tx, rx) = mpsc::sync_channel::<AudioFrame>(24);
        let (init_tx, init_rx) = mpsc::sync_channel::<Result<(), AudioBackendError>>(1);

        let handle = std::thread::Builder::new()
            .name("zeropulse-wasapi-playback".into())
            .spawn(move || {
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

                let init_res = (|| -> Result<(IAudioClient, IAudioRenderClient, u32), AudioBackendError> {
                    let enumerator: IMMDeviceEnumerator =
                        unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }.map_err(
                            |e| {
                                AudioBackendError::DeviceError(format!(
                                    "MMDeviceEnumerator failed: {e}"
                                ))
                            },
                        )?;
                    let device = unsafe { enumerator.GetDefaultAudioEndpoint(eRender, eConsole) }
                        .map_err(|e| {
                            AudioBackendError::DeviceError(format!(
                                "GetDefaultAudioEndpoint failed: {e}"
                            ))
                        })?;
                    let client: IAudioClient = unsafe { device.Activate(CLSCTX_ALL, None) }
                        .map_err(|e| {
                            AudioBackendError::DeviceError(format!(
                                "Activate(IAudioClient) failed: {e}"
                            ))
                        })?;
                    let fmt = WasapiAudioBackend::target_wave_format();
                    let flags = AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
                        | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
                    unsafe {
                        client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 600_000, 0, &fmt, None)
                    }
                    .map_err(|e| {
                        AudioBackendError::DeviceError(format!(
                            "IAudioClient::Initialize(playback) failed: {e}"
                        ))
                    })?;
                    let buffer_frames = unsafe { client.GetBufferSize() }.map_err(|e| {
                        AudioBackendError::DeviceError(format!("GetBufferSize failed: {e}"))
                    })?;
                    let render: IAudioRenderClient =
                        unsafe { client.GetService() }.map_err(|e| {
                            AudioBackendError::DeviceError(format!(
                                "GetService(IAudioRenderClient) failed: {e}"
                            ))
                        })?;
                    unsafe { client.Start() }.map_err(|e| {
                        AudioBackendError::DeviceError(format!("IAudioClient::Start failed: {e}"))
                    })?;
                    Ok((client, render, buffer_frames))
                })();

                let (client, render, buffer_frames) = match init_res {
                    Ok(v) => {
                        let _ = init_tx.send(Ok(()));
                        v
                    }
                    Err(err) => {
                        let _ = init_tx.send(Err(err));
                        return;
                    }
                };

                let mut pending: VecDeque<f32> = VecDeque::with_capacity(OPUS_FRAME_SAMPLES * 4);
                let max_pending = OPUS_FRAME_SAMPLES * 6;

                while !stop_clone.load(Ordering::Relaxed) {
                    while let Ok(frame) = rx.try_recv() {
                        pending.extend(frame.samples);
                        while pending.len() > max_pending {
                            pending.drain(..OPUS_FRAME_SAMPLES);
                        }
                    }

                    let available_frames = pending.len() / (OPUS_CHANNELS as usize);
                    if available_frames > 0 {
                        let padding = unsafe { client.GetCurrentPadding() }.unwrap_or(buffer_frames);
                        let free_frames = buffer_frames.saturating_sub(padding) as usize;
                        let to_write = available_frames.min(free_frames);
                        if to_write > 0 {
                            if let Ok(ptr) = unsafe { render.GetBuffer(to_write as u32) } {
                                let sample_count = to_write * (OPUS_CHANNELS as usize);
                                // SAFETY: `ptr` points to `to_write` stereo f32 frames until ReleaseBuffer.
                                let out = unsafe {
                                    std::slice::from_raw_parts_mut(ptr as *mut f32, sample_count)
                                };
                                for dst in out.iter_mut() {
                                    *dst = pending.pop_front().unwrap_or(0.0);
                                }
                                let _ = unsafe { render.ReleaseBuffer(to_write as u32, 0) };
                            }
                        }
                    }

                    std::thread::sleep(Duration::from_millis(4));
                }

                let _ = unsafe { client.Stop() };
            })
            .map_err(|e| AudioBackendError::DeviceError(format!("spawn failed: {e}")))?;

        match init_rx.recv() {
            Ok(Ok(())) => Ok(Self {
                stop,
                tx,
                thread: Some(handle),
            }),
            Ok(Err(e)) => {
                let _ = handle.join();
                Err(e)
            }
            Err(_) => {
                let _ = handle.join();
                Err(AudioBackendError::DeviceError(
                    "WASAPI playback thread terminated during init".into(),
                ))
            }
        }
    }

    pub fn push_frame(&self, frame: AudioFrame) {
        let _ = self.tx.try_send(frame);
    }
}

#[cfg(windows)]
impl Drop for WasapiPlaybackBackend {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

#[cfg(not(windows))]
pub struct WasapiPlaybackBackend {
    buffer: std::sync::Arc<std::sync::Mutex<std::collections::VecDeque<f32>>>,
    _stream: cpal::Stream,
}

#[cfg(not(windows))]
impl WasapiPlaybackBackend {
    pub fn new() -> Result<Self, AudioBackendError> {
        use std::collections::VecDeque;
        use std::sync::{Arc, Mutex};
        use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

        let host = cpal::default_host();
        let device = host
            .default_output_device()
            .ok_or_else(|| AudioBackendError::DeviceError("no default audio output device".into()))?;

        let config = cpal::StreamConfig {
            channels: OPUS_CHANNELS,
            sample_rate: cpal::SampleRate(OPUS_SAMPLE_RATE),
            buffer_size: cpal::BufferSize::Default,
        };

        let buffer: Arc<Mutex<VecDeque<f32>>> =
            Arc::new(Mutex::new(VecDeque::with_capacity(OPUS_FRAME_SAMPLES * 4)));
        let buf_clone = Arc::clone(&buffer);

        let stream = device
            .build_output_stream(
                &config,
                move |data: &mut [f32], _: &cpal::OutputCallbackInfo| {
                    if let Ok(mut guard) = buf_clone.lock() {
                        for sample in data.iter_mut() {
                            *sample = guard.pop_front().unwrap_or(0.0);
                        }
                    } else {
                        data.fill(0.0);
                    }
                },
                |err| {
                    eprintln!("ZeroPulse Linux audio stream error: {err}");
                },
                None,
            )
            .map_err(|e| AudioBackendError::DeviceError(format!("cpal build_output_stream failed: {e}")))?;

        stream
            .play()
            .map_err(|e| AudioBackendError::DeviceError(format!("cpal stream.play failed: {e}")))?;

        Ok(Self {
            buffer,
            _stream: stream,
        })
    }

    pub fn push_frame(&self, frame: AudioFrame) {
        let max_pending = OPUS_FRAME_SAMPLES * 6;
        if let Ok(mut guard) = self.buffer.lock() {
            guard.extend(frame.samples);
            while guard.len() > max_pending {
                guard.drain(..OPUS_FRAME_SAMPLES);
            }
        }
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

    struct FailingDeviceMockBackend {
        fail_pids: Vec<u32>,
        started_pids: Vec<u32>,
        stopped_pids: Vec<u32>,
        global_active: bool,
        global_frame: Option<AudioFrame>,
        disconnect_pid_read: bool,
    }

    impl AudioBackend for FailingDeviceMockBackend {
        fn start_process_loopback(&mut self, pid: u32) -> Result<(), AudioBackendError> {
            if self.fail_pids.contains(&pid) {
                Err(AudioBackendError::DeviceError(format!(
                    "AUDCLNT_E_UNSUPPORTED_FORMAT for PID {pid}"
                )))
            } else {
                self.global_active = false;
                if !self.started_pids.contains(&pid) {
                    self.started_pids.push(pid);
                }
                Ok(())
            }
        }

        fn start_global_loopback(&mut self) -> Result<(), AudioBackendError> {
            self.started_pids.clear();
            self.global_active = true;
            Ok(())
        }

        fn stop_pid(&mut self, pid: u32) {
            self.started_pids.retain(|&p| p != pid);
            self.stopped_pids.push(pid);
        }

        fn read_pid_frame(&mut self, pid: u32) -> Result<Option<AudioFrame>, AudioBackendError> {
            if self.disconnect_pid_read {
                return Err(AudioBackendError::DeviceError(format!(
                    "WASAPI process capture thread for PID {pid} disconnected"
                )));
            }
            Ok(None)
        }

        fn read_global_frame(&mut self) -> Result<Option<AudioFrame>, AudioBackendError> {
            if self.global_active {
                Ok(self.global_frame.clone())
            } else {
                Ok(None)
            }
        }
    }

    #[test]
    fn tr01_device_error_preserves_global_loopback() {
        let processes = vec![AudioProcessInfo {
            pid: 101,
            name: "game.exe".into(),
            active: true,
        }];
        let backend = FailingDeviceMockBackend {
            fail_pids: vec![101],
            started_pids: Vec::new(),
            stopped_pids: Vec::new(),
            global_active: false,
            global_frame: Some(AudioFrame {
                sample_rate: 48_000,
                channels: 2,
                timestamp_us: 42,
                samples: vec![0.5; 4],
            }),
            disconnect_pid_read: false,
        };
        let mut mgr = AudioSessionManager::new(backend, audio_perms()).unwrap();
        let err = mgr
            .set_target_pids(&[101], &processes)
            .expect_err("DeviceError should be reported");
        assert!(matches!(err, AudioError::Backend(_)));
        assert_eq!(mgr.mode(), &AudioCaptureMode::GlobalLoopback);

        let frame = mgr
            .read_audio()
            .unwrap()
            .expect("global loopback must remain active after DeviceError");
        assert_eq!(frame.samples, vec![0.5; 4]);
    }

    #[test]
    fn te01_multi_pid_partial_failure_cleans_up_and_preserves_global() {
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
        let backend = FailingDeviceMockBackend {
            fail_pids: vec![202],
            started_pids: Vec::new(),
            stopped_pids: Vec::new(),
            global_active: false,
            global_frame: Some(AudioFrame {
                sample_rate: 48_000,
                channels: 2,
                timestamp_us: 50,
                samples: vec![0.3; 4],
            }),
            disconnect_pid_read: false,
        };
        let mut mgr = AudioSessionManager::new(backend, audio_perms()).unwrap();
        let err = mgr
            .set_target_pids(&[101, 202], &processes)
            .expect_err("partial failure should return Backend error");
        assert!(matches!(err, AudioError::Backend(_)));
        assert_eq!(mgr.mode(), &AudioCaptureMode::GlobalLoopback);
        assert!(mgr.backend.stopped_pids.contains(&101));
        assert!(mgr.backend.started_pids.is_empty());
        assert!(mgr.backend.global_active);
    }

    #[test]
    fn tr03_disconnected_pid_read_returns_audio_failure() {
        let processes = vec![AudioProcessInfo {
            pid: 101,
            name: "game.exe".into(),
            active: true,
        }];
        let backend = FailingDeviceMockBackend {
            fail_pids: Vec::new(),
            started_pids: Vec::new(),
            stopped_pids: Vec::new(),
            global_active: false,
            global_frame: None,
            disconnect_pid_read: true,
        };
        let mut mgr = AudioSessionManager::new(backend, audio_perms()).unwrap();
        mgr.set_target_pids(&[101], &processes).unwrap();
        let err = mgr
            .read_audio()
            .expect_err("disconnected capture channel should surface PlatformError");
        assert!(matches!(err, PlatformError::AudioFailure(_)));
    }
}
