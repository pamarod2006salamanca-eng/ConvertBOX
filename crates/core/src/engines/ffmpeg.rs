//! Vídeo y audio. La regla de oro: si un códec ya vale en el destino, se copia.

use super::{Engine, Task, pairs};
use crate::{Error, JobContext, Options, Quality, Result, graph::Conversion, locate, runner};
use async_trait::async_trait;
use serde::Deserialize;
use std::path::{Path, PathBuf};
use tokio::sync::OnceCell;

pub struct Ffmpeg;

pub const NAME: &str = "FFmpeg";
const VIDEO: &[&str] = &["mp4", "mkv", "mov", "webm", "avi", "wmv", "flv", "mpg", "ts", "3gp"];
const AUDIO: &[&str] = &["mp3", "m4a", "wav", "flac", "ogg", "opus", "aiff", "wma", "ac3"];
/// Un GIF guarda cada fotograma casi entero: más largo es inmanejable.
const MAX_GIF_SECONDS: f64 = 180.0;

#[async_trait]
impl Engine for Ffmpeg {
    fn package(&self) -> Option<&'static str> {
        Some("ffmpeg")
    }

    fn available(&self) -> bool {
        ["ffmpeg", "ffprobe"].iter().all(|p| locate::find("ffmpeg", p).is_some())
    }

    fn conversions(&self) -> Vec<Conversion> {
        let mut all = pairs(VIDEO, VIDEO, 40);
        all.extend(pairs(VIDEO, AUDIO, 15));
        all.extend(pairs(AUDIO, AUDIO, 15));
        all.extend(pairs(VIDEO, &["gif"], 40));
        all.extend(pairs(&["gif"], VIDEO, 40));
        all
    }

    fn weight(&self, to: &str) -> usize {
        if AUDIO.contains(&to) { 1 } else { 4 }
    }

    async fn run(&self, task: &Task<'_>, ctx: &JobContext) -> Result<Vec<PathBuf>> {
        let probe = probe(task.input, ctx).await?;
        let hardware = hardware_h264(ctx).await;
        let output = task.work_dir.join(format!("out.{}", task.to));
        let args = plan(&probe, task.from, task.to, task.options, hardware)?;
        run(&[], task.input, &args, &output, probe.duration(), ctx).await?;
        Ok(vec![output])
    }
}

/// Calcula cuánto ocupará, a partir de unos trozos convertidos de verdad.
pub async fn estimate(input: &Path, from: &str, to: &str, options: &Options, ctx: &JobContext) -> Result<u64> {
    const PIECES: usize = 3;
    const SECONDS: f64 = 4.0;
    let probe = probe(input, ctx).await?;
    let total = probe.duration().ok_or_else(|| Error::engine(NAME, "no se sabe cuánto dura"))?;
    let mut args = plan(&probe, from, to, options, hardware_h264(ctx).await)?;
    let dir = tempfile::tempdir()?;
    let output = dir.path().join(format!("out.{to}"));
    let mut fixed = 0;
    if AUDIO.contains(&to) {
        if probe.cover().is_some() {
            // La carátula se mide aparte: si no, contaría una vez por trozo.
            run(&["-t".into(), "0.1".into()], input, &args, &output, None, ctx).await?;
            fixed = output.metadata()?.len();
        }
        args.push("-vn".into());
    } else if args.windows(2).any(|a| a == ["-c:v", "copy"]) {
        return Ok(input.metadata()?.len());
    }
    let sampled = SECONDS * PIECES as f64;
    let pieces: Vec<(f64, f64)> = if total <= sampled * 1.5 {
        vec![(0.0, total)]
    } else {
        (0..PIECES).map(|i| ((i as f64 + 0.5) * total / PIECES as f64 - SECONDS / 2.0, SECONDS)).collect()
    };
    let (mut size, mut seconds) = (0, 0.0);
    for (start, length) in pieces {
        let before = ["-ss".into(), start.to_string(), "-t".into(), length.to_string()];
        run(&before, input, &args, &output, None, ctx).await?;
        size += output.metadata()?.len();
        seconds += length;
    }
    Ok(fixed + (size as f64 * total / seconds) as u64)
}

