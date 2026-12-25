//! Documentos, hojas, libros, datos y comprimidos, comprobando el texto que
//! queda en el resultado. Necesita todos los motores instalados.

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, LazyLock},
    time::Duration,
};
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;
use convertbox_core::{Error, JobContext, Options, convert::Converter, detect, formats, locate};

/// Compartido por todas las pruebas, para que el reparto de núcleos sea real.
static CONVERTER: LazyLock<Arc<Converter>> = LazyLock::new(Default::default);

const DOCUMENTS: &[&str] = &["docx", "odt", "rtf", "md", "html", "txt", "tex", "rst", "epub", "mobi", "azw3", "fb2", "pdf"];
fn pdftotext() -> PathBuf {
    locate::activated().join("calibre/calibre.app/Contents/utils.app/Contents/MacOS/pdftotext")
}

const INFORME: &str = "# Informe de otoño\n\nTexto con **negrita**, «comillas» y 25 €.\n\n\
| Ciudad | Población |\n|---|---|\n| Cádiz | 113066 |\n\n![Foto](foto.png)\n\n## Segunda parte\n\n1. Uno\n2. Dos\n";

fn run(program: &Path, args: &[&str]) -> String {
    let out = Command::new(program).args(args).output().unwrap();
    assert!(out.status.success(), "{program:?} {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn tool(package: &str, program: &str, args: &[&str]) -> String {
    run(&locate::find(package, program).unwrap_or_else(|| panic!("falta {program}")), args)
}

fn s(p: &Path) -> &str {
    p.to_str().unwrap()
}

async fn convert(input: &Path, to: &str, out: &Path) -> Result<Vec<PathBuf>, Error> {
    CONVERTER.convert(input, to, out, &Options::default(), &JobContext::silent()).await
}

type Check = fn(&[PathBuf], &str) -> Result<(), String>;

/// Convierte a la vez y reúne todos los fallos. Cada trabajo usa su carpeta.
async fn all(jobs: Vec<(PathBuf, &'static str)>, check: Check) {
    let mut set = JoinSet::new();
    for (input, to) in jobs {
        set.spawn(async move {
            let name = format!("{} → {to}", input.file_name().unwrap().to_string_lossy());
            let out = tempfile::tempdir().unwrap();
            let files = convert(&input, to, out.path()).await.map_err(|e| format!("{name}: {e}"))?;
            check(&files, to).map_err(|e| format!("{name}: {e}"))
        });
    }
    let failures: Vec<String> = set.join_all().await.into_iter().filter_map(Result::err).collect();
    assert!(failures.is_empty(), "{} fallos:\n{}", failures.len(), failures.join("\n"));
}

fn detected(file: &Path) -> &'static str {
    detect::detect(file).unwrap().id
}

/// Texto de un documento, leído con un programa distinto del que lo creó si se puede.
fn text_of(file: &Path) -> String {
    match detected(file) {
        "pdf" => run(pdftotext().as_ref(), &["-layout", s(file), "-"]),
        "docx" | "odt" | "epub" | "rtf" => tool("pandoc", "pandoc", &["-s", "-t", "plain", "--wrap=none", s(file)]),
        "mobi" | "azw3" => {
            let out = tempfile::tempdir().unwrap();
            let txt = out.path().join("x.txt");
            tool("calibre", "ebook-convert", &[s(file), s(&txt)]);
            fs::read_to_string(txt).unwrap()
        }
        _ => fs::read_to_string(file).unwrap(),
    }
}

fn check_document(files: &[PathBuf], to: &str) -> Result<(), String> {
    // Con imágenes, el texto llega dentro de una carpeta.
    let mut file = files[0].clone();
    if file.is_dir() {
        let inside: Vec<PathBuf> = fs::read_dir(&file).unwrap().map(|e| e.unwrap().path()).collect();
        file = inside.iter().find(|p| p.is_file()).ok_or("carpeta sin documento")?.clone();
    }
    if detected(&file) != to {
        return Err(format!("se detecta como {}", detected(&file)));
    }
    let text = text_of(&file).replace("\\'{a}", "á").to_lowercase();
    for word in ["informe de otoño", "negrita", "comillas", "cádiz", "113066", "segunda parte", "dos"] {
        if !text.contains(word) {
            return Err(format!("falta «{word}» en:\n{}", text.chars().take(600).collect::<String>()));
        }
    }
    Ok(())
}

fn informe(dir: &Path) -> PathBuf {
    let md = dir.join("-informe ñ 100% [1].md");
    fs::write(&md, INFORME).unwrap();
    tool("imagemagick", "magick", &["-size", "300x200", "gradient:red-blue", s(&dir.join("foto.png"))]);
    md
}

/// El informe en todos los formatos, creado una vez por prueba.
async fn informes(dir: &Path) -> Vec<PathBuf> {
    let md = informe(dir);
    let mut set = JoinSet::new();
    for to in DOCUMENTS.iter().filter(|t| **t != "md") {
        let (md, dir) = (md.clone(), dir.to_path_buf());
        set.spawn(async move { convert(&md, to, &dir).await.unwrap_or_else(|e| panic!("md → {to}: {e}")).remove(0) });
    }
    let mut made = set.join_all().await;
    made.push(md);
    made.push(old_office(&made, "docx", "doc", dir));
    made.sort();
    made
}

/// Los formatos antiguos no se ofrecen como destino: se crean a mano.
fn old_office(files: &[PathBuf], from: &str, to: &str, dir: &Path) -> PathBuf {
    let source = files.iter().find(|f| detected(f) == from).unwrap();
    let profile = tempfile::tempdir().unwrap();
    let env = format!("-env:UserInstallation=file://{}", s(profile.path()));
    let out = tempfile::tempdir().unwrap();
    tool("libreoffice", "soffice", &[&env, "--headless", "--convert-to", to, "--outdir", s(out.path()), s(source)]);
    let made = fs::read_dir(out.path()).unwrap().next().unwrap().unwrap().path();
    let target = dir.join(format!("antiguo.{to}"));
    fs::copy(made, &target).unwrap();
    target
}

#[tokio::test(flavor = "multi_thread")]
async fn documentos_y_libros_entre_si() {
    let dir = tempfile::tempdir().unwrap();
    let made = informes(dir.path()).await;
    let mut jobs = vec![];
    for file in &made {
        let from = detect::detect(file).unwrap();
        let targets = CONVERTER.targets(from);
        for to in DOCUMENTS.iter().filter(|t| **t != from.id) {
            assert!(targets.iter().any(|t| t.format.id == *to && t.missing.is_empty()), "{} no ofrece {to}", from.id);
            jobs.push((file.clone(), *to));
        }
    }
    assert!(jobs.len() > 150, "solo {} pares", jobs.len());
    all(jobs, check_document).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn las_imagenes_viajan_con_el_documento() {
    let dir = tempfile::tempdir().unwrap();
    let out = tempfile::tempdir().unwrap();
    let md = informe(dir.path());
    let docx = convert(&md, "docx", out.path()).await.unwrap().remove(0);
    let folder = convert(&docx, "md", out.path()).await.unwrap().remove(0);
    let text = fs::read_to_string(folder.join("-informe ñ 100% [1].md")).unwrap();
    let image = text.split(['"', '(', ')']).find(|p| p.ends_with(".png")).expect("sin enlace a la imagen");
    assert!(folder.join(image).is_file(), "enlace roto: {image}");
    let html = convert(&docx, "html", out.path()).await.unwrap().remove(0);
    assert!(fs::read_to_string(html).unwrap().contains("data:image/png;base64"));
}

#[tokio::test(flavor = "multi_thread")]
async fn un_documento_no_descarga_nada() {
    let dir = tempfile::tempdir().unwrap();
    let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    server.set_nonblocking(true).unwrap();
    let url = format!("http://{}/espia.png", server.local_addr().unwrap());
    let page = dir.path().join("web.html");
    fs::write(&page, format!("<html><head><link rel=stylesheet href='{url}'></head><body><p>Hola</p><img src='{url}'></body></html>")).unwrap();
    for to in ["docx", "pdf", "epub", "azw3", "md"] {
        convert(&page, to, dir.path()).await.unwrap_or_else(|e| panic!("{to}: {e}"));
        assert!(server.accept().is_err(), "{to} ha intentado conectarse");
    }
}

const VENTAS: &str = "Ciudad;CP;Teléfono;Precio;Unidades\nCádiz;01001;+34600111222;1,5;1200\nLeón;24001;600333444;1234,567;7\n";

fn check_sheet(files: &[PathBuf], to: &str) -> Result<(), String> {
    if detected(&files[0]) != to {
        return Err(format!("se detecta como {}", detected(&files[0])));
    }
    let text = match to {
        "pdf" => text_of(&files[0]),
        "xlsx" | "ods" => {
            let out = tempfile::tempdir().unwrap();
            let profile = tempfile::tempdir().unwrap();
            let env = format!("-env:UserInstallation=file://{}", s(profile.path()));
            tool("libreoffice", "soffice", &[&env, "--headless", "--convert-to", "csv:Text - txt - csv (StarCalc):9,34,76", "--outdir", s(out.path()), s(&files[0])]);
            fs::read_to_string(fs::read_dir(out.path()).unwrap().next().unwrap().unwrap().path()).unwrap()
        }
        _ => fs::read_to_string(&files[0]).unwrap(),
    };
    let missing: Vec<_> = ["Cádiz", "01001", "+34600111222", "León", "600333444"].into_iter().filter(|w| !text.contains(w)).collect();
    let decimals = ["1.5", "1,5"].iter().any(|n| text.contains(n)) && ["1234.567", "1234,567"].iter().any(|n| text.contains(n));
    if missing.is_empty() && decimals { Ok(()) } else { Err(format!("falta {missing:?}, decimales {decimals}, en:\n{text}")) }
}

#[tokio::test(flavor = "multi_thread")]
async fn hojas_y_datos_entre_si() {
    let dir = tempfile::tempdir().unwrap();
    let csv = dir.path().join("-ventas ñ 100% [1].csv");
    fs::write(&csv, VENTAS).unwrap();
    let mut made = vec![csv.clone()];
    for to in ["xlsx", "ods", "json", "yaml", "toml", "xml"] {
        made.push(convert(&csv, to, dir.path()).await.unwrap().remove(0));
    }
    made.push(old_office(&made, "xlsx", "xls", dir.path()));
    let mut jobs = vec![];
    for file in &made {
        for target in CONVERTER.targets(detect::detect(file).unwrap()) {
            jobs.push((file.clone(), target.format.id));
        }
    }
    assert!(jobs.len() > 50, "solo {} pares", jobs.len());
    all(jobs, check_sheet).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn cada_hoja_de_un_excel_sale_con_su_nombre() {
    let dir = tempfile::tempdir().unwrap();
    // Formato XML de Excel: permite crear un libro con dos hojas a mano.
    let sheet = |n: &str, v: &str| format!("<table:table table:name=\"{n}\"><table:table-row><table:table-cell office:value-type=\"string\"><text:p>{v}</text:p></table:table-cell></table:table-row></table:table>");
    let fods = dir.path().join("libro.fods");
    fs::write(&fods, format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?><office:document xmlns:office=\"urn:oasis:names:tc:opendocument:xmlns:office:1.0\" xmlns:table=\"urn:oasis:names:tc:opendocument:xmlns:table:1.0\" xmlns:text=\"urn:oasis:names:tc:opendocument:xmlns:text:1.0\" office:version=\"1.3\" office:mimetype=\"application/vnd.oasis.opendocument.spreadsheet\"><office:body><office:spreadsheet>{}{}</office:spreadsheet></office:body></office:document>", sheet("Enero", "uno"), sheet("Año nuevo", "dos"))).unwrap();
    let profile = tempfile::tempdir().unwrap();
    let env = format!("-env:UserInstallation=file://{}", s(profile.path()));
    tool("libreoffice", "soffice", &[&env, "--headless", "--convert-to", "xlsx", "--outdir", s(dir.path()), s(&fods)]);
    for to in ["csv", "json"] {
        let files = convert(&dir.path().join("libro.xlsx"), to, dir.path()).await.unwrap();
        let mut names: Vec<_> = files.iter().map(|f| f.file_name().unwrap().to_string_lossy().into_owned()).collect();
        names.sort();
        assert_eq!(names, [format!("libro-Año nuevo.{to}"), format!("libro-Enero.{to}")]);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn presentaciones() {
    let dir = tempfile::tempdir().unwrap();
    let pptx = dir.path().join("-charla ñ.pptx");
    tool("pandoc", "pandoc", &[s(&informe(dir.path())), "-o", s(&pptx), "--resource-path", s(dir.path())]);
    let odp = convert(&pptx, "odp", dir.path()).await.unwrap().remove(0);
    let ppt = old_office(std::slice::from_ref(&pptx), "pptx", "ppt", dir.path());
    let jobs = vec![(pptx.clone(), "pdf"), (odp.clone(), "pdf"), (odp, "pptx"), (ppt.clone(), "pdf"), (ppt, "pptx")];
    all(jobs, |files, to| match (detected(&files[0]) == to, to) {
        (false, _) => Err(format!("se detecta como {}", detected(&files[0]))),
        (_, "pdf") if !text_of(&files[0]).contains("113066") => Err("falta texto".into()),
        _ => Ok(()),
    })
    .await;
}

/// Rutas y contenido de una carpeta, para comparar dos.
fn tree(dir: &Path) -> Vec<(String, Vec<u8>)> {
    fn visit(root: &Path, dir: &Path, out: &mut Vec<(String, Vec<u8>)>) {
        for path in fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()) {
            let name = path.strip_prefix(root).unwrap().to_string_lossy().into_owned();
            if path.is_dir() { visit(root, &path, out) } else { out.push((name, fs::read(&path).unwrap())) }
        }
    }
    let mut out = vec![];
    visit(dir, dir, &mut out);
    out.sort();
    out
}

#[tokio::test(flavor = "multi_thread")]
async fn comprimidos_entre_si() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("origen");
    fs::create_dir_all(source.join("sub carpeta")).unwrap();
    fs::write(source.join("-raro ñ @1.txt"), "hola").unwrap();
    fs::write(source.join(".oculto"), "x").unwrap();
    fs::write(source.join("sub carpeta/datos.bin"), vec![7u8; 300_000]).unwrap();
    let zip = dir.path().join("-copia ñ.zip");
    let program = locate::find("sevenzip", "7zz").unwrap();
    assert!(Command::new(program).current_dir(&source).args(["a", "-bso0", "--", s(&zip), "*"]).status().unwrap().success());
    let kinds = ["zip", "7z", "tar", "gz", "xz", "bz2"];
    for to in &kinds[1..] {
        let made = convert(&zip, to, dir.path()).await.unwrap().remove(0);
        assert_eq!(detected(&made), *to);
        for again in kinds.iter().filter(|k| *k != to).chain(&["folder"]) {
            let out = tempfile::tempdir().unwrap();
            let result = convert(&made, again, out.path()).await.unwrap().remove(0);
            let folder = if result.is_dir() { result } else { convert(&result, "folder", out.path()).await.unwrap().remove(0) };
            assert_eq!(tree(&folder), tree(&source), "{to} → {again}");
            assert_eq!(folder.file_name().unwrap(), "-copia ñ");
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn gz_de_un_solo_archivo_y_carpeta_sin_duplicar() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join("viaje")).unwrap();
    fs::write(dir.path().join("viaje/nota.txt"), "hola").unwrap();
    let make = |kind: &str, out: &str, what: &str| {
        let program = locate::find("sevenzip", "7zz").unwrap();
        assert!(Command::new(program).current_dir(dir.path()).args(["a", "-bso0", kind, out, what]).status().unwrap().success());
    };
    make("-tgzip", "nota.txt.gz", "viaje/nota.txt");
    make("-tzip", "fotos.zip", "viaje");
    let out = tempfile::tempdir().unwrap();
    let single = convert(&dir.path().join("nota.txt.gz"), "folder", out.path()).await.unwrap().remove(0);
    assert_eq!(tree(&single), [("nota.txt".to_string(), b"hola".to_vec())]);
    let folder = convert(&dir.path().join("fotos.zip"), "folder", out.path()).await.unwrap().remove(0);
    assert_eq!(folder, out.path().join("fotos"));
    assert_eq!(tree(&folder).len(), 1);
    assert!(folder.join("nota.txt").is_file());
}

fn is_clean(dir: &Path) -> bool {
    fs::read_dir(dir).unwrap().all(|e| !e.unwrap().file_name().to_string_lossy().starts_with(".convertbox"))
}

#[tokio::test(flavor = "multi_thread")]
async fn los_archivos_malos_dan_un_error_claro() {
    let dir = tempfile::tempdir().unwrap();
    let md = informe(dir.path());
    let p = |n: &str| dir.path().join(n);
    for to in ["docx", "epub"] {
        let good = convert(&md, to, dir.path()).await.unwrap().remove(0);
        let bytes = fs::read(&good).unwrap();
        fs::write(p(&format!("roto.{to}")), &bytes[..bytes.len() / 2]).unwrap();
        fs::remove_file(good).unwrap();
    }
    fs::write(p("roto.json"), "{\"a\": ").unwrap();
    fs::write(p("s.txt"), "secreto").unwrap();
    for out in ["clave.zip", "clave.7z"] {
        let mut args = vec!["a", "-bso0", "-pclave"];
        if out.ends_with("7z") {
            args.push("-mhe=on");
        }
        let (out, txt) = (p(out), p("s.txt"));
        args.extend([s(&out), s(&txt)]);
        tool("sevenzip", "7zz", &args);
    }
    // Un enlace que sube fuera de la carpeta de extracción.
    let mut tar = vec![0u8; 1536];
    tar[..6].copy_from_slice(b"enlace");
    tar[100..107].copy_from_slice(b"0000777");
    tar[124..135].copy_from_slice(b"00000000000");
    tar[156] = b'2';
    tar[157..172].copy_from_slice(b"../../../../etc");
    tar[257..265].copy_from_slice(b"ustar\x0000");
    tar[148..156].copy_from_slice(b"        ");
    let sum: u32 = tar[..512].iter().map(|b| *b as u32).sum();
    tar[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
    fs::write(p("malo.tar"), tar).unwrap();

    let before = fs::read_dir(dir.path()).unwrap().count();
    for (name, to, expected) in [
        ("roto.docx", "pdf", "dañado"),
        ("roto.docx", "md", "dañado"),
        ("roto.epub", "pdf", "dañado"),
        ("roto.json", "yaml", "no es válido"),
        ("clave.zip", "folder", "contraseña"),
        ("clave.7z", "zip", "contraseña"),
        ("malo.tar", "folder", "fuera de su carpeta"),
    ] {
        let e = convert(&p(name), to, dir.path()).await.expect_err(name).to_string();
        println!("{name} → {to}: {e}");
        assert!(e.contains(expected) && e.len() < 400, "{name}: {e}");
    }
    assert!(is_clean(dir.path()));
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), before);
}

#[tokio::test(flavor = "multi_thread")]
async fn cancelar_un_documento_detiene_todos_sus_procesos() {
    let dir = tempfile::tempdir().unwrap();
    let txt = dir.path().join("largo.txt");
    fs::write(&txt, "Una línea cualquiera del libro.\n".repeat(400_000)).unwrap();
    for to in ["docx", "azw3"] {
        let cancel = CancellationToken::new();
        let ctx = JobContext::new(cancel.clone(), |_| {});
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(1500)).await;
            cancel.cancel();
        });
        let e = CONVERTER.convert(&txt, to, dir.path(), &Options::default(), &ctx).await.unwrap_err();
        assert!(matches!(e, Error::Cancelled), "{to}: {e}");
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    let alive = run("/bin/ps".as_ref(), &["-axo", "command"]);
    assert!(!alive.contains(s(dir.path())), "quedan procesos vivos");
    assert!(is_clean(dir.path()));
}

