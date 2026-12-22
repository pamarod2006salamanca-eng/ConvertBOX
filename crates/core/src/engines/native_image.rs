//! Imágenes comunes dentro del propio proceso, sin lanzar ningún programa.

use super::{Engine, Task, pairs};
use crate::{Error, JobContext, Options, Quality, Result, graph::Conversion};
use async_trait::async_trait;
use fast_image_resize::{ResizeOptions, Resizer};
use image::{
    DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits, Rgb, RgbImage,
    metadata::Orientation,
};
use img_parts::{Bytes, ImageEXIF, ImageICC};
use std::{io::Cursor, path::{Path, PathBuf}};

pub struct NativeImage;

const NAME: &str = "Imagen";

fn err(e: impl std::fmt::Display) -> Error {
    Error::engine(NAME, e)
}

#[async_trait]
impl Engine for NativeImage {
    fn package(&self) -> Option<&'static str> {
        None
    }

    fn available(&self) -> bool {
        true
    }

    fn conversions(&self) -> Vec<Conversion> {
        // TIFF de entrada (varias páginas) y las animaciones que deben seguir
        // siéndolo quedan para ImageMagick.
        pairs(&["jpg", "png", "webp", "bmp", "ico", "gif"], &["jpg", "png", "webp", "tiff", "bmp", "ico"], 5)
            .into_iter()
            .filter(|c| !matches!((c.from, c.to), ("gif" | "webp", "webp") | ("bmp", "bmp") | ("ico", "ico")))
            .collect()
    }

    fn weight(&self, _to: &str) -> usize {
        1
    }

    async fn run(&self, task: &Task<'_>, ctx: &JobContext) -> Result<Vec<PathBuf>> {
        ctx.check()?;
        let (input, options) = (task.input.to_path_buf(), task.options.clone());
        let (from, to) = (task.from, task.to);
        let output = task.work_dir.join(format!("out.{to}"));
        convert_file(input, from, to, output.clone(), options).await?;
        Ok(vec![output])
    }
}

pub async fn convert_file(input: PathBuf, from: &'static str, to: &'static str, output: PathBuf, options: Options) -> Result<()> {
    tokio::task::spawn_blocking(move || {
        // mozjpeg avisa de los errores con un pánico.
        std::panic::catch_unwind(|| convert(&input, from, to, &output, &options))
            .unwrap_or_else(|_| Err(err("imagen dañada o no admitida")))
    })
    .await
    .map_err(err)?
}

/// La imagen ya derecha, con su tamaño. Si la cámara la guardó girada, crea al
/// lado una copia que no depende de esa etiqueta; si no, devuelve la misma.
pub async fn upright(input: PathBuf, from: &'static str) -> Result<(PathBuf, u32, u32)> {
    let (w, h, orientation) = measure(&input, from)?;
    if orientation == Orientation::NoTransforms {
        return Ok((input, w, h));
    }
    let fixed = input.with_file_name(format!("derecha.{from}"));
    convert_file(input, from, from, fixed.clone(), Options { quality: Quality::Best, ..Default::default() }).await?;
    Ok((fixed, w, h))
}

fn format(id: &str) -> Result<ImageFormat> {
    ImageFormat::from_extension(id).ok_or_else(|| err(format!("formato no admitido: {id}")))
}

/// Una imagen ya derecha, con lo que la acompaña.
pub struct Loaded {
    pub image: DynamicImage,
    pub icc: Option<Vec<u8>>,
    pub exif: Option<Vec<u8>>,
}

pub fn load(input: &Path, from: &str) -> Result<Loaded> {
    let mut reader = ImageReader::open(input)?;
    reader.set_format(format(from)?);
    let mut limits = Limits::default();
    limits.max_alloc = Some(2 << 30);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(err)?;

    let icc = decoder.icc_profile().map_err(err)?.filter(|p| is_rgb_or_gray(p));
    let mut exif = decoder.exif_metadata().map_err(err)?;
    let orientation = decoder.orientation().map_err(err)?;
    let mut image = DynamicImage::from_decoder(decoder).map_err(err)?;
    if orientation != Orientation::NoTransforms {
        // La imagen se gira de verdad y la etiqueta deja de pedirlo.
        image.apply_orientation(orientation);
        if let Some(chunk) = &mut exif {
            let _ = Orientation::remove_from_exif_chunk(chunk);
        }
    }
    Ok(Loaded { image, icc, exif })
}

/// Tamaño ya derecho y giro que pide la etiqueta de la cámara.
pub fn measure(input: &Path, from: &str) -> Result<(u32, u32, Orientation)> {
    let mut reader = ImageReader::open(input)?;
    reader.set_format(format(from)?);
    let mut decoder = reader.into_decoder().map_err(err)?;
    let (w, h) = decoder.dimensions();
    let orientation = decoder.orientation().map_err(err)?;
    let sideways = matches!(orientation, Orientation::Rotate90 | Orientation::Rotate270 | Orientation::Rotate90FlipH | Orientation::Rotate270FlipH);
    Ok(if sideways { (h, w, orientation) } else { (w, h, orientation) })
}

