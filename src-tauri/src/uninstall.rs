//! Desinstalar: borra la app y todo lo que ha guardado en el equipo.
//!
//! Una app no puede borrarse del todo mientras está abierta. Lo hace una copia del
//! propio programa, desde la carpeta temporal, cuando la ventana ya se ha cerrado.

use crate::update;
use serde::Serialize;
use std::{
    ffi::OsStr,
    fs, io,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread::sleep,
    time::Duration,
};
use tauri::{AppHandle, State};
use convertbox_core::{packages, queue::Queue};

/// Con este argumento, el programa solo borra: no abre ninguna ventana.
const FLAG: &str = "--desinstalar";
/// Identificador con el que se publica la app.
const PUBLISHED: &str = "app.convertbox.desktop";
/// El que tuvo hasta la 1.2.0. Hace falta para no perder ni dejar olvidado lo que guardó.
const OLD: &str = "app.transmuta.desktop";

#[derive(Serialize)]
pub struct Info {
    /// Lo que se recupera, con la app incluida.
    bytes: u64,
    app: PathBuf,
}

#[tauri::command(async)]
pub fn uninstall_info(app: AppHandle) -> Result<Info, String> {
    let bundle = bundle()?;
    let bytes = packages::size(&bundle) + traces(&app.config().identifier).iter().map(|p| packages::size(p)).sum::<u64>();
    Ok(Info { bytes, app: bundle })
}

#[tauri::command]
pub fn uninstall(app: AppHandle, queue: State<'_, Queue>) -> Result<(), String> {
    if queue.active() > 0 {
        return Err("Hay trabajos en marcha. Espera a que terminen o cancélalos.".into());
    }
    let bundle = bundle()?;
    launch(&bundle, &app.config().identifier).map_err(|e| format!("No se pudo empezar a desinstalar. ({e})"))?;
    app.exit(0);
    Ok(())
}

/// La carpeta `.app` desde la que se ejecuta.
fn bundle() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    if update::is_read_only(&exe) {
        return Err("ConvertBOX está abierta desde el disco del instalador. Ábrela desde Aplicaciones para desinstalarla.".into());
    }
    let bundle = exe.ancestors().find(|p| p.extension() == Some(OsStr::new("app")));
    bundle.map(Into::into).ok_or_else(|| "Solo se puede desinstalar la app instalada.".into())
}

fn launch(bundle: &Path, id: &str) -> io::Result<()> {
    let dir = system_dir(libc::_CS_DARWIN_USER_TEMP_DIR)
        .ok_or_else(|| io::Error::other("no hay carpeta temporal"))?
        .join(format!("{id}.desinstalar-{}", std::process::id()));
    fs::create_dir(&dir)?;
    let copy = dir.join("desinstalar");
    fs::copy(std::env::current_exe()?, &copy)?;
    use std::os::unix::process::CommandExt;
    Command::new(&copy)
        .args([OsStr::new(FLAG), OsStr::new(&std::process::id().to_string()), OsStr::new(id), bundle.as_os_str()])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()?;
    Ok(())
}

/// Lo primero que hace el programa. Dice si solo se había abierto para borrar.
pub fn run_if_asked() -> bool {
    let args: Vec<_> = std::env::args_os().collect();
    let [_, flag, pid, id, bundle] = &args[..] else { return false };
    if flag != FLAG {
        return false;
    }
    let (Some(pid), Some(id)) = (pid.to_str().and_then(|p| p.parse().ok()), id.to_str()) else { return true };
    erase(pid, id, Path::new(bundle));
    // Lo último, a sí mismo.
    if let Some(own) = std::env::current_exe().ok().filter(|e| e.file_name() == Some(OsStr::new("desinstalar"))) {
        let _ = fs::remove_dir_all(own.parent().unwrap_or(&own));
    }
    true
}

fn erase(pid: i32, id: &str, bundle: &Path) {
    if !is_ours(bundle, id) {
        return;
    }
    // SAFETY: la señal 0 solo pregunta si el proceso sigue vivo.
    while pid > 1 && unsafe { libc::kill(pid, 0) } == 0 {
        sleep(Duration::from_millis(200));
    }
    let quiet = |program: &str, args: &[&OsStr]| {
        let _ = Command::new(program).args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
    };
    // Permisos concedidos, «Abrir con» y preferencias: macOS los guarda aparte.
    for id in names(id) {
        quiet("/usr/bin/tccutil", &["reset".as_ref(), "All".as_ref(), id.as_ref()]);
    }
    let apps: Vec<_> = traces(id).iter().chain([&bundle.to_path_buf()]).flat_map(|p| packages::apps(p)).collect();
    for id in names(id) {
        quiet("/usr/bin/defaults", &["delete".as_ref(), id.as_ref()]);
    }
    let mut left = Vec::new();
    // Los procesos de la ventana tardan un poco en cerrarse y vuelven a escribir.
    for _ in 0..4 {
        sleep(Duration::from_secs(1));
        left = traces(id).into_iter().chain([bundle.to_path_buf()]).filter(|p| erase_one(p).is_err() && !is_empty_dir(p)).collect();
    }
    packages::unregister(&apps);
    if let Some(left) = left.last() {
        quiet("/usr/bin/open", &["-R".as_ref(), left.as_os_str()]);
    }
}

