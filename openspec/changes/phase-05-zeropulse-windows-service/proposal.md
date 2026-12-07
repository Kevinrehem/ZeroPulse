# Proposal: ZeroPulse Windows Service, Unattended Access & SAS (Ctrl+Alt+Del)

> **Change ID:** `phase-05-zeropulse-windows-service`
> **Status:** draft
> **Author:** @user
> **Created:** 2026-12-07
> **Last Updated:** 2026-12-07

---

## Summary

Adicionar suporte a **Serviço do Windows** integrado ao próprio executável portátil (`zeropulse.exe`), habilitando **acesso não-assistido** (senha fixa via Argon2id ou lista de chaves públicas `Ed25519` confiáveis), captura de tela na área segura de logon/UAC (`Winlogon` desktop), injeção de `Ctrl+Alt+Del` (Secure Attention Sequence - `SendSAS`) e gerenciamento de instalação/remoção do serviço diretamente pela UI do aplicativo.

## Motivation

Sem um Serviço do Windows rodando sob a conta `LocalSystem`, um aplicativo portátil de usuário não consegue:
- Manter o acesso remoto disponível após reinicialização ou na tela de bloqueio/logon do Windows.
- Capturar prompts de UAC ou a tela segura (`Winlogon`).
- Injetar a sequência `Ctrl+Alt+Del` (SAS).

Integrar a instalação e o modo serviço no mesmo `.exe` preserva a experiência portátil para suporte rápido e oferece elevação limpa quando o usuário precisa de acesso não-assistido.

## Scope

### In Scope
- Subcomandos/modos no `zeropulse.exe` (`--service`, `--install-service`, `--uninstall-service` com elevação UAC quando acionado pela UI).
- Registro e ciclo de vida no Windows Service Control Manager (SCM) via crate `windows-service`.
- Lançamento/monitoramento do processo de captura/sessão na sessão ativa do usuário (ou `Winlogon` quando na tela de bloqueio) via `WTSGetActiveConsoleSessionId` + `CreateProcessAsUserW`.
- Injeção de `Ctrl+Alt+Del` usando a API oficial `SendSAS` (`sas.dll`).
- IPC local seguro (Named Pipe com Security Descriptor / ACL restrito) entre o serviço `SYSTEM` e a UI do usuário.
- Fluxo de autenticação não-assistida: validação de senha fixa (Argon2id + `AuthRateLimiter`) e gerenciamento de dispositivos confiáveis (`Ed25519`) pela UI.

### Out of Scope
- Suporte a `systemd` (Linux) ou `launchd` (macOS) nesta fase.
- Deployment corporativo em massa via MSI/GPO.

## Proposed Solution

### Approach
O mesmo binário `zeropulse.exe` detecta o argumento `--service` para registrar-se no SCM do Windows. Quando instalado (via botão "Instalar como Serviço" na UI, que solicita elevação UAC), o serviço inicia automaticamente com o Windows.

Um canal IPC via Windows Named Pipe (`\\.\pipe\ZeroPulseService`) com ACL restritiva permite que a UI do usuário consulte o status do serviço, configure a senha não-assistida / chaves confiáveis (armazenadas com DPAPI) e solicite ações privilegiadas. Quando um Cliente autentica via acesso não-assistido (ou envia `Ctrl+Alt+Del` em sessão ativa com serviço instalado), o serviço garante a transição entre a sessão de logon e o desktop do usuário sem derrubar a conexão E2EE.

### Impacted Files
| File | Change Type | Notes |
|------|-------------|-------|
| `crates/zeropulse-app/Cargo.toml` | Modify | Adicionar `windows-service` |
| `crates/zeropulse-app/src/service.rs` | Create | Ciclo de vida SCM, `CreateProcessAsUserW`, `SendSAS` |
| `crates/zeropulse-app/src/ipc.rs` | Create | Named Pipe local com ACL restrita |
| `crates/zeropulse-app/src/unattended.rs` | Create | Fluxo de autenticação não-assistida e gestão de peers confiáveis |
| `crates/zeropulse-app/src/main.rs` | Modify | Dispatch de `--service` / `--install-service` / `--uninstall-service` |
| `crates/zeropulse-app/src/ui/` | Modify | Botão de instalação do serviço e configurações de acesso não-assistido |
| `crates/zeropulse-app/tests/` | Create | Testes de IPC ACL, autenticação não-assistida e rate-limiting |

## Acceptance Criteria

