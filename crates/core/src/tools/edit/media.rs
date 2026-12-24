//! Vídeo y audio.

use super::{Crop, Edits, Sound, invalid, megabytes};
use crate::{
    Error, JobContext, Options, Quality, Result,
    engines::ffmpeg::{self, Changes, NAME, Probe, Stream},
    formats::{Category, Format},
    locate, runner,
};
use std::path::{Path, PathBuf};
use tokio::task::JoinSet;

/// Nivel sonoro de destino (EBU R128), habitual en pódcast y móviles.
const LOUDNESS: f64 = -16.0;
/// Pico máximo, en decibelios.
const PEAK: f64 = -1.5;
/// Hasta dónde se deja actuar al limitador antes de que se note.
const MAX_LIMITING: f64 = 6.0;
/// Bits por píxel con los que H.264 aún se ve bien; por debajo se reduce el tamaño.
const BITS_PER_PIXEL: f64 = 0.025;
const SIDES: &[u32] = &[3840, 2560, 1920, 1280, 960, 640, 480, 320];
const MIN_VIDEO_KBPS: f64 = 40.0;

fn strings<S: ToString>(items: impl IntoIterator<Item = S>) -> Vec<String> {
    items.into_iter().map(|s| s.to_string()).collect()
}

/// El tramo que se conserva.
#[derive(Debug, Clone, Copy)]
struct Span {
    start: f64,
    /// `None` llega hasta el final.
    end: Option<f64>,
    seconds: Option<f64>,
}

impl Span {
    fn new(e: &Edits, duration: Option<f64>) -> Result<Self> {
        let start = e.start.unwrap_or(0.0);
        let end = e.end.filter(|end| duration.is_none_or(|d| *end < d - 0.02));
        let last = end.or(duration);
        if last.is_some_and(|last| last - start < 0.05) {
            return Err(invalid("El recorte se queda sin duración."));
        }
        Ok(Self { start, end, seconds: last.map(|last| last - start) })
    }

    fn whole(&self) -> bool {
        self.start < 0.02 && self.end.is_none()
    }

    /// Opciones de lectura para empezar y acabar donde toca.
    fn input(&self) -> Vec<String> {
        let mut a = Vec::new();
        if self.start >= 0.02 {
            a.extend(strings(["-ss".into(), format!("{:.6}", self.start)]));
        }
        if let (Some(_), Some(seconds)) = (self.end, self.seconds) {
            a.extend(strings(["-t".into(), format!("{seconds:.6}")]));
        }
        a
    }
}

pub async fn edit(path: &Path, format: &'static Format, kind: Category, e: &Edits, dir: &Path, ctx: &JobContext) -> Result<(PathBuf, &'static str)> {
    let p = ffmpeg::probe(path, ctx).await?;
    let span = Span::new(e, p.duration())?;
    if let Some(limit) = e.max_bytes {
        let only_size = *e == Edits { max_bytes: e.max_bytes, quality: e.quality, lossless: e.lossless, ..Default::default() };
        if only_size && path.metadata()?.len() <= limit {
            return Err(invalid(format!("El archivo ya ocupa menos de {}.", megabytes(limit))));
        }
    }
    // Medir el volumen es rápido frente a comprimir: un quinto del avance.
    let level = e.sound == Sound::Level && e.gif.is_none();
    let audio_filter = if level { Some(leveling(path, &p, span, &ctx.part(0, 5)).await?) } else { None };
    let rest = ctx.clone();
    let ctx = if level { &JobContext::new(ctx.cancel.clone(), move |v| rest.progress(0.2 + v * 0.8)) } else { ctx };
    let audio_filter = match (audio_filter, tempo(e.speed)) {
        (Some(level), Some(tempo)) => Some(format!("{level},{tempo}")),
        (level, tempo) => level.or(tempo),
    };
    let mut filters = filters(e);
    if e.speed != 1.0 {
        filters.push(format!("setpts=PTS/{}", e.speed));
        // Al acelerar sobran fotogramas: se dejan los que tenía por segundo.
        if let Some(fps) = p.video().and_then(Stream::fps).filter(|_| e.speed > 1.0 && e.gif.is_none()) {
            filters.push(format!("fps={fps:.5}"));
        }
    }
    let changes = Changes { filters, audio_filter, mute: e.sound == Sound::Mute, ..Default::default() };
    let job = Job { path, p: &p, e, span, dir, ctx };
    match (kind, e.max_bytes) {
        (Category::Audio, Some(limit)) => job.small_audio(format.id, limit, changes).await,
        (Category::Audio, None) => job.audio(format, changes).await,
        (_, _) if e.gif.is_some() => job.gif(changes).await,
        (_, Some(limit)) => job.small_video(limit, changes).await,
        _ => job.video(format, changes).await,
    }
}

