# Bugfix Proposal: Correção do Apagão de Áudio ao Selecionar Checkboxes no Menu WASAPI

> **Change ID:** `001-fix-wasapi-process-loopback-blackout`
> **Execution Order:** `001`
> **Type:** Bugfix & Legacy Adaptation
> **Priority:** Critical
> **Status:** draft
> **Created:** 2026-12-08
> **Last Updated:** 2026-12-08

---

## Summary

Quando o Host Windows transmite áudio para o Cliente Linux sem nenhuma checkbox selecionada no menu **Áudio (WASAPI)** (`GlobalLoopback`), a captura e o streaming Opus funcionam normalmente. Ao selecionar qualquer checkbox de aplicativo, o áudio é 100% interrompido em todos os aplicativos porque o backend WASAPI destrói o stream global antes de validar a inicialização do Process Loopback, não realiza fallback em `AudioBackendError::DeviceError`, falha na inicialização de `spawn_process_capture` por ausência de `AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM`, e silencia erros e desconexões de canal entre a thread de captura, `network.rs` e a UI. Esta proposta torna a transição para captura por processo transacional, corrige a inicialização do Process Loopback e sincroniza o estado entre UI e rede.

## Grouped Bugs & Symptoms

- **Bug 1:** Com nenhuma checkbox marcada no menu do WASAPI, o áudio transmite corretamente no cliente Linux; ao marcar qualquer checkbox, o áudio é 100% interrompido em todos os aplicativos.

## Root Cause Analysis (Causa Raiz)

1. **Destruição prematura do stream global sem fallback em `DeviceError`** (`crates/zeropulse-audio/src/wasapi.rs:631-639`, `105-120`, `crates/zeropulse-app/src/network.rs:910-916`):
   - `WasapiAudioBackend::start_process_loopback` executa `self.global_stream = None` **antes** de `Self::spawn_process_capture(pid)?`. Ao dropar `global_stream`, a thread `zeropulse-wasapi-global` é imediatamente interrompida (`CaptureStreamHandle::drop`).
   - Em `AudioSessionManager::set_target_pids`, o fallback para `start_global_loopback()` ocorre **apenas** quando o erro é `AudioBackendError::ProcessLoopbackUnsupported(_)`. Qualquer `AudioBackendError::DeviceError(_)` retorna `Err(AudioError::Backend(...))` sem restaurar `global_stream`.
   - `network.rs:914` descarta o erro (`let _ = audio.set_selected_pids(&pids);`), deixando `self.global_stream == None`. Nas iterações seguintes de `poll_audio()`, `read_global_frame()` retorna `Ok(None)` permanentemente.
2. **Defeitos de inicialização e detecção de falhas em `spawn_process_capture`** (`crates/zeropulse-audio/src/wasapi.rs:389-619`, `214-289`, `654-666`):
   - **Ausência de `AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY`:** diferentemente de `spawn_global_capture`, `spawn_process_capture` chama `IAudioClient::Initialize` apenas com `AUDCLNT_STREAMFLAGS_LOOPBACK` e formato fixo `48_000 Hz / 2ch / IEEE float`. Quando o mix format do endpoint difere, `Initialize` falha com `AUDCLNT_E_UNSUPPORTED_FORMAT` / `E_INVALIDARG` (`DeviceError`), acionando o defeito #1.
   - **Classificação restrita de `ProcessLoopbackUnsupported`:** somente `E_NOINTERFACE` em `ActivateAudioInterfaceAsync` ou erro no `GetActivateResult` cai no fallback; erros como `E_NOTIMPL`, `E_INVALIDARG`, `E_ACCESSDENIED`, timeout ou falha em `Initialize` retornam `DeviceError`.
   - **Sinalização prematura de sucesso e canal desconectado silenciado:** `init_tx.send(Ok(()))` é enviado antes de `GetService::<IAudioCaptureClient>()` e `client.Start()`, e `read_pid_frame` usa `.ok()` em `try_recv()`, ocultando `TryRecvError::Disconnected`.
   - **`CompletionHandler` sem `IAgileObject`:** `CompletionHandler` implementa apenas `IActivateAudioInterfaceCompletionHandler`, sem `IAgileObject`.

## Systemic Ripple Effects & Similar Latent Bugs (Repercussão no Código)

