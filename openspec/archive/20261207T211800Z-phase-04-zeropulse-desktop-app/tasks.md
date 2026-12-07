# Tasks: ZeroPulse Desktop App

> **Change ID:** `phase-04-zeropulse-desktop-app`
> **Linked Proposal:** [proposal.md](./proposal.md)
> **Status:** in-progress
>
> All tasks must be `[x]` before this change can be archived via `sdd-spec-archive`.

---

## Implementation Tasks

- [x] Atualizar `Cargo.toml` para incluir `crates/zeropulse-app`
- [x] Implementar UI principal portátil (`egui`/`eframe` + `wgpu`), tela de conexão e modal de aceite com permissões granulares
- [x] Implementar viewport de vídeo GPU (`wgpu`) a 60+ FPS com troca de monitores e tela cheia
- [x] Implementar seletor granular de áudio por aplicativo conectado ao `zeropulse-audio`
- [x] Implementar captura/injeção de mouse e teclado (incluindo atalhos globais em foco)
- [x] Implementar sincronização de clipboard (texto/imagens) e transferência de arquivos (drag & drop com `path_guard`)

## Security & Test Tasks

- [x] Validar enforcement de `SessionPermissions` em todos os handlers (input, clipboard, file transfer)
- [x] Escrever testes TP-01..TP-05 e TE-01..TE-03 (input mapping, file transfer seguro, seleção de áudio por app, troca de monitor, limites de clipboard, revogação de permissão)
- [x] Rodar `cargo test --workspace` e `cargo clippy --workspace --all-targets -- -D warnings`

## Documentation Tasks

- [x] Atualizar `specs/zeropulse-desktop-app.md` e documentar build do executável portátil no `README.md`

## Review Gate

- [x] All implementation tasks complete
- [x] All security validation tasks complete
- [x] All tests passing (`cargo test --workspace`)
- [x] Clippy sem warnings (`cargo clippy --workspace --all-targets -- -D warnings`)
- [x] Proposal acceptance criteria verified (`sdd-spec-validate`)
- [x] Ready for `sdd-spec-archive`
