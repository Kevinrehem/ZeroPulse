# Proposal: ZeroPulse Workspace & Core

> **Change ID:** `phase-01-zeropulse-workspace-core`
> **Status:** draft
> **Author:** @user
> **Created:** 2026-12-07
> **Last Updated:** 2026-12-07

---

## Summary

Inicializar o workspace Cargo do **ZeroPulse** e implementar a crate fundacional `zeropulse-core`. Esta entrega estabelece o protocolo binário de pacotes com validação estrita de framing, a máquina de estados de sessão (sem limite de tempo), o handshake criptográfico ponta-a-ponta (E2EE com `Ed25519`/`X25519` + cipher autenticado), o bitmask de permissões granulares, o armazenamento local seguro (DPAPI no Windows + Argon2id para senhas) e os traits de abstração para captura, codec, áudio e transporte.

## Motivation

Antes de construir rede P2P, servidor Relay, captura DXGI ou UI, é essencial ter uma base tipada, auditável e 100% testada para:
- Garantir que todas as crates futuras compartilhem um único contrato de protocolo e segurança.
- Isolar a lógica criptográfica (E2EE) e de validação de entrada contra pacotes malformados ou path traversal.
- Preparar traits limpos (`ScreenCapture`, `VideoEncoder`, `AudioCapture`, `Transport`) para portabilidade futura além do Windows.

## Scope

### In Scope
- `Cargo.toml` na raiz definindo o workspace (`crates/zeropulse-core` inicialmente, com estrutura pronta para os próximos crates).
- `.gitignore` adequado para Rust/Windows/Docker.
- `crates/zeropulse-core/`:
  - **Framing & Protocolo:** header binário (magic bytes, versão, tipo de mensagem, tamanho validado), serialização determinística de mensagens de controle, input, clipboard, file-transfer e mídia.
  - **Criptografia E2EE:** identidade persistente `Ed25519` (ID derivado do hash da chave pública), troca efêmera `X25519`, derivação de chaves de sessão (HKDF) e cifra AEAD (ChaCha20-Poly1305 / AES-GCM).
  - **Permissões & Sessão:** bitmask (`VIEW_SCREEN`, `CONTROL_INPUT`, `CLIPBOARD`, `FILE_TRANSFER`, `AUDIO`), máquina de estados da sessão (ad-hoc e não-assistida, sem timer de expiração).
  - **Segurança Local & Sanitização:** wrapper de proteção via Windows DPAPI (`CryptProtectData`/`CryptUnprotectData`), hashing/verificação de senha com `Argon2id` + rate-limiter em memória, e sanitizador de caminhos de arquivo contra Path Traversal.
  - **Traits de Plataforma:** interfaces assíncronas/síncronas para as próximas changes (`zeropulse-signaling-relay`, `zeropulse-media-audio`).

### Out of Scope
- Implementação de sockets UDP, ICE/STUN ou servidor WebSocket (Change 2: `zeropulse-signaling-relay`).
- Implementação de DXGI, NVENC/AMF/QSV ou WASAPI (Change 3: `zeropulse-media-audio`).
- Interface gráfica `egui`/`Slint` ou Serviço do Windows (Changes 4 e 5).

## Proposed Solution

### Approach
Criaremos um workspace Cargo na raiz de `D:\Projects\AnimeDesk` contendo `crates/zeropulse-core`. A crate `zeropulse-core` será pura em Rust (dependendo apenas de crates auditadas de criptografia como `ed25519-dalek`, `x25519-dalek`, `chacha20poly1305`, `hkdf`, `sha2`, `argon2`, `zeroize`, `thiserror` e `windows-sys` apenas para DPAPI no target `cfg(windows)`).

Todo pacote recebido passa por um parser `Frame::decode(&[u8])` que valida magic bytes, versão e tamanho máximo (`MAX_FRAME_SIZE`) antes de alocar qualquer estrutura. O handshake E2EE autentica a identidade `Ed25519` do peer e negocia chaves efêmeras `X25519` com zeroização automática (`zeroize`) ao encerrar a sessão. O controle de permissões é modelado com `SessionPermissions` no Host, rejeitando qualquer comando cujo bit não esteja habilitado.

### Impacted Files
<!-- Populated based on sdd-code-explorer scan (greenfield workspace). -->
| File | Change Type | Notes |
|------|-------------|-------|
| `Cargo.toml` | Create | Workspace root Cargo manifest |
| `.gitignore` | Create | Ignore `target/`, chaves locais e artefatos de IDE |
| `crates/zeropulse-core/Cargo.toml` | Create | Dependências e metadados da crate core |
| `crates/zeropulse-core/src/lib.rs` | Create | Exportação pública dos módulos e traits |
| `crates/zeropulse-core/src/protocol.rs` | Create | Framing binário, validação de pacotes e mensagens |
| `crates/zeropulse-core/src/crypto.rs` | Create | Identidade `Ed25519`, handshake `X25519` e AEAD E2EE |
| `crates/zeropulse-core/src/permissions.rs` | Create | Bitmask de permissões e máquina de estados da sessão |
| `crates/zeropulse-core/src/storage.rs` | Create | DPAPI wrapper (Windows), Argon2id e rate-limiter |
| `crates/zeropulse-core/src/path_guard.rs` | Create | Sanitização de nomes/caminhos contra Path Traversal |
| `crates/zeropulse-core/src/traits.rs` | Create | Traits para captura, codec, áudio e transporte |
| `crates/zeropulse-core/tests/` | Create | Testes de integração de handshake, framing e segurança |

