# Proposal: Wire Real Network Connectivity into `zeropulse-app`

## Summary
Connect the desktop GUI (`zeropulse-app`) to `zeropulse-net` and `zeropulse-core` so peers can register on `zeropulse-server`, exchange `Offer`/`Answer`/`IceCandidate` signaling messages, display the real host consent modal, and establish an E2EE `NetworkTransport` session (P2P UDP hole punching with `RelayClient` fallback). Also persist `AppConfig` (`config.json`) with `ws://zeropulse.dungeoneer.app:8089` and `zeropulse.dungeoneer.app:3478` as defaults.

## Motivation
Currently, `HomeAction::ConnectToPeer` in `crates/zeropulse-app/src/ui/mod.rs` only updates `status_msg` without opening a `SignalingClient` connection, and `AppConfig` is never saved to disk. As a result, neither host nor client registers on `zeropulse-server` and the consent modal never triggers remotely.

## Scope
- **In scope:**
  - `AppConfig` defaults (`ws://zeropulse.dungeoneer.app:8089`, `zeropulse.dungeoneer.app:3478`) and JSON persistence (`load`/`save`) in `config.json`.
  - `SessionController::reset()` to allow new sessions after rejection or disconnect.
  - Background `tokio` worker (`crates/zeropulse-app/src/network.rs`) driving `SignalingClient`, `discover_reflexive_addr`, `punch_hole`, `RelayClient` fallback, and `EphemeralHandshake` -> `SessionCipher`.
  - UI wiring in `ui/home.rs` ("Save & Reconnect") and `ui/mod.rs` (`NetCommand`/`NetEvent` loop, real consent modal trigger, ad-hoc code validation).
  - Unit and integration tests for config persistence, input validation, signaling/consent flow, relay fallback, and E2EE handshake.
- **Out of scope:**
  - Full video/audio media streaming loop (`zeropulse-capture`/`zeropulse-codec`/`zeropulse-audio` frame pumping over `PrioritizedMux`).
  - Unattended password/key remote authentication over signaling (remains local-only via `UnattendedAuthenticator` in this change).

## Proposed Solution

### Approach
1. **Configuration & Lifecycle (`session.rs`):** Update `AppConfig::default()` to `ws://zeropulse.dungeoneer.app:8089` and `zeropulse.dungeoneer.app:3478`. Add `AppConfig::load(path)` (falling back to `Default` on missing/corrupt JSON) and `AppConfig::save(path)` (writing via a temporary file + rename or validated `serde_json::to_string_pretty`). Add `SessionController::reset()` so `PendingConsent`/`Closed` returns cleanly to `Idle`.
2. **Async Network Worker (`network.rs`):** Run a `tokio::runtime::Runtime` owned by `ZeroPulseApp`. The worker connects `SignalingClient::connect(&config.signaling_url, device_id.short_hex())` and drives a single `tokio::select!` loop over `signaling.recv()` and `cmd_rx.recv()`.
   - Outgoing `ConnectToPeer`: validates `remote_peer_id` via `validate_peer_id`, sends `SignalingMessage::Offer { from, to, sdp }` carrying the entered `remote_code` as JSON metadata.
   - Incoming `Offer` on host: verifies `adhoc_code` before/upon surfacing `NetEvent::IncomingOffer { from, code }` to the UI; UI calls `SessionController::begin_handshake()` and opens `show_consent_modal`.
   - Acceptance (`AcceptOffer`) / Rejection (`RejectOffer`): sends `SignalingMessage::Answer`, exchanges `IceCandidate`s via `discover_reflexive_addr`, attempts `punch_hole`, and falls back to `RelayTokenRequest` + `RelayClient::register_allocation` on timeout.
   - Because `NetworkTransport::send_bytes`/`recv_bytes` call `runtime.block_on(...)`, `NetworkTransport` and `EphemeralHandshake` run on a dedicated OS thread (`std::thread::spawn`) rather than inside a `tokio` async task.
3. **UI Bridge (`ui/home.rs`, `ui/mod.rs`):** Retain `Arc<DeviceIdentity>` in `ZeroPulseApp`, add `"Save & Reconnect"` (`HomeAction::SaveAndReconnect`), and poll `NetEvent`s in `ZeroPulseApp::update` using non-blocking `try_recv()` + `ctx.request_repaint()`.

