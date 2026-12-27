#![allow(dead_code)]
//! Protocolo do fone, escrito a partir da folha MECHANICS.md.
//! Quadro: "QYS" + código (u16 LE) + tamanho (u16 LE) + conteúdo (embaralhado com XOR).

use std::time::{SystemTime, UNIX_EPOCH};

pub const SERVICE: &str = "0000aa00-d102-e111-9b23-00025b00a5c7";
pub const COMMAND_CHAR: &str = "0000aa01-d102-e111-9b23-00025b00a5c7";
pub const VENDOR_ID: u16 = 0x5951;
pub const SCAN_MAGIC: u8 = 0x53;
pub const HEADER: [u8; 3] = [0x51, 0x59, 0x53];
pub const RESPONSE_BIT: u16 = 0x8000;
pub const REPLY_TIMEOUT_MS: u64 = 5000;
pub const MAX_NAME_BYTES: usize = 28;
/// MTU pedido pelo app (x1.b requestMtu(240)); pedaço = max(20, MTU - 30) (x1.a()).
pub const REQUESTED_MTU: usize = 240;
pub fn chunk_size(mtu: usize) -> usize {
    20usize.max(mtu.saturating_sub(30))
}

pub const CODE_KEY_EXCHANGE: u16 = 0;
pub const CODE_FEATURES: u16 = 1;
pub const CODE_DEVICE_INFO: u16 = 3;
pub const CODE_RENAME: u16 = 3;
pub const CODE_SETTING: u16 = 16;
pub const CODE_SUPPORTED: u16 = 32;
pub const CODE_CONTROL: u16 = 33;
pub const CODE_WEATHER: u16 = 34;

// Tipos de ajuste (código 16)
pub const SET_LANGUAGE: u8 = 0;
pub const SET_EQ: u8 = 1;
pub const SET_ANC: u8 = 2;
pub const SET_PLAY_MODE: u8 = 4;
pub const SET_SCREEN_TIME: u8 = 14;
/// SetScreenHoldOnTimeMessage.ALWAYS_ON = -1 (enviado como u32 LE FF FF FF FF).
pub const SCREEN_ALWAYS_ON: u32 = 0xFFFF_FFFF;

// Ações (código 33)
pub const ACT_POWER_OFF: u8 = 0;
pub const ACT_REBOOT: u8 = 1;
pub const ACT_FACTORY_RESET: u8 = 2;
pub const ACT_FIND_CASE: u8 = 4;
pub const ACT_FIND_LEFT: u8 = 5;
pub const ACT_FIND_RIGHT: u8 = 6;
pub const ACT_FIND_PHONE: u8 = 7;
pub const ACT_PHOTO_COUNTDOWN: u8 = 10;

pub const EQ_PRESETS: [(u8, &str); 7] = [
    (0, "Padrão"),
    (1, "Pop"),
    (2, "Jazz"),
    (3, "Rock"),
    (4, "Clássico"),
    (5, "Country"),
    (255, "Personalizado"),
];
pub const ANC_MODES: [(u8, &str); 3] = [(1, "Cancelamento de ruído"), (2, "Transparência"), (0, "Desligado")];
pub const PLAY_MODES: [(u8, &str); 2] = [(0, "Música"), (1, "Jogo")];
pub const SCREEN_TIMES: [(u32, &str); 6] =
    [(5, "5 s"), (10, "10 s"), (30, "30 s"), (60, "1 min"), (300, "5 min"), (SCREEN_ALWAYS_ON, "Sempre acesa")];

pub fn status_text(code: u8) -> &'static str {
    match code {
        0 => "recebido",
        1 => "erro de parâmetro",
        2 => "recusado",
        3 => "sucesso",
        4 => "falhou",
        5 => "tempo esgotado",
        6 => "memória cheia",
        7 => "entrou em atualização",
        _ => "desconhecido",
    }
}

