//! Libros electrónicos y extracción de texto de PDF.

use super::{Engine, Task, other_pairs, percent};
use crate::{Error, JobContext, Result, formats, graph::Conversion, locate, output, runner};
use async_trait::async_trait;
use std::path::PathBuf;

pub struct Calibre;

const NAME: &str = "Calibre";
const BOOKS: &[&str] = &["epub", "mobi", "azw3", "fb2"];

#[async_trait]
impl Engine for Calibre {
    fn package(&self) -> Option<&'static str> {
        Some("calibre")
    }

    fn available(&self) -> bool {
        locate::find("calibre", "ebook-convert").is_some()
    }

    fn conversions(&self) -> Vec<Conversion> {
        // Como paso intermedio, EPUB es el que menos pierde y FB2 el que más.
        [
            other_pairs(BOOKS, &["epub"], 20),
            other_pairs(BOOKS, &["mobi", "azw3", "pdf", "docx", "txt"], 30),
            other_pairs(BOOKS, &["fb2"], 50),
            other_pairs(&["docx", "html", "txt"], BOOKS, 40),
            // Respeta los estilos de la página, que Pandoc descarta.
            other_pairs(&["html"], &["pdf"], 30),
            // Aproximado: un PDF no guarda párrafos ni tablas.
            other_pairs(&["pdf"], &["docx", "txt", "epub", "mobi", "azw3", "fb2"], 60),
        ]
        .concat()
    }

    fn weight(&self, to: &str) -> usize {
        if to == "pdf" { 3 } else { 1 }
    }

    async fn run(&self, task: &Task<'_>, ctx: &JobContext) -> Result<Vec<PathBuf>> {
        let program = locate::require("calibre", "ebook-convert")?;
        let ext = task.input.extension().and_then(|e| e.to_str()).unwrap_or_default();
        // Un HTML necesita sus imágenes al lado, así que se lee donde está.
        let input = if task.from == "html" && formats::by_extension(ext).is_some_and(|f| f.id == "html") {
            task.input.to_path_buf()
        } else {
            let name = format!("in.{}", task.from);
            output::stage(task.input, task.work_dir, &name)?;
            task.work_dir.join(name)
        };
        let out = task.work_dir.join(format!("out.{}", task.to));
        let mut cmd = runner::command(&program);
        cmd.arg(&input).arg(&out).env("CALIBRE_CONFIG_DIRECTORY", task.work_dir.join("config"));
        if !BOOKS.contains(&task.from) {
            cmd.arg("--title").arg(task.title);
        }
        if task.from == "html" {
            // Solo esta página, sin las que enlaza.
            cmd.args(["--max-levels", "0"]);
        }
        if task.to == "pdf" {
            cmd.args(["--paper-size", "a4"]);
        }
        if task.to == "docx" {
            cmd.args(["--docx-page-size", "a4"]);
        }
        runner::run(NAME, cmd, ctx, |line| {
            if let Some(p) = percent(line) {
                ctx.progress(p);
            }
        })
        .await
        .map_err(|e| match e {
            Error::Engine { detail, .. } => Error::engine(NAME, explain(&detail)),
            e => e,
        })?;
        if !out.is_file() {
            return Err(Error::engine(NAME, "no se generó ningún archivo"));
        }
        Ok(vec![out])
    }
}

/// Calibre termina con una traza de Python: solo interesa el motivo.
fn explain(detail: &str) -> String {
    if detail.contains("DRMError") || detail.contains("DRM") {
        return "este libro tiene DRM y no se puede convertir.".into();
    }
    let message = "no se pudo convertir. Puede que el archivo esté dañado";
    match detail.lines().rev().find_map(|l| l.split_once("Error: ")) {
        Some((kind, reason)) if !kind.contains(' ') => format!("{message} ({reason}).", reason = reason.trim_end_matches('.')),
        _ => format!("{message}."),
    }
}
