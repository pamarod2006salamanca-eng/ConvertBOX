//! Mide un lote de imágenes con el motor propio.
//! Uso: lote_imagenes <carpeta> <formato> <carpeta de salida> [lado máximo]
use std::{path::PathBuf, sync::Arc, time::Instant};
use tokio::task::JoinSet;
use convertbox_core::{JobContext, Options, convert::Converter};

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let options = Options { max_side: args.get(3).map(|s| s.parse().unwrap()), ..Default::default() };
    let files: Vec<PathBuf> = std::fs::read_dir(&args[0]).unwrap().map(|e| e.unwrap().path()).collect();
    let converter = Arc::new(Converter::default());
    let (started, count) = (Instant::now(), files.len());
    let mut set = JoinSet::new();
    for file in files {
        let (converter, to, out, options) = (converter.clone(), args[1].clone(), PathBuf::from(&args[2]), options.clone());
        set.spawn(async move { converter.convert(&file, &to, &out, &options, &JobContext::silent()).await.unwrap() });
    }
    set.join_all().await;
    println!("{count} imágenes en {:.2?}", started.elapsed());
}
