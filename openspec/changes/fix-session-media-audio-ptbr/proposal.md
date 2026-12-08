# Proposal: Fix Active Session Media, Host/Client UI, WASAPI Audio Crash, and PT-BR Localization

## Summary
Implement the real E2EE active-session loop in `zeropulse-app` (DXGI screen capture + OpenH264 video encode/decode + `GpuVideoViewport::upload_frame`, `MonitorCount`/`MonitorSwitch`, `InputEvent` forwarding, and bidirectional `Disconnect`), separate Host (`Responder`) vs Client (`Initiator`) active-session UIs, fix the `PROPVARIANT`/`VT_BLOB` heap corruption crash in `zeropulse-audio/src/wasapi.rs`, and translate all user-facing strings in `zeropulse-app` to PT-BR.

## Motivation
After signaling and consent succeed, the session currently stays stuck on `"Waiting for remote video stream (wgpu 60+ FPS)..."`, both Host and Client render the viewer viewport, `Disconnect` does not notify the remote peer, the Client displays its own monitor count instead of the Host's, toggling an audio application checkbox crashes due to `CoTaskMemFree` on a stack pointer in `activate_process_loopback`, and the UI is in English.

## Scope
- **In scope:**
  - Fix `WasapiAudioBackend::activate_process_loopback` in `crates/zeropulse-audio/src/wasapi.rs` (`CoTaskMemAlloc` for `AUDIOCLIENT_ACTIVATION_PARAMS` + dedicated MTA thread).
  - Keep `NetworkTransport` + `SessionCipher` alive after `EphemeralHandshake` in `crates/zeropulse-app/src/network.rs` to stream `MediaVideo`, `MonitorCount`, `MonitorSwitch`, `InputEvent`, `SendSas`, and `Disconnect`.
  - Distinguish Host vs Client in `NetEvent::SessionEstablished` and `crates/zeropulse-app/src/ui/mod.rs` (Host active panel vs Client `GpuVideoViewport` with `upload_frame` and `remote_monitor_count`).
  - Translate all user-facing strings in `crates/zeropulse-app/src/` to PT-BR.
  - Unit & integration tests for WASAPI activation safety, `OpenH264Encoder`/`OpenH264Decoder` roundtrip, and `MonitorCount`/`Disconnect` E2EE protocol exchange.
- **Out of scope:**
  - Per-application WASAPI audio streaming over the network (`MediaAudio` frame pumping).

## Proposed Solution

### Approach
1. **WASAPI Crash Fix (`wasapi.rs`):** Allocate `AUDIOCLIENT_ACTIVATION_PARAMS` with `CoTaskMemAlloc` so `PropVariantClear` on `PROPVARIANT` drop frees valid heap memory, and run COM activation inside a dedicated `std::thread::spawn` with `COINIT_MULTITHREADED` + `CoUninitialize`.
2. **Active E2EE Media/Control Loop (`network.rs`):** After `EphemeralHandshake::finish`, pass `(NetworkTransport, SessionCipher)` into `run_active_session_loop` with a `SessionCommand` channel from `NetworkWorker`.
   - Host (`Responder`): sends `ControlMessage::MonitorCount`, captures frames via `DxgiDuplicator` + `CaptureSession` (on `#[cfg(windows)]`), encodes with `OpenH264Encoder`, encrypts with `SessionCipher`, and sends `ProtocolMessage::MediaVideo`. Handles incoming `MonitorSwitch`, `Input`, `SendSas`, and `Disconnect`.
   - Client (`Initiator`): receives `MediaVideo` -> `OpenH264Decoder::decode_packet` -> `NetEvent::VideoFrame(CapturedFrame)`, updates `NetEvent::RemoteMonitorCount`, and encrypts/sends `InputEvent`, `MonitorSwitch`, `SendSas`, and `Disconnect`.
