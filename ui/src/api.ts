import { convertFileSrc, invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useEffect, useRef, useState } from "react";

export type Category = "video" | "audio" | "image" | "document" | "sheet" | "slides" | "ebook" | "data" | "archive";
export type Quality = "fast" | "best";

export interface Format {
  id: string;
  label: string;
  category: Category;
}
export interface Target extends Format {
  /** Motores que faltan para poder usarlo. */
  missing: string[];
}
export interface Inspected {
  path: string;
  name: string;
  size: number;
  format?: Format;
  targets: Target[];
}
export interface Request {
  input: string;
  to: string;
  outDir: string | null;
  options: { quality: Quality; maxSide: number | null };
}
export type Job =
  | { state: "running"; progress: number }
  | { state: "done"; outputs: string[]; seconds: number }
  | { state: "failed"; error: string }
  | { state: "cancelled" };
export interface Engine {
  id: string;
  label: string;
  purpose: string;
  /** Nulo si no está. */
  path: string | null;
  /** Va dentro de la app. */
  included: boolean;
  /** Se ha activado desde la app, y se puede quitar. */
  own: boolean;
  version: string | null;
  /** Bytes que se descargan al activarlo, y los que ocupa después. */
  download: number;
  disk: number;
}
export interface VideoQuality {
  res: number;
  label: string;
  size: number | null;
  /** Se abre con el reproductor del sistema. */
  compatible: boolean;
}
export interface Subtitle {
  code: string;
  name: string;
  auto: boolean;
}
export interface ListEntry {
  url: string;
  title: string;
  duration: number | null;
  item: number | null;
}
export type Preview =
  | {
      kind: "video";
      url: string;
      title: string;
      channel: string | null;
      duration: number | null;
      thumbnail: string | null;
      qualities: VideoQuality[];
      audioSize: number | null;
      subtitles: Subtitle[];
      inList: boolean;
    }
  | { kind: "list"; url: string; title: string; channel: string | null; entries: ListEntry[]; hidden: number; truncated: boolean };
export type DownloadFormat = "mp4" | "m4a" | "mp3" | "opus";
export interface DownloadRequest {
  url: string;
  title: string;
  item: number | null;
  format: DownloadFormat;
  res: number | null;
  subtitle: { code: string; auto: boolean } | null;
  folder: string | null;
  /** Solo este trozo, en segundos. Sin él, el vídeo entero. */
  section: { start: number; end: number } | null;
}
export interface PdfSource {
  path: string;
  password: string | null;
}
export interface PdfInfo {
  /** `locked` no se abre sin contraseña; `readonly` se lee, pero no se puede cambiar. */
  access: "full" | "readonly" | "locked";
  pages: number;
  encrypted: boolean;
  signed: boolean;
  form: boolean;
}
export type PdfAction =
  | { tool: "merge" | "unlock" | "text" }
  | { tool: "organize"; pages: { page: number; turn: number }[] }
  | { tool: "split"; by: { every: number } | { ranges: string } }
  | { tool: "compress"; level: "screen" | "balanced" | "print" }
  | { tool: "protect"; new_password: string }
  | { tool: "images"; format: "jpg" | "png"; dpi: number }
  | { tool: "ocr"; languages: string };
export interface PdfRequest {
  sources: PdfSource[];
  action: PdfAction;
}
export interface MediaInfo {
  kind: "video" | "audio" | "image";
  width: number;
  height: number;
  duration: number | null;
  sound: boolean;
  /** Un GIF o WebP con movimiento. */
  animated: boolean;
}
/** Fracciones del ancho y del alto, ya girados. */
export interface Crop {
  x: number;
  y: number;
  w: number;
  h: number;
}
/** Se aplican en este orden: giro, espejo, encuadre y tamaño. */
export interface Edits {
  start: number | null;
  end: number | null;
  lossless: boolean;
  turn: number;
  mirror: boolean;
  crop: Crop | null;
  maxSide: number | null;
  sound: "keep" | "level" | "mute";
  /** 1 es la original; 2, el doble de rápido. */
  speed: number;
  maxBytes: number | null;
  gif: number | null;
  clean: boolean;
  quality: Quality;
}
export interface EditRequest {
  path: string;
  edits: Edits;
}
export type AiAction =
  | { tool: "transcribe"; language: string; formats: ("txt" | "srt" | "vtt")[] }
  /** Sin `file`, los subtítulos salen de transcribir la voz. */
  | { tool: "subtitle"; language: string; burn: boolean; file: string | null }
  /** Lee el texto de una imagen. */
  | { tool: "text" }
  | { tool: "background"; mode: "fast" | "best"; format: "png" | "webp" | "jpg"; backdrop: Backdrop };
