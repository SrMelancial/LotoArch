//! The single list of tools: it is what the CLI, MCP and the window call.

use crate::{tr, trf};
use crate::config::{channel, Config, Sweep, CH, VDIV};
use crate::decode::{self, Digital, Parity};
use crate::dsp::{self, Average, Harmonic, Peak, Spectrum, Window};
use crate::engine::{Capture, Conv, Engine, Run, WaitError};
use crate::measure::{self, Analysis, Reading, Src, Wave};
use crate::proto::{gen_cmds, GenShape, Rate, GEN_OFF};
use crate::store::Store;
use crate::units::{self, format as si};
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub struct Tool {
    pub name: &'static str,
    pub desc: &'static str,
    /// (name, type, explanation). Type: "texto" (text), "numero" (number), "sim/nao" (bool), "objeto" (object), "inteiro" (integer).
    pub args: &'static [(&'static str, &'static str, &'static str)],
}

pub const INSTRUCTIONS: &str = "Osciloscópio USB LOTO OSC482F (2 canais, 8 bits, 20 MHz).\n\
Comece por `estado`; `auto` ajusta tudo a um sinal desconhecido. Depois `configurar`, e `medir` ou `imagem`.\n\
Números aceitam prefixo: \"500m\", \"100us\", \"20k\". Tensões e escalas já contam a ponta.\n\
Dois modos, escolhidos por tempo.escala: até 4 µs/div usa rajadas de 48 MS/s com 42,7 µs (bordas, tempo morto, sinal que se \
repete); acima disso o fluxo é contínuo, até 4 MS/s, e nenhum evento se perde (evento raro, captura longa).\n\
Quando `valor` vem nulo, leia `motivo`: não há medida, não é zero. Leia também `avisos` (saturação, perda, sem trigger).\n\
LIMITES: a entrada vai a ±5 V (±50 V com ponta 10x). O terra da ponta é o terra do computador: nunca o ligue a um ponto \
com tensão. O aparelho não tem trigger próprio: em 48 MS/s, um evento raro quase sempre escapa.|USB oscilloscope LOTO OSC482F (2 channels, 8 bits, 20 MHz).\n\
Start with `estado` (status); `auto` sets everything up for an unknown signal. Then `configurar`, and `medir` (measure) or `imagem`.\n\
Numbers take prefixes: \"500m\", \"100us\", \"20k\". Voltages and scales already include the probe.\n\
Two modes, chosen by tempo.escala: up to 4 µs/div it uses 48 MS/s bursts of 42.7 µs (edges, dead time, repeating signals); above \
that the stream is continuous, up to 4 MS/s, and no event is lost (rare events, long captures).\n\
When `valor` is null, read `motivo`: there is no measurement, it is not zero. Also read `avisos` (clipping, loss, no trigger).\n\
LIMITS: the input takes ±5 V (±50 V with a 10x probe). The probe ground is the computer's ground: never connect it to a live point. \
The device has no trigger of its own: at 48 MS/s a rare event almost always slips through.";

const FROM_TO: [(&str, &str, &str); 2] = [("de", "numero", "começo do trecho, em segundos a partir do trigger (padrão: a tela)|start of the span, in seconds from the trigger (default: the screen)"), ("ate", "numero", "fim do trecho|end of the span")];

