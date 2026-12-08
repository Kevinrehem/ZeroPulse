//! Granular per-application audio selection and mute state wrapping `zeropulse-audio`.

use std::collections::BTreeSet;

use zeropulse_audio::{
    enumerate_audio_processes, AudioBackend, AudioError, AudioProcessInfo, AudioSessionManager,
    WasapiAudioBackend,
};
use zeropulse_core::{AudioCapture, AudioFrame, Permission, PermissionError, SessionPermissions};

#[derive(Debug, thiserror::Error)]
pub enum AppAudioError {
    #[error("permission error: {0}")]
    Permission(#[from] PermissionError),

    #[error("audio error: {0}")]
    Audio(#[from] AudioError),
}

/// Manages per-application audio selection and local mute state.
pub struct AppAudioController<B: AudioBackend> {
    manager: AudioSessionManager<B>,
    known_processes: Vec<AudioProcessInfo>,
    selected_pids: BTreeSet<u32>,
    muted: bool,
}

impl AppAudioController<WasapiAudioBackend> {
    pub fn new_wasapi(permissions: SessionPermissions) -> Result<Self, AppAudioError> {
        #[cfg(windows)]
        let backend = WasapiAudioBackend::new();
        #[cfg(not(windows))]
        let backend = WasapiAudioBackend::new()?;

        Self::with_backend(backend, permissions)
    }
}

impl<B: AudioBackend> AppAudioController<B> {
    pub fn with_backend(backend: B, permissions: SessionPermissions) -> Result<Self, AppAudioError> {
        let manager = AudioSessionManager::new(backend, permissions)?;
        Ok(Self {
            manager,
            known_processes: Vec::new(),
            selected_pids: BTreeSet::new(),
            muted: false,
        })
    }

    pub fn refresh_processes(&mut self) -> Result<&[AudioProcessInfo], AppAudioError> {
        self.known_processes = enumerate_audio_processes()?;
        Ok(&self.known_processes)
    }

    pub fn set_known_processes(&mut self, processes: Vec<AudioProcessInfo>) {
        self.known_processes = processes;
    }

    pub fn known_processes(&self) -> &[AudioProcessInfo] {
        &self.known_processes
    }

    pub fn selected_pids(&self) -> &BTreeSet<u32> {
        &self.selected_pids
    }

    pub fn is_muted(&self) -> bool {
        self.muted
    }

    pub fn set_muted(&mut self, muted: bool) {
        self.muted = muted;
    }

    /// Toggles a process PID in the active per-app audio capture list.
    pub fn toggle_pid(&mut self, pid: u32) -> Result<(), AppAudioError> {
        if self.selected_pids.contains(&pid) {
            self.selected_pids.remove(&pid);
        } else {
            self.selected_pids.insert(pid);
        }
        let pids: Vec<u32> = self.selected_pids.iter().copied().collect();
        self.manager.set_target_pids(&pids, &self.known_processes)?;
        Ok(())
    }

    /// Explicitly sets the selected process PIDs.
    pub fn set_selected_pids(&mut self, pids: &[u32]) -> Result<(), AppAudioError> {
        self.manager.set_target_pids(pids, &self.known_processes)?;
        self.selected_pids = pids.iter().copied().collect();
        Ok(())
    }

    pub fn manager(&self) -> &AudioSessionManager<B> {
        &self.manager
    }

    /// Reads an audio frame if `Permission::Audio` is enabled and not muted.
    pub fn poll_audio(
        &mut self,
        permissions: SessionPermissions,
    ) -> Result<Option<AudioFrame>, AppAudioError> {
        permissions.require(Permission::Audio)?;
        if self.muted {
            return Ok(None);
        }
        self.manager
            .read_audio()
            .map_err(|e| AppAudioError::Audio(AudioError::Backend(e.to_string())))
    }
}
