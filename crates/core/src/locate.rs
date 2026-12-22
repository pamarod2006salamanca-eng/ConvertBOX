//! Localiza los programas externos y sabe cómo instalarlos.

use crate::{Error, JobContext, Result, runner};
use serde::Serialize;
use std::path::PathBuf;

#[derive(Debug, Serialize)]
pub struct Package {
    pub id: &'static str,
    pub label: &'static str,
    pub purpose: &'static str,
    /// Programa que demuestra que está instalado.
    pub program: &'static str,
    #[serde(skip)]
    pub brew: &'static str,
    #[serde(skip)]
    pub winget: &'static str,
}

pub static PACKAGES: &[Package] = &[
    Package {
        id: "ffmpeg",
        label: "FFmpeg",
        purpose: "Vídeo y audio",
        program: "ffmpeg",
        // La fórmula básica no trae libass, necesario para incrustar subtítulos.
        brew: "ffmpeg-full",
        winget: "Gyan.FFmpeg",
    },
    Package {
        id: "imagemagick",
        label: "ImageMagick",
        purpose: "HEIC, AVIF, SVG, PSD, TIFF y RAW",
        program: "magick",
        // La básica no lee RAW ni usa librsvg para los SVG.
        brew: "imagemagick-full",
        winget: "ImageMagick.ImageMagick",
    },
];

#[derive(Debug, Serialize)]
pub struct Status {
    #[serde(flatten)]
    pub package: &'static Package,
    pub path: Option<PathBuf>,
}

pub fn status() -> Vec<Status> {
    PACKAGES.iter().map(|package| Status { package, path: find(package.id, package.program) }).collect()
}

/// Ruta de `program`, buscando antes en el paquete que instala la app. Una app
/// abierta desde el Finder no hereda el PATH de la terminal.
pub fn find(package: &str, program: &str) -> Option<PathBuf> {
    let file = if cfg!(windows) { format!("{program}.exe") } else { program.to_string() };
    let mut dirs: Vec<PathBuf> = Vec::new();
    if cfg!(target_os = "macos") {
        for prefix in ["/opt/homebrew", "/usr/local"] {
            if let Some(p) = PACKAGES.iter().find(|p| p.id == package) {
                dirs.push(format!("{prefix}/opt/{}/bin", p.brew).into());
            }
            dirs.push(format!("{prefix}/bin").into());
        }
    }
    if let Some(path) = std::env::var_os("PATH") {
        dirs.extend(std::env::split_paths(&path));
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        dirs.push(PathBuf::from(local).join("Microsoft/WinGet/Links"));
    }
    dirs.into_iter().map(|d| d.join(&file)).find(|p| p.is_file())
}

pub fn require(package: &str, program: &str) -> Result<PathBuf> {
    find(package, program).ok_or_else(|| {
        let label = PACKAGES.iter().find(|p| p.id == package).map_or(package, |p| p.label);
        Error::EngineMissing(label.into())
    })
}

pub async fn install(id: &str, ctx: &JobContext, on_line: impl FnMut(&str) + Send) -> Result<()> {
    let package = PACKAGES
        .iter()
        .find(|p| p.id == id)
        .ok_or_else(|| Error::Invalid(format!("Motor desconocido: {id}")))?;
    let mut cmd;
    if cfg!(windows) {
        cmd = runner::command("winget".as_ref());
        cmd.args(["install", "--exact", "--id", package.winget]);
        cmd.args(["--accept-package-agreements", "--accept-source-agreements"]);
    } else {
        let brew = find("", "brew")
            .ok_or_else(|| Error::Invalid("Hace falta Homebrew (https://brew.sh) para instalar motores.".into()))?;
        cmd = runner::command(&brew);
        cmd.args(["install", "--formula", package.brew]).env("HOMEBREW_NO_ANALYTICS", "1");
    }
    runner::run(package.label, cmd, ctx, on_line).await
}
