//! Opção `--screenshot <arquivo.png>`: desenha ~120 quadros, salva a imagem da
//! janela em PNG e fecha o programa.

use eframe::egui;
use std::path::PathBuf;

pub struct Shot {
    pub path: PathBuf,
    frames: u32,
    requested: bool,
    done: bool,
}

impl Shot {
    pub fn from_args() -> Option<Shot> {
        let args: Vec<String> = std::env::args().collect();
        let pos = args.iter().position(|a| a == "--screenshot")?;
        let path = args.get(pos + 1).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("screenshot.png"));
        Some(Shot { path, frames: 0, requested: false, done: false })
    }

    /// Chamar a cada quadro. Pede a foto depois de 120 quadros e salva quando ela chega.
    pub fn tick(&mut self, ctx: &egui::Context) {
        if self.done {
            return;
        }
        self.frames += 1;
        if std::env::var_os("SHOT_DEBUG").is_some() && self.frames % 20 == 0 { eprintln!("quadro {}", self.frames); }
        // Continua desenhando mesmo sem foco.
        ctx.request_repaint();

        let mut got: Option<std::sync::Arc<egui::ColorImage>> = None;
        ctx.input(|i| {
            for ev in &i.raw.events {
                if let egui::Event::Screenshot { image, .. } = ev {
                    got = Some(image.clone());
                }
            }
        });
        if let Some(img) = got {
            if let Err(e) = save_png(&self.path, &img) {
                eprintln!("não foi possível salvar a captura: {e}");
            }
            self.done = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        if self.frames >= 120 && !self.requested {
            self.requested = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::default()));
        }
        // Segurança: se a foto nunca vier, fecha mesmo assim.
        if self.frames > 600 {
            eprintln!("a captura não chegou; fechando");
            self.done = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}

fn save_png(path: &PathBuf, img: &egui::ColorImage) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        if !dir.as_os_str().is_empty() {
            let _ = std::fs::create_dir_all(dir);
        }
    }
    let [w, h] = img.size;
    let mut raw = Vec::with_capacity(w * h * 4);
    for p in &img.pixels {
        raw.extend_from_slice(&[p.r(), p.g(), p.b(), 255]);
    }
    let buf = image::RgbaImage::from_raw(w as u32, h as u32, raw).ok_or("tamanho inválido")?;
    buf.save(path).map_err(|e| e.to_string())
}