/// Cambia el ritmo sin cambiar el tono. De más del doble en un solo paso, se
/// saltaría trozos de sonido.
fn tempo(speed: f64) -> Option<String> {
    match speed {
        1.0 => None,
        s if s > 2.0 => Some(format!("atempo=2,atempo={}", s / 2.0)),
        s if s < 0.5 => Some(format!("atempo=0.5,atempo={}", s / 0.5)),
        s => Some(format!("atempo={s}")),
    }
}

fn filters(e: &Edits) -> Vec<String> {
    let mut f = Vec::new();
    match e.turn() {
        90 => f.push("transpose=1".into()),
        180 => f.push("hflip,vflip".into()),
        270 => f.push("transpose=2".into()),
        _ => {}
    }
    if e.mirror {
        f.push("hflip".into());
    }
    if let Some(Crop { x, y, w, h }) = e.crop {
        f.push(format!("crop=w='max(2,2*trunc(iw*{w:.6}/2))':h='max(2,2*trunc(ih*{h:.6}/2))':x='iw*{x:.6}':y='ih*{y:.6}'"));
    }
    f
}

struct Job<'a> {
    path: &'a Path,
    p: &'a Probe,
    e: &'a Edits,
    span: Span,
    dir: &'a Path,
    ctx: &'a JobContext,
}

