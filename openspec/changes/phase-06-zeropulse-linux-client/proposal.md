# Proposal: ZeroPulse Linux Client (Control Remote Windows Hosts from Linux)

> **Change ID:** `phase-06-zeropulse-linux-client`
> **Status:** draft
> **Author:** @user
> **Created:** 2026-12-07
> **Last Updated:** 2026-12-07

---

## Summary

Habilitar a compilação e execução do binário portátil `zeropulse` no **Linux** (Ubuntu latest, X11/Wayland) atuando como **Cliente** para controlar hosts **Windows** remotos a 60+ FPS com E2EE. Inclui a abstração multiplataforma de armazenamento seguro de identidade/segredos no Linux (cifragem autenticada `ChaCha20-Poly1305` com chave mestra aleatória por usuário em arquivo `0600` combinada via HKDF-SHA256 com `/etc/machine-id` quando DPAPI não está disponível), isolamento condicional (`#[cfg(windows)]`) de módulos exclusivos do Windows (`DXGI`, `WASAPI`, `SendInput`, `windows-service`, `Named Pipe`), captura de eventos de teclado/mouse do `egui`/`winit` no Linux mapeados para scan codes Set-1 compatíveis com Windows `SendInput`, viewport `wgpu`, sincronização de clipboard via `arboard`, transferência de arquivos com `path_guard`, e reprodução de áudio Opus.

## Motivation

Atualmente, o cliente `zeropulse-app` e parte dos crates de suporte (`zeropulse-core`, `zeropulse-capture`, `zeropulse-audio`) assumem APIs Win32/DPAPI em alguns pontos ou dependem de crates `windows` / `windows-service` sem isolamento de target. Permitir que técnicos e usuários em estações Linux executem o binário `zeropulse` nativamente para conectar e controlar máquinas Windows (inclusive em modo ad-hoc e acesso não-assistido com `Ctrl+Alt+Del` remoto) elimina a necessidade de Wine/VMs mantendo latência mínima e E2EE.

## Scope

### In Scope
- **Compilação & Target Gating (`cfg(windows)` / `cfg(target_os = "linux")`):**
  - Isolar dependências `windows`, `windows-sys`, `windows-core` e `windows-service` sob `[target.'cfg(windows)'.dependencies]` quando aplicável, garantindo `cargo check` / `cargo test` no target `x86_64-unknown-linux-gnu`.
- **Armazenamento Seguro no Linux (`zeropulse-core` / `zeropulse-app`):**
  - Prover backend de proteção de chave `Ed25519` e configuração local no Linux com permissões `0600` e cifragem autenticada `ChaCha20-Poly1305` usando chave mestra aleatória por usuário (`$XDG_DATA_HOME/zeropulse/local.key`, modo `0600`) derivada via HKDF-SHA256 com `/etc/machine-id`, substituindo o DPAPI exclusivamente no Linux sem enfraquecer o Windows.
- **Cliente Linux em `zeropulse-app`:**
  - UI completa (`egui`/`eframe` + `wgpu`) rodando em X11/Wayland no Linux.
  - Mapeamento de teclas `egui::Key` / `winit` do Linux para **Windows Set-1 scan codes** (`InputEvent::Key`) e coordenadas normalizadas de mouse (`MouseMove`, `MouseButton`, `MouseWheel`), além de botão na barra da sessão para enviar comando remoto de `Ctrl+Alt+Del` (`SendSAS`) ao Host Windows.
  - Sincronização de clipboard (UTF-8 e imagem RGBA8 via `arboard` X11/Wayland) e transferência de arquivos (drag & drop validado por `path_guard`).
  - Troca de monitor remoto no viewport `wgpu`.
- **Documentação & CI/Cross-check:**
  - Documentar build nativo no Linux e dependências de sistema (`libwayland`, `libx11`, `libxkbcommon`, `libopus`) no `README.md`.

### Out of Scope
- Modo **Host** (captura de tela X11/PipeWire, injeção de input Linux via `uinput`/`xdg-desktop-portal`, ou daemon `systemd` no Linux). O Linux nesta fase atua exclusivamente como **Cliente** conectando em Hosts **Windows**.
- Empacotamento `.deb`, `.rpm`, `AppImage` ou `Flatpak`.

## Proposed Solution

