//! OSC482F protocol: commands, rates, ranges and factory calibration.
//! Source of each value: `docs/protocol-osc482.md`. Only commands seen in the official program
//! go in here: an unknown command could write to the calibration memory.

use serde::{Deserialize, Serialize};

pub const VID: u16 = 0x8102;
pub const PID: u16 = 0x8102;
/// Endpoint (interrupt IN) the samples come out of.
pub const EP_DATA: u8 = 0x82;
/// Contiguous samples per channel in each 48 MS/s burst.
pub const BURST_SAMPLES: usize = 2048;

/// Control command: `bRequest` and `wValue`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cmd(pub u8, pub u16);

impl Cmd {
    pub const START: Cmd = Cmd(0x33, 0);
    pub const STOP: Cmd = Cmd(0x34, 0);
    /// Channel B as oscilloscope (send both, in this order).
    pub const B_SCOPE: [Cmd; 2] = [Cmd(0x84, 0), Cmd(0x81, 0)];
    /// Channel B as 4-input logic analyzer (both, in this order).
    pub const B_LOGIC: [Cmd; 2] = [Cmd(0x84, 0), Cmd(0x82, 0)];
    pub fn calib(addr: u8) -> Cmd {
        Cmd(0x90, addr as u16)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Rate {
    #[serde(rename = "48M")]
    M48,
    #[serde(rename = "4M")]
    M4,
    #[serde(rename = "2.4M")]
    M2_4,
    #[serde(rename = "500k")]
    K500,
}

impl Rate {
    pub const ALL: [Rate; 4] = [Rate::M48, Rate::M4, Rate::M2_4, Rate::K500];
    pub fn hz(self) -> f64 {
        match self {
            Rate::M48 => 48e6,
            Rate::M4 => 4e6,
            Rate::M2_4 => 2.4e6,
            Rate::K500 => 5e5,
        }
    }
    /// Codes 0x01 (2.4 MS/s) and 0x11 (240 kS/s) lose samples every 1 MiB: do not use.
    pub fn cmd(self) -> Cmd {
        Cmd(0x94, match self {
            Rate::M48 => 0x10,
            Rate::M4 => 0x06,
            Rate::M2_4 => 0x05,
            Rate::K500 => 0x07,
        })
    }
    pub fn name(self) -> &'static str {
        match self {
            Rate::M48 => "48M",
            Rate::M4 => "4M",
            Rate::M2_4 => "2.4M",
            Rate::K500 => "500k",
        }
    }
    /// 48 MS/s only comes in bursts.
    pub fn is_burst(self) -> bool {
        self == Rate::M48
    }
}

/// Device input range (at the input, without the probe factor).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Range {
    #[serde(rename = "100mV")]
    Mv100,
    #[serde(rename = "250mV")]
    Mv250,
    #[serde(rename = "500mV")]
    Mv500,
    #[serde(rename = "1V")]
    V1,
    #[serde(rename = "2.5V")]
    V2_5,
    #[serde(rename = "5V")]
    V5,
}

