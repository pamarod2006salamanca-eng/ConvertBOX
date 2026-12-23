import { useEffect, useState } from "react";
import { api, basename, on, seconds, type HistoryEntry } from "./api";

const when = new Intl.DateTimeFormat("es", { dateStyle: "medium", timeStyle: "short" });

export function History() {
  const [entries, setEntries] = useState<HistoryEntry[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    const load = () => void api.history().then(setEntries);
    load();
    return on<{ state: string }>("job", (job) => job.state !== "running" && load());
  }, []);

  if (!entries) return null;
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
        <ul className="files history">
          {entries.map((e) => (
            <li key={`${e.at}-${e.input}`} className={e.error ? "failed" : "done"}>
              <div className="name">
                <span title={e.input}>{e.title ?? basename(e.input)}</span>
                <small>{when.format(e.at)}</small>
              </div>
              <div className="result">{e.error ? "Error" : e.outputs.length > 1 ? `${e.outputs.length} archivos` : basename(e.outputs[0] ?? "")}</div>
              <div className="status">
                {e.outputs[0] && (
                  <button
                    className="link"
                    onClick={() => api.reveal(e.outputs[0]).then(() => setError(null), () => setError(`«${basename(e.outputs[0])}» ya no está donde se guardó.`))}
                  >
                    Mostrar
                  </button>
                )}
                {e.seconds !== null && ` ${seconds(e.seconds)}`}
              </div>
              {e.error && <pre>{e.error}</pre>}
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}
