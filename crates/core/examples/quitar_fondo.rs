//! Uso: quitar_fondo <modelo.onnx> <entrada> <salida.png> [más pares…]
use std::{path::Path, time::Instant};
use transmuta_core::tools::background::BackgroundRemover;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let t = Instant::now();
    let mut remover = BackgroundRemover::load(Path::new(&args[0]))?;
    println!("carga {:.2?}", t.elapsed());
    for pair in args[1..].chunks(2) {
        let image = image::open(&pair[0])?;
        let t = Instant::now();
        remover.remove(&image)?.save(&pair[1])?;
        println!("{} {:.2?}", pair[1], t.elapsed());
    }
    Ok(())
}
