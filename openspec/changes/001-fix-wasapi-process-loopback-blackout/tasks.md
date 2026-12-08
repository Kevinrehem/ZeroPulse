# Tasks: 001-fix-wasapi-process-loopback-blackout

> **Proposal:** `openspec/changes/001-fix-wasapi-process-loopback-blackout/proposal.md`
> **Execution Order:** `001`

---

## 1. Legacy Data & Schema Adaptation Tasks
- [x] Confirmar ausência de persistência de PIDs WASAPI em `AppConfig` (`crates/zeropulse-app/src/session.rs`) e documentar que nenhuma migração em disco é necessária.

## 2. Implementation Tasks (`crates/zeropulse-audio`)
- [x] Tornar `WasapiAudioBackend::start_process_loopback` transacional em `crates/zeropulse-audio/src/wasapi.rs`: inicializar e validar todos os `CaptureStreamHandle`s antes de substituir `pid_streams` ou liberar `global_stream`.
- [x] Atualizar `AudioSessionManager::set_target_pids` em `crates/zeropulse-audio/src/wasapi.rs` para realizar fallback seguro para `GlobalLoopback` em **qualquer** erro (`ProcessLoopbackUnsupported` ou `DeviceError`), limpando streams parciais em falhas multi-PID.
- [x] Corrigir `spawn_process_capture` em `crates/zeropulse-audio/src/wasapi.rs`:
  - Adicionar `AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY` na chamada de `IAudioClient::Initialize`.
  - Implementar `IAgileObject` em `CompletionHandler`.
  - Enviar `init_tx.send(...)` somente após `GetService::<IAudioCaptureClient>()` e `client.Start()` obterem sucesso.
- [x] Propagar `TryRecvError::Disconnected` como `Err(AudioBackendError::DeviceError(...))` em `read_pid_frame` e `read_global_frame` (`crates/zeropulse-audio/src/wasapi.rs`).
- [x] Revisar helpers de filtragem de sessões ativas / PIDs válidos em `crates/zeropulse-audio/src/sessions.rs`.

## 3. Implementation Tasks (`crates/zeropulse-app`)
- [x] Tornar `AppAudioController::toggle_pid` transacional em `crates/zeropulse-app/src/audio.rs` (não manter `selected_pids` mutado quando `set_target_pids` falhar).
- [x] Atualizar `NetCommand::UpdateAudioConfig` em `crates/zeropulse-app/src/network.rs` para filtrar PIDs encerrados após `refresh_processes()`, tratar o `Result` de `set_selected_pids`, recuperar streams desconectados no loop de áudio e emitir `NetEvent` de aviso/erro para a UI.
- [x] Remover a instância duplicada de `WasapiAudioBackend` da thread de UI (`crates/zeropulse-app/src/ui/mod.rs`), mantendo apenas enumeração de processos e sincronização de seleção via `NetCommand` / `NetEvent` em `crates/zeropulse-app/src/ui/audio_panel.rs`.

## 4. Test Tasks (Shift-Left & Regression)
- [x] Adicionar teste unitário em `crates/zeropulse-audio/src/wasapi.rs` cobrindo fallback para `GlobalLoopback` quando `start_process_loopback` retorna `AudioBackendError::DeviceError`.
- [x] Adicionar teste unitário em `crates/zeropulse-audio/src/wasapi.rs` cobrindo limpeza de streams parciais em falha multi-PID e detecção de `TryRecvError::Disconnected`.
- [x] Adicionar testes de integração em `crates/zeropulse-app/tests/integration_tests.rs` cobrindo rollback de `toggle_pid` em falha e filtragem de PIDs encerrados.
- [x] Executar `cargo test --workspace` e `cargo clippy --workspace --all-targets -- -D warnings`.

## 5. Documentation & Review Gate Tasks
- [x] Executar `sdd-spec-validate` em `001-fix-wasapi-process-loopback-blackout` após aprovação do usuário e antes da implementação.
- [ ] Atualizar/consolidar specs canônicas (`openspec/specs/zeropulse-media-pipeline.md` e `openspec/specs/zeropulse-desktop-app.md`) via `sdd-spec-archive` após concluir todos os testes.
