//! Herramientas PDF: unir, ordenar, dividir, comprimir, contraseñas y texto.
//!
//! Cada una deja un archivo nuevo. Las contraseñas pasan a los programas en
//! archivos de la carpeta temporal privada, porque cualquier usuario del equipo
//! puede ver los argumentos de un programa en marcha.

use crate::{
    Error, JobContext, Options, Result,
    convert::Converter,
    detect,
    engines::mupdf::{self, mutool, page_sides},
    locate, output, runner,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use tokio::{process::Command, task::JoinSet};

const QPDF: &str = "qpdf";
const OCR_DPI: f32 = 300.0;
/// Tesseract no admite imágenes de más de 32767 píxeles.
const OCR_MAX_SIDE: f32 = 10_000.0;
/// Con menos letras que estas, una página es un escaneo con un sello o un número.
const ENOUGH_TEXT: usize = 20;
/// Por debajo de esta seguridad media, puede que la página esté al revés.
const SURE: f32 = 75.0;
/// Tesseract lee bien hasta unos 2 grados; a partir de 3 pierde casi todo.
const MIN_SKEW: f32 = 1.0;
/// Gira la capa de texto `o.pdf` alrededor de su centro y le da el tamaño de la página.
const TURN_LAYER: &str = r#"
var file = scriptArgs[0], turn = scriptArgs[1] * Math.PI / 180, width = +scriptArgs[2], height = +scriptArgs[3];
var doc = new PDFDocument(file), page = doc.findPage(0), box = page.get("MediaBox");
var cos = Math.cos(turn), sin = Math.sin(turn), x = box.get(2) / 2, y = box.get(3) / 2;
var matrix = [cos, sin, -sin, cos, width / 2 - x * cos + y * sin, height / 2 - x * sin - y * cos];
matrix = matrix.map(function (n) { return n.toFixed(6) }).join(" ");
page.put("Contents", doc.addStream("q " + matrix + " cm\n" + page.get("Contents").readStream().asString() + "\nQ\n"));
page.put("MediaBox", [0, 0, width, height]);
doc.save("turned-" + file);
"#;

#[derive(Debug, Clone, Deserialize)]
pub struct Source {
    pub path: PathBuf,
    #[serde(default)]
    pub password: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Request {
    pub sources: Vec<Source>,
    pub action: Action,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "tool", rename_all = "lowercase")]
pub enum Action {
    /// Admite cualquier archivo que se pueda convertir en PDF.
    Merge,
    /// Las páginas que quedan, en su nuevo orden.
    Organize { pages: Vec<Page> },
    Split { by: SplitBy },
    Compress { level: Level },
    Protect { new_password: String },
    Unlock,
    Images { format: String, dpi: u32 },
    Text,
    Ocr { languages: String },
}

#[derive(Debug, Clone, Copy, Deserialize)]
pub struct Page {
    pub page: usize,
    /// Giro añadido, en grados a la derecha.
    #[serde(default)]
    pub turn: i32,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SplitBy {
    Every(usize),
    /// Como «1-3, 5, 8-».
    Ranges(String),
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Screen,
    Balanced,
    Print,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Info {
    pub access: Access,
    pub pages: usize,
    pub encrypted: bool,
    /// Cualquier cambio anula la firma.
    pub signed: bool,
    pub form: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Access {
    Full,
    /// Se puede leer, pero su autor limita los cambios con otra contraseña.
    ReadOnly,
    /// No se abre sin contraseña.
    Locked,
}

impl Action {
    /// Lo que se añade al nombre del original.
    fn suffix(&self) -> &'static str {
        match self {
            Action::Merge => " (unido)",
            Action::Organize { .. } => " (organizado)",
            Action::Split { .. } => " (partes)",
            Action::Compress { .. } => " (comprimido)",
            Action::Protect { .. } => " (protegido)",
            Action::Unlock => " (sin contraseña)",
            Action::Ocr { .. } => " (con texto)",
            Action::Images { .. } | Action::Text => "",
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            Action::Merge => "Unir",
            Action::Organize { .. } => "Organizar",
            Action::Split { .. } => "Dividir",
            Action::Compress { .. } => "Comprimir",
            Action::Protect { .. } => "Poner contraseña",
            Action::Unlock => "Quitar contraseña",
            Action::Images { .. } => "Imágenes",
            Action::Text => "Texto",
            Action::Ocr { .. } => "Reconocer texto",
        }
    }
}

/// Páginas, protección y firma de un PDF.
pub async fn info(source: &Source, ctx: &JobContext) -> Result<Info> {
    let dir = tempfile::Builder::new().prefix("transmuta-pdf-").tempdir()?;
    read_info(source, dir.path(), ctx).await
}

/// Miniaturas PNG de `count` páginas a partir de `first`.
pub async fn thumbnails(source: &Source, first: usize, count: usize, side: u32, ctx: &JobContext) -> Result<Vec<Vec<u8>>> {
    let dir = tempfile::Builder::new().prefix("transmuta-pdf-").tempdir()?;
    let info = read_info(source, dir.path(), ctx).await?;
    let last = (first + count - 1).min(info.pages);
    let (mut pdf, mut from) = (dir.path().join("plain.pdf"), first);
    if info.encrypted && info.access != Access::Locked {
        // Solo estas páginas: descifrar el documento entero en cada tanda es muy lento.
        let mut cmd = qpdf_command(dir.path())?;
        cmd.args(password_arg(source, dir.path())?).arg("--decrypt").arg(&source.path);
        cmd.args(["--pages", ".", &format!("{first}-{last}"), "--", "plain.pdf"]);
        let result = runner::run(QPDF, cmd, ctx, |_| {}).await;
        let _ = fs::remove_file(dir.path().join("clave"));
        result.map_err(explain)?;
        from = 1;
    } else {
        pdf = plain(source, &info, dir.path(), ctx).await?;
    }
    let mut cmd = mutool(dir.path())?;
    cmd.args(["draw", "-q", "-w", &side.to_string(), "-h", &side.to_string(), "-o", "m%d.png"]);
    let to = from + last - first;
    cmd.arg(pdf).arg(format!("{from}-{to}"));
    runner::run("MuPDF", cmd, ctx, |_| {}).await?;
    (from..=to).map(|n| Ok(fs::read(dir.path().join(format!("m{n}.png")))?)).collect()
}

/// Ejecuta una herramienta y deja el resultado en `out_dir`.
pub async fn run(converter: &Arc<Converter>, request: &Request, out_dir: &Path, ctx: &JobContext) -> Result<Vec<PathBuf>> {
    let first = request.sources.first().ok_or_else(|| Error::Invalid("Falta el archivo.".into()))?;
    let stem = first.path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let work = output::work_dir(out_dir)?;
    let dir = work.path();
    let done = |file: &Path, ext: &str| {
        ctx.check()?;
        output::place(file, out_dir, &format!("{stem}{}", request.action.suffix()), ext).map(|f| vec![f])
    };

    if let Action::Merge = request.action {
        return done(&merge(converter, &request.sources, dir, ctx).await?, "pdf");
    }
    let mut source = first.clone();
    if let (Action::Ocr { .. }, false) = (&request.action, is_pdf(&source.path)) {
        // La foto de un documento también se puede reconocer.
        source.path = to_pdf(converter, &source.path, dir, "foto", ctx).await?.remove(0);
    }
    let info = read_info(&source, dir, ctx).await?;
    require_full(&source, &info)?;
    if let (Action::Unlock, false) = (&request.action, info.encrypted) {
        return Err(Error::Invalid("Este PDF no tiene contraseña.".into()));
    }
    let pdf = plain(&source, &info, dir, ctx).await?;
    let out = dir.join("out.pdf");

    match &request.action {
        Action::Merge => unreachable!("ya resuelto"),
        Action::Unlock => done(&pdf, "pdf"),
        Action::Organize { pages } => {
            let _permit = converter.permit(1, ctx).await?;
            // Con miles de páginas, la lista no cabría en la línea de órdenes.
            qpdf(dir, vec!["@args".into()], Some(&organize(pages, info.pages)?.join("\n")), ctx).await?;
            done(&out, "pdf")
        }
        Action::Split { by } => {
            let _permit = converter.permit(1, ctx).await?;
            let parts = split(by, info.pages, &stem, dir, ctx).await?;
            match fs::read_dir(&parts)?.count() {
                1 => done(&fs::read_dir(&parts)?.next().expect("hay una")?.path(), "pdf"),
                _ => done(&parts, ""),
            }
        }
        Action::Compress { level } => {
            let _permit = converter.permit(1, ctx).await?;
            done(&compress(&pdf, *level, &info, dir, ctx).await?, "pdf")
        }
        Action::Protect { new_password } => {
            let password = valid_password(new_password)?;
            let secret = ["--encrypt", &format!("--user-password={password}"), &format!("--owner-password={password}"), "--bits=256", "--"].join("\n");
            qpdf(dir, vec!["plain.pdf".into(), "@args".into(), "out.pdf".into()], Some(&secret), ctx).await?;
            done(&out, "pdf")
        }
        Action::Images { format, dpi } => {
            let format = if format == "png" { "png" } else { "jpg" };
            let workers = crate::performance_cores();
            let _permit = converter.permit(workers, ctx).await?;
            let options = Options { dpi: Some(*dpi), ..Default::default() };
            done(&mupdf::to_images(&pdf, &stem, format, dir, workers, &options, ctx).await?, format)
        }
        Action::Text => done(&mupdf::to_text(&pdf, dir, ctx).await?, "txt"),
        Action::Ocr { languages } => done(&ocr(converter, &pdf, languages, dir, ctx).await?, "pdf"),
    }
}

fn is_pdf(path: &Path) -> bool {
    detect::detect(path).is_ok_and(|f| f.id == "pdf")
}

/// Ejecuta qpdf dentro de `dir`. Los argumentos secretos o muy largos van en
/// el archivo `args`, uno por línea.
async fn qpdf(dir: &Path, args: Vec<String>, file: Option<&str>, ctx: &JobContext) -> Result<()> {
    if let Some(file) = file {
        fs::write(dir.join("args"), file)?;
    }
    let mut cmd = qpdf_command(dir)?;
    cmd.args(args);
    let result = runner::run(QPDF, cmd, ctx, |_| {}).await;
    if file.is_some() {
        fs::remove_file(dir.join("args"))?;
    }
    result.map_err(explain)
}

fn qpdf_command(dir: &Path) -> Result<Command> {
    let mut cmd = runner::command(&locate::require("qpdf", "qpdf")?);
    // Muchos PDF tienen pequeños defectos que qpdf corrige sin perder nada.
    cmd.current_dir(dir).args(["--warning-exit-0", "--no-warn"]);
    Ok(cmd)
}

fn explain(e: Error) -> Error {
    match e {
        Error::Engine { detail, .. } if detail.contains("invalid password") => Error::Invalid("La contraseña no es correcta.".into()),
        Error::Engine { detail, .. } if ["trailer", "damaged", "not a PDF", "PDF header"].iter().any(|w| detail.contains(w)) => {
            Error::Invalid("Este PDF está dañado y no se puede abrir.".into())
        }
        e => e,
    }
}

fn password_arg(source: &Source, dir: &Path) -> Result<Option<String>> {
    let Some(password) = source.password.as_deref().filter(|p| !p.is_empty()) else { return Ok(None) };
    let file = dir.join("clave");
    fs::write(&file, password)?;
    Ok(Some(format!("--password-file={}", file.display())))
}

async fn read_info(source: &Source, dir: &Path, ctx: &JobContext) -> Result<Info> {
    if !is_pdf(&source.path) {
        return Err(Error::Invalid("Este archivo no es un PDF.".into()));
    }
    let password = password_arg(source, dir)?;
    let read = |extra: &[&str]| {
        let mut cmd = qpdf_command(dir)?;
        cmd.args(&password).args(extra).arg(&source.path);
        Ok::<_, Error>(cmd)
    };
    let (mut json, mut pages) = (String::new(), String::new());
    let described = runner::run(QPDF, read(&["--json", "--json-key=encrypt", "--json-key=acroform"])?, ctx, |l| json += l).await;
    let counted = match described {
        Ok(()) => runner::run(QPDF, read(&["--show-npages"])?, ctx, |l| pages += l).await,
        Err(e) => Err(e),
    };
    let _ = fs::remove_file(dir.join("clave"));
    match counted {
        Err(Error::Engine { detail, .. }) if detail.contains("invalid password") => {
            return Ok(Info { access: Access::Locked, pages: 0, encrypted: true, signed: false, form: false });
        }
        other => other.map_err(explain)?,
    }
    let json: Value = serde_json::from_str(&json).map_err(|e| Error::engine(QPDF, e))?;
    let pages = pages.trim().parse().ok().filter(|n| *n > 0).ok_or_else(|| Error::Invalid("Este PDF no tiene páginas.".into()))?;
    Ok(describe(&json, pages))
}

fn describe(json: &Value, pages: usize) -> Info {
    let encrypt = &json["encrypt"];
    let encrypted = encrypt["encrypted"] == true;
    let allowed = encrypt["capabilities"].as_object().is_some_and(|c| c.values().all(|v| v == true));
    let full = !encrypted || encrypt["ownerpasswordmatched"] == true || allowed;
    let fields = json["acroform"]["fields"].as_array().map(Vec::as_slice).unwrap_or_default();
    Info {
        access: if full { Access::Full } else { Access::ReadOnly },
        pages,
        encrypted,
        signed: fields.iter().any(|f| f["fieldtype"] == "/Sig"),
        form: !fields.is_empty(),
    }
}

/// Se respetan los límites que puso el autor: para cambiar un PDF protegido
/// hace falta la contraseña que lo permite.
fn require_full(source: &Source, info: &Info) -> Result<()> {
    let given = source.password.as_deref().is_some_and(|p| !p.is_empty());
    let message = match (info.access, given) {
        (Access::Full, _) => return Ok(()),
        (Access::Locked, false) => "Este PDF tiene contraseña. Escríbela para abrirlo.",
        (Access::Locked, true) => "La contraseña no es correcta.",
        (Access::ReadOnly, false) => "El autor de este PDF limita los cambios. Escribe la contraseña de permisos.",
        (Access::ReadOnly, true) => "Con esa contraseña solo se puede leer. Hace falta la de permisos.",
    };
    Err(Error::Invalid(message.into()))
}

/// Deja en `dir` una copia sin cifrar y con un nombre inofensivo.
async fn plain(source: &Source, info: &Info, dir: &Path, ctx: &JobContext) -> Result<PathBuf> {
    if info.access == Access::Locked {
        require_full(source, info)?;
    }
    if !info.encrypted {
        output::stage(&source.path, dir, "plain.pdf")?;
        return Ok(dir.join("plain.pdf"));
    }
    let mut cmd = qpdf_command(dir)?;
    cmd.args(password_arg(source, dir)?).arg("--decrypt").arg(&source.path).arg("plain.pdf");
    let result = runner::run(QPDF, cmd, ctx, |_| {}).await;
    let _ = fs::remove_file(dir.join("clave"));
    result.map_err(explain)?;
    Ok(dir.join("plain.pdf"))
}

fn valid_password(password: &str) -> Result<&str> {
    if password.is_empty() || password.contains(['\n', '\r', '\0']) {
        return Err(Error::Invalid("Escribe una contraseña.".into()));
    }
    // Más allá, el formato PDF la recortaría sin avisar.
    if password.len() > 127 {
        return Err(Error::Invalid("La contraseña es demasiado larga: el máximo son 127 caracteres.".into()));
    }
    Ok(password)
}

async fn to_pdf(converter: &Converter, input: &Path, dir: &Path, name: &str, ctx: &JobContext) -> Result<Vec<PathBuf>> {
    let out = dir.join(name);
    fs::create_dir(&out)?;
    converter.convert(input, "pdf", &out, &Options::default(), ctx).await
}

async fn merge(converter: &Converter, sources: &[Source], dir: &Path, ctx: &JobContext) -> Result<PathBuf> {
    if sources.len() < 2 && sources.iter().all(|s| is_pdf(&s.path)) {
        return Err(Error::Invalid("Para unir hacen falta al menos dos archivos.".into()));
    }
    let mut args = String::from("--empty\n--pages\n");
    for (i, source) in sources.iter().enumerate() {
        let name = source.path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let part = ctx.part(i, sources.len());
        let files = async {
            if !is_pdf(&source.path) {
                return to_pdf(converter, &source.path, dir, &format!("c{i}"), &part).await;
            }
            let own = dir.join(format!("p{i}"));
            fs::create_dir(&own)?;
            let info = read_info(source, &own, &part).await?;
            require_full(source, &info)?;
            Ok(vec![plain(source, &info, &own, &part).await?])
        };
        // Con varios archivos hay que decir cuál falla.
        for file in files.await.map_err(|e| match e {
            Error::Cancelled => e,
            e => Error::Invalid(format!("{name}: {e}")),
        })? {
            args += &format!("{}\n", file.display());
        }
        part.progress(0.95);
    }
    args += "--\nout.pdf\n";
    qpdf(dir, vec!["@args".into()], Some(&args), ctx).await?;
    Ok(dir.join("out.pdf"))
}

fn organize(pages: &[Page], total: usize) -> Result<Vec<String>> {
    if pages.is_empty() {
        return Err(Error::Invalid("Tiene que quedar al menos una página.".into()));
    }
    if pages.iter().any(|p| p.page == 0 || p.page > total) {
        return Err(Error::Invalid("El PDF ha cambiado desde que se abrió. Vuelve a añadirlo.".into()));
    }
    let list = |numbers: Vec<usize>| numbers.iter().map(usize::to_string).collect::<Vec<_>>().join(",");
    let mut args = vec!["plain.pdf".into(), "--pages".into(), ".".into(), list(pages.iter().map(|p| p.page).collect()), "--".into()];
    let mut turns: BTreeMap<i32, Vec<usize>> = BTreeMap::new();
    for (i, page) in pages.iter().enumerate() {
        turns.entry(page.turn.rem_euclid(360) / 90 * 90).or_default().push(i + 1);
    }
    args.extend(turns.into_iter().filter(|(turn, _)| *turn != 0).map(|(turn, pages)| format!("--rotate=+{turn}:{}", list(pages))));
    args.push("out.pdf".into());
    Ok(args)
}

/// Tramos «1-3, 5, 8-» como páginas inicial y final.
fn ranges(text: &str, total: usize) -> Result<Vec<(usize, usize)>> {
    let parts: Vec<_> = text.split([',', ';']).map(str::trim).filter(|p| !p.is_empty()).collect();
    if parts.is_empty() {
        return Err(Error::Invalid("Escribe qué páginas quieres, por ejemplo: 1-3, 5, 8-".into()));
    }
    parts
        .into_iter()
        .map(|part| {
            let bad = || Error::Invalid(format!("«{part}» no es un tramo válido. El PDF tiene {total} páginas."));
            let number = |s: &str, empty: usize| if s.trim().is_empty() { Ok(empty) } else { s.trim().parse().map_err(|_| bad()) };
            let (first, last) = match part.split_once(['-', '–']) {
                Some((a, b)) if !(a.trim().is_empty() && b.trim().is_empty()) => (number(a, 1)?, number(b, total)?),
                Some(_) => return Err(bad()),
                None => (number(part, 0)?, number(part, 0)?),
            };
            if first == 0 || first > last || last > total { Err(bad()) } else { Ok((first, last)) }
        })
        .collect()
}

/// Devuelve una carpeta con las partes, nombradas por sus páginas.
async fn split(by: &SplitBy, total: usize, stem: &str, dir: &Path, ctx: &JobContext) -> Result<PathBuf> {
    let parts = dir.join("partes");
    fs::create_dir(&parts)?;
    let name = |first: usize, last: usize| if first == last { format!("{first}") } else { format!("{first}-{last}") };
    match by {
        SplitBy::Every(n) => {
            let n = (*n).max(1);
            if n >= total {
                return Err(Error::Invalid(format!("El PDF tiene {total} páginas: no hay nada que dividir.")));
            }
            // De una sola pasada: con cientos de partes es mucho más rápido.
            qpdf(dir, vec![format!("--split-pages={n}"), "plain.pdf".into(), "partes/%d.pdf".into()], None, ctx).await?;
            // Los números ya vienen con ceros delante, para que se ordenen bien.
            for entry in fs::read_dir(&parts)?.collect::<std::io::Result<Vec<_>>>()? {
                let pages = entry.file_name().to_string_lossy().into_owned();
                let pages = match pages.trim_end_matches(".pdf").split_once('-') {
                    Some((a, b)) if a == b => format!("{a}.pdf"),
                    _ => pages,
                };
                fs::rename(entry.path(), parts.join(format!("{stem} {pages}")))?;
            }
        }
        SplitBy::Ranges(text) => {
            let ranges = ranges(text, total)?;
            for (i, (first, last)) in ranges.iter().enumerate() {
                let range = name(*first, *last);
                qpdf(dir, vec!["plain.pdf".into(), "--pages".into(), ".".into(), range.clone(), "--".into(), "out.pdf".into()], None, ctx).await?;
                output::place(&dir.join("out.pdf"), &parts, &format!("{stem} {range}"), "pdf")?;
                ctx.progress((i + 1) as f32 / ranges.len() as f32);
            }
        }
    }
    Ok(parts)
}

/// Prueba a rehacer las imágenes y a reordenar por dentro sin pérdida, y se
/// queda con lo más pequeño.
async fn compress(pdf: &Path, level: Level, info: &Info, dir: &Path, ctx: &JobContext) -> Result<PathBuf> {
    let size = |file: &Path| fs::metadata(file).map(|m| m.len());
    let mut candidates = Vec::new();

    let mut args = vec!["--object-streams=generate", "--recompress-flate", "--compression-level=9"];
    if info.form {
        // Ghostscript aplana los formularios: aquí las imágenes las rehace qpdf.
        args.push("--optimize-images");
    }
    args.extend(["plain.pdf", "qpdf.pdf"]);
    qpdf(dir, args.into_iter().map(Into::into).collect(), None, ctx).await?;
    candidates.push(dir.join("qpdf.pdf"));
    ctx.progress(0.2);

    if !info.form {
        let mut cmd = runner::command(&locate::require("ghostscript", locate::GHOSTSCRIPT)?);
        let preset = match level {
            Level::Screen => "screen",
            Level::Balanced => "ebook",
            Level::Print => "printer",
        };
        cmd.current_dir(dir).args(["-dSAFER", "-dBATCH", "-dNOPAUSE", "-sDEVICE=pdfwrite", "-dCompatibilityLevel=1.7"]);
        cmd.args([&format!("-dPDFSETTINGS=/{preset}"), "-dDetectDuplicateImages=true"]);
        // De fábrica solo reduce las fotos que superan 1,5 veces la resolución
        // del nivel, y deja igual las demás: muchos PDF no bajarían nada.
        cmd.args(["Color", "Gray", "Mono"].map(|c| format!("-d{c}ImageDownsampleThreshold=1.1")));
        cmd.arg(format!("-dPassThroughJPEGImages={}", matches!(level, Level::Print)));
        cmd.args(["-sOutputFile=gs.pdf", "plain.pdf"]);
        runner::run("Ghostscript", cmd, ctx, |line| {
            if let Some(n) = line.strip_prefix("Page ").and_then(|n| n.trim().parse::<f32>().ok()) {
                ctx.progress(0.2 + 0.75 * n / info.pages as f32);
            }
        })
        .await?;
        // Ante un PDF dañado, Ghostscript puede dejarse páginas sin avisar.
        let gs = dir.join("gs.pdf");
        if page_sides(&gs, ctx).await.is_ok_and(|p| p.len() == info.pages) {
            candidates.push(gs);
        }
    }
    let mut sized = candidates.into_iter().map(|c| Ok((size(&c)?, c))).collect::<Result<Vec<_>>>()?;
    sized.sort();
    let (smallest, file) = sized.remove(0);
    let original = size(pdf)?;
    if smallest * 100 > original * 97 {
        return Err(Error::Invalid("Este PDF ya está bien comprimido: no se puede reducir más con este nivel.".into()));
    }
    Ok(file)
}

/// Añade una capa de texto invisible sobre cada página escaneada. Lo que se ve
/// no cambia.
async fn ocr(converter: &Arc<Converter>, pdf: &Path, languages: &str, dir: &Path, ctx: &JobContext) -> Result<PathBuf> {
    if languages.is_empty() || !languages.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '_')) {
        return Err(Error::Invalid("Elige un idioma.".into()));
    }
    let tesseract = locate::require("tesseract", "tesseract")?;
    let sides = page_sides(pdf, ctx).await?;
    let mut cmd = mutool(dir)?;
    runner::run("MuPDF", { cmd.args(["draw", "-q", "-F", "txt", "-o", "t%d.txt"]).arg(pdf); cmd }, ctx, |_| {}).await?;
    let scanned: Vec<usize> = (1..=sides.len())
        .filter(|n| {
            let text = fs::read(dir.join(format!("t{n}.txt"))).unwrap_or_default();
            String::from_utf8_lossy(&text).chars().filter(|c| c.is_alphanumeric()).count() < ENOUGH_TEXT
        })
        .collect();
    if scanned.is_empty() {
        return Err(Error::Invalid("Este PDF ya tiene texto que se puede seleccionar y buscar.".into()));
    }

    fs::write(dir.join("turn.js"), TURN_LAYER)?;
    let done = Arc::new(Mutex::new(0));
    let mut set = JoinSet::new();
    let tasks = JobContext { cancel: ctx.cancel.child_token(), ..ctx.clone() };
    for &page in &scanned {
        // El texto tiene que medir lo mismo que la página para caer en su sitio.
        let dpi = OCR_DPI.min(OCR_MAX_SIDE * 72.0 / sides[page - 1].max(1.0)).max(36.0).floor();
        let (converter, done, ctx, total) = (converter.clone(), done.clone(), tasks.clone(), scanned.len());
        let scan = Scan { page, dpi, dir: dir.into(), pdf: pdf.into(), tesseract: tesseract.clone(), languages: languages.into() };
        set.spawn(async move {
            let _permit = converter.permit(1, &ctx).await?;
            scan.recognize(&ctx).await?;
            // Se avisa con el contador cogido para que el progreso nunca retroceda.
            let mut done = done.lock().unwrap();
            *done += 1;
            ctx.progress(0.95 * *done as f32 / total as f32);
            Ok::<_, Error>(())
        });
    }
    mupdf::finish(set, &tasks.cancel).await?;

    let layers: String = scanned.iter().map(|n| format!("o{n}.pdf\n")).collect();
    qpdf(dir, vec!["@args".into()], Some(&format!("--empty\n--pages\n{layers}--\ncapas.pdf\n")), ctx).await?;
    let to = scanned.iter().map(usize::to_string).collect::<Vec<_>>().join(",");
    let overlay = format!("plain.pdf\n--overlay\ncapas.pdf\n--to={to}\n--\nout.pdf\n");
    qpdf(dir, vec!["@args".into()], Some(&overlay), ctx).await?;
    Ok(dir.join("out.pdf"))
}

/// Una página que hay que reconocer.
struct Scan {
    page: usize,
    dpi: f32,
    dir: PathBuf,
    pdf: PathBuf,
    tesseract: PathBuf,
    languages: String,
}

impl Scan {
    /// Deja en `o{page}.pdf` la capa de texto. Endereza lo torcido solo para
    /// leerlo, y después devuelve el texto a su inclinación.
    async fn recognize(&self, ctx: &JobContext) -> Result<()> {
        let layer = format!("o{}", self.page);
        let image = format!("{layer}.png");
        self.draw(0.0, &image, ctx).await?;
        let file = self.dir.join(&image);
        let Look { width, height, skew, sideways } =
            tokio::task::spawn_blocking(move || look(&file)).await.map_err(|e| Error::engine("Tesseract", e))??;
        if skew != 0.0 {
            self.draw(skew, &image, ctx).await?;
        }
        let read = self.read(&image, &layer, ctx).await?;
        let mut turn = skew;
        if sideways || read.sureness() < SURE {
            let quarter = self.quarter(&image, ctx).await?;
            if quarter != 0.0 {
                let other = format!("v{}", self.page);
                self.draw(skew + quarter, &image, ctx).await?;
                if self.read(&image, &other, ctx).await?.sure > read.sure {
                    fs::rename(self.dir.join(format!("{other}.pdf")), self.dir.join(format!("{layer}.pdf")))?;
                    turn += quarter;
                }
            }
        }
        fs::remove_file(self.dir.join(image))?;
        if turn != 0.0 {
            let mut cmd = mutool(&self.dir)?;
            let points = |pixels: u32| (pixels as f32 * 72.0 / self.dpi).to_string();
            cmd.args(["run", "turn.js", &format!("{layer}.pdf"), &turn.to_string(), &points(width), &points(height)]);
            runner::run("MuPDF", cmd, ctx, |_| {}).await?;
            fs::rename(self.dir.join(format!("turned-{layer}.pdf")), self.dir.join(format!("{layer}.pdf")))?;
        }
        Ok(())
    }

    async fn draw(&self, turn: f32, image: &str, ctx: &JobContext) -> Result<()> {
        let mut cmd = mutool(&self.dir)?;
        // qpdf coloca la capa según TrimBox: hay que mirar esa misma zona.
        cmd.args(["draw", "-q", "-r", &self.dpi.to_string(), "-R", &turn.to_string(), "-c", "gray", "-b", "TrimBox", "-o", image]);
        runner::run("MuPDF", { cmd.arg(&self.pdf).arg(self.page.to_string()); cmd }, ctx, |_| {}).await
    }

    async fn read(&self, image: &str, layer: &str, ctx: &JobContext) -> Result<Read> {
        let mut cmd = runner::command(&self.tesseract);
        cmd.current_dir(&self.dir).args([image, layer, "-l", &self.languages, "--dpi", &self.dpi.to_string()]);
        cmd.args(["-c", "textonly_pdf=1", "pdf", "tsv"]).env("OMP_THREAD_LIMIT", "1");
        runner::run("Tesseract", cmd, ctx, |_| {}).await.map_err(|e| match e {
            Error::Engine { detail, .. } if detail.contains("loading language") => {
                Error::Invalid("A Tesseract le falta ese idioma. Vuelve a instalarlo desde la pantalla Motores.".into())
            }
            e => e,
        })?;
        Ok(Read::parse(&String::from_utf8_lossy(&fs::read(self.dir.join(format!("{layer}.tsv")))?)))
    }

    /// Cuartos de vuelta que faltan para que el texto quede derecho, en grados.
    async fn quarter(&self, image: &str, ctx: &JobContext) -> Result<f32> {
        let mut cmd = runner::command(&self.tesseract);
        cmd.current_dir(&self.dir).args([image, "-", "--psm", "0", "--dpi", &self.dpi.to_string()]).env("OMP_THREAD_LIMIT", "1");
        let mut turn = 0.0;
        let result = runner::run("Tesseract", cmd, ctx, |line| {
            if let Some(n) = line.strip_prefix("Rotate:").and_then(|n| n.trim().parse().ok()) {
                turn = n;
            }
        });
        match result.await {
            // Falla cuando hay muy pocas letras para saberlo.
            Err(Error::Engine { .. }) => Ok(0.0),
            other => other.map(|()| turn),
        }
    }
}

/// Lo que leyó Tesseract: cuántas letras y con qué seguridad.
#[derive(Default)]
struct Read {
    letters: f32,
    total: f32,
    /// Solo cuenta las palabras claras, para comparar dos lecturas.
    sure: f32,
}

impl Read {
    fn parse(tsv: &str) -> Self {
        let mut read = Self::default();
        for line in tsv.lines().skip(1) {
            let cells: Vec<_> = line.split('\t').collect();
            let (Some(Ok(sureness)), Some(word)) = (cells.get(10).map(|c| c.parse::<f32>()), cells.get(11)) else { continue };
            let letters = word.chars().filter(|c| c.is_alphanumeric()).count() as f32;
            if sureness >= 0.0 {
                read.letters += letters;
                read.total += letters * sureness;
                read.sure += if sureness >= 60.0 { letters * sureness } else { 0.0 };
            }
        }
        read
    }

    fn sureness(&self) -> f32 {
        self.total / self.letters.max(1.0)
    }
}

struct Look {
    width: u32,
    height: u32,
    /// Giro a la derecha que endereza las líneas, o 0 si ya están bien.
    skew: f32,
    /// Las líneas van de arriba abajo.
    sideways: bool,
}

/// Mide la inclinación: con el ángulo bueno, la tinta se junta en renglones y
/// deja vacíos los huecos entre ellos.
fn look(file: &Path) -> Result<Look> {
    const TILE: usize = 32;
    let image = image::open(file).map_err(|e| Error::engine("MuPDF", e))?.into_luma8();
    let (width, height) = image.dimensions();
    let small = image::imageops::thumbnail(&image, (width * 1000 / width.max(height)).max(1), (height * 1000 / width.max(height)).max(1));
    let (w, h) = (small.width() as usize, small.height() as usize);
    // Tinta es lo más oscuro que su entorno: así no estorban las sombras.
    let mut ink = Vec::new();
    for (top, left) in (0..h).step_by(TILE).flat_map(|y| (0..w).step_by(TILE).map(move |x| (y, x))) {
        let tile = || (top..(top + TILE).min(h)).flat_map(|y| (left..(left + TILE).min(w)).map(move |x| (x, y)));
        let value = |(x, y): (usize, usize)| small.as_raw()[y * w + x] as usize;
        let mean = tile().map(value).sum::<usize>() / tile().count();
        ink.extend(tile().filter(|p| value(*p) + 30 < mean).map(|(x, y)| (x as f32 - w as f32 / 2.0, y as f32 - h as f32 / 2.0)));
    }
    let score = |angle: f32, sideways: bool| {
        let (sin, cos) = angle.to_radians().sin_cos();
        let mut rows = vec![0f32; 1500];
        for (x, y) in &ink {
            let row = if sideways { x * cos - y * sin } else { x * sin + y * cos };
            rows[(row + 750.0) as usize] += 1.0;
        }
        rows.iter().map(|n| n * n).sum::<f32>()
    };
    let best = |from: f32, steps: usize, step: f32, sideways: bool| {
        (0..=steps).map(|i| from + i as f32 * step).map(|a| (score(a, sideways), a)).max_by(|a, b| a.0.total_cmp(&b.0)).expect("hay varios")
    };
    let (across, down) = (best(-15.0, 60, 0.5, false), best(-15.0, 60, 0.5, true));
    let sideways = down.0 > across.0;
    let (top, angle) = best(if sideways { down.1 } else { across.1 } - 0.5, 10, 0.1, sideways);
    // Una foto sin renglones da casi lo mismo en cualquier ángulo.
    let skew = if angle.abs() >= MIN_SKEW && top > 1.2 * score(0.0, sideways) { angle } else { 0.0 };
    Ok(Look { width, height, skew, sideways })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn entiende_los_tramos() {
        assert_eq!(ranges("1-3, 5 ;8-", 10).unwrap(), [(1, 3), (5, 5), (8, 10)]);
        assert_eq!(ranges("-2", 10).unwrap(), [(1, 2)]);
        assert_eq!(ranges("2 – 4", 10).unwrap(), [(2, 4)]);
        for bad in ["", " , ", "0", "3-1", "11", "8-11", "-", "a", "1-2-3", "--exec"] {
            assert!(ranges(bad, 10).is_err(), "{bad}");
        }
    }

    #[test]
    fn organiza_y_agrupa_los_giros() {
        let pages = [(3, 90), (1, 0), (1, -90), (2, 450)].map(|(page, turn)| Page { page, turn });
        assert_eq!(
            organize(&pages, 3).unwrap(),
            ["plain.pdf", "--pages", ".", "3,1,1,2", "--", "--rotate=+90:1,4", "--rotate=+270:3", "out.pdf"]
        );
        assert!(organize(&[], 3).is_err());
        assert!(organize(&[Page { page: 4, turn: 0 }], 3).is_err());
    }

    #[test]
    fn distingue_leer_de_modificar() {
        let read = |encrypted: bool, owner: bool, modify: bool| {
            let json = json!({"encrypt": {"encrypted": encrypted, "ownerpasswordmatched": owner, "capabilities": {"extract": true, "modify": modify}},
                "acroform": {"fields": [{"fieldtype": "/Sig"}]}});
            describe(&json, 1)
        };
        assert_eq!(read(false, false, true).access, Access::Full);
        assert_eq!(read(true, false, false).access, Access::ReadOnly);
        assert_eq!(read(true, true, false).access, Access::Full);
        assert_eq!(read(true, false, true).access, Access::Full);
        assert!(read(false, false, true).signed);
    }

    #[test]
    fn la_contrasena_no_puede_colar_argumentos() {
        assert!(valid_password("clave ñ con espacios").is_ok());
        for bad in ["", "a\n--decrypt", "a\rb", &"x".repeat(128)] {
            assert!(valid_password(bad).is_err());
        }
    }

    #[test]
    fn lee_las_peticiones_de_la_interfaz() {
        let r: Request = serde_json::from_value(json!({
            "sources": [{"path": "/a.pdf", "password": null}],
            "action": {"tool": "split", "by": {"every": 2}}
        }))
        .unwrap();
        assert!(matches!(r.action, Action::Split { by: SplitBy::Every(2) }));
        let r: Action = serde_json::from_value(json!({"tool": "protect", "new_password": "x"})).unwrap();
        assert!(matches!(r, Action::Protect { .. }));
        let r: Action = serde_json::from_value(json!({"tool": "organize", "pages": [{"page": 1, "turn": 90}]})).unwrap();
        assert!(matches!(r, Action::Organize { .. }));
    }
}