/// Lanza FFmpeg y sigue su avance. `before` son opciones de lectura.
pub async fn run(before: &[String], input: &Path, args: &[String], output: &Path, duration: Option<f64>, ctx: &JobContext) -> Result<()> {
    let mut cmd = runner::command(&locate::require("ffmpeg", "ffmpeg")?);
    cmd.args(["-hide_banner", "-loglevel", "error", "-nostats", "-progress", "pipe:1", "-y"]);
    // AVI y MPG no dicen cuándo se ve cada fotograma, y sin eso no se copian a MKV.
    cmd.args(["-fflags", "+genpts"]);
    cmd.args(before).args(["-protocol_whitelist", "file", "-i"]).arg(file_url(input));
    cmd.args(args).arg(file_url(output));
    // Los archivos auxiliares, como los de dos pasadas, quedan junto al resultado.
    if let Some(dir) = output.parent().filter(|d| d.is_dir()) {
        cmd.current_dir(dir);
    }
    runner::run(NAME, cmd, ctx, |line| {
        let micros = line.strip_prefix("out_time_us=").and_then(|v| v.parse::<f64>().ok());
        if let (Some(us), Some(total)) = (micros, duration) {
            ctx.progress((us / 1e6 / total) as f32);
        }
    })
    .await
}

/// Con `file:` delante, una ruta con dos puntos no se toma por un protocolo.
pub fn file_url(path: &Path) -> std::ffi::OsString {
    let mut url = std::ffi::OsString::from("file:");
    url.push(path);
    url
}

#[derive(Debug, Default, Deserialize)]
pub struct Probe {
    #[serde(default)]
    pub streams: Vec<Stream>,
    #[serde(default)]
    pub format: Container,
}

#[derive(Debug, Default, Deserialize)]
pub struct Container {
    duration: Option<String>,
    start_time: Option<String>,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[serde(default)]
pub struct Stream {
    pub index: usize,
    codec_type: String,
    pub codec_name: String,
    width: u32,
    height: u32,
    sample_aspect_ratio: String,
    color_transfer: String,
    side_data_list: Vec<SideData>,
    pix_fmt: String,
    avg_frame_rate: String,
    sample_fmt: String,
    bits_per_raw_sample: String,
    channels: u32,
    /// Fotogramas que se decodifican antes de tiempo.
    pub has_b_frames: u32,
    profile: String,
    time_base: String,
    sample_rate: String,
    /// Resume la configuración del códec.
    extradata_hash: String,
    disposition: Disposition,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[serde(default)]
pub struct Disposition {
    attached_pic: u8,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[serde(default)]
pub struct SideData {
    rotation: Option<f64>,
}

impl Stream {
    /// Giro con el que se muestra, en grados a la izquierda.
    pub fn rotation(&self) -> i32 {
        self.side_data_list.iter().find_map(|d| d.rotation).unwrap_or(0.0).round() as i32
    }

    /// Tamaño con el que se ve, ya girado y con píxeles cuadrados.
    pub fn display_size(&self) -> (u32, u32) {
        let (n, d) = self.sample_aspect_ratio.split_once(':').and_then(|(n, d)| Some((n.parse().ok()?, d.parse().ok()?))).unwrap_or((1.0, 1.0));
        let ratio = if n > 0.0 && d > 0.0 { n / d } else { 1.0f64 };
        let (w, h) = ((self.width as f64 * ratio).round() as u32, self.height);
        if self.rotation() % 180 == 0 { (w, h) } else { (h, w) }
    }

    pub fn fps(&self) -> Option<f64> {
        let (n, d) = self.avg_frame_rate.split_once('/')?;
        Some(n.parse::<f64>().ok()? / d.parse::<f64>().ok()?).filter(|f| f.is_finite() && *f > 0.0)
    }

    /// Pistas tan iguales que se pueden poner una detrás de otra sin recomprimir.
    pub fn continues(&self, o: &Stream) -> bool {
        let key = |s: &Stream| {
            let texts = [&s.codec_name, &s.profile, &s.pix_fmt, &s.sample_fmt, &s.sample_rate, &s.time_base, &s.extradata_hash, &s.sample_aspect_ratio, &s.color_transfer].map(String::clone);
            (s.index, texts, s.width, s.height, s.channels, s.rotation(), s.fps().map(|f| (f * 10.0).round() as u32))
        };
        key(self) == key(o)
    }

