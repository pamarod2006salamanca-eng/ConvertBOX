import type { Crop, Edits, MediaInfo } from "./api";

export const NONE: Edits = {
  start: null, end: null, lossless: false, turn: 0, mirror: false, crop: null, maxSide: null,
  sound: "keep", speed: 1, maxBytes: null, gif: null, clean: false, quality: "fast",
};

const whole = (c: Crop | null) => !c || (c.w > 0.998 && c.h > 0.998);

/** Lo que de verdad se pide: sin encuadres completos ni recortes de cero. */
export function effective(e: Edits, info: MediaInfo): Edits {
  const video = info.kind === "video";
  const gif = video ? e.gif : null;
  return {
    ...e,
    crop: whole(e.crop) ? null : e.crop,
    start: e.start && e.start > 0.02 ? e.start : null,
    end: e.end !== null && info.duration !== null && e.end < info.duration - 0.02 ? e.end : null,
    gif,
    speed: info.kind === "image" ? 1 : e.speed,
    sound: gif || !info.sound ? "keep" : e.sound,
    maxBytes: gif || info.animated ? null : e.maxBytes,
  };
}

/** Nombres de los cambios, o nada si no hay ninguno. */
export function changes(e: Edits, info: MediaInfo): string[] {
  const x = effective(e, info);
  return [
    (x.start !== null || x.end !== null) && "Recortar",
    (x.turn !== 0 || x.mirror) && "Girar",
    x.crop && "Encuadrar",
    x.gif && "GIF",
    x.maxSide && !x.gif && "Tamaño",
    x.speed !== 1 && "Velocidad",
    x.sound === "level" && "Volumen",
    x.sound === "mute" && "Sin sonido",
    x.maxBytes && "Peso máximo",
    x.clean && "Sin metadatos",
  ].filter((c): c is string => !!c);
}

/** Gira lo que se ve 90° a la derecha (1) o a la izquierda (−1), con su encuadre. */
export function turned(e: Edits, way: 1 | -1): Edits {
  const c = e.crop;
  const crop = c && (way > 0 ? { x: 1 - c.y - c.h, y: c.x, w: c.h, h: c.w } : { x: c.y, y: 1 - c.x - c.w, w: c.h, h: c.w });
  // El espejo va después del giro: con él puesto, girar es girar al revés.
  return { ...e, turn: (e.turn + 90 * way * (e.mirror ? -1 : 1) + 360) % 360, crop };
}

export const mirrored = (e: Edits): Edits => ({ ...e, mirror: !e.mirror, crop: e.crop && { ...e.crop, x: 1 - e.crop.x - e.crop.w } });

/** Tamaño ya girado, antes de encuadrar. */
export const turnedSize = (e: Edits, info: MediaInfo): [number, number] =>
  e.turn % 180 === 0 ? [info.width, info.height] : [info.height, info.width];

export function finalSize(e: Edits, info: MediaInfo): [number, number] {
  let [w, h] = turnedSize(e, info);
  // El vídeo necesita medidas pares.
  const even = (n: number) => (info.kind === "video" ? 2 * Math.floor(n / 2) : Math.round(n));
  if (e.crop) [w, h] = [even(w * e.crop.w), even(h * e.crop.h)];
  if (!e.maxSide || e.maxSide >= Math.max(w, h)) return [w, h];
  const scale = e.maxSide / Math.max(w, h);
  const near = (n: number) => (info.kind === "video" ? 2 * Math.round((n * scale) / 2) : Math.round(n * scale));
  return [near(w), near(h)];
}

/** El mayor encuadre centrado con esa proporción. */
export function centered(ratio: number, [w, h]: [number, number]): Crop {
  const share = ratio / (w / h);
  const size = share > 1 ? { w: 1, h: 1 / share } : { w: share, h: 1 };
  return { ...size, x: (1 - size.w) / 2, y: (1 - size.h) / 2 };
}