1. **Instância duplicada de `WasapiAudioBackend` na thread de UI** (`crates/zeropulse-app/src/ui/mod.rs:100-104` vs `crates/zeropulse-app/src/network.rs:842-846`): `ZeroPulseApp` mantém um segundo `AppAudioController` na UI cuja fila `sync_channel(24)` nunca é drenada e cujo `toggle_pid` bloqueia a thread de UI (até 2s em `WaitForSingleObject`) abrindo streams não utilizados.
2. **Estado das checkboxes dessincronizado em falha** (`crates/zeropulse-app/src/audio.rs:76-85`, `crates/zeropulse-app/src/ui/audio_panel.rs:50`): `AppAudioController::toggle_pid` muta `self.selected_pids` antes de chamar `self.manager.set_target_pids(...)` e o retorno é ignorado pela UI, mantendo a checkbox marcada mesmo quando o backend falha.
3. **Lista de processos desatualizada e `validate_pid` tudo-ou-nada** (`crates/zeropulse-audio/src/sessions.rs:12-17, 74-80`, `network.rs:913`): se qualquer PID selecionado tiver sido encerrado, `validate_pid` falha todo o lote em `set_target_pids`.
4. **Vazamento parcial de streams com múltiplos PIDs** (`wasapi.rs:105-120`): se `[A, B]` falhar em `B` com `DeviceError`, `A` permanece ativo em `pid_streams` enquanto `self.mode` permanece no estado anterior.
5. **Erros de inicialização de áudio silenciados** (`network.rs:842-854`): `host_audio` e `client_playback` usam `.ok()`, ocultando falhas de inicialização do usuário.

## Legacy Code & Data Adaptation Strategy (Adequação de Legado)

### Legacy Impact Matrix
| Legacy Artifact / Table | Discrepancy Identified | Adaptation / Migration Action |
|-------------------------|------------------------|-------------------------------|
| `AppConfig` (`crates/zeropulse-app/src/session.rs`) | Não persiste PIDs ou estado WASAPI em disco (`config.json` / `.dpapi`) | Nenhuma migração em disco necessária |
| `ProtocolMessage::MediaAudio` (`crates/zeropulse-core/src/protocol.rs`) | Transporta apenas pacotes Opus sem metadados WASAPI | Sem alteração de contrato de rede |
| `IpcRequest` / `IpcResponse` (`crates/zeropulse-app/src/ipc.rs`) | Apenas controle de serviço Windows / SAS | Sem alteração de contrato IPC |

### Defensive Fallbacks & Runtime Adaptation
- **Transacionalidade em `start_process_loopback` e `set_target_pids`:** manter `global_stream` ativo até todos os streams de PIDs serem criados e confirmarem início de captura; em **qualquer** erro (`ProcessLoopbackUnsupported` ou `DeviceError`), encerrar streams parciais, preservar/restaurar `GlobalLoopback` e notificar a UI.
- **Compatibilidade WASAPI:** habilitar `AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY` em `spawn_process_capture`, adicionar `IAgileObject` em `CompletionHandler`, mover `init_tx.send(...)` para após `GetService` + `Start()` e propagar `TryRecvError::Disconnected` em `read_pid_frame` / `read_global_frame`.
- **Sincronização UI ↔ Rede:** remover propriedade de captura WASAPI ativa da thread de UI (mantendo apenas listagem/metadados de processos + seleção) e filtrar PIDs encerrados antes de aplicar `UpdateAudioConfig`.

## Scope

### In Scope
- Tornar `WasapiAudioBackend::start_process_loopback` e `AudioSessionManager::set_target_pids` transacionais com fallback para `GlobalLoopback` em qualquer erro de backend.
- Corrigir `spawn_process_capture` (`AUTOCONVERTPCM`, `SRC_DEFAULT_QUALITY`, `IAgileObject`, envio de `init_tx` após `Start()`, detecção de canal desconectado).
- Corrigir `AppAudioController::toggle_pid` para não atualizar `selected_pids` em caso de falha e filtrar PIDs inválidos/encerrados em `UpdateAudioConfig`.
- Desacoplar a UI de captura WASAPI ativa e emitir `NetEvent` de erro/fallback quando a captura por processo falhar.
- Adicionar testes unitários e de integração cobrindo fallback de `DeviceError`, rollback de `toggle_pid` e preservação de `GlobalLoopback`.

### Out of Scope
- Alterações no protocolo de rede `ProtocolMessage::MediaAudio` ou no codec Opus.
- Suporte a captura de áudio por aplicativo nativo em hosts Linux (atualmente `UnsupportedPlatform`, apenas playback no cliente Linux).

