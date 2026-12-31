//! UART, I2C and SPI decoding from the digitized edges.

use crate::{tr, trf};
use serde::Serialize;

/// Digital signal: initial level and instants (in seconds) where it changes.
#[derive(Clone, Debug)]
pub struct Digital {
    pub first: bool,
    pub edges: Vec<f64>,
    pub start: f64,
    pub end: f64,
}

impl Digital {
    /// With `hyst` volts of hysteresis on each side of the level. Edges are interpolated.
    pub fn from_volts(x: &[f64], fs: f64, t0: f64, level: f64, hyst: f64) -> Digital {
        let mut st = x.iter().find_map(|v| if *v > level + hyst { Some(true) } else if *v < level - hyst { Some(false) } else { None }).unwrap_or(false);
        let first = st;
        let mut edges = vec![];
        // last crossing of the level, which is where the edge is
        let mut cross = t0;
        for i in 1..x.len() {
            let (a, b) = (x[i - 1], x[i]);
            if (a - level) * (b - level) <= 0.0 && a != b {
                cross = t0 + (i as f64 - 1.0 + (level - a) / (b - a)) / fs;
            }
            if (!st && b > level + hyst) || (st && b < level - hyst) {
                st = !st;
                edges.push(cross);
            }
        }
        Digital { first, edges, start: t0, end: t0 + x.len() as f64 / fs }
    }
    pub fn at(&self, t: f64) -> bool {
        self.first ^ (self.edges.partition_point(|e| *e <= t) % 2 == 1)
    }
    /// (instant, rising?)
    pub fn iter(&self) -> impl Iterator<Item = (f64, bool)> + '_ {
        self.edges.iter().enumerate().map(|(i, t)| (*t, self.first ^ (i % 2 == 0)))
    }
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Frame {
    /// Start and end, in seconds from the trigger.
    pub t: f64,
    pub fim: f64,
    /// "dado" (data), "endereco" (address), "inicio" (start), "reinicio" (restart), "parada" (stop)
    pub tipo: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub valor: Option<u32>,
    /// How to show it: "0x41 'A'", "0x50 W".
    pub texto: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ack: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub erro: Option<String>,
}

