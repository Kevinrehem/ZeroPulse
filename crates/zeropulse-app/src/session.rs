//! Session state, DPAPI identity persistence, consent bitmask, and protocol dispatch.

use std::fs;
use std::path::{Path, PathBuf};

use rand_core::{OsRng, RngCore};
use serde::{Deserialize, Serialize};
use zeropulse_core::storage::{protect_local_secret, unprotect_local_secret, write_secret_file};
use zeropulse_core::{
    ControlMessage, DeviceIdentity, Permission, PermissionError, ProtocolMessage, SessionMode,
    SessionPermissions, SessionState, SessionStateMachine,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    pub signaling_url: String,
    pub relay_addr: String,
    pub download_dir: PathBuf,
}

impl Default for AppConfig {
    fn default() -> Self {
        let download_dir = std::env::temp_dir().join("ZeroPulseDownloads");
        Self {
            signaling_url: "wss://127.0.0.1:8443/ws".to_owned(),
            relay_addr: "127.0.0.1:3478".to_owned(),
            download_dir,
        }
    }
}

/// UI-friendly representation of the 5 granular session permissions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConsentSelection {
    pub view_screen: bool,
    pub control_input: bool,
    pub clipboard: bool,
    pub file_transfer: bool,
    pub audio: bool,
}

impl Default for ConsentSelection {
    fn default() -> Self {
        Self {
            view_screen: true,
            control_input: true,
            clipboard: true,
            file_transfer: true,
            audio: true,
        }
    }
}

impl ConsentSelection {
    pub fn to_permissions(self) -> SessionPermissions {
        let mut perms = SessionPermissions::empty();
        if self.view_screen {
            perms.grant(Permission::ViewScreen);
        }
        if self.control_input {
            perms.grant(Permission::ControlInput);
        }
        if self.clipboard {
            perms.grant(Permission::Clipboard);
        }
        if self.file_transfer {
            perms.grant(Permission::FileTransfer);
        }
        if self.audio {
            perms.grant(Permission::Audio);
        }
        perms
    }
}

/// Generates a random 6-digit ad-hoc connection code.
pub fn generate_adhoc_code() -> String {
    let mut bytes = [0u8; 4];
    OsRng.fill_bytes(&mut bytes);
    let num = u32::from_le_bytes(bytes) % 1_000_000;
    format!("{num:06}")
}

/// Loads an existing locally-protected `Ed25519` identity or generates and persists a new one.
pub fn load_or_create_identity(path: &Path) -> DeviceIdentity {
    if let Ok(ciphertext) = fs::read(path) {
        if let Ok(secret) = unprotect_local_secret(&ciphertext) {
            if secret.len() == 32 {
                let mut key = [0u8; 32];
                key.copy_from_slice(&secret);
                return DeviceIdentity::from_secret_bytes(&key);
            }
        }
    }

    let identity = DeviceIdentity::generate();
    if let Ok(protected) = protect_local_secret(&*identity.secret_bytes()) {
        let _ = write_secret_file(path, &protected);
    }
    identity
}

/// Coordinates session lifecycle, permissions, and monitor switching.
pub struct SessionController {
    state_machine: SessionStateMachine,
    active_monitor_index: usize,
    total_monitors: usize,
}

impl SessionController {
    pub fn new(mode: SessionMode, total_monitors: usize) -> Self {
        Self {
            state_machine: SessionStateMachine::new(mode),
            active_monitor_index: 0,
            total_monitors: total_monitors.max(1),
        }
    }

    pub fn state(&self) -> SessionState {
        self.state_machine.state()
    }

    pub fn active_permissions(&self) -> SessionPermissions {
        match self.state_machine.state() {
            SessionState::Active { permissions, .. } => permissions,
            _ => SessionPermissions::empty(),
        }
    }

    pub fn active_monitor_index(&self) -> usize {
        self.active_monitor_index
    }

    pub fn begin_handshake(&mut self) -> Result<SessionState, PermissionError> {
        self.state_machine.begin_handshake()
    }

    pub fn accept_with_consent(
        &mut self,
        consent: ConsentSelection,
    ) -> Result<SessionState, PermissionError> {
        self.state_machine.activate(consent.to_permissions())
    }

    pub fn update_permissions(
        &mut self,
        permissions: SessionPermissions,
    ) -> Result<(), PermissionError> {
        self.state_machine.update_permissions(permissions)
    }

    pub fn authorize(&self, msg: &ProtocolMessage) -> Result<(), PermissionError> {
        self.state_machine.authorize_message(msg)
    }

    /// Handles control messages (permission updates, monitor switching, disconnect) without dropping the session on monitor switch.
    pub fn handle_control(&mut self, ctrl: &ControlMessage) -> Result<(), PermissionError> {
        match *ctrl {
            ControlMessage::PermissionUpdate { bitmask } => {
                self.state_machine
                    .update_permissions(SessionPermissions::from_bits_truncate(bitmask))
            }
            ControlMessage::MonitorSwitch { monitor_index } => {
                let idx = monitor_index as usize;
                if idx < self.total_monitors {
                    self.active_monitor_index = idx;
                }
                Ok(())
            }
            ControlMessage::MonitorCount { count } => {
                self.total_monitors = (count as usize).max(1);
                Ok(())
            }
            ControlMessage::Disconnect { reason_code } => {
                self.state_machine.close(reason_code);
                Ok(())
            }
            ControlMessage::Ping { .. } | ControlMessage::Pong { .. } => Ok(()),
            ControlMessage::SendSas => self
                .state_machine
                .authorize_message(&ProtocolMessage::Control(ControlMessage::SendSas)),
        }
    }
}
