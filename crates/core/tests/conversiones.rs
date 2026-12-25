//! Conversiones reales, comprobando el contenido del resultado.
//! Necesita FFmpeg e ImageMagick instalados.

use std::{fs, path::{Path, PathBuf}, process::Command, sync::OnceLock, time::Duration};
use tempfile::TempDir;
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;
use convertbox_core::{Error, JobContext, Options, Quality, convert::Converter, detect, formats, locate};

const VIDEO: &[&str] = &["mp4", "mkv", "mov", "webm", "avi", "wmv", "flv", "mpg", "ts", "3gp"];
const AUDIO: &[&str] = &["mp3", "m4a", "wav", "flac", "ogg", "opus", "aiff", "wma", "ac3"];

fn tool(package: &str, program: &str, args: &[&str]) -> String {
    let path = locate::find(package, program).unwrap_or_else(|| panic!("falta {program}"));
    let out = Command::new(path).args(args).output().unwrap();
    assert!(out.status.success(), "{program} {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn s(p: &Path) -> &str {
    p.to_str().unwrap()
}

/// Originales con nombres incómodos a propósito.
fn fixtures() -> &'static Path {
    static DIR: OnceLock<TempDir> = OnceLock::new();
    DIR.get_or_init(|| {
        let dir = tempfile::tempdir().unwrap();
        let p = |n: &str| dir.path().join(n);
        tool("ffmpeg", "ffmpeg", &[
            "-v", "error", "-f", "lavfi", "-i", "testsrc2=s=320x180:r=30:d=2", "-f", "lavfi", "-i", "sine=440:d=2",
            "-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac", "-shortest", s(&p("-vídeo ñ: 100% [1].mp4")),
        ]);
        tool("ffmpeg", "ffmpeg", &["-v", "error", "-f", "lavfi", "-i", "sine=440:d=2", s(&p("audio.wav"))]);
        tool("imagemagick", "magick", &["-size", "300x200", "gradient:red-blue", s(&p("-foto ñ 100% [1].png"))]);
        fs::write(p("dibujo.svg"), r##"<svg xmlns="http://www.w3.org/2000/svg" width="90" height="60"><circle cx="45" cy="30" r="20" fill="#e33"/></svg>"##).unwrap();
        tool("imagemagick", "magick", &["-size", "80x60", "xc:red", "xc:lime", "xc:blue", "-set", "delay", "20", s(&p("anim.gif"))]);
        dir
    })
    .path()
}

async fn convert(input: &Path, to: &str, out: &Path, options: Options) -> convertbox_core::Result<Vec<PathBuf>> {
    Converter::default().convert(input, to, out, &options, &JobContext::silent()).await
}

/// Convierte a la vez y devuelve los fallos, para verlos todos juntos.
async fn all(jobs: Vec<(PathBuf, &'static str)>, out: &Path, check: fn(&Path, &str) -> Result<(), String>) {
    let converter = std::sync::Arc::new(Converter::default());
    let mut set = JoinSet::new();
    for (input, to) in jobs {
        let (converter, out) = (converter.clone(), out.to_path_buf());
        set.spawn(async move {
            let name = format!("{} → {to}", input.file_name().unwrap().to_string_lossy());
            let result = converter.convert(&input, to, &out, &Options::default(), &JobContext::silent()).await;
            match result {
                Ok(files) => check(&files[0], to).map_err(|e| format!("{name}: {e}")),
                Err(e) => Err(format!("{name}: {e}")),
            }
        });
    }
    let failures: Vec<String> = set.join_all().await.into_iter().filter_map(Result::err).collect();
    assert!(failures.is_empty(), "{} fallos:\n{}", failures.len(), failures.join("\n"));
}

fn check_media(file: &Path, to: &str) -> Result<(), String> {
    let found = detect::detect(file).map_err(|e| e.to_string())?.id;
    if found != to {
        return Err(format!("se detecta como {found}"));
    }
    let info = tool("ffmpeg", "ffprobe", &["-v", "error", "-show_entries", "stream=codec_type:format=duration", "-of", "csv=p=0", s(file)]);
    let duration: f64 = info.lines().last().and_then(|l| l.trim_end_matches(',').parse().ok()).unwrap_or(0.0);
    let wants_video = VIDEO.contains(&to);
    if info.contains("video") != wants_video || !info.contains("audio") {
        return Err(format!("pistas incorrectas: {info}"));
    }
    if !(1.8..2.5).contains(&duration) {
        return Err(format!("dura {duration} s"));
    }
    // Decodificar entero descubre archivos corruptos que «parecen» válidos.
    tool("ffmpeg", "ffmpeg", &["-v", "error", "-xerror", "-i", s(file), "-f", "null", "-"]);
    Ok(())
}

fn check_image(file: &Path, to: &str) -> Result<(), String> {
    let found = detect::detect(file).map_err(|e| e.to_string())?.id;
    if found != to {
        return Err(format!("se detecta como {found}"));
    }
    // %W×%H es el lienzo: en un GIF optimizado el fotograma puede ser menor.
    let size = tool("imagemagick", "magick", &["identify", "-format", "%Wx%H ", s(file)]);
    let (w, h) = size.split_whitespace().next().and_then(|x| x.split_once('x')).ok_or("sin tamaño")?;
    let ratio = w.parse::<f64>().unwrap() / h.parse::<f64>().unwrap();
    if (ratio - 1.5).abs() > 0.02 { Err(format!("proporción {size}")) } else { Ok(()) }
}

#[tokio::test(flavor = "multi_thread")]
async fn video_a_todo() {
    let (src, out) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let original = fixtures().join("-vídeo ñ: 100% [1].mp4");
    all(VIDEO.iter().map(|to| (original.clone(), *to)).collect(), src.path(), check_media).await;
    // Cada contenedor recién creado sirve de origen para los demás.
    let made: Vec<PathBuf> = fs::read_dir(src.path()).unwrap().map(|e| e.unwrap().path()).collect();
    assert_eq!(made.len(), VIDEO.len());
    let jobs = made.iter().flat_map(|f| ["mp4", "mkv", "webm", "mp3", "flac"].map(|to| (f.clone(), to))).collect();
    all(jobs, out.path(), check_media).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn audio_a_todo() {
    let (src, out) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    all(AUDIO.iter().map(|to| (fixtures().join("audio.wav"), *to)).collect(), src.path(), check_media).await;
    let made: Vec<PathBuf> = fs::read_dir(src.path()).unwrap().map(|e| e.unwrap().path()).collect();
    let jobs = made.iter().flat_map(|f| AUDIO.iter().map(|to| (f.clone(), *to))).collect();
    all(jobs, out.path(), check_media).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn imagen_a_todo() {
    let (src, out) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let writable = ["jpg", "png", "webp", "avif", "heic", "gif", "tiff", "bmp", "ico"];
    let mut first: Vec<_> = writable.map(|to| (fixtures().join("-foto ñ 100% [1].png"), to)).to_vec();
    first.extend(writable.map(|to| (fixtures().join("dibujo.svg"), to)));
    all(first, src.path(), check_image).await;
    let psd = src.path().join("capas.psd");
    tool("imagemagick", "magick", &[s(&fixtures().join("dibujo.svg")), s(&psd)]);
    let made: Vec<PathBuf> = fs::read_dir(src.path()).unwrap().map(|e| e.unwrap().path()).collect();
    let mut jobs = vec![];
    for file in &made {
        let from = detect::detect(file).unwrap();
        for target in Converter::default().targets(from) {
            if target.format.category == formats::Category::Image {
                jobs.push((file.clone(), target.format.id));
            }
        }
    }
    assert!(jobs.len() > 100, "solo {} pares", jobs.len());
    all(jobs, out.path(), check_image).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn gif_animado_ida_y_vuelta() {
    let out = tempfile::tempdir().unwrap();
    let gif = fixtures().join("anim.gif");
    let frames = |f: &Path| tool("imagemagick", "magick", &["identify", "-format", "%n ", s(f)]).split(' ').next().unwrap().to_string();
    let webp = convert(&gif, "webp", out.path(), Options::default()).await.unwrap();
    assert_eq!(frames(&webp[0]), "3", "el WebP pierde la animación");
    let png = convert(&gif, "png", out.path(), Options::default()).await.unwrap();
    assert_eq!((png.len(), frames(&png[0]).as_str()), (1, "1"));
    let mp4 = convert(&gif, "mp4", out.path(), Options::default()).await.unwrap();
    let back = convert(&mp4[0], "gif", out.path(), Options::default()).await.unwrap();
    assert!(frames(&back[0]).parse::<u32>().unwrap() > 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn foto_conserva_giro_perfil_y_fecha() {
    let dir = tempfile::tempdir().unwrap();
    let photo = dir.path().join("iphone.jpg");
    let profile = "/System/Library/ColorSync/Profiles/Display P3.icc";
    if !Path::new(profile).exists() {
        return;
    }
    tool("imagemagick", "magick", &["-size", "300x200", "gradient:red-blue", "-profile", "/System/Library/ColorSync/Profiles/sRGB Profile.icc", "-profile", profile, s(&photo)]);
    add_exif_orientation(&photo);
    let read = |f: &Path| tool("imagemagick", "magick", &["identify", "-format", "%wx%h|%[EXIF:Orientation]|%[EXIF:Make]|%[profile:icc]", s(f)]);
    assert_eq!(read(&photo), "300x200|6|Prueba|Display P3");
    for to in ["jpg", "png", "webp"] {
        let r = read(&convert(&photo, to, dir.path(), Options::default()).await.unwrap()[0]);
        assert!(r.starts_with("200x300|") && !r.contains("|6|"), "{to}: giro mal aplicado: {r}");
        assert!(r.contains("Prueba") && r.ends_with("Display P3"), "{to}: datos perdidos: {r}");
    }
}

/// Bloque EXIF mínimo: Orientation = 6 (girar 90°) y Make = "Prueba".
fn add_exif_orientation(photo: &Path) {
    let mut tiff = b"II*\0\x08\0\0\0\x02\0".to_vec();
    tiff.extend(b"\x0f\x01\x02\0\x07\0\0\0\x26\0\0\0");
    tiff.extend(b"\x12\x01\x03\0\x01\0\0\0\x06\0\0\0");
    tiff.extend(b"\0\0\0\0Prueba\0");
    let jpg = fs::read(photo).unwrap();
    let mut out = vec![0xFF, 0xD8, 0xFF, 0xE1];
    out.extend(((tiff.len() + 8) as u16).to_be_bytes());
    out.extend(b"Exif\0\0");
    out.extend(tiff);
    out.extend(&jpg[2..]);
    fs::write(photo, out).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn redimensiona_sin_agrandar() {
    let out = tempfile::tempdir().unwrap();
    let video = fixtures().join("-vídeo ñ: 100% [1].mp4");
    for (side, expected) in [(160, "160,90"), (4000, "320,180")] {
        let o = Options { max_side: Some(side), quality: Quality::Best, ..Default::default() };
        let f = convert(&video, "mp4", out.path(), o).await.unwrap();
        let size = tool("ffmpeg", "ffprobe", &["-v", "error", "-select_streams", "v", "-show_entries", "stream=width,height", "-of", "csv=p=0", s(&f[0])]);
        assert_eq!(size, expected);
    }
}

fn is_clean(dir: &Path) -> bool {
    fs::read_dir(dir).unwrap().all(|e| !e.unwrap().file_name().to_string_lossy().starts_with(".convertbox"))
}

#[tokio::test(flavor = "multi_thread")]
async fn archivo_corrupto_falla_sin_dejar_restos() {
    let dir = tempfile::tempdir().unwrap();
    for (name, head, to) in [("roto.png", &b"\x89PNG\r\n\x1a\n\0\0\0\rIHDRbasura"[..], "jpg"), ("roto.mp4", b"\0\0\0\x18ftypisombasura", "mkv")] {
        let file = dir.path().join(name);
        fs::write(&file, head).unwrap();
        let e = convert(&file, to, dir.path(), Options::default()).await.unwrap_err();
        assert!(matches!(e, Error::Engine { .. }), "{name}: {e}");
        assert_eq!(fs::read(&file).unwrap(), head, "el original ha cambiado");
    }
    assert!(is_clean(dir.path()));
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn cancelar_detiene_el_programa_y_limpia() {
    let dir = tempfile::tempdir().unwrap();
    let long = dir.path().join("largo.mp4");
    tool("ffmpeg", "ffmpeg", &["-v", "error", "-f", "lavfi", "-i", "testsrc2=s=1920x1080:r=30:d=20", "-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p", s(&long)]);
    let cancel = CancellationToken::new();
    let ctx = JobContext::new(cancel.clone(), |_| {});
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(1200)).await;
        cancel.cancel();
    });
    let started = std::time::Instant::now();
    let o = Options { quality: Quality::Best, ..Default::default() };
    let e = Converter::default().convert(&long, "webm", dir.path(), &o, &ctx).await.unwrap_err();
    assert!(matches!(e, Error::Cancelled), "{e}");
    assert!(started.elapsed() < Duration::from_secs(3));
    assert!(is_clean(dir.path()));
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[cfg(unix)]
#[tokio::test]
async fn carpeta_sin_permiso_da_un_error_claro() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o555)).unwrap();
    let e = convert(&fixtures().join("audio.wav"), "mp3", dir.path(), Options::default()).await.unwrap_err();
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o755)).unwrap();
    assert!(matches!(e, Error::Io(_)), "{e}");
}

/// Los DivX y los MPG no dicen cuándo se ve cada fotograma.
#[tokio::test(flavor = "multi_thread")]
async fn copiar_fotogramas_b_a_mkv() {
    let (dir, out) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    for (name, codec) in [("a.avi", "mpeg4"), ("b.mpg", "mpeg2video")] {
        let file = dir.path().join(name);
        tool("ffmpeg", "ffmpeg", &["-v", "error", "-f", "lavfi", "-i", "testsrc2=s=320x180:r=25:d=3", "-f", "lavfi", "-i", "sine=d=3", "-c:v", codec, "-bf", "2", s(&file)]);
        let made = convert(&file, "mkv", out.path(), Options::default()).await.unwrap_or_else(|e| panic!("{name}: {e}")).remove(0);
        assert_eq!(tool("ffmpeg", "ffprobe", &["-v", "error", "-count_frames", "-select_streams", "v", "-show_entries", "stream=codec_name,nb_read_frames", "-of", "csv=p=0", s(&made)]), format!("{codec},75"));
    }
}
