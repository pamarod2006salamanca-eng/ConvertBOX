//! Imágenes: las comunes dentro del propio proceso; el resto, con ImageMagick.

use super::{Edits, Info, Sound, invalid, megabytes, metadata};
use crate::{
    Error, JobContext, Options, Quality, Result,
    convert::Converter,
    detect,
    engines::{
        magick,
        native_image::{self, Loaded},
    },
};
use image::{DynamicImage, metadata::Orientation};
use std::{fs, path::{Path, PathBuf}};

/// Calidad al volver a guardar una foto: no se distingue del original.
const QUALITY: f32 = 92.0;
/// Por debajo se ven defectos: antes que bajar más, se reduce el tamaño.
const MIN_QUALITY: f32 = 55.0;
const MIN_SIDE: u32 = 64;

/// WebP con movimiento, o cualquier GIF: conservan todos sus fotogramas.
pub fn animated(path: &Path, format: &str) -> bool {
    format == "gif" || format == "webp" && fs::read(path).is_ok_and(|b| b.get(12..16) == Some(b"VP8X") && b.get(20).is_some_and(|f| f & 2 != 0))
}

fn native(format: &str) -> bool {
    matches!(format, "jpg" | "png" | "webp" | "bmp")
}

/// Formato en el que se guarda: el mismo, salvo los que no se pueden escribir.
fn output_format(from: &'static str) -> &'static str {
    match from {
        "svg" | "psd" | "ico" => "png",
        "raw" => "jpg",
        other => other,
    }
}

pub async fn size(path: &Path, format: &'static str, ctx: &JobContext) -> Result<(u32, u32)> {
    if native(format) || format == "gif" {
        return native_image::measure(path, format).map(|(w, h, _)| (w, h));
    }
    let dir = tempfile::Builder::new().prefix("convertbox-editar-").tempdir()?;
    magick::size(path, format, dir.path(), ctx).await
}

pub async fn preview(converter: &Converter, path: &Path, dir: &Path, ctx: &JobContext) -> Result<PathBuf> {
    // PNG para no perder la transparencia; las fotos, en JPG, que es más rápido.
    let to = if matches!(detect::detect(path)?.id, "svg" | "psd" | "ico" | "avif") { "png" } else { "jpg" };
    let options = Options { max_side: Some(1600), ..Default::default() };
    Ok(converter.convert(path, to, dir, &options, ctx).await?.remove(0))
}

pub async fn edit(path: &Path, from: &'static str, info: &Info, e: &Edits, dir: &Path, ctx: &JobContext) -> Result<(PathBuf, &'static str)> {
    if e.start.is_some() || e.end.is_some() || e.sound != Sound::Keep || e.gif.is_some() {
        return Err(invalid("Ese cambio es para vídeos y audios."));
    }
    if let Some(limit) = e.max_bytes {
        if info.animated {
            return Err(invalid("El peso de una animación no se puede fijar. Reduce su tamaño en píxeles."));
        }
        let only_size = *e == Edits { max_bytes: e.max_bytes, quality: e.quality, lossless: e.lossless, ..Default::default() };
        if only_size && path.metadata()?.len() <= limit {
            return Err(invalid(format!("El archivo ya ocupa menos de {}.", megabytes(limit))));
        }
    }
    let to = output_format(from);
    if !native(from) || info.animated {
        let done = dir.join("magick");
        fs::create_dir(&done)?;
        let edit = magick::Edit { operations: operations(e, info), clean: e.clean };
        let options = Options { quality: Quality::Best, max_side: e.max_side, dpi: None };
        // Con un límite de peso, el resultado final lo escribe el motor propio.
        let step = if e.max_bytes.is_some() { "png" } else { to };
        let file = magick::run(path, from, step, &done, &options, &edit, ctx).await?.remove(0);
        let Some(limit) = e.max_bytes else { return Ok((file, to)) };
        return blocking(move || {
            let loaded = native_image::load(&file, "png")?;
            let to = if loaded.image.color().has_alpha() { "webp" } else { "jpg" };
            save(loaded, to, Some(limit), &file.with_file_name("final"))
        })
        .await;
    }

    let (path, e, out) = (path.to_path_buf(), e.clone(), dir.join("out"));
    blocking(move || {
        let (_, _, orientation) = native_image::measure(&path, from)?;
        if e.clean && !e.redraws() && e.max_bytes.is_none()
            && let Some(bytes) = metadata::clean(&fs::read(&path)?, from, orientation.to_exif())
        {
            fs::write(&out, bytes)?;
            return Ok((out, to));
        }
        let mut loaded = native_image::load(&path, from)?;
        loaded.image = apply(loaded.image, &e)?;
        if let Some(exif) = &mut loaded.exif {
            metadata::forget_thumbnail(exif);
        }
        if e.clean {
            loaded.exif = None;
        }
        let to = match e.max_bytes {
            Some(_) if to != "jpg" && to != "webp" => if loaded.image.color().has_alpha() { "webp" } else { "jpg" },
            _ => to,
        };
        save(loaded, to, e.max_bytes, &out)
    })
    .await
}

pub async fn blocking<T: Send + 'static>(work: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    tokio::task::spawn_blocking(move || {
        // mozjpeg avisa de los errores con un pánico.
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)).unwrap_or_else(|_| Err(Error::engine("Imagen", "imagen dañada o no admitida")))
    })
    .await
    .map_err(|e| Error::engine("Imagen", e))?
}

