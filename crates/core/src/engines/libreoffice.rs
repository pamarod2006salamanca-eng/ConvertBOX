//! Documentos de oficina.

use super::{Engine, PART, Task, fonts, other_pairs};
use crate::{Error, JobContext, Result, graph::Conversion, locate, output, runner, text};
use async_trait::async_trait;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Mutex, Once},
    time::Duration,
};
use tempfile::TempDir;

/// Dos procesos no pueden compartir perfil, y crear uno cuesta casi un segundo:
/// los que quedan libres se reutilizan si tienen los mismos ajustes.
#[derive(Default)]
pub struct LibreOffice {
    idle: Mutex<Vec<(String, TempDir)>>,
}

const MAX_IDLE: usize = 8;
const PROFILE: &str = "transmuta-office-";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Locale {
    /// El del equipo: lo que verá una persona.
    System,
    /// Punto decimal: lo que leerá otro programa.
    Neutral,
}

const NAME: &str = "LibreOffice";

#[async_trait]
impl Engine for LibreOffice {
    fn package(&self) -> Option<&'static str> {
        Some("libreoffice")
    }

    fn available(&self) -> bool {
        locate::find("libreoffice", "soffice").is_some()
    }

    fn conversions(&self) -> Vec<Conversion> {
        [
            other_pairs(&["docx", "doc", "odt", "rtf", "txt"], &["pdf", "docx", "odt", "rtf"], 20),
            other_pairs(&["xlsx", "xls", "ods", "csv"], &["xlsx", "ods", "csv", "pdf", "html"], 20),
            other_pairs(&["pptx", "ppt", "odp"], &["pptx", "odp", "pdf"], 20),
        ]
        .concat()
    }

    fn weight(&self, _: &str) -> usize {
        2
    }

    async fn run(&self, task: &Task<'_>, ctx: &JobContext) -> Result<Vec<PathBuf>> {
        let program = locate::require("libreoffice", "soffice")?;
        let input = task.work_dir.join(format!("in.{}", task.from));
        let mut cmd = runner::command(&program);
        match task.from {
            "csv" => {
                let content = text::read(task.input)?;
                cmd.arg(csv_filter(&content));
                fs::write(&input, content)?;
            }
            "txt" => {
                fs::write(&input, text::read(task.input)?)?;
                cmd.arg("--infilter=Text (encoded):UTF8,LF,,,");
            }
            _ => output::stage(task.input, task.work_dir, &format!("in.{}", task.from))?,
        }

        let locale = if task.to == "csv" { Locale::Neutral } else { Locale::System };
        let settings = settings(locale, &fonts::missing(task.input, task.from));
        let profile = self.profile(&settings)?;
        let out = task.work_dir.join("out");
        cmd.args(["--headless", "--norestore", "--nologo", "--nodefault"])
            .arg(format!("-env:UserInstallation={}", file_url(profile.path())))
            .args(["--convert-to", target(task.to), "--outdir"])
            .arg(&out)
            .arg(&input);
        runner::run(NAME, cmd, ctx, |_| {}).await.map_err(|e| match e {
            Error::Engine { detail, .. } if detail.contains("could not be loaded") => {
                Error::engine(NAME, "no se pudo abrir el archivo. Puede estar dañado o protegido con contraseña.")
            }
            e => e,
        })?;
        // Solo se reutiliza un perfil que ha cerrado bien.
        let mut idle = self.idle.lock().unwrap();
        idle.push((settings, profile));
        if idle.len() > MAX_IDLE {
            idle.remove(0);
        }
        drop(idle);

        let mut files: Vec<PathBuf> =
            fs::read_dir(&out).into_iter().flatten().map(|e| Ok(e?.path())).collect::<Result<_>>()?;
        if files.is_empty() {
            return Err(Error::engine(NAME, "no se generó ningún archivo"));
        }
        files.sort();
        debug_assert!(files.len() == 1 || files[0].file_name().unwrap().to_string_lossy().starts_with(PART));
        Ok(files)
    }
}

impl LibreOffice {
    fn profile(&self, settings: &str) -> Result<TempDir> {
        let mut idle = self.idle.lock().unwrap();
        if let Some(i) = idle.iter().position(|(s, _)| s == settings) {
            return Ok(idle.swap_remove(i).1);
        }
        static CLEAN: Once = Once::new();
        CLEAN.call_once(remove_old_profiles);
        let dir = tempfile::Builder::new().prefix(PROFILE).tempdir()?;
        fs::create_dir(dir.path().join("user"))?;
        fs::write(dir.path().join("user/registrymodifications.xcu"), settings)?;
        Ok(dir)
    }
}

