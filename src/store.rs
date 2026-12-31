//! User files in `~/.config/lotoarch/` (Windows: %APPDATA%\lotoarch): last settings, named setups and calibration.

use crate::{tr, trf};
use crate::config::Config;
use crate::engine::UserCals;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct Store {
    dir: PathBuf,
    pub sim: bool,
}

impl Store {
    pub fn new(sim: bool) -> Store {
        let dir = std::env::var_os("LOTOARCH_CONFIG").map(PathBuf::from).or_else(|| dirs::config_dir().map(|d| d.join("lotoarch"))).unwrap_or_else(|| ".".into());
        Store { dir, sim }
    }
    pub fn at(dir: &Path) -> Store {
        Store { dir: dir.into(), sim: false }
    }
    fn file(&self, base: &str) -> PathBuf {
        self.dir.join(if self.sim { format!("{base}-simulado.json") } else { format!("{base}.json") })
    }
    /// Writes to a temporary file and renames it: a crash midway does not corrupt the file.
    fn write(&self, p: &Path, text: &str) -> Result<(), String> {
        let err = |e: std::io::Error| trf!("não consegui gravar {}: {e}", "could not write {}: {e}", p.display());
        std::fs::create_dir_all(p.parent().unwrap_or(&self.dir)).map_err(err)?;
        let tmp = p.with_extension("json.novo");
        std::fs::write(&tmp, text).map_err(err)?;
        std::fs::rename(&tmp, p).map_err(err)
    }
    pub fn load_config(&self) -> Config {
        self.read(&self.file("config")).filter(|c: &Config| c.check().is_ok()).unwrap_or_default()
    }
    pub fn save_config(&self, c: &Config) -> Result<(), String> {
        self.write(&self.file("config"), &serde_json::to_string_pretty(c).unwrap_or_default())
    }
    pub fn load_cal(&self) -> UserCals {
        self.read(&self.file("calibracao")).unwrap_or_default()
    }
    pub fn save_cal(&self, c: &UserCals) -> Result<(), String> {
        self.write(&self.file("calibracao"), &serde_json::to_string_pretty(c).unwrap_or_default())
    }
    fn read<T: serde::de::DeserializeOwned>(&self, p: &Path) -> Option<T> {
        serde_json::from_str(&std::fs::read_to_string(p).ok()?).ok()
    }
    fn named(&self, name: &str) -> Result<PathBuf, String> {
        let ok = !name.is_empty() && name.len() <= 60 && name.chars().all(|c| c.is_alphanumeric() || "-_ ".contains(c));
        if !ok {
            return Err(tr!("nome inválido: use letras, números, espaço, - e _", "invalid name: use letters, digits, space, - and _").into());
        }
        Ok(self.dir.join("configs").join(format!("{name}.json")))
    }
    pub fn save_named(&self, name: &str, c: &Config) -> Result<PathBuf, String> {
        let p = self.named(name)?;
        self.write(&p, &serde_json::to_string_pretty(c).unwrap_or_default())?;
        Ok(p)
    }
    pub fn load_named(&self, name: &str) -> Result<Config, String> {
        let p = self.named(name)?;
        let c: Config = self.read(&p).ok_or_else(|| trf!("não há configuração \"{name}\"; as que existem: {}", "there is no setup \"{name}\"; existing ones: {}", self.names().join(", ")))?;
        c.check()?;
        Ok(c)
    }
    pub fn names(&self) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(self.dir.join("configs"))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| e.path().file_stem().map(|s| s.to_string_lossy().into_owned()))
            .collect();
        v.sort();
        v
    }
}
