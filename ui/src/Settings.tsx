import { createContext, useContext, useEffect, useState } from "react";
import { api, bytes, type AppSettings } from "./api";
import { Choice } from "./Choice";
import { Icon } from "./Icon";
import type { Updates } from "./updates";

export const SettingsContext = createContext<AppSettings>(null!);

/** Lo elegido en Ajustes, que cada pantalla puede cambiar para la ocasión. */
export function useSetting<K extends keyof AppSettings>(key: K) {
  const saved = useContext(SettingsContext)[key];
  const [value, setValue] = useState(saved);
  useEffect(() => setValue(saved), [saved]);
  return [value, setValue] as const;
}

const THEMES = [["system", "Como el sistema"], ["light", "Claro"], ["dark", "Oscuro"]] as const;
const QUALITIES = [["fast", "Rápido"], ["best", "Máxima calidad"]] as const;
const YES_NO = [["yes", "Sí"], ["no", "No"]] as const;

export function Settings({ onChange, updates }: { onChange: (settings: AppSettings) => void; updates: Updates }) {
  const settings = useContext(SettingsContext);
  const [error, setError] = useState<string | null>(null);
  const [leaving, setLeaving] = useState<{ bytes: number } | null>(null);
  /** «Borrar todo» sale donde estaba «Desinstalar»: espera un poco, para que un doble clic no lo pulse. */
  const [armed, setArmed] = useState(false);
  useEffect(() => {
    setArmed(false);
    if (!leaving) return;
    const timer = setTimeout(() => setArmed(true), 1000);
    return () => clearTimeout(timer);
  }, [leaving]);

  async function change(part: Partial<AppSettings>) {
    const next = { ...settings, ...part };
    try {
      await api.setSettings(next);
      onChange(next);
      setError(null);
    } catch (e) {
      setError(String(e));
    }
  }

  const folder = (key: "outDir" | "downloadsDir", usual: string) => (
    <div className="status">
      {settings[key] && <button className="link" onClick={() => change({ [key]: null })}>Quitar</button>}
      <button
        className="folder"
        title={settings[key] ?? undefined}
        onClick={async () => {
          const dir = await api.pickFolder();
          if (dir) await change({ [key]: dir });
        }}
      >
        {settings[key] ?? usual}
      </button>
    </div>
  );
  const { version, found, busy } = updates;
  const updater = (
    <div className="status">
      {found && !busy ? (
        <button className="primary" onClick={updates.install}>Actualizar a la {found.version}</button>
      ) : (
        <button className="folder" disabled={busy !== null} onClick={updates.check}>{busy ?? "Buscar actualizaciones"}</button>
      )}
    </div>
  );
  const row = (title: string, detail: string, control: React.ReactNode) => (
    <li>
      <div className="name"><span>{title}</span><small>{detail}</small></div>
      {control}
    </li>
  );

  return (
    <div className="page">
      <header data-tauri-drag-region="deep"><h1>Ajustes</h1></header>
      <ul className="files engines settings">
        {row(`ConvertBOX ${version}`, updates.message ?? "Al actualizar se conservan tus ajustes, el historial y los modelos", updater)}
        {row("Guardar los resultados en", "Conversor, Edición PDF e IA", folder("outDir", "La misma carpeta"))}
        {row("Guardar las descargas en", "Vídeos y audio de YouTube y otras webs", folder("downloadsDir", "Descargas"))}
        {row("Calidad al convertir", "Con la máxima tarda más", <Choice label="Calidad" value={settings.quality} options={QUALITIES} onChange={(quality) => change({ quality })} />)}
        {row("Aspecto", "Colores de la ventana", <Choice label="Aspecto" value={settings.theme} options={THEMES} onChange={(theme) => change({ theme })} />)}
        {row("Avisar al terminar", "Si estás en otra app. macOS también tiene que permitirlo", <Choice label="Avisar al terminar" value={settings.notify ? "yes" : "no"} options={YES_NO} onChange={(v) => change({ notify: v === "yes" })} />)}
        {row("Buscar versiones nuevas al abrir", "Pregunta a GitHub, sin enviar ningún dato tuyo", <Choice label="Buscar versiones nuevas al abrir" value={settings.updates ? "yes" : "no"} options={YES_NO} onChange={(v) => change({ updates: v === "yes" })} />)}
        {row("Licencias", "Piezas libres de otros autores que lleva la app", (
          <div className="status">
            <button className="folder" onClick={() => api.showLicenses().catch((e) => setError(String(e)))}>Ver avisos</button>
          </div>
        ))}
      </ul>
      {found?.notes && <p className="hint notes">{`Novedades de la ${found.version}\n${found.notes}`}</p>}
      {updates.error && <p className="error" role="alert">{updates.error}</p>}
      {error && <p className="error" role="alert">{error}</p>}
      {leaving ? (
        <div key="sure" className="notice peril" role="alertdialog" aria-label="Desinstalar ConvertBOX">
          <p>
            <strong>¿Borrar ConvertBOX y todo lo suyo? Se recuperan {bytes(leaving.bytes)}.</strong>{" "}
            Se borran la app, los motores activados, los modelos de IA, los ajustes, el historial y los temporales. Tus archivos convertidos y descargados se quedan. No se puede deshacer.
          </p>
          <button autoFocus className="secondary" onClick={() => setLeaving(null)}>Cancelar</button>
          <button
            className="danger"
            disabled={!armed}
            onClick={() => api.uninstall().catch((e) => {
              setLeaving(null);
              setError(String(e));
            })}
          >
            Borrar todo
          </button>
        </div>
      ) : (
        <div className="notice peril">
          <p>
            <strong>Desinstalar</strong>
            <small>Borra la app, los motores y todo lo que ha guardado</small>
          </p>
          <button className="danger" onClick={() => api.uninstallInfo().then(setLeaving, (e) => setError(String(e)))}><Icon name="trash" />Desinstalar ConvertBOX…</button>
        </div>
      )}
    </div>
  );
}
