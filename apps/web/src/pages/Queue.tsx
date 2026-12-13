import { useEffect, useMemo, useState } from 'react';
import { Link } from 'react-router-dom';
import { useJobs } from '../hooks/useJobs';
import { hostOf, importUrlOf, KIND_LABEL, progressLabel } from '../lib/jobs';
import { formatDate } from '../lib/format';
import { api } from '../services/api';
import type { MediaRecord } from '../types';

export function Queue() {
  const { jobs, live, cancel, retry } = useJobs();
  const [media, setMedia] = useState<MediaRecord[]>([]);
  const [error, setError] = useState<string | null>(null);

  // Muat ulang juga saat job selesai: impor yang sukses baru memberi media_id (nama/tautannya
  // belum ada di daftar), dan job lain dapat mengubah rekaman, tanpa jumlah job berubah.
  const finished = jobs.filter((j) => j.status === 'succeeded').length;
  useEffect(() => {
    api.listMedia().then(setMedia).catch(() => undefined);
  }, [jobs.length, finished]);

  const names = useMemo(() => new Map(media.map((m) => [m.id, m.display_name])), [media]);
  const run = (fn: () => Promise<void>) => fn().then(() => setError(null)).catch((e: Error) => setError(e.message));

  return (
    <>
      <h1>Antrean</h1>
      <p className="lead">
        Pekerjaan latar belakang: impor dari tautan, penyiapan pemutaran (konversi format), transkripsi, terjemahan, dan dubbing.
        <span className="live" data-live={live}>
          {live ? 'Terhubung langsung' : 'Menyambung ulang…'}
        </span>
      </p>
      {error && (
        <p className="alert" role="alert">
          {error}
        </p>
      )}
      {jobs.length === 0 ? (
        <p className="muted">Belum ada pekerjaan.</p>
      ) : (
        <ul className="rows rows-jobs">
          {jobs.map((j) => {
            const pct = Math.round(j.progress * 100);
            return (
              <li key={j.id}>
                <div className="row-main">
                  {j.media_id && names.has(j.media_id) ? (
                    <Link to={`/watch/${j.media_id}`} className="truncate">
                      {names.get(j.media_id)}
                    </Link>
                  ) : j.kind === 'import_url' ? (
                    <span className="truncate">{hostOf(importUrlOf(j)) || 'Tautan'}</span>
                  ) : (
                    <span className="truncate muted">Media dihapus</span>
                  )}
                  <span className="muted">
                    {KIND_LABEL[j.kind]} · {formatDate(j.created_at)}
                    {j.attempts > 1 ? ` · percobaan ke-${j.attempts}` : ''}
                  </span>
                  {j.status === 'failed' && j.error && <span className="job-error">{j.error}</span>}
                  {j.status === 'running' && (
                    <div className="bar" role="progressbar" aria-valuenow={pct} aria-valuemin={0} aria-valuemax={100}>
                      <i style={{ width: `${pct}%` }} />
                    </div>
                  )}
                </div>
                <span className="chip" data-status={j.status}>
                  {progressLabel(j)}
                </span>
                {(j.status === 'queued' || j.status === 'running') && (
                  <button className="btn" onClick={() => run(() => cancel(j.id))}>
                    Batalkan
                  </button>
                )}
                {(j.status === 'failed' || j.status === 'cancelled') && (
                  <button className="btn" onClick={() => run(() => retry(j.id))}>
                    Ulangi
                  </button>
                )}
              </li>
            );
          })}
        </ul>
      )}
    </>
  );
}
