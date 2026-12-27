//! Controle do fone A9PRO para Linux e Windows — janela em egui.
// No Windows, a versão de release abre só a janela do programa, sem o console por trás.
#![cfg_attr(all(windows, not(debug_assertions), not(test)), windows_subsystem = "windows")]

// Só no Linux: conexão LE direta por soquete L2CAP (att.rs) e controles do estojo por uinput (remote.rs).
#[cfg(target_os = "linux")]
mod att;
mod ble;
mod languages;
mod protocol;
#[cfg(target_os = "linux")]
mod remote;
mod shot;

use ble::{Cmd, Event, Link};
use eframe::egui::{self, Color32, CornerRadius, RichText, Stroke, Vec2};
use protocol as p;
use std::sync::mpsc::{channel, Receiver};

const PRIMARY: Color32 = Color32::from_rgb(0x00, 0x7B, 0xFF);
const OK_GREEN: Color32 = Color32::from_rgb(0x00, 0xDB, 0x28);
const ERR_RED: Color32 = Color32::from_rgb(0xFF, 0x44, 0x44);

struct Palette {
    bg: Color32,
    surface: Color32,
    surface2: Color32,
    text: Color32,
    text2: Color32,
}
const DARK: Palette = Palette {
    bg: Color32::from_rgb(0x12, 0x12, 0x12),
    surface: Color32::from_rgb(0x1E, 0x1E, 0x1E),
    surface2: Color32::from_rgb(0x2C, 0x2C, 0x2C),
    text: Color32::WHITE,
    text2: Color32::from_rgb(0xA0, 0xA0, 0xA0),
};
const LIGHT: Palette = Palette {
    bg: Color32::from_rgb(0xF2, 0xF2, 0xF2),
    surface: Color32::WHITE,
    surface2: Color32::from_rgb(0xF5, 0xF5, 0xF5),
    text: Color32::from_rgb(0x14, 0x14, 0x14),
    text2: Color32::from_rgb(0x75, 0x75, 0x75),
};

#[derive(Clone, Debug)]
enum Change {
    Eq(u8),
    Anc(u8),
    Mode(u8),
    Screen(u32),
    Language(u16),
    Name(String),
    Find(u8, bool),
    None,
}

#[derive(Clone)]
struct Found {
    id: String,
    name: String,
    mac: String,
    rssi: Option<i16>,
    battery: Option<p::AdvBattery>,
}

#[derive(PartialEq)]
enum Confirm {
    PowerOff,
    Reboot,
    Reset,
    Forget,
}

struct App {
    link: Link,
    events: Receiver<Event>,
    shot: Option<shot::Shot>,
    dark: bool,
    status: String,
    scanning: bool,
    found: Vec<Found>,
    connected: Option<(String, String)>,
    connecting: Option<String>,
    saved: Option<(String, String)>,
    state: p::State,
    info: p::Info,
    features: Option<Vec<bool>>,
    finding: [bool; 3],
    phone_ringing: bool,
    pending: Vec<(String, Change)>,
    toast: Option<(String, bool, f64)>,
    name_edit: String,
    language_pick: u16,
    confirm: Option<Confirm>,
    log: Vec<String>,
    show_log: bool,
    /// Reconexão automática: nova busca 1 s depois (d0.invokeSuspend, delay 1000 ms).
    rescan_at: Option<f64>,
    /// Listas que o fone aceita (código 32, LeDataStore.f: tipo 0 idiomas, tipo 1 equalizadores).
    supported_langs: Option<Vec<u16>>,
    supported_eq: Option<Vec<u8>>,
    /// Desconectado pela pessoa: não reconecta sozinho até ela escolher um fone.
    paused: bool,
    /// Controles do menu do estojo (câmera, vídeo curto, assistente) recebidos pelo fone.
    /// Só no Linux (uinput/evdev, veja remote.rs).
    #[cfg(target_os = "linux")]
    remote: Option<remote::Remote>,
    #[cfg(target_os = "linux")]
    remote_rx: Option<Receiver<remote::Note>>,
    #[cfg(target_os = "linux")]
    remote_dev: Option<String>,
    #[cfg(target_os = "linux")]
    remote_on: bool,
    #[cfg(target_os = "linux")]
    remote_last: Vec<(String, bool)>,
}

fn config_file() -> Option<std::path::PathBuf> {
    // Windows: %APPDATA%\controle-fone; Linux: $XDG_CONFIG_HOME ou ~/.config.
    #[cfg(windows)]
    let base = std::env::var_os("APPDATA").map(std::path::PathBuf::from)?;
    #[cfg(not(windows))]
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".config")))?;
    Some(base.join("controle-fone").join("ultimo-fone.txt"))
}

fn load_saved() -> Option<(String, String)> {
    let s = std::fs::read_to_string(config_file()?).ok()?;
    let mut it = s.lines();
    Some((it.next()?.to_string(), it.next().unwrap_or("Fone").to_string()))
}

fn store_saved(v: Option<(&str, &str)>) {
    let Some(f) = config_file() else { return };
    match v {
        Some((id, name)) => {
            let _ = std::fs::create_dir_all(f.parent().unwrap());
            let _ = std::fs::write(f, format!("{id}\n{name}\n"));
        }
        None => {
            let _ = std::fs::remove_file(f);
        }
    }
}

