//! Ajustes de la app, en un archivo JSON.

use crate::history;
use serde::{Deserialize, Serialize};
use std::{fs, path::PathBuf, sync::Mutex};
use convertbox_core::Quality;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    /// Dónde se guarda todo menos las descargas. Sin ella, junto al original.
    pub out_dir: Option<PathBuf>,
    pub downloads_dir: Option<PathBuf>,
    pub quality: Quality,
    pub theme: Theme,
    pub notify: bool,
    /// Buscar una versión nueva al abrir.
    pub updates: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

impl Default for Settings {
    fn default() -> Self {
        Self { out_dir: None, downloads_dir: None, quality: Quality::Fast, theme: Theme::System, notify: true, updates: true }
    }
}

impl From<Theme> for Option<tauri::Theme> {
    fn from(theme: Theme) -> Self {
        match theme {
            Theme::System => None,
            Theme::Light => Some(tauri::Theme::Light),
            Theme::Dark => Some(tauri::Theme::Dark),
        }
    }
}

pub struct Store {
    file: PathBuf,
    settings: Mutex<Settings>,
}

impl Store {
    pub fn open(file: PathBuf) -> Self {
        let mut settings: Settings = fs::read(&file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        // Una carpeta borrada o en un disco sin conectar no debe hacer fallar todo.
        settings.out_dir = settings.out_dir.filter(|d| d.is_dir());
        settings.downloads_dir = settings.downloads_dir.filter(|d| d.is_dir());
        Self { file, settings: Mutex::new(settings) }
    }

    pub fn get(&self) -> Settings {
        self.settings.lock().unwrap().clone()
    }

    pub fn set(&self, settings: Settings) -> Result<(), String> {
        let mut current = self.settings.lock().unwrap();
        history::write_json(&self.file, &settings).map_err(|e| format!("No se pudieron guardar los ajustes: {e}"))?;
        *current = settings;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn se_guardan_y_una_carpeta_perdida_no_estorba() {
        let dir = std::env::temp_dir().join(format!("convertbox-ajustes-{}", std::process::id()));
        let (file, lost) = (dir.join("ajustes.json"), dir.join("perdida"));
        fs::create_dir_all(&lost).unwrap();
        let settings = Settings { out_dir: Some(lost.clone()), downloads_dir: Some(dir.clone()), theme: Theme::Dark, notify: false, ..Default::default() };
        Store::open(file.clone()).set(settings).unwrap();
        fs::remove_dir(&lost).unwrap();
        let read = Store::open(file.clone()).get();
        assert_eq!((read.out_dir, read.downloads_dir, read.theme, read.notify), (None, Some(dir.clone()), Theme::Dark, false));
        // Un archivo estropeado, o de una versión con menos ajustes.
        fs::write(&file, "{").unwrap();
        assert!(Store::open(file.clone()).get().notify);
        fs::write(&file, r#"{"quality":"best"}"#).unwrap();
        let old = Store::open(file).get();
        assert!(old.quality == Quality::Best && old.updates);
        fs::remove_dir_all(dir).unwrap();
    }
}