    /// Vídeo de alto rango dinámico, como el que graban muchos móviles.
    fn hdr(&self) -> bool {
        matches!(self.color_transfer.as_str(), "arib-std-b67" | "smpte2084")
    }
}

impl Probe {
    pub fn duration(&self) -> Option<f64> {
        self.format.duration.as_ref()?.parse().ok().filter(|d| *d > 0.0)
    }
    pub fn start_time(&self) -> f64 {
        self.format.start_time.as_ref().and_then(|s| s.parse().ok()).unwrap_or(0.0)
    }
    pub fn sound(&self) -> Option<&Stream> {
        self.of("audio").next()
    }
    pub fn video(&self) -> Option<&Stream> {
        self.streams.iter().find(|s| s.codec_type == "video" && s.disposition.attached_pic == 0)
    }
    fn of(&self, kind: &str) -> impl Iterator<Item = &Stream> {
        self.streams.iter().filter(move |s| s.codec_type == kind)
    }
    fn cover(&self) -> Option<&Stream> {
        self.of("video").find(|s| s.disposition.attached_pic == 1 && matches!(s.codec_name.as_str(), "mjpeg" | "png"))
    }
}

pub async fn probe(input: &Path, ctx: &JobContext) -> Result<Probe> {
    let program = locate::require("ffmpeg", "ffprobe")?;
    let mut args: Vec<std::ffi::OsString> =
        ["-v", "error", "-protocol_whitelist", "file", "-of", "json", "-show_streams", "-show_format", "-show_data_hash", "md5"]
            .map(Into::into)
            .to_vec();
    args.push(file_url(input));
    let json = runner::capture(NAME, &program, &args, ctx).await?;
    serde_json::from_str(&json).map_err(|e| Error::engine(NAME, e))
}

/// Codificador H.264 por hardware que de verdad funciona en este equipo.
pub async fn hardware_h264(ctx: &JobContext) -> Option<&'static str> {
    static FOUND: OnceCell<Option<&'static str>> = OnceCell::const_new();
    *FOUND
        .get_or_init(|| async {
            let ffmpeg = locate::find("ffmpeg", "ffmpeg")?;
            let candidates: &[&'static str] = if cfg!(target_os = "macos") {
                &["h264_videotoolbox"]
            } else {
                &["h264_nvenc", "h264_qsv", "h264_amf"]
            };
            let quiet = JobContext::new(ctx.cancel.clone(), |_| {});
            for encoder in candidates {
                let mut args = vec!["-v", "error", "-f", "lavfi", "-i", "color=s=640x360:d=0.1", "-c:v", encoder];
                args.extend(hardware_quality(encoder));
                args.extend(["-f", "null", "-"]);
                if runner::capture(NAME, &ffmpeg, &args, &quiet).await.is_ok() {
                    return Some(*encoder);
                }
            }
            None
        })
        .await
}

pub fn hardware_quality(encoder: &str) -> &'static [&'static str] {
    match encoder {
        "h264_videotoolbox" => &["-q:v", "62"],
        "h264_nvenc" => &["-preset", "p4", "-cq", "23"],
        "h264_qsv" => &["-global_quality", "23"],
        _ => &["-rc", "cqp", "-qp_i", "23", "-qp_p", "23"],
    }
}

/// Lo que admite cada contenedor de vídeo sin recodificar.
struct Rules {
    muxer: &'static str,
    video: &'static [&'static str],
    audio: &'static [&'static str],
    audio_encoder: &'static [&'static str],
    /// `None` descarta subtítulos; `Some("copy")` los copia tal cual.
    subtitles: Option<&'static str>,
    all_audio: bool,
}

