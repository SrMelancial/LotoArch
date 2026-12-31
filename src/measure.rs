//! Automatic measurements. Rule: when it cannot be measured, the answer is the reason, never a made-up number.
//! Definitions: `docs/measurements.md`.

use crate::{tr, trf};
use crate::engine::Capture;
use crate::units;
use serde::Serialize;

/// Where the signal comes from: a channel or math between the two.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Src {
    Ch(usize),
    Add,
    Sub,
    Mul,
}

impl Src {
    pub fn parse(s: &str) -> Result<Src, String> {
        match s.replace(' ', "").to_uppercase().replace('−', "-").replace(['×', 'X'], "*").as_str() {
            "A+B" => Ok(Src::Add),
            "A-B" => Ok(Src::Sub),
            "A*B" => Ok(Src::Mul),
            o => crate::config::channel(o).map(Src::Ch).map_err(|_| trf!("canal \"{s}\" não existe; use A, B, A+B, A-B ou A*B", "channel \"{s}\" does not exist; use A, B, A+B, A-B or A*B")),
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Src::Ch(0) => "A",
            Src::Ch(_) => "B",
            Src::Add => "A+B",
            Src::Sub => "A-B",
            Src::Mul => "A*B",
        }
    }
}

/// Span of signal in volts, with what is needed to trust it.
#[derive(Clone, Debug)]
pub struct Wave {
    pub x: Vec<f64>,
    pub fs: f64,
    /// Instant of the first sample.
    pub t0: f64,
    /// Volts per code.
    pub lsb: f64,
    pub unit: String,
    /// Hit the converter full scale.
    pub clipped: bool,
    pub gap: bool,
    pub burst: bool,
}

impl Wave {
    pub fn new(c: &Capture, src: Src, r: std::ops::Range<usize>) -> Wave {
        let clip = |ch: usize| r.clone().any(|i| matches!(c.code(ch, i), 0 | 255));
        let (ka, kb) = (c.conv[0].k.abs(), c.conv[1].k.abs());
        let (ua, ub) = (c.cfg.a.unidade.clone(), c.cfg.b.unidade.clone());
        let two = |f: fn(f64, f64) -> f64| r.clone().map(|i| f(c.conv[0].volts(c.code(0, i)), c.conv[1].volts(c.code(1, i)))).collect::<Vec<f64>>();
        let (x, lsb, unit, clipped) = match src {
            Src::Ch(ch) => (c.volts(ch, r.clone()), c.conv[ch].k.abs(), c.cfg.ch(ch).unidade.clone(), clip(ch)),
            Src::Add => (two(|a, b| a + b), ka + kb, ua, clip(0) || clip(1)),
            Src::Sub => (two(|a, b| a - b), ka + kb, ua, clip(0) || clip(1)),
            Src::Mul => {
                let x = two(|a, b| a * b);
                let big = |ch: usize| r.clone().map(|i| c.conv[ch].volts(c.code(ch, i)).abs()).fold(0.0, f64::max);
                let unit = if (ua == "V" && ub == "A") || (ua == "A" && ub == "V") { "W".to_string() } else { format!("{ua}·{ub}") };
                (x, ka * big(1) + kb * big(0), unit, clip(0) || clip(1))
            }
        };
        Wave { x, fs: c.fs, t0: c.time(r.start as f64), lsb, unit, clipped, gap: c.gaps.iter().any(|g| r.contains(g)), burst: c.burst }
    }
}

