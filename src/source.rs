//! Where the samples come from: the device (USB) or a simulated source with the same rules.

use crate::{tr, trf};
use crate::proto::{sample_calib_byte, Cmd, Coupling, FactoryCal, Range, Rate, BURST_SAMPLES, EP_DATA, PID, VID};
use nusb::transfer::{Buffer, ControlIn, ControlType, In, Interrupt, Recipient, TransferError};
use nusb::{Endpoint, Interface, MaybeFuture};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq)]
pub enum SourceError {
    /// No device on USB.
    NotFound,
    /// Another program holds the interface.
    Busy,
    /// No permission on the USB node.
    Permission,
    /// The cable came out, or the device stopped answering.
    Lost(String),
}

impl std::fmt::Display for SourceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SourceError::NotFound => f.write_str(&trf!("OSC482F não encontrado na USB ({VID:04x}:{PID:04x})", "OSC482F not found on USB ({VID:04x}:{PID:04x})")),
            SourceError::Busy => f.write_str(&trf!("o OSC482F está em uso por outro programa", "the OSC482F is in use by another program")),
            SourceError::Permission if cfg!(windows) => f.write_str(&trf!("o Windows não deu acesso ao OSC482F; confira se o driver dele é o WinUSB (ver README)", "Windows gave no access to the OSC482F; check that its driver is WinUSB (see README)")),
            SourceError::Permission => f.write_str(&trf!("sem permissão para abrir o OSC482F; instale a regra udev (ver README)", "no permission to open the OSC482F; install the udev rule (see README)")),
            SourceError::Lost(m) => f.write_str(&trf!("o OSC482F parou de responder: {m}", "the OSC482F stopped responding: {m}")),
        }
    }
}

/// Chunk of interleaved samples (A, B, A, B…).
pub struct Chunk {
    pub data: Vec<u8>,
    /// There may have been loss before this chunk.
    pub gap: bool,
}

pub trait Source: Send {
    fn name(&self) -> String;
    fn command(&mut self, c: Cmd) -> Result<u8, SourceError>;
    /// Starts the continuous stream (`rate` cannot be a burst rate).
    fn start(&mut self, rate: Rate) -> Result<(), SourceError>;
    /// Next chunk of the stream; `None` if nothing arrived within `timeout`.
    fn read(&mut self, timeout: Duration) -> Result<Option<Chunk>, SourceError>;
    fn stop(&mut self) -> Result<(), SourceError>;
    /// One 48 MS/s burst (`2 × BURST_SAMPLES` bytes). The rate was already chosen by `prepare_burst`.
    fn burst(&mut self) -> Result<Vec<u8>, SourceError>;
    fn prepare_burst(&mut self) -> Result<(), SourceError>;
}

// ------------------------------------------------------------------ USB

const CTRL_TIMEOUT: Duration = Duration::from_millis(1000);
/// Transfer queue: 4 MiB in total, what usbfs accepts with the default settings.
const QUEUE_BYTES: usize = 4 << 20;

pub struct UsbSource {
    iface: Interface,
    ep: Endpoint<Interrupt, In>,
    name: String,
    skip: usize,
}

fn lost(e: impl std::fmt::Display) -> SourceError {
    SourceError::Lost(e.to_string())
}

impl UsbSource {
    pub fn open() -> Result<UsbSource, SourceError> {
        let info = nusb::list_devices()
            .wait()
            .map_err(lost)?
            .find(|d| d.vendor_id() == VID && d.product_id() == PID)
            .ok_or(SourceError::NotFound)?;
        let name = format!("{} ({})", info.product_string().unwrap_or("OSC482"), info.manufacturer_string().unwrap_or("LOTO"));
        let map = |e: nusb::Error| match e.kind() {
            nusb::ErrorKind::Busy => SourceError::Busy,
            nusb::ErrorKind::PermissionDenied => SourceError::Permission,
            // on Windows: device with a driver other than WinUSB
            nusb::ErrorKind::Unsupported if cfg!(windows) => SourceError::Permission,
            nusb::ErrorKind::NotFound | nusb::ErrorKind::Disconnected => SourceError::NotFound,
            _ => lost(e),
        };
        let dev = info.open().wait().map_err(map)?;
        let iface = dev.claim_interface(0).wait().map_err(map)?;
        let ep = iface.endpoint::<Interrupt, In>(EP_DATA).map_err(map)?;
        Ok(UsbSource { iface, ep, name, skip: 0 })
    }

