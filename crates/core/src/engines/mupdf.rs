//! PDF a imágenes y texto, e imágenes a PDF.

use super::{Engine, Task, native_image, pairs};
use crate::{Error, JobContext, Options, Result, graph::Conversion, locate, output, runner};
use async_trait::async_trait;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use tokio::{process::Command, sync::Semaphore, task::JoinSet};
use tokio_util::sync::CancellationToken;

pub struct Mupdf;

const NAME: &str = "MuPDF";
const DPI: u32 = 200;
/// Un plano a mucha resolución agotaría la memoria.
const MAX_SIDE: u32 = 12_000;
/// Páginas por proceso: menos aprovecha mal los núcleos y más retrasa el progreso.
const CHUNK: usize = 6;
/// A4 en puntos.
const SHEET: (f32, f32) = (595.0, 842.0);

#[async_trait]
impl Engine for Mupdf {
    fn package(&self) -> Option<&'static str> {
        Some("mupdf")
    }

    fn available(&self) -> bool {
        locate::find("mupdf", "mutool").is_some()
    }

    fn conversions(&self) -> Vec<Conversion> {
        [
            pairs(&["pdf"], &["jpg", "png"], 10),
            pairs(&["jpg", "png", "tiff"], &["pdf"], 5),
            // El mismo coste que Calibre: si fuera menor, los formatos con
            // títulos y listas saldrían del texto y los perderían.
            pairs(&["pdf"], &["txt"], 60),
        ]
        .concat()
    }

    fn weight(&self, to: &str) -> usize {
        if matches!(to, "jpg" | "png") { 4 } else { 1 }
    }

    async fn run(&self, task: &Task<'_>, ctx: &JobContext) -> Result<Vec<PathBuf>> {
        // MuPDF interpreta los `%` de las rutas.
        let name = format!("in.{}", task.from);
        output::stage(task.input, task.work_dir, &name)?;
        let input = task.work_dir.join(name);
        let result = match (task.from, task.to) {
            (_, "jpg" | "png") => to_images(&input, task.title, task.to, task.work_dir, self.weight(task.to), task.options, ctx).await,
            ("pdf", _) => to_text(&input, task.work_dir, ctx).await,
            ("tiff", _) => {
                // Un TIFF puede traer varias páginas y ya indica su tamaño.
                let out = task.work_dir.join("out.pdf");
                run(mutool(task.work_dir)?.args(["convert", "-O", "compress,compress-images", "-o", "out.pdf", "in.tiff"]), ctx).await?;
                Ok(out)
            }
            _ => from_image(&input, task.from, task.work_dir, ctx).await,
        };
        result.map(|file| vec![file])
    }
}

pub fn mutool(dir: &Path) -> Result<Command> {
    let mut cmd = runner::command(&locate::require("mupdf", "mutool")?);
    cmd.current_dir(dir);
    Ok(cmd)
}

async fn run(cmd: &mut Command, ctx: &JobContext) -> Result<()> {
    let cmd = std::mem::replace(cmd, Command::new(""));
    runner::run(NAME, cmd, ctx, |_| {}).await.map_err(|e| match e {
        Error::Engine { detail, .. } if detail.contains("password") => {
            Error::Invalid("Este PDF tiene contraseña. Ábrelo desde la pantalla PDF.".into())
        }
        e => e,
    })
}

/// Lado mayor de cada página, en puntos.
pub async fn page_sides(pdf: &Path, ctx: &JobContext) -> Result<Vec<f32>> {
    let mut cmd = mutool(pdf.parent().unwrap_or(Path::new(".")))?;
    cmd.arg("pages").arg(pdf.file_name().unwrap_or_default());
    let mut xml = String::from("<r>");
    runner::run(NAME, cmd, ctx, |line| {
        if line.starts_with('<') {
            xml.push_str(line);
        }
    })
    .await
    .map_err(|e| match e {
        Error::Engine { detail, .. } if detail.contains("password") => {
            Error::Invalid("Este PDF tiene contraseña. Ábrelo desde la pantalla PDF.".into())
        }
        e => e,
    })?;
    xml.push_str("</r>");
    let doc = roxmltree::Document::parse(&xml).map_err(|e| Error::engine(NAME, e))?;
    let sides: Vec<f32> = doc
        .root_element()
        .children()
        .filter(|n| n.has_tag_name("page"))
        .map(|page| {
            let side = |tag| {
                let b = page.children().find(|n| n.has_tag_name(tag))?;
                let n = |key| b.attribute(key)?.parse::<f32>().ok();
                Some((n("r")? - n("l")?).abs().max((n("t")? - n("b")?).abs()))
            };
            ["TrimBox", "CropBox", "MediaBox"].into_iter().find_map(side).unwrap_or(SHEET.1)
        })
        .collect();
    if sides.is_empty() { Err(Error::Invalid("Este PDF está dañado o no tiene páginas.".into())) } else { Ok(sides) }
}

