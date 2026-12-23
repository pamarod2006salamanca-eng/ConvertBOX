//! La función de macOS que separa lo que hay en primer plano. Desde macOS 14.

use image::{DynamicImage, GrayImage, ImageFormat};
use objc2::{AnyThread, rc::autoreleasepool, runtime::AnyClass};
use objc2_core_video::{
    CVPixelBufferGetBaseAddress, CVPixelBufferGetBytesPerRow, CVPixelBufferGetHeight, CVPixelBufferGetPixelFormatType,
    CVPixelBufferGetWidth, CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags, CVPixelBufferUnlockBaseAddress,
};
use objc2_foundation::{NSArray, NSData, NSDictionary};
use objc2_vision::{VNGenerateForegroundInstanceMaskRequest, VNImageRequestHandler, VNRequest};
use std::io::Cursor;

/// `L00f`: un número decimal por píxel.
const FLOAT_MASK: u32 = u32::from_be_bytes(*b"L00f");

pub fn available() -> bool {
    AnyClass::get(c"VNGenerateForegroundInstanceMaskRequest").is_some()
}

/// Máscara del tamaño de la imagen, o nada si no encuentra ningún objeto.
pub fn mask(image: &DynamicImage) -> Result<Option<GrayImage>, String> {
    if !available() {
        return Err("hace falta macOS 14 o posterior".into());
    }
    let mut bytes = Vec::new();
    // Sin comprimir: es solo para pasarla en memoria.
    image.to_rgb8().write_to(&mut Cursor::new(&mut bytes), ImageFormat::Bmp).map_err(|e| e.to_string())?;
    autoreleasepool(|_| {
        let handler = VNImageRequestHandler::initWithData_options(VNImageRequestHandler::alloc(), &NSData::with_bytes(&bytes), &NSDictionary::new());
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
