---
id: "zeropulse-protocol"
title: "ZeroPulse Core Protocol & E2EE Security"
version: "0.1.0"
status: "active"
owners:
  - "@user"
scope:
  paths:
    - "crates/zeropulse-core/**"
resources: []
---

# ZeroPulse Core Protocol & E2EE Security — Living Specification

> This is the authoritative source of truth for this module's current functional state.
> Update this file only after merging a completed change from `openspec/changes/`.

---

## Context & Objectives

Especifica o núcleo de protocolo, criptografia ponta-a-ponta (E2EE), controle de permissões e proteção de dados locais do ZeroPulse (`zeropulse-core`), servindo de base comum para rede, mídia, aplicativo desktop e servidor.

## Functional Requirements

- **[RF-01]** Identidade persistente por dispositivo via `Ed25519` (ID derivado do hash da chave pública).
- **[RF-02]** Handshake `X25519` autenticado por `Ed25519` derivando chaves AEAD efêmeras com proteção anti-replay.
- **[RF-03]** Bitmask `SessionPermissions` (`VIEW_SCREEN`, `CONTROL_INPUT`, `CLIPBOARD`, `FILE_TRANSFER`, `AUDIO`) validado no Host.
- **[RF-04]** Armazenamento seguro local no Windows (DPAPI) e autenticação não-assistida com `Argon2id` + rate-limiting.
- **[RF-05]** Sanitização de caminhos de arquivo contra Path Traversal e streams NTFS alternativos.

## Non-Functional Requirements

- **[RNF-01]** Zero limite artificial de tempo de sessão na máquina de estados.
- **[RNF-02]** Validação estrita de framing (`MAX_FRAME_SIZE`, magic bytes, versão) antes de alocação de memória.

## Out of Scope

- Transporte UDP/ICE/Relay, captura DXGI, codecs e UI (cobertos nas changes subsequentes).

## Wire & Module Contracts

- **Framing (`protocol.rs`):**
  - `MAGIC_BYTES = *b"ZPLS"` (4 bytes)
  - `PROTOCOL_VERSION = 1` (1 byte)
  - `MessageType` discriminant (1 byte): `HandshakeInit (0x01)`, `HandshakeResponse (0x02)`, `Control (0x10)`, `Input (0x11)`, `Clipboard (0x12)`, `FileTransfer (0x13)`, `MediaVideo (0x20)`, `MediaAudio (0x21)`, `KeepAlive (0x30)`
  - `payload_len` (4 bytes big-endian `u32`), `HEADER_SIZE = 10`, `MAX_FRAME_SIZE = 16 * 1024 * 1024` (16 MiB).
- **Criptografia (`crypto.rs`):**
  - `DeviceIdentity` (`Ed25519`), `DeviceId = SHA-256(verifying_key)`.
  - `EphemeralHandshake` (`X25519` + assinatura `Ed25519` sobre `zeropulse-handshake-v1 || eph_pk || nonce`) + `HKDF-SHA256` derivando chaves direcionais (`zeropulse-e2ee-v1-init-to-resp` / `zeropulse-e2ee-v1-resp-to-init`).
  - `SessionCipher` (`ChaCha20-Poly1305`) com prefixo de nonce monotônico `u64` (8 bytes) e rejeição de replay (`nonce <= highest_recv_nonce`).
- **Permissões & Sessão (`permissions.rs`):**
  - `SessionPermissions` (`ViewScreen`, `ControlInput`, `Clipboard`, `FileTransfer`, `Audio`).
  - `SessionStateMachine` (`SessionMode::AdHoc` / `SessionMode::Unattended`) com estados `Idle -> PendingConsent | Authenticating -> Active -> Closed`, sem timer de expiração.
- **Segurança Local & Sanitização (`storage.rs`, `path_guard.rs`):**
  - Windows DPAPI (`dpapi_protect` / `dpapi_unprotect`), `Argon2id` (`hash_password` / `verify_password`) e `AuthRateLimiter`.
  - `sanitize_relative_path` bloqueando `..`, prefixos de drive, UNC, NTFS ADS (`:`) e nomes reservados do Windows.
- **Traits de Plataforma (`traits.rs`):**
  - `ScreenCapture`, `VideoEncoder`, `AudioCapture`, `Transport`.

## Revision History

| Version | Date | Author | Summary |
|---------|------|--------|---------|
| 0.1.0 | 2026-12-07 | @user | Initial canonical spec consolidated from `phase-01-zeropulse-workspace-core` |