/// Una imagen por página. Si hay varias, van dentro de una carpeta.
pub async fn to_images(
    pdf: &Path,
    title: &str,
    to: &str,
    work_dir: &Path,
    workers: usize,
    options: &Options,
    ctx: &JobContext,
) -> Result<PathBuf> {
    let pages = page_sides(pdf, ctx).await?.len();
    let digits = pages.to_string().len();
    let dir = work_dir.join("paginas");
    fs::create_dir(&dir)?;
    let (slots, done) = (Arc::new(Semaphore::new(workers.max(1))), Arc::new(Mutex::new(0)));
    let mut set = JoinSet::new();
    let ctx = &JobContext { cancel: ctx.cancel.child_token(), ..ctx.clone() };
    for first in (1..=pages).step_by(CHUNK) {
        let last = (first + CHUNK - 1).min(pages);
        let (slots, done, dir, ctx, options) = (slots.clone(), done.clone(), dir.clone(), ctx.clone(), options.clone());
        let (pdf, title, to) = (pdf.to_path_buf(), title.to_string(), to.to_string());
        set.spawn(async move {
            let _slot = slots.acquire().await.expect("el semáforo no se cierra");
            let mut cmd = mutool(&dir)?;
            cmd.args(["draw", "-q", "-r", &options.dpi.unwrap_or(DPI).clamp(36, 1200).to_string()]);
            cmd.args(["-w", &MAX_SIDE.to_string(), "-h", &MAX_SIDE.to_string(), "-o", "%d.png"]);
            run(cmd.arg(&pdf).arg(format!("{first}-{last}")), &ctx).await?;
            for page in first..=last {
                let drawn = dir.join(format!("{page}.png"));
                let name = dir.join(format!("{title} {page:0digits$}.{to}"));
                if to == "png" {
                    fs::rename(&drawn, name)?;
                } else {
                    let options = Options { max_side: None, ..options.clone() };
                    native_image::convert_file(drawn.clone(), "png", "jpg", name, options).await?;
                    fs::remove_file(drawn)?;
                }
                ctx.check()?;
                // Se avisa con el contador cogido para que el progreso nunca retroceda.
                let mut done = done.lock().unwrap();
                *done += 1;
                ctx.progress(*done as f32 / pages as f32);
            }
            Ok::<_, Error>(())
        });
    }
    finish(set, &ctx.cancel).await?;
    Ok(if pages == 1 { dir.join(format!("{title} 1.{to}")) } else { dir })
}

/// Espera a todas las tareas y devuelve el primer fallo, que detiene a las demás.
/// Si no se esperase, alguna podría escribir aún en la carpeta temporal mientras
/// se borra, y quedarían restos.
pub async fn finish(mut set: JoinSet<Result<()>>, stop: &CancellationToken) -> Result<()> {
    let mut outcome = Ok(());
    while let Some(result) = set.join_next().await {
        if let Err(e) = result.unwrap_or_else(|e| Err(Error::engine(NAME, e))) {
            stop.cancel();
            outcome = outcome.and(Err(e));
        }
    }
    outcome
}

pub async fn to_text(pdf: &Path, work_dir: &Path, ctx: &JobContext) -> Result<PathBuf> {
    run(mutool(work_dir)?.args(["draw", "-q", "-F", "txt", "-o", "out.txt"]).arg(pdf), ctx).await?;
    let out = work_dir.join("out.txt");
    let text = String::from_utf8_lossy(&fs::read(&out)?).replace('\u{c}', "\n");
    if text.trim().is_empty() {
        return Err(Error::Invalid("Este PDF no tiene texto: es una imagen. En la pantalla PDF puedes reconocerlo (OCR).".into()));
    }
    fs::write(&out, text)?;
    Ok(out)
}

/// Una página por imagen, en una hoja que no pasa de A4. Los JPG se incrustan
/// tal cual, sin volver a comprimirlos.
async fn from_image(input: &Path, from: &'static str, work_dir: &Path, ctx: &JobContext) -> Result<PathBuf> {
    let (image, width, height) = native_image::upright(input.to_path_buf(), from).await?;
    let (w, h) = sheet(width, height);
    let name = image.file_name().unwrap_or_default().to_string_lossy();
    fs::write(
        work_dir.join("pagina.txt"),
        format!("%%MediaBox 0 0 {w} {h}\n%%Image Im0 {name}\nq {w} 0 0 {h} 0 0 cm /Im0 Do Q\n"),
    )?;
    run(mutool(work_dir)?.args(["create", "-O", "compress,compress-images", "-o", "out.pdf", "pagina.txt"]), ctx).await?;
    Ok(work_dir.join("out.pdf"))
}

/// Tamaño de la hoja en puntos: a 96 ppp o, si no cabe, ajustado a A4.
fn sheet(width: u32, height: u32) -> (f32, f32) {
    let (w, h) = (width as f32, height as f32);
    let (max_w, max_h) = if w > h { (SHEET.1, SHEET.0) } else { SHEET };
    let scale = (max_w / w).min(max_h / h).min(0.75);
    (w * scale, h * scale)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn la_hoja_no_pasa_de_a4_ni_deforma() {
        assert_eq!(sheet(400, 200), (300.0, 150.0));
        let (w, h) = sheet(4000, 3000);
        assert!(w <= 842.0 && h <= 595.1 && (w / h - 4.0 / 3.0).abs() < 0.001);
        assert_eq!(sheet(1000, 9000).1, 842.0);
    }
}
