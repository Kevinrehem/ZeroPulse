# Proposal: Enhance Audio Streaming, Video/Input Latency, Mid-Session Permissions, and Desktop UI

> **Change ID:** `enhance-audio-streaming-ui-permissions`
> **Created:** 2026-12-07
> **Status:** approved

## Summary
Wire real end-to-end WASAPI audio capture (global and per-process loopback) + Opus encoding/decoding + WASAPI audio playback on the Client; decouple video capture/encoding from the network/input loop and integrate `PrioritizedMux`, input coalescing, and latest-frame rendering to eliminate video stutter and mouse teleportation; enable mid-session `ControlMessage::PermissionUpdate` toggling from the Host UI; and modernize the `eframe`/`egui` desktop UI with a cohesive dark theme, card layout, and session telemetry bar.

## Motivation
1. **No audio on the Client:** `WasapiAudioBackend` is currently a stub (`read_global_frame`/`read_pid_frame` return `Ok(None)`), `run_active_session_loop` does not pump `MediaAudio`, and the Client has no audio playback backend.
2. **Video stutter & mouse teleportation:** `run_active_session_loop` blocks synchronously on capture, `OpenH264Encoder`, and a `250 µs` sleep per 1200-byte UDP chunk, starving `Input` and `recv_bytes`. `PrioritizedMux` is unused, `ZeroPulseApp::update` uploads every queued frame instead of the latest, and `PointerMoved` events are sent without coalescing.
3. **Static mid-session permissions:** `ControlMessage::PermissionUpdate` exists in `zeropulse-core` but is neither handled in `run_active_session_loop` nor exposed in the Host active-session UI.
4. **Basic UI:** The desktop app uses default `egui` styling with no visual hierarchy or session status indicators.

## Scope
- **In scope:**
  - `crates/zeropulse-audio/src/wasapi.rs` & `lib.rs`: real WASAPI `IAudioClient`/`IAudioCaptureClient` capture (global + per-process loopback) and WASAPI `IAudioRenderClient` playback backend (`WasapiPlaybackBackend`), using existing `windows = "0.59"` dependency.
  - `crates/zeropulse-app/src/network.rs`: `OpusCodec` + `MediaAudio` streaming/playback; decoupled video capture/encode worker thread; `PrioritizedMux` integration; removal of synchronous per-chunk `thread::sleep`; `ControlMessage::PermissionUpdate` handling; `MonitorSwitch` updating `host_input` screen dimensions.
  - `crates/zeropulse-net/src/transport.rs`: reduce Relay poll blocking timeout or non-blocking poll path.
  - `crates/zeropulse-codec/src/video_cpu.rs`: reuse decode buffer to avoid per-frame allocations and optimize R/B swap.
  - `crates/zeropulse-app/src/input.rs`: coalesce `PointerMoved` events per poll/frame.
  - `crates/zeropulse-app/src/ui/*.rs`: latest-frame drop in `update()`, Host active-session audio & permission controls, Client permission indicator & telemetry, and cohesive dark theme + card-based UI redesign.
- **Out of scope:**
  - Linux/macOS audio capture/playback implementations (trait boundaries preserved for future phases).
  - Hardware D3D11 MFT encoder (`zeropulse-codec/src/video_mft.rs`) unless straightforward.

## Proposed Solution

### Impacted Files
| File | Change |
| :--- | :--- |
| `crates/zeropulse-audio/Cargo.toml` | Enable required `Win32_Media_Audio`, `Win32_System_Com_StructuredStorage`, `Win32_Devices_FunctionDiscovery` features on `windows` if needed |
| `crates/zeropulse-audio/src/wasapi.rs` | Implement `IAudioClient`/`IAudioCaptureClient` global & per-process capture and `WasapiPlaybackBackend` (`IAudioRenderClient`) |
| `crates/zeropulse-audio/src/lib.rs` | Export playback trait/backend |
| `crates/zeropulse-net/src/transport.rs` | Reduce relay `recv_bytes` blocking overhead |
| `crates/zeropulse-codec/src/video_cpu.rs` | Reuse decoder RGBA buffer to eliminate per-frame heap allocation |
| `crates/zeropulse-app/src/input.rs` | Coalesce consecutive `PointerMoved` events |
| `crates/zeropulse-app/src/network.rs` | Decouple video capture/encode thread, integrate `PrioritizedMux`, wire `MediaAudio` + `OpusCodec` + `WasapiPlaybackBackend`, handle `PermissionUpdate`, update `host_input` dimensions on `MonitorSwitch` |
| `crates/zeropulse-app/src/ui/mod.rs` | Custom dark theme (`egui::Visuals`), latest-frame upload, Host audio & permission controls, session telemetry |
| `crates/zeropulse-app/src/ui/home.rs` | Card-based home layout & polished typography/buttons |
| `crates/zeropulse-app/src/ui/viewport.rs` | Polished toolbar with FPS/mode/permission badges |
| `crates/zeropulse-app/src/ui/audio_panel.rs` | Compact styled audio panel usable both on home and active Host session |
| `crates/zeropulse-app/src/ui/consent_modal.rs` | Styled consent modal |
| `crates/zeropulse-app/src/ui/service_panel.rs` | Styled service panel |

## Acceptance Criteria
- **Given** an active session with `Permission::Audio`, **When** audio plays on the Host (global or selected PID), **Then** the Client decodes `MediaAudio` via `OpusCodec` and plays it via WASAPI.
- **Given** an active session streaming video, **When** the user moves the mouse on the Client, **Then** `Input` packets bypass video chunk queues via `PrioritizedMux` and `PointerMoved` coalescing prevents cursor teleportation.
- **Given** an active session, **When** the Host toggles a permission checkbox in the active session panel, **Then** `ControlMessage::PermissionUpdate` is sent over E2EE and both Host enforcement and Client UI update immediately.
- **Given** the desktop application, **When** rendered, **Then** all views use the cohesive dark theme and card layout in PT-BR.

## Defensive Security & Validation Considerations
- All `MediaAudio`, `PermissionUpdate`, and `Input` messages remain encrypted/authenticated via `SessionCipher` (`ChaCha20-Poly1305`) and gated by `SessionPermissions`.
- `PermissionUpdate` from Client is ignored by Host (only Host/Responder is authoritative for granting/revoking session permissions).
- Audio PCM buffers and Opus packet sizes are bounds-checked before decoding/playback.