impl App {
    fn new(cc: &eframe::CreationContext, shot: Option<shot::Shot>) -> App {
        let (tx, rx) = channel();
        let ctx = cc.egui_ctx.clone();
        let link = Link::start(tx, move || ctx.request_repaint());
        let saved = if shot.is_some() { None } else { load_saved() };
        if shot.is_none() {
            link.send(Cmd::Scan);
        }
        #[cfg(target_os = "linux")]
        let (remote, remote_rx) = if shot.is_none() {
            let (rtx, rrx) = channel();
            let ctx = cc.egui_ctx.clone();
            (Some(remote::Remote::start(rtx, move || ctx.request_repaint())), Some(rrx))
        } else {
            (None, None)
        };
        App {
            link,
            events: rx,
            shot,
            dark: true,
            status: "Pronto".into(),
            scanning: false,
            found: Vec::new(),
            connected: None,
            connecting: None,
            saved,
            state: p::State::default(),
            info: p::Info::default(),
            features: None,
            finding: [false; 3],
            phone_ringing: false,
            pending: Vec::new(),
            toast: None,
            name_edit: String::new(),
            language_pick: 131,
            confirm: None,
            log: Vec::new(),
            show_log: false,
            rescan_at: None,
            supported_langs: None,
            supported_eq: None,
            paused: false,
            #[cfg(target_os = "linux")]
            remote,
            #[cfg(target_os = "linux")]
            remote_rx,
            #[cfg(target_os = "linux")]
            remote_dev: None,
            #[cfg(target_os = "linux")]
            remote_on: true,
            #[cfg(target_os = "linux")]
            remote_last: Vec::new(),
        }
    }

    #[cfg(target_os = "linux")]
    fn handle_remote(&mut self, now: f64) {
        let Some(rx) = &self.remote_rx else { return };
        let notes: Vec<remote::Note> = rx.try_iter().collect();
        for n in notes {
            match n {
                remote::Note::Device(d) => {
                    self.log.push(match &d {
                        Some(n) => format!("Controles do estojo: fone \"{n}\" encontrado como dispositivo de entrada"),
                        None => "Controles do estojo: fone não encontrado como dispositivo de entrada".into(),
                    });
                    self.remote_dev = d;
                }
                remote::Note::Did { gesture, result } => {
                    let (msg, ok) = match result {
                        Ok(r) => (format!("{}: {r}", gesture.label()), true),
                        Err(e) => (format!("{}: {e}", gesture.label()), false),
                    };
                    self.log.push(msg.clone());
                    self.toast = Some((msg.clone(), ok, now));
                    self.remote_last.insert(0, (msg, ok));
                    self.remote_last.truncate(4);
                }
            }
        }
    }

    fn has(&self, f: usize) -> bool {
        match &self.features {
            Some(v) => v.get(f).copied().unwrap_or(false),
            None => true,
        }
    }

    fn send(&mut self, code: u16, payload: Vec<u8>, label: &str, change: Change) {
        self.pending.retain(|(l, _)| l != label);
        self.pending.push((label.to_string(), change));
        self.link.send(Cmd::Send { code, payload, label: label.to_string() });
    }

    fn connect(&mut self, f: &Found) {
        self.paused = false;
        self.connecting = Some(f.name.clone());
        self.link.send(Cmd::Connect { id: f.id.clone(), scan_mac: Some(f.mac.clone()) });
    }

    fn handle_events(&mut self, now: f64) {
        while let Ok(ev) = self.events.try_recv() {
            match ev {
                Event::Status(s) => self.status = s,
                Event::Scanning(b) => {
                    self.scanning = b;
                    if !b {
                        self.schedule_rescan(now);
                    }
                }
                Event::Found { id, name, mac, rssi, battery } => {
                    let f = Found { id: id.clone(), name, mac, rssi, battery };
                    if let Some(x) = self.found.iter_mut().find(|x| x.id == id) {
                        *x = f.clone();
                    } else {
                        self.found.push(f.clone());
                    }
                    // Reconexão automática ao último fone usado.
                    if !self.paused && self.connected.is_none() && self.connecting.is_none() {
                        if self.saved.as_ref().map(|s| s.0 == id).unwrap_or(false) {
                            self.connect(&f);
                        }
                    }
                }
                Event::Connected { id, name } => {
                    self.connecting = None;
                    self.status = format!("Conectado a {name}");
                    self.toast = Some(("Conectado!".into(), true, now));
                    store_saved(Some((&id, &name)));
                    self.saved = Some((id.clone(), name.clone()));
                    self.name_edit = name.clone();
                    self.connected = Some((id, name));
                    self.state = p::State::default();
                    self.info = p::Info::default();
                    self.features = None;
                    self.supported_langs = None;
                    self.supported_eq = None;
                }
                Event::Disconnected(why) => {
                    if self.connecting.is_some() {
                        self.toast = Some((why.clone(), false, now));
                    }
                    self.connecting = None;
                    self.connected = None;
                    self.finding = [false; 3];
                    self.status = why;
                    self.schedule_rescan(now);
                }
                Event::Device { code, payload } => self.on_device(code, &payload),
                Event::Reply { label, ok, detail } => {
                    if let Some(i) = self.pending.iter().position(|(l, _)| *l == label) {
                        let (_, ch) = self.pending.remove(i);
                        if ok {
                            self.apply(ch);
                        }
                    }
                    let msg = if ok { format!("{label}: feito") } else { format!("{label}: {detail}") };
                    self.log.push(msg.clone());
                    self.toast = Some((msg, ok, now));
                }
                Event::Log(s) => {
                    self.log.push(s);
                    if self.log.len() > 300 {
                        self.log.remove(0);
                    }
                }
            }
        }
    }

