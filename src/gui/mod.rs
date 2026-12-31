//! Window: Rigol DHO800 layout with a dark oscilloscope look.
//! It does not control the device: it is a client of the service, like the CLI and MCP.

mod dialogs;
mod fft;
mod link;
mod plot;
mod widgets;
mod xy;

use crate::config::{Config, Slope, Sweep, CH};
use crate::engine::Run;
use crate::measure::{self, Src};
use crate::service::FrameReq;
use crate::units::{self, format as si};
use crate::{tr, trf};
use dialogs::Dlg;
use eframe::egui::{self, pos2, vec2, Align2, Color32, FontId, Key, Rect, RichText, Sense, Stroke, Ui};
use link::{Frame, Link};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};
use widgets::*;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Drag {
    /// Clicked the background; direction not known yet.
    Pending,
    Time,
    Vertical(usize),
    Zero(usize),
    MathZero,
    Level,
    LevelLow,
    CursorT(usize),
    CursorV(usize),
}

/// What belongs only to the window; the rest lives in the service.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Prefs {
    medidas: Vec<String>,
    pares: Vec<String>,
    estatistica: bool,
    persistencia: bool,
    cursores: bool,
    cursores_v: bool,
    cursor_t: [f64; 2],
    /// In divisions from the center.
    cursor_v: [f64; 2],
    /// "", "A+B", "A-B" or "A*B".
    conta: String,
    conta_escala: f64,
    conta_posicao: f64,
    #[serde(rename = "espectro")]
    fft: fft::Fft,
    #[serde(rename = "tela_xy")]
    xy: xy::Xy,
    /// Interface size, trace thickness and grid brightness (1 = normal).
    tamanho: f32,
    traco: f32,
    grade: f32,
    /// Marks each sample when there is room.
    pontos: bool,
    /// How many screens persistence keeps.
    telas: usize,
    /// Where to save images and CSV; empty = Pictures and Documents.
    pasta: String,
    decodificar: bool,
    protocolo: String,
    dec_canal: String,
    baud: f64,
    bits: usize,
    paridade: String,
    invertida: bool,
    dec_descida: bool,
    lsb_primeiro: bool,
    gerador_hz: f64,
    gerador_forma: String,
}

impl Default for Prefs {
    fn default() -> Self {
        Prefs {
            medidas: measure::DEFAULT.map(String::from).to_vec(),
            pares: vec![],
            estatistica: false,
            persistencia: false,
            cursores: false,
            cursores_v: false,
            cursor_t: [-1e-3, 1e-3],
            cursor_v: [1.0, -1.0],
            conta: String::new(),
            conta_escala: 1.0,
            conta_posicao: 0.0,
            fft: Default::default(),
            xy: Default::default(),
            tamanho: 1.0,
            traco: 1.0,
            grade: 1.0,
            pontos: true,
            telas: 24,
            pasta: String::new(),
            decodificar: false,
            protocolo: "uart".into(),
            dec_canal: "A".into(),
            baud: 0.0,
            bits: 8,
            paridade: "nenhuma".into(),
            invertida: false,
            dec_descida: false,
            lsb_primeiro: false,
            gerador_hz: 1000.0,
            gerador_forma: "senoidal".into(),
        }
    }
}

#[derive(Clone, Default)]
struct Stat {
    n: u64,
    sum: f64,
    min: f64,
    max: f64,
}

struct App {
    link: Link,
    cfg: Config,
    /// The latest one the service has, as far as the window knows.
    sent: Config,
    frame: Option<Arc<Frame>>,
    history: VecDeque<Arc<Frame>>,
    polled: HashMap<String, Result<Value, String>>,
    error: Option<String>,
    /// Until when to ignore the settings in the frames (ours are still on the way).
    hold: Instant,
    sel: usize,
    drag: Option<Drag>,
    moved: egui::Vec2,
    level_seen: Instant,
    prefs: Prefs,
    saved: Prefs,
    saved_at: Instant,
    cols: usize,
    fft: fft::State,
    xy: xy::State,
    /// Instant under the mouse when the menu opened.
    menu_at: f64,
    /// Image requested and how many frames to wait for the menus to leave it.
    shot: Option<(std::path::PathBuf, u8)>,
    toasts: Vec<(Instant, String, bool)>,
    dlg: Option<Dlg>,
    stats: HashMap<String, Stat>,
    stats_id: u64,
    form: dialogs::Form,
    sim: bool,
    first: bool,
}

fn prefs_file() -> Option<std::path::PathBuf> {
    let d = std::env::var_os("LOTOARCH_CONFIG").map(std::path::PathBuf::from).or_else(|| dirs::config_dir().map(|d| d.join("lotoarch")))?;
    Some(d.join("janela.json"))
}

pub fn run(sim: bool) -> Result<(), String> {
    let icon = icon();
    let vp = egui::ViewportBuilder::default().with_title(if sim { tr!("LotoArch (simulado)", "LotoArch (simulated)") } else { "LotoArch" }).with_app_id("lotoarch").with_inner_size([1600.0, 900.0]).with_min_inner_size([900.0, 560.0]).with_icon(icon);
    let opt = eframe::NativeOptions { viewport: vp, ..Default::default() };
    eframe::run_native("lotoarch", opt, Box::new(move |cc| Ok(Box::new(App::new(&cc.egui_ctx, sim))))).map_err(|e| e.to_string())
}

/// Yellow square wave on a dark background.
fn icon() -> egui::IconData {
    let n = 64usize;
    let mut rgba = Vec::with_capacity(n * n * 4);
    for y in 0..n {
        for x in 0..n {
            let high = (x / 16) % 2 == 1;
            let on = (if high { y.abs_diff(18) < 3 } else { y.abs_diff(45) < 3 }) || (x > 8 && x % 16 < 5 && x > 14 && (16..48).contains(&y));
            let c = if on && (5..59).contains(&x) { crate::render::CHANNEL[0] } else { crate::render::BG };
            rgba.extend([c.0, c.1, c.2, 255]);
        }
    }
    egui::IconData { rgba, width: n as u32, height: n as u32 }
}

