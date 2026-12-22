//! Un motor sabe hacer ciertas conversiones directas. Añadir uno aquí amplía
//! automáticamente todo lo que la app puede convertir.

mod ffmpeg;
mod magick;
mod native_image;

pub use ffmpeg::Ffmpeg;
pub use magick::Magick;
pub use native_image::NativeImage;

use crate::{JobContext, Options, Result, graph::Conversion};
use async_trait::async_trait;
use std::path::{Path, PathBuf};

/// Una conversión directa concreta. Los resultados se escriben en `work_dir`.
pub struct Task<'a> {
    pub input: &'a Path,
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
    vec![Box::new(NativeImage), Box::new(Magick), Box::new(Ffmpeg)]
}

fn pairs(from: &[&'static str], to: &[&'static str], cost: u32) -> Vec<Conversion> {
    from.iter()
        .flat_map(|&from| to.iter().map(move |&to| Conversion { from, to, cost }))
        .collect()
}