/** Lo que se pone detrás. El color es «#rrggbb». */
export type Backdrop = { kind: "none" } | { kind: "blur" } | { kind: "color"; color: string } | { kind: "image"; path: string };
export interface AiRequest {
  path: string;
  action: AiAction;
}
export interface AiStatus {
  models: { id: string; label: string; bytes: number; ready: boolean }[];
  /** Este sistema tiene el modo rápido para quitar el fondo. */
  fast: boolean;
}
export interface HistoryEntry {
  input: string;
  title: string | null;
  to: string;
  outputs: string[];
  error: string | null;
  seconds: number | null;
  at: number;
}

export interface AppSettings {
  outDir: string | null;
  downloadsDir: string | null;
  quality: Quality;
  theme: "system" | "light" | "dark";
  notify: boolean;
  /** Buscar una versión nueva al abrir. */
  updates: boolean;
}

export const api = {
  inspect: (paths: string[]) => invoke<Inspected[]>("inspect", { paths }),
  /** Bytes que ocupará, o nada si no se puede saber sin convertirlo. */
  estimate: (request: Request) => invoke<number | null>("estimate", { request }),
  submit: (requests: Request[]) => invoke<number[]>("submit", { requests }),
  cancel: (id: number) => invoke<void>("cancel", { id }),
  pickFiles: () => invoke<string[]>("pick_files"),
  pickFolder: () => invoke<string | null>("pick_folder"),
  engines: () => invoke<Engine[]>("engines"),
  /** Devuelve un trabajo, que avisa de su avance como los demás. */
  activateEngine: (id: string) => invoke<number>("activate_engine", { id }),
  removeEngine: (id: string) => invoke<void>("remove_engine", { id }),
  removeModel: (id: string) => invoke<void>("remove_model", { id }),
  freeSpace: (engines: boolean, models: boolean) => invoke<void>("free_space", { engines, models }),
  uninstallInfo: () => invoke<{ bytes: number; app: string }>("uninstall_info"),
  /** Cierra la app y la borra, con todo lo que ha guardado. */
  uninstall: () => invoke<void>("uninstall"),
  previewLink: (url: string, wholeList: boolean) => invoke<Preview>("preview_link", { url, wholeList }),
  downloadLinks: (requests: DownloadRequest[], outDir: string | null) => invoke<number[]>("download_links", { requests, outDir }),
  pdfInfo: (source: PdfSource) => invoke<PdfInfo>("pdf_info", { source }),
  pdfThumbnails: (source: PdfSource, first: number, count: number) => invoke<string[]>("pdf_thumbnails", { source, first, count }),
  pdfRun: (requests: PdfRequest[], outDir: string | null) => invoke<number[]>("pdf_run", { requests, outDir }),
  editInfo: (path: string) => invoke<MediaInfo>("edit_info", { path }),
  editPreview: (path: string, at: number) => invoke<string>("edit_preview", { path, at }),
  editStrip: (path: string, count: number) => invoke<string[]>("edit_strip", { path, count }),
  editRun: (requests: EditRequest[], outDir: string | null) => invoke<number[]>("edit_run", { requests, outDir }),
  /** Une los archivos en ese orden, con los cambios de cada uno ya aplicados. */
  editJoin: (requests: EditRequest[], outDir: string | null) => invoke<number>("edit_join", { requests, outDir }),
  aiStatus: () => invoke<AiStatus>("ai_status"),
  /** Devuelve un trabajo, que avisa de su avance como los demás. */
  aiDownload: (id: string) => invoke<number>("ai_download", { id }),
  aiRun: (requests: AiRequest[], outDir: string | null) => invoke<number[]>("ai_run", { requests, outDir }),
  aiText: (path: string) => invoke<string>("ai_text", { path }),
  /** Dirección para enseñar un archivo que `editInfo` ya ha leído. */
  fileUrl: (path: string) => convertFileSrc(path),
  reveal: (path: string) => invoke<void>("reveal", { path }),
  showLicenses: () => invoke<void>("show_licenses"),
  /** Lo que hay en el portapapeles. Solo se pide al pulsar ⌘V. */
  copied: () => invoke<{ files: string[]; text: string | null }>("copied"),
  /** Abre un resultado del historial con su programa. */
  openResult: (path: string) => invoke<void>("open_result", { path }),
  takeOpened: () => invoke<string[]>("take_opened"),
  history: () => invoke<HistoryEntry[]>("history"),
  clearHistory: () => invoke<void>("clear_history"),
  settings: () => invoke<AppSettings>("settings"),
  version: () => invoke<string>("version"),
  checkUpdate: () => invoke<{ version: string; notes: string | null } | null>("check_update"),
  /** Si sale bien, la app se cierra y se abre de nuevo. */
  installUpdate: () => invoke<void>("install_update"),
  setSettings: (settings: AppSettings) => invoke<void>("set_settings", { settings }),
};

