//! Fotos RAW y archivos RAR, que solo se leen. Ningún motor sabe crearlos, así
//! que las muestras se escriben aquí byte a byte: un DNG sin comprimir y RAR 4
//! y 5 en modo «store». No prueban la compresión real ni cámaras concretas.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::LazyLock,
};
use convertbox_core::{Error, JobContext, Options, convert::Converter, detect};

static CONVERTER: LazyLock<Converter> = LazyLock::new(Default::default);

async fn convert(input: &Path, to: &str, out: &Path) -> Result<Vec<PathBuf>, Error> {
    CONVERTER.convert(input, to, out, &Options::default(), &JobContext::silent()).await
}

fn detected(file: &Path) -> &'static str {
    detect::detect(file).unwrap().id
}

/// Nombres que hay en una carpeta, para saber si queda algún resto.
fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<_> = fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    names.sort();
    names
}

// ---------- RAW ----------

const RED: [u8; 3] = [255, 47, 47];
const GREEN: [u8; 3] = [47, 255, 47];
const BLUE: [u8; 3] = [47, 47, 255];
const GREY: [u8; 3] = [233, 233, 233];

/// DNG de 320×200 en cuatro cuadrantes: rojo y verde arriba, azul y gris abajo.
/// El sensor ve menos rojo y azul, como los de verdad: sin aplicar el balance
/// de blancos de la cámara, el gris sale verdoso.
fn dng(orientation: u16) -> Vec<u8> {
    const NEUTRAL: [f64; 3] = [0.5, 1.0, 0.6];
    let (w, h) = (320usize, 200usize);
    let scene = [[60000., 3000., 3000.], [3000., 60000., 3000.], [3000., 3000., 60000.], [50000.; 3]];
    let mut pixels = Vec::new();
    for y in 0..h {
        for x in 0..w {
            // Mosaico RGGB.
            let channel = y % 2 + x % 2;
            let quadrant = y * 2 / h * 2 + x * 2 / w;
            pixels.extend(((scene[quadrant][channel] * NEUTRAL[channel]) as u16).to_le_bytes());
        }
    }
    let short = |v: &[u16]| v.iter().flat_map(|n| n.to_le_bytes()).collect::<Vec<u8>>();
    let long = |v: u32| v.to_le_bytes().to_vec();
    let ratio = |v: &[f64]| v.iter().flat_map(|n| [(n * 10000.) as i32, 10000]).flat_map(i32::to_le_bytes).collect::<Vec<u8>>();
    // De XYZ a la cámara: aquí, los primarios de sRGB.
    let matrix = [3.2406, -1.5372, -0.4986, -0.9689, 1.8758, 0.0415, 0.0557, -0.2040, 1.0570];
    let mut tags: Vec<(u16, u16, Vec<u8>)> = vec![
        (254, 4, long(0)),
        (256, 4, long(w as u32)),
        (257, 4, long(h as u32)),
        (258, 3, short(&[16])),
        (259, 3, short(&[1])),
        (262, 3, short(&[32803])),
        (271, 2, b"ConvertBOX\0".to_vec()),
        (272, 2, b"Prueba\0".to_vec()),
        (273, 4, long(0)), // Dónde empiezan los píxeles: se rellena abajo.
        (274, 3, short(&[orientation])),
        (277, 3, short(&[1])),
        (278, 4, long(h as u32)),
        (279, 4, long(pixels.len() as u32)),
        (284, 3, short(&[1])),
        (33421, 3, short(&[2, 2])),
        (33422, 1, vec![0, 1, 1, 2]),
        (50706, 1, vec![1, 4, 0, 0]),
        (50707, 1, vec![1, 1, 0, 0]),
        (50708, 2, b"ConvertBOX Prueba\0".to_vec()),
        (50714, 3, short(&[0])),
        (50717, 4, long(65535)),
        (50721, 10, ratio(&matrix)),
        (50728, 5, ratio(&NEUTRAL)),
        (50778, 3, short(&[21])),
    ];
    let extra_at = 8 + 2 + 12 * tags.len() + 4;
    let extra_len: usize = tags.iter().map(|t| t.2.len()).filter(|n| *n > 4).map(|n| n.next_multiple_of(2)).sum();
    tags[8].2 = long((extra_at + extra_len) as u32);
    let mut file = b"II*\0\x08\0\0\0".to_vec();
    file.extend((tags.len() as u16).to_le_bytes());
    let mut extra = Vec::new();
    for (tag, kind, mut data) in tags {
        let size = match kind { 3 => 2, 4 => 4, 5 | 10 => 8, _ => 1 };
        file.extend([tag, kind].iter().flat_map(|n| n.to_le_bytes()));
        file.extend(((data.len() / size) as u32).to_le_bytes());
        if data.len() > 4 {
            file.extend(((extra_at + extra.len()) as u32).to_le_bytes());
            data.resize(data.len().next_multiple_of(2), 0);
            extra.extend(data);
        } else {
            data.resize(4, 0);
            file.extend(data);
        }
    }
    file.extend([0; 4]);
    file.extend(extra);
    file.extend(pixels);
    file
}

