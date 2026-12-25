//! Motores que no van dentro de la app: se activan, se quitan y se renuevan.
//!
//! Siempre desde la web de cada proyecto y con la huella comprobada. Viven en la
//! carpeta de datos de la app: no piden contraseña ni aparecen en Aplicaciones.

use crate::{Error, JobContext, Result, fetch::{self, File}, locate::{self, PACKAGES, Package}, runner};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{process::Command, sync::{Mutex, RwLock, RwLockReadGuard}};

const NAME: &str = "Motores";
/// Parte del avance que se lleva la descarga. El resto es prepararlo.
pub const DOWNLOAD_SHARE: f32 = 0.9;
/// yt-dlp deja de funcionar si se queda atrás: los sitios cambian a menudo.
const RENEW_AFTER: Duration = Duration::from_secs(7 * 86_400);
const NOTE: &str = "motor.json";
/// Carpetas de paso: preparar un motor y quitarlo.
const WORK: &str = ".preparando-";
/// Donde se abre el instalador, dentro de la primera.
const DISK: &str = "disco";
const GONE: &str = ".quitado-";

struct Source {
    id: &'static str,
    version: &'static str,
    file: File<'static>,
    /// Lo que ocupa ya preparado, para avisar antes de descargarlo.
    disk: u64,
}

static SOURCES: &[Source] = &[
    Source {
        id: "ytdlp",
        // Solo si no se puede preguntar cuál es la última.
        version: "2026.12.12",
        file: File {
            name: "ytdlp.zip",
            urls: &["https://github.com/yt-dlp/yt-dlp/releases/download/2026.12.12/yt-dlp_macos.zip"],
            bytes: 55_660_414,
            sha256: "29148ce37b511c90c7df1972b0c42746b20eef22dfc307224a1364ca3b5e1991",
        },
        disk: 73_000_000,
    },
    Source {
        id: "libreoffice",
        version: "26.8.4",
        file: File {
            name: "libreoffice.dmg",
            // La primera dirección deja de existir cuando sale otra versión.
            urls: &[
                "https://download.documentfoundation.org/libreoffice/stable/26.8.4/mac/aarch64/LibreOffice_26.8.4_MacOS_aarch64.dmg",
                "https://downloadarchive.documentfoundation.org/libreoffice/old/26.8.4.1/mac/aarch64/LibreOffice_26.8.4.1_MacOS_aarch64.dmg",
            ],
            bytes: 300_784_028,
            sha256: "f12ba7fd6704a3c18b0db57aeccdb6b2e7f5dd324226450866ac2c5ceaf0c5ae",
        },
        disk: 810_000_000,
    },
    Source {
        id: "calibre",
        version: "9.21.0",
        file: File {
            name: "calibre.dmg",
            urls: &["https://github.com/kovidgoyal/calibre/releases/download/v9.21.0/calibre-9.21.0.dmg"],
            bytes: 419_078_666,
            sha256: "43e5f3991a8800ad390463b479c3162334d1ccb895ae9276fe92d2f2b715c59e",
        },
        disk: 980_000_000,
    },
    Source {
        id: "pandoc",
        version: "3.15",
        file: File {
            name: "pandoc.zip",
            urls: &["https://github.com/jgm/pandoc/releases/download/3.15/pandoc-3.15-arm64-macOS.zip"],
            bytes: 46_507_246,
            sha256: "71b87dae3a842e217588afcc2a263562eed7e97c262b15793721d7a687f17903",
        },
        disk: 206_000_000,
    },
];

/// Lo que se apunta junto a cada motor activado.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Note {
    version: String,
    /// Lo que ocupa. Contarlo cada vez sería lento: son miles de archivos.
    disk: u64,
    /// Última vez que se miró si había otra versión, en segundos.
    checked: u64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    #[serde(flatten)]
    pub package: &'static Package,
    pub path: Option<PathBuf>,
    /// Lo ha descargado la app, y por tanto lo puede quitar.
    pub own: bool,
    pub version: Option<String>,
    pub download: u64,
    /// Lo que ocupa, o lo que ocupará.
    pub disk: u64,
}

