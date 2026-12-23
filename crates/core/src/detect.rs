//! Tipo real de un archivo: manda el contenido y la extensión solo desempata.

use crate::{Error, Result, formats::{self, Format}};
use std::{fs::File, io::{Read, Seek}, path::Path};

pub fn detect(path: &Path) -> Result<&'static Format> {
    let mut head = Vec::with_capacity(8192);
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or_default();
    let mut file = File::open(path)?;
    (&mut file).take(8192).read_to_end(&mut head)?;
    if head.starts_with(b"PK\x03\x04") {
        file.rewind()?;
        let family = ["zip", "docx", "xlsx", "pptx", "odt", "ods", "odp", "epub"];
        // Si está dañado, la extensión dice qué era.
        let id = inside_zip(file)
            .or_else(|| formats::by_extension(ext).map(|f| f.id).filter(|id| family.contains(id)))
            .unwrap_or("zip");
        return Ok(formats::by_id(id).expect("está en el catálogo"));
    }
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
    // Un .txt que empieza por «BM» no es una imagen BMP.
    if by_ext.is_some_and(|f| formats::is_text(f.id)) && is_text(head) {
        return if head.starts_with(b"{\\rtf") { formats::by_id("rtf") } else { by_ext };
    }
    let Some(id) = sniff(head) else {
        // Texto con extensión de binario: por ejemplo, código TypeScript en un .ts.
        return by_ext.filter(|_| !is_text(head));
    };
    // Familias que comparten firma: la extensión distingue la variante.
    let same_family: &[&str] = match id {
        "mp4" => &["mp4", "mov", "m4a", "3gp"],
        "mkv" => &["mkv", "webm"],
        "ogg" => &["ogg", "opus"],
        "wmv" => &["wmv", "wma"],
        "tiff" => &["tiff", "raw"],
        "doc" => &["doc", "xls", "ppt"],
        "mobi" => &["mobi", "azw3"],
        _ => &[],
    };
    match by_ext {
        Some(f) if same_family.contains(&f.id) => Some(f),
        _ => formats::by_id(id),
    }
}

fn is_text(head: &[u8]) -> bool {
    let utf16 = head.starts_with(&[0xFF, 0xFE]) || head.starts_with(&[0xFE, 0xFF]);
    utf16 || !(head.contains(&0) || head.starts_with(b"%PDF"))
}

/// Office, OpenDocument y EPUB son ZIP: los distingue lo que llevan dentro.
fn inside_zip(file: File) -> Option<&'static str> {
    let mut zip = zip::ZipArchive::new(file).ok()?;
    let mut mime = String::new();
    if let Ok(entry) = zip.by_name("mimetype") {
        // Si está comprimido no es un documento de estas familias.
        let _ = entry.take(100).read_to_string(&mut mime);
    }
    match mime.trim().trim_start_matches("application/") {
        "epub+zip" => return Some("epub"),
        "vnd.oasis.opendocument.text" => return Some("odt"),
        "vnd.oasis.opendocument.spreadsheet" => return Some("ods"),
        "vnd.oasis.opendocument.presentation" => return Some("odp"),
        _ => {}
    }
    let has = |name: &str| zip.index_for_name(name).is_some();
    if !has("[Content_Types].xml") {
        return Some("zip");
    }
    [("word/document.xml", "docx"), ("xl/workbook.xml", "xlsx"), ("ppt/presentation.xml", "pptx")]
        .iter()
        .find(|(name, _)| has(name))
        .map_or(Some("zip"), |(_, id)| Some(id))
}

/// Un DNG es un TIFF con la etiqueta DNGVersion en su primer directorio.
fn is_dng(head: &[u8]) -> bool {
    let little = head.starts_with(b"II*\0");
    if !little && !head.starts_with(b"MM\0*") {
        return false;
    }
    let number = |at: usize, len: usize| {
        let bytes = head.get(at..at.checked_add(len)?)?;
        let join = |n: usize, b: &u8| n << 8 | *b as usize;
        Some(if little { bytes.iter().rev().fold(0, join) } else { bytes.iter().fold(0, join) })
    };
    let Some((start, count)) = number(4, 4).and_then(|at| Some((at + 2, number(at, 2)?))) else {
        return false;
    };
    (0..count).map_while(|i| number(start + i * 12, 2)).any(|tag| tag == 0xC612)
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
    if is_dng(head) {
        return Some("raw");
    }
    if head.starts_with(&[0x0B, 0x77]) {
        return Some("ac3");
    }
    if head.starts_with(&[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1]) {
        return Some("doc");
    }
    if head.len() > 188 && head[0] == 0x47 && head[188] == 0x47 {
        return Some("ts");
    }
    if let Ok(text) = std::str::from_utf8(&head[..head.len().min(1024)]) {
        if text.contains("<svg") {
            return Some("svg");
        }
        if text.contains("<FictionBook") {
            return Some("fb2");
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
    fn el_texto_no_se_confunde_con_formatos_binarios() {
        assert_eq!(id(b"BMW es una marca", "txt"), Some("txt"));
        assert_eq!(id(b"<p>hola</p><svg></svg>", "html"), Some("html"));
        assert_eq!(id(b"{\\rtf1 hola}", "txt"), Some("rtf"));
        assert_eq!(id(b"%PDF-1.7\n", "txt"), Some("pdf"));
        assert_eq!(id(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR", "txt"), Some("png"));
    }

    #[test]
    fn office_antiguo_se_distingue_por_extension() {
        let ole = b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1\0\0";
        assert_eq!(id(ole, "xls"), Some("xls"));
        assert_eq!(id(ole, "bin"), Some("doc"));
    }

    #[test]
    fn sin_firma_usa_la_extension_y_vacio_no_es_nada() {
        assert_eq!(id(b"no se sabe\0", "MP3"), Some("mp3"));
        assert_eq!(id(b"const a = 1;", "ts"), None);
        assert_eq!(id(b"no se sabe", "xyz"), None);
        assert_eq!(id(b"", "mp4"), None);
    }
}
