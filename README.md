# ZeroPulse

**Acesso remoto rápido, seguro e portátil para Windows 10/11.**

O **ZeroPulse** permite visualizar e controlar outro computador remotamente com baixíssima latência, criptografia ponta a ponta (E2EE) e controle total de privacidade para quem está compartilhando a tela.

---

## Principais Recursos

- **Executável portátil único (`zeropulse.exe`):** não precisa de instalação para uso imediato — basta abrir o programa e conectar.
- **Conexão simples por ID:** compartilhe seu ID numérico com quem vai prestar suporte ou informe o ID do computador remoto para iniciar a sessão.
- **Criptografia ponta a ponta (E2EE):** todo o tráfego de vídeo, áudio, teclado, mouse, área de transferência e arquivos é criptografado entre os dois dispositivos.
- **Conexão direta (P2P) com fallback automático:** prioriza conexão direta entre os computadores para menor latência e utiliza servidor relay automaticamente quando necessário.
- **Permissões granulares em tempo real:** quem compartilha a tela escolhe antes — e pode alterar a qualquer momento durante a sessão — exatamente o que liberar:
  - **Visualizar Tela**
  - **Controlar Mouse e Teclado**
  - **Área de Transferência**
  - **Transferência de Arquivos**
  - **Transmissão de Áudio**
- **Múltiplos monitores:** alterne entre as telas do computador remoto diretamente pela barra superior (`#1`, `#2`, ...), com suporte a modo **Tela Cheia**.
- **Áudio flexível:** transmita o áudio do sistema inteiro ou selecione apenas aplicativos específicos, podendo silenciar a qualquer instante.
- **Acesso não assistido (Serviço do Windows):** opcionalmente, instale o ZeroPulse como serviço do Windows para acessar telas de bloqueio/login e enviar `Ctrl+Alt+Del` remotamente.
- **Cliente Linux:** também pode ser compilado no Linux (X11 / Wayland) para controlar computadores Windows.

---

## Como Usar

### 1. Para receber suporte (Host)
1. Abra o `zeropulse.exe`.
2. Informe o seu **ID** exibido na tela inicial para a pessoa que vai se conectar.
3. Quando a solicitação aparecer, revise e marque as permissões desejadas e clique em aceitar.
4. Durante a sessão, você pode ativar/desativar permissões em tempo real, gerenciar o áudio compartilhado ou clicar em **Desconectar** a qualquer momento.

### 2. Para acessar outro computador (Cliente)
1. Abra o `zeropulse.exe`.
2. Digite o **ID** do computador de destino (ou selecione um ID usado recentemente) e inicie a conexão.
3. Aguarde a aprovação do outro lado.
4. Na janela da sessão, use os botões da barra superior para alternar entre monitores (`#1`, `#2`, ...), entrar em **Tela Cheia**, enviar **`Ctrl+Alt+Del (SAS)`** ou **Desconectar**.

---

## Acesso Não Assistido (Opcional — Windows)

Para permitir conexões mesmo na tela de bloqueio/login do Windows ou enviar `Ctrl+Alt+Del` em nível de sistema, execute o ZeroPulse como Serviço do Windows (requer privilégios de Administrador):

```powershell
# Instalar e iniciar o serviço do Windows
zeropulse.exe --install-service

# Remover o serviço do Windows
zeropulse.exe --uninstall-service
```

Também é possível instalar/remover o serviço e configurar a senha de acesso não assistido diretamente pela interface gráfica do aplicativo.

---

## Requisitos para Uso

- **Windows 10 ou Windows 11** (64 bits).
- **Acesso de rede** ao servidor de sinalização/relay configurado no aplicativo.
- **Microsoft Visual C++ Redistributable (x64):** já vem instalado na maioria dos sistemas Windows 10/11; caso uma máquina limpa indique falta de runtime (`VCRUNTIME140.dll`), basta instalá-lo.

---

## Compilando a partir do Código-Fonte

### Windows
```powershell
cargo build --release -p zeropulse-app
```
O executável portátil será gerado em `target/release/zeropulse.exe`.

### Linux (Cliente — Ubuntu / Debian com X11 ou Wayland)
```bash
sudo apt-get update
sudo apt-get install -y \
  build-essential pkg-config cmake \
  libwayland-dev libx11-dev libxkbcommon-dev libxrandr-dev libxinerama-dev libxcursor-dev libxi-dev \
  libopus-dev libasound2-dev libgl1-mesa-dev

cargo build --release -p zeropulse-app
```

### Testes
```powershell
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
```
