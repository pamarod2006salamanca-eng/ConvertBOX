//! Quita los datos ocultos de una foto (lugar, fecha, cámara, autor…) copiando
//! los bytes de la imagen tal cual: no pierde calidad. Se conserva lo que hace
//! falta para verla bien: el perfil de color y hacia dónde está girada.

use img_parts::{Bytes, png::PngChunk};

/// `None` si el formato no se conoce o el archivo está dañado.
pub fn clean(bytes: &[u8], format: &str, orientation: u8) -> Option<Vec<u8>> {
    match format {
        "jpg" => jpg(bytes, orientation),
        "png" => png(bytes, orientation),
        "webp" => webp(bytes, orientation),
        _ => None,
    }
}

fn be16(b: &[u8], at: usize) -> Option<usize> {
    Some(u16::from_be_bytes(b.get(at..at + 2)?.try_into().ok()?) as usize)
}

fn jpg(b: &[u8], orientation: u8) -> Option<Vec<u8>> {
    let mut out = b.strip_prefix(&[0xFF, 0xD8]).map(|_| vec![0xFF, 0xD8])?;
    let mut turn = (orientation > 1).then(|| {
        let exif = [b"Exif\0\0".as_slice(), &only_orientation(orientation)].concat();
        [&[0xFF, 0xE1], ((exif.len() + 2) as u16).to_be_bytes().as_slice(), &exif].concat()
    });
    let mut at = 2;
    loop {
        // Entre segmentos puede haber relleno de 0xFF.
        while b.get(at) == Some(&0xFF) && b.get(at + 1) == Some(&0xFF) {
            at += 1;
        }
        let (0xFF, marker) = (*b.get(at)?, *b.get(at + 1)?) else { return None };
        if marker == 0xD9 {
            // Lo que haya después (otra foto, un vídeo corto) no se copia.
            out.extend([0xFF, 0xD9]);
            return Some(out);
        }
        let end = at + 2 + be16(b, at + 2)?;
        let body = b.get(at + 4..end)?;
        let keep = match marker {
            0xE0 | 0xEE => true, // JFIF y Adobe: dicen cómo leer el color
            0xE2 => body.starts_with(b"ICC_PROFILE\0"),
            0xE1..=0xEF | 0xFE => false,
            _ => true,
        };
        if marker != 0xE0
            && let Some(turn) = turn.take()
        {
            out.extend(turn);
        }
        if keep {
            out.extend(&b[at..end]);
        }
        at = end;
        if marker == 0xDA {
            // Datos comprimidos: llegan hasta el siguiente marcador de verdad.
            let start = at;
            while !(b.get(at) == Some(&0xFF) && !matches!(b.get(at + 1)?, 0x00 | 0xFF | 0xD0..=0xD7)) {
                at += 1;
                b.get(at)?;
            }
            out.extend(&b[start..at]);
        }
    }
}

fn png(b: &[u8], orientation: u8) -> Option<Vec<u8>> {
    const SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";
    b.strip_prefix(SIGNATURE)?;
    let mut out = SIGNATURE.to_vec();
    let mut at = SIGNATURE.len();
    loop {
        let len = u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?) as usize;
        let kind = b.get(at + 4..at + 8)?;
        let end = at.checked_add(len)?.checked_add(12)?;
        let chunk = b.get(at..end)?;
        if !matches!(kind, b"eXIf" | b"tEXt" | b"zTXt" | b"iTXt" | b"tIME") {
            out.extend(chunk);
        }
        if kind == b"IHDR" && orientation > 1 {
            let exif = PngChunk::new(*b"eXIf", Bytes::from(only_orientation(orientation)));
            let mut bytes = Vec::new();
            exif.encoder().write_to(&mut bytes).ok()?;
            out.extend(bytes);
        }
        if kind == b"IEND" {
            return Some(out);
        }
        at = end;
    }
}

