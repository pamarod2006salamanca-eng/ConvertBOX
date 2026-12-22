//! Resultados: se preparan en una carpeta temporal del mismo disco y solo al
//! terminar bien pasan a su sitio, sin pisar nunca un archivo existente.

use crate::Result;
use std::{fs, io, path::{Path, PathBuf}};
use tempfile::TempDir;

pub fn work_dir(destination: &Path) -> Result<TempDir> {
    Ok(tempfile::Builder::new().prefix(".transmuta-").tempdir_in(destination)?)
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
}