    /// Cancels what is queued and waits for it to come back.
    fn drain(&mut self) {
        if self.ep.pending() > 0 {
            self.ep.cancel_all();
            let t0 = Instant::now();
            while self.ep.pending() > 0 && t0.elapsed() < Duration::from_secs(2) {
                let _ = self.ep.wait_next_complete(Duration::from_millis(200));
            }
        }
    }

    fn halt(&mut self) -> Result<(), SourceError> {
        self.command(Cmd::STOP)?;
        self.drain();
        self.ep.clear_halt().wait().map_err(lost)
    }
}

impl Source for UsbSource {
    fn name(&self) -> String {
        self.name.clone()
    }

    fn command(&mut self, c: Cmd) -> Result<u8, SourceError> {
        let req = ControlIn { control_type: ControlType::Standard, recipient: Recipient::Device, request: c.0, value: c.1, index: 0, length: 1 };
        let r = self.iface.control_in(req, CTRL_TIMEOUT).wait().map_err(lost)?;
        Ok(r.first().copied().unwrap_or(0))
    }

    fn start(&mut self, rate: Rate) -> Result<(), SourceError> {
        debug_assert!(!rate.is_burst());
        self.halt()?;
        self.command(rate.cmd())?;
        std::thread::sleep(Duration::from_millis(10));
        // Chunks of about 8 ms: quick response at any rate.
        let size = if rate.hz() > 1e6 { 64 << 10 } else { 8 << 10 };
        let count = (QUEUE_BYTES / size).min(128);
        self.command(Cmd::START)?;
        for _ in 0..count {
            self.ep.submit(Buffer::new(size));
        }
        // The beginning still brings old samples from the FIFO.
        self.skip = 16 << 10;
        Ok(())
    }

    fn read(&mut self, timeout: Duration) -> Result<Option<Chunk>, SourceError> {
        if self.ep.pending() == 0 {
            return Err(SourceError::Lost(tr!("fluxo parado", "stream stopped").into()));
        }
        let Some(c) = self.ep.wait_next_complete(timeout) else { return Ok(None) };
        let short = c.actual_len != c.buffer.requested_len();
        match c.status {
            Ok(()) => {}
            Err(TransferError::Disconnected) => return Err(SourceError::NotFound),
            Err(e) => return Err(lost(e)),
        }
        // Empty queue = the device had nowhere to send: samples may have been lost.
        let starved = self.ep.pending() == 0;
        let mut buf = c.buffer;
        let mut data = buf[..c.actual_len].to_vec();
        buf.clear();
        self.ep.submit(buf);
        let cut = self.skip.min(data.len()) & !1;
        if cut > 0 {
            data.drain(..cut);
            self.skip -= cut;
        }
        if data.len() % 2 != 0 {
            return Err(SourceError::Lost(tr!("trecho com número ímpar de bytes", "chunk with an odd number of bytes").into()));
        }
        Ok(Some(Chunk { data, gap: starved || short }))
    }

    fn stop(&mut self) -> Result<(), SourceError> {
        self.halt()
    }

    fn prepare_burst(&mut self) -> Result<(), SourceError> {
        self.halt()?;
        self.command(Rate::M48.cmd())?;
        std::thread::sleep(Duration::from_millis(10));
        // The first burst after a rate change is not reliable.
        self.burst().map(|_| ())
    }

