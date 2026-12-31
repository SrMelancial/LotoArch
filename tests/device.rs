//! Tests with the OSC482F plugged in and a 1 kHz, 50 %, 0 to 1 V wave on channel B:
//! `cargo test --test device -- --ignored --test-threads=1`
use lotoarch::config::Config;
use lotoarch::engine::{Engine, UserCals};
use lotoarch::measure::{Analysis, Src, Wave};
use lotoarch::source::UsbSource;
use serde_json::json;
use std::time::Duration;

const S: Duration = Duration::from_secs(1);

#[test]
#[ignore]
fn aparelho_real() {
    let cfg = Config::default().merged(&json!({"trigger": {"fonte": "B", "nivel": 0.5}, "tempo": {"escala": "500us"}, "B": {"escala": "200m"}})).unwrap();
    let e = Engine::start(cfg, UserCals::default(), Box::new(|| UsbSource::open().map(|s| Box::new(s) as _)));
    let show = |nome: &str, chaves: &[&str]| {
        let c = e.wait_new(10 * S, S).unwrap_or_else(|x| panic!("{nome}: {x:?} {:?}", e.lock().status));
        println!("{nome}: {} MS/s, {} amostras, trigger={}, rajadas={}", c.fs / 1e6, c.len(), c.triggered, c.bursts);
        let a = Analysis::new(Wave::new(&c, Src::Ch(1), c.screen()));
        for k in chaves {
            let r = a.get(k, Src::Ch(1));
            println!("   {k:12} {:>12}  n={} {}", r.text(), r.n, r.motivo.unwrap_or_default());
        }
        c
    };
    show("4 MS/s", &["frequencia", "duty", "vpp", "vamp", "vmedia_ciclo", "subida"]);
    e.configure(|c| c.merged(&json!({"tempo": {"escala": "50ms", "amostragem": "4M"}, "trigger": {"modo": "normal"}}))).unwrap();
    let c = show("500 ms de tela", &["frequencia", "duty"]);
    assert!(c.gaps.is_empty() && e.lock().status.lacunas == 0, "{:?}", e.lock().status);
    let a = Analysis::new(Wave::new(&c, Src::Ch(1), c.screen()));
    let p = a.get("periodo", Src::Ch(1));
    assert!(p.n > 480 && (p.max.unwrap() - p.min.unwrap()) < 2e-6, "{p:?}");
    e.configure(|c| c.merged(&json!({"tempo": {"escala": "500ns", "amostragem": "auto"}}))).unwrap();
    let c = show("48 MS/s subida", &["subida", "vamp", "sobressinal"]);
    assert!(c.burst && c.triggered);
    e.configure(|c| c.merged(&json!({"trigger": {"borda": "descida"}}))).unwrap();
    show("48 MS/s descida", &["descida"]);
    println!("{:?}", e.lock().status);
    e.quit();
    std::thread::sleep(Duration::from_millis(300));
}