/// Al cerrar la app, sus perfiles se quedan en la carpeta temporal. Los de más de
/// un día ya no pueden estar en uso.
fn remove_old_profiles() {
    for entry in fs::read_dir(std::env::temp_dir()).into_iter().flatten().flatten() {
        let age = entry.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
        if entry.file_name().to_string_lossy().starts_with(PROFILE) && age > Some(Duration::from_secs(86_400)) {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

/// Ajustes del perfil: sin macros ni contenido remoto, y con fuentes fiables.
fn settings(locale: Locale, fonts: &[(String, &str)]) -> String {
    let mut items = String::new();
    let mut set = |path: &str, name: &str, value: &str| {
        items += &format!(
            r#"<item oor:path="/org.openoffice.{path}"><prop oor:name="{name}" oor:op="fuse"><value>{value}</value></prop></item>"#
        );
    };
    set("Office.Common/Security/Scripting", "MacroSecurityLevel", "3");
    set("Office.Common/Security/Scripting", "DisableMacrosExecution", "true");
    set("Office.Common/Security/Scripting", "DisableActiveContent", "true");
    set("Office.Common/Security/Scripting", "BlockUntrustedRefererLinks", "true");
    set("Office.Common/Font/Substitution", "Replacement", "true");
    if locale == Locale::Neutral {
        set("Setup/L10N", "ooSetupSystemLocale", "en-US");
    }
    for (i, (missing, substitute)) in fonts.iter().enumerate() {
        let props = [("ReplaceFont", missing.as_str()), ("SubstituteFont", substitute), ("Always", "true"), ("OnScreenOnly", "false")]
            .map(|(k, v)| format!(r#"<prop oor:name="{k}"><value>{v}</value></prop>"#))
            .concat();
        items += &format!(
            r#"<item oor:path="/org.openoffice.Office.Common/Font/Substitution/FontPairs"><node oor:name="_{i}" oor:op="replace">{props}</node></item>"#
        );
    }
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><oor:items xmlns:oor="http://openoffice.org/2001/registry" xmlns:xs="http://www.w3.org/2001/XMLSchema" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">{items}</oor:items>"#
    )
}

fn target(to: &'static str) -> &'static str {
    match to {
        // Separado por comas, en UTF-8 y con todas las hojas.
        "csv" => "csv:Text - txt - csv (StarCalc):44,34,76,1,,0,false,true,false,false,false,-1",
        "html" => "html:HTML (StarCalc):EmbedImages",
        other => other,
    }
}

/// Cómo leer un CSV: separador, idioma de los números y columnas que no lo son.
fn csv_filter(content: &str) -> String {
    let delimiter = text::delimiter(content);
    let mut reader =
        csv::ReaderBuilder::new().delimiter(delimiter).has_headers(false).flexible(true).from_reader(content.as_bytes());
    // Por columna: si hay códigos, decimales con coma y decimales con punto.
    let mut columns: Vec<[bool; 3]> = Vec::new();
    for record in reader.records().flatten() {
        columns.resize(columns.len().max(record.len()), [false; 3]);
        for (column, field) in columns.iter_mut().zip(&record) {
            column[0] |= text::is_code(field);
            column[1] |= has_decimals(field, ',');
            column[2] |= has_decimals(field, '.');
        }
    }
    let any = |i: usize| columns.iter().any(|c| c[i]);
    // Sin decimales que lo aclaren, el punto y coma delata un CSV europeo.
    let comma = if any(1) == any(2) { delimiter == b';' } else { any(1) };
    // El 2 marca una columna de texto. Una con el decimal contrario también lo
    // es: leída como número, «1234,567» acabaría en 1234567.
    let as_text: Vec<String> = columns
        .iter()
        .enumerate()
        .filter(|(_, c)| c[0] || c[if comma { 2 } else { 1 }])
        .map(|(i, _)| format!("{}/2", i + 1))
        .collect();
    format!("--infilter=CSV:{delimiter},34,76,1,{},{}", as_text.join("/"), if comma { 3082 } else { 1033 })
}

/// Si `mark` separa decimales sin duda: «1,5» sí, pero «1,234» puede ser mil.
fn has_decimals(field: &str, mark: char) -> bool {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let field = field.trim().trim_start_matches(['-', '+']);
    field.split_once(mark).is_some_and(|(whole, decimals)| {
        digits(whole) && digits(decimals) && (decimals.len() != 3 || whole.len() > 3 || whole.starts_with('0'))
    })
}

fn file_url(path: &Path) -> String {
    let path = path.to_string_lossy().replace('\\', "/");
    let encoded: String = path
        .bytes()
        .map(|b| match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'/' | b'-' | b'_' | b'.' | b'~' | b':' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect();
    format!("file://{}{encoded}", if encoded.starts_with('/') { "" } else { "/" })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn el_csv_conserva_los_codigos_y_el_idioma() {
        assert_eq!(csv_filter("cp;precio\n01001;1,5\n"), "--infilter=CSV:59,34,76,1,1/2,3082");
        assert_eq!(csv_filter("a;b\n1;2.5\n"), "--infilter=CSV:59,34,76,1,,1033");
        assert_eq!(csv_filter("a,b\n1,+34600\n"), "--infilter=CSV:44,34,76,1,2/2,1033");
        assert_eq!(csv_filter("a,b\n1,\"1234,567\"\n"), "--infilter=CSV:44,34,76,1,,3082");
        assert_eq!(csv_filter("a,b\n1.5,\"2,5\"\n"), "--infilter=CSV:44,34,76,1,2/2,1033");
        assert_eq!(csv_filter("a,b\n1,\"1,234\"\n"), "--infilter=CSV:44,34,76,1,,1033");
    }

    #[test]
    fn la_url_del_perfil_se_codifica() {
        assert_eq!(file_url(Path::new("/tmp/con espacio/ñ")), "file:///tmp/con%20espacio/%C3%B1");
        assert_eq!(file_url(Path::new(r"C:\Temp\x")), "file:///C:/Temp/x");
    }
}
