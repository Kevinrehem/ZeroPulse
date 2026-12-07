# Delta Spec: `zeropulse-desktop-app`

> **Change ID:** `phase-06-zeropulse-linux-client`
> **Target Canonical Spec:** `openspec/specs/zeropulse-desktop-app.md`
> **Change Type:** Modify

## Architectural Updates

- **[RF-06]** O binário cliente `zeropulse` deve compilar e executar nativamente no Linux (X11/Wayland) para conectar e controlar Hosts Windows remotos, mapeando eventos de teclado `egui`/`winit` para scan codes Set-1 do Windows e oferecendo disparo remoto de `Ctrl+Alt+Del` (`SendSAS`) quando o Host estiver com o serviço Windows ativo.
- **[RNF-03]** Em sistemas Linux, segredos locais (identidade `Ed25519` e configurações) devem ser armazenados com cifragem autenticada (`ChaCha20-Poly1305`) e permissões de arquivo restritivas (`0600`).
