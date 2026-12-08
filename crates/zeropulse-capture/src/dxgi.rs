#[cfg(windows)]
use std::time::{SystemTime, UNIX_EPOCH};
use thiserror::Error;
use zeropulse_core::{
    CapturedFrame, Permission, PermissionError, PlatformError, ScreenCapture, SessionPermissions,
};

/// Errors produced by `zeropulse-capture`.
#[derive(Debug, Error)]
pub enum CaptureError {
    #[error("capture is only supported on Windows 10/11")]
    UnsupportedPlatform,
    #[error("permission denied: {0}")]
    Permission(#[from] PermissionError),
    #[error("monitor index {0} not found")]
    MonitorNotFound(usize),
    #[error("failed to initialize DXGI/D3D11 device: {0}")]
    DeviceInit(String),
    #[error("desktop duplication failed: {0}")]
    Duplication(String),
}

impl From<CaptureError> for PlatformError {
    fn from(err: CaptureError) -> Self {
        PlatformError::CaptureUnavailable(err.to_string())
    }
}

/// Low-level errors returned by a [`FrameDuplicator`] implementation.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum DuplicatorError {
    #[error("DXGI_ERROR_ACCESS_LOST")]
    AccessLost,
    #[error("acquire frame timed out")]
    WaitTimeout,
    #[error("duplicator device error: {0}")]
    DeviceError(String),
}

/// Cursor bitmap shape metadata when updated by the OS.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CursorShape {
    pub width: u32,
    pub height: u32,
    pub pitch: u32,
    pub shape_type: u32,
    pub data: Vec<u8>,
}

/// Latest mouse cursor state captured alongside a desktop frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CursorInfo {
    pub visible: bool,
    pub x: i32,
    pub y: i32,
    pub shape: Option<CursorShape>,
}

/// Configuration for [`CaptureSession`].
#[derive(Debug, Clone, Copy)]
pub struct CaptureConfig {
    pub monitor_index: usize,
    pub max_access_lost_retries: u32,
}

impl Default for CaptureConfig {
    fn default() -> Self {
        Self {
            monitor_index: 0,
            max_access_lost_retries: 3,
        }
    }
}

/// Abstraction over frame duplication so DXGI can be mocked in unit tests.
pub trait FrameDuplicator {
    fn acquire_frame(&mut self, timeout_ms: u32) -> Result<Option<CapturedFrame>, DuplicatorError>;
    fn last_cursor(&self) -> Option<&CursorInfo>;
    fn reinitialize(&mut self, monitor_index: usize) -> Result<(), DuplicatorError>;
    fn monitor_index(&self) -> usize;
}

/// High-level screen capture session enforcing `Permission::ViewScreen` and
/// automatic recovery from `DXGI_ERROR_ACCESS_LOST`.
pub struct CaptureSession<D: FrameDuplicator> {
    duplicator: D,
    max_retries: u32,
}

impl<D: FrameDuplicator> CaptureSession<D> {
    /// Creates a new capture session after verifying [`Permission::ViewScreen`].
    pub fn new(
        duplicator: D,
        permissions: SessionPermissions,
        config: CaptureConfig,
    ) -> Result<Self, CaptureError> {
        permissions.require(Permission::ViewScreen)?;
        Ok(Self {
            duplicator,
            max_retries: config.max_access_lost_retries.max(1),
        })
    }

    /// Switches capture to another monitor index.
    pub fn switch_monitor(&mut self, monitor_index: usize) -> Result<(), CaptureError> {
        self.duplicator
            .reinitialize(monitor_index)
            .map_err(|e| CaptureError::Duplication(e.to_string()))
    }

    /// Returns the most recent cursor state if available.
    pub fn last_cursor(&self) -> Option<&CursorInfo> {
        self.duplicator.last_cursor()
    }

    /// Returns the active monitor index.
    pub fn monitor_index(&self) -> usize {
        self.duplicator.monitor_index()
    }
}

impl<D: FrameDuplicator> ScreenCapture for CaptureSession<D> {
    fn capture_frame(&mut self, timeout_ms: u32) -> Result<Option<CapturedFrame>, PlatformError> {
        let mut attempts = 0;
        loop {
            match self.duplicator.acquire_frame(timeout_ms) {
                Ok(frame) => return Ok(frame),
                Err(DuplicatorError::WaitTimeout) => return Ok(None),
                Err(DuplicatorError::AccessLost) => {
                    attempts += 1;
                    if attempts > self.max_retries {
                        return Err(PlatformError::CaptureUnavailable(
                            "DXGI_ERROR_ACCESS_LOST persisted after retries".to_string(),
                        ));
                    }
                    let target_monitor = self.duplicator.monitor_index();
                    self.duplicator.reinitialize(target_monitor).map_err(|e| {
                        PlatformError::CaptureUnavailable(format!(
                            "failed to reinitialize after ACCESS_LOST: {e}"
                        ))
                    })?;
                }
                Err(DuplicatorError::DeviceError(msg)) => {
                    return Err(PlatformError::CaptureUnavailable(msg));
                }
            }
        }
    }
}

