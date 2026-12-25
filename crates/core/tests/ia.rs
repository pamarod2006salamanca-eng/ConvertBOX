//! Transcripciones y recortes reales. Necesita FFmpeg, ImageMagick,
//! whisper.cpp, las voces de macOS y los modelos: los de la app, o los de la
//! carpeta `CONVERTBOX_MODELOS`.
#![cfg(target_os = "macos")]

use std::{fs, path::{Path, PathBuf}, process::Command, sync::LazyLock, time::{Duration, Instant}};
use tempfile::TempDir;
use tokio_util::sync::CancellationToken;
use convertbox_core::{
    Error, JobContext,
    convert::Converter,
    locate,
    tools::ai::{Action, Ai, Backdrop, Cutout, Mode, Request, TextFormat, background::BackgroundRemover, models},
};

static CONVERTER: LazyLock<Converter> = LazyLock::new(Default::default);
static AI: LazyLock<Ai> = LazyLock::new(|| {
    let app = || PathBuf::from(std::env::var_os("HOME").unwrap()).join("Library/Application Support/app.convertbox.desktop/modelos");
    Ai::new(std::env::var_os("CONVERTBOX_MODELOS").map_or_else(app, PathBuf::from))
});
const SPEECH: &str = "Buenos días a todos. Hoy vamos a hablar de cómo convertir archivos sin perder calidad. El primer paso consiste en elegir el formato adecuado.";

