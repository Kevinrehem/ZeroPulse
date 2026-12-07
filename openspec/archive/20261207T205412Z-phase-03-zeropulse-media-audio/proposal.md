# Proposal: ZeroPulse Media & Granular Audio Pipeline

> **Change ID:** `phase-03-zeropulse-media-audio`
> **Status:** draft
> **Author:** @user
> **Created:** 2026-12-07
> **Last Updated:** 2026-12-07

---

## Summary

Implementar o pipeline de mídia e áudio de baixa latência (60+ FPS) no Windows 10/11 para o **ZeroPulse**: `zeropulse-capture` (DXGI Desktop Duplication multi-monitor + cursor), `zeropulse-codec` (hardware encoding/decoding NVENC/AMF/QSV via Windows Media Foundation MFT em H.264/HEVC com fallback automático para CPU `OpenH264` estaticamente linkado, além de Opus) e `zeropulse-audio` (WASAPI loopback global e captura granular por aplicativo/processo).

## Motivation

Para suportar streaming de alta taxa de quadros / edição pesada a 60+ FPS sem gargalos de CPU e com latência mínima, a captura de tela e o encoding precisam ocorrer preferencialmente em GPU (DXGI + NVENC/AMF/QSV). Além disso, o controle granular de quais aplicativos transmitem áudio evita vazamento de sons indesejados (notificações, chamadas paralelas) durante sessões de suporte ou streaming.

## Scope

### In Scope
- `crates/zeropulse-capture/`:
  - Captura de tela Windows 10/11 via `IDXGIOutputDuplication`.
  - Enumeração e troca dinâmica de múltiplos monitores.
  - Captura de metadados/imagem do cursor do mouse e tratamento de `DXGI_ERROR_ACCESS_LOST` (ex: troca de resolução, UAC/logon desktop).
- `crates/zeropulse-codec/`:
  - Negociação automática de encoder de hardware (NVENC / AMD AMF / Intel QSV via Windows Media Foundation MFT) para H.264/HEVC em modo `low-latency`.
  - Fallback automático transparente para CPU (`OpenH264` linkado estaticamente, modo baixa latência) quando não houver GPU suportada, preservando o binário portátil único (`zeropulse.exe`).
  - Decoder correspondente para entrega de textura/frame pronto para o `wgpu` no Cliente.
  - Encoder/decoder Opus de baixa latência (frames de 10ms/20ms).
- `crates/zeropulse-audio/`:
  - Listagem de processos ativos com saída de áudio no Windows.
  - Captura granular por processo via WASAPI Process Loopback (`ActivateAudioInterfaceAsync` + `AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK`).
  - Fallback gracioso para WASAPI loopback global em builds antigos do Windows 10.

### Out of Scope
- Captura nativa em Linux/macOS (apenas conformidade com os traits de `zeropulse-core`).
- UI desktop e injeção de mouse/teclado (Fase 4: `phase-04-zeropulse-desktop-app`).

## Proposed Solution

### Approach
Cada subsistema implementa os traits definidos em `zeropulse-core`. No `zeropulse-capture`, a thread dedicada de captura aguarda novos frames via `AcquireNextFrame` (sem polling ocioso, economizando CPU quando a tela está estática) e entrega o buffer/textura com timestamp monotônico.

No `zeropulse-codec`, um detector de capacidades testa em ordem de prioridade os encoders de hardware disponíveis via Media Foundation MFT (NVENC → AMF → QSV) e cai para CPU (`OpenH264` estático) caso nenhum esteja disponível ou falhe na inicialização. Keyframes (IDR) podem ser solicitados sob demanda quando há perda de pacote no `zeropulse-net`.

No `zeropulse-audio`, quando o usuário seleciona um ou mais PIDs no controle granular, `zeropulse-audio` instancia sessões `PROCESS_LOOPBACK` (ou agrega os streams PCM antes do Opus encoder), permitindo alternar processos em tempo real sem derrubar a sessão.

### Impacted Files
| File | Change Type | Notes |
|------|-------------|-------|
| `Cargo.toml` | Modify | Adicionar `zeropulse-capture`, `zeropulse-codec` e `zeropulse-audio` |
| `crates/zeropulse-capture/Cargo.toml` & `src/lib.rs` | Create | DXGI Desktop Duplication multi-monitor + cursor |
| `crates/zeropulse-codec/Cargo.toml` & `src/lib.rs` | Create | Hardware video (NVENC/AMF/QSV) + CPU fallback + Opus |
| `crates/zeropulse-audio/Cargo.toml` & `src/lib.rs` | Create | WASAPI global e Process Loopback granular por PID |
| `crates/zeropulse-*/tests/` | Create | Testes de loopback de vídeo/áudio e fallback |