#[cfg(windows)]
fn current_timestamp_us() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_micros() as u64)
        .unwrap_or(0)
}

/// Windows DXGI Desktop Duplication implementation using `windows-rs` COM RAII wrappers.
#[cfg(windows)]
pub struct DxgiDuplicator {
    device: windows::Win32::Graphics::Direct3D11::ID3D11Device,
    context: windows::Win32::Graphics::Direct3D11::ID3D11DeviceContext,
    duplication: Option<windows::Win32::Graphics::Dxgi::IDXGIOutputDuplication>,
    staging: Option<windows::Win32::Graphics::Direct3D11::ID3D11Texture2D>,
    monitor_index: usize,
    width: u32,
    height: u32,
    last_cursor: Option<CursorInfo>,
    frame_acquired: bool,
    needs_initial_frame: bool,
}

#[cfg(windows)]
impl DxgiDuplicator {
    /// Initializes D3D11 and `IDXGIOutputDuplication` for the given desktop monitor index.
    pub fn new(monitor_index: usize) -> Result<Self, CaptureError> {
        use windows::Win32::Foundation::HMODULE;
        use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
        use windows::Win32::Graphics::Direct3D11::{
            D3D11CreateDevice, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION,
        };

        let mut device = None;
        let mut context = None;
        // SAFETY: D3D11CreateDevice creates an owned device and immediate context.
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
        }
        .map_err(|e| CaptureError::DeviceInit(format!("D3D11CreateDevice failed: {e}")))?;

        let device =
            device.ok_or_else(|| CaptureError::DeviceInit("D3D11 device was null".into()))?;
        let context =
            context.ok_or_else(|| CaptureError::DeviceInit("D3D11 context was null".into()))?;

        let mut dup = Self {
            device,
            context,
            duplication: None,
            staging: None,
            monitor_index,
            width: 0,
            height: 0,
            last_cursor: None,
            frame_acquired: false,
            needs_initial_frame: true,
        };
        dup.reinitialize(monitor_index)
            .map_err(|e| CaptureError::Duplication(e.to_string()))?;
        Ok(dup)
    }

    fn ensure_staging_texture(
        &mut self,
        width: u32,
        height: u32,
    ) -> Result<windows::Win32::Graphics::Direct3D11::ID3D11Texture2D, DuplicatorError> {
        use windows::Win32::Graphics::Direct3D11::{
            D3D11_CPU_ACCESS_READ, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
        };
        use windows::Win32::Graphics::Dxgi::Common::{
            DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC,
        };

        if let Some(tex) = &self.staging {
            if self.width == width && self.height == height {
                return Ok(tex.clone());
            }
        }

        let desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            MiscFlags: 0,
        };

        let mut staging = None;
        // SAFETY: CreateTexture2D writes an owned ID3D11Texture2D for valid stack-allocated desc.
        unsafe { self.device.CreateTexture2D(&desc, None, Some(&mut staging)) }
            .map_err(|e| DuplicatorError::DeviceError(format!("CreateTexture2D failed: {e}")))?;

        let staging = staging
            .ok_or_else(|| DuplicatorError::DeviceError("staging texture was null".into()))?;
        self.width = width;
        self.height = height;
        self.staging = Some(staging.clone());
        Ok(staging)
    }

    fn release_frame_if_held(&mut self) {
        if self.frame_acquired {
            if let Some(dup) = &self.duplication {
                // SAFETY: ReleaseFrame balances a successful AcquireNextFrame call.
                let _ = unsafe { dup.ReleaseFrame() };
            }
            self.frame_acquired = false;
        }
    }
}

#[cfg(windows)]
impl Drop for DxgiDuplicator {
    fn drop(&mut self) {
        self.release_frame_if_held();
    }
}

