//! Resultados: se preparan en una carpeta temporal del mismo disco y solo al
//! terminar bien pasan a su sitio, sin pisar nunca un archivo existente.

use crate::Result;
use std::{fs, io, path::{Path, PathBuf}};
use tempfile::TempDir;

pub fn work_dir(destination: &Path) -> Result<TempDir> {
    Ok(tempfile::Builder::new().prefix(".transmuta-").tempdir_in(destination)?)
}

/// Mueve `file` a `dir/stem.ext`, o a `stem (1).ext`… si ya existe.
pub fn place(file: &Path, dir: &Path, stem: &str, ext: &str) -> Result<PathBuf> {
    for n in 0.. {
        let name = if n == 0 { format!("{stem}.{ext}") } else { format!("{stem} ({n}).{ext}") };
        let target = dir.join(name);
        // Crear el hueco en exclusiva evita carreras entre trabajos simultáneos.
        match fs::OpenOptions::new().write(true).create_new(true).open(&target) {
            Ok(_) => {
                if let Err(e) = fs::rename(file, &target) {
                    let _ = fs::remove_file(&target);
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
    }
}
