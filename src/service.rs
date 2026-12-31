//! Service: the only owner of the device. CLI, MCP and window talk to it over a Unix socket (on Linux and Windows), one
//! JSON line per request. Any client starts it; it quits by itself after a while with nobody connected.

use crate::{tr, trf};
use crate::api::{self, Ctx};
use crate::engine::{Capture, Conv, Engine, Run, Status};
use crate::measure::{Src, Wave};
use crate::source::{SimSource, Source, UsbSource};
use crate::store::Store;
use crate::config::Config;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
#[cfg(unix)]
use std::os::unix::net::{UnixListener, UnixStream};
// Windows 10 (1803) onwards has the same Unix socket.
#[cfg(windows)]
use uds_windows::{UnixListener, UnixStream};
use std::ops::Range;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Pairs per frame in XY.
const XY_POINTS: usize = 32_768;
const IDLE_EXIT: Duration = Duration::from_secs(600);

/// User-only folder, with the socket, the lock and the log. On Windows: %LOCALAPPDATA%\lotoarch.
fn runtime_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("LOTOARCH_SOQUETE_DIR") {
        return d.into();
    }
    match std::env::var_os("XDG_RUNTIME_DIR") {
        Some(d) => PathBuf::from(d).join("lotoarch"),
        None => dirs::cache_dir().unwrap_or_else(|| "/tmp".into()).join("lotoarch"),
    }
}
fn path(sim: bool, ext: &str) -> PathBuf {
    runtime_dir().join(format!("{}.{ext}", if sim { "simulado" } else { "aparelho" }))
}

/// Changes when the program is rebuilt: used to avoid talking to an old service.
pub fn build_id() -> String {
    let t = std::env::current_exe().and_then(|p| p.metadata()).and_then(|m| m.modified()).ok();
    let t = t.and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_millis()).unwrap_or(0);
    format!("{}-{t}", env!("CARGO_PKG_VERSION"))
}

/// On Windows the user folders are already private.
#[cfg(unix)]
fn private(p: &std::path::Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode));
}
#[cfg(windows)]
fn private(_: &std::path::Path, _: u32) {}

fn user_file() -> std::fs::OpenOptions {
    #[allow(unused_mut)]
    let mut o = std::fs::OpenOptions::new();
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    o
}

/// Own group: Ctrl+C in the client terminal does not kill the service.
#[cfg(unix)]
fn detach(c: &mut std::process::Command) {
    std::os::unix::process::CommandExt::process_group(c, 0);
}

/// The same on Windows, without a console window. And the service must not inherit the client's output
/// handles: whoever reads the result through a pipe would wait for the service to quit.
#[cfg(windows)]
fn detach(c: &mut std::process::Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x200;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const HANDLE_FLAG_INHERIT: u32 = 1;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetStdHandle(which: u32) -> isize;
        fn SetHandleInformation(handle: isize, mask: u32, flags: u32) -> i32;
    }
    // STD_INPUT, STD_OUTPUT and STD_ERROR: -10, -11 and -12
    for which in [-10i32, -11, -12] {
        // No effect (just returns an error) when there is no handle, as in the window without a console.
        unsafe { SetHandleInformation(GetStdHandle(which as u32), HANDLE_FLAG_INHERIT, 0) };
    }
    c.creation_flags(CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW);
}

// ------------------------------------------------------------------ server

struct Server {
    ctx: Ctx,
    clients: AtomicUsize,
    last: Mutex<Instant>,
    build: String,
}

/// Runs until it has no clients for 10 min or receives "sair" (quit).
pub fn run(sim: bool) -> Result<(), String> {
    let dir = runtime_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    private(&dir, 0o700);
    let lock = user_file().create(true).truncate(false).write(true).open(path(sim, "trava")).map_err(|e| e.to_string())?;
    if lock.try_lock().is_err() {
        return Err(tr!("o serviço já está rodando", "the service is already running").into());
    }
    // Holding the lock, a leftover socket belongs to a dead service.
    let sock = path(sim, "sock");
    let _ = std::fs::remove_file(&sock);
    let listener = UnixListener::bind(&sock).map_err(|e| format!("{}: {e}", sock.display()))?;
    private(&sock, 0o600);

    crate::lang::load();
    let store = Store::new(sim);
    let engine = Engine::start(
        store.load_config(),
        store.load_cal(),
        Box::new(move || if sim { Ok(Box::new(SimSource::demo()) as Box<dyn Source>) } else { UsbSource::open().map(|s| Box::new(s) as _) }),
    );
    let sv = Arc::new(Server { ctx: Ctx { engine, store, generator: Mutex::new(None), spectra: Default::default() }, clients: AtomicUsize::new(0), last: Mutex::new(Instant::now()), build: build_id() });
    let w = sv.clone();
    let sk = sock.clone();
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(Duration::from_secs(5));
            let idle = w.last.lock().unwrap_or_else(|p| p.into_inner()).elapsed();
            if w.clients.load(Ordering::Relaxed) == 0 && idle > IDLE_EXIT {
                shutdown(&w, &sk);
            }
        }
    });
    for s in listener.incoming().flatten() {
        let (sv, sk) = (sv.clone(), sock.clone());
        std::thread::spawn(move || {
            sv.clients.fetch_add(1, Ordering::Relaxed);
            serve(&sv, s, &sk);
            sv.clients.fetch_sub(1, Ordering::Relaxed);
            *sv.last.lock().unwrap_or_else(|p| p.into_inner()) = Instant::now();
        });
    }
    Ok(())
}

