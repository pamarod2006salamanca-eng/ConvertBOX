#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod clipboard;
mod history;
#[cfg(target_os = "macos")]
mod menu;
mod settings;
#[cfg(target_os = "macos")]
mod uninstall;
mod update;

use base64::{Engine as _, prelude::BASE64_STANDARD as BASE64};
use history::{Entry, History};
use serde::Serialize;
use settings::{Settings, Store};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_notification::NotificationExt;
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;
use convertbox_core::{
    JobContext,
    convert::{Converter, Target},
    detect,
    formats::Format,
    locate, output, packages,
    queue::{Event, Queue, Request, State as JobState},
    tools::{
        ai::{self, Ai},
        download::{self, Downloader},
        edit,
        pdf,
    },
};

/// Tope al soltar una carpeta, para no congelar la ventana con un disco entero.
const MAX_FILES: usize = 2000;

type Pending = Arc<Mutex<HashMap<u64, Started>>>;

/// Lo que el historial necesita de un trabajo en marcha.
struct Started {
    input: PathBuf,
    title: Option<String>,
    to: String,
}

/// Archivos recibidos con «Abrir con» que la interfaz aún no ha recogido.
#[derive(Default)]
struct Opened(Mutex<Vec<PathBuf>>);

/// Detiene la estimación en marcha, para no quitarle sitio a los trabajos.
#[derive(Default)]
struct Estimating(Mutex<CancellationToken>);

#[derive(Serialize)]
struct Inspected {
    path: PathBuf,
    name: String,
    size: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    format: Option<&'static Format>,
    targets: Vec<Target>,
}

fn collect(path: &Path, inside_folder: bool, out: &mut Vec<PathBuf>) {
    if out.len() >= MAX_FILES {
        return;
    }
    if !path.is_dir() {
        // De una carpeta solo interesa lo que se sabe convertir.
        if !inside_folder || detect::detect(path).is_ok() {
            out.push(path.to_path_buf());
        }
        return;
    }
    let mut children: Vec<_> = std::fs::read_dir(path).into_iter().flatten().flatten().map(|e| e.path()).collect();
    children.sort();
    for child in children {
        let hidden = child.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.'));
        if !hidden && !child.is_symlink() {
            collect(&child, true, out);
        }
    }
}

/// Reconoce los archivos y dice a qué se puede convertir cada uno.
#[tauri::command(async)]
fn inspect(paths: Vec<PathBuf>, queue: State<'_, Queue>) -> Vec<Inspected> {
    let mut files = Vec::new();
    paths.iter().for_each(|p| collect(p, false, &mut files));
    files
        .into_iter()
        .map(|path| {
            let format = detect::detect(&path).ok();
            Inspected {
                name: path.file_name().unwrap_or_default().to_string_lossy().into_owned(),
                size: path.metadata().map_or(0, |m| m.len()),
                targets: format.map(|f| queue.converter().targets(f)).unwrap_or_default(),
                format,
                path,
            }
        })
        .collect()
}