pub const TOOLS: &[Tool] = &[
    Tool { name: "estado", desc: "Conexão, configuração, modo de aquisição, sinal visto em cada canal e a captura atual.|Connection, configuration, acquisition mode, signal seen on each channel and the current capture.", args: &[] },
    Tool {
        name: "configurar",
        desc: "Muda só o que for dado; o resto fica como está. Devolve a configuração e avisos.|Changes only what is given; the rest stays as it is. Returns the configuration and warnings.",
        args: &[
            ("A", "objeto", "canal A: ligado, escala (V/div), posicao (V), faixa (auto, 5V, 2.5V, 1V, 500mV, 250mV, 100mV), acoplamento (CC, CA), ponta (1, 10, 100…), inverter, rotulo, unidade (V, A, W, U)|channel A: ligado (on), escala (V/div), posicao (position, V), faixa (range: auto, 5V, 2.5V, 1V, 500mV, 250mV, 100mV), acoplamento (coupling: CC = DC, CA = AC), ponta (probe: 1, 10, 100…), inverter (invert), rotulo (label), unidade (unit: V, A, W, U)"),
            ("B", "objeto", "canal B: igual ao A|channel B: same as A"),
            ("tempo", "objeto", "escala (s/div, 50n a 10), posicao (instante no centro da tela, s), amostragem (auto, 48M, 4M, 2.4M, 500k), memoria (amostras por canal; 0 = a tela)|time base: escala (s/div, 50n to 10), posicao (time at screen centre, s), amostragem (sample rate: auto, 48M, 4M, 2.4M, 500k), memoria (samples per channel; 0 = the screen)"),
            ("trigger", "objeto", "tipo (borda, pulso, runt, timeout), fonte (A, B), borda (subida, descida, ambas), nivel (V), nivel_baixo (runt), polaridade (positiva, negativa), condicao (maior, menor, entre), tempo_min, tempo_max, modo (auto, normal), holdoff, rejeitar_ruido|tipo (type: borda = edge, pulso = pulse, runt, timeout), fonte (source: A, B), borda (edge: subida = rising, descida = falling, ambas = either), nivel (level, V), nivel_baixo (lower level, runt), polaridade (positiva, negativa), condicao (maior = longer, menor = shorter, entre = between), tempo_min, tempo_max, modo (auto, normal), holdoff, rejeitar_ruido (reject noise)"),
            ("logica", "sim/nao", "canal B como analisador lógico de 4 entradas|channel B as a 4-input logic analyser"),
        ],
    },
    Tool { name: "auto", desc: "Ajusta escalas, tempo e trigger ao sinal presente. Diz o que achou em cada canal.|Sets scales, time and trigger for the signal present. Reports what it found on each channel.", args: &[] },
    Tool { name: "rodar", desc: "Aquisição contínua.|Run: continuous acquisition.", args: &[] },
    Tool { name: "parar", desc: "Congela a captura atual.|Stop: freezes the current capture.", args: &[] },
    Tool {
        name: "unica",
        desc: "Arma e espera um evento de trigger, uma vez; depois fica parado com a captura. Use modo normal para eventos raros.|Single: arms and waits for one trigger event; then stays stopped with the capture. Use modo normal for rare events.",
        args: &[("espera", "numero", "segundos até desistir de responder; continua armado (padrão 10)|seconds before giving up on answering; it stays armed (default 10)")],
    },
    Tool { name: "forcar", desc: "Captura já, sem esperar o trigger.|Force: captures now, without waiting for the trigger.", args: &[] },
    Tool {
        name: "medir",
        desc: "Mede numa captura nova (ou na congelada, se estiver parado). Medidas: frequencia, periodo, duty, vpp, vamp, vmax, vmin, vtopo, vbase, vmedia, vrms, vrms_ca, vrms_ciclo, subida, descida, largura_pos, largura_neg, sobressinal, pre_sinal, area, slew_subida…; entre canais: atraso_ss, atraso_dd, atraso_sd, atraso_ds e fase_… (s = subida, d = descida; primeiro o canal, depois canal_b). Tempo morto de meia ponte: atraso_ds de A para B.|Measures on a new capture (or the frozen one, if stopped). Measurements: frequencia, periodo, duty, vpp, vamp, vmax, vmin, vtopo (top), vbase, vmedia (average), vrms, vrms_ca (AC), vrms_ciclo (cycle), subida (rise), descida (fall), largura_pos (+width), largura_neg (−width), sobressinal (overshoot), pre_sinal (preshoot), area, slew_subida…; between channels: atraso_ss, atraso_dd, atraso_sd, atraso_ds (delay) and fase_… (phase) (s = rising, d = falling; canal first, then canal_b). Half-bridge dead time: atraso_ds from A to B.",
        args: &[
            ("canal", "texto", "A, B, A+B, A-B ou A*B; separe vários com vírgula (padrão: os ligados)|A, B, A+B, A-B or A*B; separate several with commas (default: the ones that are on)"),
            ("medidas", "texto", "lista separada por vírgula, ou \"todas\" (padrão: frequencia, vpp, vmedia, vrms, duty, periodo)|comma separated list, or \"todas\" for all (default: frequencia, vpp, vmedia, vrms, duty, periodo)"),
            ("canal_b", "texto", "segundo canal, nas medidas de atraso e fase (padrão: o outro)|second channel, for delay and phase (default: the other one)"),
            ("capturas", "inteiro", "mede em tantas capturas e devolve média, mínimo, máximo e desvio entre elas (1 a 1000)|measures on this many captures and returns average, minimum, maximum and deviation among them (1 to 1000)"),
            ("nova", "sim/nao", "força captura nova (sim) ou usa a atual (nao)|forces a new capture (sim) or uses the current one (nao)"),
            ("espera", "numero", "segundos até desistir do trigger|seconds before giving up on the trigger"),
            FROM_TO[0],
            FROM_TO[1],
        ],
    },
    Tool {
        name: "forma_de_onda",
        desc: "Pontos da onda, para analisar: instantes e, por coluna, mínimo e máximo de cada canal ligado (na lógica, D0 a D3 com 0, 1 ou X).|Waveform points, for analysis: times and, per column, minimum and maximum of each channel that is on (in logic mode, D0 to D3 as 0, 1 or X).",
        args: &[("pontos", "inteiro", "colunas, 2 a 5000 (padrão 200)|columns, 2 to 5000 (default 200)"), ("nova", "sim/nao", "captura nova ou a atual|new capture or the current one"), ("espera", "numero", "segundos até desistir|seconds before giving up"), FROM_TO[0], FROM_TO[1]],
    },
    Tool {
        name: "espectro",
        desc: "FFT de um trecho: picos (frequência, VRMS, dBV), fundamental, harmônicos e THD. Aumente tempo.escala para separar frequências próximas.|FFT of a span: peaks (frequency, VRMS, dBV), fundamental, harmonics and THD. Increase tempo.escala to separate close frequencies.",
        args: &[
            ("canal", "texto", "A, B, A+B, A-B ou A*B|A, B, A+B, A-B or A*B"),
            ("janela", "texto", "hann (padrão), flattop (amplitude exata), blackman (tom fraco perto de um forte) ou retangular|hann (default), flattop (exact amplitude), blackman (weak tone next to a strong one) or retangular"),
            ("medias", "inteiro", "média de tantas capturas, para baixar o ruído (1 a 1000)|average of this many captures, to lower the noise (1 to 1000)"),
            ("maximos", "sim/nao", "devolve também o maior valor de cada raia entre as capturas|also returns the highest value of each bin among the captures"),
            ("fmin", "numero", "começo da faixa, em Hz, para picos e curva|start of the range, in Hz, for peaks and curve"),
            ("fmax", "numero", "fim da faixa (padrão: metade da taxa)|end of the range (default: half the rate)"),
            ("picos", "inteiro", "quantos picos (padrão 10)|how many peaks (default 10)"),
            ("curva", "inteiro", "devolve também a curva em tantas colunas|also returns the curve in this many columns"),
            ("eixo", "texto", "linear (padrão) ou log: como as colunas da curva se espalham|linear (default) or log: how the curve columns are spread"),
            ("arquivo", "texto", "grava todas as raias da faixa num CSV|writes every bin in the range to a CSV"),
            ("acumular", "texto", "nome de uma média contínua: cada chamada soma a sua captura às anteriores de mesmo nome|name of a running average: each call adds its capture to the previous ones of the same name"),
            ("nova", "sim/nao", "captura nova ou a atual|new capture or the current one"),
            ("espera", "numero", "segundos até desistir|seconds before giving up"),
            FROM_TO[0],
            FROM_TO[1],
        ],
    },
    Tool {
        name: "decodificar",
        desc: "Lê UART, I2C ou SPI (sem CS) nas ondas capturadas.|Reads UART, I2C or SPI (without CS) from the captured waveforms.",
        args: &[
            ("protocolo", "texto", "uart, i2c ou spi|uart, i2c or spi"),
            ("canal", "texto", "uart: a linha; i2c: SCL; spi: clock (padrão A)|uart: the line; i2c: SCL; spi: clock (default A)"),
            ("dados", "texto", "i2c: SDA; spi: dados (padrão: o outro canal)|i2c: SDA; spi: data (default: the other channel)"),
            ("baud", "numero", "uart: taxa (padrão: adivinha)|uart: rate (default: guessed)"),
            ("bits", "inteiro", "uart 5 a 9, spi 4 a 32 (padrão 8)|uart 5 to 9, spi 4 to 32 (default 8)"),
            ("paridade", "texto", "nenhuma, par ou impar|nenhuma (none), par (even) or impar (odd)"),
            ("invertida", "sim/nao", "uart com repouso em nível baixo|uart idling low"),
            ("borda", "texto", "spi: subida (padrão) ou descida|spi: subida (rising, default) or descida (falling)"),
            ("lsb_primeiro", "sim/nao", "spi: bit menos significativo primeiro|spi: least significant bit first"),
            ("nivel", "numero", "tensão que separa 0 de 1 (padrão: o meio de cada sinal)|voltage that separates 0 from 1 (default: the middle of each signal)"),
            ("nova", "sim/nao", "captura nova ou a atual|new capture or the current one"),
            ("espera", "numero", "segundos até desistir|seconds before giving up"),
            FROM_TO[0],
            FROM_TO[1],
        ],
    },
    Tool {
        name: "imagem",
        desc: "Desenha a tela do osciloscópio em PNG, com medidas. No MCP a imagem volta na resposta.|Draws the oscilloscope screen as a PNG, with measurements. In MCP the image comes back in the answer.",
        args: &[
            ("arquivo", "texto", "onde gravar o PNG|where to write the PNG"),
            ("largura", "inteiro", "pixels, 480 a 3840 (padrão 1280)|pixels, 480 to 3840 (default 1280)"),
            ("altura", "inteiro", "pixels, 320 a 2160 (padrão 720)|pixels, 320 to 2160 (default 720)"),
            ("medidas", "texto", "medidas a mostrar (padrão: as de medir)|measurements to show (default: those of medir)"),
            ("nova", "sim/nao", "captura nova ou a atual|new capture or the current one"),
            ("espera", "numero", "segundos até desistir|seconds before giving up"),
            FROM_TO[0],
            FROM_TO[1],
        ],
    },
    Tool {
        name: "salvar",
        desc: "Grava as amostras num CSV: instante e volts dos canais ligados, com a configuração no cabeçalho.|Writes the samples to a CSV: time and volts of the channels that are on, with the configuration in the header.",
        args: &[("arquivo", "texto", "caminho do CSV|path of the CSV"), ("nova", "sim/nao", "captura nova ou a atual|new capture or the current one"), ("espera", "numero", "segundos até desistir|seconds before giving up"), FROM_TO[0], FROM_TO[1]],
    },
    Tool {
        name: "calibrar",
        desc: "Ajuste fino da faixa em uso, guardado neste computador (a calibração de fábrica não é tocada). zero: com a ponta encostada no terra. ganho: com uma tensão conhecida.|Fine adjustment of the range in use, kept on this computer (the factory calibration is not touched). zero: with the probe touching ground. ganho (gain): with a known voltage.",
        args: &[
            ("acao", "texto", "mostrar (padrão), zero, ganho ou limpar|mostrar (show, default), zero, ganho (gain) or limpar (clear)"),
            ("canal", "texto", "A ou B|A or B"),
            ("tensao", "numero", "ganho: a tensão verdadeira, na ponta|ganho: the true voltage, at the probe"),
            ("medida", "texto", "ganho: vmedia (tensão contínua, padrão) ou vamp (amplitude de quadrada)|ganho: vmedia (DC voltage, default) or vamp (square wave amplitude)"),
        ],
    },
    Tool {
        name: "gerador",
        desc: "Gerador de sinais do OSC482F. A amplitude é ajustada no próprio aparelho.|OSC482F signal generator. The amplitude is set on the device itself.",
        args: &[("ligar", "sim/nao", "liga ou desliga|turns it on or off"), ("forma", "texto", "senoidal (padrão), triangular ou quadrada|senoidal (sine, default), triangular or quadrada (square)"), ("frequencia", "numero", "1 Hz a 13 MHz|1 Hz to 13 MHz")],
    },
    Tool {
        name: "configuracao",
        desc: "Guarda e recupera configurações completas pelo nome.|Saves and restores complete setups by name.",
        args: &[("acao", "texto", "listar (padrão), salvar, abrir ou padrao (volta à inicial)|listar (list, default), salvar (save), abrir (open) or padrao (back to the initial one)"), ("nome", "texto", "nome da configuração|name of the setup")],
    },
    Tool {
        name: "idioma",
        desc: "Idioma dos textos: janela, linha de comando e MCP. Nomes de ferramentas e campos não mudam.|Language of the texts: window, command line and MCP. Tool and field names do not change.",
        args: &[("lingua", "texto", "pt ou en; sem isto, só mostra|pt or en; without it, only shows the current one")],
    },
];

/// JSON schema of the arguments, for MCP.
pub fn schema(t: &Tool) -> Value {
    let props: Map<String, Value> = t
        .args
        .iter()
        .map(|(n, ty, d)| {
            let ty = match *ty {
                "numero" => json!(["number", "string"]),
                "inteiro" => json!("integer"),
                "sim/nao" => json!("boolean"),
                "objeto" => json!("object"),
                _ => json!("string"),
            };
            (n.to_string(), json!({"type": ty, "description": crate::lang::pick(d)}))
        })
        .collect();
    json!({"type": "object", "properties": props, "additionalProperties": false})
}

pub struct Ctx {
    pub engine: Arc<Engine>,
    pub store: Store,
    /// Last request sent to the generator (the device does not report it).
    pub generator: Mutex<Option<Value>>,
    pub spectra: Mutex<HashMap<String, Running>>,
}

struct Args<'a>(&'a Map<String, Value>);

