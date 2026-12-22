//! Lectura de texto con la codificación y el separador que traiga.

use crate::Result;
use encoding_rs::{Encoding, WINDOWS_1252};
use std::{fs, path::Path};

/// Lee texto en UTF-8, UTF-16 con marca o, si no encaja, la codificación
/// clásica de Windows en Europa occidental.
pub fn read(path: &Path) -> Result<String> {
    Ok(decode(&fs::read(path)?))
}

fn decode(bytes: &[u8]) -> String {
    if let Some((encoding, bom)) = Encoding::for_bom(bytes) {
        return encoding.decode_without_bom_handling(&bytes[bom..]).0.into_owned();
    }
    match std::str::from_utf8(bytes) {
        Ok(text) => text.to_string(),
        Err(_) => WINDOWS_1252.decode(bytes).0.into_owned(),
    }
}

/// Separador que deja más columnas y siempre las mismas en las primeras líneas.
pub fn delimiter(csv_text: &str) -> u8 {
    let score = |delimiter: u8| {
        let mut reader = csv::ReaderBuilder::new()
            .delimiter(delimiter)
            .has_headers(false)
            .flexible(true)
            .from_reader(csv_text.as_bytes());
        let widths: Vec<usize> = reader.records().take(50).flatten().map(|r| r.len()).collect();
        let first = widths.first().copied().unwrap_or(0);
        let steady = widths.iter().filter(|w| **w == first).count();
        if first < 2 { 0 } else { steady * 1000 / widths.len() * 100 + first.min(99) }
    };
    // Al empatar gana el último.
    *b"|\t;,".iter().max_by_key(|d| score(**d)).unwrap()
}

/// Un código postal, un teléfono o una cuenta tienen dígitos, pero no son
/// cantidades: tratarlos como número borraría ceros o cifras.
pub fn is_code(field: &str) -> bool {
    let field = field.trim();
    let digits = field.strip_prefix(['+', '-']).unwrap_or(field);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    field.starts_with('+') || digits.len() > 15 || (digits.len() > 1 && digits.starts_with('0'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reconoce_la_codificacion() {
        assert_eq!(decode("ñ€".as_bytes()), "ñ€");
        assert_eq!(decode(b"\xEF\xBB\xBFa"), "a");
        assert_eq!(decode(b"Espa\xF1a \x80"), "España €");
        assert_eq!(decode(b"\xFF\xFEa\0\xF1\0"), "añ");
    }

    #[test]
    fn reconoce_el_separador() {
        assert_eq!(delimiter("a;b\n1,5;2,5\n"), b';');
        assert_eq!(delimiter("a,b\n\"x;y\",2\n"), b',');
        assert_eq!(delimiter("a\tb\n1\t2\n"), b'\t');
        assert_eq!(delimiter("solo\nuna\n"), b',');
    }

    #[test]
    fn los_codigos_no_son_numeros() {
        for code in ["01001", "+34600111222", "1234567890123456"] {
            assert!(is_code(code), "{code}");
        }
        for number in ["0", "10", "-5", "0.5", "0,5", "", "12a"] {
            assert!(!is_code(number), "{number}");
        }
    }
}