/// Solo se borra una app cuyo identificador coincide.
fn is_ours(bundle: &Path, id: &str) -> bool {
    let plain = id.split('.').count() > 2 && id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-')) && !id.contains("..");
    let info = fs::read_to_string(bundle.join("Contents/Info.plist")).unwrap_or_default();
    plain && bundle.is_absolute() && bundle.extension() == Some(OsStr::new("app")) && !bundle.is_symlink() && info.contains(&format!("<string>{id}</string>"))
}

/// No sigue enlaces: de uno, borra el enlace.
fn erase_one(path: &Path) -> io::Result<()> {
    match path.symlink_metadata() {
        Err(_) => Ok(()),
        Ok(info) if info.is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
    }
}

/// macOS crea y protege unas carpetas temporales vacías para cada app con ventana web.
/// Nadie puede borrarlas y no contienen nada: no es un fallo.
fn is_empty_dir(path: &Path) -> bool {
    fs::read_dir(path).is_ok_and(|mut d| d.next().is_none())
}

/// El identificador y, si es la app publicada, también el antiguo.
fn names(id: &str) -> Vec<&str> {
    if id == PUBLISHED { vec![id, OLD] } else { vec![id] }
}

fn library() -> Option<PathBuf> {
    std::env::home_dir().filter(|h| h.is_absolute() && h.parent().is_some()).map(|h| h.join("Library"))
}

/// Pasa a la carpeta nueva los motores, los modelos, los ajustes y el historial de
/// una versión con el nombre antiguo. Hay que llamarlo antes de abrir ningún archivo.
pub fn adopt_old(id: &str) {
    if let Some(library) = library().filter(|_| id == PUBLISHED) {
        let _ = adopt(&library.join("Application Support"));
    }
}

fn adopt(support: &Path) -> io::Result<()> {
    let (old, new) = (support.join(OLD), support.join(PUBLISHED));
    // Si ya hay datos nuevos, no se pisan: los antiguos se van al desinstalar.
    if new.symlink_metadata().is_ok() || !old.symlink_metadata()?.is_dir() {
        return Ok(());
    }
    fs::rename(old, new)
}

/// Todo lo que la app y su ventana guardan fuera del `.app`, si existe.
fn traces(id: &str) -> Vec<PathBuf> {
    names(id).into_iter().flat_map(traces_of).collect()
}

fn traces_of(id: &str) -> Vec<PathBuf> {
    let Some(library) = library() else { return vec![] };
    let mut all = in_library(&library, id);
    for dir in [libc::_CS_DARWIN_USER_TEMP_DIR, libc::_CS_DARWIN_USER_CACHE_DIR].into_iter().filter_map(system_dir) {
        all.extend(in_temporary(&dir, id));
    }
    all.retain(|p| p.symlink_metadata().is_ok());
    all
}

fn in_library(library: &Path, id: &str) -> Vec<PathBuf> {
    [
        "Application Support/#",
        "Caches/#",
        "WebKit/#",
        "HTTPStorages/#",
        "HTTPStorages/#.binarycookies",
        "Cookies/#.binarycookies",
        "Logs/#",
        "Preferences/#.plist",
        "Saved Application State/#.savedState",
    ]
    .iter()
    .map(|p| library.join(p.replace('#', id)))
    .collect()
}

/// En las carpetas temporales, lo que lleva el identificador al final o es suyo.
fn in_temporary(dir: &Path, id: &str) -> Vec<PathBuf> {
    let window = format!("+{id}");
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            name == id || name.starts_with("com.apple.WebKit.") && name.ends_with(&window) || id == OLD && is_old_temporary(&name)
        })
        .map(|e| e.path())
        .collect()
}

/// Temporales de las versiones anteriores a la 1.2.0.
fn is_old_temporary(name: &str) -> bool {
    ["transmuta-office-", "transmuta-pdf-", "transmuta-editar-", "transmuta-descargas-"].iter().any(|p| name.starts_with(p))
}

