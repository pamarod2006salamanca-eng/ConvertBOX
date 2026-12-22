//! Quitar el fondo de una imagen con BiRefNet, ejecutado en local.

use crate::{Error, Result};
use fast_image_resize::{FilterType, ResizeAlg, ResizeOptions, Resizer};
use image::{DynamicImage, GrayImage, RgbImage, RgbaImage};
use ort::{session::{Session, builder::AutoDevicePolicy}, value::Tensor};
use std::path::Path;

const SIDE: u32 = 1024;
const MEAN: [f32; 3] = [0.485, 0.456, 0.406];
const STD: [f32; 3] = [0.229, 0.224, 0.225];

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
        let env = ort::init().with_telemetry(false).build().map_err(err)?;
        let session = Session::builder(&env)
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

    pub fn remove(&mut self, image: &DynamicImage) -> Result<RgbaImage> {
        let mask = self.mask(image)?;
        let mut out = image.to_rgba8();
        for (pixel, m) in out.pixels_mut().zip(mask.pixels()) {
            // Se conserva la transparencia que ya tuviera la imagen.
            pixel[3] = (pixel[3] as u16 * m[0] as u16 / 255) as u8;
        }
        Ok(out)
    }

    fn mask(&mut self, image: &DynamicImage) -> Result<GrayImage> {
        let (w, h) = (image.width(), image.height());
        let small = resize(&image.to_rgb8().into(), SIDE, SIDE)?.into_rgb8();
        let tensor = Tensor::from_array(([1usize, 3, SIDE as usize, SIDE as usize], planar(&small)))
            .map_err(err)?;
        let outputs = self.session.run(ort::inputs![self.input.as_str() => tensor]).map_err(err)?;
        let (_, logits) = outputs[outputs.len() - 1].try_extract_tensor::<f32>().map_err(err)?;
        let data: Vec<u8> = logits.iter().map(|x| (255.0 / (1.0 + (-x).exp())).round() as u8).collect();
        let mask = GrayImage::from_raw(SIDE, SIDE, data).ok_or_else(|| err("máscara inesperada"))?;
        Ok(resize(&mask.into(), w, h)?.into_luma8())
    }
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
