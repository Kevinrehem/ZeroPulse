# Spec Delta: `zeropulse-media-pipeline`

> **Target Canonical Spec:** `openspec/specs/zeropulse-media-pipeline.md`
> **Change ID:** `001-fix-wasapi-process-loopback-blackout`

---

## Modified Requirements

### `[RF-04]` Captura granular de áudio por processo via WASAPI Process Loopback
- **Antes:** `WasapiAudioBackend` / `AudioSessionManager<B>` realizava fallback para `GlobalLoopback` apenas em `ProcessLoopbackUnsupported` e liberava o stream global antes de confirmar a inicialização do stream por processo.
- **Depois:**
  1. A transição de `GlobalLoopback` para `ProcessLoopback` deve ser **transacional**: o stream global permanece ativo até que todos os streams por PID solicitados tenham inicializado e iniciado a captura (`GetService` + `Start()`).
  2. `spawn_process_capture` deve habilitar `AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY` para compatibilidade com o formato alvo (`48_000 Hz / 2ch / IEEE float`) e utilizar `IAgileObject` no handler COM.
  3. Qualquer erro na inicialização ou execução de Process Loopback (`ProcessLoopbackUnsupported` ou `DeviceError`, incluindo `TryRecvError::Disconnected` em `read_pid_frame`) deve limpar eventuais streams parciais e preservar/restaurar `GlobalLoopback`, evitando interrupção total do áudio.
