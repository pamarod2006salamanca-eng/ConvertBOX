//! Quitar el fondo de una imagen: con BiRefNet o con la función de macOS.

use super::Cutout;
use crate::{
    Error, JobContext, Options, Result,
    convert::Converter,
    engines::native_image,
    tools::edit::{animated, blocking, unreadable},
};
use fast_image_resize::{FilterType, ResizeAlg, ResizeOptions, Resizer};
use image::{DynamicImage, GrayImage, RgbImage, RgbaImage};
use ort::{environment::Environment, session::{RunOptions, Session, builder::AutoDevicePolicy}, value::Tensor};
use std::{fs, path::{Path, PathBuf}, sync::{Arc, LazyLock, Mutex}};

pub use native_image::Loaded;

const SIDE: u32 = 1024;
const MEAN: [f32; 3] = [0.485, 0.456, 0.406];
const STD: [f32; 3] = [0.229, 0.224, 0.225];

/// `ort` solo deja crear uno por proceso, ni siquiera después de soltarlo.
static ENVIRONMENT: LazyLock<std::result::Result<Environment, String>> =
    LazyLock::new(|| ort::init().with_telemetry(false).build().map_err(|e| e.to_string()));

pub struct BackgroundRemover {
    session: Session,
    input: String,
}

fn err(e: impl std::fmt::Display) -> Error {
    Error::engine("Quitar fondo", e)
}

impl BackgroundRemover {
    /// Solo CPU: en un M3, CoreML tarda 49 s por imagen frente a 17 s de la CPU,
    /// y con el chip neuronal la carga se bloquea. Por eso también se anula la
    /// política por defecto de `ort`, que en macOS activa CoreML sin pedirlo.
    pub fn load(model: &Path) -> Result<Self> {
        let session = Session::builder(ENVIRONMENT.as_ref().map_err(err)?)
            .map_err(err)?
            .with_auto_device(AutoDevicePolicy::PreferCPU)
            .map_err(err)?
            .with_intra_threads(crate::performance_cores())
            .map_err(err)?
            .commit_from_file(model)
            .map_err(err)?;
        let input = session.inputs()[0].name().to_string();
        Ok(Self { session, input })
    }

    /// `stop` permite interrumpirlo desde otro hilo.
    pub fn mask(&mut self, image: &DynamicImage, stop: &RunOptions) -> Result<GrayImage> {
        let (w, h) = (image.width(), image.height());
        let small = resize(&image.to_rgb8().into(), SIDE, SIDE)?.into_rgb8();
        let tensor = Tensor::from_array(([1usize, 3, SIDE as usize, SIDE as usize], planar(&small)))
            .map_err(err)?;
        let outputs = self.session.run_with_options(ort::inputs![self.input.as_str() => tensor], stop).map_err(err)?;
        let (_, logits) = outputs[outputs.len() - 1].try_extract_tensor::<f32>().map_err(err)?;
        let data: Vec<u8> = logits.iter().map(|x| (255.0 / (1.0 + (-x).exp())).round() as u8).collect();
        let mask = GrayImage::from_raw(SIDE, SIDE, data).ok_or_else(|| err("máscara inesperada"))?;
        Ok(resize(&mask.into(), w, h)?.into_luma8())
    }
}

pub fn fast_available() -> bool {
    #[cfg(target_os = "macos")]
    return super::vision::available();
    #[cfg(not(target_os = "macos"))]
    false
}

/// La imagen ya derecha. Los formatos especiales pasan antes a PNG.
pub async fn open(path: &Path, from: &'static str, converter: &Converter, dir: &Path, ctx: &JobContext) -> Result<Loaded> {
    if animated(path, from) {
        return Err(Error::Invalid("No se puede quitar el fondo de una imagen con movimiento.".into()));
    }
    let native = matches!(from, "jpg" | "png" | "webp" | "bmp" | "gif");
    let (path, from) = if native {
        (path.to_path_buf(), from)
    } else {
        let step = dir.join("paso");
        fs::create_dir(&step)?;
        (converter.convert(path, "png", &step, &Options::default(), &JobContext::new(ctx.cancel.clone(), |_| {})).await?.remove(0), "png")
    };
    blocking(move || native_image::load(&path, from)).await.map_err(unreadable)
}

