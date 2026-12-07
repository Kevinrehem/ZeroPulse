//! Local IPC over Windows Named Pipe (`\\.\pipe\ZeroPulseService`) with restrictive
//! SDDL DACL (`SYSTEM` and `Built-in Administrators` only) and bounded message framing.

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

/// Named Pipe path for local service-to-UI communication.
pub const SERVICE_PIPE_NAME: &str = r"\\.\pipe\ZeroPulseService";

/// Restrictive SDDL DACL granting Generic All (`GA`) exclusively to LocalSystem (`SY`)
/// and Built-in Administrators (`BA`). Standard unprivileged users are denied access.
pub const SERVICE_PIPE_SDDL: &str = "D:(A;;GA;;;SY)(A;;GA;;;BA)";

/// Maximum allowed IPC message size (64 KiB) to prevent memory exhaustion.
pub const MAX_IPC_MESSAGE_BYTES: usize = 64 * 1024;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum IpcError {
    #[error("IPC message too large: {size} bytes (max {max})")]
    MessageTooLarge { size: usize, max: usize },

    #[error("malformed IPC frame: {0}")]
    MalformedFrame(&'static str),

    #[error("serialization error: {0}")]
    Serialization(String),

    #[error("win32 pipe error (code {code}): {context}")]
    Win32 { context: &'static str, code: u32 },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum IpcRequest {
    QueryStatus,
    TriggerSas,
    SetUnattendedEnabled { enabled: bool },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum IpcResponse {
    Status {
        running: bool,
        unattended_enabled: bool,
        active_session_id: u32,
    },
    Ok,
    Error {
        message: String,
    },
}

/// Encodes an IPC message with a 4-byte big-endian length prefix after validating size bounds.
pub fn encode_ipc_message<T: Serialize>(msg: &T) -> Result<Vec<u8>, IpcError> {
    let payload = serde_json::to_vec(msg).map_err(|e| IpcError::Serialization(e.to_string()))?;
    if payload.len() > MAX_IPC_MESSAGE_BYTES {
        return Err(IpcError::MessageTooLarge {
            size: payload.len(),
            max: MAX_IPC_MESSAGE_BYTES,
        });
    }
    let len = payload.len() as u32;
    let mut out = Vec::with_capacity(4 + payload.len());
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(&payload);
    Ok(out)
}

/// Decodes a length-prefixed IPC message, rejecting oversized or malformed frames before allocation.
pub fn decode_ipc_message<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, IpcError> {
    if bytes.len() < 4 {
        return Err(IpcError::MalformedFrame("truncated 4-byte length header"));
    }
    let len = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize;
    if len == 0 {
        return Err(IpcError::MalformedFrame("empty IPC payload"));
    }
    if len > MAX_IPC_MESSAGE_BYTES {
        return Err(IpcError::MessageTooLarge {
            size: len,
            max: MAX_IPC_MESSAGE_BYTES,
        });
    }
    if bytes.len() - 4 != len {
        return Err(IpcError::MalformedFrame("payload length mismatch"));
    }
    serde_json::from_slice(&bytes[4..]).map_err(|e| IpcError::Serialization(e.to_string()))
}

/// Validates that the SDDL string restricts access solely to `SY` (SYSTEM) and `BA` (Administrators).
pub fn validate_pipe_sddl(sddl: &str) -> bool {
    sddl.starts_with("D:")
        && sddl.contains(";;;SY)")
        && sddl.contains(";;;BA)")
        && !sddl.contains(";;;WD)")
        && !sddl.contains(";;;AU)")
        && !sddl.contains(";;;IU)")
}

/// Dispatches a validated `IpcRequest` against service state.
pub fn dispatch_ipc_request(
    req: IpcRequest,
    unattended_enabled: &mut bool,
    active_session_id: u32,
    on_trigger_sas: &dyn Fn() -> Result<(), String>,
) -> IpcResponse {
    match req {
        IpcRequest::QueryStatus => IpcResponse::Status {
            running: true,
            unattended_enabled: *unattended_enabled,
            active_session_id,
        },
        IpcRequest::SetUnattendedEnabled { enabled } => {
            *unattended_enabled = enabled;
            IpcResponse::Ok
        }
        IpcRequest::TriggerSas => match on_trigger_sas() {
            Ok(()) => IpcResponse::Ok,
            Err(message) => IpcResponse::Error { message },
        },
    }
}

#[cfg(windows)]
pub mod win32_pipe {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{CloseHandle, GetLastError, LocalFree, HANDLE, HLOCAL};
    use windows::Win32::Security::Authorization::{
        ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
    };
    use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, FlushFileBuffers, ReadFile, WriteFile, FILE_ATTRIBUTE_NORMAL,
        FILE_GENERIC_READ, FILE_GENERIC_WRITE, FILE_SHARE_NONE, OPEN_EXISTING, PIPE_ACCESS_DUPLEX,
    };
    use windows::Win32::System::Pipes::{
        ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_MESSAGE,
        PIPE_TYPE_MESSAGE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
    };

    use super::{IpcError, MAX_IPC_MESSAGE_BYTES, SERVICE_PIPE_SDDL};

    fn to_wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    struct OwnedHandle(HANDLE);
    impl Drop for OwnedHandle {
        fn drop(&mut self) {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }

    /// Creates a Windows Named Pipe instance protected by `SERVICE_PIPE_SDDL`
    /// (`SYSTEM` and `Administrators` only), waits for one client message,
    /// invokes `handler`, and writes back the encoded response.
    pub fn serve_single_request<F>(pipe_name: &str, mut handler: F) -> Result<(), IpcError>
    where
        F: FnMut(&[u8]) -> Result<Vec<u8>, IpcError>,
    {
        let wide_sddl = to_wide(SERVICE_PIPE_SDDL);
        let mut sd = PSECURITY_DESCRIPTOR::default();
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                PCWSTR(wide_sddl.as_ptr()),
                SDDL_REVISION_1,
                &mut sd,
                None,
            )
            .map_err(|e| IpcError::Win32 {
                context: "ConvertStringSecurityDescriptorToSecurityDescriptorW",
                code: e.code().0 as u32,
            })?;
        }

        let sa = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd.0,
            bInheritHandle: false.into(),
        };

        let wide_pipe = to_wide(pipe_name);
        let pipe = unsafe {
            CreateNamedPipeW(
                PCWSTR(wide_pipe.as_ptr()),
                PIPE_ACCESS_DUPLEX,
                PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE | PIPE_WAIT,
                PIPE_UNLIMITED_INSTANCES,
                MAX_IPC_MESSAGE_BYTES as u32,
                MAX_IPC_MESSAGE_BYTES as u32,
                0,
                Some(&sa),
            )
        };

        unsafe {
            let _ = LocalFree(Some(HLOCAL(sd.0)));
        }

        if pipe.is_invalid() {
            let code = unsafe { GetLastError().0 };
            return Err(IpcError::Win32 {
                context: "CreateNamedPipeW",
                code,
            });
        }
        let pipe = OwnedHandle(pipe);

        unsafe {
            let _ = ConnectNamedPipe(pipe.0, None);
        }

        let mut buf = vec![0u8; MAX_IPC_MESSAGE_BYTES + 4];
        let mut bytes_read = 0u32;
        unsafe {
            ReadFile(pipe.0, Some(&mut buf), Some(&mut bytes_read), None).map_err(|e| {
                IpcError::Win32 {
                    context: "ReadFile",
                    code: e.code().0 as u32,
                }
            })?;
        }

        let response = handler(&buf[..bytes_read as usize])?;
        let mut bytes_written = 0u32;
        unsafe {
            WriteFile(pipe.0, Some(&response), Some(&mut bytes_written), None).map_err(|e| {
                IpcError::Win32 {
                    context: "WriteFile",
                    code: e.code().0 as u32,
                }
            })?;
            let _ = FlushFileBuffers(pipe.0);
            let _ = DisconnectNamedPipe(pipe.0);
        }
        Ok(())
    }

    /// Sends one request to the Named Pipe and reads the response.
    pub fn send_request(pipe_name: &str, payload: &[u8]) -> Result<Vec<u8>, IpcError> {
        let wide_pipe = to_wide(pipe_name);
        let handle = unsafe {
            CreateFileW(
                PCWSTR(wide_pipe.as_ptr()),
                FILE_GENERIC_READ.0 | FILE_GENERIC_WRITE.0,
                FILE_SHARE_NONE,
                None,
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                None,
            )
            .map_err(|e| IpcError::Win32 {
                context: "CreateFileW",
                code: e.code().0 as u32,
            })?
        };
        let handle = OwnedHandle(handle);

        let mut written = 0u32;
        unsafe {
            WriteFile(handle.0, Some(payload), Some(&mut written), None).map_err(|e| {
                IpcError::Win32 {
                    context: "WriteFile",
                    code: e.code().0 as u32,
                }
            })?;
        }

        let mut resp = vec![0u8; MAX_IPC_MESSAGE_BYTES + 4];
        let mut read = 0u32;
        unsafe {
            ReadFile(handle.0, Some(&mut resp), Some(&mut read), None).map_err(|e| {
                IpcError::Win32 {
                    context: "ReadFile",
                    code: e.code().0 as u32,
                }
            })?;
        }
        resp.truncate(read as usize);
        Ok(resp)
    }
}