    fn schedule_rescan(&mut self, now: f64) {
        if !self.paused && self.saved.is_some() && self.connected.is_none() && self.connecting.is_none() && self.shot.is_none() {
            self.rescan_at = Some(now + ble::RETRY_GAP_MS as f64 / 1000.0);
        }
    }

    fn connected_found(&self) -> Option<Found> {
        let id = &self.connected.as_ref()?.0;
        self.found.iter().find(|f| &f.id == id).cloned()
    }

    fn ad_battery(&self) -> Option<p::AdvBattery> {
        let id = &self.connected.as_ref()?.0;
        self.found.iter().find(|f| &f.id == id)?.battery
    }

    fn on_device(&mut self, code: u16, payload: &[u8]) {
        match code {
            p::CODE_FEATURES => self.features = Some(p::features(payload)),
            p::CODE_DEVICE_INFO => self.info.merge(payload),
            p::CODE_SETTING => {
                self.state.merge(payload);
                if let Some(l) = self.state.language {
                    self.language_pick = l;
                }
            }
            p::CODE_SUPPORTED => {
                for (t, v) in p::tlv(payload) {
                    match t {
                        0 => self.supported_langs = Some(v.iter().map(|x| *x as u16).collect()),
                        1 => self.supported_eq = Some(v.to_vec()),
                        _ => {}
                    }
                }
            }
            p::CODE_CONTROL => {
                for (t, v) in p::tlv(payload) {
                    if t == p::ACT_FIND_PHONE {
                        self.phone_ringing = v.first() == Some(&1);
                    }
                }
            }
            _ => {}
        }
    }

    fn apply(&mut self, ch: Change) {
        match ch {
            Change::Eq(v) => self.state.eq = Some(v),
            Change::Anc(v) => self.state.anc = Some(v),
            Change::Mode(v) => self.state.play_mode = Some(v),
            Change::Screen(v) => self.state.screen_time = Some(v),
            Change::Language(v) => self.state.language = Some(v),
            Change::Name(n) => {
                if let Some(c) = self.connected.as_mut() {
                    c.1 = n.clone();
                    store_saved(Some((&c.0, &n)));
                }
            }
            Change::Find(target, on) => {
                let i = match target {
                    p::ACT_FIND_LEFT => 0,
                    p::ACT_FIND_RIGHT => 1,
                    _ => 2,
                };
                self.finding[i] = on;
            }
            Change::None => {}
        }
    }

    fn pal(&self) -> &'static Palette {
        if self.dark {
            &DARK
        } else {
            &LIGHT
        }
    }

    fn style(&self, ctx: &egui::Context) {
        let pal = self.pal();
        let mut v = if self.dark { egui::Visuals::dark() } else { egui::Visuals::light() };
        v.panel_fill = pal.bg;
        v.window_fill = pal.surface;
        v.extreme_bg_color = pal.surface2;
        v.override_text_color = Some(pal.text);
        v.selection.bg_fill = PRIMARY;
        v.selection.stroke = Stroke::new(1.0_f32, Color32::WHITE);
        v.widgets.inactive.weak_bg_fill = pal.surface2;
        v.widgets.inactive.bg_fill = pal.surface2;
        v.widgets.inactive.corner_radius = CornerRadius::same(10);
        v.widgets.hovered.corner_radius = CornerRadius::same(10);
        v.widgets.active.corner_radius = CornerRadius::same(10);
        v.widgets.noninteractive.bg_stroke = Stroke::NONE;
        v.widgets.inactive.bg_stroke = Stroke::NONE;
        ctx.set_visuals(v);
        ctx.style_mut(|s| {
            s.spacing.item_spacing = Vec2::new(8.0, 8.0);
            s.spacing.button_padding = Vec2::new(12.0, 7.0);
        });
    }
}

fn card(ui: &mut egui::Ui, pal: &Palette, title: &str, add: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new()
        .fill(pal.surface)
        .corner_radius(CornerRadius::same(16))
        .inner_margin(egui::Margin::same(16))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(title).size(16.0).strong());
            ui.add_space(4.0);
            add(ui);
        });
}

fn choice(ui: &mut egui::Ui, selected: bool, text: &str, enabled: bool) -> bool {
    let (fill, color) = if selected { (PRIMARY, Color32::WHITE) } else { (ui.visuals().extreme_bg_color, ui.visuals().text_color()) };
    let b = egui::Button::new(RichText::new(text).color(color)).fill(fill).corner_radius(CornerRadius::same(18));
    ui.add_enabled(enabled, b).clicked()
}

