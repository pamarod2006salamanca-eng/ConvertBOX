import { StrictMode, useState } from "react";
import { createRoot } from "react-dom/client";
import { Ai } from "./Ai";
import { Convert } from "./Convert";
import { Download } from "./Download";
import { Edit } from "./Edit";
import { Engines } from "./Engines";
import { History } from "./History";
import { Icon, Mark } from "./Icon";
import { Pdf } from "./Pdf";
import { Settings, SettingsContext } from "./Settings";
import { api, type AppSettings } from "./api";
import { useUpdates } from "./updates";
import "./styles.css";

const SECTIONS = [
  { id: "convert", label: "Conversor" },
  { id: "download", label: "YouTube" },
  { id: "pdf", label: "Edición PDF" },
  { id: "ai", label: "IA" },
] as const;
const SYSTEM = [
  { id: "engines", label: "Motores" },
  { id: "settings", label: "Ajustes" },
] as const;
type Section = (typeof SECTIONS | typeof SYSTEM)[number]["id"];

/** Lo que hay dentro de Conversor. */
const TOOLS = [
  { id: "convert", label: "Convertir" },
  { id: "edit", label: "Editar" },
  { id: "history", label: "Historial" },
] as const;
type Tool = (typeof TOOLS)[number]["id"];

function App({ saved }: { saved: AppSettings }) {
  const [settings, setSettings] = useState(saved);
  const [section, setSection] = useState<Section>("convert");
  const [tool, setTool] = useState<Tool>("convert");
  // Cambia al instalar un motor, para volver a preguntar qué se puede convertir.
  const [enginesVersion, setEnginesVersion] = useState(0);
  // Archivos que otra pantalla manda a convertir.
  const [incoming, setIncoming] = useState<string[]>([]);
  const updates = useUpdates(settings.updates);
  const converting = section === "convert";
  const goToEngines = () => setSection("engines");
  const link = ({ id, label }: { id: Section; label: string }) => (
    <button key={id} aria-current={section === id ? "page" : undefined} onClick={() => setSection(id)}>
      <Icon name={id} />
      {label}
    </button>
  );
  return (
    <SettingsContext value={settings}>
    <div className="app">
      <nav aria-label="Secciones" data-tauri-drag-region="deep">
        <div className="brand"><Mark />ConvertBOX</div>
        {SECTIONS.map(link)}
        <span className="spacer" />
        {updates.found && section !== "settings" && (
          <button className="update" onClick={() => setSection("settings")}>Versión nueva</button>
        )}
        {SYSTEM.map(link)}
      </nav>
      <main>
        <div className="drag" data-tauri-drag-region />
        {converting && (
          <div className="tabs" data-tauri-drag-region="deep">
            <div className="segmented" role="tablist" aria-label="Conversor">
              {TOOLS.map((t) => (
                <button key={t.id} role="tab" aria-selected={tool === t.id} onClick={() => setTool(t.id)}>{t.label}</button>
              ))}
            </div>
          </div>
        )}
        {/* Se oculta en vez de desmontarse para no perder la lista de archivos. */}
        <div hidden={!converting || tool !== "convert"} className="page">
          <Convert active={converting && tool === "convert"} incoming={incoming} enginesVersion={enginesVersion} goToEngines={goToEngines} />
        </div>
        <div hidden={!converting || tool !== "edit"} className="page">
          <Edit active={converting && tool === "edit"} enginesVersion={enginesVersion} goToEngines={goToEngines} />
        </div>
        {converting && tool === "history" && <History />}
        <div hidden={section !== "download"} className="page">
          <Download
            enginesVersion={enginesVersion}
            goToEngines={goToEngines}
            onConvert={(paths) => {
              setIncoming(paths);
              setTool("convert");
              setSection("convert");
            }}
          />
        </div>
        <div hidden={section !== "pdf"} className="page">
          <Pdf active={section === "pdf"} enginesVersion={enginesVersion} goToEngines={goToEngines} />
        </div>
        <div hidden={section !== "ai"} className="page">
          <Ai active={section === "ai"} enginesVersion={enginesVersion} goToEngines={goToEngines} />
        </div>
        {section === "engines" && <Engines onInstalled={() => setEnginesVersion((v) => v + 1)} />}
        {section === "settings" && <Settings onChange={setSettings} updates={updates} />}
      </main>
    </div>
    </SettingsContext>
  );
}

void api.settings().then((saved) =>
  createRoot(document.getElementById("root")!).render(
    <StrictMode>
      <App saved={saved} />
    </StrictMode>,
  ),
);
