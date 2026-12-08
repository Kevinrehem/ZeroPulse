# Tasks: fix-session-media-audio-ptbr

- [ ] 1. Fix `PROPVARIANT` (`VT_BLOB`) heap corruption in `crates/zeropulse-audio/src/wasapi.rs` using `CoTaskMemAlloc` + dedicated MTA thread.
- [ ] 2. Implement E2EE active-session loop in `crates/zeropulse-app/src/network.rs` (Host DXGI capture + OpenH264 encode, Client OpenH264 decode, `MonitorCount`/`MonitorSwitch`, `InputEvent`, `Disconnect`, `Role` propagation).
- [ ] 3. Update `crates/zeropulse-app/src/ui/mod.rs` for Host vs Client active UI, `viewport.upload_frame`, `remote_monitor_count`, and bidirectional `Disconnect`.
- [ ] 4. Translate all user-facing strings to PT-BR in `main.rs`, `session.rs`, `network.rs`, `ui/mod.rs`, `ui/home.rs`, `ui/viewport.rs`, `ui/audio_panel.rs`, `ui/consent_modal.rs`, and `ui/service_panel.rs`.
- [ ] 5. Add unit/integration tests for `MonitorCount`/`Disconnect` E2EE exchange and `OpenH264` roundtrip.

## Review Gate
- [ ] `cargo test --workspace` (or `-p zeropulse-app -p zeropulse-audio`) passes.
- [ ] `cargo build --release -p zeropulse-app` succeeds.
