//! Oscilloscope settings: channels, time base and trigger. It is what CLI, MCP and window change.

use crate::{tr, trf};
use crate::proto::{Coupling, Range, Rate, BURST_SAMPLES};
use crate::units;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

pub const HDIV: f64 = 10.0;
pub const VDIV: f64 = 8.0;
/// Maximum memory per channel, in samples.
pub const MAX_MEMORY: usize = 64_000_000;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Channel {
    pub ligado: bool,
    /// Volts per division, probe factor included.
    pub escala: f64,
    /// Zero offset on screen, in volts (positive = up).
    pub posicao: f64,
    /// Fixed input range; `None` = chosen from the scale.
    pub faixa: Option<Range>,
    pub acoplamento: Coupling,
    /// Probe attenuation: 1, 10, 100…
    pub ponta: f64,
    pub inverter: bool,
    pub rotulo: String,
    pub unidade: String,
}

impl Default for Channel {
    fn default() -> Self {
        Channel {
            ligado: true,
            escala: 1.0,
            posicao: 0.0,
            faixa: None,
            acoplamento: Coupling::Dc,
            ponta: 1.0,
            inverter: false,
            rotulo: String::new(),
            unidade: "V".into(),
        }
    }
}

impl Channel {
    /// Range used on the device: the fixed one, or the smallest that shows the whole screen.
    pub fn range(&self) -> Range {
        self.faixa.unwrap_or_else(|| {
            let half = self.escala * VDIV / 2.0;
            Range::for_volts((half + self.posicao.abs()).max(half) / self.ponta)
        })
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Timebase {
    /// Seconds per division.
    pub escala: f64,
    /// Instant at the center of the screen, relative to the trigger.
    pub posicao: f64,
    /// Fixed rate; `None` = automatic.
    pub amostragem: Option<Rate>,
    /// Samples per channel; 0 = only what fits on screen.
    pub memoria: usize,
}

impl Default for Timebase {
    fn default() -> Self {
        Timebase { escala: 5e-4, posicao: 0.0, amostragem: None, memoria: 0 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TrigKind {
    Borda,
    Pulso,
    Runt,
    Timeout,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Slope {
    Subida,
    Descida,
    Ambas,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Polarity {
    Positiva,
    Negativa,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum When {
    Maior,
    Menor,
    Entre,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Sweep {
    Auto,
    Normal,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Trigger {
    pub tipo: TrigKind,
    /// 0 = A, 1 = B.
    #[serde(with = "ch_name")]
    pub fonte: usize,
    pub borda: Slope,
    /// Level in volts (probe included). For runt, the upper level.
    pub nivel: f64,
    /// Lower level, runt only.
    pub nivel_baixo: f64,
    pub polaridade: Polarity,
    pub condicao: When,
    pub tempo_min: f64,
    pub tempo_max: f64,
    pub modo: Sweep,
    pub holdoff: f64,
    /// Larger hysteresis, for noisy signals.
    pub rejeitar_ruido: bool,
}

impl Default for Trigger {
    fn default() -> Self {
        Trigger {
            tipo: TrigKind::Borda,
            fonte: 0,
            borda: Slope::Subida,
            nivel: 0.5,
            nivel_baixo: 0.0,
            polaridade: Polarity::Positiva,
            condicao: When::Maior,
            tempo_min: 1e-6,
            tempo_max: 1e-3,
            modo: Sweep::Auto,
            holdoff: 0.0,
            rejeitar_ruido: false,
        }
    }
}

mod ch_name {
    use serde::{Deserialize, Deserializer, Serializer};
    pub fn serialize<S: Serializer>(v: &usize, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(super::CH[*v & 1])
    }
    pub fn deserialize<'d, D: Deserializer<'d>>(d: D) -> Result<usize, D::Error> {
        let s = String::deserialize(d)?;
        super::channel(&s).map_err(serde::de::Error::custom)
    }
}

pub const CH: [&str; 2] = ["A", "B"];

/// "A"/"B" (also "1"/"2", "CH1"…) → index.
pub fn channel(s: &str) -> Result<usize, String> {
    match s.trim().to_uppercase().trim_start_matches("CH").trim_start_matches("CANAL").trim() {
        "A" | "1" => Ok(0),
        "B" | "2" => Ok(1),
        _ => Err(trf!("canal \"{s}\" não existe; use A ou B", "channel \"{s}\" does not exist; use A or B")),
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Config {
    #[serde(rename = "A")]
    pub a: Channel,
    #[serde(rename = "B")]
    pub b: Channel,
    pub tempo: Timebase,
    pub trigger: Trigger,
    /// Channel B becomes a 4-input logic analyzer.
    pub logica: bool,
}

/// How screen and memory turn into samples.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Plan {
    pub rate: Rate,
    /// Samples before the trigger (may be negative, with the whole screen after it).
    pub pre: i64,
    /// Total samples per channel.
    pub total: usize,
}

impl Config {
    pub fn ch(&self, i: usize) -> &Channel {
        if i == 0 { &self.a } else { &self.b }
    }
    pub fn ch_mut(&mut self, i: usize) -> &mut Channel {
        if i == 0 { &mut self.a } else { &mut self.b }
    }
    /// Screen duration, in seconds.
    pub fn window(&self) -> f64 {
        self.tempo.escala * HDIV
    }
    /// Slow screen in auto mode: the wave rolls instead of waiting for the trigger.
    pub fn rolls(&self) -> bool {
        self.trigger.modo == Sweep::Auto && self.tempo.escala >= 0.05
    }

    pub fn plan(&self) -> Plan {
        let w = self.window();
        let need = |r: Rate| (w * r.hz()).ceil() as usize + 2;
        let rate = self.tempo.amostragem.unwrap_or_else(|| {
            // A burst covers 42.7 µs. The screen may move within it, but the trigger has to fit too.
            let reach = (w / 2.0 + self.tempo.posicao.abs()).max(w);
            if reach * Rate::M48.hz() + 2.0 <= BURST_SAMPLES as f64 && self.tempo.memoria <= BURST_SAMPLES {
                Rate::M48
            } else if need(Rate::M4) <= 8_000_100 {
                Rate::M4
            } else {
                Rate::K500
            }
        });
        let n = need(rate);
        let total = if rate.is_burst() { n.min(BURST_SAMPLES) } else { n.max(self.tempo.memoria).min(MAX_MEMORY) };
        let extra = (total as i64 - n as i64) / 2;
        let pre = ((w / 2.0 - self.tempo.posicao) * rate.hz()).round() as i64 + extra;
        Plan { rate, pre, total }
    }

    /// Checks the limits; the error says what is accepted.
    pub fn check(&self) -> Result<(), String> {
        for (i, c) in [&self.a, &self.b].into_iter().enumerate() {
            let n = CH[i];
            if !(1e-3..=1e6).contains(&c.ponta) {
                return Err(trf!("{n}.ponta deve ficar entre 0,001 e 1000000 (é a atenuação: 1, 10, 100…)", "{n}.ponta must be between 0.001 and 1000000 (it is the attenuation: 1, 10, 100…)"));
            }
            let (lo, hi) = (1e-3 * c.ponta, 10.0 * c.ponta);
            if !(lo * 0.999..=hi * 1.001).contains(&c.escala) {
                return Err(trf!("{n}.escala deve ficar entre {} e {} por divisão com a ponta {}x", "{n}.escala must be between {} and {} per division with the {}x probe", units::format(lo, "V", 3), units::format(hi, "V", 3), c.ponta));
            }
            if !c.posicao.is_finite() || c.posicao.abs() > 100.0 * c.ponta {
                return Err(trf!("{n}.posicao fora do limite (±{})", "{n}.posicao out of range (±{})", units::format(100.0 * c.ponta, "V", 3)));
            }
        }
        let t = &self.tempo;
        if !(5e-8 * 0.999..=10.0 * 1.001).contains(&t.escala) {
            return Err(tr!("tempo.escala deve ficar entre 50 ns e 10 s por divisão", "tempo.escala must be between 50 ns and 10 s per division").into());
        }
        if !t.posicao.is_finite() || t.posicao.abs() > 100.0 {
            return Err(tr!("tempo.posicao deve ficar entre −100 s e 100 s", "tempo.posicao must be between −100 s and 100 s").into());
        }
        if t.memoria > MAX_MEMORY {
            return Err(trf!("tempo.memoria vai até {MAX_MEMORY} amostras por canal (0 = automática)", "tempo.memoria goes up to {MAX_MEMORY} samples per channel (0 = automatic)"));
        }
        if let Some(r) = t.amostragem {
            let n = self.window() * r.hz();
            if r.is_burst() && n + 2.0 > BURST_SAMPLES as f64 {
                return Err(tr!("em 48 MS/s o aparelho só entrega 42,7 µs contínuos: use tempo.escala até 4 µs/div, ou amostragem 4M", "at 48 MS/s the device only delivers 42.7 µs in a row: use tempo.escala up to 4 µs/div, or amostragem 4M").into());
            }
            if r.is_burst() && (self.window() / 2.0 + t.posicao.abs()) * r.hz() + 2.0 > BURST_SAMPLES as f64 {
                return Err(tr!("com essa posição o trigger sai da rajada de 42,7 µs: aproxime tempo.posicao de zero, ou use amostragem 4M", "at that position the trigger leaves the 42.7 µs burst: bring tempo.posicao closer to zero, or use amostragem 4M").into());
            }
            if n > MAX_MEMORY as f64 {
                return Err(trf!("{}/div em {} passa da memória de {MAX_MEMORY} amostras: use uma taxa menor", "{}/div at {} exceeds the {MAX_MEMORY} sample memory: use a lower rate", units::format(t.escala, "s", 3), r.name()));
            }
        }
        let g = &self.trigger;
        if !g.nivel.is_finite() || !g.nivel_baixo.is_finite() {
            return Err(tr!("trigger.nivel deve ser um número em volts", "trigger.nivel must be a number in volts").into());
        }
        if g.tipo == TrigKind::Runt && g.nivel_baixo >= g.nivel {
            return Err(tr!("no runt, trigger.nivel_baixo deve ser menor que trigger.nivel", "for runt, trigger.nivel_baixo must be lower than trigger.nivel").into());
        }
        if !(0.0..=10.0).contains(&g.holdoff) {
            return Err(tr!("trigger.holdoff deve ficar entre 0 e 10 s", "trigger.holdoff must be between 0 and 10 s").into());
        }
        if !(0.0..=100.0).contains(&g.tempo_min) || !(0.0..=100.0).contains(&g.tempo_max) {
            return Err(tr!("trigger.tempo_min e tempo_max devem ficar entre 0 e 100 s", "trigger.tempo_min and tempo_max must be between 0 and 100 s").into());
        }
        if g.condicao == When::Entre && g.tipo == TrigKind::Pulso && g.tempo_min >= g.tempo_max {
            return Err(tr!("trigger.tempo_min deve ser menor que tempo_max", "trigger.tempo_min must be lower than tempo_max").into());
        }
        if self.logica && g.fonte == 1 {
            return Err(tr!("com logica ligada o canal B não serve de fonte do trigger: use trigger.fonte=A", "with logica on, channel B cannot be the trigger source: use trigger.fonte=A").into());
        }
        Ok(())
    }

    /// New settings with the changes in `v` (partial, as a tree: {"A":{"escala":"500m"}}).
    pub fn merged(&self, v: &Value) -> Result<Config, String> {
        let Value::Object(m) = v else { return Err(tr!("a configuração deve ser um objeto", "the configuration must be an object").into()) };
        let mut c = self.clone();
        for (k, v) in m {
            match k.as_str() {
                "A" | "a" => set_channel(&mut c.a, "A", v)?,
                "B" | "b" => set_channel(&mut c.b, "B", v)?,
                "tempo" => set_time(&mut c.tempo, v)?,
                "trigger" => set_trigger(&mut c.trigger, v)?,
                "logica" => c.logica = boolean(k, v)?,
                _ => return Err(trf!("\"{k}\" não existe; use A, B, tempo, trigger ou logica", "\"{k}\" does not exist; use A, B, tempo, trigger or logica")),
            }
        }
        // B became logic: the trigger, which cannot stay on it, moves to A.
        if c.logica && !self.logica && m.get("trigger").is_none_or(|t| t.get("fonte").is_none()) {
            c.trigger.fonte = 0;
        }
        // Changing the probe changes the reading; the trigger level follows.
        let t = &mut c.trigger;
        let f = if t.fonte == 0 { c.a.ponta / self.a.ponta } else { c.b.ponta / self.b.ponta };
        if f != 1.0 && t.fonte == self.trigger.fonte && t.nivel == self.trigger.nivel && t.nivel_baixo == self.trigger.nivel_baixo {
            t.nivel *= f;
            t.nivel_baixo *= f;
        }
        c.check()?;
        Ok(c)
    }
}

fn object<'a>(name: &str, v: &'a Value) -> Result<&'a Map<String, Value>, String> {
    v.as_object().ok_or_else(|| trf!("{name} deve ser um objeto, por exemplo {name}.escala=…", "{name} must be an object, for example {name}.escala=…"))
}
fn number(k: &str, v: &Value) -> Result<f64, String> {
    units::value(v).ok_or_else(|| trf!("{k}: {v} não é um número (exemplos: 0.5, \"500m\", \"100us\")", "{k}: {v} is not a number (examples: 0.5, \"500m\", \"100us\")"))
}
fn boolean(k: &str, v: &Value) -> Result<bool, String> {
    match v {
        Value::Bool(b) => Ok(*b),
        Value::String(s) => match s.to_lowercase().as_str() {
            "true" | "sim" | "yes" | "on" | "1" | "ligado" => Ok(true),
            "false" | "nao" | "não" | "no" | "off" | "0" | "desligado" => Ok(false),
            _ => Err(trf!("{k}: use sim ou nao", "{k}: use sim (yes) or nao (no)")),
        },
        Value::Number(n) if n.as_i64() == Some(1) => Ok(true),
        Value::Number(n) if n.as_i64() == Some(0) => Ok(false),
        _ => Err(trf!("{k}: use sim ou nao", "{k}: use sim (yes) or nao (no)")),
    }
}
/// Value from a closed list; the error shows the list.
fn choice<T: for<'d> Deserialize<'d>>(k: &str, v: &Value, options: &str) -> Result<T, String> {
    let s = v.as_str().map(|s| s.trim().to_string()).unwrap_or_else(|| v.to_string());
    let tries = [s.clone(), s.to_lowercase(), s.to_uppercase()];
    tries.into_iter().find_map(|t| serde_json::from_value(Value::String(t)).ok()).ok_or_else(|| trf!("{k}: \"{s}\" não existe; use {options}", "{k}: \"{s}\" does not exist; use {options}"))
}

fn set_channel(c: &mut Channel, name: &str, v: &Value) -> Result<(), String> {
    let m = object(name, v)?;
    // The probe first: it changes what scale and position mean.
    if let Some(v) = m.get("ponta") {
        let p = number("ponta", v)?;
        if p > 0.0 && p.is_finite() {
            let f = p / c.ponta;
            c.escala *= f;
            c.posicao *= f;
        }
        c.ponta = p;
    }
    for (k, v) in m {
        let n = format!("{name}.{k}");
        match k.as_str() {
            "ponta" => {}
            "ligado" => c.ligado = boolean(&n, v)?,
            "escala" => c.escala = number(&n, v)?,
            "posicao" => c.posicao = number(&n, v)?,
            "faixa" => {
                let s = v.as_str().map(String::from).unwrap_or_else(|| v.to_string());
                c.faixa = if v.is_null() || s.eq_ignore_ascii_case("auto") {
                    None
                } else {
                    Some(Range::parse(&s).ok_or_else(|| trf!("{n}: \"{s}\" não existe; use auto, 5V, 2.5V, 1V, 500mV, 250mV ou 100mV (na entrada do aparelho)", "{n}: \"{s}\" does not exist; use auto, 5V, 2.5V, 1V, 500mV, 250mV or 100mV (at the device input)"))?)
                }
            }
            "acoplamento" => c.acoplamento = choice(&n, v, tr!("CC ou CA", "CC (DC) or CA (AC)"))?,
            "inverter" => c.inverter = boolean(&n, v)?,
            "rotulo" => c.rotulo = v.as_str().unwrap_or_default().chars().take(24).collect(),
            "unidade" => {
                let u = v.as_str().unwrap_or_default();
                if !["V", "A", "W", "U"].contains(&u) {
                    return Err(format!("{n}: use V, A, W ou U"));
                }
                c.unidade = u.into();
            }
            _ => return Err(trf!("{n} não existe; use ligado, escala, posicao, faixa, acoplamento, ponta, inverter, rotulo ou unidade", "{n} does not exist; use ligado, escala, posicao, faixa, acoplamento, ponta, inverter, rotulo or unidade")),
        }
    }
    Ok(())
}

fn set_time(t: &mut Timebase, v: &Value) -> Result<(), String> {
    for (k, v) in object("tempo", v)? {
        let n = format!("tempo.{k}");
        match k.as_str() {
            "escala" => t.escala = number(&n, v)?,
            "posicao" => t.posicao = number(&n, v)?,
            "amostragem" => {
                let auto = v.is_null() || v.as_str().is_some_and(|s| s.eq_ignore_ascii_case("auto"));
                t.amostragem = if auto {
                    None
                } else {
                    let hz = number(&n, v)?;
                    Some(Rate::ALL.into_iter().find(|r| (r.hz() - hz).abs() < 1.0).ok_or_else(|| format!("{n}: use auto, 48M, 4M, 2.4M ou 500k"))?)
                }
            }
            "memoria" => {
                let x = if v.as_str().is_some_and(|s| s.eq_ignore_ascii_case("auto")) { 0.0 } else { number(&n, v)? };
                if x < 0.0 {
                    return Err(trf!("{n} não pode ser negativa", "{n} cannot be negative"));
                }
                t.memoria = x as usize;
            }
            _ => return Err(trf!("{n} não existe; use escala, posicao, amostragem ou memoria", "{n} does not exist; use escala, posicao, amostragem or memoria")),
        }
    }
    Ok(())
}

fn set_trigger(g: &mut Trigger, v: &Value) -> Result<(), String> {
    for (k, v) in object("trigger", v)? {
        let n = format!("trigger.{k}");
        match k.as_str() {
            "tipo" => g.tipo = choice(&n, v, tr!("borda, pulso, runt ou timeout", "borda (edge), pulso (pulse), runt or timeout"))?,
            "fonte" => g.fonte = channel(v.as_str().unwrap_or_default())?,
            "borda" => g.borda = choice(&n, v, tr!("subida, descida ou ambas", "subida (rising), descida (falling) or ambas (either)"))?,
            "nivel" => g.nivel = number(&n, v)?,
            "nivel_baixo" => g.nivel_baixo = number(&n, v)?,
            "polaridade" => g.polaridade = choice(&n, v, tr!("positiva ou negativa", "positiva or negativa"))?,
            "condicao" => g.condicao = choice(&n, v, tr!("maior, menor ou entre", "maior (longer), menor (shorter) or entre (between)"))?,
            "tempo_min" => g.tempo_min = number(&n, v)?,
            "tempo_max" => g.tempo_max = number(&n, v)?,
            "modo" => g.modo = choice(&n, v, tr!("auto ou normal (para uma captura só, use a ferramenta unica)", "auto or normal (for a single capture, use the unica tool)"))?,
            "holdoff" => g.holdoff = number(&n, v)?,
            "rejeitar_ruido" => g.rejeitar_ruido = boolean(&n, v)?,
            _ => {
                return Err(trf!("{n} não existe; use tipo, fonte, borda, nivel, nivel_baixo, polaridade, condicao, tempo_min, tempo_max, modo, holdoff ou rejeitar_ruido", "{n} does not exist; use tipo, fonte, borda, nivel, nivel_baixo, polaridade, condicao, tempo_min, tempo_max, modo, holdoff or rejeitar_ruido"
                ));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn partial_change() {
        let c = Config::default().merged(&json!({"A": {"escala": "500m", "acoplamento": "ca"}, "tempo": {"escala": "100us"}, "trigger": {"fonte": "b", "borda": "descida"}})).unwrap();
        assert_eq!((c.a.escala, c.a.acoplamento, c.a.range()), (0.5, Coupling::Ac, Range::V2_5));
        assert_eq!((c.tempo.escala, c.trigger.fonte, c.trigger.borda), (1e-4, 1, Slope::Descida));
        assert_eq!(c.b, Channel::default());
    }

    #[test]
    fn absurd_input_says_what_is_accepted() {
        let c = Config::default();
        for (v, hint) in [
            (json!({"C": {}}), "A, B"),
            (json!({"A": {"escala": -1}}), "por divisão"),
            (json!({"A": {"escala": "NaN"}}), "não é um número"),
            (json!({"A": {"ponta": 0}}), "ponta"),
            (json!({"tempo": {"escala": -1e-3}}), "50 ns"),
            (json!({"tempo": {"amostragem": "100M"}}), "48M"),
            (json!({"tempo": {"amostragem": "48M", "escala": "1ms"}}), "42,7"),
            (json!({"trigger": {"fonte": "C"}}), "A ou B"),
            (json!({"trigger": {"tipo": "video"}}), "timeout"),
            (json!([1]), "objeto"),
        ] {
            let e = c.merged(&v).unwrap_err();
            assert!(e.contains(hint), "{v}: {e}");
        }
    }

    #[test]
    fn probe_keeps_the_picture() {
        let c = Config::default().merged(&json!({"A": {"ponta": 10}})).unwrap();
        assert_eq!((c.a.escala, c.a.range()), (10.0, Range::V5));
        // the scale given along with it wins
        let c = Config::default().merged(&json!({"A": {"ponta": 10, "escala": 2}})).unwrap();
        assert_eq!((c.a.escala, c.a.range()), (2.0, Range::V1));
    }

    #[test]
    fn plan_picks_burst_only_when_it_fits() {
        let mut c = Config::default();
        c.tempo.escala = 4e-6;
        assert_eq!(c.plan(), Plan { rate: Rate::M48, pre: 960, total: 1922 });
        c.tempo.escala = 5e-6;
        assert_eq!(c.plan().rate, Rate::M4);
        c.tempo.escala = 1e-6;
        c.tempo.posicao = 1e-3; // long after the trigger: does not fit in a burst
        assert_eq!(c.plan(), Plan { rate: Rate::M4, pre: -3980, total: 42 });
        c.tempo = Timebase { escala: 0.2, ..Default::default() };
        assert_eq!(c.plan().rate, Rate::M4);
        c.tempo.escala = 10.0;
        assert_eq!((c.plan().rate, c.plan().total), (Rate::K500, 50_000_002));
    }

    #[test]
    fn extra_memory_goes_to_both_sides() {
        let mut c = Config::default();
        c.tempo = Timebase { escala: 1e-4, memoria: 104_002, ..Default::default() };
        assert_eq!(c.plan(), Plan { rate: Rate::M4, pre: 2000 + 50_000, total: 104_002 });
    }
}