fn battery(ui: &mut egui::Ui, pal: &Palette, label: &str, level: Option<u8>) {
    ui.vertical(|ui| {
        ui.set_width(110.0);
        let (rect, _) = ui.allocate_exact_size(Vec2::new(96.0, 40.0), egui::Sense::hover());
        let painter = ui.painter();
        painter.rect_filled(rect, CornerRadius::same(8), pal.surface2);
        if let Some(l) = level {
            let mut r = rect.shrink(4.0);
            r.set_width(r.width() * (l as f32 / 100.0));
            let c = if l <= 20 { ERR_RED } else { PRIMARY };
            painter.rect_filled(r, CornerRadius::same(6), c);
        }
        let t = match level {
            Some(l) => format!("{l}%"),
            None => "—".into(),
        };
        painter.text(rect.center(), egui::Align2::CENTER_CENTER, t, egui::FontId::proportional(16.0), pal.text);
        ui.label(RichText::new(label).strong());
    });
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let now = ctx.input(|i| i.time);
        self.handle_events(now);
        #[cfg(target_os = "linux")]
        self.handle_remote(now);
        if let Some(t) = self.rescan_at {
            if now >= t {
                self.rescan_at = None;
                if self.connected.is_none() && self.connecting.is_none() && !self.scanning {
                    self.link.send(Cmd::Scan);
                }
            } else {
                ctx.request_repaint_after(std::time::Duration::from_secs_f64(t - now));
            }
        }
        self.style(ctx);
        let pal = self.pal();
        let on = self.connected.is_some();

        egui::TopBottomPanel::top("top").frame(egui::Frame::new().fill(pal.surface).inner_margin(egui::Margin::symmetric(16, 10))).show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("🎧 Controle do Fone").size(20.0).strong());
                ui.add_space(12.0);
                let (dot, txt) = match (&self.connected, &self.connecting) {
                    (Some((_, n)), _) => (OK_GREEN, format!("Conectado: {n}")),
                    (None, Some(n)) => (Color32::from_rgb(0xFF, 0xB0, 0x20), format!("Conectando a {n}…")),
                    _ => (pal.text2, "Desconectado".to_string()),
                };
                let (r, _) = ui.allocate_exact_size(Vec2::splat(12.0), egui::Sense::hover());
                ui.painter().circle_filled(r.center(), 5.0, dot);
                ui.label(RichText::new(txt).color(pal.text2));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button(if self.dark { "☀ Claro" } else { "🌙 Escuro" }).clicked() {
                        self.dark = !self.dark;
                    }
                    if ui.button(if self.show_log { "Ocultar registro" } else { "Registro" }).clicked() {
                        self.show_log = !self.show_log;
                    }
                    if on && ui.button("Desconectar").clicked() {
                        self.paused = true;
                        self.link.send(Cmd::Disconnect);
                    }
                });
            });
        });

        egui::TopBottomPanel::bottom("status").frame(egui::Frame::new().fill(pal.surface).inner_margin(egui::Margin::symmetric(16, 6))).show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(&self.status).color(pal.text2).small());
                if let Some((msg, ok, at)) = &self.toast {
                    if now - at < 4.0 {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(RichText::new(msg).color(if *ok { OK_GREEN } else { ERR_RED }).small());
                        });
                    }
                }
            });
            if self.show_log {
                egui::ScrollArea::vertical().max_height(140.0).stick_to_bottom(true).show(ui, |ui| {
                    for l in &self.log {
                        ui.label(RichText::new(l).monospace().small().color(pal.text2));
                    }
                });
            }
        });

        egui::SidePanel::left("devices").exact_width(270.0).frame(egui::Frame::new().fill(pal.bg).inner_margin(egui::Margin::same(14))).show(ctx, |ui| {
            ui.label(RichText::new("Dispositivos").size(16.0).strong());
            ui.add_space(4.0);
            let label = if self.scanning { "Procurando…" } else { "🔍 Buscar dispositivos" };
            if ui.add_enabled(!self.scanning, egui::Button::new(RichText::new(label).color(Color32::WHITE)).fill(PRIMARY).min_size(Vec2::new(240.0, 34.0))).clicked() {
                self.found.clear();
                self.link.send(Cmd::Scan);
            }
            if self.scanning {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(RichText::new("Abra o estojo perto do computador").small().color(pal.text2));
                });
            }
            ui.add_space(6.0);
            if self.found.is_empty() {
                egui::Frame::new().fill(pal.surface).corner_radius(CornerRadius::same(14)).inner_margin(egui::Margin::same(14)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(RichText::new(if self.scanning { "Procurando dispositivo…" } else { "Nenhum dispositivo encontrado" }).color(pal.text2));
                    if let Some((_, n)) = &self.saved {
                        ui.label(RichText::new(format!("Último usado: {n}")).small().color(pal.text2));
                    }
                });
            }
            let list = self.found.clone();
            for f in &list {
                let is_on = self.connected.as_ref().map(|c| c.0 == f.id).unwrap_or(false);
                egui::Frame::new()
                    .fill(pal.surface)
                    .corner_radius(CornerRadius::same(14))
                    .stroke(if is_on { Stroke::new(1.5_f32, PRIMARY) } else { Stroke::NONE })
                    .inner_margin(egui::Margin::same(12))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(RichText::new(format!("🎧 {}", f.name)).strong());
                        let sig = f.rssi.map(|r| format!("  ·  sinal {r} dBm")).unwrap_or_default();
                        ui.label(RichText::new(format!("{}{sig}", f.mac)).small().color(pal.text2));
                        if let Some(b) = f.battery {
                            let t = |v: Option<u8>| v.map(|x| format!("{x}%")).unwrap_or("—".into());
                            ui.label(RichText::new(format!("E {}  ·  D {}  ·  Estojo {}", t(b.left), t(b.right), t(b.case))).small());
                        }
                        if is_on {
                            ui.label(RichText::new("Conectado").color(OK_GREEN).small());
                        } else if ui.add_enabled(self.connecting.is_none(), egui::Button::new("Clique para conectar")).clicked() {
                            self.connect(f);
                        }
                    });
            }
            ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
                if self.saved.is_some() && ui.small_button("Esquecer este fone").clicked() {
                    self.confirm = Some(Confirm::Forget);
                }
            });
        });

        egui::CentralPanel::default().frame(egui::Frame::new().fill(pal.bg).inner_margin(egui::Margin::same(14))).show(ctx, |ui| {
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                if self.phone_ringing {
                    egui::Frame::new().fill(PRIMARY).corner_radius(CornerRadius::same(14)).inner_margin(egui::Margin::same(14)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("🔔 O fone está procurando este computador").color(Color32::WHITE).strong());
                            if ui.button("Encontrei").clicked() {
                                self.phone_ringing = false;
                            }
                        });
                    });
                    ctx.request_repaint();
                }
                if !on {
                    egui::Frame::new().fill(pal.surface).corner_radius(CornerRadius::same(16)).inner_margin(egui::Margin::same(16)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(RichText::new("Nenhum fone conectado").size(16.0).strong());
                        ui.label(RichText::new("Abra o estojo, clique em \"Buscar dispositivos\" e escolha o seu fone. Os controles abaixo ficam ativos depois da conexão.").color(pal.text2));
                    });
                    ui.add_space(4.0);
                }
                self.panels(ui, pal, on);
            });
        });

        self.dialogs(ctx);

        if let Some(s) = self.shot.as_mut() {
            s.tick(ctx);
        }
    }
}

