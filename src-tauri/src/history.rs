//! Historial de conversiones y descargas, en un archivo JSON.

use serde::{Deserialize, Serialize};
use std::{fs, path::{Path, PathBuf}, sync::Mutex};

const MAX: usize = 500;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Entry {
    pub input: PathBuf,
    /// Título de una descarga, cuyo `input` es un enlace.
    #[serde(default)]
    pub title: Option<String>,
    pub to: String,
    pub outputs: Vec<PathBuf>,
    pub error: Option<String>,
    pub seconds: Option<f32>,
    /// Milisegundos desde 1970.
    pub at: u64,
}

pub struct History {
    file: PathBuf,
    entries: Mutex<Vec<Entry>>,
}

impl History {
    pub fn open(file: PathBuf) -> Self {
        let entries = fs::read(&file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        Self { file, entries: Mutex::new(entries) }
    }

    /// Las más recientes primero.
    pub fn list(&self) -> Vec<Entry> {
        self.entries.lock().unwrap().iter().rev().cloned().collect()
    }

    pub fn add(&self, entry: Entry) {
        let mut entries = self.entries.lock().unwrap();
        entries.push(entry);
        let extra = entries.len().saturating_sub(MAX);
        entries.drain(..extra);
        self.save(&entries);
    }

    pub fn clear(&self) {
        let mut entries = self.entries.lock().unwrap();
        entries.clear();
        self.save(&entries);
    }

    fn save(&self, entries: &[Entry]) {
        if let Err(e) = write_json(&self.file, entries) {
            eprintln!("No se pudo guardar el historial: {e}");
        }
    }
}

/// Escribe aparte y renombra: un cierre a medias no estropea el archivo.
pub fn write_json(file: &Path, value: &(impl Serialize + ?Sized)) -> std::io::Result<()> {
    let temp = file.with_extension("tmp");
    fs::create_dir_all(file.parent().unwrap())?;
    fs::write(&temp, serde_json::to_vec(value)?)?;
    fs::rename(&temp, file)
}
