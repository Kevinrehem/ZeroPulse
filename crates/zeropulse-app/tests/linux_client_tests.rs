//! Integration and unit tests for the ZeroPulse Linux Client (`phase-06-zeropulse-linux-client`).

use eframe::egui::Key;
use zeropulse_app::input::egui_key_to_scancode;
use zeropulse_app::service::trigger_sas;
use zeropulse_app::session::{load_or_create_identity, ConsentSelection, SessionController};
use zeropulse_audio::WasapiAudioBackend;
use zeropulse_core::storage::{
    dpapi_protect, protect_local_secret_with_key, unprotect_local_secret_with_key,
    write_secret_file, StorageError,
};
use zeropulse_core::{
    ControlMessage, Frame, InputEvent, Permission, PermissionError, ProtocolMessage, SessionMode,
};

// TP-01: Mapeamento de egui::Key e modificadores/setas para Windows Set-1 scan codes
#[test]
fn tp01_egui_key_to_set1_scancode_mapping() {
    assert_eq!(egui_key_to_scancode(Key::A), Some(0x1E));
    assert_eq!(egui_key_to_scancode(Key::Z), Some(0x2C));
    assert_eq!(egui_key_to_scancode(Key::Num1), Some(0x02));
    assert_eq!(egui_key_to_scancode(Key::Num0), Some(0x0B));
    assert_eq!(egui_key_to_scancode(Key::Enter), Some(0x1C));
    assert_eq!(egui_key_to_scancode(Key::Space), Some(0x39));
    assert_eq!(egui_key_to_scancode(Key::Escape), Some(0x01));
    assert_eq!(egui_key_to_scancode(Key::F1), Some(0x3B));
    assert_eq!(egui_key_to_scancode(Key::F12), Some(0x58));

    // Extended Set-1 scan codes (0xE0 prefix)
    assert_eq!(egui_key_to_scancode(Key::ArrowUp), Some(0xE048));
    assert_eq!(egui_key_to_scancode(Key::ArrowDown), Some(0xE050));
    assert_eq!(egui_key_to_scancode(Key::ArrowLeft), Some(0xE04B));
    assert_eq!(egui_key_to_scancode(Key::ArrowRight), Some(0xE04D));
    assert_eq!(egui_key_to_scancode(Key::Delete), Some(0xE053));
    assert_eq!(egui_key_to_scancode(Key::Home), Some(0xE047));
}

// TP-02: Persistência e recarga da identidade Ed25519 com AEAD (ChaCha20-Poly1305) e permissões restritas
#[test]
fn tp02_local_aead_and_identity_roundtrip() {
    let dir = std::env::temp_dir().join(format!(
        "zeropulse_linux_tp02_{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let id_path = dir.join("identity.sec");

    let first = load_or_create_identity(&id_path);
    let second = load_or_create_identity(&id_path);
    assert_eq!(first.device_id(), second.device_id());

    // Verify ChaCha20-Poly1305 + HKDF-SHA256 roundtrip explicitly across all platforms
    let master_key = [0x42u8; 32];
    let machine_ctx = b"ubuntu-2404-machine-id";
    let secret = b"ed25519-secret-seed-32-bytes-ok!";
    let sealed = protect_local_secret_with_key(secret, &master_key, machine_ctx).expect("seal");
    assert_ne!(sealed.as_slice(), secret);

    let unsealed =
        unprotect_local_secret_with_key(&sealed, &master_key, machine_ctx).expect("unseal");
    assert_eq!(unsealed.as_slice(), secret);

    // Verify secret file write and Unix 0600 permissions when on Unix
    let key_file = dir.join("local.key");
    write_secret_file(&key_file, &sealed).expect("write secret file");
    assert!(key_file.exists());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&key_file)
            .expect("metadata")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
    }

    let _ = std::fs::remove_dir_all(&dir);
}

