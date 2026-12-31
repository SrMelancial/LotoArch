//! Acquisition engine: the only thread that talks to the device. Reads the stream (or bursts), looks
//! for the trigger in every sample and publishes captures for whoever wants to look.

use crate::tr;
use crate::config::{Config, Plan, Sweep};
use crate::proto::{Cal, Cmd, Coupling, FactoryCal, Range, Rate, BURST_SAMPLES};
use crate::source::{Source, SourceError};
use crate::trigger::Scanner;
use serde::{Deserialize, Serialize};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Run {
    Rodando,
    Parado,
    /// Waits for one capture and stops.
    Unica,
}

/// Code-to-volts conversion the capture was taken with.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Conv {
    pub zero: f64,
    /// Volts per code, with probe and inversion.
    pub k: f64,
    pub faixa: Range,
}

impl Conv {
    #[inline]
    pub fn volts(&self, code: u8) -> f64 {
        (code as f64 - self.zero) * self.k
    }
}

#[derive(Clone, Debug)]
pub struct Capture {
    pub seq: u64,
    /// Settings version used.
    pub cfg_ver: u64,
    pub cfg: Config,
    pub fs: f64,
    /// Interleaved samples A, B, A, B…
    pub data: Arc<Vec<u8>>,
    /// Position (in samples) of instant zero.
    pub zero_pos: f64,
    /// Is instant zero a real trigger event?
    pub triggered: bool,
    pub rolling: bool,
    pub burst: bool,
    /// Bursts spent until finding this one.
    pub bursts: u32,
    pub conv: [Conv; 2],
    /// Samples before which there may have been loss.
    pub gaps: Vec<usize>,
    pub taken: SystemTime,
    /// The first sample was not taken before this.
    pub first: Instant,
}

impl Capture {
    pub fn len(&self) -> usize {
        self.data.len() / 2
    }
    pub fn is_empty(&self) -> bool {
        self.data.is_empty()
    }
    /// The rolling screen may still be filling up.
    pub fn complete(&self) -> bool {
        !self.rolling || self.len() >= self.cfg.plan().total
    }
    /// Instant of sample `i` relative to the trigger.
    pub fn time(&self, i: f64) -> f64 {
        (i - self.zero_pos) / self.fs
    }
    pub fn pos(&self, t: f64) -> f64 {
        t * self.fs + self.zero_pos
    }
    pub fn code(&self, ch: usize, i: usize) -> u8 {
        self.data[2 * i + ch]
    }
    /// Volts of channel `ch` over span `r`.
    pub fn volts(&self, ch: usize, r: std::ops::Range<usize>) -> Vec<f64> {
        let c = self.conv[ch];
        r.map(|i| c.volts(self.data[2 * i + ch])).collect()
    }
    /// Span of samples shown on screen.
    pub fn screen(&self) -> std::ops::Range<usize> {
        let w = self.cfg.window();
        let (a, b) = (self.cfg.tempo.posicao - w / 2.0, self.cfg.tempo.posicao + w / 2.0);
        self.range(a, b)
    }
    /// Samples between instants `a` and `b`.
    pub fn range(&self, a: f64, b: f64) -> std::ops::Range<usize> {
        let n = self.len() as f64;
        let i = self.pos(a).ceil().clamp(0.0, n) as usize;
        let j = (self.pos(b).floor() + 1.0).clamp(0.0, n) as usize;
        i..j.max(i)
    }
}

/// User adjustment per channel and range, on top of the factory calibration.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct UserCal {
    pub zero: Option<f64>,
    pub ganho: Option<f64>,
}
pub type UserCals = [[UserCal; 6]; 2];

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Status {
    pub conectado: bool,
    pub aparelho: String,
    /// Why it is not connected.
    pub erro: Option<String>,
    /// Trigger events since the last settings change.
    pub eventos: u64,
    pub rajadas: u64,
    /// Gaps in the stream since the last change.
    pub lacunas: u64,
    /// Captures discarded for having a gap inside.
    pub descartadas: u64,
    pub nivel_alcancavel: bool,
    pub reconexoes: u64,
    /// Minimum and maximum seen recently on each channel, in volts.
    pub visto: [Option<[f64; 2]>; 2],
}

pub struct Inner {
    pub cfg: Config,
    pub cfg_ver: u64,
    pub run: Run,
    pub cap: Option<Arc<Capture>>,
    pub status: Status,
    pub user_cal: UserCals,
    seq: u64,
    force: bool,
    jobs: Vec<Job>,
    quit: bool,
}

struct Job {
    cmds: Vec<Cmd>,
    reply: Sender<Result<Vec<u8>, String>>,
}

pub struct Engine {
    m: Mutex<Inner>,
    cv: Condvar,
}

/// Opens the source; called again after a disconnection.
pub type Opener = Box<dyn FnMut() -> Result<Box<dyn Source>, SourceError> + Send>;