fn shutdown(sv: &Server, sock: &std::path::Path) -> ! {
    let c = sv.ctx.engine.lock().cfg.clone();
    let _ = sv.ctx.store.save_config(&c);
    let _ = std::fs::remove_file(sock);
    sv.ctx.engine.quit();
    // time for the acquisition thread to tell the device to stop
    std::thread::sleep(Duration::from_millis(400));
    std::process::exit(0)
}

fn serve(sv: &Server, s: UnixStream, sock: &std::path::Path) {
    let Ok(mut out) = s.try_clone() else { return };
    for line in BufReader::new(s).lines() {
        let Ok(line) = line else { return };
        let v: Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(e) => {
                let _ = writeln!(out, "{}", json!({"erro": trf!("JSON inválido: {e}", "invalid JSON: {e}")}));
                continue;
            }
        };
        let r = if v.get("ola").is_some() {
            json!({"ok": {"build": sv.build, "clientes": sv.clients.load(Ordering::Relaxed), "pid": std::process::id()}})
        } else if v.get("sair").is_some() {
            let _ = writeln!(out, "{}", json!({"ok": true}));
            shutdown(sv, sock)
        } else if let Some(q) = v.get("quadro") {
            let q: FrameReq = serde_json::from_value(q.clone()).unwrap_or_default();
            let (head, bytes) = frame(&sv.ctx.engine, &q);
            let h = json!({"ok": head, "bytes": bytes.len()});
            if writeln!(out, "{h}").and_then(|_| out.write_all(&bytes)).is_err() {
                return;
            }
            continue;
        } else {
            let name = v["ferramenta"].as_str().unwrap_or("");
            // A fault in a tool becomes an error for the caller; the service goes on.
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| api::call(&sv.ctx, name, &v["args"])));
            match r {
                Ok(Ok(v)) => json!({"ok": v}),
                Ok(Err(e)) => json!({"erro": e}),
                Err(_) => json!({"erro": trf!("defeito interno em {name}; veja {}", "internal fault in {name}; see {}", path(false, "log").display())}),
            }
        };
        if writeln!(out, "{r}").is_err() {
            return;
        }
    }
}

// ------------------------------------------------------------------ frame for the window

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct FrameReq {
    /// Only interested in a capture after this one.
    pub depois: u64,
    pub espera_ms: u64,
    /// Span, in seconds; equal = the screen.
    pub de: f64,
    pub ate: f64,
    pub colunas: usize,
    /// Math between channels: "A+B", "A-B" or "A*B". Comes after the channels, as f32.
    pub conta: String,
    /// Also send simultaneous samples of both channels, at the end of the frame.
    pub xy: bool,
}

/// Frame header. The bytes that follow: per channel, one code per sample (`passo` = 1) or
/// minimum and maximum of each column.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FrameHead {
    pub cfg: Config,
    pub cfg_ver: u64,
    pub execucao: Run,
    pub ingles: bool,
    pub status: Value,
    pub captura: Option<FrameCap>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FrameCap {
    pub seq: u64,
    pub cfg: Config,
    pub fs: f64,
    pub amostras: usize,
    pub t_ini: f64,
    pub t_fim: f64,
    pub trigger: bool,
    pub rolando: bool,
    pub rajada: bool,
    pub conv: [Conv; 2],
    pub perdas: usize,
    /// Of the points sent: instant of the first, step in seconds, how many, and whether they are min/max pairs.
    pub p0: f64,
    pub dt: f64,
    pub n: usize,
    pub pares: bool,
    /// Unit of the math result, if it came.
    pub conta: Option<String>,
    /// How many simultaneous pairs came, and whether they are all of the span (none skipped).
    pub xy: usize,
    pub xy_inteiro: bool,
}

