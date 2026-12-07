# Tasks: ZeroPulse Desktop App

> **Change ID:** `phase-04-zeropulse-desktop-app`
> **Linked Proposal:** [proposal.md](./proposal.md)
> **Status:** in-progress
>
> All tasks must be `[x]` before this change can be archived via `sdd-spec-archive`.

---

## Implementation Tasks

- [ ] Atualizar `Cargo.toml` para incluir `crates/zeropulse-app`
- [ ] Implementar UI principal portátil (`egui`/`eframe` + `wgpu` ou `Slint`), tela de conexão e modal de aceite com permissões granulares
- [ ] Implementar viewport de vídeo GPU (`wgpu`) a 60+ FPS com troca de monitores e tela cheia
- [ ] Implementar seletor granular de áudio por aplicativo conectado ao `zeropulse-audio`
- [ ] Implementar captura/injeção de mouse e teclado (incluindo atalhos globais em foco)
- [ ] Implementar sincronização de clipboard (texto/imagens) e transferência de arquivos (drag & drop com `path_guard`)

## Security & Test Tasks

- [ ] Validar enforcement de `SessionPermissions` em todos os handlers (input, clipboard, file transfer)
- [ ] Escrever testes TP-01..TP-03 e TE-01..TE-03 (input mapping, file transfer seguro, limites de clipboard, revogação de permissão)
- [ ] Rodar `cargo test --workspace` e `cargo clippy --workspace --all-targets -- -D warnings`

## Documentation Tasks

- [ ] Atualizar `specs/zeropulse-desktop-app.md` e documentar build do executável portátil no `README.md`

## Review Gate

- [ ] All implementation tasks complete
- [ ] All security validation tasks complete
- [ ] All tests passing (`cargo test --workspace`)
- [ ] Clippy sem warnings (`cargo clippy --workspace --all-targets -- -D warnings`)
- [ ] Proposal acceptance criteria verified (`sdd-spec-validate`)
- [ ] Ready for `sdd-spec-archive`