fn rules(to: &str) -> Rules {
    const AAC: &[&str] = &["aac", "-b:a", "192k"];
    const MP3: &[&str] = &["libmp3lame", "-q:a", "2"];
    let r = |muxer, video, audio, audio_encoder, subtitles, all_audio| Rules {
        muxer, video, audio, audio_encoder, subtitles, all_audio,
    };
    match to {
        "mp4" => r("mp4", &["h264", "hevc", "av1", "mpeg4"], &["aac", "mp3", "ac3", "eac3", "alac"], AAC, Some("mov_text"), true),
        "mov" => r("mov", &["h264", "hevc", "prores", "mpeg4", "mjpeg"], &["aac", "mp3", "ac3", "alac", "pcm_s16le", "pcm_s24le"], AAC, Some("mov_text"), true),
        "mkv" => r("matroska", &["h264", "hevc", "av1", "vp8", "vp9", "mpeg4", "mpeg2video", "mpeg1video", "theora", "prores", "mjpeg"], &["aac", "mp3", "ac3", "eac3", "dts", "truehd", "flac", "opus", "vorbis", "mp2", "alac", "pcm_s16le", "pcm_s24le"], AAC, Some("copy"), true),
        "webm" => r("webm", &["vp8", "vp9", "av1"], &["opus", "vorbis"], &["libopus", "-b:a", "160k"], Some("webvtt"), true),
        "avi" => r("avi", &["mpeg4", "mjpeg"], &["mp3", "ac3"], MP3, None, true),
        "wmv" => r("asf", &["wmv1", "wmv2", "wmv3", "vc1"], &["wmav1", "wmav2", "wmapro"], &["wmav2", "-b:a", "192k"], None, false),
        "flv" => r("flv", &["h264", "flv1"], &["aac", "mp3"], AAC, None, false),
        "mpg" => r("vob", &["mpeg1video", "mpeg2video"], &["mp2", "mp3", "ac3"], &["mp2", "-b:a", "256k"], None, false),
        "ts" => r("mpegts", &["h264", "hevc", "mpeg2video"], &["aac", "ac3", "eac3", "mp3", "mp2"], AAC, None, true),
        _ => r("3gp", &["h264"], &["aac"], AAC, None, false),
    }
}

fn plan(p: &Probe, from: &str, to: &str, o: &Options, hw: Option<&str>) -> Result<Vec<String>> {
    let changes = Changes::default();
    if to == "gif" {
        let fps = if o.quality == Quality::Best { 20 } else { 12 };
        return gif(p, o, &changes, fps, p.duration());
    }
    if AUDIO.contains(&to) {
        return audio(p, from, to, o, &changes);
    }
    video(p, from, to, o, hw, &changes)
}

/// Lo que una edición añade a una conversión normal.
#[derive(Debug, Default)]
pub struct Changes {
    /// Filtros de imagen que van antes de reducir.
    pub filters: Vec<String>,
    /// Copiar tal cual, aunque el formato de destino sea el mismo.
    pub copy_video: bool,
    pub copy_audio: bool,
    pub audio_filter: Option<String>,
    pub mute: bool,
}

struct Args(Vec<String>);

impl Args {
    fn add<S: AsRef<str>>(&mut self, items: &[S]) -> &mut Self {
        self.0.extend(items.iter().map(|s| s.as_ref().to_string()));
        self
    }
}

fn no_video() -> Error {
    Error::Invalid("El archivo no contiene vídeo.".into())
}

/// Reduce el lado mayor. La expresión se evalúa tras girar el vídeo.
pub fn scale(max_side: Option<u32>) -> String {
    match max_side {
        Some(s) => {
            let s = s & !1;
            format!("scale=w='if(gte(iw,ih),2*trunc(min(iw,{s})/2),-2)':h='if(gte(iw,ih),-2,2*trunc(min(ih,{s})/2))'")
        }
        None => "scale=w='2*trunc(iw/2)':h='2*trunc(ih/2)'".into(),
    }
}

/// Pasa el HDR a color normal sin que quede apagado.
const TONEMAP: &str = "zscale=t=linear:npl=203,format=gbrpf32le,zscale=p=bt709,tonemap=hable:desat=0,zscale=t=bt709:m=bt709:r=tv,format=yuv420p";

/// Cadena de filtros completa: color, cambios y tamaño.
pub fn filters(v: &Stream, keep_hdr: bool, changes: &[String], max_side: Option<u32>) -> String {
    let mut chain: Vec<String> = Vec::new();
    if v.hdr() && !keep_hdr {
        chain.push(TONEMAP.into());
    }
    chain.extend_from_slice(changes);
    chain.push(scale(max_side));
    chain.join(",")
}

