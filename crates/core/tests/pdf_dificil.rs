//! Casos difíciles de las herramientas PDF: documentos con muchas páginas y
//! escaneos torcidos o al revés.

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, LazyLock, Mutex},
    time::{Duration, Instant},
};
use tokio_util::sync::CancellationToken;
use convertbox_core::{
    Error, JobContext,
    convert::Converter,
    locate,
    tools::pdf::{self, Action, Level, Page, Request, Source, SplitBy},
};

static CONVERTER: LazyLock<Arc<Converter>> = LazyLock::new(Default::default);
fn pdftotext() -> PathBuf {
    locate::activated().join("calibre/calibre.app/Contents/utils.app/Contents/MacOS/pdftotext")
}
const PAGES: usize = 400;

const TEXTO: &str = "\
En Cádiz, a quince de octubre del año pasado, se reúnen de una parte
doña María Ángeles Núñez Ibáñez, con domicilio en la calle Peñón número
treinta y dos, y de otra parte don José Ramón Güell Muñoz, vecino de
esta misma ciudad. Ambas partes se reconocen capacidad legal suficiente
para obligarse mediante el presente documento y acuerdan lo siguiente.
La propietaria cede el uso de la vivienda situada en el segundo piso,
compuesta por tres habitaciones, cocina, baño y salón comedor, con una
superficie útil aproximada de ochenta y cinco metros cuadrados. El
inquilino podrá desistir avisando con una antelación mínima de treinta
días, sin que por ello corresponda indemnización alguna. Cualquier
modificación deberá añadirse como anexo firmado por ambos.";

fn tool(package: &str, program: &str, dir: &Path, args: &[&str]) {
    let program = locate::find(package, program).unwrap_or_else(|| panic!("falta {program}"));
    let out = Command::new(&program).current_dir(dir).args(args).output().unwrap();
    assert!(out.status.success(), "{program:?} {args:?}: {}", String::from_utf8_lossy(&out.stderr));
}

/// Un PDF con una página por texto.
fn document(dir: &Path, name: &str, size: f32, pages: &[String]) -> PathBuf {
    let mut args: Vec<String> = ["create", "-o", name].map(Into::into).into();
    for (n, text) in pages.iter().enumerate() {
        let mut page = format!("%%MediaBox 0 0 595 842\n%%Font F Times-Roman Latin\nBT /F {size} Tf {} TL 90 700 Td\n", size * 1.3);
        for line in text.lines() {
            let line: String = line.chars().map(|c| if c.is_ascii() { c.to_string() } else { format!("\\{:03o}", c as u32) }).collect();
            page += &format!("({line}) '\n");
        }
        fs::write(dir.join(format!("{name}.{n}.txt")), page + "ET\n").unwrap();
        args.push(format!("{name}.{n}.txt"));
    }
    tool("mupdf", "mutool", dir, &args.iter().map(String::as_str).collect::<Vec<_>>());
    dir.join(name)
}

fn long(dir: &Path) -> PathBuf {
    document(dir, "largo.pdf", 22.0, &(1..=PAGES).map(|n| format!("Hoja {n}")).collect::<Vec<_>>())
}

fn source(path: &Path, password: Option<&str>) -> Source {
    Source { path: path.into(), password: password.map(Into::into) }
}

async fn run(sources: Vec<Source>, action: Action, out: &Path, ctx: &JobContext) -> Result<PathBuf, Error> {
    pdf::run(&CONVERTER, &Request { sources, action }, out, ctx).await.map(|mut f| f.remove(0))
}