/// A full transition between the 10 and 90 % thresholds. Instants in seconds.
#[derive(Clone, Copy, Debug)]
pub struct Edge {
    pub up: bool,
    pub start: f64,
    pub mid: f64,
    pub end: f64,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Reading {
    pub medida: String,
    pub fonte: String,
    /// `None` when it cannot be measured; see `motivo` (reason).
    pub valor: Option<f64>,
    pub unidade: String,
    /// Smallest difference this capture can show.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resolucao: Option<f64>,
    /// Cycles, edges or pairs used in the average.
    pub n: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub desvio: Option<f64>,
    /// The real value is smaller than this (faster than the sampling).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub menor_que: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub motivo: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub avisos: Vec<String>,
}

impl Reading {
    pub fn text(&self) -> String {
        if let Some(v) = self.valor {
            return fmt(v, &self.unidade);
        }
        if let Some(m) = self.menor_que {
            return format!("< {}", fmt(m, &self.unidade));
        }
        "—".into()
    }
}

pub fn fmt(v: f64, unit: &str) -> String {
    match unit {
        "%" => format!("{v:.2} %"),
        "°" => format!("{v:.1}°"),
        "" => format!("{v}"),
        _ => units::format(v, unit, 4),
    }
}

/// (key, name, other accepted names). Two-channel ones are in `PAIR`.
pub const LIST: [(&str, &str, &[&str]); 32] = [
    ("vmax", "Vmax", &["maximo", "max"]),
    ("vmin", "Vmin", &["minimo", "min"]),
    ("vpp", "Vpp", &["pico_a_pico"]),
    ("vtopo", "Vtopo|Vtop", &["vtop", "topo"]),
    ("vbase", "Vbase", &["base"]),
    ("vamp", "Vamp", &["amplitude"]),
    ("vsup", "V 90 %", &["vupper"]),
    ("vmeio", "V 50 %", &["vmid"]),
    ("vinf", "V 10 %", &["vlower"]),
    ("vmedia", "Vmédia|Vavg", &["media", "vavg", "avg"]),
    ("vrms", "VRMS", &["rms"]),
    ("vrms_ca", "VRMS CA|VRMS AC", &["ac_rms", "rms_ca"]),
    ("vrms_ciclo", "VRMS ciclo|VRMS cycle", &["rms_ciclo"]),
    ("vmedia_ciclo", "Vmédia ciclo|Vavg cycle", &["media_ciclo"]),
    ("sobressinal", "Sobressinal|Overshoot", &["overshoot"]),
    ("pre_sinal", "Pré-sinal|Preshoot", &["preshoot"]),
    ("area", "Área|Area", &[]),
    ("area_ciclo", "Área ciclo|Area cycle", &[]),
    ("frequencia", "Freq.", &["freq", "f"]),
    ("periodo", "Período|Period", &["period", "t"]),
    ("subida", "Subida|Rise", &["rise", "risetime"]),
    ("descida", "Descida|Fall", &["fall", "falltime"]),
    ("largura_pos", "Largura +|Width +", &["largura+", "largura", "width"]),
    ("largura_neg", "Largura −|Width −", &["largura-"]),
    ("duty", "Duty +", &["duty+", "duty_pos"]),
    ("duty_neg", "Duty −", &["duty-"]),
    ("tvmax", "T do Vmax|T at Vmax", &[]),
    ("tvmin", "T do Vmin|T at Vmin", &[]),
    ("bordas_subida", "Bordas ↑|Edges ↑", &["bordas+"]),
    ("bordas_descida", "Bordas ↓|Edges ↓", &["bordas-"]),
    ("slew_subida", "Slew ↑", &["slew+", "slew"]),
    ("slew_descida", "Slew ↓", &["slew-"]),
];
/// Between two channels: (key, name, is the A edge rising?, is the B edge rising?, is it phase?)
pub const PAIR: [(&str, &str, bool, bool, bool); 8] = [
    ("atraso_ss", "Atraso ↑↑|Delay ↑↑", true, true, false),
    ("atraso_dd", "Atraso ↓↓|Delay ↓↓", false, false, false),
    ("atraso_sd", "Atraso ↑↓|Delay ↑↓", true, false, false),
    ("atraso_ds", "Atraso ↓↑|Delay ↓↑", false, true, false),
    ("fase_ss", "Fase ↑↑|Phase ↑↑", true, true, true),
    ("fase_dd", "Fase ↓↓|Phase ↓↓", false, false, true),
    ("fase_sd", "Fase ↑↓|Phase ↑↓", true, false, true),
    ("fase_ds", "Fase ↓↑|Phase ↓↑", false, true, true),
];
pub const DEFAULT: [&str; 6] = ["frequencia", "vpp", "vmedia", "vrms", "duty", "periodo"];

/// Name given by the user → key.
pub fn key(s: &str) -> Result<&'static str, String> {
    let n = s.trim().to_lowercase().replace([' ', '-'], "_").replace("__", "_");
    let raw = s.trim().to_lowercase();
    LIST.iter()
        .find(|(k, _, al)| *k == n || al.contains(&n.as_str()) || al.contains(&raw.as_str()))
        .map(|x| x.0)
        .or_else(|| PAIR.iter().find(|p| p.0 == n || (n == "atraso" && p.0 == "atraso_ss") || (n == "fase" && p.0 == "fase_ss")).map(|p| p.0))
        .ok_or_else(|| {
            let all: Vec<&str> = LIST.iter().map(|x| x.0).chain(PAIR.iter().map(|p| p.0)).collect();
            trf!("medida \"{s}\" não existe; use {}", "measurement \"{s}\" does not exist; use {}", all.join(", "))
        })
}

