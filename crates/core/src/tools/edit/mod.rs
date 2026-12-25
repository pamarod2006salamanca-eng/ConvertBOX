//! Edición rápida: recortar, encuadrar, girar, reducir, ajustar el sonido,
//! limitar el peso y quitar metadatos.
//!
//! Todos los cambios de un archivo se aplican en una sola pasada, y si se puede
//! hacer sin recomprimir, no se recomprime.

mod join;
mod media;
mod metadata;
mod photo;

pub use join::join;
pub(crate) use photo::{animated, blocking};

use crate::{Error, JobContext, Quality, Result, convert::Converter, detect, engines::ffmpeg, formats::{Category, Format}, output};
use serde::{Deserialize, Serialize};
use std::{path::{Path, PathBuf}, sync::Arc};

#[derive(Debug, Clone, Deserialize)]
pub struct Request {
    pub path: PathBuf,
    pub edits: Edits,
}

/// Cambios pedidos. El orden es siempre: giro, espejo, encuadre y tamaño.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Edits {
    /// Segundos desde el principio.
    pub start: Option<f64>,
    pub end: Option<f64>,
    /// Corta sin recomprimir: puede empezar un poco antes de `start`.
    pub lossless: bool,
    /// Grados a la derecha.
    pub turn: i32,
    /// Refleja en horizontal, después de girar.
    pub mirror: bool,
    pub crop: Option<Crop>,
    /// Límite en píxeles del lado mayor. Nunca agranda.
    pub max_side: Option<u32>,
    pub sound: Sound,
    /// 2 va el doble de rápido. La voz no cambia de tono.
    pub speed: f64,
    pub max_bytes: Option<u64>,
    /// Convierte el vídeo en un GIF con estos fotogramas por segundo.
    pub gif: Option<u32>,
    pub clean: bool,
    pub quality: Quality,
}

impl Default for Edits {
    fn default() -> Self {
        Self {
            start: None, end: None, lossless: false, turn: 0, mirror: false, crop: None, max_side: None,
            sound: Sound::Keep, speed: 1.0, max_bytes: None, gif: None, clean: false, quality: Quality::default(),
        }
    }
}

/// Parte visible, en fracciones del ancho y del alto ya girados.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
pub struct Crop {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Sound {
    #[default]
    Keep,
    /// Lleva el volumen a un nivel cómodo y parejo.
    Level,
    Mute,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Info {
    pub kind: Category,
    pub width: u32,
    pub height: u32,
    pub duration: Option<f64>,
    pub sound: bool,
    /// Un GIF o WebP con movimiento.
    pub animated: bool,
}

impl Edits {
    fn turn(&self) -> i32 {
        self.turn.rem_euclid(360)
    }

    /// Cambia la imagen, y por tanto obliga a recomprimirla.
    fn redraws(&self) -> bool {
        self.turn() != 0 || self.mirror || self.crop.is_some() || self.max_side.is_some() || self.speed != 1.0
    }

    fn suffix(&self) -> &'static str {
        let same = |other: Edits| *self == Edits { quality: self.quality, lossless: self.lossless, ..other };
        if same(Edits { clean: true, ..Default::default() }) {
            " (sin metadatos)"
        } else if same(Edits { max_bytes: self.max_bytes, ..Default::default() }) {
            " (comprimido)"
        } else if self.gif.is_some() {
            ""
        } else {
            " (editado)"
        }
    }
}

impl Crop {
    /// Esquina, ancho y alto en píxeles.
    fn pixels(&self, width: u32, height: u32) -> (u32, u32, u32, u32) {
        let part = |start: f64, len: f64, total: u32| {
            let from = (start.clamp(0.0, 1.0) * total as f64).round() as u32;
            let len = ((len * total as f64).round() as u32).min(total.saturating_sub(from));
            (from, len)
        };
        let ((x, w), (y, h)) = (part(self.x, self.w, width), part(self.y, self.h, height));
        (x, y, w, h)
    }
}

pub(crate) fn invalid(message: impl Into<String>) -> Error {
    Error::Invalid(message.into())
}

/// Reconoce el archivo, si se puede editar.
fn editable(path: &Path) -> Result<&'static Format> {
    let format = detect::detect(path)?;
    match format.category {
        Category::Video | Category::Audio | Category::Image => Ok(format),
        _ => Err(invalid("Solo se pueden editar vídeos, audios e imágenes.")),
    }
}

pub async fn info(path: &Path, ctx: &JobContext) -> Result<Info> {
    read_info(path, ctx).await.map_err(unreadable)
}

/// Lo que dice el motor al no poder leer un archivo no ayuda a nadie.
pub(crate) fn unreadable(e: Error) -> Error {
    match e {
        Error::Engine { .. } => invalid("No se puede leer este archivo. Puede estar dañado o incompleto."),
        e => e,
    }
}

