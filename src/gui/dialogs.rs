//! Floating dialogs, one open at a time, as in the Rigol.

use super::widgets::*;
use super::{typed, App};
use crate::config::{Polarity, Slope, Sweep, TrigKind, When, CH};
use crate::measure;
use crate::proto::{Coupling, Range, Rate};
use crate::units::format as si;
use crate::{tr, trf};
use eframe::egui::{self, vec2, Align2, Color32, RichText, Ui};
use serde_json::json;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Dlg {
    Channel,
    Time,
    Trigger,
    Measures,
    Math,
    Fft,
    Xy,
    Decode,
    Generator,
    Files,
    Settings,
    Help,
}

/// Fields being edited that are not settings.
#[derive(Default)]
pub struct Form {
    pub ch: usize,
    pub real: String,
    pub name: String,
    pub names: Vec<String>,
    pub gen_on: bool,
    pub reset: bool,
}

impl App {
    pub(super) fn dialogs(&mut self, ctx: &egui::Context) {
        let Some(d) = self.dlg else { return };
        let title = match d {
            Dlg::Channel => tr!("Canal", "Channel"),
            Dlg::Time => tr!("Tempo e aquisição", "Time and acquisition"),
            Dlg::Trigger => "Trigger",
            Dlg::Measures => tr!("Medidas", "Measurements"),
            Dlg::Math => tr!("Conta entre canais", "Math between channels"),
            Dlg::Fft => tr!("Espectro (FFT)", "Spectrum (FFT)"),
            Dlg::Decode => tr!("Decodificar", "Decode"),
            Dlg::Generator => tr!("Gerador", "Generator"),
            Dlg::Files => tr!("Arquivo", "File"),
            Dlg::Help => tr!("Ajuda", "Help"),
            Dlg::Xy => "XY",
            Dlg::Settings => tr!("Configurações", "Settings"),
        };
        let mut open = true;
        let low = d == Dlg::Channel;
        egui::Window::new(title)
            .id(egui::Id::unique(("diálogo", d as u8)))
            .open(&mut open)
            .resizable(false)
            .collapsible(false)
            .pivot(if low { Align2::LEFT_BOTTOM } else { Align2::CENTER_TOP })
            .default_pos(if low { ctx.content_rect().left_bottom() + vec2(12.0, -90.0) } else { ctx.content_rect().center_top() + vec2(0.0, 110.0) })
            .show(ctx, |ui| match d {
                Dlg::Channel => self.channel(ui),
                Dlg::Time => self.time(ui),
                Dlg::Trigger => self.trigger(ui),
                Dlg::Measures => self.measures(ui),
                Dlg::Math => self.math(ui),
                Dlg::Fft => self.fft_dialog(ui),
                Dlg::Xy => self.xy_dialog(ui),
                Dlg::Decode => self.decode(ui),
                Dlg::Generator => self.generator(ui),
                Dlg::Files => self.files(ui),
                Dlg::Settings => self.settings(ui),
                Dlg::Help => help(ui),
            });
        if !open {
            self.dlg = None;
        }
    }