pub fn label(k: &str) -> &'static str {
    let s: &'static str = LIST.iter().find(|x| x.0 == k).map(|x| x.1).or_else(|| PAIR.iter().find(|p| p.0 == k).map(|p| p.1)).unwrap_or("?");
    crate::lang::pick(s)
}

/// Computations done once per span; measurements only look them up.
pub struct Analysis {
    pub w: Wave,
    pub max: f64,
    pub min: f64,
    imax: usize,
    imin: usize,
    pub top: f64,
    pub base: f64,
    pub edges: Vec<Edge>,
    mean: f64,
    rms: f64,
    /// Variation large enough to be signal, not converter noise.
    alive: bool,
}

struct Stat {
    mean: f64,
    min: f64,
    max: f64,
    dev: f64,
    n: usize,
}

fn stat(v: &[f64]) -> Option<Stat> {
    if v.is_empty() {
        return None;
    }
    let n = v.len() as f64;
    let mean = v.iter().sum::<f64>() / n;
    Some(Stat {
        mean,
        min: v.iter().copied().fold(f64::INFINITY, f64::min),
        max: v.iter().copied().fold(f64::NEG_INFINITY, f64::max),
        dev: (v.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / n).sqrt(),
        n: v.len(),
    })
}

/// Top or base: the most frequent level of that half, or the extreme if there is no flat level.
fn plateau(x: &[f64], lo: f64, hi: f64, lsb: f64, extreme: f64) -> f64 {
    let bins = ((hi - lo) / lsb).ceil().clamp(1.0, 512.0) as usize;
    let mut h = vec![0u32; bins + 1];
    let at = |v: f64| (((v - lo) / (hi - lo) * bins as f64) as usize).min(bins);
    for v in x.iter().filter(|v| **v >= lo && **v <= hi) {
        h[at(*v)] += 1;
    }
    let used: Vec<u32> = h.iter().copied().filter(|c| *c > 0).collect();
    let Some((m, peak)) = h.iter().copied().enumerate().max_by_key(|(_, c)| *c) else { return extreme };
    let avg = used.iter().map(|c| *c as f64).sum::<f64>() / used.len().max(1) as f64;
    if (peak as f64) < 3.0 * avg && used.len() > 3 {
        return extreme;
    }
    // average around the peak: resolves better than one code
    let (mut s, mut n) = (0.0, 0.0);
    for v in x.iter().filter(|v| **v >= lo && **v <= hi) {
        if at(*v).abs_diff(m) <= 1 {
            s += v;
            n += 1.0;
        }
    }
    if n > 0.0 { s / n } else { extreme }
}

impl Analysis {
    pub fn new(w: Wave) -> Analysis {
        let (mut max, mut min, mut imax, mut imin) = (f64::NEG_INFINITY, f64::INFINITY, 0, 0);
        let (mut s, mut q) = (0.0, 0.0);
        for (i, v) in w.x.iter().enumerate() {
            if *v > max {
                (max, imax) = (*v, i);
            }
            if *v < min {
                (min, imin) = (*v, i);
            }
            s += v;
            q += v * v;
        }
        let n = w.x.len().max(1) as f64;
        let alive = !w.x.is_empty() && max - min >= 5.0 * w.lsb;
        let half = (max + min) / 2.0;
        let (top, base) = if alive { (plateau(&w.x, half, max, w.lsb, max), plateau(&w.x, min, half, w.lsb, min)) } else { (max, min) };
        let mut a = Analysis { w, max, min, imax, imin, top, base, edges: vec![], mean: s / n, rms: (q / n).sqrt(), alive };
        if alive {
            a.find_edges();
        }
        a
    }

    fn level(&self, p: f64) -> f64 {
        self.base + p * (self.top - self.base)
    }

