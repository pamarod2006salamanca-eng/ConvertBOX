//! IA en local: transcribir, subtitular, leer el texto de una foto y quitar el fondo.

pub mod background;
pub mod models;
mod subtitles;
mod text;
mod transcribe;
#[cfg(target_os = "macos")]
mod vision;

use crate::{
    Error, JobContext, Result,
    convert::Converter,
    detect,
    engines::ffmpeg,
    formats::Category,
    output,
};
use super::edit::blocking;
use background::{BackgroundRemover, Behind, Cut};
use models::Models;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, atomic::{AtomicUsize, Ordering}},
};
use tokio::sync::Semaphore;

#[derive(Debug, Clone, Deserialize)]
pub struct Request {
    pub path: PathBuf,
    pub action: Action,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "tool", rename_all = "lowercase")]
pub enum Action {
    /// `language` puede ser `auto`.
    Transcribe { language: String, formats: Vec<TextFormat> },
    Subtitle {
        language: String,
        /// Los dibuja en la imagen; si no, son una pista aparte.
        burn: bool,
        /// Subtítulos ya hechos. Sin ellos, se transcribe.
        file: Option<PathBuf>,
    },
    /// Lee el texto de una imagen, con la función del propio macOS.
    Text,
    Background { mode: Mode, format: Cutout, backdrop: Backdrop },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TextFormat {
    Txt,
    Srt,
    Vtt,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    /// La función del propio macOS.
    Fast,
    Best,
}

/// JPG no guarda la transparencia: necesita un fondo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Cutout {
    Png,
    Webp,
    Jpg,
}

/// Lo que se pone detrás.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Backdrop {
    None,
    /// El de la propia imagen, desenfocado.
    Blur,
    /// `#rrggbb`.
    Color { color: String },
    Image { path: PathBuf },
}

impl Action {
    pub fn label(&self) -> &'static str {
        match self {
            Action::Transcribe { .. } => "Transcribir",
            Action::Subtitle { .. } => "Poner subtítulos",
            Action::Text => "Sacar texto",
            Action::Background { .. } => "Quitar fondo",
        }
    }
}

#[derive(Debug, Serialize)]
pub struct Status {
    pub models: Vec<models::Status>,
    /// Este sistema tiene el modo rápido para quitar el fondo.
    pub fast: bool,
}

pub struct Ai {
    pub models: Models,
    /// Los modelos llenan la gráfica y la memoria: van de uno en uno.
    turn: Semaphore,
    /// Se reutiliza en un lote y se suelta al acabar, porque ocupa mucha memoria.
    remover: Arc<Mutex<Option<BackgroundRemover>>>,
    waiting: AtomicUsize,
}

impl Ai {
    pub fn new(models: PathBuf) -> Self {
        Self { models: Models::new(models), turn: Semaphore::new(1), remover: Default::default(), waiting: AtomicUsize::new(0) }
    }

    pub fn status(&self) -> Status {
        Status { models: self.models.status(), fast: background::fast_available() }
    }