async fn read_info(path: &Path, ctx: &JobContext) -> Result<Info> {
    let format = editable(path)?;
    if format.category == Category::Image {
        let (width, height) = photo::size(path, format.id, ctx).await?;
        return Ok(Info { kind: Category::Image, width, height, duration: None, sound: false, animated: photo::animated(path, format.id) });
    }
    let p = ffmpeg::probe(path, ctx).await?;
    let video = p.video().filter(|_| format.category == Category::Video);
    // Un MP4 que solo trae sonido se edita como audio.
    let kind = if video.is_some() { Category::Video } else { Category::Audio };
    let (width, height) = video.map_or((0, 0), |v| v.display_size());
    if video.is_none() && p.sound().is_none() {
        return Err(invalid("Este archivo no contiene vídeo ni sonido."));
    }
    Ok(Info { kind, width, height, duration: p.duration(), sound: p.sound().is_some(), animated: false })
}

/// La imagen, o el fotograma del segundo `at`, para enseñarla si la ventana no
/// sabe abrir el archivo.
pub async fn preview(converter: &Converter, path: &Path, at: f64, ctx: &JobContext) -> Result<Vec<u8>> {
    let format = editable(path)?;
    let dir = tempfile::Builder::new().prefix("convertbox-editar-").tempdir()?;
    let file = match format.category {
        Category::Image => photo::preview(converter, path, dir.path(), ctx).await,
        _ => media::frame(path, at, 1280, dir.path(), ctx).await,
    };
    Ok(std::fs::read(file.map_err(unreadable)?)?)
}

/// Fotogramas repartidos por todo el vídeo, o la onda de un audio.
pub async fn strip(path: &Path, count: usize, ctx: &JobContext) -> Result<Vec<Vec<u8>>> {
    let dir = tempfile::Builder::new().prefix("convertbox-editar-").tempdir()?;
    media::strip(path, count, dir.path(), ctx).await
}

/// Aplica los cambios y deja una copia en `out_dir`.
pub async fn run(converter: &Arc<Converter>, request: &Request, out_dir: &Path, ctx: &JobContext) -> Result<Vec<PathBuf>> {
    let Request { path, edits } = request;
    let format = editable(path)?;
    check(edits)?;
    let work = output::work_dir(out_dir)?;
    let info = info(path, ctx).await?;
    let (file, ext) = match info.kind {
        Category::Image => {
            let _permit = converter.permit(1, ctx).await?;
            photo::edit(path, format.id, &info, edits, work.path(), ctx).await?
        }
        kind => {
            let _permit = converter.permit(if kind == Category::Video { 4 } else { 1 }, ctx).await?;
            media::edit(path, format, kind, edits, work.path(), ctx).await?
        }
    };
    ctx.check()?;
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    Ok(vec![output::place(&file, out_dir, &format!("{stem}{}", edits.suffix()), ext)?])
}

fn check(e: &Edits) -> Result<()> {
    if *e == (Edits { quality: e.quality, lossless: e.lossless, ..Default::default() }) {
        return Err(invalid("No hay ningún cambio que guardar."));
    }
    if e.turn() % 90 != 0 {
        return Err(invalid("Solo se puede girar de 90 en 90 grados."));
    }
    let numbers = [e.start, e.end].into_iter().flatten().chain(e.crop.iter().flat_map(|c| [c.x, c.y, c.w, c.h]));
    if numbers.into_iter().any(|n| !n.is_finite() || n < 0.0) || e.crop.is_some_and(|c| c.w <= 0.0 || c.h <= 0.0) {
        return Err(invalid("El recorte no es válido."));
    }
    if !(0.25..=4.0).contains(&e.speed) {
        return Err(invalid("La velocidad tiene que estar entre 0,25 y 4."));
    }
    if e.max_side.is_some_and(|s| s < 16) {
        return Err(invalid("El tamaño es demasiado pequeño."));
    }
    Ok(())
}

/// «12,5 MB», para los mensajes.
fn megabytes(bytes: u64) -> String {
    if bytes < 1_000_000 {
        format!("{} KB", bytes.div_ceil(1000))
    } else {
        format!("{:.1} MB", bytes as f64 / 1e6).replace('.', ",")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn el_nombre_dice_que_se_hizo() {
        let e = |f: fn(&mut Edits)| {
            let mut e = Edits::default();
            f(&mut e);
            e.suffix()
        };
        assert_eq!(e(|e| e.clean = true), " (sin metadatos)");
        assert_eq!(e(|e| e.max_bytes = Some(5)), " (comprimido)");
        assert_eq!(e(|e| e.gif = Some(12)), "");
        assert_eq!(e(|e| (e.clean, e.turn) = (true, 90)), " (editado)");
    }

    #[test]
    fn el_encuadre_no_se_sale() {
        let c = Crop { x: 0.5, y: 0.25, w: 0.6, h: 0.5 };
        assert_eq!(c.pixels(100, 200), (50, 50, 50, 100));
        assert!(check(&Edits { crop: Some(Crop { w: 0.0, ..c }), ..Default::default() }).is_err());
        assert!(check(&Edits { turn: -90, ..Default::default() }).is_ok());
        assert!(check(&Edits { turn: 45, ..Default::default() }).is_err());
        assert!(check(&Edits { quality: Quality::Best, ..Default::default() }).is_err());
    }

    #[test]
    fn tamanos_legibles() {
        assert_eq!(megabytes(12_340_000), "12,3 MB");
        assert_eq!(megabytes(45_100), "46 KB");
    }
}
