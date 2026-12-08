//! Integration and unit tests for `zeropulse-app` (TP-01..TP-05, TE-01..TE-03).

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use zeropulse_app::audio::AppAudioController;
use zeropulse_app::clipboard::{ClipboardBackend, ClipboardError, ClipboardService};
use zeropulse_app::file_transfer::{
    file_sha256, prepare_outgoing_file, FileTransferError, FileTransferReceiver,
};
use zeropulse_app::input::{
    normalize_mouse_coords, to_win32_absolute_coords, vk_to_scancode, GatedInputHandler,
    InputError, RecordingInputInjector,
};
use zeropulse_app::session::{ConsentSelection, SessionController};
use zeropulse_audio::{AudioBackend, AudioBackendError, AudioProcessInfo};
use zeropulse_core::path_guard::PathError;
use zeropulse_core::{
    AudioFrame, ClipboardMessage, ControlMessage, FileTransferMessage, InputEvent, Permission,
    PermissionError, ProtocolMessage, SessionMode, SessionPermissions, SessionState,
    MAX_CLIPBOARD_BYTES,
};

static NEXT_TEMP_ID: AtomicU64 = AtomicU64::new(1);

fn temp_test_dir(prefix: &str) -> PathBuf {
    let id = NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("zeropulse_app_test_{prefix}_{id}"));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create temp test dir");
    dir
}

#[derive(Default)]
struct MockClipboard {
    text: Option<String>,
    image: Option<(u32, u32, Vec<u8>)>,
}

impl ClipboardBackend for MockClipboard {
    fn get_text(&mut self) -> Result<Option<String>, ClipboardError> {
        Ok(self.text.clone())
    }

    fn set_text(&mut self, text: &str) -> Result<(), ClipboardError> {
        self.text = Some(text.to_owned());
        Ok(())
    }

    fn get_image(&mut self) -> Result<Option<(u32, u32, Vec<u8>)>, ClipboardError> {
        Ok(self.image.clone())
    }

    fn set_image(&mut self, width: u32, height: u32, rgba: &[u8]) -> Result<(), ClipboardError> {
        self.image = Some((width, height, rgba.to_vec()));
        Ok(())
    }
}

#[derive(Default)]
struct MockAudioBackend {
    active_pids: Vec<u32>,
    global_started: bool,
}

impl AudioBackend for MockAudioBackend {
    fn start_process_loopback(&mut self, pid: u32) -> Result<(), AudioBackendError> {
        if !self.active_pids.contains(&pid) {
            self.active_pids.push(pid);
        }
        Ok(())
    }

    fn start_global_loopback(&mut self) -> Result<(), AudioBackendError> {
        self.global_started = true;
        Ok(())
    }

    fn stop_pid(&mut self, pid: u32) {
        self.active_pids.retain(|&p| p != pid);
    }

    fn read_pid_frame(&mut self, pid: u32) -> Result<Option<AudioFrame>, AudioBackendError> {
        if self.active_pids.contains(&pid) {
            Ok(Some(AudioFrame {
                sample_rate: 48_000,
                channels: 2,
                timestamp_us: 100,
                samples: vec![0.25; 960],
            }))
        } else {
            Ok(None)
        }
    }

    fn read_global_frame(&mut self) -> Result<Option<AudioFrame>, AudioBackendError> {
        Ok(None)
    }
}

// TP-01: Mouse coordinate normalization and keyboard scancode mapping
#[test]
fn tp01_mouse_coords_and_scancode_mapping() {
    assert_eq!(normalize_mouse_coords(0.0, 0.0, 960.0, 540.0, 1920, 1080), (0, 0));
    assert_eq!(
        normalize_mouse_coords(960.0, 540.0, 960.0, 540.0, 1920, 1080),
        (1919, 1079)
    );
    assert_eq!(to_win32_absolute_coords(0, 0, 1920, 1080), (0, 0));
    assert_eq!(to_win32_absolute_coords(1919, 1079, 1920, 1080), (65535, 65535));

    // 'A' -> 0x1E, Tab -> 0x0F, Alt -> 0x38, Left Win -> 0xE05B (extended)
    assert_eq!(vk_to_scancode(0x41), Some(0x1E));
    assert_eq!(vk_to_scancode(0x09), Some(0x0F));
    assert_eq!(vk_to_scancode(0x12), Some(0x38));
    assert_eq!(vk_to_scancode(0x5B), Some(0xE05B));
}

// TP-02: Valid file transfer in temp dir with identical SHA-256 hash
#[test]
fn tp02_valid_file_transfer_hash_matches() {
    let src_dir = temp_test_dir("tp02_src");
    let dst_dir = temp_test_dir("tp02_dst");
    let src_file = src_dir.join("payload.bin");
    let payload = vec![0x5Au8; 150_000]; // spans multiple 64 KiB chunks
    fs::write(&src_file, &payload).expect("write source file");

    let perms = SessionPermissions::all();
    let (chunks, expected_hash) =
        prepare_outgoing_file(perms, 42, "docs/payload.bin", &src_file).expect("chunk file");
    assert!(chunks.len() >= 3);

    let mut receiver = FileTransferReceiver::new(dst_dir.clone());
    let mut final_path = None;
    for chunk in &chunks {
        if let Some(p) = receiver.receive_chunk(perms, chunk).expect("receive chunk") {
            final_path = Some(p);
        }
    }

    let received_path = final_path.expect("final path should be returned");
    assert_eq!(file_sha256(&received_path).expect("hash dst"), expected_hash);

    let _ = fs::remove_dir_all(&src_dir);
    let _ = fs::remove_dir_all(&dst_dir);
}

