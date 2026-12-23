//! Transcripción con whisper.cpp y subtítulos para vídeos.

use super::subtitles::{self, Word};
use crate::{
    Error, JobContext, Options, Result,
    engines::ffmpeg::{self, Changes, Probe},
    formats, locate, runner, text,
};
use serde::Deserialize;
use std::{fs, path::{Path, PathBuf}};

const NAME: &str = "whisper.cpp";
const SUBTITLES: &str = "subtitulos";

pub struct Transcript {
    pub words: Vec<Word>,
    /// Código de dos letras del idioma, elegido o reconocido.
    pub language: String,
}

#[derive(Deserialize)]
struct Output {
    result: Language,
    transcription: Vec<Segment>,
}
#[derive(Deserialize)]
struct Language {
    language: String,
}
#[derive(Deserialize)]
struct Segment {
    text: String,
    offsets: Offsets,
}
#[derive(Deserialize)]
struct Offsets {
    from: f64,
    to: f64,
}

pub fn check_language(code: &str) -> Result<()> {
    if code == "auto" || (2..=3).contains(&code.len()) && code.bytes().all(|b| b.is_ascii_lowercase()) {
        return Ok(());
    }
    Err(Error::Invalid(format!("Idioma desconocido: {code}")))
}

pub async fn transcribe(input: &Path, probe: &Probe, language: &str, models: &[PathBuf], dir: &Path, ctx: &JobContext) -> Result<Transcript> {
    let program = locate::require("whisper", "whisper-cli")?;
    let sound = probe.sound().ok_or_else(|| Error::Invalid("Este archivo no tiene sonido.".into()))?;
    let duration = probe.duration();
    let wav = dir.join("voz.wav");
    // Si el sonido empieza más tarde que la imagen, se rellena con silencio.
    let args = ["-map", &format!("0:{}", sound.index), "-af", "aresample=16000:async=1:first_pts=0", "-ac", "1", "-c:a", "pcm_s16le", "-f", "wav"];
    ffmpeg::run(&[], input, &args.map(String::from), &wav, None, ctx).await?;

    let mut cmd = runner::command(&program);
    cmd.arg("-m").arg(&models[0]).args(["--vad", "-vm"]).arg(&models[1]);
    // Una palabra por línea, con su tiempo; los subtítulos se componen aquí.
    cmd.args(["-np", "-l", language, "-ml", "1", "-sow", "-t", &crate::performance_cores().to_string()]);
    cmd.args(["-oj", "-of"]).arg(dir.join("voz")).arg("-f").arg(&wav);
    runner::run(NAME, cmd, ctx, |line| {
        if let (Some(at), Some(total)) = (end_of(line), duration) {
            ctx.progress((at / total).min(0.98) as f32);
        }
    })
    .await?;
    fs::remove_file(&wav)?;

    let json = fs::read(dir.join("voz.json")).map_err(|_| Error::engine(NAME, "no ha creado la transcripción"))?;
    let out: Output = serde_json::from_str(&String::from_utf8_lossy(&json)).map_err(|e| Error::engine(NAME, e))?;
    let words: Vec<Word> = out
        .transcription
        .into_iter()
        .filter(|s| !s.text.trim().is_empty())
        .map(|s| Word { text: s.text, start: s.offsets.from / 1000.0, end: s.offsets.to / 1000.0 })
        .collect();
    if words.is_empty() {
        return Err(Error::Invalid("No se ha encontrado ninguna voz.".into()));
    }
    Ok(Transcript { words, language: out.result.language })
}

/// Segundo en el que acaba «[00:00:03.510 --> 00:00:04.120]  texto».
fn end_of(line: &str) -> Option<f64> {
    let time = line.split_once("--> ")?.1.split_once(']')?.0;
    time.split(':').try_fold(0.0, |total, part| Some(total * 60.0 + part.parse::<f64>().ok()?))
}

/// Deja en `dir` los subtítulos de un archivo del usuario, en UTF-8.
pub fn prepare(file: &Path, dir: &Path) -> Result<PathBuf> {
    let ext = file.extension().unwrap_or_default().to_string_lossy().to_lowercase();
    if !matches!(ext.as_str(), "srt" | "vtt" | "ass") {
        return Err(Error::Invalid("Los subtítulos tienen que ser un archivo SRT, VTT o ASS.".into()));
    }
    let content = text::read(file)?;
    let valid = if ext == "ass" { content.contains("[Events]") } else { content.contains("-->") };
    if !valid {
        return Err(Error::Invalid("El archivo de subtítulos está vacío o dañado.".into()));
    }
    let out = dir.join(format!("{SUBTITLES}.{ext}"));
    fs::write(&out, content)?;
    Ok(out)
}

