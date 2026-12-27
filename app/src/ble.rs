//! Conversa com o fone pelo Bluetooth (btleplug: BlueZ no Linux, WinRT no Windows), numa linha de execução própria.

use crate::protocol::{self as p, Cipher, Merger};
use btleplug::api::{Central, CentralEvent, Manager as _, Peripheral as _, ScanFilter, WriteType};
use btleplug::platform::{Adapter, Manager, Peripheral};
use futures::StreamExt;
#[cfg(target_os = "linux")]
use crate::att;
use std::sync::mpsc::Sender;
#[cfg(target_os = "linux")]
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};
use tokio::time::{sleep, timeout, Instant};
use uuid::Uuid;

pub const SCAN_SECONDS: u64 = 12;
pub const CONNECT_TIMEOUT_MS: u64 = 10_000;
/// O original tenta uma conexão por ciclo e recomeça o ciclo de busca (d0.invokeSuspend).
pub const CONNECT_TRIES: u32 = 1;
pub const RETRY_GAP_MS: u64 = 1_000;
pub const NOTIFY_SETTLE_MS: u64 = 100;

#[derive(Debug)]
pub enum Cmd {
    Scan,
    Connect { id: String, scan_mac: Option<String> },
    Disconnect,
    Send { code: u16, payload: Vec<u8>, label: String },
}

#[derive(Debug, Clone)]
pub enum Event {
    Status(String),
    Scanning(bool),
    Found { id: String, name: String, mac: String, rssi: Option<i16>, battery: Option<p::AdvBattery> },
    Connected { id: String, name: String },
    Disconnected(String),
    /// Mensagem que o fone mandou por conta própria (já desembaralhada).
    Device { code: u16, payload: Vec<u8> },
    /// Resposta a um comando nosso.
    Reply { label: String, ok: bool, detail: String },
    Log(String),
}

pub struct Link {
    tx: UnboundedSender<Cmd>,
}

impl Link {
    pub fn start(events: Sender<Event>, repaint: impl Fn() + Send + Sync + 'static) -> Link {
        let (tx, rx) = unbounded_channel();
        std::thread::spawn(move || {
            let rt = match tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build() {
                Ok(rt) => rt,
                Err(e) => {
                    let _ = events.send(Event::Status(format!("Erro interno: {e}")));
                    return;
                }
            };
            let out = Out { tx: events, repaint: Box::new(repaint) };
            rt.block_on(worker(rx, out));
        });
        Link { tx }
    }
    pub fn send(&self, c: Cmd) {
        let _ = self.tx.send(c);
    }
}

struct Out {
    tx: Sender<Event>,
    repaint: Box<dyn Fn() + Send + Sync>,
}
impl Out {
    fn emit(&self, e: Event) {
        let _ = self.tx.send(e);
        (self.repaint)();
    }
    fn log(&self, s: impl Into<String>) {
        self.emit(Event::Log(s.into()));
    }
}

struct Session {
    transport: Transport,
    cipher: Cipher,
    frames: UnboundedReceiver<(u16, Vec<u8>)>,
}

struct Pending {
    code: u16,
    label: String,
    deadline: Instant,
}

async fn first_adapter() -> Result<Adapter, String> {
    let manager = Manager::new().await.map_err(|e| format!("Bluetooth indisponível: {e}"))?;
    let adapters = manager.adapters().await.map_err(|e| format!("Bluetooth indisponível: {e}"))?;
    adapters.into_iter().next().ok_or_else(|| "Nenhum adaptador Bluetooth encontrado".to_string())
}