impl Range {
    pub const ALL: [Range; 6] = [Range::Mv100, Range::Mv250, Range::Mv500, Range::V1, Range::V2_5, Range::V5];
    /// Half range in volts: the input goes from −v to +v.
    pub fn volts(self) -> f64 {
        match self {
            Range::Mv100 => 0.1,
            Range::Mv250 => 0.25,
            Range::Mv500 => 0.5,
            Range::V1 => 1.0,
            Range::V2_5 => 2.5,
            Range::V5 => 5.0,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Range::Mv100 => "100mV",
            Range::Mv250 => "250mV",
            Range::Mv500 => "500mV",
            Range::V1 => "1V",
            Range::V2_5 => "2.5V",
            Range::V5 => "5V",
        }
    }
    pub fn parse(s: &str) -> Option<Range> {
        let s = s.trim().trim_start_matches('±').replace(' ', "").replace(',', ".").to_lowercase();
        Range::ALL.into_iter().find(|r| r.name().to_lowercase() == s)
    }
    /// Smallest range that holds `v` volts at the input; the largest if none does.
    pub fn for_volts(v: f64) -> Range {
        Range::ALL.into_iter().find(|r| r.volts() >= v * 0.999).unwrap_or(Range::V5)
    }
    pub fn index(self) -> usize {
        Range::ALL.iter().position(|r| *r == self).unwrap_or(5)
    }
    /// `ch`: 0 = A, 1 = B.
    pub fn cmd(self, ch: usize) -> Cmd {
        let v = match (self, ch) {
            (Range::V5, _) => 0x02,
            (Range::V2_5, 0) => 0x06,
            (Range::V2_5, _) => 0x12,
            (Range::V1, _) => 0x00,
            (Range::Mv500, 0) => 0x04,
            (Range::Mv500, _) => 0x10,
            (Range::Mv250, 0) => 0x08,
            (Range::Mv250, _) => 0x20,
            (Range::Mv100, 0) => 0x10,
            (Range::Mv100, _) => 0x40,
        };
        Cmd(if ch == 0 { 0x22 } else { 0x23 }, v)
    }
    fn zero_addr(self, ch: usize) -> u8 {
        let (a, b) = match self {
            Range::V5 => (0x01, 0x02),
            Range::V2_5 => (0x0E, 0x0F),
            Range::V1 => (0x14, 0x15),
            Range::Mv500 => (0x12, 0x13),
            Range::Mv250 => (0x10, 0x11),
            Range::Mv100 => (0xA0, 0xA1),
        };
        if ch == 0 { a } else { b }
    }
    fn gain_addr(self, ch: usize) -> u8 {
        let (a, b) = match self {
            Range::V5 => (0x03, 0x04),
            Range::V2_5 => (0x08, 0x0B),
            Range::V1 => (0x06, 0x07),
            Range::Mv500 => (0x09, 0x0C),
            Range::Mv250 => (0x0A, 0x0D),
            Range::Mv100 => (0x2A, 0x2D),
        };
        if ch == 0 { a } else { b }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Coupling {
    #[serde(rename = "CC", alias = "cc", alias = "DC", alias = "dc")]
    Dc,
    #[serde(rename = "CA", alias = "ca", alias = "AC", alias = "ac")]
    Ac,
}

impl Coupling {
    pub fn cmd(self, ch: usize) -> Cmd {
        let dc = self == Coupling::Dc;
        if ch == 0 { Cmd(0x24, if dc { 8 } else { 0 }) } else { Cmd(0x25, dc as u16) }
    }
    pub fn name(self) -> &'static str {
        if self == Coupling::Dc { crate::tr!("CC", "DC") } else { crate::tr!("CA", "AC") }
    }
}

/// Calibration of one channel on one range: `volts = (code − zero) × k` (at the input, without the probe).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Cal {
    pub zero: f64,
    pub k: f64,
}

/// Factory calibration `[channel][range]`, in the order of `Range::ALL`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FactoryCal(pub [[Cal; 6]; 2]);

impl FactoryCal {
    /// Reads the 24 bytes stored in the device. `read` returns the byte at an address.
    pub fn read<E>(mut read: impl FnMut(u8) -> Result<u8, E>) -> Result<FactoryCal, E> {
        let mut out = [[Cal { zero: 128.0, k: 0.0 }; 6]; 2];
        for (ch, cals) in out.iter_mut().enumerate() {
            let zero_5v = read(Range::V5.zero_addr(ch))?;
            for r in Range::ALL {
                let mut zero = read(r.zero_addr(ch))?;
                // Quirk of the official program: the ±1 V zero of channel B is stored 90 lower.
                if ch == 1 && r == Range::V1 {
                    zero = if zero <= 100 { zero + 90 } else { zero_5v };
                }
                let gain = read(r.gain_addr(ch))?;
                // Erased or unreadable memory: fall back to the theoretical value instead of multiplying by zero or by 2.
                let f = if (64..=250).contains(&gain) { gain as f64 * 2.0 / 255.0 } else { 1.0 };
                let zero = if (90..=170).contains(&zero) { zero as f64 } else { 128.0 };
                cals[r.index()] = Cal { zero, k: 2.0 * r.volts() / 255.0 * f };
            }
        }
        Ok(FactoryCal(out))
    }
}

