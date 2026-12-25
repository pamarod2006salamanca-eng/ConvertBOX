//! Herramientas PDF sobre documentos creados aquí mismo. Se comprueba lo que
//! contiene cada resultado con programas distintos de los que lo crearon.

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, LazyLock},
    time::Duration,
};
use tempfile::TempDir;
use tokio_util::sync::CancellationToken;
use convertbox_core::{
    Error, JobContext, Options,
    convert::Converter,
    locate,
    tools::pdf::{self, Access, Action, Level, Page, Request, Source, SplitBy},
};

static CONVERTER: LazyLock<Arc<Converter>> = LazyLock::new(Default::default);
fn pdftotext() -> PathBuf {
    locate::activated().join("calibre/calibre.app/Contents/utils.app/Contents/MacOS/pdftotext")
}
/// Un nombre lleno de caracteres que los programas interpretan.
const RARO: &str = "@100% [año] -x.pdf";

fn tool(package: &str, program: &str, dir: &Path, args: &[&str]) -> String {
    let program = locate::find(package, program).unwrap_or_else(|| panic!("falta {program}"));
    let out = Command::new(&program).current_dir(dir).args(args).output().unwrap();
    assert!(out.status.success(), "{program:?} {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// Un PDF con una frase distinta en cada página.
fn document(dir: &Path, name: &str, pages: usize) -> PathBuf {
    let sources: Vec<String> = (1..=pages)
        .map(|n| {
            let file = format!("{name}.{n}.txt");
            let text = format!(
                "%%MediaBox 0 0 595 842\n%%Font F Times-Roman Latin\nBT /F 22 Tf 72 700 Td (Hoja {n} de {pages}) Tj \
                 0 -60 Td (El a\\361o pasado el cami\\363n circul\\363 por C\\341diz.) Tj ET\n"
            );
            fs::write(dir.join(&file), text).unwrap();
            file
        })
        .collect();
    let mut args = vec!["create", "-o", "creado.pdf"];
    args.extend(sources.iter().map(String::as_str));
    tool("mupdf", "mutool", dir, &args);
    fs::rename(dir.join("creado.pdf"), dir.join(name)).unwrap();
    sources.iter().for_each(|f| fs::remove_file(dir.join(f)).unwrap());
    dir.join(name)
}

/// El mismo documento, pero cada página es una foto.
fn scan(dir: &Path, name: &str, pages: usize) -> PathBuf {
    document(dir, "digital.pdf", pages);
    tool("mupdf", "mutool", dir, &["draw", "-q", "-r", "200", "-o", "foto%d.png", "digital.pdf"]);
    let photos: Vec<String> = (1..=pages).map(|n| format!("foto{n}.png")).collect();
    let mut args = vec!["-density", "200", "-units", "PixelsPerInch"];
    args.extend(photos.iter().map(String::as_str));
    args.push("fotos.tiff");
    tool("imagemagick", "magick", dir, &args);
    tool("mupdf", "mutool", dir, &["convert", "-o", "escaneado.pdf", "fotos.tiff"]);
    fs::rename(dir.join("escaneado.pdf"), dir.join(name)).unwrap();
    dir.join(name)
}

fn source(path: &Path, password: Option<&str>) -> Source {
    Source { path: path.into(), password: password.map(Into::into) }
}

async fn run(sources: Vec<Source>, action: Action, out: &Path) -> Result<Vec<PathBuf>, Error> {
    pdf::run(&CONVERTER, &Request { sources, action }, out, &JobContext::silent()).await
}

async fn one(path: &Path, action: Action, out: &Path) -> Result<PathBuf, Error> {
    run(vec![source(path, None)], action, out).await.map(|mut f| f.remove(0))
}

fn text(pdf: &Path) -> Vec<String> {
    let out = Command::new(pdftotext()).args(["-layout"]).arg(pdf).arg("-").output().unwrap();
    assert!(out.status.success(), "{pdf:?}: {}", String::from_utf8_lossy(&out.stderr));
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    text.strip_suffix('\u{c}').unwrap_or(&text).split('\u{c}').map(|p| p.trim().to_string()).collect()
}

/// Número de la frase «Hoja N» de cada página.
fn sheets(pdf: &Path) -> Vec<String> {
    text(pdf).iter().map(|p| p.split_whitespace().nth(1).unwrap_or("").to_string()).collect()
}

fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<_> = fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    names
}

fn dirs() -> (TempDir, TempDir) {
    (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap())
}

/// Bloque EXIF mínimo: Orientation = 6 (girar 90°) y Make = "Prueba".
fn add_exif_orientation(photo: &Path) {
    let mut tiff = b"II*\0\x08\0\0\0\x02\0".to_vec();
    tiff.extend(b"\x0f\x01\x02\0\x07\0\0\0\x26\0\0\0");
    tiff.extend(b"\x12\x01\x03\0\x01\0\0\0\x06\0\0\0");
    tiff.extend(b"\0\0\0\0Prueba\0");
    let jpg = fs::read(photo).unwrap();
    let mut out = vec![0xFF, 0xD8, 0xFF, 0xE1];
    out.extend(((tiff.len() + 8) as u16).to_be_bytes());
    out.extend(b"Exif\0\0");
    out.extend(tiff);
    out.extend(&jpg[2..]);
    fs::write(photo, out).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn unir_pdf_fotos_y_documentos() {
    let (dir, out) = dirs();
    let a = document(dir.path(), RARO, 2);
    let photo = dir.path().join("foto.jpg");
    // Guardada tumbada, con la etiqueta que pide girarla.
    tool("imagemagick", "magick", dir.path(), &["-size", "400x200", "xc:red", "foto.jpg"]);
    add_exif_orientation(&photo);
    let note = dir.path().join("nota.md");
    fs::write(&note, "# Nota\n\nAñadida al final.").unwrap();
    let sources = [&a, &photo, &note].map(|p| source(p, None)).into();
    let file = run(sources, Action::Merge, out.path()).await.unwrap().remove(0);
    assert_eq!(names(out.path()), ["@100% [año] -x (unido).pdf"]);
    let pages = text(&file);
    assert_eq!(pages.len(), 4, "{pages:?}");
    assert!(pages[0].starts_with("Hoja 1") && pages[1].starts_with("Hoja 2") && pages[3].contains("Añadida al final"), "{pages:?}");
    let boxes = tool("mupdf", "mutool", out.path(), &["pages", file.to_str().unwrap(), "3"]);
    assert!(boxes.contains(r#"r="150" t="300""#), "la foto no quedó derecha: {boxes}");

    let e = run(vec![source(&a, None)], Action::Merge, out.path()).await.unwrap_err();
    assert!(e.to_string().contains("al menos dos"), "{e}");
}

#[tokio::test(flavor = "multi_thread")]
async fn organizar_y_dividir() {
    let (dir, out) = dirs();
    let doc = document(dir.path(), RARO, 12);
    let before = fs::read(&doc).unwrap();
    let pages = [(12, 0), (1, 90), (3, -90)].map(|(page, turn)| Page { page, turn }).into();
    let file = one(&doc, Action::Organize { pages }, out.path()).await.unwrap();
    assert_eq!(sheets(&file)[0], "12");
    let boxes = tool("mupdf", "mutool", out.path(), &["pages", file.to_str().unwrap()]);
    let turns: Vec<_> = boxes.lines().filter(|l| l.contains("Rotate") && !l.contains("\"0\"")).collect();
    assert_eq!(turns, [r#"<Rotate v="90" />"#, r#"<Rotate v="270" />"#]);
    assert_eq!(boxes.matches("<page ").count(), 3);

    let parts = one(&doc, Action::Split { by: SplitBy::Every(5) }, out.path()).await.unwrap();
    assert_eq!(parts.file_name().unwrap(), "@100% [año] -x (partes)");
    assert_eq!(names(&parts), ["01-05", "06-10", "11-12"].map(|p| format!("@100% [año] -x {p}.pdf")));
    assert_eq!(sheets(&parts.join("@100% [año] -x 06-10.pdf")), ["6", "7", "8", "9", "10"]);
    let single = one(&doc, Action::Split { by: SplitBy::Every(1) }, out.path()).await.unwrap();
    assert_eq!(names(&single)[8], "@100% [año] -x 09.pdf");

    let parts = one(&doc, Action::Split { by: SplitBy::Ranges("2-3, 11-".into()) }, out.path()).await.unwrap();
    assert_eq!(names(&parts), ["@100% [año] -x 11-12.pdf", "@100% [año] -x 2-3.pdf"]);
    let only = one(&doc, Action::Split { by: SplitBy::Ranges("4".into()) }, out.path()).await.unwrap();
    assert!(only.is_file() && sheets(&only) == ["4"]);

    assert_eq!(fs::read(&doc).unwrap(), before, "el original cambió");
}

#[tokio::test(flavor = "multi_thread")]
async fn comprimir_solo_si_merece_la_pena() {
    let (dir, out) = dirs();
    tool("imagemagick", "magick", dir.path(), &["-size", "3600x4500", "plasma:red-blue", "-quality", "95", "foto.jpg"]);
    let photo = CONVERTER.convert(&dir.path().join("foto.jpg"), "pdf", dir.path(), &Options::default(), &JobContext::silent()).await.unwrap().remove(0);
    let size = |p: &Path| fs::metadata(p).unwrap().len();
    // El JPG va dentro tal cual.
    let jpg = size(&dir.path().join("foto.jpg"));
    assert!(size(&photo).abs_diff(jpg) < 5000, "{} y {jpg}", size(&photo));

    let mut last = size(&photo);
    for level in [Level::Print, Level::Balanced, Level::Screen] {
        let file = one(&photo, Action::Compress { level }, out.path()).await.unwrap();
        assert!(size(&file) < last, "{level:?}: {} y antes {last}", size(&file));
        last = size(&file);
        if let Level::Screen = level {
            let e = one(&file, Action::Compress { level }, out.path()).await.unwrap_err();
            assert!(e.to_string().contains("ya está bien comprimido"), "{e}");
        }
    }
    assert_eq!(names(out.path()).len(), 3);
}

#[tokio::test(flavor = "multi_thread")]
async fn contrasenas() {
    let (dir, out) = dirs();
    let doc = document(dir.path(), RARO, 2);
    let key = " clave ñ #1 ";
    let locked = one(&doc, Action::Protect { new_password: key.into() }, out.path()).await.unwrap();
    let info = |path: PathBuf, password: Option<&'static str>| async move { pdf::info(&source(&path, password), &JobContext::silent()).await.unwrap() };
    assert_eq!(info(locked.clone(), None).await.access, Access::Locked);
    assert_eq!(info(locked.clone(), Some("mala")).await.access, Access::Locked);
    let open = info(locked.clone(), Some(key)).await;
    assert_eq!((open.access, open.pages, open.encrypted), (Access::Full, 2, true));
    // Otro lector tampoco lo abre sin ella.
    assert!(!Command::new(pdftotext()).arg(&locked).arg("-").output().unwrap().status.success());

    for (password, expected) in [(None, "tiene contraseña"), (Some("mala"), "no es correcta")] {
        let e = run(vec![source(&locked, password)], Action::Unlock, out.path()).await.unwrap_err();
        assert!(e.to_string().contains(expected), "{e}");
    }
    let free = run(vec![source(&locked, Some(key))], Action::Unlock, out.path()).await.unwrap().remove(0);
    assert_eq!(sheets(&free), ["1", "2"]);
    let both = run(vec![source(&locked, Some(key)), source(&doc, None)], Action::Merge, out.path()).await.unwrap().remove(0);
    assert_eq!(sheets(&both), ["1", "2", "1", "2"]);
    let e = one(&doc, Action::Unlock, out.path()).await.unwrap_err();
    assert!(e.to_string().contains("no tiene contraseña"), "{e}");
    // La conversión normal lo explica.
    let e = CONVERTER.convert(&locked, "png", out.path(), &Options::default(), &JobContext::silent()).await.unwrap_err();
    assert!(e.to_string().contains("tiene contraseña"), "{e}");

    // Se lee sin contraseña, pero su autor no permite cambiarlo.
    fs::rename(&doc, dir.path().join("a.pdf")).unwrap();
    tool("qpdf", "qpdf", dir.path(), &["a.pdf", "--encrypt", "--owner-password=jefe", "--bits=256", "--modify=none", "--extract=n", "--", "solo.pdf"]);
    let limited = dir.path().join("solo.pdf");
    assert_eq!(info(limited.clone(), None).await.access, Access::ReadOnly);
    assert_eq!(pdf::thumbnails(&source(&limited, None), 1, 9, 120, &JobContext::silent()).await.unwrap().len(), 2);
    for action in [Action::Unlock, Action::Text, Action::Split { by: SplitBy::Every(1) }] {
        let e = one(&limited, action, out.path()).await.unwrap_err();
        assert!(e.to_string().contains("contraseña de permisos"), "{e}");
    }
    assert!(run(vec![source(&limited, Some("jefe"))], Action::Unlock, out.path()).await.is_ok());
    assert!(names(out.path()).iter().all(|n| !n.starts_with('.')));
}

#[tokio::test(flavor = "multi_thread")]
async fn imagenes_y_texto() {
    let (dir, out) = dirs();
    let doc = document(dir.path(), RARO, 14);
    let folder = one(&doc, Action::Images { format: "jpg".into(), dpi: 72 }, out.path()).await.unwrap();
    assert_eq!(names(&folder).len(), 14);
    assert_eq!(names(&folder)[8], "@100% [año] -x 09.jpg");
    let size = |f: &Path| tool("imagemagick", "magick", f.parent().unwrap(), &["identify", "-format", "%m %w %h ", &format!("./{}", f.file_name().unwrap().to_string_lossy().replace('%', "%%").replace('[', "\\["))]);
    fs::copy(folder.join("@100% [año] -x 09.jpg"), dir.path().join("i.jpg")).unwrap();
    assert_eq!(size(&dir.path().join("i.jpg")), "JPEG 595 842 ");

    let txt = one(&doc, Action::Text, out.path()).await.unwrap();
    let read = fs::read_to_string(txt).unwrap();
    assert!(read.contains("Hoja 14 de 14") && read.contains("El año pasado el camión circuló por Cádiz."), "{read}");

    // Una sola página no necesita carpeta, y un documento pasa antes por PDF.
    let note = dir.path().join("nota.md");
    fs::write(&note, "# Nota").unwrap();
    let png = CONVERTER.convert(&note, "png", out.path(), &Options::default(), &JobContext::silent()).await.unwrap();
    assert_eq!(png, [out.path().join("nota.png")]);
    assert!(png[0].is_file());
}

/// Dónde está una palabra, en puntos desde arriba a la izquierda.
fn position(pdf: &Path, word: &str) -> (f32, f32) {
    let xml = String::from_utf8(Command::new(pdftotext()).arg("-bbox").arg(pdf).arg("-").output().unwrap().stdout).unwrap();
    let line = xml.lines().find(|l| l.contains(&format!(">{word}<"))).unwrap_or_else(|| panic!("falta «{word}» en {xml}"));
    let value = |key: &str| line.split_once(&format!("{key}=\"")).unwrap().1.split('"').next().unwrap().parse().unwrap();
    (value("xMin"), value("yMax"))
}

#[tokio::test(flavor = "multi_thread")]
async fn reconocer_texto() {
    let (dir, out) = dirs();
    let doc = scan(dir.path(), "escaneo.pdf", 2);
    // Tercera página, tumbada en el papel y girada por el visor. Cuarta, ya digital.
    tool("qpdf", "qpdf", dir.path(), &["--empty", "--pages", "escaneo.pdf", "1", "--", "--rotate=+270:1", "una.pdf"]);
    tool("mupdf", "mutool", dir.path(), &["draw", "-q", "-r", "200", "-o", "tumbada.png", "una.pdf"]);
    tool("imagemagick", "magick", dir.path(), &["tumbada.png", "-density", "200", "-units", "PixelsPerInch", "tumbada.tiff"]);
    tool("mupdf", "mutool", dir.path(), &["convert", "-o", "tumbada.pdf", "tumbada.tiff"]);
    tool("qpdf", "qpdf", dir.path(), &["--empty", "--pages", "escaneo.pdf", "tumbada.pdf", "digital.pdf", "2", "--", "--rotate=+90:3", "mezcla.pdf"]);
    assert_eq!(text(&doc), ["", ""]);
    let e = one(&doc, Action::Text, out.path()).await.unwrap_err();
    assert!(e.to_string().contains("OCR"), "{e}");

    let mixed = dir.path().join("mezcla.pdf");
    let file = one(&mixed, Action::Ocr { languages: "spa+eng".into() }, out.path()).await.unwrap();
    let pages = text(&file);
    assert_eq!(pages.len(), 4);
    for (page, sheet) in pages.iter().zip(["Hoja 1", "Hoja 2", "Hoja 1", "Hoja 2"]) {
        assert!(page.contains(sheet) && page.contains("El año pasado el camión circuló por Cádiz."), "{pages:?}");
        assert_eq!(page.matches("Cádiz").count(), 1, "texto duplicado");
    }
    // El texto cae encima de lo que se ve.
    let (seen, read) = (position(&dir.path().join("digital.pdf"), "camión"), position(&file, "camión"));
    assert!((seen.0 - read.0).abs() < 4.0 && (seen.1 - read.1).abs() < 8.0, "{seen:?} y {read:?}");
    // Y lo que se ve no cambia.
    for (pdf, name) in [(&mixed, "antes%d.png"), (&file, "despues%d.png")] {
        tool("mupdf", "mutool", dir.path(), &["draw", "-q", "-r", "60", "-o", name, pdf.to_str().unwrap()]);
    }
    for n in 1..=4 {
        let read = |name: &str| fs::read(dir.path().join(format!("{name}{n}.png"))).unwrap();
        assert!(read("antes") == read("despues"), "la página {n} cambió de aspecto");
    }

    let e = one(&file, Action::Ocr { languages: "spa".into() }, out.path()).await.unwrap_err();
    assert!(e.to_string().contains("ya tiene texto"), "{e}");
    let e = one(&doc, Action::Ocr { languages: "xx9".into() }, out.path()).await.unwrap_err();
    assert!(e.to_string().contains("no está disponible"), "{e}");
    // También con la foto suelta.
    let photo = one(&dir.path().join("foto2.png"), Action::Ocr { languages: "spa".into() }, out.path()).await.unwrap();
    assert!(text(&photo)[0].contains("Hoja 2"));
}

#[tokio::test(flavor = "multi_thread")]
async fn cancelar_y_archivos_danados() {
    let (dir, out) = dirs();
    let doc = scan(dir.path(), "largo.pdf", 12);
    let cancel = CancellationToken::new();
    let stop = cancel.clone();
    let ctx = JobContext::new(cancel, move |p| if p > 0.0 { stop.cancel() });
    let request = Request { sources: vec![source(&doc, None)], action: Action::Ocr { languages: "spa".into() } };
    let e = pdf::run(&CONVERTER, &request, out.path(), &ctx).await.unwrap_err();
    assert!(matches!(e, Error::Cancelled), "{e}");
    tokio::time::sleep(Duration::from_millis(300)).await;
    let alive = String::from_utf8(Command::new("/bin/ps").args(["-axo", "command"]).output().unwrap().stdout).unwrap();
    assert!(!alive.contains(out.path().to_str().unwrap()), "quedan procesos vivos");

    let broken = dir.path().join("roto.pdf");
    let whole = fs::read(dir.path().join("digital.pdf")).unwrap();
    fs::write(&broken, &whole[..300]).unwrap();
    let fake = dir.path().join("falso.pdf");
    fs::write(&fake, "hola").unwrap();
    for file in [&broken, &fake] {
        for action in [Action::Unlock, Action::Text, Action::Compress { level: Level::Screen }] {
            let e = one(file, action, out.path()).await.unwrap_err().to_string();
            assert!(e.contains("dañado") || e.contains("no es un PDF"), "{e}");
        }
    }
    assert_eq!(names(out.path()), Vec::<String>::new());
}

#[tokio::test(flavor = "multi_thread")]
async fn comprimir_conserva_los_formularios() {
    let (dir, out) = dirs();
    let filler = "q 1 0 0 1 0 0 cm Q\n".repeat(4000);
    let raw = format!(
        "%PDF-1.7\n1 0 obj<</Type/Catalog/Pages 2 0 R/AcroForm<</Fields[4 0 R 6 0 R]>>>>endobj\n\
         2 0 obj<</Type/Pages/Kids[3 0 R]/Count 1>>endobj\n\
         3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 300 300]/Annots[4 0 R 6 0 R]/Contents 5 0 R>>endobj\n\
         4 0 obj<</Type/Annot/Subtype/Widget/FT/Tx/T(nombre)/V(Ana)/Rect[10 10 200 40]/P 3 0 R>>endobj\n\
         6 0 obj<</Type/Annot/Subtype/Widget/FT/Sig/T(firma)/Rect[10 60 200 90]/P 3 0 R>>endobj\n\
         5 0 obj<</Length {}>>stream\n{filler}\nendstream endobj\ntrailer<</Root 1 0 R/Size 7>>\n",
        filler.len()
    );
    let form = dir.path().join("formulario.pdf");
    fs::write(&form, raw).unwrap();
    let info = pdf::info(&source(&form, None), &JobContext::silent()).await.unwrap();
    assert!(info.form && info.signed && info.pages == 1, "{info:?}");
    let file = one(&form, Action::Compress { level: Level::Screen }, out.path()).await.unwrap();
    let json = tool("qpdf", "qpdf", out.path(), &["--json", "--json-key=acroform", file.to_str().unwrap()]);
    assert!(json.contains("nombre") && json.contains("Ana"), "{json}");
}