## Proposed Solution

### Technical Approach
1. **`crates/zeropulse-audio/src/wasapi.rs`:**
   - Em `start_process_loopback`, construir os novos `CaptureStreamHandle`s primeiro; somente após todos iniciarem com sucesso, substituir `pid_streams` e liberar `global_stream`.
   - Em `set_target_pids`, ao receber `Err(AudioBackendError::ProcessLoopbackUnsupported(_))` ou `Err(AudioBackendError::DeviceError(_))`, garantir limpeza de `pid_streams` parciais e restauração/preservação de `GlobalLoopback` (retornando aviso/status adequado sem deixar o áudio mudo).
   - Em `spawn_process_capture`, incluir `AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY`, implementar `IAgileObject` em `CompletionHandler` e enviar `init_tx` somente após `GetService::<IAudioCaptureClient>()` e `client.Start()`.
   - Em `read_pid_frame` e `read_global_frame`, tratar `TryRecvError::Disconnected` como `Err(AudioBackendError::DeviceError(...))`.
2. **`crates/zeropulse-app/src/audio.rs` & `crates/zeropulse-app/src/network.rs`:**
   - Atualizar `toggle_pid` para reverter/não aplicar `selected_pids` se `set_target_pids` falhar.
   - Em `UpdateAudioConfig`, filtrar PIDs que não existem mais após `refresh_processes()` antes de chamar `set_selected_pids`, tratar o `Result` e enviar `NetEvent::Error` (ou evento de fallback) para a UI em caso de falha/fallback.
3. **`crates/zeropulse-app/src/ui/mod.rs` & `crates/zeropulse-app/src/ui/audio_panel.rs`:**
   - Remover a instância duplicada de `WasapiAudioBackend` da thread de UI (usando apenas enumeração de processos + estado de seleção enviado via `NetCommand::UpdateAudioConfig`), exibindo feedback visual caso ocorra fallback para `GlobalLoopback`.

### Impacted Files
| File | Change Type | Notes |
|------|-------------|-------|
| `crates/zeropulse-audio/src/wasapi.rs` | Modify | Captura transacional, `AUTOCONVERTPCM`, `IAgileObject`, `init_tx` pós-`Start()`, detecção de desconexão, fallback em `DeviceError` |
| `crates/zeropulse-audio/src/sessions.rs` | Modify | Helpers de filtragem de sessões ativas / PIDs válidos |
| `crates/zeropulse-app/src/audio.rs` | Modify | `toggle_pid` transacional e filtragem de PIDs encerrados |
| `crates/zeropulse-app/src/network.rs` | Modify | Tratamento de erro em `set_selected_pids`, recuperação de stream desconectado e notificação à UI |
| `crates/zeropulse-app/src/ui/mod.rs` | Modify | Remover captura WASAPI duplicada da thread de UI; tratar evento de fallback |
| `crates/zeropulse-app/src/ui/audio_panel.rs` | Modify | Exibir feedback de erro/fallback e estado sincronizado de checkboxes |
| `crates/zeropulse-app/tests/integration_tests.rs` | Modify | Testes de regressão para rollback de `toggle_pid` e preservação de `GlobalLoopback` |

### Data Model & API Changes (if applicable)
- Sem alterações de banco de dados, `AppConfig`, IPC ou protocolo de rede. Apenas possível adição de variante de aviso/erro de áudio em `NetEvent` (interno à aplicação).

## Acceptance Criteria

- [ ] **Given** uma sessão ativa Host Windows → Cliente Linux transmitindo áudio em `GlobalLoopback` (nenhuma checkbox marcada) **When** o usuário marca uma checkbox válida no menu **Áudio (WASAPI)** **Then** o áudio do processo selecionado continua sendo transmitido ao cliente Linux sem apagão total.
- [ ] **Given** uma sessão ativa em `GlobalLoopback` **When** o usuário marca uma checkbox cujo Process Loopback falha com `ProcessLoopbackUnsupported` ou `DeviceError` **Then** `GlobalLoopback` permanece ativo sem interrupção de áudio, a seleção na UI reflete o estado real (sem dessincronia) e um aviso é exibido ao usuário.
- [ ] **Given** um stream de captura por PID ativo cuja thread de captura encerra inesperadamente (`TryRecvError::Disconnected`) **When** `poll_audio()` lê o próximo frame **Then** o erro é detectado e o backend realiza fallback automático para `GlobalLoopback`.
- [ ] **Given** uma lista de PIDs selecionados contendo um PID recém-encerrado e um PID ativo **When** `UpdateAudioConfig` é processado **Then** o PID encerrado é filtrado e os PIDs ativos continuam funcionando sem falhar todo o lote.

