//! Controles do menu do estojo (Câmera, Vídeo curto, Assistente de voz).
//!
//! Essas opções NÃO passam pelo canal BLE do app original (o tratador do código 33 só
//! conhece o tipo 7, "procurar celular"). Capturado em 26/12/2026 com btmon + evtest:
//! o próprio fone, ligado por Bluetooth clássico, se apresenta ao sistema como um
//! dispositivo HID (teclado + caneta/tela de toque) e manda:
//!   * Câmera      → relatório 3 `a1 03 e9 00…` + relatório 1 `a1 01 00 00 28…`,
//!                   que o Linux entrega como KEY_VOLUMEDOWN (scan c00ea) + KEY_KEYBOARD.
//!                   No celular, a tecla de volume é o disparador do app de câmera.
//!   * Vídeo curto → relatório 2 da caneta: toque em X=2000/Y=1500 (toque simples) ou
//!                   arrasto de Y=3000 até Y=1000 em X=2000 (deslizar para cima).
//!                   No celular isso é um toque/deslize na tela do app de vídeos.
//!   * Assistente  → nada chegou ao computador (nem HID, nem AVRCP, nem AT+BVRA).
//!
//! Aqui o programa lê esse dispositivo, segura os eventos para o sistema não agir sozinho
//! (o "volume -" baixaria o som e a caneta clicaria no meio da tela) e faz o equivalente
//! no computador: foto pela webcam e teclas de vídeo (↓ próximo, ↑ anterior, espaço pausa).
#![allow(dead_code)]

use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::time::Duration;

pub const EV_SYN: u16 = 0;
pub const EV_KEY: u16 = 1;
pub const EV_ABS: u16 = 3;
pub const SYN_REPORT: u16 = 0;
pub const ABS_X: u16 = 0;
pub const ABS_Y: u16 = 1;
pub const KEY_VOLUMEDOWN: u16 = 114;
pub const KEY_VOLUMEUP: u16 = 115;
pub const KEY_SEARCH: u16 = 217;
pub const KEY_VOICECOMMAND: u16 = 582;
pub const KEY_ASSISTANT: u16 = 583;
pub const BTN_TOUCH: u16 = 330;
pub const KEY_KEYBOARD: u16 = 374;
/// Dois disparos seguidos dentro deste tempo contam como um só (o estojo manda 2 a 0,69 s).
pub const SHUTTER_GAP_S: f64 = 1.5;

/// Distância mínima (escala 0..4095 da caneta) para contar como deslize.
/// Estimado: o deslize capturado anda 2000; o toque, 0.
pub const SWIPE_MIN: i32 = 400;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Gesture {
    Shutter,
    /// Tecla de volume sozinha (sem o par da câmera): repassada ao sistema.
    Volume(u16),
    SwipeUp,
    SwipeDown,
    SwipeLeft,
    SwipeRight,
    Tap,
    Assistant,
}

impl Gesture {
    pub fn label(self) -> &'static str {
        match self {
            Gesture::Shutter => "Câmera: disparar foto",
            Gesture::Volume(_) => "Volume",
            Gesture::SwipeUp => "Vídeo curto: deslizar para cima",
            Gesture::SwipeDown => "Vídeo curto: deslizar para baixo",
            Gesture::SwipeLeft => "Vídeo curto: deslizar para a esquerda",
            Gesture::SwipeRight => "Vídeo curto: deslizar para a direita",
            Gesture::Tap => "Vídeo curto: toque",
            Gesture::Assistant => "Assistente de voz",
        }
    }
    /// Tecla enviada ao programa em foco no computador (escolha de projeto, estimada).
    pub fn key(self) -> Option<(u16, &'static str)> {
        match self {
            Gesture::SwipeUp => Some((KEY_DOWN, "seta para baixo (próximo vídeo)")),
            Gesture::SwipeDown => Some((KEY_UP, "seta para cima (vídeo anterior)")),
            Gesture::SwipeLeft => Some((KEY_RIGHT, "seta para a direita")),
            Gesture::SwipeRight => Some((KEY_LEFT, "seta para a esquerda")),
            Gesture::Tap => Some((KEY_SPACE, "espaço (pausar/continuar)")),
            Gesture::Assistant => Some((KEY_LEFTMETA, "tecla Super (busca do sistema)")),
            Gesture::Volume(k) => Some((k, "tecla de volume")),
            Gesture::Shutter => None,
        }
    }
}

pub const KEY_SPACE: u16 = 57;
pub const KEY_UP: u16 = 103;
pub const KEY_LEFT: u16 = 105;
pub const KEY_RIGHT: u16 = 106;
pub const KEY_DOWN: u16 = 108;
pub const KEY_LEFTMETA: u16 = 125;

