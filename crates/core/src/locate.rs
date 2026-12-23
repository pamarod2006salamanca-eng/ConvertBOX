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
    /// Homebrew lo instala como aplicación.
    #[serde(skip)]
    pub cask: bool,
    /// Carpetas propias donde se instala, además de las habituales.
    #[serde(skip)]
    pub dirs: &'static [&'static str],
    #[serde(skip)]
    pub winget: &'static str,
}

pub const GHOSTSCRIPT: &str = if cfg!(windows) { "gswin64c" } else { "gs" };

pub static PACKAGES: &[Package] = &[
    Package {
        id: "ffmpeg",
        label: "FFmpeg",
        purpose: "Vídeo y audio",
        program: "ffmpeg",
        // La fórmula básica no trae libass, necesario para incrustar subtítulos.
        brew: "ffmpeg-full",
        cask: false,
        dirs: &[],
        winget: "Gyan.FFmpeg",
    },
    Package {
        id: "imagemagick",
        label: "ImageMagick",
        purpose: "HEIC, AVIF, SVG, PSD, TIFF y RAW",
        program: "magick",
        // La básica no lee RAW ni usa librsvg para los SVG.
        brew: "imagemagick-full",
        cask: false,
        dirs: &[],
        winget: "ImageMagick.ImageMagick",
    },
    Package {
        id: "libreoffice",
        label: "LibreOffice",
        purpose: "Word, Excel, PowerPoint y OpenDocument",
        program: "soffice",
        brew: "libreoffice",
        cask: true,
        dirs: &["/Applications/LibreOffice.app/Contents/MacOS", r"C:\Program Files\LibreOffice\program"],
        winget: "TheDocumentFoundation.LibreOffice",
    },
    Package {
        id: "pandoc",
        label: "Pandoc",
        purpose: "Markdown, HTML, LaTeX y texto",
        program: "pandoc",
        brew: "pandoc",
        cask: false,
        dirs: &[r"C:\Program Files\Pandoc"],
        winget: "JohnMacFarlane.Pandoc",
    },
    Package {
        id: "calibre",
        label: "Calibre",
        purpose: "Libros electrónicos y PDF a Word",
        program: "ebook-convert",
        brew: "calibre",
        cask: true,
        dirs: &["/Applications/calibre.app/Contents/MacOS", r"C:\Program Files\Calibre2"],
        winget: "calibre.calibre",
    },
    Package {
        id: "sevenzip",
        label: "7-Zip",
        purpose: "ZIP, 7Z, TAR y RAR",
        program: if cfg!(windows) { "7z" } else { "7zz" },
        brew: "sevenzip",
        cask: false,
        dirs: &[r"C:\Program Files\7-Zip"],
        winget: "7zip.7zip",
    },
    Package {
        id: "ytdlp",
        label: "yt-dlp",
        purpose: "Descargas de YouTube y otros sitios",
        program: "yt-dlp",
        brew: "yt-dlp",
        cask: false,
        dirs: &[],
        winget: "yt-dlp.yt-dlp",
    },
    Package {
        id: "deno",
        label: "Deno",
        purpose: "yt-dlp lo necesita para YouTube",
        program: "deno",
        brew: "deno",
        cask: false,
        dirs: &[],
        winget: "DenoLand.Deno",
    },
    Package {
        id: "mupdf",
        label: "MuPDF",
        purpose: "Páginas PDF a imágenes y texto",
        program: "mutool",
        brew: "mupdf-tools",
        cask: false,
        dirs: &[],
        winget: "ArtifexSoftware.mutool",
    },
    Package {
        id: "qpdf",
        label: "qpdf",
        purpose: "Unir, dividir y proteger PDF",
        program: "qpdf",
        brew: "qpdf",
        cask: false,
        dirs: &[],
        winget: "QPDF.QPDF",
    },
    Package {
        id: "ghostscript",
        label: "Ghostscript",
        purpose: "Comprimir PDF",
        program: GHOSTSCRIPT,
        brew: "ghostscript",
        cask: false,
        dirs: &[],
        // No está en winget.
        winget: "",
    },
    Package {
        id: "tesseract",
        label: "Tesseract",
        purpose: "Reconocer texto en documentos escaneados",
        program: "tesseract",
        // Trae los idiomas e instala también el programa.
        brew: "tesseract-lang",
        cask: false,
        dirs: &[],
        winget: "UB-Mannheim.TesseractOCR",
    },
    Package {
        id: "whisper",
        label: "whisper.cpp",
        purpose: "Transcribir y crear subtítulos",
        program: "whisper-cli",
        brew: "whisper.cpp",
        cask: false,
        dirs: &[],
        // No está en winget.
        winget: "",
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
    let known = PACKAGES.iter().find(|p| p.id == package);
    let mut dirs: Vec<PathBuf> = known.iter().flat_map(|p| p.dirs).map(PathBuf::from).collect();
    if cfg!(target_os = "macos") {
        for prefix in ["/opt/homebrew", "/usr/local"] {
            if let Some(p) = known {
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
    manage(id, "install", ctx, on_line).await
}

/// Los sitios de vídeo cambian a menudo, y yt-dlp deja de funcionar si no se actualiza.
pub async fn upgrade(id: &str, ctx: &JobContext, on_line: impl FnMut(&str) + Send) -> Result<()> {
    manage(id, "upgrade", ctx, on_line).await
}

async fn manage(id: &str, action: &str, ctx: &JobContext, on_line: impl FnMut(&str) + Send) -> Result<()> {
    let package = PACKAGES
        .iter()
        .find(|p| p.id == id)
        .ok_or_else(|| Error::Invalid(format!("Motor desconocido: {id}")))?;
    let mut cmd;
    if cfg!(windows) {
        if package.winget.is_empty() {
            return Err(Error::Invalid(format!("Descarga {} desde su página oficial.", package.label)));
        }
        cmd = runner::command("winget".as_ref());
        cmd.args([action, "--exact", "--id", package.winget]);
        cmd.args(["--accept-package-agreements", "--accept-source-agreements"]);
    } else {
        let brew = find("", "brew")
            .ok_or_else(|| Error::Invalid("Hace falta Homebrew (https://brew.sh) para instalar motores.".into()))?;
        cmd = runner::command(&brew);
        let kind = if package.cask { "--cask" } else { "--formula" };
        cmd.args([action, kind, package.brew]).env("HOMEBREW_NO_ANALYTICS", "1");
    }
    runner::run(package.label, cmd, ctx, on_line).await
}
