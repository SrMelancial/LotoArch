//! Spectrum (FFT): windows, averages, max hold, peaks, harmonics and the curve to draw.

use rustfft::{num_complex::Complex, FftPlanner};
use serde::{Deserialize, Serialize};
use std::f64::consts::PI;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Window {
    Retangular,
    Hann,
    Blackman,
    Flattop,
}

impl Window {
    pub const ALL: [Window; 4] = [Window::Hann, Window::Flattop, Window::Blackman, Window::Retangular];
    pub fn name(self) -> &'static str {
        match self {
            Window::Retangular => "retangular",
            Window::Hann => "hann",
            Window::Blackman => "blackman",
            Window::Flattop => "flattop",
        }
    }
    fn coef(self, i: usize, n: usize) -> f64 {
        let a: &[f64] = match self {
            Window::Retangular => &[1.0],
            Window::Hann => &[0.5, 0.5],
            // 4-term Blackman-Harris
            Window::Blackman => &[0.35875, 0.48829, 0.14128, 0.01168],
            Window::Flattop => &[0.21557895, 0.41663158, 0.277263158, 0.083578947, 0.006947368],
        };
        let p = 2.0 * PI * i as f64 / n as f64;
        a.iter().enumerate().map(|(k, c)| if k % 2 == 0 { c * (k as f64 * p).cos() } else { -c * (k as f64 * p).cos() }).sum()
    }
    /// Half width of the main lobe, in bins.
    fn lobe(self) -> usize {
        match self {
            Window::Retangular => 1,
            Window::Hann => 2,
            Window::Blackman => 4,
            Window::Flattop => 5,
        }
    }
    /// How far the highest bin may fall below the true amplitude (frequency between two bins).
    fn scallop(self) -> f64 {
        match self {
            Window::Retangular => 1.571,
            Window::Hann => 1.179,
            Window::Blackman => 1.100,
            Window::Flattop => 1.002,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Spectrum {
    /// Hz between bins.
    pub df: f64,
    /// RMS amplitude of each bin, in volts.
    pub rms: Vec<f64>,
    pub window: Window,
    /// Equivalent noise width of the window, in bins.
    enbw: f64,
    /// Segments added when the signal is longer than one FFT.
    pub segments: usize,
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq)]
pub struct Peak {
    pub frequencia: f64,
    pub vrms: f64,
    pub dbv: f64,
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq)]
pub struct Harmonic {
    pub n: usize,
    pub frequencia: f64,
    pub vrms: f64,
    pub dbv: f64,
    /// Relative to the fundamental.
    pub dbc: f64,
}

pub fn dbv(v: f64) -> f64 {
    20.0 * v.max(1e-9).log10()
}

pub const MAX_POINTS: usize = 1 << 20;
const MAX_SEGMENTS: usize = 8;
/// Harmonics counted in the distortion.
pub const HARMONICS: usize = 10;

/// `None` with fewer than 16 samples. Span longer than `MAX_POINTS`: average of up to 8 pieces spread over it.
pub fn spectrum(x: &[f64], fs: f64, window: Window) -> Option<Spectrum> {
    let n = x.len().min(MAX_POINTS);
    if n < 16 {
        return None;
    }
    let segments = (x.len() / n).min(MAX_SEGMENTS);
    let w: Vec<f64> = (0..n).map(|i| window.coef(i, n)).collect();
    let (sum, sq) = w.iter().fold((0.0, 0.0), |(a, b), v| (a + v, b + v * v));
    // No zero padding: the bins are those of the real span.
    let fft = FftPlanner::new().plan_fft_forward(n);
    let mut pow = vec![0.0; n / 2];
    let mut dc = 0.0;
    for s in 0..segments {
        let from = if segments > 1 { s * (x.len() - n) / (segments - 1) } else { 0 };
        let x = &x[from..from + n];
        let mean = x.iter().sum::<f64>() / n as f64;
        dc += mean / segments as f64;
        let mut b: Vec<Complex<f64>> = x.iter().zip(&w).map(|(v, w)| Complex::new((v - mean) * w, 0.0)).collect();
        fft.process(&mut b);
        for (p, c) in pow.iter_mut().zip(&b) {
            *p += c.norm_sqr() * 2.0 / (sum * sum) / segments as f64;
        }
    }
    let mut rms: Vec<f64> = pow.into_iter().map(f64::sqrt).collect();
    // The mean was removed before the window; it comes back as the 0 Hz bin.
    rms[0] = dc.abs();
    Some(Spectrum { df: fs / n as f64, rms, window, enbw: n as f64 * sq / (sum * sum), segments })
}