/// Transforma a sequência de eventos do dispositivo do fone em gestos.
#[derive(Default)]
pub struct Classifier {
    cur: (i32, i32),
    start: (i32, i32),
    touching: bool,
    fresh: bool,
    /// Teclas apertadas no quadro atual (até o SYN_REPORT).
    vol: Option<u16>,
    kbd: bool,
    last_shutter: Option<f64>,
}

impl Classifier {
    /// `t` é o horário do evento em segundos.
    pub fn feed(&mut self, t: f64, typ: u16, code: u16, value: i32) -> Option<Gesture> {
        match (typ, code) {
            (EV_KEY, KEY_VOLUMEDOWN | KEY_VOLUMEUP) => {
                if value == 1 {
                    self.vol = Some(code);
                }
                None
            }
            (EV_KEY, KEY_KEYBOARD) => {
                if value == 1 {
                    self.kbd = true;
                }
                None
            }
            (EV_KEY, KEY_VOICECOMMAND | KEY_ASSISTANT | KEY_SEARCH) if value == 1 => Some(Gesture::Assistant),
            (EV_KEY, BTN_TOUCH) => {
                if value == 1 {
                    self.touching = true;
                    self.fresh = true;
                    self.start = self.cur;
                    None
                } else if self.touching {
                    self.touching = false;
                    Some(classify(self.start, self.cur))
                } else {
                    None
                }
            }
            (EV_ABS, ABS_X | ABS_Y) => {
                if code == ABS_X {
                    self.cur.0 = value;
                } else {
                    self.cur.1 = value;
                }
                // Os valores que chegam junto com o "encostou" são o ponto de partida.
                if self.fresh {
                    self.start = self.cur;
                }
                None
            }
            (EV_SYN, SYN_REPORT) => {
                self.fresh = false;
                let (vol, kbd) = (self.vol.take(), std::mem::take(&mut self.kbd));
                match vol {
                    // Assinatura da câmera: volume + KEY_KEYBOARD no mesmo quadro.
                    Some(_) if kbd => {
                        if self.last_shutter.is_some_and(|l| t - l < SHUTTER_GAP_S) {
                            return None;
                        }
                        self.last_shutter = Some(t);
                        Some(Gesture::Shutter)
                    }
                    Some(k) => Some(Gesture::Volume(k)),
                    None => None,
                }
            }
            _ => None,
        }
    }
}

pub fn classify(a: (i32, i32), b: (i32, i32)) -> Gesture {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    if dx.abs().max(dy.abs()) < SWIPE_MIN {
        Gesture::Tap
    } else if dy.abs() >= dx.abs() {
        if dy < 0 { Gesture::SwipeUp } else { Gesture::SwipeDown }
    } else if dx < 0 {
        Gesture::SwipeLeft
    } else {
        Gesture::SwipeRight
    }
}

fn bit(map: &str, n: usize) -> bool {
    // Bitmaps de /proc/bus/input/devices: palavras hex, a última é a menos significativa.
    let words: Vec<&str> = map.split_whitespace().collect();
    let per = 64;
    let idx = n / per;
    if idx >= words.len() {
        return false;
    }
    let w = words[words.len() - 1 - idx];
    u64::from_str_radix(w, 16).map(|v| v >> (n % per) & 1 == 1).unwrap_or(false)
}

/// Procura o dispositivo de entrada do fone: Bluetooth (Bus=0005), com caneta (ABS_X/ABS_Y,
/// BTN_TOUCH) e tecla de volume. O canal "(AVRCP)" é outro dispositivo e fica de fora.
pub fn find_device(text: &str) -> Option<(String, String)> {
    for block in text.split("\n\n") {
        let mut bus = false;
        let (mut name, mut ev, mut abs, mut key) = (String::new(), None, "", "");
        for l in block.lines() {
            if l.starts_with("I:") && l.contains("Bus=0005") {
                bus = true;
            } else if let Some(n) = l.strip_prefix("N: Name=") {
                name = n.trim_matches('"').to_string();
            } else if let Some(h) = l.strip_prefix("H: Handlers=") {
                ev = h.split_whitespace().find(|x| x.starts_with("event")).map(str::to_string);
            } else if let Some(a) = l.strip_prefix("B: ABS=") {
                abs = a;
            } else if let Some(k) = l.strip_prefix("B: KEY=") {
                key = k;
            }
        }
        if bus
            && !name.ends_with("(AVRCP)")
            && bit(abs, ABS_X as usize)
            && bit(abs, ABS_Y as usize)
            && bit(key, BTN_TOUCH as usize)
            && bit(key, KEY_VOLUMEDOWN as usize)
        {
            if let Some(ev) = ev {
                return Some((name, format!("/dev/input/{ev}")));
            }
        }
    }
    None
}

