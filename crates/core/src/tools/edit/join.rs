//! Une varios vídeos, o varios audios, en uno solo.

use super::{Edits, Request, editable, info, invalid, run};
use crate::{
    Error, JobContext, Result,
    convert::Converter,
    engines::ffmpeg::{self, Probe},
    formats::Category,
    output,
};
use std::{fs, path::{Path, PathBuf}, sync::Arc};

struct Part {
    path: PathBuf,
    probe: Probe,
}

impl Part {
    fn seconds(&self) -> Result<f64> {
        self.probe.duration().ok_or_else(|| invalid("No se sabe cuánto dura uno de los archivos."))
    }

    fn text(&self) -> Result<String> {
        ffmpeg::file_url(&self.path).into_string().ok().filter(|p| !p.contains('\n')).ok_or_else(|| invalid("El nombre de uno de los archivos no se puede leer."))
    }
}

/// En el orden recibido, con los cambios de cada uno ya aplicados. Si todos son
/// iguales por dentro, no se recomprime nada.
pub async fn join(converter: &Arc<Converter>, requests: &[Request], out_dir: &Path, ctx: &JobContext) -> Result<Vec<PathBuf>> {
    if requests.len() < 2 {
        return Err(invalid("Hacen falta al menos dos archivos para unirlos."));
    }
    let work = output::work_dir(out_dir)?;
    let edited: Vec<bool> = requests.iter().map(|r| r.edits != Edits { quality: r.edits.quality, lossless: r.edits.lossless, ..Default::default() }).collect();
    let steps = edited.iter().filter(|e| **e).count() + 1;

    let (mut parts, mut kinds, mut done) = (Vec::new(), Vec::new(), 0);
    for (n, (request, edited)) in requests.iter().zip(&edited).enumerate() {
        if request.edits.gif.is_some() {
            return Err(invalid("Un GIF no se puede unir. Elige «Vídeo» como formato."));
        }
        kinds.push(info(&request.path, ctx).await?.kind);
        let path = if *edited {
            let dir = work.path().join(n.to_string());
            fs::create_dir(&dir)?;
            done += 1;
            run(converter, request, &dir, &ctx.part(done - 1, steps)).await?.remove(0)
        } else {
            request.path.clone()
        };
        parts.push(Part { probe: ffmpeg::probe(&path, ctx).await?, path });
    }
    let video = match kinds[0] {
        Category::Image => return Err(invalid("Solo se pueden unir vídeos o audios.")),
        kind if kinds.iter().any(|k| *k != kind) => return Err(invalid("No se pueden mezclar vídeos y audios.")),
        kind => kind == Category::Video,
    };

    let ctx = &ctx.part(steps - 1, steps);
    let first = editable(&parts[0].path)?;
    let mut result = None;
    if alike(&parts, video, first.id)? {
        let _permit = converter.permit(1, ctx).await?;
        let out = work.path().join(format!("unido.{}", first.extensions[0]));
        match copy(&parts, video, &out, work.path(), ctx).await {
            Ok(()) => result = Some((out, first.extensions[0])),
            Err(e @ Error::Cancelled) => return Err(e),
            // Alguna mezcla rara no se deja: se recomprime.
            Err(_) => {}
        }
    }
    let (file, ext) = match result {
        Some(result) => result,
        None => {
            let _permit = converter.permit(if video { 4 } else { 1 }, ctx).await?;
            encode(&parts, video, first.id, requests[0].edits.quality, work.path(), ctx).await?
        }
    };
    ctx.check()?;
    let stem = requests[0].path.file_stem().unwrap_or_default().to_string_lossy();
    Ok(vec![output::place(&file, out_dir, &format!("{stem} (unido)"), ext)?])
}

fn alike(parts: &[Part], video: bool, format: &str) -> Result<bool> {
    for p in parts {
        if editable(&p.path)?.id != format {
            return Ok(false);
        }
    }
    let same = |a: Option<&ffmpeg::Stream>, b: Option<&ffmpeg::Stream>| match (a, b) {
        (Some(a), Some(b)) => a.continues(b),
        (a, b) => a.is_none() && b.is_none(),
    };
    let first = &parts[0].probe;
    // Un WAV o un AIFF llevan el tamaño en la cabecera, y también valen.
    Ok(parts[1..].iter().all(|p| same(first.sound(), p.probe.sound()) && (!video || same(first.video(), p.probe.video()))))
}

