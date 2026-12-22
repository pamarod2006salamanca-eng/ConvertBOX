//! Tipo real de un archivo: manda el contenido y la extensión solo desempata.

use crate::{Error, Result, formats::{self, Format}};
use std::{fs::File, io::Read, path::Path};

pub fn detect(path: &Path) -> Result<&'static Format> {
    let mut head = Vec::with_capacity(8192);
    File::open(path)?.take(8192).read_to_end(&mut head)?;
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or_default();
    detect_bytes(&head, ext).ok_or_else(|| {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        Error::UnknownFormat(name.into_owned())
    })
}

pub fn detect_bytes(head: &[u8], ext: &str) -> Option<&'static Format> {
    if head.is_empty() {
        return None;
    }
    let by_ext = formats::by_extension(ext);
    let Some(id) = sniff(head) else { return by_ext };
    // Familias que comparten firma: la extensión distingue la variante.
    let same_family: &[&str] = match id {
        "mp4" => &["mp4", "mov", "m4a", "3gp"],
        "mkv" => &["mkv", "webm"],
        "ogg" => &["ogg", "opus"],
        "wmv" => &["wmv", "wma"],
        "tiff" => &["tiff", "raw"],
        _ => &[],
    };
    match by_ext {
        Some(f) if same_family.contains(&f.id) => Some(f),
        _ => formats::by_id(id),
    }
}

fn sniff(head: &[u8]) -> Option<&'static str> {
    if head.len() >= 12 && &head[4..8] == b"ftyp" {
        return Some(match &head[8..12] {
            b"avif" | b"avis" => "avif",
            b"heic" | b"heix" | b"hevc" | b"heim" | b"heis" | b"mif1" | b"msf1" => "heic",
            b"qt  " => "mov",
            b"M4A " | b"M4B " => "m4a",
            b"crx " => "raw",
            b if b.starts_with(b"3g") => "3gp",
            _ => "mp4",
        });
    }
    if head.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]) {
        let webm = head.windows(4).take(64).any(|w| w == b"webm");
        return Some(if webm { "webm" } else { "mkv" });
    }
    if head.starts_with(b"OggS") {
        let opus = head.windows(8).take(64).any(|w| w == b"OpusHead");
        return Some(if opus { "opus" } else { "ogg" });
    }
    if head.starts_with(b"8BPS") {
        return Some("psd");
    }
    if head.len() >= 12 && head.starts_with(b"FORM") && (&head[8..12] == b"AIFF" || &head[8..12] == b"AIFC") {
        return Some("aiff");
    }
    if head.starts_with(&[0x0B, 0x77]) {
        return Some("ac3");
    }
    if head.len() > 188 && head[0] == 0x47 && head[188] == 0x47 {
        return Some("ts");
    }
    if let Ok(text) = std::str::from_utf8(&head[..head.len().min(1024)]) {
        if text.contains("<svg") {
            return Some("svg");
        }
    }
    let kind = infer::get(head)?;
    formats::by_extension(kind.extension()).map(|f| f.id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(head: &[u8], ext: &str) -> Option<&'static str> {
        detect_bytes(head, ext).map(|f| f.id)
    }

    #[test]
    fn el_contenido_gana_a_la_extension() {
        assert_eq!(id(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR", "jpg"), Some("png"));
        assert_eq!(id(b"\0\0\0\x18ftypheic\0\0\0\0", "jpg"), Some("heic"));
    }

    #[test]
    fn la_extension_distingue_variantes_de_la_misma_familia() {
        assert_eq!(id(b"\0\0\0\x18ftypisom\0\0\0\0", "m4a"), Some("m4a"));
        assert_eq!(id(b"\0\0\0\x18ftypisom\0\0\0\0", "txt"), Some("mp4"));
        assert_eq!(id(b"II*\0\x08\0\0\0\0\0\0\0", "nef"), Some("raw"));
    }

    #[test]
    fn sin_firma_usa_la_extension_y_vacio_no_es_nada() {
        assert_eq!(id(b"no se sabe", "MP3"), Some("mp3"));
        assert_eq!(id(b"no se sabe", "xyz"), None);
        assert_eq!(id(b"", "mp4"), None);
    }
}