impl Job<'_> {
    fn options(&self) -> Options {
        Options { quality: self.e.quality, max_side: self.e.max_side, ..Default::default() }
    }

    fn metadata(&self) -> Vec<String> {
        let mut a = if self.e.clean { strings(["-map_metadata", "-1", "-map_chapters", "-1", "-fflags", "+bitexact"]) } else { vec![] };
        if self.e.speed != 1.0 {
            // Los subtítulos y los capítulos seguirían a la velocidad de antes.
            a.extend(strings(["-sn", "-map_chapters", "-1"]));
        }
        a
    }

    /// Lo que durará el resultado.
    fn seconds(&self) -> Option<f64> {
        self.span.seconds.map(|s| s / self.e.speed)
    }

    async fn run(&self, before: Vec<String>, args: Vec<String>, output: &Path, ctx: &JobContext) -> Result<()> {
        let mut args = args;
        // Las opciones de salida van antes del formato, que es lo último.
        let at = args.len().saturating_sub(2);
        args.splice(at..at, self.metadata());
        ffmpeg::run(&before, self.path, &args, output, self.seconds(), ctx).await
    }

    async fn audio(&self, format: &'static Format, mut changes: Changes) -> Result<(PathBuf, &'static str)> {
        if changes.mute {
            return Err(invalid("Un audio sin sonido no se puede guardar."));
        }
        // Un MP4 sin imagen se guarda como audio.
        let to = if format.category == Category::Audio { format.id } else { "m4a" };
        let codec = self.p.sound().map(|s| s.codec_name.as_str()).unwrap_or_default();
        // En FLAC se recorta mejor recomprimiendo, y tampoco pierde nada.
        changes.copy_audio = changes.audio_filter.is_none() && to == format.id && (self.span.whole() || codec != "flac");
        let out = self.dir.join(format!("out.{to}"));
        let args = ffmpeg::audio(self.p, format.id, to, &self.options(), &changes)?;
        self.run(self.span.input(), self.without_cover(args), &out, self.ctx).await?;
        Ok((out, to))
    }

    /// La carátula también es un metadato.
    fn without_cover(&self, mut args: Vec<String>) -> Vec<String> {
        if self.e.clean
            && let Some(at) = args.iter().position(|a| a == "-disposition:v:0")
        {
            args.drain(at - 4..at + 2);
        }
        args
    }

    async fn gif(&self, changes: Changes) -> Result<(PathBuf, &'static str)> {
        // Se cogen antes de cambiar la velocidad, para que al final sean los pedidos.
        let fps = (self.e.gif.unwrap_or(12) as f64 / self.e.speed).round().clamp(1.0, 50.0) as u32;
        let out = self.dir.join("out.gif");
        let args = ffmpeg::gif(self.p, &self.options(), &changes, fps, self.seconds())?;
        self.run(self.span.input(), args, &out, self.ctx).await?;
        Ok((out, "gif"))
    }

    async fn video(&self, format: &'static Format, mut changes: Changes) -> Result<(PathBuf, &'static str)> {
        let v = self.p.video().ok_or_else(|| invalid("El archivo no contiene vídeo."))?;
        let out = self.dir.join(format!("out.{}", format.id));
        let turn = self.e.turn();
        // En MP4 y MOV el giro puede ir como una etiqueta, sin tocar la imagen.
        let tag = turn != 0 && matches!(format.id, "mp4" | "mov");
        let only_turn = Edits { turn: 0, ..self.e.clone() };
        let redraws = if tag { only_turn.redraws() } else { self.e.redraws() };

        let key = if self.span.start < 0.02 { Some(Key::default()) } else { self.key_before(v).await? };
        let half_frame = 0.5 / v.fps().unwrap_or(25.0);
        let clean_cut = key.is_some_and(|k| self.e.lossless || self.span.start - k.shown <= half_frame);

        if !redraws && clean_cut {
            let key = key.expect("comprobado");
            let mut copy = Changes { copy_video: true, copy_audio: changes.audio_filter.is_none(), ..changes };
            let (mut before, after) = self.cut(key, true);
            if tag {
                before.extend(strings([format!("-display_rotation:{}", v.index), (v.rotation() - turn).to_string()]));
            }
            let mut args = ffmpeg::video(self.p, format.id, format.id, &Options::default(), None, &copy)?;
            let at = args.len() - 2;
            args.splice(at..at, after);
            match self.run(before, args, &out, self.ctx).await {
                Ok(()) => return Ok((out, format.extensions[0])),
                Err(e @ Error::Cancelled) => return Err(e),
                // Algunas mezclas raras no se pueden copiar: se recomprime.
                Err(_) => {
                    (copy.copy_video, copy.copy_audio) = (false, false);
                    changes = copy;
                }
            }
        }
        let hw = ffmpeg::hardware_h264(self.ctx).await;
        let (before, after) = self.cut(key.unwrap_or_default(), false);
        let mut args = ffmpeg::video(self.p, format.id, format.id, &self.options(), hw, &changes)?;
        let at = args.len() - 2;
        args.splice(at..at, after);
        self.run(before, args, &out, self.ctx).await?;
        Ok((out, format.extensions[0]))
    }

    /// Salta cerca de `key` y descarta lo que haya antes del comienzo. Saltar solo
    /// al leer no basta: en MKV y AVI se acaba en un punto anterior, y las
    /// pistas que se copian empezarían antes que las demás.
    fn cut(&self, key: Key, copy: bool) -> (Vec<String>, Vec<String>) {
        if self.span.whole() {
            return (vec![], vec![]);
        }
        // Al copiar cuenta cuándo se decodifica, que puede ser antes de verse.
        // La salida se cuenta ya con la velocidad cambiada. Al copiar siempre es 1.
        let speed = self.e.speed;
        let start = if copy { key.decoded } else { self.span.start };
        let seek = (key.decoded - 1.0).max(0.0);
        let before = if seek > 0.0 { strings(["-ss".into(), format!("{seek:.6}")]) } else { vec![] };
        let mut after = Vec::new();
        if start >= 0.02 {
            after.extend(strings(["-ss".into(), format!("{:.6}", (start - seek - 0.002) / speed)]));
        }
        if let Some(end) = self.span.end {
            // Contar desde que se ve evita que se cuelen fotogramas de más al final.
            let shown = if copy { key.shown } else { start };
            after.extend(strings(["-t".into(), format!("{:.6}", (end - shown) / speed)]));
        }
        (before, after)
    }

    /// Último fotograma completo hasta el comienzo del recorte: solo desde uno
    /// de ellos se puede cortar sin recomprimir.
    async fn key_before(&self, v: &Stream) -> Result<Option<Key>> {
        // Los formatos sin índice (TS, MPEG) caen después: se busca más atrás.
        for back in [0.0, 12.0] {
            if let Some(key) = self.key_within(v, back).await? {
                return Ok(Some(key));
            }
        }
        Ok(None)
    }

    async fn key_within(&self, v: &Stream, back: f64) -> Result<Option<Key>> {
        let (start, zero) = (self.span.start, self.p.start_time());
        let mut args: Vec<std::ffi::OsString> = strings([
            "-v".into(), "error".into(), "-protocol_whitelist".into(), "file".into(), "-select_streams".into(), v.index.to_string(),
            "-read_intervals".into(), format!("{:.6}%{:.6}", (start - back).max(0.0) + zero, start + zero + 0.1),
            "-show_entries".into(), "packet=pts_time,dts_time,flags".into(), "-of".into(), "csv=p=0".to_string(),
        ])
        .into_iter()
        .map(Into::into)
        .collect();
        args.push(ffmpeg::file_url(self.path));
        let packets = runner::capture(NAME, &locate::require("ffmpeg", "ffprobe")?, &args, self.ctx).await?;
        let delay = v.has_b_frames as f64 / v.fps().unwrap_or(25.0);
        Ok(last_key(&packets, zero, start, delay))
    }

    async fn small_audio(&self, from: &'static str, limit: u64, changes: Changes) -> Result<(PathBuf, &'static str)> {
        let seconds = self.seconds().ok_or_else(|| invalid("No se sabe cuánto dura el audio."))?;
        let to = match from {
            "mp3" | "opus" => from,
            _ => "m4a",
        };
        let out = self.dir.join(format!("out.{to}"));
        let mut kbps = (limit as f64 * 8.0 / seconds / 1000.0 * 0.97 - 1.0).min(256.0);
        for attempt in 0..3 {
            if to == "mp3" {
                // Solo admite estos valores.
                const RATES: &[f64] = &[32., 40., 48., 56., 64., 80., 96., 112., 128., 160., 192., 224., 256.];
                kbps = RATES.iter().rev().copied().find(|r| *r <= kbps).unwrap_or(0.0);
            }
            if kbps < 24.0 {
                return Err(too_small(24.0, seconds));
            }
            let index = self.p.sound().expect("comprobado al reconocerlo").index;
            let mut args = strings(["-map".into(), format!("0:{index}"), "-b:a".into(), format!("{kbps:.0}k")]);
            args.extend(strings(["-c:a", match to { "mp3" => "libmp3lame", "opus" => "libopus", _ => "aac" }]));
            args.extend(strings(["-ac", if kbps < 56.0 { "1" } else { "2" }]));
            if let Some(filter) = &changes.audio_filter {
                args.extend(strings(["-af", filter]));
            }
            args.extend(strings(["-f", if to == "m4a" { "ipod" } else { to }]));
            self.run(self.span.input(), args, &out, self.ctx).await?;
            let size = out.metadata()?.len();
            if size <= limit {
                break;
            }
            if attempt == 2 {
                return Err(too_small(kbps, seconds));
            }
            kbps *= (limit as f64 / size as f64 * 0.97).min(0.95);
        }
        Ok((out, to))
    }

    /// Reparte los bits que caben. Primero por hardware, que es rápido pero con
    /// pocos bits se pasa; si no cabe, por CPU en dos pasadas.
    async fn small_video(&self, limit: u64, changes: Changes) -> Result<(PathBuf, &'static str)> {
        let v = self.p.video().ok_or_else(|| invalid("El archivo no contiene vídeo."))?;
        let seconds = self.seconds().ok_or_else(|| invalid("No se sabe cuánto dura el vídeo."))?;
        let total = (limit as f64 * 8.0 / 1000.0 - 100.0).max(0.0) / seconds * 0.98;
        let audio = self.p.sound().filter(|_| !changes.mute);
        let audio_kbps = match total {
            _ if audio.is_none() => 0.0,
            t if t < 300.0 => 32.0,
            t if t < 700.0 => 64.0,
            t if t < 1500.0 => 96.0,
            _ => 128.0,
        };
        let mut kbps = total - audio_kbps;
        if kbps < MIN_VIDEO_KBPS {
            return Err(too_small(MIN_VIDEO_KBPS + audio_kbps, seconds));
        }
        // Más bits que el original no lo mejoran.
        let original = self.path.metadata()?.len() as f64 * 8.0 / 1000.0 / self.p.duration().unwrap_or(seconds) * self.e.speed.max(1.0);
        kbps = kbps.min(original.max(MIN_VIDEO_KBPS));

        let side = self.side_for(v, kbps);
        let key = if self.span.start < 0.02 { None } else { self.key_before(v).await? };
        let (before, after) = self.cut(key.unwrap_or_default(), false);
        let mut base = strings(["-map".into(), format!("0:{}", v.index), "-vf".into(), ffmpeg::filters(v, false, &changes.filters, side)]);
        base.extend(after);
        let mut sound = Vec::new();
        if let Some(s) = audio {
            sound.extend(strings(["-map".into(), format!("0:{}", s.index), "-c:a".into(), "aac".into(), "-b:a".into(), format!("{audio_kbps:.0}k")]));
            sound.extend(strings(["-ac", if audio_kbps < 48.0 { "1" } else { "2" }]));
            if let Some(filter) = &changes.audio_filter {
                sound.extend(strings(["-af", filter]));
            }
        }
        let end = strings(["-pix_fmt", "yuv420p", "-movflags", "+faststart", "-f", "mp4"]);
        let out = self.dir.join("out.mp4");
        let fits = |f: &Path| Ok::<_, Error>(f.metadata()?.len() <= limit);
        let rate = |kbps: f64| strings(["-b:v".into(), format!("{kbps:.0}k")]);
        let best = self.e.quality == Quality::Best;

        if let Some(encoder) = ffmpeg::hardware_h264(self.ctx).await.filter(|_| !best) {
            let args = [base.clone(), strings(["-c:v", encoder]), rate(kbps), sound.clone(), end.clone()].concat();
            self.run(before.clone(), args, &out, self.ctx).await?;
            if fits(&out)? {
                return Ok((out, "mp4"));
            }
        }
        for attempt in 0..3 {
            let pass = |n: &str| {
                let x264 = strings(["-c:v", "libx264", "-preset", if best { "medium" } else { "veryfast" }, "-pass", n, "-passlogfile", "pase"]);
                [base.clone(), x264, rate(kbps)].concat()
            };
            let first = [pass("1"), strings(["-an", "-f", "null"])].concat();
            ffmpeg::run(&before, self.path, &first, &self.dir.join("nada"), self.seconds(), &self.ctx.part(0, 2)).await?;
            let second = [pass("2"), sound.clone(), end.clone()].concat();
            self.run(before.clone(), second, &out, &self.ctx.part(1, 2)).await?;
            if fits(&out)? {
                return Ok((out, "mp4"));
            }
            if attempt < 2 {
                kbps *= (limit as f64 / out.metadata()?.len() as f64 * 0.98).min(0.96);
            }
        }
        Err(too_small(MIN_VIDEO_KBPS * 2.0 + audio_kbps, seconds))
    }

    /// Lado mayor con el que `kbps` aún dan buena imagen.
    fn side_for(&self, v: &Stream, kbps: f64) -> Option<u32> {
        let (mut w, mut h) = v.display_size();
        if self.e.turn() % 180 != 0 {
            (w, h) = (h, w);
        }
        if let Some(c) = self.e.crop {
            (_, _, w, h) = c.pixels(w, h);
        }
        let side = w.max(h).min(self.e.max_side.unwrap_or(u32::MAX)) as f64;
        let ratio = w.min(h) as f64 / w.max(h).max(1) as f64;
        let pixels = kbps * 1000.0 / v.fps().unwrap_or(30.0) / BITS_PER_PIXEL;
        let ideal = (pixels / ratio.max(0.01)).sqrt();
        if ideal >= side {
            return self.e.max_side;
        }
        SIDES.iter().copied().find(|s| *s as f64 <= ideal).or(Some(320)).map(|s| s.min(side as u32))
    }
}

