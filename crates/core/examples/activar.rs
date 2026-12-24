//! Activa motores para las pruebas: cargo run -p transmuta-core --example activar -- libreoffice calibre

use transmuta_core::{JobContext, packages};

#[tokio::main]
async fn main() {
    for id in std::env::args().skip(1) {
        match packages::install(&id, &JobContext::silent()).await {
            Ok(()) => println!("✓ {id}"),
            Err(e) => println!("✗ {id}: {e}"),
        }
    }
}