/// Calibration bytes of the unit used in development (also the basis of the simulated source).
pub fn sample_calib_byte(addr: u8) -> u8 {
    match addr {
        0x01 => 140, 0x02 => 132, 0x03 => 173, 0x04 => 173,
        0x0E => 141, 0x0F => 135, 0x08 => 140, 0x0B => 142,
        0x14 => 141, 0x15 => 42, 0x06 => 150, 0x07 => 151,
        0x12 => 142, 0x13 => 134, 0x09 => 120, 0x0C => 121,
        0x10 => 144, 0x11 => 137, 0x0A => 138, 0x0D => 139,
        0xA0 => 149, 0xA1 => 145, 0x2A => 155, 0x2D => 158,
        _ => 0,
    }
}

/// Waveform of the internal generator.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GenShape {
    Senoidal,
    Triangular,
    Quadrada,
}

/// Official program sequence for the generator (DDS chip with a 48 MHz clock and 28-bit word).
pub fn gen_cmds(shape: GenShape, hz: f64) -> Vec<Cmd> {
    // 11.1848433312 / 2 = 2^28 / 48 MHz
    let w = (hz.clamp(1.0, 13e6) * 11.184_843_331_2 / 2.0) as u64;
    let (lo, hi) = ((w & 0x3FFF) as u16, ((w >> 14) & 0x3FFF) as u16);
    let (c7, sh) = match shape {
        GenShape::Senoidal => (1, 0x60),
        GenShape::Triangular => (1, 0x61),
        GenShape::Quadrada => (0, 0x62),
    };
    vec![
        Cmd(0xC7, c7),
        Cmd(sh, 0),
        Cmd(0x70, lo | 0x4000),
        Cmd(0x71, hi | 0x4000),
        Cmd(0x72, lo | 0x8000),
        Cmd(0x73, hi | 0x8000),
        Cmd(0x74, 0),
    ]
}
pub const GEN_OFF: Cmd = Cmd(0x2C, 0);

#[cfg(test)]
mod tests {
    use super::*;

    fn cal() -> FactoryCal {
        FactoryCal::read(|a| Ok::<u8, ()>(sample_calib_byte(a))).unwrap()
    }

    #[test]
    fn measured_codes_become_the_measured_volts() {
        let c = cal();
        // Measured on the device: 0 to 1 V square wave on channel A.
        let v = |ch: usize, r: Range, code: f64| (code - c.0[ch][r.index()].zero) * c.0[ch][r.index()].k;
        assert!((v(0, Range::V5, 159.0) - 1.011).abs() < 0.002);
        assert!((v(0, Range::V1, 246.0) - 0.969).abs() < 0.002);
        assert_eq!(v(0, Range::V5, 140.0), 0.0);
    }

    #[test]
    fn channel_b_1v_zero_quirk() {
        assert_eq!(cal().0[1][Range::V1.index()].zero, 132.0);
        // high byte: uses the ±5 V zero
        let c = FactoryCal::read(|a| Ok::<u8, ()>(if a == 0x15 { 200 } else { sample_calib_byte(a) })).unwrap();
        assert_eq!(c.0[1][Range::V1.index()].zero, 132.0);
    }

    #[test]
    fn blank_memory_falls_back_to_theory() {
        let c = FactoryCal::read(|_| Ok::<u8, ()>(0xFF)).unwrap();
        assert_eq!(c.0[0][Range::V5.index()], Cal { zero: 128.0, k: 10.0 / 255.0 });
    }

    #[test]
    fn lossy_rate_codes_are_never_used() {
        for r in Rate::ALL {
            assert!(r.cmd().1 != 0x01 && r.cmd().1 != 0x11);
        }
    }

    #[test]
    fn ranges() {
        assert_eq!(Range::for_volts(0.8), Range::V1);
        assert_eq!(Range::for_volts(1.0), Range::V1);
        assert_eq!(Range::for_volts(80.0), Range::V5);
        assert_eq!(Range::parse("±2,5 V"), Some(Range::V2_5));
        assert_eq!(Range::parse("3V"), None);
    }

    #[test]
    fn generator_word() {
        let c = gen_cmds(GenShape::Quadrada, 1000.0);
        // 1000 × 2^28 / 48e6 = 5592
        assert_eq!(c[2], Cmd(0x70, 5592 | 0x4000));
        assert_eq!(c[3], Cmd(0x71, 0x4000));
        assert_eq!(c[1], Cmd(0x62, 0));
    }
}