impl App {
    fn new(ctx: &egui::Context, sim: bool) -> App {
        style(ctx);
        let prefs: Prefs = prefs_file().and_then(|p| std::fs::read_to_string(p).ok()).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
        let now = Instant::now();
        App {
            link: Link::new(ctx.clone(), sim),
            cfg: Config::default(),
            sent: Config::default(),
            frame: None,
            history: VecDeque::new(),
            polled: HashMap::new(),
            error: None,
            hold: now,
            sel: 0,
            drag: None,
            moved: egui::Vec2::ZERO,
            level_seen: now - Duration::from_secs(10),
            saved: prefs.clone(),
            prefs,
            saved_at: now,
            cols: 1000,
            fft: Default::default(),
            xy: Default::default(),
            menu_at: 0.0,
            shot: None,
            toasts: vec![],
            dlg: None,
            stats: HashMap::new(),
            stats_id: 0,
            form: Default::default(),
            sim,
            first: true,
        }
    }

    fn math_src(&self) -> Option<(Src, &str)> {
        if self.prefs.conta.is_empty() || self.cfg.logica {
            return None;
        }
        Src::parse(&self.prefs.conta).ok().map(|s| (s, self.prefs.conta.as_str()))
    }
    fn running(&self) -> Run {
        self.frame.as_ref().map(|f| f.head.execucao).unwrap_or(Run::Rodando)
    }
    fn status(&self, k: &str) -> &Value {
        self.frame.as_ref().map(|f| &f.head.status[k]).unwrap_or(&Value::Null)
    }
    fn toast(&mut self, t: impl Into<String>, bad: bool) {
        self.toasts.push((Instant::now(), t.into(), bad));
    }

    /// Picks up what the threads brought.
    fn sync(&mut self) {
        let (frame, replies, pending) = {
            let mut g = self.link.lock();
            self.error = g.error.clone();
            self.polled = g.polled.clone();
            (g.frame.clone(), std::mem::take(&mut g.replies), g.pending)
        };
        for (tag, r) in replies {
            self.hold = Instant::now() + Duration::from_millis(150);
            match r {
                Err(e) => {
                    self.toast(e, true);
                    // go back to what the service has
                    self.hold = Instant::now();
                    self.sent = Config::default();
                    self.sent.tempo.escala = -1.0;
                }
                Ok(v) => self.reply(&tag, v),
            }
        }
        let Some(f) = frame else { return };
        // the language lives in the service: it applies to all clients
        crate::lang::set(f.head.ingles);
        let seq = |f: &Frame| f.head.captura.as_ref().map(|c| c.seq);
        let new = self.frame.as_ref().is_none_or(|o| seq(o) != seq(&f));
        if new {
            if let Some(o) = self.frame.take().filter(|_| self.prefs.persistencia) {
                self.history.push_back(o);
            }
            while self.history.len() > if self.prefs.persistencia { self.prefs.telas } else { 0 } {
                self.history.pop_front();
            }
        }
        // change made by another client (CLI, MCP)
        if pending == 0 && Instant::now() > self.hold && f.head.cfg != self.sent {
            self.cfg = f.head.cfg.clone();
            self.sent = self.cfg.clone();
            self.history.clear();
            if self.first {
                self.sel = if self.cfg.a.ligado { 0 } else { 1 };
                self.first = false;
            }
        }
        self.frame = Some(f);
        self.collect_stats();
    }