#[cfg(windows)]
impl FrameDuplicator for DxgiDuplicator {
    fn acquire_frame(&mut self, timeout_ms: u32) -> Result<Option<CapturedFrame>, DuplicatorError> {
        use windows::core::Interface;
        use windows::Win32::Graphics::Direct3D11::{
            ID3D11Texture2D, D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ,
        };
        use windows::Win32::Graphics::Dxgi::{
            DXGI_ERROR_ACCESS_LOST, DXGI_ERROR_WAIT_TIMEOUT, DXGI_OUTDUPL_FRAME_INFO,
        };

        self.release_frame_if_held();

        let dup = self
            .duplication
            .as_ref()
            .ok_or_else(|| DuplicatorError::DeviceError("duplication not initialized".into()))?
            .clone();

        let mut frame_info = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut resource = None;

        // SAFETY: AcquireNextFrame populates stack frame_info and an owned IDXGIResource.
        let acquire_res = unsafe { dup.AcquireNextFrame(timeout_ms, &mut frame_info, &mut resource) };
        match acquire_res {
            Ok(()) => self.frame_acquired = true,
            Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => return Ok(None),
            Err(e) if e.code() == DXGI_ERROR_ACCESS_LOST => return Err(DuplicatorError::AccessLost),
            Err(e) => {
                return Err(DuplicatorError::DeviceError(format!(
                    "AcquireNextFrame failed: {e}"
                )))
            }
        }

        if frame_info.LastMouseUpdateTime != 0 {
            let prev_shape = self.last_cursor.as_ref().and_then(|c| c.shape.clone());
            self.last_cursor = Some(CursorInfo {
                visible: frame_info.PointerPosition.Visible.as_bool(),
                x: frame_info.PointerPosition.Position.x,
                y: frame_info.PointerPosition.Position.y,
                shape: prev_shape,
            });
        }

        if frame_info.LastPresentTime == 0 && !self.needs_initial_frame {
            self.release_frame_if_held();
            return Ok(None);
        }

        let resource = resource.ok_or_else(|| {
            self.release_frame_if_held();
            DuplicatorError::DeviceError("acquired resource was null".into())
        })?;

        let texture: ID3D11Texture2D = resource.cast().map_err(|e| {
            self.release_frame_if_held();
            DuplicatorError::DeviceError(format!("cast to ID3D11Texture2D failed: {e}"))
        })?;

        let mut desc = Default::default();
        // SAFETY: GetDesc reads texture metadata into valid stack struct.
        unsafe { texture.GetDesc(&mut desc) };

        let staging = match self.ensure_staging_texture(desc.Width, desc.Height) {
            Ok(s) => s,
            Err(e) => {
                self.release_frame_if_held();
                return Err(e);
            }
        };

        // SAFETY: Both textures are created on the same device with matching dimensions/format.
        unsafe { self.context.CopyResource(&staging, &texture) };

        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        // SAFETY: Map locks staging texture for CPU read; Unmap is called immediately after copy.
        if let Err(e) = unsafe { self.context.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped)) }
        {
            self.release_frame_if_held();
            return Err(DuplicatorError::DeviceError(format!("Map failed: {e}")));
        }

        let row_bytes = (desc.Width as usize) * 4;
        let row_pitch = mapped.RowPitch as usize;
        let mut data = Vec::with_capacity(row_bytes * (desc.Height as usize));

        // SAFETY: mapped.pData is valid for `desc.Height` rows of `row_pitch` bytes while mapped.
        unsafe {
            let src_base = mapped.pData as *const u8;
            for y in 0..(desc.Height as usize) {
                let row_ptr = src_base.add(y * row_pitch);
                let slice = std::slice::from_raw_parts(row_ptr, row_bytes);
                data.extend_from_slice(slice);
            }
            self.context.Unmap(&staging, 0);
        }

        self.release_frame_if_held();
        self.needs_initial_frame = false;

        Ok(Some(CapturedFrame {
            width: desc.Width,
            height: desc.Height,
            stride: row_bytes as u32,
            timestamp_us: current_timestamp_us(),
            data,
        }))
    }

    fn last_cursor(&self) -> Option<&CursorInfo> {
        self.last_cursor.as_ref()
    }

    fn reinitialize(&mut self, monitor_index: usize) -> Result<(), DuplicatorError> {
        use windows::core::Interface;
        use windows::Win32::Graphics::Dxgi::{
            IDXGIDevice, IDXGIOutput1, DXGI_ERROR_NOT_FOUND,
        };

        self.release_frame_if_held();
        self.duplication = None;

        let dxgi_device: IDXGIDevice = self
            .device
            .cast()
            .map_err(|e| DuplicatorError::DeviceError(format!("cast IDXGIDevice failed: {e}")))?;
        // SAFETY: GetAdapter returns the parent IDXGIAdapter for this device.
        let adapter = unsafe { dxgi_device.GetAdapter() }
            .map_err(|e| DuplicatorError::DeviceError(format!("GetAdapter failed: {e}")))?;

        let mut desktop_idx = 0usize;
        let mut output_idx = 0u32;

        loop {
            // SAFETY: EnumOutputs returns an owned IDXGIOutput or DXGI_ERROR_NOT_FOUND.
            let output = match unsafe { adapter.EnumOutputs(output_idx) } {
                Ok(o) => o,
                Err(e) if e.code() == DXGI_ERROR_NOT_FOUND => {
                    return Err(DuplicatorError::DeviceError(format!(
                        "monitor index {monitor_index} not found"
                    )))
                }
                Err(e) => {
                    return Err(DuplicatorError::DeviceError(format!(
                        "EnumOutputs failed: {e}"
                    )))
                }
            };

            // SAFETY: GetDesc writes output metadata into stack struct.
            let desc = unsafe { output.GetDesc() }
                .map_err(|e| DuplicatorError::DeviceError(format!("GetDesc failed: {e}")))?;

            if desc.AttachedToDesktop.as_bool() {
                if desktop_idx == monitor_index {
                    let output1: IDXGIOutput1 = output.cast().map_err(|e| {
                        DuplicatorError::DeviceError(format!("cast IDXGIOutput1 failed: {e}"))
                    })?;
                    // SAFETY: DuplicateOutput creates an owned IDXGIOutputDuplication.
                    let dup = unsafe { output1.DuplicateOutput(&self.device) }.map_err(|e| {
                        DuplicatorError::DeviceError(format!("DuplicateOutput failed: {e}"))
                    })?;
                    self.duplication = Some(dup);
                    self.monitor_index = monitor_index;
                    self.needs_initial_frame = true;
                    return Ok(());
                }
                desktop_idx += 1;
            }
            output_idx += 1;
        }
    }

    fn monitor_index(&self) -> usize {
        self.monitor_index
    }
}

