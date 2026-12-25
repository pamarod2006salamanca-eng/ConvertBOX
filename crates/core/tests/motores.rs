//! Activar y quitar motores de verdad: descarga unos 800 MB de sus webs oficiales.
//!
//!     cargo test --test motores -- --ignored
//!
//! Usa una carpeta de datos propia, para no tocar los motores de otras pruebas.

use std::{fs, path::Path, time::Duration};
use convertbox_core::{Error, JobContext, locate, packages};

fn status(id: &str) -> packages::Status {
    packages::status().into_iter().find(|s| s.package.id == id).unwrap()
}

/// Todo lo que hay, para comprobar que no quedan restos.
fn left(dir: &Path) -> Vec<String> {
    fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect()
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "descarga unos 800 MB"]
async fn activar_cancelar_quitar_y_volver_a_activar() {
    let dir = tempfile::tempdir().unwrap();
    locate::setup("src-tauri/motores".into(), dir.path().join("con espacios"));
    let home = locate::activated();

    let announced = |id: &str, all: &[packages::Status]| all.iter().find(|s| s.package.id == id).unwrap().disk;
    let before = packages::status();

    // Cancelar a media descarga: no hay motor, pero lo bajado se conserva.
    let ctx = JobContext::silent();
    let cancel = ctx.cancel.clone();
    let part = home.join("libreoffice.dmg.part");
    let watch = part.clone();
    tokio::spawn(async move {
        while watch.metadata().map_or(0, |m| m.len()) < 5_000_000 {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        cancel.cancel();
    });
    assert!(matches!(packages::install("libreoffice", &ctx).await, Err(Error::Cancelled)));
    assert!(!status("libreoffice").own && part.metadata().unwrap().len() >= 5_000_000);
    assert_eq!(left(&home), ["libreoffice.dmg.part"]);

    // Los cuatro, uno detrás de otro aunque se pidan a la vez.
    let ids = ["libreoffice", "calibre", "pandoc", "ytdlp"];
    let jobs: Vec<_> = ids.map(|id| tokio::spawn(async move { packages::install(id, &JobContext::silent()).await })).into();
    for job in jobs {
        job.await.unwrap().unwrap();
    }
    for id in ids {
        let s = status(id);
        assert!(s.own && s.path.as_ref().unwrap().starts_with(&home) && s.version.is_some(), "{id}");
        println!("{id} {}: {} MB, se anuncian {}", s.version.unwrap(), s.disk / 1_000_000, announced(id, &before) / 1_000_000);
        // Lo que se avisa antes de descargar tiene que parecerse a la verdad.
        assert!((announced(id, &before) as f64 / s.disk as f64 - 1.0).abs() < 0.12, "{id}: {}", s.disk);
    }
    let mut names = left(&home);
    names.sort();
    assert_eq!(names, ["calibre", "libreoffice", "pandoc", "ytdlp"]);

    // Quitar uno solo se lleva ese.
    packages::remove("pandoc").await.unwrap();
    assert!(!status("pandoc").own && status("ytdlp").own && !home.join("pandoc").exists());
    packages::install("pandoc", &JobContext::silent()).await.unwrap();
    assert!(status("pandoc").own);

    // Restos de un cierre de golpe.
    fs::create_dir_all(home.join(".preparando-x/motor")).unwrap();
    packages::sweep();
    assert!(!home.join(".preparando-x").exists() && status("calibre").own);

    // Liberar todo no toca lo que hay al lado.
    fs::write(home.parent().unwrap().join("historial.json"), "[]").unwrap();
    packages::remove_all().await.unwrap();
    assert!(left(&home).is_empty() && packages::status().iter().all(|s| !s.own));
    assert_eq!(left(home.parent().unwrap()).iter().filter(|n| *n != "motores").collect::<Vec<_>>(), ["historial.json"]);
}
