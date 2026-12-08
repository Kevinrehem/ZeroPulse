# Tasks: Enhance Audio Streaming, Video/Input Latency, Mid-Session Permissions, and Desktop UI

> **Change ID:** `enhance-audio-streaming-ui-permissions`
> **Linked Proposal:** [proposal.md](./proposal.md)
> **Status:** in-progress

---

## Implementation Tasks

- [x] Implement real WASAPI global & per-process loopback capture and `WasapiPlaybackBackend` in `crates/zeropulse-audio`
- [x] Wire `MediaAudio` + `OpusCodec` + `WasapiPlaybackBackend` into `crates/zeropulse-app/src/network.rs`
- [x] Decouple Host video capture/encode thread, integrate `PrioritizedMux`, remove per-chunk synchronous sleep, and optimize `OpenH264Decoder` buffer reuse
- [x] Add `PointerMoved` coalescing in `input.rs`, latest-frame drop in `ui/mod.rs`, and `host_input` screen dimension updates on `MonitorSwitch`
- [x] Wire mid-session `ControlMessage::PermissionUpdate` in `network.rs` and Host/Client UI
- [x] Redesign desktop UI theme and layouts across `crates/zeropulse-app/src/ui/*.rs`

## Test Tasks

- [x] Add unit tests for `PointerMoved` coalescing, `OpenH264Decoder` buffer reuse, and `PermissionUpdate` handling
- [x] Run `cargo test --workspace` and `cargo clippy --workspace --all-targets -- -D warnings`

## Review Gate

- [x] All implementation tasks complete
- [x] All tests passing
- [x] Proposal acceptance criteria verified