pub fn video(p: &Probe, from: &str, to: &str, o: &Options, hw: Option<&str>, changes: &Changes) -> Result<Vec<String>> {
    let v = p.video().ok_or_else(no_video)?;
    let r = rules(to);
    let best = o.quality == Quality::Best;
    let mut a = Args(vec![]);
    a.add(&["-map", &format!("0:{}", v.index)]);

    let eight_bit_420 = matches!(v.pix_fmt.as_str(), "yuv420p" | "yuvj420p");
    // Mismo formato significa «comprimir», así que ahí no tiene sentido copiar.
    let copy = changes.copy_video
        || o.max_side.is_none()
            && from != to
            && r.video.contains(&v.codec_name.as_str())
            && (v.codec_name != "h264" || to == "mkv" || eight_bit_420);
    let keep_hdr = v.hdr() && matches!(to, "mp4" | "mov" | "mkv");
    if copy {
        a.add(&["-c:v", "copy"]);
        if v.codec_name == "hevc" && matches!(to, "mp4" | "mov") {
            a.add(&["-tag:v", "hvc1"]); // sin esto QuickTime no lo abre
        }
    } else {
        a.add(&["-vf", &filters(v, keep_hdr, &changes.filters, o.max_side)]);
        let apple = !best && hw == Some("h264_videotoolbox");
        match to {
            _ if keep_hdr => match apple {
                true => a.add(&["-c:v", "hevc_videotoolbox", "-profile:v", "main10", "-q:v", "62"]),
                false => a.add(&["-c:v", "libx265", "-x265-params", "log-level=error", "-preset", if best { "medium" } else { "veryfast" }, "-crf", if best { "19" } else { "24" }]),
            }
            .add(if to == "mkv" { &[] } else { &["-tag:v", "hvc1"] }),
            "webm" => a.add(&["-c:v", "libvpx-vp9", "-row-mt", "1", "-b:v", "0", "-crf", if best { "24" } else { "32" }])
                .add(&["-deadline", "good", "-cpu-used", if best { "2" } else { "5" }]),
            "avi" => a.add(&["-c:v", "mpeg4", "-q:v", if best { "2" } else { "4" }]),
            "wmv" => a.add(&["-c:v", "wmv2", "-q:v", if best { "2" } else { "4" }]),
            "mpg" => a.add(&["-c:v", "mpeg2video", "-q:v", if best { "2" } else { "4" }, "-r", mpeg_rate(v)]),
            _ => match hw.filter(|_| !best) {
                Some(encoder) => a.add(&["-c:v", encoder]).add(hardware_quality(encoder)),
                None => a.add(&["-c:v", "libx264", "-preset", if best { "slow" } else { "veryfast" }, "-crf", if best { "18" } else { "23" }]),
            },
        }
        .add(&["-pix_fmt", match keep_hdr {
            false => "yuv420p",
            true if apple => "p010le",
            true => "yuv420p10le",
        }]);
    }

    let take = if changes.mute { 0 } else if r.all_audio { usize::MAX } else { 1 };
    for (i, s) in p.of("audio").take(take).enumerate() {
        a.add(&["-map", &format!("0:{}", s.index)]);
        let filter = changes.audio_filter.as_deref();
        if changes.copy_audio || filter.is_none() && r.audio.contains(&s.codec_name.as_str()) {
            a.add(&[format!("-c:a:{i}"), "copy".into()]);
        } else {
            a.add(&[format!("-c:a:{i}")]).add(&r.audio_encoder[..1]);
            a.add(&[format!("{}:{i}", r.audio_encoder[1]), r.audio_encoder[2].into()]);
            let layouts = (r.audio_encoder[0] == "libopus").then_some(OPUS_LAYOUTS);
            let chain: Vec<&str> = filter.into_iter().chain(layouts).collect();
            if !chain.is_empty() {
                a.add(&[format!("-filter:a:{i}"), chain.join(",")]);
            }
        }
    }

    if let Some(codec) = r.subtitles {
        let mut n = 0;
        for s in p.of("subtitle") {
            let text = matches!(s.codec_name.as_str(), "subrip" | "ass" | "ssa" | "mov_text" | "webvtt" | "text");
            let codec = match (codec, s.codec_name.as_str()) {
                ("copy", "mov_text") => "srt",
                ("copy", _) => "copy",
                // Los subtítulos en imagen (DVD, Blu-ray) no se pueden pasar a texto.
                (_, _) if !text => continue,
                (codec, _) => codec,
            };
            a.add(&["-map".into(), format!("0:{}", s.index), format!("-c:s:{n}"), codec.into()]);
            n += 1;
        }
    }

    if matches!(to, "mp4" | "mov") {
        a.add(&["-movflags", "+faststart"]);
    }
    a.add(&["-f", r.muxer]);
    Ok(a.0)
}

/// libopus rechaza algunas distribuciones de canales, como 5.1 lateral.
const OPUS_LAYOUTS: &str = "aformat=channel_layouts=7.1|5.1|stereo|mono";

