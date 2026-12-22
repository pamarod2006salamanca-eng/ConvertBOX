//! Descargas por enlace con yt-dlp. Sin cuentas, sin cookies y sin saltar DRM.

use crate::{Error, JobContext, Result, locate, output, runner};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant},
};
use tokio::{process::Command, sync::Semaphore};

const NAME: &str = "yt-dlp";
/// Tope de una lista: más filas no se pueden manejar en pantalla.
const MAX_ENTRIES: usize = 500;
/// Más descargas a la vez no van más rápido, y los sitios las bloquean.
const AT_ONCE: usize = 3;
/// Las direcciones internas de los vídeos caducan a las pocas horas.
const FRESH: Duration = Duration::from_secs(3600);

/// Lo que se sabe de un enlace antes de descargar nada.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase", rename_all_fields = "camelCase")]
pub enum Preview {
    Video {
        url: String,
        title: String,
        channel: Option<String>,
        duration: Option<f64>,
        thumbnail: Option<String>,
        qualities: Vec<VideoQuality>,
        audio_size: Option<u64>,
        subtitles: Vec<Subtitle>,
        /// El enlace también apunta a una lista.
        in_list: bool,
    },
    List {
        url: String,
        title: String,
        channel: Option<String>,
        entries: Vec<Entry>,
        /// Vídeos privados o borrados que no se muestran.
        hidden: usize,
        /// La lista sigue más allá de lo que se muestra.
        truncated: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct VideoQuality {
    /// Lado menor en píxeles, que es como lo entiende yt-dlp.
    pub res: u32,
    pub label: String,
    pub size: Option<u64>,
    /// Se abre con el reproductor del sistema.
    pub compatible: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Subtitle {
    pub code: String,
    pub name: String,
    pub auto: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Entry {
    pub url: String,
    pub title: String,
    pub duration: Option<f64>,
    /// Posición en la lista, si no tiene un enlace propio.
    pub item: Option<usize>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Request {
    pub url: String,
    pub title: String,
    #[serde(default)]
    pub item: Option<usize>,
    pub format: Format,
    /// Resolución máxima; sin indicar, la mejor.
    #[serde(default)]
    pub res: Option<u32>,
    #[serde(default)]
    pub subtitle: Option<SubtitleChoice>,
    /// Subcarpeta para los vídeos de una lista.
    #[serde(default)]
    pub folder: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SubtitleChoice {
    pub code: String,
    pub auto: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    Mp4,
    M4a,
    Mp3,
    Opus,
}

pub struct Downloader {
    slots: Semaphore,
    /// Información ya leída, para no pedirla otra vez al descargar.
    known: Mutex<HashMap<String, (Instant, String)>>,
}

impl Downloader {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self { slots: Semaphore::new(AT_ONCE), known: Mutex::default() }
    }

    /// Mira qué hay en un enlace. Con `whole_list`, la lista de la que forma parte.
    pub async fn preview(&self, link: &str, whole_list: bool, ctx: &JobContext) -> Result<Preview> {
        let url = check_link(link)?;
        let mut cmd = command()?;
        cmd.args(["--dump-single-json", "--flat-playlist", "--no-warnings"])
            .args(["--playlist-items", &format!("1:{}", MAX_ENTRIES + 1)])
            .arg(if whole_list { "--yes-playlist" } else { "--no-playlist" })
            .args(["--", &url]);
        let mut json = String::new();
        run(cmd, ctx, |line| json += line).await?;
        let info: Value = serde_json::from_str(&json).map_err(|e| Error::engine(NAME, e))?;
        let preview = describe(&info, &url)?;
        if let Preview::Video { url, .. } = &preview {
            self.remember(url, json);
        }
        Ok(preview)
    }

    fn remember(&self, url: &str, json: String) {
        let mut known = self.known.lock().unwrap();
        known.retain(|_, (at, _)| at.elapsed() < FRESH);
        known.insert(url.to_string(), (Instant::now(), json));
    }

    pub async fn download(&self, request: &Request, out_dir: &Path, ctx: &JobContext) -> Result<Vec<PathBuf>> {
        let url = check_link(&request.url)?;
        let _slot = tokio::select! {
            slot = self.slots.acquire() => slot.expect("el semáforo no se cierra"),
            _ = ctx.cancel.cancelled() => return Err(Error::Cancelled),
        };
        let out_dir = match &request.folder {
            Some(folder) => out_dir.join(output::file_name(folder)),
            None => out_dir.to_path_buf(),
        };
        fs::create_dir_all(&out_dir)?;
        let work = output::work_dir(&out_dir)?;

        let mut cmd = command()?;
        cmd.args(options(request)).arg("--paths").arg(work.path());
        let known = self.known.lock().unwrap().get(&url).filter(|(at, _)| at.elapsed() < FRESH).map(|(_, f)| f.clone());
        match (known, request.item) {
            (Some(json), None) => {
                let file = work.path().join("info.json");
                fs::write(&file, json)?;
                cmd.arg("--load-info-json").arg(file);
            }
            (_, Some(item)) => {
                cmd.args(["--yes-playlist", "--playlist-items", &item.to_string(), "--", &url]);
            }
            _ => {
                cmd.args(["--no-playlist", "--", &url]);
            }
        }
        let mut progress = Progress::default();
        run(cmd, ctx, |line| {
            if let Some(p) = progress.update(line) {
                ctx.progress(p);
            }
        })
        .await?;
        ctx.check()?;

        let mut files: Vec<(PathBuf, String)> = fs::read_dir(work.path())?
            .flatten()
            .filter_map(|e| Some((e.path(), e.file_name().to_str()?.strip_prefix("video.")?.to_string())))
            .collect();
        // Primero lo descargado y después sus subtítulos.
        files.sort_by_key(|(_, ext)| ext.ends_with("srt"));
        if files.first().is_none_or(|(_, ext)| ext.ends_with("srt")) {
            return Err(Error::engine(NAME, "no se descargó ningún archivo."));
        }
        output::place_together(&files, &out_dir, &output::file_name(&request.title))
    }
}

/// Solo se admiten páginas web: ni archivos del equipo ni otros protocolos.
fn check_link(link: &str) -> Result<String> {
    let link = link.trim();
    let bad = || Error::Invalid("Eso no parece un enlace. Tiene que empezar por https:// o http://.".into());
    let with_scheme = if link.contains("://") { link.to_string() } else { format!("https://{link}") };
    let url = url::Url::parse(&with_scheme).map_err(|_| bad())?;
    let named = url.host_str().is_some_and(|h| h.contains('.') || h == "localhost");
    if !matches!(url.scheme(), "http" | "https") || !named || link.contains(char::is_whitespace) {
        return Err(bad());
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(Error::Invalid("El enlace lleva un usuario o una contraseña, y Transmuta no usa cuentas.".into()));
    }
    Ok(url.into())
}

fn command() -> Result<Command> {
    let mut cmd = runner::command(&locate::require("ytdlp", "yt-dlp")?);
    // Sin configuración ni complementos del equipo, que podrían cambiar lo que hace.
    cmd.args(["--ignore-config", "--no-plugin-dirs", "--no-cookies", "--no-cookies-from-browser"]);
    cmd.args(["--socket-timeout", "20", "--retries", "5"]);
    // Una app abierta desde el Finder no tiene estos programas en el PATH.
    let mut runtime = std::ffi::OsString::from("deno:");
    runtime.push(locate::require("deno", "deno")?);
    cmd.arg("--js-runtimes").arg(runtime);
    cmd.arg("--ffmpeg-location").arg(locate::require("ffmpeg", "ffmpeg")?);
    cmd.env("PYTHONIOENCODING", "utf-8");
    Ok(cmd)
}

async fn run(cmd: Command, ctx: &JobContext, on_line: impl FnMut(&str) + Send) -> Result<()> {
    runner::run(NAME, cmd, ctx, on_line).await.map_err(|e| match e {
        Error::Engine { detail, .. } => Error::Invalid(explain(&detail)),
        e => e,
    })
}

fn options(request: &Request) -> Vec<String> {
    let mut a: Vec<String> = Vec::new();
    let mut add = |items: &[&str]| a.extend(items.iter().map(|s| s.to_string()));
    add(&["--output", "video.%(ext)s", "--no-warnings", "--embed-metadata", "--concurrent-fragments", "4"]);
    add(&["--print", "before_dl:TOTAL %(filesize_approx)s", "--progress", "--newline", "--progress-template"]);
    add(&["download:BYTES %(info.format_id)s %(progress.downloaded_bytes)s %(progress.total_bytes,progress.total_bytes_estimate)s"]);
    let audio = |format: &'static str, source: &'static str| {
        ["--format", source, "--extract-audio", "--audio-format", format, "--audio-quality", "2", "--embed-thumbnail", "--convert-thumbnails", "jpg"]
    };
    match request.format {
        Format::Mp4 => {
            // Hasta 1080p hay H.264, que se abre en todas partes. Por encima, AV1.
            let codec = if request.res.is_some_and(|r| r <= 1080) { "h264" } else { "av01" };
            let sort = match request.res {
                Some(res) => format!("res:{res},vcodec:{codec}"),
                None => format!("res,vcodec:{codec}"),
            };
            add(&["--format", "bv*+ba[ext=m4a]/bv*+ba/b", "--format-sort", &sort]);
            add(&["--merge-output-format", "mp4", "--remux-video", "mp4"]);
            if let Some(subtitle) = &request.subtitle {
                // Sin la primera, los automáticos se borrarían tras incrustarlos.
                add(&["--write-subs"]);
                if subtitle.auto {
                    add(&["--write-auto-subs"]);
                }
                add(&["--sub-langs", &regex_escape(&subtitle.code), "--sub-format", "srt/vtt/best"]);
                add(&["--convert-subs", "srt", "--embed-subs"]);
            }
        }
        Format::M4a => add(&audio("m4a", "ba[ext=m4a]/ba/b")),
        Format::Mp3 => add(&audio("mp3", "ba/b")),
        Format::Opus => add(&audio("opus", "ba[acodec=opus]/ba/b")),
    }
    a
}

/// yt-dlp lee los idiomas como expresiones regulares.
fn regex_escape(code: &str) -> String {
    code.chars().flat_map(|c| (!c.is_alphanumeric() && c != '-').then_some('\\').into_iter().chain([c])).collect()
}

/// Une el avance de vídeo y audio, que se descargan por separado.
#[derive(Default)]
struct Progress {
    total: Option<f64>,
    /// Bytes de cada pista: recibidos y esperados.
    tracks: BTreeMap<String, (f64, f64)>,
    last: f32,
}

impl Progress {
    fn update(&mut self, line: &str) -> Option<f32> {
        let mut words = line.split_whitespace();
        match words.next()? {
            "TOTAL" => {
                self.total = words.next()?.parse().ok();
                return None;
            }
            "BYTES" => {}
            _ => return None,
        }
        let track = words.next()?.to_string();
        let got: f64 = words.next()?.parse().ok()?;
        let expected = words.next().and_then(|w| w.parse().ok()).unwrap_or(0.0);
        self.tracks.insert(track, (got, expected));
        let sum = |i: fn(&(f64, f64)) -> f64| self.tracks.values().map(i).sum::<f64>();
        let total = self.total.unwrap_or(0.0).max(sum(|t| t.1));
        if total <= 0.0 {
            return None;
        }
        // Nunca retrocede, aunque la estimación cambie. El final es de FFmpeg.
        self.last = self.last.max((sum(|t| t.0) / total).min(0.99) as f32);
        Some(self.last)
    }
}

fn describe(info: &Value, url: &str) -> Result<Preview> {
    let text = |v: &Value, key: &str| v[key].as_str().filter(|s| !s.is_empty()).map(str::to_string);
    let title = text(info, "title").unwrap_or_else(|| "Sin título".into());
    let channel = text(info, "channel").or_else(|| text(info, "uploader"));

    if let Some(all) = info["entries"].as_array() {
        let link = |e: &Value| text(e, "webpage_url").or_else(|| text(e, "url"));
        let links: std::collections::HashSet<_> = all.iter().filter_map(link).collect();
        let own_links = links.len() == all.len();
        let entries: Vec<Entry> = all
            .iter()
            .take(MAX_ENTRIES)
            .enumerate()
            .filter(|(_, e)| !e.is_null())
            .filter(|(_, e)| !matches!(e["title"].as_str(), Some("[Private video]" | "[Deleted video]")))
            .map(|(i, e)| Entry {
                url: link(e).filter(|_| own_links).unwrap_or_else(|| url.to_string()),
                title: text(e, "title").unwrap_or_else(|| format!("{title} {}", i + 1)),
                duration: e["duration"].as_f64(),
                item: (!own_links).then_some(i + 1),
            })
            .collect();
        if entries.is_empty() {
            return Err(Error::Invalid("Esa lista está vacía o es privada.".into()));
        }
        return Ok(Preview::List {
            url: url.to_string(),
            title,
            channel,
            hidden: all.len().min(MAX_ENTRIES) - entries.len(),
            truncated: all.len() > MAX_ENTRIES,
            entries,
        });
    }

    match info["live_status"].as_str() {
        Some("is_live") => return Err(Error::Invalid("Es un directo en emisión. Podrás descargarlo cuando termine.".into())),
        Some("is_upcoming") => return Err(Error::Invalid("Ese vídeo aún no se ha estrenado.".into())),
        _ => {}
    }
    let formats = info["formats"].as_array().map(Vec::as_slice).unwrap_or_default();
    let audio_size = formats
        .iter()
        .filter(|f| f["vcodec"] == "none" && f["acodec"].as_str().is_some_and(|a| a.starts_with("mp4a")))
        .filter_map(size)
        .max();
    let page = text(info, "webpage_url").and_then(|u| check_link(&u).ok()).unwrap_or_else(|| url.to_string());
    let in_list = url::Url::parse(url).is_ok_and(|u| {
        let has = |key: &str| u.query_pairs().any(|(k, _)| k == key);
        has("list") && (has("v") || u.host_str() == Some("youtu.be"))
    });
    Ok(Preview::Video {
        url: page,
        title,
        channel,
        duration: info["duration"].as_f64(),
        thumbnail: text(info, "thumbnail").filter(|t| t.starts_with("https://")),
        qualities: qualities(formats, audio_size),
        audio_size,
        subtitles: subtitles(info),
        in_list,
    })
}

fn size(format: &Value) -> Option<u64> {
    format["filesize"].as_u64().or_else(|| format["filesize_approx"].as_f64().map(|s| s as u64))
}

/// Una fila por resolución, de mayor a menor, con el tamaño de lo que se bajaría.
fn qualities(formats: &[Value], audio_size: Option<u64>) -> Vec<VideoQuality> {
    let mut by_res: BTreeMap<u32, Vec<&Value>> = BTreeMap::new();
    for format in formats.iter().filter(|f| f["vcodec"] != "none" && f["ext"] != "mhtml") {
        let sides = [&format["width"], &format["height"]].into_iter().filter_map(Value::as_u64);
        if let Some(res) = sides.min().filter(|r| *r > 0) {
            by_res.entry(res as u32).or_default().push(format);
        }
    }
    let codec = |f: &Value| f["vcodec"].as_str().unwrap_or_default().to_string();
    by_res
        .into_iter()
        .rev()
        .map(|(res, formats)| {
            let preferred: &[&str] = if res <= 1080 { &["avc", "h264"] } else { &["av01"] };
            let chosen: Vec<_> =
                formats.iter().filter(|f| preferred.iter().any(|p| codec(f).starts_with(p))).copied().collect();
            let compatible = !chosen.is_empty()
                || formats.iter().any(|f| codec(f).is_empty() || ["avc", "h264", "av01"].iter().any(|p| codec(f).starts_with(p)));
            let pool = if chosen.is_empty() { &formats } else { &chosen };
            let size = pool
                .iter()
                .filter_map(|f| Some(size(f)? + if f["acodec"] == "none" { audio_size.unwrap_or(0) } else { 0 }))
                .max();
            // YouTube llama «1080p» a un vídeo panorámico de 1920 × 800.
            let note = formats.iter().filter_map(|f| f["format_note"].as_str()).find_map(|n| {
                let digits: String = n.chars().take_while(char::is_ascii_digit).collect();
                (digits.len() >= 3 && n[digits.len()..].starts_with('p')).then_some(digits)
            });
            VideoQuality { res, label: format!("{}p", note.unwrap_or_else(|| res.to_string())), size, compatible }
        })
        .collect()
}

/// Los subtítulos del autor y, si no los hay en ese idioma, los automáticos del
/// idioma original. Las traducciones automáticas se omiten: YouTube las bloquea.
fn subtitles(info: &Value) -> Vec<Subtitle> {
    let read = |key: &str, auto: bool| {
        let tracks = info[key].as_object().cloned().unwrap_or_default();
        tracks.into_iter().map(move |(code, versions)| {
            let name = versions[0]["name"].as_str().unwrap_or(&code).to_string();
            Subtitle { name, code, auto }
        })
    };
    let mut all: Vec<Subtitle> = read("subtitles", false).filter(|s| s.code != "live_chat").collect();
    for track in read("automatic_captions", true).filter(|s| s.code.ends_with("-orig")) {
        let language = track.code.trim_end_matches("-orig");
        if !all.iter().any(|s| s.code.split('-').next() == Some(language)) {
            all.push(Subtitle { name: track.name.replace("(Original)", "").trim().to_string(), ..track });
        }
    }
    all
}

/// Traduce los fallos habituales a algo que diga qué hacer.
fn explain(detail: &str) -> String {
    let error = detail.lines().rev().find_map(|l| l.split_once("ERROR: ").map(|(_, e)| e)).unwrap_or(detail).trim();
    let has = |words: &[&str]| words.iter().any(|w| error.to_lowercase().contains(w));
    let known = if has(&["drm"]) {
        "Este vídeo tiene DRM y no se puede descargar."
    } else if has(&["not a bot"]) {
        "YouTube está limitando las descargas desde tu conexión. Espera un rato y vuelve a intentarlo."
    } else if has(&["private video", "sign in", "log in", "login", "members-only", "members only", "join this channel", "confirm your age"]) {
        "Este vídeo solo se ve con una cuenta, y Transmuta no usa las tuyas."
    } else if has(&["unsupported url", "no video formats", "no video could be found"]) {
        "No se ha encontrado ningún vídeo en ese enlace."
    } else if has(&["playlist does not exist"]) {
        "Esa lista no existe o es privada."
    } else if has(&["your country", "geo restrict", "geo-restrict"]) {
        "Este vídeo no está disponible en tu país."
    } else if has(&["unavailable", "not available", "has been removed", "404"]) && !has(&["requested format"]) {
        "Este vídeo no está disponible. Puede que lo hayan borrado."
    } else if has(&["getaddrinfo", "nodename nor servname", "failed to resolve", "network is unreachable", "timed out", "connection refused"]) {
        "No se puede conectar. Comprueba tu conexión a Internet."
    } else if has(&["429"]) {
        "El sitio ha recibido demasiadas peticiones. Espera un rato y vuelve a intentarlo."
    } else if has(&["403", "requested format", "unable to extract", "nsig", "signature", "please report this issue"]) {
        "El sitio ha cambiado y yt-dlp no lo entiende. Actualiza yt-dlp y vuelve a intentarlo."
    } else {
        return format!("No se pudo descargar: {error}");
    };
    known.into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn request(format: Format, res: Option<u32>) -> Request {
        Request { url: String::new(), title: String::new(), item: None, format, res, subtitle: None, folder: None }
    }

    #[test]
    fn solo_enlaces_web() {
        assert_eq!(check_link(" youtu.be/abc ").unwrap(), "https://youtu.be/abc");
        assert!(check_link("http://ejemplo.com/v?a=1&b=2").is_ok());
        for bad in ["", "hola", "file:///etc/passwd", "ftp://a.com/x", "--exec=ls", "javascript:alert(1)", "https://a.com/x y", "https://yo:clave@a.com"] {
            assert!(check_link(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn hasta_1080_prefiere_lo_que_se_abre_en_todas_partes() {
        assert!(options(&request(Format::Mp4, Some(1080))).contains(&"res:1080,vcodec:h264".into()));
        assert!(options(&request(Format::Mp4, Some(2160))).contains(&"res:2160,vcodec:av01".into()));
        let mut r = request(Format::Mp4, None);
        r.subtitle = Some(SubtitleChoice { code: "es.*".into(), auto: true });
        let a = options(&r);
        assert!(a.contains(&"--write-auto-subs".into()) && a.contains(&r"es\.\*".into()));
    }

    #[test]
    fn el_progreso_suma_las_pistas_y_no_retrocede() {
        let mut p = Progress::default();
        assert_eq!(p.update("TOTAL 1000"), None);
        assert_eq!(p.update("BYTES 137 450 900"), Some(0.45));
        assert_eq!(p.update("BYTES 137 900 900"), Some(0.9));
        assert_eq!(p.update("BYTES 140 50 100"), Some(0.95));
        assert_eq!(p.update("BYTES 140 10 100"), Some(0.95));
        assert_eq!(p.update("BYTES 140 100 100"), Some(0.99));
        assert_eq!(p.update("otra cosa"), None);
        assert_eq!(Progress::default().update("BYTES x 5 NA"), None);
    }

    #[test]
    fn resume_las_calidades() {
        let formats = json!([
            {"ext": "mhtml", "vcodec": "none", "width": 48, "height": 27},
            {"vcodec": "none", "acodec": "mp4a.40.2", "filesize": 10},
            {"vcodec": "avc1.64", "acodec": "none", "width": 1920, "height": 800, "filesize": 100, "format_note": "1080p"},
            {"vcodec": "vp9", "acodec": "none", "width": 1920, "height": 800, "filesize": 300, "format_note": "1080p"},
            {"vcodec": "vp9", "acodec": "none", "width": 3840, "height": 1600, "filesize_approx": 900.5, "format_note": "2160p60"},
            {"vcodec": "avc1.42", "acodec": "mp4a", "width": 360, "height": 640, "filesize": 50}
        ]);
        let q = qualities(formats.as_array().unwrap(), Some(10));
        let summary: Vec<_> = q.iter().map(|q| (q.res, q.label.as_str(), q.size, q.compatible)).collect();
        assert_eq!(summary, [(1600, "2160p", Some(910), false), (800, "1080p", Some(110), true), (360, "360p", Some(50), true)]);
    }

    #[test]
    fn subtitulos_del_autor_antes_que_automaticos() {
        let track = |name: &str| json!([{"name": name}]);
        let info = json!({
            "subtitles": {"es": track("Spanish"), "live_chat": track("x")},
            "automatic_captions": {"es-orig": track("Spanish (Original)"), "en-orig": track("English (Original)"), "fr": track("French")}
        });
        let found: Vec<_> = subtitles(&info).into_iter().map(|s| (s.code, s.name, s.auto)).collect();
        assert_eq!(found, [("es".into(), "Spanish".into(), false), ("en-orig".into(), "English".to_string(), true)]);
    }

    #[test]
    fn una_lista_omite_los_privados_y_numera_los_que_comparten_enlace() {
        let list = json!({"title": "L", "entries": [{"url": "https://a.com/1", "title": "Uno"}, {"url": "https://a.com/2", "title": "[Private video]"}]});
        let Preview::List { entries, hidden, .. } = describe(&list, "https://a.com/l").unwrap() else { panic!() };
        assert_eq!((entries.len(), hidden, entries[0].item), (1, 1, None));
        let same = json!({"title": "L", "entries": [{"webpage_url": "https://a.com/1"}, {"webpage_url": "https://a.com/1"}]});
        let Preview::List { entries, .. } = describe(&same, "https://a.com/l").unwrap() else { panic!() };
        assert_eq!((entries[1].item, entries[1].url.as_str(), entries[1].title.as_str()), (Some(2), "https://a.com/l", "L 2"));
        assert!(describe(&json!({"title": "x", "live_status": "is_live"}), "https://a.com").is_err());
    }

    #[test]
    fn los_errores_dicen_que_hacer() {
        for (raw, expected) in [
            ("WARNING: x\nERROR: [youtube] a: Private video. Sign in if you've been granted access", "cuenta"),
            ("ERROR: [youtube] a: This video is DRM protected", "DRM"),
            ("ERROR: [youtube] a: Sign in to confirm you're not a bot", "Espera"),
            ("ERROR: Unsupported URL: https://a.com", "ningún vídeo"),
            ("ERROR: [youtube] a: Requested format is not available", "Actualiza"),
            ("ERROR: unable to download video data: HTTP Error 403: Forbidden", "Actualiza"),
            ("ERROR: [youtube] a: This video is unavailable", "disponible"),
            ("ERROR: otra cosa", "otra cosa"),
        ] {
            assert!(explain(raw).contains(expected), "{raw} → {}", explain(raw));
        }
    }
}
