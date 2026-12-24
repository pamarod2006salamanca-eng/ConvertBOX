//! Núcleo de ConvertBOX: no sabe nada de ventanas ni de interfaz.

mod awake;
pub mod convert;
pub mod detect;
pub mod engines;
pub mod error;
pub mod fetch;
pub mod formats;
pub mod graph;
pub mod locate;
pub mod output;
pub mod packages;
pub mod queue;
pub mod runner;
pub mod text;
pub mod tools;

pub use error::{Error, Result};

use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Quality {
    /// Usa el hardware y ajustes ágiles.
    #[default]
    Fast,
    /// Comprime por CPU, con más cuidado y más lento.
    Best,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Options {
    pub quality: Quality,
    /// Límite en píxeles del lado mayor. Nunca agranda.
    pub max_side: Option<u32>,
    /// Resolución al convertir páginas en imágenes.
    pub dpi: Option<u32>,
}

/// Lo que un trabajo en marcha necesita para avisar del avance y cancelarse.
#[derive(Clone)]
pub struct JobContext {
    pub cancel: CancellationToken,
    progress: Arc<dyn Fn(f32) + Send + Sync>,
}

impl JobContext {
    pub fn new(cancel: CancellationToken, progress: impl Fn(f32) + Send + Sync + 'static) -> Self {
        Self { cancel, progress: Arc::new(progress) }
    }

    pub fn silent() -> Self {
        Self::new(CancellationToken::new(), |_| {})
    }

    pub fn progress(&self, value: f32) {
        (self.progress)(value.clamp(0.0, 1.0));
    }

    /// Contexto para la parte `index` de `total`: su 0-100 % es un tramo del padre.
    pub fn part(&self, index: usize, total: usize) -> Self {
        let parent = self.clone();
        Self::new(self.cancel.clone(), move |p| {
            parent.progress((index as f32 + p) / total.max(1) as f32)
        })
    }

    pub fn check(&self) -> Result<()> {
        if self.cancel.is_cancelled() { Err(Error::Cancelled) } else { Ok(()) }
    }
}

/// Núcleos rápidos. En Apple Silicon, sumar los de eficiencia frena a la IA.
pub fn performance_cores() -> usize {
    #[cfg(target_os = "macos")]
    if let Some(n) = std::process::Command::new("/usr/sbin/sysctl")
        .args(["-n", "hw.perflevel0.physicalcpu"])
        .output()
        .ok()
        .and_then(|o| String::from_utf8_lossy(&o.stdout).trim().parse().ok())
    {
        return n;
    }
    cores().div_ceil(2)
}

pub fn cores() -> usize {
    std::thread::available_parallelism().map_or(4, |n| n.get())
}
