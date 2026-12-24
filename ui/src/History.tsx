import { useEffect, useMemo, useState } from "react";
import { Next } from "./Next";
import { api, basename, on, seconds, type HistoryEntry } from "./api";

const when = new Intl.DateTimeFormat("es", { dateStyle: "medium", timeStyle: "short" });

const KINDS = [["", "Todo"], ["convert", "Conversor"], ["edit", "Editar"], ["download", "YouTube"], ["pdf", "Edición PDF"], ["ai", "IA"]] as const;
type Kind = (typeof KINDS)[number][0];
const EDIT = ["Editar", "Unir vídeos o audios"];
const AI = ["Transcribir", "Poner subtítulos", "Quitar fondo", "Sacar texto"];
const PDF = ["Unir", "Organizar", "Dividir", "Comprimir", "Poner contraseña", "Quitar contraseña", "Imágenes", "Texto", "Reconocer texto"];

/** Sección de la que salió. Las conversiones guardan solo el formato. */
const kindOf = (e: HistoryEntry): Kind =>
  e.title !== null ? "download" : EDIT.includes(e.to) ? "edit" : AI.includes(e.to) ? "ai" : PDF.includes(e.to) ? "pdf" : "convert";
/** Para buscar sin fijarse en tildes ni mayúsculas. */
const plain = (text: string) => text.normalize("NFD").replace(/\p{M}/gu, "").toLowerCase();

export function History() {
  const [query, setQuery] = useState("");
  const [kind, setKind] = useState<Kind>("");
  const [entries, setEntries] = useState<HistoryEntry[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    const load = () => void api.history().then(setEntries);
    load();
    return on<{ state: string }>("job", (job) => job.state !== "running" && load());
  }, []);

  const shown = useMemo(() => {
    const words = plain(query).split(/\s+/).filter(Boolean);
    return (entries ?? []).filter((e) => {
      if (kind && kindOf(e) !== kind) return false;
      const text = words.length ? plain([e.title ?? basename(e.input), ...e.outputs.map(basename)].join(" ")) : "";
      return words.every((w) => text.includes(w));
    });
  }, [entries, query, kind]);

  if (!entries) return null;
  const lost = (path: string) => setError(`«${basename(path)}» ya no está donde se guardó.`);
  return (
    <div className="page">
      <header data-tauri-drag-region="deep">
        <h1>Historial</h1>
        {entries.length > 0 && (
          <button className="quiet" onClick={() => api.clearHistory().then(() => setEntries([]))}>Vaciar historial</button>
        )}
      </header>
      {error && <p className="error" role="alert">{error}</p>}
      {entries.length === 0 ? (
        <p className="hint">Aquí aparecerá todo lo que hagas con tus archivos. Vaciar el historial no borra ningún archivo.</p>
      ) : (
        <>
        <div className="search">
          <input type="search" aria-label="Buscar en el historial" placeholder="Buscar por nombre" value={query} onChange={(e) => setQuery(e.target.value)} />
          <select aria-label="Sección" value={kind} onChange={(e) => setKind(e.target.value as Kind)}>
            {KINDS.map(([id, label]) => <option key={id} value={id}>{label}</option>)}
          </select>
        </div>
        {!shown.length && <p className="hint">No hay nada que coincida.</p>}
        <ul className="files history">
          {shown.map((e) => (
            <li key={`${e.at}-${e.input}`} className={e.error ? "failed" : "done"}>
              <div className="name">
                <span title={e.input}>{e.title ?? basename(e.input)}</span>
                <small>{when.format(e.at)}{e.seconds !== null && `, ${seconds(e.seconds)}`}</small>
              </div>
              <div className="result">{e.error ? "Error" : e.outputs.length > 1 ? `${e.outputs.length} archivos` : basename(e.outputs[0] ?? "")}</div>
              <div className="status">
                {e.outputs[0] && (
                  <>
                    <Next paths={e.outputs} />
                    <button className="link" onClick={() => api.openResult(e.outputs[0]).then(() => setError(null), () => lost(e.outputs[0]))}>Abrir</button>
                    <button className="link" onClick={() => api.reveal(e.outputs[0]).then(() => setError(null), () => lost(e.outputs[0]))}>Mostrar</button>
                  </>
                )}
              </div>
              {e.error && <pre>{e.error}</pre>}
            </li>
          ))}
        </ul>
        </>
      )}
    </div>
  );
}
