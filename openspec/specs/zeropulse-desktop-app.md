---
id: "zeropulse-desktop-app"
title: "ZeroPulse Portable Desktop Application"
version: "0.1.0"
status: "active"
owners:
  - "@user"
scope:
  paths:
    - "crates/zeropulse-app/**"
resources: []
---

# ZeroPulse Portable Desktop Application — Living Specification

> This is the authoritative source of truth for this module's current functional state.
> Update this file only after merging a completed change from `openspec/changes/`.

---

## Context & Objectives

Especifica o aplicativo desktop portátil (`zeropulse.exe`) responsável pela interface gráfica, consentimento granular, renderização GPU de vídeo, injeção de input, clipboard e transferência de arquivos.

## Functional Requirements

- **[RF-01]** Executável portátil único sem necessidade de instalação prévia para suporte ad-hoc.
- **[RF-02]** Tela de aceite no Host com permissões granulares (`VIEW_SCREEN`, `CONTROL_INPUT`, `CLIPBOARD`, `FILE_TRANSFER`, `AUDIO`).
- **[RF-03]** Renderização de vídeo a 60+ FPS via `wgpu` com suporte a troca de monitores.
- **[RF-04]** Controle granular de áudio por aplicativo integrado à UI do Host.
- **[RF-05]** Injeção de mouse/teclado, clipboard e transferência de arquivos com `path_guard`.

## Non-Functional Requirements

- **[RNF-01]** Sem limite de tempo de sessão.
- **[RNF-02]** Limite de tamanho em payloads de clipboard (`MAX_CLIPBOARD_BYTES` = 4 MiB) e sanitização obrigatória em file transfer (`path_guard`).

## Out of Scope

- Execução como Serviço do Windows e injeção de `Ctrl+Alt+Del` (cobertos em `phase-05-zeropulse-windows-service`).

## Revision History

| Version | Date | Author | Summary |
|---------|------|--------|---------|
| 0.1.0 | 2026-12-07 | @user | Consolidated from `phase-04-zeropulse-desktop-app` |