fn too_small(kbps: f64, seconds: f64) -> Error {
    let bytes = (kbps * 1000.0 / 8.0 * seconds / 0.95) as u64 + 15_000;
    invalid(format!("No cabe en ese tamaño: hacen falta al menos {}. También puedes recortarlo.", megabytes(bytes)))
}

/// Un fotograma completo: cuándo se ve y cuándo se decodifica.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
struct Key {
    shown: f64,
    decoded: f64,
}

/// Líneas como «4.000000,3.920000,K__». MKV no dice cuándo se decodifica: se
/// estima con `delay`.
fn last_key(packets: &str, zero: f64, start: f64, delay: f64) -> Option<Key> {
    let time = |t: &str| t.parse::<f64>().ok().map(|t| (t - zero).max(0.0));
    packets
        .lines()
        .filter_map(|l| {
            let mut parts = l.split(',');
            let (pts, dts, flags) = (time(parts.next()?), time(parts.next()?), parts.next()?);
            let shown = pts.or(dts).filter(|_| flags.starts_with('K'))?;
            Some(Key { shown, decoded: dts.unwrap_or((shown - delay).max(0.0)).min(shown) })
        })
        .filter(|k| k.shown <= start + 0.001)
        .max_by(|a, b| a.shown.total_cmp(&b.shown))
}

