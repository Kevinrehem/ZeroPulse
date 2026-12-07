//! Windows Service (SCM) lifecycle, Session 0 worker management, UAC elevation,
//! and `SendSAS` (`Ctrl+Alt+Del`) injection.

use std::path::Path;

pub const SERVICE_NAME: &str = "ZeroPulseService";
pub const SERVICE_DISPLAY_NAME: &str = "ZeroPulse Remote Access Service";
pub const SERVICE_DESCRIPTION: &str =
    "Enables unattended remote access, lock/logon screen capture, and Ctrl+Alt+Del injection.";

#[derive(Debug, thiserror::Error)]
pub enum ServiceError {
    #[error("unsupported platform for Windows Service")]
    UnsupportedPlatform,

    #[error("SCM error: {0}")]
    Scm(String),

    #[error("SendSAS failed: {0}")]
    SasFailed(String),

    #[error("UAC elevation failed (code {0})")]
    ElevationFailed(u32),
}

#[cfg(windows)]
pub mod platform {
    use std::ffi::{c_void, OsString};
    use std::path::Path;
    use std::sync::mpsc;
    use std::time::Duration;

    use windows::core::PCWSTR;
    use windows::Win32::Foundation::BOOL;
    use windows::Win32::System::RemoteDesktop::WTSGetActiveConsoleSessionId;
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    use windows_service::service::{
        ServiceAccess, ServiceControl, ServiceControlAccept, ServiceErrorControl, ServiceExitCode,
        ServiceInfo, ServiceStartType, ServiceState, ServiceStatus, ServiceType,
    };
    use windows_service::service_control_handler::{self, ServiceControlHandlerResult};
    use windows_service::service_manager::{ServiceManager, ServiceManagerAccess};
    use windows_service::{define_windows_service, service_dispatcher};

    use super::{ServiceError, SERVICE_DESCRIPTION, SERVICE_DISPLAY_NAME, SERVICE_NAME};

    define_windows_service!(ffi_service_main, zeropulse_service_main);

    fn zeropulse_service_main(_arguments: Vec<OsString>) {
        let _ = run_service_loop();
    }

    /// Starts the Windows Service Control Dispatcher (called when launched with `--service`).
    pub fn run_service_dispatcher() -> Result<(), ServiceError> {
        service_dispatcher::start(SERVICE_NAME, ffi_service_main)
            .map_err(|e| ServiceError::Scm(e.to_string()))
    }

    fn run_service_loop() -> Result<(), ServiceError> {
        let (shutdown_tx, shutdown_rx) = mpsc::channel();
        let status_handle =
            service_control_handler::register(SERVICE_NAME, move |control_event| {
                match control_event {
                    ServiceControl::Stop | ServiceControl::Shutdown => {
                        let _ = shutdown_tx.send(());
                        ServiceControlHandlerResult::NoError
                    }
                    ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
                    _ => ServiceControlHandlerResult::NotImplemented,
                }
            })
            .map_err(|e| ServiceError::Scm(e.to_string()))?;

        status_handle
            .set_service_status(ServiceStatus {
                service_type: ServiceType::OWN_PROCESS,
                current_state: ServiceState::Running,
                controls_accepted: ServiceControlAccept::STOP | ServiceControlAccept::SHUTDOWN,
                exit_code: ServiceExitCode::Win32(0),
                checkpoint: 0,
                wait_hint: Duration::default(),
                process_id: None,
            })
            .map_err(|e| ServiceError::Scm(e.to_string()))?;

        let mut unattended_enabled = true;
        loop {
            if shutdown_rx.try_recv().is_ok() {
                break;
            }
            let session_id = active_console_session_id();
            let _ = crate::ipc::win32_pipe::serve_single_request(
                crate::ipc::SERVICE_PIPE_NAME,
                |raw| {
                    let req: crate::ipc::IpcRequest = crate::ipc::decode_ipc_message(raw)?;
                    let resp = crate::ipc::dispatch_ipc_request(
                        req,
                        &mut unattended_enabled,
                        session_id,
                        &|| trigger_sas().map_err(|e| e.to_string()),
                    );
                    crate::ipc::encode_ipc_message(&resp)
                },
            );
        }

        status_handle
            .set_service_status(ServiceStatus {
                service_type: ServiceType::OWN_PROCESS,
                current_state: ServiceState::Stopped,
                controls_accepted: ServiceControlAccept::empty(),
                exit_code: ServiceExitCode::Win32(0),
                checkpoint: 0,
                wait_hint: Duration::default(),
                process_id: None,
            })
            .map_err(|e| ServiceError::Scm(e.to_string()))?;
        Ok(())
    }

    /// Registers and starts `ZeroPulseService` in the Windows SCM (`LocalSystem`, AutoStart).
    pub fn install_service(exe_path: &Path) -> Result<(), ServiceError> {
        let manager =
            ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CREATE_SERVICE)
                .map_err(|e| ServiceError::Scm(e.to_string()))?;

