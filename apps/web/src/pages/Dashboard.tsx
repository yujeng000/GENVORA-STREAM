import { useEffect, useState } from 'react';
import { Link } from 'react-router-dom';
import { TrackLanes } from '../components/TrackLanes';
import { formatBytes, formatDuration } from '../lib/format';
import { api } from '../services/api';
import type { Health, MediaRecord } from '../types';

export function Dashboard() {
  const [health, setHealth] = useState<Health | null>(null);
  const [offline, setOffline] = useState(false);
  const [recent, setRecent] = useState<MediaRecord[]>([]);

  useEffect(() => {
    api.health().then(setHealth).catch(() => setOffline(true));
    api.listMedia().then((r) => setRecent(r.slice(0, 5))).catch(() => undefined);
  }, []);

  return (
    <>
      <header className="hero">
        <h1>Tonton, terjemahkan, dubbing.</h1>
        <p className="lead">
          Putar video dari tautan atau file lokal. Terjemahan dan dubbing AI bisa Anda matikan kapan saja, dan video asli tidak pernah diubah.
        </p>
        <div className="actions">
          <Link className="btn btn-primary" to="/stream">
            Putar dari tautan
          </Link>
          <Link className="btn" to="/upload">
            Unggah video
          </Link>
        </div>
      </header>

      <TrackLanes />

      <section className="block">
        <h2>Status sistem</h2>
        {offline ? (
          <p className="alert" role="alert">
            Backend tidak terhubung. Jalankan <code>cargo run -p genvora-core</code> di folder proyek.
          </p>
        ) : health ? (
          <ul className="status">
            <li data-ok="true">Backend aktif (v{health.version})</li>
            <li data-ok={health.ffprobe}>{health.ffprobe ? 'FFprobe tersedia' : 'FFprobe tidak ditemukan: upload akan ditolak'}</li>
            <li data-ok={health.ffmpeg}>{health.ffmpeg ? 'FFmpeg tersedia (konversi aktif)' : 'FFmpeg tidak ditemukan: konversi format tidak tersedia'}</li>
            <li data-ok={health.features.transcription.available}>
              {health.features.transcription.available
                ? `Mesin transkripsi aktif (${health.features.transcription.engine}, model ${health.features.transcription.model})`
                : `Transkripsi belum aktif: ${health.features.transcription.reason ?? 'mesin tidak tersedia'}`}
            </li>
            {health.features.ytdlp && (
              <li data-ok={health.features.ytdlp_installed}>
                {health.features.ytdlp_installed ? 'Impor dari tautan aktif (yt-dlp)' : 'Impor dari tautan aktif, tetapi yt-dlp belum terpasang'}
              </li>
            )}
            <li data-ok={health.features.auth_required}>{health.features.auth_required ? 'Dilindungi kata sandi' : 'Tanpa kata sandi (hanya aman di komputer ini)'}</li>
            <li data-ok="true">Batas upload {formatBytes(health.max_upload_bytes)}</li>
          </ul>
        ) : (
          <p className="muted">Memeriksa…</p>
        )}
      </section>

      <section className="block">
        <div className="block-head">
          <h2>Terakhir diunggah</h2>
          <Link to="/library">Lihat semua</Link>
        </div>
        {recent.length === 0 ? (
          <p className="muted">Belum ada video. Mulai dari menu Unggah video.</p>
        ) : (
          <ul className="rows">
            {recent.map((r) => (
              <li key={r.id}>
                <Link to={`/watch/${r.id}`}>{r.display_name}</Link>
                <span className="muted">
                  {formatDuration(r.info.duration_secs)} · {formatBytes(r.size_bytes)}
                </span>
              </li>
            ))}
          </ul>
        )}
      </section>
    </>
  );
}
