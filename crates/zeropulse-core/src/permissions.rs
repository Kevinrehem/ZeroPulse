//! Granular session permissions bitmask and time-unlimited session state machine.

use thiserror::Error;

use crate::protocol::ProtocolMessage;

/// Individual permission flags that can be granted to a remote peer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum Permission {
    ViewScreen = 1 << 0,
    ControlInput = 1 << 1,
    Clipboard = 1 << 2,
    FileTransfer = 1 << 3,
    Audio = 1 << 4,
}

const ALL_MASK: u32 = (Permission::ViewScreen as u32)
    | (Permission::ControlInput as u32)
    | (Permission::Clipboard as u32)
    | (Permission::FileTransfer as u32)
    | (Permission::Audio as u32);

/// Bitmask of active permissions enforced on the Host.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SessionPermissions(u32);

impl SessionPermissions {
    /// No permissions granted.
    pub const fn empty() -> Self {
        Self(0)
    }

    /// All standard remote desktop permissions granted.
    pub const fn all() -> Self {
        Self(ALL_MASK)
    }

    /// Constructs from a raw `u32` bitmask, masking out any unknown bits.
    pub const fn from_bits_truncate(bits: u32) -> Self {
        Self(bits & ALL_MASK)
    }

    /// Returns the raw `u32` bitmask.
    pub const fn bits(self) -> u32 {
        self.0
    }

    /// Grants a permission flag.
    pub fn grant(&mut self, perm: Permission) {
        self.0 |= perm as u32;
    }

    /// Revokes a permission flag.
    pub fn revoke(&mut self, perm: Permission) {
        self.0 &= !(perm as u32);
    }

    /// Returns `true` if `perm` is currently enabled.
    pub const fn has(self, perm: Permission) -> bool {
        (self.0 & (perm as u32)) != 0
    }

    /// Enforces that `perm` is enabled, returning `PermissionDenied` otherwise.
    pub const fn require(self, perm: Permission) -> Result<(), PermissionError> {
        if self.has(perm) {
            Ok(())
        } else {
            Err(PermissionError::PermissionDenied(perm))
        }
    }

    /// Validates whether an incoming `ProtocolMessage` is authorized by this bitmask.
    pub fn validate_message(self, msg: &ProtocolMessage) -> Result<(), PermissionError> {
        match msg {
            ProtocolMessage::Input(_) => self.require(Permission::ControlInput),
            ProtocolMessage::Clipboard(_) | ProtocolMessage::ClipboardImage(_) => {
                self.require(Permission::Clipboard)
            }
            ProtocolMessage::FileTransfer(_) => self.require(Permission::FileTransfer),
            ProtocolMessage::MediaVideo(_) => self.require(Permission::ViewScreen),
            ProtocolMessage::MediaAudio(_) => self.require(Permission::Audio),
            ProtocolMessage::Control(crate::protocol::ControlMessage::SendSas) => {
                self.require(Permission::ControlInput)
            }
            ProtocolMessage::Control(_) | ProtocolMessage::KeepAlive => Ok(()),
        }
    }
}

/// Errors related to session permissions or state transitions.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum PermissionError {
    #[error("permission denied: {0:?} is not enabled for this session")]
    PermissionDenied(Permission),

    #[error("invalid session state transition from {from:?} via {action}")]
    InvalidTransition {
        from: &'static str,
        action: &'static str,
    },
}

/// Session initiation mode. Neither mode imposes an artificial session time limit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionMode {
    /// Interactive session requiring explicit local user consent.
    AdHoc,
    /// Unattended access authenticated via Argon2id password / trusted key.
    Unattended,
}

/// Lifecycle state of a ZeroPulse session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionState {
    Idle,
    PendingConsent,
    Authenticating,
    Active {
        mode: SessionMode,
        permissions: SessionPermissions,
    },
    Closed {
        reason_code: u16,
    },
}

impl SessionState {
    const fn label(&self) -> &'static str {
        match self {
            Self::Idle => "Idle",
            Self::PendingConsent => "PendingConsent",
            Self::Authenticating => "Authenticating",
            Self::Active { .. } => "Active",
            Self::Closed { .. } => "Closed",
        }
    }
}

/// State machine governing ad-hoc and unattended sessions without any expiry timer.
#[derive(Debug, Clone)]
pub struct SessionStateMachine {
    mode: SessionMode,
    state: SessionState,
}

impl SessionStateMachine {
    /// Creates a new session state machine in `Idle` state.
    pub const fn new(mode: SessionMode) -> Self {
        Self {
            mode,
            state: SessionState::Idle,
        }
    }

