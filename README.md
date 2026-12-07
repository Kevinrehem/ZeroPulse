# ZeroPulse

Ultra-low-latency, E2EE, portable remote desktop and support tool written in Rust for Windows 10/11.

## Workspace Crates

- `crates/zeropulse-core` — Binary framing protocol, Ed25519/X25519/ChaCha20-Poly1305 E2EE, DPAPI storage, `path_guard`, and `SessionPermissions`.
- `crates/zeropulse-net` — WebSocket signaling client, STUN-lite/UDP hole punching, relay fallback, and prioritized channel mux.
- `crates/zeropulse-server` — Self-hostable signaling & opaque UDP relay server.
- `crates/zeropulse-capture` — DXGI Desktop Duplication screen & cursor capture.
- `crates/zeropulse-codec` — Hardware MFT (NVENC/AMF/QSV) + OpenH264 video and Opus audio codecs.
- `crates/zeropulse-audio` — WASAPI global and per-process audio loopback capture.
- `crates/zeropulse-app` — Single-binary portable desktop application (`zeropulse.exe`) built with `egui` (`eframe`) and `wgpu`.

## Building the Portable Executable

```powershell
cargo build --release -p zeropulse-app
```

The standalone portable binary is produced at:

```text
target/release/zeropulse.exe
```

## Windows Service & Unattended Access

`zeropulse.exe` supports running as a Windows Service (`LocalSystem`) for lock/logon screen access and `Ctrl+Alt+Del` (`SendSAS`) injection:

```powershell
# Install and start the Windows Service (requires Administrator / UAC)
zeropulse.exe --install-service

# Uninstall the Windows Service
zeropulse.exe --uninstall-service
```

You can also install/uninstall the service and configure DPAPI-protected Argon2id unattended access directly from the GUI.

## Verification

```powershell
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
```

## Linux Client (Ubuntu Latest — X11 / Wayland)

ZeroPulse can be compiled natively on Linux (Ubuntu latest) to run as a **Client** controlling remote Windows hosts (`wgpu` viewport, Set-1 scan code input mapping, `Ctrl+Alt+Del` SAS trigger, `arboard` clipboard, `path_guard` file transfer, and `0600` `ChaCha20-Poly1305` local secret storage).

### System Dependencies (Ubuntu / Debian)

```bash
sudo apt-get update
sudo apt-get install -y \
  build-essential pkg-config cmake \
  libwayland-dev libx11-dev libxkbcommon-dev libxrandr-dev libxinerama-dev libxcursor-dev libxi-dev \
  libopus-dev libasound2-dev libgl1-mesa-dev
```

### Build & Check on Linux

```bash
cargo build --release -p zeropulse-app
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
```