fn show(v: u32, bits: u32) -> String {
    let w = bits.div_ceil(4) as usize;
    let c = char::from_u32(v).filter(|c| bits <= 8 && c.is_ascii_graphic());
    match c {
        Some(c) => format!("0x{v:0w$X} '{c}'"),
        None => format!("0x{v:0w$X}"),
    }
}
fn data(t: f64, fim: f64, v: u32, bits: u32) -> Frame {
    Frame { t, fim, tipo: "dado".into(), valor: Some(v), texto: show(v, bits), ack: None, erro: None }
}
fn mark(t: f64, tipo: &str) -> Frame {
    Frame { t, fim: t, tipo: tipo.into(), valor: None, texto: match tipo {
        "inicio" => tr!("inicio", "start"),
        "reinicio" => tr!("reinicio", "restart"),
        _ => tr!("parada", "stop"),
    }.into(), ack: None, erro: None }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Parity {
    None,
    Even,
    Odd,
}

#[derive(Clone, Debug)]
pub struct Uart {
    pub baud: f64,
    pub bits: u32,
    pub parity: Parity,
    pub stop: f64,
    /// Idle at low level (RS-232 on the line).
    pub inverted: bool,
}

/// Usual rates, for guessing.
pub const BAUDS: [f64; 16] = [300.0, 1200.0, 2400.0, 4800.0, 9600.0, 14400.0, 19200.0, 28800.0, 38400.0, 57600.0, 74880.0, 115200.0, 230400.0, 460800.0, 921600.0, 1e6];

/// Rate from the narrowest pulse width; rounds to a usual one if within 4 %.
pub fn guess_baud(d: &Digital) -> Option<f64> {
    let mut w: Vec<f64> = d.edges.windows(2).map(|e| e[1] - e[0]).collect();
    if w.len() < 4 {
        return None;
    }
    w.sort_by(f64::total_cmp);
    // average of the single-bit pulses
    let min = w[w.len() / 50];
    let ones: Vec<f64> = w.iter().copied().filter(|x| *x > 0.7 * min && *x < 1.4 * min).collect();
    let b = ones.len() as f64 / ones.iter().sum::<f64>();
    Some(BAUDS.into_iter().find(|x| (b / x - 1.0).abs() < 0.04).unwrap_or(b))
}

/// The screen starts in the middle of a transmission: there is no frame of idle before the first edge.
pub fn uart_cut(d: &Digital, u: &Uart) -> bool {
    d.edges.first().is_some_and(|t| t - d.start < (1.0 + u.bits as f64 + u.stop) / u.baud)
}

/// With the screen starting mid-byte, back-to-back bytes can be read in several ways. Tries the
/// first possible starts and keeps the one with fewest errors; on a tie, the one with most readable text.
pub fn uart(d: &Digital, u: &Uart) -> Vec<Frame> {
    if !uart_cut(d, u) {
        return uart_from(d, u, d.start);
    }
    let reach = d.start + 3.0 * (1.0 + u.bits as f64 + u.stop) / u.baud;
    let score = |f: &[Frame]| {
        let odd = |v: u32| !(0x20..0x7F).contains(&v) && ![9, 10, 13].contains(&v);
        (f.iter().filter(|f| f.erro.is_some()).count(), f.iter().filter(|f| f.valor.is_some_and(odd)).count())
    };
    let starts = d.iter().filter(|(t, up)| *up == u.inverted && *t < reach).map(|x| x.0);
    starts.map(|t| uart_from(d, u, t)).min_by_key(|f| score(f)).unwrap_or_default()
}

fn uart_from(d: &Digital, u: &Uart, from: f64) -> Vec<Frame> {
    let tb = 1.0 / u.baud;
    let nbits = u.bits as f64 + if u.parity == Parity::None { 0.0 } else { 1.0 };
    let len = (1.0 + nbits + u.stop) * tb;
    let lvl = |t: f64| d.at(t) ^ u.inverted;
    let mut out = vec![];
    let mut free = from;
    for (t, up) in d.iter() {
        // start: from idle downwards
        if (up ^ u.inverted) || t < free {
            continue;
        }
        // frame cut by the end of the screen: no way to know
        if t + (1.0 + nbits + 0.6) * tb > d.end {
            break;
        }
        // Only counts as a start with idle before it; at the beginning of the screen that is unknown.
        if lvl(t + 0.5 * tb) {
            continue;
        }
        let bit = |k: f64| lvl(t + (k + 0.5) * tb);
        let v = (0..u.bits).fold(0u32, |v, i| v | (bit(1.0 + i as f64) as u32) << i);
        let mut f = data(t, t + len, v, u.bits);
        if u.parity != Parity::None {
            let odd = (v.count_ones() + bit(1.0 + u.bits as f64) as u32) % 2 == 1;
            if odd != (u.parity == Parity::Odd) {
                f.erro = Some(tr!("paridade", "parity").into());
            }
        }
        if !bit(1.0 + nbits) {
            f.erro = Some(tr!("sem bit de parada (confira a taxa)", "missing stop bit (check the rate)").into());
        }
        free = t + (1.0 + nbits + 0.5) * tb;
        out.push(f);
    }
    out
}

pub fn i2c(scl: &Digital, sda: &Digital) -> Vec<Frame> {
    // events of both lines in order
    let mut ev: Vec<(f64, bool, bool)> = scl.iter().map(|(t, u)| (t, true, u)).chain(sda.iter().map(|(t, u)| (t, false, u))).collect();
    ev.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out = vec![];
    let mut active = false;
    let mut first = true;
    let (mut v, mut n, mut t0) = (0u32, 0, 0.0);
    for (t, clock, up) in ev {
        if !clock {
            if scl.at(t) {
                if !up {
                    out.push(mark(t, if active { "reinicio" } else { "inicio" }));
                    (active, first) = (true, true);
                } else if active {
                    out.push(mark(t, "parada"));
                    active = false;
                }
                (v, n) = (0, 0);
            }
            continue;
        }
        if !up || !active {
            continue;
        }
        let bit = sda.at(t);
        if n == 0 {
            t0 = t;
        }
        if n < 8 {
            v = v << 1 | bit as u32;
            n += 1;
            continue;
        }
        let mut f = data(t0, t, v, 8);
        f.ack = Some(!bit);
        if first {
            f.tipo = "endereco".into();
            f.valor = Some(v >> 1);
            f.texto = format!("0x{:02X} {}", v >> 1, if v & 1 == 1 { "R" } else { "W" });
        }
        if bit {
            f.texto += " NACK";
        }
        first = false;
        out.push(f);
        (v, n) = (0, 0);
    }
    out
}

#[derive(Clone, Debug)]
pub struct Spi {
    /// Sample the data on the rising clock edge (modes 0 and 3).
    pub rising: bool,
    pub bits: u32,
    pub msb_first: bool,
    /// A clock pause restarts the word (there is no CS with 2 channels).
    pub idle: Option<f64>,
}

pub fn spi(clk: &Digital, dat: &Digital, s: &Spi) -> Vec<Frame> {
    let e: Vec<f64> = clk.iter().filter(|(_, u)| *u == s.rising).map(|(t, _)| t).collect();
    if e.len() < 2 {
        return vec![];
    }
    let mut p: Vec<f64> = e.windows(2).map(|w| w[1] - w[0]).collect();
    p.sort_by(f64::total_cmp);
    let idle = s.idle.unwrap_or(p[p.len() / 4] * 3.0);
    let mut out = vec![];
    let (mut v, mut n, mut t0, mut last) = (0u32, 0, 0.0, f64::NEG_INFINITY);
    for t in e {
        if t - last > idle && n > 0 {
            out.push(Frame { erro: Some(trf!("palavra cortada em {n} bits", "word cut at {n} bits")), ..data(t0, last, v, s.bits) });
            (v, n) = (0, 0);
        }
        if n == 0 {
            t0 = t;
        }
        let b = dat.at(t) as u32;
        v = if s.msb_first { v << 1 | b } else { v | b << n };
        n += 1;
        last = t;
        if n == s.bits {
            out.push(data(t0, t, v, s.bits));
            (v, n) = (0, 0);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Builds a line from (duration in µs, level).
    fn line(parts: &[(f64, bool)]) -> Digital {
        let fs = 4e6;
        let mut x = vec![];
        let mut t = 0.0;
        for (d, l) in parts {
            t += d * 1e-6;
            while (x.len() as f64) < t * fs {
                x.push(if *l { 3.3 } else { 0.0 });
            }
        }
        Digital::from_volts(&x, fs, 0.0, 1.65, 0.3)
    }
    fn uart_line(bytes: &[u8], tb: f64, parity: Parity, idle: bool) -> Digital {
        let mut p = vec![(15.0 * tb, idle)];
        for b in bytes {
            p.push((tb, !idle));
            for i in 0..8 {
                p.push((tb, (b >> i & 1 == 1) == idle));
            }
            if parity != Parity::None {
                let one = (b.count_ones() % 2 == 1) ^ (parity == Parity::Odd);
                p.push((tb, one == idle));
            }
            p.push((tb, idle));
        }
        p.push((3.0 * tb, idle));
        line(&p)
    }

    #[test]
    fn uart_text() {
        let tb = 1e6 / 115200.0;
        let d = uart_line(b"Ola!", tb, Parity::None, true);
        assert_eq!(guess_baud(&d), Some(115200.0));
        let u = Uart { baud: 115200.0, bits: 8, parity: Parity::None, stop: 1.0, inverted: false };
        let f = uart(&d, &u);
        assert_eq!(f.iter().map(|f| f.valor.unwrap() as u8).collect::<Vec<_>>(), b"Ola!");
        assert!(f.iter().all(|f| f.erro.is_none()));
        assert_eq!(f[0].texto, "0x4F 'O'");
        // inverted, with parity
        let d = uart_line(b"Ok", tb, Parity::Even, false);
        let u = Uart { parity: Parity::Even, inverted: true, ..u };
        let f = uart(&d, &u);
        assert!(f.len() == 2 && f.iter().all(|f| f.erro.is_none()), "{f:?}");
        assert!(uart(&d, &Uart { parity: Parity::Odd, ..u }).iter().all(|f| f.erro.as_deref() == Some("paridade")));
    }

    #[test]
    fn uart_starting_in_the_middle() {
        let tb = 1e6 / 115200.0;
        let mut d = uart_line(b"LotoArch", tb, Parity::None, true);
        // cuts the screen at every point within the first two bytes
        for k in 0..20 {
            d.start = (15.0 + k as f64 + 0.4) * tb * 1e-6;
            let mut c = d.clone();
            c.first = d.at(d.start);
            c.edges.retain(|t| *t > d.start);
            let u = Uart { baud: 115200.0, bits: 8, parity: Parity::None, stop: 1.0, inverted: false };
            let t: String = uart(&c, &u).iter().map(|f| f.valor.unwrap() as u8 as char).collect();
            assert!(t.ends_with("oArch"), "corte {k}: {t:?}");
        }
    }

    #[test]
    fn i2c_write() {
        // each bit: SDA changes 2 µs after SCL falls
        let (mut c, mut d) = (vec![(10.0, true)], vec![(8.0, true), (6.5, false)]);
        c.push((2.5, true));
        let mut byte = |v: u8, ack: bool| {
            for i in (0..8).rev().map(|i| v >> i & 1 == 1).chain([!ack]) {
                c.extend([(5.0, false), (5.0, true)]);
                d.push((10.0, i));
            }
        };
        byte(0x50 << 1, true);
        byte(0xA5, false);
        c.extend([(5.0, false), (15.0, true)]);
        d.extend([(10.0, false), (10.0, true)]);
        let f = i2c(&line(&c), &line(&d));
        let t: Vec<&str> = f.iter().map(|f| f.texto.as_str()).collect();
        assert_eq!(t, ["inicio", "0x50 W", "0xA5 NACK", "parada"]);
        assert_eq!((f[1].ack, f[2].ack), (Some(true), Some(false)));
    }

    #[test]
    fn spi_words() {
        let (mut c, mut d) = (vec![(10.0, false)], vec![(10.0, false)]);
        for w in [0x9Fu8, 0x01] {
            for i in (0..8).rev() {
                c.extend([(1.0, false), (1.0, true)]);
                d.push((2.0, w >> i & 1 == 1));
            }
            c.push((20.0, false));
            d.push((20.0, false));
        }
        let s = Spi { rising: true, bits: 8, msb_first: true, idle: None };
        let f = spi(&line(&c), &line(&d), &s);
        assert_eq!(f.iter().map(|f| f.valor.unwrap()).collect::<Vec<_>>(), [0x9F, 1]);
        // 12-bit word where there are only 8: warn
        assert!(spi(&line(&c), &line(&d), &Spi { bits: 12, ..s })[0].erro.is_some());
    }

    #[test]
    fn idle_line_decodes_nothing() {
        let d = line(&[(1000.0, true)]);
        assert_eq!(guess_baud(&d), None);
        assert!(uart(&d, &Uart { baud: 9600.0, bits: 8, parity: Parity::None, stop: 1.0, inverted: false }).is_empty());
        assert!(i2c(&d, &d).is_empty());
    }
}