fn webp(b: &[u8], orientation: u8) -> Option<Vec<u8>> {
    if b.get(..4)? != b"RIFF" || b.get(8..12)? != b"WEBP" || orientation > 1 {
        return None;
    }
    let mut out = b[..12].to_vec();
    let mut at = 12;
    while at + 8 <= b.len() {
        let len = u32::from_le_bytes(b[at + 4..at + 8].try_into().ok()?) as usize;
        let end = at.checked_add(8 + len + len % 2)?.min(b.len());
        let kind = &b[at..at + 4];
        if !matches!(kind, b"EXIF" | b"XMP ") {
            let from = out.len();
            out.extend(b.get(at..end)?);
            if kind == b"VP8X" {
                *out.get_mut(from + 8)? &= !0b0000_1100; // ya no hay EXIF ni XMP
            }
        }
        at = end;
    }
    let size = (out.len() - 8) as u32;
    out[4..8].copy_from_slice(&size.to_le_bytes());
    Some(out)
}

/// Un EXIF con una sola etiqueta: hacia dónde está girada la foto.
fn only_orientation(orientation: u8) -> Vec<u8> {
    let mut tiff = b"MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01".to_vec();
    tiff.extend([0, orientation, 0, 0, 0, 0, 0, 0]);
    tiff
}

/// Borra la miniatura que las cámaras guardan dentro del EXIF: tras recortar una
/// foto, seguiría enseñando la imagen entera.
pub fn forget_thumbnail(tiff: &mut [u8]) {
    let _ = find_and_erase(tiff);
}

fn find_and_erase(t: &mut [u8]) -> Option<()> {
    let little = match t.get(..2)? {
        b"II" => true,
        b"MM" => false,
        _ => return None,
    };
    let int = |t: &[u8], at: usize, n: usize| -> Option<usize> {
        let b = t.get(at..at.checked_add(n)?)?;
        let fold = |acc: usize, x: &u8| acc << 8 | *x as usize;
        Some(if little { b.iter().rev().fold(0, fold) } else { b.iter().fold(0, fold) })
    };
    let first = int(t, 4, 4)?;
    let link = first + 2 + int(t, first, 2)? * 12;
    let second = int(t, link, 4)?;
    if second == 0 {
        return None;
    }
    let (mut start, mut len) = (0, 0);
    for n in 0..int(t, second, 2)? {
        let entry = second + 2 + n * 12;
        match int(t, entry, 2)? {
            0x0201 => start = int(t, entry + 8, 4)?,
            0x0202 => len = int(t, entry + 8, 4)?,
            _ => {}
        }
    }
    let end = start.checked_add(len)?.min(t.len());
    if start > 8 && start < end {
        t[start..end].fill(0);
    }
    t[link..link + 4].fill(0);
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn borra_la_miniatura_del_exif() {
        // Una etiqueta en el primer bloque y una miniatura de 4 bytes en el segundo.
        let mut t = b"II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x01\0\0\0\x1a\0\0\0".to_vec();
        t.extend(b"\x02\0\x01\x02\x04\0\x01\0\0\0\x38\0\0\0\x02\x02\x04\0\x01\0\0\0\x04\0\0\0\0\0\0\0MINI");
        assert_eq!(&t[0x38..], b"MINI");
        forget_thumbnail(&mut t);
        assert_eq!(&t[0x38..], [0; 4]);
        assert_eq!(&t[22..26], [0; 4]);
        // Datos absurdos no hacen que falle.
        forget_thumbnail(&mut b"II*\0\xff\xff\xff\xff".to_vec());
        forget_thumbnail(&mut b"MM".to_vec());
    }

    #[test]
    fn un_archivo_cortado_no_se_da_por_bueno() {
        for (bytes, format) in [(&b"\xff\xd8\xff\xe1\x00"[..], "jpg"), (b"\x89PNG\r\n\x1a\n\0\0", "png"), (b"RIFF", "webp")] {
            assert!(clean(bytes, format, 1).is_none());
        }
    }
}
