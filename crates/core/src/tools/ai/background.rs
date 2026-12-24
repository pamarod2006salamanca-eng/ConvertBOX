//! Quitar el fondo de una imagen: con BiRefNet o con la función de macOS.

use super::{Backdrop, Cutout};
use crate::{
    Error, JobContext, Options, Result,
    convert::Converter,
    detect,
    engines::native_image,
    formats::Category,
    tools::edit::{animated, blocking, unreadable},
};
use fast_image_resize::{FilterType, ResizeAlg, ResizeOptions, Resizer};
use image::{DynamicImage, GenericImageView, GrayImage, Rgb, Rgb32FImage, RgbImage, RgbaImage, imageops};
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
        return Err(Error::Invalid("No se puede usar una imagen con movimiento.".into()));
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

/// Lo que irá detrás, ya leído.
pub enum Behind {
    Nothing,
    Color(Rgb<u8>),
    Blur,
    Image(DynamicImage),
}

impl Behind {
    pub async fn open(backdrop: &Backdrop, converter: &Converter, dir: &Path, ctx: &JobContext) -> Result<Self> {
        Ok(match backdrop {
            Backdrop::None => Behind::Nothing,
            Backdrop::Blur => Behind::Blur,
            Backdrop::Color { color } => Behind::Color(parse_color(color)?),
            Backdrop::Image { path } => {
                let format = detect::detect(path)?;
                if format.category != Category::Image {
                    return Err(Error::Invalid("El fondo tiene que ser una imagen.".into()));
                }
                // Aparte de los pasos de la otra imagen.
                let dir = dir.join("fondo");
                fs::create_dir(&dir)?;
                Behind::Image(open(path, format.id, converter, &dir, ctx).await?.image)
            }
        })
    }
}