/// Comprueba tamaño y color en el centro de cada cuadrante, por filas.
fn check_photo(file: &Path, size: (u32, u32), expected: [[u8; 3]; 4]) {
    let image = image::open(file).unwrap().to_rgb8();
    assert_eq!(image.dimensions(), size, "{file:?}");
    let (w, h) = size;
    for (i, color) in expected.iter().enumerate() {
        let (x, y) = (w / 4 + w / 2 * (i as u32 % 2), h / 4 + h / 2 * (i as u32 / 2));
        let pixel = image.get_pixel(x, y).0;
        let near = pixel.iter().zip(color).all(|(a, b)| a.abs_diff(*b) <= 6);
        assert!(near, "{file:?}, cuadrante {i}: {pixel:?} en vez de {color:?}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn raw_conserva_tamano_orientacion_y_colores() {
    let dir = tempfile::tempdir().unwrap();
    let out = tempfile::tempdir().unwrap();
    for (orientation, size, expected) in [
        (1, (320, 200), [RED, GREEN, BLUE, GREY]),
        (3, (320, 200), [GREY, BLUE, GREEN, RED]),
        (6, (200, 320), [BLUE, RED, GREY, GREEN]),
        (8, (200, 320), [GREEN, GREY, RED, BLUE]),
    ] {
        let photo = dir.path().join(format!("Año {orientation} 100% [1].dng"));
        let bytes = dng(orientation);
        fs::write(&photo, &bytes).unwrap();
        for to in ["jpg", "png", "webp", "tiff"] {
            let made = convert(&photo, to, out.path()).await.unwrap_or_else(|e| panic!("{orientation} → {to}: {e}"));
            assert_eq!(made, [out.path().join(format!("Año {orientation} 100% [1].{to}"))]);
            assert_eq!(detected(&made[0]), to);
            check_photo(&made[0], size, expected);
        }
        assert_eq!(fs::read(&photo).unwrap(), bytes, "el original ha cambiado");
    }
    assert_eq!(names(out.path()).len(), 16);
}

#[tokio::test(flavor = "multi_thread")]
async fn raw_se_reconoce_por_dentro_y_reduce_ya_girado() {
    let dir = tempfile::tempdir().unwrap();
    let out = tempfile::tempdir().unwrap();
    for name in ["foto.dng", "foto.NEF", "foto.tif", "foto.jpg", "foto"] {
        let photo = dir.path().join(name);
        fs::write(&photo, dng(6)).unwrap();
        assert_eq!(detected(&photo), "raw", "{name}");
    }
    let options = Options { max_side: Some(160), ..Default::default() };
    let made = CONVERTER.convert(&dir.path().join("foto.tif"), "png", out.path(), &options, &JobContext::silent()).await.unwrap();
    check_photo(&made[0], (100, 160), [BLUE, RED, GREY, GREEN]);
}

#[tokio::test(flavor = "multi_thread")]
async fn un_raw_malo_da_un_error_claro() {
    let dir = tempfile::tempdir().unwrap();
    let out = tempfile::tempdir().unwrap();
    let good = dng(1);
    let mut unknown = b"II*\0\x08\0\0\0".to_vec();
    unknown.extend([0xFF; 500]);
    for (name, bytes, expected) in [
        ("mitad.dng", &good[..good.len() / 2], "dañada o incompleta"),
        ("cabecera.dng", &good[..200], "dañada o incompleta"),
        ("otro.nef", &unknown, "cámara"),
    ] {
        let photo = dir.path().join(name);
        fs::write(&photo, bytes).unwrap();
        let e = convert(&photo, "jpg", out.path()).await.expect_err(name).to_string();
        println!("{name}: {e}");
        assert!(e.contains(expected), "{name}: {e}");
    }
    assert!(names(out.path()).is_empty());
}

// ---------- RAR ----------

fn crc32(data: &[u8]) -> u32 {
    !data.iter().fold(!0u32, |crc, byte| {
        (0..8).fold(crc ^ *byte as u32, |c, _| if c & 1 == 1 { c >> 1 ^ 0xEDB8_8320 } else { c >> 1 })
    })
}

/// Ruta y contenido; sin contenido es una carpeta.
type Entry<'a> = (&'a str, Option<Vec<u8>>);

#[derive(Clone, Copy, PartialEq)]
enum Flaw {
    None,
    BadCrc,
    /// Contenido cifrado, con los nombres a la vista.
    Locked,
    /// También los nombres cifrados.
    LockedNames,
    /// Primera parte de dos.
    Volume,
    /// La segunda, con el mismo contenido que la primera.
    LastVolume,
}

fn rar4(entries: &[Entry], flaw: Flaw) -> Vec<u8> {
    fn block(out: &mut Vec<u8>, kind: u8, flags: u16, body: &[u8]) {
        let mut head = vec![kind];
        head.extend(flags.to_le_bytes());
        head.extend((7 + body.len() as u16).to_le_bytes());
        head.extend(body);
        out.extend((crc32(&head) as u16).to_le_bytes());
        out.extend(head);
    }
    let mut out = b"Rar!\x1a\x07\0".to_vec();
    block(&mut out, 0x73, if flaw == Flaw::LockedNames { 0x80 } else { 0 }, &[0; 6]);
    if flaw == Flaw::LockedNames {
        out.extend([0xA5; 72]);
        return out;
    }
    for (name, content) in entries {
        let mut data = content.clone().unwrap_or_default();
        let crc = crc32(&data) ^ (flaw == Flaw::BadCrc) as u32;
        let size = data.len() as u32;
        let mut flags = 0x8000;
        if content.is_none() {
            flags |= 0xE0;
        } else if flaw == Flaw::Locked {
            flags |= 4;
            data.resize(data.len().next_multiple_of(16), 0);
        }
        // Nombre en UTF-8.
        if !name.is_ascii() {
            flags |= 0x200;
        }
        let mut body = (data.len() as u32).to_le_bytes().to_vec();
        body.extend(size.to_le_bytes());
        body.push(3); // Unix
        body.extend(crc.to_le_bytes());
        body.extend(0x5A21_0000u32.to_le_bytes());
        body.extend([29, 0x30]); // 0x30: sin comprimir
        body.extend((name.len() as u16).to_le_bytes());
        body.extend(if content.is_none() { 0o40755u32 } else { 0o100644 }.to_le_bytes());
        body.extend(name.as_bytes());
        block(&mut out, 0x74, flags, &body);
        out.extend(data);
    }
    block(&mut out, 0x7B, 0x4000, &[]);
    out
}

/// Entero de longitud variable de RAR 5.
fn vint(mut n: usize) -> Vec<u8> {
    let mut out = vec![];
    while n > 127 {
        out.push(n as u8 | 128);
        n >>= 7;
    }
    out.push(n as u8);
    out
}

/// `link` convierte la entrada con ese nombre en un enlace a otra ruta.
fn rar5(entries: &[Entry], flaw: Flaw, link: Option<(&str, &str)>) -> Vec<u8> {
    fn block(out: &mut Vec<u8>, kind: usize, flags: usize, body: &[u8], extra: &[u8], data: Option<&[u8]>) {
        let flags = flags | !extra.is_empty() as usize | (data.is_some() as usize) << 1;
        let mut head = [vint(kind), vint(flags)].concat();
        if !extra.is_empty() {
            head.extend(vint(extra.len()));
        }
        if let Some(data) = data {
            head.extend(vint(data.len()));
        }
        head.extend(body);
        head.extend(extra);
        let head = [vint(head.len()), head].concat();
        out.extend(crc32(&head).to_le_bytes());
        out.extend(head);
        out.extend(data.unwrap_or_default());
    }
    let record = |body: Vec<u8>| [vint(body.len()), body].concat();
    let mut out = b"Rar!\x1a\x07\x01\0".to_vec();
    if flaw == Flaw::LockedNames {
        block(&mut out, 4, 0, &[vec![0, 0, 15], vec![7; 16]].concat(), &[], None);
        out.extend([0xA5; 112]);
        return out;
    }
    let (volume, last) = (flaw == Flaw::Volume, flaw == Flaw::LastVolume);
    block(&mut out, 1, 0, if last { &[3, 1] } else if volume { &[1] } else { &[0] }, &[], None);
    for (name, content) in entries {
        let mut data = content.clone().unwrap_or_default();
        let crc = crc32(&data) ^ (flaw == Flaw::BadCrc) as u32;
        let size = data.len() * if volume || last { 2 } else { 1 };
        // La última parte lleva la suma del archivo entero.
        let crc = if last { crc32(&data.repeat(2)) } else { crc };
        let mut extra = vec![];
        if flaw == Flaw::Locked && content.is_some() {
            extra = record([vec![1, 0, 0, 15], vec![7; 32]].concat());
            data.resize(data.len().next_multiple_of(16), 0);
        }
        if let Some((_, target)) = link.filter(|l| l.0 == *name) {
            extra = record([vec![5, 1, 0], vint(target.len()), target.into()].concat());
        }
        let mut body = [vint(if content.is_none() { 1 } else { 4 }), vint(size)].concat();
        body.extend(vint(if content.is_none() { 0o40755 } else { 0o100644 }));
        if content.is_some() {
            body.extend(crc.to_le_bytes());
        }
        body.extend([0, 1]); // Sin comprimir, Unix.
        body.extend(vint(name.len()));
        body.extend(name.as_bytes());
        block(&mut out, 2, if volume { 0x10 } else if last { 8 } else { 0 }, &body, &extra, Some(&data));
    }
    block(&mut out, 5, 0, &[volume as u8], &[], None);
    out
}

fn entries() -> Vec<Entry<'static>> {
    vec![
        ("Año 2024", None),
        ("Año 2024/cañón.txt", Some("¡Hola, ñandú!\n".into())),
        ("Año 2024/fotos/vacía", None),
        ("docs/-léeme @1.txt", Some(b"hola\n".repeat(20_000))),
        ("docs/日本.bin", Some((0..=255).cycle().take(5000).collect())),
        ("docs/vacío.txt", Some(vec![])),
    ]
}

