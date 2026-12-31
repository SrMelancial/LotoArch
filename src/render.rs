//! Oscilloscope screen as PNG, without a window: for the CLI and MCP.

use crate::tr;
use crate::api::columns;
use crate::config::{CH, HDIV, VDIV};
use crate::engine::Capture;
use crate::measure::{label, Reading};
use crate::units::format as si;
use ab_glyph::{Font, FontRef, PxScale, ScaleFont};
use tiny_skia::{Color, FillRule, Paint, PathBuilder, Pixmap, PremultipliedColorU8, Rect, Stroke, StrokeDash, Transform};

type Rgb = (u8, u8, u8);
/// Channel colors, the same as in the window.
pub const CHANNEL: [Rgb; 2] = [(255, 214, 0), (0, 214, 230)];
pub const BG: Rgb = (18, 20, 24);
pub const PANEL: Rgb = (24, 27, 32);
pub const GRID: Rgb = (48, 52, 60);
pub const BORDER: Rgb = (80, 86, 96);
pub const TEXT: Rgb = (190, 195, 205);
pub const TRIG: Rgb = (255, 140, 0);
pub const WARN: Rgb = (255, 96, 80);

struct Canvas<'a> {
    p: Pixmap,
    font: FontRef<'a>,
}

fn paint(c: Rgb, a: u8) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color_rgba8(c.0, c.1, c.2, a);
    p.anti_alias = true;
    p
}

impl Canvas<'_> {
    fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, c: Rgb, a: u8) {
        if let Some(r) = Rect::from_xywh(x, y, w.max(0.1), h.max(0.1)) {
            self.p.fill_rect(r, &paint(c, a), Transform::identity(), None);
        }
    }
    fn lines(&mut self, pts: &[(f32, f32)], w: f32, c: Rgb, a: u8, dash: Option<[f32; 2]>) {
        let mut b = PathBuilder::new();
        for (i, (x, y)) in pts.iter().enumerate() {
            if i == 0 { b.move_to(*x, *y) } else { b.line_to(*x, *y) }
        }
        let s = Stroke { width: w, dash: dash.and_then(|d| StrokeDash::new(d.to_vec(), 0.0)), ..Default::default() };
        if let Some(p) = b.finish() {
            self.p.stroke_path(&p, &paint(c, a), &s, Transform::identity(), None);
        }
    }
    fn poly(&mut self, pts: &[(f32, f32)], c: Rgb) {
        let mut b = PathBuilder::new();
        for (i, (x, y)) in pts.iter().enumerate() {
            if i == 0 { b.move_to(*x, *y) } else { b.line_to(*x, *y) }
        }
        b.close();
        if let Some(p) = b.finish() {
            self.p.fill_path(&p, &paint(c, 255), FillRule::Winding, Transform::identity(), None);
        }
    }
    fn width(&self, s: &str, size: f32) -> f32 {
        let f = self.font.as_scaled(PxScale::from(size));
        s.chars().map(|c| f.h_advance(f.glyph_id(c))).sum()
    }
    /// `y` is the top of the text. Returns where the text ended.
    fn text(&mut self, x: f32, y: f32, size: f32, c: Rgb, s: &str) -> f32 {
        let f = self.font.as_scaled(PxScale::from(size));
        let base = y + f.ascent();
        let mut at = x;
        let (w, h) = (self.p.width() as i32, self.p.height() as i32);
        let mut dots = vec![];
        for ch in s.chars() {
            let id = f.glyph_id(ch);
            let g = id.with_scale_and_position(PxScale::from(size), ab_glyph::point(at, base));
            at += f.h_advance(id);
            if let Some(o) = self.font.outline_glyph(g) {
                let b = o.px_bounds();
                o.draw(|i, j, v| dots.push((b.min.x as i32 + i as i32, b.min.y as i32 + j as i32, v)));
            }
        }
        for (px, py, v) in dots {
            if px < 0 || py < 0 || px >= w || py >= h {
                continue;
            }
            let i = (py * w + px) as usize;
            let o = self.p.pixels()[i];
            let mix = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * v.min(1.0)).round() as u8;
            if let Some(n) = PremultipliedColorU8::from_rgba(mix(o.red(), c.0), mix(o.green(), c.1), mix(o.blue(), c.2), 255) {
                self.p.pixels_mut()[i] = n;
            }
        }
        at
    }
    fn right(&mut self, x: f32, y: f32, size: f32, c: Rgb, s: &str) {
        let w = self.width(s, size);
        self.text(x - w, y, size, c, s);
    }
}

