# Controle do Fone (Linux)

Programa de janela para controlar o fone A9PRO pelo Bluetooth, com as funções do app Android:
bateria, equalizador, controle de ruído, modo música/jogo, localizar fones/estojo, tempo de
tela, idioma, nome, desligar, reiniciar e restauração de fábrica.

- Compilar: `cargo build --release`
- Abrir: `./target/release/controle-fone`
- Foto de teste: `./target/release/controle-fone --screenshot foto.png`

Precisa do Bluetooth do Linux (BlueZ) ligado. O último fone usado fica em
`~/.config/controle-fone/ultimo-fone.txt` e é reconectado sozinho.
As regras do protocolo, com a origem de cada valor, estão em MECHANICS.md.
