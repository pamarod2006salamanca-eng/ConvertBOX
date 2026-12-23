//! Menú de macOS en español; el de Tauri viene en inglés.

use tauri::{
    AppHandle, Wry,
    menu::{AboutMetadata, Menu, MenuBuilder, PredefinedMenuItem as Item, SubmenuBuilder},
};

pub fn build(app: &AppHandle) -> tauri::Result<Menu<Wry>> {
    let main = SubmenuBuilder::new(app, "ConvertBOX")
        .item(&Item::about(app, Some("Acerca de ConvertBOX"), Some(AboutMetadata::default()))?)
        .separator()
        .item(&Item::services(app, Some("Servicios"))?)
        .separator()
        .item(&Item::hide(app, Some("Ocultar ConvertBOX"))?)
        .item(&Item::hide_others(app, Some("Ocultar otros"))?)
        .item(&Item::show_all(app, Some("Mostrar todo"))?)
        .separator()
        .item(&Item::quit(app, Some("Salir de ConvertBOX"))?)
        .build()?;
    let edit = SubmenuBuilder::new(app, "Edición")
        .item(&Item::undo(app, Some("Deshacer"))?)
        .item(&Item::redo(app, Some("Rehacer"))?)
        .separator()
        .item(&Item::cut(app, Some("Cortar"))?)
        .item(&Item::copy(app, Some("Copiar"))?)
        .item(&Item::paste(app, Some("Pegar"))?)
        .item(&Item::select_all(app, Some("Seleccionar todo"))?)
        .build()?;
    let window = SubmenuBuilder::new(app, "Ventana")
        .item(&Item::minimize(app, Some("Minimizar"))?)
        .item(&Item::maximize(app, Some("Zoom"))?)
        .item(&Item::fullscreen(app, Some("Pantalla completa"))?)
        .separator()
        .item(&Item::close_window(app, Some("Cerrar ventana"))?)
        .build()?;
    MenuBuilder::new(app).items(&[&main, &edit, &window]).build()
}
