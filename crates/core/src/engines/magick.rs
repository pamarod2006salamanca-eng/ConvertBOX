//! Formatos de imagen que el motor propio no cubre.

use super::{Engine, Task, pairs};
use crate::{Error, JobContext, Options, Quality, Result, graph::Conversion, locate, output, runner};
use async_trait::async_trait;
use std::path::{Path, PathBuf};

pub struct Magick;

const NAME: &str = "ImageMagick";

#[async_trait]
impl Engine for Magick {
    fn package(&self) -> Option<&'static str> {
        Some("imagemagick")
    }

    fn available(&self) -> bool {
        locate::find("imagemagick", "magick").is_some()
    }

    fn conversions(&self) -> Vec<Conversion> {
        pairs(
            &["heic", "avif", "svg", "psd", "raw", "tiff", "gif", "jpg", "png", "webp", "bmp", "ico"],
            &["jpg", "png", "webp", "avif", "heic", "gif", "tiff", "bmp"],
            20,
        )
    }

    fn weight(&self, to: &str) -> usize {
        if matches!(to, "avif" | "heic") { 4 } else { 2 }
    }

    async fn run(&self, task: &Task<'_>, ctx: &JobContext) -> Result<Vec<PathBuf>> {
        run(task.input, task.from, task.to, task.work_dir, task.options, &Edit::default(), ctx).await
    }
}

/// Lo que una edición añade a una conversión normal.
#[derive(Default)]
pub struct Edit {
    /// Operaciones que van después de enderezar y antes de reducir.
    pub operations: Vec<String>,
    /// Quita los metadatos, menos el perfil de color.
    pub clean: bool,
}

/// Tamaño de la primera imagen, ya derecha.
pub async fn size(input: &Path, from: &str, dir: &Path, ctx: &JobContext) -> Result<(u32, u32)> {
    let name = format!("medir.{from}");
    output::stage(input, dir, &name)?;
    let mut cmd = runner::command(&locate::require("imagemagick", "magick")?);
    cmd.current_dir(dir);
    if from == "svg" {
        cmd.args(SVG);
    }
    cmd.args([&format!("{}:{name}[0]", reader(from)), "-auto-orient", "-format", "%w %h\n", "info:"]);
    let mut size = None;
    let result = runner::run(NAME, cmd, ctx, |line| {
        size = size.or_else(|| line.split_once(' ').and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?))));
    })
    .await;
    std::fs::remove_file(dir.join(&name))?;
    result.map_err(|e| explain(e, from))?;
    size.ok_or_else(|| Error::engine(NAME, "no se pudo medir la imagen"))
}

pub async fn run(input: &Path, from: &str, to: &str, dir: &Path, options: &Options, edit: &Edit, ctx: &JobContext) -> Result<Vec<PathBuf>> {
    let program = locate::require("imagemagick", "magick")?;
    // Se trabaja dentro de la carpeta con nombres fijos: ImageMagick
    // interpreta `%`, `[0]` o `*` cuando aparecen en una ruta.
    let staged = format!("in.{from}");
    output::stage(input, dir, &staged)?;
    let mut cmd = runner::command(&program);
    cmd.current_dir(dir).args(args(from, to, &staged, options, edit));
    let result = runner::run(NAME, cmd, ctx, |_| {}).await;
    std::fs::remove_file(dir.join(&staged))?;
    result.map_err(|e| explain(e, from))?;

    // Un archivo con varias páginas sale como out-0, out-1…
    let mut files: Vec<PathBuf> =
        std::fs::read_dir(dir)?.map(|e| Ok(e?.path())).collect::<Result<_>>()?;
    if files.is_empty() {
        return Err(Error::engine(NAME, "no se generó ningún archivo"));
    }
    files.sort_by_key(|p| (p.as_os_str().len(), p.clone()));
    Ok(files)
}

/// Los fallos habituales al leer un RAW, en claro.
fn explain(e: Error, from: &str) -> Error {
    match e {
        Error::Engine { detail, .. } if from == "raw" && detail.contains("not RAW file") => {
            Error::engine(NAME, "no es una foto RAW o es de una cámara que no se admite.")
        }
        Error::Engine { detail, .. } if from == "raw" && detail.contains("Input/output error") => {
            Error::engine(NAME, "la foto está dañada o incompleta.")
        }
        e => e,
    }
}

/// Los SVG no tienen píxeles: se dibujan al doble de su tamaño.
const SVG: [&str; 4] = ["-background", "none", "-density", "192"];

/// Fija el lector: el contenido no puede elegir otro más peligroso.
fn reader(from: &str) -> String {
    match from {
        "raw" => "DNG".into(),
        "jpg" => "JPEG".into(),
        other => other.to_ascii_uppercase(),
    }
}

fn args(from: &str, to: &str, input: &str, options: &Options, edit: &Edit) -> Vec<String> {
    let mut a: Vec<String> = Vec::new();
    let mut add = |items: &[&str]| a.extend(items.iter().map(|s| s.to_string()));
    let animated = matches!(from, "gif" | "webp") && matches!(to, "gif" | "webp");
    if from == "svg" {
        add(&SVG);
    }
    // En PSD la capa 0 es la imagen ya compuesta; en ICO, una sola variante.
    let first = matches!(from, "psd" | "ico" | "heic") || (matches!(from, "gif" | "webp") && !animated);
    add(&[&format!("{}:{input}{}", reader(from), if first { "[0]" } else { "" })]);
    if animated {
        add(&["-coalesce"]);
    }
    add(&["-auto-orient"]);
    add(&edit.operations.iter().map(String::as_str).collect::<Vec<_>>());
    if edit.clean {
        add(&["+profile", "!icc,!icm,*", "+set", "comment", "+set", "label"]);
    }
    if let Some(side) = options.max_side {
        add(&["-resize", &format!("{side}x{side}>")]);
    }
    if to == "jpg" {
        add(&["-background", "white", "-alpha", "remove", "-alpha", "off"]);
    }
    let best = options.quality == Quality::Best;
    match to {
        "jpg" => add(&["-quality", if best { "95" } else { "85" }]),
        "webp" => add(&["-quality", if best { "95" } else { "82" }]),
        "heic" => add(&["-quality", if best { "80" } else { "60" }]),
        "avif" => add(&["-quality", if best { "80" } else { "60" }, "-define", if best { "heic:speed=4" } else { "heic:speed=8" }]),
        "tiff" => add(&["-compress", "LZW"]),
        "gif" if animated => add(&["-layers", "Optimize"]),
        _ => {}
    }
    add(&[&format!("out.{to}")]);
    a
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fija_el_lector_y_conserva_la_animacion() {
        let a = args("gif", "webp", "in.gif", &Options::default(), &Edit::default());
        assert_eq!(a[0], "GIF:in.gif");
        assert!(a.contains(&"-coalesce".into()));
        assert_eq!(args("gif", "avif", "in.gif", &Options::default(), &Edit::default())[0], "GIF:in.gif[0]");
        assert_eq!(args("raw", "tiff", "in.raw", &Options::default(), &Edit::default())[0], "DNG:in.raw");
    }

    #[test]
    fn jpg_compone_sobre_blanco_y_solo_reduce() {
        let o = Options { max_side: Some(800), ..Default::default() };
        let a = args("png", "jpg", "in.png", &o, &Edit::default()).join(" ");
        assert!(a.contains("-resize 800x800>") && a.contains("-background white -alpha remove"));
    }
}
