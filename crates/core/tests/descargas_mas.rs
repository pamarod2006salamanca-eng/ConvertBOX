//! Más descargas reales: por encima de 1080p, listas enteras y otras webs.
//! Todo tiene licencia libre: ESO y Blender (CC BY), Wikimedia Commons (dominio
//! público) y archive.org (CC0). Se ejecutan con
//! `cargo test --test descargas_mas -- --ignored`.

use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use convertbox_core::{
    JobContext,
    convert::Converter,
    locate,
    queue::{Event, Queue, State},
    tools::download::{Downloader, Format, Preview, Request},
};

/// 20 segundos en 4K que ocupan 3 MB.
const ESTRELLAS: &str = "https://www.youtube.com/watch?v=TF8THY5spmo";
/// Seis vídeos de uno a dos minutos.
const LISTA: &str = "https://www.youtube.com/playlist?list=PLa1F2ddGya_-XN7pLYTvV2fLz9XA0ncUN";

fn request(url: &str, res: Option<u32>) -> Request {
    Request { url: url.into(), title: "vídeo".into(), item: None, format: Format::Mp4, res, subtitle: None, folder: None, section: None }
}

fn probe(file: &Path) -> String {
    let ffprobe = locate::find("ffmpeg", "ffprobe").unwrap();
    let out = Command::new(ffprobe)
        .args(["-v", "error", "-show_entries", "stream=codec_name,width,height", "-of", "csv=p=0"])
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

/// Una cola como la de la app, con sus avisos.
fn queue() -> (Queue, UnboundedReceiver<Event>) {
    let (send, events) = unbounded_channel();
    (Queue::new(Converter::default(), move |e| drop(send.send(e))), events)
}

fn enqueue(queue: &Queue, downloader: &Arc<Downloader>, dir: &Path, request: Request) -> u64 {
    let (downloader, dir) = (downloader.clone(), dir.to_path_buf());
    queue.spawn(move |ctx| async move { downloader.download(&request, &dir, &ctx).await })
}

/// Lo que pide la app al descargar una lista entera.
async fn whole_list(downloader: &Downloader, res: u32) -> Vec<Request> {
    let Preview::List { entries, title, .. } = downloader.preview(LISTA, false, &JobContext::silent()).await.unwrap() else { panic!() };
    assert!((3..=12).contains(&entries.len()), "{}", entries.len());
    entries
        .iter()
        .enumerate()
        .map(|(n, e)| Request { title: format!("{} {}", n + 1, e.title), folder: Some(title.clone()), ..request(&e.url, Some(res)) })
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "necesita Internet"]
async fn por_encima_de_1080p() {
    let dir = tempfile::tempdir().unwrap();
    let downloader = Downloader::new();
    let Preview::Video { qualities, .. } = downloader.preview(ESTRELLAS, false, &JobContext::silent()).await.unwrap() else { panic!() };
    for (res, expected) in [(Some(1440), "av1,2560,1440"), (Some(2160), "av1,3840,2160"), (None, "av1,3840,2160"), (Some(1080), "h264,1920,1080")] {
        let file = downloader.download(&request(ESTRELLAS, res), dir.path(), &JobContext::silent()).await.unwrap().remove(0);
        let info = probe(&file);
        assert!(info.contains(expected) && info.contains("aac") && file.extension().unwrap() == "mp4", "{res:?}: {info}");
        // El tamaño anunciado es el que sale.
        if let Some(q) = qualities.iter().find(|q| Some(q.res) == res) {
            let (said, real) = (q.size.unwrap() as f64, fs::metadata(&file).unwrap().len() as f64);
            assert!((said / real - 1.0).abs() < 0.1, "{res:?}: {said} y {real}");
        }
    }
    let labels: Vec<_> = qualities.iter().map(|q| &q.label).collect();
    assert!(labels.iter().enumerate().all(|(n, l)| !labels[..n].contains(l)), "calidades repetidas: {labels:?}");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "necesita Internet"]
async fn lista_entera_aunque_falle_uno() {
    let dir = tempfile::tempdir().unwrap();
    let downloader = Arc::new(Downloader::new());
    let mut requests = whole_list(&downloader, 144).await;
    let total = requests.len();
    // Uno borrado en medio y dos con el mismo título.
    let broken = Request { url: "https://www.youtube.com/watch?v=aaaaaaaaaaa".into(), title: "roto".into(), ..requests[0].clone() };
    requests[1].title = requests[0].title.clone();
    requests.insert(2, broken);

    let (queue, mut events) = queue();
    let ids: Vec<u64> = requests.into_iter().map(|r| enqueue(&queue, &downloader, dir.path(), r)).collect();
    let mut progress: HashMap<u64, Vec<f32>> = HashMap::new();
    let (mut files, mut errors) = (Vec::<PathBuf>::new(), Vec::new());
    while files.len() + errors.len() < ids.len() {
        let Event { id, state } = events.recv().await.unwrap();
        match state {
            State::Running { progress: p } => progress.entry(id).or_default().push(p),
            State::Done { outputs, .. } => files.extend(outputs),
            State::Failed { error } => errors.push((id, error)),
            State::Cancelled => panic!("nadie ha cancelado"),
        }
    }
    assert!(errors.len() == 1 && errors[0].0 == ids[2] && errors[0].1.contains("no está disponible"), "{errors:?}");
    assert_eq!(names(dir.path()).len(), 1);
    let saved = names(files[0].parent().unwrap());
    assert_eq!(saved.len(), total, "{saved:?}");
    assert_eq!(saved.iter().filter(|n| n.ends_with("(1).mp4")).count(), 1, "{saved:?}");
    for id in ids.iter().filter(|id| **id != ids[2]) {
        let seen = &progress[id];
        assert!(seen.is_sorted() && seen.last().unwrap() > &0.0, "{id}: {seen:?}");
    }
    for file in &files {
        assert!(probe(file).contains("h264"), "{file:?}");
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "necesita Internet"]
async fn cancelar_una_lista_a_mitad() {
    let dir = tempfile::tempdir().unwrap();
    let downloader = Arc::new(Downloader::new());
    let requests = whole_list(&downloader, 144).await;
    let (queue, mut events) = queue();
    let ids: Vec<u64> = requests.into_iter().map(|r| enqueue(&queue, &downloader, dir.path(), r)).collect();
    let (mut files, mut cancelled) = (Vec::<PathBuf>::new(), 0);
    while files.len() + cancelled < ids.len() {
        match events.recv().await.unwrap().state {
            State::Done { outputs, .. } => {
                files.extend(outputs);
                // Con el primero listo, se cancela todo lo demás.
                ids.iter().for_each(|id| queue.cancel(*id));
            }
            State::Cancelled => cancelled += 1,
            State::Failed { error } => panic!("{error}"),
            State::Running { .. } => {}
        }
    }
    assert!(cancelled > 0 && !files.is_empty());
    // Lo terminado se conserva y de lo demás no queda nada.
    assert_eq!(names(files[0].parent().unwrap()).len(), files.len());
    assert!(files.iter().all(|f| probe(f).contains("h264")));
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "necesita Internet"]
async fn otras_webs_dan_un_mp4_que_se_abre() {
    let dir = tempfile::tempdir().unwrap();
    let downloader = Downloader::new();
    for (link, expected) in [
        // Theora en Ogg.
        ("https://commons.wikimedia.org/wiki/File:Roundhay_Garden_Scene.ogv", "h264,384,288"),
        // PeerTube, el de Blender.
        ("https://video.blender.org/videos/watch/1a45063d-669d-4390-97dd-9f09d6892f98", "h264,1920,1080"),
        // AVI.
        ("https://archive.org/details/TOBOR23", "h264,720,576"),
    ] {
        let Preview::Video { qualities, .. } = downloader.preview(link, false, &JobContext::silent()).await.expect(link) else { panic!("{link}") };
        assert!(qualities[0].compatible, "{link}: {qualities:?}");
        let file = downloader.download(&request(link, Some(qualities[0].res)), dir.path(), &JobContext::silent()).await.expect(link).remove(0);
        let info = probe(&file);
        assert!(info.contains(expected) && file.extension().unwrap() == "mp4", "{link}: {info}");
    }
}