/// Carpeta temporal propia de esta ejecución, para que no quede nada al cerrar.
/// Hay que llamarlo antes de crear ningún hilo.
pub fn own_temporary(id: &str) -> Option<PathBuf> {
    let base = system_dir(libc::_CS_DARWIN_USER_TEMP_DIR)?;
    let dir = base.join(id).join(format!("trabajo-{}", std::process::id()));
    fs::create_dir_all(&dir).ok()?;
    // SAFETY: aún no hay más hilos que puedan leer el entorno.
    unsafe { std::env::set_var("TMPDIR", &dir) };
    let published = id == PUBLISHED;
    let mine = base.join(id);
    std::thread::spawn(move || {
        // Restos de una ejecución que se cerró de golpe.
        for entry in fs::read_dir(&mine).into_iter().flatten().flatten() {
            let pid = entry.file_name().to_str().and_then(|n| n.strip_prefix("trabajo-")?.parse::<i32>().ok());
            // SAFETY: la señal 0 solo pregunta si el proceso sigue vivo.
            if pid.is_some_and(|p| p > 1 && unsafe { libc::kill(p, 0) } != 0) {
                let _ = erase_one(&entry.path());
            }
        }
        // Preferencias y cachés con el nombre antiguo: ya no las usa nadie.
        for path in published.then(|| traces_of(OLD)).into_iter().flatten().filter(|p| !p.parent().is_some_and(|d| d.ends_with("Application Support"))) {
            if !is_old_temporary(&path.file_name().unwrap_or_default().to_string_lossy()) {
                let _ = erase_one(&path);
            }
        }
        for entry in fs::read_dir(&base).into_iter().flatten().flatten().filter(|_| published) {
            let age = entry.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
            if is_old_temporary(&entry.file_name().to_string_lossy()) && age > Some(Duration::from_secs(86_400)) {
                let _ = erase_one(&entry.path());
            }
        }
    });
    Some(dir)
}

/// Carpeta temporal o de caché que macOS asigna al usuario, al margen de `TMPDIR`.
fn system_dir(name: libc::c_int) -> Option<PathBuf> {
    let mut buffer = vec![0u8; 1024];
    // SAFETY: escribe como mucho lo que mide la memoria que recibe.
    let size = unsafe { libc::confstr(name, buffer.as_mut_ptr().cast(), buffer.len()) };
    buffer.truncate(size.checked_sub(1)?);
    use std::os::unix::ffi::OsStringExt;
    let dir = PathBuf::from(std::ffi::OsString::from_vec(buffer));
    dir.starts_with("/var/folders").then_some(dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn solo_toca_lo_de_esta_app() {
        let id = "app.ejemplo.prueba";
        let dir = tempfile::tempdir().unwrap();
        for name in [id, "com.apple.WebKit.GPU+app.ejemplo.prueba", "app.ejemplo.prueba2", "com.apple.WebKit.GPU+app.otra", "transmuta-office-x"] {
            fs::create_dir(dir.path().join(name)).unwrap();
        }
        let mut found: Vec<_> = in_temporary(dir.path(), id).iter().map(|p| p.file_name().unwrap().to_str().unwrap().to_string()).collect();
        found.sort();
        assert_eq!(found, [id, "com.apple.WebKit.GPU+app.ejemplo.prueba"]);
        assert_eq!(in_temporary(dir.path(), OLD).len(), 1);
        assert!(in_temporary(dir.path(), PUBLISHED).is_empty());
        assert_eq!((names(id), names(PUBLISHED)), (vec![id], vec![PUBLISHED, OLD]));
        let library = Path::new("/Users/x/Library");
        assert!(in_library(library, id).iter().all(|p| p.starts_with(library) && p.file_name().unwrap().to_str().unwrap().starts_with(id)));
    }

    #[test]
    fn recoge_los_datos_del_nombre_antiguo_sin_pisar_los_nuevos() {
        let dir = tempfile::tempdir().unwrap();
        let (old, new) = (dir.path().join(OLD), dir.path().join(PUBLISHED));
        assert!(adopt(dir.path()).is_err() && !new.exists());
        fs::create_dir_all(old.join("motores")).unwrap();
        fs::write(old.join("ajustes.json"), "antiguo").unwrap();
        adopt(dir.path()).unwrap();
        assert!(!old.exists() && new.join("motores").is_dir());
        fs::create_dir(&old).unwrap();
        fs::write(old.join("ajustes.json"), "otro").unwrap();
        adopt(dir.path()).unwrap();
        assert_eq!(fs::read_to_string(new.join("ajustes.json")).unwrap(), "antiguo");
        assert!(old.join("ajustes.json").exists());
    }

    #[test]
    fn no_borra_una_app_ajena() {
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path().join("Otra.app");
        fs::create_dir_all(app.join("Contents")).unwrap();
        fs::write(app.join("Contents/Info.plist"), "<string>app.otra.cosa</string>").unwrap();
        assert!(is_ours(&app, "app.otra.cosa"));
        assert!(!is_ours(&app, PUBLISHED));
        assert!(!is_ours(&app, "app") && !is_ours(&app, "../../x") && !is_ours(dir.path(), "app.otra.cosa"));
        #[cfg(unix)]
        {
            let link = dir.path().join("Enlace.app");
            std::os::unix::fs::symlink(&app, &link).unwrap();
            assert!(!is_ours(&link, "app.otra.cosa"));
        }
    }

    #[test]
    fn la_carpeta_temporal_es_la_del_sistema() {
        assert!(system_dir(libc::_CS_DARWIN_USER_TEMP_DIR).unwrap().is_dir());
    }
}
