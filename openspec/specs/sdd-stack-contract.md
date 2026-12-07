# SDD Stack Contract

> This file declares the technology stack and architectural constraints of this project.
> It is read by skills and subagents to make stack-aware decisions.
> Fill in each section and commit this file to version control.

---

## Stack Identity

- **Project Name:** ZeroPulse
- **Primary Language:** Rust (edition 2021/2024)
- **Runtime / Platform:** Windows 10/11 (MVP); arquitetura modular preparada para Linux/macOS (fases futuras); Servidor em Linux/Docker
- **Framework:** Core nativo em Rust (`windows-rs` / DXGI / WASAPI / `quinn` ou UDP+ICE) + UI leve (`egui`/`eframe` + `wgpu` ou `Slint`); Servidor unificado em Rust (`tokio` + `axum`/WebSocket + STUN/Relay)
- **Package Manager:** Cargo (workspace multi-crate)

---

## Project Structure

- **Source Root:** `crates/` (ex: `zeropulse-core`, `zeropulse-capture`, `zeropulse-codec`, `zeropulse-net`, `zeropulse-audio`, `zeropulse-app`, `zeropulse-server`)
- **Test Root:** Testes unitários inline (`#[cfg(test)]`) + testes de integração em `crates/*/tests/`
- **Entry Point:** `crates/zeropulse-app/src/main.rs` (Desktop `.exe` portátil + serviço Windows) e `crates/zeropulse-server/src/main.rs` (Servidor de sinalização/relay)
- **Build Output:** `target/release/` (executável portátil único `zeropulse.exe`) e imagem Docker para `zeropulse-server`

---

## Test Runner

- **Command:** `cargo test --workspace`
- **Test Framework:** Built-in `cargo test` (`tokio::test` para async)
- **Coverage Command:** `cargo llvm-cov --workspace` (opcional)

---

## Code Style

- **Linter:** `cargo clippy --workspace --all-targets -- -D warnings`
- **Formatter:** `rustfmt`
- **Format Command:** `cargo fmt --all`

---

## API Contract (if applicable)

- **API Type:** Protocolo binário E2EE sobre UDP (ICE/STUN + Relay fallback) + Sinalização via WebSocket/TLS
- **Spec Location:** `openspec/specs/` (a definir nos specs de protocolo e sinalização)
- **Base URL (dev):** `ws://localhost:8080` (sinalização local) / UDP `:3478` (STUN/Relay)

---

## Database (if applicable)

- **Engine:** Sem banco relacional pesado no MVP (estado efêmero em memória no servidor de sinalização; configuração e chaves confiáveis locais em JSON/TOML criptografado ou DPAPI no Windows)
- **Migration Tool:** N/A (MVP)
- **Migration Command:** N/A (MVP)

---

## Notes

- **Latência e Sessão:** Sem limite artificial de tempo de sessão. Prioridade absoluta para pipeline zero-copy/baixa latência (DXGI Desktop Duplication -> Hardware Encoder NVENC/AMF/QSV -> UDP P2P -> `wgpu` rendering).
- **Segurança:** Criptografia ponta-a-ponta (E2EE) obrigatória entre Host e Cliente; o servidor Relay nunca tem acesso às chaves de sessão nem ao conteúdo descriptografado.
- **Áudio Granular:** Suporte a captura de áudio por processo via WASAPI Process Loopback (`AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK`) no Windows 10/11.
- **Distribuição:** App desktop como executável portátil único (`.exe`) com opção integrada para instalar/gerenciar como Serviço do Windows (necessário para acesso não-assistido e `Ctrl+Alt+Del`).