async fn worker(mut rx: UnboundedReceiver<Cmd>, out: Out) {
    let adapter = match first_adapter().await {
        Ok(a) => a,
        Err(e) => {
            out.emit(Event::Status(e.clone()));
            out.log(e);
            // Sem Bluetooth: continua aceitando pedidos só para explicar o motivo.
            while let Some(_c) = rx.recv().await {
                out.emit(Event::Status("Sem adaptador Bluetooth neste computador".into()));
            }
            return;
        }
    };
    let mut session: Option<Session> = None;
    let mut pending: Option<Pending> = None;
    let mut scan_until: Option<Instant> = None;
    let mut events = match adapter.events().await {
        Ok(e) => Some(e),
        Err(e) => {
            out.log(format!("Sem eventos do Bluetooth: {e}"));
            None
        }
    };

    loop {
        let deadline = pending
            .as_ref()
            .map(|p| p.deadline)
            .into_iter()
            .chain(scan_until)
            .min()
            .unwrap_or_else(|| Instant::now() + Duration::from_secs(3600));

        tokio::select! {
            cmd = rx.recv() => {
                let Some(cmd) = cmd else { break };
                match cmd {
                    Cmd::Scan => {
                        // No Windows, com o rádio desligado a busca começa "sem erro" e não acha nada.
                        #[cfg(windows)]
                        if let Ok(btleplug::api::CentralState::PoweredOff) = adapter.adapter_state().await {
                            out.emit(Event::Status("O Bluetooth deste computador está desligado. Ligue e busque de novo.".into()));
                            continue;
                        }
                        match adapter.start_scan(ScanFilter::default()).await {
                            Ok(()) => {
                                scan_until = Some(Instant::now() + Duration::from_secs(SCAN_SECONDS));
                                out.emit(Event::Scanning(true));
                                out.emit(Event::Status("Procurando fones…".into()));
                                // Mostra também o que o sistema já conhece.
                                if let Ok(list) = adapter.peripherals().await {
                                    for per in list { report(&per, &out).await; }
                                }
                            }
                            Err(e) => out.emit(Event::Status(format!("Não foi possível procurar: {e}"))),
                        }
                    }
                    Cmd::Connect { id, scan_mac } => {
                        let _ = adapter.stop_scan().await;
                        scan_until = None;
                        out.emit(Event::Scanning(false));
                        if let Some(s) = session.take() { s.transport.disconnect().await; }
                        pending = None;
                        match connect(&adapter, &id, scan_mac, &out).await {
                            Ok((s, name)) => {
                                out.emit(Event::Connected { id: id.clone(), name });
                                session = Some(s);
                            }
                            Err(e) => {
                                out.emit(Event::Disconnected(e.clone()));
                            }
                        }
                    }
                    Cmd::Disconnect => {
                        if let Some(s) = session.take() { s.transport.disconnect().await; }
                        pending = None;
                        out.emit(Event::Disconnected("Desconectado".into()));
                    }
                    Cmd::Send { code, payload, label } => {
                        let Some(s) = session.as_ref() else {
                            out.emit(Event::Reply { label, ok: false, detail: "fone não conectado".into() });
                            continue;
                        };
                        let data = p::frame(code, &payload, s.cipher);
                        out.log(format!("→ {label}: código {code}, dados {}", hex(&payload)));
                        match s.transport.write(&data).await {
                            Ok(()) => {
                                if let Some(old) = pending.take() {
                                    out.emit(Event::Reply { label: old.label, ok: false, detail: "substituído por outro comando".into() });
                                }
                                pending = Some(Pending { code, label, deadline: Instant::now() + Duration::from_millis(p::REPLY_TIMEOUT_MS) });
                            }
                            Err(e) => out.emit(Event::Reply { label, ok: false, detail: format!("falha ao enviar: {e}") }),
                        }
                    }
                }
            }
            frame = async {
                match session.as_mut() { Some(s) => s.frames.recv().await, None => futures::future::pending().await }
            } => {
                let Some((code, raw)) = frame else {
                    session = None;
                    pending = None;
                    out.emit(Event::Disconnected("O fone se desconectou".into()));
                    continue;
                };
                let s = session.as_ref().unwrap();
                let payload = s.cipher.apply(&raw);
                if code & p::RESPONSE_BIT != 0 {
                    let req = code & !p::RESPONSE_BIT;
                    if let Some(pd) = pending.as_ref() {
                        if pd.code == req {
                            let st = payload.first().copied().unwrap_or(255);
                            let pd = pending.take().unwrap();
                            out.emit(Event::Reply { label: pd.label, ok: p::status_ok(st), detail: p::status_text(st).into() });
                        }
                    }
                } else {
                    // Pedido do fone: responde "recebido" e repassa.
                    let ack = p::frame(code | p::RESPONSE_BIT, &[0x00], s.cipher);
                    let _ = s.transport.write(&ack).await;
                    out.log(format!("← fone: código {code}, dados {}", hex(&payload)));
                    out.emit(Event::Device { code, payload });
                }
            }
            ev = async {
                match events.as_mut() { Some(e) if scan_until.is_some() => e.next().await, _ => futures::future::pending().await }
            } => {
                if let Some(CentralEvent::DeviceDiscovered(id) | CentralEvent::DeviceUpdated(id) | CentralEvent::ManufacturerDataAdvertisement { id, .. }) = ev {
                    if let Ok(per) = adapter.peripheral(&id).await { report(&per, &out).await; }
                }
            }
            _ = tokio::time::sleep_until(deadline) => {
                let now = Instant::now();
                if let Some(t) = scan_until { if now >= t {
                    let _ = adapter.stop_scan().await;
                    scan_until = None;
                    out.emit(Event::Scanning(false));
                    out.emit(Event::Status("Busca concluída".into()));
                }}
                if let Some(pd) = pending.as_ref() { if now >= pd.deadline {
                    let pd = pending.take().unwrap();
                    out.emit(Event::Reply { label: pd.label, ok: false, detail: "o fone não respondeu em 5 s".into() });
                }}
            }
        }
    }
}