/// `span`: instants shown; `run`: "running", "stopped"…
pub fn png(c: &Capture, span: (f64, f64), read: &[Reading], run: &str, w: u32, h: u32) -> Result<Vec<u8>, String> {
    let font = FontRef::try_from_slice(epaint_default_fonts::HACK_REGULAR).map_err(|e| e.to_string())?;
    let mut p = Pixmap::new(w, h).ok_or(tr!("tamanho de imagem inválido", "invalid image size"))?;
    p.fill(Color::from_rgba8(PANEL.0, PANEL.1, PANEL.2, 255));
    let mut k = Canvas { p, font };
    let (w, h) = (w as f32, h as f32);
    let s = (h / 45.0).clamp(11.0, 26.0).min(w / 80.0).max(9.0);
    let bar = s * 2.0;
    let side = if read.is_empty() { 0.0 } else { (s * 15.0).min(w * 0.3) };
    let (gx, gy, gw, gh) = (s * 4.6, bar + s * 0.4, w - side - s * 5.6, h - 2.0 * bar - s * 2.4);

    // top bar: state, time base, acquisition, delay, trigger
    let cfg = &c.cfg;
    let ty = (bar - s) / 2.0;
    let (st, sc) = if c.rolling { (tr!("ROLANDO", "ROLLING"), (80, 220, 100)) } else if c.triggered { (tr!("DISPARO", "TRIG'D"), (80, 220, 100)) } else { (tr!("SEM TRIGGER", "NO TRIGGER"), WARN) };
    let mut x = k.text(s, ty, s, sc, st) + s * 1.2;
    let t = &cfg.trigger;
    let slope = match t.borda {
        crate::config::Slope::Subida => tr!("subida", "rising"),
        crate::config::Slope::Descida => tr!("descida", "falling"),
        crate::config::Slope::Ambas => tr!("ambas", "either"),
    };
    let items = [
        ("H", format!("{}/div", si((span.1 - span.0) / HDIV, "s", 3))),
        ("A", format!("{} {} {}pts", if c.burst { tr!("rajada", "burst") } else { tr!("contínuo", "stream") }, si(c.fs, "S/s", 3), si(c.len() as f64, "", 3))),
        ("D", si(cfg.tempo.posicao, "s", 4)),
        ("T", format!("{} {} {}", CH[t.fonte], slope, si(t.nivel, "V", 3))),
    ];
    for (l, v) in items {
        x = k.text(x, ty, s, TRIG, l) + s * 0.4;
        x = k.text(x, ty, s, TEXT, &v) + s * 1.2;
    }
    if x < w - side - s * 5.0 {
        k.right(w - s, ty, s, TEXT, run);
    }

    // grid
    k.rect(gx, gy, gw, gh, BG, 255);
    for i in 0..=HDIV as i32 {
        let px = gx + gw * i as f32 / HDIV as f32;
        k.lines(&[(px, gy), (px, gy + gh)], 1.0, if i == 5 { BORDER } else { GRID }, 255, (i != 5).then_some([2.0, 3.0]));
        if i % 2 == 0 {
            let v = span.0 + (span.1 - span.0) * i as f64 / HDIV;
            let l = if v.abs() < (span.1 - span.0) * 1e-6 { "0 s".into() } else { si(v, "s", 4) };
            let lw = k.width(&l, s * 0.85);
            k.text((px - lw / 2.0).clamp(gx - s * 2.0, gx + gw - lw + s), gy + gh + s * 0.4, s * 0.85, TEXT, &l);
        }
    }
    for i in 0..=VDIV as i32 {
        let py = gy + gh * i as f32 / VDIV as f32;
        k.lines(&[(gx, py), (gx + gw, py)], 1.0, if i == 4 { BORDER } else { GRID }, 255, (i != 4).then_some([2.0, 3.0]));
    }
    k.lines(&[(gx, gy), (gx + gw, gy), (gx + gw, gy + gh), (gx, gy + gh), (gx, gy)], 1.0, BORDER, 255, None);

    // waves
    let r = c.range(span.0, span.1);
    let px = |t: f64| gx + (gw as f64 * (t - span.0) / (span.1 - span.0)) as f32;
    let py = |ch: usize, v: f64| {
        let q = cfg.ch(ch);
        let y = gy as f64 + gh as f64 * (0.5 - (v + q.posicao) / q.escala / VDIV);
        y.clamp(gy as f64, (gy + gh) as f64) as f32
    };
    let analog: Vec<usize> = (0..2).filter(|i| cfg.ch(*i).ligado && !(cfg.logica && *i == 1)).collect();
    if !r.is_empty() {
        let (ts, cols) = columns(c, r.clone(), gw as usize);
        let dense = r.len() > 2 * gw as usize;
        for &ch in analog.iter().rev() {
            let mut pts = vec![];
            for (t, v) in ts.iter().zip(&cols[ch]) {
                if dense {
                    pts.push((px(*t), py(ch, v[0])));
                }
                pts.push((px(*t), py(ch, v[1])));
            }
            k.lines(&pts, (s / 9.0).max(1.3), CHANNEL[ch], 255, None);
        }
        if cfg.logica {
            for bit in 0..4 {
                let y = |on: bool| gy + gh * (0.62 + 0.09 * bit as f32) + if on { 0.0 } else { gh * 0.06 };
                let n = (gw as usize).min(r.len());
                let pts: Vec<(f32, f32)> = (0..n).map(|i| r.start + i * r.len() / n).map(|i| (px(c.time(i as f64)), y(c.code(1, i) >> bit & 1 == 1))).collect();
                k.lines(&pts, 1.5, CHANNEL[1], 255, None);
                k.text(gx + 4.0, y(true), s * 0.8, TEXT, &format!("D{bit}"));
            }
        }
    }
    // markers: channel zeros, trigger level and instant
    for &ch in &analog {
        let y = py(ch, 0.0);
        k.poly(&[(gx - s * 1.5, y - s * 0.55), (gx - s * 0.55, y - s * 0.55), (gx, y), (gx - s * 0.55, y + s * 0.55), (gx - s * 1.5, y + s * 0.55)], CHANNEL[ch]);
        k.text(gx - s * 1.3, y - s * 0.45, s * 0.85, (0, 0, 0), CH[ch]);
        // scale on the left, first channel only
        if ch == analog[0] {
            for i in (0..=8).step_by(2) {
                let v = (4.0 - i as f64) * cfg.ch(ch).escala - cfg.ch(ch).posicao;
                let yy = gy + gh * i as f32 / 8.0;
                if (yy - y).abs() > s {
                    k.right(gx - s * 0.4, yy - s * 0.4, s * 0.8, CHANNEL[ch], &si(v, &cfg.ch(ch).unidade, 3));
                }
            }
        }
    }
    if analog.contains(&t.fonte) {
        let y = py(t.fonte, t.nivel);
        k.poly(&[(gx + gw + s * 0.9, y - s * 0.45), (gx + gw, y), (gx + gw + s * 0.9, y + s * 0.45)], TRIG);
        k.lines(&[(gx, y), (gx + gw, y)], 1.0, TRIG, 90, Some([6.0, 6.0]));
    }
    if (span.0..=span.1).contains(&0.0) && c.triggered {
        let x = px(0.0);
        k.poly(&[(x - s * 0.45, gy), (x + s * 0.45, gy), (x, gy + s * 0.8)], TRIG);
    }

    // measurements on the right
    if side > 0.0 {
        let x0 = w - side + s * 0.6;
        let mut y = gy;
        let mut last = "";
        for r in read {
            if y > h - bar - s * 2.5 {
                break;
            }
            let ch = if r.fonte == "B" { 1 } else { 0 };
            if r.fonte != last {
                y += if last.is_empty() { 0.0 } else { s * 0.5 };
                let name = if cfg.ch(ch).rotulo.is_empty() { r.fonte.clone() } else { format!("{} {}", r.fonte, cfg.ch(ch).rotulo) };
                k.text(x0, y, s, CHANNEL[ch], &name);
                y += s * 1.5;
                if r.avisos.iter().any(|a| a.contains(tr!("saturado", "clipped"))) {
                    k.text(x0, y, s * 0.9, WARN, tr!("SATURADO", "CLIPPED"));
                    y += s * 1.4;
                }
                last = &r.fonte;
            }
            k.text(x0, y, s * 0.85, (140, 146, 158), label(&r.medida));
            k.right(w - s * 0.6, y, s * 0.9, TEXT, &r.text());
            y += s * 1.4;
        }
    }

    // channels at the bottom
    let mut x = s;
    let y = h - bar + ty;
    for ch in 0..2 {
        let q = cfg.ch(ch);
        let on = analog.contains(&ch);
        let col = if on { CHANNEL[ch] } else { BORDER };
        let mut l = format!("{}  {}/div  {}  ±{}", CH[ch], si(q.escala, &q.unidade, 3), q.acoplamento.name(), c.conv[ch].faixa.name());
        if q.ponta != 1.0 {
            l += &format!("  {}x", q.ponta);
        }
        if q.inverter {
            l += "  inv";
        }
        if !on {
            l = format!("{}  {}", CH[ch], if cfg.logica && ch == 1 { tr!("lógica", "logic") } else { tr!("desligado", "off") });
        }
        x = k.text(x, y, s, col, &l) + s * 2.0;
    }
    k.p.encode_png().map_err(|e| e.to_string())
}