/// Cuánto ocupará una conversión. Cada consulta detiene la anterior.
#[tauri::command]
async fn estimate(request: Request, queue: State<'_, Queue>, estimating: State<'_, Estimating>) -> Result<Option<u64>, String> {
    let ctx = JobContext::silent();
    std::mem::replace(&mut *estimating.0.lock().unwrap(), ctx.cancel.clone()).cancel();
    queue.converter().estimate(&request.input, &request.to, &request.options, &ctx).await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn submit(
    requests: Vec<Request>,
    queue: State<'_, Queue>,
    pending: State<'_, Pending>,
    estimating: State<'_, Estimating>,
) -> Result<Vec<u64>, ()> {
    estimating.0.lock().unwrap().cancel();
    // El candado se mantiene para que ningún trabajo termine antes de apuntarse.
    let mut pending = pending.lock().unwrap();
    Ok(requests
        .into_iter()
        .map(|request| {
            let started = Started { input: request.input.clone(), title: None, to: request.to.clone() };
            let id = queue.submit(request);
            pending.insert(id, started);
            id
        })
        .collect())
}

#[tauri::command]
async fn preview_link(url: String, whole_list: bool, downloader: State<'_, Arc<Downloader>>) -> Result<download::Preview, String> {
    downloader.preview(&url, whole_list, &JobContext::silent()).await.map_err(|e| e.to_string())
}

/// Sin carpeta indicada, guarda en Descargas.
#[tauri::command]
async fn download_links(
    requests: Vec<download::Request>,
    out_dir: Option<PathBuf>,
    app: AppHandle,
    queue: State<'_, Queue>,
    pending: State<'_, Pending>,
    downloader: State<'_, Arc<Downloader>>,
) -> Result<Vec<u64>, String> {
    let out_dir = match out_dir {
        Some(dir) => dir,
        None => app.path().download_dir().map_err(|e| e.to_string())?,
    };
    let mut pending = pending.lock().unwrap();
    Ok(requests
        .into_iter()
        .map(|request| {
            let started = Started { input: PathBuf::from(&request.url), title: Some(request.title.clone()), to: String::new() };
            let (downloader, dir) = (downloader.inner().clone(), out_dir.clone());
            let id = queue.spawn(move |ctx| async move { downloader.download(&request, &dir, &ctx).await });
            pending.insert(id, started);
            id
        })
        .collect())
}

#[tauri::command]
async fn pdf_info(source: pdf::Source) -> Result<pdf::Info, String> {
    pdf::info(&source, &JobContext::silent()).await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn pdf_thumbnails(source: pdf::Source, first: usize, count: usize) -> Result<Vec<String>, String> {
    let images = pdf::thumbnails(&source, first, count, 300, &JobContext::silent()).await.map_err(|e| e.to_string())?;
    Ok(images.iter().map(|b| data_url(b)).collect())
}

/// Sin carpeta indicada, guarda junto al primer archivo.
#[tauri::command]
async fn pdf_run(
    requests: Vec<pdf::Request>,
    out_dir: Option<PathBuf>,
    queue: State<'_, Queue>,
    pending: State<'_, Pending>,
) -> Result<Vec<u64>, ()> {
    let mut pending = pending.lock().unwrap();
    Ok(requests
        .into_iter()
        .map(|request| {
            let input = request.sources.first().map(|s| s.path.clone()).unwrap_or_default();
            let dir = out_dir.clone().or_else(|| input.parent().map(Into::into)).unwrap_or_default();
            let started = Started { input, title: None, to: request.action.label().into() };
            let converter = queue.converter().clone();
            let id = queue.spawn(move |ctx| async move { pdf::run(&converter, &request, &dir, &ctx).await });
            pending.insert(id, started);
            id
        })
        .collect())
}

/// Lee el archivo y permite que la ventana lo muestre: solo los que se abren para
/// editar, nunca una carpeta.
#[tauri::command]
async fn edit_info(path: PathBuf, app: AppHandle) -> Result<edit::Info, String> {
    let info = edit::info(&path, &JobContext::silent()).await.map_err(|e| e.to_string())?;
    app.asset_protocol_scope().allow_file(&path).map_err(|e| e.to_string())?;
    Ok(info)
}

/// Imagen o fotograma, para lo que la ventana no sabe abrir.
#[tauri::command]
async fn edit_preview(path: PathBuf, at: f64, queue: State<'_, Queue>) -> Result<String, String> {
    let converter = queue.converter().clone();
    edit::preview(&converter, &path, at, &JobContext::silent()).await.map(|b| data_url(&b)).map_err(|e| e.to_string())
}

#[tauri::command]
async fn edit_strip(path: PathBuf, count: usize) -> Result<Vec<String>, String> {
    let images = edit::strip(&path, count.clamp(1, 40), &JobContext::silent()).await.map_err(|e| e.to_string())?;
    Ok(images.iter().map(|b| data_url(b)).collect())
}

/// Sin carpeta indicada, guarda junto al original.
#[tauri::command]
async fn edit_run(
    requests: Vec<edit::Request>,
    out_dir: Option<PathBuf>,
    queue: State<'_, Queue>,
    pending: State<'_, Pending>,
) -> Result<Vec<u64>, ()> {
    let mut pending = pending.lock().unwrap();
    Ok(requests
        .into_iter()
        .map(|request| {
            let dir = out_dir.clone().or_else(|| request.path.parent().map(Into::into)).unwrap_or_default();
            let started = Started { input: request.path.clone(), title: None, to: "Editar".into() };
            let converter = queue.converter().clone();
            let id = queue.spawn(move |ctx| async move { edit::run(&converter, &request, &dir, &ctx).await });
            pending.insert(id, started);
            id
        })
        .collect())
}

/// Un solo trabajo: une los archivos en el orden recibido.
#[tauri::command]
async fn edit_join(
    requests: Vec<edit::Request>,
    out_dir: Option<PathBuf>,
    queue: State<'_, Queue>,
    pending: State<'_, Pending>,
) -> Result<u64, String> {
    let input = requests.first().map(|r| r.path.clone()).ok_or("Elige al menos dos archivos.")?;
    let mut pending = pending.lock().unwrap();
    let dir = out_dir.or_else(|| input.parent().map(Into::into)).unwrap_or_default();
    let converter = queue.converter().clone();
    let id = queue.spawn(move |ctx| async move { edit::join(&converter, &requests, &dir, &ctx).await });
    pending.insert(id, Started { input, title: None, to: "Unir vídeos o audios".into() });
    Ok(id)
}

#[tauri::command]
fn ai_status(ai: State<'_, Arc<Ai>>) -> ai::Status {
    ai.status()
}

/// No queda en el historial: es una preparación, no un resultado.
#[tauri::command]
async fn ai_download(id: String, ai: State<'_, Arc<Ai>>, queue: State<'_, Queue>) -> Result<u64, ()> {
    let ai = ai.inner().clone();
    Ok(queue.spawn(move |ctx| async move { ai.models.download(&id, &ctx).await.map(|()| vec![]) }))
}

/// Sin carpeta indicada, guarda junto al original.
#[tauri::command]
async fn ai_run(
    requests: Vec<ai::Request>,
    out_dir: Option<PathBuf>,
    ai: State<'_, Arc<Ai>>,
    queue: State<'_, Queue>,
    pending: State<'_, Pending>,
) -> Result<Vec<u64>, ()> {
    let mut pending = pending.lock().unwrap();
    Ok(requests
        .into_iter()
        .map(|request| {
            let dir = out_dir.clone().or_else(|| request.path.parent().map(Into::into)).unwrap_or_default();
            let started = Started { input: request.path.clone(), title: None, to: request.action.label().into() };
            let (ai, converter) = (ai.inner().clone(), queue.converter().clone());
            let id = queue.spawn(move |ctx| async move { ai.run(&converter, &request, &dir, &ctx).await });
            pending.insert(id, started);
            id
        })
        .collect())
}

#[tauri::command(async)]
fn ai_text(path: PathBuf) -> Result<String, String> {
    ai::read_text(&path).map_err(|e| e.to_string())
}

fn data_url(image: &[u8]) -> String {
    if image.is_empty() {
        return String::new();
    }
    let kind = if image.starts_with(b"\x89PNG") { "png" } else { "jpeg" };
    format!("data:image/{kind};base64,{}", BASE64.encode(image))
}

#[tauri::command]
fn cancel(id: u64, queue: State<'_, Queue>) {
    queue.cancel(id);
}

#[tauri::command]
async fn pick_files(app: AppHandle) -> Vec<PathBuf> {
    let (tx, rx) = oneshot::channel();
    app.dialog().file().pick_files(move |files| drop(tx.send(files)));
    let files = rx.await.ok().flatten().unwrap_or_default();
    files.into_iter().filter_map(|f| f.into_path().ok()).collect()
}

#[tauri::command]
async fn pick_folder(app: AppHandle) -> Option<PathBuf> {
    let (tx, rx) = oneshot::channel();
    app.dialog().file().pick_folder(move |folder| drop(tx.send(folder)));
    rx.await.ok().flatten()?.into_path().ok()
}

#[tauri::command(async)]
fn engines() -> Vec<packages::Status> {
    packages::status()
}

/// Devuelve un trabajo, como las descargas. No queda en el historial.
#[tauri::command]
async fn activate_engine(id: String, queue: State<'_, Queue>) -> Result<u64, ()> {
    Ok(queue.spawn(move |ctx| async move { packages::install(&id, &ctx).await.map(|()| vec![]) }))
}

#[tauri::command]
async fn remove_engine(id: String, queue: State<'_, Queue>) -> Result<(), String> {
    idle(&queue)?;
    packages::remove(&id).await.map_err(|e| e.to_string())
}

#[tauri::command]
fn remove_model(id: String, queue: State<'_, Queue>, ai: State<'_, Arc<Ai>>) -> Result<(), String> {
    idle(&queue)?;
    ai.models.remove(Some(&id)).map_err(|e| e.to_string())
}

/// Quita los motores activados, los modelos de IA o ambos.
#[tauri::command]
async fn free_space(engines: bool, models: bool, queue: State<'_, Queue>, ai: State<'_, Arc<Ai>>) -> Result<(), String> {
    idle(&queue)?;
    if engines {
        packages::remove_all().await.map_err(|e| e.to_string())?;
    }
    if models {
        ai.models.remove(None).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Un motor que se está usando no se puede quitar.
fn idle(queue: &Queue) -> Result<(), String> {
    match queue.active() {
        0 => Ok(()),
        _ => Err("Hay trabajos en marcha. Espera a que terminen o cancélalos.".into()),
    }
}

/// Abre un resultado con su programa. Solo lo que está en el historial: la ventana
/// no puede pedir que se abra cualquier cosa.
#[tauri::command]
fn open_result(path: PathBuf, history: State<'_, History>) -> Result<(), String> {
    if !history.list().iter().any(|e| e.outputs.contains(&path)) || !path.exists() {
        return Err("Ese archivo ya no está donde se guardó.".into());
    }
    tauri_plugin_opener::open_path(path, None::<&str>).map_err(|e| e.to_string())
}

/// Abre los avisos de licencia de las piezas que lleva la app.
#[tauri::command]
fn show_licenses(app: AppHandle) -> Result<(), String> {
    let file = app.path().resolve("AVISOS-DE-TERCEROS.txt", tauri::path::BaseDirectory::Resource).map_err(|e| e.to_string())?;
    tauri_plugin_opener::open_path(file, None::<&str>).map_err(|e| e.to_string())
}

#[tauri::command]
fn reveal(path: PathBuf) -> Result<(), String> {
    tauri_plugin_opener::reveal_item_in_dir(path).map_err(|e| e.to_string())
}

#[tauri::command]
fn take_opened(opened: State<'_, Opened>) -> Vec<PathBuf> {
    std::mem::take(&mut *opened.0.lock().unwrap())
}

#[tauri::command]
fn settings(store: State<'_, Store>) -> Settings {
    store.get()
}

#[tauri::command]
fn set_settings(settings: Settings, app: AppHandle, store: State<'_, Store>) -> Result<(), String> {
    app.set_theme(settings.theme.into());
    store.set(settings)
}

#[tauri::command]
fn history(history: State<'_, History>) -> Vec<Entry> {
    history.list()
}

#[tauri::command]
fn clear_history(history: State<'_, History>) {
    history.clear();
}

fn on_event(app: &AppHandle, event: Event) {
    let finished = !matches!(event.state, JobState::Running { .. });
    if finished {
        let pending = app.state::<Pending>();
        let mut pending = pending.lock().unwrap();
        if let Some(started) = pending.remove(&event.id) {
            record(app, started, &event.state);
        }
        if pending.is_empty() {
            notify_if_away(app);
        }
    }
    let _ = app.emit("job", event);
}

fn record(app: &AppHandle, started: Started, state: &JobState) {
    let (outputs, error, seconds) = match state {
        JobState::Done { outputs, seconds } => (outputs.clone(), None, Some(*seconds)),
        JobState::Failed { error } => (vec![], Some(error.clone()), None),
        _ => return,
    };
    let at = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
    app.state::<History>().add(Entry { input: started.input, title: started.title, to: started.to, outputs, error, seconds, at });
}

fn notify_if_away(app: &AppHandle) {
    let focused = app.get_webview_window("main").and_then(|w| w.is_focused().ok()).unwrap_or(false);
    if !focused && app.state::<Store>().get().notify {
        let _ = app.notification().builder().title("ConvertBOX").body("Ha terminado todo lo que estaba en marcha.").show();
    }
}

fn main() {
    #[cfg(target_os = "macos")]
    if uninstall::run_if_asked() {
        return;
    }
    let context = tauri::generate_context!();
    #[cfg(target_os = "macos")]
    uninstall::adopt_old(&context.config().identifier);
    #[cfg(target_os = "macos")]
    let temporary = uninstall::own_temporary(&context.config().identifier);
    #[cfg(not(target_os = "macos"))]
    let temporary: Option<PathBuf> = None;
    let builder = tauri::Builder::default();
    #[cfg(target_os = "macos")]
    let builder = builder.menu(menu::build);
    builder
        .manage(Opened::default())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(update::Found::default())
        .setup(|app| {
            let handle = app.handle().clone();
            locate::setup(app.path().resource_dir()?.join("motores"), app.path().app_data_dir()?);
            std::thread::spawn(packages::sweep);
            app.manage(Pending::default());
            app.manage(Estimating::default());
            let store = Store::open(app.path().app_data_dir()?.join("ajustes.json"));
            app.handle().set_theme(store.get().theme.into());
            app.manage(store);
            // En Windows, «Abrir con» pasa los archivos como argumentos.
            let args = std::env::args_os().skip(1).map(PathBuf::from).filter(|p| p.exists());
            app.state::<Opened>().0.lock().unwrap().extend(args);
            app.manage(History::open(app.path().app_data_dir()?.join("historial.json")));
            app.manage(Arc::new(Ai::new(app.path().app_data_dir()?.join("modelos"))));
            app.manage(Arc::new(Downloader::new()));
            app.manage(Queue::new(Converter::default(), move |event| on_event(&handle, event)));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            inspect, estimate, submit, cancel, pick_files, pick_folder, engines, activate_engine, remove_engine, remove_model, free_space, uninstall::uninstall_info, uninstall::uninstall, preview_link, download_links, pdf_info, pdf_thumbnails, pdf_run, edit_info, edit_preview, edit_strip, edit_run, edit_join, ai_status, ai_download, ai_run, ai_text, reveal, open_result, show_licenses, take_opened, clipboard::copied, history, clear_history, settings, set_settings, update::version, update::check_update, update::install_update
        ])
        .build(context)
        .expect("no se pudo abrir la ventana")
        .run(move |_app, _event| {
            // Nada a medias, ni en las carpetas del usuario ni en la temporal.
            if let tauri::RunEvent::Exit = _event {
                output::clean_up();
                packages::clean_up();
                if let Some(dir) = &temporary {
                    let _ = std::fs::remove_dir_all(dir);
                }
            }
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Opened { urls } = _event {
                let files = urls.iter().filter_map(|u| u.to_file_path().ok());
                _app.state::<Opened>().0.lock().unwrap().extend(files);
                let _ = _app.emit("opened", ());
            }
        });
}