// TP-03: SessionPermissions bitmask applied from UI/Controller consent selection
#[test]
fn tp03_consent_selection_applies_exact_bitmask() {
    let mut controller = SessionController::new(SessionMode::AdHoc, 2);
    controller.begin_handshake().expect("begin handshake");

    let selection = ConsentSelection {
        view_screen: true,
        control_input: false,
        clipboard: true,
        file_transfer: false,
        audio: true,
    };
    let state = controller.accept_with_consent(selection).expect("activate");
    let SessionState::Active { permissions, .. } = state else {
        panic!("expected Active state");
    };

    assert!(permissions.has(Permission::ViewScreen));
    assert!(!permissions.has(Permission::ControlInput));
    assert!(permissions.has(Permission::Clipboard));
    assert!(!permissions.has(Permission::FileTransfer));
    assert!(permissions.has(Permission::Audio));
}

// TP-04: Granular per-app audio selection and mute
#[test]
fn tp04_granular_per_app_audio_selection_and_mute() {
    let perms = SessionPermissions::all();
    let mut audio = AppAudioController::with_backend(MockAudioBackend::default(), perms)
        .expect("init audio controller");

    audio.set_known_processes(vec![
        AudioProcessInfo {
            pid: 1001,
            name: "browser.exe".to_owned(),
            active: true,
        },
        AudioProcessInfo {
            pid: 2002,
            name: "music.exe".to_owned(),
            active: true,
        },
    ]);

    audio.toggle_pid(1001).expect("select pid 1001");
    assert!(audio.selected_pids().contains(&1001));
    assert!(!audio.selected_pids().contains(&2002));

    let frame = audio
        .poll_audio(perms)
        .expect("poll audio")
        .expect("expected audio frame from pid 1001");
    assert_eq!(frame.sample_rate, 48_000);

    // Muting stops outgoing frames without losing selection
    audio.set_muted(true);
    assert!(audio.poll_audio(perms).expect("poll while muted").is_none());
}

// TP-05: Monitor switch command updates active monitor without closing session
#[test]
fn tp05_monitor_switch_preserves_active_session() {
    let mut controller = SessionController::new(SessionMode::AdHoc, 3);
    controller.begin_handshake().expect("begin handshake");
    controller
        .accept_with_consent(ConsentSelection::default())
        .expect("activate");

    assert_eq!(controller.active_monitor_index(), 0);
    controller
        .handle_control(&ControlMessage::MonitorSwitch { monitor_index: 2 })
        .expect("switch monitor");

    assert_eq!(controller.active_monitor_index(), 2);
    assert!(matches!(controller.state(), SessionState::Active { .. }));
}

// TE-01: Path traversal attempt blocked by path_guard
#[test]
fn te01_path_traversal_blocked_by_path_guard() {
    let dst_dir = temp_test_dir("te01_dst");
    let mut receiver = FileTransferReceiver::new(dst_dir.clone());
    let malicious = FileTransferMessage {
        transfer_id: 7,
        relative_path: "../../Windows/System32/evil.dll".to_owned(),
        offset: 0,
        data: b"nope".to_vec(),
        is_last: true,
    };

    let err = receiver
        .receive_chunk(SessionPermissions::all(), &malicious)
        .expect_err("traversal must be rejected");
    assert!(matches!(
        err,
        FileTransferError::InvalidPath(PathError::TraversalAttempt)
    ));

    let _ = fs::remove_dir_all(&dst_dir);
}

// TE-02: Oversized clipboard payload rejected without OOM
#[test]
fn te02_oversized_clipboard_payload_rejected() {
    let mut service = ClipboardService::new(MockClipboard::default());
    let oversized_text = "A".repeat(MAX_CLIPBOARD_BYTES + 1);
    let msg = ClipboardMessage {
        utf8_text: oversized_text,
    };

    let err = service
        .apply_incoming_text(SessionPermissions::all(), &msg)
        .expect_err("oversized clipboard must fail");
    assert_eq!(
        err,
        ClipboardError::PayloadTooLarge {
            size: MAX_CLIPBOARD_BYTES + 1,
            max: MAX_CLIPBOARD_BYTES,
        }
    );
}

