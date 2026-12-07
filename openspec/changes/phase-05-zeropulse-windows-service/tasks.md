# Tasks: ZeroPulse Windows Service, Unattended Access & SAS

> **Change ID:** `phase-05-zeropulse-windows-service`
> **Linked Proposal:** [proposal.md](./proposal.md)
> **Status:** in-progress
>
> All tasks must be `[x]` before this change can be archived via `sdd-spec-archive`.

---

## Implementation Tasks

- [x] Adicionar `windows-service` ao `crates/zeropulse-app/Cargo.toml` e implementar dispatch `--service` / `--install-service` / `--uninstall-service`
- [x] Implementar `service.rs`: ciclo de vida SCM, captura/execução na sessão ativa (`Winlogon` / `Default`) e `SendSAS` (`Ctrl+Alt+Del`)
- [x] Implementar `ipc.rs`: Named Pipe `\\.\pipe\ZeroPulseService` com DACL/SDDL restrita e validação de mensagens
- [x] Implementar `unattended.rs`: autenticação via senha Argon2id + lista de chaves `Ed25519` confiáveis
- [x] Integrar controles de instalação do serviço e configuração de acesso não-assistido na UI do `zeropulse-app`

## Security & Test Tasks

- [x] Auditar DACL/SDDL do Named Pipe contra escalação de privilégios
- [x] Escrever testes TP-01..TP-03 e TE-01..TE-04 (acesso não-assistido, rate-limiting, IPC malformado, DACL/SDDL de Named Pipe)
- [x] Rodar `cargo test --workspace` e `cargo clippy --workspace --all-targets -- -D warnings`

## Documentation Tasks

- [x] Atualizar `specs/zeropulse-windows-service.md` e documentar instalação/remoção do serviço no `README.md`

## Review Gate

- [x] All implementation tasks complete
- [x] All security validation tasks complete
- [x] All tests passing (`cargo test --workspace`)
- [x] Clippy sem warnings (`cargo clippy --workspace --all-targets -- -D warnings`)
- [x] Proposal acceptance criteria verified (`sdd-spec-validate`)
- [x] Ready for `sdd-spec-archive`