/// RECEIVED (0) ou SUCCESS (3) contam como sucesso.
pub fn status_ok(code: u8) -> bool {
    code == 0 || code == 3
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Cipher {
    pub key: Option<u8>,
}

impl Cipher {
    pub fn apply(&self, data: &[u8]) -> Vec<u8> {
        match self.key {
            Some(k) => data.iter().map(|b| b ^ k).collect(),
            None => data.to_vec(),
        }
    }
}

pub fn frame(code: u16, payload: &[u8], cipher: Cipher) -> Vec<u8> {
    let mut out = Vec::with_capacity(payload.len() + 7);
    out.extend_from_slice(&HEADER);
    out.extend_from_slice(&code.to_le_bytes());
    out.extend_from_slice(&(payload.len() as u16).to_le_bytes());
    out.extend_from_slice(&cipher.apply(payload));
    out
}

/// Junta notificações: a primeira traz o cabeçalho, as seguintes só bytes.
#[derive(Default)]
pub struct Merger {
    code: u16,
    want: usize,
    buf: Vec<u8>,
    active: bool,
}

impl Merger {
    /// Devolve (código, conteúdo ainda embaralhado) quando um quadro fica completo.
    /// Esquece um quadro incompleto (o fone parou no meio).
    pub fn reset(&mut self) {
        self.active = false;
        self.buf.clear();
    }

    pub fn push(&mut self, data: &[u8]) -> Option<(u16, Vec<u8>)> {
        // Um novo cabeçalho "QYS" recomeça o quadro (MessageReceiver responde 0xFF ao
        // incompleto e passa ao novo); sem cabeçalho, é continuação (LinkPackageMerge).
        if data.len() >= 7 && data[0..3] == HEADER {
            self.code = u16::from_le_bytes([data[3], data[4]]);
            self.want = u16::from_le_bytes([data[5], data[6]]) as usize;
            self.buf = data[7..].to_vec();
            self.active = true;
        } else if self.active {
            self.buf.extend_from_slice(data);
        } else {
            return None;
        }
        if self.buf.len() >= self.want {
            self.buf.truncate(self.want);
            self.active = false;
            return Some((self.code, std::mem::take(&mut self.buf)));
        }
        None
    }
}

pub fn parse_mac(s: &str) -> Option<[u8; 6]> {
    let parts: Vec<u8> = s.split(':').filter_map(|p| u8::from_str_radix(p.trim(), 16).ok()).collect();
    if parts.len() == 6 {
        let mut m = [0u8; 6];
        m.copy_from_slice(&parts);
        Some(m)
    } else {
        None
    }
}

pub fn mac_text(m: &[u8]) -> String {
    m.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(":")
}

/// Bateria no anúncio (AdvDataKt.toAdvData): depois de desembaralhar com a chave,
/// [endereço 6][tipo: u32 se sobram >= 11 bytes, senão u16][estojo][esquerdo][direito][imagem u32].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AdvBattery {
    pub case: Option<u8>,
    pub left: Option<u8>,
    pub right: Option<u8>,
    /// Tipo do aparelho; a tela original mostra como "ID do produto" (DeviceWrapper.getDeviceType: %08X).
    pub kind: u32,
    /// Id da imagem/mostrador; a tela original mostra como "número de série" (DeviceWrapper.getDialId: %08X).
    pub image: u32,
}

fn pct(b: u8) -> Option<u8> {
    if b <= 100 { Some(b) } else { None }
}

pub fn decode_adv(mfr: &[u8]) -> Option<AdvBattery> {
    if mfr.len() < 2 {
        return None;
    }
    let key = mfr[1];
    let plain: Vec<u8> = mfr[2..].iter().map(|b| b ^ key).collect();
    let rest = plain.get(6..)?;
    let type_len = if rest.len() >= 11 { 4 } else { 2 };
    // tipo + 3 baterias + id da imagem (u32) precisam caber, como no original
    if rest.len() < type_len + 3 + 4 {
        return None;
    }
    let mut kind = 0u32;
    for (i, x) in rest[..type_len].iter().enumerate() {
        kind |= (*x as u32) << (8 * i);
    }
    let b = &rest[type_len..type_len + 3];
    let img = &rest[type_len + 3..type_len + 7];
    let image = u32::from_le_bytes([img[0], img[1], img[2], img[3]]);
    Some(AdvBattery { case: pct(b[0]), left: pct(b[1]), right: pct(b[2]), kind, image })
}

/// Dados do fabricante 0x5951: [0x53, chave, endereço XOR chave (6 bytes), ...]
pub fn decode_scan(mfr: &[u8]) -> Option<String> {
    if mfr.len() < 8 || mfr[0] != SCAN_MAGIC {
        return None;
    }
    let key = mfr[1];
    let mac: Vec<u8> = mfr[2..8].iter().map(|b| b ^ key).collect();
    Some(mac_text(&mac))
}