// ---- teclado virtual (/dev/uinput) ----

const UI_SET_EVBIT: libc::c_ulong = 0x4004_5564;
const UI_SET_KEYBIT: libc::c_ulong = 0x4004_5565;
const UI_DEV_SETUP: libc::c_ulong = 0x405c_5503;
const UI_DEV_CREATE: libc::c_ulong = 0x5501;
const UI_DEV_DESTROY: libc::c_ulong = 0x5502;
const EVIOCGRAB: libc::c_ulong = 0x4004_4590;

#[repr(C)]
struct UinputSetup {
    bustype: u16,
    vendor: u16,
    product: u16,
    version: u16,
    name: [u8; 80],
    ff_effects_max: u32,
}

fn event_bytes(typ: u16, code: u16, value: i32) -> [u8; 24] {
    let mut b = [0u8; 24];
    b[16..18].copy_from_slice(&typ.to_ne_bytes());
    b[18..20].copy_from_slice(&code.to_ne_bytes());
    b[20..24].copy_from_slice(&value.to_ne_bytes());
    b
}

pub struct Keyboard {
    f: File,
}

impl Keyboard {
    pub fn open() -> Result<Keyboard, String> {
        let f = std::fs::OpenOptions::new().write(true).open("/dev/uinput").map_err(|e| format!("teclado virtual indisponível ({e})"))?;
        let fd = f.as_raw_fd();
        unsafe {
            if libc::ioctl(fd, UI_SET_EVBIT, EV_KEY as libc::c_int) < 0 {
                return Err("teclado virtual recusado".into());
            }
            for k in [KEY_SPACE, KEY_UP, KEY_DOWN, KEY_LEFT, KEY_RIGHT, KEY_LEFTMETA, KEY_VOLUMEDOWN, KEY_VOLUMEUP] {
                libc::ioctl(fd, UI_SET_KEYBIT, k as libc::c_int);
            }
            let mut s = UinputSetup { bustype: 0x06, vendor: 0x1209, product: 0x0001, version: 1, name: [0; 80], ff_effects_max: 0 };
            let n = b"Controle do Fone - teclas";
            s.name[..n.len()].copy_from_slice(n);
            if libc::ioctl(fd, UI_DEV_SETUP, &s as *const UinputSetup) < 0 || libc::ioctl(fd, UI_DEV_CREATE) < 0 {
                return Err("não foi possível criar o teclado virtual".into());
            }
        }
        Ok(Keyboard { f })
    }

    pub fn tap(&mut self, key: u16) -> std::io::Result<()> {
        for v in [1, 0] {
            self.f.write_all(&event_bytes(EV_KEY, key, v))?;
            self.f.write_all(&event_bytes(EV_SYN, SYN_REPORT, 0))?;
        }
        Ok(())
    }
}

impl Drop for Keyboard {
    fn drop(&mut self) {
        unsafe {
            libc::ioctl(self.f.as_raw_fd(), UI_DEV_DESTROY);
        }
    }
}

// ---- foto pela webcam ----

/// Primeira câmera física (as virtuais, como OBS/loopback, ficam em /devices/virtual).
pub fn webcam() -> Option<String> {
    let mut list: Vec<(u32, String)> = std::fs::read_dir("/sys/class/video4linux")
        .ok()?
        .flatten()
        .filter_map(|e| {
            let n = e.file_name().to_string_lossy().to_string();
            let num: u32 = n.strip_prefix("video")?.parse().ok()?;
            let real = std::fs::canonicalize(e.path()).ok()?;
            if real.to_string_lossy().contains("/virtual/") {
                return None;
            }
            let idx = std::fs::read_to_string(e.path().join("index")).unwrap_or_default();
            (idx.trim() == "0").then_some((num, format!("/dev/{n}")))
        })
        .collect();
    list.sort();
    list.into_iter().next().map(|x| x.1)
}

