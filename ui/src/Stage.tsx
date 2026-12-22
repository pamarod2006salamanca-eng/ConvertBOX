import { useEffect, useLayoutEffect, useRef, useState, type CSSProperties, type PointerEvent as Press, type RefObject } from "react";
import { api, type Crop, type Edits, type MediaInfo } from "./api";
import { turnedSize } from "./edits";

const MIN = 0.04;
const CORNERS = [[0, 0], [1, 0], [0, 1], [1, 1]] as const;

/** Enseña la foto o el vídeo tal como quedará, con el encuadre encima. */
export function Stage({ path, info, edits, ratio, at, video, onPlayable, onCrop }: {
  path: string;
  info: MediaInfo;
  edits: Edits;
  /** Proporción fija del encuadre, o `null` si es libre. */
  ratio: number | null;
  /** Segundo que se enseña cuando el vídeo no se puede reproducir. */
  at: number;
  video: RefObject<HTMLVideoElement | null>;
  onPlayable: (playable: boolean) => void;
  onCrop: (crop: Crop) => void;
}) {
  const box = useRef<HTMLDivElement>(null);
  const [room, setRoom] = useState<[number, number]>([0, 0]);
  /** La ventana no sabe abrir este formato: la imagen la prepara el núcleo. */
  const [fallback, setFallback] = useState(false);
  const [still, setStill] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  useLayoutEffect(() => {
    const watch = new ResizeObserver(([e]) => setRoom([e.contentRect.width, e.contentRect.height]));
    watch.observe(box.current!);
    return () => watch.disconnect();
  }, []);

  useEffect(() => {
    if (!fallback) return;
    let live = true;
    // Espera a que el cursor se quede quieto.
    const wait = setTimeout(() => {
      api.editPreview(path, at).then((url) => live && setStill(url), (e) => live && setError(String(e)));
    }, still ? 120 : 0);
    return () => {
      live = false;
      clearTimeout(wait);
    };
  }, [fallback, path, info.kind === "video" ? at : 0]);

  const giveUp = () => {
    setFallback(true);
    onPlayable(false);
  };
  const [w, h] = turnedSize(edits, info);
  const scale = Math.min(room[0] / w, room[1] / h, info.kind === "image" ? 1 : Infinity) || 0;
  const frame: [number, number] = [w * scale, h * scale];
  const sideways = edits.turn % 180 !== 0;
  const media: CSSProperties = {
    width: frame[sideways ? 1 : 0],
    height: frame[sideways ? 0 : 1],
    transform: `translate(-50%, -50%) ${edits.mirror ? "scaleX(-1)" : ""} rotate(${edits.turn}deg)`,
  };

  function drag(e: Press, corner: readonly [number, number] | null) {
    if (e.button !== 0 || !edits.crop) return;
    e.preventDefault();
    e.stopPropagation();
    const from = edits.crop;
    const [x0, y0] = [e.clientX, e.clientY];
    const onMove = (m: PointerEvent) => {
      const [dx, dy] = [(m.clientX - x0) / frame[0], (m.clientY - y0) / frame[1]];
      onCrop(corner ? resized(from, corner, dx, dy, ratio && ratio / (w / h)) : moved(from, dx, dy));
    };
    const stop = () => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", stop);
      window.removeEventListener("pointercancel", stop);
    };
    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", stop);
    window.addEventListener("pointercancel", stop);
  }

  const crop = edits.crop;
  return (
    <div className="stage" ref={box}>
      {error && <p className="error" role="alert">{error}</p>}
      <div className={`frame ${info.kind === "image" ? "clear" : ""}`} style={{ width: frame[0], height: frame[1] }}>
        {fallback ? (
          still && <img src={still} alt="" draggable={false} style={media} />
        ) : info.kind === "image" ? (
          <img src={api.fileUrl(path)} alt="" draggable={false} style={media} onError={giveUp} />
        ) : (
          <video
            ref={video}
            src={api.fileUrl(path)}
            style={media}
            preload="auto"
            playsInline
            onError={giveUp}
            // Hay archivos de los que solo se entiende el sonido.
            onLoadedMetadata={(e) => (e.currentTarget.videoWidth ? onPlayable(true) : giveUp())}
          />
        )}
        {crop && (
          <div
            className="crop"
            role="group"
            aria-label="Encuadre: se mueve con las flechas y cambia de tamaño con Mayúsculas"
            tabIndex={0}
            style={{ left: `${crop.x * 100}%`, top: `${crop.y * 100}%`, width: `${crop.w * 100}%`, height: `${crop.h * 100}%` }}
            onPointerDown={(e) => drag(e, null)}
            onKeyDown={(e) => {
              const way = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] }[e.key];
              if (!way) return;
              e.preventDefault();
              const [dx, dy] = way.map((v) => v * 0.01);
              onCrop(e.shiftKey ? resized(crop, [1, 1], dx, dy, ratio && ratio / (w / h)) : moved(crop, dx, dy));
            }}
          >
            {CORNERS.map(([x, y]) => (
              <i
                key={`${x}${y}`}
                style={{ left: `${x * 100}%`, top: `${y * 100}%`, translate: `${-x * 100}% ${-y * 100}%`, cursor: x === y ? "nwse-resize" : "nesw-resize" }}
                onPointerDown={(e) => drag(e, [x, y])}
              />
            ))}
          </div>
        )}
      </div>
    </div>
  );
}

const clamp = (v: number, low: number, high: number) => Math.min(high, Math.max(low, v));

const moved = (c: Crop, dx: number, dy: number): Crop => ({ ...c, x: clamp(c.x + dx, 0, 1 - c.w), y: clamp(c.y + dy, 0, 1 - c.h) });

/** Mueve una esquina; la opuesta se queda quieta. `share` es ancho/alto en fracciones. */
function resized(c: Crop, [cx, cy]: readonly [number, number], dx: number, dy: number, share: number | null): Crop {
  const [fixedX, fixedY] = [cx ? c.x : c.x + c.w, cy ? c.y : c.y + c.h];
  const [roomX, roomY] = [cx ? 1 - fixedX : fixedX, cy ? 1 - fixedY : fixedY];
  let w = clamp(c.w + (cx ? dx : -dx), MIN, roomX);
  let h = clamp(c.h + (cy ? dy : -dy), MIN, roomY);
  if (share) {
    // Manda el lado que más se ha movido.
    if (Math.abs(w - c.w) >= Math.abs(h - c.h) * share) h = w / share;
    else w = h * share;
    const fit = Math.min(1, roomX / w, roomY / h);
    [w, h] = [w * fit, h * fit];
  }
  return { w, h, x: cx ? fixedX : fixedX - w, y: cy ? fixedY : fixedY - h };
}
