//! Descargas reales de cortos libres de la Blender Foundation. Necesitan
//! Internet, así que solo se ejecutan con `cargo test --test descargas -- --ignored`.

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio_util::sync::CancellationToken;
use convertbox_core::{
    Error, JobContext, locate,
    tools::download::{Downloader, Format, Preview, Request, Section, SubtitleChoice},
};

const CAMINANDES: &str = "https://www.youtube.com/watch?v=Z4C82eyhwgU";
/// Vídeos de uno o dos minutos.
const CORTOS: &str = "https://www.youtube.com/playlist?list=PLa1F2ddGya_-XN7pLYTvV2fLz9XA0ncUN";
const LISTA: &str = "https://www.youtube.com/playlist?list=PLa1F2ddGya_8I8QCMCKlQUOQpgOga2nZ-";

fn request(format: Format, res: Option<u32>) -> Request {
    Request { url: CAMINANDES.into(), title: "Caminandes 2: ¿Gran/Dillama?".into(), item: None, format, res, subtitle: None, folder: None, section: None }
}

fn probe(file: &Path) -> String {
    let ffprobe = locate::find("ffmpeg", "ffprobe").unwrap();
    let out = Command::new(ffprobe)
        .args(["-v", "error", "-show_entries", "stream=codec_name,height:format=duration", "-of", "compact"])
        .arg(file)
        .output()
        .unwrap();
    assert!(out.status.success(), "{file:?}");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<_> = fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    names
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "necesita Internet"]
async fn video_con_subtitulos_y_sin_pisar() {
    let dir = tempfile::tempdir().unwrap();
    let downloader = Downloader::new();
    let preview = downloader.preview(CAMINANDES, false, &JobContext::silent()).await.unwrap();
    let Preview::Video { title, qualities, subtitles, in_list, .. } = &preview else { panic!("{preview:?}") };
    assert!(title.contains("Caminandes") && !in_list);
    assert!(qualities.iter().any(|q| q.label == "1080p" && q.compatible && q.size.is_some()), "{qualities:?}");
    let subtitle = subtitles.first().expect("sin subtítulos");

    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    let ctx = JobContext::new(CancellationToken::new(), move |p| log.lock().unwrap().push(p));
    let mut r = request(Format::Mp4, Some(360));
    r.subtitle = Some(SubtitleChoice { code: subtitle.code.clone(), auto: subtitle.auto });
    let files = downloader.download(&r, dir.path(), &ctx).await.unwrap();
    assert_eq!(files.len(), 2);
    let info = probe(&files[0]);
    assert!(info.contains("h264|height=360") && info.contains("aac") && info.contains("mov_text"), "{info}");
    assert!(fs::read_to_string(&files[1]).unwrap().contains("-->"));
    let seen = seen.lock().unwrap().clone();
    assert!(seen.len() > 3 && seen.is_sorted() && *seen.last().unwrap() > 0.9, "{seen:?}");

    let again = downloader.download(&r, dir.path(), &JobContext::silent()).await.unwrap();
    assert!(again.iter().all(|f| f.to_string_lossy().contains("(1).")), "{again:?}");
    assert_eq!(names(dir.path()).len(), 4);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "necesita Internet"]
async fn solo_audio_en_cada_formato() {
    let dir = tempfile::tempdir().unwrap();
    let downloader = Arc::new(Downloader::new());
    let mut set = tokio::task::JoinSet::new();
    for (format, codec) in [(Format::M4a, "aac"), (Format::Mp3, "mp3"), (Format::Opus, "opus")] {
        let (downloader, out) = (downloader.clone(), dir.path().to_path_buf());
        set.spawn(async move {
            let mut r = request(format, None);
            r.folder = Some("Mi lista: 1/2".into());
            let file = downloader.download(&r, &out, &JobContext::silent()).await.unwrap().remove(0);
            let info = probe(&file);
            assert!(info.contains(codec) && !info.contains("h264") && info.contains("duration=14"), "{info}");
            // La carátula viaja dentro.
            assert!(info.contains("jpeg") || info.contains("png"), "{codec} sin carátula: {info}");
        });
    }
    while let Some(result) = set.join_next().await {
        result.unwrap();
    }
    assert_eq!(names(dir.path()), ["Mi lista- 1-2"]);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "necesita Internet"]
async fn lista_y_enlace_dentro_de_una_lista() {
    let downloader = Downloader::new();
    let Preview::List { entries, title, .. } = downloader.preview(LISTA, false, &JobContext::silent()).await.unwrap() else { panic!() };
    assert!(!title.is_empty() && entries.len() > 1);
    let mixed = format!("{}&list={}", entries[0].url, LISTA.split('=').next_back().unwrap());
    let one = downloader.preview(&mixed, false, &JobContext::silent()).await.unwrap();
    assert!(matches!(one, Preview::Video { in_list: true, .. }), "{one:?}");
    let whole = downloader.preview(&mixed, true, &JobContext::silent()).await.unwrap();
    assert!(matches!(whole, Preview::List { .. }), "{whole:?}");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "necesita Internet"]
