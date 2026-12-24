import type { DownloadFormat, DownloadRequest, Preview } from "./api";

export const AUDIO: [DownloadFormat, string][] = [["m4a", "M4A"], ["mp3", "MP3"], ["opus", "Opus"]];
/** Para varios vídeos no se eligen las calidades de cada uno: se pide un máximo. */
export const LIMITS: [number | null, string][] = [[null, "La mejor"], [2160, "Hasta 4K"], [1080, "Hasta 1080p"], [720, "Hasta 720p"], [480, "Hasta 480p"]];
export const limitName = (res: number | null) => LIMITS.find(([r]) => r === res)?.[1].toLowerCase() ?? null;

/** Los enlaces que haya en un texto, sin repetir y aunque vengan entre otras palabras. */
export function linksIn(text: string): string[] {
  const words = text.split(/[\s<>"]+|[,;](?=https?:)/i).map((w) => w.replace(/^[([]+|[)\],;.]+$/g, ""));
  return [...new Set(words.filter((w) => /^(https?:\/\/[^/]|([a-z0-9-]+\.)+[a-z]{2,}\/.)/i.test(w)))];
}

type Common = Pick<DownloadRequest, "format" | "res" | "subtitle">;

/** Con el número delante, la carpeta queda en el orden de la lista. */
export function listRequests(list: Extract<Preview, { kind: "list" }>, common: Common, chosen?: Set<number>): DownloadRequest[] {
  const digits = String(list.entries.length).length;
  return list.entries.flatMap((e, n) =>
    !chosen || chosen.has(n) ? [{ ...common, url: e.url, title: `${String(n + 1).padStart(digits, "0")} ${e.title}`, item: e.item, folder: list.title, section: null }] : [],
  );
}
