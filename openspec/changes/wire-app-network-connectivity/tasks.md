# Tasks: wire-app-network-connectivity

- [ ] 1. Update `AppConfig` defaults (`ws://zeropulse.dungeoneer.app:8089`, `zeropulse.dungeoneer.app:3478`), add `load`/`save` (with corrupt-JSON fallback and URL validation), and add `SessionController::reset()` in `crates/zeropulse-app/src/session.rs`.
- [ ] 2. Create `crates/zeropulse-app/src/network.rs` with `NetCommand`, `NetEvent`, and `NetworkWorker` running `SignalingClient`, input/payload validation, ICE/STUN-lite, `RelayClient` fallback, and `EphemeralHandshake` (`NetworkTransport` on a dedicated OS thread).
- [ ] 3. Export `pub mod network;` in `crates/zeropulse-app/src/lib.rs`.
- [ ] 4. Add `HomeAction::SaveAndReconnect` and `"Save & Reconnect"` button in `crates/zeropulse-app/src/ui/home.rs`.
- [ ] 5. Wire `ZeroPulseApp` in `crates/zeropulse-app/src/ui/mod.rs` to persist `config.json`, retain `Arc<DeviceIdentity>`, poll `NetEvent`s, validate `adhoc_code` / `peer_id`, trigger real `show_consent_modal`, and send `NetCommand`s.
- [ ] 6. Add unit and integration tests covering `AppConfig` persistence (including corrupt JSON), invalid `peer_id` / `signaling_url` / `adhoc_code` rejection, consent accept/reject + `reset()`, relay fallback, and `EphemeralHandshake` over `zeropulse-server`.

## Review Gate
- [ ] `cargo test -p zeropulse-app` passes all unit and integration tests.
- [ ] `cargo clippy -p zeropulse-app --all-targets -- -D warnings` passes with zero warnings.
- [ ] `cargo fmt --all -- --check` passes.
- [ ] `cargo build --release -p zeropulse-app` succeeds.
