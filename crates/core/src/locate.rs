//! Dónde está cada programa: dentro de la app, entre los que ha activado el
//! usuario o, si ya lo tenía, en el equipo.

use crate::{Error, Result};
use serde::Serialize;
use std::{ffi::OsString, path::{Path, PathBuf}, sync::OnceLock};

#[derive(Debug, Serialize)]
pub struct Package {
    pub id: &'static str,
    pub label: &'static str,
    pub purpose: &'static str,
    /// Programa que demuestra que está.
    pub program: &'static str,
    /// Va dentro de la app. Los demás los activa quien los necesite.
    pub included: bool,
    /// Carpetas donde lo deja su instalador, si ya estaba en el equipo.
    #[serde(skip)]
    dirs: &'static [&'static str],
}

const fn included(id: &'static str, label: &'static str, purpose: &'static str, program: &'static str) -> Package {
    Package { id, label, purpose, program, included: true, dirs: &[] }
}

pub static PACKAGES: &[Package] = &[
    included("ffmpeg", "FFmpeg", "Vídeo y audio", "ffmpeg"),
    included("imagemagick", "ImageMagick", "HEIC, AVIF, SVG, PSD, TIFF y RAW", "magick"),
    included("sevenzip", "7-Zip", "ZIP, 7Z, TAR y RAR", "7zz"),
    included("mupdf", "MuPDF", "Páginas PDF a imágenes y texto", "mutool"),
    included("qpdf", "qpdf", "Unir, dividir y proteger PDF", "qpdf"),
    included("ghostscript", "Ghostscript", "Comprimir PDF", "gs"),
    included("tesseract", "Tesseract", "Texto de documentos escaneados", "tesseract"),
    included("whisper", "whisper.cpp", "Transcribir y crear subtítulos", "whisper-cli"),
    Package {
        id: "ytdlp",
        label: "YouTube",
        purpose: "Descargar vídeos y audio de YouTube y otras webs",
        program: "yt-dlp",
        included: false,
        dirs: SHARED,
    },
    Package {
        id: "libreoffice",
        label: "Office",
        purpose: "Word, Excel, PowerPoint y OpenDocument",
        program: "soffice",
        included: false,
        // No se mira en Homebrew: deja un enlace que sigue ahí al borrar la app.
        dirs: &["/Applications/LibreOffice.app/Contents/MacOS"],
    },
    Package {
        id: "calibre",
        label: "Libros",
        purpose: "EPUB, MOBI, AZW3 y PDF a Word",
        program: "ebook-convert",
        included: false,
        dirs: &["/Applications/calibre.app/Contents/MacOS"],
    },
    Package {
        id: "pandoc",
        label: "Texto",
        purpose: "Markdown, HTML, LaTeX y texto",
        program: "pandoc",
        included: false,
        dirs: SHARED,
    },
];

/// Una app abierta desde el Finder no hereda el PATH de la terminal.
const SHARED: &[&str] = &["/opt/homebrew/bin", "/usr/local/bin"];

#[derive(Debug)]
struct Dirs {
    /// Los programas incluidos, con sus bibliotecas al lado.
    included: PathBuf,
    /// Lo que descarga la app. Todo lo que escriben los motores se queda aquí.
    data: PathBuf,
}

static DIRS: OnceLock<Dirs> = OnceLock::new();

/// Lo llama la app al abrirse, antes de usar ningún motor.
pub fn setup(included: PathBuf, data: PathBuf) {
    let _ = DIRS.set(Dirs { included, data });
}

/// La app publicada no lleva dentro la ruta de este equipo.
#[cfg(debug_assertions)]
const HERE: &str = env!("CARGO_MANIFEST_DIR");
#[cfg(not(debug_assertions))]
const HERE: &str = ".";

fn dirs() -> &'static Dirs {
    // Pruebas y ejemplos: los motores de `scripts/motores` y una carpeta de datos aparte.
    DIRS.get_or_init(|| {
        let root = Path::new(HERE).join("../..");
        let from = |name: &str, usual: &str| std::env::var_os(name).map_or_else(|| root.join(usual), PathBuf::from);
        Dirs { included: from("CONVERTBOX_MOTORES", "src-tauri/motores"), data: from("CONVERTBOX_DATOS", "target/datos") }
    })
}

/// Donde se guardan los motores activados.
pub fn activated() -> PathBuf {
    dirs().data.join("motores")
}

/// Un programa que necesitan los motores pero no se enseña, como el que ejecuta JavaScript.
pub fn helper(program: &str) -> PathBuf {
    dirs().included.join("bin").join(program)
}

/// Un programa del propio sistema.
pub fn system(program: &str) -> Option<PathBuf> {
    ["/usr/bin", "/usr/sbin", "/bin"].iter().map(|d| Path::new(d).join(program)).find(|p| p.is_file())
}

pub fn package(id: &str) -> Option<&'static Package> {
    PACKAGES.iter().find(|p| p.id == id)
}

/// Ruta de `program`, que puede no ser el principal del paquete.
pub fn find(id: &str, program: &str) -> Option<PathBuf> {
    let package = package(id)?;
    if package.included {
        return Some(helper(program)).filter(|p| p.is_file());
    }
    own(id, program).or_else(|| package.dirs.iter().map(|d| Path::new(d).join(program)).find(|p| p.is_file()))
}

/// Ruta de un programa activado desde la app.
pub fn own(id: &str, program: &str) -> Option<PathBuf> {
    let inside = match id {
        "libreoffice" => "LibreOffice.app/Contents/MacOS",
        "calibre" => "calibre.app/Contents/MacOS",
        "pandoc" => "bin",
        _ => "",
    };
    // El paquete de yt-dlp le pone este nombre.
    let program = if id == "ytdlp" { "yt-dlp_macos" } else { program };
    Some(activated().join(id).join(inside).join(program)).filter(|p| p.is_file())
}

pub fn require(id: &str, program: &str) -> Result<PathBuf> {
    find(id, program).ok_or_else(|| Error::EngineMissing(package(id).map_or(id, |p| p.label).into()))
}

/// Entorno de todos los motores: dónde están sus piezas y dónde pueden escribir.
/// Así no dejan nada en las carpetas del usuario.
pub fn environment() -> Vec<(&'static str, OsString)> {
    let Dirs { included, data } = dirs();
    let cache = data.join("cache");
    let ghostscript = ["Resource/Init", "Resource/Font", "iccprofiles"].map(|d| included.join("ghostscript").join(d));
    vec![
        ("TESSDATA_PREFIX", included.join("tessdata").into()),
        ("FONTCONFIG_FILE", included.join("fonts.conf").into()),
        ("GS_LIB", std::env::join_paths(ghostscript).unwrap_or_default()),
        ("CALIBRE_CACHE_DIRECTORY", cache.join("calibre").into()),
        ("XDG_CACHE_HOME", cache.into()),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn todos_los_motores_incluidos_estan() {
        for p in PACKAGES.iter().filter(|p| p.included) {
            assert!(find(p.id, p.program).is_some(), "falta {}: ejecuta scripts/motores/motores.py", p.program);
        }
        assert!(helper("qjs").is_file() && find("ffmpeg", "ffprobe").is_some());
        assert!(system("curl").is_some() && find("nada", "nada").is_none());
    }
}