/// Número de la frase «Hoja N» de cada página.
fn sheets(pdf: &Path) -> Vec<usize> {
    let out = Command::new(pdftotext()).arg(pdf).arg("-").output().unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    text.split("Hoja ").skip(1).map(|p| p.split_whitespace().next().unwrap().parse().unwrap()).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn cientos_de_paginas() {
    let (dir, out) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let doc = long(dir.path());
    let silent = JobContext::silent();
    let run = |sources, action| run(sources, action, out.path(), &silent);
    let plain = || source(&doc, None);

    let twice = run(vec![plain(), plain()], Action::Merge).await.unwrap();
    assert_eq!(sheets(&twice), (1..=PAGES).chain(1..=PAGES).collect::<Vec<_>>());
    // La misma página puede repetirse: así la lista es mucho más larga.
    let pages: Vec<_> = (0..PAGES * 50).map(|i| Page { page: PAGES - i % PAGES, turn: (i % 4) as i32 * 90 }).collect();
    let file = run(vec![plain()], Action::Organize { pages }).await.unwrap();
    assert_eq!(pdf::info(&source(&file, None), &silent).await.unwrap().pages, PAGES * 50);
    let parts = run(vec![plain()], Action::Split { by: SplitBy::Every(1) }).await.unwrap();
    assert_eq!(fs::read_dir(&parts).unwrap().count(), PAGES);
    assert_eq!(sheets(&parts.join("largo 007.pdf")), [7]);

    // Las miniaturas de un PDF con contraseña son las mismas, tanda a tanda.
    let locked = run(vec![plain()], Action::Protect { new_password: "clave".into() }).await.unwrap();
    for first in [1, 193, PAGES - 5] {
        let seen = pdf::thumbnails(&plain(), first, 24, 120, &silent).await.unwrap();
        assert_eq!(seen.len(), 24.min(PAGES + 1 - first));
        assert!(seen == pdf::thumbnails(&source(&locked, Some("clave")), first, 24, 120, &silent).await.unwrap(), "desde la {first}");
    }
    let e = pdf::thumbnails(&source(&locked, Some("mala")), 1, 24, 120, &silent).await.unwrap_err();
    assert!(e.to_string().contains("no es correcta"), "{e}");
}

#[tokio::test(flavor = "multi_thread")]
async fn el_progreso_no_retrocede_y_se_cancela_al_momento() {
    let (dir, out) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let doc = long(dir.path());
    let images = || Action::Images { format: "jpg".into(), dpi: 36 };
    for action in [images(), Action::Compress { level: Level::Screen }] {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        let ctx = JobContext::new(CancellationToken::new(), move |p| log.lock().unwrap().push(p));
        let label = action.label();
        run(vec![source(&doc, None)], action, out.path(), &ctx).await.unwrap();
        let seen = seen.lock().unwrap();
        assert!(seen.len() >= PAGES && seen.is_sorted(), "{label}: {seen:?}");
    }
    for action in [images(), Action::Compress { level: Level::Screen }, Action::Split { by: SplitBy::Ranges("1,".repeat(300)) }] {
        let out = tempfile::tempdir().unwrap();
        let (cancel, stopped) = (CancellationToken::new(), Arc::new(Mutex::new(None)));
        let (stop, at) = (cancel.clone(), stopped.clone());
        let ctx = JobContext::new(cancel, move |p| {
            if p > 0.0 {
                at.lock().unwrap().get_or_insert_with(Instant::now);
                stop.cancel();
            }
        });
        let label = action.label();
        let e = run(vec![source(&doc, None)], action, out.path(), &ctx).await.unwrap_err();
        let took = stopped.lock().unwrap().unwrap().elapsed();
        assert!(matches!(e, Error::Cancelled) && took < Duration::from_secs(2), "{label}: {e} en {took:?}");
        assert_eq!(fs::read_dir(out.path()).unwrap().count(), 0, "{label}: quedan restos");
    }
}

/// Dónde empieza cada palabra, en puntos desde arriba a la izquierda, por páginas.
fn words(dir: &Path, pdf: &Path) -> Vec<Vec<(String, f32, f32)>> {
    tool("mupdf", "mutool", dir, &["draw", "-q", "-F", "stext", "-o", "leido.xml", pdf.to_str().unwrap()]);
    let xml = fs::read_to_string(dir.join("leido.xml")).unwrap();
    let doc = roxmltree::Document::parse(&xml).unwrap();
    let words = |page: roxmltree::Node| {
        let mut words = Vec::new();
        for line in page.descendants().filter(|n| n.has_tag_name("line")) {
            let chars: Vec<_> = line.descendants().filter(|n| n.has_tag_name("char")).collect();
            for word in chars.split(|c| c.attribute("c").unwrap().trim().is_empty()).filter(|w| !w.is_empty()) {
                let text: String = word.iter().map(|c| c.attribute("c").unwrap()).collect();
                let n = |key| word[0].attribute(key).unwrap().parse::<f32>().unwrap();
                words.push((text.trim_matches(['.', ',']).to_string(), n("x"), n("y")));
            }
        }
        words
    };
    doc.descendants().filter(|n| n.has_tag_name("page")).map(words).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn reconocer_escaneos_torcidos() {
    let (dir, out) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let straight = document(dir.path(), "recto.pdf", 12.0, &[TEXTO.into()]);
    tool("mupdf", "mutool", dir.path(), &["draw", "-q", "-r", "200", "-c", "gray", "-o", "recto.png", "recto.pdf"]);
    let angles = [0, 1, 3, -7, 90, 180, 273];
    let photos = angles.map(|a| {
        let photo = format!("{a}.tiff");
        let turn = a.to_string();
        let mut args = vec!["recto.png", "-virtual-pixel", "white", "-distort", "SRT", &turn];
        args.extend(["-blur", "0x0.6", "-density", "200", "-units", "PixelsPerInch", &photo]);
        tool("imagemagick", "magick", dir.path(), &args);
        photo
    });
    let mut args = vec!["convert", "-O", "compress,compress-images", "-o", "torcido.pdf"];
    args.extend(photos.iter().map(String::as_str));
    tool("mupdf", "mutool", dir.path(), &args);

    let action = Action::Ocr { languages: "spa".into() };
    let file = run(vec![source(&dir.path().join("torcido.pdf"), None)], action, out.path(), &JobContext::silent()).await.unwrap();
    let (known, read) = (words(dir.path(), &straight).remove(0), words(dir.path(), &file));
    assert_eq!(read.len(), angles.len());
    for (angle, read) in angles.into_iter().zip(read) {
        let (sin, cos) = (angle as f32).to_radians().sin_cos();
        // Acierta si está la palabra, y en su sitio sobre la foto.
        let right = known.iter().filter(|(word, x, y)| {
            let (dx, dy) = (x - 297.5, y - 421.0);
            let (x, y) = (297.5 + dx * cos - dy * sin, 421.0 + dx * sin + dy * cos);
            read.iter().any(|(w, a, b)| w == word && (a - x).hypot(b - y) < 6.0)
        });
        let right = right.count() * 100 / known.len();
        assert!(right >= 95, "a {angle} grados solo acierta el {right} %: {read:?}");
    }
}
