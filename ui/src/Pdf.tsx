import { useEffect, useState } from "react";
import { api, basename, bytes, on, useDrop, type Inspected, type Job, type PdfAction, type PdfInfo, type PdfRequest, type PdfSource } from "./api";
import { JobRow } from "./JobRow";
import { PageGrid, original, type Sheet } from "./PageGrid";

interface Doc {
  path: string;
  name: string;
  size: number;
  isPdf: boolean;
  isImage: boolean;
  /** Sin él, el PDF aún se está leyendo o no se pudo abrir. */
  info: PdfInfo | null;
  error: string | null;
  password: string | null;
  sheets: Sheet[];
}
interface Row {
  id: number;
  title: string;
  label: string;
  request: PdfRequest;
}

const TOOLS = [
  { id: "merge", label: "Unir", engines: ["qpdf"] },
  { id: "organize", label: "Organizar", engines: ["qpdf", "mupdf"] },
  { id: "split", label: "Dividir", engines: ["qpdf", "mupdf"] },
  { id: "compress", label: "Comprimir", engines: ["qpdf", "ghostscript", "mupdf"] },
  { id: "password", label: "Contraseña", engines: ["qpdf"] },
  { id: "images", label: "Imágenes", engines: ["qpdf", "mupdf"] },
  { id: "text", label: "Texto", engines: ["qpdf", "mupdf"] },
] as const;
type Tool = (typeof TOOLS)[number]["id"];

const LANGUAGES = [
  ["spa+eng", "Español e inglés"], ["spa", "Español"], ["eng", "Inglés"], ["cat+spa", "Catalán y español"],
  ["glg+spa", "Gallego y español"], ["eus+spa", "Euskera y español"], ["fra", "Francés"], ["por", "Portugués"],
  ["ita", "Italiano"], ["deu", "Alemán"],
] as const;

const plural = (n: number, one: string, many: string) => `${n} ${n === 1 ? one : many}`;