#[derive(Debug, Clone, PartialEq)]
pub enum WaitError {
    Disconnected(String),
    /// Nothing fired the trigger.
    NoTrigger,
    Stopped,
    Timeout,
}

impl Engine {
    pub fn start(cfg: Config, user_cal: UserCals, open: Opener) -> Arc<Engine> {
        let e = Arc::new(Engine {
            m: Mutex::new(Inner {
                cfg,
                cfg_ver: 1,
                run: Run::Rodando,
                cap: None,
                status: Status { nivel_alcancavel: true, ..Default::default() },
                user_cal,
                seq: 0,
                force: false,
                jobs: Vec::new(),
                quit: false,
            }),
            cv: Condvar::new(),
        });
        let w = e.clone();
        std::thread::Builder::new().name("aquisicao".into()).spawn(move || worker(&w, open)).expect("thread de aquisição");
        e
    }

    pub fn lock(&self) -> MutexGuard<'_, Inner> {
        self.m.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Changes the settings; `f` receives the current ones and returns the new ones.
    pub fn configure(&self, f: impl FnOnce(&Config) -> Result<Config, String>) -> Result<Config, String> {
        let mut g = self.lock();
        let c = f(&g.cfg)?;
        c.check()?;
        if c != g.cfg {
            g.cfg = c.clone();
            g.cfg_ver += 1;
        }
        self.cv.notify_all();
        Ok(c)
    }

    pub fn set_user_cal(&self, c: UserCals) {
        let mut g = self.lock();
        g.user_cal = c;
        g.cfg_ver += 1;
        self.cv.notify_all();
    }

    pub fn set_run(&self, r: Run) {
        let mut g = self.lock();
        g.run = r;
        self.cv.notify_all();
    }

    /// Publishes a capture now, with or without an event.
    pub fn force(&self) {
        self.lock().force = true;
        self.cv.notify_all();
    }

    pub fn quit(&self) {
        self.lock().quit = true;
        self.cv.notify_all();
    }

    /// Sends commands to the device through the acquisition thread and returns the answers.
    pub fn commands(&self, cmds: Vec<Cmd>) -> Result<Vec<u8>, String> {
        let (tx, rx) = channel();
        {
            let mut g = self.lock();
            if !g.status.conectado {
                return Err(g.status.erro.clone().unwrap_or_else(|| tr!("aparelho desconectado", "device disconnected").into()));
            }
            g.jobs.push(Job { cmds, reply: tx });
        }
        self.cv.notify_all();
        rx.recv_timeout(Duration::from_secs(5)).map_err(|_| tr!("o aparelho não respondeu ao comando", "the device did not answer the command").to_string())?
    }

    /// Waits for a new capture, with all samples taken after this call and with the current
    /// settings. In auto mode, accepts an untriggered one if no event comes within `grace`.
    pub fn wait_new(&self, timeout: Duration, grace: Duration) -> Result<Arc<Capture>, WaitError> {
        self.wait(false, timeout, grace)
    }

    /// Arms a single shot and waits for it. In auto mode, with no event within `grace`, captures anyway.
    pub fn single(&self, timeout: Duration, grace: Duration) -> Result<Arc<Capture>, WaitError> {
        self.wait(true, timeout, grace)
    }

    fn wait(&self, arm: bool, timeout: Duration, grace: Duration) -> Result<Arc<Capture>, WaitError> {
        let t0 = Instant::now();
        let mut g = self.lock();
        if arm {
            g.run = Run::Unica;
            self.cv.notify_all();
        }
        if g.run == Run::Parado {
            return Err(WaitError::Stopped);
        }
        let ver = g.cfg_ver;
        let seq = g.seq;
        let mut free: Option<Arc<Capture>> = None;
        loop {
            if let Some(c) = g.cap.clone().filter(|c| c.seq > seq && c.cfg_ver >= ver && (arm || c.first >= t0) && c.complete()) {
                if c.triggered || c.rolling {
                    return Ok(c);
                }
                free = Some(c);
            }
            let el = t0.elapsed();
            if let Some(c) = &free
                && el >= grace
            {
                return Ok(c.clone());
            }
            if !g.status.conectado && g.status.erro.is_some() && el > Duration::from_millis(1500) {
                return Err(WaitError::Disconnected(g.status.erro.clone().unwrap_or_default()));
            }
            if arm && el >= grace && g.run == Run::Unica && g.cfg.trigger.modo == Sweep::Auto {
                g.force = true;
            }
            if g.run == Run::Parado && g.seq == seq {
                return Err(WaitError::Stopped);
            }
            if el >= timeout {
                return match free {
                    Some(c) => Ok(c),
                    None if g.cfg.trigger.modo == Sweep::Normal || g.run == Run::Unica => Err(WaitError::NoTrigger),
                    None => Err(WaitError::Timeout),
                };
            }
            let left = (timeout - el).min(Duration::from_millis(100));
            g = self.cv.wait_timeout(g, left).unwrap_or_else(|p| p.into_inner()).0;
        }
    }