async fn copy(parts: &[Part], video: bool, out: &Path, dir: &Path, ctx: &JobContext) -> Result<()> {
    let (mut list, mut total) = (String::new(), 0.0);
    for p in parts {
        list += &format!("file '{}'\n", p.text()?.replace('\'', r"'\''"));
        total += p.seconds()?;
    }
    let file = dir.join("lista.txt");
    fs::write(&file, list)?;
    let first = &parts[0].probe;
    let mut args: Vec<String> = Vec::new();
    for s in first.video().filter(|_| video).into_iter().chain(first.sound()) {
        args.extend(["-map".into(), format!("0:{}", s.index)]);
    }
    args.extend(["-c", "copy"].map(String::from));
    if first.video().is_some_and(|v| video && v.codec_name == "hevc") && out.extension().is_some_and(|e| e == "mp4" || e == "mov") {
        args.extend(["-tag:v", "hvc1"].map(String::from));
    }
    if out.extension().is_some_and(|e| e == "mp4" || e == "mov" || e == "m4a") {
        args.extend(["-movflags", "+faststart"].map(String::from));
    }
    ffmpeg::run(&["-f", "concat", "-safe", "0"].map(String::from), &file, &args, out, Some(total), ctx).await
}

/// Todos se adaptan al primero: mismo tamaño, con franjas si hace falta, y los
/// mismos fotogramas por segundo.
async fn encode(parts: &[Part], video: bool, format: &str, quality: crate::Quality, dir: &Path, ctx: &JobContext) -> Result<(PathBuf, &'static str)> {
    let (last, others) = parts.split_last().expect("hay al menos dos");
    let mut before: Vec<String> = Vec::new();
    for p in others {
        before.extend(["-protocol_whitelist".into(), "file".into(), "-i".into(), p.text()?]);
    }
    let sound = parts.iter().any(|p| p.probe.sound().is_some());
    let (mut graph, mut joints, mut total) = (String::new(), String::new(), 0.0);
    let first = parts[0].probe.video();
    let (w, h) = first.map_or((0, 0), |v| v.display_size());
    let (w, h) = ((w & !1).max(2), (h & !1).max(2));
    let fps = first.and_then(|v| v.fps()).unwrap_or(30.0).min(60.0);
    for (n, p) in parts.iter().enumerate() {
        let seconds = p.seconds()?;
        total += seconds;
        if video {
            let v = p.probe.video().ok_or_else(|| invalid("Uno de los archivos no contiene vídeo."))?;
            let fit = format!("scale={w}:{h}:force_original_aspect_ratio=decrease:force_divisible_by=2,pad={w}:{h}:(ow-iw)/2:(oh-ih)/2,setsar=1,fps={fps:.5},format=yuv420p");
            graph += &format!("[{n}:{}]{},{fit}[v{n}];", v.index, ffmpeg::filters(v, false, &[], None));
            joints += &format!("[v{n}]");
        }
        if sound {
            graph += &match p.probe.sound() {
                Some(s) => format!("[{n}:{}]aresample=48000,aformat=sample_fmts=fltp:channel_layouts=stereo[a{n}];", s.index),
                None => format!("anullsrc=r=48000:cl=stereo,atrim=duration={seconds:.6}[a{n}];"),
            };
            joints += &format!("[a{n}]");
        }
    }
    graph += &format!("{joints}concat=n={}:v={}:a={}", parts.len(), video as u8, sound as u8);
    graph += match (video, sound) {
        (true, true) => "[v][a]",
        (true, false) => "[v]",
        _ => "[a]",
    };
    let mut args = vec!["-filter_complex".to_string(), graph];
    let mut add = |items: &[&str]| args.extend(items.iter().map(|s| s.to_string()));
    let best = quality == crate::Quality::Best;
    let ext = if video {
        add(&["-map", "[v]"]);
        match ffmpeg::hardware_h264(ctx).await.filter(|_| !best) {
            Some(encoder) => {
                add(&["-c:v", encoder]);
                add(ffmpeg::hardware_quality(encoder));
            }
            None => add(&["-c:v", "libx264", "-preset", if best { "slow" } else { "veryfast" }, "-crf", if best { "18" } else { "23" }]),
        }
        if sound {
            add(&["-map", "[a]", "-c:a", "aac", "-b:a", "192k"]);
        }
        add(&["-movflags", "+faststart", "-f", "mp4"]);
        "mp4"
    } else {
        add(&["-map", "[a]"]);
        match format {
            "mp3" => {
                add(&["-c:a", "libmp3lame", "-q:a", if best { "0" } else { "2" }, "-f", "mp3"]);
                "mp3"
            }
            "wav" | "aiff" => {
                add(&["-c:a", "pcm_s16le", "-f", "wav"]);
                "wav"
            }
            "flac" => {
                add(&["-c:a", "flac", "-sample_fmt", "s16", "-f", "flac"]);
                "flac"
            }
            _ => {
                add(&["-c:a", "aac", "-b:a", if best { "256k" } else { "192k" }, "-f", "ipod"]);
                "m4a"
            }
        }
    };
    let out = dir.join(format!("unido.{ext}"));
    ffmpeg::run(&before, &last.path, &args, &out, Some(total), ctx).await?;
    Ok((out, ext))
}
