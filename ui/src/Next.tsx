import { createContext, useContext } from "react";
import { basename } from "./api";

export type Place = "convert" | "edit" | "pdf" | "ai";

/** Manda archivos a otra sección y la abre. */
export const SendContext = createContext<(to: Place, paths: string[]) => void>(() => {});

const EDITABLE = /\.(mp4|m4v|mkv|mov|webm|avi|wmv|flv|mpe?g|ts|3gp|mp3|m4a|wav|flac|ogg|opus|aiff?|wma|ac3|jpe?g|png|webp|avif|heic|gif|tiff?|bmp)$/i;
const TO_PDF = /\.(pdf|jpe?g|png|webp|tiff?|docx?|odt|rtf|xlsx?|ods|pptx?|odp)$/i;
const LABELS: Record<Place, string> = { convert: "Conversor", edit: "Editar", pdf: "Edición PDF", ai: "IA" };

/** Secciones que admiten todos estos archivos. */
export function places(paths: string[]): Place[] {
  // Una carpeta, como la de un comprimido abierto, no lleva a ninguna parte.
  if (!paths.length || !paths.every((p) => basename(p).includes("."))) return [];
  const all = (kind: RegExp) => paths.every((p) => kind.test(p));
  return [
    "convert" as const,
    ...(all(EDITABLE) ? (["edit"] as const) : []),
    ...(all(TO_PDF) ? (["pdf"] as const) : []),
    ...(all(EDITABLE) ? (["ai"] as const) : []),
  ];
}

/** «Seguir con…»: lleva un resultado a otra sección sin tener que buscarlo. */
export function Next({ paths, from }: { paths: string[]; from?: Place }) {
  const send = useContext(SendContext);
  const options = places(paths).filter((p) => p !== from);
  if (!options.length) return null;
  return (
    <select className="next" aria-label={`Seguir con ${basename(paths[0])}`} value="" onChange={(e) => send(e.target.value as Place, paths)}>
      <option value="" disabled>Seguir con…</option>
      {options.map((p) => <option key={p} value={p}>{LABELS[p]}</option>)}
    </select>
  );
}