    /// Waits for a capture numbered above `seq` (for those who only follow the screen).
    pub fn wait_seq(&self, seq: u64, timeout: Duration) -> Option<Arc<Capture>> {
        let t0 = Instant::now();
        let mut g = self.lock();
        loop {
            if let Some(c) = g.cap.clone().filter(|c| c.seq > seq) {
                return Some(c);
            }
            let left = timeout.checked_sub(t0.elapsed())?;
            g = self.cv.wait_timeout(g, left).unwrap_or_else(|p| p.into_inner()).0;
        }
    }

    fn publish(&self, mut c: Capture) {
        let mut g = self.lock();
        // Stopped while this capture was being built: the one on screen stays.
        if g.run == Run::Parado {
            return;
        }
        g.seq += 1;
        c.seq = g.seq;
        if g.run == Run::Unica {
            if !c.triggered && !g.force && g.cfg.trigger.modo == Sweep::Normal {
                return;
            }
            g.run = Run::Parado;
        }
        g.force = false;
        g.cap = Some(Arc::new(c));
        self.cv.notify_all();
    }
}

/// Sample ring with absolute indexing.
struct Ring {
    buf: Vec<u8>,
    cap: usize,
    /// Absolute index of the next sample.
    head: u64,
    /// Absolute index of the oldest one kept.
    tail: u64,
    gaps: Vec<u64>,
}

impl Ring {
    fn new(cap: usize) -> Ring {
        Ring { buf: vec![0; 2 * cap], cap, head: 0, tail: 0, gaps: vec![] }
    }
    fn push(&mut self, data: &[u8]) {
        // a span larger than the ring: only the end matters
        let n = data.len() / 2;
        let skip = n.saturating_sub(self.cap);
        let mut src = &data[2 * skip..];
        self.head += skip as u64;
        while !src.is_empty() {
            let at = (self.head % self.cap as u64) as usize;
            let k = (self.cap - at).min(src.len() / 2);
            self.buf[2 * at..2 * (at + k)].copy_from_slice(&src[..2 * k]);
            src = &src[2 * k..];
            self.head += k as u64;
        }
        self.tail = self.tail.max(self.head.saturating_sub(self.cap as u64));
        let tail = self.tail;
        self.gaps.retain(|g| *g > tail);
    }
    fn clear(&mut self) {
        self.tail = self.head;
        self.gaps.clear();
    }
    /// Largest contiguous span starting at `from`.
    fn slice(&self, from: u64) -> &[u8] {
        let at = (from % self.cap as u64) as usize;
        let k = (self.cap - at).min((self.head - from) as usize);
        &self.buf[2 * at..2 * (at + k)]
    }
    fn copy(&self, from: u64, n: usize) -> Vec<u8> {
        let mut out = Vec::with_capacity(2 * n);
        let mut at = from;
        while out.len() < 2 * n {
            let s = self.slice(at);
            let k = (s.len() / 2).min(n - out.len() / 2);
            if k == 0 {
                break;
            }
            out.extend_from_slice(&s[..2 * k]);
            at += k as u64;
        }
        out
    }
    fn gaps_in(&self, from: u64, n: usize) -> Vec<usize> {
        self.gaps.iter().filter(|g| **g > from && **g < from + n as u64).map(|g| (*g - from) as usize).collect()
    }
}

/// Device state already applied, to send only what changed.
struct Applied {
    range: [Range; 2],
    coupling: [Coupling; 2],
    logic: bool,
}

struct Setup {
    ver: u64,
    cfg: Config,
    plan: Plan,
    conv: [Conv; 2],
    user: UserCals,
}

fn conv_of(cfg: &Config, ch: usize, fac: &FactoryCal, user: &UserCals) -> Conv {
    let c = cfg.ch(ch);
    let faixa = c.range();
    let Cal { zero, k } = fac.0[ch][faixa.index()];
    let u = user[ch][faixa.index()];
    let sign = if c.inverter { -1.0 } else { 1.0 };
    Conv { zero: u.zero.unwrap_or(zero), k: k * u.ganho.unwrap_or(1.0) * c.ponta * sign, faixa }
}

fn worker(e: &Engine, mut open: Opener) {
    let mut first = true;
    loop {
        match open() {
            Ok(mut src) => {
                {
                    let mut g = e.lock();
                    g.status.conectado = true;
                    g.status.aparelho = src.name();
                    g.status.erro = None;
                    if !first {
                        g.status.reconexoes += 1;
                    }
                    e.cv.notify_all();
                }
                first = false;
                let r = session(e, src.as_mut());
                let _ = src.stop();
                drop(src);
                match r {
                    Ok(()) => return, // asked to quit
                    Err(err) => fail(e, &err),
                }
            }
            Err(err) => fail(e, &err),
        }
        let g = e.lock();
        if g.quit {
            return;
        }
        drop(e.cv.wait_timeout(g, Duration::from_millis(500)));
        if e.lock().quit {
            return;
        }
    }
}