impl Spectrum {
    /// Bins in the band, without the 0 Hz one.
    fn bins(&self, lo: f64, hi: f64) -> std::ops::Range<usize> {
        let a = ((lo / self.df).ceil().max(1.0) as usize).min(self.rms.len());
        let b = (hi / self.df).floor().clamp(0.0, self.rms.len() as f64) as usize + 1;
        a..b.clamp(a, self.rms.len())
    }

    /// Amplitude of the tone around bin `i`: adds the lobe energy, because a tone between two bins is split.
    fn tone(&self, i: usize) -> f64 {
        let l = self.window.lobe();
        let m = &self.rms;
        let e: f64 = m[i.saturating_sub(l).max(1)..(i + l + 1).min(m.len())].iter().map(|v| v * v).sum();
        (e / self.enbw).sqrt().clamp(m[i], m[i] * self.window.scallop())
    }

    fn peak(&self, i: usize) -> Peak {
        let m = &self.rms;
        // parabola in dB through the three bins of the peak
        let (a, b, c) = (dbv(m[i - 1]), dbv(m[i]), dbv(*m.get(i + 1).unwrap_or(&m[i])));
        let den = a - 2.0 * b + c;
        let d = if i > 1 && den.abs() > 1e-12 { (0.5 * (a - c) / den).clamp(-0.5, 0.5) } else { 0.0 };
        let v = self.tone(i);
        Peak { frequencia: (i as f64 + d) * self.df, vrms: v, dbv: dbv(v) }
    }

    /// The `count` largest peaks in the band (without 0 Hz), from largest to smallest.
    pub fn peaks(&self, count: usize, lo: f64, hi: f64) -> Vec<Peak> {
        let l = self.window.lobe();
        let m = &self.rms;
        let floor = {
            let mut s: Vec<f64> = m.iter().skip(1).copied().collect();
            let k = s.len() / 2;
            s.select_nth_unstable_by(k, f64::total_cmp);
            s[k]
        };
        let r = self.bins(lo, hi);
        let mut out: Vec<(usize, f64)> = (r.start.max(l + 1)..r.end.min(m.len().saturating_sub(1)))
            .filter(|&i| m[i] > 4.0 * floor && m[i] >= m[i - 1] && m[i] > m[i + 1])
            .filter(|&i| m[i.saturating_sub(l).max(1)..(i + l + 1).min(m.len())].iter().all(|v| *v <= m[i]))
            .map(|i| (i, m[i]))
            .collect();
        out.sort_by(|a, b| b.1.total_cmp(&a.1));
        out.truncate(count);
        out.into_iter().map(|(i, _)| self.peak(i)).collect()
    }

    /// Fundamental (largest peak) and harmonics up to the 10th. Empty if there is no peak; `Err` if the bins do not separate them.
    pub fn harmonics(&self) -> Result<Vec<Harmonic>, ()> {
        let Some(f) = self.peaks(1, 0.0, f64::INFINITY).first().copied() else { return Ok(vec![]) };
        let l = self.window.lobe();
        if f.frequencia / self.df < (2 * l + 1) as f64 {
            return Err(());
        }
        let mut out = vec![Harmonic { n: 1, frequencia: f.frequencia, vrms: f.vrms, dbv: f.dbv, dbc: 0.0 }];
        for n in 2..=HARMONICS {
            let k = f.frequencia * n as f64 / self.df;
            // the fundamental error grows with the order, but never reaches the neighboring harmonic
            let w = 1 + (n / 4).min(l);
            let c = k.round() as usize;
            if c + w + l >= self.rms.len() {
                break;
            }
            let i = (c - w..=c + w).max_by(|a, b| self.rms[*a].total_cmp(&self.rms[*b])).unwrap_or(c);
            let v = self.tone(i);
            out.push(Harmonic { n, frequencia: i as f64 * self.df, vrms: v, dbv: dbv(v), dbc: dbv(v) - f.dbv });
        }
        Ok(out)
    }