    fn burst(&mut self) -> Result<Vec<u8>, SourceError> {
        // Stopping and clearing before each one is what guarantees 2048 contiguous samples (measured).
        self.halt()?;
        self.command(Cmd::START)?;
        let c = self.ep.transfer_blocking(Buffer::new(2 * BURST_SAMPLES), Duration::from_millis(500));
        match c.status {
            Ok(()) if c.actual_len == 2 * BURST_SAMPLES => Ok(c.buffer.into_vec()),
            Ok(()) => Err(SourceError::Lost(tr!("rajada incompleta", "incomplete burst").into())),
            Err(TransferError::Disconnected) => Err(SourceError::NotFound),
            Err(e) => Err(lost(e)),
        }
    }
}

impl Drop for UsbSource {
    fn drop(&mut self) {
        let _ = self.command(Cmd::STOP);
        self.drain();
    }
}

// ------------------------------------------------------------------ simulated

/// Signal of the simulated source, in volts at the device input.
pub type Signal = Box<dyn Fn(f64) -> f64 + Send>;

pub struct SimSource {
    sig: [Signal; 2],
    range: [Range; 2],
    coupling: [Coupling; 2],
    cal: FactoryCal,
    /// Mean removed in AC coupling, recomputed for each chunk.
    mean: [f64; 2],
    rate: Rate,
    n: u64,
    /// Simulated instant of the stream start.
    t0: f64,
    started: Option<Instant>,
    /// Follow the clock (true) or deliver as fast as possible (tests).
    real_time: bool,
    rng: u32,
    noise: bool,
    /// Tests: disappears after this many chunks.
    pub fail_after: Option<u32>,
    /// Tests: chunks with loss.
    pub gap_every: Option<u32>,
    chunks: u32,
}

/// UART at 115200 baud, 3.3 V: "LotoArch" every millisecond.
pub fn uart_demo(t: f64) -> f64 {
    const TEXT: &[u8] = b"LotoArch";
    let bit = (t.rem_euclid(1e-3) * 115200.0) as usize;
    let high = match (TEXT.get(bit / 10), bit % 10) {
        (None, _) | (_, 9) => true,
        (_, 0) => false,
        (Some(b), k) => b >> (k - 1) & 1 == 1,
    };
    if high { 3.3 } else { 0.0 }
}

impl SimSource {
    pub fn new(a: Signal, b: Signal, real_time: bool) -> SimSource {
        SimSource {
            sig: [a, b],
            range: [Range::V5; 2],
            coupling: [Coupling::Dc; 2],
            cal: FactoryCal::read(|a| Ok::<u8, ()>(sample_calib_byte(a))).expect("calibração simulada"),
            mean: [0.0; 2],
            rate: Rate::M4,
            n: 0,
            t0: 0.0,
            started: None,
            real_time,
            rng: 0x1234_5678,
            noise: true,
            fail_after: None,
            gap_every: None,
            chunks: 0,
        }
    }

    /// Demo signals: complementary 20 kHz PWM with 1 µs dead time, 0 to 3.3 V.
    /// With `LOTOARCH_SINAL=uart`, channel A carries text at 115200 baud; with `senoides`, A and B carry
    /// 1 kHz sines, B leading by 45°.
    pub fn demo() -> SimSource {
        if std::env::var("LOTOARCH_SINAL").is_ok_and(|v| v == "uart") {
            return SimSource::new(Box::new(uart_demo), Box::new(|_| 0.0), true);
        }
        if std::env::var("LOTOARCH_SINAL").is_ok_and(|v| v == "senoides") {
            let w = |t: f64, deg: f64| (std::f64::consts::TAU * 1e3 * t + f64::to_radians(deg)).sin();
            return SimSource::new(Box::new(move |t| 2.0 * w(t, 0.0)), Box::new(move |t| 1.0 * w(t, 45.0)), true);
        }
        let pwm = |t: f64, rise: f64, fall: f64| {
            let p = (t * 20e3).rem_euclid(1.0) * 50.0; // µs into the period
            let edge = 0.12; // µs
            let up = ((p - rise) / edge).clamp(0.0, 1.0);
            let dn = ((p - fall) / edge).clamp(0.0, 1.0);
            3.3 * (up - dn)
        };
        SimSource::new(Box::new(move |t| pwm(t, 5.0, 25.0)), Box::new(move |t| 3.3 - pwm(t, 4.0, 26.0)), true)
    }