fn fail(e: &Engine, err: &SourceError) {
    let mut g = e.lock();
    g.status.conectado = false;
    g.status.erro = Some(err.to_string());
    for j in g.jobs.drain(..) {
        let _ = j.reply.send(Err(err.to_string()));
    }
    e.cv.notify_all();
}

/// One connection, from start to end. `Ok` = asked to quit.
fn session(e: &Engine, src: &mut dyn Source) -> Result<(), SourceError> {
    let fac = FactoryCal::read(|a| src.command(Cmd::calib(a)))?;
    let mut applied: Option<Applied> = None;
    let mut setup: Option<Setup> = None;
    let mut acq = Acq::Idle;
    loop {
        // what changed since the last round
        let (quit, run, force, ver, jobs) = {
            let mut g = e.lock();
            (g.quit, g.run, g.force, g.cfg_ver, std::mem::take(&mut g.jobs))
        };
        if quit {
            return Ok(());
        }
        for j in jobs {
            let mut out = Vec::new();
            let mut res = Ok(());
            for c in &j.cmds {
                match src.command(*c) {
                    Ok(b) => out.push(b),
                    Err(err) => {
                        res = Err(err);
                        break;
                    }
                }
            }
            let _ = j.reply.send(res.clone().map(|_| out).map_err(|x| x.to_string()));
            res?;
        }
        if run == Run::Parado {
            if !matches!(acq, Acq::Idle) {
                src.stop()?;
                acq = Acq::Idle;
            }
            // Asks something harmless now and then, to notice an unplugged cable even when stopped.
            src.command(Cmd::calib(0x01))?;
            let g = e.lock();
            if g.run == Run::Parado && !g.quit && g.jobs.is_empty() {
                drop(e.cv.wait_timeout(g, Duration::from_millis(500)));
            }
            continue;
        }
        if setup.as_ref().is_none_or(|s| s.ver != ver) {
            let (cfg, user) = {
                let g = e.lock();
                (g.cfg.clone(), g.user_cal)
            };
            if let Some(s) = &mut setup
                && s.user == user
                && only_looks(&s.cfg, &cfg)
            {
                (s.ver, s.cfg) = (ver, cfg);
                continue;
            }
            let settle = apply(src, &cfg, &mut applied)?;
            let plan = cfg.plan();
            let conv = [conv_of(&cfg, 0, &fac, &user), conv_of(&cfg, 1, &fac, &user)];
            let same_stream = setup.as_ref().is_some_and(|s| s.plan == plan) && !plan.rate.is_burst();
            let scan = Scanner::new(&cfg.trigger, plan.rate.hz(), conv[cfg.trigger.fonte].zero, conv[cfg.trigger.fonte].k);
            {
                let mut g = e.lock();
                let s = &mut g.status;
                (s.eventos, s.rajadas, s.lacunas, s.descartadas) = (0, 0, 0, 0);
                s.visto = [None; 2];
                s.nivel_alcancavel = scan.reachable();
            }
            match &mut acq {
                Acq::Stream(st) if same_stream => st.restart(scan.clone(), (settle.as_secs_f64() * plan.rate.hz()) as u64),
                _ => acq = Acq::Idle,
            }
            if matches!(acq, Acq::Idle) {
                if plan.rate.is_burst() {
                    std::thread::sleep(settle);
                    src.prepare_burst()?;
                    acq = Acq::Burst(Burst::new(scan));
                } else {
                    src.start(plan.rate)?;
                    let mut st = Stream::new(scan, &plan);
                    st.settle = (settle.as_secs_f64() * plan.rate.hz()) as u64;
                    acq = Acq::Stream(Box::new(st));
                }
            }
            setup = Some(Setup { ver, cfg, plan, conv, user });
        }
        let Some(s) = &setup else { continue };
        if matches!(acq, Acq::Idle) {
            // came back from "stopped" with the same settings
            let c = s.conv[s.cfg.trigger.fonte];
            let scan = Scanner::new(&s.cfg.trigger, s.plan.rate.hz(), c.zero, c.k);
            if s.plan.rate.is_burst() {
                src.prepare_burst()?;
                acq = Acq::Burst(Burst::new(scan));
            } else {
                src.start(s.plan.rate)?;
                acq = Acq::Stream(Box::new(Stream::new(scan, &s.plan)));
            }
        }
        match &mut acq {
            Acq::Stream(st) => st.turn(e, src, s, force)?,
            Acq::Burst(b) => b.turn(e, src, s, force)?,
            Acq::Idle => {}
        }
    }
}

/// The difference is only cosmetic: the acquisition in progress remains valid.
fn only_looks(old: &Config, new: &Config) -> bool {
    let mut c = old.clone();
    for ch in 0..2 {
        let (o, n) = (c.ch_mut(ch), new.ch(ch));
        if o.range() == n.range() {
            o.escala = n.escala;
        }
        (o.ligado, o.posicao) = (n.ligado, n.posicao);
        (o.rotulo, o.unidade) = (n.rotulo.clone(), n.unidade.clone());
    }
    c == *new
}