pub fn photo_dir() -> std::path::PathBuf {
    let out = std::process::Command::new("xdg-user-dir").arg("PICTURES").output().ok();
    if let Some(o) = out.filter(|o| o.status.success()) {
        let s = String::from_utf8_lossy(&o.stdout).trim().to_string();
        if !s.is_empty() {
            return s.into();
        }
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
    std::path::Path::new(&home).join("Imagens")
}

pub fn take_photo() -> Result<String, String> {
    let cam = webcam().ok_or("nenhuma webcam encontrada")?;
    let dir = photo_dir();
    let _ = std::fs::create_dir_all(&dir);
    let file = dir.join(format!("foto-fone-{}.jpg", chrono::Local::now().format("%Y%m%d-%H%M%S")));
    let out = std::process::Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-f", "v4l2", "-i", &cam, "-ss", "0.6", "-frames:v", "1", "-y"])
        .arg(&file)
        .output()
        .map_err(|e| format!("ffmpeg não encontrado ({e})"))?;
    if out.status.success() && file.exists() {
        Ok(file.to_string_lossy().to_string())
    } else {
        let err = String::from_utf8_lossy(&out.stderr);
        Err(format!("a webcam não respondeu: {}", err.lines().last().unwrap_or("erro desconhecido")))
    }
}

// ---- leitor em segundo plano ----

pub enum Note {
    Device(Option<String>),
    Did { gesture: Gesture, result: Result<String, String> },
}

pub struct Remote {
    pub enabled: Arc<AtomicBool>,
}

impl Remote {
    pub fn start(tx: Sender<Note>, repaint: impl Fn() + Send + 'static) -> Remote {
        let enabled = Arc::new(AtomicBool::new(true));
        let en = enabled.clone();
        std::thread::spawn(move || run(tx, en, repaint));
        Remote { enabled }
    }
}

fn run(tx: Sender<Note>, enabled: Arc<AtomicBool>, repaint: impl Fn() + Send + 'static) {
    let mut kb: Option<Keyboard> = None;
    let mut kb_err: Option<String> = None;
    let mut last_dev: Option<Option<String>> = None;
    loop {
        let found = std::fs::read_to_string("/proc/bus/input/devices").ok().and_then(|t| find_device(&t));
        let name = found.as_ref().map(|f| f.0.clone());
        if last_dev.as_ref() != Some(&name) {
            last_dev = Some(name.clone());
            let _ = tx.send(Note::Device(name));
            repaint();
        }
        let Some((_, path)) = found else {
            std::thread::sleep(Duration::from_secs(2));
            continue;
        };
        let Ok(mut f) = File::open(&path) else {
            std::thread::sleep(Duration::from_secs(2));
            continue;
        };
        let fd = f.as_raw_fd();
        let mut grabbed = false;
        let mut cls = Classifier::default();
        let mut buf = [0u8; 24 * 32];
        loop {
            let want = enabled.load(Ordering::Relaxed);
            if want != grabbed {
                // Segura o dispositivo só enquanto a função está ligada.
                let ok = unsafe { libc::ioctl(fd, EVIOCGRAB, want as libc::c_int) } == 0;
                grabbed = if ok { want } else { false };
                if !want {
                    grabbed = false;
                }
            }
            let mut pfd = libc::pollfd { fd, events: libc::POLLIN, revents: 0 };
            let r = unsafe { libc::poll(&mut pfd, 1, 500) };
            if r < 0 || pfd.revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL) != 0 {
                break;
            }
            if r == 0 {
                continue;
            }
            let n = match f.read(&mut buf) {
                Ok(n) if n > 0 => n,
                _ => break,
            };
            for ev in buf[..n].chunks_exact(24) {
                let sec = i64::from_ne_bytes(ev[0..8].try_into().unwrap()) as f64;
                let usec = i64::from_ne_bytes(ev[8..16].try_into().unwrap()) as f64;
                let typ = u16::from_ne_bytes([ev[16], ev[17]]);
                let code = u16::from_ne_bytes([ev[18], ev[19]]);
                let value = i32::from_ne_bytes([ev[20], ev[21], ev[22], ev[23]]);
                let Some(g) = cls.feed(sec + usec / 1e6, typ, code, value) else { continue };
                if !enabled.load(Ordering::Relaxed) {
                    continue;
                }
                act(g, &tx, &mut kb, &mut kb_err, &repaint);
            }
        }
        // Dispositivo sumiu (fone desligado ou desconectado): procura de novo.
        std::thread::sleep(Duration::from_secs(1));
    }
}