/// Stub duplicator for non-Windows targets so workspace tests compile cleanly.
#[cfg(not(windows))]
pub struct DxgiDuplicator;

#[cfg(not(windows))]
impl DxgiDuplicator {
    pub fn new(_monitor_index: usize) -> Result<Self, CaptureError> {
        Err(CaptureError::UnsupportedPlatform)
    }
}

#[cfg(not(windows))]
impl FrameDuplicator for DxgiDuplicator {
    fn acquire_frame(&mut self, _timeout_ms: u32) -> Result<Option<CapturedFrame>, DuplicatorError> {
        Err(DuplicatorError::DeviceError("unsupported platform".into()))
    }

    fn last_cursor(&self) -> Option<&CursorInfo> {
        None
    }

    fn reinitialize(&mut self, _monitor_index: usize) -> Result<(), DuplicatorError> {
        Err(DuplicatorError::DeviceError("unsupported platform".into()))
    }

    fn monitor_index(&self) -> usize {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    struct MockDuplicator {
        monitor: usize,
        responses: VecDeque<Result<Option<CapturedFrame>, DuplicatorError>>,
        reinit_calls: usize,
        cursor: Option<CursorInfo>,
    }

    impl FrameDuplicator for MockDuplicator {
        fn acquire_frame(
            &mut self,
            _timeout_ms: u32,
        ) -> Result<Option<CapturedFrame>, DuplicatorError> {
            self.responses.pop_front().unwrap_or(Ok(None))
        }

        fn last_cursor(&self) -> Option<&CursorInfo> {
            self.cursor.as_ref()
        }

        fn reinitialize(&mut self, monitor_index: usize) -> Result<(), DuplicatorError> {
            self.monitor = monitor_index;
            self.reinit_calls += 1;
            Ok(())
        }

        fn monitor_index(&self) -> usize {
            self.monitor
        }
    }

    #[test]
    fn requires_view_screen_permission() {
        let mock = MockDuplicator {
            monitor: 0,
            responses: VecDeque::new(),
            reinit_calls: 0,
            cursor: None,
        };
        let err = CaptureSession::new(mock, SessionPermissions::empty(), CaptureConfig::default())
            .err()
            .expect("missing ViewScreen permission should fail");
        assert!(matches!(
            err,
            CaptureError::Permission(PermissionError::PermissionDenied(Permission::ViewScreen))
        ));
    }

    #[test]
    fn te04_access_lost_triggers_automatic_reinit() {
        let expected = CapturedFrame {
            width: 4,
            height: 2,
            stride: 16,
            timestamp_us: 1234,
            data: vec![0xAA; 32],
        };
        let mock = MockDuplicator {
            monitor: 0,
            responses: VecDeque::from([
                Err(DuplicatorError::AccessLost),
                Ok(Some(expected.clone())),
            ]),
            reinit_calls: 0,
            cursor: None,
        };

        let mut perms = SessionPermissions::empty();
        perms.grant(Permission::ViewScreen);
        let mut session = CaptureSession::new(mock, perms, CaptureConfig::default()).unwrap();

        let frame = session
            .capture_frame(16)
            .expect("ACCESS_LOST should recover transparently")
            .expect("recovered frame should be returned");
        assert_eq!(frame.width, expected.width);
        assert_eq!(frame.height, expected.height);
        assert_eq!(session.duplicator.reinit_calls, 1);

        session.switch_monitor(1).unwrap();
        assert_eq!(session.monitor_index(), 1);
        assert_eq!(session.duplicator.reinit_calls, 2);
    }
}
