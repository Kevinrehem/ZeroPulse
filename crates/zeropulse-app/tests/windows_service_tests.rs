//! Tests for `phase-05-zeropulse-windows-service` (TP-01..TP-03, TE-01..TE-04).

use std::fs;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use zeropulse_app::ipc::{
    decode_ipc_message, dispatch_ipc_request, encode_ipc_message, validate_pipe_sddl, IpcError,
    IpcRequest, IpcResponse, MAX_IPC_MESSAGE_BYTES, SERVICE_PIPE_SDDL,
};
use zeropulse_app::unattended::{UnattendedAuthenticator, UnattendedConfig, UnattendedError};
use zeropulse_core::{DeviceIdentity, SessionPermissions};

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

fn temp_dpapi_file() -> std::path::PathBuf {
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!("zeropulse_unattended_test_{id}.dpapi"))
}

// TP-01: Unattended authentication with trusted Ed25519 key + DPAPI persistence
#[test]
fn tp01_unattended_trusted_ed25519_key_auth() {
    let path = temp_dpapi_file();
    let peer = DeviceIdentity::generate();
    let peer_pk = peer.verifying_key().to_bytes();

    let mut auth = UnattendedAuthenticator::default();
    auth.set_enabled(true);
    auth.add_trusted_key(peer_pk);
    auth.save_dpapi(&path).expect("save dpapi");

    let loaded = UnattendedAuthenticator::load_dpapi(&path).expect("load dpapi");
    let perms = loaded
        .authenticate_trusted_key(&peer_pk)
        .expect("trusted key must authenticate");
    assert_eq!(perms, SessionPermissions::all());

    let _ = fs::remove_file(&path);
}

// TP-02: Unattended authentication with valid Argon2id password + DPAPI persistence
#[test]
fn tp02_unattended_argon2id_password_auth() {
    let path = temp_dpapi_file();
    let mut auth = UnattendedAuthenticator::default();
    auth.set_enabled(true);
    auth.set_password("Correct-Horse-Battery-Staple!99")
        .expect("hash password");
    auth.save_dpapi(&path).expect("save dpapi");

    let mut loaded = UnattendedAuthenticator::load_dpapi(&path).expect("load dpapi");
    let perms = loaded
        .authenticate_password("peer-1", "Correct-Horse-Battery-Staple!99", Instant::now())
        .expect("valid password must authenticate");
    assert_eq!(perms, SessionPermissions::all());

    let _ = fs::remove_file(&path);
}

// TP-03: Authorized Named Pipe IPC message encoding/decoding & dispatch
#[test]
fn tp03_ipc_status_and_sas_dispatch() {
    let req = IpcRequest::QueryStatus;
    let wire = encode_ipc_message(&req).expect("encode");
    let decoded: IpcRequest = decode_ipc_message(&wire).expect("decode");
    assert_eq!(decoded, req);

    let mut unattended = true;
    let resp = dispatch_ipc_request(decoded, &mut unattended, 1, &|| Ok(()));
    assert_eq!(
        resp,
        IpcResponse::Status {
            running: true,
            unattended_enabled: true,
            active_session_id: 1,
        }
    );

    let sas_resp = dispatch_ipc_request(IpcRequest::TriggerSas, &mut unattended, 1, &|| Ok(()));
    assert_eq!(sas_resp, IpcResponse::Ok);
}

// TE-01: Multiple invalid passwords trigger AuthRateLimiter
#[test]
fn te01_invalid_passwords_trigger_rate_limiter() {
    let mut auth = UnattendedAuthenticator::new(UnattendedConfig::default(), 3, Duration::from_secs(60));
    auth.set_enabled(true);
    auth.set_password("valid-secret").expect("set password");

    let now = Instant::now();
    for _ in 0..3 {
        let err = auth
            .authenticate_password("attacker-peer", "wrong", now)
            .expect_err("wrong password must fail");
        assert!(matches!(err, UnattendedError::InvalidCredentials));
    }

    let limited = auth
        .authenticate_password("attacker-peer", "valid-secret", now)
        .expect_err("4th attempt must be rate-limited");
    assert!(matches!(limited, UnattendedError::RateLimited { .. }));
}

// TE-02: Untrusted Ed25519 key rejected
#[test]
fn te02_untrusted_ed25519_key_rejected() {
    let trusted = DeviceIdentity::generate().verifying_key().to_bytes();
    let untrusted = DeviceIdentity::generate().verifying_key().to_bytes();

    let mut auth = UnattendedAuthenticator::default();
    auth.set_enabled(true);
    auth.add_trusted_key(trusted);

    let err = auth
        .authenticate_trusted_key(&untrusted)
        .expect_err("untrusted key must be rejected");
    assert!(matches!(err, UnattendedError::UntrustedKey));
}

// TE-03: Malformed or oversized IPC message rejected without panic
#[test]
fn te03_malformed_and_oversized_ipc_rejected() {
    assert_eq!(
        decode_ipc_message::<IpcRequest>(&[0x00, 0x01]),
        Err(IpcError::MalformedFrame("truncated 4-byte length header"))
    );

    let huge_len = (MAX_IPC_MESSAGE_BYTES as u32) + 1;
    let mut oversized = huge_len.to_be_bytes().to_vec();
    oversized.extend_from_slice(b"{}");
    assert_eq!(
        decode_ipc_message::<IpcRequest>(&oversized),
        Err(IpcError::MessageTooLarge {
            size: huge_len as usize,
            max: MAX_IPC_MESSAGE_BYTES,
        })
    );
}

// TE-04: Named Pipe SDDL/DACL restricts access strictly to SYSTEM and Administrators
#[test]
fn te04_named_pipe_sddl_denies_unprivileged_users() {
    assert!(validate_pipe_sddl(SERVICE_PIPE_SDDL));
    // Permissive SDDLs granting Everyone (WD), Authenticated Users (AU), or Interactive (IU) must fail
    assert!(!validate_pipe_sddl("D:(A;;GA;;;SY)(A;;GA;;;BA)(A;;GA;;;WD)"));
    assert!(!validate_pipe_sddl("D:(A;;GA;;;SY)(A;;GA;;;AU)"));
    assert!(!validate_pipe_sddl("D:(A;;GA;;;SY)(A;;GA;;;IU)"));

    #[cfg(windows)]
    {
        use windows::core::PCWSTR;
        use windows::Win32::Foundation::{LocalFree, HLOCAL};
        use windows::Win32::Security::Authorization::{
            ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
        };
        use windows::Win32::Security::PSECURITY_DESCRIPTOR;

        let wide: Vec<u16> = SERVICE_PIPE_SDDL
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let mut sd = PSECURITY_DESCRIPTOR::default();
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                PCWSTR(wide.as_ptr()),
                SDDL_REVISION_1,
                &mut sd,
                None,
            )
            .expect("Windows must parse SERVICE_PIPE_SDDL");
            let _ = LocalFree(Some(HLOCAL(sd.0)));
        }
    }
}
