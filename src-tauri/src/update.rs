//! Actualizaciones de la app, desde las versiones publicadas en GitHub.
//!
//! Solo se instala lo que lleva la firma de la clave pública de `tauri.conf.json`.

use crate::Pending;
use serde::Serialize;
use std::{path::Path, sync::Mutex};
use tauri::{AppHandle, Emitter, State};
use tauri_plugin_updater::{Update, UpdaterExt};

/// La versión encontrada, a la espera de que se pulse «Actualizar».
#[derive(Default)]
pub struct Found(Mutex<Option<Update>>);

#[derive(Serialize)]
pub struct Release {
    version: String,
    notes: Option<String>,
}

#[tauri::command]
pub fn version(app: AppHandle) -> String {
    app.package_info().version.to_string()
}

#[tauri::command]
pub async fn check_update(app: AppHandle, found: State<'_, Found>) -> Result<Option<Release>, String> {
    let no_answer = |e| format!("No se pudo consultar GitHub. Comprueba la conexión. ({e})");
    let update = app.updater().map_err(no_answer)?.check().await.map_err(no_answer)?;
    let release = update.as_ref().map(|u| Release { version: u.version.clone(), notes: u.body.clone().filter(|b| !b.is_empty()) });
    *found.0.lock().unwrap() = update;
    Ok(release)
}

/// Descarga, sustituye la app y la vuelve a abrir.
#[tauri::command]
pub async fn install_update(app: AppHandle, found: State<'_, Found>, pending: State<'_, Pending>) -> Result<(), String> {
    let update = found.0.lock().unwrap().clone().ok_or("Busca antes si hay una versión nueva.")?;
    if std::env::current_exe().is_ok_and(|exe| is_read_only(&exe)) {
        return Err("ConvertBOX está abierta desde el disco del instalador. Arrástrala a Aplicaciones, ábrela desde ahí y vuelve a intentarlo.".into());
    }
    idle(&pending)?;
    let (mut done, mut last) = (0, 0);
    let bytes = update
        .download(
            |chunk, total| {
                done += chunk as u64;
                let percent = total.map_or(0, |t| done * 100 / t.max(1));
                if percent > last {
                    last = percent;
                    let _ = app.emit("update", percent);
                }
            },
            || {},
        )
        .await
        .map_err(|e| format!("No se pudo descargar la versión {}. ({e})", update.version))?;
    // Mientras se descargaba ha podido empezar algo.
    idle(&pending)?;
    update.install(bytes).map_err(|e| format!("No se pudo instalar la versión {}. ({e})", update.version))?;
    app.restart()
}

/// Al reiniciar se perdería lo que esté a medias.
fn idle(pending: &Pending) -> Result<(), String> {
    match pending.lock().unwrap().len() {
        0 => Ok(()),
        _ => Err("Hay trabajos en marcha. Actualiza cuando terminen.".into()),
    }
}

/// macOS ejecuta desde una copia de solo lectura lo que se abre sin instalar.
pub fn is_read_only(exe: &Path) -> bool {
    exe.starts_with("/Volumes") || exe.components().any(|c| c.as_os_str() == "AppTranslocation")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distingue_si_la_app_esta_instalada() {
        let read_only = |p: &str| is_read_only(Path::new(p));
        assert!(read_only("/Volumes/ConvertBOX/ConvertBOX.app/Contents/MacOS/ConvertBOX"));
        assert!(read_only("/private/var/folders/x/T/AppTranslocation/1A/d/ConvertBOX.app/Contents/MacOS/ConvertBOX"));
        assert!(!read_only("/Applications/ConvertBOX.app/Contents/MacOS/ConvertBOX"));
    }
}
