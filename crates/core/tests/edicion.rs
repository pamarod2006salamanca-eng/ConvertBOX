//! Ediciones reales, comprobando la imagen y el sonido del resultado.
//! Necesita FFmpeg e ImageMagick instalados.

use std::{fs, path::{Path, PathBuf}, process::Command, sync::{Arc, LazyLock}, time::Duration};
use tempfile::TempDir;
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;
use convertbox_core::{Error, JobContext, Quality, convert::Converter, locate, tools::edit::{self, Crop, Edits, Request, Sound}};

static CONVERTER: LazyLock<Arc<Converter>> = LazyLock::new(Default::default);
const ORIENTATION: &[u8] = b"Exif\0\0MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0";

fn output(package: &str, program: &str, args: &[&str]) -> Vec<u8> {
    let path = locate::find(package, program).unwrap_or_else(|| panic!("falta {program}"));
    let out = Command::new(path).args(args).output().unwrap();
    assert!(out.status.success(), "{program} {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    out.stdout
}
fn ffmpeg(args: &str, file: &Path) {
    let args: Vec<&str> = ["-v", "error", "-y"].into_iter().chain(args.split_whitespace()).chain([s(file)]).collect();
    output("ffmpeg", "ffmpeg", &args);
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
fn duration(file: &Path) -> f64 {
    probe("format=duration", file).parse().unwrap()
}
fn names(dir: &Path) -> Vec<String> {
    let mut n: Vec<_> = fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    n.sort();
    n
}
async fn run(file: &Path, edits: Edits, out: &Path) -> Result<PathBuf, Error> {
    let before = fs::read(file).unwrap();
    let request = Request { path: file.into(), edits };
    let result = edit::run(&CONVERTER, &request, out, &JobContext::silent()).await;
    assert!(fs::read(file).unwrap() == before, "el original ha cambiado");
    result.map(|mut f| f.remove(0))
}
fn dirs() -> (TempDir, TempDir) {
    (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap())
}

/// Vídeo de 8 s con un fotograma clave cada 2 s.
fn clip(dir: &Path, name: &str) -> PathBuf {
    let file = dir.join(name);
    let codec = match name.rsplit_once('.').unwrap().1 {
        "webm" => "-c:v libvpx-vp9 -deadline realtime -cpu-used 8 -c:a libopus",
        "avi" => "-c:v mpeg4 -q:v 3 -c:a libmp3lame",
        "wmv" => "-c:v wmv2 -q:v 3 -c:a wmav2",
        "mpg" => "-c:v mpeg2video -q:v 3 -bf 0 -c:a mp2 -f vob",
        _ => "-c:v libx264 -preset veryfast -c:a aac",
    };
    ffmpeg(&format!("-f lavfi -i testsrc2=s=320x180:r=25:d=8 -f lavfi -i sine=440:d=8 {codec} -g 50 -keyint_min 50 -sc_threshold 0 -pix_fmt yuv420p"), &file);
    file
}

/// Fotograma en grises de 64×36, para comparar.
fn frame(file: &Path, at: f64) -> Vec<u8> {
    let at = format!("{at}");
    output("ffmpeg", "ffmpeg", &["-v", "error", "-i", s(file), "-ss", &at, "-frames:v", "1", "-vf", "scale=64:36,format=gray", "-f", "rawvideo", "-"])
}
fn difference(a: &[u8], b: &[u8]) -> f64 {
    assert_eq!(a.len(), b.len());
    a.iter().zip(b).map(|(a, b)| a.abs_diff(*b) as f64).sum::<f64>() / a.len().max(1) as f64
}
/// Los bits de la imagen, sin decodificar: iguales solo si no se recomprimió.
fn picture_hash(file: &Path) -> String {
    let text = String::from_utf8(output("ffmpeg", "ffmpeg", &["-v", "error", "-i", s(file), "-map", "0:v:0", "-c", "copy", "-f", "streamhash", "-hash", "md5", "-"])).unwrap();
    // «0, tamaño, huella»; detrás pueden ir datos que no son la imagen.
    text.lines().last().unwrap().split(',').nth(2).unwrap().trim().into()
}

#[tokio::test(flavor = "multi_thread")]
async fn recortar_video_en_cada_formato() {
    let (dir, out) = dirs();
    let mut set = JoinSet::new();
    for ext in ["mp4", "mov", "mkv", "avi", "ts", "webm", "wmv", "mpg", "flv"] {
        let (file, out) = (clip(dir.path(), &format!("v.{ext}")), out.path().to_path_buf());
        // Desde un fotograma clave, desde otro cualquiera y solo por el final.
        for (n, start, end, lossless, expected) in [(0, 4.0, 6.0, false, 4.0), (1, 3.2, 6.0, false, 3.2), (2, 5.2, 7.0, true, 4.0), (3, 0.0, 3.0, false, 0.0)] {
            let (file, out) = (file.clone(), out.join(format!("{ext}-{n}")));
            fs::create_dir(&out).unwrap();
            set.spawn(async move {
                let e = Edits { start: Some(start), end: Some(end), lossless, ..Default::default() };
                let made = run(&file, e, &out).await.map_err(|e| format!("{ext} {start}: {e}"))?;
                let (length, wanted) = (duration(&made), end - expected);
                // Al copiar pueden colarse un par de fotogramas: el códec los guarda desordenados.
                if (length - wanted).abs() > 0.25 {
                    return Err(format!("{ext} {start}-{end}: dura {length} y no {wanted}"));
                }
                let (first, same) = (frame(&made, 0.0), frame(&file, expected));
                let near = difference(&first, &same);
                if near > 6.0 {
                    return Err(format!("{ext} {start}: empieza en otro fotograma ({near:.1})"));
                }
                // El sonido y la imagen empiezan a la vez.
                let starts: Vec<f64> = probe("stream=start_time", &made).split(' ').filter_map(|t| t.parse().ok()).collect();
                if starts.len() == 2 && (starts[0] - starts[1]).abs() > 0.12 {
                    return Err(format!("{ext} {start}: desfase {starts:?}"));
                }
                Ok(())
            });
        }
    }
    let failures: Vec<String> = set.join_all().await.into_iter().filter_map(Result::err).collect();
    assert!(failures.is_empty(), "{} fallos:\n{}", failures.len(), failures.join("\n"));
}

#[tokio::test(flavor = "multi_thread")]
async fn sin_recomprimir_cuando_se_puede() {
    let (dir, out) = dirs();
    let file = clip(dir.path(), "v.mp4");
    // Girar es solo una etiqueta, y se suma a la que ya hubiera.
    let turned = run(&file, Edits { turn: 90, ..Default::default() }, out.path()).await.unwrap();
    assert_eq!(turned.file_name().unwrap(), "v (editado).mp4");
    assert_eq!(picture_hash(&turned), picture_hash(&file));
    let info = edit::info(&turned, &JobContext::silent()).await.unwrap();
    assert_eq!((info.width, info.height), (180, 320));
    let twice = run(&turned, Edits { turn: 180, ..Default::default() }, out.path()).await.unwrap();
    assert_eq!(probe("stream_side_data=rotation", &twice), "90");
    // Silenciar e igualar el volumen no tocan la imagen.
    let mute = run(&file, Edits { sound: Sound::Mute, ..Default::default() }, out.path()).await.unwrap();
    assert_eq!((picture_hash(&mute), probe("stream=codec_type", &mute).as_str()), (picture_hash(&file), "video"));
    let level = run(&file, Edits { sound: Sound::Level, ..Default::default() }, out.path()).await.unwrap();
    assert_eq!(picture_hash(&level), picture_hash(&file));
}

/// Rojo, verde / azul, amarillo.
fn quadrants(file: &Path) {
    magick(&["(", "xc:red[80x60!]", "xc:lime[80x60!]", "+append", ")", "(", "xc:blue[80x60!]", "xc:yellow[80x60!]", "+append", ")", "-append", s(file)]);
}
/// Tamaño y colores de las esquinas, de izquierda a derecha y de arriba abajo.
fn corners(file: &Path) -> (String, String) {
    let size = magick(&[&format!("{}[0]", s(file)), "-auto-orient", "-format", "%wx%h", "info:"]);
    let (w, h) = size.split_once('x').map(|(w, h)| (w.parse::<u32>().unwrap(), h.parse::<u32>().unwrap())).unwrap();
    let letters = [(4, 4), (w - 5, 4), (4, h - 5), (w - 5, h - 5)].map(|(x, y)| {
        let rgb = magick(&[&format!("{}[0]", s(file)), "-auto-orient", "-colorspace", "sRGB", "-format", &format!("%[fx:p{{{x},{y}}}.r>.5],%[fx:p{{{x},{y}}}.g>.5],%[fx:p{{{x},{y}}}.b>.5]"), "info:"]);
        match rgb.as_str() {
            "1,0,0" => 'R',
            "0,1,0" => 'V',
            "0,0,1" => 'A',
            "1,1,0" => 'Y',
            _ => '?',
        }
    });
    (size, letters.iter().collect())
}

#[tokio::test(flavor = "multi_thread")]
async fn girar_reflejar_y_encuadrar_igual_en_todos_los_motores() {
    let (dir, out) = dirs();
    let png = dir.path().join("q.png");
    quadrants(&png);
    for ext in ["jpg", "webp", "bmp", "tiff", "heic", "avif", "gif"] {
        magick(&[s(&png), "-quality", "95", s(&dir.path().join(format!("q.{ext}")))]);
    }
    for ext in ["mp4", "mkv"] {
        ffmpeg(&format!("-loop 1 -t 1 -i {} -pix_fmt yuv420p -c:v libx264", s(&png)), &dir.path().join(format!("q.{ext}")));
    }
    let left = Crop { x: 0.0, y: 0.0, w: 0.5, h: 1.0 };
    let cases = [
        (Edits { turn: 90, ..Default::default() }, "120x160", "ARYV"),
        (Edits { turn: 270, ..Default::default() }, "120x160", "VYRA"),
        (Edits { turn: 180, ..Default::default() }, "160x120", "YAVR"),
        (Edits { mirror: true, ..Default::default() }, "160x120", "VRYA"),
        // Primero gira, luego refleja y al final encuadra la mitad izquierda.
        (Edits { turn: 90, mirror: true, crop: Some(left), ..Default::default() }, "60x160", "RRVV"),
        (Edits { crop: Some(left), max_side: Some(60), ..Default::default() }, "40x60", "RRAA"),
    ];
    let mut set = JoinSet::new();
    for name in names(dir.path()) {
        for (n, (e, size, colors)) in cases.clone().into_iter().enumerate() {
            let (name, file, out) = (name.clone(), dir.path().join(&name), out.path().join(format!("{n}-{name}")));
            fs::create_dir(&out).unwrap();
            set.spawn(async move {
                let made = run(&file, e, &out).await.map_err(|e| format!("{name} {n}: {e}"))?;
                if made.extension() != file.extension() {
                    return Err(format!("{name} cambia de formato: {made:?}"));
                }
                let picture = if name.ends_with("mp4") || name.ends_with("mkv") {
                    let png = out.join("f.png");
                    output("ffmpeg", "ffmpeg", &["-v", "error", "-i", s(&made), "-frames:v", "1", s(&png)]);
                    png
                } else {
                    made
                };
                let found = corners(&picture);
                if found != (size.into(), colors.into()) { Err(format!("{name} {n}: {found:?} y no {size} {colors}")) } else { Ok(()) }
            });
        }
    }
    let failures: Vec<String> = set.join_all().await.into_iter().filter_map(Result::err).collect();
    assert!(failures.is_empty(), "{} fallos:\n{}", failures.len(), failures.join("\n"));
}

/// Inserta un EXIF que dice «girada 90°» justo detrás de la cabecera del JPG.
fn sideways(file: &Path) {
    let mut b = fs::read(file).unwrap();
    let mut segment = vec![0xFF, 0xE1];
    segment.extend(((ORIENTATION.len() + 2) as u16).to_be_bytes());
    segment.extend(ORIENTATION);
    b.splice(2..2, segment);
    fs::write(file, b).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn quitar_metadatos_sin_perder_calidad() {
    let (dir, out) = dirs();
    let secret = ["Secreto123", "+40.4168-003.7038"];
    let picture = dir.path().join("base.png");
    quadrants(&picture);
    for ext in ["jpg", "png", "webp", "tiff"] {
        let file = dir.path().join(format!("foto.{ext}"));
        magick(&[s(&picture), "-interlace", if ext == "jpg" { "JPEG" } else { "none" }, "-set", "comment", secret[0], "-set", "exif:ImageDescription", secret[0], s(&file)]);
        if ext == "webp" {
            // El comentario no cabe en WebP: se añade un XMP a mano.
            let mut b = fs::read(&file).unwrap();
            b.extend(b"XMP \x0a\0\0\0Secreto123");
            let size = (b.len() - 8) as u32;
            b[4..8].copy_from_slice(&size.to_le_bytes());
            fs::write(&file, b).unwrap();
        }
        if ext == "jpg" {
            sideways(&file);
            // Como las fotos con movimiento: un vídeo pegado al final.
            fs::write(&file, [fs::read(&file).unwrap(), b"ftypSecreto123".to_vec()].concat()).unwrap();
        }
        assert!(String::from_utf8_lossy(&fs::read(&file).unwrap()).contains(secret[0]), "la muestra {ext} no sirve");
        let made = run(&file, Edits { clean: true, ..Default::default() }, out.path()).await.unwrap();
        assert_eq!(made.file_name().unwrap().to_str().unwrap(), format!("foto (sin metadatos).{ext}"));
        assert!(!String::from_utf8_lossy(&fs::read(&made).unwrap()).contains(secret[0]), "{ext} aún lo contiene");
        let pixels = |f: &Path| magick(&[s(f), "-auto-orient", "-format", "%wx%h %#", "info:"]);
        assert_eq!(pixels(&made), pixels(&file), "{ext} cambia");
    }

    let tags = format!("-metadata title={} -metadata location={} -metadata:s:v:0 title={}", secret[0], secret[1], secret[0]);
    let clip = clip(dir.path(), "v.mp4");
    for ext in ["mp4", "mov", "mkv"] {
        let file = dir.path().join(format!("con.{ext}"));
        ffmpeg(&format!("-i {} -map 0 -c copy {tags}", s(&clip)), &file);
        assert!(probe("format_tags:stream_tags", &file).contains(secret[0]));
        let made = run(&file, Edits { clean: true, ..Default::default() }, out.path()).await.unwrap();
        let bytes = fs::read(&made).unwrap();
        assert!(!secret.iter().any(|t| String::from_utf8_lossy(&bytes).contains(t)), "{ext} aún los contiene");
        assert_eq!(picture_hash(&made), picture_hash(&file));
    }
    // Un MP3 con carátula: también se va.
    let song = dir.path().join("tema.mp3");
    ffmpeg(&format!("-f lavfi -i sine=440:d=2 -i {} -map 0 -map 1 -c:v mjpeg -disposition:v attached_pic -metadata artist={}", s(&picture), secret[0]), &song);
    let made = run(&song, Edits { clean: true, ..Default::default() }, out.path()).await.unwrap();
    assert_eq!(probe("stream=codec_type:format_tags", &made), "audio");
    // Y si solo se recorta, se queda.
    let made = run(&song, Edits { end: Some(1.0), ..Default::default() }, out.path()).await.unwrap();
    let left = probe("stream=codec_type:format_tags", &made);
    assert!(left.contains("video") && left.contains(secret[0]), "{left}");
    assert!((duration(&made) - 1.0).abs() < 0.1);
}

#[tokio::test(flavor = "multi_thread")]
async fn cabe_en_el_peso_pedido() {
    let (dir, out) = dirs();
    let film = dir.path().join("ruido.mov");
    ffmpeg("-f lavfi -i testsrc2=s=1280x720:r=30:d=10,noise=alls=25:allf=t -f lavfi -i anoisesrc=d=10:a=0.2 -c:v libx264 -preset ultrafast -crf 20 -pix_fmt yuv420p -c:a aac", &film);
    let photo = dir.path().join("ruido.png");
    magick(&["-size", "1600x1200", "plasma:red-blue", "-attenuate", "0.6", "+noise", "Gaussian", s(&photo)]);
    let heic = dir.path().join("ruido.heic");
    magick(&[s(&photo), "-quality", "90", s(&heic)]);
    let clear = dir.path().join("hueco.png");
    magick(&["-size", "900x900", "plasma:", "-alpha", "set", "-channel", "A", "-evaluate", "set", "40%", s(&clear)]);
    let wav = dir.path().join("ruido.wav");
    ffmpeg("-f lavfi -i anoisesrc=d=60:a=0.3 -ac 2", &wav);
    let mp3 = dir.path().join("ruido.mp3");
    ffmpeg(&format!("-i {} -b:a 256k", s(&wav)), &mp3);

    let mut set = JoinSet::new();
    for (file, limit, quality, ext) in [
        (&film, 4_000_000, Quality::Fast, "mp4"),
        (&film, 1_000_000, Quality::Fast, "mp4"),
        (&film, 400_000, Quality::Fast, "mp4"),
        (&film, 2_000_000, Quality::Best, "mp4"),
        (&photo, 500_000, Quality::Fast, "jpg"),
        (&photo, 40_000, Quality::Fast, "jpg"),
        (&heic, 200_000, Quality::Fast, "jpg"),
        (&clear, 60_000, Quality::Fast, "webp"),
        (&wav, 1_000_000, Quality::Fast, "m4a"),
        (&mp3, 500_000, Quality::Fast, "mp3"),
    ] {
        let (file, out) = (file.clone(), out.path().join(format!("{limit}-{ext}-{}", file.extension().unwrap().to_str().unwrap())));
        fs::create_dir(&out).unwrap();
        set.spawn(async move {
            let made = run(&file, Edits { max_bytes: Some(limit), quality, ..Default::default() }, &out).await.map_err(|e| format!("{file:?} {limit}: {e}"))?;
            let size = made.metadata().unwrap().len();
            println!("{} {limit} → {size} {}", file.file_name().unwrap().to_string_lossy(), probe("stream=width,height", &made));
            if size > limit || size < limit * 55 / 100 {
                return Err(format!("{file:?}: {size} de {limit}"));
            }
            if made.extension().unwrap() != ext { Err(format!("{made:?} no es {ext}")) } else { Ok(()) }
        });
    }
    let failures: Vec<String> = set.join_all().await.into_iter().filter_map(Result::err).collect();
    assert!(failures.is_empty(), "{} fallos:\n{}", failures.len(), failures.join("\n"));

    for (file, limit, text) in [(&film, 20_000, "hacen falta al menos"), (&mp3, 20_000, "hacen falta al menos"), (&film, 900_000_000, "ya ocupa menos"), (&photo, 300, "no cabe")] {
        let e = run(file, Edits { max_bytes: Some(limit), ..Default::default() }, out.path()).await.unwrap_err().to_string();
        assert!(e.contains(text), "{e}");
    }
    // Recortado sí cabe, y se reparte solo lo que queda.
    let e = Edits { max_bytes: Some(1_000_000), start: Some(3.3), end: Some(6.3), crop: Some(Crop { x: 0.25, y: 0.0, w: 0.5, h: 1.0 }), ..Default::default() };
    let made = run(&film, e, out.path()).await.unwrap();
    assert!(made.metadata().unwrap().len() <= 1_000_000 && (duration(&made) - 3.0).abs() < 0.2, "{}", duration(&made));
}

#[tokio::test(flavor = "multi_thread")]
async fn sonido_gif_y_audio() {
    let (dir, out) = dirs();
    let loudness = |f: &Path| {
        let text = String::from_utf8(output("ffmpeg", "ffmpeg", &["-v", "error", "-i", s(f), "-map", "0:a:0", "-af", "ebur128=metadata=1:peak=true,ametadata=print:file=-", "-f", "null", "-"])).unwrap();
        let last = |key: &str| text.lines().filter_map(|l| l.strip_prefix(key)).next_back().unwrap().parse::<f64>().unwrap();
        (last("lavfi.r128.I="), 20.0 * last("lavfi.r128.true_peak=").log10())
    };
    for (name, volume) in [("flojo.wav", 0.03), ("fuerte.mp3", 6.0), ("flojo.mkv", 0.05), ("flojo.opus", 0.05), ("flojo.webm", 0.1)] {
        let file = dir.path().join(name);
        let video = if name.ends_with("mkv") || name.ends_with("webm") { "-f lavfi -i testsrc2=s=160x90:d=6" } else { "" };
        ffmpeg(&format!("{video} -f lavfi -i sine=440:d=6,volume={volume}"), &file);
        let made = run(&file, Edits { sound: Sound::Level, ..Default::default() }, out.path()).await.unwrap();
        let (level, peak) = loudness(&made);
        assert!((level + 16.0).abs() < 1.0 && peak < -0.5, "{name}: {level} LUFS, pico {peak}");
    }
    let silent = dir.path().join("mudo.wav");
    ffmpeg("-f lavfi -i anullsrc=d=2", &silent);
    let e = run(&silent, Edits { sound: Sound::Level, ..Default::default() }, out.path()).await.unwrap_err().to_string();
    assert!(e.contains("silencio"), "{e}");

    let film = clip(dir.path(), "v.mkv");
    let e = Edits { gif: Some(10), start: Some(3.0), end: Some(5.0), max_side: Some(120), turn: 90, ..Default::default() };
    let gif = run(&film, e, out.path()).await.unwrap();
    assert_eq!(gif.file_name().unwrap(), "v.gif");
    assert_eq!(probe("stream=width,height,avg_frame_rate", &gif), "68 120 10/1");
    assert!((duration(&gif) - 2.0).abs() < 0.15);

    for ext in ["mp3", "m4a", "wav", "flac", "ogg", "opus", "aiff", "wma", "ac3"] {
        let file = dir.path().join(format!("a.{ext}"));
        ffmpeg("-f lavfi -i sine=440:d=6 -ac 2", &file);
        let made = run(&file, Edits { start: Some(1.5), end: Some(4.0), ..Default::default() }, out.path()).await.unwrap_or_else(|e| panic!("{ext}: {e}"));
        assert!((duration(&made) - 2.5).abs() < 0.12, "{ext}: {}", duration(&made));
        assert_eq!(probe("stream=codec_name", &made), probe("stream=codec_name", &file));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn hdr_y_subtitulos() {
    let (dir, out) = dirs();
    let hdr = dir.path().join("movil.mov");
    ffmpeg("-f lavfi -i testsrc2=s=320x180:r=25:d=2,format=yuv420p10le,setparams=color_primaries=bt2020:color_trc=arib-std-b67:colorspace=bt2020nc -c:v libx265 -x265-params log-level=error -tag:v hvc1", &hdr);
    for quality in [Quality::Fast, Quality::Best] {
        let made = run(&hdr, Edits { mirror: true, quality, ..Default::default() }, out.path()).await.unwrap();
        assert_eq!(probe("stream=codec_name,pix_fmt,color_transfer,color_primaries", &made), "hevc yuv420p10le arib-std-b67 bt2020");
    }
    let small = run(&hdr, Edits { max_bytes: Some(40_000), ..Default::default() }, out.path()).await.unwrap();
    assert_eq!(probe("stream=codec_name,pix_fmt,color_transfer", &small), "h264 yuv420p bt709");

    // Los subtítulos se mueven con el corte.
    let srt = dir.path().join("s.srt");
    fs::write(&srt, "1\n00:00:01,000 --> 00:00:02,000\nantes\n\n2\n00:00:05,000 --> 00:00:05,800\ndentro\n").unwrap();
    let film = dir.path().join("con.mkv");
    ffmpeg(&format!("-i {} -i {} -map 0 -map 1 -c copy", s(&clip(dir.path(), "v.mp4")), s(&srt)), &film);
    for start in [4.0, 3.5] {
        let made = run(&film, Edits { start: Some(start), end: Some(7.0), ..Default::default() }, out.path()).await.unwrap();
        let text = String::from_utf8(output("ffmpeg", "ffmpeg", &["-v", "error", "-i", s(&made), "-map", "0:s", "-f", "srt", "-"])).unwrap();
        let at: f64 = text.split("00:00:0").nth(1).unwrap()[..5].replace(',', ".").parse().unwrap();
        assert!((at - (5.0 - start)).abs() < 0.12 && text.contains("dentro") && !text.contains("antes"), "{start}: {text}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn vista_previa() {
    let (dir, _) = dirs();
    let ctx = JobContext::silent();
    let film = clip(dir.path(), "v.avi");
    let info = edit::info(&film, &ctx).await.unwrap();
    assert!(info.sound && (info.width, info.height) == (320, 180) && (info.duration.unwrap() - 8.0).abs() < 0.2, "{info:?}");
    let strip = edit::strip(&film, 6, &ctx).await.unwrap();
    assert!(strip.len() == 6 && strip.iter().all(|f| f.starts_with(b"\xff\xd8")));
    assert!(edit::preview(&CONVERTER, &film, 99.0, &ctx).await.unwrap().starts_with(b"\xff\xd8"));
    let song = dir.path().join("a.flac");
    ffmpeg("-f lavfi -i sine=440:d=3", &song);
    assert!(edit::strip(&song, 6, &ctx).await.unwrap()[0].starts_with(b"\x89PNG"));
    let heic = dir.path().join("f.heic");
    magick(&["-size", "200x100", "gradient:", s(&heic)]);
    assert!(edit::preview(&CONVERTER, &heic, 0.0, &ctx).await.unwrap().starts_with(b"\xff\xd8"));
    let info = edit::info(&heic, &ctx).await.unwrap();
    assert_eq!((info.width, info.height, info.animated), (200, 100, false));
}

#[tokio::test(flavor = "multi_thread")]
async fn cancelar_y_archivos_danados() {
    let (dir, out) = dirs();
    let film = dir.path().join("largo.mp4");
    ffmpeg("-f lavfi -i testsrc2=s=1280x720:r=30:d=60 -c:v libx264 -preset ultrafast -pix_fmt yuv420p", &film);
    for edits in [Edits { mirror: true, quality: Quality::Best, ..Default::default() }, Edits { max_bytes: Some(3_000_000), quality: Quality::Best, ..Default::default() }] {
        let cancel = CancellationToken::new();
        let stop = cancel.clone();
        let ctx = JobContext::new(cancel, move |p| if p > 0.02 { stop.cancel() });
        let e = edit::run(&CONVERTER, &Request { path: film.clone(), edits }, out.path(), &ctx).await.unwrap_err();
        assert!(matches!(e, Error::Cancelled), "{e}");
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    let alive = String::from_utf8(Command::new("/bin/ps").args(["-axo", "command"]).output().unwrap().stdout).unwrap();
    assert!(!alive.contains(s(&film)), "quedan procesos vivos");

    let broken = dir.path().join("roto.mp4");
    fs::write(&broken, &fs::read(&film).unwrap()[..4000]).unwrap();
    let photo = dir.path().join("rota.jpg");
    magick(&["-size", "400x300", "plasma:", s(&photo)]);
    fs::write(&photo, &fs::read(&photo).unwrap()[..3000]).unwrap();
    let text = dir.path().join("nota.txt");
    fs::write(&text, "hola").unwrap();
    for file in [&broken, &text] {
        assert!(run(file, Edits { turn: 90, ..Default::default() }, out.path()).await.is_err());
    }
    let e = edit::info(&broken, &JobContext::silent()).await.unwrap_err().to_string();
    assert!(e.contains("dañado"), "{e}");
    // La cabecera está entera, pero no hay ni un fotograma.
    let short = dir.path().join("corto.mkv");
    let long = dir.path().join("largo.mkv");
    ffmpeg(&format!("-i {} -t 5 -c copy", s(&film)), &long);
    fs::write(&short, &fs::read(&long).unwrap()[..3000]).unwrap();
    let e = edit::preview(&CONVERTER, &short, 0.0, &JobContext::silent()).await.unwrap_err().to_string();
    assert!(e.contains("dañado"), "{e}");
    // Un JPG cortado se puede abrir a medias, pero limpiarlo no lo da por bueno a ciegas.
    let _ = run(&photo, Edits { clean: true, ..Default::default() }, dir.path()).await;
    let e = run(&film, Edits { start: Some(100.0), ..Default::default() }, out.path()).await.unwrap_err().to_string();
    assert!(e.contains("sin duración"), "{e}");
    assert!(run(&film, Edits::default(), out.path()).await.unwrap_err().to_string().contains("ningún cambio"));
    assert_eq!(names(out.path()), Vec::<String>::new());
}

/// Tono del sonido, contando los cruces por cero.
fn pitch(file: &Path) -> f64 {
    let raw = output("ffmpeg", "ffmpeg", &["-v", "error", "-i", s(file), "-ss", "0.5", "-t", "1", "-map", "0:a:0", "-ac", "1", "-ar", "8000", "-f", "s16le", "-"]);
    let samples: Vec<i16> = raw.as_chunks::<2>().0.iter().map(|b| i16::from_le_bytes(*b)).collect();
    samples.windows(2).filter(|w| (w[0] < 0) != (w[1] < 0)).count() as f64 / 2.0 / (samples.len() as f64 / 8000.0)
}

#[tokio::test(flavor = "multi_thread")]
async fn cambiar_la_velocidad_sin_cambiar_el_tono() {
    let (dir, out) = dirs();
    let file = clip(dir.path(), "v.mp4");
    for (speed, start, end) in [(2.0, None, None), (0.5, None, None), (4.0, None, None), (2.0, Some(3.2), Some(6.2))] {
        let made = run(&file, Edits { speed, start, end, ..Default::default() }, out.path()).await.unwrap();
        let wanted = (end.unwrap_or(8.0) - start.unwrap_or(0.0)) / speed;
        assert!((duration(&made) - wanted).abs() < 0.15, "{speed}×: dura {} y no {wanted}", duration(&made));
        assert!((pitch(&made) - 440.0).abs() < 12.0, "{speed}×: suena a {} Hz", pitch(&made));
        // A mitad del resultado se ve la mitad del tramo original.
        let near = difference(&frame(&made, wanted / 2.0), &frame(&file, start.unwrap_or(0.0) + wanted / 2.0 * speed));
        assert!(near < 9.0, "{speed}×: la imagen no corresponde ({near:.1})");
        let rate = probe("stream=avg_frame_rate", &made);
        assert!(speed < 1.0 || rate.starts_with("25/1"), "{speed}×: {rate}");
    }
    let sound = dir.path().join("a.mp3");
    ffmpeg("-f lavfi -i sine=440:d=6", &sound);
    let made = run(&sound, Edits { speed: 1.5, ..Default::default() }, out.path()).await.unwrap();
    assert!((duration(&made) - 4.0).abs() < 0.15 && (pitch(&made) - 440.0).abs() < 12.0, "MP3: {} s, {} Hz", duration(&made), pitch(&made));
    let gif = run(&file, Edits { speed: 2.0, gif: Some(10), ..Default::default() }, out.path()).await.unwrap();
    assert!((duration(&gif) - 4.0).abs() < 0.3, "{}", duration(&gif));
    let small = run(&file, Edits { speed: 2.0, max_bytes: Some(400_000), ..Default::default() }, out.path()).await.unwrap();
    assert!((duration(&small) - 4.0).abs() < 0.15 && small.metadata().unwrap().len() <= 400_000);
    assert!(run(&file, Edits { speed: 0.0, ..Default::default() }, out.path()).await.is_err());
}

async fn join(files: &[(&Path, Edits)], out: &Path) -> Result<PathBuf, Error> {
    let requests: Vec<Request> = files.iter().map(|(p, e)| Request { path: p.to_path_buf(), edits: e.clone() }).collect();
    edit::join(&CONVERTER, &requests, out, &JobContext::silent()).await.map(|mut f| f.remove(0))
}

#[tokio::test(flavor = "multi_thread")]
async fn unir_iguales_no_recomprime() {
    let (dir, out) = dirs();
    let none = Edits::default;
    for ext in ["mp4", "mkv", "mov"] {
        // Un apóstrofo en el nombre es lo que podría romper la lista.
        let (a, b) = (clip(dir.path(), &format!("d'un día.{ext}")), clip(dir.path(), &format!("b.{ext}")));
        let made = join(&[(&a, none()), (&b, none())], out.path()).await.unwrap();
        assert_eq!(made.file_name().unwrap().to_str().unwrap(), format!("d'un día (unido).{ext}"));
        assert!((duration(&made) - 16.0).abs() < 0.2, "{ext}: {}", duration(&made));
        let sizes = a.metadata().unwrap().len() + b.metadata().unwrap().len();
        assert!((made.metadata().unwrap().len() as f64 / sizes as f64 - 1.0).abs() < 0.03, "{ext}: se ha recomprimido");
        assert!(difference(&frame(&made, 10.0), &frame(&b, 2.0)) < 6.0, "{ext}");
    }
    for ext in ["mp3", "wav", "flac", "m4a"] {
        let (a, b) = (dir.path().join(format!("a.{ext}")), dir.path().join(format!("b.{ext}")));
        ffmpeg("-f lavfi -i sine=440:d=3", &a);
        ffmpeg("-f lavfi -i sine=880:d=2", &b);
        let made = join(&[(&a, none()), (&b, none())], out.path()).await.unwrap();
        assert!(made.extension().unwrap() == ext && (duration(&made) - 5.0).abs() < 0.2, "{ext}: {}", duration(&made));
        // Decodificado, no solo lo que diga la cabecera.
        let heard = output("ffmpeg", "ffmpeg", &["-v", "error", "-i", s(&made), "-ac", "1", "-ar", "8000", "-f", "s16le", "-"]).len() as f64 / 16000.0;
        assert!((heard - 5.0).abs() < 0.2, "{ext}: se oyen {heard} s");
    }
    assert_eq!(names(out.path()).len(), 7, "quedan restos");
}

#[tokio::test(flavor = "multi_thread")]
async fn unir_distintos_los_adapta_al_primero() {
    let (dir, out) = dirs();
    let (a, tall, mute) = (clip(dir.path(), "a.mp4"), dir.path().join("alto.webm"), dir.path().join("mudo.mov"));
    ffmpeg("-f lavfi -i testsrc=s=200x400:r=50:d=3 -f lavfi -i sine=880:r=44100:d=3 -c:v libvpx-vp9 -deadline realtime -cpu-used 8 -c:a libopus", &tall);
    ffmpeg("-f lavfi -i testsrc=s=640x360:r=30:d=2 -c:v libx264 -pix_fmt yuv420p", &mute);
    // El primero, recortado y a doble velocidad: 4 s que pasan a 2.
    let first = Edits { start: Some(2.0), end: Some(6.0), speed: 2.0, ..Default::default() };
    let made = join(&[(&a, first), (&mute, Edits::default()), (&tall, Edits::default())], out.path()).await.unwrap();
    assert_eq!(names(out.path()), ["a (unido).mp4"]);
    let info = edit::info(&made, &JobContext::silent()).await.unwrap();
    assert_eq!((info.width, info.height, info.sound), (320, 180, true));
    assert!((duration(&made) - 7.0).abs() < 0.2, "{}", duration(&made));
    let lengths: Vec<f64> = probe("stream=duration", &made).split(' ').map(|d| d.parse().unwrap()).collect();
    assert!((lengths[0] - lengths[1]).abs() < 0.15, "imagen y sonido no acaban a la vez: {lengths:?}");
    // El vertical queda centrado, con franjas negras a los lados.
    let last = frame(&made, 5.5);
    assert!(last[18 * 64 + 2] < 24 && last[18 * 64 + 61] < 24, "faltan las franjas");

    let sound = dir.path().join("a.mp3");
    ffmpeg("-f lavfi -i sine=440:d=2", &sound);
    assert!(join(&[(&a, Edits::default()), (&sound, Edits::default())], out.path()).await.is_err());
    assert!(join(&[(&a, Edits::default())], out.path()).await.is_err());
    assert_eq!(names(out.path()).len(), 1, "quedan restos");
}
