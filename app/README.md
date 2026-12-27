# Controle do Fone (Linux e Windows)

Programa de janela para controlar o fone A9PRO pelo Bluetooth, com as funções do app Android:
bateria, equalizador, controle de ruído, modo música/jogo, localizar fones/estojo, tempo de
tela, idioma, nome, desligar, reiniciar e restauração de fábrica.

- Compilar: `cargo build --release`
- Abrir: `./target/release/controle-fone` (no Windows, `target\release\controle-fone.exe`)
- Versão: `./target/release/controle-fone --version`
- Foto de teste: `./target/release/controle-fone --screenshot foto.png`

No Linux precisa do Bluetooth (BlueZ) ligado. O último fone usado fica em
`~/.config/controle-fone/ultimo-fone.txt` (no Windows, `%APPDATA%\controle-fone\ultimo-fone.txt`)
e é reconectado sozinho. Os controles do menu do estojo (câmera e vídeo curto) e a conexão LE
direta existem só no Linux.

No Windows o programa abre sem console. Para guardar a saída de `--version` ou `--diagnostico`
(este leva até 1 minuto), rode no PowerShell, na pasta do .exe (troque o nome se for o arquivo
baixado da release):

    Start-Process .\controle-fone.exe -ArgumentList '--diagnostico' -Wait -NoNewWindow -RedirectStandardOutput diag.txt

As regras do protocolo, com a origem de cada valor, estão em [MECHANICS.md](MECHANICS.md).
