# Folha de regras — controle do fone (lida no app Android original)

## Como foi lido

O protocolo do fone está no código Kotlin do app, compilado para DEX (`classes7.dex`, pacotes
`com.qys.core` e `com.qys.hub`). Não está em código de máquina: as bibliotecas `.so` do APK são
de anúncios, estatísticas, login e conversão de papel de parede (`libabpartool`). Por isso as
ferramentas `native_*` (Ghidra) recusam o alvo ("not native machine code"), tanto no APK quanto
no `classes7.dex` aberto sozinho.

O código foi lido de duas formas:

1. **Decompilado para Java com JADX 1.5.7**, que leu 2 100 classes. Cada regra abaixo cita a
   função decompilada como `Classe.método`.
2. **Bytecode Dalvik** lido instrução a instrução com `android_method_show`, nos casos em que o
   JADX falhou (`d0.invokeSuspend`, a reconexão automática). O `@xxxx` é a posição da instrução
   dentro do método. Os textos que o compilador guardou como constantes (os UUIDs) foram lidos em
   `static_values` da classe.

Em DEX não existem endereços de máquina: o "endereço" de uma regra é **classe → método
(+ posição)**. Um valor só aparece como **estimado** depois de ter sido procurado no código.

## 1. Bluetooth (BLE / GATT)

| Item | Valor | Função |
|---|---|---|
| Serviço | `0000AA00-D102-E111-9B23-00025B00A5C7` | `LeManager.LINK_SERVICE`; `LeManager.setupDevice` (`a(BluetoothDevice)`) @013e |
| Característica de comando (escrita e notificação) | `0000AA01-D102-E111-9B23-00025B00A5C7` | `LeManager.COMMAND_CHARACTERISTIC`; `setupDevice` @014b, `LeChannel(AA01, WithResponse, AA01, Notification)` @01de |
| Canal de dados (papel de parede/foto; não usado aqui) | `0000AA02-…` | `setupDevice` @0158 |
| Escrita | com resposta | `g2.WithResponse` @01da |
| MTU pedido | 240 | `x1` (`requestMtu(240).await()`) |
| Tamanho do pedaço por escrita | `max(20, MTU − 30)`, ou seja 210 com MTU 240 | `x1.a()`; `w1.invokeSuspend` usa `CollectionsKt.chunked(bytes, x1.a())` |
| Espera depois de ligar notificações | 100 ms | `LeManager.setupDevice` (`DelayKt.delay(100L)`) |
| Novas tentativas de um comando | **0**: escreve uma vez e espera a resposta com `withTimeout` | `x1.a(LeChannel, byte[], long, LinkPackageMerge)` (não há laço) |
| Reconexão automática | ciclos sem fim: busca, confere os resultados a cada **1000 ms** e conecta ao achar o endereço vinculado; se falhar ou não achar, espera **1000 ms** e recomeça | `LeManager.startAutoConnectProcess` → `d0.invokeSuspend` @01d7 e @041d (`const-wide 0x3e8`) |

O programa no Linux não pode escolher o MTU (o BlueZ negocia sozinho). Ele usa o pedaço
calculado com o MTU pedido pelo original, 240. O tempo de uma busca (12 s) e o limite por
conexão (10 s) são **estimados**: o original controla isso pelo estado do scanner da Nordic e não
traz números próprios.

## 2. Busca e anúncio

| Regra | Valor | Função |
|---|---|---|
| Fabricante | `0x5951` (22865) | `LeScanner.VENDOR_ID` |
| Byte 0 dos dados | `0x53` (`'S'`, `QYS[2]`) | `LeScanner.matchesSearchRules`: `manufacturerSpecificData[0] != a[2]` |
| Nome | não pode ser vazio | `LeScanner.matchesSearchRules` (`StringsKt.isBlank`) |
| Endereço | `dados[2..8] XOR dados[1]`, no formato `%02X:`, exige ≥ 8 bytes | `LeScanner.a(byte[])` |
| Bateria no anúncio | depois do XOR: `[endereço 6][tipo u32 se sobram ≥ 11 bytes, senão u16][estojo][esquerdo][direito][imagem u32]` | `AdvDataKt.toAdvData` |

## 3. Quadro

`'Q'(81) 'Y'(89) 'S'(83) | código u16 LE | tamanho u16 LE | conteúdo embaralhado`
(`LeCommand.buildCommand`: `ByteBuffer.allocate(len + 7)`, LITTLE_ENDIAN).

