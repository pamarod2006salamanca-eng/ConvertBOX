//! Archivos comprimidos.

use super::{Engine, Task, other_pairs, percent};
use crate::{Error, JobContext, Quality, Result, detect, graph::Conversion, locate, output, runner};
use async_trait::async_trait;
use std::{
    ffi::OsStr,
    fs,
    path::{Path, PathBuf},
};

pub struct SevenZip;

const NAME: &str = "7-Zip";

/// Avisos de 7-Zip cuando el contenido no está bien.
const DAMAGED: [&str; 5] = ["CRC Failed", "Data Error", "Headers Error", "Unexpected end of", "Cannot open the file as"];

#[async_trait]
impl Engine for SevenZip {
    fn package(&self) -> Option<&'static str> {
        Some("sevenzip")
    }

    fn available(&self) -> bool {
        program().is_ok()
    }

    fn conversions(&self) -> Vec<Conversion> {
        // RAR solo se extrae: su formato no permite crearlo con programas libres.
        other_pairs(&["zip", "7z", "tar", "gz", "xz", "bz2", "rar"], &["folder", "zip", "7z", "tar", "gz", "xz", "bz2"], 20)
    }

    fn weight(&self, to: &str) -> usize {
        if matches!(to, "folder" | "tar") { 1 } else { 4 }
    }

    async fn run(&self, task: &Task<'_>, ctx: &JobContext) -> Result<Vec<PathBuf>> {
        let content = task.work_dir.join("contenido");
        let wrapped = matches!(task.from, "gz" | "xz" | "bz2");
        // El nombre fijo da nombre a lo que hay dentro de un .gz suelto.
        let staged = if wrapped { task.title.to_string() + "." + task.from } else { format!("in.{}", task.from) };
        let staged = if task.from == "rar" {
            stage_rar(task.input, task.work_dir)?
        } else {
            output::stage(task.input, task.work_dir, &staged)?;
            staged
        };
        extract(&task.work_dir.join(&staged), &content, &ctx.part(0, 2)).await?;
        if wrapped && let Some(tar) = single_child(&content)?.filter(|f| detect::detect(f).is_ok_and(|f| f.id == "tar")) {
            let inner = task.work_dir.join("dentro");
            extract(&tar, &inner, &ctx.part(0, 2)).await?;
            fs::remove_dir_all(&content)?;
            fs::rename(inner, &content)?;
        }

        if task.to == "folder" {
            // «fotos.zip» con una única carpeta dentro no debe dar «fotos/fotos».
            let inner = single_child(&content)?.filter(|c| c.is_dir() && !c.is_symlink());
            return Ok(vec![inner.unwrap_or(content)]);
        }
        let ctx = ctx.part(1, 2);
        let out = task.work_dir.join(format!("out.{}", task.to));
        let best = task.options.quality == Quality::Best;
        if matches!(task.to, "gz" | "xz" | "bz2") {
            let tar = task.work_dir.join("out.tar");
            compress(&content, "tar", "*".as_ref(), &tar, best, &ctx).await?;
            let kind = if task.to == "gz" { "gzip" } else if task.to == "bz2" { "bzip2" } else { "xz" };
            compress(task.work_dir, kind, "out.tar".as_ref(), &out, best, &ctx).await?;
        } else {
            compress(&content, task.to, "*".as_ref(), &out, best, &ctx).await?;
        }
        Ok(vec![out])
    }
}

fn program() -> Result<PathBuf> {
    locate::require("sevenzip", if cfg!(windows) { "7z" } else { "7zz" })
}

/// Prepara un RAR junto con sus otras partes, si las tiene: «x.part2.rar»… o,
/// en los antiguos, «x.r00»… Devuelve el nombre de la primera.
fn stage_rar(input: &Path, dir: &Path) -> Result<String> {
    let name = input.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
    let base = name.strip_suffix(".rar").unwrap_or(&name);
    let numbered = base.rsplit_once(".part").filter(|(_, n)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
    let first = match numbered {
        Some((_, n)) if n.trim_start_matches('0') != "1" => {
            return Err(Error::Invalid(format!("Este RAR tiene varias partes. Elige la primera: la que acaba en «.part{:0>1$}.rar».", 1, n.len())));
        }
        Some((_, n)) => format!("in.part{n}.rar"),
        None => "in.rar".to_string(),
    };
    output::stage(input, dir, &first)?;
    let folder = input.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(".".as_ref());
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        let other = entry.file_name().to_string_lossy().to_lowercase();
        let Some(rest) = other.strip_prefix(numbered.map_or(base, |(base, _)| base)) else { continue };
        let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
        let sibling = match numbered {
            Some(_) => rest.strip_prefix(".part").and_then(|r| r.strip_suffix(".rar")).is_some_and(digits),
            // Después de «.r99» viene «.s00».
            None => rest.len() == 4 && rest.starts_with('.') && rest.as_bytes()[1].is_ascii_lowercase() && digits(&rest[2..]),
        };
        let staged = format!("in{rest}");
        if sibling && staged != first {
            output::stage(&entry.path(), dir, &staged)?;
        }
    }
    Ok(first)
}

/// 7-Zip ya impide escribir fuera de `to`, tanto por rutas como por enlaces.
async fn extract(archive: &Path, to: &Path, ctx: &JobContext) -> Result<()> {
    let mut cmd = runner::command(&program()?);
    let mut out = std::ffi::OsString::from("-o");
    out.push(to);
    // Con una contraseña vacía falla en vez de quedarse esperándola.
    cmd.args(["x", "-y", "-p", "-bso0", "-bsp1"]).arg(out).arg("--").arg(archive);
    run(cmd, ctx).await?;
    fs::create_dir_all(to)?;
    Ok(())
}

async fn compress(from: &Path, kind: &str, what: &OsStr, out: &Path, best: bool, ctx: &JobContext) -> Result<()> {
    let mut cmd = runner::command(&program()?);
    cmd.current_dir(from).args(["a", "-y", "-bso0", "-bsp1", "-snl"]).arg(format!("-t{kind}"));
    if kind != "tar" {
        cmd.arg(if best { "-mx=9" } else { "-mx=5" });
    }
    cmd.arg("--").arg(out).arg(what);
    run(cmd, ctx).await
}

async fn run(cmd: tokio::process::Command, ctx: &JobContext) -> Result<()> {
    runner::run(NAME, cmd, ctx, |line| {
        if let Some(p) = percent(line) {
            ctx.progress(p);
        }
    })
    .await
    .map_err(|e| match e {
        Error::Engine { detail, .. } if detail.contains("Wrong password") => {
            Error::engine(NAME, "el archivo está protegido con contraseña.")
        }
        Error::Engine { detail, .. } if detail.contains("Dangerous link") => {
            Error::engine(NAME, "el archivo intenta escribir fuera de su carpeta y no se ha extraído.")
        }
        // Va antes que los daños: 7-Zip también da por dañado lo que falta.
        Error::Engine { detail, .. } if detail.contains("Missing volume") => {
            Error::engine(NAME, "falta alguna de las partes del archivo; tienen que estar todas en la misma carpeta.")
        }
        Error::Engine { detail, .. } if DAMAGED.iter().any(|d| detail.contains(d)) => {
            Error::engine(NAME, "el archivo está dañado o incompleto.")
        }
        e => e,
    })
}

fn single_child(dir: &Path) -> Result<Option<PathBuf>> {
    let mut children = fs::read_dir(dir)?;
    let first = children.next().transpose()?.map(|e| e.path());
    Ok(first.filter(|_| children.next().is_none()))
}