/// Mide el tramo y calcula una ganancia fija, que respeta las diferencias entre
/// partes suaves y fuertes. El limitador solo recorta picos sueltos.
async fn leveling(path: &Path, p: &Probe, span: Span, ctx: &JobContext) -> Result<String> {
    let sound = p.sound().ok_or_else(|| invalid("El archivo no tiene sonido."))?;
    let mut cmd = runner::command(&locate::require("ffmpeg", "ffmpeg")?);
    cmd.args(["-hide_banner", "-loglevel", "error", "-nostats"]).args(span.input());
    cmd.args(["-protocol_whitelist", "file", "-i"]).arg(ffmpeg::file_url(path));
    cmd.args(["-map", &format!("0:{}", sound.index), "-af", "ebur128=metadata=1:peak=true,ametadata=print:file=-", "-f", "null", "-"]);
    let (mut loudness, mut peak) = (f64::NEG_INFINITY, 0.0f64);
    runner::run(NAME, cmd, ctx, |line| {
        if let Some(v) = line.strip_prefix("lavfi.r128.I=") {
            loudness = v.parse().unwrap_or(loudness);
        } else if let Some(v) = line.strip_prefix("lavfi.r128.true_peak=") {
            peak = v.parse().unwrap_or(peak).max(peak);
        } else if let (Some((_, t)), Some(total)) = (line.split_once("pts_time:"), span.seconds) {
            ctx.progress((t.trim().parse().unwrap_or(0.0) / total) as f32);
        }
    })
    .await?;
    // −70 es el suelo de la medida: silencio.
    if loudness <= -69.0 || peak <= 0.0 {
        return Err(invalid("No hay sonido que ajustar: está en silencio."));
    }
    let gain = gain(loudness, 20.0 * peak.log10());
    Ok(format!("volume={gain:.2}dB,alimiter=limit={:.4}:level=0:attack=5:release=60", 10f64.powf(PEAK / 20.0)))
}