### Approach
1. **Isolamento de Plataforma nos Crates Base:**
   - Auditar `zeropulse-core`, `zeropulse-capture`, `zeropulse-audio` e `zeropulse-app` para garantir que APIs Win32 (`DXGI`, `WASAPI`, `SendInput`, `windows-service`, Named Pipe) estejam estritamente atrás de `#[cfg(windows)]` com stubs/erros `UnsupportedPlatform` limpos em targets não-Windows.
   - Em `zeropulse-core::storage` (ou adaptador em `zeropulse-app`), adicionar proteção local para Linux usando `ChaCha20-Poly1305` + HKDF-SHA256 (chave mestra aleatória por usuário em arquivo `0600` + `/etc/machine-id`) e permissões de arquivo `0600` quando `cfg(target_os = "linux")` / `cfg(not(windows))` estiver ativo, mantendo `dpapi_protect`/`dpapi_unprotect` intactos no Windows.
2. **Mapeamento de Input Linux -> Windows:**
   - Criar mapeador de `egui::Key` (e modificadores Ctrl/Alt/Shift/Super) para scan codes Set-1 do Windows em `zeropulse-app::input`, permitindo que o Cliente Linux controle o Host Windows sem depender de `VK_*` do Win32.
   - Adicionar botão explícito **"Ctrl+Alt+Del (SAS)"** na barra do viewport para acionar `SendSAS` no Host Windows quando o serviço estiver ativo.
3. **Renderização GPU, Clipboard e File Transfer:**
   - Reutilizar o viewport `wgpu` (`Bgra8UnormSrgb`), `arboard` e `file_transfer` com `path_guard` de forma agnóstica de SO no Cliente Linux.

### Impacted Files
| File | Change Type | Notes |
|------|-------------|-------|
| `Cargo.toml` | Modify | Garantir features `x11` / `wayland` (ou `default` Linux) no `eframe` quando compilado fora do Windows |
| `crates/zeropulse-app/Cargo.toml` | Modify | Mover `windows-service` para `[target.'cfg(windows)'.dependencies]` |
| `crates/zeropulse-audio/src/wasapi.rs` | Modify | Adicionar stub `WasapiAudioBackend::new()` em `#[cfg(not(windows))]` para compilação cross-platform |
| `crates/zeropulse-core/src/storage.rs` | Modify | Adicionar proteção local para Linux (`ChaCha20-Poly1305` + permissões `0600`) mantendo DPAPI no Windows |
| `crates/zeropulse-core/src/lib.rs` | Modify | Reexportar novos helpers de proteção local multiplataforma |
| `crates/zeropulse-core/src/protocol.rs` | Modify | Adicionar `ControlMessage::SendSas` (tag `0x07`) para disparo remoto de `Ctrl+Alt+Del` |
| `crates/zeropulse-core/src/permissions.rs` | Modify | Exigir `Permission::ControlInput` para `ControlMessage::SendSas` em `validate_message` |
| `crates/zeropulse-app/src/session.rs` | Modify | Usar storage multiplataforma em `load_or_create_identity` e tratar `ControlMessage::SendSas` |
| `crates/zeropulse-app/src/unattended.rs` | Modify | Usar storage multiplataforma (`0600` + AEAD no Linux, DPAPI no Windows) |
| `crates/zeropulse-app/src/input.rs` | Modify | Adicionar `egui_key_to_scancode` mapeando `egui::Key` para scan codes Set-1 do Windows |
| `crates/zeropulse-app/src/ui/viewport.rs` | Modify | Capturar eventos de mouse/teclado do viewport e adicionar botão `Ctrl+Alt+Del` (`SendSAS`) |
| `crates/zeropulse-app/src/ui/mod.rs` | Modify | Usar diretório `$XDG_CONFIG_HOME/zeropulse` no Linux e adaptar painel de serviço Windows |
| `crates/zeropulse-app/src/main.rs` | Modify | Restringir `#![cfg_attr(..., windows_subsystem = "windows")]` para `all(windows, not(debug_assertions))` |
| `crates/zeropulse-app/tests/linux_client_tests.rs` | Create | Testes `TP-01..TP-03` e `TE-01..TE-03` |
| `README.md` | Modify | Documentar dependências de sistema e build nativo no Linux |

## Acceptance Criteria

- [ ] **Given** ambiente Linux (`x86_64-unknown-linux-gnu`) **When** executado `cargo check --workspace --target x86_64-unknown-linux-gnu` (ou build nativo no Linux) **Then** o binário `zeropulse` compila sem erros de símbolos Win32.
- [ ] **Given** `zeropulse` rodando no Linux como Cliente conectado a um Host Windows **When** o usuário move o mouse, digita texto e aciona o botão `Ctrl+Alt+Del` **Then** o Host Windows recebe coordenadas normalizadas, scan codes Set-1 válidos e executa `SendSAS`.
- [ ] **Given** uma sessão ativa Linux -> Windows com `CLIPBOARD` e `FILE_TRANSFER` habilitados **When** o usuário copia texto/imagem ou arrasta um arquivo **Then** o clipboard sincroniza via `arboard` e o arquivo é transferido com validação `path_guard`.
- [ ] **Given** uma identidade `Ed25519` criada no Linux **When** salva localmente em disco **Then** é persistida com permissões restritivas (`0600`) e cifragem autenticada, sem armazenar segredos em texto claro.