    fn reply(&mut self, tag: &str, v: Value) {
        if let Ok(c) = Config::deserialize(&v["configuracao"])
            && tag != "cfg"
        {
            self.cfg = c.clone();
            self.sent = c;
            self.history.clear();
            if tag == "auto" {
                // the signal changed: the graphs adjust to it too
                self.fft.auto = fft::Auto::X;
                self.xy.auto = Some(Instant::now());
                self.sel = if self.cfg.a.ligado { 0 } else { 1 };
            }
        }
        // the window already shows on screen what "configurar" and "unica" would warn about
        if let Some(a) = v["avisos"].as_array()
            && !["cfg", "unica"].contains(&tag)
        {
            for x in a {
                self.toast(x.as_str().unwrap_or(""), true);
            }
        }
        match tag {
            "arquivo" => self.toast(trf!("gravado: {}", "saved: {}", v["arquivo"].as_str().unwrap_or("")), false),
            "calibrar" => self.toast(tr!("ajuste guardado", "adjustment saved"), false),
            "nomes" => self.form.names = v["nomes"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect(),
            "gerador" => self.form.gen_on = v["ligado"].as_bool().unwrap_or(false),
            _ => {}
        }
    }

    fn collect_stats(&mut self) {
        for tag in ["medir", "pares"] {
            let Some(Ok(v)) = self.polled.get(tag) else { continue };
            let id = v["captura"]["id"].as_u64().unwrap_or(0);
            if tag == "medir" {
                if id == self.stats_id {
                    return;
                }
                self.stats_id = id;
            }
            for m in v["medidas"].as_array().into_iter().flatten() {
                let Some(x) = m["valor"].as_f64() else { continue };
                let k = format!("{}{}", m["fonte"].as_str().unwrap_or(""), m["medida"].as_str().unwrap_or(""));
                let s = self.stats.entry(k).or_insert(Stat { n: 0, sum: 0.0, min: x, max: x });
                (s.n, s.sum, s.min, s.max) = (s.n + 1, s.sum + x, s.min.min(x), s.max.max(x));
            }
        }
    }

    /// Sends the service what changed in this frame and says what the window wants to receive.
    fn flush(&mut self) {
        if self.sent.tempo.escala > 0.0 {
            self.fft_memory();
        }
        if self.cfg != self.sent && self.sent.tempo.escala > 0.0 {
            let mut m = serde_json::Map::new();
            let (c, s) = (&self.cfg, &self.sent);
            if c.a != s.a {
                m.insert("A".into(), json!(c.a));
            }
            if c.b != s.b {
                m.insert("B".into(), json!(c.b));
            }
            if c.tempo != s.tempo {
                m.insert("tempo".into(), json!(c.tempo));
            }
            if c.trigger != s.trigger {
                m.insert("trigger".into(), json!(c.trigger));
                if c.trigger.nivel != s.trigger.nivel || c.trigger.nivel_baixo != s.trigger.nivel_baixo {
                    self.level_seen = Instant::now();
                }
            }
            if c.logica != s.logica {
                m.insert("logica".into(), json!(c.logica));
            }
            if c.tempo != s.tempo || c.a.escala != s.a.escala || c.b.escala != s.b.escala {
                self.history.clear();
            }
            self.link.send("cfg", "configurar", Value::Object(m));
            self.sent = self.cfg.clone();
            self.stats.clear();
            self.fft.gen_id += 1;
        }
        let (de, ate) = self.screen();
        let mut polls = vec![];
        let span = |mut v: Value| {
            v["de"] = json!(de);
            v["ate"] = json!(ate);
            v
        };
        let mut src: Vec<&str> = (0..2).filter(|i| self.cfg.ch(*i).ligado && !(self.cfg.logica && *i == 1)).map(|i| CH[i]).collect();
        if let Some((_, n)) = self.math_src() {
            src.push(n);
        }
        if !src.is_empty() && !self.prefs.medidas.is_empty() {
            polls.push(("medir".into(), "medir".into(), span(json!({"canal": src.join(","), "medidas": self.prefs.medidas.join(",")}))));
        }
        if !self.prefs.pares.is_empty() && !self.cfg.logica {
            polls.push(("pares".into(), "medir".into(), span(json!({"canal": "A", "canal_b": "B", "medidas": self.prefs.pares.join(",")}))));
        }
        if self.prefs.fft.on && !self.prefs.xy.on {
            let mut a = span(self.fft_request());
            if self.prefs.fft.amostras > 0 {
                (a["de"], a["ate"]) = (json!(-1e9), json!(1e9));
            }
            polls.push(("espectro".into(), "espectro".into(), a));
        }
        if self.prefs.xy.on && !self.cfg.logica {
            let [x, y] = self.xy_axes().map(|i| CH[i]);
            polls.push(("fase".into(), "medir".into(), span(json!({"canal": x, "canal_b": y, "medidas": "fase_ss,fase_dd"}))));
        }
        if self.prefs.decodificar {
            let p = &self.prefs;
            let mut a = json!({"protocolo": p.protocolo, "canal": p.dec_canal});
            if p.protocolo == "uart" {
                (a["paridade"], a["invertida"], a["bits"]) = (json!(p.paridade), json!(p.invertida), json!(p.bits));
                if p.baud > 0.0 {
                    a["baud"] = json!(p.baud);
                }
            }
            if p.protocolo == "spi" {
                (a["borda"], a["lsb_primeiro"], a["bits"]) = (json!(if p.dec_descida { "descida" } else { "subida" }), json!(p.lsb_primeiro), json!(p.bits));
            }
            polls.push(("decodificar".into(), "decodificar".into(), span(a)));
        }
        let mut g = self.link.lock();
        g.polled.retain(|k, _| polls.iter().any(|p: &(String, String, Value)| p.0 == *k));
        g.polls = polls;
        g.req = FrameReq { de, ate, colunas: self.cols, conta: self.prefs.conta.clone(), xy: self.prefs.xy.on, ..Default::default() };
        drop(g);
        if self.prefs != self.saved && self.saved_at.elapsed() > Duration::from_secs(1) {
            self.save_prefs();
        }
    }

    fn save_prefs(&mut self) {
        self.saved = self.prefs.clone();
        self.saved_at = Instant::now();
        if let Some(p) = prefs_file() {
            let _ = p.parent().map(std::fs::create_dir_all);
            let _ = std::fs::write(p, serde_json::to_string_pretty(&self.prefs).unwrap_or_default());
        }
    }

    // -------------------------------------------------------------- actions

    fn act(&mut self, tool: &str) {
        self.link.send(tool, tool, json!({}));
    }
    fn toggle_run(&mut self) {
        self.act(if self.running() == Run::Parado { "rodar" } else { "parar" });
    }
    fn single(&mut self) {
        // without holding up the command queue: arm and move on
        self.link.send("unica", "unica", json!({"espera": 0.1}));
    }
    fn scale_channel(&mut self, ch: usize, dir: i32) {
        let q = self.cfg.ch_mut(ch);
        let v = stepped(q.escala, dir.signum(), Step::Decade).clamp(1e-3 * q.ponta, 10.0 * q.ponta);
        // zero stays where it is on screen
        q.posicao *= v / q.escala;
        q.escala = v;
    }
    /// `at`: instant under the mouse, which stays still when the capture is frozen.
    fn zoom_time(&mut self, dir: i32, at: Option<f64>) {
        let t = &mut self.cfg.tempo;
        let v = stepped(t.escala, dir.signum(), Step::Decade).clamp(5e-8, 10.0);
        if let Some(at) = at.filter(|_| self.frame.as_ref().is_some_and(|f| f.head.execucao == Run::Parado)) {
            t.posicao = at + (t.posicao - at) * v / t.escala;
        } else {
            t.posicao *= v / t.escala;
        }
        t.escala = v;
    }
    fn level_half(&mut self) {
        let s = self.cfg.trigger.fonte;
        match (self.status("visto")[s][0].as_f64(), self.status("visto")[s][1].as_f64()) {
            (Some(a), Some(b)) => self.cfg.trigger.nivel = ((a + b) / 2.0 * 1e4).round() / 1e4,
            _ => self.toast(tr!("ainda não vi o sinal deste canal", "no signal seen on this channel yet"), true),
        }
    }
    /// Span on screen.
    fn screen(&self) -> (f64, f64) {
        let (t, w) = (self.cfg.tempo.posicao, self.cfg.window());
        (t - w / 2.0, t + w / 2.0)
    }
    /// New name, with date and time, in the chosen folder.
    fn new_file(&mut self, kind: &str, ext: &str) -> Option<std::path::PathBuf> {
        let own = self.prefs.pasta.trim();
        let dir = if own.is_empty() {
            let d = if ext == "png" { dirs::picture_dir() } else { dirs::document_dir() };
            d.or_else(dirs::home_dir).unwrap_or_else(|| "/tmp".into())
        } else if let Some(rest) = own.strip_prefix("~/") {
            dirs::home_dir().unwrap_or_default().join(rest)
        } else {
            own.into()
        };
        if !dir.is_absolute() || !dir.is_dir() {
            self.toast(trf!("a pasta {} não existe: confira nas configurações", "folder {} does not exist: check the settings", dir.display()), true);
            return None;
        }
        let now = chrono::Local::now().format("%Y%m%d-%H%M%S");
        let kind = if kind.is_empty() { String::new() } else { format!("{kind}-") };
        Some(dir.join(format!("lotoarch-{kind}{now}.{ext}")))
    }
    /// The window as it is, with FFT, XY and measurements, without the open dialog.
    fn save_image(&mut self) {
        if let Some(f) = self.new_file("", "png") {
            self.dlg = None;
            self.shot = Some((f, 3));
        }
    }
    fn save_csv(&mut self) {
        let Some(f) = self.new_file("", "csv") else { return };
        let (de, ate) = self.screen();
        self.link.send("arquivo", "salvar", json!({"arquivo": f, "nova": false, "de": de, "ate": ate}));
    }
    fn take_shot(&mut self, ctx: &egui::Context) {
        let Some((f, wait)) = &mut self.shot else { return };
        ctx.request_repaint();
        if *wait > 0 {
            *wait -= 1;
            return;
        }
        let (f, shared, ctx2) = (f.clone(), self.link.shared(), ctx.clone());
        self.shot = None;
        ctx.request_screenshot(move |img| {
            let [w, h] = img.resolution();
            let rgba: Vec<u8> = img.pixels().iter().flat_map(|c| [c.r(), c.g(), c.b(), 255]).collect();
            std::thread::spawn(move || {
                let png = tiny_skia::IntSize::from_wh(w as u32, h as u32).and_then(|s| tiny_skia::Pixmap::from_vec(rgba, s)).and_then(|p| p.encode_png().ok());
                let r = match png {
                    Some(b) => std::fs::write(&f, b).map(|_| json!({"arquivo": f})).map_err(|e| trf!("não consegui gravar {}: {e}", "could not write {}: {e}", f.display())),
                    None => Err(tr!("não consegui capturar a janela", "could not capture the window").into()),
                };
                Link::note(&shared, "arquivo", r);
                ctx2.request_repaint();
            });
        });
    }
    fn clear(&mut self) {
        self.stats.clear();
        self.history.clear();
        self.fft.gen_id += 1;
    }

    fn keys(&mut self, ctx: &egui::Context) {
        if ctx.text_edit_focused() {
            return;
        }
        // a clicked button does not keep focus: otherwise Space would press it again
        if ctx.input(|i| i.pointer.any_released())
            && let Some(id) = ctx.memory(|m| m.focused())
        {
            ctx.memory_mut(|m| m.surrender_focus(id));
        }
        // the modifiers of the event itself: those of the frame may already be released
        let pressed: Vec<_> = ctx.input(|i| i.events.iter().filter_map(|e| if let egui::Event::Key { key, pressed: true, modifiers, .. } = e { Some((*key, *modifiers)) } else { None }).collect());
        for (k, m) in pressed {
            if m.ctrl {
                let z = self.prefs.tamanho;
                match k {
                    Key::S => self.save_image(),
                    Key::Plus | Key::Equals => self.prefs.tamanho = (z + 0.1).min(2.5),
                    Key::Minus => self.prefs.tamanho = (z - 0.1).max(0.7),
                    Key::Num0 => self.prefs.tamanho = 1.0,
                    Key::Comma => self.open(Dlg::Settings),
                    _ => {}
                }
                continue;
            }
            let fine = if m.shift { 0.1 } else { 1.0 };
            match k {
                Key::Space => self.toggle_run(),
                Key::S => self.single(),
                Key::A => self.act("auto"),
                Key::F => self.act("forcar"),
                Key::C => self.clear(),
                Key::Num1 => self.click_channel(0),
                Key::Num2 => self.click_channel(1),
                Key::Num5 => self.level_half(),
                Key::Plus | Key::Equals => self.zoom_time(-1, None),
                Key::Minus => self.zoom_time(1, None),
                Key::ArrowLeft => self.cfg.tempo.posicao -= self.cfg.tempo.escala * fine,
                Key::ArrowRight => self.cfg.tempo.posicao += self.cfg.tempo.escala * fine,
                Key::Home => self.cfg.tempo.posicao = 0.0,
                Key::ArrowUp | Key::ArrowDown => {
                    let d = if k == Key::ArrowUp { 1.0 } else { -1.0 };
                    if m.alt {
                        self.cfg.trigger.nivel += d * fine * self.cfg.ch(self.cfg.trigger.fonte).escala / 5.0;
                    } else {
                        let q = self.cfg.ch_mut(self.sel);
                        q.posicao += d * fine * q.escala;
                    }
                }
                Key::PageUp => self.scale_channel(self.sel, 1),
                Key::PageDown => self.scale_channel(self.sel, -1),
                Key::Num0 => self.cfg.ch_mut(self.sel).posicao = 0.0,
                Key::E => {
                    self.cfg.trigger.borda = match self.cfg.trigger.borda {
                        Slope::Subida => Slope::Descida,
                        Slope::Descida => Slope::Ambas,
                        Slope::Ambas => Slope::Subida,
                    }
                }
                Key::M => self.open(Dlg::Measures),
                Key::U => self.toggle_cursors(),
                Key::H => self.open(Dlg::Math),
                Key::T => self.open(Dlg::Trigger),
                Key::O => self.open(Dlg::Time),
                Key::P => self.prefs.persistencia ^= true,
                Key::X => self.toggle_xy(),
                Key::V => self.toggle_fft(),
                Key::D => self.open(Dlg::Decode),
                Key::F1 => self.open(Dlg::Help),
                Key::F11 => {
                    let f = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!f));
                }
                Key::Escape => self.dlg = None,
                _ => {}
            }
        }
    }

    fn open(&mut self, d: Dlg) {
        self.dlg = if self.dlg == Some(d) { None } else { Some(d) };
        if d == Dlg::Files && self.dlg.is_some() {
            self.link.send("nomes", "configuracao", json!({}));
        }
    }
    fn toggle_cursors(&mut self) {
        self.prefs.cursores ^= true;
        if self.prefs.cursores {
            // are born inside the screen
            let t = &self.cfg.tempo;
            self.prefs.cursor_t = [t.posicao - 2.0 * t.escala, t.posicao + 2.0 * t.escala];
            self.prefs.cursor_v = [1.0, -1.0];
        }
    }
    /// As in the Rigol: off → turns on; on → selects; selected → opens the menu.
    fn click_channel(&mut self, ch: usize) {
        if !self.cfg.ch(ch).ligado {
            self.cfg.ch_mut(ch).ligado = true;
            self.sel = ch;
        } else if self.sel != ch {
            self.sel = ch;
        } else {
            self.open(Dlg::Channel);
        }
        if self.dlg == Some(Dlg::Channel) {
            self.form.ch = self.sel;
        }
    }

    // -------------------------------------------------------------- bars

    fn top_bar(&mut self, ui: &mut Ui) {
        let full = ui.available_rect_before_wrap();
        let g = Rect::from_min_size(pos2(full.right() - 34.0, full.top()), vec2(34.0, 30.0));
        if gear(ui, g, self.dlg == Some(Dlg::Settings)).on_hover_text(tr!("Configurações (Ctrl+,)", "Settings (Ctrl+,)")).clicked() {
            self.open(Dlg::Settings);
        }
        let room = Rect::from_min_max(full.min, pos2(full.right() - 44.0, full.max.y));
        ui.scope_builder(egui::UiBuilder::new().max_rect(room), |ui| self.top_buttons(ui));
    }

    fn top_buttons(&mut self, ui: &mut Ui) {
        let cap = self.frame.as_ref().and_then(|f| f.head.captura.clone());
        let run = self.running();
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("LotoArch").size(20.0).strong().color(CHANNEL[0]));
            let live = self.status("conectado").as_bool().unwrap_or(false);
            let recent = cap.as_ref().is_some_and(|c| c.trigger);
            let (t, col) = match run {
                _ if !live => (tr!("SEM USB", "NO USB"), WARN),
                Run::Parado => (tr!("PARADO", "STOPPED"), WARN),
                Run::Unica => (tr!("ARMADO", "ARMED"), TRIG),
                Run::Rodando if cap.as_ref().is_some_and(|c| c.rolando) => (tr!("ROLANDO", "ROLLING"), OK),
                Run::Rodando if recent => (tr!("DISPARO", "TRIG'D"), OK),
                Run::Rodando if self.cfg.trigger.modo == Sweep::Normal => (tr!("ESPERA", "WAIT"), TRIG),
                Run::Rodando => ("AUTO", TRIG),
            };
            let (r, _) = ui.allocate_exact_size(vec2(92.0, 30.0), Sense::hover());
            ui.painter().rect_filled(r, 4.0, col.gamma_multiply(0.2));
            ui.painter().text(r.center(), Align2::CENTER_CENTER, t, FontId::proportional(16.0), col);

            let tb = &self.cfg.tempo;
            let r = readout(ui, "H", &format!("{}/div", si(tb.escala, "s", 3)), TEXT).on_hover_text(tr!("Tempo por divisão. Roda do mouse muda; clique abre (O)", "Time per division. Wheel changes it; click opens the menu (O)"));
            let k = wheel(ui, &r);
            if k != 0 {
                self.zoom_time(-k, None);
            }
            if r.clicked() {
                self.open(Dlg::Time);
            }
            let plan = self.cfg.plan();
            let (fs, n) = cap.as_ref().filter(|_| run == Run::Parado).map(|c| (c.fs, c.amostras)).unwrap_or((plan.rate.hz(), plan.total));
            let burst = fs > 1e7;
            let r = readout(ui, "A", &format!("{}  {} {}pts", if burst { tr!("RAJADA", "BURST") } else { tr!("CONTÍNUO", "STREAM") }, si(fs, "S/s", 3), si(n as f64, "", 3)), if burst { TRIG } else { OK });
            if r.on_hover_text(if burst {
                tr!("Rajada: 48 MS/s em blocos de 42,7 µs. Boa para bordas de sinal que se repete;\num evento raro quase sempre escapa.", "Burst: 48 MS/s in 42.7 µs blocks. Good for edges of a repeating signal;\na rare event almost always slips through.")
            } else {
                tr!("Contínuo: nenhuma amostra se perde, então nenhum evento de trigger escapa.", "Stream: no sample is lost, so no trigger event slips through.")
            })
            .clicked()
            {
                self.open(Dlg::Time);
            }
            let r = readout(ui, "D", &si(self.cfg.tempo.posicao, "s", 4), TEXT).on_hover_text(tr!("Instante no centro da tela. Duplo clique zera", "Time at the centre of the screen. Double click resets it"));
            let k = wheel(ui, &r);
            self.cfg.tempo.posicao += k as f64 * self.cfg.tempo.escala / 5.0;
            if r.double_clicked() {
                self.cfg.tempo.posicao = 0.0;
            } else if r.clicked() {
                self.open(Dlg::Time);
            }
            let t = &self.cfg.trigger;
            let kind = match t.tipo {
                crate::config::TrigKind::Borda => match t.borda {
                    Slope::Subida => tr!("subida", "rising"),
                    Slope::Descida => tr!("descida", "falling"),
                    Slope::Ambas => tr!("ambas", "either"),
                },
                crate::config::TrigKind::Pulso => tr!("pulso", "pulse"),
                crate::config::TrigKind::Runt => "runt",
                crate::config::TrigKind::Timeout => "timeout",
            };
            let s = format!("{}  {kind}  {}  {}", CH[t.fonte], si(t.nivel, "V", 3), if t.modo == Sweep::Auto { "auto" } else { "normal" });
            let r = readout(ui, "T", &s, CHANNEL[t.fonte]).on_hover_text(tr!("Trigger. Roda muda o nível; duplo clique = 50 %; clique abre (T)", "Trigger. Wheel changes the level; double click = 50 %; click opens the menu (T)"));
            let k = wheel(ui, &r);
            self.cfg.trigger.nivel += k as f64 * self.cfg.ch(self.cfg.trigger.fonte).escala / 25.0;
            if r.double_clicked() {
                self.level_half();
            } else if r.clicked() {
                self.open(Dlg::Trigger);
            }

            ui.separator();
            let big = |ui: &mut Ui, t: &str, col: Color32, hint: &str| ui.add_sized([86.0, 30.0], egui::Button::new(RichText::new(t).strong().color(Color32::BLACK)).fill(col)).on_hover_text(hint).clicked();
            let stopped = run == Run::Parado;
            if big(ui, if stopped { tr!("RODAR", "RUN") } else { tr!("PARAR", "STOP") }, if stopped { WARN } else { OK }, tr!("Espaço", "Space")) {
                self.toggle_run();
            }
            if big(ui, tr!("ÚNICA", "SINGLE"), if run == Run::Unica { TRIG } else { DIM }, tr!("Arma e espera um evento (S)", "Arms and waits for one event (S)")) {
                self.single();
            }
            if big(ui, "AUTO", DIM, tr!("Ajusta tudo ao sinal (A)", "Sets everything up for the signal (A)")) {
                self.act("auto");
            }
            if big(ui, tr!("FORÇAR", "FORCE"), DIM, tr!("Captura já, sem trigger (F)", "Captures now, without a trigger (F)")) {
                self.act("forcar");
            }
            ui.separator();
            let tool = |ui: &mut Ui, t: &str, on: bool, hint: &str| {
                let b = egui::Button::new(RichText::new(t).color(if on { OK } else { TEXT })).fill(CARD).min_size(vec2(0.0, 30.0));
                ui.add(b).on_hover_text(hint).clicked()
            };
            let p = &self.prefs;
            let (cur, fft, xy, dec, per) = (p.cursores, p.fft.on, p.xy.on, p.decodificar, p.persistencia);
            if tool(ui, tr!("Medidas", "Measure"), self.dlg == Some(Dlg::Measures), tr!("Escolhe as medidas (M)", "Chooses the measurements (M)")) {
                self.open(Dlg::Measures);
            }
            if tool(ui, tr!("Cursores", "Cursors"), cur, tr!("Liga e desliga (U)", "On and off (U)")) {
                self.toggle_cursors();
            }
            if tool(ui, tr!("Conta", "Math"), !self.prefs.conta.is_empty(), "A+B, A−B, A×B (H)") {
                self.open(Dlg::Math);
            }
            if tool(ui, "FFT", fft, tr!("Espectro (V). No gráfico, botão direito abre o menu", "Spectrum (V). On the plot, right click opens the menu")) {
                self.toggle_fft();
            }
            if tool(ui, "XY", xy, tr!("Um canal contra o outro (X). No gráfico, botão direito abre o menu", "One channel against the other (X). On the plot, right click opens the menu")) {
                self.toggle_xy();
            }
            if tool(ui, tr!("Decodificar", "Decode"), dec, "UART, I2C, SPI (D)") {
                self.open(Dlg::Decode);
            }
            if tool(ui, tr!("Persistência", "Persistence"), per, tr!("Mantém as últimas telas ao fundo (P)", "Keeps the last screens in the background (P)")) {
                self.prefs.persistencia ^= true;
            }
            if tool(ui, tr!("Gerador", "Generator"), self.form.gen_on, tr!("Gerador de sinais do OSC482F", "OSC482F signal generator")) {
                self.open(Dlg::Generator);
            }
            if tool(ui, tr!("Arquivo", "File"), self.dlg == Some(Dlg::Files), tr!("Imagem, CSV e configurações", "Image, CSV and setups")) {
                self.open(Dlg::Files);
            }
            if tool(ui, "?", self.dlg == Some(Dlg::Help), tr!("Atalhos e limites (F1)", "Shortcuts and limits (F1)")) {
                self.open(Dlg::Help);
            }
        });
    }

    fn bottom_bar(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            for ch in 0..2 {
                let q = self.cfg.ch(ch).clone();
                let logic = self.cfg.logica && ch == 1;
                let (r, resp) = ui.allocate_exact_size(vec2(290.0, 60.0), Sense::click());
                let col = if q.ligado { CHANNEL[ch] } else { BORDER };
                let p = ui.painter();
                let active = self.sel == ch && q.ligado;
                p.rect(r, 4.0, CARD, Stroke::new(if active { 2.0 } else { 1.0 }, if active { col } else { GRID }), egui::StrokeKind::Inside);
                let tab = Rect::from_min_max(r.min, pos2(r.left() + 34.0, r.bottom()));
                p.rect_filled(tab, 4.0, if q.ligado { col } else { GRID });
                p.text(tab.center(), Align2::CENTER_CENTER, CH[ch], FontId::proportional(24.0), Color32::BLACK);
                let mono = |s: f32| FontId::monospace(s);
                let x = tab.right() + 10.0;
                if logic {
                    p.text(pos2(x, r.center().y), Align2::LEFT_CENTER, tr!("analisador lógico D0–D3", "logic analyser D0–D3"), mono(14.0), col);
                } else {
                    p.text(pos2(x, r.top() + 18.0), Align2::LEFT_CENTER, format!("{}/div", si(q.escala, &q.unidade, 3)), mono(19.0), col);
                    let mut s = format!("{}  ±{}", q.acoplamento.name(), q.range().name());
                    if q.ponta != 1.0 {
                        s += &format!("  {}x", q.ponta);
                    }
                    if q.inverter {
                        s += "  inv";
                    }
                    p.text(pos2(x, r.top() + 42.0), Align2::LEFT_CENTER, s, mono(13.0), if q.ligado { TEXT } else { BORDER });
                    p.text(pos2(r.right() - 8.0, r.top() + 18.0), Align2::RIGHT_CENTER, si(q.posicao, &q.unidade, 3), mono(13.0), DIM);
                    p.text(pos2(r.right() - 8.0, r.top() + 42.0), Align2::RIGHT_CENTER, &q.rotulo, FontId::proportional(13.0), DIM);
                }
                let k = wheel(ui, &resp);
                if k != 0 {
                    self.scale_channel(ch, -k);
                }
                if resp.clicked() {
                    self.click_channel(ch);
                }
                if resp.secondary_clicked() {
                    self.sel = ch;
                    self.form.ch = ch;
                    self.dlg = Some(Dlg::Channel);
                }
                if resp.middle_clicked() {
                    self.cfg.ch_mut(ch).ligado ^= true;
                }
                resp.on_hover_text(trf!("Clique escolhe; de novo, ou botão direito, abre o menu. Roda muda V/div; botão do meio liga e desliga ({})", "Click selects; click again, or right click, opens the menu. Wheel changes V/div; middle button turns it on and off ({})", ch + 1));
            }
            if let Some((_, n)) = self.math_src() {
                let n = n.replace('*', "×").replace('-', "−");
                let unit = self.frame.as_ref().and_then(|f| f.head.captura.as_ref()?.conta.clone()).unwrap_or_else(|| "V".into());
                let (r, resp) = ui.allocate_exact_size(vec2(200.0, 60.0), Sense::click());
                let p = ui.painter();
                p.rect(r, 4.0, CARD, Stroke::new(1.0, GRID), egui::StrokeKind::Inside);
                p.text(pos2(r.left() + 10.0, r.top() + 18.0), Align2::LEFT_CENTER, n, FontId::proportional(18.0), MATH);
                p.text(pos2(r.left() + 10.0, r.top() + 42.0), Align2::LEFT_CENTER, format!("{}/div", si(self.prefs.conta_escala, &unit, 3)), FontId::monospace(14.0), TEXT);
                let k = wheel(ui, &resp);
                if k != 0 {
                    self.prefs.conta_escala = stepped(self.prefs.conta_escala, -k.signum(), Step::Decade).clamp(1e-6, 1e6);
                }
                if resp.clicked() {
                    self.open(Dlg::Math);
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let st = |k: &str| self.status(k).as_u64().unwrap_or(0);
                let live = self.status("conectado").as_bool().unwrap_or(false);
                let (dot, name) = if live { (OK, self.status("aparelho").as_str().unwrap_or("").to_string()) } else { (WARN, tr!("sem aparelho", "no device").into()) };
                let lost = st("lacunas") + st("descartadas");
                let t = if lost > 0 { trf!("{lost} perdas", "{lost} losses") } else { trf!("{} eventos, sem perda", "{} events, no loss", st("eventos")) };
                let (r, _) = ui.allocate_exact_size(vec2(260.0, 60.0), Sense::hover());
                ui.painter().text(pos2(r.right() - 6.0, r.top() + 18.0), Align2::RIGHT_CENTER, format!("● {name}"), FontId::proportional(16.0), dot);
                ui.painter().text(pos2(r.right() - 6.0, r.top() + 42.0), Align2::RIGHT_CENTER, t, FontId::proportional(13.0), if lost > 0 { WARN } else { DIM });
            });
        });
    }

    fn results(&mut self, ui: &mut Ui) {
        ui.add_space(4.0);
        if self.prefs.cursores {
            card(ui, tr!("Cursores", "Cursors"), Color32::WHITE, |ui| {
                let [a, b] = self.prefs.cursor_t;
                line(ui, "X1", &si(a, "s", 4), None);
                line(ui, "X2", &si(b, "s", 4), None);
                line(ui, "ΔX", &si(b - a, "s", 4), None);
                if a != b {
                    line(ui, "1/ΔX", &si(1.0 / (b - a).abs(), "Hz", 4), None);
                }
                let q = self.cfg.ch(self.sel);
                let (y1, y2) = if self.prefs.cursores_v {
                    let v = |i: usize| Some(self.prefs.cursor_v[i] * q.escala - q.posicao);
                    (v(0), v(1))
                } else {
                    (self.value_at(self.sel, a), self.value_at(self.sel, b))
                };
                if let (Some(y1), Some(y2)) = (y1, y2) {
                    line(ui, &format!("Y1 ({})", CH[self.sel]), &si(y1, &q.unidade, 4), None);
                    line(ui, "Y2", &si(y2, &q.unidade, 4), None);
                    line(ui, "ΔY", &si(y2 - y1, &q.unidade, 4), None);
                }
            });
        }
        for tag in ["medir", "pares"] {
            match self.polled.get(tag) {
                Some(Ok(v)) => {
                    let list = v["medidas"].as_array().cloned().unwrap_or_default();
                    let mut from = 0;
                    while from < list.len() {
                        let src = list[from]["fonte"].as_str().unwrap_or("").to_string();
                        let end = list[from..].iter().position(|m| m["fonte"] != list[from]["fonte"]).map(|i| from + i).unwrap_or(list.len());
                        let col = match src.as_str() {
                            "A" => CHANNEL[0],
                            "B" => CHANNEL[1],
                            "A→B" => TEXT,
                            _ => MATH,
                        };
                        let title = match src.as_str() {
                            "A" | "B" => format!("{src}  {}", self.cfg.ch((src == "B") as usize).rotulo),
                            _ => src.replace('*', "×"),
                        };
                        card(ui, &title, col, |ui| {
                            let group = &list[from..end];
                            if group.iter().any(|m| m["avisos"].as_array().is_some_and(|a| a.iter().any(|x| x.as_str().is_some_and(|t| t.contains(tr!("saturado", "clipped")))))) {
                                ui.label(RichText::new(tr!("SATURADO: aumente V/div", "CLIPPED: increase V/div")).color(WARN).strong());
                            }
                            for m in group {
                                let (f, name, text) = plot::reading(m);
                                line(ui, &name, &text, m["motivo"].as_str());
                                let k = format!("{f}{}", m["medida"].as_str().unwrap_or(""));
                                if let Some(s) = self.stats.get(&k).filter(|_| self.prefs.estatistica) {
                                    let u = m["unidade"].as_str().unwrap_or("");
                                    let f = |v| measure::fmt(v, u);
                                    ui.label(RichText::new(trf!("méd {}\nmín {}  máx {}  n {}", "avg {}\nmin {}  max {}  n {}", f(s.sum / s.n as f64), f(s.min), f(s.max), s.n)).size(11.5).color(DIM));
                                }
                            }
                        });
                        from = end;
                    }
                }
                Some(Err(e)) if self.error.is_none() => {
                    ui.label(RichText::new(e).size(13.0).color(DIM));
                }
                _ => {}
            }
        }
        if self.prefs.fft.on && !self.prefs.xy.on {
            self.fft_cards(ui);
        }
        if self.prefs.xy.on {
            self.xy_cards(ui);
        }
        if self.prefs.decodificar
            && let Some(Ok(v)) = self.polled.get("decodificar")
        {
            card(ui, &v["protocolo"].as_str().unwrap_or("").to_uppercase(), OK, |ui| {
                if let Some(b) = v["baud"].as_f64() {
                    line(ui, tr!("taxa", "rate"), &format!("{b:.0} baud"), None);
                }
                line(ui, tr!("erros", "errors"), &v["erros"].to_string(), None);
                ui.label(RichText::new(v["hex"].as_str().unwrap_or("").chars().take(160).collect::<String>()).monospace().size(13.0));
                ui.label(RichText::new(v["texto"].as_str().unwrap_or("").chars().take(120).collect::<String>()).monospace().size(13.0).color(OK));
                for a in v["avisos"].as_array().into_iter().flatten() {
                    ui.label(RichText::new(a.as_str().unwrap_or("")).size(12.0).color(WARN));
                }
            });
        }
    }

    fn context_menu(&mut self, ui: &mut Ui) {
        ui.set_min_width(210.0);
        if item(ui, tr!("Escala automática (A)", "Autoscale (A)")) {
            self.act("auto");
        }
        if item(ui, tr!("Trigger a 50 % (5)", "Trigger at 50 % (5)")) {
            self.level_half();
        }
        if item(ui, tr!("Centralizar o trigger", "Centre the trigger")) {
            self.cfg.tempo.posicao = 0.0;
        }
        ui.separator();
        for i in 0..2 {
            if item(ui, &trf!("Cursor X{} aqui", "Cursor X{} here", i + 1)) {
                if !self.prefs.cursores {
                    self.toggle_cursors();
                }
                self.prefs.cursor_t[i] = self.menu_at;
            }
        }
        if self.prefs.cursores {
            ui.checkbox(&mut self.prefs.cursores_v, tr!("Cursores horizontais (Y)", "Horizontal cursors (Y)"));
            if item(ui, tr!("Tirar os cursores", "Remove cursors")) {
                self.prefs.cursores = false;
            }
        }
        ui.separator();
        let mut d = None;
        ui.menu_button(tr!("Ajustar", "Set up"), |ui| {
            for (x, t) in [(Dlg::Channel, tr!("Canal…", "Channel…")), (Dlg::Time, tr!("Tempo…", "Time…")), (Dlg::Trigger, "Trigger…"), (Dlg::Measures, tr!("Medidas…", "Measurements…"))] {
                if item(ui, t) {
                    d = Some(x);
                }
            }
        });
        if d.is_some() {
            self.form.ch = self.sel;
            self.dlg = d;
        }
        ui.checkbox(&mut self.prefs.persistencia, tr!("Persistência", "Persistence"));
        if item(ui, tr!("Limpar estatística", "Clear statistics")) {
            self.clear();
        }
        ui.separator();
        if item(ui, tr!("Salvar imagem", "Save image")) {
            self.save_image();
        }
        if item(ui, tr!("Salvar CSV", "Save CSV")) {
            self.save_csv();
        }
    }

    fn overlays(&mut self, ctx: &egui::Context) {
        self.toasts.retain(|(t, _, bad)| t.elapsed().as_secs() < if *bad { 7 } else { 4 });
        let usb = self.status("erro").as_str().map(String::from);
        let msg = self.error.clone().or(usb);
        egui::Area::new(egui::Id::unique("avisos")).anchor(Align2::CENTER_TOP, vec2(0.0, 100.0)).interactable(false).show(ctx, |ui| {
            ui.set_min_width(700.0);
            ui.vertical_centered(|ui| {
            if let Some(m) = msg {
                egui::Frame::window(ui.style()).stroke(Stroke::new(1.5, WARN)).show(ui, |ui| ui.label(RichText::new(m).size(17.0).color(WARN)));
            }
            for (_, t, bad) in &self.toasts {
                egui::Frame::window(ui.style()).show(ui, |ui| ui.label(RichText::new(t).color(if *bad { TRIG } else { OK })));
            }
            });
        });
        if !self.toasts.is_empty() {
            ctx.request_repaint_after(Duration::from_millis(500));
        }
    }
}

