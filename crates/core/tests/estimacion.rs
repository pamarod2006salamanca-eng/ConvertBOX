//! La estimación del tamaño, comparada con lo que ocupa el resultado real.

use std::{path::Path, process::Command, time::Instant};
use convertbox_core::{JobContext, Options, Quality, convert::Converter, locate};

fn ffmpeg(dir: &Path, args: &[&str]) {
    let done = Command::new(locate::find("ffmpeg", "ffmpeg").unwrap()).current_dir(dir).args(["-v", "error"]).args(args).status().unwrap();
    assert!(done.success(), "{args:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn se_parece_al_tamano_real() {
    let dir = tempfile::tempdir().unwrap();
    let video = "mandelbrot=s=480x270:r=25,noise=alls=6:allf=t,trim=duration=30";
    ffmpeg(dir.path(), &["-f", "lavfi", "-i", video, "-f", "lavfi", "-i", "anoisesrc=c=pink:d=30", "-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p", "v.mp4"]);
    ffmpeg(dir.path(), &["-f", "lavfi", "-i", "mandelbrot=s=800x800", "-frames:v", "1", "caratula.png"]);
    ffmpeg(dir.path(), &["-i", "v.mp4", "-i", "caratula.png", "-map", "0:a", "-map", "1:v", "-c:a", "flac", "-c:v", "png", "-disposition:v", "attached_pic", "a.flac"]);
    ffmpeg(dir.path(), &["-ss", "3", "-i", "v.mp4", "-frames:v", "1", "i.png"]);
    let converter = Converter::default();
    let ctx = JobContext::silent();
    let half = Some(320);
    for (from, to, quality, max_side) in [
        ("v.mp4", "mp4", Quality::Fast, half),
        ("v.mp4", "mp4", Quality::Best, None),
        ("v.mp4", "mkv", Quality::Fast, None),
        ("v.mp4", "webm", Quality::Fast, half),
        ("v.mp4", "gif", Quality::Fast, half),
        ("v.mp4", "mp3", Quality::Fast, None),
        ("a.flac", "mp3", Quality::Fast, None),
        ("a.flac", "wav", Quality::Fast, None),
        ("i.png", "jpg", Quality::Fast, None),
        ("i.png", "webp", Quality::Best, half),
    ] {
        let input = dir.path().join(from);
        let options = Options { quality, max_side, ..Default::default() };
        let start = Instant::now();
        let guess = converter.estimate(&input, to, &options, &ctx).await.unwrap().unwrap();
        let took = start.elapsed().as_secs_f32();
        let made = converter.convert(&input, to, dir.path(), &options, &ctx).await.unwrap();
        let real = made[0].metadata().unwrap().len();
        let ratio = guess as f64 / real as f64;
        println!("{from} → {to} {quality:?}: {guess} de {real} ({ratio:.2}) en {took:.1} s");
        assert!((0.7..1.4).contains(&ratio), "{from} → {to}: {guess} frente a {real}");
    }
}

#[tokio::test]
async fn no_promete_lo_que_no_sabe() {
    let dir = tempfile::tempdir().unwrap();
    let text = dir.path().join("a.md");
    std::fs::write(&text, "# Hola\n").unwrap();
    assert_eq!(Converter::default().estimate(&text, "pdf", &Options::default(), &JobContext::silent()).await.unwrap(), None);
    // Y no deja nada junto al original.
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}
