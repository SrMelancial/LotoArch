//! XY view: one channel against the other, with its own scales, cursors, menu and results.

use super::dialogs::Dlg;
use super::link::Frame;
use super::plot::{axis_label, font};
use super::widgets::*;
use super::{card, line, App};
use crate::config::{CH, HDIV, VDIV};
use crate::units::{self, format as si};
use crate::{tr, trf};
use eframe::egui::{self, pos2, vec2, Align2, Color32, Mesh, PointerButton, Pos2, Rect, Shape, Stroke, Ui};
use serde::{Deserialize, Serialize};

const DIV: [f64; 2] = [HDIV, VDIV];

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Trace {
    Auto,
    Line,
    Dots,
}
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Grid {
    Full,
    Cross,
    None,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Xy {
    pub on: bool,
    /// Hides the time-domain wave.
    pub so: bool,
    /// B on the horizontal.
    pub troca: bool,
    /// Uses the channels' V/div and position; otherwise, `esc` and `centro`.
    pub seguir: bool,
    pub esc: [f64; 2],
    pub centro: [f64; 2],
    /// Same scale on both axes.
    pub igual: bool,
    pub traco: Trace,
    pub grade: Grid,
    pub cursores: bool,
    pub cx: [f64; 2],
    pub cy: [f64; 2],
}

impl Default for Xy {
    fn default() -> Self {
        Xy {
            on: false,
            so: false,
            troca: false,
            seguir: true,
            esc: [1.0; 2],
            centro: [0.0; 2],
            igual: false,
            traco: Trace::Auto,
            grade: Grid::Full,
            cursores: false,
            cx: [-1.0, 1.0],
            cy: [-1.0, 1.0],
        }
    }
}

#[derive(Default)]
pub struct State {
    /// Fit when the wave arrives (counted from the request).
    pub auto: Option<std::time::Instant>,
    /// Scale changed by hand: turning XY on again does not undo it.
    own: bool,
    drag: Option<Hold>,
    menu: [f64; 2],
}
#[derive(Clone, Copy, PartialEq)]
enum Hold {
    Pan,
    X(usize),
    Y(usize),
}

/// Line and correlation between the two signals.
#[derive(Debug, PartialEq)]
pub struct Fit {
    pub min: [f64; 2],
    pub max: [f64; 2],
    pub slope: f64,
    pub r: f64,
}

/// `None` without points.
pub fn fit(p: impl Iterator<Item = [f64; 2]> + Clone) -> Option<Fit> {
    let (mut n, mut s, mut min, mut max) = (0.0, [0.0; 2], [f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
    for q in p.clone() {
        n += 1.0;
        for i in 0..2 {
            s[i] += q[i];
            min[i] = min[i].min(q[i]);
            max[i] = max[i].max(q[i]);
        }
    }
    if n < 2.0 {
        return None;
    }
    let m = s.map(|v| v / n);
    let (mut xx, mut yy, mut xy) = (0.0, 0.0, 0.0);
    for q in p {
        let (a, b) = (q[0] - m[0], q[1] - m[1]);
        (xx, yy, xy) = (xx + a * a, yy + b * b, xy + a * b);
    }
    Some(Fit { min, max, slope: xy / xx, r: xy / (xx * yy).sqrt() })
}

/// Average of the phases from rising and falling edges: the mid-level error cancels, as the signs are opposite.
fn mean_angle(a: f64, b: f64) -> f64 {
    let d = (b - a + 180.0).rem_euclid(360.0) - 180.0;
    (a + d / 2.0 + 180.0).rem_euclid(360.0) - 180.0
}

/// Unit of Y/X.
fn ratio(y: &str, x: &str) -> String {
    match (y, x) {
        ("V", "A") => "Ω".into(),
        ("A", "V") => "S".into(),
        _ if x == y => String::new(),
        _ => format!("{y}/{x}"),
    }
}
fn show_ratio(v: f64, u: &str) -> String {
    if u.is_empty() { format!("{v:.4}") } else { si(v, u, 4) }
}

impl App {
    /// Channels on the horizontal and vertical.
    pub(super) fn xy_axes(&self) -> [usize; 2] {
        if self.prefs.xy.troca { [1, 0] } else { [0, 1] }
    }
    pub(super) fn toggle_xy(&mut self) {
        self.prefs.xy.on ^= true;
        self.prefs.fft.on = false;
        if self.prefs.xy.on {
            // XY needs both
            (self.cfg.a.ligado, self.cfg.b.ligado) = (true, true);
            if !self.xy.own {
                self.xy.auto = Some(std::time::Instant::now());
            }
            if self.cfg.logica {
                self.toast(tr!("O XY precisa do canal B analógico: desligue o analisador lógico", "XY needs channel B as analog: turn the logic analyser off"), true);
            }
        }
    }
    fn xy_scale(&self) -> ([f64; 2], [f64; 2]) {
        let p = &self.prefs.xy;
        if p.seguir {
            let c = self.xy_axes().map(|i| self.cfg.ch(i));
            (c.map(|c| c.escala), c.map(|c| -c.posicao))
        } else {
            (p.esc, p.centro)
        }
    }
    /// Switches to its own scales, starting from those on screen.
    fn xy_own(&mut self) {
        let (e, c) = self.xy_scale();
        let p = &mut self.prefs.xy;
        (p.esc, p.centro, p.seguir) = (e, c, false);
        (self.xy.auto, self.xy.own) = (None, true);
    }
    fn xy_points<'a>(&self, f: &'a Frame) -> impl Iterator<Item = [f64; 2]> + Clone + 'a {
        let [i, j] = self.xy_axes();
        let k = f.head.captura.as_ref().map(|c| c.conv);
        let lut = |ch: usize| (0..=255u8).map(|v| k.map(|k| k[ch].volts(v)).unwrap_or(0.0)).collect::<Vec<f64>>();
        let (lx, ly) = (std::rc::Rc::new(lut(i)), std::rc::Rc::new(lut(j)));
        let (a, b) = f.xy();
        let (a, b) = if i == 0 { (a, b) } else { (b, a) };
        a.iter().zip(b).map(move |(x, y)| [lx[*x as usize], ly[*y as usize]])
    }
    pub(super) fn xy_autoscale(&mut self) {
        let Some(f) = self.frame.clone() else { return };
        let Some(q) = fit(self.xy_points(&f)) else { return };
        let p = &mut self.prefs.xy;
        for i in 0..2 {
            let least = self.cfg.ch(if p.troca { 1 - i } else { i }).ponta * 1e-3;
            p.esc[i] = units::step_125(((q.max[i] - q.min[i]) / (DIV[i] - 1.1) * 0.999).max(least), 1);
        }
        if p.igual {
            p.esc = [p.esc[0].max(p.esc[1]); 2];
        }
        for i in 0..2 {
            p.centro[i] = ((q.max[i] + q.min[i]) / 2.0 / p.esc[i]).round() * p.esc[i];
        }
        p.seguir = false;
        (self.xy.auto, self.xy.own) = (None, false);
    }
    /// One scale step, keeping point `at` still.
    fn xy_zoom(&mut self, dir: i32, axes: [bool; 2], at: [f64; 2]) {
        self.xy_own();
        let p = &mut self.prefs.xy;
        for i in 0..2 {
            if axes[i] || p.igual {
                let new = units::step_125(p.esc[i], dir).clamp(1e-6, 1e6);
                // the grid lands on round values
                p.centro[i] = ((at[i] + (p.centro[i] - at[i]) * new / p.esc[i]) / new).round() * new;
                p.esc[i] = new;
            }
        }
    }

    pub(super) fn xy_view(&mut self, ui: &mut Ui, area: Rect) {
        // wait for the wave to arrive with the new settings
        if self.xy.auto.is_some_and(|t| t.elapsed().as_millis() > 300) {
            self.xy_autoscale();
        }
        // square divisions: with the same scale on both axes, a circle comes out round
        let room = area.size() - vec2(114.0, 60.0);
        let d = (room.x / HDIV as f32).min(room.y / VDIV as f32);
        if d < 8.0 {
            return;
        }
        let r = Rect::from_center_size(area.center() + vec2(16.0, 0.0), vec2(d * HDIV as f32, d * VDIV as f32));
        let o = self.prefs.xy.clone();
        let (esc, mid) = self.xy_scale();
        let axes = self.xy_axes();
        let unit = axes.map(|i| self.cfg.ch(i).unidade.clone());
        let x = |v: f64| r.center().x + ((v - mid[0]) / esc[0]) as f32 * d;
        let y = |v: f64| r.center().y - ((v - mid[1]) / esc[1]) as f32 * d;
        let at = |q: Pos2| [mid[0] + ((q.x - r.center().x) / d) as f64 * esc[0], mid[1] - ((q.y - r.center().y) / d) as f64 * esc[1]];
        let p = ui.painter().clone();

        match o.grade {
            Grid::Full => super::plot::grid(&p, r, self.prefs.grade),
            g => {
                p.rect_filled(r, 0.0, BG);
                if g == Grid::Cross {
                    p.hline(r.x_range(), r.center().y, Stroke::new(1.0, BORDER));
                    p.vline(r.center().x, r.y_range(), Stroke::new(1.0, BORDER));
                }
                p.rect_stroke(r, 0.0, Stroke::new(1.0, BORDER), egui::StrokeKind::Outside);
            }
        }
        let val = |i: usize, k: f64| {
            let v = mid[i] + k * esc[i];
            if v.abs() < esc[i] * 1e-6 { format!("0 {}", unit[i]) } else { si(v, &unit[i], 3) }
        };
        for k in [-5.0, -3.0, -1.0, 1.0, 3.0, 5.0] {
            axis_label(&p, pos2(r.center().x + k as f32 * d, r.bottom() + 5.0), Align2::CENTER_TOP, val(0, k), CHANNEL[axes[0]].gamma_multiply(0.85));
        }
        for k in [-4.0, -2.0, 0.0, 2.0, 4.0] {
            axis_label(&p, pos2(r.left() - 6.0, r.center().y - k as f32 * d), Align2::RIGHT_CENTER, val(1, k), CHANNEL[axes[1]].gamma_multiply(0.85));
        }
        let head = trf!("XY   {} na horizontal, {} na vertical", "XY   {} horizontal, {} vertical", CH[axes[0]], CH[axes[1]]);
        p.text(pos2(r.left(), r.top() - 6.0), Align2::LEFT_BOTTOM, head, font(13.0), TEXT);

        // trace
        let c = p.with_clip_rect(r);
        let whole = self.frame.as_ref().and_then(|f| f.head.captura.as_ref()).is_none_or(|c| c.xy_inteiro);
        let lines = match o.traco {
            Trace::Auto => whole,
            t => t == Trace::Line,
        };
        let draw = |f: &Frame, alpha: f32| {
            if !lines {
                // each pair of values only once, stronger where the signal spends more time
                let (a, b) = f.xy();
                let mut n = std::collections::HashMap::<(u8, u8), u32>::new();
                for q in a.iter().zip(b) {
                    *n.entry((*q.0, *q.1)).or_default() += 1;
                }
                let Some(k) = f.head.captura.as_ref().map(|c| c.conv) else { return };
                let top = (n.values().copied().max().unwrap_or(1) as f32 + 1.0).ln();
                let side = |i: usize| ((k[axes[i]].volts(1) - k[axes[i]].volts(0)).abs() / esc[i]) as f32 * d;
                let s = vec2(side(0).clamp(2.5, 5.0), side(1).clamp(2.5, 5.0)) * self.prefs.traco.max(1.0);
                let mut m = Mesh::default();
                for ((a, b), hits) in n {
                    let v = [k[0].volts(a), k[1].volts(b)];
                    let q = pos2(x(v[axes[0]]), y(v[axes[1]]));
                    if r.contains(q) {
                        m.add_colored_rect(Rect::from_center_size(q, s), OK.gamma_multiply((0.35 + 0.65 * (hits as f32 + 1.0).ln() / top) * alpha));
                    }
                }
                c.add(Shape::mesh(m));
                return;
            }
            let pts = self.xy_points(f).map(|q| pos2(x(q[0]).clamp(r.left() - 1e4, r.right() + 1e4), y(q[1]).clamp(r.top() - 1e4, r.bottom() + 1e4)));
            c.add(Shape::line(pts.collect(), Stroke::new(1.3 * self.prefs.traco, OK.gamma_multiply(alpha))));
        };
        if self.prefs.persistencia {
            for f in &self.history {
                draw(f, 0.25);
            }
        }
        if let Some(f) = &self.frame {
            draw(f, 1.0);
        }
        if self.cfg.logica {
            p.text(r.center(), Align2::CENTER_CENTER, tr!("canal B está como analisador lógico", "channel B is a logic analyser"), font(15.0), WARN);
        } else if !whole && o.traco == Trace::Line {
            p.text(r.left_bottom() + vec2(8.0, -8.0), Align2::LEFT_BOTTOM, tr!("há amostras puladas: a linha pode enganar, use pontos", "samples were skipped: the line may mislead, use dots"), font(12.0), WARN);
        }

        // cursors
        if o.cursores {
            for i in 0..2 {
                let col = [Color32::WHITE, MARK2][i];
                c.vline(x(o.cx[i]), r.y_range(), Stroke::new(1.0, col));
                c.hline(r.x_range(), y(o.cy[i]), Stroke::new(1.0, col));
                c.text(pos2(x(o.cx[i]) + 3.0, r.bottom() - 4.0), Align2::LEFT_BOTTOM, ["X1", "X2"][i], font(12.0), col);
                c.text(pos2(r.right() - 4.0, y(o.cy[i]) - 2.0), Align2::RIGHT_BOTTOM, ["Y1", "Y2"][i], font(12.0), col);
            }
        }

        // mouse
        let z = ui.interact(r, ui.scope_id().with("xy"), egui::Sense::click_and_drag());
        let zone = ui.interact(r.expand2(vec2(70.0, 26.0)).intersect(area), ui.scope_id().with("xy eixos"), egui::Sense::hover());
        let ptr = ui.input(|i| i.pointer.interact_pos()).unwrap_or(r.center());
        let over = o.cursores.then(|| (0..2).flat_map(|i| [(Hold::X(i), (x(o.cx[i]) - ptr.x).abs()), (Hold::Y(i), (y(o.cy[i]) - ptr.y).abs())]).filter(|h| h.1 < 6.0).min_by(|a, b| a.1.total_cmp(&b.1)).map(|h| h.0)).flatten();
        if z.hovered() {
            let v = at(ptr);
            p.text(pos2(r.right(), r.top() - 6.0), Align2::RIGHT_BOTTOM, format!("{}, {}", si(v[0], &unit[0], 3), si(v[1], &unit[1], 3)), font(13.0), TEXT);
            match over {
                Some(Hold::X(_)) => ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal),
                Some(Hold::Y(_)) => ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical),
                _ => {}
            }
        }
        let k = wheel(ui, &zone);
        if k != 0 {
            let (ctrl, shift) = ui.input(|i| (i.modifiers.ctrl, i.modifiers.shift));
            let which = if ctrl || ptr.x < r.left() { [false, true] } else if shift || ptr.y > r.bottom() { [true, false] } else { [true, true] };
            self.xy_zoom(-k.signum(), which, at(pos2(ptr.x.clamp(r.left(), r.right()), ptr.y.clamp(r.top(), r.bottom()))));
        }
        if z.drag_started_by(PointerButton::Primary) {
            self.xy.drag = Some(over.unwrap_or(Hold::Pan));
            if self.xy.drag == Some(Hold::Pan) {
                self.xy_own();
            }
        }
        if z.dragged_by(PointerButton::Primary) {
            let (v, m) = (at(pos2(ptr.x.clamp(r.left(), r.right()), ptr.y.clamp(r.top(), r.bottom()))), z.drag_delta());
            let g = &mut self.prefs.xy;
            match self.xy.drag {
                Some(Hold::X(i)) => g.cx[i] = v[0],
                Some(Hold::Y(i)) => g.cy[i] = v[1],
                Some(Hold::Pan) => {
                    g.centro[0] -= (m.x / d) as f64 * esc[0];
                    g.centro[1] += (m.y / d) as f64 * esc[1];
                }
                None => {}
            }
        }
        if z.drag_stopped() && self.xy.drag.take() == Some(Hold::Pan) {
            for i in 0..2 {
                self.prefs.xy.centro[i] = (self.prefs.xy.centro[i] / esc[i] * 2.0).round() * esc[i] / 2.0;
            }
        }
        if z.double_clicked() {
            self.xy_autoscale();
        }
        if z.secondary_clicked() {
            self.xy.menu = at(ptr);
        }
        z.context_menu(|ui| self.xy_menu(ui));
    }

    fn xy_cursors_on(&mut self) {
        let (e, m) = self.xy_scale();
        let g = &mut self.prefs.xy;
        g.cursores = true;
        (g.cx, g.cy) = ([m[0] - 2.0 * e[0], m[0] + 2.0 * e[0]], [m[1] - 2.0 * e[1], m[1] + 2.0 * e[1]]);
    }

    fn xy_menu(&mut self, ui: &mut Ui) {
        ui.set_min_width(230.0);
        let at = self.xy.menu;
        if item(ui, tr!("Escala automática (duplo clique)", "Autoscale (double click)")) {
            self.xy_autoscale();
        }
        if item(ui, tr!("Usar a escala dos canais", "Use the channel scales")) {
            self.prefs.xy.seguir = true;
            self.xy.own = true;
        }
        let mut same = self.prefs.xy.igual;
        if ui.checkbox(&mut same, tr!("Mesma escala nos dois eixos", "Same scale on both axes")).changed() {
            self.xy_own();
            let g = &mut self.prefs.xy;
            g.igual = same;
            if same {
                g.esc = [g.esc[0].max(g.esc[1]); 2];
            }
        }
        for (i, t) in [tr!("Escala horizontal", "Horizontal scale"), tr!("Escala vertical", "Vertical scale")].into_iter().enumerate() {
            ui.menu_button(t, |ui| {
                for (dir, t) in [(1, tr!("aumentar", "increase")), (-1, tr!("diminuir", "decrease"))] {
                    if ui.button(t).clicked() {
                        self.xy_zoom(dir, [i == 0, i == 1], self.xy_scale().1);
                    }
                }
            });
        }
        if item(ui, tr!("Centralizar aqui", "Centre here")) {
            self.xy_own();
            self.prefs.xy.centro = at;
        }
        if item(ui, tr!("Centralizar no zero", "Centre on zero")) {
            self.xy_own();
            self.prefs.xy.centro = [0.0; 2];
        }
        ui.separator();
        if item(ui, tr!("Trocar os eixos", "Swap axes")) {
            self.xy_swap();
        }
        ui.menu_button(tr!("Traço", "Trace"), |ui| pick(ui, &mut self.prefs.xy.traco, &TRACES));
        ui.menu_button(tr!("Grade", "Grid"), |ui| pick(ui, &mut self.prefs.xy.grade, &GRIDS));
        ui.checkbox(&mut self.prefs.persistencia, tr!("Persistência", "Persistence"));
        if item(ui, tr!("Limpar", "Clear")) {
            self.clear();
        }
        ui.separator();
        if self.prefs.xy.cursores {
            for i in 0..2 {
                if item(ui, &trf!("Cursores X{0} e Y{0} aqui", "Cursors X{0} and Y{0} here", i + 1)) {
                    (self.prefs.xy.cx[i], self.prefs.xy.cy[i]) = (at[0], at[1]);
                }
            }
            if item(ui, tr!("Tirar os cursores", "Remove cursors")) {
                self.prefs.xy.cursores = false;
            }
        } else if item(ui, tr!("Mostrar cursores", "Show cursors")) {
            self.xy_cursors_on();
        }
        ui.separator();
        ui.checkbox(&mut self.prefs.xy.so, tr!("Só o XY", "XY only"));
        if item(ui, tr!("Salvar dados em CSV", "Save data as CSV")) {
            self.save_csv();
        }
        if item(ui, tr!("Salvar imagem", "Save image")) {
            self.save_image();
        }
        if item(ui, tr!("Mais opções…", "More options…")) {
            self.dlg = Some(Dlg::Xy);
        }
        if item(ui, tr!("Fechar o XY", "Close XY")) {
            self.prefs.xy.on = false;
        }
    }

    fn xy_swap(&mut self) {
        let g = &mut self.prefs.xy;
        g.troca ^= true;
        g.esc.swap(0, 1);
        g.centro.swap(0, 1);
        std::mem::swap(&mut g.cx, &mut g.cy);
    }

    pub(super) fn xy_dialog(&mut self, ui: &mut Ui) {
        let (old, mid) = self.xy_scale();
        let unit = self.xy_axes().map(|i| self.cfg.ch(i).unidade.clone());
        let (mut e, mut m, mut swap, mut cur) = (old, mid, self.prefs.xy.troca, self.prefs.xy.cursores);
        egui::Grid::new("xy").num_columns(2).spacing([14.0, 8.0]).show(ui, |ui| {
            choose(ui, tr!("Eixos", "Axes"), &mut swap, &[(false, "X = A, Y = B"), (true, "X = B, Y = A")]);
            choose(ui, tr!("Escalas", "Scales"), &mut self.prefs.xy.seguir, &[(true, "as dos canais|the channels'"), (false, "próprias|own")]);
            for (i, t) in [tr!("Horizontal por divisão", "Horizontal per division"), tr!("Vertical por divisão", "Vertical per division")].into_iter().enumerate() {
                number(ui, t, &mut e[i], &unit[i], (1e-6, 1e6), Step::Decade);
            }
            for (i, t) in [tr!("Centro na horizontal", "Horizontal centre"), tr!("Centro na vertical", "Vertical centre")].into_iter().enumerate() {
                number(ui, t, &mut m[i], &unit[i], (-1e6, 1e6), Step::Add(e[i] / 2.0));
            }
            choose(ui, tr!("Mesma escala nos dois", "Same scale on both"), &mut self.prefs.xy.igual, &NO_YES);
            choose(ui, tr!("Traço", "Trace"), &mut self.prefs.xy.traco, &TRACES);
            choose(ui, tr!("Grade", "Grid"), &mut self.prefs.xy.grade, &GRIDS);
            choose(ui, tr!("Persistência", "Persistence"), &mut self.prefs.persistencia, &NO_YES);
            choose(ui, tr!("Cursores", "Cursors"), &mut cur, &NO_YES);
            choose(ui, tr!("Só o XY", "XY only"), &mut self.prefs.xy.so, &NO_YES);
        });
        if swap != self.prefs.xy.troca {
            self.xy_swap();
        } else if (e, m) != (old, mid) {
            if self.prefs.xy.igual {
                let i = if e[0] != old[0] { 0 } else { 1 };
                e = [e[i]; 2];
            }
            let g = &mut self.prefs.xy;
            (g.esc, g.centro, g.seguir) = (e, m, false);
            self.xy.own = true;
        }
        if cur != self.prefs.xy.cursores {
            if cur { self.xy_cursors_on() } else { self.prefs.xy.cursores = false }
        }
        ui.horizontal(|ui| {
            if ui.button(tr!("Escala automática", "Autoscale")).clicked() {
                self.xy_autoscale();
            }
            if ui.button(tr!("Fechar o XY", "Close XY")).clicked() {
                self.prefs.xy.on = false;
                self.dlg = None;
            }
        });
        let help = tr!(
            "Curva V×I: ponha a unidade A no canal da corrente e a inclinação sai em Ω ou S.\nPara fase, mostre de um a poucos ciclos na tela.\nNo gráfico: roda amplia, Ctrl+roda só a vertical, Shift+roda só a horizontal, arrastar move, botão direito abre o menu.",
            "V×I curve: set unit A on the current channel and the slope comes out in Ω or S.\nFor phase, keep one to a few cycles on screen.\nOn the plot: wheel zooms, Ctrl+wheel vertical only, Shift+wheel horizontal only, drag moves, right click opens the menu."
        );
        ui.label(egui::RichText::new(help).color(DIM));
    }

    pub(super) fn xy_cards(&self, ui: &mut Ui) {
        let Some(f) = &self.frame else { return };
        let o = &self.prefs.xy;
        let axes = self.xy_axes();
        let unit = axes.map(|i| self.cfg.ch(i).unidade.clone());
        let u = ratio(&unit[1], &unit[0]);
        if o.cursores {
            card(ui, tr!("Cursores XY", "XY cursors"), Color32::WHITE, |ui| {
                let (dx, dy) = (o.cx[1] - o.cx[0], o.cy[1] - o.cy[0]);
                for (n, v, i) in [("X1", o.cx[0], 0), ("X2", o.cx[1], 0), ("ΔX", dx, 0), ("Y1", o.cy[0], 1), ("Y2", o.cy[1], 1), ("ΔY", dy, 1)] {
                    line(ui, n, &si(v, &unit[i], 4), None);
                }
                if dx != 0.0 {
                    line(ui, "ΔY/ΔX", &show_ratio(dy / dx, &u), None);
                }
            });
        }
        let Some(q) = fit(self.xy_points(f)) else { return };
        card(ui, "XY", OK, |ui| {
            for i in 0..2 {
                line(ui, &format!("{} pp", ["X", "Y"][i]), &si(q.max[i] - q.min[i], &unit[i], 4), None);
            }
            let ph = self.polled.get("fase").and_then(|r| r.as_ref().ok()).map(|v| v["medidas"].clone()).unwrap_or_default();
            let text = match (ph[0]["valor"].as_f64(), ph[1]["valor"].as_f64()) {
                (Some(a), Some(b)) => format!("{:.1}°", mean_angle(a, b)),
                _ => "—".into(),
            };
            line(ui, tr!("Fase", "Phase"), &text, ph[0]["motivo"].as_str().or(ph[1]["motivo"].as_str()));
            let real = q.r.is_finite();
            line(ui, tr!("Correlação", "Correlation"), &if real { format!("{:.3}", q.r) } else { "—".into() }, None);
            let ok = real && q.r.abs() > 0.97;
            let why = tr!("Só vale quando os pontos formam uma reta (correlação acima de 0,97)", "Only meaningful when the points form a straight line (correlation above 0.97)");
            line(ui, tr!("Inclinação Y/X", "Slope Y/X"), &if ok { show_ratio(q.slope, &u) } else { "—".into() }, (!ok).then_some(why));
        });
    }
}