3. **Host/Client UI & PT-BR (`ui/*.rs`, `main.rs`, `session.rs`, `network.rs`):** Add `active_role: Option<HandshakeRole>`, `active_peer_id: String`, and `remote_monitor_count: usize` to `ZeroPulseApp`. Render a Host session status panel when `Responder`, render `render_viewport` when `Initiator`, call `viewport.upload_frame`, and translate all UI/status strings to PT-BR.

### Impacted Files
| File | Change |
| :--- | :--- |
| `crates/zeropulse-audio/src/wasapi.rs` | `CoTaskMemAlloc` for `VT_BLOB` + MTA thread for `activate_process_loopback` |
| `crates/zeropulse-app/src/network.rs` | Active E2EE session loop, video encode/decode, monitor/input/disconnect, PT-BR messages |
| `crates/zeropulse-app/src/ui/mod.rs` | Host vs Client active UI, `upload_frame`, `remote_monitor_count`, PT-BR status |
| `crates/zeropulse-app/src/ui/home.rs` | PT-BR localization |
| `crates/zeropulse-app/src/ui/viewport.rs` | PT-BR localization |
| `crates/zeropulse-app/src/ui/audio_panel.rs` | PT-BR localization |
| `crates/zeropulse-app/src/ui/consent_modal.rs` | PT-BR localization |
| `crates/zeropulse-app/src/ui/service_panel.rs` | PT-BR localization |
| `crates/zeropulse-app/src/session.rs` | PT-BR validation error messages |
| `crates/zeropulse-app/src/main.rs` | PT-BR window title |
| `crates/zeropulse-app/tests/network_integration_tests.rs` | Tests for `MonitorCount`/`Disconnect` E2EE & `OpenH264` roundtrip |

## Acceptance Criteria
- **Given** a Windows host, **When** a user toggles an audio application checkbox, **Then** the application does not crash with heap corruption.
- **Given** an active E2EE session, **When** the Host is `Responder` and Client is `Initiator`, **Then** the Host shows a Host active-session panel and the Client shows the remote video viewport receiving decoded frames.
- **Given** an active session, **When** the Host has `N` monitors, **Then** the Client displays `N` monitor buttons from `ControlMessage::MonitorCount`.
- **Given** an active session, **When** either peer clicks "Desconectar", **Then** `ControlMessage::Disconnect` is sent and both peers return to the home screen.
- **Given** any UI screen or status message in `zeropulse-app`, **When** rendered, **Then** all user-facing text is in PT-BR.

## Defensive Security & Validation Considerations
- All `ProtocolMessage`s (`MediaVideo`, `Control`, `Input`) are encrypted/authenticated with `SessionCipher` (`ChaCha20-Poly1305`) and checked against `SessionPermissions` before execution.
- `CoTaskMemAlloc` null-pointer check before writing `AUDIOCLIENT_ACTIVATION_PARAMS`.
- Invalid/corrupt H.264 frames or `Frame::decode` errors are safely ignored/logged without panicking.

## Testing Strategy & Shift-Left Plan
- **Unit tests:** `wasapi.rs` activation allocation/error handling; `session.rs` PT-BR URL validation.
- **Integration tests (`network_integration_tests.rs`):** Encrypted `ControlMessage::MonitorCount` + `ControlMessage::Disconnect` exchange over `NetworkTransport` + `SessionCipher`, and `OpenH264Encoder` -> `OpenH264Decoder` frame roundtrip.

## Risks and Mitigations
| Risk | Mitigation |
| :--- | :--- |
| DXGI capture fails on headless/locked session or Linux client | Gate DXGI capture under `#[cfg(windows)]` and emit `NetEvent::Error` on failure without crashing |
| `NetworkTransport` single-owner borrow between send/recv | Run single loop in active-session thread polling `SessionCommand` `try_recv()` and `transport.recv_bytes()` |
| `AUDIOCLIENT_ACTIVATION_PARAMS` leak if `ActivateAudioInterfaceAsync` fails | `PROPVARIANT` owns the `CoTaskMemAlloc` pointer and `PropVariantClear` frees it on drop |