impl App {
    fn panels(&mut self, ui: &mut egui::Ui, pal: &'static Palette, on: bool) {
        let st = self.state.clone();
        card(ui, pal, "Bateria", |ui| {
            ui.horizontal_wrapped(|ui| {
                // Estado do fone (código 16) primeiro; senão, o que veio no anúncio.
                let ad = self.ad_battery().unwrap_or_default();
                battery(ui, pal, "Esquerdo", st.left.or(ad.left));
                battery(ui, pal, "Direito", st.right.or(ad.right));
                battery(ui, pal, "Estojo", st.case.or(ad.case));
                if let Some(v) = st.volume {
                    ui.vertical(|ui| {
                        ui.label(RichText::new(format!("{v}%")).size(22.0).strong());
                        ui.label(RichText::new("Volume").color(pal.text2));
                    });
                }
            });
        });

        ui.columns(2, |cols| {
            let (left, right) = cols.split_at_mut(1);
            let l = &mut left[0];
            let r = &mut right[0];

            if self.has(p::F_EQUALIZER) {
                card(l, pal, "Equalizador", |ui| {
                    ui.horizontal_wrapped(|ui| {
                        for (v, name) in p::EQ_PRESETS {
                            if v == 255 && !self.has(p::F_CUSTOM_EQ) {
                                continue;
                            }
                            if let Some(list) = &self.supported_eq {
                                if !list.contains(&v) && !(v == 255 && self.has(p::F_CUSTOM_EQ)) {
                                    continue;
                                }
                            }
                            if choice(ui, st.eq == Some(v), name, on) {
                                self.send(p::CODE_SETTING, p::set_u8(p::SET_EQ, v), &format!("Equalizador {name}"), Change::Eq(v));
                            }
                        }
                    });
                });
            }
            if self.has(p::F_NOISE) {
                card(r, pal, "Controle de ruído", |ui| {
                    ui.horizontal_wrapped(|ui| {
                        for (v, name) in p::ANC_MODES {
                            if choice(ui, st.anc == Some(v), name, on) {
                                self.send(p::CODE_SETTING, p::set_u8(p::SET_ANC, v), name, Change::Anc(v));
                            }
                        }
                    });
                });
            }
            if self.has(p::F_MODE) {
                card(l, pal, "Modo do fone", |ui| {
                    ui.horizontal(|ui| {
                        for (v, name) in p::PLAY_MODES {
                            if choice(ui, st.play_mode == Some(v), &format!("Modo {}", name.to_lowercase()), on) {
                                self.send(p::CODE_SETTING, p::set_u8(p::SET_PLAY_MODE, v), &format!("Modo {name}"), Change::Mode(v));
                            }
                        }
                    });
                    if st.play_mode == Some(1) {
                        ui.label(RichText::new("Modo jogo: menos atraso no som, mas a bateria dura menos.").small().color(pal.text2));
                    }
                });
            }
            if self.has(p::F_FIND_BUDS) || self.has(p::F_FIND_CASE) {
                card(r, pal, "Localizar dispositivo", |ui| {
                    ui.horizontal_wrapped(|ui| {
                        let items = [(p::ACT_FIND_LEFT, "Esquerdo", 0, p::F_FIND_BUDS), (p::ACT_FIND_RIGHT, "Direito", 1, p::F_FIND_BUDS), (p::ACT_FIND_CASE, "Estojo", 2, p::F_FIND_CASE)];
                        for (code, name, i, feat) in items {
                            if !self.has(feat) {
                                continue;
                            }
                            let active = self.finding[i];
                            let text = if active { format!("🔊 {name} (parar)") } else { format!("🔈 {name}") };
                            if choice(ui, active, &text, on) {
                                self.send(p::CODE_CONTROL, p::find(code, !active), &format!("Localizar {name}"), Change::Find(code, !active));
                            }
                        }
                    });
                    ui.label(RichText::new("Toque para tocar um som; toque de novo para parar. Tire o fone do ouvido antes.").small().color(pal.text2));
                });
            }
            if self.has(p::F_SCREEN_TIME) {
                card(l, pal, "Tempo de tela acesa", |ui| {
                    ui.horizontal_wrapped(|ui| {
                        for (v, name) in p::SCREEN_TIMES {
                            if choice(ui, st.screen_time == Some(v), name, on) {
                                self.send(p::CODE_SETTING, p::set_screen_time(v), &format!("Tela {name}"), Change::Screen(v));
                            }
                        }
                    });
                    ui.label(RichText::new("\"Sempre acesa\" gasta mais bateria do estojo.").small().color(pal.text2));
                });
            }
            if self.has(p::F_LANGUAGE) {
                card(r, pal, "Idioma do fone", |ui| {
                    let current = languages::LANGUAGES.iter().find(|x| x.0 == self.language_pick).map(|x| x.2).unwrap_or("?");
                    ui.horizontal(|ui| {
                        egui::ComboBox::from_id_salt("lang").selected_text(current).height(300.0).show_ui(ui, |ui| {
                            for (v, _, name) in languages::LANGUAGES {
                                if self.supported_langs.as_ref().map(|l| l.contains(v)).unwrap_or(true) {
                                    ui.selectable_value(&mut self.language_pick, *v, *name);
                                }
                            }
                        });
                        if ui.add_enabled(on && st.language != Some(self.language_pick), egui::Button::new("Aplicar")).clicked() {
                            let v = self.language_pick;
                            self.send(p::CODE_SETTING, p::set_language(v), "Idioma", Change::Language(v));
                        }
                    });
                });
            }

            card(l, pal, "Informações do dispositivo", |ui| {
                // Mesmas linhas e fontes da tela original (DeviceInfoKt.DeviceInfo): cada uma usa
                // o primeiro valor que existir; a nuvem do fabricante não é usada aqui.
                let i = self.info.clone();
                let ad = self.connected_found();
                let adv = ad.as_ref().and_then(|f| f.battery);
                let row = |ui: &mut egui::Ui, k: &str, v: Option<String>| {
                    if let Some(v) = v {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(k).color(pal.text2));
                            ui.label(v);
                        });
                    }
                };
                let mut any = false;
                let mut put = |ui: &mut egui::Ui, k: &str, v: Option<String>| {
                    any |= v.is_some();
                    row(ui, k, v);
                };
                put(ui, "ID do produto:", i.product_id.map(|x| x.to_string()).or(adv.map(|a| format!("{:08X}", a.kind))));
                put(ui, "Nome do produto:", i.product_name.clone().filter(|x| !x.is_empty()).or(self.connected.as_ref().map(|c| c.1.clone())));
                put(ui, "Número de série:", i.serial.clone().or(adv.map(|a| format!("{:08X}", a.image))));
                put(ui, "Endereço MAC do estojo:", ad.as_ref().map(|f| f.mac.clone()));
                put(ui, "Endereço do fone:", i.earphone_mac.clone());
                put(ui, "Versão do software:", i.case_version.map(|x| x.to_string()));
                put(ui, "Versão do fone:", i.earphone_version.map(|x| x.to_string()));
                put(ui, "Hardware:", i.hardware.clone());
                put(ui, "Data de compilação:", i.compile_time.clone());
                if !any {
                    ui.label(RichText::new("Conecte o fone para ver as informações.").color(pal.text2));
                }
                if self.has(p::F_DEVICE_NAME) {
                    ui.add_space(4.0);
                    ui.label(RichText::new("Nome do dispositivo").color(pal.text2));
                    ui.horizontal(|ui| {
                        ui.add_enabled(on, egui::TextEdit::singleline(&mut self.name_edit).hint_text("Digite um nome").desired_width(170.0));
                        let n = self.name_edit.trim().to_string();
                        if ui.add_enabled(on && !n.is_empty(), egui::Button::new("Salvar")).clicked() {
                            match p::rename(&n) {
                                Ok(data) => self.send(p::CODE_RENAME, data, "Nome", Change::Name(n)),
                                Err(e) => self.toast = Some((format!("Nome: {e}"), false, ui.input(|i| i.time))),
                            }
                        }
                    });
                }
            });