### Impacted Files
| File | Change |
| :--- | :--- |
| `crates/zeropulse-app/src/session.rs` | Update `AppConfig::default()`, add `load`/`save`, add `SessionController::reset()` |
| `crates/zeropulse-app/src/network.rs` | New module: `NetCommand`, `NetEvent`, `NetworkWorker`, ICE/Relay + `EphemeralHandshake` |
| `crates/zeropulse-app/src/lib.rs` | Export `pub mod network;` |
| `crates/zeropulse-app/src/ui/home.rs` | Add `HomeAction::SaveAndReconnect` and `"Save & Reconnect"` button |
| `crates/zeropulse-app/src/ui/mod.rs` | Load/save `config.json`, retain `Arc<DeviceIdentity>`, wire `NetCommand`/`NetEvent` |
| `crates/zeropulse-app/tests/network_integration_tests.rs` | Integration tests for config persistence, signaling/consent flow, and E2EE handshake |

## Acceptance Criteria
- **Given** no `config.json` exists in `app_config_dir()`, **When** `AppConfig::load` is called, **Then** it returns `signaling_url = "ws://zeropulse.dungeoneer.app:8089"` and `relay_addr = "zeropulse.dungeoneer.app:3478"`.
- **Given** a user edits `signaling_url` or `relay_addr` and clicks `"Save & Reconnect"`, **When** `AppConfig::save` runs, **Then** `config.json` is persisted and the worker reconnects to the updated URL.
- **Given** `ZeroPulseApp` starts, **When** `NetworkWorker` connects to `signaling_url`, **Then** it registers `device_id.short_hex()` and emits `NetEvent::Registered`.
- **Given** an invalid `remote_peer_id` or wrong `adhoc_code`, **When** `ConnectToPeer` or incoming `Offer` validation runs, **Then** the request is rejected with a clear error/status and the consent modal is not opened.
- **Given** a valid `Offer` arrives, **When** the host accepts or rejects in the consent modal, **Then** `Answer` is sent; on rejection `SessionController::reset()` returns the host to `Idle`.
- **Given** an accepted `Offer`, **When** `punch_hole` succeeds or falls back to `RelayClient`, **Then** `NetworkTransport` runs on a dedicated OS thread and both peers complete `EphemeralHandshake::finish` to derive `SessionCipher`; on failure, both peers emit `NetEvent::Error` and reset cleanly.

## Defensive Security & Validation Considerations
- **Input validation:** Validate `remote_peer_id` with `zeropulse_net::validate_peer_id` (`4..=64` ASCII alphanumeric/`-`/`_`), validate `signaling_url` starts with `ws://` or `wss://` before connecting, validate `relay_addr` resolves to `SocketAddr`, and safely parse `config.json` / `SignalingMessage::Offer` payloads without panicking on malformed input.
- **Secret isolation:** `config.json` stores only non-secret endpoints (`signaling_url`, `relay_addr`, `download_dir`). E2EE keys are derived ephemerally via `EphemeralHandshake` (`Ed25519` + `X25519` + `HKDF-SHA256`) and `SessionCipher` (`ChaCha20-Poly1305`).
- **Transport note:** Defaulting to `ws://zeropulse.dungeoneer.app:8089` (per user request for direct Docker port without TLS) sends signaling metadata in plaintext, while the session transport itself remains E2EE; `wss://` remains supported when a TLS endpoint is configured.

## Testing Strategy & Shift-Left Plan
- **Unit tests (`#[cfg(test)]` in `session.rs` and `network.rs`):**
  - Happy path: `AppConfig::default()` values, `AppConfig::save` + `AppConfig::load` roundtrip, `SessionController::reset()` state transition.
  - Edge/negative cases: `AppConfig::load` with missing or corrupt JSON falls back safely to defaults; invalid `signaling_url` scheme rejected; `validate_peer_id` rejects malformed IDs; wrong `adhoc_code` rejects incoming `Offer` payload.
- **Integration tests (`crates/zeropulse-app/tests/network_integration_tests.rs`):**
  - Spin up in-process `zeropulse_server::start_server` on `127.0.0.1:0` (or ephemeral ports), connect two `NetworkWorker` instances (host + client), verify `Registered`, `Offer` -> host consent accept/reject -> `Answer`, P2P / `RelayClient` fallback, and `EphemeralHandshake` -> `SessionCipher` encrypted frame exchange.

## Risks and Mitigations
| Risk | Mitigation |
| :--- | :--- |
| Plaintext `ws://` signaling exposes peer IDs/codes in transit | E2EE protects session traffic; `wss://` is supported in UI/config whenever TLS/reverse proxy is enabled |
| UDP hole punching fails behind symmetric NAT | Automatic fallback to `RelayTokenRequest` + `RelayClient` on `HolePunchTimeout` |
| Calling `NetworkTransport::block_on` inside a `tokio` task panics | Run `NetworkTransport` and `EphemeralHandshake` on a dedicated `std::thread::spawn` OS thread |
| Network I/O blocking `eframe` UI thread | Strictly non-blocking `try_recv()` polling in `ZeroPulseApp::update` |