    fn channel(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            for ch in 0..2 {
                let on = self.form.ch == ch;
                let t = RichText::new(format!("  {}  ", CH[ch])).strong().color(if on { Color32::BLACK } else { CHANNEL[ch] });
                if ui.add(egui::Button::new(t).fill(if on { CHANNEL[ch] } else { CARD })).clicked() {
                    self.form.ch = ch;
                    self.sel = ch;
                }
            }
        });
        let ch = self.form.ch;
        let mut ponta = self.cfg.ch(ch).ponta;
        egui::Grid::new("canal").num_columns(2).spacing([14.0, 8.0]).show(ui, |ui| {
            let c = self.cfg.ch_mut(ch);
            let unit = c.unidade.clone();
            choose(ui, tr!("Mostrar", "Show"), &mut c.ligado, &NO_YES);
            number(ui, tr!("Escala por divisão", "Scale per division"), &mut c.escala, &unit, (1e-3 * c.ponta, 10.0 * c.ponta), Step::Decade);
            let step = c.escala / 10.0;
            number(ui, tr!("Posição", "Position"), &mut c.posicao, &unit, (-10.0 * c.escala, 10.0 * c.escala), Step::Add(step));
            choose(ui, tr!("Acoplamento", "Coupling"), &mut c.acoplamento, &[(Coupling::Dc, Coupling::Dc.name()), (Coupling::Ac, Coupling::Ac.name())]);
            let mut f = c.faixa;
            let opts: Vec<(Option<Range>, String)> = std::iter::once((None, "auto".to_string())).chain(Range::ALL.map(|r| (Some(r), format!("±{}", r.name())))).collect();
            let refs: Vec<(Option<Range>, &str)> = opts.iter().map(|(a, b)| (*a, b.as_str())).collect();
            choose(ui, tr!("Faixa da entrada", "Input range"), &mut f, &refs);
            c.faixa = f;
            choose(ui, tr!("Ponta", "Probe"), &mut ponta, &[(1.0, "1x"), (10.0, "10x"), (100.0, "100x"), (200.0, "200x"), (1000.0, "1000x")]);
            number(ui, tr!("Outra atenuação", "Other attenuation"), &mut ponta, "x", (1e-3, 1e6), Step::Decade);
            choose(ui, tr!("Inverter", "Invert"), &mut c.inverter, &NO_YES);
            let mut u = c.unidade.chars().next().unwrap_or('V');
            choose(ui, tr!("Unidade", "Unit"), &mut u, &[('V', "V"), ('A', "A"), ('W', "W"), ('U', "U")]);
            c.unidade = u.to_string();
            ui.label(tr!("Rótulo", "Label"));
            ui.add(egui::TextEdit::singleline(&mut c.rotulo).char_limit(24).desired_width(170.0));
            ui.end_row();
        });
        let old = self.cfg.ch(ch).ponta;
        if ponta != old {
            // the screen stays the same; the volts it represents change
            let f = ponta / old;
            let c = self.cfg.ch_mut(ch);
            (c.ponta, c.escala, c.posicao) = (ponta, c.escala * f, c.posicao * f);
            if self.cfg.trigger.fonte == ch {
                self.cfg.trigger.nivel *= f;
                self.cfg.trigger.nivel_baixo *= f;
            }
        }
        let c = self.cfg.ch(ch);
        ui.label(RichText::new(trf!("Mede de {} a {} nesta faixa.", "Measures from {} to {} in this range.", si(-c.range().volts() * c.ponta, &c.unidade, 3), si(c.range().volts() * c.ponta, &c.unidade, 3))).color(DIM));
        ui.collapsing(tr!("Calibrar esta faixa", "Calibrate this range"), |ui| {
            ui.label(tr!("Zero: encoste a ponta no terra dela. Ganho: ligue uma tensão contínua conhecida.", "Zero: touch the probe to its own ground. Gain: connect a known DC voltage."));
            ui.horizontal(|ui| {
                if ui.button(tr!("Zero", "Zero")).clicked() {
                    self.link.send("calibrar", "calibrar", json!({"acao": "zero", "canal": CH[ch]}));
                }
                ui.add(egui::TextEdit::singleline(&mut self.form.real).hint_text(tr!("tensão real", "true voltage")).desired_width(100.0));
                if ui.add_enabled(typed(&self.form.real).is_some(), egui::Button::new(tr!("Ganho", "Gain"))).clicked() {
                    self.link.send("calibrar", "calibrar", json!({"acao": "ganho", "canal": CH[ch], "tensao": self.form.real}));
                }
                if ui.button(tr!("Voltar à fábrica", "Back to factory")).clicked() {
                    self.link.send("calibrar", "calibrar", json!({"acao": "limpar", "canal": CH[ch]}));
                }
            });
        });
        if ch == 1 {
            ui.checkbox(&mut self.cfg.logica, tr!("Usar B como analisador lógico (4 entradas)", "Use B as a logic analyser (4 inputs)"));
        }
    }

    fn time(&mut self, ui: &mut Ui) {
        egui::Grid::new("tempo").num_columns(2).spacing([14.0, 8.0]).show(ui, |ui| {
            let t = &mut self.cfg.tempo;
            number(ui, tr!("Tempo por divisão", "Time per division"), &mut t.escala, "s", (5e-8, 10.0), Step::Decade);
            let step = t.escala / 10.0;
            number(ui, tr!("Posição (centro da tela)", "Position (screen centre)"), &mut t.posicao, "s", (-1e3, 1e3), Step::Add(step));
            choose(ui, tr!("Amostragem", "Sample rate"), &mut t.amostragem, &[(None, "auto"), (Some(Rate::M48), "48 M"), (Some(Rate::M4), "4 M"), (Some(Rate::M2_4), "2,4 M"), (Some(Rate::K500), "500 k")]);
            choose(ui, tr!("Memória por canal", "Memory per channel"), &mut t.memoria, &[(0, "a tela|the screen"), (1_000_000, "1 M"), (4_000_000, "4 M"), (16_000_000, "16 M"), (64_000_000, "64 M")]);
        });
        ui.separator();
        let l = |ui: &mut Ui, t: &str, c| ui.label(RichText::new(t).color(c));
        l(ui, tr!("CONTÍNUO, até 4 MS/s: nenhuma amostra se perde. Trigger confiável, captura longa.", "STREAM, up to 4 MS/s: no sample is lost. Reliable trigger, long captures."), OK);
        l(ui, tr!("RAJADA, 48 MS/s: blocos de 42,7 µs. Boa para bordas e tempo morto em sinal repetitivo.", "BURST, 48 MS/s: 42.7 µs blocks. Good for edges and dead time on a repeating signal."), TRIG);
        l(ui, tr!("Em automático, até 4 µs/div é rajada. Com mais memória que a tela, pare e use a roda para ampliar.", "In automatic, up to 4 µs/div is burst. With more memory than the screen, stop and use the wheel to zoom."), DIM);
    }

    fn trigger(&mut self, ui: &mut Ui) {
        let half = {
            let c = self.cfg.ch(self.cfg.trigger.fonte);
            c.range().volts() * c.ponta * 1.3
        };
        let esc = self.cfg.ch(self.cfg.trigger.fonte).escala;
        egui::Grid::new("trigger").num_columns(2).spacing([14.0, 8.0]).show(ui, |ui| {
            let t = &mut self.cfg.trigger;
            choose(ui, tr!("Tipo", "Type"), &mut t.tipo, &[(TrigKind::Borda, "borda|edge"), (TrigKind::Pulso, "largura de pulso|pulse width"), (TrigKind::Runt, "runt"), (TrigKind::Timeout, "timeout")]);
            choose(ui, tr!("Fonte", "Source"), &mut t.fonte, &[(0, "A"), (1, "B")]);
            if matches!(t.tipo, TrigKind::Borda | TrigKind::Timeout) {
                choose(ui, tr!("Borda", "Edge"), &mut t.borda, &[(Slope::Subida, "subida|rising"), (Slope::Descida, "descida|falling"), (Slope::Ambas, "ambas|either")]);
            }
            number(ui, if t.tipo == TrigKind::Runt { tr!("Nível de cima", "Upper level") } else { tr!("Nível", "Level") }, &mut t.nivel, "V", (-half, half), Step::Add(esc / 10.0));
            if t.tipo == TrigKind::Runt {
                number(ui, tr!("Nível de baixo", "Lower level"), &mut t.nivel_baixo, "V", (-half, half), Step::Add(esc / 10.0));
            }
            if matches!(t.tipo, TrigKind::Pulso | TrigKind::Runt) {
                choose(ui, tr!("Pulso", "Pulse"), &mut t.polaridade, &[(Polarity::Positiva, "positivo|positive"), (Polarity::Negativa, "negativo|negative")]);
            }
            if t.tipo == TrigKind::Pulso {
                choose(ui, tr!("Condição", "Condition"), &mut t.condicao, &[(When::Maior, "maior que|longer than"), (When::Menor, "menor que|shorter than"), (When::Entre, "entre|between")]);
            }
            if t.tipo == TrigKind::Timeout || (t.tipo == TrigKind::Pulso && t.condicao != When::Menor) {
                number(ui, if t.tipo == TrigKind::Timeout { tr!("Tempo sem borda", "Time without an edge") } else { tr!("Largura mínima", "Minimum width") }, &mut t.tempo_min, "s", (2e-8, 10.0), Step::Decade);
            }
            if t.tipo == TrigKind::Pulso && t.condicao != When::Maior {
                number(ui, tr!("Largura máxima", "Maximum width"), &mut t.tempo_max, "s", (2e-8, 10.0), Step::Decade);
            }
            choose(ui, tr!("Modo", "Mode"), &mut t.modo, &[(Sweep::Auto, "auto"), (Sweep::Normal, "normal")]);
            let mut h = t.holdoff;
            number(ui, "Holdoff", &mut h, "s", (0.0, 10.0), Step::Add(1e-4));
            t.holdoff = h;
            choose(ui, tr!("Rejeitar ruído", "Reject noise"), &mut t.rejeitar_ruido, &NO_YES);
        });
        if ui.button(tr!("Nível a 50 % do sinal (5)", "Level at 50 % of the signal (5)")).clicked() {
            self.level_half();
        }
        ui.label(RichText::new(tr!("Auto mostra a onda mesmo sem evento. Normal só mostra quando há evento: use para falha rara, em contínuo.", "Auto shows the waveform even without an event. Normal only shows it when there is one: use it for rare faults, in stream mode.")).color(DIM));
    }

    fn measures(&mut self, ui: &mut Ui) {
        let flip = |ui: &mut Ui, list: &mut Vec<String>, k: &str, name: &str| {
            let mut on = list.iter().any(|x| x == k);
            if ui.checkbox(&mut on, name).changed() {
                if on { list.push(k.into()) } else { list.retain(|x| x != k) }
            }
        };
        egui::Grid::new("medidas").num_columns(4).spacing([20.0, 6.0]).show(ui, |ui| {
            for (i, (k, name, _)) in measure::LIST.iter().enumerate() {
                flip(ui, &mut self.prefs.medidas, k, crate::lang::pick(name));
                if i % 4 == 3 {
                    ui.end_row();
                }
            }
        });
        ui.separator();
        ui.label(tr!("De A para B. Tempo morto de meia ponte: Atraso ↓↑ (A desliga, B liga) e Atraso ↑↓, que sai negativo (B desliga, A liga)", "From A to B. Half-bridge dead time: Delay ↓↑ (A turns off, B turns on) and Delay ↑↓, which comes out negative (B turns off, A turns on)"));
        egui::Grid::new("pares").num_columns(4).spacing([20.0, 6.0]).show(ui, |ui| {
            for (i, p) in measure::PAIR.iter().enumerate() {
                flip(ui, &mut self.prefs.pares, p.0, crate::lang::pick(p.1));
                if i % 4 == 3 {
                    ui.end_row();
                }
            }
        });
        ui.separator();
        ui.horizontal(|ui| {
            ui.checkbox(&mut self.prefs.estatistica, tr!("Estatística", "Statistics"));
            if ui.button(tr!("Zerar (C)", "Reset (C)")).clicked() {
                self.clear();
            }
            if ui.button(tr!("Medidas padrão", "Default measurements")).clicked() {
                self.prefs.medidas = measure::DEFAULT.map(String::from).to_vec();
                self.prefs.pares.clear();
            }
            if ui.button(tr!("Nenhuma", "None")).clicked() {
                self.prefs.medidas.clear();
                self.prefs.pares.clear();
            }
        });
        ui.label(RichText::new(tr!("Valem para o trecho que está na tela. Um traço (—) quer dizer que não dá para medir: pare o mouse nele para ver o motivo.", "They apply to what is on the screen. A dash (—) means it cannot be measured: hover over it to see why.")).color(DIM));
    }

    fn math(&mut self, ui: &mut Ui) {
        let mut s = self.prefs.conta.clone();
        egui::Grid::new("conta").num_columns(2).spacing([14.0, 8.0]).show(ui, |ui| {
            let mut i = ["", "A+B", "A-B", "A*B"].iter().position(|x| *x == s).unwrap_or(0);
            choose(ui, tr!("Conta", "Operation"), &mut i, &[(0, "nenhuma|none"), (1, "A + B"), (2, "A − B"), (3, "A × B")]);
            s = ["", "A+B", "A-B", "A*B"][i].into();
            number(ui, tr!("Escala por divisão", "Scale per division"), &mut self.prefs.conta_escala, "", (1e-6, 1e6), Step::Decade);
            let step = self.prefs.conta_escala / 10.0;
            number(ui, tr!("Posição", "Position"), &mut self.prefs.conta_posicao, "", (-1e7, 1e7), Step::Add(step));
        });
        if s != self.prefs.conta && !s.is_empty() && self.prefs.conta.is_empty() {
            self.prefs.conta_escala = self.cfg.a.escala.max(self.cfg.b.escala);
        }
        self.prefs.conta = s;
        ui.label(RichText::new(tr!("A − B mede uma tensão diferencial com duas pontas iguais.\nA × B dá potência: ponha a unidade A (ampère) no canal da corrente.", "A − B measures a differential voltage with two equal probes.\nA × B gives power: set unit A (ampere) on the current channel.")).color(DIM));
    }

    fn decode(&mut self, ui: &mut Ui) {
        let p = &mut self.prefs;
        egui::Grid::new("decod").num_columns(2).spacing([14.0, 8.0]).show(ui, |ui| {
            choose(ui, tr!("Decodificar", "Decode"), &mut p.decodificar, &NO_YES);
            let ps = ["uart", "i2c", "spi"];
            let mut i = ps.iter().position(|x| *x == p.protocolo).unwrap_or(0);
            choose(ui, tr!("Protocolo", "Protocol"), &mut i, &[(0, "UART"), (1, "I²C"), (2, "SPI")]);
            p.protocolo = ps[i].into();
            let mut b = p.dec_canal == "B";
            choose(ui, [tr!("Linha", "Line"), tr!("SCL (SDA no outro)", "SCL (SDA on the other)"), tr!("Clock (dados no outro)", "Clock (data on the other)")][i], &mut b, &[(false, "A"), (true, "B")]);
            p.dec_canal = if b { "B" } else { "A" }.into();
            if i == 0 {
                choose(ui, tr!("Taxa", "Rate"), &mut p.baud, &[(0.0, "auto"), (9600.0, "9600"), (19200.0, "19200"), (57600.0, "57600"), (115200.0, "115200"), (921600.0, "921600")]);
                number(ui, tr!("Outra taxa (0 = auto)", "Other rate (0 = auto)"), &mut p.baud, "", (0.0, 2e6), Step::Add(100.0));
                let par = ["nenhuma", "par", "impar"];
                let mut k = par.iter().position(|x| *x == p.paridade).unwrap_or(0);
                choose(ui, tr!("Paridade", "Parity"), &mut k, &[(0, "nenhuma|none"), (1, "par|even"), (2, "ímpar|odd")]);
                p.paridade = par[k].into();
                choose(ui, tr!("Repouso", "Idle"), &mut p.invertida, &[(false, "alto (TTL)|high (TTL)"), (true, "baixo (RS-232)|low (RS-232)")]);
            }
            if i == 2 {
                choose(ui, tr!("Lê na", "Samples on"), &mut p.dec_descida, &[(false, "subida|rising"), (true, "descida|falling")]);
                choose(ui, tr!("Primeiro bit", "First bit"), &mut p.lsb_primeiro, &[(false, "MSB"), (true, "LSB")]);
            }
            if i != 1 {
                choose(ui, "Bits", &mut p.bits, &[(7, "7"), (8, "8"), (9, "9"), (16, "16")]);
            }
        });
    }

    fn generator(&mut self, ui: &mut Ui) {
        egui::Grid::new("gerador").num_columns(2).spacing([14.0, 8.0]).show(ui, |ui| {
            let f = ["senoidal", "triangular", "quadrada"];
            let mut i = f.iter().position(|x| *x == self.prefs.gerador_forma).unwrap_or(0);
            choose(ui, tr!("Forma", "Shape"), &mut i, &[(0, "senoidal|sine"), (1, "triangular|triangle"), (2, "quadrada|square")]);
            self.prefs.gerador_forma = f[i].into();
            number(ui, tr!("Frequência", "Frequency"), &mut self.prefs.gerador_hz, "Hz", (1.0, 13e6), Step::Decade);
        });
        ui.horizontal(|ui| {
            if ui.button(if self.form.gen_on { tr!("Aplicar", "Apply") } else { tr!("Ligar", "Turn on") }).clicked() {
                self.link.send("gerador", "gerador", json!({"ligar": true, "forma": self.prefs.gerador_forma, "frequencia": self.prefs.gerador_hz}));
            }
            if ui.button(tr!("Desligar", "Turn off")).clicked() {
                self.link.send("gerador", "gerador", json!({"ligar": false}));
            }
        });
        ui.label(RichText::new(tr!("A amplitude é ajustada no botão do próprio aparelho.", "The amplitude is set with the knob on the device itself.")).color(DIM));
    }

    fn files(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            if ui.button(tr!("Salvar imagem (Ctrl+S)", "Save image (Ctrl+S)")).clicked() {
                self.save_image();
            }
            if ui.button(tr!("Salvar CSV do que está na tela", "Save what is on screen as CSV")).clicked() {
                self.save_csv();
            }
        });
        ui.separator();
        ui.label(tr!("Configurações", "Setups"));
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.form.name).hint_text(tr!("nome", "name")).desired_width(180.0));
            if ui.add_enabled(!self.form.name.trim().is_empty(), egui::Button::new(tr!("Guardar a atual", "Save the current one"))).clicked() {
                self.link.send("arquivo", "configuracao", json!({"acao": "salvar", tr!("nome", "name"): self.form.name.trim()}));
                self.link.send("nomes", "configuracao", json!({}));
            }
        });
        for n in self.form.names.clone() {
            if ui.button(trf!("Abrir “{n}”", "Open “{n}”")).clicked() {
                self.link.send("config", "configuracao", json!({"acao": "abrir", tr!("nome", "name"): n}));
            }
        }
        ui.separator();
        if !self.form.reset {
            self.form.reset = ui.button(tr!("Voltar à configuração inicial…", "Back to the initial setup…")).clicked();
        } else {
            ui.horizontal(|ui| {
                ui.label(tr!("Perde os ajustes atuais. Confirma?", "This loses the current settings. Confirm?"));
                if ui.button(tr!("Sim", "Yes")).clicked() {
                    self.link.send("config", "configuracao", json!({"acao": "padrao"}));
                    self.form.reset = false;
                }
                if ui.button(tr!("Não", "No")).clicked() {
                    self.form.reset = false;
                }
            });
        }
        if self.sim {
            ui.label(RichText::new(tr!("Modo simulado: sem aparelho.", "Simulated mode: no device.")).color(TRIG));
        }
    }

    fn settings(&mut self, ui: &mut Ui) {
        let mut en = crate::lang::en();
        egui::Grid::new("ajustes").num_columns(2).spacing([14.0, 10.0]).show(ui, |ui| {
            // each language under its own name, for those who cannot read the other
            choose(ui, "Idioma / Language", &mut en, &[(false, "Português"), (true, "English")]);
            let p = &mut self.prefs;
            let z = [0.8, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0];
            let names: Vec<(f32, String)> = z.iter().map(|z| (*z, format!("{:.0} %", z * 100.0))).collect();
            let opts: Vec<(f32, &str)> = names.iter().map(|(z, n)| (*z, n.as_str())).collect();
            choose(ui, tr!("Tamanho da interface", "Interface size"), &mut p.tamanho, &opts);
            choose(ui, tr!("Espessura do traço", "Trace thickness"), &mut p.traco, &[(0.7, "fina|thin"), (1.0, "normal"), (1.5, "grossa|thick"), (2.2, "muito grossa|very thick")]);
            ui.label(tr!("Brilho da grade", "Grid brightness"));
            ui.add(egui::Slider::new(&mut p.grade, 0.2..=1.8).show_value(false));
            ui.end_row();
            choose(ui, tr!("Marcar as amostras", "Mark the samples"), &mut p.pontos, &NO_YES);
            choose(ui, tr!("Telas na persistência", "Persistence screens"), &mut p.telas, &[(8, "8"), (24, "24"), (60, "60")]);
            ui.label(tr!("Pasta de imagens e CSV", "Folder for images and CSV"));
            ui.add(egui::TextEdit::singleline(&mut p.pasta).hint_text(tr!("Imagens e Documentos", "Pictures and Documents")).desired_width(330.0));
            ui.end_row();
        });
        if en != crate::lang::en() {
            self.link.send("idioma", "idioma", json!({"lingua": if en { "en" } else { "pt" }}));
        }
        ui.separator();
        if ui.button(tr!("Voltar à aparência inicial", "Reset appearance")).clicked() {
            let d = super::Prefs::default();
            let p = &mut self.prefs;
            (p.tamanho, p.traco, p.grade, p.pontos, p.telas) = (d.tamanho, d.traco, d.grade, d.pontos, d.telas);
        }
        ui.label(RichText::new(tr!("O idioma vale também para a linha de comando e o MCP. Ctrl + e Ctrl − mudam o tamanho; Ctrl 0 volta.", "The language also applies to the command line and MCP. Ctrl + and Ctrl − change the size; Ctrl 0 resets it.")).color(DIM));
        ui.label(RichText::new(format!("LotoArch {}   {}", env!("CARGO_PKG_VERSION"), self.status("aparelho").as_str().unwrap_or(""))).color(DIM));
    }
}