// TE-03: Events received after runtime permission revocation are rejected immediately
#[test]
fn te03_runtime_permission_revocation_blocks_events() {
    let mut controller = SessionController::new(SessionMode::AdHoc, 1);
    controller.begin_handshake().expect("begin handshake");
    controller
        .accept_with_consent(ConsentSelection::default())
        .expect("activate with all perms");

    let mut input_handler = GatedInputHandler::new(RecordingInputInjector::default(), true, 1920, 1080);
    let key_ev = InputEvent::Key {
        scan_code: 0x1E,
        pressed: true,
    };
    input_handler
        .handle_event(controller.active_permissions(), &key_ev)
        .expect("allowed initially");

    // Host revokes ControlInput and FileTransfer at runtime
    let mut updated = controller.active_permissions();
    updated.revoke(Permission::ControlInput);
    updated.revoke(Permission::FileTransfer);
    controller
        .handle_control(&ControlMessage::PermissionUpdate {
            bitmask: updated.bits(),
        })
        .expect("update permissions");

    let input_err = input_handler
        .handle_event(controller.active_permissions(), &key_ev)
        .expect_err("input must be blocked after revocation");
    assert_eq!(
        input_err,
        InputError::Permission(PermissionError::PermissionDenied(Permission::ControlInput))
    );

    let auth_err = controller
        .authorize(&ProtocolMessage::FileTransfer(FileTransferMessage {
            transfer_id: 1,
            relative_path: "a.txt".to_owned(),
            offset: 0,
            data: vec![1, 2, 3],
            is_last: true,
        }))
        .expect_err("file transfer must be blocked after revocation");
    assert_eq!(
        auth_err,
        PermissionError::PermissionDenied(Permission::FileTransfer)
    );
}

#[derive(Default)]
struct FailingProcessAudioBackend {
    active_pids: Vec<u32>,
    global_started: bool,
    fail_pid: Option<u32>,
}

impl AudioBackend for FailingProcessAudioBackend {
    fn start_process_loopback(&mut self, pid: u32) -> Result<(), AudioBackendError> {
        if self.fail_pid == Some(pid) {
            return Err(AudioBackendError::DeviceError(format!(
                "simulated DeviceError for PID {pid}"
            )));
        }
        self.global_started = false;
        if !self.active_pids.contains(&pid) {
            self.active_pids.push(pid);
        }
        Ok(())
    }

    fn start_global_loopback(&mut self) -> Result<(), AudioBackendError> {
        self.active_pids.clear();
        self.global_started = true;
        Ok(())
    }

    fn stop_pid(&mut self, pid: u32) {
        self.active_pids.retain(|&p| p != pid);
    }

    fn read_pid_frame(&mut self, pid: u32) -> Result<Option<AudioFrame>, AudioBackendError> {
        if self.active_pids.contains(&pid) {
            Ok(Some(AudioFrame {
                sample_rate: 48_000,
                channels: 2,
                timestamp_us: 100,
                samples: vec![0.25; 960],
            }))
        } else {
            Ok(None)
        }
    }

    fn read_global_frame(&mut self) -> Result<Option<AudioFrame>, AudioBackendError> {
        if self.global_started {
            Ok(Some(AudioFrame {
                sample_rate: 48_000,
                channels: 2,
                timestamp_us: 200,
                samples: vec![0.5; 960],
            }))
        } else {
            Ok(None)
        }
    }
}

#[test]
fn tr02_toggle_pid_failure_rolls_back_and_preserves_global() {
    let perms = SessionPermissions::all();
    let backend = FailingProcessAudioBackend {
        fail_pid: Some(202),
        ..Default::default()
    };
    let mut ctrl = AppAudioController::with_backend(backend, perms).expect("init audio controller");
    ctrl.set_known_processes(vec![
        AudioProcessInfo {
            pid: 101,
            name: "app.exe".to_owned(),
            active: true,
        },
        AudioProcessInfo {
            pid: 202,
            name: "broken.exe".to_owned(),
            active: true,
        },
    ]);

    // Happy path: selecting 101 succeeds and updates selected_pids.
    ctrl.toggle_pid(101).expect("101 should succeed");
    assert!(ctrl.selected_pids().contains(&101));

    // Failure path: selecting 202 fails with DeviceError, rolls back selected_pids, and preserves GlobalLoopback.
    let err = ctrl.toggle_pid(202).expect_err("202 must fail");
    assert!(!err.to_string().is_empty());
    assert!(ctrl.selected_pids().is_empty());

    let frame = ctrl
        .poll_audio(perms)
        .expect("poll_audio should succeed via GlobalLoopback")
        .expect("global frame must remain available");
    assert_eq!(frame.samples[0], 0.5);
}

#[test]
fn te02_filter_known_pids_drops_exited_process_and_keeps_active() {
    let perms = SessionPermissions::all();
    let mut ctrl =
        AppAudioController::with_backend(MockAudioBackend::default(), perms).expect("init");
    ctrl.set_known_processes(vec![AudioProcessInfo {
        pid: 101,
        name: "app.exe".to_owned(),
        active: true,
    }]);

    let valid = ctrl.filter_known_pids(&[101, 9999]);
    assert_eq!(valid, vec![101]);

    ctrl.set_selected_pids(&valid)
        .expect("active PID should succeed after filtering terminated PID");
    assert!(ctrl.selected_pids().contains(&101));
    assert!(!ctrl.selected_pids().contains(&9999));
}
