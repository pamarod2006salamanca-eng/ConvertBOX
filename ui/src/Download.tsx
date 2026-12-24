import { useEffect, useRef, useState } from "react";
import { api, basename, bytes, clock, on, parseStamp, type DownloadFormat, type DownloadRequest, type Job, type Preview } from "./api";
import { Batch, useBatch } from "./Batch";
import { Choice } from "./Choice";
import { JobRow } from "./JobRow";
import { AUDIO, LIMITS, limitName, linksIn, listRequests } from "./links";
import { Activate, useMotors } from "./motors";
import { useSetting } from "./Settings";

interface Row {
  id: number;
  request: DownloadRequest;
  /** La calidad con el nombre que se eligió: «1440p» puede medir 1072. */
  quality: string | null;
  outDir: string | null;
}

export function Download({ pasted }: {
  /** Enlace pegado en cualquier parte de la app. */
  pasted: { link: string } | null;
}) {
  const [mode, setMode] = useState<"one" | "many">("one");
  const [link, setLink] = useState("");
  const [loading, setLoading] = useState(false);
  const [preview, setPreview] = useState<Preview | null>(null);
  const [error, setError] = useState<string | null>(null);
  const { engines, active, activate, errors } = useMotors();
  const engine = engines.find((e) => e.id === "ytdlp");
  // Mientras se pone al día, el anterior sigue en su sitio.
  const updating = "ytdlp" in active;
  const missing = !!engine && !engine.path;
  const [rows, setRows] = useState<Row[]>([]);
  const [jobs, setJobs] = useState<Record<number, Job>>({});
  const [kind, setKind] = useState<"video" | "audio">("video");
  const [audio, setAudio] = useState<DownloadFormat>("m4a");
  const [res, setRes] = useState<number | null>(1080);
  const [subtitle, setSubtitle] = useState("");
  // «Solo un trozo»: los tiempos, tal y como se escriben.
  const [partial, setPartial] = useState(false);
  const [from, setFrom] = useState("");
  const [to, setTo] = useState("");
  const [chosen, setChosen] = useState<Set<number>>(new Set());
  const [outDir, setOutDir] = useSetting("downloadsDir");
  // Solo cuenta la última búsqueda, aunque una anterior responda después.
  const search = useRef(0);
  const batch = useBatch(setError);

  useEffect(() => on<{ id: number } & Job>("job", ({ id, ...job }) => setJobs((old) => ({ ...old, [id]: job as Job }))), []);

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
      setPartial(false);
      if (found.kind === "video") {
        setFrom("0:00");
        setTo(clock(found.duration ?? 0));
      }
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

  useEffect(() => {
    if (!pasted) return;
    setMode("one");
    setLink(pasted.link);
    if (!missing) void look(pasted.link);
  }, [pasted]);

  // Al terminar de activarse o de ponerse al día, sigue con el enlace escrito.
  const resume = useRef(false);
  useEffect(() => {
    if (updating || !resume.current) return;
    resume.current = false;
    if (errors.ytdlp) setError(errors.ytdlp);
    else if (!missing && mode === "one" && link) void look(link);
  }, [updating, missing]);
  function update() {
    resume.current = true;
    setError(null);
    activate("ytdlp");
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
    if (!preview || wrong) return;
    const format = kind === "video" ? "mp4" : audio;
    const track = preview.kind === "video" && kind === "video" && !section ? preview.subtitles.find((s) => s.code === subtitle) : undefined;
    const common = { format, res: kind === "video" ? res : null, subtitle: track ? { code: track.code, auto: track.auto } : null } as const;
    const requests: DownloadRequest[] =
      preview.kind === "video"
        ? [{ ...common, url: preview.url, title: preview.title, item: null, folder: null, section }]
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
  const duration = preview?.kind === "video" ? preview.duration : null;
  const [since, until] = [parseStamp(from), parseStamp(to)];
  // El reloj no enseña decimales: el último segundo se da por bueno.
  const section = partial && duration && since !== null && until !== null ? { start: since, end: Math.min(until, duration) } : null;
  const wrong = !partial || !duration
    ? null
    : !section
      ? "Escribe los tiempos como 1:05 o 65."
      : until! >= duration + 1
        ? `El vídeo dura ${clock(duration)}.`
        : section.end - section.start < 0.5
          ? "«Hasta» tiene que ir después de «Desde»."
          : null;
  const outdated = error?.includes("Pon al día el motor YouTube") || rows.some((r) => ((j) => j.state === "failed" && j.error.includes("Pon al día el motor YouTube"))(jobOf(r)));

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

      {mode === "many" && <Batch batch={batch} disabled={missing} folder={folder} onError={setError} onStart={start} />}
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
          disabled={missing}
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
            if (!missing) void look(text);
          }}
        />
        <button className={preview ? "secondary" : "primary"} disabled={!link.trim() || loading || missing}>
          {loading ? "Buscando…" : "Buscar"}
        </button>
      </form>

      {missing && (
        <Activate
          id="ytdlp"
          what="Los vídeos se descargan"
          then={mode === "one" && link.trim() ? " y buscar" : ""}
          onActivate={() => (resume.current = true)}
          onCancel={() => (resume.current = false)}
        />
      )}
      {error && <p className="error" role="alert">{error}</p>}
      {outdated && (
        <p className="hint">
          <button className="link" disabled={updating} onClick={update}>{updating ? "Poniéndolo al día…" : "Poner al día el motor YouTube"}</button>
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
            {kind === "video" && !partial && preview.kind === "video" && preview.subtitles.length > 0 && (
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
            {duration ? (
              <div className="section">
                <label>
                  <input type="checkbox" checked={partial} onChange={(e) => setPartial(e.target.checked)} />
                  Solo un trozo
                </label>
                {partial && ([["Desde", from, setFrom], ["Hasta", to, setTo]] as const).map(([label, value, set]) => (
                  <label key={label}>
                    {label}
                    <input type="text" spellCheck={false} value={value} onChange={(e) => set(e.target.value)} />
                  </label>
                ))}
              </div>
            ) : null}
            <button className="primary" disabled={!count || !!wrong} onClick={download}>
              {preview.kind === "list" ? `Descargar ${count}` : "Descargar"}
            </button>
          </div>
          {wrong && <p className="hint" role="status">{wrong}</p>}
          {partial && !wrong && kind === "video" && preview.kind === "video" && preview.subtitles.length > 0 && (
            <p className="hint">Un trozo se descarga sin subtítulos.</p>
          )}
          {kind === "video" && quality && !quality.compatible && (
            <p className="hint">En esta calidad, el vídeo puede no abrirse con QuickTime. Con VLC o IINA, sí.</p>
          )}
        </section>
      )}

      <ul className="files downloads">
        {rows.map((row) => {
          const job = jobOf(row);
          const { request } = row;
          return (
            <JobRow
              key={row.id}
              title={request.title}
              tip={request.url}
              detail={[
                request.format.toUpperCase(),
                request.format === "mp4" && row.quality,
                request.section && `de ${clock(request.section.start)} a ${clock(request.section.end)}`,
              ].filter(Boolean).join(", ")}
              job={job}
              onCancel={() => void api.cancel(row.id)}
              onRetry={() => void retry(row)}
              onRemove={() => setRows((old) => old.filter((r) => r.id !== row.id))}
              onError={setError}
            />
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