/// Un color «#rrggbb».
fn parse_color(text: &str) -> Result<Rgb<u8>> {
    text.strip_prefix('#')
        .filter(|hex| hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
        .and_then(|hex| u32::from_str_radix(hex, 16).ok())
        .map(|n| Rgb([(n >> 16) as u8, (n >> 8) as u8, n as u8]))
        .ok_or_else(|| Error::Invalid("El color del fondo no es válido.".into()))
}

pub struct Cut {
    pub image: Loaded,
    pub behind: Behind,
    pub to: Cutout,
}

/// Sin `model`, usa la función de macOS.
pub async fn cut(Cut { image, behind, to }: Cut, model: Option<PathBuf>, remover: Arc<Mutex<Option<BackgroundRemover>>>, dir: &Path, ctx: &JobContext) -> Result<(PathBuf, &'static str)> {
    let ext = match to {
        Cutout::Png => "png",
        Cutout::Webp => "webp",
        Cutout::Jpg => "jpg",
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
        let Loaded { image, mut icc, exif } = image;
        let done = compose(&image, &mask, behind)?;
        if !done.color().has_alpha() {
            // Un perfil de grises no describe un fondo en color.
            icc = icc.filter(|p| p.get(16..20) != Some(b"GRAY"));
        }
        let bytes = native_image::encode(&done, ext, 90.0, false)?;
        fs::write(&file, native_image::embed(bytes, ext, icc, exif)?)?;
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

fn compose(image: &DynamicImage, mask: &GrayImage, behind: Behind) -> Result<DynamicImage> {
    let (w, h) = image.dimensions();
    let back = match behind {
        Behind::Nothing => return Ok(apply(image, mask).into()),
        Behind::Color(color) => RgbImage::from_pixel(w, h, color),
        Behind::Blur => blurred(image, mask)?,
        Behind::Image(back) => flat(&cover(&back, w, h)?),
    };
    Ok(over(&apply(image, mask), back).into())
}

/// Pone `top` encima de `back`, que mide lo mismo.
fn over(top: &RgbaImage, mut back: RgbImage) -> RgbImage {
    for (under, p) in back.pixels_mut().zip(top.pixels()) {
        let a = p[3] as u32;
        for c in 0..3 {
            under[c] = ((p[c] as u32 * a + under[c] as u32 * (255 - a) + 127) / 255) as u8;
        }
    }
    back
}

/// Sin transparencia: lo que se transparenta queda en blanco.
pub fn flat(image: &DynamicImage) -> RgbImage {
    if !image.color().has_alpha() {
        return image.to_rgb8();
    }
    over(&image.to_rgba8(), RgbImage::from_pixel(image.width(), image.height(), Rgb([255; 3])))
}

/// Llena todo el tamaño, centrada y sin deformarse.
fn cover(image: &DynamicImage, w: u32, h: u32) -> Result<DynamicImage> {
    let mut out = DynamicImage::new(w, h, image.color());
    Resizer::new().resize(image, &mut out, &ResizeOptions::new().fit_into_destination(None)).map_err(err)?;
    Ok(out)
}

/// La propia imagen desenfocada. Se hace en pequeño, que es mucho más rápido y
/// no se nota, y sin contar lo recortado, que si no dejaría un halo alrededor.
fn blurred(image: &DynamicImage, mask: &GrayImage) -> Result<RgbImage> {
    const SMALL: u32 = 256;
    let (w, h) = image.dimensions();
    let scale = (SMALL as f32 / w.max(h) as f32).min(1.0);
    let small = |v: u32| ((v as f32 * scale).round() as u32).max(1);
    let (sw, sh) = (small(w), small(h));
    let colors = flat(&resize(image, sw, sh)?);
    let mask = resize(&DynamicImage::from(mask.clone()), sw, sh)?.into_luma8();
    // Un mínimo para que el centro de un recorte grande no se quede sin color.
    let weight = |m: u8| ((255 - m) as f32 / 255.0).powi(2).max(1e-4);
    let (mut sum, mut weights) = (Rgb32FImage::new(sw, sh), Rgb32FImage::new(sw, sh));
    for (((s, k), c), m) in sum.pixels_mut().zip(weights.pixels_mut()).zip(colors.pixels()).zip(mask.pixels()) {
        let n = weight(m[0]);
        *s = Rgb(c.0.map(|v| v as f32 * n));
        *k = Rgb([n; 3]);
    }
    let sigma = sw.max(sh) as f32 * 0.025;
    let (sum, weights) = (imageops::blur(&sum, sigma), imageops::blur(&weights, sigma));
    let mut out = RgbImage::new(sw, sh);
    for ((o, s), k) in out.pixels_mut().zip(sum.pixels()).zip(weights.pixels()) {
        *o = Rgb([0, 1, 2].map(|c| (s[c] / k[c].max(1e-6)).round().clamp(0.0, 255.0) as u8));
    }
    Ok(resize(&out.into(), w, h)?.into_rgb8())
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

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Luma, Rgba};

    const RED: [u8; 3] = [255, 0, 0];

    /// Un cuadrado rojo en el centro de un fondo verde, con su máscara.
    fn square() -> (DynamicImage, GrayImage) {
        let inside = |x: u32, y: u32| (150..250).contains(&x) && (100..200).contains(&y);
        let image = RgbImage::from_fn(400, 300, |x, y| Rgb(if inside(x, y) { RED } else { [0, 200, 0] }));
        let mask = GrayImage::from_fn(400, 300, |x, y| Luma([if inside(x, y) { 255 } else { 0 }]));
        (image.into(), mask)
    }

    #[test]
    fn sin_fondo_nuevo_queda_transparente() {
        let (image, mask) = square();
        let done = compose(&image, &mask, Behind::Nothing).unwrap();
        assert!(done.color().has_alpha());
        assert_eq!((done.get_pixel(200, 150), done.get_pixel(5, 5)[3]), (Rgba([255, 0, 0, 255]), 0));
    }

    #[test]
    fn pone_un_color_detras() {
        let (image, mut mask) = square();
        mask.put_pixel(200, 150, Luma([128]));
        let done = compose(&image, &mask, Behind::Color(parse_color("#0000fF").unwrap())).unwrap();
        assert!(!done.color().has_alpha());
        let done = done.into_rgb8();
        assert_eq!((done.get_pixel(5, 5).0, done.get_pixel(180, 150).0), ([0, 0, 255], RED));
        assert_eq!(done.get_pixel(200, 150).0, [128, 0, 127]);
        for bad in ["", "0000ff", "#00f", "#0000fg", "#+000ff", "#ñññ"] {
            assert!(parse_color(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn otra_foto_llena_el_fondo_sin_deformarse() {
        let (image, mask) = square();
        // Muy ancha: solo se ve su centro azul, no los lados blancos.
        let back = RgbImage::from_fn(900, 100, |x, _| Rgb(if (350..550).contains(&x) { [0, 0, 255] } else { [255; 3] }));
        let done = compose(&image, &mask, Behind::Image(back.into())).unwrap().into_rgb8();
        assert_eq!(done.dimensions(), (400, 300));
        for (x, y) in [(0, 0), (399, 0), (0, 299), (399, 299)] {
            assert_eq!(done.get_pixel(x, y).0, [0, 0, 255]);
        }
        assert_eq!(done.get_pixel(200, 150).0, RED);
        // Lo transparente de la otra foto queda en blanco.
        let clear = RgbaImage::from_pixel(10, 10, Rgba([0, 0, 0, 0]));
        assert_eq!(compose(&image, &mask, Behind::Image(clear.into())).unwrap().into_rgb8().get_pixel(5, 5).0, [255; 3]);
    }

    #[test]
    fn el_desenfoque_no_deja_halo() {
        let (image, mask) = square();
        let done = compose(&image, &mask, Behind::Blur).unwrap().into_rgb8();
        assert_eq!(done.get_pixel(200, 150).0, RED);
        for x in [0, 100, 140, 147] {
            let p = done.get_pixel(x, 150);
            assert!(p[0] < 12 && p[1] > 185, "{x}: {p:?}");
        }
        // Y desenfoca de verdad: unas rayas finas se funden.
        let stripes = RgbImage::from_fn(400, 300, |x, _| Rgb([if x / 4 % 2 == 0 { 0 } else { 255 }; 3]));
        let done = compose(&stripes.into(), &GrayImage::new(400, 300), Behind::Blur).unwrap().into_rgb8();
        assert!((90..165).contains(&done.get_pixel(200, 150)[0]));
    }
}
