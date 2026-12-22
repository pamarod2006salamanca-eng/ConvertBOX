//! Formatos de imagen que el motor propio no cubre.

use super::{Engine, Task, pairs};
use crate::{Error, JobContext, Options, Quality, Result, graph::Conversion, locate, output, runner};
use async_trait::async_trait;
use std::path::PathBuf;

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
        let program = locate::require("imagemagick", "magick")?;
        // Se trabaja dentro de la carpeta con nombres fijos: ImageMagick
        // interpreta `%`, `[0]` o `*` cuando aparecen en una ruta.
        let input = format!("in.{}", task.from);
        output::stage(task.input, task.work_dir, &input)?;
        let mut cmd = runner::command(&program);
        cmd.current_dir(task.work_dir).args(args(task.from, task.to, &input, task.options));
        let result = runner::run(NAME, cmd, ctx, |_| {}).await;
        std::fs::remove_file(task.work_dir.join(&input))?;
        result?;

        // Un archivo con varias páginas sale como out-0, out-1…
        let mut files: Vec<PathBuf> =
            std::fs::read_dir(task.work_dir)?.map(|e| Ok(e?.path())).collect::<Result<_>>()?;
        if files.is_empty() {
            return Err(Error::engine(NAME, "no se generó ningún archivo"));
        }
        files.sort_by_key(|p| (p.as_os_str().len(), p.clone()));
        Ok(files)
    }
}

fn args(from: &str, to: &str, input: &str, options: &Options) -> Vec<String> {
    let mut a: Vec<String> = Vec::new();
    let mut add = |items: &[&str]| a.extend(items.iter().map(|s| s.to_string()));
    let animated = matches!(from, "gif" | "webp") && matches!(to, "gif" | "webp");
    if from == "svg" {
        add(&["-background", "none", "-density", "192"]);
    }
    // El prefijo fija el lector: el contenido no puede elegir otro más peligroso.
    let reader = match from {
        "raw" => "DNG",
        "jpg" => "JPEG",
        other => &other.to_ascii_uppercase(),
    };
    // En PSD la capa 0 es la imagen ya compuesta; en ICO, una sola variante.
    let first = matches!(from, "psd" | "ico" | "heic") || (matches!(from, "gif" | "webp") && !animated);
    add(&[&format!("{reader}:{input}{}", if first { "[0]" } else { "" })]);
    if animated {
        add(&["-coalesce"]);
    }
    add(&["-auto-orient"]);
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
        let a = args("gif", "webp", "in.gif", &Options::default());
        assert_eq!(a[0], "GIF:in.gif");
        assert!(a.contains(&"-coalesce".into()));
        assert_eq!(args("gif", "avif", "in.gif", &Options::default())[0], "GIF:in.gif[0]");
        assert_eq!(args("raw", "tiff", "in.raw", &Options::default())[0], "DNG:in.raw");
    }

    #[test]
    fn jpg_compone_sobre_blanco_y_solo_reduce() {
        let o = Options { max_side: Some(800), ..Default::default() };
        let a = args("png", "jpg", "in.png", &o).join(" ");
        assert!(a.contains("-resize 800x800>") && a.contains("-background white -alpha remove"));
    }
}