    fn find_edges(&mut self) {
        let (lo, mid, hi) = (self.level(0.1), self.level(0.5), self.level(0.9));
        let x = &self.w.x;
        let t = |i: usize, level: f64| {
            let (p, c) = (x[i - 1], x[i]);
            let f = if c != p { ((level - p) / (c - p)).clamp(0.0, 1.0) } else { 0.0 };
            self.w.t0 + (i as f64 - 1.0 + f) / self.w.fs
        };
        let mut out = vec![];
        let mut high: Option<bool> = None;
        let (mut start, mut middle) = (None, None);
        for i in 1..x.len() {
            let (p, c) = (x[i - 1], x[i]);
            let up = high == Some(false);
            // last exit from the level and last crossing of the middle before reaching the other side
            if up {
                if p <= lo && c > lo {
                    start = Some(t(i, lo));
                }
                if p <= mid && c > mid {
                    middle = Some(t(i, mid));
                }
            } else if high == Some(true) {
                if p >= hi && c < hi {
                    start = Some(t(i, hi));
                }
                if p >= mid && c < mid {
                    middle = Some(t(i, mid));
                }
            }
            if c >= hi && high != Some(true) {
                if let (true, Some(s), Some(m)) = (up, start, middle) {
                    out.push(Edge { up: true, start: s, mid: m, end: t(i, hi) });
                }
                high = Some(true);
                (start, middle) = (None, None);
            } else if c <= lo && high != Some(false) {
                if let (Some(true), Some(s), Some(m)) = (high, start, middle) {
                    out.push(Edge { up: false, start: s, mid: m, end: t(i, lo) });
                }
                high = Some(false);
                (start, middle) = (None, None);
            }
        }
        for e in &mut out {
            e.mid = self.refine(e, mid);
        }
        self.edges = out;
    }

    /// On a slow ramp the converter stays several samples on the same step, and taking the first one past the
    /// middle makes the edge early or late. A line through the points around the middle uses all of them.
    fn refine(&self, e: &Edge, mid: f64) -> f64 {
        let w = &self.w;
        let h = (3.0 * w.lsb).max(0.04 * (self.top - self.base).abs());
        let pos = (e.mid - w.t0) * w.fs;
        let near = |i: &usize| (w.x[*i] - mid).abs() <= h;
        // without leaving the edge itself
        let (from, to) = ((((e.start - w.t0) * w.fs).ceil().max(0.0)) as usize, (((e.end - w.t0) * w.fs).floor() as usize).min(w.x.len() - 1));
        let c = (pos as usize).clamp(from.min(to), to);
        let a = (from..=c).rev().take_while(near).last().unwrap_or(c);
        let b = (c + 1..=to).take_while(near).last().unwrap_or(c);
        let n = (b - a + 1) as f64;
        if n < 6.0 {
            return e.mid;
        }
        let (mt, mx) = ((a + b) as f64 / 2.0, w.x[a..=b].iter().sum::<f64>() / n);
        let (mut tt, mut tx) = (0.0, 0.0);
        for i in a..=b {
            let d = i as f64 - mt;
            (tt, tx) = (tt + d * d, tx + d * (w.x[i] - mx));
        }
        let at = mt + (mid - mx) * tt / tx;
        if at >= a as f64 && at <= b as f64 { w.t0 + at / w.fs } else { e.mid }
    }

    /// Instants of the middle of the edges in one direction.
    pub fn mids(&self, up: bool) -> Vec<f64> {
        self.edges.iter().filter(|e| e.up == up).map(|e| e.mid).collect()
    }

    /// Periods between like edges: rising ones, or falling ones if there are more.
    fn periods(&self) -> Vec<f64> {
        let (u, d) = (self.mids(true), self.mids(false));
        let m = if d.len() > u.len() { d } else { u };
        m.windows(2).map(|w| w[1] - w[0]).collect()
    }

    /// Pulse widths (`up`: positive ones).
    fn widths(&self, up: bool) -> Vec<f64> {
        self.edges.windows(2).filter(|w| w[0].up == up && w[1].up != up).map(|w| w[1].mid - w[0].mid).collect()
    }

    fn why_no_edges(&self) -> String {
        if self.w.x.is_empty() {
            return tr!("não há amostras neste trecho", "there are no samples in this span").into();
        }
        if !self.alive {
            return trf!("sinal parado: varia só {}, dentro do ruído do conversor", "flat signal: it only varies {}, within converter noise", units::format(self.max - self.min, &self.w.unit, 3));
        }
        tr!("menos bordas completas do que o necessário nesta tela; aumente tempo.escala", "fewer complete edges on screen than needed; increase tempo.escala (time per division)").into()
    }

