//! Screen drawing: grid, waves, markers, cursors, spectrum and XY.

use super::link::Frame;
use super::widgets::*;
use super::{App, Drag};
use crate::config::{CH, HDIV, VDIV};
use crate::tr;
use crate::units::format as si;
use eframe::egui::{self, pos2, vec2, Align2, Color32, FontId, Pos2, Rect, Shape, Stroke, Ui};
use serde_json::Value;

/// Where each thing lands on screen.
#[derive(Clone, Copy)]
pub struct Map {
    pub r: Rect,
    pub t0: f64,
    pub t1: f64,
}

impl Map {
    pub fn x(&self, t: f64) -> f32 {
        self.r.left() + ((t - self.t0) / (self.t1 - self.t0)) as f32 * self.r.width()
    }
    pub fn t(&self, x: f32) -> f64 {
        self.t0 + (self.t1 - self.t0) * ((x - self.r.left()) / self.r.width()) as f64
    }
    /// `esc`: units per division; `pos`: offset.
    pub fn y(&self, v: f64, esc: f64, pos: f64) -> f32 {
        self.r.center().y - ((v + pos) / esc / VDIV) as f32 * self.r.height()
    }
    pub fn v(&self, y: f32, esc: f64, pos: f64) -> f64 {
        ((self.r.center().y - y) / self.r.height()) as f64 * esc * VDIV - pos
    }
}

pub fn font(s: f32) -> FontId {
    FontId::monospace(s)
}

/// `k`: grid brightness.
pub fn grid(p: &egui::Painter, r: Rect, k: f32) {
    let ink = BORDER.gamma_multiply(k);
    p.rect_filled(r, 0.0, BG);
    let mut shapes = vec![];
    for i in 1..HDIV as i32 {
        let x = r.left() + r.width() * i as f32 / HDIV as f32;
        let l = [pos2(x, r.top()), pos2(x, r.bottom())];
        if i == HDIV as i32 / 2 {
            shapes.push(Shape::line_segment(l, Stroke::new(1.0, ink)));
        } else {
            shapes.extend(Shape::dotted_line(&l, ink, r.height() / VDIV as f32 / 10.0, 1.1));
        }
    }
    for i in 1..VDIV as i32 {
        let y = r.top() + r.height() * i as f32 / VDIV as f32;
        let l = [pos2(r.left(), y), pos2(r.right(), y)];
        if i == VDIV as i32 / 2 {
            shapes.push(Shape::line_segment(l, Stroke::new(1.0, ink)));
        } else {
            shapes.extend(Shape::dotted_line(&l, ink, r.width() / HDIV as f32 / 10.0, 1.1));
        }
    }
    for i in 0..=(HDIV as i32 * 5) {
        let x = r.left() + r.width() * i as f32 / (HDIV as f32 * 5.0);
        shapes.push(Shape::line_segment([pos2(x, r.center().y - 3.0), pos2(x, r.center().y + 3.0)], Stroke::new(1.0, ink)));
    }
    p.extend(shapes);
    p.rect_stroke(r, 0.0, Stroke::new(1.0, BORDER), egui::StrokeKind::Outside);
}

/// One wave: `val(i)` gives the point, or minimum and maximum when `pairs`.
fn wave(p: &egui::Painter, m: &Map, p0: f64, dt: f64, n: usize, pairs: bool, dots: bool, col: Color32, w: f32, y: impl Fn(usize) -> f32) {
    if n == 0 {
        return;
    }
    let clip = m.r;
    let p = p.with_clip_rect(clip);
    let lim = |v: f32| v.clamp(clip.top() - 50.0, clip.bottom() + 50.0);
    let mut pts = Vec::with_capacity(if pairs { 2 * n } else { n });
    for i in 0..n {
        let x = m.x(p0 + i as f64 * dt);
        if pairs {
            // alternate the order so the line does not cross the column twice
            let (a, b) = (lim(y(2 * i)), lim(y(2 * i + 1)));
            let (a, b) = if i % 2 == 0 { (a, b) } else { (b, a) };
            pts.push(pos2(x, a));
            pts.push(pos2(x, b));
        } else {
            pts.push(pos2(x, lim(y(i))));
        }
    }
    let gap = if n > 1 { pts[1].x - pts[0].x } else { 0.0 };
    if dots && !pairs && gap > 9.0 {
        // visible samples: show where the device really measured
        for q in &pts {
            p.circle_filled(*q, w + 0.8, col);
        }
    }
    p.add(Shape::line(pts, Stroke::new(w, col)));
}