impl Args<'_> {
    fn str(&self, k: &str) -> Option<String> {
        match self.0.get(k)? {
            Value::String(s) => Some(s.clone()),
            Value::Null => None,
            // a JSON list is the same as a comma-separated list
            Value::Array(a) => Some(a.iter().map(|v| v.as_str().map(String::from).unwrap_or_else(|| v.to_string())).collect::<Vec<_>>().join(",")),
            v => Some(v.to_string()),
        }
    }
    fn num(&self, k: &str) -> Result<Option<f64>, String> {
        match self.0.get(k) {
            None | Some(Value::Null) => Ok(None),
            Some(v) => units::value(v).map(Some).ok_or_else(|| trf!("{k}: {v} não é um número (exemplos: 0.5, \"500m\", \"100us\")", "{k}: {v} is not a number (examples: 0.5, \"500m\", \"100us\")")),
        }
    }
    fn int(&self, k: &str, def: usize, lo: usize, hi: usize) -> Result<usize, String> {
        match self.num(k)? {
            None => Ok(def),
            Some(v) if v >= lo as f64 && v <= hi as f64 => Ok(v as usize),
            Some(v) => Err(trf!("{k}: {v} fora do limite ({lo} a {hi})", "{k}: {v} out of range ({lo} to {hi})")),
        }
    }
    fn bool(&self, k: &str) -> Result<Option<bool>, String> {
        match self.str(k).map(|s| s.to_lowercase()).as_deref() {
            None => Ok(None),
            Some("true" | "sim" | "s" | "yes" | "y" | "1" | "on") => Ok(Some(true)),
            Some("false" | "nao" | "não" | "no" | "n" | "0" | "off") => Ok(Some(false)),
            Some(o) => Err(trf!("{k}: \"{o}\" não serve; use sim ou nao", "{k}: \"{o}\" will not do; use sim (yes) or nao (no)")),
        }
    }
}

fn run_name(r: Run) -> &'static str {
    match r {
        Run::Rodando => "rodando",
        Run::Parado => "parado",
        Run::Unica => "armado",
    }
}

/// One tool by name.
pub fn call(ctx: &Ctx, name: &str, args: &Value) -> Result<Value, String> {
    let empty = Map::new();
    let m = match args {
        Value::Object(m) => m,
        Value::Null => &empty,
        _ => return Err(tr!("os argumentos devem ser um objeto", "the arguments must be an object").into()),
    };
    let tool = TOOLS.iter().find(|t| t.name == name).ok_or_else(|| {
        let all: Vec<&str> = TOOLS.iter().map(|t| t.name).collect();
        trf!("ferramenta \"{name}\" não existe; use {}", "tool \"{name}\" does not exist; use {}", all.join(", "))
    })?;
    if let Some(k) = m.keys().find(|k| !tool.args.iter().any(|a| a.0 == k.as_str())) {
        let all: Vec<&str> = tool.args.iter().map(|a| a.0).collect();
        return Err(if all.is_empty() { trf!("{name} não tem argumentos", "{name} takes no arguments") } else { trf!("{name} não tem o argumento \"{k}\"; use {}", "{name} has no argument \"{k}\"; use {}", all.join(", ")) });
    }
    let a = Args(m);
    let e = &ctx.engine;
    match name {
        "estado" => Ok(state(ctx)),
        "configurar" => {
            let c = e.configure(|c| c.merged(args))?;
            ctx.store.save_config(&c)?;
            Ok(json!({"configuracao": c, "aquisicao": plan_json(&c), "avisos": config_warnings(&c)}))
        }
        "auto" => auto(ctx),
        "rodar" => {
            e.set_run(Run::Rodando);
            Ok(json!({"execucao": "rodando"}))
        }
        "parar" => {
            e.set_run(Run::Parado);
            let c = e.lock().cap.clone();
            Ok(json!({"execucao": "parado", "captura": c.map(|c| cap_json(&c))}))
        }
        "unica" => {
            let wait = a.num("espera")?.unwrap_or(10.0).clamp(0.1, 3600.0);
            // never accepts an untriggered capture here: whoever asks for a single shot wants the event
            match e.single(Duration::from_secs_f64(wait), Duration::from_secs(1 << 30)) {
                Ok(c) => Ok(json!({"execucao": "parado", "captura": cap_json(&c)})),
                Err(WaitError::NoTrigger | WaitError::Timeout) => Ok(json!({"execucao": "armado", "captura": null, "avisos": [no_trigger(ctx, wait), tr!("continua armado; use parar para desistir", "still armed; use parar (stop) to give up")]})),
                Err(x) => Err(wait_text(ctx, x, wait)),
            }
        }
        "forcar" => {
            if e.lock().run == Run::Parado {
                e.set_run(Run::Unica);
            }
            let seq = e.lock().cap.as_ref().map(|c| c.seq).unwrap_or(0);
            e.force();
            let w = e.lock().cfg.window();
            let c = e.wait_seq(seq, Duration::from_secs_f64(3.0 + 2.0 * w)).ok_or_else(|| wait_text(ctx, WaitError::Timeout, 3.0))?;
            Ok(json!({"captura": cap_json(&c)}))
        }
        "medir" => measure_tool(ctx, &a),
        "forma_de_onda" => {
            let n = a.int("pontos", 200, 2, 5000)?;
            let (c, warn) = capture(ctx, &a)?;
            let r = span(&c, &a)?;
            let mut out = json!({"captura": cap_json(&c), "avisos": warn});
            let (t, cols) = columns(&c, r, n);
            out["t"] = json!(t.iter().map(|t| round(*t, 9)).collect::<Vec<_>>());
            if c.cfg.logica {
                // per column: 0, 1 or X (changed inside it)
                let (r, n) = (span(&c, &a)?, t.len());
                for bit in 0..4 {
                    let s: String = (0..n)
                        .map(|k| {
                            let (i, j) = (r.start + k * r.len() / n, r.start + (k + 1) * r.len() / n);
                            let ones = (i..j).filter(|x| c.code(1, *x) >> bit & 1 == 1).count();
                            if ones == 0 { '0' } else if ones == j - i { '1' } else { 'X' }
                        })
                        .collect();
                    out[format!("D{bit}")] = json!(s);
                }
            }
            for ch in 0..2 {
                if c.cfg.ch(ch).ligado && !(c.cfg.logica && ch == 1) {
                    let v = |k: usize| cols[ch].iter().map(|x| round(x[k], 5)).collect::<Vec<_>>();
                    out[CH[ch]] = if cols[ch].iter().all(|x| x[0] == x[1]) { json!({"v": v(0)}) } else { json!({"min": v(0), "max": v(1)}) };
                }
            }
            Ok(out)
        }
        "espectro" => spectrum_tool(ctx, &a),
        "decodificar" => decode_tool(ctx, &a),
        "imagem" => {
            let (w, h) = (a.int("largura", 1280, 480, 3840)?, a.int("altura", 720, 320, 2160)?);
            let keys = keys(&a)?;
            let (c, warn) = capture(ctx, &a)?;
            let (from, to) = window(&c, &a)?;
            let r = c.range(from, to);
            let mut read = vec![];
            for ch in (0..2).filter(|ch| c.cfg.ch(*ch).ligado && !(c.cfg.logica && *ch == 1)) {
                let an = Analysis::new(Wave::new(&c, Src::Ch(ch), r.clone()));
                read.extend(keys.iter().filter(|k| !measure::PAIR.iter().any(|p| p.0 == **k)).map(|k| an.get(k, Src::Ch(ch))));
            }
            let run = e.lock().run;
            let png = crate::render::png(&c, (from, to), &read, run_name(run), w as u32, h as u32)?;
            let mut out = json!({"captura": cap_json(&c), "avisos": warn, "largura": w, "altura": h});
            match a.str("arquivo") {
                Some(f) => {
                    let p = absolute(&f)?;
                    std::fs::write(&p, &png).map_err(|x| trf!("não consegui gravar {}: {x}", "could not write {}: {x}", p.display()))?;
                    out["arquivo"] = json!(p);
                }
                None => out["png_base64"] = json!(base64(&png)),
            }
            Ok(out)
        }
        "salvar" => {
            let f = a.str("arquivo").ok_or(tr!("diga o arquivo: arquivo=/caminho/onda.csv", "give the file: arquivo=/path/wave.csv"))?;
            let p = absolute(&f)?;
            let (c, warn) = capture(ctx, &a)?;
            let r = span(&c, &a)?;
            let n = r.len();
            write_csv(&c, r, &p).map_err(|x| trf!("não consegui gravar {}: {x}", "could not write {}: {x}", p.display()))?;
            Ok(json!({"arquivo": p, "amostras": n, "captura": cap_json(&c), "avisos": warn}))
        }
        "calibrar" => calibrate(ctx, &a),
        "idioma" => {
            if let Some(l) = a.str("lingua") {
                crate::lang::set(crate::lang::parse(&l).ok_or_else(|| trf!("\"{l}\" não serve; use pt ou en", "\"{l}\" will not do; use pt or en"))?);
                crate::lang::save()?;
            }
            Ok(json!({"lingua": crate::lang::code()}))
        }
        "gerador" => {
            let on = a.bool("ligar")?.unwrap_or(true);
            let r = if on {
                let shape = match a.str("forma").unwrap_or("senoidal".into()).to_lowercase().as_str() {
                    "senoidal" | "seno" => GenShape::Senoidal,
                    "triangular" => GenShape::Triangular,
                    "quadrada" => GenShape::Quadrada,
                    o => return Err(trf!("forma \"{o}\" não existe; use senoidal, triangular ou quadrada", "forma \"{o}\" does not exist; use senoidal (sine), triangular or quadrada (square)")),
                };
                let f = a.num("frequencia")?.unwrap_or(1000.0);
                if !(1.0..=13e6).contains(&f) {
                    return Err(tr!("frequencia deve ficar entre 1 Hz e 13 MHz", "frequencia must be between 1 Hz and 13 MHz").into());
                }
                e.commands(gen_cmds(shape, f))?;
                json!({"ligado": true, "forma": shape, "frequencia": f})
            } else {
                e.commands(vec![GEN_OFF])?;
                json!({"ligado": false})
            };
            *ctx.generator.lock().unwrap_or_else(|p| p.into_inner()) = Some(r.clone());
            Ok(r)
        }
        "configuracao" => {
            let name = a.str("nome");
            let need = || name.clone().ok_or("diga o nome: nome=…".to_string());
            match a.str("acao").unwrap_or("listar".into()).as_str() {
                "listar" => Ok(json!({"nomes": ctx.store.names()})),
                "salvar" => {
                    let c = e.lock().cfg.clone();
                    Ok(json!({"arquivo": ctx.store.save_named(&need()?, &c)?}))
                }
                x @ ("abrir" | "padrao" | "padrão") => {
                    let c = if x == "abrir" { ctx.store.load_named(&need()?)? } else { Config::default() };
                    let c = e.configure(|_| Ok(c))?;
                    ctx.store.save_config(&c)?;
                    Ok(json!({"configuracao": c, "aquisicao": plan_json(&c)}))
                }
                o => Err(trf!("acao \"{o}\" não existe; use listar, salvar, abrir ou padrao", "acao \"{o}\" does not exist; use listar (list), salvar (save), abrir (open) or padrao (default)")),
            }
        }
        _ => Err(trf!("{name}: ainda não implementada", "{name}: not implemented yet")),
    }
}

