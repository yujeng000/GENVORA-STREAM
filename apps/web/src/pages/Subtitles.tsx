import { useEffect, useState } from 'react';
import { Link } from 'react-router-dom';
import { MediaThumb } from '../components/MediaThumb';
import { useJobs } from '../hooks/useJobs';
import { formatDuration } from '../lib/format';
import { progressLabel } from '../lib/jobs';
import { languageLabel } from '../lib/options';
import { api } from '../services/api';
import type { MediaRecord, TranscriptionStatus } from '../types';

export function Subtitles() {
  const { jobs, jobFor, transcribe, cancel, retry } = useJobs();
  const [media, setMedia] = useState<MediaRecord[] | null>(null);
  const [engine, setEngine] = useState<TranscriptionStatus | null>(null);
  const [error, setError] = useState<string | null>(null);

  const finished = jobs.filter((j) => j.kind === 'transcribe' && j.status === 'succeeded').length;
  useEffect(() => {
    api.listMedia().then(setMedia).catch((e: Error) => setError(e.message));
  }, [finished]);
  useEffect(() => {
    api.health().then((h) => setEngine(h.features.transcription)).catch(() => undefined);
  }, []);

  const act = (fn: () => Promise<unknown>) => fn().then(() => setError(null)).catch((e: Error) => setError(e.message));

  return (
    <>
      <h1>Subtitle &amp; transkrip</h1>
      <p className="lead">Ubah ucapan di video menjadi teks dengan timestamp, lalu pakai sebagai subtitle atau unduh sebagai SRT/VTT.</p>
      {engine && !engine.available && (
        <p className="alert" role="alert">
          Mesin transkripsi belum siap: {engine.reason ?? 'tidak tersedia'}. Jalankan <code>./scripts/engine.sh</code> di terminal lain.
        </p>
      )}
      {error && (
        <p className="alert" role="alert">
          {error}
        </p>
      )}
      {media?.length === 0 && (
        <p className="muted">
          Belum ada video. <Link to="/upload">Unggah dulu</Link>.
        </p>
      )}
      <ul className="rows rows-lib">
        {media?.map((m) => {
          const job = jobFor(m.id, 'transcribe');
          const busy = job?.status === 'queued' || job?.status === 'running';
          return (
            <li key={m.id}>
              <MediaThumb rec={m} />
              <div className="row-main">
                <Link to={`/watch/${m.id}`} className="truncate">
                  {m.display_name}
                </Link>
                <span className="muted">
                  {formatDuration(m.info.duration_secs)} ·{' '}
                  {m.transcript
                    ? `Transkrip ${languageLabel(m.transcript.language)}, ${m.transcript.segment_count} segmen`
                    : m.info.audio.length === 0
                      ? 'Tanpa audio'
                      : busy && job
                        ? progressLabel(job)
                        : job?.status === 'failed'
                          ? `Gagal: ${job.error ?? 'tidak diketahui'}`
                          : 'Belum ada transkrip'}
                </span>
              </div>
              {m.transcript ? (
                <a className="btn" href={api.transcriptUrl(m.id, 'srt')} download>
                  Unduh SRT
                </a>
              ) : busy && job ? (
                <button className="btn" onClick={() => act(() => cancel(job.id))}>
                  Batalkan
                </button>
              ) : job && (job.status === 'failed' || job.status === 'cancelled') ? (
                <button className="btn" onClick={() => act(() => retry(job.id))}>
                  Coba lagi
                </button>
              ) : m.info.audio.length > 0 ? (
                <button className="btn" disabled={!engine?.available} onClick={() => act(() => transcribe(m.id, null))}>
                  Buat transkrip
                </button>
              ) : null}
            </li>
          );
        })}
      </ul>
    </>
  );
}