    async fn turn(&self, ctx: &JobContext) -> Result<tokio::sync::SemaphorePermit<'_>> {
        tokio::select! {
            turn = self.turn.acquire() => Ok(turn.expect("el semáforo no se cierra")),
            _ = ctx.cancel.cancelled() => Err(Error::Cancelled),
        }
    }

    pub async fn run(&self, converter: &Converter, request: &Request, out_dir: &Path, ctx: &JobContext) -> Result<Vec<PathBuf>> {
        let Request { path, action } = request;
        let format = detect::detect(path)?;
        let work = output::work_dir(out_dir)?;
        let dir = work.path();
        let stem = path.file_stem().unwrap_or_default().to_string_lossy();
        match action {
            Action::Transcribe { language, formats } => {
                transcribe::check_language(language)?;
                if formats.is_empty() {
                    return Err(Error::Invalid("Elige al menos un formato de texto.".into()));
                }
                let transcript = self.transcribe(path, format.category, language, converter, dir, ctx).await?;
                let cues = subtitles::cues(transcript.words.clone());
                let mut files = Vec::new();
                for kind in [TextFormat::Txt, TextFormat::Srt, TextFormat::Vtt].into_iter().filter(|f| formats.contains(f)) {
                    let (ext, content) = match kind {
                        TextFormat::Txt => ("txt", subtitles::plain(&transcript.words)),
                        TextFormat::Srt => ("srt", subtitles::srt(&cues)),
                        TextFormat::Vtt => ("vtt", subtitles::vtt(&cues)),
                    };
                    let file = dir.join(format!("texto.{ext}"));
                    fs::write(&file, content)?;
                    files.push((file, ext.to_string()));
                }
                ctx.check()?;
                output::place_together(&files, out_dir, &stem)
            }
            Action::Subtitle { language, burn, file } => {
                if format.category != Category::Video {
                    return Err(Error::Invalid("Los subtítulos solo se pueden poner en un vídeo.".into()));
                }
                let probe = read(path, ctx).await?;
                if probe.video().is_none() {
                    return Err(Error::Invalid("El archivo no contiene vídeo.".into()));
                }
                let halves = file.is_none() && *burn;
                let (subtitles, spoken) = match file {
                    Some(file) => (transcribe::prepare(file, dir)?, "und".to_string()),
                    None => {
                        transcribe::check_language(language)?;
                        let part = if halves { ctx.part(0, 2) } else { ctx.clone() };
                        transcribe::save_srt(self.transcribe(path, format.category, language, converter, dir, &part).await?, dir)?
                    }
                };
                let _permit = converter.permit(if *burn { 4 } else { 1 }, ctx).await?;
                let part = if halves { ctx.part(1, 2) } else { ctx.clone() };
                let (video, ext) = transcribe::embed(path, format.id, &probe, &subtitles, &spoken, *burn, dir, &part).await?;
                ctx.check()?;
                Ok(vec![output::place(&video, out_dir, &format!("{stem} (subtitulado)"), ext)?])
            }
            Action::Text => {
                if format.category != Category::Image {
                    return Err(Error::Invalid("Solo se puede sacar el texto de una imagen.".into()));
                }
                let image = background::open(path, format.id, converter, dir, ctx).await?.image;
                let _permit = converter.permit(1, ctx).await?;
                let text = blocking(move || recognize(image)).await?;
                if text.trim().is_empty() {
                    return Err(Error::Invalid("No se ha encontrado texto en esta imagen.".into()));
                }
                let file = dir.join("texto.txt");
                fs::write(&file, text + "\n")?;
                ctx.check()?;
                Ok(vec![output::place(&file, out_dir, &format!("{stem} (texto)"), "txt")?])
            }
            Action::Background { mode, format: to, backdrop } => {
                if format.category != Category::Image {
                    return Err(Error::Invalid("Solo se puede quitar el fondo de una imagen.".into()));
                }
                let clear = *backdrop == Backdrop::None;
                if clear && *to == Cutout::Jpg {
                    return Err(Error::Invalid("JPG no guarda la transparencia. Elige PNG o WebP, o pon otro fondo.".into()));
                }
                let model = match mode {
                    Mode::Best => Some(self.models.require(models::BACKGROUND)?.remove(0)),
                    Mode::Fast => None,
                };
                let behind = Behind::open(backdrop, converter, dir, ctx).await?;
                let image = background::open(path, format.id, converter, dir, ctx).await?;
                self.waiting.fetch_add(1, Ordering::SeqCst);
                let done = self.cut(Cut { image, behind, to: *to }, model, converter, dir, ctx).await;
                if self.waiting.fetch_sub(1, Ordering::SeqCst) == 1 {
                    // Si otro acaba de empezar, lo volverá a cargar.
                    if let Ok(mut remover) = self.remover.try_lock() {
                        *remover = None;
                    }
                }
                let (file, ext) = done?;
                ctx.check()?;
                Ok(vec![output::place(&file, out_dir, &format!("{stem} ({})", if clear { "sin fondo" } else { "fondo nuevo" }), ext)?])
            }
        }
    }

    async fn transcribe(&self, path: &Path, kind: Category, language: &str, converter: &Converter, dir: &Path, ctx: &JobContext) -> Result<transcribe::Transcript> {
        if !matches!(kind, Category::Video | Category::Audio) {
            return Err(Error::Invalid("Solo se pueden transcribir vídeos y audios.".into()));
        }
        let models = self.models.require(models::VOICE)?;
        let probe = read(path, ctx).await?;
        let _turn = self.turn(ctx).await?;
        let _permit = converter.permit(2, ctx).await?;
        transcribe::transcribe(path, &probe, language, &models, dir, ctx).await
    }

    async fn cut(&self, cut: Cut, model: Option<PathBuf>, converter: &Converter, dir: &Path, ctx: &JobContext) -> Result<(PathBuf, &'static str)> {
        let (_turn, _permit) = match model {
            Some(_) => (Some(self.turn(ctx).await?), converter.permit(crate::performance_cores(), ctx).await?),
            None => (None, converter.permit(1, ctx).await?),
        };
        background::cut(cut, model, self.remover.clone(), dir, ctx).await
    }
}

#[cfg(target_os = "macos")]
fn recognize(image: image::DynamicImage) -> Result<String> {
    // Un texto negro sobre transparente se quedaría en negro sobre negro.
    let image = if image.color().has_alpha() { background::flat(&image).into() } else { image };
    vision::text(&image).map(text::join).map_err(|e| Error::engine("Sacar texto", e))
}

#[cfg(not(target_os = "macos"))]
fn recognize(_: image::DynamicImage) -> Result<String> {
    Err(Error::Invalid("Sacar el texto de una imagen solo funciona en macOS.".into()))
}

async fn read(path: &Path, ctx: &JobContext) -> Result<ffmpeg::Probe> {
    ffmpeg::probe(path, ctx).await.map_err(super::edit::unreadable)
}

/// El texto de un resultado, para enseñarlo en la ventana.
pub fn read_text(path: &Path) -> Result<String> {
    const MAX: u64 = 5_000_000;
    let known = path.extension().is_some_and(|e| ["txt", "srt", "vtt"].iter().any(|k| e.eq_ignore_ascii_case(k)));
    if !known || path.metadata()?.len() > MAX {
        return Err(Error::Invalid("Este archivo no se puede mostrar aquí.".into()));
    }
    crate::text::read(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entiende_lo_que_manda_la_ventana() {
        let read = |json: &str| serde_json::from_str::<Action>(json).unwrap();
        assert!(matches!(read(r#"{"tool":"text"}"#), Action::Text));
        for (json, expected) in [
            (r#"{"kind":"none"}"#, Backdrop::None),
            (r#"{"kind":"blur"}"#, Backdrop::Blur),
            (r##"{"kind":"color","color":"#ff0000"}"##, Backdrop::Color { color: "#ff0000".into() }),
            (r#"{"kind":"image","path":"/a.jpg"}"#, Backdrop::Image { path: "/a.jpg".into() }),
        ] {
            let Action::Background { mode: Mode::Fast, format: Cutout::Jpg, backdrop } = read(&format!(r#"{{"tool":"background","mode":"fast","format":"jpg","backdrop":{json}}}"#)) else { panic!("{json}") };
            assert_eq!(backdrop, expected);
        }
    }
}