pub fn audio(p: &Probe, from: &str, to: &str, o: &Options, changes: &Changes) -> Result<Vec<String>> {
    let s = p.of("audio").next().ok_or_else(|| Error::Invalid("El archivo no contiene audio.".into()))?;
    let best = o.quality == Quality::Best;
    let codec = s.codec_name.as_str();
    let mut a = Args(vec![]);
    a.add(&["-map", &format!("0:{}", s.index)]);

    let (muxer, copyable): (&str, &[&str]) = match to {
        "mp3" => ("mp3", &["mp3"]),
        "m4a" => ("ipod", &["aac", "alac"]),
        "wav" => ("wav", &["pcm_s16le", "pcm_s24le", "pcm_f32le"]),
        "flac" => ("flac", &["flac"]),
        "ogg" => ("ogg", &["vorbis"]),
        "opus" => ("opus", &["opus"]),
        "aiff" => ("aiff", &["pcm_s16be", "pcm_s24be"]),
        "wma" => ("asf", &["wmav1", "wmav2"]),
        _ => ("ac3", &["ac3"]),
    };
    let filter = changes.audio_filter.as_deref();
    if changes.copy_audio || filter.is_none() && from != to && copyable.contains(&codec) {
        a.add(&["-c:a", "copy"]);
    } else {
        let lossless = codec.starts_with("pcm_") || matches!(codec, "flac" | "alac" | "truehd");
        let deep = lossless && (s.bits_per_raw_sample.parse().unwrap_or(16) > 16 || s.sample_fmt.starts_with("flt"));
        match to {
            "mp3" => a.add(&["-c:a", "libmp3lame", "-q:a", if best { "0" } else { "2" }]),
            "m4a" => a.add(&["-c:a", "aac", "-b:a", if best { "256k" } else { "192k" }]),
            "wav" => a.add(&["-c:a", if deep { "pcm_s24le" } else { "pcm_s16le" }]),
            "aiff" => a.add(&["-c:a", if deep { "pcm_s24be" } else { "pcm_s16be" }]),
            "flac" => {
                a.add(&["-c:a", "flac", "-compression_level", if best { "12" } else { "5" }]);
                // Desde un formato con pérdida, guardar 24 bits solo infla el archivo.
                if deep { &mut a } else { a.add(&["-sample_fmt", "s16"]) }
            }
            "ogg" => a.add(&["-c:a", "libvorbis", "-q:a", if best { "8" } else { "6" }]),
            "opus" => a.add(&["-c:a", "libopus", "-b:a", if best { "192k" } else { "128k" }]),
            "wma" => a.add(&["-c:a", "wmav2", "-b:a", "192k"]),
            _ => a.add(&["-c:a", "ac3", "-b:a", if s.channels > 2 { "448k" } else { "192k" }]),
        };
        let layouts = (to == "opus").then_some(OPUS_LAYOUTS);
        let chain: Vec<&str> = filter.into_iter().chain(layouts).collect();
        if !chain.is_empty() {
            a.add(&["-af", &chain.join(",")]);
        }
    }
    if let (Some(cover), "mp3" | "m4a" | "flac") = (p.cover(), to) {
        a.add(&["-map", &format!("0:{}", cover.index), "-c:v", "copy", "-disposition:v:0", "attached_pic"]);
    }
    a.add(&["-f", muxer]);
    Ok(a.0)
}

pub fn gif(p: &Probe, o: &Options, changes: &Changes, fps: u32, seconds: Option<f64>) -> Result<Vec<String>> {
    let v = p.video().ok_or_else(no_video)?;
    if seconds.is_some_and(|d| d > MAX_GIF_SECONDS) {
        return Err(Error::Invalid("Un GIF puede durar como mucho 3 minutos. Recorta antes el vídeo.".into()));
    }
    let side = if o.quality == Quality::Best { 960 } else { 640 };
    let filter = format!(
        "[0:{}]fps={fps},{}:flags=lanczos,split[a][b];[a]palettegen=stats_mode=diff[p];[b][p]paletteuse=dither=bayer:bayer_scale=4",
        v.index,
        filters(v, false, &changes.filters, Some(o.max_side.unwrap_or(side)))
    );
    Ok(["-filter_complex", &filter, "-an", "-f", "gif"].map(String::from).to_vec())
}