pub fn status() -> Vec<Status> {
    PACKAGES
        .iter()
        .map(|package| {
            let own = locate::own(package.id, package.program).is_some();
            let note = own.then(|| read_note(package.id)).flatten();
            let source = SOURCES.iter().find(|s| s.id == package.id);
            Status {
                package,
                path: locate::find(package.id, package.program),
                own,
                version: note.as_ref().map(|n| n.version.clone()),
                download: source.map_or(0, |s| s.file.bytes),
                disk: note.map_or(source.map_or(0, |s| s.disk), |n| n.disk),
            }
        })
        .collect()
}

fn note_file(id: &str) -> PathBuf {
    locate::activated().join(id).join(NOTE)
}

fn read_note(id: &str) -> Option<Note> {
    serde_json::from_slice(&fs::read(note_file(id)).ok()?).ok()
}

fn write_note(dir: &Path, note: &Note) -> Result<()> {
    Ok(fs::write(dir.join(NOTE), serde_json::to_vec(note).map_err(|e| Error::engine(NAME, e))?)?)
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Dos preparaciones a la vez se estorbarían y podrían llenar el disco.
static TURN: Mutex<()> = Mutex::const_new(());
/// Lo sujeta quien usa yt-dlp, para que no se cambie en marcha.
static IN_USE: RwLock<()> = RwLock::const_new(());

pub async fn in_use() -> RwLockReadGuard<'static, ()> {
    IN_USE.read().await
}

/// Descarga y prepara un motor. Hasta que no funciona no ocupa su sitio, así que
/// una interrupción nunca deja uno a medias.
pub async fn install(id: &str, ctx: &JobContext) -> Result<()> {
    let source = SOURCES.iter().find(|s| s.id == id).ok_or_else(|| Error::Invalid(format!("Motor desconocido: {id}")))?;
    let _turn = tokio::select! {
        turn = TURN.lock() => turn,
        _ = ctx.cancel.cancelled() => return Err(Error::Cancelled),
    };
    if id == "ytdlp" {
        match latest_ytdlp(ctx).await {
            Ok(Latest { version, url, bytes, sha256 }) => {
                // Con la versión en el nombre, nunca se continúa la descarga de otra.
                let name = format!("ytdlp-{version}.zip");
                let file = File { name: &name, urls: &[&url], bytes, sha256: &sha256 };
                return prepare(source, &version, &file, ctx).await;
            }
            Err(Error::Cancelled) => return Err(Error::Cancelled),
            Err(_) => {}
        }
    }
    prepare(source, source.version, &source.file, ctx).await
}

async fn prepare(source: &Source, version: &str, file: &File<'_>, ctx: &JobContext) -> Result<()> {
    let home = locate::activated();
    fs::create_dir_all(&home)?;
    let started = home.join(format!("{}.part", file.name)).metadata().map_or(0, |m| m.len());
    check_space(&home, file.bytes.saturating_sub(started) + source.disk)?;
    let downloaded = fetch::file(file, &home, ctx, |got| ctx.progress(DOWNLOAD_SHARE * got as f32 / file.bytes as f32)).await?;

    // Se prepara en el mismo disco, y si algo falla se borra solo.
    let work = tempfile::Builder::new().prefix(WORK).tempdir_in(&home)?;
    let result = unpack(source.id, &downloaded, work.path(), ctx).await;
    if !matches!(result, Err(Error::Cancelled)) {
        let _ = fs::remove_file(&downloaded);
    } else {
        // Al reintentar no hay que volver a bajarlo.
        let _ = fs::rename(&downloaded, home.join(format!("{}.part", file.name)));
    }
    let ready = result?;
    write_note(&ready, &Note { version: version.into(), disk: size(&ready), checked: now() })?;
    ctx.check()?;

    let _alone = IN_USE.write().await;
    let place = home.join(source.id);
    if place.exists() {
        fs::rename(&place, work.path().join("anterior"))?;
    }
    fs::rename(&ready, &place)?;
    ctx.progress(1.0);
    Ok(())
}

