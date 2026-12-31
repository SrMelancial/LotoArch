//! Software trigger: looks for the event in every sample of a channel, skipping none.

use crate::config::{Polarity, Slope, TrigKind, Trigger, When};

/// Levels already in converter codes.
#[derive(Clone, Debug)]
pub struct Scanner {
    cfg: Trigger,
    fs: f64,
    /// Channel whose code rises when the voltage falls.
    flip: bool,
    level: f32,
    low: f32,
    hyst: f32,
    s: State,
}

#[derive(Clone, Debug, Default)]
struct State {
    prev: Option<u8>,
    up_armed: bool,
    down_armed: bool,
    last_up: Option<f64>,
    last_down: Option<f64>,
    last_edge: Option<f64>,
    /// Runt: started crossing the first level at…, and has not reached the second yet.
    runt: Option<f64>,
    runt_armed: bool,
}

impl Scanner {
    /// `zero` and `k`: channel conversion (`volts = (code − zero) × k`, with negative `k` if inverted).
    pub fn new(cfg: &Trigger, fs: f64, zero: f64, k: f64) -> Scanner {
        let code = |v: f64| {
            let c = zero + v / k;
            (if k < 0.0 { 255.0 - c } else { c }) as f32
        };
        Scanner {
            level: code(cfg.nivel),
            low: code(cfg.nivel_baixo),
            hyst: if cfg.rejeitar_ruido { 6.0 } else { 2.0 },
            flip: k < 0.0,
            fs,
            cfg: cfg.clone(),
            s: State::default(),
        }
    }

    /// Is the level within what the converter sees?
    pub fn reachable(&self) -> bool {
        let ok = |l: f32| l > 0.0 && l < 255.0;
        ok(self.level) && (self.cfg.tipo != TrigKind::Runt || ok(self.low))
    }

    /// Forgets the past (after a gap).
    pub fn reset(&mut self) {
        self.s = State::default();
    }

    /// Walks `data` (interleaved) on channel `ch`; `base` is the absolute index of the first sample.
    /// Returns (samples walked, event position). Call again from where it stopped.
    pub fn feed(&mut self, data: &[u8], ch: usize, base: u64) -> (usize, Option<f64>) {
        let n = data.len() / 2;
        for i in 0..n {
            let raw = data[2 * i + ch];
            let c = if self.flip { 255 - raw } else { raw };
            if let Some(p) = self.step(c, base as f64 + i as f64) {
                return (i + 1, Some(p));
            }
        }
        (n, None)
    }

    #[inline]
    fn step(&mut self, c: u8, pos: f64) -> Option<f64> {
        let x = c as f32;
        let prev = self.s.prev.replace(c).map(|p| p as f32);
        if self.cfg.tipo == TrigKind::Runt {
            return self.runt(x, prev, pos);
        }
        let (mut up, mut down) = (None, None);
        // interpolated position where it crossed the level
        let cross = |p: Option<f32>| match p {
            Some(p) if p != x => pos - 1.0 + (((self.level - p) / (x - p)) as f64).clamp(0.0, 1.0),
            _ => pos,
        };
        if x <= self.level - self.hyst {
            self.s.up_armed = true;
        } else if x >= self.level && self.s.up_armed {
            self.s.up_armed = false;
            up = Some(cross(prev));
        }
        if x >= self.level + self.hyst {
            self.s.down_armed = true;
        } else if x <= self.level && self.s.down_armed {
            self.s.down_armed = false;
            down = Some(cross(prev));
        }
        match self.cfg.tipo {
            TrigKind::Borda => match self.cfg.borda {
                Slope::Subida => up,
                Slope::Descida => down,
                Slope::Ambas => up.or(down),
            },
            TrigKind::Pulso => {
                // fires at the end of the pulse
                let (start, end) = if self.cfg.polaridade == Polarity::Positiva { (self.s.last_up, down) } else { (self.s.last_down, up) };
                self.s.last_up = up.or(self.s.last_up);
                self.s.last_down = down.or(self.s.last_down);
                let (a, b) = (start?, end?);
                self.in_time((b - a) / self.fs).then_some(b)
            }
            TrigKind::Timeout => {
                let edge = up.or(down);
                if edge.is_some() {
                    let wanted = match self.cfg.borda {
                        Slope::Subida => up,
                        Slope::Descida => down,
                        Slope::Ambas => edge,
                    };
                    self.s.last_edge = wanted;
                }
                let e = self.s.last_edge?;
                let due = e + self.cfg.tempo_min * self.fs;
                (pos >= due).then(|| {
                    self.s.last_edge = None;
                    due
                })
            }
            TrigKind::Runt => None,
        }
    }

    fn in_time(&self, t: f64) -> bool {
        match self.cfg.condicao {
            When::Maior => t > self.cfg.tempo_min,
            When::Menor => t < self.cfg.tempo_min,
            When::Entre => t >= self.cfg.tempo_min && t <= self.cfg.tempo_max,
        }
    }