fn help(ui: &mut Ui) {
    ui.label(RichText::new(tr!("Limites do OSC482F", "OSC482F limits")).strong().color(WARN));
    ui.label(tr!("• A entrada vai a ±5 V, ou ±50 V com ponta 10x. Acima disso, ponta 100x ou diferencial.", "• The input takes ±5 V, or ±50 V with a 10x probe. Above that, use a 100x or differential probe."));
    ui.label(tr!("• O terra da ponta é o terra do computador: nunca o ligue a um ponto com tensão.", "• The probe ground is the computer's ground: never connect it to a live point."));
    ui.label(tr!("• Em rajada (48 MS/s) o aparelho só olha 0,4 % do tempo: evento raro pede o modo contínuo.", "• In burst (48 MS/s) the device only looks 0.4 % of the time: rare events need stream mode."));
    ui.separator();
    egui::Grid::new("ajuda").num_columns(4).spacing([18.0, 5.0]).show(ui, |ui| {
        let k = [
            ("Espaço|Space", "rodar, parar|run, stop"),
            ("S", "única|single"),
            ("A", "ajuste automático|auto setup"),
            ("F", "forçar|force"),
            ("1  2", "canal A, canal B|channel A, channel B"),
            ("PgUp  PgDn", "V/div do canal|channel V/div"),
            ("↑  ↓", "posição do canal|channel position"),
            ("0", "zera a posição|resets the position"),
            ("+  −", "tempo por divisão|time per division"),
            ("←  →", "posição no tempo|time position"),
            ("Home", "centraliza o trigger|centres the trigger"),
            ("Alt+↑  Alt+↓", "nível do trigger|trigger level"),
            ("5", "nível a 50 %|level at 50 %"),
            ("E", "troca a borda|changes the edge"),
            ("T", "menu do trigger|trigger menu"),
            ("O", "menu do tempo|time menu"),
            ("M", "medidas|measurements"),
            ("U", "cursores|cursors"),
            ("H", "conta entre canais|math between channels"),
            ("V", "FFT"),
            ("X", "XY"),
            ("D", "decodificar|decode"),
            ("P", "persistência|persistence"),
            ("C", "limpa estatística e médias|clears statistics and averages"),
            ("Ctrl+S", "salva a imagem da janela|saves the window image"),
            ("Ctrl+,", "configurações|settings"),
            ("Ctrl +  Ctrl −", "tamanho da interface|interface size"),
            ("F11", "tela cheia|full screen"),
        ];
        for (i, (a, b)) in k.iter().enumerate() {
            ui.label(RichText::new(crate::lang::pick(a)).monospace().color(OK));
            ui.label(crate::lang::pick(b));
            if i % 2 == 1 {
                ui.end_row();
            }
        }
    });
    ui.separator();
    ui.label(tr!(
        "Onda: roda = tempo; Ctrl+roda = V/div; Shift+roda = anda no tempo; arraste as bandeiras.\nFFT: roda = frequência; Ctrl+roda = amplitude; Shift+roda = anda; arraste move os dois eixos.\nXY: roda = os dois eixos; Ctrl+roda = vertical; Shift+roda = horizontal; arraste move.\nEm todos: botão direito abre o menu; no FFT e no XY, duplo clique ajusta a escala.",
        "Waveform: wheel = time; Ctrl+wheel = V/div; Shift+wheel = pan in time; drag the flags.\nFFT: wheel = frequency; Ctrl+wheel = amplitude; Shift+wheel = pan; drag moves both axes.\nXY: wheel = both axes; Ctrl+wheel = vertical; Shift+wheel = horizontal; drag moves.\nIn all of them: right click opens the menu; in FFT and XY, double click autoscales."
    ));
}
