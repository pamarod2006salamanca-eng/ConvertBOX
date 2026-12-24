import { useEffect, useMemo, useRef, useState } from "react";
import { api, basename, bytes, on, seconds, useDrop, type Category, type Inspected, type Job, type Request, type Target } from "./api";
import { Activate, useMotors } from "./motors";
import { Next } from "./Next";
import { useSetting } from "./Settings";

interface Item extends Inspected {
  to: string;
  job?: number;
}

const CATEGORIES: Record<Category, string> = {
  video: "Vídeo",
  audio: "Audio",
  image: "Imagen",
  document: "Documento",
  sheet: "Hoja de cálculo",
  slides: "Presentación",
  ebook: "Libro",
  data: "Datos",
  archive: "Comprimido",
};
const SIDES = {
  video: [[3840, "4K"], [1920, "1080p"], [1280, "720p"], [854, "480p"]],
  image: [[4096, "4096 px"], [2048, "2048 px"], [1280, "1280 px"], [640, "640 px"]],
} satisfies Partial<Record<Category, [number, string][]>>;
/** Los demás solo se saben convirtiéndolos. */
const ESTIMABLE: Category[] = ["video", "audio", "image"];
/** Con más archivos, calcularlos todos sería casi convertirlos dos veces. */
const MAX_ESTIMATES = 20;
/** Destinos que casi todo el mundo busca, por orden de preferencia. */
const FAVORITES: Record<Category, string[]> = {
  video: ["mp4", "mkv"],
  audio: ["mp3", "wav"],
  image: ["jpg", "png"],
  document: ["pdf", "docx"],
  sheet: ["xlsx", "pdf"],
  slides: ["pdf"],
  ebook: ["epub", "pdf"],
  data: ["json", "csv"],
  archive: ["folder"],
};

function initialTarget(file: Inspected): string {
  const others = file.targets.filter((t) => t.id !== file.format?.id);
  const usable = others.filter((t) => t.missing.length === 0);
  const favorite = (from: Target[]) => (file.format ? FAVORITES[file.format.category] : []).map((id) => from.find((t) => t.id === id)).find(Boolean);
  // Mejor proponer lo que casi todos buscan, aunque haya que activar un motor, que algo raro.
  return (favorite(usable) ?? favorite(others) ?? usable[0] ?? file.targets[0])?.id ?? "";
}

