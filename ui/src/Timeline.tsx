import { useEffect, useRef, useState } from "react";
import { api, parseStamp, stamp } from "./api";

const FRAMES = 16;

/** Tira de fotogramas u onda de sonido, con el tramo que se conserva. */
export function Timeline({ path, duration, start, end, at, wave, playing, onPlay, onSeek, onChange }: {
  path: string;
  duration: number;
  start: number;
  end: number;
  at: number;
  wave: boolean;
  /** `null` si aquí no se puede reproducir. */
  playing: boolean | null;
  onPlay: () => void;
  onSeek: (at: number) => void;
  onChange: (start: number, end: number) => void;
}) {
  const [strip, setStrip] = useState<string[]>([]);
  const bar = useRef<HTMLDivElement>(null);
  useEffect(() => {
    let live = true;
    api.editStrip(path, FRAMES).then((s) => live && setStrip(s), () => {});
    return () => void (live = false);
  }, [path]);

  const least = Math.min(0.1, duration / 2);
  const setStart = (t: number) => {
    const s = Math.min(Math.max(0, t), end - least);
    onChange(s, end);
    onSeek(s);
  };
  const setEnd = (t: number) => {
    const e = Math.max(Math.min(duration, t), start + least);
    onChange(start, e);
    onSeek(e);
  };

  function drag(e: React.PointerEvent, move: (t: number) => void) {
    if (e.button !== 0) return;
    e.stopPropagation();
    const box = bar.current!.getBoundingClientRect();
    const go = (m: { clientX: number }) => move(Math.min(1, Math.max(0, (m.clientX - box.left) / box.width)) * duration);
    go(e);
    const stop = () => {
      window.removeEventListener("pointermove", go);
      window.removeEventListener("pointerup", stop);
      window.removeEventListener("pointercancel", stop);
    };
    window.addEventListener("pointermove", go);
    window.addEventListener("pointerup", stop);
    window.addEventListener("pointercancel", stop);
  }

  const share = (t: number) => `${(t / duration) * 100}%`;
  const handle = (name: string, value: number, set: (t: number) => void, side: "from" | "to") => (
    <div
      className={`handle ${side}`}
      style={{ left: share(value) }}
      role="slider"
      tabIndex={0}
      aria-label={name}
      aria-valuemin={0}
      aria-valuemax={duration}
      aria-valuenow={value}
      aria-valuetext={stamp(value)}
      onPointerDown={(e) => drag(e, set)}
      onKeyDown={(e) => {
        const way = e.key === "ArrowLeft" ? -1 : e.key === "ArrowRight" ? 1 : 0;
        if (!way) return;
        e.preventDefault();
        set(value + way * (e.shiftKey ? 1 : 0.04));
      }}
    />
  );

  return (
    <div className={`timeline ${wave ? "wave" : ""}`}>
      <div className="bar" ref={bar} onPointerDown={(e) => drag(e, onSeek)}>
        {wave ? (
          strip[0] && <div className="sound" style={{ maskImage: `url(${strip[0]})`, WebkitMaskImage: `url(${strip[0]})` }} />
        ) : (
          <div className="strip">{strip.map((src, n) => (src ? <img key={n} src={src} alt="" draggable={false} /> : <span key={n} />))}</div>
        )}
        <div className="cut" style={{ left: 0, width: share(start) }} />
        <div className="cut" style={{ left: share(end), right: 0 }} />
        <div className="kept" style={{ left: share(start), width: share(end - start) }} />
        <div className="cursor" style={{ left: share(at) }} />
        {handle("Principio", start, setStart, "from")}
        {handle("Final", end, setEnd, "to")}
      </div>
      <div className="times">
        {playing !== null && <button className="secondary" onClick={onPlay}>{playing ? "Pausa" : "Reproducir"}</button>}
        <output>{stamp(at)}</output>
        <span className="spacer" />
        <div>
          <Time label="Desde" value={start} onChange={setStart} />
          <button className="quiet" title="Empezar en el punto que se ve" aria-label="Empezar aquí" onClick={() => setStart(at)}>Aquí</button>
        </div>
        <div>
          <Time label="Hasta" value={end} onChange={setEnd} />
          <button className="quiet" title="Terminar en el punto que se ve" aria-label="Terminar aquí" onClick={() => setEnd(at)}>Aquí</button>
        </div>
      </div>
    </div>
  );
}

function Time({ label, value, onChange }: { label: string; value: number; onChange: (t: number) => void }) {
  const [text, setText] = useState<string | null>(null);
  const done = () => {
    const t = text === null ? null : parseStamp(text);
    setText(null);
    if (t !== null) onChange(t);
  };
  return (
    <label>
      {label}
      <input
        type="text"
        value={text ?? stamp(value)}
        onChange={(e) => setText(e.target.value)}
        onBlur={done}
        onKeyDown={(e) => e.key === "Enter" && done()}
      />
    </label>
  );
}