O código da resposta é o código do pedido **| 0x8000**. Na junção (`LinkPackageMerge.collectAndMerge`):

- o primeiro pedaço traz o cabeçalho;
- se faltar conteúdo, os pedaços seguintes são só bytes, somados até completar o tamanho;
- códigos `>= 32768` são respostas; os outros são pedidos do fone.

## 4. Criptografia

- `EncryptionAlgorithm`: PLAINTEXT = 0, XOR = 1.
- `EncryptionModel.encrypt` e `decrypt` calculam `byte ^ (chave ?: 0)`. Um faz o caminho inverso
  do outro.
- O modelo começa em PLAINTEXT, sem chave (`EncryptionModel(…)` padrão em `LeManager.<clinit>`).

## 5. Troca de chave (código 0)

`KeyExchangeMessage.<init>` pega o endereço do aparelho, separa por `:` e converte de
hexadecimal, na ordem do texto. Esse aparelho é o do anúncio: `LeManager.a(DeviceWrapper)`
@0096–00a5 usa `ScanResult.getDevice()`.

Pedido de 18 bytes, montado em `KeyExchangeMessage.initCommand`:

- `nextBytes(6)`;
- `(mac[i] + aleatório[i]) & 0xFF`;
- `1`;
- `putInt(currentTimeMillis / 1000)`;
- `put(TimeZone.getOffset / 900000)`.

Resposta, lida em `KeyExchangeMessage.parsePayload`:

- 6 bytes aleatórios do fone e 6 de prova; a prova precisa ser `mac[i] + aleatório[i]`, senão o
  app acusa "校验失败";
- 1 byte de algoritmo e, se for XOR, 1 byte de chave.

## 6. Respostas

- O tempo de espera padrão é **5 s** (`BaseMessage.<init>`: `DurationKt.toDuration(5, SECONDS)`).
- O byte 0 é o `ErrorCode`: 0 recebido, 1 erro de parâmetro, 2 recusado, 3 sucesso, 4 falhou,
  5 tempo esgotado, 6 memória cheia, 7 entrou em atualização, 255 desconhecido.
- **0 ou 3 contam como sucesso.**

## 7. Comandos enviados (cada `initCommand` decompilado)

| O quê | Código | Conteúdo | Função |
|---|---|---|---|
| Equalizador | 16 | `{1, 1, eq.getValue()}` | `SetEqualizeMessage.initCommand` |
| Ruído | 16 | `{2, 1, anc.getValue()}` | `SetAncMessage.initCommand` |
| Música/jogo | 16 | `{4, 1, modo.ordinal()}` | `SetHeadphonesPlayModeMessage.initCommand` |
| Idioma | 16 | `put(0).put(2).putShort(ordinal + 1)` | `SetLanguageMessage.initCommand` |
| Tempo de tela | 16 | `put(14).put(4).putInt(segundos)`; **sempre acesa = −1** (`FF FF FF FF`) | `SetScreenHoldOnTimeMessage.initCommand`, `ALWAYS_ON = -1` |
| Nome | 3 | `{2, n} + UTF-8`; vazio ou **mais de 28 bytes é recusado** (não é cortado) | `SetDeviceNameMessage.<init>` / `initCommand` |
| Ação | 33 | `{ação.getCode()}` | `ControlActionMessage.initCommand` |
| Localizar | 33 | `{ação, 1, liga/desliga}` | `FindDeviceMessage.initCommand` |

Listas de valores:

- **EQ** (`EQ`): OFF 0, POP 1, JAZZ 2, ROCK 3, CLASSIC 4, COUNTRY 5, CUSTOM 255
  (`SyncPhotoCountdownMessage.MAX_SECONDS`).
- **Ruído** (`ANC`): OFF 0, OPEN 1, TRANSPARENT 2.
- **Modo** (`PlayMode`): MUSIC, GAME, enviados pela posição: 0 e 1.
- **Ações** (`ControlAction`): POWER_OFF 0, REBOOT 1, FACTORY_RESET 2, TEST_MODE 3, FIND_CASE 4,
  FIND_LEFT 5, FIND_RIGHT 6, FIND_PHONE 7, PHOTO_COUNTDOWN 10.
