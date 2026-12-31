//! Window parts: number field with prefix, option switch and colors.

use crate::lang::pick as pick_lang;
use crate::units;
use eframe::egui::{self, Color32, RichText, Ui};

pub const fn c(t: (u8, u8, u8)) -> Color32 {
    Color32::from_rgb(t.0, t.1, t.2)
}
use crate::render as r;
pub const BG: Color32 = c(r::BG);
pub const PANEL: Color32 = c(r::PANEL);
pub const GRID: Color32 = c(r::GRID);
pub const BORDER: Color32 = c(r::BORDER);
pub const TEXT: Color32 = c(r::TEXT);
pub const DIM: Color32 = Color32::from_rgb(140, 146, 158);
pub const TRIG: Color32 = c(r::TRIG);
pub const WARN: Color32 = c(r::WARN);
pub const OK: Color32 = Color32::from_rgb(31, 201, 128);
pub const MATH: Color32 = Color32::from_rgb(166, 127, 246);
/// Second marker or cursor.
pub const MARK2: Color32 = Color32::from_rgb(255, 210, 90);
pub const NO_YES: [(bool, &str); 2] = [(false, "NÃO|NO"), (true, "SIM|YES")];
pub const CARD: Color32 = Color32::from_rgb(34, 38, 45);
pub const CHANNEL: [Color32; 2] = [c(r::CHANNEL[0]), c(r::CHANNEL[1])];

/// Steps of the numeric field.
#[derive(Clone, Copy)]
pub enum Step {
    /// 1-2-5
    Decade,
    /// Fixed addition.
    Add(f64),
}

pub fn stepped(v: f64, dir: i32, s: Step) -> f64 {
    match s {
        Step::Decade => units::step_125(v, dir),
        Step::Add(d) => ((v / d).round() + dir as f64) * d,
    }
}

/// Mouse wheel steps over `resp`: positive = up.
pub fn wheel(ui: &Ui, resp: &egui::Response) -> i32 {
    if !resp.contains_pointer() {
        return 0;
    }
    ui.input(|i| {
        i.events
            .iter()
            .map(|e| match e {
                egui::Event::MouseWheel { delta, .. } if delta.y != 0.0 => delta.y.signum() as i32,
                egui::Event::MouseWheel { delta, .. } if delta.x != 0.0 => delta.x.signum() as i32,
                _ => 0,
            })
            .sum()
    })
}

/// Field with prefix ("500m", "20us"), − and + buttons and mouse wheel. Returns whether it changed.
pub fn number(ui: &mut Ui, label: &str, v: &mut f64, unit: &str, range: (f64, f64), step: Step) -> bool {
    let old = *v;
    ui.label(label);
    ui.horizontal(|ui| {
        let id = ui.scope_id().with(("numero", label));
        let shown = units::format(*v, unit, 5);
        let mut text = ui.data_mut(|d| d.get_temp::<String>(id)).unwrap_or_else(|| shown.clone());
        if ui.button("−").clicked() {
            *v = stepped(*v, -1, step);
        }
        let r = ui.add(egui::TextEdit::singleline(&mut text).id(id.with("t")).desired_width(110.0).align(egui::Align2::CENTER_CENTER));
        if ui.button("+").clicked() {
            *v = stepped(*v, 1, step);
        }
        if r.gained_focus() {
            text = shown;
        }
        if r.has_focus() {
            ui.data_mut(|d| d.insert_temp(id, text));
        } else {
            if r.lost_focus()
                && !ui.input(|i| i.key_pressed(egui::Key::Escape))
                && let Some(x) = units::parse(&text)
            {
                *v = x;
            }
            ui.data_mut(|d| d.remove::<String>(id));
            let w = wheel(ui, &r);
            if w != 0 {
                *v = stepped(*v, w.signum(), step);
            }
        }
    });
    ui.end_row();
    *v = v.clamp(range.0, range.1);
    *v != old
}

/// Options side by side, the active one highlighted.
pub fn choose<T: PartialEq + Copy>(ui: &mut Ui, label: &str, v: &mut T, opts: &[(T, &str)]) {
    ui.label(label);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        for (o, n) in opts {
            let on = *v == *o;
            let t = RichText::new(pick_lang(n)).color(if on { Color32::BLACK } else { TEXT });
            if ui.add(egui::Button::new(t).fill(if on { OK } else { CARD })).clicked() {
                *v = *o;
            }
        }
    });
    ui.end_row();
}

/// `choose` with text values.
pub fn choose_text(ui: &mut Ui, label: &str, v: &mut String, opts: &[(&str, &str)]) {
    let mut i = opts.iter().position(|o| o.0 == v.as_str()).unwrap_or(0);
    let list: Vec<(usize, &str)> = opts.iter().enumerate().map(|(i, o)| (i, o.1)).collect();
    choose(ui, label, &mut i, &list);
    *v = opts[i].0.into();
}

/// Menu item; closes the menu on click.
pub fn item(ui: &mut Ui, text: &str) -> bool {
    let c = ui.button(text).clicked();
    if c {
        ui.close();
    }
    c
}

/// Options of a submenu, the active one marked.
pub fn pick<T: PartialEq + Copy>(ui: &mut Ui, v: &mut T, opts: &[(T, &str)]) {
    for (o, n) in opts {
        if ui.radio(*v == *o, pick_lang(n)).clicked() {
            *v = *o;
            ui.close();
        }
    }
}
pub fn pick_text(ui: &mut Ui, v: &mut String, opts: &[(&str, &str)]) {
    let mut i = opts.iter().position(|o| o.0 == v.as_str()).unwrap_or(0);
    let list: Vec<(usize, &str)> = opts.iter().enumerate().map(|(i, o)| (i, o.1)).collect();
    pick(ui, &mut i, &list);
    *v = opts[i].0.into();
}

pub fn style(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Dark);
    // the interface size is kept in our preferences
    ctx.options_mut(|o| o.zoom_with_keyboard = false);
    ctx.global_style_mut(|s| {
        let v = &mut s.visuals;
        v.panel_fill = PANEL;
        v.window_fill = Color32::from_rgb(28, 32, 38);
        v.window_stroke = egui::Stroke::new(1.0, BORDER);
        v.extreme_bg_color = BG;
        v.override_text_color = Some(TEXT);
        v.selection.bg_fill = OK.gamma_multiply(0.5);
        for (_, f) in s.text_styles.iter_mut() {
            f.size *= 1.15;
        }
        s.spacing.button_padding = egui::vec2(8.0, 4.0);
        s.spacing.item_spacing = egui::vec2(8.0, 6.0);
    });
}
