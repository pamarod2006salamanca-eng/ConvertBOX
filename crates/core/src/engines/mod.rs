//! Un motor sabe hacer ciertas conversiones directas. Añadir uno aquí amplía
//! automáticamente todo lo que la app puede convertir.

mod calibre;
mod data;
pub(crate) mod ffmpeg;
mod fonts;
mod libreoffice;
pub(crate) mod magick;
pub(crate) mod mupdf;
pub(crate) mod native_image;
mod pandoc;
mod sevenzip;

pub use calibre::Calibre;
pub use data::Data;
pub use ffmpeg::Ffmpeg;
pub use libreoffice::LibreOffice;
pub use magick::Magick;
pub use mupdf::Mupdf;
pub use native_image::NativeImage;
pub use pandoc::Pandoc;
pub use sevenzip::SevenZip;

use crate::{JobContext, Options, Result, graph::Conversion};
use async_trait::async_trait;
use std::path::{Path, PathBuf};

/// Prefijo de los archivos que son una parte con nombre: `in-Ventas.csv`.
pub const PART: &str = "in-";

/// Una conversión directa concreta. Los resultados se escriben en `work_dir`.
pub struct Task<'a> {
    pub input: &'a Path,
    /// Nombre del original sin extensión, para los títulos.
    pub title: &'a str,
    pub from: &'static str,
    pub to: &'static str,
    pub work_dir: &'a Path,
    pub options: &'a Options,
}

#[async_trait]
pub trait Engine: Send + Sync {
    /// Paquete de `locate::PACKAGES` que necesita, o `None` si va incluido.
    fn package(&self) -> Option<&'static str>;
    fn available(&self) -> bool;
    fn conversions(&self) -> Vec<Conversion>;
    /// Núcleos que ocupa, para repartir el trabajo sin saturar el equipo.
    fn weight(&self, to: &str) -> usize;
    async fn run(&self, task: &Task<'_>, ctx: &JobContext) -> Result<Vec<PathBuf>>;
}

pub fn all() -> Vec<Box<dyn Engine>> {
    vec![
        Box::new(NativeImage),
        Box::new(Magick),
        Box::new(Ffmpeg),
        Box::new(LibreOffice::default()),
        Box::new(Pandoc),
        // Antes que Calibre: con el mismo coste gana el primero.
        Box::new(Mupdf),
        Box::new(Calibre),
        Box::new(SevenZip),
        Box::new(Data),
    ]
}

fn pairs(from: &[&'static str], to: &[&'static str], cost: u32) -> Vec<Conversion> {
    from.iter()
        .flat_map(|&from| to.iter().map(move |&to| Conversion { from, to, cost }))
        .collect()
}

/// Como `pairs`, sin las conversiones de un formato a sí mismo.
fn other_pairs(from: &[&'static str], to: &[&'static str], cost: u32) -> Vec<Conversion> {
    let mut all = pairs(from, to, cost);
    all.retain(|c| c.from != c.to);
    all
}

/// Porcentaje de una línea como « 34% Convirtiendo…», entre 0 y 1.
fn percent(line: &str) -> Option<f32> {
    let (number, _) = line.trim_start().split_once('%')?;
    number.parse::<f32>().ok().map(|n| n / 100.0)
}