            card(r, pal, "Sistema", |ui| {
                ui.horizontal_wrapped(|ui| {
                    if self.has(p::F_POWER_OFF) && ui.add_enabled(on, egui::Button::new("⏻ Desligar")).clicked() {
                        self.confirm = Some(Confirm::PowerOff);
                    }
                    if self.has(p::F_REBOOT) && ui.add_enabled(on, egui::Button::new("↻ Reiniciar")).clicked() {
                        self.confirm = Some(Confirm::Reboot);
                    }
                    if self.has(p::F_FACTORY_RESET) && ui.add_enabled(on, egui::Button::new(RichText::new("Restauração de fábrica").color(ERR_RED))).clicked() {
                        self.confirm = Some(Confirm::Reset);
                    }
                });
            });

            #[cfg(target_os = "linux")]
            card(r, pal, "Controles do estojo", |ui| {
                // Câmera, vídeo curto e assistente de voz do menu do estojo chegam pelo fone como
                // teclado/caneta Bluetooth (não pelo canal BLE do app); veja remote.rs.
                match &self.remote_dev {
                    Some(n) => ui.label(RichText::new(format!("Fone \"{n}\" pronto neste computador")).color(OK_GREEN)),
                    None => ui.label(RichText::new("Conecte os fones a este computador pelo Bluetooth para usar estes controles.").color(pal.text2)),
                };
                if ui.checkbox(&mut self.remote_on, "Usar os controles do estojo neste computador").changed() {
                    if let Some(r) = &self.remote {
                        r.enabled.store(self.remote_on, std::sync::atomic::Ordering::Relaxed);
                    }
                }
                ui.add_space(2.0);
                for (k, v) in [
                    ("Câmera:", "tira uma foto pela webcam"),
                    ("Vídeo curto:", "deslizar para cima = próximo (seta para baixo)"),
                    ("", "deslizar para baixo = anterior (seta para cima)"),
                    ("", "toque = pausar/continuar (espaço)"),
                    ("Assistente de voz:", "abre a busca do sistema"),
                ] {
                    ui.horizontal_wrapped(|ui| {
                        if !k.is_empty() {
                            ui.label(RichText::new(k).color(pal.text2));
                        }
                        ui.label(v);
                    });
                }
                for (m, ok) in &self.remote_last {
                    ui.label(RichText::new(m).size(12.0).color(if *ok { pal.text2 } else { ERR_RED }));
                }
                if ui.button("Abrir pasta de fotos").clicked() {
                    let _ = std::process::Command::new("xdg-open").arg(remote::photo_dir()).spawn();
                }
            });
        });
    }

    fn dialogs(&mut self, ctx: &egui::Context) {
        let Some(which) = self.confirm.as_ref() else { return };
        let (title, text) = match which {
            Confirm::PowerOff => ("Desligar", "Confirmar desligamento do fone?"),
            Confirm::Reboot => ("Reiniciar", "Confirmar reinício do fone?"),
            Confirm::Reset => ("Restauração de fábrica", "Confirmar restauração de fábrica? Todos os ajustes do fone voltam ao padrão."),
            Confirm::Forget => ("Esquecer fone", "Confirmar exclusão do dispositivo? O programa deixa de reconectar sozinho."),
        };
        let mut answer = None;
        egui::Window::new(title).collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO).show(ctx, |ui| {
            ui.label(text);
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button("Cancelar").clicked() {
                    answer = Some(false);
                }
                if ui.add(egui::Button::new(RichText::new("Confirmar").color(Color32::WHITE)).fill(PRIMARY)).clicked() {
                    answer = Some(true);
                }
            });
        });
        match answer {
            Some(true) => {
                match self.confirm.take().unwrap() {
                    Confirm::PowerOff => self.send(p::CODE_CONTROL, vec![p::ACT_POWER_OFF], "Desligar", Change::None),
                    Confirm::Reboot => self.send(p::CODE_CONTROL, vec![p::ACT_REBOOT], "Reiniciar", Change::None),
                    Confirm::Reset => self.send(p::CODE_CONTROL, vec![p::ACT_FACTORY_RESET], "Restauração de fábrica", Change::None),
                    Confirm::Forget => {
                        store_saved(None);
                        self.saved = None;
                        self.link.send(Cmd::Disconnect);
                    }
                }
            }
            Some(false) => self.confirm = None,
            None => {}
        }
    }
}