## Defensive Security & Validation Considerations

### Input Validation
- Todas as mensagens recebidas pelo Cliente Linux passam por `Frame::decode`, `MAX_FRAME_SIZE`, `MAX_CLIPBOARD_BYTES` (4 MiB) e `sanitize_relative_path` (`path_guard`) antes de qualquer escrita em disco.

### Secret Isolation
- No Linux, a chave privada `Ed25519` nunca é gravada em texto claro; o arquivo local é cifrado com `ChaCha20-Poly1305` (nonce aleatório de 96 bits por gravação, chave derivada via HKDF-SHA256 a partir de chave mestra aleatória de 32 bytes em `$XDG_DATA_HOME/zeropulse/local.key` com modo `0600` + `/etc/machine-id`, sem nenhuma chave estática/hardcoded) e gravado com modo `0600`.

### Authorization & Authentication Impact
- A autenticação E2EE (`Ed25519` + `X25519`), envio de credenciais não-assistidas (Argon2id) e enforcement de `SessionPermissions` no Host Windows permanecem idênticos e obrigatórios.

### Other Security Risks
- **Privilege / SAS Abuse:** O comando remoto `Ctrl+Alt+Del` enviado pelo Cliente Linux só tem efeito se o Host Windows possuir o `ZeroPulseService` ativo e a sessão E2EE tiver `Permission::ControlInput`.

## Testing Strategy & Shift-Left Plan

### Happy Path Tests
| Test ID | Scenario | Test Type | Expected Result |
|---------|----------|-----------|-----------------|
| TP-01 | Mapeamento de `egui::Key` e modificadores Linux para Windows Set-1 scan codes | Unit | Scan codes Set-1 (incluindo teclas estendidas) gerados corretamente |
| TP-02 | Persistência e recarga da identidade `Ed25519` no backend Linux (`0600` + AEAD) | Unit / Integration | Chave recuperada com `DeviceId` idêntico e arquivo sem plaintext |
| TP-03 | Envio de evento de input e `Ctrl+Alt+Del` remoto respeitando `SessionPermissions` | Integration | Eventos serializados e aceitos apenas com `ControlInput` |

### Edge Case & Failure Mode Tests
| Test ID | Scenario | Test Type | Expected Result |
|---------|----------|-----------|-----------------|
| TE-01 | Tentativa de carregar arquivo de identidade corrompido/adulterado no Linux | Unit | Erro tipado de decifragem AEAD sem panic |
| TE-02 | Tecla não mapeada ou evento sem permissão `ControlInput` no Cliente Linux | Unit | Ignorado/bloqueado com segurança sem envio ao Host |
| TE-03 | Compilação condicional (`cfg(windows)` vs `cfg(not(windows))`) de serviços/captura | Build / Unit | APIs Win32 retornam `UnsupportedPlatform` fora do Windows |

### Test Commands
- **Run tests:** `cargo test --workspace`
- **Lint check:** `cargo clippy --workspace --all-targets -- -D warnings`
- **Linux target check:** `cargo check --workspace --target x86_64-unknown-linux-gnu`

## Risks and Mitigations

| Risk | Likelihood | Impact | Mitigation |
|------|-----------|--------|------------|
| Diferenças de Wayland vs X11 no `eframe`/`winit` e `arboard` | Med | Med | Usar `winit` + `arboard` com backend X11/Wayland padrão e testar ambos |
| Cross-compilação Windows -> Linux bloqueada por dependências C (`openh264`/`audiopus`) | High | Med | Executar build/validação nativa em container/VM Linux ou CI `ubuntu-latest` |

## Specification Changes & Delta Stubs

### `specs/zeropulse-desktop-app-delta.md`
- **Target Canonical Spec:** `openspec/specs/zeropulse-desktop-app.md`
- **Summary of Updates:** Adicionar suporte ao binário Cliente no Linux (X11/Wayland), mapeamento de teclado independente de Win32 para Set-1 scan codes, botão remoto `Ctrl+Alt+Del`, e armazenamento local seguro no Linux.

## References

- [zeropulse-desktop-app.md](file:///D:/Projects/ZeroPulse/openspec/specs/zeropulse-desktop-app.md)
- [phase-05-zeropulse-windows-service/proposal.md](file:///D:/Projects/ZeroPulse/openspec/changes/phase-05-zeropulse-windows-service/proposal.md)
