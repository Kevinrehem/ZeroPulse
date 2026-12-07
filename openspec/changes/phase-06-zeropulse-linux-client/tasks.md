# Tasks: ZeroPulse Linux Client

> **Change ID:** `phase-06-zeropulse-linux-client`
> **Linked Proposal:** [proposal.md](./proposal.md)
> **Status:** in-progress
>
> All tasks must be `[x]` before this change can be archived via `sdd-spec-archive`.

---

## Implementation Tasks

- [x] Isolar dependências e módulos exclusivos do Windows (`windows`, `windows-service`, `DXGI`, `WASAPI`, `SendInput`, Named Pipe) sob `#[cfg(windows)]` nos crates afetados
- [x] Implementar backend de proteção de identidade/configuração local para Linux (`ChaCha20-Poly1305` + permissões `0600`)
- [x] Implementar mapeamento de `egui::Key` / modificadores para scan codes Set-1 do Windows e botão remoto `Ctrl+Alt+Del` (`SendSAS`) no viewport
- [x] Garantir funcionamento do viewport `wgpu`, clipboard (`arboard`) e file transfer (`path_guard`) no Linux

## Test Tasks

- [x] Escrever testes TP-01..TP-03 e TE-01..TE-03 (scan codes Set-1, storage Linux, `UnsupportedPlatform`, gating de permissões)
- [x] Rodar `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings` e validar build/check no target Linux

## Documentation Tasks

- [x] Atualizar `specs/zeropulse-desktop-app-delta.md` e documentar build/dependências Linux no `README.md`

## Review Gate

- [ ] All implementation tasks complete
- [ ] All tests passing
- [ ] Proposal acceptance criteria verified (`sdd-spec-validate`)
- [ ] Ready for `sdd-spec-archive`