    /// Returns the current session state.
    pub const fn state(&self) -> SessionState {
        self.state
    }

    /// Moves from `Idle` to `PendingConsent` (AdHoc) or `Authenticating` (Unattended).
    pub fn begin_handshake(&mut self) -> Result<SessionState, PermissionError> {
        match self.state {
            SessionState::Idle => {
                self.state = match self.mode {
                    SessionMode::AdHoc => SessionState::PendingConsent,
                    SessionMode::Unattended => SessionState::Authenticating,
                };
                Ok(self.state)
            }
            other => Err(PermissionError::InvalidTransition {
                from: other.label(),
                action: "begin_handshake",
            }),
        }
    }

    /// Activates the session with initial permissions after consent or authentication succeeds.
    pub fn activate(&mut self, permissions: SessionPermissions) -> Result<SessionState, PermissionError> {
        match (self.mode, self.state) {
            (SessionMode::AdHoc, SessionState::PendingConsent)
            | (SessionMode::Unattended, SessionState::Authenticating) => {
                self.state = SessionState::Active {
                    mode: self.mode,
                    permissions,
                };
                Ok(self.state)
            }
            (_, other) => Err(PermissionError::InvalidTransition {
                from: other.label(),
                action: "activate",
            }),
        }
    }

    /// Updates permissions while the session is active.
    pub fn update_permissions(&mut self, permissions: SessionPermissions) -> Result<(), PermissionError> {
        match &mut self.state {
            SessionState::Active {
                permissions: current,
                ..
            } => {
                *current = permissions;
                Ok(())
            }
            other => Err(PermissionError::InvalidTransition {
                from: other.label(),
                action: "update_permissions",
            }),
        }
    }

    /// Validates an incoming message against the active session's permissions.
    pub fn authorize_message(&self, msg: &ProtocolMessage) -> Result<(), PermissionError> {
        match self.state {
            SessionState::Active { permissions, .. } => permissions.validate_message(msg),
            other => Err(PermissionError::InvalidTransition {
                from: other.label(),
                action: "authorize_message",
            }),
        }
    }

    /// Closes the session cleanly.
    pub fn close(&mut self, reason_code: u16) {
        self.state = SessionState::Closed { reason_code };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{ClipboardMessage, InputEvent};

    // TE-04: Comando de input/arquivo sem permissão no bitmask
    #[test]
    fn te04_permission_denied_when_bit_disabled() {
        let mut perms = SessionPermissions::empty();
        perms.grant(Permission::ViewScreen);

        let input_msg = ProtocolMessage::Input(InputEvent::MouseMove { x: 10, y: 20 });
        assert_eq!(
            perms.validate_message(&input_msg),
            Err(PermissionError::PermissionDenied(Permission::ControlInput))
        );

        let clip_msg = ProtocolMessage::Clipboard(ClipboardMessage {
            utf8_text: "test".to_owned(),
        });
        assert_eq!(
            perms.validate_message(&clip_msg),
            Err(PermissionError::PermissionDenied(Permission::Clipboard))
        );

        perms.grant(Permission::ControlInput);
        assert_eq!(perms.validate_message(&input_msg), Ok(()));
    }

    #[test]
    fn session_state_machine_adhoc_and_unattended_transitions() {
        // Ad-hoc flow
        let mut adhoc = SessionStateMachine::new(SessionMode::AdHoc);
        assert_eq!(adhoc.state(), SessionState::Idle);
        assert_eq!(adhoc.begin_handshake(), Ok(SessionState::PendingConsent));
        let perms = SessionPermissions::from_bits_truncate(Permission::ViewScreen as u32);
        assert!(adhoc.activate(perms).is_ok());
        assert!(adhoc.authorize_message(&ProtocolMessage::KeepAlive).is_ok());
        adhoc.close(0);
        assert_eq!(adhoc.state(), SessionState::Closed { reason_code: 0 });

        // Unattended flow
        let mut unattended = SessionStateMachine::new(SessionMode::Unattended);
        assert_eq!(unattended.begin_handshake(), Ok(SessionState::Authenticating));
        assert!(unattended.activate(SessionPermissions::all()).is_ok());
        assert!(unattended
            .update_permissions(SessionPermissions::empty())
            .is_ok());
        assert_eq!(
            unattended.authorize_message(&ProtocolMessage::Input(InputEvent::Key {
                scan_code: 1,
                pressed: true
            })),
            Err(PermissionError::PermissionDenied(Permission::ControlInput))
        );
    }
}
