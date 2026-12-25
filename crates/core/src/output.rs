//! Resultados: se preparan en una carpeta temporal del mismo disco y solo al
//! terminar bien pasan a su sitio, sin pisar nunca un archivo existente.

use crate::Result;
use std::{fs, io, path::{Path, PathBuf}, sync::Mutex};
use tempfile::TempDir;

/// Carpetas de trabajo abiertas junto a los resultados.
static OPEN: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

pub fn work_dir(destination: &Path) -> Result<TempDir> {
    let dir = tempfile::Builder::new().prefix(".convertbox-").tempdir_in(destination)?;
    let mut open = OPEN.lock().unwrap();
    open.retain(|d| d.exists());
    open.push(dir.path().into());
    Ok(dir)
}

/// Al cerrar la app con trabajos a medias, sus carpetas no se borran solas.
pub fn clean_up() {
    for dir in OPEN.lock().unwrap().drain(..) {
        let _ = fs::remove_dir_all(dir);
    }
}

/// Mueve `file` a `dir/stem.ext`, o a `stem (1).ext`… si ya existe. Una carpeta
/// se mueve igual, sin extensión.
pub fn place(file: &Path, dir: &Path, stem: &str, ext: &str) -> Result<PathBuf> {
    let is_dir = file.is_dir();
    let ext = if is_dir { String::new() } else { format!(".{ext}") };
    for n in 0.. {
        let name = if n == 0 { format!("{stem}{ext}") } else { format!("{stem} ({n}){ext}") };
        let target = dir.join(name);
        // Crear el hueco en exclusiva evita carreras entre trabajos simultáneos.
        let reserved = if is_dir {
            fs::create_dir(&target)
        } else {
            fs::OpenOptions::new().write(true).create_new(true).open(&target).map(drop)
        };
        match reserved {
            Ok(_) => {
                // Windows no renombra sobre una carpeta, ni siquiera vacía.
                #[cfg(windows)]
                if is_dir {
                    fs::remove_dir(&target)?;
                }
                if let Err(e) = fs::rename(file, &target) {
                    let _ = if is_dir { fs::remove_dir(&target) } else { fs::remove_file(&target) };
                    return Err(e.into());
                }
                return Ok(target);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.into()),
        }
    }
    unreachable!()
}

/// Como `place`, pero varios archivos comparten el nombre: un vídeo y sus
/// subtítulos. Cada uno trae su extensión.
pub fn place_together(files: &[(PathBuf, String)], dir: &Path, stem: &str) -> Result<Vec<PathBuf>> {
    let stem = (0..)
        .map(|n| if n == 0 { stem.to_string() } else { format!("{stem} ({n})") })
        .find(|stem| files.iter().all(|(_, ext)| !dir.join(format!("{stem}.{ext}")).exists()))
        .expect("siempre queda un número libre");
    files.iter().map(|(file, ext)| place(file, dir, &stem, ext)).collect()
}

/// Convierte un título cualquiera en un nombre de archivo válido en macOS y Windows.
pub fn file_name(title: &str) -> String {
    let clean: String = title
        .chars()
        .map(|c| match c {
            '"' => '\'',
            '/' | '\\' | ':' | '|' => '-',
            '*' | '?' | '<' | '>' => ' ',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect();
    let mut name = String::new();
    for word in clean.split_whitespace() {
        // El sistema admite 255 bytes; se deja sitio para la extensión y el número.
        if name.len() + word.len() > 180 {
            if name.is_empty() {
                name.extend(word.chars().take(45));
            }
            break;
        }
        if !name.is_empty() {
            name.push(' ');
        }
        name += word;
    }
    // Un punto delante lo ocultaría, y Windows no admite puntos al final.
    let name = name.trim_matches(['.', ' ']);
    let reserved = ["con", "prn", "aux", "nul"].contains(&name.to_lowercase().as_str());
    if name.is_empty() { "video".into() } else if reserved { format!("{name}_") } else { name.into() }
}

/// Pone la entrada en `dir` con un nombre inofensivo, para programas que
/// interpretan caracteres como `%`, `[` o `:` en las rutas.
pub fn stage(input: &Path, dir: &Path, name: &str) -> Result<()> {
    let staged = dir.join(name);
    if fs::hard_link(input, &staged).is_err() {
        fs::copy(input, &staged)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nunca_pisa_un_archivo_existente() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("foto.jpg"), "original").unwrap();
        for expected in ["foto (1).jpg", "foto (2).jpg"] {
            let new = dir.path().join("nuevo");
            fs::write(&new, "nuevo").unwrap();
            let placed = place(&new, dir.path(), "foto", "jpg").unwrap();
            assert_eq!(placed.file_name().unwrap(), expected);
        }
        assert_eq!(fs::read_to_string(dir.path().join("foto.jpg")).unwrap(), "original");
        for expected in ["cosas", "cosas (1)"] {
            let new = dir.path().join("nueva");
            fs::create_dir(&new).unwrap();
            fs::write(new.join("a"), "a").unwrap();
            let placed = place(&new, dir.path(), "cosas", "").unwrap();
            assert_eq!(placed.file_name().unwrap(), expected);
            assert!(placed.join("a").is_file());
        }
    }

    #[test]
    fn un_titulo_se_vuelve_nombre_valido() {
        assert_eq!(file_name("¿Qué? AC/DC: \"Live\"  1|2"), "¿Qué AC-DC- 'Live' 1-2");
        assert_eq!(file_name("../../etc/passwd"), "-..-etc-passwd");
        assert_eq!(file_name("..."), "video");
        assert_eq!(file_name("CON"), "CON_");
        assert!(file_name(&"palabra ".repeat(80)).len() <= 180);
        assert!(file_name(&"語".repeat(200)).len() <= 180);
    }

    #[test]
    fn video_y_subtitulos_comparten_nombre() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("v.es.srt"), "de antes").unwrap();
        let files: Vec<_> = ["mp4", "es.srt"].map(|ext| (dir.path().join(format!("nuevo.{ext}")), ext.to_string())).into();
        files.iter().for_each(|(f, _)| fs::write(f, "x").unwrap());
        let placed = place_together(&files, dir.path(), "v").unwrap();
        assert_eq!(placed, [dir.path().join("v (1).mp4"), dir.path().join("v (1).es.srt")]);
    }
}