    /// Pulse that crosses the first level and returns without reaching the second.
    fn runt(&mut self, x: f32, prev: Option<f32>, pos: f64) -> Option<f64> {
        // in negative polarity, sees the signal upside down
        let (x, prev, first, second) = if self.cfg.polaridade == Polarity::Positiva {
            (x, prev, self.low, self.level)
        } else {
            (255.0 - x, prev.map(|p| 255.0 - p), 255.0 - self.level, 255.0 - self.low)
        };
        if x >= second {
            self.s.runt = None;
            self.s.runt_armed = false;
        } else if x <= first - self.hyst {
            self.s.runt_armed = true;
            if self.s.runt.take().is_some() {
                let p = prev.unwrap_or(x);
                let f = if p != x { ((first - p) / (x - p)).clamp(0.0, 1.0) } else { 1.0 };
                return Some(pos - 1.0 + f as f64);
            }
        } else if x >= first + self.hyst && self.s.runt_armed && self.s.runt.is_none() {
            self.s.runt = Some(pos);
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// zero = 128, 10 mV per code.
    fn scan(cfg: &Trigger, k: f64, volts: &[f64]) -> Vec<f64> {
        let data: Vec<u8> = volts.iter().flat_map(|v| [(128.0 + v / k).round() as u8, 77]).collect();
        let mut s = Scanner::new(cfg, 1e6, 128.0, k);
        let (mut at, mut out) = (0, vec![]);
        // in pieces, as it arrives from the device
        while at < volts.len() {
            let end = (at + 7).min(volts.len());
            let (n, hit) = s.feed(&data[2 * at..2 * end], 0, at as u64);
            at += n;
            out.extend(hit);
        }
        out
    }
    fn steps(parts: &[(usize, f64)]) -> Vec<f64> {
        parts.iter().flat_map(|(n, v)| std::iter::repeat_n(*v, *n)).collect()
    }

    #[test]
    fn edge_position_is_interpolated() {
        let t = Trigger { nivel: 0.5, ..Default::default() };
        let v = steps(&[(50, 0.0), (50, 1.0), (50, 0.0), (50, 1.0)]);
        let h = scan(&t, 0.01, &v);
        assert_eq!(h.len(), 2);
        assert!((h[0] - 49.5).abs() < 1e-3 && (h[1] - 149.5).abs() < 1e-3);
        let d = Trigger { borda: Slope::Descida, ..t.clone() };
        assert!((scan(&d, 0.01, &v)[0] - 99.5).abs() < 1e-3);
        assert_eq!(scan(&Trigger { borda: Slope::Ambas, ..t }, 0.01, &v).len(), 3);
    }

    #[test]
    fn inverted_channel_triggers_on_the_visible_edge() {
        // negative k: the shown voltage rises when the code falls
        let t = Trigger { nivel: 0.5, ..Default::default() };
        let v = steps(&[(50, 0.0), (50, 1.0), (50, 0.0)]);
        let h = scan(&t, -0.01, &v);
        assert_eq!(h.len(), 1);
        assert!((h[0] - 49.5).abs() < 0.02);
    }

    #[test]
    fn noise_around_the_level_does_not_trigger() {
        let t = Trigger { nivel: 0.5, ..Default::default() };
        let v: Vec<f64> = (0..5000).map(|i| 0.5 + if i % 3 == 0 { 0.01 } else { -0.01 }).collect();
        assert!(scan(&t, 0.01, &v).is_empty());
    }

    #[test]
    fn pulse_width() {
        let base = Trigger { tipo: TrigKind::Pulso, nivel: 0.5, tempo_min: 20e-6, ..Default::default() };
        let v = steps(&[(50, 0.0), (10, 1.0), (50, 0.0), (30, 1.0), (50, 0.0)]);
        let long = scan(&base, 0.01, &v);
        assert_eq!(long.len(), 1);
        assert!((long[0] - 139.5).abs() < 1e-3);
        let short = scan(&Trigger { condicao: When::Menor, ..base.clone() }, 0.01, &v);
        assert!((short[0] - 59.5).abs() < 1e-3 && short.len() == 1);
        let neg = Trigger { polaridade: Polarity::Negativa, tempo_min: 40e-6, tempo_max: 60e-6, condicao: When::Entre, ..base };
        assert_eq!(scan(&neg, 0.01, &v).len(), 1);
    }

    #[test]
    fn runt() {
        let t = Trigger { tipo: TrigKind::Runt, nivel: 0.8, nivel_baixo: 0.2, ..Default::default() };
        let v = steps(&[(20, 0.0), (10, 1.0), (20, 0.0), (10, 0.5), (20, 0.0), (10, 1.0), (20, 0.0)]);
        let h = scan(&t, 0.01, &v);
        assert_eq!(h.len(), 1);
        assert!(h[0] > 59.0 && h[0] < 60.0);
        let n = Trigger { polaridade: Polarity::Negativa, ..t };
        let v = steps(&[(20, 1.0), (10, 0.0), (20, 1.0), (10, 0.5), (20, 1.0)]);
        assert_eq!(scan(&n, 0.01, &v).len(), 1);
    }

    #[test]
    fn timeout() {
        let t = Trigger { tipo: TrigKind::Timeout, borda: Slope::Subida, nivel: 0.5, tempo_min: 40e-6, ..Default::default() };
        let v = steps(&[(20, 0.0), (10, 1.0), (10, 0.0), (10, 1.0), (10, 0.0), (100, 1.0)]);
        let h = scan(&t, 0.01, &v);
        assert_eq!(h.len(), 1);
        assert!((h[0] - 99.5).abs() < 1e-3);
    }

    #[test]
    fn level_out_of_range() {
        assert!(!Scanner::new(&Trigger { nivel: 9.0, ..Default::default() }, 1e6, 128.0, 0.01).reachable());
        assert!(Scanner::new(&Trigger { nivel: 1.0, ..Default::default() }, 1e6, 128.0, 0.01).reachable());
    }
}
