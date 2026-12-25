import { useState } from "react";
import { api, bytes } from "./api";
import { Icon } from "./Icon";
import { doing, downloading, MODELS, useMotors } from "./motors";

/** Un motor o un modelo de IA: para quien usa la app son lo mismo. */
interface Item {
  id: string;
  label: string;
  purpose: string;
  download: number;
  disk: number;
  own: boolean;
  /** Dónde está, si ya lo tenía el equipo. */
  elsewhere?: string | null;
  doing: (progress: number) => string;
  remove: () => Promise<void>;
}

const sum = (items: Item[]) => items.reduce((total, i) => total + i.disk, 0);

export function Engines() {
  const { engines, ai, active, errors, activate, cancel, reload } = useMotors();
  const [error, setError] = useState<string | null>(null);
  /** Lo que se está quitando, para no pulsar dos veces. */
  const [removing, setRemoving] = useState(false);
  const [asking, setAsking] = useState(false);
  const [withModels, setWithModels] = useState(false);

  const included = engines.filter((e) => e.included).length;
  const motors: Item[] = engines.filter((e) => !e.included).map((e) => ({ ...e, elsewhere: e.own ? null : e.path, doing, remove: () => api.removeEngine(e.id) }));
  const models: Item[] = (ai?.models ?? []).map((m) => ({
    ...MODELS[m.id], id: m.id, download: m.bytes, disk: m.bytes, own: m.ready, doing: downloading, remove: () => api.removeModel(m.id),
  }));
  const own = motors.filter((e) => e.own);
  const ownModels = models.filter((m) => m.own);
  const used = sum(own) + sum(ownModels);
  const free = sum(own) + (withModels || !own.length ? sum(ownModels) : 0);

  async function remove(action: () => Promise<void>) {
    setRemoving(true);
    setError(null);
    try {
      await action();
    } catch (e) {
      setError(String(e));
    }
    await reload();
    setRemoving(false);
    setAsking(false);
  }

  const row = (e: Item) => {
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
              {e.doing(progress)}
              <button className="secondary" aria-label={`Cancelar ${e.label}`} onClick={() => cancel(e.id)}>Cancelar</button>
            </>
          ) : e.own ? (
            <>
              <span className="size"><b>{bytes(e.disk)}</b><small>en tu disco</small></span>
              <button className="take-off" aria-label={`Quitar ${e.label}`} disabled={removing} onClick={() => remove(e.remove)}><Icon name="trash" />Quitar</button>
            </>
          ) : e.elsewhere ? (
            <span title={e.elsewhere}>Ya estaba en tu Mac</span>
          ) : (
            <>
              <span className="size">Descarga {bytes(e.download)}<small>Ocupará {bytes(e.disk)}</small></span>
              <button className="secondary" aria-label={`Activar ${e.label}`} onClick={() => activate(e.id)}>Activar</button>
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
        {used > 0 && !asking && (
          <>
            <span className="total">Ocupan {bytes(used)} en tu disco</span>
            <button className="quiet" onClick={() => { setWithModels(!own.length); setAsking(true); }}>
              Liberar espacio
            </button>
          </>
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
          {own.length > 0 && ownModels.length > 0 && (
            <label className="check">
              <input type="checkbox" checked={withModels} onChange={(e) => setWithModels(e.target.checked)} />
              También los modelos de IA, {bytes(sum(ownModels))}
            </label>
          )}
        </div>
      )}
      <div className="motors">
        <ul className="files engines">
          <li>
            <div className="name">
              <span>Incluidos en la app</span>
              <small>Vídeo, audio, fotos, PDF, comprimidos y voz</small>
            </div>
            <div className="status ok">{included} motores listos</div>
          </li>
        </ul>
        <h2>Actívalos si los necesitas</h2>
        <ul className="files engines">{motors.map(row)}</ul>
        <h2>Modelos de IA</h2>
        <ul className="files engines">{models.map(row)}</ul>
        {error && <p className="error" role="alert">{error}</p>}
        <p className="hint">
          Todo funciona en tu Mac, sin enviar tus archivos a ningún sitio. Para borrar la app con todo lo suyo, ve a Ajustes.
        </p>
      </div>
    </div>
  );
}
