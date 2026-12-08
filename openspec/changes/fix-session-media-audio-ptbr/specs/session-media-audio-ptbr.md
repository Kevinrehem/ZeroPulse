# Spec: Active Session Media, Audio Safety & PT-BR UI

## Requirements

### 1. WASAPI Process Loopback Safety
- **Given** a Windows host with audio sessions,
  **When** the user toggles an application audio checkbox,
  **Then** `activate_process_loopback` allocates `AUDIOCLIENT_ACTIVATION_PARAMS` on the COM heap (`CoTaskMemAlloc`) and executes on an MTA thread without heap corruption.

### 2. Host vs Client Active Session & Media Pipeline
- **Given** an established E2EE session,
  **When** `NetEvent::SessionEstablished` is emitted,
  **Then** the Host (`Responder`) renders a Host active-session panel and streams encoded video frames, while the Client (`Initiator`) renders `GpuVideoViewport` and uploads decoded `CapturedFrame`s.
- **Given** the Host has `N` monitors,
  **When** the session starts,
  **Then** the Host sends `ControlMessage::MonitorCount { count: N }` and the Client displays `N` monitor options.
- **Given** either peer clicks "Desconectar",
  **When** `NetCommand::Disconnect` is processed,
  **Then** `ControlMessage::Disconnect` is sent encrypted to the remote peer and both peers return to the home screen.

### 3. PT-BR Localization
- **Given** any UI view or status message in `zeropulse-app`,
  **When** rendered,
  **Then** all user-facing strings are in PT-BR.