/// Sends the device what changed. Returns how long to wait for the signal to settle.
fn apply(src: &mut dyn Source, cfg: &Config, old: &mut Option<Applied>) -> Result<Duration, SourceError> {
    let mut settle = 0.0f64;
    let new = Applied { range: [cfg.a.range(), cfg.b.range()], coupling: [cfg.a.acoplamento, cfg.b.acoplamento], logic: cfg.logica };
    for ch in 0..2 {
        if old.as_ref().is_none_or(|o| o.range[ch] != new.range[ch]) {
            src.command(new.range[ch].cmd(ch))?;
            settle = settle.max(0.015);
        }
        if old.as_ref().is_none_or(|o| o.coupling[ch] != new.coupling[ch]) {
            src.command(new.coupling[ch].cmd(ch))?;
            // The AC coupling capacitor takes hundreds of ms to charge.
            settle = settle.max(if new.coupling[ch] == Coupling::Ac { 0.5 } else { 0.05 });
        }
    }
    if old.as_ref().is_none_or(|o| o.logic != new.logic) {
        for c in if new.logic { Cmd::B_LOGIC } else { Cmd::B_SCOPE } {
            src.command(c)?;
        }
        settle = settle.max(0.02);
    }
    *old = Some(new);
    Ok(Duration::from_secs_f64(settle))
}

enum Acq {
    Idle,
    Stream(Box<Stream>),
    Burst(Burst),
}

// ------------------------------------------------------------------ continuous

struct Stream {
    ring: Ring,
    scan: Scanner,
    /// Next sample to examine.
    at: u64,
    /// Event found, waiting for the remaining samples.
    hit: Option<f64>,
    /// Samples to throw away at the start (signal settling).
    settle: u64,
    last_pub: Option<Instant>,
    last_event: Instant,
    silent: Option<Instant>,
    seen: Seen,
}

/// Extremes of each channel in the last half second.
struct Seen {
    since: Instant,
    now: [[u8; 2]; 2],
}

impl Seen {
    fn new() -> Seen {
        Seen { since: Instant::now(), now: [[255, 0]; 2] }
    }
    fn add(&mut self, e: &Engine, data: &[u8], conv: &[Conv; 2]) {
        for p in data.chunks_exact(2) {
            for ch in 0..2 {
                self.now[ch] = [self.now[ch][0].min(p[ch]), self.now[ch][1].max(p[ch])];
            }
        }
        if self.since.elapsed() > Duration::from_millis(500) {
            let v = [0, 1].map(|ch| {
                let (a, b) = (conv[ch].volts(self.now[ch][0]), conv[ch].volts(self.now[ch][1]));
                Some([a.min(b), a.max(b)])
            });
            e.lock().status.visto = v;
            *self = Seen::new();
        }
    }
}

/// Ring slack beyond the capture, for the trigger in progress.
const SLACK: usize = 1 << 18;

impl Stream {
    fn new(scan: Scanner, plan: &Plan) -> Stream {
        let after = (-plan.pre).max(0) as usize;
        Stream { ring: Ring::new(plan.total + after + SLACK), scan, at: 0, hit: None, settle: 0, last_pub: None, last_event: Instant::now(), silent: None, seen: Seen::new() }
    }

    fn restart(&mut self, scan: Scanner, settle: u64) {
        self.scan = scan;
        self.ring.clear();
        self.at = self.ring.head;
        self.hit = None;
        self.settle = settle;
        self.last_pub = None;
        self.last_event = Instant::now();
        self.seen = Seen::new();
    }

