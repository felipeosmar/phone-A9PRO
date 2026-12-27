# Controle do Fone A9PRO

Programa de janela para controlar o fone de ouvido A9PRO pelo Bluetooth, no **Linux** e no **Windows**,
com as funções do app Android: bateria, equalizador, controle de ruído, modo música/jogo, localizar
fones e estojo, tempo de tela, idioma, nome, desligar, reiniciar e restauração de fábrica.

## Baixar

Na página de [Releases](../../releases/latest):

| Sistema | Arquivo | Como abrir |
|---|---|---|
| Windows 10/11 (64 bits) | `controle-fone-X.Y.Z-windows-x86_64.exe` | Dois cliques. Se aparecer "O Windows protegeu o computador", clique em **Mais informações → Executar assim mesmo** (o programa não é assinado). |
| Linux (x86_64) | `controle-fone-X.Y.Z-x86_64.AppImage` | `chmod +x controle-fone-*.AppImage` e abra. Precisa do Bluetooth (BlueZ) ligado. |

O `SHA256SUMS.txt` de cada release traz as somas para conferir os arquivos.

Requisitos: adaptador Bluetooth LE e placa de vídeo com OpenGL 2 ou mais novo. No Windows, versão 10 1703
ou mais nova.

### Diferenças entre Windows e Linux

- **Controles do estojo** (câmera e vídeo curto pelo menu do estojo): só no Linux. O fone os envia como
  teclado/caneta Bluetooth; o programa lê esses eventos pelo `evdev` do Linux, segura-os para o sistema
  não agir sozinho e faz o equivalente no computador (foto pela webcam e teclas de vídeo por um teclado
  virtual `uinput`).
- **Conexão LE direta**: só no Linux, onde contorna o BlueZ (ele tenta conexão clássica com este estojo).
  No Windows a conexão usa a pilha Bluetooth do próprio sistema.

## Compilar

O código fica em [`app/`](app/README.md). Precisa do Rust estável ([rustup](https://rustup.rs)) e de:

- **Linux (Debian/Ubuntu):** `sudo apt install build-essential pkg-config libdbus-1-dev`
  (no Fedora: `sudo dnf install gcc pkgconf-pkg-config dbus-devel`).
- **Windows:** Visual Studio Build Tools com a carga de trabalho "Desenvolvimento para desktop com C++".

Depois: `cd app && cargo build --release`.

## Como sai uma versão nova

1. Trabalhe na branch `Dev`.
2. Aumente `version` em `app/Cargo.toml` (ex.: 2.0.0 → 2.0.1) e atualize o `app/Cargo.lock` com
   `cd app && cargo update --workspace --offline`. Faça commit dos dois arquivos.
3. Abra um pull request da `Dev` para a `main`: o GitHub Actions compila Windows e Linux para conferir.
4. Faça o merge pelo botão **Merge pull request** (só esse método é aceito): a automação compila de novo
   e publica a release `vX.Y.Z` com o `.exe`, o `.AppImage` e o `SHA256SUMS.txt`.

Se já existir release dessa versão (tag `vX.Y.Z`), a checagem do pull request falha avisando para
aumentá-la. A `main` é protegida: só recebe merge por pull request vindo da `Dev`, com as compilações e a
versão nova aprovadas. Depois de cada merge, traga a `main` para a `Dev` (estando na `Dev`):

    git fetch origin && git merge --no-edit origin/main && git push
