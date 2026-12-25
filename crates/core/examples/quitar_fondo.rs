//! Mide el modelo de quitar fondo.
//! Uso: quitar_fondo <modelo.onnx> <imagen> <máscara.png> [más pares…]
use ort::session::RunOptions;
use std::{path::Path, time::Instant};
use convertbox_core::tools::ai::background::BackgroundRemover;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let t = Instant::now();
    let mut remover = BackgroundRemover::load(Path::new(&args[0]))?;
    println!("carga {:.2?}", t.elapsed());
    for pair in args[1..].chunks(2) {
        let image = image::open(&pair[0])?;
        let t = Instant::now();
        remover.mask(&image, &RunOptions::new()?)?.save(&pair[1])?;
        println!("{} {:.2?}", pair[1], t.elapsed());
    }
    Ok(())
}