fn random_bytes() -> [u8; 6] {
    let mut x = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(1)
        ^ (std::process::id() as u64).rotate_left(32)
        ^ 0x9E37_79B9_7F4A_7C15;
    let mut s = [0u8; 6];
    for b in s.iter_mut() {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        *b = (x >> 24) as u8;
    }
    s
}

/// Pedido de troca de chave (18 bytes).
pub fn key_exchange(mac: [u8; 6]) -> Vec<u8> {
    let nonce = random_bytes();
    let mut p = Vec::with_capacity(18);
    p.extend_from_slice(&nonce);
    for i in 0..6 {
        p.push(nonce[i].wrapping_add(mac[i]));
    }
    p.push(1); // pede XOR
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as u32).unwrap_or(0);
    p.extend_from_slice(&secs.to_le_bytes());
    let offset_secs = chrono::Local::now().offset().local_minus_utc();
    p.push(((offset_secs * 1000) / 900_000) as i8 as u8);
    p
}

/// Resposta da troca de chave: confere a prova e devolve a cifra combinada.
pub fn key_exchange_reply(payload: &[u8], mac: [u8; 6]) -> Result<Cipher, String> {
    if payload.len() < 13 {
        return Err("resposta curta demais".into());
    }
    for i in 0..6 {
        if payload[6 + i] != payload[i].wrapping_add(mac[i]) {
            return Err("a prova do fone não confere".into());
        }
    }
    if payload[12] == 1 {
        Ok(Cipher { key: Some(*payload.get(13).unwrap_or(&0)) })
    } else {
        Ok(Cipher { key: None })
    }
}

pub fn set_u8(kind: u8, v: u8) -> Vec<u8> {
    vec![kind, 1, v]
}
pub fn set_language(value: u16) -> Vec<u8> {
    let b = value.to_le_bytes();
    vec![SET_LANGUAGE, 2, b[0], b[1]]
}
pub fn set_screen_time(secs: u32) -> Vec<u8> {
    let mut v = vec![SET_SCREEN_TIME, 4];
    v.extend_from_slice(&secs.to_le_bytes());
    v
}
/// SetDeviceNameMessage: nome vazio ou com mais de 28 bytes é recusado (não é cortado).
pub fn rename(name: &str) -> Result<Vec<u8>, String> {
    let bytes = name.as_bytes();
    if bytes.is_empty() {
        return Err("o nome não pode ficar vazio".into());
    }
    if bytes.len() > MAX_NAME_BYTES {
        return Err(format!("o nome pode ter no máximo {MAX_NAME_BYTES} bytes (tem {})", bytes.len()));
    }
    let mut v = vec![2, bytes.len() as u8];
    v.extend_from_slice(bytes);
    Ok(v)
}
pub fn find(target: u8, on: bool) -> Vec<u8> {
    vec![target, 1, on as u8]
}

/// Lista [tipo][tamanho][valor].
pub fn tlv(payload: &[u8]) -> Vec<(u8, &[u8])> {
    let mut out = Vec::new();
    let mut i = 0;
    while i + 2 <= payload.len() {
        let t = payload[i];
        let n = payload[i + 1] as usize;
        if i + 2 + n > payload.len() {
            break;
        }
        out.push((t, &payload[i + 2..i + 2 + n]));
        i += 2 + n;
    }
    out
}

fn le_u32(v: &[u8]) -> u32 {
    let mut b = [0u8; 4];
    for (i, x) in v.iter().take(4).enumerate() {
        b[i] = *x;
    }
    u32::from_le_bytes(b)
}

#[derive(Clone, Debug, Default)]
pub struct State {
    pub language: Option<u16>,
    pub eq: Option<u8>,
    pub anc: Option<u8>,
    pub volume: Option<u8>,
    pub play_mode: Option<u8>,
    pub left: Option<u8>,
    pub right: Option<u8>,
    pub case: Option<u8>,
    pub screen_time: Option<u32>,
    pub bits: Option<u8>,
}

