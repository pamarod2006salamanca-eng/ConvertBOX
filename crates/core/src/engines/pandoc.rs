//! Documentos de texto con estructura.

use super::{Engine, Task, other_pairs};
use crate::{Error, JobContext, Result, formats, graph::Conversion, locate, output, runner, text};
use async_trait::async_trait;
use std::{fs, path::PathBuf};

pub struct Pandoc;

const NAME: &str = "Pandoc";
const OFFICE: &[&str] = &["docx", "odt"];
const MARKUP: &[&str] = &["md", "html", "tex", "rst"];

#[async_trait]
impl Engine for Pandoc {
    fn package(&self) -> Option<&'static str> {
        Some("pandoc")
    }

    fn available(&self) -> bool {
        locate::find("pandoc", "pandoc").is_some()
    }

    // FB2 queda para Calibre: aquí perdería las tablas.
    fn conversions(&self) -> Vec<Conversion> {
        let from = [OFFICE, MARKUP, &["epub"]].concat();
        let mut all = other_pairs(&from, &["docx", "odt", "rtf", "md", "html", "tex", "rst", "txt", "epub"], 20);
        // Entre formatos de oficina, LibreOffice conserva mejor el diseño.
        for c in &mut all {
            if OFFICE.contains(&c.from) && matches!(c.to, "docx" | "odt" | "rtf") {
                c.cost = 60;
            }
        }
        all
    }

    fn weight(&self, _: &str) -> usize {
        1
    }

    async fn run(&self, task: &Task<'_>, ctx: &JobContext) -> Result<Vec<PathBuf>> {
        let program = locate::require("pandoc", "pandoc")?;
        let input = task.work_dir.join(format!("in.{}", task.from));
        let out_dir = task.work_dir.join("out");
        fs::create_dir(&out_dir)?;
        let out = out_dir.join(format!("{}.{}", task.title, task.to));
        let mut cmd = runner::command(&program);
        // Un documento puede pedir imágenes de Internet: aquí no sale nada del equipo.
        for proxy in ["http_proxy", "https_proxy", "HTTP_PROXY", "HTTPS_PROXY"] {
            cmd.env(proxy, "http://127.0.0.1:9");
        }
        cmd.env_remove("no_proxy").env_remove("NO_PROXY");

        let markup_out = matches!(task.to, "md" | "tex" | "rst");
        if formats::is_text(task.from) {
            fs::write(&input, text::read(task.input)?)?;
            // Las imágenes se buscan junto al original.
            cmd.current_dir(task.input.parent().unwrap_or(task.work_dir));
        } else {
            output::stage(task.input, task.work_dir, &format!("in.{}", task.from))?;
            cmd.current_dir(&out_dir);
            if markup_out {
                cmd.arg("--extract-media=imagenes");
            }
        }
        cmd.args(["--from", reader(task.from), "--to", writer(task.to), "--output"]).arg(&out);
        match task.to {
            "html" => {
                cmd.args(["--standalone", "--embed-resources", "--mathml", "--metadata"]).arg(format!("pagetitle={}", task.title));
            }
            "epub" => {
                // En un archivo aparte solo vale si el documento no trae título.
                let metadata = task.work_dir.join("titulo.json");
                fs::write(&metadata, serde_json::json!({ "title": task.title }).to_string())?;
                cmd.arg("--mathml").arg("--metadata-file").arg(metadata);
            }
            "tex" | "rst" | "rtf" => {
                cmd.arg("--standalone");
            }
            _ => {}
        }
        if matches!(task.to, "md" | "txt" | "rst" | "html") {
            cmd.arg("--wrap=none");
        }
        cmd.arg(&input);
        runner::run(NAME, cmd, ctx, |_| {}).await.map_err(|e| match e {
            Error::Engine { detail, .. } if detail.contains("couldn't unpack") => {
                Error::engine(NAME, "no se pudo abrir el archivo. Puede estar dañado o protegido con contraseña.")
            }
            e => e,
        })?;
        // Si el documento traía imágenes, van con el texto en una carpeta.
        let has_media = fs::read_dir(&out_dir)?.count() > 1;
        Ok(vec![if has_media { out_dir } else { out }])
    }
}

fn reader(from: &str) -> &str {
    match from {
        "md" => "gfm+yaml_metadata_block",
        "tex" => "latex",
        other => other,
    }
}

fn writer(to: &str) -> &str {
    match to {
        "md" => "gfm",
        "tex" => "latex",
        "txt" => "plain",
        other => other,
    }
}
