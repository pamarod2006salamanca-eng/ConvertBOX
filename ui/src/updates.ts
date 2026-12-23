import { useEffect, useState } from "react";
import { api, on } from "./api";

type Release = Awaited<ReturnType<typeof api.checkUpdate>>;

/** La versión instalada, la que haya más nueva y cómo ponerla. */
export function useUpdates(onStart: boolean) {
  const [version, setVersion] = useState("");
  const [found, setFound] = useState<Release>(null);
  /** Lo que se está haciendo, si se está haciendo algo. */
  const [busy, setBusy] = useState<string | null>(null);
  const [message, setMessage] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    void api.version().then(setVersion);
    // Sin conexión no se molesta: ya se buscará la próxima vez.
    if (onStart) void api.checkUpdate().then(setFound, () => {});
    return on<number>("update", (percent) => setBusy(percent < 100 ? `Descargando ${percent} %` : "Instalando…"));
  }, []);

  async function run(doing: string, action: () => Promise<void>) {
    setBusy(doing);
    setError(null);
    setMessage(null);
    try {
      await action();
    } catch (e) {
      setError(String(e));
    }
    setBusy(null);
  }
  const check = () =>
    run("Buscando…", async () => {
      const release = await api.checkUpdate();
      setFound(release);
      if (!release) setMessage("Ya tienes la última versión");
    });
  const install = () => run("Descargando…", api.installUpdate);
  return { version, found, busy, message, error, check, install };
}
export type Updates = ReturnType<typeof useUpdates>;
