# Tasks: ZeroPulse Windows Service, Unattended Access & SAS

> **Change ID:** `phase-05-zeropulse-windows-service`
> **Linked Proposal:** [proposal.md](./proposal.md)
> **Status:** in-progress
>
> All tasks must be `[x]` before this change can be archived via `sdd-spec-archive`.

---

## Implementation Tasks

- [ ] Adicionar `windows-service` ao `crates/zeropulse-app/Cargo.toml` e implementar dispatch `--service` / `--install-service` / `--uninstall-service`
- [ ] Implementar `service.rs`: ciclo de vida SCM, captura/execução na sessão ativa (`Winlogon` / `Default`) e `SendSAS` (`Ctrl+Alt+Del`)
- [ ] Implementar `ipc.rs`: Named Pipe `\\.\pipe\ZeroPulseService` com DACL/SDDL restrita e validação de mensagens
- [ ] Implementar `unattended.rs`: autenticação via senha Argon2id + lista de chaves `Ed25519` confiáveis
- [ ] Integrar controles de instalação do serviço e configuração de acesso não-assistido na UI do `zeropulse-app`

## Security & Test Tasks

- [ ] Auditar DACL/SDDL do Named Pipe contra escalação de privilégios
- [ ] Escrever testes TP-01..TP-03 e TE-01..TE-03 (acesso não-assistido, rate-limiting, IPC malformado)
- [ ] Rodar `cargo test --workspace` e `cargo clippy --workspace --all-targets -- -D warnings`

## Documentation Tasks

- [ ] Atualizar `specs/zeropulse-windows-service.md` e documentar instalação/remoção do serviço no `README.md`

## Review Gate

- [ ] All implementation tasks complete
- [ ] All security validation tasks complete
- [ ] All tests passing (`cargo test --workspace`)
- [ ] Clippy sem warnings (`cargo clippy --workspace --all-targets -- -D warnings`)
- [ ] Proposal acceptance criteria verified (`sdd-spec-validate`)
- [ ] Ready for `sdd-spec-archive`
