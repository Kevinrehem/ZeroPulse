# Proposal: ZeroPulse Desktop App (Portable UI, Input, Clipboard & File Transfer)

> **Change ID:** `phase-04-zeropulse-desktop-app`
> **Status:** draft
> **Author:** @user
> **Created:** 2026-12-07
> **Last Updated:** 2026-12-07

---

## Summary

Implementar o aplicativo desktop portátil único (`zeropulse.exe`) em `crates/zeropulse-app/` utilizando **egui (`eframe` + `wgpu`)** para a interface gráfica e renderização GPU direta de vídeo a 60+ FPS. Inclui o fluxo completo de suporte ad-hoc (exibição de ID/código temporário, tela de aceite com permissões granulares), controle remoto de mouse/teclado (incluindo atalhos globais), sincronização de clipboard (texto/imagens via `arboard`), transferência de arquivos (drag & drop com `path_guard`) e seleção granular de áudio por aplicativo.

## Motivation

Esta fase integra todos os módulos anteriores (`core`, `net`, `capture`, `codec`, `audio`) em um executável portátil único que funciona imediatamente sem instalação — essencial para suporte técnico ad-hoc rápido e sessões de streaming em 60+ FPS.

## Scope

### In Scope
- `crates/zeropulse-app/`:
  - **UI Leve (`egui`/`eframe` + `wgpu`):** tela inicial com ID do dispositivo, código temporário ad-hoc, campo para conectar a um peer remoto, e seletor de servidor de sinalização/relay.
  - **Tela de Aceite Granular (Host):** modal de solicitação de conexão onde o Host aceita/recusa e marca/desmarca permissões individuais (`Ver Tela`, `Controlar Mouse/Teclado`, `Clipboard`, `Transferência de Arquivos`, `Áudio`).
  - **Controle Granular de Áudio (Host):** lista de aplicativos com áudio ativo para marcar quais têm o áudio transmitido em tempo real.
  - **Viewport de Vídeo GPU (Cliente):** renderização direta via `wgpu` a 60+ FPS, troca de monitor remoto, modo tela cheia e captura de atalhos globais (`Alt+Tab`, `Win`, etc.).
  - **Injeção de Input (Host):** mouse (absoluto/relativo, scroll, botões) e teclado (scancodes) via Win32 `SendInput`.
  - **Clipboard & Transferência de Arquivos:** sincronização bidirecional de texto/imagens (respeitando permissão `CLIPBOARD`) e envio/recebimento de arquivos via drag & drop validado pelo `path_guard` (respeitando `FILE_TRANSFER`).

### Out of Scope
- Instalação e execução como Serviço do Windows (`SYSTEM`), tela de logon e injeção de `Ctrl+Alt+Del` / acesso não-assistido em background (Fase 5: `phase-05-zeropulse-windows-service`).

## Proposed Solution

### Approach
O `zeropulse-app` atua tanto como **Host** quanto como **Cliente** no mesmo binário portátil (`zeropulse.exe`). Na inicialização, carrega ou gera a identidade `Ed25519` protegida por DPAPI (`zeropulse-core`) e conecta ao `zeropulse-server` configurado.

No modo Cliente em sessão ativa, os frames decodificados por `zeropulse-codec` são enviados diretamente para uma textura `wgpu` no loop de renderização do `egui`/`eframe` (ou viewport dedicado) para evitar cópias de CPU desnecessárias. Eventos de teclado e mouse capturados na janela são enviados pelo canal prioritário do `zeropulse-net`. No Host, cada evento passa pela checagem de `SessionPermissions` antes de acionar `SendInput`, clipboard ou escrita de arquivo.

### Impacted Files
| File | Change Type | Notes |
|------|-------------|-------|
| `Cargo.toml` | Modify | Adicionar `crates/zeropulse-app` ao workspace |
| `crates/zeropulse-app/Cargo.toml` | Create | Dependências (`eframe`, `wgpu`, `windows-rs`, `arboard`) |
| `crates/zeropulse-app/src/main.rs` | Create | Entrypoint do aplicativo portátil |
| `crates/zeropulse-app/src/ui/` | Create | Telas de conexão, aceite granular, controle de áudio e viewport GPU |
| `crates/zeropulse-app/src/input.rs` | Create | Captura e injeção de mouse/teclado Win32 (`SendInput`) |
| `crates/zeropulse-app/src/clipboard.rs` | Create | Sincronização de clipboard texto/imagem |
| `crates/zeropulse-app/src/file_transfer.rs` | Create | Transferência de arquivos com `path_guard` |
| `crates/zeropulse-app/tests/` | Create | Testes de integração de permissões, input e file transfer |