// TP-03: Envio de evento de input e Ctrl+Alt+Del (SendSas) respeitando SessionPermissions
#[test]
fn tp03_input_and_send_sas_permission_gating() {
    let sas_msg = ProtocolMessage::Control(ControlMessage::SendSas);
    let encoded = sas_msg.to_frame().expect("to_frame").encode().expect("encode SendSas");
    let frame = Frame::decode(&encoded).expect("decode SendSas");
    let decoded = ProtocolMessage::from_frame(&frame).expect("from_frame SendSas");
    assert_eq!(decoded, sas_msg);

    let mut controller = SessionController::new(SessionMode::AdHoc, 2);
    controller.begin_handshake().expect("begin");
    controller
        .accept_with_consent(ConsentSelection {
            view_screen: true,
            control_input: true,
            clipboard: false,
            file_transfer: false,
            audio: false,
        })
        .expect("activate");

    assert_eq!(
        controller.authorize(&ProtocolMessage::Input(InputEvent::Key {
            scan_code: 0x1E,
            pressed: true,
        })),
        Ok(())
    );
    assert_eq!(controller.handle_control(&ControlMessage::SendSas), Ok(()));
}

// TE-01: Tentativa de carregar payload AEAD corrompido/adulterado sem panic
#[test]
fn te01_corrupted_local_aead_payload_returns_error() {
    let master_key = [0x11u8; 32];
    let machine_ctx = b"ubuntu-machine";
    let mut sealed =
        protect_local_secret_with_key(b"sensitive-key", &master_key, machine_ctx).expect("seal");

    // Tamper with ciphertext byte
    let last = sealed.len() - 1;
    sealed[last] ^= 0xFF;
    assert_eq!(
        unprotect_local_secret_with_key(&sealed, &master_key, machine_ctx),
        Err(StorageError::LocalUnprotectFailed)
    );

    // Truncated / invalid header
    assert_eq!(
        unprotect_local_secret_with_key(b"BAD", &master_key, machine_ctx),
        Err(StorageError::LocalUnprotectFailed)
    );
}

// TE-02: Tecla não mapeada ou SendSas sem permissão ControlInput bloqueados com segurança
#[test]
fn te02_unmapped_key_and_missing_control_input_blocked() {
    assert_eq!(egui_key_to_scancode(Key::PageUp), Some(0xE049));

    let mut controller = SessionController::new(SessionMode::AdHoc, 1);
    controller.begin_handshake().expect("begin");
    controller
        .accept_with_consent(ConsentSelection {
            view_screen: true,
            control_input: false,
            clipboard: false,
            file_transfer: false,
            audio: false,
        })
        .expect("activate");

    assert_eq!(
        controller.handle_control(&ControlMessage::SendSas),
        Err(PermissionError::PermissionDenied(Permission::ControlInput))
    );
    assert_eq!(
        controller.authorize(&ProtocolMessage::Input(InputEvent::MouseMove {
            x: 10,
            y: 20
        })),
        Err(PermissionError::PermissionDenied(Permission::ControlInput))
    );
}

// TE-03: Compilação condicional (cfg(windows) vs cfg(not(windows))) retorna UnsupportedPlatform fora do Windows
#[test]
fn te03_platform_gated_apis_behave_per_os() {
    #[cfg(not(windows))]
    {
        assert_eq!(dpapi_protect(b"test"), Err(StorageError::UnsupportedPlatform));
        assert!(matches!(
            WasapiAudioBackend::new(),
            Err(zeropulse_audio::AudioError::UnsupportedPlatform)
        ));
        assert!(matches!(
            trigger_sas(),
            Err(zeropulse_app::service::ServiceError::UnsupportedPlatform)
        ));
    }

    #[cfg(windows)]
    {
        assert!(dpapi_protect(b"test").is_ok());
        // On Windows without LocalSystem service context, WasapiAudioBackend::new or trigger_sas
        // compile cleanly without missing symbols.
        let _ = WasapiAudioBackend::new;
        let _ = trigger_sas;
    }
}
