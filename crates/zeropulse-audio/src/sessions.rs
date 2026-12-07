use crate::wasapi::AudioError;

/// Metadata for a Windows process with an active or registered audio session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioProcessInfo {
    pub pid: u32,
    pub name: String,
    pub active: bool,
}

/// Validates that `pid` is non-zero and exists in the provided active process list.
pub fn validate_pid(pid: u32, known_processes: &[AudioProcessInfo]) -> Result<(), AudioError> {
    if pid == 0 || !known_processes.iter().any(|p| p.pid == pid) {
        return Err(AudioError::InvalidPid(pid));
    }
    Ok(())
}

/// Enumerates Windows processes currently registered with the default audio render endpoint.
#[cfg(windows)]
pub fn enumerate_audio_processes() -> Result<Vec<AudioProcessInfo>, AudioError> {
    use windows::core::Interface;
    use windows::Win32::Media::Audio::{
        eConsole, eRender, AudioSessionStateActive, IAudioSessionControl2, IAudioSessionManager2,
        IMMDeviceEnumerator, MMDeviceEnumerator,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED,
    };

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

    // SAFETY: CoCreateInstance instantiates the standard MMDeviceEnumerator COM class.
    let enumerator: IMMDeviceEnumerator =
        unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
            .map_err(|e| AudioError::Backend(format!("MMDeviceEnumerator failed: {e}")))?;

    // SAFETY: GetDefaultAudioEndpoint returns the default render endpoint.
    let device = unsafe { enumerator.GetDefaultAudioEndpoint(eRender, eConsole) }
        .map_err(|e| AudioError::Backend(format!("GetDefaultAudioEndpoint failed: {e}")))?;

    // SAFETY: Activate creates an IAudioSessionManager2 for the endpoint.
    let manager: IAudioSessionManager2 = unsafe { device.Activate(CLSCTX_ALL, None) }
        .map_err(|e| AudioError::Backend(format!("Activate IAudioSessionManager2 failed: {e}")))?;

    // SAFETY: GetSessionEnumerator returns the active audio session list.
    let sessions = unsafe { manager.GetSessionEnumerator() }
        .map_err(|e| AudioError::Backend(format!("GetSessionEnumerator failed: {e}")))?;

    let count = unsafe { sessions.GetCount() }.unwrap_or(0);
    let mut results = Vec::new();

    for idx in 0..count {
        let Ok(control) = (unsafe { sessions.GetSession(idx) }) else {
            continue;
        };
        let Ok(control2) = control.cast::<IAudioSessionControl2>() else {
            continue;
        };
        let pid = unsafe { control2.GetProcessId() }.unwrap_or(0);
        if pid == 0 {
            continue;
        }
        let state = unsafe { control2.GetState() }.ok();
        let active = state == Some(AudioSessionStateActive);

        let name = query_process_name(pid).unwrap_or_else(|| format!("pid-{pid}"));
        if !results.iter().any(|p: &AudioProcessInfo| p.pid == pid) {
            results.push(AudioProcessInfo { pid, name, active });
        }
    }

    Ok(results)
}

#[cfg(windows)]
fn query_process_name(pid: u32) -> Option<String> {
    use windows::core::PWSTR;
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };

    struct HandleGuard(HANDLE);
    impl Drop for HandleGuard {
        fn drop(&mut self) {
            // SAFETY: HandleGuard owns the handle returned by OpenProcess.
            let _ = unsafe { CloseHandle(self.0) };
        }
    }

    // SAFETY: OpenProcess requests limited query rights for `pid`.
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let _guard = HandleGuard(handle);

    let mut buf = [0u16; 260];
    let mut len = buf.len() as u32;
    // SAFETY: buf is valid for `len` u16 elements.
    unsafe {
        QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len)
    }
    .ok()?;

    let full = String::from_utf16_lossy(&buf[..len as usize]);
    Some(
        std::path::Path::new(&full)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(&full)
            .to_string(),
    )
}

#[cfg(not(windows))]
pub fn enumerate_audio_processes() -> Result<Vec<AudioProcessInfo>, AudioError> {
    Err(AudioError::UnsupportedPlatform)
}
