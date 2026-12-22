import { useEffect, useRef, useState } from "react";
import { api, type PdfSource } from "./api";

export interface Sheet {
  /** Identifica la hoja aunque cambie de sitio. */
  key: number;
  page: number;
  turn: number;
}

const CHUNK = 24;

/** Miniaturas de las páginas. Con `onChange` se pueden elegir, girar, quitar y arrastrar. */
export function PageGrid({ source, total, sheets, onChange }: {
  source: PdfSource;
  total: number;
  sheets: Sheet[];
  onChange?: (sheets: Sheet[]) => void;
}) {
  const [thumbs, setThumbs] = useState<string[]>([]);
  const [error, setError] = useState<string | null>(null);
  const [chosen, setChosen] = useState<Set<number>>(new Set());
  /** Hoja que se arrastra y hueco donde caería. */
  const [drag, setDrag] = useState<{ keys: Set<number>; to: number } | null>(null);
  const grid = useRef<HTMLUListElement>(null);
  const { path, password } = source;

  useEffect(() => {
    let live = true;
    setThumbs([]);
    setError(null);
    setChosen(new Set());
    void (async () => {
      try {
        for (let first = 1; live && first <= total; first += CHUNK) {
          const more = await api.pdfThumbnails({ path, password }, first, CHUNK);
          if (live) setThumbs((old) => [...old, ...more]);
        }
      } catch (e) {
        if (live) setError(String(e));
      }
    })();
    return () => void (live = false);
  }, [path, password, total]);

  const some = sheets.filter((s) => chosen.has(s.key));
  const turn = (degrees: number) => onChange!(sheets.map((s) => (chosen.has(s.key) ? { ...s, turn: s.turn + degrees } : s)));
  const remove = () => {
    onChange!(sheets.filter((s) => !chosen.has(s.key)));
    setChosen(new Set());
  };
  /** Coloca las hojas `keys` juntas en el hueco `to`. */
  const move = (keys: Set<number>, to: number) => {
    const rest = (list: Sheet[]) => list.filter((s) => !keys.has(s.key));
    onChange!([...rest(sheets.slice(0, to)), ...sheets.filter((s) => keys.has(s.key)), ...rest(sheets.slice(to))]);
  };
  const step = (by: -1 | 1) => {
    const at = sheets.flatMap((s, i) => (chosen.has(s.key) ? [i] : []));
    move(chosen, by < 0 ? Math.max(0, at[0] - 1) : Math.min(sheets.length, at[at.length - 1] + 2));
  };

  function grab(e: React.PointerEvent, key: number) {
    if (!onChange || e.button !== 0) return;
    const start = { x: e.clientX, y: e.clientY };
    const keys = chosen.has(key) ? chosen : new Set([key]);
    let to: number | null = null;
    const onMove = (m: PointerEvent) => {
      if (to === null && Math.hypot(m.clientX - start.x, m.clientY - start.y) < 6) return;
      const box = grid.current!.getBoundingClientRect();
      if (m.clientY < box.top + 40) grid.current!.scrollBy(0, -14);
      if (m.clientY > box.bottom - 40) grid.current!.scrollBy(0, 14);
      const over = document.elementFromPoint(m.clientX, m.clientY)?.closest<HTMLElement>("[data-n]");
      if (over) {
        const r = over.getBoundingClientRect();
        to = Number(over.dataset.n) + (m.clientX > r.left + r.width / 2 ? 1 : 0);
      }
      to ??= sheets.findIndex((s) => s.key === key);
      setDrag({ keys, to });
    };
    const stop = (apply: boolean) => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
      window.removeEventListener("pointercancel", onCancel);
      setDrag(null);
      if (!apply) return;
      if (to !== null) move(keys, to);
      else
        setChosen((old) => {
          const next = new Set(old);
          if (!next.delete(key)) next.add(key);
          return next;
        });
    };
    const onUp = () => stop(true);
    const onCancel = () => stop(false);
    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
    window.addEventListener("pointercancel", onCancel);
  }

  const touched = sheets.length !== total || sheets.some((s, i) => s.page !== i + 1 || s.turn % 360 !== 0);
  return (
    <>
      {onChange && (
        <div className="toolbar" role="toolbar" aria-label="Páginas elegidas">
          <span>{some.length ? `${some.length} de ${sheets.length} elegidas` : "Elige páginas o arrástralas"}</span>
          <button className="quiet" disabled={!some.length} onClick={() => turn(-90)} aria-label="Girar a la izquierda">↺ Girar</button>
          <button className="quiet" disabled={!some.length} onClick={() => turn(90)} aria-label="Girar a la derecha">↻ Girar</button>
          <button className="quiet" disabled={!some.length} onClick={() => step(-1)} aria-label="Mover antes">←</button>
          <button className="quiet" disabled={!some.length} onClick={() => step(1)} aria-label="Mover después">→</button>
          <button className="quiet" disabled={!some.length || some.length === sheets.length} onClick={remove}>Quitar</button>
          <button
            className="quiet"
            disabled={!touched}
            onClick={() => {
              onChange(original(total));
              setChosen(new Set());
            }}
          >
            Restablecer
          </button>
        </div>
      )}
      {error && <p className="error" role="alert">{error}</p>}
      <ul className={`pages ${onChange ? "editable" : ""} ${drag ? "dragging" : ""}`} ref={grid}>
        {sheets.map((s, n) => (
          <li
            key={s.key}
            data-n={n}
            className={[
              chosen.has(s.key) && "chosen",
              drag?.keys.has(s.key) && "moving",
              drag?.to === n && "before",
              drag?.to === sheets.length && n === sheets.length - 1 && "after",
            ].filter(Boolean).join(" ")}
            onPointerDown={(e) => grab(e, s.key)}
            {...(onChange && {
              role: "checkbox",
              tabIndex: 0,
              "aria-checked": chosen.has(s.key),
              "aria-label": `Página ${s.page}`,
              onKeyDown: (e: React.KeyboardEvent) => {
                if (e.key !== " " && e.key !== "Enter") return;
                e.preventDefault();
                setChosen((old) => {
                  const next = new Set(old);
                  if (!next.delete(s.key)) next.add(s.key);
                  return next;
                });
              },
            })}
          >
            <div>{thumbs[s.page - 1] && <img src={thumbs[s.page - 1]} alt="" draggable={false} style={{ rotate: `${s.turn}deg` }} />}</div>
            <small>{s.page}</small>
          </li>
        ))}
      </ul>
    </>
  );
}

export const original = (total: number): Sheet[] => Array.from({ length: total }, (_, i) => ({ key: i + 1, page: i + 1, turn: 0 }));