fn flag(p: &egui::Painter, tip: Pos2, right: bool, col: Color32, t: &str) -> Rect {
    let (w, h) = (24.0, 9.0);
    let d = if right { 1.0 } else { -1.0 };
    // `right`: the tip points right (marker to the left of the grid)
    let b = tip.x - d * w;
    let k = tip.x - d * 8.0;
    p.add(Shape::convex_polygon(vec![pos2(b, tip.y - h), pos2(k, tip.y - h), tip, pos2(k, tip.y + h), pos2(b, tip.y + h)], col, Stroke::NONE));
    p.text(pos2((b + k) / 2.0, tip.y), Align2::CENTER_CENTER, t, font(13.0), Color32::BLACK);
    Rect::from_two_pos(pos2(b, tip.y - h - 3.0), pos2(tip.x, tip.y + h + 3.0))
}

pub fn axis_label(p: &egui::Painter, at: Pos2, a: Align2, t: String, col: Color32) {
    p.text(at, a, t, font(12.0), col);
}

impl App {
    pub(super) fn plot(&mut self, ui: &mut Ui) {
        let full = ui.available_rect_before_wrap();
        let (fft, xy) = (self.prefs.fft.on && !self.prefs.xy.on, self.prefs.xy.on);
        if xy && self.prefs.xy.so {
            return self.xy_view(ui, full);
        }
        if fft && self.prefs.fft.so {
            return self.fft_view(ui, full);
        }
        let mut top = full;
        if fft {
            top.set_bottom(full.top() + full.height() * 0.5);
        }
        if xy {
            top.set_right(full.left() + full.width() * 0.5);
        }
        self.time_view(ui, top);
        if xy {
            self.xy_view(ui, Rect::from_min_max(pos2(top.right(), full.top()), full.max));
        } else if fft {
            self.fft_view(ui, Rect::from_min_max(pos2(full.left(), top.bottom()), full.max));
        }
    }