/** Escucha un evento y devuelve cómo dejar de hacerlo, listo para `useEffect`. */
export function on<T>(event: string, handler: (payload: T) => void): () => void {
  const stop = listen<T>(event, (e) => handler(e.payload));
  return () => void stop.then((f) => f());
}

/** Recibe los archivos que se sueltan en la ventana. Dice si hay algo encima. */
export function useDrop(active: boolean, onFiles: (paths: string[]) => void): boolean {
  const [over, setOver] = useState(false);
  const latest = useRef(onFiles);
  latest.current = onFiles;
  useEffect(() => {
    if (!active) return;
    const stops = [
      on("tauri://drag-enter", () => setOver(true)),
      on("tauri://drag-leave", () => setOver(false)),
      on<{ paths: string[] }>("tauri://drag-drop", ({ paths }) => {
        setOver(false);
        latest.current(paths);
      }),
    ];
    return () => stops.forEach((stop) => stop());
  }, [active]);
  return over;
}

export const basename = (path: string) => path.split(/[\\/]/).pop() ?? path;

export function bytes(n: number): string {
  const units = ["B", "KB", "MB", "GB", "TB"];
  let i = 0;
  while (n >= 1000 && i < units.length - 1) {
    n /= 1000;
    i++;
  }
  return `${n.toLocaleString("es", { maximumFractionDigits: n < 10 && i > 0 ? 1 : 0 })}\u00a0${units[i]}`;
}

/** Duración como 2:26 o 1:02:26. */
export function clock(s: number): string {
  const parts = [Math.floor(s / 3600), Math.floor(s / 60) % 60, Math.floor(s) % 60];
  if (!parts[0]) parts.shift();
  return parts.map((p, i) => (i ? String(p).padStart(2, "0") : p)).join(":");
}

/** Punto exacto de un vídeo: 0:03,20. */
export function stamp(s: number): string {
  const hundredths = Math.round(s * 100);
  return `${clock(Math.floor(hundredths / 100))},${String(hundredths % 100).padStart(2, "0")}`;
}

/** Lee «3», «0:03,20» o «1:02:03.5». */
export function parseStamp(text: string): number | null {
  const parts = text.trim().replace(",", ".").split(":");
  if (parts.length > 3 || !parts.every((p) => /^\d+(\.\d*)?$/.test(p.trim()))) return null;
  return parts.reduce((total, p) => total * 60 + Number(p), 0);
}

export const seconds = (s: number) =>
  s < 0.05 ? "< 0,1 s" : s < 60 ? `${s.toLocaleString("es", { maximumFractionDigits: 1 })} s` : `${Math.floor(s / 60)} min ${Math.round(s % 60)} s`;
