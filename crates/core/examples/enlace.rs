//! Muestra lo que se sabe de un enlace: `cargo run --example enlace -- URL [lista]`

use convertbox_core::{JobContext, tools::download::Downloader};

#[tokio::main]
async fn main() -> convertbox_core::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let url = args.first().map(String::as_str).unwrap_or_default();
    let preview = Downloader::new().preview(url, args.len() > 1, &JobContext::silent()).await?;
    println!("{}", serde_json::to_string(&preview).unwrap());
    Ok(())
}
