---
id: "zeropulse-network"
title: "ZeroPulse Signaling, ICE/STUN & Opaque Relay"
version: "0.1.0"
status: "draft"
owners:
  - "@user"
scope:
  paths:
    - "crates/zeropulse-net/**"
    - "crates/zeropulse-server/**"
resources: []
---

# ZeroPulse Signaling, ICE/STUN & Opaque Relay — Living Specification

> This is the authoritative source of truth for this module's current functional state.
> Update this file only after merging a completed change from `openspec/changes/`.

---

## Context & Objectives

Especifica a camada de descoberta de peers, travessia de NAT (`ICE/STUN` sobre UDP), servidor Relay opaco self-hosted e multiplexação de canais de baixa latência.

## Functional Requirements

- **[RF-01]** Sinalização efêmera via WebSocket/TLS para troca de candidatos de rede.
- **[RF-02]** Priorização de conexão P2P direta via UDP hole punching (`ICE/STUN`).
- **[RF-03]** Fallback automático para Relay UDP opaco no `zeropulse-server` quando o P2P falhar.
- **[RF-04]** Multiplexação de canais (controle prioritário, mídia tempo-real, transferência confiável).

## Non-Functional Requirements

- **[RNF-01]** Sem expiração por tempo de sessão ativa; limpeza apenas por desconexão/keepalive.
- **[RNF-02]** Rate-limiting e validação de alocação no servidor Relay contra amplificação/DoS.

## Out of Scope

- Captura de vídeo/áudio e renderização UI.

## Environment Variables (`ZEROPULSE_*`)

| Variable | Default | Required | Description |
|----------|---------|----------|-------------|
| `ZEROPULSE_SIGNALING_BIND` | `0.0.0.0:8080` | No | Endereço bind do servidor WebSocket (`ws://` dev / `wss://` prod) |
| `ZEROPULSE_RELAY_BIND` | `0.0.0.0:3478` | No | Endereço bind do socket UDP STUN/Relay |
| `ZEROPULSE_RELAY_PORT` | `3478` | No | Porta UDP pública anunciada para Relay/STUN |
| `ZEROPULSE_RELAY_SECRET` | — | Yes (prod) | Segredo HMAC-SHA256 para assinar tokens de alocação Relay |
| `ZEROPULSE_TLS_CERT_PATH` | — | No | Caminho do certificado PEM para habilitar `wss://` via `rustls` |
| `ZEROPULSE_TLS_KEY_PATH` | — | No | Caminho da chave privada PEM para habilitar `wss://` via `rustls` |
| `ZEROPULSE_MAX_WS_MSG_BYTES` | `65536` | No | Tamanho máximo de mensagem WebSocket de sinalização |
| `ZEROPULSE_MAX_UDP_BYTES` | `1500` | No | Tamanho máximo de datagrama UDP aceito no STUN/Relay |
| `ZEROPULSE_RATE_LIMIT_PER_SEC` | `60` | No | Limite de requisições/pacotes por IP por segundo |

## Wire & Transport Contracts

- **Sinalização WebSocket:** Mensagens JSON (`Register`, `Registered`, `Offer`, `Answer`, `IceCandidate`, `RelayTokenRequest`, `RelayTokenResponse`, `Error`) limitadas a `ZEROPULSE_MAX_WS_MSG_BYTES`. Em desenvolvimento local sem `ZEROPULSE_TLS_*`, opera em `ws://localhost:8080`; com certificados configurados, opera exclusivamente em `wss://`.
- **STUN-lite UDP (`ZSTN`):** Header `[magic: b"ZSTN" (4B) | kind: u8 (1B) | tx_id: [u8; 16]]` + endereço reflexivo (`ip + port`) na resposta.
- **Relay UDP Opaco (`ZRLY`):** Header `[magic: b"ZRLY" (4B) | allocation_id: [u8; 16] | hmac_tag: [u8; 16] | opaque_aead_payload]`. O servidor valida o token HMAC e encaminha o payload AEAD sem descriptografar.
- **Multiplexação (`transport.rs`):** 3 filas com prioridade estrita: `Control` (input/controle) > `Reliable` (clipboard/file transfer) > `RealtimeMedia` (vídeo/áudio com descarte de frames antigos sob saturação + pacing).

## Revision History

| Version | Date | Author | Summary |
|---------|------|--------|---------|
| 0.1.0 | 2026-12-07 | @user | Initial draft for phase-02-zeropulse-signaling-relay |