- **Idiomas** (`Language`): 184, enviados como posição + 1 (EN = 38, PT = 131).
- **Tempo de tela**, opções da tela original: 5, 10, 30, 60, 300 s e sempre acesa.

## 8. Mensagens do fone

O programa responde a cada pedido com `[0x00]` no código `| 0x8000` (`LeDataStore.a(int)`).

- **Código 1:** funcionalidades (`DeviceFeature.Companion.parseBitmap`). Primeiro byte `0xFF` =
  todas. Senão, a funcionalidade `v` existe se `(128 >>> (v % 8)) & bytes[v / 8]` não for zero.
- **Código 3:** informações (`LeDataStore.d`):
  - 1: id do produto;
  - 2: nome;
  - 3 e 4: plataforma (u16);
  - 5 e 6: números de série;
  - 7: endereço do fone;
  - 8 e 9: versões;
  - 10 a 13: textos de compilação e hardware;
  - 14: tamanho máximo do mostrador.
- **Código 16:** estado (`LeDataStore.e`), em `[tipo][tamanho][valor]`, que para se faltar byte:
  - tamanho 1:
    - 1 eq;
    - 2 ruído;
    - 3 volume (0..100);
    - 4 modo;
    - 5 brilho (1..100);
    - 6 nível de brilho;
    - 10, 11 e 12: bateria do esquerdo, do direito e do estojo (0..100);
    - 13 estilo do menu;
    - 15 pré-visualização de foto;
    - **240 bits de carga: o app original cria `HeadphonesState(b)` e descarta o resultado**,
      então não mostra carga nem "no estojo", e o programa também não;
  - tamanho 2: tipo 0 idioma (posição + 1);
  - tamanho 4: tipo 14 tempo de tela, `−1` = sempre acesa, senão limitado a 3..300.
- **Código 33**, tipo 7: o fone pede para tocar o celular (1 = tocar, 0 = parar).

## 9. Fora desta versão

Ficam de fora papel de parede, firmware, câmera remota (a imagem da câmera na tela do estojo; o disparador está na seção 12) e tradução. Eles dependem da nuvem ou da
conta, ou usam formatos que não foram lidos.

O equalizador personalizado envia só o preset 255. Os textos "graves" e "agudos" não são usados
em nenhum método de nenhum DEX (procurei os ids `0x7f13004e` e `0x7f130318`).

## 10. Observado na caixa real (26/12/2026, modo `--diagnostico`)

- **Anúncio da caixa "A9 Pro_BOX"** (`41:42:XX:XX:XX:XX`, endereço público):
  - flags `0x02`, sem "BR/EDR não suportado";
  - dados do fabricante `53 d5 …`, com chave `0xD5`;
  - o endereço decodificado é igual ao endereço BLE;
  - o tipo ocupa 4 bytes;
  - baterias no anúncio: estojo 1, esquerdo 100, direito 99.
- **Por que o programa não conectava:** com essas flags, o `Device1.Connect` do BlueZ tenta uma
  conexão **clássica**. O btmon mostrou `HCI Create Connection` → `Page Timeout`. Nesta máquina o
  BlueZ não oferece `PreferredBearer` nem `ConnectDevice` (o modo experimental está desligado).
- **Correção:** o programa abre o canal ATT direto, com um soquete L2CAP LE no CID 4, como o
  `gatttool -t public`. Os passos são:
  1. pede MTU de 240;
  2. acha o serviço AA00 e a característica AA01 (handle 0x0003, propriedades 0x18 = escrita e
     notificação);
  3. liga a notificação (0x2902);
  4. escreve com Write Request.

  Se essa conexão falhar, o programa ainda tenta pelo BlueZ (btleplug).
- **Troca de chave:** o fone aceitou o endereço BLE e escolheu texto puro (algoritmo 0).
- **Mensagens recebidas** logo depois da troca de chave, nesta ordem: código 1 (`5C 80 07 C0`),
  2, 3, 16, 32, 16 e 34. Os valores lidos:
  - funcionalidades: equalizador, ruído, modo, localizar fones, tempo de tela, idioma, desligar,
    reiniciar e restauração;
  - estado: idioma 38 (EN), EQ 1 (Pop), ruído 0, volume 31, modo 0, tempo de tela 30 s;
  - baterias: esquerdo 100, direito 97, estojo 10.
- **Código 32, tipo 0:** lista de 21 idiomas aceitos, 1 byte cada, com valor = posição + 1.
  **Tipo 1:** equalizadores aceitos, `00..05`. O programa mostra só esses.
