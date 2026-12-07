pub mod dxgi;
pub mod monitor;

pub use dxgi::{
    CaptureConfig, CaptureError, CaptureSession, CursorInfo, CursorShape, DuplicatorError,
    DxgiDuplicator, FrameDuplicator,
};
pub use monitor::{enumerate_monitors, MonitorInfo};
