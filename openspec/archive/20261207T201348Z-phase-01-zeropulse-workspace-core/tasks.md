# Tasks: ZeroPulse Workspace & Core

> **Change ID:** `phase-01-zeropulse-workspace-core`
> **Linked Proposal:** [proposal.md](./proposal.md)
> **Status:** in-progress
>
> All tasks must be `[x]` before this change can be archived via `sdd-spec-archive`.

---

## Implementation Tasks

- [x] Criar `Cargo.toml` (workspace root), `.gitignore` e `crates/zeropulse-core/Cargo.toml`
- [x] Implementar `protocol.rs`: framing binário, magic bytes, limites de tamanho e mensagens tipadas
- [x] Implementar `crypto.rs`: identidade `Ed25519`, handshake `X25519` + HKDF, AEAD (`ChaCha20Poly1305`) com proteção anti-replay (nonce monotônico) e `Zeroize`
- [x] Implementar `permissions.rs`: `SessionPermissions` bitmask e máquina de estados da sessão (ad-hoc / não-assistido, sem limite de tempo)
- [x] Implementar `storage.rs`: wrapper DPAPI (Windows), hash/verificação Argon2id e `AuthRateLimiter`
- [x] Implementar `path_guard.rs`: sanitização estrita de caminhos para transferência de arquivos
- [x] Implementar `traits.rs`: traits de abstração para captura, codec, áudio e transporte

## Security & Test Tasks

- [x] Escrever testes unitários TP-02, TP-03, TP-04 e TE-01..TE-05 em `zeropulse-core`
- [x] Escrever teste de integração TP-01 (handshake E2EE completo + cifra/decifra + anti-replay)
- [x] Rodar `cargo test --workspace` e `cargo clippy --workspace --all-targets -- -D warnings`

## Documentation Tasks

- [x] Revisar `specs/zeropulse-protocol.md` garantindo alinhamento com os tipos implementados

## Review Gate

- [x] All implementation tasks complete
- [x] All security validation tasks complete
- [x] All tests passing (`cargo test --workspace`)
- [x] Clippy sem warnings (`cargo clippy --workspace --all-targets -- -D warnings`)
- [x] Proposal acceptance criteria verified (`sdd-spec-validate`)
- [x] Ready for `sdd-spec-archive`
