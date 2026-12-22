import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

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
  path: string | null;
}
export interface HistoryEntry {
  input: string;
  to: string;
  outputs: string[];
  error: string | null;
  seconds: number | null;
  at: number;
}

export const api = {
  inspect: (paths: string[]) => invoke<Inspected[]>("inspect", { paths }),
  submit: (requests: Request[]) => invoke<number[]>("submit", { requests }),
  cancel: (id: number) => invoke<void>("cancel", { id }),
  pickFiles: () => invoke<string[]>("pick_files"),
  pickFolder: () => invoke<string | null>("pick_folder"),
  engines: () => invoke<Engine[]>("engines"),
  installEngine: (id: string) => invoke<void>("install_engine", { id }),
  reveal: (path: string) => invoke<void>("reveal", { path }),
  takeOpened: () => invoke<string[]>("take_opened"),
  history: () => invoke<HistoryEntry[]>("history"),
  clearHistory: () => invoke<void>("clear_history"),
};

/** Escucha un evento y devuelve cómo dejar de hacerlo, listo para `useEffect`. */
export function on<T>(event: string, handler: (payload: T) => void): () => void {
  const stop = listen<T>(event, (e) => handler(e.payload));
  return () => void stop.then((f) => f());
}

export const basename = (path: string) => path.split(/[\\/]/).pop() ?? path;

export function bytes(n: number): string {
  const units = ["B", "KB", "MB", "GB", "TB"];
  let i = 0;
  while (n >= 1000 && i < units.length - 1) {
    n /= 1000;
    i++;
  }
  return `${n.toLocaleString("es", { maximumFractionDigits: n < 10 && i > 0 ? 1 : 0 })} ${units[i]}`;
}

export const seconds = (s: number) =>
  s < 60 ? `${s.toLocaleString("es", { maximumFractionDigits: 1 })} s` : `${Math.floor(s / 60)} min ${Math.round(s % 60)} s`;