#[test]
fn cada_formato_se_ofrece_a_algun_destino() {
    for format in formats::FORMATS.iter().filter(|f| f.id != "folder") {
        assert!(!CONVERTER.targets(format).is_empty(), "{} no se convierte a nada", format.id);
    }
}

/// Cambia la fuente del tema de un DOCX por una que nadie tiene.
fn with_font(docx: &Path, font: &str, out: &Path) {
    use std::io::{Read, Write};
    let mut from = zip::ZipArchive::new(fs::File::open(docx).unwrap()).unwrap();
    let mut to = zip::ZipWriter::new(fs::File::create(out).unwrap());
    for i in 0..from.len() {
        let mut part = from.by_index(i).unwrap();
        let mut bytes = Vec::new();
        part.read_to_end(&mut bytes).unwrap();
        let name = part.name().unwrap().into_owned();
        if name.contains("theme") {
            bytes = String::from_utf8(bytes).unwrap().replace("Aptos Display", font).replace("Aptos", font).into_bytes();
        }
        to.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        to.write_all(&bytes).unwrap();
    }
    to.finish().unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn una_fuente_que_falta_no_estropea_los_numeros() {
    let dir = tempfile::tempdir().unwrap();
    let docx = convert(&informe(dir.path()), "docx", dir.path()).await.unwrap().remove(0);
    for font in ["Aptos", "Fuente Inventada"] {
        let input = dir.path().join(format!("{font}.docx"));
        with_font(&docx, font, &input);
        let pdf = convert(&input, "pdf", dir.path()).await.unwrap().remove(0);
        assert!(text_of(&pdf).contains("113066"), "{font}: {}", text_of(&pdf));
        assert!(!String::from_utf8_lossy(&fs::read(&pdf).unwrap()).contains("Libertine"), "{font}");
    }
}
