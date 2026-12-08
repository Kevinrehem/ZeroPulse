# Spec: App Network & Session Establishment

## Requirements

### 1. Default & Persisted Configuration
- **Given** no `config.json` exists (or `config.json` is malformed) in `app_config_dir()`,
  **When** `AppConfig::load` is called,
  **Then** it returns `AppConfig::default()` with `signaling_url = "ws://zeropulse.dungeoneer.app:8089"` and `relay_addr = "zeropulse.dungeoneer.app:3478"`.
- **Given** a user edits `signaling_url` (with valid `ws://` or `wss://` scheme) or `relay_addr` and clicks `"Save & Reconnect"`,
  **When** `AppConfig::save` runs,
  **Then** `config.json` is written to disk and the background network worker reconnects to the updated `signaling_url`.

### 2. Signaling Registration & Offer/Consent Flow
- **Given** `ZeroPulseApp` starts with a valid `DeviceIdentity`,
  **When** the background `NetworkWorker` connects to `signaling_url`,
  **Then** it registers `device_id.short_hex()` via `SignalingClient::connect` and reports `NetEvent::Registered` to the UI.
- **Given** a client enters an invalid `remote_peer_id` or a host receives an `Offer` with a mismatched `adhoc_code`,
  **When** validation runs,
  **Then** the connection attempt is rejected without opening the consent modal and an error/status message is reported.
- **Given** a client sends `ConnectToPeer` with a valid `remote_peer_id` and matching `remote_code`,
  **When** the host receives `SignalingMessage::Offer`,
  **Then** the host transitions `SessionController` via `begin_handshake()` and opens the real consent modal (`show_consent_modal = true`).
- **Given** the host accepts or rejects the consent modal,
  **When** `ConsentAction::Accepted` or `ConsentAction::Rejected` is handled,
  **Then** the host sends `SignalingMessage::Answer` accordingly; on rejection, `SessionController::reset()` returns the host to `Idle`.

### 3. ICE / Relay Transport & E2EE Handshake
- **Given** an `Offer` is accepted,
  **When** both peers exchange `IceCandidate`s and run `punch_hole` (falling back to `RelayTokenRequest`/`RelayClient` on timeout),
  **Then** `NetworkTransport` is created on a dedicated OS thread and both peers complete `EphemeralHandshake::finish` to derive `SessionCipher`.
- **Given** both ICE/Relay transport and `EphemeralHandshake` fail or time out,
  **When** the error is caught by the worker,
  **Then** the worker emits `NetEvent::Error`, cleans up the session, and `SessionController::reset()` returns the app to `Idle`.