- [ ] **Given** `zeropulse.exe` rodando em modo usuário **When** o usuário clica em "Instalar como Serviço" e aprova o UAC **Then** o serviço `ZeroPulse` é registrado no SCM e inicia automaticamente.
- [ ] **Given** o serviço ativo e o Windows na tela de bloqueio/logon **When** um Cliente autorizado conecta com senha não-assistida ou chave `Ed25519` confiável **Then** a sessão E2EE é estabelecida e exibe a tela de logon permitindo desbloquear o PC.
- [ ] **Given** uma sessão ativa com o serviço instalado **When** o Cliente aciona `Ctrl+Alt+Del` **Then** o serviço executa `SendSAS` e exibe a tela de opções de segurança do Windows.
- [ ] **Given** um processo local não privilegiado tentando enviar comandos administrativos ao Named Pipe do serviço **When** tenta abrir o pipe ou enviar comando restrito **Then** o acesso é negado pela ACL do Windows.

## Defensive Security & Validation Considerations

### Input Validation
- Mensagens recebidas no Named Pipe local validam tamanho máximo e formato antes de desserializar.
- Verificação de senha não-assistida passa obrigatoriamente por `AuthRateLimiter` + Argon2id.

### Secret Isolation
- Senha não-assistida armazenada apenas como hash Argon2id protegido por DPAPI (`LocalSystem` / escopo adequado), nunca em texto claro.

### Authorization & Authentication Impact
- **Privilege Escalation Prevention:** O Named Pipe `\\.\pipe\ZeroPulseService` DEVE ser criado com `SECURITY_ATTRIBUTES` explícito (DACL restringindo escrita/administração a `SYSTEM` e `Administrators`, evitando que qualquer usuário local comum abuse do serviço para `SendSAS` ou leitura de segredos).
- Acesso não-assistido exige explicitamente senha configurada ou chave pública `Ed25519` previamente autorizada.

### Other Security Risks
- **UAC / Session 0 Isolation:** Garantir que a UI nunca rode em Session 0; apenas o daemon de serviço roda em Session 0 e lança o worker na sessão ativa.

## Testing Strategy & Shift-Left Plan

### Happy Path Tests
| Test ID | Scenario | Test Type | Expected Result |
|---------|----------|-----------|-----------------|
| TP-01 | Autenticação não-assistida com chave `Ed25519` confiável | Integration | Sessão autorizada sem prompt ad-hoc |
| TP-02 | Autenticação não-assistida com senha Argon2id válida | Integration | Sessão autorizada |
| TP-03 | Comunicação IPC local via Named Pipe entre cliente autorizado e servidor de pipe | Integration | Mensagem de status trocada corretamente |

### Edge Case & Failure Mode Tests
| Test ID | Scenario | Test Type | Expected Result |
|---------|----------|-----------|-----------------|
| TE-01 | Múltiplas senhas inválidas no modo não-assistido | Integration | `AuthRateLimiter` bloqueia tentativas |
| TE-02 | Chave `Ed25519` não listada nos peers confiáveis tenta acesso não-assistido | Integration | Conexão rejeitada |
| TE-03 | Mensagem malformada/oversized enviada no Named Pipe | Unit / Integration | Rejeitada sem panic ou crash do serviço |
| TE-04 | Processo sem privilégios tenta escrita/administração no Named Pipe `\\.\pipe\ZeroPulseService` | Integration | Acesso negado pelo DACL/SDDL (`ERROR_ACCESS_DENIED` / verificação SDDL) |

### Test Commands
- **Run tests:** `cargo test --workspace`
- **Lint check:** `cargo clippy --workspace --all-targets -- -D warnings`

## Risks and Mitigations

| Risk | Likelihood | Impact | Mitigation |
|------|-----------|--------|------------|
| Complexidade de `CreateProcessAsUserW` e troca de desktop (`Winlogon` vs `Default`) | High | High | Testar explicitamente transições de lock screen e UAC em VM Windows 10/11 |
| Configuração incorreta de DACL no Named Pipe | Med | High | Definir DACL via SDDL auditável e testar com usuário padrão |

## Specification Changes & Delta Stubs

### `specs/zeropulse-windows-service.md`
- **Target Canonical Spec:** `New Specification`
- **Summary of Updates:** Especificação do modo Serviço do Windows, ACL do Named Pipe IPC, `SendSAS` e acesso não-assistido.

## References

- [phase-01-zeropulse-workspace-core/proposal.md](file:///D:/Projects/ZeroPulse/openspec/changes/phase-01-zeropulse-workspace-core/proposal.md)
- [zeropulse-desktop-app.md](file:///D:/Projects/ZeroPulse/openspec/specs/zeropulse-desktop-app.md)
