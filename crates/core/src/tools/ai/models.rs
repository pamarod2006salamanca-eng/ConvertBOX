//! Modelos de IA: se descargan una vez, con su huella comprobada.

use crate::{Error, JobContext, Result, fetch::{self, File}, packages};
use serde::Serialize;
use std::{fs, path::PathBuf};
use tokio::sync::Mutex;

#[derive(Debug)]
pub struct Model {
    pub id: &'static str,
    pub label: &'static str,
    pub files: &'static [File<'static>],
}

pub const VOICE: &str = "voz";
pub const BACKGROUND: &str = "fondo";

pub static MODELS: &[Model] = &[
    Model {
        id: VOICE,
        label: "Whisper large-v3-turbo",
        files: &[
            File {
                name: "ggml-large-v3-turbo-q5_0.bin",
                urls: &["https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-large-v3-turbo-q5_0.bin"],
                bytes: 574_041_195,
                sha256: "394221709cd5ad1f40c46e6031ca61bce88931e6e088c188294c6d5a55ffa7e2",
            },
            // Distingue la voz del silencio, donde Whisper se inventa frases.
            File {
                name: "ggml-silero-v6.2.0.bin",
                urls: &["https://huggingface.co/ggml-org/whisper-vad/resolve/9ffd54a1e1ee413ddf265af9913beaf518d1639b/ggml-silero-v6.2.0.bin"],
                bytes: 885_098,
                sha256: "2aa269b785eeb53a82983a20501ddf7c1d9c48e33ab63a41391ac6c9f7fb6987",
            },
        ],
    },
    Model {
        id: BACKGROUND,
        label: "BiRefNet lite",
        files: &[File {
            name: "birefnet-lite.onnx",
            urls: &["https://huggingface.co/onnx-community/BiRefNet_lite-ONNX/resolve/de15b22ba131738a16dff04aab8bdf8dc32e3ac1/onnx/model.onnx"],
            bytes: 224_005_088,
            sha256: "5600024376f572a557870a5eb0afb1e5961636bef4e1e22132025467d0f03333",
        }],
    },
];

#[derive(Debug, Serialize)]
pub struct Status {
    pub id: &'static str,
    pub label: &'static str,
    pub bytes: u64,
    pub ready: bool,
}

pub struct Models {
    dir: PathBuf,
    /// Dos descargas del mismo archivo se estorbarían.
    downloading: Mutex<()>,
}

impl Models {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir, downloading: Mutex::new(()) }
    }

    fn has(&self, file: &File<'_>) -> bool {
        self.dir.join(file.name).metadata().is_ok_and(|m| m.len() == file.bytes)
    }

    pub fn status(&self) -> Vec<Status> {
        MODELS
            .iter()
            .map(|m| Status { id: m.id, label: m.label, bytes: m.files.iter().map(|f| f.bytes).sum(), ready: m.files.iter().all(|f| self.has(f)) })
            .collect()
    }

    /// Rutas de los archivos del modelo, si ya está descargado.
    pub fn require(&self, id: &str) -> Result<Vec<PathBuf>> {
        let model = find(id)?;
        if !model.files.iter().all(|f| self.has(f)) {
            return Err(Error::Invalid(format!("Falta descargar el modelo {}.", model.label)));
        }
        Ok(model.files.iter().map(|f| self.dir.join(f.name)).collect())
    }

    /// Borra un modelo, o todos, también lo que quedó a medias.
    pub fn remove(&self, id: Option<&str>) -> Result<()> {
        if let Some(id) = id {
            find(id)?;
        }
        let _turn = self.downloading.try_lock().map_err(|_| Error::Invalid("Hay un modelo descargándose.".into()))?;
        for file in MODELS.iter().filter(|m| id.is_none_or(|id| id == m.id)).flat_map(|m| m.files) {
            for name in [file.name.to_string(), format!("{}.part", file.name)] {
                match fs::remove_file(self.dir.join(name)) {
                    Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
                    _ => {}
                }
            }
        }
        Ok(())
    }

    pub async fn download(&self, id: &str, ctx: &JobContext) -> Result<()> {
        let model = find(id)?;
        let _turn = tokio::select! {
            turn = self.downloading.lock() => turn,
            _ = ctx.cancel.cancelled() => return Err(Error::Cancelled),
        };
        fs::create_dir_all(&self.dir)?;
        let total: u64 = model.files.iter().map(|f| f.bytes).sum();
        let got = |f: &File<'_>| [f.name.to_string(), format!("{}.part", f.name)].iter().filter_map(|n| self.dir.join(n).metadata().ok()).map(|m| m.len()).max();
        let lacking = model.files.iter().map(|f| f.bytes.saturating_sub(got(f).unwrap_or(0))).sum();
        packages::check_space(&self.dir, lacking)?;
        let mut before = 0;
        for file in model.files {
            if !self.has(file) {
                fetch::file(file, &self.dir, ctx, |got| ctx.progress((before + got) as f32 / total as f32)).await?;
            }
            before += file.bytes;
        }
        Ok(())
    }
}

fn find(id: &str) -> Result<&'static Model> {
    MODELS.iter().find(|m| m.id == id).ok_or_else(|| Error::Invalid(format!("Modelo desconocido: {id}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn un_modelo_a_medias_no_cuenta() {
        let dir = tempfile::tempdir().unwrap();
        let models = Models::new(dir.path().into());
        fs::write(dir.path().join("birefnet-lite.onnx"), "corto").unwrap();
        assert!(models.status().iter().all(|m| !m.ready));
        assert!(models.require(BACKGROUND).unwrap_err().to_string().contains("BiRefNet"));
    }

    #[test]
    fn quitar_los_modelos_no_toca_otros_archivos() {
        let dir = tempfile::tempdir().unwrap();
        let models = Models::new(dir.path().into());
        for name in ["birefnet-lite.onnx", "birefnet-lite.onnx.part", "otro.txt"] {
            fs::write(dir.path().join(name), "x").unwrap();
        }
        fs::write(dir.path().join("ggml-silero-v6.2.0.bin"), "x").unwrap();
        assert!(models.remove(Some("otro")).is_err());
        models.remove(Some(VOICE)).unwrap();
        assert!(!dir.path().join("ggml-silero-v6.2.0.bin").exists() && dir.path().join("birefnet-lite.onnx").exists());
        models.remove(None).unwrap();
        let left: Vec<_> = fs::read_dir(dir.path()).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(left, ["otro.txt"]);
    }
}
