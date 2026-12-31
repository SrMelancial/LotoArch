//! Portuguese and English. Both texts sit side by side in the code: `tr!("sim", "yes")`; with values,
//! `trf!("faltam {n}", "{n} left")`; in constants, "sim|yes", read with `pick`.
//! Tool names, arguments and JSON fields do not change with the language.

use crate::tr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

static EN: AtomicBool = AtomicBool::new(false);

pub fn en() -> bool {
    EN.load(Ordering::Relaxed)
}
pub fn code() -> &'static str {
    if en() { "en" } else { "pt" }
}
/// "pt" or "en" (accepts "pt-BR", "english"…).
pub fn parse(s: &str) -> Option<bool> {
    let s = s.trim().to_lowercase();
    match s.get(..2) {
        Some("pt" | "po") => Some(false),
        Some("en" | "in") => Some(true),
        _ => None,
    }
}
pub fn set(en: bool) {
    EN.store(en, Ordering::Relaxed);
}

/// One half of a "português|english" text.
pub fn pick(s: &str) -> &str {
    half(s, en())
}
fn half(s: &str, en: bool) -> &str {
    match s.split_once('|') {
        Some((p, e)) => if en { e } else { p },
        None => s,
    }
}

fn file() -> Option<PathBuf> {
    let d = std::env::var_os("LOTOARCH_CONFIG").map(PathBuf::from).or_else(|| dirs::config_dir().map(|d| d.join("lotoarch")))?;
    Some(d.join("idioma"))
}
/// Reads the saved choice. Without one, English.
pub fn load() {
    let s = file().and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_default();
    set(parse(&s).unwrap_or(true));
}
pub fn save() -> Result<(), String> {
    let p = file().ok_or(tr!("sem pasta de configuração", "no configuration folder"))?;
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    std::fs::write(&p, code()).map_err(|e| format!("{}: {e}", p.display()))
}

#[macro_export]
macro_rules! tr {
    ($pt:literal, $en:literal) => {
        if $crate::lang::en() { $en } else { $pt }
    };
}
#[macro_export]
macro_rules! trf {
    ($pt:literal, $en:literal $(, $a:expr)* $(,)?) => {
        if $crate::lang::en() { format!($en $(, $a)*) } else { format!($pt $(, $a)*) }
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn halves() {
        assert_eq!((half("sim|yes", false), half("sim|yes", true), half("Vpp", true)), ("sim", "yes", "Vpp"));
        assert_eq!((parse("pt-BR"), parse("English"), parse("fr"), parse("")), (Some(false), Some(true), None, None));
    }
}