export function Convert({ active, incoming }: {
  /** Está en pantalla: solo entonces recibe lo que se arrastra a la ventana. */
  active: boolean;
  incoming: string[];
}) {
  const { version } = useMotors();
  const [items, setItems] = useState<Item[]>([]);
  // Aparte de la lista: un aviso puede llegar antes que la respuesta de `submit`.
  const [jobs, setJobs] = useState<Record<number, Job>>({});
  const [quality, setQuality] = useSetting("quality");
  const [maxSide, setMaxSide] = useState<number | null>(null);
  const [outDir, setOutDir] = useSetting("outDir");
  // Por archivo y opciones. `null`: no se puede saber.
  const [estimates, setEstimates] = useState<Record<string, number | null>>({});
  const [error, setError] = useState<string | null>(null);
  const paths = useRef<string[]>([]);
  paths.current = items.map((i) => i.path);

  async function add(newPaths: string[]) {
    if (!newPaths.length) return;
    try {
      const files = await api.inspect(newPaths);
      setItems((old) => {
        const known = new Set(old.map((i) => i.path));
        return [...old, ...files.filter((f) => !known.has(f.path)).map((f) => ({ ...f, to: initialTarget(f) }))];
      });
    } catch (e) {
      setError(String(e));
    }
  }

  useEffect(() => on<{ id: number } & Job>("job", ({ id, ...job }) => setJobs((old) => ({ ...old, [id]: job as Job }))), []);
  useEffect(() => {
    const take = () => void api.takeOpened().then(add);
    take();
    return on("opened", take);
  }, []);
  useEffect(() => void add(incoming), [incoming]);
  const dragging = useDrop(active, add);
  useEffect(() => {
    if (!version || !paths.current.length) return;
    void api.inspect(paths.current).then((files) => {
      const fresh = new Map(files.map((f) => [f.path, f]));
      setItems((old) => old.map((i) => ({ ...i, ...fresh.get(i.path) })));
    });
  }, [version]);

  // Los que se convierten solos en cuanto esté su motor.
  const queued = useRef(new Set<string>());
  const jobOf = (i: Item): Job | undefined => (i.job === undefined ? undefined : (jobs[i.job] ?? { state: "running", progress: 0 }));
  const target = (i: Item) => i.targets.find((t) => t.id === i.to);
  const busy = items.filter((i) => jobOf(i)?.state === "running");
  const ready = items.filter((i) => jobOf(i) === undefined && target(i)?.missing.length === 0);
  /** Motores por activar, con los archivos que los esperan. Uno solo puede hacer falta en varios. */
  const lacking = new Map<string, Item[]>();
  for (const i of items) {
    if (jobOf(i) === undefined) for (const id of target(i)?.missing ?? []) lacking.set(id, [...(lacking.get(id) ?? []), i]);
  }
  useEffect(() => {
    const now = ready.filter((i) => queued.current.has(i.path));
    if (!now.length) return;
    now.forEach((i) => queued.current.delete(i.path));
    void convert(now);
  }, [items]);
  const finished = items.filter((i) => jobOf(i) && jobOf(i)!.state !== "running");

  /** Destinos comunes a todos los archivos pendientes de una categoría. */
  const groups = useMemo(() => {
    const pending = items.filter((i) => i.format && i.job === undefined);
    return (Object.keys(CATEGORIES) as Category[]).flatMap((category) => {
      const files = pending.filter((i) => i.format!.category === category);
      if (files.length < 2) return [];
      const shared = files[0].targets.filter((t) => files.every((f) => f.targets.some((u) => u.id === t.id)));
      return shared.length ? [{ category, files, shared }] : [];
    });
  }, [items]);

  const update = (path: string, change: Partial<Item>) =>
    setItems((old) => old.map((i) => (i.path === path ? { ...i, ...change } : i)));

  async function convert(list: Item[]) {
    setError(null);
    try {
      const ids = await api.submit(
        list.map(requestOf),
      );
      const byPath = new Map(list.map((i, n) => [i.path, ids[n]]));
      setItems((old) => old.map((i) => (byPath.has(i.path) ? { ...i, job: byPath.get(i.path) } : i)));
    } catch (e) {
      setError(String(e));
    }
  }

  const requestOf = (i: Item): Request => ({ input: i.path, to: i.to, outDir, options: { quality, maxSide } });
  const keyOf = (i: Item) => JSON.stringify([i.path, i.to, quality, maxSide]);
  const waiting = ready.slice(0, MAX_ESTIMATES).filter((i) => ESTIMABLE.includes(i.format!.category) && estimates[keyOf(i)] === undefined);
  // De uno en uno, y nada mientras se convierte.
  const next = busy.length ? undefined : waiting[0];
  const nextKey = next && keyOf(next);
  useEffect(() => {
    if (!next || !nextKey) return;
    let stale = false;
    const save = (size: number | null) => !stale && setEstimates((old) => ({ ...old, [nextKey]: size }));
    const timer = setTimeout(() => void api.estimate(requestOf(next)).then(save, () => save(null)), 300);
    return () => {
      stale = true;
      clearTimeout(timer);
    };
  }, [nextKey]);

  const sizes = SIDES[ready.some((i) => i.format?.category === "video") ? "video" : "image"];
  const canResize = ready.some((i) => i.format?.category === "video" || i.format?.category === "image");

  if (!items.length) {
    return (
      <button className={`empty ${dragging ? "over" : ""}`} onClick={async () => add(await api.pickFiles())}>
        <strong>{dragging ? "Suéltalos aquí" : "Arrastra archivos o carpetas"}</strong>
        <span>o haz clic para elegirlos</span>
        <small>Vídeo, audio, imágenes, documentos, libros, datos y comprimidos. Los originales no se modifican.</small>
      </button>
    );
  }

  return (
    <div className={`convert ${dragging ? "over" : ""}`}>
      <header data-tauri-drag-region="deep">
        <h1>{items.length === 1 ? "1 archivo" : `${items.length} archivos`}</h1>
        {busy.length > 0 && (
          <button className="quiet" onClick={() => busy.forEach((i) => void api.cancel(i.job!))}>
            {busy.length > 1 ? `Cancelar los ${busy.length}` : "Cancelar"}
          </button>
        )}
        {finished.length > 0 && (
          <button className="quiet" onClick={() => setItems((old) => old.filter((i) => !finished.includes(i)))}>
            Quitar terminados
          </button>
        )}
        <button className="quiet" onClick={async () => add(await api.pickFiles())}>
          Añadir archivos
        </button>
      </header>

      {groups.length > 0 && (
        <div className="groups">
          {groups.map((g) => (
            <label className="group" key={g.category}>
              {CATEGORIES[g.category]}: convertir los {g.files.length} a
              <TargetSelect
                targets={g.shared}
                value={g.files.every((f) => f.to === g.files[0].to) ? g.files[0].to : ""}
                onChange={(to) => g.files.forEach((f) => update(f.path, { to }))}
              />
            </label>
          ))}
        </div>
      )}

      <ul className="files">
        {items.map((item) => (
          <Row
            key={item.path}
            item={item}
            job={jobOf(item)}
            estimate={jobOf(item)?.state === "done" ? null : estimates[keyOf(item)]}
            missing={target(item)?.missing ?? []}
            // Elegir otro formato en uno ya convertido lo deja listo para repetir.
            onTarget={(to) => update(item.path, { to, job: undefined })}
            onRemove={() => setItems((old) => old.filter((i) => i.path !== item.path))}
            onRetry={() => void convert([item])}
          />
        ))}
      </ul>

      {[...lacking].map(([id, waiting]) => (
        <Activate
          key={id}
          id={id}
          what={waiting.length === 1 ? `«${waiting[0].name}» se convierte` : `${waiting.length} archivos se convierten`}
          then=" y convertir"
          onActivate={() => waiting.forEach((i) => queued.current.add(i.path))}
          onCancel={() => waiting.forEach((i) => queued.current.delete(i.path))}
        />
      ))}
      {error && <p className="error" role="alert">{error}</p>}

      <footer>
        <div className="segmented" role="radiogroup" aria-label="Calidad">
          {([["fast", "Rápido"], ["best", "Máxima calidad"]] as const).map(([id, label]) => (
            <button key={id} role="radio" aria-checked={quality === id} onClick={() => setQuality(id)}>
              {label}
            </button>
          ))}
        </div>
        <label>
          Tamaño
          <select disabled={!canResize} value={maxSide ?? ""} onChange={(e) => setMaxSide(Number(e.target.value) || null)}>
            <option value="">Original</option>
            {sizes.map(([side, label]) => (
              <option key={side} value={side}>{label}</option>
            ))}
            {maxSide && !sizes.some(([s]) => s === maxSide) && <option value={maxSide}>{maxSide} px</option>}
          </select>
        </label>
        <label>
          Guardar en
          <button className="folder" title={outDir ?? undefined} onClick={async () => setOutDir((await api.pickFolder()) ?? outDir)}>
            {outDir ? basename(outDir) : "La misma carpeta"}
          </button>
          {outDir && (
            <button className="quiet" onClick={() => setOutDir(null)} aria-label="Volver a la misma carpeta">✕</button>
          )}
        </label>
        <span className="spacer" />
        <button className="primary" disabled={!ready.length} onClick={() => convert(ready)}>
          {ready.length > 1 ? `Convertir ${ready.length} archivos` : "Convertir"}
        </button>
      </footer>
    </div>
  );
}

