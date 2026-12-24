import { StrictMode, useCallback, useEffect, useRef, useState } from "react";
import { createRoot } from "react-dom/client";
import { Ai } from "./Ai";
import { Convert } from "./Convert";
import { Download } from "./Download";
import { Edit } from "./Edit";
import { Engines } from "./Engines";
import { History } from "./History";
import { Icon, Mark } from "./Icon";
import { SendContext, places, type Place } from "./Next";
import { Pdf } from "./Pdf";
import { Settings, SettingsContext } from "./Settings";
import { api, type AppSettings } from "./api";
import { useUpdates } from "./updates";
import "./styles.css";

const SECTIONS = [
  { id: "convert", label: "Conversor" },
  { id: "edit", label: "Editar" },
  { id: "download", label: "YouTube" },
  { id: "pdf", label: "Edición PDF" },
  { id: "ai", label: "IA" },
] as const;
const SYSTEM = [
  { id: "history", label: "Historial" },
  { id: "engines", label: "Motores" },
  { id: "settings", label: "Ajustes" },
] as const;
type Section = (typeof SECTIONS | typeof SYSTEM)[number]["id"];

/** Lista vacía fija: una nueva en cada pintado volvería a añadir archivos. */
const NOTHING: string[] = [];

function App({ saved }: { saved: AppSettings }) {
  const [settings, setSettings] = useState(saved);
  const [section, setSection] = useState<Section>("convert");
  // Cambia al instalar un motor, para volver a preguntar qué se puede convertir.
  const [enginesVersion, setEnginesVersion] = useState(0);
  // Archivos que una pantalla manda a otra.
  const [sent, setSent] = useState<{ to: Place; paths: string[] } | null>(null);
  const incoming = (to: Place) => (sent?.to === to ? sent.paths : NOTHING);
  const send = useCallback((to: Place, paths: string[]) => {
    setSent({ to, paths });
    setSection(to);
  }, []);
  const updates = useUpdates(settings.updates);
  // Enlace pegado, para YouTube. Un objeto nuevo cada vez: se puede pegar el mismo.
  const [pasted, setPasted] = useState<{ link: string } | null>(null);
  const here = useRef(section);
  here.current = section;
  useEffect(() => {
    async function paste() {
      const { files, text } = await api.copied();
      if (files.length) {
        // Si la sección abierta los admite, se quedan ahí.
        const open = here.current as Place;
        return send(places(files).includes(open) ? open : "convert", files);
      }
      const link = text?.trim();
      if (link && /^https?:\/\/\S+$/i.test(link)) {
        setPasted({ link });
        setSection("download");
      }
    }
    function key(e: KeyboardEvent) {
      if (!e.metaKey || e.ctrlKey || e.altKey || e.shiftKey) return;
      const target = SECTIONS[Number(e.key) - 1];
      if (target) {
        e.preventDefault();
        setSection(target.id);
      } else if (e.key === "v" && !(e.target as Element).closest?.("input, textarea")) {
        e.preventDefault();
        void paste();
      }
    }
    window.addEventListener("keydown", key);
    return () => window.removeEventListener("keydown", key);
  }, [send]);
  const goToEngines = () => setSection("engines");
  const link = ({ id, label }: { id: Section; label: string }, n: number) => (
    <button key={id} title={n < SECTIONS.length && SECTIONS[n].id === id ? `⌘${n + 1}` : undefined} aria-current={section === id ? "page" : undefined} onClick={() => setSection(id)}>
      <Icon name={id} />
      {label}
    </button>
  );
  return (
    <SettingsContext value={settings}>
    <SendContext value={send}>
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
        {/* Se oculta en vez de desmontarse para no perder la lista de archivos. */}
        <div hidden={section !== "convert"} className="page">
          <Convert active={section === "convert"} incoming={incoming("convert")} enginesVersion={enginesVersion} goToEngines={goToEngines} />
        </div>
        <div hidden={section !== "edit"} className="page">
          <Edit active={section === "edit"} incoming={incoming("edit")} enginesVersion={enginesVersion} goToEngines={goToEngines} />
        </div>
        <div hidden={section !== "download"} className="page">
          <Download pasted={pasted} enginesVersion={enginesVersion} goToEngines={goToEngines} />
        </div>
        <div hidden={section !== "pdf"} className="page">
          <Pdf active={section === "pdf"} incoming={incoming("pdf")} enginesVersion={enginesVersion} goToEngines={goToEngines} />
        </div>
        <div hidden={section !== "ai"} className="page">
          <Ai active={section === "ai"} incoming={incoming("ai")} enginesVersion={enginesVersion} goToEngines={goToEngines} />
        </div>
        {section === "history" && <History />}
        {section === "engines" && <Engines onInstalled={() => setEnginesVersion((v) => v + 1)} />}
        {section === "settings" && <Settings onChange={setSettings} updates={updates} />}
      </main>
    </div>
    </SendContext>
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