/// Deja el motor en una carpeta y comprueba que arranca.
async fn unpack(id: &str, file: &Path, work: &Path, ctx: &JobContext) -> Result<PathBuf> {
    let ready = work.join("motor");
    if file.extension().is_some_and(|e| e == "dmg") {
        let disk = Disk::open(file, &work.join(DISK), ctx).await?;
        let app = fs::read_dir(&disk.0)?.flatten().map(|e| e.path()).find(|p| p.extension().is_some_and(|e| e == "app"));
        let app = app.ok_or_else(|| Error::engine(NAME, "el instalador no contiene la aplicación."))?;
        slim_copy(&app, &ready.join(app.file_name().unwrap_or_default()), ctx).await?;
    } else {
        let mut cmd = system("ditto")?;
        cmd.args(["-x", "-k"]).arg(file).arg(work.join("zip"));
        runner::run(NAME, cmd, ctx, |_| {}).await?;
        // Pandoc viene dentro de otra carpeta; yt-dlp, suelto.
        let mut from = work.join("zip");
        let inside: Vec<_> = fs::read_dir(&from)?.flatten().map(|e| e.path()).collect();
        if let [only] = &inside[..] && only.is_dir() {
            from = only.clone();
        }
        slim_copy(&from, &ready, ctx).await?;
    }
    ctx.progress(0.96);
    let (program, version) = match id {
        "libreoffice" => ("LibreOffice.app/Contents/MacOS/soffice", "--version"),
        "calibre" => ("calibre.app/Contents/MacOS/ebook-convert", "--version"),
        "pandoc" => ("bin/pandoc", "--version"),
        _ => ("yt-dlp_macos", "--version"),
    };
    // La primera vez macOS lo revisa y tarda: mejor ahora que al convertir.
    let mut cmd = runner::command(&ready.join(program));
    if id == "libreoffice" {
        cmd.arg(format!("-env:UserInstallation=file://{}", work.join("perfil").display()).replace(' ', "%20"));
    }
    cmd.arg(version).env("CALIBRE_CONFIG_DIRECTORY", work.join("config"));
    runner::run(NAME, cmd, ctx, |_| {}).await?;
    Ok(ready)
}

/// Copia sin la parte para Mac Intel, que en Calibre ocupa casi medio giga.
async fn slim_copy(from: &Path, to: &Path, ctx: &JobContext) -> Result<()> {
    let mut cmd = system("ditto")?;
    cmd.args(["--arch", if cfg!(target_arch = "aarch64") { "arm64" } else { "x86_64" }, "--noqtn"]).arg(from).arg(to);
    runner::run(NAME, cmd, ctx, |_| {}).await
}

fn system(program: &str) -> Result<Command> {
    Ok(runner::command(&locate::system(program).ok_or_else(|| Error::EngineMissing(program.into()))?))
}

/// Un instalador abierto, sin que se vea en el Finder. Se cierra solo.
struct Disk(PathBuf);

impl Disk {
    async fn open(file: &Path, at: &Path, ctx: &JobContext) -> Result<Self> {
        fs::create_dir(at)?;
        // Desde ya, por si se cancela con el disco recién abierto.
        let disk = Self(at.into());
        let mut cmd = system("hdiutil")?;
        cmd.args(["attach", "-quiet", "-nobrowse", "-readonly", "-noautoopen", "-mountpoint"]).arg(at).arg(file);
        runner::run(NAME, cmd, ctx, |_| {}).await?;
        Ok(disk)
    }
}

impl Drop for Disk {
    fn drop(&mut self) {
        let _ = std::process::Command::new("/usr/bin/hdiutil").args(["detach", "-quiet", "-force"]).arg(&self.0).status();
    }
}

pub(crate) fn check_space(dir: &Path, needed: u64) -> Result<()> {
    // Un poco de margen, para no dejar el disco a cero.
    let needed = needed + 200_000_000;
    match free_space(dir) {
        Some(free) if free < needed => Err(Error::Invalid(format!(
            "No hay sitio en el disco: hacen falta {} y quedan {}. Libera espacio y vuelve a intentarlo.",
            giga(needed),
            giga(free)
        ))),
        _ => Ok(()),
    }
}

fn giga(bytes: u64) -> String {
    format!("{:.1} GB", bytes as f64 / 1e9).replace('.', ",")
}

/// Cuenta también lo que macOS vaciaría para hacer sitio, como hace el Finder.
#[cfg(target_os = "macos")]
fn free_space(dir: &Path) -> Option<u64> {
    use objc2_foundation::{NSArray, NSNumber, NSString, NSURL, NSURLVolumeAvailableCapacityForImportantUsageKey};
    let url = NSURL::fileURLWithPath(&NSString::from_str(dir.to_str()?));
    // SAFETY: la constante la define el sistema y no cambia.
    let key = unsafe { NSURLVolumeAvailableCapacityForImportantUsageKey };
    let values = url.resourceValuesForKeys_error(&NSArray::from_slice(&[key])).ok()?;
    let free = values.objectForKey(key)?.downcast::<NSNumber>().ok()?;
    u64::try_from(free.longLongValue()).ok().filter(|f| *f > 0)
}

