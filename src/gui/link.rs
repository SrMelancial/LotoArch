//! Talks to the service on three threads: frames, commands and periodic requests. The window never waits.

use crate::tr;
use crate::service::{Client, FrameHead, FrameReq};
use serde_json::{json, Value};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

#[derive(Default)]
pub struct Shared {
    pub frame: Option<Arc<Frame>>,
    /// Failed to connect to the service.
    pub error: Option<String>,
    pub req: FrameReq,
    /// (tag, result) of the commands, for the window to show.
    pub replies: Vec<(String, Result<Value, String>)>,
    /// Periodic requests: (tag, tool, arguments).
    pub polls: Vec<(String, String, Value)>,
    pub polled: std::collections::HashMap<String, Result<Value, String>>,
    /// Commands still without an answer.
    pub pending: usize,
}

pub struct Frame {
    pub head: FrameHead,
    pub bytes: Vec<u8>,
}

impl Frame {
    /// Codes of one channel: one per point, or minimum and maximum pairs.
    pub fn codes(&self, ch: usize) -> &[u8] {
        let Some(c) = &self.head.captura else { return &[] };
        let k = if c.pares { 2 * c.n } else { c.n };
        self.bytes.get(ch * k..(ch + 1) * k).unwrap_or(&[])
    }
    pub fn math(&self) -> Vec<f32> {
        let Some(c) = &self.head.captura else { return vec![] };
        let k = if c.pares { 2 * c.n } else { c.n };
        let end = if c.conta.is_some() { 6 * k } else { 2 * k };
        self.bytes.get(2 * k..end).unwrap_or(&[]).chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect()
    }
}

impl Frame {
    /// Simultaneous samples of both channels (they come at the end).
    pub fn xy(&self) -> (&[u8], &[u8]) {
        let n = self.head.captura.as_ref().map(|c| c.xy).unwrap_or(0);
        self.bytes.get(self.bytes.len().saturating_sub(2 * n)..).unwrap_or(&[]).split_at_checked(n).unwrap_or((&[], &[]))
    }
}

pub struct Link {
    shared: Arc<Mutex<Shared>>,
    tx: Sender<(String, String, Value)>,
}

impl Link {
    pub fn new(ctx: eframe::egui::Context, sim: bool) -> Link {
        let shared = Arc::new(Mutex::new(Shared::default()));
        let (tx, rx) = channel();
        let (s, c) = (shared.clone(), ctx.clone());
        std::thread::spawn(move || frames(&s, &c, sim));
        let (s, c) = (shared.clone(), ctx.clone());
        std::thread::spawn(move || commands(&s, &c, sim, rx));
        let s = shared.clone();
        std::thread::spawn(move || polls(&s, &ctx, sim));
        Link { shared, tx }
    }
    pub fn lock(&self) -> MutexGuard<'_, Shared> {
        lock(&self.shared)
    }
    /// Result of something done in the window itself.
    pub fn note(shared: &Arc<Mutex<Shared>>, tag: &str, r: Result<Value, String>) {
        lock(shared).replies.push((tag.into(), r));
    }
    pub fn shared(&self) -> Arc<Mutex<Shared>> {
        self.shared.clone()
    }
    pub fn send(&self, tag: &str, tool: &str, args: Value) {
        self.lock().pending += 1;
        let _ = self.tx.send((tag.into(), tool.into(), args));
    }
}

fn lock(s: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    s.lock().unwrap_or_else(|p| p.into_inner())
}

/// Only this thread starts the service; the others wait for it to appear.
fn frames(s: &Mutex<Shared>, ctx: &eframe::egui::Context, sim: bool) {
    let mut client: Option<Client> = None;
    let mut last = FrameReq::default();
    loop {
        if client.is_none() {
            match Client::connect(sim) {
                Ok(c) => {
                    client = Some(c);
                    last = FrameReq::default();
                    lock(s).error = None;
                }
                Err(e) => {
                    lock(s).error = Some(e);
                    ctx.request_repaint();
                    std::thread::sleep(Duration::from_secs(1));
                    continue;
                }
            }
        }
        let mut q = lock(s).req.clone();
        // same request as before: wait for news
        q.depois = last.depois;
        q.espera_ms = if serde_json::to_value(&q).ok() == serde_json::to_value(&last).ok() { 120 } else { 0 };
        let Some(c) = client.as_mut() else { continue };
        match c.frame(&q) {
            Ok((head, bytes)) => {
                last = FrameReq { depois: head.captura.as_ref().map(|c| c.seq).unwrap_or(0), espera_ms: 120, ..q };
                lock(s).frame = Some(Arc::new(Frame { head, bytes }));
                ctx.request_repaint();
                // 120 frames per second are enough
                std::thread::sleep(Duration::from_millis(8));
            }
            Err(e) => {
                lock(s).error = Some(e);
                client = None;
                std::thread::sleep(Duration::from_millis(300));
            }
        }
    }
}

fn call(client: &mut Option<Client>, sim: bool, tool: &str, args: &Value) -> Result<Value, String> {
    if client.is_none() {
        *client = Some(Client::attach(sim).ok_or(tr!("o serviço ainda não respondeu", "the service has not answered yet"))?);
    }
    let r = client.as_mut().map(|c| c.call(tool, args)).unwrap_or_else(|| Err(tr!("sem serviço", "no service").into()));
    if r.as_ref().is_err_and(|e| crate::service::is_lost(e)) {
        *client = None;
    }
    r
}

fn commands(s: &Mutex<Shared>, ctx: &eframe::egui::Context, sim: bool, rx: Receiver<(String, String, Value)>) {
    let mut client = None;
    let mut next = None;
    loop {
        let Some((tag, tool, mut args)) = next.take().or_else(|| rx.recv().ok()) else { return };
        let mut n = 1;
        // dragging produces many settings in a row: merge them and send the last of each part
        while tool == "configurar" {
            match rx.try_recv() {
                Ok((_, t, a)) if t == "configurar" => {
                    if let (Some(x), Value::Object(y)) = (args.as_object_mut(), a) {
                        x.extend(y);
                    }
                    n += 1;
                }
                Ok(o) => {
                    next = Some(o);
                    break;
                }
                Err(_) => break,
            }
        }
        let r = call(&mut client, sim, &tool, &args);
        let mut g = lock(s);
        g.pending = g.pending.saturating_sub(n);
        g.replies.push((tag, r));
        drop(g);
        ctx.request_repaint();
    }
}

fn polls(s: &Mutex<Shared>, ctx: &eframe::egui::Context, sim: bool) {
    let mut client = None;
    loop {
        let list = lock(s).polls.clone();
        for (tag, tool, mut args) in list {
            args["nova"] = json!(false);
            let r = call(&mut client, sim, &tool, &args);
            lock(s).polled.insert(tag, r);
        }
        ctx.request_repaint();
        std::thread::sleep(Duration::from_millis(150));
    }
}
