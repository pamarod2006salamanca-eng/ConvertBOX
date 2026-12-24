import { useEffect, useState } from "react";
import { api, bytes, type AiStatus, type Engine } from "./api";
import { doing, useMotors } from "./motors";

const USES: Record<string, string> = { voz: "Transcribir", fondo: "Quitar fondos" };

export function Engines() {
  const { engines, active, errors, activate, cancel, reload } = useMotors();
  const [ai, setAi] = useState<AiStatus | null>(null);
  const [error, setError] = useState<string | null>(null);
  /** Lo que se está quitando, para no pulsar dos veces. */
  const [removing, setRemoving] = useState(false);
  const [asking, setAsking] = useState(false);
  const [withModels, setWithModels] = useState(false);
  const look = () => void api.aiStatus().then(setAi, (e) => setError(String(e)));
  useEffect(look, []);

  const optional = engines.filter((e) => !e.included);
  const own = optional.filter((e) => e.own);
  const models = ai?.models.filter((m) => m.ready) ?? [];
  const sum = (sizes: number[]) => sizes.reduce((a, b) => a + b, 0);
  const engineBytes = sum(own.map((e) => e.disk));
  const modelBytes = sum(models.map((m) => m.bytes));
  const free = (own.length ? engineBytes : 0) + (withModels || !own.length ? modelBytes : 0);

  async function remove(action: () => Promise<void>) {
    setRemoving(true);
    setError(null);
    try {
      await action();
    } catch (e) {
      setError(String(e));
    }
    await reload();
    look();
    setRemoving(false);
    setAsking(false);
  }

  const row = (e: Engine) => {
    const progress = active[e.id];
    return (
      <li key={e.id}>
        <div className="name">
          <span>{e.label}</span>
          <small>{errors[e.id] && progress === undefined ? <span className="bad" title={errors[e.id]}>{errors[e.id]}</span> : e.purpose}</small>
        </div>
        <div className="status" aria-live="polite">
          {progress !== undefined ? (
            <>
              {doing(progress)}
              <button className="link" onClick={() => cancel(e.id)}>Cancelar</button>
            </>
          ) : e.own ? (
            <>
              {bytes(e.disk)}
              <button className="link" disabled={removing} onClick={() => remove(() => api.removeEngine(e.id))}>Quitar</button>
            </>
          ) : e.path ? (
            <span title={e.path}>Ya estaba en tu Mac</span>
          ) : (
            <>
              <span title={`Al activarlo ocupa ${bytes(e.disk)}`}>{bytes(e.download)}</span>
              <button className="secondary" onClick={() => activate(e.id)}>Activar</button>
            </>
          )}
        </div>
      </li>
    );
  };

  return (
    <div className="page">
      <header data-tauri-drag-region="deep">
        <h1>Motores</h1>
        {engineBytes + modelBytes > 0 && !asking && (
          <button className="quiet" onClick={() => { setWithModels(!own.length); setAsking(true); }}>
            Liberar espacio
          </button>
        )}
      </header>
      {asking && (
        <div className="notice" role="group" aria-label="Liberar espacio">
          <p>
            <strong>Se liberan {bytes(free)}.</strong>{" "}
            {own.length > 0 && `${own.length === 1 ? "Se quita el motor" : "Se quitan los motores"} ${own.map((e) => e.label).join(", ")}. `}
            Tus archivos no se tocan, y todo se puede volver a activar.
          </p>
          <button className="secondary" disabled={removing} onClick={() => setAsking(false)}>Cancelar</button>
          <button className="primary" disabled={removing} onClick={() => remove(() => api.freeSpace(own.length > 0, withModels))}>
            {removing ? "Liberando…" : "Liberar"}
          </button>
          {own.length > 0 && models.length > 0 && (
            <label className="check">
              <input type="checkbox" checked={withModels} onChange={(e) => setWithModels(e.target.checked)} />
              También los modelos de IA, {bytes(modelBytes)}
            </label>
          )}
        </div>
      )}
      <ul className="files engines">
        <li>
          <div className="name">
            <span>Incluidos</span>
            <small>Vídeo, audio, fotos, PDF, comprimidos, datos e IA</small>
          </div>
          <div className="status ok">Listos</div>
        </li>
        {optional.map(row)}
        {ai && (
          <li>
            <div className="name">
              <span>Modelos de IA</span>
              <small>{ai.models.map((m) => USES[m.id] ?? m.label).join(" y ")}. Se descargan al usarlos</small>
            </div>
            <div className="status">
              {models.length > 0 ? (
                <>
                  {bytes(modelBytes)}
                  <button className="link" disabled={removing} onClick={() => remove(() => api.freeSpace(false, true))}>Quitar</button>
                </>
              ) : "Sin descargar"}
            </div>
          </li>
        )}
      </ul>
      {error && <p className="error" role="alert">{error}</p>}
      <p className="hint">
        Activa solo lo que uses: funciona en tu Mac, sin enviar tus archivos a ningún sitio. Para borrar la app con todo lo suyo, usa Desinstalar, en Ajustes.
      </p>
    </div>
  );
}