## Defensive Security & Validation Considerations

### Input Validation
- Validar e filtrar `pids` em `UpdateAudioConfig` contra a lista atualizada de sessões ativas (`enumerate_audio_processes`), evitando falhas em cascata por PIDs inexistentes ou encerrados.

### Secret Isolation
- Sem manipulação de credenciais, chaves ou tokens nesta alteração.

### Authorization & Authentication Impact
- Manter verificação existente de `SessionPermissions` (`AUDIO`) em `AppAudioController` antes de permitir captura ou alterações de configuração de áudio.

### Other Security Risks
- Prevenir vazamento de handles/threads COM (`CaptureStreamHandle`) em falhas parciais de inicialização multi-PID e evitar bloqueio da thread de UI por chamadas síncronas COM/Win32 (`WaitForSingleObject`).

## Testing Strategy & Shift-Left Plan

### Regression & Happy Path Tests
| Test ID | Scenario | Test Type | Expected Result |
|---------|----------|-----------|-----------------|
| TR-01 | `set_target_pids` falha com `AudioBackendError::DeviceError` durante transição de `GlobalLoopback` | Unit (`wasapi.rs`) | `GlobalLoopback` permanece ativo e áudio continua sendo lido |
| TR-02 | `AppAudioController::toggle_pid` falha no backend | Integration (`integration_tests.rs`) | `selected_pids` não mantém o PID inválido marcado |
| TR-03 | `read_pid_frame` recebe `TryRecvError::Disconnected` | Unit (`wasapi.rs`) | Retorna `Err(AudioBackendError::DeviceError)` permitindo fallback |

### Edge Case & Failure Mode Tests
| Test ID | Scenario | Test Type | Expected Result |
|---------|----------|-----------|-----------------|
| TE-01 | Seleção múltipla `[pid_ok, pid_fail]` onde o segundo PID falha | Unit (`wasapi.rs`) | Stream de `pid_ok` é limpo (sem vazamento) e `GlobalLoopback` é preservado |
| TE-02 | `UpdateAudioConfig` com PID encerrado + PID válido | Integration (`integration_tests.rs`) | PID encerrado é descartado e PID válido permanece ativo |

### Test Commands
- **Workspace tests:** `cargo test --workspace`
- **Linter:** `cargo clippy --workspace --all-targets -- -D warnings`
- **Formatter:** `cargo fmt --all -- --check`

## Risks and Mitigations

| Risk | Likelihood | Impact | Mitigation |
|------|-----------|--------|------------|
| Aplicativos multi-processo (ex.: Chrome/Electron) terem PID de sessão diferente do processo que renderiza áudio | Med | Med | Documentar comportamento de `INCLUDE_TARGET_PROCESS_TREE` e garantir fallback seguro caso o usuário desmarque ou ocorra erro |
| Regressão em compilação Windows-only vs Linux (`#[cfg(windows)]`) | Low | Med | Validar testes mockados cross-platform via `cargo test --workspace` e checar gates `#[cfg(windows)]` |

## Specification Changes & Delta Stubs

### `specs/zeropulse-media-pipeline-delta.md`
- **Target Canonical Spec:** `openspec/specs/zeropulse-media-pipeline.md`
- **Summary of Updates:** Refina `[RF-04]` para exigir transição transacional entre `GlobalLoopback` e `ProcessLoopback`, conversão automática de formato (`AUTOCONVERTPCM`), detecção de desconexão de thread de captura e fallback para `GlobalLoopback` em qualquer erro de backend (`ProcessLoopbackUnsupported` ou `DeviceError`).

### `specs/zeropulse-desktop-app-delta.md`
- **Target Canonical Spec:** `openspec/specs/zeropulse-desktop-app.md`
- **Summary of Updates:** Refina `[RF-04]` para exigir propriedade única de captura WASAPI na thread de rede/sessão (sem instância duplicada na UI), atualização transacional de `selected_pids`, filtragem de PIDs encerrados e feedback visual em caso de fallback.
