import { StrictMode, useState } from "react";
import { createRoot } from "react-dom/client";
import { Ai } from "./Ai";
import { Convert } from "./Convert";
import { Download } from "./Download";
import { Edit } from "./Edit";
import { Engines } from "./Engines";
import { History } from "./History";
import { Pdf } from "./Pdf";
import { Settings, SettingsContext } from "./Settings";
import { api, type AppSettings } from "./api";
import "./styles.css";

const PAGES = [
  { id: "convert", label: "Convertir" },
  { id: "download", label: "Descargar" },
  { id: "pdf", label: "PDF" },
  { id: "edit", label: "Editar" },
  { id: "ai", label: "IA" },
  { id: "history", label: "Historial" },
  { id: "engines", label: "Motores" },
  { id: "settings", label: "Ajustes" },
] as const;
type Page = (typeof PAGES)[number]["id"];

function App({ saved }: { saved: AppSettings }) {
  const [settings, setSettings] = useState(saved);
  const [page, setPage] = useState<Page>("convert");
  // Cambia al instalar un motor, para volver a preguntar qué se puede convertir.
  const [enginesVersion, setEnginesVersion] = useState(0);
  // Archivos que otra pantalla manda a convertir.
  const [incoming, setIncoming] = useState<string[]>([]);
  return (
    <SettingsContext value={settings}>
    <div className="app">
      <nav aria-label="Secciones">
        <span className="brand">Transmuta</span>
        {PAGES.map((p) => (
          <button key={p.id} aria-current={page === p.id ? "page" : undefined} onClick={() => setPage(p.id)}>
            {p.label}
          </button>
        ))}
      </nav>
      <main>
        {/* Se oculta en vez de desmontarse para no perder la lista de archivos. */}
        <div hidden={page !== "convert"} className="page">
          <Convert active={page === "convert"} incoming={incoming} enginesVersion={enginesVersion} goToEngines={() => setPage("engines")} />
        </div>
        <div hidden={page !== "download"} className="page">
          <Download
            enginesVersion={enginesVersion}
            goToEngines={() => setPage("engines")}
            onConvert={(paths) => {
              setIncoming(paths);
              setPage("convert");
            }}
          />
        </div>
        <div hidden={page !== "pdf"} className="page">
          <Pdf active={page === "pdf"} enginesVersion={enginesVersion} goToEngines={() => setPage("engines")} />
        </div>
        <div hidden={page !== "edit"} className="page">
          <Edit active={page === "edit"} enginesVersion={enginesVersion} goToEngines={() => setPage("engines")} />
        </div>
        <div hidden={page !== "ai"} className="page">
          <Ai active={page === "ai"} enginesVersion={enginesVersion} goToEngines={() => setPage("engines")} />
        </div>
        {page === "history" && <History />}
        {page === "engines" && <Engines onInstalled={() => setEnginesVersion((v) => v + 1)} />}
        {page === "settings" && <Settings onChange={setSettings} />}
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