fn gear(ui: &mut Ui, r: Rect, on: bool) -> egui::Response {
    let resp = ui.interact(r, ui.scope_id().with("engrenagem"), Sense::click());
    let p = ui.painter();
    p.rect_filled(r, 4.0, if resp.hovered() { GRID } else { CARD });
    let (c, col) = (r.center(), if on { OK } else { TEXT });
    let at = |a: f32, d: f32| c + vec2(a.cos(), a.sin()) * d;
    for i in 0..8 {
        let a = i as f32 * std::f32::consts::TAU / 8.0;
        p.line_segment([at(a, 5.5), at(a, 9.5)], Stroke::new(3.4, col));
    }
    p.circle_stroke(c, 5.4, Stroke::new(2.8, col));
    resp
}

/// Orange letter in a circle and the value next to it, as in the Rigol.
fn readout(ui: &mut Ui, letter: &str, text: &str, col: Color32) -> egui::Response {
    let g = ui.painter().layout_no_wrap(text.to_string(), FontId::monospace(15.0), col);
    let (r, resp) = ui.allocate_exact_size(vec2(g.size().x + 44.0, 30.0), Sense::click());
    let p = ui.painter();
    let b = r.with_min_x(r.left() + 12.0);
    p.rect(b, 4.0, if resp.hovered() { GRID } else { CARD }, Stroke::new(1.0, GRID), egui::StrokeKind::Inside);
    let c = pos2(r.left() + 13.0, r.center().y);
    p.circle(c, 12.0, PANEL, Stroke::new(1.5, TRIG));
    p.text(c, Align2::CENTER_CENTER, letter, FontId::proportional(15.0), TRIG);
    p.galley(pos2(r.left() + 34.0, r.center().y - g.size().y / 2.0), g, col);
    resp
}