## Acceptance Criteria

- [ ] **Given** um sistema Windows 10/11 com múltiplos monitores **When** `zeropulse-capture` enumera e alterna monitores **Then** captura frames a 60+ FPS e se recupera automaticamente de `ACCESS_LOST`.
- [ ] **Given** uma máquina sem encoder de hardware disponível (ou com erro simulado de GPU) **When** `zeropulse-codec` inicializa **Then** faz fallback automático para o encoder CPU (`OpenH264`) sem interromper a sessão.
- [ ] **Given** múltiplos aplicativos reproduzindo áudio no Windows **When** o controle granular seleciona apenas um PID específico **Then** `zeropulse-audio` captura exclusivamente o áudio daquele processo (ou faz fallback documentado em builds sem suporte).

## Defensive Security & Validation Considerations

### Input Validation
- `zeropulse-codec` valida dimensões máximas de frame (`width`/`height`), bitrate e tamanho de pacotes comprimidos recebidos antes de passar ao decoder/Opus (prevenção contra malformed bitstream DoS).
- `zeropulse-audio` valida existência/estado do PID antes de ativar loopback por processo.

### Secret Isolation
- N/A — módulo de mídia local sem manipulação de credenciais.

### Authorization & Authentication Impact
- A ativação da captura de tela e áudio no Host respeita estritamente as flags `VIEW_SCREEN` e `AUDIO` de `SessionPermissions`.

### Other Security Risks
- Isolamento de `unsafe` necessário para chamadas Win32/COM (`windows-rs` / DXGI / WASAPI) em wrappers RAII seguros com `Drop` garantido.

## Testing Strategy & Shift-Left Plan

### Happy Path Tests
| Test ID | Scenario | Test Type | Expected Result |
|---------|----------|-----------|-----------------|
| TP-01 | Loopback encode/decode de frame sintético (H.264/HEVC) | Integration | Frame decodificado com dimensões e checksum esperados |
| TP-02 | Encode/decode Opus de buffer PCM | Unit | Áudio restaurado sem erro |
| TP-03 | Enumeração de monitores DXGI no host Windows | Integration | Lista pelo menos 1 monitor em ambiente com display |

### Edge Case & Failure Mode Tests
| Test ID | Scenario | Test Type | Expected Result |
|---------|----------|-----------|-----------------|
| TE-01 | Falha simulada no encoder de hardware | Integration | Fallback automático para CPU encoder |
| TE-02 | Bitstream corrompido ou truncado enviado ao decoder | Unit | Erro tipado sem panic ou crash |
| TE-03 | PID inexistente selecionado no filtro granular de áudio | Unit | Erro tipado / remoção limpa da lista sem travar stream |
| TE-04 | Simulação de `DXGI_ERROR_ACCESS_LOST` via mock do duplicator | Unit | Loop reinicializa `IDXGIOutputDuplication` e retoma captura sem encerrar sessão |
| TE-05 | Isolamento granular por PID e fallback para loopback global via mock WASAPI | Unit | Apenas áudio do PID selecionado é agregado; em erro/build sem suporte, ativa fallback global |

### Test Commands
- **Run tests:** `cargo test --workspace`
- **Lint check:** `cargo clippy --workspace --all-targets -- -D warnings`

## Risks and Mitigations

| Risk | Likelihood | Impact | Mitigation |
|------|-----------|--------|------------|
| Incompatibilidade de drivers GPU para NVENC/AMF/QSV | Med | Med | Fallback CPU sempre compilado e testado |
| `DXGI_ERROR_ACCESS_LOST` durante UAC ou troca de tela | High | Med | Loop de reinicialização automática do `IDXGIOutputDuplication` |

## Specification Changes & Delta Stubs

### `specs/zeropulse-media-pipeline.md`
- **Target Canonical Spec:** `New Specification`
- **Summary of Updates:** Contrato de captura DXGI, negociação de codecs hardware/software e captura granular de áudio WASAPI.

## References

- [phase-01-zeropulse-workspace-core/proposal.md](file:///D:/Projects/AnimeDesk/openspec/changes/phase-01-zeropulse-workspace-core/proposal.md)
- [sdd-stack-contract.md](file:///D:/Projects/AnimeDesk/openspec/specs/sdd-stack-contract.md)