    /// Total harmonic distortion, in % of the fundamental. `None` without at least the 2nd harmonic in band.
    pub fn thd(h: &[Harmonic]) -> Option<f64> {
        (h.len() > 1).then(|| 100.0 * h[1..].iter().map(|h| h.vrms * h.vrms).sum::<f64>().sqrt() / h[0].vrms)
    }

    /// Curve of up to `cols` columns between `lo` and `hi`: the highest bin in each one, so no peak disappears.
    /// Goes one bin beyond each side, so the line reaches the edges.
    pub fn curve(&self, lo: f64, hi: f64, log: bool, cols: usize) -> Vec<[f64; 2]> {
        let r = self.bins(lo, hi);
        let r = r.start.saturating_sub(1).max(1)..(r.end + 1).min(self.rms.len());
        let (a, b) = (r.start as f64, r.end as f64);
        let col = |i: usize| {
            let k = if log { (i as f64 / a).ln() / (b / a).ln() } else { (i as f64 - a) / (b - a) };
            (k * cols as f64) as usize
        };
        let mut out: Vec<[f64; 2]> = vec![];
        let mut cur: Option<(usize, usize)> = None;
        for i in r {
            match &mut cur {
                Some((c, best)) if *c == col(i) => {
                    if self.rms[i] > self.rms[*best] {
                        *best = i;
                    }
                }
                _ => {
                    out.extend(cur.map(|(_, i)| [i as f64 * self.df, dbv(self.rms[i])]));
                    cur = Some((col(i), i));
                }
            }
        }
        out.extend(cur.map(|(_, i)| [i as f64 * self.df, dbv(self.rms[i])]));
        out
    }
}

/// Power average and max of several spectra of the same size and window.
#[derive(Clone, Debug)]
pub struct Average {
    pub mean: Spectrum,
    pub max: Spectrum,
    pub count: usize,
}