fn act(g: Gesture, tx: &Sender<Note>, kb: &mut Option<Keyboard>, kb_err: &mut Option<String>, repaint: &impl Fn()) {
    let result = match g {
        Gesture::Shutter => {
            let tx = tx.clone();
            std::thread::spawn(move || {
                let _ = tx.send(Note::Did { gesture: g, result: take_photo().map(|f| format!("foto salva em {f}")) });
            });
            Ok("tirando foto pela webcam…".to_string())
        }
        _ => {
            let (key, what) = g.key().expect("gesto com tecla");
            if kb.is_none() && kb_err.is_none() {
                match Keyboard::open() {
                    Ok(k) => {
                        *kb = Some(k);
                        // O sistema leva um instante para reconhecer o teclado novo.
                        std::thread::sleep(Duration::from_millis(300));
                    }
                    Err(e) => *kb_err = Some(e),
                }
            }
            if let (Gesture::Volume(_), Some(k)) = (g, kb.as_mut()) {
                let _ = k.tap(key);
                return;
            }
            match kb.as_mut() {
                Some(k) => k.tap(key).map(|_| format!("enviada {what}")).map_err(|e| format!("falha ao enviar tecla ({e})")),
                None => Err(kb_err.clone().unwrap_or_default()),
            }
        }
    };
    let _ = tx.send(Note::Did { gesture: g, result });
    repaint();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(cls: &mut Classifier, evs: &[(u16, u16, i32)]) -> Vec<Gesture> {
        run_at(cls, 0.0, evs)
    }
    fn run_at(cls: &mut Classifier, t: f64, evs: &[(u16, u16, i32)]) -> Vec<Gesture> {
        evs.iter().filter_map(|&(ty, c, v)| cls.feed(t, ty, c, v)).collect()
    }

    // Sequências reais do evtest (26/12/2026, /dev/input/event25 "fone").
    #[test]
    fn real_camera_press() {
        let mut c = Classifier::default();
        let evs = [(4, 4, 0xc00ea), (1, 114, 1), (4, 4, 0xc01ae), (1, 374, 1), (0, 0, 0), (1, 114, 0), (1, 374, 0), (0, 0, 0)];
        assert_eq!(run_at(&mut c, 13.502, &evs), vec![Gesture::Shutter]);
        // O segundo envio real, 0,69 s depois, não dispara outra foto.
        assert_eq!(run_at(&mut c, 14.192, &evs), vec![]);
        assert_eq!(run_at(&mut c, 16.0, &evs), vec![Gesture::Shutter]);
    }

    #[test]
    fn lone_volume_is_passed_on() {
        let mut c = Classifier::default();
        let evs = [(1, 115, 1), (0, 0, 0), (1, 115, 0), (0, 0, 0)];
        assert_eq!(run(&mut c, &evs), vec![Gesture::Volume(115)]);
    }

    #[test]
    fn real_short_video_tap_and_swipes() {
        let mut c = Classifier::default();
        let tap = [(1, 330, 1), (1, 320, 1), (3, 40, 1), (3, 0, 2000), (3, 1, 1500), (0, 0, 0), (1, 330, 0), (1, 320, 0), (0, 0, 0)];
        assert_eq!(run(&mut c, &tap), vec![Gesture::Tap]);
        // O X não é repetido (continua 2000); só o Y anda de 3000 até 1000.
        let swipe = [
            (1, 330, 1), (1, 320, 1), (3, 1, 3000), (0, 0, 0),
            (3, 1, 2900), (0, 0, 0), (3, 1, 2700), (0, 0, 0), (3, 1, 2300), (0, 0, 0), (3, 1, 1000), (0, 0, 0),
            (1, 330, 0), (1, 320, 0), (0, 0, 0),
        ];
        assert_eq!(run(&mut c, &swipe), vec![Gesture::SwipeUp]);
        assert_eq!(run(&mut c, &swipe), vec![Gesture::SwipeUp]);
    }

    #[test]
    fn other_directions() {
        assert_eq!(classify((2000, 1000), (2000, 3000)), Gesture::SwipeDown);
        assert_eq!(classify((3000, 2000), (1000, 2000)), Gesture::SwipeLeft);
        assert_eq!(classify((1000, 2000), (3000, 2100)), Gesture::SwipeRight);
    }

    #[test]
    fn finds_real_device_entry() {
        let text = "I: Bus=0005 Vendor=05ac Product=022c Version=011b\nN: Name=\"Fone X\"\nP: Phys=e8:62:be:ce:4e:73\nU: Uniq=41:42:ff:a9:56:1b\nH: Handlers=kbd mouse6 event25 \nB: PROP=2\nB: EV=1b\nB: KEY=40000000000401 0 0 0 c000000000000 0\nB: ABS=10000000003\n\nI: Bus=0005 Vendor=05ac Product=022c Version=011b\nN: Name=\"Fone X (AVRCP)\"\nH: Handlers=kbd event26 \nB: KEY=2fc800 145200000000 0 10300 49e800000c00 e16800000000f f810000010000ffc\n\n";
        assert_eq!(find_device(text), Some(("Fone X".into(), "/dev/input/event25".into())));
    }
}