fn output(package: &str, program: &str, args: &[&str]) -> Vec<u8> {
    let path = locate::find(package, program).unwrap_or_else(|| panic!("falta {program}"));
    let out = Command::new(path).args(args).output().unwrap();
    assert!(out.status.success(), "{program} {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    out.stdout
}
fn ffmpeg(args: &[&str]) {
    output("ffmpeg", "ffmpeg", &[&["-v", "error", "-y"], args].concat());
}
fn probe(entries: &str, file: &Path) -> String {
    String::from_utf8(output("ffmpeg", "ffprobe", &["-v", "error", "-show_entries", entries, "-of", "default=nw=1:nk=1", s(file)])).unwrap().trim().replace('\n', " ")
}
fn magick(args: &[&str]) -> String {
    String::from_utf8(output("imagemagick", "magick", args)).unwrap().trim().into()
}
fn s(p: &Path) -> &str {
    p.to_str().unwrap()
}
fn names(dir: &Path) -> Vec<String> {
    let mut n: Vec<_> = fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    n.sort();
    n
}
fn dirs() -> (TempDir, TempDir) {
    (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap())
}
async fn run_with(file: &Path, action: Action, out: &Path, ctx: &JobContext) -> Result<Vec<PathBuf>, Error> {
    let before = fs::read(file).unwrap();
    let result = AI.run(&CONVERTER, &Request { path: file.into(), action }, out, ctx).await;
    assert!(fs::read(file).unwrap() == before, "el original ha cambiado");
    result
}
async fn run(file: &Path, action: Action, out: &Path) -> Result<Vec<PathBuf>, Error> {
    run_with(file, action, out, &JobContext::silent()).await
}
fn transcribe(formats: &[TextFormat]) -> Action {
    Action::Transcribe { language: "auto".into(), formats: formats.into() }
}
fn subtitle(burn: bool, file: Option<PathBuf>) -> Action {
    Action::Subtitle { language: "es".into(), burn, file }
}
fn cutout(mode: Mode, format: Cutout, backdrop: Backdrop) -> Action {
    Action::Background { mode, format, backdrop }
}

/// Un vídeo azul liso con la voz a partir de `delay` segundos.
fn talk(dir: &Path, name: &str, size: &str, delay: u32) -> PathBuf {
    let voice = dir.join("voz.aiff");
    assert!(Command::new("/usr/bin/say").args(["-v", "Mónica", "-o", s(&voice), SPEECH]).status().unwrap().success());
    let file = dir.join(name);
    let (delay, color) = (format!("adelay={}:all=1,apad=pad_dur=1", delay * 1000), format!("color=blue:s={size}:r=25"));
    let video = if name.ends_with("avi") { "mpeg4" } else { "libx264" };
    let sound = if name.ends_with("avi") { "libmp3lame" } else { "aac" };
    ffmpeg(&["-i", s(&voice), "-f", "lavfi", "-i", &color, "-map", "1:v", "-map", "0:a", "-af", &delay, "-shortest", "-c:v", video, "-pix_fmt", "yuv420p", "-c:a", sound, s(&file)]);
    file
}
fn words(text: &str) -> Vec<String> {
    text.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(Into::into).collect()
}
/// Puntos claros en la mitad de abajo del fotograma: las letras.
fn letters(video: &Path, at: &str) -> usize {
    let raw = output("ffmpeg", "ffmpeg", &["-v", "error", "-ss", at, "-i", s(video), "-frames:v", "1", "-vf", "crop=iw:ih/2:0:ih/2,format=gray", "-f", "rawvideo", "-"]);
    raw.iter().filter(|p| **p > 200).count()
}

#[tokio::test(flavor = "multi_thread")]
async fn transcribe_con_sus_tiempos() {
    let (dir, out) = dirs();
    // El silencio de delante no puede convertirse en palabras ni mover los tiempos.
    let file = talk(dir.path(), "charla ñ.mp4", "320x180", 12);
    let made = run(&file, transcribe(&[TextFormat::Txt, TextFormat::Srt, TextFormat::Vtt]), out.path()).await.unwrap();
    assert_eq!(names(out.path()), ["charla ñ.srt", "charla ñ.txt", "charla ñ.vtt"]);
    let text = fs::read_to_string(&made[0]).unwrap();
    assert_eq!(words(&text), words(SPEECH), "{text}");
    let srt = fs::read_to_string(&made[1]).unwrap();
    let start: f64 = srt.lines().nth(1).unwrap()[6..12].replace(',', ".").parse().unwrap();
    assert!((start - 12.0).abs() < 0.5, "{srt}");
    assert!(srt.lines().all(|l| l.chars().count() <= 50), "{srt}");
    assert!(fs::read_to_string(&made[2]).unwrap().starts_with("WEBVTT\n"));
}

#[tokio::test(flavor = "multi_thread")]
async fn subtitula_un_video() {
    let (dir, out) = dirs();
    let file = talk(dir.path(), "v.mp4", "360x640", 0);
    let made = run(&file, subtitle(false, None), out.path()).await.unwrap().remove(0);
    assert_eq!(made.file_name().unwrap(), "v (subtitulado).mp4");
    assert_eq!(probe("stream=codec_name:stream_tags=language", &made), "h264 und aac und mov_text spa");
    let text = output("ffmpeg", "ffmpeg", &["-v", "error", "-i", s(&made), "-map", "0:s", "-f", "srt", "-"]);
    assert!(String::from_utf8(text).unwrap().contains("Buenos días a todos."));
    let picture = |f: &Path| String::from_utf8(output("ffmpeg", "ffmpeg", &["-v", "error", "-i", s(f), "-map", "0:v", "-c", "copy", "-f", "md5", "-"])).unwrap();
    assert_eq!(picture(&made), picture(&file), "la imagen se ha recomprimido");

    let made = run(&file, subtitle(true, None), out.path()).await.unwrap().remove(0);
    assert_eq!(made.file_name().unwrap(), "v (subtitulado) (1).mp4");
    assert_eq!(probe("stream=codec_name", &made), "h264 aac");
    assert!(letters(&made, "1") > 100 && letters(&file, "1") == 0);
    assert_eq!(names(out.path()).len(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn usa_subtitulos_ya_hechos() {
    let (dir, out) = dirs();
    let subs = dir.path().join("míos, [1]'.srt");
    // Codificación antigua de Windows, muy común en los SRT.
    fs::write(&subs, b"1\r\n00:00:00,000 --> 00:00:03,000\r\nMa\xf1ana m\xe1s\r\n").unwrap();
    let vtt = dir.path().join("w.vtt");
    fs::write(&vtt, "WEBVTT\n\n00:00.000 --> 00:03.000\nHola\n").unwrap();
    for (ext, burned, tracks) in [("mp4", "mp4", "mp4"), ("mkv", "mkv", "mkv"), ("mov", "mov", "mov"), ("avi", "avi", "mkv"), ("webm", "webm", "webm"), ("ts", "ts", "mkv"), ("wmv", "wmv", "mkv"), ("mpg", "mpg", "mkv"), ("flv", "flv", "mkv")] {
        let file = dir.path().join(format!("v.{ext}"));
        let extra: &[&str] = if ext == "webm" { &["-c:v", "libvpx-vp9", "-deadline", "realtime", "-cpu-used", "8"] } else { &[] };
        ffmpeg(&[&["-f", "lavfi", "-i", "color=blue:s=640x360:r=25:d=4", "-f", "lavfi", "-i", "sine=d=4"], extra, &[s(&file)]].concat());
        let made = run(&file, subtitle(true, Some(subs.clone())), out.path()).await.unwrap_or_else(|e| panic!("{ext}: {e}")).remove(0);
        assert_eq!(made.extension().unwrap(), burned);
        assert!(letters(&made, "1") > 100, "{ext}: sin letras");
        for (given, expected) in [(&subs, "Mañana más"), (&vtt, "Hola")] {
            let made = run(&file, subtitle(false, Some(given.clone())), out.path()).await.unwrap_or_else(|e| panic!("{ext}: {e}")).remove(0);
            assert_eq!(made.extension().unwrap(), tracks);
            let text = String::from_utf8(output("ffmpeg", "ffmpeg", &["-v", "error", "-i", s(&made), "-map", "0:s:0", "-f", "srt", "-"])).unwrap();
            assert!(text.contains(expected), "{ext}: {text}");
            let length: f64 = probe("format=duration", &made).parse().unwrap();
            assert!((length - 4.0).abs() < 0.3, "{ext}: dura {length}");
        }
    }
}

/// Una bola con brillo sobre un fondo degradado.
fn ball(file: &Path) {
    magick(&["-size", "900x600", "gradient:#7fa8c9-#d9c7a0", "(", "-size", "300x300", "radial-gradient:#ffb0a0-#a01010", "(", "-size", "300x300", "xc:black", "-fill", "white", "-draw", "circle 150,150 150,4", ")", "-alpha", "off", "-compose", "CopyOpacity", "-composite", ")", "-compose", "over", "-gravity", "center", "-composite", s(file)]);
}
fn alpha(file: &Path, at: &str) -> f64 {
    magick(&[s(file), "-format", &format!("%[fx:p{{{at}}}.a]"), "info:"]).parse().unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn quita_el_fondo() {
    let (dir, out) = dirs();
    // La cámara la guardó tumbada: el resultado sale derecho.
    let file = dir.path().join("bola.jpg");
    ball(&dir.path().join("b.png"));
    magick(&[s(&dir.path().join("b.png")), "-rotate", "-90", s(&file)]);
    let mut jpg = fs::read(&file).unwrap();
    let exif = b"\xff\xe1\0\x22Exif\0\0MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0";
    jpg.splice(2..2, *exif);
    fs::write(&file, jpg).unwrap();
    let heic = dir.path().join("bola.heic");
    magick(&[s(&dir.path().join("b.png")), s(&heic)]);
    for (file, mode, format, ext) in [(&file, Mode::Fast, Cutout::Png, "png"), (&file, Mode::Best, Cutout::Webp, "webp"), (&heic, Mode::Fast, Cutout::Png, "png")] {
        let made = run(file, cutout(mode, format, Backdrop::None), out.path()).await.unwrap().remove(0);
        assert!(s(&made).contains("bola (sin fondo)") && made.extension().unwrap() == ext, "{made:?}");
        assert_eq!(magick(&["identify", "-format", "%wx%h", s(&made)]), "900x600");
        assert!(alpha(&made, "450,300") > 0.95, "{mode:?}: la bola se ha borrado");
        assert!(["10,10", "890,590", "450,60"].iter().all(|p| alpha(&made, p) < 0.05), "{mode:?}: queda fondo");
    }
    assert_eq!(names(out.path()).len(), 3);
}

#[tokio::test(flavor = "multi_thread")]
async fn cambia_el_fondo() {
    let (dir, out) = dirs();
    let file = dir.path().join("bola.png");
    ball(&file);
    // En otro formato, para que también pase por su conversión.
    let other = dir.path().join("otra.heic");
    magick(&["-size", "400x400", "xc:blue", s(&other)]);
    for (backdrop, format, ext) in [
        (Backdrop::Color { color: "#0000ff".into() }, Cutout::Jpg, "jpg"),
        (Backdrop::Image { path: other }, Cutout::Webp, "webp"),
        (Backdrop::Blur, Cutout::Png, "png"),
    ] {
        let blue = backdrop != Backdrop::Blur;
        let made = run(&file, cutout(Mode::Fast, format, backdrop), out.path()).await.unwrap().remove(0);
        assert_eq!(made.file_name().unwrap().to_str().unwrap(), format!("bola (fondo nuevo).{ext}"));
        assert_eq!(magick(&["identify", "-format", "%wx%h %[opaque]", s(&made)]).to_lowercase(), "900x600 true");
        let at = |place: &str| -> Vec<f64> {
            let color = magick(&[s(&made), "-format", &["r", "g", "b"].map(|c| format!("%[fx:p{{{place}}}.{c}]")).join(" "), "info:"]);
            color.split(' ').map(|n| n.parse().unwrap()).collect()
        };
        let (ball, corner) = (at("450,300"), at("10,10"));
        assert!(ball[0] > 0.9 && ball[2] < 0.75, "{ext}: la bola se ha borrado: {ball:?}");
        assert_eq!(corner[2] > 0.9 && corner[0] < 0.1, blue, "{ext}: {corner:?}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn saca_el_texto_de_una_foto() {
    let (dir, out) = dirs();
    let text = ["¿Mañana habrá reunión?", "El camión llegó aquí", "según el señor Muñoz."];
    let label = format!("label:{}", text.join("\n"));
    let font = "/System/Library/Fonts/Supplemental/Arial.ttf";
    // Letras negras: sobre blanco y sobre transparente.
    for (name, back) in [("nota ñ.jpg", "white"), ("nota.heic", "white"), ("clara.png", "none")] {
        let file = dir.path().join(name);
        magick(&["-background", back, "-fill", "black", "-font", font, "-pointsize", "48", &label, "-bordercolor", back, "-border", "40", s(&file)]);
        let made = run(&file, Action::Text, out.path()).await.unwrap_or_else(|e| panic!("{name}: {e}")).remove(0);
        assert_eq!(made.file_name().unwrap().to_str().unwrap(), format!("{} (texto).txt", name.rsplit_once('.').unwrap().0));
        assert_eq!(fs::read_to_string(&made).unwrap().lines().collect::<Vec<_>>(), text, "{name}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn los_fallos_se_explican_y_no_dejan_restos() {
    let (dir, out) = dirs();
    let at = |name: &str| dir.path().join(name);
    ffmpeg(&["-f", "lavfi", "-i", "anoisesrc=d=5:a=0.002", s(&at("silencio.wav"))]);
    ffmpeg(&["-f", "lavfi", "-i", "color=blue:d=1", s(&at("mudo.mp4"))]);
    fs::write(at("roto.mp4"), b"\0\0\0\x18ftypmp42\0\0\0\0mp42isom basura").unwrap();
    fs::write(at("rota.jpg"), b"\xff\xd8\xff\xe0basura").unwrap();
    fs::write(at("vacio.srt"), "").unwrap();
    magick(&["-size", "400x300", "xc:gray", s(&at("lisa.png"))]);
    magick(&["-size", "40x30", "xc:red", "xc:blue", s(&at("anima.gif"))]);
    let best = || cutout(Mode::Best, Cutout::Png, Backdrop::None);
    let fast = || cutout(Mode::Fast, Cutout::Png, Backdrop::None);
    for (name, action, expected) in [
        ("silencio.wav", transcribe(&[TextFormat::Txt]), "ninguna voz"),
        ("mudo.mp4", transcribe(&[TextFormat::Txt]), "no tiene sonido"),
        ("roto.mp4", transcribe(&[TextFormat::Txt]), "dañado"),
        ("lisa.png", transcribe(&[TextFormat::Txt]), "vídeos y audios"),
        ("silencio.wav", transcribe(&[]), "al menos un formato"),
        ("silencio.wav", subtitle(true, None), "en un vídeo"),
        ("mudo.mp4", subtitle(true, Some(at("vacio.srt"))), "vacío o dañado"),
        ("mudo.mp4", subtitle(true, Some(at("lisa.png"))), "SRT, VTT o ASS"),
        ("rota.jpg", best(), "dañado"),
        ("lisa.png", fast(), "ningún objeto"),
        ("lisa.png", best(), "ningún objeto"),
        ("anima.gif", fast(), "con movimiento"),
        ("silencio.wav", fast(), "de una imagen"),
        ("lisa.png", cutout(Mode::Fast, Cutout::Jpg, Backdrop::None), "no guarda la transparencia"),
        ("lisa.png", cutout(Mode::Fast, Cutout::Jpg, Backdrop::Color { color: "rojo".into() }), "color del fondo"),
        ("lisa.png", cutout(Mode::Fast, Cutout::Jpg, Backdrop::Image { path: at("silencio.wav") }), "tiene que ser una imagen"),
        ("lisa.png", Action::Text, "No se ha encontrado texto"),
        ("rota.jpg", Action::Text, "dañado"),
        ("anima.gif", Action::Text, "con movimiento"),
        ("silencio.wav", Action::Text, "de una imagen"),
    ] {
        match run(&at(name), action, out.path()).await {
            Err(e) => assert!(e.to_string().contains(expected), "{name}: {e}"),
            Ok(f) => panic!("{name}: ha creado {f:?}"),
        }
    }
    let empty = Ai::new(at("nada"));
    let request = Request { path: at("silencio.wav"), action: transcribe(&[TextFormat::Txt]) };
    let e = empty.run(&CONVERTER, &request, out.path(), &JobContext::silent()).await.unwrap_err();
    assert!(e.to_string().contains("Falta descargar el modelo"), "{e}");
    assert!(names(out.path()).is_empty(), "{:?}", names(out.path()));
}

/// Al acabar un lote se suelta el modelo; el siguiente lo vuelve a cargar.
#[test]
fn el_modelo_se_puede_volver_a_cargar() {
    let model = AI.models.require(models::BACKGROUND).unwrap().remove(0);
    for _ in 0..2 {
        drop(BackgroundRemover::load(&model).unwrap());
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn cancelar_es_inmediato() {
    let (dir, out) = dirs();
    let talk = talk(dir.path(), "v.mp4", "320x180", 0);
    let ball_file = dir.path().join("b.png");
    ball(&ball_file);
    for (file, action, after, limit) in [
        (&talk, transcribe(&[TextFormat::Txt]), 1.5, 1.0),
        (&ball_file, cutout(Mode::Best, Cutout::Png, Backdrop::None), 6.0, 3.0),
    ] {
        let cancel = CancellationToken::new();
        let ctx = JobContext::new(cancel.clone(), |_| {});
        let (file, dir) = (file.clone(), out.path().to_path_buf());
        let job = tokio::spawn(async move { run_with(&file, action, &dir, &ctx).await });
        tokio::time::sleep(Duration::from_secs_f64(after)).await;
        let t = Instant::now();
        cancel.cancel();
        let result = job.await.unwrap();
        assert!(matches!(result, Err(Error::Cancelled)), "{result:?}");
        assert!(t.elapsed().as_secs_f64() < limit, "ha tardado {:?}", t.elapsed());
    }
    assert!(names(out.path()).is_empty(), "{:?}", names(out.path()));
}

/// Descarga de verdad el modelo del fondo (224 MB).
#[tokio::test(flavor = "multi_thread")]
#[ignore = "usa Internet"]
async fn descarga_y_continua() {
    let dir = tempfile::tempdir().unwrap();
    let ai = std::sync::Arc::new(Ai::new(dir.path().into()));
    let cancel = CancellationToken::new();
    let stop = cancel.clone();
    let ctx = JobContext::new(cancel.clone(), move |p| if p > 0.2 { stop.cancel() });
    assert!(matches!(ai.models.download(models::BACKGROUND, &ctx).await, Err(Error::Cancelled)));
    let part = dir.path().join("birefnet-lite.onnx.part");
    let got = part.metadata().unwrap().len();
    assert!(got > 40_000_000 && ai.models.require(models::BACKGROUND).is_err());
    let first = std::sync::Arc::new(std::sync::Mutex::new(None));
    let seen = first.clone();
    let ctx = JobContext::new(CancellationToken::new(), move |p| {
        seen.lock().unwrap().get_or_insert(p);
    });
    ai.models.download(models::BACKGROUND, &ctx).await.unwrap();
    assert!(first.lock().unwrap().unwrap() > 0.15, "ha empezado de cero");
    ai.models.require(models::BACKGROUND).unwrap();
    assert_eq!(names(dir.path()), ["birefnet-lite.onnx"]);
}
