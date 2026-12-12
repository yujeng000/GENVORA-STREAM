import { Link } from 'react-router-dom';
import { useJobs } from '../hooks/useJobs';
import { hostOf, importUrlOf, progressLabel } from '../lib/jobs';

/** Progres satu job impor: mengunduh, selesai (tautan ke video), atau gagal (bisa diulang). */
export function ImportStatus({ jobId }: { jobId: string }) {
  const { jobs, cancel, retry } = useJobs();
  const job = jobs.find((j) => j.id === jobId);
  if (!job) return null;
  const pct = Math.round(job.progress * 100);
  const host = hostOf(importUrlOf(job));

  return (
    <div className="prepare import-status" aria-live="polite">
      <span>
        <strong>Impor dari {host || 'tautan'}</strong> · {progressLabel(job)}
      </span>
      {job.status === 'running' && (
        <div className="bar" role="progressbar" aria-valuenow={pct} aria-valuemin={0} aria-valuemax={100}>
          <i style={{ width: `${pct}%` }} />
        </div>
      )}
      {(job.status === 'queued' || job.status === 'running') && (
        <button className="btn" onClick={() => void cancel(job.id).catch(() => undefined)}>
          Batalkan
        </button>
      )}
      {job.status === 'succeeded' && job.media_id && (
        <Link className="btn btn-primary" to={`/watch/${job.media_id}`}>
          Buka video
        </Link>
      )}
      {(job.status === 'failed' || job.status === 'cancelled') && (
        <>
          {job.status === 'failed' && <span className="job-error">{job.error ?? 'Impor gagal.'}</span>}
          <button className="btn" onClick={() => void retry(job.id).catch(() => undefined)}>
            Coba lagi
          </button>
        </>
      )}
    </div>
  );
}
