import { useEffect, useState } from 'react';
import { Link } from 'react-router-dom';
import { PrepareStatus } from '../components/PrepareStatus';
import { useJobs } from '../hooks/useJobs';
import { formatBytes, formatDate, formatDuration, resolutionLabel } from '../lib/format';
import { hostOf } from '../lib/jobs';
import { api } from '../services/api';
import type { MediaRecord } from '../types';

export function Library() {
  const { jobs } = useJobs();
  const [items, setItems] = useState<MediaRecord[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [confirming, setConfirming] = useState<string | null>(null);

  // Muat ulang saat ada job yang selesai agar status "bisa diputar" ikut berubah.
  const finished = jobs.filter((j) => j.status === 'succeeded').length;
  useEffect(() => {
    api.listMedia().then(setItems).catch((e: Error) => setError(e.message));
  }, [finished]);

  async function remove(id: string) {
    try {
      await api.deleteMedia(id);
      setItems((cur) => cur?.filter((i) => i.id !== id) ?? null);
      setConfirming(null);
    } catch (e) {
      setError((e as Error).message);
    }
  }

  return (
    <>
      <h1>Pustaka</h1>
      <p className="lead">Video yang sudah Anda unggah.</p>
      {error && (
        <p className="alert" role="alert">
          {error}
        </p>
      )}
      {items === null && !error && <p className="muted">Memuat…</p>}
      {items?.length === 0 && (
        <p className="muted">
          Belum ada video. <Link to="/upload">Unggah yang pertama</Link>.
        </p>
      )}
      <ul className="rows rows-lib">
        {items?.map((r) => (
          <li key={r.id}>
            <div className="row-main">
              <Link to={`/watch/${r.id}`} className="truncate">
                {r.display_name}
              </Link>
              <span className="muted">
                {formatDuration(r.info.duration_secs)} · {resolutionLabel(r.info.video.width, r.info.video.height)} · {formatBytes(r.size_bytes)} · {formatDate(r.created_at)}{r.source_url ? ` · dari ${hostOf(r.source_url) || 'tautan'}` : ''}
              </span>
              <PrepareStatus rec={r} compact />
            </div>
            {r.transcript && <span className="tag tag-ok">Transkrip {r.transcript.language}</span>}
            {r.playback_file && <span className="tag tag-ok">Siap diputar</span>}
            {confirming === r.id ? (
              <span className="row-actions">
                <button className="btn btn-danger" onClick={() => remove(r.id)}>
                  Ya, hapus
                </button>
                <button className="btn" onClick={() => setConfirming(null)}>
                  Batal
                </button>
              </span>
            ) : (
              <button className="btn" onClick={() => setConfirming(r.id)} aria-label={`Hapus ${r.display_name}`}>
                Hapus
              </button>
            )}
          </li>
        ))}
      </ul>
    </>
  );
}
