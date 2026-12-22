//! Catálogo de formatos. Un formato se identifica por un texto corto (`"mp4"`).

use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Category {
    Video,
    Audio,
    Image,
}

#[derive(Debug, Serialize)]
pub struct Format {
    pub id: &'static str,
    pub label: &'static str,
    pub category: Category,
    /// La primera extensión es la que se usa al escribir.
    pub extensions: &'static [&'static str],
}

const fn f(
    id: &'static str,
    label: &'static str,
    category: Category,
    extensions: &'static [&'static str],
) -> Format {
    Format { id, label, category, extensions }
}

use Category::*;

pub static FORMATS: &[Format] = &[
    f("mp4", "MP4", Video, &["mp4", "m4v"]),
    f("mkv", "MKV", Video, &["mkv"]),
    f("mov", "MOV", Video, &["mov", "qt"]),
    f("webm", "WebM", Video, &["webm"]),
    f("avi", "AVI", Video, &["avi"]),
    f("wmv", "WMV", Video, &["wmv", "asf"]),
    f("flv", "FLV", Video, &["flv"]),
    f("mpg", "MPEG", Video, &["mpg", "mpeg", "vob"]),
    f("ts", "MPEG-TS", Video, &["ts", "mts", "m2ts"]),
    f("3gp", "3GP", Video, &["3gp", "3g2"]),
    f("mp3", "MP3", Audio, &["mp3"]),
    f("m4a", "M4A (AAC)", Audio, &["m4a", "aac"]),
    f("wav", "WAV", Audio, &["wav"]),
    f("flac", "FLAC", Audio, &["flac"]),
    f("ogg", "OGG", Audio, &["ogg", "oga"]),
    f("opus", "Opus", Audio, &["opus"]),
    f("aiff", "AIFF", Audio, &["aiff", "aif"]),
    f("wma", "WMA", Audio, &["wma"]),
    f("ac3", "AC3", Audio, &["ac3"]),
    f("jpg", "JPG", Image, &["jpg", "jpeg", "jfif"]),
    f("png", "PNG", Image, &["png"]),
    f("webp", "WebP", Image, &["webp"]),
    f("avif", "AVIF", Image, &["avif"]),
    f("heic", "HEIC", Image, &["heic", "heif"]),
    f("gif", "GIF", Image, &["gif"]),
    f("tiff", "TIFF", Image, &["tiff", "tif"]),
    f("bmp", "BMP", Image, &["bmp"]),
    f("ico", "ICO", Image, &["ico"]),
    f("svg", "SVG", Image, &["svg"]),
    f("psd", "PSD", Image, &["psd"]),
    f("raw", "RAW de cámara", Image, &["dng", "cr2", "cr3", "nef", "arw", "raf", "orf", "rw2"]),
];

pub fn by_id(id: &str) -> Option<&'static Format> {
    FORMATS.iter().find(|f| f.id == id)
}

pub fn by_extension(ext: &str) -> Option<&'static Format> {
    let ext = ext.to_ascii_lowercase();
    FORMATS.iter().find(|f| f.extensions.contains(&ext.as_str()))
}
