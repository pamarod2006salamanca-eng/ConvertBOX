import { useEffect, useRef, useState } from "react";
import { api, basename, bytes, clock, on, type DownloadFormat, type DownloadRequest, type Job, type Preview } from "./api";
import { Batch, useBatch } from "./Batch";
import { Choice } from "./Choice";
import { JobRow } from "./JobRow";
import { AUDIO, LIMITS, limitName, linksIn, listRequests } from "./links";
import { useSetting } from "./Settings";

interface Row {
  id: number;
  request: DownloadRequest;
  /** La calidad con el nombre que se eligió: «1440p» puede medir 1072. */
  quality: string | null;
  outDir: string | null;
}

export function Download({ enginesVersion, goToEngines, onConvert }: {
  enginesVersion: number;
  goToEngines: () => void;
  onConvert: (paths: string[]) => void;
}) {
  const [mode, setMode] = useState<"one" | "many">("one");
  const [link, setLink] = useState("");
  const [loading, setLoading] = useState(false);
  const [preview, setPreview] = useState<Preview | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [updating, setUpdating] = useState(false);
  const [missing, setMissing] = useState<string[]>([]);
  const [rows, setRows] = useState<Row[]>([]);
  const [jobs, setJobs] = useState<Record<number, Job>>({});
  const [kind, setKind] = useState<"video" | "audio">("video");
  const [audio, setAudio] = useState<DownloadFormat>("m4a");
  const [res, setRes] = useState<number | null>(1080);
  const [subtitle, setSubtitle] = useState("");
  const [chosen, setChosen] = useState<Set<number>>(new Set());
  const [outDir, setOutDir] = useSetting("downloadsDir");
  // Solo cuenta la última búsqueda, aunque una anterior responda después.
  const search = useRef(0);
  const batch = useBatch(setError);

  useEffect(() => on<{ id: number } & Job>("job", ({ id, ...job }) => setJobs((old) => ({ ...old, [id]: job as Job }))), []);
  useEffect(() => {
    void api.engines().then((all) => setMissing(all.filter((e) => ["ytdlp", "deno", "ffmpeg"].includes(e.id) && !e.path).map((e) => e.label)));
  }, [enginesVersion]);

  async function look(url: string, wholeList = false) {
    if (!url.trim()) return;
    const mine = ++search.current;
    setLoading(true);
    setError(null);
    setPreview(null);
    try {
      const found = await api.previewLink(url, wholeList);
      if (mine !== search.current) return;
      setPreview(found);
      setSubtitle("");
      if (found.kind === "list") {
        setChosen(new Set(found.entries.keys()));
        setRes((old) => (LIMITS.some(([r]) => r === old) ? old : 1080));
      }
      // La mejor calidad que se abre en cualquier sitio.
      else setRes((found.qualities.find((q) => q.compatible && q.res <= 1080) ?? found.qualities[0])?.res ?? null);
      if (found.kind === "video" && !found.qualities.length) setKind("audio");
    } catch (e) {
      if (mine === search.current) setError(String(e));
    }
    if (mine === search.current) setLoading(false);
  }

  async function update() {
    setUpdating(true);
    setError(null);
    try {
      await api.upgradeEngine("ytdlp");
      if (link) await look(link);
    } catch (e) {
      setError(String(e));
    }
    setUpdating(false);
  }

  async function start(requests: DownloadRequest[], quality: string | null, dir = outDir) {
    setError(null);
    try {
      const ids = await api.downloadLinks(requests, dir);
      setRows((old) => [...requests.map((request, n) => ({ id: ids[n], request, quality, outDir: dir })), ...old]);
      return true;
    } catch (e) {
      setError(String(e));
      return false;
    }
  }

  async function download() {
    if (!preview) return;
    const format = kind === "video" ? "mp4" : audio;
    const track = preview.kind === "video" && kind === "video" ? preview.subtitles.find((s) => s.code === subtitle) : undefined;
    const common = { format, res: kind === "video" ? res : null, subtitle: track ? { code: track.code, auto: track.auto } : null } as const;
    const requests: DownloadRequest[] =
      preview.kind === "video"
        ? [{ ...common, url: preview.url, title: preview.title, item: null, folder: null }]
        : listRequests(preview, common, chosen);
    if (await start(requests, kind === "audio" ? null : (preview.kind === "list" ? limitName(res) : quality?.label) ?? null)) {
      setPreview(null);
      setLink("");
    }
  }

  async function retry(row: Row) {
    if (await start([row.request], row.quality, row.outDir)) setRows((old) => old.filter((r) => r.id !== row.id));
  }

  const jobOf = (row: Row): Job => jobs[row.id] ?? { state: "running", progress: 0 };
  const busy = rows.filter((r) => jobOf(r).state === "running");
  const count = preview?.kind === "list" ? chosen.size : 1;
  const quality = preview?.kind === "video" ? preview.qualities.find((q) => q.res === res) : undefined;
  const outdated = error?.includes("Actualiza yt-dlp") || rows.some((r) => ((j) => j.state === "failed" && j.error.includes("Actualiza yt-dlp"))(jobOf(r)));

  const folder = (
    <label>
      Guardar en
      <button className="folder" title={outDir ?? undefined} onClick={async () => setOutDir((await api.pickFolder()) ?? outDir)}>
        {outDir ? basename(outDir) : "Descargas"}
      </button>
      {outDir && <button className="quiet" onClick={() => setOutDir(null)} aria-label="Volver a Descargas">✕</button>}
    </label>
  );

  return (
    <div className="page download">
      <header data-tauri-drag-region="deep">
        <h1>YouTube</h1>
        {busy.length > 0 && (
          <button className="quiet" onClick={() => busy.forEach((r) => void api.cancel(r.id))}>
            {busy.length > 1 ? `Cancelar las ${busy.length}` : "Cancelar"}
          </button>
        )}
        {busy.length < rows.length && (
          <button className="quiet" onClick={() => setRows(busy)}>Quitar terminadas</button>
        )}
      </header>

      <div className="tabs" data-tauri-drag-region="deep">
        <Choice
          label="Cuántos enlaces"
          value={mode}
          options={[["one", "Un enlace"], ["many", "Varios enlaces"]]}
          onChange={(next) => {
            setMode(next);
            setError(null);
          }}
        />
      </div>

      {mode === "many" && <Batch batch={batch} disabled={missing.length > 0} folder={folder} onError={setError} onStart={start} />}
      <form
        className="link-form"
        hidden={mode !== "one"}
        onSubmit={(e) => {
          e.preventDefault();
          void look(link);
        }}
      >
        <input
          type="text"
          inputMode="url"
          aria-label="Enlace del vídeo o de la lista"
          placeholder="Pega un enlace de YouTube o de otra web"
          spellCheck={false}
          autoCapitalize="off"
          autoCorrect="off"
          value={link}
          disabled={missing.length > 0}
          onChange={(e) => setLink(e.target.value)}
          onPaste={(e) => {
            const text = e.clipboardData.getData("text").trim();
            if (!text) return;
            e.preventDefault();
            if (linksIn(text).length > 1) {
              setMode("many");
              setError(null);
              batch.add(text);
              return;
            }
            setLink(text);
            void look(text);
          }}
        />
        <button className={preview ? "secondary" : "primary"} disabled={!link.trim() || loading || missing.length > 0}>
          {loading ? "Buscando…" : "Buscar"}
        </button>
      </form>

      {missing.length > 0 && (
        <p className="hint">
          Para descargar hace falta instalar {missing.join(" y ")}.{" "}
          <button className="link" onClick={goToEngines}>Ir a Motores</button>
        </p>
      )}
      {error && <p className="error" role="alert">{error}</p>}
      {outdated && (
        <p className="hint">
          <button className="link" disabled={updating} onClick={update}>{updating ? "Actualizando yt-dlp…" : "Actualizar yt-dlp"}</button>
        </p>
      )}

      {mode === "one" && preview && (
        <section className="preview" aria-label="Vista previa">
          {preview.kind === "video" ? (
            <div className="card">
              {preview.thumbnail && <img src={preview.thumbnail} alt="" referrerPolicy="no-referrer" />}
              <div>
                <h2>{preview.title}</h2>
                <p>{[preview.channel, preview.duration && clock(preview.duration)].filter(Boolean).join(", ")}</p>
                {preview.inList && <button className="link" onClick={() => look(link, true)}>Ver la lista completa</button>}
              </div>
            </div>
          ) : (
            <>
              <div className="card">
                <div>
                  <h2>{preview.title}</h2>
                  <p>
                    {[
                      preview.channel,
                      preview.truncated ? `se muestran los primeros ${preview.entries.length} vídeos` : `${preview.entries.length} vídeos`,
                      preview.hidden > 0 && `${preview.hidden} no disponibles`,
                    ].filter(Boolean).join(", ")}
                  </p>
                </div>
                <button
                  className="quiet"
                  onClick={() => setChosen(chosen.size === preview.entries.length ? new Set() : new Set(preview.entries.keys()))}
                >
                  {chosen.size === preview.entries.length ? "Quitar todos" : "Elegir todos"}
                </button>
              </div>
              <ul className="entries">
                {preview.entries.map((e, n) => (
                  <li key={n}>
                    <label>
                      <input
                        type="checkbox"
                        checked={chosen.has(n)}
                        onChange={() =>
                          setChosen((old) => {
                            const next = new Set(old);
                            if (!next.delete(n)) next.add(n);
                            return next;
                          })
                        }
                      />
                      <span>{e.title}</span>
                      <small>{e.duration ? clock(e.duration) : ""}</small>
                    </label>
                  </li>
                ))}
              </ul>
            </>
          )}

          <div className="choices">
            <div className="segmented" role="radiogroup" aria-label="Qué descargar">
              {([["video", "Vídeo"], ["audio", "Solo audio"]] as const).map(([id, label]) => (
                <button
                  key={id}
                  role="radio"
                  aria-checked={kind === id}
                  disabled={id === "video" && preview.kind === "video" && !preview.qualities.length}
                  onClick={() => setKind(id)}
                >
                  {label}
                </button>
              ))}
            </div>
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
                  {preview.kind === "video"
                    ? preview.qualities.map((q) => (
                        <option key={q.res} value={q.res}>{q.label}{q.size ? `, ${bytes(q.size)}` : ""}</option>
                      ))
                    : LIMITS.map(([r, label]) => <option key={label} value={r ?? ""}>{label}</option>)}
                </select>
              </label>
            )}
            {kind === "video" && preview.kind === "video" && preview.subtitles.length > 0 && (
              <label>
                Subtítulos
                <select value={subtitle} onChange={(e) => setSubtitle(e.target.value)}>
                  <option value="">Ninguno</option>
                  {preview.subtitles.map((s) => (
                    <option key={s.code} value={s.code}>{s.name}{s.auto ? " (automáticos)" : ""}</option>
                  ))}
                </select>
              </label>
            )}
            <button className="primary" disabled={!count} onClick={download}>
              {preview.kind === "list" ? `Descargar ${count}` : "Descargar"}
            </button>
          </div>
          {kind === "video" && quality && !quality.compatible && (
            <p className="hint">En esta calidad, el vídeo puede no abrirse con QuickTime. Con VLC o IINA, sí.</p>
          )}
        </section>
      )}

      <ul className="files downloads">
        {rows.map((row) => {
          const job = jobOf(row);
          const { request } = row;
          const file = job.state === "done" ? job.outputs[0] : undefined;
          return (
            <JobRow
              key={row.id}
              title={request.title}
              tip={request.url}
              detail={request.format === "mp4" ? ["MP4", row.quality].filter(Boolean).join(", ") : request.format.toUpperCase()}
              job={job}
              onCancel={() => void api.cancel(row.id)}
              onRetry={() => void retry(row)}
              onRemove={() => setRows((old) => old.filter((r) => r.id !== row.id))}
              onError={setError}
            >
              {file && <button className="link" onClick={() => onConvert([file])}>Convertir</button>}
            </JobRow>
          );
        })}
      </ul>

      <footer>
        {/* Con enlaces en la lista, la carpeta se elige junto al botón de descargar. */}
        {!(mode === "many" && batch.items.some((i) => !i.error)) && folder}
        <small className="terms">Descarga solo contenido propio, con licencia libre o con permiso.</small>
      </footer>
    </div>
  );
}