    fn turn(&mut self, e: &Engine, src: &mut dyn Source, s: &Setup, force: bool) -> Result<(), SourceError> {
        let Some(chunk) = src.read(Duration::from_millis(100))? else {
            let t = *self.silent.get_or_insert_with(Instant::now);
            if t.elapsed() > Duration::from_secs(2) {
                return Err(SourceError::Lost(tr!("nenhuma amostra em 2 s", "no sample in 2 s").into()));
            }
            return Ok(());
        };
        self.silent = None;
        let now = Instant::now();
        let mut data = &chunk.data[..];
        if self.settle > 0 {
            let k = (self.settle as usize).min(data.len() / 2);
            data = &data[2 * k..];
            self.settle -= k as u64;
            if data.is_empty() {
                return Ok(());
            }
        }
        if chunk.gap {
            self.ring.gaps.push(self.ring.head);
            e.lock().status.lacunas += 1;
        }
        self.seen.add(e, data, &s.conv);
        self.ring.push(data);
        let (pre, total) = (s.plan.pre, s.plan.total);
        let start = |hit: f64| hit.round() as i64 - pre;
        // the event only counts with the preceding span already in memory
        self.at = self.at.max((self.ring.tail as i64 + pre).max(0) as u64).max(self.ring.tail);
        let mut events = 0u64;
        let mut dropped = 0u64;
        loop {
            if self.hit.is_none() {
                while self.at < self.ring.head && self.hit.is_none() {
                    // a gap breaks widths and edges: start over after it
                    let gap = self.ring.gaps.iter().copied().find(|g| *g > self.at);
                    if self.ring.gaps.contains(&self.at) {
                        self.scan.reset();
                    }
                    let mut sl = self.ring.slice(self.at);
                    if let Some(g) = gap {
                        sl = &sl[..sl.len().min(2 * (g - self.at) as usize)];
                    }
                    let (n, h) = self.scan.feed(sl, s.cfg.trigger.fonte, self.at);
                    self.at += n as u64;
                    self.hit = h;
                }
            }
            let Some(h) = self.hit else { break };
            let end = (start(h) + total as i64).max(h.ceil() as i64) as u64;
            if self.ring.head < end {
                break;
            }
            self.hit = None;
            events += 1;
            self.last_event = now;
            let from = start(h);
            // resumes after holdoff; the following events are not lost
            let resume = h + (s.cfg.trigger.holdoff * s.plan.rate.hz()).max(1.0);
            self.at = self.at.max(resume as u64);
            if from < self.ring.tail as i64 {
                continue;
            }
            let from = from as u64;
            let gaps = self.ring.gaps_in(from, total);
            if !gaps.is_empty() {
                dropped += 1;
                continue;
            }
            // Events very close together: counts them all, but only publishes up to about 500 per second.
            let single = e.lock().run == Run::Unica;
            if single || self.last_pub.is_none_or(|t| t.elapsed() > Duration::from_millis(2)) {
                self.last_pub = Some(now);
                e.publish(self.capture(s, from, total, h - from as f64, true, false, gaps, now));
                if single {
                    break;
                }
            }
        }
        if events + dropped > 0 {
            let mut g = e.lock();
            g.status.eventos += events;
            g.status.descartadas += dropped;
        }
        // no event: auto mode (or forced) shows what there is
        let auto = s.cfg.trigger.modo == Sweep::Auto && e.lock().run == Run::Rodando;
        let have = (self.ring.head - self.ring.tail) as usize;
        if auto && s.cfg.rolls() {
            let every = (s.cfg.window() / 50.0).clamp(0.03, 0.2);
            if self.last_pub.is_none_or(|t| t.elapsed().as_secs_f64() > every) && have > 64 {
                self.last_pub = Some(now);
                let n = have.min(total);
                let from = self.ring.head - n as u64;
                let gaps = self.ring.gaps_in(from, n);
                // the newest sample sits at the right edge of the screen
                let right = s.cfg.tempo.posicao + s.cfg.window() / 2.0;
                e.publish(self.capture(s, from, n, n as f64 - right * s.plan.rate.hz(), false, true, gaps, now));
            }
            return Ok(());
        }
        let wait = (1.5 * s.cfg.window()).max(0.05);
        let idle = self.last_event.elapsed().as_secs_f64() > wait;
        let paced = self.last_pub.is_none_or(|t| t.elapsed().as_secs_f64() > 0.03f64.max(s.cfg.window() / 2.0));
        if ((auto && idle && paced) || force) && have >= total {
            self.last_pub = Some(now);
            let from = self.ring.head - total as u64;
            let gaps = self.ring.gaps_in(from, total);
            e.publish(self.capture(s, from, total, pre as f64, false, false, gaps, now));
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn capture(&self, s: &Setup, from: u64, n: usize, zero_pos: f64, triggered: bool, rolling: bool, gaps: Vec<usize>, now: Instant) -> Capture {
        let fs = s.plan.rate.hz();
        // the last sample arrived up to one chunk (about 8 to 16 ms) before now
        let age = (self.ring.head - from) as f64 / fs + 0.02;
        Capture {
            seq: 0,
            cfg_ver: s.ver,
            cfg: s.cfg.clone(),
            fs,
            data: Arc::new(self.ring.copy(from, n)),
            zero_pos,
            triggered,
            rolling,
            burst: false,
            bursts: 0,
            conv: s.conv,
            gaps,
            taken: SystemTime::now(),
            first: now.checked_sub(Duration::from_secs_f64(age)).unwrap_or(now),
        }
    }
}

// ------------------------------------------------------------------ burst

struct Burst {
    scan: Scanner,
    /// Bursts since the last capture.
    hits: u32,
    tries: u32,
    last_event: Instant,
    last_pub: Option<Instant>,
    rng: u32,
    seen: Seen,
}

impl Burst {
    fn new(scan: Scanner) -> Burst {
        let seed = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(1) | 1;
        Burst { scan, tries: 0, hits: 0, last_event: Instant::now(), last_pub: None, rng: seed, seen: Seen::new() }
    }

    /// Random wait: at a fixed pace, bursts lock in phase with the signal and never see the edge.
    fn jitter(&mut self) {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 17;
        self.rng ^= self.rng << 5;
        std::thread::sleep(Duration::from_micros((self.rng % 2000) as u64));
    }

    fn turn(&mut self, e: &Engine, src: &mut dyn Source, s: &Setup, force: bool) -> Result<(), SourceError> {
        self.jitter();
        let first = Instant::now();
        let data = src.burst()?;
        self.tries += 1;
        self.seen.add(e, &data, &s.conv);
        let (pre, total) = (s.plan.pre, s.plan.total);
        let n = data.len() / 2;
        self.scan.reset();
        let mut at = 0;
        let mut found = None;
        let mut events = 0;
        while at < n {
            let (k, h) = self.scan.feed(&data[2 * at..], s.cfg.trigger.fonte, at as u64);
            at += k;
            if let Some(h) = h {
                events += 1;
                let from = h.round() as i64 - pre;
                if from >= 0 && from as usize + total <= n {
                    found = Some((from as usize, h));
                    break;
                }
            }
        }
        {
            let mut g = e.lock();
            g.status.rajadas += 1;
            g.status.eventos += events;
        }
        let make = |from: usize, zero_pos: f64, triggered: bool, tries: u32| Capture {
            seq: 0,
            cfg_ver: s.ver,
            cfg: s.cfg.clone(),
            fs: Rate::M48.hz(),
            data: Arc::new(data[2 * from..2 * (from + total)].to_vec()),
            zero_pos,
            triggered,
            rolling: false,
            burst: true,
            bursts: tries,
            conv: s.conv,
            gaps: vec![],
            taken: SystemTime::now(),
            first,
        };
        if let Some((from, h)) = found {
            self.hits += 1;
            self.last_event = Instant::now();
            self.last_pub = Some(Instant::now());
            e.publish(make(from, h - from as f64, true, self.tries));
            self.tries = 0;
        } else {
            let auto = s.cfg.trigger.modo == Sweep::Auto && e.lock().run == Run::Rodando;
            // On a slow signal few bursts catch the edge: once triggered, wait longer before showing without trigger.
            let patience = Duration::from_millis(if self.hits > 0 { 3000 } else { 1000 });
            let idle = self.last_event.elapsed() > patience && self.last_pub.is_none_or(|t| t.elapsed() > Duration::from_millis(100));
            if (auto && idle) || force {
                self.last_pub = Some(Instant::now());
                let from = (BURST_SAMPLES.min(n) - total) / 2;
                e.publish(make(from, pre as f64, false, self.tries));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::SimSource;
    use serde_json::json;

    const S: Duration = Duration::from_secs(1);

    fn square(f: f64, v: f64) -> crate::source::Signal {
        Box::new(move |t| if (t * f).rem_euclid(1.0) < 0.5 { v } else { 0.0 })
    }
    fn engine(cfg: serde_json::Value, make: impl Fn() -> SimSource + Send + 'static) -> Arc<Engine> {
        let c = Config::default().merged(&cfg).unwrap();
        Engine::start(c, UserCals::default(), Box::new(move || Ok(Box::new(make()))))
    }

    #[test]
    fn stream_puts_the_edge_at_zero() {
        let e = engine(json!({"tempo": {"escala": "200us"}, "trigger": {"nivel": 0.5}}), || SimSource::new(square(1000.0, 1.0), square(500.0, 2.0), true));
        let c = e.wait_new(3 * S, S).unwrap();
        assert!(c.triggered && !c.burst && c.gaps.is_empty());
        assert_eq!((c.fs, c.len()), (4e6, 8002));
        let i = c.pos(0.0).round() as usize;
        assert!(c.conv[0].volts(c.code(0, i - 3)) < 0.1 && c.conv[0].volts(c.code(0, i + 3)) > 0.9);
        assert!((c.time(0.0) + 1e-3).abs() < 1e-6);
        e.quit();
    }

    #[test]
    fn burst_finds_edges_of_a_slow_signal() {
        let e = engine(json!({"tempo": {"escala": "1us"}, "trigger": {"nivel": 0.5, "modo": "normal"}}), || SimSource::new(square(20e3, 1.0), square(500.0, 2.0), true));
        let c = e.wait_new(5 * S, S).unwrap();
        assert!(c.triggered && c.burst);
        assert_eq!((c.fs, c.len()), (48e6, 482));
        let i = c.pos(0.0).round() as usize;
        assert!(c.conv[0].volts(c.code(0, i - 3)) < 0.1 && c.conv[0].volts(c.code(0, i + 3)) > 0.9);
        e.quit();
    }

    #[test]
    fn normal_mode_without_event_says_so() {
        let e = engine(json!({"trigger": {"nivel": 3, "modo": "normal"}}), || SimSource::new(square(1000.0, 1.0), square(500.0, 2.0), true));
        assert_eq!(e.wait_new(Duration::from_millis(400), S).unwrap_err(), WaitError::NoTrigger);
        e.configure(|c| c.merged(&json!({"trigger": {"modo": "auto"}}))).unwrap();
        let c = e.wait_new(2 * S, Duration::from_millis(200)).unwrap();
        assert!(!c.triggered);
        e.quit();
    }

    #[test]
    fn capture_carries_the_config_it_was_made_with() {
        let e = engine(json!({}), || SimSource::new(square(1000.0, 1.0), square(500.0, 2.0), true));
        for esc in [0.5, 0.2, 1.0] {
            e.configure(|c| c.merged(&json!({"A": {"escala": esc}}))).unwrap();
            let c = e.wait_new(3 * S, S).unwrap();
            assert_eq!(c.cfg.a.escala, esc);
            assert_eq!(c.conv[0].faixa, c.cfg.a.range());
        }
        e.quit();
    }

    #[test]
    fn gap_inside_the_window_discards_the_capture() {
        // a gap every 3 chunks of 8 ms, 20 ms window: no complete capture
        let e = engine(json!({"tempo": {"escala": "2.5ms"}, "trigger": {"modo": "normal"}}), || {
            let mut s = SimSource::new(square(1000.0, 1.0), square(500.0, 2.0), true);
            s.gap_every = Some(3);
            s
        });
        assert_eq!(e.wait_new(Duration::from_millis(500), S).unwrap_err(), WaitError::NoTrigger);
        let st = e.lock().status.clone();
        assert!(st.descartadas > 0 && st.lacunas > 0, "{st:?}");
        e.quit();
    }

    #[test]
    fn reconnects_after_the_cable_is_pulled() {
        let e = engine(json!({}), || {
            let mut s = SimSource::new(square(1000.0, 1.0), square(500.0, 2.0), true);
            s.fail_after = Some(20);
            s
        });
        e.wait_new(3 * S, S).unwrap();
        std::thread::sleep(Duration::from_millis(900));
        assert!(e.lock().status.reconexoes >= 1);
        e.wait_new(3 * S, S).unwrap();
        e.quit();
    }

    #[test]
    fn looks_do_not_restart() {
        let c = Config::default();
        let m = |v| c.merged(&v).unwrap();
        assert!(only_looks(&c, &m(json!({"A": {"posicao": 1, "rotulo": "x", "ligado": false}}))));
        assert!(!only_looks(&c, &m(json!({"A": {"escala": 0.02}}))));
        assert!(!only_looks(&c, &m(json!({"trigger": {"nivel": 0.1}}))));
        assert!(!only_looks(&c, &m(json!({"A": {"inverter": true}}))));
    }

    #[test]
    fn single_stops_and_keeps_the_capture() {
        let e = engine(json!({}), || SimSource::new(square(1000.0, 1.0), square(500.0, 2.0), true));
        e.set_run(Run::Unica);
        let c = e.wait_new(3 * S, S).unwrap();
        std::thread::sleep(Duration::from_millis(150));
        let g = e.lock();
        assert_eq!((g.run, g.cap.as_ref().unwrap().seq), (Run::Parado, c.seq));
        drop(g);
        assert_eq!(e.wait_new(S, S).unwrap_err(), WaitError::Stopped);
        // from stopped, arms and brings a new one, even without an event in auto mode
        assert!(e.single(3 * S, S).unwrap().triggered);
        e.configure(|c| c.merged(&json!({"trigger": {"nivel": 3}}))).unwrap();
        assert!(!e.single(3 * S, Duration::from_millis(200)).unwrap().triggered);
        assert_eq!(e.lock().run, Run::Parado);
        e.quit();
    }

    #[test]
    fn slow_screen_rolls() {
        let e = engine(json!({"tempo": {"escala": "50ms"}}), || SimSource::new(square(10.0, 1.0), square(500.0, 2.0), true));
        let c = e.wait_seq(0, 2 * S).unwrap();
        assert!(c.rolling && !c.triggered);
        // the newest sample at the right edge
        assert!((c.time(c.len() as f64) - 0.25).abs() < 1e-6);
        // whoever measures waits for the screen to fill
        let c = e.wait_new(3 * S, S).unwrap();
        assert!(c.complete() && c.len() == 2_000_002);
        e.quit();
    }

    #[test]
    fn every_edge_is_counted() {
        let e = engine(json!({"tempo": {"escala": "10us"}, "trigger": {"nivel": 0.5}}), || SimSource::new(square(5000.0, 1.0), square(500.0, 2.0), true));
        e.wait_new(3 * S, S).unwrap();
        let a = (e.lock().status.eventos, Instant::now());
        std::thread::sleep(S);
        let b = (e.lock().status.eventos, Instant::now());
        let rate = (b.0 - a.0) as f64 / (b.1 - a.1).as_secs_f64();
        assert!((rate - 5000.0).abs() < 150.0, "{rate}");
        e.quit();
    }
}