fn convert(input: &Path, from: &str, to: &str, output: &Path, options: &Options) -> Result<()> {
    let Loaded { mut image, icc, exif } = load(input, from)?;
    let limit = if to == "ico" { Some(options.max_side.unwrap_or(256).min(256)) } else { options.max_side };
    if let Some(limit) = limit {
        image = shrink(image, limit)?;
    }

    let best = options.quality == Quality::Best;
    let quality = match (to, best) {
        (_, true) => 95.0,
        ("webp", _) => 82.0,
        _ => 85.0,
    };
    let bytes = encode(&image, to, quality, best)?;
    std::fs::write(output, embed(bytes, to, icc, exif)?)?;
    Ok(())
}

/// Un perfil CMYK ya no describe los píxeles una vez pasados a RGB.
fn is_rgb_or_gray(icc: &[u8]) -> bool {
    matches!(icc.get(16..20), Some(b"RGB " | b"GRAY"))
}

pub fn shrink(image: DynamicImage, max_side: u32) -> Result<DynamicImage> {
    let (w, h) = (image.width(), image.height());
    let side = w.max(h);
    if side <= max_side {
        return Ok(image);
    }
    let scale = |v: u32| ((v as u64 * max_side as u64 + side as u64 / 2) / side as u64).max(1) as u32;
    let mut out = DynamicImage::new(scale(w), scale(h), image.color());
    Resizer::new().resize(&image, &mut out, &ResizeOptions::new()).map_err(err)?;
    Ok(out)
}

/// `full_color` guarda el color de cada píxel en JPG, sin agruparlos.
pub fn encode(image: &DynamicImage, to: &str, quality: f32, full_color: bool) -> Result<Vec<u8>> {
    match to {
        "jpg" => {
            let rgb = flatten(image);
            let mut c = mozjpeg::Compress::new(mozjpeg::ColorSpace::JCS_RGB);
            c.set_size(rgb.width() as usize, rgb.height() as usize);
            if full_color {
                c.set_quality(quality);
                c.set_chroma_sampling_pixel_sizes((1, 1), (1, 1));
            } else {
                c.set_fastest_defaults();
                c.set_quality(quality);
            }
            let mut c = c.start_compress(Vec::new())?;
            c.write_scanlines(&rgb)?;
            Ok(c.finish()?)
        }
        "webp" => {
            let data = if image.color().has_alpha() {
                let rgba = image.to_rgba8();
                webp::Encoder::from_rgba(&rgba, rgba.width(), rgba.height()).encode_simple(false, quality)
            } else {
                let rgb = image.to_rgb8();
                webp::Encoder::from_rgb(&rgb, rgb.width(), rgb.height()).encode_simple(false, quality)
            };
            // Falla, por ejemplo, por encima de 16383 píxeles de lado.
            Ok(data.map_err(|e| err(format!("WebP: {e:?}")))?.to_vec())
        }
        _ => {
            let mut out = Cursor::new(Vec::new());
            match (to, image) {
                // ICO y BMP no guardan 16 bits por canal.
                ("ico" | "bmp", _) => image.to_rgba8().write_to(&mut out, format(to)?),
                _ => image.write_to(&mut out, format(to)?),
            }
            .map_err(err)?;
            Ok(out.into_inner())
        }
    }
}

/// JPG no tiene transparencia: se compone sobre blanco.
fn flatten(image: &DynamicImage) -> RgbImage {
    if !image.color().has_alpha() {
        return image.to_rgb8();
    }
    let rgba = image.to_rgba8();
    let mut rgb = RgbImage::new(rgba.width(), rgba.height());
    for (out, p) in rgb.pixels_mut().zip(rgba.pixels()) {
        let a = p[3] as u32;
        *out = Rgb([0, 1, 2].map(|c| ((p[c] as u32 * a + 255 * (255 - a) + 127) / 255) as u8));
    }
    rgb
}

/// Conserva el perfil de color y los datos de la foto (fecha, cámara…).
pub fn embed(bytes: Vec<u8>, to: &str, icc: Option<Vec<u8>>, exif: Option<Vec<u8>>) -> Result<Vec<u8>> {
    if icc.is_none() && exif.is_none() {
        return Ok(bytes);
    }
    let (icc, exif) = (icc.map(Bytes::from), exif.map(Bytes::from));
    macro_rules! with {
        ($kind:ty) => {{
            let mut parts = <$kind>::from_bytes(bytes.into()).map_err(err)?;
            parts.set_icc_profile(icc);
            parts.set_exif(exif);
            let mut out = Vec::new();
            parts.encoder().write_to(&mut out)?;
            Ok(out)
        }};
    }
    match to {
        "jpg" => with!(img_parts::jpeg::Jpeg),
        "png" => with!(img_parts::png::Png),
        "webp" => with!(img_parts::webp::WebP),
        _ => Ok(bytes),
    }
}