        let service_info = ServiceInfo {
            name: OsString::from(SERVICE_NAME),
            display_name: OsString::from(SERVICE_DISPLAY_NAME),
            service_type: ServiceType::OWN_PROCESS,
            start_type: ServiceStartType::AutoStart,
            error_control: ServiceErrorControl::Normal,
            executable_path: exe_path.to_path_buf(),
            launch_arguments: vec![OsString::from("--service")],
            dependencies: vec![],
            account_name: None, // LocalSystem
            account_password: None,
        };

        let service = manager
            .create_service(&service_info, ServiceAccess::CHANGE_CONFIG | ServiceAccess::START)
            .map_err(|e| ServiceError::Scm(e.to_string()))?;
        let _ = service.set_description(SERVICE_DESCRIPTION);
        service
            .start(&[] as &[&str])
            .map_err(|e| ServiceError::Scm(e.to_string()))?;
        Ok(())
    }

    /// Stops and removes `ZeroPulseService` from the Windows SCM.
    pub fn uninstall_service() -> Result<(), ServiceError> {
        let manager =
            ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)
                .map_err(|e| ServiceError::Scm(e.to_string()))?;
        let service = manager
            .open_service(
                SERVICE_NAME,
                ServiceAccess::STOP | ServiceAccess::DELETE | ServiceAccess::QUERY_STATUS,
            )
            .map_err(|e| ServiceError::Scm(e.to_string()))?;
        let _ = service.stop();
        service
            .delete()
            .map_err(|e| ServiceError::Scm(e.to_string()))?;
        Ok(())
    }

    /// Requests UAC elevation to run `zeropulse.exe --install-service`.
    pub fn request_uac_install(exe_path: &Path) -> Result<(), ServiceError> {
        let verb: Vec<u16> = "runas\0".encode_utf16().collect();
        let file: Vec<u16> = exe_path
            .to_string_lossy()
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let params: Vec<u16> = "--install-service\0".encode_utf16().collect();

        let res = unsafe {
            ShellExecuteW(
                None,
                PCWSTR(verb.as_ptr()),
                PCWSTR(file.as_ptr()),
                PCWSTR(params.as_ptr()),
                None,
                SW_SHOWNORMAL,
            )
        };
        if (res.0 as isize) <= 32 {
            return Err(ServiceError::ElevationFailed(res.0 as u32));
        }
        Ok(())
    }

    /// Returns the active console session ID (used by Session 0 service to track user/Winlogon session).
    pub fn active_console_session_id() -> u32 {
        unsafe { WTSGetActiveConsoleSessionId() }
    }

    /// Injects `Ctrl+Alt+Del` via `sas.dll` (`SendSAS(FALSE)`). Must run as `LocalSystem`.
    pub fn trigger_sas() -> Result<(), ServiceError> {
        use windows::Win32::Foundation::FreeLibrary;
        use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

        let dll_name: Vec<u16> = "sas.dll\0".encode_utf16().collect();
        let module = unsafe { LoadLibraryW(PCWSTR(dll_name.as_ptr())) }
            .map_err(|e| ServiceError::SasFailed(e.to_string()))?;

        let proc_name = b"SendSAS\0";
        let proc = unsafe { GetProcAddress(module, windows::core::PCSTR(proc_name.as_ptr())) };
        let res = if let Some(addr) = proc {
            let send_sas: unsafe extern "system" fn(BOOL) =
                unsafe { std::mem::transmute::<*const c_void, unsafe extern "system" fn(BOOL)>(addr as *const c_void) };
            unsafe { send_sas(BOOL(0)) };
            Ok(())
        } else {
            Err(ServiceError::SasFailed("SendSAS symbol not found in sas.dll".to_owned()))
        };

        unsafe {
            let _ = FreeLibrary(module);
        }
        res
    }
}

pub fn install_service(exe_path: &Path) -> Result<(), ServiceError> {
    #[cfg(windows)]
    {
        platform::install_service(exe_path)
    }
    #[cfg(not(windows))]
    {
        let _ = exe_path;
        Err(ServiceError::UnsupportedPlatform)
    }
}

pub fn uninstall_service() -> Result<(), ServiceError> {
    #[cfg(windows)]
    {
        platform::uninstall_service()
    }
    #[cfg(not(windows))]
    {
        Err(ServiceError::UnsupportedPlatform)
    }
}

pub fn request_uac_install(exe_path: &Path) -> Result<(), ServiceError> {
    #[cfg(windows)]
    {
        platform::request_uac_install(exe_path)
    }
    #[cfg(not(windows))]
    {
        let _ = exe_path;
        Err(ServiceError::UnsupportedPlatform)
    }
}

pub fn run_service_dispatcher() -> Result<(), ServiceError> {
    #[cfg(windows)]
    {
        platform::run_service_dispatcher()
    }
    #[cfg(not(windows))]
    {
        Err(ServiceError::UnsupportedPlatform)
    }
}

pub fn trigger_sas() -> Result<(), ServiceError> {
    #[cfg(windows)]
    {
        platform::trigger_sas()
    }
    #[cfg(not(windows))]
    {
        Err(ServiceError::UnsupportedPlatform)
    }
}