/// Sin `model`, usa la función de macOS.
pub async fn cut(image: Loaded, model: Option<PathBuf>, remover: Arc<Mutex<Option<BackgroundRemover>>>, to: Cutout, dir: &Path, ctx: &JobContext) -> Result<(PathBuf, &'static str)> {
    let ext = match to {
        Cutout::Png => "png",
        Cutout::Webp => "webp",
    };
    let out = dir.join(format!("recorte.{ext}"));
    let stop = Arc::new(RunOptions::new().map_err(err)?);
    let (stopping, cancel, file) = (stop.clone(), ctx.cancel.clone(), out.clone());
    let work = blocking(move || {
        let mask = match model {
            Some(model) => {
                let mut remover = remover.lock().unwrap_or_else(|e| e.into_inner());
                if remover.is_none() {
                    *remover = Some(BackgroundRemover::load(&model)?);
                }
                if cancel.is_cancelled() {
                    return Err(Error::Cancelled);
                }
                Some(remover.as_mut().expect("recién cargado").mask(&image.image, &stop)?)
            }
            None => fast_mask(&image.image)?,
        };
        let Some(mask) = mask.filter(|m| m.pixels().any(|p| p[0] > 127)) else {
            return Err(Error::Invalid("No se distingue ningún objeto del fondo.".into()));
        };
        let cut = DynamicImage::from(apply(&image.image, &mask));
        let bytes = native_image::encode(&cut, ext, 90.0, false)?;
        fs::write(&file, native_image::embed(bytes, ext, image.icc, image.exif)?)?;
        Ok(())
    });
    tokio::pin!(work);
    tokio::select! {
        done = &mut work => done?,
        _ = ctx.cancel.cancelled() => {
            let _ = stopping.terminate();
            // Se espera a que pare de verdad: sigue usando la memoria.
            let _ = work.await;
            return Err(Error::Cancelled);
        }
    }
    Ok((out, ext))
}

#[cfg(target_os = "macos")]
fn fast_mask(image: &DynamicImage) -> Result<Option<GrayImage>> {
    super::vision::mask(image).map_err(err)
}

#[cfg(not(target_os = "macos"))]
fn fast_mask(_: &DynamicImage) -> Result<Option<GrayImage>> {
    Err(Error::Invalid("El modo rápido solo existe en macOS.".into()))
}

fn apply(image: &DynamicImage, mask: &GrayImage) -> RgbaImage {
    let mut out = image.to_rgba8();
    for (pixel, m) in out.pixels_mut().zip(mask.pixels()) {
        // Se conserva la transparencia que ya tuviera la imagen.
        pixel[3] = (pixel[3] as u16 * m[0] as u16 / 255) as u8;
    }
    out
}

/// De píxeles RGB intercalados a planos normalizados, como espera el modelo.
fn planar(image: &RgbImage) -> Vec<f32> {
    let n = (image.width() * image.height()) as usize;
    let mut out = vec![0f32; n * 3];
    for (i, p) in image.pixels().enumerate() {
        for c in 0..3 {
            out[c * n + i] = (p[c] as f32 / 255.0 - MEAN[c]) / STD[c];
        }
    }
    out
}

fn resize(src: &DynamicImage, w: u32, h: u32) -> Result<DynamicImage> {
    let mut dst = DynamicImage::new(w, h, src.color());
    let options = ResizeOptions::new().resize_alg(ResizeAlg::Convolution(FilterType::Bilinear));
    Resizer::new().resize(src, &mut dst, &options).map_err(err)?;
    Ok(dst)
}
