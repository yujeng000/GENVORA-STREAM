import { useEffect, useState } from 'react';
import { Link } from 'react-router-dom';
import { MediaThumb } from '../components/MediaThumb';
import { PrepareStatus } from '../components/PrepareStatus';
import { useJobs } from '../hooks/useJobs';
import { formatBytes, formatDate, formatDuration, resolutionLabel } from '../lib/format';
import { hostOf } from '../lib/jobs';
import { clipLabel } from '../lib/trim';
import { api } from '../services/api';
import type { MediaRecord } from '../types';

export function Library() {
  const { jobs } = useJobs();
  const [items, setItems] = useState<MediaRecord[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [confirming, setConfirming] = useState<string | null>(null);
  const [query, setQuery] = useState('');
  const [filter, setFilter] = useState<'all' | 'playable' | 'transcript' | 'prepare'>('all');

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

  const trimmingIds = new Set(jobs.filter((j) => j.kind === 'trim_video' && (j.status === 'queued' || j.status === 'running') && j.media_id).map((j) => j.media_id as string));
  const visible = (items ?? []).filter((r) => {
    if (query.trim() && !r.display_name.toLowerCase().includes(query.trim().toLowerCase())) return false;
    if (filter === 'playable') return r.browser_playable || r.playback_file !== null;
    if (filter === 'transcript') return r.transcript !== null;
    if (filter === 'prepare') return !r.browser_playable && r.playback_file === null;
    return true;
  });

  return (
    <>
      <h1>Pustaka</h1>
      <p className="lead">Video yang sudah Anda unggah, dengan thumbnail frame asli.</p>
      <div className="library-tools">
        <label>
          Cari di Pustaka
          <input type="search" value={query} onChange={(e) => setQuery(e.target.value)} placeholder="Nama video…" />
        </label>
        <label>
          Tampilkan
          <select value={filter} onChange={(e) => setFilter(e.target.value as typeof filter)}>
            <option value="all">Semua video</option>
            <option value="playable">Siap diputar</option>
            <option value="transcript">Ada transkrip</option>
            <option value="prepare">Perlu penyiapan pemutaran</option>
          </select>
        </label>
        {items && <span className="muted">{visible.length} dari {items.length} video</span>}
      </div>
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
      {items && items.length > 0 && visible.length === 0 && <p className="muted">Tidak ada video yang cocok dengan pencarian/filter ini.</p>}
      <ul className="rows rows-lib">
        {visible.map((r) => (
          <li key={r.id}>
            <MediaThumb rec={r} className="media-tile-lg" />
            <div className="row-main">
              <Link to={`/watch/${r.id}`} className="truncate">
                {r.display_name}
              </Link>
              <span className="muted">
                {formatDuration(r.info.duration_secs)} · {resolutionLabel(r.info.video.width, r.info.video.height)} · {formatBytes(r.size_bytes)} · {formatDate(r.created_at)}{r.source_url ? ` · dari ${hostOf(r.source_url) || 'tautan'}` : ''}
              </span>
              <PrepareStatus rec={r} compact />
              {trimmingIds.has(r.id) && <span className="muted">Sumber potongan · sedang dipotong</span>}
            </div>
            {clipLabel(r) && <span className="tag tag-ok">{clipLabel(r)}</span>}
            {trimmingIds.has(r.id) && <span className="tag">Sumber potongan</span>}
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
              <button className="btn" disabled={trimmingIds.has(r.id)} title={trimmingIds.has(r.id) ? 'Batalkan pekerjaan Potong video dulu' : undefined} onClick={() => setConfirming(r.id)} aria-label={`Hapus ${r.display_name}`}>
                Hapus
              </button>
            )}
          </li>
        ))}
      </ul>
    </>
  );
}