fn gain(loudness: f64, peak: f64) -> f64 {
    (LOUDNESS - loudness).min(PEAK - peak + MAX_LIMITING)
}

pub async fn frame(path: &Path, at: f64, side: u32, dir: &Path, ctx: &JobContext) -> Result<PathBuf> {
    let p = ffmpeg::probe(path, ctx).await?;
    let v = p.video().ok_or_else(|| invalid("El archivo no contiene vídeo."))?;
    let at = p.duration().map_or(at, |d| at.min(d - 0.1)).max(0.0);
    one_frame(path, v, at, side, true, &dir.join("fotograma.jpg"), ctx).await?;
    Ok(dir.join("fotograma.jpg"))
}

async fn one_frame(path: &Path, v: &Stream, at: f64, side: u32, exact: bool, out: &Path, ctx: &JobContext) -> Result<()> {
    let mut before = strings(["-ss".into(), format!("{at:.3}")]);
    if !exact {
        before.extend(strings(["-noaccurate_seek", "-skip_frame", "nokey"]));
    }
    let filter = ffmpeg::filters(v, false, &[], Some(side));
    let args = strings(["-map".into(), format!("0:{}", v.index), "-vf".into(), filter, "-frames:v".into(), "1".into(), "-q:v".into(), "4".into(), "-update".into(), "1".into(), "-f".into(), "image2".to_string()]);
    ffmpeg::run(&before, path, &args, out, None, ctx).await
}

