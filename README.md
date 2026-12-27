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
  teclado/caneta Bluetooth e o programa os trata pelo `uinput` do Linux.
- **Conexão LE direta**: só no Linux, onde contorna o BlueZ (ele tenta conexão clássica com este estojo).
  No Windows a conexão usa a pilha Bluetooth do próprio sistema.

## Compilar

O código fica em [`app/`](app/README.md): `cd app && cargo build --release`.

## Como sai uma versão nova

1. Trabalhe na branch `Dev`.
2. Aumente `version` em `app/Cargo.toml` (ex.: 2.0.0 → 2.0.1).
3. Abra um pull request da `Dev` para a `main`: o GitHub Actions compila Windows e Linux para conferir.
4. Faça o merge: a automação compila de novo e publica a release `vX.Y.Z` com o `.exe`, o `.AppImage`
   e o `SHA256SUMS.txt`.

Se a versão não mudar, a checagem do pull request falha avisando para aumentá-la. A `main` é protegida:
só recebe merge por pull request vindo da `Dev`, com as compilações e a versão nova aprovadas. Depois de
cada merge, traga a `main` para a `Dev`: estando na `Dev`, `git pull origin main` e `git push`.