fn round(v: f64, dec: i32) -> f64 {
    let p = 10f64.powi(dec);
    (v * p).round() / p
}

fn absolute(f: &str) -> Result<std::path::PathBuf, String> {
    let p = std::path::PathBuf::from(f);
    // The service runs in another folder; the caller (CLI, MCP) completes relative paths.
    if p.is_absolute() { Ok(p) } else { Err(trf!("use o caminho completo do arquivo, não \"{f}\"", "use the full path of the file, not \"{f}\"")) }
}

pub fn plan_json(c: &Config) -> Value {
    let p = c.plan();
    json!({
        "modo": if p.rate.is_burst() { "rajada" } else { "continuo" },
        "taxa": p.rate.hz(),
        "amostras": p.total,
        "tela_s": c.window(),
        "faixa_A": c.a.range().name(),
        "faixa_B": c.b.range().name(),
    })
}

pub fn cap_json(c: &Capture) -> Value {
    json!({
        "id": c.seq,
        "modo": if c.burst { "rajada" } else { "continuo" },
        "taxa": c.fs,
        "amostras": c.len(),
        "trigger": c.triggered,
        "rolando": c.rolling,
        "de": round(c.time(0.0), 12),
        "ate": round(c.time(c.len() as f64), 12),
        "idade_s": round(c.taken.elapsed().map(|d| d.as_secs_f64()).unwrap_or(0.0), 3),
        "perdas": c.gaps.len(),
        "faixa_A": c.conv[0].faixa.name(),
        "faixa_B": c.conv[1].faixa.name(),
    })
}

fn config_warnings(c: &Config) -> Vec<String> {
    let mut w = vec![];
    for ch in 0..2 {
        let k = c.ch(ch);
        let half = k.range().volts() * k.ponta;
        if k.ligado && k.escala * VDIV / 2.0 > half * 1.2 {
            w.push(trf!("{}: a tela mostra ±{}, mas a entrada só alcança ±{}", "{}: the screen shows ±{}, but the input only reaches ±{}", CH[ch], si(k.escala * VDIV / 2.0, "V", 3), si(half, "V", 3)));
        }
    }
    let k = c.ch(c.trigger.fonte);
    let half = k.range().volts() * k.ponta;
    if c.trigger.nivel.abs() > half * 1.3 {
        w.push(trf!("o nível do trigger ({}) está fora da faixa de {} (±{})", "the trigger level ({}) is outside the range of {} (±{})", si(c.trigger.nivel, "V", 3), CH[c.trigger.fonte], si(half, "V", 3)));
    }
    w
}

pub fn state(ctx: &Ctx) -> Value {
    let g = ctx.engine.lock();
    let seen = |ch: usize| g.status.visto[ch].map(|v| json!({"min": round(v[0], 4), "max": round(v[1], 4)}));
    json!({
        "conectado": g.status.conectado,
        "aparelho": if ctx.store.sim { tr!("simulado", "simulated").to_string() } else { g.status.aparelho.clone() },
        "erro": g.status.erro,
        "execucao": run_name(g.run),
        "configuracao": g.cfg,
        "aquisicao": plan_json(&g.cfg),
        "sinal_visto": {"A": seen(0), "B": seen(1)},
        "captura": g.cap.as_ref().map(|c| cap_json(c)),
        "eventos_de_trigger": g.status.eventos,
        "rajadas": g.status.rajadas,
        "perdas": {"lacunas": g.status.lacunas, "capturas_descartadas": g.status.descartadas},
        "reconexoes": g.status.reconexoes,
        "gerador": *ctx.generator.lock().unwrap_or_else(|p| p.into_inner()),
        "avisos": config_warnings(&g.cfg),
        "versao": env!("CARGO_PKG_VERSION"),
    })
}

fn no_trigger(ctx: &Ctx, wait: f64) -> String {
    let g = ctx.engine.lock();
    let t = &g.cfg.trigger;
    let src = CH[t.fonte];
    let seen = match g.status.visto[t.fonte] {
        Some(v) => trf!("{src} varia de {} a {}, e o nível é {}", "{src} goes from {} to {}, and the level is {}", si(v[0], "V", 3), si(v[1], "V", 3), si(t.nivel, "V", 3)),
        None => trf!("fonte {src}, nível {}", "source {src}, level {}", si(t.nivel, "V", 3)),
    };
    let burst = if g.cfg.plan().rate.is_burst() { tr!("; em 48 MS/s o aparelho só olha 0,4 % do tempo, então evento raro pede tempo.escala maior", "; at 48 MS/s the device only looks 0.4 % of the time, so a rare event needs a larger tempo.escala") } else { "" };
    trf!("nenhum evento de trigger em {}: {seen}{burst}", "no trigger event in {}: {seen}{burst}", si(wait, "s", 3))
}

fn wait_text(ctx: &Ctx, e: WaitError, wait: f64) -> String {
    match e {
        WaitError::Disconnected(m) => m,
        WaitError::NoTrigger => no_trigger(ctx, wait),
        WaitError::Stopped => tr!("a aquisição está parada e não há captura; use rodar ou unica", "acquisition is stopped and there is no capture; use rodar (run) or unica (single)").into(),
        WaitError::Timeout => trf!("nenhuma captura em {}", "no capture in {}", si(wait, "s", 3)),
    }
}

/// The capture a tool uses, with its warnings: a new one if running, the frozen one if stopped.
fn capture(ctx: &Ctx, a: &Args) -> Result<(Arc<Capture>, Vec<String>), String> {
    let e = &ctx.engine;
    let (run, cur, cfg) = {
        let g = e.lock();
        (g.run, g.cap.clone(), g.cfg.clone())
    };
    let w = cfg.window();
    let wait = a.num("espera")?.unwrap_or(if cfg.trigger.modo == Sweep::Normal { 5.0 } else { 4.0 } + 2.5 * w).clamp(0.05, 3600.0);
    let grace = Duration::from_secs_f64(if cfg.plan().rate.is_burst() { 3.0 } else { 0.3 + 2.0 * w }.min(wait));
    let timeout = Duration::from_secs_f64(wait);
    let mut warn = vec![];
    let fresh = a.bool("nova")?;
    let c = match (run, fresh, cur) {
        (_, Some(false), None) => return Err(tr!("ainda não há captura", "there is no capture yet").into()),
        (_, Some(false), Some(c)) | (Run::Parado, None, Some(c)) => {
            let age = c.taken.elapsed().map(|d| d.as_secs_f64()).unwrap_or(0.0);
            if run == Run::Parado {
                warn.push(trf!("aquisição parada: captura de {} atrás; use nova=sim para outra", "acquisition stopped: capture from {} ago; use nova=sim for a new one", si(age, "s", 2)));
            }
            c
        }
        (Run::Parado, _, _) => e.single(timeout, grace).map_err(|x| wait_text(ctx, x, wait))?,
        _ => e.wait_new(timeout, grace).map_err(|x| wait_text(ctx, x, wait))?,
    };
    if !c.triggered && !c.rolling {
        warn.push(tr!("sem evento de trigger: a posição no tempo é arbitrária", "no trigger event: the time position is arbitrary").into());
    }
    if !c.gaps.is_empty() {
        warn.push(tr!("houve perda de amostras dentro desta captura", "samples were lost within this capture").into());
    }
    Ok((c, warn))
}