fn card(ui: &mut Ui, title: &str, col: Color32, add: impl FnOnce(&mut Ui)) {
    egui::Frame::new().fill(CARD).corner_radius(4.0).inner_margin(8.0).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 3.0;
        ui.label(RichText::new(title).color(col).strong().size(16.0));
        add(ui);
    });
}

fn line(ui: &mut Ui, name: &str, value: &str, why: Option<&str>) {
    let r = ui
        .horizontal(|ui| {
            ui.label(RichText::new(name).size(14.0).color(DIM));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| ui.label(RichText::new(value).monospace().size(16.0)));
        })
        .response;
    if let Some(w) = why {
        r.on_hover_text(w);
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.sync();
        self.keys(&ctx);
        if (ctx.zoom_factor() - self.prefs.tamanho).abs() > 1e-3 {
            ctx.set_zoom_factor(self.prefs.tamanho);
        }
        egui::Panel::top("topo").frame(egui::Frame::new().fill(PANEL).inner_margin(8.0)).show(ui, |ui| self.top_bar(ui));
        egui::Panel::bottom("base").frame(egui::Frame::new().fill(PANEL).inner_margin(8.0)).show(ui, |ui| self.bottom_bar(ui));
        egui::Panel::right("resultados").default_size(270.0).size_range(210.0..=460.0).frame(egui::Frame::new().fill(PANEL).inner_margin(6.0)).show(ui, |ui| {
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| self.results(ui));
        });
        egui::CentralPanel::default().frame(egui::Frame::new().fill(PANEL)).show(ui, |ui| self.plot(ui));
        self.dialogs(&ctx);
        if self.shot.is_none() {
            self.overlays(&ctx);
        }
        self.take_shot(&ctx);
        self.flush();
    }

    fn on_exit(&mut self) {
        self.save_prefs();
    }
}

/// Number typed in a text field.
fn typed(s: &str) -> Option<f64> {
    units::parse(s)
}