fn frame(e: &Engine, q: &FrameReq) -> (FrameHead, Vec<u8>) {
    let c = e.wait_seq(q.depois, Duration::from_millis(q.espera_ms.min(2000)));
    let (cfg, cfg_ver, execucao, status, cur) = {
        let g = e.lock();
        (g.cfg.clone(), g.cfg_ver, g.run, status_json(&g.status), g.cap.clone())
    };
    // Nothing new: send the current one again, the window may have changed the span.
    let c = c.or(cur);
    let mut bytes = vec![];
    let captura = c.map(|c| {
        let w = c.cfg.window();
        let (a, b) = if q.de < q.ate { (q.de, q.ate) } else { (c.cfg.tempo.posicao - w / 2.0, c.cfg.tempo.posicao + w / 2.0) };
        // one extra sample on each side, so the line reaches the border
        let r = c.range(a, b);
        let r = r.start.saturating_sub(1)..(r.end + 1).min(c.len());
        let cols = q.colunas.clamp(16, 8192);
        let (n, pares) = pack(&c, r.clone(), cols, &mut bytes);
        let conta = Src::parse(&q.conta).ok().filter(|s| !matches!(s, Src::Ch(_)) && !c.cfg.logica);
        if let Some(s) = conta {
            pack_math(&c, r.clone(), s, n, pares, &mut bytes);
        }
        let xy = if q.xy && !c.cfg.logica { r.len().min(XY_POINTS) } else { 0 };
        for ch in 0..2 {
            bytes.extend((0..xy).map(|k| c.code(ch, r.start + k * r.len() / xy)));
        }
        FrameCap {
            seq: c.seq,
            fs: c.fs,
            amostras: c.len(),
            t_ini: c.time(0.0),
            t_fim: c.time(c.len() as f64),
            trigger: c.triggered,
            rolando: c.rolling,
            rajada: c.burst,
            conv: c.conv,
            perdas: c.gaps.len(),
            p0: c.time(r.start as f64),
            dt: if n > 0 { r.len() as f64 / n as f64 / c.fs } else { 0.0 },
            n,
            pares,
            xy,
            xy_inteiro: xy == r.len(),
            conta: conta.map(|s| Wave::new(&c, s, r.start..r.start).unit),
            cfg: c.cfg.clone(),
        }
    });
    (FrameHead { cfg, cfg_ver, execucao, ingles: crate::lang::en(), status, captura }, bytes)
}

/// Returns how many points went and whether they are pairs.
fn pack(c: &Capture, r: Range<usize>, cols: usize, out: &mut Vec<u8>) -> (usize, bool) {
    let len = r.len();
    if len <= 4 * cols {
        for ch in 0..2 {
            out.extend(r.clone().map(|i| c.code(ch, i)));
        }
        return (len, false);
    }
    for ch in 0..2 {
        let bits = ch == 1 && c.cfg.logica;
        for k in 0..cols {
            let (i, j) = (r.start + k * len / cols, r.start + (k + 1) * len / cols);
            let (mut lo, mut hi) = (255u8, 0u8);
            for p in c.data[2 * i..2 * j].chunks_exact(2) {
                if bits {
                    // per bit: was always 1, was ever 1
                    (lo, hi) = (lo & p[ch], hi | p[ch]);
                } else {
                    (lo, hi) = (lo.min(p[ch]), hi.max(p[ch]));
                }
            }
            out.extend([lo, hi]);
        }
    }
    (cols, true)
}

fn pack_math(c: &Capture, r: Range<usize>, s: Src, n: usize, pares: bool, out: &mut Vec<u8>) {
    let table = |ch: usize| (0..=255u8).map(|v| c.conv[ch].volts(v) as f32).collect::<Vec<f32>>();
    let (ta, tb) = (table(0), table(1));
    let f = |i: usize| {
        let (a, b) = (ta[c.code(0, i) as usize], tb[c.code(1, i) as usize]);
        match s {
            Src::Add => a + b,
            Src::Sub => a - b,
            _ => a * b,
        }
    };
    let len = r.len();
    for k in 0..n {
        let (i, j) = (r.start + k * len / n, r.start + (k + 1) * len / n);
        if pares {
            let (lo, hi) = (i..j).map(f).fold((f32::INFINITY, f32::NEG_INFINITY), |(l, h), v| (l.min(v), h.max(v)));
            out.extend(lo.to_le_bytes());
            out.extend(hi.to_le_bytes());
        } else {
            out.extend(f(i).to_le_bytes());
        }
    }
}

fn status_json(s: &Status) -> Value {
    serde_json::to_value(s).unwrap_or_default()
}

// ------------------------------------------------------------------ client