/// Requested span, in seconds; without a request, the screen.
fn window(c: &Capture, a: &Args) -> Result<(f64, f64), String> {
    let w = c.cfg.window();
    let (x, y) = (a.num("de")?.unwrap_or(c.cfg.tempo.posicao - w / 2.0), a.num("ate")?.unwrap_or(c.cfg.tempo.posicao + w / 2.0));
    if x >= y {
        return Err(tr!("de deve ser menor que ate", "de must be lower than ate").into());
    }
    Ok((x, y))
}

fn span(c: &Capture, a: &Args) -> Result<std::ops::Range<usize>, String> {
    let (x, y) = window(c, a)?;
    let r = c.range(x, y);
    if r.is_empty() {
        return Err(trf!("não há amostras entre {} e {}; a captura vai de {} a {}", "there are no samples between {} and {}; the capture goes from {} to {}", si(x, "s", 4), si(y, "s", 4), si(c.time(0.0), "s", 4), si(c.time(c.len() as f64), "s", 4)));
    }
    Ok(r)
}

/// Minimum and maximum of each channel in `n` columns (fewer if there are fewer samples).
pub fn columns(c: &Capture, r: std::ops::Range<usize>, n: usize) -> (Vec<f64>, [Vec<[f64; 2]>; 2]) {
    let len = r.len();
    let n = n.min(len);
    let mut t = Vec::with_capacity(n);
    let mut out = [Vec::with_capacity(n), Vec::with_capacity(n)];
    for k in 0..n {
        let (i, j) = (r.start + k * len / n, r.start + (k + 1) * len / n);
        t.push(c.time(i as f64));
        for (ch, out) in out.iter_mut().enumerate() {
            let (mut lo, mut hi) = (255u8, 0u8);
            for x in i..j {
                let v = c.code(ch, x);
                lo = lo.min(v);
                hi = hi.max(v);
            }
            let (a, b) = (c.conv[ch].volts(lo), c.conv[ch].volts(hi));
            out.push([a.min(b), a.max(b)]);
        }
    }
    (t, out)
}

fn keys(a: &Args) -> Result<Vec<&'static str>, String> {
    match a.str("medidas") {
        None => Ok(measure::DEFAULT.to_vec()),
        Some(s) if s.trim() == "todas" => Ok(measure::LIST.iter().map(|x| x.0).collect()),
        Some(s) => s.split(',').filter(|x| !x.trim().is_empty()).map(measure::key).collect(),
    }
}

