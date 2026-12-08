# Spec Delta: `zeropulse-desktop-app`

> **Target Canonical Spec:** `openspec/specs/zeropulse-desktop-app.md`
> **Change ID:** `001-fix-wasapi-process-loopback-blackout`

---

## Modified Requirements

### `[RF-04]` Controle granular de áudio por aplicativo integrado à UI do Host
- **Antes:** A UI mantinha uma instância paralela de `WasapiAudioBackend` e atualizava `selected_pids` antes da confirmação do backend, ignorando erros em `toggle_pid` e `UpdateAudioConfig`.
- **Depois:**
  1. Apenas o loop de sessão/rede (`crates/zeropulse-app/src/network.rs`) deve manter instância ativa de captura WASAPI; a UI mantém apenas a lista de processos e o estado de seleção sincronizado.
  2. `AppAudioController::toggle_pid` deve ser transacional, preservando ou revertendo `selected_pids` caso `set_target_pids` falhe.
  3. `UpdateAudioConfig` deve filtrar PIDs encerrados após `refresh_processes()` antes de aplicá-los e emitir evento de erro/fallback (`NetEvent`) para que a UI exiba feedback claro ao usuário.
