//! Fuentes que pide un documento de oficina y que faltan en el equipo.
//!
//! LibreOffice cambia una fuente desconocida por otra que separa los miles al
//! dibujar («113 066») y estropea los números al copiarlos del PDF. Aquí se
//! elige un reemplazo de aspecto parecido y sin ese problema.

use crate::locate;
use std::{collections::HashSet, fs::File, io::Read, path::Path, sync::LazyLock};

/// Dónde se nombran las fuentes en cada familia de documentos.
const MARKS: &[&str] = &[
    "<w:font w:name=\"",
    " w:ascii=\"",
    " w:hAnsi=\"",
    "<a:latin typeface=\"",
    "<name val=\"",
    "<rFont val=\"",
    "svg:font-family=\"",
    "fo:font-family=\"",
];
const MAX_PART: u64 = 32 << 20;

static INSTALLED: LazyLock<HashSet<String>> = LazyLock::new(|| {
    let mut fonts = fontdb::Database::new();
    fonts.load_system_fonts();
    if let Some(program) = locate::find("libreoffice", "soffice").and_then(|p| p.canonicalize().ok()) {
        for folder in ["../Resources/fonts/truetype", "../share/fonts/truetype"] {
            fonts.load_fonts_dir(program.parent().unwrap_or(&program).join(folder));
        }
    }
    fonts.faces().flat_map(|f| f.families.iter().map(|(name, _)| name.to_lowercase())).collect()
});

/// Pares «fuente que falta» y «reemplazo», siempre en el mismo orden.
pub fn missing(document: &Path, format: &str) -> Vec<(String, &'static str)> {
    if !matches!(format, "docx" | "xlsx" | "pptx" | "odt" | "ods" | "odp") {
        return vec![];
    }
    let mut names: Vec<String> =
        requested(document).into_iter().filter(|name| !INSTALLED.contains(&name.to_lowercase())).collect();
    names.sort();
    names.into_iter().map(|name| (name.clone(), substitute(&name))).collect()
}

fn requested(document: &Path) -> HashSet<String> {
    let mut names = HashSet::new();
    let Some(mut zip) = File::open(document).ok().and_then(|f| zip::ZipArchive::new(f).ok()) else { return names };
    for i in 0..zip.len() {
        let Ok(part) = zip.by_index(i) else { continue };
        let name = part.name().map(|n| n.to_lowercase()).unwrap_or_default();
        let relevant =
            name.ends_with(".xml") && ["font", "theme", "styles", "slide", "content"].iter().any(|w| name.contains(w));
        let mut xml = Vec::new();
        if relevant && part.take(MAX_PART).read_to_end(&mut xml).is_ok() {
            names.extend(named(&String::from_utf8_lossy(&xml)));
        }
    }
    names
}

fn named(xml: &str) -> HashSet<String> {
    let mut names = HashSet::new();
    for mark in MARKS {
        for after in xml.split(mark).skip(1) {
            let name = after.split('"').next().unwrap_or_default().replace("&apos;", "").replace("&#39;", "");
            let name = name.trim_matches('\'').trim();
            // «+mn-lt» es una referencia al tema, no una fuente.
            if !name.is_empty() && !name.starts_with('+') && name.len() < 100 && !name.contains(['<', '&']) {
                names.insert(name.to_string());
            }
        }
    }
    names
}

fn substitute(name: &str) -> &'static str {
    let name = name.to_lowercase();
    let is = |words: &[&str]| words.iter().any(|w| name.contains(w));
    if is(&["mono", "courier", "consol", "code", "typewriter"]) {
        "Liberation Mono"
    } else if is(&["cambria", "constantia"]) {
        "Caladea"
    } else if is(&["aptos", "calibri", "candara", "corbel", "segoe"]) {
        "Carlito"
    } else if is(&["symbol", "wingding", "webding", "dingbat"]) {
        "OpenSymbol"
    } else if !is(&["sans"]) && is(&["times", "serif", "roman", "garamond", "antiqua", "palatino", "georgia", "bookman", "century school", "minion", "baskerville", "caslon", "libertine"]) {
        "Liberation Serif"
    } else {
        "Liberation Sans"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encuentra_las_fuentes_con_nombre() {
        let xml = r#"<a:latin typeface="Aptos Display"/><a:latin typeface="+mn-lt"/><a:font script="Jpan" typeface="Yu"/>
            <style:font-face svg:font-family="&apos;Open Sans&apos;"/><w:rFonts w:ascii="Consolas" w:hAnsi="Consolas"/>"#;
        let mut names: Vec<_> = named(xml).into_iter().collect();
        names.sort();
        assert_eq!(names, ["Aptos Display", "Consolas", "Open Sans"]);
    }

    #[test]
    fn el_reemplazo_se_parece() {
        for (name, expected) in [
            ("Aptos", "Carlito"),
            ("PT Serif", "Liberation Serif"),
            ("Microsoft Sans Serif", "Liberation Sans"),
            ("Montserrat", "Liberation Sans"),
            ("JetBrains Mono", "Liberation Mono"),
            ("Wingdings 2", "OpenSymbol"),
        ] {
            assert_eq!(substitute(name), expected, "{name}");
        }
    }
}