/// Measurements requested on one capture. `pairs` = second channel for delay and phase.
pub fn readings(c: &Capture, r: std::ops::Range<usize>, srcs: &[Src], other: Option<Src>, keys: &[&'static str]) -> Vec<Reading> {
    let mut out = vec![];
    for s in srcs {
        let an = Analysis::new(Wave::new(c, *s, r.clone()));
        let mut second: Option<(Src, Analysis)> = None;
        for k in keys {
            if measure::PAIR.iter().any(|p| p.0 == *k) {
                let o = other.unwrap_or(if *s == Src::Ch(0) { Src::Ch(1) } else { Src::Ch(0) });
                let b = second.get_or_insert_with(|| (o, Analysis::new(Wave::new(c, o, r.clone()))));
                out.push(measure::pair(k, &an, &b.1, (s.name(), b.0.name())));
            } else {
                out.push(an.get(k, *s));
            }
        }
    }
    out
}

fn sources(a: &Args, cfg: &Config) -> Result<Vec<Src>, String> {
    let v = match a.str("canal") {
        Some(s) => s.split(',').map(Src::parse).collect::<Result<Vec<_>, _>>()?,
        None => (0..2).filter(|i| cfg.ch(*i).ligado && !(cfg.logica && *i == 1)).map(Src::Ch).collect(),
    };
    if v.is_empty() {
        return Err(tr!("nenhum canal ligado; diga canal=A ou canal=B", "no channel is on; use canal=A or canal=B").into());
    }
    if cfg.logica && v.iter().any(|s| *s != Src::Ch(0)) {
        return Err(tr!("com logica ligada o canal B traz bits, não volts", "with logica on, channel B carries bits, not volts").into());
    }
    Ok(v)
}

fn reading_json(r: &Reading) -> Value {
    let mut v = serde_json::to_value(r).unwrap_or_default();
    v["nome"] = json!(measure::label(&r.medida));
    v["texto"] = json!(r.text());
    v
}

fn measure_tool(ctx: &Ctx, a: &Args) -> Result<Value, String> {
    let cfg = ctx.engine.lock().cfg.clone();
    let srcs = sources(a, &cfg)?;
    let other = a.str("canal_b").map(|s| Src::parse(&s)).transpose()?;
    let keys = keys(a)?;
    let n = a.int("capturas", 1, 1, 1000)?;
    let (c, mut warn) = capture(ctx, a)?;
    let first = readings(&c, span(&c, a)?, &srcs, other, &keys);
    if n == 1 {
        return Ok(json!({"medidas": first.iter().map(reading_json).collect::<Vec<_>>(), "captura": cap_json(&c), "avisos": warn}));
    }
    if ctx.engine.lock().run != Run::Rodando {
        return Err(tr!("várias capturas pedem a aquisição rodando; use rodar", "several captures need acquisition running; use rodar (run)").into());
    }
    let mut vals: Vec<Vec<f64>> = first.iter().map(|r| r.valor.into_iter().collect()).collect();
    let mut last = first;
    for _ in 1..n {
        let (c, w) = capture(ctx, a)?;
        for x in w {
            if !warn.contains(&x) {
                warn.push(x);
            }
        }
        last = readings(&c, span(&c, a)?, &srcs, other, &keys);
        for (v, r) in vals.iter_mut().zip(&last) {
            v.extend(r.valor);
        }
    }
    let out: Vec<Value> = last
        .iter()
        .zip(&vals)
        .map(|(r, v)| {
            let mut j = reading_json(r);
            if !v.is_empty() {
                let m = v.iter().sum::<f64>() / v.len() as f64;
                j["valor"] = json!(m);
                j["texto"] = json!(measure::fmt(m, &r.unidade));
                j["min"] = json!(v.iter().copied().fold(f64::INFINITY, f64::min));
                j["max"] = json!(v.iter().copied().fold(f64::NEG_INFINITY, f64::max));
                j["desvio"] = json!((v.iter().map(|x| (x - m).powi(2)).sum::<f64>() / v.len() as f64).sqrt());
            }
            j["n"] = json!(v.len());
            j
        })
        .collect();
    Ok(json!({"medidas": out, "capturas": n, "avisos": warn}))
}

/// Continuous spectrum average, kept between calls.
pub struct Running {
    avg: Average,
    src: Src,
    /// Captures and span start already accumulated.
    last: (u64, usize),
    used: std::time::Instant,
}

fn spectrum_tool(ctx: &Ctx, a: &Args) -> Result<Value, String> {
    let cfg = ctx.engine.lock().cfg.clone();
    let srcs = sources(a, &cfg)?;
    let src = srcs[0];
    let win = match a.str("janela") {
        None => Window::Hann,
        Some(s) => Window::ALL.into_iter().find(|w| w.name() == s.to_lowercase()).ok_or_else(|| trf!("janela \"{s}\" não existe; use hann, flattop, blackman ou retangular", "janela \"{s}\" does not exist; use hann, flattop, blackman or retangular"))?,
    };
    let log = match a.str("eixo").map(|s| s.to_lowercase()).as_deref() {
        None | Some("linear") => false,
        Some("log") => true,
        Some(o) => return Err(trf!("eixo \"{o}\" não existe; use linear ou log", "eixo \"{o}\" does not exist; use linear or log")),
    };
    let (n, cols, weight) = (a.int("picos", 10, 0, 100)?, a.int("curva", 0, 0, 5000)?, a.int("medias", 1, 1, 1000)?);
    let hold = a.bool("maximos")?.unwrap_or(false);
    let mut warn: Vec<String> = vec![];
    let mut take = || -> Result<(Arc<Capture>, usize, Wave, Spectrum), String> {
        let (c, w) = capture(ctx, a)?;
        for x in w {
            if !warn.contains(&x) {
                warn.push(x);
            }
        }
        let r = span(&c, a)?;
        let from = r.start;
        let w = Wave::new(&c, src, r);
        let s = dsp::spectrum(&w.x, c.fs, win).ok_or(tr!("trecho curto demais para a FFT (mínimo de 16 amostras)", "span too short for an FFT (at least 16 samples)"))?;
        Ok((c, from, w, s))
    };
    let (mut c, from, mut w, s) = take()?;
    let avg = if let Some(name) = a.str("acumular") {
        let mut g = ctx.spectra.lock().unwrap_or_else(|p| p.into_inner());
        let id = (c.seq, from);
        let fresh = match g.get_mut(&name) {
            // the same capture over another span is not a new signal: start over
            Some(r) if r.src == src && r.avg.fits(&s) && (r.last == id || r.last.0 != id.0) => {
                if r.last != id {
                    r.avg.add(&s, weight);
                    r.last = id;
                }
                r.used = std::time::Instant::now();
                false
            }
            _ => true,
        };
        if fresh {
            if g.len() >= 8
                && let Some(k) = g.iter().min_by_key(|(_, r)| r.used).map(|(k, _)| k.clone())
            {
                g.remove(&k);
            }
            g.insert(name.clone(), Running { avg: Average::new(s), src, last: id, used: std::time::Instant::now() });
        }
        g[&name].avg.clone()
    } else {
        if weight > 1 && ctx.engine.lock().run != Run::Rodando {
            return Err(tr!("várias capturas pedem a aquisição rodando; use rodar", "several captures need acquisition running; use rodar (run)").into());
        }
        let mut m = Average::new(s);
        for _ in 1..weight {
            let (c2, _, w2, s) = take()?;
            m = if m.fits(&s) { m } else { Average::new(s.clone()) };
            m.add(&s, weight);
            (c, w) = (c2, w2);
        }
        m
    };
    if w.clipped {
        warn.push(tr!("saturado: o corte cria harmônicos que o sinal não tem", "clipped: clipping creates harmonics the signal does not have").into());
    }
    let s = &avg.mean;
    if w.x.len() > s.segments * dsp::MAX_POINTS + dsp::MAX_POINTS / 2 {
        warn.push(trf!("trecho muito longo: usei a média de {} pedaços dele", "very long span: used the average of {} pieces of it", s.segments));
    }
    let top = c.fs / 2.0;
    let lo = a.num("fmin")?.unwrap_or(if log { s.df } else { 0.0 }).clamp(0.0, top);
    let hi = a.num("fmax")?.unwrap_or(top).clamp(0.0, top);
    if lo >= hi {
        return Err(trf!("fmin deve ser menor que fmax, e a banda vai até {}", "fmin must be lower than fmax, and the band goes up to {}", si(top, "Hz", 4)));
    }
    let nice = |c: Vec<[f64; 2]>| c.into_iter().map(|p| [round(p[0], 4), round(p[1], 2)]).collect::<Vec<_>>();
    let mut out = json!({
        "canal": src.name(),
        "unidade": w.unit,
        "janela": win.name(),
        "resolucao_hz": s.df,
        "maximo_hz": top,
        "faixa_hz": [lo, hi],
        "medias": avg.count,
        "nivel_continuo": round(w.x.iter().sum::<f64>() / w.x.len() as f64, 5),
        "picos": s.peaks(n, lo, hi).into_iter().map(|p| Peak { dbv: round(p.dbv, 2), ..p }).collect::<Vec<_>>(),
        "captura": cap_json(&c),
    });
    match s.harmonics() {
        Ok(h) => {
            out["fundamental"] = json!(h.first().map(|h| h.frequencia));
            out["thd_pct"] = json!(Spectrum::thd(&h).map(|v| round(v, 3)));
            out["harmonicos"] = json!(h.into_iter().map(|h| Harmonic { dbv: round(h.dbv, 2), dbc: round(h.dbc, 2), ..h }).collect::<Vec<_>>());
        }
        Err(()) => {
            out["fundamental"] = json!(s.peaks(1, 0.0, top).first().map(|p| p.frequencia));
            out["thd_pct"] = Value::Null;
            warn.push(tr!("poucos ciclos no trecho para separar os harmônicos: aumente tempo.escala", "too few cycles in the span to separate harmonics: increase tempo.escala").into());
        }
    }
    if cols > 1 {
        out["curva_hz_dbv"] = json!(nice(s.curve(lo, hi, log, cols)));
        if hold {
            out["maximos_hz_dbv"] = json!(nice(avg.max.curve(lo, hi, log, cols)));
        }
    }
    if let Some(f) = a.str("arquivo") {
        let p = absolute(&f)?;
        write_spectrum(&avg, &w.unit, hold, lo, hi, &p).map_err(|x| trf!("não consegui gravar {}: {x}", "could not write {}: {x}", p.display()))?;
        out["arquivo"] = json!(p);
    }
    out["avisos"] = json!(warn);
    Ok(out)
}

fn write_spectrum(m: &Average, unit: &str, hold: bool, lo: f64, hi: f64, p: &std::path::Path) -> std::io::Result<()> {
    use std::io::Write;
    let mut f = std::io::BufWriter::new(std::fs::File::create(p)?);
    writeln!(f, "f (Hz),{unit} RMS,dB{unit}{}", if hold { format!(",max dB{unit}") } else { String::new() })?;
    for (i, v) in m.mean.rms.iter().enumerate() {
        let x = i as f64 * m.mean.df;
        if x < lo || x > hi {
            continue;
        }
        write!(f, "{x:.4},{v:.7},{:.2}", dsp::dbv(*v))?;
        if hold {
            write!(f, ",{:.2}", dsp::dbv(m.max.rms[i]))?;
        }
        writeln!(f)?;
    }
    f.flush()
}

fn decode_tool(ctx: &Ctx, a: &Args) -> Result<Value, String> {
    let proto = a.str("protocolo").ok_or(tr!("diga o protocolo: uart, i2c ou spi", "give protocolo: uart, i2c or spi"))?.to_lowercase();
    let ch = channel(&a.str("canal").unwrap_or("A".into()))?;
    let dat = a.str("dados").map(|s| channel(&s)).transpose()?.unwrap_or(1 - ch);
    let bits = a.int("bits", 8, 4, 32)? as u32;
    let level = a.num("nivel")?;
    if !["uart", "i2c", "spi"].contains(&proto.as_str()) {
        return Err(trf!("protocolo \"{proto}\" não existe; use uart, i2c ou spi", "protocolo \"{proto}\" does not exist; use uart, i2c or spi"));
    }
    if proto != "uart" && dat == ch {
        return Err(tr!("os dois sinais estão no mesmo canal", "both signals are on the same channel").into());
    }
    let (c, mut warn) = capture(ctx, a)?;
    let r = span(&c, a)?;
    let digital = |ch: usize| -> Result<Digital, String> {
        let x = c.volts(ch, r.clone());
        let (lo, hi) = x.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), v| (l.min(*v), h.max(*v)));
        if hi - lo < 8.0 * c.conv[ch].k.abs() {
            return Err(trf!("{}: sinal parado (varia {}); não há o que decodificar", "{}: flat signal (varies {}); nothing to decode", CH[ch], si(hi - lo, "V", 3)));
        }
        Ok(Digital::from_volts(&x, c.fs, c.time(r.start as f64), level.unwrap_or((lo + hi) / 2.0), 0.1 * (hi - lo)))
    };
    let mut out = json!({"protocolo": proto});
    let d = digital(ch)?;
    // edge by edge needs about 4 samples per bit
    let slow = |bit: f64| (bit * c.fs < 4.0).then(|| trf!("só {:.1} amostras por bit: diminua tempo.escala", "only {:.1} samples per bit: decrease tempo.escala", bit * c.fs));
    let frames = match proto.as_str() {
        "uart" => {
            let baud = match a.num("baud")? {
                Some(b) if b > 0.0 => b,
                Some(_) => return Err(tr!("baud deve ser positivo", "baud must be positive").into()),
                None => decode::guess_baud(&d).ok_or(tr!("poucas bordas para adivinhar a taxa; diga baud=…", "too few edges to guess the rate; give baud=…"))?,
            };
            let parity = match a.str("paridade").unwrap_or("nenhuma".into()).to_lowercase().as_str() {
                "nenhuma" => Parity::None,
                "par" => Parity::Even,
                "impar" | "ímpar" => Parity::Odd,
                o => return Err(trf!("paridade \"{o}\" não existe; use nenhuma, par ou impar", "paridade \"{o}\" does not exist; use nenhuma (none), par (even) or impar (odd)")),
            };
            out["baud"] = json!(baud);
            warn.extend(slow(1.0 / baud));
            let u = decode::Uart { baud, bits: bits.min(9), parity, stop: 1.0, inverted: a.bool("invertida")?.unwrap_or(false) };
            if decode::uart_cut(&d, &u) {
                warn.push(tr!("a tela começa no meio de uma transmissão: os bytes podem estar desalinhados até o primeiro repouso", "the screen starts in the middle of a transmission: bytes may be misaligned until the first idle").into());
            }
            decode::uart(&d, &u)
        }
        "i2c" => decode::i2c(&d, &digital(dat)?),
        _ => {
            let rising = match a.str("borda").unwrap_or("subida".into()).as_str() {
                "subida" => true,
                "descida" => false,
                o => return Err(trf!("borda \"{o}\" não existe; use subida ou descida", "borda \"{o}\" does not exist; use subida (rising) or descida (falling)")),
            };
            decode::spi(&d, &digital(dat)?, &decode::Spi { rising, bits, msb_first: !a.bool("lsb_primeiro")?.unwrap_or(false), idle: None })
        }
    };
    if proto != "uart" {
        let mut w: Vec<f64> = d.edges.windows(2).map(|e| e[1] - e[0]).collect();
        w.sort_by(f64::total_cmp);
        warn.extend(w.get(w.len() / 4).and_then(|x| slow(*x)));
    }
    let bytes: Vec<u32> = frames.iter().filter(|f| f.tipo == "dado").filter_map(|f| f.valor).collect();
    let text: String = bytes.iter().map(|b| char::from_u32(*b).filter(|c| c.is_ascii_graphic() || *c == ' ').unwrap_or('.')).collect();
    out["hex"] = json!(bytes.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(" "));
    out["texto"] = json!(text);
    out["erros"] = json!(frames.iter().filter(|f| f.erro.is_some()).count());
    if frames.is_empty() {
        warn.push(tr!("nenhum quadro completo neste trecho; aumente tempo.escala ou confira os canais", "no complete frame in this span; increase tempo.escala or check the channels").into());
    }
    out["quadros"] = json!(frames);
    out["captura"] = cap_json(&c);
    out["avisos"] = json!(warn);
    Ok(out)
}