/// MPEG-2 solo admite unas frecuencias concretas: se elige la más cercana.
fn mpeg_rate(rate: &Stream) -> &'static str {
    const RATES: &[(f64, &str)] = &[
        (23.976, "24000/1001"), (24.0, "24"), (25.0, "25"), (29.97, "30000/1001"),
        (30.0, "30"), (50.0, "50"), (59.94, "60000/1001"), (60.0, "60"),
    ];
    let fps = rate.fps().unwrap_or(25.0);
    RATES.iter().min_by(|a, b| (a.0 - fps).abs().total_cmp(&(b.0 - fps).abs())).unwrap().1
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stream(index: usize, kind: &str, codec: &str) -> Stream {
        Stream {
            index,
            codec_type: kind.into(),
            codec_name: codec.into(),
            pix_fmt: "yuv420p".into(),
            avg_frame_rate: "30/1".into(),
            ..Default::default()
        }
    }
    fn args(streams: Vec<Stream>, from: &str, to: &str, o: Options) -> String {
        let p = Probe { streams, format: Container { duration: Some("10".into()), start_time: None } };
        plan(&p, from, to, &o, Some("h264_videotoolbox")).unwrap().join(" ")
    }
    fn h264_aac() -> Vec<Stream> {
        vec![stream(0, "video", "h264"), stream(1, "audio", "aac")]
    }

    #[test]
    fn copia_cuando_los_codecs_ya_valen() {
        let a = args(h264_aac(), "mkv", "mp4", Options::default());
        assert!(a.contains("-c:v copy") && a.contains("-c:a:0 copy"), "{a}");
    }

    #[test]
    fn recodifica_solo_la_pista_que_no_vale() {
        let a = args(vec![stream(0, "video", "h264"), stream(1, "audio", "opus")], "mkv", "mp4", Options::default());
        assert!(a.contains("-c:v copy") && a.contains("-c:a:0 aac -b:a:0 192k"), "{a}");
    }

    #[test]
    fn no_copia_al_comprimir_redimensionar_o_con_color_de_10_bits() {
        assert!(args(h264_aac(), "mp4", "mp4", Options::default()).contains("h264_videotoolbox"));
        let small = Options { max_side: Some(1280), ..Default::default() };
        assert!(args(h264_aac(), "mkv", "mp4", small).contains("min(iw,1280)"));
        let mut deep = h264_aac();
        deep[0].pix_fmt = "yuv420p10le".into();
        assert!(!args(deep, "mkv", "mp4", Options::default()).contains("-c:v copy"));
    }

    #[test]
    fn maxima_calidad_usa_la_cpu() {
        let best = Options { quality: Quality::Best, ..Default::default() };
        assert!(args(h264_aac(), "avi", "avi", best.clone()).contains("mpeg4"));
        assert!(args(h264_aac(), "mp4", "mp4", best).contains("libx264 -preset slow -crf 18"));
    }

    #[test]
    fn subtitulos_de_texto_se_convierten_y_los_de_imagen_se_omiten() {
        let mut s = h264_aac();
        s.push(stream(2, "subtitle", "subrip"));
        s.push(stream(3, "subtitle", "hdmv_pgs_subtitle"));
        let a = args(s, "mkv", "mp4", Options::default());
        assert!(a.contains("-map 0:2 -c:s:0 mov_text") && !a.contains("0:3"), "{a}");
    }

    #[test]
    fn extraer_audio_copia_si_puede_y_avisa_si_no_hay() {
        assert!(args(h264_aac(), "mp4", "m4a", Options::default()).contains("-c:a copy"));
        let mute = Probe { streams: vec![stream(0, "video", "h264")], ..Default::default() };
        assert!(plan(&mute, "mp4", "mp3", &Options::default(), None).is_err());
    }

    #[test]
    fn frecuencias_de_mpeg() {
        let rate = |r: &str| mpeg_rate(&Stream { avg_frame_rate: r.into(), ..Default::default() });
        assert_eq!(rate("15/1"), "24000/1001");
        assert_eq!(rate("30000/1001"), "30000/1001");
        assert_eq!(rate("0/0"), "25");
    }

    #[test]
    fn el_hdr_se_conserva_o_se_adapta() {
        let mut s = h264_aac();
        s[0].codec_name = "hevc".into();
        s[0].color_transfer = "arib-std-b67".into();
        let small = Options { max_side: Some(1280), ..Default::default() };
        let a = args(s.clone(), "mov", "mp4", small.clone());
        assert!(a.contains("hevc_videotoolbox") && a.contains("p010le") && a.contains("hvc1") && !a.contains("tonemap"), "{a}");
        assert!(args(s, "mov", "avi", small).contains("tonemap"));
    }
}
