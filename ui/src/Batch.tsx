import { useRef, useState, type ReactNode } from "react";
import { api, clock, type DownloadFormat, type DownloadRequest, type Preview } from "./api";
import { Choice } from "./Choice";
import { AUDIO, LIMITS, limitName, linksIn, listRequests } from "./links";

/** Sin `found` ni `error`, aún se está buscando. */
export interface Item {
  id: number;
  link: string;
  found?: Preview;
  error?: string;
}

/** Cuántos enlaces se consultan a la vez. */
const AT_ONCE = 3;
let last = 0;

/** La lista de enlaces y su búsqueda. Vive en Descargas para no perderse al cambiar de modo. */
export function useBatch(onOutdated: (error: string) => void) {
  const [items, setItems] = useState<Item[]>([]);
  const queue = useRef<Item[]>([]);
  const workers = useRef(0);

  async function work() {
    for (let item; (item = queue.current.shift()); ) {
      const { id, link } = item;
      let got: Pick<Item, "found" | "error">;
      try {
        got = { found: await api.previewLink(link, false) };
      } catch (e) {
        got = { error: String(e) };
        if (String(e).includes("Pon al día el motor YouTube")) onOutdated(String(e));
      }
      setItems((old) => {
        // Dos enlaces distintos pueden llevar al mismo vídeo: basta con uno.
        if (got.found && old.some((i) => i.id !== id && i.found?.url === got.found?.url)) return old.filter((i) => i.id !== id);
        return old.map((i) => (i.id === id ? { id, link, ...got } : i));
      });
    }
    workers.current--;
  }
  function search(more: Item[]) {
    queue.current.push(...more);
    while (workers.current < AT_ONCE && queue.current.length) {
      workers.current++;
      void work();
    }
  }
  /** Devuelve cuántos enlaces había en el texto. */
  function add(text: string) {
    const links = linksIn(text);
    const fresh = links.filter((link) => !items.some((i) => i.link === link)).map((link) => ({ id: ++last, link }));
    setItems((old) => [...old, ...fresh]);
    search(fresh);
    return links.length;
  }
  function retry({ id, link }: Item) {
    setItems((old) => old.map((i) => (i.id === id ? { id, link } : i)));
    search([{ id, link }]);
  }
  function keep(wanted: (item: Item) => boolean) {
    queue.current = queue.current.filter(wanted);
    setItems((old) => old.filter(wanted));
  }
  return { items, add, retry, keep };
}

export function Batch({ batch, disabled, folder, onError, onStart }: {
  batch: ReturnType<typeof useBatch>;
  disabled: boolean;
  /** El botón para elegir la carpeta. */
  folder: ReactNode;
  onError: (error: string | null) => void;
  onStart: (requests: DownloadRequest[], quality: string | null) => Promise<boolean>;
}) {
  const { items, add, retry, keep } = batch;
  const [text, setText] = useState("");
  const [kind, setKind] = useState<"video" | "audio">("video");
  const [audio, setAudio] = useState<DownloadFormat>("m4a");
  const [res, setRes] = useState<number | null>(1080);

  const pending = items.filter((i) => !i.found && !i.error).length;
  const ready = items.flatMap((i) => i.found ?? []);
  const count = ready.reduce((sum, p) => sum + (p.kind === "list" ? p.entries.length : 1), 0);

  function submit(value: string) {
    const some = add(value) > 0;
    onError(some ? null : "Ahí no hay ningún enlace. Tienen que empezar por https:// o http://.");
    setText(some ? "" : value);
  }

  async function download() {
    const requests = ready.flatMap((p) => {
      // Lo que no tiene imagen, como una canción suelta, se guarda como audio.
      const video = kind === "video" && (p.kind === "list" || p.qualities.length > 0);
      const common = { format: video ? "mp4" : audio, res: video ? res : null, subtitle: null } as const;
      return p.kind === "list" ? listRequests(p, common) : [{ ...common, url: p.url, title: p.title, item: null, folder: null, section: null }];
    });
    // Los que han fallado se quedan a la vista.
    if (await onStart(requests, limitName(res))) keep((i) => !i.found);
  }

  return (
    <>
      <form
        className="link-form"
        onSubmit={(e) => {
          e.preventDefault();
          submit(text);
        }}
      >
        <textarea
          rows={items.length ? 1 : 2}
          aria-label="Enlaces, uno por línea"
          placeholder="Pega aquí todos los enlaces, uno por línea"
          spellCheck={false}
          autoCapitalize="off"
          autoCorrect="off"
          value={text}
          disabled={disabled}
          onChange={(e) => setText(e.target.value)}
          onPaste={(e) => {
            const pasted = e.clipboardData.getData("text");
            if (text.trim() || !linksIn(pasted).length) return;
            e.preventDefault();
            submit(pasted);
          }}
        />
        <button className={items.length ? "secondary" : "primary"} disabled={!text.trim() || disabled}>Añadir</button>
      </form>

      {items.length > 0 && (
        <section className="preview" aria-label="Enlaces para descargar">
          <div className="card">
            <h2>{items.length === 1 ? "1 enlace" : `${items.length} enlaces`}</h2>
            <span className="spacer" />
            <button className="quiet" onClick={() => keep(() => false)}>Quitar todos</button>
          </div>
          <ul className="entries links">
            {items.map((item) => (
              <li key={item.id} title={item.link}>
                <span className={item.found ? undefined : "waiting"}>{item.found?.title ?? item.link}</span>
                {item.error ? (
                  <>
                    <small className="bad" title={item.error}>{item.error}</small>
                    <button className="link" onClick={() => retry(item)}>Reintentar</button>
                  </>
                ) : (
                  <small>{!item.found ? "Buscando…" : item.found.kind === "list" ? `Lista de ${item.found.entries.length}` : item.found.duration ? clock(item.found.duration) : ""}</small>
                )}
                <button className="quiet" aria-label={`Quitar ${item.found?.title ?? item.link}`} onClick={() => keep((i) => i.id !== item.id)}>✕</button>
              </li>
            ))}
          </ul>
          {(pending > 0 || count > 0) && (
            <div className="choices">
              <Choice label="Qué descargar" value={kind} options={[["video", "Vídeo"], ["audio", "Solo audio"]]} onChange={setKind} />
              {kind === "audio" ? (
                <label>
                  Formato
                  <select value={audio} onChange={(e) => setAudio(e.target.value as DownloadFormat)}>
                    {AUDIO.map(([id, label]) => <option key={id} value={id}>{label}</option>)}
                  </select>
                </label>
              ) : (
                <label>
                  Calidad
                  <select value={res ?? ""} onChange={(e) => setRes(Number(e.target.value) || null)}>
                    {LIMITS.map(([r, label]) => <option key={label} value={r ?? ""}>{label}</option>)}
                  </select>
                </label>
              )}
              {folder}
              <button className="primary" disabled={pending > 0 || !count} onClick={download}>
                {pending ? `Buscando ${items.length - pending + 1} de ${items.length}…` : count > 1 ? `Descargar los ${count}` : "Descargar"}
              </button>
            </div>
          )}
        </section>
      )}
    </>
  );
}