pub fn save_srt(transcript: Transcript, dir: &Path) -> Result<(PathBuf, String)> {
    let out = dir.join(format!("{SUBTITLES}.srt"));
    fs::write(&out, subtitles::srt(&subtitles::cues(transcript.words)))?;
    Ok((out, transcript.language))
}

/// Pone los subtítulos en el vídeo: dibujados en la imagen, o como una pista
/// que se activa en el reproductor y no toca la imagen.
#[allow(clippy::too_many_arguments)]
pub async fn embed(input: &Path, from: &'static str, probe: &Probe, file: &Path, language: &str, burn: bool, dir: &Path, ctx: &JobContext) -> Result<(PathBuf, &'static str)> {
    let name = file.file_name().unwrap_or_default().to_string_lossy();
    let video = probe.video().ok_or_else(|| Error::Invalid("El archivo no contiene vídeo.".into()))?;
    if burn {
        let filter = if name.ends_with(".ass") { format!("subtitles={name}") } else { format!("subtitles={name}:force_style='{}'", style(video.display_size())) };
        let changes = Changes { filters: vec![filter], ..Default::default() };
        let args = ffmpeg::video(probe, from, from, &Options::default(), ffmpeg::hardware_h264(ctx).await, &changes)?;
        let out = dir.join(format!("video.{from}"));
        ffmpeg::run(&[], input, &args, &out, probe.duration(), ctx).await?;
        return Ok((out, from));
    }
    // Los formatos antiguos no guardan subtítulos: el vídeo pasa a MKV.
    let to = formats::by_id(from).map(|f| f.id).filter(|f| matches!(*f, "mp4" | "mov" | "mkv" | "webm")).unwrap_or("mkv");
    let codec = match to {
        "mp4" | "mov" => "mov_text",
        "webm" => "webvtt",
        _ if name.ends_with(".ass") => "ass",
        _ => "srt",
    };
    let changes = Changes { copy_video: from == to, copy_audio: from == to, ..Default::default() };
    let mut args = ffmpeg::video(probe, from, to, &Options::default(), ffmpeg::hardware_h264(ctx).await, &changes)?;
    let n = args.iter().filter(|a| a.starts_with("-c:s:")).count();
    let track = [
        "-map".into(), "1:0".into(), format!("-c:s:{n}"), codec.into(),
        format!("-metadata:s:s:{n}"), format!("language={}", three_letters(language)),
        format!("-disposition:s:{n}"), "default".into(),
    ];
    // Antes del formato de salida, que es lo último.
    let at = args.len() - 2;
    args.splice(at..at, track);
    args.splice(0..0, ["-i".into(), name.into_owned()]);
    let out = dir.join(format!("video.{to}"));
    ffmpeg::run(&[], input, &args, &out, probe.duration(), ctx).await?;
    Ok((out, to))
}

/// Letra proporcionada también en vídeos verticales, donde caben menos por línea.
fn style((w, h): (u32, u32)) -> String {
    let size = (h as f64 * 0.055).min(w as f64 * 0.043).max(8.0).round() as u32;
    let (x, y) = (w / 20, h / 20);
    format!(
        "PlayResX={w},PlayResY={h},Fontname=Arial,Fontsize={size},Outline={},Shadow=0,MarginV={y},MarginL={x},MarginR={x}",
        size / 16 + 1
    )
}

/// MP4 solo guarda el idioma con tres letras.
fn three_letters(code: &str) -> &str {
    match code {
        "es" => "spa", "en" => "eng", "ca" => "cat", "gl" => "glg", "eu" => "eus", "fr" => "fra", "pt" => "por", "it" => "ita",
        "de" => "deu", "nl" => "nld", "ru" => "rus", "uk" => "ukr", "pl" => "pol", "ro" => "ron", "ar" => "ara", "zh" => "zho",
        "ja" => "jpn", "ko" => "kor", "tr" => "tur", "sv" => "swe",
        _ => "und",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lee_el_avance() {
        assert_eq!(end_of("[01:00:03.510 --> 01:01:04.120]   Buenos"), Some(3664.12));
        assert_eq!(end_of("otra cosa"), None);
    }

    #[test]
    fn el_idioma_no_puede_ser_cualquier_cosa() {
        assert!(["auto", "es", "yue"].iter().all(|l| check_language(l).is_ok()));
        assert!(["", "-h", "español", "ES"].iter().all(|l| check_language(l).is_err()));
    }
}