- **Comando de teste:** `{1, 1, 1}` (EQ Pop), resposta código 0x8010 com estado 0 (recebido),
  aceito como sucesso.

## 11. Tela "Informações do dispositivo"

Fonte: `DeviceInfoKt.DeviceInfo` (JADX). A tela mostra 4 linhas, e cada uma usa o primeiro valor
que existir:

- **ID do produto:** `ProductInfo.pdClassCode` (nuvem), senão o tipo do anúncio em `%08X`
  (`DeviceWrapper.getDeviceType`: `padStart(toHexString(tipo), 8, '0').upperCase`).
- **Nome do produto:** `DeviceInfoModel.productName` (código 3, tipo 2), senão o nome do anúncio.
- **Número de série:** `ProductInfo.pdSubjectCode` (nuvem), senão o id da imagem do anúncio em
  `%08X` (`DeviceWrapper.getDialId`).
- **Endereço MAC do estojo:** endereço BLE do aparelho (`DeviceInfo.getAddress`).

A nuvem não é usada aqui. O programa põe no lugar dela o que o fone manda no código 3: id do
produto (tipo 1) e série (tipo 5).

Linhas a mais, que mostram dados que a caixa manda mas o original não exibe:

- versão do software (tipo 8);
- hardware (tipo 12);
- data de compilação (tipo 10).

Linhas sem dado ficam escondidas.

A caixa real **não manda** os tipos 1 (id), 2 (nome), 7 (endereço do fone) nem 9 (versão do
fone). No código 3 ela mandou: plataforma 256, série `0000XXXXXXXX`, versão 65545,
"Jun 13 2026 16:47:21", hardware "QYS91_V01_2_2509025" e mostrador máximo 512000.

## 12. Controles do menu do estojo (câmera, vídeo curto, assistente de voz)

Capturado em 26/12/2026 com `btmon` e `evtest` enquanto a pessoa usava o menu do estojo.

- **Não passam pelo BLE do app.** No app original, o tratador do código 33 (LeDataStore, JADX) só trata o tipo 7, "procurar celular". A tela de câmera do app (PhotoPreviewProtocolEngine) serve para mandar a imagem da câmera para a tela do estojo; não é o disparador.
- **Quem manda é o fone.** Ligado por Bluetooth clássico, o fone aparece no sistema como um dispositivo HID: teclado + caneta, com ABS_X/ABS_Y de 0 a 4095 e Bus=0005. Fica fora o canal "(AVRCP)".
- **Câmera.** Só dispara com volume + KEY_KEYBOARD no mesmo quadro; um segundo envio em menos de 1,5 s é ignorado (o estojo manda dois, a 0,69 s). Volume sozinho é repassado ao sistema pelo teclado virtual. Chega como relatório 3 `a1 03 e9 00…` + relatório 1 `a1 01 00 00 28…`. O Linux entrega KEY_VOLUMEDOWN (scan c00ea) + KEY_KEYBOARD. No celular, a tecla de volume dispara o app de câmera.
- **Vídeo curto.**
  - Relatório 2 da caneta: toque em X=2000/Y=1500.
  - Deslizar para cima: arrasto de Y=3000 para 2900, 2700, 2300 e 1000, com X fixo em 2000.
- **Assistente de voz.** Nenhum sinal chegou ao computador (sem HID, sem AVRCP, sem `AT+BVRA`).
  - O tráfego no canal 67/70 nesse intervalo era periódico (`AT+CCLK?` e OBEX MAP a cada ~10 s).
  - Hipótese: o fone só manda `AT+BVRA` quando o lado HFP anuncia reconhecimento de voz, e o HFP do computador não anuncia.
- **No programa (remote.rs).**
  - Lê esse dispositivo e o segura (EVIOCGRAB) enquanto a opção está ligada, para o volume não baixar e a caneta não clicar na tela.
  - Câmera: foto da primeira webcam física via ffmpeg.
  - Vídeo curto: teclas por um teclado virtual (/dev/uinput). Deslizar para cima = seta para baixo; para baixo = seta para cima; toque = espaço.
  - Assistente: tecla Super, se algum dia chegar KEY_VOICECOMMAND/KEY_ASSISTANT/KEY_SEARCH.
  - As ações no computador são escolha de projeto (`estimated`).