export function Pdf({ active, enginesVersion, goToEngines }: { active: boolean; enginesVersion: number; goToEngines: () => void }) {
  const [docs, setDocs] = useState<Doc[]>([]);
  const [tool, setTool] = useState<Tool>("merge");
  const [current, setCurrent] = useState<string | null>(null);
  const [rows, setRows] = useState<Row[]>([]);
  const [jobs, setJobs] = useState<Record<number, Job>>({});
  const [outDir, setOutDir] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [absent, setAbsent] = useState<{ id: string; label: string }[]>([]);

  const [splitBy, setSplitBy] = useState<"every" | "ranges">("every");
  const [every, setEvery] = useState(1);
  const [ranges, setRanges] = useState("");
  const [level, setLevel] = useState<"screen" | "balanced" | "print">("balanced");
  const [lock, setLock] = useState(true);
  const [password, setPassword] = useState("");
  const [visible, setVisible] = useState(false);
  const [format, setFormat] = useState<"jpg" | "png">("jpg");
  const [dpi, setDpi] = useState(200);
  const [ocr, setOcr] = useState(true);
  const [languages, setLanguages] = useState<string>("spa+eng");

  const dragging = useDrop(active, (paths) => void add(paths));
  useEffect(() => on<{ id: number } & Job>("job", ({ id, ...job }) => setJobs((old) => ({ ...old, [id]: job as Job }))), []);
  useEffect(() => void api.engines().then((all) => setAbsent(all.filter((e) => !e.path))), [enginesVersion]);

  const update = (path: string, change: Partial<Doc>) => setDocs((old) => old.map((d) => (d.path === path ? { ...d, ...change } : d)));

  async function open(path: string, password: string | null) {
    try {
      const info = await api.pdfInfo({ path, password });
      const wrong = password && info.access !== "full";
      update(path, {
        info,
        password: wrong ? null : password,
        sheets: original(info.pages),
        error: !wrong ? null : info.access === "locked" ? "La contraseña no es correcta." : "Con esa contraseña solo se puede leer.",
      });
    } catch (e) {
      update(path, { error: String(e) });
    }
  }

  async function add(paths: string[]) {
    if (!paths.length) return;
    setError(null);
    try {
      const files = await api.inspect(paths);
      const usable = (f: Inspected) => f.format?.id === "pdf" || f.targets.some((t) => t.id === "pdf");
      const known = new Set(docs.map((d) => d.path));
      const fresh = files.filter((f) => usable(f) && !known.has(f.path)).map((f): Doc => ({
        path: f.path,
        name: f.name,
        size: f.size,
        isPdf: f.format!.id === "pdf",
        isImage: f.format!.category === "image",
        info: null,
        error: null,
        password: null,
        sheets: [],
      }));
      const useless = files.filter((f) => !usable(f));
      if (useless.length) setError(`No se pueden pasar a PDF: ${useless.map((f) => f.name).join(", ")}`);
      // Con un solo PDF, lo normal es querer ver sus páginas.
      if (!docs.length && fresh.length === 1 && fresh[0].isPdf && tool === "merge") setTool("organize");
      setDocs((old) => [...old, ...fresh.filter((f) => !old.some((d) => d.path === f.path))]);
      fresh.filter((d) => d.isPdf).forEach((d) => void open(d.path, null));
    } catch (e) {
      setError(String(e));
    }
  }

  const source = (d: Doc): PdfSource => ({ path: d.path, password: d.password });
  const usesPages = tool === "organize" || tool === "split";
  const reads = tool === "text" && ocr;
  const unlocks = tool === "password" && !lock;
  const works = (d: Doc) =>
    d.isPdf ? d.info?.access === "full" && (!unlocks || d.info.encrypted) : tool === "merge" || (reads && d.isImage);
  /** Por qué no participa en la herramienta elegida. */
  const idle = (d: Doc) => (!d.isPdf && !works(d) ? "solo para unir" : unlocks && d.info && !d.info.encrypted ? "sin contraseña" : null);
  const waiting = docs.find((d) => d.isPdf && (d.error || (d.info && d.info.access !== "full")));
  const ready = docs.filter(works);
  const shown = usesPages ? (ready.find((d) => d.path === current) ?? ready[0]) : undefined;
  const needed: readonly string[] = [...TOOLS.find((t) => t.id === tool)!.engines, ...(reads ? ["tesseract"] : [])];
  const missing = absent.filter((e) => needed.includes(e.id));

  function action(d?: Doc): PdfAction {
    switch (tool) {
      case "merge": return { tool: "merge" };
      case "organize": return { tool: "organize", pages: d!.sheets.map(({ page, turn }) => ({ page, turn })) };
      case "split": return { tool: "split", by: splitBy === "every" ? { every } : { ranges } };
      case "compress": return { tool: "compress", level };
      case "password": return lock ? { tool: "protect", new_password: password } : { tool: "unlock" };
      case "images": return { tool: "images", format, dpi };
      case "text": return ocr ? { tool: "ocr", languages } : { tool: "text" };
    }
  }

  async function start(list: Omit<Row, "id">[]) {
    setError(null);
    try {
      const ids = await api.pdfRun(list.map((r) => r.request), outDir);
      setRows((old) => [...list.map((r, n) => ({ ...r, id: ids[n] })), ...old]);
      return true;
    } catch (e) {
      setError(String(e));
      return false;
    }
  }

  function go() {
    const label = tool === "password" ? (lock ? "Poner contraseña" : "Quitar contraseña") : reads ? "Reconocer texto" : TOOLS.find((t) => t.id === tool)!.label;
    if (tool === "merge") {
      return start([{ title: plural(ready.length, "archivo", "archivos"), label, request: { sources: ready.map(source), action: action() } }]);
    }
    return start((shown ? [shown] : ready).map((d) => ({ title: d.name, label, request: { sources: [source(d)], action: action(d) } })));
  }

  const shift = (n: number, by: number) =>
    setDocs((old) => {
      const next = [...old];
      [next[n], next[n + by]] = [next[n + by], next[n]];
      return next;
    });

  const jobOf = (r: Row): Job => jobs[r.id] ?? { state: "running", progress: 0 };
  const busy = rows.filter((r) => jobOf(r).state === "running");
  const signed = (shown ? [shown] : ready).filter((d) => d.info?.signed);
  const enough =
    tool === "merge" ? ready.length > 1 && ready.length === docs.length
    : tool === "split" ? !!shown && (splitBy === "every" ? every < shown.info!.pages : !!ranges.trim())
    : tool === "password" ? ready.length > 0 && (!lock || !!password)
    : usesPages ? !!shown : ready.length > 0;
  const count = tool === "merge" ? docs.length : ready.length;
  const many = count > 1 ? ` ${count} archivos` : "";
  const verb = {
    merge: `Unir${many}`,
    organize: "Guardar PDF",
    split: "Dividir",
    compress: `Comprimir${many}`,
    password: (lock ? "Proteger" : "Quitar contraseña") + (lock ? many : ""),
    images: `Crear imágenes`,
    text: ocr ? `Reconocer${many || " texto"}` : `Extraer texto`,
  }[tool];

  if (!docs.length && !rows.length) {
    return (
      <button className={`empty ${dragging ? "over" : ""}`} onClick={async () => add(await api.pickFiles())}>
        <strong>{dragging ? "Suéltalos aquí" : "Arrastra tus PDF"}</strong>
        <span>o haz clic para elegirlos</span>
        <small>Unir, organizar, dividir, comprimir, proteger y reconocer texto. Para unir también valen fotos y documentos.</small>
      </button>
    );
  }

  return (
    <div className={`convert pdf ${dragging ? "over" : ""}`}>
      <header>
        <h1 title={docs[0]?.path}>{docs.length === 1 ? docs[0].name : docs.length ? `${docs.length} archivos` : "PDF"}</h1>
        {busy.length > 0 && (
          <button className="quiet" onClick={() => busy.forEach((r) => void api.cancel(r.id))}>
            {busy.length > 1 ? `Cancelar los ${busy.length}` : "Cancelar"}
          </button>
        )}
        {docs.length > 0 && <button className="quiet" onClick={() => setDocs([])}>Quitar archivos</button>}
        <button className="quiet" onClick={async () => add(await api.pickFiles())}>Añadir archivos</button>
      </header>

      <div className="tabs">
        <div className="segmented" role="radiogroup" aria-label="Herramienta">
          {TOOLS.map((t) => (
            <button key={t.id} role="radio" aria-checked={tool === t.id} onClick={() => setTool(t.id)}>{t.label}</button>
          ))}
        </div>
      </div>

      {rows.length > 0 && (
        <ul className="files downloads results">
          {rows.map((r) => (
            <JobRow
              key={r.id}
              title={r.title}
              tip={r.request.sources.map((s) => s.path).join("\n")}
              detail={r.label}
              job={jobOf(r)}
              onCancel={() => void api.cancel(r.id)}
              onRetry={async () => {
                const { id: _, ...again } = r;
                if (await start([again])) setRows((old) => old.filter((o) => o.id !== r.id));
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
          Para esto hace falta instalar {missing.map((e) => e.label).join(" y ")}.{" "}
          <button className="link" onClick={goToEngines}>Ir a Motores</button>
        </p>
      )}
      {tool === "merge" && waiting && (
        <p className="hint">Para unirlos, abre «{waiting.name}» con su contraseña o quítalo de la lista.</p>
      )}
      {signed.length > 0 && !["images", "text"].includes(tool) && (
        <p className="hint">«{signed[0].name}» lleva una firma digital. La copia dejará de estar firmada; el original no cambia.</p>
      )}

      {/* Con un solo PDF, sus páginas ya dicen cuál es. */}
      {(!usesPages || docs.length > 1 || !shown) && (
        <ul className={`files docs ${usesPages ? "short" : ""}`}>
          {docs.map((d, n) => (
            <DocRow
              key={d.path}
              doc={d}
              idle={idle(d)}
              onOpen={(password) => open(d.path, password)}
              onRemove={() => setDocs((old) => old.filter((o) => o.path !== d.path))}
              onPick={usesPages && works(d) ? () => setCurrent(d.path) : undefined}
              picked={shown?.path === d.path}
              onUp={tool === "merge" && n > 0 ? () => shift(n, -1) : undefined}
              onDown={tool === "merge" && n < docs.length - 1 ? () => shift(n, 1) : undefined}
            />
          ))}
        </ul>
      )}
      {shown && (
        <PageGrid
          key={`${tool} ${shown.path}`}
          source={source(shown)}
          total={shown.info!.pages}
          sheets={tool === "organize" ? shown.sheets : original(shown.info!.pages)}
          onChange={tool === "organize" ? (sheets) => update(shown.path, { sheets }) : undefined}
        />
      )}

      <footer>
        {tool === "split" && (
          <>
            <Choice label="Cómo dividir" value={splitBy} onChange={setSplitBy} options={[["every", "Cada"], ["ranges", "Por tramos"]]} />
            {splitBy === "every" ? (
              <label>
                <input type="number" min={1} value={every} onChange={(e) => setEvery(Math.max(1, Math.floor(Number(e.target.value)) || 1))} />
                {every === 1 ? "página" : "páginas"}
              </label>
            ) : (
              <input type="text" aria-label="Tramos de páginas" placeholder="1-3, 5, 8-" value={ranges} onChange={(e) => setRanges(e.target.value)} />
            )}
          </>
        )}
        {tool === "compress" && (
          <Choice label="Nivel" value={level} onChange={setLevel} options={[["print", "Para imprimir"], ["balanced", "Equilibrado"], ["screen", "Mínimo"]]} />
        )}
        {tool === "password" && (
          <>
            <Choice label="Contraseña" value={lock ? "on" : "off"} onChange={(v) => setLock(v === "on")} options={[["on", "Poner"], ["off", "Quitar"]]} />
            {lock && (
              <label>
                <input
                  type={visible ? "text" : "password"}
                  aria-label="Contraseña nueva"
                  placeholder="Contraseña nueva"
                  autoComplete="off"
                  spellCheck={false}
                  value={password}
                  onChange={(e) => setPassword(e.target.value)}
                />
                <button className="link" onClick={() => setVisible(!visible)}>{visible ? "Ocultar" : "Ver"}</button>
              </label>
            )}
          </>
        )}
        {tool === "images" && (
          <>
            <Choice label="Formato" value={format} onChange={setFormat} options={[["jpg", "JPG"], ["png", "PNG"]]} />
            <label>
              Resolución
              <select value={dpi} onChange={(e) => setDpi(Number(e.target.value))}>
                {[100, 200, 300, 600].map((n) => <option key={n} value={n}>{n} ppp</option>)}
              </select>
            </label>
          </>
        )}
        {tool === "text" && (
          <>
            <Choice label="Qué hacer" value={ocr ? "ocr" : "txt"} onChange={(v) => setOcr(v === "ocr")} options={[["ocr", "Reconocer escaneado"], ["txt", "Extraer a TXT"]]} />
            {ocr && (
              <label>
                Idioma
                <select value={languages} onChange={(e) => setLanguages(e.target.value)}>
                  {LANGUAGES.map(([id, label]) => <option key={id} value={id}>{label}</option>)}
                </select>
              </label>
            )}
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
        <button className="primary" disabled={!enough || missing.length > 0} onClick={go}>{verb}</button>
      </footer>
    </div>
  );
}

function Choice<T extends string>({ label, value, options, onChange }: {
  label: string;
  value: T;
  options: readonly (readonly [T, string])[];
  onChange: (value: T) => void;
}) {
  return (
    <div className="segmented" role="radiogroup" aria-label={label}>
      {options.map(([id, text]) => (
        <button key={id} role="radio" aria-checked={value === id} onClick={() => onChange(id)}>{text}</button>
      ))}
    </div>
  );
}

function DocRow({ doc, idle, picked, onOpen, onRemove, onPick, onUp, onDown }: {
  doc: Doc;
  idle: string | null;
  picked: boolean;
  onOpen: (password: string) => void;
  onRemove: () => void;
  onPick?: () => void;
  onUp?: () => void;
  onDown?: () => void;
}) {
  const [password, setPassword] = useState("");
  const { info } = doc;
  const closed = info && info.access !== "full";
  const detail = !doc.isPdf ? "se pasará a PDF" : info?.pages ? plural(info.pages, "página", "páginas") : null;
  return (
    <li className={[idle && "idle", picked && "picked"].filter(Boolean).join(" ")}>
      <div className="name">
        {onPick ? <button className="pick" aria-pressed={picked} onClick={onPick}>{doc.name}</button> : <span title={doc.path}>{doc.name}</span>}
        <small>{[bytes(doc.size), idle ?? detail].filter(Boolean).join(", ")}</small>
      </div>
      {closed && (
        <form
          onSubmit={(e) => {
            e.preventDefault();
            onOpen(password);
          }}
        >
          <input
            type="password"
            aria-label={`Contraseña de ${doc.name}`}
            placeholder={info.access === "locked" ? "Contraseña" : "Contraseña de permisos"}
            autoComplete="off"
            value={password}
            onChange={(e) => setPassword(e.target.value)}
          />
          <button className="secondary" disabled={!password}>Abrir</button>
        </form>
      )}
      {(onUp || onDown) && (
        <div className="order">
          <button className="remove" disabled={!onUp} onClick={onUp} aria-label={`Subir ${doc.name}`}>↑</button>
          <button className="remove" disabled={!onDown} onClick={onDown} aria-label={`Bajar ${doc.name}`}>↓</button>
        </div>
      )}
      <button className="remove" aria-label={`Quitar ${doc.name}`} onClick={onRemove}>✕</button>
      {doc.error && <p className="reason">{doc.error}</p>}
    </li>
  );
}