impl State {
    pub fn merge(&mut self, payload: &[u8]) {
        for (t, v) in tlv(payload) {
            match (v.len(), t) {
                (2, 0) => self.language = Some(u16::from_le_bytes([v[0], v[1]])),
                (1, 1) => self.eq = Some(v[0]),
                (1, 2) => self.anc = Some(v[0]),
                (1, 3) => self.volume = Some(v[0].min(100)),
                (1, 4) => self.play_mode = Some(v[0]),
                (1, 10) => self.left = Some(v[0].min(100)),
                (1, 11) => self.right = Some(v[0].min(100)),
                (1, 12) => self.case = Some(v[0].min(100)),
                (4, 14) => {
                    // LeDataStore.e: -1 = sempre acesa; senão limitado a 3..300 s
                    let t = le_u32(v) as i32;
                    self.screen_time = Some(if t == -1 { SCREEN_ALWAYS_ON } else { t.clamp(3, 300) as u32 });
                }
                (1, 240) => self.bits = Some(v[0]),
                _ => {}
            }
        }
    }
    pub fn bit(&self, mask: u8) -> bool {
        self.bits.map(|b| b & mask != 0).unwrap_or(false)
    }
}

pub const BIT_LEFT_IN_CASE: u8 = 0x80;
pub const BIT_RIGHT_IN_CASE: u8 = 0x40;
pub const BIT_LEFT_CHARGING: u8 = 0x20;
pub const BIT_RIGHT_CHARGING: u8 = 0x10;
pub const BIT_CASE_CHARGING: u8 = 0x08;
pub const BIT_LEFT_FULL: u8 = 0x04;
pub const BIT_RIGHT_FULL: u8 = 0x02;
pub const BIT_CASE_FULL: u8 = 0x01;

#[derive(Clone, Debug, Default)]
pub struct Info {
    pub product_id: Option<u32>,
    pub product_name: Option<String>,
    pub serial: Option<String>,
    pub earphone_mac: Option<String>,
    pub case_version: Option<u32>,
    pub earphone_version: Option<u32>,
    pub hardware: Option<String>,
    pub platform: Option<u16>,
    pub compile_time: Option<String>,
}

fn text(v: &[u8]) -> String {
    String::from_utf8_lossy(v).trim_end_matches('\0').trim().to_string()
}

impl Info {
    pub fn merge(&mut self, payload: &[u8]) {
        for (t, v) in tlv(payload) {
            match t {
                1 if v.len() >= 4 => self.product_id = Some(le_u32(v)),
                2 => self.product_name = Some(text(v)),
                5 => self.serial = Some(v.iter().map(|b| format!("{b:02X}")).collect()),
                7 => self.earphone_mac = Some(mac_text(v)),
                8 => self.case_version = Some(le_u32(v)),
                9 => self.earphone_version = Some(le_u32(v)),
                3 if v.len() >= 2 => self.platform = Some(u16::from_le_bytes([v[0], v[1]])),
                10 => self.compile_time = Some(text(v)),
                12 => self.hardware = Some(text(v)),
                _ => {}
            }
        }
    }
}

/// Funcionalidades declaradas (código 1). Bit mais alto primeiro; 0xFF = todas.
pub fn features(payload: &[u8]) -> Vec<bool> {
    let mut out = vec![false; 28];
    if payload.first() == Some(&0xFF) {
        return vec![true; 28];
    }
    for (v, slot) in out.iter_mut().enumerate().skip(1) {
        if let Some(b) = payload.get(v / 8) {
            *slot = b & (0x80 >> (v % 8)) != 0;
        }
    }
    out
}

