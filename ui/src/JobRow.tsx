import type { CSSProperties, ReactNode } from "react";
import { Next, type Place } from "./Next";
import { api, basename, seconds, type Job } from "./api";

/** Un trabajo en marcha o terminado, con la flecha como barra de progreso. */
export function JobRow({ title, tip, detail, job, onCancel, onRetry, onRemove, onError, from, children }: {
  title: string;
  tip?: string;
  detail: string;
  job: Job;
  onCancel: () => void;
  onRetry: () => void;
  onRemove: () => void;
  onError: (message: string) => void;
  /** Sección en la que está, que no se ofrece para seguir. */
  from?: Place;
  /** Acciones de más para cuando termina bien. */
  children?: ReactNode;
}) {
  const running = job.state === "running";
  const progress = running ? job.progress : job.state === "done" ? 1 : 0;
  return (
    <li className={job.state}>
      <div className="name">
        <span title={tip}>{title}</span>
        <small>{detail}</small>
      </div>
      <i
        className={`arrow ${running && progress === 0 ? "waiting" : ""}`}
        style={{ "--p": progress } as CSSProperties}
        role={running ? "progressbar" : undefined}
        aria-valuenow={running ? Math.round(progress * 100) : undefined}
      />
      <div className="status" aria-live="polite">
        {running && (progress >= 0.99 ? "Preparando" : progress > 0 ? `${Math.round(progress * 100)} %` : "En marcha")}
        {job.state === "done" && (
          <>
            {children}
            <Next paths={job.outputs} from={from} />
            <button
              className="link"
              onClick={() => api.reveal(job.outputs[0]).catch(() => onError(`«${basename(job.outputs[0])}» ya no está donde se guardó.`))}
            >
              Mostrar
            </button>
            {seconds(job.seconds)}
          </>
        )}
        {job.state === "cancelled" && "Cancelado"}
        {job.state === "failed" && "Error"}
        {(job.state === "failed" || job.state === "cancelled") && <button className="link" onClick={onRetry}>Reintentar</button>}
      </div>
      <button className="remove" aria-label={running ? `Cancelar ${title}` : `Quitar ${title}`} onClick={running ? onCancel : onRemove}>
        ✕
      </button>
      {job.state === "failed" && <p className="reason">{job.error}</p>}
    </li>
  );
}