/// The error means the service quit midway.
pub fn is_lost(e: &str) -> bool {
    e.starts_with("conexão com o serviço perdida") || e.starts_with("lost connection to the service")
}

pub struct Client {
    s: BufReader<UnixStream>,
    sim: bool,
}

impl Client {
    /// Only connects to a service that is already running.
    pub fn attach(sim: bool) -> Option<Client> {
        let s = UnixStream::connect(path(sim, "sock")).ok()?;
        Some(Client { s: BufReader::new(s), sim })
    }

    /// Connects, starting the service if needed.
    pub fn connect(sim: bool) -> Result<Client, String> {
        if let Some(mut c) = Client::attach(sim) {
            let o = c.raw(&json!({"ola": 1}))?;
            let old = o["build"].as_str() != Some(&build_id());
            // Service from an older version of the program, with nobody else: replace it.
            if old && o["clientes"].as_u64() <= Some(1) {
                let _ = c.raw(&json!({"sair": 1}));
                let t0 = Instant::now();
                while path(sim, "sock").symlink_metadata().is_ok() && t0.elapsed() < Duration::from_secs(3) {
                    std::thread::sleep(Duration::from_millis(50));
                }
                std::thread::sleep(Duration::from_millis(500));
            } else {
                return Ok(c);
            }
        }
        spawn(sim)?;
        let t0 = Instant::now();
        while t0.elapsed() < Duration::from_secs(5) {
            if let Some(c) = Client::attach(sim) {
                return Ok(c);
            }
            std::thread::sleep(Duration::from_millis(30));
        }
        let log = std::fs::read_to_string(path(sim, "log")).unwrap_or_default();
        Err(trf!("o serviço não iniciou: {}", "the service did not start: {}", log.lines().last().unwrap_or(tr!("sem registro", "no log"))))
    }

    fn line(&mut self, v: &Value) -> Result<Value, String> {
        let lost = |e: std::io::Error| trf!("conexão com o serviço perdida: {e}", "lost connection to the service: {e}");
        writeln!(self.s.get_mut(), "{v}").map_err(lost)?;
        let mut l = String::new();
        if self.s.read_line(&mut l).map_err(lost)? == 0 {
            return Err(tr!("conexão com o serviço perdida", "lost connection to the service").into());
        }
        serde_json::from_str(&l).map_err(|e| trf!("resposta inválida do serviço: {e}", "invalid answer from the service: {e}"))
    }

    fn raw(&mut self, v: &Value) -> Result<Value, String> {
        let r = self.line(v)?;
        match r.get("ok") {
            Some(o) => Ok(o.clone()),
            None => Err(r["erro"].as_str().unwrap_or(tr!("erro desconhecido", "unknown error")).into()),
        }
    }

    pub fn call(&mut self, tool: &str, args: &Value) -> Result<Value, String> {
        let req = json!({"ferramenta": tool, "args": args});
        match self.raw(&req) {
            // The service quit midway: reconnect once.
            Err(e) if is_lost(&e) => {
                *self = Client::connect(self.sim)?;
                self.raw(&req)
            }
            r => r,
        }
    }

    pub fn stop(&mut self) -> Result<(), String> {
        self.raw(&json!({"sair": 1})).map(|_| ())
    }

    pub fn frame(&mut self, q: &FrameReq) -> Result<(FrameHead, Vec<u8>), String> {
        let r = self.line(&json!({"quadro": q}))?;
        let n = r["bytes"].as_u64().ok_or(tr!("quadro sem tamanho", "frame without a size"))? as usize;
        let mut b = vec![0; n];
        self.s.read_exact(&mut b).map_err(|e| trf!("conexão com o serviço perdida: {e}", "lost connection to the service: {e}"))?;
        let h = FrameHead::deserialize(&r["ok"]).map_err(|e| trf!("quadro inválido: {e}", "invalid frame: {e}"))?;
        Ok((h, b))
    }
}

fn spawn(sim: bool) -> Result<(), String> {
    static N: AtomicU64 = AtomicU64::new(0);
    N.fetch_add(1, Ordering::Relaxed);
    let dir = runtime_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let log = user_file().create(true).write(true).truncate(true).open(path(sim, "log")).map_err(|e| e.to_string())?;
    // After a rebuild Linux shows the running executable as "… (deleted)".
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let exe = PathBuf::from(exe.to_string_lossy().trim_end_matches(" (deleted)"));
    let mut c = std::process::Command::new(exe);
    c.arg("servico");
    if sim {
        c.arg("--simular");
    }
    detach(&mut c);
    let mut child = c
        .current_dir("/")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(log)
        .spawn()
        .map_err(|e| trf!("não consegui iniciar o serviço: {e}", "could not start the service: {e}"))?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}
