//! Session state, DPAPI identity persistence, consent bitmask, and protocol dispatch.

use std::fs;
use std::path::{Path, PathBuf};

use rand_core::{OsRng, RngCore};
use serde::{Deserialize, Serialize};
use zeropulse_core::storage::{protect_local_secret, unprotect_local_secret, write_secret_file};
use zeropulse_core::{
    ControlMessage, DeviceId, DeviceIdentity, Permission, PermissionError, ProtocolMessage,
    SessionMode, SessionPermissions, SessionState, SessionStateMachine,
};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AppConfig {
    pub signaling_url: String,
    pub relay_addr: String,
    pub download_dir: PathBuf,
    #[serde(default)]
    pub recent_peer_ids: Vec<String>,
}

impl Default for AppConfig {
    fn default() -> Self {
        let download_dir = std::env::temp_dir().join("ZeroPulseDownloads");
        Self {
            signaling_url: "ws://zeropulse.dungeoneer.app:8089".to_owned(),
            relay_addr: "zeropulse.dungeoneer.app:3478".to_owned(),
            download_dir,
            recent_peer_ids: Vec::new(),
        }
    }
}

impl AppConfig {
    /// Records a peer ID in the recent history (most recent first, max 5 entries).
    pub fn record_recent_peer(&mut self, peer_id: &str) {
        let formatted = auto_format_peer_id_input(peer_id.trim());
        let normalized = normalize_peer_id(&formatted);
        if normalized.is_empty() {
            return;
        }
        self.recent_peer_ids
            .retain(|existing| normalize_peer_id(existing) != normalized);
        self.recent_peer_ids.insert(0, formatted);
        self.recent_peer_ids.truncate(5);
    }
    /// Loads configuration from JSON on disk, falling back to `Default` when missing or malformed.
    pub fn load(path: &Path) -> Self {
        let Ok(raw) = fs::read_to_string(path) else {
            return Self::default();
        };
        serde_json::from_str(&raw).unwrap_or_default()
    }

    /// Validates that `signaling_url` uses `ws://` or `wss://` and has a non-empty host.
    pub fn validate_signaling_url(&self) -> Result<(), String> {
        let trimmed = self.signaling_url.trim();
        let rest = trimmed
            .strip_prefix("ws://")
            .or_else(|| trimmed.strip_prefix("wss://"))
            .ok_or_else(|| "A URL de sinalização deve começar com ws:// ou wss://".to_owned())?;
        if rest.is_empty() || rest.starts_with('/') {
            return Err("A URL de sinalização precisa informar um host válido".to_owned());
        }
        Ok(())
    }

