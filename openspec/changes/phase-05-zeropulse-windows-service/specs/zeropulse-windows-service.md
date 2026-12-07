---
id: "zeropulse-windows-service"
title: "ZeroPulse Windows Service & Unattended Access"
version: "0.1.0"
status: "draft"
owners:
  - "@user"
scope:
  paths:
    - "crates/zeropulse-app/src/service.rs"
    - "crates/zeropulse-app/src/ipc.rs"
    - "crates/zeropulse-app/src/unattended.rs"
resources: []
---

# ZeroPulse Windows Service & Unattended Access — Living Specification

> This is the authoritative source of truth for this module's current functional state.
> Update this file only after merging a completed change from `openspec/changes/`.

---

## Context & Objectives

Especifica a execução do `zeropulse.exe` como Serviço do Windows (`LocalSystem`), permitindo acesso não-assistido, captura da tela de logon/UAC e injeção de `Ctrl+Alt+Del` (`SendSAS`) com isolamento seguro de IPC.

## Functional Requirements

- **[RF-01]** Instalação/remoção do serviço integrada no próprio `zeropulse.exe` via UI (com elevação UAC).
- **[RF-02]** Autenticação não-assistida por senha (Argon2id + rate-limiter) ou chave pública `Ed25519` confiável.
- **[RF-03]** Suporte a captura e controle na tela de bloqueio/logon (`Winlogon`) e prompts UAC.
- **[RF-04]** Injeção de `Ctrl+Alt+Del` via `SendSAS`.

## Non-Functional Requirements

- **[RNF-01]** IPC via Named Pipe protegido por DACL/SDDL restrita (sem escalação de privilégios).

## Out of Scope

- Daemons Linux (`systemd`) e macOS (`launchd`).

## Revision History

| Version | Date | Author | Summary |
|---------|------|--------|---------|
| 0.1.0 | 2026-12-07 | @user | Initial draft for phase-05-zeropulse-windows-service |
