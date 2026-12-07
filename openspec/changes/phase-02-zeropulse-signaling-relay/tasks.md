# Tasks: ZeroPulse Signaling, ICE/STUN & Relay

> **Change ID:** `phase-02-zeropulse-signaling-relay`
> **Linked Proposal:** [proposal.md](./proposal.md)
> **Status:** in-progress
>
> All tasks must be `[x]` before this change can be archived via `sdd-spec-archive`.

---

## Implementation Tasks

- [x] Atualizar `Cargo.toml` para incluir `zeropulse-net` e `zeropulse-server`
- [x] Implementar `zeropulse-server`: sinalização WebSocket/TLS, STUN UDP, Relay UDP opaco e configuração via `ZEROPULSE_*`
- [x] Criar `Dockerfile` e `docker-compose.yml` para deploy self-hosted do `zeropulse-server`
- [x] Implementar `zeropulse-net`: cliente de sinalização, ICE/STUN hole punching, fallback automático para Relay e canais priorizados (`Transport`)

## Security & Test Tasks

- [x] Validar rate-limiting por IP, tamanho máximo de payloads e tokens de alocação Relay
- [x] Escrever testes unitários e de integração TP-01..TP-04 e TE-01..TE-03 (P2P direto, fallback Relay, priorização/descarte em `transport.rs`, flood/pacotes inválidos)
- [x] Rodar `cargo test --workspace` e `cargo clippy --workspace --all-targets -- -D warnings`

## Documentation Tasks

- [x] Preencher `specs/zeropulse-network.md` e documentar variáveis `ZEROPULSE_*`

## Review Gate

- [x] All implementation tasks complete
- [x] All security validation tasks complete
- [x] All tests passing (`cargo test --workspace`)
- [x] Clippy sem warnings (`cargo clippy --workspace --all-targets -- -D warnings`)
- [x] Proposal acceptance criteria verified (`sdd-spec-validate`)
- [x] Ready for `sdd-spec-archive`
