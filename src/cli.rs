//! Command line: `lotoarch <tool> key=value…`. The tools are the same as in MCP.

use crate::lang::pick;
use crate::{tr, trf};
use crate::api::{Tool, TOOLS};
use crate::service::Client;
use serde_json::{json, Map, Value};

pub fn help() -> String {
    let mut s = String::from(tr!(
        "LotoArch: osciloscópio LOTO OSC482F\n\n\
         uso: lotoarch                          abre a janela\n     \
              lotoarch <ferramenta> [chave=valor…]\n     \
              lotoarch ajuda <ferramenta>       explica os argumentos\n     \
              lotoarch mcp                      servidor MCP (stdio)\n     \
              lotoarch servico | encerrar       serviço que controla o aparelho (inicia sozinho)\n\n\
         opções: --json      resposta completa em JSON\n         \
                 --simular   sem aparelho: PWM complementar de 20 kHz, com tempo morto de 1 µs\n\n\
         ferramentas:\n",
        "LotoArch: LOTO OSC482F oscilloscope\n\n\
         usage: lotoarch                        opens the window\n       \
                lotoarch <tool> [key=value…]\n       \
                lotoarch ajuda <tool>           help: explains the arguments\n       \
                lotoarch mcp                    MCP server (stdio)\n       \
                lotoarch servico | encerrar     service that drives the device (starts by itself) | shut it down\n\n\
         options: --json      full answer as JSON\n          \
                  --simular   no device: complementary 20 kHz PWM with 1 µs dead time\n\n\
         tools:\n"
    ));
    for t in TOOLS {
        s += &format!("  {:15} {}\n", t.name, pick(t.desc).split(". ").next().unwrap_or("").trim_end_matches('.'));
    }
    s += tr!("\nexemplos:\n", "\nexamples:\n");
    s += "  lotoarch auto\n  lotoarch configurar A.ponta=10 A.escala=5 tempo.escala=20us trigger.nivel=6\n  \
          lotoarch medir canal=A medidas=freq,duty,vpp\n  lotoarch medir medidas=atraso_ds canal=A canal_b=B capturas=50\n  ";
    s += tr!("lotoarch imagem arquivo=tela.png\n  lotoarch idioma lingua=en        texts in English\n", "lotoarch imagem arquivo=screen.png\n  lotoarch idioma lingua=pt        textos em português\n");
    s
}
fn tool_help(t: &Tool) -> String {
    let mut s = format!("{}\n\n{}\n", t.name, pick(t.desc));
    if !t.args.is_empty() {
        s += tr!("\nargumentos:\n", "\narguments:\n");
        for (n, ty, d) in t.args {
            let ty = match *ty {
                "texto" => tr!("texto", "text"),
                "numero" | "número" => tr!("número", "number"),
                "inteiro" => tr!("inteiro", "integer"),
                "sim_nao" | "sim/não" => tr!("sim/não", "sim/nao = yes/no"),
                "objeto" => tr!("objeto", "object"),
                o => o,
            };
            s += &format!("  {n:14} ({ty}) {}\n", pick(d));
        }
    }
    s
}

/// `A.escala=500m` → {"A": {"escala": "500m"}}. Also accepts a whole JSON object.
pub fn parse_args(args: &[String]) -> Result<Value, String> {
    let mut root = Map::new();
    for a in args {
        if a.starts_with('{') {
            let v: Value = serde_json::from_str(a).map_err(|e| trf!("JSON inválido: {e}", "invalid JSON: {e}"))?;
            if let Value::Object(m) = v {
                root.extend(m);
            }
            continue;
        }
        let (k, v) = a.split_once('=').ok_or_else(|| trf!("não entendi \"{a}\"; escreva chave=valor", "did not understand \"{a}\"; write key=value"))?;
        match k.split_once('.') {
            Some((p, k)) => {
                let o = root.entry(p.to_string()).or_insert_with(|| json!({}));
                o.as_object_mut().ok_or_else(|| trf!("{p} foi dado de dois jeitos", "{p} was given in two ways"))?.insert(k.into(), json!(v));
            }
            None => {
                root.insert(k.into(), json!(v));
            }
        }
    }
    Ok(Value::Object(root))
}

/// The service runs in another folder: complete the relative path here.
pub fn absolute_file(args: &mut Value) {
    if let Some(f) = args.get("arquivo").and_then(|v| v.as_str())
        && let Ok(p) = std::path::absolute(f)
    {
        args["arquivo"] = json!(p);
    }
}

/// Returns the exit code: 0 ok, 1 tool error, 2 wrong usage.
pub fn run(tool: &str, rest: &[String], sim: bool, as_json: bool) -> i32 {
    if !TOOLS.iter().any(|t| t.name == tool) {
        eprintln!("{}\n\n{}", trf!("\"{tool}\" não existe.", "\"{tool}\" does not exist."), help());
        return 2;
    }
    let mut args = match parse_args(rest) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("{e}");
            return 2;
        }
    };
    absolute_file(&mut args);
    match Client::connect(sim).and_then(|mut c| c.call(tool, &args)) {
        Ok(v) => {
            if as_json {
                println!("{}", serde_json::to_string_pretty(&v).unwrap_or_default());
            } else {
                print!("{}", human(tool, &v));
            }
            0
        }
        Err(e) => {
            if as_json {
                println!("{}", json!({"erro": e}));
            } else {
                eprintln!("{}: {e}", tr!("erro", "error"));
            }
            1
        }
    }
}

