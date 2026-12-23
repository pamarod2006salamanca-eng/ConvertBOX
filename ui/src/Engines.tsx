import { useEffect, useState } from "react";
import { api, on, type Engine } from "./api";

export function Engines({ onInstalled }: { onInstalled: () => void }) {
  const [engines, setEngines] = useState<Engine[]>([]);
  const [installing, setInstalling] = useState<string | null>(null);
  const [line, setLine] = useState("");
  const [error, setError] = useState<string | null>(null);
  useEffect(() => void api.engines().then(setEngines), []);
  useEffect(() => on<string>("install", setLine), []);

  async function install(id: string, action = api.installEngine) {
    setInstalling(id);
    setError(null);
    setLine("Preparando…");
    try {
      await action(id);
      onInstalled();
    } catch (e) {
      setError(String(e));
    }
    setEngines(await api.engines());
    setInstalling(null);
  }

  return (
    <div className="page">
      <header data-tauri-drag-region="deep"><h1>Motores</h1></header>
      <p className="hint">
        Son programas libres que hacen parte del trabajo. Funcionan en tu equipo: tus archivos no se envían a ningún sitio.
      </p>
      <ul className="files engines">
        <li>
          <div className="name"><span>ConvertBOX</span><small>JPG, PNG, WebP, GIF, BMP, ICO, JSON, YAML, TOML, XML y CSV</small></div>
          <div className="status ok">Incluido</div>
        </li>
        {engines.map((e) => (
          <li key={e.id}>
            <div className="name">
              <span>{e.label}</span>
              <small>{installing === e.id ? line : e.purpose}</small>
            </div>
            {e.path ? (
              <div className="status ok" title={e.path}>
                {installing === e.id ? "Actualizando…" : "Instalado"}
                {e.id === "ytdlp" && installing === null && (
                  <button className="link" onClick={() => install(e.id, api.upgradeEngine)}>Actualizar</button>
                )}
              </div>
            ) : (
              <button className="primary" disabled={installing !== null} onClick={() => install(e.id)}>
                {installing === e.id ? "Instalando…" : "Instalar"}
              </button>
            )}
          </li>
        ))}
      </ul>
      {error && <p className="error" role="alert">{error}</p>}
    </div>
  );
}