    /// Span with a whole number of periods, in samples.
    fn whole_cycles(&self) -> Option<std::ops::Range<usize>> {
        let (u, d) = (self.mids(true), self.mids(false));
        let m = if d.len() > u.len() { d } else { u };
        let i = |t: f64| ((t - self.w.t0) * self.w.fs).round() as usize;
        (m.len() >= 2).then(|| i(m[0])..i(m[m.len() - 1]).min(self.w.x.len()))
    }

    pub fn get(&self, k: &str, src: Src) -> Reading {
        let w = &self.w;
        let ts = 1.0 / w.fs;
        let mut r = Reading {
            medida: k.into(),
            fonte: src.name().into(),
            valor: None,
            unidade: w.unit.clone(),
            resolucao: None,
            n: 1,
            min: None,
            max: None,
            desvio: None,
            menor_que: None,
            motivo: None,
            avisos: vec![],
        };
        if w.x.is_empty() {
            r.n = 0;
            r.motivo = Some(self.why_no_edges());
            return r;
        }
        let amp = self.top - self.base;
        let volt = |r: &mut Reading, v: f64| {
            r.valor = Some(v);
            r.resolucao = Some(w.lsb);
        };
        // average of several values, with the extremes
        let many = |r: &mut Reading, v: &[f64], unit: &str, res: f64| {
            r.unidade = unit.into();
            r.n = v.len();
            match stat(v) {
                Some(s) => {
                    r.valor = Some(s.mean);
                    r.resolucao = Some(res);
                    if s.n > 1 {
                        (r.min, r.max, r.desvio) = (Some(s.min), Some(s.max), Some(s.dev));
                    }
                }
                None => r.motivo = Some(self.why_no_edges()),
            }
        };
        let cyc = self.whole_cycles();
        match k {
            "vmax" => volt(&mut r, self.max),
            "vmin" => volt(&mut r, self.min),
            "vpp" => volt(&mut r, self.max - self.min),
            "vtopo" => volt(&mut r, self.top),
            "vbase" => volt(&mut r, self.base),
            "vamp" => volt(&mut r, amp),
            "vsup" => volt(&mut r, self.level(0.9)),
            "vmeio" => volt(&mut r, self.level(0.5)),
            "vinf" => volt(&mut r, self.level(0.1)),
            "vmedia" => volt(&mut r, self.mean),
            "vrms" => volt(&mut r, self.rms),
            "vrms_ca" => volt(&mut r, (self.rms * self.rms - self.mean * self.mean).max(0.0).sqrt()),
            "vrms_ciclo" | "vmedia_ciclo" | "area_ciclo" => match cyc {
                Some(c) if !c.is_empty() => {
                    let x = &w.x[c.clone()];
                    let n = x.len() as f64;
                    let cycles = self.periods().len();
                    volt(&mut r, match k {
                        "vrms_ciclo" => (x.iter().map(|v| v * v).sum::<f64>() / n).sqrt(),
                        "vmedia_ciclo" => x.iter().sum::<f64>() / n,
                        _ => x.iter().sum::<f64>() * ts / cycles as f64,
                    });
                    r.n = cycles;
                    if k == "area_ciclo" {
                        r.unidade = format!("{}·s", w.unit);
                        r.resolucao = None;
                    }
                }
                _ => {
                    r.n = 0;
                    r.motivo = Some(self.why_no_edges());
                }
            },
            "area" => {
                r.valor = Some(w.x.iter().sum::<f64>() * ts);
                r.unidade = format!("{}·s", w.unit);
            }
            "sobressinal" | "pre_sinal" => {
                r.unidade = "%".into();
                if self.alive && amp > 0.0 {
                    let v = if k == "sobressinal" { self.max - self.top } else { self.base - self.min };
                    r.valor = Some(100.0 * v.max(0.0) / amp);
                    r.resolucao = Some(100.0 * w.lsb / amp);
                } else {
                    r.motivo = Some(self.why_no_edges());
                }
            }
            "periodo" | "frequencia" => {
                let p = self.periods();
                let v: Vec<f64> = if k == "periodo" { p.clone() } else { p.iter().map(|x| 1.0 / x).collect() };
                many(&mut r, &v, if k == "periodo" { "s" } else { "Hz" }, ts);
                if !p.is_empty() {
                    // from first to last: the error of one edge is divided over all cycles
                    let m = p.iter().sum::<f64>() / p.len() as f64;
                    let e = ts / p.len() as f64;
                    r.valor = Some(if k == "periodo" { m } else { 1.0 / m });
                    r.resolucao = Some(if k == "periodo" { e } else { e / (m * m) });
                }
            }
            "subida" | "descida" | "slew_subida" | "slew_descida" => {
                let up = k.ends_with("subida");
                let v: Vec<f64> = self.edges.iter().filter(|e| e.up == up).map(|e| e.end - e.start).collect();
                many(&mut r, &v, "s", ts);
                if let Some(t) = r.valor
                    && t < 2.5 * ts
                {
                    // One or two samples on the edge: the number would be that of the sampling, not of the signal.
                    (r.valor, r.min, r.max, r.desvio, r.resolucao) = (None, None, None, None, None);
                    r.motivo = Some(if w.burst {
                        tr!("borda mais rápida que 48 MS/s consegue medir", "edge faster than 48 MS/s can measure").into()
                    } else {
                        trf!("borda mais rápida que a amostragem de {}; use tempo.escala até 4 µs/div (48 MS/s)", "edge faster than the {} sampling; use tempo.escala up to 4 µs/div (48 MS/s)", units::format(w.fs, "S/s", 3))
                    });
                    if !k.starts_with("slew") {
                        r.menor_que = Some(2.5 * ts);
                    }
                }
                if k.starts_with("slew") {
                    r.unidade = format!("{}/s", w.unit);
                    let dv = if up { 0.8 * amp } else { -0.8 * amp };
                    let inv = |t: Option<f64>| t.map(|t| dv / t);
                    (r.valor, r.min, r.max, r.desvio, r.resolucao) = (inv(r.valor), inv(r.max), inv(r.min), None, None);
                }
            }
            "largura_pos" | "largura_neg" => many(&mut r, &self.widths(k == "largura_pos"), "s", ts),
            "duty" | "duty_neg" => {
                let up = k == "duty";
                // each pulse with the period it starts
                let e = &self.edges;
                let v: Vec<f64> = e.windows(3).filter(|w| w[0].up == up && w[1].up != up && w[2].up == up).map(|w| 100.0 * (w[1].mid - w[0].mid) / (w[2].mid - w[0].mid)).collect();
                let p = stat(&self.periods()).map(|s| s.mean).unwrap_or(1.0);
                many(&mut r, &v, "%", 100.0 * ts / p);
            }
            "tvmax" | "tvmin" => {
                r.valor = Some(w.t0 + if k == "tvmax" { self.imax } else { self.imin } as f64 * ts);
                r.unidade = "s".into();
                r.resolucao = Some(ts);
            }
            "bordas_subida" | "bordas_descida" => {
                r.valor = Some(self.edges.iter().filter(|e| e.up == (k == "bordas_subida")).count() as f64);
                r.unidade = String::new();
            }
            _ => r.motivo = Some(tr!("medida entre dois canais", "measurement between two channels").into()),
        }
        self.warn(&mut r);
        r
    }