fn write_csv(c: &Capture, r: std::ops::Range<usize>, p: &std::path::Path) -> std::io::Result<()> {
    use std::io::Write;
    let mut f = std::io::BufWriter::new(std::fs::File::create(p)?);
    writeln!(f, "# LotoArch {} | taxa {} S/s | trigger {} | configuracao {}", env!("CARGO_PKG_VERSION"), c.fs, c.triggered, serde_json::to_string(&c.cfg).unwrap_or_default())?;
    let on: Vec<usize> = (0..2).filter(|i| c.cfg.ch(*i).ligado).collect();
    let head: Vec<String> = on.iter().map(|i| format!("{} ({})", CH[*i], c.cfg.ch(*i).unidade)).collect();
    writeln!(f, "t (s),{}", head.join(","))?;
    for i in r {
        write!(f, "{:.10}", c.time(i as f64))?;
        for ch in &on {
            write!(f, ",{:.5}", c.conv[*ch].volts(c.code(*ch, i)))?;
        }
        writeln!(f)?;
    }
    f.flush()
}

fn calibrate(ctx: &Ctx, a: &Args) -> Result<Value, String> {
    let e = &ctx.engine;
    let mut cals = e.lock().user_cal;
    let action = a.str("acao").unwrap_or("mostrar".into());
    let show = |cals: &crate::engine::UserCals| {
        let mut v = vec![];
        for ch in 0..2 {
            for r in crate::proto::Range::ALL {
                let u = cals[ch][r.index()];
                if u.zero.is_some() || u.ganho.is_some() {
                    v.push(json!({"canal": CH[ch], "faixa": r.name(), "zero": u.zero, "ganho": u.ganho}));
                }
            }
        }
        json!({"ajustes": v})
    };
    if action == "mostrar" {
        return Ok(show(&cals));
    }
    let ch = channel(&a.str("canal").ok_or(tr!("diga o canal: canal=A ou canal=B", "give the channel: canal=A or canal=B"))?)?;
    if action == "limpar" {
        cals[ch] = Default::default();
    } else {
        let none = Map::from_iter([("nova".to_string(), json!(true))]);
        let (c, _) = capture(ctx, &Args(&none))?;
        let conv: Conv = c.conv[ch];
        let an = Analysis::new(Wave::new(&c, Src::Ch(ch), 0..c.len()));
        if an.w.clipped {
            return Err(tr!("sinal saturado: não dá para calibrar nesta faixa", "clipped signal: cannot calibrate in this range").into());
        }
        let slot = &mut cals[ch][conv.faixa.index()];
        let mean = an.get("vmedia", Src::Ch(ch)).valor.ok_or(tr!("sem amostras", "no samples"))?;
        match action.as_str() {
            "zero" => {
                let pp = an.max - an.min;
                if pp > 6.0 * an.w.lsb || mean.abs() > 25.0 * an.w.lsb {
                    return Err(trf!("isto não parece 0 V (média {}, variação {}): encoste a ponta no terra dela", "this does not look like 0 V (average {}, variation {}): touch the probe to its own ground", si(mean, "V", 3), si(pp, "V", 3)));
                }
                slot.zero = Some(conv.zero + mean / conv.k);
            }
            "ganho" => {
                let real = a.num("tensao")?.ok_or(tr!("diga a tensão verdadeira: tensao=…", "give the true voltage: tensao=…"))?;
                let got = match a.str("medida").as_deref().unwrap_or("vmedia") {
                    "vmedia" => mean,
                    "vamp" => an.top - an.base,
                    o => return Err(trf!("medida \"{o}\" não serve; use vmedia ou vamp", "medida \"{o}\" will not do; use vmedia or vamp")),
                };
                if got.abs() < 20.0 * an.w.lsb {
                    return Err(trf!("sinal pequeno demais para esta faixa ({}): use uma tensão de pelo menos {}", "signal too small for this range ({}): use a voltage of at least {}", si(got, "V", 3), si(20.0 * an.w.lsb, "V", 2)));
                }
                let f = real / got;
                if !(0.8..=1.25).contains(&f) {
                    return Err(trf!("li {} e você disse {}: diferença grande demais para ajuste fino; confira a ponta (hoje {}x) e a tensão", "read {} and you said {}: too large a difference for a fine adjustment; check the probe (now {}x) and the voltage", si(got, "V", 4), si(real, "V", 4), c.cfg.ch(ch).ponta));
                }
                slot.ganho = Some(slot.ganho.unwrap_or(1.0) * f);
            }
            o => return Err(trf!("acao \"{o}\" não existe; use mostrar, zero, ganho ou limpar", "acao \"{o}\" does not exist; use mostrar (show), zero, ganho (gain) or limpar (clear)")),
        }
    }
    ctx.store.save_cal(&cals)?;
    e.set_user_cal(cals);
    Ok(show(&cals))
}

/// Auto setup: measures with a wide screen and picks scales, time base and trigger.
fn auto(ctx: &Ctx) -> Result<Value, String> {
    let e = &ctx.engine;
    let old = e.lock().cfg.clone();
    e.set_run(Run::Rodando);
    let look = |esc: [f64; 2], tempo: f64, rate: Rate| -> Result<Arc<Capture>, String> {
        e.configure(|c| {
            let mut n = c.clone();
            for ch in 0..2 {
                let k = n.ch_mut(ch);
                (k.escala, k.posicao, k.faixa, k.ligado) = (esc[ch], 0.0, None, true);
            }
            n.logica = false;
            n.tempo = crate::config::Timebase { escala: tempo, posicao: 0.0, amostragem: Some(rate), memoria: 0 };
            n.trigger = Default::default();
            Ok(n)
        })?;
        e.wait_new(Duration::from_secs(5), Duration::ZERO).map_err(|x| wait_text(ctx, x, 5.0))
    };
    let r = (|| {
        let probe = [old.a.ponta, old.b.ponta];
        // 1st look over the full range; 2nd with each channel already on its own range
        let mut esc = [1.25 * probe[0], 1.25 * probe[1]];
        let mut info: Vec<(f64, f64, bool)> = vec![];
        let mut cap = None;
        for _ in 0..2 {
            let c = look(esc, 0.02, Rate::M4)?;
            info = (0..2)
                .map(|ch| {
                    let an = Analysis::new(Wave::new(&c, Src::Ch(ch), 0..c.len()));
                    (an.min, an.max, an.max - an.min > 8.0 * an.w.lsb)
                })
                .collect();
            for ch in 0..2 {
                let top = info[ch].0.abs().max(info[ch].1.abs()).max(0.02 * probe[ch]);
                let step = units::step_125(top / 4.0 * 0.999, 1);
                esc[ch] = step.clamp(0.02 * probe[ch], 1.25 * probe[ch]);
            }
            cap = Some(c);
        }
        let c = cap.ok_or(tr!("sem captura", "no capture"))?;
        let freq = |c: &Capture, ch: usize| Analysis::new(Wave::new(c, Src::Ch(ch), 0..c.len())).get("frequencia", Src::Ch(ch));
        let live = (0..2).find(|ch| info[*ch].2);
        let mut hz = live.and_then(|ch| freq(&c, ch).valor);
        // above about 400 kHz, 4 MS/s is already misleading: check at 48 MS/s
        if let Some(ch) = live {
            let b = look(esc, 4e-6, Rate::M48)?;
            let r = freq(&b, ch);
            if r.n >= 2 && r.valor.is_some_and(|f| f > 1e5) {
                hz = r.valor;
            }
        }
        let n = e.configure(|c| {
            let mut n = c.clone();
            for ch in 0..2 {
                let k = n.ch_mut(ch);
                k.ligado = info[ch].2 || (live.is_none() && old.ch(ch).ligado);
                // two signals: A on the upper half, B on the lower; zero sits on a grid line
                let both = info[0].2 && info[1].2;
                let (mid, pp) = ((info[ch].0 + info[ch].1) / 2.0, info[ch].1 - info[ch].0);
                let fit = units::step_125(pp / if both { 3.7 } else { 7.0 } * 0.999, 1);
                k.escala = if info[ch].2 { esc[ch].max(fit) } else { esc[ch] };
                let target = if !both { 0.0 } else if ch == 0 { 2.0 } else { -2.0 };
                k.posicao = if info[ch].2 { (target - mid / k.escala).round() * k.escala } else { 0.0 };
            }
            let tempo = hz.map(|f| units::step_125(0.3 / f * 0.999, 1).clamp(5e-8, 0.02)).unwrap_or(1e-3);
            n.tempo = crate::config::Timebase { escala: tempo, posicao: 0.0, amostragem: None, memoria: 0 };
            let s = live.unwrap_or(0);
            n.trigger = crate::config::Trigger { fonte: s, nivel: round((info[s].0 + info[s].1) / 2.0, 4), ..Default::default() };
            Ok(n)
        })?;
        Ok::<_, String>((n, info, hz))
    })();
    match r {
        Ok((c, info, hz)) => {
            ctx.store.save_config(&c)?;
            let ch = |i: usize| json!({"min": round(info[i].0, 4), "max": round(info[i].1, 4), "sinal": info[i].2});
            let mut warn = config_warnings(&c);
            if !info.iter().any(|x| x.2) {
                warn.push(tr!("nenhum sinal que varie nos dois canais", "no varying signal on either channel").into());
            }
            Ok(json!({"canais": {"A": ch(0), "B": ch(1)}, "frequencia": hz, "configuracao": c, "aquisicao": plan_json(&c), "avisos": warn}))
        }
        Err(x) => {
            let _ = e.configure(|_| Ok(old));
            Err(x)
        }
    }
}

