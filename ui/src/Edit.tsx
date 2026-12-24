import { useEffect, useRef, useState } from "react";
import { api, basename, bytes, on, stamp, useDrop, type EditRequest, type Edits, type Job, type MediaInfo } from "./api";
import { Choice } from "./Choice";
import { JobRow } from "./JobRow";
import { Stage } from "./Stage";
import { Timeline } from "./Timeline";
import { NONE, centered, changes, effective, finalSize, mirrored, turned, turnedSize } from "./edits";
import { useSetting } from "./Settings";

interface Clip {
  path: string;
  name: string;
  size: number;
  format: string;
  info: MediaInfo | null;
  error: string | null;
  edits: Edits;
  /** Cambios que ya se han guardado: no se repiten hasta que haya otros. */
  saved: Edits | null;
  /** Proporción elegida para el encuadre: `free` o ancho/alto. */
  shape: string;
}
interface Row {
  id: number;
  title: string;
  detail: string;
  request: EditRequest;
  /** Todos los que se unen, en orden. */
  join?: EditRequest[];
}

const SHAPES = [["", "Completo"], ["free", "Libre"], ["1", "Cuadrado"], ["1.7778", "16:9"], ["0.5625", "9:16"], ["1.3333", "4:3"], ["0.75", "3:4"], ["0.8", "4:5"]] as const;
/** Al girar, un encuadre de 16:9 pasa a ser de 9:16. */
const sideways = (shape: string) =>
  Number(shape) ? (SHAPES.find(([s]) => Math.abs(Number(s) * Number(shape) - 1) < 0.01)?.[0] ?? "free") : shape;
const SPEEDS = [[0.5, "0,5× (lento)"], [0.75, "0,75×"], [1, "Normal"], [1.25, "1,25×"], [1.5, "1,5×"], [2, "2×"], [3, "3×"], [4, "4×"]] as const;
const SIDES = {
  video: [[3840, "4K"], [1920, "1080p"], [1280, "720p"], [854, "480p"], [640, "360p"]],
  image: [[4096, "4096 px"], [2048, "2048 px"], [1280, "1280 px"], [640, "640 px"]],
  gif: [[800, "800 px"], [640, "640 px"], [480, "480 px"], [320, "320 px"]],
} as const;