    fn rand(&mut self) -> u32 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 17;
        self.rng ^= self.rng << 5;
        self.rng
    }

    fn code(&mut self, ch: usize, t: f64) -> u8 {
        // same math as the device, in reverse
        let cal = self.cal.0[ch][self.range[ch].index()];
        let v = (self.sig[ch])(t) - self.mean[ch];
        let noise = if self.noise { (self.rand() % 1000) as f64 / 1000.0 - 0.5 } else { 0.0 };
        (cal.zero + v / cal.k + noise * 0.8).round().clamp(0.0, 255.0) as u8
    }

    fn make(&mut self, start: f64, fs: f64, n: usize) -> Vec<u8> {
        for ch in 0..2 {
            // 10 ms average around it: enough to simulate AC coupling
            self.mean[ch] = match self.coupling[ch] {
                Coupling::Dc => 0.0,
                Coupling::Ac => (0..1000).map(|i| (self.sig[ch])(start + i as f64 * 1.001e-5)).sum::<f64>() / 1000.0,
            };
        }
        let mut out = Vec::with_capacity(2 * n);
        for i in 0..n {
            let t = start + i as f64 / fs;
            out.push(self.code(0, t));
            out.push(self.code(1, t));
        }
        out
    }
}

impl Source for SimSource {
    fn name(&self) -> String {
        tr!("simulado", "simulated").into()
    }

    fn command(&mut self, c: Cmd) -> Result<u8, SourceError> {
        match c {
            Cmd(0x90, a) => return Ok(sample_calib_byte(a as u8)),
            Cmd(0x24, v) => self.coupling[0] = if v == 8 { Coupling::Dc } else { Coupling::Ac },
            Cmd(0x25, v) => self.coupling[1] = if v == 1 { Coupling::Dc } else { Coupling::Ac },
            _ => {
                for ch in 0..2 {
                    if let Some(r) = Range::ALL.into_iter().find(|r| r.cmd(ch) == c) {
                        self.range[ch] = r;
                    }
                }
            }
        }
        Ok(0)
    }

    fn start(&mut self, rate: Rate) -> Result<(), SourceError> {
        self.rate = rate;
        self.t0 += self.n as f64 / rate.hz() + 1e-3;
        self.n = 0;
        self.started = Some(Instant::now());
        Ok(())
    }

    fn read(&mut self, timeout: Duration) -> Result<Option<Chunk>, SourceError> {
        self.chunks += 1;
        if self.fail_after.is_some_and(|k| self.chunks > k) {
            return Err(SourceError::NotFound);
        }
        let fs = self.rate.hz();
        let n = (fs * 0.008) as usize;
        if self.real_time {
            let due = Duration::from_secs_f64((self.n + n as u64) as f64 / fs);
            let el = self.started.map(|s| s.elapsed()).unwrap_or_default();
            if due > el {
                if due - el > timeout {
                    std::thread::sleep(timeout);
                    return Ok(None);
                }
                std::thread::sleep(due - el);
            }
        }
        let data = self.make(self.t0 + self.n as f64 / fs, fs, n);
        self.n += n as u64;
        let gap = self.gap_every.is_some_and(|k| self.chunks % k == 0);
        Ok(Some(Chunk { data, gap }))
    }

    fn stop(&mut self) -> Result<(), SourceError> {
        self.started = None;
        Ok(())
    }

    fn prepare_burst(&mut self) -> Result<(), SourceError> {
        self.rate = Rate::M48;
        Ok(())
    }

    fn burst(&mut self) -> Result<Vec<u8>, SourceError> {
        if self.real_time {
            std::thread::sleep(Duration::from_millis(9));
        }
        // each burst starts at a random point of the signal
        self.t0 += 0.01 + (self.rand() % 100_000) as f64 * 1e-8;
        let t = self.t0;
        Ok(self.make(t, Rate::M48.hz(), BURST_SAMPLES))
    }
}