pub fn explain(tool: Option<&String>) -> i32 {
    match tool.map(|t| (t, TOOLS.iter().find(|x| x.name == t.as_str()))) {
        None => print!("{}", help()),
        Some((_, Some(t))) => print!("{}", tool_help(t)),
        Some((n, None)) => {
            eprintln!("{}\n\n{}", trf!("\"{n}\" não existe.", "\"{n}\" does not exist."), help());
            return 2;
        }
    }
    0
}

/// Text to read in the terminal.
fn human(tool: &str, v: &Value) -> String {
    let mut s = String::new();
    if tool == "medir" {
        for m in v["medidas"].as_array().into_iter().flatten() {
            let g = |k: &str| m[k].as_str().unwrap_or("").to_string();
            let n = m["n"].as_u64().unwrap_or(0);
            let unit = g("unidade");
            let range = match (m["min"].as_f64(), m["max"].as_f64()) {
                (Some(a), Some(b)) => format!("  {} … {}", crate::measure::fmt(a, &unit), crate::measure::fmt(b, &unit)),
                _ => String::new(),
            };
            s += &format!("{:5} {:14} {:>12}  n={n}{range}", g("fonte"), g("nome"), g("texto"));
            if let Some(w) = m["motivo"].as_str() {
                s += &format!("  ({w})");
            }
            s.push('\n');
            for a in m["avisos"].as_array().into_iter().flatten() {
                s += &format!("      ! {}\n", a.as_str().unwrap_or(""));
            }
        }
        for a in v["avisos"].as_array().into_iter().flatten() {
            s += &format!("! {}\n", a.as_str().unwrap_or(""));
        }
        return s;
    }
    let mut v = v.clone();
    let mut warn = vec![];
    if let Some(o) = v.as_object_mut() {
        o.remove("png_base64");
        if let Some(Value::Array(a)) = o.remove("avisos") {
            warn = a;
        }
    }
    tree(&v, "", 0, &mut s);
    for a in warn {
        s += &format!("! {}\n", a.as_str().unwrap_or(""));
    }
    s
}

/// Unit of each number, by its name and by what contains it.
fn unit(parent: &str, k: &str) -> Option<&'static str> {
    Some(match (parent, k) {
        ("A" | "B", "escala") => "V/div",
        ("tempo", "escala") => "s/div",
        ("tempo", "posicao") => "s",
        ("A" | "B", "posicao" | "min" | "max") => "V",
        (_, "nivel" | "nivel_baixo" | "nivel_continuo" | "vrms") => "V",
        (_, "tempo_min" | "tempo_max" | "holdoff" | "tela_s" | "de" | "ate" | "idade_s" | "t" | "fim") => "s",
        (_, "taxa") => "S/s",
        (_, "frequencia" | "fundamental" | "resolucao_hz" | "maximo_hz" | "faixa_hz") => "Hz",
        (_, "baud") => "baud",
        _ => return None,
    })
}

fn flat(parent: &str, k: &str, v: &Value) -> String {
    match v {
        Value::String(t) if t.is_empty() => "-".into(),
        Value::String(t) => t.clone(),
        Value::Bool(b) => if *b { tr!("sim", "yes") } else { tr!("nao", "no") }.into(),
        Value::Null => match k {
            "faixa" | "amostragem" => "auto".into(),
            _ => "-".into(),
        },
        Value::Number(n) => match (unit(parent, k), n.as_f64()) {
            (Some(u), Some(x)) => crate::units::format(x, u, 5),
            (None, Some(x)) if n.is_f64() => format!("{x}"),
            _ => n.to_string(),
        },
        Value::Array(a) => a.iter().map(|x| flat(parent, k, x)).collect::<Vec<_>>().join(" "),
        Value::Object(m) => m.iter().map(|(q, v)| format!("{q}={}", flat(k, q, v))).collect::<Vec<_>>().join("  "),
    }
}

/// One line per part; nested objects become "key=value" on the same line.
fn tree(v: &Value, name: &str, ind: usize, s: &mut String) {
    let pad = "  ".repeat(ind);
    let Value::Object(m) = v else {
        s.push_str(&format!("{pad}{}\n", flat("", name, v)));
        return;
    };
    for (k, v) in m {
        match v {
            Value::Object(o) if o.values().any(|x| x.is_object()) => {
                s.push_str(&format!("{pad}{k}:\n"));
                tree(v, k, ind + 1, s);
            }
            Value::Array(a) if a.iter().any(|x| x.is_object() || x.is_array()) => {
                s.push_str(&format!("{pad}{k}:\n"));
                for x in a {
                    s.push_str(&format!("{pad}  {}\n", flat(k, "", x)));
                }
            }
            _ => s.push_str(&format!("{pad}{k}: {}\n", flat(name, k, v))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn readable_text() {
        let v = json!({"avisos": ["cuidado"], "configuracao": {"A": {"escala": 0.5, "faixa": null}, "tempo": {"escala": 2e-5}}, "ligado": true});
        assert_eq!(human("configurar", &v), "configuracao:\n  A: escala=500 mV/div  faixa=auto\n  tempo: escala=20 µs/div\nligado: sim\n! cuidado\n");
    }
    #[test]
    fn dotted_keys() {
        let a: Vec<String> = ["A.escala=500m", "A.ponta=10", "trigger.nivel=-0.5", "canal=A,B"].map(String::from).into();
        assert_eq!(parse_args(&a).unwrap(), json!({"A": {"escala": "500m", "ponta": "10"}, "trigger": {"nivel": "-0.5"}, "canal": "A,B"}));
        assert!(parse_args(&["solto".into()]).unwrap_err().contains("chave=valor"));
        assert!(parse_args(&["A=1".into(), "A.x=2".into()]).is_err());
    }
}
