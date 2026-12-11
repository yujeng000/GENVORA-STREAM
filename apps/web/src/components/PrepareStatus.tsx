import { useState } from 'react';
import { useJobs } from '../hooks/useJobs';
import { progressLabel } from '../lib/jobs';
import type { MediaRecord } from '../types';
import { isPlayable } from '../types';

/** Status konversi agar video yang formatnya tidak didukung browser bisa diputar. */
export function PrepareStatus({ rec, compact = false }: { rec: MediaRecord; compact?: boolean }) {
  const { jobFor, prepare, cancel, retry } = useJobs();
  const [error, setError] = useState<string | null>(null);
  if (isPlayable(rec)) return null;

  const job = jobFor(rec.id, 'prepare_playback');
  const act = (fn: () => Promise<void>) => fn().then(() => setError(null)).catch((e: Error) => setError(e.message));

  let body;
  if (!job || job.status === 'succeeded') {
    body = (
      <>
        <span>{rec.playback_note ?? 'Format ini mungkin tidak bisa diputar di browser.'}</span>
        <button className="btn" onClick={() => act(() => prepare(rec.id))}>
          Siapkan pemutaran
        </button>
      </>
    );
  } else if (job.status === 'queued' || job.status === 'running') {
    const pct = Math.round(job.progress * 100);
    body = (
      <>
        <span>{progressLabel(job)}</span>
        {job.status === 'running' && (
          <div className="bar" role="progressbar" aria-valuenow={pct} aria-valuemin={0} aria-valuemax={100}>
            <i style={{ width: `${pct}%` }} />
          </div>
        )}
        <button className="btn" onClick={() => act(() => cancel(job.id))}>
          Batalkan
        </button>
      </>
    );
  } else {
    body = (
      <>
        <span>{job.status === 'failed' ? job.error ?? 'Konversi gagal.' : 'Konversi dibatalkan.'}</span>
        <button className="btn" onClick={() => act(() => retry(job.id))}>
          {job.status === 'failed' ? 'Coba lagi' : 'Mulai lagi'}
        </button>
      </>
    );
  }

  return (
    <div className={`prepare${compact ? ' prepare-compact' : ''}`} aria-live="polite">
      {body}
      {error && <span className="alert">{error}</span>}
    </div>
  );
}
