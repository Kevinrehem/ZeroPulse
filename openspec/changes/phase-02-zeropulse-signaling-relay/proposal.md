# Proposal: ZeroPulse Signaling, ICE/STUN & Relay

> **Change ID:** `phase-02-zeropulse-signaling-relay`
> **Status:** draft
> **Author:** @user
> **Created:** 2026-12-07
> **Last Updated:** 2026-12-07

---

## Summary

Implementar a camada de rede P2P e o servidor self-hosted do **ZeroPulse**: `zeropulse-server` (servidor unificado em Rust para sinalização WebSocket/TLS, STUN e Relay UDP opaco em Docker Compose) e `zeropulse-net` (cliente de sinalização, ICE/STUN UDP hole punching, fallback transparente para Relay e congestion pacing de baixa latência).

## Motivation

Para conectar dois PCs atrás de roteadores domésticos, CGNAT ou firewalls corporativos sem limite de tempo de sessão e com latência mínima, o ZeroPulse precisa priorizar conexão direta UDP P2P e cair automaticamente para um servidor Relay próprio e opaco (E2EE) apenas quando o NAT traversal direto não for possível.

## Scope

### In Scope
- `crates/zeropulse-server/`:
  - Servidor WebSocket (`ws://` em dev local; `wss://` via `rustls` quando `ZEROPULSE_TLS_CERT_PATH` e `ZEROPULSE_TLS_KEY_PATH` estiverem definidos) para registro efêmero de IDs e troca de ofertas/candidatos ICE/SDP-like.
  - Servidor STUN embutido (UDP) para descoberta de endereço público e porta mapeada.
  - Servidor Relay UDP opaco que encaminha datagramas cifrados E2EE sem inspecionar ou armazenar payload.
  - Rate limiting por IP, validação de tamanho de mensagens e configuração exclusiva via variáveis de ambiente (`ZEROPULSE_*`).
  - `Dockerfile` multi-stage e `docker-compose.yml` para deploy self-hosted.
- `crates/zeropulse-net/`:
  - Cliente de sinalização WebSocket/TLS.
  - Descoberta de candidatos locais/reflexivos (STUN) e UDP hole punching (ICE-lite).
  - Fallback automático para Relay após timeout configurável de P2P direto.
  - Multiplexação/priorização de canais sobre o túnel E2EE (`zeropulse-core`): canal prioritário para input/controle, canal em tempo real para vídeo/áudio (com descarte de frames antigos sob perda), e canal confiável/ordenado para clipboard e file transfer.

### Out of Scope
- Captura de tela DXGI, codecs H.264/Opus e áudio WASAPI (Fase 3: `phase-03-zeropulse-media-audio`).
- Interface gráfica e injeção de input no Windows (Fase 4: `phase-04-zeropulse-desktop-app`).
- Serviço do Windows (Fase 5: `phase-05-zeropulse-windows-service`).

## Proposed Solution

### Approach
O `zeropulse-server` roda sobre `tokio` combinando um endpoint WebSocket/TLS (`axum`/`tokio-tungstenite`) para sinalização e um socket UDP assíncrono para STUN + Relay. Nenhuma sessão possui temporizador de expiração por duração; conexões ociosas são limpas apenas por heartbeat/keepalive.

No `zeropulse-net`, ao iniciar uma sessão, os peers trocam seus candidatos de rede via sinalização e disparam probes STUN/UDP simultâneos. Se um caminho direto responder e completar o handshake E2EE (`zeropulse-core`), o tráfego flui P2P sem passar pelo servidor. Caso contrário, ambos os peers registram um token de alocação no Relay do `zeropulse-server` e mantêm o mesmo túnel E2EE.

### Impacted Files
| File | Change Type | Notes |
|------|-------------|-------|
| `Cargo.toml` | Modify | Adicionar `crates/zeropulse-net` e `crates/zeropulse-server` ao workspace |
| `crates/zeropulse-net/Cargo.toml` | Create | Dependências de rede assíncrona (`tokio`, `tokio-tungstenite`, `rustls`) |
| `crates/zeropulse-net/src/lib.rs` | Create | API pública de transporte P2P/Relay |
| `crates/zeropulse-net/src/signaling.rs` | Create | Cliente WebSocket/TLS de sinalização |
| `crates/zeropulse-net/src/ice.rs` | Create | Descoberta STUN e UDP hole punching |
| `crates/zeropulse-net/src/relay_client.rs` | Create | Fallback transparente para Relay |
| `crates/zeropulse-net/src/transport.rs` | Create | Implementação do trait `Transport` com canais priorizados |
| `crates/zeropulse-server/Cargo.toml` | Create | Dependências do servidor unificado |
| `crates/zeropulse-server/src/main.rs` | Create | Entrypoint e leitura de `ZEROPULSE_*` env vars |
| `crates/zeropulse-server/src/signaling.rs` | Create | Registro de peers e roteamento de sinalização |
| `crates/zeropulse-server/src/stun_relay.rs` | Create | Servidor UDP STUN + Relay opaco |
| `Dockerfile` | Create | Build multi-stage do `zeropulse-server` |
| `docker-compose.yml` | Create | Orquestração self-hosted |