pub fn base64(b: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::with_capacity(b.len().div_ceil(3) * 4);
    for c in b.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            s.push(if i <= c.len() { T[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::{Signal, SimSource};

    fn ctx(a: fn(f64) -> f64, b: fn(f64) -> f64) -> (Ctx, std::path::PathBuf) {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!("lotoarch-teste-{}-{}", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
        let engine = Engine::start(Config::default(), Default::default(), Box::new(move || Ok(Box::new(SimSource::new(Box::new(a) as Signal, Box::new(b) as Signal, true)))));
        (Ctx { engine, store: Store::at(&dir), generator: Mutex::new(None), spectra: Default::default() }, dir)
    }
    fn sq(t: f64) -> f64 {
        if (t * 1000.0).rem_euclid(1.0) < 0.5 { 1.0 } else { 0.0 }
    }
    fn pwm(t: f64) -> f64 {
        if (t * 20e3).rem_euclid(1.0) < 0.25 { 3.0 } else { 0.0 }
    }

    #[test]
    fn auto_then_measure() {
        let (c, dir) = ctx(sq, pwm);
        let r = call(&c, "auto", &json!({})).unwrap();
        assert!((r["frequencia"].as_f64().unwrap() - 1000.0).abs() < 1.0, "{r}");
        assert_eq!((r["configuracao"]["A"]["escala"].as_f64(), r["configuracao"]["tempo"]["escala"].as_f64()), (Some(0.5), Some(5e-4)));
        let r = call(&c, "medir", &json!({"canal": "A,B", "medidas": "freq,duty", "capturas": 3})).unwrap();
        let v = |i: usize| r["medidas"][i]["valor"].as_f64().unwrap();
        assert!((v(0) - 1000.0).abs() < 1.0 && (v(1) - 50.0).abs() < 0.2 && (v(2) - 2e4).abs() < 20.0 && (v(3) - 25.0).abs() < 1.0, "{r}");
        assert_eq!(r["medidas"][0]["n"], 3);
        c.engine.quit();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn stopped_uses_the_frozen_capture_and_says_so() {
        let (c, dir) = ctx(sq, pwm);
        call(&c, "medir", &json!({})).unwrap();
        let id = call(&c, "parar", &json!({})).unwrap()["captura"]["id"].clone();
        let r = call(&c, "medir", &json!({})).unwrap();
        assert_eq!(r["captura"]["id"], id);
        assert!(r["avisos"][0].as_str().unwrap().contains("parada"));
        let r = call(&c, "medir", &json!({"nova": true})).unwrap();
        assert!(r["captura"]["id"].as_u64() > id.as_u64());
        assert_eq!(call(&c, "estado", &json!({})).unwrap()["execucao"], "parado");
        c.engine.quit();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn spectrum_ranges_and_averages() {
        let (c, dir) = ctx(sq, pwm);
        call(&c, "configurar", &json!({"tempo": {"escala": "2ms"}, "trigger": {"nivel": 0.5}})).unwrap();
        let r = call(&c, "espectro", &json!({"canal": "A", "medias": 4, "curva": 200, "eixo": "log", "maximos": true})).unwrap();
        assert!((r["fundamental"].as_f64().unwrap() - 1000.0).abs() < 2.0 && (r["thd_pct"].as_f64().unwrap() - 42.9).abs() < 0.5, "{r}");
        assert_eq!((r["medias"].as_u64(), r["harmonicos"].as_array().unwrap().len()), (Some(4), 10));
        assert_eq!(r["curva_hz_dbv"].as_array().unwrap().len(), r["maximos_hz_dbv"].as_array().unwrap().len());
        let r = call(&c, "espectro", &json!({"canal": "A", "fmin": "2.5k", "fmax": "6k", "picos": 1})).unwrap();
        assert!((r["picos"][0]["frequencia"].as_f64().unwrap() - 3000.0).abs() < 3.0, "{r}");
        // continuous average: adds new captures, ignores repeats, restarts on another signal
        let go = |ch: &str, new: bool| call(&c, "espectro", &json!({"canal": ch, "medias": 8, "acumular": "x", "nova": new})).unwrap()["medias"].as_u64().unwrap();
        assert_eq!((go("A", true), go("A", true)), (1, 2));
        call(&c, "parar", &json!({})).unwrap();
        let n = go("A", false);
        assert_eq!((go("A", false), go("B", false)), (n, 1));
        let f = dir.join("e.csv");
        call(&c, "espectro", &json!({"canal": "A", "arquivo": f, "fmax": "10k"})).unwrap();
        assert!(std::fs::read_to_string(f).unwrap().lines().count() > 150);
        c.engine.quit();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn no_trigger_explains_itself() {
        let (c, dir) = ctx(sq, pwm);
        call(&c, "configurar", &json!({"trigger": {"nivel": 3, "modo": "normal"}})).unwrap();
        let e = call(&c, "medir", &json!({"espera": 1.2})).unwrap_err();
        assert!(e.contains("nenhum evento") && e.contains("nível é 3 V"), "{e}");
        let r = call(&c, "unica", &json!({"espera": 0.2})).unwrap();
        assert_eq!(r["execucao"], "armado");
        c.engine.quit();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn bad_input_is_a_clear_error() {
        let (c, dir) = ctx(sq, pwm);
        for (t, a, hint) in [
            ("medir", json!({"canal": "C"}), "A, B, A+B"),
            ("medir", json!({"medidas": "beleza"}), "frequencia"),
            ("medir", json!({"capturas": 0}), "1 a 1000"),
            ("medir", json!({"canais": "A"}), "canal"),
            ("medir", json!({"de": 1, "ate": 0}), "menor"),
            ("nada", json!({}), "estado"),
            ("salvar", json!({"arquivo": "x.csv"}), "caminho completo"),
            ("gerador", json!({"frequencia": "20M"}), "13 MHz"),
            ("configuracao", json!({"acao": "salvar", "nome": "../x"}), "nome inválido"),
            ("calibrar", json!({"acao": "zero", "canal": "A"}), "0 V"),
            ("espectro", json!({"janela": "x"}), "hann"),
            ("espectro", json!({"eixo": "x"}), "log"),
            ("espectro", json!({"fmin": "3M", "fmax": "9M"}), "2 MHz"),
        ] {
            let e = call(&c, t, &a).unwrap_err();
            assert!(e.contains(hint), "{t} {a}: {e}");
        }
        c.engine.quit();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn user_calibration_corrects_gain() {
        let (c, dir) = ctx(|_| 2.0, |_| 0.0);
        let v = |c: &Ctx| call(c, "medir", &json!({"canal": "A", "medidas": "vmedia"})).unwrap()["medidas"][0]["valor"].as_f64().unwrap();
        assert!((v(&c) - 2.0).abs() < 0.03);
        call(&c, "calibrar", &json!({"acao": "ganho", "canal": "A", "tensao": 2.1})).unwrap();
        assert!((v(&c) - 2.1).abs() < 0.01);
        assert!(call(&c, "calibrar", &json!({"acao": "ganho", "canal": "A", "tensao": 20})).unwrap_err().contains("ponta"));
        call(&c, "calibrar", &json!({"acao": "zero", "canal": "B"})).unwrap();
        call(&c, "calibrar", &json!({"acao": "limpar", "canal": "A"})).unwrap();
        assert!((v(&c) - 2.0).abs() < 0.03);
        c.engine.quit();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn uart_from_the_wire() {
        let (c, dir) = ctx(crate::source::uart_demo, |_| 0.0);
        call(&c, "configurar", &json!({"A": {"escala": 1}, "tempo": {"escala": "200us"}, "trigger": {"nivel": 1.6, "borda": "descida"}})).unwrap();
        let r = call(&c, "decodificar", &json!({"protocolo": "uart"})).unwrap();
        assert_eq!((r["baud"].as_f64(), r["erros"].as_u64()), (Some(115200.0), Some(0)), "{r}");
        assert!(r["texto"].as_str().unwrap().contains("LotoArch"), "{r}");
        let e = call(&c, "decodificar", &json!({"protocolo": "i2c"})).unwrap_err();
        assert!(e.contains("B: sinal parado"), "{e}");
        c.engine.quit();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn base64_padding() {
        assert_eq!((base64(b"M"), base64(b"Ma"), base64(b"Man")), ("TQ==".into(), "TWE=".into(), "TWFu".into()));
    }
}
