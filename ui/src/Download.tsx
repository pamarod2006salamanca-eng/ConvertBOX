import { useEffect, useRef, useState } from "react";
import { api, basename, bytes, clock, on, seconds, type DownloadFormat, type DownloadRequest, type Job, type Preview } from "./api";

interface Row {
  id: number;
  request: DownloadRequest;
}

const AUDIO: [DownloadFormat, string][] = [["m4a", "M4A"], ["mp3", "MP3"], ["opus", "Opus"]];
/** En una lista no se conocen las calidades de cada vídeo: se pide un máximo. */
const LIMITS: [number | null, string][] = [[null, "La mejor"], [2160, "Hasta 4K"], [1080, "Hasta 1080p"], [720, "Hasta 720p"], [480, "Hasta 480p"]];

export function Download({ enginesVersion, goToEngines, onConvert }: {
  enginesVersion: number;
  goToEngines: () => void;
  onConvert: (paths: string[]) => void;
}) {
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
  const [outDir, setOutDir] = useState<string | null>(null);
  // Solo cuenta la última búsqueda, aunque una anterior responda después.
  const search = useRef(0);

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
      if (found.kind === "list") setChosen(new Set(found.entries.keys()));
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

  async function start(requests: DownloadRequest[]) {
    setError(null);
    try {
      const ids = await api.downloadLinks(requests, outDir);
      setRows((old) => [...requests.map((request, n) => ({ id: ids[n], request })), ...old]);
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
        : preview.entries.flatMap((e, n) => {
            // Con el número delante, la carpeta queda en el orden de la lista.
            const order = String(n + 1).padStart(String(preview.entries.length).length, "0");
            return chosen.has(n) ? [{ ...common, url: e.url, title: `${order} ${e.title}`, item: e.item, folder: preview.title }] : [];
          });
    if (await start(requests)) {
      setPreview(null);
      setLink("");
    }
  }

  async function retry(row: Row) {
    if (await start([row.request])) setRows((old) => old.filter((r) => r.id !== row.id));
  }

  const jobOf = (row: Row): Job => jobs[row.id] ?? { state: "running", progress: 0 };
  const busy = rows.filter((r) => jobOf(r).state === "running");
  const count = preview?.kind === "list" ? chosen.size : 1;
  const quality = preview?.kind === "video" ? preview.qualities.find((q) => q.res === res) : undefined;
  const outdated = error?.includes("Actualiza yt-dlp") || rows.some((r) => ((j) => j.state === "failed" && j.error.includes("Actualiza yt-dlp"))(jobOf(r)));

  return (
    <div className="page download">
      <header>
        <h1>Descargar</h1>
        {busy.length > 0 && (
          <button className="quiet" onClick={() => busy.forEach((r) => void api.cancel(r.id))}>
            {busy.length > 1 ? `Cancelar las ${busy.length}` : "Cancelar"}
          </button>
        )}
        {busy.length < rows.length && (
          <button className="quiet" onClick={() => setRows(busy)}>Quitar terminadas</button>
        )}
      </header>

      <form
        className="link-form"
        onSubmit={(e) => {
          e.preventDefault();
          void look(link);
        }}
      >
        <input
          type="text"
          inputMode="url"
          aria-label="Enlace del vídeo o de la lista"
          placeholder="Pega el enlace de un vídeo o de una lista"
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

      {preview && (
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
            <span className="spacer" />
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
          const progress = job.state === "running" ? job.progress : job.state === "done" ? 1 : 0;
          const { request } = row;
          return (
            <li key={row.id} className={job.state}>
              <div className="name">
                <span title={request.url}>{request.title}</span>
                <small>{request.format === "mp4" ? `MP4${request.res ? `, ${request.folder ? "hasta " : ""}${request.res}p` : ""}` : request.format.toUpperCase()}</small>
              </div>
              <i
                className={`arrow ${job.state === "running" && progress === 0 ? "waiting" : ""}`}
                style={{ "--p": progress } as React.CSSProperties}
                role={job.state === "running" ? "progressbar" : undefined}
                aria-valuenow={job.state === "running" ? Math.round(progress * 100) : undefined}
              />
              <div className="status" aria-live="polite">
                {job.state === "running" && (progress >= 0.99 ? "Preparando" : progress > 0 ? `${Math.round(progress * 100)} %` : "En espera")}
                {job.state === "done" && (
                  <>
                    <button className="link" onClick={() => onConvert([job.outputs[0]])}>Convertir</button>
                    <button
                      className="link"
                      onClick={() => api.reveal(job.outputs[0]).catch(() => setError(`«${basename(job.outputs[0])}» ya no está donde se guardó.`))}
                    >
                      Mostrar
                    </button>
                    {seconds(job.seconds)}
                  </>
                )}
                {job.state === "cancelled" && "Cancelada"}
                {job.state === "failed" && "Error"}
                {(job.state === "failed" || job.state === "cancelled") && <button className="link" onClick={() => retry(row)}>Reintentar</button>}
              </div>
              <button
                className="remove"
                aria-label={job.state === "running" ? `Cancelar ${request.title}` : `Quitar ${request.title}`}
                onClick={() => (job.state === "running" ? void api.cancel(row.id) : setRows((old) => old.filter((r) => r.id !== row.id)))}
              >
                ✕
              </button>
              {job.state === "failed" && <p className="reason">{job.error}</p>}
            </li>
          );
        })}
      </ul>

      <footer>
        <label>
          Guardar en
          <button className="folder" title={outDir ?? undefined} onClick={async () => setOutDir((await api.pickFolder()) ?? outDir)}>
            {outDir ? basename(outDir) : "Descargas"}
          </button>
          {outDir && <button className="quiet" onClick={() => setOutDir(null)} aria-label="Volver a Descargas">✕</button>}
        </label>
        <small className="terms">Descarga solo contenido propio, con licencia libre o con permiso.</small>
      </footer>
    </div>
  );
}
