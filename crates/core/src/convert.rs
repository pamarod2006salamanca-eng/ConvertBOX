//! Une rutas y motores: de un archivo a su resultado final.

use crate::{
    Error, JobContext, Options, Result, detect,
    engines::{self, Engine, Task},
    formats::{self, Category, Format},
    graph::{self, Edge},
    locate, output,
};
use serde::Serialize;
use std::path::{Path, PathBuf};
use tokio::sync::{Semaphore, SemaphorePermit};

pub struct Converter {
    engines: Vec<Box<dyn Engine>>,
    /// Un permiso por núcleo; cada motor pide los que va a ocupar.
    cores: Semaphore,
    total_cores: usize,
}

#[derive(Debug, Serialize)]
pub struct Target {
    #[serde(flatten)]
    pub format: &'static Format,
    /// Motores que habría que instalar para poder convertir.
    pub missing: Vec<&'static str>,
}

impl Default for Converter {
    fn default() -> Self {
        Self::new(engines::all())
    }
}

impl Converter {
    pub fn new(engines: Vec<Box<dyn Engine>>) -> Self {
        let total_cores = crate::cores();
        Self { engines, cores: Semaphore::new(total_cores), total_cores }
    }

    /// Espera a que haya `cores` núcleos libres y los reserva.
    pub async fn permit(&self, cores: usize, ctx: &JobContext) -> Result<SemaphorePermit<'_>> {
        tokio::select! {
            p = self.cores.acquire_many(cores.min(self.total_cores) as u32) => Ok(p.expect("el semáforo no se cierra")),
            _ = ctx.cancel.cancelled() => Err(Error::Cancelled),
        }
    }

    fn edges(&self, only_available: bool) -> Vec<Edge> {
        self.engines
            .iter()
            .enumerate()
            .filter(|(_, e)| !only_available || e.available())
            .flat_map(|(engine, e)| e.conversions().into_iter().map(move |conversion| Edge { engine, conversion }))
            .collect()
    }

    /// Formatos a los que tiene sentido convertir `from`, en orden de catálogo.
    pub fn targets(&self, from: &Format) -> Vec<Target> {
        let (ready, every) = (self.edges(true), self.edges(false));
        formats::FORMATS
            .iter()
            .filter(|to| sensible(from, to))
            .filter_map(|to| {
                if graph::route(&ready, from.id, to.id).is_some() {
                    return Some(Target { format: to, missing: vec![] });
                }
                let mut missing: Vec<_> = graph::route(&every, from.id, to.id)?
                    .iter()
                    .filter_map(|e| self.engines[e.engine].package())
                    .filter(|p| locate::package(p).is_some_and(|q| locate::find(q.id, q.program).is_none()))
                    .collect();
                missing.sort();
                missing.dedup();
                Some(Target { format: to, missing })
            })
            .collect()
    }

    /// Lo que ocuparía el resultado, midiendo de verdad: las imágenes se
    /// convierten aparte y del vídeo y el audio se prueban unos trozos.
    /// `None` si solo se puede saber haciendo todo el trabajo.
    pub async fn estimate(&self, input: &Path, to: &str, options: &Options, ctx: &JobContext) -> Result<Option<u64>> {
        use Category::*;
        let from = detect::detect(input)?;
        let to = formats::by_id(to).ok_or_else(|| Error::UnknownFormat(to.into()))?;
        match (from.category, to.category) {
            (Image, Image) => {
                let dir = tempfile::tempdir()?;
                let files = self.convert(input, to.id, dir.path(), options, ctx).await?;
                Ok(Some(files.iter().filter_map(|f| f.metadata().ok()).map(|m| m.len()).sum()))
            }
            (Video, Video | Audio | Image) | (Audio, Audio) => {
                let _permit = self.permit(4, ctx).await?;
                engines::ffmpeg::estimate(input, from.id, to.id, options, ctx).await.map(Some)
            }
            _ => Ok(None),
        }
    }

    /// Convierte `input` y deja el resultado en `out_dir`. El original no se toca.
    pub async fn convert(
        &self,
        input: &Path,
        to: &str,
        out_dir: &Path,
        options: &Options,
        ctx: &JobContext,
    ) -> Result<Vec<PathBuf>> {
        let from = detect::detect(input)?;
        let to = formats::by_id(to).ok_or_else(|| Error::UnknownFormat(to.into()))?;
        let no_route = || Error::NoRoute { from: from.label.into(), to: to.label.into() };
        if !sensible(from, to) {
            return Err(no_route());
        }
        let route = graph::route(&self.edges(true), from.id, to.id).ok_or_else(|| {
            match self.targets(from).iter().find(|t| t.format.id == to.id).and_then(|t| t.missing.first()) {
                Some(package) => Error::EngineMissing(locate::package(package).map_or(*package, |p| p.label).into()),
                None => no_route(),
            }
        })?;

        let stem = input.file_stem().unwrap_or_default().to_string_lossy();
        // «copia.tar.gz» se llama «copia».
        let stem = if from.category == Category::Archive { stem.trim_end_matches(".tar") } else { &stem };
        let work = output::work_dir(out_dir)?;
        let mut files = vec![input.to_path_buf()];
        for (i, edge) in route.iter().enumerate() {
            let step = ctx.part(i, route.len());
            let engine = &self.engines[edge.engine];
            let mut produced = Vec::new();
            for (j, file) in files.iter().enumerate() {
                let dir = work.path().join(format!("{i}-{j}"));
                std::fs::create_dir(&dir)?;
                let weight = engine.weight(edge.conversion.to).max(1);
                let _permit = self.permit(weight, ctx).await?;
                let task = Task {
                    input: file,
                    title: stem,
                    from: edge.conversion.from,
                    to: edge.conversion.to,
                    work_dir: &dir,
                    options,
                };
                let part = step.part(j, files.len());
                produced.extend(engine.run(&task, &part).await?);
                part.progress(1.0);
            }
            files = produced;
        }
        ctx.check()?;

        let ext = to.extensions.first().copied().unwrap_or_default();
        files
            .iter()
            .enumerate()
            .map(|(n, file)| {
                let stem = match files.len() {
                    1 => stem.to_string(),
                    _ => format!("{stem}-{}", part_name(file).unwrap_or_else(|| (n + 1).to_string())),
                };
                output::place(file, out_dir, &stem, ext)
            })
            .collect()
    }
}

/// Nombre que el motor dio a una de varias partes, como la hoja de un Excel.
fn part_name(file: &Path) -> Option<String> {
    let stem = file.file_stem()?.to_string_lossy();
    stem.strip_prefix(engines::PART).filter(|s| !s.is_empty()).map(Into::into)
}

/// Evita destinos absurdos que el grafo permitiría encadenando pasos.
fn sensible(from: &Format, to: &Format) -> bool {
    use Category::*;
    match (from.category, to.category) {
        (Video, Video | Audio) | (Audio, Audio) | (Image, Image) => true,
        (Video, Image) => to.id == "gif",
        (Image, Video) => from.id == "gif",
        (Document | Ebook, Document | Ebook) => true,
        // Una imagen por página, pasando por PDF.
        (Document | Ebook | Slides, Image) => matches!(to.id, "jpg" | "png"),
        (Image, Document) => to.id == "pdf",
        (Sheet, Sheet | Data) | (Data, Data | Sheet) => true,
        (Sheet, Document) => matches!(to.id, "pdf" | "html"),
        (Slides, Slides) => true,
        (Slides, Document) => to.id == "pdf",
        (Archive, Archive) => true,
        _ => false,
    }
}