pub async fn strip(path: &Path, count: usize, dir: &Path, ctx: &JobContext) -> Result<Vec<Vec<u8>>> {
    let p = ffmpeg::probe(path, ctx).await?;
    let Some(v) = p.video() else {
        let index = p.sound().ok_or_else(|| invalid("El archivo no contiene sonido."))?.index;
        let out = dir.join("onda.png");
        let filter = format!("[0:{index}]aformat=channel_layouts=mono,showwavespic=s=1600x120:colors=white:scale=sqrt");
        ffmpeg::run(&[], path, &strings(["-filter_complex", &filter, "-frames:v", "1", "-update", "1", "-f", "image2"]), &out, None, ctx).await?;
        return Ok(vec![std::fs::read(out)?]);
    };
    let duration = p.duration().unwrap_or(0.0);
    let mut frames = vec![Vec::new(); count];
    let mut set = JoinSet::new();
    for (n, slot) in (0..count).map(|n| (n, (n as f64 + 0.5) / count as f64)) {
        while set.len() >= 4 {
            let (n, image) = set.join_next().await.expect("hay tareas").map_err(|e| Error::engine(NAME, e))?;
            frames[n] = image;
        }
        let (path, v, out, ctx) = (path.to_path_buf(), v.clone(), dir.join(format!("{n}.jpg")), ctx.clone());
        set.spawn(async move {
            // Cerca del final puede no haber fotograma: queda un hueco.
            for exact in [false, true] {
                if one_frame(&path, &v, slot * duration, 160, exact, &out, &ctx).await.is_ok()
                    && let Ok(image) = std::fs::read(&out)
                {
                    return (n, image);
                }
            }
            (n, Vec::new())
        });
    }
    for (n, image) in set.join_all().await {
        frames[n] = image;
    }
    ctx.check()?;
    Ok(frames)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elige_el_fotograma_clave_anterior() {
        let packets = "1.5,1.5,K__\n3.5,3.25,K__\n3.75,3.5,___\n5.5,N/A,K__\n";
        assert_eq!(last_key(packets, 1.5, 3.0, 0.25), Some(Key { shown: 2.0, decoded: 1.75 }));
        assert_eq!(last_key(packets, 1.5, 4.0, 0.25), Some(Key { shown: 4.0, decoded: 3.75 }));
        assert_eq!(last_key("N/A,N/A,K__\n", 0.0, 4.0, 0.0), None);
    }

    #[test]
    fn la_ganancia_respeta_los_picos() {
        assert_eq!(gain(-26.0, -20.0), 10.0);
        assert_eq!(gain(-10.0, -1.0), -6.0);
        // Muy flojo pero con un pico alto: sube lo que admite el limitador.
        assert_eq!(gain(-40.0, -3.0), 7.5);
    }

    #[test]
    fn el_tramo_se_valida() {
        let e = |start, end| Edits { start, end, ..Default::default() };
        assert!(Span::new(&e(None, Some(9.99)), Some(10.0)).unwrap().whole());
        assert_eq!(Span::new(&e(Some(2.0), Some(5.0)), Some(10.0)).unwrap().seconds, Some(3.0));
        assert!(Span::new(&e(Some(12.0), None), Some(10.0)).is_err());
        assert!(Span::new(&e(Some(5.0), Some(5.0)), Some(10.0)).is_err());
    }
}