    fn warn(&self, r: &mut Reading) {
        if self.w.clipped {
            r.avisos.push(tr!("saturado: o sinal passa da faixa de entrada; aumente a escala ou a faixa", "clipped: the signal exceeds the input range; increase escala (V/div) or faixa").into());
        }
        if self.w.gap {
            r.avisos.push(tr!("houve perda de amostras neste trecho", "samples were lost in this span").into());
        }
    }
}

/// Delay or phase between `a` and `b`. Positive: `b` comes later.
pub fn pair(k: &str, a: &Analysis, b: &Analysis, names: (&str, &str)) -> Reading {
    let mut r = Reading {
        medida: k.into(),
        fonte: format!("{}→{}", names.0, names.1),
        valor: None,
        unidade: "s".into(),
        resolucao: None,
        n: 0,
        min: None,
        max: None,
        desvio: None,
        menor_que: None,
        motivo: None,
        avisos: vec![],
    };
    let Some(p) = PAIR.iter().find(|p| p.0 == k) else {
        r.motivo = Some(tr!("medida desconhecida", "unknown measurement").into());
        return r;
    };
    let (ea, eb) = (a.mids(p.2), b.mids(p.3));
    // for each A edge, the closest B edge
    let mut v: Vec<f64> = ea.iter().filter_map(|t| eb.iter().map(|u| u - t).min_by(|x, y| x.abs().total_cmp(&y.abs()))).collect();
    let ts = 1.0 / a.w.fs;
    let mut res = ts;
    let period = stat(&a.periods()).map(|s| s.mean);
    if let Some(t) = period {
        // edge at the border of the screen, without a pair: does not count
        v.retain(|d| d.abs() <= 0.5 * t * 1.001);
    }
    if p.4 {
        r.unidade = "°".into();
        let Some(t) = period else {
            r.motivo = Some(trf!("a fase precisa de um período completo em {}: {}", "phase needs a complete period on {}: {}", names.0, a.why_no_edges()));
            return r;
        };
        v.iter_mut().for_each(|x| *x *= 360.0 / t);
        res *= 360.0 / t;
    }
    match stat(&v) {
        Some(s) => {
            r.valor = Some(s.mean);
            r.n = s.n;
            r.resolucao = Some(res);
            if s.n > 1 {
                (r.min, r.max, r.desvio) = (Some(s.min), Some(s.max), Some(s.dev));
            }
        }
        None => {
            let (who, an) = if ea.is_empty() { (names.0, a) } else { (names.1, b) };
            r.motivo = Some(trf!("sem a borda pedida em {who}: {}", "the requested edge is missing on {who}: {}", an.why_no_edges()));
        }
    }
    a.warn(&mut r);
    if b.w.clipped && !a.w.clipped {
        b.warn(&mut r);
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    pub fn wave(fs: f64, n: usize, f: impl Fn(f64) -> f64) -> Wave {
        let lsb = 0.01;
        let x = (0..n).map(|i| (f(i as f64 / fs) / lsb).round() * lsb).collect();
        Wave { x, fs, t0: 0.0, lsb, unit: "V".into(), clipped: false, gap: false, burst: false }
    }
    fn val(a: &Analysis, k: &str) -> f64 {
        a.get(k, Src::Ch(0)).valor.unwrap_or_else(|| panic!("{k}: {:?}", a.get(k, Src::Ch(0))))
    }
    fn near(a: f64, b: f64, tol: f64) {
        assert!((a - b).abs() <= tol, "{a} != {b} (±{tol})");
    }

    #[test]
    fn square() {
        // 1 kHz, 30 % duty, 0 to 3 V
        let a = Analysis::new(wave(1e6, 5300, |t| if (t * 1e3 + 0.5).rem_euclid(1.0) < 0.3 { 3.0 } else { 0.0 }));
        near(val(&a, "frequencia"), 1000.0, 0.5);
        near(val(&a, "duty"), 30.0, 0.15);
        near(val(&a, "duty_neg"), 70.0, 0.15);
        near(val(&a, "largura_pos"), 300e-6, 1e-6);
        near(val(&a, "vamp"), 3.0, 0.011);
        near(val(&a, "vmedia_ciclo"), 0.9, 0.005);
        near(val(&a, "vrms_ciclo"), 3.0 * 0.3f64.sqrt(), 0.005);
        assert_eq!(val(&a, "bordas_subida"), 5.0);
        // instantaneous edge: do not invent a rise time
        let r = a.get("subida", Src::Ch(0));
        assert!(r.valor.is_none() && r.motivo.is_some());
        near(r.menor_que.unwrap(), 2.5e-6, 1e-12);
        assert!(a.get("slew_subida", Src::Ch(0)).valor.is_none());
    }

    #[test]
    fn sine() {
        let a = Analysis::new(wave(1e6, 10_000, |t| 1.0 + 2.0 * (2.0 * std::f64::consts::PI * 1234.0 * t).sin()));
        near(val(&a, "frequencia"), 1234.0, 0.5);
        near(val(&a, "vpp"), 4.0, 0.011);
        near(val(&a, "vmedia_ciclo"), 1.0, 0.003);
        near(val(&a, "vrms_ciclo"), 3f64.sqrt(), 0.003);
        near(val(&a, "duty"), 50.0, 0.3);
        // 10 to 90 % of a sine: 2·asin(0.8)/2πf
        near(val(&a, "subida"), 2.0 * 0.8f64.asin() / (2.0 * std::f64::consts::PI * 1234.0), 3e-6);
    }

    /// Slow sine in 8 bits: dozens of samples on the same step. Taking the first one would be off by more than 1° in phase.
    #[test]
    fn slow_sine_in_coarse_steps() {
        let w = |amp: f64, deg: f64| {
            let lsb = 0.0385;
            let mut w = wave(4e6, 20_000, move |t| ((amp * (std::f64::consts::TAU * 1e3 * t + deg.to_radians()).sin()) / lsb).round() * lsb);
            w.lsb = lsb;
            Analysis::new(w)
        };
        for deg in [10.0, 45.0, 100.0] {
            let (a, b) = (w(2.0, 0.0), w(1.0, deg));
            near(val(&a, "duty"), 50.0, 0.25);
            near(val(&b, "frequencia"), 1e3, 0.2);
            // the middle of the signal is only known to half a step: rising and falling err in opposite directions
            let ph = |up: bool| ((a.mids(up)[1] - b.mids(up)[1]) * 360e3).rem_euclid(360.0);
            near((ph(true) + ph(false)) / 2.0, deg, 0.15);
        }
    }

    #[test]
    fn ramp_edges_and_overshoot() {
        let f = |t: f64| {
            let u = (t * 1e6).rem_euclid(1000.0);
            if u < 400.0 { 0.0 } else if u < 500.0 { (u - 400.0) / 100.0 } else if u < 510.0 { 1.2 } else if u < 900.0 { 1.0 } else { 0.0 }
        };
        let a = Analysis::new(wave(1e6, 4000, f));
        near(val(&a, "subida"), 80e-6, 1.5e-6);
        near(val(&a, "sobressinal"), 20.0, 1.1);
        near(val(&a, "pre_sinal"), 0.0, 1.1);
        near(val(&a, "slew_subida"), 1e4, 300.0);
    }

    #[test]
    fn dc_and_noise_give_a_reason() {
        for amp in [0.0, 0.01, 0.02] {
            let a = Analysis::new(wave(1e6, 5000, move |t| 2.0 + amp * if (t * 1e6) as u64 % 7 < 3 { 1.0 } else { 0.0 }));
            for k in ["frequencia", "periodo", "duty", "subida", "largura_pos", "vrms_ciclo", "sobressinal"] {
                let r = a.get(k, Src::Ch(0));
                assert!(r.valor.is_none() && r.motivo.as_ref().is_some_and(|m| m.contains("parado")), "{r:?}");
            }
            near(val(&a, "vmedia"), 2.0, 0.02);
        }
    }

    #[test]
    fn half_period_on_screen() {
        let a = Analysis::new(wave(1e6, 700, |t| if t > 3e-4 { 1.0 } else { 0.0 }));
        let r = a.get("frequencia", Src::Ch(0));
        assert!(r.valor.is_none() && r.motivo.unwrap().contains("tempo.escala"));
        assert_eq!(val(&a, "bordas_subida"), 1.0);
    }

    #[test]
    fn empty_never_panics() {
        let a = Analysis::new(wave(1e6, 0, |_| 0.0));
        for (k, _, _) in LIST {
            assert!(a.get(k, Src::Ch(0)).valor.is_none());
        }
        for p in PAIR {
            assert!(pair(p.0, &a, &a, ("A", "B")).valor.is_none());
        }
    }

    #[test]
    fn clipping_is_always_told() {
        let mut w = wave(1e6, 5000, |t| if (t * 1e3).rem_euclid(1.0) < 0.5 { 1.0 } else { 0.0 });
        w.clipped = true;
        let a = Analysis::new(w);
        for (k, _, _) in LIST {
            assert!(a.get(k, Src::Ch(0)).avisos.iter().any(|m| m.contains("saturado")), "{k}");
        }
    }

    #[test]
    fn delay_and_dead_time() {
        // B rises 2 µs after A falls: half-bridge dead time
        let pwm = |t: f64, a: f64, b: f64| {
            let u = (t * 1e6).rem_euclid(50.0);
            if u >= a && u < b { 3.0 } else { 0.0 }
        };
        let a = Analysis::new(wave(48e6, 9600, move |t| pwm(t, 10.0, 25.0)));
        let b = Analysis::new(wave(48e6, 9600, move |t| pwm(t, 27.0, 48.0)));
        let r = pair("atraso_ds", &a, &b, ("A", "B"));
        near(r.valor.unwrap(), 2e-6, 3e-8);
        assert_eq!(r.n, 4);
        near(pair("fase_ss", &a, &b, ("A", "B")).valor.unwrap(), 17.0 / 50.0 * 360.0, 0.5);
        near(pair("atraso_sd", &b, &a, ("B", "A")).valor.unwrap(), -2e-6, 3e-8);
    }

    #[test]
    fn names() {
        assert_eq!(key("Freq"), Ok("frequencia"));
        assert_eq!(key("largura-"), Ok("largura_neg"));
        assert_eq!(key("duty+"), Ok("duty"));
        assert_eq!(key("atraso"), Ok("atraso_ss"));
        assert!(key("xyz").unwrap_err().contains("frequencia"));
    }
}