    /// Persists configuration as pretty JSON using a temporary file + rename.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        let tmp_path = path.with_extension("json.tmp");
        fs::write(&tmp_path, json)?;
        fs::rename(&tmp_path, path)?;
        Ok(())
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

/// Derives a deterministic 10-digit numeric peer ID from a `DeviceId`.
///
/// Returns `(wire_id, display_id)` where `wire_id` is `"0000000000"` (10 digits)
/// and `display_id` is formatted as `"0 000 000 000"`.
pub fn format_numeric_device_id(device_id: &DeviceId) -> (String, String) {
    let mut bytes = [0u8; 8];
    bytes.copy_from_slice(&device_id.0[..8]);
    let num = u64::from_be_bytes(bytes) % 10_000_000_000;
    let wire = format!("{num:010}");
    let display = format!(
        "{} {} {} {}",
        &wire[0..1],
        &wire[1..4],
        &wire[4..7],
        &wire[7..10]
    );
    (wire, display)
}

/// Strips whitespace from a user-entered peer ID (e.g. `"4 829 103 456"` -> `"4829103456"`).
pub fn normalize_peer_id(raw: &str) -> String {
    raw.chars().filter(|c| !c.is_whitespace()).collect()
}

/// Auto-formats numeric peer IDs as `"X XXX XXX XXX"` while preserving non-numeric IDs.
pub fn auto_format_peer_id_input(raw: &str) -> String {
    if raw
        .chars()
        .any(|c| !c.is_ascii_digit() && !c.is_whitespace())
    {
        return raw.to_owned();
    }
    let digits: String = raw.chars().filter(|c| c.is_ascii_digit()).take(10).collect();
    let mut out = String::with_capacity(digits.len() + 3);
    for (idx, ch) in digits.chars().enumerate() {
        if idx == 1 || idx == 4 || idx == 7 {
            out.push(' ');
        }
        out.push(ch);
    }
    out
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

    /// Resets the session state machine back to `Idle` for subsequent connections.
    pub fn reset(&mut self, mode: SessionMode) {
        self.state_machine = SessionStateMachine::new(mode);
        self.active_monitor_index = 0;
        self.total_monitors = 1;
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
            ControlMessage::Ping { .. }
            | ControlMessage::Pong { .. }
            | ControlMessage::ChunkNack { .. }
            | ControlMessage::KeyframeRequest => Ok(()),
            ControlMessage::SendSas => self
                .state_machine
                .authorize_message(&ProtocolMessage::Control(ControlMessage::SendSas)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_config_defaults_and_roundtrip() {
        let cfg = AppConfig::default();
        assert_eq!(cfg.signaling_url, "ws://zeropulse.dungeoneer.app:8089");
        assert_eq!(cfg.relay_addr, "zeropulse.dungeoneer.app:3478");
        assert!(cfg.validate_signaling_url().is_ok());

        let dir = std::env::temp_dir().join(format!(
            "zeropulse_cfg_test_{}",
            generate_adhoc_code()
        ));
        let path = dir.join("config.json");
        let custom = AppConfig {
            signaling_url: "wss://example.com/ws".to_owned(),
            relay_addr: "example.com:3478".to_owned(),
            download_dir: dir.join("dl"),
            recent_peer_ids: vec!["4 829 103 456".to_owned()],
        };
        custom.save(&path).expect("save config");
        let loaded = AppConfig::load(&path);
        assert_eq!(loaded, custom);

        fs::write(&path, "{not valid json").expect("write corrupt");
        assert_eq!(AppConfig::load(&path), AppConfig::default());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn app_config_rejects_invalid_signaling_url() {
        let mut cfg = AppConfig {
            signaling_url: "http://zeropulse.dungeoneer.app:8089".to_owned(),
            ..Default::default()
        };
        assert!(cfg.validate_signaling_url().is_err());
        cfg.signaling_url = "ws://".to_owned();
        assert!(cfg.validate_signaling_url().is_err());
    }

    #[test]
    fn numeric_device_id_and_normalization() {
        let id = DeviceId([0x12, 0x34, 0x56, 0x78, 0x9a, 0xbc, 0xde, 0xf0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        let (wire, display) = format_numeric_device_id(&id);
        assert_eq!(wire.len(), 10);
        assert!(wire.chars().all(|c| c.is_ascii_digit()));
        assert_eq!(display.len(), 13);
        assert_eq!(normalize_peer_id(&display), wire);
        assert_eq!(auto_format_peer_id_input(&wire), display);
        assert_eq!(auto_format_peer_id_input("48291"), "4 829 1");
        assert_eq!(auto_format_peer_id_input("suporte-01"), "suporte-01");

        let mut cfg = AppConfig::default();
        cfg.record_recent_peer(&wire);
        cfg.record_recent_peer("1234567890");
        cfg.record_recent_peer(&display);
        assert_eq!(cfg.recent_peer_ids, vec![display, "1 234 567 890".to_owned()]);
    }

    #[test]
    fn session_controller_reset_returns_to_idle() {
        let mut ctrl = SessionController::new(SessionMode::AdHoc, 2);
        ctrl.begin_handshake().expect("handshake");
        ctrl.reset(SessionMode::AdHoc);
        assert_eq!(ctrl.state(), SessionState::Idle);
        assert_eq!(ctrl.active_monitor_index(), 0);
    }

    #[test]
    fn monitor_count_unlocks_monitor_switch_indicator() {
        let mut ctrl = SessionController::new(SessionMode::AdHoc, 1);
        assert!(ctrl
            .handle_control(&ControlMessage::MonitorSwitch { monitor_index: 1 })
            .is_ok());
        assert_eq!(ctrl.active_monitor_index(), 0);

        ctrl.handle_control(&ControlMessage::MonitorCount { count: 2 })
            .expect("monitor count");
        ctrl.handle_control(&ControlMessage::MonitorSwitch { monitor_index: 1 })
            .expect("monitor switch");
        assert_eq!(ctrl.active_monitor_index(), 1);
    }
}