export function Edit({ active, incoming, enginesVersion, goToEngines }: { active: boolean; incoming: string[]; enginesVersion: number; goToEngines: () => void }) {
  const [clips, setClips] = useState<Clip[]>([]);
  const [current, setCurrent] = useState<string | null>(null);
  const [rows, setRows] = useState<Row[]>([]);
  const [jobs, setJobs] = useState<Record<number, Job>>({});
  const [outDir, setOutDir] = useSetting("outDir");
  const [error, setError] = useState<string | null>(null);
  const [missing, setMissing] = useState<{ id: string; label: string }[]>([]);

  const [at, setAt] = useState(0);
  const [playable, setPlayable] = useState(false);
  const [playing, setPlaying] = useState(false);
  const player = useRef<HTMLVideoElement>(null);

  const dragging = useDrop(active, (paths) => void add(paths));
  useEffect(() => void add(incoming), [incoming]);
  useEffect(() => on<{ id: number } & Job>("job", ({ id, ...job }) => setJobs((old) => ({ ...old, [id]: job as Job }))), []);
  useEffect(
    () => void api.engines().then((all) => setMissing(all.filter((e) => !e.path && (e.id === "ffmpeg" || e.id === "imagemagick")))),
    [enginesVersion],
  );

  const clip = clips.find((c) => c.path === current) ?? clips[0];
  const info = clip?.info ?? null;
  const update = (path: string, change: Partial<Clip>) => setClips((old) => old.map((c) => (c.path === path ? { ...c, ...change } : c)));
  const edit = (change: Partial<Edits>) =>
    setClips((old) => old.map((c) => (c.path === clip.path ? { ...c, edits: { ...c.edits, ...change } } : c)));

  async function add(paths: string[]) {
    if (!paths.length) return;
    setError(null);
    try {
      const files = await api.inspect(paths);
      const usable = files.filter((f) => f.format && ["video", "audio", "image"].includes(f.format.category));
      const useless = files.filter((f) => !usable.includes(f));
      if (useless.length) setError(`Solo se editan vídeos, audios e imágenes: ${useless.map((f) => f.name).join(", ")}`);
      const known = new Set(clips.map((c) => c.path));
      const fresh = usable.filter((f) => !known.has(f.path)).map((f): Clip => ({
        path: f.path, name: f.name, size: f.size, format: f.format!.id, info: null, error: null, edits: NONE, saved: null, shape: "",
      }));
      setClips((old) => [...old, ...fresh.filter((f) => !old.some((c) => c.path === f.path))]);
      if (fresh.length) setCurrent(fresh[0].path);
      // De uno en uno: leer cientos a la vez saturaría el equipo.
      for (const { path } of fresh) {
        await api.editInfo(path).then((info) => update(path, { info }), (e) => update(path, { error: String(e) }));
      }
    } catch (e) {
      setError(String(e));
    }
  }

  // Otro archivo: el reproductor empieza de nuevo.
  useEffect(() => {
    setAt(0);
    setPlaying(false);
    setPlayable(false);
  }, [clip?.path]);
  useEffect(() => {
    if (!active) player.current?.pause();
  }, [active]);

  const duration = info?.duration ?? 0;
  const [start, end] = [clip?.edits.start ?? 0, clip?.edits.end ?? duration];

  // Mientras se reproduce, el cursor sigue al vídeo y se detiene en el final elegido.
  useEffect(() => {
    if (!playing) return;
    let id = 0;
    const tick = () => {
      const p = player.current;
      if (!p) return;
      if (p.currentTime >= end) p.pause();
      setAt(Math.min(p.currentTime, end));
      id = requestAnimationFrame(tick);
    };
    id = requestAnimationFrame(tick);
    return () => cancelAnimationFrame(id);
  }, [playing, end]);
  useEffect(() => {
    const p = player.current;
    if (!p) return;
    const sync = () => setPlaying(!p.paused);
    for (const e of ["play", "pause", "ended"]) p.addEventListener(e, sync);
    return () => {
      for (const e of ["play", "pause", "ended"]) p.removeEventListener(e, sync);
    };
  }, [clip?.path, info, playable]);

  // El tono no cambia, como en el resultado.
  const speed = clip?.edits.speed ?? 1;
  useEffect(() => {
    if (player.current) player.current.playbackRate = speed;
  }, [speed, clip?.path, playable]);

  function seek(t: number) {
    setAt(t);
    if (player.current) player.current.currentTime = t;
  }
  function play() {
    const p = player.current;
    if (!p) return;
    if (!p.paused) return p.pause();
    if (p.currentTime < start || p.currentTime >= end - 0.05) p.currentTime = start;
    void p.play().catch((e) => setError(String(e)));
  }

  const isPending = (c: Clip) => c.info !== null && c.edits !== c.saved && changes(c.edits, c.info).length > 0;
  const pending = clips.filter(isPending);
  async function run(list: Omit<Row, "id">[]) {
    setError(null);
    try {
      const ids = list[0]?.join ? [await api.editJoin(list[0].join, outDir)] : await api.editRun(list.map((r) => r.request), outDir);
      setRows((old) => [...list.map((r, n) => ({ ...r, id: ids[n] })), ...old]);
      return true;
    } catch (e) {
      setError(String(e));
      return false;
    }
  }
  const save = async () => {
    player.current?.pause();
    const started = await run(pending.map((c) => ({
      title: c.name,
      detail: changes(c.edits, c.info!).join(", "),
      request: { path: c.path, edits: effective(c.edits, c.info!) },
    })));
    if (started) setClips((old) => old.map((c) => ({ ...c, saved: pending.find((p) => p.path === c.path)?.edits ?? c.saved })));
  };
  const request = (c: Clip): EditRequest => ({ path: c.path, edits: effective(c.edits, c.info!) });
  // Se unen todos, si son vídeos o si son audios.
  const kind = clips[0]?.info?.kind;
  const joinable = clips.length > 1 && (kind === "video" || kind === "audio") && clips.every((c) => c.info?.kind === kind && !(kind === "video" && c.edits.gif));
  const join = () => {
    player.current?.pause();
    const list = clips.map(request);
    void run([{ title: clips[0].name, detail: `Unir ${clips.length} ${kind === "video" ? "vídeos" : "audios"}`, request: list[0], join: list }]);
  };
  const move = (c: Clip, by: 1 | -1) =>
    setClips((old) => {
      const next = [...old];
      const from = next.findIndex((o) => o.path === c.path);
      const to = from + by;
      if (to < 0 || to >= next.length) return old;
      [next[from], next[to]] = [next[to], next[from]];
      return next;
    });
  // En otra carpeta sí se puede guardar lo mismo otra vez.
  const saveIn = (dir: string | null) => {
    setOutDir(dir);
    setClips((old) => old.map((c) => ({ ...c, saved: null })));
  };

  const jobOf = (r: Row): Job => jobs[r.id] ?? { state: "running", progress: 0 };
  const busy = rows.filter((r) => jobOf(r).state === "running");

  if (!clips.length && !rows.length) {
    return (
      <button className={`empty ${dragging ? "over" : ""}`} onClick={async () => add(await api.pickFiles())}>
        <strong>{dragging ? "Suéltalos aquí" : "Arrastra un vídeo, un audio o una foto"}</strong>
        <span>o haz clic para elegirlo</span>
        <small>Recortar, girar, encuadrar, reducir, crear un GIF, cambiar la velocidad, unir varios, ajustar el volumen o quitar metadatos. El original no se modifica.</small>
      </button>
    );
  }

  const same = clip && info ? clips.filter((c) => c !== clip && c.info?.kind === info.kind) : [];
  return (
    <div className={`convert edit ${dragging ? "over" : ""}`}>
      <header data-tauri-drag-region="deep">
        <h1 title={clip?.path}>{clip?.name ?? "Editar"}</h1>
        {busy.length > 0 && (
          <button className="quiet" onClick={() => busy.forEach((r) => void api.cancel(r.id))}>
            {busy.length > 1 ? `Cancelar los ${busy.length}` : "Cancelar"}
          </button>
        )}
        {clips.length > 0 && <button className="quiet" onClick={() => setClips([])}>{clips.length > 1 ? "Quitar archivos" : "Quitar archivo"}</button>}
        <button className="quiet" onClick={async () => add(await api.pickFiles())}>Añadir archivos</button>
      </header>

      {rows.length > 0 && (
        <ul className="files downloads results" aria-label="Resultados">
          {rows.map((r) => (
            <JobRow
              from="edit"
              key={r.id}
              title={r.title}
              tip={r.request.path}
              detail={r.detail}
              job={jobOf(r)}
              onCancel={() => void api.cancel(r.id)}
              onRetry={async () => {
                const { id: _, ...again } = r;
                if (await run([again])) setRows((old) => old.filter((o) => o.id !== r.id));
              }}
              onRemove={() => setRows((old) => old.filter((o) => o.id !== r.id))}
              onError={setError}
            />
          ))}
        </ul>
      )}
      {error && <p className="error" role="alert">{error}</p>}
      {missing.length > 0 && (
        <p className="hint">
          Para editarlo todo hace falta instalar {missing.map((e) => e.label).join(" y ")}.{" "}
          <button className="link" onClick={goToEngines}>Ir a Motores</button>
        </p>
      )}

      {clips.length > 1 && (
        <ul className="clips" aria-label="Archivos">
          {clips.map((c, n) => (
            <li key={c.path} className={c === clip ? "picked" : ""}>
              {joinable && c === clip && n > 0 && <button className="remove" aria-label={`Poner antes ${c.name}`} title="Poner antes" onClick={() => move(c, -1)}>←</button>}
              <button className="pick" aria-pressed={c === clip} title={c.path} onClick={() => setCurrent(c.path)}>{c.name}</button>
              {isPending(c) && <i title="Con cambios sin guardar" />}
              {joinable && c === clip && n < clips.length - 1 && <button className="remove" aria-label={`Poner después ${c.name}`} title="Poner después" onClick={() => move(c, 1)}>→</button>}
              <button className="remove" aria-label={`Quitar ${c.name}`} onClick={() => setClips((old) => old.filter((o) => o !== c))}>✕</button>
            </li>
          ))}
        </ul>
      )}

      {clip && (
        <div className="bench">
          <div className="view">
            {clip.error && <p className="error" role="alert">{clip.error}</p>}
            {info && info.kind !== "audio" && (
              <Stage
                key={clip.path}
                path={clip.path}
                info={info}
                edits={clip.edits}
                ratio={Number(clip.shape) || null}
                at={at}
                video={player}
                onPlayable={setPlayable}
                onCrop={(crop) => edit({ crop })}
              />
            )}
            {info?.kind === "audio" && (
              <audio key={clip.path} ref={player as React.RefObject<HTMLAudioElement | null> as never} src={api.fileUrl(clip.path)} preload="auto" onLoadedMetadata={() => setPlayable(true)} onError={() => setPlayable(false)} />
            )}
            {info && info.kind !== "image" && duration > 0 && (
              <Timeline
                key={`tira ${clip.path}`}
                path={clip.path}
                duration={duration}
                start={start}
                end={end}
                at={at}
                wave={info.kind === "audio"}
                playing={playable ? playing : null}
                onPlay={play}
                onSeek={seek}
                onChange={(start, end) => edit({ start, end })}
              />
            )}
          </div>
          {info && (
            <Panel
              clip={clip}
              info={info}
              edit={edit}
              onShape={(shape) => {
                const size = turnedSize(clip.edits, info);
                const crop = shape === "" ? null : shape === "free" ? (clip.edits.crop ?? { x: 0.1, y: 0.1, w: 0.8, h: 0.8 }) : centered(Number(shape), size);
                update(clip.path, { shape, edits: { ...clip.edits, crop } });
              }}
              onTurn={(edits) =>
                update(clip.path, { edits, shape: edits.turn % 180 === clip.edits.turn % 180 ? clip.shape : sideways(clip.shape) })
              }
              onReset={() => update(clip.path, { edits: NONE, shape: "" })}
              onShare={same.length && changes({ ...clip.edits, start: null, end: null, crop: null }, info).length ? () => {
                const { start: _s, end: _e, crop: _c, ...shared } = clip.edits;
                setClips((old) => old.map((c) => (same.includes(c) ? { ...c, edits: { ...c.edits, ...shared } } : c)));
              } : undefined}
            />
          )}
        </div>
      )}

      <footer>
        <label>
          Guardar en
          <button className="folder" title={outDir ?? undefined} onClick={async () => {
            const dir = await api.pickFolder();
            if (dir) saveIn(dir);
          }}>
            {outDir ? basename(outDir) : "La misma carpeta"}
          </button>
          {outDir && <button className="quiet" onClick={() => saveIn(null)} aria-label="Volver a la misma carpeta">✕</button>}
        </label>
        <span className="spacer" />
        {joinable && (
          <button className="secondary" title="En el orden de arriba, con los cambios de cada uno" onClick={join}>
            Unir {clips.length} {kind === "video" ? "vídeos" : "audios"}
          </button>
        )}
        <button className="primary" disabled={!pending.length} onClick={save}>
          {pending.length > 1 ? `Guardar ${pending.length} copias` : "Guardar copia"}
        </button>
      </footer>
    </div>
  );
}

