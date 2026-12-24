import { useEffect, useRef, useState } from "react";
import { api, basename, bytes, on, useDrop, type AiAction, type AiRequest, type AiStatus, type Backdrop, type Category, type Job } from "./api";
import { Choice } from "./Choice";
import { JobRow } from "./JobRow";
import { useSetting } from "./Settings";

interface Item {
  path: string;
  name: string;
  size: number;
  category: Category;
}
interface Row {
  id: number;
  title: string;
  detail: string;
  request: AiRequest;
}
type Tool = AiAction["tool"];
type Result = { title: string; path: string } & ({ text: string } | { image: string });

const TOOLS = [["transcribe", "Transcribir"], ["subtitle", "Poner subtítulos"], ["text", "Sacar texto"], ["background", "Quitar fondo"]] as const;
const ACCEPTS: Record<Tool, { kinds: Category[]; what: string; idle: string }> = {
  transcribe: { kinds: ["video", "audio"], what: "Añade un vídeo o un audio.", idle: "no tiene voz" },
  subtitle: { kinds: ["video"], what: "Añade un vídeo.", idle: "solo vídeos" },
  text: { kinds: ["image"], what: "Añade una foto con texto.", idle: "solo imágenes" },
  background: { kinds: ["image"], what: "Añade una imagen.", idle: "solo imágenes" },
};
const LANGUAGES = [
  ["auto", "Detectar"], ["es", "Español"], ["en", "Inglés"], ["ca", "Catalán"], ["gl", "Gallego"], ["eu", "Euskera"], ["fr", "Francés"],
  ["pt", "Portugués"], ["it", "Italiano"], ["de", "Alemán"], ["nl", "Neerlandés"], ["pl", "Polaco"], ["ro", "Rumano"], ["uk", "Ucraniano"],
  ["ru", "Ruso"], ["ar", "Árabe"], ["zh", "Chino"], ["ja", "Japonés"], ["ko", "Coreano"],
] as const;
const FORMATS = [["txt", "Texto"], ["srt", "SRT"], ["vtt", "VTT"]] as const;
type TextFormat = (typeof FORMATS)[number][0];
const BACKDROPS = [["none", "Transparente"], ["white", "Blanco"], ["color", "Color"], ["blur", "Desenfocado"], ["image", "Otra foto"]] as const;
type Behind = (typeof BACKDROPS)[number][0];

const isSubtitle = (path: string) => /\.(srt|vtt|ass)$/i.test(path);