fn apply(mut image: DynamicImage, e: &Edits) -> Result<DynamicImage> {
    match e.turn() {
        90 => image.apply_orientation(Orientation::Rotate90),
        180 => image.apply_orientation(Orientation::Rotate180),
        270 => image.apply_orientation(Orientation::Rotate270),
        _ => {}
    }
    if e.mirror {
        image.apply_orientation(Orientation::FlipHorizontal);
    }
    if let Some(crop) = e.crop {
        let (x, y, w, h) = crop.pixels(image.width(), image.height());
        if w == 0 || h == 0 {
            return Err(invalid("El encuadre es demasiado pequeño."));
        }
        image = image.crop_imm(x, y, w, h);
    }
    match e.max_side {
        Some(side) => native_image::shrink(image, side),
        None => Ok(image),
    }
}

/// Los mismos cambios, para ImageMagick.
fn operations(e: &Edits, info: &Info) -> Vec<String> {
    let mut ops: Vec<String> = Vec::new();
    let mut add = |items: &[&str]| ops.extend(items.iter().map(|s| s.to_string()));
    let (mut w, mut h) = (info.width, info.height);
    if e.turn() != 0 {
        add(&["-rotate", &e.turn().to_string(), "+repage"]);
        if e.turn() != 180 {
            (w, h) = (h, w);
        }
    }
    if e.mirror {
        add(&["-flop"]);
    }
    if let Some(crop) = e.crop {
        let (x, y, w, h) = crop.pixels(w, h);
        add(&["-crop", &format!("{}x{}+{x}+{y}", w.max(1), h.max(1)), "+repage"]);
    }
    ops
}

fn save(loaded: Loaded, to: &'static str, limit: Option<u64>, out: &Path) -> Result<(PathBuf, &'static str)> {
    let Loaded { mut image, icc, mut exif } = loaded;
    let full = |image: &DynamicImage, quality: f32, exif: &Option<Vec<u8>>| {
        native_image::embed(native_image::encode(image, to, quality, false)?, to, icc.clone(), exif.clone())
    };
    let mut bytes = full(&image, QUALITY, &exif)?;
    if let Some(limit) = limit {
        let fits = |b: &Vec<u8>| b.len() as u64 <= limit;
        // En un archivo tan pequeño, los datos de la cámara pesan demasiado.
        if exif.as_ref().is_some_and(|e| e.len() as u64 > limit / 10) {
            exif = None;
        }
        while !fits(&bytes) {
            let smallest = full(&image, MIN_QUALITY, &exif)?;
            if fits(&smallest) {
                // Cabe: se busca la mejor calidad que siga cabiendo.
                bytes = smallest;
                let (mut low, mut high) = (MIN_QUALITY, QUALITY);
                while high - low > 2.0 {
                    let middle = ((low + high) / 2.0).round();
                    let attempt = full(&image, middle, &exif)?;
                    if fits(&attempt) {
                        (low, bytes) = (middle, attempt);
                    } else {
                        high = middle;
                    }
                }
                break;
            }
            let side = image.width().max(image.height());
            let ratio = (limit as f64 / smallest.len() as f64).sqrt().clamp(0.3, 0.95);
            let next = (side as f64 * ratio * 0.98) as u32;
            if next < MIN_SIDE {
                return Err(invalid(format!("La imagen no cabe en {}.", megabytes(limit))));
            }
            image = native_image::shrink(image, next)?;
            bytes = full(&image, QUALITY, &exif)?;
        }
    }
    fs::write(out, bytes)?;
    Ok((out.to_path_buf(), to))
}