async fn enlaces_que_no_sirven() {
    let downloader = Downloader::new();
    for (link, expected) in [
        ("https://www.youtube.com/watch?v=aaaaaaaaaaa", "no está disponible"),
        ("https://example.com/", "ningún vídeo"),
        ("https://no-existe.invalid/v", "conexión"),
        ("file:///etc/passwd", "no parece un enlace"),
    ] {
        let e = downloader.preview(link, false, &JobContext::silent()).await.expect_err(link).to_string();
        println!("{link} → {e}");
        assert!(e.contains(expected), "{link}: {e}");
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "necesita Internet"]
async fn cancelar_no_deja_restos() {
    let dir = tempfile::tempdir().unwrap();
    let downloader = Downloader::new();
    let cancel = CancellationToken::new();
    let stop = cancel.clone();
    // Cancela en cuanto empiezan a llegar datos.
    let ctx = JobContext::new(cancel, move |p| if p > 0.02 { stop.cancel() });
    let e = downloader.download(&request(Format::Mp4, Some(1080)), dir.path(), &ctx).await.unwrap_err();
    assert!(matches!(e, Error::Cancelled), "{e}");
    assert_eq!(names(dir.path()), Vec::<String>::new());
    tokio::time::sleep(Duration::from_millis(300)).await;
    let out = Command::new("/bin/ps").args(["-axo", "command"]).output().unwrap();
    let here: PathBuf = dir.path().into();
    assert!(!String::from_utf8_lossy(&out.stdout).contains(here.to_str().unwrap()), "quedan procesos vivos");
}

/// Hay sitios que publican varios vídeos bajo un mismo enlace: se piden por su posición.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "necesita Internet"]
async fn un_video_por_su_posicion_en_la_lista() {
    let dir = tempfile::tempdir().unwrap();
    let mut r = request(Format::Opus, None);
    r.url = "https://www.youtube.com/playlist?list=PLa1F2ddGya_8NhFM-rx_xh5SlIGbHyrZZ".into();
    r.item = Some(1);
    let file = Downloader::new().download(&r, dir.path(), &JobContext::silent()).await.unwrap().remove(0);
    let info = probe(&file);
    assert!(info.contains("duration=1") && info.contains("opus"), "{info}");
    assert_eq!(names(dir.path()).len(), 1);
}

/// Lo que hace «Varios enlaces»: mirar todos y descargarlos a la vez en una carpeta.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "necesita Internet"]
async fn varios_enlaces_a_la_vez_en_una_carpeta() {
    let dir = tempfile::tempdir().unwrap();
    let chosen = dir.path().join("Para el viaje");
    let downloader = Arc::new(Downloader::new());
    let Preview::List { entries, .. } = downloader.preview(CORTOS, false, &JobContext::silent()).await.unwrap() else { panic!("no es una lista") };
    let mut links: Vec<String> = entries.into_iter().map(|e| e.url).take(3).collect();
    links.push(CAMINANDES.into());
    assert_eq!(links.len(), 4);

    let jobs: Vec<_> = links
        .into_iter()
        .map(|link| {
            let (downloader, chosen) = (downloader.clone(), chosen.clone());
            tokio::spawn(async move {
                let Preview::Video { url, title, .. } = downloader.preview(&link, false, &JobContext::silent()).await.unwrap() else { panic!("{link}") };
                let mut r = request(Format::Mp4, Some(360));
                (r.url, r.title) = (url, title);
                downloader.download(&r, &chosen, &JobContext::silent()).await.unwrap()
            })
        })
        .collect();
    let mut files = Vec::new();
    for job in jobs {
        files.extend(job.await.unwrap());
    }
    assert_eq!(files.len(), 4);
    for file in &files {
        assert_eq!(file.parent(), Some(chosen.as_path()));
        assert!(probe(file).contains("h264"), "{file:?}");
    }
    // Sin restos ni carpetas temporales.
    assert_eq!(names(&chosen).len(), 4, "{:?}", names(&chosen));
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "necesita Internet"]
async fn solo_un_trozo() {
    let dir = tempfile::tempdir().unwrap();
    let downloader = Downloader::new();
    let blender = "https://video.blender.org/videos/watch/1a45063d-669d-4390-97dd-9f09d6892f98";
    // YouTube da solo el trozo; de otras webs se baja entero y se corta.
    for (url, format, codec) in [
        (CAMINANDES, Format::Mp4, "h264"),
        (CAMINANDES, Format::M4a, "aac"),
        (CAMINANDES, Format::Mp3, "mp3"),
        (CAMINANDES, Format::Opus, "opus"),
        (blender, Format::Mp4, "h264"),
        (blender, Format::Opus, "opus"),
    ] {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        let ctx = JobContext::new(CancellationToken::new(), move |p| log.lock().unwrap().push(p));
        let mut r = request(format, Some(480));
        r.url = url.into();
        r.section = Some(Section { start: 10.5, end: 20.5 });
        let began = std::time::Instant::now();
        let files = downloader.download(&r, dir.path(), &ctx).await.unwrap();
        let info = probe(&files[0]);
        println!("{url} {format:?}: {:?} {info}", began.elapsed());
        let seconds: f64 = info.split("format|duration=").nth(1).unwrap().trim().parse().unwrap();
        assert!(files.len() == 1 && info.contains(codec) && (seconds - 10.0).abs() < 0.5, "{url} {format:?}: {info}");
        assert!(files[0].file_stem().unwrap().to_string_lossy().contains(" (0.10 a 0.20)"), "{files:?}");
        let seen = seen.lock().unwrap().clone();
        assert!(!seen.is_empty() && seen.is_sorted(), "{seen:?}");
    }
    assert_eq!(names(dir.path()).len(), 6);

    let ctx = JobContext::silent();
    let stop = ctx.cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(4)).await;
        stop.cancel();
    });
    let mut r = request(Format::Mp4, Some(1080));
    r.url = "https://www.youtube.com/watch?v=eRsGyueVLvQ".into();
    r.section = Some(Section { start: 1.0, end: 880.0 });
    let e = downloader.download(&r, dir.path(), &ctx).await.unwrap_err();
    assert!(matches!(e, Error::Cancelled), "{e}");
    assert_eq!(names(dir.path()).len(), 6);
    let out = Command::new("/bin/ps").args(["-axo", "command"]).output().unwrap();
    assert!(!String::from_utf8_lossy(&out.stdout).contains(dir.path().to_str().unwrap()), "quedan procesos vivos");
}