## Acceptance Criteria

- [ ] **Given** dois peers conectados ao `zeropulse-server` local em rede permitindo UDP **When** iniciam negociação ICE/STUN **Then** estabelecem conexão P2P direta sem rotear mídia pelo Relay.
- [ ] **Given** um cenário simulado onde o tráfego UDP direto entre peers é bloqueado **When** o timeout de hole punching expira **Then** o `zeropulse-net` chaveia automaticamente para o Relay do `zeropulse-server` mantendo E2EE.
- [ ] **Given** uma sessão ativa via Relay **When** o servidor inspeciona os pacotes recebidos **Then** enxerga apenas cabeçalhos de roteamento e payload AEAD opaco (zero acesso a dados de sessão).
- [ ] **Given** uma sessão ativa por tempo prolongado **When** os keepalives são trocados **Then** a sessão permanece ativa indefinidamente sem limite de tempo.

## Defensive Security & Validation Considerations

### Input Validation
- `zeropulse-server` valida tamanho máximo de mensagens WebSocket, formato de ID de dispositivo e tamanho máximo de datagramas UDP Relay.
- Probes STUN/Relay validam magic/header antes de processar alocação.

### Secret Isolation
- Certificados TLS, segredo de alocação Relay (`ZEROPULSE_RELAY_SECRET`) e portas configuráveis exclusivamente via variáveis de ambiente (`ZEROPULSE_*`).

### Authorization & Authentication Impact
- Tokens de alocação no Relay são vinculados à sessão e assinados com HMAC temporário apenas para autorizar uso do Relay (não dão acesso ao conteúdo E2EE).

### Other Security Risks
- **Amplificação / Flood UDP:** Rate-limiting por IP no STUN/Relay e validação de alocação ativa antes de encaminhar pacotes.

## Testing Strategy & Shift-Left Plan

### Happy Path Tests
| Test ID | Scenario | Test Type | Expected Result |
|---------|----------|-----------|-----------------|
| TP-01 | Sinalização + descoberta STUN local | Integration | Candidatos trocados e endereço reflexivo obtido |
| TP-02 | Conexão P2P direta loopback + troca de mensagens E2EE | Integration | Mensagens entregues sem passar pelo Relay |
| TP-03 | Fallback automático para Relay quando P2P bloqueado | Integration | Túnel E2EE estabelecido via Relay |
| TP-04 | Priorização de canais, descarte de frames de vídeo antigos e pacing em `transport.rs` | Unit | Controle/input priorizados; frames antigos descartados sob saturação; canal confiável preservado |

### Edge Case & Failure Mode Tests
| Test ID | Scenario | Test Type | Expected Result |
|---------|----------|-----------|-----------------|
| TE-01 | Flood de mensagens de sinalização / datagramas inválidos | Integration | Rate-limit rejeita excesso sem crash |
| TE-02 | Peer desconecta abruptamente durante negociação | Integration | Estado limpo no servidor sem memory leak |
| TE-03 | Pacote Relay sem token de alocação válido | Unit / Integration | Descartado imediatamente |

### Test Commands
- **Run tests:** `cargo test --workspace`
- **Lint check:** `cargo clippy --workspace --all-targets -- -D warnings`

## Risks and Mitigations

| Risk | Likelihood | Impact | Mitigation |
|------|-----------|--------|------------|
| Perda de pacotes em UDP sob Wi-Fi instável | Med | Med | Pacing de envio + retransmissão seletiva apenas no canal confiável (input/arquivos), nunca em frames de vídeo antigos |
| Firewall bloqueando UDP 3478 | Low | Med | Permitir configurar porta do Relay via `ZEROPULSE_RELAY_PORT` |

## Specification Changes & Delta Stubs

### `specs/zeropulse-network.md`
- **Target Canonical Spec:** `New Specification`
- **Summary of Updates:** Especificação de sinalização WebSocket/TLS, STUN, ICE-lite e protocolo opaco de Relay UDP.

## References

- [phase-01-zeropulse-workspace-core/proposal.md](file:///D:/Projects/AnimeDesk/openspec/archive/20261207T201348Z-phase-01-zeropulse-workspace-core/proposal.md)
- [sdd-stack-contract.md](file:///D:/Projects/AnimeDesk/openspec/specs/sdd-stack-contract.md)
