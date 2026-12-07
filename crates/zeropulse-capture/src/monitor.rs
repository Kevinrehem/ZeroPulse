use crate::dxgi::CaptureError;

/// Metadata describing an active display output attached to a DXGI adapter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MonitorInfo {
    pub index: usize,
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub left: i32,
    pub top: i32,
    pub is_primary: bool,
}

/// Enumerates active desktop monitors via DXGI on Windows.
#[cfg(windows)]
pub fn enumerate_monitors() -> Result<Vec<MonitorInfo>, CaptureError> {
    use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1, DXGI_ERROR_NOT_FOUND};

    // SAFETY: CreateDXGIFactory1 initializes a standard COM factory with no borrowed pointers.
    let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1() }
        .map_err(|e| CaptureError::DeviceInit(format!("CreateDXGIFactory1 failed: {e}")))?;

    let mut monitors = Vec::new();
    let mut adapter_idx = 0u32;

    loop {
        // SAFETY: EnumAdapters1 returns an owned IDXGIAdapter1 or DXGI_ERROR_NOT_FOUND.
        let adapter = match unsafe { factory.EnumAdapters1(adapter_idx) } {
            Ok(a) => a,
            Err(e) if e.code() == DXGI_ERROR_NOT_FOUND => break,
            Err(e) => {
                return Err(CaptureError::DeviceInit(format!(
                    "EnumAdapters1({adapter_idx}) failed: {e}"
                )))
            }
        };

        let mut output_idx = 0u32;
        loop {
            // SAFETY: EnumOutputs returns an owned IDXGIOutput or DXGI_ERROR_NOT_FOUND.
            let output = match unsafe { adapter.EnumOutputs(output_idx) } {
                Ok(o) => o,
                Err(e) if e.code() == DXGI_ERROR_NOT_FOUND => break,
                Err(e) => {
                    return Err(CaptureError::DeviceInit(format!(
                        "EnumOutputs({output_idx}) failed: {e}"
                    )))
                }
            };

            // SAFETY: GetDesc writes into a valid stack-allocated DXGI_OUTPUT_DESC.
            let desc = unsafe { output.GetDesc() }
                .map_err(|e| CaptureError::DeviceInit(format!("IDXGIOutput::GetDesc failed: {e}")))?;

            if desc.AttachedToDesktop.as_bool() {
                let rect = desc.DesktopCoordinates;
                let width = (rect.right - rect.left).max(0) as u32;
                let height = (rect.bottom - rect.top).max(0) as u32;
                let name_len = desc
                    .DeviceName
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(desc.DeviceName.len());
                let name = String::from_utf16_lossy(&desc.DeviceName[..name_len]);

                monitors.push(MonitorInfo {
                    index: monitors.len(),
                    name,
                    width,
                    height,
                    left: rect.left,
                    top: rect.top,
                    is_primary: rect.left == 0 && rect.top == 0,
                });
            }

            output_idx += 1;
        }

        adapter_idx += 1;
    }

    Ok(monitors)
}

#[cfg(not(windows))]
pub fn enumerate_monitors() -> Result<Vec<MonitorInfo>, CaptureError> {
    Err(CaptureError::UnsupportedPlatform)
}
