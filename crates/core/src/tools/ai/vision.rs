//! Las funciones de macOS que separan lo que hay en primer plano (desde macOS 14)
//! y que leen el texto de una imagen.

use super::text::Line;
use image::{DynamicImage, GrayImage, ImageFormat};
use objc2::{AnyThread, rc::{Retained, autoreleasepool}, runtime::AnyClass};
use objc2_core_video::{
    CVPixelBufferGetBaseAddress, CVPixelBufferGetBytesPerRow, CVPixelBufferGetHeight, CVPixelBufferGetPixelFormatType,
    CVPixelBufferGetWidth, CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags, CVPixelBufferUnlockBaseAddress,
};
use objc2_foundation::{NSArray, NSData, NSDictionary, NSString};
use objc2_vision::{VNGenerateForegroundInstanceMaskRequest, VNImageRequestHandler, VNRecognizeTextRequest, VNRequest, VNRequestTextRecognitionLevel};
use std::io::Cursor;

/// `L00f`: un número decimal por píxel.
const FLOAT_MASK: u32 = u32::from_be_bytes(*b"L00f");

/// Idiomas del texto, por preferencia. Se usan los que tenga este macOS.
const LANGUAGES: [&str; 7] = ["es", "en", "fr", "pt", "it", "de", "ca"];

pub fn available() -> bool {
    AnyClass::get(c"VNGenerateForegroundInstanceMaskRequest").is_some()
}

/// Sin comprimir: es solo para pasarla en memoria.
fn bitmap(image: &DynamicImage) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    image.to_rgb8().write_to(&mut Cursor::new(&mut bytes), ImageFormat::Bmp).map_err(|e| e.to_string())?;
    Ok(bytes)
}

fn handler(bytes: &[u8]) -> Retained<VNImageRequestHandler> {
    VNImageRequestHandler::initWithData_options(VNImageRequestHandler::alloc(), &NSData::with_bytes(bytes), &NSDictionary::new())
}

/// Máscara del tamaño de la imagen, o nada si no encuentra ningún objeto.
pub fn mask(image: &DynamicImage) -> Result<Option<GrayImage>, String> {
    if !available() {
        return Err("hace falta macOS 14 o posterior".into());
    }
    let bytes = bitmap(image)?;
    autoreleasepool(|_| {
        let handler = handler(&bytes);
        // SAFETY: la clase existe, y la petición y el resultado se usan en este mismo hilo.
        let buffer = unsafe {
            let request = VNGenerateForegroundInstanceMaskRequest::new();
            let list = NSArray::from_slice(&[request.as_ref() as &VNRequest]);
            handler.performRequests_error(&list).map_err(|e| e.localizedDescription().to_string())?;
            let Some(found) = request.results().and_then(|r| r.firstObject()) else { return Ok(None) };
            found
                .generateScaledMaskForImageForInstances_fromRequestHandler_error(&found.allInstances(), &handler)
                .map_err(|e| e.localizedDescription().to_string())?
        };
        let (w, h, row) = (CVPixelBufferGetWidth(&buffer), CVPixelBufferGetHeight(&buffer), CVPixelBufferGetBytesPerRow(&buffer));
        if CVPixelBufferGetPixelFormatType(&buffer) != FLOAT_MASK || (w, h) != (image.width() as usize, image.height() as usize) || row < w * 4 {
            return Err("máscara inesperada".into());
        }
        let mut mask = GrayImage::new(w as u32, h as u32);
        let lock = CVPixelBufferLockFlags::ReadOnly;
        // SAFETY: con el bloqueo puesto, la memoria tiene `h` filas de `row` bytes,
        // y cada fila empieza con `w` números decimales.
        unsafe {
            if CVPixelBufferLockBaseAddress(&buffer, lock) != 0 {
                return Err("no se puede leer la máscara".into());
            }
            let base = CVPixelBufferGetBaseAddress(&buffer) as *const u8;
            if !base.is_null() {
                for (y, line) in mask.chunks_exact_mut(w).enumerate() {
                    let from = std::slice::from_raw_parts(base.add(y * row) as *const f32, w);
                    line.iter_mut().zip(from).for_each(|(m, v)| *m = (v.clamp(0.0, 1.0) * 255.0).round() as u8);
                }
            }
            CVPixelBufferUnlockBaseAddress(&buffer, lock);
        }
        Ok(Some(mask))
    })
}

/// Las líneas de texto de la imagen, sin ordenar.
pub fn text(image: &DynamicImage) -> Result<Vec<Line>, String> {
    let bytes = bitmap(image)?;
    autoreleasepool(|_| {
        let request = VNRecognizeTextRequest::new();
        request.setRecognitionLevel(VNRequestTextRecognitionLevel::Accurate);
        request.setUsesLanguageCorrection(true);
        request.setAutomaticallyDetectsLanguage(true);
        // SAFETY: las peticiones y sus resultados se usan en este mismo hilo.
        unsafe {
            if let Ok(known) = request.supportedRecognitionLanguagesAndReturnError() {
                let known: Vec<String> = known.to_vec().iter().map(|l| l.to_string()).collect();
                let wanted: Vec<_> = LANGUAGES
                    .iter()
                    .filter_map(|l| known.iter().find(|k| k.split('-').next() == Some(l)))
                    .map(|l| NSString::from_str(l))
                    .collect();
                if !wanted.is_empty() {
                    request.setRecognitionLanguages(&NSArray::from_retained_slice(&wanted));
                }
            }
            let list = NSArray::from_slice(&[request.as_ref() as &VNRequest]);
            handler(&bytes).performRequests_error(&list).map_err(|e| e.localizedDescription().to_string())?;
        }
        let Some(found) = request.results() else { return Ok(Vec::new()) };
        Ok(found
            .to_vec()
            .iter()
            .filter_map(|line| {
                let text = line.topCandidates(1).firstObject()?.string().to_string();
                // SAFETY: solo lee un dato del resultado.
                let place = unsafe { line.boundingBox() };
                // Vision mide desde abajo.
                Some(Line { text, x: place.origin.x, y: 1.0 - place.origin.y - place.size.height, w: place.size.width, h: place.size.height })
            })
            .collect())
    })
}