export function Ai({ active, incoming, enginesVersion, goToEngines }: { active: boolean; incoming: string[]; enginesVersion: number; goToEngines: () => void }) {
  const [items, setItems] = useState<Item[]>([]);
  const [tool, setTool] = useState<Tool>("transcribe");
  const [rows, setRows] = useState<Row[]>([]);
  const [jobs, setJobs] = useState<Record<number, Job>>({});
  const [outDir, setOutDir] = useSetting("outDir");
  const [error, setError] = useState<string | null>(null);
  const [absent, setAbsent] = useState<{ id: string; label: string }[]>([]);
  const [status, setStatus] = useState<AiStatus | null>(null);
  /** Trabajo que descarga cada modelo. */
  const [fetching, setFetching] = useState<Record<string, number>>({});
  const [result, setResult] = useState<Result | null>(null);
  /** El único trabajo que se acaba de pedir: al terminar se enseña solo. */
  const waiting = useRef<number | null>(null);

  const [language, setLanguage] = useState<string>("auto");
  const [formats, setFormats] = useState<TextFormat[]>(["txt", "srt"]);
  const [burn, setBurn] = useState(false);
  const [subtitles, setSubtitles] = useState<string | null>(null);
  const [mode, setMode] = useState<"fast" | "best">("best");
  const [cutout, setCutout] = useState<"png" | "webp">("png");
  const [opaque, setOpaque] = useState<"jpg" | "png">("jpg");
  const [behind, setBehind] = useState<Behind>("none");
  const [color, setColor] = useState("#3b82f6");
  const [photo, setPhoto] = useState<string | null>(null);

  const dragging = useDrop(active, (paths) => void add(paths));
  useEffect(() => void add(incoming), [incoming]);
  useEffect(() => on<{ id: number } & Job>("job", ({ id, ...job }) => setJobs((old) => ({ ...old, [id]: job as Job }))), []);
  useEffect(() => void api.engines().then((all) => setAbsent(all.filter((e) => !e.path))), [enginesVersion]);
  useEffect(() => void api.aiStatus().then(setStatus, (e) => setError(String(e))), []);

  // Un modelo recién descargado ya se puede usar.
  useEffect(() => {
    for (const [model, id] of Object.entries(fetching)) {
      const job = jobs[id];
      if (!job || job.state === "running") continue;
      setFetching(({ [model]: _, ...rest }) => rest);
      if (job.state === "failed") setError(job.error);
      void api.aiStatus().then(setStatus);
    }
  }, [jobs, fetching]);

  useEffect(() => {
    const row = rows.find((r) => r.id === waiting.current);
    const job = row && jobs[row.id];
    if (!row || !job || job.state === "running") return;
    waiting.current = null;
    if (job.state === "done" && row.request.action.tool !== "subtitle") void show(row, job.outputs);
  }, [jobs, rows]);

  async function add(paths: string[]) {
    if (!paths.length) return;
    setError(null);
    const subs = paths.find(isSubtitle);
    if (subs) {
      setSubtitles(subs);
      setTool("subtitle");
    }
    const rest = paths.filter((p) => !isSubtitle(p));
    if (!rest.length) return;
    try {
      const files = await api.inspect(rest);
      const usable = files.filter((f) => f.format && ["video", "audio", "image"].includes(f.format.category));
      const useless = files.filter((f) => !usable.includes(f));
      if (useless.length) setError(`Solo valen vídeos, audios e imágenes: ${useless.map((f) => f.name).join(", ")}`);
      const fresh = usable.map((f): Item => ({ path: f.path, name: f.name, size: f.size, category: f.format!.category }));
      if (!fresh.length) return;
      // Si nada sirve para la herramienta elegida, se pasa a la que sí.
      if (!fresh.some((f) => ACCEPTS[tool].kinds.includes(f.category)) && !subs) setTool(fresh[0].category === "image" ? "background" : "transcribe");
      setItems((old) => [...old, ...fresh.filter((f) => !old.some((o) => o.path === f.path))]);
      setResult(null);
    } catch (e) {
      setError(String(e));
    }
  }

  const ready = items.filter((i) => ACCEPTS[tool].kinds.includes(i.category));
  const fast = mode === "fast" && !!status?.fast;
  const listens = tool === "transcribe" || (tool === "subtitle" && !subtitles);
  const needed = [...(tool === "background" || tool === "text" ? [] : ["ffmpeg"]), ...(listens ? ["whisper"] : [])];
  const missing = absent.filter((e) => needed.includes(e.id));
  const model = status?.models.find((m) => m.id === (listens ? "voz" : tool === "background" && !fast ? "fondo" : ""));
  const lacking = model && !model.ready ? model : null;
  const download = lacking ? fetching[lacking.id] : undefined;
  const downloading = download === undefined ? undefined : (jobs[download] ?? { state: "running", progress: 0 });

  function action(): AiAction {
    switch (tool) {
      case "transcribe": return { tool, language, formats };
      case "subtitle": return { tool, language, burn, file: subtitles };
      case "text": return { tool };
      case "background": return { tool, mode: fast ? "fast" : "best", format: behind === "none" ? cutout : opaque, backdrop: backdrop() };
    }
  }

  function backdrop(): Backdrop {
    switch (behind) {
      case "white": return { kind: "color", color: "#ffffff" };
      case "color": return { kind: "color", color };
      case "image": return photo ? { kind: "image", path: photo } : { kind: "none" };
      default: return { kind: behind };
    }
  }

  async function pickPhoto() {
    const picked = await api.pickFiles();
    if (!picked.length) return;
    try {
      const file = (await api.inspect(picked)).find((f) => f.format?.category === "image");
      if (file) setPhoto(file.path);
      else setError("El fondo tiene que ser una imagen.");
    } catch (e) {
      setError(String(e));
    }
  }

  async function start(list: Omit<Row, "id">[]) {
    setError(null);
    try {
      const ids = await api.aiRun(list.map((r) => r.request), outDir);
      waiting.current = ids.length === 1 ? ids[0] : null;
      setRows((old) => [...list.map((r, n) => ({ ...r, id: ids[n] })), ...old]);
      return true;
    } catch (e) {
      setError(String(e));
      return false;
    }
  }

  async function go() {
    const detail = TOOLS.find(([id]) => id === tool)![1];
    setResult(null);
    if (await start(ready.map((i) => ({ title: i.name, detail, request: { path: i.path, action: action() } })))) {
      setItems((old) => old.filter((i) => !ready.includes(i)));
    }
  }

  async function show(row: Row, outputs: string[]) {
    const path = outputs.find((o) => o.endsWith(".txt")) ?? outputs[0];
    try {
      if (row.request.action.tool === "background") {
        await api.editInfo(path);
        setResult({ title: basename(path), path, image: api.fileUrl(path) });
      } else {
        setResult({ title: basename(path), path, text: await api.aiText(path) });
      }
    } catch {
      setError(`«${basename(path)}» ya no está donde se guardó.`);
    }
  }

  const jobOf = (r: Row): Job => jobs[r.id] ?? { state: "running", progress: 0 };
  const busy = rows.filter((r) => jobOf(r).state === "running");
  const many = ready.length > 1 ? ` ${ready.length} archivos` : "";
  const enough = ready.length > 0 && (tool !== "transcribe" || formats.length > 0) && (tool !== "background" || behind !== "image" || !!photo);
  const toggle = (f: TextFormat) => setFormats((old) => (old.includes(f) ? old.filter((o) => o !== f) : [...old, f]));

  if (!items.length && !rows.length && !subtitles) {
    return (
      <button className={`empty ${dragging ? "over" : ""}`} onClick={async () => add(await api.pickFiles())}>
        <strong>{dragging ? "Suéltalos aquí" : "Arrastra un vídeo, un audio o una foto"}</strong>
        <span>o haz clic para elegirlos</span>
        <small>Transcribir, poner subtítulos, sacar el texto de una foto y quitar el fondo. Todo se hace en tu equipo, sin enviar nada.</small>
      </button>
    );
  }

  return (
    <div className={`convert ai ${dragging ? "over" : ""}`}>
      <header data-tauri-drag-region="deep">
        <h1>IA</h1>
        {busy.length > 0 && (
          <button className="quiet" onClick={() => busy.forEach((r) => void api.cancel(r.id))}>
            {busy.length > 1 ? `Cancelar los ${busy.length}` : "Cancelar"}
          </button>
        )}
        {items.length > 0 && <button className="quiet" onClick={() => setItems([])}>Quitar archivos</button>}
        <button className="quiet" onClick={async () => add(await api.pickFiles())}>Añadir archivos</button>
      </header>

      <div className="tabs"><Choice label="Herramienta" value={tool} onChange={setTool} options={TOOLS} /></div>

      {rows.length > 0 && (
        <ul className="files downloads results">
          {rows.map((r) => {
            const job = jobOf(r);
            return (
              <JobRow
                key={r.id}
                from="ai"
                title={r.title}
                tip={r.request.path}
                detail={r.detail}
                job={job}
                onCancel={() => void api.cancel(r.id)}
                onRetry={async () => {
                  const { id: _, ...again } = r;
                  if (await start([again])) setRows((old) => old.filter((o) => o.id !== r.id));
                }}
                onRemove={() => setRows((old) => old.filter((o) => o.id !== r.id))}
                onError={setError}
              >
                {job.state === "done" && r.request.action.tool !== "subtitle" && (
                  <button className="link" onClick={() => void show(r, job.outputs)}>Ver</button>
                )}
              </JobRow>
            );
          })}
        </ul>
      )}

      {error && <p className="error" role="alert">{error}</p>}
      {missing.length > 0 && (
        <p className="hint">
          Para esto hace falta instalar {missing.map((e) => e.label).join(" y ")}.{" "}
          <button className="link" onClick={goToEngines}>Ir a Motores</button>
        </p>
      )}
      {lacking && (
        <div className="notice">
          <p>
            {downloading?.state === "running"
              ? `Descargando el modelo ${lacking.label}: ${Math.round(downloading.progress * 100)} % de ${bytes(lacking.bytes)}`
              : `La primera vez hay que descargar el modelo ${lacking.label}: ${bytes(lacking.bytes)}. Después funciona sin Internet.`}
          </p>
          {download !== undefined ? (
            <button className="secondary" onClick={() => void api.cancel(download)}>Cancelar</button>
          ) : (
            <button
              className="primary"
              onClick={async () => {
                setError(null);
                const id = await api.aiDownload(lacking.id);
                setFetching((old) => ({ ...old, [lacking.id]: id }));
              }}
            >
              Descargar
            </button>
          )}
          {downloading?.state === "running" && <progress value={downloading.progress} aria-label="Descarga del modelo" />}
        </div>
      )}

      {result ? (
        <section className="result-view" aria-label={result.title}>
          <div className="toolbar">
            <span>{result.title}</span>
            {"text" in result && (
              <button className="quiet" onClick={() => navigator.clipboard.writeText(result.text).catch(() => setError("No se ha podido copiar."))}>Copiar</button>
            )}
            <button className="quiet" onClick={() => setResult(null)}>Cerrar</button>
          </div>
          {"text" in result ? <pre tabIndex={0}>{result.text}</pre> : <div className="cutout"><img src={result.image} alt="Resultado" /></div>}
        </section>
      ) : (
        <ul className="files docs">
          {items.map((i) => {
            const works = ready.includes(i);
            return (
              <li key={i.path} className={works ? undefined : "idle"}>
                <div className="name">
                  <span title={i.path}>{i.name}</span>
                  <small>{[bytes(i.size), !works && ACCEPTS[tool].idle].filter(Boolean).join(", ")}</small>
                </div>
                <button className="remove" aria-label={`Quitar ${i.name}`} onClick={() => setItems((old) => old.filter((o) => o.path !== i.path))}>✕</button>
              </li>
            );
          })}
          {!ready.length && !busy.length && <li className="ask">{ACCEPTS[tool].what}</li>}
        </ul>
      )}
      {listens && !result && ready.length > 0 && (
        <p className="hint">Conviene repasar el texto: puede fallar con ruido, música o varias voces a la vez, y no dice quién habla.</p>
      )}

      <footer>
        {tool === "subtitle" && (
          <>
            <label>
              Subtítulos
              <button
                className="folder"
                title={subtitles ?? undefined}
                onClick={async () => {
                  const picked = await api.pickFiles();
                  const file = picked.find(isSubtitle);
                  if (file) setSubtitles(file);
                  else if (picked.length) setError("Los subtítulos tienen que ser un archivo SRT, VTT o ASS.");
                }}
              >
                {subtitles ? basename(subtitles) : "Transcribir la voz"}
              </button>
              {subtitles && <button className="quiet" onClick={() => setSubtitles(null)} aria-label="Volver a transcribir la voz">✕</button>}
            </label>
            <Choice label="Cómo se ponen" value={burn ? "burn" : "track"} onChange={(v) => setBurn(v === "burn")} options={[["track", "Se pueden quitar"], ["burn", "Fijos en la imagen"]]} />
          </>
        )}
        {listens && (
          <label>
            Idioma
            <select value={language} onChange={(e) => setLanguage(e.target.value)}>
              {LANGUAGES.map(([id, label]) => <option key={id} value={id}>{label}</option>)}
            </select>
          </label>
        )}
        {tool === "transcribe" && (
          <div className="segmented" role="group" aria-label="Formatos de texto">
            {FORMATS.map(([id, label]) => (
              <button key={id} role="checkbox" aria-checked={formats.includes(id)} onClick={() => toggle(id)}>{label}</button>
            ))}
          </div>
        )}
        {tool === "background" && (
          <>
            {status?.fast && (
              <Choice label="Calidad" value={mode} onChange={setMode} options={[["fast", "Rápido"], ["best", "Máxima calidad"]]} />
            )}
            <label>
              Fondo
              <select value={behind} onChange={(e) => setBehind(e.target.value as Behind)}>
                {BACKDROPS.map(([id, label]) => <option key={id} value={id}>{label}</option>)}
              </select>
              {behind === "color" && <input type="color" aria-label="Color del fondo" value={color} onChange={(e) => setColor(e.target.value)} />}
              {behind === "image" && (
                <button className="folder" title={photo ?? undefined} onClick={pickPhoto}>{photo ? basename(photo) : "Elegir foto"}</button>
              )}
            </label>
            {behind === "none"
              ? <Choice label="Formato" value={cutout} onChange={setCutout} options={[["png", "PNG"], ["webp", "WebP"]]} />
              : <Choice label="Formato" value={opaque} onChange={setOpaque} options={[["jpg", "JPG"], ["png", "PNG"]]} />}
          </>
        )}
        <label>
          Guardar en
          <button className="folder" title={outDir ?? undefined} onClick={async () => setOutDir((await api.pickFolder()) ?? outDir)}>
            {outDir ? basename(outDir) : "La misma carpeta"}
          </button>
          {outDir && <button className="quiet" onClick={() => setOutDir(null)} aria-label="Volver a la misma carpeta">✕</button>}
        </label>
        <span className="spacer" />
        <button className="primary" disabled={!enough || !status || !!lacking || missing.length > 0} onClick={go}>
          {TOOLS.find(([id]) => id === tool)![1]}{many}
        </button>
      </footer>
    </div>
  );
}
