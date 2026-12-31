//! MCP server over stdin/stdout: one JSON-RPC message per line.

use crate::{tr, trf};
use crate::api::{schema, INSTRUCTIONS, TOOLS};
use crate::cli::absolute_file;
use crate::service::Client;
use serde_json::{json, Value};
use std::io::{BufRead, Write};

const VERSIONS: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

pub fn run(sim: bool) {
    let mut client: Option<Client> = None;
    let mut call = |name: &str, args: &Value| -> Result<Value, String> {
        if client.is_none() {
            client = Some(Client::connect(sim)?);
        }
        let r = client.as_mut().ok_or(tr!("sem serviço", "no service"))?.call(name, args);
        if r.as_ref().is_err_and(|e| crate::service::is_lost(e)) {
            client = None;
        }
        r
    };
    let mut out = std::io::stdout();
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        // the language may have been changed in the window
        crate::lang::load();
        if let Some(r) = handle(&line, &mut call)
            && writeln!(out, "{r}").and_then(|_| out.flush()).is_err()
        {
            break;
        }
    }
}

fn handle(line: &str, call: &mut dyn FnMut(&str, &Value) -> Result<Value, String>) -> Option<Value> {
    let err = |id: Value, code: i64, m: String| Some(json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": m}}));
    let Ok(msg) = serde_json::from_str::<Value>(line) else { return err(Value::Null, -32700, tr!("JSON inválido", "invalid JSON").into()) };
    // no id means notification: no answer
    let id = msg.get("id").cloned()?;
    let p = &msg["params"];
    let result = match msg["method"].as_str().unwrap_or("") {
        "initialize" => {
            let want = p["protocolVersion"].as_str().unwrap_or("");
            json!({
                "protocolVersion": if VERSIONS.contains(&want) { want } else { VERSIONS[0] },
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "lotoarch", "version": env!("CARGO_PKG_VERSION")},
                "instructions": crate::lang::pick(INSTRUCTIONS),
            })
        }
        "ping" => json!({}),
        "tools/list" => json!({"tools": TOOLS.iter().map(|t| json!({"name": t.name, "description": crate::lang::pick(t.desc), "inputSchema": schema(t)})).collect::<Vec<_>>()}),
        "tools/call" => {
            let name = p["name"].as_str().unwrap_or("");
            if !TOOLS.iter().any(|t| t.name == name) {
                return err(id, -32602, trf!("ferramenta \"{name}\" não existe", "tool \"{name}\" does not exist"));
            }
            let mut args = p.get("arguments").cloned().unwrap_or(json!({}));
            absolute_file(&mut args);
            match call(name, &args) {
                Ok(mut v) => {
                    let mut content = vec![];
                    // The image goes as an image, even when it was also written to a file.
                    let mut png = v.as_object_mut().and_then(|o| o.remove("png_base64"));
                    if name == "imagem" && png.is_none() {
                        png = v["arquivo"].as_str().and_then(|f| std::fs::read(f).ok()).map(|b| json!(crate::api::base64(&b)));
                    }
                    if let Some(d) = png {
                        content.push(json!({"type": "image", "data": d, "mimeType": "image/png"}));
                    }
                    content.push(json!({"type": "text", "text": v.to_string()}));
                    json!({"content": content, "isError": false})
                }
                Err(e) => json!({"content": [{"type": "text", "text": e}], "isError": true}),
            }
        }
        m => return err(id, -32601, trf!("método desconhecido: {m}", "unknown method: {m}")),
    };
    Some(json!({"jsonrpc": "2.0", "id": id, "result": result}))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn ask(v: Value) -> Option<Value> {
        handle(&v.to_string(), &mut |n, a| match n {
            "imagem" => Ok(json!({"png_base64": "AAAA", "largura": 10})),
            "medir" => Err("nenhum evento".into()),
            _ => Ok(a.clone()),
        })
    }
    #[test]
    fn protocol() {
        let r = ask(json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18"}})).unwrap();
        assert_eq!(r["result"]["protocolVersion"], "2025-06-18");
        assert!(ask(json!({"jsonrpc": "2.0", "method": "notifications/initialized"})).is_none());
        let r = ask(json!({"id": 2, "method": "tools/list"})).unwrap();
        let t = r["result"]["tools"].as_array().unwrap();
        assert!(t.len() >= 16 && t.iter().all(|t| t["inputSchema"]["type"] == "object" && !t["description"].as_str().unwrap().is_empty()));
        assert_eq!(ask(json!({"id": 3, "method": "x"})).unwrap()["error"]["code"], -32601);
        assert_eq!(handle("lixo", &mut |_, _| Ok(json!({}))).unwrap()["error"]["code"], -32700);
    }
    #[test]
    fn calls() {
        let c = |n: &str, a: Value| ask(json!({"id": 1, "method": "tools/call", "params": {"name": n, "arguments": a}})).unwrap();
        let r = c("imagem", json!({}));
        assert_eq!((r["result"]["content"][0]["type"].as_str(), r["result"]["content"][1]["text"].as_str()), (Some("image"), Some("{\"largura\":10}")));
        let r = c("medir", json!({}));
        assert_eq!((r["result"]["isError"].as_bool(), r["result"]["content"][0]["text"].as_str()), (Some(true), Some("nenhum evento")));
        assert_eq!(c("nada", json!({}))["error"]["code"], -32602);
        // relative path becomes absolute
        let full = json!({"arquivo": std::path::absolute("x.csv").unwrap()}).to_string();
        assert_eq!(c("salvar", json!({"arquivo": "x.csv"}))["result"]["content"][0]["text"].as_str(), Some(full.as_str()));
    }
}