/// Todo lo que hay dentro, carpetas vacías incluidas.
fn tree(dir: &Path) -> Vec<(String, Option<Vec<u8>>)> {
    fn visit(root: &Path, dir: &Path, out: &mut Vec<(String, Option<Vec<u8>>)>) {
        for path in fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()) {
            let name = path.strip_prefix(root).unwrap().to_str().unwrap().to_string();
            out.push((name, path.is_file().then(|| fs::read(&path).unwrap())));
            if path.is_dir() {
                visit(root, &path, out);
            }
        }
    }
    let mut out = vec![];
    visit(dir, dir, &mut out);
    out.sort();
    out
}

#[tokio::test(flavor = "multi_thread")]
async fn rar_conserva_nombres_y_contenido() {
    let mut expected: Vec<_> = entries().into_iter().map(|(n, c)| (n.to_string(), c)).collect();
    expected.extend([("Año 2024/fotos".to_string(), None), ("docs".to_string(), None)]);
    expected.sort();
    for (version, bytes) in [("4", rar4(&entries(), Flaw::None)), ("5", rar5(&entries(), Flaw::None, None))] {
        let dir = tempfile::tempdir().unwrap();
        // Con otra extensión también se reconoce.
        let wrong = dir.path().join("copia.zip");
        fs::write(&wrong, &bytes).unwrap();
        assert_eq!(detected(&wrong), "rar", "RAR {version}");
        let rar = dir.path().join("-copia ñ [1].rar");
        fs::write(&rar, &bytes).unwrap();
        for to in ["folder", "zip", "7z", "gz"] {
            let out = tempfile::tempdir().unwrap();
            let made = convert(&rar, to, out.path()).await.unwrap_or_else(|e| panic!("RAR {version} → {to}: {e}"));
            assert_eq!(names(out.path()).len(), 1, "RAR {version} → {to}");
            let folder = if to == "folder" {
                made[0].clone()
            } else {
                assert_eq!(detected(&made[0]), to);
                convert(&made[0], "folder", out.path()).await.unwrap().remove(0)
            };
            assert_eq!(folder.file_name().unwrap(), "-copia ñ [1]");
            assert!(tree(&folder) == expected, "RAR {version} → {to}: {:?}", tree(&folder).iter().map(|e| &e.0).collect::<Vec<_>>());
        }
        assert_eq!(fs::read(&rar).unwrap(), bytes, "el original ha cambiado");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn rar_no_escribe_fuera_de_su_carpeta() {
    let dir = tempfile::tempdir().unwrap();
    let absolute = dir.path().join("fuera-absoluta.txt");
    let bad = || Some(b"x".to_vec());
    let paths = [
        ("dentro.txt", bad()),
        ("../fuera-1.txt", bad()),
        ("../../../fuera-2.txt", bad()),
        ("a/../../../fuera-3.txt", bad()),
        ("..\\..\\fuera-4.txt", bad()),
        (absolute.to_str().unwrap(), bad()),
    ];
    let link = [("sal", Some(vec![])), ("sal/fuera-5.txt", bad())];
    for (name, bytes, error) in [
        ("4.rar", rar4(&paths, Flaw::None), None),
        ("5.rar", rar5(&paths, Flaw::None, None), None),
        ("enlace.rar", rar5(&link, Flaw::None, Some(("sal", "../../.."))), Some("fuera de su carpeta")),
    ] {
        let rar = dir.path().join(name);
        fs::write(&rar, bytes).unwrap();
        // Con sitio de sobra por encima para ver lo que se escape.
        let out = dir.path().join("a/b/c");
        fs::create_dir_all(&out).unwrap();
        match (convert(&rar, "folder", &out).await, error) {
            (Ok(made), None) => assert_eq!(fs::read(made[0].join("dentro.txt")).unwrap(), b"x"),
            (Err(e), Some(expected)) => assert!(e.to_string().contains(expected), "{name}: {e}"),
            (other, _) => panic!("{name}: {other:?}"),
        }
        let result = out.join(name.trim_end_matches(".rar"));
        let outside: Vec<_> = tree(dir.path())
            .into_iter()
            .map(|(path, _)| dir.path().join(path))
            .filter(|p| p.to_string_lossy().contains("fuera-") && !p.starts_with(&result))
            .collect();
        assert!(outside.is_empty(), "{name} escribe en {outside:?}");
        fs::remove_dir_all(dir.path().join("a")).unwrap();
        fs::remove_file(rar).unwrap();
    }
    assert!(names(dir.path()).is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn un_rar_malo_da_un_error_claro() {
    let dir = tempfile::tempdir().unwrap();
    let out = tempfile::tempdir().unwrap();
    let make = |version, flaw| if version == 4 { rar4(&entries(), flaw) } else { rar5(&entries(), flaw, None) };
    let cut = |version, len: usize| make(version, Flaw::None)[..len].to_vec();
    let mut cases = vec![("parte.part1.rar".to_string(), rar5(&[("a.txt", Some(vec![b'a'; 1000]))], Flaw::Volume, None), "falta alguna de las partes")];
    for v in [4, 5] {
        cases.extend([
            (format!("crc{v}.rar"), make(v, Flaw::BadCrc), "dañado"),
            (format!("mitad{v}.rar"), cut(v, 50_000), "dañado"),
            (format!("cabecera{v}.rar"), cut(v, 12), "dañado"),
            (format!("clave{v}.rar"), make(v, Flaw::Locked), "contraseña"),
            (format!("nombres{v}.rar"), make(v, Flaw::LockedNames), "contraseña"),
        ]);
    }
    let mut failures = vec![];
    for (name, bytes, expected) in cases {
        let rar = dir.path().join(&name);
        fs::write(&rar, &bytes).unwrap();
        for to in ["folder", "zip"] {
            match convert(&rar, to, out.path()).await {
                Ok(made) => failures.push(format!("{name} → {to}: no falla, {made:?}")),
                Err(e) if !e.to_string().contains(expected) || e.to_string().contains("ERROR") => failures.push(format!("{name} → {to}: {e}")),
                Err(_) => {}
            }
        }
        assert_eq!(fs::read(&rar).unwrap(), bytes, "{name}: el original ha cambiado");
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    assert!(names(out.path()).is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn un_rar_en_partes_se_abre_por_la_primera() {
    let dir = tempfile::tempdir().unwrap();
    let half: Vec<u8> = (0..=255).cycle().take(3000).collect();
    let part = |flaw| rar5(&[("a.bin", Some(half.clone()))], flaw, None);
    // Los nombres nuevos y los antiguos, y un vecino que no pinta nada.
    for (first, second) in [("Viaje.part01.rar", "Viaje.part02.rar"), ("viejo.rar", "viejo.r00")] {
        fs::write(dir.path().join(first), part(Flaw::Volume)).unwrap();
        fs::write(dir.path().join(second), part(Flaw::LastVolume)).unwrap();
        fs::write(dir.path().join("Viaje.part.rar"), "otra cosa").unwrap();
        let out = tempfile::tempdir().unwrap();
        let made = convert(&dir.path().join(first), "folder", out.path()).await.unwrap_or_else(|e| panic!("{first}: {e}"));
        assert!(fs::read(made[0].join("a.bin")).unwrap() == half.repeat(2), "{first}");
        assert_eq!(names(out.path()).len(), 1);
    }
    let out = tempfile::tempdir().unwrap();
    let e = convert(&dir.path().join("Viaje.part02.rar"), "folder", out.path()).await.unwrap_err().to_string();
    assert!(e.contains(".part01.rar"), "{e}");
    assert!(names(out.path()).is_empty());
}
