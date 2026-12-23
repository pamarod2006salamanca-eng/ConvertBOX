//! Modelos de IA: se descargan una vez, con su huella comprobada.

use crate::{Error, JobContext, Result, locate, runner};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{fs, io::Read, path::{Path, PathBuf}, time::Duration};
use tokio::sync::Mutex;

/// Un archivo de una versión concreta: la dirección no cambia de contenido.
#[derive(Debug)]
pub struct File {
    pub name: &'static str,
    pub url: &'static str,
    pub bytes: u64,
    pub sha256: &'static str,
}

#[derive(Debug)]
pub struct Model {
    pub id: &'static str,
    pub label: &'static str,
    pub files: &'static [File],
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
                url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-large-v3-turbo-q5_0.bin",
                bytes: 574_041_195,
                sha256: "394221709cd5ad1f40c46e6031ca61bce88931e6e088c188294c6d5a55ffa7e2",
            },
            // Distingue la voz del silencio, donde Whisper se inventa frases.
            File {
                name: "ggml-silero-v6.2.0.bin",
                url: "https://huggingface.co/ggml-org/whisper-vad/resolve/9ffd54a1e1ee413ddf265af9913beaf518d1639b/ggml-silero-v6.2.0.bin",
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
            url: "https://huggingface.co/onnx-community/BiRefNet_lite-ONNX/resolve/de15b22ba131738a16dff04aab8bdf8dc32e3ac1/onnx/model.onnx",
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

    fn has(&self, file: &File) -> bool {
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

    pub async fn download(&self, id: &str, ctx: &JobContext) -> Result<()> {
        let model = find(id)?;
        let _turn = tokio::select! {
            turn = self.downloading.lock() => turn,
            _ = ctx.cancel.cancelled() => return Err(Error::Cancelled),
        };
        fs::create_dir_all(&self.dir)?;
        let total: u64 = model.files.iter().map(|f| f.bytes).sum();
        let mut before = 0;
        for file in model.files {
            if !self.has(file) {
                fetch(file, &self.dir, ctx, |got| ctx.progress((before + got) as f32 / total as f32)).await?;
            }
            before += file.bytes;
        }
        Ok(())
    }
}

fn find(id: &str) -> Result<&'static Model> {
    MODELS.iter().find(|m| m.id == id).ok_or_else(|| Error::Invalid(format!("Modelo desconocido: {id}")))
}

/// Usa `curl`, que traen macOS y Windows. Lo descargado se conserva si se
/// interrumpe, y la próxima vez continúa desde ahí.
async fn fetch(file: &File, dir: &Path, ctx: &JobContext, progress: impl Fn(u64)) -> Result<()> {
    let part = dir.join(format!("{}.part", file.name));
    let size = || part.metadata().map_or(0, |m| m.len());
    if size() > file.bytes {
        fs::remove_file(&part)?;
    }
    if size() < file.bytes {
        let curl = locate::find("", "curl").ok_or_else(|| Error::EngineMissing("curl".into()))?;
        let mut cmd = runner::command(&curl);
        // -q ignora la configuración del usuario.
        cmd.args(["-q", "--fail", "--silent", "--show-error", "--location", "--proto", "=https", "--proto-redir", "=https"]);
        cmd.args(["--connect-timeout", "20", "--speed-limit", "1000", "--speed-time", "60", "--retry", "3"]);
        cmd.args(["--max-filesize", &file.bytes.to_string(), "--continue-at", "-", "--output"]).arg(&part).args(["--url", file.url]);
        let watch = async {
            loop {
                progress(size());
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
        };
        tokio::select! {
            done = runner::run("Descarga", cmd, ctx, |_| {}) => done.map_err(|e| match e {
                Error::Engine { detail, .. } => Error::Invalid(format!("No se pudo descargar el modelo. Al reintentar, seguirá donde se quedó.\n{detail}")),
                e => e,
            })?,
            () = watch => {}
        }
    }
    progress(file.bytes);
    let copy = part.clone();
    let hash = tokio::task::spawn_blocking(move || sha256(&copy)).await.map_err(|e| Error::engine("Descarga", e))??;
    if hash != file.sha256 {
        fs::remove_file(&part)?;
        return Err(Error::Invalid("El modelo descargado no es el esperado y se ha descartado. Vuelve a intentarlo.".into()));
    }
    ctx.check()?;
    Ok(fs::rename(&part, dir.join(file.name))?)
}

fn sha256(path: &Path) -> Result<String> {
    let mut file = fs::File::open(path)?;
    let mut hash = Sha256::new();
    let mut buffer = vec![0; 1 << 20];
    loop {
        let n = file.read(&mut buffer)?;
        if n == 0 {
            return Ok(hash.finalize().iter().map(|b| format!("{b:02x}")).collect());
        }
        hash.update(&buffer[..n]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SMALL: File = File { name: "a", url: "https://localhost:1/a", bytes: 4, sha256: "88d4266fd4e6338d13b845fcf289579d209c897823b9217da3e161936f031589" };

    #[tokio::test]
    async fn solo_acepta_el_archivo_esperado() {
        let dir = tempfile::tempdir().unwrap();
        let part = dir.path().join("a.part");
        // Del tamaño justo, pero con otro contenido.
        fs::write(&part, "abcx").unwrap();
        let e = fetch(&SMALL, dir.path(), &JobContext::silent(), |_| {}).await.unwrap_err();
        assert!(e.to_string().contains("no es el esperado"), "{e}");
        assert!(!part.exists() && !dir.path().join("a").exists());
        // Lo que ya se bajó bien no se vuelve a pedir.
        fs::write(&part, "abcd").unwrap();
        fetch(&SMALL, dir.path(), &JobContext::silent(), |_| {}).await.unwrap();
        assert_eq!(fs::read(dir.path().join("a")).unwrap(), b"abcd");
        assert!(!part.exists());
    }

    #[test]
    fn un_modelo_a_medias_no_cuenta() {
        let dir = tempfile::tempdir().unwrap();
        let models = Models::new(dir.path().into());
        fs::write(dir.path().join("birefnet-lite.onnx"), "corto").unwrap();
        assert!(models.status().iter().all(|m| !m.ready));
        assert!(models.require(BACKGROUND).unwrap_err().to_string().contains("BiRefNet"));
    }
}