## Acceptance Criteria

- [ ] **Given** `zeropulse.exe` executado em duas máquinas Windows 10/11 sem instalação prévia **When** o Cliente solicita conexão com ID + código ad-hoc e o Host aceita **Then** a sessão inicia em 60+ FPS sem limite de tempo.
- [ ] **Given** a tela de aceite no Host com `FILE_TRANSFER` desmarcado **When** o Cliente tenta arrastar um arquivo para a janela **Then** a transferência é bloqueada no Cliente e rejeitada no Host.
- [ ] **Given** uma sessão com `CONTROL_INPUT` e `CLIPBOARD` habilitados **When** o Cliente move o mouse, pressiona atalhos (`Alt+Tab`, `Win`) e cola texto/imagem **Then** o Host executa os inputs e sincroniza o clipboard corretamente.
- [ ] **Given** múltiplos monitores no Host **When** o Cliente seleciona outro monitor na barra da sessão **Then** o stream alterna para o monitor escolhido sem encerrar a conexão.

## Defensive Security & Validation Considerations

### Input Validation
- Todos os arquivos recebidos passam obrigatoriamente por `zeropulse_core::path_guard::sanitize_relative_path` antes de abrir qualquer handle de escrita no disco.
- Tamanho máximo de payload de clipboard (texto/imagem) limitado para evitar exaustão de memória.

### Secret Isolation
- Identidade local e configurações protegidas via DPAPI; nenhum token ou segredo hardcoded.

### Authorization & Authentication Impact
- Consentimento explícito obrigatório no Host para sessões ad-hoc, com enforcement estrito do bitmask `SessionPermissions` em cada handler (input, clipboard, file transfer, áudio).

### Other Security Risks
- **Input Injection Abuse:** `SendInput` só é invocado quando há sessão E2EE autenticada e permissão `CONTROL_INPUT` ativa.

## Testing Strategy & Shift-Left Plan

### Happy Path Tests
| Test ID | Scenario | Test Type | Expected Result |
|---------|----------|-----------|-----------------|
| TP-01 | Mapeamento de coordenadas de mouse e scancodes de teclado | Unit | Coordenadas normalizadas e teclas traduzidas corretamente |
| TP-02 | Envio e recebimento de arquivo válido em diretório temporário | Integration | Arquivo gravado com hash idêntico |
| TP-03 | Aplicação do bitmask de permissões na UI/Controller do Host | Unit | Flags refletem exatamente a escolha do usuário |
| TP-04 | Seleção granular e mute de áudio por aplicativo (`zeropulse-audio`) | Unit / Integration | Apenas os aplicativos selecionados transmitem áudio na sessão |
| TP-05 | Comando de troca de monitor durante sessão ativa | Unit / Integration | Stream alterna para o índice de monitor solicitado sem encerrar a sessão |

### Edge Case & Failure Mode Tests
| Test ID | Scenario | Test Type | Expected Result |
|---------|----------|-----------|-----------------|
| TE-01 | Tentativa de escrita de arquivo fora do diretório de destino | Integration | Bloqueado por `path_guard` |
| TE-02 | Payload de clipboard acima do limite máximo | Unit | Descartado com log/erro sem OOM |
| TE-03 | Evento de input recebido após Host revogar permissão em runtime | Unit / Integration | Descartado imediatamente |

### Test Commands
- **Run tests:** `cargo test --workspace`
- **Lint check:** `cargo clippy --workspace --all-targets -- -D warnings`

## Risks and Mitigations

| Risk | Likelihood | Impact | Mitigation |
|------|-----------|--------|------------|
| Gargalo na renderização de frames 60+ FPS na UI | Med | High | Upload direto de textura no `wgpu` sem cópia extra em thread de UI |
| Captura de atalhos globais do Windows (`Win`, `Alt+Tab`) pelo SO local | Med | Med | Usar hook de teclado de baixo nível (`WH_KEYBOARD_LL`) apenas enquanto a janela remota estiver em foco |

## Specification Changes & Delta Stubs

### `specs/zeropulse-desktop-app.md`
- **Target Canonical Spec:** `New Specification`
- **Summary of Updates:** Especificação da UI portátil, consentimento granular, renderização `wgpu`, input, clipboard e transferência de arquivos.

## References

- [phase-01-zeropulse-workspace-core/proposal.md](file:///D:/Projects/ZeroPulse/openspec/changes/phase-01-zeropulse-workspace-core/proposal.md)
- [phase-03-zeropulse-media-audio/proposal.md](file:///D:/Projects/ZeroPulse/openspec/changes/phase-03-zeropulse-media-audio/proposal.md)
