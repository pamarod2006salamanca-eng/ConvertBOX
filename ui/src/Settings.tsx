import { createContext, useContext, useEffect, useState } from "react";
import { api, type AppSettings } from "./api";
import { Choice } from "./Choice";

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

export function Settings({ onChange }: { onChange: (settings: AppSettings) => void }) {
  const settings = useContext(SettingsContext);
  const [error, setError] = useState<string | null>(null);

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
        {row("Guardar los resultados en", "Conversor, Edición PDF e IA", folder("outDir", "La misma carpeta"))}
        {row("Guardar las descargas en", "Vídeos y audio de YouTube y otras webs", folder("downloadsDir", "Descargas"))}
        {row("Calidad al convertir", "Con la máxima tarda más", <Choice label="Calidad" value={settings.quality} options={QUALITIES} onChange={(quality) => change({ quality })} />)}
        {row("Aspecto", "Colores de la ventana", <Choice label="Aspecto" value={settings.theme} options={THEMES} onChange={(theme) => change({ theme })} />)}
        {row("Avisar al terminar", "Si estás en otra app. macOS también tiene que permitirlo", <Choice label="Avisar al terminar" value={settings.notify ? "yes" : "no"} options={YES_NO} onChange={(v) => change({ notify: v === "yes" })} />)}
      </ul>
      {error && <p className="error" role="alert">{error}</p>}
    </div>
  );
}
