import { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState } from "react";
import { api, bytes, on, type AiStatus, type Engine, type Job } from "./api";

/** A partir de aquí ya está descargado y se está preparando. */
const PREPARING = 0.9;

/** Los modelos de IA, con el nombre que se enseña. */
export const MODELS: Record<string, { label: string; purpose: string }> = {
  voz: { label: "Transcribir", purpose: "Pasa la voz a texto y crea subtítulos" },
  fondo: { label: "Quitar fondos", purpose: "Recorta fotos con la máxima calidad" },
};

export interface Motors {
  engines: Engine[];
  /** Los modelos de IA se activan y se quitan igual que los motores. */
  ai: AiStatus | null;
  /** Cambia cuando un motor aparece o desaparece: hay que volver a preguntar qué se puede convertir. */
  version: number;
  /** Avance de los que se están activando, de 0 a 1. */
  active: Record<string, number>;
  errors: Record<string, string>;
  activate: (id: string) => void;
  cancel: (id: string) => void;
  reload: () => Promise<void>;
}
const MotorsContext = createContext<Motors>(null!);
export const useMotors = () => useContext(MotorsContext);

/** Una sola lista para toda la app: activar uno se ve en todas las pantallas. */
export function MotorsProvider({ children }: { children: React.ReactNode }) {
  const [engines, setEngines] = useState<Engine[]>([]);
  const [ai, setAi] = useState<AiStatus | null>(null);
  const [version, setVersion] = useState(0);
  const [active, setActive] = useState<Record<string, number>>({});
  const [errors, setErrors] = useState<Record<string, string>>({});
  /** Trabajo de cada motor. Nulo mientras se pide. */
  const jobs = useRef<Record<string, number | null>>({});

  const reload = useCallback(async () => {
    const [engines, ai] = await Promise.all([api.engines(), api.aiStatus()]);
    setEngines(engines);
    setAi(ai);
    setVersion((v) => v + 1);
  }, []);
  useEffect(() => {
    void api.engines().then(setEngines);
    void api.aiStatus().then(setAi);
  }, []);
  useEffect(
    () =>
      on<{ id: number } & Job>("job", (job) => {
        const id = Object.keys(jobs.current).find((k) => jobs.current[k] === job.id);
        if (!id) return;
        if (job.state === "running") return setActive((old) => ({ ...old, [id]: job.progress }));
        delete jobs.current[id];
        if (job.state === "failed") setErrors((old) => ({ ...old, [id]: job.error }));
        void reload().then(() => setActive(({ [id]: _, ...rest }) => rest));
      }),
    [reload],
  );

  const activate = useCallback(async (id: string) => {
    if (id in jobs.current) return;
    jobs.current[id] = null;
    setErrors(({ [id]: _, ...rest }) => rest);
    setActive((old) => ({ ...old, [id]: 0 }));
    jobs.current[id] = await (id in MODELS ? api.aiDownload(id) : api.activateEngine(id));
  }, []);
  const cancel = useCallback((id: string) => {
    const job = jobs.current[id];
    if (job) void api.cancel(job);
  }, []);

  const value = useMemo(
    () => ({ engines, ai, version, active, errors, activate, cancel, reload }),
    [engines, ai, version, active, errors, activate, cancel, reload],
  );
  return <MotorsContext value={value}>{children}</MotorsContext>;
}

export const downloading = (progress: number) => `Descargando, ${Math.round(progress * 100)} %`;
export const doing = (progress: number) => (progress < PREPARING ? downloading(progress / PREPARING) : "Preparándolo…");

/**
 * Aviso con el botón para activar un motor, allí donde hace falta.
 * `then` completa el botón («y convertir») y `onActivate` dice qué seguirá solo.
 */
export function Activate({ id, what, then, onActivate, onCancel }: {
  id: string;
  what: string;
  then: string;
  onActivate?: () => void;
  onCancel?: () => void;
}) {
  const { engines, active, errors, activate, cancel } = useMotors();
  const engine = engines.find((e) => e.id === id);
  if (!engine || (engine.path && !(id in active))) return null;
  const progress = active[id];
  return (
    <div className="notice" role="status">
      <p>
        <strong>{what} con el motor {engine.label}.</strong>{" "}
        {progress === undefined
          ? `Descarga ${bytes(engine.download)} y ocupa ${bytes(engine.disk)}. Solo hay que hacerlo una vez y se puede quitar cuando quieras.`
          : `${doing(progress)}${then ? ". Después seguirá solo." : "."}`}
        {errors[id] && <span className="bad">{errors[id]}</span>}
      </p>
      {progress === undefined ? (
        <button
          className="primary"
          onClick={() => {
            onActivate?.();
            activate(id);
          }}
        >
          {`Activar${then}`}
        </button>
      ) : (
        <button
          className="secondary"
          onClick={() => {
            onCancel?.();
            cancel(id);
          }}
        >
          Cancelar
        </button>
      )}
      {progress !== undefined && <progress value={progress < PREPARING ? progress / PREPARING : undefined} aria-label={`Activando ${engine.label}`} />}
    </div>
  );
}
