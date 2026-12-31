//! The real program, with the simulated source: service, CLI and MCP in separate processes.
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};

const EXE: &str = env!("CARGO_BIN_EXE_lotoarch");

struct Env(std::path::PathBuf);
impl Env {
    fn new(n: &str) -> Env {
        let d = std::env::temp_dir().join(format!("lotoarch-servico-{n}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        Env(d)
    }
    fn cmd(&self, args: &[&str]) -> Command {
        let mut c = Command::new(EXE);
        c.args(args).arg("--simular").env("LOTOARCH_SOQUETE_DIR", &self.0).env("LOTOARCH_CONFIG", self.0.join("cfg")).current_dir(&self.0);
        c
    }
    fn json(&self, args: &[&str]) -> (i32, Value) {
        let o = self.cmd(args).arg("--json").output().unwrap();
        (o.status.code().unwrap(), serde_json::from_slice(&o.stdout).unwrap_or_else(|_| panic!("{args:?}: {o:?}")))
    }
}
impl Drop for Env {
    fn drop(&mut self) {
        let _ = self.cmd(&["encerrar"]).output();
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn cli_starts_the_service_and_keeps_state() {
    let e = Env::new("cli");
    let (c, v) = e.json(&["auto"]);
    assert_eq!(c, 0, "{v}");
    assert!((v["frequencia"].as_f64().unwrap() - 20e3).abs() < 50.0, "{v}");
    // dead time of the simulated PWM: A falls at 25 µs, B rises at 26 µs
    let (c, v) = e.json(&["configurar", "tempo.escala=2us", "trigger.fonte=A", "trigger.borda=descida", "trigger.nivel=1.65"]);
    assert_eq!((c, v["aquisicao"]["modo"].as_str()), (0, Some("rajada")), "{v}");
    let (_, v) = e.json(&["medir", "canal=A", "medidas=atraso_ds", "capturas=5"]);
    let m = &v["medidas"][0];
    assert!((m["valor"].as_f64().unwrap() - 1e-6).abs() < 30e-9 && m["n"] == 5, "{v}");
    // the settings survive the end of the service
    e.cmd(&["encerrar"]).output().unwrap();
    std::thread::sleep(std::time::Duration::from_millis(700));
    assert_eq!(e.json(&["estado"]).1["configuracao"]["tempo"]["escala"], 2e-6);
    let (c, v) = e.json(&["imagem", "arquivo=tela.png"]);
    assert_eq!(c, 0, "{v}");
    assert!(std::fs::read(e.0.join("tela.png")).unwrap().starts_with(b"\x89PNG"));
    let (c, v) = e.json(&["salvar", "arquivo=onda.csv"]);
    let csv = std::fs::read_to_string(e.0.join("onda.csv")).unwrap();
    assert_eq!((c, csv.lines().count()), (0, v["amostras"].as_u64().unwrap() as usize + 2));
    assert_eq!(e.json(&["medir", "canal=Z"]).0, 1);
    assert_eq!(e.cmd(&["nada"]).output().unwrap().status.code(), Some(2));
}

#[test]
fn mcp_session_and_many_clients() {
    let e = Env::new("mcp");
    let mut p = e.cmd(&["mcp"]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    let mut out = BufReader::new(p.stdout.take().unwrap());
    let mut input = p.stdin.take().unwrap();
    let mut ask = |v: Value| -> Value {
        writeln!(input, "{v}").unwrap();
        let mut l = String::new();
        out.read_line(&mut l).unwrap();
        serde_json::from_str(&l).unwrap()
    };
    ask(json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18"}}));
    let mut call = |n: &str, a: Value| ask(json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": n, "arguments": a}}))["result"].clone();
    let r = call("configurar", json!({"tempo": {"escala": "20us"}, "trigger": {"nivel": 1.6}}));
    assert_eq!(r["isError"], false, "{r}");
    let r = call("imagem", json!({"largura": 640, "altura": 360}));
    assert_eq!(r["content"][0]["mimeType"], "image/png", "{r}");
    // the CLI sees the same settings, with MCP still connected; and four at once do not disturb each other
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| {
                let (c, v) = e.json(&["medir", "canal=A", "medidas=freq"]);
                assert!(c == 0 && (v["medidas"][0]["valor"].as_f64().unwrap() - 20e3).abs() < 200.0, "{v}");
            });
        }
    });
    assert_eq!(e.json(&["estado"]).1["configuracao"]["tempo"]["escala"], 2e-5);
    // the service disappears: MCP recovers by itself
    e.cmd(&["encerrar"]).output().unwrap();
    std::thread::sleep(std::time::Duration::from_millis(700));
    let r = call("estado", json!({}));
    assert_eq!(r["isError"], false, "{r}");
    drop(input);
    let _ = p.wait();
}

#[test]
fn everything_in_english() {
    let e = Env::new("en");
    let text = |args: &[&str]| {
        let o = e.cmd(args).output().unwrap();
        String::from_utf8_lossy(&o.stdout).to_string() + &String::from_utf8_lossy(&o.stderr)
    };
    assert_eq!(e.json(&["idioma"]).1["lingua"], "en", "English is the default");
    assert_eq!(e.json(&["idioma", "lingua=xx"]).0, 1);
    assert_eq!(e.json(&["idioma", "lingua=pt"]).1["lingua"], "pt");
    assert!(text(&["ajuda"]).contains("abre a janela"));
    assert_eq!(e.json(&["idioma", "lingua=en"]).1["lingua"], "en");
    // words that only exist in Portuguese; argument and option names stay the same
    let clean = |t: &str| {
        for w in ["ção", "ções", "ão ", "não", "nção", "também", "máximo", "média", "padrão", " você", " uma ", " para ", " dos ", " das ", " que ", " com "] {
            assert!(!t.contains(w), "{w:?} em: {t}");
        }
    };
    let help = text(&["ajuda"]);
    clean(&help.replace("textos em português", ""));
    let tools: Vec<&str> = help.lines().filter(|l| l.starts_with("  ") && !l.starts_with("   ") && !l.contains("lotoarch")).filter_map(|l| l.split_whitespace().next()).collect();
    assert!(tools.len() >= 15, "{tools:?}");
    for t in &tools {
        clean(&text(&["ajuda", t]));
    }
    for a in [
        &["medir", "canal=Z"][..], &["medir", "medidas=xyz"], &["medir", "nada=1"], &["configurar", "A.nada=1"], &["configurar", "tempo.escala=99"], &["configurar", "trigger.tipo=x"],
        &["espectro", "janela=x"], &["decodificar", "protocolo=x"], &["gerador", "ligado=sim", "forma=x"], &["calibrar", "acao=x"], &["configuracoes", "acao=x"], &["nada"],
    ] {
        clean(&text(a));
    }
    assert!(text(&["medir", "canal=Z"]).starts_with("error: "));
    clean(&text(&["medir", "medidas=todas"]));
    clean(&text(&["estado"]));
    // MCP speaks the same language
    let mut p = e.cmd(&["mcp"]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    writeln!(p.stdin.as_mut().unwrap(), "{}", json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"})).unwrap();
    let mut l = String::new();
    BufReader::new(p.stdout.as_mut().unwrap()).read_line(&mut l).unwrap();
    clean(&l);
    let _ = (p.kill(), p.wait());
    // and the choice survives the service
    assert_eq!(e.json(&["idioma", "lingua=pt"]).0, 0);
    e.cmd(&["encerrar"]).output().unwrap();
    std::thread::sleep(std::time::Duration::from_millis(700));
    assert_eq!(e.json(&["idioma"]).1["lingua"], "pt");
}