async fn report(per: &Peripheral, out: &Out) {
    let Ok(Some(props)) = per.properties().await else { return };
    let Some(mfr) = props.manufacturer_data.get(&p::VENDOR_ID) else { return };
    let name = props.local_name.clone().unwrap_or_default();
    if name.trim().is_empty() || mfr.len() < 2 || mfr[0] != p::SCAN_MAGIC {
        return;
    }
    let Some(mac) = p::decode_scan(mfr) else { return };
    out.emit(Event::Found { id: per.id().to_string(), name, mac, rssi: props.rssi, battery: p::decode_adv(mfr) });
}

async fn connect(adapter: &Adapter, id: &str, scan_mac: Option<String>, out: &Out) -> Result<(Session, String), String> {
    let per = adapter
        .peripherals()
        .await
        .map_err(|e| e.to_string())?
        .into_iter()
        .find(|x| x.id().to_string() == id)
        .ok_or("O fone não está mais visível. Procure de novo.")?;
    let props = per.properties().await.ok().flatten();
    let name = props.as_ref().and_then(|x| x.local_name.clone()).unwrap_or_else(|| "Fone".into());
    let address = props.as_ref().map(|x| x.address.to_string());

    let (ftx, mut frx) = unbounded_channel();

    // 1º: conexão LE direta (o BlueZ tentaria conexão clássica com esta caixa). Só no Linux:
    // usa um soquete L2CAP (att.rs). No Windows a conexão vai direto pela pilha do sistema.
    #[cfg(target_os = "linux")]
    let transport = {
        let addr_type = match props.as_ref().and_then(|x| x.address_type) {
            Some(btleplug::api::AddressType::Random) => att::BDADDR_LE_RANDOM,
            _ => att::BDADDR_LE_PUBLIC,
        };
        let mut transport = None;
        if let Some(addr) = address.clone() {
            out.emit(Event::Status("Conectando…".into()));
            match direct(addr.clone(), addr_type, ftx.clone()).await {
                Ok(t) => {
                    out.log(format!("conexão LE direta com {addr}"));
                    transport = Some(t);
                }
                Err(e) => out.log(format!("conexão LE direta falhou: {e}; tentando pelo BlueZ")),
            }
        }
        transport
    };
    #[cfg(not(target_os = "linux"))]
    let transport: Option<Transport> = None;
    // 2º: pelo btleplug (BlueZ no Linux, WinRT no Windows).
    let transport = match transport {
        Some(t) => t,
        None => via_bluez(&per, ftx, out).await?,
    };
    sleep(Duration::from_millis(NOTIFY_SETTLE_MS)).await;

    // Troca de chave: tenta o endereço do Bluetooth e, se não bater, o do anúncio.
    let mut macs: Vec<[u8; 6]> = Vec::new();
    for m in [address, scan_mac].into_iter().flatten() {
        if let Some(b) = p::parse_mac(&m) {
            if !macs.contains(&b) {
                macs.push(b);
            }
        }
    }
    let mut cipher = None;
    for mac in macs {
        let req = p::frame(p::CODE_KEY_EXCHANGE, &p::key_exchange(mac), Cipher::default());
        out.log(format!("→ troca de chave com {}", p::mac_text(&mac)));
        if let Err(e) = transport.write(&req).await {
            return Err(format!("Falha ao enviar a troca de chave: {e}"));
        }
        let deadline = Instant::now() + Duration::from_millis(p::REPLY_TIMEOUT_MS);
        loop {
            match tokio::time::timeout_at(deadline, frx.recv()).await {
                Ok(Some((code, payload))) if code == p::CODE_KEY_EXCHANGE | p::RESPONSE_BIT => {
                    match p::key_exchange_reply(&payload, mac) {
                        Ok(c) => cipher = Some(c),
                        Err(e) => out.log(format!("troca de chave: {e}")),
                    }
                    break;
                }
                Ok(Some((code, _))) => out.log(format!("(ignorando código {code} antes da chave)")),
                _ => break,
            }
        }
        if cipher.is_some() {
            break;
        }
    }
    let Some(cipher) = cipher else {
        transport.disconnect().await;
        return Err("O fone não aceitou a troca de chave".into());
    };
    out.log(match cipher.key {
        Some(k) => format!("chave combinada (XOR 0x{k:02X})"),
        None => "fone pediu texto puro".into(),
    });
    Ok((Session { transport, cipher, frames: frx }, name))
}

