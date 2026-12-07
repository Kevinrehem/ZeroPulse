---
id: "zeropulse-media-pipeline"
title: "ZeroPulse Media & Granular Audio Pipeline"
version: "0.1.0"
status: "active"
owners:
  - "@user"
scope:
  paths:
    - "crates/zeropulse-capture/**"
    - "crates/zeropulse-codec/**"
    - "crates/zeropulse-audio/**"
resources: []
---

# ZeroPulse Media & Granular Audio Pipeline — Living Specification

> This is the authoritative source of truth for this module's current functional state.
> Update this file only after merging a completed change from `openspec/changes/`.

---

## Context & Objectives

Especifica a captura de tela DXGI, codificação/decodificação de vídeo de baixa latência (hardware + fallback CPU), codec Opus e captura granular de áudio por aplicativo via WASAPI no Windows 10/11.

## Functional Requirements

- **[RF-01]** Captura multi-monitor via `IDXGIOutputDuplication` (`zeropulse_capture::CaptureSession<D>` / `DxgiDuplicator`, implementando `zeropulse_core::ScreenCapture`) com enumeração de monitores (`enumerate_monitors`), troca dinâmica (`switch_monitor`) e recuperação automática de `DXGI_ERROR_ACCESS_LOST` via `FrameDuplicator::reinitialize`.
- **[RF-02]** Negociação de encoder H.264/HEVC por hardware via Windows Media Foundation MFT (`NVENC → AMF → QSV` via `MftHardwareProbe`) em `zeropulse_codec::NegotiatedVideoEncoder` (implementando `zeropulse_core::VideoEncoder`) com fallback automático para `OpenH264Encoder` estaticamente linkado (`OpenH264Decoder` entregando frames BGRA8 para `wgpu`).
- **[RF-03]** Codificação/decodificação de áudio Opus em baixa latência (`zeropulse_codec::OpusCodec`, frames de 10ms/20ms via `audiopus` estaticamente linkado).
- **[RF-04]** Captura granular de áudio por processo via WASAPI Process Loopback (`AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK` em `WasapiAudioBackend` / `AudioSessionManager<B>` implementando `zeropulse_core::AudioCapture`), listagem/validação de PID (`enumerate_audio_processes` / `validate_pid`) e fallback gracioso para `GlobalLoopback`.

## Non-Functional Requirements

- **[RNF-01]** Taxa alvo de 60+ FPS com latência mínima de pipeline.
- **[RNF-02]** Encapsulamento RAII seguro para todas as interfaces COM/Win32.

## Out of Scope

- Renderização UI e injeção de input (cobertos em `phase-04-zeropulse-desktop-app`).

## Revision History

| Version | Date | Author | Summary |
|---------|------|--------|---------|
| 0.1.0 | 2026-12-07 | @user | Initial canonical spec consolidated from `phase-03-zeropulse-media-audio` |