    fn time_view(&mut self, ui: &mut Ui, area: Rect) {
        let lanes = if self.prefs.decodificar { 46.0 } else { 0.0 };
        let r = Rect::from_min_max(area.min + vec2(62.0, 22.0), area.max - vec2(38.0, 26.0 + lanes));
        if r.width() < 50.0 || r.height() < 50.0 {
            return;
        }
        let w = self.cfg.window();
        let m = Map { r, t0: self.cfg.tempo.posicao - w / 2.0, t1: self.cfg.tempo.posicao + w / 2.0 };
        let p = ui.painter().clone();
        let bg = ui.interact(r, ui.scope_id().with("onda"), egui::Sense::click_and_drag());
        grid(&p, r, self.prefs.grade);
        self.cols = r.width() as usize;

        let on: Vec<usize> = (0..2).filter(|i| self.cfg.ch(*i).ligado && !(self.cfg.logica && *i == 1)).collect();
        // persistence: old frames well faded
        if self.prefs.persistencia {
            let old: Vec<_> = self.history.iter().cloned().collect();
            for f in &old {
                self.draw_frame(&p, &m, f, &on, 0.22);
            }
        }
        if let Some(f) = self.frame.clone() {
            self.draw_frame(&p, &m, &f, &on, 1.0);
            self.memory_bar(&p, &m, &f);
        }

        // axis labels
        for i in 0..=HDIV as i32 {
            let t = m.t0 + w * i as f64 / HDIV;
            let l = if t.abs() < w * 1e-6 { "0 s".into() } else { si(t, "s", 4) };
            axis_label(&p, pos2(m.x(t), r.bottom() + 5.0), Align2::CENTER_TOP, l, DIM);
        }
        let sel = if on.contains(&self.sel) { Some(self.sel) } else { on.first().copied() };
        if let Some(ch) = sel {
            let q = self.cfg.ch(ch);
            for i in 0..=VDIV as i32 {
                let v = (VDIV / 2.0 - i as f64) * q.escala - q.posicao;
                let v = if v.abs() < q.escala * 1e-6 { 0.0 } else { v };
                axis_label(&p, pos2(r.left() + 5.0, r.top() + r.height() * i as f32 / VDIV as f32 + if i == 0 { 9.0 } else { -8.0 }), Align2::LEFT_CENTER, si(v, &q.unidade, 3), CHANNEL[ch].gamma_multiply(0.75));
            }
        }

        // markers
        let ptr = ui.input(|i| i.pointer.interact_pos());
        let mut hits: Vec<(Rect, Drag)> = vec![];
        let mut order = on.clone();
        order.sort_by_key(|ch| *ch == self.sel);
        for ch in order {
            let q = self.cfg.ch(ch);
            let y = m.y(0.0, q.escala, q.posicao).clamp(r.top(), r.bottom());
            hits.push((flag(&p, pos2(r.left(), y), true, CHANNEL[ch], CH[ch]), Drag::Zero(ch)));
        }
        if self.math_src().is_some() {
            let y = m.y(0.0, self.prefs.conta_escala, self.prefs.conta_posicao).clamp(r.top(), r.bottom());
            hits.push((flag(&p, pos2(r.left(), y), true, MATH, "M"), Drag::MathZero));
        }
        let tr = self.cfg.trigger.clone();
        if on.contains(&tr.fonte) {
            let q = self.cfg.ch(tr.fonte).clone();
            let mut level = |v: f64, d: Drag, t: &str| {
                let y = m.y(v, q.escala, q.posicao).clamp(r.top(), r.bottom());
                hits.push((flag(&p, pos2(r.right(), y), false, TRIG, t), d));
                if self.level_seen.elapsed().as_secs_f32() < 2.0 || self.drag == Some(d) {
                    p.extend(Shape::dashed_line(&[pos2(r.left(), y), pos2(r.right(), y)], Stroke::new(1.0, TRIG), 6.0, 5.0));
                }
            };
            level(tr.nivel, Drag::Level, "T");
            if tr.tipo == crate::config::TrigKind::Runt {
                level(tr.nivel_baixo, Drag::LevelLow, "t");
            }
        }
        let tx = m.x(0.0);
        let inside = r.x_range().contains(tx);
        let tx = tx.clamp(r.left(), r.right());
        p.add(Shape::convex_polygon(vec![pos2(tx - 8.0, r.top() - 14.0), pos2(tx + 8.0, r.top() - 14.0), pos2(tx, r.top())], if inside { TRIG } else { TRIG.gamma_multiply(0.4) }, Stroke::NONE));
        hits.push((Rect::from_center_size(pos2(tx, r.top() - 7.0), vec2(22.0, 18.0)), Drag::Time));

        self.draw_cursors(&p, &m, &mut hits);
        if lanes > 0.0 {
            self.decode_lane(&p, &m, Rect::from_min_max(pos2(r.left(), r.bottom() + 24.0), pos2(r.right(), r.bottom() + 24.0 + lanes - 8.0)));
        }

        // the mouse: markers take precedence over the background
        let zone = ui.interact(area, ui.scope_id().with("marcas"), egui::Sense::hover());
        let over = ptr.and_then(|q| hits.iter().rev().find(|(r, _)| r.expand(3.0).contains(q)).map(|h| h.1));
        if over.is_some() && zone.contains_pointer() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
        }
        let (down, pressed, delta, dbl) = ui.input(|i| {
            (i.pointer.primary_down(), i.pointer.primary_pressed(), i.pointer.delta(), i.pointer.button_double_clicked(egui::PointerButton::Primary))
        });
        let free = zone.contains_pointer() && !ui.ctx().egui_is_using_pointer() || bg.contains_pointer();
        if pressed && free {
            self.drag = over.or(if bg.contains_pointer() { Some(Drag::Pending) } else { None });
            self.moved = egui::Vec2::ZERO;
        }
        if !down {
            self.drag = None;
        }
        if dbl && free {
            match over {
                Some(Drag::Zero(ch)) => self.cfg.ch_mut(ch).posicao = 0.0,
                Some(Drag::MathZero) => self.prefs.conta_posicao = 0.0,
                Some(Drag::Level) => self.level_half(),
                None | Some(Drag::Time) => self.cfg.tempo.posicao = 0.0,
                _ => {}
            }
            self.drag = None;
        }
        if let Some(d) = self.drag {
            self.moved += delta;
            // only after moving a bit decides whether the drag is horizontal or vertical
            let d = if d == Drag::Pending && self.moved.length() > 6.0 {
                if self.moved.x.abs() > self.moved.y.abs() { Drag::Time } else { Drag::Vertical(self.sel) }
            } else {
                d
            };
            self.drag = Some(d);
            if delta != egui::Vec2::ZERO {
                self.apply_drag(d, &m, delta, ptr.unwrap_or(r.center()));
            }
        }
        let k = wheel(ui, &zone);
        if k != 0 {
            let (ctrl, shift) = ui.input(|i| (i.modifiers.ctrl, i.modifiers.shift));
            match over {
                Some(Drag::Zero(ch)) => self.scale_channel(ch, -k),
                Some(Drag::Level) => self.cfg.trigger.nivel += k as f64 * self.cfg.ch(tr.fonte).escala / 25.0,
                _ if ctrl => self.scale_channel(self.sel, -k),
                _ if shift => self.cfg.tempo.posicao -= k as f64 * self.cfg.tempo.escala / 5.0,
                _ => self.zoom_time(-k, ptr.map(|q| m.t(q.x.clamp(r.left(), r.right())))),
            }
        }
        if bg.secondary_clicked()
            && let Some(q) = ptr
        {
            self.menu_at = m.t(q.x);
        }
        bg.context_menu(|ui| self.context_menu(ui));
    }

    fn apply_drag(&mut self, d: Drag, m: &Map, delta: egui::Vec2, at: Pos2) {
        let dt = (delta.x / m.r.width()) as f64 * (m.t1 - m.t0);
        let dy = -(delta.y / m.r.height()) as f64 * VDIV;
        let t = m.t(at.x.clamp(m.r.left(), m.r.right()));
        let y = at.y.clamp(m.r.top(), m.r.bottom());
        match d {
            Drag::Pending => {}
            Drag::Time => self.cfg.tempo.posicao -= dt,
            Drag::Zero(ch) | Drag::Vertical(ch) => {
                let q = self.cfg.ch_mut(ch);
                q.posicao = (q.posicao + dy * q.escala).clamp(-10.0 * q.escala, 10.0 * q.escala);
            }
            Drag::MathZero => self.prefs.conta_posicao += dy * self.prefs.conta_escala,
            Drag::Level | Drag::LevelLow => {
                let q = self.cfg.ch(self.cfg.trigger.fonte);
                let v = m.v(y, q.escala, q.posicao);
                // three digits: nobody wants a level of 0.5237194
                let step = q.escala / 100.0;
                let v = (v / step).round() * step;
                if d == Drag::Level { self.cfg.trigger.nivel = v } else { self.cfg.trigger.nivel_baixo = v }
            }
            Drag::CursorT(i) => self.prefs.cursor_t[i] = t,
            Drag::CursorV(i) => self.prefs.cursor_v[i] = ((m.r.center().y - y) / m.r.height()) as f64 * VDIV,
        }
    }

    fn draw_frame(&self, p: &egui::Painter, m: &Map, f: &Frame, on: &[usize], alpha: f32) {
        let Some(c) = &f.head.captura else { return };
        let (k, dots) = (self.prefs.traco, self.prefs.pontos);
        if self.math_src().is_some() && c.conta.is_some() {
            let v = f.math();
            let (e, o) = (self.prefs.conta_escala, self.prefs.conta_posicao);
            if v.len() >= if c.pares { 2 * c.n } else { c.n } {
                wave(p, m, c.p0, c.dt, c.n, c.pares, dots, MATH.gamma_multiply(alpha), 1.6 * k, |i| m.y(v[i] as f64, e, o));
            }
        }
        // the selected channel on top
        let mut order = on.to_vec();
        order.sort_by_key(|ch| *ch == self.sel);
        for ch in order {
            let v = f.codes(ch);
            let q = self.cfg.ch(ch);
            if v.is_empty() {
                continue;
            }
            // one math operation per code, not per point
            let lut: Vec<f32> = (0..=255u8).map(|v| m.y(c.conv[ch].volts(v), q.escala, q.posicao)).collect();
            wave(p, m, c.p0, c.dt, c.n, c.pares, dots, CHANNEL[ch].gamma_multiply(alpha), 1.8 * k, |i| lut[v[i] as usize]);
        }
        if self.cfg.logica && c.cfg.logica {
            let v = f.codes(1);
            let h = m.r.height() / 12.0;
            for bit in 0..4u8 {
                let base = m.r.bottom() - h * (3 - bit) as f32 * 1.25 - h * 0.3;
                wave(p, m, c.p0, c.dt, c.n, c.pares, false, CHANNEL[1].gamma_multiply(alpha), 1.4 * k, |i| base - if v.get(i).copied().unwrap_or(0) >> bit & 1 == 1 { h * 0.8 } else { 0.0 });
                axis_label(p, pos2(m.r.right() - 6.0, base - h * 0.4), Align2::RIGHT_CENTER, format!("D{bit}"), TEXT);
            }
        }
    }

    /// Memory thumbnail: which part of the capture is on screen.
    fn memory_bar(&self, p: &egui::Painter, m: &Map, f: &Frame) {
        let Some(c) = &f.head.captura else { return };
        let (a, b) = (c.t_ini.min(m.t0), c.t_fim.max(m.t1));
        if (c.t_fim - c.t_ini) < 1.3 * (m.t1 - m.t0) {
            return;
        }
        let bar = Rect::from_min_size(pos2(m.r.left() + 40.0, m.r.top() - 15.0), vec2(m.r.width() * 0.3, 8.0));
        let x = |t: f64| bar.left() + ((t - a) / (b - a)) as f32 * bar.width();
        p.rect_filled(Rect::from_x_y_ranges(x(c.t_ini)..=x(c.t_fim), bar.y_range()), 2.0, GRID);
        p.rect_filled(Rect::from_x_y_ranges(x(m.t0)..=x(m.t1).max(x(m.t0) + 2.0), bar.y_range()), 2.0, TEXT);
        p.vline(x(0.0), bar.y_range(), Stroke::new(2.0, TRIG));
    }

    fn draw_cursors(&self, p: &egui::Painter, m: &Map, hits: &mut Vec<(Rect, Drag)>) {
        if !self.prefs.cursores {
            return;
        }
        let r = m.r;
        for i in 0..2 {
            let col = [Color32::WHITE, MARK2][i];
            let line = |a: Pos2, b: Pos2| {
                if i == 0 {
                    p.line_segment([a, b], Stroke::new(1.0, col));
                } else {
                    p.extend(Shape::dashed_line(&[a, b], Stroke::new(1.0, col), 8.0, 5.0));
                }
            };
            let x = m.x(self.prefs.cursor_t[i]).clamp(r.left(), r.right());
            line(pos2(x, r.top()), pos2(x, r.bottom()));
            p.text(pos2(x + 3.0, r.bottom() - 4.0), Align2::LEFT_BOTTOM, ["X1", "X2"][i], font(12.0), col);
            hits.push((Rect::from_x_y_ranges(x - 3.0..=x + 3.0, r.y_range()), Drag::CursorT(i)));
            if self.prefs.cursores_v {
                let y = r.center().y - (self.prefs.cursor_v[i] / VDIV) as f32 * r.height();
                let y = y.clamp(r.top(), r.bottom());
                line(pos2(r.left(), y), pos2(r.right(), y));
                p.text(pos2(r.right() - 4.0, y - 2.0), Align2::RIGHT_BOTTOM, ["Y1", "Y2"][i], font(12.0), col);
                hits.push((Rect::from_x_y_ranges(r.x_range(), y - 3.0..=y + 3.0), Drag::CursorV(i)));
            } else if let Some(v) = self.value_at(self.sel, self.prefs.cursor_t[i]) {
                let q = self.cfg.ch(self.sel);
                p.circle_filled(pos2(x, m.y(v, q.escala, q.posicao).clamp(r.top(), r.bottom())), 4.0, col);
            }
        }
    }

    /// Value of the shown wave at an instant (average of the column minimum and maximum).
    pub(super) fn value_at(&self, ch: usize, t: f64) -> Option<f64> {
        let f = self.frame.as_ref()?;
        let c = f.head.captura.as_ref()?;
        let i = ((t - c.p0) / c.dt).round();
        if c.n == 0 || i < 0.0 || i >= c.n as f64 || !self.cfg.ch(ch).ligado || (self.cfg.logica && ch == 1) {
            return None;
        }
        let (i, v) = (i as usize, f.codes(ch));
        let q = |k: usize| v.get(k).map(|x| c.conv[ch].volts(*x));
        if c.pares { Some((q(2 * i)? + q(2 * i + 1)?) / 2.0) } else { q(i) }
    }

    fn decode_lane(&self, p: &egui::Painter, m: &Map, r: Rect) {
        p.rect_filled(r, 2.0, BG);
        let msg = |t: &str| {
            p.text(r.left_center() + vec2(8.0, 0.0), Align2::LEFT_CENTER, t, font(13.0), DIM);
        };
        let v = match self.polled.get("decodificar") {
            Some(Ok(v)) => v,
            Some(Err(e)) => return msg(e),
            None => return msg(tr!("decodificando…", "decoding…")),
        };
        let q = v["quadros"].as_array().map(|a| a.as_slice()).unwrap_or(&[]);
        if q.is_empty() {
            return msg(tr!("nenhum quadro completo na tela", "no complete frame on screen"));
        }
        let p = p.with_clip_rect(r);
        for f in q {
            let (a, b) = (f["t"].as_f64().unwrap_or(0.0), f["fim"].as_f64().unwrap_or(0.0));
            let (x0, x1) = (m.x(a), m.x(b));
            if x1 < r.left() || x0 > r.right() {
                continue;
            }
            let bad = !f["erro"].is_null();
            let kind = f["tipo"].as_str().unwrap_or("");
            let col = if bad { WARN } else if kind == "dado" { OK } else if kind == "endereco" { TRIG } else { DIM };
            if x1 - x0 < 2.0 {
                p.vline(x0, r.y_range(), Stroke::new(2.0, col));
                continue;
            }
            let b = Rect::from_x_y_ranges(x0..=x1, r.shrink(3.0).y_range());
            p.rect(b, 4.0, col.gamma_multiply(0.18), Stroke::new(1.0, col), egui::StrokeKind::Inside);
            let t = f["texto"].as_str().unwrap_or("");
            let g = p.layout_no_wrap(t.to_string(), font(13.0), TEXT);
            // no room for the whole text, only the value; no room even for that, nothing
            let short = f["valor"].as_u64().map(|v| format!("{v:02X}")).unwrap_or_default();
            let g = if g.size().x < b.width() - 4.0 { g } else { p.layout_no_wrap(short, font(12.0), TEXT) };
            if g.size().x < b.width() {
                p.galley(b.center() - g.size() / 2.0, g, TEXT);
            }
        }
    }
}

/// Text of a measurement coming from the service.
pub fn reading(m: &Value) -> (String, String, String) {
    let g = |k: &str| m[k].as_str().unwrap_or("").to_string();
    (g("fonte"), g("nome"), g("texto"))
}