#[cfg(not(target_os = "macos"))]
fn free_space(_: &Path) -> Option<u64> {
    None
}

/// Lo que ocupa una carpeta, sin seguir enlaces.
pub fn size(path: &Path) -> u64 {
    let Ok(info) = path.symlink_metadata() else { return 0 };
    if !info.is_dir() {
        return info.len();
    }
    fs::read_dir(path).into_iter().flatten().flatten().map(|e| size(&e.path())).sum()
}

/// Quita un motor activado desde la app. Los que ya estaban en el equipo no se tocan.
pub async fn remove(id: &str) -> Result<()> {
    if !SOURCES.iter().any(|s| s.id == id) {
        return Err(Error::Invalid(format!("Motor desconocido: {id}")));
    }
    clear(|name| name == id || name.starts_with(id) && name.ends_with(".part")).await
}

/// Quita todos, con sus cachés y las descargas a medias.
pub async fn remove_all() -> Result<()> {
    clear(|_| true).await?;
    if let Some(cache) = locate::activated().parent().map(|d| d.join("cache")) {
        delete(&cache)?;
    }
    Ok(())
}

async fn clear(chosen: impl Fn(&str) -> bool) -> Result<()> {
    let _turn = TURN.try_lock().map_err(|_| Error::Invalid("Hay un motor preparándose. Espera a que termine o cancélalo.".into()))?;
    let _alone = IN_USE.try_write().map_err(|_| Error::Invalid("Hay una descarga en marcha. Espera a que termine o cancélala.".into()))?;
    let home = locate::activated();
    for entry in fs::read_dir(&home).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if chosen(&name) {
            // Primero deja de estar en su sitio: si se corta, no queda un motor roto.
            let gone = home.join(format!("{GONE}{name}"));
            delete(&gone)?;
            let apps = apps(&entry.path());
            fs::rename(entry.path(), &gone)?;
            delete(&gone)?;
            unregister(&apps);
        }
    }
    Ok(())
}

/// Al abrir la app: restos de una vez que se cerró de golpe.
pub fn sweep() {
    if let Ok(_turn) = TURN.try_lock() {
        clean_up();
    }
}

/// Al cerrarla con un motor a medio preparar. Lo descargado se conserva.
pub fn clean_up() {
    for entry in fs::read_dir(locate::activated()).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with(WORK) || name.starts_with(GONE) {
            // Con el instalador abierto, la carpeta no se puede borrar.
            drop(Some(entry.path().join(DISK)).filter(|d| d.is_dir()).map(Disk));
            let _ = delete(&entry.path());
        }
    }
}

/// Las apps que hay dentro de una carpeta, incluida ella misma.
pub fn apps(path: &Path) -> Vec<PathBuf> {
    let mut found: Vec<_> = path.extension().filter(|e| *e == "app" || *e == "appex").map(|_| path.into()).into_iter().collect();
    for entry in fs::read_dir(path).into_iter().flatten().flatten() {
        if entry.file_type().is_ok_and(|t| t.is_dir()) {
            found.extend(apps(&entry.path()));
        }
    }
    found
}

/// macOS apunta para «Abrir con» las apps que encuentra, también las de los motores.
/// Se dan de baja ya borradas: antes, las vuelve a apuntar.
pub fn unregister(apps: &[PathBuf]) {
    if apps.is_empty() || !cfg!(target_os = "macos") {
        return;
    }
    // Sabe buscarlas solo, pero con Office o Libros tarda casi un minuto.
    let _ = std::process::Command::new("/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister")
        .arg("-u")
        .args(apps)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
}

/// Borra un archivo o una carpeta. De un enlace borra el enlace, no lo que señala.
fn delete(path: &Path) -> Result<()> {
    match path.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
        Ok(info) if info.is_dir() => Ok(fs::remove_dir_all(path)?),
        Ok(_) => Ok(fs::remove_file(path)?),
    }
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    size: u64,
    browser_download_url: String,
    digest: Option<String>,
}