/// Como os bytes chegam ao fone.
enum Transport {
    /// Soquete L2CAP próprio (só no Linux).
    #[cfg(target_os = "linux")]
    Direct(Arc<att::Att>, u16),
    Bluez(Peripheral, btleplug::api::Characteristic),
}

impl Transport {
    async fn write(&self, data: &[u8]) -> Result<(), String> {
        match self {
            #[cfg(target_os = "linux")]
            Transport::Direct(a, h) => {
                let (a, h, data) = (a.clone(), *h, data.to_vec());
                tokio::task::spawn_blocking(move || {
                    for part in data.chunks(p::chunk_size(a.mtu).min(a.mtu - 3)) {
                        a.write(h, part)?;
                    }
                    Ok::<(), std::io::Error>(())
                })
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| e.to_string())
            }
            Transport::Bluez(per, ch) => write_chunked(per, ch, data).await.map_err(|e| e.to_string()),
        }
    }
    async fn disconnect(&self) {
        match self {
            #[cfg(target_os = "linux")]
            Transport::Direct(a, _) => a.close(),
            Transport::Bluez(per, _) => {
                let _ = per.disconnect().await;
            }
        }
    }
}

#[cfg(target_os = "linux")]
async fn direct(addr: String, addr_type: u8, ftx: UnboundedSender<(u16, Vec<u8>)>) -> Result<Transport, String> {
    let (a, notes, h) = tokio::task::spawn_blocking(move || {
        let (a, notes) = att::Att::connect(&addr, addr_type, Duration::from_millis(CONNECT_TIMEOUT_MS))?;
        let h = a.find(p::SERVICE, p::COMMAND_CHAR)?;
        a.write(h.cccd, &[0x01, 0x00])?; // liga as notificações
        Ok::<_, std::io::Error>((a, notes, h))
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())?;
    let value = h.value;
    std::thread::spawn(move || {
        let mut merger = Merger::default();
        while let Ok((handle, data)) = notes.recv() {
            if handle != value {
                continue;
            }
            if let Some(f) = merger.push(&data) {
                if ftx.send(f).is_err() {
                    break;
                }
            }
        }
    });
    Ok(Transport::Direct(Arc::new(a), value))
}

/// Como a pilha Bluetooth aparece nas mensagens de status.
const STACK: &str = if cfg!(target_os = "linux") { " pelo BlueZ" } else { "" };

async fn via_bluez(per: &Peripheral, ftx: UnboundedSender<(u16, Vec<u8>)>, out: &Out) -> Result<Transport, String> {
    let mut last = String::new();
    for attempt in 1..=CONNECT_TRIES {
        out.emit(Event::Status(format!("Conectando{STACK}… (tentativa {attempt} de {CONNECT_TRIES})")));
        match timeout(Duration::from_millis(CONNECT_TIMEOUT_MS), per.connect()).await {
            Ok(Ok(())) => {
                last.clear();
                break;
            }
            Ok(Err(e)) => last = e.to_string(),
            Err(_) => last = "tempo esgotado".into(),
        }
        if attempt < CONNECT_TRIES {
            sleep(Duration::from_millis(RETRY_GAP_MS)).await;
        }
    }
    if !last.is_empty() {
        return Err(format!("Falha na conexão ({last}). Verifique se o estojo está aberto e perto."));
    }
    per.discover_services().await.map_err(|e| format!("Falha ao ler serviços: {e}"))?;
    let service = Uuid::parse_str(p::SERVICE).unwrap();
    let command = Uuid::parse_str(p::COMMAND_CHAR).unwrap();
    let ch = per
        .characteristics()
        .into_iter()
        .find(|c| c.uuid == command && c.service_uuid == service)
        .ok_or("Este aparelho não tem o canal de comandos esperado")?;
    per.subscribe(&ch).await.map_err(|e| format!("Falha ao ligar as notificações: {e}"))?;
    let mut notes = per.notifications().await.map_err(|e| e.to_string())?;
    tokio::spawn(async move {
        let mut merger = Merger::default();
        while let Some(n) = notes.next().await {
            if n.uuid != command {
                continue;
            }
            if let Some(f) = merger.push(&n.value) {
                if ftx.send(f).is_err() {
                    break;
                }
            }
        }
    });
    Ok(Transport::Bluez(per.clone(), ch))
}

/// Escreve em pedaços de max(20, MTU - 30) bytes, como x1.a()/w1 no original.
async fn write_chunked(per: &Peripheral, ch: &btleplug::api::Characteristic, data: &[u8]) -> btleplug::Result<()> {
    for part in data.chunks(p::chunk_size(p::REQUESTED_MTU)) {
        per.write(ch, part, WriteType::WithResponse).await?;
    }
    Ok(())
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02X}")).collect::<Vec<_>>().join(" ")
}
