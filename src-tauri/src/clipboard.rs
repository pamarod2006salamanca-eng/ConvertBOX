//! Lo que hay copiado, para pegar archivos del Finder: la ventana no ve su ruta.
//! Solo se lee al pulsar ⌘V.

use serde::Serialize;
use std::path::PathBuf;

#[derive(Default, Serialize)]
pub struct Copied {
    files: Vec<PathBuf>,
    text: Option<String>,
}

#[cfg(target_os = "macos")]
fn read() -> Copied {
    objc2::rc::autoreleasepool(|_| read_from(&objc2_app_kit::NSPasteboard::generalPasteboard()))
}

#[cfg(target_os = "macos")]
fn read_from(board: &objc2_app_kit::NSPasteboard) -> Copied {
    use objc2_app_kit::{NSPasteboardTypeFileURL, NSPasteboardTypeString};
    use objc2_foundation::NSURL;

    // SAFETY: son constantes de AppKit, siempre presentes.
    let (file, text) = unsafe { (NSPasteboardTypeFileURL, NSPasteboardTypeString) };
    let files = board
        .pasteboardItems()
        .into_iter()
        .flat_map(|items| items.to_vec())
        // El Finder da un identificador en lugar de la ruta: hay que resolverlo.
        .filter_map(|item| NSURL::URLWithString(&*item.stringForType(file)?)?.filePathURL()?.path())
        .map(|path| PathBuf::from(path.to_string()))
        .collect::<Vec<_>>();
    // Al copiar un archivo, el texto es solo su nombre.
    let text = if files.is_empty() { board.stringForType(text).map(|t| t.to_string()) } else { None };
    Copied { files, text }
}

#[cfg(not(target_os = "macos"))]
fn read() -> Copied {
    Copied::default()
}

#[tauri::command]
pub fn copied() -> Copied {
    read()
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    use objc2_app_kit::{NSPasteboard, NSPasteboardTypeFileURL, NSPasteboardTypeString};
    use objc2_foundation::{NSString, NSURL};

    #[test]
    fn distingue_archivos_y_texto() {
        // Uno propio: el del usuario no se toca.
        let board = NSPasteboard::pasteboardWithUniqueName();
        let dir = std::env::temp_dir().canonicalize().unwrap();
        let file = dir.join(format!("año ñu {}.txt", std::process::id()));
        std::fs::write(&file, "x").unwrap();
        let url = NSURL::fileURLWithPath(&NSString::from_str(file.to_str().unwrap()));
        let (as_file, as_text) = unsafe { (NSPasteboardTypeFileURL, NSPasteboardTypeString) };
        // Con ruta y con identificador, como lo copia el Finder.
        for url in [url.clone(), url.fileReferenceURL().unwrap()] {
            board.clearContents();
            board.setString_forType(&url.absoluteString().unwrap(), as_file);
            board.setString_forType(&NSString::from_str("año ñu.txt"), as_text);
            let copied = read_from(&board);
            assert_eq!(copied.files.iter().map(|f| f.canonicalize().unwrap()).collect::<Vec<_>>(), std::slice::from_ref(&file));
            assert_eq!(copied.text, None);
        }
        board.clearContents();
        board.setString_forType(&NSString::from_str("https://youtu.be/a"), as_text);
        let copied = read_from(&board);
        assert!(copied.files.is_empty() && copied.text.as_deref() == Some("https://youtu.be/a"));
        board.clearContents();
        std::fs::remove_file(&file).unwrap();
    }
}