const TRACES: [(Trace, &str); 3] = [(Trace::Auto, "auto"), (Trace::Line, "linha|line"), (Trace::Dots, "pontos|dots")];
const GRIDS: [(Grid, &str); 3] = [(Grid::Full, "completa|full"), (Grid::Cross, "só os eixos|axes only"), (Grid::None, "nenhuma|none")];

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn line_circle_and_flat() {
        // 47 Ω resistor: V against I
        let q = fit((0..100).map(|i| [i as f64 * 1e-3, i as f64 * 0.047])).unwrap();
        assert!((q.slope - 47.0).abs() < 1e-9 && q.r > 0.999 && ratio("V", "A") == "Ω");
        let q = fit((0..360).map(|i| (i as f64).to_radians()).map(|a| [a.cos(), a.sin()])).unwrap();
        assert!(q.r.abs() < 1e-9 && (q.max[0] - 1.0).abs() < 1e-9);
        assert!(!fit((0..9).map(|_| [1.0, 2.0])).unwrap().r.is_finite());
        assert!(fit([].into_iter()).is_none());
        assert_eq!((mean_angle(-43.6, -46.4), mean_angle(179.0, -179.0).abs(), mean_angle(10.0, 12.0)), (-45.0, 180.0, 11.0));
    }
}