function TargetSelect({ targets, value, onChange, disabled }: {
  targets: Target[];
  value: string;
  onChange: (id: string) => void;
  disabled?: boolean;
}) {
  const { engines } = useMotors();
  const weight = (t: Target) => engines.filter((e) => t.missing.includes(e.id)).reduce((sum, e) => sum + e.download, 0);
  const present = (Object.keys(CATEGORIES) as Category[]).filter((c) => targets.some((t) => t.category === c));
  return (
    <select aria-label="Formato de destino" value={value} disabled={disabled} onChange={(e) => onChange(e.target.value)}>
      {value === "" && <option value="" disabled>Varios</option>}
      {present.map((c) => (
        <optgroup key={c} label={CATEGORIES[c]}>
          {targets.filter((t) => t.category === c).map((t) => (
            <option key={t.id} value={t.id}>{t.label}{t.missing.length ? ` (+${bytes(weight(t))})` : ""}</option>
          ))}
        </optgroup>
      ))}
    </select>
  );
}

function Row({ item, job, estimate, missing, onTarget, onRemove, onRetry }: {
  item: Item;
  job?: Job;
  estimate?: number | null;
  missing: string[];
  onTarget: (id: string) => void;
  onRemove: () => void;
  onRetry: () => void;
}) {
  const progress = job?.state === "running" ? job.progress : job?.state === "done" ? 1 : 0;
  return (
    <li className={job?.state}>
      <div className="name">
        <span title={item.path}>{item.name}</span>
        <small>{bytes(item.size)}{estimate ? `, quedará en unos ${bytes(estimate)}` : ""}</small>
      </div>
      {item.format ? (
        <div className="route">
          <b data-kind={item.format.category}>{item.format.label}</b>
          <i
            className={`arrow ${job?.state === "running" && progress === 0 ? "waiting" : ""}`}
            style={{ "--p": progress } as React.CSSProperties}
            role={job?.state === "running" ? "progressbar" : undefined}
            aria-valuenow={job?.state === "running" ? Math.round(progress * 100) : undefined}
          />
          <TargetSelect targets={item.targets} value={item.to} onChange={onTarget} disabled={job?.state === "running"} />
        </div>
      ) : (
        <div className="route unknown">Formato no compatible</div>
      )}
      <div className="status" aria-live="polite">
        {!job && missing.length > 0 && "Falta motor"}
        {job?.state === "running" && (progress > 0 ? `${Math.round(progress * 100)} %` : "En marcha")}
        {job?.state === "done" && (
          <>
            <Next paths={job.outputs} from="convert" />
            <button className="link" onClick={() => api.reveal(job.outputs[0])}>Mostrar</button> {seconds(job.seconds)}
          </>
        )}
        {job?.state === "cancelled" && "Cancelado"}
        {job?.state === "failed" && "Error"}
        {(job?.state === "failed" || job?.state === "cancelled") && <button className="link" onClick={onRetry}>Reintentar</button>}
      </div>
      <button
        className="remove"
        aria-label={job?.state === "running" ? `Cancelar ${item.name}` : `Quitar ${item.name}`}
        onClick={() => (job?.state === "running" ? void api.cancel(item.job!) : onRemove())}
      >
        ✕
      </button>
      {job?.state === "failed" && <pre>{job.error}</pre>}
    </li>
  );
}