function Panel({ clip, info, edit, onShape, onTurn, onReset, onShare }: {
  clip: Clip;
  info: MediaInfo;
  edit: (change: Partial<Edits>) => void;
  onShape: (shape: string) => void;
  onTurn: (edits: Edits) => void;
  onReset: () => void;
  /** Lleva estos ajustes, menos el recorte, a los demás archivos del mismo tipo. */
  onShare?: () => void;
}) {
  const e = clip.edits;
  const real = effective(e, info);
  const done = changes(e, info);
  const [w, h] = finalSize(real, info);
  const sides = SIDES[e.gif ? "gif" : info.kind === "video" ? "video" : "image"];
  const redraws = real.crop || real.maxSide || real.mirror || real.gif || real.maxBytes || real.speed !== 1 || (real.turn && !["mp4", "mov"].includes(clip.format));
  return (
    <aside aria-label="Cambios">
      {info.kind !== "audio" && (
        <>
          <div className="turns">
            <button className="secondary" aria-label="Girar a la izquierda" title="Girar a la izquierda" onClick={() => onTurn(turned(e, -1))}>↺</button>
            <button className="secondary" aria-label="Girar a la derecha" title="Girar a la derecha" onClick={() => onTurn(turned(e, 1))}>↻</button>
            <button className="secondary" aria-pressed={e.mirror} onClick={() => onTurn(mirrored(e))}>Reflejar</button>
          </div>
          <label>
            Encuadre
            <select value={clip.shape} onChange={(x) => onShape(x.target.value)}>
              {SHAPES.map(([id, label]) => <option key={id} value={id}>{label}</option>)}
            </select>
          </label>
          <label>
            Tamaño
            <select value={e.maxSide ?? ""} onChange={(x) => edit({ maxSide: Number(x.target.value) || null })}>
              {!e.gif && <option value="">Original</option>}
              {sides.map(([side, label]) => <option key={side} value={side}>{label}</option>)}
            </select>
          </label>
        </>
      )}
      {info.kind === "video" && (
        <label>
          Formato
          <select
            value={e.gif ?? ""}
            onChange={(x) => {
              const gif = Number(x.target.value) || null;
              edit({ gif, maxSide: !gif === !e.gif ? e.maxSide : gif ? 640 : null });
            }}
          >
            <option value="">Vídeo</option>
            <option value="10">GIF ligero</option>
            <option value="15">GIF normal</option>
            <option value="25">GIF fluido</option>
          </select>
        </label>
      )}
      {info.sound && !e.gif && (
        <label>
          Sonido
          <select value={e.sound} onChange={(x) => edit({ sound: x.target.value as Edits["sound"] })}>
            <option value="keep">Original</option>
            <option value="level">Igualar volumen</option>
            {info.kind === "video" && <option value="mute">Quitar</option>}
          </select>
        </label>
      )}
      {info.kind !== "image" && (
        <label>
          Velocidad
          <select value={e.speed} onChange={(x) => edit({ speed: Number(x.target.value) })}>
            {SPEEDS.map(([id, label]) => <option key={id} value={id}>{label}</option>)}
          </select>
        </label>
      )}
      {!e.gif && !info.animated && (
        <label>
          Peso máximo
          <span>
            <input
              type="number"
              min={0}
              step="any"
              placeholder="Sin límite"
              value={e.maxBytes ? e.maxBytes / 1e6 : ""}
              onChange={(x) => edit({ maxBytes: Number(x.target.value) > 0 ? Math.round(Number(x.target.value) * 1e6) : null })}
            />
            MB
          </span>
        </label>
      )}
      <label className="check">
        <input type="checkbox" checked={e.clean} onChange={(x) => edit({ clean: x.target.checked })} />
        Quitar lugar, fecha y otros metadatos
      </label>
      {info.kind === "video" && real.start !== null && !redraws && (
        <label className="check">
          <input type="checkbox" checked={e.lossless} onChange={(x) => edit({ lossless: x.target.checked })} />
          Cortar al instante y sin perder calidad. Puede empezar un poco antes
        </label>
      )}
      {info.kind === "video" && !e.gif && !(e.lossless && !redraws) && (
        <Choice label="Calidad" value={e.quality} onChange={(quality) => edit({ quality })} options={[["fast", "Rápido"], ["best", "Máxima calidad"]]} />
      )}
      <dl>
        {info.kind !== "audio" && <><dt>Medidas</dt><dd>{w} × {h}</dd></>}
        {info.kind !== "image" && info.duration !== null && <><dt>Duración</dt><dd>{stamp(((real.end ?? info.duration) - (real.start ?? 0)) / real.speed)}</dd></>}
        <dt>Original</dt><dd>{bytes(clip.size)}</dd>
      </dl>
      <div className="more">
        {onShare && <button className="link" onClick={onShare}>Aplicar a los demás</button>}
        {done.length > 0 && <button className="link" onClick={onReset}>Deshacer cambios</button>}
      </div>
    </aside>
  );
}