struct Latest {
    version: String,
    url: String,
    bytes: u64,
    sha256: String,
}

/// Pregunta a GitHub cuál es la última versión, con su huella.
async fn latest_ytdlp(ctx: &JobContext) -> Result<Latest> {
    let json = fetch::text("https://api.github.com/repos/yt-dlp/yt-dlp/releases/latest", ctx).await?;
    read_release(&json).ok_or_else(|| Error::engine(NAME, "no se entiende la respuesta de GitHub"))
}

fn read_release(json: &str) -> Option<Latest> {
    let release: Release = serde_json::from_str(json).ok()?;
    let asset = release.assets.into_iter().find(|a| a.name == "yt-dlp_macos.zip")?;
    let sha256 = asset.digest?.strip_prefix("sha256:")?.to_string();
    let safe = asset.browser_download_url.starts_with("https://github.com/yt-dlp/yt-dlp/releases/download/");
    let version = release.tag_name;
    (safe && sha256.len() == 64 && version.bytes().all(|b| b.is_ascii_digit() || b == b'.'))
        .then_some(Latest { version, url: asset.browser_download_url, bytes: asset.size, sha256 })
}

/// Pone al día yt-dlp si hace una semana que no se mira. Se llama al descargar y
/// no estorba: si no puede, se sigue con el que hay.
pub async fn renew_ytdlp() {
    let Some(mut note) = read_note("ytdlp") else { return };
    if now().saturating_sub(note.checked) < RENEW_AFTER.as_secs() {
        return;
    }
    let ctx = JobContext::silent();
    let Ok(latest) = latest_ytdlp(&ctx).await else { return };
    if latest.version == note.version {
        note.checked = now();
        let _ = write_note(&locate::activated().join("ytdlp"), &note);
    } else {
        let _ = install("ytdlp", &ctx).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn solo_acepta_versiones_de_yt_dlp_de_su_proyecto() {
        let json = |url: &str, digest: &str| {
            format!(r#"{{"tag_name":"2027.01.02","assets":[{{"name":"otro","size":1,"browser_download_url":"x"}},{{"name":"yt-dlp_macos.zip","size":9,"browser_download_url":"{url}","digest":{digest}}}]}}"#)
        };
        let good = "https://github.com/yt-dlp/yt-dlp/releases/download/2027.01.02/yt-dlp_macos.zip";
        let digest = format!("\"sha256:{}\"", "a".repeat(64));
        let latest = read_release(&json(good, &digest)).unwrap();
        assert_eq!((latest.version.as_str(), latest.bytes, latest.sha256.len()), ("2027.01.02", 9, 64));
        assert!(read_release(&json("https://github.com/otro/yt-dlp/releases/download/1/yt-dlp_macos.zip", &digest)).is_none());
        // Sin huella no se puede comprobar, así que no vale.
        assert!(read_release(&json(good, "null")).is_none());
    }

    #[test]
    fn avisa_si_no_cabe() {
        let e = check_space(Path::new("/"), u64::MAX / 2).unwrap_err().to_string();
        assert!(e.contains("No hay sitio") && e.contains("GB"), "{e}");
        check_space(Path::new("/"), 1).unwrap();
    }

    #[test]
    fn al_borrar_un_enlace_no_toca_lo_que_senala() {
        let dir = tempfile::tempdir().unwrap();
        let (out, link) = (dir.path().join("ajeno"), dir.path().join("enlace"));
        fs::create_dir(&out).unwrap();
        fs::write(out.join("a.txt"), "12345").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&out, &link).unwrap();
        assert_eq!(size(&out), 5);
        delete(&link).unwrap();
        assert!(!link.exists() && out.join("a.txt").exists());
        delete(&out).unwrap();
        delete(&out).unwrap();
    }

    #[test]
    fn cada_motor_que_se_activa_tiene_descarga_segura() {
        let ids: Vec<_> = PACKAGES.iter().filter(|p| !p.included).map(|p| p.id).collect();
        assert_eq!(ids, SOURCES.iter().map(|s| s.id).collect::<Vec<_>>());
        for s in SOURCES {
            assert!(s.file.sha256.len() == 64 && s.file.urls.iter().all(|u| u.starts_with("https://")), "{}", s.id);
        }
    }
}
