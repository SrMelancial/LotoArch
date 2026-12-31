//! Spectrum view: scales, averages, markers, menu and results.

use super::dialogs::Dlg;
use super::plot::{axis_label, font};
use super::widgets::*;
use super::{card, line, App};
use crate::config::{CH, VDIV};
use crate::units::{self, format as si};
use crate::{tr, trf};
use eframe::egui::{self, pos2, vec2, Align2, Color32, PointerButton, Pos2, Rect, Shape, Stroke, Ui};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Unit {
    DbV,
    DbM,
    DbUv,
    Linear,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Fft {
    pub on: bool,
    /// Empty: the selected channel.
    pub sinal: String,
    pub janela: String,
    /// Hides the time-domain wave.
    pub so: bool,
    pub log: bool,
    /// Band in Hz; `f1` = 0 goes to the end of the band.
    pub f0: f64,
    pub f1: f64,
    pub unidade: Unit,
    /// Load for dBm.
    pub ohm: f64,
    /// Value at the top of the screen and per division, in the chosen unit.
    pub topo: f64,
    pub div: f64,
    pub medias: usize,
    pub maximos: bool,
    /// Samples analyzed in continuous mode; 0 = only what is on screen.
    pub amostras: usize,
    pub picos: usize,
    pub numerar: bool,
    pub harmonicos: bool,
    pub marcas: bool,
    pub grudar: bool,
    pub m: [f64; 2],
}

impl Default for Fft {
    fn default() -> Self {
        Fft {
            on: false,
            sinal: String::new(),
            janela: "hann".into(),
            so: false,
            log: false,
            f0: 0.0,
            f1: 0.0,
            unidade: Unit::DbV,
            ohm: 50.0,
            topo: 20.0,
            div: 20.0,
            medias: 1,
            maximos: false,
            amostras: 65_536,
            picos: 6,
            numerar: true,
            harmonicos: false,
            marcas: false,
            grudar: true,
            m: [1e3, 1e4],
        }
    }
}

pub const SOURCES: [(&str, &str); 6] = [("", "auto"), ("A", "A"), ("B", "B"), ("A+B", "A + B"), ("A-B", "A − B"), ("A*B", "A × B")];
pub const WINDOWS: [(&str, &str); 4] = [("hann", "Hann"), ("flattop", "Flattop"), ("blackman", "Blackman-Harris"), ("retangular", "retangular|rectangular")];
pub const AVERAGES: [(usize, &str); 5] = [(1, "não|off"), (4, "4"), (16, "16"), (64, "64"), (256, "256")];

pub const SAMPLES: [(usize, &str); 5] = [(0, "a tela|the screen"), (16_384, "16 k"), (65_536, "64 k"), (262_144, "256 k"), (1_048_576, "1 M")];

/// Two-step auto setup: the band first; the height once the curve of that band arrives.
#[derive(Clone, Copy, PartialEq, Default)]
pub enum Auto {
    #[default]
    No,
    X,
    Y,
}

#[derive(Default)]
pub struct State {
    pub auto: Auto,
    /// Scale changed by hand: turning the spectrum on again does not undo it.
    own: bool,
    drag: Option<Hold>,
    menu: (f64, f64),
    /// Changes to restart the averages.
    pub gen_id: u64,
    pub cols: usize,
    /// Memory the spectrum requested from the service.
    memory: usize,
}

#[derive(Clone, Copy, PartialEq)]
enum Hold {
    Pan,
    Mark(usize),
}

impl Fft {
    pub fn unit(&self, base: &str) -> String {
        match self.unidade {
            Unit::DbV => format!("dB{base}"),
            Unit::DbM => "dBm".into(),
            Unit::DbUv => format!("dBµ{base}"),
            Unit::Linear => format!("{base} RMS"),
        }
    }
    /// From dBV to the chosen unit.
    pub fn show(&self, dbv: f64) -> f64 {
        match self.unidade {
            Unit::DbV => dbv,
            Unit::DbM => dbv + 10.0 * (1000.0 / self.ohm).log10(),
            Unit::DbUv => dbv + 120.0,
            Unit::Linear => 10f64.powf(dbv / 20.0),
        }
    }
    pub fn text(&self, dbv: f64, base: &str) -> String {
        match self.unidade {
            Unit::Linear => si(self.show(dbv), base, 4),
            _ => format!("{:.1} {}", self.show(dbv), self.unit(base)),
        }
    }
    /// Band shown, within what the capture allows.
    pub fn range(&self, fmax: f64, df: f64) -> (f64, f64) {
        let hi = if self.f1 <= 0.0 { fmax } else { self.f1.min(fmax) };
        let lo = if self.log { self.f0.max(df).max(hi * 1e-8) } else { self.f0.max(0.0) };
        // at least a few bins on screen
        if hi - lo >= 4.0 * df { (lo, hi) } else { ((hi - 4.0 * df).max(if self.log { df } else { 0.0 }), hi) }
    }
    fn set_range(&mut self, lo: f64, hi: f64, fmax: f64, df: f64) {
        self.f0 = lo.clamp(0.0, fmax);
        // reached the end of the band: follow the band when the rate changes
        self.f1 = if hi >= fmax * 0.9999 { 0.0 } else { hi.max(self.f0 + 4.0 * df) };
    }
    /// Vertical scale step, keeping the value `at` still on screen.
    pub fn step_div(&mut self, dir: i32, at: f64) {
        let old = self.div;
        let (lo, hi) = if self.unidade == Unit::Linear { (1e-7, 1e3) } else { (0.5, 50.0) };
        self.div = units::step_125(old, dir).clamp(lo, hi);
        self.topo = ((at + (self.topo - at) * self.div / old) / self.div).round() * self.div;
    }
    /// Height for the curve to fit: top just above the largest value and bottom near the noise.
    fn fit(&mut self, curve: &[[f64; 2]]) {
        let mut v: Vec<f64> = curve.iter().map(|p| self.show(p[1])).collect();
        if v.is_empty() {
            return;
        }
        v.sort_by(f64::total_cmp);
        let (top, floor) = (v[v.len() - 1], v[v.len() / 5]);
        if self.unidade == Unit::Linear {
            self.div = units::step_125(top.max(1e-7) / 7.6, 1).max(1e-7);
            self.topo = VDIV * self.div;
        } else {
            // lines at multiples of the division, with room for the peak number
            let head = |d: f64| ((top + 0.6 * d) / d).ceil() * d;
            self.div = [5.0, 10.0, 20.0].into_iter().find(|d| head(*d) - VDIV * d <= floor).unwrap_or(20.0);
            self.topo = head(self.div);
        }
    }
}

/// Frequency ↔ position from 0 to 1, linear or log.
#[derive(Clone, Copy)]
struct Axis {
    lo: f64,
    hi: f64,
    log: bool,
}
impl Axis {
    fn to(&self, f: f64) -> f64 {
        if self.log { (f.max(1e-6) / self.lo).ln() / (self.hi / self.lo).ln() } else { (f - self.lo) / (self.hi - self.lo) }
    }
    fn from(&self, k: f64) -> f64 {
        if self.log { self.lo * (self.hi / self.lo).powf(k) } else { self.lo + (self.hi - self.lo) * k }
    }
}

pub fn curve(v: &Value, k: &str) -> Vec<[f64; 2]> {
    v[k].as_array().into_iter().flatten().filter_map(|q| Some([q[0].as_f64()?, q[1].as_f64()?])).collect()
}
/// Curve point closest to `f`.
fn nearest(c: &[[f64; 2]], f: f64) -> Option<[f64; 2]> {
    let i = c.partition_point(|p| p[0] < f);
    [i.wrapping_sub(1), i].into_iter().filter_map(|i| c.get(i)).min_by(|a, b| (a[0] - f).abs().total_cmp(&(b[0] - f).abs())).copied()
}

/// Level at `f`: on a peak, its corrected value, the same as in the list; elsewhere, the curve value.
fn level_at(v: &Value, c: &[[f64; 2]], f: f64) -> Option<[f64; 2]> {
    let df = v["resolucao_hz"].as_f64().unwrap_or(0.0);
    let near = nearest(c, f)?;
    let peak = v["picos"].as_array().into_iter().flatten().filter_map(|k| Some([k["frequencia"].as_f64()?, k["dbv"].as_f64()?]));
    Some(peak.min_by(|a, b| (a[0] - f).abs().total_cmp(&(b[0] - f).abs())).filter(|k| (k[0] - f).abs() <= df).unwrap_or(near))
}

impl App {
    /// Channel or math the spectrum shows.
    pub(super) fn fft_source(&self) -> String {
        if self.prefs.fft.sinal.is_empty() { CH[self.sel].into() } else { self.prefs.fft.sinal.clone() }
    }
    pub(super) fn toggle_fft(&mut self) {
        self.prefs.fft.on ^= true;
        self.prefs.xy.on = false;
        if self.prefs.fft.on {
            if !self.fft.own {
                self.fft.auto = Auto::X;
            }
            self.fft.gen_id += 1;
        }
    }
    /// With only the screen, resolution would be coarse: ask for more memory while the spectrum is on.
    /// Does not touch memory chosen by the user, nor burst mode, which has a fixed size.
    pub(super) fn fft_memory(&mut self) {
        let f = &self.prefs.fft;
        let mut c = self.cfg.clone();
        c.tempo.memoria = 0;
        let want = if f.on && !self.prefs.xy.on && !c.plan().rate.is_burst() { f.amostras } else { 0 };
        let now = self.cfg.tempo.memoria;
        // from a previous window, closed with the spectrum on
        let ours = now == 0 || now == self.fft.memory || (f.on && self.fft.memory == 0 && now == f.amostras);
        if ours && now != want {
            self.cfg.tempo.memoria = want;
        }
        if ours {
            self.fft.memory = want;
        }
    }
    /// Current band, with what the last answer says about the band.
    fn fft_span(&self) -> (f64, f64, f64, f64) {
        let v = self.polled.get("espectro").and_then(|r| r.as_ref().ok());
        let p = self.cfg.plan();
        let fmax = v.and_then(|v| v["maximo_hz"].as_f64()).unwrap_or(p.rate.hz() / 2.0);
        let df = v.and_then(|v| v["resolucao_hz"].as_f64()).unwrap_or(p.rate.hz() / p.total.max(16) as f64);
        let (lo, hi) = self.prefs.fft.range(fmax, df);
        (lo, hi, fmax, df)
    }
    /// Periodic request to the service.
    pub(super) fn fft_request(&self) -> Value {
        let f = &self.prefs.fft;
        let (lo, hi, _, _) = self.fft_span();
        let mut a = json!({
            "canal": self.fft_source(), "janela": f.janela, "picos": f.picos, "curva": self.fft.cols.clamp(100, 3000),
            "eixo": if f.log { "log" } else { "linear" }, "fmin": lo,
        });
        // without fmax it goes to the end of the band, whatever it is
        if f.f1 > 0.0 {
            a["fmax"] = json!(hi);
        }
        if f.medias > 1 || f.maximos {
            a["medias"] = json!(f.medias);
            a["maximos"] = json!(f.maximos);
            a["acumular"] = json!(format!("janela {} {}", std::process::id(), self.fft.gen_id));
        }
        a
    }
    pub(super) fn save_spectrum(&mut self) {
        let Some(f) = self.new_file("fft", "csv") else { return };
        let mut a = self.fft_request();
        a["curva"] = json!(0);
        a["nova"] = json!(false);
        a["arquivo"] = json!(f);
        let (de, ate) = if self.prefs.fft.amostras > 0 { (-1e9, 1e9) } else { self.screen() };
        (a["de"], a["ate"]) = (json!(de), json!(ate));
        self.link.send("arquivo", "espectro", a);
    }

    fn fft_autoscale(&mut self, v: &Value, c: &[[f64; 2]], lo: f64, hi: f64, fmax: f64, df: f64) {
        let p = &mut self.prefs.fft;
        match self.fft.auto {
            Auto::No => {}
            Auto::X => {
                self.fft.own = false;
                match v["fundamental"].as_f64() {
                    Some(f) if p.log => p.set_range(10f64.powf((f * 0.5).log10().floor()), fmax, fmax, df),
                    Some(f) => p.set_range(0.0, units::step_125(20.0 * f * 0.999, 1), fmax, df),
                    None => p.set_range(0.0, fmax, fmax, df),
                }
                self.fft.auto = Auto::Y;
            }
            Auto::Y => {
                let got = |i: usize, x: f64| v["faixa_hz"][i].as_f64().is_some_and(|y| (y - x).abs() <= 1e-3 * hi);
                if got(0, lo) && got(1, hi) {
                    p.fit(c);
                    self.fft.auto = Auto::No;
                }
            }
        }
    }

    pub(super) fn fft_view(&mut self, ui: &mut Ui, area: Rect) {
        let r = Rect::from_min_max(area.min + vec2(74.0, 26.0), area.max - vec2(34.0, 26.0));
        if r.height() < 40.0 || r.width() < 100.0 {
            return;
        }
        self.fft.cols = r.width() as usize;
        let src = self.fft_source();
        let col = match src.as_str() {
            "A" => CHANNEL[0],
            "B" => CHANNEL[1],
            _ => MATH,
        };
        let answer = self.polled.get("espectro").cloned();
        let v = answer.as_ref().and_then(|a| a.as_ref().ok()).filter(|v| v["canal"] == src.as_str()).cloned().unwrap_or(Value::Null);
        let base = v["unidade"].as_str().unwrap_or("V").to_string();
        let (data, max) = (curve(&v, "curva_hz_dbv"), curve(&v, "maximos_hz_dbv"));
        let (lo, hi, fmax, df) = self.fft_span();
        if !v.is_null() {
            self.fft_autoscale(&v, &data, lo, hi, fmax, df);
        }
        let f = self.prefs.fft.clone();
        let (lo, hi) = f.range(fmax, df);
        let ax = Axis { lo, hi, log: f.log };
        let x = |hz: f64| r.left() + ax.to(hz) as f32 * r.width();
        let y = |v: f64| r.top() + ((f.topo - v) / (VDIV * f.div)) as f32 * r.height();
        let hz_at = |px: f32| ax.from(((px - r.left()) / r.width()) as f64);
        let val_at = |py: f32| f.topo - ((py - r.top()) / r.height()) as f64 * VDIV * f.div;

        // grid and labels
        let p = ui.painter().clone();
        p.rect_filled(r, 0.0, BG);
        let faint = Stroke::new(1.0, BORDER.gamma_multiply(0.45 * self.prefs.grade));
        let firm = Stroke::new(1.0, BORDER.gamma_multiply(0.9 * self.prefs.grade));
        let mut last = f32::NEG_INFINITY;
        let mut tick = |hz: f64, strong: bool, label: bool| {
            let px = x(hz);
            if !(r.left() - 0.5..=r.right() + 0.5).contains(&px) {
                return;
            }
            p.vline(px, r.y_range(), if strong { firm } else { faint });
            if label && px - last > 62.0 {
                axis_label(&p, pos2(px, r.bottom() + 5.0), Align2::CENTER_TOP, if hz == 0.0 { "0 Hz".into() } else { si(hz, "Hz", 5) }, DIM);
                last = px;
            }
        };
        if f.log {
            let wide = (hi / lo).log10() > 1.5;
            for e in lo.log10().floor() as i32..=hi.log10().ceil() as i32 {
                for m in 1..10 {
                    let hz = m as f64 * 10f64.powi(e);
                    tick(hz, m == 1, m == 1 || !wide || m == 2 || m == 5);
                }
            }
        } else {
            // lines at round values, not at tenths of the band
            let step = units::step_125((hi - lo) / 12.0 * 0.999, 1);
            let mut k = (lo / step).ceil();
            while k * step <= hi * 1.000001 {
                tick(k * step, false, true);
                k += 1.0;
            }
        }
        for i in 0..=VDIV as i32 {
            let d = f.topo - i as f64 * f.div;
            p.hline(r.x_range(), y(d), if d.abs() < f.div * 1e-6 { firm } else { faint });
            let t = if f.unidade == Unit::Linear { if d.abs() < f.div * 1e-6 { "0".into() } else { si(d, &base, 3) } } else { format!("{:.1}", d).trim_end_matches(".0").to_string() };
            axis_label(&p, pos2(r.left() - 6.0, y(d)), Align2::RIGHT_CENTER, t, DIM);
        }
        p.rect_stroke(r, 0.0, Stroke::new(1.0, BORDER), egui::StrokeKind::Outside);

        // header
        let win = WINDOWS.iter().find(|w| w.0 == f.janela).map(|w| crate::lang::pick(w.1)).unwrap_or("");
        let mut head = format!("FFT {}   {}   {win}", src.replace('*', "×").replace('-', "−"), f.unit(&base));
        if !v.is_null() {
            head += &trf!("   raia {}", "   bin {}", si(df, "Hz", 3));
            if f.medias > 1 {
                head += &trf!("   média {}/{}", "   avg {}/{}", v["medias"], f.medias);
            }
        }
        let off = CH.iter().position(|c| *c == src).is_some_and(|c| !self.cfg.ch(c).ligado);
        if off {
            head += tr!("   (canal desligado)", "   (channel off)");
        }
        p.text(pos2(r.left(), r.top() - 6.0), Align2::LEFT_BOTTOM, head, font(13.0), col);
        let msg = match &answer {
            Some(Err(e)) => Some(e.clone()),
            _ if v.is_null() => Some(tr!("calculando…", "computing…").into()),
            _ => None,
        };
        if let Some(m) = msg {
            p.text(r.center(), Align2::CENTER_CENTER, m, font(15.0), DIM);
        }

        // curves
        let c = p.with_clip_rect(r);
        let trace = |d: &[[f64; 2]], col: Color32, w: f32| {
            let pts: Vec<Pos2> = d.iter().map(|q| pos2(x(q[0]).clamp(r.left() - 1e4, r.right() + 1e4), y(f.show(q[1])).clamp(r.top() - 1e4, r.bottom() + 1e4))).collect();
            c.add(Shape::line(pts, Stroke::new(w * self.prefs.traco, col)));
        };
        if f.maximos {
            trace(&max, col.gamma_multiply(0.4), 1.2);
        }
        trace(&data, col, 1.4);
        if f.harmonicos {
            for h in v["harmonicos"].as_array().into_iter().flatten() {
                let (n, hz) = (h["n"].as_u64().unwrap_or(0), h["frequencia"].as_f64().unwrap_or(0.0));
                c.extend(Shape::dashed_line(&[pos2(x(hz), r.top() + 18.0), pos2(x(hz), r.bottom())], Stroke::new(1.0, TRIG.gamma_multiply(0.6)), 3.0, 5.0));
                c.text(pos2(x(hz), r.top() + 3.0), Align2::CENTER_TOP, format!("{n}f"), font(12.0), TRIG);
            }
        }
        if f.numerar {
            let mut used: Vec<Rect> = vec![];
            for (i, k) in v["picos"].as_array().into_iter().flatten().enumerate() {
                let q = pos2(x(k["frequencia"].as_f64().unwrap_or(0.0)), y(f.show(k["dbv"].as_f64().unwrap_or(-200.0))));
                let b = Rect::from_center_size(q - vec2(0.0, 13.0), vec2(16.0, 14.0));
                // numbers on top of numbers are unreadable: the largest peak stays
                if r.contains(q) && !used.iter().any(|u| u.intersects(b)) {
                    c.circle_stroke(q, 3.5, Stroke::new(1.2, TEXT));
                    c.text(b.center(), Align2::CENTER_CENTER, format!("{}", i + 1), font(12.0), TEXT);
                    used.push(b);
                }
            }
        }
        if f.marcas {
            for i in 0..2 {
                let (mc, px) = ([Color32::WHITE, MARK2][i], x(f.m[i]));
                c.vline(px, r.y_range(), Stroke::new(1.0, mc));
                c.text(pos2(px + 3.0, r.bottom() - 4.0), Align2::LEFT_BOTTOM, ["M1", "M2"][i], font(12.0), mc);
                if let Some(q) = level_at(&v, &data, f.m[i]) {
                    c.circle_filled(pos2(px, y(f.show(q[1]))), 4.0, mc);
                }
            }
        }

        // mouse
        let z = ui.interact(r, ui.scope_id().with("fft"), egui::Sense::click_and_drag());
        let zone = ui.interact(area, ui.scope_id().with("fft eixos"), egui::Sense::hover());
        let ptr = ui.input(|i| i.pointer.interact_pos()).unwrap_or(r.center());
        let near = |i: &usize| f.marcas && (x(f.m[*i]) - ptr.x).abs() < 6.0;
        let over = (0..2).filter(near).min_by(|a, b| (x(f.m[*a]) - ptr.x).abs().total_cmp(&(x(f.m[*b]) - ptr.x).abs()));
        if z.hovered() {
            let q = [hz_at(ptr.x), val_at(ptr.y)];
            let lvl = if f.unidade == Unit::Linear { si(q[1], &base, 3) } else { format!("{:.1} {}", q[1], f.unit(&base)) };
            let on = nearest(&data, q[0]).map(|n| trf!("   curva {}", "   trace {}", f.text(n[1], &base))).unwrap_or_default();
            p.text(pos2(r.right(), r.top() - 6.0), Align2::RIGHT_BOTTOM, format!("{}  {lvl}{on}", si(q[0], "Hz", 5)), font(13.0), TEXT);
            if over.is_some() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
            }
        }
        let k = wheel(ui, &zone);
        if k != 0 {
            let (ctrl, shift) = ui.input(|i| (i.modifiers.ctrl, i.modifiers.shift));
            let g = &mut self.prefs.fft;
            (self.fft.auto, self.fft.own) = (Auto::No, true);
            if ctrl || ptr.x < r.left() {
                g.step_div(-k.signum(), val_at(ptr.y.clamp(r.top(), r.bottom())));
            } else {
                let at = ax.to(hz_at(ptr.x.clamp(r.left(), r.right())));
                let (a, b) = if shift { (-0.1 * k as f64, 1.0 - 0.1 * k as f64) } else { let s = 0.8f64.powi(k); (at - at * s, at + (1.0 - at) * s) };
                self.fft_move(ax, a, b, fmax, df, shift);
            }
        }
        if z.drag_started_by(PointerButton::Primary) {
            self.fft.drag = Some(over.map(Hold::Mark).unwrap_or(Hold::Pan));
        }
        if z.dragged_by(PointerButton::Primary) {
            match self.fft.drag {
                Some(Hold::Mark(i)) => self.prefs.fft.m[i] = hz_at(ptr.x.clamp(r.left(), r.right())),
                Some(Hold::Pan) => {
                    (self.fft.auto, self.fft.own) = (Auto::No, true);
                    let d = z.drag_delta();
                    let k = -(d.x / r.width()) as f64;
                    self.fft_move(ax, k, 1.0 + k, fmax, df, true);
                    self.prefs.fft.topo += (d.y / r.height()) as f64 * VDIV * f.div;
                }
                None => {}
            }
        }
        if z.drag_stopped() {
            match self.fft.drag.take() {
                Some(Hold::Mark(i)) if f.grudar => {
                    // the highest point within a few pixels
                    let m = self.prefs.fft.m[i];
                    let best = data.iter().filter(|q| (x(q[0]) - x(m)).abs() < 14.0).max_by(|a, b| a[1].total_cmp(&b[1]));
                    let best = best.map(|q| q[0]).unwrap_or(m);
                    // the exact frequency of the peak, if it is in the list
                    let exact = v["picos"].as_array().into_iter().flatten().filter_map(|k| k["frequencia"].as_f64()).find(|p| (x(*p) - x(best)).abs() < 4.0);
                    self.prefs.fft.m[i] = exact.unwrap_or(best);
                }
                Some(Hold::Pan) => {
                    let g = &mut self.prefs.fft;
                    let s = if g.unidade == Unit::Linear { g.div / 10.0 } else { 1.0 };
                    g.topo = (g.topo / s).round() * s;
                }
                _ => {}
            }
        }
        if z.double_clicked() {
            self.fft.auto = Auto::X;
        }
        if z.secondary_clicked() {
            self.fft.menu = (hz_at(ptr.x), val_at(ptr.y));
        }
        z.context_menu(|ui| self.fft_menu(ui, &v, fmax, df));
    }

    /// Moves the screen to span `a..b` (as fractions of the current one); `keep` preserves the width at the edges.
    fn fft_move(&mut self, ax: Axis, mut a: f64, mut b: f64, fmax: f64, df: f64, keep: bool) {
        let (min, max) = (ax.to(if ax.log { df } else { 0.0 }), ax.to(fmax));
        if keep {
            let d = if a < min { min - a } else if b > max { max - b } else { 0.0 };
            (a, b) = (a + d, b + d);
        }
        self.prefs.fft.set_range(ax.from(a.max(min)), ax.from(b.min(max)), fmax, df);
    }

    fn fft_menu(&mut self, ui: &mut Ui, v: &Value, fmax: f64, df: f64) {
        ui.set_min_width(230.0);
        let (at, val) = self.fft.menu;
        if item(ui, tr!("Escala automática (duplo clique)", "Autoscale (double click)")) {
            self.fft.auto = Auto::X;
        }
        if item(ui, tr!("Banda inteira", "Full band")) {
            self.prefs.fft.set_range(0.0, fmax, fmax, df);
        }
        ui.separator();
        let f = &mut self.prefs.fft;
        ui.menu_button(tr!("Eixo de frequência", "Frequency axis"), |ui| {
            pick(ui, &mut f.log, &[(false, "linear"), (true, "log")]);
        });
        let old = f.unidade;
        ui.menu_button(tr!("Eixo de amplitude", "Amplitude axis"), |ui| {
            pick(ui, &mut f.unidade, &[(Unit::Linear, "linear (V RMS)"), (Unit::DbV, "log: dBV"), (Unit::DbM, "log: dBm"), (Unit::DbUv, "log: dBµV")]);
        });
        if f.unidade != old {
            self.fft.auto = Auto::Y;
        }
        ui.menu_button(tr!("Amplitude por divisão", "Amplitude per division"), |ui| {
            if f.unidade == Unit::Linear {
                for (d, t) in [(1, tr!("aumentar", "increase")), (-1, tr!("diminuir", "decrease"))] {
                    if ui.button(t).clicked() {
                        f.step_div(d, 0.0);
                    }
                }
            } else {
                let d = f.div;
                pick(ui, &mut f.div, &[(1.0, "1 dB"), (2.0, "2 dB"), (5.0, "5 dB"), (10.0, "10 dB"), (20.0, "20 dB")]);
                if f.div != d {
                    f.topo = ((val + (f.topo - val) * f.div / d) / f.div).round() * f.div;
                }
            }
        });
        ui.separator();
        let o = f.sinal.clone();
        ui.menu_button(tr!("Sinal", "Signal"), |ui| pick_text(ui, &mut f.sinal, &SOURCES));
        let new = f.sinal != o;
        ui.menu_button(tr!("Janela", "Window"), |ui| pick_text(ui, &mut f.janela, &WINDOWS));
        ui.menu_button(tr!("Amostras (resolução)", "Samples (resolution)"), |ui| pick(ui, &mut f.amostras, &SAMPLES));
        ui.menu_button(tr!("Média", "Average"), |ui| pick(ui, &mut f.medias, &AVERAGES));
        ui.checkbox(&mut f.maximos, tr!("Reter máximos", "Max hold"));
        ui.checkbox(&mut f.harmonicos, tr!("Mostrar harmônicos", "Show harmonics"));
        ui.checkbox(&mut f.numerar, tr!("Numerar os picos", "Number the peaks"));
        if new {
            self.fft.auto = Auto::X;
        }
        if item(ui, tr!("Recomeçar média e máximos", "Restart average and max hold")) {
            self.fft.gen_id += 1;
        }
        ui.separator();
        let f = &mut self.prefs.fft;
        for i in 0..2 {
            if item(ui, &trf!("Marca M{} aqui", "Marker M{} here", i + 1)) {
                if !f.marcas {
                    f.m = [at; 2];
                }
                (f.marcas, f.m[i]) = (true, at);
            }
        }
        if let Some(top) = v["picos"][0]["frequencia"].as_f64()
            && item(ui, tr!("M1 no maior pico", "M1 on the highest peak"))
        {
            if !f.marcas {
                f.m[1] = v["picos"][1]["frequencia"].as_f64().unwrap_or(top);
            }
            (f.marcas, f.m[0]) = (true, top);
        }
        if f.marcas && item(ui, tr!("Tirar as marcas", "Remove markers")) {
            f.marcas = false;
        }
        ui.separator();
        ui.checkbox(&mut f.so, tr!("Só o espectro", "Spectrum only"));
        if item(ui, tr!("Salvar espectro em CSV", "Save spectrum as CSV")) {
            self.save_spectrum();
        }
        if item(ui, tr!("Salvar imagem", "Save image")) {
            self.save_image();
        }
        if item(ui, tr!("Mais opções…", "More options…")) {
            self.dlg = Some(Dlg::Fft);
        }
        if item(ui, tr!("Fechar o FFT", "Close FFT")) {
            self.prefs.fft.on = false;
        }
    }

    pub(super) fn fft_dialog(&mut self, ui: &mut Ui) {
        let (lo, hi, fmax, df) = self.fft_span();
        let (mut a, mut b) = (lo, hi);
        let f = &mut self.prefs.fft;
        let (unit, src) = (f.unidade, f.sinal.clone());
        egui::Grid::new("fft").num_columns(2).spacing([14.0, 8.0]).show(ui, |ui| {
            choose_text(ui, tr!("Sinal", "Signal"), &mut f.sinal, &SOURCES);
            choose_text(ui, tr!("Janela", "Window"), &mut f.janela, &WINDOWS);
            choose(ui, tr!("Eixo de frequência", "Frequency axis"), &mut f.log, &[(false, "linear"), (true, "log")]);
            number(ui, tr!("De", "From"), &mut a, "Hz", (0.0, fmax), Step::Decade);
            number(ui, tr!("Até", "To"), &mut b, "Hz", (4.0 * df, fmax), Step::Decade);
            choose(ui, tr!("Eixo de amplitude", "Amplitude axis"), &mut f.unidade, &[(Unit::Linear, "linear"), (Unit::DbV, "dBV"), (Unit::DbM, "dBm"), (Unit::DbUv, "dBµV")]);
            if f.unidade == Unit::DbM {
                choose(ui, tr!("Carga do dBm", "dBm load"), &mut f.ohm, &[(50.0, "50 Ω"), (75.0, "75 Ω"), (600.0, "600 Ω")]);
            }
            let lin = f.unidade == Unit::Linear;
            let u = if lin { "V" } else { "" };
            number(ui, if lin { tr!("Por divisão", "Per division") } else { tr!("dB por divisão", "dB per division") }, &mut f.div, u, if lin { (1e-7, 1e3) } else { (0.5, 50.0) }, Step::Decade);
            let d = f.div;
            number(ui, tr!("Valor no topo", "Top value"), &mut f.topo, u, (-1e4, 1e4), Step::Add(d));
            choose(ui, tr!("Média", "Average"), &mut f.medias, &AVERAGES);
            choose(ui, tr!("Reter máximos", "Max hold"), &mut f.maximos, &NO_YES);
            choose(ui, tr!("Amostras (resolução)", "Samples (resolution)"), &mut f.amostras, &SAMPLES);
            choose(ui, tr!("Picos na lista", "Peaks listed"), &mut f.picos, &[(0, "0"), (3, "3"), (6, "6"), (10, "10"), (20, "20")]);
            choose(ui, tr!("Harmônicos", "Harmonics"), &mut f.harmonicos, &NO_YES);
            choose(ui, tr!("Marcas", "Markers"), &mut f.marcas, &NO_YES);
            choose(ui, tr!("Marca gruda no pico", "Marker snaps to peak"), &mut f.grudar, &NO_YES);
            choose(ui, tr!("Só o espectro", "Spectrum only"), &mut f.so, &NO_YES);
        });
        if (a, b) != (lo, hi) {
            f.set_range(a, b.max(a + 4.0 * df), fmax, df);
            (self.fft.auto, self.fft.own) = (Auto::No, true);
        }
        if f.unidade != unit {
            self.fft.auto = Auto::Y;
        }
        if f.sinal != src {
            self.fft.auto = Auto::X;
        }
        ui.horizontal(|ui| {
            if ui.button(tr!("Escala automática", "Autoscale")).clicked() {
                self.fft.auto = Auto::X;
            }
            if ui.button(tr!("Banda inteira", "Full band")).clicked() {
                self.prefs.fft.set_range(0.0, fmax, fmax, df);
            }
            if ui.button(tr!("Recomeçar média", "Restart average")).clicked() {
                self.fft.gen_id += 1;
            }
            if ui.button(tr!("Salvar CSV", "Save CSV")).clicked() {
                self.save_spectrum();
            }
            if ui.button(tr!("Fechar o FFT", "Close FFT")).clicked() {
                self.prefs.fft.on = false;
                self.dlg = None;
            }
        });
        let help = tr!(
            "Hann separa bem as frequências; Flattop acerta a amplitude; Blackman-Harris acha um tom fraco perto de um forte.\nMais amostras = raias mais finas. Taxa mais alta (menos tempo por divisão) = banda mais larga.\nNo gráfico: roda amplia, Ctrl+roda muda a amplitude, Shift+roda anda, arrastar move, botão direito abre o menu.",
            "Hann separates frequencies well; Flattop gets the amplitude right; Blackman-Harris finds a weak tone next to a strong one.\nMore samples = finer bins. Higher rate (less time per division) = wider band.\nOn the plot: wheel zooms, Ctrl+wheel changes amplitude, Shift+wheel pans, drag moves, right click opens the menu."
        );
        ui.label(egui::RichText::new(help).color(DIM));
    }

    /// Cards in the results column.
    pub(super) fn fft_cards(&self, ui: &mut Ui) {
        let Some(Ok(v)) = self.polled.get("espectro") else { return };
        let f = &self.prefs.fft;
        let base = v["unidade"].as_str().unwrap_or("V");
        let level = |k: &Value| f.text(k["dbv"].as_f64().unwrap_or(-180.0), base);
        let hz = |k: &Value| si(k["frequencia"].as_f64().unwrap_or(0.0), "Hz", 5);
        if f.marcas {
            let c = curve(v, "curva_hz_dbv");
            card(ui, tr!("Marcas do FFT", "FFT markers"), Color32::WHITE, |ui| {
                let q = f.m.map(|m| level_at(v, &c, m).map(|q| q[1]));
                for i in 0..2 {
                    line(ui, ["M1", "M2"][i], &si(f.m[i], "Hz", 5), None);
                    line(ui, "", &q[i].map(|d| f.text(d, base)).unwrap_or("—".into()), None);
                }
                line(ui, "Δf", &si(f.m[1] - f.m[0], "Hz", 5), None);
                if let [Some(a), Some(b)] = q {
                    line(ui, "ΔdB", &format!("{:.1} dB", b - a), None);
                }
            });
        }
        card(ui, tr!("Espectro", "Spectrum"), TEXT, |ui| {
            let f0 = v["fundamental"].as_f64();
            line(ui, tr!("Fundamental", "Fundamental"), &f0.map(|f| si(f, "Hz", 5)).unwrap_or("—".into()), None);
            let thd = v["thd_pct"].as_f64();
            let why = tr!("Precisa de um pico com vários ciclos no trecho: aumente as amostras ou o tempo por divisão", "Needs a peak with several cycles in the span: increase samples or time per division");
            line(ui, "THD (2–10)", &thd.map(|t| format!("{t:.2} %")).unwrap_or("—".into()), thd.is_none().then_some(why));
            line(ui, tr!("Raia", "Bin"), &si(v["resolucao_hz"].as_f64().unwrap_or(0.0), "Hz", 4), None);
            for (i, k) in v["picos"].as_array().into_iter().flatten().enumerate() {
                line(ui, &format!("{}  {}", i + 1, hz(k)), &level(k), None);
            }
        });
        if f.harmonicos {
            card(ui, tr!("Harmônicos", "Harmonics"), TRIG, |ui| {
                for h in v["harmonicos"].as_array().into_iter().flatten() {
                    let n = h["n"].as_u64().unwrap_or(0);
                    let t = if n == 1 { level(h) } else { format!("{:.1} dBc", h["dbc"].as_f64().unwrap_or(0.0)) };
                    line(ui, &format!("{n}f  {}", hz(h)), &t, None);
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn units_and_ranges() {
        let mut f = Fft { unidade: Unit::DbM, ..Default::default() };
        // 1 mW into 50 Ω = 0.2236 V
        assert!(f.show(crate::dsp::dbv(0.05f64.sqrt())).abs() < 1e-9);
        f.set_range(100.0, 3e6, 2e6, 50.0);
        assert_eq!((f.f1, f.range(2e6, 50.0), f.range(24e6, 50.0)), (0.0, (100.0, 2e6), (100.0, 24e6)));
        (f.log, f.f0) = (true, 0.0);
        assert_eq!(f.range(2e6, 50.0), (50.0, 2e6));
        // band beyond the limit: never inverted nor empty
        (f.f0, f.f1) = (9e6, 10e6);
        let (a, b) = f.range(2e6, 50.0);
        assert!(a > 0.0 && b - a >= 199.0 && b <= 2e6);
    }
    #[test]
    fn fits_the_curve() {
        let c: Vec<[f64; 2]> = (1..100).map(|i| [i as f64, if i == 10 { -6.8 } else { -75.0 }]).collect();
        let mut f = Fft::default();
        f.fit(&c);
        assert_eq!((f.topo, f.div), (0.0, 10.0));
        f.unidade = Unit::Linear;
        f.fit(&c);
        assert!((f.div - 0.1).abs() < 1e-9 && (f.topo - 0.8).abs() < 1e-9);
    }
    #[test]
    fn axis_goes_and_returns() {
        for log in [false, true] {
            let a = Axis { lo: 100.0, hi: 1e6, log };
            assert!((a.from(a.to(12_345.0)) - 12_345.0).abs() < 1e-6 && a.to(100.0).abs() < 1e-9 && (a.to(1e6) - 1.0).abs() < 1e-9);
        }
    }
}