impl Average {
    pub fn new(s: Spectrum) -> Average {
        Average { max: s.clone(), mean: s, count: 1 }
    }
    pub fn fits(&self, s: &Spectrum) -> bool {
        self.mean.rms.len() == s.rms.len() && self.mean.df == s.df && self.mean.window == s.window
    }
    /// Plain average up to `weight` spectra; then exponential with that weight.
    pub fn add(&mut self, s: &Spectrum, weight: usize) {
        self.count = (self.count + 1).min(weight.max(1));
        let k = 1.0 / self.count as f64;
        for ((m, x), v) in self.mean.rms.iter_mut().zip(&mut self.max.rms).zip(&s.rms) {
            *m = (*m * *m * (1.0 - k) + v * v * k).sqrt();
            *x = x.max(*v);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const ALL: f64 = f64::INFINITY;
    fn tone(n: usize, fs: f64, parts: &[(f64, f64)]) -> Vec<f64> {
        (0..n).map(|i| i as f64 / fs).map(|t| 0.5 + parts.iter().map(|(f, a)| a * (2.0 * PI * f * t).sin()).sum::<f64>()).collect()
    }

    #[test]
    fn two_tones_between_bins() {
        // 20 Hz bins; 10 010 sits right between two, the worst case for amplitude
        for f in [10_000.0, 10_003.0, 10_010.0] {
            let x = tone(50_000, 1e6, &[(f, 1.0), (30_500.0, 0.1)]);
            for w in Window::ALL {
                let s = spectrum(&x, 1e6, w).unwrap();
                let p = s.peaks(2, 0.0, ALL);
                // the flat top of flattop locates frequency worse; rectangular leaks and fools the parabola
                let tol = if matches!(w, Window::Flattop | Window::Retangular) { 11.0 } else { 2.0 };
                assert!((p[0].frequencia - f).abs() < tol, "{w:?} {f} {p:?}");
                assert!((p[0].dbv - dbv(0.5f64.sqrt())).abs() < if w == Window::Retangular { 0.7 } else { 0.1 }, "{w:?} {f} {p:?}");
                assert!((s.rms[0] - 0.5).abs() < 0.01);
                if w != Window::Retangular {
                    assert!((p[1].vrms - 0.0707).abs() < 0.003, "{w:?} {p:?}");
                    // only the requested band
                    assert!((s.peaks(5, 20e3, 40e3)[0].frequencia - 30_500.0).abs() < tol);
                }
            }
        }
    }

    #[test]
    fn distortion() {
        let x = tone(100_000, 1e6, &[(1003.0, 1.0), (2006.0, 0.03), (3009.0, 0.04)]);
        let h = spectrum(&x, 1e6, Window::Hann).unwrap().harmonics().unwrap();
        assert_eq!(h.len(), 10);
        assert!((Spectrum::thd(&h).unwrap() - 5.0).abs() < 0.1, "{h:?}");
        assert!((h[2].dbc + 27.96).abs() < 0.2, "{h:?}");
        // square wave: 48.3 % over the whole series; up to the 10th, sqrt(1/9 + 1/25 + 1/49 + 1/81) = 42.9 %
        let x: Vec<f64> = (0..100_000).map(|i| if (i / 500) % 2 == 0 { 1.0 } else { 0.0 }).collect();
        let h = spectrum(&x, 1e6, Window::Hann).unwrap().harmonics().unwrap();
        assert!((Spectrum::thd(&h).unwrap() - 42.9).abs() < 0.3, "{h:?}");
        // three cycles: the bins do not separate the harmonics
        assert!(spectrum(&tone(3000, 1e6, &[(1000.0, 1.0)]), 1e6, Window::Hann).unwrap().harmonics().is_err());
    }

    #[test]
    fn curve_keeps_every_peak() {
        let s = spectrum(&tone(100_000, 1e6, &[(123_450.0, 1.0)]), 1e6, Window::Hann).unwrap();
        for log in [false, true] {
            let c = s.curve(10.0, 5e5, log, 300);
            assert!(c.len() <= 301 && c.windows(2).all(|w| w[0][0] < w[1][0]));
            let m = c.iter().max_by(|a, b| a[1].total_cmp(&b[1])).unwrap();
            assert!((m[0] - 123_450.0).abs() < 11.0 && m[1] > -3.2, "{m:?}");
        }
        // zoomed beyond the bins: returns the ones there are, with one extra on each side
        let c = s.curve(123_400.0, 123_500.0, false, 1000);
        assert!(c.len() >= 11 && c[0][0] <= 123_400.0 && c[c.len() - 1][0] >= 123_500.0);
        assert!(s.curve(9e9, 1e10, true, 10).len() <= 1);
    }

    #[test]
    fn average_and_max_hold() {
        let s = |a: f64| spectrum(&tone(10_000, 1e6, &[(10_000.0, a)]), 1e6, Window::Hann).unwrap();
        let mut m = Average::new(s(1.0));
        for a in [2.0, 3.0, 1.0] {
            m.add(&s(a), 100);
        }
        // average power: (1 + 4 + 9 + 1) / 4
        let v = |s: &Spectrum| s.peaks(1, 0.0, ALL)[0].vrms * 2f64.sqrt();
        assert!((v(&m.mean) - 3.75f64.sqrt()).abs() < 0.01 && (v(&m.max) - 3.0).abs() < 0.01 && m.count == 4);
    }

    #[test]
    fn long_signals_use_all_of_it() {
        // the second tone only exists at the end of the span
        let n = 3 * MAX_POINTS;
        let x: Vec<f64> = (0..n).map(|i| (2.0 * PI * 0.01 * i as f64).sin() + if i > 2 * n / 3 { (2.0 * PI * 0.2 * i as f64).sin() } else { 0.0 }).collect();
        let s = spectrum(&x, 1.0, Window::Hann).unwrap();
        assert!(s.segments == 3 && s.peaks(2, 0.0, ALL).len() == 2);
    }

    #[test]
    fn flat_and_short_signals() {
        assert!(spectrum(&[1.0; 8], 1e6, Window::Hann).is_none());
        let s = spectrum(&[1.0; 1000], 1e6, Window::Hann).unwrap();
        assert!(s.peaks(5, 0.0, ALL).is_empty() && s.harmonics().unwrap().is_empty());
    }
}