pub const F_EQUALIZER: usize = 1;
pub const F_CUSTOM_EQ: usize = 2;
pub const F_NOISE: usize = 3;
pub const F_MODE: usize = 4;
pub const F_FIND_BUDS: usize = 8;
pub const F_FIND_CASE: usize = 9;
pub const F_DEVICE_NAME: usize = 20;
pub const F_SCREEN_TIME: usize = 21;
pub const F_LANGUAGE: usize = 22;
pub const F_POWER_OFF: usize = 23;
pub const F_REBOOT: usize = 24;
pub const F_FACTORY_RESET: usize = 25;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn frame_layout() {
        let f = frame(16, &[1, 1, 3], Cipher { key: Some(0x0F) });
        assert_eq!(f, vec![0x51, 0x59, 0x53, 16, 0, 3, 0, 1 ^ 0x0F, 1 ^ 0x0F, 3 ^ 0x0F]);
    }
    #[test]
    fn merge_fragments() {
        let mut m = Merger::default();
        assert!(m.push(&[0x51, 0x59, 0x53, 0x10, 0x80, 3, 0, 9]).is_none());
        let (c, p) = m.push(&[8, 7, 6]).unwrap();
        assert_eq!(c, 0x8010);
        assert_eq!(p, vec![9, 8, 7]);
    }
    #[test]
    fn scan_decode() {
        assert_eq!(decode_scan(&[0x53, 0x11, 0x11 ^ 0xAA, 0x11, 0x11, 0x11, 0x11, 0x11 ^ 0xFF]).unwrap(), "AA:00:00:00:00:FF");
    }
    #[test]
    fn handshake_roundtrip() {
        let mac = [1, 2, 3, 4, 5, 6];
        let req = key_exchange(mac);
        assert_eq!(req.len(), 18);
        let mut reply = req[0..12].to_vec();
        reply.extend_from_slice(&[1, 0x5A]);
        assert_eq!(key_exchange_reply(&reply, mac).unwrap().key, Some(0x5A));
    }
    #[test]
    fn adv_battery() {
        // chave 0x10; endereço 6 bytes; tipo u16 (sobram 9 < 11); estojo 80, esq. 55, dir. 60; imagem u32
        let plain = [1, 2, 3, 4, 5, 6, 0x34, 0x12, 80, 55, 60, 0, 0, 0, 0];
        let mut mfr = vec![0x53, 0x10];
        mfr.extend(plain.iter().map(|b| b ^ 0x10));
        assert_eq!(decode_adv(&mfr).unwrap(), AdvBattery { case: Some(80), left: Some(55), right: Some(60), kind: 0x1234, image: 0 });
    }
    #[test]
    fn always_on_and_name() {
        assert_eq!(set_screen_time(SCREEN_ALWAYS_ON), vec![14, 4, 0xFF, 0xFF, 0xFF, 0xFF]);
        assert!(rename(&"a".repeat(29)).is_err());
        assert_eq!(rename("Ab").unwrap(), vec![2, 2, b'A', b'b']);
        assert_eq!(chunk_size(REQUESTED_MTU), 210);
    }
    #[test]
    fn real_case_info_and_adv() {
        // Formato recebido da caixa real (26/12/2026). Endereço, série e id da imagem foram
        // trocados por valores fictícios; o resto (tipo, baterias, firmware) é o original.
        let info: Vec<u8> = vec![3, 2, 0, 1, 5, 6, 0, 0, 0x12, 0x34, 0x56, 0x78, 8, 4, 9, 0, 1, 0, 10, 20, 74, 117, 110, 32, 49, 51, 32, 50, 48, 50, 54, 32, 49, 54, 58, 52, 55, 58, 50, 49, 12, 19, 81, 89, 83, 57, 49, 95, 86, 48, 49, 95, 50, 95, 50, 53, 48, 57, 48, 50, 53, 14, 4, 0, 0xD0, 7, 0];
        let mut i = Info::default();
        i.merge(&info);
        assert_eq!(i.serial.as_deref(), Some("000012345678"));
        assert_eq!(i.compile_time.as_deref(), Some("Jun 13 2026 16:47:21"));
        assert_eq!(i.hardware.as_deref(), Some("QYS91_V01_2_2509025"));
        assert_eq!(i.platform, Some(256));
        let mfr = [0x53, 0xd5, 0x94, 0x97, 0xd4, 0xd7, 0xd6, 0xd1, 0xe4, 0x0c, 0x0d, 0x47, 0xd4, 0xb1, 0xb6, 0x01, 0x16, 0x67, 0x74];
        let a = decode_adv(&mfr).unwrap();
        assert_eq!(format!("{:08X}", a.kind), "92D8D931");
        assert_eq!(format!("{:08X}", a.image), "A1B2C3D4");
        assert_eq!(decode_scan(&mfr).unwrap(), "41:42:01:02:03:04");
    }
    #[test]
    fn feature_bits() {
        let f = features(&[0b0111_0000, 0b1000_0000]);
        assert!(f[1] && f[2] && f[3] && !f[4] && f[8]);
    }
}