/// `--diagnostico`: procura, conecta ao primeiro fone e mostra cada passo no terminal.
fn diagnose() {
    let (tx, rx) = channel();
    let link = Link::start(tx, || {});
    link.send(Cmd::Scan);
    let start = std::time::Instant::now();
    let mut asked = false;
    while start.elapsed() < std::time::Duration::from_secs(60 + std::env::var("DIAG_LISTEN").ok().and_then(|v| v.parse::<u64>().ok()).unwrap_or(0)) {
        let Ok(ev) = rx.recv_timeout(std::time::Duration::from_millis(500)) else { continue };
        println!("{ev:?}");
        match ev {
            Event::Found { id, mac, .. } if !asked => {
                asked = true;
                link.send(Cmd::Connect { id, scan_mac: Some(mac) });
            }
            Event::Connected { .. } => {
                std::thread::sleep(std::time::Duration::from_secs(2));
                // Teste de comando sem efeito: reenvia o equalizador Pop (já em uso no teste).
                if std::env::var_os("DIAG_EQ_POP").is_some() {
                    link.send(Cmd::Send { code: p::CODE_SETTING, payload: p::set_u8(p::SET_EQ, 1), label: "Equalizador Pop".into() });
                }
                std::thread::sleep(std::time::Duration::from_secs(3));
                // DIAG_LISTEN=segundos: fica conectado mostrando tudo o que o fone mandar.
                if let Some(secs) = std::env::var("DIAG_LISTEN").ok().and_then(|v| v.parse::<u64>().ok()) {
                    let until = std::time::Instant::now() + std::time::Duration::from_secs(secs);
                    while std::time::Instant::now() < until {
                        if let Ok(ev) = rx.recv_timeout(std::time::Duration::from_millis(500)) {
                            println!("{:?} {ev:?}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0));
                        }
                    }
                }
                while let Ok(ev) = rx.try_recv() {
                    println!("{ev:?}");
                }
                link.send(Cmd::Disconnect);
                std::thread::sleep(std::time::Duration::from_millis(500));
                return;
            }
            Event::Disconnected(_) if asked => return,
            _ => {}
        }
    }
    println!("tempo esgotado");
}

/// Ícone da janela: o mesmo PNG do atalho do Linux, embutido no programa.
fn window_icon() -> Option<egui::IconData> {
    let png = include_bytes!("../assets/controle-fone.png");
    let img = image::load_from_memory_with_format(png, image::ImageFormat::Png).ok()?.into_rgba8();
    let (width, height) = img.dimensions();
    Some(egui::IconData { rgba: img.into_raw(), width, height })
}

fn main() -> eframe::Result<()> {
    if std::env::args().any(|a| a == "--version" || a == "-V") {
        println!("controle-fone {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    #[cfg(target_os = "linux")]
    if std::env::args().any(|a| a == "--diagnostico-controles") {
        // Verifica as peças dos controles do estojo sem precisar tocar no estojo.
        let t = std::fs::read_to_string("/proc/bus/input/devices").unwrap_or_default();
        println!("dispositivo do fone: {:?}", remote::find_device(&t));
        println!("webcam: {:?}", remote::webcam());
        println!("pasta de fotos: {}", remote::photo_dir().display());
        println!("teclado virtual: {}", remote::Keyboard::open().map(|_| "ok".to_string()).unwrap_or_else(|e| e));
        if std::env::var("DIAG_TECLA").is_ok() {
            if let Ok(mut k) = remote::Keyboard::open() {
                std::thread::sleep(std::time::Duration::from_secs(3));
                println!("tecla: {:?}", k.tap(remote::KEY_RIGHT));
                std::thread::sleep(std::time::Duration::from_secs(1));
            }
        }
        if std::env::var("DIAG_FOTO").is_ok() {
            println!("foto: {:?}", remote::take_photo());
        }
        return Ok(());
    }
    if std::env::args().any(|a| a == "--diagnostico") {
        diagnose();
        return Ok(());
    }
    let shot = shot::Shot::from_args();
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Controle do Fone")
        .with_inner_size([1040.0, 720.0])
        .with_min_inner_size([760.0, 520.0]);
    // Mesmo nome do atalho controle-fone.desktop: no Wayland é o que liga a janela ao ícone.
    // Só no Wayland, porque no X11 o egui trocaria o WM_CLASS que o programa sempre teve.
    #[cfg(target_os = "linux")]
    if std::env::var_os("WAYLAND_DISPLAY").is_some() {
        viewport = viewport.with_app_id("controle-fone");
    }
    if let Some(icon) = window_icon() {
        viewport = viewport.with_icon(icon);
    }
    if shot.is_some() {
        viewport = viewport.with_active(false);
        #[cfg(target_os = "windows")]
        {
            viewport = viewport.with_window_level(egui::WindowLevel::AlwaysOnBottom);
        }
    }
    let shooting = shot.is_some();
    // Na captura, sem esperar o vsync: uma janela coberta no Wayland deixa de receber quadros.
    let options = eframe::NativeOptions { viewport, run_and_return: true, vsync: !shooting, ..Default::default() };
    let result = eframe::run_native("Controle do Fone", options, Box::new(move |cc| Ok(Box::new(App::new(cc, shot)))));
    // No Windows não há console para mostrar o erro: sem isto o programa fecharia sem aviso.
    #[cfg(windows)]
    if let (Err(e), false) = (&result, shooting) {
        error_box(&format!(
            "Não foi possível abrir a janela do programa.\n\n\
             Ele precisa de uma placa de vídeo com OpenGL 2.0 ou mais novo (máquinas virtuais e acesso \
             remoto às vezes não têm). Instalar ou atualizar o driver da placa de vídeo pode resolver.\n\n\
             Detalhe técnico: {e}"
        ));
    }
    result
}

/// Caixa de mensagem de erro do Windows (o programa roda sem console).
#[cfg(windows)]
fn error_box(text: &str) {
    #[link(name = "user32")]
    extern "system" {
        fn MessageBoxW(hwnd: *mut std::ffi::c_void, text: *const u16, caption: *const u16, kind: u32) -> i32;
    }
    const MB_ICONERROR: u32 = 0x10; // ícone de erro, só com o botão OK
    let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
    let (text, title) = (wide(text), wide("Controle do Fone"));
    // SAFETY: as duas strings UTF-16 terminam em zero e vivem até a chamada voltar.
    unsafe {
        MessageBoxW(std::ptr::null_mut(), text.as_ptr(), title.as_ptr(), MB_ICONERROR);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn window_icon_decodes() {
        let icon = super::window_icon().expect("o PNG embutido deve abrir");
        assert_eq!((icon.width, icon.height), (256, 256));
        assert_eq!(icon.rgba.len(), 256 * 256 * 4);
    }
}