## Acceptance Criteria

- [ ] **Given** dois peers (`Host` e `Client`) com identidades `Ed25519` **When** executam o handshake `X25519` em memória **Then** ambos derivam a mesma chave de sessão AEAD e conseguem cifrar/decifrar payloads com integridade verificada.
- [ ] **Given** um pacote binário com magic bytes inválidos, versão desconhecida ou tamanho acima de `MAX_FRAME_SIZE` **When** `Frame::decode` é chamado **Then** retorna erro tipado imediatamente sem alocar buffer excessivo nem causar panic.
- [ ] **Given** uma sessão ativa onde `CONTROL_INPUT` está desabilitado no bitmask **When** um pacote de input é validado pelo Host **Then** a operação é bloqueada com erro de permissão.
- [ ] **Given** um caminho malicioso como `../../Windows/System32/cmd.exe` ou `foo:stream::$DATA` **When** o sanitizador de file-transfer valida o caminho **Then** o caminho é rejeitado antes de qualquer operação de I/O.
- [ ] **Given** uma senha de acesso não-assistido configurada no Windows **When** armazenada com DPAPI/Argon2id e testada com tentativas inválidas consecutivas **Then** a senha correta é validada e tentativas excessivas acionam backoff/lockout.

## Defensive Security & Validation Considerations

### Input Validation
- `Frame::decode` verifica `len >= HEADER_SIZE`, magic bytes, versão suportada e `payload_len <= MAX_FRAME_SIZE` antes de qualquer alocação.
- `path_guard::sanitize_relative_path` bloqueia componentes `..`, prefixos de drive (`C:\`), caminhos UNC (`\\`), caracteres inválidos do Windows e NTFS alternate data streams (`:`).

### Secret Isolation
- Nenhum segredo ou chave hardcoded.
- Chaves privadas e segredos em memória implementam `Zeroize` / `ZeroizeOnDrop`.
- Persistência local no Windows protegida por DPAPI (`CryptProtectData`).

### Authorization & Authentication Impact
- `SessionPermissions` impõe verificação explícita no Host para `VIEW_SCREEN`, `CONTROL_INPUT`, `CLIPBOARD`, `FILE_TRANSFER` e `AUDIO`.
- `AuthRateLimiter` bloqueia força bruta na verificação de senha Argon2id para acesso não-assistido.

### Other Security Risks
- **Replay Attack:** Cada mensagem AEAD usa nonce monotônico estritamente crescente; nonces repetidos ou fora da janela são rejeitados.

## Testing Strategy & Shift-Left Plan

### Happy Path Tests
| Test ID | Scenario | Test Type | Expected Result |
|---------|----------|-----------|-----------------|
| TP-01 | Handshake E2EE completo + cifra/decifra AEAD | Integration | Payloads preservados e autenticados |
| TP-02 | Encode/decode de mensagens válidas de protocolo | Unit | Round-trip exato sem perda |
| TP-03 | Sanitização de caminho relativo válido (`pasta/arquivo.txt`) | Unit | Caminho normalizado aceito |
| TP-04 | Hash e verificação de senha Argon2id + DPAPI round-trip | Unit | Senha válida aceita; dados DPAPI restaurados |

### Edge Case & Failure Mode Tests
| Test ID | Scenario | Test Type | Expected Result |
|---------|----------|-----------|-----------------|
| TE-01 | Pacote truncado, magic inválido ou tamanho > `MAX_FRAME_SIZE` | Unit | Erro tipado, zero panics |
| TE-02 | Tentativa de replay (mesmo nonce AEAD) ou payload adulterado | Unit | Falha de autenticação AEAD |
| TE-03 | Path traversal (`../`, `C:\`, `\\server\share`, `file:ads`) | Unit | Rejeitado com `PathError` |
| TE-04 | Comando de input/arquivo sem permissão no bitmask | Unit | Rejeitado com `PermissionDenied` |
| TE-05 | Excesso de tentativas inválidas de senha | Unit | `AuthRateLimiter` bloqueia novas tentativas |

### Test Commands
- **Run tests:** `cargo test --workspace`
- **Lint check:** `cargo clippy --workspace --all-targets -- -D warnings`

## Risks and Mitigations

| Risk | Likelihood | Impact | Mitigation |
|------|-----------|--------|------------|
| Quebra de compatibilidade de protocolo nas próximas changes | Med | Med | Versionar header desde o v1 e manter traits/tipos desacoplados |
| Rejeição por falsos positivos no sanitizador de caminhos | Low | Low | Cobrir casos reais de nomes Unicode/espaços nos testes unitários |

## Specification Changes & Delta Stubs

### `specs/zeropulse-protocol.md`
- **Target Canonical Spec:** `New Specification`
- **Summary of Updates:** Contrato canônico do protocolo binário, E2EE (`Ed25519`/`X25519`), permissões e segurança local da crate `zeropulse-core`.

## References

- [sdd-stack-contract.md](file:///D:/Projects/AnimeDesk/openspec/specs/sdd-stack-contract.md)
