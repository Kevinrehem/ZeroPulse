# Tasks: ZeroPulse Media & Granular Audio Pipeline

> **Change ID:** `phase-03-zeropulse-media-audio`
> **Linked Proposal:** [proposal.md](./proposal.md)
> **Status:** complete
>
> All tasks must be `[x]` before this change can be archived via `sdd-spec-archive`.

---

## Implementation Tasks

- [x] Atualizar `Cargo.toml` para incluir `zeropulse-capture`, `zeropulse-codec` e `zeropulse-audio`
- [x] Implementar `zeropulse-capture`: DXGI Desktop Duplication multi-monitor, cursor e recuperação de `ACCESS_LOST`
- [x] Implementar `zeropulse-codec`: pipeline H.264/HEVC (NVENC/AMF/QSV via Windows Media Foundation MFT + fallback CPU `OpenH264` estático) e Opus
- [x] Implementar `zeropulse-audio`: listagem de processos de áudio, WASAPI Process Loopback granular e fallback global

## Security & Test Tasks

- [x] Validar dimensões/tamanhos de bitstreams antes de decodificação e encapsular chamadas COM/Win32 em RAII seguro
- [x] Escrever testes TP-01..TP-03 e TE-01..TE-05 (loopback vídeo/Opus, fallback CPU, bitstream corrompido, PID inválido, recuperação de `ACCESS_LOST` via mock e isolamento/fallback WASAPI via mock)
- [x] Rodar `cargo test --workspace` e `cargo clippy --workspace --all-targets -- -D warnings`

## Documentation Tasks

- [x] Atualizar `specs/zeropulse-media-pipeline.md` com detalhes reais das APIs e fallbacks

## Review Gate

- [x] All implementation tasks complete
- [x] All security validation tasks complete
- [x] All tests passing (`cargo test --workspace`)
- [x] Clippy sem warnings (`cargo clippy --workspace --all-targets -- -D warnings`)
- [x] Proposal acceptance criteria verified (`sdd-spec-validate`)
- [x] Ready for `sdd-spec-archive`
